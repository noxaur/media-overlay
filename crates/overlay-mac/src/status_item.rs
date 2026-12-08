//! The menu bar half of the app: an NSStatusItem whose button shows the drawn record icon.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility,
    NSApplication, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRect, NSSize, NSString};
use overlay_core::geom::{pt, Point};
use overlay_core::platform::{MenuEntry, StatusAreaItem};

use crate::canvas_view::{CanvasView, ContentRef};
use crate::menu::make_menu;
use crate::util::{mtm, on_main};

type ClickFn = Box<dyn Fn()>;
type MenuFn = Box<dyn Fn() -> Vec<MenuEntry>>;

struct Handlers {
    on_click: RefCell<Option<ClickFn>>,
    on_context_menu: RefCell<Option<MenuFn>>,
}

pub struct ReceiverIvars {
    owner: Weak<Inner>,
}

define_class!(
    // The button's target: AppKit calls `clicked:` on press.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOStatusClickReceiver"]
    #[ivars = ReceiverIvars]
    struct ClickReceiver;

    unsafe impl NSObjectProtocol for ClickReceiver {}

    impl ClickReceiver {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _sender: Option<&AnyObject>) {
            if let Some(owner) = self.ivars().owner.upgrade() {
                owner.clicked();
            }
        }
    }
);

struct Inner {
    item: Retained<NSStatusItem>,
    icon: Retained<CanvasView>,
    handlers: Handlers,
}

impl Inner {
    fn clicked(&self) {
        let mtm = mtm();
        let app = NSApplication::sharedApplication(mtm);
        let e = app.currentEvent();
        let right = e.as_ref().is_some_and(|e| {
            e.r#type() == NSEventType::RightMouseDown || e.modifierFlags().contains(NSEventModifierFlags::Control)
        });
        if right {
            // The callback returns plain rows, so nothing is borrowed while the menu tracks.
            let entries = self.handlers.on_context_menu.borrow().as_ref().map(|f| f());
            if let (Some(entries), Some(button)) = (entries, self.item.button(mtm)) {
                self.item.setMenu(Some(&make_menu(mtm, &entries)));
                // SAFETY: a nil sender is what AppKit expects here.
                unsafe { button.performClick(None) };
                self.item.setMenu(None);
            }
        } else if let Some(f) = self.handlers.on_click.borrow().as_ref() {
            f();
        }
    }
}

#[derive(Clone)]
pub struct StatusHandle(Weak<Inner>);

impl StatusHandle {
    /// Asks AppKit to draw the icon again with the model's current frame. False once the item is gone.
    pub fn redraw(&self) -> bool {
        match self.0.upgrade() {
            Some(i) => {
                i.icon.setNeedsDisplay(true);
                true
            }
            None => false,
        }
    }
}

pub struct MacStatusItem {
    inner: Rc<Inner>,
    // Keeps the button's target alive (NSControl holds its target weakly).
    _receiver: Retained<ClickReceiver>,
}

impl MacStatusItem {
    pub fn new(content: ContentRef) -> MacStatusItem {
        let mtm = mtm();
        let size = content.size();
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(size.width);
        let icon = CanvasView::new(mtm, content, false);

        let inner = Rc::new(Inner {
            item,
            icon,
            handlers: Handlers { on_click: RefCell::new(None), on_context_menu: RefCell::new(None) },
        });
        let receiver = {
            let this = mtm.alloc::<ClickReceiver>().set_ivars(ReceiverIvars { owner: Rc::downgrade(&inner) });
            let r: Retained<ClickReceiver> = unsafe { msg_send![super(this), init] };
            r
        };

        if let Some(button) = inner.item.button(mtm) {
            // A button with no title or image is sized to zero height, so clicks miss it; a clear image gives it a body.
            let thickness = bar.thickness();
            let handler = RcBlock::new(|_rect: NSRect| objc2::runtime::Bool::YES);
            let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(size.width, thickness), false, &handler);
            button.setImage(Some(&image));
            inner.icon.setFrame(button.bounds());
            inner.icon.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            button.addSubview(&inner.icon);
            button.setAccessibilityLabel(Some(&NSString::from_str("Media Overlay")));
            unsafe {
                button.setTarget(Some(&receiver));
                button.setAction(Some(sel!(clicked:)));
            }
            // On press, like every other menu bar item.
            button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);
        }
        MacStatusItem { inner, _receiver: receiver }
    }

    /// A handle the platform keeps to redraw the icon after each frame without owning the item.
    pub fn handle(&self) -> StatusHandle {
        StatusHandle(Rc::downgrade(&self.inner))
    }
}

impl Drop for MacStatusItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.inner.item);
    }
}

impl StatusAreaItem for MacStatusItem {
    fn anchor(&self) -> Option<Point> {
        let w = self.inner.item.button(mtm())?.window()?;
        let f = w.frame();
        Some(pt(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0))
    }

    fn is_highlighted(&self) -> bool {
        self.inner.item.button(mtm()).is_some_and(|b| b.isHighlighted())
    }

    fn set_highlighted(&self, on: bool) {
        let mtm: MainThreadMarker = mtm();
        let Some(button) = self.inner.item.button(mtm) else { return };
        button.highlight(on);
        // The button's own press tracking resets the highlight when the mouse comes up; set it again after.
        on_main(move || button.highlight(on));
    }

    fn set_on_click(&self, f: Box<dyn Fn()>) {
        *self.inner.handlers.on_click.borrow_mut() = Some(f);
    }

    fn set_on_context_menu(&self, f: Box<dyn Fn() -> Vec<MenuEntry>>) {
        *self.inner.handlers.on_context_menu.borrow_mut() = Some(f);
    }
}
