#!/usr/bin/env bash
# Build dist/retro-music-player-<version>-linux-<arch>.tar.gz
# (binary, .desktop file, icons, install.sh, LICENSE, README).
#
#   scripts/package-linux.sh
#   scripts/package-linux.sh --target aarch64-unknown-linux-gnu
#
# Also builds an AppImage when `appimagetool` is on PATH. No sudo needed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

die() { echo "error: $*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "'$1' not found. $2"; }

[[ "$(uname -s)" == "Linux" ]] || die "this script must run on Linux"

bin_name="retro-music-player"
app_name="Retro Music Player"
target=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) [[ $# -ge 2 ]] || die "--target needs a value"; target="$2"; shift 2 ;;
    -h|--help) sed -n '2,8p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

need cargo "Install Rust from https://rustup.rs"
need tar "Install tar with your package manager"
[[ -f assets/icon.png && -f assets/icon.svg ]] || die "icons missing; run scripts/make-icons.sh"
[[ -f scripts/linux/install.sh ]] || die "scripts/linux/install.sh missing"

pkgid="$(cargo pkgid -p "$bin_name")"
version="${pkgid##*[#@]}"
target_dir="${CARGO_TARGET_DIR:-$root/target}"

if [[ -n "$target" ]]; then
  cargo build --release --locked -p "$bin_name" --target "$target"
  bin="$target_dir/$target/release/$bin_name"
  arch="${target%%-*}"
else
  cargo build --release --locked -p "$bin_name"
  bin="$target_dir/release/$bin_name"
  arch="$(uname -m)"
fi
[[ -x "$bin" ]] || die "build did not produce $bin"

desktop_file() { # desktop_file <Exec value>
  cat <<DESKTOP
[Desktop Entry]
Type=Application
Name=$app_name
Comment=Play MIDI files and tracker modules from classic retro music libraries
Exec=$1 %f
Icon=$bin_name
Terminal=false
Categories=AudioVideo;Audio;Player;
MimeType=audio/midi;audio/x-mod;audio/x-xm;audio/x-it;audio/x-s3m;
Keywords=midi;mod;tracker;chiptune;c64;
DESKTOP
}

name="$bin_name-$version-linux-$arch"
stage="$(mktemp -d "${TMPDIR:-/tmp}/rmp-pkg.XXXXXX")"
trap 'rm -rf "${stage:?}"' EXIT
pkg="$stage/$name"
mkdir -p "$pkg"

cp "$bin" "$pkg/$bin_name"
chmod 755 "$pkg/$bin_name"
cp assets/icon.png "$pkg/$bin_name.png"
cp assets/icon.svg "$pkg/$bin_name.svg"
desktop_file "$bin_name" > "$pkg/$bin_name.desktop"
cp scripts/linux/install.sh "$pkg/install.sh"
chmod 755 "$pkg/install.sh"
for f in LICENSE NOTICE THIRD_PARTY_LICENSES.md; do
  if [[ -f "$f" ]]; then cp "$f" "$pkg/"; fi
done
cp crates/retro-tracker/vendor/libopenmpt/LICENSE "$pkg/LICENSE.libopenmpt"
cp crates/retro-tracker/vendor/hivelytracker/LICENSE "$pkg/LICENSE.hivelytracker"
if [[ -f README.md ]]; then cp README.md "$pkg/"; fi

mkdir -p dist
tarball="$root/dist/$name.tar.gz"
tar -C "$stage" -czf "$tarball" "$name"
echo "built: $tarball"

if command -v appimagetool >/dev/null 2>&1; then
  appdir="$stage/AppDir"
  mkdir -p "$appdir/usr/bin"
  cp "$bin" "$appdir/usr/bin/$bin_name"
  cp assets/icon.png "$appdir/$bin_name.png"
  desktop_file "$bin_name" > "$appdir/$bin_name.desktop"
  cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/usr/bin/retro-music-player" "$@"
APPRUN
  chmod 755 "$appdir/AppRun"
  appimage="$root/dist/$name.AppImage"
  ARCH="$arch" appimagetool "$appdir" "$appimage"
  echo "built: $appimage"
else
  echo "note: appimagetool not found; skipping the AppImage"
fi
