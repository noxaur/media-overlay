use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Everything the computer plays, as mono samples, so the scribble can move with the music.
/// macOS: a Core Audio process tap. Linux: the PipeWire/PulseAudio monitor of the default output.
pub trait AudioSource {
    fn sample_rate(&self) -> f64;
    /// Fills `dst` with the most recent `dst.len()` samples (mono).
    fn latest_samples(&self, dst: &mut [f32]);

    /// What is wrong with listening right now, when the adapter knows.
    fn trouble(&self) -> Option<crate::Trouble> {
        None
    }

    /// Whether the system can withhold the audio by delivering silence (macOS does, until System Audio
    /// Recording is allowed): then exact silence while a track plays means the app can't hear.
    fn silence_may_mean_deaf(&self) -> bool {
        false
    }
}

/// A lock-free ring of the latest mono samples: one writer (the audio thread), one reader (the frame loop).
/// A torn read only shows up as one frame of slightly wrong scribble, so there is no lock.
pub struct SampleRing {
    buffer: Box<[AtomicU32]>,
    write_index: AtomicUsize,
}

impl SampleRing {
    pub const SIZE: usize = 8192;

    pub fn new() -> SampleRing {
        SampleRing {
            buffer: (0..Self::SIZE).map(|_| AtomicU32::new(0)).collect(),
            write_index: AtomicUsize::new(0),
        }
    }

    /// Called from the audio thread only.
    #[inline(always)]
    pub fn append(&self, sample: f32) {
        let w = self.write_index.load(Ordering::Relaxed);
        self.buffer[w].store(sample.to_bits(), Ordering::Relaxed);
        self.write_index.store((w + 1) & (Self::SIZE - 1), Ordering::Release);
    }

    pub fn latest(&self, dst: &mut [f32]) {
        let w = self.write_index.load(Ordering::Acquire);
        let count = dst.len().min(Self::SIZE);
        for (i, d) in dst.iter_mut().enumerate().take(count) {
            let idx = (w + Self::SIZE * 2 - count + i) & (Self::SIZE - 1);
            *d = f32::from_bits(self.buffer[idx].load(Ordering::Relaxed));
        }
    }
}

impl Default for SampleRing {
    fn default() -> Self {
        SampleRing::new()
    }
}

/// Silence: used when the platform can't listen, and for rendering the app icon.
#[derive(Default)]
pub struct SilentAudio;

impl AudioSource for SilentAudio {
    fn sample_rate(&self) -> f64 {
        48_000.0
    }
    fn latest_samples(&self, dst: &mut [f32]) {
        dst.fill(0.0)
    }
}

/// The system's output volume, for a volume knob. None `level` when the output device has no volume control.
pub trait OutputVolume {
    /// 0…1.
    fn level(&self) -> Option<f64>;
    fn set(&self, level: f64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_returns_latest_in_order() {
        let r = SampleRing::new();
        for i in 0..10_000 {
            r.append(i as f32);
        }
        let mut out = [0f32; 4];
        r.latest(&mut out);
        assert_eq!(out, [9996.0, 9997.0, 9998.0, 9999.0]);
    }
}
