//! Pixels to the screen and to files: overlay-raster draws, Cairo only copies the result into GTK's surface.

use overlay_raster::RasterCanvas;

/// Draws `size` points of scene at `scale` pixels per point and writes it as a PNG (transparent where nothing is drawn).
pub fn write_png(path: &str, size: (f64, f64), scale: f64, draw: impl FnOnce(&mut RasterCanvas)) -> Result<(), String> {
    let mut canvas = RasterCanvas::new(size.0, size.1, scale);
    draw(&mut canvas);
    canvas.write_png(path).map_err(|e| format!("{path}: {e}"))
}

/// A Cairo image surface holding the canvas's pixels, `scale` pixels per point.
pub fn surface(canvas: &RasterCanvas, scale: f64) -> Option<cairo::ImageSurface> {
    let (w, h) = (canvas.pixel_width() as i32, canvas.pixel_height() as i32);
    // Cairo's ARGB32 is premultiplied BGRA in memory on little-endian machines, and ARGB on big-endian ones.
    let data = if cfg!(target_endian = "little") { canvas.pixels_bgra() } else { canvas.pixels_argb() };
    let s = cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, w, h, w * 4).ok()?;
    s.set_device_scale(scale, scale);
    Some(s)
}

/// Draws a `width × height` point frame with `draw` and paints it into `cr` (in points).
pub fn paint(cr: &cairo::Context, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut RasterCanvas)) {
    let mut canvas = RasterCanvas::new(width, height, scale);
    draw(&mut canvas);
    let Some(s) = surface(&canvas, scale) else { return };
    let _ = cr.save();
    cr.set_operator(cairo::Operator::Source);
    if cr.set_source_surface(&s, 0.0, 0.0).is_ok() {
        let _ = cr.paint();
    }
    let _ = cr.restore();
}
