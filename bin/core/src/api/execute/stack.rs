use anyhow::{Context, anyhow};
use database::mungos::{
  by_id::find_one_by_id,
  mongodb::bson::{Document, doc, to_bson, to_document},
};
use formatting::format_serror;
use komodo_client::{
  api::execute::*,
  entities::{
    FileContents,
    permission::PermissionLevel,
    repo::Repo,
    server::Server,
    stack::{QuadletUnit, Stack, StackInfo, StackState},
    update::{Log, Update},
    user::User,
  },
};
use mogh_resolver::Resolve;
use periphery_client::api::{
  GetVersion,
  quadlet::{self, StackUnitAction},
};

use crate::{
  api::write::{Refreshed, refresh_stack_cache},
  helpers::{
    periphery_client, stack_git_token,
    update::{add_update_without_send, update_update},
  },
  monitor::refresh_server_cache,
  permission::get_check_permissions,
  resource,
  secrets::resolve_stack_secrets,
  stack::{
    execute::execute_stack_units,
    remote::RemoteStackContents,
    setup_stack_execution,
    signed::{SignedStack, files_hash, waiting_log},
    unchanged,
  },
  state::{action_states, db_client, stack_status_cache},
};

use super::{ExecuteArgs, ExecuteRequest};

impl super::BatchExecute for BatchDeployStack {
  type Resource = Stack;
  fn single_request(&self, stack: String) -> ExecuteRequest {
    ExecuteRequest::DeployStack(DeployStack {
      stack,
      services: Vec::new(),
      no_cache: self.no_cache,
    })
  }
}

