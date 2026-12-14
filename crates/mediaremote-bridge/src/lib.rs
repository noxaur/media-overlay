//! Streams the system's Now Playing state as JSON lines on stdout and accepts commands on stdin.
//!
//! MediaRemote only answers Apple-signed processes on macOS 15.4+, so this library is loaded into
//! /usr/bin/perl (see scripts/bundle.sh and overlay-mac's media.rs) rather than into the app itself.
//!
//! Output: `{"type":"ready"}`, then `{"type":"info",...}` on every change and every two seconds.
//! Input, one per line: `toggle`, `play`, `pause`, `next`, `previous`, `seek <seconds>`.
#![cfg(target_os = "macos")]

use std::ffi::{c_void, CString};
use std::io::{BufRead, Write};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use base64::Engine;
use block2::{DynBlock, RcBlock};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSData, NSDate, NSDictionary, NSNotificationCenter, NSNumber, NSOperationQueue, NSString, NSTimer};
use serde_json::{json, Map, Value};

type InfoBlock = DynBlock<dyn Fn(*const c_void)>;
type PidBlock = DynBlock<dyn Fn(i32)>;
type PlayingBlock = DynBlock<dyn Fn(u8)>;

#[derive(Clone, Copy)]
struct MediaRemote {
    get_info: unsafe extern "C" fn(*const c_void, *const InfoBlock),
    register: unsafe extern "C" fn(*const c_void),
    send_command: unsafe extern "C" fn(i32, *const c_void) -> u8,
    set_elapsed: unsafe extern "C" fn(f64),
    get_pid: unsafe extern "C" fn(*const c_void, *const PidBlock),
    get_is_playing: unsafe extern "C" fn(*const c_void, *const PlayingBlock),
}

static MR: OnceLock<MediaRemote> = OnceLock::new();
static REFRESH_QUEUED: AtomicBool = AtomicBool::new(false);
static LAST_ARTWORK: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn emit(obj: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, obj);
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn fail(message: &str) -> ! {
    emit(&json!({"type": "error", "message": message}));
    std::process::exit(1);
}

/// Looks up a symbol and reinterprets it as the function type `F`.
///
/// # Safety
/// `F` must be the symbol's real signature.
unsafe fn symbol<F: Copy>(lib: *mut c_void, name: &str) -> Option<F> {
    let c = CString::new(name).ok()?;
    let p = libc::dlsym(lib, c.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy::<*mut c_void, F>(&p))
}

fn load() -> MediaRemote {
    // SAFETY: the signatures below are MediaRemote's (as the Objective-C bridge declared them).
    unsafe {
        let path = CString::new("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote").unwrap();
        let lib = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            fail("MediaRemote not found");
        }
        let all = (|| {
            Some(MediaRemote {
                get_info: symbol(lib, "MRMediaRemoteGetNowPlayingInfo")?,
                register: symbol(lib, "MRMediaRemoteRegisterForNowPlayingNotifications")?,
                send_command: symbol(lib, "MRMediaRemoteSendCommand")?,
                set_elapsed: symbol(lib, "MRMediaRemoteSetElapsedTime")?,
                get_pid: symbol(lib, "MRMediaRemoteGetNowPlayingApplicationPID")?,
                get_is_playing: symbol(lib, "MRMediaRemoteGetNowPlayingApplicationIsPlaying")?,
            })
        })();
        all.unwrap_or_else(|| fail("MediaRemote symbols missing"))
    }
}

fn main_queue() -> *const c_void {
    DispatchQueue::main() as *const DispatchQueue as *const c_void
}

/// What one Now Playing dictionary says, copied out so it can outlive the callback.
struct Snapshot {
    fields: Map<String, Value>,
    artwork: Vec<u8>,
}

