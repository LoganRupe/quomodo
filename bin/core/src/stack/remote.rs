//! Read a Stack's files out of Core's own clone of its repo.

use std::{
  collections::BTreeMap,
  path::{Path, PathBuf},
};

use anyhow::{Context, anyhow};
use command::{CommandOptions, run_standard_command};
use formatting::format_serror;
use komodo_client::entities::{
  FileContents, RepoExecutionArgs,
  repo::Repo,
  stack::{QuadletUnit, Stack},
  update::Log,
};

use crate::{config::core_config, helpers::git_token};

#[derive(Default)]
pub struct RemoteStackContents {
  /// Text files under the run directory, relative paths with `/`.
  pub files: Vec<FileContents>,
  /// Binary or large files, hashed but not read into memory.
  pub blobs: Vec<quadlet::Blob>,
  /// Files which could not be read, with the error as contents.
  pub errors: Vec<FileContents>,
  /// The quadlet units parsed from `files`.
  pub units: Vec<QuadletUnit>,
  pub hash: Option<String>,
  pub message: Option<String>,
  /// Core's clone, for reading the files as of another commit.
  pub clone: PathBuf,
}

impl RemoteStackContents {
  /// Hash over the files, and the values of the secrets they use if
  /// given. `None` if there is nothing to deploy.
  pub fn contents_hash(
    &self,
    secret_hashes: &BTreeMap<String, String>,
  ) -> Option<String> {
    (self.errors.is_empty() && !self.files.is_empty()).then(|| {
      quadlet::contents_hash(&self.files, &self.blobs, secret_hashes)
    })
  }
}

pub async fn get_repo_stack_contents(
  stack: &Stack,
  repo: Option<&Repo>,
) -> anyhow::Result<RemoteStackContents> {
  let clone_args: RepoExecutionArgs =
    repo.map(Into::into).unwrap_or(stack.into());
  let (repo_path, logs, _, _) = ensure_remote_repo(clone_args)
    .await
    .context("Failed to clone stack repo")?;

  // Ensure clone / pull successful,
  // propogate error log -> 'errors' and return.
  if let Some(failure) = logs.iter().find(|log| !log.success) {
    return Ok(RemoteStackContents {
      errors: vec![FileContents {
        path: format!("Failed at: {}", failure.stage),
        contents: failure.combined(),
      }],
      ..Default::default()
    });
  }

  let _lock = git::lock_path(&repo_path).await;
  // Another pull may have moved the clone on before the lock was ours.
  let contents = read_checkout(stack, &repo_path).await;
  Ok(RemoteStackContents {
    clone: repo_path,
    ..contents
  })
}

/// Read the Stack's files as of `commit` in Core's clone. The clone may
/// be behind, but not missing.
pub async fn get_repo_stack_contents_at(
  stack: &Stack,
  clone: &Path,
  commit: &str,
) -> anyhow::Result<RemoteStackContents> {
  // It may come from an agent, and goes on a command line.
  if commit.is_empty()
    || !commit.chars().all(|c| c.is_ascii_hexdigit())
  {
    return Err(anyhow!("'{commit}' is not a commit hash"));
  }
  let git = async |args: &str| {
    run_standard_command(
      &format!("git {args}"),
      CommandOptions::default().path(clone),
    )
    .await
    .success()
  };
  let _lock = git::lock_path(clone).await;
  let exists = format!("cat-file -e {commit}^{{commit}}");
  // Signed for a branch Core doesn't follow, or a rewritten one.
  if !git(&exists).await {
    git("fetch --no-tags origin +refs/tags/quomodo/*:refs/tags/quomodo/*").await;
    if !git(&exists).await {
      return Err(anyhow!("Commit {commit} is not in the repo"));
    }
  }
  let dir = std::env::temp_dir()
    .join(format!("quomodo-{}", uuid::Uuid::new_v4()));
  let checkout = dir.display();
  let contents = if git(&format!(
    "worktree add --detach --force {checkout} {commit}"
  ))
  .await
  {
    Ok(read_checkout(stack, &dir).await)
  } else {
    Err(anyhow!("Failed to check out commit {commit}"))
  };
  if !git(&format!("worktree remove --force {checkout}")).await {
    let _ = tokio::fs::remove_dir_all(&dir).await;
    git("worktree prune").await;
  }
  contents
}

