use crate::audio::AudioSource;

/// Magnitudes of the first N/2 bins of a real N-sample transform, scaled by two.
pub trait Spectrum {
    fn magnitudes(&mut self, input: &[f32], out: &mut [f32]);
}

impl Spectrum for Fft {
    fn magnitudes(&mut self, input: &[f32], out: &mut [f32]) {
        Fft::magnitudes(self, input, out)
    }
}

/// Turns system audio into things a scribble can dance to: log-spaced bands, loudness, bass and a short waveform.
pub struct Analyzer {
    fft: Box<dyn Spectrum>,
    window: Vec<f32>,
    samples: Vec<f32>,
    windowed: Vec<f32>,
    mags: Vec<f32>,
    target_bands: [f32; Self::BAND_COUNT],
    target_wave: [f32; Self::WAVE_COUNT],
    target_level: f32,
    position: Option<usize>,
    valid_samples: usize,
    stalled_for: f64,
    pending: bool,
    fft_credit: f64,
    /// The FFT bin range of each band, for the sample rate in `edges_rate`.
    edges: [(usize, usize); Analyzer::BAND_COUNT],
    edges_rate: f64,

    /// The latest window is exactly zero, or the live source has stopped publishing.
    pub silent: bool,
    pub bands: [f32; Analyzer::BAND_COUNT],
    pub wave: [f32; Analyzer::WAVE_COUNT],
    pub level: f32,
    pub bass: f32,
    /// Spectral flux, spikes on transients. Decays quickly.
    pub onset: f32,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub const BAND_COUNT: usize = 40;
    pub const WAVE_COUNT: usize = 192;
    pub const N: usize = 2048;

    pub fn new() -> Analyzer {
        Self::with_spectrum(None)
    }

