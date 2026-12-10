//! Small conversions and helpers shared by the adapters.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreen,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowStyleMask,
};
use objc2_core_audio::{
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, AudioObjectGetPropertyData, AudioObjectID,
    AudioObjectPropertyAddress,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize};
use overlay_core::geom::{pt, Point, Rect};
use overlay_core::platform::{with_input, InputRef};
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

pub struct PanelIvars {
    /// Gets the keys typed while the panel is key (the dropdown; the overlay's view takes its own).
    pub input: RefCell<Option<InputRef>>,
}

define_class!(
    /// A borderless, transparent, non-activating panel that may sit partly off screen: the record's window and the dropdown.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOPanel"]
    #[ivars = PanelIvars]
    pub struct Panel;

    unsafe impl NSObjectProtocol for Panel {}

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        // Lets the disc slide past the screen edge when stashed.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, rect: NSRect, _screen: Option<&NSScreen>) -> NSRect {
            rect
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            if self.send_key(key_press(e)) != Some(true) {
                let _: () = unsafe { msg_send![super(self), keyDown: e] };
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.send_key(KeyPress::Escape);
        }
    }
);

impl Panel {
    /// A panel `size` big, floating at `level` and on every space; `extra` is what else its collection behaviour has.
    pub fn new(mtm: MainThreadMarker, size: NSSize, shadow: bool, level: NSWindowLevel, extra: NSWindowCollectionBehavior) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(PanelIvars { input: RefCell::new(None) });
        let panel: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: NSRect::new(NSPoint::ZERO, size),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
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
        panel
    }

    pub fn send_key(&self, k: KeyPress) -> Option<bool> {
        let input = self.ivars().input.borrow().clone();
        with_input(&input, |h| h.key(k))
    }
}

define_class!(
    /// One closure as an Objective-C target: AppKit and Core Animation call `fire:` on it (a menu row, the status
    /// button, the display link) and it runs the closure with the sender. Controls hold their target weakly,
    /// so whoever sets one keeps it alive.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOTarget"]
    #[ivars = Box<dyn Fn(Option<&AnyObject>)>]
    pub struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: Option<&AnyObject>) {
            (self.ivars())(sender);
        }
    }
);

impl Target {
    pub fn new(mtm: MainThreadMarker, f: impl Fn(Option<&AnyObject>) + 'static) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(Box::new(f));
        unsafe { msg_send![super(this), init] }
    }
}

/// The address of a property of an audio object in `scope`, main element.
pub fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

/// The address of a property of an audio object in the global scope, main element.
pub fn global_address(selector: u32) -> AudioObjectPropertyAddress {
    address(selector, kAudioObjectPropertyScopeGlobal)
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
