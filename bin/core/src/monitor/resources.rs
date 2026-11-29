use std::collections::HashSet;

use komodo_client::entities::{
  docker::container::{ContainerListItem, ContainerStateStatusEnum},
  stack::{
    QuadletKind, QuadletUnit, Stack, StackService, StackServiceState,
    StackState, SystemdServiceStatus,
  },
  stats::StackUsage,
};

use super::helpers::{
  clear_stack_usage, insert_stacks_status_unknown,
  record_stack_status,
};
use crate::{
  helpers::query::{get_stack_state_from_containers, running_usage},
  stack::units_of_stack,
  state::{CachedStackStatus, stack_status_cache},
};

/// Match the stack's units against the containers on the server,
/// and cache the resulting services and state.
///
/// Returns each stack's measured usage, for the stats record.
pub async fn update_server_stack_cache(
  stacks: Vec<Stack>,
  containers: &[ContainerListItem],
  systemd: Option<&[SystemdServiceStatus]>,
) -> Vec<StackUsage> {
  let mut stack_usage = Vec::new();
  for stack in stacks {
    let units = units_of_stack(&stack);
    let mut services = units
      .iter()
      .filter(|unit| unit.kind.is_runnable())
      .map(|unit| {
        let container = if unit.kind == QuadletKind::Container {
          containers
            .iter()
            .find(|container| {
              container.unit.as_deref() == Some(unit.service.as_str())
                || container.name == unit.name
            })
            .cloned()
        } else {
          None
        };
        let systemd = systemd
          .and_then(|states| {
            states
              .iter()
              .find(|status| status.service.unit == unit.service)
          })
          .cloned();
        let state = if unit.runs_and_exits {
          oneshot_state(systemd.as_ref())
        } else {
          match unit.kind {
            QuadletKind::Container => container
              .as_ref()
              .map(|c| c.state.into())
              .unwrap_or(StackServiceState::Down),
            // Pods and kube units are judged by their member containers.
            _ => {
              let members = pod_members(containers, &unit.name)
                .collect::<Vec<_>>();
              if members.is_empty() {
                StackServiceState::Down
              } else if members
                .iter()
                .all(|c| c.state == ContainerStateStatusEnum::Running)
              {
                StackServiceState::Running
              } else {
                StackServiceState::Unhealthy
              }
            }
          }
        };
        let usage = match unit.kind {
          QuadletKind::Container => container
            .as_ref()
            .filter(|c| c.state == ContainerStateStatusEnum::Running)
            .and_then(|c| c.usage),
          _ => running_usage(pod_members(containers, &unit.name)),
        };
        StackService {
          stack_id: stack.id.clone(),
          stack_name: stack.name.clone(),
          service: unit.file.clone(),
          unit: unit.clone(),
          container,
          state,
          systemd,
          usage,
        }
      })
      .collect::<Vec<_>>();

    // Each container once: a unit's own, and every pod member
    // (the pod's infra container included).
    let mut stack_containers = HashSet::new();
    for service in &services {
      if let Some(container) = &service.container {
        stack_containers.insert(container_key(container));
      }
      if service.unit.kind != QuadletKind::Container {
        stack_containers.extend(
          pod_members(containers, &service.unit.name)
            .map(container_key),
        );
      }
    }
    let usage = running_usage(
      containers
        .iter()
        .filter(|c| stack_containers.contains(&container_key(c))),
    );

    let current_state = monitored_stack_state(
      stack.info.deployed_units.is_some(),
      &stack.config.ignore_units,
      &units,
      containers,
      &services,
    );

    services.sort_by(|a, b| a.service.cmp(&b.service));

    if let Some(usage) = usage {
      stack_usage.push(StackUsage {
        id: stack.id.clone(),
        cpu_cores: usage.cpu_cores,
        mem_bytes: usage.mem_bytes,
      });
    }

    record_stack_status(CachedStackStatus {
      id: stack.id,
      server_id: stack.config.server_id,
      state: current_state,
      services,
      usage,
      baseline: 0,
    })
    .await;
  }
  stack_usage
}

