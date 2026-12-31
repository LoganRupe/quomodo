//! Deploy planning and execution for a quadlet stack.

use std::{
  collections::{BTreeMap, BTreeSet},
  os::unix::fs::PermissionsExt,
  path::{Path, PathBuf},
  time::Duration,
};

use anyhow::{Context, anyhow};
use komodo_client::entities::{stack::QuadletKind, update::Log};

use super::{sha256_hex, state::StackState, unit::base_name};
use crate::{config::periphery_config, podman, systemd};
use quadlet::prepare::Prepared;

/// What the deploy will do to systemd units.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
  /// Services of units that were installed before and are gone now.
  pub stop_removed: Vec<String>,
  /// Services to `systemctl start` (new runnable units).
  pub start: Vec<String>,
  /// Services to `systemctl restart` (changed runnable units, or dependents of changed ones).
  pub restart: Vec<String>,
  /// Services among `start` / `restart` which must stay active: the
  /// runnable ones. A `.build` / `.image` service, or a container with
  /// `Type=oneshot` such as a timer-started backup, exits when done;
  /// `systemctl` waits for it and already fails if it fails.
  pub wait: Vec<String>,
  /// The stack's `Type=oneshot` services, which are left out of `wait`.
  pub oneshot: BTreeSet<String>,
  /// Human readable reasons, for the log.
  pub reasons: Vec<String>,
  /// Warnings about changes systemd will not apply on its own.
  pub warnings: Vec<String>,
  /// The stack's other runnable services. Any of them that failed or
  /// never started is started too, so a unit that could not start last
  /// time (its network was not there yet, or its start was cut short)
  /// does not stay down because its files have not changed since.
  pub ensure: Vec<String>,
  /// How long `systemctl start` / `restart` may take.
  pub timeout: Duration,
  /// `.build` units to rebuild without the layer cache before anything
  /// restarts (`no_cache`).
  pub rebuild: Vec<Rebuild>,
}

/// A `.build` to run once with `--no-cache`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rebuild {
  /// The unit file, relative to the stack directory.
  pub file: String,
  /// Its service, eg `app-build.service`.
  pub service: String,
  /// The image tag it makes.
  pub image: String,
  /// Containers using the image that restart only if they don't run
  /// the rebuilt image already. Ones restarting anyway are not listed.
  pub dependents: Vec<Dependent>,
  /// Whether this deploy changed the build's files. If the rebuild
  /// fails, the build and its dependents then restart as in a deploy
  /// without `no_cache`, so the saved state never claims a change that
  /// nothing restarted for.
  pub inputs_changed: bool,
}

/// A container a [Rebuild] may restart.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Dependent {
  /// Its service, eg `app.service`.
  pub service: String,
  /// Its container name.
  pub container: String,
}

const ONE_SHOT: &str = "one-shot, not started: the new file applies from its next run, started by its timer or a unit that needs it";

/// Decide which units to (re)start.
///
/// - `services` non-empty restricts restarts to those unit files (and forces them).
/// - a changed `.pod` restarts the pod service; members follow via BindsTo.
/// - a changed `.network` / `.volume` / `.image` / `.build` restarts every
///   unit referencing it, plus its own service.
/// - a changed `.container` / `.kube` restarts only itself.
/// - a changed or removed non-unit file, or one that gained or lost its
///   executable bit, restarts the units that read it:
///   bind-mount sources, and `.build` contexts minus what the build's
///   `.containerignore` / `.dockerignore` leaves out (a rebuild restarts
///   the image's dependents).
/// - a unit referencing a changed podman secret restarts.
/// - a `Type=oneshot` unit without `RemainAfterExit=yes` is only started
///   when named in `services`.
/// - `no_cache` rebuilds every `.build` in scope without the layer cache
///   (see [Rebuild]): all of them with `services` empty, else the named
///   `.build` units and the ones the named units' `Image=` points at.
pub fn plan(
  prepared: &Prepared,
  previous: Option<&StackState>,
  services: &[String],
  no_cache: bool,
) -> Plan {
  let (mut plan, changed) =
    plan_changes(prepared, previous, services);
  if no_cache {
    add_rebuilds(&mut plan, prepared, &changed, services);
  }
  plan
}

