//! Read a Stack's files out of Core's own clone of its repo.

use std::{
  collections::{BTreeMap, BTreeSet},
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

static NONE: BTreeSet<String> = BTreeSet::new();

#[derive(Default)]
pub struct RemoteStackContents {
  /// Text files under the run directory, relative paths with `/`.
  pub files: Vec<FileContents>,
  /// Binary or large files, hashed but not read into memory.
  pub blobs: Vec<quadlet::Blob>,
  /// Paths among `files` and `blobs` with the executable bit.
  pub executable: BTreeSet<String>,
  /// Files which could not be read, with the error as contents.
  pub errors: Vec<FileContents>,
  /// The quadlet units parsed from `files`.
  pub units: Vec<QuadletUnit>,
  /// Short, for showing. Git could take it for a tag of that name.
  pub hash: Option<String>,
  /// The full hash.
  pub commit: Option<String>,
  pub message: Option<String>,
  /// Core's clone, for reading the files as of another commit.
  pub clone: PathBuf,
}

impl RemoteStackContents {
  /// Hash over the files, their executable bits if `modes`, and the
  /// values of the secrets they use if given. `None` if there is nothing
  /// to deploy.
  pub fn contents_hash(
    &self,
    modes: bool,
    secret_hashes: &BTreeMap<String, String>,
  ) -> Option<String> {
    (self.errors.is_empty() && !self.files.is_empty()).then(|| {
      quadlet::contents_hash(
        &self.files,
        &self.blobs,
        if modes { &self.executable } else { &NONE },
        secret_hashes,
      )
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
  let contents =
    read_checkout(stack, &repo_path, quadlet::read_stack_dir).await;
  Ok(RemoteStackContents {
    clone: repo_path,
    ..contents
  })
}

/// Read the Stack's files as of `commit` in Core's clone, by the rules an
/// agent that only takes signed deploys reads them with. The clone may be
/// behind, but not missing.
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
  let git_in = async |dir: &Path, args: &str| {
    run_standard_command(
      &format!("git {args}"),
      CommandOptions::default().path(dir),
    )
    .await
    .success()
  };
  let git = async |args: &str| git_in(clone, args).await;
  let _lock = git::lock_path(clone).await;
  let exists = format!("cat-file -e {commit}^{{commit}}");
  // Signed for a branch Core doesn't follow, or a rewritten one.
  if !git(&exists).await {
    git("fetch --no-tags origin +refs/tags/quomodo/*:refs/tags/quomodo/*").await;
    if !git(&exists).await {
      return Err(anyhow!("Commit {commit} is not in the repo"));
    }
  }
  // Borrows the clone's objects. A worktree of the clone would read its
  // .git/info/attributes, which the clone's own checkout goes by too.
  let dir = std::env::temp_dir()
    .join(format!("quomodo-{}", uuid::Uuid::new_v4()));
  let checked_out = git(&format!(
    "clone --shared --no-checkout --no-tags --template= . {}",
    dir.display()
  ))
  .await
    && git::ignore_attributes(&dir).await.is_ok()
    && git_in(
      &dir,
      &format!(
        "checkout --detach --force --no-recurse-submodules {commit}"
      ),
    )
    .await;
  let contents = if checked_out {
    Ok(RemoteStackContents {
      clone: clone.to_path_buf(),
      ..read_checkout(stack, &dir, quadlet::read_signed_dir).await
    })
  } else {
    Err(anyhow!("Failed to check out commit {commit}"))
  };
  let _ = tokio::fs::remove_dir_all(&dir).await;
  contents
}

async fn read_checkout(
  stack: &Stack,
  repo_path: &Path,
  read_dir: fn(&Path, &Path) -> anyhow::Result<quadlet::StackDir>,
) -> RemoteStackContents {
  let (hash, message) = git::get_commit_hash_info(repo_path)
    .await
    .map(|latest| (latest.hash, latest.message))
    .ok()
    .unzip();
  let head = run_standard_command(
    "git rev-parse HEAD",
    CommandOptions::default().path(repo_path),
  )
  .await;
  let commit = head.success().then(|| head.stdout.trim().to_string());
  let quadlet::StackDir {
    files,
    blobs,
    executable,
    errors,
    // The agent reports these when it deploys.
    skipped_links: _,
  } = match quadlet::resolve_run_directory(
    repo_path,
    &stack.config.run_directory,
  )
  .and_then(|dir| read_dir(repo_path, &dir))
  {
    Ok(res) => res,
    Err(e) => {
      return RemoteStackContents {
        errors: vec![FileContents {
          path: stack.config.run_directory.clone(),
          contents: format_serror(&e.into()),
        }],
        hash,
        commit,
        message,
        ..Default::default()
      };
    }
  };

  let units = quadlet::units_only(&quadlet::parse_units(&files));

  RemoteStackContents {
    files,
    blobs,
    executable,
    errors,
    units,
    hash,
    commit,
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
    // A tag can have a short hash as its name.
    git(&clone, &format!("tag {} {}", &commits[1][..7], commits[0]))
      .await;
    let latest =
      get_repo_stack_contents_at(&stack, &clone, &commits[1])
        .await
        .unwrap();
    assert_eq!(latest.commit.as_ref(), Some(&commits[1]));
    assert_eq!(read(&commits[1][..7]).await.unwrap(), "v2");
    // The clone is left as it was.
    assert_eq!(
      std::fs::read_to_string(clone.join("app/web.container"))
        .unwrap(),
      "v2"
    );
    std::fs::remove_dir_all(&dir).unwrap();
  }

  /// As `checks_out_the_signed_bytes` in the agent's tests: a secret in a
  /// file only one of them reads would stop the deploy, or be sent for
  /// nothing.
  #[tokio::test]
  async fn reads_a_commit_as_the_agent_does() {
    let dir = std::env::temp_dir()
      .join(format!("as-agent-{}", uuid::Uuid::new_v4()));
    let app = dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    git(&dir, "init -q -b main").await;
    for (path, contents) in [
      ("app/web.container", "a\n$Id$\n"),
      ("app/main.cf", "[[SECRET]]\n"),
      ("app/big.lfs", "pointer\n"),
      ("shared.txt", "shared\n"),
    ] {
      std::fs::write(dir.join(path), contents).unwrap();
    }
    for (to, name) in [
      ("../shared.txt", "shared"),
      ("../.git/../shared.txt", "through-git"),
    ] {
      std::os::unix::fs::symlink(to, app.join(name)).unwrap();
    }
    git(&dir, "add -A").await;
    // Added last, so the files above are stored as written.
    std::fs::write(
      dir.join(".gitattributes"),
      "*.container text eol=crlf ident\n*.cf working-tree-encoding=UTF-16\n*.lfs filter=lfs\n",
    )
    .unwrap();
    git(&dir, "add .gitattributes").await;
    git(&dir, "commit -q -m x").await;
    let commit = git(&dir, "rev-parse HEAD").await;

    let mut stack = Stack::default();
    stack.config.run_directory = String::from("app");
    let read = get_repo_stack_contents_at(&stack, &dir, &commit)
      .await
      .unwrap();
    let files = read
      .files
      .iter()
      .map(|f| (f.path.as_str(), f.contents.as_str()))
      .collect::<Vec<_>>();
    assert_eq!(
      files,
      vec![
        ("big.lfs", "pointer\n"),
        ("main.cf", "[[SECRET]]\n"),
        ("shared", "shared\n"),
        ("web.container", "a\n$Id$\n"),
      ]
    );
    assert!(read.blobs.is_empty());
    assert_eq!(read.clone, dir);
    std::fs::remove_dir_all(&dir).unwrap();
  }
}
