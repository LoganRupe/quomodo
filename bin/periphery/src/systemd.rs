//! Thin wrappers over systemctl / journalctl for quadlet units. A rootless
//! agent drives its own user's systemd with `--user`.

use std::{
  collections::BTreeSet,
  time::{Duration, Instant},
};

use command::{
  CommandOptions, run_komodo_standard_command, run_standard_command,
};
use komodo_client::entities::{
  stack::{SystemdServiceStatus, SystemdUnitStatus},
  update::Log,
};
use shell_escape::unix::escape;

use crate::host::scope;

/// `systemctl`, or `systemctl --user` for a rootless agent.
fn systemctl_cmd() -> &'static str {
  if scope().is_rootless() {
    "systemctl --user"
  } else {
    "systemctl"
  }
}

pub async fn daemon_reload() -> Log {
  run_komodo_standard_command(
    "Reload systemd",
    format!("{} daemon-reload", systemctl_cmd()),
    CommandOptions::default().timeout(Duration::from_secs(60)),
  )
  .await
}

/// How long `systemctl` may take when the units set no longer
/// `TimeoutStartSec=`. See `quadlet::unit::start_timeout`.
pub const SYSTEMCTL_TIMEOUT: Duration = Duration::from_secs(600);

/// The longest the agent waits on one `systemctl` call, whatever the
/// units allow (`TimeoutStartSec=infinity` included).
const SYSTEMCTL_TIMEOUT_CAP: Duration =
  Duration::from_secs(24 * 3600);

/// `systemctl <action> <units...>`, waiting up to `timeout`. No-op with
/// an empty list.
pub async fn systemctl(
  stage: &str,
  action: &str,
  units: &[String],
  timeout: Duration,
) -> Log {
  if units.is_empty() {
    return Log::simple(stage, String::from("No units to act on"));
  }
  let units = units
    .iter()
    .map(|u| escape(u.as_str().into()))
    .collect::<Vec<_>>()
    .join(" ");
  run_komodo_standard_command(
    stage,
    format!("{} {action} -- {units}", systemctl_cmd()),
    CommandOptions::default()
      .timeout(timeout.min(SYSTEMCTL_TIMEOUT_CAP)),
  )
  .await
}

pub async fn is_active(unit: &str) -> bool {
  run_standard_command(
    &format!(
      "{} is-active --quiet -- {}",
      systemctl_cmd(),
      escape(unit.into())
    ),
    CommandOptions::default().timeout(Duration::from_secs(10)),
  )
  .await
  .success()
}

/// Whether `unit` should be running but is not: it failed, or it has
/// never started since systemd loaded it (a unit quadlet generated after
/// its deploy tried to start it, or one whose start was cut short). A
/// unit that ran and exited on its own, like a one-shot init container,
/// is left alone.
pub async fn needs_start(unit: &str) -> bool {
  let output = run_standard_command(
    &format!(
      "{} show -p ActiveState -p ExecMainStartTimestampMonotonic -- {}",
      systemctl_cmd(),
      escape(unit.into())
    ),
    CommandOptions::default().timeout(Duration::from_secs(10)),
  )
  .await;
  if !output.success() {
    return false;
  }
  let value = |key: &str| {
    output
      .stdout
      .lines()
      .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
      .unwrap_or_default()
      .trim()
      .to_string()
  };
  match value("ActiveState").as_str() {
    "failed" => true,
    "inactive" => value("ExecMainStartTimestampMonotonic") == "0",
    _ => false,
  }
}

/// The command line of the service's `ExecStart=`, as systemd has it
/// after quadlet generated the unit.
pub async fn exec_start(unit: &str) -> Option<String> {
  let output = run_standard_command(
    &format!(
      "{} show -p ExecStart --value -- {}",
      systemctl_cmd(),
      escape(unit.into())
    ),
    CommandOptions::default().timeout(Duration::from_secs(10)),
  )
  .await;
  if !output.success() {
    return None;
  }
  // `{ path=/usr/bin/podman ; argv[]=/usr/bin/podman build ... ; ... }`
  let line = output.stdout.trim();
  let argv = line.split("argv[]=").nth(1)?;
  Some(argv.split(" ; ").next().unwrap_or(argv).trim().to_string())
}

