//! Whatever Linux is playing, over MPRIS. Uses `playerctl`, which ships with Omarchy and most desktops,
//! rather than linking a D-Bus library.
//!
//! This file holds the parts that need no operating system: reading playerctl's output, choosing which
//! player to follow, and the playback state. `media.rs` runs playerctl and feeds it in.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use overlay_core::media::epoch_now;
use overlay_core::{MediaController, PlaybackClock, TrackInfo, Trouble};

use crate::process::run_detached;

/// One line from `playerctl --follow`, split on the unit separator.
#[derive(Clone, Debug, PartialEq)]
pub struct MprisUpdate {
    pub playing: bool,
    /// For `playerctl -p` and the D-Bus name, e.g. "firefox.instance_1_42".
    pub instance: String,
    /// Shown to people, e.g. "spotify".
    pub player: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
    pub position: f64,
    pub art_url: String,
}

pub const SEPARATOR: char = '\u{1F}';
const FIELDS: usize = 8;

impl MprisUpdate {
    /// The template handed to `playerctl --format`; `parse` reads its output.
    pub fn format() -> String {
        ["status", "playerInstance", "playerName", "xesam:title", "xesam:artist", "mpris:length", "position", "mpris:artUrl"]
            .iter()
            .map(|f| format!("{{{{{f}}}}}"))
            .collect::<Vec<_>>()
            .join(&SEPARATOR.to_string())
    }

    pub fn parse(line: &str) -> Option<MprisUpdate> {
        let f: Vec<&str> = line.split(SEPARATOR).collect();
        if f.len() != FIELDS {
            return None;
        }
        // playerctl reports lengths and positions in microseconds.
        let seconds = |s: &str| s.trim().parse::<f64>().unwrap_or(0.0) / 1_000_000.0;
        Some(MprisUpdate {
            playing: f[0] == "Playing",
            instance: f[1].into(),
            player: f[2].into(),
            title: f[3].into(),
            artist: f[4].into(),
            duration: seconds(f[5]),
            position: seconds(f[6]),
            art_url: f[7].into(),
        })
    }
}

/// Splits a growing byte stream into newline-terminated lines.
#[derive(Default)]
pub struct LineBuffer {
    buffer: Vec<u8>,
}

impl LineBuffer {
    pub fn push(&mut self, d: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(d);
        let mut lines = Vec::new();
        while let Some(nl) = self.buffer.iter().position(|&b| b == b'\n') {
            lines.push(String::from_utf8_lossy(&self.buffer[..nl]).into_owned());
            self.buffer.drain(..=nl);
        }
        lines
    }
}

/// Splits playerctl output into records of `fields` separator-joined fields. A title or artist may itself contain
/// a newline, so a line with too few fields is joined with the next. An empty line between records is None
/// (playerctl's sign that a player went away).
pub struct RecordFramer {
    pub fields: usize,
    lines: LineBuffer,
    partial: Option<String>,
}

impl Default for RecordFramer {
    fn default() -> Self {
        RecordFramer { fields: FIELDS, lines: LineBuffer::default(), partial: None }
    }
}

impl RecordFramer {
    pub fn push(&mut self, d: &[u8]) -> Vec<Option<String>> {
        let count = |s: &str| s.split(SEPARATOR).count();
        let mut out = Vec::new();
        for line in self.lines.push(d) {
            if let Some(p) = self.partial.take() {
                let joined = format!("{p}\n{line}");
                if count(&joined) >= self.fields {
                    out.push(Some(joined));
                } else {
                    self.partial = Some(joined);
                }
            } else if line.is_empty() {
                out.push(None);
            } else if count(&line) < self.fields {
                self.partial = Some(line);
            } else {
                out.push(Some(line));
            }
        }
        out
    }
}

/// Which of several MPRIS players the record follows: the one you hear. Stay on the current player while it plays;
/// otherwise take whichever most recently started playing; with nothing playing, keep the current one so it can resume.
#[derive(Default)]
pub struct PlayerSelection {
    players: HashMap<String, MprisUpdate>,
    pub current: Option<String>,
    /// When each player last started playing, as a running count.
    started_at: HashMap<String, u64>,
    /// When each player's position was reported, so a cached one can be carried forward on a switch.
    reported_at: HashMap<String, f64>,
    clock: u64,
    /// Every player that is running, with a track or without.
    present: HashSet<String>,
}

impl PlayerSelection {
    pub fn chosen(&self) -> Option<&MprisUpdate> {
        self.current.as_ref().and_then(|c| self.players.get(c))
    }

    /// Whether `instance` is still running (it may have no track).
    pub fn is_running(&self, instance: &str) -> bool {
        self.present.contains(instance)
    }

