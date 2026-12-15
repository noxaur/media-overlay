//! Share premultiplied sRGB pixels with Core Animation.
use objc2::runtime::AnyObject;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo};
use objc2_quartz_core::CALayer;
use overlay_core::geom::Rect;
use overlay_draw::Image;

/// Shows a finished picture as `layer`'s contents, at the scale it was drawn for `bounds` at.
pub fn set_contents(layer: &CALayer, img: Image, bounds: Rect) {
    let scale = img.width as f64 / bounds.width.ceil().max(1.0);
    let image = cg_image(img);
    // SAFETY: a CGImage is a valid CALayer contents object (CF types are toll-free bridged).
    let obj: &AnyObject = unsafe { &*(&*image as *const CGImage as *const AnyObject) };
    unsafe { layer.setContents(Some(obj)) };
    layer.setContentsScale(scale);
}

fn srgb() -> CFRetained<CGColorSpace> {
    thread_local! {
        static SPACE: CFRetained<CGColorSpace> =
            CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB })).expect("sRGB colour space");
    }
    SPACE.with(|s| s.clone())
}

/// The pixels as an image (premultiplied RGBA, sRGB).
pub(crate) fn cg_image(img: Image) -> CFRetained<CGImage> {
    let (w, h) = (img.width as usize, img.height as usize);
    // The image takes the pixels as they are (no copy): they are freed when Core Graphics lets go of them.
    let bytes: Box<Vec<u8>> = Box::new(std::sync::Arc::unwrap_or_clone(img.pixels).into_owned());
    let (ptr, len) = (bytes.as_ptr(), bytes.len());
    unsafe extern "C-unwind" fn release(info: *mut std::ffi::c_void, _data: std::ptr::NonNull<std::ffi::c_void>, _size: usize) {
        // SAFETY: `info` is the box handed over below, released exactly once.
        drop(unsafe { Box::from_raw(info as *mut Vec<u8>) });
    }
    // SAFETY: the data stays valid until `release` runs, which frees it.
    let provider = unsafe {
        CGDataProvider::with_data(
            Box::into_raw(bytes) as *mut std::ffi::c_void,
            ptr as *const std::ffi::c_void,
            len,
            Some(release),
        )
    }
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
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .expect("image from pixels")
}
