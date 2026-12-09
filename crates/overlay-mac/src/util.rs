//! Small conversions and helpers shared by the adapters.

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSEvent};
use objc2_foundation::{NSArray, NSPoint, NSRect};
use overlay_core::geom::{pt, Point, Rect};
use overlay_core::KeyPress;

/// The adapters only run on the main thread; the core never calls them from anywhere else.
pub fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("Media Overlay's macOS adapter must run on the main thread")
}

pub fn point(p: NSPoint) -> Point {
    pt(p.x, p.y)
}

pub fn ns_point(p: Point) -> NSPoint {
    NSPoint::new(p.x, p.y)
}

pub fn rect(r: NSRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

/// Same key mapping as the Swift version: 49 space, 53 escape, 123/124 arrows.
pub fn key_press(e: &NSEvent) -> KeyPress {
    match e.keyCode() {
        49 => KeyPress::Space,
        53 => KeyPress::Escape,
        123 => KeyPress::Left,
        124 => KeyPress::Right,
        _ => KeyPress::Character(e.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default()),
    }
}

pub fn is_dark(appearance: &NSAppearance) -> bool {
    // SAFETY: the two name constants are plain NSString globals.
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    appearance.bestMatchFromAppearancesWithNames(&names).is_some_and(|n| &*n == unsafe { NSAppearanceNameDarkAqua })
}

/// Lets a main-thread-only closure ride through GCD's `Send` bound. It only ever runs on the main queue.
struct MainOnly<F>(F);
// SAFETY: constructed and consumed on the main thread only (see `on_main`/`on_main_after`).
unsafe impl<F> Send for MainOnly<F> {}

impl<F: FnOnce()> MainOnly<F> {
    fn run(self) {
        (self.0)()
    }
}

/// Runs `f` on the main queue on a later turn of the run loop.
pub fn on_main(f: impl FnOnce() + 'static) {
    let f = MainOnly(f);
    DispatchQueue::main().exec_async(move || f.run());
}

/// Runs `f` on the main queue after `seconds`.
pub fn on_main_after(seconds: f64, f: impl FnOnce() + 'static) {
    let f = MainOnly(f);
    let when = DispatchTime::try_from(std::time::Duration::from_secs_f64(seconds.max(0.0))).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, move || f.run());
}

/// Shows a warning with one button and waits until it is dismissed.
pub fn alert(title: &str, text: &str) {
    let mtm = mtm();
    let alert = objc2_app_kit::NSAlert::new(mtm);
    alert.setAlertStyle(objc2_app_kit::NSAlertStyle::Critical);
    alert.setMessageText(&objc2_foundation::NSString::from_str(title));
    alert.setInformativeText(&objc2_foundation::NSString::from_str(text));
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    alert.runModal();
}
