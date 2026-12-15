//! What keeps the record from showing the music, and which error record it shows instead.
//!
//! Adapters report what they know (`MediaController::trouble`, `AudioSource::trouble`); the model adds
//! what only it can see (silence while a track plays, nothing playing) and settles on one state at a time
//! (`Model::record`). The presentation layer draws that state as an error record (`scene::dream`).

/// Something an adapter found wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trouble {
    /// The Now Playing bridge library isn't in the app, or wouldn't start.
    NoBridge,
    /// The Now Playing bridge stopped and is being started again.
    Reconnecting,
    /// The system won't let the app hear what it plays (macOS: System Audio Recording is off).
    Deaf,
    /// Listening to the system's audio failed.
    TapFailed,
    /// There is no output device to listen to.
    NoOutput,
    /// Anything else.
    Unknown,
}

impl Trouble {
    /// The error record's state (`docs/error-textures`: `STATES`).
    pub fn state(self) -> &'static str {
        match self {
            Trouble::NoBridge => "bridge",
            Trouble::Reconnecting => "restart",
            Trouble::Deaf => "deaf",
            Trouble::TapFailed => "tap",
            Trouble::NoOutput => "nooutput",
            Trouble::Unknown => "unknown",
        }
    }
}

/// How long the record says the player went away before it settles on "nothing playing".
pub const GONE_SECONDS: f64 = 8.0;

/// How long a state must hold before the record changes to it, so a player skipping between tracks (no
/// title for a moment) doesn't flash the "nothing playing" record.
pub const SETTLE_SECONDS: f64 = 0.8;

/// How long the record takes to change from one state to the next.
pub const CHANGE_SECONDS: f64 = 1.1;

/// Seconds of exact silence while a track plays before a source that can be denied counts as deaf.
pub const DEAF_SECONDS: f64 = 6.0;

/// The error record the model settled on: what it shows, what it showed before, and since when (model time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordState {
    /// The state shown, or None for the music itself.
    pub now: Option<&'static str>,
    pub before: Option<&'static str>,
    pub since: f64,
    /// When `before` started showing: with `since`, names each showing, so each can keep its own look.
    pub before_since: f64,
}

impl RecordState {
    pub const MUSIC: RecordState = RecordState { now: None, before: None, since: -1e9, before_since: -1e9 };

    /// How far the change from `before` to `now` has got at model time `t`, 0...1.
    pub fn progress(&self, t: f64) -> f64 {
        crate::math::smoothstep(0.0, 1.0, (t - self.since) / CHANGE_SECONDS)
    }
}

