//! Character to glyph mapping (`cmap`): formats 4 (BMP segments) and 12 (full Unicode groups),
//! plus format 6 (trimmed) and symbol-encoded fonts. Format 14 (variation sequences) is ignored.

use crate::reader::{u16_at, u32_at, Reader};

/// The chosen subtable: its offset inside `cmap`, its format, and whether it is a symbol encoding.
#[derive(Clone, Copy, Debug)]
pub struct Cmap {
    offset: usize,
    format: u16,
    symbol: bool,
}

impl Cmap {
    /// Picks the best Unicode subtable: full repertoire (format 12) over BMP-only (format 4).
    pub fn parse(cmap: &[u8]) -> Option<Cmap> {
        let mut r = Reader::new(cmap);
        r.skip(2)?;
        let n = r.u16()?;
        let mut best: Option<(u8, Cmap)> = None;
        for _ in 0..n {
            let (platform, encoding, offset) = (r.u16()?, r.u16()?, r.u32()? as usize);
            let Some(format) = u16_at(cmap, offset) else { continue };
            let symbol = platform == 3 && encoding == 0;
            let unicode = matches!((platform, encoding), (0, _) | (3, 1) | (3, 10)) || symbol;
            if !unicode || !matches!(format, 4 | 6 | 12) {
                continue;
            }
            let rank = match (format, symbol) {
                (12, false) => 4,
                (4, false) => 3,
                (6, false) => 2,
                _ => 1,
            };
            if best.map(|b| rank > b.0).unwrap_or(true) {
                best = Some((rank, Cmap { offset, format, symbol }));
            }
        }
        best.map(|b| b.1)
    }

    pub fn lookup(&self, cmap: &[u8], c: u32) -> Option<u16> {
        let g = self.lookup_raw(cmap, c);
        if self.symbol && g.unwrap_or(0) == 0 && c < 0x100 {
            return self.lookup_raw(cmap, 0xF000 + c);
        }
        g
    }

    fn lookup_raw(&self, cmap: &[u8], c: u32) -> Option<u16> {
        let t = cmap.get(self.offset..)?;
        match self.format {
            4 => format4(t, c),
            6 => {
                let first = u16_at(t, 6)? as u32;
                let count = u16_at(t, 8)? as u32;
                let i = c.checked_sub(first).filter(|&i| i < count)?;
                u16_at(t, 10 + i as usize * 2)
            }
            12 => format12(t, c),
            _ => None,
        }
    }
}

fn format4(t: &[u8], c: u32) -> Option<u16> {
    if c > 0xFFFF {
        return None;
    }
    let c = c as u16;
    let segs = (u16_at(t, 6)? / 2) as usize;
    let ends = 14;
    let starts = ends + segs * 2 + 2;
    let deltas = starts + segs * 2;
    let ranges = deltas + segs * 2;
    // Binary search for the first segment whose end >= c.
    let (mut lo, mut hi) = (0usize, segs);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if u16_at(t, ends + mid * 2)? < c {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo >= segs {
        return None;
    }
    let start = u16_at(t, starts + lo * 2)?;
    if c < start {
        return None;
    }
    let delta = u16_at(t, deltas + lo * 2)?;
    let range_offset = u16_at(t, ranges + lo * 2)? as usize;
    if range_offset == 0 {
        return Some(c.wrapping_add(delta));
    }
    let at = ranges + lo * 2 + range_offset + (c - start) as usize * 2;
    let g = u16_at(t, at)?;
    (g != 0).then(|| g.wrapping_add(delta))
}

fn format12(t: &[u8], c: u32) -> Option<u16> {
    let n = u32_at(t, 12)? as usize;
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let base = 16 + mid * 12;
        let (start, end) = (u32_at(t, base)?, u32_at(t, base + 4)?);
        if c < start {
            hi = mid;
        } else if c > end {
            lo = mid + 1;
        } else {
            let g = u32_at(t, base + 8)?.checked_add(c - start)?;
            return u16::try_from(g).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cmap with one (3,1) format 4 subtable: 'A'..'C' → 10..12 by delta, 'a'..'b' through the
    /// glyph array → 20, 21, and the 0xFFFF terminator.
    fn sample_format4() -> Vec<u8> {
        let mut sub = Vec::new();
        let segs: [(u16, u16, i16, u16); 3] = [(0x41, 0x43, 10 - 0x41, 0), (0x61, 0x62, 0, 0), (0xFFFF, 0xFFFF, 1, 0)];
        let n = segs.len() as u16;
        let mut push = |v: u16| sub.extend_from_slice(&v.to_be_bytes());
        push(4);
        push(0); // length, patched below
        push(0);
        push(n * 2);
        push(0);
        push(0);
        push(0);
        for s in &segs {
            push(s.1);
        }
        push(0);
        for s in &segs {
            push(s.0);
        }
        for s in &segs {
            push(s.2 as u16);
        }
        // Range offsets: segment 1 points at the glyph array right after this array.
        push(0);
        push(4); // from its own slot: skip slot 1 and slot 2 → glyph array
        push(0);
        push(20);
        push(21);
        let len = sub.len() as u16;
        sub[2..4].copy_from_slice(&len.to_be_bytes());
        let mut cmap = vec![0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12];
        cmap.extend(sub);
        cmap
    }

    #[test]
    fn format4_delta_and_array() {
        let t = sample_format4();
        let c = Cmap::parse(&t).unwrap();
        assert_eq!(c.lookup(&t, 'A' as u32), Some(10));
        assert_eq!(c.lookup(&t, 'C' as u32), Some(12));
        assert_eq!(c.lookup(&t, 'a' as u32), Some(20));
        assert_eq!(c.lookup(&t, 'b' as u32), Some(21));
        assert_eq!(c.lookup(&t, 'D' as u32), None);
        assert_eq!(c.lookup(&t, 0x1F600), None);
    }

    #[test]
    fn format12_groups() {
        let mut t = vec![0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12];
        let mut sub = vec![0, 12, 0, 0, 0, 0, 0, 40, 0, 0, 0, 0, 0, 0, 0, 2];
        for (s, e, g) in [(0x20u32, 0x7Eu32, 1u32), (0x1F600, 0x1F64F, 500)] {
            sub.extend(s.to_be_bytes());
            sub.extend(e.to_be_bytes());
            sub.extend(g.to_be_bytes());
        }
        t.extend(sub);
        let c = Cmap::parse(&t).unwrap();
        assert_eq!(c.lookup(&t, 'A' as u32), Some(1 + 0x41 - 0x20));
        assert_eq!(c.lookup(&t, 0x1F601), Some(501));
        assert_eq!(c.lookup(&t, 0x1F650), None);
    }

    #[test]
    fn truncated_tables_do_not_panic() {
        let t = sample_format4();
        for n in 0..t.len() {
            if let Some(c) = Cmap::parse(&t[..n]) {
                for ch in ['A', 'a', 'z'] {
                    let _ = c.lookup(&t[..n], ch as u32);
                }
            }
        }
    }
}
