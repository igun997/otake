#!/bin/sh
# Installs Otake from its GitHub release on Linux x86_64. Needs no root.
#
#   curl -fsSL https://raw.githubusercontent.com/igun997/otake/main/install.sh | sh
#       the desktop app: the AppImage as ~/.local/bin/otake, with a menu entry
#   curl -fsSL https://raw.githubusercontent.com/igun997/otake/main/install.sh | sh -s -- --server
#       the server and command line: the otake program from the tarball
#
# Environment:
#   OTAKE_VERSION   the release to install, such as v0.10.0 (default: the latest release)
#   OTAKE_BIN_DIR   where the program goes (default: $HOME/.local/bin)
#   OTAKE_BASE_URL  for testing only: a folder with SHA256SUMS and the release files,
#                   used instead of the GitHub download folder of the chosen release
set -eu

repo=igun997/otake
arch=x86_64

say() {
  printf '%s\n' "$*"
}

warn() {
  printf 'warning: %s\n' "$*" >&2
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Usage: install.sh [--server]

Installs Otake from its GitHub release into ~/.local/bin (no root needed).
  (default)  the desktop app, as ~/.local/bin/otake, with a menu entry
  --server   the server and command line, as ~/.local/bin/otake

Environment: OTAKE_VERSION (a release tag, default the latest), OTAKE_BIN_DIR.
EOF
}

fetch() {
  curl -fsSL --retry 2 -o "$2" "$1" || die "could not download $1"
}

# verify FILE NAME: the file must match its line in SHA256SUMS.
verify() {
  expected=$(awk -v name="$2" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1; exit } }' "$tmp/SHA256SUMS")
  [ -n "$expected" ] || die "SHA256SUMS has no checksum for $2; nothing was installed"
  actual=$(sha256sum "$1" | awk '{ print $1 }')
  [ "$actual" = "$expected" ] || die "checksum mismatch for $2 (the release says $expected, the download is $actual); nothing was installed"
}

# place FILE TARGET: copies FILE to TARGET as an executable, replacing what is there.
place() {
  cp "$1" "$2.new"
  chmod 755 "$2.new"
  mv -f "$2.new" "$2"
}

install_desktop() {
  appimage="Otake-$version-$arch.AppImage"
  fetch "$base/$appimage" "$tmp/$appimage"
  verify "$tmp/$appimage" "$appimage"
  mkdir -p "$bin_dir"
  place "$tmp/$appimage" "$bin_dir/otake"
  say "installed the desktop app: $bin_dir/otake"

  # The icon lives inside the AppImage. Extracting it needs no FUSE.
  chmod 755 "$tmp/$appimage"
  icon_path=usr/share/icons/hicolor/256x256/apps/otake.png
  if (cd "$tmp" && "./$appimage" --appimage-extract "$icon_path" >/dev/null 2>&1) \
    && [ -f "$tmp/squashfs-root/$icon_path" ]; then
    mkdir -p "$data_home/icons/hicolor/256x256/apps"
    cp "$tmp/squashfs-root/$icon_path" "$data_home/icons/hicolor/256x256/apps/otake.png"
  else
    warn "could not read the icon from the AppImage; the menu entry will have none"
  fi

  mkdir -p "$data_home/applications"
  {
    printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Otake' 'GenericName=Knowledge Base' \
      'Comment=Linked Markdown notes, searchable together with images, PDFs, audio and video' \
      "Exec=\"$bin_dir/otake\"" 'Icon=otake' 'Terminal=false' 'Categories=Office;' \
      'Keywords=notes;markdown;knowledge;wiki;workspace;' 'StartupWMClass=otake'
  } > "$data_home/applications/otake.desktop"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$data_home/applications" >/dev/null 2>&1 || true
  fi
  say "added the menu entry: $data_home/applications/otake.desktop"
}

install_server() {
  tarball="$bundle.tar.gz"
  fetch "$base/$tarball" "$tmp/$tarball"
  verify "$tmp/$tarball" "$tarball"
  tar -xzf "$tmp/$tarball" -C "$tmp" "$bundle/otake"
  mkdir -p "$bin_dir"
  place "$tmp/$bundle/otake" "$bin_dir/otake"
  say "installed the server and command line: $bin_dir/otake"
}

main() {
  mode=desktop
  while [ $# -gt 0 ]; do
    case $1 in
      --server) mode=server ;;
      -h | --help) usage; exit 0 ;;
      *) die "unknown option: $1 (see install.sh --help)" ;;
    esac
    shift
  done

  os=$(uname -s)
  machine=$(uname -m)
  [ "$os" != Darwin ] || die "this installer is for Linux. On a Mac with Apple silicon, open the disk image (Otake-<version>-arm64.dmg) of the latest release: https://github.com/$repo/releases/latest"
  [ "$os" = Linux ] || die "this installer is for Linux; this system is $os. Build Otake from source instead (see the README, Build)."
  [ "$machine" = x86_64 ] || die "there is no release for $machine: Otake publishes Linux x86_64 builds only. Build from source instead (see the README, Build)."
  for tool in curl sha256sum awk sed tar mktemp; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is needed but is not installed"
  done
  [ -n "${HOME:-}" ] || die "HOME is not set"

  tmp=$(mktemp -d "${TMPDIR:-/tmp}/otake-install.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM

  if [ -n "${OTAKE_VERSION:-}" ]; then
    tag=$OTAKE_VERSION
    case $tag in v*) ;; *) tag=v$tag ;; esac
  else
    # The page of the latest release redirects to the page of its tag.
    latest=$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest") \
      || die "could not read the latest release from GitHub; set OTAKE_VERSION to a release such as v0.10.0"
    tag=${latest##*/}
  fi
  case $tag in
    v[0-9]*) ;;
    *) die "not a release tag: '$tag'" ;;
  esac
  case $tag in
    *[!A-Za-z0-9._+-]*) die "not a release tag: '$tag'" ;;
  esac

  version=${tag#v}
  bundle="otake-$version-$arch-linux"
  base=${OTAKE_BASE_URL:-https://github.com/$repo/releases/download/$tag}
  bin_dir=${OTAKE_BIN_DIR:-$HOME/.local/bin}
  data_home=${XDG_DATA_HOME:-$HOME/.local/share}

  say "Installing Otake $version ($mode) into $bin_dir"
  fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"
  case $mode in
    desktop) install_desktop ;;
    server) install_server ;;
  esac

  case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) warn "$bin_dir is not on your PATH. Add this line to your shell's startup file: export PATH=\"$bin_dir:\$PATH\"" ;;
  esac
  if ! command -v ffmpeg >/dev/null 2>&1; then
    warn "ffmpeg is not installed. Otake needs it for audio, video and image conversion. Debian and Ubuntu: sudo apt install ffmpeg"
  fi

  say ""
  if [ "$mode" = desktop ]; then
    say "Done. Start the app with: otake"
    say "If it stops with a FUSE error, run it with: APPIMAGE_EXTRACT_AND_RUN=1 otake"
  else
    say "Done. Next: otake server init (asks for the workspace folder, the address and an admin token),"
    say "then: otake serve. The README, Run, Server section has the details."
  fi
}

main "$@"
