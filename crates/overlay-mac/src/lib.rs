//! Media Overlay on macOS: AppKit windows and a status item, the Now Playing bridge, a Core Audio process tap
//! and the system volume, all behind `overlay_core::Platform`. Everything is drawn by overlay-gpu (see `draw`).
//!
//! Everything runs on the main thread. Callbacks from other threads (the audio IOProc, pipe readers) either
//! touch only `Sync` state or hop to the main queue first.
#![cfg(target_os = "macos")]

mod audio;
mod cadence;
mod canvas_view;
mod draw;
mod idle;
mod layers;
mod media;
mod menu;
mod platform;
mod settings;
mod spectrum;
mod status_item;
mod status_panel;
mod surface;
mod util;
mod volume;

pub use audio::ProcessTapAudio;
pub use draw::start as start_renderer;
pub use canvas_view::ContentRef;
pub use media::MediaRemoteMedia;
pub use platform::{AfterFrame, MacPlatform};
pub use surface::MacSurface;
pub use util::alert;
pub use overlay_draw::compose::{ViewContent, ViewOf};
pub use volume::SystemVolume;
