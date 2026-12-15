//! The default output device's main volume, through Core Audio. Some outputs (HDMI, some interfaces)
//! have no software volume; `level` is None for those.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;

use objc2_core_audio::{
    kAudioDevicePropertyScopeOutput, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectSystemObject, AudioObjectAddPropertyListenerBlock,
    AudioObjectID, AudioObjectIsPropertySettable, AudioObjectPropertyAddress, AudioObjectRemovePropertyListenerBlock, AudioObjectSetPropertyData,
};
use overlay_core::OutputVolume;

use crate::util::{address, get_property, global_address};

/// 'vmvc', kAudioHardwareServiceDeviceProperty_VirtualMainVolume: the volume the keyboard keys move.
const VIRTUAL_MAIN_VOLUME: u32 = 0x766d_7663;

struct Listener {
    id: AudioObjectID,
    address: AudioObjectPropertyAddress,
    block: RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>,
}

impl Listener {
    fn watch(id: AudioObjectID, mut address: AudioObjectPropertyAddress, dirty: Arc<AtomicBool>) -> Option<Self> {
        let block = RcBlock::new(move |_: u32, _: NonNull<AudioObjectPropertyAddress>| dirty.store(true, Ordering::Release));
        // SAFETY: Core Audio copies the block, and we retain it for matching removal.
        let result = unsafe {
            AudioObjectAddPropertyListenerBlock(
                id,
                NonNull::from(&mut address),
                Some(DispatchQueue::main()),
                &*block as *const DynBlock<_> as *mut DynBlock<_>,
            )
        };
        (result == 0).then_some(Self { id, address, block })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: Same object, property, queue and block as the successful registration.
        unsafe {
            AudioObjectRemovePropertyListenerBlock(
                self.id,
                NonNull::from(&mut self.address),
                Some(DispatchQueue::main()),
                &*self.block as *const DynBlock<_> as *mut DynBlock<_>,
            );
        }
    }
}

pub struct SystemVolume {
    dirty: Arc<AtomicBool>,
    cached: Cell<Option<f64>>,
    output: Option<Listener>,
    volume: RefCell<Option<Listener>>,
}

impl SystemVolume {
    pub fn new() -> SystemVolume {
        let dirty = Arc::new(AtomicBool::new(true));
        let output =
            Listener::watch(kAudioObjectSystemObject as AudioObjectID, global_address(kAudioHardwarePropertyDefaultOutputDevice), dirty.clone());
        Self { dirty, output, cached: Cell::new(None), volume: RefCell::new(None) }
    }
}

impl Default for SystemVolume {
    fn default() -> Self {
        Self::new()
    }
}

fn volume_address() -> AudioObjectPropertyAddress {
    address(VIRTUAL_MAIN_VOLUME, kAudioDevicePropertyScopeOutput)
}

fn device() -> Option<AudioObjectID> {
    let mut id: AudioObjectID = 0;
    let system = kAudioObjectSystemObject as AudioObjectID;
    (get_property(system, global_address(kAudioHardwarePropertyDefaultOutputDevice), &mut id) && id != 0).then_some(id)
}

impl OutputVolume for SystemVolume {
    fn level(&self) -> Option<f64> {
        // Skip round trips to coreaudiod only when both listeners are active. On
        // unsupported outputs or a failed read, retry on the controller's next poll.
        let mut watch = self.volume.borrow_mut();
        if !self.dirty.swap(false, Ordering::AcqRel) && self.output.is_some() && watch.is_some() && self.cached.get().is_some() {
            return self.cached.get();
        }
        self.cached.set(None);
        let id = device()?;
        if watch.as_ref().is_none_or(|w| w.id != id) {
            *watch = Listener::watch(id, volume_address(), self.dirty.clone());
        }
        // `v` is the 4-byte float this property holds; reading fails when the output has no volume.
        let mut v = 0f32;
        let value = get_property(id, volume_address(), &mut v).then_some(v as f64);
        self.cached.set(value);
        value
    }

    fn set(&self, level: f64) {
        self.dirty.store(true, Ordering::Release);
        let Some(id) = device() else { return };
        let mut addr = volume_address();
        // SAFETY: a live address, and sizes Core Audio is told.
        unsafe {
            let mut settable = 0u8;
            if AudioObjectIsPropertySettable(id, NonNull::from(&mut addr), NonNull::from(&mut settable)) != 0 || settable == 0 {
                return;
            }
            let mut v = level.clamp(0.0, 1.0) as f32;
            AudioObjectSetPropertyData(
                id,
                NonNull::from(&mut addr),
                0,
                std::ptr::null(),
                size_of::<f32>() as u32,
                NonNull::from(&mut v).cast::<c_void>(),
            );
        }
    }
}
