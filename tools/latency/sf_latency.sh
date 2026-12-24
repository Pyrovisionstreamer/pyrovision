#!/bin/bash
# SurfaceFlinger's present fences for the stream on the TV, over adb, without root
# (docs/design/latency-measurement.md 3.4-3.5). Run it while a stream is playing; it appends
# one `dumpsys SurfaceFlinger --latency <layer>` sample a second (each holds the last ~128
# frames: desired present, actual present fence, frame ready, CLOCK_MONOTONIC ns) to <out>.
# tools/latency/join_traces.py --sf <out> matches the rows to the TV frame trace on the
# desired present time, which is the time the app passed to releaseOutputBuffer.
#
#   sf_latency.sh <out file> [seconds, default 60] [layer match, default SurfaceView]
#
# The layer is the first one in `dumpsys SurfaceFlinger --list` that contains the match and
# "ca.pyrovision.tv" (else the first that contains the match). Needs the TV free and on adb
# (ANDROID_SERIAL picks the device). ADB=<command> replaces adb (the tests use a fake one);
# SF_INTERVAL=<s> changes the 1 s spacing. With SF_WHOLE_NAME=1 the match is the layer's whole name:
# Android 11 lists its container, which has no frames, first.
set -euo pipefail

if [[ $# -lt 1 ]]; then
  sed -n '2,15p' "$0" >&2
  exit 2
fi
out=$1
secs=${2:-60}
match=${3:-SurfaceView}
adb_cmd=${ADB:-adb}
interval=${SF_INTERVAL:-1}

layers=$($adb_cmd shell dumpsys SurfaceFlinger --list | tr -d '\r')
if [[ -n ${SF_WHOLE_NAME:-} ]]; then
  layer=$(grep -xF -m 1 -- "$match" <<< "$layers" || true)
else
  layer=$(grep -F -- "$match" <<< "$layers" | grep -F ca.pyrovision.tv | head -n 1 || true)
  if [[ -z $layer ]]; then
    layer=$(grep -F -- "$match" <<< "$layers" | head -n 1 || true)
  fi
fi
if [[ -z $layer ]]; then
  echo "sf_latency: no layer matching '$match' (is a stream playing?); layers:" >&2
  echo "$layers" >&2
  exit 1
fi
if [[ $layer == *"'"* ]]; then
  echo "sf_latency: layer name has a quote, can't pass it to the device shell: $layer" >&2
  exit 1
fi
echo "sf_latency: layer [$layer], $secs s into $out" >&2

{
  echo "# sf_latency layer=$layer"
  end=$((SECONDS + secs))
  while ((SECONDS < end)); do
    echo "# sample $(date +%s.%N)"
    # The device shell gets the name in single quotes (it has spaces, '#', brackets)
    $adb_cmd shell dumpsys SurfaceFlinger --latency "'$layer'" | tr -d '\r'
    sleep "$interval"
  done
} >> "$out"
rows=$(grep -cE '^[0-9]+[[:space:]]+[0-9]+[[:space:]]+[0-9]+$' "$out" || true)
echo "sf_latency: done, $rows rows (with repeats; join_traces.py removes them)" >&2