    pub fn with_spectrum(spectrum: Option<Box<dyn Spectrum>>) -> Analyzer {
        let n = Self::N;
        // Hann, "denormalized" (periodic): 0.5 * (1 - cos(2πi/n)).
        let window = (0..n).map(|i| (0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos())) as f32).collect();
        Analyzer {
            fft: spectrum.unwrap_or_else(|| Box::new(Fft::new(n))),
            window,
            samples: vec![0.0; n],
            windowed: vec![0.0; n],
            mags: vec![0.0; n / 2],
            target_bands: [0.0; Self::BAND_COUNT],
            target_wave: [0.0; Self::WAVE_COUNT],
            target_level: 0.0,
            position: None,
            valid_samples: Self::N,
            stalled_for: 0.0,
            pending: false,
            fft_credit: 1.0,
            edges: [(1, 2); Self::BAND_COUNT],
            edges_rate: 0.0,
            silent: true,
            bands: [0.0; Self::BAND_COUNT],
            wave: [0.0; Self::WAVE_COUNT],
            level: 0.0,
            bass: 0.0,
            onset: 0.0,
        }
    }

    pub fn update(&mut self, source: &dyn AudioSource, dt: f64) {
        let rate = source.sample_rate();
        if self.read_samples(source, dt) {
            self.stalled_for = 0.0;
            if self.samples.iter().all(|&s| s == 0.0) {
                self.quiet();
            } else {
                self.silent = false;
                self.pending = true;
                // Follow every callback even between spectra (~20 ms of waveform).
                let step = 960 / Self::WAVE_COUNT;
                for (target, chunk) in self.target_wave.iter_mut().zip(self.samples[Self::N - 960..].chunks_exact(step)) {
                    *target = chunk.iter().sum::<f32>() / step as f32;
                }
            }
        }

        // Carry fractional periods at e.g. 144 Hz, but never bank missed transforms.
        // A final callback between deadlines stays pending even if the stream stops.
        if self.fft_credit < 1.0 {
            self.fft_credit += dt * 60.0;
        }
        let mut onset = 0.0;
        if self.fft_credit >= 1.0 - 1e-9 {
            if !self.silent && (self.pending || rate != self.edges_rate) {
                self.fft_credit = if self.fft_credit >= 2.0 { 0.0 } else { (self.fft_credit - 1.0).max(0.0) };
                if self.pending {
                    self.transform();
                    self.pending = false;
                }
                onset = self.update_bands(rate);
            } else {
                self.fft_credit = 1.0;
            }
        }

        self.smooth(dt, onset);
    }

    fn smooth(&mut self, dt: f64, onset: f32) {
        // Preserve the original 60 Hz response, including on frames reusing a spectrum.
        let frames = (dt * 60.0) as f32;
        let blend = |k: f32| 1.0 - (1.0 - k).powf(frames);
        let wave = blend(0.6);
        for (v, target) in self.wave.iter_mut().zip(&self.target_wave) {
            *v += (target - *v) * wave;
        }
        let (attack, release) = (blend(0.55), blend(0.10));
        for (v, target) in self.bands.iter_mut().zip(&self.target_bands) {
            *v += (target - *v) * if target > v { attack } else { release };
        }
        self.level += (self.target_level - self.level) * blend(if self.target_level > self.level { 0.5 } else { 0.08 });
        let bass = self.bands[..5].iter().sum::<f32>() / 5.0;
        self.bass += (bass - self.bass) * blend(if bass > self.bass { 0.6 } else { 0.12 });
        self.onset = onset.max(self.onset - dt as f32 * 4.0);
    }

    fn read_samples(&mut self, source: &dyn AudioSource, dt: f64) -> bool {
        if let Some(ring) = source.sample_ring() {
            let pos = ring.position();
            if self.position == Some(pos) {
                // A stopped monitor or disconnected tap can leave a loud window in the ring.
                self.stalled_for += dt;
                if self.stalled_for >= 0.1 {
                    self.valid_samples = 0;
                    self.quiet();
                }
                false
            } else {
                if let Some(last) = self.position {
                    // Exclude pre-stall samples until a full new window has arrived.
                    self.valid_samples = self.valid_samples.saturating_add(pos.wrapping_sub(last)).min(Self::N);
                }
                ring.latest_at(pos, &mut self.samples);
                self.samples[..Self::N - self.valid_samples].fill(0.0);
                self.position = Some(pos);
                true
            }
        } else {
            // Without a publication counter, compare the window using the FFT scratch space.
            source.latest_samples(&mut self.windowed);
            if self.position.is_none() && self.windowed == self.samples {
                return false;
            }
            self.position = None;
            self.valid_samples = Self::N;
            std::mem::swap(&mut self.samples, &mut self.windowed);
            true
        }
    }

    fn quiet(&mut self) {
        self.silent = true;
        self.pending = false;
        self.target_wave.fill(0.0);
        self.target_bands.fill(0.0);
        self.target_level = 0.0;
    }

    fn transform(&mut self) {
        let n = Self::N;
        let mut sq = 0.0;
        for i in 0..n {
            sq += self.samples[i] * self.samples[i];
            self.windowed[i] = self.samples[i] * self.window[i];
        }
        self.target_level = ((sq / n as f32).sqrt() * 3.2).clamp(0.0, 1.0);
        self.fft.magnitudes(&self.windowed, &mut self.mags);
    }

    fn update_bands(&mut self, rate: f64) -> f32 {
        let n = Self::N;
        if rate != self.edges_rate {
            self.edges_rate = rate;
            let bin_hz = rate as f32 / n as f32;
            let (lo, hi): (f32, f32) = (35.0, 14_000.0);
            let bc = Self::BAND_COUNT as f32;
            let bin = |b: usize| lo * (hi / lo).powf(b as f32 / bc) / bin_hz;
            for (b, e) in self.edges.iter_mut().enumerate() {
                let i0 = (bin(b) as usize).max(1);
                *e = (i0, (i0 + 1).max((n / 2).min(bin(b + 1) as usize)));
            }
        }
        let mut flux: f32 = 0.0;
        let bc = Self::BAND_COUNT as f32;
        for b in 0..Self::BAND_COUNT {
            let (i0, i1) = self.edges[b];
            let peak = self.mags[i0..i1].iter().fold(0f32, |m, &v| m.max(v));
            // Rough normalisation: a full-scale sine peaks at ≈ n/2 (FFT ×n/2, Hann ×0.5, then ×2 below).
            let db = 20.0 * (peak / (n / 2) as f32 + 1e-7).log10();
            // Tilt so highs count about as much as lows.
            let tilt = b as f32 / bc * 14.0;
            let v = ((db + tilt + 62.0) / 54.0).clamp(0.0, 1.0);
            flux += (v - self.target_bands[b]).max(0.0);
            self.target_bands[b] = v;
        }
        (flux / 4.0).min(1.0)
    }

    /// Smoothly interpolated band value, x in 0...1.
    pub fn band(&self, x: f64) -> f32 {
        lerp_table(&self.bands, x)
    }

    pub fn wave_sample(&self, x: f64) -> f32 {
        lerp_table(&self.wave, x)
    }
}

