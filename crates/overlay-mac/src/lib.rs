//! Media Overlay on macOS: AppKit windows and a status item, the Now Playing bridge, a Core Audio process tap
//! and the system volume, all behind `overlay_core::Platform`. The software-mac feature selects the native layer experiment.
//!
//! Everything runs on the main thread. Callbacks from other threads (the audio IOProc, pipe readers) either
//! touch only `Sync` state or hop to the main queue first.
#![cfg(target_os = "macos")]

mod audio;
mod bitmap;
mod canvas_view;
#[cfg_attr(feature = "software-mac", path = "software/draw.rs")]
mod draw;
#[cfg_attr(feature = "software-mac", path = "software/layers.rs")]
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
mod views;
mod volume;

pub use audio::ProcessTapAudio;
#[cfg(feature = "software-mac")]
#[path = "software/solids.rs"]
mod solids;
#[cfg(feature = "software-mac")]
pub use layers::snapshot;
#[cfg(not(feature = "software-mac"))]
pub use draw::start as start_renderer;
pub use canvas_view::ContentRef;
pub use media::MediaRemoteMedia;
pub use platform::{AfterFrame, MacPlatform};
pub use surface::MacSurface;
pub use util::alert;
pub use overlay_draw::compose::{ViewContent, ViewOf};
pub use volume::SystemVolume;
