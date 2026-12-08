//! Variable fonts: axes (`fvar`), axis remapping (`avar`), outline deltas (`gvar`), and the item
//! variation store behind advance (`HVAR`), metric (`MVAR`), kerning (`GDEF`) and CFF2 deltas.
//!
//! Coordinates are "normalized": -1...1 per axis, with 0 the font's default, stored as 2.14 fixed
//! point in an `i16` so an instance can be hashed and used as a cache key.

use crate::reader::{tail, u16_at, u32_at, Reader};

/// One design axis from `fvar`.
#[derive(Clone, Debug)]
pub struct Axis {
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

pub fn parse_fvar(fvar: &[u8]) -> Vec<Axis> {
    (|| {
        let mut r = Reader::new(fvar);
        r.skip(4)?;
        let axes_offset = r.u16()? as usize;
        r.skip(2)?;
        let count = r.u16()? as usize;
        let size = r.u16()? as usize;
        if size < 20 {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let mut a = Reader::at(fvar, axes_offset + i * size)?;
            let tag = a.tag()?;
            let min = a.fixed()?;
            let default = a.fixed()?;
            let max = a.fixed()?;
            out.push(Axis { tag, min: min.min(default), default, max: max.max(default) });
        }
        Some(out)
    })()
    .unwrap_or_default()
}

/// Per-axis piecewise-linear maps from `avar` (version 1), as (from, to) pairs.
pub fn parse_avar(avar: &[u8], axis_count: usize) -> Vec<Vec<(f32, f32)>> {
    (|| {
        let mut r = Reader::new(avar);
        if r.u16()? != 1 {
            return None;
        }
        r.skip(4)?;
        let count = (r.u16()? as usize).min(axis_count);
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let n = r.u16()? as usize;
            let mut map = Vec::with_capacity(n);
            for _ in 0..n {
                map.push((r.f2dot14()?, r.f2dot14()?));
            }
            out.push(map);
        }
        Some(out)
    })()
    .unwrap_or_default()
}

/// Maps a user-space value on `axis` to a normalized 2.14 coordinate, through `avar` when present.
pub fn normalize(axis: &Axis, value: f32, avar: Option<&Vec<(f32, f32)>>) -> i16 {
    let v = value.clamp(axis.min, axis.max);
    let mut n = if v < axis.default {
        if axis.default > axis.min {
            (v - axis.default) / (axis.default - axis.min)
        } else {
            0.0
        }
    } else if v > axis.default {
        if axis.max > axis.default {
            (v - axis.default) / (axis.max - axis.default)
        } else {
            0.0
        }
    } else {
        0.0
    };
    if let Some(map) = avar.filter(|m| m.len() >= 2) {
        n = piecewise(map, n);
    }
    (n.clamp(-1.0, 1.0) * 16384.0).round() as i16
}

fn piecewise(map: &[(f32, f32)], v: f32) -> f32 {
    for w in map.windows(2) {
        let ((f0, t0), (f1, t1)) = (w[0], w[1]);
        if v <= f1 {
            if v < f0 {
                return t0;
            }
            if f1 - f0 <= f32::EPSILON {
                return t1;
            }
            return t0 + (t1 - t0) * (v - f0) / (f1 - f0);
        }
    }
    map.last().map(|m| m.1).unwrap_or(v)
}

/// How much a tuple variation applies at `coords`: the product of per-axis factors.
/// `peak`, `start`, `end` are 2.14 values; `None` intermediates mean the implicit 0...peak region.
pub fn tuple_scalar(coords: &[i16], peak: &[i16], inter: Option<(&[i16], &[i16])>) -> f32 {
    let mut scalar = 1.0f32;
    for (i, &p) in peak.iter().enumerate() {
        if p == 0 {
            continue;
        }
        let c = coords.get(i).copied().unwrap_or(0);
        if c == p {
            continue;
        }
        let (c, p) = (c as f32, p as f32);
        match inter {
            Some((start, end)) => {
                let s = start.get(i).copied().unwrap_or(0) as f32;
                let e = end.get(i).copied().unwrap_or(0) as f32;
                if s > p || p > e || (s < 0.0 && e > 0.0) {
                    continue;
                }
                if c < s || c > e {
                    return 0.0;
                }
                scalar *= if c < p { (c - s) / (p - s) } else { (e - c) / (e - p) };
            }
            None => {
                if c == 0.0 || c < p.min(0.0) || c > p.max(0.0) {
                    return 0.0;
                }
                scalar *= c / p;
            }
        }
    }
    scalar
}

