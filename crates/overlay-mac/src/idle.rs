//! The app has one display link on the main run loop. Only the wake flag
//! and a preallocated dispatch source cross into the Core Audio callback.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use dispatch2::{DispatchObject, DispatchQueue, DispatchRetained, DispatchSource};
use objc2::rc::Weak;
use objc2_quartz_core::CADisplayLink;

thread_local! {
    static LINK: RefCell<Option<Weak<CADisplayLink>>> = const { RefCell::new(None) };
}

struct WakeGate(AtomicBool);

impl WakeGate {
    fn confirm_idle(&self, idle: bool) -> bool {
        self.0.swap(idle, Ordering::AcqRel) && idle
    }

    fn disarm(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

static GATE: WakeGate = WakeGate(AtomicBool::new(false));

pub fn register(link: &CADisplayLink) {
    LINK.with(|slot| slot.replace(Some(Weak::from(link))));
    GATE.disarm();
}

pub fn wake() {
    GATE.disarm();
    LINK.with(|slot| {
        if let Some(link) = slot.borrow().as_ref().and_then(Weak::load) {
            if link.isPaused() {
                link.setPaused(false);
            }
        }
    });
}

/// Arm one frame before sleeping. Sound arriving between reading the ring
/// and arming is then either sampled next frame or triggers the wake source.
pub fn set_idle(link: &CADisplayLink, idle: bool) {
    if GATE.confirm_idle(idle) {
        link.setPaused(true);
    }
}

pub struct AudioWake(DispatchRetained<DispatchSource>);

impl AudioWake {
    pub fn new() -> Self {
        extern "C" fn resume(_: *mut std::ffi::c_void) {
            wake();
        }
        // SAFETY: DATA_OR takes zero handle and mask. The static handler
        // runs on the main queue and needs no borrowed context.
        let source = unsafe {
            DispatchSource::new(
                (&raw const dispatch2::_dispatch_source_type_data_or).cast_mut(),
                0,
                0,
                Some(DispatchQueue::main()),
            )
        };
        source.set_event_handler_f(resume);
        source.activate();
        Self(source)
    }

    pub fn sound(&self) {
        if GATE.disarm() {
            self.0.merge_data(1);
        }
    }
}

#[test]
fn sound_between_quiet_frames_prevents_sleep_and_coalesces_wakes() {
    let gate = WakeGate(AtomicBool::new(false));
    assert!(!gate.confirm_idle(true));
    assert!(gate.disarm());
    assert!(!gate.disarm());
    assert!(!gate.confirm_idle(true));
    assert!(gate.confirm_idle(true));
    assert!(gate.disarm());
    assert!(!gate.confirm_idle(true));
    assert!(!gate.confirm_idle(false));
    assert!(!gate.disarm());
}