pub async fn journal_tail(unit: &str, lines: u32) -> String {
  let output = run_standard_command(
    &format!(
      "journalctl{} --no-pager -n {lines} -u {}",
      if scope().is_rootless() { " --user" } else { "" },
      escape(unit.into())
    ),
    CommandOptions::default().timeout(Duration::from_secs(10)),
  )
  .await;
  if output.success() {
    output.stdout
  } else {
    format!("{}\n{}", output.stdout, output.stderr)
  }
}

/// Wait up to `timeout` for every unit to report active.
/// Returns the units which never became active.
pub async fn wait_active(
  units: &[String],
  timeout: Duration,
) -> Vec<String> {
  let start = std::time::Instant::now();
  let mut pending = units.to_vec();
  loop {
    let mut still = Vec::new();
    for unit in pending {
      if !is_active(&unit).await {
        still.push(unit);
      }
    }
    pending = still;
    if pending.is_empty() || start.elapsed() > timeout {
      return pending;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
  }
}

/// Query only non-secret properties, in batches for services and their timers.
pub async fn service_status(
  services: &[String],
) -> anyhow::Result<Vec<SystemdServiceStatus>> {
  if services.is_empty() {
    return Ok(Vec::new());
  }
  // One budget for every systemctl call in this poll, so a stalled
  // systemd holds up the agent's status for at most this long.
  let deadline = Instant::now() + Duration::from_secs(15);
  let (states, _) = show_units(services, deadline).await;
  // Stopped timers can be unloaded, removing the service's TriggeredBy edge.
  let output = run_standard_command(
    &format!(
      "{} list-unit-files --type=timer --no-legend --no-pager",
      systemctl_cmd()
    ),
    CommandOptions::default().timeout(remaining(deadline)),
  )
  .await;
  // Without the list, only timers still loaded are found, but the
  // services' own states still stand.
  let listed = output.success();
  let mut names = output
    .stdout
    .lines()
    .filter(|_| listed)
    .filter_map(|line| line.split_whitespace().next())
    .filter(|name| {
      name.ends_with(".timer") && !name.ends_with("@.timer")
    })
    .map(str::to_string)
    .collect::<BTreeSet<_>>();
  names
    .extend(states.iter().flat_map(|(_, triggers)| triggers.clone()));
  // A timer whose status is missing can't be matched to its service,
  // so its services can't be called healthy.
  let (timers, shown) =
    show_units(&names.into_iter().collect::<Vec<_>>(), deadline)
      .await;
  let timers_complete = listed && shown;
  Ok(
    states
      .into_iter()
      .map(|(service, triggers)| {
        let mut names = triggers.into_iter().collect::<BTreeSet<_>>();
        names.extend(
          timers
            .iter()
            .filter(|(_, targets)| targets.contains(&service.unit))
            .map(|(timer, _)| timer.unit.clone()),
        );
        SystemdServiceStatus {
          service,
          timers_incomplete: !timers_complete,
          timers: names
            .into_iter()
            .map(|name| {
              timers
                .iter()
                .find(|(timer, _)| timer.unit == name)
                .map(|(timer, _)| timer.clone())
                .unwrap_or_else(|| SystemdUnitStatus {
                  unit: name,
                  ..Default::default()
                })
            })
            .collect(),
        }
      })
      .collect(),
  )
}

fn remaining(deadline: Instant) -> Duration {
  deadline.saturating_duration_since(Instant::now())
}

/// Statuses for the units systemctl reports, and whether it reported
/// on every one asked for.
async fn show_units(
  units: &[String],
  deadline: Instant,
) -> (Vec<(SystemdUnitStatus, Vec<String>)>, bool) {
  // systemctl expands glob patterns even when the shell argument is
  // quoted. Skip names it would expand; those units report no status.
  let units = units
    .iter()
    .filter(|u| valid_unit_name(u))
    .collect::<Vec<_>>();
  let mut states = Vec::new();
  let mut complete = true;
  for chunk in units.chunks(128) {
    match show_chunk(chunk, deadline).await {
      Ok(chunk_states) => states.extend(chunk_states),
      // systemctl refuses the whole call for one name it rejects. Ask
      // for each alone and skip the ones it refuses; they report no
      // status.
      Err(_) if chunk.len() > 1 => {
        for unit in chunk {
          match show_chunk(std::slice::from_ref(unit), deadline).await
          {
            Ok(unit_states) => states.extend(unit_states),
            Err(_) => complete = false,
          }
        }
      }
      Err(_) => complete = false,
    }
  }
  (states, complete)
}

async fn show_chunk(
  units: &[&String],
  deadline: Instant,
) -> anyhow::Result<Vec<(SystemdUnitStatus, Vec<String>)>> {
  let timeout = remaining(deadline);
  anyhow::ensure!(!timeout.is_zero(), "systemd status took too long");
  let names = units
    .iter()
    .map(|u| escape(u.as_str().into()))
    .collect::<Vec<_>>()
    .join(" ");
  let output = run_standard_command(
    &format!("{} show --property=Id,LoadState,ActiveState,SubState,Result,TriggeredBy,Triggers -- {names}", systemctl_cmd()),
    CommandOptions::default().timeout(timeout),
  ).await;
  anyhow::ensure!(output.success(), "systemctl show failed");
  Ok(parse_unit_status(&output.stdout))
}

fn valid_unit_name(unit: &str) -> bool {
  // A template without an instance, like backup@.service, has no state.
  let template = unit.split_once('@').is_some_and(|(_, rest)| {
    rest
      .rsplit_once('.')
      .is_none_or(|(instance, _)| instance.is_empty())
  });
  !unit.is_empty()
    && !template
    && unit
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b"_-.:@\\".contains(&b))
}

