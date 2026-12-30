//! The host's own list of who may sign and which Stacks they may deploy.
//! Core can neither read nor change it.

use std::{
  io::Read as _, os::unix::fs::MetadataExt as _, path::Path,
};

use anyhow::{Context, anyhow};
use komodo_client::entities::{
  RepoExecutionArgs, repo::Repo, stack::Stack,
};
use serde::Deserialize;

use super::signature::Signer;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
  host: String,
  signers: Vec<String>,
  #[serde(default)]
  require_pin: bool,
  #[serde(default, rename = "stack")]
  stacks: Vec<StackPolicy>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StackPolicy {
  /// The Stack's name on Core.
  pub name: String,
  /// The repo's http(s) url, without credentials.
  pub repo: String,
  /// Relative to the repo root. `/` for the root itself.
  pub run_directory: String,
  /// Install the files without filling in secrets, as the Stack's own
  /// setting on Core says.
  #[serde(default)]
  pub skip_secret_interp: bool,
}

#[derive(Debug)]
pub struct Policy {
  /// The name signatures for this host carry.
  pub host: String,
  pub signers: Vec<Signer>,
  pub require_pin: bool,
  pub stacks: Vec<StackPolicy>,
}

impl Policy {
  /// The file, and every directory above it up to `top`, must belong to
  /// `owner` and be writable by nobody else. That is root and `/`,
  /// except in tests.
  pub fn load(
    path: &Path,
    owner: u32,
    top: &Path,
  ) -> anyhow::Result<Policy> {
    read_owned(path, owner, top)
      .and_then(|contents| Policy::parse(&contents))
      .with_context(|| {
        format!("Signed deploys policy {}", path.display())
      })
  }

  fn parse(contents: &str) -> anyhow::Result<Policy> {
    let PolicyFile {
      host,
      signers,
      require_pin,
      mut stacks,
    } = toml::from_str(contents).context("not a valid policy")?;
    check_name("host", &host)?;
    let signers = signers
      .iter()
      .enumerate()
      .map(|(i, line)| {
        Signer::parse(line)
          .with_context(|| format!("signers, entry {}", i + 1))
      })
      .collect::<anyhow::Result<Vec<_>>>()?;
    if signers.is_empty() {
      return Err(anyhow!("'signers' is empty"));
    }
    if require_pin && !signers.iter().any(Signer::is_security_key) {
      return Err(anyhow!(
        "'require_pin' is on but no signer is a security key"
      ));
    }
    for i in 0..stacks.len() {
      let name = stacks[i].name.clone();
      check_name("stack name", &name)?;
      if stacks[..i].iter().any(|stack| stack.name == name) {
        return Err(anyhow!("stack '{name}' is listed twice"));
      }
      check_url(&stacks[i].repo)
        .with_context(|| format!("stack '{name}'"))?;
      stacks[i].run_directory =
        normal_directory(&stacks[i].run_directory)
          .with_context(|| format!("stack '{name}'"))?;
    }
    Ok(Policy {
      host,
      signers,
      require_pin,
      stacks,
    })
  }

  /// The policy for a deploy Core asked for, or why it is refused. Core's
  /// repo and run directory are compared, never used.
  pub fn stack(
    &self,
    stack: &Stack,
    repo: Option<&Repo>,
  ) -> anyhow::Result<&StackPolicy> {
    let policy = self
      .stacks
      .iter()
      .find(|policy| policy.name == stack.name)
      .with_context(|| {
        format!(
          "Stack '{}' is not in this host's signed deploys policy",
          stack.name
        )
      })?;

    let config = &stack.config;
    let mut commands = vec![
      ("pre deploy", &config.pre_deploy),
      ("post deploy", &config.post_deploy),
    ];
    if let Some(repo) = repo {
      commands.push(("on clone", &repo.config.on_clone));
      commands.push(("on pull", &repo.config.on_pull));
      if !repo.config.env_vars()?.is_empty() {
        return Err(anyhow!(
          "Repo '{}' has an environment file, which nobody signed",
          repo.name
        ));
      }
    }
    for (name, command) in commands {
      if !command.is_none() {
        return Err(anyhow!(
          "Core sent a {name} command, which nobody signed. Put it in a unit file, such as ExecStartPre="
        ));
      }
    }

    let args: RepoExecutionArgs =
      repo.map(Into::into).unwrap_or_else(|| stack.into());
    let url = args.remote_url(None)?;
    if normal_url(&url) != normal_url(&policy.repo) {
      return Err(anyhow!(
        "Core's repo is {url}, this host's policy says {}",
        policy.repo
      ));
    }
    if normal_directory(&config.run_directory).ok().as_deref()
      != Some(&policy.run_directory)
    {
      return Err(anyhow!(
        "Core's run directory is '{}', this host's policy says '{}'",
        config.run_directory,
        policy.run_directory
      ));
    }
    if config.skip_secret_interp != policy.skip_secret_interp {
      return Err(anyhow!(
        "skip_secret_interp is {} on Core, {} in this host's policy",
        config.skip_secret_interp,
        policy.skip_secret_interp
      ));
    }
    Ok(policy)
  }
}

