//! Where drawing meets the screen. Everything is drawn by overlay-gpu (Vulkan, on Metal through MoltenVK)
//! into pixels, through one renderer shared by the overlay's layers, the panels and the status icon. Core
//! Graphics only wraps those pixels as a CGImage, for a layer's contents.
//!
//! Nothing here waits for the GPU. Each frame the overlay's layers and every view that asked to be drawn go
//! to the GPU as one batch (`overlay_gpu::Batch`), and the main thread moves on. While a batch is on the
//! GPU, `poll` looks in every couple of milliseconds, and hands each finished picture to its CALayer: the
//! overlay's (`LayerCompositor`) or a view's (`CanvasView`). What changes while the GPU is busy is drawn by
//! the next batch.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use objc2::rc::Retained;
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
    VIEWS.with(|v| v.borrow_mut().by_id.insert(id, objc2::rc::Weak::from(view)));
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
    if !PUMP_QUEUED.with(|q| q.replace(true)) {
        on_main(|| {
            PUMP_QUEUED.with(|q| q.set(false));
            pump(None);
        });
    }
}

/// Where the overlay's finished pictures go when they arrive between frames.
pub fn set_overlay(compositor: std::rc::Weak<RefCell<LayerCompositor>>) {
    OVERLAY.with(|o| *o.borrow_mut() = compositor);
}

/// One frame of the overlay, with the views waiting to be drawn: sends it to the GPU and returns every
/// visible layer, and the overlay's pictures that finished meanwhile. None when the GPU can't draw.
pub fn frame(scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Option<(Vec<LayerSpec>, Vec<DrawnLayer>)> {
    let mut scene = Some(scene);
    pump(Some((scale, &mut |c: &mut dyn Compositor| {
        if let Some(f) = scene.take() {
            f(c)
        }
    })))
}

/// A view waiting to be drawn, as it is right now.
struct ViewDraw {
    id: &'static str,
    view: Retained<CanvasView>,
    spec: LayerSpec,
    scale: f64,
    dark: bool,
}

fn waiting_views() -> Vec<ViewDraw> {
    VIEWS.with(|v| {
        let mut v = v.borrow_mut();
        v.by_id.retain(|_, w| w.load().is_some());
        let ids: Vec<_> = v.dirty.clone();
        ids.into_iter()
            .filter_map(|id| {
                let view = v.by_id.get(id)?.load()?;
                let window = view.window()?;
                let size = view.bounds().size;
                if size.width <= 0.0 || size.height <= 0.0 {
                    return None;
                }
                let dark = is_dark(&view.effectiveAppearance());
                let spec = LayerSpec::new(id, Rect::new(0.0, 0.0, size.width, size.height));
                Some(ViewDraw { id, view, spec, scale: window.backingScaleFactor(), dark })
            })
            .collect()
    })
}

/// The overlay's scene, handing its layers to a compositor.
type Scene<'a> = &'a mut dyn FnMut(&mut dyn Compositor);

/// Collects what the GPU finished, then sends the overlay's frame (when given) and the waiting views as
/// one batch. Returns the overlay's visible layers and its finished pictures when it drew a frame; the
/// views' pictures (and, between frames, the overlay's) are handed over here.
fn pump(overlay: Option<(f64, Scene<'_>)>) -> Option<(Vec<LayerSpec>, Vec<DrawnLayer>)> {
    let views = waiting_views();
    let framed = overlay.is_some();
    let result = with(|r| {
        let mut done = collect(r)?;
        let mut batch = r.batch();
        if let Some((scale, scene)) = overlay {
            // Compose in Vulkan so the deck and platter use their meshes and share a depth buffer.
            batch.frame(overlay_core::platform::window_size(), scale, &Output::Pixels, |comp| {
                scene(comp);
                true
            })?;
        }
        let drew_views = batch.drawing();
        for v in &views {
            batch.set_scale(v.scale);
            let content = v.view.content();
            batch.layer(&v.spec, &mut |c| content.draw(c, v.dark));
        }
        batch.submit()?;
        done.extend(collect(r)?);
        Ok((done, drew_views, r.busy()))
    });
    let Some((done, drew_views, busy)) = result else {
        if LOST.with(|l| l.replace(false)) {
            // A new renderer: every view is drawn again.
            VIEWS.with(|v| {
                let mut v = v.borrow_mut();
                v.dirty = v.by_id.keys().copied().collect();
            });
            on_main_after(0.1, || {
                pump(None);
            });
        }
        return None;
    };
    if drew_views {
        VIEWS.with(|v| v.borrow_mut().dirty.retain(|id| !views.iter().any(|w| w.id == *id)));
    }
    let overlay = deliver(done);
    if busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        on_main(|| {
            pump(None);
        });
    }
    if framed {
        Some((vec![overlay_spec()], overlay))
    } else {
        show_overlay(overlay);
        None
    }
}

fn overlay_spec() -> LayerSpec {
    let size = overlay_core::platform::window_size();
    LayerSpec::new("overlay", Rect::new(0.0, 0.0, size.width, size.height))
}

fn collect(r: &mut Renderer) -> Result<Vec<DrawnLayer>, String> {
    let mut done = r.collect(false)?;
    // Only take a frame completed by collect, so its view readbacks arrive in the same poll.
    if r.busy() {
        return Ok(done);
    }
    if let Some(Presented::Pixels(image)) = r.presented(false)? {
        done.push(DrawnLayer { spec: overlay_spec(), image: Some(image) });
    }
    Ok(done)
}

/// Hands the views their pictures, and returns the overlay's.
fn deliver(done: Vec<DrawnLayer>) -> Vec<DrawnLayer> {
    let mut overlay = Vec::new();
    for d in done {
        let view = VIEWS.with(|v| v.borrow().by_id.get(d.spec.id).and_then(|w| w.load()));
        match (view, d.image) {
            (Some(view), Some(img)) => {
                // A result from before a resize would be scaled to the new window width.
                let size = view.bounds().size;
                if size.width == d.spec.bounds.width && size.height == d.spec.bounds.height {
                    view.show(img);
                }
            }
            (None, image) => overlay.push(DrawnLayer { spec: d.spec, image }),
            (Some(_), None) => {}
        }
    }
    overlay
}

fn show_overlay(drawn: Vec<DrawnLayer>) {
    if drawn.is_empty() {
        return;
    }
    if let Some(c) = OVERLAY.with(|o| o.borrow().upgrade()) {
        if let Ok(mut c) = c.try_borrow_mut() {
            c.show(drawn);
        }
    }
}

fn schedule_poll() {
    if !POLL_QUEUED.with(|q| q.replace(true)) {
        on_main_after(POLL, poll);
    }
}

/// Looks in on the batch on the GPU: hands over what it finished, and draws whatever waited for it.
fn poll() {
    POLL_QUEUED.with(|q| q.set(false));
    let Some((done, busy)) = with(|r| {
        let done = collect(r)?;
        Ok((done, r.busy()))
    }) else {
        return;
    };
    show_overlay(deliver(done));
    if busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        pump(None);
    }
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
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .expect("image from pixels")
}
