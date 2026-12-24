#!/bin/bash
# A Perfetto trace of the stream on the TV, over adb, without root: the app's pv.submit and
# pv.release counters and the system's gfx, video and view slices. Run it while a stream is
# playing, with the app's frame trace on (docs/design/latency-measurement.md): without it the app
# writes no counters. tools/latency/perfetto_frames.py reads the trace. Present times come from
# sf_latency.sh, not from this trace.
#
#   ADB=<adb command> perfetto_capture.sh <out.pftrace> [seconds, default 20]
#
# ADB has no default, so that the script never traces whatever device happens to be connected.
# In the lab, `pv-lab trace` sets it. ANDROID_SERIAL picks the device.
#
# An older <out.pftrace> is removed first. On any end but SIGKILL it stops the session on the
# device and removes its files there, if the device still answers.
#
# Exit codes: 1 the capture failed, 2 wrong use, 4 this device has no usable perfetto.
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 || ! ${2:-20} =~ ^[1-9][0-9]{0,3}$ ]]; then
  sed -n '2,16p' "$0" >&2
  exit 2
fi
out=$1
secs=${2:-20}
rm -f "$out"
if [[ -z ${ADB:-} ]]; then
  echo "perfetto_capture: set ADB to the adb command for one device (in the lab: pv-lab trace)" >&2
  exit 2
fi
remote=/data/misc/perfetto-traces/pv.pftrace
pidfile=/data/local/tmp/pv-perfetto.pid
adb_pid=

unavailable() {
  echo "perfetto unavailable on this device: use sf_latency.sh" >&2
  exit 4
}

cleanup() {
  trap '' INT TERM HUP # a second Ctrl+C must not stop this
  if [[ -n $adb_pid ]]; then kill "$adb_pid" 2> /dev/null || true; fi
  rm -rf "$tmp"
  # Killing adb may leave perfetto running on the device. The PID may be another process's by now,
  # so its command line has to name our trace.
  # shellcheck disable=SC2086  # ADB is a command with its options
  timeout -s KILL 10 $ADB shell "p=\$(cat $pidfile) && grep -qF $remote /proc/\$p/cmdline && kill \$p; rm -f $pidfile $remote" < /dev/null > /dev/null 2>&1 || true
}

# The config goes through stdin: before Android 12 perfetto can't read a pushed file
config=$(sed "s/^duration_ms:.*/duration_ms: $((secs * 1000))/" "$(dirname "$0")/perfetto/atrace.pbtxt")
tmp=$(mktemp -d "$out.XXXXXX") # beside the output, so that mv never leaves half a trace
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
echo "perfetto_capture: $secs s into $out" >&2
rc=0
# In the background, because bash runs a trap only after a foreground command has ended
$ADB shell "echo \$\$ > $pidfile; exec perfetto --txt -c - -o $remote" <<< "$config" > "$tmp/log" 2>&1 &
adb_pid=$!
wait "$adb_pid" || rc=$?
adb_pid=
log=$(< "$tmp/log")
if ((rc != 0)); then
  echo "$log" >&2
  if ((rc == 127)) || [[ $log == *perfetto:*"not found"* ]]; then unavailable; fi
  echo "perfetto_capture: perfetto failed with exit code $rc" >&2
  exit 1
fi
if ! $ADB pull "$remote" "$tmp/trace" < /dev/null >&2 || [[ ! -s $tmp/trace ]]; then
  echo "$log" >&2
  unavailable
fi
mv -f "$tmp/trace" "$out"
