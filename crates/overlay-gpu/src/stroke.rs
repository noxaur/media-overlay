//! Strokes as fills: each polyline becomes the outline of the band around it, with joins and caps.
//!
//! Strokes are built in the path's own space (so a squashed transform squashes the pen too, as in Core
//! Graphics), then filled with the nonzero rule. An open line becomes one closed outline (one side forward,
//! the cap, the other side back, the other cap); a closed one becomes two loops going opposite ways.
//! On the inside of a turn the outline simply passes through the corner point; the small overlap that makes
//! is covered by the nonzero rule.

use overlay_core::geom::{pt, Point};
use overlay_draw::{LineCap, LineJoin, StrokeStyle};

use crate::flatten::Poly;

/// Core Graphics' default miter limit.
const MITER_LIMIT: f64 = 10.0;

/// The outline of `polys` stroked with `style`. `tol` is how far a round join or cap may stray from a true arc.
pub fn stroke(polys: &[Poly], style: &StrokeStyle, tol: f64) -> Vec<Poly> {
    let hw = style.width.abs() / 2.0;
    if hw <= 0.0 || !hw.is_finite() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let dashed;
    let polys = match &style.dash {
        Some((lengths, phase)) if lengths.iter().any(|l| *l > 0.0) && lengths.iter().all(|l| *l >= 0.0) => {
            dashed = dash(polys, lengths, *phase);
            &dashed[..]
        }
        _ => polys,
    };
    let s = Stroker { hw, cap: style.cap, join: style.join, tol: tol.max(1e-4) };
    for p in polys {
        s.poly(p, &mut out);
    }
    out
}

struct Stroker {
    hw: f64,
    cap: LineCap,
    join: LineJoin,
    tol: f64,
}

impl Stroker {
    fn poly(&self, p: &Poly, out: &mut Vec<Poly>) {
        let mut pts: Vec<Point> = Vec::with_capacity(p.pts.len() + 1);
        for &q in &p.pts {
            if pts.last().is_none_or(|l: &Point| (l.x - q.x).abs() > 1e-9 || (l.y - q.y).abs() > 1e-9) {
                pts.push(q);
            }
        }
        let mut closed = p.closed;
        if closed && pts.len() > 1 {
            let (f, l) = (pts[0], pts[pts.len() - 1]);
            if (f.x - l.x).abs() < 1e-9 && (f.y - l.y).abs() < 1e-9 {
                pts.pop();
            }
        }
        if pts.len() < 2 {
            // A dot: only round and square caps draw anything.
            if let Some(&c) = pts.first() {
                self.dot(c, out);
            }
            return;
        }
        if closed && pts.len() < 3 {
            closed = false;
        }
        if closed {
            let mut a = Vec::new();
            self.side(&pts, true, &mut a);
            out.push(Poly { pts: a, closed: true });
            let rev: Vec<Point> = pts.iter().rev().copied().collect();
            let mut b = Vec::new();
            self.side(&rev, true, &mut b);
            out.push(Poly { pts: b, closed: true });
        } else {
            let mut o = Vec::new();
            self.side(&pts, false, &mut o);
            let n = pts.len();
            self.cap(pts[n - 1], dir(pts[n - 2], pts[n - 1]), &mut o);
            let rev: Vec<Point> = pts.iter().rev().copied().collect();
            self.side(&rev, false, &mut o);
            self.cap(pts[0], dir(pts[1], pts[0]), &mut o);
            out.push(Poly { pts: o, closed: true });
        }
    }

    /// The offset line on the left of `pts` (left of the direction of travel, normal `(-dy, dx)`), with joins.
    fn side(&self, pts: &[Point], closed: bool, out: &mut Vec<Point>) {
        let n = pts.len();
        let hw = self.hw;
        let segs = if closed { n } else { n - 1 };
        let d = |i: usize| dir(pts[i % n], pts[(i + 1) % n]);
        if !closed {
            let d0 = d(0);
            out.push(off(pts[0], d0, hw));
        }
        for i in 0..segs {
            let d0 = d(i);
            let p1 = pts[(i + 1) % n];
            let last = i + 1 == segs;
            if last && !closed {
                out.push(off(p1, d0, hw));
                break;
            }
            let d1 = d(i + 1);
            self.join(p1, d0, d1, out);
        }
    }

