//! Stacks on a Server that only takes signed deploys. The agent decides what
//! it deploys. This asks it, so Core resolves the secrets of the right
//! commit, and shows what waits for a signature instead of failing.

use komodo_client::entities::{
  repo::Repo, stack::Stack, update::Log,
};
use periphery_client::api::quadlet::{GetSignedCommit, SignedCommit};

use crate::{
  helpers::{periphery_client, stack_git_token},
  resource,
  state::server_status_cache,
};

use super::{
  remote::{RemoteStackContents, get_repo_stack_contents_at},
  stack_server,
};

/// What the agent would deploy for a Stack.
pub struct SignedStack {
  /// What `quomodo-sign` takes to sign this Stack.
  pub sign: String,
  /// The files as of the signed commit, read from Core's own clone.
  /// `None` while nothing is signed.
  pub contents: Option<RemoteStackContents>,
}

pub async fn takes_only_signed(stack: &Stack) -> bool {
  server_status_cache()
    .get(&stack.config.server_id)
    .await
    .and_then(|status| {
      status
        .periphery_info
        .as_ref()
        .map(|info| info.signed_deploys)
    })
    .unwrap_or_default()
}

/// Ask the agent. An error if it refuses the newest signature.
pub async fn get_signed_commit(
  stack: &Stack,
) -> anyhow::Result<SignedCommit> {
  let server = stack_server(stack).await?;
  let mut stack = stack.clone();
  let mut repo = if stack.config.linked_repo.is_empty() {
    None
  } else {
    Some(resource::get::<Repo>(&stack.config.linked_repo).await?)
  };
  let git_token = stack_git_token(&mut stack, repo.as_mut()).await?;
  periphery_client(&server)
    .await?
    .request(GetSignedCommit {
      stack,
      repo,
      git_token,
    })
    .await
}

pub async fn get_signed_stack(
  stack: &Stack,
  latest: &RemoteStackContents,
) -> anyhow::Result<SignedStack> {
  let SignedCommit { commit, sign } =
    get_signed_commit(stack).await?;
  let contents = match commit {
    Some(commit) => Some(
      get_repo_stack_contents_at(stack, &latest.clone, &commit)
        .await?,
    ),
    None => None,
  };
  Ok(SignedStack { sign, contents })
}

/// Whether the latest files wait for a signature, and the agent's answer if
/// it took asking.
pub async fn check_awaiting_signature(
  stack: &Stack,
  latest: &RemoteStackContents,
) -> anyhow::Result<(Option<String>, Option<SignedStack>)> {
  let Some(latest_hash) = files_hash(latest) else {
    return Ok((None, None));
  };
  if !takes_only_signed(stack).await
    || (latest.hash.is_some()
      && latest.hash == stack.info.deployed_hash)
  {
    return Ok((None, None));
  }
  // Most commits to a repo leave most of its Stacks alone.
  let deployed_hash = match &stack.info.deployed_hash {
    Some(commit) => {
      get_repo_stack_contents_at(stack, &latest.clone, commit)
        .await
        .ok()
        .as_ref()
        .and_then(files_hash)
    }
    None => None,
  };
  if deployed_hash.as_ref() == Some(&latest_hash) {
    return Ok((None, None));
  }
  let signed = get_signed_stack(stack, latest).await?;
  let signed_hash = signed.contents.as_ref().map(files_hash);
  let awaiting =
    is_awaiting(&latest_hash, deployed_hash, signed_hash);
  Ok((awaiting.then(|| signed.sign.clone()), Some(signed)))
}

/// Not while a signed commit has yet to be deployed: a deploy does
/// something then.
fn is_awaiting(
  latest: &str,
  deployed: Option<String>,
  signed: Option<Option<String>>,
) -> bool {
  match signed {
    None => true,
    Some(signed) => {
      signed.as_deref() != Some(latest) && signed == deployed
    }
  }
}

pub fn files_hash(contents: &RemoteStackContents) -> Option<String> {
  contents.contents_hash(&Default::default())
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
  use super::is_awaiting;

  #[test]
  fn awaits_a_signature_only_when_a_deploy_would_do_nothing() {
    let hash = |s: &str| Some(s.to_string());
    // Nothing signed, deployed before signing was turned on or never.
    assert!(is_awaiting("new", hash("old"), None));
    assert!(is_awaiting("new", None, None));
    // Signed, and not deployed yet.
    assert!(!is_awaiting("new", hash("old"), Some(hash("new"))));
    assert!(!is_awaiting("new", hash("old"), Some(hash("mid"))));
    assert!(!is_awaiting("new", None, Some(hash("old"))));
    // The signed one runs, and more was merged since.
    assert!(is_awaiting("new", hash("old"), Some(hash("old"))));
  }
}
