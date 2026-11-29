use komodo_client::entities::{
  docker::container::ContainerListItem,
  server::PeripheryInformation,
  stack::SystemdServiceStatus,
  stats::{SystemInformation, SystemStats},
};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};

/// This is the data Core uses to update all Server-related status caches.
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[response(PollStatusResponse)]
#[error(anyhow::Error)]
pub struct PollStatus {
  /// Include system stats
  pub include_stats: bool,
  /// Include the container list
  pub include_containers: bool,
  /// One-shot services whose state cannot be inferred from containers.
  #[serde(default)]
  pub services: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollStatusResponse {
  pub periphery_info: PeripheryInformation,
  /// Basic system information
  pub system_info: SystemInformation,
  /// Current System Stats (Cpu, Mem, Disk)
  pub system_stats: Option<SystemStats>,
  /// Containers on the host, from `podman ps -a`
  pub containers: Option<Vec<ContainerListItem>>,
  #[serde(default)]
  pub services: Option<Vec<SystemdServiceStatus>>,
}
