//! The OpenType layout this engine needs for one line of mostly Latin text:
//! - `GDEF` glyph classes (to give combining marks no advance) and its variation store,
//! - `GPOS` pair kerning from the `kern` feature (PairPos formats 1 and 2, through Extension lookups),
//! - the per-script lookup plan for `GSUB` (see `gsub`) and `GPOS` kerning,
//! - the legacy `kern` table (format 0) for fonts without `GPOS`,
//! - Apple's `trak` tracking table.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::reader::{i16_at, tail, u16_at, u32_at, Reader};
use crate::sfnt::Face;
use crate::var::ItemStore;

/// Tables gathered once per face, and the lookups to run per script.
#[derive(Default)]
pub struct Layout {
    /// Offset of GDEF's GlyphClassDef.
    gdef_classes: Option<usize>,
    /// Offset of GDEF's ItemVariationStore.
    gdef_store: Option<usize>,
    /// The legacy `kern` table's format 0 pairs: offset inside `kern` and pair count.
    legacy_kern: Vec<(usize, usize)>,
    plans: Mutex<HashMap<PlanKey, Arc<Plan>>>,
}

/// A plan is chosen by script tag and whether tabular digits are on.
type PlanKey = ([u8; 4], bool);

/// The lookups for one script (and whether tabular digits are on).
#[derive(Debug, Default)]
pub struct Plan {
    /// GSUB lookup indices in the order to apply them, each with the glyph mask it applies to.
    pub gsub: Vec<(u16, u32)>,
    /// Per GPOS `kern` lookup: its PairPos subtable offsets.
    kern: Vec<Vec<usize>>,
    /// GPOS `mark`/`mkmk` lookup indices.
    pub marks: Vec<u16>,
}

/// Glyph masks: features every glyph gets, and the Arabic joining forms.
pub const MASK_GLOBAL: u32 = 1;
pub const MASK_ISOL: u32 = 2;
pub const MASK_FINA: u32 = 4;
pub const MASK_MEDI: u32 = 8;
pub const MASK_INIT: u32 = 16;

/// The features applied by default, as Core Text and HarfBuzz do for horizontal text.
const DEFAULT_GSUB: [&[u8; 4]; 6] = [b"ccmp", b"locl", b"rlig", b"liga", b"clig", b"calt"];

/// Scripts whose letters join, with positional forms from the isol/fina/medi/init features.
pub fn is_joining_script(script: &[u8; 4]) -> bool {
    matches!(script, b"arab" | b"syrc" | b"nko " | b"mong")
}

/// Pair adjustment in font units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PairAdjust {
    pub advance1: f32,
    pub place2: f32,
    pub advance2: f32,
    /// The second glyph took part (a value for it was given), so it doesn't start the next pair.
    pub consumes_second: bool,
}

pub fn coverage_index(t: &[u8], off: usize, gid: u16) -> Option<u16> {
    let mut r = Reader::at(t, off)?;
    match r.u16()? {
        1 => {
            let n = r.u16()? as usize;
            let base = off + 4;
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let g = u16_at(t, base + mid * 2)?;
                match g.cmp(&gid) {
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                    std::cmp::Ordering::Equal => return Some(mid as u16),
                }
            }
            None
        }
        2 => {
            let n = r.u16()? as usize;
            let base = off + 4;
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let (s, e, idx) = (u16_at(t, base + mid * 6)?, u16_at(t, base + mid * 6 + 2)?, u16_at(t, base + mid * 6 + 4)?);
                if gid < s {
                    hi = mid;
                } else if gid > e {
                    lo = mid + 1;
                } else {
                    return Some(idx.wrapping_add(gid - s));
                }
            }
            None
        }
        _ => None,
    }
}

pub fn class_of(t: &[u8], off: usize, gid: u16) -> u16 {
    (|| {
        let mut r = Reader::at(t, off)?;
        match r.u16()? {
            1 => {
                let start = r.u16()?;
                let n = r.u16()?;
                let i = gid.checked_sub(start).filter(|&i| i < n)?;
                u16_at(t, off + 6 + i as usize * 2)
            }
            2 => {
                let n = r.u16()? as usize;
                let base = off + 4;
                let (mut lo, mut hi) = (0usize, n);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let (s, e) = (u16_at(t, base + mid * 6)?, u16_at(t, base + mid * 6 + 2)?);
                    if gid < s {
                        hi = mid;
                    } else if gid > e {
                        lo = mid + 1;
                    } else {
                        return u16_at(t, base + mid * 6 + 4);
                    }
                }
                None
            }
            _ => None,
        }
    })()
    .unwrap_or(0)
}

