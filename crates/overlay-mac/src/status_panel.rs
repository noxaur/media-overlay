//! The dropdown under the menu bar icon: a borderless panel with a glass or frosted background and a drawn card on it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSBackingStoreType, NSColor, NSEvent, NSImage, NSImageResizingMode, NSPanel,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSEdgeInsets, NSObjectProtocol, NSPoint, NSRect, NSSize};
use overlay_core::geom::{Point, Size};
use overlay_core::platform::{with_input, InputRef, StatusPanel};
use overlay_core::KeyPress;
use objc2_quartz_core::CAMediaTimingFunction;

use crate::canvas_view::{CanvasView, ContentRef};
use crate::util::{key_press, mtm};

pub struct PanelIvars {
    input: RefCell<Option<InputRef>>,
}

define_class!(
    /// A borderless popover-style panel that hangs under the menu bar, with a real window shadow.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MODropdownPanel"]
    #[ivars = PanelIvars]
    struct DropdownPanel;

    unsafe impl NSObjectProtocol for DropdownPanel {}

    impl DropdownPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            if self.send_key(key_press(e)) != Some(true) {
                let _: () = unsafe { msg_send![super(self), keyDown: e] };
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.send_key(KeyPress::Escape);
        }
    }
);

impl DropdownPanel {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(PanelIvars { input: RefCell::new(None) });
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
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        // Just under the record's window (pop-up menu level), so the record drops in on top of the card.
        panel.setLevel(objc2_app_kit::NSPopUpMenuWindowLevel - 1);
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        panel.setMovable(false);
        panel.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::Transient,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel
    }

    fn send_key(&self, k: KeyPress) -> Option<bool> {
        let input = self.ivars().input.borrow().clone();
        with_input(&input, |h| h.key(k))
    }
}

pub struct MacStatusPanel {
    panel: Retained<DropdownPanel>,
    view: Retained<CanvasView>,
    size: Size,
    hiding: Rc<Cell<bool>>,
}

/// A handle for redrawing the card each frame without owning the panel.
#[derive(Clone)]
pub struct PanelHandle(Weak<MacStatusPanel>);

impl MacStatusPanel {
    pub fn new(content: ContentRef, glass: bool) -> MacStatusPanel {
        let mtm = mtm();
        let size = content.size();
        let ns = NSSize::new(size.width, size.height);
        let panel = DropdownPanel::new(mtm, ns);
        let frame = NSRect::new(NSPoint::ZERO, ns);
        let view = CanvasView::new(mtm, content, true);
        view.setFrame(frame);
        let radius = 22.0;

        // NSGlassEffectView arrived with macOS 26; the class is looked up at runtime so older systems fall back.
        if glass && AnyClass::get(c"NSGlassEffectView").is_some() {
            // Liquid Glass, like the system's own menu bar popovers.
            let g = objc2_app_kit::NSGlassEffectView::initWithFrame(mtm.alloc(), frame);
            g.setCornerRadius(radius);
            g.setContentView(Some(&view));
            panel.setContentView(Some(&g));
            // The glass draws its own edge; a window shadow would show square corners.
            panel.setHasShadow(false);
        } else {
            let blur = NSVisualEffectView::initWithFrame(mtm.alloc(), frame);
            blur.setMaterial(NSVisualEffectMaterial::Popover);
            blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            blur.setState(NSVisualEffectState::Active);
            blur.setMaskImage(Some(&rounded_mask(radius)));
            blur.addSubview(&view);
            panel.setContentView(Some(&blur));
        }
        MacStatusPanel { panel, view, size, hiding: Rc::new(Cell::new(false)) }
    }

    /// Redraws the card if it is on screen.
    pub fn redraw(&self) {
        if self.panel.isVisible() {
            self.view.setNeedsDisplay(true);
        }
    }
}

/// A black rounded square that stretches by its caps, so the blur takes the card's shape.
fn rounded_mask(radius: f64) -> Retained<NSImage> {
    let edge = radius * 2.0 + 1.0;
    let handler = RcBlock::new(move |rect: NSRect| {
        NSColor::blackColor().setFill();
        objc2_app_kit::NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(edge, edge), false, &handler);
    image.setCapInsets(NSEdgeInsets { top: radius, left: radius, bottom: radius, right: radius });
    image.setResizingMode(NSImageResizingMode::Stretch);
    image
}

impl Drop for MacStatusPanel {
    fn drop(&mut self) {
        self.panel.orderOut(None);
    }
}

impl StatusPanel for MacStatusPanel {
    fn set_input(&self, input: InputRef) {
        self.view.set_input(input.clone());
        *self.panel.ivars().input.borrow_mut() = Some(input);
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible() && !self.hiding.get()
    }

    fn show(&self, top_center: Point) {
        self.hiding.set(false);
        let origin = NSPoint::new((top_center.x - self.size.width / 2.0).round(), (top_center.y - self.size.height).round());
        let was_visible = self.panel.isVisible();
        self.panel.setFrameOrigin(origin);
        if !was_visible {
            self.panel.setAlphaValue(0.0);
        }
        self.panel.orderFrontRegardless();
        self.panel.makeKeyWindow();
        self.view.setNeedsDisplay(true);
        let panel = self.panel.clone();
        let anim = RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
            let ctx = unsafe { ctx.as_ref() };
            ctx.setDuration(0.16);
            ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
                objc2_quartz_core::kCAMediaTimingFunctionEaseOut
            })));
            panel.animator().setAlphaValue(1.0);
        });
        NSAnimationContext::runAnimationGroup(&anim);
    }

    fn hide(&self) {
        if !self.panel.isVisible() || self.hiding.get() {
            return;
        }
        self.hiding.set(true);
        let panel = self.panel.clone();
        let anim = RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
            let ctx = unsafe { ctx.as_ref() };
            ctx.setDuration(0.14);
            ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
                objc2_quartz_core::kCAMediaTimingFunctionEaseIn
            })));
            panel.animator().setAlphaValue(0.0);
        });
        let (panel, hiding) = (self.panel.clone(), self.hiding.clone());
        let done = RcBlock::new(move || {
            if hiding.get() {
                panel.orderOut(None);
                hiding.set(false);
            }
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&anim, Some(&done));
    }
}

impl PanelHandle {
    pub fn new(p: &Rc<MacStatusPanel>) -> PanelHandle {
        PanelHandle(Rc::downgrade(p))
    }
    pub fn redraw(&self) -> bool {
        match self.0.upgrade() {
            Some(p) => {
                p.redraw();
                true
            }
            None => false,
        }
    }
}

/// The controller owns the panel as a `Box<dyn StatusPanel>`; the platform keeps a handle to the same panel.
pub struct SharedPanel(pub Rc<MacStatusPanel>);

impl StatusPanel for SharedPanel {
    fn set_input(&self, input: InputRef) {
        self.0.set_input(input)
    }
    fn is_visible(&self) -> bool {
        self.0.is_visible()
    }
    fn show(&self, top_center: Point) {
        self.0.show(top_center)
    }
    fn hide(&self) {
        self.0.hide()
    }
}
