//! The default output device's main volume, through Core Audio. Some outputs (HDMI, some interfaces)
//! have no software volume; `level` is None for those.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_audio::{
    kAudioDevicePropertyScopeOutput, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, AudioObjectGetPropertyData, AudioObjectHasProperty,
    AudioObjectID, AudioObjectIsPropertySettable, AudioObjectPropertyAddress, AudioObjectSetPropertyData,
};
use overlay_core::OutputVolume;

/// 'vmvc', kAudioHardwareServiceDeviceProperty_VirtualMainVolume: the volume the keyboard keys move.
const VIRTUAL_MAIN_VOLUME: u32 = 0x766d_7663;

pub struct SystemVolume;

impl SystemVolume {
    pub fn new() -> SystemVolume {
        SystemVolume
    }
}

impl Default for SystemVolume {
    fn default() -> Self {
        SystemVolume::new()
    }
}

fn address() -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: VIRTUAL_MAIN_VOLUME,
        mScope: kAudioDevicePropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn device() -> Option<AudioObjectID> {
    let mut id: AudioObjectID = 0;
    let mut size = size_of::<AudioObjectID>() as u32;
    let mut addr = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyDefaultOutputDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    // SAFETY: all pointers are to live locals of the sizes Core Audio is told.
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject as AudioObjectID,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut id).cast::<c_void>(),
        )
    };
    (status == 0 && id != 0).then_some(id)
}

impl OutputVolume for SystemVolume {
    fn level(&self) -> Option<f64> {
        let id = device()?;
        let mut addr = address();
        // SAFETY: as above; `v` is the 4-byte float this property holds.
        unsafe {
            if !AudioObjectHasProperty(id, NonNull::from(&mut addr)) {
                return None;
            }
            let mut v = 0f32;
            let mut size = size_of::<f32>() as u32;
            let status = AudioObjectGetPropertyData(
                id,
                NonNull::from(&mut addr),
                0,
                std::ptr::null(),
                NonNull::from(&mut size),
                NonNull::from(&mut v).cast::<c_void>(),
            );
            (status == 0).then_some(v as f64)
        }
    }

    fn set(&self, level: f64) {
        let Some(id) = device() else { return };
        let mut addr = address();
        // SAFETY: as above.
        unsafe {
            if !AudioObjectHasProperty(id, NonNull::from(&mut addr)) {
                return;
            }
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
