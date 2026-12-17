#!/bin/bash
# Two headless clients on the engine test instance at once (docs/design/multi-device.md):
# A = HEVC 1080p60 20 Mbps (TV-like), B = PyroWave 1080p60 200 Mbps announcing a 1 GbE link
# (phone-like), or with mask 0x100 a second HEVC client at 720p60 8 Mbps. Phases: A alone, A + B,
# /bitrate as A then as B, POST /api/display DP-2 and back, A dropped, A rejoins, per-session
# figures (/api/session client_uuid and host latency, /api/stats sessions), B quits with
# Moonlight's /cancel while A streams (only B leaves, the app keeps running), A quits as the
# last client (the app ends), both start again, /api/apps/close (ends both).
# Writes phases.txt, pvclient logs and traces, and the engine log to <out dir>; then
#   python3 -I scripts/loopback/multi_client_report.py <out dir> [engine trace]
# prints per-phase frame rate, gaps, Mbps and host latency per client, and (with the
# engine's PYROVISION_TIMING_TRACE file) each frame's wait in the shared send queue.
#
#   multi_client.sh <out dir> [B mask]     (B mask default 0x10000 PyroWave; 0x100 for HEVC + HEVC)
#   B_FIRST=1 starts B first and A joins it (phone first, then the TV)
#
# Needs: test-instance.sh running (PYRO_TEST_ENCODER=nvenc PYROVISION_TIMING_TRACE=<file>), the
# PyroWave pvclient (PYRO_MCC=tv/app/src/main/jni/moonlight-core/moonlight-common-c
# test-loopback.sh build) and two identities: PYRO_REGISTER_DIR=work/loopback/clientA
# test-loopback.sh register, then PYRO_KEEP_CLIENTS=1 PYRO_REGISTER_DIR=work/loopback/clientB
# test-loopback.sh register. DP-1 / DP-2 are this PC's display names.
set -u
E=$(cd "$(dirname "$0")/../.." && pwd)
L=$E/work/loopback
T=$E/work/test-instance
O=$1
BMASK=${2:-0x10000}
mkdir -p "$O"
# The engine rewrites the API key at each start (patch 0059)
control_key() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["key"])' "$T/pyrovision-control.json"; }
API=https://127.0.0.1:48990
PV=$L/build-pyro/pvclient
ENGINE_PID=$(ss -ltnp | grep ':48990 ' | grep -o 'pid=[0-9]*' | cut -d= -f2)
[[ $(readlink /proc/$ENGINE_PID/exe) == $E/work/build-dev/* ]] || { echo "48990 is not the test instance"; exit 1; }

mono() { python3 -I -c 'import time; print("%.3f" % (time.monotonic()*1e3))'; }
mark() { echo "$(mono) $*" >> "$O/phases.txt"; echo "== $(date +%T) $*"; }
api() { curl -sk -H "Authorization: Bearer $(control_key)" "$@"; echo; }
post() { api -X POST -H 'Content-Type: application/json' -d "$2" "$API$1"; }
session() {
  api "$API/api/session" | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
print("app=%s display=%s encoder=%s sessions=%s" % ((d["app"] or {}).get("name"), d["display"], d["encoder"], [
    (s["client_name"], s["state"], "%dx%d@%d" % (s["width"], s["height"], s["fps"]), s["codec"], s["encoder_bitrate_kbps"],
     "uuid=" + s.get("client_uuid", "?")[:8], "host_ms=%s" % (s.get("host_latency_ms") or {}).get("avg"))
    for s in d["sessions"]]))'
}
stats() {
  api "$API/api/stats" | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
print("-- stats all: frames=%s host_ms=%s; per session: %s" % (d["frames"], (d["host_latency_ms"] or {}).get("avg"), [
    (s["client_name"], "uuid=" + s["client_uuid"][:8], s["frames"], (s["host_latency_ms"] or {}).get("avg"))
    for s in d.get("sessions", [])]))'
}
# until /api/session lists $1 sessions (at most 20 s)
wait_sessions() {
  for _ in $(seq 40); do
    n=$(api "$API/api/session" | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["sessions"]))')
    [[ $n == "$1" ]] && return 0
    timeout 0.5 tail -f /dev/null
  done
  return 1
}
gpu() {
  echo "-- gpu: $(nvidia-smi --query-gpu=utilization.gpu,utilization.encoder,memory.used,encoder.stats.sessionCount,encoder.stats.averageFps --format=csv,noheader)"
  echo "-- nvenc: $(nvidia-smi -q | grep -A3 'Encoder Stats' | tail -3 | sed 's/  */ /g' | tr '\n' ';')"
  nvidia-smi --query-compute-apps=pid,used_memory --format=csv,noheader | grep -E "^$ENGINE_PID," | sed 's/^/-- cuda mem test pid: /'
  nvidia-smi | grep -E " $ENGINE_PID " | sed 's/^/-- nvidia-smi: /'
  echo "-- engine threads=$(ls /proc/$ENGINE_PID/task | wc -l) rss=$(grep VmRSS /proc/$ENGINE_PID/status | awk '{print $2/1024 " MB"}') cpu(ps)=$(ps -o %cpu= -p $ENGINE_PID)"
}
received() { echo "-- $1: $(grep -c . "$O/trace-$1.txt" 2> /dev/null) trace lines; $(tail -1 "$O/pvclient-$1.log")"; }

declare -A PIDS
start() { # name clientdir mask width height bitrate [link]
  local name=$1 dir=$2 mask=$3 args
  args=$(python3 -I "$E/scripts/loopback/pv_launch.py" "$dir" Desktop) || { echo "launch $name refused"; return 1; }
  read -r rikey rikeyid url appversion modes <<< "$args"
  echo "launched $name: $url"
  env PVCLIENT_TRACE=$O/trace-$name.txt PVCLIENT_WIDTH=$4 PVCLIENT_HEIGHT=$5 PVCLIENT_FPS=60 PVCLIENT_BITRATE=$6 \
    ${7:+PVCLIENT_PYROWAVE_LINK_MBPS=$7} PVCLIENT_RFI=1 \
    "$PV" 127.0.0.1 "$appversion" "$url" "$rikey" "$rikeyid" "$mask" 3600 "$modes" > "$O/pvclient-$name.log" 2>&1 &
  PIDS[$name]=$!
  # until the client has frames (at most 15 s)
  for _ in $(seq 30); do grep -q 'frames=' "$O/pvclient-$name.log" && break; timeout 0.5 tail -f /dev/null; done
  grep -m1 'video setup' "$O/pvclient-$name.log"
}
stop() { [[ -n ${PIDS[$1]:-} ]] && kill -9 "${PIDS[$1]}" 2> /dev/null; PIDS[$1]=""; }
cleanup() { for n in "${!PIDS[@]}"; do stop "$n"; done; }
trap cleanup EXIT
hold() { timeout "$1" tail -f /dev/null; }

: > "$T/hooks.log"
echo "engine pid $ENGINE_PID; displays: $(api "$API/api/displays" | python3 -I -c 'import json,sys; print([d["name"] for d in json.load(sys.stdin)["displays"]])' 2>/dev/null)"
mark "idle"; gpu

start_a() { start A "$L/clientA" 0x100 1920 1080 20000; }
start_b() {
  if [[ $BMASK == 0x10000 ]]; then
    start B "$L/clientB" "$BMASK" 1920 1080 200000 1000
  else
    start B "$L/clientB" "$BMASK" 1280 720 8000
  fi
}
# B_FIRST=1: B (the phone) starts the stream and A joins it
if [[ -n ${B_FIRST:-} ]]; then
  mark "B alone (mask $BMASK)"
  start_b || exit 1
  hold 15; session; gpu; received B
  mark "A + B (A joins B)"
  start_a || exit 1
else
  mark "A alone (HEVC 1920x1080@60 20 Mbps)"
  start_a || exit 1
  hold 15; session; gpu; received A
  mark "A + B (B mask $BMASK 1920x1080@60)"
  start_b || exit 1
fi
hold 20; session; gpu; received A; received B

mark "bitrate A -> 10000 (as A)"
python3 -I "$E/scripts/loopback/bitrate_probe.py" drive "$L/clientA" "$O/bitrate-A.txt" 1 10000
hold 4; session
mark "bitrate B -> 150000 or 6000 (as B)"
python3 -I "$E/scripts/loopback/bitrate_probe.py" drive "$L/clientB" "$O/bitrate-B.txt" 1 $([[ $BMASK == 0x10000 ]] && echo 150000 || echo 6000)
hold 4; session

mark "switch display to DP-2"
post /api/display '{"name":"DP-2"}'
hold 6; session; received A; received B
mark "switch display back to DP-1"
post /api/display '{"name":"DP-1"}'
hold 6; session; received A; received B

mark "kill A (dropped without quitting)"
stop A
for _ in $(seq 40); do
  n=$(api "$API/api/session" | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["sessions"]))')
  [[ $n == 1 ]] && break
  timeout 0.5 tail -f /dev/null
