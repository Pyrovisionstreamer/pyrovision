#!/bin/bash
# Loopback tests of the engine test instance (scripts/test-instance.sh) with a headless client:
# no window, no decoder, no audio device, and nothing outside work/loopback and work/test-instance.
#
#   test-loopback.sh build    build pvclient (scripts/loopback), a GameStream client that only counts frames;
#                             PYRO_PVCLIENT_NO_FEC_STATUS=1 builds one that neither announces nor sends FEC
#                             reports, in its own directory (work/loopback/build-nofec, or build-pyro-nofec
#                             with PYRO_MCC), and the stream modes then use that one
#   test-loopback.sh register one pairing: unpairs every client of the instance, makes a new client
#                             identity with openssl and registers it through POST /api/pyrovision/clients
#                             (no PIN), pinning the engine certificate from
#                             GET /api/pyrovision/identity.
#                             The stream modes use that identity (PYRO_CLIENT_DIR picks another).
#                             PYRO_REGISTER_DIR=<dir> PYRO_KEEP_CLIENTS=1 adds a second identity instead
#   test-loopback.sh stream   stream Desktop, read /api/session and /api/stats, switch the display
#                             (every display, an unknown name), check the session hooks, then drop the client
#                             without quitting
#   test-loopback.sh quit     stream, then end it as the Host's Quit does (POST /api/apps/close)
#   test-loopback.sh hold [s] hold a session open for s seconds (the Host's switch_while_streaming test)
#   test-loopback.sh bitrate [n] [s]
#                             stream with a per-frame trace, change the bitrate n times (default 20), every
#                             s seconds (default 3), through GET /bitrate with the client certificate, and
#                             report the frame gap and any IDR after each change (scripts/loopback/bitrate_probe.py).
#                             PVCLIENT_RFI=1 announces reference frame invalidation; PVCLIENT_LOSS_EVERY=<s>
#                             also simulates a lost frame every s seconds (IDR or RFI in the report)
#   test-loopback.sh nudge [s]
#                             decoder nudges (patch 0022): the same stream for s seconds (default 20) without,
#                             then with PVCLIENT_NUDGE=1, the second decoded with ffmpeg (errors, VUI timing,
#                             NAL types); with PYRO_CLIENT_DIR2=<second identity> also a nudge client and a plain
#                             client at once (the plain one must get no nudges). Then scripts/loopback/nudge_report.py
#                             (with PYRO_ENGINE_TRACE=<the instance's PYROVISION_TIMING_TRACE file>, the wire side).
#                             Needs PYRO_MCC (the TV's moonlight-common-c) and an instance with encoder = nvenc
#                             (PYRO_TEST_ENCODER=nvenc PYRO_TEST_CONF_EXTRA="nvenc_twopass = disabled") or, for
#                             patch 0190, encoder = vaapi with HEVC (PYRO_CODEC_MASK=0x100), capturing
#                             an output with motion; PVCLIENT_WIDTH/HEIGHT/BITRATE, PVCLIENT_RFI and
#                             PVCLIENT_LOSS_EVERY apply to every run
#   test-loopback.sh wifi [s] Wi-Fi pacing (patch 0152): the same stream for s seconds (default 30) per arm
#                             through pvclient's radio queue (PVCLIENT_BOTTLENECK, PYRO_WIFI_BOTTLENECK, default
#                             100:256 = a 256 KiB queue drained at 100 Mbps): no route (unpaced, as before), route
#                             wifi,0,0 (adaptive from twice the video), wifi,<PYRO_WIFI_ESTIMATE, default 100>,0
#                             (adaptive from the estimate) and wired,0,0 (as before); per arm the datagrams the
#                             queue lost, frames and keyframes received, the largest gap, GET /api/stats pacing
#                             and FEC, and the engine's pacing lines. PYRO_WIFI_ARMS="none wifi0 wifiest wired"
#                             picks arms; PVCLIENT_BITRATE (default here 40000), PVCLIENT_WIDTH/HEIGHT (1920x1080)
#                             and PVCLIENT_DROP (random loss on top) apply. Needs PYRO_MCC (the TV's
#                             moonlight-common-c) and an output with motion (a still desktop proves nothing)
#   test-loopback.sh linkrate [run options]
#                             the link-rate arms (scripts/loopback/linkrate.py run --engine <this engine>):
#                             test instances per config (pv-instance), pvclient per arm, mid-stream calls,
#                             GET /api/stats sampled every second, one JSON line per run in <out>/results.jsonl.
#                             Needs the heavy lock and the pvclient builds the arms use (plain, nofec, pyro,
#                             pyro-nofec); run it as
#                             pv-lock run --keep-display --timeout 3h -- test-loopback.sh linkrate --output DP-2 \
#                               --baseline-engine <release 41 worktree>/engine --out <dir>
#                             (linkrate.py plan shows the runs and their time; linkrate.py summarize the verdicts)
#   test-loopback.sh all      build, register, stream, quit
# Run the Host's switch_while_streaming test (README) while `hold` keeps a session open.
# Capturing a display only reads it; monitors, Hyprland and the other engine are not touched.
set -u

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
T=${PYRO_TEST_DIR:-$engine_dir/work/test-instance}
L=$engine_dir/work/loopback
CLIENT=${PYRO_CLIENT_DIR:-$L/onepair}
# The API key, written by the engine at each start (patch 0059)
control_key() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["key"])' "$T/pyrovision-control.json"; }
# PYRO_TEST_PORT: the instance's base port (default 48989); the API is one above
API=https://127.0.0.1:$((${PYRO_TEST_PORT:-48989} + 1))
CODEC_MASK=${PYRO_CODEC_MASK:-0x1}   # supported video formats: 0x1 H.264, 0x100 HEVC, 0x10000 PyroWave
# moonlight-common-c for pvclient: the engine's (default), or a PyroWave copy such as the TV's
# (PYRO_MCC=tv/app/src/main/jni/moonlight-core/moonlight-common-c), built separately
MCC=${PYRO_MCC:-$engine_dir/work/vibepollo/third-party/moonlight-common-c}
NOFEC=0
[[ ${PYRO_PVCLIENT_NO_FEC_STATUS:-0} == 1 ]] && NOFEC=1
PVBUILD=$L/build${PYRO_MCC:+-pyro}
((NOFEC)) && PVBUILD=$PVBUILD-nofec

