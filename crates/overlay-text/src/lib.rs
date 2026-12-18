//! Media Overlay's text engine, in pure Rust (no Core Text, fontconfig or Pango): it lays out one
//! line of text as glyph outlines and colour bitmaps for a `Canvas` backend to fill.
//!
//! What it does:
//! - Reads fonts with fontations (`read-fonts`): TrueType and PostScript outlines from single fonts
//!   and collections, variable fonts included. Font files are memory-mapped; a malformed font
//!   fails quietly instead of panicking.
//! - Picks San Francisco on macOS and the desktop UI font on Linux, with the bundled Excalifont for
//!   [`FontFamily::Hand`], and falls back per character along Core Text's cascade (macOS) or the
//!   Noto families (Linux) for scripts and emoji the font lacks.
//! - Shapes each run with HarfRust (the HarfBuzz port: `GSUB`/`GPOS`, Apple `morx`, complex
//!   scripts), adds `trak` tracking, and orders runs with the Unicode bidi algorithm.
//! - Emoji come back as colour bitmaps from `sbix` (Apple) or `CBDT` (Noto).
//!
//! On macOS the results match Core Text's `CTLine` typographic bounds: see `examples/parity.rs`.
//! Not handled: vertical text, hinting.
//!
//! Scene space is points, y down. A run's origin is the start of its baseline.

mod blob;
mod cache;
mod fonts;
mod sfnt;
mod shape;
mod unicode;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock};

use overlay_core::geom::{Point, Rect};
use overlay_draw::{Font, Image, Path, TextMetrics};

use crate::cache::Lru;
use crate::sfnt::{Face, Instance};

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
    // The cache is keyed by a hash, so a hit costs no copy of `text`; the entry keeps the text and
    // style to rule out a collision.
    let style = (fonts::family_key(&font.family), font.size.to_bits(), font.weight, font.monospaced_digits);
    let mut hasher = DefaultHasher::new();
    (text, style).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(hit) = SHAPES.get(&key).filter(|e| e.style == style && e.text == text) {
        return hit.shaped.clone();
    }
    let shaped = Arc::new(shape::shape_uncached(text, font));
    SHAPES.insert(key, Arc::new(CachedShape { text: text.to_string(), style, shaped: shaped.clone() }));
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
    SHAPES.clear();
}

struct CachedShape {
    text: String,
    style: (u8, u64, u16, bool),
    shaped: Arc<ShapedText>,
}

static SHAPES: LazyLock<Lru<u64, Arc<CachedShape>>> = LazyLock::new(|| Lru::new(256));
type OutlineCache = Lru<(u32, u16), Option<Arc<Path>>>;
static OUTLINES: LazyLock<OutlineCache> = LazyLock::new(|| Lru::new(4096));
pub(crate) static BITMAPS: LazyLock<Lru<(u32, u16, u16), Option<Image>>> = LazyLock::new(|| Lru::new(256));

/// The outline of glyph `gid` at a variation instance, cached per (instance, glyph).
pub(crate) fn glyph_path(instance: &Instance, gid: u16) -> Option<Arc<Path>> {
    OUTLINES.get_or_insert_with((instance.id, gid), || instance.outline(gid).filter(|p| !p.is_empty()).map(Arc::new))
}

/// Whether `face` is one of Apple's San Francisco faces, whose weight axis follows NSFontWeight.
fn is_san_francisco(face: &Face) -> bool {
    cfg!(target_os = "macos")
        && face.postscript_name().map(|n| n.starts_with(".SF") || n.starts_with("SF")).unwrap_or(false)
}

/// The variation instance for `font` on `face`: weight on `wght`, the point size on `opsz`.
pub(crate) fn instance(face: &Face, font: &Font) -> Arc<Instance> {
    if !face.is_variable() {
        return face.instance(&[]);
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
    face.instance(&values)
}

#[cfg(test)]
mod tests;
