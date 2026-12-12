# Solstice in Rust

The overlay sees the deck almost straight down. Blender therefore handles the expensive material work once, in an **orthographic bake**. Rust owns the joints, interaction, playback, track art and procedural pressing. The GPU composites them through the existing Canvas and Compositor interfaces. The hardware keeps its studio lighting when the deck turns. A camera that travels around the product would need a different representation.

## Change one thing at a time

- **Change the walnut or metal** in [Solstice.blend](Solstice.blend) and run the bake below. Only the five transparent images and generated Rust geometry are needed to build the app.
- **Move a control** in the parked rig at frame 1. The [exporter](../../scripts/bake_solstice.py) projects the named pivots, stylus and key centres into [Rust constants](../../crates/overlay-core/src/turntable/solstice.rs). The [kinematics](../../crates/overlay-core/src/turntable.rs) map groove radius to arm angle and pointer displacement back to a radius. If the silhouette or control sizes change, update their hit extents there and check the bake crops against the plate origins in the renderer.
- **Add a moving part** in [deck.rs](../../crates/overlay-draw/src/scene/vinyl/deck.rs). Choose its position in the stack, local bounds, hinge, visibility and cache key. The arm swings above the felt cradle and under the carved walnut top. The opening in that top conceals the pivot at every angle. An angle belongs in the transform. Anything changing the pixels, such as arm lift changing a shadow, belongs in the key. Both the grouped fade and retained layers use the same part list.
- **Recut the record** in [surface.rs](../../crates/overlay-draw/src/scene/vinyl/surface.rs). Side A has five bands with fixed crossover radii. A seeded pitch envelope varies between songs. The fragment shader averages subpixel grooves using prefix sums. The two wide lead-out turns rotate with the label. These grooves are visual approximations and contain no audio.

## Iterate from the repository root

```sh
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/bake_solstice.py
MO_CUE=0.38 MO_SIDE=0 MO_SCALE=3 MO_FLAG_pictureDisc=0 MO_FLAG_scribble=0 cargo run -p overlay-gpu --example scene -- /tmp/solstice
cargo test -p overlay-core -p overlay-draw -p overlay-gpu
```

The example writes `/tmp/solstice-gpu.png`. Omit `MO_CUE` for the parked pose. Set `MO_SIDE=90` for the top edge, `MO_WALL=1` for the exposed arm alone over the record, or `MO_PICTURE=1` for cover art. The example renders a full transparent window, including anything the monitor would crop. The GPU tests check idle frames, texture reuse during motion and the parked reference.
