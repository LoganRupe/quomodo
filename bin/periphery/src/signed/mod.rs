//! Signed deploys: with `signed_deploys` set, this host only deploys a
//! commit that a signer in its own policy file signed for it, whatever Core
//! or the git server says. See docs/signed-deploys.md.

use std::{
  os::unix::fs::PermissionsExt as _,
  path::{Path, PathBuf},
};

use anyhow::{Context, anyhow};
use chrono::Utc;
use formatting::format_serror;
use komodo_client::entities::{
  RepoExecutionArgs, repo::Repo, stack::Stack, update::Log,
};
use mogh_resolver::Resolve;
use periphery_client::api::quadlet::{GetSignedCommit, SignedCommit};
use serde::{Deserialize, Serialize};

use crate::{
  api::PeripheryRequest,
  config::periphery_config,
  quadlet::{
    PulledStack, StackDir, path_name, read_signed_dir,
    resolve_run_directory, sha256_hex,
  },
};

mod git;
mod policy;
mod signature;
mod tag;
#[cfg(test)]
mod tests;

use git::PrivateDir;
use policy::{Policy, StackPolicy};

pub fn enabled() -> bool {
  periphery_config().signed_deploys.is_some()
}

/// Where the policy is and where to keep state.
struct Signed {
  policy: PathBuf,
  policy_owner: u32,
  policy_top: PathBuf,
  /// Holds `<stack>.json`, the newest tag accepted for each Stack, and
  /// `work/`, the checkouts.
  directory: PathBuf,
}

impl Signed {
  fn configured() -> Option<Signed> {
    let config = periphery_config();
    Some(Signed {
      policy: config.signed_deploys.clone()?,
      policy_owner: 0,
      policy_top: PathBuf::from("/"),
      directory: config.root_directory.join("signed"),
    })
  }

  fn policy(&self) -> anyhow::Result<Policy> {
    Policy::load(&self.policy, self.policy_owner, &self.policy_top)
  }
}

/// Log the mode at startup, and clear checkouts an agent that was killed
/// left behind. A bad policy refuses deploys, not the connection to Core.
pub fn startup() {
  let Some(signed) = Signed::configured() else {
    return;
  };
  let _ = std::fs::remove_dir_all(signed.directory.join("work"));
  match signed.policy() {
    Ok(policy) => info!(
      "Signed deploys are on: this host is '{}', signers {}",
      policy.host,
      policy
        .signers
        .iter()
        .map(|signer| signer.fingerprint())
        .collect::<Vec<_>>()
        .join(", ")
    ),
    Err(e) => error!(
      "Signed deploys are on, and every deploy is refused until this is fixed | {e:#}"
    ),
  }
}

// ==========
//  REQUESTS
// ==========

/// Refuse the requests Core could use to change what runs here without a
/// signature. Every request is listed, so a new one has to be decided on.
pub fn check_request(
  request: &PeripheryRequest,
) -> anyhow::Result<()> {
  if enabled() { allowed(request) } else { Ok(()) }
}

fn allowed(request: &PeripheryRequest) -> anyhow::Result<()> {
  use PeripheryRequest::*;
  let refused = match request {
    // Only read.
    PollStatus(_)
    | GetHealth(_)
    | GetVersion(_)
    | GetSystemProcesses(_)
    | ListGitProviders(_)
    | ListImageRegistries(_)
    | ListContainers(_)
    | GetContainerLog(_)
    | GetContainerLogSearch(_)
    | InspectBuildImages(_) => return Ok(()),
    // Read the policy and the signed commit in place of Core's config.
    GetSignedCommit(_) | DeployStack(_) | PullStack(_) => {
      return Ok(());
    }
    // Work on what is already installed, under the quadlet directory.
    GetStackLog(req) => return check_installed_name(&req.stack),
    GetStackLogSearch(req) => {
      return check_installed_name(&req.stack);
    }
    StackUnits(req) => return check_installed_name(&req.stack),
    // Spares every image an installed unit names, running or not.
    PruneImages(_) => return Ok(()),
    // Which Core it talks to is still up to its own config.
    RotatePrivateKey(_) | RotateCorePublicKey(_) => return Ok(()),
    // These run git, and commands, in directories Core names.
    GetLatestCommit(_) | CloneRepo(_) | PullRepo(_)
    | PullOrCloneRepo(_) | RenameRepo(_) | DeleteRepo(_) => {
      "manages no Repos"
    }
    DestroyStack(_) => "destroys no Stacks for Core",
    // Takes the volumes of stopped containers with it.
    PruneSystem(_) => "runs no system prune for Core",
  };
  Err(anyhow!(
    "This host only takes signed deploys, so it {refused}. Do it on the host, see docs/signed-deploys.md"
  ))
}

