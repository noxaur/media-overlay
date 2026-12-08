// The 6.28s are the Swift seeds and coefficients, kept exact so the drawing matches; they are not τ.
#![allow(clippy::approx_constant)]
//! Fixed teak grain along the body: long gently wandering lines, a few lighter streaks.

use std::sync::OnceLock;

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::turntable as t;
use overlay_core::SplitMix;

use super::util::ribbon;
use crate::paint::Path;

pub struct Line {
    pub path: Path,
    /// The same line as a closed outline, for drawing it blurred.
    pub outline: Path,
    pub width: f64,
    pub alpha: f64,
    pub light: bool,
}

pub struct WoodGrain {
    /// Open pores: short dark flecks running with the grain.
    pub pores: Path,
    /// Broad, soft streaks of darker and lighter wood under the fine grain: the figure of the board.
    pub figure: Vec<Line>,
    pub lines: Vec<Line>,
}

pub fn wood() -> &'static WoodGrain {
    static WOOD: OnceLock<WoodGrain> = OnceLock::new();
    WOOD.get_or_init(build)
}

fn line(points: Vec<Point>, width: f64, alpha: f64, light: bool) -> Line {
    Line { path: Path::polyline(&points), outline: ribbon(&points, width), width, alpha, light }
}

fn build() -> WoodGrain {
    let mut rng = SplitMix::new(99);
    let mut pores = Path::new();
    for _ in 0..45 {
        let x = t::BODY_START + rng.next() * (t::BODY_END - t::BODY_START);
        let y = -t::BODY_OUTER + rng.next() * t::BODY_THICKNESS;
        let len = 1.2 + rng.next() * 2.4;
        let w = 0.15 + 0.2 * rng.next();
        pores.add_rounded_rect(Rect::new(x, y, len, w), w / 2.0, false);
    }

    let mut rng = SplitMix::new(4242);
    let (x0, x1) = (t::BODY_START - 4.0, t::BODY_END + 4.0);
    let (top, bottom) = (-t::BODY_OUTER, -t::BODY_INNER);
    let mut figure = Vec::new();
    for i in 0..9 {
        let y0 = top + (bottom - top) * rng.next();
        let amp = 1.5 + 3.0 * rng.next();
        let f = 0.015 + 0.02 * rng.next();
        let ph = rng.next() * 6.28;
        let mut x = x0;
        let mut pts = vec![pt(x, y0 + amp * (x * f + ph).sin())];
        while x < x1 {
            x += 6.0;
            pts.push(pt(x, y0 + amp * (x * f + ph).sin()));
        }
        let width = 2.5 + 5.0 * rng.next();
        let alpha = 0.05 + 0.08 * rng.next();
        figure.push(line(pts, width, alpha, i % 3 == 0));
    }

    let mut rng = SplitMix::new(1234);
    let (top, bottom) = (-t::BODY_OUTER - 4.0, -t::BODY_INNER + 4.0);
    let mut lines = Vec::new();
    for i in 0..58 {
        let y0 = top + (bottom - top) * rng.next();
        let amp = 0.6 + 2.2 * rng.next();
        let f1 = 0.012 + 0.02 * rng.next();
        let f2 = 0.05 + 0.05 * rng.next();
        let p1 = rng.next() * 6.28;
        let p2 = rng.next() * 6.28;
        let drift = (rng.next() - 0.5) * 0.05;
        let mut x = x0;
        let mut pts = vec![pt(x, y0 + amp * (x * f1 + p1).sin())];
        while x < x1 {
            x += 5.0;
            pts.push(pt(x, y0 + amp * (x * f1 + p1).sin() + 0.35 * amp * (x * f2 + p2).sin() + drift * (x - x0)));
        }
        let light = i % 7 == 3;
        let width = if light { 1.6 + rng.next() } else { 0.4 + 1.1 * rng.next() };
        let alpha = if light { 0.14 } else { 0.07 + 0.2 * rng.next() };
        lines.push(line(pts, width, alpha, light));
    }
    WoodGrain { pores, figure, lines }
}
