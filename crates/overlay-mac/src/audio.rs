//! Listens to everything the Mac plays through a Core Audio process tap (macOS 14.2+),
//! so the scribble can react to Spotify, YouTube or anything else.
//! The first start asks for "System Audio Recording" permission; until granted the samples are silent.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use block2::{DynBlock, RcBlock};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_core_audio::{
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceIsStackedKey, kAudioAggregateDeviceMainSubDeviceKey,
    kAudioAggregateDeviceNameKey, kAudioAggregateDeviceSubDeviceListKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceUID,
    kAudioHardwarePropertyDefaultSystemOutputDevice,
    kAudioObjectSystemObject, kAudioObjectUnknown, kAudioSubDeviceUIDKey, kAudioSubTapDriftCompensationKey,
    kAudioSubTapUIDKey, kAudioTapPropertyFormat, AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID,
    AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice,
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectAddPropertyListenerBlock, AudioObjectRemovePropertyListenerBlock, AudioObjectID, AudioObjectPropertyAddress,
    CATapDescription, CATapMuteBehavior,
};
use objc2_core_audio_types::{
    kAudioFormatFlagIsNonInterleaved, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
};
use objc2_core_foundation::{CFDictionary, CFRetained, CFString};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};
use overlay_core::{AudioSource, SampleRing, Trouble};

use crate::util::{get_property, global_address};

struct TapState {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
}

/// State shared with the audio thread and the control queue.
struct Shared {
    ring: SampleRing,
    wake: crate::idle::AudioWake,
    sample_rate: AtomicU64,
    state: Mutex<TapState>,
    /// What went wrong last time listening started (`TROUBLE_*`), written on the control queue.
    trouble: AtomicU8,
}

pub struct ProcessTapAudio {
    shared: Arc<Shared>,
    control: DispatchRetained<DispatchQueue>,
    // Kept alive for as long as the listener is registered.
    listener: RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>,
}

impl Default for ProcessTapAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessTapAudio {
    pub fn new() -> ProcessTapAudio {
        let shared = Arc::new(Shared {
            ring: SampleRing::new(),
            wake: crate::idle::AudioWake::new(),
            sample_rate: AtomicU64::new(48_000f64.to_bits()),
            state: Mutex::new(TapState { tap: kAudioObjectUnknown, aggregate: kAudioObjectUnknown, proc_id: None }),
            trouble: AtomicU8::new(TROUBLE_NONE),
        });
        let control = DispatchQueue::new("media-overlay.tap-control", None);

        // Starting the tap can block until the user answers the System Audio Recording prompt,
        // so it never runs on the main thread.
        {
            let s = shared.clone();
            control.exec_async(move || s.start());
        }

        // Follow the output when you switch to headphones, AirPods, etc.
        let (s, c) = (Arc::downgrade(&shared), control.clone());
        let listener = RcBlock::new(move |_n: u32, _addrs: NonNull<AudioObjectPropertyAddress>| {
            let Some(s) = s.upgrade() else { return };
            c.exec_async(move || {
                s.stop();
                s.start();
            });
        });
        let mut addr = global_address(kAudioHardwarePropertyDefaultSystemOutputDevice);
        // SAFETY: the block is kept alive in `_listener`; the address is a live local.
        unsafe {
            AudioObjectAddPropertyListenerBlock(
                kAudioObjectSystemObject as AudioObjectID,
                NonNull::from(&mut addr),
                Some(DispatchQueue::main()),
                &*listener as *const DynBlock<_> as *mut DynBlock<_>,
            );
        }
        ProcessTapAudio { shared, control, listener }
    }
}

impl Drop for ProcessTapAudio {
    fn drop(&mut self) {
        // Unregister on the same main queue before draining pending restarts.
        // Otherwise a device switch can reopen the tap after its owner exits.
        let mut addr = global_address(kAudioHardwarePropertyDefaultSystemOutputDevice);
        // SAFETY: the object, address, queue and live block match registration.
        unsafe {
            AudioObjectRemovePropertyListenerBlock(
                kAudioObjectSystemObject as AudioObjectID,
                NonNull::from(&mut addr),
                Some(DispatchQueue::main()),
                &*self.listener as *const DynBlock<_> as *mut DynBlock<_>,
            );
        }
        let s = self.shared.clone();
        self.control.exec_sync(move || s.stop());
    }
}

impl AudioSource for ProcessTapAudio {
    fn spectrum(&self) -> Option<Box<dyn overlay_core::analyzer::Spectrum>> {
        crate::spectrum::create()
    }

