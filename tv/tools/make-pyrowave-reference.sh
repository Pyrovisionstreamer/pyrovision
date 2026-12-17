#!/bin/bash
# Makes the TV self-test's reference frame: encodes pyrowave_reference.h's picture with the
# pinned library on this PC's GPU, scores the bitstream on both decode paths with the patched
# and the unpatched (--upstream) host library, sets the pass levels between the two
# (tools/pyrowave/reference_tool.py write: it refuses when they can't tell the fragment edge bug
# from a correct decode), and writes app/src/main/jni/pyrowave-renderer/pyrowave_reference_data.h
# and tools/pyrowave/REFERENCE. Then checks the result the way the device will
# (decode_test --check-reference: patched passes, upstream's fragment path is rejected).
#
#   tv/tools/make-pyrowave-reference.sh [--bpp 6] [--scratch DIR] [--no-build] [--offline]
#
# --bpp      bits per pixel to encode at (default 6: about 58 KB at 360x216)
# --scratch  where the libraries are built (default as build-pyrowave.sh: $PV_SCRATCH or
#            ~/Work/.scratch/pv-dev, then pyrowave-build/<patched|upstream>)
# --no-build use the host libraries already built there
# Needs a Vulkan GPU. Heavy: tools/dev/pv-lock run --no-cargo-env -- tv/tools/make-pyrowave-reference.sh
# Review and commit both written files; the APK carries the bitstream (in libpyrowave-renderer.so).
set -euo pipefail

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
scratch=${PV_SCRATCH:-$HOME/Work/.scratch/pv-dev}
bpp=6
build=1
build_args=()
while (($#)); do
  case $1 in
    --bpp) bpp=$2; shift 2 ;;
    --scratch) scratch=$2; shift 2 ;;
    --no-build) build=0; shift ;;
    --offline) build_args+=(--offline); shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "make-pyrowave-reference.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ $bpp =~ ^[0-9]+(\.[0-9]+)?$ ]] || { echo "make-pyrowave-reference.sh: --bpp needs a number" >&2; exit 2; }
case $(realpath -m "$scratch") in /tmp|/tmp/*) echo "make-pyrowave-reference.sh: the scratch folder is under /tmp" >&2; exit 2 ;; esac

patched=$scratch/pyrowave-build/patched
upstream=$scratch/pyrowave-build/upstream
if ((build)); then
  "$tv_dir/tools/build-pyrowave.sh" --host --out "$patched" "${build_args[@]}"
  "$tv_dir/tools/build-pyrowave.sh" --host --upstream --out "$upstream" "${build_args[@]}"
fi
for d in "$patched" "$upstream"; do
  [[ -f $d/host/libpyrowave-shared.so && -f $d/PROVENANCE ]] || { echo "make-pyrowave-reference.sh: no host library in $d" >&2; exit 1; }
done

work=$scratch/pyrowave-reference
mkdir -p "$work"
src="$patched/src/pyrowave"
compile() {
  c++ -std=c++17 -O2 -g -Wall -Wextra -I"$src" -I"$src/Granite/third_party/khronos/vulkan-headers/include" \
    -I"$tv_dir/app/src/main/jni/pyrowave-renderer" \
    -o "$work/decode_test" "$tv_dir/tools/pyrowave/decode_test.cpp" -ldl -lm
}
run() {
  env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: "$work/decode_test" "$@"
}
ulimit -c 0
compile
run "$patched/host/libpyrowave-shared.so" --encode-reference "$work/reference.bin" --bpp "$bpp"
run "$patched/host/libpyrowave-shared.so" --score-reference "$work/reference.bin" > "$work/patched.txt"
run "$upstream/host/libpyrowave-shared.so" --score-reference "$work/reference.bin" > "$work/upstream.txt"
python3 -I -B "$tv_dir/tools/pyrowave/reference_tool.py" write --blob "$work/reference.bin" --bpp "$bpp" \
  --patched "$work/patched.txt" --upstream "$work/upstream.txt" \
  --patched-provenance "$patched/PROVENANCE" --upstream-provenance "$upstream/PROVENANCE"

compile
run "$patched/host/libpyrowave-shared.so" --check-reference --expect fixed
run "$upstream/host/libpyrowave-shared.so" --check-reference --expect bug
python3 -I -B "$tv_dir/tools/pyrowave/reference_tool.py" check
echo "make-pyrowave-reference.sh: done; review and commit pyrowave_reference_data.h and tools/pyrowave/REFERENCE"