/// A Stack name that can only lead to a directory right under the quadlet
/// directory.
fn check_installed_name(stack: &str) -> anyhow::Result<()> {
  if matches!(path_name(stack).as_str(), "" | "." | "..") {
    return Err(anyhow!("'{stack}' is not a Stack name"));
  }
  Ok(())
}

// =========
//  DEPLOYS
// =========

/// The newest signed tag for a Stack, checked, and its commit checked out.
struct Approved {
  repo: git::Repo,
  dir: PrivateDir,
  run_directory: PathBuf,
  files: StackDir,
  commit: String,
  tag: String,
  accepted: Accepted,
}

/// What a signed deploy holds until it ends.
pub struct Guard {
  /// Checked against the signature, to install and not read again.
  pub files: StackDir,
  _dir: PrivateDir,
  _lock: Box<dyn Send + Sync>,
}

/// Get the commit signed for this Stack in a fresh checkout. `None` when
/// there is nothing to deploy: the logs say why.
pub async fn checkout_stack(
  stack: &Stack,
  repo: Option<&Repo>,
  git_token: Option<String>,
  core_read: CoreRead<'_>,
  logs: &mut Vec<Log>,
) -> Option<PulledStack> {
  let signed = Signed::configured()?;
  match signed
    .checkout_stack(stack, repo, git_token, core_read, logs)
    .await
  {
    Ok(pulled) => pulled,
    Err(e) => {
      logs.push(Log::error(
        "Check Signature",
        format_serror(&e.into()),
      ));
      None
    }
  }
}

/// What Core read, to resolve the secrets a request brings.
#[derive(Clone, Copy)]
pub enum CoreRead<'a> {
  /// The files of this commit. `None` if Core didn't ask which is signed.
  Commit(Option<&'a str>),
  /// The request brings none.
  Nothing,
}

impl Signed {
  async fn checkout_stack(
    &self,
    stack: &Stack,
    repo: Option<&Repo>,
    git_token: Option<String>,
    core_read: CoreRead<'_>,
    logs: &mut Vec<Log>,
  ) -> anyhow::Result<Option<PulledStack>> {
    // Held until the deploy ends: one that started on an older tag must
    // not write its files after one that started on a newer tag.
    let lock =
      ::git::lock_path(&self.directory.join(&stack.name)).await;
    let token = git_token_for(stack, repo, git_token)?;
    let policy = self.policy()?;
    let stack = policy.stack(stack, repo)?;
    let Some(Approved {
      repo,
      dir,
      run_directory,
      files,
      commit,
      tag,
      accepted,
    }) = self.newest(&policy, stack, token).await?
    else {
      // Not an error: nothing is wrong, and an Action or Procedure that
      // deploys other Stacks too carries on.
      logs.push(Log::simple(
        "Waiting for a signature",
        format!(
          "Nothing is signed for this Stack yet, so nothing was deployed. Sign it with:\nquomodo-sign {}",
          sign_target(&policy, stack)
        ),
      ));
      return Ok(None);
    };
    // The secrets would be those of other files.
    if let CoreRead::Commit(read) = core_read
      && read != Some(commit.as_str())
    {
      return Err(anyhow!(
        "{tag} signs commit {commit}, and Core read {}. Deploy again",
        read.unwrap_or("the latest files")
      ));
    }
    self.record(&stack.name, &accepted)?;
    let hash = repo.local(&["rev-parse", "--short", &commit]).await?;
    let message =
      repo.local(&["log", "-1", "--format=%B", &commit]).await?;
    logs.push(Log::simple(
      "Check Signature",
      format!("{tag} is signed for commit {commit}"),
    ));
    Ok(Some(PulledStack {
      run_directory,
      repo_root: repo.root,
      commit_hash: Some(hash.trim().to_string()),
      commit_message: Some(message.trim().to_string()),
      signed: Some(Guard {
        files,
        _dir: dir,
        _lock: Box::new(lock),
      }),
    }))
  }

