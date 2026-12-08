//! Media Overlay's text engine, in pure Rust: it reads OpenType fonts itself (no Core Text,
//! fontconfig or Pango) and lays out one line of text as glyph outlines and colour bitmaps for a
//! `Canvas` backend to fill.
//!
//! What it does:
//! - Reads TrueType (`glyf`) and PostScript (`CFF `, `CFF2`) outlines from single fonts and
//!   collections, including variable fonts (`fvar`, `avar`, `gvar`, `HVAR`, `MVAR`). Font files
//!   are memory-mapped; a malformed font fails quietly instead of panicking.
//! - Picks San Francisco on macOS and the desktop UI font on Linux, with the bundled Excalifont for
//!   [`FontFamily::Hand`], and falls back per character along Core Text's cascade (macOS) or the
//!   Noto families (Linux) for scripts and emoji the font lacks.
//! - Lays out with `cmap`, `GSUB` (default features and `tnum`), Apple `morx` for AAT fonts such as
//!   Apple Color Emoji, `GPOS` kerning and mark attachment, `trak` tracking, Arabic joining forms,
//!   and a simplified bidi algorithm for right-to-left text.
//! - Emoji come back as colour bitmaps from `sbix` (Apple) or `CBDT` (Noto).
//!
//! On macOS the results match Core Text's `CTLine` typographic bounds: see `examples/parity.rs`.
//! Not handled: Indic reordering and conjuncts, vertical text, hinting.
//!
//! Scene space is points, y down. A run's origin is the start of its baseline.

mod bitmap;
mod blob;
mod cache;
mod cff;
mod cmap;
mod compose;
mod fonts;
mod glyf;
mod gsub;
mod layout;
mod morx;
mod reader;
mod sfnt;
mod shape;
mod unicode;
mod var;

pub mod inspect;

use std::sync::{Arc, Mutex, OnceLock};

use overlay_core::geom::{Point, Rect};
use overlay_draw::{Font, FontFamily, Image, Path, TextMetrics};

use crate::cache::Lru;
use crate::sfnt::Face;

/// A laid-out line: its metrics and its glyphs, positioned relative to the run origin.
#[derive(Debug, Default)]
pub struct ShapedText {
    pub metrics: TextMetrics,
    pub glyphs: Vec<PlacedGlyph>,
}

#[derive(Clone, Debug)]
pub enum PlacedGlyph {
    /// Outline at 1 unit = 1 em, y down, origin at the glyph's pen position on the baseline.
    /// To draw: translate(run_origin + pen) then scale(size, size) then fill NonZero.
    Outline { path: Arc<Path>, pen: Point, size: f64 },
    /// A colour bitmap glyph (emoji), with its rect in points relative to the run origin (the baseline at y = 0).
    Bitmap { image: Image, rect: Rect },
}

/// Lays out `text` in `font`. Results are cached (the 256 most recently used).
pub fn shape(text: &str, font: &Font) -> Arc<ShapedText> {
    type Key = (String, u8, u64, u16, bool);
    let key: Key = (
        text.to_string(),
        match font.family {
            FontFamily::System => 0,
            FontFamily::Rounded => 1,
            FontFamily::Hand => 2,
        },
        font.size.to_bits(),
        font.weight,
        font.monospaced_digits,
    );
    if let Some(hit) = shape_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit;
    }
    let shaped = Arc::new(shape::shape_uncached(text, font));
    shape_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, shaped.clone());
    shaped
}

/// The advance width and line ascent/descent of `text` in `font` (zero for empty text).
pub fn measure(text: &str, font: &Font) -> TextMetrics {
    if text.is_empty() {
        return TextMetrics::default();
    }
    shape(text, font).metrics
}

/// The desktop's UI font family on Linux (e.g. "Cantarell 11" from GTK settings), used for
/// [`FontFamily::System`] and [`FontFamily::Rounded`]. Ignored on macOS, which always uses San Francisco.
pub fn set_ui_family(family: &str) {
    fonts::set_ui_family(family);
    shape_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

type ShapeCache = Mutex<Lru<(String, u8, u64, u16, bool), Arc<ShapedText>>>;

fn shape_cache() -> &'static ShapeCache {
    static C: OnceLock<ShapeCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Lru::new(256)))
}

type OutlineCache = Mutex<Lru<(u32, u16, Vec<i16>), Option<Arc<Path>>>>;

fn outline_cache() -> &'static OutlineCache {
    static C: OnceLock<OutlineCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Lru::new(4096)))
}

type BitmapCache = Mutex<Lru<(u32, u16, u16), Option<Image>>>;

pub(crate) fn bitmap_cache() -> &'static BitmapCache {
    static C: OnceLock<BitmapCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Lru::new(256)))
}

/// The outline of glyph `gid` at a variation instance, cached per (face, glyph, instance).
pub(crate) fn glyph_path(face: &Face, gid: u16, coords: &[i16]) -> Option<Arc<Path>> {
    let key = (face.id, gid, coords.to_vec());
    if let Some(hit) = outline_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit;
    }
    let path = match face.outlines {
        sfnt::Outlines::Glyf => glyf::outline(face, gid, coords),
        sfnt::Outlines::Cff | sfnt::Outlines::Cff2 => cff::outline(face, gid, coords),
        sfnt::Outlines::None => None,
    }
    .filter(|p| !p.is_empty())
    .map(Arc::new);
    outline_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, path.clone());
    path
}

/// Whether `face` is one of Apple's San Francisco faces, whose weight axis follows NSFontWeight.
fn is_san_francisco(face: &Face) -> bool {
    cfg!(target_os = "macos")
        && face.postscript_name().map(|n| n.starts_with(".SF") || n.starts_with("SF")).unwrap_or(false)
}

/// The variation instance for `font` on `face`: weight on `wght`, the point size on `opsz`.
pub(crate) fn instance(face: &Face, font: &Font) -> Vec<i16> {
    if face.axes.is_empty() {
        return Vec::new();
    }
    let weight = if is_san_francisco(face) {
        fonts::sf_weight(font.weight, face.postscript_name().is_some_and(|n| n.contains("Rounded")))
    } else {
        font.weight as f32
    };
    // Core Text sets optical size for San Francisco only (through the system font descriptor);
    // elsewhere it is the typographically sound default.
    let opsz = (!cfg!(target_os = "macos") || is_san_francisco(face)).then_some((*b"opsz", font.size.max(0.5) as f32));
    let values: Vec<([u8; 4], f32)> = std::iter::once((*b"wght", weight)).chain(opsz).collect();
    face.coords_for(&values)
}

#[cfg(test)]
mod tests;