/// The plan, and the unit files that would restart for a change of
/// their own or of what they use, before `services` limits them.
fn plan_changes(
  prepared: &Prepared,
  previous: Option<&StackState>,
  services: &[String],
) -> (Plan, BTreeSet<String>) {
  let mut plan = Plan {
    timeout: super::unit::start_timeout(
      &prepared.units,
      systemd::SYSTEMCTL_TIMEOUT,
    ),
    ..Default::default()
  };
  let units = &prepared.units;
  plan.oneshot = units
    .iter()
    .filter(|u| u.oneshot)
    .map(|u| u.unit.service.clone())
    .collect();
  let by_file = units
    .iter()
    .map(|u| (u.unit.file.as_str(), u))
    .collect::<BTreeMap<_, _>>();

  let new_hashes = prepared
    .write
    .iter()
    .map(|(p, c)| (p.clone(), sha256_hex(c)))
    .chain(prepared.blobs.iter().map(|(p, h)| (p.clone(), h.clone())))
    .collect::<BTreeMap<_, _>>();

  let Some(previous) = previous else {
    // No saved state: either a first deploy or the state file was lost while
    // units may still be running. Restart, which also starts inactive units.
    plan.reasons.push(String::from(
      "No deploy state for this stack: restarting every runnable unit",
    ));
    plan.restart = units
      .iter()
      .filter(|u| u.unit.kind.is_runnable())
      .filter(|u| {
        if u.runs_and_exits() {
          plan.reasons.push(format!("{}: {ONE_SHOT}", u.unit.file));
        }
        !u.runs_and_exits()
      })
      .map(|u| u.unit.service.clone())
      .collect();
    plan.restart.sort();
    plan.restart.dedup();
    plan.wait = plan
      .restart
      .iter()
      .filter(|s| !plan.oneshot.contains(*s))
      .cloned()
      .collect();
    let all = units.iter().map(|u| u.unit.file.clone()).collect();
    return (plan, all);
  };

  // Removed units
  for file in &previous.units {
    if !by_file.contains_key(file.as_str())
      && let Some(kind) = QuadletKind::from_file_name(base_name(file))
      && kind.is_runnable()
    {
      let stem = super::unit::stem(base_name(file));
      plan.stop_removed.push(kind.service_name(stem));
      plan.reasons.push(format!("{file}: removed, stopping"));
    }
  }

  // Changed unit files
  let mut changed_units = BTreeSet::<&str>::new();
  for u in units {
    let file = u.unit.file.as_str();
    match (previous.files.get(file), new_hashes.get(file)) {
      (Some(old), Some(new)) if old == new => {}
      (Some(_), _) => {
        changed_units.insert(file);
        plan.reasons.push(format!("{file}: contents changed"));
      }
      (None, _) => {
        changed_units.insert(file);
        plan.reasons.push(format!("{file}: new unit"));
      }
    }
  }

  // Changed or removed non-unit files restart the units that read them.
  // Gaining or losing the executable bit is a change too.
  let mode_changed = |path: &String| {
    previous.executable.as_ref().is_some_and(|executable| {
      executable.contains(path) != prepared.executable.contains(path)
    })
  };
  let changed_files = new_hashes
    .iter()
    .filter(|(path, hash)| {
      previous.files.get(*path) != Some(*hash) || mode_changed(path)
    })
    .map(|(path, _)| path.as_str())
    .chain(
      previous
        .files
        .keys()
        .filter(|path| !new_hashes.contains_key(*path))
        .map(String::as_str),
    )
    .filter(|path| {
      QuadletKind::from_file_name(base_name(path)).is_none()
    })
    .collect::<BTreeSet<_>>();
  for path in changed_files {
    let mut mounted = false;
    for u in units.iter().filter(|u| u.reads(path, &prepared.write)) {
      mounted = true;
      if changed_units.insert(u.unit.file.as_str()) {
        plan.reasons.push(format!(
          "{}: {} changed file {path}",
          u.unit.file,
          if u.unit.kind == QuadletKind::Build {
            "build context has"
          } else {
            "mounts"
          }
        ));
      }
    }
    if !mounted {
      plan.warnings.push(format!(
        "{path}: changed, but no unit in this stack mounts or builds from it, so nothing restarts for it"
      ));
    }
  }

  // Units referencing changed secrets
  let changed_secrets = prepared
    .secret_hashes
    .iter()
    .filter(|(name, hash)| previous.secrets.get(*name) != Some(*hash))
    .map(|(name, _)| name.as_str())
    .collect::<BTreeSet<_>>();
  for u in units {
    if u
      .secrets
      .iter()
      .any(|s| changed_secrets.contains(s.as_str()))
      && changed_units.insert(u.unit.file.as_str())
    {
      plan.reasons.push(format!(
        "{}: references a changed secret",
        u.unit.file
      ));
    }
  }

  // Forced services
  let forced = services
    .iter()
    .filter_map(|s| named_unit(units, s))
    .map(|u| u.unit.file.as_str())
    .collect::<BTreeSet<_>>();

  // Expand to dependents of changed non-runnable units. `changed` leaves
  // out units that restart only because a `.build` they use changed: a
  // `no_cache` deploy restarts those only if the rebuilt image differs.
  let mut to_restart = BTreeSet::<&str>::new();
  let mut changed = BTreeSet::<String>::new();
  for file in &changed_units {
    let Some(u) = by_file.get(file) else { continue };
    match u.unit.kind {
      QuadletKind::Container
      | QuadletKind::Kube
      | QuadletKind::Pod => {
        to_restart.insert(file);
      }
      QuadletKind::Network | QuadletKind::Volume => {
        to_restart.insert(file);
        plan.warnings.push(format!(
          "{file}: podman does not recreate an existing {}; remove it by hand for the change to apply",
          u.unit.kind
        ));
        for d in units
          .iter()
          .filter(|d| d.deps.iter().any(|dep| dep == file))
        {
          changed.insert(d.unit.file.clone());
          if to_restart.insert(d.unit.file.as_str()) {
            plan.reasons.push(format!(
              "{}: depends on changed {file}",
              d.unit.file
            ));
          }
        }
      }
      QuadletKind::Image | QuadletKind::Build => {
        to_restart.insert(file);
        let via_build = u.unit.kind == QuadletKind::Build;
        for d in units
          .iter()
          .filter(|d| d.deps.iter().any(|dep| dep == file))
        {
          if !via_build {
            changed.insert(d.unit.file.clone());
          }
          if to_restart.insert(d.unit.file.as_str()) {
            plan.reasons.push(format!(
              "{}: depends on changed {file}",
              d.unit.file
            ));
          }
        }
      }
    }
  }
  changed.extend(changed_units.iter().map(|f| f.to_string()));
  if !services.is_empty() {
    // Restrict to the requested units, but always include them.
    to_restart.retain(|f| forced.contains(f));
    for f in &forced {
      if to_restart.insert(f) {
        plan.reasons.push(format!("{f}: restart requested"));
      }
    }
  }

  // A one-shot runs when its timer, or a unit that needs it, starts it.
  // Restarting it here would run it, or cut short a run in progress.
  let one_shots = to_restart
    .iter()
    .filter(|f| {
      !forced.contains(*f)
        && by_file.get(*f).is_some_and(|u| u.runs_and_exits())
    })
    .copied()
    .collect::<Vec<_>>();
  for f in one_shots {
    to_restart.remove(f);
    plan.reasons.push(format!("{f}: {ONE_SHOT}"));
  }

  // A container whose pod is restarting follows the pod.
  let restarting_pods = to_restart
    .iter()
    .filter(|f| {
      by_file
        .get(*f)
        .map(|u| u.unit.kind == QuadletKind::Pod)
        .unwrap_or(false)
    })
    .map(|f| f.to_string())
    .collect::<BTreeSet<_>>();
  to_restart.retain(|f| {
    by_file
      .get(f)
      .and_then(|u| u.unit.pod.as_deref())
      .map(|pod| !restarting_pods.contains(pod))
      .unwrap_or(true)
  });

  for file in to_restart {
    let Some(u) = by_file.get(file) else { continue };
    let service = u.unit.service.clone();
    if u.unit.kind.is_runnable() && !u.oneshot {
      plan.wait.push(service.clone());
    }
    if previous.units.iter().any(|f| f == file) {
      plan.restart.push(service);
    } else {
      plan.start.push(service);
    }
  }
  plan.start.sort();
  plan.start.dedup();
  plan.restart.sort();
  plan.restart.dedup();
  plan.wait.sort();
  plan.wait.dedup();
  if services.is_empty() {
    plan.ensure = units
      .iter()
      .filter(|u| u.unit.kind.is_runnable() && !u.runs_and_exits())
      .map(|u| u.unit.service.clone())
      .filter(|s| {
        !plan.start.contains(s) && !plan.restart.contains(s)
      })
      .collect();
    plan.ensure.sort();
    plan.ensure.dedup();
  }
  (plan, changed)
}

/// The unit a `services` entry names: its file, file name, stem or
/// service.
fn named_unit<'a>(
  units: &'a [quadlet::unit::ParsedUnit],
  name: &str,
) -> Option<&'a quadlet::unit::ParsedUnit> {
  units.iter().find(|u| {
    u.unit.file == name
      || base_name(&u.unit.file) == name
      || super::unit::stem(base_name(&u.unit.file)) == name
      || u.unit.service == name
  })
}