async fn read_checkout(
  stack: &Stack,
  repo_path: &Path,
) -> RemoteStackContents {
  let (hash, message) = git::get_commit_hash_info(repo_path)
    .await
    .map(|latest| (latest.hash, latest.message))
    .ok()
    .unzip();
  let quadlet::StackDir {
    files,
    blobs,
    errors,
    // The agent reports these when it deploys.
    skipped_links: _,
  } = match quadlet::resolve_run_directory(
    repo_path,
    &stack.config.run_directory,
  )
  .and_then(|dir| quadlet::read_stack_dir(repo_path, &dir))
  {
    Ok(res) => res,
    Err(e) => {
      return RemoteStackContents {
        errors: vec![FileContents {
          path: stack.config.run_directory.clone(),
          contents: format_serror(&e.into()),
        }],
        hash,
        message,
        ..Default::default()
      };
    }
  };

  let units = quadlet::units_only(&quadlet::parse_units(&files));

  RemoteStackContents {
    files,
    blobs,
    errors,
    units,
    hash,
    message,
    clone: PathBuf::new(),
  }
}

/// Returns (destination, logs, hash, message)
pub async fn ensure_remote_repo(
  mut clone_args: RepoExecutionArgs,
) -> anyhow::Result<(PathBuf, Vec<Log>, Option<String>, Option<String>)>
{
  let config = core_config();

  let access_token = if let Some(username) = &clone_args.account {
    git_token(&clone_args.provider, username, |https| {
        clone_args.https = https
      })
      .await
      .with_context(
        || format!("Failed to get git token in call to db. Stopping run. | {} | {username}", clone_args.provider),
      )?
  } else {
    None
  };

  let repo_path =
    clone_args.unique_path(&core_config().repo_directory)?;
  clone_args.destination = Some(repo_path.display().to_string());

  git::pull_or_clone(clone_args, &config.repo_directory, access_token)
    .await
    .context("Failed to clone stack repo")
    .map(|(res, _)| {
      (repo_path, res.logs, res.commit_hash, res.commit_message)
    })
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use komodo_client::entities::stack::Stack;

  use super::get_repo_stack_contents_at;

  async fn git(dir: &Path, args: &str) -> String {
    let out = command::run_standard_command(
      &format!(
        "git -c user.name=t -c user.email=t@example.com {args}"
      ),
      command::CommandOptions::default().path(dir),
    )
    .await;
    assert!(out.success(), "git {args}: {}", out.stderr);
    out.stdout.trim().to_string()
  }

  #[tokio::test]
  async fn reads_a_commit_the_clone_has_moved_past_or_never_had() {
    let dir = std::env::temp_dir()
      .join(format!("at-commit-{}", uuid::Uuid::new_v4()));
    let origin = dir.join("origin");
    std::fs::create_dir_all(origin.join("app")).unwrap();
    git(&origin, "init -q -b main").await;
    let mut commits = Vec::new();
    for contents in ["v1", "v2", "signed elsewhere"] {
      std::fs::write(origin.join("app/web.container"), contents)
        .unwrap();
      git(&origin, "add -A").await;
      git(&origin, "commit -q -m x").await;
      commits.push(git(&origin, "rev-parse HEAD").await);
    }
    // The last one is only reachable from its tag.
    git(&origin, "tag -a -m x quomodo/web-01/app/20260101T000000Z")
      .await;
    git(&origin, "reset -q --hard HEAD~1").await;
    git(&dir, "clone -q --no-tags --single-branch origin clone")
      .await;
    git(&dir.join("clone"), "gc -q --prune=now").await;

    let clone = dir.join("clone");
    let mut stack = Stack::default();
    stack.config.run_directory = String::from("app");
    let read = async |commit: &str| {
      get_repo_stack_contents_at(&stack, &clone, commit)
        .await
        .map(|contents| contents.files[0].contents.clone())
    };
    assert_eq!(read(&commits[0]).await.unwrap(), "v1");
    assert_eq!(read(&commits[0][..7]).await.unwrap(), "v1");
    assert_eq!(read(&commits[2]).await.unwrap(), "signed elsewhere");
    assert!(read(&"0".repeat(40)).await.is_err());
    for bad in ["", "main", "--help", "abc; id"] {
      let e = read(bad).await.unwrap_err();
      assert!(format!("{e}").contains("not a commit hash"));
    }
    // The clone is left as it was.
    assert_eq!(
      std::fs::read_to_string(clone.join("app/web.container"))
        .unwrap(),
      "v2"
    );
    let worktrees = git(&clone, "worktree list").await;
    assert_eq!(worktrees.lines().count(), 1, "{worktrees}");
    std::fs::remove_dir_all(&dir).unwrap();
  }
}
