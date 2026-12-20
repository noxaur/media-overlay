//! `Platform` for Linux: MPRIS for media, the PipeWire/PulseAudio monitor for sound, and (once connected to Wayland)
//! a wlr-layer-shell overlay and a StatusNotifierItem tray icon. Hyprland's IPC fills in what Wayland keeps
//! from clients: where the monitors and bars are, and where the pointer is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gio::prelude::*;
use crate::layer_shell::Window;
use overlay_core::geom::{pt, Point};
use overlay_core::platform::{Display, PlatformCapabilities, PreferenceStore, StatusAreaItem, StatusPanel, Token};
use overlay_core::OutputVolume;
use overlay_core::{AudioSource, MediaController, Platform};

use crate::cadence::{Cadence, Motion, Pace};
use crate::desktop::LinuxDesktop;
use crate::hyprland::{HyprlandIpc, ScreenSpace};
use crate::mainloop;
use crate::audio::MonitorAudio;
use crate::mpris::MprisMedia;
use crate::panels::{CardPanel, ClickAwayToken, SettingsWindow, SharedCard};
use crate::view_host::{ContentRef, ViewContent};
use crate::preferences::FilePreferences;
use crate::tray::{TrayHandle, TrayItem};

/// What the tray icon shows: the record, drawn by the app from its model.
/// Its size is the icon's own, in points; it is scaled to fit the tray's pixmap.
pub trait TrayContent: ViewContent {
    /// Tooltip title and body.
    fn tooltip(&self) -> (String, String);
}

/// Runs right after each controller frame; the app redraws the window there.
pub type AfterFrame = Rc<dyn Fn()>;

type FrameTick = Box<dyn FnMut(f64)>;

pub struct LinuxPlatform {
    pub desktop: LinuxDesktop,
    prefs: Rc<FilePreferences>,
    hyprland: Option<HyprlandIpc>,
    started: Instant,
    me: Weak<LinuxPlatform>,

    space: RefCell<Option<(Instant, ScreenSpace)>>,
    cursor: Cell<Option<(Instant, Point)>>,
    cursor_still: Cell<bool>,
    previous_pointer: Cell<Option<Point>>,
    hover_aligned: Cell<bool>,
    pending_hover: Cell<Option<Point>>,
    last_seen: Cell<Option<Point>>,
    dark: Cell<Option<(Instant, bool)>>,
    settings: RefCell<Option<gio::Settings>>,

    after_frame: RefCell<Option<AfterFrame>>,
    tray: RefCell<Weak<TrayItem>>,
    tray_content: RefCell<Option<Rc<dyn TrayContent>>>,
    /// Radius around the window centre that stays clickable when nothing better is known.
    disc_hit_radius: Cell<f64>,
    timer: RefCell<Option<glib::SourceId>>,
    tick: RefCell<Option<FrameTick>>,
    cadence: RefCell<Cadence>,
    window: RefCell<Weak<Window>>,
    ticking: Cell<bool>,
    vsync: Cell<Option<Instant>>,

    /// What the dropdown card and the settings page show, and the windows made from them.
    card_content: RefCell<Option<ContentRef>>,
    card: RefCell<Weak<CardPanel>>,
    settings_content: RefCell<Option<ContentRef>>,
    settings_window: RefCell<Option<Rc<SettingsWindow>>>,
}

impl LinuxPlatform {
    /// The layer-shell namespace, for Hyprland layer rules (`layerrule = ..., match:namespace media-overlay`).
    pub const LAYER_NAMESPACE: &'static str = "media-overlay";

    pub fn new() -> Rc<LinuxPlatform> {
        let desktop = LinuxDesktop::detect_current(crate::tray::host_present());
        LinuxPlatform::with(desktop, Rc::new(FilePreferences::new()), HyprlandIpc::current())
    }

