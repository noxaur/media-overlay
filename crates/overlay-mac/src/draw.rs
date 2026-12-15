//! The Vulkan renderer shares its finished overlay surface with Core Animation. Panels and
//! the status icon still use CGImages. A batch can contain both kinds of output.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use objc2::runtime::AnyObject;
use objc2_app_kit::NSAppearanceCustomization;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo};
use objc2_quartz_core::CALayer;
use overlay_core::geom::Rect;
use overlay_draw::{Compositor, Image, LayerSpec};
use overlay_gpu::{DrawnLayer, Output, Presented, Renderer};

use crate::canvas_view::CanvasView;
use crate::layers::LayerCompositor;
use crate::util::{is_dark, on_main, on_main_after};

enum Slot {
    Untried,
    Ready(Box<Renderer>),
    /// Couldn't start (or kept failing): nothing can be drawn.
    Off(String),
}

/// Times the renderer may be started again after failing (the GPU lost, say) before giving up.
const RESTARTS: u32 = 3;
/// How often a batch on the GPU is looked in on, in seconds.
const POLL: f64 = 0.002;

/// The views that draw through the renderer, and which of them asked to be drawn.
#[derive(Default)]
struct Views {
    by_id: HashMap<&'static str, objc2::rc::Weak<CanvasView>>,
    dirty: Vec<&'static str>,
}

thread_local! {
    static GPU: RefCell<Slot> = const { RefCell::new(Slot::Untried) };
    static RESTARTED: Cell<u32> = const { Cell::new(0) };
    /// Set when the renderer was started afresh: everything it kept is gone and is drawn again.
    static LOST: Cell<bool> = const { Cell::new(false) };
    static VIEWS: RefCell<Views> = RefCell::new(Views::default());
    static OVERLAY: RefCell<std::rc::Weak<RefCell<LayerCompositor>>> = const { RefCell::new(std::rc::Weak::new()) };
    static PUMP_QUEUED: Cell<bool> = const { Cell::new(false) };
    static POLL_QUEUED: Cell<bool> = const { Cell::new(false) };
    static IN_FRAME: Cell<bool> = const { Cell::new(false) };
    static NEXT_VIEW: Cell<u32> = const { Cell::new(0) };
}

/// Starts the shared renderer, so a Mac without a usable GPU is told so before anything is shown.
pub fn start() -> Result<String, String> {
    with(|r| Ok(r.device_name().to_string())).ok_or_else(|| {
        GPU.with(|slot| match &*slot.borrow() {
            Slot::Off(e) => e.clone(),
            _ => "the renderer could not start".to_string(),
        })
    })
}

/// Runs `f` with the shared renderer. None when the GPU can't draw: a draw already under way on this
/// thread, the renderer gone, or `f` failing (the renderer is then started afresh next time).
fn with<R>(f: impl FnOnce(&mut Renderer) -> Result<R, String>) -> Option<R> {
    GPU.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        if matches!(*slot, Slot::Untried) {
            *slot = Renderer::new().map_or_else(Slot::Off, |mut r| {
                r.record_dev_run();
                Slot::Ready(Box::new(r))
            });
        }
        let Slot::Ready(r) = &mut *slot else { return None };
        match f(r) {
            Ok(v) => Some(v),
            Err(e) => {
                let n = RESTARTED.with(|c| c.replace(c.get() + 1)) + 1;
                eprintln!("media-overlay: GPU drawing failed: {e}; restarting the renderer ({n} of {RESTARTS})");
                *slot = if n <= RESTARTS { Slot::Untried } else { Slot::Off(e) };
                LOST.with(|l| l.set(n <= RESTARTS));
                None
            }
        }
    })
}

/// Gives a view a name to draw under; it is drawn whenever it calls `request`.
pub fn register(view: &CanvasView) -> &'static str {
    let n = NEXT_VIEW.with(|c| c.replace(c.get() + 1));
    // One name per view made, for the life of the app: there are a handful.
    let id: &'static str = Box::leak(format!("view-{n}").into_boxed_str());
    VIEWS.with(|v| {
        let mut views = v.borrow_mut();
        views.by_id.retain(|_, w| w.load().is_some());
        views.by_id.insert(id, objc2::rc::Weak::from(view));
    });
    id
}

/// Asks for the view called `id` to be drawn: with the overlay's next frame, or straight after this turn
/// of the run loop, whichever comes first.
pub fn request(id: &'static str) {
    VIEWS.with(|v| {
        let mut v = v.borrow_mut();
        if !v.dirty.contains(&id) {
            v.dirty.push(id);
        }
    });
    schedule();
}

/// Redraw requests made during the app's frame normally travel with the
/// scene. When the overlay is hidden, the menu still needs its own batch.
pub(crate) fn with_frame(draw: impl FnOnce()) {
    let nested = IN_FRAME.replace(true);
    draw();
    IN_FRAME.set(nested);
    if !nested && pending_views() {
        schedule();
    }
}

fn schedule() {
    if !IN_FRAME.get() && !PUMP_QUEUED.replace(true) {
        on_main(|| {
            PUMP_QUEUED.with(|q| q.set(false));
            if !POLL_QUEUED.get() && pending_views() {
                pump_views();
            }
        });
    }
}