fn oneshot_state(
  status: Option<&SystemdServiceStatus>,
) -> StackServiceState {
  use StackServiceState::*;
  let Some(status) = status else {
    return Unknown;
  };
  let service = &status.service;
  if service.load_state == "not-found" {
    return Down;
  }
  // A masked service can't run.
  if service.load_state == "masked" {
    return Unhealthy;
  }
  // systemd resets Result when a run starts, so a failed result is the
  // last run's, including while Restart= waits to retry it.
  // exec-condition: ExecCondition= skipped the run, which is not a failure.
  if service.active_state == "failed"
    || !matches!(
      service.result.as_str(),
      "" | "success" | "exec-condition"
    )
  {
    return Unhealthy;
  }
  // Timers remain active while the service runs. A stopped timer means the
  // next backup will not happen, even if the last run succeeded.
  if status.timers.iter().any(|timer| {
    matches!(timer.load_state.as_str(), "not-found" | "masked")
      || matches!(
        timer.active_state.as_str(),
        "failed" | "inactive" | "deactivating"
      )
  }) {
    return Unhealthy;
  }
  if service.load_state != "loaded"
    || status.timers_incomplete
    || status.timers.iter().any(|timer| {
      timer.load_state != "loaded" || timer.active_state != "active"
    })
  {
    return Unknown;
  }
  match service.active_state.as_str() {
    "active" | "activating" | "reloading" | "deactivating" => Running,
    "inactive" => match service.result.as_str() {
      "success" | "exec-condition" => Idle,
      "" => Unknown,
      _ => Unhealthy,
    },
    _ => Unknown,
  }
}

fn monitored_stack_state(
  deployed: bool,
  ignore_units: &[String],
  units: &[QuadletUnit],
  containers: &[ContainerListItem],
  services: &[StackService],
) -> StackState {
  let regular = units
    .iter()
    .filter(|unit| !unit.runs_and_exits)
    .cloned()
    .collect::<Vec<_>>();
  let jobs = services
    .iter()
    .filter(|service| {
      service.unit.runs_and_exits
        && !ignore_units.contains(&service.service)
    })
    .collect::<Vec<_>>();
  let state = get_stack_state_from_containers(
    ignore_units,
    &regular,
    containers,
  );
  if jobs.is_empty() {
    return state;
  }
  // DestroyStack clears deployed_units, and its missing services
  // read Down, or Unknown from an agent without systemd status.
  // While deployed, a missing job is Unhealthy instead.
  if !deployed
    && services
      .iter()
      .filter(|service| !ignore_units.contains(&service.service))
      .all(|service| {
        matches!(
          service.state,
          StackServiceState::Down | StackServiceState::Unknown
        )
      })
  {
    return StackState::Down;
  }
  if jobs.iter().any(|job| {
    !matches!(
      job.state,
      StackServiceState::Idle
        | StackServiceState::Running
        | StackServiceState::Unknown
    )
  }) {
    return StackState::Unhealthy;
  }
  // A job with unknown status leaves the other units' state as it is.
  if regular.iter().any(|unit| {
    unit.kind.is_runnable() && !ignore_units.contains(&unit.file)
  }) {
    // The container state only counts .container units, so Down from
    // a stack without one says nothing about missing containers.
    if state == StackState::Down
      && regular.iter().any(|unit| {
        unit.kind == QuadletKind::Container
          && !ignore_units.contains(&unit.file)
      })
      && jobs
        .iter()
        .any(|job| job.state == StackServiceState::Running)
    {
      StackState::Unhealthy
    } else {
      state
    }
  } else if jobs
    .iter()
    .all(|job| job.state == StackServiceState::Unknown)
  {
    StackState::Unknown
  } else {
    StackState::Running
  }
}

fn pod_members<'a>(
  containers: &'a [ContainerListItem],
  pod: &'a str,
) -> impl Iterator<Item = &'a ContainerListItem> {
  containers
    .iter()
    .filter(move |c| c.pod.as_deref() == Some(pod))
}

