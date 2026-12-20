//! The overlay window on Linux: a transparent wlr-layer-shell surface with no decorations, placed with margins
//! from the top-left corner of its monitor. Clicks reach it only where the core says the record is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef, PointerCursor, PointerEvent, ScrollEvent, SurfaceLevel};
use overlay_core::{ControllerRef, KeyPress, OverlayController, OverlaySurface};
use smithay_client_toolkit::seat::{
    keyboard::Keysym,
    pointer::{AxisScroll, PointerEventKind as Kind},
};

use crate::cadence::Pace;
use crate::layer_shell::{self, layer_window, place, Anchor, Event, Layer, OwnedWindow};
use crate::menu;
use crate::platform::LinuxPlatform;
use crate::region::{self, Cell as Rect};

/// Draws one frame of the scene into the compositor it is given. False when it couldn't (the core is mid-frame).
pub type SceneFn = Box<dyn Fn(&mut dyn overlay_draw::Compositor) -> bool>;

/// How finely the input region follows the record, and how often (every n-th frame).
const REGION_STEP: i32 = 5;
const REGION_EVERY: u32 = 3;
const REGION_PLAYBACK: u32 = 15;

fn region_interval(pace: Pace, tracking: bool) -> u32 {
    match pace {
        // At 30 fps, 15 frames would leave the moving arm stale for half a second.
        Pace::Steady if tracking => REGION_PLAYBACK / 2,
        Pace::Playback if tracking => REGION_PLAYBACK,
        _ => REGION_EVERY,
    }
}

#[test]
fn steady_tracking_updates_the_tonearm_hit_area_within_a_quarter_second() {
    let interval = region_interval(Pace::Steady, true);
    assert!(Pace::Steady.period(120.) * interval <= std::time::Duration::from_millis(250));
    assert_eq!(region_interval(Pace::Steady, false), REGION_EVERY);
}

// Changing a layer window's output remaps it and ends Wayland's implicit pointer grab.
// Leave the grabbed window in place and draw on a click-through window until release.
struct DragPreview {
    window: OwnedWindow,
    monitor: RefCell<Option<String>>,
}

impl DragPreview {
    fn new(source: &State) -> Self {
        let window = layer_window(LinuxPlatform::LAYER_NAMESPACE, source.window.layer());
        window.set_anchor(Anchor::TOP | Anchor::LEFT);
        window.set_keyboard_mode(layer_shell::KeyboardMode::None);
        let size = source.window_size();
        window.set_default_size(size.width as i32, size.height as i32);
        source.window.move_picture_to(&window);
        window.set_region(Vec::new());
        Self { window, monitor: RefCell::new(None) }
    }
}

struct State {
    platform: Weak<LinuxPlatform>,
    size: Size,
    zoom: Cell<f64>,
    input: RefCell<Option<InputRef>>,
    controller: RefCell<Weak<RefCell<OverlayController>>>,
    origin: Cell<Point>,
    display_point: Cell<Point>,
    input_top_left: Cell<Point>,
    dragging: Cell<bool>,
    touching: Cell<bool>,
    preview: RefCell<Option<DragPreview>>,
    monitor: RefCell<Option<String>>,
    visible: Cell<bool>,
    passes: Cell<bool>,
    /// While a context menu is open the window catches clicks everywhere, so the menu's anchor stays live.
    menu_open: Cell<bool>,
    popover: RefCell<Option<Rc<menu::Popup>>>,
    /// The region last handed to Wayland, so an unchanged one isn't sent again.
    applied: RefCell<Option<Vec<Rect>>>,
    grid: RefCell<overlay_core::controller::RegionCache>,
    frames: Cell<u32>,
    window: OwnedWindow,
    scene: SceneFn,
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
    pub fn new(platform: &Rc<LinuxPlatform>, size: Size, scene: SceneFn) -> Option<Rc<LayerSurface>> {
        if !crate::runtime::started() {
            return None;
        }
        let window = layer_window(LinuxPlatform::LAYER_NAMESPACE, Layer::Top);
        window.set_anchor(Anchor::TOP | Anchor::LEFT);
        window.set_default_size(size.width as i32, size.height as i32);

        platform.attach_window(&window);
        let st = Rc::new(State {
            platform: Rc::downgrade(platform),
            size,
            zoom: Cell::new(1.0),
            input: RefCell::new(None),
            controller: RefCell::new(Weak::new()),
            origin: Cell::new(Point::ZERO),
            display_point: Cell::new(Point::ZERO),
            input_top_left: Cell::new(Point::ZERO),
            dragging: Cell::new(false),
            touching: Cell::new(false),
            preview: RefCell::new(None),
            monitor: RefCell::new(None),
            visible: Cell::new(false),
            passes: Cell::new(false),
            menu_open: Cell::new(false),
            popover: RefCell::new(None),
            applied: RefCell::new(None),
            grid: RefCell::default(),
            frames: Cell::new(0),
            window,
            scene,
        });
        install_input(&st);
        // Pictures the GPU finishes between frames go straight to the window, while it is shown.
        let weak = Rc::downgrade(&st);
        crate::gpu::set_overlay(move |picture| {
            if let Some(st) = weak.upgrade() {
                st.show_picture(picture);
            }
        });
        Some(Rc::new(LayerSurface { st }))
    }

