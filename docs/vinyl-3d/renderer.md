# Solstice in Rust

Vulkan draws the deck and platter as 3D meshes. The [shader](../../crates/overlay-gpu/shaders/mesh.frag) uses baked textures on top and lights the sides. On macOS, Core Animation displays the composited Vulkan frame. Grouped fades and flat canvases use 2D artwork.

## Preview and test

Run from the repository root. The preview writes `/tmp/solstice-gpu.png`. Omit `MO_CUE` to park the arm.

```sh
MO_CUE=0.38 MO_TILT=35,15 MO_SIDE=90 cargo run -p overlay-gpu --example scene -- /tmp/solstice
cargo test -p overlay-core -p overlay-draw -p overlay-gpu
```

## macOS presentation and resource measurements

The [release bundle](../../scripts/bundle.sh) selects Vulkan explicitly. Run `sh scripts/bundle.sh --zip` to build it. For repeatable headless comparisons, pass `--fixed-light` alongside `--render-scene output.png` and set `MO_DREAM=riso` to pin the pressing. Live playback always keeps its normal lighting.

During a display tick, the app combines pending status icon, menu and settings redraws with the overlay in one batch. Unchanged scenes skip submission. When the overlay is hidden, views can still draw independently. Each completion delivers finished view images and the newest scene together. A renderer restart queues all registered views for redraw.

MoltenVK renders into a shared sRGB IOSurface when it supports `VK_EXT_metal_objects`. The GPU keeps the original viewport and draws the region covered by projected quads and mesh bounds. The final pass uses window coordinates for dithering. Core Animation displays that region at its original position. The renderer waits for the frame lease and the system use count to clear before reusing the surface. A worker waits on the submission fence and signals the main queue to present the frame. If the worker cannot start, the main queue checks completion on a timer. If sharing is unavailable, the app reads back the full frame.

For flat layers, the renderer records the union of the fill rectangles that wrote to each texture. It projects this region with a 24-texel filtering margin and two extra screen pixels, leaving the original vertices and texture coordinates unchanged. Meshes, steep projections and passes with unrestricted drawing keep their full bounds. The shared surface stays in place while it still contains the moving artwork. It grows when necessary and shrinks when at least 256 pixels on an axis are unused.

In a macOS virtual machine the renderer keeps the driver’s default binding mode and uses staging buffers for transfers. On physical Macs the renderer requests direct resource binding through MoltenVK layer settings. This lets the driver release its blit encoder pool between transfers. On devices supporting `VK_EXT_host_image_copy`, the CPU uploads RGBA8 pictures directly and reads resolved label snapshots and AppKit views after the submission fence. The GPU still creates the mip chain and resolves the image at its original precision. Unsupported devices and failed copies use staging buffers. Set `MO_STAGING=1` and `MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS=1` on a test process to compare the previous transfer and binding paths.

For changing flat layers such as the audio visualizer, the renderer bounds how many texture pixels can contribute to one screen pixel. Below 1.75 texels per pixel it keeps two levels including the original. Below four it keeps four levels. Strong minification, meshes and reusable artwork retain the complete chain. The macOS scene test compares the resulting pixels against a full-window readback with all levels.

For long solid polygons like the halo ribbons, the renderer transforms points and hashes the original coordinates in a single pass, reusing the point buffer. Curves and multiple subpaths still use the general path flattener.

For polygon fills, each draw instance stores the index of its coverage cell. The renderer packs the referenced cells together before upload. Clip masks keep a rectangular grid because the shader looks up their cells by pixel coordinates. Destination-in fills also keep empty cells so they can clear pixels outside the path.

Live monochrome outlines use an RG16F attachment. The first channel holds premultiplied grey and the second holds alpha. The fragment shader also writes alpha for the source-over blend factor. The compositor expands the two channels back to RGBA after filtering. For a cell containing 4–32 edges, the renderer stores one bit per edge for each scanline. The shader processes the set bits in the original edge order. Denser cells keep the full edge list. Coloured paths, readback references and devices without the required filtering and blending use the general RGBA path.

To measure a running release build, use its PID with the [macOS sampler](../../scripts/usage.py). It leaves playback, preferences and processes alone.

```sh
python3 scripts/usage.py "$pid" --samples 120 > usage.json
python3 scripts/usage.py "$pid" --interval 0.1 --samples 1000 > spikes.json
python3 -B -m unittest discover -s scripts -p test_usage.py
```

