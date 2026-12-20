//! Whatever the Mac is playing (Spotify, Music, a YouTube tab...), read from the system Now Playing service.
//!
//! MediaRemote only talks to Apple-signed processes on macOS 15.4+, so a tiny bridge library
//! (the `mediaremote-bridge` crate, shipped in the app's Resources) is loaded into /usr/bin/perl.
//! It streams JSON lines on stdout and takes commands (toggle, next, previous, seek <s>) on stdin.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use dispatch2::DispatchQueue;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGEvent, CGEventFlags, CGPreflightPostEventAccess, CGRequestPostEventAccess};
use overlay_core::media::NOTHING_PLAYING;
use overlay_core::{MediaController, PlaybackClock, TrackInfo, Trouble};
use serde_json::Value;

use crate::util::on_main_after;

const SCRIPT: &str = r#"use DynaLoader;
my $h = DynaLoader::dl_load_file($ARGV[0], 0) or die DynaLoader::dl_error();
my $s = DynaLoader::dl_find_symbol($h, "mediaremote_bridge_run") or die "missing symbol";
DynaLoader::dl_install_xsub("main::run", $s);
main::run();
"#;

thread_local! {
    /// Instances by id, so the reader threads only carry an id back to the main queue, never an `Rc`.
    static LIVE: RefCell<HashMap<u64, Weak<Inner>>> = RefCell::new(HashMap::new());
}
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct Inner {
    id: u64,
    info: RefCell<TrackInfo>,
    app_name: RefCell<Option<String>>,
    pid: Cell<i32>,
    spotify: Cell<bool>,
    clock: RefCell<PlaybackClock>,
    child: RefCell<Option<Child>>,
    stdin: RefCell<Option<ChildStdin>>,
    /// Bumped on every launch so a late exit notice from an old process is ignored.
    generation: Cell<u64>,
    alive: Cell<bool>,
    /// Set when the bridge is missing or has stopped; cleared by the next line it sends.
    trouble: Cell<Option<Trouble>>,
    /// Whether the running bridge has started (said `ready` or sent a track).
    spoke: Cell<bool>,
}

pub struct MediaRemoteMedia {
    inner: Rc<Inner>,
    drops: overlay_core::spotify::LatestDrop,
    post_access: Cell<Option<(std::time::Instant, bool)>>,
}

impl Default for MediaRemoteMedia {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaRemoteMedia {
    pub fn new() -> MediaRemoteMedia {
        let media = Self::disconnected();
        media.inner.launch();
        media
    }

    fn disconnected() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let inner = Rc::new(Inner {
            id,
            info: RefCell::new(TrackInfo::nothing()),
            app_name: RefCell::new(None),
            pid: Cell::new(0),
            spotify: Cell::new(false),
            clock: RefCell::new(PlaybackClock::new()),
            child: RefCell::new(None),
            stdin: RefCell::new(None),
            generation: Cell::new(0),
            alive: Cell::new(true),
            trouble: Cell::new(None),
            spoke: Cell::new(false),
        });
        LIVE.with(|l| l.borrow_mut().insert(id, Rc::downgrade(&inner)));
        MediaRemoteMedia { inner, drops: Default::default(), post_access: Cell::new(None) }
    }
}

impl Drop for MediaRemoteMedia {
    fn drop(&mut self) {
        self.inner.alive.set(false);
        LIVE.with(|l| l.borrow_mut().remove(&self.inner.id));
        if let Some(mut c) = self.inner.child.borrow_mut().take() {
            let _ = c.kill();
        }
    }
}

/// Where the bridge library lives: the app's Resources, or next to the executable during development.
fn bridge_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("MO_BRIDGE_DYLIB") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("../Resources/MediaRemoteBridge.dylib"), dir.join("libmediaremote_bridge.dylib")]
        .into_iter()
        .find(|p| p.exists())
}