fn parse_unit_status(
  output: &str,
) -> Vec<(SystemdUnitStatus, Vec<String>)> {
  output
    .split("\n\n")
    .filter_map(|block| {
      let value = |key: &str| {
        block
          .lines()
          .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
          .unwrap_or_default()
          .to_string()
      };
      let unit = value("Id");
      if unit.is_empty() {
        return None;
      }
      let mut dependencies: Vec<String> = if unit.ends_with(".timer")
      {
        value("Triggers")
          .split_whitespace()
          .map(str::to_string)
          .collect()
      } else {
        value("TriggeredBy")
          .split_whitespace()
          .filter(|name| name.ends_with(".timer"))
          .map(str::to_string)
          .collect()
      };
      // A mask hides Triggers; retain systemd's default same-name target.
      if value("LoadState") == "masked"
        && dependencies.is_empty()
        && let Some(stem) = unit.strip_suffix(".timer")
      {
        dependencies.push(format!("{stem}.service"));
      }
      Some((
        SystemdUnitStatus {
          unit,
          load_state: value("LoadState"),
          active_state: value("ActiveState"),
          sub_state: value("SubState"),
          result: value("Result"),
        },
        dependencies,
      ))
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_services_and_timers_without_assuming_missing_properties()
  {
    let states = parse_unit_status(
      "Id=backup.service\nLoadState=loaded\nActiveState=inactive\nSubState=dead\nResult=success\nTriggeredBy=weekly.timer daily.timer other.socket\n\nId=missing.service\nLoadState=not-found\nActiveState=inactive\nSubState=dead\n",
    );
    assert_eq!(states.len(), 2);
    assert_eq!(states[0].0.result, "success");
    assert_eq!(states[0].1, ["weekly.timer", "daily.timer"]);
    assert_eq!(states[1].0.load_state, "not-found");
    assert!(states[1].0.result.is_empty());
    assert!(parse_unit_status("").is_empty());
    assert!(valid_unit_name("backup@1.service"));
    assert!(!valid_unit_name("nightly backup.service"));
    assert!(!valid_unit_name("*.service"));
    assert!(!valid_unit_name("backup@.service"));
    assert!(valid_unit_name("backup@.prod.timer"));
    let timer = parse_unit_status(
      "Id=weekly.timer\nLoadState=loaded\nActiveState=inactive\nTriggers=backup.service\n",
    );
    assert_eq!(timer[0].1, ["backup.service"]);
    let masked = parse_unit_status(
      "Id=backup.timer\nLoadState=masked\nActiveState=inactive\nTriggers=\n",
    );
    assert_eq!(masked[0].1, ["backup.service"]);
  }
}
