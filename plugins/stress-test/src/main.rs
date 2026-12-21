//! Stress Test plugin.
//!
//! Selectable load targets (cpu / mem / disk / gpu) plus an always-on OS
//! latency probe, with live history and charts of usage, temperature, disk
//! throughput and latency. Actions: `start`, `stop`, `status`.
//! Everything is gentle by default (30 % intensity, 60 s) and stops on its own.

mod gpu;
mod load;

use rainbow_core::i18n::{set_zh, t};
use rainbow_core::paths;
use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Chart, Meter, Row, Section, Series, View};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CAP: usize = 120;
const VALID_TARGETS: [&str; 4] = ["cpu", "mem", "disk", "gpu"];

struct History {
    cpu: Series,
    cpu_temp: Series,
    gpu: Series,
    gpu_temp: Series,
    mem: Series,
    disk: Series,
    lat: Series,
}

impl History {
    fn new() -> Self {
        let s = |name: &str, color: &str| Series {
            name: name.to_string(),
            points: Vec::new(),
            color: color.to_string(),
        };
        Self {
            cpu: s("CPU %", "#32ade6"),
            cpu_temp: s("CPU °C", "#ff9500"),
            gpu: s("GPU %", "#bf5af2"),
            gpu_temp: s("GPU °C", "#ff2d55"),
            mem: s("RAM %", "#34c759"),
            disk: s("Disk", "#ffe620"),
            lat: s("Latency", "#5e5ce6"),
        }
    }
    fn clear(&mut self) {
        for s in self.series_mut() {
            s.points.clear();
        }
    }
    fn series_mut(&mut self) -> [&mut Series; 7] {
        [
            &mut self.cpu,
            &mut self.cpu_temp,
            &mut self.gpu,
            &mut self.gpu_temp,
            &mut self.mem,
            &mut self.disk,
            &mut self.lat,
        ]
    }
}

struct StressPlugin {
    sys: sysinfo::System,
    components: sysinfo::Components,
    smi: Option<String>,
    gpu_name: String,
    gpu_driver: String,
    running: bool,
    targets: Vec<String>,
    intensity: u32,
    duration_s: u64,
    started_at: Option<Instant>,
    shared: Option<Arc<load::Shared>>,
    workers: Vec<JoinHandle<()>>,
    gpu_child: Arc<Mutex<Option<Child>>>,
    gpu_mode: String,
    warning: String,
    disk_file: PathBuf,
    hist: History,
    last_poll: Option<Instant>,
    last_smi: Option<(Instant, gpu::GpuSample)>,
    exit: bool,
}

fn fmt_secs(s: u64) -> String {
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{h}h {m:02}m {sec:02}s")
    } else {
        format!("{m:02}m {sec:02}s")
    }
}

fn cpu_temp_of(c: &sysinfo::Components) -> Option<f64> {
    let list: Vec<_> = c
        .list()
        .iter()
        .filter(|x| {
            let t = x.temperature();
            (-50.0..200.0).contains(&t)
        })
        .collect();
    if let Some(p) = list.iter().find(|x| x.label().contains("Package id")) {
        return Some(p.temperature() as f64);
    }
    list.iter()
        .filter(|x| x.label().to_lowercase().starts_with("coretemp"))
        .map(|x| x.temperature() as f64)
        .fold(None, |a, b| Some(a.map_or(b, |a: f64| a.max(b))))
}

