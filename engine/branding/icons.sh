#!/bin/bash
# Render the Pyrovision icons over upstream Vibepollo's, keeping upstream's file names and
# formats (the branding patch, the last in engine/patches). Needs rsvg-convert,
# ImageMagick (magick) and python3.
#
#   branding/icons.sh [vibepollo-checkout]     # default: engine/work/vibepollo
#
# Sources: mark.svg (the app icon: flame + goggle lens on a charcoal panel) and
# badge-<state>.svg (the tray state badge, inserted at the <!--badge--> marker).
# The macOS .icns is left alone (macOS isn't a Pyrovision target).
set -euo pipefail

branding=$(cd "$(dirname "$0")" && pwd)
src=${1:-$branding/../work/vibepollo}
src=$(cd "$src" && pwd)
# Vibepollo ships two web UIs (v2 and the default legacy one) with identical image sets
imgs=("$src/src_assets/common/assets/web/public/images" "$src/src_assets/common/assets/web-legacy/public/images")
[[ -f $src/apollo.svg && -d ${imgs[0]} && -d ${imgs[1]} ]] || { echo "not a Vibepollo checkout: $src" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# svg <state|""> > out.svg: the mark, with the state's badge if any.
svg() {
  if [[ -n $1 ]]; then
    sed -e "/<!--badge-->/{r $branding/badge-$1.svg" -e 'd}' "$branding/mark.svg"
  else
    sed -e '/<!--badge-->/d' "$branding/mark.svg"
  fi
}

png() { rsvg-convert -w "$2" -h "$2" "$1" -o "$3"; }

# ico [--bmp] out.ico in.svg sizes...: PNG-compressed entries, like upstream's web icons
# (16-256 px: the tray at any DPI and the favicon).
# With --bmp, entries below 256 px are 32-bit BMPs, like a Windows executable icon (the
# resource compiler and NSIS take those everywhere).
ico() {
  local bmp=0; [[ $1 == --bmp ]] && { bmp=1; shift; }
  local out=$1 in=$2; shift 2
  local args=()
  for s in "$@"; do
    png "$in" "$s" "$tmp/ico-$s.png"
    args+=("$tmp/ico-$s.png")
    if ((bmp && s < 256)); then
      magick "$tmp/ico-$s.png" -depth 8 "rgba:$tmp/ico-$s.rgba"
      args[-1]=$tmp/ico-$s.rgba:$s
    fi
  done
  python3 - "$out" "${args[@]}" <<'PY'
import struct, sys

def bmp(path, size):
    rgba = open(path, 'rb').read()
    rows = [rgba[y * size * 4:(y + 1) * size * 4] for y in range(size)]
    pixels = b''.join(bytes(c for i in range(0, len(r), 4) for c in (r[i + 2], r[i + 1], r[i], r[i + 3]))
                      for r in reversed(rows))
    mask = b'\0' * (((size + 31) // 32) * 4 * size)  # alpha channel decides; AND mask all clear
    header = struct.pack('<IiiHHIIiiII', 40, size, size * 2, 1, 32, 0, len(pixels) + len(mask), 0, 0, 0, 0)
    return header + pixels + mask

out, args = sys.argv[1], sys.argv[2:]
entries = []
for a in args:
    if a.endswith('.png'):
        b = open(a, 'rb').read()
        w, h = struct.unpack('>II', b[16:24])
    else:
        path, size = a.rsplit(':', 1)
        w = h = int(size)
        b = bmp(path, w)
    entries.append((w, h, b))
offset = 6 + 16 * len(entries)
data = struct.pack('<HHH', 0, 1, len(entries))
for w, h, b in entries:
    data += struct.pack('<BBBBHHII', w % 256, h % 256, 0, 0, 1, 32, len(b), offset)
    offset += len(b)
with open(out, 'wb') as f:
    f.write(data + b''.join(b for _, _, b in entries))
PY
  rm -f "$tmp"/ico-*
}

web_ico_sizes=(16 24 32 48 64 128 256)

# App icon: hicolor scalable icon (.desktop/metainfo, installed as apollo.svg and as the
# tray default apollo-tray.svg) and the CPack icon.
svg "" > "$src/apollo.svg"
png "$src/apollo.svg" 256 "$src/apollo.png"

# Windows executable/installer icon.
ico --bmp "$src/apollo.ico" "$src/apollo.svg" 256 128 64 48 32 24 16

for img in "${imgs[@]}"; do
  # Web UI: favicon and navbar logo.
  ico "$img/apollo.ico" "$src/apollo.svg" "${web_ico_sizes[@]}"
  cp "$src/apollo.svg" "$img/logo-apollo.svg"
  png "$src/apollo.svg" 16 "$img/logo-apollo-16.png"
  png "$src/apollo.svg" 45 "$img/logo-apollo-45.png"

  # Tray states.
  for state in playing pausing locked; do
    svg $state > "$img/apollo-$state.svg"
    png "$img/apollo-$state.svg" 256 "$img/apollo-$state.png"
    png "$img/apollo-$state.svg" 16 "$img/apollo-$state-16.png"
    png "$img/apollo-$state.svg" 45 "$img/apollo-$state-45.png"
    ico "$img/apollo-$state.ico" "$img/apollo-$state.svg" "${web_ico_sizes[@]}"
  done
done

echo "Pyrovision icons written to $src"
