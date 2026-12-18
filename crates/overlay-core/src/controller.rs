use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::{Rc, Weak};

use crate::audio::OutputVolume;
use crate::docking::{DockingPolicy, Landing};
use crate::flags::{FeatureFlag, FlagWatch};
use crate::geom::{pt, vec2, Point, Rect, Vector};
use crate::math::{remainder, smoothstep, Spring};
use crate::model::{metrics, tab_layout, Dock, Model, Side};
use crate::platform::{
    Display, InputRef, KeyPress, MenuEntry, OverlayInputHandler, OverlaySurface, Platform, PointerCursor, PointerEvent,
    ScrollEvent, StatusAreaItem, StatusPanel, SurfaceLevel, Token,
};
use crate::turntable::{self, DeckKey};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    None,
    Window { offset: Vector, mounted: bool },
    Platter { last_angle: f64 },
    Tab { side: Side, start: Point, start_center: Point, item: Option<tab_layout::Item> },
    // The vinyl turntable.
    Arm { start: f64 },
    DeckBody { offset: f64 },
    Pulley,
    /// The physical slot pressed and the key it held then, so a turning cabinet cannot change the action.
    DeckButton { slot: usize, key: DeckKey },
    Volume { last_y: f64 },
}

pub type ControllerRef = Rc<RefCell<OverlayController>>;

/// Runs the frame loop and turns pointer input into window motion or platter motion.
/// Talks to the system only through `Platform`, `OverlaySurface` and `StatusAreaItem`.
pub struct OverlayController {
    pub model: Model,
    pub platform: Rc<dyn Platform>,
    pub surface: Rc<dyn OverlaySurface>,
    pub policy: DockingPolicy,
    me: Weak<RefCell<OverlayController>>,

    last_time: f64,
    now: f64,

    // The projected drag chooses the target independently of these springs.
    cx: Spring,
    cy: Spring,
    target: Point,
    dragging: bool,
    // Screen coordinate of the bezel through the entire tuck or restore.
    tab_edge: Option<f64>,

    grab: Grab,
    mouse_down_at: Point,
    moved: bool,
    velocity: Vector,
    last_drag_point: Point,
    last_drag_time: f64,
    press_point: Option<Vector>,
    scroll_release_at: f64,
    zoom_scroll: f64,
    last_zoom: f64,

    // Menu bar mode.
    status_item: Option<Box<dyn StatusAreaItem>>,
    /// The dropdown the record opens into, made with the status item.
    status_panel: Option<Box<dyn StatusPanel>>,
    menubar_open: bool,
    click_away: Option<Token>,
    /// When a click elsewhere last closed the dropdown, so the same click landing on the icon doesn't reopen it.
    closed_by_click_away_at: f64,
    /// The system volume, turned by the deck's knob. Made on first use.
    volume: Option<Option<Box<dyn OutputVolume>>>,
    last_volume_read: f64,
    /// The level the knob was last turned to, and when: a turn goes on from there, not from a stepped device's rounding.
    volume_intent: Option<(f64, f64)>,
    _flag_watch: Option<FlagWatch>,
    /// Set by the flag observer; handled on the next frame (the change may come from inside the controller).
    flags_dirty: Rc<Cell<bool>>,
    /// The flags the dropdown was built from.
    panel_flags: Vec<bool>,
}

const MENUBAR_KEY: &str = "livesInMenubar";

/// Runs `f` on the controller behind `me`, unless it is gone or already busy.
fn with(me: &Weak<RefCell<OverlayController>>, f: impl FnOnce(&mut OverlayController)) {
    if let Some(rc) = me.upgrade() {
        if let Ok(mut c) = rc.try_borrow_mut() {
            f(&mut c)
        }
    }
}

impl OverlayController {
    pub fn new(model: Model, platform: Rc<dyn Platform>, surface: Rc<dyn OverlaySurface>) -> ControllerRef {
        let policy = DockingPolicy::new(platform.capabilities());
        let rc = Rc::new_cyclic(|me| {
            RefCell::new(OverlayController {
                model,
                platform: platform.clone(),
                surface: surface.clone(),
                policy,
                me: me.clone(),
                last_time: 0.0,
                now: 0.0,
                cx: Spring::new(0.0),
                cy: Spring::new(0.0),
                target: Point::ZERO,
                dragging: false,
                tab_edge: None,
                grab: Grab::None,
                mouse_down_at: Point::ZERO,
                moved: false,
                velocity: Vector::ZERO,
                last_drag_point: Point::ZERO,
                last_drag_time: 0.0,
                press_point: None,
                scroll_release_at: 0.0,
                zoom_scroll: 0.0,
                last_zoom: 0.0,
                status_item: None,
                status_panel: None,
                menubar_open: false,
                click_away: None,
                closed_by_click_away_at: -1.0,
                volume: None,
                last_volume_read: -1.0,
                volume_intent: None,
                _flag_watch: None,
                flags_dirty: Rc::new(Cell::new(false)),
                panel_flags: Vec::new(),
            })
        });

        let weak = Rc::downgrade(&rc);
        let input: InputRef = weak.clone();
        surface.set_input(input);
        {
            let mut c = rc.borrow_mut();
            c.model.apply_style_flags();

            // Start near the right edge, a little above centre.
            let vf = platform.main_display().map(|d| d.visible_frame).unwrap_or(Rect::new(0.0, 0.0, 1440.0, 900.0));
            let r = metrics::DISC_RADIUS * c.model.flags.scale_percent() as f64 / 100.0;
            let start = pt(vf.max_x() - r - 70.0, vf.mid_y() + vf.height * 0.12);
            c.cx.x = start.x;
            c.cy.x = start.y;
            c.target = start;
            c.sync_scale();
            c.place();
            let menubar_open_env = std::env::var_os("MO_START_MENUBAR_OPEN").is_some();
            if c.policy.can_live_in_menubar() && menubar_open_env {
                // For screenshots: start in the menu bar with the dropdown open.
                c.enter_menubar(false);
                let w = weak.clone();
                platform.run_after(0.6, Box::new(move || with(&w, |c| c.open_from_menubar())));
            } else if c.policy.can_live_in_menubar() && platform.preferences().bool(MENUBAR_KEY) {
                c.enter_menubar(false);
            } else {
                surface.show();
                if std::env::var_os("MO_START_STASHED").is_some() {
                    c.toggle_stash();
                }
            }

            let dirty = c.flags_dirty.clone();
            c._flag_watch = Some(c.model.flags.observe(move || dirty.set(true)));
        }

        // Runs while the surface is hidden too, so the menu bar icon keeps spinning.
        let w = weak.clone();
        platform.start_frame_clock(Box::new(move |t| with(&w, |c| c.frame(t))));
        rc
    }

