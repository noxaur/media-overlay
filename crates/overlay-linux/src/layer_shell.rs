//! wlr-layer-shell through gtk4-layer-shell, in one place so the rest of the crate names it once: the library's
//! names, and the windows every layer surface here starts from.
//! (The C library must be installed; `release.yml` builds v1.0.4 from source.)

use std::cell::RefCell;

use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};

pub use gtk4_layer_shell::{is_supported, Edge, KeyboardMode, Layer, LayerShell};

use crate::platform::LinuxPlatform;

/// A window the app owns, destroyed when its owner lets go of it.
///
/// GTK keeps every toplevel it made alive until it is destroyed, whoever else holds it: a `gtk4::Window`
/// that is simply dropped stays on screen, showing its last picture, for the rest of the run (a card dropped
/// in the middle of its fade did exactly that). So every window here is one of these, and goes with its owner.
pub struct OwnedWindow(gtk4::Window);

impl Default for OwnedWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnedWindow {
    pub fn new() -> OwnedWindow {
        let window = gtk4::Window::new();
        // Only the owner destroys it. The compositor closes a layer surface whose monitor went away, which
        // gtk4-layer-shell before 1.3 passes on as a close request; that hides it instead.
        window.set_hide_on_close(true);
        OwnedWindow(window)
    }
}

impl std::ops::Deref for OwnedWindow {
    type Target = gtk4::Window;
    fn deref(&self) -> &gtk4::Window {
        &self.0
    }
}

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        self.0.set_visible(false);
        self.0.destroy();
    }
}

/// A layer-shell window in `namespace` that takes keys on demand and ignores other layers' exclusive zones, so
/// margins count from its monitor's own corner.
pub fn layer_window(namespace: &str, layer: Layer) -> OwnedWindow {
    let window = OwnedWindow::new();
    window.init_layer_shell();
    window.set_namespace(Some(namespace));
    window.set_layer(layer);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::OnDemand);
    window.add_css_class("media-overlay");
    window.set_title(Some("Media Overlay"));
    window
}

/// Puts a top-left anchored window with its top-left corner at `top_left` (global layout, y down), on the
/// monitor that holds the middle of `size` there (`margin`: how far over an edge it must be to move to the next).
pub fn place(
    platform: &LinuxPlatform,
    window: &gtk4::Window,
    current: &RefCell<Option<String>>,
    top_left: Point,
    size: Size,
    margin: f64,
) {
    let space = platform.screen_space();
    let center = pt(top_left.x + size.width / 2.0, top_left.y + size.height / 2.0);
    let cur = current.borrow().clone();
    let Some(mon) = space.monitor_for(center, cur.as_deref(), margin) else {
        window.set_margin(Edge::Left, top_left.x as i32);
        window.set_margin(Edge::Top, top_left.y as i32);
        return;
    };
    if cur.as_deref() != Some(mon.name.as_str()) {
        if let Some(gdk) = platform.gdk_monitor(&mon.name) {
            *current.borrow_mut() = Some(mon.name.clone());
            window.set_monitor(Some(&gdk));
        }
    }
    let f = mon.logical_frame();
    window.set_margin(Edge::Left, (top_left.x - f.min_x()).round() as i32);
    window.set_margin(Edge::Top, (top_left.y - f.min_y()).round() as i32);
}
