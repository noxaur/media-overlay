//! The overlay window on Linux: a transparent wlr-layer-shell surface with no decorations, placed with margins
//! from the top-left corner of its monitor. Clicks reach it only where the core says the record is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::gdk;
use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef, PointerCursor, PointerEvent, ScrollEvent, SurfaceLevel};
use overlay_core::{ControllerRef, KeyPress, OverlayController, OverlaySurface};

use crate::cadence::Pace;
use crate::layer_shell::{self, layer_window, place, Edge, Layer, LayerShell, OwnedWindow};
use crate::menu;
use crate::platform::LinuxPlatform;
use crate::region::{self, Cell as Rect};
use crate::scene::SceneWidget;

/// Draws one frame of the scene into the compositor it is given. False when it couldn't (the core is mid-frame).
pub type SceneFn = Box<dyn Fn(&mut dyn overlay_draw::Compositor) -> bool>;

/// How finely the input region follows the record, and how often (every n-th frame).
const REGION_STEP: i32 = 5;
const REGION_EVERY: u32 = 3;
const REGION_PLAYBACK: u32 = 15;

// Changing a layer window's output remaps it and ends GTK's implicit pointer grab.
// Leave the grabbed window in place and draw on a click-through window until release.
struct DragPreview {
    window: OwnedWindow,
    area: SceneWidget,
    monitor: RefCell<Option<String>>,
}

impl DragPreview {
    fn new(source: &State) -> Self {
        let window = layer_window(LinuxPlatform::LAYER_NAMESPACE, source.window.layer());
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_keyboard_mode(layer_shell::KeyboardMode::None);
        let size = source.window_size();
        let area = SceneWidget::new(size.width as i32, size.height as i32);
        window.set_default_size(size.width as i32, size.height as i32);
        source.area.move_picture_to(&area);
        window.set_child(Some(&gtk4::GraphicsOffload::new(Some(&area))));
        window.connect_realize(|w| {
            if let Some(surface) = w.surface() {
                surface.set_input_region(Some(&cairo::Region::create()));
            }
        });
        Self { window, area, monitor: RefCell::new(None) }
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
    preview: RefCell<Option<DragPreview>>,
    monitor: RefCell<Option<String>>,
    visible: Cell<bool>,
    passes: Cell<bool>,
    /// While a context menu is open the window catches clicks everywhere, so the menu's anchor stays live.
    menu_open: Cell<bool>,
    popover: RefCell<Option<gtk4::Popover>>,
    /// The region last handed to GDK, so an unchanged one isn't sent again.
    applied: RefCell<Option<Vec<Rect>>>,
    grid: RefCell<overlay_core::controller::RegionCache>,
    frames: Cell<u32>,
    window: OwnedWindow,
    area: SceneWidget,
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
        if !crate::runtime::started() || !layer_shell::is_supported() {
            return None;
        }
        let window = layer_window(LinuxPlatform::LAYER_NAMESPACE, Layer::Top);
        let area = SceneWidget::new(size.width as i32, size.height as i32);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_default_size(size.width as i32, size.height as i32);

        window.set_child(Some(&gtk4::GraphicsOffload::new(Some(&area))));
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
            area,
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
        let weak = Rc::downgrade(&st);
        st.window.connect_realize(move |window| {
            if let Some(st) = weak.upgrade() {
                // GTK's integer scale factor misses fractional changes on Wayland.
                if let Some(surface) = window.surface() {
                    let platform = st.platform.clone();
                    surface.connect_scale_notify(move |_| {
                        if let Some(p) = platform.upgrade() {
                            p.wake();
                        }
                    });
                }
                st.apply_region(true);
            }
        });
        watch_monitors(&st);
        Some(Rc::new(LayerSurface { st }))
    }

    /// How the surface asks the core what is clickable (the region follows it).
    pub fn set_controller(&self, controller: &ControllerRef) {
        *self.st.controller.borrow_mut() = Rc::downgrade(controller);
        self.st.apply_region(true);
    }