    fn r(&self) -> f64 {
        self.policy.r
    }

    fn scale(&self) -> f64 {
        self.r() / metrics::DISC_RADIUS
    }

    fn local(&self, delta: Vector) -> Vector {
        delta * (1.0 / self.scale())
    }

    fn sync_scale(&mut self) {
        // The menu bar card has its own fixed layout and disc slot.
        let scale = if self.model.dock == Dock::Menubar { 1.0 } else { self.model.flags.scale_percent() as f64 / 100.0 };
        let radius = metrics::DISC_RADIUS * scale;
        if self.r() == radius {
            return;
        }
        let dock = self.model.dock;
        // The animated centre can overshoot onto the next display during the tuck.
        let display = if dock == Dock::Compact { self.tab_display(self.target) } else { self.platform.display_at(self.target) };
        let reach = if self.model.dock == Dock::Hidden { turntable::PLATTER_RADIUS } else { turntable::BODY_OUTER };
        let delta = (scale - self.scale()) * reach;
        self.policy.r = radius;
        self.surface.set_scale(scale);
        if let Some(vf) = display.map(|d| d.visible_frame) {
            if dock == Dock::Compact {
                // Keep the tab under the pointer even across several rapid resize events.
                let before = self.target;
                self.stash(self.model.tab_side, before.y, vf);
                self.cx.x += self.target.x - before.x;
                self.cy.x += self.target.y - before.y;
            } else if dock.is_mounted() {
                // Move both ends of the spring so resizing pivots at the cabinet without disturbing a landing.
                let a = self.model.deck_angle_goal;
                let shift = vec2(-delta * a.cos(), -delta * a.sin());
                self.cx.x += shift.dx;
                self.cy.x += shift.dy;
                self.target = self.target + shift;
                if let Grab::Window { offset, .. } = &mut self.grab {
                    offset.dx += shift.dx;
                    offset.dy += shift.dy;
                } else if matches!(self.grab, Grab::Platter { .. }) {
                    // A change of pivot is not a turn of the record.
                    let rel = self.local(self.last_drag_point - self.center());
                    self.grab = Grab::Platter { last_angle: rel.dy.atan2(rel.dx) };
                    self.press_point = Some(rel);
                }
            } else if dock == Dock::Free && !self.dragging {
                self.target = self.policy.clamp_on_screen(self.target, vf, 24.0);
            }
        }
        self.place();
    }

    /// Centre of the window (and the record) in screen coordinates.
    pub fn center(&self) -> Point {
        pt(self.cx.x, self.cy.x)
    }

    /// Whether the record (or its tab) is under `p`, the way `frame` decides click-through.
    pub fn hit(&self, p: Point) -> bool {
        self.hit_local(p, self.local(p - self.center()))
    }

    fn hit_local(&self, p: Point, rel: Vector) -> bool {
        let dist = rel.length();
        let r = metrics::DISC_RADIUS;
        match self.model.dock {
            Dock::Hidden => dist < turntable::PLATTER_RADIUS || self.over_deck(rel),
            Dock::Free | Dock::Mounted => dist < r * 1.18 || self.over_deck(rel),
            Dock::Menubar => self.menubar_open && self.model.menubar.x < 0.3 && dist < r * 1.18 && !self.over_menu_bar(p),
            Dock::Compact => self.tab_rect().contains(p),
        }
    }

    fn accepts_menu_click(&self) -> bool {
        self.now - self.closed_by_click_away_at > 0.35
    }

    /// Click-away suppression uses frame time, so finish that interval before stopping the clock.
    pub fn menu_idle(&self) -> bool {
        self.model.dock == Dock::Menubar && !self.menubar_open && self.accepts_menu_click()
            && self.scroll_release_at == 0.0 && !self.model.icon_animating()
    }

    pub fn status_panel_visible(&self) -> bool {
        self.menubar_open && self.status_panel.as_ref().is_some_and(|panel| panel.is_visible())
    }

    // MARK: frame loop

    pub fn frame(&mut self, time: f64) {
        self.now = time;
        let dt = if self.last_time == 0.0 { 1.0 / 60.0 } else { (self.now - self.last_time).clamp(1.0 / 240.0, 1.0 / 20.0) };
        self.last_time = self.now;

        if self.flags_dirty.replace(false) {
            self.flags_changed();
        }

        if self.now > self.scroll_release_at {
            self.release_scroll_wind();
        }

        let visible = self.surface.is_visible();
        if !visible && self.model.dock == Dock::Menubar && !self.menubar_open {
            self.model.tick_icon(dt);
            return;
        }
        self.advance_window(dt, visible);

        // Keep the knob where the system volume is (it changes from the keyboard too), unless a hand is on it.
        if self.model.vinyl && self.now - self.last_volume_read > 0.3 {
            self.last_volume_read = self.now;
            if !matches!(self.grab, Grab::Volume { .. }) {
                self.model.output_level = self.volume().and_then(|v| v.level());
            }
        }

        let mouse = self.platform.mouse_location();
        let rel = self.local(mouse - self.center());

        if visible && !self.dragging {
            let hit = self.hit_local(mouse, rel);
            if self.surface.passes_clicks_through() == hit {
                self.surface.set_passes_clicks_through(!hit);
            }
        }

        if visible {
            self.model.dark = self.surface.prefers_dark();
        }
        let lean = self.edge_lean(self.center());
        let cursor = if self.model.dock == Dock::Compact || self.over_deck_controls(rel) { None } else { Some(rel) };
        let press = self.press_point;
        self.model.tick(dt, lean, cursor, press);
    }

