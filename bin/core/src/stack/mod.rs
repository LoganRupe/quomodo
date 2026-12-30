use anyhow::{Context, anyhow};
use komodo_client::entities::{
  permission::PermissionLevelAndSpecifics,
  server::{Server, ServerState},
  stack::{QuadletUnit, Stack},
  user::User,
};

use crate::{
  helpers::query::get_server_with_state,
  permission::get_check_permissions,
};

pub mod execute;
pub mod remote;
pub mod signed;

/// Get the Stack and its Server, checking permissions
/// and that the Server is reachable.
pub async fn setup_stack_execution(
  stack: &str,
  user: &User,
  permissions: PermissionLevelAndSpecifics,
) -> anyhow::Result<(Stack, Server)> {
  let stack =
    get_check_permissions::<Stack>(stack, user, permissions).await?;
  let server = stack_server(&stack).await?;
  Ok((stack, server))
}

/// The Stack's Server, checked reachable.
pub async fn stack_server(stack: &Stack) -> anyhow::Result<Server> {
  if stack.config.server_id.is_empty() {
    return Err(anyhow!("Stack has no Server attached"));
  }
  let (server, state) =
    get_server_with_state(&stack.config.server_id)
      .await
      .context("Failed to get the Stack's Server")?;
  if state != ServerState::Ok {
    return Err(anyhow!(
      "Cannot send command when Server is unreachable or disabled"
    ));
  }
  Ok(server)
}

/// The deployed units if the stack has been deployed, otherwise the latest.
pub fn units_of_stack(stack: &Stack) -> Vec<QuadletUnit> {
  let Some(mut units) = stack.info.deployed_units.clone() else {
    return stack.info.latest_units.clone();
  };
  // Units deployed before 0.8.1 were stored without runs_and_exits.
  // Read it from the deployed files so an idle one-shot isn't Down
  // until the next deploy.
  if let Some(files) = &stack.info.deployed_contents {
    for unit in units.iter_mut().filter(|unit| !unit.runs_and_exits) {
      unit.runs_and_exits = files
        .iter()
        .find(|file| file.path == unit.file)
        .and_then(|file| {
          quadlet::unit::parse_unit(&file.path, &file.contents)
        })
        .is_some_and(|parsed| parsed.runs_and_exits());
    }
  }
  units
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    FileContents,
    stack::{QuadletKind, QuadletUnit, Stack},
  };

  #[test]
  fn units_deployed_before_runs_and_exits_read_it_from_their_files() {
    let mut stack = Stack::default();
    stack.info.deployed_units = Some(vec![QuadletUnit {
      file: "nightly.container".into(),
      kind: QuadletKind::Container,
      service: "nightly.service".into(),
      ..Default::default()
    }]);
    stack.info.deployed_contents = Some(vec![FileContents {
      path: "nightly.container".into(),
      contents:
        "[Container]\nImage=busybox\n[Service]\nType=oneshot\n".into(),
    }]);
    assert!(super::units_of_stack(&stack)[0].runs_and_exits);
    stack.info.deployed_contents.as_mut().unwrap()[0].contents =
      "[Container]\nImage=busybox\n".into();
    assert!(!super::units_of_stack(&stack)[0].runs_and_exits);
  }
}
