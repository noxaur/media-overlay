//! `Platform` for Linux: MPRIS for media, the PipeWire/PulseAudio monitor for sound, and (once GTK has started)
//! a wlr-layer-shell overlay and a StatusNotifierItem tray icon. Hyprland's IPC fills in what Wayland keeps
//! from clients: where the monitors and bars are, and where the pointer is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{Display, PlatformCapabilities, PreferenceStore, StatusAreaItem, Token};
use overlay_core::{AudioSource, MediaController, Platform};
use overlay_draw::Canvas;

use crate::desktop::LinuxDesktop;
use crate::hyprland::{HyprMonitor, HyprlandIpc, ScreenSpace};
use crate::mainloop;
use crate::monitor_audio::{MonitorAudio, CANDIDATES};
use crate::mpris::MprisMedia;
use crate::preferences::FilePreferences;
use crate::process::which;
use crate::tray_item::{TrayHandle, TrayItem};

/// What the tray icon shows: the record, drawn by the app from its model.
pub trait TrayContent {
    /// The icon's own size in points; it is scaled to fit the tray's pixmap.
    fn size(&self) -> Size;
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool);
    /// Tooltip title and body.
    fn tooltip(&self) -> (String, String);
}

/// Runs right after each controller frame; the app redraws the window there.
pub type AfterFrame = Rc<dyn Fn()>;

pub struct LinuxPlatform {
    pub desktop: LinuxDesktop,
    prefs: Rc<FilePreferences>,
    hyprland: Option<HyprlandIpc>,
    started: Instant,
    me: Weak<LinuxPlatform>,

    space: RefCell<Option<(Instant, ScreenSpace)>>,
    cursor: Cell<Option<(Instant, Point)>>,
    last_seen: Cell<Option<Point>>,
    dark: Cell<Option<(Instant, bool)>>,
    settings: RefCell<Option<gio::Settings>>,

    after_frame: RefCell<Option<AfterFrame>>,
    tray: RefCell<Weak<TrayItem>>,
    tray_content: RefCell<Option<Rc<dyn TrayContent>>>,
    /// Radius around the window centre that stays clickable when nothing better is known.
    disc_hit_radius: Cell<f64>,
    timer: RefCell<Option<glib::SourceId>>,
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
            last_seen: Cell::new(None),
            dark: Cell::new(None),
            settings: RefCell::new(None),
            after_frame: RefCell::new(None),
            tray: RefCell::new(Weak::new()),
            tray_content: RefCell::new(None),
            disc_hit_radius: Cell::new(100.0),
            timer: RefCell::new(None),
        })
    }

    pub fn hyprland(&self) -> Option<&HyprlandIpc> {
        self.hyprland.as_ref()
    }

    pub fn set_after_frame(&self, f: AfterFrame) {
        *self.after_frame.borrow_mut() = Some(f);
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

    // MARK: capabilities

    /// What this build can do here right now.
    pub fn implemented(&self) -> PlatformCapabilities {
        let mut c = PlatformCapabilities::NONE;
        c.media_control = which("playerctl").is_some();
        c.system_audio = CANDIDATES.iter().any(|(exe, _)| which(exe).is_some());
        if crate::runtime::started() && crate::layer_shell::is_supported() {
            c.free_placement = true;
            c.click_through = true;
            // Hyprland leaves a layer surface wherever its margins put it, past the monitor edge included.
            c.offscreen_placement = self.hyprland.is_some();
            c.status_area = self.desktop.tray_host;
        }
        c
    }

    // MARK: displays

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
            None => self.gdk_monitors(),
        };
        let fresh = ScreenSpace::new(monitors);
        let mut slot = self.space.borrow_mut();
        // A failed read keeps the last good layout.
        let keep = fresh.monitors.is_empty() && slot.is_some();
        let s = if keep { slot.as_ref().map(|(_, s)| s.clone()).unwrap_or(fresh) } else { fresh };
        *slot = Some((now, s.clone()));
        s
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

    pub(crate) fn pointer_seen(&self, local: Point, surface_top_left_core: Point) {
        if self.hyprland.is_none() {
            self.last_seen.set(Some(pt(surface_top_left_core.x + local.x, surface_top_left_core.y - local.y)));
        }
    }

    // MARK: theme

    /// GNOME's colour-scheme key, which Omarchy's themes set; falls back to the GTK theme's name.
    pub fn prefers_dark(&self) -> bool {
        let now = Instant::now();
        if let Some((stamp, dark)) = self.dark.get() {
            if now.duration_since(stamp) < Duration::from_secs(2) {
                return dark;
            }
        }
        let dark = self.read_dark();
        self.dark.set(Some((now, dark)));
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

    // MARK: GDK

    pub(crate) fn gdk_monitor(&self, name: &str) -> Option<gdk::Monitor> {
        let list = gdk::Display::default()?.monitors();
        (0..list.n_items())
            .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
            .find(|m| m.connector().as_deref() == Some(name))
    }

    /// Monitors from GDK, for compositors without Hyprland's IPC. GDK knows no reserved areas.
    fn gdk_monitors(&self) -> Vec<HyprMonitor> {
        if !crate::runtime::started() {
            return Vec::new();
        }
        let Some(display) = gdk::Display::default() else { return Vec::new() };
        let list = display.monitors();
        (0..list.n_items())
            .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>().map(|m| (i, m)))
            .map(|(i, m)| {
                let r = m.geometry();
                let name = m.connector().map(|c| c.to_string()).unwrap_or_else(|| format!("monitor-{i}"));
                let mut mon = HyprMonitor::new(&name, f64::from(r.x()), f64::from(r.y()), f64::from(r.width()), f64::from(r.height()));
                mon.focused = i == 0;
                mon
            })
            .collect()
    }

    // MARK: Hyprland niceties

    /// Layer rules so the overlay moves without Hyprland's open/close animation lagging behind it,
    /// and isn't blurred or dimmed like a bar. Runtime only: nothing is written to the user's config.
    pub fn apply_hyprland_rules(&self) -> Vec<String> {
        let Some(h) = &self.hyprland else { return Vec::new() };
        let ns = Self::LAYER_NAMESPACE;
        // Lua-configured Hyprland (0.55+, Omarchy 4) takes rules through `eval`; older ones through `keyword`,
        // with the 0.53 match: syntax first, then the classic one.
        type Attempt<'a> = Box<dyn Fn() -> String + 'a>;
        let attempts: [(&str, Attempt); 3] = [
            ("eval", Box::new(move || h.eval(&format!("hl.layer_rule({{ match = {{ namespace = \"^({ns})$\" }}, no_anim = true, animation = \"none\" }})")))),
            ("keyword", Box::new(move || h.keyword("layerrule", &format!("match:namespace ^({ns})$, no_anim on")))),
            ("keyword", Box::new(move || h.keyword("layerrule", &format!("noanim, ^({ns})$")))),
        ];
        let mut replies = Vec::new();
        for (kind, run) in attempts {
            let r = run().trim().to_string();
            replies.push(format!("{kind} -> {r}"));
            if r == "ok" {
                break;
            }
        }
        replies
    }

    /// Runs after each frame: the app's hook, then the tray icon.
    fn after_frame(&self, now: f64) {
        let hook = self.after_frame.borrow().clone();
        if let Some(f) = hook {
            f();
        }
        let tray = self.tray.borrow().upgrade();
        if let Some(t) = tray {
            t.frame(now);
        }
    }
}

