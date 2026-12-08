//! TrueType outlines (`glyf`/`loca`): simple and composite glyphs, varied by `gvar`, turned into
//! paths of quadratic curves at 1 unit = 1 em with y pointing down.

use overlay_core::geom::{pt, Point};
use overlay_draw::Path;

use crate::reader::{i16_at, u16_at, u32_at, Reader};
use crate::sfnt::Face;
use crate::var;

const MAX_DEPTH: u32 = 8;
const MAX_POINTS: usize = 1 << 16;

/// Glyph points in font units (y up), with contour ends and the four phantom points.
#[derive(Clone, Debug, Default)]
pub(crate) struct Glyph {
    pub points: Vec<(f32, f32)>,
    pub on: Vec<bool>,
    pub ends: Vec<usize>,
    pub phantom: [(f32, f32); 4],
}

fn glyph_data(face: &Face, gid: u16) -> Option<&[u8]> {
    let loca = face.table(b"loca")?;
    let glyf = face.table(b"glyf")?;
    let (start, end) = if face.loca_long {
        (u32_at(loca, gid as usize * 4)? as usize, u32_at(loca, gid as usize * 4 + 4)? as usize)
    } else {
        (u16_at(loca, gid as usize * 2)? as usize * 2, u16_at(loca, gid as usize * 2 + 2)? as usize * 2)
    };
    if end <= start {
        return Some(&[]);
    }
    glyf.get(start..end)
}

fn phantoms(face: &Face, gid: u16, x_min: f32) -> [(f32, f32); 4] {
    let x0 = x_min - face.lsb(gid) as f32;
    [(x0, 0.0), (x0 + face.advance(gid) as f32, 0.0), (0.0, 0.0), (0.0, 0.0)]
}

/// Whether `gid` is a composite glyph (built from other glyphs).
pub(crate) fn is_composite(face: &Face, gid: u16) -> bool {
    glyph_data(face, gid).and_then(|d| i16_at(d, 0)).is_some_and(|n| n < 0)
}

/// Loads `gid` with variations applied.
pub(crate) fn load(face: &Face, gid: u16, coords: &[i16]) -> Option<Glyph> {
    load_at(face, gid, coords, 0)
}

fn load_at(face: &Face, gid: u16, coords: &[i16], depth: u32) -> Option<Glyph> {
    if depth > MAX_DEPTH || gid >= face.num_glyphs {
        return None;
    }
    let data = glyph_data(face, gid)?;
    let gvar = face.table(b"gvar").filter(|_| coords.iter().any(|&c| c != 0));
    if data.is_empty() {
        let mut g = Glyph { phantom: phantoms(face, gid, 0.0), ..Glyph::default() };
        if let Some(gvar) = gvar {
            let pts = g.phantom.to_vec();
            if let Some(d) = var::gvar_deltas(gvar, gid, coords, &pts, &[]) {
                for (p, d) in g.phantom.iter_mut().zip(d) {
                    p.0 += d.0;
                    p.1 += d.1;
                }
            }
        }
        return Some(g);
    }
    let contours = i16_at(data, 0)?;
    let x_min = i16_at(data, 2)? as f32;
    let mut g = if contours >= 0 { simple(data, contours as usize)? } else { return composite(face, gid, data, x_min, coords, depth) };
    g.phantom = phantoms(face, gid, x_min);
    if let Some(gvar) = gvar {
        let mut all = g.points.clone();
        all.extend_from_slice(&g.phantom);
        if let Some(d) = var::gvar_deltas(gvar, gid, coords, &all, &g.ends) {
            let n = g.points.len();
            for (i, d) in d.iter().enumerate() {
                if i < n {
                    g.points[i].0 += d.0;
                    g.points[i].1 += d.1;
                } else if let Some(p) = g.phantom.get_mut(i - n) {
                    p.0 += d.0;
                    p.1 += d.1;
                }
            }
        }
    }
    Some(g)
}