/// Only strings, numbers and dates make it to the JSON; anything else is null.
fn clean(v: Option<Retained<AnyObject>>) -> Value {
    let Some(v) = v else { return Value::Null };
    if let Some(d) = v.downcast_ref::<NSDate>() {
        return json!(d.timeIntervalSince1970());
    }
    if let Some(s) = v.downcast_ref::<NSString>() {
        return json!(s.to_string());
    }
    if let Some(n) = v.downcast_ref::<NSNumber>() {
        return json!(n.doubleValue());
    }
    Value::Null
}

/// # Safety
/// `ptr` is null or a live CFDictionary (an NSDictionary) for the duration of the call.
unsafe fn snapshot(ptr: *const c_void) -> Snapshot {
    let mut fields = Map::new();
    let mut artwork = Vec::new();
    if let Some(dict) = (ptr as *const NSDictionary<NSString, AnyObject>).as_ref() {
        let get = |k: &str| dict.objectForKey(&NSString::from_str(k));
        for (name, key) in [
            ("title", "kMRMediaRemoteNowPlayingInfoTitle"),
            ("artist", "kMRMediaRemoteNowPlayingInfoArtist"),
            ("album", "kMRMediaRemoteNowPlayingInfoAlbum"),
            ("duration", "kMRMediaRemoteNowPlayingInfoDuration"),
            ("elapsed", "kMRMediaRemoteNowPlayingInfoElapsedTime"),
            ("rate", "kMRMediaRemoteNowPlayingInfoPlaybackRate"),
            ("timestamp", "kMRMediaRemoteNowPlayingInfoTimestamp"),
        ] {
            fields.insert(name.to_string(), clean(get(key)));
        }
        if let Some(art) = get("kMRMediaRemoteNowPlayingInfoArtworkData") {
            if let Some(data) = art.downcast_ref::<NSData>() {
                artwork = data.to_vec();
            }
        }
    }
    Snapshot { fields, artwork }
}

/// Asks for the Now Playing state. Notifications arrive in bursts (a track change says four things at once), so
/// the asking waits for the turn of the main queue that is already queued to run and answers them all once.
fn refresh() {
    if !REFRESH_QUEUED.swap(true, Ordering::Relaxed) {
        DispatchQueue::main().exec_async(|| {
            REFRESH_QUEUED.store(false, Ordering::Relaxed);
            fetch();
        });
    }
}

fn fetch() {
    let mr = *MR.get().expect("loaded");
    let q = main_queue();
    let info_block = RcBlock::new(move |dict: *const c_void| {
        // SAFETY: the dictionary is alive for this callback; everything is copied out before it returns.
        let snap = Rc::new(unsafe { snapshot(dict) });
        let pid_block = RcBlock::new(move |pid: i32| {
            let snap = snap.clone();
            let playing_block = RcBlock::new(move |playing: u8| finish(&snap, pid, playing != 0));
            // SAFETY: valid queue and block; MediaRemote copies the block.
            unsafe { (mr.get_is_playing)(q, &*playing_block) };
        });
        // SAFETY: as above.
        unsafe { (mr.get_pid)(q, &*pid_block) };
    });
    // SAFETY: as above.
    unsafe { (mr.get_info)(q, &*info_block) };
}

fn finish(snap: &Snapshot, pid: i32, playing: bool) {
    let mut out = snap.fields.clone();
    out.insert("type".into(), json!("info"));
    out.insert("pid".into(), json!(pid));
    out.insert("playing".into(), json!(playing));
    let app = (pid > 0).then(|| NSRunningApplication::runningApplicationWithProcessIdentifier(pid)).flatten();
    out.insert("app".into(), app.as_ref().and_then(|a| a.localizedName()).map(|n| json!(n.to_string())).unwrap_or(Value::Null));
    out.insert(
        "bundle".into(),
        app.as_ref().and_then(|a| a.bundleIdentifier()).map(|n| json!(n.to_string())).unwrap_or(Value::Null),
    );

    update_artwork(&mut out, &snap.artwork, &mut LAST_ARTWORK.lock().unwrap());
    emit(&Value::Object(out));
}