/// Checked on the resolved path: a directory someone else can write is a
/// directory they can swap the file in.
fn read_owned(
  path: &Path,
  owner: u32,
  top: &Path,
) -> anyhow::Result<String> {
  let resolved = path.canonicalize().context("cannot be read")?;
  for path in resolved.ancestors().filter(|p| p.starts_with(top)) {
    check_owned(path, &std::fs::metadata(path)?, owner)?;
  }
  let mut file = std::fs::File::open(&resolved)?;
  check_owned(&resolved, &file.metadata()?, owner)?;
  let mut contents = String::new();
  file.read_to_string(&mut contents)?;
  Ok(contents)
}

fn check_owned(
  path: &Path,
  meta: &std::fs::Metadata,
  owner: u32,
) -> anyhow::Result<()> {
  if meta.uid() != owner {
    return Err(anyhow!(
      "{} must be owned by uid {owner}, not {}",
      path.display(),
      meta.uid()
    ));
  }
  if meta.mode() & 0o022 != 0 {
    return Err(anyhow!(
      "{} must not be writable by its group or others (chmod go-w)",
      path.display()
    ));
  }
  Ok(())
}

/// A name that is one part of a git ref and one directory.
pub fn check_name(what: &str, name: &str) -> anyhow::Result<()> {
  let ok = !name.is_empty()
    && !name.starts_with(['.', '-'])
    && !name.ends_with('.')
    && !name.ends_with(".lock")
    && !name.contains("..")
    && name.bytes().all(|b| {
      b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
    });
  if ok {
    Ok(())
  } else {
    Err(anyhow!(
      "{what} '{name}' may only hold letters, digits, '_', '-' and '.'"
    ))
  }
}

fn check_url(url: &str) -> anyhow::Result<()> {
  let rest = url
    .strip_prefix("https://")
    .or_else(|| url.strip_prefix("http://"))
    .with_context(|| {
      format!("repo '{url}' must start with https:// or http://")
    })?;
  if rest
    .split('/')
    .next()
    .is_some_and(|host| host.contains('@'))
  {
    return Err(anyhow!(
      "'repo' must not hold credentials. Core sends the token, or set it under [[git_provider]] in the agent's config"
    ));
  }
  Ok(())
}

/// For comparing: the host in lower case, no `.git` or trailing slash.
fn normal_url(url: &str) -> String {
  let url = url.trim_end_matches('/');
  let url = url.strip_suffix(".git").unwrap_or(url);
  let host_end = url
    .find("://")
    .map(|i| i + 3)
    .and_then(|start| url[start..].find('/').map(|len| start + len))
    .unwrap_or(url.len());
  format!(
    "{}{}",
    url[..host_end].to_ascii_lowercase(),
    &url[host_end..]
  )
}

/// A run directory in one spelling: no leading, trailing or doubled `/`,
/// no `.`, and `/` for the repo root.
pub fn normal_directory(path: &str) -> anyhow::Result<String> {
  let parts = path
    .split('/')
    .filter(|part| !part.is_empty() && *part != ".")
    .collect::<Vec<_>>();
  if parts.contains(&"..") {
    return Err(anyhow!(
      "run directory '{path}' must stay inside the repo"
    ));
  }
  if parts.is_empty() {
    return Ok(String::from("/"));
  }
  Ok(parts.join("/"))
}