    /// How the surface asks the core what is clickable (the region follows it).
    pub fn set_controller(&self, controller: &ControllerRef) {
        *self.st.controller.borrow_mut() = Rc::downgrade(controller);
        self.st.apply_region(true);
    }

    /// Request a new frame; every few frames, also keeps the input region on the record.
    /// Call it outside the controller's own frame (the hit test reads the controller).
    pub fn redraw(&self, controller: &overlay_core::OverlayController) {
        let Some(p) = self.st.platform.upgrade() else { return };
        // Disc rotation doesn't move the hit targets. A slowly tracking arm needs
        // far fewer grid samples than a drag, a cue or a docking transition.
        let m = &controller.model;
        let tracking = m.dock != overlay_core::Dock::Menubar
            && m.arm_travel.v.abs() < 1.0
            && m.deck_angle.v.abs() < 0.001
            && m.stash.v.abs() < 0.001
            && m.deck_presence.v.abs() < 0.001;
        let Some(pace) = p.update(controller, self.st.visible.get(), tracking) else { return };
        self.st.paint();
        let every = region_interval(pace, tracking);
        let n = self.st.frames.get() + 1;
        if n >= every || pace == Pace::Settled || self.st.applied.borrow().is_none() {
            self.st.frames.set(0);
            self.st.apply_region(false);
        } else {
            self.st.frames.set(n);
        }
    }
}

impl OverlaySurface for LayerSurface {
    fn set_input(&self, input: InputRef) {
        self.st.window.drop_input.replace(Some(input.clone()));
        *self.st.input.borrow_mut() = Some(input);
    }

    fn is_visible(&self) -> bool {
        self.st.visible.get()
    }

    fn passes_clicks_through(&self) -> bool {
        self.st.passes.get()
    }

    fn set_passes_clicks_through(&self, on: bool) {
        // With a hit test, Wayland already passes through every transparent area.
        self.st.passes.set(on);
    }

    fn set_level(&self, level: SurfaceLevel) {
        self.st.window.set_layer(if level == SurfaceLevel::AboveMenus { Layer::Overlay } else { Layer::Top });
    }

    fn prefers_dark(&self) -> bool {
        self.st.platform.upgrade().map(|p| p.prefers_dark()).unwrap_or(true)
    }

    fn set_scale(&self, scale: f64) {
        let st = &self.st;
        st.zoom.set(scale);
        let size = st.window_size();
        st.window.set_default_size(size.width as i32, size.height as i32);
        if let Some(preview) = st.preview.borrow().as_ref() {
            preview.window.set_default_size(size.width as i32, size.height as i32);
        }
        st.applied.borrow_mut().take();
        st.grid.take();
    }

