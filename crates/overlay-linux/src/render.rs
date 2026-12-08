//! Pixels to the screen and to files: overlay-gpu draws (overlay-raster when there is no GPU), and Cairo
//! only copies the result into GTK's surface.

use overlay_draw::{Canvas, Image};
use overlay_raster::RasterCanvas;

/// Draws `size` points at `scale` pixels per point and writes it as a PNG (transparent where nothing is drawn).
pub fn write_png(path: &str, size: (f64, f64), scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Result<(), String> {
    image(size.0, size.1, scale, draw).write_png(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))
}

/// A scene's layers composited as the overlay shows them (on the GPU, with their true perspective; on
/// the CPU, flattened onto one canvas), written as a PNG.
pub fn write_scene_png(path: &str, size: overlay_core::geom::Size, scale: f64, scene: impl Fn(&mut dyn overlay_draw::Compositor)) -> Result<(), String> {
    let gpu = crate::gpu::with(|g| g.scene_image(size, scale, |c| scene(c))).flatten();
    let img = gpu.unwrap_or_else(|| {
        let mut canvas = RasterCanvas::new(size.width, size.height, scale);
        scene(&mut overlay_draw::FlatCompositor::new(&mut canvas));
        canvas.into_image()
    });
    img.write_png(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))
}

/// Draws `width × height` points with `draw` at `scale` pixels per point: on the GPU when there is one.
pub fn image(width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Image {
    let mut draw = Some(draw);
    if let Some(Some(img)) = crate::gpu::with(|g| g.image(width, height, scale, |c| (draw.take().unwrap())(c))) {
        return img;
    }
    let mut canvas = RasterCanvas::new(width, height, scale);
    if let Some(d) = draw.take() {
        d(&mut canvas);
    }
    canvas.into_image()
}

/// Premultiplied RGBA as Cairo's ARGB32 (premultiplied BGRA in memory on little-endian machines).
pub fn argb32(img: &Image) -> Vec<u8> {
    let mut out = img.pixels.as_ref().clone();
    for p in out.as_chunks_mut::<4>().0.iter_mut() {
        if cfg!(target_endian = "little") {
            p.swap(0, 2);
        } else {
            p.rotate_right(1);
        }
    }
    out
}

/// Draws a `width × height` point frame with `draw` and paints it into `cr` (in points).
pub fn paint(cr: &cairo::Context, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) {
    let img = image(width, height, scale, draw);
    let (w, h) = (img.width as i32, img.height as i32);
    let Ok(s) = cairo::ImageSurface::create_for_data(argb32(&img), cairo::Format::ARgb32, w, h, w * 4) else { return };
    s.set_device_scale(scale, scale);
    let _ = cr.save();
    cr.set_operator(cairo::Operator::Source);
    if cr.set_source_surface(&s, 0.0, 0.0).is_ok() {
        let _ = cr.paint();
    }
    let _ = cr.restore();
}
