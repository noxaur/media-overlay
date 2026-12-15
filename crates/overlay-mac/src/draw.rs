//! The Vulkan renderer shares its finished overlay surface with Core Animation. Panels and
//! the status icon still use CGImages. A batch can contain both kinds of output.

use std::cell::{Cell, RefCell};

pub use crate::bitmap::set_contents;
use overlay_draw::Compositor;
use overlay_gpu::{DrawnLayer, Output, Presented, Renderer};

use crate::layers::LayerCompositor;
use crate::util::on_main_after;
use crate::views::{take_views, VIEWS};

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

thread_local! {
    static GPU: RefCell<Slot> = const { RefCell::new(Slot::Untried) };
    static RESTARTED: Cell<u32> = const { Cell::new(0) };
    /// Set when the renderer was started afresh: everything it kept is gone and is drawn again.
    static LOST: Cell<bool> = const { Cell::new(false) };
    static OVERLAY: RefCell<std::rc::Weak<RefCell<LayerCompositor>>> = const { RefCell::new(std::rc::Weak::new()) };
    static POLL_QUEUED: Cell<bool> = const { Cell::new(false) };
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

pub(crate) fn pump_views() {
    // The completion callback also drains waiting views.
    if !POLL_QUEUED.get() {
        pump(None);
    }
}

/// Where the overlay's finished pictures go when they arrive between frames.
pub fn set_overlay(compositor: std::rc::Weak<RefCell<LayerCompositor>>) {
    OVERLAY.with(|o| *o.borrow_mut() = compositor);
}

pub fn frame(scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Option<Presented> {
    let mut scene = Some(scene);
    pump(Some((scale, &mut |c: &mut dyn Compositor| {
        if let Some(f) = scene.take() {
            f(c)
        }
    })))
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

/// The overlay's scene, handing its layers to a compositor.
type Scene<'a> = &'a mut dyn FnMut(&mut dyn Compositor);

/// Collects what the GPU finished, then sends the overlay's frame (when given) and the waiting views as
/// one batch. During a frame the caller owns the layer, so return its picture to the caller.
/// Between frames we can deliver it directly.
fn pump(overlay: Option<(f64, Scene<'_>)>) -> Option<Presented> {
    let framed = overlay.is_some();
    let result = with(|r| {
        let mut batch = r.batch();
        if let Some((scale, scene)) = overlay {
            // Compose in Vulkan so the deck and platter use their meshes and share a depth buffer.
            batch.frame(overlay_core::platform::window_size(), scale, &Output::Surface, |comp| {
                scene(comp);
                true
            })?;
        }
        if batch.drawing() {
            for v in take_views() {
                batch.set_scale(v.scale);
                let content = v.view.content();
                batch.layer(&v.spec, &mut |c| content.draw(c, v.dark));
            }
        }
        batch.submit()?;
        let (done, frame) = r.collect_batch(false)?;
        Ok((done, frame, r.busy()))
    });
    let Some((done, overlay, busy)) = result else {
        recover_views();
        return None;
    };
    deliver(done);
    if busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        crate::views::schedule();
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
        on_main_after(0.1, || {
            pump(None);
        });
    }
}

fn deliver(done: Vec<DrawnLayer>) {
    for d in done {
        let view = VIEWS.with(|v| v.borrow().by_id.get(d.spec.id).and_then(|w| w.load()));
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
    let Some((done, busy)) = with(|r| {
        let done = r.collect_batch(false)?;
        Ok((done, r.busy()))
    }) else {
        recover_views();
        return;
    };
    deliver(done.0);
    show_overlay(done.1);
    if busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        pump(None);
    }
}