fn simple(data: &[u8], contours: usize) -> Option<Glyph> {
    let mut r = Reader::at(data, 10)?;
    let mut ends = Vec::with_capacity(contours);
    let mut last = None;
    for _ in 0..contours {
        let e = r.u16()? as usize;
        if last.is_some_and(|l| e < l) {
            return None;
        }
        last = Some(e);
        ends.push(e);
    }
    let n = last.map(|l| l + 1).unwrap_or(0);
    if n > MAX_POINTS {
        return None;
    }
    let ins = r.u16()? as usize;
    r.skip(ins)?;
    let mut flags = Vec::with_capacity(n);
    while flags.len() < n {
        let f = r.u8()?;
        flags.push(f);
        if f & 8 != 0 {
            let rep = r.u8()?;
            for _ in 0..rep {
                flags.push(f);
            }
        }
    }
    flags.truncate(n);
    let mut points = vec![(0.0f32, 0.0f32); n];
    let mut v = 0i32;
    for (i, &f) in flags.iter().enumerate() {
        if f & 2 != 0 {
            let d = r.u8()? as i32;
            v += if f & 0x10 != 0 { d } else { -d };
        } else if f & 0x10 == 0 {
            v += r.i16()? as i32;
        }
        points[i].0 = v as f32;
    }
    v = 0;
    for (i, &f) in flags.iter().enumerate() {
        if f & 4 != 0 {
            let d = r.u8()? as i32;
            v += if f & 0x20 != 0 { d } else { -d };
        } else if f & 0x20 == 0 {
            v += r.i16()? as i32;
        }
        points[i].1 = v as f32;
    }
    Some(Glyph { points, on: flags.iter().map(|f| f & 1 != 0).collect(), ends, phantom: Default::default() })
}

struct Component {
    gid: u16,
    flags: u16,
    arg1: i32,
    arg2: i32,
    /// x' = a·x + c·y, y' = b·x + d·y.
    m: [f32; 4],
}

