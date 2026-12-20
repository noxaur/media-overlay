use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::platform::{PlatformKind, PreferenceStore};

/// An empty `platforms` list enables the flag on every operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FeatureFlag {
    pub id: &'static str,
    pub title: &'static str,
    pub platforms: &'static [PlatformKind],
    pub default_value: bool,
}

impl FeatureFlag {
    pub const fn new(id: &'static str, title: &'static str, platforms: &'static [PlatformKind], default_value: bool) -> FeatureFlag {
        FeatureFlag { id, title, platforms, default_value }
    }

    pub fn is_platform_agnostic(&self) -> bool {
        self.platforms.is_empty()
    }

    pub fn runs_on(&self, kind: PlatformKind) -> bool {
        self.platforms.is_empty() || self.platforms.contains(&kind)
    }

    /// "Everywhere", "macOS", "Linux", or "macOS and Linux".
    pub fn platform_label(&self) -> String {
        if self.platforms.is_empty() {
            return "Everywhere".into();
        }
        PlatformKind::ALL.iter().filter(|k| self.platforms.contains(k)).map(|k| k.name()).collect::<Vec<_>>().join(" and ")
    }

    pub fn title_on(&self, platform: PlatformKind) -> &'static str {
        if *self == Self::MENUBAR_CARD && platform == PlatformKind::Linux { "Tray popover" } else { self.title }
    }

    /// The pen loops around the record that move with the music.
    pub const SCRIBBLE: FeatureFlag = FeatureFlag::new("scribble", "Audio visualizer", &[], true);
    pub const SCROLL_TO_WIND: FeatureFlag = FeatureFlag::new("scrollToWind", "Scroll to seek", &[], true);
    /// The record opens into a card under the menu bar instead of hanging there bare.
    pub const MENUBAR_CARD: FeatureFlag = FeatureFlag::new("menubarCard", "Menu bar popover", &[PlatformKind::MacOS, PlatformKind::Linux], true);
    /// Liquid Glass behind the menu bar card (macOS 26+); off draws the older frosted popover.
    pub const LIQUID_GLASS: FeatureFlag = FeatureFlag::new("liquidGlass", "Liquid Glass", &[PlatformKind::MacOS], true);
    pub const SPOTIFY_DROPS: FeatureFlag =
        FeatureFlag::new("spotifyDrops", "Spotify drops", &[PlatformKind::MacOS, PlatformKind::Linux], true);
    pub const SPOTIFY_HEART: FeatureFlag = FeatureFlag::new("spotifyHeart", "Spotify heart", &[PlatformKind::MacOS, PlatformKind::Linux], false);
    /// A key on the vinyl cabinet that opens Spotify while it is the player.
    pub const SPOTIFY_BUTTON: FeatureFlag =
        FeatureFlag::new("spotifyButton", "Spotify button", &[PlatformKind::MacOS, PlatformKind::Linux], true);
    /// A runtime Hyprland layer rule so the compositor doesn't animate the overlay as it moves.
    pub const HYPRLAND_RULES: FeatureFlag =
        FeatureFlag::new("hyprlandRules", "Hyprland layer rules", &[PlatformKind::Linux], true);
    pub const VINYL: FeatureFlag = FeatureFlag::new("vinyl", "Vinyl turntable", &[], true);
    /// The cover printed across the whole vinyl, not just its label.
    pub const PICTURE_DISC: FeatureFlag = FeatureFlag::new("pictureDisc", "Picture disc", &[], true);
    /// The music plays on our own "now playing" record (`assets/records`) instead of the track's cover art.
    pub const BUILTIN_TEXTURES: FeatureFlag = FeatureFlag::new("builtinTextures", "Use built-in art", &[], false);

    pub const ALL: &'static [FeatureFlag] = &[
        Self::SCRIBBLE,
        Self::SCROLL_TO_WIND,
        Self::VINYL,
        Self::PICTURE_DISC,
        Self::BUILTIN_TEXTURES,
        Self::MENUBAR_CARD,
        Self::LIQUID_GLASS,
        Self::SPOTIFY_HEART,
        Self::SPOTIFY_DROPS,
        Self::SPOTIFY_BUTTON,
        Self::HYPRLAND_RULES,
    ];
}

type Observers = RefCell<HashMap<u64, Rc<dyn Fn()>>>;

/// Reads and writes flags through the platform's preferences. A flag that doesn't run on this
/// platform is always off here, whatever is stored.
pub struct FeatureFlags {
    pub platform: PlatformKind,
    pub flags: Vec<FeatureFlag>,
    store: Rc<dyn PreferenceStore>,
    observers: Rc<Observers>,
    next_id: Cell<u64>,
    scale_percent: Cell<i32>,
    /// Set from the environment for one run, never saved: `MO_FLAG_scribble=0`.
    overrides: HashMap<&'static str, bool>,
}

/// Keeps an observer registered until dropped.
pub struct FlagWatch {
    id: u64,
    observers: Weak<Observers>,
}

impl Drop for FlagWatch {
    fn drop(&mut self) {
        if let Some(o) = self.observers.upgrade() {
            o.borrow_mut().remove(&self.id);
        }
    }
}

