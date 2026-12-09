//! Bounds-checked big-endian reading. Every read returns `Option`, so a short or corrupt table
//! ends the parse quietly instead of panicking.

use std::cmp::Ordering;

/// A cursor over a byte slice.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    /// A reader starting `offset` bytes into `data`, or None when that is past the end.
    pub fn at(data: &'a [u8], offset: usize) -> Option<Self> {
        (offset <= data.len()).then_some(Reader { data, pos: offset })
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        let end = self.pos.checked_add(n)?;
        (end <= self.data.len()).then(|| self.pos = end)
    }

    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    pub fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }
    pub fn i8(&mut self) -> Option<i8> {
        self.u8().map(|v| v as i8)
    }
    pub fn u16(&mut self) -> Option<u16> {
        let b = self.bytes(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    pub fn u24(&mut self) -> Option<u32> {
        let b = self.bytes(3)?;
        Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        let b = self.bytes(4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    /// 16.16 fixed point.
    pub fn fixed(&mut self) -> Option<f32> {
        self.i32().map(|v| v as f32 / 65536.0)
    }
    /// 2.14 fixed point.
    pub fn f2dot14(&mut self) -> Option<f32> {
        self.i16().map(|v| v as f32 / 16384.0)
    }
    /// `n` consecutive big-endian `u16`s.
    pub fn u16s(&mut self, n: usize) -> Option<Vec<u16>> {
        (0..n).map(|_| self.u16()).collect()
    }
    pub fn tag(&mut self) -> Option<[u8; 4]> {
        let b = self.bytes(4)?;
        Some([b[0], b[1], b[2], b[3]])
    }
    /// An unsigned integer of `size` bytes (1 to 4), as used by CFF and delta-set maps.
    pub fn uint(&mut self, size: u8) -> Option<u32> {
        match size {
            1 => self.u8().map(u32::from),
            2 => self.u16().map(u32::from),
            3 => self.u24(),
            4 => self.u32(),
            _ => None,
        }
    }
}

/// Binary search over `n` sorted records, where `cmp(i)` orders record `i` against the target
/// (None when the record can't be read). Returns the index of the record that compares equal.
pub fn bsearch(n: usize, mut cmp: impl FnMut(usize) -> Option<Ordering>) -> Option<usize> {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        match cmp(mid)? {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Some(mid),
        }
    }
    None
}

/// How the record covering `start..=end` orders against `v`, for [`bsearch`] over ranges.
pub fn range_cmp<T: Ord>(v: T, start: T, end: T) -> Ordering {
    if v < start {
        Ordering::Greater
    } else if v > end {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

pub fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Reader::at(data, offset)?.u16()
}
pub fn i16_at(data: &[u8], offset: usize) -> Option<i16> {
    Reader::at(data, offset)?.i16()
}
pub fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Reader::at(data, offset)?.u32()
}

/// Entries `i` and `i + 1` of a `loca`-style offset array: `u32` byte offsets when `long`, else
/// `u16` word offsets (doubled into bytes).
pub fn offset_pair(t: &[u8], i: usize, long: bool) -> Option<(usize, usize)> {
    if long {
        Some((u32_at(t, i * 4)? as usize, u32_at(t, i * 4 + 4)? as usize))
    } else {
        Some((u16_at(t, i * 2)? as usize * 2, u16_at(t, i * 2 + 2)? as usize * 2))
    }
}

/// `data[offset..]`, or None when out of range.
pub fn tail(data: &[u8], offset: usize) -> Option<&[u8]> {
    data.get(offset..)
}

/// `data[offset..offset + len]`, or None when out of range.
pub fn slice(data: &[u8], offset: usize, len: usize) -> Option<&[u8]> {
    data.get(offset..offset.checked_add(len)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_bounds_checked() {
        let d = [0x12, 0x34, 0x56];
        let mut r = Reader::new(&d);
        assert_eq!(r.u16(), Some(0x1234));
        assert_eq!(r.u16(), None);
        assert_eq!(r.u8(), Some(0x56));
        assert_eq!(r.u8(), None);
        assert!(Reader::at(&d, 4).is_none());
        assert_eq!(u32_at(&d, usize::MAX), None);
        assert_eq!(slice(&d, usize::MAX, 2), None);
    }
}
