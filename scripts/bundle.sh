#!/bin/sh
# Builds build/MediaOverlay.app.
#   --run        launch it afterwards
#   --universal  Apple silicon + Intel (what releases ship)
#   --prebuilt-universal  combine CI artifacts under build/slices/<target>/
#   --zip        also write build/MediaOverlay.zip for a release
# VERSION=1.2.3 sets the version shown in Finder.
# MOLTENVK=path/to/libMoltenVK.dylib bundles that MoltenVK instead of the pinned release.
set -e
cd "$(dirname "$0")/.."

RUN=0; UNIVERSAL=0; PREBUILT=0; ZIP=0
for arg in "$@"; do
  case "$arg" in
    --run) RUN=1 ;;
    --universal) UNIVERSAL=1 ;;
    --prebuilt-universal) UNIVERSAL=1; PREBUILT=1 ;;
    --zip) ZIP=1 ;;
    *) echo "unknown option: $arg" >&2; exit 1 ;;
  esac
done
VERSION="${VERSION:-0.1.0}"
BUILD_NUMBER="${BUILD_NUMBER:-$(git rev-list --count HEAD 2>/dev/null || echo 1)}"

# The oldest macOS the bundle runs on (also what Cargo links against).
export MACOSX_DEPLOYMENT_TARGET=15.0

build() { cargo build --locked --release -p media-overlay -p mediaremote-bridge "$@"; }

if [ "$UNIVERSAL" = 1 ]; then
  if [ "$PREBUILT" = 1 ]; then
    arm=build/slices/aarch64-apple-darwin
    intel=build/slices/x86_64-apple-darwin
  else
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
      rustup target list --installed 2>/dev/null | grep -qx "$t" || rustup target add "$t"
      build --target "$t"
    done
    arm=target/aarch64-apple-darwin/release
    intel=target/x86_64-apple-darwin/release
  fi
  mkdir -p build/universal
  lipo -create -output build/universal/MediaOverlay "$arm/MediaOverlay" "$intel/MediaOverlay"
  lipo -create -output build/universal/MediaRemoteBridge.dylib \
    "$arm/libmediaremote_bridge.dylib" "$intel/libmediaremote_bridge.dylib"
  # Artifact downloads discard executable permissions.
  chmod +x build/universal/MediaOverlay
  BIN=build/universal/MediaOverlay
  BRIDGE=build/universal/MediaRemoteBridge.dylib
  lipo "$BIN" -verify_arch arm64 x86_64
  lipo "$BRIDGE" -verify_arch arm64 x86_64
else
  build
  BIN=target/release/MediaOverlay
  BRIDGE=target/release/libmediaremote_bridge.dylib
fi

# MoltenVK: Vulkan on Metal, which everything is drawn with (overlay-gpu finds it in Contents/Frameworks).
# The pinned Khronos release, universal like the app, is downloaded once into build/.
MVK_VERSION=v1.4.2
MVK_SHA256=f95765a6229cb7b915990a2890ce12ebe36a730b021545d3d52ae69ce4c4024e
if [ -z "$MOLTENVK" ]; then
  MOLTENVK="build/moltenvk-$MVK_VERSION/libMoltenVK.dylib"
  if [ ! -f "$MOLTENVK" ]; then
    echo "Downloading MoltenVK $MVK_VERSION"
    mkdir -p "build/moltenvk-$MVK_VERSION"
    curl -fL --progress-bar -o build/MoltenVK-macos.tar \
      "https://github.com/KhronosGroup/MoltenVK/releases/download/$MVK_VERSION/MoltenVK-macos.tar"
    echo "$MVK_SHA256  build/MoltenVK-macos.tar" | shasum -a 256 -c - >/dev/null \
      || { echo "MoltenVK download doesn't match its checksum" >&2; rm -f build/MoltenVK-macos.tar; exit 1; }
    tar -xf build/MoltenVK-macos.tar -C "build/moltenvk-$MVK_VERSION" --strip-components 5 \
      MoltenVK/MoltenVK/dynamic/dylib/macOS/libMoltenVK.dylib
    rm build/MoltenVK-macos.tar
  fi
fi
[ -f "$MOLTENVK" ] || { echo "no MoltenVK at $MOLTENVK" >&2; exit 1; }
if [ "$UNIVERSAL" = 1 ]; then
  for arch in arm64 x86_64; do
    lipo -archs "$MOLTENVK" | tr ' ' '\n' | grep -qx "$arch" || { echo "$MOLTENVK has no $arch slice" >&2; exit 1; }
  done
fi

APP=build/MediaOverlay.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
cp "$BIN" "$APP/Contents/MacOS/MediaOverlay"
cp "$MOLTENVK" "$APP/Contents/Frameworks/libMoltenVK.dylib"

# Now Playing bridge: loaded into /usr/bin/perl at runtime (see crates/overlay-mac/src/media.rs).
cp "$BRIDGE" "$APP/Contents/Resources/MediaRemoteBridge.dylib"

# The settings' hand-drawn font (and its licence).
cp assets/fonts/* "$APP/Contents/Resources/"

# App icon, drawn by the app itself from the real disc scene.
ICONSET=build/AppIcon.iconset
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
MO_VULKAN="$MOLTENVK" "$BIN" --render-icon build/icon-1024.png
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
  <key>NSAppleEventsUsageDescription</key><string>Media Overlay asks Spotify to play tracks and artists you drop on the record.</string>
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
