//! Lower-level access to faces and glyphs, for tests and dev tools (parity checks, previews).
//! The app itself only needs [`crate::shape`] and [`crate::measure`].

use std::path::Path;
use std::sync::Arc;

use overlay_draw::{Font, Path as Outline};

pub use crate::fonts::Entry as InstalledFace;
pub use crate::sfnt::{Face, Outlines};

/// Opens face `index` of a font file (memory-mapped).
pub fn load_face(path: &Path, index: u32) -> Option<Arc<Face>> {
    let blob = Arc::new(crate::blob::Blob::open(path)?);
    Face::parse(blob, index).map(Arc::new)
}

/// Parses a face from bytes held in memory.
pub fn face_from_bytes(bytes: Vec<u8>, index: u32) -> Option<Arc<Face>> {
    Face::parse(Arc::new(crate::blob::Blob::Owned(bytes)), index).map(Arc::new)
}

/// How many faces a font file's bytes hold.
pub fn face_count(bytes: &[u8]) -> u32 {
    crate::sfnt::face_count(bytes)
}

/// The face `font` starts with.
pub fn primary_face(font: &Font) -> Option<Arc<Face>> {
    crate::fonts::primary(font)
}

/// The fallback face chosen for `c` when the primary face lacks it.
pub fn fallback_face(c: char, font: &Font) -> Option<Arc<Face>> {
    crate::fonts::fallback(c, font, false).map(|p| p.face)
}

/// The variation coordinates (2.14 fixed point, normalized) used for `font` on `face`.
pub fn instance(face: &Face, font: &Font) -> Vec<i16> {
    crate::instance(face, font)
}

/// Normalized coordinates for explicit user-space axis values, e.g. `[(*b"wght", 700.0)]`.
pub fn coords(face: &Face, values: &[([u8; 4], f32)]) -> Vec<i16> {
    face.coords_for(values)
}

/// The glyph outline at 1 unit = 1 em, y down.
pub fn glyph_outline(face: &Face, gid: u16, coords: &[i16]) -> Option<Arc<Outline>> {
    crate::glyph_path(face, gid, coords)
}

/// Whether `gid` is a TrueType composite glyph.
pub fn is_composite(face: &Face, gid: u16) -> bool {
    face.is_composite(gid)
}

/// The advance in font units at `coords`.
pub fn advance(face: &Face, gid: u16, coords: &[i16]) -> f32 {
    face.varied_advance(gid, coords)
}

/// `text` shaped in `face` by HarfRust at its default instance, with tabular digits when
/// `tabular`: each glyph and its advance in font units.
pub fn shape_in(face: &Face, text: &str, tabular: bool) -> Vec<(u16, i32)> {
    let mut buf = harfrust::Buffer::new();
    buf.push_str(text);
    buf.guess_segment_properties();
    let tnum = [harfrust::Feature::new(harfrust::Tag::new(b"tnum"), 1, ..)];
    let options = harfrust::ShapeOptions::new().features(if tabular { &tnum } else { &[] });
    if harfrust::shape(&harfrust::ShaperFont::new(face.font()), &mut buf, options).is_err() {
        return Vec::new();
    }
    buf.glyph_infos().iter().zip(buf.glyph_positions()).map(|(i, p)| (i.glyph_id as u16, p.x_advance)).collect()
}

/// The `trak` tracking at `size` points, in font units per glyph.
pub fn tracking(face: &Face, size: f64) -> f32 {
    face.tracking(size)
}

/// Whether the face has colour bitmap glyphs (sbix or CBDT).
pub fn has_bitmaps(face: &Face) -> bool {
    face.has_bitmaps()
}

/// Where a bitmap glyph's image sits, in pixels at the strike's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BitmapPlacement {
    pub ppem: u16,
    /// Left and bottom edges relative to the pen on the baseline (y up).
    pub left: f32,
    pub bottom: f32,
    /// Width and height when the format records them (CBDT); sbix takes them from the image.
    pub size: Option<(f32, f32)>,
}

/// The placement of the bitmap for `gid` in the strike nearest `ppem`.
pub fn bitmap_placement(face: &Face, gid: u16, ppem: f64) -> Option<BitmapPlacement> {
    let raw = face.bitmap(gid, ppem)?;
    Some(BitmapPlacement { ppem: raw.ppem, left: raw.left, bottom: raw.bottom, size: raw.size })
}

/// Every indexed installed face (built on first use).
pub fn installed() -> Arc<Vec<InstalledFace>> {
    crate::fonts::index()
}
