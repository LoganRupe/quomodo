use std::sync::{Arc, OnceLock};

use anyhow::{Context, anyhow};
use database::mungos::mongodb::bson::{
  Document, doc, to_bson, to_vec,
};
use komodo_client::{
  api::write::*,
  entities::{
    NoData, permission::PermissionLevel, repo::Repo, stack::Stack,
    update::Update,
  },
};
use mogh_cache::CloneCache;
use mogh_resolver::Resolve;
use tokio::sync::Mutex;

use crate::{
  permission::get_check_permissions,
  resource,
  stack::{
    remote::{
      RemoteStackContents, get_repo_stack_contents,
      get_repo_stack_contents_at,
    },
    signed::{
      SignedStack, Waiting, ask_signed_deploys, check_waiting,
      get_signed_stack, signed_deploys,
    },
    unchanged,
  },
  state::db_client,
};

use super::WriteArgs;

impl Resolve<WriteArgs> for CreateStack {
  #[instrument(
    "CreateStack",
    skip_all,
    fields(
      operator = user.id,
      stack = self.name,
      config = serde_json::to_string(&self.config).unwrap(),
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<Stack> {
    resource::create::<Stack>(&self.name, self.config, None, user)
      .await
  }
}

impl Resolve<WriteArgs> for CopyStack {
  #[instrument(
    "CopyStack",
    skip_all,
    fields(
      operator = user.id,
      stack = self.name,
      copy_stack = self.id,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<Stack> {
    let Stack { config, .. } = get_check_permissions::<Stack>(
      &self.id,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;

    resource::create::<Stack>(&self.name, config.into(), None, user)
      .await
  }
}

impl Resolve<WriteArgs> for DeleteStack {
  #[instrument(
    "DeleteStack",
    skip_all,
    fields(
      operator = user.id,
      stack = self.id,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<Stack> {
    Ok(resource::delete::<Stack>(&self.id, user).await?)
  }
}

impl Resolve<WriteArgs> for UpdateStack {
  #[instrument(
    "UpdateStack",
    skip_all,
    fields(
      operator = user.id,
      stack = self.id,
      update = serde_json::to_string(&self.config).unwrap(),
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<Stack> {
    Ok(resource::update::<Stack>(&self.id, self.config, user).await?)
  }
}

impl Resolve<WriteArgs> for RenameStack {
  #[instrument(
    "RenameStack",
    skip_all,
    fields(
      operator = user.id,
      stack = self.id,
      new_name = self.name
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<Update> {
    Ok(resource::rename::<Stack>(&self.id, &self.name, user).await?)
  }
}

impl Resolve<WriteArgs> for RefreshStackCache {
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<NoData> {
    // Even though this is a write request, this doesn't change any config. Anyone that can execute the
    // stack should be able to do this.
    let stack = get_check_permissions::<Stack>(
      &self.stack,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;

    refresh_stack_cache(&stack, None).await?;

    Ok(NoData {})
  }
}

/// Mongo refuses a document over 16 MiB. Leaves 1 MiB for the config.
const MAX_INFO_BYTES: usize = 15 * 1024 * 1024;

/// One refresh of a Stack at a time, or one that asked the agent first could
/// store its answer last.
fn refresh_locks() -> &'static CloneCache<String, Arc<Mutex<()>>> {
  static REFRESH_LOCKS: OnceLock<CloneCache<String, Arc<Mutex<()>>>> =
    OnceLock::new();
  REFRESH_LOCKS.get_or_init(Default::default)
}

pub struct Refreshed {
  pub latest: RemoteStackContents,
  /// What the agent would deploy, for a Server that only takes signed
  /// deploys.
  pub signed: Option<anyhow::Result<SignedStack>>,
  /// `None` if the agent can't be reached to say.
  pub takes_only_signed: Option<bool>,
  /// Where the files were read from. Either can have changed since.
  pub stack: Stack,
  pub repo: Option<Repo>,
}

/// Pull the stack repo into Core's cache, read the stack directory,
/// and store the latest files / units / commit on the Stack. `asked` is what
/// `ask_signed_deploys` just said, if it was asked.
pub async fn refresh_stack_cache(
  stack: &Stack,
  asked: Option<bool>,
) -> anyhow::Result<Refreshed> {
  let lock = refresh_locks().get_or_insert_default(&stack.id).await;
  let _lock = lock.lock().await;
  // Its config may have changed while this waited.
  let stack = resource::get::<Stack>(&stack.id).await?;

  let repo = if !stack.config.linked_repo.is_empty() {
    resource::get::<Repo>(&stack.config.linked_repo)
      .await?
      .into()
  } else {
    None
  };

  if stack.config.repo.is_empty() && repo.is_none() {
    // Nothing to read without a repo
    return Ok(Refreshed {
      latest: Default::default(),
      signed: None,
      takes_only_signed: asked,
      stack,
      repo,
    });
  }

  let mut contents =
    get_repo_stack_contents(&stack, repo.as_ref()).await?;

  let waits = stack.info.awaiting_signature.is_some()
    || stack.info.signed_hash.is_some();
  let takes_only_signed = match asked {
    Some(_) => asked,
    None => match signed_deploys(&stack).await {
      // Not by an answer from before the agent restarted: that would drop
      // what the Stack waits for.
      Some(false) if waits => ask_signed_deploys(&stack).await,
      cached => cached,
    },
  };
  let (waiting, signed) = match takes_only_signed {
    // Keep what is stored until the agent says.
    None => (None, None),
    Some(false) => (Some(Waiting::default()), None),
    // Whatever fails is an error, not `None`: that would deploy the latest
    // files. They are still worth storing.
    Some(true) => {
      let checked = async {
        let Some(commit) = contents.commit.clone() else {
          return Err(anyhow!(
            "Failed to read the latest commit of the Stack's repo. {}",
            contents
              .errors
              .iter()
              .map(|e| format!("{}: {}", e.path, e.contents))
              .collect::<Vec<_>>()
              .join("\n")
          ));
        };
        // By the agent's rules, or they could differ from the signed
        // files for ever.
        contents =
          get_repo_stack_contents_at(&stack, &contents.clone, &commit)
            .await?;
        let signed = get_signed_stack(&stack, &contents).await?;
        // A deploy may have ended since the Stack was read above.
        let stack = resource::get::<Stack>(&stack.id).await?;
        let waiting = check_waiting(
          &contents,
          &signed,
          stack.info.deployed_files_hash.as_ref(),
        );
        Ok((waiting, signed))
      }
      .await;
      match checked {
        Ok((waiting, signed)) => (Some(waiting), Some(Ok(signed))),
        Err(e) => {
          warn!(
            "Failed to check the signature of Stack {} | {e:#}",
            stack.name
          );
          (None, Some(Err(e)))
        }
      }
    }
  };

  db_client()
    .stacks
    .update_one(
      // A change to the Stack refreshes it again, once this is done.
      unchanged(&stack)?,
      doc! { "$set": refreshed_info(&contents, waiting)? },
    )
    .await
    .context("failed to update stack info on db")?;

  Ok(Refreshed {
    latest: contents,
    signed,
    takes_only_signed,
    stack,
    repo,
  })
}

/// The fields of `StackInfo` a refresh stores. Never what is deployed: a
/// deploy may have stored that since the refresh read the Stack.
fn refreshed_info(
  contents: &RemoteStackContents,
  waiting: Option<Waiting>,
) -> anyhow::Result<Document> {
  let context = "failed to serialize stack info to bson";
  let mut info = doc! {
    "info.latest_units": to_bson(&contents.units).context(context)?,
    "info.remote_contents":
      to_bson(&contents.files).context(context)?,
    "info.remote_errors":
      to_bson(&contents.errors).context(context)?,
    "info.latest_hash": &contents.hash,
    "info.latest_message": &contents.message,
  };

  // A deploy stores these a second time, as the deployed files. Fail
  // here, before it changes the host, if mongo would refuse the result.
  let latest = to_vec(&info)
    .context("failed to serialize stack files to bson")?;
  if latest.len() * 2 > MAX_INFO_BYTES {
    return Err(anyhow!(
      "The stack's files are too large to store. Point the run directory at the directory holding the stack's unit files."
    ));
  }

  if let Some(waiting) = waiting {
    info
      .insert("info.awaiting_signature", waiting.awaiting_signature);
    info.insert("info.signed_hash", waiting.signed_hash);
  }
  Ok(info)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_refresh_leaves_what_is_deployed_alone() {
    let contents = RemoteStackContents {
      hash: Some(String::from("abc1234")),
      ..Default::default()
    };
    // The agent could not be asked.
    let info = refreshed_info(&contents, None).unwrap();
    assert_eq!(info.get_str("info.latest_hash").unwrap(), "abc1234");
    assert!(!info.keys().any(|key| {
      key.starts_with("info.deployed")
        || key == "info.awaiting_signature"
        || key == "info.signed_hash"
    }));
    // It was, and nothing waits.
    let info =
      refreshed_info(&contents, Some(Waiting::default())).unwrap();
    assert!(info.is_null("info.awaiting_signature"));
    assert!(info.is_null("info.signed_hash"));
  }
}
