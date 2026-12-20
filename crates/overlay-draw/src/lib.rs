//! The presentation layer, shared by every platform.
//!
//! Scenes draw through `Canvas` (`overlay-gpu`, on Vulkan) and hand their layers to a `Compositor` (GPU
//! textures with real perspective on Linux, CALayers on macOS, one flat canvas for the app icon).
//!
//! - `paint`, `canvas`, `compose`: the drawing vocabulary.
//! - `scene`: the floating record (CD or vinyl turntable), its scribble halo and the edge tab.
//! - `menubar`: the record shrunk into the menu bar / tray icon, and the dropdown card.
//! - `settings`, `sketch`: the hand-drawn settings page and its pen.

pub mod canvas;
pub mod compose;
pub mod icon;
pub mod menubar;
pub mod paint;
pub mod scene;
pub mod settings;
pub mod sketch;

pub use canvas::{fit_text, Canvas, Font, FontFamily, Image, TextMetrics};
pub use compose::{Compositor, FlatCompositor, LayerSpec, Response, Transform3D, View, ViewEvent};
pub use paint::{even_stops, sampled_stops, stop, Affine, BlendMode, Color, CustomPaint, DreamMaterial, Material, SpanShader, VinylMaterial, VINYL_CHANNELS, FillRule, LineCap, LineJoin, Paint, Path, PathEl, Shadow, Stop, StrokeStyle};

mod premultiply;

/// Keep Studio's temporary stroke weight out of pixel and outline comparisons.
#[cfg(test)]
static TUNING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
