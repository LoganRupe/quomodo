use std::{collections::HashMap, str::FromStr};

use anyhow::{Context, anyhow};
use database::mungos::{
  by_id::update_one_by_id,
  mongodb::bson::{doc, oid::ObjectId},
};
use formatting::{Color, colored, format_serror};
use komodo_client::{
  api::{execute::RunSync, write::RefreshResourceSyncPending},
  entities::{
    self, ResourceTargetVariant,
    action::Action,
    alerter::Alerter,
    komodo_timestamp,
    permission::PermissionLevel,
    procedure::Procedure,
    repo::Repo,
    server::Server,
    stack::{PartialStackConfig, Stack},
    sync::ResourceSync,
    toml::ResourceToml,
    update::{Log, Update},
    user::sync_user,
  },
};
use mogh_resolver::Resolve;

use crate::{
  api::write::{WriteArgs, refresh_stack_cache},
  helpers::{
    all_resources::AllResourcesById, query::get_id_to_tags,
    update::update_update,
  },
  permission::get_check_permissions,
  stack::signed::takes_only_signed,
  state::{action_states, db_client},
  sync::{
    ResourceSyncTrait,
    deploy::{
      SyncDeployParams, build_deploy_cache, deploy_from_cache,
    },
    execute::{ExecuteResourceSync, get_updates_for_execution},
    remote::RemoteResources,
  },
};

use super::ExecuteArgs;