impl StressPlugin {
    fn new() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_all();
        let smi = gpu::nvidia_smi();
        let (gpu_name, gpu_driver) = smi
            .as_deref()
            .and_then(gpu::name_and_driver)
            .unwrap_or_default();
        Self {
            sys,
            components: sysinfo::Components::new_with_refreshed_list(),
            smi,
            gpu_name,
            gpu_driver,
            running: false,
            targets: Vec::new(),
            intensity: 30,
            duration_s: 60,
            started_at: None,
            shared: None,
            workers: Vec::new(),
            gpu_child: Arc::new(Mutex::new(None)),
            gpu_mode: String::new(),
            warning: String::new(),
            disk_file: paths::cache_dir().join("stress-test.bin"),
            hist: History::new(),
            last_poll: None,
            last_smi: None,
            exit: false,
        }
    }

    fn stop(&mut self) {
        if let Some(sh) = self.shared.take() {
            sh.stop.store(true, Ordering::Relaxed);
            for h in self.workers.drain(..) {
                let _ = h.join();
            }
        }
        if let Ok(mut g) = self.gpu_child.lock() {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        let _ = std::fs::remove_file(&self.disk_file);
        self.running = false;
    }

    fn start(&mut self, arg: &Value) -> Result<Value, String> {
        let raw_targets: Vec<String> = arg
            .get("targets")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .map(|s| s.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let mut targets: Vec<String> = Vec::new();
        for t in raw_targets {
            if VALID_TARGETS.contains(&t.as_str()) && !targets.contains(&t) {
                targets.push(t);
            }
        }
        if targets.is_empty() {
            return Err(format!(
                "no valid targets — pick any of: {}",
                VALID_TARGETS.join(", ")
            ));
        }
        let intensity = arg
            .get("intensity")
            .and_then(|v| v.as_u64())
            .unwrap_or(30)
            .clamp(10, 100) as u32;
        let duration_raw = arg.get("duration_s").and_then(|v| v.as_u64()).unwrap_or(60);
        let duration_s = if duration_raw == 0 {
            0
        } else {
            duration_raw.clamp(10, 7200)
        };

        if self.running {
            self.stop();
        }
        self.hist.clear();
        self.warning.clear();
        self.targets = targets.clone();
        self.intensity = intensity;
        self.duration_s = duration_s;
        self.gpu_mode.clear();
        self.last_smi = None;

        self.sys.refresh_memory();
        let sh = load::Shared::new();
        let mut workers: Vec<JoinHandle<()>> = Vec::new();

        if targets.iter().any(|t| t == "cpu") {
            let threads = self.sys.cpus().len().clamp(1, 64);
            workers.extend(load::spawn_cpu(&sh, threads, intensity));
        }
        if targets.iter().any(|t| t == "mem") {
            let total = self.sys.total_memory();
            let avail = self.sys.available_memory();
            let requested = (1024u128 * 1024 * 1024) * intensity as u128 / 30;
            let cap = (avail / 4).max(64 * 1024 * 1024);
            let bytes =
                (requested.min(cap as u128) as usize).clamp(16 * 1024 * 1024, (total / 2) as usize);
            workers.push(load::spawn_mem(&sh, bytes));
        }
        if targets.iter().any(|t| t == "disk") {
            let size_mb = ((256 * intensity as u64) / 30).clamp(64, 2048);
            match load::spawn_disk(&sh, self.disk_file.clone(), size_mb) {
                Ok(h) => workers.push(h),
                Err(e) => {
                    if targets == ["disk"] {
                        return Err(format!("disk worker: {e}"));
                    }
                    self.warning = format!("disk worker: {e}");
                }
            }
        }
        if targets.iter().any(|t| t == "gpu") {
            match gpu::spawn_stress(intensity) {
                Ok((mode, child)) => {
                    self.gpu_mode = mode;
                    if let Ok(mut g) = self.gpu_child.lock() {
                        *g = Some(child);
                    }
                }
                Err(e) => {
                    if targets == ["gpu"] {
                        return Err(e);
                    }
                    self.warning = e;
                }
            }
        }
        workers.push(load::spawn_latency(&sh));

        self.shared = Some(sh);
        self.workers = workers;
        self.running = true;
        self.started_at = Some(Instant::now());
        self.last_poll = None;
        Ok(json!({
            "started": true,
            "targets": self.targets,
            "intensity": self.intensity,
            "duration_s": self.duration_s,
            "gpu_mode": self.gpu_mode,
            "warning": self.warning,
        }))
    }

    fn build_view(&mut self, params: &Value) -> View {
        let zh = params.get("lang").and_then(|v| v.as_str()) == Some("zh");
        set_zh(zh);

        let elapsed_dt = self
            .last_poll
            .map(|t| t.elapsed().as_secs_f64().max(0.05))
            .unwrap_or(1.0);
        self.last_poll = Some(Instant::now());

        if self.running {
            if let (Some(start), true) = (self.started_at, self.duration_s > 0) {
                if start.elapsed() >= Duration::from_secs(self.duration_s) {
                    self.stop();
                }
            }
        }

        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.components.refresh();

        let cpu_pct = self.sys.global_cpu_usage() as f64;
        let cpu_temp = cpu_temp_of(&self.components);
        let mem_pct = if self.sys.total_memory() > 0 {
            self.sys.used_memory() as f64 * 100.0 / self.sys.total_memory() as f64
        } else {
            0.0
        };
        if let Some(smi) = &self.smi {
            let stale = self
                .last_smi
                .as_ref()
                .map(|(t, _)| t.elapsed() >= Duration::from_millis(900))
                .unwrap_or(true);
            if stale {
                if let Some(s) = gpu::query(smi) {
                    self.last_smi = Some((Instant::now(), s));
                }
            }
        }
        let gpu = self.last_smi.as_ref().map(|(_, s)| s.clone());

        let (disk_mbs, lat_us) = match &self.shared {
            Some(sh) => {
                let bytes = sh.disk_bytes.swap(0, Ordering::Relaxed);
                let lat = sh.lat_max_us.swap(0, Ordering::Relaxed);
                (bytes as f64 / 1024.0 / 1024.0 / elapsed_dt, lat as f64)
            }
            None => (0.0, 0.0),
        };

        if self.running {
            self.hist.cpu.push_capped(cpu_pct, CAP);
            self.hist.cpu_temp.push_capped(cpu_temp.unwrap_or(0.0), CAP);
            self.hist
                .gpu
                .push_capped(gpu.as_ref().and_then(|g| g.util).unwrap_or(0.0), CAP);
            self.hist
                .gpu_temp
                .push_capped(gpu.as_ref().and_then(|g| g.temp).unwrap_or(0.0), CAP);
            self.hist.mem.push_capped(mem_pct, CAP);
            self.hist.disk.push_capped(disk_mbs, CAP);
            self.hist.lat.push_capped(lat_us, CAP);
        }

        // ---- status ----
        let elapsed = self.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let state = if self.running {
            format!("{} ({})", t("running", "运行中"), fmt_secs(elapsed))
        } else if self.started_at.is_some() {
            format!("{} ({})", t("stopped", "已停止"), fmt_secs(elapsed))
        } else {
            t("idle", "空闲").to_string()
        };
        let remaining = match (self.running, self.started_at, self.duration_s) {
            (true, Some(s), d) if d > 0 => fmt_secs(d.saturating_sub(s.elapsed().as_secs())),
            (true, _, 0) => t("unlimited", "不限").to_string(),
            _ => "—".to_string(),
        };
        let gpu_desc = if self.gpu_name.is_empty() {
            t("not detected", "未检测到").to_string()
        } else {
            format!("{} (driver {})", self.gpu_name, self.gpu_driver)
        };
        let gpu_mode = if self.gpu_mode.is_empty() {
            "—".to_string()
        } else {
            self.gpu_mode.clone()
        };
        let mut status_rows = vec![
            Row {
                label: t("State", "状态").into(),
                value: state,
                note: String::new(),
            },
            Row {
                label: t("Targets", "测试项").into(),
                value: if self.targets.is_empty() {
                    "—".into()
                } else {
                    self.targets.join(", ")
                },
                note: String::new(),
            },
            Row {
                label: t("Intensity", "强度").into(),
                value: format!("{}%", self.intensity),
                note: String::new(),
            },
            Row {
                label: t("Duration", "时长").into(),
                value: if self.duration_s == 0 {
                    t("unlimited", "不限").to_string()
                } else {
                    fmt_secs(self.duration_s)
                },
                note: if self.running {
                    format!("{} {remaining}", t("remaining", "剩余"))
                } else {
                    String::new()
                },
            },
            Row {
                label: "GPU".into(),
                value: gpu_desc,
                note: if gpu_mode == "—" {
                    String::new()
                } else {
                    format!("{}: {gpu_mode}", t("stress mode", "加压方式"))
                },
            },
            Row {
                label: t("Disk file", "磁盘文件").into(),
                value: self.disk_file.display().to_string(),
                note: String::new(),
            },
        ];
        if !self.warning.is_empty() {
            status_rows.push(Row {
                label: t("Warning", "警告").into(),
                value: self.warning.clone(),
                note: String::new(),
            });
        }

        // ---- live metrics ----
        let gpu_util_txt = gpu
            .as_ref()
            .and_then(|g| g.util)
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "—".into());
        let gpu_temp_txt = gpu
            .as_ref()
            .and_then(|g| g.temp)
            .map(|v| format!("{v:.1}°C"))
            .unwrap_or_else(|| "—".into());
        let gpu_mem_txt = match gpu.as_ref() {
            Some(g) => match (g.mem_used_mb, g.mem_total_mb) {
                (Some(u), Some(t)) => format!("{u:.0} / {t:.0} MiB"),
                _ => "—".into(),
            },
            None => "—".into(),
        };
        let lat_max = self.hist.lat.min_max().map(|(_, hi)| hi).unwrap_or(lat_us);
        let metrics_rows = vec![
            Row {
                label: t("CPU usage", "CPU 使用率").into(),
                value: format!("{cpu_pct:.1}%"),
                note: format!("{} {}", self.sys.cpus().len(), t("logical cores", "逻辑核")),
            },
            Row {
                label: t("CPU temperature", "CPU 温度").into(),
                value: cpu_temp
                    .map(|v| format!("{v:.1}°C"))
                    .unwrap_or_else(|| "—".into()),
                note: String::new(),
            },
            Row {
                label: t("GPU usage", "GPU 使用率").into(),
                value: gpu_util_txt,
                note: gpu_mem_txt,
            },
            Row {
                label: t("GPU temperature", "GPU 温度").into(),
                value: gpu_temp_txt,
                note: String::new(),
            },
            Row {
                label: t("OS latency", "OS 延迟").into(),
                value: format!("{lat_us:.0} µs"),
                note: format!("{} {lat_max:.0} µs", t("peak", "峰值")),
            },
        ];

        let mem_meter = Meter {
            label: "RAM".into(),
            value: self.sys.used_memory() as f64 / 1024.0 / 1024.0 / 1024.0,
            total: self.sys.total_memory() as f64 / 1024.0 / 1024.0 / 1024.0,
            unit: "GiB".into(),
            text: format!("{mem_pct:.1}%"),
        };

        // ---- charts ----
        let mut usage_series = vec![self.hist.cpu.clone(), self.hist.mem.clone()];
        if self.smi.is_some() {
            usage_series.push(self.hist.gpu.clone());
        }
        let mut temp_series = vec![self.hist.cpu_temp.clone()];
        if self.smi.is_some() {
            temp_series.push(self.hist.gpu_temp.clone());
        }
        let charts = vec![
            Chart {
                title: t("Usage", "使用率").into(),
                unit: "%".into(),
                series: usage_series,
            },
            Chart {
                title: t("Temperature", "温度").into(),
                unit: "°C".into(),
                series: temp_series,
            },
            Chart {
                title: t("Disk throughput", "磁盘吞吐").into(),
                unit: "MiB/s".into(),
                series: vec![self.hist.disk.clone()],
            },
            Chart {
                title: t("OS latency", "OS 延迟").into(),
                unit: "µs".into(),
                series: vec![self.hist.lat.clone()],
            },
        ];

        View {
            title: t("Stress Test", "压力测试").to_string(),
            sections: vec![
                Section {
                    title: t("Status", "状态").into(),
                    rows: status_rows,
                    meters: vec![],
                },
                Section {
                    title: t("Live metrics", "实时指标").into(),
                    rows: metrics_rows,
                    meters: vec![mem_meter],
                },
            ],
            charts,
            ..View::default()
        }
    }
}

