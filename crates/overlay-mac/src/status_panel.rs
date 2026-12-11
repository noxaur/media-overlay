//! The dropdown under the menu bar icon: a borderless panel with a glass or frosted background and a drawn card on it.

use std::cell::Cell;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, Bool};
use objc2::DefinedClass;
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSColor, NSImage, NSImageResizingMode,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowAnimationBehavior, NSPopUpMenuWindowLevel,
};
use objc2_foundation::{NSEdgeInsets, NSPoint, NSRect, NSSize};
use overlay_core::geom::{Point, Size};
use overlay_core::platform::{InputRef, StatusPanel};
use objc2_quartz_core::CAMediaTimingFunction;

use crate::canvas_view::{CanvasView, ContentRef, RedrawHandle};
use crate::util::{mtm, Panel};

pub struct MacStatusPanel {
    panel: Retained<Panel>,
    view: Retained<CanvasView>,
    size: Size,
    hiding: Rc<Cell<bool>>,
}

impl MacStatusPanel {
    pub fn supports_glass() -> bool {
        AnyClass::get(c"NSGlassEffectView").is_some()
    }

    pub fn new(content: ContentRef, glass: bool) -> MacStatusPanel {
        let mtm = mtm();
        let size = content.size();
        let ns = NSSize::new(size.width, size.height);
        // Just under the record's window (pop-up menu level), so the record drops in on top of the card.
        let panel = Panel::new(mtm, ns, true, NSPopUpMenuWindowLevel - 1, NSWindowCollectionBehavior::Transient);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        let frame = NSRect::new(NSPoint::ZERO, ns);
        let view = CanvasView::new(mtm, content, true);
        view.setFrame(frame);
        let radius = 22.0;

        // NSGlassEffectView arrived with macOS 26; the class is looked up at runtime so older systems fall back.
        if glass && Self::supports_glass() {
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
            self.view.redraw();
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

/// Animates the panel's opacity to `alpha`, easing out or in, then runs `done`.
fn fade(panel: &Retained<Panel>, alpha: f64, seconds: f64, ease_out: bool, done: Option<&RcBlock<dyn Fn()>>) {
    let panel = panel.clone();
    let anim = RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
        let ctx = unsafe { ctx.as_ref() };
        ctx.setDuration(seconds);
        let name = unsafe {
            if ease_out { objc2_quartz_core::kCAMediaTimingFunctionEaseOut } else { objc2_quartz_core::kCAMediaTimingFunctionEaseIn }
        };
        ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(name)));
        panel.animator().setAlphaValue(alpha);
    });
    match done {
        Some(done) => NSAnimationContext::runAnimationGroup_completionHandler(&anim, Some(done)),
        None => NSAnimationContext::runAnimationGroup(&anim),
    }
}

/// The controller owns the panel as a `Box<dyn StatusPanel>`; the platform keeps a handle to the same panel.
pub struct SharedPanel(pub Rc<MacStatusPanel>);

impl SharedPanel {
    /// A handle the platform keeps to redraw the card each frame without owning the panel.
    pub fn handle(&self) -> RedrawHandle {
        let panel = Rc::downgrade(&self.0);
        Box::new(move || panel.upgrade().map(|p| p.redraw()).is_some())
    }
}

impl StatusPanel for SharedPanel {
    fn set_input(&self, input: InputRef) {
        self.0.view.set_input(input.clone());
        *self.0.panel.ivars().input.borrow_mut() = Some(input);
    }

    fn is_visible(&self) -> bool {
        self.0.panel.isVisible() && !self.0.hiding.get()
    }

    fn show(&self, top_center: Point) {
        self.0.hiding.set(false);
        let origin = NSPoint::new((top_center.x - self.0.size.width / 2.0).round(), (top_center.y - self.0.size.height).round());
        let was_visible = self.0.panel.isVisible();
        self.0.panel.setFrameOrigin(origin);
        if !was_visible {
            self.0.panel.setAlphaValue(0.0);
        }
        self.0.panel.orderFrontRegardless();
        self.0.panel.makeKeyWindow();
        self.0.view.redraw();
        fade(&self.0.panel, 1.0, 0.16, true, None);
    }

    fn hide(&self) {
        if !self.0.panel.isVisible() || self.0.hiding.get() {
            return;
        }
        self.0.hiding.set(true);
        let (panel, hiding) = (self.0.panel.clone(), self.0.hiding.clone());
        let done = RcBlock::new(move || {
            if hiding.get() {
                panel.orderOut(None);
                hiding.set(false);
            }
        });
        fade(&self.0.panel, 0.0, 0.14, false, Some(&done));
    }
}