/// Omission keeps the previous cover in the app. An empty string clears it.
fn update_artwork(out: &mut Map<String, Value>, bytes: &[u8], last: &mut Vec<u8>) {
    if bytes.is_empty() || !out.get("title").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        last.clear();
        out.insert("artwork".into(), json!(""));
    } else if bytes != last.as_slice() {
        out.insert("artwork".into(), json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
        last.clear();
        last.extend_from_slice(bytes);
    }
}

#[test]
fn cover_updates_follow_the_bytes_and_survive_empty_now_playing() {
    let mut last = Vec::new();
    let mut update = |title: Option<&str>, bytes: &[u8]| {
        let mut out = Map::new();
        if let Some(title) = title {
            out.insert("title".into(), json!(title));
        }
        update_artwork(&mut out, bytes, &mut last);
        out.remove("artwork")
    };
    assert_eq!(update(Some("First"), b"abc"), Some(json!("YWJj")));
    assert_eq!(update(Some("First"), b"abc"), None);
    assert_eq!(update(Some("First"), b"def"), Some(json!("ZGVm")));
    assert_eq!(update(Some("Second"), b""), Some(json!("")));
    assert_eq!(update(Some("Second"), b"def"), Some(json!("ZGVm")));
    assert_eq!(update(None, b""), Some(json!("")));
    assert_eq!(update(Some("Second"), b"def"), Some(json!("ZGVm")));
}

fn handle(line: &str) {
    let mr = *MR.get().expect("loaded");
    let mut parts = line.split(' ');
    let cmd = parts.next().unwrap_or("");
    // MRCommand values: 0 play, 1 pause, 2 toggle, 4 next, 5 previous.
    // SAFETY: a null userInfo is allowed.
    unsafe {
        match cmd {
            "toggle" => drop((mr.send_command)(2, std::ptr::null())),
            "play" => drop((mr.send_command)(0, std::ptr::null())),
            "pause" => drop((mr.send_command)(1, std::ptr::null())),
            "next" => drop((mr.send_command)(4, std::ptr::null())),
            "previous" => drop((mr.send_command)(5, std::ptr::null())),
            "seek" => {
                if let Some(s) = parts.next().and_then(|s| s.parse::<f64>().ok()) {
                    (mr.set_elapsed)(s)
                }
            }
            _ => {}
        }
    }
    // Give the player a moment to apply it, then report.
    let when = DispatchTime::try_from(Duration::from_millis(150)).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, refresh);
}

/// Called from perl via `DynaLoader::dl_install_xsub`; the XS arguments are ignored. Never returns.
#[no_mangle]
pub extern "C" fn mediaremote_bridge_run() {
    let mr = *MR.get_or_init(load);
    // SAFETY: the main queue is valid for the life of the process.
    unsafe { (mr.register)(main_queue()) };

    let center = NSNotificationCenter::defaultCenter();
    let on_main = Some(NSOperationQueue::mainQueue());
    for name in [
        "kMRMediaRemoteNowPlayingInfoDidChangeNotification",
        "kMRMediaRemoteNowPlayingApplicationDidChangeNotification",
        "kMRMediaRemoteNowPlayingApplicationIsPlayingDidChangeNotification",
        "kMRMediaRemoteNowPlayingApplicationPlaybackStateDidChangeNotification",
    ] {
        let block = RcBlock::new(|_n: NonNull<objc2_foundation::NSNotification>| refresh());
        // SAFETY: the block is retained by the center; the observer lives for the whole process.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(&NSString::from_str(name)), None, on_main.as_deref(), &block)
        };
        std::mem::forget(token);
    }

    // Belt and braces: some players are lazy with notifications.
    let tick = RcBlock::new(|_t: NonNull<NSTimer>| refresh());
    let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(2.0, true, &tick) };
    std::mem::forget(timer);

    std::thread::spawn(|| {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let line = line.trim().to_string();
            DispatchQueue::main().exec_async(move || handle(&line));
        }
        // The app went away.
        std::process::exit(0);
    });

    emit(&json!({"type": "ready"}));
    refresh();
    objc2_core_foundation::CFRunLoop::run();
}