    pub fn with(desktop: LinuxDesktop, prefs: Rc<FilePreferences>, hyprland: Option<HyprlandIpc>) -> Rc<LinuxPlatform> {
        Rc::new_cyclic(|me| LinuxPlatform {
            desktop,
            prefs,
            hyprland,
            started: Instant::now(),
            me: me.clone(),
            space: RefCell::new(None),
            cursor: Cell::new(None),
            cursor_still: Cell::new(false),
            previous_pointer: Cell::new(None),
            hover_aligned: Cell::new(false),
            pending_hover: Cell::new(None),
            last_seen: Cell::new(None),
            dark: Cell::new(None),
            settings: RefCell::new(None),
            after_frame: RefCell::new(None),
            tray: RefCell::new(Weak::new()),
            tray_content: RefCell::new(None),
            disc_hit_radius: Cell::new(100.0),
            timer: RefCell::new(None),
            tick: RefCell::new(None),
            vsync: Cell::new(None),
            cadence: RefCell::default(),
            window: RefCell::default(),
            ticking: Cell::new(false),
            card_content: RefCell::new(None),
            card: RefCell::new(Weak::new()),
            settings_content: RefCell::new(None),
            settings_window: RefCell::new(None),
        })
    }

    pub fn hyprland(&self) -> Option<&HyprlandIpc> {
        self.hyprland.as_ref()
    }

    pub fn set_after_frame(&self, f: AfterFrame) {
        *self.after_frame.borrow_mut() = Some(f);
    }

    /// The page the tray icon's dropdown card draws (what a click on the icon opens).
    pub fn set_status_panel(&self, content: ContentRef) {
        *self.card_content.borrow_mut() = Some(content);
    }

    pub fn set_settings(&self, content: ContentRef) {
        *self.settings_content.borrow_mut() = Some(content);
    }

    pub fn redraw_settings(&self) {
        self.invalidate_tray();
        self.interact();
        if let Some(s) = self.settings_window.borrow().as_ref() {
            s.redraw();
        }
    }

    pub fn redraw_status_panel(&self) {
        let card = self.card.borrow().upgrade();
        if let Some(c) = card {
            c.redraw();
        }
    }

    /// Height of the bar along the top of the monitor holding `p` (global layout, y down).
    pub(crate) fn main_bar_inset(&self, p: Point) -> f64 {
        self.screen_space().monitor_containing(p).map(|m| m.insets().1).unwrap_or(0.0)
    }

    pub fn set_tray_content(&self, content: Rc<dyn TrayContent>) {
        *self.tray_content.borrow_mut() = Some(content);
    }

    pub(crate) fn tray_content(&self) -> Option<Rc<dyn TrayContent>> {
        self.tray_content.borrow().clone()
    }

    pub fn set_disc_hit_radius(&self, r: f64) {
        self.disc_hit_radius.set(r);
    }

    pub fn disc_hit_radius(&self) -> f64 {
        self.disc_hit_radius.get()
    }

    /// What this build can do here right now.
    pub fn implemented(&self) -> PlatformCapabilities {
        let mut c = PlatformCapabilities::NONE;
        c.media_control = crate::mpris::session_bus_present();
        c.system_audio = crate::audio::available();
        if crate::runtime::started() {
            c.free_placement = true;
            c.click_through = true;
            // Hyprland leaves a layer surface wherever its margins put it, past the monitor edge included.
            c.offscreen_placement = self.hyprland.is_some();
            c.status_area = self.desktop.tray_host;
        }
        c
    }

    /// The monitor layout, refreshed at most twice a second (monitors come and go, bars resize).
    pub fn screen_space(&self) -> ScreenSpace {
        let now = Instant::now();
        if let Some((stamp, s)) = self.space.borrow().as_ref() {
            if now.duration_since(*stamp) < Duration::from_millis(500) {
                return s.clone();
            }
        }
        let monitors = match &self.hyprland {
            Some(h) => h.monitors(),
            None if crate::runtime::started() => crate::runtime::client().outputs.borrow().iter().map(|(_, m, _)| m.clone()).collect(),
            None => Vec::new(),
        };
        let fresh = ScreenSpace::new(monitors);
        let mut slot = self.space.borrow_mut();
        // A failed read keeps the last good layout.
        let keep = fresh.monitors.is_empty() && slot.is_some();
        let s = if keep { slot.as_ref().map(|(_, s)| s.clone()).unwrap_or(fresh) } else { fresh };
        *slot = Some((now, s.clone()));
        s
    }

    /// Reads the monitor layout afresh next time it is asked for (a monitor came or went).
    pub(crate) fn forget_screens(&self) {
        self.space.borrow_mut().take();
    }

    /// Hyprland tells us where the pointer is anywhere on screen; other compositors only while it is over us.
    pub fn tracks_pointer_globally(&self) -> bool {
        self.hyprland.is_some()
    }