impl Resolve<ExecuteArgs> for BatchDeployStack {
  #[instrument(
    "BatchDeployStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      pattern = self.pattern,
      tags = self.tags.join(","),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs { user, task_id, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<BatchExecutionResponse> {
    Ok(
      super::batch_execute::<BatchDeployStack>(
        &self,
        &self.pattern,
        self.tags.clone(),
        user,
      )
      .await?,
    )
  }
}

impl Resolve<ExecuteArgs> for DeployStack {
  #[instrument(
    "DeployStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
      services = format!("{:?}", self.services),
      no_cache = self.no_cache,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let (mut stack, server) = setup_stack_execution(
      &self.stack,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;
    let as_read = unchanged(&stack)?;

    let mut repo = if !stack.config.linked_repo.is_empty() {
      crate::resource::get::<Repo>(&stack.config.linked_repo)
        .await?
        .into()
    } else {
      None
    };

    let repo_config = |repo: &Option<Repo>| {
      to_bson(&repo.as_ref().map(|repo| &repo.config))
        .context("Failed to serialize the linked Repo's config")
    };
    let repo_as_read = repo_config(&repo)?;

    // get the action state for the stack (or insert default).
    let action_state =
      action_states().stack.get_or_insert_default(&stack.id).await;

    // Will check to ensure stack not already busy before updating, and return Err if so.
    // The returned guard will set the action state back to default when dropped.
    let action_guard =
      action_state.update(|state| state.deploying = true)?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    if !self.services.is_empty() {
      update.logs.push(Log::simple(
        "Unit/s",
        format!(
          "Execution requested for Stack unit/s {}",
          self.services.join(", ")
        ),
      ))
    }

    let git_token =
      stack_git_token(&mut stack, repo.as_mut()).await?;

    let registry_token = crate::helpers::registry_token(
      &stack.config.registry_provider,
      &stack.config.registry_account,
    ).await.with_context(
      || format!("Failed to get registry token in call to db. Stopping run. | {} | {}", stack.config.registry_provider, stack.config.registry_account),
    )?;

    // Read the latest files from Core's clone so the secret
    // references can be resolved before the agent deploys.
    let Refreshed {
      latest,
      signed,
      takes_only_signed,
      stack: read_stack,
      repo: read_repo,
    } = refresh_stack_cache(&stack)
      .await
      .context("Failed to refresh stack files before deploy")?;
    // An update that found the Stack idle can still land after the guard
    // above. The files would be those of the new configuration, and the
    // Server and secrets those of the old.
    if unchanged(&read_stack)? != as_read
      || repo_config(&read_repo)? != repo_as_read
    {
      return Err(
        anyhow!(
          "The Stack or its Repo was changed as this deploy started. Deploy it again"
        )
        .into(),
      );
    }

    // A host that only takes signed deploys deploys its signed commit,
    // not the latest. `None` if the host is not one.
    let signed = match signed.transpose()? {
      Some(SignedStack {
        sign,
        contents: None,
        ..
      }) => {
        // Nothing is wrong, so this is no failure. A Procedure or Action
        // that deploys other Stacks too carries on.
        update.logs.push(waiting_log(
          "Nothing is signed for this Stack yet, so nothing was deployed.",
          &sign,
        ));
        update.finalize();
        drop(action_guard);
        update_update(update.clone()).await?;
        return Ok(update);
      }
      Some(SignedStack {
        sign,
        commit,
        contents: Some(contents),
      }) => Some((sign, commit, contents)),
      None => None,
    };
    if signed.is_none() && takes_only_signed != Some(false) {
      return Err(
        anyhow!(
          "The Server's agent did not say whether it only takes signed deploys. Deploy again"
        )
        .into(),
      );
    }
    let contents = signed
      .as_ref()
      .map(|(_, _, signed)| signed)
      .unwrap_or(&latest);
    if !contents.errors.is_empty() {
      return Err(
        anyhow!(
          "Stack files have errors:\n{}",
          contents
            .errors
            .iter()
            .map(|e| format!("{}: {}", e.path, e.contents))
            .collect::<Vec<_>>()
            .join("\n")
        )
        .into(),
      );
    }

    // Secret values, mapped back to their `[[NAME]]` so no log shows them.
    let mut replacers = std::collections::HashSet::new();

    let resolved = if stack.config.skip_secret_interp {
      Default::default()
    } else {
      resolve_stack_secrets(&stack, &contents.files, &contents.blobs)
        .await?
    };
    if !resolved.secrets.is_empty() {
      update.logs.push(Log::simple(
        "Resolve Secrets",
        format!(
          "Resolved from collection '{}': {}",
          stack.config.secrets_collection,
          resolved
            .secrets
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
        ),
      ));
      for (name, value) in &resolved.secrets {
        replacers.insert((value.clone(), format!("[[{name}]]")));
      }
    }

    let quadlet::DeployStackResponse {
      logs,
      deployed,
      units,
      file_contents,
      remote_errors,
      contents_hash,
      modes_hash,
      commit_hash,
      commit_message,
    } = periphery_client(&server)
      .await?
      .request(quadlet::DeployStack {
        stack: stack.clone(),
        repo,
        git_token,
        registry_token,
        secrets: resolved.secrets,
        replacers: replacers.into_iter().collect(),
        services: self.services,
        no_cache: self.no_cache,
        signed_commit: signed
          .as_ref()
          .and_then(|(_, commit, _)| commit.clone()),
      })
      .await?;

    update.logs.extend(logs);
    let contents_hash = modes_hash.or(contents_hash);

    if deployed
      && let Some((sign, _, signed)) = &signed
      && files_hash(signed) != files_hash(&latest)
    {
      update.logs.push(waiting_log(
        "The signed commit was deployed, which is not the latest.",
        sign,
      ));
    }

    let update_info = async {
      if let Some((_, _, signed)) = signed {
        let stored = if deployed {
          store_signed(
            as_read,
            signed_info(
              &signed,
              units,
              file_contents,
              contents_hash,
              commit_message,
            )?,
          )
          .await
        } else {
          Ok(())
        };
        // See what waits now. If the agent refused, another signature may
        // have come in.
        if let Err(e) = refresh_stack_cache(&stack).await {
          warn!(
            "Failed to refresh Stack {} after a signed deploy | {e:#}",
            stack.name
          );
        }
        return stored;
      }

      let latest_units = if units.is_empty() {
        stack.info.latest_units.clone()
      } else {
        units
      };

      let (
        deployed_units,
        deployed_contents,
        deployed_contents_hash,
        deployed_hash,
        deployed_message,
      ) = if deployed {
        (
          Some(latest_units.clone()),
          Some(file_contents.clone()),
          contents_hash,
          commit_hash.clone(),
          commit_message.clone(),
        )
      } else {
        (
          stack.info.deployed_units,
          stack.info.deployed_contents,
          stack.info.deployed_contents_hash,
          stack.info.deployed_hash,
          stack.info.deployed_message,
        )
      };

      let info = StackInfo {
        deployed_units,
        deployed_contents,
        deployed_contents_hash,
        deployed_hash,
        deployed_message,
        // This deploy wasn't signed.
        deployed_files_hash: None,
        latest_units,
        remote_contents: Some(file_contents),
        remote_errors: Some(remote_errors),
        latest_hash: commit_hash,
        latest_message: commit_message,
        awaiting_signature: None,
        signed_hash: None,
      };

      let info = to_document(&info)
        .context("Failed to serialize stack info to bson")?;

      db_client()
        .stacks
        .update_one(
          doc! { "name": &stack.name },
          doc! { "$set": { "info": info } },
        )
        .await
        .context("Failed to update stack info on db")?;
      anyhow::Ok(())
    };

    if let Err(e) = update_info.await {
      update.push_error_log(
        "Refresh Stack Info",
        format_serror(
          &e.context("Failed to refresh stack info on db").into(),
        ),
      )
    }

    // Ensure cached stack state up to date by updating server cache
    refresh_server_cache(&server, true).await;

    update.finalize();

    // Drop action guard before updating
    // clients to requery action state
    drop(action_guard);
    update_update(update.clone()).await?;

    Ok(update)
  }
}

/// The fields of `StackInfo` a signed deploy stores. What the agent reports
/// is on the signed commit, so the latest files are left to a refresh.
fn signed_info(
  signed: &RemoteStackContents,
  units: Vec<QuadletUnit>,
  files: Vec<FileContents>,
  contents_hash: Option<String>,
  commit_message: Option<String>,
) -> anyhow::Result<Document> {
  let context = "Failed to serialize stack info to bson";
  Ok(doc! {
    "info.deployed_units": to_bson(&units).context(context)?,
    "info.deployed_contents": to_bson(&files).context(context)?,
    "info.deployed_contents_hash": contents_hash,
    // The same commit as the agent's, which can shorten it differently.
    "info.deployed_hash": &signed.hash,
    "info.deployed_message": commit_message,
    "info.deployed_files_hash": files_hash(signed),
  })
}

async fn store_signed(
  as_read: Document,
  info: Document,
) -> anyhow::Result<()> {
  let stored = db_client()
    .stacks
    .update_one(as_read, doc! { "$set": info })
    .await
    .context("Failed to update stack info on db")?;
  if stored.matched_count == 0 {
    return Err(anyhow!(
      "The Stack was changed while it deployed. Deploy it again"
    ));
  }
  Ok(())
}

impl super::BatchExecute for BatchDeployStackIfChanged {
  type Resource = Stack;
  fn single_request(&self, stack: String) -> ExecuteRequest {
    ExecuteRequest::DeployStackIfChanged(DeployStackIfChanged {
      stack,
    })
  }
}

impl Resolve<ExecuteArgs> for BatchDeployStackIfChanged {
  #[instrument(
    "BatchDeployStackIfChanged",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      pattern = self.pattern,
      tags = self.tags.join(","),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs { user, task_id, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<BatchExecutionResponse> {
    Ok(
      super::batch_execute::<BatchDeployStackIfChanged>(
        &self,
        &self.pattern,
        self.tags.clone(),
        user,
      )
      .await?,
    )
  }
}

impl Resolve<ExecuteArgs> for DeployStackIfChanged {
  #[instrument(
    "DeployStackIfChanged",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let (deploy, update) =
      match decide_if_changed(&self, user, update).await? {
        IfChanged::Skip(update) => return Ok(update),
        IfChanged::Deploy(deploy, update) => (deploy, update),
      };
    let update_id = update.id.clone();
    let res = deploy
      .resolve(&ExecuteArgs {
        user: user.clone(),
        update,
        task_id: *task_id,
      })
      .await;
    let Err(e) = res else {
      return res;
    };
    // The caller only holds the Update from before the decision, which
    // has no id, so it can't record the error. Record it here, or the
    // stored Update stays in progress forever.
    let mut update = find_one_by_id(&db_client().updates, &update_id)
      .await
      .context("Failed to query to db")?
      .context("No Update exists with given id")?;
    update.push_error_log(
      "Execution error",
      format_serror(&e.error.into()),
    );
    update.finalize();
    update_update(update.clone()).await?;
    Ok(update)
  }
}

/// Whether the stack's agent counts executable bits in the hash it returns.
/// One that doesn't answer is taken to: then a match only comes from a hash
/// that counted them.
async fn agent_counts_modes(stack: &Stack) -> bool {
  let version = async {
    let server =
      resource::get::<Server>(&stack.config.server_id).await?;
    periphery_client(&server)
      .await?
      .request(GetVersion {})
      .await
  };
  version.await.map(|v| v.modes_hash).unwrap_or(true)
}

/// What `DeployStackIfChanged` decided, before anything deploys.
pub enum IfChanged {
  /// Nothing to deploy: the contents are unchanged, or another action on
  /// the stack is still running. The Update is finalized and not stored.
  Skip(Update),
  /// The stack changed. The Update is stored; run the DeployStack with it.
  Deploy(DeployStack, Update),
}

/// Runs in the request path, so the caller gets either the finished answer
/// or the id of the DeployStack Update to follow.
pub async fn decide_if_changed(
  req: &DeployStackIfChanged,
  user: &User,
  update: &Update,
) -> anyhow::Result<IfChanged> {
  let stack = get_check_permissions::<Stack>(
    &req.stack,
    user,
    PermissionLevel::Execute.into(),
  )
  .await?;

  let mut update = update.clone();

  // A running deploy is not a change. Treating it as one only queued a
  // DeployStack that failed on the busy stack.
  if action_states()
    .stack
    .get_or_insert_default(&stack.id)
    .await
    .busy()?
  {
    update.push_simple_log(
      "Deploy skipped",
      String::from(
        "Another action on this stack is still running. Files that changed after it started deploy on the next run.",
      ),
    );
    update.finalize();
    return Ok(IfChanged::Skip(update));
  }

  let Refreshed {
    latest,
    signed,
    takes_only_signed,
    stack: read_stack,
    ..
  } = refresh_stack_cache(&stack).await?;
  // With the config the files were read by, and what it stored.
  let stack = Stack {
    config: read_stack.config,
    ..resource::get::<Stack>(&stack.id).await?
  };

  let state = stack_status_cache()
    .get(&stack.id)
    .await
    .map(|s| s.curr.state)
    .unwrap_or_default();

  // A host that only takes signed deploys would deploy its signed commit,
  // whatever the latest files are.
  let signed = signed.transpose()?;
  let would_deploy = match &signed {
    Some(signed) => signed.contents.as_ref(),
    None => Some(&latest),
  };
  let unchanged = match would_deploy {
    // DeployStack asks the agent again, and says so if it still can't.
    Some(_) if takes_only_signed.is_none() => false,
    Some(contents) => {
      is_deployed(&stack, contents).await?
        && state == StackState::Running
        // Files that ran before they were signed still get their signed
        // deploy, or the Stack would wait for it for ever.
        && (signed.is_none()
          || stack.info.deployed_files_hash == files_hash(contents))
    }
    None => true,
  };
  if unchanged {
    update.logs.push(match &signed {
      Some(signed)
        if would_deploy.map(files_hash)
          != Some(files_hash(&latest)) =>
      {
        waiting_log(
          "Nothing new is signed for this Stack, so nothing was deployed.",
          &signed.sign,
        )
      }
      _ => Log::simple(
        "Diff stack files",
        String::from("Deploy cancelled after no changes detected."),
      ),
    });
    update.finalize();
    return Ok(IfChanged::Skip(update));
  }

  // Don't actually send it here, let the handler send it after it can set action state.
  // This is usually done in crate::helpers::update::init_execution_update.
  update.id = add_update_without_send(&update).await?;

  Ok(IfChanged::Deploy(
    DeployStack {
      stack: stack.name,
      services: Vec::new(),
      no_cache: false,
    },
    update,
  ))
}

/// Whether these files are what is deployed. The resolved secret values
/// are part of the hash, so a rotated secret also counts as a change.
async fn is_deployed(
  stack: &Stack,
  contents: &RemoteStackContents,
) -> anyhow::Result<bool> {
  if files_hash(contents).is_none() {
    return Ok(false);
  }
  let resolved = if stack.config.skip_secret_interp {
    Default::default()
  } else {
    resolve_stack_secrets(stack, &contents.files, &contents.blobs)
      .await?
  };
  // An agent up to 0.8.10 leaves executable bits out of the hash it
  // returned, so counting them here would never match it.
  let modes =
    contents.executable.is_empty() || agent_counts_modes(stack).await;
  Ok(
    contents.contents_hash(modes, &resolved.hashes)
      == stack.info.deployed_contents_hash,
  )
}

impl super::BatchExecute for BatchPullStack {
  type Resource = Stack;
  fn single_request(&self, stack: String) -> ExecuteRequest {
    ExecuteRequest::PullStack(PullStack {
      stack,
      services: Vec::new(),
    })
  }
}

impl Resolve<ExecuteArgs> for BatchPullStack {
  #[instrument(
    "BatchPullStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      pattern = self.pattern,
      tags = self.tags.join(","),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs { user, task_id, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<BatchExecutionResponse> {
    Ok(
      super::batch_execute::<BatchPullStack>(
        &self,
        &self.pattern,
        self.tags.clone(),
        user,
      )
      .await?,
    )
  }
}

impl Resolve<ExecuteArgs> for PullStack {
  #[instrument(
    "PullStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
      services = format!("{:?}", self.services),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let (mut stack, server) = setup_stack_execution(
      &self.stack,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;

    let mut repo = if !stack.config.linked_repo.is_empty() {
      crate::resource::get::<Repo>(&stack.config.linked_repo)
        .await?
        .into()
    } else {
      None
    };

    // get the action state for the stack (or insert default).
    let action_state =
      action_states().stack.get_or_insert_default(&stack.id).await;

    // Will check to ensure stack not already busy before updating, and return Err if so.
    // The returned guard will set the action state back to default when dropped.
    let action_guard =
      action_state.update(|state| state.pulling = true)?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    let git_token =
      stack_git_token(&mut stack, repo.as_mut()).await?;

    let registry_token = crate::helpers::registry_token(
      &stack.config.registry_provider,
      &stack.config.registry_account,
    ).await.with_context(
      || format!("Failed to get registry token in call to db. Stopping run. | {} | {}", stack.config.registry_provider, stack.config.registry_account),
    )?;

    let quadlet::PullStackResponse { logs } =
      periphery_client(&server)
        .await?
        .request(quadlet::PullStack {
          stack: stack.clone(),
          repo,
          git_token,
          registry_token,
          services: self.services,
        })
        .await?;

    update.logs.extend(logs);

    update.finalize();

    // Drop action guard before updating
    // clients to requery action state
    drop(action_guard);
    update_update(update.clone()).await?;

    Ok(update)
  }
}

impl Resolve<ExecuteArgs> for StartStack {
  #[instrument(
    "StartStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
      services = format!("{:?}", self.services),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    execute_stack_units(
      &self.stack,
      StackUnitAction::Start,
      self.services,
      user,
      |state| state.starting = true,
      update.clone(),
    )
    .await
    .map_err(Into::into)
  }
}

impl Resolve<ExecuteArgs> for RestartStack {
  #[instrument(
    "RestartStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
      services = format!("{:?}", self.services),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    execute_stack_units(
      &self.stack,
      StackUnitAction::Restart,
      self.services,
      user,
      |state| state.restarting = true,
      update.clone(),
    )
    .await
    .map_err(Into::into)
  }
}

