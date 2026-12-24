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
# structs, as on the OnePlus 12). Both check the feature chain first. opt-matrix repeats the
# reference check with each of patch 0015's decode fixes asked for (PYROWAVE_PV_OPT). short-block
# checks that decoding blocks of a few lengths gives repeatable output. fault-lose
# and fault-stall fake a lost and a hung GPU (patch 0020): the decode must say so in time. The
# -own cases do it on the library's own device, and its driver must stay loaded.
#
#   tv/tools/test-pyrowave-decode.sh [--out DIR] [--expect fixed|bug|any] [--no-build] [--allow-skip]
#                                    [--lavapipe]
#
# Builds the Linux host library first (tv/tools/build-pyrowave.sh --host; add --upstream for
# the unpatched control, whose expectation is "bug"), into --out (default as build-pyrowave.sh).
# Every case prints PASS, SKIP or FAIL (exit 124: over 5 minutes); its output is in <out>/test/<case>.log. Any FAIL exits 1.
# A case the device can't run fails unless --allow-skip. --lavapipe runs on Mesa's CPU driver
# (VK_DRIVER_FILES, or the system's lvp_icd*.json), never a GPU: it fails when another driver
# answers, on any skip but the encoder's, and with --upstream (wrong there on both paths).
set -euo pipefail

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
scratch=${PV_SCRATCH:-$HOME/Work/.scratch/pv-dev}
variant=patched
expect=
out=
build=1
build_args=()
test_args=()
lavapipe=0
allow_skip=0
while (($#)); do
  case $1 in
    --out) out=$2; shift 2 ;;
    --expect) expect=$2; shift 2 ;;
    --upstream) variant=upstream; build_args+=(--upstream); shift ;;
    --no-build) build=0; shift ;;
    --allow-skip) allow_skip=1; test_args+=(--allow-skip); shift ;;
    --lavapipe) lavapipe=1; test_args+=(--lavapipe); shift ;;
    --offline) build_args+=(--offline); shift ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "test-pyrowave-decode.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
out=${out:-$scratch/pyrowave-build/$variant}
[[ -n $expect ]] || { [[ $variant == upstream ]] && expect=bug || expect=fixed; }
case $expect in fixed|bug|any) ;; *) echo "test-pyrowave-decode.sh: --expect takes fixed, bug or any" >&2; exit 2 ;; esac
case $(realpath -m "$out") in /tmp|/tmp/*) echo "test-pyrowave-decode.sh: --out is under /tmp" >&2; exit 2 ;; esac

if ((lavapipe)); then
  # Always a named driver: with none the loader would take this PC's GPU
  if [[ -z ${VK_DRIVER_FILES:-} ]]; then
    icds=(/usr/share/vulkan/icd.d/lvp_icd*.json)
    VK_DRIVER_FILES=${icds[0]}
  fi
  [[ -f $VK_DRIVER_FILES && ${VK_DRIVER_FILES##*/} == lvp_icd*.json ]] ||
    { echo "test-pyrowave-decode.sh: --lavapipe needs lavapipe's lvp_icd*.json, not $VK_DRIVER_FILES" >&2; exit 1; }
  export VK_DRIVER_FILES
  unset VK_ADD_DRIVER_FILES VK_ICD_FILENAMES
fi

if ((build)); then
  "$tv_dir/tools/build-pyrowave.sh" --host --out "$out" "${build_args[@]}"
fi
lib="$out/host/libpyrowave-shared.so"
[[ -f $lib ]] || { echo "test-pyrowave-decode.sh: no $lib (build it with build-pyrowave.sh --host)" >&2; exit 1; }

src="$out/src/pyrowave"
mkdir -p "$out/test"
header=$src
# Upstream's header doesn't declare the functions our patches add, which decode_test looks for
[[ $variant == upstream ]] && header=$tv_dir/app/src/main/jni/pyrowave-renderer/prebuilt/include/pyrowave
c++ -std=c++17 -O2 -g -Wall -Wextra -I"$header" -I"$src/Granite/third_party/khronos/vulkan-headers/include" \
  -I"$tv_dir/app/src/main/jni/pyrowave-renderer" \
  -DVK_NO_PROTOTYPES -o "$out/test/decode_test" "$tv_dir/tools/pyrowave/decode_test.cpp" -ldl -lm

ulimit -c 0
status=0
logs=()
run_case() {
  local name=$1 log="$out/test/$1.log" rc=0 why= on=
  shift
  logs+=("$log")
  env -u DISPLAY -u WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=disabled: \
    timeout -k 5 300 "$out/test/decode_test" "$lib" "$@" --expect "$expect" "${test_args[@]}" > "$log" 2>&1 || rc=$?
  if ((rc == 77)); then
    why=$(sed -n 's/^SKIP: //p' "$log")
    # Lavapipe runs every other case, so a new skip there is lost coverage. Its subgroups are 4 or 8
    if ((!allow_skip)); then
      rc="77, a skip without --allow-skip"
    elif ((lavapipe)); then
      on=" lavapipe:"
      [[ $name == encode-decode && $why == "the encoder needs subgroups of 16 or more, "*" has "[48] ]] || rc="77, must run on lavapipe"
    fi
  fi
  case $rc in
    0) echo "PASS $name" ;;
    77) echo "SKIP$on $name: $why" ;;
    *) echo "FAIL $name (exit $rc, $log)"; tail -n 20 "$log"; status=1 ;;
  esac
}
run_case encode-decode
run_case check-reference --check-reference
# These need our patches, which an --upstream library lacks
if [[ $variant != upstream ]]; then
  run_case opt-matrix --opt-matrix
  run_case short-block --short-block
  run_case fault-lose --fault lose
  run_case fault-stall --fault stall
  run_case fault-lose-own --fault lose --own-device
  run_case fault-stall-own --fault stall --own-device
fi
run_case vk11 --vk11 --check-reference
run_case vk13-chain --vk13-chain --check-reference
sed -n '/^driver: /p' "${logs[@]}" | sort -u
exit $status