    /// Where a pointer event on the overlay happened, in core coordinates.
    pub(crate) fn pointer_for_event(&self, local: Point, surface_top_left_core: Point) -> Point {
        // The compositor's own position is exact even while the window is moving under the pointer.
        if let Some(p) = self.hyprland.as_ref().and_then(|h| h.cursor_position()) {
            let core = self.screen_space().to_core(p);
            self.cursor.set(Some((Instant::now(), core)));
            return core;
        }
        let p = pt(surface_top_left_core.x + local.x, surface_top_left_core.y - local.y);
        self.last_seen.set(Some(p));
        p
    }

    // Layer-shell margins are asynchronous. After a move, trust local motion
    // again only once it agrees with the compositor's global coordinates.
    pub(crate) fn origin_changed(&self) {
        self.hover_aligned.set(false);
        self.pending_hover.set(None);
    }

    fn confirm_hover(&self, global: Point) {
        if let Some(event) = self.pending_hover.take() {
            // Hyprland reports whole pixels, Wayland can deliver fractions.
            self.hover_aligned.set((event.x - global.x).abs() < 1.0 && (event.y - global.y).abs() < 1.0);
        }
    }

    pub(crate) fn pointer_left(&self) {
        self.pending_hover.set(None);
        self.last_seen.set(None);
        self.cursor.set(None);
        self.cursor_still.set(false);
        self.interact();
    }

    pub(crate) fn pointer_seen(&self, local: Point, surface_top_left_core: Point, dragging: bool) {
        let p = pt(surface_top_left_core.x + local.x, surface_top_left_core.y - local.y);
        if self.hyprland.is_none() {
            self.last_seen.set(Some(p));
        } else if !dragging {
            if self.hover_aligned.get() {
                self.cursor.set(Some((Instant::now(), p)));
            } else {
                self.pending_hover.set(Some(p));
                self.cursor.set(None);
            }
            self.cursor_still.set(false);
        }
    }

    /// GNOME's colour-scheme key, which Omarchy's themes set; falls back to the GTK theme's name.
    pub fn prefers_dark(&self) -> bool {
        let now = Instant::now();
        if let Some((stamp, dark)) = self.dark.get() {
            if now.duration_since(stamp) < Duration::from_secs(2) {
                return dark;
            }
        }
        let dark = self.read_dark();
        if self.dark.replace(Some((now, dark))).is_some_and(|(_, previous)| previous != dark) {
            self.wake();
        }
        dark
    }

    fn read_dark(&self) -> bool {
        const SCHEMA: &str = "org.gnome.desktop.interface";
        let mut slot = self.settings.borrow_mut();
        if slot.is_none() {
            let has_schema = gio::SettingsSchemaSource::default().and_then(|s| s.lookup(SCHEMA, true)).is_some();
            if !has_schema {
                return true;
            }
            *slot = Some(gio::Settings::new(SCHEMA));
        }
        let Some(s) = slot.as_ref() else { return true };
        match s.string("color-scheme").as_str() {
            "prefer-dark" => true,
            "prefer-light" => false,
            _ => s.string("gtk-theme").to_lowercase().contains("dark"),
        }
    }

