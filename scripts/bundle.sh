#!/bin/sh
# Builds build/MediaOverlay.app.
#   --run        launch it afterwards
#   --universal  Apple silicon + Intel (what releases ship)
#   --zip        also write build/MediaOverlay.zip for a release
# VERSION=1.2.3 sets the version shown in Finder.
set -e
cd "$(dirname "$0")/.."

RUN=0; UNIVERSAL=0; ZIP=0
for arg in "$@"; do
  case "$arg" in
    --run) RUN=1 ;;
    --universal) UNIVERSAL=1 ;;
    --zip) ZIP=1 ;;
    *) echo "unknown option: $arg" >&2; exit 1 ;;
  esac
done
VERSION="${VERSION:-0.1.0}"
BUILD_NUMBER="${BUILD_NUMBER:-$(git rev-list --count HEAD 2>/dev/null || echo 1)}"

if [ "$UNIVERSAL" = 1 ]; then
  swift build -c release --arch arm64 --arch x86_64
  BIN="$(swift build -c release --arch arm64 --arch x86_64 --show-bin-path)/MediaOverlay"
  ARCHS="-arch arm64 -arch x86_64"
else
  swift build -c release
  BIN=.build/release/MediaOverlay
  ARCHS=""
fi

APP=build/MediaOverlay.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/MediaOverlay"

# Now Playing bridge: loaded into /usr/bin/perl at runtime (see NowPlaying.swift).
# shellcheck disable=SC2086
clang -dynamiclib -fobjc-arc -O2 $ARCHS -mmacosx-version-min=15.0 -framework Foundation -framework AppKit \
  -o "$APP/Contents/Resources/MediaRemoteBridge.dylib" Bridge/MediaRemoteBridge.m

# The settings' hand-drawn font.
cp Sources/OverlayUI/Resources/Excalifont-Regular.woff2 Sources/OverlayUI/Resources/Excalifont-OFL.txt "$APP/Contents/Resources/"

# App icon, drawn by the app itself from the real disc views.
ICONSET=build/AppIcon.iconset
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
"$BIN" --render-icon build/icon-1024.png
for size in 16 32 128 256 512; do
  sips -z $size $size build/icon-1024.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double build/icon-1024.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>codes.t3.media-overlay</string>
  <key>CFBundleName</key><string>Media Overlay</string>
  <key>CFBundleDisplayName</key><string>Media Overlay</string>
  <key>CFBundleExecutable</key><string>MediaOverlay</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD_NUMBER</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAudioCaptureUsageDescription</key><string>Media Overlay listens to what your Mac is playing so the scribble around the record can move with the music. Nothing is recorded or stored.</string>
</dict>
</plist>
PLIST

# No Apple Developer account: sign ad hoc so the system can still identify it.
codesign --force --deep --sign - "$APP"
codesign --verify --strict "$APP"
echo "built $APP ($VERSION, build $BUILD_NUMBER)"

if [ "$ZIP" = 1 ]; then
  rm -f build/MediaOverlay.zip
  ditto -c -k --keepParent "$APP" build/MediaOverlay.zip
  echo "zipped build/MediaOverlay.zip"
fi

if [ "$RUN" = 1 ]; then
  pkill -x MediaOverlay 2>/dev/null || true
  open "$APP"
fi