impl Platform for LinuxPlatform {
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
        self.screen_space()
            .screens()
            .into_iter()
            .map(|s| Display { frame: s.frame, visible_frame: s.visible, menu_bar_bottom: s.bar_bottom })
            .collect()
    }

    /// The focused monitor, where the record starts.
    fn main_display(&self) -> Option<Display> {
        let screens = self.screen_space().screens();
        let s = screens.iter().find(|s| s.monitor.focused).or(screens.first())?;
        Some(Display { frame: s.frame, visible_frame: s.visible, menu_bar_bottom: s.bar_bottom })
    }

    fn mouse_location(&self) -> Point {
        let now = Instant::now();
        if let Some((t, p)) = self.cursor.get() {
            if now.duration_since(t) < Duration::from_millis(4) {
                return p;
            }
        }
        if let Some(p) = self.hyprland.as_ref().and_then(|h| h.cursor_position()) {
            let core = self.screen_space().to_core(p);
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
        MprisMedia::new()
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

    /// Wayland doesn't let one client watch clicks in another, so an open tray record closes with Esc or the icon.
    fn monitor_clicks_elsewhere(&self, _handler: Box<dyn Fn()>) -> Option<Token> {
        None
    }

    /// 60 Hz on the GLib main loop, which keeps running while the overlay is hidden in the tray.
    fn start_frame_clock(&self, mut tick: Box<dyn FnMut(f64)>) {
        mainloop::init();
        let me = self.me.clone();
        let start = self.started;
        let id = glib::timeout_add_local(Duration::from_micros(16_667), move || {
            let now = start.elapsed().as_secs_f64();
            tick(now);
            if let Some(p) = me.upgrade() {
                p.after_frame(now);
            }
            glib::ControlFlow::Continue
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn run_after(&self, delay: f64, f: Box<dyn FnOnce()>) {
        mainloop::after(Duration::from_secs_f64(delay.max(0.0)), f);
    }

    fn quit(&self) {
        mainloop::quit();
    }
}