    /// Layer rules so the overlay moves without Hyprland's open/close animation lagging behind it,
    /// isn't dimmed like a bar, and so the dropdown card is frosted like the macOS one. Runtime only: nothing
    /// is written to the user's config.
    pub fn apply_hyprland_rules(&self) -> Vec<String> {
        let Some(h) = &self.hyprland else { return Vec::new() };
        let all = format!("{}|{}|media-overlay-settings", Self::LAYER_NAMESPACE, crate::panels::CARD_NAMESPACE);
        let card = crate::panels::CARD_NAMESPACE;
        let mut replies = Vec::new();
        // Lua-configured Hyprland (0.55+, Omarchy 4) takes rules through `eval`; older ones through `keyword`,
        // with the 0.53 match: syntax first, then the classic one. Each attempt is a list of commands that
        // together make the rule; the first set that answers ok for all of them is used.
        type Attempt<'a> = Vec<Box<dyn Fn() -> String + 'a>>;
        let rules: [(&str, [Attempt; 3]); 2] = [
            (
                "no animation",
                [
                    vec![Box::new(|| h.eval(&format!("hl.layer_rule({{ match = {{ namespace = \"^({all})$\" }}, no_anim = true, animation = \"none\" }})")))],
                    vec![Box::new(|| h.keyword("layerrule", &format!("match:namespace ^({all})$, no_anim on")))],
                    vec![Box::new(|| h.keyword("layerrule", &format!("noanim, ^({all})$")))],
                ],
            ),
            (
                "frosted card",
                [
                    vec![Box::new(|| h.eval(&format!("hl.layer_rule({{ match = {{ namespace = \"^({card})$\" }}, blur = true, ignore_alpha = 0.2 }})")))],
                    vec![
                        Box::new(|| h.keyword("layerrule", &format!("match:namespace ^({card})$, blur on"))),
                        Box::new(|| h.keyword("layerrule", &format!("match:namespace ^({card})$, ignore_alpha 0.2"))),
                    ],
                    vec![
                        Box::new(|| h.keyword("layerrule", &format!("blur, ^({card})$"))),
                        Box::new(|| h.keyword("layerrule", &format!("ignorealpha 0.2, ^({card})$"))),
                    ],
                ],
            ),
        ];
        for (name, attempts) in rules {
            for (i, attempt) in attempts.iter().enumerate() {
                let answers: Vec<String> = attempt.iter().map(|run| run().trim().to_string()).collect();
                let ok = answers.iter().all(|a| a == "ok");
                replies.push(format!("{name} #{i} -> {}", answers.join(", ")));
                if ok {
                    break;
                }
            }
        }
        replies
    }

