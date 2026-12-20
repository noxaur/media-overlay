//! Everything the shared core needs from the operating system. One implementation per platform.
//!
//! The app runs on one thread (the UI thread). Adapters hold their own state behind `Cell`/`RefCell`,
//! so every method here takes `&self`, and the core keeps adapters in `Rc`s.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::{Rc, Weak};

use crate::audio::{AudioSource, OutputVolume};
use crate::geom::{Point, Rect, Size};
use crate::media::MediaController;

/// What the system lets the app do. The core reads this to decide which ways of docking exist,
/// instead of asking which operating system it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    /// Read the now-playing track and control the player.
    pub media_control: bool,
    /// Listen to everything the system plays.
    pub system_audio: bool,
    /// Put a window at any global position (macOS, X11, wlr-layer-shell). Plain Wayland toplevels can't.
    pub free_placement: bool,
    /// Let a window hang past the screen edge, needed to tuck the record into an edge.
    pub offscreen_placement: bool,
    /// A menu bar or tray to live in.
    pub status_area: bool,
    /// See clicks in other apps, so an open menu-bar record can close like a menu.
    pub global_click_monitor: bool,
    /// Whether windows can let clicks through their transparent parts.
    pub click_through: bool,
}

impl PlatformCapabilities {
    pub const ALL: PlatformCapabilities = PlatformCapabilities::all(true);
    pub const NONE: PlatformCapabilities = PlatformCapabilities::all(false);

    const fn all(on: bool) -> PlatformCapabilities {
        PlatformCapabilities {
            media_control: on,
            system_audio: on,
            free_placement: on,
            offscreen_placement: on,
            status_area: on,
            global_click_monitor: on,
            click_through: on,
        }
    }
}

impl fmt::Display for PlatformCapabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows = [
            ("media control", self.media_control),
            ("system audio", self.system_audio),
            ("free placement", self.free_placement),
            ("off-screen placement", self.offscreen_placement),
            ("status area", self.status_area),
            ("global click monitor", self.global_click_monitor),
            ("click-through", self.click_through),
        ];
        let lines: Vec<String> = rows.iter().map(|(n, on)| format!("{}  {}", if *on { "yes" } else { "no " }, n)).collect();
        f.write_str(&lines.join("\n"))
    }
}

pub trait PreferenceStore {
    /// The stored value, or None when nothing was ever set.
    fn value(&self, key: &str) -> Option<bool>;
    /// Stores `value`; None forgets the key.
    fn set(&self, key: &str, value: Option<bool>);

    fn integer(&self, key: &str) -> Option<i32>;
    fn set_integer(&self, key: &str, value: Option<i32>);

    fn bool(&self, key: &str) -> bool {
        self.value(key).unwrap_or(false)
    }
}

/// Preferences kept in memory only.
#[derive(Default)]
pub struct MemoryPreferences {
    values: RefCell<HashMap<String, bool>>,
    integers: RefCell<HashMap<String, i32>>,
}

impl MemoryPreferences {
    pub fn new() -> MemoryPreferences {
        MemoryPreferences::default()
    }
}

impl PreferenceStore for MemoryPreferences {
    fn integer(&self, key: &str) -> Option<i32> {
        self.integers.borrow().get(key).copied()
    }
    fn set_integer(&self, key: &str, value: Option<i32>) {
        let mut values = self.integers.borrow_mut();
        if let Some(n) = value {
            values.insert(key.into(), n);
        } else {
            values.remove(key);
        }
    }

    fn value(&self, key: &str) -> Option<bool> {
        self.values.borrow().get(key).copied()
    }
    fn set(&self, key: &str, value: Option<bool>) {
        let mut v = self.values.borrow_mut();
        match value {
            Some(b) => {
                v.insert(key.to_string(), b);
            }
            None => {
                v.remove(key);
            }
        }
    }
}

/// The operating system this build runs on. Only feature flags ask; everything else reads `PlatformCapabilities`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlatformKind {
    MacOS,
    Linux,
}

impl PlatformKind {
    pub const ALL: [PlatformKind; 2] = [PlatformKind::MacOS, PlatformKind::Linux];

