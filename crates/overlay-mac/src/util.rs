//! Small conversions and helpers shared by the adapters.

use std::ffi::c_void;
use std::ptr::NonNull;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSColor, NSEvent, NSPanel, NSWindowCollectionBehavior, NSWindowLevel,
};
use objc2_core_audio::{
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, AudioObjectGetPropertyData, AudioObjectID,
    AudioObjectPropertyAddress,
};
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

/// Initialises a freshly allocated NSPanel subclass, borderless and non-activating, `size` big.
macro_rules! new_panel {
    ($this:expr, $size:expr) => {
        unsafe {
            objc2::msg_send![
                super($this),
                initWithContentRect: objc2_foundation::NSRect::new(objc2_foundation::NSPoint::ZERO, $size),
                styleMask: objc2_app_kit::NSWindowStyleMask::Borderless | objc2_app_kit::NSWindowStyleMask::NonactivatingPanel,
                backing: objc2_app_kit::NSBackingStoreType::Buffered,
                defer: false
            ]
        }
    };
}
pub(crate) use new_panel;

/// Makes `panel` transparent and non-activating, floating at `level` and on every space; `extra` is what else its
/// collection behaviour has.
pub fn style_panel(panel: &NSPanel, shadow: bool, level: NSWindowLevel, extra: NSWindowCollectionBehavior) {
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(shadow);
    panel.setLevel(level);
    panel.setFloatingPanel(true);
    panel.setHidesOnDeactivate(false);
    panel.setMovable(false);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | extra,
    );
    // The window object outlives hide/show; AppKit must not free it on close.
    unsafe { panel.setReleasedWhenClosed(false) };
}

/// The address of a property of an audio object in the global scope, main element.
pub fn global_address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Reads the property at `addr` of `object` into `out`, which must be the type the property holds.
/// False when Core Audio says no.
pub fn get_property<T>(object: AudioObjectID, mut addr: AudioObjectPropertyAddress, out: &mut T) -> bool {
    let mut size = size_of::<T>() as u32;
    // SAFETY: all pointers are to live locals of the sizes Core Audio is told.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(out).cast::<c_void>(),
        )
    };
    status == 0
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
