use std::sync::Arc;

use anyhow::Context;

use axum::{Router, http::HeaderMap};
use komodo_client::entities::resource::Resource;
use mogh_cache::CloneCache;
use tokio::sync::Mutex;

use crate::resource::KomodoResource;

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

/// The Stack a push of `ref_name` signed, if it is one of the tags
/// `quomodo-sign` pushes. Signing lets the merged commit deploy, so it
/// triggers what a push to the branch would.
fn signed_stack(ref_name: &str) -> Option<&str> {
  ref_name
    .strip_prefix("refs/tags/quomodo/")?
    .split('/')
    // <host>/<stack>/<time>
    .nth(1)
}

/// For Procedures and Actions, incoming webhook
/// can be triggered by any branch by using `__ANY__`
/// as the branch in the webhook URL.
const ANY_BRANCH: &str = "__ANY__";