    /// When the chosen player last reported, in seconds since 1970.
    pub fn reported_at(&self, instance: &str) -> Option<f64> {
        self.reported_at.get(instance).copied()
    }

    /// One player changed. A player with no title (a stopped browser tab) doesn't count.
    pub fn update(&mut self, u: &MprisUpdate) {
        self.record(u);
        self.choose();
    }

    /// Every player there is right now, from `playerctl --all-players`; the ones missing have gone away.
    pub fn sync(&mut self, all: &[MprisUpdate]) {
        let present: HashSet<&str> = all.iter().map(|u| u.instance.as_str()).collect();
        self.players.retain(|k, _| present.contains(k.as_str()));
        self.present.retain(|k| present.contains(k.as_str()));
        for u in all {
            self.record(u);
        }
        self.choose();
    }

    fn record(&mut self, u: &MprisUpdate) {
        let was_playing = self.players.get(&u.instance).is_some_and(|p| p.playing);
        self.present.insert(u.instance.clone());
        if u.title.is_empty() {
            self.players.remove(&u.instance);
            self.reported_at.remove(&u.instance);
        } else {
            self.players.insert(u.instance.clone(), u.clone());
            self.reported_at.insert(u.instance.clone(), epoch_now());
        }
        if u.playing && !was_playing && !u.title.is_empty() {
            self.clock += 1;
            self.started_at.insert(u.instance.clone(), self.clock);
        }
    }

    fn choose(&mut self) {
        if let Some(c) = &self.current {
            if self.players.get(c).is_some_and(|p| p.playing) {
                return;
            }
        }
        let latest = self
            .players
            .values()
            .filter(|p| p.playing)
            .max_by_key(|p| self.started_at.get(&p.instance).copied().unwrap_or(0))
            .map(|p| p.instance.clone());
        if let Some(l) = latest {
            self.current = Some(l);
        } else if self.current.as_ref().is_none_or(|c| !self.players.contains_key(c)) {
            self.current = self.players.keys().min().cloned();
        }
    }
}

/// What `apply` wants done next.
#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    /// A cover to fetch, when the player pointed at a new one.
    pub fetch_art: Option<String>,
}

pub(crate) struct State {
    pub info: TrackInfo,
    pub app_name: Option<String>,
    pub clock: PlaybackClock,
    /// The player's `playerctl -p` name.
    pub instance: Option<String>,
    pub art_url: String,
    pub selection: PlayerSelection,
    pub syncing: bool,
}

/// The MPRIS player the record follows, and a remote control for it.
pub struct MprisMedia {
    pub(crate) state: RefCell<State>,
    /// None when playerctl isn't installed (or, in tests, when it must not run).
    pub(crate) playerctl: Option<PathBuf>,
    /// Looked for playerctl and it isn't installed (not set for the idle stand-in tests use).
    pub(crate) missing: std::cell::Cell<bool>,
}

impl MprisMedia {
    /// One that never runs playerctl: for tests, and the base `media.rs` builds on.
    pub fn idle() -> Rc<MprisMedia> {
        Rc::new(MprisMedia::with_playerctl(None))
    }

    pub(crate) fn with_playerctl(playerctl: Option<PathBuf>) -> MprisMedia {
        MprisMedia {
            state: RefCell::new(State {
                info: TrackInfo::nothing(),
                app_name: None,
                clock: PlaybackClock::new(),
                instance: None,
                art_url: String::new(),
                selection: PlayerSelection::default(),
                syncing: false,
            }),
            playerctl,
            missing: std::cell::Cell::new(false),
        }
    }

    /// False when playerctl isn't installed.
    pub fn available(&self) -> bool {
        self.playerctl.is_some()
    }

    /// None: the player went away.
    /// `at`: when the player reported `u.position` (seconds since 1970); now when None.
    pub fn apply(&self, u: Option<&MprisUpdate>, at: Option<f64>) -> Applied {
        let mut s = self.state.borrow_mut();
        let Some(u) = u.filter(|u| !u.title.is_empty()) else {
            // A player that's still running only went quiet: keep its name, so the record says nothing is
            // playing rather than that the player has gone.
            let stays = s.instance.as_ref().is_some_and(|i| s.selection.is_running(i));
            s.info = TrackInfo::nothing();
            s.clock = PlaybackClock::new();
            s.instance = None;
            if !stays {
                s.app_name = None;
            }
            s.art_url.clear();
            return Applied { fetch_art: None };
        };
        s.instance = Some(u.instance.clone());
        s.app_name = if u.player.is_empty() {
            None
        } else {
            let mut cs = u.player.chars();
            cs.next().map(|f| f.to_uppercase().collect::<String>() + cs.as_str())
        };
        s.clock.playing = u.playing;
        s.clock.duration = u.duration;
        s.clock.report(u.position, at);

        s.info.title = u.title.clone();
        s.info.artist = u.artist.clone();
        let mut fetch_art = None;
        if u.art_url != s.art_url {
            s.art_url = u.art_url.clone();
            s.info.artwork = None;
            if !u.art_url.is_empty() {
                fetch_art = Some(u.art_url.clone());
            }
        }
        Applied { fetch_art }
    }

