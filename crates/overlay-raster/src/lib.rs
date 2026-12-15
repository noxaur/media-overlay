//! Media Overlay's renderer, in plain Rust: overlay-draw's `Canvas` on a buffer of pixels.
//!
//! Nothing here asks the system for anything. Paths are flattened to lines (`flatten`), strokes become
//! fills (`stroke`), and fills become exact per-pixel area coverage (`raster`). Coverage is painted with a
//! colour, gradient or image (`shade`) under any of the blend modes (`blend`). Blurs and shadows blur a
//! coverage mask (`blur`), layers are offscreen surfaces, and text is glyph outlines filled like any shape.
//! The platform only gets the finished pixels to show.

pub mod blend;
pub mod blur;
pub mod cache;
pub mod canvas;
pub use overlay_draw::flatten;
pub mod raster;
pub mod shade;
pub use overlay_draw::stroke;
pub mod text;

pub use canvas::{render_png, RasterCanvas};