// MARK: item variation store

/// A parsed reference to an `ItemVariationStore` inside some table.
#[derive(Clone, Copy)]
pub struct ItemStore<'a> {
    data: &'a [u8],
}

impl<'a> ItemStore<'a> {
    pub fn new(data: &'a [u8]) -> Option<Self> {
        (u16_at(data, 0)? == 1).then_some(ItemStore { data })
    }

    fn region_scalar(&self, region: u16, coords: &[i16]) -> f32 {
        (|| {
            let list = u32_at(self.data, 2)? as usize;
            let mut r = Reader::at(self.data, list)?;
            let axes = r.u16()? as usize;
            let count = r.u16()?;
            if region >= count {
                return None;
            }
            r.skip(region as usize * axes * 6)?;
            let mut scalar = 1.0f32;
            for i in 0..axes {
                let (s, p, e) = (r.i16()? as f32, r.i16()? as f32, r.i16()? as f32);
                if p == 0.0 || s > p || p > e || (s < 0.0 && e > 0.0) {
                    continue;
                }
                let c = coords.get(i).copied().unwrap_or(0) as f32;
                if c == p {
                    continue;
                }
                if c <= s || c >= e {
                    return Some(0.0);
                }
                scalar *= if c < p { (c - s) / (p - s) } else { (e - c) / (e - p) };
            }
            Some(scalar)
        })()
        .unwrap_or(0.0)
    }

    /// Region indices of the data subtable `outer`.
    pub fn region_indices(&self, outer: u16) -> Option<Vec<u16>> {
        let sub = self.subtable(outer)?;
        let mut r = Reader::at(self.data, sub)?;
        r.skip(4)?;
        let n = r.u16()?;
        (0..n).map(|_| r.u16()).collect()
    }

    fn subtable(&self, outer: u16) -> Option<usize> {
        let count = u16_at(self.data, 6)?;
        if outer >= count {
            return None;
        }
        Some(u32_at(self.data, 8 + outer as usize * 4)? as usize)
    }

    /// Scalars for each region of data subtable `outer` (used by CFF2 `blend`).
    pub fn scalars(&self, outer: u16, coords: &[i16]) -> Vec<f32> {
        self.region_indices(outer).unwrap_or_default().iter().map(|&r| self.region_scalar(r, coords)).collect()
    }

    /// The interpolated delta for (outer, inner) at `coords`.
    pub fn delta(&self, outer: u16, inner: u16, coords: &[i16]) -> f32 {
        if coords.iter().all(|&c| c == 0) {
            return 0.0;
        }
        (|| {
            let sub = self.subtable(outer)?;
            let mut r = Reader::at(self.data, sub)?;
            let items = r.u16()?;
            let word = r.u16()?;
            let longs = word & 0x8000 != 0;
            let word_count = (word & 0x7fff) as usize;
            let region_count = r.u16()? as usize;
            if inner >= items || word_count > region_count {
                return None;
            }
            let mut regions = Vec::with_capacity(region_count);
            for _ in 0..region_count {
                regions.push(r.u16()?);
            }
            let (big, small) = if longs { (4, 2) } else { (2, 1) };
            let row = word_count * big + (region_count - word_count) * small;
            r.skip(inner as usize * row)?;
            let mut total = 0.0f32;
            for (i, &region) in regions.iter().enumerate() {
                let d = if i < word_count {
                    if longs {
                        r.i32()? as f32
                    } else {
                        r.i16()? as f32
                    }
                } else if longs {
                    r.i16()? as f32
                } else {
                    r.i8()? as f32
                };
                if d != 0.0 {
                    total += d * self.region_scalar(region, coords);
                }
            }
            Some(total)
        })()
        .unwrap_or(0.0)
    }
}