impl Inner {
    fn launch(self: &Rc<Self>) {
        if !self.alive.get() {
            return;
        }
        let Some(lib) = bridge_path() else {
            eprintln!("MediaRemoteBridge.dylib missing from the app bundle; run scripts/bundle.sh");
            self.trouble.set(Some(Trouble::NoBridge));
            return;
        };
        let spawned = Command::new("/usr/bin/perl")
            .arg("-e")
            .arg(SCRIPT)
            .arg(&lib)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                eprintln!("could not start the Now Playing bridge: {e}");
                self.trouble.set(Some(Trouble::NoBridge));
                return;
            }
        };
        self.spoke.set(false);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        *self.stdin.borrow_mut() = child.stdin.take();
        let stdout = child.stdout.take().expect("piped");
        *self.child.borrow_mut() = Some(child);

        // The reader thread only forwards text and the id; parsing and state live on the main thread.
        let id = self.id;
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                DispatchQueue::main().exec_async(move || deliver(id, line));
            }
            DispatchQueue::main().exec_async(move || exited(id, generation));
        });
    }

    fn send(&self, line: &str) {
        if let Some(w) = self.stdin.borrow_mut().as_mut() {
            let _ = w.write_all(format!("{line}\n").as_bytes()).and_then(|_| w.flush());
        }
    }

    /// The bridge refreshes every two seconds. A position report alone
    /// updates the clock without waking a sleeping status item.
    fn apply(&self, o: &Value) -> bool {
        let was_playing = self.clock.borrow().playing;
        let title = o.get("title").and_then(Value::as_str).filter(|s| !s.is_empty());
        let artist = o.get("artist").and_then(Value::as_str).unwrap_or("");
        let artwork = o.get("artwork").and_then(Value::as_str);

        let prev = self.info.borrow().clone();
        let mut next = prev.clone();
        match title {
            Some(t) => {
                next.title = t.to_string();
                next.artist = artist.to_string();
            }
            None => next = TrackInfo::nothing(),
        }
        // The cover stays the very same `Rc` until the bridge sends a new one: the model compares by pointer.
        if let Some(art) = artwork {
            next.artwork = if art.is_empty() {
                None
            } else {
                base64::engine::general_purpose::STANDARD.decode(art).ok().map(overlay_core::Artwork::new)
            };
        } else if title.is_none() {
            next.artwork = None;
        }

        let pid = o.get("pid").and_then(Value::as_i64).unwrap_or(0) as i32;
        {
            let mut clock = self.clock.borrow_mut();
            let elapsed = o.get("elapsed").and_then(Value::as_f64);
            // A track change may arrive before the first position report.
            if title.is_none() || next.title != prev.title || next.artist != prev.artist || pid != self.pid.get() {
                *clock = PlaybackClock::new();
            } else if elapsed.is_none() {
                clock.rebase();
            }
            clock.playing = o.get("playing").is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_i64() == Some(1)));
            clock.duration = o.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            clock.set_rate(o.get("rate").and_then(Value::as_f64).unwrap_or(0.0));
            if let Some(e) = elapsed {
                clock.report(e, o.get("timestamp").and_then(Value::as_f64));
            }
        }
        self.spotify.set(o.get("bundle").and_then(Value::as_str) == Some("com.spotify.client"));
        self.pid.set(pid);
        *self.app_name.borrow_mut() = o.get("app").and_then(Value::as_str).map(str::to_string);
        let changed = was_playing != self.clock.borrow().playing || !prev.same_as(&next);
        *self.info.borrow_mut() = next;
        changed
    }
}

fn live(id: u64) -> Option<Rc<Inner>> {
    LIVE.with(|l| l.borrow().get(&id).and_then(Weak::upgrade))
}

fn deliver(id: u64, line: String) {
    let Some(inner) = live(id) else { return };
    let Ok(obj) = serde_json::from_str::<Value>(&line) else { return };
    let kind = obj.get("type").and_then(Value::as_str);
    // Running again after a restart; an `error` line is the bridge saying it couldn't start.
    if matches!(kind, Some("ready" | "info")) {
        inner.trouble.set(None);
        inner.spoke.set(true);
    }
    if kind == Some("info") && inner.apply(&obj) {
        crate::idle::wake();
    }
}

/// The bridge process ended: try again shortly, like the Swift version.
fn exited(id: u64, generation: u64) {
    let Some(inner) = live(id) else { return };
    if inner.generation.get() != generation {
        return;
    }
    if let Some(mut c) = inner.child.borrow_mut().take() {
        let _ = c.wait();
    }
    *inner.stdin.borrow_mut() = None;
    // Quitting before a word means the library never loaded: retrying won't help, but keep trying anyway.
    inner.trouble.set(Some(if inner.spoke.get() { Trouble::Reconnecting } else { Trouble::NoBridge }));
    on_main_after(2.0, move || {
        if let Some(inner) = live(id) {
            inner.launch();
        }
    });
}

impl MediaController for MediaRemoteMedia {
    fn info(&self) -> TrackInfo {
        self.inner.info.borrow().clone()
    }

    fn refresh_info(&self, current: &mut TrackInfo, builtin_art: bool) {
        current.refresh(&self.inner.info.borrow(), builtin_art);
    }

    fn app_name(&self) -> Option<String> {
        self.inner.app_name.borrow().clone()
    }

