use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, anyhow};
use database::mungos::{
  find::find_collect,
  mongodb::{
    bson::{Document, doc},
    options::FindOptions,
  },
};
use komodo_client::{
  api::read::*,
  entities::{
    permission::PermissionLevel,
    stack::{
      QuadletKind, Stack, StackActionState, StackBuildImage,
      StackListItem, StackQuery, StackService, StackSortBy,
      StackState,
    },
    stats::{ContainerUsage, StackStatsRecord, StackUsage},
  },
};
use mogh_error::AddStatusCodeError;
use mogh_resolver::Resolve;
use periphery_client::api::quadlet;
use reqwest::StatusCode;

use crate::{
  helpers::{
    periphery_client,
    query::{get_all_tags, get_cached_stack_state},
  },
  permission::get_check_permissions,
  resource,
  stack::setup_stack_execution,
  state::{action_states, db_client, stack_status_cache},
};

use super::{
  ReadArgs, list_limit,
  server::{STATS_PER_PAGE, history_timestamps, timestamps_step},
};

impl Resolve<ReadArgs> for GetStack {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Stack> {
    Ok(
      get_check_permissions::<Stack>(
        &self.stack,
        user,
        PermissionLevel::Read.into(),
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListStacks {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Vec<StackListItem>> {
    let all_tags = if self.query.tags.is_empty() {
      vec![]
    } else {
      get_all_tags(None).await?
    };
    let states = self.query.specific.states.clone();
    let limit = list_limit(self.limit);
    let sort_by: resource::ListItemSort<StackListItem> =
      match self.sort_by {
        StackSortBy::Name => resource::ListItemSort::Name,
        StackSortBy::Source => {
          resource::ListItemSort::InMemory(Box::new(|a, b| {
            a.info
              .linked_repo_name
              .cmp(&b.info.linked_repo_name)
              .then_with(|| a.info.repo.cmp(&b.info.repo))
              .then_with(|| a.name.cmp(&b.name))
          }))
        }
        StackSortBy::Host => {
          resource::ListItemSort::InMemory(Box::new(|a, b| {
            a.info
              .server_name
              .cmp(&b.info.server_name)
              .then_with(|| a.name.cmp(&b.name))
          }))
        }
        StackSortBy::State => {
          resource::ListItemSort::InMemory(Box::new(|a, b| {
            a.info
              .state
              .cmp(&b.info.state)
              .then_with(|| a.name.cmp(&b.name))
          }))
        }
        StackSortBy::Cpu => {
          resource::ListItemSort::InMemory(Box::new(|a, b| {
            ContainerUsage::cmp_reading(
              a.info.usage.and_then(|u| u.cpu_cores),
              b.info.usage.and_then(|u| u.cpu_cores),
            )
            .then_with(|| a.name.cmp(&b.name))
          }))
        }
        StackSortBy::Memory => {
          resource::ListItemSort::InMemory(Box::new(|a, b| {
            ContainerUsage::cmp_reading(
              a.info.usage.and_then(|u| u.mem_bytes),
              b.info.usage.and_then(|u| u.mem_bytes),
            )
            .then_with(|| a.name.cmp(&b.name))
          }))
        }
      };
    let stacks = resource::list_items_for_user::<Stack>(
      self.query,
      resource::ListItemsQueryOptions {
        limit,
        page: self.page,
        sort_desc: self.sort_desc,
        sort_by,
      },
      user,
      PermissionLevel::Read.into(),
      &all_tags,
      |stack| states.is_empty() || states.contains(&stack.info.state),
    )
    .await?;
    Ok(stacks)
  }
}

impl Resolve<ReadArgs> for ListFullStacks {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListFullStacksResponse> {
    let all_tags = if self.query.tags.is_empty() {
      vec![]
    } else {
      get_all_tags(None).await?
    };
    let states = self.query.specific.states.clone();
    let limit = list_limit(self.limit);
    Ok(
      resource::list_full_for_user_filtered::<Stack, _>(
        self.query,
        limit,
        self.page,
        user,
        PermissionLevel::Read.into(),
        &all_tags,
        |stack| {
          let states = states.clone();
          async move {
            if states.is_empty()
              || states
                .contains(&get_cached_stack_state(&stack.id).await)
            {
              Some(stack)
            } else {
              None
            }
          }
        },
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListStackServices {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListStackServicesResponse> {
    let stack = get_check_permissions::<Stack>(
      &self.stack,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;

    let services = stack_status_cache()
      .get(&stack.id)
      .await
      .map(|s| s.curr.services.clone())
      .unwrap_or_default();

    Ok(services)
  }
}

impl Resolve<ReadArgs> for ListAllStackServices {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListStackServicesResponse> {
    let all_tags = if self.tags.is_empty() {
      vec![]
    } else {
      get_all_tags(None).await?
    };
    let stacks = resource::list_for_user::<Stack>(
      StackQuery::builder()
        .names(self.stacks.clone())
        .tags(self.tags)
        .build(),
      None,
      None,
      user,
      PermissionLevel::Read.into(),
      &all_tags,
    )
    .await?;

    let mut services = Vec::<StackService>::new();
    let mut skipped = 0;
    let limit = list_limit(self.limit);
    let limit_usize = limit as usize;
    // Eg. page 1 skips until after 100 services, page 2 after 200.
    let skip = limit.saturating_mul(self.page);
    // Match terms case insensitively.
    let terms = self
      .terms
      .iter()
      .map(|term| term.to_lowercase())
      .collect::<Vec<_>>();

    for stack in stacks {
      let cache =
        stack_status_cache().get_or_insert_default(&stack.id).await;
      let more = cache.curr.services
        .iter()
        .filter(|service| {
          // Apply state filter if defined.
          (self.state.is_empty() || self.state.contains(&service.state)) &&
          // Apply terms filter if defined
          (terms.is_empty()
            // Match when all terms contained within a name.
            || {
              let name = service.service.to_lowercase();
              terms.iter().all(|term| name.contains(term))
            })
        });
      for service in more {
        if skipped < skip {
          skipped += 1;
        } else {
          // push and maybe early return
          services.push(service.clone());
          if limit > 0 && services.len() >= limit_usize {
            return Ok(services);
          }
        }
      }
    }

    Ok(services)
  }
}

impl Resolve<ReadArgs> for GetStackLog {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<GetStackLogResponse> {
    let GetStackLog {
      stack,
      services,
      tail,
      timestamps,
    } = self;
    let (stack, server) = setup_stack_execution(
      &stack,
      user,
      PermissionLevel::Read.logs(),
    )
    .await?;

    let log = periphery_client(&server)
      .await?
      .request(quadlet::GetStackLog {
        stack: stack.name,
        services,
        tail,
        timestamps,
      })
      .await
      .context("Failed to get stack log from periphery")?;

    Ok(log)
  }
}

impl Resolve<ReadArgs> for ListStackBuildImages {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListStackBuildImagesResponse> {
    let (stack, server) = setup_stack_execution(
      &self.stack,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let images = stack
      .info
      .deployed_units
      .unwrap_or_default()
      .into_iter()
      .filter(|u| u.kind == QuadletKind::Build)
      .map(|u| StackBuildImage {
        file: u.file,
        image: u.name,
        ..Default::default()
      })
      .collect::<Vec<_>>();
    if images.is_empty() {
      return Ok(images);
    }
    let images = periphery_client(&server)
      .await?
      .request(quadlet::InspectBuildImages { images })
      .await
      .context("Failed to inspect build images on periphery")?;
    Ok(images)
  }
}

impl Resolve<ReadArgs> for SearchStackLog {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<SearchStackLogResponse> {
    let SearchStackLog {
      stack,
      services,
      terms,
      combinator,
      invert,
      timestamps,
    } = self;
    let (stack, server) = setup_stack_execution(
      &stack,
      user,
      PermissionLevel::Read.logs(),
    )
    .await?;

    let log = periphery_client(&server)
      .await?
      .request(quadlet::GetStackLogSearch {
        stack: stack.name,
        services,
        terms,
        combinator,
        invert,
        timestamps,
      })
      .await
      .context("Failed to search stack log from periphery")?;

    Ok(log)
  }
}

impl Resolve<ReadArgs> for GetStackActionState {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<StackActionState> {
    let stack = get_check_permissions::<Stack>(
      &self.stack,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let action_state = action_states()
      .stack
      .get(&stack.id)
      .await
      .unwrap_or_default()
      .get()?;
    Ok(action_state)
  }
}

impl Resolve<ReadArgs> for GetStacksSummary {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<GetStacksSummaryResponse> {
    let stacks = resource::list_full_for_user::<Stack>(
      Default::default(),
      None,
      None,
      user,
      PermissionLevel::Read.into(),
      &[],
    )
    .await
    .context("Failed to get stacks from database")?;

    let mut res = GetStacksSummaryResponse::default();

    let cache = stack_status_cache();

    for stack in stacks {
      res.total += 1;
      match cache.get(&stack.id).await.unwrap_or_default().curr.state
      {
        StackState::Running => res.running += 1,
        StackState::Stopped | StackState::Paused => res.stopped += 1,
        StackState::Down => res.down += 1,
        StackState::Unknown => {
          if !stack.template {
            res.unknown += 1
          }
        }
        _ => res.unhealthy += 1,
      }
    }

    Ok(res)
  }
}

/// The most stacks one [GetHistoricalStackStats] call may name.
const MAX_HISTORY_STACKS: usize = 32;

/// The fields of a stats record that hold stack usage.
#[derive(serde::Deserialize)]
struct StackUsageRow {
  ts: i64,
  #[serde(default)]
  stacks: Vec<StackUsage>,
}

impl Resolve<ReadArgs> for GetHistoricalStackStats {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<GetHistoricalStackStatsResponse> {
    let GetHistoricalStackStats {
      stacks,
      granularity,
      page,
    } = self;
    if stacks.len() > MAX_HISTORY_STACKS {
      return Err(
        anyhow!(
          "At most {MAX_HISTORY_STACKS} stacks per request, got {}",
          stacks.len()
        )
        .status_code(StatusCode::BAD_REQUEST),
      );
    }
    // Checked the way GetStack checks. Reading a Stack is enough: its
    // history doesn't need the Servers it ran on. A stack the user
    // can't read, or that no longer exists, is left out.
    let mut readable = HashSet::new();
    for stack in &stacks {
      if let Ok(stack) = get_check_permissions::<Stack>(
        stack,
        user,
        PermissionLevel::Read.into(),
      )
      .await
      {
        readable.insert(stack.id);
      }
    }
    if readable.is_empty() {
      return Ok(GetHistoricalStackStatsResponse {
        stats: Vec::new(),
        next_page: None,
      });
    }

    // A stack's samples sit in the record of whichever agent it was
    // on at the time, so read across every agent. The ts index
    // bounds this to one page of timestamps, whatever the retention.
    let timestamps = history_timestamps(granularity, page);
    let readable_ids = readable.iter().cloned().collect::<Vec<_>>();
    let rows = find_collect(
      &db_client().stats.clone_with_type::<StackUsageRow>(),
      doc! {
        "ts": { "$in": &timestamps },
        "stacks.id": { "$in": &readable_ids },
      },
      FindOptions::builder()
        .projection(doc! { "_id": 0, "ts": 1, "stacks": 1 })
        .build(),
    )
    .await
    .context("failed to pull stats from db")?;

    // Merge the agents' records into one per timestamp. The recorder
    // keeps a stack under one agent per timestamp; keep the first
    // reading in case that ever changes.
    let mut by_ts = BTreeMap::<i64, Vec<StackUsage>>::new();
    for row in rows {
      let entry = by_ts.entry(row.ts).or_default();
      for usage in row.stacks {
        if readable.contains(&usage.id)
          && !entry.iter().any(|seen| seen.id == usage.id)
        {
          entry.push(usage);
        }
      }
    }
    let stats = by_ts
      .into_iter()
      .rev()
      .filter(|(_, stacks)| !stacks.is_empty())
      .map(|(ts, stacks)| StackStatsRecord { ts, stacks })
      .collect::<Vec<_>>();
    // A stack has gaps (stopped, unreachable), so a short page doesn't
    // mean the end. The next page is the one holding the newest older
    // sample of these stacks, on this granularity's buckets. The
    // { stacks.id, ts } index makes this a short backwards scan per
    // stack, and it says nothing about stacks the caller can't read.
    // Decoded as a Document: the projection leaves out required fields.
    let step = timestamps_step(&timestamps);
    let oldest_in_window =
      timestamps.last().copied().unwrap_or_default();
    let older = db_client()
      .stats
      .clone_with_type::<Document>()
      .find_one(doc! {
        "stacks.id": { "$in": &readable_ids },
        "ts": { "$lt": oldest_in_window, "$mod": [step, 0] },
      })
      .sort(doc! { "ts": -1 })
      .projection(doc! { "_id": 0, "ts": 1 })
      .await
      .context("failed to look for older stack samples")?
      .and_then(|older| older.get_i64("ts").ok());
    let next_page = older.map(|ts| {
      // Pages count back from the newest bucket of page 0.
      let newest =
        timestamps[0] + step * STATS_PER_PAGE * page as i64;
      u32::try_from((newest - ts) / (step * STATS_PER_PAGE))
        .unwrap_or(u32::MAX)
    });
    Ok(GetHistoricalStackStatsResponse { stats, next_page })
  }
}