# The key goes to curl in a config file (a pipe), never on its command line
api() { curl -sk --config <(printf 'header = "Authorization: Bearer %s"\n' "$(control_key)") "$@"; echo; }
post() { api -X POST -H 'Content-Type: application/json' -d "$2" "$API$1"; }
session() {
  api "$API/api/session" | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
print("display=%s app=%s sessions=%s" % (d["display"], (d["app"] or {}).get("name"), [
    (s["state"], "%dx%d@%d" % (s["width"], s["height"], s["fps"]), s["codec"], s["encoder_bitrate_kbps"], s["client_name"], s["client_address"])
    for s in d["sessions"]]))'
}
monitors() { hyprctl monitors -j 2> /dev/null | python3 -I -c 'import json,sys; print([(m["name"], m["width"], m["height"], round(m["refreshRate"], 2), m["x"], m["y"]) for m in json.load(sys.stdin)])' 2> /dev/null; }

build() {
  [[ -d $MCC/src ]] || { echo "run scripts/fetch.sh first" >&2; exit 1; }
  cmake -S "$engine_dir/scripts/loopback" -B "$PVBUILD" -G Ninja -Wno-dev -DCMAKE_BUILD_TYPE=Release \
    -DPVCLIENT_MCC="$(cd "$MCC" && pwd)" -DPVCLIENT_NO_FEC_STATUS=$( ((NOFEC)) && echo ON || echo OFF) > /dev/null
  local out
  out=$(cmake --build "$PVBUILD" 2>&1) || { echo "$out" >&2; echo "pvclient build failed" >&2; exit 1; }
  echo "built $PVBUILD/pvclient"
}

unpair_all() {
  local uuid
  for uuid in $(api "$API/api/clients/list" | python3 -I -c 'import json,sys; print(" ".join(c["uuid"] for c in json.load(sys.stdin)["named_certs"]))'); do
    post /api/clients/unpair "{\"uuid\":\"$uuid\"}" > /dev/null
  done
}