    /// Where two segments meet at `p`: incoming direction `d0`, outgoing `d1`.
    fn join(&self, p: Point, d0: (f64, f64), d1: (f64, f64), out: &mut Vec<Point>) {
        let hw = self.hw;
        let cross = d0.0 * d1.1 - d0.1 * d1.0;
        let dot = d0.0 * d1.0 + d0.1 * d1.1;
        let a = off(p, d0, hw);
        let b = off(p, d1, hw);
        if cross.abs() < 1e-9 && dot > 0.0 {
            out.push(a);
            return;
        }
        if cross > 0.0 {
            // Turning toward this side: the inside of the corner.
            out.push(a);
            out.push(p);
            out.push(b);
            return;
        }
        match self.join {
            LineJoin::Bevel => {
                out.push(a);
                out.push(b);
            }
            LineJoin::Miter => {
                let (nx, ny) = ((-d0.1 - d1.1) / 2.0, (d0.0 + d1.0) / 2.0);
                let len2 = nx * nx + ny * ny;
                // The miter reaches hw / cos(θ/2) = hw / |n̄|; Core Graphics bevels past the limit.
                if len2 > 1e-12 && 1.0 / len2.sqrt() <= MITER_LIMIT {
                    out.push(a);
                    out.push(pt(p.x + nx / len2 * hw, p.y + ny / len2 * hw));
                    out.push(b);
                } else {
                    out.push(a);
                    out.push(b);
                }
            }
            LineJoin::Round => {
                out.push(a);
                let a0 = (a.y - p.y).atan2(a.x - p.x);
                let mut a1 = (b.y - p.y).atan2(b.x - p.x);
                // Outer side: the arc runs the opposite way to the turn.
                while a1 > a0 {
                    a1 -= std::f64::consts::TAU;
                }
                self.arc(p, a0, a1, out);
                out.push(b);
            }
        }
    }

    /// Points strictly between angles `a0` and `a1` on the circle of the pen round `c`.
    fn arc(&self, c: Point, a0: f64, a1: f64, out: &mut Vec<Point>) {
        let step = 2.0 * (1.0 - self.tol / self.hw).clamp(-1.0, 1.0).acos();
        let step = if step.is_finite() && step > 1e-3 { step } else { 0.5 };
        let n = ((a1 - a0).abs() / step).ceil() as usize;
        for k in 1..n {
            let a = a0 + (a1 - a0) * k as f64 / n as f64;
            out.push(pt(c.x + self.hw * a.cos(), c.y + self.hw * a.sin()));
        }
    }

    /// The end of a line at `p`, travelling in direction `d`: from the left side round to the right.
    fn cap(&self, p: Point, d: (f64, f64), out: &mut Vec<Point>) {
        let hw = self.hw;
        let l = off(p, d, hw);
        let r = pt(2.0 * p.x - l.x, 2.0 * p.y - l.y);
        match self.cap {
            LineCap::Butt => {}
            LineCap::Square => {
                out.push(pt(l.x + d.0 * hw, l.y + d.1 * hw));
                out.push(pt(r.x + d.0 * hw, r.y + d.1 * hw));
            }
            LineCap::Round => {
                let a0 = (l.y - p.y).atan2(l.x - p.x);
                // The left side sits 90° counterclockwise of the direction of travel: turn back through it to the right.
                self.arc(p, a0, a0 - std::f64::consts::PI, out);
            }
        }
    }

    fn dot(&self, c: Point, out: &mut Vec<Poly>) {
        let hw = self.hw;
        match self.cap {
            LineCap::Butt => {}
            LineCap::Square => out.push(Poly {
                pts: vec![pt(c.x - hw, c.y - hw), pt(c.x + hw, c.y - hw), pt(c.x + hw, c.y + hw), pt(c.x - hw, c.y + hw)],
                closed: true,
            }),
            LineCap::Round => {
                let mut pts = vec![pt(c.x + hw, c.y)];
                self.arc(c, 0.0, std::f64::consts::TAU, &mut pts);
                out.push(Poly { pts, closed: true });
            }
        }
    }
}

fn dir(a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l = dx.hypot(dy);
    if l < 1e-12 {
        (1.0, 0.0)
    } else {
        (dx / l, dy / l)
    }
}

/// `p` moved `hw` to the left of direction `d`.
fn off(p: Point, d: (f64, f64), hw: f64) -> Point {
    pt(p.x - d.1 * hw, p.y + d.0 * hw)
}

