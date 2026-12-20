//! Whatever Linux is playing, over MPRIS: every `org.mpris.MediaPlayer2.*` player on the session bus, read and driven
//! over D-Bus with zbus. Its futures run on the GLib main loop, so the state needs no locks.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::time::Duration;

use futures_lite::StreamExt;
use overlay_core::media::epoch_now;
use overlay_core::{Artwork, MediaController, PlaybackClock, TrackInfo, Trouble};
use zbus::fdo::{DBusProxy, PropertiesProxy};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::Connection;

use crate::mainloop::spawn;

mod heart;

struct Heart {
    instance: String,
    target: Cell<Option<heart::Target>>,
    checked: Cell<Option<std::time::Instant>>,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// One player's state, as its `Player` properties say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub playing: bool,
    /// Shown to people: the bus name without its prefix and instance, e.g. "firefox".
    pub name: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
    pub position: f64,
    /// Playback speed (`Rate`); 0 when the player doesn't say, which the clock takes as normal speed.
    pub rate: f64,
    pub art_url: String,
    /// `mpris:trackid`, which `SetPosition` names.
    pub track_id: String,
    /// When it last started playing (a running count), and when it reported `position` (seconds since 1970).
    started: u64,
    at: f64,
}

/// A variant's value, whatever boxes it came in.
fn plain<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    if let Value::Value(inner) = v {
        plain(inner)
    } else {
        v
    }
}