/// Feature indices of the default language system of `script` (falling back to `DFLT`, then
/// `latn`, then the first script), required feature first.
fn langsys_features(t: &[u8], script: &[u8; 4]) -> Vec<u16> {
    (|| {
        let list = u16_at(t, 4)? as usize;
        let n = u16_at(t, list)? as usize;
        let mut records = Vec::with_capacity(n);
        for i in 0..n {
            let mut r = Reader::at(t, list + 2 + i * 6)?;
            records.push((r.tag()?, r.u16()? as usize));
        }
        let pick = [script, b"DFLT", b"dflt", b"latn"]
            .iter()
            .find_map(|want| records.iter().find(|(tag, _)| tag == *want))
            .or(records.first())?;
        let st = list + pick.1;
        let default = u16_at(t, st)? as usize;
        if default == 0 {
            return None;
        }
        let mut r = Reader::at(t, st + default + 2)?;
        let required = r.u16()?;
        let count = r.u16()?;
        let mut out = Vec::with_capacity(count as usize + 1);
        if required != 0xFFFF {
            out.push(required);
        }
        for _ in 0..count {
            out.push(r.u16()?);
        }
        Some(out)
    })()
    .unwrap_or_default()
}

/// Lookup indices for the features of `script` tagged one of `tags`, deduplicated and in lookup order.
fn feature_lookups(t: &[u8], script: &[u8; 4], tags: &[&[u8; 4]]) -> Vec<u16> {
    let mut out = Vec::new();
    (|| {
        let list = u16_at(t, 6)? as usize;
        let count = u16_at(t, list)?;
        for fi in langsys_features(t, script) {
            if fi >= count {
                continue;
            }
            let mut r = Reader::at(t, list + 2 + fi as usize * 6)?;
            let tag = r.tag()?;
            let off = r.u16()? as usize;
            if !tags.contains(&&tag) {
                continue;
            }
            let mut f = Reader::at(t, list + off)?;
            f.skip(2)?;
            let n = f.u16()?;
            for _ in 0..n {
                let l = f.u16()?;
                if !out.contains(&l) {
                    out.push(l);
                }
            }
        }
        Some(())
    })();
    out.sort_unstable();
    out
}

/// Subtable offsets (inside the table) of lookup `index` that have type `want`, unwrapping Extension lookups.
fn lookup_subtables(t: &[u8], index: u16, want: u16, extension: u16) -> Vec<usize> {
    let mut out = Vec::new();
    (|| {
        let list = u16_at(t, 8)? as usize;
        let count = u16_at(t, list)?;
        if index >= count {
            return None;
        }
        let lookup = list + u16_at(t, list + 2 + index as usize * 2)? as usize;
        let mut r = Reader::at(t, lookup)?;
        let kind = r.u16()?;
        r.skip(2)?;
        let n = r.u16()?;
        for _ in 0..n {
            let sub = lookup + r.u16()? as usize;
            if kind == extension {
                let mut e = Reader::at(t, sub)?;
                if e.u16()? != 1 {
                    continue;
                }
                let real = e.u16()?;
                let off = e.u32()? as usize;
                if real == want {
                    out.push(sub + off);
                }
            } else if kind == want {
                out.push(sub);
            }
        }
        Some(())
    })();
    out
}

impl Layout {
    pub fn parse(face: &Face) -> Layout {
        let mut l = Layout::default();
        if let Some(gdef) = face.table(b"GDEF") {
            l.gdef_classes = u16_at(gdef, 4).filter(|&o| o != 0).map(|o| o as usize);
            let minor = u16_at(gdef, 2).unwrap_or(0);
            if minor >= 3 {
                l.gdef_store = u32_at(gdef, 14).filter(|&o| o != 0).map(|o| o as usize);
            }
        }
        if !face.has_table(b"GPOS") {
            if let Some(kern) = face.table(b"kern") {
                l.legacy_kern = legacy_kern_subtables(kern);
            }
        }
        l
    }

