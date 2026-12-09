//! Listens to the default output's monitor through PipeWire or PulseAudio, as raw mono float samples.
//! Tries `parec` (PulseAudio and pipewire-pulse) first, then `pw-record`. `live.rs` starts the recorder.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use overlay_core::{AudioSource, SampleRing, Trouble};

use crate::process::StreamingProcess;

pub const SAMPLE_RATE: f64 = 48_000.0;

pub const CANDIDATES: [(&str, &[&str]); 2] = [
    ("parec", &["--device=@DEFAULT_MONITOR@", "--format=float32le", "--rate=48000", "--channels=1", "--latency-msec=20"]),
    ("pw-record", &["--raw", "-P", "stream.capture.sink=true", "--format=f32", "--rate=48000", "--channels=1", "-"]),
];

pub struct MonitorAudio {
    pub(crate) ring: Arc<SampleRing>,
    pub(crate) recorder: RefCell<Option<StreamingProcess>>,
    /// The command that is listening, for diagnostics.
    pub(crate) backend: RefCell<Option<String>>,
    /// Which candidate to try first; moves on when one runs but never delivers audio.
    pub(crate) first: Cell<usize>,
    /// No recorder could be started last time listening began.
    pub(crate) unheard: Cell<bool>,
    /// The last recorder quit without a sound; cleared once the current one is heard.
    pub(crate) failed: Cell<bool>,
    /// Whether the current recorder has delivered anything (set on its reader thread).
    pub(crate) heard: RefCell<Option<Arc<std::sync::atomic::AtomicBool>>>,
}

impl MonitorAudio {
    /// One that never starts a recorder: for tests.
    pub fn idle() -> Rc<MonitorAudio> {
        Rc::new(MonitorAudio {
            ring: Arc::new(SampleRing::new()),
            recorder: RefCell::new(None),
            backend: RefCell::new(None),
            first: Cell::new(0),
            unheard: Cell::new(false),
            failed: Cell::new(false),
            heard: RefCell::new(None),
        })
    }

    pub fn backend(&self) -> Option<String> {
        self.backend.borrow().clone()
    }

    pub fn ring(&self) -> &Arc<SampleRing> {
        &self.ring
    }
}

impl AudioSource for MonitorAudio {
    fn sample_rate(&self) -> f64 {
        SAMPLE_RATE
    }

    fn latest_samples(&self, dst: &mut [f32]) {
        self.ring.latest(dst);
    }

    fn trouble(&self) -> Option<Trouble> {
        if self.failed.get() {
            let heard = self.heard.borrow().as_ref().is_some_and(|h| h.load(std::sync::atomic::Ordering::Relaxed));
            if heard {
                self.failed.set(false);
            }
        }
        (self.unheard.get() || self.failed.get()).then_some(Trouble::TapFailed)
    }
}

/// Little-endian float32 bytes into the ring.
pub fn decode(bytes: &[u8], ring: &SampleRing) {
    for s in bytes.as_chunks::<4>().0.iter() {
        ring.append(f32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    }
}

/// Keeps the bytes of a sample that straddles two reads.
#[derive(Default)]
pub struct Decoder {
    leftover: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, d: &[u8], ring: &SampleRing) {
        self.leftover.extend_from_slice(d);
        let whole = self.leftover.len() / 4 * 4;
        decode(&self.leftover[..whole], ring);
        self.leftover.drain(..whole);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(vs: &[f32]) -> Vec<u8> {
        vs.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn decodes_little_endian_floats() {
        let ring = SampleRing::new();
        decode(&bytes(&[0.25, -0.5, 1.0]), &ring);
        let mut out = [0f32; 3];
        ring.latest(&mut out);
        assert_eq!(out, [0.25, -0.5, 1.0]);
    }

    #[test]
    fn samples_can_straddle_reads() {
        let ring = SampleRing::new();
        let all = bytes(&[0.5, -0.25, 0.75]);
        let mut d = Decoder::default();
        d.push(&all[..6], &ring);
        d.push(&all[6..7], &ring);
        d.push(&all[7..], &ring);
        let mut out = [0f32; 3];
        ring.latest(&mut out);
        assert_eq!(out, [0.5, -0.25, 0.75]);
    }

    #[test]
    fn idle_source_reads_silence() {
        let a = MonitorAudio::idle();
        let mut out = [1f32; 4];
        a.latest_samples(&mut out);
        assert_eq!(out, [0.0; 4]);
        assert_eq!(a.sample_rate(), 48_000.0);
    }
}
