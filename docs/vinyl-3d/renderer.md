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

The front keys are keycap meshes drawn at each slot, with legends printed at run time. Only the row’s ends are rounded: `key-pulley` and `key-dial` end it, and `key-middle` fills between. The key bed and the cabinet's pocket are baked for each row length (`keybed2`–`keybed4`, `cabinet2`–`cabinet4`): the bed is stretched toward the dial and the pocket is carved to match. To bake only some plates, name them after `--`, for example `-- cabinet key keybed`.

```sh
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/bake_solstice.py
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/export_solstice.py
```

[Part groups](../../scripts/solstice_parts.py) · [Moving parts](../../crates/overlay-draw/src/scene/vinyl/deck.rs) · [Hit testing](../../crates/overlay-core/src/turntable.rs) · [Grooves](../../crates/overlay-draw/src/scene/vinyl/surface.rs)
