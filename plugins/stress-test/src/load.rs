//! Stress workers: CPU burners, memory churn, disk write+read loop and an
//! OS-latency probe. Everything shares a `Shared` block and stops on
//! `Shared::stop`.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub struct Shared {
    pub stop: AtomicBool,
    /// Bytes written+read by the disk worker (reset by the poller).
    pub disk_bytes: AtomicU64,
    /// Worst OS latency (µs) seen since the poller last read it.
    pub lat_max_us: AtomicU64,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            disk_bytes: AtomicU64::new(0),
            lat_max_us: AtomicU64::new(0),
        })
    }
}

/// Busy-burn `intensity`% of one CPU per worker thread (duty cycle over a
/// 20 ms window), so 30% is visibly gentler than 100%.
pub fn spawn_cpu(shared: &Arc<Shared>, threads: usize, intensity: u32) -> Vec<JoinHandle<()>> {
    let intensity = intensity.clamp(5, 100);
    let busy = Duration::from_millis(20);
    let idle = Duration::from_millis((20 * (100 - intensity) as u64) / intensity as u64);
    (0..threads)
        .map(|_| {
            let sh = Arc::clone(shared);
            thread::spawn(move || {
                let mut x = 1.000_000_1_f64;
                while !sh.stop.load(Ordering::Relaxed) {
                    let t0 = Instant::now();
                    while t0.elapsed() < busy {
                        for _ in 0..20_000 {
                            x = x * 1.000_000_1 + 0.000_000_3;
                        }
                        std::hint::black_box(x);
                    }
                    if !idle.is_zero() {
                        thread::sleep(idle);
                    }
                }
            })
        })
        .collect()
}

/// Allocate `bytes` and keep rewriting/reading it page by page.
pub fn spawn_mem(shared: &Arc<Shared>, bytes: usize) -> JoinHandle<()> {
    let sh = Arc::clone(shared);
    thread::spawn(move || {
        let mut buf = vec![0u8; bytes];
        let mut round = 1u8;
        while !sh.stop.load(Ordering::Relaxed) {
            // write one byte per page so the kernel must keep the pages resident
            for page in buf.chunks_mut(4096) {
                page[0] = round;
            }
            let mut sum = 0u64;
            for page in buf.chunks(4096) {
                sum = sum.wrapping_add(page[0] as u64);
            }
            std::hint::black_box(sum);
            round = round.wrapping_add(1);
            thread::sleep(Duration::from_millis(20));
        }
    })
}

/// Sequential write + fsync + read over a fixed-size file.
pub fn spawn_disk(
    shared: &Arc<Shared>,
    path: PathBuf,
    size_mb: u64,
) -> Result<JoinHandle<()>, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    const CHUNK: usize = 4 * 1024 * 1024;
    let total = (size_mb.max(16) as usize) * 1024 * 1024;
    let chunks = total / CHUNK;
    let mut f = File::create(&path).map_err(|e| format!("create {}: {e}", path.display()))?;
    f.set_len(total as u64).map_err(|e| e.to_string())?;
    let sh = Arc::clone(shared);
    Ok(thread::spawn(move || {
        let mut buf = vec![0u8; CHUNK];
        let mut back = vec![0u8; CHUNK];
        let mut round = 1u8;
        while !sh.stop.load(Ordering::Relaxed) {
            if f.seek(SeekFrom::Start(0)).is_err() {
                break;
            }
            buf.fill(round);
            for c in 0..chunks {
                if sh.stop.load(Ordering::Relaxed) {
                    break;
                }
                if f.write_all(&buf).is_err() {
                    break;
                }
                sh.disk_bytes.fetch_add(buf.len() as u64, Ordering::Relaxed);
                if c % 4 == 3 {
                    let _ = f.sync_data();
                }
            }
            let _ = f.sync_data();
            if f.seek(SeekFrom::Start(0)).is_err() {
                break;
            }
            for _ in 0..chunks {
                if sh.stop.load(Ordering::Relaxed) {
                    break;
                }
                if f.read_exact(&mut back).is_err() {
                    break;
                }
                sh.disk_bytes
                    .fetch_add(back.len() as u64, Ordering::Relaxed);
                std::hint::black_box(back[0]);
            }
            round = round.wrapping_add(1);
        }
        drop(f);
        let _ = std::fs::remove_file(&path);
    }))
}

/// Measure scheduling + syscall latency while the machine is under load:
/// overshoot of a 5 ms sleep plus the cost of a tiny write syscall (µs).
pub fn spawn_latency(shared: &Arc<Shared>) -> JoinHandle<()> {
    let sh = Arc::clone(shared);
    thread::spawn(move || {
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut sink = OpenOptions::new().write(true).open(null).ok();
        let payload = [0u8; 8];
        while !sh.stop.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            thread::sleep(Duration::from_millis(5));
            let over = t0.elapsed().saturating_sub(Duration::from_millis(5));
            let mut lat_us = over.as_micros() as u64;
            if let Some(f) = sink.as_mut() {
                let t1 = Instant::now();
                let _ = f.write_all(&payload);
                lat_us = lat_us.max(t1.elapsed().as_micros() as u64);
            }
            sh.lat_max_us.fetch_max(lat_us, Ordering::Relaxed);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_start_and_stop_cleanly() {
        let sh = Shared::new();
        let mut handles = spawn_cpu(&sh, 2, 20);
        handles.push(spawn_mem(&sh, 4 * 1024 * 1024));
        let probe =
            std::env::temp_dir().join(format!("rbt-stress-test-{}.bin", std::process::id()));
        handles.push(spawn_disk(&sh, probe.clone(), 16).unwrap());
        handles.push(spawn_latency(&sh));
        thread::sleep(Duration::from_millis(300));
        let disk = sh.disk_bytes.load(Ordering::Relaxed);
        let lat = sh.lat_max_us.load(Ordering::Relaxed);
        sh.stop.store(true, Ordering::Relaxed);
        for h in handles {
            h.join().unwrap();
        }
        assert!(disk > 0, "disk worker moved no bytes");
        assert!(lat < 1_000_000);
        assert!(
            !probe.exists(),
            "disk worker must delete its temp file on stop"
        );
    }
}
