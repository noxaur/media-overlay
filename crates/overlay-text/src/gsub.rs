//! Glyph substitution (`GSUB`) for the features a text engine turns on by default: `ccmp`, `locl`,
//! `rlig`, `liga`, `clig` and `calt`, plus `tnum` for tabular digits. Supports single, multiple,
//! ligature, contextual and chaining contextual lookups (through Extension lookups), honouring the
//! lookup flags that skip bases, ligatures or marks.
//!
//! No script-specific shaping happens here: Arabic joining forms and Indic reordering need
//! features this engine never enables.

use crate::layout::{class_of, coverage_index};
use crate::reader::{u16_at, u32_at, Reader};
use crate::sfnt::Face;

/// One glyph in the buffer, with the index of the character it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphInfo {
    pub gid: u16,
    pub cluster: usize,
    /// Which feature groups apply to this glyph (see `layout::MASK_*`).
    pub mask: u32,
}

const MAX_NESTING: u32 = 6;
const MAX_LEN: usize = 4096;

/// GDEF data the lookup flags need.
pub struct Gdef<'a> {
    table: Option<&'a [u8]>,
    classes: Option<usize>,
    attach_classes: Option<usize>,
    mark_sets: Option<usize>,
}

impl<'a> Gdef<'a> {
    pub fn new(face: &'a Face) -> Gdef<'a> {
        let table = face.table(b"GDEF");
        let off = |at: usize| table.and_then(|t| u16_at(t, at)).filter(|&o| o != 0).map(|o| o as usize);
        let minor = table.and_then(|t| u16_at(t, 2)).unwrap_or(0);
        Gdef { table, classes: off(4), attach_classes: off(10), mark_sets: if minor >= 2 { off(12) } else { None } }
    }

    pub fn class(&self, gid: u16) -> u16 {
        match (self.table, self.classes) {
            (Some(t), Some(o)) => class_of(t, o, gid),
            _ => 0,
        }
    }

    /// Whether a lookup with `flag` (and mark filtering set `set`) skips `gid`.
    pub fn skips(&self, flag: u16, set: u16, gid: u16) -> bool {
        if flag & 0xFF1E == 0 {
            return false;
        }
        let class = self.class(gid);
        match class {
            1 => flag & 0x2 != 0,
            2 => flag & 0x4 != 0,
            3 => {
                if flag & 0x8 != 0 {
                    return true;
                }
                if flag & 0x10 != 0 {
                    return !self.in_mark_set(set, gid);
                }
                let attach = flag >> 8;
                if attach != 0 {
                    let c = match (self.table, self.attach_classes) {
                        (Some(t), Some(o)) => class_of(t, o, gid),
                        _ => 0,
                    };
                    return c != attach;
                }
                false
            }
            _ => false,
        }
    }

    fn in_mark_set(&self, set: u16, gid: u16) -> bool {
        (|| {
            let t = self.table?;
            let base = self.mark_sets?;
            let count = u16_at(t, base + 2)?;
            if set >= count {
                return None;
            }
            let cov = base + u32_at(t, base + 4 + set as usize * 4)? as usize;
            coverage_index(t, cov, gid)
        })()
        .is_some()
    }
}

/// A lookup's header: type, flag, mark filtering set, and its subtable offsets (Extension unwrapped).
pub struct Lookup {
    pub kind: u16,
    pub flag: u16,
    pub set: u16,
    pub subtables: Vec<usize>,
}

/// Reads lookup `index` of a GSUB or GPOS table (`extension` is 7 for GSUB, 9 for GPOS).
pub fn read_lookup(t: &[u8], index: u16, extension: u16) -> Option<Lookup> {
    let list = u16_at(t, 8)? as usize;
    if index >= u16_at(t, list)? {
        return None;
    }
    let at = list + u16_at(t, list + 2 + index as usize * 2)? as usize;
    let mut r = Reader::at(t, at)?;
    let kind = r.u16()?;
    let flag = r.u16()?;
    let n = r.u16()?;
    let mut real_kind = kind;
    let mut subtables = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let sub = at + r.u16()? as usize;
        if kind == extension {
            // All subtables of an Extension lookup share one real type; take the first one's.
            let mut e = Reader::at(t, sub)?;
            if e.u16()? != 1 {
                continue;
            }
            let real = e.u16()?;
            let off = e.u32()? as usize;
            if real_kind == extension {
                real_kind = real;
            }
            subtables.push(sub + off);
        } else {
            subtables.push(sub);
        }
    }
    let set = if flag & 0x10 != 0 { r.u16()? } else { 0 };
    Some(Lookup { kind: real_kind, flag, set, subtables })
}

