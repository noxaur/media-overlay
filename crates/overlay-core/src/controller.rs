use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::{Rc, Weak};

use crate::docking::{DockingPolicy, Landing};
use crate::flags::{FeatureFlag, FlagWatch};
use crate::geom::{pt, vec2, Point, Rect, Vector};
use crate::math::{smoothstep, Spring};
use crate::model::{metrics, tab_layout, Dock, Model, Side};
use crate::platform::{Display, InputRef, MenuEntry, OverlaySurface, Platform};
use crate::turntable::{self, DeckKey};

mod drag;
mod input;
mod menubar;
mod volume;

use drag::{Drag, Grab};
use menubar::{MenuBar, MENUBAR_KEY};
use volume::VolumeKnob;

pub type ControllerRef = Rc<RefCell<OverlayController>>;

/// Reuse a sampled input grid while only the drawing or the tonearm moves.
/// The host resets this when replacing the region or changing the grid.
#[derive(Default)]
pub struct RegionCache {
    geometry: Option<RegionGeometry>,
    travel: f64,
    arm: Vec<(Point, bool)>,
}

#[derive(PartialEq)]
struct RegionGeometry {
    origin: Point,
    center: Point,
    scale: f64,
    dock: Dock,
    deck_angle: Option<f64>,
}

impl RegionCache {
    /// Returns None when the previous grid still matches every sample.
    pub fn sample<T>(&mut self, c: &OverlayController, origin: Point, sample: impl FnOnce(&mut dyn FnMut(Point) -> bool) -> T) -> Option<T> {
        let m = &c.model;
        // Tab and menu hit tests also depend on the bezel and menu state.
        let geometry = matches!(m.dock, Dock::Free | Dock::Mounted | Dock::Hidden).then(|| RegionGeometry {
            origin, center: c.center(), scale: c.scale(), dock: m.dock,
            deck_angle: c.deck_shown().then_some(m.deck_angle.x),
        });
        let probe = c.region_probe();
        if geometry.is_some() && self.geometry == geometry
            && (self.travel == m.arm_travel.x || self.arm.iter().all(|&(p, was)| probe(p).0 == was))
        {
            self.travel = m.arm_travel.x;
            return None;
        }
        self.arm.clear();
        let result = sample(&mut |p| {
            let (hit, movable) = probe(p);
            if movable {
                self.arm.push((p, hit));
            }
            hit
        });
        self.geometry = geometry;
        self.travel = m.arm_travel.x;
        Some(result)
    }
}

/// Runs the frame loop and turns pointer input into window motion or platter motion.
/// Talks to the system only through `Platform`, `OverlaySurface` and `StatusAreaItem`.
pub struct OverlayController {
    pub model: Model,
    pub platform: Rc<dyn Platform>,
    pub surface: Rc<dyn OverlaySurface>,
    pub policy: DockingPolicy,
    me: Weak<RefCell<OverlayController>>,

    last_time: Option<f64>,
    now: f64,

    // The projected drag chooses the target independently of these springs.
    cx: Spring,
    cy: Spring,
    target: Point,
    // Screen coordinate of the bezel through the entire tuck or restore.
    tab_edge: Option<f64>,

    drag: Drag,
    scroll_release_at: f64,
    zoom_scroll: f64,
    last_zoom: f64,