    /// `p` is the bottom-left corner in core coordinates (y up).
    fn set_origin(&self, p: Point, display_point: Point) {
        let st = &self.st;
        if p == st.origin.get() && display_point == st.display_point.get() && st.monitor.borrow().is_some() {
            return;
        }
        st.origin.set(p);
        st.display_point.set(display_point);
        st.place();
    }

    fn show(&self) {
        self.st.visible.set(true);
        self.st.window.set_visible(true);
        self.st.interact();
        self.st.apply_region(true);
    }

    /// Hidden with nothing kept: no picture (one still on the GPU is thrown away when it finishes) and no
    /// menu, so the next `show` starts from a fresh frame rather than flashing the last one.
    fn hide(&self) {
        let st = &self.st;
        st.visible.set(false);
        st.end_drag();
        menu::close(&st.popover);
        st.menu_open.set(false);
        st.window.clear();
        crate::gpu::forget_overlay();
        st.window.set_visible(false);
    }

    fn set_cursor(&self, c: PointerCursor) {
        crate::runtime::client().cursor(c == PointerCursor::Grabbing);
    }
}

impl State {
    fn interact(&self) {
        if let Some(p) = self.platform.upgrade() {
            p.interact();
        }
    }

    fn window_size(&self) -> Size {
        let zoom = self.zoom.get();
        Size::new((self.size.width * zoom).round(), (self.size.height * zoom).round())
    }

    /// Draws the scene on the GPU (see `gpu`) without waiting: the whole frame comes back as one texture,
    /// shown once the GPU has finished it (and only when the picture changed), by a later frame or by the
    /// renderer's poll.
    fn paint(&self) {
        // The grab stays on the original monitor while the preview presents the frame.
        let scale = self.preview.borrow().as_ref().map_or(&self.window, |p| &p.window).scale();
        if let Some(picture) = crate::gpu::zoomed_frame(self.size, scale, self.zoom.get(), |comp| (self.scene)(comp)) {
            self.show_picture(&picture);
        }
    }

    /// Shows a finished frame, unless the window was hidden since it was asked for.
    fn show_picture(&self, picture: &crate::gpu::Picture) {
        if self.visible.get() {
            let preview = self.preview.borrow();
            let window = preview.as_ref().map_or(&self.window, |p| &p.window);
            window.show_picture(picture.frame.clone());
        }
    }

    /// Puts the window where `origin` says, on the monitor that holds it.
    fn place(&self) {
        let Some(platform) = self.platform.upgrade() else { return };
        // Top-left corner in the y-down layout.
        let space = platform.screen_space();
        let top_left = space.to_core(self.top_left_core());
        let point = space.to_core(self.display_point.get());
        if self.dragging.get() || self.preview.borrow().is_some() {
            let target = space.monitor_containing(point).map(|m| m.name.as_str());
            let mut preview = self.preview.borrow_mut();
            // Without global pointer coordinates, keep the event origin fixed from the first
            // movement. Compositor motion events can lag behind applied window margins.
            let local_pointer = self.touching.get() || !platform.tracks_pointer_globally();
            if local_pointer || preview.is_some() || target != self.monitor.borrow().as_deref() {
                let preview = preview.get_or_insert_with(|| DragPreview::new(self));
                place(&platform, &preview.window, &preview.monitor, top_left, point);
                preview.window.set_visible(true);
                return;
            }
        }
        let origin = self.top_left_core();
        if self.input_top_left.replace(origin) != origin {
            platform.origin_changed();
        }
        place(&platform, &self.window, &self.monitor, top_left, point);
    }

    fn end_drag(&self) {
        self.dragging.set(false);
        self.touching.set(false);
        if let Some(preview) = self.preview.take() {
            preview.window.move_picture_to(&self.window);
            self.place();
        }
    }

