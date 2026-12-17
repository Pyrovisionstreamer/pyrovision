#!/bin/bash
# Lays out the files of the deb and rpm packages, as the Arch package has them
# (engine/packaging/arch/PKGBUILD, package()): one tree per package.
#   stage.sh engine <engine dir> <out dir>
#       <engine dir>: an engine/ whose work/build was built by engine/scripts/build.sh (the
#       package layout, not --dev) from work/vibepollo. Writes <out dir>/pyrovision-engine/.
#       PV_TEST_SWENC=1 (common.sh): work/build-swenc, the TEST ONLY engine, instead.
#   stage.sh host <host binary> <out dir>
#       <host binary>: the Host's release binary (host/app: npx tauri build --no-bundle).
#       Writes <out dir>/pyrovision/.
# Keep both in step with package(): the same paths, modes and links. Not here, on purpose: the
# root auto-installer (/usr/share/pyrovision/installer: it installs pacman packages only), and
# no file capabilities and no user or group, as on Arch (the udev rule gives the signed-in
# user the input devices through uaccess). Binaries are stripped, as makepkg does.
set -euo pipefail
source "$(dirname "$0")/common.sh"

usage() { sed -n '2,12p' "$0" >&2; exit 2; }
(($# == 3)) || usage
part=$1 input=$2 out=$3
arch=$pv_repo/engine/packaging/arch

strip_elf() { strip --strip-all "$1"; }

stage_engine() {
  local engine pkg
  engine=$(cd "$input" && pwd)
  [[ -x $engine/$pv_engine_build/vibepollo ]] || { echo "error: no $engine/$pv_engine_build/vibepollo: build it first" >&2; exit 1; }
  # The TEST ONLY engine (patch 0233's probe line) only in the TEST ONLY packages
  if grep -a -q -F 'Pyrovision TEST ONLY build' "$engine/$pv_engine_build/vibepollo"; then
    [[ -n $pv_test_suffix ]] || { echo "error: $engine/$pv_engine_build/vibepollo is the TEST ONLY engine (software encoder)" >&2; exit 1; }
  else
    [[ -z $pv_test_suffix ]] || { echo "error: PV_TEST_SWENC=1, but $engine/$pv_engine_build/vibepollo is not the TEST ONLY engine" >&2; exit 1; }
  fi
  pkg=$out/$pv_engine_name
  rm -rf "$pkg"
  tmp=$(mktemp -d "$out/.cmake-install.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  DESTDIR="$tmp" cmake --install "$engine/$pv_engine_build" > /dev/null

  install -Dm755 "$tmp/usr/bin/vibepollo" "$pkg/usr/bin/pyrovision-engine"
  strip_elf "$pkg/usr/bin/pyrovision-engine"
  install -d "$pkg/usr/share"
  cp -a "$tmp/usr/share/pyrovision" "$pkg/usr/share/pyrovision"
  rm -rf "$pkg/usr/share/pyrovision/arch-package-hooks" "$pkg/usr/share/pyrovision/installer-migrations" \
    "$pkg/usr/share/pyrovision/prelogin"
  install -Dm644 "$arch/60-pyrovision.rules" "$pkg/usr/lib/udev/rules.d/60-pyrovision.rules"
  install -Dm644 "$arch/60-pyrovision.conf" "$pkg/usr/lib/modules-load.d/60-pyrovision.conf"
  # KWin's screen capture permission (see the PKGBUILD), under the name the engine looks for
  local kwin=io.github.Nonary.vibepollo.kwin.desktop
  [[ -f $tmp/usr/share/applications/$kwin ]] \
    || { echo "error: the engine build installs no $kwin: did its name or SUNSHINE_ENABLE_KWIN change?" >&2; exit 1; }
  install -Dm644 "$arch/kwin-permission.desktop" "$pkg/usr/share/applications/$kwin"
  local licences=$pkg/usr/share/licenses/pyrovision
  install -Dm644 "$engine/work/vibepollo/LICENSE" "$licences/engine/LICENSE"
  install -Dm644 "$engine/NOTICE" "$licences/engine/NOTICE"
  install -Dm644 "$engine/work/vibepollo/NOTICE" "$licences/engine/NOTICE.vibepollo"
  third_party_licences "$engine" "$licences/engine/third-party"
  install -Dm644 "$arch/pyrovision-engine.service" "$pkg/usr/lib/systemd/user/pyrovision-engine.service"
  install -Dm644 "$arch/engine.conf" "$pkg/usr/share/pyrovision/engine.conf"
  install -Dm755 "$arch/pyrovision-stream" "$pkg/usr/share/pyrovision/pyrovision-stream"
  install -d "$pkg/usr/share/pyrovision-engine"
  ln -s ../pyrovision/pyrovision-stream "$pkg/usr/share/pyrovision-engine/pyrovision-stream"
}

# The PKGBUILD's _install_third_party_licences, the same list
third_party_licences() {
  local engine=$1 dest=$2 entry name dir f
  local -a entries=(
    'pyrowave:work/vibepollo/third-party/pyrowave/pyrowave'
    'granite:work/vibepollo/third-party/pyrowave/pyrowave/Granite'
    'volk:work/vibepollo/third-party/pyrowave/pyrowave/Granite/third_party/volk'
    'build-deps:work/vibepollo/third-party/build-deps'
    'ffmpeg:work/vibepollo/third-party/build-deps/third-party/FFmpeg/FFmpeg'
    "nlohmann-json:$pv_engine_build/_deps/json-src"
    "boost:$pv_engine_build/_deps/boost-src"
  )
  for entry in "${entries[@]}"; do
    name=${entry%%:*} dir=$engine/${entry#*:}
    [[ -d $dir ]] || continue
    for f in "$dir"/COPYING* "$dir"/LICENSE* "$dir"/PATENTS*; do
      [[ -f $f ]] && install -Dm644 "$f" "$dest/$name/${f##*/}"
    done
  done
  return 0
}

stage_host() {
  local pkg app=$pv_repo/host/app
  [[ -x $input ]] || { echo "error: no Host binary at $input" >&2; exit 1; }
  # Its UI is embedded only in a release build (the PKGBUILD's _check_host)
  grep -qa '/assets/index-' "$input" || { echo "error: $input has no embedded UI: not a tauri release build" >&2; exit 1; }
  pkg=$out/$pv_host_name
  rm -rf "$pkg"
  install -Dm755 "$input" "$pkg/usr/bin/pyrovision"
  strip_elf "$pkg/usr/bin/pyrovision"
  ln -s pyrovision "$pkg/usr/bin/pyrovision-host"
  install -Dm644 "$arch/pyrovision.desktop" "$pkg/usr/share/applications/pyrovision.desktop"
  local icons=$app/src-tauri/icons
  install -Dm644 "$icons/32x32.png" "$pkg/usr/share/icons/hicolor/32x32/apps/pyrovision.png"
  install -Dm644 "$icons/128x128.png" "$pkg/usr/share/icons/hicolor/128x128/apps/pyrovision.png"
  install -Dm644 "$icons/128x128@2x.png" "$pkg/usr/share/icons/hicolor/256x256/apps/pyrovision.png"
  install -Dm644 "$icons/icon.png" "$pkg/usr/share/icons/hicolor/512x512/apps/pyrovision.png"
  local licences=$pkg/usr/share/licenses/pyrovision/app
  install -Dm644 "$app/LICENSE" "$licences/LICENSE"
  install -Dm644 "$app/NOTICE" "$licences/NOTICE"
  install -Dm644 "$app/THIRD-PARTY-NOTICES" "$licences/THIRD-PARTY-NOTICES"
}

mkdir -p "$out"
out=$(cd "$out" && pwd)
case $part in
  engine) stage_engine ;;
  host) stage_host ;;
  *) usage ;;
esac
echo "stage.sh: $part staged in $out"