    pub fn name(self) -> &'static str {
        match self {
            PlatformKind::MacOS => "macOS",
            PlatformKind::Linux => "Linux",
        }
    }

    #[cfg(target_os = "macos")]
    pub const CURRENT: PlatformKind = PlatformKind::MacOS;
    #[cfg(not(target_os = "macos"))]
    pub const CURRENT: PlatformKind = PlatformKind::Linux;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub frame: Rect,
    /// The part not covered by the menu bar, dock, panels or bars.
    pub visible_frame: Rect,
    /// Bottom edge of the menu bar or top panel, when the display has one.
    pub menu_bar_bottom: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    pub location: Point,
    /// Seconds, on the same clock as the frame timestamps.
    pub timestamp: f64,
    /// ⌥ on macOS, Alt elsewhere: pick up the whole record wherever you grab it.
    pub alt_held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollEvent {
    pub dx: f64,
    pub dy: f64,
    /// Trackpad (pixel) deltas rather than mouse wheel lines.
    pub precise: bool,
    pub shift_held: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyPress {
    Space,
    Escape,
    Left,
    Right,
    Character(String),
}

/// What the adapters hand user input to. Implemented by the shared core.
///
/// Adapters reach it through an `InputRef` and must not hold a borrow while showing a menu or running
/// anything else that spins the event loop: take the entries, drop the borrow, then show them.
pub trait OverlayInputHandler {
    fn accepts_spotify_drops(&self) -> bool;
    fn drop_spotify(&mut self, item: crate::spotify::SpotifyDrop) -> bool;
    fn pointer_down(&mut self, e: PointerEvent);
    fn pointer_dragged(&mut self, e: PointerEvent);
    fn pointer_up(&mut self, e: PointerEvent);
    fn scrolled(&mut self, e: ScrollEvent);
    /// Returns false when the key means nothing here.
    fn key(&mut self, k: KeyPress) -> bool;
    fn context_menu(&mut self) -> Vec<MenuEntry>;
}

pub type InputRef = Weak<RefCell<dyn OverlayInputHandler>>;

/// Runs `f` on the handler behind `input`, unless it is gone or busy (a re-entrant call from inside the core).
pub fn with_input<R>(input: &Option<InputRef>, f: impl FnOnce(&mut dyn OverlayInputHandler) -> R) -> Option<R> {
    let rc = input.as_ref()?.upgrade()?;
    let mut h = rc.try_borrow_mut().ok()?;
    Some(f(&mut *h))
}

pub type Action = Rc<dyn Fn()>;

#[derive(Clone)]
pub enum MenuKind {
    Action(Action),
    Label,
    Separator,
}

/// A platform-neutral menu row; each adapter draws it with native menus.
#[derive(Clone)]
pub struct MenuEntry {
    pub title: String,
    pub kind: MenuKind,
    pub shortcut: Option<String>,
    pub checked: bool,
}

impl MenuEntry {
    pub fn action(title: impl Into<String>, action: impl Fn() + 'static) -> MenuEntry {
        MenuEntry { title: title.into(), kind: MenuKind::Action(Rc::new(action)), shortcut: None, checked: false }
    }

    pub fn shortcut(mut self, s: &str) -> MenuEntry {
        self.shortcut = Some(s.to_string());
        self
    }

    pub fn checked(mut self, on: bool) -> MenuEntry {
        self.checked = on;
        self
    }

    pub fn label(title: impl Into<String>) -> MenuEntry {
        MenuEntry { title: title.into(), kind: MenuKind::Label, shortcut: None, checked: false }
    }

    pub fn separator() -> MenuEntry {
        MenuEntry { title: String::new(), kind: MenuKind::Separator, shortcut: None, checked: false }
    }

    pub fn activate(&self) {
        if let MenuKind::Action(a) = &self.kind {
            a()
        }
    }
}

impl fmt::Debug for MenuEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            MenuKind::Separator => write!(f, "---"),
            MenuKind::Label => write!(f, "[{}]", self.title),
            MenuKind::Action(_) => write!(f, "{}{}", if self.checked { "✓ " } else { "" }, self.title),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceLevel {
    Floating,
    AboveMenus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerCursor {
    Arrow,
    Grabbing,
}

/// The transparent, borderless, always-on-top window the record floats in.
pub trait OverlaySurface {
    fn set_input(&self, input: InputRef);
    fn is_visible(&self) -> bool;
    /// When true, clicks fall through to whatever is underneath.
    fn passes_clicks_through(&self) -> bool;
    fn set_passes_clicks_through(&self, on: bool);
    fn set_level(&self, level: SurfaceLevel);
    fn prefers_dark(&self) -> bool;
    /// Bottom-left corner and a point on the display that should host the window.
    fn set_origin(&self, p: Point, display_point: Point);
    /// Resize the window and render the whole scene at this multiple of its design size.
    fn set_scale(&self, scale: f64);
    fn show(&self);
    fn hide(&self);
    fn set_cursor(&self, c: PointerCursor);
}

/// The record's home in the menu bar or system tray.
pub trait StatusAreaItem {
    /// Centre of the icon in screen coordinates, once it is on screen.
    fn anchor(&self) -> Option<Point>;
    fn set_highlighted(&self, on: bool);
    fn set_on_click(&self, f: Box<dyn Fn()>);
    fn set_on_context_menu(&self, f: Box<dyn Fn() -> Vec<MenuEntry>>);
}

/// The dropdown under the menu bar icon: a frosted card the record drops into, with the track and its controls.
/// Sits just below the record's own window, so the record floats on top of it.
pub trait StatusPanel {
    /// Gets the keys typed while the panel is key.
    fn set_input(&self, input: InputRef);
    fn is_visible(&self) -> bool;
    /// Shows the panel with the middle of its top edge at `top_center`.
    fn show(&self, top_center: Point);
    fn hide(&self);
}

/// Keeps something running (a click monitor) until dropped.
pub type Token = Box<dyn Any>;

pub trait Platform {
    fn capabilities(&self) -> PlatformCapabilities;
    /// Optional desktop features that depend on the running compositor or OS version.
    fn supports_flag(&self, _flag: crate::FeatureFlag) -> bool {
        true
    }
    fn displays(&self) -> Vec<Display>;
    /// Where the record starts. Defaults to the first display.
    fn main_display(&self) -> Option<Display> {
        self.displays().into_iter().next()
    }
    fn mouse_location(&self) -> Point;
    fn preferences(&self) -> Rc<dyn PreferenceStore>;
    /// What people call the status area here, for menus: "menu bar" on macOS, "tray" on Linux.
    fn status_area_name(&self) -> &'static str {
        "menu bar"
    }

    fn make_media(&self) -> Rc<dyn MediaController>;
    fn make_audio(&self) -> Rc<dyn AudioSource>;
    /// The system output volume, or None when the platform can't set it.
    fn make_volume(&self) -> Option<Box<dyn OutputVolume>> {
        None
    }
    /// A new menu bar / tray item, or None when there is no status area.
    fn make_status_item(&self) -> Option<Box<dyn StatusAreaItem>>;
    /// The dropdown the record opens into from the status area, or None to let it hang there bare.
    fn make_status_panel(&self) -> Option<Box<dyn StatusPanel>> {
        None
    }
    /// Whether `open_settings()` shows a settings window. Without one, flags are toggled from the menu.
    fn has_settings(&self) -> bool {
        false
    }
    fn open_settings(&self) {}
    /// Calls `handler` for clicks in other apps until the returned token is dropped.
    fn monitor_clicks_elsewhere(&self, handler: Box<dyn Fn()>) -> Option<Token>;
    /// Calls `tick` with a timestamp in seconds once per display frame, forever.
    fn start_frame_clock(&self, tick: Box<dyn FnMut(f64)>);
    /// Runs `f` once on the UI thread after `delay` seconds.
    fn run_after(&self, delay: f64, f: Box<dyn FnOnce()>);
    fn quit(&self);

    /// The display holding `p`, or the nearest one.
    fn display_at(&self, p: Point) -> Option<Display> {
        let all = self.displays();
        if let Some(d) = all.iter().find(|d| d.frame.contains(p)) {
            return Some(*d);
        }
        all.into_iter().min_by(|a, b| a.frame.distance_to(p).total_cmp(&b.frame.distance_to(p)))
    }
}

/// A window size, for adapters that build surfaces.
pub fn window_size() -> Size {
    Size::new(crate::model::metrics::WINDOW_WIDTH, crate::model::metrics::WINDOW_HEIGHT)
}
