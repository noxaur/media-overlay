//! The overlay window on Linux: a transparent wlr-layer-shell surface with no decorations, placed with margins
//! from the top-left corner of its monitor. Clicks reach it only where the core says the record is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::gdk;
use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef, MenuEntry, MenuKind, PointerCursor, PointerEvent, ScrollEvent, SurfaceLevel};
use overlay_core::{KeyPress, OverlaySurface};

use crate::layer_shell::{self, Edge, KeyboardMode, Layer, LayerShell};
use crate::platform::LinuxPlatform;
use crate::region::{self, Cell as Rect};

/// Draws one frame into the window's Cairo context: `(cr, width, height, scale factor)`, in logical pixels.
pub type DrawFn = Box<dyn Fn(&cairo::Context, f64, f64, f64)>;

/// Answers whether a point (core coordinates, y up) is on the record, its deck or its tab.
pub type HitTest = Rc<dyn Fn(Point) -> bool>;

/// A record tucked into an edge shared with another monitor stays on its own until its centre is this far over.
const MONITOR_MARGIN: f64 = 160.0;
/// How finely the input region follows the record, and how often (every n-th frame).
const REGION_STEP: i32 = 5;
const REGION_EVERY: u32 = 3;

struct State {
    platform: Weak<LinuxPlatform>,
    size: Size,
    input: RefCell<Option<InputRef>>,
    hit: RefCell<Option<HitTest>>,
    origin: Cell<Point>,
    monitor: RefCell<Option<String>>,
    visible: Cell<bool>,
    passes: Cell<bool>,
    level: Cell<SurfaceLevel>,
    /// While a context menu is open the window catches clicks everywhere, so the menu's anchor stays live.
    menu_open: Cell<bool>,
    popover: RefCell<Option<gtk4::Popover>>,
    /// The region last handed to GDK, so an unchanged one isn't sent again.
    applied: RefCell<Option<Vec<Rect>>>,
    frames: Cell<u32>,
    window: gtk4::Window,
    area: gtk4::DrawingArea,
}

pub struct LayerSurface {
    st: Rc<State>,
}

fn debug() -> bool {
    std::env::var_os("MO_DEBUG").is_some()
}

fn log(s: impl FnOnce() -> String) {
    if debug() {
        eprintln!("media-overlay: {}", s());
    }
}

impl LayerSurface {
    /// None when this session can't do layer-shell (X11, GNOME): the caller falls back to the terminal.
    pub fn new(platform: &Rc<LinuxPlatform>, size: Size, draw: DrawFn) -> Option<Rc<LayerSurface>> {
        if !crate::runtime::started() || !layer_shell::is_supported() {
            return None;
        }
        let window = gtk4::Window::new();
        let area = gtk4::DrawingArea::new();
        window.init_layer_shell();
        window.set_namespace(Some(LinuxPlatform::LAYER_NAMESPACE));
        window.set_layer(Layer::Top);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        // -1: ignore other layers' exclusive zones, so margins count from the monitor's own corner.
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        window.set_default_size(size.width as i32, size.height as i32);
        window.set_title(Some("Media Overlay"));
        window.add_css_class("media-overlay");

        area.set_size_request(size.width as i32, size.height as i32);
        window.set_child(Some(&area));
        area.set_draw_func(move |a, cr, w, h| draw(cr, f64::from(w), f64::from(h), f64::from(a.scale_factor())));

        let st = Rc::new(State {
            platform: Rc::downgrade(platform),
            size,
            input: RefCell::new(None),
            hit: RefCell::new(None),
            origin: Cell::new(Point::ZERO),
            monitor: RefCell::new(None),
            visible: Cell::new(false),
            passes: Cell::new(false),
            level: Cell::new(SurfaceLevel::Floating),
            menu_open: Cell::new(false),
            popover: RefCell::new(None),
            applied: RefCell::new(None),
            frames: Cell::new(0),
            window,
            area,
        });
        install_input(&st);
        let weak = Rc::downgrade(&st);
        st.window.connect_realize(move |_| {
            if let Some(st) = weak.upgrade() {
                st.apply_region(true);
            }
        });
        Some(Rc::new(LayerSurface { st }))
    }