Compare runs with the same scale, display, artwork, playback state and interaction. Measure the floating record, tucked tab and menu bar separately. Include track changes, hover, winding, docking and opening settings. To investigate short spikes, repeat with `--interval 0.1`. Percentiles describe the chosen windows and cannot rule out shorter spikes.

CPU percentages use one core as 100%. CPU and physical footprint include child processes. The sampler reports the app's lifetime memory peak separately, including startup, in decimal MB. GPU percentages use AGX client time over elapsed time. The sampler reads IOKit directly and timestamps the midpoint of each registry read. Missing or discontinuous readings produce `null` for the full maximum. The report also includes the number of valid windows and the maximum over those windows. Shorter windows help find bursts, though a sample can still average out shorter spikes. AGX client accounting and the Metal command buffer execution interval measure different things. WindowServer's counter includes the entire desktop and cannot isolate this app's contribution. The report makes no automatic budget verdict.

For a fixed workload on macOS, run the scene example with an animated waveform, a rotating picture disc and the same lighting on every run. It draws 3,600 frames at 60 Hz into shared surfaces. This isolates the renderer and excludes the audio tap, playback bridge and app UI.

```sh
cargo build --release -p overlay-gpu --example scene
MO_CUE=0.38 MO_PICTURE=1 MO_FLAG_vinyl=1 target/release/examples/scene --bench-motion &
pid=$!
sleep 3
python3 scripts/usage.py "$pid" --samples 52 > motion.json
wait "$pid"
```

The disc turns at 12 rpm with natural tilt drift. The example counts late frames after one second of warmup. These are offscreen completion times.

Opaque triangles keep their draw order, disable blending and use early depth tests. Acrylic fragments can be discarded and must pass the shader before writing depth. Both variants keep the same shading calculations as pixel readback. Compiling out the acrylic branch changed a solid pixel by one green level at 3.1× on an Apple M4.

On macOS, compare each byte of the shared surface with the full pixel readback for 300 moving frames at each of 1.375×, 2× and 3.1×. This test runs offscreen.

```sh
cargo test --locked --release -p overlay-gpu --test scene shared_surfaces_match_a_full_turn -- --ignored
```

The build rasterizes the default 512×512 mesh gradient once. This saves an 8 MiB floating-point scratch buffer on first use and adds 1 MiB of file-backed pixels. The build converts the deck PNGs into premultiplied RGBA with the same conversion the runtime uses for cover art. Their pages are file-backed and reclaimable after upload. This increases the uncompressed executable size.

A zoom change drops the previous scale's scratch images and attachments before allocating their replacements. White blur masks use one 16-bit float channel where supported.

### Live audio outlines

The macOS capture adapter supplies a reusable Accelerate real transform. The analyzer still uses the same 2,048 samples, periodic Hann window, RMS summation, waveform, band ranges and smoothing. If setup fails, it uses the portable FFT. The transform runs on the frame thread and does no work on silent windows.

The halo uses two 281-point strokes. The scene reuses their point and outline buffers, recalculates the spectrum and waveform from the current analyzer values, and advances each angular sample by complex multiplication. Every 64 samples it recomputes the angle directly to limit drift. The spectrum uses a 24 KiB table of local polynomials for the power curve. Near zero or when the error bound could change the selected band or its 32-bit interpolation weight, it evaluates the original power function directly.

## Update the model

Edit [Solstice.blend](Solstice.blend) at frame 1. Bake textures and control positions first. Export meshes too if geometry or material assignments changed. The app builds from checked-in assets.

The front keys are keycap meshes drawn at each slot, with legends printed at run time. Only the row’s ends are rounded: `key-pulley` and `key-dial` end it, and `key-middle` fills between. The key bed and the cabinet's pocket are baked for each row length (`keybed2`–`keybed4`, `cabinet2`–`cabinet4`): the bed is stretched toward the dial and the pocket is carved to match. To bake only some plates, name them after `--`, for example `-- cabinet key keybed`.

```sh
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/bake_solstice.py
blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/export_solstice.py
```

[Part groups](../../scripts/solstice_parts.py) · [Moving parts](../../crates/overlay-draw/src/scene/vinyl/deck.rs) · [Hit testing](../../crates/overlay-core/src/turntable.rs) · [Grooves](../../crates/overlay-draw/src/scene/vinyl/surface.rs)
