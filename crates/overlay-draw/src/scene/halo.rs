//! Hand-drawn loops around the disc. Their radius is the music: spectrum mapped around the ring,
//! the raw waveform riding on the first stroke, loudness swelling the whole thing.

use std::{cell::Cell, f64::consts::PI, sync::LazyLock};

use overlay_core::geom::{pt, Point};
use overlay_core::tuning::{ENERGY, WEIGHT, WOBBLE};
use overlay_core::{Analyzer, Model};

use crate::paint::{Color, Path};

const SAMPLES: usize = 281;
const WAVE: usize = Analyzer::WAVE_COUNT;

/// The two paths and their working storage are reused between display ticks.
/// Take ownership during the callback so nested draws can use their own pair.
pub(super) fn with_shapes(
    m: &Model,
    center: Point,
    radius: f64,
    draw: impl FnOnce(&[(Path, Color)]),
) {
    thread_local! { static POOL: Cell<Option<Outlines>> = const { Cell::new(None) }; }
    POOL.with(|pool| {
        let mut lines = pool.take().unwrap_or_default();
        lines.update(m, center, radius);
        draw(&lines.shapes);
        pool.set(Some(lines));
    });
}

/// Owned outlines for callers that keep the drawing after this frame.
pub fn halo_shapes(m: &Model, center: Point, radius: f64) -> [(Path, Color); 2] {
    let mut lines = Outlines::default();
    lines.update(m, center, radius);
    lines.shapes
}

struct Outlines {
    shapes: [(Path, Color); 2],
    points: Vec<Point>,
    half_widths: Vec<f64>,
}

impl Default for Outlines {
    fn default() -> Self {
        Self {
            shapes: std::array::from_fn(|_| (Path::new(), Color::BLACK)),
            points: Vec::with_capacity(SAMPLES),
            half_widths: Vec::with_capacity(SAMPLES),
        }
    }
}

impl Outlines {
    fn update(&mut self, m: &Model, center: Point, radius: f64) {
        let ink = if m.dark {
            Color::white(0.93, 1.)
        } else {
            Color::white(0.07, 1.)
        };
        for (k, (path, color)) in self.shapes.iter_mut().enumerate() {
            *color = ink.opacity(if k == 1 { 0.75 } else { 1. });
            compute(
                m,
                k,
                center,
                radius,
                &mut self.points,
                &mut self.half_widths,
            );
            path.set_ribbon(&self.points, |i| self.half_widths[i]);
        }
    }
}

/// Spiral offset, waveform interpolation, envelope and taper at one point along a stroke.
struct Sample {
    spiral: f64,
    wi: usize,
    wf: f32,
    env: f64,
    taper: f64,
}
static PROFILE: LazyLock<Vec<Sample>> = LazyLock::new(|| {
    (0..SAMPLES)
        .map(|i| {
            let u = i as f64 / (SAMPLES - 1) as f64;
            let env = (PI * u).sin();
            let p = u * (WAVE - 1) as f64;
            let wi = (p as usize).min(WAVE - 2);
            Sample {
                spiral: u - 0.5,
                wi,
                wf: (p - wi as f64) as f32,
                env,
                taper: env.max(0.0).powf(0.55),
            }
        })
        .collect()
});

#[derive(Clone, Copy)]
struct Rotation(f64, f64);
impl Rotation {
    #[inline(always)]
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    #[inline(always)]
    fn cis(a: f64) -> Self {
        let (s, c) = a.sin_cos();
        Self(c, s)
    }
}

/// Local expansions of x^1.4 for the mirrored spectrum. Keep the original power
/// function near zero and wherever rounding could affect the band interpolation.
const INTERVALS: usize = 512;
static CURVE: LazyLock<Vec<[f64; 6]>> = LazyLock::new(|| {
    (0..INTERVALS)
        .map(|i| {
            let center = (i as f64 + 0.5) / INTERVALS as f64;
            let mut c = [0.; 6];
            c[0] = center.powf(1.4);
            for j in 1..c.len() {
                c[j] = c[j - 1] * (2.4 - j as f64) / (j as f64 * center);
            }
            c
        })
        .collect()
});

#[inline]
fn spectrum_coordinate(x: f64, curve: &[[f64; 6]]) -> f64 {
    let i = (x * INTERVALS as f64) as usize;
    if (16..INTERVALS).contains(&i) {
        let c = curve[i];
        let d = x - (i as f64 + 0.5) / INTERVALS as f64;
        let y = c[0] + d * (c[1] + d * (c[2] + d * (c[3] + d * (c[4] + d * c[5]))));
        // For x >= 1/32, the sixth-order remainder is bounded by
        // 0.007 * (1/32)^(-4.6) * (1/1024)^6 < 6e-14.
        // Include roundoff, then check both ends give the same f32 weight
        // in the same band, as used by Analyzer::band.
        let last = (Analyzer::BAND_COUNT - 1) as f64;
        let f = (y * last).fract();
        let error = 5e-13 * last;
        if f > error && f < 1.0 - error && (f - error) as f32 == (f + error) as f32 {
            return y;
        }
    }
    x.powf(1.4)
}

