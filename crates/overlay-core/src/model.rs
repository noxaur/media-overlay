use std::rc::Rc;
use std::sync::OnceLock;

use crate::analyzer::Analyzer;
use crate::audio::{AudioSource, SilentAudio};
use crate::celestial::{Lighting, Place};
use crate::deck::Deck;
use crate::flags::{FeatureFlag, FeatureFlags};
use crate::geom::{Size, Vector};
use crate::math::Spring;
use crate::media::{epoch_now, MediaController, NullMedia, TrackInfo};
use crate::platform::MemoryPreferences;
use crate::trouble::{self, RecordState};
use crate::tuning;
use crate::turntable::{self, DeckKey, KeyRow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dock {
    Free,
    Mounted,
    Hidden,
    Compact,
    Menubar,
}

impl Dock {
    pub fn is_mounted(self) -> bool {
        matches!(self, Self::Mounted | Self::Hidden)
    }

    pub fn has_cabinet(self) -> bool {
        matches!(self, Self::Free | Self::Mounted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn sign(self) -> f64 {
        if self == Self::Right { 1.0 } else { -1.0 }
    }
}

/// Sizes shared by the presentation layer and the hit testing in the core.
pub mod metrics {
    pub const WINDOW_WIDTH: f64 = 660.0;
    pub const WINDOW_HEIGHT: f64 = 360.0;
    pub const DISC_DIAMETER: f64 = 168.0;
    pub const DISC_RADIUS: f64 = DISC_DIAMETER / 2.0;
    /// Diameter of the record when it lives in the menu bar.
    pub const MENUBAR_DISC: f64 = 16.0;
    pub const MENUBAR_ITEM_WIDTH: f64 = 28.0;

    /// The dropdown under the menu bar icon. One margin runs around everything in it, the record included.
    pub const PANEL_MARGIN: f64 = 16.0;
    pub const PANEL_WIDTH: f64 = DISC_DIAMETER + 2.0 * 60.0;
    /// Gap between the panel's top edge and the record hanging in it.
    pub const PANEL_DISC_INSET: f64 = PANEL_MARGIN;
    /// Record, title, seek bar, transport.
    pub const PANEL_HEIGHT: f64 =
        PANEL_DISC_INSET + DISC_DIAMETER + PANEL_MARGIN + 36.0 + 12.0 + 32.0 + 4.0 + 44.0 + PANEL_MARGIN - 6.0;
    /// Gap between the menu bar and the panel.
    pub const PANEL_GAP: f64 = 5.0;
}

/// Vertical layout of the stash tab, relative to its centre (y down). Shared by drawing and hit testing.
pub mod tab_layout {
    pub const WIDTH: f64 = 44.0;
    pub const HEIGHT: f64 = 164.0;
    pub const CORNER: f64 = 12.0;
    /// Only this much of the tab is on screen; content is centred in it.
    pub const VISIBLE: f64 = 26.0;
    pub const INSET: f64 = VISIBLE - WIDTH / 2.0;
    pub const TIME_Y: f64 = 62.0;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Item {
        Disc = 0,
        Back = 1,
        Play = 2,
        Forward = 3,
    }

    impl Item {
        pub const ALL: [Item; 4] = [Item::Disc, Item::Back, Item::Play, Item::Forward];
        pub fn from_raw(i: i32) -> Option<Item> {
            Item::ALL.get(usize::try_from(i).ok()?).copied()
        }
    }

    pub fn y(item: Item) -> f64 {
        match item {
            Item::Disc => -60.0,
            Item::Back => -27.0,
            Item::Play => 0.0,
            Item::Forward => 27.0,
        }
    }

    pub fn item_at_y(y_: f64) -> Option<Item> {
        let best = Item::ALL.into_iter().min_by(|a, b| (y(*a) - y_).abs().total_cmp(&(y(*b) - y_).abs()))?;
        ((y(best) - y_).abs() <= 12.0).then_some(best)
    }
}

/// MO_DEMO=1: the default cover, always spinning (for README captures).
pub fn demo() -> bool {
    static DEMO: OnceLock<bool> = OnceLock::new();
    *DEMO.get_or_init(|| std::env::var_os("MO_DEMO").is_some())
}

/// Everything the presentation layer needs for one frame. Advanced by `OverlayController` at display rate.
pub struct Model {
    pub deck: Deck,
    pub audio: Rc<dyn AudioSource>,
    pub analyzer: Analyzer,
    pub place: Place,

    /// Which parts of the app are switched on. The app replaces this with flags kept in the platform's preferences.
    pub flags: Rc<FeatureFlags>,

    pub t: f64,
    drift_clock: Option<f64>,
    pub info: TrackInfo,

    pub light: Lighting,
    pub day_cycle_preview: bool,
    preview_clock: f64,
    last_light_update: f64,
    /// Seconds since 1970 the sky is drawn for.
    pub simulated_date: f64,

    // Pose (degrees). tilt_x > 0: top edge leans away. tilt_y > 0: right edge leans away.
    pub tilt_x: Spring,
    pub tilt_y: Spring,
    /// Pressed into / lifted off the "desk".
    pub lift: Spring,
    pub bob: Size,
    /// Radians, clockwise.
    pub disc_angle: f64,

    pub hand_on: bool,
    pub hover_amount: Spring,
    pub dock: Dock,
    /// 0 = disc visible, 1 = tucked away as a tab.
    pub stash: Spring,
    pub tab_side: Side,
    /// Local offset from the spindle to the tab during a transition.
    pub tab_offset: f64,
    /// 0 = full-size record, 1 = shrunk into the menu bar icon. Between: on its way, or hovering the bar.
    pub menubar: Spring,
    pub menubar_goal: f64,
    pub menubar_icon_opacity: f64,
    /// 1 while the scribble halo flag is on; eases so switching it fades the halo instead of popping it.
    pub scribble: Spring,
    pub dark: bool,
    /// Whether the player has a track, read once per frame.
    has_track: bool,
    /// Flags the frame reads, cached by `apply_style_flags` so a frame never goes to the preference store.
    scribble_on: bool,
    builtin_art: bool,
    pub(crate) spotify_heart: bool,
    spotify_button: bool,
    /// Whether the current player is Spotify, read once per frame.
    spotify_playing: bool,

    /// Stash tab control being held (`tab_layout::Item` raw values).
    pub pressed_button: Option<i32>,

    pub vinyl: bool,
    /// The cover printed across the whole record, not just the label.
    pub picture_disc: bool,
    /// Where the deck body sits around the record (radians, counter-clockwise, screen y up). π/2 = on top.
    pub deck_angle: Spring,
    pub deck_angle_goal: f64,
    /// 1 while the deck is shown with the record; it folds away in the menu bar and the edge tab.
    pub deck_presence: Spring,
    /// Stylus position along its radius (see `turntable::stylus`), and how far the arm is lifted (0 = in the groove).
    pub arm_travel: Spring,
    pub arm_lift: Spring,
    /// Set while a hand holds the arm: where the stylus is being held.
    pub arm_held: Option<f64>,
    /// Put back on its rest by hand; stays there until the music plays again.
    pub arm_parked: bool,
    /// The physical key slot being held down (see `turntable::slot_along`).
    pub pressed_deck_button: Option<usize>,
    /// The system output volume (0…1), or None when there's no volume to turn.
    pub output_level: Option<f64>,
    /// The volume knob's position, 0…1, following `output_level`.
    pub knob: Spring,
    /// The error record shown instead of the music, if any, and the one before it (`trouble`).
    pub record: RecordState,
    /// Seconds the error record has been alive, for its shader's motion. It stands still on "nothing playing"
    /// unless the pointer is over it, so an idle overlay costs nothing to show.
    pub record_clock: f64,
    /// The state the record is about to change to, and since when it has wanted to.
    pending: (Option<&'static str>, f64),
    /// Seconds of exact silence while a track plays.
    silent_for: f64,
    /// When the last track vanished, and whether one was showing before (for "player gone").
    lost_track_at: f64,
    had_track: bool,
    /// Whether a player was named alongside the last track.
    had_player: bool,
}

impl Default for Model {
    /// No player and silence, which is what the icon renderer wants.
    fn default() -> Self {
        Model::new(Rc::new(NullMedia), Rc::new(SilentAudio))
    }
}

impl Model {
    pub fn new(media: Rc<dyn MediaController>, audio: Rc<dyn AudioSource>) -> Model {
        let info = media.info();
        Model {
            deck: Deck::new(media),
            analyzer: Analyzer::with_spectrum(audio.spectrum()),
            audio,
            place: Place::from_time_zone(),
            flags: Rc::new(FeatureFlags::new(Rc::new(MemoryPreferences::new()))),
            t: 0.0,
            drift_clock: None,
            info,
            light: Lighting::default(),
            day_cycle_preview: false,
            preview_clock: 0.0,
            last_light_update: -10.0,
            simulated_date: epoch_now(),
            tilt_x: Spring::new(0.0),
            tilt_y: Spring::new(0.0),
            lift: Spring::new(0.0),
            bob: Size::ZERO,
            disc_angle: 0.0,
            hand_on: false,
            hover_amount: Spring::new(0.0),
            dock: Dock::Free,
            tab_side: Side::Right,
            tab_offset: 0.0,
            stash: Spring::new(0.0),
            menubar: Spring::new(0.0),
            menubar_goal: 0.0,
            menubar_icon_opacity: 0.0,
            scribble: Spring::new(1.0),
            dark: false,
            has_track: false,
            scribble_on: true,
            builtin_art: false,
            spotify_heart: false,
            spotify_button: false,
            spotify_playing: false,
            pressed_button: None,
            vinyl: true,
            picture_disc: FeatureFlag::PICTURE_DISC.default_value,
            deck_angle: Spring::new(std::f64::consts::FRAC_PI_2),
            deck_angle_goal: std::f64::consts::FRAC_PI_2,
            deck_presence: Spring::new(1.0),
            arm_travel: Spring::new(turntable::REST),
            arm_lift: Spring::new(0.3),
            arm_held: None,
            arm_parked: false,
            pressed_deck_button: None,
            output_level: None,
            knob: Spring::new(0.5),
            record: RecordState::MUSIC,
            record_clock: 0.0,
            pending: (None, 0.0),
            silent_for: 0.0,
            lost_track_at: -1e9,
            had_track: false,
            had_player: false,
        }
    }

    /// Player and tab opacity. Vinyl swaps at half strength so the two never overlap.
    pub fn dock_opacities(&self) -> (f64, f64) {
        if self.vinyl {
            let t = crate::math::smoothstep(0.0, 1.0, self.stash.x);
            return if t < 0.5 { (1.0 - t, 0.0) } else { (0.0, t) };
        }
        let outside = -self.tab_side.sign() * self.tab_offset - tab_layout::INSET;
        let t = crate::math::smoothstep(0.45 * metrics::DISC_RADIUS, metrics::DISC_RADIUS, outside);
        (1.0 - t, t)
    }

    /// How big the record draws, from full size down to the menu bar icon.
    pub fn disc_scale(&self) -> f64 {
        1.0 - self.menubar.x * (1.0 - metrics::MENUBAR_DISC / metrics::DISC_DIAMETER)
    }

    pub(crate) fn tick_icon(&mut self, dt: f64) {
        self.menubar = Spring::new(1.0);
        self.menubar_icon_opacity = 1.0;
        // Model time stops during sleep. Refresh daylight on the first visible frame.
        self.last_light_update = -10.0;
        self.tick_playback(dt);
    }

    fn tick_playback(&mut self, dt: f64) {
        self.t += dt;
        self.analyzer.update(&*self.audio, dt);
        self.deck.media.refresh_info(&mut self.info, self.builtin_art);
        self.deck.advance(dt);
        self.disc_angle = self.deck.angle();
        if demo() {
            self.info = TrackInfo::new("", "", None);
            self.disc_angle = self.t * Deck::OMEGA;
        }
    }

    pub fn icon_animating(&self) -> bool {
        !self.analyzer.silent || self.playback_animating()
    }

    /// Includes the coast after pause and the decay of the level and bass meters.
    pub fn playback_animating(&self) -> bool {
        demo() || self.deck.spinning() || self.analyzer.level > 0.0001 || self.analyzer.bass > 0.0001
    }

    /// Pause the reflections and scribble together while the mounted turntable is quiet.
    pub fn drift_time(&self) -> f64 {
        self.drift_clock.unwrap_or(self.t)
    }

    pub fn tick(&mut self, dt: f64, edge_lean: Vector, cursor: Option<Vector>, press_point: Option<Vector>) {
        let previous = self.drift_time();
        self.tick_playback(dt);
        // After the first pause, resume from the held phase even on detach.
        if self.vinyl && self.dock.is_mounted() && !self.icon_animating() {
            self.drift_clock = Some(previous);
        } else if let Some(clock) = &mut self.drift_clock {
            *clock += dt;
        }
        self.has_track = self.deck.media.has_track();
        self.spotify_playing = self.deck.media.is_spotify();

        // Light: real sky, or a whole day squeezed into 40 seconds.
        if self.day_cycle_preview {
            self.preview_clock += dt;
            self.simulated_date = epoch_now() + self.preview_clock * 86400.0 / 40.0;
            self.light = Lighting::at(self.simulated_date, &self.place);
        } else if self.t - self.last_light_update > 5.0 {
            self.preview_clock = 0.0;
            // MO_HOURS_OFFSET=6 shifts the sky six hours ahead (handy for checking daylight at night).
            let shift: f64 = std::env::var("MO_HOURS_OFFSET").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            self.simulated_date = epoch_now() + shift * 3600.0;
            self.light = Lighting::at(self.simulated_date, &self.place);
            self.last_light_update = self.t;
        }

        // Organic drift: slow incommensurate wobble, a little faster with the music.
        let t = self.drift_time();
        let lvl = self.analyzer.level as f64 * tuning::ENERGY.get();
        let drift_x = 1.6 * (t * 0.31).sin() + 0.9 * (t * 0.73 + 1.3).sin();
        let drift_y = 1.6 * (t * 0.27 + 2.1).sin() + 0.9 * (t * 0.61 + 0.4).sin();

        // Near head-on, leaning slightly toward the nearest screen edge.
        let mut target_y = 7.0 * edge_lean.dx + drift_y;
        let mut target_x = 5.0 * edge_lean.dy + drift_x;

        // Mouse tilt: the side under the cursor sinks, fading out away from the disc.
        let r = metrics::DISC_RADIUS;
        if let Some(c) = cursor {
            let dist = c.length();
            let near = (-(dist - r).max(0.0) / (r * 0.9)).exp();
            let far = 0.25;
            let k = near.max(far * (1.0 - near));
            let nx = (c.dx / r).clamp(-1.4, 1.4);
            let ny = (c.dy / r).clamp(-1.4, 1.4);
            // The turntable tilts far less under the cursor than the CD, so its controls stay put to click.
            let gain = if self.vinyl { 0.35 } else { 1.0 };
            target_y += (10.0 + 12.0 * near) * nx * k * gain;
            target_x += (10.0 + 12.0 * near) * ny * k * gain;
            self.hover_amount.step1(near, dt, 8.0);
        } else {
            self.hover_amount.step1(0.0, dt, 6.0);
        }
        if let Some(p) = press_point {
            // A hand on the record pushes that side down a little more.
            target_y += 5.0 * p.dx / r;
            target_x += 5.0 * p.dy / r;
        }
        self.tilt_x.step(target_x, dt, 7.5, tuning::damping(0.55));
        self.tilt_y.step(target_y, dt, 7.5, tuning::damping(0.55));
        let lift_target = if self.hand_on { -1.0 } else { self.hover_amount.x * 0.6 };
        self.lift.step(lift_target, dt, 12.0, tuning::damping(0.6));

        self.bob = Size::new(
            2.2 * (t * 0.47 + 0.8).sin(),
            3.5 * (t * 0.83).sin() + 1.2 * (t * 1.9).sin() - 2.0 * lvl,
        );

        self.stash.step1(f64::from(self.dock == Dock::Compact), dt, 16.0);
        self.step_deck(dt);
        self.menubar.step(self.menubar_goal, dt, 10.0, tuning::damping(0.8));
        self.scribble.step1(f64::from(self.scribble_on), dt, 9.0);
        self.step_record(dt);
    }

    /// Which error record to show, if any. Errors that keep the music away come first; trouble hearing it
    /// only matters while something plays; then "nothing playing".
    fn wanted_record(&mut self, dt: f64) -> Option<&'static str> {
        let playing = self.deck.is_playing();
        let has_track = self.has_track;
        self.silent_for = if playing && self.analyzer.silent { self.silent_for + dt } else { 0.0 };
        // Gone means the player itself went away; one that's still there and cleared its track is just quiet.
        let player = self.deck.media.has_player();
        if self.had_track && !has_track && !(self.had_player && player) {
            self.lost_track_at = self.t;
        }
        if has_track {
            self.had_player = player;
            self.lost_track_at = -1e9;
        }
        self.had_track = has_track;

        if demo() {
            return None;
        }
        // With built-in art only, the music plays on our own record rather than the track's cover.
        let music = if has_track && self.builtin_art { Some("playing") } else { None };
        if let Some(state) = trouble::forced() {
            return Some(state);
        }
        if let Some(t) = self.deck.media.trouble() {
            return Some(t.state());
        }
        if playing {
            if let Some(t) = self.audio.trouble() {
                return Some(t.state());
            }
            if self.audio.silence_may_mean_deaf() && self.silent_for > trouble::DEAF_SECONDS {
                return Some(crate::Trouble::Deaf.state());
            }
        }
        if !has_track {
            return Some(if self.t - self.lost_track_at < trouble::GONE_SECONDS { "gone" } else { "idle" });
        }
        music
    }

    /// Whether the error record has nothing to animate: "nothing playing", settled, no pointer over it.
    pub fn record_still(&self) -> bool {
        self.record.now == Some("idle") && self.hover_amount.x < 0.01 && self.record.progress(self.t) >= 1.0
    }

    fn step_record(&mut self, dt: f64) {
        if !self.record_still() {
            self.record_clock += dt;
        }
        let want = self.wanted_record(dt);
        if let Some(forced) = trouble::forced().filter(|_| want.is_some()) {
            // Shown from the first frame, with nothing to change from.
            self.record = RecordState { now: Some(forced), before: None, since: -1e9, before_since: -1e9 };
            return;
        }
        if want == self.record.now {
            self.pending = (want, self.t);
            return;
        }
        if self.pending.0 != want {
            self.pending = (want, self.t);
        }
        // A change waits for the one under way to finish, so a fade is never cut short.
        if self.t - self.pending.1 >= trouble::SETTLE_SECONDS && self.record.progress(self.t) >= 1.0 {
            self.record = RecordState { now: want, before: self.record.now, since: self.t, before_since: self.record.since };
        }
    }

    fn step_deck(&mut self, dt: f64) {
        let present = self.vinyl && self.dock.has_cabinet();
        self.deck_presence.step1(f64::from(present), dt, 29.0);
        self.deck_angle.step1(self.deck_angle_goal, dt, if self.dock == Dock::Compact { 29.0 } else { 9.0 });

        let playing = self.deck.is_playing();
        let duration = self.deck.duration();
        if playing {
            self.arm_parked = false;
        }
        let progress = if duration > 0.0 { self.deck.position() / duration } else { 0.0 };
        let groove = turntable::stylus(progress);
        // Where the arm is headed, and how high it sits once it's there.
        let (travel, settled) = if let Some(held) = self.arm_held {
            (held, 0.55)
        } else if self.dock.has_cabinet() && (!self.has_track || (self.arm_parked && !playing)) {
            (turntable::REST, 0.3) // parked on its rest
        } else {
            (groove, if playing { 0.0 } else { 1.0 }) // cued up while paused
        };
        // A cue lever's order: lift, then glide while raised, then set down within half a point of the groove.
        // A critically damped spring trails a steady glide by 2·speed/omega, so a short track's lag isn't a jump.
        let glide = if playing && duration > 0.0 { (turntable::GROOVE_OUTER - turntable::GROOVE_INNER) / duration } else { 0.0 };
        let away = self.arm_held.is_none() && (self.arm_travel.x - travel).abs() > 0.5 + 2.0 * glide / 7.0;
        let lift = if away { 1.0 } else { settled };
        if away && self.arm_lift.x < 0.85 {
            self.arm_travel.v = 0.0; // lift before swinging toward the next groove
        } else {
            self.arm_travel.step(travel, dt, if self.arm_held.is_none() { 7.0 } else { 30.0 }, 1.0);
        }
        self.knob.step1(self.output_level.unwrap_or(0.5), dt, 22.0);
        // Like a damped cue lever: the arm snaps up, then sinks slowly into the groove.
        let omega = if lift > self.arm_lift.x { 16.0 } else { 5.5 };
        self.arm_lift.step1(lift, dt, omega);
    }

    pub fn show_spotify_heart(&self) -> bool {
        self.spotify_heart && self.vinyl && self.deck.media.can_toggle_like()
    }

    pub fn show_spotify_button(&self) -> bool {
        self.spotify_button && self.vinyl && self.spotify_playing
    }

    /// The cabinet's front keys in reading order: optional keys first, then Previous and Next.
    pub fn deck_keys(&self) -> KeyRow {
        let mut extras = [DeckKey::Spotify; turntable::MAX_KEYS - 2];
        let mut n = 0;
        for (shown, key) in [(self.show_spotify_button(), DeckKey::Spotify), (self.show_spotify_heart(), DeckKey::Heart)] {
            if shown {
                extras[n] = key;
                n += 1;
            }
        }
        KeyRow::new(&extras[..n])
    }

    /// Reads the flags the frame depends on. Call after any change to `flags`.
    pub fn apply_style_flags(&mut self) {
        self.spotify_heart = self.flags.is_on(FeatureFlag::SPOTIFY_HEART);
        self.spotify_button = self.flags.is_on(FeatureFlag::SPOTIFY_BUTTON);
        self.scribble_on = self.flags.is_on(FeatureFlag::SCRIBBLE);
        self.builtin_art = self.flags.is_on(FeatureFlag::BUILTIN_TEXTURES);
        self.vinyl = self.flags.is_on(FeatureFlag::VINYL);
        self.picture_disc = self.vinyl && self.flags.is_on(FeatureFlag::PICTURE_DISC);
        if !self.vinyl {
            if self.dock.is_mounted() {
                self.dock = Dock::Free;
            }
            self.arm_held = None;
            self.pressed_deck_button = None;
        }
    }

    pub fn toggle_day_cycle(&mut self) {
        self.day_cycle_preview = !self.day_cycle_preview;
        self.last_light_update = -10.0;
    }
}
