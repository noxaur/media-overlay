use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Everything the computer plays, as mono samples, so the scribble can move with the music.
/// macOS: a Core Audio process tap. Linux: the PipeWire/PulseAudio monitor of the default output.
pub trait AudioSource {
    /// Optional platform transform, created once on the frame thread.
    fn spectrum(&self) -> Option<Box<dyn crate::analyzer::Spectrum>> {
        None
    }

    fn sample_rate(&self) -> f64;
    /// Live sources expose their ring so analysis can skip unchanged callbacks.
    fn sample_ring(&self) -> Option<&SampleRing> {
        None
    }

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
    published: AtomicUsize,
}

impl SampleRing {
    pub const SIZE: usize = 8192;

    pub fn new() -> SampleRing {
        SampleRing {
            buffer: (0..Self::SIZE).map(|_| AtomicU32::new(0)).collect(),
            published: AtomicUsize::new(0),
        }
    }

    /// Called from the audio thread only.
    #[inline(always)]
    pub fn append(&self, sample: f32) {
        self.append_block(std::iter::once(sample));
    }

    /// Publish one audio callback as a unit, without allocating or synchronizing per sample.
    pub fn append_block(&self, samples: impl IntoIterator<Item = f32>) {
        let mut w = self.published.load(Ordering::Relaxed);
        for sample in samples {
            self.buffer[w & (Self::SIZE - 1)].store(sample.to_bits(), Ordering::Relaxed);
            w = w.wrapping_add(1);
        }
        self.published.store(w, Ordering::Release);
    }

    /// Wrapping sample count, distinct even after a full lap of the ring.
    pub(crate) fn position(&self) -> usize {
        self.published.load(Ordering::Acquire)
    }

    pub fn latest(&self, dst: &mut [f32]) {
        self.latest_at(self.position(), dst);
    }

    pub(crate) fn latest_at(&self, position: usize, dst: &mut [f32]) {
        let w = position & (Self::SIZE - 1);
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
    fn blocks_wrap_and_mix_with_single_samples() {
        let r = SampleRing::new();
        r.append_block((0..SampleRing::SIZE - 2).map(|i| i as f32));
        r.append_block([1., 2., 3., 4.]);
        r.append_block([]);
        r.append(5.);
        let mut out = [0.; 6];
        r.latest(&mut out);
        assert_eq!(out, [(SampleRing::SIZE - 3) as f32, 1., 2., 3., 4., 5.]);
    }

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
