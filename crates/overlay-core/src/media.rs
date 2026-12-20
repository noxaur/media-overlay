use std::any::Any;
use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970, like `Date().timeIntervalSince1970`.
pub fn epoch_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// One shared cover, first encoded and then owned by the presentation layer.
pub struct Artwork {
    encoded: Cell<Vec<u8>>,
    decoded: OnceCell<Box<dyn Any>>,
}

impl Artwork {
    pub fn new(data: Vec<u8>) -> Rc<Artwork> {
        Rc::new(Artwork { encoded: Cell::new(data), decoded: OnceCell::new() })
    }

    /// Release the encoded allocation on first use. The renderer uses one result
    /// type for the artwork's lifetime, including a cached failure for bad bytes.
    pub fn decode_once<T: 'static>(&self, decode: impl FnOnce(&[u8]) -> T) -> &T {
        self.decoded.get_or_init(|| Box::new(decode(&self.encoded.take())))
            .downcast_ref().expect("artwork decoded with inconsistent types")
    }
}

impl std::fmt::Debug for Artwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Artwork").field("decoded", &self.decoded.get().is_some()).finish()
    }
}

#[derive(Clone, Debug)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub artwork: Option<Rc<Artwork>>,
}

pub const NOTHING_PLAYING: &str = "Nothing playing";

impl TrackInfo {
    pub fn new(title: impl Into<String>, artist: impl Into<String>, artwork: Option<Rc<Artwork>>) -> TrackInfo {
        TrackInfo { title: title.into(), artist: artist.into(), artwork }
    }

    pub fn nothing() -> TrackInfo {
        TrackInfo::new(NOTHING_PLAYING, "", None)
    }

    /// Reuse unchanged metadata while following cover replacements by identity.
    pub fn refresh(&mut self, latest: &TrackInfo, builtin_art: bool) {
        if self.title != latest.title {
            self.title.clone_from(&latest.title);
        }
        if self.artist != latest.artist {
            self.artist.clone_from(&latest.artist);
        }
        let cover = if builtin_art { None } else { latest.artwork.as_ref() };
        if self.artwork.as_ref().map(Rc::as_ptr) != cover.map(Rc::as_ptr) {
            self.artwork = cover.cloned();
        }
    }

    /// Same title, artist and cover (the same cover object, not just equal bytes).
    pub fn same_as(&self, o: &TrackInfo) -> bool {
        self.title == o.title
            && self.artist == o.artist
            && match (&self.artwork, &o.artwork) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                _ => false,
            }
    }
}

/// Whatever the computer is playing, and a remote control for it.
/// macOS: the system Now Playing service. Linux: MPRIS.
pub trait MediaController {
    fn info(&self) -> TrackInfo;
    /// Called every frame. Adapters with a cached track can borrow it for the comparison.
    fn refresh_info(&self, current: &mut TrackInfo, builtin_art: bool) {
        let mut latest = self.info();
        if builtin_art {
            latest.artwork = None;
        }
        if !current.same_as(&latest) {
            *current = latest;
        }
    }
    /// The player's name, when known ("Spotify", "Firefox").
    fn app_name(&self) -> Option<String>;
    fn is_playing(&self) -> bool;
    fn duration(&self) -> f64;
    /// Current position in seconds, extrapolated between updates.
    fn elapsed(&self) -> f64;

    fn toggle(&self);
    fn next(&self);
    fn previous(&self);
    fn seek(&self, seconds: f64);
    /// Called only when the user turns on the heart in Settings.
    fn request_like_access(&self) {}
    /// Whether the current player can toggle the track in its library.
    fn can_toggle_like(&self) -> bool {
        false
    }
    fn toggle_like(&self) {}
    /// Target Spotify even when another player owns the transport controls.
    fn play_spotify(&self, _item: crate::spotify::SpotifyDrop) {}
    /// Bring the player to the front.
    fn show_app(&self);
    /// Whether the current player is Spotify. Called every frame.
    fn is_spotify(&self) -> bool {
        self.app_name().is_some_and(|name| name.eq_ignore_ascii_case("spotify"))
    }