done
mark "A gone from /api/session"
session; hold 5; received B
echo "-- hooks so far:"; cat "$T/hooks.log"

mark "A rejoins while B streams"
start A2 "$L/clientA" 0x100 1920 1080 20000
hold 8; session; gpu; received A2; received B

mark "per-session figures"
session; stats

mark "B quits (/cancel) while A2 streams"
python3 -I "$E/scripts/loopback/pv_cancel.py" "$L/clientB"
wait_sessions 1 && echo "-- B left; A2 still listed"
hold 6; session; received A2; received B
mark "A2 quits (/cancel), the last client"
python3 -I "$E/scripts/loopback/pv_cancel.py" "$L/clientA"
wait_sessions 0 && echo "-- no session left"
session
echo "-- hooks so far:"; cat "$T/hooks.log"

mark "A3 and B2 start again"
start A3 "$L/clientA" 0x100 1920 1080 20000
if [[ $BMASK == 0x10000 ]]; then
  start B2 "$L/clientB" "$BMASK" 1920 1080 200000 1000
else
  start B2 "$L/clientB" "$BMASK" 1280 720 8000
fi
hold 8; session; received A3; received B2

mark "POST /api/apps/close"
post /api/apps/close '{}'
for _ in $(seq 30); do
  n=$(api "$API/api/session" | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["sessions"]))')
  [[ $n == 0 ]] && break
  timeout 0.5 tail -f /dev/null
done
mark "after close"
session; grep -h 'terminated' "$O"/pvclient-*.log
echo "-- hooks:"; cat "$T/hooks.log"
cleanup
cat "$T"/logs/*.log > "$O/engine.log"
echo "done: $O"
