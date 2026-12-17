#!/bin/bash
# GPL release check: does each artifact carry its licence and NOTICE files?
#   scripts/ci/check-licences.sh [--release] engine   <pyrovision-*.pkg.tar.zst |
#                                                      pyrovision-engine*.deb | *.rpm>...
#   scripts/ci/check-licences.sh [--release] host     <*.deb | *.rpm | *.AppImage |
#                                                      pyrovision-*.pkg.tar.zst>...
#   scripts/ci/check-licences.sh [--release] tv       <*.apk | *.aab>...
# Without --release (push/PR CI) only what every build has is required, and the items
# that only release builds carry (the engine's FFmpeg licence, whose sources the release
# workflow checks out) or that are still open (a TV licence text
# marked "pending" in the APK's assets/licenses/index.json) are warnings. With --release
# (the tag workflow) all of them are errors. The list of what each artifact must carry
# is docs/release.md, "Licence files".
set -euo pipefail

release=0
if [[ ${1:-} == --release ]]; then
  release=1
  shift
fi
kind=${1:-}
shift || true
if [[ -z $kind || $# -eq 0 ]]; then
  sed -n '2,13p' "$0" >&2
  exit 2
fi

# The artifact readers, checked first: without one, a check stops at its first read with only
# "command not found" (CI run 3808: no bsdtar in the deb and rpm containers)
tools=()
case $kind in
  engine) tools=(bsdtar) ;;
  host)
    for f in "$@"; do
      case $f in
        *.deb) if command -v dpkg-deb > /dev/null; then tools+=(tar); else tools+=(bsdtar); fi ;;
        *.rpm) command -v rpm > /dev/null || tools+=(bsdtar) ;;
        *.pkg.tar.zst) tools+=(bsdtar) ;;
      esac
    done
    ;;
  tv) tools=(unzip python3) ;;
esac
missing=()
for t in "${tools[@]}"; do
  command -v "$t" > /dev/null || [[ " ${missing[*]} " == *" $t "* ]] || missing+=("$t")
