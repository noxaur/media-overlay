//! One OpenType face: the table directory (inside a `.ttc` collection or a lone `.ttf`/`.otf`), the
//! fixed-size tables read up front (`head`, `hhea`, `maxp`, `OS/2`, `post`, `fvar`, `avar`), and
//! accessors for the rest.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crate::blob::Blob;
use crate::cmap::Cmap;
use crate::reader::{i16_at, slice, u16_at, u32_at, Reader};
use crate::var::{self, Axis};

pub type Tag = [u8; 4];

/// How the face stores its outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outlines {
    Glyf,
    Cff,
    Cff2,
    None,
}

/// The parts of `OS/2` the layout uses.
#[derive(Clone, Copy, Debug, Default)]
pub struct Os2 {
    pub weight_class: u16,
    pub fs_selection: u16,
    pub typo_ascender: i16,
    pub typo_descender: i16,
    pub typo_line_gap: i16,
    pub win_ascent: u16,
    pub win_descent: u16,
}

impl Os2 {
    pub fn use_typo_metrics(&self) -> bool {
        self.fs_selection & 0x80 != 0
    }
    pub fn italic(&self) -> bool {
        self.fs_selection & 0x01 != 0
    }
}

static NEXT_FACE_ID: AtomicU32 = AtomicU32::new(1);

/// A parsed font face. Cheap to share: the bytes stay in the (usually memory-mapped) blob.
pub struct Face {
    /// Unique per loaded face, for cache keys.
    pub id: u32,
    blob: Arc<Blob>,
    tables: Vec<(Tag, usize, usize)>,
    pub units_per_em: u16,
    pub loca_long: bool,
    pub num_glyphs: u16,
    pub num_h_metrics: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub mac_style: u16,
    pub os2: Option<Os2>,
    pub italic_angle: f32,
    pub is_fixed_pitch: bool,
    pub outlines: Outlines,
    pub axes: Vec<Axis>,
    avar: Vec<Vec<(f32, f32)>>,
    cmap: Option<Cmap>,
    ps_name: OnceLock<Option<String>>,
    pub(crate) layout: OnceLock<crate::layout::Layout>,
    pub(crate) cff: OnceLock<Option<crate::cff::Cff>>,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Face#{}({:?})", self.id, self.family_names().first())
    }
}

/// How many faces `data` holds: the collection's count, 1 for a single font, 0 when unrecognised.
pub fn face_count(data: &[u8]) -> u32 {
    match u32_at(data, 0) {
        Some(0x74746366) => u32_at(data, 8).unwrap_or(0).min(4096),
        Some(0x00010000 | 0x4F54544F | 0x74727565) => 1,
        _ => 0,
    }
}