/// Fill `plan.rebuild` for a `no_cache` deploy. The rebuild runs before
/// the restarts, so a rebuilt `.build` leaves `restart` / `start`. A
/// service that restarts only because it uses the image moves to the
/// rebuild's dependents and restarts only if the image changed.
fn add_rebuilds(
  plan: &mut Plan,
  prepared: &Prepared,
  changed: &BTreeSet<String>,
  services: &[String],
) {
  let units = &prepared.units;
  let is_build = |u: &&quadlet::unit::ParsedUnit| {
    u.unit.kind == QuadletKind::Build
  };
  let builds = if services.is_empty() {
    units.iter().filter(is_build).collect::<Vec<_>>()
  } else {
    let mut builds = Vec::new();
    for named in services.iter().filter_map(|s| named_unit(units, s))
    {
      let uses = units.iter().filter(is_build).filter(|b| {
        b.unit.file == named.unit.file || uses_build(named, b)
      });
      for b in uses {
        if !builds.contains(&b) {
          builds.push(b);
        }
      }
    }
    builds
  };
  if builds.is_empty() {
    plan.reasons.push(String::from(
      "Rebuild without cache requested, but no .build unit is in scope",
    ));
    return;
  }
  let restarting_pods = units
    .iter()
    .filter(|u| {
      u.unit.kind == QuadletKind::Pod
        && plan.restart.contains(&u.unit.service)
    })
    .map(|u| u.unit.file.as_str())
    .collect::<BTreeSet<_>>();
  let forced = services
    .iter()
    .filter_map(|s| named_unit(units, s))
    .map(|u| u.unit.file.as_str())
    .collect::<BTreeSet<_>>();
  let mut conditional = BTreeSet::new();
  for b in builds {
    let service = b.unit.service.clone();
    plan.restart.retain(|s| *s != service);
    plan.start.retain(|s| *s != service);
    plan.reasons.push(format!(
      "{}: rebuild without cache requested",
      b.unit.file
    ));
    let mut dependents = Vec::new();
    for d in units.iter().filter(|d| uses_build(d, b)) {
      let file = d.unit.file.as_str();
      if !d.unit.kind.is_runnable()
        || (!services.is_empty() && !forced.contains(file))
        || (d.runs_and_exits() && !forced.contains(file))
        || d
          .unit
          .pod
          .as_deref()
          .is_some_and(|p| restarting_pods.contains(p))
        || changed.contains(file)
      {
        continue;
      }
      dependents.push(Dependent {
        service: d.unit.service.clone(),
        container: d.unit.name.clone(),
      });
      conditional.insert(d.unit.service.clone());
    }
    plan.rebuild.push(Rebuild {
      inputs_changed: changed.contains(&b.unit.file),
      file: b.unit.file.clone(),
      service,
      image: b.unit.name.clone(),
      dependents,
    });
  }
  plan.restart.retain(|s| !conditional.contains(s));
  plan.start.retain(|s| !conditional.contains(s));
  plan.wait.retain(|s| !conditional.contains(s));
}

/// Whether `unit`'s `Image=` names the `.build` unit `build`.
fn uses_build(
  unit: &quadlet::unit::ParsedUnit,
  build: &quadlet::unit::ParsedUnit,
) -> bool {
  let by_unit = unit.deps.iter().any(|dep| {
    dep == &build.unit.file || dep == base_name(&build.unit.file)
  }) && unit.unit.image.ends_with(".build");
  if by_unit {
    return true;
  }
  if unit.unit.kind == QuadletKind::Build
    || unit.unit.image.is_empty()
  {
    return false;
  }
  let image = quadlet::unit::normalize_image(&unit.unit.image);
  quadlet::unit::build_tags(&build.unit)
    .any(|tag| quadlet::unit::normalize_image(tag) == image)
}

/// Write the prepared files under the target directory, copy the blobs
/// from the run directory, and remove files which are no longer part of
/// the stack. Every file takes its mode from the run directory, so an
/// executable in a build context stays executable.
/// Returns the installed file hashes.
pub async fn write_files(
  target: &Path,
  source: &Path,
  prepared: &Prepared,
  logs: &mut Vec<Log>,
) -> anyhow::Result<BTreeMap<String, String>> {
  tokio::fs::create_dir_all(target).await.with_context(|| {
    format!("Failed to create {}", target.display())
  })?;

  // Remove stale files.
  let existing = super::read_installed_files(target).await?;
  let mut removed = Vec::new();
  for rel in existing
    .files
    .iter()
    .map(|f| &f.path)
    .chain(existing.blobs.iter().map(|b| &b.path))
  {
    if !prepared.write.contains_key(rel)
      && !prepared.blobs.contains_key(rel)
    {
      let path = target.join(rel);
      tokio::fs::remove_file(&path).await.with_context(|| {
        format!("Failed to remove {}", path.display())
      })?;
      removed.push(rel.clone());
    }
  }
  let existing_blobs = existing
    .blobs
    .iter()
    .map(|b| (b.path.as_str(), b.sha256.as_str()))
    .collect::<BTreeMap<_, _>>();

  let mut hashes = BTreeMap::new();
  let mut written = Vec::new();
  let mut modes = Vec::new();
  for (rel, contents) in &prepared.write {
    let path = target_path(target, rel).await?;
    let current = tokio::fs::read_to_string(&path).await.ok();
    if current.as_deref() != Some(contents.as_str()) {
      let tmp = tmp_path(&path);
      tokio::fs::write(&tmp, contents).await.with_context(|| {
        format!("Failed to write {}", tmp.display())
      })?;
      tokio::fs::rename(&tmp, &path).await.with_context(|| {
        format!("Failed to move {} into place", tmp.display())
      })?;
      written.push(rel.clone());
    }
    if copy_mode(&source.join(rel), &path).await? {
      modes.push(rel.clone());
    }
    hashes.insert(rel.clone(), sha256_hex(contents));
  }
  for (rel, sha256) in &prepared.blobs {
    let path = target_path(target, rel).await?;
    if existing_blobs.get(rel.as_str()) != Some(&sha256.as_str()) {
      let from = source.join(rel);
      let tmp = tmp_path(&path);
      tokio::fs::copy(&from, &tmp).await.with_context(|| {
        format!(
          "Failed to copy {} to {}",
          from.display(),
          tmp.display()
        )
      })?;
      tokio::fs::rename(&tmp, &path).await.with_context(|| {
        format!("Failed to move {} into place", tmp.display())
      })?;
      written.push(rel.clone());
    }
    if copy_mode(&source.join(rel), &path).await? {
      modes.push(rel.clone());
    }
    hashes.insert(rel.clone(), sha256.clone());
  }
  modes.retain(|rel| !written.contains(rel));

  let mut msg = format!("Target directory: {}", target.display());
  if !written.is_empty() {
    msg.push_str(&format!("\nWritten: {}", written.join(", ")));
  }
  if !modes.is_empty() {
    msg.push_str(&format!("\nMode changed: {}", modes.join(", ")));
  }
  if !removed.is_empty() {
    msg.push_str(&format!("\nRemoved: {}", removed.join(", ")));
  }
  if written.is_empty() && modes.is_empty() && removed.is_empty() {
    msg.push_str("\nNo file changes");
  }
  logs.push(Log::simple("Write Stack Files", msg));
  Ok(hashes)
}

/// The install path for a stack file, with its parent directory created.
async fn target_path(
  target: &Path,
  rel: &str,
) -> anyhow::Result<PathBuf> {
  if rel.contains("..") {
    return Err(anyhow!("Refusing to write path with '..': {rel}"));
  }
  let path = target.join(rel);
  if let Some(parent) = path.parent() {
    tokio::fs::create_dir_all(parent).await.with_context(|| {
      format!("Failed to create {}", parent.display())
    })?;
  }
  Ok(path)
}

fn tmp_path(path: &Path) -> PathBuf {
  // No file of the Stack can have this name.
  path
    .with_file_name(format!(".{}.quomodo-tmp", uuid::Uuid::new_v4()))
}

/// Give `to` the permission bits of `from`. Returns whether they differed.
async fn copy_mode(from: &Path, to: &Path) -> anyhow::Result<bool> {
  let Ok(from_meta) = tokio::fs::metadata(from).await else {
    return Ok(false);
  };
  let mode = from_meta.permissions().mode() & 0o7777;
  let current = tokio::fs::metadata(to)
    .await
    .with_context(|| format!("Failed to stat {}", to.display()))?
    .permissions()
    .mode()
    & 0o7777;
  if current != mode {
    tokio::fs::set_permissions(
      to,
      std::fs::Permissions::from_mode(mode),
    )
    .await
    .with_context(|| format!("Failed to chmod {}", to.display()))?;
  }
  Ok(current != mode)
}