/// Applies `lookups` (in order) to `buf`, each to the glyphs whose mask it shares.
pub fn apply(face: &Face, lookups: &[(u16, u32)], buf: &mut Vec<GlyphInfo>) {
    let Some(t) = face.table(b"GSUB") else { return };
    let gdef = Gdef::new(face);
    for &(li, mask) in lookups {
        let Some(lookup) = read_lookup(t, li, 7) else { continue };
        if lookup.kind == 8 {
            continue; // reverse chaining (Arabic-only in practice)
        }
        let mut i = 0;
        while i < buf.len() {
            if buf[i].mask & mask == 0 || gdef.skips(lookup.flag, lookup.set, buf[i].gid) {
                i += 1;
                continue;
            }
            match apply_at(t, &gdef, &lookup, buf, i, 0) {
                Some(next) => i = next.max(i + 1),
                None => i += 1,
            }
            if buf.len() > MAX_LEN {
                return;
            }
        }
    }
}

/// Tries each subtable at position `i`; on success returns the position to continue from.
fn apply_at(t: &[u8], gdef: &Gdef, lookup: &Lookup, buf: &mut Vec<GlyphInfo>, i: usize, depth: u32) -> Option<usize> {
    if depth > MAX_NESTING {
        return None;
    }
    for &sub in &lookup.subtables {
        if let Some(next) = apply_subtable(t, gdef, lookup, sub, buf, i, depth) {
            return Some(next);
        }
    }
    None
}

fn apply_subtable(t: &[u8], gdef: &Gdef, lookup: &Lookup, sub: usize, buf: &mut Vec<GlyphInfo>, i: usize, depth: u32) -> Option<usize> {
    let gid = buf.get(i)?.gid;
    let format = u16_at(t, sub)?;
    let cov = |off_at: usize| -> Option<u16> { coverage_index(t, sub + u16_at(t, sub + off_at)? as usize, gid) };
    match lookup.kind {
        1 => {
            let idx = cov(2)?;
            buf[i].gid = match format {
                1 => gid.wrapping_add(u16_at(t, sub + 4)?),
                2 => {
                    if idx >= u16_at(t, sub + 4)? {
                        return None;
                    }
                    u16_at(t, sub + 6 + idx as usize * 2)?
                }
                _ => return None,
            };
            Some(i + 1)
        }
        2 => {
            let idx = cov(2)?;
            if format != 1 || idx >= u16_at(t, sub + 4)? {
                return None;
            }
            let seq = sub + u16_at(t, sub + 6 + idx as usize * 2)? as usize;
            let n = u16_at(t, seq)? as usize;
            let glyphs: Vec<u16> = (0..n).map(|k| u16_at(t, seq + 2 + k * 2)).collect::<Option<_>>()?;
            let (cluster, mask) = (buf[i].cluster, buf[i].mask);
            buf.splice(i..i + 1, glyphs.iter().map(|&g| GlyphInfo { gid: g, cluster, mask }));
            Some(i + n)
        }
        4 => {
            let idx = cov(2)?;
            if format != 1 || idx >= u16_at(t, sub + 4)? {
                return None;
            }
            let set = sub + u16_at(t, sub + 6 + idx as usize * 2)? as usize;
            let count = u16_at(t, set)? as usize;
            for k in 0..count {
                let lig = set + u16_at(t, set + 2 + k * 2)? as usize;
                let lig_glyph = u16_at(t, lig)?;
                let comps = u16_at(t, lig + 2)? as usize;
                if comps == 0 {
                    continue;
                }
                let Some(positions) = match_forward(gdef, lookup, buf, i, comps - 1, |p, j| {
                    u16_at(t, lig + 4 + j * 2).is_some_and(|g| g == buf[p].gid)
                }) else {
                    continue;
                };
                // Replace the first component; drop the others (marks skipped in between stay).
                buf[i].gid = lig_glyph;
                for &p in positions.iter().rev() {
                    buf.remove(p);
                }
                return Some(i + 1);
            }
            None
        }
        5 => context(t, gdef, lookup, sub, buf, i, depth, false),
        6 => context(t, gdef, lookup, sub, buf, i, depth, true),
        _ => None,
    }
}

