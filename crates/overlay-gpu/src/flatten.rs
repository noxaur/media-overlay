//! Curves to straight lines: paths become polylines close enough to the curve that no pixel can tell.

use overlay_core::geom::{pt, Point};
use overlay_draw::{Affine, Path, PathEl};

/// One subpath as straight segments.
#[derive(Clone, Debug, Default)]
pub struct Poly {
    pub pts: Vec<Point>,
    pub closed: bool,
}

/// Every subpath of `path`, mapped through `t` and flattened to within `tol` (in the mapped space).
/// Curves are mapped before flattening (an affine map keeps a Bézier a Bézier), so `tol` is in output units.
pub fn flatten(path: &Path, t: &Affine, tol: f64) -> Vec<Poly> {
    let mut out: Vec<Poly> = Vec::new();
    let mut cur = Poly::default();
    let mut start = pt(0.0, 0.0);
    let mut last = pt(0.0, 0.0);
    let tol = tol.max(1e-4);
    let finish = |cur: &mut Poly, out: &mut Vec<Poly>| {
        if cur.pts.len() > 1 || (cur.pts.len() == 1 && cur.closed) {
            out.push(std::mem::take(cur));
        } else {
            cur.pts.clear();
            cur.closed = false;
        }
    };
    for el in &path.els {
        match *el {
            PathEl::MoveTo(p) => {
                finish(&mut cur, &mut out);
                let p = t.apply(p);
                cur.pts.push(p);
                start = p;
                last = p;
            }
            PathEl::LineTo(p) => {
                let p = t.apply(p);
                if cur.pts.is_empty() {
                    cur.pts.push(last);
                }
                cur.pts.push(p);
                last = p;
            }
            PathEl::QuadTo(c, p) => {
                let (c, p) = (t.apply(c), t.apply(p));
                if cur.pts.is_empty() {
                    cur.pts.push(last);
                }
                let dd = (last.x - 2.0 * c.x + p.x).hypot(last.y - 2.0 * c.y + p.y);
                let n = segments(dd / (4.0 * tol));
                for i in 1..=n {
                    let s = i as f64 / n as f64;
                    let u = 1.0 - s;
                    cur.pts.push(pt(
                        u * u * last.x + 2.0 * u * s * c.x + s * s * p.x,
                        u * u * last.y + 2.0 * u * s * c.y + s * s * p.y,
                    ));
                }
                last = p;
            }
            PathEl::CubicTo(a, b, p) => {
                let (a, b, p) = (t.apply(a), t.apply(b), t.apply(p));
                if cur.pts.is_empty() {
                    cur.pts.push(last);
                }
                let d1 = (last.x - 2.0 * a.x + b.x).hypot(last.y - 2.0 * a.y + b.y);
                let d2 = (a.x - 2.0 * b.x + p.x).hypot(a.y - 2.0 * b.y + p.y);
                let n = segments(0.75 * d1.max(d2) / tol);
                for i in 1..=n {
                    let s = i as f64 / n as f64;
                    let u = 1.0 - s;
                    let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * s, 3.0 * u * s * s, s * s * s);
                    cur.pts.push(pt(
                        w0 * last.x + w1 * a.x + w2 * b.x + w3 * p.x,
                        w0 * last.y + w1 * a.y + w2 * b.y + w3 * p.y,
                    ));
                }
                last = p;
            }
            PathEl::Close => {
                if !cur.pts.is_empty() {
                    cur.closed = true;
                    finish(&mut cur, &mut out);
                }
                last = start;
            }
        }
    }
    finish(&mut cur, &mut out);
    out
}

/// Segments for a curve whose squared-step error bound is `k / n²`.
fn segments(k: f64) -> usize {
    if !k.is_finite() {
        return 1;
    }
    (k.sqrt().ceil() as usize).clamp(1, 512)
}

/// How much `t` stretches lengths at most (its largest singular value).
pub fn max_scale(t: &Affine) -> f64 {
    let (a, b, c, d) = (t.a, t.b, t.c, t.d);
    let s = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    let disc = (s * s - 4.0 * det * det).max(0.0).sqrt();
    ((s + disc) / 2.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_flattens_close_to_its_radius() {
        let path = Path::circle(pt(0.0, 0.0), 100.0);
        let polys = flatten(&path, &Affine::IDENTITY, 0.1);
        assert_eq!(polys.len(), 1);
        assert!(polys[0].closed);
        for w in polys[0].pts.windows(2) {
            let m = pt((w[0].x + w[1].x) / 2.0, (w[0].y + w[1].y) / 2.0);
            let r = m.x.hypot(m.y);
            assert!((r - 100.0).abs() < 0.15, "{r}");
        }
    }

    #[test]
    fn the_transform_is_applied() {
        let mut p = Path::new();
        p.move_to(pt(1.0, 1.0)).line_to(pt(2.0, 1.0));
        let polys = flatten(&p, &Affine::scale(2.0, 3.0), 0.1);
        assert_eq!(polys[0].pts, vec![pt(2.0, 3.0), pt(4.0, 3.0)]);
        assert!(!polys[0].closed);
    }

    #[test]
    fn scale_of_a_rotation_is_one() {
        assert!((max_scale(&Affine::rotate(0.7)) - 1.0).abs() < 1e-9);
        assert!((max_scale(&Affine::scale(2.0, 3.0)) - 3.0).abs() < 1e-9);
    }
}