/// A `DeltaSetIndexMap`: glyph (or item) index → (outer, inner).
pub fn delta_set_index(map: &[u8], index: u32) -> Option<(u16, u16)> {
    let mut r = Reader::new(map);
    let format = r.u8()?;
    let entry_format = r.u8()?;
    let count = if format == 0 { r.u16()? as u32 } else { r.u32()? };
    if count == 0 {
        return None;
    }
    let size = (((entry_format & 0x30) >> 4) + 1) as usize;
    let inner_bits = (entry_format & 0x0f) as u32 + 1;
    let i = index.min(count - 1) as usize;
    r.skip(i * size)?;
    let v = r.uint(size as u8)?;
    Some(((v >> inner_bits) as u16, (v & ((1u32 << inner_bits) - 1)) as u16))
}

/// The advance-width delta for `gid` from `HVAR`.
pub fn hvar_advance_delta(hvar: &[u8], gid: u16, coords: &[i16]) -> Option<f32> {
    let store = ItemStore::new(tail(hvar, u32_at(hvar, 4)? as usize)?)?;
    let map_off = u32_at(hvar, 8)? as usize;
    let (outer, inner) = if map_off != 0 { delta_set_index(tail(hvar, map_off)?, gid as u32)? } else { (0, gid) };
    Some(store.delta(outer, inner, coords))
}

/// A metric delta from `MVAR` by its value tag (e.g. `hasc`, `hdsc`).
pub fn mvar_delta(mvar: &[u8], tag: &[u8; 4], coords: &[i16]) -> f32 {
    (|| {
        let mut r = Reader::new(mvar);
        r.skip(6)?;
        let rec_size = r.u16()? as usize;
        let count = r.u16()? as usize;
        let store_off = r.u16()? as usize;
        if store_off == 0 || rec_size < 8 {
            return None;
        }
        let store = ItemStore::new(tail(mvar, store_off)?)?;
        for i in 0..count {
            let mut rec = Reader::at(mvar, 12 + i * rec_size)?;
            if &rec.tag()? == tag {
                return Some(store.delta(rec.u16()?, rec.u16()?, coords));
            }
        }
        None
    })()
    .unwrap_or(0.0)
}

// MARK: gvar

/// Reads packed point numbers. `None` inside means "all points".
fn packed_points(r: &mut Reader) -> Option<Option<Vec<u16>>> {
    let first = r.u8()? as usize;
    let count = if first & 0x80 != 0 { ((first & 0x7f) << 8) | r.u8()? as usize } else { first };
    if count == 0 {
        return Some(None);
    }
    let mut points = Vec::with_capacity(count);
    let mut last = 0u16;
    while points.len() < count {
        let ctrl = r.u8()?;
        let run = (ctrl & 0x7f) as usize + 1;
        for _ in 0..run {
            let d = if ctrl & 0x80 != 0 { r.u16()? } else { r.u8()? as u16 };
            last = last.wrapping_add(d);
            points.push(last);
        }
    }
    points.truncate(count);
    Some(Some(points))
}

fn packed_deltas(r: &mut Reader, count: usize) -> Option<Vec<f32>> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let ctrl = r.u8()?;
        let run = (ctrl & 0x3f) as usize + 1;
        for _ in 0..run {
            let v = match ctrl & 0xc0 {
                0x80 => 0,
                0x40 => r.i16()? as i32,
                0xc0 => r.i32()?,
                _ => r.i8()? as i32,
            };
            out.push(v as f32);
        }
    }
    out.truncate(count);
    Some(out)
}

