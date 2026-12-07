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

<p align="center">
  <img src="docs/tab.png" width="380" alt="The tucked-away tab on the screen edge with play controls">
</p>

## Build

```sh
./scripts/bundle.sh --run
```

## Architecture

The app is split into layers, so a new platform only means a new adapter:

| Layer | Module | What it holds |
| --- | --- | --- |
| Presentation | `OverlayUI` | The floating record, the edge tab and the menu bar icon (SwiftUI). |
| Shared application core | `OverlayCore` | Playback and winding (`Deck`), frame state (`Model`), gestures and docking (`OverlayController`, `DockingPolicy`), audio analysis, sky lighting. |
| Platform abstraction | `PlatformInterface` | Protocols for media, audio, windows, the status area and capabilities. |
| macOS adapter | `MacAdapter` | MediaRemote bridge, Core Audio process tap, `NSPanel`, `NSStatusItem`. |
| Linux adapter | `LinuxAdapter` | MPRIS through `playerctl`, the PipeWire/PulseAudio monitor, desktop detection (Omarchy, GNOME, KDE, Sway, X11/Wayland). |

`Sources/MediaOverlay` is the composition root: it picks the adapter for the platform it was built on and wires it to the core and the UI.

The core never asks which OS it is on. It reads `PlatformCapabilities` instead: edge tucking needs windows that can sit anywhere and hang off screen, and the menu bar home needs a status area. On plain GNOME Wayland the record can only float; on Omarchy it can float and live in the Waybar tray.

### Linux status

The core and the Linux adapter build and run on Linux. Now Playing, play and pause, winding, and audio analysis all work through MPRIS and the audio monitor. The overlay window and tray icon don't exist yet, so for now the record plays in the terminal:

```sh
swift run MediaOverlay --capabilities   # what this desktop allows, and what works
swift run MediaOverlay                  # now playing + spectrum; p, n, b, f, r, q then Enter
```

Needs `playerctl`, plus `parec` or `pw-record` for the scribble.
