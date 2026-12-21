//! Default plugin: System Info.
//!
//! Reports hardware / resources / OS / network as a `View` on every `poll`.
//! Static facts (CPU model, core layout, board, BIOS) are collected once at
//! startup; everything that moves (CPU load, RAM, temps, disk, net rates) is
//! refreshed per poll so the host can refresh it top-style (~1 s).

use rainbow_core::i18n::{set_zh, t};
use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Meter, Row, Section, View};
use serde_json::{json, Value};
use std::time::Instant;

mod gpu;

struct SystemInfoPlugin {
    // static
    cpu_brand: String,
    logical_cores: usize,
    physical_cores: usize,
    core_types: String,
    cache: String,
    max_freq_mhz: String,
    board: String,
    bios: String,
    // dynamic state
    sys: sysinfo::System,
    components: sysinfo::Components,
    disks: sysinfo::Disks,
    networks: sysinfo::Networks,
    gpu: gpu::GpuProbe,
    last_poll: Option<Instant>,
    exit: bool,
}

fn read_trim(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Logical CPU ids listed in a sysfs cpulist file, e.g. "0-7,16-23".
#[cfg(target_os = "linux")]
fn parse_cpulist(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in s.trim().split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                out.extend(a..=b);
            }
        } else if let Ok(v) = part.parse::<u32>() {
            out.push(v);
        }
    }
    out
}

/// Number of distinct physical cores among the given logical CPU ids.
#[cfg(target_os = "linux")]
fn count_physical(cpus: &[u32]) -> usize {
    let mut seen = std::collections::HashSet::new();
    for cpu in cpus {
        let base = format!("/sys/devices/system/cpu/cpu{cpu}/topology");
        let pkg = read_trim(&format!("{base}/physical_package_id")).unwrap_or_default();
        let core = read_trim(&format!("{base}/core_id")).unwrap_or_else(|| cpu.to_string());
        seen.insert((pkg, core));
    }
    seen.len()
}

/// Detect hybrid / big.LITTLE core layout on Linux.
fn detect_core_types() -> String {
    #[cfg(target_os = "linux")]
    {
        // Intel hybrid: /sys/devices/cpu_core/cpus (P) + /sys/devices/cpu_atom/cpus (E).
        // The cpulists contain logical CPUs (2 per P-core with SMT), so count
        // distinct (package, core_id) pairs instead of list entries.
        let p = read_trim("/sys/devices/cpu_core/cpus").map(|s| count_physical(&parse_cpulist(&s)));
        let e = read_trim("/sys/devices/cpu_atom/cpus").map(|s| count_physical(&parse_cpulist(&s)));
        if let (Some(p), Some(e)) = (p, e) {
            if p > 0 && e > 0 {
                return if rainbow_core::i18n::is_zh() {
                    format!("{p} 性能核 (P) + {e} 能效核 (E) — 混合架构")
                } else {
                    format!("{p} P-cores + {e} E-cores — hybrid")
                };
            }
        }
        // ARM big.LITTLE: group cores by cpu_capacity, pick out the distinct ones
        let mut caps: Vec<(u64, u32)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/sys/devices/system/cpu") {
            for ent in rd.flatten() {
                let name = ent.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if let Some(cap) = read_trim(&format!("{}/cpu_capacity", ent.path().display()))
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    caps.push((cap, 0));
                }
            }
        }
        if !caps.is_empty() {
            let mut uniq: Vec<u64> = caps.iter().map(|(c, _)| *c).collect();
            uniq.sort();
            uniq.dedup();
            if uniq.len() > 1 {
                let mut parts = Vec::new();
                for c in uniq.iter().rev() {
                    let n = caps.iter().filter(|(cap, _)| cap == c).count();
                    let tier = if *c == *uniq.last().unwrap() {
                        t("big", "大核")
                    } else if *c == *uniq.first().unwrap() {
                        t("little", "小核")
                    } else {
                        t("mid", "中核")
                    };
                    parts.push(format!("{n} {tier} (capacity {c})"));
                }
                return format!("{} — big.LITTLE", parts.join(" + "));
            }
        }
        let n = caps.len();
        return if n > 0 {
            format!("{} ({n} {})", t("uniform", "全同构"), t("cores", "核"))
        } else {
            t("unknown", "未知").to_string()
        };
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Windows/others: sysinfo does not expose hybrid topology; report what we know.
        t("unknown", "未知").to_string()
    }
}