/// Strings, object paths and lists of them (several artists are joined with commas).
fn text(v: &Value) -> String {
    match plain(v) {
        Value::Str(s) => s.to_string(),
        Value::ObjectPath(p) => p.to_string(),
        Value::Array(a) => a.iter().map(text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

/// MPRIS times are microseconds, in whichever number type the player picked.
fn seconds(v: &Value) -> f64 {
    match plain(v) {
        Value::I64(n) => *n as f64 / 1e6,
        Value::U64(n) => *n as f64 / 1e6,
        Value::I32(n) => f64::from(*n) / 1e6,
        Value::U32(n) => f64::from(*n) / 1e6,
        Value::F64(n) => *n / 1e6,
        _ => 0.0,
    }
}

impl Player {
    /// Reads the `Player` properties of `instance` (the bus name after the prefix), as `GetAll` hands them back.
    pub fn read(instance: &str, props: &HashMap<String, OwnedValue>) -> Player {
        let prop = |k: &str| props.get(k).map(|v| plain(v));
        let mut meta = HashMap::new();
        if let Some(Value::Dict(d)) = prop("Metadata") {
            meta.extend(d.iter().filter_map(|(k, v)| if let Value::Str(k) = k { Some((k.as_str(), v)) } else { None }));
        }
        let meta_text = |k: &str| meta.get(k).map(|v| text(v)).unwrap_or_default();
        Player {
            playing: prop("PlaybackStatus").map(text).as_deref() == Some("Playing"),
            name: instance.split(".instance").next().unwrap_or(instance).into(),
            title: meta_text("xesam:title"),
            artist: meta_text("xesam:artist"),
            duration: meta.get("mpris:length").map_or(0.0, |v| seconds(v)),
            position: prop("Position").map_or(0.0, seconds),
            rate: if let Some(Value::F64(r)) = prop("Rate") { *r } else { 0.0 },
            art_url: meta_text("mpris:artUrl"),
            track_id: meta_text("mpris:trackid"),
            ..Player::default()
        }
    }
}

#[derive(Default)]
struct State {
    /// Every running player by instance, with a track or without (a stopped browser tab has no title).
    players: HashMap<String, Player>,
    /// The player the record follows.
    current: Option<String>,
    starts: u64,
    clock: PlaybackClock,
    /// The cover the followed track points at, once it has come.
    art: (String, Option<Rc<Artwork>>),
}

impl State {
    fn track(&self) -> Option<&Player> {
        self.current.as_ref().and_then(|c| self.players.get(c)).filter(|p| !p.title.is_empty())
    }

    /// Follows the player you hear: stay on the current one while it plays; otherwise take whichever most recently
    /// started playing; with nothing playing, keep the current one so it can resume (or else the first with a track).
    /// A player that went quiet is kept while it runs, so the record still names it.
    fn choose(&mut self) {
        if self.track().is_some_and(|p| p.playing) {
            return;
        }
        let tracks = self.players.iter().filter(|(_, p)| !p.title.is_empty());
        let latest = tracks.clone().filter(|(_, p)| p.playing).max_by_key(|(_, p)| p.started);
        let pick = latest.or(if self.track().is_none() { tracks.min_by_key(|(k, _)| *k) } else { None }).map(|(k, _)| k.clone());
        if pick.is_some() || self.current.as_ref().is_some_and(|c| !self.players.contains_key(c)) {
            self.current = pick;
        }
    }
}

/// The MPRIS player the record follows, and a remote control for it.
pub struct MprisMedia {
    me: Weak<MprisMedia>,
    state: RefCell<State>,
    bus: RefCell<Option<Connection>>,
    heart: RefCell<Option<Rc<Heart>>>,
    drops: overlay_core::spotify::LatestDrop,
    /// The session bus couldn't be reached.
    no_bus: Cell<bool>,
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

/// Whether there is a session bus to find players on.
pub fn session_bus_present() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists())
}

impl MprisMedia {
    /// Follows every player on the session bus. Needs the GLib main loop running to hear anything.
    pub fn new() -> Rc<MprisMedia> {
        MprisMedia::following(Connection::session())
    }

    /// Follows the players on the bus that `bus` connects to (one that never connects, in tests, follows nothing).
    pub fn following(bus: impl Future<Output = zbus::Result<Connection>> + 'static) -> Rc<MprisMedia> {
        let media = Rc::new_cyclic(|me| MprisMedia {
            me: me.clone(),
            state: RefCell::default(),
            bus: RefCell::new(None),
            heart: RefCell::default(),
            drops: Default::default(),
            no_bus: Cell::new(false),
            changed: RefCell::default(),
        });
        let me = media.me.clone();
        spawn(async move {
            let bus = bus.await;
            let Some(m) = me.upgrade() else { return Ok(()) };
            m.no_bus.set(bus.is_err());
            *m.bus.borrow_mut() = bus.as_ref().ok().cloned();
            drop(m);
            if let Err(e) = follow(me.clone(), bus?).await {
                eprintln!("media-overlay: stopped following MPRIS players: {e}");
            }
            // The bus went away (the session is ending): nothing can be followed or driven any more.
            if let Some(m) = me.upgrade() {
                m.no_bus.set(true);
                let players: Vec<String> = m.state.borrow().players.keys().cloned().collect();
                players.iter().for_each(|p| m.update(p, None));
            }
            Ok::<(), zbus::Error>(())
        });
        media
    }

    pub(crate) fn on_change(&self, wake: impl Fn() + 'static) {
        *self.changed.borrow_mut() = Some(Box::new(wake));
    }

    fn notify(&self) {
        if let Some(wake) = self.changed.borrow().as_ref() {
            wake();
        }
    }

    /// One player's news (None: it quit). Only the followed player's own news, or a new choice, moves the record:
    /// the followed track goes into the clock, and its cover is fetched when it points at a new one.
    fn update(&self, instance: &str, news: Option<Player>) {
        let mut state = self.state.borrow_mut();
        let s = &mut *state;
        let before = s.current.clone();
        let old = s.players.remove(instance).filter(|o| !o.title.is_empty());
        if let Some(mut p) = news {
            let starts = p.playing && !p.title.is_empty() && !old.as_ref().is_some_and(|o| o.playing);
            s.starts += u64::from(starts);
            p.started = if starts { s.starts } else { old.as_ref().map_or(0, |o| o.started) };
            p.at = epoch_now();
            s.players.insert(instance.into(), p);
        }
        s.choose();
        if s.current == before && before.as_deref() != Some(instance) && s.track().is_some() {
            return;
        }
        let Some(p) = s.track().cloned() else {
            // Empty property reports can keep arriving after the track is gone.
            // Wake on the loss of the track or player, or to undo an optimistic play.
            let changed = s.current != before || old.is_some() || s.clock.playing;
            (s.clock, s.art) = Default::default();
            drop(state);
            if changed {
                self.notify();
            }
            return;
        };
        // A repeated properties signal still rebases the clock, but a timestamp alone
        // shouldn't wake a settled record or rebuild the tray menu.
        let changed = s.current != before || s.clock.playing != p.playing || old.is_none_or(|mut old| {
            old.at = p.at;
            // While playing, the model already samples the rebased position.
            // A seek on a paused record still needs an immediate redraw.
            if p.playing {
                old.position = p.position;
            }
            old != p
        });
        s.clock.playing = p.playing;
        s.clock.duration = p.duration;
        s.clock.set_rate(p.rate);
        s.clock.report(p.position, Some(p.at));
        if p.art_url != s.art.0 {
            s.art = (p.art_url.clone(), None);
            if !p.art_url.is_empty() {
                self.load_art(p.art_url);
            }
        }
        drop(state);
        if changed {
            self.notify();
        }
    }

    /// A cover came back. Ignored when the player has moved on to another one since.
    pub fn set_artwork(&self, url: &str, data: Vec<u8>) -> bool {
        let mut s = self.state.borrow_mut();
        let fits = !data.is_empty() && s.art.0 == url;
        if fits {
            s.art.1 = Some(Artwork::new(data));
            drop(s);
            self.notify();
        }
        fits
    }

    /// Reads a `file://` cover, or fetches an `http(s)://` one with curl (redirects, TLS; capped, it is small).
    fn load_art(&self, url: String) {
        let (tx, rx) = async_channel::bounded(1);
        let u = url.clone();
        std::thread::spawn(move || {
            let data = if u.starts_with("file://") {
                glib::filename_from_uri(&u).ok().and_then(|(p, _)| std::fs::read(p).ok())
            } else if u.starts_with("http://") || u.starts_with("https://") {
                let mut curl = std::process::Command::new("curl");
                curl.args(["-sSL", "--max-time", "15", "--max-filesize", "20000000", &u]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().map(|o| o.stdout)
            } else {
                None
            };
            let _ = tx.send_blocking(data.unwrap_or_default());
        });
        let me = self.me.clone();
        spawn(async move {
            if let (Ok(data), Some(m)) = (rx.recv().await, me.upgrade()) {
                m.set_artwork(&url, data);
            }
        });
    }

    // Only look for windows when the vinyl heart is enabled. Keep both D-Bus
    // discovery and blocking window-system calls out of the metadata watcher.
    fn resolve_heart(&self, heart: Rc<Heart>, send: Option<heart::Target>) {
        let Some(bus) = self.bus.borrow().clone() else { return };
        let me = self.me.clone();
        spawn(async move {
            let name = format!("{PREFIX}{}", heart.instance);
            let lookup = async {
                let dbus = DBusProxy::new(&bus).await.ok()?;
                let pid = dbus.get_connection_unix_process_id(name.as_str().try_into().ok()?).await.ok()?;
                let media = me.upgrade()?;
                if !media.heart.borrow().as_ref().is_some_and(|h| Rc::ptr_eq(h, &heart))
                    || media.state.borrow().current.as_ref() != Some(&heart.instance) || !media.has_track() {
                    return None;
                }
                gio::spawn_blocking(move || heart::locate(pid, crate::hyprland::HyprlandIpc::current().as_ref(), send)).await.ok()?
            };
            let target = lookup.await;
            heart.checked.set(Some(std::time::Instant::now()));
            if heart.target.replace(target) != target {
                if let Some(media) = me.upgrade() {
                    media.notify();
                }
            }
        });
    }

    /// Calls `method` on the followed player (or, with none, on any running one, as a stopped player has no track),
    /// without waiting for the answer. The player is read again afterwards, so the record shows what it did, even when
    /// it refused or quietly ignored the command (a seek in a player that can't seek).
    fn call<B: serde::Serialize + zbus::zvariant::DynamicType + 'static>(&self, iface: &'static str, method: &'static str, body: B) {
        let instance = { self.state.borrow().current.clone().or_else(|| self.state.borrow().players.keys().min().cloned()) };
        let (Some(bus), Some(instance)) = (self.bus.borrow().clone(), instance) else { return };
        let me = self.me.clone();
        spawn(async move {
            let name = format!("{PREFIX}{instance}");
            if let Err(e) = bus.call_method(Some(name.as_str()), PATH, Some(iface), method, &body).await {
                eprintln!("media-overlay: {method} on {instance}: {e}");
            }
            if let (Ok(all), Some(m)) = (read_player(&bus, &name).await, me.upgrade()) {
                m.command_reply(&instance, Player::read(&instance, &all));
            }
        });
    }

    fn command_reply(&self, instance: &str, player: Player) {
        // A GetAll reply can still be queued when NameOwnerChanged removes
        // the player. Only its bus watcher may add it back and wake the tray.
        if self.state.borrow().players.contains_key(instance) {
            self.update(instance, Some(player));
        }
    }
}

/// Watches the bus for players coming and going.
async fn follow(media: Weak<MprisMedia>, bus: Connection) -> zbus::Result<()> {
    let dbus = DBusProxy::new(&bus).await?;
    // Listening before listing, so no player slips between the two.
    let owners = dbus.receive_name_owner_changed().await?;
    let mut watching: HashMap<String, glib::JoinHandle<()>> = HashMap::new();
    let names = dbus.list_names().await?.into_iter().map(|n| (n.to_string(), true));
    let changes = owners.filter_map(|s| s.args().ok().map(|a| (a.name().to_string(), a.new_owner().is_some())));
    let mut events = futures_lite::stream::iter(names).chain(changes);
    while let Some((name, running)) = events.next().await {
        let Some(instance) = name.strip_prefix(PREFIX) else { continue };
        if let Some(m) = media.upgrade() {
            m.heart.borrow_mut().take_if(|h| h.instance == instance);
        }
        watching.remove(&name).inspect(|t| t.abort());
        if running {
            watching.insert(name.clone(), spawn(watch(media.clone(), bus.clone(), instance.to_string())));
        } else if let Some(m) = media.upgrade() {
            m.update(instance, None);
        }
    }
    Ok(())
}

/// A player's `Player` properties, all at once. A player that doesn't answer within two seconds counts as failing.
async fn read_player(bus: &Connection, name: &str) -> zbus::Result<HashMap<String, OwnedValue>> {
    let call = bus.call_method(Some(name), PATH, Some("org.freedesktop.DBus.Properties"), "GetAll", &(PLAYER,));
    let deadline = async {
        glib::timeout_future(Duration::from_secs(2)).await;
        Err(zbus::Error::Failure(format!("{name} did not answer")))
    };
    futures_lite::future::or(call, deadline).await?.body().deserialize()
}

/// Reads one player whenever it says something changed (its properties, or a jump in position). A read that fails (a
/// player that took its name before it put up its `Player` interface) is tried again with the next change, or soon.
async fn watch(media: Weak<MprisMedia>, bus: Connection, instance: String) {
    let name = format!("{PREFIX}{instance}");
    // No property caches: building one waits on the player, which may not be ready yet; the reads below are the ones
    // that count.
    let run = async {
        let props = PropertiesProxy::builder(&bus).destination(name.as_str())?.path(PATH)?.cache_properties(CacheProperties::No).build().await?;
        let player = zbus::proxy::Builder::<zbus::Proxy>::new(&bus).destination(name.as_str())?.path(PATH)?.interface(PLAYER)?;
        let player = player.cache_properties(CacheProperties::No).build().await?;
        let mut news = props.receive_properties_changed().await?.map(drop).or(player.receive_signal("Seeked").await?.map(drop));
        loop {
            let Some(m) = media.upgrade() else { return Ok(()) };
            let read = read_player(&bus, &name).await.inspect(|all| m.update(&instance, Some(Player::read(&instance, all))));
            drop(m);
            let retry = async {
                glib::timeout_future(Duration::from_secs(if read.is_ok() { 3600 } else { 2 })).await;
                true
            };
            if !futures_lite::future::or(async { news.next().await.is_some() }, retry).await {
                return Ok::<(), zbus::Error>(());
            }
        }
    };
    if let Err(e) = run.await {
        eprintln!("media-overlay: stopped following {instance}: {e}");
    }
}

async fn guard_drop(timeout_ms: u64) {
    // Private bus tests must not touch the host compositor.
    if !cfg!(test) {
        let _ = gio::spawn_blocking(move || {
            if let Some(ipc) = crate::hyprland::HyprlandIpc::current() {
                guard_spotify_focus(ipc, timeout_ms);
            }
        }).await;
    }
}

fn guard_spotify_focus(ipc: crate::hyprland::HyprlandIpc, timeout_ms: u64) {
    use std::sync::Mutex;
    let script = include_str!("mpris/spotify_drop.lua");
    if ipc.eval(&format!("local timeout_ms = {timeout_ms}\n{script}")).trim() == "ok" {
        return;
    }

    // Hyprland 0.53–0.54 has named rules but no Lua timers. Serialize updates
    // so an earlier drop's timer never disables a newer drop's rule.
    static GENERATION: Mutex<u64> = Mutex::new(0);
    const ENABLE: &str = "windowrule[media-overlay-spotify-drop]:enable";
    let Ok(mut generation) = GENERATION.lock() else { return };
    if ipc.keyword(ENABLE, "false").trim() != "ok" {
        return;
    }
    for (key, value) in [
        ("match:class", "(?i)^(spotify|com[.]spotify[.]client)$"),
        ("focus_on_activate", "false"),
        ("no_initial_focus", "true"),
    ] {
        if ipc.keyword(&format!("windowrule[media-overlay-spotify-drop]:{key}"), value).trim() != "ok" {
            return;
        }
    }
    *generation += 1;
    let current = *generation;
    ipc.keyword(ENABLE, "true");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(timeout_ms));
        if let Ok(generation) = GENERATION.lock() {
            if *generation == current {
                ipc.keyword(ENABLE, "false");
            }
        }
    });
}