    /// A cover came back. Ignored when the player has moved on to another one since.
    pub fn set_artwork(&self, url: &str, data: Vec<u8>) -> bool {
        let mut s = self.state.borrow_mut();
        if data.is_empty() || s.art_url != url {
            return false;
        }
        s.info.artwork = Some(overlay_core::Artwork::new(data));
        true
    }

    pub(crate) fn command(&self, args: &[&str]) {
        let Some(exe) = &self.playerctl else { return };
        let instance = self.state.borrow().instance.clone();
        let mut full: Vec<String> = instance.map(|i| vec!["-p".into(), i]).unwrap_or_default();
        full.extend(args.iter().map(|a| a.to_string()));
        run_detached(exe, &full);
    }
}

impl MediaController for MprisMedia {
    fn info(&self) -> TrackInfo {
        self.state.borrow().info.clone()
    }

    fn trouble(&self) -> Option<Trouble> {
        self.missing.get().then_some(Trouble::NoPlayerctl)
    }
    fn app_name(&self) -> Option<String> {
        self.state.borrow().app_name.clone()
    }
    fn is_playing(&self) -> bool {
        self.state.borrow().clock.playing
    }
    fn duration(&self) -> f64 {
        self.state.borrow().clock.duration
    }
    fn elapsed(&self) -> f64 {
        self.state.borrow().clock.elapsed()
    }

    fn toggle(&self) {
        {
            let mut s = self.state.borrow_mut();
            s.clock.rebase();
            s.clock.playing = !s.clock.playing;
        }
        self.command(&["play-pause"]);
    }

    fn next(&self) {
        self.command(&["next"]);
    }

    fn previous(&self) {
        self.command(&["previous"]);
    }

    fn seek(&self, seconds: f64) {
        let target = {
            let mut s = self.state.borrow_mut();
            let t = s.clock.clamp_seek(seconds);
            s.clock.report(t, None);
            t
        };
        self.command(&["position", &format!("{target:.3}")]);
    }

