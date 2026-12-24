#!/usr/bin/env bash
# Regenerate assets/icon.{svg,png,icns,ico} from scripts/make_icons.py.
# Needs either `uv` or a python3 that has Pillow installed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if command -v uv >/dev/null 2>&1; then
  uv run --quiet --no-project --with pillow python "$root/scripts/make_icons.py" "$root/assets"
elif python3 -c 'import PIL' >/dev/null 2>&1; then
  python3 "$root/scripts/make_icons.py" "$root/assets"
else
  echo "error: need 'uv' (https://docs.astral.sh/uv/) or python3 with Pillow (pip install pillow)" >&2
  exit 1
fi
