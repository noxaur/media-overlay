#!/usr/bin/env bash
# Generate the AUR recipe from the published Linux archive.
set -euo pipefail
version=${1:?expected release version}
dir=${2:-build}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
templates=$(dirname "$0")/../packaging

digest() {
    sha256sum "$1" | cut -d' ' -f1
}

linux=$(digest "$dir/MediaOverlay-linux-x86_64.tar.gz")
desktop=$(digest "$templates/media-overlay.desktop")
mkdir -p "$dir/aur"
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$linux/g" -e "s/@DESKTOP_SHA256@/$desktop/g" \
    "$templates/PKGBUILD.in" > "$dir/aur/PKGBUILD"
cp "$templates/media-overlay.desktop" "$dir/aur/"
