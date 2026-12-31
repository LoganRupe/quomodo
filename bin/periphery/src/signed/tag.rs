//! The signed git tag that approves one deploy:
//! `quomodo/<host>/<stack>/<UTC time>`, on the commit to deploy. The name
//! is inside the signed tag object too, so a signature can't be moved to
//! another host, Stack or time.

use anyhow::{Context, anyhow};
use chrono::{DateTime, NaiveDateTime, TimeDelta, Timelike, Utc};

use super::{
  policy::{Policy, StackPolicy, normal_directory},
  signature,
};

const TIME_FORMAT: &str = "%Y%m%dT%H%M%SZ";
const RUN_DIRECTORY: &str = "Quomodo-Run-Directory";
const FILES: &str = "Quomodo-Files";

/// How far ahead of this host's clock a tag may be dated. A tag from a
/// clock set years ahead would otherwise block every later one.
const MAX_AHEAD: TimeDelta = TimeDelta::hours(1);

/// The tag names for one Stack on one host, all but the time.
pub fn prefix(policy: &Policy, stack: &StackPolicy) -> String {
  format!("quomodo/{}/{}/", policy.host, stack.name)
}

/// The newest time under `prefix` in the output of `git ls-remote`.
/// Names that don't end in a time are not deploys.
pub fn newest(refs: &str, prefix: &str) -> Option<String> {
  refs
    .lines()
    .filter_map(|line| line.split_once('\t'))
    .filter_map(|(_, name)| name.strip_prefix("refs/tags/"))
    .filter_map(|name| name.strip_prefix(prefix))
    .filter(|time| parse_time(time).is_some())
    .max()
    .map(str::to_string)
}

/// Fixed width, so times also compare as text. No leap second either:
/// `quomodo-sign` doesn't take one.
fn parse_time(time: &str) -> Option<DateTime<Utc>> {
  let parsed = NaiveDateTime::parse_from_str(time, TIME_FORMAT)
    .ok()?
    .with_nanosecond(0)?
    .and_utc();
  (parsed.format(TIME_FORMAT).to_string() == time).then_some(parsed)
}

/// What a signed tag approves.
pub struct Approval {
  pub commit: String,
  /// `digest` of the files the signer was shown.
  pub files: String,
}

/// Check a tag object as `git cat-file tag` prints it, found under
/// `name`.
pub fn check(
  raw: &str,
  name: &str,
  policy: &Policy,
  stack: &StackPolicy,
  now: DateTime<Utc>,
) -> anyhow::Result<Approval> {
  // Like git: the signature starts at the last such line.
  let start = raw
    .rfind(&format!("\n{}\n", signature::BEGIN))
    .context("it has no SSH signature")?
    + 1;
  let (payload, armored) = raw.split_at(start);
  signature::verify(
    armored,
    payload.as_bytes(),
    &policy.signers,
    policy.require_pin,
  )?;

  // From here on, everything read is what the signer signed.
  let (headers, message) = payload
    .split_once("\n\n")
    .context("the signed tag has no message")?;
  let mut headers = headers.lines();
  let mut header = |key: &str| {
    headers
      .next()
      .and_then(|line| line.strip_prefix(key)?.strip_prefix(' '))
      .with_context(|| format!("the signed tag has no '{key}' line"))
  };
  let commit = header("object")?;
  if header("type")? != "commit" {
    return Err(anyhow!("the signed tag is not on a commit"));
  }
  if !matches!(commit.len(), 40 | 64)
    || !commit.bytes().all(|b| b.is_ascii_hexdigit())
  {
    return Err(anyhow!("the signed tag's commit is not a hash"));
  }
  let signed_name = header("tag")?;
  if signed_name != name {
    return Err(anyhow!("it was signed as '{signed_name}'"));
  }

  let expected = prefix(policy, stack);
  let time = signed_name
    .strip_prefix(&expected)
    .with_context(|| format!("it is not for {expected}"))?;
  let time =
    parse_time(time).context("its name has no valid time")?;
  if time > now + MAX_AHEAD {
    return Err(anyhow!(
      "it is dated {time}, and this host's clock says {}. Check both clocks, then sign again",
      now.format("%Y-%m-%d %H:%M:%S UTC")
    ));
  }

  let one_line = |key: &str| {
    let mut lines = message
      .lines()
      .filter_map(|line| line.strip_prefix(key)?.strip_prefix(": "));
    match (lines.next(), lines.next()) {
      (Some(value), None) => Ok(value),
      _ => Err(anyhow!(
        "it must have one '{key}' line. Sign with the quomodo-sign of this agent's release"
      )),
    }
  };
  let directory = one_line(RUN_DIRECTORY)?;
  if normal_directory(directory)? != stack.run_directory {
    return Err(anyhow!(
      "it was signed for run directory '{directory}', this host's policy says '{}'",
      stack.run_directory
    ));
  }
  Ok(Approval {
    commit: commit.to_string(),
    files: one_line(FILES)?.to_string(),
  })
}