    fn reopen(&self, closed: bool) {
        let Some(platform) = self.platform.upgrade() else { return };
        platform.forget_screens();
        let space = platform.screen_space();
        let retained = space.screens().into_iter().find(|s| Some(&s.monitor.name) == self.monitor.borrow().as_ref()).map(|s| {
            let (x, y) = self.window.top_left(&s.monitor);
            let top = pt(s.frame.min_x() + x as f64, s.frame.max_y() - y as f64);
            (s.visible, top - self.top_left_core())
        });
        if let Some(c) = self.controller.borrow().upgrade() {
            c.borrow_mut().displays_changed(retained);
        }
        // Even when the core position is unchanged, the y-down origin may have shifted.
        self.place();
        if closed && self.visible.get() && !self.window.is_visible() {
            log(|| "the overlay's monitor went away: showing it again".into());
            crate::gpu::forget_overlay();
            self.window.set_visible(true);
        }
        platform.wake();
        self.apply_region(true);
    }

    /// Top-left of the window in core coordinates.
    fn top_left_core(&self) -> Point {
        let o = self.origin.get();
        pt(o.x, o.y + self.window_size().height)
    }

    /// What should catch clicks right now, in window pixels.
    fn wanted_region(&self) -> Option<Vec<Rect>> {
        let size = self.window_size();
        let (w, h) = (size.width as i32, size.height as i32);
        if self.menu_open.get() {
            self.grid.take();
            return Some(region::whole(w, h));
        }
        // Keep the shape installed when the pointer leaves. Clearing it until
        // the next cursor poll loses a quick press when returning to the tab.
        match self.controller.borrow().upgrade() {
            Some(controller) => {
                // Borrow once for the entire grid. A reentrant show during a
                // controller update must not replace the last region with holes.
                let Ok(controller) = controller.try_borrow() else {
                    return None;
                };
                let tl = self.top_left_core();
                self.grid
                    .borrow_mut()
                    .sample(&controller, tl, |hit| region::sample(w, h, REGION_STEP, |x, y| hit(pt(tl.x + x, tl.y - y))))
            }
            // Before the core installs the hit test, fall back to the disc.
            None if self.passes.get() => {
                let r = self.platform.upgrade().map(|p| p.disc_hit_radius()).unwrap_or(100.0) * self.zoom.get();
                let (cx, cy) = (size.width / 2.0, size.height / 2.0);
                self.grid.take();
                Some(region::sample(w, h, REGION_STEP, |x, y| (x - cx).hypot(y - cy) < r))
            }
            None => {
                self.grid.take();
                Some(region::whole(w, h))
            }
        }
    }

    fn apply_region(&self, force: bool) {
        let cells = match self.wanted_region() {
            Some(cells) => cells,
            None if force => self.applied.borrow().clone().unwrap_or_default(),
            None => return,
        };
        if !force && self.applied.borrow().as_deref() == Some(cells.as_slice()) {
            return;
        }
        self.window.set_region(cells.clone());
        *self.applied.borrow_mut() = Some(cells);
    }

    fn event(&self, x: f64, y: f64, ms: u32, alt_held: bool) -> PointerEvent {
        let location = match self.platform.upgrade() {
            _ if self.touching.get() => {
                let top = self.input_top_left.get();
                pt(top.x + x, top.y - y)
            }
            Some(p) => p.pointer_for_event(pt(x, y), self.input_top_left.get()),
            None => pt(0.0, 0.0),
        };
        PointerEvent { location, timestamp: f64::from(ms) / 1000.0, alt_held }
    }

    fn input(&self) -> Option<InputRef> {
        self.interact();
        self.input.borrow().clone()
    }
}