#[cfg(target_os = "linux")]
fn read_cache() -> String {
    let mut out = Vec::new();
    for i in 0..8 {
        let base = format!("/sys/devices/system/cpu/cpu0/cache/index{i}");
        let Ok(level) = std::fs::read_to_string(format!("{base}/level")) else {
            break;
        };
        let (Ok(kind), Ok(size)) = (
            std::fs::read_to_string(format!("{base}/type")),
            std::fs::read_to_string(format!("{base}/size")),
        ) else {
            continue;
        };
        let level = level.trim();
        let kind = match kind.trim() {
            "Data" => "d",
            "Instruction" => "i",
            "Unified" => "",
            _ => "",
        };
        out.push(format!("L{level}{kind} {}", size.trim()));
    }
    out.join(", ")
}

#[cfg(target_os = "linux")]
fn read_board() -> (String, String) {
    let vendor = read_trim("/sys/class/dmi/id/board_vendor")
        .or_else(|| read_trim("/sys/class/dmi/id/sys_vendor"));
    let name = read_trim("/sys/class/dmi/id/board_name")
        .or_else(|| read_trim("/sys/class/dmi/id/product_name"));
    let board = match (vendor, name) {
        (Some(v), Some(n)) => format!("{v} {n}"),
        (None, Some(n)) => n,
        (Some(v), None) => v,
        _ => String::new(),
    };
    let bios = [
        read_trim("/sys/class/dmi/id/bios_version"),
        read_trim("/sys/class/dmi/id/bios_date"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    (board, bios)
}

#[cfg(target_os = "windows")]
fn read_board() -> (String, String) {
    // One registry read at startup (cached for the process lifetime).
    let out = std::process::Command::new("reg")
        .args(["query", r"HKLM\HARDWARE\DESCRIPTION\System\BIOS"])
        .output();
    let Ok(out) = out else {
        return (String::new(), String::new());
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |key: &str| -> Option<String> {
        text.lines().find_map(|l| {
            let mut it = l.split_whitespace();
            if it.next() == Some(key) {
                Some(it.collect::<Vec<_>>().join(" "))
            } else {
                None
            }
        })
    };
    let board = match (get("BaseBoardManufacturer"), get("BaseBoardProduct")) {
        (Some(v), Some(n)) => format!("{v} {n}"),
        (None, Some(n)) => n,
        (Some(v), None) => v,
        _ => String::new(),
    };
    let bios = match (get("BIOSVersion"), get("BIOSReleaseDate")) {
        (Some(v), Some(d)) => format!("{v} {d}"),
        (Some(v), None) => v,
        _ => String::new(),
    };
    (board, bios)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn read_board() -> (String, String) {
    (String::new(), String::new())
}

#[cfg(not(target_os = "linux"))]
fn read_cache() -> String {
    String::new()
}

fn fmt_bytes(n: u64) -> String {
    let n = n as f64;
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut i = 0;
    let mut v = n;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", U[i])
}

/// Condense the (very long) sensor list into the few values a human wants:
/// CPU package (or the hottest core), each NVMe composite, acpitz, plus up to
/// four other sensors.
fn summarize_temps(components: &sysinfo::Components) -> Vec<String> {
    let valid: Vec<_> = components
        .list()
        .iter()
        .filter(|c| {
            let t = c.temperature();
            (-50.0..200.0).contains(&t)
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    // CPU package
    if let Some(p) = valid.iter().find(|c| c.label().contains("Package id")) {
        out.push(format!("CPU Package {:.1}°C", p.temperature()));
    }
    if !valid.iter().any(|c| c.label().contains("Package id")) {
        // no package sensor: report the hottest coretemp entry
        if let Some(hot) = valid
            .iter()
            .filter(|c| c.label().to_lowercase().starts_with("coretemp"))
            .max_by(|a, b| a.temperature().total_cmp(&b.temperature()))
        {
            out.push(format!("CPU {:.1}°C", hot.temperature()));
        }
    }
    for c in &valid {
        let l = c.label();
        let low = l.to_lowercase();
        if low.starts_with("nvme") && (l.contains("Composite") || l.contains("temp1")) {
            out.push(format!("{l} {:.1}°C", c.temperature()));
        }
    }
    if let Some(a) = valid
        .iter()
        .find(|c| c.label().to_lowercase().starts_with("acpitz"))
    {
        out.push(format!("acpitz {:.1}°C", a.temperature()));
    }
    // a couple of other sensors (e.g. wifi, gpu) not already shown
    let mut extra = 0;
    for c in &valid {
        let low = c.label().to_lowercase();
        if low.starts_with("coretemp") || low.starts_with("nvme") || low.starts_with("acpitz") {
            continue;
        }
        if extra >= 4 {
            break;
        }
        out.push(format!("{} {:.1}°C", c.label(), c.temperature()));
        extra += 1;
    }
    out
}

/// `/etc/os-release` PRETTY_NAME on Linux (sysinfo's long_os_version says
/// "Linux 22.04 Ubuntu", which is backwards for humans); sysinfo elsewhere.
fn os_pretty_name() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = std::fs::read_to_string("/etc/os-release") {
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
                    let v = v.trim().trim_matches('"');
                    if !v.is_empty() {
                        return v.to_string();
                    }
                }
            }
        }
    }
    sysinfo::System::long_os_version()
        .or_else(sysinfo::System::name)
        .unwrap_or_default()
}

fn fmt_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h}h {m}m")
    } else {
        format!("{h}h {m}m {s}s")
    }
}