    /// How the surface asks the core what is clickable (the region follows it).
    pub fn set_hit_test(&self, hit: HitTest) {
        *self.st.hit.borrow_mut() = Some(hit);
        self.st.apply_region(true);
    }

    /// Ask GTK for a new frame; every few frames, also keeps the input region on the record.
    /// Call it outside the controller's own frame (the hit test reads the controller).
    pub fn redraw(&self) {
        if !self.st.visible.get() {
            return;
        }
        self.st.area.queue_draw();
        let n = self.st.frames.get().wrapping_add(1);
        self.st.frames.set(n);
        if n % REGION_EVERY == 0 {
            self.st.apply_region(false);
        }
    }

    /// The Cairo-drawn window, for tests and tools.
    pub fn window(&self) -> &gtk4::Window {
        &self.st.window
    }
}

// MARK: OverlaySurface

impl OverlaySurface for LayerSurface {
    fn set_input(&self, input: InputRef) {
        *self.st.input.borrow_mut() = Some(input);
    }

    fn is_visible(&self) -> bool {
        self.st.visible.get()
    }

    fn passes_clicks_through(&self) -> bool {
        self.st.passes.get()
    }

    fn set_passes_clicks_through(&self, on: bool) {
        if self.st.passes.replace(on) != on {
            // Applied by `redraw`, after the controller's frame: the hit test can't run inside it.
            self.st.applied.borrow_mut().take();
        }
    }

    fn level(&self) -> SurfaceLevel {
        self.st.level.get()
    }

    fn set_level(&self, level: SurfaceLevel) {
        self.st.level.set(level);
        self.st.window.set_layer(if level == SurfaceLevel::AboveMenus { Layer::Overlay } else { Layer::Top });
    }

    fn prefers_dark(&self) -> bool {
        self.st.platform.upgrade().map(|p| p.prefers_dark()).unwrap_or(true)
    }

    /// `p` is the bottom-left corner in core coordinates (y up).
    fn set_origin(&self, p: Point) {
        let st = &self.st;
        if p == st.origin.get() && st.monitor.borrow().is_some() {
            return;
        }
        st.origin.set(p);
        let Some(platform) = st.platform.upgrade() else { return };
        let space = platform.screen_space();
        // Top-left corner in the y-down layout.
        let top_left = space.from_core(pt(p.x, p.y + st.size.height));
        let center = pt(top_left.x + st.size.width / 2.0, top_left.y + st.size.height / 2.0);
        let current = st.monitor.borrow().clone();
        let Some(mon) = space.monitor_for(center, current.as_deref(), MONITOR_MARGIN) else {
            st.window.set_margin(Edge::Left, top_left.x as i32);
            st.window.set_margin(Edge::Top, top_left.y as i32);
            return;
        };
        if current.as_deref() != Some(mon.name.as_str()) {
            if let Some(gdk) = platform.gdk_monitor(&mon.name) {
                *st.monitor.borrow_mut() = Some(mon.name.clone());
                st.window.set_monitor(Some(&gdk));
            }
        }
        let f = mon.logical_frame();
        st.window.set_margin(Edge::Left, (top_left.x - f.min_x()).round() as i32);
        st.window.set_margin(Edge::Top, (top_left.y - f.min_y()).round() as i32);
    }

    fn show(&self) {
        self.st.visible.set(true);
        self.st.window.set_visible(true);
        self.st.apply_region(true);
    }

    fn hide(&self) {
        self.st.visible.set(false);
        self.st.window.set_visible(false);
    }

    fn set_cursor(&self, c: PointerCursor) {
        self.st.area.set_cursor_from_name(Some(if c == PointerCursor::Grabbing { "grabbing" } else { "default" }));
    }
}

// MARK: click-through

impl State {
    /// Top-left of the window in core coordinates.
    fn top_left_core(&self) -> Point {
        let o = self.origin.get();
        pt(o.x, o.y + self.size.height)
    }