/// Cuts polylines into dashes: `lengths` alternate on and off, starting `phase` into the pattern.
pub fn dash(polys: &[Poly], lengths: &[f64], phase: f64) -> Vec<Poly> {
    let total: f64 = lengths.iter().sum();
    let mut out = Vec::new();
    if total <= 0.0 {
        return polys.to_vec();
    }
    for p in polys {
        let mut pts = p.pts.clone();
        if p.closed && !pts.is_empty() {
            pts.push(pts[0]);
        }
        // Where in the pattern this subpath starts (every subpath starts at the phase, as in Core Graphics).
        let mut idx = 0;
        let mut left = lengths[0];
        let mut skip = phase.rem_euclid(total);
        while skip > 0.0 {
            if skip >= left {
                skip -= left;
                idx = (idx + 1) % lengths.len();
                left = lengths[idx];
            } else {
                left -= skip;
                skip = 0.0;
            }
        }
        let mut on = idx % 2 == 0;
        let mut cur: Vec<Point> = if on { vec![pts[0]] } else { Vec::new() };
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let seg = a.distance(b);
            let mut t = 0.0;
            while seg - t > left {
                t += left;
                let q = pt(a.x + (b.x - a.x) * t / seg, a.y + (b.y - a.y) * t / seg);
                if on {
                    cur.push(q);
                    out.push(Poly { pts: std::mem::take(&mut cur), closed: false });
                } else {
                    cur = vec![q];
                }
                on = !on;
                idx = (idx + 1) % lengths.len();
                left = lengths[idx];
            }
            left -= seg - t;
            if on {
                cur.push(b);
            }
        }
        if on && !cur.is_empty() {
            out.push(Poly { pts: cur, closed: false });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(p: &Poly) -> f64 {
        let n = p.pts.len();
        (0..n).map(|i| {
            let (a, b) = (p.pts[i], p.pts[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
            / 2.0
    }

    #[test]
    fn a_straight_line_becomes_a_rectangle() {
        let line = Poly { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0)], closed: false };
        let out = stroke(&[line], &StrokeStyle::new(2.0), 0.1);
        assert_eq!(out.len(), 1);
        assert!((area(&out[0]).abs() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn round_caps_add_a_circle_worth_of_area() {
        let line = Poly { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0)], closed: false };
        let out = stroke(&[line], &StrokeStyle::round(2.0), 0.001);
        let want = 20.0 + std::f64::consts::PI;
        assert!((area(&out[0]).abs() - want).abs() < 0.01, "{}", area(&out[0]));
    }

    #[test]
    fn a_closed_loop_makes_two_opposite_loops() {
        let sq = Poly { pts: vec![pt(2.0, 2.0), pt(12.0, 2.0), pt(12.0, 12.0), pt(2.0, 12.0)], closed: true };
        let out = stroke(&[sq], &StrokeStyle::new(2.0), 0.1);
        assert_eq!(out.len(), 2);
        assert!(area(&out[0]) * area(&out[1]) < 0.0);
        // Filled, the band between a 12×12 outer and an 8×8 inner square (miter corners).
        // The outlines overlap at the joins, so it is counted by winding (non-zero) on a grid of samples;
        // every edge lies on a whole point, so four samples a point count it exactly.
        let winding = |x: f64, y: f64| -> i32 {
            let mut w = 0;
            for p in &out {
                for i in 0..p.pts.len() {
                    let (a, b) = (p.pts[i], p.pts[(i + 1) % p.pts.len()]);
                    if (a.y <= y) != (b.y <= y) && x < a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x) {
                        w += if b.y > a.y { 1 } else { -1 };
                    }
                }
            }
            w
        };
        let n = 4.0;
        let samples = (0..16 * 4).flat_map(|i| (0..16 * 4).map(move |j| ((i as f64 + 0.5) / n, (j as f64 + 0.5) / n)));
        let total = samples.filter(|&(x, y)| winding(x, y) != 0).count() as f64 / (n * n);
        assert_eq!(total, 80.0);
    }

    #[test]
    fn dashes_split_a_line() {
        let line = Poly { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0)], closed: false };
        let d = dash(&[line], &[2.0, 3.0], 0.0);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].pts, vec![pt(0.0, 0.0), pt(2.0, 0.0)]);
        assert_eq!(d[1].pts, vec![pt(5.0, 0.0), pt(7.0, 0.0)]);
        let d = dash(&[Poly { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0)], closed: false }], &[2.0, 3.0], 1.0);
        assert_eq!(d[0].pts, vec![pt(0.0, 0.0), pt(1.0, 0.0)]);
    }
}
