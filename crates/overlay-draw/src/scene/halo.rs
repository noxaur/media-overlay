//! Hand-drawn loops around the disc. Their radius is the music: spectrum mapped around the ring,
//! the raw waveform riding on the first stroke, loudness swelling the whole thing.

use std::f64::consts::PI;

use overlay_core::geom::{pt, Point};
use overlay_core::Model;

use crate::canvas::Canvas;
use crate::paint::{Color, FillRule, Paint, Path};

/// Draws both strokes round `center`; `radius` is the disc's.
pub fn draw_halo(c: &mut dyn Canvas, m: &Model, center: Point, radius: f64) {
    for (path, color) in halo_shapes(m, center, radius) {
        c.fill(&path, FillRule::NonZero, &Paint::Solid(color));
    }
}

/// Both strokes round `center` as filled outlines, back to front; `radius` is the disc's.
pub fn halo_shapes(m: &Model, center: Point, radius: f64) -> [(Path, Color); 2] {
    let ink = if m.dark { Color::white(0.93, 1.0) } else { Color::white(0.07, 1.0) };
    [0, 1].map(|k| (stroke(m, k, center, radius), ink.opacity(if k == 1 { 0.75 } else { 1.0 })))
}

fn stroke(m: &Model, k: usize, c: Point, r: f64) -> Path {
    let a = &m.analyzer;
    let t = m.t;
    let kd = k as f64;
    let seed = kd * 1.7 + 0.3;
    let boil = (t * 10.0).floor() / 10.0; // drawn-on-paper jitter, 10 fps
    let (level, onset) = (a.level as f64, a.onset as f64);
    let dir = if k.is_multiple_of(2) { 1.0 } else { -1.0 };
    let start = seed * 2.3 + dir * t * (0.10 + 0.035 * kd) + 0.3 * (t * 0.37 + seed).sin();
    let sweep = 2.0 * PI * (0.98 + 0.12 * (0.5 + 0.5 * (t * 0.21 + seed * 3.0).sin()));
    let base = r * (1.09 + 0.06 * kd) + r * 0.03 * m.hover_amount.x;
    let squash_x = 1.0 + 0.03 * (seed * 5.0 + t * 0.2).sin();
    let squash_y = 1.0 - 0.025 * (seed * 3.0 + t * 0.17).cos();
    let count = 280;

    let mut pts = Vec::with_capacity(count + 1);
    let mut widths = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let u = i as f64 / count as f64;
        let th = start + sweep * u;
        let mut rad = base;
        rad += r * 0.020 * (2.0 * th + t * 0.5 + seed).sin();
        rad += r * 0.013 * (3.0 * th - t * 0.37 + seed * 2.0).sin();
        rad += r * 0.006 * (7.0 * th + boil * 2.7 + seed).sin();
        rad += r * 0.035 * (u - 0.5); // spiral a little outward, like a pen going round twice

        // Spectrum around the ring, mirrored so lows sit on one side and highs wrap to meet.
        let mut p = ((th + t * 0.12) / (2.0 * PI)) % 1.0;
        if p < 0.0 {
            p += 1.0;
        }
        let mirrored = (p * 2.0 - 1.0).abs();
        let s = a.band(mirrored.powf(1.4)) as f64;
        rad += r * (0.13 + 0.03 * kd) * s * s * (0.75 + 0.25 * (th * 6.0 + t * 2.4 + seed).sin());
        // Waveform on the first stroke, faded at its ends.
        if k == 0 {
            let env = (PI * u).sin();
            rad += r * 0.12 * a.wave_sample(u) as f64 * env;
        }
        rad += r * 0.05 * level + r * 0.02 * onset;

        pts.push(pt(c.x + th.cos() * rad * squash_x, c.y + th.sin() * rad * squash_y));
        let taper = (PI * u).sin().max(0.0).powf(0.55);
        widths.push((0.9 + 0.9 * level + 0.4 * onset) * taper * (0.8 + 0.2 * (th * 3.0 + seed + boil).sin()));
    }

    let (mut left, mut right) = (Vec::with_capacity(count + 1), Vec::with_capacity(count + 1));
    for i in 0..=count {
        let (a, b) = (pts[i.saturating_sub(1)], pts[(i + 1).min(count)]);
        let (mut nx, mut ny) = (-(b.y - a.y), b.x - a.x);
        let len = nx.hypot(ny).max(0.0001);
        nx /= len;
        ny /= len;
        let w = widths[i] / 2.0;
        left.push(pt(pts[i].x + nx * w, pts[i].y + ny * w));
        right.push(pt(pts[i].x - nx * w, pts[i].y - ny * w));
    }
    let mut path = Path::new();
    path.add_lines(&left);
    for q in right.iter().rev() {
        path.line_to(*q);
    }
    path.close();
    path
}