    /// What should catch clicks right now, in window pixels.
    fn wanted_region(&self) -> Vec<Rect> {
        let (w, h) = (self.size.width as i32, self.size.height as i32);
        if self.menu_open.get() {
            return region::whole(w, h);
        }
        let global = self.platform.upgrade().map(|p| p.tracks_pointer_globally()).unwrap_or(false);
        // The core watches the pointer itself and turns input back on over the record.
        if self.passes.get() && global {
            return Vec::new();
        }
        let hit = self.hit.borrow().clone();
        match hit {
            Some(hit) => {
                let tl = self.top_left_core();
                region::sample(w, h, REGION_STEP, |x, y| hit(pt(tl.x + x, tl.y - y)))
            }
            // Without the core's answer: the whole window, or just the disc where the pointer can't be tracked.
            None if self.passes.get() => {
                let r = self.platform.upgrade().map(|p| p.disc_hit_radius()).unwrap_or(100.0);
                let (cx, cy) = (self.size.width / 2.0, self.size.height / 2.0);
                region::sample(w, h, REGION_STEP, |x, y| (x - cx).hypot(y - cy) < r)
            }
            None => region::whole(w, h),
        }
    }

    fn apply_region(&self, force: bool) {
        let Some(surface) = self.window.surface() else {
            log(|| "input region: no surface yet".into());
            return;
        };
        let cells = self.wanted_region();
        if !force && self.applied.borrow().as_deref() == Some(cells.as_slice()) {
            return;
        }
        let rects: Vec<cairo::RectangleInt> = cells.iter().map(|c| cairo::RectangleInt::new(c.x, c.y, c.width, c.height)).collect();
        log(|| format!("input region: {} rectangles", rects.len()));
        surface.set_input_region(Some(&cairo::Region::create_rectangles(&rects)));
        *self.applied.borrow_mut() = Some(cells);
    }

    fn event(&self, controller: &impl IsA<gtk4::EventController>, x: f64, y: f64) -> PointerEvent {
        let state = controller.current_event_state();
        let ms = controller.current_event_time();
        let location = match self.platform.upgrade() {
            Some(p) => p.pointer_for_event(pt(x, y), self.top_left_core()),
            None => pt(0.0, 0.0),
        };
        PointerEvent { location, timestamp: f64::from(ms) / 1000.0, alt_held: state.contains(gdk::ModifierType::ALT_MASK) }
    }

    fn input(&self) -> Option<InputRef> {
        self.input.borrow().clone()
    }
}

// MARK: input

