//! GPU probing for the system-info plugin.
//!
//! Linux: `nvidia-smi` when present (name, driver, VRAM, util, temp), else
//! `/sys/class/drm/card*/device` (vendor/device id + `lspci -D` for the model
//! name, AMD `gpu_busy_percent` / `mem_info_vram_*` / hwmon temp).
//! Windows: `Win32_VideoController` via PowerShell (static, cached) plus
//! `nvidia-smi.exe` for live utilisation / temperature / VRAM.

use std::process::Command;

#[derive(Clone, Default, Debug)]
pub struct GpuInfo {
    pub name: String,
    pub driver: String,
    #[allow(dead_code)]
    pub vendor: String,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    pub util_pct: Option<f64>,
    pub temp_c: Option<f64>,
    pub source: String,
}

pub struct GpuProbe {
    smi: Option<String>,
    #[allow(dead_code)]
    cached: Vec<GpuInfo>,
}

impl GpuProbe {
    pub fn new() -> Self {
        let smi = nvidia_smi_bin();
        #[cfg(windows)]
        let cached = query_windows_static();
        #[cfg(not(windows))]
        let cached: Vec<GpuInfo> = Vec::new();
        Self { smi, cached }
    }

    /// Live GPU list; cheap enough to call once per poll on Linux.
    pub fn poll(&self) -> Vec<GpuInfo> {
        if let Some(bin) = &self.smi {
            let live = query_nvidia(bin);
            if !live.is_empty() {
                return live;
            }
        }
        #[cfg(windows)]
        {
            self.cached.clone()
        }
        #[cfg(not(windows))]
        {
            let sys = query_sysfs_drm();
            if sys.is_empty() {
                self.cached.clone()
            } else {
                sys
            }
        }
    }
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

fn nvidia_smi_bin() -> Option<String> {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "nvidia-smi",
            r"C:\Windows\System32\nvidia-smi.exe",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe",
        ]
    } else {
        &["nvidia-smi"]
    };
    candidates
        .iter()
        .find(|c| {
            Command::new(c)
                .arg("--query-gpu=name")
                .arg("--format=csv,noheader")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        })
        .map(|s| s.to_string())
}

fn query_nvidia(bin: &str) -> Vec<GpuInfo> {
    let out = Command::new(bin)
        .args([
            "--query-gpu=name,driver_version,memory.total,memory.used,utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let Ok(o) = out else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let p: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if p.len() < 6 || p[0].is_empty() {
            continue;
        }
        v.push(GpuInfo {
            name: p[0].to_string(),
            driver: p[1].to_string(),
            vendor: "NVIDIA".to_string(),
            mem_total_mb: num(p[2]),
            mem_used_mb: num(p[3]),
            util_pct: num(p[4]),
            temp_c: num(p[5]),
            source: "nvidia-smi".to_string(),
        });
    }
    v
}

#[cfg(not(windows))]
fn read_trim_str(p: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
}

#[cfg(not(windows))]
fn vendor_name(vendor_id: &str) -> &'static str {
    match vendor_id {
        "0x10de" => "NVIDIA",
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        "0x1a03" => "ASPEED",
        "0x102b" => "Matrox",
        _ => "GPU",
    }
}

#[cfg(not(windows))]
fn lspci_by_bdf() -> Vec<(String, String)> {
    let Ok(o) = Command::new("lspci").arg("-D").output() else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let (bdf, desc) = match line.split_once(' ') {
            Some(x) => x,
            None => continue,
        };
        let low = desc.to_ascii_lowercase();
        if !(low.contains("vga compatible")
            || low.contains("3d controller")
            || low.contains("display"))
        {
            continue;
        }
        // "03:00.0 VGA compatible controller: NVIDIA Corporation ..." -> drop the class part
        let name = desc
            .split_once(": ")
            .map(|(_, rest)| rest)
            .unwrap_or(desc)
            .to_string();
        v.push((bdf.to_string(), name));
    }
    v
}

#[cfg(not(windows))]
fn query_sysfs_drm() -> Vec<GpuInfo> {
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut cards: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            n.starts_with("card")
                && !n.contains('-')
                && n[4..].chars().all(|c| c.is_ascii_digit())
                && !n[4..].is_empty()
        })
        .collect();
    cards.sort();
    let lspci = lspci_by_bdf();
    let mut v = Vec::new();
    for card in cards {
        let dev = card.join("device");
        let Some(vendor_id) = read_trim_str(&dev.join("vendor")) else {
            continue;
        };
        let device_id = read_trim_str(&dev.join("device")).unwrap_or_default();
        let vendor = vendor_name(&vendor_id).to_string();
        let bdf = std::fs::canonicalize(&dev)
            .ok()
            .and_then(|p| p.file_name().and_then(|s| s.to_str().map(String::from)))
            .unwrap_or_default();
        let name = lspci
            .iter()
            .find(|(b, _)| *b == bdf)
            .or_else(|| {
                lspci.iter().find(|(_, d)| {
                    let low = d.to_ascii_lowercase();
                    (vendor == "NVIDIA" && low.contains("nvidia"))
                        || (vendor == "AMD" && low.contains("amd"))
                        || (vendor == "Intel" && low.contains("intel"))
                })
            })
            .map(|(_, d)| d.clone())
            .unwrap_or_else(|| format!("{vendor} GPU [{vendor_id}:{device_id}]"));
        let driver = std::fs::read_link(dev.join("driver"))
            .ok()
            .and_then(|p| p.file_name().and_then(|s| s.to_str().map(String::from)))
            .unwrap_or_default();
        let util = read_trim_str(&dev.join("gpu_busy_percent")).and_then(|s| num(&s));
        let vram_used = read_trim_str(&dev.join("mem_info_vram_used"))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|b| b / 1_048_576.0);
        let vram_total = read_trim_str(&dev.join("mem_info_vram_total"))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|b| b / 1_048_576.0);
        // hwmon temp: /sys/class/drm/cardN/device/hwmon/hwmonX/temp1_input (millidegC)
        let temp = std::fs::read_dir(dev.join("hwmon")).ok().and_then(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    read_trim_str(&e.path().join("temp1_input"))
                        .and_then(|s| s.parse::<f64>().ok())
                        .map(|m| m / 1000.0)
                })
                .next()
        });
        v.push(GpuInfo {
            name,
            driver,
            vendor,
            mem_used_mb: vram_used,
            mem_total_mb: vram_total,
            util_pct: util,
            temp_c: temp,
            source: "sysfs".to_string(),
        });
    }
    v
}

#[cfg(windows)]
fn query_windows_static() -> Vec<GpuInfo> {
    let script = "Get-CimInstance Win32_VideoController | ForEach-Object { \"$($_.Name)|$($_.DriverVersion)\" }";
    let Ok(o) = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
    else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, driver) = line.split_once('|').unwrap_or((line, ""));
        v.push(GpuInfo {
            name: name.trim().to_string(),
            driver: driver.trim().to_string(),
            vendor: String::new(),
            source: "WMI".to_string(),
            ..Default::default()
        });
    }
    v
}
