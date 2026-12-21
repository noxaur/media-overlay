//! The floating record's window: a borderless, transparent, always-on-top panel with a layer-hosting view
//! on top that both shows the scene's CALayers and receives every mouse and key event.

use std::cell::{Cell, RefCell, OnceCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{NSDragOperation, NSDraggingInfo, NSPasteboardTypeString, NSPasteboardTypeURL};
use objc2_core_image::CIFilter;
use objc2_foundation::{ns_string, NSArray, NSDictionary, NSNumber};
use overlay_core::spotify::SpotifyDrop;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearanceCustomization,
    NSCursor, NSEvent, NSEventModifierFlags, NSFloatingWindowLevel, NSPopUpMenuWindowLevel, NSView, NSWindowCollectionBehavior,
};
use objc2_foundation::{NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize};
use overlay_core::geom::Point;
use overlay_core::platform::{
    with_input, InputRef, OverlayInputHandler, OverlaySurface, PointerCursor, PointerEvent, ScrollEvent, SurfaceLevel,
};
use overlay_draw::Compositor;

use crate::layers::LayerCompositor;
use crate::menu::{show_menu, MenuAt};
use crate::util::{is_dark, key_press, mtm, ns_point, point, Panel, Target};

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
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let operation = if self.with(|h| h.accepts_spotify_drops()) == Some(true) && spotify_item(sender).is_some() {
                let mask = sender.draggingSourceOperationMask();
                if mask.contains(NSDragOperation::Copy) { NSDragOperation::Copy } else { mask & NSDragOperation::Link }
            } else {
                NSDragOperation::None
            };
            self.set_drop_blur(!operation.is_empty());
            operation
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _sender: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.set_drop_blur(false);
        }

        #[unsafe(method(draggingEnded:))]
        fn dragging_ended(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) {
            self.set_drop_blur(false);
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drop(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.set_drop_blur(false);
            spotify_item(sender).and_then(|item| self.with(|h| h.drop_spotify(item))).unwrap_or(false)
        }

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
            let s = ScrollEvent {
                dx: e.scrollingDeltaX(),
                dy: e.scrollingDeltaY(),
                precise: e.hasPreciseScrollingDeltas(),
                shift_held: e.modifierFlags().contains(NSEventModifierFlags::Shift),
            };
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
            show_menu(mtm(), &entries, self, MenuAt::Click(e));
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

fn spotify_item(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Option<SpotifyDrop> {
    let board = sender.draggingPasteboard();
    let types = unsafe { [NSPasteboardTypeURL, NSPasteboardTypeString] };
    types.into_iter().find_map(|ty| SpotifyDrop::parse(&board.stringForType(ty)?.to_string()))
}

impl InputView {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(InputIvars { input: RefCell::new(None) });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::ZERO, size)] };
        let types = unsafe { [NSPasteboardTypeURL, NSPasteboardTypeString] };
        view.registerForDraggedTypes(&NSArray::from_slice(&types));
        view
    }

    // Filter only the hosted record, leaving the desktop behind its transparent edges sharp.
    fn set_drop_blur(&self, active: bool) {
        let Some(layer) = self.layer() else { return };
        if active {
            self.setLayerUsesCoreImageFilters(true);
        }
        let filters = if active {
            let radius = NSNumber::new_f64(5.0);
            let params = NSDictionary::from_slices(&[ns_string!("inputRadius")], &[&*radius as &AnyObject]);
            // SAFETY: CIGaussianBlur accepts a numeric inputRadius.
            unsafe { CIFilter::filterWithName_withInputParameters(ns_string!("CIGaussianBlur"), Some(&params)) }
                .map(|filter| NSArray::from_slice(&[&*filter as &AnyObject]))
        } else { None };
        // SAFETY: the root layer is owned by this view and the array contains only a CIFilter.
        unsafe { layer.setFilters(filters.as_deref()) };
        if filters.is_none() {
            self.setLayerUsesCoreImageFilters(false);
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut dyn OverlayInputHandler) -> R) -> Option<R> {
        let input = self.ivars().input.borrow().clone();
        with_input(&input, f)
    }
}