/// Positions of the next `count` glyphs after `i` that the lookup doesn't skip, each checked by
/// `ok(position, k)`.
fn match_forward(gdef: &Gdef, lookup: &Lookup, buf: &[GlyphInfo], i: usize, count: usize, mut ok: impl FnMut(usize, usize) -> bool) -> Option<Vec<usize>> {
    let mut out = Vec::with_capacity(count);
    let mut p = i;
    for k in 0..count {
        p += 1;
        while p < buf.len() && gdef.skips(lookup.flag, lookup.set, buf[p].gid) {
            p += 1;
        }
        if p >= buf.len() || !ok(p, k) {
            return None;
        }
        out.push(p);
    }
    Some(out)
}

fn match_backward(gdef: &Gdef, lookup: &Lookup, buf: &[GlyphInfo], i: usize, count: usize, mut ok: impl FnMut(usize, usize) -> bool) -> bool {
    let mut p = i;
    for k in 0..count {
        loop {
            if p == 0 {
                return false;
            }
            p -= 1;
            if !gdef.skips(lookup.flag, lookup.set, buf[p].gid) {
                break;
            }
        }
        if !ok(p, k) {
            return false;
        }
    }
    true
}

/// A rule's sequences, as raw values (glyph ids, classes or coverage offsets) and how to test them.
struct Rule {
    backtrack: Vec<u16>,
    input: Vec<u16>,
    lookahead: Vec<u16>,
    records: usize,
    record_count: usize,
}

fn read_seq(r: &mut Reader) -> Option<Vec<u16>> {
    let n = r.u16()? as usize;
    (0..n).map(|_| r.u16()).collect()
}

/// Reads a (chain) rule at `at`. Input sequences in formats 1 and 2 exclude the first glyph.
fn read_rule(t: &[u8], at: usize, chain: bool) -> Option<Rule> {
    let mut r = Reader::at(t, at)?;
    let backtrack = if chain { read_seq(&mut r)? } else { Vec::new() };
    let n = r.u16()? as usize;
    let (input, lookahead, record_count) = if chain {
        let input = (0..n.saturating_sub(1)).map(|_| r.u16()).collect::<Option<Vec<_>>>()?;
        let lookahead = read_seq(&mut r)?;
        (input, lookahead, r.u16()? as usize)
    } else {
        let count = r.u16()? as usize;
        ((0..n.saturating_sub(1)).map(|_| r.u16()).collect::<Option<Vec<_>>>()?, Vec::new(), count)
    };
    Some(Rule { backtrack, input, lookahead, records: r.pos(), record_count })
}

