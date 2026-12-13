//! Sampling thread: reads the system and hands immutable snapshots to the UI.

#[cfg(target_os = "macos")]
mod apple;
mod demo;
pub mod gpu;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use sysinfo::{
    Components, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind, Users,
};

pub use gpu::Gpu;

#[derive(Clone, Debug, Default)]
pub struct Iface {
    pub name: String,
    /// Bytes per second.
    pub rx: f64,
    pub tx: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub used: u64,
    /// Bytes per second.
    pub read: f64,
    pub write: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub cmd: String,
    pub user: String,
    /// Percent of one core.
    pub cpu: f32,
    pub mem: u64,
    /// Seconds since the epoch; identifies the process behind a pid.
    pub started: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub host: String,
    pub cpu_name: String,
    pub cpu_total: f32,
    pub cores: Vec<f32>,
    pub freq_mhz: u64,
    pub cpu_temp: Option<f32>,
    pub load: (f64, f64, f64),
    pub uptime: u64,
    pub mem_total: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub ifaces: Vec<Iface>,
    pub disks: Vec<Disk>,
    pub procs: Vec<Proc>,
    pub gpus: Vec<Gpu>,
}

struct Sampler {
    sys: System,
    nets: Option<Networks>,
    disks: Option<Disks>,
    components: Option<Components>,
    users: Option<Users>,
    gpus: Option<gpu::Gpus>,
    host: String,
    last: Instant,
}

impl Sampler {
    fn new(with_gpu: bool) -> Self {
        let sys = System::new().expect("this platform is not supported by sysinfo");
        Self {
            sys,
            nets: Networks::new_with_refreshed_list().ok(),
            disks: Disks::new_with_refreshed_list().ok(),
            components: Components::new_with_refreshed_list().ok(),
            users: Users::new_with_refreshed_list().ok(),
            gpus: with_gpu.then(gpu::Gpus::new),
            host: System::host_name().unwrap_or_default(),
            last: Instant::now(),
        }
    }