/// The summed deltas for one glyph at `coords`. `points` are the glyph's original coordinates
/// (phantom points last) and `ends` its contour end indices, both needed for interpolating
/// untouched points. Returns one (dx, dy) per point.
pub fn gvar_deltas(gvar: &[u8], gid: u16, coords: &[i16], points: &[(f32, f32)], ends: &[usize]) -> Option<Vec<(f32, f32)>> {
    let n = points.len();
    let mut total = vec![(0.0f32, 0.0f32); n];
    if coords.iter().all(|&c| c == 0) {
        return Some(total);
    }
    let mut h = Reader::new(gvar);
    h.skip(4)?;
    let axis_count = h.u16()? as usize;
    let shared_count = h.u16()? as usize;
    let shared_off = h.u32()? as usize;
    let glyph_count = h.u16()?;
    let flags = h.u16()?;
    let data_off = h.u32()? as usize;
    if gid >= glyph_count {
        return Some(total);
    }
    let (start, end) = if flags & 1 != 0 {
        (u32_at(gvar, 20 + gid as usize * 4)? as usize, u32_at(gvar, 24 + gid as usize * 4)? as usize)
    } else {
        (u16_at(gvar, 20 + gid as usize * 2)? as usize * 2, u16_at(gvar, 22 + gid as usize * 2)? as usize * 2)
    };
    if end <= start {
        return Some(total);
    }
    let glyph = crate::reader::slice(gvar, data_off.checked_add(start)?, end - start)?;
    let read_tuple = |r: &mut Reader| -> Option<Vec<i16>> { (0..axis_count).map(|_| r.i16()).collect() };

    let mut hr = Reader::new(glyph);
    let tvc = hr.u16()?;
    let ser_off = hr.u16()? as usize;
    let tuple_count = (tvc & 0x0fff) as usize;
    let mut data = Reader::at(glyph, ser_off)?;
    let shared_points = if tvc & 0x8000 != 0 { packed_points(&mut data)? } else { None };

    for _ in 0..tuple_count {
        let size = hr.u16()? as usize;
        let index = hr.u16()?;
        let peak = if index & 0x8000 != 0 {
            read_tuple(&mut hr)?
        } else {
            let i = (index & 0x0fff) as usize;
            if i >= shared_count {
                return None;
            }
            let mut s = Reader::at(gvar, shared_off + i * axis_count * 2)?;
            read_tuple(&mut s)?
        };
        let inter = if index & 0x4000 != 0 { Some((read_tuple(&mut hr)?, read_tuple(&mut hr)?)) } else { None };
        let tuple_start = data.pos();
        let next = tuple_start.checked_add(size)?;
        let scalar = tuple_scalar(coords, &peak, inter.as_ref().map(|(s, e)| (s.as_slice(), e.as_slice())));
        if scalar == 0.0 {
            data.set_pos(next);
            continue;
        }
        let mut tr = Reader::at(glyph.get(..next)?, tuple_start)?;
        let pts = if index & 0x2000 != 0 { packed_points(&mut tr)? } else { shared_points.clone() };
        match pts {
            None => {
                let xs = packed_deltas(&mut tr, n)?;
                let ys = packed_deltas(&mut tr, n)?;
                for i in 0..n {
                    total[i].0 += xs[i] * scalar;
                    total[i].1 += ys[i] * scalar;
                }
            }
            Some(list) => {
                let xs = packed_deltas(&mut tr, list.len())?;
                let ys = packed_deltas(&mut tr, list.len())?;
                let mut deltas = vec![(0.0f32, 0.0f32); n];
                let mut touched = vec![false; n];
                for (k, &p) in list.iter().enumerate() {
                    if let Some(d) = deltas.get_mut(p as usize) {
                        d.0 += xs[k];
                        d.1 += ys[k];
                        touched[p as usize] = true;
                    }
                }
                interpolate_untouched(points, ends, &mut deltas, &touched);
                for i in 0..n {
                    total[i].0 += deltas[i].0 * scalar;
                    total[i].1 += deltas[i].1 * scalar;
                }
            }
        }
        data.set_pos(next);
    }
    Some(total)
}

