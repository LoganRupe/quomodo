use std::{
  collections::HashSet,
  sync::{Arc, OnceLock},
};

use async_timing_util::wait_until_timelength;
use database::mungos::{find::find_collect, mongodb::bson::doc};
use futures_util::future::join_all;
use helpers::insert_stacks_status_unknown;
use komodo_client::entities::{
  komodo_timestamp, optional_string,
  repo::Repo,
  server::{Server, ServerState},
  stack::Stack,
  stats::SystemStats,
};
use mogh_cache::CloneCache;
use mogh_error::Serror;
use periphery_client::api::{
  self, git::GetLatestCommit, poll::PollStatusResponse,
};
use tokio::sync::Mutex;

use crate::{
  config::monitoring_interval,
  helpers::periphery_client,
  monitor::{alert::check_alerts, record::record_server_stats},
  resource::update_server_host_info,
  state::{
    CachedRepoStatus, db_client, periphery_connections,
    repo_status_cache,
  },
};

use self::helpers::{
  insert_repos_status_unknown, insert_server_status,
};

mod alert;
mod helpers;
mod record;
mod resources;

const ADDITIONAL_MS: u128 = 500;

pub fn spawn_monitoring_loops() {
  spawn_server_monitoring_loop();
}

fn spawn_server_monitoring_loop() {
  tokio::spawn(async move {
    refresh_all_server_cache().await;
    let interval = monitoring_interval();
    loop {
      let ts = (wait_until_timelength(interval, ADDITIONAL_MS).await
        - ADDITIONAL_MS) as i64;
      refresh_all_server_cache().await;
      tokio::join!(check_alerts(ts), record_server_stats(ts));
    }
  });
}

async fn refresh_all_server_cache() {
  let servers =
    match find_collect(&db_client().servers, None, None).await {
      Ok(servers) => servers,
      Err(e) => {
        error!(
          "Failed to get server list (refresh server cache) | {e:#}"
        );
        return;
      }
    };
  let futures = servers.into_iter().map(|server| async move {
    refresh_server_cache(&server, false).await;
  });
  join_all(futures).await;
}

/// Makes sure cache for server doesn't update too frequently / simultaneously.
/// If forced, will still block against simultaneous update.
fn refresh_server_cache_controller()
-> &'static CloneCache<String, Arc<Mutex<i64>>> {
  static CACHE: OnceLock<CloneCache<String, Arc<Mutex<i64>>>> =
    OnceLock::new();
  CACHE.get_or_init(Default::default)
}

