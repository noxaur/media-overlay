//! Spotify Web API library controls. Only a deliberate click starts network or browser work.
mod auth;

use overlay_core::media::LikeState;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ureq::Agent;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Default)]
pub struct Library {
    last: Arc<Mutex<Option<Action>>>,
}

struct Action {
    title: String,
    artist: String,
    state: LikeState,
}

impl Library {
    pub fn state(&self, title: &str, artist: &str) -> LikeState {
        let last = self.last.lock().unwrap();
        last.as_ref()
            .filter(|a| a.title == title && a.artist == artist)
            .map_or(LikeState::Ready, |a| a.state)
    }

    pub fn toggle(&self, title: &str, artist: &str) {
        let mut last = self.last.lock().unwrap();
        if last.as_ref().is_some_and(|a| a.state == LikeState::Pending) {
            return;
        }
        let (title, artist) = (title.to_owned(), artist.to_owned());
        *last = Some(Action {
            title: title.clone(),
            artist: artist.clone(),
            state: LikeState::Pending,
        });
        let action = self.last.clone();
        std::thread::spawn(move || {
            let http = Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(15)))
                .max_redirects(0)
                .build()
                .new_agent();
            let result = auth::access_token(&http)
                .and_then(|token| toggle_track(&http, "https://api.spotify.com/v1/me", &token, &title, &artist));
            let state = match result {
                Ok(true) => LikeState::Saved,
                Ok(false) => LikeState::Removed,
                Err(e) => {
                    eprintln!("Spotify library: {e}");
                    LikeState::Failed
                }
            };
            if let Some(a) = action.lock().unwrap().as_mut() {
                a.state = state;
            }
        });
    }
}

fn track_uri<'a>(item: &'a Value, title: &str, artist: &str) -> Result<&'a str> {
    let artists = item["artists"].as_array().ok_or("No Spotify track is playing")?;
    let first = artists.first().and_then(|a| a["name"].as_str()).unwrap_or_default();
    if item["type"] != "track"
        || item["name"] != title
        || title.is_empty()
        || first.is_empty()
        || !(artist == first || artist.strip_prefix(first).is_some_and(|s| s.starts_with(", ")))
    {
        return Err("Spotify is playing a different track".into());
    }
    item["uri"]
        .as_str()
        .filter(|uri| {
            uri.strip_prefix("spotify:track:")
                .is_some_and(|id| id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        })
        .ok_or_else(|| "This item cannot be saved to Liked Songs".into())
}

fn toggle_track(http: &Agent, base: &str, token: &str, title: &str, artist: &str) -> Result<bool> {
    let bearer = format!("Bearer {token}");
    let playing: Value = http
        .get(format!("{base}/player/currently-playing"))
        .header("Authorization", &bearer)
        .call()?
        .body_mut()
        .read_json()?;
    // Pin both library requests to this URI even if playback advances during the lookup.
    let uri = track_uri(&playing["item"], title, artist)?;
    let saved: Vec<bool> = http
        .get(format!("{base}/library/contains"))
        .header("Authorization", &bearer)
        .query("uris", uri)
        .call()?
        .body_mut()
        .read_json()?;
    let url = format!("{base}/library");
    let response = match saved.as_slice() {
        [true] => http.delete(url).header("Authorization", bearer).query("uris", uri).call()?,
        [false] => http
            .put(url)
            .header("Authorization", bearer)
            .query("uris", uri)
            .send_empty()?,
        _ => return Err("Unexpected Spotify library response".into()),
    };
    if !response.status().is_success() {
        return Err("Spotify did not confirm the change".into());
    }
    Ok(!saved[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_http::{Response, Server};

    const ITEM: &str = r#"{"item":{"type":"track","uri":"spotify:track:0123456789abcdefghijkl","name":"Song","artists":[{"name":"Band"},{"name":"Guest"}]}}"#;

    #[test]
    fn toggles_the_exact_spotify_uri_in_both_directions() {
        for saved in [false, true] {
            let server = Server::http("127.0.0.1:0").unwrap();
            let base = format!("http://{}/me", server.server_addr());
            let worker = std::thread::spawn(move || {
                toggle_track(&Agent::new_with_defaults(), &base, "mock", "Song", "Band, Guest").unwrap()
            });
            for (method, path, body) in [
                ("GET", "/me/player/currently-playing", ITEM),
                ("GET", "/me/library/contains", if saved { "[true]" } else { "[false]" }),
                (if saved { "DELETE" } else { "PUT" }, "/me/library", ""),
            ] {
                let request = server.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
                assert_eq!(request.method().as_str(), method);
                assert!(request
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("Authorization") && h.value.as_str() == "Bearer mock"));
                let (actual, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
                assert_eq!(actual, path);
                if path.starts_with("/me/library") {
                    assert_eq!(
                        form_urlencoded::parse(query.as_bytes()).next(),
                        Some(("uris".into(), "spotify:track:0123456789abcdefghijkl".into()))
                    );
                }
                request.respond(Response::from_string(body)).unwrap();
            }
            assert_eq!(worker.join().unwrap(), !saved);
        }
    }

    #[test]
    fn rejects_changed_tracks_local_files_and_episodes() {
        let mut response: Value = serde_json::from_str(ITEM).unwrap();
        let item = &mut response["item"];
        assert!(track_uri(item, "Other", "Band").is_err());
        assert!(track_uri(item, "Song", "Other").is_err());
        assert!(track_uri(item, "Song", "Band").is_ok());
        item["type"] = "episode".into();
        assert!(track_uri(item, "Song", "Band").is_err());
        item["type"] = "track".into();
        item["uri"] = "spotify:local:Band:Album:Song".into();
        assert!(track_uri(item, "Song", "Band").is_err());
    }
}