    fn advance_window(&mut self, dt: f64, visible: bool) {
        if self.model.dock == Dock::Menubar && !self.menubar_open {
            if let Some(a) = self.status_item.as_ref().and_then(|s| s.anchor()) {
                // Home is the icon; follow it if the menu bar rearranges.
                self.target = a;
            }
        }

        if self.model.vinyl && matches!(self.model.dock, Dock::Mounted | Dock::Hidden | Dock::Compact) {
            // Edge moves are critically damped: a cabinet never swings past the bezel.
            self.cx.step1(self.target.x, dt, 29.0);
            self.cy.step1(self.target.y, dt, 29.0);
            self.place();
        } else if !self.dragging && visible {
            let omega_x = match self.model.dock {
                Dock::Free => 13.0,
                Dock::Menubar => 15.0,
                _ => 16.0,
            };
            let omega_y = if self.model.dock == Dock::Menubar { 15.0 } else { 13.0 };
            let damping = crate::tuning::damping(0.85);
            self.cx.step(self.target.x, dt, omega_x, damping);
            self.cy.step(self.target.y, dt, omega_y, damping);
            self.place();
        }

        if self.model.dock == Dock::Menubar {
            self.model.menubar_icon_opacity = if self.menubar_open { 1.0 } else { smoothstep(0.75, 0.97, self.model.menubar.x) };
            // Fully shrunk onto the icon: the floating record is gone, only the menu bar is left.
            if !self.menubar_open
                && !self.dragging
                && self.model.menubar.x > 0.985
                && visible
                && pt(self.cx.x, self.cy.x).distance(self.target) < 2.0
            {
                self.surface.hide();
            }
        } else {
            self.model.menubar_icon_opacity = 0.0;
        }
    }

    fn place(&mut self) {
        let scale = self.scale();
        let origin = pt(
            (self.cx.x - metrics::WINDOW_WIDTH * scale / 2.0).round(),
            (self.cy.x - metrics::WINDOW_HEIGHT * scale / 2.0).round(),
        );
        if let Some(edge) = self.tab_edge {
            let sign = self.model.tab_side.sign();
            // Compensate for the rounded window origin too, including fractional desktop scaling.
            self.model.tab_offset = (edge - origin.x) / scale - metrics::WINDOW_WIDTH / 2.0 - sign * tab_layout::INSET;
            if self.model.dock != Dock::Compact && self.model.dock_opacities().1 == 0.0 {
                self.tab_edge = None;
                self.model.tab_offset = 0.0;
            }
        }
        self.surface.set_origin(origin);
    }

    fn volume(&mut self) -> Option<&dyn OutputVolume> {
        if self.volume.is_none() {
            self.volume = Some(self.platform.make_volume());
        }
        self.volume.as_ref().and_then(|v| v.as_deref())
    }

    fn deck_shown(&self) -> bool {
        self.model.vinyl && (self.model.dock == Dock::Hidden || (self.model.dock.has_cabinet() && self.model.deck_presence.x > 0.5))
    }

    /// On the wooden deck or its arm (vinyl skin only).
    fn over_deck(&self, rel: Vector) -> bool {
        if !self.deck_shown() {
            return false;
        }
        let a = self.model.deck_angle.x;
        turntable::hits_arm(rel, a, self.model.arm_travel.x)
            || (self.model.dock.has_cabinet() && turntable::hits_loop(rel, a))
            || self.over_deck_controls(rel)
    }

    /// Over the deck's body, keys, knob or motor: hold the tilt still so they don't move under the pointer.
    fn over_deck_controls(&self, rel: Vector) -> bool {
        if !self.deck_shown() || !self.model.dock.has_cabinet() {
            return false;
        }
        let a = self.model.deck_angle.x;
        turntable::hits_body(rel, a)
            || turntable::hits_dial(rel, a)
            || turntable::hits_pulley(rel, a)
            || self.deck_button(rel).is_some()
    }

    fn deck_button(&self, rel: Vector) -> Option<(usize, DeckKey)> {
        turntable::button(rel, self.model.deck_angle.x, &self.model.deck_keys())
    }

    fn tab_item(&self, p: Point) -> Option<tab_layout::Item> {
        tab_layout::item_at_y(-(p.y - self.cy.x) / self.scale())
    }

    /// -1...1 in each axis: how far the disc sits toward a screen edge.
    fn edge_lean(&self, c: Point) -> Vector {
        let Some(vf) = self.platform.display_at(c).map(|d| d.visible_frame) else { return Vector::ZERO };
        let nx = (c.x - vf.mid_x()) / (vf.width / 2.0);
        let ny = (c.y - vf.mid_y()) / (vf.height / 2.0);
        let shape = |v: f64| smoothstep(0.0, 1.0, v.abs()).copysign(v);
        vec2(shape(nx), shape(ny))
    }

    fn tab_rect(&self) -> Rect {
        let h = tab_layout::HEIGHT * self.scale();
        let w = tab_layout::WIDTH * self.scale();
        let sign = self.model.tab_side.sign();
        let tab_x = self.tab_edge.unwrap_or(self.cx.x) - sign * tab_layout::INSET * self.scale();
        Rect::new(tab_x - w / 2.0, self.cy.x - h / 2.0, w, h)
    }

    /// In the menu bar strip itself, where the icon has to keep getting its clicks.
    fn over_menu_bar(&self, p: Point) -> bool {
        self.platform.display_at(p).and_then(|d| d.menu_bar_bottom).is_some_and(|bottom| p.y >= bottom)
    }

