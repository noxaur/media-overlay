//! The default output device's main volume, through Core Audio. Some outputs (HDMI, some interfaces)
//! have no software volume; `level` is None for those.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_audio::{
    kAudioDevicePropertyScopeOutput, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectSystemObject, AudioObjectID, AudioObjectIsPropertySettable, AudioObjectPropertyAddress,
    AudioObjectSetPropertyData,
};
use overlay_core::OutputVolume;

use crate::util::{address, get_property, global_address};

/// 'vmvc', kAudioHardwareServiceDeviceProperty_VirtualMainVolume: the volume the keyboard keys move.
const VIRTUAL_MAIN_VOLUME: u32 = 0x766d_7663;

pub struct SystemVolume;

impl SystemVolume {
    pub fn new() -> SystemVolume {
        SystemVolume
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
        let id = device()?;
        // `v` is the 4-byte float this property holds; reading fails when the output has no volume.
        let mut v = 0f32;
        get_property(id, volume_address(), &mut v).then_some(v as f64)
    }

    fn set(&self, level: f64) {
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