fn pump_views() {
    pump::<fn(&mut dyn Compositor)>(None);
}

fn pending_views() -> bool {
    VIEWS.with(|v| !v.borrow().dirty.is_empty())
}

/// Where the overlay's finished pictures go when they arrive between frames.
pub fn set_overlay(compositor: std::rc::Weak<RefCell<LayerCompositor>>) {
    OVERLAY.with(|o| *o.borrow_mut() = compositor);
}

pub fn frame(scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Option<Presented> {
    pump(Some((scale, scene)))
}

pub fn release_scene() {
    GPU.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Slot::Ready(r) = &mut *slot {
                r.release_scene();
            }
        }
    });
}

/// Drain before calling AppKit so a reentrant request stays queued for the next batch.
fn take_views() -> impl Iterator<Item = (&'static str, objc2::rc::Retained<CanvasView>)> {
    let ids = VIEWS.with(|v| std::mem::take(&mut v.borrow_mut().dirty));
    ids.into_iter().filter_map(|id| Some((id, view_for(id)?)))
}

fn view_for(id: &'static str) -> Option<objc2::rc::Retained<CanvasView>> {
    VIEWS.with(|v| v.borrow().by_id.get(id)?.load())
}

/// Collects what the GPU finished, then sends the overlay's frame (when given) and the waiting views as
/// one batch. During a frame the caller owns the layer, so return its picture to the caller.
/// Between frames we can deliver it directly.
fn pump<F: FnOnce(&mut dyn Compositor)>(overlay: Option<(f64, F)>) -> Option<Presented> {
    let framed = overlay.is_some();
    let result = with(|r| {
        if !framed && !pending_views() {
            return r.collect_batch(false).map(|done| (done, r.busy()));
        }
        let mut batch = r.batch();
        if let Some((scale, scene)) = overlay {
            // Compose in Vulkan so the deck and platter use their meshes and share a depth buffer.
            batch.frame(overlay_core::platform::window_size(), scale, &Output::Surface, |comp| {
                scene(comp);
                true
            })?;
        }
        if batch.drawing() {
            for (id, view) in take_views() {
                let Some(window) = view.window() else { continue };
                let size = view.bounds().size;
                if size.width <= 0.0 || size.height <= 0.0 { continue }
                let dark = is_dark(&view.effectiveAppearance());
                let spec = LayerSpec::new(id, Rect::new(0.0, 0.0, size.width, size.height));
                batch.set_scale(window.backingScaleFactor());
                batch.layer(&spec, &mut |c| view.content().draw(c, dark));
            }
        }
        batch.submit()?;
        r.collect_batch(false).map(|done| (done, r.busy()))
    });
    let Some(((done, overlay), busy)) = result else {
        recover_views();
        return None;
    };
    deliver(done);
    if busy {
        schedule_poll();
    } else if pending_views() {
        schedule();
    }
    if framed {
        overlay
    } else {
        show_overlay(overlay);
        None
    }
}

fn recover_views() {
    if LOST.with(|l| l.replace(false)) {
        // A new renderer: every view is drawn again.
        VIEWS.with(|v| {
            let mut v = v.borrow_mut();
            v.dirty = v.by_id.keys().copied().collect();
        });
        on_main_after(0.1, pump_views);
    }
}

fn deliver(done: Vec<DrawnLayer>) {
    for d in done {
        let view = view_for(d.spec.id);
        if let (Some(view), Some(img)) = (view, d.image) {
            let size = view.bounds().size;
            if size.width == d.spec.bounds.width && size.height == d.spec.bounds.height {
                view.show(img);
            }
        }
    }
}

fn show_overlay(frame: Option<Presented>) {
    let Some(frame) = frame else { return };
    if let Some(c) = OVERLAY.with(|o| o.borrow().upgrade()) {
        if let Ok(mut c) = c.try_borrow_mut() {
            c.show(frame);
        }
    }
}

fn schedule_poll() {
    if !POLL_QUEUED.with(|q| q.replace(true)) {
        if !with(|r| Ok(r.notify_when_ready(|| dispatch2::DispatchQueue::main().exec_async(poll)))).unwrap_or(false) {
            on_main_after(POLL, poll);
        }
    }
}

/// Looks in on the batch on the GPU: hands over what it finished, and draws whatever waited for it.
fn poll() {
    POLL_QUEUED.with(|q| q.set(false));
    pump_views();
}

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
fn cg_image(img: Image) -> CFRetained<CGImage> {
    let (w, h) = (img.width as usize, img.height as usize);
    // The image takes the pixels as they are (no copy): they are freed when Core Graphics lets go of them.
    let bytes: Box<Vec<u8>> = Box::new(std::sync::Arc::unwrap_or_clone(img.pixels).into_owned());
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
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .expect("image from pixels")
}

#[test]
fn frame_coalesces_requests_and_discards_expired_views() {
    with_frame(|| {
        request("gone");
        with_frame(|| request("gone"));
        assert!(!PUMP_QUEUED.get());
        VIEWS.with(|v| assert_eq!(v.borrow().dirty, ["gone"]));
        assert!(take_views().next().is_none());
        VIEWS.with(|v| assert!(v.borrow().dirty.is_empty()));
    });
    assert!(!IN_FRAME.get() && !PUMP_QUEUED.get());
}
