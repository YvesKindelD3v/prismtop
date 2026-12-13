//! GPU readings: NVIDIA through NVML, AMD through sysfs, Apple through IOReport.

/// One GPU sample. Fields the driver does not report stay `None`.
#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub name: String,
    /// Busy share in percent.
    pub util: Option<f32>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub temp: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub clock_mhz: Option<u32>,
}

#[cfg(target_os = "linux")]
pub struct Gpus {
    nvml: Option<nvml_wrapper::Nvml>,
}

#[cfg(target_os = "linux")]
impl Gpus {
    pub fn new() -> Self {
        // `None` without the NVIDIA driver.
        Self {
            nvml: nvml_wrapper::Nvml::init().ok(),
        }
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        let mut out = self.nvidia();
        out.extend(amd(std::path::Path::new("/sys/class/drm")));
        out
    }

    fn nvidia(&self) -> Vec<Gpu> {
        use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
        let Some(nvml) = &self.nvml else {
            return Vec::new();
        };
        let count = nvml.device_count().unwrap_or(0);
        (0..count)
            .filter_map(|i| {
                let d = nvml.device_by_index(i).ok()?;
                let mem = d.memory_info().ok();
                Some(Gpu {
                    name: d.name().unwrap_or_else(|_| "NVIDIA GPU".into()),
                    util: d.utilization_rates().ok().map(|u| u.gpu as f32),
                    mem_used: mem.as_ref().map(|m| m.used),
                    mem_total: mem.as_ref().map(|m| m.total),
                    temp: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32),
                    power_w: d.power_usage().ok().map(|mw| mw as f32 / 1000.0),
                    power_limit_w: d.enforced_power_limit().ok().map(|mw| mw as f32 / 1000.0),
                    clock_mhz: d.clock_info(Clock::Graphics).ok(),
                })
            })
            .collect()
    }
}

/// Read every amdgpu card below a `/sys/class/drm` style directory.
#[cfg(target_os = "linux")]
pub fn amd(drm: &std::path::Path) -> Vec<Gpu> {
    use std::fs;
    use std::path::Path;

    let read = |p: &Path| fs::read_to_string(p).ok().map(|s| s.trim().to_string());
    let number = |p: &Path| read(p).and_then(|s| s.parse::<u64>().ok());

    let Ok(entries) = fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut cards: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_prefix("card")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|e| e.path())
        .collect();
    cards.sort();

    cards
        .into_iter()
        .filter_map(|card| {
            let dev = card.join("device");
            if read(&dev.join("vendor"))? != "0x1002" {
                return None;
            }
            let hwmon = fs::read_dir(dev.join("hwmon"))
                .ok()
                .and_then(|mut d| d.find_map(|e| e.ok()))
                .map(|e| e.path());
            let hw = |file: &str| hwmon.as_ref().and_then(|h| number(&h.join(file)));
            Some(Gpu {
                name: read(&dev.join("product_name")).unwrap_or_else(|| "AMD GPU".into()),
                util: number(&dev.join("gpu_busy_percent")).map(|v| v as f32),
                mem_used: number(&dev.join("mem_info_vram_used")),
                mem_total: number(&dev.join("mem_info_vram_total")),
                temp: hw("temp1_input").map(|m| m as f32 / 1000.0),
                power_w: hw("power1_average")
                    .or_else(|| hw("power1_input"))
                    .map(|u| u as f32 / 1e6),
                power_limit_w: hw("power1_cap").map(|u| u as f32 / 1e6),
                clock_mhz: hw("freq1_input").map(|hz| (hz / 1_000_000) as u32),
            })
        })
        .collect()
}

#[cfg(target_os = "macos")]
pub struct Gpus {
    apple: Option<super::apple::IoReport>,
}

#[cfg(target_os = "macos")]
impl Gpus {
    pub fn new() -> Self {
        Self {
            apple: super::apple::IoReport::new(),
        }
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        self.apple
            .as_mut()
            .and_then(|a| a.sample())
            .into_iter()
            .collect()
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub struct Gpus;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Gpus {
    pub fn new() -> Self {
        Self
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        Vec::new()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_amdgpu_sysfs_and_skips_other_vendors() {
        let root = std::env::temp_dir().join(format!("prismtop-drm-{}", std::process::id()));
        let hw = root.join("card1/device/hwmon/hwmon3");
        fs::create_dir_all(&hw).unwrap();
        fs::create_dir_all(root.join("card0/device")).unwrap();
        fs::create_dir_all(root.join("card1-DP-1")).unwrap();
        let w = |p: &str, v: &str| fs::write(root.join(p), v).unwrap();
        w("card0/device/vendor", "0x10de\n");
        w("card1/device/vendor", "0x1002\n");
        w("card1/device/gpu_busy_percent", "37\n");
        w("card1/device/mem_info_vram_used", "1024\n");
        w("card1/device/mem_info_vram_total", "4096\n");
        fs::write(hw.join("temp1_input"), "61000\n").unwrap();
        fs::write(hw.join("power1_average"), "25000000\n").unwrap();

        let gpus = amd(&root);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(gpus.len(), 1);
        let g = &gpus[0];
        assert_eq!(
            (g.util, g.mem_used, g.mem_total),
            (Some(37.0), Some(1024), Some(4096))
        );
        assert_eq!(
            (g.temp, g.power_w, g.clock_mhz),
            (Some(61.0), Some(25.0), None)
        );
    }
}