/// The overlay window on macOS: a `Panel` whose content is a stack of CALayers, with the input view on top.
pub struct MacSurface {
    panel: Retained<Panel>,
    screen_observer: OnceCell<Retained<Target>>,
    size: NSSize,
    zoom: Cell<f64>,
    view: Retained<InputView>,
    layers: std::rc::Rc<RefCell<LayerCompositor>>,
}

impl MacSurface {
    pub fn new(size: overlay_core::geom::Size) -> MacSurface {
        let mtm = mtm();
        let ns = NSSize::new(size.width, size.height);
        let panel = Panel::new(mtm, ns, false, NSFloatingWindowLevel, NSWindowCollectionBehavior::empty());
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
        MacSurface { panel, view, layers, size: ns, zoom: Cell::new(1.0), screen_observer: OnceCell::new() }
    }

    /// The old display link may stop firing when a monitor disconnects.
    /// Let AppKit move the clock with the panel even in that case.
    pub fn follow_screen(&self, platform: &Rc<crate::MacPlatform>) {
        self.screen_observer.get_or_init(|| {
            let panel = self.panel.clone();
            let platform = Rc::downgrade(platform);
            let sync = move || {
                if let (Some(platform), Some(screen)) = (platform.upgrade(), panel.screen()) {
                    platform.follow_screen(screen);
                }
            };
            sync();
            let observer = Target::new(mtm(), move |_| sync());
            // AppKit posts window notifications on the main thread. Target's
            // fire: takes the notification object and is retained until Drop.
            unsafe {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &observer,
                    objc2::sel!(fire:),
                    Some(objc2_app_kit::NSWindowDidChangeScreenNotification),
                    Some(&self.panel),
                );
            }
            observer
        });
    }

    /// Draws one frame of the scene into the window's layers.
    pub fn render(&self, f: impl FnOnce(&mut dyn Compositor)) {
        let scale = self.panel.backingScaleFactor();
        self.layers.borrow_mut().frame(scale, self.zoom.get(), f);
    }
}

impl Drop for MacSurface {
    fn drop(&mut self) {
        if let Some(observer) = self.screen_observer.get() {
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(observer) };
        }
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

    fn set_level(&self, level: SurfaceLevel) {
        self.panel.setLevel(match level {
            SurfaceLevel::AboveMenus => NSPopUpMenuWindowLevel,
            SurfaceLevel::Floating => NSFloatingWindowLevel,
        });
    }

    fn prefers_dark(&self) -> bool {
        is_dark(&self.panel.effectiveAppearance())
    }

    fn set_scale(&self, scale: f64) {
        self.zoom.set(scale);
        let size = NSSize::new(self.size.width * scale, self.size.height * scale);
        self.panel.setContentSize(size);
        // The hosted layer supplies the compositor's y-axis flip, even on the first resized frame.
        let root = &self.layers.borrow().root;
        if root.bounds().size != size {
            objc2_quartz_core::CATransaction::begin();
            objc2_quartz_core::CATransaction::setDisableActions(true);
            root.setFrame(NSRect::new(NSPoint::ZERO, size));
            objc2_quartz_core::CATransaction::commit();
        }
    }

    fn set_origin(&self, p: Point, _display_point: Point) {
        let origin = ns_point(p);
        if self.panel.frame().origin != origin {
            self.panel.setFrameOrigin(origin);
        }
    }

    fn show(&self) {
        crate::idle::wake();
        self.panel.orderFrontRegardless();
    }

    fn hide(&self) {
        self.panel.orderOut(None);
        self.layers.borrow_mut().clear();
        crate::draw::release_scene();
    }

    fn set_cursor(&self, c: PointerCursor) {
        match c {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
            PointerCursor::Grabbing => NSCursor::closedHandCursor().set(),
        }
    }
}