    fn sample_rate(&self) -> f64 {
        f64::from_bits(self.shared.sample_rate.load(Ordering::Relaxed))
    }

    fn sample_ring(&self) -> Option<&SampleRing> {
        Some(&self.shared.ring)
    }

    fn latest_samples(&self, dst: &mut [f32]) {
        self.shared.ring.latest(dst);
    }

    fn trouble(&self) -> Option<Trouble> {
        match self.shared.trouble.load(Ordering::Relaxed) {
            TROUBLE_TAP => Some(Trouble::TapFailed),
            TROUBLE_NO_OUTPUT => Some(Trouble::NoOutput),
            _ => None,
        }
    }

    /// Until System Audio Recording is allowed, the tap runs but hands over only zeros.
    fn silence_may_mean_deaf(&self) -> bool {
        true
    }
}

const TROUBLE_NONE: u8 = 0;
const TROUBLE_TAP: u8 = 1;
const TROUBLE_NO_OUTPUT: u8 = 2;

impl Shared {
    fn start(self: &Arc<Self>) {
        let mut st = self.state.lock().unwrap();
        self.trouble.store(TROUBLE_NONE, Ordering::Relaxed);

        // A stereo global tap that excludes nothing: all system audio, still played, private to us.
        let description = unsafe {
            CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &NSArray::new())
        };
        let uuid = NSUUID::new();
        unsafe {
            description.setUUID(&uuid);
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
            description.setPrivate(true);
            description.setName(&NSString::from_str("Media Overlay"));
        }
        // SAFETY: valid description, live out pointer.
        if unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut st.tap) } != 0 {
            eprintln!("system audio tap unavailable");
            self.trouble.store(TROUBLE_TAP, Ordering::Relaxed);
            st.tap = kAudioObjectUnknown;
            return;
        }

        let mut asbd = AudioStreamBasicDescription {
            mSampleRate: 0.0,
            mFormatID: 0,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 0,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 0,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        // `asbd` is the struct this property holds; when it can't be read it stays zero and the defaults below apply.
        get_property(st.tap, global_address(kAudioTapPropertyFormat), &mut asbd);
        let rate = if asbd.mSampleRate > 0.0 { asbd.mSampleRate } else { 48_000.0 };
        self.sample_rate.store(rate.to_bits(), Ordering::Relaxed);
        let channels = (asbd.mChannelsPerFrame as usize).max(1);
        let interleaved = asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved == 0;

        let Some(output_uid) = default_output_uid() else {
            self.trouble.store(TROUBLE_NO_OUTPUT, Ordering::Relaxed);
            return;
        };
        let aggregate = aggregate_description(&output_uid, &uuid.UUIDString().to_string());
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged.
        let cf: &CFDictionary = unsafe { &*(Retained::as_ptr(&aggregate) as *const CFDictionary) };
        if unsafe { AudioHardwareCreateAggregateDevice(cf, NonNull::from(&mut st.aggregate)) } != 0 {
            eprintln!("could not create the tap's aggregate device");
            self.trouble.store(TROUBLE_TAP, Ordering::Relaxed);
            st.aggregate = kAudioObjectUnknown;
            return;
        }

        let me = self.clone();
        let block = RcBlock::new(
            move |_now: NonNull<AudioTimeStamp>,
                  input: NonNull<AudioBufferList>,
                  _in_time: NonNull<AudioTimeStamp>,
                  _out: NonNull<AudioBufferList>,
                  _out_time: NonNull<AudioTimeStamp>| {
                // SAFETY: Core Audio hands a valid list for the duration of the call.
                if unsafe { feed(&me.ring, input, interleaved, channels) } {
                    me.wake.sound();
                }
            },
        );
        // SAFETY: Core Audio copies the block. With no dispatch queue it calls feed
        // directly on the audio thread. The callback must not allocate or lock.
        let status = unsafe {
            AudioDeviceCreateIOProcIDWithBlock(
                NonNull::from(&mut st.proc_id),
                st.aggregate,
                None,
                &*block as *const DynBlock<_> as *mut DynBlock<_>,
            )
        };
        if status != 0 || unsafe { AudioDeviceStart(st.aggregate, st.proc_id) } != 0 {
            eprintln!("could not start listening to system audio");
            self.trouble.store(TROUBLE_TAP, Ordering::Relaxed);
        }
    }

    fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        // SAFETY: ids came from the matching create calls.
        unsafe {
            if st.aggregate != kAudioObjectUnknown {
                AudioDeviceStop(st.aggregate, st.proc_id);
                if st.proc_id.is_some() {
                    AudioDeviceDestroyIOProcID(st.aggregate, st.proc_id);
                }
                AudioHardwareDestroyAggregateDevice(st.aggregate);
            }
            if st.tap != kAudioObjectUnknown {
                AudioHardwareDestroyProcessTap(st.tap);
            }
        }
        st.proc_id = None;
        st.aggregate = kAudioObjectUnknown;
        st.tap = kAudioObjectUnknown;
    }
}