impl FeatureFlags {
    /// Flags for this platform, with overrides from the process environment.
    pub fn new(store: Rc<dyn PreferenceStore>) -> FeatureFlags {
        let env: HashMap<String, String> = std::env::vars().collect();
        FeatureFlags::with(store, PlatformKind::CURRENT, FeatureFlag::ALL.to_vec(), &env)
    }

    pub fn for_platform(platform: &dyn crate::Platform) -> FeatureFlags {
        let mut flags = Self::new(platform.preferences());
        let can_dock = crate::DockingPolicy::new(platform.capabilities()).can_live_in_menubar();
        flags.flags.retain(|&f| {
            platform.supports_flag(f) && (can_dock || !matches!(f, FeatureFlag::MENUBAR_CARD | FeatureFlag::LIQUID_GLASS))
        });
        flags
    }

    pub fn with(
        store: Rc<dyn PreferenceStore>,
        platform: PlatformKind,
        flags: Vec<FeatureFlag>,
        environment: &HashMap<String, String>,
    ) -> FeatureFlags {
        let mut overrides = HashMap::new();
        for f in &flags {
            if let Some(raw) = environment.get(&format!("MO_FLAG_{}", f.id)) {
                overrides.insert(f.id, ["1", "true", "on", "yes"].contains(&raw.to_lowercase().as_str()));
            }
        }
        FeatureFlags {
            platform,
            flags,
            scale_percent: Cell::new(store.integer("overlayScale").unwrap_or(100).clamp(Self::MIN_SCALE, Self::MAX_SCALE)),
            store,
            observers: Rc::new(RefCell::new(HashMap::new())),
            next_id: Cell::new(0),
            overrides,
        }
    }

    fn key(f: &FeatureFlag) -> String {
        format!("flag.{}", f.id)
    }

    /// The flags that run here, agnostic ones first.
    pub fn available(&self) -> Vec<FeatureFlag> {
        self.available_flags().collect()
    }

