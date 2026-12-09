#!/bin/sh
# Packs the release build of the native app for macOS into dist/:
#   Otake-<version>-<arch>.dmg    a disk image with Otake.app and a link to Applications
# Usage: scripts/package-macos.sh [path/to/otake-desktop]
#        (default: target/release/otake-desktop)
# Build the binary first: scripts/build-web.sh, then cargo build --release -p otake-desktop.
# Runs on macOS only: it uses sips, iconutil, codesign and hdiutil, which come with the system.
#
# The app is signed ad hoc: enough for Apple silicon to run it, not a Developer ID and not
# notarized. A copy that came through a browser is held back by Gatekeeper until its owner
# allows it (README, Install).
set -eu

[ "$(uname -s)" = Darwin ] || { echo "package-macos.sh runs on macOS; this is $(uname -s)" >&2; exit 1; }

root=$(cd "$(dirname "$0")/.." && pwd)
desktop=${1:-"$root/target/release/otake-desktop"}
version=$("$desktop" --version | awk '{print $2}')
arch=$(lipo -archs "$desktop" | tr ' ' '-')
pack="$root/packaging/macos"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$root/dist"

# ----- Otake.app ---------------------------------------------------------
app="$work/image/Otake.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# The native app is also the command line (`Otake.app/Contents/MacOS/otake serve`).
cp "$desktop" "$app/Contents/MacOS/otake"
chmod 755 "$app/Contents/MacOS/otake"
# CFBundleVersion takes numbers and dots only: a pre-release loses its suffix there.
sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/${version%%-*}/" "$pack/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null

iconset="$work/Otake.iconset"
mkdir -p "$iconset"
for spec in 16:16x16 32:16x16@2x 32:32x32 64:32x32@2x 128:128x128 256:128x128@2x \
  256:256x256 512:256x256@2x 512:512x512 1024:512x512@2x; do
  pixels=${spec%%:*}
  sips -z "$pixels" "$pixels" "$pack/otake-icon-macos-1024.png" --out "$iconset/icon_${spec#*:}.png" >/dev/null
done
iconutil -c icns -o "$app/Contents/Resources/Otake.icns" "$iconset"

codesign --force --sign - "$app"
codesign --verify --strict "$app"

# ----- disk image --------------------------------------------------------
ln -s /Applications "$work/image/Applications"
image="$root/dist/Otake-$version-$arch.dmg"
# hdiutil now and then fails with "Resource busy" while Spotlight looks at the new volume;
# the next try works.
tries=0
until hdiutil create -quiet -ov -volname Otake -srcfolder "$work/image" -fs HFS+ -format UDZO "$image"; do
  tries=$((tries + 1))
  [ "$tries" -lt 3 ] || { echo "hdiutil could not write $image" >&2; exit 1; }
  sleep 3
done

ls -lh "$image"
