//! Colour bitmap glyphs (emoji): Apple's `sbix` and Google's `CBDT`/`CBLC`. Only the bytes of the
//! chosen strike and glyph are touched, so a memory-mapped 200 MB font stays cheap.

use crate::reader::{slice, u16_at, u32_at, Reader};
use crate::sfnt::Face;

/// A bitmap glyph's encoded image and where it sits, in pixels at `ppem` (y up from the baseline).
pub struct RawBitmap<'a> {
    pub data: &'a [u8],
    pub ppem: u16,
    /// Left edge and bottom edge relative to the pen on the baseline, pixels.
    pub left: f32,
    pub bottom: f32,
    /// Size in pixels when the format records it (CBDT); sbix takes it from the decoded image.
    pub size: Option<(f32, f32)>,
}

pub fn has_bitmaps(face: &Face) -> bool {
    face.has_table(b"sbix") || (face.has_table(b"CBDT") && face.has_table(b"CBLC"))
}

/// Picks the strike closest to `want` pixels per em, preferring larger ones.
fn pick(ppems: &[u16], want: f64) -> Option<usize> {
    let score = |p: u16| {
        let p = p as f64;
        if p >= want {
            p - want
        } else {
            (want - p) * 4.0
        }
    };
    (0..ppems.len()).min_by(|&a, &b| score(ppems[a]).total_cmp(&score(ppems[b])))
}

pub fn raw<'a>(face: &'a Face, gid: u16, want_ppem: f64) -> Option<RawBitmap<'a>> {
    if let Some(sbix) = face.table(b"sbix") {
        return sbix_glyph(sbix, face.num_glyphs, gid, want_ppem);
    }
    cbdt_glyph(face.table(b"CBLC")?, face.table(b"CBDT")?, gid, want_ppem)
}

fn sbix_glyph(t: &[u8], num_glyphs: u16, gid: u16, want: f64) -> Option<RawBitmap<'_>> {
    let n = (u32_at(t, 4)? as usize).min(256);
    let strikes: Vec<usize> = (0..n).filter_map(|i| u32_at(t, 8 + i * 4).map(|o| o as usize)).collect();
    let ppems: Vec<u16> = strikes.iter().map(|&s| u16_at(t, s).unwrap_or(0)).collect();
    let mut order: Vec<usize> = (0..strikes.len()).collect();
    let best = pick(&ppems, want)?;
    order.sort_by_key(|&i| if i == best { 0 } else { 1 });
    // Fall back to other strikes when the best one has no image for this glyph.
    for i in order {
        let strike = strikes[i];
        let mut g = gid;
        for _ in 0..2 {
            if g >= num_glyphs {
                break;
            }
            let a = u32_at(t, strike + 4 + g as usize * 4)? as usize;
            let b = u32_at(t, strike + 8 + g as usize * 4)? as usize;
            if b <= a + 8 {
                break;
            }
            let rec = slice(t, strike + a, b - a)?;
            let (ox, oy) = (u16_at(rec, 0)? as i16, u16_at(rec, 2)? as i16);
            let kind = rec.get(4..8)?;
            if kind == b"dupe" {
                g = u16_at(rec, 8)?;
                continue;
            }
            if kind == b"png " || kind == b"jpg " || kind == b"tiff" {
                return Some(RawBitmap { data: &rec[8..], ppem: ppems[i], left: ox as f32, bottom: oy as f32, size: None });
            }
            break;
        }
    }
    None
}

fn cbdt_glyph<'a>(cblc: &[u8], cbdt: &'a [u8], gid: u16, want: f64) -> Option<RawBitmap<'a>> {
    let n = (u32_at(cblc, 4)? as usize).min(256);
    let sizes: Vec<usize> = (0..n).map(|i| 8 + i * 48).collect();
    let covers = |s: usize| -> bool {
        let start = u16_at(cblc, s + 40).unwrap_or(1);
        let end = u16_at(cblc, s + 42).unwrap_or(0);
        gid >= start && gid <= end
    };
    let candidates: Vec<usize> = sizes.into_iter().filter(|&s| covers(s)).collect();
    let ppems: Vec<u16> = candidates.iter().map(|&s| *cblc.get(s + 45).unwrap_or(&0) as u16).collect();
    let best = candidates[pick(&ppems, want)?];
    let ppem = *cblc.get(best + 45)? as u16;
    let array = u32_at(cblc, best)? as usize;
    let count = u32_at(cblc, best + 8)? as usize;
    for i in 0..count.min(4096) {
        let e = array + i * 8;
        let (first, last) = (u16_at(cblc, e)?, u16_at(cblc, e + 2)?);
        if gid < first || gid > last {
            continue;
        }
        let sub = array + u32_at(cblc, e + 4)? as usize;
        let mut r = Reader::at(cblc, sub)?;
        let index_format = r.u16()?;
        let image_format = r.u16()?;
        let data_off = r.u32()? as usize;
        let k = (gid - first) as usize;
        let mut big_metrics = None;
        let (start, end) = match index_format {
            1 => (u32_at(cblc, sub + 8 + k * 4)? as usize, u32_at(cblc, sub + 12 + k * 4)? as usize),
            3 => (u16_at(cblc, sub + 8 + k * 2)? as usize, u16_at(cblc, sub + 10 + k * 2)? as usize),
            2 => {
                let size = u32_at(cblc, sub + 8)? as usize;
                big_metrics = Some(sub + 12);
                (k * size, (k + 1) * size)
            }
            4 => {
                let n = u32_at(cblc, sub + 8)? as usize;
                let mut found = None;
                for j in 0..n.min(65536) {
                    if u16_at(cblc, sub + 12 + j * 4)? == gid {
                        found = Some((u16_at(cblc, sub + 14 + j * 4)? as usize, u16_at(cblc, sub + 18 + j * 4)? as usize));
                        break;
                    }
                }
                found?
            }
            5 => {
                let size = u32_at(cblc, sub + 8)? as usize;
                big_metrics = Some(sub + 12);
                let n = u32_at(cblc, sub + 20)? as usize;
                let j = (0..n.min(65536)).find(|&j| u16_at(cblc, sub + 24 + j * 2) == Some(gid))?;
                (j * size, (j + 1) * size)
            }
            _ => return None,
        };
        if end <= start {
            return None;
        }
        let rec = slice(cbdt, data_off + start, end - start)?;
        // (height, width, bearingX, bearingY) and where the PNG length sits.
        let (m, png_at) = match image_format {
            17 => (rec, 5),
            18 => (rec, 8),
            19 => (cblc.get(big_metrics?..)?, 0),
            _ => return None,
        };
        let (h, w, bx, by) = (*m.first()? as f32, *m.get(1)? as f32, *m.get(2)? as i8 as f32, *m.get(3)? as i8 as f32);
        let len = u32_at(rec, png_at)? as usize;
        let data = slice(rec, png_at + 4, len)?;
        return Some(RawBitmap { data, ppem, left: bx, bottom: by - h, size: Some((w, h)) });
    }
    None
}