    /// On the status icon, give or take a few points.
    fn over_status_icon(&self, p: Point) -> bool {
        let anchor = self.status_item.as_ref().and_then(|s| s.anchor());
        anchor.is_some_and(|a| self.over_menu_bar(p) && (p.x - a.x).abs() <= metrics::MENUBAR_ITEM_WIDTH / 2.0 + 6.0)
    }

    fn in_menubar_zone(&self, p: Point) -> bool {
        self.policy.in_menubar_zone(p, self.platform.display_at(p).and_then(|d| d.menu_bar_bottom))
    }

    fn release_scroll_wind(&mut self) {
        if self.scroll_release_at > 0.0 {
            self.scroll_release_at = 0.0;
            self.model.deck.release();
            self.model.hand_on = false;
        }
    }

    // MARK: docking

    fn settle(&mut self, v: Vector) {
        let c = self.center();
        let Some(vf) = self.platform.display_at(c).map(|d| d.visible_frame) else { return };
        let projected = if self.model.vinyl { c } else { self.policy.projected(c, v) };

        // Dropped on (or flung at) the menu bar: become a menu bar app.
        if self.in_menubar_zone(c) || self.in_menubar_zone(projected) {
            if self.model.dock == Dock::Menubar {
                self.close_to_menubar()
            } else {
                self.enter_menubar(true)
            }
            return;
        }
        if self.model.dock == Dock::Menubar {
            // A small nudge leaves it hanging under the menu bar; a real pull takes it out.
            if self.menubar_open && c.distance(self.target) < 90.0 && v.length() < 600.0 {
                self.open_from_menubar(); // back into its dropdown, which comes back if it had folded away
                return;
            }
            self.leave_menubar();
        }
        self.land(self.policy.landing(projected, vf, self.model.vinyl), vf);
    }

    fn land(&mut self, landing: Landing, vf: Rect) {
        self.model.dock = landing.dock;
        self.target = landing.center;
        if let Some(angle) = landing.angle {
            self.model.deck_angle_goal = angle + 2.0 * PI * ((self.model.deck_angle_goal - angle) / (2.0 * PI)).round();
        }
        if landing.dock == Dock::Compact {
            let side = Side::nearest(self.target, vf);
            self.model.tab_side = side;
            self.tab_edge = Some(side.edge(vf));
        }
    }

    fn drag_edge(&mut self, raw: Point, vf: Rect) {
        self.land(self.policy.landing(raw, vf, true), vf);
        if self.model.dock == Dock::Free {
            self.cx = Spring::new(self.target.x);
            self.cy = Spring::new(self.target.y);
        }
        self.place();
    }

    fn detach(&mut self) {
        if !self.model.dock.is_mounted() {
            return;
        }
        if let Some(display) = self.platform.display_at(self.target) {
            self.model.dock = Dock::Free;
            self.target = self.policy.clamp_on_screen(self.target, display.visible_frame, turntable::BODY_OUTER * self.scale() - self.r() + 60.0);
        }
    }

    // The CD may sit over the next monitor. Sample just inside the tab's bezel.
    fn tab_display(&self, center: Point) -> Option<Display> {
        self.platform.display_at(pt(self.tab_edge? - self.model.tab_side.sign(), center.y))
    }

    fn stash(&mut self, side: Side, y: f64, vf: Rect) {
        self.land(self.policy.at_side(Dock::Compact, side, y, vf, self.model.vinyl), vf);
    }

    fn unstash(&mut self) {
        let Some(vf) = self.tab_display(self.target).map(|d| d.visible_frame) else { return };
        let side = self.model.tab_side;
        if self.model.vinyl {
            self.land(self.policy.at_side(Dock::Mounted, side, self.target.y, vf, true), vf);
        } else {
            self.model.dock = Dock::Free;
            self.target = pt(side.edge(vf) - side.sign() * (self.r() + 60.0), self.cy.x);
        }
    }

    // MARK: menu bar

    fn enter_menubar(&mut self, animated: bool) {
        if !self.policy.can_live_in_menubar() {
            return;
        }
        if self.status_item.is_none() {
            let Some(item) = self.platform.make_status_item() else { return };
            let w = self.me.clone();
            item.set_on_click(Box::new(move || with(&w, |c| c.menubar_clicked())));
            let w = self.me.clone();
            item.set_on_context_menu(Box::new(move || {
                let mut out = Vec::new();
                with(&w, |c| out = c.context_menu());
                out
            }));
            self.status_item = Some(item);
            self.make_status_panel();
        }
        self.model.dock = Dock::Menubar;
        self.sync_scale();
        self.menubar_open = false;
        self.model.menubar_goal = 1.0;
        if let Some(s) = &self.status_item {
            s.set_highlighted(false);
        }
        self.surface.set_level(SurfaceLevel::AboveMenus);
        self.click_away = None;
        self.platform.preferences().set(MENUBAR_KEY, Some(true));
        if let Some(a) = self.status_item.as_ref().and_then(|s| s.anchor()) {
            self.target = a;
        }
        if !animated {
            self.model.menubar.x = 1.0;
            self.model.menubar_icon_opacity = 1.0;
            self.surface.hide();
        }
    }

    fn leave_menubar(&mut self) {
        if !self.surface.is_visible() {
            if let Some(anchor) = self.status_item.as_ref().and_then(|item| item.anchor()) {
                self.cx = Spring::new(anchor.x);
                self.cy = Spring::new(anchor.y);
                self.place();
            }
        }
        self.click_away = None;
        if let Some(p) = &self.status_panel {
            p.hide();
        }
        self.status_panel = None;
        self.status_item = None;
        self.menubar_open = false;
        self.model.dock = Dock::Free;
        self.sync_scale();
        self.model.menubar_goal = 0.0;
        self.surface.set_level(SurfaceLevel::Floating);
        self.platform.preferences().set(MENUBAR_KEY, Some(false));
        if !self.surface.is_visible() {
            self.surface.show();
        }
    }

