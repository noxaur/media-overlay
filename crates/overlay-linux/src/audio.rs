//! Listens to the default output's monitor through PulseAudio or PipeWire, as raw mono float samples: `parec`
//! (PulseAudio and pipewire-pulse) or else `pw-record`. One thread runs the recorder, reads what it records into the
//! ring, and starts one again two seconds after it quits, moving on to the other when one never made a sound.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Once};
use std::thread::Thread;
use std::time::Duration;

use overlay_core::{AudioSource, SampleRing, Trouble};

pub const SAMPLE_RATE: f64 = 48_000.0;

/// How long after a recorder quits the next one starts.
const RESTART_AFTER: Duration = Duration::from_secs(2);

type Recorder = (&'static str, &'static [&'static str]);

pub const CANDIDATES: [Recorder; 2] = [
    ("parec", &["--device=@DEFAULT_MONITOR@", "--format=float32le", "--rate=48000", "--channels=1", "--latency-msec=20"]),
    ("pw-record", &["--raw", "-P", "stream.capture.sink=true", "--format=f32", "--rate=48000", "--channels=1", "-"]),
];

/// Whether a recorder is installed.
pub fn available() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    CANDIDATES.iter().any(|(exe, _)| std::env::split_paths(&path).any(|d| d.join(exe).is_file()))
}

#[derive(Default)]
struct Status {
    /// No recorder would start last time.
    unheard: AtomicBool,
    /// The last recorder quit; cleared once the current one is heard.
    failed: AtomicBool,
    stop: AtomicBool,
    /// The running recorder's process group, or 0.
    pid: AtomicI32,
}

pub struct MonitorAudio {
    ring: Arc<SampleRing>,
    status: Arc<Status>,
    /// The recorder thread, woken from its wait between recorders when this goes.
    thread: Thread,
}

impl MonitorAudio {
    /// Starts listening to the default output's monitor.
    pub fn new() -> Rc<MonitorAudio> {
        MonitorAudio::with(&CANDIDATES)
    }

    /// Listens with the first of `recorders` that starts and is heard.
    pub fn with(recorders: &'static [Recorder]) -> Rc<MonitorAudio> {
        let (ring, status) = (Arc::new(SampleRing::new()), Arc::<Status>::default());
        let (r, s) = (ring.clone(), status.clone());
        let thread = std::thread::spawn(move || listen(recorders, &r, &s)).thread().clone();
        Rc::new(MonitorAudio { ring, status, thread })
    }
}

/// The process groups of the recorders running, ended when we quit.
static RUNNING: Mutex<Vec<i32>> = Mutex::new(Vec::new());

/// Ends a recorder's whole process group, a wrapper's children with it. SIGKILL: recorders have nothing to clean up.
fn kill_group(pid: i32) {
    unsafe { libc::kill(-pid, libc::SIGKILL) };
}

/// Starts a recorder leading a process group of its own, so ending it ends anything it started too (a wrapper's child
/// would hold the output open). The group is ended when we quit; the kernel kills the recorder itself when this thread
/// ends, as it does when we crash.
fn spawn((exe, args): Recorder) -> std::io::Result<std::process::Child> {
    static AT_EXIT: Once = Once::new();
    extern "C" fn end_all() {
        RUNNING.lock().map(|g| g.iter().copied().for_each(kill_group)).ok();
    }
    AT_EXIT.call_once(|| unsafe {
        libc::atexit(end_all);
    });
    let mut command = Command::new(exe);
    command.args(args).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        })
    }
    .spawn()
}

fn listen(recorders: &[Recorder], ring: &SampleRing, status: &Status) {
    let (n, mut first) = (recorders.len(), 0);
    while !status.stop.load(Relaxed) {
        let started = (0..n).map(|k| (first + k) % n).find_map(|i| spawn(recorders[i]).ok().map(|c| (i, c)));
        status.unheard.store(started.is_none(), Relaxed);
        if let Some((i, mut child)) = started {
            let pid = child.id() as i32;
            status.pid.store(pid, Relaxed);
            RUNNING.lock().map(|mut g| g.push(pid)).ok();
            let heard = !status.stop.load(Relaxed) && child.stdout.take().is_some_and(|out| pump(out, ring, || status.failed.store(false, Relaxed)));
            status.pid.store(0, Relaxed);
            kill_group(pid);
            let _ = child.wait();
            RUNNING.lock().map(|mut g| g.retain(|&p| p != pid)).ok();
            // A recorder that ran but never made a sound isn't the right one for this system.
            if !heard {
                first = (i + 1) % n;
            }
            status.failed.store(true, Relaxed);
        }
        // Woken early only by `Drop`, which has set `stop`.
        std::thread::park_timeout(RESTART_AFTER);
    }
}