/// Create / replace the stack's podman secrets. Values never touch the log.
pub async fn create_secrets(
  prepared: &Prepared,
  previous: Option<&StackState>,
  logs: &mut Vec<Log>,
) -> anyhow::Result<()> {
  let mut created = Vec::new();
  for (name, value) in &prepared.secrets {
    let unchanged = previous
      .and_then(|p| p.secrets.get(name))
      .map(|h| Some(h) == prepared.secret_hashes.get(name))
      .unwrap_or(false);
    if unchanged {
      continue;
    }
    podman::secret_create(name, value).await?;
    created.push(name.clone());
  }
  // Remove secrets from the previous deploy which are no longer referenced.
  let mut removed = Vec::new();
  if let Some(previous) = previous {
    for name in previous.secrets.keys() {
      if !prepared.secrets.contains_key(name) {
        let log = podman::secret_rm(name).await;
        if log.success {
          removed.push(name.clone());
        } else {
          warn!(
            "Failed to remove stale secret {name} | {}",
            log.stderr
          );
        }
      }
    }
  }
  let msg = match (created.is_empty(), removed.is_empty()) {
    (true, true) => String::from("No secret changes"),
    _ => format!(
      "Created / replaced: {}\nRemoved: {}",
      if created.is_empty() {
        "-".into()
      } else {
        created.join(", ")
      },
      if removed.is_empty() {
        "-".into()
      } else {
        removed.join(", ")
      },
    ),
  };
  logs.push(Log::simple("Podman Secrets", msg));
  Ok(())
}

/// The file name of the drop-in a `no_cache` rebuild adds for the length
/// of the build.
pub const NO_CACHE_DROP_IN: &str = "quomodo-no-cache.conf";

/// Where the `no_cache` drop-in for the `.build` at `file` goes: in
/// `<unit>.d` at the top of the agent's quadlet directory `root`, which
/// quadlet reads drop-ins from for a unit in any of its subdirectories
/// (podman 5.2 doesn't read them from `/run/containers/systemd`). Not
/// in the stack's directory: there it would be in the build context of a
/// `.build` whose context is the unit's directory, and in the image.
pub fn no_cache_drop_in(root: &Path, file: &str) -> PathBuf {
  root
    .join(format!("{}.d", base_name(file)))
    .join(NO_CACHE_DROP_IN)
}

/// Run each `.build` in `plan.rebuild` once with `--no-cache`, through a
/// quadlet drop-in adding `PodmanArgs=--no-cache` that is removed right
/// after. Adds each dependent whose container doesn't run the rebuilt
/// image to `restart` (and `wait`), so one left on an old image by an
/// earlier failed deploy restarts too. On a failure, the builds not done
/// whose files changed restart with their dependents, as in a deploy
/// without `no_cache`. Returns false if a rebuild failed.
async fn rebuild_images(
  plan: &Plan,
  restart: &mut Vec<String>,
  wait: &mut Vec<String>,
  logs: &mut Vec<Log>,
) -> bool {
  let start_ts = komodo_client::entities::komodo_timestamp();
  let mut out = Vec::new();
  let mut failed = None;
  for (i, rebuild) in plan.rebuild.iter().enumerate() {
    if let Err(RebuildFailed { built, error }) =
      rebuild_one(plan, rebuild, restart, wait, &mut out).await
    {
      out.push(format!("{}: {error:#}", rebuild.file));
      failed = Some(rebuild.service.clone());
      // Only builds that didn't run fall back; a build that ran, or found
      // a drop-in it didn't write, doesn't run again.
      let rest = if built { i + 1 } else { i };
      for r in
        plan.rebuild[rest..].iter().filter(|r| r.inputs_changed)
      {
        out.push(format!(
          "{}: its files changed, restarting it and its dependents with the cache",
          r.file
        ));
        restart.push(r.service.clone());
        for Dependent { service, .. } in &r.dependents {
          restart.push(service.clone());
          if !plan.oneshot.contains(service) {
            wait.push(service.clone());
          }
        }
      }
      break;
    }
    out.push(String::new());
  }
  restart.sort();
  restart.dedup();
  wait.sort();
  wait.dedup();
  let mut log = Log {
    stage: String::from("Rebuild Images"),
    start_ts,
    end_ts: komodo_client::entities::komodo_timestamp(),
    success: failed.is_none(),
    ..Default::default()
  };
  if failed.is_some() {
    log.stderr = out.join("\n").trim_end().to_string();
  } else {
    log.stdout = out.join("\n").trim_end().to_string();
  }
  logs.push(log);
  if let Some(service) = failed {
    push_journals(&[service], logs).await;
    return false;
  }
  true
}

/// Why [rebuild_one] failed. `built` is true once the build has run, or
/// when it must not run with the cache instead (a drop-in it didn't write).
struct RebuildFailed {
  built: bool,
  error: anyhow::Error,
}

/// A file already at the drop-in path.
#[derive(Debug)]
struct DropInExists(PathBuf);

impl std::fmt::Display for DropInExists {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "{} already exists. A rebuild interrupted by an agent restart can leave it; check no rebuild is running, remove it, and deploy again",
      self.0.display()
    )
  }
}

impl std::error::Error for DropInExists {}

/// The drop-in paths of `plan`'s rebuilds that already hold a file. A
/// deploy checks this before it changes anything.
pub fn drop_in_collisions(plan: &Plan) -> Vec<String> {
  plan
    .rebuild
    .iter()
    .map(|r| {
      no_cache_drop_in(&periphery_config().quadlet_dir, &r.file)
    })
    .filter(|p| p.symlink_metadata().is_ok())
    .map(|p| DropInExists(p).to_string())
    .collect()
}

/// Rebuild one image and queue the restarts it needs.
async fn rebuild_one(
  plan: &Plan,
  rebuild: &Rebuild,
  restart: &mut Vec<String>,
  wait: &mut Vec<String>,
  out: &mut Vec<String>,
) -> Result<(), RebuildFailed> {
  let before = podman::image_id(&rebuild.image).await;
  run_without_cache(rebuild, plan.timeout, out)
    .await
    .map_err(|error| RebuildFailed {
      built: error.downcast_ref::<DropInExists>().is_some(),
      error,
    })?;
  let built = |error| RebuildFailed { built: true, error };
  let after = podman::image_id(&rebuild.image)
    .await
    .with_context(|| {
      format!(
        "the build succeeded but {} is not in local storage",
        rebuild.image
      )
    })
    .map_err(built)?;
  out.push(format!(
    "{}: {} -> {}",
    rebuild.image,
    before.as_deref().map(short_id).unwrap_or("none"),
    short_id(&after),
  ));
  let mut queue = Vec::new();
  for Dependent { service, container } in &rebuild.dependents {
    match podman::container_image_id(container)
      .await
      .map_err(built)?
    {
      Some(id) if full_id(&id) == full_id(&after) => {
        out.push(format!(
          "image unchanged ({}), {service} not restarted",
          short_id(&after)
        ));
        continue;
      }
      Some(_) => {
        out.push(format!("image changed, restarting {service}"))
      }
      None => out.push(format!(
        "no container {container}, starting {service}"
      )),
    }
    queue.push(service);
  }
  for service in queue {
    restart.push(service.clone());
    if !plan.oneshot.contains(service) {
      wait.push(service.clone());
    }
  }
  Ok(())
}