    menubar: Option<MenuBar>,
    volume: VolumeKnob,
    _flag_watch: Option<FlagWatch>,
    /// Set by the flag observer; handled on the next frame (the change may come from inside the controller).
    flags_dirty: Rc<Cell<bool>>,
}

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
                last_time: None,
                now: 0.0,
                cx: Spring::new(0.0),
                cy: Spring::new(0.0),
                target: Point::ZERO,
                tab_edge: None,
                drag: Drag::default(),
                scroll_release_at: 0.0,
                zoom_scroll: 0.0,
                last_zoom: 0.0,
                menubar: None,
                volume: VolumeKnob::new(),
                _flag_watch: None,
                flags_dirty: Rc::new(Cell::new(false)),
            })
        });

        let weak = Rc::downgrade(&rc);
        let input: InputRef = weak.clone();
        surface.set_input(input);
        {
            let mut c = rc.borrow_mut();
            c.model.apply_style_flags();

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
        platform.start_frame_clock(Box::new(move |time| with(&weak, |controller| controller.frame(time))));
        rc
    }

    fn scale(&self) -> f64 {
        self.policy.disc_radius / metrics::DISC_RADIUS
    }

    fn local(&self, delta: Vector) -> Vector {
        delta * (1.0 / self.scale())
    }

    fn sync_scale(&mut self) {
        // The menu bar card has its own fixed layout and disc slot.
        let scale = if self.model.dock == Dock::Menubar { 1.0 } else { self.model.flags.scale_percent() as f64 / 100.0 };
        let radius = metrics::DISC_RADIUS * scale;
        if self.policy.disc_radius == radius {
            return;
        }
        let dock = self.model.dock;
        // The animated centre can overshoot onto the next display during the tuck.
        let display = if dock == Dock::Compact { self.tab_display(self.target) } else { self.platform.display_at(self.target) };
        let reach = if self.model.dock == Dock::Hidden { turntable::PLATTER_RADIUS } else { turntable::BODY_OUTER };
        let delta = (scale - self.scale()) * reach;
        self.policy.disc_radius = radius;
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
                if let Grab::Window { offset, .. } = &mut self.drag.grab {
                    offset.dx += shift.dx;
                    offset.dy += shift.dy;
                } else if matches!(self.drag.grab, Grab::Platter { .. }) {
                    // A change of pivot is not a turn of the record.
                    let rel = self.local(self.drag.last_point - self.center());
                    self.drag.grab = Grab::platter(rel);
                }
            } else if dock == Dock::Free && !self.drag.active() {
                self.target = self.policy.clamp_on_screen(self.target, vf, 24.0);
            }
        }
        self.place();
    }

    /// Reconcile both the hit test and the visible position with a changed desktop layout.
    pub fn displays_changed(&mut self, retained: Option<(Rect, Vector)>) {
        if self.drag.active() || self.model.dock == Dock::Menubar {
            return;
        }
        let dock = self.model.dock;
        let vf = if let Some((visible, shift)) = retained {
            // Preserve the offset from the output's top left when the desktop origin moves.
            self.target = self.target + shift;
            visible
        } else {
            let Some(display) = self.platform.display_at(self.target) else { return };
            display.visible_frame
        };
        let angle = self.model.deck_angle_goal;
        if dock == Dock::Free {
            self.target = self.policy.clamp_on_screen(self.target, vf, 24.0);
        } else if dock == Dock::Mounted && angle.sin().abs() > 0.5 {
            let reach = turntable::BODY_OUTER * self.scale();
            self.target = self.policy.clamp_on_screen(self.target, vf, 24.0);
            self.target.y = if angle.sin() > 0.0 { vf.max_y() - reach } else { vf.min_y() + reach };
        } else {
            let side = if dock == Dock::Compact { self.model.tab_side } else if angle.cos() > 0.0 { Side::Right } else { Side::Left };
            self.land(self.policy.at_side(dock, side, self.target.y, vf, self.model.vinyl), vf);
        }
        self.cx = Spring::new(self.target.x);
        self.cy = Spring::new(self.target.y);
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

    /// Prepare one window input grid. Only the narrow area outside the disc
    /// and within reach of the hardware needs the detailed pointer tests.
    pub fn region_hit_test(&self) -> impl Fn(Point) -> bool + '_ {
        let probe = self.region_probe();
        move |p| probe(p).0
    }

    // The second result marks samples that may change with arm travel alone.
    fn region_probe(&self) -> impl Fn(Point) -> (bool, bool) + '_ {
        let center = self.center();
        let inverse_scale = 1.0 / self.scale();
        let dock = self.model.dock;
        let deck = self.deck_shown();
        let tab = (dock == Dock::Compact).then(|| self.tab_rect());
        let hardware_hit = turntable::hardware_hit_test(self.model.deck_angle.x, self.model.arm_travel.x, dock.has_cabinet());
        let radius = if dock == Dock::Hidden { turntable::PLATTER_RADIUS } else { metrics::DISC_RADIUS * 1.18 };
        let disc_sq = radius * radius;
        move |p| {
            if let Some(rect) = tab {
                return (rect.contains(p), false);
            }
            let rel = (p - center) * inverse_scale;
            if dock != Dock::Menubar {
                let d = rel.dx * rel.dx + rel.dy * rel.dy;
                // Defer the boundary to the same hypot comparison as pointer events.
                if d < disc_sq - 0.01 {
                    return (true, false);
                }
                if d > disc_sq + 0.01 {
                    return if deck { hardware_hit(rel) } else { (false, false) };
                }
            }
            (self.hit_local(p, rel), deck)
        }
    }

    fn hit_local(&self, p: Point, rel: Vector) -> bool {
        let dist = rel.length();
        let r = metrics::DISC_RADIUS;
        match self.model.dock {
            Dock::Hidden => dist < turntable::PLATTER_RADIUS || self.over_deck(rel),
            Dock::Free | Dock::Mounted => dist < r * 1.18 || self.over_deck(rel),
            Dock::Menubar => self.menubar_open() && self.model.menubar.x < 0.3 && dist < r * 1.18 && !self.over_menu_bar(p),
            Dock::Compact => self.tab_rect().contains(p),
        }
    }

    pub fn frame(&mut self, time: f64) {
        self.now = time;
        // Preserve short frames on high-refresh displays while bounding gaps after sleep.
        let dt = self.last_time.replace(time).map_or(1.0 / 60.0, |last| (time - last).clamp(0.0, 0.05));

        if self.flags_dirty.replace(false) {
            self.flags_changed();
        }

        if self.now > self.scroll_release_at {
            self.release_scroll_wind();
        }

        let visible = self.surface.is_visible();
        if !visible && self.model.dock == Dock::Menubar && !self.menubar_open() {
            self.model.tick_icon(dt);
            return;
        }
        self.advance_window(dt, visible);

        let holding_knob = matches!(self.drag.grab, Grab::Volume { .. });
        self.volume.poll(self.platform.as_ref(), &mut self.model, self.now, holding_knob);

        let mouse = self.platform.mouse_location();
        let rel = self.local(mouse - self.center());

        if visible && !self.drag.active() {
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
        let press = self.drag.press_point();
        self.model.tick(dt, lean, cursor, press);
    }

    fn advance_window(&mut self, dt: f64, visible: bool) {
        if self.model.dock == Dock::Menubar && !self.menubar_open() {
            if let Some(a) = self.menubar.as_ref().and_then(MenuBar::anchor) {
                // Home is the icon; follow it if the menu bar rearranges.
                self.target = a;
            }
        }

        if self.model.vinyl && matches!(self.model.dock, Dock::Mounted | Dock::Hidden | Dock::Compact) {
            // Edge moves are critically damped: a cabinet never swings past the bezel.
            self.cx.step1(self.target.x, dt, 29.0);
            self.cy.step1(self.target.y, dt, 29.0);
            self.place();
        } else if !self.drag.active() && visible {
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
            self.model.menubar_icon_opacity = if self.menubar_open() { 1.0 } else { smoothstep(0.75, 0.97, self.model.menubar.x) };
            // Fully shrunk onto the icon: the floating record is gone, only the menu bar is left.
            if !self.menubar_open()
                && !self.drag.active()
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
            // The CD tab fades out before the restoring spindle crosses back over the bezel.
            let cd_outside = !self.model.vinyl && (self.cx.x - edge) * sign >= 0.0;
            if self.model.dock != Dock::Compact && !cd_outside && self.model.dock_opacities().1 == 0.0 {
                self.tab_edge = None;
                self.model.tab_offset = 0.0;
            }
        }
        // Keep the CD on the tab's display throughout both tuck and restore.
        let display_point = if !self.model.vinyl {
            self.tab_point(self.center()).unwrap_or(self.center())
        } else {
            self.center()
        };
        self.surface.set_origin(origin, display_point);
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

    fn over_status_icon(&self, p: Point) -> bool {
        let anchor = self.menubar.as_ref().and_then(MenuBar::anchor);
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

    fn settle(&mut self, v: Vector) {
        let c = self.center();
        let Some(vf) = self.platform.display_at(c).map(|d| d.visible_frame) else { return };
        let projected = if self.model.vinyl { c } else { self.policy.projected(c, v) };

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
            if self.menubar_open() && c.distance(self.target) < 90.0 && v.length() < 600.0 {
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
            self.target = self.policy.clamp_on_screen(self.target, display.visible_frame, turntable::BODY_OUTER * self.scale() - self.policy.disc_radius + 60.0);
        }
    }

    // The CD may sit over the next monitor. Sample just inside the tab's bezel.
    fn tab_point(&self, center: Point) -> Option<Point> {
        Some(pt(self.tab_edge? - self.model.tab_side.sign(), center.y))
    }

    fn tab_display(&self, center: Point) -> Option<Display> {
        self.platform.display_at(self.tab_point(center)?)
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
            self.target = pt(side.edge(vf) - side.sign() * (self.policy.disc_radius + 60.0), self.cy.x);
        }
    }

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
        self.refresh_panel();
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

    pub fn toggle_vinyl(&mut self) {
        self.model.flags.toggle(FeatureFlag::VINYL);
        self.flags_changed();
    }

    pub fn toggle_picture_disc(&mut self) {
        self.model.flags.toggle(FeatureFlag::PICTURE_DISC);
        self.model.apply_style_flags();
    }

    fn entry(&self, title: impl Into<String>, f: impl Fn(&mut OverlayController) + 'static) -> MenuEntry {
        let weak = self.me.clone();
        MenuEntry::action(title, move || with(&weak, &f))
    }
}
