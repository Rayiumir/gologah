#!/usr/bin/env bash
# Build a self-contained AppImage. Requires: cargo, linuxdeploy
# (https://github.com/linuxdeploy/linuxdeploy), and the build dependencies
# from the README.
set -euo pipefail

cd "$(dirname "$0")/../.."

APPDIR="$(mktemp -d)/gologah.AppDir"
trap 'rm -rf "$(dirname "$APPDIR")"' EXIT
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/icons/hicolor/512x512/apps" "$APPDIR/usr/share/applications"

cargo build --locked --release -p gologah
cp target/release/gologah "$APPDIR/usr/bin/"

cp logo/logo.png "$APPDIR/usr/share/icons/hicolor/512x512/apps/gologah.png"
cp logo/logo.png "$APPDIR/gologah.png"
sed 's|^Exec=.*|Exec=gologah|' debian/gologah.desktop > "$APPDIR/usr/share/applications/gologah.desktop"
cp "$APPDIR/usr/share/applications/gologah.desktop" "$APPDIR/gologah.desktop"

LINUXDEPLOY="${LINUXDEPLOY:-linuxdeploy-x86_64.AppImage}"
if ! command -v "$LINUXDEPLOY" >/dev/null 2>&1; then
    curl -fL -o "$LINUXDEPLOY" \
        "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage"
    chmod +x "$LINUXDEPLOY"
fi

OUTPUT="Gologah-x86_64.AppImage" "$LINUXDEPLOY" \
    --appdir "$APPDIR" \
    --desktop-file gologah.desktop \
    --icon-file "$APPDIR/gologah.png" \
    --output appimage

echo "Built $(pwd)/Gologah-x86_64.AppImage"
