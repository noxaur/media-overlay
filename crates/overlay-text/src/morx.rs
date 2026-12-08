//! Apple's extended glyph metamorphosis table (`morx`), for fonts that shape with AAT instead of
//! `GSUB` (Apple Color Emoji's ZWJ sequences, flags, skin tones and keycaps). Runs the default
//! subtables of each chain: contextual (type 1), ligature (type 2) and non-contextual (type 4).
//! Rearrangement and insertion subtables are not used by default in the fonts this targets and
//! are skipped.

use crate::gsub::GlyphInfo;
use crate::reader::{u16_at, u32_at, Reader};
use crate::sfnt::Face;

/// Marks a glyph removed by a ligature until the subtable finishes.
const DELETED: u16 = 0xFFFF;
const MAX_STEPS: usize = 1 << 16;

/// Looks `gid` up in an AAT lookup table at `at`.
pub fn lookup(t: &[u8], at: usize, gid: u16, num_glyphs: u16) -> Option<u16> {
    let mut r = Reader::at(t, at)?;
    let format = r.u16()?;
    match format {
        0 => {
            if gid >= num_glyphs {
                return None;
            }
            u16_at(t, at + 2 + gid as usize * 2)
        }
        2 | 4 | 6 => {
            let unit = r.u16()? as usize;
            let n = r.u16()? as usize;
            let base = at + 12;
            if unit < 4 {
                return None;
            }
            // Units are sorted; a trailing 0xFFFF sentinel may be counted.
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let u = base + mid * unit;
                if format == 6 {
                    let g = u16_at(t, u)?;
                    match g.cmp(&gid) {
                        std::cmp::Ordering::Less => lo = mid + 1,
                        std::cmp::Ordering::Greater => hi = mid,
                        std::cmp::Ordering::Equal => return u16_at(t, u + 2),
                    }
                } else {
                    let (last, first) = (u16_at(t, u)?, u16_at(t, u + 2)?);
                    if gid > last {
                        lo = mid + 1;
                    } else if gid < first {
                        hi = mid;
                    } else if format == 2 {
                        return u16_at(t, u + 4);
                    } else {
                        let off = u16_at(t, u + 4)? as usize;
                        return u16_at(t, at + off + (gid - first) as usize * 2);
                    }
                }
            }
            None
        }
        8 => {
            let first = r.u16()?;
            let count = r.u16()?;
            let i = gid.checked_sub(first).filter(|&i| i < count)?;
            u16_at(t, at + 6 + i as usize * 2)
        }
        10 => {
            let unit = r.u16()?;
            let first = r.u16()?;
            let count = r.u16()?;
            let i = gid.checked_sub(first).filter(|&i| i < count)? as usize;
            let mut v = Reader::at(t, at + 8 + i * unit as usize)?;
            v.uint(unit as u8).map(|v| v as u16)
        }
        _ => None,
    }
}

/// An extended state table: class lookup, state array and entries, relative to `base`.
struct StateTable {
    classes: u32,
    class_table: usize,
    states: usize,
    entries: usize,
}

impl StateTable {
    fn parse(t: &[u8], base: usize) -> Option<StateTable> {
        let mut r = Reader::at(t, base)?;
        let classes = r.u32()?;
        let class_table = base + r.u32()? as usize;
        let states = base + r.u32()? as usize;
        let entries = base + r.u32()? as usize;
        Some(StateTable { classes, class_table, states, entries })
    }

    fn class(&self, t: &[u8], gid: Option<u16>, num_glyphs: u16) -> u16 {
        match gid {
            None => 0,                // end of text
            Some(DELETED) => 2,       // deleted glyph
            Some(g) => lookup(t, self.class_table, g, num_glyphs).unwrap_or(1),
        }
    }

    fn entry(&self, t: &[u8], state: u16, class: u16) -> Option<u16> {
        if class as u32 >= self.classes {
            return u16_at(t, self.states + (state as usize * self.classes as usize + 1) * 2);
        }
        u16_at(t, self.states + (state as usize * self.classes as usize + class as usize) * 2)
    }
}

/// Runs the font's default `morx` features over `buf` (in logical order; `rtl` for right-to-left
/// text). Returns false when the face has no `morx`.
pub fn apply(face: &Face, buf: &mut Vec<GlyphInfo>, rtl: bool) -> bool {
    let Some(t) = face.table(b"morx") else { return false };
    let n_glyphs = face.num_glyphs;
    (|| {
        let version = u16_at(t, 0)?;
        if version < 2 {
            return None;
        }
        let chains = u32_at(t, 4)?;
        let mut pos = 8usize;
        for _ in 0..chains.min(64) {
            let flags = u32_at(t, pos)?;
            let len = u32_at(t, pos + 4)? as usize;
            let n_features = u32_at(t, pos + 8)? as usize;
            let n_subtables = u32_at(t, pos + 12)?;
            let mut sub = pos + 16 + n_features * 12;
            for _ in 0..n_subtables.min(256) {
                let sub_len = u32_at(t, sub)? as usize;
                let coverage = u32_at(t, sub + 4)?;
                let sub_flags = u32_at(t, sub + 8)?;
                let vertical_only = coverage & 0x8000_0000 != 0 && coverage & 0x2000_0000 == 0;
                if sub_flags & flags != 0 && !vertical_only {
                    let body = sub + 12;
                    // Subtables run in logical order, or in visual order (reversed for
                    // right-to-left text) unless marked logical; "descending" flips that.
                    let descending = coverage & 0x4000_0000 != 0;
                    let backwards = if coverage & 0x1000_0000 != 0 { descending } else { descending != rtl };
                    if backwards {
                        buf.reverse();
                    }
                    match coverage & 0xff {
                        1 => contextual(t, body, buf, n_glyphs),
                        2 => ligature(t, body, buf, n_glyphs),
                        4 => {
                            for g in buf.iter_mut() {
                                if let Some(v) = lookup(t, body, g.gid, n_glyphs) {
                                    g.gid = v;
                                }
                            }
                        }
                        _ => {}
                    }
                    if backwards {
                        buf.reverse();
                    }
                    buf.retain(|g| g.gid != DELETED);
                }
                if sub_len == 0 {
                    break;
                }
                sub += sub_len;
            }
            if len == 0 {
                break;
            }
            pos += len;
        }
        Some(())
    })();
    true
}

