#!/usr/bin/env bash
# Install Retro Music Player for the current user under ~/.local (no sudo).
# Run from the unpacked release folder. Pass --uninstall to remove it again.
# Set PREFIX to install somewhere other than ~/.local.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
name="retro-music-player"
prefix="${PREFIX:-$HOME/.local}"
bin_dir="$prefix/bin"
app_dir="$prefix/share/applications"
icon_dir="$prefix/share/icons/hicolor"

if [[ "${1:-}" == "--uninstall" ]]; then
  rm -f "${bin_dir:?}/${name:?}" \
    "${app_dir:?}/${name:?}.desktop" \
    "${icon_dir:?}/scalable/apps/${name:?}.svg" \
    "${icon_dir:?}/512x512/apps/${name:?}.png"
  echo "removed $name from $prefix"
  exit 0
fi

for f in "$name" "$name.svg" "$name.png" "$name.desktop"; do
  [[ -f "$here/$f" ]] || { echo "error: $here/$f is missing; run this from the unpacked release" >&2; exit 1; }
done

mkdir -p "$bin_dir" "$app_dir" "$icon_dir/scalable/apps" "$icon_dir/512x512/apps"
install -m 755 "$here/$name" "$bin_dir/$name"
install -m 644 "$here/$name.svg" "$icon_dir/scalable/apps/$name.svg"
install -m 644 "$here/$name.png" "$icon_dir/512x512/apps/$name.png"
sed "s|^Exec=.*|Exec=$bin_dir/$name %f|" "$here/$name.desktop" > "$app_dir/$name.desktop"
chmod 644 "$app_dir/$name.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$app_dir" || true
fi

echo "installed $bin_dir/$name"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "note: $bin_dir is not on your PATH" ;;
esac