impl Resolve<ExecuteArgs> for RunSync {
  #[instrument(
    "RunSync",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      sync = self.sync,
      resource_type = format!("{:?}", self.resource_type),
      resources = format!("{:?}", self.resources),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let RunSync {
      sync,
      resource_type: match_resource_type,
      resources: match_resources,
    } = self;
    let sync = get_check_permissions::<entities::sync::ResourceSync>(
      &sync,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;

    let repo = if !sync.config.files_on_host
      && !sync.config.linked_repo.is_empty()
    {
      crate::resource::get::<Repo>(&sync.config.linked_repo)
        .await?
        .into()
    } else {
      None
    };

    // get the action state for the sync (or insert default).
    let action_state =
      action_states().sync.get_or_insert_default(&sync.id).await;

    // This will set action state back to default when dropped.
    // Will also check to ensure sync not already busy before updating.
    let action_guard =
      action_state.update(|state| state.syncing = true)?;

    let mut update = update.clone();

    // Send update here for FE to recheck action state
    update_update(update.clone()).await?;

    let RemoteResources {
      resources,
      logs,
      hash,
      message,
      file_errors,
      ..
    } =
      crate::sync::remote::get_remote_resources(&sync, repo.as_ref())
        .await
        .context("failed to get remote resources")?;

    update.logs.extend(logs);
    update_update(update.clone()).await?;

    if !file_errors.is_empty() {
      return Err(
        anyhow!("Found file errors. Cannot execute sync.").into(),
      );
    }

    let resources = resources?;

    let id_to_tags = get_id_to_tags(None).await?;
    let all_resources = AllResourcesById::load().await?;
    // Convert all match_resources to names
    let match_resources = match_resources.map(|resources| {
      resources
        .into_iter()
        .filter_map(|name_or_id| {
          let Some(resource_type) = match_resource_type else {
            return Some(name_or_id);
          };
          macro_rules! resolve_id_to_name {
            ($(($Variant:ident, $field:ident)),* $(,)?) => {
              match ObjectId::from_str(&name_or_id) {
                Ok(_) => match resource_type {
                  $(
                    ResourceTargetVariant::$Variant => all_resources
                      .$field
                      .get(&name_or_id)
                      .map(|r| r.name.clone()),
                  )*
                  ResourceTargetVariant::System => None,
                },
                Err(_) => Some(name_or_id),
              }
            };
          }
          // New resource types need to be added here manually.
          resolve_id_to_name!(
            (Server, servers),
            (Stack, stacks),
            (Repo, repos),
            (Procedure, procedures),
            (Action, actions),
            (Alerter, alerters),
            (ResourceSync, syncs),
          )
        })
        .collect::<Vec<_>>()
    });

    let mut stacks_by_name = all_resources
      .stacks
      .values()
      .filter(|stack| {
        Stack::include_resource(
          &stack.name,
          &stack.config,
          match_resource_type,
          match_resources.as_deref(),
          &stack.tags,
          &id_to_tags,
          &sync.config.match_tags,
        )
      })
      .map(|stack| (stack.name.clone(), stack.clone()))
      .collect::<HashMap<_, _>>();

    // Filter the toml Stacks the same way as the existing ones.
    // Otherwise a restricted run (eg. executing a single pending
    // change) finds every other toml Stack with `deploy = true`
    // missing from the map above, and deploys it as
    // "deploy on creation".
    let toml_stacks = resources
      .stacks
      .iter()
      .filter(|stack| {
        Stack::include_resource_partial(
          &stack.name,
          &stack.config,
          match_resource_type,
          match_resources.as_deref(),
          &stack.tags,
          &id_to_tags,
          &sync.config.match_tags,
        )
      })
      .cloned()
      .collect::<Vec<_>>();

    let signatures =
      check_signatures(&toml_stacks, &mut stacks_by_name).await;
    let mut deploy_cache = build_deploy_cache(SyncDeployParams {
      stacks: &toml_stacks,
      stack_map: &stacks_by_name,
    })
    .await?;

    let delete = sync.config.managed || sync.config.delete;

    macro_rules! get_deltas {
      ($(($var:ident, $Type:ident, $field:ident)),* $(,)?) => {
        $(
          let $var = if sync.config.include_resources {
            get_updates_for_execution::<$Type>(
              resources.$field,
              delete,
              match_resource_type,
              match_resources.as_deref(),
              &id_to_tags,
              &sync.config.match_tags,
            )
            .await?
          } else {
            Default::default()
          };
        )*
      };
    }
    // New resource types need to be added here manually.
    get_deltas!(
      (server_deltas, Server, servers),
      (stack_deltas, Stack, stacks),
      (repo_deltas, Repo, repos),
      (procedure_deltas, Procedure, procedures),
      (action_deltas, Action, actions),
      (alerter_deltas, Alerter, alerters),
      (resource_sync_deltas, ResourceSync, resource_syncs),
    );

    let (
      user_groups_to_create,
      user_groups_to_update,
      user_groups_to_delete,
    ) = if match_resource_type.is_none()
      && match_resources.is_none()
      && sync.config.include_user_groups
    {
      crate::sync::user_groups::get_updates_for_execution(
        resources.user_groups,
        delete,
      )
      .await?
    } else {
      Default::default()
    };

    // What a host's signed deploys policy goes by.
    let config_changes = !(server_deltas.no_changes()
      && repo_deltas.no_changes()
      && stack_deltas.no_changes());
    if !config_changes {
      update.logs.extend(signatures.unwrap_or_default());
    }

    // New resource types need to be added here manually.
    if deploy_cache.is_empty()
      && resource_sync_deltas.no_changes()
      && server_deltas.no_changes()
      && stack_deltas.no_changes()
      && repo_deltas.no_changes()
      && procedure_deltas.no_changes()
      && action_deltas.no_changes()
      && alerter_deltas.no_changes()
      && user_groups_to_create.is_empty()
      && user_groups_to_update.is_empty()
      && user_groups_to_delete.is_empty()
    {
      update.push_simple_log(
        "No Changes",
        format!(
          "{}. exiting.",
          colored("nothing to do", Color::Green)
        ),
      );
      update.finalize();

      // Drop action guard before updating
      // clients to requery action state
      drop(action_guard);
      update_update(update.clone()).await?;
      return Ok(update);
    }

    // =====================================================
    // The ordering these are executed does matter, since
    // latter resources may depend on prior synced resources
    // already being updated with the declared state.
    // =====================================================

    // No deps
    maybe_extend(
      &mut update.logs,
      crate::sync::user_groups::run_updates(
        user_groups_to_create,
        user_groups_to_update,
        user_groups_to_delete,
      )
      .await,
    );

    maybe_extend(
      &mut update.logs,
      Server::execute_sync_updates(server_deltas).await,
    );
    maybe_extend(
      &mut update.logs,
      Action::execute_sync_updates(action_deltas).await,
    );
    maybe_extend(
      &mut update.logs,
      Alerter::execute_sync_updates(alerter_deltas).await,
    );

    // Depends on server
    // Depends on server
    // Depends on server / builder
    maybe_extend(
      &mut update.logs,
      Repo::execute_sync_updates(repo_deltas).await,
    );

    // Depends on builder / repo
    // Depends on server / repo
    maybe_extend(
      &mut update.logs,
      Stack::execute_sync_updates(stack_deltas).await,
    );
    // Depends on repo
    maybe_extend(
      &mut update.logs,
      ResourceSync::execute_sync_updates(resource_sync_deltas).await,
    );
    // Depends on server / build
    // Depends on everything
    maybe_extend(
      &mut update.logs,
      Procedure::execute_sync_updates(procedure_deltas).await,
    );

    // The hosts judge a signature by the config as it is now.
    if config_changes
      && let Some(logs) =
        check_signatures(&toml_stacks, &mut stacks_by_name).await
    {
      update.logs.extend(logs);
      deploy_cache = build_deploy_cache(SyncDeployParams {
        stacks: &toml_stacks,
        stack_map: &stacks_by_name,
      })
      .await?;
    }

    // Execute the deploy cache
    deploy_from_cache(deploy_cache, &mut update.logs).await;

    let db = db_client();

    if let Err(e) = update_one_by_id(
      &db.resource_syncs,
      &sync.id,
      doc! {
        "$set": {
          "info.last_sync_ts": komodo_timestamp(),
          "info.last_sync_hash": hash,
          "info.last_sync_message": message,
        }
      },
      None,
    )
    .await
    {
      warn!(
        "failed to update resource sync {} info after sync | {e:#}",
        sync.name
      )
    }

    if let Err(e) = (RefreshResourceSyncPending { sync: sync.id })
      .resolve(&WriteArgs {
        user: sync_user().to_owned(),
      })
      .await
    {
      warn!(
        "failed to refresh sync {} after run | {:#}",
        sync.name, e.error
      );
      update.push_error_log(
        "refresh sync",
        format_serror(
          &e.error
            .context("failed to refresh sync pending after run")
            .into(),
        ),
      );
    }

    update.finalize();

    // Drop action guard before updating
    // clients to requery action state
    drop(action_guard);
    update_update(update.clone()).await?;

    Ok(update)
  }
}