fn container_key(container: &ContainerListItem) -> &str {
  container.id.as_deref().unwrap_or(container.name.as_str())
}

/// The agent could not list containers, so nothing new is known.
/// Leave each stack's last state seen on this server as it is, with
/// any transition still pending for the alert loop, so the next
/// listing compares against it. Its usage is dropped: kept, it would
/// show old numbers as live. A stack with no state from this
/// server (moved here, or new) is Unknown.
pub async fn keep_server_stack_cache(stacks: Vec<Stack>) {
  let stack_status_cache = stack_status_cache();
  let mut unknown = Vec::new();
  for stack in stacks {
    match stack_status_cache.get(&stack.id).await {
      Some(status)
        if status.curr.server_id == stack.config.server_id =>
      {
        clear_stack_usage(&stack.id).await
      }
      _ => unknown.push(stack),
    }
  }
  insert_stacks_status_unknown(unknown).await;
}

/// Only for tests / callers that need the plain state without caching.
#[allow(dead_code)]
pub fn stack_state(
  stack: &Stack,
  containers: &[ContainerListItem],
) -> StackState {
  get_stack_state_from_containers(
    &stack.config.ignore_units,
    &units_of_stack(stack),
    containers,
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    monitor::helpers::consume_stack_transition, state::History,
  };
  use komodo_client::entities::stats::ContainerUsage;

  fn stack(id: &str, server_id: &str) -> Stack {
    let mut stack = Stack {
      id: id.to_string(),
      ..Default::default()
    };
    stack.config.server_id = server_id.to_string();
    stack
  }

  async fn insert(
    id: &str,
    server_id: &str,
    state: StackState,
    prev: Option<StackState>,
  ) {
    stack_status_cache()
      .insert(
        id.to_string(),
        History {
          curr: CachedStackStatus {
            id: id.to_string(),
            server_id: server_id.to_string(),
            state,
            services: Vec::new(),
            usage: None,
            baseline: 0,
          },
          prev,
        }
        .into(),
      )
      .await;
  }

  async fn get(id: &str) -> (StackState, Option<StackState>) {
    let status =
      stack_status_cache().get(&id.to_string()).await.unwrap();
    (status.curr.state, status.prev)
  }

  /// What the alert loop does with an entry, minus the alert.
  async fn alert_loop(id: &str) {
    let status =
      stack_status_cache().get(&id.to_string()).await.unwrap();
    consume_stack_transition(&status).await;
  }

  // These stacks have no units, so any listing reads Down.

  #[tokio::test]
  async fn failed_listing_keeps_a_pending_transition() {
    // A good listing saw Running -> Down, not yet alerted.
    insert("blip", "a", StackState::Down, Some(StackState::Running))
      .await;
    keep_server_stack_cache(vec![stack("blip", "a")]).await;
    keep_server_stack_cache(vec![stack("blip", "a")]).await;
    assert_eq!(
      get("blip").await,
      (StackState::Down, Some(StackState::Running))
    );
    // The alert loop takes it once.
    alert_loop("blip").await;
    keep_server_stack_cache(vec![stack("blip", "a")]).await;
    assert_eq!(
      get("blip").await,
      (StackState::Down, Some(StackState::Down))
    );
  }

  #[tokio::test]
  async fn forced_refresh_keeps_a_pending_transition() {
    // The loop's refresh saw Running -> Down.
    insert(
      "forced",
      "a",
      StackState::Down,
      Some(StackState::Running),
    )
    .await;
    // A forced refresh lands before the alert loop reads it.
    update_server_stack_cache(vec![stack("forced", "a")], &[], None)
      .await;
    assert_eq!(
      get("forced").await,
      (StackState::Down, Some(StackState::Running))
    );
  }

  #[tokio::test]
  async fn alert_loop_does_not_take_a_newer_transition() {
    insert(
      "newer",
      "a",
      StackState::Stopped,
      Some(StackState::Running),
    )
    .await;
    let seen = stack_status_cache()
      .get(&"newer".to_string())
      .await
      .unwrap();
    // A refresh sees Down after the alert loop read Stopped.
    update_server_stack_cache(vec![stack("newer", "a")], &[], None)
      .await;
    consume_stack_transition(&seen).await;
    // Running -> Stopped was alerted, Stopped -> Down is pending.
    assert_eq!(
      get("newer").await,
      (StackState::Down, Some(StackState::Stopped))
    );
  }

  #[tokio::test]
  async fn alert_loop_does_not_move_a_reset_baseline() {
    insert(
      "reset",
      "a",
      StackState::Stopped,
      Some(StackState::Running),
    )
    .await;
    let seen = stack_status_cache()
      .get(&"reset".to_string())
      .await
      .unwrap();
    // The stack moves, and its new server sets a fresh baseline.
    update_server_stack_cache(vec![stack("reset", "b")], &[], None)
      .await;
    consume_stack_transition(&seen).await;
    assert_eq!(
      get("reset").await,
      (StackState::Down, Some(StackState::Down))
    );
  }

  #[tokio::test]
  async fn first_listing_on_a_new_server_is_the_baseline() {
    insert(
      "moved",
      "a",
      StackState::Running,
      Some(StackState::Running),
    )
    .await;
    update_server_stack_cache(vec![stack("moved", "b")], &[], None)
      .await;
    assert_eq!(
      get("moved").await,
      (StackState::Down, Some(StackState::Down))
    );
  }

  #[tokio::test]
  async fn failed_listing_after_a_server_move_is_unknown() {
    insert(
      "moved2",
      "a",
      StackState::Running,
      Some(StackState::Running),
    )
    .await;
    keep_server_stack_cache(vec![stack("moved2", "b")]).await;
    let status = stack_status_cache()
      .get(&"moved2".to_string())
      .await
      .unwrap();
    assert_eq!(status.curr.state, StackState::Unknown);
    assert_eq!(status.curr.server_id, "b");
    assert!(status.curr.services.is_empty());
  }

  fn unit(file: &str, kind: QuadletKind, name: &str) -> QuadletUnit {
    let stem = file.split('.').next().unwrap();
    QuadletUnit {
      file: file.to_string(),
      kind,
      service: if kind == QuadletKind::Pod {
        format!("{stem}-pod.service")
      } else {
        format!("{stem}.service")
      },
      name: name.to_string(),
      ..Default::default()
    }
  }

  fn container(
    id: &str,
    service: &str,
    pod: Option<&str>,
    state: ContainerStateStatusEnum,
    usage: Option<(Option<f64>, Option<f64>)>,
  ) -> ContainerListItem {
    ContainerListItem {
      id: Some(id.to_string()),
      name: format!("systemd-{id}"),
      unit: (!service.is_empty()).then(|| service.to_string()),
      pod: pod.map(str::to_string),
      state,
      usage: usage.map(|(cpu_cores, mem_bytes)| ContainerUsage {
        cpu_cores,
        mem_bytes,
        mem_limit_bytes: None,
      }),
      ..Default::default()
    }
  }

  fn app_stack(id: &str) -> Stack {
    let mut stack = stack(id, "a");
    stack.info.latest_units = vec![
      unit("app.pod", QuadletKind::Pod, "app"),
      unit("web.container", QuadletKind::Container, "systemd-web"),
      unit("db.container", QuadletKind::Container, "systemd-db"),
      unit(
        "cache.container",
        QuadletKind::Container,
        "systemd-cache",
      ),
    ];
    stack
  }

  async fn usage(id: &str) -> CachedStackStatus {
    stack_status_cache()
      .get(&id.to_string())
      .await
      .unwrap()
      .curr
      .clone()
  }

  #[tokio::test]
  async fn pod_and_stack_sum_each_container_once() {
    use ContainerStateStatusEnum::*;
    let containers = [
      container(
        "infra",
        "app-pod.service",
        Some("app"),
        Running,
        Some((Some(0.01), Some(10.0))),
      ),
      container(
        "web",
        "web.service",
        Some("app"),
        Running,
        Some((Some(0.5), Some(100.0))),
      ),
      container(
        "db",
        "db.service",
        Some("app"),
        Running,
        Some((Some(0.25), Some(200.0))),
      ),
      // Stopped: uses nothing, left out rather than blanking.
      container("cache", "cache.service", None, Exited, None),
      // Another stack's container.
      container(
        "other",
        "other.service",
        None,
        Running,
        Some((Some(9.0), Some(9.0))),
      ),
    ];
    let recorded = update_server_stack_cache(
      vec![app_stack("sum")],
      &containers,
      None,
    )
    .await;
    let status = usage("sum").await;
    let pod = status
      .services
      .iter()
      .find(|s| s.service == "app.pod")
      .unwrap();
    assert_eq!(pod.state, StackServiceState::Running);
    assert_eq!(pod.usage.unwrap().mem_bytes, Some(310.0));
    let web = status
      .services
      .iter()
      .find(|s| s.service == "web.container")
      .unwrap();
    assert_eq!(web.usage.unwrap().cpu_cores, Some(0.5));
    // web and db are both pod members and units: counted once.
    let total = status.usage.unwrap();
    assert_eq!(total.mem_bytes, Some(310.0));
    assert!((total.cpu_cores.unwrap() - 0.76).abs() < 1e-9);
    // The stats record gets the same poll's totals.
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].id, "sum");
    assert_eq!(recorded[0].mem_bytes, Some(310.0));
  }

  #[tokio::test]
  async fn a_total_is_blank_when_a_running_member_has_no_reading() {
    use ContainerStateStatusEnum::*;
    let containers = [
      container(
        "infra",
        "app-pod.service",
        Some("app"),
        Running,
        Some((Some(0.01), Some(10.0))),
      ),
      // First sample after a restart: memory, no CPU yet.
      container(
        "web",
        "web.service",
        Some("app"),
        Running,
        Some((None, Some(100.0))),
      ),
    ];
    update_server_stack_cache(
      vec![app_stack("partial")],
      &containers,
      None,
    )
    .await;
    let total = usage("partial").await.usage.unwrap();
    assert_eq!(total.cpu_cores, None);
    assert_eq!(total.mem_bytes, Some(110.0));
  }

  #[tokio::test]
  async fn failed_listing_drops_usage_and_keeps_state() {
    use ContainerStateStatusEnum::*;
    let containers = [container(
      "web",
      "web.service",
      None,
      Running,
      Some((Some(0.5), Some(100.0))),
    )];
    let mut stack = stack("stale", "a");
    stack.info.latest_units = vec![unit(
      "web.container",
      QuadletKind::Container,
      "systemd-web",
    )];
    update_server_stack_cache(vec![stack.clone()], &containers, None)
      .await;
    assert!(usage("stale").await.usage.is_some());
    keep_server_stack_cache(vec![stack]).await;
    let status = usage("stale").await;
    assert_eq!(status.state, StackState::Running);
    assert!(status.usage.is_none());
    assert!(status.services.iter().all(|s| s.usage.is_none()
      && s.container.as_ref().is_none_or(|c| c.usage.is_none())));
  }
  fn job_status(
    active: &str,
    result: &str,
    timer: Option<&str>,
  ) -> SystemdServiceStatus {
    use komodo_client::entities::stack::SystemdUnitStatus;
    SystemdServiceStatus {
      service: SystemdUnitStatus {
        unit: "nightly.service".into(),
        load_state: "loaded".into(),
        active_state: active.into(),
        result: result.into(),
        ..Default::default()
      },
      timers: timer
        .into_iter()
        .map(|active| SystemdUnitStatus {
          unit: "nightly.timer".into(),
          load_state: "loaded".into(),
          active_state: active.into(),
          ..Default::default()
        })
        .collect(),
      timers_incomplete: false,
    }
  }

  #[test]
  fn oneshot_health_checks_results_and_timers() {
    use StackServiceState::*;
    for (active, result, timer, expected) in [
      ("inactive", "success", Some("active"), Idle),
      ("inactive", "success", None, Idle),
      ("activating", "success", Some("active"), Running),
      ("deactivating", "success", Some("active"), Running),
      ("failed", "exit-code", Some("active"), Unhealthy),
      ("inactive", "exit-code", Some("active"), Unhealthy),
      ("inactive", "success", Some("inactive"), Unhealthy),
      ("active", "success", Some("failed"), Unhealthy),
      ("inactive", "", Some("active"), Unknown),
      ("inactive", "success", Some(""), Unknown),
      ("activating", "exit-code", Some("active"), Unhealthy),
      ("inactive", "exec-condition", Some("active"), Idle),
    ] {
      assert_eq!(
        oneshot_state(Some(&job_status(active, result, timer))),
        expected,
        "{active}/{result}/{timer:?}"
      );
    }
    assert_eq!(oneshot_state(None), Unknown);
    let mut missing = job_status("inactive", "success", None);
    missing.service.load_state = "not-found".into();
    assert_eq!(oneshot_state(Some(&missing)), Down);
    let mut masked =
      job_status("inactive", "success", Some("inactive"));
    masked.timers[0].load_state = "masked".into();
    assert_eq!(oneshot_state(Some(&masked)), Unhealthy);
    let mut masked_service = job_status("inactive", "success", None);
    masked_service.service.load_state = "masked".into();
    assert_eq!(oneshot_state(Some(&masked_service)), Unhealthy);
    let mut stopped_timer =
      job_status("inactive", "success", Some("inactive"));
    stopped_timer.service.load_state = "error".into();
    assert_eq!(oneshot_state(Some(&stopped_timer)), Unhealthy);
    let mut incomplete =
      job_status("inactive", "success", Some("active"));
    incomplete.timers_incomplete = true;
    assert_eq!(oneshot_state(Some(&incomplete)), Unknown);
    incomplete.service.result = "exit-code".into();
    assert_eq!(oneshot_state(Some(&incomplete)), Unhealthy);
  }

  #[tokio::test]
  async fn idle_jobs_do_not_hide_failed_services_or_timers() {
    let mut stack = stack("one-shot-health", "a");
    let mut job =
      unit("nightly.container", QuadletKind::Container, "nightly");
    job.runs_and_exits = true;
    stack.info.latest_units =
      vec![unit("web.container", QuadletKind::Container, "web"), job];
    let running = [container(
      "web",
      "web.service",
      None,
      ContainerStateStatusEnum::Running,
      None,
    )];
    let idle = [job_status("inactive", "success", Some("active"))];
    update_server_stack_cache(
      vec![stack.clone()],
      &running,
      Some(&idle),
    )
    .await;
    let status = usage(&stack.id).await;
    assert_eq!(status.state, StackState::Running);
    assert_eq!(status.services[0].state, StackServiceState::Idle);
    assert_eq!(
      status.services[0].systemd.as_ref().unwrap().timers[0].unit,
      "nightly.timer"
    );
    update_server_stack_cache(vec![stack.clone()], &[], Some(&idle))
      .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    let failed = [job_status("failed", "exit-code", Some("active"))];
    update_server_stack_cache(
      vec![stack.clone()],
      &running,
      Some(&failed),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unhealthy);
    let stopped_timer =
      [job_status("inactive", "success", Some("inactive"))];
    update_server_stack_cache(
      vec![stack.clone()],
      &running,
      Some(&stopped_timer),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unhealthy);
    // Without systemd status, the regular units decide.
    update_server_stack_cache(vec![stack.clone()], &running, None)
      .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Running);
    stack.config.ignore_units.push("nightly.container".into());
    update_server_stack_cache(
      vec![stack.clone()],
      &running,
      Some(&failed),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Running);
    stack.config.ignore_units.clear();
    stack.info.latest_units.remove(0);
    update_server_stack_cache(vec![stack.clone()], &[], Some(&idle))
      .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Running);
  }
  #[tokio::test]
  async fn missing_jobs_are_down_only_when_the_whole_stack_is_down() {
    let mut stack = stack("missing-jobs", "a");
    let mut job =
      unit("nightly.container", QuadletKind::Container, "nightly");
    job.runs_and_exits = true;
    stack.info.latest_units =
      vec![unit("web.container", QuadletKind::Container, "web"), job];
    let mut missing = job_status("inactive", "success", None);
    missing.service.load_state = "not-found".into();
    let missing = [missing];
    // DestroyStack clears deployed_units but retains latest_units.
    update_server_stack_cache(
      vec![stack.clone()],
      &[],
      Some(&missing),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    let running = [container(
      "web",
      "web.service",
      None,
      ContainerStateStatusEnum::Running,
      None,
    )];
    update_server_stack_cache(
      vec![stack.clone()],
      &running,
      Some(&missing),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unhealthy);
    stack.info.latest_units.remove(0);
    update_server_stack_cache(
      vec![stack.clone()],
      &[],
      Some(&missing),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    // Destroyed, with an agent that reports no systemd status.
    update_server_stack_cache(vec![stack.clone()], &[], None).await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    // A deployed one-shot-only stack whose service went missing.
    stack.info.deployed_units = Some(stack.info.latest_units.clone());
    update_server_stack_cache(
      vec![stack.clone()],
      &[],
      Some(&missing),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unhealthy);
    update_server_stack_cache(vec![stack.clone()], &[], None).await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unknown);
  }

  #[tokio::test]
  async fn unknown_jobs_defer_to_observed_units() {
    let mut stack = stack("two-jobs", "a");
    let mut nightly =
      unit("nightly.container", QuadletKind::Container, "nightly");
    nightly.runs_and_exits = true;
    let mut weekly =
      unit("weekly.container", QuadletKind::Container, "weekly");
    weekly.runs_and_exits = true;
    stack.info.latest_units = vec![nightly, weekly];
    stack.info.deployed_units = Some(stack.info.latest_units.clone());
    // weekly reports no status: nightly decides.
    let idle = [job_status("inactive", "success", Some("active"))];
    update_server_stack_cache(vec![stack.clone()], &[], Some(&idle))
      .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Running);
    // Regular units gone while a job runs is not Down.
    stack.info.latest_units.push(unit(
      "web.container",
      QuadletKind::Container,
      "web",
    ));
    stack.info.deployed_units = Some(stack.info.latest_units.clone());
    let running =
      [job_status("activating", "success", Some("active"))];
    update_server_stack_cache(
      vec![stack.clone()],
      &[],
      Some(&running),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Unhealthy);
  }

  #[tokio::test]
  async fn idle_jobs_do_not_override_kube_health_or_include_dependency_units()
   {
    let mut stack = stack("job-with-kube", "a");
    let mut job =
      unit("nightly.container", QuadletKind::Container, "nightly");
    job.runs_and_exits = true;
    let mut volume = unit("data.volume", QuadletKind::Volume, "data");
    volume.runs_and_exits = true;
    stack.info.latest_units =
      vec![unit("app.kube", QuadletKind::Kube, "app"), job, volume];
    let idle = [job_status("inactive", "success", None)];
    update_server_stack_cache(vec![stack.clone()], &[], Some(&idle))
      .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    let running = [job_status("activating", "success", None)];
    update_server_stack_cache(
      vec![stack.clone()],
      &[],
      Some(&running),
    )
    .await;
    assert_eq!(usage(&stack.id).await.state, StackState::Down);
    stack.info.latest_units.remove(0);
    update_server_stack_cache(vec![stack.clone()], &[], Some(&idle))
      .await;
    let status = usage(&stack.id).await;
    assert_eq!(status.state, StackState::Running);
    assert_eq!(status.services.len(), 1);
    assert_eq!(status.services[0].state, StackServiceState::Idle);
  }
}