    fn has_player(&self) -> bool {
        self.inner.app_name.borrow().is_some()
    }

    fn has_track(&self) -> bool {
        self.inner.info.borrow().title != NOTHING_PLAYING
    }

    fn is_playing(&self) -> bool {
        self.inner.clock.borrow().playing
    }

    fn duration(&self) -> f64 {
        self.inner.clock.borrow().duration
    }

    fn elapsed(&self) -> f64 {
        self.inner.clock.borrow().elapsed()
    }

    fn toggle(&self) {
        {
            let mut c = self.inner.clock.borrow_mut();
            c.rebase();
            c.playing = !c.playing;
        }
        self.inner.send("toggle");
    }

    fn next(&self) {
        self.inner.send("next");
    }

    fn previous(&self) {
        self.inner.send("previous");
    }

    fn request_like_access(&self) {
        self.post_access.set(None);
        if !CGPreflightPostEventAccess() {
            CGRequestPostEventAccess();
        }
    }

    fn is_spotify(&self) -> bool {
        self.inner.spotify.get()
    }

    fn can_toggle_like(&self) -> bool {
        if !self.inner.spotify.get() || self.inner.pid.get() <= 0 || !self.has_track() || self.trouble().is_some() {
            return false;
        }
        // Recheck after the user visits System Settings without querying macOS on every draw.
        if let Some((checked, allowed)) = self.post_access.get() {
            if checked.elapsed() < std::time::Duration::from_secs(1) {
                return allowed;
            }
        }
        let allowed = CGPreflightPostEventAccess();
        self.post_access.set(Some((std::time::Instant::now(), allowed)));
        allowed
    }

    fn toggle_like(&self) {
        if !self.can_toggle_like() {
            return;
        }
        let pid = self.inner.pid.get();
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
        if !app.bundleIdentifier().is_some_and(|id| id.to_string() == "com.spotify.client") {
            return;
        }
        if !CGPreflightPostEventAccess() {
            self.post_access.set(None);
            return;
        }
        if let Some(events) = spotify_like_shortcut() {
            for key in events {
                CGEvent::post_to_pid(pid, Some(&key));
            }
        }
    }

    fn seek(&self, seconds: f64) {
        let s = {
            let mut c = self.inner.clock.borrow_mut();
            let s = c.clamp_seek(seconds);
            c.report(s, None);
            s
        };
        self.inner.send(&format!("seek {s:.3}"));
    }

    fn trouble(&self) -> Option<Trouble> {
        self.inner.trouble.get()
    }

    fn play_spotify(&self, item: overlay_core::spotify::SpotifyDrop) {
        let pending = self.drops.begin();
        std::thread::spawn(move || {
            let Some(uri) = item.resolve() else { return };
            if pending.upgrade().is_none() {
                return;
            }
            let script = r#"on run argv
                tell application id "com.spotify.client" to play track (item 1 of argv)
            end run"#;
            let result = std::process::Command::new("/usr/bin/osascript").args(["-e", script, &uri]).status();
            if !result.is_ok_and(|s| s.success()) && pending.upgrade().is_some() {
                // Automation permission may be unavailable. Let Spotify handle the link directly.
                let _ = std::process::Command::new("/usr/bin/open").args(["-g", "-b", "com.spotify.client", &uri]).status();
            }
        });
    }

