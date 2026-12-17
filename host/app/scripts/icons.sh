#!/bin/bash
# Render the app and tray icons from the SVG marks (needs rsvg-convert and ImageMagick).
set -euo pipefail
cd "$(dirname "$0")/../src-tauri/icons"
for s in 32 64 128 256 512; do rsvg-convert -w $s -h $s mark.svg -o mark-$s.png; done
cp mark-32.png 32x32.png
cp mark-128.png 128x128.png
cp mark-256.png 128x128@2x.png
cp mark-512.png icon.png
magick mark-256.png mark-128.png mark-64.png mark-32.png icon.ico
rm -f mark-*.png
rsvg-convert -w 64 -h 64 tray.svg -o tray.png
rsvg-convert -w 64 -h 64 tray-live.svg -o tray-live.png
