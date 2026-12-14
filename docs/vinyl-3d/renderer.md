# Solstice in Rust

Vulkan draws the deck and platter as 3D meshes. The [shader](../../crates/overlay-gpu/shaders/mesh.frag) uses baked textures on top and lights the sides. On macOS, Core Animation displays the composited Vulkan frame. Grouped fades and flat canvases use 2D artwork.

## Preview and test

Run from the repository root. The preview writes `/tmp/solstice-gpu.png`. Omit `MO_CUE` to park the arm.

```sh
MO_CUE=0.38 MO_TILT=35,15 MO_SIDE=90 cargo run -p overlay-gpu --example scene -- /tmp/solstice
cargo test -p overlay-core -p overlay-draw -p overlay-gpu
```

## Update the model

Edit [Solstice.blend](Solstice.blend) at frame 1. Bake textures and control positions first. Export meshes too if geometry or material assignments changed. The app builds from checked-in assets.

```sh
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/bake_solstice.py
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/export_solstice.py
```

[Part groups](../../scripts/solstice_parts.py) · [Moving parts](../../crates/overlay-draw/src/scene/vinyl/deck.rs) · [Hit testing](../../crates/overlay-core/src/turntable.rs) · [Grooves](../../crates/overlay-draw/src/scene/vinyl/surface.rs)
