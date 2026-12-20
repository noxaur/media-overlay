//! Spotify links from browser drags, native Spotify URIs and selected IDs.
use std::cell::Cell;
use std::process::Command;
use std::sync::{Arc, Weak};

/// A newer drop invalidates any outstanding lookup before it can change playback.
#[derive(Default)]
pub struct LatestDrop(Cell<Arc<()>>);

impl LatestDrop {
    pub fn begin(&self) -> Weak<()> {
        let active = Arc::new(());
        let pending = Arc::downgrade(&active);
        self.0.set(active);
        pending
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SpotifyDrop {
    kind: Option<&'static str>,
    id: String,
}

impl SpotifyDrop {
    pub fn parse(text: &str) -> Option<Self> {
        text.lines().map(str::trim).find_map(Self::parse_line)
    }

    fn parse_line(line: &str) -> Option<Self> {
        // Playback is explicit. Web hints (autoplay_ok, si, etc.) never belong in the ID.
        let base = line.split(['?', '#']).next()?;
        let (kind, id) = if let Some(uri) = base.strip_prefix("spotify:") {
            let (kind, id) = uri.split_once(':')?;
            (Some(kind), id)
        } else if let Some(url) = base.strip_prefix("https://").or_else(|| base.strip_prefix("http://")) {
            let (host, path) = url.split_once('/')?;
            if !host.eq_ignore_ascii_case("open.spotify.com") {
                return None;
            }
            let mut parts = path.trim_end_matches('/').split('/').peekable();
            if parts.peek()?.starts_with("intl-") {
                parts.next();
            }
            if parts.peek() == Some(&"embed") {
                parts.next();
            }
            let pair = (Some(parts.next()?), parts.next()?);
            if parts.next().is_some() {
                return None;
            }
            pair
        } else {
            (None, base)
        };
        let kind = match kind {
            Some("track") => Some("track"),
            Some("artist") => Some("artist"),
            None => None,
            _ => return None,
        };
        (id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then(|| Self { kind, id: id.into() })
    }

    /// Run off the UI thread. Only bare IDs need a lookup, and only the ID leaves the device.
    pub fn resolve(&self) -> Option<String> {
        self.resolve_with(|kind, id| {
            let url = format!("https://open.spotify.com/oembed?url=https://open.spotify.com/{kind}/{id}");
            let response = Command::new("curl")
                .args(["-q", "-s", "--max-time", "4", "-o", "/dev/null", "-w", "%{http_code}", &url])
                .output().ok()?;
            match response.stdout.as_slice() {
                b"200" => Some(true),
                b"404" => Some(false),
                _ => None,
            }
        })
    }

    fn resolve_with(&self, exists: impl Fn(&str, &str) -> Option<bool>) -> Option<String> {
        let kind = match self.kind {
            Some(kind) => kind,
            None if exists("track", &self.id).unwrap_or(true) => "track",
            None if exists("artist", &self.id)? => "artist",
            None => return None,
        };
        Some(format!("spotify:{kind}:{}", self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_drop_supersedes_pending_lookup() {
        let drops = LatestDrop::default();
        let slow = drops.begin();
        let current = drops.begin();
        assert!(slow.upgrade().is_none());
        assert!(current.upgrade().is_some());
        drop(drops);
        assert!(current.upgrade().is_none());
    }

    #[test]
    fn links_play_without_lookup() {
        for id in ["7821Yoget43Yx9vonX8DDE", "46ksjcxTeB1jAjCFZDSKDK", "2c1SNBziGYKhcTM5067F18", "5mk7W7T94UaUBMCJb9T5Dp"] {
            let link = format!("https://open.spotify.com/track/{id}?autoplay_ok=1");
            assert_eq!(SpotifyDrop::parse(&link).unwrap().resolve().unwrap(), format!("spotify:track:{id}"));
        }
        for link in [
            "https://open.spotify.com/artist/1VfZ7ea6UA8spw6YSbNGYM",
            "# drag\r\nhttps://open.spotify.com/intl-no/embed/artist/1VfZ7ea6UA8spw6YSbNGYM/?si=x&autoplay=1#abc\r\n",
            "spotify:artist:1VfZ7ea6UA8spw6YSbNGYM",
        ] {
            assert_eq!(SpotifyDrop::parse(link).unwrap().resolve().unwrap(), "spotify:artist:1VfZ7ea6UA8spw6YSbNGYM");
        }
    }

    #[test]
    fn bare_ids_use_metadata_and_fall_back_to_track_offline() {
        let item = SpotifyDrop::parse(" 1VfZ7ea6UA8spw6YSbNGYM ").unwrap();
        assert_eq!(item.resolve_with(|kind, _| Some(kind == "artist")).unwrap(), "spotify:artist:1VfZ7ea6UA8spw6YSbNGYM");
        assert_eq!(item.resolve_with(|_, _| Some(false)), None);
        assert_eq!(item.resolve_with(|_, _| None).unwrap(), "spotify:track:1VfZ7ea6UA8spw6YSbNGYM");
    }

    #[test]
    fn rejects_unrelated_or_malformed_drops() {
        for text in [
            "https://open.spotify.com.example.com/track/7821Yoget43Yx9vonX8DDE",
            "https://open.spotify.com/track/7821Yoget43Yx9vonX8DDE/extra",
            "spotify:track:short", "spotify:artist:7821Yoget43Yx9vonX8DD!", "file:///tmp/music",
        ] {
            assert!(SpotifyDrop::parse(text).is_none());
        }
    }
}
