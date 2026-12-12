//! The pen the settings are drawn with: the scribble halo's graphite ink on sketchbook paper,
//! with the record's own highlighter yellow as the marker.
//! Outlines wobble a little, start and end don't quite meet, and each shape keeps its own seed
//! so it looks the same every time it's drawn, until something about it changes and it's drawn again.
//!

use std::collections::HashMap;
use std::f64::consts::PI;
use std::hash::Hash;
use std::time::Instant;

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::SplitMix;

use overlay_core::tuning::{self, SPACING, WEIGHT, WOBBLE};
use crate::canvas::{fill, Canvas, Font};
use crate::paint::{Color, FillRule, Paint, Path, StrokeStyle};

/// The same pen draws window chrome, buttons, marker strokes and playback controls.
pub fn stroke(c: &mut dyn Canvas, path: &Path, width: f64, color: Color) {
    c.stroke(path, &StrokeStyle::round(width * WEIGHT.get()), &Paint::Solid(color));
}

/// Excalifont has one weight. A second, slightly offset pass adds ink without
/// changing measured widths or moving the controls as the pen changes.
pub fn lettering(c: &mut dyn Canvas, text: &str, font: &Font, origin: Point, ink: Color) {
    let weight = WEIGHT.get();
    let tilt = 0.008 * WOBBLE.get() * (origin.y * 0.17).sin();
    c.save();
    c.translate(origin.x, origin.y);
    c.rotate(tilt);
    c.draw_text(text, font, pt(0.0, 0.0), ink.opacity(0.75 + weight * 0.25));
    if weight > 1.0 {
        c.draw_text(text, font, pt(0.36 * (weight - 1.0), 0.0), ink.opacity((weight - 1.0) * 0.5));
    }
    c.restore();
}

pub fn marker(c: &mut dyn Canvas, rect: Rect, seed: u64, progress: f64, color: Color) {
    if progress <= 0.001 || rect.width <= 0.0 {
        return;
    }
    c.save();
    c.clip(&Path::rounded_rect(rect, rect.height / 2.0, false), FillRule::NonZero);
    let pts = hatch(rect, SPACING.get(), seed);
    stroke(c, &trimmed(&pts, progress), 2.1, color);
    c.restore();
}

/// The playback scrubber and live sliders share a pencilled track and marker fill.
pub fn track(c: &mut dyn Canvas, rect: Rect, filled: f64, ink: Color, accent: Color, seed: u64) {
    let rail = sketch_box(rect, rect.height / 2.0, seed, 0.5, 1);
    fill(c, &rail, ink.opacity(0.2));
    stroke(c, &rail, 0.85, ink);
    marker(c, Rect::new(rect.x, rect.y, filled, rect.height), seed, 1.0, accent);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub paper: Color,
    pub ink: Color,
    pub faint: Color,
    pub marker: Color,
}

impl Palette {
    pub fn of(dark: bool) -> Palette {
        if dark {
            let ink = Color::hex(0xE9EAE6);
            Palette { paper: Color::hex(0x232427), ink, faint: ink.opacity(0.5), marker: Color::hex(0xF2D21C) }
        } else {
            let ink = Color::hex(0x222326);
            Palette { paper: Color::hex(0xF3F4F1), ink, faint: ink.opacity(0.5), marker: Color::hex(0xF7D80A) }
        }
    }
}

// MARK: font metrics

/// Excalifont's line box (hhea ascent 886, descent 374 per 1000), for laying text out without a canvas.
pub const HAND_ASCENT: f64 = 0.886;
const HAND_LINE: f64 = 1.265;

/// Height of one line of hand-font text, like SwiftUI's `Text`.
pub fn hand_line_height(size: f64) -> f64 {
    HAND_LINE * size
}

/// Baseline of a hand-font line whose box starts at `top`.
pub fn hand_baseline(top: f64, size: f64) -> f64 {
    top + HAND_ASCENT * size
}

// MARK: outlines

