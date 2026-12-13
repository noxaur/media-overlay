<p align="center">
  <img src="assets/icon.png" width="96" alt="Media Overlay app icon">
</p>

<h1 align="center">Media Overlay</h1>

<p align="center">A record that floats on your desktop and plays along with whatever your Mac is playing.</p>

<p align="center">
  <img src="docs/hero.webp" width="760" alt="A CD floating on the desktop, spinning, with a hand-drawn scribble around it">
</p>

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/noxaur/media-overlay/main/install.sh | sh
```

<a href="https://github.com/noxaur/media-overlay/releases/latest/download/MediaOverlay.zip"><img src="https://img.shields.io/badge/Download-macOS%2015%2B-1f1f1f?style=for-the-badge&logo=apple&logoColor=white" alt="Download for macOS"></a>

The same command works on macOS and Linux. On Linux it installs `MediaOverlay` into `~/.local/bin` with a launcher entry, using the release's Linux build (x86_64, glibc 2.39 or later) or building from source with cargo when there isn't one; `./install.sh --from-source` in a checkout builds and installs that checkout. It needs the libraries listed under [Linux](#linux).

Media Overlay is not notarized. The install command opens it straight away. If you download the zip instead, macOS blocks it the first time: open System Settings › Privacy & Security and click Open Anyway.

## Use

It shows Spotify, Apple Music, YouTube or anything else in Now Playing. Allow System Audio Recording when asked, so the scribble moves with the music.

- Click the record to play or pause.
- Hold **Shift** and scroll the wheel or swipe with two fingers over the overlay to resize the whole player. **Settings → Overlay scale** adjusts it from 50% to 200% in 5% steps. Click the percentage to restore 100%.
- Drag the label to wind the song forward or back.
- Drag the hub to move it. Vinyl stays where you release it. A quick throw can tuck the CD into a side tab.
- Drop it on the menu bar to keep it there. Click the little record to drop it down, and drag it out to set it free again.

The record is vinyl on a compact [Solstice walnut turntable](docs/vinyl-3d/renderer.md) (the **Vinyl turntable** flag; `v` switches back to the CD):

- The arm follows the song across the grooves. Drag it between grooves to cue without changing playback. Park it in the walnut recess to pause, then pull it onto the record to play.
- Drag the knob vertically or scroll over it to adjust volume. Clicking it leaves playback alone.
- The two keys on the right skip back and forward.
- Drag the body to swing the turntable to another side. The wooden cabinet sits flush against the edge with its controls accessible. Slide a mounted player along the edge to reposition it, or pull it away to detach.
- Drag vinyl toward the left or right edge to mount the cabinet. Keep pushing to hide the wood while leaving the full record and arm visible. Push farther to reach the compact playback tab. The top and bottom support mounting only.
- Pull back through the same states in one drag. Slide along the edge to change height. Release to keep the state you see. Drag speed has no effect.
- Press **H** or use **Compact player** and **Mount player** in the context menu to switch directly.
- **Picture disc** prints the cover across the whole record by default. Press `p` to switch between a picture disc and black vinyl.
- The **Use built-in art** flag (off by default) plays the music on our own "now playing" record instead of the track's cover art (`MO_FLAG_builtinTextures=1`).

<p align="center">
  <img src="docs/tab.png" width="380" alt="The tucked-away tab on the screen edge with play controls">
</p>

## Settings

Right-click the record or tray icon and choose **Settings…**, or press `,`. Settings shows the options you can change on this desktop. Turn on **Vinyl turntable** to see **Picture disc**. On macOS 26 or later, turn on **Menu bar popover** to see **Liquid Glass**.

**Audio visualizer** controls the moving lines around the record. If the player or audio connection fails, the record automatically shows what went wrong.

Press `d` to preview a day of changing light and again to stop. On Linux, press Esc or use the corner button to close Settings.

In debug builds, click **Tune** to open **Sketch tools** beside Settings. Pen weight and wobble follow you across Settings, the tools, the playback card, the tray icon, the edge tab and the record’s halo. Hatch spacing applies to switches, sliders and the playback scrubber. Audio response controls the halo, the record’s movement and the tray pulse. Spring bounce changes presses, switches, the tools panel and how the record tilts, lifts and moves to the tray. Release a slider to try the spring on the sample record. **Restore defaults** affects only these session values. Start with `MO_TUNE=1` to open the tools automatically, including in release builds. On Linux, run `MO_TUNE=1 MO_OPEN_SETTINGS=1 cargo run -p media-overlay` to launch directly into the panel.

The settings canvas uses [Rune](https://github.com/anomalyco/rune) for live values and motion, with the existing GTK and AppKit windows and Vulkan renderer.

Add a flag in `crates/overlay-core/src/flags.rs` and list it in `ALL`. Leave `platforms` empty for one that works everywhere, or name the platforms it runs on:

```rust
pub const SCRIBBLE: FeatureFlag = FeatureFlag::new("scribble", "Audio visualizer", &[], true);
pub const LIQUID_GLASS: FeatureFlag = FeatureFlag::new("liquidGlass", "Liquid Glass", &[PlatformKind::MacOS], true);
```

Then read it with `model.flags.is_on(FeatureFlag::SCRIBBLE)`. A flag is always off on platforms it doesn't run on. `MO_FLAG_<id>=0` or `=1` sets one for a single run without saving it.

## Build

Media Overlay is written in Rust. With [rustup](https://rustup.rs) installed:

```sh
./scripts/bundle.sh --run   # macOS: builds build/MediaOverlay.app (with MoltenVK inside) and opens it
cargo test                  # the shared core and the drawing layer, on any platform with Vulkan
```

## Architecture

The app is a Cargo workspace split into layers, so a new platform only means a new adapter:

| Layer | Crate | What it holds |
| --- | --- | --- |
| Presentation | `overlay-draw` | Every scene, drawn once for all platforms: the record (CD or vinyl turntable), the scribble halo, the edge tab, the menu bar icon and card, the hand-drawn settings page. It draws through a small `Canvas` trait and hands its layers to a `Compositor`. |
| GPU renderer | `overlay-gpu` | The `Canvas` and `Compositor` on Vulkan (through `ash`, no windowing system): exact-area antialiasing worked out per pixel, gradients, pictures with mips, the record's vinyl as a GPU material, clips, blend modes, blurs, shadows and layers, then every scene layer kept as a texture and composited with its true 3D perspective, dithered to 8 bits. Finished frames come back as pixels, or on Linux as DMA-BUFs the desktop shows without a copy; for a system that composites layers itself (Core Animation), just the layers that changed. It is the only renderer, on both platforms: on macOS Vulkan runs on Metal through [MoltenVK](https://github.com/KhronosGroup/MoltenVK), which the app bundle carries. |
| Text | `overlay-text` | Its own OpenType reader (TrueType and CFF outlines, variable fonts, kerning, tabular digits, fallback fonts, colour emoji), laying text out as outlines the renderer fills like any other shape. No Core Graphics, Core Text, Cairo or Pango. |
| Shared application core | `overlay-core` | Playback and winding (`Deck`), frame state (`Model`), gestures and docking (`OverlayController`, `DockingPolicy`), audio analysis, sky lighting, turntable geometry. |
| Platform abstraction | `overlay-core::platform` | Traits for media, audio, windows, the status area and capabilities. |
| macOS adapter | `overlay-mac`, `mediaremote-bridge` | AppKit through [objc2](https://github.com/madsmtm/objc2): `NSPanel`, `NSStatusItem`, Liquid Glass, one `CALayer` per scene layer, its contents drawn by `overlay-gpu`, so the tilt keeps its perspective and the record's spin is Core Animation's job. The MediaRemote bridge, a Core Audio process tap, the output volume. |
| Linux adapter | `overlay-linux` | MPRIS over D-Bus (zbus), the PipeWire/PulseAudio monitor, the output volume (`wpctl`/`pactl`), a GTK 4 wlr-layer-shell surface showing the frames `overlay-gpu` finishes (handed over as DMA-BUFs, so GTK only places them; idle frames aren't handed over at all; frames follow the display's refresh, capped by `MO_MAX_FPS`, 120 by default), the dropdown card and settings page as layer-shell panels, a StatusNotifierItem tray icon, Hyprland IPC and layer rules (no animation, a blurred card), desktop detection (Omarchy, GNOME, KDE, Sway, X11/Wayland). `MO_FRAME_STATS=1` prints what each layer costs. |

`crates/media-overlay` is the composition root: it picks the adapter for the platform it was built on and wires it to the core and the scenes.

The core never asks which OS it is on. It reads `PlatformCapabilities` instead: edge tucking needs windows that can sit anywhere and hang off screen, and the menu bar home needs a status area. On plain GNOME Wayland the record can only float; on Omarchy it can float and live in the Waybar tray.

### Rendering

Each scene hands its parts to a `Compositor` as layers. On Linux `overlay-gpu` keeps every layer as a GPU texture and composites them with their real 4×4 transforms; on macOS every layer is a `CALayer`, and `overlay-gpu` draws the contents of those that changed, at exactly the screen's density, in one submission per frame together with the menu bar icon, the card and the settings page. Nothing waits for the GPU on either platform: each frame (the overlay with any panel or icon that changed) goes to it as one batch, the main thread moves on, and each picture is handed over once the GPU has finished, a few milliseconds later; on Linux the card, the settings page and the tray icon are drawn the same way. A layer is drawn again only when what it shows has changed, so the record is split into parts that change for different reasons: the platter, the vinyl and its light, the printed cover and the label, which turn with the record and are spun by Core Animation, and the deck, whose body is kept while only the motor's cap is redrawn. Anything the eye can't tell apart (a twentieth of a point of tilt, a 256th of the light's colour) is rounded off, so consecutive frames draw the same thing and the renderer keeps the pixels.

On the GPU, a path is cut on the CPU into cells of 32×16 pixels, each listing the few edges that cross it and the winding carried in from its left; the fill shader then works out each pixel's exact covered area from those, so edges are exact without multisampling, in one pass per target. Clips are shapes evaluated in the same pass. The vinyl's grooves and light are a GPU material: the radius table is box-filtered over exactly the band of radius each pixel covers, and the light's spokes are worked out per pixel. Layers that are kept are drawn half again as dense as the screen and given mips, so they stay crisp as they turn and smooth as they shrink into the bar. A layer without a content key is recorded every frame, but its recording is thrown away unrun when it draws exactly what it drew last time.

`overlay-gpu`'s parity test draws every feature and checks it against a reference picture in `crates/overlay-gpu/tests/reference/` to within a level or two of 8 bits. The references were drawn by the exact-area CPU renderer the GPU one replaced; text in them uses the bundled hand font, which is the same on every system. The tests need a Vulkan GPU (on a Mac, `brew install molten-vk`; on Linux without one, Mesa's lavapipe):

```sh
cargo test -p overlay-gpu --release
MO_PARITY_OUT=/tmp cargo test -p overlay-gpu --release --test parity        # and writes what the GPU drew for each case
MO_BLESS=1 cargo test -p overlay-gpu --release                              # after a deliberate change: the GPU's pictures become the references
cargo run --release -p overlay-gpu --example scene -- /tmp/scene crates/overlay-gpu/tests/reference/scene-vinyl.png   # the whole overlay, beside a reference
cargo run --release -p overlay-gpu --example scene -- --bench               # frames as the app draws them while a song plays
```

Shaders live in `crates/overlay-gpu/shaders/`. The build compiles them with `glslc` when it's installed and otherwise uses the SPIR-V checked in next to them; after changing one, run `./scripts/shaders.sh` (the build warns when the checked-in copies are stale).

To see where the time goes:

```sh
MO_FRAME_STATS=1 build/MediaOverlay.app/Contents/MacOS/MediaOverlay   # frames per second, GPU time per frame, layers drawn and their cost
```

`MO_VULKAN=<path>` picks the Vulkan library (on a Mac the app looks in its own `Contents/Frameworks`, then Homebrew's).

### Performance reports

Run these from the checkout root. Debug builds automatically save local reports when the desktop renderer starts on Linux or macOS. Release builds opt in with `MO_PERF=1`. Set `MO_PERF=0` to disable app recording or `MO_PERF_DIR` to change the directory for both recording and inspection.

```sh
cargo run                          # use the app as usual
scripts/perf.py                    # latest snapshot from each of the last ten runs
scripts/perf.py --json --limit 2   # machine-readable summaries with paths to the raw samples
scripts/perf.py bench              # run both release scenes and show their results
MO_SCALE=1 MO_FRAMES=600 scripts/perf.py bench --json
```

Each renderer writes one ignored `target/perf/*.jsonl` file. Each line is cumulative since recording began. The app writes after the first batch completes or skips drawing, then roughly every two seconds during rendering and on renderer drop. An abrupt exit can lose the last interval. The Python 3 viewer skips partial lines. Delete old files whenever you like.

- **Batches** counts renderer attempts, including unchanged and busy batches. **Done** counts completed GPU submissions. **Done/s** measures throughput over elapsed wall time. A submission can contain several views, so this differs from display FPS.
- **Done ms** averages the time from submission until the renderer observes completion, including polling delay and any pixel read-back. It does not measure GPU utilization.
- **CPU%** covers all process threads, with 100% per core. **RSS MiB** is peak process resident memory. **Vk MiB** is peak Vulkan buffer and image allocation size, including host-visible buffers and shared images. It excludes driver overhead and can overlap RSS. The raw reports also include live Vulkan bytes.
- **p50/p95** are benchmark frame times in milliseconds. Benchmarks use fixed lighting and the `riso` error-record shader unless you choose another style with `MO_DREAM`. Each scene warms up for 20 frames, then measures 240 attempts at 2× by default. Spinning includes synchronous pixel read-back. Unchanged repeatedly draws the same scene to exercise reuse. Memory peaks include startup and warm-up. Compare runs on the same GPU with the same scale and scene settings. The benchmark script records the Git revision when available.

### Linux

Every window on Linux is an `OwnedWindow`, which GTK destroys when its owner drops it: GTK keeps a toplevel alive (and on screen) until it is destroyed, whoever still holds it. A window keeps no picture while it is hidden, and a picture the GPU finishes after its window was hidden is thrown away, so nothing comes back on screen showing an old frame. If the compositor closes the overlay because its monitor went away, the overlay is mapped again on a monitor that is still there.

On Linux the record floats in a wlr-layer-shell overlay (GTK 4 and gtk4-layer-shell), drawn by `overlay-gpu` on Vulkan, and lives in the tray through a StatusNotifierItem. The card, the settings page and the tray icon are drawn by the same renderer. It is built and tested on Omarchy 4.6 (Hyprland 0.57, the Omarchy shell's tray):

```sh
cargo run --release                  # the floating record
cargo run --release -- --capabilities   # what this desktop allows, and what works
cargo run --release -- --terminal       # now playing + spectrum in the terminal; p, n, b, f, r, q then Enter
```

Needs `gtk4`, `gtk4-layer-shell`, a Vulkan driver with its loader, and `parec` or `pw-record` for the scribble. On Arch: `pacman -S gtk4 gtk4-layer-shell libpulse vulkan-icd-loader` (plus your GPU's Vulkan driver: `vulkan-radeon`, `vulkan-intel` or `nvidia-utils`).

Everything is drawn with Vulkan: without a usable GPU the record plays in the terminal instead. `MO_GPU=<index or part of the name>` picks a GPU (by default an integrated one, then any), `MO_DMABUF=0` reads frames back instead of sharing them, and `MO_VK_VALIDATE=1` turns on the Vulkan validation layer when it is installed.

What each desktop gets:

| | Float | Tuck into an edge | Tray |
| --- | --- | --- | --- |
| Omarchy, Hyprland (tested) | yes | yes | yes, with any StatusNotifierItem tray |
| Sway, KDE on Wayland (untested) | should, through layer-shell | no: treated as keeping layer surfaces on screen | with a tray |
| GNOME on Wayland | terminal only: no layer-shell | no | no |
| X11 | terminal only for now: no X11 overlay yet | no | no |

Hyprland's IPC fills in what Wayland keeps from apps: the monitor layout, where the bars are (the "menu bar" the record drops into), and the pointer, so clicks fall through everywhere but the disc. At start the app adds a runtime layer rule (`hyprctl eval`, nothing written to your config) so Hyprland doesn't animate the overlay as it moves. To set it yourself in `~/.config/hypr/hyprland.lua`:

```lua
hl.layer_rule({ match = { namespace = "^(media-overlay)$" }, no_anim = true, animation = "none" })
```

On Omarchy the tray shows pinned icons and keeps the rest in its drawer. Open the drawer's manage popup and pin Media Overlay to see the record in the bar.

Wayland doesn't let an app watch clicks in other apps, so a record dropped down from the tray closes with another click on the icon (or Esc, once you've clicked the record), not with a click elsewhere. A record tucked into an edge shared with another monitor stays on its own monitor, because a layer surface shows on one output only.

Preferences live in `~/.config/media-overlay/preferences.json`. `MO_DEBUG=1` logs pointer and input-region events.