register() {
  # PYRO_REGISTER_DIR=<dir> PYRO_KEEP_CLIENTS=1: another identity into <dir>, keeping the paired
  # clients, so two identities can stream at once; PYRO_REGISTER_NAME names it
  local dir=${PYRO_REGISTER_DIR:-$L/onepair}
  local id=$dir/identity name=${PYRO_REGISTER_NAME:-Headless one-pairing client}
  # the directory is replaced below: only ever one inside work/loopback
  [[ $(realpath -m "$dir") == "$(realpath -m "$L")"/?* ]] || { echo "PYRO_REGISTER_DIR must be inside $L" >&2; exit 2; }
  if [[ -n ${PYRO_KEEP_CLIENTS:-} ]]; then
    echo "registering another identity without a PIN, keeping the paired clients"
  else
    echo "unpairing every client of the test instance, then registering a new identity without a PIN"
    unpair_all
    for _ in $(seq 10); do
      [[ $(api "$API/api/clients/list" | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["named_certs"]))') == 0 ]] && break
      sleep 1
    done
  fi
  rm -rf "$dir"
  mkdir -p "$id" && chmod 700 "$dir" "$id"
  # A client certificate like Moonlight's: self-signed RSA 2048
  openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 7300 -subj '/CN=NVIDIA GameStream Client' \
    -keyout "$id/key.pem" -out "$id/cert.pem" 2> /dev/null || { echo "openssl failed"; exit 1; }
  api "$API/api/pyrovision/identity" | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
open(sys.argv[1], "w").write(d["server_cert"])
print("engine uniqueid=%s http_port=%s https_port=%s" % (d["uniqueid"], d["http_port"], d["https_port"]))' "$id/server.pem" || exit 1
  post /api/pyrovision/clients "$(python3 -I -c 'import json,sys; print(json.dumps({"name": sys.argv[2], "cert": open(sys.argv[1]).read()}))' "$id/cert.pem" "$name")"
  api "$API/api/clients/list" | python3 -I -c 'import json,sys; print([(c["name"], c["uuid"], c["perm"]) for c in json.load(sys.stdin)["named_certs"]])'
  echo "stream it with: PYRO_CLIENT_DIR=$dir $0 hold 15"
}

client=""
start_client() {
  local args
  args=$(python3 -I "$engine_dir/scripts/loopback/pv_launch.py" "$CLIENT" Desktop) || return 1
  read -r rikey rikeyid url appversion modes <<< "$args"
  echo "launched: $url"
  "$PVBUILD/pvclient" 127.0.0.1 "$appversion" "$url" "$rikey" "$rikeyid" "$CODEC_MASK" 3600 "$modes" > "$L/pvclient.log" 2>&1 &
  client=$!
  sleep 8
}
stop_client() { [[ -n $client ]] && kill -9 "$client" 2> /dev/null; client=""; }
trap stop_client EXIT

stream() {
  : > "$T/hooks.log"
  echo "monitors before: $(monitors)"
  start_client || exit 1
  echo "== session"; session
  echo "== stats"; api "$API/api/stats"
  for target in DP-2 DP-1 NOPE-9; do
    echo "== switch to $target"
    post /api/display "{\"name\":\"$target\"}"
    sleep 5
    session
  done
  api "$API/api/stats"
  echo "== client alive: $(kill -0 "$client" 2> /dev/null && echo yes || echo no); received: $(tail -1 "$L/pvclient.log")"
  echo "== drop the client without quitting"
  stop_client
  sleep 14
  session
  echo "== hooks"; cat "$T/hooks.log"
  echo "monitors after: $(monitors)"
}

quit() {
  : > "$T/hooks.log"
  start_client || exit 1
  echo "== session"; session
  echo "== POST /api/apps/close"; post /api/apps/close '{}'
  sleep 5
  echo "== session after quit"; session
  echo "== hooks"; cat "$T/hooks.log"
  stop_client
}

hold() {
  start_client || exit 1
  session
  sleep "${1:-60}"
  echo "client received: $(tail -1 "$L/pvclient.log")"
}

bitrate() {
  # PYRO_BITRATE_STEPS="kbps ..." replaces the steps (PyroWave: "120000 150000 90000")
  local n=${1:-20} interval=${2:-3} values=() steps=(${PYRO_BITRATE_STEPS:-6000 10000 4000 8000 12000 5000})
  for ((i = 0; i < n; i++)); do values+=("${steps[i % ${#steps[@]}]}"); done
  # The debug log rotates at 2 MB: count over every file, before and after
  local patterns=('Rebuilding encoder to apply runtime bitrate' 'Applied runtime bitrate' 'PyroWave: applied runtime bitrate' 'failed to reconfigure nvenc'
    'reference frame invalidation|NvEnc: rfi|invaid rfi' 'IDR Keyframe|NvEnc: idr frame' 'NvEnc: .*bitrate reconfigured' 'native device creation failed')
  local before=()
  for p in "${patterns[@]}"; do before+=("$(cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | grep -cE "$p")"); done
  echo "monitors before: $(monitors)"
  export PVCLIENT_TRACE=$L/trace.txt
  start_client || exit 1
  session
  python3 -I "$engine_dir/scripts/loopback/bitrate_probe.py" drive "$CLIENT" "$L/bitrate-events.txt" "$interval" "${values[@]}"
  sleep 3
  echo "client alive: $(kill -0 "$client" 2> /dev/null && echo yes || echo no); received: $(tail -1 "$L/pvclient.log")"
  grep -E 'terminated|FAILED' "$L/pvclient.log"
  stop_client
  echo "monitors after: $(monitors)"
  python3 -I "$engine_dir/scripts/loopback/bitrate_probe.py" analyze "$L/trace.txt" "$L/bitrate-events.txt"
  echo "== engine log lines during the run"
  for i in "${!patterns[@]}"; do
    echo "${patterns[i]}: $(($(cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | grep -cE "${patterns[i]}") - before[i]))"
  done
}

nudge() {
  local s=${1:-20}
  [[ -n ${PYRO_MCC:-} ]] || { echo "nudge needs PYRO_MCC=<the TV's moonlight-common-c> (pvclient built with it)"; exit 2; }
  local patterns=('Decoder nudge: on' 'decoder nudges: ' 'QP delta map refused|can.t make nudges|no more nudges in this session'
    'NvEnc: rfi request|invaid rfi' 'NvEnc: idr frame|IDR Keyframe' 'NvEnc: decoder nudge sizes|Decoder nudge \(VA-API\)'
    'VA-API: .*nudge|ROI side data|Retrying with fallback configuration options')
  local before=()
  for p in "${patterns[@]}"; do before+=("$(cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | grep -cE "$p")"); done
  echo "monitors before: $(monitors)"
  for n in 0 1; do
    export PVCLIENT_NUDGE=$n PVCLIENT_TRACE=$L/nudge-$n.txt
    if ((n)); then export PVCLIENT_DUMP=$L/nudge-1.hevc; fi
    start_client || exit 1
    session
    sleep "$s"
    echo "nudge=$n: client alive $(kill -0 "$client" 2> /dev/null && echo yes || echo no); $(tail -1 "$L/pvclient.log")"
    stop_client
    unset PVCLIENT_DUMP
    sleep 3
  done
  local traces=("$L/nudge-0.txt" "$L/nudge-1.txt")
  if [[ -n ${PYRO_CLIENT_DIR2:-} ]]; then
    echo "== a nudge client and a plain client at once"
    PVCLIENT_NUDGE=1 PVCLIENT_TRACE=$L/nudge-two-a.txt start_client || exit 1
    local args second
    args=$(python3 -I "$engine_dir/scripts/loopback/pv_launch.py" "$PYRO_CLIENT_DIR2" Desktop) || exit 1
    read -r rikey rikeyid url appversion modes <<< "$args"
    PVCLIENT_NUDGE=0 PVCLIENT_TRACE=$L/nudge-two-b.txt "$PVBUILD/pvclient" 127.0.0.1 "$appversion" "$url" "$rikey" "$rikeyid" \
      "$CODEC_MASK" 3600 "$modes" > "$L/pvclient-b.log" 2>&1 &
    second=$!
    sleep $((s + 8))
    session
    kill -9 "$second" 2> /dev/null
    stop_client
    echo "plain client: $(tail -1 "$L/pvclient-b.log") (nudges received: $(awk '!/^#/ && $3 == 2' "$L/nudge-two-b.txt" | wc -l))"
    traces+=("$L/nudge-two-a.txt" "$L/nudge-two-b.txt")
  fi
  echo "monitors after: $(monitors)"
  echo "== the nudge run's stream: ffmpeg decode errors, VUI timing, NAL types"
  ffmpeg -v error -i "$L/nudge-1.hevc" -f null - 2>&1 | head -5
  ffmpeg -hide_banner -loglevel trace -f hevc -i "$L/nudge-1.hevc" -frames:v 4 -c copy -bsf:v trace_headers -f null - 2>&1 |
    grep -E 'vui_num_units_in_tick|vui_time_scale|slice_pic_order_cnt_lsb|nal_unit_type' | sort | uniq -c | head -12
  python3 -I "$engine_dir/scripts/loopback/nudge_report.py" ${PYRO_ENGINE_TRACE:+--engine "$PYRO_ENGINE_TRACE"} "${traces[@]}"
  echo "== engine log lines during the runs"
  for i in "${!patterns[@]}"; do
    echo "${patterns[i]}: $(($(cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | grep -cE "${patterns[i]}") - before[i]))"
  done
}

wifi() {
  local s=${1:-30}
  [[ -n ${PYRO_MCC:-} ]] || { echo "wifi needs PYRO_MCC=<the TV's moonlight-common-c> (pvclient built with it)"; exit 2; }
  export PVCLIENT_BOTTLENECK=${PYRO_WIFI_BOTTLENECK:-100:256}
  export PVCLIENT_BITRATE=${PVCLIENT_BITRATE:-40000} PVCLIENT_WIDTH=${PVCLIENT_WIDTH:-1920} PVCLIENT_HEIGHT=${PVCLIENT_HEIGHT:-1080}
  local estimate=${PYRO_WIFI_ESTIMATE:-100} arm route log_lines
  echo "monitors before: $(monitors)"
  for arm in ${PYRO_WIFI_ARMS:-none wifi0 wifiest wired}; do
    case $arm in
      none) route="" ;;
      wifi0) route=wifi,0,0 ;;
      wifiest) route=wifi,$estimate,0 ;;
      wired) route=wired,0,0 ;;
      *) echo "unknown arm $arm"; exit 2 ;;
    esac
    log_lines=$(cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | wc -l)
    echo "== arm $arm: route ${route:-(none)}, queue $PVCLIENT_BOTTLENECK, $PVCLIENT_BITRATE kbps ${PVCLIENT_WIDTH}x$PVCLIENT_HEIGHT"
    if [[ -n $route ]]; then export PVCLIENT_ROUTE=$route; else unset PVCLIENT_ROUTE; fi
    export PVCLIENT_TRACE=$L/wifi-$arm.txt
    start_client || exit 1
    session
    sleep "$s"
    # the session's pacing and FEC counters while it runs
    api "$API/api/stats" | python3 -I -c '
