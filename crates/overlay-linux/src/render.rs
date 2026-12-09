//! Pictures for files and for the tray, drawn by overlay-gpu.

use overlay_draw::{Canvas, Image};

const NO_GPU: &str = "no Vulkan GPU to draw with";

/// Draws `size` points at `scale` pixels per point and writes it as a PNG (transparent where nothing is drawn).
pub fn write_png(path: &str, size: (f64, f64), scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Result<(), String> {
    let img = image(size.0, size.1, scale, draw).ok_or(NO_GPU)?;
    img.write_png(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))
}

/// A scene's layers composited as the overlay shows them, with their true perspective, written as a PNG.
pub fn write_scene_png(path: &str, size: overlay_core::geom::Size, scale: f64, scene: impl Fn(&mut dyn overlay_draw::Compositor)) -> Result<(), String> {
    let img = crate::gpu::with(|g| g.scene_image(size, scale, |c| scene(c))).flatten().ok_or(NO_GPU)?;
    img.write_png(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))
}

/// Draws `width × height` points with `draw` at `scale` pixels per point. None when the GPU can't draw.
pub fn image(width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Option<Image> {
    crate::gpu::with(|g| g.image(width, height, scale, draw)).flatten()
}