fn compute(m: &Model, k: usize, c: Point, r: f64, pts: &mut Vec<Point>, hw: &mut Vec<f64>) {
    let (weight, energy, wobble) = (WEIGHT.get(), ENERGY.get(), WOBBLE.get());
    let t = m.drift_time();
    let kd = k as f64;
    let seed = kd * 1.7 + 0.3;
    let boil = (t * 10.0).floor() / 10.0;
    let (level, onset) = (
        energy * m.analyzer.level as f64,
        energy * m.analyzer.onset as f64,
    );
    let dir = if k == 0 { 1.0 } else { -1.0 };
    let start = seed * 2.3 + dir * t * (0.10 + 0.035 * kd) + 0.3 * (t * 0.37 + seed).sin();
    let sweep = 2.0 * PI * (0.98 + 0.12 * (0.5 + 0.5 * (t * 0.21 + seed * 3.0).sin()));
    let base = r * (1.09 + 0.06 * kd) + r * 0.03 * m.hover_amount.x;
    let squash_x = 1.0 + 0.03 * (seed * 5.0 + t * 0.2).sin();
    let squash_y = 1.0 - 0.025 * (seed * 3.0 + t * 0.17).cos();
    let d = sweep / (SAMPLES - 1) as f64;

    // Amplitudes folded once per stroke.
    let a2 = wobble * r * 0.020;
    let a3 = wobble * r * 0.013;
    let a7 = wobble * r * 0.006;
    let asp = wobble * r * 0.035;
    let aspec = energy * r * (0.13 + 0.03 * kd);
    let awave = if k == 0 { energy * r * 0.12 } else { 0.0 };
    let rconst = base + r * 0.05 * level + r * 0.02 * onset;
    let wconst = weight * (0.9 + 0.9 * level + 0.4 * onset) * 0.5;
    // Phase rotors: sin(h*th + phi) = Im(z^h * cis(phi)), z = cis(th).
    let p2 = Rotation::cis(t * 0.5 + seed);
    let p3 = Rotation::cis(-t * 0.37 + seed * 2.0);
    let p7 = Rotation::cis(boil * 2.7 + seed);
    let p6 = Rotation::cis(t * 2.4 + seed);
    let pw = Rotation::cis(seed + boil);
    // z_i = cis(start + i*d): rotation recurrence, re-seeded every 64 steps to bound drift.
    let step = Rotation::cis(d);
    // Mirror: p = frac((th + 0.12t) / 2pi) is linear in i.
    let inv2pi = 1.0 / (2.0 * PI);
    let p0 = (start + t * 0.12) * inv2pi;
    let dp = d * inv2pi;
    let prof = &PROFILE[..];
    let wave = &m.analyzer.wave;
    // During silence the analyzer can still be decaying. Only skip the
    // nonlinear frequency lookup when every interpolation gives the same value.
    let bands = &m.analyzer.bands;
    let uniform = bands.iter().all(|&v| v == bands[0]);

    let curve = if uniform { &[][..] } else { &CURVE[..] };
    pts.clear();
    hw.clear();
    let mut z = Rotation::cis(start);
    for (i, q) in prof.iter().enumerate() {
        if i & 63 == 0 && i != 0 {
            z = Rotation::cis(start + d * i as f64);
        }
        let z2 = z.mul(z);
        let z3 = z2.mul(z);
        let z6 = z3.mul(z3);
        let z7 = z6.mul(z);
        let s2 = z2.mul(p2).1;
        let s3 = z3.mul(p3).1;
        let s7 = z7.mul(p7).1;
        let s6 = z6.mul(p6).1;
        let sw = z3.mul(pw).1;

        let pp = p0 + dp * i as f64;
        let frac = pp - pp.floor();
        let mirrored = (frac * 2.0 - 1.0).abs();
        let s = if uniform { bands[0] } else { m.analyzer.band(spectrum_coordinate(mirrored, curve)) } as f64;
        let wv = (wave[q.wi] + (wave[q.wi + 1] - wave[q.wi]) * q.wf) as f64;

        let rad = rconst
            + a2 * s2
            + a3 * s3
            + a7 * s7
            + asp * q.spiral
            + aspec * s * s * (0.75 + 0.25 * s6)
            + awave * wv * q.env;
        pts.push(pt(c.x + z.0 * rad * squash_x, c.y + z.1 * rad * squash_y));
        hw.push(wconst * q.taper * (0.8 + 0.2 * sw));
        z = z.mul(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_core::{NullMedia, SilentAudio};
    use std::rc::Rc;

    #[test]
    fn curve_preserves_band_index_and_interpolation_weight() {
        let last = (Analyzer::BAND_COUNT - 1) as f64;
        let lookup = |x: f64| {
            let position = x * last;
            (position as usize, position.fract() as f32)
        };
        let check = |x: f64| {
            assert_eq!(lookup(spectrum_coordinate(x, &CURVE)), lookup(x.powf(1.4)), "x={x}");
        };
        // Includes all interval boundaries, endpoints and the direct-power cutoff.
        for i in 0..=131072 {
            check(i as f64 / 131072.);
        }
        for i in 1..Analyzer::BAND_COUNT - 1 {
            let x = (i as f64 / last).powf(1.0 / 1.4);
            for delta in [-1e-13, 0., 1e-13] {
                check(x + delta);
            }
        }
    }

    #[test]
    fn pooled_outlines_follow_live_inputs_and_survive_nested_draws() {
        let _guard = crate::TUNING_LOCK.lock().unwrap();
        let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
        let c = pt(330., 180.);
        let initial = halo_shapes(&m, c, 84.);
        with_shapes(&m, c, 84., |outer| {
            with_shapes(&m, c, 35., |inner| assert_ne!(inner, outer));
            assert_eq!(outer, initial);
        });
        m.t = 51.4;
        m.dark = !m.dark;
        m.analyzer.bands.fill(0.8);
        m.analyzer.wave.fill(-0.4);
        let current = halo_shapes(&m, c, 84.);
        assert_ne!(initial[0].0, current[0].0);
        with_shapes(&m, c, 84., |paths| {
            assert_eq!(paths, current);
            for (path, _) in paths {
                assert_eq!(path.els.len(), 563);
                assert_eq!(path.els.last(), Some(&crate::PathEl::Close));
            }
        });
    }
}
