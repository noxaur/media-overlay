//! The floating record's window: a borderless, transparent, always-on-top panel with a layer-hosting view
//! on top that both shows the scene's CALayers and receives every mouse and key event.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearanceCustomization,
    NSBackingStoreType, NSCursor, NSEvent, NSEventModifierFlags, NSFloatingWindowLevel, NSPanel, NSPopUpMenuWindowLevel,
    NSScreen, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use overlay_core::geom::Point;
use overlay_core::platform::{
    with_input, InputRef, OverlayInputHandler, OverlaySurface, PointerCursor, PointerEvent, ScrollEvent, SurfaceLevel,
};
use overlay_draw::Compositor;

use crate::layers::LayerCompositor;
use crate::menu::pop_up_context_menu;
use crate::util::{is_dark, key_press, mtm, ns_point, point};

define_class!(
    /// A borderless, transparent, always-on-top panel that may sit partly off screen.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOOverlayPanel"]
    struct OverlayPanel;

    unsafe impl NSObjectProtocol for OverlayPanel {}

    impl OverlayPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        // Lets the disc slide past the screen edge when stashed.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, rect: NSRect, _screen: Option<&NSScreen>) -> NSRect {
            rect
        }
    }
);

impl OverlayPanel {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        let panel: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: NSRect::new(NSPoint::ZERO, size),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setLevel(NSFloatingWindowLevel);
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        panel.setMovable(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // The window object outlives hide/show; AppKit must not free it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel
    }
}

pub struct InputIvars {
    input: RefCell<Option<InputRef>>,
}

define_class!(
    /// The layer-hosting view that shows the scene and receives all mouse and keyboard events.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOInputView"]
    #[ivars = InputIvars]
    struct InputView;

    unsafe impl NSObjectProtocol for InputView {}

    impl InputView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if let Some(w) = self.window() {
                w.makeKeyWindow();
                w.makeFirstResponder(Some(self));
            }
            self.with(|h| h.pointer_down(pointer(e)));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.with(|h| h.pointer_dragged(pointer(e)));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.with(|h| h.pointer_up(pointer(e)));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let s = ScrollEvent { dx: e.scrollingDeltaX(), dy: e.scrollingDeltaY(), precise: e.hasPreciseScrollingDeltas() };
            self.with(|h| h.scrolled(s));
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let key = key_press(e);
            if self.with(|h| h.key(key)) != Some(true) {
                let _: () = unsafe { msg_send![super(self), keyDown: e] };
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            // Take the entries first: the menu spins the run loop, and the frame tick must find the controller free.
            let Some(entries) = self.with(|h| h.context_menu()) else { return };
            pop_up_context_menu(mtm(), &entries, e, self);
        }
    }
);

fn pointer(e: &NSEvent) -> PointerEvent {
    PointerEvent {
        location: point(NSEvent::mouseLocation()),
        timestamp: e.timestamp(),
        alt_held: e.modifierFlags().contains(NSEventModifierFlags::Option),
    }
}

impl InputView {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(InputIvars { input: RefCell::new(None) });
        unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::ZERO, size)] }
    }

    fn with<R>(&self, f: impl FnOnce(&mut dyn OverlayInputHandler) -> R) -> Option<R> {
        let input = self.ivars().input.borrow().clone();
        with_input(&input, f)
    }
}

/// The overlay window on macOS: an `OverlayPanel` whose content is a stack of CALayers, with the input view on top.
pub struct MacSurface {
    panel: Retained<OverlayPanel>,
    view: Retained<InputView>,
    layers: std::rc::Rc<RefCell<LayerCompositor>>,
}

impl MacSurface {
    pub fn new(size: overlay_core::geom::Size) -> MacSurface {
        let mtm = mtm();
        let ns = NSSize::new(size.width, size.height);
        let panel = OverlayPanel::new(mtm, ns);
        let view = InputView::new(mtm, ns);
        let root = objc2_quartz_core::CALayer::new();
        root.setFrame(objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(0.0, 0.0),
            objc2_core_foundation::CGSize::new(size.width, size.height),
        ));
        // Layer-hosting: our layer first, then wantsLayer, so AppKit leaves it alone.
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        panel.setContentView(Some(&view));
        let layers = std::rc::Rc::new(RefCell::new(LayerCompositor::new(root)));
        // Pictures the GPU finishes between frames go straight to the layers.
        crate::draw::set_overlay(std::rc::Rc::downgrade(&layers));
        MacSurface { panel, view, layers }
    }

    /// Draws one frame of the scene into the window's layers.
    pub fn render(&self, f: impl FnOnce(&mut dyn Compositor)) {
        let scale = self.panel.backingScaleFactor();
        self.layers.borrow_mut().frame(scale, f);
    }
}

impl OverlaySurface for MacSurface {
    fn set_input(&self, input: InputRef) {
        *self.view.ivars().input.borrow_mut() = Some(input);
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    fn passes_clicks_through(&self) -> bool {
        self.panel.ignoresMouseEvents()
    }

    fn set_passes_clicks_through(&self, on: bool) {
        self.panel.setIgnoresMouseEvents(on);
    }

    fn level(&self) -> SurfaceLevel {
        if self.panel.level() == NSPopUpMenuWindowLevel {
            SurfaceLevel::AboveMenus
        } else {
            SurfaceLevel::Floating
        }
    }

    fn set_level(&self, level: SurfaceLevel) {
        self.panel.setLevel(match level {
            SurfaceLevel::AboveMenus => NSPopUpMenuWindowLevel,
            SurfaceLevel::Floating => NSFloatingWindowLevel,
        });
    }

    fn prefers_dark(&self) -> bool {
        is_dark(&self.panel.effectiveAppearance())
    }

    fn set_origin(&self, p: Point) {
        self.panel.setFrameOrigin(ns_point(p));
    }

    fn show(&self) {
        self.panel.orderFrontRegardless();
    }

    fn hide(&self) {
        self.panel.orderOut(None);
    }

    fn set_cursor(&self, c: PointerCursor) {
        match c {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
            PointerCursor::Grabbing => NSCursor::closedHandCursor().set(),
        }
    }
}