fn maybe_extend(logs: &mut Vec<Log>, log: Option<Log>) {
  if let Some(log) = log {
    logs.push(log);
  }
}

/// Refresh each Stack to deploy whose host only takes signed deploys, or did.
/// Signing is the last step before a deploy, so don't go by what the last
/// refresh saw. Returns an error log for each signature a host refuses, and
/// `None` if there is no such Stack.
async fn check_signatures(
  toml_stacks: &[ResourceToml<PartialStackConfig>],
  stacks_by_name: &mut HashMap<String, Stack>,
) -> Option<Vec<Log>> {
  let mut logs = None;
  for toml in toml_stacks.iter().filter(|stack| stack.deploy) {
    let known = stacks_by_name.get_mut(&toml.name);
    match check_signature(&toml.name, known).await {
      Ok(false) => {}
      Ok(true) => {
        logs.get_or_insert_with(Vec::new);
      }
      Err(e) => logs.get_or_insert_with(Vec::new).push(Log::error(
        &format!("Check the signature of Stack {}", toml.name),
        format_serror(&e.into()),
      )),
    }
  }
  logs
}

/// Whether the Stack was refreshed. `known` gets what that stored.
async fn check_signature(
  name: &str,
  known: Option<&mut Stack>,
) -> anyhow::Result<bool> {
  let Some(stack) = db_client()
    .stacks
    .find_one(doc! { "name": name })
    .await
    .context("Failed to query db for the Stack")?
  else {
    // The sync has yet to create it.
    return Ok(false);
  };
  let waits = |stack: &Stack| {
    stack.info.awaiting_signature.is_some()
      || stack.info.signed_hash.is_some()
  };
  if !waits(&stack)
    && !known.as_deref().is_some_and(waits)
    && !takes_only_signed(&stack).await
  {
    return Ok(false);
  }
  let refreshed = refresh_stack_cache(&stack, None).await;
  // Not its config: what the sync changes there decides a deploy too.
  if let Some(known) = known {
    known.info = crate::resource::get::<Stack>(&stack.id).await?.info;
  }
  refreshed?.signed.transpose()?;
  Ok(true)
}
