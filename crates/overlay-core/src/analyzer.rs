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
    previous: Vec<f32>,
    /// The FFT bin range of each band, for the sample rate in `edges_rate`.
    edges: [(usize, usize); Analyzer::BAND_COUNT],
    edges_rate: f64,

    /// Exact silence in the last frame's samples (denied audio is all zeros, a quiet track never is).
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
            previous: vec![0.0; Self::BAND_COUNT],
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
        let n = Self::N;
        source.latest_samples(&mut self.samples);

        // Waveform: the most recent ~20 ms, lightly smoothed.
        let span = 960;
        let start = n - span;
        let step = span / Self::WAVE_COUNT;
        for i in 0..Self::WAVE_COUNT {
            let acc: f32 = self.samples[start + i * step..start + i * step + step].iter().sum();
            let v = acc / step as f32;
            self.wave[i] += (v - self.wave[i]) * 0.6;
        }

        self.silent = self.samples.iter().all(|&s| s == 0.0);
        let rms = if self.silent {
            0.0
        } else {
            let mut sq: f32 = 0.0;
            for i in 0..n {
                sq += self.samples[i] * self.samples[i];
                self.windowed[i] = self.samples[i] * self.window[i];
            }
            self.fft.magnitudes(&self.windowed, &mut self.mags);
            (sq / n as f32).sqrt()
        };

        let rate = source.sample_rate();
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
        let frame_scale = (dt * 60.0) as f32;
        let mut flux: f32 = 0.0;
        let bc = Self::BAND_COUNT as f32;
        for b in 0..Self::BAND_COUNT {
            let v = if self.silent {
                0.0 // what the formula below gives for no signal, without the FFT
            } else {
                let (i0, i1) = self.edges[b];
                let peak = self.mags[i0..i1].iter().fold(0f32, |m, &v| m.max(v));
                // Rough normalisation: a full-scale sine peaks at ≈ n/2 (FFT ×n/2, Hann ×0.5, then ×2 below).
                let db = 20.0 * (peak / (n / 2) as f32 + 1e-7).log10();
                // Tilt so highs count about as much as lows.
                let tilt = b as f32 / bc * 14.0;
                ((db + tilt + 62.0) / 54.0).clamp(0.0, 1.0)
            };
            let k: f32 = if v > self.bands[b] { 0.55 } else { 0.10 };
            self.bands[b] += (v - self.bands[b]) * (k * frame_scale).min(1.0);
            flux += (v - self.previous[b]).max(0.0);
            self.previous[b] = v;
        }

        let lv = (rms * 3.2).clamp(0.0, 1.0);
        self.level += (lv - self.level) * ((if lv > self.level { 0.5 } else { 0.08 }) * frame_scale).min(1.0);
        let b = self.bands[..5].iter().sum::<f32>() / 5.0;
        self.bass += (b - self.bass) * ((if b > self.bass { 0.6 } else { 0.12 }) * frame_scale).min(1.0);
        let o = (flux / 4.0).min(1.0);
        self.onset = o.max(self.onset - dt as f32 * 4.0);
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
