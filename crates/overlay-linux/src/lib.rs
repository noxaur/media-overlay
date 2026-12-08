//! Media Overlay on Linux: the layer-shell overlay, the tray icon, MPRIS and monitor audio.
//! The overlay is drawn by overlay-gpu (Vulkan), and the panels and tray icon by overlay-raster; GTK only
//! gets finished pictures.
//!
//! The parsers, desktop detection, preferences, Hyprland IPC and input-region sampling are plain Rust and
//! build everywhere (so they are tested on every OS). Everything that touches GTK, Cairo or D-Bus is gated
//! to Linux.

// The MPRIS and audio state is read by the Linux-only glue (live.rs); other hosts only compile and test the rest.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

pub mod desktop;
pub mod hyprland;
pub mod monitor_audio;
pub mod mpris;
pub mod preferences;
pub mod process;
pub mod region;
pub mod terminal;

#[cfg(target_os = "linux")]
pub mod gpu;
#[cfg(target_os = "linux")]
pub mod layer_shell;
#[cfg(target_os = "linux")]
pub mod live;
#[cfg(target_os = "linux")]
pub mod menu;
#[cfg(target_os = "linux")]
pub mod mainloop;
#[cfg(target_os = "linux")]
pub mod platform;
#[cfg(target_os = "linux")]
pub mod render;
#[cfg(target_os = "linux")]
pub mod runtime;
#[cfg(target_os = "linux")]
pub mod scene;
#[cfg(target_os = "linux")]
pub mod surface;
#[cfg(target_os = "linux")]
pub mod panels;
#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(target_os = "linux")]
pub mod view_host;
#[cfg(target_os = "linux")]
pub mod volume;
#[cfg(target_os = "linux")]
mod tray_item;

#[cfg(target_os = "linux")]
pub use platform::{LinuxPlatform, TrayContent};
#[cfg(target_os = "linux")]
pub use view_host::{ContentRef, ViewContent, ViewOf};
#[cfg(target_os = "linux")]
pub use volume::SystemVolume;
#[cfg(target_os = "linux")]
pub use surface::LayerSurface;