done
if ((${#missing[@]})); then
  echo "::error::check-licences.sh: missing tool(s): ${missing[*]} (bsdtar: Debian libarchive-tools, Fedora bsdtar, Arch libarchive)"
  echo "Licence check FAILED (see docs/release.md, \"Licence files\")"
  exit 2
fi

status=0
error() { echo "::error::$*"; status=1; }
warn() { echo "::warning::$*"; }
# Always required: an error. Release-only: an error with --release, else a warning.
need() { if grep -qxF -- "$2" <<< "$listing"; then echo "  ok  $2"; else error "$1: missing $2"; fi; }
need_release() {
  if grep -qxF -- "$2" <<< "$listing"; then
    echo "  ok  $2"
  elif ((release)); then
    error "$1: missing $2 (required for a release)"
  else
    warn "$1: missing $2 (only required for a release build)"
  fi
}
need_glob_release() {  # $2: an extended regex for one or more entries
  if grep -qE -- "^$2\$" <<< "$listing"; then
    grep -E -- "^$2\$" <<< "$listing" | sed 's/^/  ok  /'
  elif ((release)); then
    error "$1: no file matching $2 (required for a release)"
  else
    warn "$1: no file matching $2 (only required for a release build)"
  fi
}
gpl3() {  # $1 label, $2 the text
  if grep -q 'GNU GENERAL PUBLIC LICENSE' <<< "$2" && grep -q 'Version 3, 29 June 2007' <<< "$2"; then
    echo "  ok  $1 is the GPL-3.0"
  else
    error "$1 is not the GNU GPL version 3 text"
  fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# A package's files as a tar with entries from usr/, as in an Arch package: the Arch package
# itself, or a .deb or .rpm payload (engine/packaging/linux, "./usr/...") repacked
payload() {
  case $1 in
    *.deb | *.rpm)
      rm -rf "$tmp/payload" && mkdir -p "$tmp/payload"
      if [[ $1 == *.deb ]]; then
        inner=$(bsdtar -tf "$1" | grep -m1 '^data\.tar')
        bsdtar -xOf "$1" "$inner" | bsdtar -xf - -C "$tmp/payload"
      elif command -v rpm2cpio > /dev/null; then
        rpm2cpio "$1" | bsdtar -xf - -C "$tmp/payload"
      else
        bsdtar -xf "$1" -C "$tmp/payload"
      fi
      bsdtar -cf "$tmp/payload.tar" -C "$tmp/payload" usr
      echo "$tmp/payload.tar"
      ;;
    *) echo "$1" ;;
  esac
}

case $kind in
  engine)
    for file in "$@"; do
      echo "== ${file##*/}"
      pkg=$(payload "$file")
      listing=$(bsdtar -tf "$pkg" | sed 's|^\./||; s|/$||')
      d=usr/share/licenses/pyrovision/engine
      need "$file" "$d/LICENSE"
      need "$file" "$d/NOTICE"
      need "$file" "$d/NOTICE.vibepollo"
      need "$file" "$d/third-party/pyrowave/LICENSE"
      need "$file" "$d/third-party/granite/LICENSE"
      need "$file" "$d/third-party/volk/LICENSE.md"
      need_glob_release "$file" "$d/third-party/ffmpeg/(COPYING|LICENSE).*"
      # Hardware encoders only: no x264, x265 or SVT-AV1 (engine/scripts/build-ffmpeg.sh), whose
      # version banners would show, nor the test VMs' TEST ONLY engine (build.sh --test-swenc,
      # patch 0233), whose probe line would show
      banners=$(bsdtar -xOf "$pkg" usr/bin/pyrovision-engine 2> /dev/null \
        | grep -a -o -E 'x264 - core|HEVC encoder version|SVT-AV1 Encoder Lib|Pyrovision TEST ONLY build' | sort -u || true)
      if ! bsdtar -tf "$pkg" usr/bin/pyrovision-engine > /dev/null 2>&1; then
        error "$file: no usr/bin/pyrovision-engine to check for software encoders"
      elif [[ -n $banners ]]; then
        error "$file: the engine has a software encoder: $(tr '\n' ',' <<< "$banners")"
      else
        echo "  ok  no x264, x265 or SVT-AV1 in the engine, and not the TEST ONLY build"
      fi
      gpl3 "$d/LICENSE" "$(bsdtar -xOf "$pkg" "$d/LICENSE" 2> /dev/null)"
      if grep -q 'Vibepollo' <<< "$(bsdtar -xOf "$pkg" "$d/NOTICE" 2> /dev/null)"; then
        echo "  ok  NOTICE names the upstream"
      else
        error "$file: $d/NOTICE doesn't name Vibepollo"
      fi
    done
    ;;
  host)
    for f in "$@"; do
      echo "== ${f##*/}"
      # Tauri's bundles carry them as docs; the Arch package as its licence directory
      d=usr/share/doc/pyrovision-host
      case $f in
        *.pkg.tar.zst)
          listing=$(bsdtar -tf "$f" | sed 's|^\./||; s|/$||')
          d=usr/share/licenses/pyrovision/app
          ;;
        *.deb)
          if command -v dpkg-deb > /dev/null; then
            listing=$(dpkg-deb --fsys-tarfile "$f" | tar -t | sed 's|^\./||; s|/$||')
          else
            inner=$(bsdtar -tf "$f" | grep -m1 '^data\.tar')
            listing=$(bsdtar -xOf "$f" "$inner" | bsdtar -tf - | sed 's|^\./||; s|/$||')
          fi
          ;;
        *.rpm)
          if command -v rpm > /dev/null; then
            listing=$(rpm -qlp "$f" 2> /dev/null | sed 's|^/||')
          else
            listing=$(bsdtar -tf "$f" | sed 's|^\./||; s|/$||')
          fi
          ;;
        *.AppImage)
          # The type 2 runtime extracts without FUSE; only the doc directory
          abs=$(realpath "$f")
          (cd "$tmp" && rm -rf squashfs-root && "$abs" --appimage-extract 'usr/share/doc/*' > /dev/null)
          listing=$(cd "$tmp/squashfs-root" && find . -type f | sed 's|^\./||')
          ;;
        *)
          error "$f: not a .deb, .rpm, .AppImage or Arch package"
          continue
          ;;
      esac
      # The deb and rpm packages (engine/packaging/linux) use the Arch package's directory
      grep -qx 'usr/share/licenses/pyrovision/app' <<< "$listing" && d=usr/share/licenses/pyrovision/app
      need "$f" "$d/LICENSE"
      need "$f" "$d/NOTICE"
      need "$f" "$d/THIRD-PARTY-NOTICES"
    done
    ;;
  tv)
    for apk in "$@"; do
      echo "== ${apk##*/}"
      listing=$(unzip -Z1 "$apk")
      # An App Bundle keeps the base module's files under base/ (base/assets/...)
      case $apk in
        *.aab) d=base/assets/licenses ;;
        *) d=assets/licenses ;;
      esac
      required=(LICENSE.txt NOTICE index.json third-party/pyrowave/LICENSE
        third-party/granite/LICENSE third-party/volk/LICENSE.md
        third-party/vulkan-headers/LICENSE.md)
      for f in "${required[@]}"; do need "$apk" "$d/$f"; done
      gpl3 "$d/LICENSE.txt" "$(unzip -p "$apk" "$d/LICENSE.txt" 2> /dev/null)"
      # index.json feeds Settings > About > Open-source licences: every file it names must be in
      # the APK or App Bundle; a "pending" entry (text still missing) is release-only
      unzip -p "$apk" "$d/index.json" > "$tmp/index.json" 2> /dev/null || true
      while IFS=$'\t' read -r what value; do
        case $what in
          file) [[ " ${required[*]} " == *" $value "* ]] || need "$apk" "$d/$value" ;;
          count) echo "  ok  $d/index.json lists $value components" ;;
          pending)
            if ((release)); then
              error "$apk: the licence text of $value is still missing ($d/index.json: pending)"
            else
              warn "$apk: the licence text of $value is still missing (only required for a release build)"
            fi
            ;;
          *) error "$apk: $d/index.json: $value" ;;
        esac
      done < <(python3 - "$tmp/index.json" << 'EOF'
import json, sys
try:
    components = json.load(open(sys.argv[1], encoding="utf-8"))["components"]
except Exception as e:
    print(f"bad\tunreadable ({e})")
    sys.exit()
print(f"count\t{len(components)}")
for f in sorted({f for c in components for f in c.get("files", [])}):
    print(f"file\t{f}")
for c in components:
    if c.get("pending"):
        print(f"pending\t{c['name']}")
EOF
      )
    done
    ;;
  *)
    echo "unknown kind '$kind' (engine, host or tv)" >&2
    exit 2
    ;;
esac

if ((status)); then
  echo "Licence check FAILED (see docs/release.md, \"Licence files\")"
else
  echo "Licence check passed"
fi
exit $status
