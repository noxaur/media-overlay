//! Shared redraw queue for the menu, panel and settings views.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use crate::canvas_view::CanvasView;
use crate::util::{is_dark, on_main};
use objc2::rc::Retained;
use objc2_app_kit::NSAppearanceCustomization;
use overlay_core::geom::Rect;
use overlay_draw::LayerSpec;

/// The views that draw through the renderer, and which of them asked to be drawn.
#[derive(Default)]
pub(crate) struct Views {
    pub(crate) by_id: HashMap<&'static str, objc2::rc::Weak<CanvasView>>,
    pub(crate) dirty: Vec<&'static str>,
}

thread_local! {
    pub(crate) static VIEWS: RefCell<Views> = RefCell::new(Views::default());
    static IN_FRAME: Cell<bool> = const { Cell::new(false) };
    static PUMP_QUEUED: Cell<bool> = const { Cell::new(false) };
    static NEXT_VIEW: Cell<u32> = const { Cell::new(0) };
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
    if !nested && VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        schedule();
    }
}

pub(crate) fn schedule() {
    if !IN_FRAME.get() && !PUMP_QUEUED.replace(true) {
        on_main(|| {
            PUMP_QUEUED.with(|q| q.set(false));
            if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
                crate::draw::pump_views();
            }
        });
    }
}

/// A view waiting to be drawn, as it is right now.
pub(crate) struct ViewDraw {
    pub(crate) view: Retained<CanvasView>,
    pub(crate) spec: LayerSpec,
    pub(crate) scale: f64,
    pub(crate) dark: bool,
}

/// Take requests only once a batch is available. Reentrant requests go
/// into the next batch. AppKit requests a redraw when a view attaches or resizes.
pub(crate) fn take_views() -> Vec<ViewDraw> {
    let ids = VIEWS.with(|v| std::mem::take(&mut v.borrow_mut().dirty));
    ids.into_iter()
        .filter_map(|id| {
            let view = VIEWS.with(|v| {
                let mut v = v.borrow_mut();
                let view = v.by_id.get(id)?.load();
                if view.is_none() {
                    v.by_id.remove(id);
                }
                view
            })?;
            let window = view.window()?;
            let size = view.bounds().size;
            if size.width <= 0.0 || size.height <= 0.0 {
                return None;
            }
            let dark = is_dark(&view.effectiveAppearance());
            let spec = LayerSpec::new(id, Rect::new(0.0, 0.0, size.width, size.height));
            Some(ViewDraw {
                view,
                spec,
                scale: window.backingScaleFactor(),
                dark,
            })
        })
        .collect()
}

#[test]
fn frame_coalesces_requests_and_discards_expired_views() {
    with_frame(|| {
        request("gone");
        with_frame(|| request("gone"));
        assert!(!PUMP_QUEUED.get());
        VIEWS.with(|v| assert_eq!(v.borrow().dirty, ["gone"]));
        assert!(take_views().is_empty());
        VIEWS.with(|v| assert!(v.borrow().dirty.is_empty()));
    });
    assert!(!IN_FRAME.get() && !PUMP_QUEUED.get());
}
