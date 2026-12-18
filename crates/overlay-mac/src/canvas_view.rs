//! An NSView that shows a `CanvasContent` and feeds it pointer events. The status icon, the dropdown card
//! and the settings page are all one of these.
//!
//! It is layer-backed and never draws in `drawRect`: when it needs drawing it asks `draw` to put it in the
//! GPU's next batch, and the finished picture becomes its layer's contents (`show`), so the main thread
//! never waits for the GPU.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView, NSViewLayerContentsRedrawPolicy};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect};
use overlay_core::geom::{pt, Point, Rect};
use overlay_core::platform::{with_input, InputRef};
pub use overlay_draw::compose::ContentRef;
use overlay_draw::{Image, ViewEvent};

use crate::menu::{show_menu, MenuAt};
use crate::util::mtm;

/// Redraws a view the platform doesn't own (the status icon, the card); false once its owner is gone.
pub type RedrawHandle = Box<dyn Fn() -> bool>;

pub struct CanvasIvars {
    content: ContentRef,
    /// What the renderer draws it under (set once the view exists).
    id: Cell<&'static str>,
    /// Where "show the record's context menu" requests go (the dropdown only).
    input: RefCell<Option<InputRef>>,
    /// Receives hover and clicks. Off for views that only draw (the status icon sits under the real button).
    interactive: bool,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOCanvasView"]
    #[ivars = CanvasIvars]
    pub struct CanvasView;

    unsafe impl NSObjectProtocol for CanvasView {}

    impl CanvasView {
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        // AppKit wants the view drawn (shown, resized, or marked as needing display): the GPU's next batch does it.
        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.redraw();
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn moved_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            if self.window().is_some() {
                self.redraw();
            }
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.redraw();
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            false
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.ivars().interactive
        }

        // Transparent to clicks when it only draws, so the status button underneath gets them.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, p: NSPoint) -> Option<&NSView> {
            if !self.ivars().interactive {
                return None;
            }
            // SAFETY: reading the superview of a live view.
            let parent = unsafe { self.superview() };
            let local = self.convertPoint_fromView(p, parent.as_deref());
            let b = self.bounds();
            let inside = local.x >= 0.0 && local.y >= 0.0 && local.x < b.size.width && local.y < b.size.height;
            inside.then_some(&**self)
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.redraw();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.send(ViewEvent::Down(self.local(e)));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.send(ViewEvent::Drag(self.local(e)));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.send(ViewEvent::Up(self.local(e)));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.send(ViewEvent::Hover(Some(self.local(e))));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.send(ViewEvent::Hover(None));
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            if !self.ivars().interactive {
                return;
            }
            for a in self.trackingAreas().iter() {
                self.removeTrackingArea(&a);
            }
            let opts = NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    self.mtm().alloc(),
                    NSRect::ZERO,
                    opts,
                    Some(&**self as &AnyObject),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }
    }
);

impl CanvasView {
    pub fn new(mtm: MainThreadMarker, content: ContentRef, interactive: bool) -> Retained<CanvasView> {
        let size = content.size();
        let this = mtm.alloc::<Self>().set_ivars(CanvasIvars {
            content,
            id: Cell::new(""),
            input: RefCell::new(None),
            interactive,
        });
        let frame = NSRect::new(NSPoint::ZERO, objc2_foundation::NSSize::new(size.width, size.height));
        let view: Retained<CanvasView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.setWantsLayer(true);
        view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::OnSetNeedsDisplay);
        view.ivars().id.set(crate::draw::register(&view));
        view.redraw();
        view
    }

    /// Draws the view again, with the GPU's next batch.
    pub fn redraw(&self) {
        crate::draw::request(self.ivars().id.get());
    }

    pub(crate) fn content(&self) -> ContentRef {
        self.ivars().content.clone()
    }

    /// Shows a finished picture of the view, drawn from its top left.
    pub(crate) fn show(&self, img: Image) {
        let Some(layer) = self.layer() else { return };
        let size = self.bounds().size;
        objc2_quartz_core::CATransaction::begin();
        objc2_quartz_core::CATransaction::setDisableActions(true);
        crate::draw::set_contents(&layer, img, Rect::new(0.0, 0.0, size.width, size.height));
        // Pixels 1:1, from the top left: the picture rounds the view's size up to whole pixels.
        layer.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityTopLeft });
        objc2_quartz_core::CATransaction::commit();
    }

    pub fn set_input(&self, input: InputRef) {
        *self.ivars().input.borrow_mut() = Some(input);
    }

    /// The pointer in the view's own y-down coordinates.
    fn local(&self, e: &NSEvent) -> Point {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        pt(p.x, self.bounds().size.height - p.y)
    }

    fn send(&self, e: ViewEvent) {
        if !self.ivars().interactive {
            return;
        }
        // The content ran to completion before anything below, so no controller borrow is held while a menu spins the loop.
        let r = self.ivars().content.event(e);
        if let Some(size) = r.resize {
            if let Some(window) = self.window() {
                window.setContentSize(objc2_foundation::NSSize::new(size.width, size.height));
            }
        }
        if r.close {
            if let Some(window) = self.window() {
                window.orderOut(None);
            }
        }
        if r.redraw {
            crate::idle::wake();
            self.redraw();
        }
        let mtm = mtm();
        let h = self.bounds().size.height;
        if let Some((entries, at)) = r.menu {
            show_menu(mtm, &entries, self, MenuAt::Point(NSPoint::new(at.x, h - at.y)));
        }
        if let Some(at) = r.context_menu_at {
            let input = self.ivars().input.borrow().clone();
            if let Some(entries) = with_input(&input, |h| h.context_menu()) {
                show_menu(mtm, &entries, self, MenuAt::Point(NSPoint::new(at.x, h - at.y)));
            }
        }
    }
}
