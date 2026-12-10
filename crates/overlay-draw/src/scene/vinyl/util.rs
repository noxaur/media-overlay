//! Small drawing helpers the vinyl scene shares: the SwiftUI idioms (default stroke, blurred strokes)
//! spelled out against `Canvas`, and the paint helpers every scene uses.

use overlay_core::geom::{pt, Point, Rect};

pub use crate::canvas::{fill, stroke};
use crate::canvas::Canvas;
pub use crate::paint::{black, circle, clear_of, conic, gray, lin, radial, white};
use crate::paint::{Affine, Color, LineCap, LineJoin, Paint, Path, Stop, StrokeStyle};

pub fn stroke_cap(c: &mut dyn Canvas, p: &Path, width: f64, cap: LineCap, join: LineJoin, paint: impl Into<Paint>) {
    c.stroke(p, &StrokeStyle { width, cap, join }, &paint.into());
}

pub fn lin_stops(start: Point, end: Point, stops: Vec<Stop>) -> Paint {
    Paint::Linear { start, end, stops }
}

/// `Path(ellipseIn:)` for a rect given as x, y, w, h.
pub fn ellipse(x: f64, y: f64, w: f64, h: f64) -> Path {
    Path::ellipse(Rect::new(x, y, w, h))
}

pub fn offset(p: &Path, dx: f64, dy: f64) -> Path {
    p.transformed(&Affine::translate(dx, dy))
}

/// A closed polygon (`addLines` then `closeSubpath`).
pub fn polygon(pts: &[Point]) -> Path {
    let mut p = Path::polyline(pts);
    p.close();
    p
}

/// A circle ring from `r0` to `r1`, wound so that a non-zero fill leaves the middle empty.
pub fn annulus(cx: f64, cy: f64, r0: f64, r1: f64) -> Path {
    let mut p = Path::circle(pt(cx, cy), r1);
    // Inner circle counter-clockwise.
    p.move_to(pt(cx + r0, cy));
    p.add_arc(pt(cx, cy), r0, 0.0, -std::f64::consts::TAU);
    p.close();
    p
}

/// The outline of a straight stroke of `width`, so it can be blurred as a fill (the canvas blurs fills only).
pub fn line_outline(a: Point, b: Point, width: f64, round: bool) -> Path {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy).max(1e-9);
    let (ux, uy) = (dx / len, dy / len);
    let hw = width / 2.0;
    let (nx, ny) = (-uy * hw, ux * hw);
    if !round {
        return Path::ribbon(&[a, b], |_| hw);
    }
    let th = dy.atan2(dx);
    let mut p = Path::new();
    p.move_to(pt(a.x + nx, a.y + ny));
    p.line_to(pt(b.x + nx, b.y + ny));
    p.add_arc(b, hw, th + std::f64::consts::FRAC_PI_2, th - std::f64::consts::FRAC_PI_2);
    p.line_to(pt(a.x - nx, a.y - ny));
    p.add_arc(a, hw, th - std::f64::consts::FRAC_PI_2, th - 3.0 * std::f64::consts::FRAC_PI_2);
    p.close();
    p
}

/// A quadratic Bézier flattened to points.
pub fn flatten_quad(a: Point, ctrl: Point, b: Point, steps: usize) -> Vec<Point> {
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            pt(u * u * a.x + 2.0 * u * t * ctrl.x + t * t * b.x, u * u * a.y + 2.0 * u * t * ctrl.y + t * t * b.y)
        })
        .collect()
}

/// `fill_blurred` shifted by (`dx`, `dy`).
pub fn blurred(c: &mut dyn Canvas, p: &Path, color: Color, radius: f64, dx: f64, dy: f64) {
    if dx == 0.0 && dy == 0.0 {
        c.fill_blurred(p, color, radius);
    } else {
        c.save();
        c.translate(dx, dy);
        c.fill_blurred(p, color, radius);
        c.restore();
    }
}
