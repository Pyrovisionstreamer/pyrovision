#!/bin/bash
# Host decode test of the PyroWave decoder library (tv/tools/pyrowave/decode_test.cpp). One
# synthetic frame at 1280x720, 1920x1088 and 1920x1080 is encoded by the library, decoded on the
# compute and the fragment path, and compared in edge strips and the interior. Then the TV
# self-test's reference frame (pyrowave_reference_data.h) is decoded on both paths and judged
# with the device's scoring and levels: patched, both paths are correct and agree; --upstream,
# the fragment path is rejected. The test fails while that file is the placeholder. The same
# reference check then runs on a device created the TV renderer's Vulkan 1.1 way (decode_test
# --vk11: instance 1.1, extension structs, no synchronization2, timeline semaphores, float16 or
# 8-bit storage, as on the Shield TV), lent to the library as the renderer lends its device, and
# on one created its Vulkan 1.3 way (decode_test --vk13-chain: instance 1.3, the core feature
# structs, as on the OnePlus 12). Both check the feature chain first.
#
#   tv/tools/test-pyrowave-decode.sh [--out DIR] [--expect fixed|bug|any] [--no-build] [--allow-skip]
#
# Builds the Linux host library first (tv/tools/build-pyrowave.sh --host; add --upstream for
# the unpatched control, whose expectation is "bug"), into --out (default as build-pyrowave.sh).
# Needs a Vulkan device: with none it fails, unless --allow-skip, which makes it print SKIP and
set -euo pipefail

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
scratch=${PV_SCRATCH:-$HOME/Work/.scratch/pv-dev}
variant=patched
expect=
out=
build=1
build_args=()
skip_args=()
while (($#)); do
  case $1 in
    --out) out=$2; shift 2 ;;
    --expect) expect=$2; shift 2 ;;
    --upstream) variant=upstream; build_args+=(--upstream); shift ;;
    --no-build) build=0; shift ;;
    --allow-skip) skip_args=(--allow-skip); shift ;;
    --offline) build_args+=(--offline); shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "test-pyrowave-decode.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
out=${out:-$scratch/pyrowave-build/$variant}
[[ -n $expect ]] || { [[ $variant == upstream ]] && expect=bug || expect=fixed; }
case $expect in fixed|bug|any) ;; *) echo "test-pyrowave-decode.sh: --expect takes fixed, bug or any" >&2; exit 2 ;; esac
case $(realpath -m "$out") in /tmp|/tmp/*) echo "test-pyrowave-decode.sh: --out is under /tmp" >&2; exit 2 ;; esac

if ((build)); then
  "$tv_dir/tools/build-pyrowave.sh" --host --out "$out" "${build_args[@]}"
fi
lib="$out/host/libpyrowave-shared.so"
[[ -f $lib ]] || { echo "test-pyrowave-decode.sh: no $lib (build it with build-pyrowave.sh --host)" >&2; exit 1; }

src="$out/src/pyrowave"
mkdir -p "$out/test"
c++ -std=c++17 -O2 -g -Wall -Wextra -I"$src" -I"$src/Granite/third_party/khronos/vulkan-headers/include" \
  -I"$tv_dir/app/src/main/jni/pyrowave-renderer" \
  -DVK_NO_PROTOTYPES -o "$out/test/decode_test" "$tv_dir/tools/pyrowave/decode_test.cpp" -ldl -lm

ulimit -c 0
status=0
env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: \
  "$out/test/decode_test" "$lib" --expect "$expect" "${skip_args[@]}" || status=$?
if ((status == 0)); then
  env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: \
    "$out/test/decode_test" "$lib" --check-reference --expect "$expect" "${skip_args[@]}" || status=$?
fi
if ((status == 0)); then
  env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: \
    "$out/test/decode_test" "$lib" --vk11 --check-reference --expect "$expect" "${skip_args[@]}" || status=$?
fi
if ((status == 0)); then
  env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: \
    "$out/test/decode_test" "$lib" --vk13-chain --check-reference --expect "$expect" "${skip_args[@]}" || status=$?
fi
case $status in
  0) echo "PASS: pyrowave decode test ($variant, expected $expect)" ;;
  77) if ((${#skip_args[@]})); then echo "SKIP: pyrowave decode test (no Vulkan device)"; status=0
      else echo "FAIL: pyrowave decode test (no Vulkan device)"; status=1; fi ;;
  *) echo "FAIL: pyrowave decode test ($variant, expected $expect)" ;;
esac
exit $status
