//! An NSView that draws a `CanvasContent` with the Core Graphics canvas and feeds it pointer events.
//! The status icon, the dropdown card and the settings page are all one of these.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearanceCustomization, NSEvent, NSGraphicsContext, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect};
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef};
use overlay_draw::{Canvas, Response, View, ViewEvent};

use crate::util::{is_dark, mtm};

/// What a hosted view draws and how it reacts. Takes `&self`: implementors keep their state in cells,
/// because a redraw can arrive while an event is being handled.
pub trait CanvasContent {
    fn size(&self) -> Size;
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool);
    fn event(&self, _e: ViewEvent) -> Response {
        Response::default()
    }
}

pub type ContentRef = Rc<dyn CanvasContent>;

/// Hosts any `overlay_draw::View` as content.
pub struct ViewContent<V: View>(pub RefCell<V>);

impl<V: View> ViewContent<V> {
    pub fn new(v: V) -> Rc<ViewContent<V>> {
        Rc::new(ViewContent(RefCell::new(v)))
    }
}

impl<V: View> CanvasContent for ViewContent<V> {
    fn size(&self) -> Size {
        self.0.borrow().size()
    }
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        // Skipped (not panicked) when a draw arrives from inside an event.
        if let Ok(mut v) = self.0.try_borrow_mut() {
            v.draw(canvas, dark)
        }
    }
    fn event(&self, e: ViewEvent) -> Response {
        self.0.try_borrow_mut().map(|mut v| v.event(e)).unwrap_or_default()
    }
}

pub struct CanvasIvars {
    content: ContentRef,
    /// Where "show the record's context menu" requests go (the dropdown only).
    input: RefCell<Option<InputRef>>,
    /// Receives hover and clicks. Off for views that only draw (the status icon sits under the real button).
    interactive: bool,
    /// Whether the left button is down, for views that care (unused by the drawing itself).
    pressed: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOCanvasView"]
    #[ivars = CanvasIvars]
    pub struct CanvasView;

    unsafe impl NSObjectProtocol for CanvasView {}

    impl CanvasView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let Some(ctx) = NSGraphicsContext::currentContext() else { return };
            let scale = self.window().map(|w| w.backingScaleFactor()).unwrap_or(2.0);
            let dark = is_dark(&self.effectiveAppearance());
            let size = self.bounds().size;
            let cg = ctx.CGContext();
            crate::draw::draw_in_context(&cg, size.width, size.height, scale, |c| self.ivars().content.draw(c, dark));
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
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.ivars().pressed.set(true);
            self.send(ViewEvent::Down(self.local(e)));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.send(ViewEvent::Drag(self.local(e)));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.ivars().pressed.set(false);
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
            input: RefCell::new(None),
            interactive,
            pressed: Cell::new(false),
        });
        let frame = NSRect::new(NSPoint::ZERO, objc2_foundation::NSSize::new(size.width, size.height));
        unsafe { msg_send![super(this), initWithFrame: frame] }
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
        if r.redraw {
            self.setNeedsDisplay(true);
        }
        let mtm = mtm();
        let h = self.bounds().size.height;
        if let Some((entries, at)) = r.menu {
            crate::menu::show_menu_at(mtm, &entries, self, NSPoint::new(at.x, h - at.y));
        }
        if let Some(at) = r.context_menu_at {
            let input = self.ivars().input.borrow().clone();
            if let Some(entries) = with_input(&input, |h| h.context_menu()) {
                crate::menu::show_menu_at(mtm, &entries, self, NSPoint::new(at.x, h - at.y));
            }
        }
    }
}