impl Face {
    /// Parses face `index` of `blob`. None when the data isn't a usable font.
    pub fn parse(blob: Arc<Blob>, index: u32) -> Option<Face> {
        let data = blob.bytes();
        let offset = match u32_at(data, 0)? {
            0x74746366 => {
                if index >= u32_at(data, 8)? {
                    return None;
                }
                u32_at(data, 12 + index as usize * 4)? as usize
            }
            _ if index == 0 => 0,
            _ => return None,
        };
        let mut r = Reader::at(data, offset)?;
        let version = r.u32()?;
        if !matches!(version, 0x00010000 | 0x4F54544F | 0x74727565) {
            return None;
        }
        let n = r.u16()? as usize;
        r.skip(6)?;
        let mut tables = Vec::with_capacity(n);
        for _ in 0..n {
            let tag = r.tag()?;
            r.skip(4)?;
            let off = r.u32()? as usize;
            let len = r.u32()? as usize;
            if slice(data, off, len).is_some() {
                tables.push((tag, off, len));
            }
        }
        let find = |tag: &Tag| tables.iter().find(|t| &t.0 == tag).and_then(|&(_, o, l)| slice(data, o, l));

        let head = find(b"head")?;
        let units_per_em = u16_at(head, 18)?;
        if !(16..=16384).contains(&units_per_em) {
            return None;
        }
        let mac_style = u16_at(head, 44).unwrap_or(0);
        let loca_long = i16_at(head, 50).unwrap_or(0) == 1;
        let num_glyphs = find(b"maxp").and_then(|m| u16_at(m, 4)).unwrap_or(0);
        let hhea = find(b"hhea")?;
        let (ascender, descender, line_gap) = (i16_at(hhea, 4)?, i16_at(hhea, 6)?, i16_at(hhea, 8)?);
        let num_h_metrics = u16_at(hhea, 34)?;
        let os2 = find(b"OS/2").and_then(|t| {
            Some(Os2 {
                weight_class: u16_at(t, 4)?,
                fs_selection: u16_at(t, 62)?,
                typo_ascender: i16_at(t, 68)?,
                typo_descender: i16_at(t, 70)?,
                typo_line_gap: i16_at(t, 72)?,
                win_ascent: u16_at(t, 74).unwrap_or(0),
                win_descent: u16_at(t, 76).unwrap_or(0),
            })
        });
        let post = find(b"post");
        let italic_angle = post.and_then(|p| Reader::at(p, 4)?.fixed()).unwrap_or(0.0);
        let is_fixed_pitch = post.and_then(|p| u32_at(p, 12)).unwrap_or(0) != 0;
        let outlines = if find(b"glyf").is_some() && find(b"loca").is_some() {
            Outlines::Glyf
        } else if find(b"CFF ").is_some() {
            Outlines::Cff
        } else if find(b"CFF2").is_some() {
            Outlines::Cff2
        } else {
            Outlines::None
        };
        let axes = find(b"fvar").map(var::parse_fvar).unwrap_or_default();
        let avar = find(b"avar").map(|a| var::parse_avar(a, axes.len())).unwrap_or_default();
        let cmap = find(b"cmap").and_then(Cmap::parse);
        Some(Face {
            id: NEXT_FACE_ID.fetch_add(1, Ordering::Relaxed),
            blob: blob.clone(),
            tables,
            units_per_em,
            loca_long,
            num_glyphs,
            num_h_metrics,
            ascender,
            descender,
            line_gap,
            mac_style,
            os2,
            italic_angle,
            is_fixed_pitch,
            outlines,
            axes,
            avar,
            cmap,
            ps_name: OnceLock::new(),
            layout: OnceLock::new(),
            cff: OnceLock::new(),
        })
    }

    pub fn from_static(bytes: &'static [u8], index: u32) -> Option<Face> {
        Face::parse(Arc::new(Blob::Static(bytes)), index)
    }

    pub fn table(&self, tag: &Tag) -> Option<&[u8]> {
        let &(_, off, len) = self.tables.iter().find(|t| &t.0 == tag)?;
        slice(self.blob.bytes(), off, len)
    }

    pub fn has_table(&self, tag: &Tag) -> bool {
        self.tables.iter().any(|t| &t.0 == tag)
    }

    /// The glyph for `c`, or None (glyph 0 counts as missing).
    pub fn glyph_index(&self, c: char) -> Option<u16> {
        let cmap = self.cmap.as_ref()?;
        let g = cmap.lookup(self.table(b"cmap")?, c as u32)?;
        (g != 0 && g < self.num_glyphs.max(1)).then_some(g)
    }

    pub fn has_glyph(&self, c: char) -> bool {
        self.glyph_index(c).is_some()
    }

    /// Default advance in font units, from `hmtx`.
    pub fn advance(&self, gid: u16) -> u16 {
        let Some(hmtx) = self.table(b"hmtx") else { return 0 };
        let n = self.num_h_metrics.max(1);
        let i = gid.min(n - 1) as usize;
        u16_at(hmtx, i * 4).unwrap_or(0)
    }

    /// Left side bearing in font units, from `hmtx`.
    pub fn lsb(&self, gid: u16) -> i16 {
        let Some(hmtx) = self.table(b"hmtx") else { return 0 };
        let n = self.num_h_metrics as usize;
        if (gid as usize) < n {
            i16_at(hmtx, gid as usize * 4 + 2).unwrap_or(0)
        } else {
            i16_at(hmtx, n * 4 + (gid as usize - n) * 2).unwrap_or(0)
        }
    }

    /// Advance at a variation instance, in font units: `HVAR` when present, else `gvar`'s phantom points.
    pub fn varied_advance(&self, gid: u16, coords: &[i16]) -> f32 {
        let base = self.advance(gid) as f32;
        if coords.iter().all(|&c| c == 0) {
            return base;
        }
        if let Some(d) = self.table(b"HVAR").and_then(|h| var::hvar_advance_delta(h, gid, coords)) {
            return base + d;
        }
        if self.outlines == Outlines::Glyf && self.has_table(b"gvar") {
            if let Some(a) = crate::glyf::varied_advance(self, gid, coords) {
                return a;
            }
        }
        base
    }