    fn available_flags(&self) -> impl Iterator<Item = FeatureFlag> + '_ {
        let shared = self.flags.iter().filter(|flag| flag.is_platform_agnostic());
        let specific = self.flags.iter().filter(|flag| flag.platforms.contains(&self.platform));
        shared.chain(specific).copied()
    }

    fn supports(&self, f: FeatureFlag) -> bool {
        f.runs_on(self.platform) && self.flags.contains(&f)
    }

    /// Keep compositor integration out of Settings and Reset all, but honor existing overrides.
    pub fn settings(&self) -> impl Iterator<Item = FeatureFlag> + '_ {
        self.available_flags().filter(|&f| f != FeatureFlag::HYPRLAND_RULES && !self.is_locked(f))
    }

    /// A child preference stays saved while its parent is off.
    pub fn visible(&self, f: FeatureFlag) -> bool {
        self.supports(f) && !self.is_locked(f) && match f {
            FeatureFlag::PICTURE_DISC | FeatureFlag::SPOTIFY_HEART | FeatureFlag::SPOTIFY_BUTTON => {
                self.is_on(FeatureFlag::VINYL)
            }
            FeatureFlag::LIQUID_GLASS => self.is_on(FeatureFlag::MENUBAR_CARD),
            _ => true,
        }
    }

    pub fn is_on(&self, f: FeatureFlag) -> bool {
        if !self.supports(f) {
            return false;
        }
        self.overrides.get(f.id).copied().or_else(|| self.store.value(&Self::key(&f))).unwrap_or(f.default_value)
    }

    /// Set from the environment for this run; it can't be changed until the app restarts without it.
    pub fn is_locked(&self, f: FeatureFlag) -> bool {
        self.overrides.contains_key(f.id)
    }

    /// Whether someone changed it from its default in settings.
    pub fn is_changed(&self, f: FeatureFlag) -> bool {
        self.supports(f) && !self.is_locked(f) && self.store.value(&Self::key(&f)).is_some_and(|v| v != f.default_value)
    }

    pub fn set(&self, f: FeatureFlag, on: bool) {
        if !self.supports(f) || self.is_locked(f) || on == self.is_on(f) {
            return;
        }
        self.store.set(&Self::key(&f), if on == f.default_value { None } else { Some(on) });
        self.notify();
    }

    pub fn toggle(&self, f: FeatureFlag) {
        self.set(f, !self.is_on(f))
    }

    pub fn reset(&self, f: FeatureFlag) {
        if !self.is_changed(f) {
            return;
        }
        self.store.set(&Self::key(&f), None);
        self.notify();
    }

    pub const SCALE_STEP: i32 = 5;
    pub const MIN_SCALE: i32 = 50;
    pub const MAX_SCALE: i32 = 200;

    pub fn scale_percent(&self) -> i32 {
        self.scale_percent.get()
    }

    pub fn set_scale_percent(&self, percent: i32) {
        let percent = percent.clamp(Self::MIN_SCALE, Self::MAX_SCALE);
        if self.scale_percent.replace(percent) != percent {
            self.store.set_integer("overlayScale", (percent != 100).then_some(percent));
            self.notify();
        }
    }

    pub fn any_changed(&self) -> bool {
        self.scale_percent() != 100 || self.settings().any(|f| self.is_changed(f))
    }

    pub fn reset_all(&self) {
        let changed: Vec<FeatureFlag> = self.settings().filter(|f| self.is_changed(*f)).collect();
        if self.scale_percent.replace(100) != 100 {
            self.store.set_integer("overlayScale", None);
        } else if changed.is_empty() {
            return;
        }
        for f in changed {
            self.store.set(&Self::key(&f), None);
        }
        self.notify();
    }

    /// Calls `handler` after every change until the returned watch is dropped.
    #[must_use]
    pub fn observe(&self, handler: impl Fn() + 'static) -> FlagWatch {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.observers.borrow_mut().insert(id, Rc::new(handler));
        FlagWatch { id, observers: Rc::downgrade(&self.observers) }
    }

    fn notify(&self) {
        // Copy first: a handler may observe or unobserve.
        let handlers: Vec<Rc<dyn Fn()>> = self.observers.borrow().values().cloned().collect();
        for h in handlers {
            h()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MemoryPreferences;

    fn flags(env: &[(&str, &str)], kind: PlatformKind) -> (FeatureFlags, Rc<MemoryPreferences>) {
        let store = Rc::new(MemoryPreferences::new());
        let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        (FeatureFlags::with(store.clone(), kind, FeatureFlag::ALL.to_vec(), &env), store)
    }

    #[test]
    fn defaults_and_platforms() {
        let (f, _) = flags(&[], PlatformKind::Linux);
        assert!(f.is_on(FeatureFlag::SCRIBBLE));
        assert!(!f.is_on(FeatureFlag::LIQUID_GLASS));
        assert!(f.settings().any(|f| f == FeatureFlag::SPOTIFY_HEART));
        assert!(!f.is_on(FeatureFlag::SPOTIFY_HEART));
        f.set(FeatureFlag::SPOTIFY_HEART, true);
        assert!(f.is_on(FeatureFlag::SPOTIFY_HEART));
        assert!(f.is_on(FeatureFlag::HYPRLAND_RULES));
        assert!(!f.settings().any(|f| f == FeatureFlag::HYPRLAND_RULES));
        assert!(f.is_on(FeatureFlag::PICTURE_DISC));
        assert!(f.is_on(FeatureFlag::MENUBAR_CARD));
        assert!(!f.available().contains(&FeatureFlag::LIQUID_GLASS));
        let avail = f.available();
        let first_specific = avail.iter().position(|x| !x.is_platform_agnostic()).unwrap();
        assert!(avail[first_specific..].iter().all(|x| !x.is_platform_agnostic()));
    }

    #[test]
    fn settings_keep_the_order_within_each_platform_group() {
        use FeatureFlag as Flag;
        let (mut flags, _) = flags(&[], PlatformKind::MacOS);
        flags.flags = vec![Flag::SPOTIFY_HEART, Flag::VINYL, Flag::HYPRLAND_RULES, Flag::LIQUID_GLASS, Flag::SCRIBBLE];
        let expected = [Flag::VINYL, Flag::SCRIBBLE, Flag::SPOTIFY_HEART, Flag::LIQUID_GLASS];
        assert_eq!(flags.available(), expected);
        assert!(flags.settings().eq(expected));
    }

    #[test]
    fn setting_to_default_forgets_and_notifies() {
        let (f, store) = flags(&[], PlatformKind::MacOS);
        let count = Rc::new(Cell::new(0));
        let c = count.clone();
        let watch = f.observe(move || c.set(c.get() + 1));
        f.set(FeatureFlag::SCRIBBLE, false);
        assert_eq!(store.value("flag.scribble"), Some(false));
        assert!(f.is_changed(FeatureFlag::SCRIBBLE) && f.any_changed());
        f.toggle(FeatureFlag::SCRIBBLE);
        assert_eq!(store.value("flag.scribble"), None);
        assert_eq!(count.get(), 2);
        drop(watch);
        f.set(FeatureFlag::SCRIBBLE, false);
        assert_eq!(count.get(), 2);
        f.reset_all();
        assert!(!f.any_changed());
    }

    #[test]
    fn environment_locks_a_flag() {
        let (f, _) = flags(&[("MO_FLAG_scribble", "0"), ("MO_FLAG_vinyl", "YES")], PlatformKind::MacOS);
        assert!(!f.is_on(FeatureFlag::SCRIBBLE) && f.is_locked(FeatureFlag::SCRIBBLE));
        f.set(FeatureFlag::SCRIBBLE, true);
        assert!(!f.is_on(FeatureFlag::SCRIBBLE));
        assert!(f.is_on(FeatureFlag::VINYL));
    }

    #[test]
    fn platform_labels() {
        assert_eq!(FeatureFlag::SCRIBBLE.platform_label(), "Everywhere");
        assert_eq!(FeatureFlag::LIQUID_GLASS.platform_label(), "macOS");
    }
}
