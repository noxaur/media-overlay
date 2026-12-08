//! The settings window: a titled window with the title bar folded into the page, sized to what it hosts.

use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::canvas_view::{CanvasView, ContentRef};
use crate::util::mtm;

pub struct MacSettingsWindow {
    window: Retained<NSWindow>,
    view: Retained<CanvasView>,
}

impl MacSettingsWindow {
    pub fn new(content: ContentRef) -> MacSettingsWindow {
        let mtm = mtm();
        let size = content.size();
        let ns = NSSize::new(size.width, size.height);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                NSRect::new(NSPoint::ZERO, ns),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        let view = CanvasView::new(mtm, content, true);
        window.setContentView(Some(&view));
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitle(&NSString::from_str("Settings"));
        window.setMovableByWindowBackground(true);
        // The window outlives being closed, so it can be shown again.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace | NSWindowCollectionBehavior::FullScreenAuxiliary);
        window.center();
        MacSettingsWindow { window, view }
    }

    pub fn show(&self) {
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm()).activateIgnoringOtherApps(true);
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn redraw(&self) {
        self.view.setNeedsDisplay(true);
    }
}