  /// Fetch and check the newest tag for the Stack, and the files of its
  /// commit. `None` if there is no tag at all. Only the newest counts:
  /// falling back to an older one would hide that something is wrong with
  /// it.
  async fn newest(
    &self,
    policy: &Policy,
    stack: &StackPolicy,
    token: Option<String>,
  ) -> anyhow::Result<Option<Approved>> {
    let token = token.as_deref();
    let url = stack.repo.as_str();

    let dir = PrivateDir::create(&self.directory.join("work"))?;
    let repo = git::Repo::init(dir.path().to_path_buf()).await?;
    let prefix = tag::prefix(policy, stack);
    let refs = repo
      .remote(
        url,
        token,
        &[
          "ls-remote",
          "--refs",
          url,
          &format!("refs/tags/{prefix}*"),
        ],
      )
      .await?;
    let Some(time) = tag::newest(&refs, &prefix) else {
      return Ok(None);
    };

    let name = format!("{prefix}{time}");
    let (commit, accepted, run_directory, files) = async {
      let refspec = format!("+refs/tags/{name}:refs/tags/{name}");
      let fetch = |depth: Option<&'static str>| {
        let args = ["fetch", "-q"]
          .into_iter()
          .chain(depth)
          .chain([
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            url,
            &refspec,
          ])
          .collect::<Vec<_>>();
        let repo = &repo;
        async move { repo.remote(url, token, &args).await }
      };
      // A server of plain files can't do a shallow fetch.
      if fetch(Some("--depth=1")).await.is_err() {
        fetch(None).await?;
      }
      let object = repo
        .local(&["rev-parse", &format!("refs/tags/{name}")])
        .await?
        .trim()
        .to_string();
      if repo.local(&["cat-file", "-t", &object]).await?.trim()
        != "tag"
      {
        return Err(anyhow!("it is not signed"));
      }
      let raw = repo.local(&["cat-file", "tag", &object]).await?;
      let tag::Approval { commit, files } =
        tag::check(&raw, &name, policy, stack, Utc::now())?;
      let accepted = Accepted { time, object };
      self.check_newer(&stack.name, &accepted)?;
      repo
        .local(&[
          "checkout",
          "-q",
          "--detach",
          "--force",
          "--no-recurse-submodules",
          &commit,
        ])
        .await?;
      let run_directory =
        resolve_run_directory(&repo.root, &stack.run_directory)?;
      let files =
        read_shown(&repo.root, &run_directory, files).await?;
      anyhow::Ok((commit, accepted, run_directory, files))
    }
    .await
    .with_context(|| format!("Refused the tag {name}"))?;

    Ok(Some(Approved {
      repo,
      dir,
      run_directory,
      files,
      commit,
      tag: name,
      accepted,
    }))
  }

  /// Nothing Core can ask for removes the record.
  fn record_path(&self, stack: &str) -> PathBuf {
    self.directory.join(format!("{stack}.json"))
  }

  /// Refuse a tag older than one this host has deployed.
  fn check_newer(
    &self,
    stack: &str,
    tag: &Accepted,
  ) -> anyhow::Result<()> {
    let Some(last) = read_accepted(&self.record_path(stack))? else {
      return Ok(());
    };
    if tag.time < last.time {
      return Err(anyhow!(
        "it is older than {}, which this host has already deployed. Sign the commit again to go back to it",
        last.time
      ));
    }
    if tag.time == last.time && tag.object != last.object {
      return Err(anyhow!(
        "this host deployed a different tag with the same name"
      ));
    }
    Ok(())
  }

  /// Only for a deploy, which holds the Stack's lock: one that started on
  /// an older tag can't end after a newer one is recorded.
  fn record(
    &self,
    stack: &str,
    tag: &Accepted,
  ) -> anyhow::Result<()> {
    let path = self.record_path(stack);
    if read_accepted(&path)?.as_ref() == Some(tag) {
      return Ok(());
    }
    let tmp = path.with_extension("json.tmp");
    let write = || {
      let file = std::fs::File::create(&tmp)?;
      serde_json::to_writer(&file, tag)?;
      // Or losing power could leave an empty file, which stops deploys.
      file.sync_all()?;
      std::fs::rename(&tmp, &path)?;
      // Or it could bring the older record back.
      std::fs::File::open(&self.directory)?.sync_all()
    };
    write().with_context(|| format!("Failed to write {path:?}"))
  }
}

