//! Small drawing helpers the vinyl scene shares: the SwiftUI idioms (default stroke, inverse clip,
//! blurred strokes) spelled out against `Canvas`.

use overlay_core::geom::{pt, Point, Rect};

use crate::canvas::Canvas;
use crate::paint::{even_stops, Affine, Color, FillRule, LineCap, LineJoin, Paint, Path, Stop, StrokeStyle};

pub fn gray(w: f64) -> Color {
    Color::white(w, 1.0)
}

pub fn black(a: f64) -> Color {
    Color::BLACK.opacity(a)
}

pub fn white(a: f64) -> Color {
    Color::WHITE.opacity(a)
}

/// SwiftUI's `.clear` is transparent black, but the gradients here fade a colour out; fading to the same
/// colour at zero alpha keeps the middle of the ramp from going grey.
pub fn clear_of(c: Color) -> Color {
    Color { a: 0.0, ..c }
}

pub fn fill(c: &mut dyn Canvas, p: &Path, paint: impl Into<Paint>) {
    c.fill(p, FillRule::NonZero, &paint.into());
}

/// `stroke(_, with:, lineWidth:)`: butt caps, miter joins.
pub fn stroke(c: &mut dyn Canvas, p: &Path, width: f64, paint: impl Into<Paint>) {
    c.stroke(p, &StrokeStyle::new(width), &paint.into());
}

pub fn stroke_cap(c: &mut dyn Canvas, p: &Path, width: f64, cap: LineCap, join: LineJoin, paint: impl Into<Paint>) {
    c.stroke(p, &StrokeStyle { width, cap, join, dash: None }, &paint.into());
}

pub fn lin(start: Point, end: Point, colors: &[Color]) -> Paint {
    Paint::Linear { start, end, stops: even_stops(colors) }
}

pub fn lin_stops(start: Point, end: Point, stops: Vec<Stop>) -> Paint {
    Paint::Linear { start, end, stops }
}

pub fn radial(center: Point, end_radius: f64, colors: &[Color]) -> Paint {
    Paint::Radial { center, start_radius: 0.0, end_radius, stops: even_stops(colors) }
}

pub fn conic(center: Point, angle: f64, colors: &[Color]) -> Paint {
    Paint::Conic { center, angle, stops: even_stops(colors) }
}

pub fn circle(cx: f64, cy: f64, r: f64) -> Path {
    Path::circle(pt(cx, cy), r)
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

/// SwiftUI's `clip(to:, options: .inverse)`: everything but `p`.
pub fn clip_inverse(c: &mut dyn Canvas, p: &Path) {
    c.clip_out(p, FillRule::EvenOdd);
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
        return polygon(&[pt(a.x + nx, a.y + ny), pt(b.x + nx, b.y + ny), pt(b.x - nx, b.y - ny), pt(a.x - nx, a.y - ny)]);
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

/// The outline of a polyline stroked `width` wide with butt ends.
pub fn ribbon(pts: &[Point], width: f64) -> Path {
    let hw = width / 2.0;
    let n = pts.len();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i.saturating_sub(1)];
        let b = pts[(i + 1).min(n - 1)];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy).max(1e-9);
        let (nx, ny) = (-dy / len * hw, dx / len * hw);
        left.push(pt(pts[i].x + nx, pts[i].y + ny));
        right.push(pt(pts[i].x - nx, pts[i].y - ny));
    }
    right.reverse();
    left.extend(right);
    polygon(&left)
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