    fn show_app(&self) {
        let pid = self.inner.pid.get();
        if pid <= 0 {
            return;
        }
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
        // Activating alone leaves a player whose window was closed (Spotify keeps playing) without one.
        // `open` sends the reopen event that brings the window back, like clicking the Dock icon.
        if let Some(bundle) = app.bundleIdentifier() {
            if let Ok(mut child) = Command::new("/usr/bin/open").args(["-b", &bundle.to_string()]).spawn() {
                std::thread::spawn(move || child.wait());
                return;
            }
        }
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

/// Spotify's desktop Like/Dislike shortcut, Option-Shift-B.
fn spotify_like_shortcut() -> Option<[CFRetained<CGEvent>; 2]> {
    const ANSI_B: u16 = 0x0b;
    let down = CGEvent::new_keyboard_event(None, ANSI_B, true)?;
    let up = CGEvent::new_keyboard_event(None, ANSI_B, false)?;
    for key in [&down, &up] {
        CGEvent::set_flags(Some(key), CGEventFlags::MaskAlternate | CGEventFlags::MaskShift);
    }
    Some([down, up])
}

#[test]
fn spotify_shortcut_pairs_option_shift_b_without_posting_it() {
    use objc2_core_graphics::{CGEventField, CGEventType};

    let [down, up] = spotify_like_shortcut().unwrap();
    assert_eq!(CGEvent::r#type(Some(&down)), CGEventType::KeyDown);
    assert_eq!(CGEvent::r#type(Some(&up)), CGEventType::KeyUp);
    for key in [&down, &up] {
        assert_eq!(CGEvent::integer_value_field(Some(key), CGEventField::KeyboardEventKeycode), 11);
        assert_eq!(CGEvent::flags(Some(key)), CGEventFlags::MaskAlternate | CGEventFlags::MaskShift);
    }
}

#[test]
fn spotify_updates_the_vinyl_across_track_changes_and_pause() {
    use overlay_core::{Model, SilentAudio, Vector};
    use overlay_draw::{Canvas, Compositor, LayerSpec};
    use serde_json::json;

    #[derive(Default)]
    struct RecordKeys(HashMap<&'static str, u64>);
    impl Compositor for RecordKeys {
        fn layer(&mut self, spec: &LayerSpec, _: &mut dyn FnMut(&mut dyn Canvas)) {
            if let Some(key) = spec.content_key {
                self.0.insert(spec.id, key);
            }
        }
    }
    let keys = |model: &mut Model| {
        // The model relights the record from the real sky as it ticks; hold the light still so only the track changes keys.
        model.light = overlay_core::Lighting::default();
        let mut keys = RecordKeys::default();
        overlay_draw::scene::draw_overlay(model, &mut keys, overlay_core::platform::window_size());
        [keys.0["record-print"], keys.0["record-label"]]
    };
    let media = Rc::new(MediaRemoteMedia::disconnected());
    let mut model = Model::new(media.clone(), Rc::new(SilentAudio));
    model.vinyl = true;
    model.picture_disc = true;
    let update = |model: &mut Model, message: &Value| {
        deliver(media.inner.id, message.to_string());
        for _ in 0..360 {
            model.tick(1.0 / 60.0, Vector::ZERO, None, None);
        }
    };
    let mut song = json!({
        "type": "info", "app": "Spotify", "bundle": "com.spotify.client", "pid": 42,
        "title": "First", "artist": "Artist", "duration": 200, "elapsed": 150, "playing": true,
        "artwork": base64::engine::general_purpose::STANDARD.encode(include_bytes!("../../../assets/icon.png"))
    });
    update(&mut model, &song);
    assert!(media.inner.spotify.get());
    assert!(model.disc_angle > 0.0);
    assert_eq!(model.info.artist, "Artist");
    let first = keys(&mut model);
    let inner_groove = model.arm_travel.x;
    let cover = model.info.artwork.clone().unwrap();
    song.as_object_mut().unwrap().remove("artwork");
    update(&mut model, &song);
    assert!(Rc::ptr_eq(&cover, model.info.artwork.as_ref().unwrap()));
    assert_eq!(first, keys(&mut model));

    song["title"] = json!("Second");
    song["elapsed"] = Value::Null;
    song["playing"] = json!(false);
    update(&mut model, &song);
    assert_eq!(model.info.title, "Second");
    assert_eq!(model.deck.position(), 0.0);
    assert!(model.arm_travel.x > inner_groove);
    let second = keys(&mut model);
    assert_ne!(first[1], second[1]);
    let stopped = model.disc_angle;
    song["artwork"] = json!("");
    update(&mut model, &song);
    assert!((model.disc_angle - stopped).abs() < 0.001);
    assert!(model.info.artwork.is_none());
    let cleared = keys(&mut model);
    assert_ne!(second[0], cleared[0]);
    assert_ne!(second[1], cleared[1]);

    update(&mut model, &json!({"type": "info", "pid": 0, "playing": false}));
    assert!(!media.has_track());
    assert!(!media.can_toggle_like());
    assert_eq!(model.info.title, NOTHING_PLAYING);
}

#[test]
fn repeated_bridge_reports_leave_the_icon_asleep() {
    let media = MediaRemoteMedia::disconnected();
    let apply = |value| media.inner.apply(&value);
    assert!(!apply(serde_json::json!({"artwork": ""})));
    assert!(apply(serde_json::json!({"title": "Track"})));
    assert!(!apply(serde_json::json!({"title": "Track", "elapsed": 12.0})));
    assert!(apply(serde_json::json!({"title": "Track", "artwork": "YQ=="})));
    assert!(!apply(serde_json::json!({"title": "Track"})));
    assert!(apply(serde_json::json!({"title": "Track", "playing": true})));
    assert!(apply(serde_json::json!({"title": "Track", "playing": false})));
}
