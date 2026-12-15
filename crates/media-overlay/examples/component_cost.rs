//! Measure one live macOS subsystem at a time with scripts/usage.py.
//! Set MO_BRIDGE_DYLIB to the release bridge when measuring media.
#[cfg(target_os = "macos")]
fn main() {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use overlay_core::Platform;
    use overlay_mac::{MacPlatform, MediaRemoteMedia, ProcessTapAudio};

    let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let mode = std::env::args().nth(1).expect("app, clock, audio, media, gpu or combined");
    let platform = MacPlatform::new();
    let combined = mode == "combined";
    let _audio = (combined || mode == "audio").then(ProcessTapAudio::new);
    let _media = (combined || mode == "media").then(MediaRemoteMedia::new);
    if combined || mode == "gpu" {
        #[cfg(not(feature = "software-mac"))]
        eprintln!("{}", overlay_mac::start_renderer().unwrap());
        #[cfg(feature = "software-mac")]
        panic!("the GPU controls require the Vulkan build");
    }
    match mode.as_str() {
        "clock" | "combined" => platform.start_frame_clock(Box::new(|_| {})),
        "gpu" | "app" | "audio" | "media" => {}
        _ => panic!("unknown component"),
    }
    app.run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
