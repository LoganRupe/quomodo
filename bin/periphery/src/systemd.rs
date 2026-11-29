//! Thin wrappers over systemctl / journalctl for quadlet units. A rootless
//! agent drives its own user's systemd with `--user`.

use std::{collections::BTreeSet, time::Duration};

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
    .map(|u| escape(u.into()))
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
  let states = show_units(services).await?;
  // Stopped timers can be unloaded, removing the service's TriggeredBy edge.
  let output = run_standard_command(
    &format!(
      "{} list-unit-files --type=timer --no-legend --no-pager",
      systemctl_cmd()
    ),
    CommandOptions::default().timeout(Duration::from_secs(10)),
  )
  .await;
  anyhow::ensure!(
    output.success(),
    "systemctl list-unit-files failed"
  );
  let mut names = output
    .stdout
    .lines()
    .filter_map(|line| line.split_whitespace().next())
    .filter(|name| {
      name.ends_with(".timer") && !name.ends_with("@.timer")
    })
    .map(str::to_string)
    .collect::<BTreeSet<_>>();
  names
    .extend(states.iter().flat_map(|(_, triggers)| triggers.clone()));
  let timers =
    show_units(&names.into_iter().collect::<Vec<_>>()).await?;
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

async fn show_units(
  units: &[String],
) -> anyhow::Result<Vec<(SystemdUnitStatus, Vec<String>)>> {
  if units.is_empty() {
    return Ok(Vec::new());
  }
  // systemctl expands glob patterns even when the shell argument is quoted.
  anyhow::ensure!(
    units.iter().all(|u| !u.is_empty()
      && u.bytes().all(
        |b| b.is_ascii_alphanumeric() || b"_-.:@\\".contains(&b)
      )),
    "Invalid systemd unit name"
  );
  let mut states = Vec::new();
  for chunk in units.chunks(128) {
    let names = chunk
      .iter()
      .map(|u| escape(u.into()))
      .collect::<Vec<_>>()
      .join(" ");
    let output = run_standard_command(
      &format!("{} show --property=Id,LoadState,ActiveState,SubState,Result,TriggeredBy,Triggers -- {names}", systemctl_cmd()),
      CommandOptions::default().timeout(Duration::from_secs(10)),
    ).await;
    anyhow::ensure!(output.success(), "systemctl show failed");
    states.extend(parse_unit_status(&output.stdout));
  }
  Ok(states)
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
    let timer = parse_unit_status(
      "Id=weekly.timer\nLoadState=loaded\nActiveState=inactive\nTriggers=backup.service\n",
    );
    assert_eq!(timer[0].1, ["backup.service"]);
    let masked = parse_unit_status(
      "Id=backup.timer\nLoadState=masked\nActiveState=inactive\nTriggers=\n",
    );
    assert_eq!(masked[0].1, ["backup.service"]);
    let custom = parse_unit_status(
      "Id=weekly.timer\nLoadState=loaded\nActiveState=inactive\nTriggers=backup.service\n",
    );
    assert_eq!(custom[0].1, ["backup.service"]);
  }
}