    /// The lookups to run for text in `script` (an OpenType script tag).
    pub fn plan(&self, face: &Face, script: [u8; 4], tnum: bool) -> Arc<Plan> {
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        plans
            .entry((script, tnum))
            .or_insert_with(|| {
                let mut plan = Plan::default();
                if let Some(gsub) = face.table(b"GSUB") {
                    let mut tags: Vec<&[u8; 4]> = DEFAULT_GSUB.to_vec();
                    if tnum {
                        tags.push(b"tnum");
                    }
                    let mut masked: Vec<(u16, u32)> = feature_lookups(gsub, &script, &tags).into_iter().map(|l| (l, MASK_GLOBAL)).collect();
                    if is_joining_script(&script) {
                        for (tag, mask) in [(b"isol", MASK_ISOL), (b"fina", MASK_FINA), (b"medi", MASK_MEDI), (b"init", MASK_INIT)] {
                            for l in feature_lookups(gsub, &script, &[tag]) {
                                match masked.iter_mut().find(|m| m.0 == l) {
                                    Some(m) => m.1 |= mask,
                                    None => masked.push((l, mask)),
                                }
                            }
                        }
                    }
                    masked.sort_by_key(|m| m.0);
                    plan.gsub = masked;
                }
                if let Some(gpos) = face.table(b"GPOS") {
                    for li in feature_lookups(gpos, &script, &[b"kern"]) {
                        let subs = lookup_subtables(gpos, li, 2, 9);
                        if !subs.is_empty() {
                            plan.kern.push(subs);
                        }
                    }
                    plan.marks = feature_lookups(gpos, &script, &[b"mark", b"mkmk"]);
                }
                Arc::new(plan)
            })
            .clone()
    }

    pub fn is_mark(&self, face: &Face, gid: u16) -> bool {
        match (self.gdef_classes, face.table(b"GDEF")) {
            (Some(off), Some(gdef)) => class_of(gdef, off, gid) == 3,
            _ => false,
        }
    }

    pub fn has_kerning(&self, plan: &Plan) -> bool {
        !plan.kern.is_empty() || !self.legacy_kern.is_empty()
    }

    /// The kerning between `left` and `right` at `coords`, summed over the plan's `kern` lookups.
    pub fn kern(&self, face: &Face, plan: &Plan, left: u16, right: u16, coords: &[i16]) -> PairAdjust {
        let mut total = PairAdjust::default();
        if let Some(gpos) = face.table(b"GPOS") {
            let store = match (self.gdef_store, face.table(b"GDEF")) {
                (Some(off), Some(gdef)) => tail(gdef, off).and_then(ItemStore::new),
                _ => None,
            };
            for subs in &plan.kern {
                for &sub in subs {
                    if let Some(a) = pair_pos(gpos, sub, left, right, store, coords) {
                        total.advance1 += a.advance1;
                        total.place2 += a.place2;
                        total.advance2 += a.advance2;
                        total.consumes_second |= a.consumes_second;
                        break;
                    }
                }
            }
        } else if let Some(kern) = face.table(b"kern") {
            for &(off, n) in &self.legacy_kern {
                total.advance1 += legacy_pair(kern, off, n, left, right).unwrap_or(0) as f32;
            }
        }
        total
    }
}

/// An anchor point (formats 1–3; device and contour-point refinements are ignored).
fn anchor(t: &[u8], at: usize) -> Option<(f32, f32)> {
    let format = u16_at(t, at)?;
    if !(1..=3).contains(&format) {
        return None;
    }
    Some((i16_at(t, at + 2)? as f32, i16_at(t, at + 4)? as f32))
}

/// Where a mark sits: the glyph it attaches to and its offset from that glyph's origin, font units (y up).
pub type Attachment = Option<(usize, f32, f32)>;

/// Runs the plan's `mark`/`mkmk` lookups (MarkBase, MarkLig and MarkMark positioning).
pub fn mark_attachments(face: &Face, plan: &Plan, gids: &[u16], is_mark: &[bool]) -> Vec<Attachment> {
    let mut out: Vec<Attachment> = vec![None; gids.len()];
    let Some(t) = face.table(b"GPOS") else { return out };
    for &li in &plan.marks {
        let Some(lookup) = crate::gsub::read_lookup(t, li, 9) else { continue };
        if !matches!(lookup.kind, 4..=6) {
            continue;
        }
        for i in 0..gids.len() {
            if !is_mark[i] || out[i].is_some() {
                continue;
            }
            // The glyph to attach to: the previous non-mark (MarkBase/MarkLig) or the previous mark (MarkMark).
            let target = if lookup.kind == 6 {
                i.checked_sub(1).filter(|&j| is_mark[j])
            } else {
                (0..i).rev().find(|&j| !is_mark[j])
            };
            let Some(j) = target else { continue };
            for &sub in &lookup.subtables {
                if let Some((dx, dy)) = attach(t, sub, lookup.kind, gids[i], gids[j]) {
                    out[i] = Some((j, dx, dy));
                    break;
                }
            }
        }
    }
    out
}