    /// Called every frame: adapters override it when they can answer without copying the track.
    fn has_track(&self) -> bool {
        self.info().title != NOTHING_PLAYING
    }

    /// Whether a player is running, even one with nothing to show.
    fn has_player(&self) -> bool {
        self.app_name().is_some()
    }

    /// What is wrong with getting at the music right now, when the adapter knows.
    fn trouble(&self) -> Option<crate::Trouble> {
        None
    }
}

/// Playback position between updates from the player: the last reported position plus time since, at the playback rate.
#[derive(Clone, Copy, Debug)]
pub struct PlaybackClock {
    pub playing: bool,
    pub duration: f64,
    base: f64,
    stamp: f64,
    rate: f64,
}

impl Default for PlaybackClock {
    fn default() -> Self {
        PlaybackClock { playing: false, duration: 0.0, base: 0.0, stamp: epoch_now(), rate: 1.0 }
    }
}

impl PlaybackClock {
    pub fn new() -> PlaybackClock {
        PlaybackClock::default()
    }

    /// Playback speed; anything not positive counts as normal speed.
    pub fn set_rate(&mut self, rate: f64) {
        self.rate = if rate > 0.0 { rate } else { 1.0 };
    }

    pub fn elapsed(&self) -> f64 {
        let mut e = self.base;
        if self.playing {
            e += (epoch_now() - self.stamp) * self.rate;
        }
        if self.duration > 0.0 {
            e.max(0.0).min(self.duration)
        } else {
            e.max(0.0)
        }
    }

    /// The player reported `position` as of `time` (now when None).
    pub fn report(&mut self, position: f64, time: Option<f64>) {
        self.base = position;
        self.stamp = time.unwrap_or_else(epoch_now);
    }

    /// Freeze the extrapolated position as the new base, e.g. before toggling play.
    pub fn rebase(&mut self) {
        let e = self.elapsed();
        self.report(e, None);
    }

    /// Clamp a seek target to the track.
    pub fn clamp_seek(&self, seconds: f64) -> f64 {
        if self.duration > 0.0 {
            seconds.max(0.0).min((self.duration - 0.5).max(0.0))
        } else {
            seconds.max(0.0)
        }
    }
}

/// No player: used when the platform has no media service, and for rendering the app icon.
#[derive(Default)]
pub struct NullMedia;

impl MediaController for NullMedia {
    fn info(&self) -> TrackInfo {
        TrackInfo::nothing()
    }
    fn app_name(&self) -> Option<String> {
        None
    }
    fn is_playing(&self) -> bool {
        false
    }
    fn duration(&self) -> f64 {
        0.0
    }
    fn elapsed(&self) -> f64 {
        0.0
    }
    fn toggle(&self) {}
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, _seconds: f64) {}
    fn show_app(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_releases_encoded_storage_and_remembers_failure() {
        let art = Artwork::new(vec![42; 1024]);
        let other = art.clone();
        assert_eq!(art.decode_once(|bytes| {
            assert_eq!(bytes.len(), 1024);
            None::<u8>
        }), &None);
        assert_eq!(art.encoded.take().capacity(), 0);
        assert_eq!(other.decode_once::<Option<u8>>(|_| panic!("decoded twice")), &None);
    }

    #[test]
    fn refresh_tracks_cover_identity_and_builtin_art_switches() {
        let mut source = TrackInfo::new("Song", "Band", Some(Artwork::new(vec![1])));
        let mut current = TrackInfo::nothing();
        current.refresh(&source, false);
        assert!(current.same_as(&source));
        source.artwork = Some(Artwork::new(vec![1]));
        assert!(!current.same_as(&source));
        current.refresh(&source, false);
        assert!(current.same_as(&source));
        source.artist = "Guest".into();
        current.refresh(&source, true);
        assert!(current.same_as(&TrackInfo::new("Song", "Guest", None)));
        current.refresh(&source, false);
        assert!(current.same_as(&source));
        NullMedia.refresh_info(&mut current, false);
        assert!(current.same_as(&TrackInfo::nothing()));
    }
}
