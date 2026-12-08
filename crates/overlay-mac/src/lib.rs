//! Media Overlay on macOS: AppKit windows and a status item, the Now Playing bridge, a Core Audio process tap
//! and the system volume, all behind `overlay_core::Platform`.
//!
//! Everything runs on the main thread. Callbacks from other threads (the audio IOProc, pipe readers) either
//! touch only `Sync` state or hop to the main queue first.
#![cfg(target_os = "macos")]

mod audio;
mod canvas_view;
mod draw;
mod layers;
mod media;
mod menu;
mod platform;
mod settings;
mod status_item;
mod status_panel;
mod surface;
mod util;
mod volume;

pub use audio::ProcessTapAudio;
pub use canvas_view::{CanvasContent, ContentRef, ViewContent};
pub use media::MediaRemoteMedia;
pub use platform::{AfterFrame, MacPlatform};
pub use surface::MacSurface;
pub use volume::SystemVolume;
