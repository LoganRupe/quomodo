use std::str::FromStr;

use anyhow::{Context, anyhow};
use database::mungos::mongodb::bson::{
  Bson, Document, doc, oid::ObjectId,
};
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

/// Matches the Stack in mongo while its name, and what it deploys where,
/// are still as read. What a refresh or a deploy found out belongs to
/// those, and the Stack can change before it is stored.
pub fn unchanged(stack: &Stack) -> anyhow::Result<Document> {
  let config = &stack.config;
  let mut filter = doc! {
    "_id": ObjectId::from_str(&stack.id)?,
    "name": &stack.name,
  };
  for (field, value) in [
    ("server_id", Bson::from(&config.server_id)),
    ("linked_repo", Bson::from(&config.linked_repo)),
    ("git_provider", Bson::from(&config.git_provider)),
    ("git_https", Bson::from(config.git_https)),
    ("git_account", Bson::from(&config.git_account)),
    ("repo", Bson::from(&config.repo)),
    ("branch", Bson::from(&config.branch)),
    ("commit", Bson::from(&config.commit)),
    ("clone_path", Bson::from(&config.clone_path)),
    ("run_directory", Bson::from(&config.run_directory)),
    ("skip_secret_interp", Bson::from(config.skip_secret_interp)),
    ("secrets_collection", Bson::from(&config.secrets_collection)),
  ] {
    // A Stack stored before the field was added doesn't have it.
    filter.insert(
      format!("config.{field}"),
      doc! { "$in": [value, Bson::Null] },
    );
  }
  Ok(filter)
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
  use database::mungos::mongodb::bson::{Bson, doc, oid::ObjectId};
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

  #[test]
  fn unchanged_goes_by_what_decides_a_deploy() {
    let mut stack = Stack {
      id: ObjectId::new().to_hex(),
      name: "app".into(),
      ..Default::default()
    };
    let read = super::unchanged(&stack).unwrap();
    assert_eq!(read.get_str("name").unwrap(), "app");
    // A field that isn't stored reads as its default.
    assert_eq!(
      read.get_document("config.run_directory").unwrap(),
      &doc! { "$in": ["", Bson::Null] }
    );
    let changes: [fn(&mut Stack); 6] = [
      |stack| stack.name = "renamed".into(),
      |stack| stack.config.server_id = "other".into(),
      |stack| stack.config.repo = "me/other".into(),
      |stack| stack.config.run_directory = "other".into(),
      |stack| stack.config.git_https = !stack.config.git_https,
      |stack| stack.config.secrets_collection = "other".into(),
    ];
    for change in changes {
      let before = super::unchanged(&stack).unwrap();
      change(&mut stack);
      assert_ne!(super::unchanged(&stack).unwrap(), before);
    }
    // Nothing a refresh or a deploy found out depends on these.
    let before = super::unchanged(&stack).unwrap();
    stack.config.send_alerts = !stack.config.send_alerts;
    stack.description = "changed".into();
    assert_eq!(super::unchanged(&stack).unwrap(), before);
  }
}