/// What the `no_cache` drop-in holds. `RemainAfterExit=yes` keeps the
/// build's service active once it has run, so restarting a container that
/// `Requires=` it doesn't run the build again, with the cache, after the
/// drop-in is gone. The service stays active until it is next restarted or
/// stopped, as a deploy that rebuilds it does.
const NO_CACHE_DROP_IN_CONTENTS: &str =
  "[Build]\nPodmanArgs=--no-cache\n[Service]\nRemainAfterExit=yes\n";

/// Run the build's service with the no-cache drop-in in place, then remove
/// the drop-in whatever happened. The service is stopped first, without
/// stopping the containers that `Requires=` it, so `start` runs it again
/// even if it is still active; `start` also starts what the build needs
/// (its network, say), where `restart` would carry over to the containers.
async fn run_without_cache(
  rebuild: &Rebuild,
  timeout: Duration,
  out: &mut Vec<String>,
) -> anyhow::Result<()> {
  let drop_in =
    no_cache_drop_in(&periphery_config().quadlet_dir, &rebuild.file);
  let dir = drop_in.parent().context("drop-in has no parent")?;
  tokio::fs::create_dir_all(dir)
    .await
    .with_context(|| format!("Failed to create {}", dir.display()))?;
  // Never overwrite, and so never remove, a file already there, even one
  // an interrupted rebuild left: nothing proves which it is.
  let created = tokio::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&drop_in)
    .await;
  match created {
    Ok(mut file) => {
      use tokio::io::AsyncWriteExt;
      let written = async {
        file.write_all(NO_CACHE_DROP_IN_CONTENTS.as_bytes()).await?;
        file.flush().await
      }
      .await;
      if let Err(e) = written {
        let _ = tokio::fs::remove_file(&drop_in).await;
        return Err(e).with_context(|| {
          format!("Failed to write {}", drop_in.display())
        });
      }
    }
    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
      return Err(DropInExists(drop_in).into());
    }
    Err(e) => {
      return Err(e).with_context(|| {
        format!("Failed to create {}", drop_in.display())
      });
    }
  }
  let result = async {
    let reload = systemd::daemon_reload().await;
    if !reload.success {
      return Err(anyhow!("daemon-reload failed: {}", reload.stderr));
    }
    let command = systemd::exec_start(&rebuild.service)
      .await
      .unwrap_or_default();
    if !no_cache_enabled(&command) {
      return Err(anyhow!(
        "quadlet did not apply the drop-in {}. ExecStart: {command}",
        drop_in.display()
      ));
    }
    out.push(format!("{}: {command}", rebuild.file));
    let services = std::slice::from_ref(&rebuild.service);
    let log = systemd::systemctl(
      "Rebuild Image",
      "stop --job-mode=ignore-dependencies",
      services,
      timeout,
    )
    .await;
    if !log.success {
      return Err(anyhow!(
        "systemctl stop {} failed: {}",
        rebuild.service,
        log.stderr.trim()
      ));
    }
    let log =
      systemd::systemctl("Rebuild Image", "start", services, timeout)
        .await;
    if !log.success {
      return Err(anyhow!(
        "systemctl start {} failed: {}",
        rebuild.service,
        log.stderr.trim()
      ));
    }
    Ok(())
  }
  .await;
  let removed = match tokio::fs::remove_file(&drop_in).await {
    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
    _ => Ok(()),
  };
  // Leaves `<unit>.d` if something else is in it.
  let _ = tokio::fs::remove_dir(dir).await;
  let reload = systemd::daemon_reload().await;
  removed.with_context(|| {
    format!("Failed to remove {}", drop_in.display())
  })?;
  if !reload.success {
    return Err(anyhow!(
      "daemon-reload after removing the drop-in failed: {}",
      reload.stderr
    ));
  }
  result
}

/// Whether a `podman build` command line builds without cache: its last
/// `--no-cache` flag, as podman reads it, is on.
fn no_cache_enabled(command: &str) -> bool {
  command
    .split_whitespace()
    .filter_map(|arg| match arg {
      "--no-cache" => Some(true),
      _ => arg
        .strip_prefix("--no-cache=")
        .map(|v| matches!(v, "true" | "1" | "yes")),
    })
    .next_back()
    .unwrap_or(false)
}

/// An image ID without its `sha256:` prefix.
fn full_id(id: &str) -> &str {
  id.strip_prefix("sha256:").unwrap_or(id)
}

/// The first 12 characters of an image ID, as podman shows it.
fn short_id(id: &str) -> &str {
  let id = full_id(id);
  &id[..id.len().min(12)]
}

/// Apply the plan. Returns Ok(false) when a unit failed to come up or a
/// rebuild without cache failed.
pub async fn apply(
  plan: &Plan,
  logs: &mut Vec<Log>,
) -> anyhow::Result<bool> {
  if !plan.reasons.is_empty() || !plan.warnings.is_empty() {
    let mut msg = plan.reasons.join("\n");
    if !plan.warnings.is_empty() {
      msg.push_str("\nWarnings:\n");
      msg.push_str(&plan.warnings.join("\n"));
    }
    logs.push(Log::simple("Deploy Plan", msg));
  }

  if !plan.stop_removed.is_empty() {
    let log = systemd::systemctl(
      "Stop Removed Units",
      "stop",
      &plan.stop_removed,
      systemd::SYSTEMCTL_TIMEOUT,
    )
    .await;
    // Stopping a unit that is already gone is not fatal.
    logs.push(log);
  }

  let reload = systemd::daemon_reload().await;
  let ok = reload.success;
  logs.push(reload);
  if !ok {
    return Ok(false);
  }

  let mut restart = plan.restart.clone();
  let mut wait = plan.wait.clone();
  // A failed rebuild still lets the other restarts run: the state saved
  // after this deploy says they are done.
  let rebuilt = plan.rebuild.is_empty()
    || rebuild_images(plan, &mut restart, &mut wait, logs).await;

  if !restart.is_empty() {
    let log = systemd::systemctl(
      "Restart Units",
      "restart",
      &restart,
      plan.timeout,
    )
    .await;
    let ok = log.success;
    logs.push(log);
    if !ok {
      push_journals(&restart, logs).await;
      return Ok(false);
    }
  }
  let mut start = plan.start.clone();
  let mut down = Vec::new();
  for service in &plan.ensure {
    if systemd::needs_start(service).await {
      down.push(service.clone());
    }
  }
  if !down.is_empty() {
    logs.push(Log::simple(
      "Units Not Running",
      format!(
        "Failed or never started, starting: {}",
        down.join(", ")
      ),
    ));
    start.extend(down.iter().cloned());
    wait
      .extend(down.into_iter().filter(|s| !plan.oneshot.contains(s)));
  }
  if !start.is_empty() {
    let log = systemd::systemctl(
      "Start Units",
      "start",
      &start,
      plan.timeout,
    )
    .await;
    let ok = log.success;
    logs.push(log);
    if !ok {
      push_journals(&start, logs).await;
      return Ok(false);
    }
  }

  let touched = restart
    .iter()
    .chain(start.iter())
    .cloned()
    .collect::<Vec<_>>();
  if touched.is_empty() {
    logs.push(Log::simple(
      "Units",
      String::from("No units needed a restart"),
    ));
    return Ok(rebuilt);
  }
  wait.sort();
  wait.dedup();
  let failed =
    systemd::wait_active(&wait, Duration::from_secs(20)).await;
  if failed.is_empty() {
    logs.push(Log::simple(
      "Units",
      format!(
        "Active: {}",
        if wait.is_empty() {
          String::from("-")
        } else {
          wait.join(", ")
        }
      ),
    ));
    Ok(rebuilt)
  } else {
    logs.push(Log::error(
      "Units",
      format!("Not active after start: {}", failed.join(", ")),
    ));
    push_journals(&failed, logs).await;
    Ok(false)
  }
}