fn lerp_table(t: &[f32], x: f64) -> f32 {
    let p = x.clamp(0.0, 1.0) * (t.len() - 1) as f64;
    let i = p as usize;
    let j = (t.len() - 1).min(i + 1);
    let f = (p - i as f64) as f32;
    t[i] + (t[j] - t[i]) * f
}

/// Iterative radix-2 FFT of a real signal. Magnitudes come out scaled ×2, matching vDSP_fft_zrip,
/// so the band normalisation reads the same as it did on Accelerate.
pub struct Fft {
    size: usize,
    cos_t: Vec<f32>,
    sin_t: Vec<f32>,
    reversed: Vec<usize>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Fft {
    pub fn new(size: usize) -> Fft {
        assert!(size > 1 && size.is_power_of_two(), "FFT size must be a power of two");
        let bits = size.trailing_zeros();
        let tau = 2.0 * std::f64::consts::PI;
        // Store each stage's twiddles together, so the butterfly reads six contiguous slices.
        let indices = (0..bits).flat_map(|stage| {
            let half = 1 << stage;
            (0..half).map(move |k| k * (size / (2 * half)))
        });
        Fft {
            size,
            cos_t: indices.clone().map(|i| (tau * i as f64 / size as f64).cos() as f32).collect(),
            sin_t: indices.map(|i| -(tau * i as f64 / size as f64).sin() as f32).collect(),
            reversed: (0..size / 4)
                .map(|i| {
                    let (mut r, mut x) = (0, i);
                    for _ in 0..bits - 2 {
                        r = (r << 1) | (x & 1);
                        x >>= 1;
                    }
                    r
                })
                .collect(),
            re: vec![0.0; size],
            im: vec![0.0; size],
        }
    }

    /// |X[k]| × 2 for k in 0..size/2.
    pub fn magnitudes(&mut self, input: &[f32], out: &mut [f32]) {
        let size = self.size;
        if size == 2 {
            let sum = input[0] + input[1];
            out[0] = 2.0 * (sum * sum).sqrt();
            return;
        }
        // Start with groups of four real samples in bit-reversed order. Each
        // group shares the same reversed high bits and needs one twiddle.
        let quarter = size / 4;
        let (a, rest) = input[..size].split_at(quarter);
        let (c, rest) = rest.split_at(quarter);
        let (b, d) = rest.split_at(quarter);
        let d = &d[..quarter];
        let (wr, wi) = (self.cos_t[2], self.sin_t[2]);
        let re = self.re.as_chunks_mut::<4>().0;
        let im = self.im.as_chunks_mut::<4>().0;
        for (i, &at) in self.reversed.iter().enumerate() {
            let (ab, cd) = (a[i] + b[i], c[i] + d[i]);
            let (x, y) = (a[i] - b[i], c[i] - d[i]);
            re[at] = [ab + cd, x + y * wr, ab - cd, x - y * wr];
            im[at] = [0.0, y * wi, 0.0, -y * wi];
        }
        if size >= 8 {
            self.stage(8);
        }
        let mut len = 16;
        while len <= size {
            self.stage(len);
            len <<= 1;
        }
        for ((o, re), im) in out[..size / 2].iter_mut().zip(&self.re).zip(&self.im) {
            *o = 2.0 * (re * re + im * im).sqrt();
        }
    }

    #[inline(always)]
    fn stage(&mut self, len: usize) {
        let half = len / 2;
        let wr = &self.cos_t[half - 1..len - 1];
        let wi = &self.sin_t[half - 1..len - 1];
        for (re, im) in self.re.chunks_exact_mut(len).zip(self.im.chunks_exact_mut(len)) {
            let (ar, br) = re.split_at_mut(half);
            let (ai, bi) = im.split_at_mut(half);
            for k in 0..half {
                let tr = br[k] * wr[k] - bi[k] * wi[k];
                let ti = br[k] * wi[k] + bi[k] * wr[k];
                br[k] = ar[k] - tr;
                bi[k] = ai[k] - ti;
                ar[k] += tr;
                ai[k] += ti;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SilentAudio;

    #[test]
    fn fft_matches_naive_dft_scaled_by_two() {
        for n in [2, 4, 8, 16, 64, 256] {
            check_dft(n);
        }
    }

    #[test]
    fn reusing_an_fft_overwrites_the_previous_spectrum() {
        let mut fft = Fft::new(Analyzer::N);
        let mut out = vec![0.; Analyzer::N / 2];
        let mut samples = vec![0.; Analyzer::N];
        for i in [0, 1, 511, 1024, 2047] {
            samples[i] = 1.;
            fft.magnitudes(&samples, &mut out);
            assert!(out.iter().all(|v| (v - 2.).abs() < 1e-5));
            samples[i] = 0.;
            fft.magnitudes(&samples, &mut out);
            assert!(out.iter().all(|v| *v == 0.));
        }
    }

    fn check_dft(n: usize) {
        let input: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f64;
                ((x * 0.37).sin() + 0.5 * (x * 1.9).cos() + 0.1 * (i % 7) as f64) as f32
            })
            .collect();
        let mut out = vec![0f32; n / 2];
        Fft::new(n).magnitudes(&input, &mut out);
        for (k, got) in out.iter().enumerate() {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, v) in input.iter().enumerate() {
                let a = -2.0 * std::f64::consts::PI * (k * j) as f64 / n as f64;
                re += *v as f64 * a.cos();
                im += *v as f64 * a.sin();
            }
            assert!((*got as f64 - 2.0 * (re * re + im * im).sqrt()).abs() < 1e-2, "bin {k}");
        }
    }

    struct Live {
        ring: crate::SampleRing,
        rate: f64,
    }

    impl AudioSource for Live {
        fn sample_rate(&self) -> f64 {
            self.rate
        }
        fn sample_ring(&self) -> Option<&crate::SampleRing> {
            Some(&self.ring)
        }
        fn latest_samples(&self, dst: &mut [f32]) {
            self.ring.latest(dst);
        }
    }

    use std::{cell::Cell, rc::Rc};

    fn live_analyzer() -> (Live, Analyzer, Rc<Cell<usize>>) {
        struct Count(Fft, Rc<Cell<usize>>);
        impl Spectrum for Count {
            fn magnitudes(&mut self, input: &[f32], out: &mut [f32]) {
                self.1.set(self.1.get() + 1);
                self.0.magnitudes(input, out);
            }
        }
        let calls = Rc::new(Cell::new(0));
        let spectrum = Count(Fft::new(Analyzer::N), calls.clone());
        let live = Live { ring: crate::SampleRing::new(), rate: 48_000.0 };
        (live, Analyzer::with_spectrum(Some(Box::new(spectrum))), calls)
    }

    #[test]
    fn spectrum_tracks_audio_and_is_bounded_across_display_rates() {
        for fps in [30, 60, 90, 120, 144, 240] {
            let (live, mut a, calls) = live_analyzer();
            for frame in 0..fps {
                let start = frame * 48_000 / fps;
                let end = (frame + 1) * 48_000 / fps;
                live.ring.append_block((start..end).map(|i| (i as f32 * std::f32::consts::TAU * 2.0 / Analyzer::N as f32).sin() * 0.2));
                a.update(&live, 1.0 / fps as f64);
            }
            assert_eq!(calls.get(), fps.min(60), "{fps} fps");
            assert!(a.bass > 0.6 && a.level > 0.4);
        }
    }

    #[test]
    fn waveform_leads_pending_spectrum_and_flux_only_fires_once() {
        let (mut live, mut a, calls) = live_analyzer();
        let dt = 1.0 / 240.0;
        live.ring.append_block([0.1; Analyzer::N]);
        a.update(&live, dt);
        let first = a.wave[0];
        live.ring.append_block([-0.5; crate::SampleRing::SIZE]);
        a.update(&live, dt);
        assert!(a.wave[0] < first);
        assert_eq!(calls.get(), 1);
        for _ in 0..3 {
            a.update(&live, dt);
        }
        assert_eq!(calls.get(), 2);
        let spike = a.onset;
        assert!(spike > 0.0);
        for _ in 0..4 {
            a.update(&live, dt);
        }
        assert_eq!(calls.get(), 2);
        assert!(a.onset < spike);
        live.rate = 44_100.0;
        a.update(&live, dt);
        assert_eq!(a.edges_rate, live.rate);
        assert_eq!(calls.get(), 2, "rate changes only remap the cached bins");
    }

    #[test]
    fn stopped_callbacks_and_published_zeros_both_clear_and_rearm() {
        let (live, mut a, calls) = live_analyzer();
        let dt = 1.0 / 120.0;
        for zeros in [false, true] {
            live.ring.append_block([0.25; Analyzer::N]);
            a.update(&live, dt);
            assert!(!a.silent && a.onset > 0.0);
            let before = calls.get();
            if zeros {
                live.ring.append_block([0.0; Analyzer::N]);
                a.update(&live, dt);
                assert!(a.silent);
            }
            for _ in 0..240 {
                a.update(&live, dt);
            }
            assert!(a.silent && a.level < 0.001 && a.bass < 0.001 && a.onset == 0.0);
            live.ring.append_block([0.0; 128]);
            a.update(&live, dt);
            assert!(a.silent);
            assert_eq!(calls.get(), before);
        }
    }

    #[test]
    fn release_depends_on_elapsed_time() {
        for fps in [30, 60, 120, 240] {
            let (live, mut a, _) = live_analyzer();
            a.level = 1.0;
            a.bands.fill(1.0);
            a.wave.fill(1.0);
            a.onset = 1.0;
            for _ in 0..fps / 10 {
                a.update(&live, 1.0 / fps as f64);
            }
            assert!((a.level - 0.92f32.powi(6)).abs() < 1e-5);
            assert!((a.bands[0] - 0.90f32.powi(6)).abs() < 1e-5);
            assert!((a.wave[0] - 0.40f32.powi(6)).abs() < 1e-5);
            assert!((a.onset - 0.6).abs() < 1e-5);
        }
    }

    struct Sine;
    impl AudioSource for Sine {
        fn sample_rate(&self) -> f64 {
            48_000.0
        }
        fn latest_samples(&self, dst: &mut [f32]) {
            for (i, d) in dst.iter_mut().enumerate() {
                *d = (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 48_000.0).sin() as f32;
            }
        }
    }

    #[test]
    fn unchanged_windows_without_a_ring_reuse_the_spectrum() {
        let (_, mut a, calls) = live_analyzer();
        for _ in 0..30 {
            a.update(&Sine, 1.0 / 60.0);
        }
        assert_eq!(calls.get(), 1);
        assert!(!a.silent && a.level > 0.9);
        a.update(&SilentAudio, 1.0 / 60.0);
        assert!(a.silent);
        a.update(&Sine, 1.0 / 60.0);
        assert_eq!(calls.get(), 2);
    }

    /// A full-scale sine lands in the top of the band range, silence at the bottom.
    #[test]
    fn analyzer_hears_a_sine() {
        let mut a = Analyzer::new();
        for _ in 0..60 {
            a.update(&Sine, 1.0 / 60.0);
        }
        assert!(a.bands.iter().cloned().fold(0f32, f32::max) > 0.9);
        assert!(a.level > 0.9);

        let mut quiet = Analyzer::new();
        for _ in 0..60 {
            quiet.update(&SilentAudio, 1.0 / 60.0);
        }
        assert_eq!(quiet.bands.iter().cloned().fold(0f32, f32::max), 0.0);
    }
}