#[allow(clippy::too_many_arguments)]
fn context(t: &[u8], gdef: &Gdef, lookup: &Lookup, sub: usize, buf: &mut Vec<GlyphInfo>, i: usize, depth: u32, chain: bool) -> Option<usize> {
    let format = u16_at(t, sub)?;
    let gid = buf[i].gid;
    match format {
        1 | 2 => {
            let cov = sub + u16_at(t, sub + 2)? as usize;
            let idx = coverage_index(t, cov, gid)?;
            // Format 2 tests classes from up to three class definitions.
            let (cd_back, cd_in, cd_ahead, sets_at) = if format == 2 {
                if chain {
                    let o = |k: usize| u16_at(t, sub + k).map(|v| sub + v as usize);
                    (o(4), o(6), o(8), sub + 10)
                } else {
                    let cd = u16_at(t, sub + 4).map(|v| sub + v as usize);
                    (None, cd, None, sub + 6)
                }
            } else {
                (None, None, None, sub + 4)
            };
            let set_index = if format == 2 { class_of(t, cd_in?, gid) } else { idx };
            let n_sets = u16_at(t, sets_at)?;
            if set_index >= n_sets {
                return None;
            }
            let set_off = u16_at(t, sets_at + 2 + set_index as usize * 2)? as usize;
            if set_off == 0 {
                return None;
            }
            let set = sub + set_off;
            let n_rules = u16_at(t, set)? as usize;
            for k in 0..n_rules {
                let rule = read_rule(t, set + u16_at(t, set + 2 + k * 2)? as usize, chain)?;
                let value = |cd: Option<usize>, g: u16| if format == 2 { cd.map(|c| class_of(t, c, g)).unwrap_or(0) } else { g };
                if !match_backward(gdef, lookup, buf, i, rule.backtrack.len(), |p, j| value(cd_back, buf[p].gid) == rule.backtrack[j]) {
                    continue;
                }
                let Some(input) = match_forward(gdef, lookup, buf, i, rule.input.len(), |p, j| value(cd_in, buf[p].gid) == rule.input[j]) else {
                    continue;
                };
                let last = input.last().copied().unwrap_or(i);
                if match_forward(gdef, lookup, buf, last, rule.lookahead.len(), |p, j| value(cd_ahead, buf[p].gid) == rule.lookahead[j]).is_none() {
                    continue;
                }
                let mut positions = vec![i];
                positions.extend(input);
                return Some(nested(t, gdef, buf, &positions, rule.records, rule.record_count, depth));
            }
            None
        }
        3 => {
            let mut r = Reader::at(t, sub + 2)?;
            let (backtrack, input, lookahead, count) = if chain {
                let b = read_seq(&mut r)?;
                let i = read_seq(&mut r)?;
                let l = read_seq(&mut r)?;
                (b, i, l, r.u16()? as usize)
            } else {
                let n = r.u16()? as usize;
                let count = r.u16()? as usize;
                (Vec::new(), (0..n).map(|_| r.u16()).collect::<Option<Vec<_>>>()?, Vec::new(), count)
            };
            let records = r.pos();
            let covered = |off: u16, g: u16| coverage_index(t, sub + off as usize, g).is_some();
            if !covered(*input.first()?, gid) {
                return None;
            }
            if !match_backward(gdef, lookup, buf, i, backtrack.len(), |p, j| covered(backtrack[j], buf[p].gid)) {
                return None;
            }
            let rest = match_forward(gdef, lookup, buf, i, input.len() - 1, |p, j| covered(input[j + 1], buf[p].gid))?;
            let last = rest.last().copied().unwrap_or(i);
            match_forward(gdef, lookup, buf, last, lookahead.len(), |p, j| covered(lookahead[j], buf[p].gid))?;
            let mut positions = vec![i];
            positions.extend(rest);
            Some(nested(t, gdef, buf, &positions, records, count, depth))
        }
        _ => None,
    }
}

/// Runs a rule's nested lookups at their matched positions; returns where to continue.
fn nested(t: &[u8], gdef: &Gdef, buf: &mut Vec<GlyphInfo>, positions: &[usize], records: usize, count: usize, depth: u32) -> usize {
    let mut positions = positions.to_vec();
    for k in 0..count {
        let (Some(seq), Some(li)) = (u16_at(t, records + k * 4), u16_at(t, records + k * 4 + 2)) else { break };
        let Some(&p) = positions.get(seq as usize) else { continue };
        let Some(lookup) = read_lookup(t, li, 7) else { continue };
        let before = buf.len();
        if p < buf.len() {
            apply_at(t, gdef, &lookup, buf, p, depth + 1);
        }
        // Keep later positions pointing at the same glyphs when the buffer grew or shrank.
        let delta = buf.len() as isize - before as isize;
        if delta != 0 {
            for q in positions.iter_mut().filter(|q| **q > p) {
                *q = (*q as isize + delta).max(p as isize) as usize;
            }
        }
    }
    positions.last().copied().unwrap_or(0).min(buf.len()) + 1
}
