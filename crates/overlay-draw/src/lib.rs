//! The presentation layer, shared by every platform.
//!
//! Scenes draw through `Canvas` (one backend per platform: Core Graphics on macOS, Cairo on Linux)
//! and hand their layers to a `Compositor` (CALayers with real perspective on macOS, one flat canvas elsewhere).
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
pub use paint::{even_stops, stop, Affine, BlendMode, Color, CustomPaint, SpanShader, FillRule, LineCap, LineJoin, Paint, Path, PathEl, Shadow, Stop, StrokeStyle};
