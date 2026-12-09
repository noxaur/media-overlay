#!/bin/sh
# curl -fsSL https://raw.githubusercontent.com/noxaur/media-overlay/main/install.sh | sh
#
# macOS: installs Media Overlay.app into /Applications (or ~/Applications) and opens it.
# Linux: installs the MediaOverlay binary into ~/.local/bin, with a launcher entry and icon, and starts it.
#   It downloads the latest release's Linux build, or builds from source with cargo when there is none.
#   --from-source   always build from source (from this checkout when run inside one)
set -e
REPO=noxaur/media-overlay
RELEASES="https://github.com/$REPO/releases/latest/download"

FROM_SOURCE=0
for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    *) echo "unknown option: $arg" >&2; exit 1 ;;
  esac
done

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

install_mac() {
  MAJOR=$(sw_vers -productVersion | cut -d. -f1)
  [ "$MAJOR" -ge 15 ] || { echo "Media Overlay needs macOS 15 or later." >&2; exit 1; }

  DEST_DIR=/Applications
  [ -w "$DEST_DIR" ] || { DEST_DIR="$HOME/Applications"; mkdir -p "$DEST_DIR"; }
  DEST="$DEST_DIR/Media Overlay.app"

  if [ "$FROM_SOURCE" = 1 ]; then
    SRC=$(source_dir)
    "$SRC/scripts/bundle.sh"
    APP="$SRC/build/MediaOverlay.app"
  else
    echo "Downloading Media Overlay"
    curl -fL --progress-bar -o "$TMP/MediaOverlay.zip" "$RELEASES/MediaOverlay.zip"
    ditto -x -k "$TMP/MediaOverlay.zip" "$TMP/out"
    APP=$(find "$TMP/out" -maxdepth 2 -name '*.app' | head -1)
    [ -n "$APP" ] || { echo "No app found in the download." >&2; exit 1; }
  fi

  pkill -x MediaOverlay 2>/dev/null || true
  rm -rf "$DEST"
  ditto "$APP" "$DEST"
  # Not notarized: clear the quarantine flag so macOS opens it without the Gatekeeper warning.
  xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true
  echo "Installed $DEST"
  open "$DEST"
}

# A checkout to build from: the one this script sits in, or a fresh clone.
source_dir() {
  here=$(cd "$(dirname "$0")" 2>/dev/null && pwd || true)
  if [ -n "$here" ] && [ -f "$here/Cargo.toml" ] && [ -d "$here/crates/media-overlay" ]; then
    echo "$here"
  else
    command -v git >/dev/null || { echo "Building from source needs git." >&2; exit 1; }
    git clone --depth 1 "https://github.com/$REPO" "$TMP/src" >&2
    echo "$TMP/src"
  fi
}

install_linux() {
  BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
  case "$(uname -m)" in
    x86_64|amd64) ARCH=x86_64 ;;
    aarch64|arm64) ARCH=aarch64 ;;
    *) ARCH=$(uname -m) ;;
  esac

  BIN=""
  ICON_SRC=""
  if [ "$FROM_SOURCE" = 0 ]; then
    echo "Downloading Media Overlay"
    if curl -fsL -o "$TMP/linux.tar.gz" "$RELEASES/MediaOverlay-linux-$ARCH.tar.gz" 2>/dev/null; then
      mkdir -p "$TMP/out"
      tar -xzf "$TMP/linux.tar.gz" -C "$TMP/out"
      BIN=$(find "$TMP/out" -type f -name MediaOverlay | head -1)
      ICON_SRC=$(find "$TMP/out" -type f -name icon.png | head -1)
      # Built against a newer glibc than this system has: the loader would refuse it.
      if [ -n "$BIN" ] && ldd "$BIN" 2>&1 | grep -q "GLIBC_.* not found"; then
        echo "The release build needs a newer glibc than this system has; building from source."
        BIN=""
      fi
    else
      echo "No Linux build for $ARCH in the latest release; building from source."
    fi
  fi
  if [ -z "$BIN" ]; then
    command -v cargo >/dev/null || { echo "Building from source needs Rust: https://rustup.rs" >&2; exit 1; }
    SRC=$(source_dir)
    # Cargo says where it put the binary (target dir and target triple can both be configured).
    BIN=$(cd "$SRC" && cargo build --release -p media-overlay --message-format=json-render-diagnostics \
      | grep -o '"executable":"[^"]*/MediaOverlay"' | tail -1 | sed 's/^"executable":"//; s/"$//')
    ICON_SRC="$SRC/assets/icon.png"
  fi
  [ -x "$BIN" ] || { echo "No MediaOverlay binary found." >&2; exit 1; }

  # The runtime libraries the binary links or loads.
  missing=""
  for lib in libgtk-4.so.1 libgtk4-layer-shell.so libvulkan.so.1; do
    ldconfig -p 2>/dev/null | grep -q "$lib" || missing="$missing $lib"
  done
  if [ -n "$missing" ]; then
    echo "Missing:$missing" >&2
    echo "On Arch: sudo pacman -S gtk4 gtk4-layer-shell libpulse vulkan-icd-loader (and your GPU's Vulkan driver)" >&2
    echo "On Debian 13 / Ubuntu 24.10 or later: sudo apt install libgtk-4-1 libgtk4-layer-shell0 libvulkan1 mesa-vulkan-drivers pulseaudio-utils" >&2
    echo "(Ubuntu 24.04 doesn't package gtk4-layer-shell: build it from https://github.com/wmww/gtk4-layer-shell)" >&2
  fi

  pkill -x MediaOverlay 2>/dev/null || true
  mkdir -p "$BIN_DIR" "$DATA_DIR/applications" "$DATA_DIR/icons/hicolor/256x256/apps"
  # Copy then rename, so a running copy isn't overwritten in place.
  cp "$BIN" "$BIN_DIR/.MediaOverlay.new"
  chmod 755 "$BIN_DIR/.MediaOverlay.new"
  mv -f "$BIN_DIR/.MediaOverlay.new" "$BIN_DIR/MediaOverlay"

  [ -f "$ICON_SRC" ] && cp "$ICON_SRC" "$DATA_DIR/icons/hicolor/256x256/apps/media-overlay.png"

  # Exec= quoting from the desktop entry spec: the path in double quotes, " ` $ escaped as \\x,
  # a backslash as four of them, and % doubled.
  EXEC=$(printf '%s' "$BIN_DIR/MediaOverlay" | sed 's/\\/\\\\\\\\/g; s/["`$]/\\\\&/g; s/%/%%/g')
  cat > "$DATA_DIR/applications/media-overlay.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Media Overlay
Comment=A record that floats on your desktop and plays along with whatever is playing
Exec="$EXEC"
Icon=media-overlay
Terminal=false
Categories=AudioVideo;Audio;
StartupNotify=false
DESKTOP
  command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_DIR/applications" 2>/dev/null || true

  echo "Installed $BIN_DIR/MediaOverlay"
  case ":$PATH:" in *":$BIN_DIR:"*) ;; *) echo "Add $BIN_DIR to your PATH to run MediaOverlay from a terminal." ;; esac
  if [ -n "$WAYLAND_DISPLAY$DISPLAY" ]; then
    if command -v setsid >/dev/null; then
      setsid -f "$BIN_DIR/MediaOverlay" >/dev/null 2>&1 < /dev/null
    else
      nohup "$BIN_DIR/MediaOverlay" >/dev/null 2>&1 < /dev/null &
    fi
  fi
}

case "$(uname)" in
  Darwin) install_mac ;;
  Linux) install_linux ;;
  *) echo "Media Overlay runs on macOS and Linux." >&2; exit 1 ;;
esac
