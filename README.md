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
- Open Spotify from the cabinet while it’s playing. Turn the key off in **Settings → Desktop → Spotify button**.
- Toggle the current song in Spotify’s Liked Songs with **Settings → Desktop → Spotify heart**. This optional vinyl key uses Accessibility access on macOS. Linux supports Spotify windows on X11 and XWayland, plus native Wayland windows on Hyprland.
- Resize the player or tuck it into the edge of your screen.

## Package-managed updates

The [Homebrew tap](https://github.com/noxaur/homebrew-tap) is live. The AUR package
is pending publication. Quit Media Overlay before upgrading and reopen it afterwards. The app does not check for updates itself.

| Platform | Install once | Upgrade |
| --- | --- | --- |
| macOS 15+ (Apple silicon or Intel) | `brew install --cask noxaur/tap/media-overlay` | `brew upgrade --cask media-overlay` |
| Arch Linux / Omarchy (x86-64) | `yay -S media-overlay-bin` | `yay -Syu` |

The Mac build is ad hoc signed and isn't notarized. Gatekeeper may block first launch.
On Arch, install a Vulkan driver for your GPU. AUR updates require an AUR helper
or a manual rebuild. Plain `pacman -Syu` only checks configured repositories.

If you used `install.sh`, quit the app and move the old copy aside before switching.
On macOS look for `Media Overlay.app` in `/Applications` or `~/Applications`.
On Linux check `~/.local/bin/MediaOverlay`, `~/.local/share/applications/media-overlay.desktop`
and `~/.local/share/icons/hicolor/256x256/apps/media-overlay.png` (or the corresponding
custom XDG paths). The local launcher can otherwise keep starting the old binary.
The shell installer and source builds remain manual installations.

[Maintainer setup for package publishing](packaging/README.md)