impl MediaController for MprisMedia {
    fn info(&self) -> TrackInfo {
        let s = self.state.borrow();
        s.track().map_or_else(TrackInfo::nothing, |p| TrackInfo::new(&p.title, &p.artist, s.art.1.clone()))
    }
    fn trouble(&self) -> Option<Trouble> {
        self.no_bus.get().then_some(Trouble::Unknown)
    }
    fn app_name(&self) -> Option<String> {
        let s = self.state.borrow();
        let mut name = s.current.as_ref().and_then(|c| s.players.get(c))?.name.chars();
        name.next().map(|f| f.to_uppercase().chain(name).collect())
    }
    fn has_player(&self) -> bool {
        let s = self.state.borrow();
        s.current.as_ref().and_then(|c| s.players.get(c)).is_some_and(|p| !p.name.is_empty())
    }
    fn has_track(&self) -> bool {
        self.state.borrow().track().is_some()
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
            let clock = &mut self.state.borrow_mut().clock;
            clock.rebase();
            clock.playing = !clock.playing;
        }
        self.notify();
        self.call(PLAYER, "PlayPause", ());
    }
    fn next(&self) {
        self.call(PLAYER, "Next", ());
    }
    fn previous(&self) {
        self.call(PLAYER, "Previous", ());
    }

    fn can_toggle_like(&self) -> bool {
        let s = self.state.borrow();
        let Some(instance) = s.current.as_ref() else { return false };
        if !s.track().is_some_and(|p| p.name.eq_ignore_ascii_case("spotify")) || self.bus.borrow().is_none() {
            return false;
        }
        let mut slot = self.heart.borrow_mut();
        if let Some(heart) = slot.as_ref().filter(|h| h.instance == *instance) {
            if heart.checked.get().is_some_and(|t| t.elapsed() >= Duration::from_secs(5)) {
                heart.checked.set(None);
                self.resolve_heart(heart.clone(), None);
            }
            return heart.target.get().is_some();
        }
        let heart = Rc::new(Heart { instance: instance.clone(), target: Cell::default(), checked: Cell::default() });
        *slot = Some(heart.clone());
        self.resolve_heart(heart, None);
        false
    }

    fn toggle_like(&self) {
        if self.can_toggle_like() {
            if let Some(heart) = self.heart.borrow().as_ref() {
                self.resolve_heart(heart.clone(), heart.target.get());
            }
        }
    }

    fn seek(&self, seconds: f64) {
        let (target, from, track) = {
            let s = &mut *self.state.borrow_mut();
            let (target, from) = (s.clock.clamp_seek(seconds), s.clock.elapsed());
            s.clock.report(target, None);
            (target, from, s.track().map(|p| p.track_id.clone()).unwrap_or_default())
        };
        let us = |s: f64| (s * 1e6).round() as i64;
        // To the spot in this track; a player that names no track can only be moved by an offset.
        match ObjectPath::try_from(track) {
            Ok(track) => self.call(PLAYER, "SetPosition", (track, us(target))),
            Err(_) => self.call(PLAYER, "Seek", us(target - from)),
        }
    }

    fn play_spotify(&self, item: overlay_core::spotify::SpotifyDrop) {
        let bus = self.bus.borrow().clone();
        let state = self.state.borrow();
        let target = state.players.keys().map(String::as_str)
            .filter(|key| *key == "spotify" || key.starts_with("spotify."))
            .min().unwrap_or("spotify");
        let name = format!("{PREFIX}{target}");
        let pending = self.drops.begin();
        spawn(async move {
            let Ok(Some(uri)) = gio::spawn_blocking(move || item.resolve()).await else { return };
            if pending.upgrade().is_none() {
                return;
            }
            if let Some(bus) = bus {
                guard_drop(650).await;
                if pending.upgrade().is_none() {
                    return;
                }
                if bus.call_method(Some(name.as_str()), PATH, Some(PLAYER), "OpenUri", &(uri.as_str(),)).await.is_ok() {
                    return;
                }
            }
            // A cold launch can take longer than activation of a running player.
            guard_drop(4000).await;
            if pending.upgrade().is_none() {
                return;
            }
            if let Err(e) = gio::AppInfo::launch_default_for_uri_future(&uri, None::<&gio::AppLaunchContext>).await {
                eprintln!("media-overlay: could not open Spotify: {e}");
            }
        });
    }

    fn show_app(&self) {
        self.call("org.mpris.MediaPlayer2", "Raise", ());
    }
}