    /// Normalized coordinates for user-space axis values (axes not listed stay at their default).
    pub fn coords_for(&self, values: &[(Tag, f32)]) -> Vec<i16> {
        if self.axes.is_empty() {
            return Vec::new();
        }
        self.axes
            .iter()
            .enumerate()
            .map(|(i, a)| match values.iter().find(|(t, _)| *t == a.tag) {
                Some(&(_, v)) => var::normalize(a, v, self.avar.get(i)),
                None => 0,
            })
            .collect()
    }

    pub fn axis(&self, tag: &Tag) -> Option<&Axis> {
        self.axes.iter().find(|a| &a.tag == tag)
    }

    /// (ascent, descent) in font units, both positive: `hhea`, or the typo metrics when
    /// `USE_TYPO_METRICS` is set, adjusted by `MVAR` at `coords`.
    pub fn line_metrics(&self, coords: &[i16]) -> (f32, f32) {
        let typo = self.os2.filter(|o| o.use_typo_metrics());
        let (mut asc, mut desc, tags) = match typo {
            Some(o) => (o.typo_ascender as f32, o.typo_descender as f32, (b"hasc", b"hdsc")),
            None => (self.ascender as f32, self.descender as f32, (b"hasc", b"hdsc")),
        };
        let tags = if typo.is_some() { (b"tasc", b"tdsc") } else { tags };
        if let Some(mvar) = self.table(b"MVAR").filter(|_| coords.iter().any(|&c| c != 0)) {
            asc += var::mvar_delta(mvar, tags.0, coords);
            desc += var::mvar_delta(mvar, tags.1, coords);
        }
        (asc, -desc)
    }

    pub fn weight_class(&self) -> u16 {
        self.os2.map(|o| o.weight_class).filter(|&w| w > 0).unwrap_or(if self.mac_style & 1 != 0 { 700 } else { 400 })
    }

    pub fn is_italic(&self) -> bool {
        self.os2.map(|o| o.italic()).unwrap_or(false) || self.mac_style & 2 != 0 || self.italic_angle != 0.0
    }

    /// Family names from the `name` table (typographic family first, then legacy family), all
    /// languages, deduplicated.
    pub fn family_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in [16u16, 1] {
            for n in self.names(id) {
                if !n.is_empty() && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// The PostScript name, when present.
    pub fn postscript_name(&self) -> Option<&str> {
        self.ps_name.get_or_init(|| self.names(6).into_iter().next()).as_deref()
    }

    /// Every string for `name_id`, English (US) first.
    pub fn names(&self, name_id: u16) -> Vec<String> {
        let Some(t) = self.table(b"name") else { return Vec::new() };
        let mut found: Vec<(u8, String)> = Vec::new();
        (|| {
            let mut r = Reader::new(t);
            r.skip(2)?;
            let count = r.u16()?;
            let storage = r.u16()? as usize;
            for _ in 0..count {
                let (platform, encoding, lang, id) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
                let (len, off) = (r.u16()? as usize, r.u16()? as usize);
                if id != name_id {
                    continue;
                }
                let Some(bytes) = slice(t, storage + off, len) else { continue };
                let s = match (platform, encoding) {
                    (0, _) | (3, 0) | (3, 1) | (3, 10) => {
                        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                        String::from_utf16_lossy(&units)
                    }
                    (1, 0) => bytes.iter().map(|&b| if b < 128 { b as char } else { mac_roman(b) }).collect(),
                    _ => continue,
                };
                let rank = match (platform, lang) {
                    (3, 0x409) => 0,
                    (1, 0) => 1,
                    (0, _) => 2,
                    _ => 3,
                };
                found.push((rank, s));
            }
            Some(())
        })();
        found.sort_by_key(|f| f.0);
        let mut out: Vec<String> = Vec::new();
        for (_, s) in found {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    pub(crate) fn layout(&self) -> &crate::layout::Layout {
        self.layout.get_or_init(|| crate::layout::Layout::parse(self))
    }
}

/// The upper half of Mac OS Roman, enough for family names.
fn mac_roman(b: u8) -> char {
    const HI: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
    HI.chars().nth(b as usize - 128).unwrap_or('?')
}