    /// The icon is a toggle: open drops the record into its dropdown, a second click puts it back.
    fn menubar_clicked(&mut self) {
        if self.menubar_open {
            self.close_to_menubar();
        } else if self.accepts_menu_click() {
            self.open_from_menubar();
        }
    }

    /// Drops the record down out of the icon, hanging just under the menu bar.
    fn open_from_menubar(&mut self) {
        if self.model.dock != Dock::Menubar {
            return;
        }
        let Some(a) = self.status_item.as_ref().and_then(|s| s.anchor()) else { return };
        let Some(display) = self.platform.display_at(a) else { return };
        // Without the bar's geometry, hang it from the top of the usable area.
        let vf = display.visible_frame;
        let bottom = display.menu_bar_bottom.unwrap_or(vf.max_y());
        let r = self.r();
        self.menubar_open = true;
        self.model.menubar_goal = 0.0;
        if let Some(s) = &self.status_item {
            s.set_highlighted(true);
        }
        if let Some(panel) = &self.status_panel {
            // Drop into the top of the dropdown card, which hangs from the menu bar under the icon.
            let half = metrics::PANEL_WIDTH / 2.0;
            let x = a.x.max(vf.min_x() + half + 8.0).min(vf.max_x() - half - 8.0);
            let top = bottom - metrics::PANEL_GAP;
            panel.show(pt(x, top));
            self.target = pt(x, top - metrics::PANEL_DISC_INSET - r);
        } else {
            self.target = pt(a.x.max(vf.min_x() + r + 24.0).min(vf.max_x() - r - 24.0), bottom - r - 36.0);
        }
        if !self.surface.is_visible() {
            self.cx = Spring::new(a.x);
            self.cy = Spring::new(a.y);
            self.place();
            self.surface.show();
        }
        // A click anywhere else puts it back, like a menu.
        self.click_away = None;
        let w = self.me.clone();
        self.click_away = self.platform.monitor_clicks_elsewhere(Box::new(move || {
            with(&w, |c| {
                if c.over_status_icon(c.platform.mouse_location()) {
                    return; // the icon toggles itself
                }
                c.closed_by_click_away_at = c.now;
                c.close_to_menubar();
            })
        }));
    }

    fn close_to_menubar(&mut self) {
        if self.model.dock != Dock::Menubar {
            return;
        }
        self.menubar_open = false;
        self.model.menubar_goal = 1.0;
        if let Some(s) = &self.status_item {
            s.set_highlighted(false);
        }
        if let Some(p) = &self.status_panel {
            p.hide();
        }
        self.click_away = None;
        if let Some(a) = self.status_item.as_ref().and_then(|s| s.anchor()) {
            self.target = a;
        }
    }

    fn current_panel_flags(&self) -> Vec<bool> {
        vec![self.model.flags.is_on(FeatureFlag::MENUBAR_CARD), self.model.flags.is_on(FeatureFlag::LIQUID_GLASS)]
    }

    fn make_status_panel(&mut self) {
        self.panel_flags = self.current_panel_flags();
        self.status_panel =
            if self.model.flags.is_on(FeatureFlag::MENUBAR_CARD) { self.platform.make_status_panel() } else { None };
        if let Some(p) = &self.status_panel {
            let input: InputRef = self.me.clone();
            p.set_input(input);
        }
    }

    // MARK: flags

    fn flags_changed(&mut self) {
        let vinyl = self.model.vinyl;
        let heart_was_on = self.model.spotify_heart;
        self.model.apply_style_flags();
        if !heart_was_on && self.model.spotify_heart {
            self.model.deck.media.request_like_access();
        }
        self.sync_scale();
        if self.model.vinyl != vinyl && self.model.dock == Dock::Compact {
            // The CD hangs past the edge and vinyl swaps in place: move to the new skin's home.
            if let Some(vf) = self.tab_display(self.target).map(|d| d.visible_frame) {
                self.stash(self.model.tab_side, self.target.y, vf);
            }
        }
        // The dropdown is built from flags (whether there is one, what it's made of): rebuild it closed.
        if self.status_item.is_some() && self.current_panel_flags() != self.panel_flags {
            if self.menubar_open {
                self.close_to_menubar();
            }
            if let Some(p) = &self.status_panel {
                p.hide();
            }
            self.make_status_panel();
        }
    }

    pub fn toggle_menubar(&mut self) {
        if self.model.dock == Dock::Menubar {
            self.leave_menubar();
            let c = self.center();
            if let Some(vf) = self.platform.display_at(c).map(|d| d.visible_frame) {
                let r = self.r();
                self.target = pt(c.x.max(vf.min_x() + r + 24.0).min(vf.max_x() - r - 24.0), vf.max_y() - r - 90.0);
            }
        } else if self.policy.can_live_in_menubar() {
            self.enter_menubar(true);
        }
    }

    pub fn toggle_stash(&mut self) {
        if self.model.dock == Dock::Menubar || !self.policy.can_tuck() {
            return;
        }
        if self.model.dock != Dock::Compact {
            let c = if self.model.dock.is_mounted() { self.target } else { self.center() };
            let vf = self.platform.display_at(c).map(|d| d.visible_frame).unwrap_or(Rect::ZERO);
            self.stash(Side::nearest(c, vf), c.y, vf);
        } else {
            self.unstash();
        }
    }

    fn turn_volume(&mut self, d: f64) {
        let now = self.now;
        let intent = self.volume_intent.and_then(|(level, at)| (now - at < 0.4).then_some(level));
        let knob = self.model.knob.x;
        let Some(volume) = self.volume() else { return };
        // Go on from the last turn while it's fresh; otherwise from what the output says now (it may have changed from the keyboard).
        let base = intent.or_else(|| volume.level()).unwrap_or(knob);
        let v = (base + d).clamp(0.0, 1.0);
        volume.set(v);
        // Show what the output actually took; a fixed-volume output reports no level.
        let level = volume.level();
        self.volume_intent = Some((v, now));
        self.model.output_level = level;
    }