fn composite(face: &Face, gid: u16, data: &[u8], x_min: f32, coords: &[i16], depth: u32) -> Option<Glyph> {
    let mut r = Reader::at(data, 10)?;
    let mut comps = Vec::new();
    loop {
        let flags = r.u16()?;
        let cgid = r.u16()?;
        let (arg1, arg2) = match (flags & 1 != 0, flags & 2 != 0) {
            (true, true) => (r.i16()? as i32, r.i16()? as i32),
            (true, false) => (r.u16()? as i32, r.u16()? as i32),
            (false, true) => (r.i8()? as i32, r.i8()? as i32),
            (false, false) => (r.u8()? as i32, r.u8()? as i32),
        };
        let m = if flags & 0x08 != 0 {
            let s = r.f2dot14()?;
            [s, 0.0, 0.0, s]
        } else if flags & 0x40 != 0 {
            let (sx, sy) = (r.f2dot14()?, r.f2dot14()?);
            [sx, 0.0, 0.0, sy]
        } else if flags & 0x80 != 0 {
            [r.f2dot14()?, r.f2dot14()?, r.f2dot14()?, r.f2dot14()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        comps.push(Component { gid: cgid, flags, arg1, arg2, m });
        if flags & 0x20 == 0 || comps.len() > 1024 {
            break;
        }
    }

    // Component offsets vary as if they were points; phantom points follow them.
    let mut offsets: Vec<(f32, f32)> =
        comps.iter().map(|c| if c.flags & 2 != 0 { (c.arg1 as f32, c.arg2 as f32) } else { (0.0, 0.0) }).collect();
    let mut phantom = phantoms(face, gid, x_min);
    if let Some(gvar) = face.table(b"gvar").filter(|_| coords.iter().any(|&c| c != 0)) {
        let mut all = offsets.clone();
        all.extend_from_slice(&phantom);
        if let Some(d) = var::gvar_deltas(gvar, gid, coords, &all, &[]) {
            for (i, d) in d.iter().enumerate() {
                let p = if i < offsets.len() { &mut offsets[i] } else { &mut phantom[i - offsets.len()] };
                p.0 += d.0;
                p.1 += d.1;
            }
        }
    }

    let mut out = Glyph { phantom, ..Glyph::default() };
    for (c, off) in comps.iter().zip(offsets) {
        let Some(child) = load_at(face, c.gid, coords, depth + 1) else { continue };
        let [a, b, cc, d] = c.m;
        let tf = |p: (f32, f32)| (a * p.0 + cc * p.1, b * p.0 + d * p.1);
        let moved: Vec<(f32, f32)> = child.points.iter().map(|&p| tf(p)).collect();
        let (dx, dy) = if c.flags & 2 != 0 {
            if c.flags & 0x800 != 0 && c.flags & 0x1000 == 0 {
                tf(off)
            } else {
                off
            }
        } else {
            // Point matching: the parent's point arg1 meets the child's point arg2.
            let parent = out.points.get(c.arg1 as usize).copied();
            let child_pt = moved.get(c.arg2 as usize).copied();
            match (parent, child_pt) {
                (Some(p), Some(q)) => (p.0 - q.0, p.1 - q.1),
                _ => (0.0, 0.0),
            }
        };
        let base = out.points.len();
        if base + moved.len() > MAX_POINTS {
            return None;
        }
        out.points.extend(moved.iter().map(|p| (p.0 + dx, p.1 + dy)));
        out.on.extend_from_slice(&child.on);
        out.ends.extend(child.ends.iter().map(|e| e + base));
        if c.flags & 0x200 != 0 {
            out.phantom = child.phantom;
        }
    }
    Some(out)
}

/// The varied advance from the phantom points, in font units.
pub(crate) fn varied_advance(face: &Face, gid: u16, coords: &[i16]) -> Option<f32> {
    let g = load(face, gid, coords)?;
    Some(g.phantom[1].0 - g.phantom[0].0)
}

/// The outline of `gid` at 1 unit = 1 em, y down, origin at the pen position.
pub(crate) fn outline(face: &Face, gid: u16, coords: &[i16]) -> Option<Path> {
    let g = load(face, gid, coords)?;
    Some(to_path(&g, 1.0 / face.units_per_em as f64))
}

pub(crate) fn to_path(g: &Glyph, scale: f64) -> Path {
    let ox = g.phantom[0].0 as f64;
    let p = |q: (f32, f32)| pt((q.0 as f64 - ox) * scale, -(q.1 as f64) * scale);
    let mid = |a: Point, b: Point| pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let mut path = Path::new();
    let mut start = 0usize;
    for &end in &g.ends {
        if end < start || end >= g.points.len() {
            break;
        }
        let pts: Vec<(Point, bool)> = (start..=end).map(|i| (p(g.points[i]), g.on[i])).collect();
        start = end + 1;
        if pts.len() < 2 {
            continue;
        }
        let n = pts.len();
        // Start on an on-curve point, or on the midpoint of the first two off-curve points.
        let (origin, begin, mut ctrl, steps) = match pts.iter().position(|q| q.1) {
            Some(i) => (pts[i].0, i, None, n),
            None => (mid(pts[0].0, pts[1].0), 1, Some(pts[1].0), n - 1),
        };
        path.move_to(origin);
        for k in 1..=steps {
            let (q, on) = pts[(begin + k) % n];
            match (on, ctrl) {
                (true, None) => {
                    path.line_to(q);
                }
                (true, Some(c)) => {
                    path.quad_to(c, q);
                    ctrl = None;
                }
                (false, None) => ctrl = Some(q),
                (false, Some(c)) => {
                    path.quad_to(c, mid(c, q));
                    ctrl = Some(q);
                }
            }
        }
        if let Some(c) = ctrl {
            path.quad_to(c, origin);
        }
        path.close();
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_draw::PathEl;

    /// A minimal TrueType font: glyph 1 is a 100-unit square, glyph 2 a composite of glyph 1
    /// shifted right by 200 and glyph 1 scaled by half.
    fn tiny_font() -> Vec<u8> {
        fn be16(v: i32) -> [u8; 2] {
            (v as u16).to_be_bytes()
        }
        // Simple square: 1 contour, end point 3, no instructions, all on-curve, word coordinates.
        let mut square = Vec::new();
        for v in [1, 0, 0, 100, 100, 3, 0] {
            square.extend(be16(v));
        }
        square.extend([1u8; 4]);
        for v in [0, 100, 0, -100] {
            square.extend(be16(v)); // x deltas
        }
        for v in [0, 0, 100, 0] {
            square.extend(be16(v)); // y deltas
        }
        // Composite: (flags, glyph, args) twice; first offset (200, 0), second scaled 0.5.
        let mut comp = Vec::new();
        for v in [-1, 0, 0, 300, 100] {
            comp.extend(be16(v));
        }
        comp.extend(be16(0x0001 | 0x0002 | 0x0020));
        comp.extend(be16(1));
        comp.extend(be16(200));
        comp.extend(be16(0));
        comp.extend(be16(0x0001 | 0x0002 | 0x0008));
        comp.extend(be16(1));
        comp.extend(be16(0));
        comp.extend(be16(0));
        comp.extend(be16(0x2000)); // 0.5 in 2.14
        let pad = |v: &mut Vec<u8>| {
            while !v.len().is_multiple_of(4) {
                v.push(0)
            }
        };
        pad(&mut square);
        pad(&mut comp);
        let mut glyf = square.clone();
        glyf.extend(&comp);
        let mut loca = Vec::new();
        for off in [0u32, 0, square.len() as u32, glyf.len() as u32] {
            loca.extend(off.to_be_bytes());
        }
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&1u16.to_be_bytes()); // long loca
        let mut hhea = vec![0u8; 36];
        hhea[4..6].copy_from_slice(&800u16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&3u16.to_be_bytes());
        let mut maxp = vec![0u8; 6];
        maxp[0..4].copy_from_slice(&0x5000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&3u16.to_be_bytes());
        let mut hmtx = Vec::new();
        for _ in 0..3 {
            hmtx.extend(500u16.to_be_bytes());
            hmtx.extend(0u16.to_be_bytes());
        }
        let tables: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
        let mut out = Vec::new();
        out.extend(0x00010000u32.to_be_bytes());
        out.extend((tables.len() as u16).to_be_bytes());
        out.extend([0u8; 6]);
        let mut offset = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in &tables {
            out.extend(*tag);
            out.extend([0u8; 4]);
            out.extend((offset as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            let mut d = data.clone();
            pad(&mut d);
            offset += d.len();
            body.extend(d);
        }
        out.extend(body);
        out
    }

    #[test]
    fn composite_places_and_scales_components() {
        let face = Face::parse(std::sync::Arc::new(crate::blob::Blob::Owned(tiny_font())), 0).expect("tiny font parses");
        assert!(is_composite(&face, 2) && !is_composite(&face, 1));
        let square = outline(&face, 1, &[]).unwrap();
        assert_eq!(square.bounds(), overlay_core::geom::Rect::new(0.0, -0.1, 0.1, 0.1));
        let comp = outline(&face, 2, &[]).unwrap();
        let moves: Vec<_> = comp.els.iter().filter_map(|e| if let PathEl::MoveTo(p) = e { Some(*p) } else { None }).collect();
        assert_eq!(moves.len(), 2);
        // First component shifted right by 200 units; second at the origin, half size.
        assert_eq!(moves[0], pt(0.2, 0.0));
        assert_eq!(moves[1], pt(0.0, 0.0));
        let b = comp.bounds();
        assert!((b.max_x() - 0.3).abs() < 1e-9 && (b.y + 0.1).abs() < 1e-9, "{b:?}");
        let half: Vec<_> = comp.els[5..].iter().filter_map(|e| if let PathEl::LineTo(p) = e { Some(*p) } else { None }).collect();
        assert!(half.contains(&pt(0.05, -0.05)), "{half:?}");
    }

    #[test]
    fn implied_on_curve_points() {
        // One contour: on (0,0), off (100,0), off (100,100), on (0,100).
        let g = Glyph {
            points: vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
            on: vec![true, false, false, true],
            ends: vec![3],
            phantom: Default::default(),
        };
        let path = to_path(&g, 0.01);
        assert_eq!(path.els[0], PathEl::MoveTo(pt(0.0, 0.0)));
        assert_eq!(path.els[1], PathEl::QuadTo(pt(1.0, 0.0), pt(1.0, -0.5)));
        assert_eq!(path.els[2], PathEl::QuadTo(pt(1.0, -1.0), pt(0.0, -1.0)));
        assert_eq!(path.els[3], PathEl::LineTo(pt(0.0, 0.0)));
        assert_eq!(path.els[4], PathEl::Close);
    }

    #[test]
    fn all_off_curve_contour_closes() {
        let g = Glyph {
            points: vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
            on: vec![false; 4],
            ends: vec![3],
            phantom: Default::default(),
        };
        let path = to_path(&g, 1.0);
        let quads = path.els.iter().filter(|e| matches!(e, PathEl::QuadTo(..))).count();
        assert_eq!(quads, 4);
        assert_eq!(path.els[0], PathEl::MoveTo(pt(50.0, 0.0)));
        if let PathEl::QuadTo(_, end) = path.els[4] {
            assert_eq!(end, pt(50.0, 0.0));
        }
    }
}
