//! Git commands for a repo nobody else has touched.

use std::{
  path::{Path, PathBuf},
  process::Stdio,
  time::Duration,
};

use anyhow::{Context, anyhow};
use komodo_client::entities::url_credentials;
use tokio::process::Command;

/// A stalled server gives up sooner, through `http.lowSpeedTime`.
const TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Overrides every `.gitattributes` in the repo, so a checkout writes the
/// bytes that were signed: no line ending, `$Id$` or encoding changes and
/// no filters.
const RAW_ATTRIBUTES: &str =
  "* -text -eol -ident -filter -working-tree-encoding\n";

/// A new repo in a directory of its own.
pub struct Repo {
  pub root: PathBuf,
}

impl Repo {
  /// `root` is an empty directory only the agent can enter.
  pub async fn init(root: PathBuf) -> anyhow::Result<Repo> {
    let repo = Repo { root };
    // An empty template: no hooks, no config, nothing in .git/info.
    repo.local(&["init", "-q", "--template="]).await?;
    let info = repo.root.join(".git/info");
    tokio::fs::create_dir_all(&info).await?;
    tokio::fs::write(info.join("attributes"), RAW_ATTRIBUTES).await?;
    Ok(repo)
  }

  /// Run without the host's git config, so nothing in it changes what is
  /// read or checked out.
  pub async fn local(&self, args: &[&str]) -> anyhow::Result<String> {
    let mut command = self.command();
    command
      .env("GIT_CONFIG_NOSYSTEM", "1")
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("GIT_ATTR_NOSYSTEM", "1")
      .args(args);
    run(command, args[0], None).await
  }

  /// Run against `url`, with the host's git config: it may hold a proxy or
  /// a CA. Nothing fetched is trusted until its signature is checked.
  pub async fn remote(
    &self,
    url: &str,
    token: Option<&str>,
    args: &[&str],
  ) -> anyhow::Result<String> {
    let mut command = self.command();
    command
      .env("GIT_ALLOW_PROTOCOL", "http:https")
      .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
      .args(["-c", "http.lowSpeedLimit=1"])
      .args(["-c", "http.lowSpeedTime=60"])
      .args(args);
    // Through the environment, so `ps` never shows it.
    if let Some(token) = token
      && let Some((scheme, rest)) = url.split_once("://")
    {
      command
        .env("GIT_CONFIG_COUNT", "1")
        .env(
          "GIT_CONFIG_KEY_0",
          format!(
            "url.{scheme}://{}@{rest}.insteadOf",
            url_credentials(token)
          ),
        )
        .env("GIT_CONFIG_VALUE_0", url);
    }
    run(command, args[0], token).await
  }

  fn command(&self) -> Command {
    let mut command = Command::new("git");
    command
      .current_dir(&self.root)
      .env("GIT_TERMINAL_PROMPT", "0")
      .env("GIT_NO_REPLACE_OBJECTS", "1")
      .env("LC_ALL", "C")
      .args(["-c", "core.hooksPath=/dev/null"]);
    command
  }
}

async fn run(
  mut command: Command,
  name: &str,
  token: Option<&str>,
) -> anyhow::Result<String> {
  let output = tokio::time::timeout(
    TIMEOUT,
    command.stdin(Stdio::null()).kill_on_drop(true).output(),
  )
  .await
  .with_context(|| format!("git {name} timed out"))?
  .context("Failed to run git")?;
  if !output.status.success() {
    let mut stderr =
      String::from_utf8_lossy(&output.stderr).trim().to_string();
    if let Some(token) = token {
      stderr = stderr
        .replace(&url_credentials(token), "<TOKEN>")
        .replace(token, "<TOKEN>");
    }
    return Err(anyhow!("git {name} failed: {stderr}"));
  }
  // A changed byte in a tag only makes its signature fail.
  Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A directory only the agent can enter, removed on drop.
pub struct PrivateDir(PathBuf);

impl PrivateDir {
  pub fn create(parent: &Path) -> anyhow::Result<PrivateDir> {
    use std::os::unix::fs::DirBuilderExt as _;
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    builder
      .recursive(true)
      .create(parent)
      .with_context(|| format!("Failed to create {parent:?}"))?;
    let dir = parent.join(uuid::Uuid::new_v4().to_string());
    // Not recursive: it must not exist yet.
    builder
      .recursive(false)
      .create(&dir)
      .with_context(|| format!("Failed to create {dir:?}"))?;
    Ok(PrivateDir(dir))
  }

  pub fn path(&self) -> &Path {
    &self.0
  }
}

impl Drop for PrivateDir {
  fn drop(&mut self) {
    if let Err(e) = std::fs::remove_dir_all(&self.0) {
      warn!("Failed to remove {} | {e}", self.0.display());
    }
  }
}