    pub fn toggle_vinyl(&mut self) {
        self.model.flags.toggle(FeatureFlag::VINYL);
        self.flags_changed();
    }

    pub fn toggle_picture_disc(&mut self) {
        self.model.flags.toggle(FeatureFlag::PICTURE_DISC);
        self.model.apply_style_flags();
    }

    /// A menu row that runs `f` on this controller.
    fn entry(&self, title: impl Into<String>, f: impl Fn(&mut OverlayController) + 'static) -> MenuEntry {
        let w = self.me.clone();
        MenuEntry::action(title, move || with(&w, |c| f(c)))
    }
}

impl OverlayInputHandler for OverlayController {
    fn pointer_down(&mut self, e: PointerEvent) {
        let p = e.location;
        let c = self.center();
        let rel = self.local(p - c);
        let d = rel.length();
        let r = metrics::DISC_RADIUS;
        self.mouse_down_at = p;
        self.moved = false;
        self.velocity = Vector::ZERO;
        self.last_drag_point = p;
        self.last_drag_time = e.timestamp;
        self.dragging = true;
        if self.model.dock == Dock::Compact {
            let item = self.tab_item(p);
            self.grab = Grab::Tab { side: self.model.tab_side, start: p, start_center: self.target, item };
            if let Some(item) = item {
                self.model.pressed_button = Some(item as i32);
            }
            return;
        }
        if self.deck_shown() && !e.alt_held {
            let a = self.model.deck_angle.x;
            if self.model.dock.has_cabinet() {
                if let Some((slot, key)) = self.deck_button(rel) {
                    self.grab = Grab::DeckButton { slot, key };
                    self.model.pressed_deck_button = Some(slot);
                    return;
                }
                if turntable::hits_dial(rel, a) {
                    self.grab = Grab::Volume { last_y: p.y };
                    self.surface.set_cursor(PointerCursor::Grabbing);
                    return;
                }
                if turntable::hits_pulley(rel, a) {
                    self.grab = Grab::Pulley;
                    return;
                }
            }
            if turntable::hits_arm(rel, a, self.model.arm_travel.x) {
                // Lift the arm off the record to move it, like cueing by hand.
                // Keep the grab point where it is on the arm, so taking hold doesn't move the stylus.
                self.grab = Grab::Arm { start: self.model.arm_travel.x };
                self.model.arm_held = Some(self.model.arm_travel.x);
                // Let go of a scroll wind first, so its delayed seek can't undo the cue.
                self.release_scroll_wind();
                self.surface.set_cursor(PointerCursor::Grabbing);
                return;
            }
            if self.model.dock == Dock::Free && turntable::hits_body(rel, a) {
                // Swing the deck around the record to another side.
                self.grab = Grab::DeckBody { offset: self.model.deck_angle_goal - rel.dy.atan2(rel.dx) };
                self.surface.set_cursor(PointerCursor::Grabbing);
                return;
            }
        }
        if e.alt_held || d < r * 0.40 || d > r {
            // Hub, outer halo, or ⌥: pick up the whole thing.
            // Pick up a docked player relative to its wall, even if the previous
            // transition is still settling when a second press arrives.
            let mounted = self.model.dock.is_mounted();
            let mut anchor = if mounted { self.target } else { c };
            anchor.x += self.model.deck_angle_goal.cos() * self.policy.pickup_depth(self.model.dock);
            self.grab = Grab::Window { offset: anchor - p, mounted };
        } else {
            // Label area: put a hand on the record.
            self.grab = Grab::Platter { last_angle: rel.dy.atan2(rel.dx) };
            self.model.deck.grab();
            self.model.hand_on = true;
            self.press_point = Some(rel);
        }
        self.surface.set_cursor(PointerCursor::Grabbing);
    }

    fn pointer_dragged(&mut self, e: PointerEvent) {
        let p = e.location;
        if p.distance(self.mouse_down_at) > 3.0 {
            self.moved = true;
        }
        let dt_e = (e.timestamp - self.last_drag_time).max(1.0 / 240.0);
        let inst = vec2((p.x - self.last_drag_point.x) / dt_e, (p.y - self.last_drag_point.y) / dt_e);
        self.velocity = vec2(self.velocity.dx * 0.6 + inst.dx * 0.4, self.velocity.dy * 0.6 + inst.dy * 0.4);
        self.last_drag_point = p;
        self.last_drag_time = e.timestamp;

        let rel = self.local(p - self.center());
        match self.grab {
            Grab::Window { offset, mounted } => {
                if !self.moved {
                    return;
                }
                let raw = p + offset;
                let armed = !mounted && self.in_menubar_zone(raw);
                self.model.menubar_goal = if armed { 0.45 } else { 0.0 };
                if let Some(s) = &self.status_item {
                    s.set_highlighted(armed);
                }
                if self.model.vinyl && self.model.dock != Dock::Menubar && !armed {
                    let screen_point = if mounted { self.mouse_down_at } else { raw };
                    if let Some(display) = self.platform.display_at(screen_point) {
                        self.drag_edge(raw, display.visible_frame);
                        return;
                    }
                }
                if self.model.dock != Dock::Menubar {
                    self.model.dock = Dock::Free;
                }
                let v = if self.model.vinyl { Vector::ZERO } else { self.velocity };
                self.cx = Spring { x: raw.x, v: v.dx };
                self.cy = Spring { x: raw.y, v: v.dy };
                // Pulled clear of its dropdown: the card folds away and the record is yours to place.
                if self.menubar_open && raw.distance(self.target) > 90.0 {
                    if let Some(panel) = &self.status_panel {
                        if panel.is_visible() {
                            panel.hide();
                        }
                    }
                }
                self.place();
            }
            Grab::Platter { last_angle } => {
                let a = rel.dy.atan2(rel.dx);
                let delta = remainder(a - last_angle, 2.0 * PI);
                // Screen angles grow counter-clockwise; the record plays forward clockwise.
                self.model.deck.turn(-delta);
                self.press_point = Some(rel);
                self.grab = Grab::Platter { last_angle: a };
            }
            Grab::Arm { start } => {
                // A lifted arm plays nothing: it only moves. Where it's set down decides what happens.
                let a = turntable::cue_radius(start, self.local(p - self.mouse_down_at), self.model.deck_angle.x);
                self.model.arm_held = Some(a);
            }
            Grab::DeckBody { offset } => {
                let goal = rel.dy.atan2(rel.dx) + offset;
                // Keep the angle continuous so it never spins the long way round.
                self.model.deck_angle_goal = goal + 2.0 * PI * ((self.model.deck_angle_goal - goal) / (2.0 * PI)).round();
            }
            Grab::Pulley => {}
            Grab::Volume { last_y } => {
                if self.moved {
                    self.turn_volume((p.y - last_y) / 100.0);
                    self.grab = Grab::Volume { last_y: p.y };
                }
            }
            Grab::DeckButton { slot, .. } => {
                self.model.pressed_deck_button = self.deck_button(rel).map(|(s, _)| s).filter(|&s| s == slot);
            }
            Grab::Tab { side, start, start_center, .. } if self.moved => {
                self.model.pressed_button = None;
                self.surface.set_cursor(PointerCursor::Grabbing);
                let raw = pt(start_center.x, start_center.y + p.y - start.y);
                if self.model.vinyl {
                    let x = start_center.x + side.sign() * self.policy.pickup_depth(Dock::Compact) + p.x - start.x;
                    if let Some(display) = self.platform.display_at(raw) {
                        self.drag_edge(pt(x, raw.y), display.visible_frame);
                    }
                } else {
                    self.cy.x = raw.y;
                    self.cy.v = self.velocity.dy;
                    self.place();
                }
            }
            Grab::Tab { .. } | Grab::None => {}
        }
    }