    /// Ask GTK for a new frame; every few frames, also keeps the input region on the record.
    /// Call it outside the controller's own frame (the hit test reads the controller).
    pub fn redraw(&self, controller: &overlay_core::OverlayController) {
        let Some(p) = self.st.platform.upgrade() else { return };
        let Some(pace) = p.update(controller, self.st.visible.get()) else { return };
        self.st.paint();
        // Disc rotation doesn't move the hit targets. A slowly tracking arm needs
        // far fewer grid samples than a drag, a cue or a docking transition.
        let m = &controller.model;
        let tracking = pace == Pace::Playback && m.dock != overlay_core::Dock::Menubar
            && m.arm_travel.v.abs() < 1.0 && m.deck_angle.v.abs() < 0.001
            && m.stash.v.abs() < 0.001 && m.deck_presence.v.abs() < 0.001;
        let every = if tracking { REGION_PLAYBACK } else { REGION_EVERY };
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
        st.area.resize(size.width as i32, size.height as i32);
        st.window.set_default_size(size.width as i32, size.height as i32);
        if let Some(preview) = st.preview.borrow().as_ref() {
            preview.area.resize(size.width as i32, size.height as i32);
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
        st.area.clear();
        crate::gpu::forget_overlay();
        st.window.set_visible(false);
    }

    fn set_cursor(&self, c: PointerCursor) {
        self.st.area.set_cursor_from_name(Some(if c == PointerCursor::Grabbing { "grabbing" } else { "default" }));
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
        let surface = self.preview.borrow().as_ref().and_then(|p| p.window.surface())
            .or_else(|| self.window.surface());
        let scale = surface.map(|s| s.scale()).unwrap_or(1.0);
        if let Some(picture) = crate::gpu::zoomed_frame(self.size, scale, self.zoom.get(), |comp| (self.scene)(comp)) {
            self.show_picture(&picture);
        }
    }

    /// Shows a finished frame, unless the window was hidden since it was asked for.
    fn show_picture(&self, picture: &crate::gpu::Picture) {
        if self.visible.get() {
            let preview = self.preview.borrow();
            let area = preview.as_ref().map_or(&self.area, |p| &p.area);
            area.show_texture(&picture.texture, picture.origin, picture.scale / self.zoom.get());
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
            let local_pointer = !platform.tracks_pointer_globally() && space.monitors.len() > 1;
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
        if let Some(preview) = self.preview.take() {
            preview.area.move_picture_to(&self.area);
            self.place();
        }
    }

    /// Maps the window afresh on a monitor that is still there. The compositor closes a layer surface whose
    /// monitor went away (unplugged, switched off, rearranged), and nothing brings it back by itself: the
    /// record would be gone (or, with gtk4-layer-shell 1.3+, GTK would go on drawing into a surface no one shows).
    /// `closed`: the compositor closed it; otherwise a monitor went, and it is reopened only if it was on it.
    fn reopen(&self, closed: bool) {
        let Some(platform) = self.platform.upgrade() else { return };
        let on_screen = self.monitor.borrow().as_deref().is_some_and(|m| platform.gdk_monitor(m).is_some());
        if !closed && on_screen {
            return;
        }
        platform.forget_screens();
        self.monitor.borrow_mut().take();
        self.window.set_visible(false);
        self.area.clear();
        crate::gpu::forget_overlay();
        self.window.set_monitor(None);
        if !self.visible.get() {
            return;
        }
        log(|| "the overlay's monitor went away: showing it again".into());
        self.place();
        self.window.set_visible(true);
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
                self.grid.borrow_mut().sample(&controller, tl, |hit| {
                    region::sample(w, h, REGION_STEP, |x, y| hit(pt(tl.x + x, tl.y - y)))
                })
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
        let Some(surface) = self.window.surface() else {
            log(|| "input region: no surface yet".into());
            return;
        };
        let cells = match self.wanted_region() {
            Some(cells) => cells,
            None if force => self.applied.borrow().clone().unwrap_or_default(),
            None => return,
        };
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
            Some(p) => p.pointer_for_event(pt(x, y), self.input_top_left.get()),
            None => pt(0.0, 0.0),
        };
        PointerEvent { location, timestamp: f64::from(ms) / 1000.0, alt_held: state.contains(gdk::ModifierType::ALT_MASK) }
    }

    fn input(&self) -> Option<InputRef> {
        self.interact();
        self.input.borrow().clone()
    }
}

/// Keeps the overlay on screen when monitors go away: when the compositor closes its surface, and when GDK
/// loses a monitor (gtk4-layer-shell 1.3+ no longer reports the close), the window is mapped again a moment
/// later, once the new layout has settled.
fn watch_monitors(st: &Rc<State>) {
    let later = |weak: Weak<State>, closed: bool| {
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(st) = weak.upgrade() {
                st.reopen(closed);
            }
        });
    };
    let weak = Rc::downgrade(st);
    st.window.connect_close_request(move |w| {
        w.set_visible(false);
        later(weak.clone(), true);
        glib::Propagation::Stop
    });
    if let Some(display) = gdk::Display::default() {
        let weak = Rc::downgrade(st);
        display.monitors().connect_items_changed(move |_, _, removed, _| {
            if let Some(platform) = weak.upgrade().and_then(|st| st.platform.upgrade()) {
                platform.forget_screens();
                platform.wake();
            }
            if removed > 0 {
                later(weak.clone(), false);
            }
        });
    }
}