/// MO_TROUBLE=<state> shows that error record whatever is happening (for screenshots and checking each one).
pub fn forced() -> Option<&'static str> {
    use std::sync::OnceLock;
    static FORCED: OnceLock<Option<&'static str>> = OnceLock::new();
    *FORCED.get_or_init(|| {
        let v = std::env::var("MO_TROUBLE").ok()?;
        const ALL: [&str; 12] = ["idle", "nocover", "bridge", "restart", "deaf", "tap", "nooutput", "novolume", "gone", "playerctl", "platform", "unknown"];
        ALL.into_iter().find(|s| *s == v)
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;
    use crate::{AudioSource, FeatureFlag, MediaController, Model, TrackInfo, Vector};

    #[derive(Default)]
    struct Player {
        track: RefCell<Option<TrackInfo>>,
        playing: Cell<bool>,
        trouble: Cell<Option<Trouble>>,
        app: RefCell<Option<String>>,
    }

    impl MediaController for Player {
        fn info(&self) -> TrackInfo {
            self.track.borrow().clone().unwrap_or_else(TrackInfo::nothing)
        }
        fn app_name(&self) -> Option<String> {
            self.app.borrow().clone()
        }
        fn is_playing(&self) -> bool {
            self.playing.get()
        }
        fn duration(&self) -> f64 {
            200.0
        }
        fn elapsed(&self) -> f64 {
            10.0
        }
        fn toggle(&self) {}
        fn next(&self) {}
        fn previous(&self) {}
        fn seek(&self, _: f64) {}
        fn show_app(&self) {}
        fn trouble(&self) -> Option<Trouble> {
            self.trouble.get()
        }
    }

    /// Plays a steady tone unless it's deaf.
    #[derive(Default)]
    struct Ears {
        deaf: Cell<bool>,
        trouble: Cell<Option<Trouble>>,
    }

    impl AudioSource for Ears {
        fn sample_rate(&self) -> f64 {
            48_000.0
        }
        fn latest_samples(&self, dst: &mut [f32]) {
            let v = if self.deaf.get() { 0.0 } else { 0.1 };
            dst.fill(v);
        }
        fn trouble(&self) -> Option<Trouble> {
            self.trouble.get()
        }
        fn silence_may_mean_deaf(&self) -> bool {
            true
        }
    }

    fn run(m: &mut Model, seconds: f64) {
        for _ in 0..(seconds * 60.0) as usize {
            m.tick(1.0 / 60.0, Vector::ZERO, None, None);
        }
    }

    fn setup() -> (Rc<Player>, Rc<Ears>, Model) {
        let (p, e) = (Rc::new(Player::default()), Rc::new(Ears::default()));
        let m = Model::new(p.clone(), e.clone());
        (p, e, m)
    }

    #[test]
    fn the_record_follows_what_is_wrong() {
        let (p, e, mut m) = setup();
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("idle"), "nothing playing");

        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", None));
        p.playing.set(true);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, None, "music, so the record shows it");
        assert_eq!(m.record.before, Some("idle"));

        e.trouble.set(Some(Trouble::TapFailed));
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("tap"));
        p.playing.set(false);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, None, "trouble hearing only matters while something plays");
        e.trouble.set(None);

        p.playing.set(true);
        e.deaf.set(true);
        run(&mut m, DEAF_SECONDS + 2.0);
        assert_eq!(m.record.now, Some("deaf"), "exact silence while playing");
        e.deaf.set(false);

        p.trouble.set(Some(Trouble::NoBridge));
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("bridge"), "the media's own trouble comes first");
        p.trouble.set(None);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, None);

        *p.track.borrow_mut() = None;
        p.playing.set(false);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("gone"), "the player went away mid-song");
        run(&mut m, GONE_SECONDS);
        assert_eq!(m.record.now, Some("idle"), "and then it's just quiet");
    }

    #[test]
    fn a_blip_between_tracks_changes_nothing() {
        let (p, _, mut m) = setup();
        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", None));
        p.playing.set(true);
        run(&mut m, 2.0);
        *p.track.borrow_mut() = None;
        run(&mut m, SETTLE_SECONDS * 0.5);
        *p.track.borrow_mut() = Some(TrackInfo::new("Next", "Band", None));
        run(&mut m, 2.0);
        assert_eq!(m.record.now, None);
        assert_eq!(m.record.before, None, "it never changed");
    }

    #[test]
    fn a_player_that_stays_is_quiet_not_gone() {
        let (p, _, mut m) = setup();
        *p.app.borrow_mut() = Some("Music".into());
        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", None));
        run(&mut m, 2.0);
        *p.track.borrow_mut() = None;
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("idle"));
    }

    #[test]
    fn a_change_waits_for_the_one_under_way() {
        let (p, e, mut m) = setup();
        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", None));
        p.playing.set(true);
        run(&mut m, 3.0);
        e.trouble.set(Some(Trouble::TapFailed));
        run(&mut m, SETTLE_SECONDS + 0.05);
        assert_eq!(m.record.now, Some("tap"));
        let started = m.record.since;
        p.trouble.set(Some(Trouble::NoBridge));
        run(&mut m, SETTLE_SECONDS + 0.05);
        assert_eq!(m.record.now, Some("tap"), "the fade to tap isn't done yet");
        run(&mut m, CHANGE_SECONDS);
        assert_eq!(m.record.now, Some("bridge"));
        assert!(m.record.since >= started + CHANGE_SECONDS - 0.02, "it started once the first one finished");
    }

    #[test]
    fn legacy_error_record_preferences_cannot_suppress_errors() {
        use crate::{FeatureFlags, MemoryPreferences, PlatformKind, PreferenceStore};
        let (p, _, mut m) = setup();
        let store = Rc::new(MemoryPreferences::new());
        store.set("flag.errorRecords", Some(false));
        let env = [("MO_FLAG_errorRecords".into(), "0".into())].into();
        m.flags = Rc::new(FeatureFlags::with(store, PlatformKind::CURRENT, FeatureFlag::ALL.to_vec(), &env));
        m.apply_style_flags();
        p.trouble.set(Some(Trouble::NoBridge));
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("bridge"));
    }

    #[test]
    fn built_in_art_plays_the_music_on_our_own_record() {
        let (p, e, mut m) = setup();
        m.flags.set(FeatureFlag::BUILTIN_TEXTURES, true);
        m.apply_style_flags();
        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", None));
        p.playing.set(true);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("playing"));
        e.trouble.set(Some(Trouble::TapFailed));
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("tap"), "errors still come first");
        e.trouble.set(None);
        run(&mut m, 2.0);
        assert_eq!(m.record.now, Some("playing"), "music returns when the error clears");
        m.flags.set(FeatureFlag::BUILTIN_TEXTURES, false);
        m.apply_style_flags();
        run(&mut m, 2.0);
        assert_eq!(m.record.now, None, "off, the cover is back");
    }

    #[test]
    fn built_in_art_keeps_the_cover_off_everything() {
        let (p, _, mut m) = setup();
        *p.track.borrow_mut() = Some(TrackInfo::new("Song", "Band", Some(crate::Artwork::new(vec![1, 2, 3]))));
        run(&mut m, 0.1);
        assert!(m.info.artwork.is_some());
        m.flags.set(FeatureFlag::BUILTIN_TEXTURES, true);
        m.apply_style_flags();
        run(&mut m, 0.1);
        assert!(m.info.artwork.is_none(), "the menu bar record and the tab draw from this too");
        assert_eq!(m.info.title, "Song", "only the cover goes");
        m.flags.set(FeatureFlag::BUILTIN_TEXTURES, false);
        m.apply_style_flags();
        run(&mut m, 0.1);
        assert!(m.info.artwork.is_some(), "off, the cover is back");
    }

    #[test]
    fn only_steady_playback_can_delegate_disc_rotation() {
        let (p, _, mut m) = setup();
        p.playing.set(true);
        run(&mut m, 0.1);
        assert!(!m.deck.steady_spin());
        run(&mut m, 5.);
        assert!(m.deck.steady_spin());
        let angle = m.deck.angle();
        m.deck.grab();
        m.deck.turn(-0.4);
        run(&mut m, 0.5);
        assert!(!m.deck.steady_spin());
        assert_eq!(m.disc_angle, angle - 0.4);
        m.deck.release();
        assert!(!m.deck.steady_spin());
        run(&mut m, 5.);
        assert!(m.deck.steady_spin());
        p.playing.set(false);
        assert!(!m.deck.steady_spin());
        let before = m.deck.angle();
        run(&mut m, 0.1);
        assert!(m.deck.angle() > before);
    }

    #[test]
    fn the_idle_record_holds_still() {
        let (_, _, mut m) = setup();
        run(&mut m, 4.0);
        let c = m.record_clock;
        run(&mut m, 1.0);
        assert_eq!(m.record_clock, c, "nothing to animate while nothing plays and no one looks");
    }
}