    fn pointer_up(&mut self, e: PointerEvent) {
        let p = e.location;
        // A pause before release ends a throw. Otherwise the last moving
        // sample can fling a player that has been stationary for seconds.
        if matches!(self.grab, Grab::Window { .. }) && !self.model.vinyl && e.timestamp - self.last_drag_time > 0.08 {
            self.velocity = Vector::ZERO;
            self.cx.v = 0.0;
            self.cy.v = 0.0;
        }
        // The compositor can coalesce the final motion into the release.
        if matches!(self.grab, Grab::Window { .. } | Grab::Tab { .. }) && p != self.last_drag_point {
            self.pointer_dragged(e);
        }
        self.dragging = false;
        self.press_point = None;
        let grab = std::mem::replace(&mut self.grab, Grab::None);
        let moved = self.moved;

        match grab {
            Grab::Platter { .. } => {
                self.model.deck.release();
                self.model.hand_on = false;
                if !moved {
                    self.model.deck.toggle_play();
                }
            }
            Grab::Window { .. } => {
                if !moved {
                    self.model.deck.toggle_play();
                } else if !self.model.vinyl || self.model.dock == Dock::Menubar || self.model.menubar_goal > 0.0 {
                    self.settle(self.velocity);
                }
            }
            Grab::Arm { .. } => {
                let a = self.model.arm_held.unwrap_or(self.model.arm_travel.x);
                self.model.arm_held = None;
                if moved && a >= turntable::REST - 5.0 {
                    self.model.arm_parked = true;
                    if self.model.deck.is_playing() {
                        self.model.deck.toggle_play();
                    }
                } else if moved && a <= turntable::DROP_LIMIT {
                    let from_rest = self.model.arm_parked;
                    self.model.arm_parked = false;
                    let duration = self.model.deck.duration();
                    if duration > 0.0 {
                        self.model.deck.seek_to(turntable::progress(a.min(turntable::GROOVE_OUTER)) * duration);
                    }
                    if from_rest && !self.model.deck.is_playing() {
                        self.model.deck.toggle_play();
                    }
                }
            }
            Grab::DeckBody { .. } => {
                // Settles square on the nearest side.
                let q = PI / 2.0;
                self.model.deck_angle_goal = (self.model.deck_angle_goal / q).round() * q;
            }
            Grab::Pulley | Grab::Volume { .. } => {}
            Grab::DeckButton { slot, key } => {
                self.model.pressed_deck_button = None;
                // Released over the same slot, and the key is still on the cabinet (the heart can vanish mid-press).
                // The player may have changed since the last frame: Spotify must still be the one `show_app` reaches.
                let row = self.model.deck_keys();
                let live = key != DeckKey::Spotify || self.model.deck.media.is_spotify();
                if self.deck_button(self.local(p - self.center())).is_some_and(|(s, _)| s == slot) && row.contains(key) && live {
                    match key {
                        DeckKey::Spotify => self.model.deck.media.show_app(),
                        DeckKey::Heart => self.model.deck.media.toggle_like(),
                        DeckKey::Previous => self.model.deck.previous(),
                        DeckKey::Next => self.model.deck.next(),
                    }
                }
            }
            Grab::Tab { side, start, item, .. } => {
                self.model.pressed_button = None;
                if let Some(item) = item {
                    if !moved && self.tab_item(p) == Some(item) {
                        match item {
                            tab_layout::Item::Back => self.model.deck.previous(),
                            tab_layout::Item::Play | tab_layout::Item::Disc => self.model.deck.toggle_play(),
                            tab_layout::Item::Forward => self.model.deck.next(),
                        }
                        self.surface.set_cursor(PointerCursor::Arrow);
                        return;
                    }
                }
                if moved && !self.model.vinyl {
                    // The CD has no cabinet and still pulls straight out to floating.
                    let inward = side.sign() * (start.x - p.x);
                    if inward >= 40.0 {
                        self.unstash();
                    } else if let Some(d) = self.tab_display(self.center()) {
                        self.stash(side, self.cy.x, d.visible_frame);
                    }
                }
            }
            Grab::None => {}
        }
        self.surface.set_cursor(PointerCursor::Arrow);
    }

