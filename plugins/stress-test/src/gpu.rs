//! GPU helpers for the stress-test plugin: `nvidia-smi` monitoring and
//! GPU load generation through `python + torch.cuda` (preferred) or `gpu_burn`.

use std::process::{Child, Command, Stdio};

#[derive(Clone, Debug, Default)]
pub struct GpuSample {
    pub util: Option<f64>,
    pub temp: Option<f64>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
}

/// Locate a working `nvidia-smi` (PATH, or the standard Windows install dirs).
pub fn nvidia_smi() -> Option<String> {
    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            "nvidia-smi".into(),
            r"C:\Windows\System32\nvidia-smi.exe".into(),
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe".into(),
        ]
    } else {
        vec!["nvidia-smi".into()]
    };
    for c in candidates {
        let ok = Command::new(&c)
            .args(["--query-gpu=name", "--format=csv,noheader"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some(c);
        }
    }
    None
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// One-shot query of utilisation / temperature / memory.
pub fn query(smi: &str) -> Option<GpuSample> {
    let out = Command::new(smi)
        .args([
            "--query-gpu=utilization.gpu,temperature.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?;
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 4 {
        return None;
    }
    Some(GpuSample {
        util: num(parts[0]),
        temp: num(parts[1]),
        mem_used_mb: num(parts[2]),
        mem_total_mb: num(parts[3]),
    })
}

/// `(name, driver_version)` — used once at plugin start.
pub fn name_and_driver(smi: &str) -> Option<(String, String)> {
    let out = Command::new(smi)
        .args(["--query-gpu=name,driver_version", "--format=csv,noheader"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?;
    let (n, d) = line.split_once(',')?;
    Some((n.trim().to_string(), d.trim().to_string()))
}

/// Start GPU load. Preferred: `python + torch.cuda` matmul loop; fallback:
/// `gpu_burn`. Returns `(mode_label, child)`.
pub fn spawn_stress(intensity: u32) -> Result<(String, Child), String> {
    let py_candidates: Vec<&str> = if cfg!(windows) {
        vec!["python", "py"]
    } else {
        vec!["python3", "python"]
    };
    let probe = "import sys, torch; sys.exit(0 if torch.cuda.is_available() else 1)";
    for py in py_candidates {
        let ok = Command::new(py)
            .args(["-c", probe])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            continue;
        }
        // Matrix size and duty cycle follow the requested intensity.
        let n: u32 = 1024 + intensity * 20; // 30% -> 1624, 100% -> 3024
        let duty = (intensity.clamp(10, 100) as f64) / 100.0;
        let script = format!(
            "import time, torch\n\
             n = {n}\n\
             duty = {duty}\n\
             a = torch.randn((n, n), device='cuda')\n\
             b = torch.randn((n, n), device='cuda')\n\
             while True:\n\
             \x20   t0 = time.time()\n\
             \x20   while time.time() - t0 < 0.05:\n\
             \x20       a = a @ b\n\
             \x20       m = a.abs().max()\n\
             \x20       if m > 1e6:\n\
             \x20           a = a / m\n\
             \x20   time.sleep(max(0.0, 0.05 * (1.0 - duty) / duty))\n"
        );
        if let Ok(child) = Command::new(py)
            .args(["-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            return Ok(("python+torch.cuda".to_string(), child));
        }
    }
    for bin in ["gpu_burn", "gpu_burn.exe"] {
        if let Ok(child) = Command::new(bin)
            .arg("3600")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            return Ok(("gpu_burn".to_string(), child));
        }
    }
    Err(
        "GPU stress unavailable (needs python3 + torch.cuda or gpu_burn) — monitoring only"
            .to_string(),
    )
}