async fn push_journals(units: &[String], logs: &mut Vec<Log>) {
  for unit in units {
    let journal = systemd::journal_tail(unit, 40).await;
    logs.push(Log::error(&format!("journalctl -u {unit}"), journal));
  }
}

/// Everything the deploy needs to remember for next time.
pub fn next_state(
  files: BTreeMap<String, String>,
  prepared: &Prepared,
) -> StackState {
  StackState {
    files,
    executable: Some(prepared.executable.clone()),
    secrets: prepared.secret_hashes.clone(),
    units: prepared
      .units
      .iter()
      .map(|u| u.unit.file.clone())
      .collect(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::quadlet::unit::parse_unit;

  fn prepared(
    files: &[(&str, &str)],
    secrets: &[(&str, &str)],
  ) -> Prepared {
    let mut p = Prepared::default();
    for (path, contents) in files {
      p.write.insert(path.to_string(), contents.to_string());
    }
    for (name, hash) in secrets {
      p.secret_hashes.insert(name.to_string(), hash.to_string());
    }
    p.units = p
      .write
      .iter()
      .filter_map(|(path, c)| parse_unit(path, c))
      .collect();
    p
  }

  fn state(p: &Prepared) -> StackState {
    next_state(
      p.write
        .iter()
        .map(|(k, v)| (k.clone(), sha256_hex(v)))
        .chain(p.blobs.iter().map(|(k, v)| (k.clone(), v.clone())))
        .collect(),
      p,
    )
  }

  const POD: &str = "[Pod]\nPodName=app\n";
  const WEB: &str = "[Container]\nImage=nginx\nPod=app.pod\nNetwork=app.network\nSecret=s_PW\n";
  const DB: &str = "[Container]\nImage=postgres\nPod=app.pod\nVolume=data.volume:/var/lib/postgresql\n";
  const NET: &str = "[Network]\nSubnet=10.9.0.0/24\n";
  const VOL: &str = "[Volume]\n";
  const SOLO: &str = "[Container]\nImage=busybox\n";

  fn base() -> Prepared {
    prepared(
      &[
        ("app.pod", POD),
        ("web.container", WEB),
        ("db.container", DB),
        ("app.network", NET),
        ("data.volume", VOL),
        ("solo.container", SOLO),
      ],
      &[("s_PW", "h1")],
    )
  }

  #[test]
  fn first_deploy_or_lost_state_restarts_runnable_units() {
    let p = base();
    let plan = plan(&p, None, &[], false);
    assert_eq!(
      plan.restart,
      vec![
        "app-pod.service",
        "db.service",
        "solo.service",
        "web.service"
      ]
    );
    assert!(plan.start.is_empty());
  }

  #[test]
  fn one_shot_units_are_left_to_what_starts_them() {
    // A timer-started backup: inactive once it has run.
    const BACKUP: &str = "[Container]\nImage=restic\nPod=app.pod\nStartWithPod=false\n[Service]\nType=oneshot\n";
    let mut p = base();
    p.write.insert("backup.container".into(), BACKUP.into());
    p.units = p
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let first = plan(&p, None, &[], false);
    assert!(!first.restart.contains(&"backup.service".to_string()));
    assert!(first.wait.contains(&"web.service".to_string()));
    assert_eq!(
      first.oneshot.iter().collect::<Vec<_>>(),
      vec!["backup.service"]
    );

    let s = state(&p);
    let mut p2 = p;
    p2.write.insert(
      "backup.container".into(),
      BACKUP.replace("restic", "restic:0.17"),
    );
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let changed = plan(&p2, Some(&s), &[], false);
    assert!(changed.restart.is_empty() && changed.start.is_empty());
    assert!(!changed.ensure.contains(&"backup.service".to_string()));
    assert!(
      changed
        .reasons
        .iter()
        .any(|r| r.starts_with("backup.container: one-shot"))
    );

    // Named in `services`, it runs, and the deploy does not wait for it
    // to stay active.
    let forced =
      plan(&p2, Some(&s), &["backup.container".to_string()], false);
    assert_eq!(forced.restart, vec!["backup.service"]);
    assert!(forced.wait.is_empty());

    // RemainAfterExit=yes: an init container others wait on, restarted
    // as before.
    let mut p3 = p2;
    p3.write.insert(
      "backup.container".into(),
      format!("{BACKUP}RemainAfterExit=yes\n"),
    );
    p3.units = p3
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    assert_eq!(
      plan(&p3, Some(&s), &[], false).restart,
      vec!["backup.service"]
    );
  }

  #[test]
  fn changed_config_file_restarts_mounting_unit() {
    let mut p = base();
    p.write.insert(
      "caddy.container".into(),
      "[Container]\nImage=caddy\nVolume=./Caddyfile:/etc/caddy/Caddyfile:ro\n".into(),
    );
    p.write.insert("Caddyfile".into(), "v1".into());
    p.write.insert("notes.txt".into(), "a".into());
    p.units = p
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let s = state(&p);
    let mut p2 = p;
    p2.write.insert("Caddyfile".into(), "v2".into());
    p2.write.insert("notes.txt".into(), "b".into());
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["caddy.service"]);
    assert!(plan.warnings.iter().any(|w| w.starts_with("notes.txt")));
  }

  #[test]
  fn unchanged_is_a_no_op() {
    let p = base();
    let s = state(&p);
    let plan = plan(&p, Some(&s), &[], false);
    assert!(
      plan.start.is_empty()
        && plan.restart.is_empty()
        && plan.stop_removed.is_empty()
    );
    // Nothing to restart, but every runnable unit is checked, so one
    // that failed or never started is started again.
    assert_eq!(
      plan.ensure,
      vec![
        "app-pod.service",
        "db.service",
        "solo.service",
        "web.service"
      ]
    );
    assert_eq!(plan.timeout, systemd::SYSTEMCTL_TIMEOUT);
  }

  #[test]
  fn ensure_skips_restarted_and_requested_runs() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write
      .insert("solo.container".into(), format!("{SOLO}# v2\n"));
    p2.units = p2
      .write
      .iter()
      .filter_map(|(path, c)| parse_unit(path, c))
      .collect();
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["solo.service"]);
    assert!(!plan.ensure.contains(&"solo.service".to_string()));
    // A run limited to some services leaves the others alone.
    let plan = super::plan(&p, Some(&s), &["web".to_string()], false);
    assert!(plan.ensure.is_empty());
  }

  #[test]
  fn timeout_follows_the_longest_timeout_start_sec() {
    let p = prepared(
      &[
        ("solo.container", SOLO),
        (
          "slow.container",
          "[Container]\nImage=big\n[Service]\nTimeoutStartSec=15min\n",
        ),
      ],
      &[],
    );
    assert_eq!(
      plan(&p, None, &[], false).timeout,
      Duration::from_secs(960)
    );
  }

  #[test]
  fn changed_container_restarts_only_itself() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write.insert(
      "solo.container".into(),
      "[Container]\nImage=busybox:2\n".into(),
    );
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["solo.service"]);
    assert!(plan.start.is_empty());
  }

  #[test]
  fn changed_pod_restarts_pod_not_members() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write.insert(
      "app.pod".into(),
      "[Pod]\nPodName=app\nPublishPort=8080:80\n".into(),
    );
    p2.write
      .insert("web.container".into(), format!("{WEB}Label=x=y\n"));
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["app-pod.service"]);
  }

  #[test]
  fn changed_network_restarts_dependents_with_warning() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write.insert(
      "app.network".into(),
      "[Network]\nSubnet=10.9.1.0/24\n".into(),
    );
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(
      plan.restart,
      vec!["app-network.service", "web.service"]
    );
    assert_eq!(plan.warnings.len(), 1);
  }

  #[test]
  fn changed_secret_restarts_referencing_unit() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.secret_hashes.insert("s_PW".into(), "h2".into());
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["web.service"]);
  }

  #[test]
  fn removed_unit_is_stopped_and_new_unit_started() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write.remove("solo.container");
    p2.write.insert("extra.container".into(), SOLO.into());
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan = plan(&p2, Some(&s), &[], false);
    assert_eq!(plan.stop_removed, vec!["solo.service"]);
    assert_eq!(plan.start, vec!["extra.service"]);
    assert!(plan.restart.is_empty());
  }

  #[test]
  fn requested_services_are_forced_and_limit_the_rest() {
    let p = base();
    let s = state(&p);
    let mut p2 = base();
    p2.write.insert(
      "solo.container".into(),
      "[Container]\nImage=busybox:2\n".into(),
    );
    p2.units = p2
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan =
      plan(&p2, Some(&s), &["db.container".to_string()], false);
    assert_eq!(plan.restart, vec!["db.service"]);
  }

  const APP_BUILD: &str = "[Build]\nImageTag=localhost/app\nSetWorkingDirectory=unit\nFile=Dockerfile\n";
  const APP: &str = "[Container]\nImage=app.build\n";

  fn build_stack() -> Prepared {
    let mut p = prepared(
      &[
        ("app.build", APP_BUILD),
        ("app.container", APP),
        ("Dockerfile", "FROM alpine\n"),
        ("main.go", "package main\n"),
      ],
      &[],
    );
    p.blobs.insert("assets/logo.png".into(), "h1".into());
    p
  }

  #[test]
  fn changed_build_context_rebuilds_and_restarts_dependents() {
    let p = build_stack();
    let s = state(&p);

    let mut dockerfile = build_stack();
    dockerfile
      .write
      .insert("Dockerfile".into(), "FROM alpine:3\n".into());
    let a = plan(&dockerfile, Some(&s), &[], false);
    assert_eq!(a.restart, vec!["app-build.service", "app.service"]);
    assert_eq!(a.wait, vec!["app.service"]);
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);

    let mut blob = build_stack();
    blob.blobs.insert("assets/logo.png".into(), "h2".into());
    let b = plan(&blob, Some(&s), &[], false);
    assert_eq!(b.restart, vec!["app-build.service", "app.service"]);

    let mut removed = build_stack();
    removed.write.remove("main.go");
    let c = plan(&removed, Some(&s), &[], false);
    assert_eq!(c.restart, vec!["app-build.service", "app.service"]);

    let d = plan(&build_stack(), Some(&s), &[], false);
    assert!(d.restart.is_empty() && d.start.is_empty());
  }

  #[test]
  fn ignored_build_file_does_not_rebuild() {
    let mut p = build_stack();
    p.write
      .insert(".containerignore".into(), "*.md\nassets\n".into());
    p.write.insert("README.md".into(), "v1".into());
    let s = state(&p);

    let mut docs = p;
    docs.write.insert("README.md".into(), "v2".into());
    docs.blobs.insert("assets/logo.png".into(), "h2".into());
    let a = plan(&docs, Some(&s), &[], false);
    assert!(a.restart.is_empty(), "{:?}", a.restart);
    assert_eq!(a.warnings.len(), 2, "{:?}", a.warnings);

    let mut rules = docs;
    rules
      .write
      .insert(".containerignore".into(), "*.md\n".into());
    let b = plan(&rules, Some(&s), &[], false);
    assert_eq!(b.restart, vec!["app-build.service", "app.service"]);
  }

  #[test]
  fn no_cache_rebuilds_every_build_in_a_whole_stack_deploy() {
    let mut p = build_stack();
    p.write.insert("solo.container".into(), SOLO.into());
    p.units = p
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let s = state(&p);
    let plan = plan(&p, Some(&s), &[], true);
    assert_eq!(
      plan.rebuild,
      vec![Rebuild {
        file: "app.build".into(),
        service: "app-build.service".into(),
        image: "localhost/app".into(),
        dependents: vec![Dependent {
          service: "app.service".into(),
          container: "systemd-app".into(),
        }],
        inputs_changed: false,
      }]
    );
    // Nothing restarts up front: app restarts only if the image changes.
    assert!(plan.restart.is_empty() && plan.start.is_empty());
    assert!(
      plan
        .reasons
        .iter()
        .any(|r| r == "app.build: rebuild without cache requested")
    );

    // A changed Containerfile: the build runs once, in the rebuild, and
    // app restarts only if the rebuilt image differs.
    let mut changed = build_stack();
    changed
      .write
      .insert("Dockerfile".into(), "FROM alpine:3\n".into());
    changed.write.insert("solo.container".into(), SOLO.into());
    changed.units = changed
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let plan = super::plan(&changed, Some(&s), &[], true);
    assert!(plan.restart.is_empty(), "{:?}", plan.restart);
    assert_eq!(plan.rebuild.len(), 1);
    assert_eq!(plan.rebuild[0].dependents.len(), 1);
    assert!(plan.rebuild[0].inputs_changed);
    // Without no_cache the same change restarts both, as before.
    let plain = super::plan(&changed, Some(&s), &[], false);
    assert_eq!(
      plain.restart,
      vec!["app-build.service", "app.service"]
    );

    // First deploy: everything restarts anyway, after the rebuild.
    let first = super::plan(&p, None, &[], true);
    assert_eq!(first.restart, vec!["app.service", "solo.service"]);
    assert!(first.rebuild[0].dependents.is_empty());
  }

  #[test]
  fn no_cache_flag_reads_the_last_one() {
    assert!(no_cache_enabled("/usr/bin/podman build --no-cache ctx"));
    assert!(no_cache_enabled("podman build --no-cache=true ctx"));
    assert!(!no_cache_enabled("podman build ctx"));
    assert!(!no_cache_enabled(
      "podman build --no-cache --no-cache=false ctx"
    ));
    assert!(no_cache_enabled(
      "podman build --no-cache=false --no-cache ctx"
    ));
  }

  #[test]
  fn no_cache_restarts_a_container_using_the_build_by_tag() {
    let mut p = build_stack();
    p.write.insert(
      "tagged.container".into(),
      "[Container]\nImage=localhost/app\n".into(),
    );
    p.write.insert(
      "other.container".into(),
      "[Container]\nImage=localhost/app:v2\n".into(),
    );
    p.write.insert(
      "short.container".into(),
      "[Container]\nImage=app:latest\n".into(),
    );
    // A second ImageTag= on the build.
    p.write.insert(
      "app.build".into(),
      format!("{APP_BUILD}ImageTag=registry.example.com/app:v1\n"),
    );
    p.write.insert(
      "mirror.container".into(),
      "[Container]\nImage=registry.example.com/app:v1\n".into(),
    );
    p.units = p
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let s = state(&p);
    let plan = plan(&p, Some(&s), &[], true);
    let services = plan.rebuild[0]
      .dependents
      .iter()
      .map(|d| d.service.as_str())
      .collect::<Vec<_>>();
    assert_eq!(
      services,
      vec![
        "app.service",
        "mirror.service",
        "short.service",
        "tagged.service"
      ]
    );
  }

  #[test]
  fn no_cache_with_a_service_rebuilds_only_its_build() {
    let mut p = build_stack();
    p.write.insert(
      "other.build".into(),
      "[Build]\nImageTag=localhost/other\nSetWorkingDirectory=unit\n"
        .into(),
    );
    p.write.insert(
      "worker.container".into(),
      "[Container]\nImage=other.build\n".into(),
    );
    p.units = p
      .write
      .iter()
      .filter_map(|(k, v)| parse_unit(k, v))
      .collect();
    let s = state(&p);
    let plan =
      plan(&p, Some(&s), &["app.container".to_string()], true);
    assert_eq!(
      plan.rebuild,
      vec![Rebuild {
        file: "app.build".into(),
        service: "app-build.service".into(),
        image: "localhost/app".into(),
        dependents: vec![Dependent {
          service: "app.service".into(),
          container: "systemd-app".into(),
        }],
        inputs_changed: false,
      }]
    );
    // The requested restart now waits on the image changing.
    assert!(plan.restart.is_empty() && plan.wait.is_empty());

    // Without no_cache the requested service restarts as before.
    let plain = super::plan(
      &p,
      Some(&s),
      &["app.container".to_string()],
      false,
    );
    assert_eq!(plain.restart, vec!["app.service"]);
    assert!(plain.rebuild.is_empty());

    // Naming the .build rebuilds it, and restarts nothing else.
    let build =
      super::plan(&p, Some(&s), &["other.build".to_string()], true);
    assert_eq!(build.rebuild.len(), 1);
    assert_eq!(build.rebuild[0].service, "other-build.service");
    assert!(build.rebuild[0].dependents.is_empty());
    assert!(build.restart.is_empty());
  }

  #[test]
  fn no_cache_without_a_build_is_a_no_op() {
    let p = base();
    let s = state(&p);
    let with = plan(&p, Some(&s), &[], true);
    let without = plan(&p, Some(&s), &[], false);
    assert!(with.rebuild.is_empty());
    assert_eq!(with.restart, without.restart);
    assert_eq!(with.ensure, without.ensure);
    assert!(
      with
        .reasons
        .iter()
        .any(|r| r.contains("no .build unit is in scope"))
    );
    let one = plan(&p, Some(&s), &["web".to_string()], true);
    assert_eq!(one.restart, vec!["web.service"]);
    assert!(one.rebuild.is_empty());
  }

  #[test]
  fn no_cache_drop_in_is_outside_the_stack_directory() {
    assert_eq!(
      no_cache_drop_in(
        Path::new("/etc/containers/systemd"),
        "sub/app.build"
      ),
      Path::new(
        "/etc/containers/systemd/app.build.d/quomodo-no-cache.conf"
      )
    );
  }

  #[test]
  fn changed_blob_restarts_mounting_unit() {
    let mut p = prepared(
      &[(
        "caddy.container",
        "[Container]\nImage=caddy\nVolume=./assets:/srv/assets:ro\n",
      )],
      &[],
    );
    p.blobs.insert("assets/bg.png".into(), "h1".into());
    let s = state(&p);
    p.blobs.insert("assets/bg.png".into(), "h2".into());
    let plan = plan(&p, Some(&s), &[], false);
    assert_eq!(plan.restart, vec!["caddy.service"]);
  }

  #[test]
  fn changed_executable_bit_restarts_readers() {
    let mut p = prepared(
      &[
        (
          "web.container",
          "[Container]\nImage=nginx\nVolume=./run.sh:/run.sh:ro\n",
        ),
        (
          "app.build",
          "[Build]\nImageTag=localhost/app\nSetWorkingDirectory=app\n",
        ),
        ("app.container", "[Container]\nImage=app.build\n"),
        ("solo.container", SOLO),
        ("run.sh", "#!/bin/sh\n"),
      ],
      &[],
    );
    p.blobs.insert("app/tool.bin".into(), "h1".into());
    let mut restarts = |old: Option<&[&str]>, new: &[&str]| {
      let set = |paths: &[&str]| {
        paths.iter().map(|p| p.to_string()).collect()
      };
      let mut s = state(&p);
      s.executable = old.map(set);
      p.executable = set(new);
      plan(&p, Some(&s), &[], false).restart
    };
    let web = ["web.service"];
    assert_eq!(restarts(Some(&[]), &["run.sh"]), web);
    assert_eq!(restarts(Some(&["run.sh"]), &[]), web);
    assert_eq!(
      restarts(Some(&[]), &["app/tool.bin"]),
      ["app-build.service", "app.service"]
    );
    let none: [&str; 0] = [];
    assert_eq!(restarts(Some(&["run.sh"]), &["run.sh"]), none);
    // systemd reads a unit file whatever its mode.
    assert_eq!(restarts(Some(&[]), &["solo.container"]), none);
    // Unknown, not "nothing was executable".
    assert_eq!(restarts(None, &["run.sh"]), none);
  }

  #[tokio::test]
  async fn write_files_copies_blobs_keeps_modes_and_removes_stale() {
    let root = std::env::temp_dir()
      .join(format!("quomodo-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (source, target) = (root.join("src"), root.join("dst"));
    std::fs::create_dir_all(source.join("assets")).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let png = [0x89, b'P', b'N', b'G', 0xff, 0x00];
    std::fs::write(source.join("assets/logo.png"), png).unwrap();
    std::fs::write(source.join("entrypoint.sh"), "#!/bin/sh\n")
      .unwrap();
    std::fs::set_permissions(
      source.join("entrypoint.sh"),
      std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(target.join("old.txt"), "stale").unwrap();
    std::fs::write(target.join("old.bin"), [0xffu8, 0xfe]).unwrap();

    let mut p = Prepared::default();
    p.write.insert("entrypoint.sh".into(), "#!/bin/sh\n".into());
    // Once the name `logo.png` was copied under.
    let beside = "assets/logo.png.quomodo-tmp";
    p.write.insert(beside.into(), "beside".into());
    p.blobs.insert(
      "assets/logo.png".into(),
      quadlet::sha256_file(&source.join("assets/logo.png")).unwrap(),
    );
    let mut logs = Vec::new();
    let hashes =
      write_files(&target, &source, &p, &mut logs).await.unwrap();

    assert_eq!(
      std::fs::read(target.join("assets/logo.png")).unwrap(),
      png
    );
    assert_eq!(
      std::fs::read_to_string(target.join(beside)).unwrap(),
      "beside"
    );
    assert_eq!(
      std::fs::metadata(target.join("entrypoint.sh"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777,
      0o755
    );
    assert!(!target.join("old.txt").exists());
    assert!(!target.join("old.bin").exists());
    assert_eq!(hashes["assets/logo.png"], p.blobs["assets/logo.png"]);

    // A second run with nothing changed writes nothing.
    let mut logs = Vec::new();
    write_files(&target, &source, &p, &mut logs).await.unwrap();
    assert!(
      logs[0].stdout.contains("No file changes"),
      "{}",
      logs[0].stdout
    );

    // A mode change alone is applied and logged.
    std::fs::set_permissions(
      source.join("entrypoint.sh"),
      std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let mut logs = Vec::new();
    write_files(&target, &source, &p, &mut logs).await.unwrap();
    assert!(
      logs[0].stdout.ends_with("\nMode changed: entrypoint.sh"),
      "{}",
      logs[0].stdout
    );
    std::fs::remove_dir_all(&root).unwrap();
  }
}