impl SystemInfoPlugin {
    fn new() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_all();
        let cpus = sys.cpus();
        let cpu_brand = cpus
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| t("unknown", "未知").to_string());
        let logical_cores = cpus.len();
        let physical_cores = sys.physical_core_count().unwrap_or(logical_cores);
        let max_freq = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
            .and_then(|s| s.parse::<u64>().ok())
            .map(|khz| format!("{:.2} GHz", khz as f64 / 1_000_000.0))
            .unwrap_or_default();
        let cache = read_cache();
        let (board, bios) = read_board();
        Self {
            cpu_brand,
            logical_cores,
            physical_cores,
            core_types: detect_core_types(),
            cache,
            max_freq_mhz: max_freq,
            board,
            bios,
            sys,
            components: sysinfo::Components::new_with_refreshed_list(),
            disks: sysinfo::Disks::new_with_refreshed_list(),
            networks: sysinfo::Networks::new_with_refreshed_list(),
            gpu: gpu::GpuProbe::new(),
            last_poll: None,
            exit: false,
        }
    }

    fn build_view(&mut self, params: &Value) -> View {
        let zh = params.get("lang").and_then(|v| v.as_str()) == Some("zh");
        set_zh(zh);

        let elapsed = self
            .last_poll
            .map(|t| t.elapsed().as_secs_f64().max(0.05))
            .unwrap_or(1.0);
        self.last_poll = Some(Instant::now());

        // refresh dynamic data
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.components.refresh();
        self.disks.refresh();
        self.networks.refresh();

        // --- Hardware (static) ---
        let mut hw = vec![
            Row {
                label: t("Architecture", "架构").into(),
                value: std::env::consts::ARCH.to_string(),
                note: String::new(),
            },
            Row {
                label: t("CPU model", "CPU 型号").into(),
                value: self.cpu_brand.clone(),
                note: String::new(),
            },
            Row {
                label: t("Cores", "核心数").into(),
                value: format!(
                    "{} {} / {} {}",
                    self.physical_cores,
                    t("physical", "物理"),
                    self.logical_cores,
                    t("logical", "逻辑")
                ),
                note: String::new(),
            },
            Row {
                label: t("Core types", "核心类型").into(),
                value: self.core_types.clone(),
                note: String::new(),
            },
        ];
        let cur_freq = self
            .sys
            .cpus()
            .iter()
            .map(|c| c.frequency())
            .max()
            .unwrap_or(0);
        let mut freq = if cur_freq > 0 {
            format!("{:.2} GHz", cur_freq as f64 / 1000.0)
        } else {
            String::new()
        };
        if !self.max_freq_mhz.is_empty() {
            if !freq.is_empty() {
                freq.push_str(" / ");
            }
            freq.push_str(&self.max_freq_mhz);
            freq.push_str(" max");
        }
        if !freq.is_empty() {
            hw.push(Row {
                label: t("Frequency", "频率").into(),
                value: freq,
                note: String::new(),
            });
        }
        if !self.cache.is_empty() {
            hw.push(Row {
                label: t("Cache", "缓存").into(),
                value: self.cache.clone(),
                note: String::new(),
            });
        }
        if !self.board.is_empty() {
            hw.push(Row {
                label: t("Board", "主板").into(),
                value: self.board.clone(),
                note: String::new(),
            });
        }
        if !self.bios.is_empty() {
            hw.push(Row {
                label: "BIOS".into(),
                value: self.bios.clone(),
                note: String::new(),
            });
        }

        // --- Resources (live) ---
        let load = sysinfo::System::load_average();
        let temps = summarize_temps(&self.components);
        let mut res_rows = vec![
            Row {
                label: t("Hostname", "主机名").into(),
                value: sysinfo::System::host_name().unwrap_or_default(),
                note: String::new(),
            },
            Row {
                label: t("Uptime", "运行时长").into(),
                value: fmt_uptime(sysinfo::System::uptime()),
                note: String::new(),
            },
            Row {
                label: t("Load average", "负载 (1/5/15m)").into(),
                value: format!("{:.2}  {:.2}  {:.2}", load.one, load.five, load.fifteen),
                note: String::new(),
            },
            Row {
                label: t("CPU usage", "CPU 使用率").into(),
                value: format!("{:.1}%", self.sys.global_cpu_usage()),
                note: String::new(),
            },
        ];
        if !temps.is_empty() {
            res_rows.push(Row {
                label: t("Temperature", "温度").into(),
                value: temps.join("  |  "),
                note: String::new(),
            });
        }
        let mut res_meters = vec![
            Meter {
                label: "RAM".into(),
                value: self.sys.used_memory() as f64 / 1024.0 / 1024.0 / 1024.0,
                total: self.sys.total_memory() as f64 / 1024.0 / 1024.0 / 1024.0,
                unit: "GiB".into(),
                text: format!(
                    "{} / {} ({:.1}%)",
                    fmt_bytes(self.sys.used_memory()),
                    fmt_bytes(self.sys.total_memory()),
                    if self.sys.total_memory() > 0 {
                        self.sys.used_memory() as f64 * 100.0 / self.sys.total_memory() as f64
                    } else {
                        0.0
                    }
                ),
            },
            Meter {
                label: "Swap".into(),
                value: self.sys.used_swap() as f64 / 1024.0 / 1024.0 / 1024.0,
                total: self.sys.total_swap() as f64 / 1024.0 / 1024.0 / 1024.0,
                unit: "GiB".into(),
                text: format!(
                    "{} / {}",
                    fmt_bytes(self.sys.used_swap()),
                    fmt_bytes(self.sys.total_swap())
                ),
            },
        ];
        for d in self.disks.list() {
            let total = d.total_space();
            if total == 0 {
                continue;
            }
            let avail = d.available_space();
            let used = total.saturating_sub(avail);
            res_meters.push(Meter {
                label: format!("{} {}", t("Disk", "磁盘"), d.mount_point().display()),
                value: used as f64 / 1024.0 / 1024.0 / 1024.0,
                total: total as f64 / 1024.0 / 1024.0 / 1024.0,
                unit: "GiB".into(),
                text: format!(
                    "{} / {} ({:.1}%)",
                    fmt_bytes(used),
                    fmt_bytes(total),
                    used as f64 * 100.0 / total as f64
                ),
            });
        }

        // --- System ---
        let mut sys_rows = vec![
            Row {
                label: t("OS", "系统").into(),
                value: os_pretty_name(),
                note: String::new(),
            },
            Row {
                label: t("Kernel", "内核").into(),
                value: sysinfo::System::kernel_version().unwrap_or_default(),
                note: String::new(),
            },
        ];
        let toolbox_version = params
            .get("toolbox_version")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        let data_dir = params
            .get("data_dir")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        let plugin_count = params
            .get("installed_plugins")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        sys_rows.push(Row {
            label: t("Toolbox", "工具箱").into(),
            value: format!(
                "{} v{} · {} {} · {}",
                t("Rainbow Super Tool", "Rainbow Super Tool"),
                toolbox_version,
                plugin_count,
                t("plugin(s)", "个插件"),
                data_dir
            ),
            note: String::new(),
        });

        // --- Network ---
        let mut net_rows = Vec::new();
        let mut names: Vec<&String> = self.networks.list().keys().collect();
        names.sort();
        for name in names {
            let data = &self.networks.list()[name];
            let ips: Vec<String> = data
                .ip_networks()
                .iter()
                .map(|n| n.addr.to_string())
                .collect();
            let mac = data.mac_address().to_string();
            let rx_rate = data.received() as f64 / elapsed;
            let tx_rate = data.transmitted() as f64 / elapsed;
            net_rows.push(Row {
                label: name.clone(),
                value: if ips.is_empty() {
                    t("no address", "无地址").to_string()
                } else {
                    ips.join(", ")
                },
                note: format!(
                    "MAC {mac} · rx {}/s tx {}/s · {} {} / {} {}",
                    fmt_bytes(rx_rate as u64),
                    fmt_bytes(tx_rate as u64),
                    t("total rx", "累计收"),
                    fmt_bytes(data.total_received()),
                    t("tx", "发"),
                    fmt_bytes(data.total_transmitted())
                ),
            });
        }

        // --- GPU (live: util / temp / VRAM via nvidia-smi, sysfs or WMI) ---
        let mut gpu_rows = Vec::new();
        for (i, g) in self.gpu.poll().iter().enumerate() {
            let mut parts: Vec<String> = Vec::new();
            if !g.driver.is_empty() {
                parts.push(format!("{} {}", t("driver", "驱动"), g.driver));
            }
            match (g.mem_used_mb, g.mem_total_mb) {
                (Some(u), Some(tot)) => {
                    parts.push(format!("{} {:.0}/{:.0} MiB", t("VRAM", "显存"), u, tot))
                }
                (None, Some(tot)) => parts.push(format!("{} {:.0} MiB", t("VRAM", "显存"), tot)),
                _ => {}
            }
            if let Some(u) = g.util_pct {
                parts.push(format!("{} {:.0}%", t("util", "占用"), u));
            }
            if let Some(tc) = g.temp_c {
                parts.push(format!("{:.0}°C", tc));
            }
            if !g.source.is_empty() {
                parts.push(format!("[{}]", g.source));
            }
            gpu_rows.push(Row {
                label: format!("GPU {i}"),
                value: g.name.clone(),
                note: parts.join(" · "),
            });
        }
        if gpu_rows.is_empty() {
            gpu_rows.push(Row {
                label: "GPU".into(),
                value: t("none detected", "未检测到").into(),
                note: "/sys/class/drm · nvidia-smi · WMI".into(),
            });
        }

        View {
            title: t("System Info", "系统信息").to_string(),
            sections: vec![
                Section {
                    title: t("Hardware", "硬件参数").into(),
                    rows: hw,
                    meters: vec![],
                },
                Section {
                    title: t("Resources", "硬件信息（实时）").into(),
                    rows: res_rows,
                    meters: res_meters,
                },
                Section {
                    title: t("GPU", "显卡信息").into(),
                    rows: gpu_rows,
                    meters: vec![],
                },
                Section {
                    title: t("System", "系统信息").into(),
                    rows: sys_rows,
                    meters: vec![],
                },
                Section {
                    title: t("Network", "网络信息").into(),
                    rows: net_rows,
                    meters: vec![],
                },
            ],
            charts: vec![],
        }
    }
}

impl Handler for SystemInfoPlugin {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "system-info",
                "name": t("System Info", "系统信息"),
                "version": env!("CARGO_PKG_VERSION"),
                "views": ["system-info"],
            })),
            "poll" => {
                let view = self.build_view(&params);
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "shutdown" => {
                self.exit = true;
                Ok(json!({"bye": true}))
            }
            other => Err(format!("unsupported method '{other}'")),
        }
    }

    fn should_exit(&self) -> bool {
        self.exit
    }
}

fn main() {
    // Allow running the plugin by hand for debugging: `--once` prints one view.
    if std::env::args().any(|a| a == "--once") {
        let zh = std::env::var("RBST_LANG")
            .map(|v| v.starts_with("zh"))
            .unwrap_or(false);
        let mut p = SystemInfoPlugin::new();
        let v = p.build_view(&json!({
            "lang": if zh {"zh"} else {"en"},
            "toolbox_version": env!("CARGO_PKG_VERSION"),
            "data_dir": rainbow_core::paths::data_dir().display().to_string(),
            "installed_plugins": 1,
        }));
        print!("{}", v.plain_text());
        return;
    }
    let mut p = SystemInfoPlugin::new();
    serve(&mut p);
}
