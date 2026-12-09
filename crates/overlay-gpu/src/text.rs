//! Text as shapes: overlay-text lays the line out, and its glyph outlines are filled like any other path.
//! Colour glyphs (emoji) come as bitmaps and are drawn as images.

use std::sync::Arc;

use overlay_core::geom::Rect;
use overlay_draw::{Affine, Font, Image, Path, PathEl, TextMetrics};
use overlay_text::{PlacedGlyph, ShapedText};

/// A line of text ready to draw, in points relative to its origin on the baseline.
#[derive(Default)]
pub struct Run {
    pub outline: Path,
    pub bitmaps: Vec<(Image, Rect)>,
    /// What was laid out, for keying caches.
    pub shaped: Option<Arc<ShapedText>>,
}

pub fn measure(text: &str, font: &Font) -> TextMetrics {
    overlay_text::measure(text, font)
}

pub fn layout(text: &str, font: &Font) -> Run {
    let shaped = overlay_text::shape(text, font);
    let mut run = Run::default();
    for g in &shaped.glyphs {
        match g {
            PlacedGlyph::Outline { path, pen, size } => {
                let t = Affine::scale(*size, *size).then(Affine::translate(pen.x, pen.y));
                run.outline.els.extend(path.els.iter().map(|e| match *e {
                    PathEl::MoveTo(p) => PathEl::MoveTo(t.apply(p)),
                    PathEl::LineTo(p) => PathEl::LineTo(t.apply(p)),
                    PathEl::QuadTo(c, p) => PathEl::QuadTo(t.apply(c), t.apply(p)),
                    PathEl::CubicTo(a, b, p) => PathEl::CubicTo(t.apply(a), t.apply(b), t.apply(p)),
                    PathEl::Close => PathEl::Close,
                }));
            }
            PlacedGlyph::Bitmap { image, rect } => run.bitmaps.push((image.clone(), *rect)),
        }
    }
    run.shaped = Some(shaped);
    run
}