fn attach(t: &[u8], sub: usize, kind: u16, mark: u16, base: u16) -> Option<(f32, f32)> {
    let mut r = Reader::at(t, sub)?;
    if r.u16()? != 1 {
        return None;
    }
    let mark_cov = sub + r.u16()? as usize;
    let base_cov = sub + r.u16()? as usize;
    let classes = r.u16()? as usize;
    let mark_array = sub + r.u16()? as usize;
    let base_array = sub + r.u16()? as usize;
    let mi = coverage_index(t, mark_cov, mark)? as usize;
    let bi = coverage_index(t, base_cov, base)? as usize;
    let class = u16_at(t, mark_array + 2 + mi * 4)? as usize;
    let mark_anchor = anchor(t, mark_array + u16_at(t, mark_array + 4 + mi * 4)? as usize)?;
    if class >= classes {
        return None;
    }
    let base_anchor_at = if kind == 5 {
        // Ligatures: attach to the last component.
        let lig = base_array + u16_at(t, base_array + 2 + bi * 2)? as usize;
        let components = u16_at(t, lig)? as usize;
        let c = components.checked_sub(1)?;
        let off = u16_at(t, lig + 2 + (c * classes + class) * 2)? as usize;
        if off == 0 {
            return None;
        }
        lig + off
    } else {
        let off = u16_at(t, base_array + 2 + (bi * classes + class) * 2)? as usize;
        if off == 0 {
            return None;
        }
        base_array + off
    };
    let base_anchor = anchor(t, base_anchor_at)?;
    Some((base_anchor.0 - mark_anchor.0, base_anchor.1 - mark_anchor.1))
}

fn value_size(format: u16) -> usize {
    (format & 0xff).count_ones() as usize * 2
}

/// Reads the x placement and x advance of a ValueRecord at `pos`, including variation deltas.
/// Device offsets count from `base`: the PairSet in format 1, the subtable in format 2.
fn value(t: &[u8], base: usize, pos: usize, format: u16, store: Option<ItemStore>, coords: &[i16]) -> Option<(f32, f32)> {
    let mut r = Reader::at(t, pos)?;
    let mut fields = [0i32; 8];
    for (bit, f) in fields.iter_mut().enumerate() {
        if format & (1 << bit) != 0 {
            *f = if bit < 4 { r.i16()? as i32 } else { r.u16()? as i32 };
        }
    }
    let device = |off: i32| -> f32 {
        if off == 0 || coords.iter().all(|&c| c == 0) {
            return 0.0;
        }
        let at = base + off as usize;
        match (u16_at(t, at), u16_at(t, at + 2), u16_at(t, at + 4), store) {
            (Some(outer), Some(inner), Some(0x8000), Some(s)) => s.delta(outer, inner, coords),
            _ => 0.0,
        }
    };
    Some((fields[0] as f32 + device(fields[4]), fields[2] as f32 + device(fields[6])))
}

fn pair_pos(t: &[u8], sub: usize, left: u16, right: u16, store: Option<ItemStore>, coords: &[i16]) -> Option<PairAdjust> {
    let mut r = Reader::at(t, sub)?;
    let format = r.u16()?;
    let cov = sub + r.u16()? as usize;
    let (vf1, vf2) = (r.u16()?, r.u16()?);
    let idx = coverage_index(t, cov, left)?;
    let (s1, s2) = (value_size(vf1), value_size(vf2));
    let (base, record) = match format {
        1 => {
            let n = r.u16()?;
            if idx >= n {
                return None;
            }
            let set = sub + u16_at(t, sub + 10 + idx as usize * 2)? as usize;
            let count = u16_at(t, set)? as usize;
            let stride = 2 + s1 + s2;
            let (mut lo, mut hi) = (0usize, count);
            let mut found = None;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let at = set + 2 + mid * stride;
                let g = u16_at(t, at)?;
                match g.cmp(&right) {
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                    std::cmp::Ordering::Equal => {
                        found = Some(at + 2);
                        break;
                    }
                }
            }
            (set, found?)
        }
        2 => {
            let cd1 = sub + r.u16()? as usize;
            let cd2 = sub + r.u16()? as usize;
            let (n1, n2) = (r.u16()?, r.u16()?);
            let (c1, c2) = (class_of(t, cd1, left), class_of(t, cd2, right));
            if c1 >= n1 || c2 >= n2 {
                return None;
            }
            (sub, sub + 16 + (c1 as usize * n2 as usize + c2 as usize) * (s1 + s2))
        }
        _ => return None,
    };
    let (_, adv1) = value(t, base, record, vf1, store, coords)?;
    let (place2, adv2) = value(t, base, record + s1, vf2, store, coords)?;
    Some(PairAdjust { advance1: adv1, place2, advance2: adv2, consumes_second: vf2 != 0 })
}

