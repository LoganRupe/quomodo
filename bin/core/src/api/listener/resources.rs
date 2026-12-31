use std::{str::FromStr, sync::OnceLock};

use anyhow::Context;
use komodo_client::{
  api::{
    execute::*,
    write::{RefreshResourceSyncPending, RefreshStackCache},
  },
  entities::{
    action::Action, procedure::Procedure, repo::Repo, stack::Stack,
    sync::ResourceSync, user::git_webhook_user,
  },
};
use mogh_resolver::Resolve;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
  api::{
    execute::{ExecuteArgs, ExecuteRequest},
    write::WriteArgs,
  },
  helpers::update::{init_execution_update, resolve_execution},
  resource,
  stack::signed::{get_signed_commit, takes_only_signed},
};

use super::{ANY_BRANCH, ListenerLockCache, coalesce::Coalescer};

/// Coalesces webhook runs per resource and execution, so a burst of
/// pushes gives at most one run in progress and one pending rather
/// than one queued run per push. Not used for Actions: each Action
/// run receives its own webhook body.
fn webhook_runs() -> &'static Coalescer {
  static WEBHOOK_RUNS: OnceLock<Coalescer> = OnceLock::new();
  WEBHOOK_RUNS.get_or_init(Default::default)
}

/// Key for [webhook_runs]: the resource id and the execution.
fn run_key<E>(id: &str) -> String {
  format!("{id}/{}", std::any::type_name::<E>())
}

// ======
//  REPO
// ======

impl super::CustomSecret for Repo {
  fn custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

fn repo_locks() -> &'static ListenerLockCache {
  static REPO_LOCKS: OnceLock<ListenerLockCache> = OnceLock::new();
  REPO_LOCKS.get_or_init(Default::default)
}

pub trait RepoExecution {
  async fn resolve(repo: Repo) -> anyhow::Result<()>;
}

impl RepoExecution for CloneRepo {
  async fn resolve(repo: Repo) -> anyhow::Result<()> {
    let user = git_webhook_user().to_owned();
    let req =
      crate::api::execute::ExecuteRequest::CloneRepo(CloneRepo {
        repo: repo.id,
      });
    let update = init_execution_update(&req, &user).await?;
    let crate::api::execute::ExecuteRequest::CloneRepo(req) = req
    else {
      unreachable!()
    };
    resolve_execution(
      req,
      &ExecuteArgs {
        user,
        update,
        task_id: Uuid::new_v4(),
      },
    )
    .await
    .map_err(|e| e.error)?;
    Ok(())
  }
}

