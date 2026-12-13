//! Local, cumulative snapshots. Keep the last complete line even if the app is killed.
use std::cell::Cell;
use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::{device::Gpu, Renderer};

#[derive(Default)]
pub(crate) struct Allocations {
    live: Cell<u64>,
    peak: Cell<u64>,
}

impl Allocations {
    pub fn add(&self, bytes: u64) {
        self.live.set(self.live.get() + bytes);
        self.peak.set(self.peak.get().max(self.live.get()));
    }

    pub fn remove(&self, bytes: u64) {
        self.live.set(self.live.get() - bytes);
    }
}

// CPU seconds across all threads and process peak resident bytes.
fn usage() -> Option<(f64, u64)> {
    let mut u = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes the output on success.
    let u = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, u.as_mut_ptr()) != 0 {
            return None;
        }
        u.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 * 1e-6;
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    Some((
        seconds(u.ru_utime) + seconds(u.ru_stime),
        u.ru_maxrss as u64 * unit,
    ))
}

pub(crate) struct Run {
    gpu: Rc<Gpu>,
    file: Option<File>,
    meta: Value,
    start: Instant,
    last: Option<Instant>,
    cpu: Option<f64>,
    batches: u64,
    submitted: u64,
    completed: u64,
    completion_ms: f64,
    bench: bool,
}

impl Renderer {
    /// Called by the desktop adapters, so tests and other renderer clients stay quiet.
    pub fn record_dev_run(&mut self) {
        let enabled = std::env::var("MO_PERF").map_or(cfg!(debug_assertions), |v| v != "0");
        if enabled {
            match Run::new(&self.gpu, "app", false) {
                Ok(run) => self.perf = Some(run),
                Err(e) => eprintln!("media-overlay: cannot record performance: {e}"),
            }
        }
    }

    /// Start after warm-up. No file writes during the timed loop.
    pub fn start_benchmark(&mut self, name: &str) -> io::Result<()> {
        self.perf = Some(Run::new(&self.gpu, name, true)?);
        Ok(())
    }

    pub fn finish_benchmark(&mut self, times_ms: &mut [f64], scale: f64) -> io::Result<Value> {
        let mut run = self.perf.take().expect("start the benchmark first");
        let mut report = run.snapshot();
        report["scale"] = json!(scale);
        report["frame_ms"] = distribution(times_ms);
        run.write(&report)?;
        Ok(report)
    }
}

fn distribution(times: &mut [f64]) -> Value {
    if times.is_empty() {
        return Value::Null;
    }
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
    json!({"mean": times.iter().sum::<f64>() / times.len() as f64,
           "p50": percentile(50usize), "p95": percentile(95), "p99": percentile(99)})
}

impl Run {
    fn new(gpu: &Rc<Gpu>, name: &str, bench: bool) -> io::Result<Self> {
        let dir = std::env::var_os("MO_PERF_DIR")
            .map_or_else(|| PathBuf::from("target/perf"), PathBuf::from);
        std::fs::create_dir_all(&dir)?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let filename = format!("{}-{}.jsonl", timestamp.as_nanos(), std::process::id());
        let path = dir.join(&filename);
        let file = File::create_new(&path)?;
        eprintln!("Performance: {}", path.display());
        let meta = json!({
            "version": 1, "filename": filename, "run": name, "started_ms": timestamp.as_millis(),
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "gpu": gpu.name,
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "revision": std::env::var("MO_PERF_REV").ok(),
        });
        Ok(Self {
            gpu: gpu.clone(),
            file: Some(file),
            meta,
            cpu: usage().map(|u| u.0),
            start: Instant::now(),
            last: None,
            batches: 0,
            submitted: 0,
            completed: 0,
            completion_ms: 0.0,
            bench,
        })
    }

    pub fn batch(&mut self, submitted: bool) {
        self.batches += 1;
        self.submitted += u64::from(submitted);
        if !submitted {
            self.checkpoint();
        }
    }

    pub fn completed(&mut self, ms: f64) {
        self.completed += 1;
        self.completion_ms += ms;
        self.checkpoint();
    }

    fn checkpoint(&mut self) {
        if !self.bench
            && self.file.is_some()
            && self.last.is_none_or(|t| t.elapsed().as_secs() >= 2)
        {
            self.save();
        }
    }

    fn snapshot(&self) -> Value {
        let elapsed = self.start.elapsed().as_secs_f64();
        let usage = usage();
        let mut row = self.meta.clone();
        let mut metrics = json!({
            "elapsed_s": elapsed, "batches": self.batches, "submitted": self.submitted,
            "completed": self.completed, "completed_per_s": self.completed as f64 / elapsed,
            "completion_ms": (self.completed > 0).then(|| self.completion_ms / self.completed as f64),
            "cpu_pct": self.cpu.zip(usage).map(|(start, (end, _))| (end-start)*100.0/elapsed),
            "peak_rss_bytes": usage.map(|u| u.1),
            "vulkan_bytes": self.gpu.allocations.live.get(),
            "peak_vulkan_bytes": self.gpu.allocations.peak.get(),
        });
        row.as_object_mut()
            .unwrap()
            .append(metrics.as_object_mut().unwrap());
        row
    }

    fn write(&mut self, row: &Value) -> io::Result<()> {
        writeln!(self.file.as_mut().unwrap(), "{row}")
    }

    fn save(&mut self) {
        if let Err(e) = self.write(&self.snapshot()) {
            eprintln!("media-overlay: stopping performance recording: {e}");
            self.file = None;
        }
        self.last = Some(Instant::now());
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.bench && self.file.is_some() && !std::thread::panicking() {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        assert_eq!(
            distribution(&mut [3., 1., 4., 2.]),
            json!({"mean":2.5,"p50":2.0,"p95":4.0,"p99":4.0})
        );
        assert_eq!(distribution(&mut [5.])["p95"], 5.);
        assert!(distribution(&mut []).is_null());
    }

    #[test]
    fn peak_survives_release() {
        let a = Allocations::default();
        a.add(20);
        a.add(10);
        a.remove(20);
        a.add(5);
        assert_eq!((a.live.get(), a.peak.get()), (15, 30));
    }
}
