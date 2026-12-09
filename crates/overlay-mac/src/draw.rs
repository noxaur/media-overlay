//! Where drawing meets the screen. Everything is drawn by overlay-gpu (Vulkan, on Metal through MoltenVK)
//! into pixels, through one renderer shared by the overlay's layers, the panels and the status icon. Core
//! Graphics only wraps those pixels as a CGImage, for a layer's contents or to put in a view.

use std::cell::RefCell;
use std::ptr;

use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGInterpolationQuality,
};
use overlay_draw::{Canvas, Compositor, Image};
use overlay_gpu::{DrawnLayer, Renderer};

enum Slot {
    Untried,
    Ready(Box<Renderer>),
    /// Couldn't start (or kept failing): nothing can be drawn.
    Off(String),
}

/// Times the renderer may be started again after failing (the GPU lost, say) before giving up.
const RESTARTS: u32 = 3;

thread_local! {
    static GPU: RefCell<Slot> = const { RefCell::new(Slot::Untried) };
    static RESTARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Starts the shared renderer, so a Mac without a usable GPU is told so before anything is shown.
pub fn start() -> Result<String, String> {
    GPU.with(|slot| {
        let mut slot = slot.borrow_mut();
        if matches!(*slot, Slot::Untried) {
            *slot = match Renderer::new() {
                Ok(r) => Slot::Ready(Box::new(r)),
                Err(e) => Slot::Off(e),
            };
        }
        match &*slot {
            Slot::Ready(r) => Ok(r.device_name().to_string()),
            Slot::Off(e) => Err(e.clone()),
            Slot::Untried => unreachable!(),
        }
    })
}

/// Runs `f` with the shared renderer. None when the GPU can't draw: a draw already under way on this
/// thread, the renderer gone, or `f` failing (the renderer is then started afresh next time).
fn with<R>(f: impl FnOnce(&mut Renderer) -> Result<R, String>) -> Option<R> {
    GPU.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        if matches!(*slot, Slot::Untried) {
            *slot = Renderer::new().map_or_else(Slot::Off, |r| Slot::Ready(Box::new(r)));
        }
        let Slot::Ready(r) = &mut *slot else { return None };
        match f(r) {
            Ok(v) => Some(v),
            Err(e) => {
                let n = RESTARTED.with(|c| c.replace(c.get() + 1)) + 1;
                eprintln!("media-overlay: GPU drawing failed: {e}; restarting the renderer ({n} of {RESTARTS})");
                *slot = if n <= RESTARTS { Slot::Untried } else { Slot::Off(e) };
                None
            }
        }
    })
}

/// Draws `width × height` points at `scale` pixels per point with `draw`, on a transparent canvas.
pub fn image(width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Option<Image> {
    with(|r| r.render_image(width, height, scale, draw))
}

/// The contents of a scene's layers, for Core Animation to place (see `Renderer::layers`).
pub fn layers(scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Option<Vec<DrawnLayer>> {
    with(|r| r.layers(scale, scene))
}

fn srgb() -> CFRetained<CGColorSpace> {
    thread_local! {
        static SPACE: CFRetained<CGColorSpace> =
            CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB })).expect("sRGB colour space");
    }
    SPACE.with(|s| s.clone())
}

/// The pixels as an image (premultiplied RGBA, sRGB).
pub fn cg_image(img: Image) -> CFRetained<CGImage> {
    let (w, h) = (img.width as usize, img.height as usize);
    // The image takes the pixels as they are (no copy): they are freed when Core Graphics lets go of them.
    let bytes: Box<Vec<u8>> = Box::new(std::sync::Arc::try_unwrap(img.pixels).unwrap_or_else(|shared| shared.as_ref().clone()));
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

/// Draws a `width × height` point view and puts it into the view's (unflipped) graphics context.
pub fn draw_in_context(ctx: &CGContext, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) {
    let Some(img) = image(width, height, scale, draw) else { return };
    let (pw, ph) = (img.width as f64, img.height as f64);
    let img = cg_image(img);
    // The canvas rounds up to whole pixels; draw it at its own size so nothing is resampled.
    let rect = CGRect::new(CGPoint::new(0.0, height - ph / scale), CGSize::new(pw / scale, ph / scale));
    CGContext::set_interpolation_quality(Some(ctx), CGInterpolationQuality::None);
    CGContext::draw_image(Some(ctx), rect, Some(&img));
}