/// IUP: within each contour, points without an explicit delta take one interpolated (or shifted)
/// from the nearest touched points before and after them, separately in x and y.
pub fn interpolate_untouched(points: &[(f32, f32)], ends: &[usize], deltas: &mut [(f32, f32)], touched: &[bool]) {
    let mut start = 0usize;
    for &end in ends {
        if end >= points.len() || end < start {
            break;
        }
        let idx: Vec<usize> = (start..=end).filter(|&i| touched[i]).collect();
        if !idx.is_empty() && idx.len() < end - start + 1 {
            for (k, &a) in idx.iter().enumerate() {
                let b = idx[(k + 1) % idx.len()];
                // Untouched points strictly between a and b, walking forward round the contour.
                let mut i = if a == end { start } else { a + 1 };
                while i != b {
                    deltas[i].0 = iup_axis(points[i].0, points[a].0, points[b].0, deltas[a].0, deltas[b].0);
                    deltas[i].1 = iup_axis(points[i].1, points[a].1, points[b].1, deltas[a].1, deltas[b].1);
                    i = if i == end { start } else { i + 1 };
                }
            }
        }
        start = end + 1;
    }
}

fn iup_axis(p: f32, a: f32, b: f32, da: f32, db: f32) -> f32 {
    let (lo, hi, dlo, dhi) = if a <= b { (a, b, da, db) } else { (b, a, db, da) };
    if p <= lo {
        dlo
    } else if p >= hi {
        dhi
    } else if lo == hi {
        if da == db {
            da
        } else {
            0.0
        }
    } else {
        dlo + (p - lo) * (dhi - dlo) / (hi - lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_of_simple_and_intermediate_regions() {
        let f = |c: i16| tuple_scalar(&[c], &[16384], None);
        assert_eq!(f(16384), 1.0);
        assert_eq!(f(8192), 0.5);
        assert_eq!(f(-8192), 0.0);
        let s = tuple_scalar(&[12288], &[8192], Some((&[0], &[16384])));
        assert!((s - 0.5).abs() < 1e-6);
    }

    #[test]
    fn iup_interpolates_and_shifts() {
        // A square contour with two touched opposite corners.
        let pts = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (50.0, 50.0)];
        let mut d = vec![(0.0, 0.0); 5];
        let touched = [true, false, true, false, false];
        d[0] = (10.0, 0.0);
        d[2] = (30.0, 20.0);
        interpolate_untouched(&pts, &[3], &mut d, &touched);
        assert_eq!(d[1], (30.0, 0.0));
        assert_eq!(d[3], (10.0, 20.0));
        assert_eq!(d[4], (0.0, 0.0), "points outside contours are left alone");
    }

    #[test]
    fn packed_runs() {
        // Points: count 3, one run of 3 byte deltas 1,1,2 → 1,2,4.
        let bytes = [3u8, 0x02, 1, 1, 2];
        let p = packed_points(&mut Reader::new(&bytes)).unwrap().unwrap();
        assert_eq!(p, vec![1, 2, 4]);
        // Deltas: run of 2 zeros, then 1 word.
        let bytes = [0x81u8, 0x40, 0x01, 0x00];
        assert_eq!(packed_deltas(&mut Reader::new(&bytes), 3).unwrap(), vec![0.0, 0.0, 256.0]);
    }

    #[test]
    fn normalize_with_avar() {
        let axis = Axis { tag: *b"wght", min: 100.0, default: 400.0, max: 900.0 };
        assert_eq!(normalize(&axis, 900.0, None), 16384);
        assert_eq!(normalize(&axis, 250.0, None), -8192);
        let map = vec![(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)];
        assert_eq!(normalize(&axis, 650.0, Some(&map)), 4096);
    }
}
