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
