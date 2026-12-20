//! Media Overlay on Linux: the layer-shell overlay, the tray icon, MPRIS and monitor audio.
//! Everything (the overlay, the panels and the tray icon) is drawn by overlay-gpu on Vulkan; GTK only gets
//! finished pictures.
//!
//! Desktop detection, preferences, Hyprland IPC and input-region sampling are plain Rust and
//! build everywhere (so they are tested on every OS). Everything that touches GTK, D-Bus or the audio system is gated
//! to Linux.

pub mod desktop;
pub mod hyprland;
pub mod preferences;
pub mod region;
pub mod terminal;

#[cfg(target_os = "linux")]
pub mod audio;
#[cfg(target_os = "linux")]
mod cadence;
#[cfg(target_os = "linux")]
pub mod gpu;
#[cfg(target_os = "linux")]
pub mod layer_shell;
#[cfg(target_os = "linux")]
pub mod menu;
#[cfg(target_os = "linux")]
pub mod mpris;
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
mod surface_drop;
#[cfg(target_os = "linux")]
pub mod panels;
#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(target_os = "linux")]
pub mod view_host;
#[cfg(target_os = "linux")]
pub mod volume;

#[cfg(target_os = "linux")]
pub use platform::{LinuxPlatform, TrayContent};
#[cfg(target_os = "linux")]
pub use view_host::{ContentRef, ViewContent, ViewOf};
#[cfg(target_os = "linux")]
pub use volume::SystemVolume;
#[cfg(target_os = "linux")]
pub use surface::LayerSurface;