    fn show_app(&self) {
        let Some(instance) = self.state.borrow().instance.clone() else { return };
        let Some(dbus) = crate::process::which("dbus-send") else { return };
        run_detached(
            &dbus,
            &[
                "--session".to_string(),
                "--type=method_call".to_string(),
                format!("--dest=org.mpris.MediaPlayer2.{instance}"),
                "/org/mpris/MediaPlayer2".to_string(),
                "org.mpris.MediaPlayer2.Raise".to_string(),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(fields: [&str; 8]) -> String {
        fields.join(&SEPARATOR.to_string())
    }

    fn u(instance: &str, playing: bool, title: &str) -> MprisUpdate {
        MprisUpdate {
            playing,
            instance: instance.into(),
            player: instance.into(),
            title: title.into(),
            artist: String::new(),
            duration: 100.0,
            position: 0.0,
            art_url: String::new(),
        }
    }

    #[test]
    fn parses_a_playerctl_line() {
        let l = line(["Playing", "spotify", "spotify", "Song", "Band", "215000000", "61500000", "https://i.scdn.co/x"]);
        let parsed = MprisUpdate::parse(&l).unwrap();
        assert_eq!(
            parsed,
            MprisUpdate {
                playing: true,
                instance: "spotify".into(),
                player: "spotify".into(),
                title: "Song".into(),
                artist: "Band".into(),
                duration: 215.0,
                position: 61.5,
                art_url: "https://i.scdn.co/x".into(),
            }
        );
        assert!(MprisUpdate::parse("garbage").is_none());
    }

    #[test]
    fn format_has_eight_fields() {
        let f = MprisUpdate::format();
        assert_eq!(f.split(SEPARATOR).count(), 8);
        assert!(f.starts_with("{{status}}") && f.ends_with("{{mpris:artUrl}}"));
    }

    #[test]
    fn player_going_away_clears_the_track() {
        let m = MprisMedia::idle();
        let clip = MprisUpdate::parse(&line(["Paused", "mpv", "mpv", "Clip", "", "10000000", "0", ""]));
        m.apply(clip.as_ref(), None);
        assert_eq!(m.info().title, "Clip");
        assert_eq!(m.app_name().as_deref(), Some("Mpv"));
        assert!(!m.is_playing());
        m.apply(None, None);
        assert_eq!(m.info().title, TrackInfo::nothing().title);
        assert!(!m.has_track());
    }

    #[test]
    fn player_leaving_resets_the_clock() {
        let m = MprisMedia::idle();
        let mut x = u("x", true, "T");
        x.duration = 90.0;
        x.position = 42.0;
        m.apply(Some(&x), None);
        assert!(m.elapsed() >= 42.0);
        m.apply(None, None);
        assert!(m.duration() == 0.0 && m.elapsed() == 0.0 && !m.is_playing());
    }

    #[test]
    fn a_new_cover_asks_for_a_fetch_once() {
        let m = MprisMedia::idle();
        let mut x = u("x", true, "T");
        x.art_url = "https://example.test/a.jpg".into();
        assert_eq!(m.apply(Some(&x), None).fetch_art.as_deref(), Some("https://example.test/a.jpg"));
        assert_eq!(m.apply(Some(&x), None).fetch_art, None);
        assert!(m.set_artwork("https://example.test/a.jpg", vec![1, 2, 3]));
        assert!(m.info().artwork.is_some());
        // A slow cover for the previous track is dropped.
        x.art_url = "https://example.test/b.jpg".into();
        m.apply(Some(&x), None);
        assert!(m.info().artwork.is_none());
        assert!(!m.set_artwork("https://example.test/a.jpg", vec![1]));
    }

    #[test]
    fn follows_the_player_you_hear() {
        // What the dev machine had: Spotify paused, an episode playing in mpv.
        let mut s = PlayerSelection::default();
        s.sync(&[u("spotify", false, "Track"), u("tsukimi.mpv", true, "Track"), u("chromium.instance1", false, "")]);
        assert_eq!(s.current.as_deref(), Some("tsukimi.mpv"));
    }

    #[test]
    fn stays_while_playing_then_moves_to_the_newest() {
        let mut s = PlayerSelection::default();
        s.update(&u("spotify", true, "Track"));
        s.update(&u("mpv", false, "Track"));
        assert_eq!(s.current.as_deref(), Some("spotify"));
        s.update(&u("mpv", true, "Track")); // both playing: keep the one we were on
        assert_eq!(s.current.as_deref(), Some("spotify"));
        s.update(&u("spotify", false, "Track")); // paused: the one still playing takes over
        assert_eq!(s.current.as_deref(), Some("mpv"));
    }

    #[test]
    fn keeps_a_paused_player_when_nothing_plays() {
        let mut s = PlayerSelection::default();
        s.update(&u("spotify", true, "Track"));
        s.update(&u("mpv", false, "Track"));
        s.update(&u("spotify", false, "Track"));
        assert_eq!(s.current.as_deref(), Some("spotify")); // so play resumes the same thing
    }

    #[test]
    fn drops_players_that_quit() {
        let mut s = PlayerSelection::default();
        s.sync(&[u("spotify", false, "Track"), u("mpv", true, "Track")]);
        s.sync(&[u("spotify", false, "Track")]);
        assert_eq!(s.current.as_deref(), Some("spotify"));
        s.sync(&[]);
        assert!(s.current.is_none() && s.chosen().is_none());
    }

    #[test]
    fn joins_a_title_with_a_newline() {
        let mut f = RecordFramer::default();
        let record = line(["Playing", "spotify", "spotify", "Two\nLines", "Band", "1", "0", ""]);
        let out = f.push(format!("{record}\n").as_bytes());
        assert_eq!(out.len(), 1);
        let rec = out[0].as_deref().unwrap();
        assert!(rec.contains("Two\nLines"));
        assert_eq!(MprisUpdate::parse(rec).unwrap().title, "Two\nLines");
    }

    #[test]
    fn empty_line_means_a_player_left() {
        let mut f = RecordFramer::default();
        let record = line(["Paused", "mpv", "mpv", "Clip", "", "1", "0", ""]);
        let out = f.push(format!("{record}\n\n").as_bytes());
        assert_eq!(out.iter().map(|o| o.is_none()).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn records_split_across_reads() {
        let mut f = RecordFramer::default();
        let record = line(["Playing", "a", "a", "T", "", "1", "0", ""]);
        let bytes = format!("{record}\n").into_bytes();
        let (a, b) = bytes.split_at(10);
        assert!(f.push(a).is_empty());
        assert_eq!(f.push(b).len(), 1);
    }
}