    fn fps_override() -> Option<f64> {
        static FPS: OnceLock<Option<f64>> = OnceLock::new();
        *FPS.get_or_init(|| std::env::var("MO_MAX_FPS").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 10.0))
    }

    fn max_fps() -> f64 {
        Self::fps_override().unwrap_or(120.0)
    }

    /// One frame of the core and of everything drawn from it.
    fn run_frame(&self) {
        // No borrows across a controller callback: opening a menu can spin the main loop.
        let Some(mut tick) = self.tick.take() else { return };
        let t0 = Instant::now();
        let steps = self.cadence.borrow_mut().steps(self.started.elapsed());
        for time in steps {
            tick(time);
        }
        self.tick.borrow_mut().get_or_insert(tick);
        let t1 = Instant::now();
        self.after_frame();
        static STATS: OnceLock<bool> = OnceLock::new();
        if *STATS.get_or_init(|| std::env::var_os("MO_FRAME_STATS").is_some()) {
            thread_local!(static ACC: Cell<(f64, f64, u32, Option<Instant>)> = const { Cell::new((0.0, 0.0, 0, None)) });
            ACC.with(|a| {
                let (c, d, n, since) = a.get();
                let since = since.unwrap_or(t0);
                let (c, d, n) = (c + (t1 - t0).as_secs_f64(), d + t1.elapsed().as_secs_f64(), n + 1);
                if since.elapsed().as_secs_f64() >= 2.0 {
                    eprintln!("frame core {:.2} ms, draw {:.2} ms, {:.0}/s", c * 1000.0 / f64::from(n), d * 1000.0 / f64::from(n), f64::from(n) / since.elapsed().as_secs_f64());
                    a.set((0.0, 0.0, 0, Some(Instant::now())));
                } else {
                    a.set((c, d, n, Some(since)));
                }
            });
        }
    }

    pub(crate) fn attach_window(&self, window: &Rc<Window>) {
        self.window.replace(Rc::downgrade(window));
    }

    pub(crate) fn interact(&self) {
        self.cadence.borrow_mut().interact(self.started.elapsed());
        self.start_ticks();
    }

    fn invalidate_tray(&self) {
        if let Some(item) = self.tray.borrow().upgrade() {
            item.invalidate();
        }
    }

    pub(crate) fn wake(&self) {
        self.invalidate_tray();
        self.cadence.borrow_mut().wake(self.started.elapsed());
        self.start_ticks();
    }

    fn start_ticks(&self) {
        let Some(window) = self.window.borrow().upgrade() else { return };
        if !window.is_visible() {
            // A hidden window never gets a compositor callback.
            if self.tick.borrow().is_some() {
                let wait = self.cadence.borrow().remaining(self.started.elapsed(), Self::max_fps());
                self.arm_timer(wait);
            }
            return;
        }
        if self.ticking.replace(true) {
            return;
        }
        if self.tick.borrow().is_some() {
            self.arm_timer(self.cadence.borrow().pace.period(Self::max_fps()));
        }
        let me = self.me.clone();
        window.add_tick_callback(move |micros| {
            let Some(p) = me.upgrade() else { return glib::ControlFlow::Break };
            p.vsync.set(Some(Instant::now()));
            let due = p.cadence.borrow_mut().vsync(micros, p.started.elapsed(), Self::max_fps());
            if due {
                p.run_frame();
            }
            if p.cadence.borrow().pace.uses_display() {
                glib::ControlFlow::Continue
            } else {
                p.ticking.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    /// Observe the model after stepping it. Idle probes can restart the display
    /// clock, but don't build a scene or sample the input region while unchanged.
    pub(crate) fn update(&self, c: &overlay_core::OverlayController, visible: bool, tracking: bool) -> Option<Pace> {
        let m = &c.model;
        let now = self.started.elapsed();
        if let Some(item) = self.tray.borrow().upgrade() {
            item.frame(now.as_secs_f64(), m);
        }
        let motion = if visible {
            overlay_motion(m, tracking && Self::fps_override().is_none())
        } else {
            Motion::Idle
        };
        let mut cadence = self.cadence.borrow_mut();
        let was_active = cadence.pace.uses_display();
        // On Hyprland the CD tilts even outside its input region. Use
        // the position already sampled by the controller, without another IPC.
        let pointer = self.cursor.get().map(|(_, p)| p);
        if self.previous_pointer.replace(pointer) != pointer && visible && !m.vinyl {
            cadence.interact(now);
        }
        cadence.update(now, visible, motion, !visible && c.menu_idle());
        let pace = cadence.pace;
        drop(cadence);
        if !was_active && pace.uses_display() {
            self.start_ticks();
        }
        if was_active && !pace.uses_display() {
            self.vsync.set(None);
            self.arm_timer(pace.period(Self::max_fps()));
        }
        (visible && (was_active || pace.uses_display())).then_some(pace)
    }

    fn after_frame(&self) {
        let hook = self.after_frame.borrow().clone();
        if let Some(f) = hook {
            f();
        }
        self.redraw_status_panel();
    }

    /// One source at a time. With a live display clock this is only a watchdog.
    fn arm_timer(&self, delay: Duration) {
        if let Some(old) = self.timer.take() {
            old.remove();
        }
        let me = self.me.clone();
        let delay = Duration::from_millis((delay.as_secs_f64() * 1000.0).ceil() as u64);
        let id = glib::timeout_add_local_once(delay, move || {
            let Some(p) = me.upgrade() else { return };
            p.timer.take();
            let watchdog = Duration::from_millis(80);
            if p.vsync.get().is_some_and(|t| t.elapsed() < watchdog) {
                p.arm_timer(watchdog);
                return;
            }
            let remaining = p.cadence.borrow().remaining(p.started.elapsed(), Self::max_fps());
            if !remaining.is_zero() {
                p.arm_timer(remaining);
                return;
            }
            p.run_frame();
            if p.timer.borrow().is_none() {
                let wait = p.cadence.borrow().remaining(p.started.elapsed(), Self::max_fps());
                p.arm_timer(wait.max(Duration::from_millis(1)));
            }
        });
        self.timer.replace(Some(id));
    }
}

fn overlay_motion(m: &overlay_core::Model, allow_steady: bool) -> Motion {
    // Keep the faster clock through cueing, previews, record changes and
    // the whole dropdown transition, including its independent controls.
    if m.day_cycle_preview
        || m.hand_on
        || m.dock == overlay_core::Dock::Menubar
        || m.record.progress(m.t) < 1.0
        || m.knob.v.abs() > 0.001
        || m.arm_lift.v.abs() > 0.001
    {
        return Motion::Animating;
    }
    if allow_steady && m.arm_held.is_none() && m.deck.is_playing() {
        return Motion::Steady;
    }
    // Monitor samples below the visualizer noise floor can continue indefinitely.
    // Settled probes still detect new audio and let visible meters finish decaying.
    let audio = &m.analyzer;
    if m.playback_animating()
        || audio.onset > 0.0001
        || audio.bands.iter().any(|&v| v > 0.0001)
        || audio.wave.iter().any(|v| v.abs() > 0.0001)
        || (m.record.now.is_some() && !m.record_still())
        || m.arm_travel.v.abs() > 0.001
    {
        Motion::Animating
    } else {
        Motion::Idle
    }
}

fn display_of(s: &crate::hyprland::Screen) -> Display {
    Display { frame: s.frame, visible_frame: s.visible, menu_bar_bottom: s.bar_bottom }
}

impl Platform for LinuxPlatform {
    fn supports_flag(&self, flag: overlay_core::FeatureFlag) -> bool {
        flag != overlay_core::FeatureFlag::HYPRLAND_RULES || self.hyprland().is_some()
    }

    fn capabilities(&self) -> PlatformCapabilities {
        let (a, i) = (self.desktop.allowed(), self.implemented());
        PlatformCapabilities {
            media_control: a.media_control && i.media_control,
            system_audio: a.system_audio && i.system_audio,
            free_placement: a.free_placement && i.free_placement,
            offscreen_placement: a.offscreen_placement && i.offscreen_placement,
            status_area: a.status_area && i.status_area,
            global_click_monitor: a.global_click_monitor && i.global_click_monitor,
            click_through: a.click_through && i.click_through,
        }
    }

    fn displays(&self) -> Vec<Display> {
        self.screen_space().screens().iter().map(display_of).collect()
    }

    /// The focused monitor, where the record starts.
    fn main_display(&self) -> Option<Display> {
        let screens = self.screen_space().screens();
        screens.iter().find(|s| s.monitor.focused).or(screens.first()).map(display_of)
    }

    fn mouse_location(&self) -> Point {
        let now = Instant::now();
        // Asking Hyprland is a socket round trip. While the pointer rests it is asked a few times a second;
        // once it moves, as often as frames come.
        let wait = if self.cursor_still.get() { 40 } else { 4 };
        if let Some((t, p)) = self.cursor.get() {
            if now.duration_since(t) < Duration::from_millis(wait) {
                return p;
            }
        }
        if let Some(p) = self.hyprland.as_ref().and_then(|h| h.cursor_position()) {
            let core = self.screen_space().to_core(p);
            self.confirm_hover(core);
            self.cursor_still.set(self.cursor.get().is_some_and(|(_, last)| last == core));
            self.cursor.set(Some((now, core)));
            return core;
        }
        self.last_seen.get().unwrap_or(pt(-10_000.0, -10_000.0))
    }

    fn preferences(&self) -> Rc<dyn PreferenceStore> {
        self.prefs.clone()
    }

    fn status_area_name(&self) -> &'static str {
        "tray"
    }

    fn make_media(&self) -> Rc<dyn MediaController> {
        let media = MprisMedia::new();
        let me = self.me.clone();
        media.on_change(move || {
            if let Some(p) = me.upgrade() {
                p.wake();
            }
        });
        media
    }

    fn make_audio(&self) -> Rc<dyn AudioSource> {
        MonitorAudio::new()
    }

    fn make_status_item(&self) -> Option<Box<dyn StatusAreaItem>> {
        if !crate::runtime::started() || !self.desktop.tray_host {
            return None;
        }
        let item = TrayItem::new(self.me.clone())?;
        *self.tray.borrow_mut() = Rc::downgrade(&item);
        Some(Box::new(TrayHandle(item)))
    }

    /// Wayland doesn't let one client watch clicks in another, so the open card puts a transparent surface under
    /// itself that hears them instead (`panels::ClickCatcher`). Only while the card is up.
    fn monitor_clicks_elsewhere(&self, handler: Box<dyn Fn()>) -> Option<Token> {
        self.card.borrow().upgrade()?;
        Some(Box::new(ClickAwayToken::set(handler)))
    }

    fn make_volume(&self) -> Option<Box<dyn OutputVolume>> {
        Some(Box::new(crate::volume::SystemVolume::new()))
    }

    fn make_status_panel(&self) -> Option<Box<dyn StatusPanel>> {
        if !crate::runtime::started() {
            return None;
        }
        let content = self.card_content.borrow().clone()?;
        let me = self.me.upgrade()?;
        let card = CardPanel::new(&me, content);
        *self.card.borrow_mut() = Rc::downgrade(&card);
        Some(Box::new(SharedCard(card)))
    }

    fn has_settings(&self) -> bool {
        self.settings_content.borrow().is_some() && crate::runtime::started()
    }

    fn open_settings(&self) {
        let existing = self.settings_window.borrow().clone();
        let window = match existing {
            Some(w) => w,
            None => {
                let (Some(content), Some(me)) = (self.settings_content.borrow().clone(), self.me.upgrade()) else { return };
                let w = SettingsWindow::new(&me, content);
                *self.settings_window.borrow_mut() = Some(w.clone());
                w
            }
        };
        window.show();
    }

    fn start_frame_clock(&self, tick: Box<dyn FnMut(f64)>) {
        mainloop::init();
        *self.tick.borrow_mut() = Some(tick);
        self.arm_timer(Pace::Playback.period(Self::max_fps()));
    }

    fn run_after(&self, delay: f64, f: Box<dyn FnOnce()>) {
        mainloop::after(Duration::from_secs_f64(delay.max(0.0)), f);
    }

    fn quit(&self) {
        mainloop::quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_core::{FeatureFlag, FeatureFlags};

    #[test]
    fn monitor_noise_settles_but_visible_motion_restarts_the_display() {
        let mut m = overlay_core::Model::default();
        m.analyzer.silent = false;
        m.analyzer.level = 0.000032;
        m.analyzer.wave.fill(0.00001);
        assert!(matches!(overlay_motion(&m, true), Motion::Idle));

        m.analyzer.level = 0.2;
        assert!(matches!(overlay_motion(&m, true), Motion::Animating));
        m.analyzer.level = 0.0;
        m.analyzer.silent = true;
        m.analyzer.bands[12] = 0.1;
        assert!(matches!(overlay_motion(&m, true), Motion::Animating), "let the spectrum decay");
        m.analyzer.bands.fill(0.0);
        assert!(matches!(overlay_motion(&m, true), Motion::Idle));

        m.hand_on = true;
        assert!(matches!(overlay_motion(&m, true), Motion::Animating));
        m.hand_on = false;
        m.arm_travel.v = 0.2;
        assert!(matches!(overlay_motion(&m, true), Motion::Animating));
        m.arm_travel.v = 0.0;
        m.record.since = m.t;
        assert!(matches!(overlay_motion(&m, true), Motion::Animating), "finish the transition to the new track");
    }

    #[test]
    fn hover_supplies_core_coordinates_without_overwriting_drag_positions() {
        let desktop = LinuxDesktop::detect(&Default::default(), false, &|_| false);
        let prefs = Rc::new(FilePreferences::at(Default::default()));
        let ipc = HyprlandIpc { socket_path: Default::default() };
        let platform = LinuxPlatform::with(desktop, prefs, Some(ipc));
        let top = pt(-300., 450.);
        platform.pointer_seen(pt(60., 20.), top, false);
        platform.confirm_hover(pt(-240., 430.));
        platform.pointer_seen(pt(60., 20.), top, false);
        let (_, pos) = platform.cursor.get().unwrap();
        assert_eq!(pos, pt(-240., 430.));
        platform.pointer_seen(pt(90., 65.), top, true);
        assert_eq!(platform.cursor.get().unwrap().1, pos);

        // A post-fling event can still refer to the old surface origin.
        platform.origin_changed();
        let moved = pt(-290., 450.);
        platform.pointer_seen(pt(60., 20.), moved, false);
        assert!(platform.cursor.get().is_none());
        platform.confirm_hover(pos);
        assert!(!platform.hover_aligned.get());
        platform.pointer_seen(pt(50.25, 20.), moved, false);
        platform.confirm_hover(pos);
        assert!(platform.hover_aligned.get());
    }

    #[test]
    fn hyprland_settings_require_a_compositor_connection() {
        for connected in [false, true] {
            let desktop = LinuxDesktop::detect(&Default::default(), false, &|_| false);
            let prefs = Rc::new(FilePreferences::at(Default::default()));
            let ipc = connected.then(|| HyprlandIpc { socket_path: Default::default() });
            let platform = LinuxPlatform::with(desktop, prefs, ipc);
            let flags = FeatureFlags::for_platform(&*platform);
            assert_eq!(flags.available().contains(&FeatureFlag::HYPRLAND_RULES), connected);
        }
    }
}