/// A private session bus, so tests never touch the real one: its daemon and address. None without dbus-daemon.
#[cfg(test)]
pub(crate) fn private_bus() -> Option<(std::process::Child, String)> {
    use std::io::BufRead;
    // One file per bus: tests start theirs at the same time.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let conf = std::env::temp_dir().join(format!("media-overlay-test-bus-{}-{n}.conf", std::process::id()));
    let policy = "<policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy>";
    let config = format!("<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>{policy}</busconfig>");
    std::fs::write(&conf, config).ok()?;
    let mut daemon = std::process::Command::new("dbus-daemon");
    daemon.arg(format!("--config-file={}", conf.display())).args(["--nofork", "--print-address"]);
    let mut child = daemon.stdout(std::process::Stdio::piped()).spawn().ok()?;
    let mut address = String::new();
    std::io::BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
    Some((child, address.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mainloop;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// Runs `f` with a record that follows nothing on a bus, so the test hands it the news.
    fn offline(f: impl FnOnce(&MprisMedia)) {
        mainloop::in_own_context(|| f(&MprisMedia::following(std::future::pending())))
    }

    fn player(playing: bool, title: &str) -> Player {
        Player { playing, name: "x".into(), title: title.into(), duration: 100.0, ..Player::default() }
    }

    fn metadata(art: &str) -> HashMap<String, OwnedValue> {
        let owned = |v: Value| OwnedValue::try_from(v).unwrap();
        HashMap::from([
            ("xesam:title".into(), owned("Song".into())),
            ("xesam:artist".into(), owned(vec!["Band", "Guest"].into())),
            ("mpris:length".into(), owned(200_000_000i64.into())),
            ("mpris:artUrl".into(), owned(art.into())),
            ("mpris:trackid".into(), owned(ObjectPath::from_static_str_unchecked("/track/1").into())),
        ])
    }

    #[test]
    fn reads_a_players_properties() {
        let owned = |v: Value| OwnedValue::try_from(v).unwrap();
        let props = HashMap::from([
            ("PlaybackStatus".to_string(), owned("Playing".into())),
            ("Position".to_string(), owned(61_500_000u64.into())),
            ("Rate".to_string(), owned(2.0f64.into())),
            ("Metadata".to_string(), owned(metadata("https://i.scdn.co/x").into())),
        ]);
        let got = Player::read("firefox.instance_1_42", &props);
        assert_eq!((got.title.as_str(), got.artist.as_str(), got.name.as_str()), ("Song", "Band, Guest", "firefox"));
        assert_eq!((got.duration, got.position, got.rate, got.playing), (200.0, 61.5, 2.0, true));
        assert_eq!((got.art_url.as_str(), got.track_id.as_str()), ("https://i.scdn.co/x", "/track/1"));
        assert_eq!(Player::read("x", &HashMap::new()), Player { name: "x".into(), ..Player::default() });
    }

    #[test]
    fn follows_the_player_you_hear() {
        offline(|m| {
            let current = || m.state.borrow().current.clone();
            m.update("spotify", Some(player(true, "Track")));
            m.update("mpv", Some(player(false, "Track")));
            m.update("chromium.instance1", Some(player(false, "")));
            assert_eq!(current().as_deref(), Some("spotify"));
            m.update("mpv", Some(player(true, "Track"))); // both playing: keep the one we were on
            assert_eq!(current().as_deref(), Some("spotify"));
            m.update("spotify", Some(player(false, "Track"))); // paused: the one still playing takes over
            assert_eq!(current().as_deref(), Some("mpv"));
            m.update("mpv", Some(player(false, "Track"))); // nothing plays: keep it, so play resumes the same thing
            assert_eq!(current().as_deref(), Some("mpv"));
            m.update("mpv", None);
            assert_eq!(current().as_deref(), Some("spotify"));
            m.update("spotify", None);
            assert_eq!(current(), None);
        })
    }

    #[test]
    fn a_player_going_quiet_then_away_clears_the_track_and_the_clock() {
        offline(|m| {
            m.update("mpv", Some(Player { duration: 90.0, position: 42.0, name: "mpv".into(), ..player(false, "Clip") }));
            assert_eq!((m.info().title.as_str(), m.app_name().as_deref()), ("Clip", Some("Mpv")));
            assert!(!m.is_playing() && m.elapsed() >= 42.0);
            m.update("mpv", Some(Player { name: "mpv".into(), ..player(false, "") }));
            assert!(!m.has_track() && m.duration() == 0.0 && m.elapsed() == 0.0);
            assert_eq!(m.app_name().as_deref(), Some("Mpv"), "still running: the record says nothing plays, not that it went");
            m.update("mpv", None);
            m.command_reply("mpv", player(true, "Late reply"));
            assert_eq!(m.app_name(), None);
        })
    }

    #[test]
    fn position_reports_rebase_without_invalidating_the_spinning_tray() {
        offline(|m| {
            let count = Rc::new(Cell::new(0));
            let n = count.clone();
            m.on_change(move || n.set(n.get() + 1));
            for i in 0..20 {
                m.update("x", Some(Player { position: f64::from(i) / 20.0, ..player(true, "T") }));
            }
            assert_eq!(count.get(), 1);
            m.update("x", Some(player(false, "T")));
            m.update("x", Some(Player { position: 5.0, ..player(false, "T") }));
            assert_eq!(count.get(), 3);
        })
    }

    #[test]
    fn repeated_empty_reports_leave_the_settled_record_asleep() {
        offline(|m| {
            let count = Rc::new(Cell::new(0));
            let n = count.clone();
            m.on_change(move || n.set(n.get() + 1));
            m.update("x", Some(player(false, "Track")));
            m.update("x", Some(player(false, "")));
            assert_eq!(count.get(), 2);
            m.update("x", Some(player(false, "")));
            m.update("other", Some(player(false, "")));
            assert_eq!(count.get(), 2);
            m.update("x", None);
            assert_eq!(count.get(), 3, "the followed player went away");
            m.update("other", Some(player(false, "Next")));
            assert_eq!(count.get(), 4);
        })
    }

    #[test]
    fn changes_wake_the_clock_but_duplicate_reports_and_stale_art_do_not() {
        offline(|m| {
            let count = Rc::new(Cell::new(0));
            let n = count.clone();
            m.on_change(move || n.set(n.get() + 1));
            let song = Player { art_url: "file:///nonexistent/a.jpg".into(), ..player(false, "T") };
            m.update("x", Some(song.clone()));
            m.update("x", Some(song.clone()));
            assert_eq!(count.get(), 1);
            assert!(!m.set_artwork("other", vec![1]));
            assert_eq!(count.get(), 1);
            assert!(m.set_artwork(&song.art_url, vec![1]));
            assert_eq!(count.get(), 2);
            m.update("x", Some(Player { playing: true, ..song }));
            assert_eq!(count.get(), 3);
            m.update("x", None);
            assert_eq!(count.get(), 4);
        })
    }

    #[test]
    fn a_slow_cover_for_the_previous_track_is_dropped() {
        offline(|m| {
            m.update("x", Some(Player { art_url: "file:///nonexistent/a.jpg".into(), ..player(true, "T") }));
            assert!(m.set_artwork("file:///nonexistent/a.jpg", vec![1, 2, 3]));
            assert!(m.info().artwork.is_some());
            m.update("x", Some(Player { art_url: "file:///nonexistent/b.jpg".into(), ..player(true, "T") }));
            assert!(m.info().artwork.is_none());
            assert!(!m.set_artwork("file:///nonexistent/a.jpg", vec![1]));
        })
    }

    /// A stand-in player on the bus, logging what it is asked to do.
    struct Fake(Arc<Mutex<Vec<String>>>, String);

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Fake {
        fn open_uri(&self, uri: &str) {
            self.0.lock().unwrap().push(format!("OpenUri {uri}"));
        }
        fn play_pause(&self) {
            self.0.lock().unwrap().push("PlayPause".into());
        }
        fn next(&self) {
            self.0.lock().unwrap().push("Next".into());
        }
        fn set_position(&self, track: ObjectPath<'_>, position: i64) {
            self.0.lock().unwrap().push(format!("SetPosition {track} {position}"));
        }
        #[zbus(property)]
        fn playback_status(&self) -> String {
            "Playing".into()
        }
        #[zbus(property)]
        fn position(&self) -> i64 {
            5_000_000
        }
        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            metadata(&self.1)
        }
    }

    async fn connect(address: String) -> zbus::Result<Connection> {
        zbus::connection::Builder::address(address.as_str())?.build().await
    }

    #[test]
    fn legacy_focus_guard_targets_spotify_and_expires() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixListener;
        let socket_path = std::env::temp_dir().join(format!("mo-focus-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&socket_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let path = socket_path.clone();
        let worker = std::thread::spawn(move || guard_spotify_focus(crate::hyprland::HyprlandIpc { socket_path: path }, 20));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut commands = Vec::new();
        while commands.len() < 7 && std::time::Instant::now() < deadline {
            let Ok((mut peer, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            let mut buf = [0u8; 2048];
            let len = peer.read(&mut buf).unwrap();
            let command = std::str::from_utf8(&buf[..len]).unwrap();
            peer.write_all(if command.starts_with("eval ") { b"unknown" } else { b"ok" }).unwrap();
            commands.push(command.to_owned());
        }
        worker.join().unwrap();
        std::fs::remove_file(socket_path).unwrap();
        assert_eq!(commands.len(), 7);
        assert!(commands[2].contains("match:class (?i)^(spotify|com[.]spotify[.]client)$"));
        assert!(commands[3].ends_with("focus_on_activate false"));
        assert!(commands[4].ends_with("no_initial_focus true"));
        assert!(commands[5].ends_with("enable true"));
        assert!(commands[6].ends_with("enable false"));
    }

    #[test]
    fn drops_target_spotify_even_when_another_player_is_active() {
        let Some((mut daemon, address)) = private_bus() else { return };
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(connect(address.clone()));
            let calls = Arc::default();
            let fake = Fake(Arc::clone(&calls), String::new());
            let builder = zbus::connection::Builder::address(address.as_str()).unwrap().name("org.mpris.MediaPlayer2.spotify.instance1").unwrap();
            let _player = futures_lite::future::block_on(builder.serve_at(PATH, fake).unwrap().build()).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.has_track()));
            media.update("spotify.instance1", Some(player(false, "")));
            media.update("browser", Some(player(true, "Song")));
            let link = "https://open.spotify.com/track/7821Yoget43Yx9vonX8DDE?autoplay_ok=1";
            media.play_spotify(overlay_core::spotify::SpotifyDrop::parse(link).unwrap());
            assert!(mainloop::spin_until(Duration::from_secs(5), || !calls.lock().unwrap().is_empty()));
            assert_eq!(*calls.lock().unwrap(), ["OpenUri spotify:track:7821Yoget43Yx9vonX8DDE"]);
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
    }

    #[test]
    fn spotify_metadata_arrives_before_any_window_lookup() {
        let Some((mut daemon, address)) = private_bus() else { return eprintln!("skipped: no dbus-daemon on PATH") };
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(connect(address.clone()));
            let fake = Fake(Arc::default(), String::new());
            let builder = zbus::connection::Builder::address(address.as_str()).unwrap().name("org.mpris.MediaPlayer2.spotify.instance1").unwrap();
            let _player = futures_lite::future::block_on(builder.serve_at(PATH, fake).unwrap().build()).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.has_track()));
            assert!(media.heart.borrow().is_none());
            assert!(!media.can_toggle_like());
            let heart = media.heart.borrow().clone().unwrap();
            assert_eq!(heart.instance, "spotify.instance1");
            heart.target.set(Some(heart::Target::X11(123)));
            assert!(media.can_toggle_like());
            media.update("spotify.instance1", Some(player(false, "")));
            assert!(!media.can_toggle_like());
            media.update("browser", Some(player(true, "Song")));
            assert!(!media.can_toggle_like());
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
    }

    #[test]
    fn follows_a_player_on_the_bus_and_drives_it() {
        let Some((mut daemon, address)) = private_bus() else { return eprintln!("skipped: no dbus-daemon on PATH") };
        let cover = std::env::temp_dir().join(format!("mo-mpris-cover-{}.png", std::process::id()));
        std::fs::write(&cover, b"not really a png").unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(connect(address.clone()));
            let fake = Fake(calls.clone(), format!("file://{}", cover.display()));
            let player = zbus::connection::Builder::address(address.as_str()).unwrap().name("org.mpris.MediaPlayer2.fake.instance1").unwrap();
            let player = futures_lite::future::block_on(player.serve_at(PATH, fake).unwrap().build()).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.info().artwork.is_some()), "no track and cover arrived");
            assert_eq!((media.info().title.as_str(), media.info().artist.as_str()), ("Song", "Band, Guest"));
            assert_eq!(media.info().artwork.unwrap().decode_once(<[u8]>::to_vec), b"not really a png");
            assert_eq!(media.app_name().as_deref(), Some("Fake"));
            assert!(media.is_playing() && media.duration() == 200.0 && media.elapsed() >= 5.0);

            media.toggle();
            media.next();
            media.seek(42.5);
            let log = || calls.lock().unwrap().clone();
            assert!(mainloop::spin_until(Duration::from_secs(5), || log().len() >= 3), "{:?}", log());
            assert_eq!(log(), ["PlayPause", "Next", "SetPosition /track/1 42500000"]);
            // The fake ignores seeks: the record goes back to where the player says it is.
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.elapsed() < 10.0), "the ignored seek stuck");

            drop(player);
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.app_name().is_none()), "the player outlived its quitting");
            assert!(!media.has_track());
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_file(cover);
    }

    #[test]
    fn finds_a_player_that_names_itself_before_it_is_ready() {
        let Some((mut daemon, address)) = private_bus() else { return eprintln!("skipped: no dbus-daemon on PATH") };
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(connect(address.clone()));
            let player = zbus::connection::Builder::address(address.as_str()).unwrap().name("org.mpris.MediaPlayer2.slow").unwrap();
            let player = futures_lite::future::block_on(player.build()).unwrap();
            mainloop::spin(Duration::from_millis(300));
            // Only now does it put up its interface, and it says nothing about it.
            futures_lite::future::block_on(player.object_server().at(PATH, Fake(Arc::default(), String::new()))).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(5), || media.has_track()), "the player was never read again");
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
    }

    #[test]
    fn without_a_bus_nothing_plays() {
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(connect("unix:path=/nonexistent/bus".into()));
            assert!(mainloop::spin_until(Duration::from_secs(2), || media.trouble().is_some()));
            assert!(!media.has_track());
        })
    }
}