fn install_input(st: &Rc<State>) {
    let weak = Rc::downgrade(st);
    st.window.on_event(move |event| {
        let Some(st) = weak.upgrade() else { return };
        match event {
            Event::Outputs | Event::Closed => {
                if let Some(p) = st.platform.upgrade() {
                    p.forget_screens();
                    p.wake();
                }
                let closed = matches!(event, Event::Closed);
                let w = weak.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                    if let Some(st) = w.upgrade() {
                        st.reopen(closed)
                    }
                });
            }
            Event::DropHover(active) => {
                crate::gpu::with(|g| g.set_drop_hover(active));
                st.interact();
            }
            Event::Scale => {
                if let Some(p) = st.platform.upgrade() {
                    p.wake()
                }
            }
            Event::Cancel => {
                if st.dragging.get() {
                    if let Some(c) = st.controller.borrow().upgrade() {
                        c.borrow_mut().cancel_pointer();
                    }
                    st.end_drag();
                }
            }
            Event::Key(sym) => {
                if let Some(k) = key(sym) {
                    with_input(&st.input(), |h| h.key(k));
                }
            }
            Event::Pointer(e, m, touch) => {
                if st.dragging.get() && st.touching.get() != touch {
                    return;
                }
                let (x, y) = e.position;
                match e.kind {
                    Kind::Press { button: 0x110, time, .. } => {
                        st.dragging.set(true);
                        st.touching.set(touch);
                        let top = st.top_left_core();
                        let down =
                            PointerEvent { location: pt(top.x + x, top.y - y), timestamp: time as f64 / 1000., alt_held: m.alt };
                        with_input(&st.input(), |h| h.pointer_down(down));
                    }
                    Kind::Release { button: 0x110, time, .. } if st.dragging.get() => {
                        let up = st.event(x, y, time, m.alt);
                        with_input(&st.input(), |h| h.pointer_up(up));
                        st.end_drag();
                        st.apply_region(true);
                    }
                    Kind::Press { button: 0x111, .. } => show_menu(&st, x, y),
                    Kind::Motion { .. } | Kind::Enter { .. } => {
                        if let Some(p) = st.platform.upgrade() {
                            p.interact();
                            p.pointer_seen(pt(x, y), st.input_top_left.get(), st.dragging.get());
                        }
                        if let Kind::Motion { time } = e.kind {
                            if st.dragging.get() {
                                let drag = st.event(x, y, time, m.alt);
                                with_input(&st.input(), |h| h.pointer_dragged(drag));
                            }
                        }
                    }
                    Kind::Leave { .. } => {
                        if let Some(p) = st.platform.upgrade() {
                            p.pointer_left()
                        }
                    }
                    Kind::Axis { horizontal, vertical, source, .. } => {
                        let precise = !matches!(
                            source,
                            Some(
                                wayland_client::protocol::wl_pointer::AxisSource::Wheel
                                    | wayland_client::protocol::wl_pointer::AxisSource::WheelTilt
                            )
                        );
                        let delta = |a: AxisScroll| {
                            if a.value120 != 0 {
                                -(a.value120 as f64) / 120.
                            } else if a.discrete != 0 {
                                -(a.discrete as f64)
                            } else {
                                -a.absolute
                            }
                        };
                        let scroll = ScrollEvent { dx: delta(horizontal), dy: delta(vertical), precise, shift_held: m.shift };
                        with_input(&st.input(), |h| h.scrolled(scroll));
                    }
                    _ => {}
                }
            }
        }
    });
}
pub fn key(sym: Keysym) -> Option<KeyPress> {
    match sym {
        Keysym::space => Some(KeyPress::Space),
        Keysym::Escape => Some(KeyPress::Escape),
        Keysym::Left => Some(KeyPress::Left),
        Keysym::Right => Some(KeyPress::Right),
        other => other.key_char().filter(|c| !c.is_control()).map(|c| KeyPress::Character(c.to_string())),
    }
}

fn show_menu(st: &Rc<State>, x: f64, y: f64) {
    // Asked with no borrow of ours held; the entries run later.
    let Some(entries) = with_input(&st.input(), |h| h.context_menu()).filter(|e| !e.is_empty()) else { return };
    // The input region must cover the menu's anchor while it is open.
    st.menu_open.set(true);
    st.apply_region(false);
    let w = Rc::downgrade(st);
    menu::replace(&st.popover, &st.window, &entries, pt(x, y), move || {
        if let Some(st) = w.upgrade() {
            st.interact();
            st.menu_open.set(false);
            st.apply_region(false);
        }
    });
}
