//! Where drawing meets the screen. Everything is drawn by overlay-raster into plain pixels; Core Graphics
//! is only used to wrap those pixels as a CGImage, for a layer's contents or to put in a view.

use std::ptr;

use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGInterpolationQuality,
};
use overlay_core::geom::Rect;
use overlay_draw::Canvas;
use overlay_raster::RasterCanvas;

fn srgb() -> CFRetained<CGColorSpace> {
    thread_local! {
        static SPACE: CFRetained<CGColorSpace> =
            CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB })).expect("sRGB colour space");
    }
    SPACE.with(|s| s.clone())
}

/// The canvas's pixels as an image (premultiplied RGBA, sRGB).
fn image_of(canvas: RasterCanvas) -> CFRetained<CGImage> {
    let (w, h) = (canvas.pixel_width() as usize, canvas.pixel_height() as usize);
    let pixels = canvas.into_image();
    // The image takes the pixels as they are (no copy): they are freed when Core Graphics lets go of them.
    let bytes: Box<Vec<u8>> = Box::new(std::sync::Arc::try_unwrap(pixels.pixels).unwrap_or_else(|shared| shared.as_ref().clone()));
    let (ptr, len) = (bytes.as_ptr(), bytes.len());
    unsafe extern "C-unwind" fn release(info: *mut std::ffi::c_void, _data: std::ptr::NonNull<std::ffi::c_void>, _size: usize) {
        // SAFETY: `info` is the box handed over below, released exactly once.
        drop(unsafe { Box::from_raw(info as *mut Vec<u8>) });
    }
    // SAFETY: the data stays valid until `release` runs, which frees it.
    let provider = unsafe { CGDataProvider::with_data(Box::into_raw(bytes) as *mut std::ffi::c_void, ptr as *const std::ffi::c_void, len, Some(release)) }
        .expect("data provider");
    unsafe {
        CGImage::new(
            w,
            h,
            8,
            32,
            w * 4,
            Some(&srgb()),
            CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0),
            Some(&provider),
            ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .expect("image from pixels")
}

/// Draws one layer's contents: `draw` paints in scene coordinates, so the canvas is shifted to `bounds`.
pub fn layer_image(bounds: Rect, scale: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) -> CFRetained<CGImage> {
    let mut c = RasterCanvas::new(bounds.width.ceil().max(1.0), bounds.height.ceil().max(1.0), scale);
    c.translate(-bounds.x, -bounds.y);
    draw(&mut c);
    image_of(c)
}

/// Draws a `width × height` point view and puts it into the view's (unflipped) graphics context.
pub fn draw_in_context(ctx: &CGContext, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) {
    let mut c = RasterCanvas::new(width, height, scale);
    draw(&mut c);
    let (pw, ph) = (c.pixel_width() as f64, c.pixel_height() as f64);
    let img = image_of(c);
    // The canvas rounds up to whole pixels; draw it at its own size so nothing is resampled.
    let rect = CGRect::new(CGPoint::new(0.0, height - ph / scale), CGSize::new(pw / scale, ph / scale));
    CGContext::set_interpolation_quality(Some(ctx), CGInterpolationQuality::None);
    CGContext::draw_image(Some(ctx), rect, Some(&img));
}