/// Reads little-endian float32 samples into the ring until the stream ends; `heard` runs with each read. A sample may
/// straddle two reads. True when anything came.
fn pump(mut from: impl Read, ring: &SampleRing, heard: impl Fn()) -> bool {
    let (mut buf, mut have, mut any) = ([0u8; 8192], 0, false);
    loop {
        match from.read(&mut buf[have..]) {
            Ok(0) => return any,
            Ok(n) => {
                (any, have) = (true, have + n);
                heard();
                let whole = have / 4 * 4;
                ring.append_block(buf[..whole].as_chunks::<4>().0.iter().copied().map(f32::from_le_bytes));
                buf.copy_within(whole..have, 0);
                have -= whole;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return any,
        }
    }
}

impl Drop for MonitorAudio {
    fn drop(&mut self) {
        self.status.stop.store(true, Relaxed);
        self.thread.unpark();
        let pid = self.status.pid.load(Relaxed);
        if pid > 0 {
            kill_group(pid);
        }
    }
}

impl AudioSource for MonitorAudio {
    fn sample_rate(&self) -> f64 {
        SAMPLE_RATE
    }

    fn sample_ring(&self) -> Option<&SampleRing> {
        Some(&self.ring)
    }

    fn latest_samples(&self, dst: &mut [f32]) {
        self.ring.latest(dst);
    }

    fn trouble(&self) -> Option<Trouble> {
        (self.status.unheard.load(Relaxed) || self.status.failed.load(Relaxed)).then_some(Trouble::TapFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Hands out its bytes a few at a time, as a pipe might.
    struct Trickle(Vec<u8>);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.0.len()).min(3);
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    #[test]
    fn decodes_floats_that_straddle_reads() {
        let ring = SampleRing::new();
        assert!(pump(Trickle([0.5f32, -0.25, 0.75].iter().flat_map(|v| v.to_le_bytes()).collect()), &ring, || {}));
        let mut out = [0f32; 3];
        ring.latest(&mut out);
        assert_eq!(out, [0.5, -0.25, 0.75]);
        assert!(!pump(Trickle(Vec::new()), &ring, || {}), "nothing came");
    }

    fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    #[test]
    fn listens_to_a_recorder_after_one_that_wont_start() {
        // A stand-in for parec: four float samples, then a grandchild that waits.
        static SCRIPT: &[&str] = &["-c", "printf '\\000\\000\\200\\077\\000\\000\\000\\100\\000\\000\\100\\100\\000\\000\\200\\100'; sleep 30; :"];
        static RECORDERS: [Recorder; 2] = [("/nonexistent/parec", &[]), ("/bin/sh", SCRIPT)];
        let audio = MonitorAudio::with(&RECORDERS);
        let mut out = [0f32; 4];
        assert!(wait_for(|| {
            audio.latest_samples(&mut out);
            out == [1.0, 2.0, 3.0, 4.0]
        }));
        assert_eq!(audio.trouble(), None);
        let status = audio.status.clone();
        drop(audio);
        // The recorder thread ends only once the output closed, so its sleep (holding it open) is gone too.
        assert!(wait_for(|| Arc::strong_count(&status) == 1));
        assert!(RUNNING.lock().unwrap().is_empty());
    }

    #[test]
    fn says_so_when_no_recorder_starts() {
        static NONE: [Recorder; 1] = [("/nonexistent/parec", &[])];
        let audio = MonitorAudio::with(&NONE);
        assert!(wait_for(|| audio.trouble() == Some(Trouble::TapFailed)));
        let mut out = [1f32; 4];
        audio.latest_samples(&mut out);
        assert_eq!((out, audio.sample_rate()), ([0.0; 4], 48_000.0));
    }
}