/// A rounded rectangle traced by hand, as points along the line.
pub fn outline(rect: Rect, radius: f64, seed: u64, wobble: f64) -> Vec<Point> {
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let w = rect.width - 2.0 * r;
    let h = rect.height - 2.0 * r;
    let arc = PI / 2.0 * r;
    let perimeter = 2.0 * w + 2.0 * h + 4.0 * arc;
    if perimeter <= 1.0 {
        return Vec::new();
    }
    let rr = r.max(0.01);
    let corner = |c: Point, a: f64| pt(c.x + a.cos() * r, c.y + a.sin() * r);

    // Clockwise from the top-left corner's end, in screen coordinates (y down).
    let lengths = [w, arc, h, arc, w, arc, h, arc];
    let at = |i: usize, d: f64| match i {
        0 => pt(rect.min_x() + r + d, rect.min_y()),
        1 => corner(pt(rect.max_x() - r, rect.min_y() + r), -PI / 2.0 + d / rr),
        2 => pt(rect.max_x(), rect.min_y() + r + d),
        3 => corner(pt(rect.max_x() - r, rect.max_y() - r), d / rr),
        4 => pt(rect.max_x() - r - d, rect.max_y()),
        5 => corner(pt(rect.min_x() + r, rect.max_y() - r), PI / 2.0 + d / rr),
        6 => pt(rect.min_x(), rect.max_y() - r - d),
        _ => corner(pt(rect.min_x() + r, rect.min_y() + r), PI + d / rr),
    };
    let point = |s: f64| -> Point {
        let mut s = s.rem_euclid(perimeter);
        for (i, length) in lengths.iter().enumerate() {
            if s <= *length {
                return at(i, s);
            }
            s -= length;
        }
        at(0, 0.0)
    };

    let mut rng = SplitMix::new(seed.wrapping_mul(0x2545_F491_4F6C_DD1D).wrapping_add(7));
    let start = rng.next() * perimeter;
    let overshoot = 0.02 + 0.03 * rng.next();
    let p1 = rng.next() * 6.3;
    let p2 = rng.next() * 6.3;
    let f1 = 2.0 * PI / (90.0 + 60.0 * rng.next());
    let f2 = 2.0 * PI / (31.0 + 20.0 * rng.next());
    let drift = (rng.next() - 0.5) * 2.4;

    let count = 28.max((perimeter / 5.0) as usize);
    let total = perimeter * (1.0 + overshoot);
    let center = rect.center();
    (0..=count)
        .map(|i| {
            let u = i as f64 / count as f64;
            let s = start + total * u;
            let p = point(s);
            // Push along the line from the middle: a steady hand, a little off.
            let (mut dx, mut dy) = (p.x - center.x, p.y - center.y);
            let len = dx.hypot(dy).max(0.001);
            dx /= len;
            dy /= len;
            let off = wobble * (0.65 * (s * f1 + p1).sin() + 0.35 * (s * f2 + p2).sin()) + drift * u.powi(3);
            pt(p.x + dx * off, p.y + dy * off)
        })
        .collect()
}

/// A pen line that's thin at both ends and fuller in the middle, like the halo's strokes.
pub fn tapered(pts: &[Point], width: f64) -> Path {
    if pts.len() <= 2 {
        return Path::polyline(pts);
    }
    let n = (pts.len() - 1) as f64;
    Path::ribbon(pts, |i| width / 2.0 * (PI * (i as f64 / n)).sin().max(0.0).powf(0.5))
}

/// A box drawn twice over, the second pass lighter, the way a pen goes round a shape.
pub fn sketch_box(rect: Rect, radius: f64, seed: u64, wobble: f64, passes: u32) -> Path {
    let wobble = wobble * WOBBLE.get();
    if wobble == 0.0 {
        return Path::rounded_rect(rect, radius, false);
    }
    let mut p = Path::polyline(&outline(rect, radius, seed, wobble));
    if passes > 1 {
        p.add_path(&Path::polyline(&outline(rect.inset(0.6, 0.6), radius, seed.wrapping_add(101), wobble * 0.8)));
    }
    p
}