impl Resolve<ExecuteArgs> for StopStack {
  #[instrument(
    "StopStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
      services = format!("{:?}", self.services),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    execute_stack_units(
      &self.stack,
      StackUnitAction::Stop,
      self.services,
      user,
      |state| state.stopping = true,
      update.clone(),
    )
    .await
    .map_err(Into::into)
  }
}

impl super::BatchExecute for BatchDestroyStack {
  type Resource = Stack;
  fn single_request(&self, stack: String) -> ExecuteRequest {
    ExecuteRequest::DestroyStack(DestroyStack { stack })
  }
}

impl Resolve<ExecuteArgs> for BatchDestroyStack {
  #[instrument(
    "BatchDestroyStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      pattern = self.pattern,
      tags = self.tags.join(","),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs { user, task_id, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<BatchExecutionResponse> {
    Ok(
      super::batch_execute::<BatchDestroyStack>(
        &self,
        &self.pattern,
        self.tags.clone(),
        user,
      )
      .await?,
    )
  }
}

impl Resolve<ExecuteArgs> for DestroyStack {
  #[instrument(
    "DestroyStack",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      stack = self.stack,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let (stack, server) = setup_stack_execution(
      &self.stack,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;

    // get the action state for the stack (or insert default).
    let action_state =
      action_states().stack.get_or_insert_default(&stack.id).await;

    // Will check to ensure stack not already busy before updating, and return Err if so.
    // The returned guard will set the action state back to default when dropped.
    let action_guard =
      action_state.update(|state| state.destroying = true)?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    let log = periphery_client(&server)
      .await?
      .request(quadlet::DestroyStack {
        stack: stack.name.clone(),
      })
      .await?;

    update.logs.push(log);

    if update.success {
      // Clear the deployed state so the next deploy is a fresh install.
      let info = StackInfo {
        deployed_units: None,
        deployed_contents: None,
        deployed_contents_hash: None,
        deployed_hash: None,
        deployed_message: None,
        deployed_files_hash: None,
        latest_units: stack.info.latest_units,
        remote_contents: stack.info.remote_contents,
        remote_errors: stack.info.remote_errors,
        latest_hash: stack.info.latest_hash,
        latest_message: stack.info.latest_message,
        awaiting_signature: stack.info.awaiting_signature,
        signed_hash: stack.info.signed_hash,
      };
      if let Err(e) = async {
        let info = to_document(&info)
          .context("Failed to serialize stack info to bson")?;
        db_client()
          .stacks
          .update_one(
            doc! { "name": &stack.name },
            doc! { "$set": { "info": info } },
          )
          .await
          .context("Failed to update stack info on db")
      }
      .await
      {
        update.push_error_log(
          "Refresh Stack Info",
          format_serror(&e.into()),
        );
      }
    }

    // Ensure cached stack state up to date by updating server cache
    refresh_server_cache(&server, true).await;

    update.finalize();

    // Drop action guard before updating
    // clients to requery action state
    drop(action_guard);
    update_update(update.clone()).await?;

    Ok(update)
  }
}

#[cfg(test)]
mod tests {
  use periphery_client::api::GetVersionResponse;

  use super::*;

  #[test]
  fn a_signed_deploy_stores_only_what_is_deployed() {
    let signed = RemoteStackContents {
      hash: Some(String::from("aaaaaaaaa")),
      ..Default::default()
    };
    let info = signed_info(
      &signed,
      Vec::new(),
      Vec::new(),
      Some(String::from("contents")),
      None,
    )
    .unwrap();
    assert!(info.keys().all(|key| key.starts_with("info.deployed")));
    assert_eq!(
      info.get_str("info.deployed_hash").unwrap(),
      "aaaaaaaaa"
    );
  }

  #[test]
  fn an_older_agent_does_not_count_modes() {
    let old: GetVersionResponse =
      serde_json::from_str(r#"{"version":"0.8.10"}"#).unwrap();
    assert!(!old.modes_hash);
  }
}