impl RepoExecution for PullRepo {
  async fn resolve(repo: Repo) -> anyhow::Result<()> {
    let user = git_webhook_user().to_owned();
    let req =
      crate::api::execute::ExecuteRequest::PullRepo(PullRepo {
        repo: repo.id,
      });
    let update = init_execution_update(&req, &user).await?;
    let crate::api::execute::ExecuteRequest::PullRepo(req) = req
    else {
      unreachable!()
    };
    resolve_execution(
      req,
      &ExecuteArgs {
        user,
        update,
        task_id: Uuid::new_v4(),
      },
    )
    .await
    .map_err(|e| e.error)?;
    Ok(())
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoWebhookOption {
  Clone,
  Pull,
}

pub async fn handle_repo_webhook<B: super::ExtractBranch>(
  option: RepoWebhookOption,
  repo: Repo,
  body: String,
) -> anyhow::Result<()> {
  match option {
    RepoWebhookOption::Clone => {
      handle_repo_webhook_inner::<B, CloneRepo>(repo, body).await
    }
    RepoWebhookOption::Pull => {
      handle_repo_webhook_inner::<B, PullRepo>(repo, body).await
    }
  }
}

async fn handle_repo_webhook_inner<
  B: super::ExtractBranch,
  E: RepoExecution,
>(
  repo: Repo,
  body: String,
) -> anyhow::Result<()> {
  if !repo.config.webhook_enabled {
    return Ok(());
  }

  if !B::branch_matches(&body, &repo.config.branch)? {
    return Ok(());
  }

  webhook_runs()
    .run(run_key::<E>(&repo.id), || async {
      // Serialize with the other execution on the same repo.
      // It would fail if we let it go through from action state busy.
      let lock = repo_locks().get_or_insert_default(&repo.id).await;
      let _lock = lock.lock().await;
      E::resolve(repo.clone()).await
    })
    .await
}

// =======
//  STACK
// =======

impl super::CustomSecret for Stack {
  fn custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

fn stack_locks() -> &'static ListenerLockCache {
  static STACK_LOCKS: OnceLock<ListenerLockCache> = OnceLock::new();
  STACK_LOCKS.get_or_init(Default::default)
}

pub trait StackExecution {
  async fn resolve(stack: Stack) -> mogh_error::Result<()>;
}

impl StackExecution for RefreshStackCache {
  async fn resolve(stack: Stack) -> mogh_error::Result<()> {
    RefreshStackCache { stack: stack.id }
      .resolve(&WriteArgs {
        user: git_webhook_user().to_owned(),
      })
      .await?;
    Ok(())
  }
}

impl StackExecution for DeployStack {
  async fn resolve(stack: Stack) -> mogh_error::Result<()> {
    let user = git_webhook_user().to_owned();
    if stack.config.webhook_force_deploy {
      let req = ExecuteRequest::DeployStack(DeployStack {
        stack: stack.id,
        services: Vec::new(),
        no_cache: false,
      });
      let update = init_execution_update(&req, &user).await?;
      let ExecuteRequest::DeployStack(req) = req else {
        unreachable!()
      };
      resolve_execution(
        req,
        &ExecuteArgs {
          user,
          update,
          task_id: Uuid::new_v4(),
        },
      )
      .await
      .map_err(|e| e.error)?;
    } else {
      let req =
        ExecuteRequest::DeployStackIfChanged(DeployStackIfChanged {
          stack: stack.id,
        });
      let update = init_execution_update(&req, &user).await?;
      let ExecuteRequest::DeployStackIfChanged(req) = req else {
        unreachable!()
      };
      req
        .resolve(&ExecuteArgs {
          user,
          update,
          task_id: Uuid::new_v4(),
        })
        .await
        .map_err(|e| e.error)?;
    }

    Ok(())
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StackWebhookOption {
  Refresh,
  Deploy,
}

pub async fn handle_stack_webhook<B: super::ExtractBranch>(
  option: StackWebhookOption,
  stack: Stack,
  body: String,
) -> anyhow::Result<()> {
  match option {
    StackWebhookOption::Refresh => {
      handle_stack_webhook_inner::<B, RefreshStackCache>(stack, body)
        .await
    }
    StackWebhookOption::Deploy => {
      handle_stack_webhook_inner::<B, DeployStack>(stack, body).await
    }
  }
}

pub async fn handle_stack_webhook_inner<
  B: super::ExtractBranch,
  E: StackExecution,
>(
  stack: Stack,
  body: String,
) -> anyhow::Result<()> {
  if !stack.config.webhook_enabled {
    return Ok(());
  }

  // Use the correct target branch when using linked repo.
  let branch = if stack.config.linked_repo.is_empty() {
    stack.config.branch.clone()
  } else {
    resource::get::<Repo>(&stack.config.linked_repo)
      .await
      .context("Failed to find 'linked_repo'")?
      .config
      .branch
  };

  // On a Server that only takes signed deploys, the signature its agent
  // goes by for this Stack is what lets it deploy.
  let signs_this = match B::extract_ref(&body)? {
    Some(pushed)
      if pushed.starts_with("refs/tags/quomodo/")
        && pushed.contains(&format!("/{}/", stack.name))
        && !B::is_deletion(&body)?
        && takes_only_signed(&stack).await =>
    {
      get_signed_commit(&stack)
        .await
        .context("Failed to check a pushed signature")?
        .tag
        .is_some_and(|tag| pushed == format!("refs/tags/{tag}"))
    }
    _ => false,
  };
  if !signs_this && !B::branch_matches(&body, &branch)? {
    return Ok(());
  }

  webhook_runs()
    .run(run_key::<E>(&stack.id), || async {
      // Serialize with the other execution on the same stack.
      // It would fail if we let it go through, from "action state busy".
      let lock = stack_locks().get_or_insert_default(&stack.id).await;
      let _lock = lock.lock().await;
      E::resolve(stack.clone()).await.map_err(|e| e.error)
    })
    .await
}

// ======
//  SYNC
// ======

impl super::CustomSecret for ResourceSync {
  fn custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

fn sync_locks() -> &'static ListenerLockCache {
  static SYNC_LOCKS: OnceLock<ListenerLockCache> = OnceLock::new();
  SYNC_LOCKS.get_or_init(Default::default)
}

pub trait SyncExecution {
  async fn resolve(sync: ResourceSync) -> anyhow::Result<()>;
}

impl SyncExecution for RefreshResourceSyncPending {
  async fn resolve(sync: ResourceSync) -> anyhow::Result<()> {
    RefreshResourceSyncPending { sync: sync.id }
      .resolve(&WriteArgs {
        user: git_webhook_user().to_owned(),
      })
      .await
      .map_err(|e| e.error)?;
    Ok(())
  }
}

impl SyncExecution for RunSync {
  async fn resolve(sync: ResourceSync) -> anyhow::Result<()> {
    let user = git_webhook_user().to_owned();
    let req = ExecuteRequest::RunSync(RunSync {
      sync: sync.id,
      resource_type: None,
      resources: None,
    });
    let update = init_execution_update(&req, &user).await?;
    let ExecuteRequest::RunSync(req) = req else {
      unreachable!()
    };
    resolve_execution(
      req,
      &ExecuteArgs {
        user,
        update,
        task_id: Uuid::new_v4(),
      },
    )
    .await
    .map_err(|e| e.error)?;
    Ok(())
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncWebhookOption {
  Refresh,
  Sync,
}

pub async fn handle_sync_webhook<B: super::ExtractBranch>(
  option: SyncWebhookOption,
  sync: ResourceSync,
  body: String,
) -> anyhow::Result<()> {
  match option {
    SyncWebhookOption::Refresh => {
      handle_sync_webhook_inner::<B, RefreshResourceSyncPending>(
        sync, body,
      )
      .await
    }
    SyncWebhookOption::Sync => {
      handle_sync_webhook_inner::<B, RunSync>(sync, body).await
    }
  }
}

async fn handle_sync_webhook_inner<
  B: super::ExtractBranch,
  E: SyncExecution,
>(
  sync: ResourceSync,
  body: String,
) -> anyhow::Result<()> {
  if !sync.config.webhook_enabled {
    return Ok(());
  }

  // Use the correct target branch when using linked repo.
  let branch = if sync.config.linked_repo.is_empty() {
    sync.config.branch.clone()
  } else {
    resource::get::<Repo>(&sync.config.linked_repo)
      .await
      .context("Failed to find 'linked_repo'")?
      .config
      .branch
  };

  if !B::branch_matches(&body, &branch)? {
    return Ok(());
  }

  webhook_runs()
    .run(run_key::<E>(&sync.id), || async {
      // Serialize with the other execution on the same sync.
      // It would fail if we let it go through from action state busy.
      let lock = sync_locks().get_or_insert_default(&sync.id).await;
      let _lock = lock.lock().await;
      E::resolve(sync.clone()).await
    })
    .await
}

// ===========
//  PROCEDURE
// ===========

impl super::CustomSecret for Procedure {
  fn custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

pub async fn handle_procedure_webhook<B: super::ExtractBranch>(
  procedure: Procedure,
  target_branch: &str,
  body: String,
) -> anyhow::Result<()> {
  if !procedure.config.webhook_enabled {
    return Ok(());
  }

  if target_branch != ANY_BRANCH
    && !B::branch_matches(&body, target_branch)?
  {
    return Ok(());
  }

  // The coalescer runs one procedure run at a time per procedure,
  // so it would not fail from action state busy.
  webhook_runs()
    .run(run_key::<RunProcedure>(&procedure.id), || async {
      let user = git_webhook_user().to_owned();
      let req = ExecuteRequest::RunProcedure(RunProcedure {
        procedure: procedure.id.clone(),
      });
      let update = init_execution_update(&req, &user).await?;
      let ExecuteRequest::RunProcedure(req) = req else {
        unreachable!()
      };
      resolve_execution(
        req,
        &ExecuteArgs {
          user,
          update,
          task_id: Uuid::new_v4(),
        },
      )
      .await
      .map_err(|e| e.error)?;
      Ok(())
    })
    .await
}

// ========
//  ACTION
// ========

impl super::CustomSecret for Action {
  fn custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

fn action_locks() -> &'static ListenerLockCache {
  static ACTION_LOCKS: OnceLock<ListenerLockCache> = OnceLock::new();
  ACTION_LOCKS.get_or_init(Default::default)
}

pub async fn handle_action_webhook<B: super::ExtractBranch>(
  action: Action,
  target_branch: &str,
  body: String,
) -> anyhow::Result<()> {
  if !action.config.webhook_enabled {
    return Ok(());
  }

  // Acquire and hold lock to make a task queue for
  // subsequent listener calls on same resource.
  // It would fail if we let it go through from action state busy.
  let lock = action_locks().get_or_insert_default(&action.id).await;
  let _lock = lock.lock().await;

  let Some(args) = action_webhook_args::<B>(&body, target_branch)?
  else {
    return Ok(());
  };
  let user = git_webhook_user().to_owned();

  let req = ExecuteRequest::RunAction(RunAction {
    action: action.id,
    args: args.into(),
  });
  let update = init_execution_update(&req, &user).await?;
  let ExecuteRequest::RunAction(req) = req else {
    unreachable!()
  };
  resolve_execution(
    req,
    &ExecuteArgs {
      user,
      update,
      task_id: Uuid::new_v4(),
    },
  )
  .await
  .map_err(|e| e.error)?;
  Ok(())
}

fn action_webhook_args<B: super::ExtractBranch>(
  body: &str,
  target_branch: &str,
) -> anyhow::Result<Option<serde_json::Map<String, serde_json::Value>>>
{
  let branch = B::extract_branch(body)?;
  if target_branch != ANY_BRANCH {
    let branch = branch
      .as_deref()
      .context("Webhook payload has no ref for branch filtering")?;
    if branch != target_branch {
      debug!(
        "Ignoring webhook | push to branch '{branch}' does not match expected branch '{target_branch}'"
      );
      return Ok(None);
    }
  }

  let body = serde_json::Value::from_str(body)
    .context("Failed to deserialize webhook body")?;
  let mut args = serde_json::Map::new();
  args.insert("WEBHOOK_BODY".into(), body);
  if let Some(branch) = branch {
    args.insert("WEBHOOK_BRANCH".into(), branch.into());
  }
  Ok(Some(args))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::api::listener::integrations::{
    github::Github, gitlab::Gitlab,
  };

  fn check_action_webhook_branches<B: super::super::ExtractBranch>() {
    let body = r#"{"action":"opened","pull_request":{"head":{"ref":"feature"}}}"#;
    let args =
      action_webhook_args::<B>(body, ANY_BRANCH).unwrap().unwrap();
    assert_eq!(
      args["WEBHOOK_BODY"]["pull_request"]["head"]["ref"],
      "feature"
    );
    assert!(!args.contains_key("WEBHOOK_BRANCH"));
    assert!(action_webhook_args::<B>(body, "main").is_err());
    assert!(B::branch_matches(body, "main").is_err());

    let push = r#"{"ref":"refs/heads/main","after":"abc123"}"#;
    for target in [ANY_BRANCH, "main"] {
      let args =
        action_webhook_args::<B>(push, target).unwrap().unwrap();
      assert_eq!(args["WEBHOOK_BRANCH"], "main");
      assert_eq!(args["WEBHOOK_BODY"]["after"], "abc123");
    }
    assert!(
      action_webhook_args::<B>(push, "other").unwrap().is_none()
    );
    assert!(B::branch_matches(push, "main").unwrap());
    assert!(!B::branch_matches(push, "other").unwrap());

    // What quomodo-sign pushes is no push to a branch.
    let signed =
      r#"{"ref":"refs/tags/quomodo/web-01/app/20260101T000000Z"}"#;
    assert!(
      action_webhook_args::<B>(signed, "main").unwrap().is_none()
    );
    assert!(!B::branch_matches(signed, "main").unwrap());
    assert_eq!(
      B::extract_ref(signed).unwrap().unwrap(),
      "refs/tags/quomodo/web-01/app/20260101T000000Z"
    );
    assert!(!B::is_deletion(signed).unwrap());
    let deleted = r#"{"ref":"refs/tags/quomodo/web-01/app/20260101T000000Z","before":"1d","after":"0000000000000000000000000000000000000000"}"#;
    assert!(B::is_deletion(deleted).unwrap());
    // Nor is a branch named like one a signature.
    let branch = r#"{"ref":"refs/heads/refs/tags/quomodo/web-01/app/20260101T000000Z"}"#;
    assert!(
      B::extract_ref(branch)
        .unwrap()
        .unwrap()
        .starts_with("refs/heads/")
    );

    for invalid in ["{", r#"{"ref":42}"#, r#"{"ref":[]}"#] {
      assert!(action_webhook_args::<B>(invalid, ANY_BRANCH).is_err());
    }
  }

  #[test]
  fn github_action_webhook_branches() {
    check_action_webhook_branches::<Github>();
  }

  #[test]
  fn gitlab_action_webhook_branches() {
    check_action_webhook_branches::<Gitlab>();
  }
}