/// Marker hatching, zig-zagging left to right, as the points of one polyline. `trimmed` colours it in.
pub fn hatch(rect: Rect, spacing: f64, seed: u64) -> Vec<Point> {
    let mut rng = SplitMix::new(seed);
    let lean = rect.height * 0.55;
    let wobble = WOBBLE.get();
    let mut x = rect.min_x() - lean;
    let mut pts = vec![pt(x, rect.max_y() + 1.0)];
    let mut up = true;
    while x < rect.max_x() + lean {
        x += spacing * (1.0 + wobble * (0.4 * rng.next() - 0.2));
        let y = if up { rect.min_y() - 1.0 } else { rect.max_y() + 1.0 };
        pts.push(pt(x + if up { lean } else { 0.0 }, y));
        up = !up;
    }
    pts
}

/// The first `t` (0...1) of a polyline's length, like `Shape.trim(from: 0, to: t)`.
pub fn trimmed(pts: &[Point], t: f64) -> Path {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 || pts.len() < 2 {
        return Path::new();
    }
    let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = total * t;
    let mut p = Path::new();
    p.move_to(pts[0]);
    for w in pts.windows(2) {
        let d = w[0].distance(w[1]);
        if d >= left {
            let k = if d > 0.0 { left / d } else { 0.0 };
            p.line_to(pt(w[0].x + (w[1].x - w[0].x) * k, w[0].y + (w[1].y - w[0].y) * k));
            break;
        }
        p.line_to(w[1]);
        left -= d;
    }
    p
}

/// A short ink line under a heading.
pub fn underline(rect: Rect, seed: u64) -> Path {
    let mut rng = SplitMix::new(seed);
    let lift = rng.next() * 2.0;
    let wobble = WOBBLE.get();
    let count = 40;
    let pts: Vec<Point> = (0..=count)
        .map(|i| {
            let u = i as f64 / count as f64;
            let y = rect.mid_y() + wobble * ((u * PI * 1.3 + 0.4).sin() * 1.6 - lift * u);
            pt(rect.min_x() + rect.width * u, y)
        })
        .collect();
    tapered(&pts, rect.height * WEIGHT.get().sqrt())
}

/// A loop with an arrowhead: put it back how it was.
pub fn reset_glyph(rect: Rect) -> Path {
    let c = rect.center();
    let r = rect.width.min(rect.height) / 2.0;
    let mut p = Path::new();
    let from = -0.35 * PI;
    let to = 1.25 * PI;
    let n = 30;
    let wobble = WOBBLE.get();
    for i in 0..=n {
        let a = from + (to - from) * i as f64 / n as f64;
        let rr = r * (1.0 + wobble * 0.06 * (a * 2.3).sin());
        let q = pt(c.x + a.cos() * rr, c.y - a.sin() * rr);
        if i == 0 {
            p.move_to(q);
        } else {
            p.line_to(q);
        }
    }
    // Head at the start, pointing back along the loop.
    let tip = pt(c.x + from.cos() * r, c.y - from.sin() * r);
    p.move_to(pt(tip.x - r * 0.62, tip.y + r * 0.05));
    p.line_to(tip);
    p.line_to(pt(tip.x - r * 0.08, tip.y - r * 0.62));
    p
}

// MARK: animation

/// SwiftUI's `.easeOut`: the cubic Bézier (0, 0) (0.58, 1) (1, 1).
pub fn ease_out(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let t = (lo + hi) / 2.0;
        let x = 3.0 * (1.0 - t) * t * t * 0.58 + t * t * t;
        if x < u {
            lo = t
        } else {
            hi = t
        }
    }
    let t = (lo + hi) / 2.0;
    3.0 * (1.0 - t) * t * t + t * t * t
}

/// A value easing toward a target over a fixed time (`.animation(.easeOut(duration:))`).
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f64,
    to: f64,
    dur: f64,
    el: f64,
}

