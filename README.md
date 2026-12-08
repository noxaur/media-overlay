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

Media Overlay is not notarized. The install command opens it straight away. If you download the zip instead, macOS blocks it the first time: open System Settings › Privacy & Security and click Open Anyway.

## Use

It shows Spotify, Apple Music, YouTube or anything else in Now Playing. Allow System Audio Recording when asked, so the scribble moves with the music.

- Click the record to play or pause.
- Drag the label to wind the song forward or back.
- Drag the hub to move it. Throw it at a screen edge to tuck it away.
- Drop it on the menu bar to keep it there. Click the little record to drop it down, and drag it out to set it free again.

On macOS the record is vinyl on a small wall-mounted teak turntable (the **Vinyl turntable** flag; `v` switches back to the CD):

- The arm follows the song across the grooves. Drag it to cue, set it down on the record to play, or park it past the edge to stop.
- The knob is the volume: turn it or scroll over it. A click starts and stops.
- The two keys on the right skip back and forward.
- Drag the body to swing the turntable to another side. Drop the record against a screen edge and the turntable mounts on that edge, like a wall.
- `p` (the **Picture disc** flag) prints the cover across the whole record.

<p align="center">
  <img src="docs/tab.png" width="380" alt="The tucked-away tab on the screen edge with play controls">
</p>

## Feature flags

Open Settings from the record's menu (or press `,`) to switch parts of the app on and off. On Linux the flags sit in the tray menu instead.

Add a flag in `Sources/OverlayCore/FeatureFlags.swift`. Leave `platforms` empty for one that works everywhere, or name the platforms it runs on:

```swift
static let scribble = FeatureFlag("scribble", title: "Scribble halo", default: true)
static let liquidGlass = FeatureFlag("liquidGlass", title: "Liquid Glass", platforms: [.macOS], default: true)
```

Then read it with `model.flags.isOn(.scribble)`. A flag is always off on platforms it doesn't run on. `MO_FLAG_<id>=0` or `=1` sets one for a single run without saving it.

## Build

```sh
./scripts/bundle.sh --run
```

## Architecture

The app is split into layers, so a new platform only means a new adapter:

| Layer | Module | What it holds |
| --- | --- | --- |
| Presentation | `OverlayUI` | The floating record, the edge tab and the menu bar icon (SwiftUI, macOS). |
| Presentation | `OverlayCairo` | The same record, tab and tray icon drawn with Cairo and Pango (Linux). |
| Shared application core | `OverlayCore` | Playback and winding (`Deck`), frame state (`Model`), gestures and docking (`OverlayController`, `DockingPolicy`), audio analysis, sky lighting. |
| Platform abstraction | `PlatformInterface` | Protocols for media, audio, windows, the status area and capabilities. |
| macOS adapter | `MacAdapter` | MediaRemote bridge, Core Audio process tap, `NSPanel`, `NSStatusItem`. |
| Linux adapter | `LinuxAdapter` | MPRIS through `playerctl`, the PipeWire/PulseAudio monitor, a GTK 4 wlr-layer-shell surface, a StatusNotifierItem tray icon, Hyprland IPC, desktop detection (Omarchy, GNOME, KDE, Sway, X11/Wayland). |

`Sources/MediaOverlay` is the composition root: it picks the adapter for the platform it was built on and wires it to the core and the UI.

The core never asks which OS it is on. It reads `PlatformCapabilities` instead: edge tucking needs windows that can sit anywhere and hang off screen, and the menu bar home needs a status area. On plain GNOME Wayland the record can only float; on Omarchy it can float and live in the Waybar tray.

### Linux

On Linux the record floats in a wlr-layer-shell overlay (GTK 4 and gtk4-layer-shell), drawn with Cairo, and lives in the tray through a StatusNotifierItem. It is built and tested on Omarchy 4.6 (Hyprland 0.57, the Omarchy shell's tray):

```sh
swift run MediaOverlay                  # the floating record
swift run MediaOverlay --capabilities   # what this desktop allows, and what works
swift run MediaOverlay --terminal       # now playing + spectrum in the terminal; p, n, b, f, r, q then Enter
```

Needs `playerctl`, `gtk4`, `gtk4-layer-shell`, and `parec` or `pw-record` for the scribble. On Arch: `pacman -S playerctl gtk4 gtk4-layer-shell libpulse`.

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