impl Handler for StressPlugin {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "stress-test",
                "name": t("Stress Test", "压力测试"),
                "version": env!("CARGO_PKG_VERSION"),
                "views": ["stress-test"],
                "actions": ["start", "stop", "status"],
                "targets": VALID_TARGETS,
            })),
            "poll" => {
                let view = self.build_view(&params);
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "action" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arg = params.get("arg").cloned().unwrap_or(Value::Null);
                match name {
                    "start" => self.start(&arg),
                    "stop" => {
                        self.stop();
                        Ok(json!({"stopped": true}))
                    }
                    "status" => Ok(json!({
                        "running": self.running,
                        "targets": self.targets,
                        "intensity": self.intensity,
                        "duration_s": self.duration_s,
                        "elapsed_s": self.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0),
                        "gpu_mode": self.gpu_mode,
                    })),
                    other => Err(format!("unknown action '{other}' (start|stop|status)")),
                }
            }
            "shutdown" => {
                self.stop();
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

impl Drop for StressPlugin {
    fn drop(&mut self) {
        self.stop();
    }
}

fn main() {
    if std::env::args().any(|a| a == "--once") {
        let zh = std::env::var("RBST_LANG")
            .map(|v| v.starts_with("zh"))
            .unwrap_or(false);
        let mut p = StressPlugin::new();
        let v = p.build_view(&json!({"lang": if zh {"zh"} else {"en"}}));
        print!("{}", v.plain_text());
        return;
    }
    let mut p = StressPlugin::new();
    serve(&mut p);
}