impl Tween {
    pub fn new(v: f64) -> Tween {
        Tween { from: v, to: v, dur: 0.0, el: 0.0 }
    }
    pub fn value(&self) -> f64 {
        if self.dur <= 0.0 || self.el >= self.dur {
            self.to
        } else {
            self.from + (self.to - self.from) * ease_out(self.el / self.dur)
        }
    }
    /// Starts easing from wherever it is now.
    pub fn go(&mut self, to: f64, dur: f64) {
        if to == self.to {
            return;
        }
        self.from = self.value();
        self.to = to;
        self.dur = dur;
        self.el = 0.0;
    }
    pub fn step(&mut self, dt: f64) {
        self.el += dt;
    }
    pub fn settled(&self) -> bool {
        self.el >= self.dur
    }
}

/// A damped spring toward a target (`.spring(response:dampingFraction:)`).
#[derive(Clone, Copy, Debug)]
pub struct Spr {
    pub x: f64,
    v: f64,
    pub target: f64,
    spring: rune_motion::Spring,
}

impl Spr {
    pub fn new(x: f64, response: f64, damping: f64) -> Spr {
        Spr { x, v: 0.0, target: x, spring: rune_motion::Spring::from_response(response as f32, damping as f32) }
    }
    pub fn step(&mut self, dt: f64) {
        if self.settled() {
            self.x = self.target;
            self.v = 0.0;
            return;
        }
        let (x, v) = self.spring.sample(self.x as f32, self.v as f32, self.target as f32, dt as f32);
        self.x = x.into();
        self.v = v.into();
    }
    pub fn settled(&self) -> bool {
        (self.x - self.target).abs() < 1e-3 && self.v.abs() < 1e-2
    }
}

/// How far each control is pressed in (0...1), springing: shared by the card and the settings page.
pub struct Presses<K>(HashMap<K, Spr>);

impl<K> Default for Presses<K> {
    fn default() -> Self {
        Presses(HashMap::new())
    }
}

impl<K: Copy + Eq + Hash> Presses<K> {
    /// Lets go of everything, and presses `k` in (if any).
    pub fn press(&mut self, k: Option<K>) {
        for s in self.0.values_mut() {
            s.spring = rune_motion::Spring::from_response(0.2, tuning::damping(0.65) as f32);
            s.target = 0.0;
        }
        if let Some(k) = k {
            self.0.entry(k).or_insert_with(|| Spr::new(0.0, 0.2, tuning::damping(0.65))).target = 1.0;
        }
    }

    pub fn step(&mut self, dt: f64) {
        for s in self.0.values_mut() {
            s.step(dt);
        }
        self.0.retain(|_, s| !(s.settled() && s.target == 0.0));
    }

    pub fn settled(&self) -> bool {
        self.0.values().all(Spr::settled)
    }

    /// How far `k` is pressed in.
    pub fn get(&self, k: &K) -> f64 {
        self.0.get(k).map_or(0.0, |s| s.x)
    }
}

/// Seconds since `last` (at most a tenth, so a stall doesn't leap), and `last` set to now.
pub fn lap(last: &mut Option<Instant>) -> f64 {
    let now = Instant::now();
    last.replace(now).map_or(0.0, |t| now.duration_since(t).as_secs_f64().min(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_is_stable_and_seeded() {
        let r = Rect::new(0.0, 0.0, 100.0, 40.0);
        assert_eq!(outline(r, 10.0, 3, 1.1), outline(r, 10.0, 3, 1.1));
        assert_ne!(outline(r, 10.0, 3, 1.1), outline(r, 10.0, 4, 1.1));
    }

    #[test]
    fn trim_walks_the_line() {
        let pts = [pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0)];
        let p = trimmed(&pts, 0.75);
        assert_eq!(p.els.last(), Some(&crate::paint::PathEl::LineTo(pt(10.0, 5.0))));
        assert!(trimmed(&pts, 0.0).is_empty());
    }

    #[test]
    fn easing_runs_0_to_1() {
        assert!(ease_out(0.0).abs() < 1e-6 && (ease_out(1.0) - 1.0).abs() < 1e-6);
        assert!(ease_out(0.5) > 0.5);
    }

    #[test]
    fn spring_settles() {
        let mut s = Spr::new(0.0, 0.34, 0.72);
        s.target = 1.0;
        for _ in 0..200 {
            s.step(1.0 / 60.0);
        }
        assert!(s.settled() && (s.x - 1.0).abs() < 1e-3);
    }
}