/// Horizontal format 0 subtables of a `kern` table (Microsoft or Apple header).
fn legacy_kern_subtables(kern: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    (|| {
        let apple = u16_at(kern, 0)? == 1;
        let (n, mut pos) = if apple { (u32_at(kern, 4)? as usize, 8usize) } else { (u16_at(kern, 2)? as usize, 4usize) };
        for _ in 0..n.min(64) {
            let (len, format, horizontal, header) = if apple {
                let len = u32_at(kern, pos)? as usize;
                let cov = u16_at(kern, pos + 4)?;
                (len, cov & 0xff, cov & 0xE000 == 0, 8)
            } else {
                let len = u16_at(kern, pos + 2)? as usize;
                let cov = u16_at(kern, pos + 4)?;
                (len, cov >> 8, cov & 0x1 != 0 && cov & 0x4 == 0, 6)
            };
            if format == 0 && horizontal {
                let pairs = u16_at(kern, pos + header)? as usize;
                out.push((pos + header + 8, pairs));
            }
            if len == 0 {
                break;
            }
            pos += len;
        }
        Some(())
    })();
    out
}

fn legacy_pair(kern: &[u8], off: usize, n: usize, left: u16, right: u16) -> Option<i16> {
    let key = (left as u32) << 16 | right as u32;
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let k = u32_at(kern, off + mid * 6)?;
        match k.cmp(&key) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return i16_at(kern, off + mid * 6 + 4),
        }
    }
    None
}

/// The `trak` table's normal-track adjustment at `size` points, in font units per glyph.
/// Sizes between entries interpolate linearly; sizes outside the table take the end values.
pub fn tracking(face: &Face, size: f64) -> f32 {
    (|| {
        let t = face.table(b"trak")?;
        let horiz = u16_at(t, 6)? as usize;
        if horiz == 0 {
            return None;
        }
        let mut r = Reader::at(t, horiz)?;
        let n_tracks = r.u16()? as usize;
        let n_sizes = r.u16()? as usize;
        let sizes_off = r.u32()? as usize;
        if n_sizes == 0 {
            return None;
        }
        // The normal track is 0; fonts without one use the track nearest to it (as Core Text does).
        let mut values_off: Option<(f32, usize)> = None;
        for _ in 0..n_tracks {
            let track = r.fixed()?;
            r.skip(2)?;
            let off = r.u16()? as usize;
            if values_off.map(|v| track.abs() < v.0).unwrap_or(true) {
                values_off = Some((track.abs(), off));
            }
        }
        let values_off = values_off?.1;
        let mut sizes = Vec::with_capacity(n_sizes);
        let mut values = Vec::with_capacity(n_sizes);
        for i in 0..n_sizes {
            sizes.push(Reader::at(t, sizes_off + i * 4)?.fixed()? as f64);
            values.push(i16_at(t, values_off + i * 2)? as f64);
        }
        if n_sizes == 1 || size <= sizes[0] {
            return Some(values[0] as f32);
        }
        if size >= sizes[n_sizes - 1] {
            return Some(values[n_sizes - 1] as f32);
        }
        let mut i = 0;
        while i + 2 < n_sizes && size > sizes[i + 1] {
            i += 1;
        }
        let (s0, s1, v0, v1) = (sizes[i], sizes[i + 1], values[i], values[i + 1]);
        if s1 <= s0 {
            return Some(v0 as f32);
        }
        Some((v0 + (v1 - v0) * (size - s0) / (s1 - s0)) as f32)
    })()
    .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_and_classes() {
        // Coverage format 1: glyphs 3, 7, 9.
        let cov1 = [0, 1, 0, 3, 0, 3, 0, 7, 0, 9];
        assert_eq!(coverage_index(&cov1, 0, 7), Some(1));
        assert_eq!(coverage_index(&cov1, 0, 8), None);
        // Coverage format 2: 10..=20 starting at index 5.
        let cov2 = [0, 2, 0, 1, 0, 10, 0, 20, 0, 5];
        assert_eq!(coverage_index(&cov2, 0, 12), Some(7));
        assert_eq!(coverage_index(&cov2, 0, 21), None);
        // ClassDef format 2: 4..=6 → class 3.
        let cd = [0, 2, 0, 1, 0, 4, 0, 6, 0, 3];
        assert_eq!(class_of(&cd, 0, 5), 3);
        assert_eq!(class_of(&cd, 0, 7), 0);
    }
}

