//! Stacks on a Server that only takes signed deploys. The agent decides what
//! it deploys. This asks it, so Core resolves the secrets of the right
//! commit, and shows what waits for a signature instead of failing.

use anyhow::Context;
use komodo_client::entities::{
  repo::Repo, server::Server, stack::Stack, update::Log,
};
use periphery_client::api::{
  poll::PollStatus,
  quadlet::{GetSignedCommit, SignedCommit},
};

use crate::{
  helpers::{periphery_client, stack_git_token},
  resource,
  state::periphery_connections,
};

use super::{
  remote::{RemoteStackContents, get_repo_stack_contents_at},
  stack_server,
};

/// What the agent would deploy for a Stack.
pub struct SignedStack {
  /// What `quomodo-sign` takes to sign the latest files of this Stack.
  pub sign: String,
  /// The full hash of the signed commit. `None` while nothing is signed.
  pub commit: Option<String>,
  /// The files as of that commit, read from Core's own clone.
  pub contents: Option<RemoteStackContents>,
}

/// `None` if the Server's agent can't be reached to say. It is asked once per
/// connection, since another setting takes a restart of the agent.
pub async fn signed_deploys(stack: &Stack) -> Option<bool> {
  let server = resource::get::<Server>(&stack.config.server_id)
    .await
    .ok()?;
  let periphery = periphery_client(&server).await.ok()?;
  let connection = periphery_connections().get(&server.id).await?;
  connection
    .signed_deploys
    .get_or_try_init(|| async {
      periphery
        .request(PollStatus {
          include_stats: false,
          include_containers: false,
          services: Vec::new(),
        })
        .await
        .map(|status| status.periphery_info.signed_deploys)
    })
    .await
    .ok()
    .copied()
}

/// What the Server's agent last said, if it can't be reached now.
pub async fn takes_only_signed(stack: &Stack) -> bool {
  match signed_deploys(stack).await {
    Some(signed_deploys) => signed_deploys,
    None => resource::get::<Server>(&stack.config.server_id)
      .await
      .is_ok_and(|server| server.info.signed_deploys),
  }
}

/// Ask the agent. An error if it refuses the newest signature.
pub async fn get_signed_commit(
  stack: &Stack,
) -> anyhow::Result<SignedCommit> {
  let server = stack_server(stack).await?;
  let mut request_stack = stack.clone();
  let mut repo = if stack.config.linked_repo.is_empty() {
    None
  } else {
    Some(resource::get::<Repo>(&stack.config.linked_repo).await?)
  };
  let git_token =
    stack_git_token(&mut request_stack, repo.as_mut()).await?;
  periphery_client(&server)
    .await?
    .request(GetSignedCommit {
      stack: request_stack,
      repo,
      git_token,
    })
    .await
}

/// Ask the agent, and read the files it would deploy. `latest` need not be
/// on the repo's default branch, so the command to sign names its commit.
pub async fn get_signed_stack(
  stack: &Stack,
  latest: &RemoteStackContents,
) -> anyhow::Result<SignedStack> {
  let latest_commit = latest
    .commit
    .as_ref()
    .context("The latest files have no commit")?;
  let SignedCommit { commit, sign, .. } =
    get_signed_commit(stack).await?;
  let contents = match &commit {
    Some(commit) => Some(
      get_repo_stack_contents_at(stack, &latest.clone, commit)
        .await?,
    ),
    None => None,
  };
  Ok(SignedStack {
    sign: format!("{sign} --commit {latest_commit}"),
    commit,
    contents,
  })
}

/// What a Stack waits for, as `StackInfo` stores it.
#[derive(Debug, Default, PartialEq)]
pub struct Waiting {
  pub awaiting_signature: Option<String>,
  pub signed_hash: Option<String>,
}

/// `deployed` is `StackInfo::deployed_files_hash`.
pub fn check_waiting(
  latest: &RemoteStackContents,
  signed: &SignedStack,
  deployed: Option<&String>,
) -> Waiting {
  let latest = files_hash(latest);
  let sign = || Some(signed.sign.clone());
  let Some(contents) = &signed.contents else {
    return Waiting {
      awaiting_signature: latest.and_then(|_| sign()),
      signed_hash: None,
    };
  };
  let signed_files = files_hash(contents);
  if signed_files.as_ref() != deployed {
    // Whatever the latest files are, a deploy does something.
    return Waiting {
      awaiting_signature: None,
      signed_hash: contents.hash.clone(),
    };
  }
  Waiting {
    awaiting_signature: latest
      .filter(|latest| signed_files.as_ref() != Some(latest))
      .and_then(|_| sign()),
    signed_hash: None,
  }
}

/// Counts executable bits, as a signature does.
pub fn files_hash(contents: &RemoteStackContents) -> Option<String> {
  contents.contents_hash(true, &Default::default())
}

pub fn waiting_log(what: &str, sign: &str) -> Log {
  Log::simple(
    "Waiting for a signature",
    format!(
      "{what} Sign the latest files with:\nquomodo-sign {sign}"
    ),
  )
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::FileContents;

  use super::*;

  #[test]
  fn waits_for_a_signature_or_for_a_deploy() {
    let files = |contents: &str| RemoteStackContents {
      hash: Some(format!("commit-{contents}")),
      files: vec![FileContents {
        path: String::from("web.container"),
        contents: contents.trim_end_matches("+x").to_string(),
      }],
      executable: contents
        .ends_with("+x")
        .then(|| String::from("web.container"))
        .into_iter()
        .collect(),
      ..Default::default()
    };
    let check = |latest: &str, signed: Option<&str>, deployed| {
      let signed = SignedStack {
        sign: String::from("web-01/app"),
        commit: signed.map(str::to_string),
        contents: signed.map(files),
      };
      let deployed: Option<&str> = deployed;
      let Waiting {
        awaiting_signature,
        signed_hash,
      } = check_waiting(
        &files(latest),
        &signed,
        deployed.and_then(|d| files_hash(&files(d))).as_ref(),
      );
      (awaiting_signature.is_some(), signed_hash)
    };
    let signature = (true, None);
    let deploy = |hash: &str| (false, Some(format!("commit-{hash}")));
    let nothing = (false, None);

    // Nothing signed, whatever runs.
    assert_eq!(check("new", None, None), signature);
    assert_eq!(check("new", None, Some("old")), signature);
    assert_eq!(check("new", None, Some("new")), signature);
    // Signed, and not deployed yet.
    assert_eq!(check("new", Some("new"), Some("old")), deploy("new"));
    assert_eq!(check("new", Some("mid"), Some("old")), deploy("mid"));
    assert_eq!(check("new", Some("old"), None), deploy("old"));
    // Going back, while the latest files are what runs.
    assert_eq!(check("new", Some("old"), Some("new")), deploy("old"));
    // The signed one runs, and more was merged since, or not.
    assert_eq!(check("new", Some("old"), Some("old")), signature);
    assert_eq!(check("new", Some("new"), Some("new")), nothing);
    // Only the executable bit differs.
    assert_eq!(check("v1+x", Some("v1"), Some("v1")), signature);
    assert_eq!(
      check("v1+x", Some("v1+x"), Some("v1")),
      deploy("v1+x")
    );
    assert_eq!(check("v1+x", Some("v1+x"), Some("v1+x")), nothing);
  }
}
