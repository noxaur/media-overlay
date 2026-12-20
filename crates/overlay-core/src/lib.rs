//! Media Overlay's shared core and platform abstraction.
//!
//! - `platform`, `media`, `audio`: what the core needs from the operating system (one adapter per platform).
//! - `deck`, `model`, `controller`, `docking`: playback, frame state, gestures and docking.
//! - `analyzer`, `celestial`, `turntable`: audio analysis, sky lighting and the vinyl deck's geometry.
//!
//! The core never asks which OS it is on. It reads `PlatformCapabilities` instead.

pub mod analyzer;
pub mod audio;
pub mod celestial;
pub mod controller;
pub mod deck;
pub mod docking;
pub mod flags;
pub mod geom;
pub mod math;
pub mod media;
pub mod model;
pub mod platform;
pub mod spotify;
pub mod trouble;
pub mod tuning;
pub mod turntable;

pub use analyzer::Analyzer;
pub use audio::{AudioSource, OutputVolume, SampleRing, SilentAudio};
pub use celestial::{Lighting, Place};
pub use controller::{ControllerRef, OverlayController};
pub use deck::Deck;
pub use docking::{DockingPolicy, Landing};
pub use flags::{FeatureFlag, FeatureFlags, FlagWatch};
pub use geom::{pt, vec2, Point, Rect, Size, Vector};
pub use math::{clock, mix, smoothstep, v3, SplitMix, Spring, Vec3};
pub use media::{Artwork, MediaController, NullMedia, PlaybackClock, TrackInfo};
pub use model::{metrics, tab_layout, Dock, Model, Side};
pub use platform::*;
pub use trouble::{RecordState, Trouble};