fn install_input(st: &Rc<State>) {
    let area = &st.area;

    // Browsers can initially propose MOVE. Explicitly negotiate a copy so the
    // source keeps its selection, and read the original MIME data on release.
    let formats = gdk::ContentFormats::new(crate::surface_drop::FORMATS);
    let target = gtk4::DropTargetAsync::new(Some(formats.clone()), gdk::DragAction::COPY);
    let w = Rc::downgrade(st);
    target.connect_accept(move |_, drop| {
        formats.match_(&drop.formats())
            && w.upgrade().and_then(|st| with_input(&st.input(), |h| h.accepts_spotify_drops())).unwrap_or(false)
    });
    target.connect_drag_enter(|_, _, _, _| gdk::DragAction::COPY);
    target.connect_drag_motion(|_, _, _, _| gdk::DragAction::COPY);
    let w = Rc::downgrade(st);
    target.connect_drop(move |_, drop, _, _| {
        let (w, drop) = (w.clone(), drop.clone());
        crate::mainloop::spawn(async move {
            let read = glib::future_with_timeout(std::time::Duration::from_secs(2), crate::surface_drop::read(&drop));
            let accepted = match (w.upgrade(), read.await) {
                (Some(st), Ok(Some(item))) => with_input(&st.input(), |h| h.drop_spotify(item)).unwrap_or(false),
                _ => false,
            };
            drop.finish(if accepted { gdk::DragAction::COPY } else { gdk::DragAction::empty() });
        });
        true
    });
    area.add_css_class("spotify-drop");
    area.add_controller(target);

    let drag = gtk4::GestureDrag::new();
    drag.set_button(1);
    let start = Rc::new(Cell::new(Point::ZERO));
    let (w, s) = (Rc::downgrade(st), start.clone());
    drag.connect_drag_begin(move |g, x, y| {
        let Some(st) = w.upgrade() else { return };
        st.dragging.set(true);
        s.set(pt(x, y));
        log(|| format!("pointer down at {x}, {y}"));
        // Pick the control from the press event. A compositor query here can
        // already be several motion events ahead and turn a hub drag into a seek.
        let top = st.top_left_core();
        let e = PointerEvent {
            location: pt(top.x + x, top.y - y),
            timestamp: f64::from(g.current_event_time()) / 1000.0,
            alt_held: g.current_event_state().contains(gdk::ModifierType::ALT_MASK),
        };
        with_input(&st.input(), |h| h.pointer_down(e));
    });
    let (w, s) = (Rc::downgrade(st), start.clone());
    drag.connect_drag_update(move |g, dx, dy| {
        let Some(st) = w.upgrade() else { return };
        let e = st.event(g, s.get().x + dx, s.get().y + dy);
        with_input(&st.input(), |h| h.pointer_dragged(e));
    });
    let w = Rc::downgrade(st);
    drag.connect_drag_end(move |g, dx, dy| {
        let Some(st) = w.upgrade() else { return };
        let e = st.event(g, start.get().x + dx, start.get().y + dy);
        log(|| format!("pointer up at {:?}", e.location));
        with_input(&st.input(), |h| h.pointer_up(e));
        // GTK still uses the event's native surface while unwinding this callback.
        st.dragging.set(false);
        if st.preview.borrow().is_some() {
            glib::idle_add_local_once(move || {
                if !st.dragging.get() {
                    st.end_drag();
                    st.apply_region(true);
                }
            });
        }
    });
    area.add_controller(drag);

    let click = gtk4::GestureClick::new();
    click.set_button(3);
    let w = Rc::downgrade(st);
    click.connect_pressed(move |_, _, x, y| {
        if let Some(st) = w.upgrade() {
            show_menu(&st, x, y);
        }
    });
    area.add_controller(click);

    // Pointer over the window: the fallback pointer position when the compositor can't tell us.
    let motion = gtk4::EventControllerMotion::new();
    let seen = {
        let w = Rc::downgrade(st);
        move |_: &gtk4::EventControllerMotion, x, y| {
            let Some(st) = w.upgrade() else { return };
            if let Some(p) = st.platform.upgrade() {
                p.interact();
                p.pointer_seen(pt(x, y), st.input_top_left.get(), st.dragging.get());
            }
        }
    };
    motion.connect_enter(seen.clone());
    motion.connect_motion(seen);
    let w = Rc::downgrade(st);
    motion.connect_leave(move |_| {
        if let Some(p) = w.upgrade().and_then(|st| st.platform.upgrade()) {
            p.pointer_left();
        }
    });
    area.add_controller(motion);

    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    let w = Rc::downgrade(st);
    scroll.connect_scroll(move |c, dx, dy| {
        let Some(st) = w.upgrade() else { return glib::Propagation::Proceed };
        let precise = c.unit() == gdk::ScrollUnit::Surface;
        // GTK: positive is down/right. The core follows macOS: positive is up/left.
        let shift_held = c.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
        let e = ScrollEvent { dx: -dx, dy: -dy, precise, shift_held };
        log(|| format!("scroll: {e:?}"));
        with_input(&st.input(), |h| h.scrolled(e));
        glib::Propagation::Stop
    });
    area.add_controller(scroll);

    // Keys, once the record has been clicked (keyboard mode on-demand).
    let keys = gtk4::EventControllerKey::new();
    let w = Rc::downgrade(st);
    keys.connect_key_pressed(move |_, keyval, _, _| {
        let Some(st) = w.upgrade() else { return glib::Propagation::Proceed };
        let Some(k) = key(keyval) else { return glib::Propagation::Proceed };
        glib::Propagation::from(with_input(&st.input(), |h| h.key(k)).unwrap_or(false))
    });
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

fn show_menu(st: &Rc<State>, x: f64, y: f64) {
    // Asked with no borrow of ours held; the entries run later.
    let Some(entries) = with_input(&st.input(), |h| h.context_menu()).filter(|e| !e.is_empty()) else { return };
    // The input region must cover the menu's anchor while it is open.
    st.menu_open.set(true);
    st.apply_region(false);
    let w = Rc::downgrade(st);
    menu::replace(&st.popover, &st.area, &entries, pt(x, y), move || {
        if let Some(st) = w.upgrade() {
            st.interact();
            st.menu_open.set(false);
            st.apply_region(false);
        }
    });
}
