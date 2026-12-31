use std::{collections::BTreeSet, time::Duration};

use anyhow::{Context, anyhow};
use command::{
  CommandOptions, KomodoCommandMode,
  run_komodo_command_with_sanitization, run_komodo_shell_command,
};
use formatting::format_serror;
use komodo_client::entities::{
  all_logs_success, stack::QuadletKind, update::Log,
};
use mogh_resolver::Resolve;
use periphery_client::api::quadlet::*;
use shell_escape::unix::escape;
use tracing::Instrument;

use crate::{
  helpers::format_log_grep,
  podman,
  quadlet::{
    self, deploy, idmap, installed_units, parse_units,
    pull_or_clone_stack, read_stack_files, secret_prefix,
    select_units, stack_quadlet_dir, state, units_only,
  },
  signed::CoreRead,
  systemd,
};

impl Resolve<crate::api::Args> for DeployStack {
  #[instrument(
    "DeployStack",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      stack = self.stack.name,
      services = format!("{:?}", self.services),
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<DeployStackResponse> {
    let DeployStack {
      stack,
      repo,
      git_token,
      registry_token,
      secrets,
      mut replacers,
      services,
      no_cache,
      signed_commit,
    } = self;

    let mut res = DeployStackResponse::default();
    // Never let a secret value reach a log.
    for (name, value) in &secrets {
      if !value.is_empty() {
        replacers.push((value.clone(), format!("[[{name}]]")));
      }
    }

    // 1. Pull / clone
    let pulled = match pull_or_clone_stack(
      &stack,
      repo.as_ref(),
      git_token,
      CoreRead::Commit(signed_commit.as_deref()),
      &mut res.logs,
      args,
    )
    .await
    {
      Ok(Some(pulled)) => pulled,
      Ok(None) => return Ok(res),
      Err(e) => {
        res.logs.push(Log::error(
          "Pull Stack Repo",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    };
    res.commit_hash = pulled.commit_hash.clone();
    res.commit_message = pulled.commit_message.clone();
    if !all_logs_success(&res.logs) {
      return Ok(res);
    }

    // 2. Read + prepare
    let read = match read_stack_files(&pulled).await {
      Ok(r) => r,
      Err(e) => {
        res.logs.push(Log::error(
          "Read Stack Files",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    };
    if !read.skipped_links.is_empty() {
      res.logs.push(Log::simple(
        "Skipped Symlinks",
        format!(
          "WARNING: these symlinks were not followed, so their files are not deployed:\n{}",
          read.skipped_links.join("\n")
        ),
      ));
    }
    res.file_contents = read.files.clone();
    res.remote_errors = read.errors;
    if !res.remote_errors.is_empty() {
      res.logs.push(Log::error(
        "Read Stack Files",
        res
          .remote_errors
          .iter()
          .map(|e| format!("{}: {}", e.path, e.contents))
          .collect::<Vec<_>>()
          .join("\n"),
      ));
      return Ok(res);
    }
    let mut prepared = match ::quadlet::prepare::prepare(
      &stack,
      &read.files,
      &read.blobs,
      &secrets,
    ) {
      Ok(p) => p,
      Err(e) => {
        res.logs.push(Log::error(
          "Prepare Stack",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    };
    prepared.executable = read.executable;
    if let Err(e) = crate::host::preflight(&prepared) {
      res.logs.push(Log::error(
        "Rootless Checks",
        format_serror(&e.into()),
      ));
      return Ok(res);
    }
    if let Err(e) =
      quadlet::check_unit_names(&stack.name, &prepared.units).await
    {
      res
        .logs
        .push(Log::error("Unit Names", format_serror(&e.into())));
      return Ok(res);
    }
    res.logs.extend(
      quadlet::wait_for_external_deps(&stack.name, &prepared.units)
        .await,
    );
    res.logs.extend(crate::host::user_targets(&mut prepared));
    match idmap::assign(&stack.name, &mut prepared).await {
      Ok(log) => res.logs.push(log),
      Err(e) => {
        res.logs.push(Log::error(
          "User Namespaces",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    }
    let prepared = prepared;
    if prepared.units.is_empty() {
      res.logs.push(Log::error(
        "Prepare Stack",
        format!(
          "No quadlet unit files (.container, .pod, .network, .volume, .build, .image, .kube) found under run directory '{}'",
          stack.config.run_directory
        ),
      ));
      return Ok(res);
    }
    res.units = units_only(&prepared.units);
    let hash = |executable: &BTreeSet<String>| {
      quadlet::contents_hash(
        &read.files,
        &read.blobs,
        executable,
        &prepared.secret_hashes,
      )
    };
    res.contents_hash = Some(hash(&BTreeSet::new()));
    res.modes_hash = Some(hash(&prepared.executable));
    res.logs.push(Log::simple(
      "Units",
      prepared
        .units
        .iter()
        .map(|u| {
          format!(
            "{} -> {} ({})",
            u.unit.file, u.unit.service, u.unit.name
          )
        })
        .collect::<Vec<_>>()
        .join("\n"),
    ));

    let mismatches =
      ::quadlet::unit::build_tag_mismatches(&prepared.units);
    if !mismatches.is_empty() {
      res.logs.push(Log::simple(
        "Build Image References",
        mismatches
          .iter()
          .map(|(container, build)| {
            format!(
              "WARNING: {container} names the image {build} makes by its tag. Quadlet only builds the image before starting the container when Image= names the unit, so use Image={build}. The tag is not pulled."
            )
          })
          .collect::<Vec<_>>()
          .join("\n"),
      ));
    }

    let mut previous = match state::load(&stack.name).await {
      Ok(p) => p,
      Err(e) => {
        warn!("Ignoring unreadable stack state | {e:#}");
        None
      }
    };

    // An older agent didn't save which files were executable. The
    // installed ones still show it.
    if let Some(previous) = &mut previous
      && previous.executable.is_none()
    {
      match quadlet::read_installed_files(&stack_quadlet_dir(
        &stack.name,
      ))
      .await
      {
        Ok(installed) => {
          previous.executable = Some(installed.executable)
        }
        Err(e) => {
          warn!("Can't read the installed files' modes | {e:#}")
        }
      }
    }

    // 3. Registry login + pull
    if !stack.config.registry_provider.is_empty()
      && !stack.config.registry_account.is_empty()
      && let Err(e) = podman::login(
        &stack.config.registry_provider,
        &stack.config.registry_account,
        registry_token.as_deref(),
      )
      .await
    {
      res.logs.push(Log::error(
        "Login to Registry",
        format_serror(&e.into()),
      ));
      return Ok(res);
    }
    if stack.config.auto_pull {
      for u in prepared.units.iter().filter(|u| {
        ::quadlet::unit::should_pull(&u.unit, &prepared.units)
      }) {
        let log = podman::pull(&u.unit.image).await;
        let ok = log.success;
        res.logs.push(log);
        if !ok {
          return Ok(res);
        }
      }
    }

    // 4. Pre deploy
    if !stack.config.pre_deploy.is_none() {
      let path =
        pulled.run_directory.join(&stack.config.pre_deploy.path);
      let span = info_span!("ExecutePreDeploy");
      if let Some(log) = run_komodo_command_with_sanitization(
        "Pre Deploy",
        &stack.config.pre_deploy.command,
        CommandOptions::default().path(path.as_path()),
        if stack.config.pre_deploy.shell_mode {
          KomodoCommandMode::Shell
        } else {
          KomodoCommandMode::Multiline
        },
        &replacers,
      )
      .instrument(span)
      .await
      {
        res.logs.push(log);
        if !all_logs_success(&res.logs) {
          return Ok(res);
        }
      }
    }

    // 5. Plan, secrets, files, apply.
    // Secrets go first: a failed secret leaves the quadlet directory untouched,
    // so nothing can start against a secret that does not exist.
    let plan =
      deploy::plan(&prepared, previous.as_ref(), &services, no_cache);
    let collisions = deploy::drop_in_collisions(&plan);
    if !collisions.is_empty() {
      res
        .logs
        .push(Log::error("Rebuild Images", collisions.join("\n")));
      return Ok(res);
    }
    if let Err(e) = deploy::create_secrets(
      &prepared,
      previous.as_ref(),
      &mut res.logs,
    )
    .await
    {
      res
        .logs
        .push(Log::error("Podman Secrets", format_serror(&e.into())));
      return Ok(res);
    }
    let target = stack_quadlet_dir(&stack.name);
    let file_hashes = match deploy::write_files(
      &target,
      &pulled.run_directory,
      &prepared,
      &mut res.logs,
    )
    .await
    {
      Ok(h) => h,
      Err(e) => {
        res.logs.push(Log::error(
          "Write Stack Files",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    };
    let applied = deploy::apply(&plan, &mut res.logs).await?;
    for log in res.logs.iter_mut() {
      log.sanitize(&replacers);
    }

    // Save state even on failure: files and secrets are on the host now.
    let next = deploy::next_state(file_hashes, &prepared);
    if let Err(e) = state::save(&stack.name, &next).await {
      res.logs.push(Log::error(
        "Save Stack State",
        format_serror(&e.into()),
      ));
      return Ok(res);
    }
    res.deployed = applied;
    if !applied {
      return Ok(res);
    }

    // 6. Post deploy
    if !stack.config.post_deploy.is_none() {
      let path =
        pulled.run_directory.join(&stack.config.post_deploy.path);
      let span = info_span!("ExecutePostDeploy");
      if let Some(log) = run_komodo_command_with_sanitization(
        "Post Deploy",
        &stack.config.post_deploy.command,
        CommandOptions::default().path(path.as_path()),
        if stack.config.post_deploy.shell_mode {
          KomodoCommandMode::Shell
        } else {
          KomodoCommandMode::Multiline
        },
        &replacers,
      )
      .instrument(span)
      .await
      {
        res.logs.push(log);
      }
    }

    Ok(res)
  }
}

//

impl Resolve<crate::api::Args> for PullStack {
  #[instrument(
    "PullStack",
    skip_all,
    fields(id = args.id.to_string(), core = args.core, stack = self.stack.name)
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<PullStackResponse> {
    let PullStack {
      stack,
      repo,
      git_token,
      registry_token,
      services,
    } = self;
    let mut res = PullStackResponse::default();
    let pulled = match pull_or_clone_stack(
      &stack,
      repo.as_ref(),
      git_token,
      CoreRead::Nothing,
      &mut res.logs,
      args,
    )
    .await
    {
      Ok(Some(pulled)) => pulled,
      Ok(None) => return Ok(res),
      Err(e) => {
        res.logs.push(Log::error(
          "Pull Stack Repo",
          format_serror(&e.into()),
        ));
        return Ok(res);
      }
    };
    let units = parse_units(&read_stack_files(&pulled).await?.files);
    let selected = select_units(&units, &services)?;
    if !stack.config.registry_provider.is_empty()
      && !stack.config.registry_account.is_empty()
      && let Err(e) = podman::login(
        &stack.config.registry_provider,
        &stack.config.registry_account,
        registry_token.as_deref(),
      )
      .await
    {
      res.logs.push(Log::error(
        "Login to Registry",
        format_serror(&e.into()),
      ));
      return Ok(res);
    }
    for u in selected
      .into_iter()
      .filter(|u| ::quadlet::unit::should_pull(&u.unit, &units))
    {
      res.logs.push(podman::pull(&u.unit.image).await);
    }
    if res.logs.is_empty() {
      res.logs.push(Log::simple(
        "Pull Images",
        String::from("No container units with a pullable image"),
      ));
    }
    Ok(res)
  }
}

//

impl Resolve<crate::api::Args> for StackUnits {
  #[instrument(
    "StackUnits",
    skip_all,
    fields(id = args.id.to_string(), core = args.core, stack = self.stack, action = format!("{:?}", self.action))
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let StackUnits {
      stack,
      action,
      services,
    } = self;
    let units = installed_units(&stack).await?;
    if units.is_empty() {
      return Err(anyhow!(
        "Stack '{stack}' is not installed on this host ({})",
        stack_quadlet_dir(&stack).display()
      ));
    }
    let selected = select_units(&units, &services)?
      .into_iter()
      .filter(|u| u.unit.kind.is_runnable())
      // Containers in a pod follow the pod when acting on everything.
      .filter(|u| {
        !services.is_empty()
          || u.unit.pod.is_none()
          || u.unit.kind != QuadletKind::Container
      })
      .map(|u| u.unit.service.clone())
      .collect::<Vec<_>>();
    let (stage, verb) = match action {
      StackUnitAction::Start => ("Start Stack", "start"),
      StackUnitAction::Stop => ("Stop Stack", "stop"),
      StackUnitAction::Restart => ("Restart Stack", "restart"),
    };
    let timeout = quadlet::unit::start_timeout(
      units.iter().filter(|u| selected.contains(&u.unit.service)),
      systemd::SYSTEMCTL_TIMEOUT,
    );
    Ok(systemd::systemctl(stage, verb, &selected, timeout).await)
  }
}

//

impl Resolve<crate::api::Args> for DestroyStack {
  #[instrument(
    "DestroyStack",
    skip_all,
    fields(id = args.id.to_string(), core = args.core, stack = self.stack)
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let stack = self.stack;
    let dir = stack_quadlet_dir(&stack);
    let units = installed_units(&stack).await?;
    let mut lines = Vec::new();
    let runnable = units
      .iter()
      .filter(|u| u.unit.kind.is_runnable())
      .map(|u| u.unit.service.clone())
      .collect::<Vec<_>>();
    if !runnable.is_empty() {
      let log = systemd::systemctl(
        "Stop Stack",
        "stop",
        &runnable,
        systemd::SYSTEMCTL_TIMEOUT,
      )
      .await;
      lines.push(format!(
        "stop {}: {}",
        runnable.join(" "),
        if log.success { "ok" } else { "failed" }
      ));
      if !log.success {
        lines.push(log.stderr);
      }
    }
    if dir.is_dir() {
      tokio::fs::remove_dir_all(&dir).await.with_context(|| {
        format!("Failed to remove {}", dir.display())
      })?;
      lines.push(format!("removed {}", dir.display()));
    } else {
      lines.push(format!("{} was not present", dir.display()));
    }
    let reload = systemd::daemon_reload().await;
    lines.push(format!(
      "daemon-reload: {}",
      if reload.success { "ok" } else { "failed" }
    ));

    // Secrets: those recorded in state, plus any with the stack prefix.
    let prefix = format!("{}_", secret_prefix(&stack));
    let mut names = state::load(&stack)
      .await
      .ok()
      .flatten()
      .map(|s| s.secrets.keys().cloned().collect::<Vec<_>>())
      .unwrap_or_default();
    if let Ok(existing) = podman::secret_names().await {
      names.extend(
        existing.into_iter().filter(|n| n.starts_with(&prefix)),
      );
    }
    names.sort();
    names.dedup();
    for name in names {
      let log = podman::secret_rm(&name).await;
      lines.push(format!(
        "secret rm {name}: {}",
        if log.success { "ok" } else { "failed" }
      ));
    }
    state::remove(&stack).await;

    let mut log = Log::simple("Destroy Stack", lines.join("\n"));
    log.success = reload.success;
    Ok(log)
  }
}

//

async fn stack_container_names(
  stack: &str,
  services: &[String],
) -> anyhow::Result<Vec<String>> {
  let units = installed_units(stack).await?;
  let selected = select_units(&units, services)?;
  let names = selected
    .into_iter()
    .filter(|u| u.unit.kind == QuadletKind::Container)
    .map(|u| u.unit.name.clone())
    .collect::<Vec<_>>();
  if names.is_empty() {
    return Err(anyhow!(
      "No container units matched in stack '{stack}'"
    ));
  }
  Ok(names)
}

impl Resolve<crate::api::Args> for InspectBuildImages {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<
    Vec<komodo_client::entities::stack::StackBuildImage>,
  > {
    let mut images = self.images;
    for image in &mut images {
      if let Some((id, created)) =
        podman::image_created(&image.image).await
      {
        image.id = Some(id);
        image.created = created;
      }
    }
    Ok(images)
  }
}

impl Resolve<crate::api::Args> for GetStackLog {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let GetStackLog {
      stack,
      services,
      tail,
      timestamps,
    } = self;
    let names = stack_container_names(&stack, &services).await?;
    let timestamps = if timestamps { " --timestamps" } else { "" };
    let command = names
      .iter()
      .map(|n| {
        format!(
          "echo '==> {n} <=='; podman logs --tail {tail}{timestamps} -- {} 2>&1",
          escape(n.into())
        )
      })
      .collect::<Vec<_>>()
      .join("; ");
    Ok(
      run_komodo_shell_command(
        "Get Stack Log",
        command,
        CommandOptions::default().timeout(Duration::from_secs(15)),
      )
      .await,
    )
  }
}

impl Resolve<crate::api::Args> for GetStackLogSearch {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let GetStackLogSearch {
      stack,
      services,
      terms,
      combinator,
      invert,
      timestamps,
    } = self;
    let names = stack_container_names(&stack, &services).await?;
    let timestamps = if timestamps { " --timestamps" } else { "" };
    let grep = format_log_grep(&terms, combinator, invert);
    let command = names
      .iter()
      .map(|n| {
        format!(
          "echo '==> {n} <=='; podman logs --tail 5000{timestamps} -- {} 2>&1 | {grep}",
          escape(n.into())
        )
      })
      .collect::<Vec<_>>()
      .join("; ");
    Ok(
      run_komodo_shell_command(
        "Search Stack Log",
        command,
        CommandOptions::default().timeout(Duration::from_secs(15)),
      )
      .await,
    )
  }
}