/// Mixes the first two channels down to mono into the ring.
///
/// # Safety
/// `input` must point to a valid `AudioBufferList` with `mNumberBuffers` buffers.
unsafe fn feed(ring: &SampleRing, input: NonNull<AudioBufferList>, interleaved: bool, channels: usize) -> bool {
    let list = input.as_ptr();
    let count = (*list).mNumberBuffers as usize;
    let buffers = (*list).mBuffers.as_ptr();
    if count == 0 {
        return false;
    }
    let first = &*buffers;
    let Some(d0) = NonNull::new(first.mData as *mut f32) else { return false };
    let d0 = d0.as_ptr();
    let mut audible = false;
    if interleaved || count == 1 {
        let ch = if interleaved { channels } else { 1 };
        let frames = first.mDataByteSize as usize / 4 / ch;
        let mixed = ch.min(2);
        ring.append_block((0..frames).map(|f| {
            let mut s = 0.0;
            for c in 0..mixed {
                s += *d0.add(f * ch + c);
            }
            audible |= s != 0.0;
            s / mixed as f32
        }));
    } else {
        let d1 = (&*buffers.add(1)).mData as *mut f32;
        let d1 = if d1.is_null() { d0 } else { d1 };
        let frames = first.mDataByteSize as usize / 4;
        ring.append_block((0..frames).map(|f| {
            let sample = (*d0.add(f) + *d1.add(f)) * 0.5;
            audible |= sample != 0.0;
            sample
        }));
    }
    audible
}

fn cstr(s: &std::ffi::CStr) -> Retained<NSString> {
    NSString::from_str(s.to_str().unwrap_or_default())
}

/// The dictionary Core Audio wants for a private aggregate device made of the output plus the tap.
fn aggregate_description(output_uid: &str, tap_uuid: &str) -> Retained<NSDictionary<NSString, AnyObject>> {
    let yes = NSNumber::new_bool(true);
    let no = NSNumber::new_bool(false);
    let out = NSString::from_str(output_uid);
    let name = NSString::from_str("Media Overlay Tap");
    let uid = NSString::from_str(&NSUUID::new().UUIDString().to_string());

    let sub = NSDictionary::from_slices(&[&*cstr(kAudioSubDeviceUIDKey)], &[&*out as &AnyObject]);
    let subs = NSArray::from_slice(&[&*sub]);
    let tap = NSDictionary::from_slices(
        &[&*cstr(kAudioSubTapDriftCompensationKey), &*cstr(kAudioSubTapUIDKey)],
        &[&*yes as &AnyObject, &*NSString::from_str(tap_uuid) as &AnyObject],
    );
    let taps = NSArray::from_slice(&[&*tap]);

    let keys = [
        cstr(kAudioAggregateDeviceNameKey),
        cstr(kAudioAggregateDeviceUIDKey),
        cstr(kAudioAggregateDeviceMainSubDeviceKey),
        cstr(kAudioAggregateDeviceIsPrivateKey),
        cstr(kAudioAggregateDeviceIsStackedKey),
        cstr(kAudioAggregateDeviceTapAutoStartKey),
        cstr(kAudioAggregateDeviceSubDeviceListKey),
        cstr(kAudioAggregateDeviceTapListKey),
    ];
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: [&AnyObject; 8] = [&name, &uid, &out, &yes, &no, &yes, &subs, &taps];
    NSDictionary::from_slices(&key_refs, &values)
}

fn default_output_uid() -> Option<String> {
    let mut device: AudioObjectID = kAudioObjectUnknown;
    let system = kAudioObjectSystemObject as AudioObjectID;
    if !get_property(system, global_address(kAudioHardwarePropertyDefaultSystemOutputDevice), &mut device) {
        return None;
    }
    // The property hands back a retained CFString.
    let mut uid: *const CFString = std::ptr::null();
    if !get_property(device, global_address(kAudioDevicePropertyDeviceUID), &mut uid) {
        return None;
    }
    // SAFETY: the pointer is the retained string just handed back.
    let uid: CFRetained<CFString> = unsafe { CFRetained::from_raw(NonNull::new(uid as *mut _)?) };
    Some(uid.to_string())
}
