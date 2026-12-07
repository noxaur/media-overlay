#!/bin/sh
# curl -fsSL https://raw.githubusercontent.com/noxaur/media-overlay/main/install.sh | sh
set -e
URL=https://github.com/noxaur/media-overlay/releases/latest/download/MediaOverlay.zip

[ "$(uname)" = Darwin ] || { echo "Media Overlay needs macOS." >&2; exit 1; }
MAJOR=$(sw_vers -productVersion | cut -d. -f1)
[ "$MAJOR" -ge 15 ] || { echo "Media Overlay needs macOS 15 or later." >&2; exit 1; }

DEST_DIR=/Applications
[ -w "$DEST_DIR" ] || { DEST_DIR="$HOME/Applications"; mkdir -p "$DEST_DIR"; }
DEST="$DEST_DIR/Media Overlay.app"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
echo "Downloading Media Overlay"
curl -fL --progress-bar -o "$TMP/MediaOverlay.zip" "$URL"
ditto -x -k "$TMP/MediaOverlay.zip" "$TMP/out"
APP=$(find "$TMP/out" -maxdepth 2 -name '*.app' | head -1)
[ -n "$APP" ] || { echo "No app found in the download." >&2; exit 1; }

pkill -x MediaOverlay 2>/dev/null || true
rm -rf "$DEST"
ditto "$APP" "$DEST"
# Not notarized: clear the quarantine flag so macOS opens it without the Gatekeeper warning.
xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true
echo "Installed $DEST"
open "$DEST"
