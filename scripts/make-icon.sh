#!/bin/bash
# Makes crates/talo-app/macos/icon.icns from icon.svg, with macOS's own tools. The result is in the
# repository: run this only after changing the drawing.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../crates/talo-app/macos"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/icon.iconset"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    name="icon_${size}x${size}"
    if [ "$scale" = 2 ]; then
      name="$name@2x"
    fi
    sips -s format png -z $((size * scale)) $((size * scale)) icon.svg \
      --out "$work/icon.iconset/$name.png" >/dev/null
  done
done
iconutil -c icns "$work/icon.iconset" -o icon.icns
echo "crates/talo-app/macos/icon.icns"