/// Read the files to install, and refuse them unless `quomodo-sign` read
/// the same ones: its reader and this one are not the same code, and a
/// commit could be made to tell them apart.
async fn read_shown(
  repo_root: &Path,
  run_directory: &Path,
  shown: String,
) -> anyhow::Result<StackDir> {
  let repo_root = repo_root.to_path_buf();
  let run_directory = run_directory.to_path_buf();
  tokio::task::spawn_blocking(move || {
    let files = read_signed_dir(&repo_root, &run_directory)?;
    if let Some(e) = files.errors.first() {
      return Err(anyhow!("{}: {}", e.path, e.contents));
    }
    if digest(&run_directory, &files)? != shown {
      return Err(anyhow!(
        "this host reads other files from its commit than the signer was shown. Sign again with the quomodo-sign of this agent's release. If that is refused too, don't trust the commit"
      ));
    }
    Ok(files)
  })
  .await
  .context("Stack directory reader panicked")?
}

/// Over each file's contents, executable bit and path, sorted by path. As
/// digest in scripts/quomodo-sign.
fn digest(
  run_directory: &Path,
  files: &StackDir,
) -> anyhow::Result<String> {
  let texts = files
    .files
    .iter()
    .map(|file| (&file.path, sha256_hex(&file.contents)));
  let blobs = files
    .blobs
    .iter()
    .map(|blob| (&blob.path, blob.sha256.clone()));
  let mut all = texts.chain(blobs).collect::<Vec<_>>();
  all.sort();
  let mut whole = String::new();
  for (path, contents) in all {
    let mode =
      run_directory.join(path).metadata()?.permissions().mode();
    let executable = if mode & 0o100 != 0 { 'x' } else { '-' };
    whole.push_str(&format!("{contents} {executable} {path}\0"));
  }
  Ok(sha256_hex(&whole))
}

/// The newest tag accepted for a Stack.
#[derive(PartialEq, Serialize, Deserialize)]
struct Accepted {
  time: String,
  object: String,
}

fn read_accepted(path: &Path) -> anyhow::Result<Option<Accepted>> {
  let contents = match std::fs::read_to_string(path) {
    Ok(contents) => contents,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
      return Ok(None);
    }
    Err(e) => {
      return Err(e)
        .with_context(|| format!("Failed to read {path:?}"));
    }
  };
  serde_json::from_str(&contents).map(Some).with_context(|| {
    format!(
      "{path:?} is damaged. It holds the newest tag accepted, so check the tag is the one you expect, then delete the file"
    )
  })
}

/// What `quomodo-sign` takes to sign the first deploy of a Stack, quoted
/// for a shell. Only the directory can need it.
fn sign_target(policy: &Policy, stack: &StackPolicy) -> String {
  let target =
    format!("{}/{}={}", policy.host, stack.name, stack.run_directory);
  let plain = target
    .bytes()
    .all(|b| b.is_ascii_alphanumeric() || b"/=._-".contains(&b));
  if plain {
    target
  } else {
    format!("'{}'", target.replace('\'', r"'\''"))
  }
}

/// The token Core sent, else the agent's own for the account Core names.
/// It only ever goes to the policy's url, which Core's must match.
fn git_token_for(
  stack: &Stack,
  repo: Option<&Repo>,
  git_token: Option<String>,
) -> anyhow::Result<Option<String>> {
  let args: RepoExecutionArgs =
    repo.map(Into::into).unwrap_or_else(|| stack.into());
  crate::helpers::git_token(git_token, &args)
}

impl Resolve<crate::api::Args> for GetSignedCommit {
  #[instrument(
    "GetSignedCommit",
    skip_all,
    fields(id = args.id.to_string(), core = args.core, stack = self.stack.name)
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<SignedCommit> {
    let GetSignedCommit {
      stack,
      repo,
      git_token,
    } = self;
    let repo = repo.as_ref();
    let signed =
      Signed::configured().context("Signed deploys are off")?;
    let policy = signed.policy()?;
    let token = git_token_for(&stack, repo, git_token)?;
    let stack = policy.stack(&stack, repo)?;
    let approved = signed.newest(&policy, stack, token).await?;
    let (commit, tag) = approved
      .map(|approved| (approved.commit, approved.tag))
      .unzip();
    Ok(SignedCommit {
      commit,
      tag,
      sign: sign_target(&policy, stack),
    })
  }
}
