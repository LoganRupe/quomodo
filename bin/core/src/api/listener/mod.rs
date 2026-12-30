use std::sync::Arc;

use anyhow::Context;

use axum::{Router, http::HeaderMap};
use komodo_client::entities::{resource::Resource, stack::Stack};
use mogh_cache::CloneCache;
use tokio::sync::Mutex;

use crate::{
  resource::KomodoResource,
  stack::signed::{get_signed_commit, takes_only_signed},
};

mod coalesce;
mod integrations;
mod resources;
mod router;

use integrations::*;

pub fn router() -> Router {
  Router::new()
    .nest("/github", router::router::<github::Github>())
    .nest("/gitlab", router::router::<gitlab::Gitlab>())
}

type ListenerLockCache = CloneCache<String, Arc<Mutex<()>>>;

/// Implemented for all resources which can recieve webhook.
trait CustomSecret: KomodoResource {
  fn custom_secret(
    resource: &Resource<Self::Config, Self::Info>,
  ) -> &str;
}

/// Implemented on the integration struct, eg [integrations::github::Github]
trait VerifySecret {
  fn verify_secret(
    headers: &HeaderMap,
    body: &str,
    custom_secret: &str,
  ) -> anyhow::Result<()>;
}

/// Implemented on the integration struct, eg [integrations::github::Github]
trait ExtractBranch {
  fn extract_branch(body: &str) -> anyhow::Result<Option<String>>;
  /// Whether the webhook body's branch matches `expected`.
  /// A mismatch is routine and only logged at debug; errors
  /// only when the branch cannot be extracted from the body.
  fn branch_matches(
    body: &str,
    expected: &str,
  ) -> anyhow::Result<bool> {
    let branch = Self::extract_branch(body)?
      .context("Webhook payload has no ref for branch filtering")?;
    if branch == expected {
      Ok(true)
    } else {
      debug!(
        "Ignoring webhook | push to branch '{branch}' does not match expected branch '{expected}'"
      );
      Ok(false)
    }
  }
}

/// The Stack named by a tag like those `quomodo-sign` pushes,
/// `refs/tags/quomodo/<host>/<stack>/<time>`.
fn stack_in_tag(ref_name: &str) -> Option<&str> {
  let mut parts =
    ref_name.strip_prefix("refs/tags/quomodo/")?.split('/');
  let (_host, stack, time) =
    (parts.next()?, parts.next()?, parts.next()?);
  let is_time =
    chrono::NaiveDateTime::parse_from_str(time, "%Y%m%dT%H%M%SZ")
      .is_ok();
  (is_time && parts.next().is_none()).then_some(stack)
}

/// Whether a push signed a Stack for a Server that only takes signed
/// deploys, and that Server accepts what is signed. It lets a merged commit
/// deploy, so it runs the Procedures and Actions a push to their branch
/// would. Without such a Server a tag is only a tag.
async fn is_signature<B: ExtractBranch>(body: &str) -> bool {
  let Ok(Some(ref_name)) = B::extract_branch(body) else {
    return false;
  };
  let Some(name) = stack_in_tag(&ref_name) else {
    return false;
  };
  let Ok(stack) = crate::resource::get::<Stack>(name).await else {
    return false;
  };
  if !takes_only_signed(&stack).await {
    return false;
  }
  match get_signed_commit(&stack).await {
    Ok(signed) => signed.commit.is_some(),
    Err(e) => {
      warn!("Ignoring webhook | push of {ref_name:?} | {e:#}");
      false
    }
  }
}

/// For Procedures and Actions, incoming webhook
/// can be triggered by any branch by using `__ANY__`
/// as the branch in the webhook URL.
const ANY_BRANCH: &str = "__ANY__";
