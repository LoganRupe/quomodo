use std::cmp::Ordering;

use async_timing_util::wait_until_timelength;
use komodo_client::entities::stats::{
  SingleDiskUsage, SystemInformation, SystemLoadAverage,
  SystemProcess, SystemStats,
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tracing::warn;

use crate::{config::periphery_config, state::stats_client};

mod mem;
pub mod usage;

/// This should be called before starting the server in main.rs.
/// Keeps the cached stats up to date
pub fn spawn_polling_thread() {
  tokio::spawn(async move {
    let polling_rate = periphery_config()
      .stats_polling_rate
      .to_string()
      .parse()
      .expect("invalid stats polling rate");
    let client = stats_client();
    loop {
      let ts = wait_until_timelength(polling_rate, 1).await;
      let mut client = client.write().await;
      client.refresh();
      client.stats = client.get_system_stats();
      client.stats.refresh_ts = ts as i64;
    }
  });
}

pub struct StatsClient {
  /// Cached system stats
  pub stats: SystemStats,
  /// Cached system information
  pub info: SystemInformation,

  // The handles used to get the stats. sysinfo returns an error
  // when a source is unsupported on the platform; the agent then
  // reports that source as empty instead of failing.
  system: Option<sysinfo::System>,
  disks: Option<sysinfo::Disks>,
  networks: Option<sysinfo::Networks>,
}

fn or_warn<T>(
  res: Result<T, sysinfo::Error>,
  what: &str,
) -> Option<T> {
  res
    .inspect_err(|e| warn!("Cannot read {what} for stats: {e}"))
    .ok()
}

const BYTES_PER_GB: f64 = 1073741824.0;
const BYTES_PER_MB: f64 = 1048576.0;
const BYTES_PER_KB: f64 = 1024.0;

impl Default for StatsClient {
  fn default() -> Self {
    let system = or_warn(System::new_all(), "system");
    let disks =
      or_warn(sysinfo::Disks::new_with_refreshed_list(), "disks");
    let networks = or_warn(
      sysinfo::Networks::new_with_refreshed_list(),
      "networks",
    );
    let stats = SystemStats {
      polling_rate: periphery_config().stats_polling_rate,
      ..Default::default()
    };
    StatsClient {
      info: get_system_information(system.as_ref()),
      system,
      disks,
      networks,
      stats,
    }
  }
}

impl StatsClient {
  fn refresh(&mut self) {
    if let Some(system) = &mut self.system {
      system.refresh_cpu_all();
      system.refresh_memory();
      system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::everything().without_tasks(),
      );
    }
    if let Some(disks) = &mut self.disks {
      disks.refresh(true);
    }
    if let Some(networks) = &mut self.networks {
      networks.refresh(true);
    }
  }

  pub fn get_system_stats(&self) -> SystemStats {
    let memory =
      self.system.as_ref().map(mem::read).unwrap_or_default();

    let mut network_ingress_bytes: u64 = 0;
    let mut network_egress_bytes: u64 = 0;

    for network in self.networks.iter().flat_map(|n| n.values()) {
      network_ingress_bytes += network.received();
      network_egress_bytes += network.transmitted();
    }

    let load_avg = or_warn(System::load_average(), "load average")
      .unwrap_or_default();

    SystemStats {
      cpu_perc: self
        .system
        .as_ref()
        .map(System::global_cpu_usage)
        .unwrap_or_default(),
      load_average: SystemLoadAverage {
        one: load_avg.one,
        five: load_avg.five,
        fifteen: load_avg.fifteen,
      },
      mem_free_gb: memory.free as f64 / BYTES_PER_GB,
      mem_used_gb: memory.used as f64 / BYTES_PER_GB,
      mem_total_gb: memory.total as f64 / BYTES_PER_GB,
      mem_buff_cache_gb: memory.buff_cache as f64 / BYTES_PER_GB,
      mem_zfs_arc_gb: memory.zfs_arc as f64 / BYTES_PER_GB,
      swap_total_gb: self
        .system
        .as_ref()
        .map(System::total_swap)
        .unwrap_or_default() as f64
        / BYTES_PER_GB,
      swap_used_gb: self
        .system
        .as_ref()
        .map(System::used_swap)
        .unwrap_or_default() as f64
        / BYTES_PER_GB,
      network_ingress_bytes: network_ingress_bytes as f64,
      network_egress_bytes: network_egress_bytes as f64,
      disks: self.get_disks(),
      polling_rate: self.stats.polling_rate,
      refresh_ts: self.stats.refresh_ts,
      refresh_list_ts: self.stats.refresh_list_ts,
    }
  }

  fn get_disks(&self) -> Vec<SingleDiskUsage> {
    let config = periphery_config();
    self
      .disks
      .iter()
      .flat_map(|disks| disks.iter())
      .filter(|d| {
        if d.file_system() == "overlay" {
          return false;
        }
        let path = d.mount_point();
        for mount in config.exclude_disk_mounts.iter() {
          if path == mount {
            return false;
          }
        }
        if config.include_disk_mounts.is_empty() {
          return true;
        }
        for mount in config.include_disk_mounts.iter() {
          if path == mount {
            return true;
          }
        }
        false
      })
      .map(|disk| {
        let file_system =
          disk.file_system().to_string_lossy().to_string();
        let disk_total = disk.total_space() as f64 / BYTES_PER_GB;
        let disk_free = disk.available_space() as f64 / BYTES_PER_GB;
        SingleDiskUsage {
          mount: disk.mount_point().to_owned(),
          used_gb: disk_total - disk_free,
          total_gb: disk_total,
          file_system,
        }
      })
      .collect()
  }

  pub fn get_processes(&self) -> Vec<SystemProcess> {
    let mut procs: Vec<_> = self
      .system
      .iter()
      .flat_map(|system| system.processes())
      .map(|(pid, p)| {
        let disk_usage = p.disk_usage();
        SystemProcess {
          pid: pid.as_u32(),
          name: p.name().to_string_lossy().to_string(),
          exe: p
            .exe()
            .map(|exe| exe.to_str().unwrap_or_default())
            .unwrap_or_default()
            .to_string(),
          cmd: p
            .cmd()
            .iter()
            .map(|cmd| cmd.to_string_lossy().to_string())
            .collect(),
          start_time: (p.start_time() * 1000) as f64,
          cpu_perc: p.cpu_usage(),
          mem_mb: p.memory() as f64 / BYTES_PER_MB,
          disk_read_kb: disk_usage.read_bytes as f64 / BYTES_PER_KB,
          disk_write_kb: disk_usage.written_bytes as f64
            / BYTES_PER_KB,
        }
      })
      .collect();
    procs.sort_by(|a, b| {
      if a.cpu_perc > b.cpu_perc {
        Ordering::Less
      } else {
        Ordering::Greater
      }
    });
    procs
  }
}

fn get_system_information(
  sys: Option<&sysinfo::System>,
) -> SystemInformation {
  SystemInformation {
    name: System::name().ok(),
    os: System::long_os_version().ok(),
    kernel: System::kernel_version().ok(),
    host_name: System::host_name().ok(),
    core_count: System::physical_core_count().ok().map(|c| c as u32),
    logical_core_count: sys.map(|sys| sys.cpus().len() as u32),
    cpu_brand: sys
      .and_then(|sys| sys.cpus().first())
      .map(|cpu| cpu.brand().to_string())
      .unwrap_or_default(),
    cpu_arch: System::cpu_arch(),
  }
}