import json, sys
for s in json.load(sys.stdin)["sessions"]:
    p, f = s.get("pacing") or {}, s.get("fec") or {}
    w = p.get("wifi") or {}
    print("pacing: mode=%s pace=%s route=%s" % (p.get("mode"), p.get("pace_kbps"), p.get("route")))
    if w:
        print("  wifi: home=%s floor=%s ceiling=%s knee=%s rtt=%s/%s cuts=%s raises=%s failed_probes=%s undone=%s send_queue=%s home_lowered=%s last=%s" % tuple(
            w.get(k) for k in ("home_kbps", "floor_kbps", "ceiling_kbps", "knee_kbps", "rtt_ms", "rtt_floor_ms", "cuts", "raises",
                               "failed_probes", "cuts_undone", "send_queue_raises", "home_lowered", "last_reason")))
    print("  fec: blocks rebuilt %s unrecoverable %s lost %s, frames lost %s, data missing %s" % tuple(
        f.get(k) for k in ("blocks_recovered", "blocks_unrecoverable", "blocks_lost", "frames_unrecoverable", "data_missing")))'
    echo "client alive: $(kill -0 "$client" 2> /dev/null && echo yes || echo no); $(grep 'pvclient: frames=' "$L/pvclient.log" | tail -1)"
    stop_client
    python3 -I - "$PVCLIENT_TRACE" << 'PY'
