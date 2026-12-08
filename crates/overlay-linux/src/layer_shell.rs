//! wlr-layer-shell through gtk4-layer-shell, in one place so the rest of the crate names it once.
//! (The C library must be installed; `release.yml` builds v1.0.4 from source.)

pub use gtk4_layer_shell::{is_supported, Edge, KeyboardMode, Layer, LayerShell};