    fn scrolled(&mut self, e: ScrollEvent) {
        if e.shift_held {
            if self.model.dock == Dock::Menubar || self.dragging {
                return;
            }
            // Shift can redirect wheel ticks to the horizontal axis. Accumulate fine
            // trackpad deltas so a swipe and a wheel both resize in 5% steps.
            if self.now - self.last_zoom > 0.25 {
                self.zoom_scroll = 0.0;
            }
            self.last_zoom = self.now;
            let delta = if e.dx.abs() > e.dy.abs() { e.dx } else { e.dy };
            self.zoom_scroll += if e.precise { delta / 24.0 } else { delta };
            let steps = self.zoom_scroll.trunc().clamp(-30.0, 30.0) as i32;
            self.zoom_scroll = self.zoom_scroll.fract();
            self.model.flags.set_scale_percent(self.model.flags.scale_percent() + crate::FeatureFlags::SCALE_STEP * steps);
            return;
        }
        if self.model.dock == Dock::Compact {
            return;
        }
        let mouse = self.platform.mouse_location();
        if self.model.vinyl
            && self.model.dock.has_cabinet()
            && self.model.deck_presence.x > 0.5
            && turntable::hits_dial(self.local(mouse - self.center()), self.model.deck_angle.x)
        {
            // Scrolling over the knob turns it.
            let k = if e.precise { 1.0 } else { 8.0 };
            self.turn_volume((e.dy * k - e.dx * k) * 0.006);
            return;
        }
        if !self.model.flags.is_on(FeatureFlag::SCROLL_TO_WIND) {
            return;
        }
        if matches!(self.grab, Grab::Arm { .. }) {
            return; // momentum scrolling mustn't wind the record under a held arm
        }
        // Two-finger swipe nudges the record like a finger on the edge.
        let k = if e.precise { 1.0 } else { 8.0 };
        let (dx, dy) = (e.dx * k, e.dy * k);
        let amount = (if dx.abs() > dy.abs() { -dx } else { dy }) * 0.012;
        if !self.model.hand_on {
            self.model.deck.grab();
            self.model.hand_on = true;
        }
        self.model.deck.turn(amount);
        self.scroll_release_at = self.now + 0.14;
    }

    fn key(&mut self, k: KeyPress) -> bool {
        match k {
            KeyPress::Space => self.model.deck.toggle_play(),
            KeyPress::Escape if self.model.dock == Dock::Menubar => self.close_to_menubar(),
            KeyPress::Escape => return false,
            KeyPress::Left => self.model.deck.seek_by(-5.0),
            KeyPress::Right => self.model.deck.seek_by(5.0),
            KeyPress::Character(c) => match c.as_str() {
                "d" => self.model.toggle_day_cycle(),
                "h" => self.toggle_stash(),
                "m" => self.toggle_menubar(),
                "v" => self.toggle_vinyl(),
                "p" if self.model.vinyl => self.toggle_picture_disc(),
                "q" => self.platform.quit(),
                "," if self.platform.has_settings() => {
                    // Opening a window may spin the event loop; do it outside this borrow.
                    let platform = self.platform.clone();
                    self.platform.run_after(0.0, Box::new(move || platform.open_settings()));
                }
                _ => return false,
            },
        }
        true
    }

    fn context_menu(&mut self) -> Vec<MenuEntry> {
        let mut m = Vec::new();
        let media = self.model.deck.media.clone();
        if media.has_player() || media.has_track() {
            let md = media.clone();
            m.push(MenuEntry::action(if media.is_playing() { "Pause" } else { "Play" }, move || md.toggle()).shortcut(" "));
            if media.has_track() {
                let md = media.clone();
                m.push(MenuEntry::action("Previous track", move || md.previous()));
                let md = media.clone();
                m.push(MenuEntry::action("Next track", move || md.next()));
            }
            if let Some(app) = media.app_name() {
                m.push(MenuEntry::action(format!("Switch to {app}"), move || media.show_app()));
            }
            m.push(MenuEntry::separator());
        }

        let placement_start = m.len();
        if self.model.dock != Dock::Menubar && self.policy.can_tuck() {
            let title = match (self.model.vinyl, self.model.dock == Dock::Compact) {
                (true, true) => "Mount player",
                (true, false) => "Compact player",
                (false, true) => "Restore overlay",
                (false, false) => "Tuck into edge",
            };
            m.push(self.entry(title, |c| c.toggle_stash()).shortcut("h"));
        }
        if self.model.dock.is_mounted() {
            m.push(self.entry("Detach from edge", Self::detach));
        }
        if self.policy.can_live_in_menubar() {
            let home = self.platform.status_area_name();
            let title = if self.model.dock == Dock::Menubar { format!("Move out of {home}") } else { format!("Keep in {home}") };
            m.push(self.entry(title, |c| c.toggle_menubar()).shortcut("m"));
        }
        if m.len() > placement_start {
            m.push(MenuEntry::separator());
        }
        if self.platform.has_settings() {
            let platform = self.platform.clone();
            m.push(MenuEntry::action("Settings…", move || platform.open_settings()).shortcut(","));
        } else {
            let flags = self.model.flags.clone();
            let start = m.len();
            for f in flags.settings().filter(|&f| flags.visible(f)) {
                let fl = flags.clone();
                let mut item = MenuEntry::action(f.title_on(flags.platform), move || fl.toggle(f)).checked(flags.is_on(f));
                if f == FeatureFlag::VINYL {
                    item = item.shortcut("v");
                } else if f == FeatureFlag::PICTURE_DISC {
                    item = item.shortcut("p");
                }
                m.push(item);
            }
            if flags.any_changed() {
                m.push(MenuEntry::action("Reset all", move || flags.reset_all()));
            }
            if m.len() > start {
                m.push(MenuEntry::separator());
            }
        }
        let platform = self.platform.clone();
        m.push(MenuEntry::action("Quit", move || platform.quit()).shortcut("q"));
        m
    }
}