import sys
times, idr = [], 0
for line in open(sys.argv[1]):
    if line.startswith("#"):
        continue
    f = line.split()
    times.append(float(f[0]))
    idr += f[2] == "1"
gaps = sorted(b - a for a, b in zip(times, times[1:]))
span = (times[-1] - times[0]) / 1000 if len(times) > 1 else 0
print("received %d frames (%.1f fps), %d keyframes; frame gap p50 %.1f ms, p99 %.1f ms, max %.0f ms" % (
    len(times), len(times) / span if span else 0, idr, gaps[len(gaps) // 2] if gaps else 0,
    gaps[int(len(gaps) * 0.99)] if gaps else 0, gaps[-1] if gaps else 0))
PY
    echo "engine pacing lines:"
    cat "$T"/logs/*.log "$T"/vibepollo.log* 2> /dev/null | tail -n +"$((log_lines + 1))" |
      grep -E 'Client announced its route|Wi-Fi pacing|Link pacing: the send queue|Stream timings' | tail -12
    sleep 3
  done
  echo "monitors after: $(monitors)"
}

mkdir -p "$L"
case ${1:-all} in
  build) build ;;
  register) register ;;
  stream) stream ;;
  quit) quit ;;
  hold) hold "${2:-60}" ;;
  bitrate) bitrate "${2:-20}" "${3:-3}" ;;
  nudge) nudge "${2:-20}" ;;
  wifi) wifi "${2:-30}" ;;
  linkrate) shift; exec python3 -I "$engine_dir/scripts/loopback/linkrate.py" run --engine "$engine_dir" "$@" ;;
  all) build && register && stream && sleep 15 && quit ;;
  *) awk 'NR > 1 && /^set -u$/ { exit } NR > 1' "$0"; exit 2 ;;
esac
