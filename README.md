<p align="center">
  <img src="assets/icon.png" width="96" alt="Media Overlay app icon">
</p>

<h1 align="center">Media Overlay</h1>

<p align="center">Media Overlay is a fun side project I maintain and use to try out new AI models and tech.</p>

<p align="center">
  <img src="docs/player-states.png" width="760" alt="The vinyl player floating freely, mounted against the right edge, and hidden with only the record and tonearm visible">
</p>

# Note

The overlay does not perform well and I do not recommend that you install it. It seems to use around 10-20% cpu idle on an m4 air and 100 megs ram.


## Features

- See what’s playing on your desktop as a spinning record or CD.
- Switch between black vinyl and a picture disc with the album cover.
- Drag the tonearm to cue a song, or park it to pause.
- Turn the volume knob and skip tracks. Back always points left and forward right, however the cabinet is turned. The left or upper key goes back, and the right or lower key skips ahead.
- Drop a Spotify track or artist link, `spotify:` URI, or 22-character ID onto the floating player to start playback. The overlay ignores sharing parameters such as `autoplay_ok=1`. For bare IDs it checks Spotify’s public metadata service and assumes a track when offline. Turn this off in **Settings → Desktop → Spotify drops** or launch with `MO_FLAG_spotifyDrops=0`.
- Open Spotify from the cabinet while it’s playing. Turn the key off in **Settings → Desktop → Spotify button**.
- Toggle the current song in Spotify’s Liked Songs with **Settings → Desktop → Spotify heart**. This optional vinyl key uses Accessibility access on macOS. Linux supports Spotify windows on X11 and XWayland, plus native Wayland windows on Hyprland.
- Resize the player or tuck it into the edge of your screen.

## Linux

The overlay uses native Wayland through Smithay Client Toolkit. It needs a compositor with layer-shell and viewporter support, such as Hyprland or Sway, and a Vulkan driver. On unsupported desktops it falls back to terminal mode.

To build on Ubuntu 24.04, install `pkg-config libglib2.0-dev libxkbcommon-dev` alongside Rust and a C toolchain. Run `cargo run -p media-overlay -- --capabilities` to check your session. GLib runs the event loop and GIO reads desktop preferences. No GTK installation is required.

Set `MO_DEBUG=1` to see how frames reach the compositor. Set `MO_DMABUF=0` to force shared-memory presentation.

## Architecture checks

See the [AEL guide](docs/ael.md) for the local Workbench, staged checks, contract examples and review workflow. AEL 0.3.0 is optional for building the player.

```sh
ael map
ael contract crates/overlay-gpu/src/renderer.rs
ael check --strict
```
