use std::path::Path;
use std::time::Duration;

use sysinfo::{Disks, System};

pub struct SystemSnapshot {
    pub cpu_percent: f32,
    pub cpu_count: usize,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub uptime_secs: u64,
    pub load_avg_1: f64,
    pub load_avg_5: f64,
    pub load_avg_15: f64,
}

impl SystemSnapshot {
    pub fn cpu_percent_label(&self) -> String {
        format!("{:.0}%", self.cpu_percent)
    }

    pub fn mem_percent(&self) -> f32 {
        if self.mem_total_bytes == 0 {
            0.0
        } else {
            self.mem_used_bytes as f32 / self.mem_total_bytes as f32 * 100.0
        }
    }

    pub fn disk_percent(&self) -> f32 {
        if self.disk_total_bytes == 0 {
            0.0
        } else {
            self.disk_used_bytes as f32 / self.disk_total_bytes as f32 * 100.0
        }
    }

    pub fn cpu_percent_round(&self) -> i32 {
        self.cpu_percent.round() as i32
    }

    pub fn mem_percent_round(&self) -> i32 {
        self.mem_percent().round() as i32
    }

    pub fn disk_percent_round(&self) -> i32 {
        self.disk_percent().round() as i32
    }

    pub fn load_avg_label(&self) -> String {
        format!(
            "load {:.2}, {:.2}, {:.2}",
            self.load_avg_1, self.load_avg_5, self.load_avg_15
        )
    }

    pub fn mem_label(&self) -> String {
        format!(
            "{} / {}",
            format_bytes(self.mem_used_bytes),
            format_bytes(self.mem_total_bytes)
        )
    }

    pub fn disk_label(&self) -> String {
        format!(
            "{} / {}",
            format_bytes(self.disk_used_bytes),
            format_bytes(self.disk_total_bytes)
        )
    }

    pub fn uptime_label(&self) -> String {
        format_uptime(self.uptime_secs)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// Takes two quick CPU samples ~250ms apart to compute a real usage
/// percentage, rather than relying on load-average alone.
pub async fn snapshot() -> SystemSnapshot {
    let mut sys = System::new_all();
    sys.refresh_cpu_usage();
    tokio::time::sleep(Duration::from_millis(300)).await;
    sys.refresh_cpu_usage();
    sys.refresh_memory();

    let cpu_percent = sys.global_cpu_usage();
    let cpu_count = sys.cpus().len().max(1);

    let disks = Disks::new_with_refreshed_list();
    let (disk_used_bytes, disk_total_bytes) = disks
        .list()
        .iter()
        .find(|d| d.mount_point() == Path::new("/"))
        .or_else(|| disks.list().first())
        .map(|d| (d.total_space().saturating_sub(d.available_space()), d.total_space()))
        .unwrap_or((0, 0));

    let load = System::load_average();

    SystemSnapshot {
        cpu_percent,
        cpu_count,
        mem_used_bytes: sys.used_memory(),
        mem_total_bytes: sys.total_memory(),
        disk_used_bytes,
        disk_total_bytes,
        uptime_secs: System::uptime(),
        load_avg_1: load.one,
        load_avg_5: load.five,
        load_avg_15: load.fifteen,
    }
}