    fn sample(&mut self) -> Snapshot {
        let seconds = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();

        self.sys.refresh_cpu_usage();
        self.sys.refresh_cpu_frequency();
        self.sys.refresh_memory();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_user(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .without_tasks(),
        );

        let cpus = self.sys.cpus();
        let mut snap = Snapshot {
            host: self.host.clone(),
            cpu_name: cpus
                .first()
                .map(|c| c.brand().trim().to_string())
                .unwrap_or_default(),
            cpu_total: self.sys.global_cpu_usage(),
            cores: cpus.iter().map(|c| c.usage()).collect(),
            freq_mhz: cpus.iter().map(|c| c.frequency()).sum::<u64>() / cpus.len().max(1) as u64,
            load: System::load_average()
                .map(|l| (l.one, l.five, l.fifteen))
                .unwrap_or_default(),
            uptime: System::uptime().unwrap_or(0),
            mem_total: self.sys.total_memory(),
            mem_used: self.sys.used_memory(),
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
            ..Snapshot::default()
        };

        if let Some(components) = &mut self.components {
            components.refresh(false);
            snap.cpu_temp = cpu_temperature(
                components
                    .iter()
                    .filter_map(|c| Some((c.label(), c.temperature()?))),
            );
        }

        if let Some(nets) = &mut self.nets {
            nets.refresh(true);
            snap.ifaces = nets
                .iter()
                .filter(|(name, _)| !matches!(name.to_str(), Some("lo" | "lo0")))
                .map(|(name, d)| Iface {
                    name: name.to_string_lossy().into_owned(),
                    rx: d.received() as f64 / seconds,
                    tx: d.transmitted() as f64 / seconds,
                    rx_total: d.total_received(),
                    tx_total: d.total_transmitted(),
                })
                .collect();
            // Busiest interface first so the default view shows real traffic.
            snap.ifaces.sort_by(|a, b| {
                (b.rx_total + b.tx_total)
                    .cmp(&(a.rx_total + a.tx_total))
                    .then(a.name.cmp(&b.name))
            });
        }

        if let Some(disks) = &mut self.disks {
            disks.refresh(true);
            let mut seen = HashSet::new();
            for d in disks.iter() {
                let fs = d.file_system().to_string_lossy();
                if matches!(
                    fs.as_ref(),
                    "squashfs" | "tmpfs" | "devtmpfs" | "overlay" | "efivarfs"
                ) || d.total_space() == 0
                    || !seen.insert(d.name().to_os_string())
                {
                    continue;
                }
                let io = d.usage();
                snap.disks.push(Disk {
                    mount: d.mount_point().to_string_lossy().into_owned(),
                    total: d.total_space(),
                    used: d.total_space().saturating_sub(d.available_space()),
                    read: io.read_bytes as f64 / seconds,
                    write: io.written_bytes as f64 / seconds,
                });
            }
            snap.disks.sort_by(|a, b| a.mount.cmp(&b.mount));
        }

        snap.procs = self
            .sys
            .processes()
            .values()
            .filter(|p| p.thread_kind() != Some(sysinfo::ThreadKind::Userland))
            .map(|p| {
                let name = p.name().to_string_lossy().into_owned();
                let cmd = p
                    .cmd()
                    .iter()
                    .map(|s| s.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ");
                let user = p
                    .user_id()
                    .and_then(|uid| self.users.as_ref()?.get_user_by_id(uid))
                    .map(|u| u.name().to_string())
                    .unwrap_or_default();
                Proc {
                    pid: p.pid().as_u32(),
                    ppid: p.parent().map(|p| p.as_u32()),
                    cmd: if cmd.is_empty() { name.clone() } else { cmd },
                    name,
                    user,
                    cpu: p.cpu_usage(),
                    mem: p.memory(),
                    started: p.start_time(),
                }
            })
            .collect();

        if let Some(gpus) = &mut self.gpus {
            snap.gpus = gpus.sample();
        }
        snap
    }
}

/// Pick the CPU package temperature from sensor labels; vendors name it
/// differently (Intel "Package id 0", AMD "Tctl", Apple "PMU tdie").
pub fn cpu_temperature<'a>(sensors: impl Iterator<Item = (&'a str, f32)>) -> Option<f32> {
    let mut package: Option<f32> = None;
    let mut core: Option<f32> = None;
    for (label, temp) in sensors {
        let l = label.to_ascii_lowercase();
        let max = |a: Option<f32>| Some(a.map_or(temp, |v| v.max(temp)));
        if ["package id", "tctl", "tdie", "cpu"]
            .iter()
            .any(|k| l.contains(k))
        {
            package = max(package);
        } else if l.contains("core") {
            core = max(core);
        }
    }
    package.or(core)
}

/// Start the sampler. `interval_ms` may be changed by the UI at any time.
pub fn spawn(interval_ms: Arc<AtomicU64>, with_gpu: bool, demo: bool) -> Receiver<Snapshot> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || match demo {
        true => demo::run(tx, interval_ms),
        false => run(tx, interval_ms, with_gpu),
    });
    rx
}

fn run(tx: Sender<Snapshot>, interval_ms: Arc<AtomicU64>, with_gpu: bool) {
    let mut sampler = Sampler::new(with_gpu);
    // CPU usage needs two readings; take the first pair quickly for a fast start.
    sampler.sample();
    std::thread::sleep(Duration::from_millis(250));
    loop {
        if tx.send(sampler.sample()).is_err() {
            return;
        }
        let since = Instant::now();
        while since.elapsed() < Duration::from_millis(interval_ms.load(Ordering::Relaxed)) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_this_machine() {
        let mut sampler = Sampler::new(false);
        let snap = sampler.sample();
        assert!(!snap.cores.is_empty());
        assert!(snap.mem_total > 0 && snap.mem_used <= snap.mem_total);
        assert!(!snap.disks.is_empty());
        assert!(
            snap.procs
                .iter()
                .any(|p| p.pid == std::process::id() && p.started > 0)
        );
    }

    #[test]
    fn package_temperature_wins_over_cores() {
        let s = [
            ("Core 0", 90.0),
            ("coretemp Package id 0", 71.0),
            ("nvme", 99.0),
        ];
        assert_eq!(cpu_temperature(s.into_iter()), Some(71.0));
    }

    #[test]
    fn falls_back_to_hottest_core_or_nothing() {
        assert_eq!(
            cpu_temperature([("Core 0", 50.0), ("Core 1", 60.0)].into_iter()),
            Some(60.0)
        );
        assert_eq!(cpu_temperature([("nvme", 40.0)].into_iter()), None);
    }
}
