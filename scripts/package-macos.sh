#!/usr/bin/env bash
# Build "Retro Music Player.app" and a .dmg into dist/.
#
#   scripts/package-macos.sh                 # host architecture
#   scripts/package-macos.sh --target x86_64-apple-darwin
#   scripts/package-macos.sh --universal     # arm64 + x86_64 via lipo
#   scripts/package-macos.sh --no-dmg        # stop after the .app
#
# The bundle is ad-hoc signed (not notarized). No sudo needed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

die() { echo "error: $*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "'$1' not found. $2"; }

[[ "$(uname -s)" == "Darwin" ]] || die "this script must run on macOS"

bin_name="retro-music-player"
app_name="Retro Music Player"
bundle_id="io.github.bsommers.retro-music-player"
target=""
universal=0
make_dmg=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) [[ $# -ge 2 ]] || die "--target needs a value"; target="$2"; shift 2 ;;
    --universal) universal=1; shift ;;
    --no-dmg) make_dmg=0; shift ;;
    -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done
if [[ $universal -eq 1 && -n "$target" ]]; then
  die "use either --target or --universal, not both"
fi

need cargo "Install Rust from https://rustup.rs"
need codesign "Install the Xcode Command Line Tools: xcode-select --install"
[[ -f assets/icon.icns ]] || die "assets/icon.icns missing; run scripts/make-icons.sh"

pkgid="$(cargo pkgid -p "$bin_name")"
version="${pkgid##*[#@]}"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
# libopenmpt uses C++17 library features that need at least this.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-10.15}"

build() { # build <triple-or-empty>; prints the path of the binary
  if [[ -n "$1" ]]; then
    cargo build --release --locked -p "$bin_name" --target "$1" >&2
    echo "$target_dir/$1/release/$bin_name"
  else
    cargo build --release --locked -p "$bin_name" >&2
    echo "$target_dir/release/$bin_name"
  fi
}

stage="$(mktemp -d "${TMPDIR:-/tmp}/rmp-pkg.XXXXXX")"
trap 'rm -rf "${stage:?}"' EXIT

if [[ $universal -eq 1 ]]; then
  need lipo "Install the Xcode Command Line Tools: xcode-select --install"
  if command -v rustup >/dev/null 2>&1; then
    installed="$(rustup target list --installed)"
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
      grep -qx "$t" <<<"$installed" || die "Rust target $t is not installed. Run: rustup target add $t"
    done
  fi
  arm="$(build aarch64-apple-darwin)"
  x86="$(build x86_64-apple-darwin)"
  lipo -create -output "$stage/$bin_name" "$arm" "$x86"
  arch="universal"
else
  cp "$(build "$target")" "$stage/$bin_name"
  if [[ -n "$target" ]]; then arch="${target%%-*}"; else arch="$(uname -m)"; fi
  [[ "$arch" == "aarch64" ]] && arch="arm64"
fi

dist="$root/dist"
app="$dist/$app_name.app"
mkdir -p "$dist"
if [[ -e "$app" ]]; then rm -rf "${dist:?}/${app_name:?}.app"; fi
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$stage/$bin_name" "$app/Contents/MacOS/$bin_name"
chmod 755 "$app/Contents/MacOS/$bin_name"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
for f in LICENSE NOTICE THIRD_PARTY_LICENSES.md; do
  if [[ -f "$f" ]]; then cp "$f" "$app/Contents/Resources/$f"; fi
done
cp crates/retro-tracker/vendor/libopenmpt/LICENSE "$app/Contents/Resources/LICENSE.libopenmpt"
cp crates/retro-tracker/vendor/hivelytracker/LICENSE "$app/Contents/Resources/LICENSE.hivelytracker"

doc_type() { # doc_type <name> <ext>...
  local name="$1"; shift
  echo "    <dict>"
  echo "      <key>CFBundleTypeName</key><string>$name</string>"
  echo "      <key>CFBundleTypeRole</key><string>Viewer</string>"
  echo "      <key>LSHandlerRank</key><string>Alternate</string>"
  echo "      <key>CFBundleTypeExtensions</key>"
  echo "      <array>"
  for ext in "$@"; do echo "        <string>$ext</string>"; done
  echo "      </array>"
  echo "    </dict>"
}

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$app_name</string>
  <key>CFBundleDisplayName</key><string>$app_name</string>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleExecutable</key><string>$bin_name</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Licensed under the Apache License 2.0</string>
  <key>CFBundleDocumentTypes</key>
  <array>
$(doc_type "MIDI File" mid midi kar rmi)
$(doc_type "Tracker Module" mod xm it s3m ahx hvl)
  </array>
</dict>
</plist>
PLIST

if command -v plutil >/dev/null 2>&1; then
  plutil -lint "$app/Contents/Info.plist" >/dev/null || die "generated Info.plist is invalid"
fi

codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "built: $app"

if [[ $make_dmg -eq 1 ]]; then
  need hdiutil "hdiutil ships with macOS; pass --no-dmg to skip the disk image"
  dmg="$dist/$bin_name-$version-macos-$arch.dmg"
  dmg_src="$stage/dmg"
  mkdir -p "$dmg_src"
  cp -R "$app" "$dmg_src/"
  ln -s /Applications "$dmg_src/Applications"
  hdiutil create -quiet -volname "$app_name" -srcfolder "$dmg_src" -ov -format UDZO "$dmg"
  echo "built: $dmg"
fi