fn contextual(t: &[u8], body: usize, buf: &mut [GlyphInfo], n: u16) {
    (|| {
        let st = StateTable::parse(t, body)?;
        let subst = body + u32_at(t, body + 16)? as usize;
        let mut state = 0u16;
        let mut mark: Option<usize> = None;
        let mut i = 0usize;
        let mut steps = 0;
        while i <= buf.len() && steps < MAX_STEPS {
            steps += 1;
            let class = st.class(t, buf.get(i).map(|g| g.gid), n);
            let e = st.entries + st.entry(t, state, class)? as usize * 8;
            let (new_state, flags, mark_index, current_index) = (u16_at(t, e)?, u16_at(t, e + 2)?, u16_at(t, e + 4)?, u16_at(t, e + 6)?);
            let apply = |buf: &mut [GlyphInfo], at: usize, index: u16| {
                if index == 0xFFFF || at >= buf.len() {
                    return;
                }
                let table = u32_at(t, subst + index as usize * 4).map(|o| subst + o as usize);
                if let Some(v) = table.and_then(|tb| lookup(t, tb, buf[at].gid, n)) {
                    buf[at].gid = v;
                }
            };
            if let Some(m) = mark {
                apply(buf, m, mark_index);
            }
            // At the end of text there is no current glyph to substitute.
            apply(buf, i, current_index);
            if flags & 0x8000 != 0 && i < buf.len() {
                mark = Some(i);
            }
            state = new_state;
            if flags & 0x4000 == 0 || i == buf.len() {
                i += 1;
            }
        }
        Some(())
    })();
}

fn ligature(t: &[u8], body: usize, buf: &mut [GlyphInfo], n: u16) {
    (|| {
        let st = StateTable::parse(t, body)?;
        let actions = body + u32_at(t, body + 16)? as usize;
        let components = body + u32_at(t, body + 20)? as usize;
        let ligatures = body + u32_at(t, body + 24)? as usize;
        let mut stack: Vec<usize> = Vec::with_capacity(32);
        let mut state = 0u16;
        let mut i = 0usize;
        let mut steps = 0;
        while i <= buf.len() && steps < MAX_STEPS {
            steps += 1;
            let class = st.class(t, buf.get(i).map(|g| g.gid), n);
            let e = st.entries + st.entry(t, state, class)? as usize * 6;
            let (new_state, flags, mut action_index) = (u16_at(t, e)?, u16_at(t, e + 2)?, u16_at(t, e + 4)?);
            if flags & 0x8000 != 0 && i < buf.len() {
                // Never mark the same glyph twice (after a don't-advance step).
                if stack.last() == Some(&i) {
                    stack.pop();
                }
                if stack.len() == 64 {
                    stack.remove(0);
                }
                stack.push(i);
            }
            if flags & 0x2000 != 0 {
                // Walk down the component stack summing component values; a "store" (or the
                // last action) writes the ligature over that component and deletes those above it.
                let mut cursor = stack.len();
                let mut sum: u32 = 0;
                loop {
                    if cursor == 0 {
                        stack.clear();
                        break;
                    }
                    cursor -= 1;
                    let p = stack[cursor];
                    let action = u32_at(t, actions + action_index as usize * 4)?;
                    action_index = action_index.wrapping_add(1);
                    let last = action & 0x8000_0000 != 0;
                    let store = action & 0x4000_0000 != 0;
                    // A 30-bit signed offset into the component table.
                    let offset = ((action & 0x3FFF_FFFF) << 2) as i32 >> 2;
                    let ci = (buf.get(p)?.gid as i32).checked_add(offset)?;
                    sum = sum.wrapping_add(u16_at(t, components + usize::try_from(ci).ok()? * 2)? as u32);
                    if store || last {
                        buf[p].gid = u16_at(t, ligatures + sum as usize * 2)?;
                        while stack.len() > cursor + 1 {
                            if let Some(q) = stack.pop() {
                                buf[q].gid = DELETED;
                            }
                        }
                    }
                    if last {
                        break;
                    }
                }
            }
            state = new_state;
            if flags & 0x4000 == 0 || i == buf.len() {
                i += 1;
            }
        }
        Some(())
    })();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_formats() {
        // Format 8: first glyph 10, three values.
        let t = [0, 8, 0, 10, 0, 3, 0, 1, 0, 2, 0, 3];
        assert_eq!(lookup(&t, 0, 11, 100), Some(2));
        assert_eq!(lookup(&t, 0, 13, 100), None);
        // Format 2: one segment 5..=7 → 9.
        let t = [0, 2, 0, 6, 0, 1, 0, 6, 0, 0, 0, 0, 0, 7, 0, 5, 0, 9];
        assert_eq!(lookup(&t, 0, 6, 100), Some(9));
        assert_eq!(lookup(&t, 0, 8, 100), None);
        // Format 6: pairs (3 → 30), (4 → 40).
        let t = [0, 6, 0, 4, 0, 2, 0, 8, 0, 1, 0, 0, 0, 3, 0, 30, 0, 4, 0, 40];
        assert_eq!(lookup(&t, 0, 4, 100), Some(40));
    }
}