fn install_input(st: &Rc<State>) {
    let area = &st.area;

    // Primary button: press, drag, release.
    let drag = gtk4::GestureDrag::new();
    drag.set_button(1);
    let start = Rc::new(Cell::new(Point::ZERO));
    {
        let (w, start) = (Rc::downgrade(st), start.clone());
        drag.connect_drag_begin(move |g, x, y| {
            let Some(st) = w.upgrade() else { return };
            start.set(pt(x, y));
            log(|| format!("pointer down at {x}, {y}"));
            let e = st.event(g, x, y);
            with_input(&st.input(), |h| h.pointer_down(e));
        });
    }
    {
        let (w, start) = (Rc::downgrade(st), start.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(st) = w.upgrade() else { return };
            let s = start.get();
            let e = st.event(g, s.x + dx, s.y + dy);
            with_input(&st.input(), |h| h.pointer_dragged(e));
        });
    }
    {
        let (w, start) = (Rc::downgrade(st), start.clone());
        drag.connect_drag_end(move |g, dx, dy| {
            let Some(st) = w.upgrade() else { return };
            let s = start.get();
            let e = st.event(g, s.x + dx, s.y + dy);
            log(|| format!("pointer up at {:?}", e.location));
            with_input(&st.input(), |h| h.pointer_up(e));
        });
    }
    area.add_controller(drag);

    // Secondary button: the context menu.
    let click = gtk4::GestureClick::new();
    click.set_button(3);
    {
        let w = Rc::downgrade(st);
        click.connect_pressed(move |_, _, x, y| {
            if let Some(st) = w.upgrade() {
                show_menu(&st, x, y);
            }
        });
    }
    area.add_controller(click);

    // Pointer over the window: the fallback pointer position when the compositor can't tell us.
    let motion = gtk4::EventControllerMotion::new();
    {
        let w = Rc::downgrade(st);
        motion.connect_motion(move |_, x, y| {
            if let Some(st) = w.upgrade() {
                if let Some(p) = st.platform.upgrade() {
                    p.pointer_seen(pt(x, y), st.top_left_core());
                }
            }
        });
    }
    area.add_controller(motion);

    // Wheel and touchpad.
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    {
        let w = Rc::downgrade(st);
        scroll.connect_scroll(move |c, dx, dy| {
            let Some(st) = w.upgrade() else { return glib::Propagation::Proceed };
            let precise = c.unit() == gdk::ScrollUnit::Surface;
            // GTK: positive is down/right. The core follows macOS: positive is up/left.
            let e = ScrollEvent { dx: -dx, dy: -dy, precise };
            with_input(&st.input(), |h| h.scrolled(e));
            glib::Propagation::Stop
        });
    }
    area.add_controller(scroll);

    // Keys, once the record has been clicked (keyboard mode on-demand).
    let keys = gtk4::EventControllerKey::new();
    {
        let w = Rc::downgrade(st);
        keys.connect_key_pressed(move |_, keyval, _, _| {
            let Some(st) = w.upgrade() else { return glib::Propagation::Proceed };
            let Some(k) = key(keyval) else { return glib::Propagation::Proceed };
            if with_input(&st.input(), |h| h.key(k)).unwrap_or(false) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    st.window.add_controller(keys);
}

pub fn key(keyval: gdk::Key) -> Option<KeyPress> {
    match keyval {
        gdk::Key::space => Some(KeyPress::Space),
        gdk::Key::Escape => Some(KeyPress::Escape),
        gdk::Key::Left => Some(KeyPress::Left),
        gdk::Key::Right => Some(KeyPress::Right),
        other => other.to_unicode().filter(|c| !c.is_control()).map(|c| KeyPress::Character(c.to_string())),
    }
}

// MARK: context menu

fn show_menu(st: &Rc<State>, x: f64, y: f64) {
    // Asked with no borrow of ours held; the entries run later.
    let Some(entries) = with_input(&st.input(), |h| h.context_menu()).filter(|e| !e.is_empty()) else { return };
    if let Some(old) = st.popover.borrow_mut().take() {
        old.unparent();
    }
    let pop = gtk4::Popover::new();
    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list.add_css_class("menu");
    for e in &entries {
        match e.kind {
            MenuKind::Separator => list.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal)),
            MenuKind::Label => {
                let l = gtk4::Label::new(Some(&e.title));
                l.add_css_class("dim-label");
                l.set_xalign(0.0);
                l.set_margin_start(10);
                l.set_margin_end(10);
                l.set_margin_top(4);
                l.set_margin_bottom(4);
                list.append(&l);
            }
            MenuKind::Action(_) => list.append(&menu_button(&pop, e)),
        }
    }
    pop.set_child(Some(&list));
    pop.set_has_arrow(false);
    pop.set_parent(&st.area);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.set_position(gtk4::PositionType::Bottom);
    // The input region must cover the menu's anchor while it is open.
    st.menu_open.set(true);
    st.apply_region(false);
    let w = Rc::downgrade(st);
    pop.connect_closed(move |_| {
        if let Some(st) = w.upgrade() {
            st.menu_open.set(false);
            st.apply_region(false);
        }
    });
    *st.popover.borrow_mut() = Some(pop.clone());
    pop.popup();
}

fn menu_button(pop: &gtk4::Popover, e: &MenuEntry) -> gtk4::Button {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let title = gtk4::Label::new(Some(&format!("{}{}", if e.checked { "\u{2713} " } else { "" }, e.title)));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    row.append(&title);
    if let Some(s) = &e.shortcut {
        let hint = gtk4::Label::new(Some(&if s == " " { "Space".to_string() } else { s.to_uppercase() }));
        hint.add_css_class("dim-label");
        row.append(&hint);
    }
    let button = gtk4::Button::new();
    button.set_child(Some(&row));
    button.add_css_class("flat");
    let (pop, entry) = (pop.clone(), e.clone());
    button.connect_clicked(move |_| {
        pop.popdown();
        entry.activate();
    });
    button
}
