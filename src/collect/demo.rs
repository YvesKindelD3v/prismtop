//! Generated sample data for `--demo`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::{Disk, Gpu, Iface, Proc, Snapshot};

const GIB: u64 = 1 << 30;

fn wave(t: f32, speed: f32, offset: f32) -> f32 {
    let a = (t * speed + offset).sin();
    let b = (t * speed * 2.7 + offset * 1.9).sin();
    (0.5 + a * 0.33 + b * 0.17).clamp(0.0, 1.0)
}

/// The demo machine after `n` measurements.
pub fn snapshot(n: u64) -> Snapshot {
    let t = n as f32;
    let spike = if n % 23 < 3 { 30.0 } else { 0.0 };
    let cores: Vec<f32> = (0..16)
        .map(|i| (wave(t, 0.13 + i as f32 * 0.011, i as f32) * 85.0 + spike).min(100.0))
        .collect();
    let total = cores.iter().sum::<f32>() / cores.len() as f32;
    let names = [
        ("renderer", "renderer --scene nebula"),
        ("compiler", "compiler -j16 build"),
        ("database", "database --port 5432"),
        ("browser", "browser --new-window"),
        ("editor", "editor src/main.rs"),
        ("encoder", "encoder -i clip.mov clip.mp4"),
        ("shell", "shell -l"),
        ("indexer", "indexer --watch"),
        ("player", "player playlist.m3u"),
        ("sync", "sync --daemon"),
        ("server", "server --workers 8"),
        ("init", "init"),
    ];
    let procs = (0..48u32)
        .map(|i| {
            let (name, cmd) = names[i as usize % names.len()];
            let load = wave(t, 0.05 + (i % 7) as f32 * 0.02, i as f32 * 1.7);
            Proc {
                pid: 1000 + i * 37,
                ppid: (i > 0).then(|| 1000 + (i - 1) / 3 * 37),
                name: name.into(),
                cmd: cmd.into(),
                user: if i % 9 == 0 { "root" } else { "demo" }.into(),
                cpu: load.powi(4) * 380.0 / (1.0 + i as f32 * 0.12),
                mem: (GIB as f32 * 2.4 / (1.0 + i as f32 * 0.35)) as u64,
                started: 0,
            }
        })
        .collect();
    let gpu_load = wave(t, 0.09, 2.0) * 96.0;
    Snapshot {
        host: "demo".into(),
        cpu_name: "Demo CPU 16-Core".into(),
        cpu_total: total,
        freq_mhz: 3200 + (total * 16.0) as u64,
        cpu_temp: Some(42.0 + total * 0.42),
        load: (total as f64 * 0.16, total as f64 * 0.13, 6.2),
        uptime: 273_000 + n,
        cores,
        mem_total: 64 * GIB,
        mem_used: (GIB as f32 * (21.0 + wave(t, 0.04, 1.0) * 24.0)) as u64,
        swap_total: 8 * GIB,
        swap_used: (GIB as f32 * (0.6 + wave(t, 0.02, 4.0) * 2.0)) as u64,
        ifaces: vec![Iface {
            name: "eth0".into(),
            rx: (wave(t, 0.17, 0.0).powi(3) * 48e6) as f64,
            tx: (wave(t, 0.23, 3.0).powi(3) * 19e6) as f64,
            rx_total: 92 * GIB + n * 9_000_000,
            tx_total: 14 * GIB + n * 3_000_000,
        }],
        disks: vec![
            Disk {
                mount: "/".into(),
                total: 1000 * GIB,
                used: 612 * GIB,
                read: (wave(t, 0.3, 5.0).powi(5) * 9e8) as f64,
                write: (wave(t, 0.21, 1.0).powi(5) * 4e8) as f64,
            },
            Disk {
                mount: "/data".into(),
                total: 4000 * GIB,
                used: 3360 * GIB,
                ..Disk::default()
            },
        ],
        procs,
        gpus: vec![Gpu {
            name: "Demo GPU".into(),
            util: Some(gpu_load),
            mem_used: Some((GIB as f32 * (3.0 + wave(t, 0.06, 0.5) * 11.0)) as u64),
            mem_total: Some(16 * GIB),
            temp: Some(40.0 + gpu_load * 0.4),
            power_w: Some(25.0 + gpu_load * 2.4),
            power_limit_w: Some(285.0),
            clock_mhz: Some(900 + (gpu_load * 18.0) as u32),
        }],
    }
}

/// Prefill the graph history, then sample at the configured interval.
pub fn run(tx: Sender<Snapshot>, interval_ms: Arc<AtomicU64>) {
    for n in 0.. {
        if tx.send(snapshot(n)).is_err() {
            return;
        }
        if n >= 180 {
            std::thread::sleep(Duration::from_millis(interval_ms.load(Ordering::Relaxed)));
        }
    }
}