/// The background loop will call this with force: false,
/// which exits early if the lock is busy or it was completed too recently.
/// If force is true, it will wait on simultaneous calls, and will
/// ignore the restriction on being completed too recently.
///
/// Returns impl Future for explicit Send bound, as this function
/// calls `periphery_client` which in some paths calls back this function `refresh_server_cache`.
/// While infinite recursion is prevented, the compiler needs some help to know the Send bound.
///
/// Clippy is not aware of this requirement, so the `manual_async_fn` lint is allowed here.
#[allow(clippy::manual_async_fn)]
pub fn refresh_server_cache(
  server: &Server,
  force: bool,
) -> impl Future<Output = ()> + Send + '_ {
  async move {
    // Concurrency controller to ensure it isn't done too often
    // when it happens in other contexts.
    let controller = refresh_server_cache_controller()
      .get_or_insert_default(&server.id)
      .await;
    let mut lock = match controller.try_lock() {
      Ok(lock) => lock,
      Err(_) if force => controller.lock().await,
      Err(_) => return,
    };

    let now = komodo_timestamp();

    // early return if called again sooner than 1s.
    if !force && *lock > now - 1_000 {
      return;
    }

    *lock = now;

    let mut resources =
      RefreshCacheResources::load_server(server).await;

    // Handle server disabled
    if !server.config.enabled {
      resources.insert_status_unknown(server).await;
      insert_server_status(
        server,
        ServerState::Disabled,
        None,
        None,
        None,
        None,
        Vec::new(),
        None,
      )
      .await;
      periphery_connections().remove(&server.id).await;
      return;
    }

    let periphery = match periphery_client(server).await {
      Ok(periphery) => periphery,
      Err(e) => {
        resources.insert_status_unknown(server).await;
        insert_server_status(
          server,
          ServerState::NotOk,
          None,
          None,
          None,
          None,
          Vec::new(),
          Serror::from(&e),
        )
        .await;
        return;
      }
    };

    let PollStatusResponse {
      periphery_info,
      system_info,
      system_stats,
      mut containers,
      services,
    } = match periphery
      .request(api::poll::PollStatus {
        include_stats: server.config.stats_monitoring,
        include_containers: true,
        services: resources
          .stacks
          .iter()
          .flat_map(crate::stack::units_of_stack)
          .filter(|unit| {
            unit.runs_and_exits && unit.kind.is_runnable()
          })
          .map(|unit| unit.service)
          .collect::<HashSet<_>>()
          .into_iter()
          .collect(),
      })
      .await
    {
      Ok(info) => info,
      Err(e) => {
        resources.insert_status_unknown(server).await;
        insert_server_status(
          server,
          ServerState::NotOk,
          None,
          None,
          None,
          None,
          Vec::new(),
          Serror::from(&e),
        )
        .await;
        return;
      }
    };

    if let Some(containers) = &mut containers {
      containers.iter_mut().for_each(|container| {
        container.server_id = Some(server.id.clone());
        container.server_name = Some(server.name.clone());
      });
    }

    resources.retain_assigned_stacks(server).await;

    // `None` means `podman ps` failed on the agent (it times out while
    // an image prune holds the storage lock), not that nothing is
    // running. Reading it as an empty list paged every stack down and
    // back up.
    let stack_usage = match &containers {
      Some(containers) => {
        resources::update_server_stack_cache(
          resources.stacks,
          containers,
          services.as_deref(),
        )
        .await
      }
      None => {
        resources::keep_server_stack_cache(resources.stacks).await;
        Vec::new()
      }
    };

    let host_name =
      system_info.host_name.as_deref().unwrap_or_default();
    let rootless_user = if periphery_info.rootless {
      periphery_info.user.as_str()
    } else {
      ""
    };
    if (host_name != server.info.host_name
      || rootless_user != server.info.rootless_user
      || periphery_info.signed_deploys != server.info.signed_deploys)
      && let Err(e) = update_server_host_info(
        &server.id,
        host_name,
        rootless_user,
        periphery_info.signed_deploys,
      )
      .await
    {
      warn!(
        "Failed to record host info for Server {} | {e:#}",
        server.name
      );
    }

    insert_server_status(
      server,
      ServerState::Ok,
      Some(periphery_info),
      Some(system_info),
      system_stats.map(|stats| filter_volumes(server, stats)),
      containers,
      stack_usage,
      None,
    )
    .await;

    let status_cache = repo_status_cache();
    for repo in resources.repos {
      let (latest_hash, latest_message) = periphery
        .request(GetLatestCommit {
          name: repo.name.clone(),
          path: optional_string(&repo.config.path),
        })
        .await
        .ok()
        .flatten()
        .map(|c| (c.hash, c.message))
        .unzip();
      status_cache
        .insert(
          repo.id,
          CachedRepoStatus {
            latest_hash,
            latest_message,
          }
          .into(),
        )
        .await;
    }
  }
}

struct RefreshCacheResources {
  stacks: Vec<Stack>,
  repos: Vec<Repo>,
}

impl RefreshCacheResources {
  pub async fn load_server(server: &Server) -> Self {
    let (stacks, repos) = tokio::join!(
      find_collect(
        &db_client().stacks,
        doc! { "config.server_id": &server.id },
        None,
      ),
      find_collect(
        &db_client().repos,
        doc! { "config.server_id": &server.id },
        None,
      ),
    );

    let stacks = stacks.inspect_err(|e|  error!("Failed to get stacks list from db (update server status cache) | server: {} | {e:#}", server.name)).unwrap_or_default();
    let repos = repos.inspect_err(|e|  error!("Failed to get repos list from db (update server status cache) | server: {} | {e:#}", server.name)).unwrap_or_default();

    Self { stacks, repos }
  }

  /// Drop stacks moved to another server since `load_server`. This
  /// poll's view of them is stale, and writing it would overwrite
  /// what their new server reported.
  async fn retain_assigned_stacks(&mut self, server: &Server) {
    if self.stacks.is_empty() {
      return;
    }
    match db_client()
      .stacks
      .distinct("_id", doc! { "config.server_id": &server.id })
      .await
    {
      Ok(ids) => {
        let ids = ids
          .iter()
          .filter_map(|id| id.as_object_id().map(|id| id.to_hex()))
          .collect::<HashSet<_>>();
        self.stacks.retain(|stack| ids.contains(&stack.id));
      }
      Err(e) => error!(
        "Failed to recheck stacks on server {} (update server status cache) | {e:#}",
        server.name
      ),
    }
  }

  pub async fn insert_status_unknown(mut self, server: &Server) {
    self.retain_assigned_stacks(server).await;
    insert_stacks_status_unknown(self.stacks).await;
    insert_repos_status_unknown(self.repos).await;
  }
}

fn filter_volumes(
  server: &Server,
  mut stats: SystemStats,
) -> SystemStats {
  stats.disks.retain(|disk| {
    // Always filter out volume mounts
    !disk.mount.starts_with("/var/lib/containers/storage")
    // Filter out any that were declared to ignore in server config
      && !server
        .config
        .ignore_mounts
        .iter()
        .any(|mount| disk.mount.starts_with(mount))
  });
  stats
}
