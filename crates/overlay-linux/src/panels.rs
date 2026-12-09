//! The drawn windows around the record, as layer-shell surfaces (a tiling compositor would tile ordinary
//! windows): the dropdown card under the tray icon and the settings page. A click catcher closes the card
//! when the pointer goes elsewhere, which Wayland won't let a client watch for.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{InputRef, StatusPanel};

use crate::layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use crate::platform::LinuxPlatform;
use crate::view_host::{ContentRef, ViewArea};

/// Layer-shell namespaces, for Hyprland layer rules (the card can be blurred like any frosted panel).
pub const CARD_NAMESPACE: &str = "media-overlay-card";
const SETTINGS_NAMESPACE: &str = "media-overlay-settings";
const CATCHER_NAMESPACE: &str = "media-overlay-catcher";

/// A window the app owns, destroyed when its owner lets go of it.
///
/// GTK keeps every toplevel it made alive until it is destroyed, whoever else holds it: a `gtk4::Window`
/// that is simply dropped stays on screen, showing its last picture, for the rest of the run (a card dropped
/// in the middle of its fade did exactly that). So every window here is one of these, and goes with its owner.
pub(crate) struct OwnedWindow(gtk4::Window);

impl OwnedWindow {
    pub(crate) fn new() -> OwnedWindow {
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

fn layer_window(namespace: &str, layer: Layer) -> OwnedWindow {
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
pub(crate) fn place(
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

// MARK: the card

pub struct CardPanel {
    platform: Weak<LinuxPlatform>,
    window: OwnedWindow,
    area: Rc<ViewArea>,
    size: Size,
    monitor: RefCell<Option<String>>,
    /// Bumped on every show and hide, so a fade that was overtaken doesn't finish.
    epoch: Cell<u32>,
    hiding: Cell<bool>,
    last_draw: Cell<Option<std::time::Instant>>,
    catcher: RefCell<Option<ClickCatcher>>,
}

impl CardPanel {
    pub fn new(platform: &Rc<LinuxPlatform>, content: ContentRef) -> Rc<CardPanel> {
        let size = content.size();
        let window = layer_window(CARD_NAMESPACE, Layer::Top);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        let area = ViewArea::new(platform, content);
        window.set_child(Some(&area.widget));
        window.set_default_size(size.width as i32, size.height as i32);
        Rc::new(CardPanel {
            platform: Rc::downgrade(platform),
            window,
            area,
            size,
            monitor: RefCell::new(None),
            epoch: Cell::new(0),
            hiding: Cell::new(false),
            last_draw: Cell::new(None),
            catcher: RefCell::new(None),
        })
    }

    /// Redraws the card if it is on screen, at most thirty times a second: its text and bars change slowly.
    pub fn redraw(&self) {
        if !self.window.is_visible() {
            return;
        }
        let now = std::time::Instant::now();
        if self.last_draw.get().is_some_and(|t| now.duration_since(t) < Duration::from_millis(33)) {
            return;
        }
        self.last_draw.set(Some(now));
        self.area.redraw();
    }

    fn fade(self: &Rc<Self>, from: f64, to: f64, seconds: f64, done: impl Fn() + 'static) {
        let epoch = self.epoch.get().wrapping_add(1);
        self.epoch.set(epoch);
        let start = std::time::Instant::now();
        self.window.set_opacity(from);
        let me = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(8), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            if me.epoch.get() != epoch {
                return glib::ControlFlow::Break;
            }
            let t = (start.elapsed().as_secs_f64() / seconds).min(1.0);
            // Ease out going in, ease in going out.
            let e = if to > from { 1.0 - (1.0 - t).powi(2) } else { t * t };
            me.window.set_opacity(from + (to - from) * e);
            if t >= 1.0 {
                done();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The controller owns the card as a `Box<dyn StatusPanel>`; the platform keeps a handle to redraw it.
pub struct SharedCard(pub Rc<CardPanel>);

impl StatusPanel for SharedCard {
    fn set_input(&self, input: InputRef) {
        self.0.area.set_input(input);
    }

    fn is_visible(&self) -> bool {
        self.0.window.is_visible() && !self.0.hiding.get()
    }

    fn show(&self, top_center: Point) {
        let card = &self.0;
        let Some(platform) = card.platform.upgrade() else { return };
        card.hiding.set(false);
        let was_visible = card.window.is_visible();
        let top_left = platform.screen_space().from_core(pt((top_center.x - card.size.width / 2.0).round(), top_center.y.round()));
        // Mapped before the card, so the card is above it.
        if card.catcher.borrow().is_none() {
            let bar = platform.main_bar_inset(top_left);
            *card.catcher.borrow_mut() = Some(ClickCatcher::new(&platform, top_left, bar));
        }
        place(&platform, &card.window, &card.monitor, top_left, card.size, 0.0);
        card.window.set_visible(true);
        card.window.present();
        card.area.redraw();
        if !was_visible {
            card.fade(0.0, 1.0, 0.16, || {});
        } else {
            card.epoch.set(card.epoch.get().wrapping_add(1));
            card.window.set_opacity(1.0);
        }
    }

    fn hide(&self) {
        let card = &self.0;
        if !card.window.is_visible() || card.hiding.get() {
            return;
        }
        card.hiding.set(true);
        // Nothing to catch once it is going away.
        card.catcher.borrow_mut().take();
        let me = Rc::downgrade(card);
        card.fade(1.0, 0.0, 0.14, move || {
            if let Some(card) = me.upgrade() {
                if card.hiding.get() {
                    card.window.set_visible(false);
                    card.hiding.set(false);
                    card.window.set_opacity(1.0);
                }
            }
        });
    }
}

// MARK: click-away

/// A transparent surface over the monitor (below the bar, so the tray icon still gets its clicks) that
/// reports a click anywhere on it.
struct ClickCatcher {
    _window: OwnedWindow,
}

type ClickHandler = Rc<dyn Fn()>;

thread_local! {
    /// Who hears about the click: set by `monitor_clicks_elsewhere`, cleared when its token goes.
    static ON_CLICK: RefCell<Option<(u64, ClickHandler)>> = const { RefCell::new(None) };
}

impl ClickCatcher {
    fn new(platform: &Rc<LinuxPlatform>, near: Point, bar_inset: f64) -> ClickCatcher {
        let window = layer_window(CATCHER_NAMESPACE, Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        for e in [Edge::Top, Edge::Left, Edge::Right, Edge::Bottom] {
            window.set_anchor(e, true);
        }
        window.set_margin(Edge::Top, bar_inset as i32);
        let monitor_name = platform.screen_space().monitor_containing(near).map(|m| m.name.clone());
        if let Some(gdk) = monitor_name.clone().and_then(|n| platform.gdk_monitor(&n)) {
            window.set_monitor(Some(&gdk));
        }
        let area = gtk4::DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        // Nearly clear, but not nothing: a surface with no pixels at all may never be shown.
        area.set_draw_func(|_, cr, _, _| {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.004);
            let _ = cr.paint();
        });
        window.set_child(Some(&area));
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        click.connect_pressed(|_, _, _, _| {
            let handler = ON_CLICK.with(|h| h.borrow().as_ref().map(|(_, f)| f.clone()));
            if let Some(f) = handler {
                f();
            }
        });
        window.add_controller(click);
        if std::env::var_os("MO_DEBUG").is_some() {
            eprintln!("media-overlay: click catcher over {:?}, bar {bar_inset}", monitor_name);
            window.connect_map(|_| eprintln!("media-overlay: click catcher mapped"));
        }
        window.set_visible(true);
        ClickCatcher { _window: window }
    }
}

/// Keeps the click handler until dropped.
pub struct ClickAwayToken(u64);

thread_local! {
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(0) };
}

impl ClickAwayToken {
    pub fn set(handler: Box<dyn Fn()>) -> ClickAwayToken {
        let id = NEXT_TOKEN.with(|n| n.replace(n.get() + 1));
        ON_CLICK.with(|h| *h.borrow_mut() = Some((id, Rc::from(handler))));
        ClickAwayToken(id)
    }
}

impl Drop for ClickAwayToken {
    /// Clears the handler only if it is still this token's: a newer token's stays.
    fn drop(&mut self) {
        ON_CLICK.with(|h| {
            let mut h = h.borrow_mut();
            if h.as_ref().is_some_and(|(id, _)| *id == self.0) {
                *h = None;
            }
        });
    }
}

// MARK: settings

/// The settings page: centred on the screen that has focus, above everything, closed with Esc or its corner button.
pub struct SettingsWindow {
    window: OwnedWindow,
    area: Rc<ViewArea>,
}

impl SettingsWindow {
    pub fn new(platform: &Rc<LinuxPlatform>, content: ContentRef) -> Rc<SettingsWindow> {
        let size = content.size();
        let window = layer_window(SETTINGS_NAMESPACE, Layer::Overlay);
        let area = ViewArea::new(platform, content);
        window.set_default_size(size.width as i32, size.height as i32);

        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&area.widget));
        let close = gtk4::Button::with_label("\u{d7}");
        close.add_css_class("flat");
        close.add_css_class("circular");
        close.set_halign(gtk4::Align::End);
        close.set_valign(gtk4::Align::Start);
        close.set_margin_top(6);
        close.set_margin_end(6);
        overlay.add_overlay(&close);
        window.set_child(Some(&overlay));

        // Weak: a strong one in its own handlers would keep the window alive.
        let w = window.downgrade();
        close.connect_clicked(move |_| w.upgrade().into_iter().for_each(|w| w.set_visible(false)));
        let w = window.downgrade();
        area.set_on_key(move |k| {
            if *k == gtk4::gdk::Key::Escape {
                w.upgrade().into_iter().for_each(|w| w.set_visible(false));
                return true;
            }
            false
        });
        // The page animates (the marker, the knob): redraw it with the display, up to thirty times a second.
        let (a, last) = (Rc::downgrade(&area), Cell::new(0i64));
        window.add_tick_callback(move |_, clock| {
            let t = clock.frame_time();
            if t - last.get() >= 33_000 {
                last.set(t);
                if let Some(a) = a.upgrade() {
                    a.redraw();
                }
            }
            glib::ControlFlow::Continue
        });
        Rc::new(SettingsWindow { window, area })
    }

    pub fn show(&self) {
        self.window.set_visible(true);
        self.window.present();
        self.area.widget.grab_focus();
        self.area.redraw();
    }

    pub fn redraw(&self) {
        if self.window.is_visible() {
            self.area.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler() -> Option<ClickHandler> {
        ON_CLICK.with(|h| h.borrow().as_ref().map(|(_, f)| f.clone()))
    }

    #[test]
    fn an_old_click_away_token_leaves_a_newer_handler_alone() {
        let heard = Rc::new(Cell::new(0));
        let old = ClickAwayToken::set(Box::new(|| {}));
        let h = heard.clone();
        let new = ClickAwayToken::set(Box::new(move || h.set(h.get() + 1)));
        drop(old);
        handler().expect("the newer handler is still set")();
        assert_eq!(heard.get(), 1);
        drop(new);
        assert!(handler().is_none());
    }
}
