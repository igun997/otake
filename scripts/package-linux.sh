#!/bin/sh
# Packs release binaries for Linux desktops and servers into dist/:
#   Otake-<version>-<arch>.AppImage        the desktop app (otake-desktop)
#   otake-<version>-<arch>-linux.tar.gz    both binaries: otake (server, command line) and otake-desktop
# Usage: scripts/package-linux.sh [path/to/otake [path/to/otake-desktop]]
#        (default: target/release/otake and target/release/otake-desktop)
# Build the binaries first: scripts/build-web.sh, then cargo build --release.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
binary=${1:-"$root/target/release/otake"}
desktop=${2:-"$root/target/release/otake-desktop"}
arch=$(uname -m)
version=$("$binary" --version | awk '{print $2}')
tool_version=1.9.0
brand="$root/assets/brand"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$root/dist"

# ----- tarball -----------------------------------------------------------
bundle="otake-$version-$arch-linux"
install -Dm755 "$binary" "$work/$bundle/otake"
install -Dm755 "$desktop" "$work/$bundle/otake-desktop"
install -m644 "$root/LICENSE" "$root/README.md" "$work/$bundle/"
tar -C "$work" -czf "$root/dist/$bundle.tar.gz" "$bundle"

# ----- AppImage ----------------------------------------------------------
appdir="$work/Otake.AppDir"
# The desktop app is also the command line (`Otake.AppImage serve`), so it is all the AppImage needs.
install -Dm755 "$desktop" "$appdir/usr/bin/otake"
install -Dm644 "$root/packaging/appimage/otake.desktop" "$appdir/otake.desktop"
install -Dm644 "$root/packaging/appimage/otake.desktop" "$appdir/usr/share/applications/otake.desktop"
install -Dm644 "$brand/otake-icon-256.png" "$appdir/otake.png"
ln -s otake.png "$appdir/.DirIcon"
for size in 16 32 48 64 128 256 512; do
  install -Dm644 "$brand/otake-icon-$size.png" "$appdir/usr/share/icons/hicolor/${size}x$size/apps/otake.png"
done
install -Dm644 "$brand/otake-icon.svg" "$appdir/usr/share/icons/hicolor/scalable/apps/otake.svg"
cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
exec "${APPDIR:-$(dirname "$(readlink -f "$0")")}/usr/bin/otake" "$@"
APPRUN
chmod 755 "$appdir/AppRun"

# appimagetool is itself an AppImage; extract-and-run needs no FUSE on the build machine.
tool=${APPIMAGETOOL:-"$root/target/appimagetool-$tool_version-$arch.AppImage"}
if [ ! -x "$tool" ]; then
  mkdir -p "$(dirname "$tool")"
  curl -fsSL -o "$tool" \
    "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-$arch.AppImage"
  chmod 755 "$tool"
fi
ARCH=$arch "$tool" --appimage-extract-and-run "$appdir" "$root/dist/Otake-$version-$arch.AppImage"

ls -lh "$root/dist/$bundle.tar.gz" "$root/dist/Otake-$version-$arch.AppImage"
