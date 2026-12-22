#!/bin/bash
# Starts a build tree's engine on the X server in DISPLAY with the container's settings
# (engine/packaging/container/engine.conf: x11 capture, nvenc_legacy, PyroWave), stops it once up,
# and checks it came up: X11 capture of the screen at WIDTHxHEIGHT, the start-up probe's NVENC
# encoder, the PyroWave probe passed, the control file written, and the API answering with that
# file's key and listing the Desktop app, and GET /api/pin listing a waiting client's certificate
# fingerprint (pin-cert-check.py), and the link-identity routes and client digests of patch 0261
# (link-identity-check.py). engine.yml's x11-smoke job runs it on the GPU runner
# under scripts/ci/with-xvfb.sh with XVFB_SCREEN=1920x1080x24.
#   engine-x11-smoke.sh <engine binary> <out dir> [WIDTHxHEIGHT]
# Run as the build user: the engine's capability check refuses root in a container. All state
# (HOME, XDG_*, config, credentials) lives in a new folder under <out dir>, as in
# engine/scripts/test-instance.sh: the engine moves its state folder at each start (patch 0061),
# and the build tree has no packaged apps.json. Leaves <out dir>/engine.log, checks.txt (one line
# per check, for the job's check steps) and sockets.txt (sockets on the engine's ports); the key
# is never printed.
# X11_SMOKE_PORT is the engine's base port (default: a free base below the ephemeral range from
# scripts/ci/free-port.py, as engine-stop-test.sh picks it; a runner's jobs share one network
# namespace, so a fixed base clashes).
set -euo pipefail

(($# >= 2)) || { echo "usage: $0 <engine binary> <out dir> [WIDTHxHEIGHT]" >&2; exit 2; }
bin=$1 out=$2 size=${3:-1920x1080}
here=$(cd "$(dirname "$0")" && pwd)
conf_src=$here/../../engine/packaging/container/engine.conf
[[ -x $bin ]] || { echo "::error::no engine binary at $bin"; exit 1; }
[[ -n ${DISPLAY:-} ]] || { echo "::error::DISPLAY is not set (run under scripts/ci/with-xvfb.sh)"; exit 1; }
[[ $size =~ ^[0-9]+x[0-9]+$ ]] || { echo "::error::size $size is not WIDTHxHEIGHT"; exit 2; }
port=${X11_SMOKE_PORT:-}
[[ -z $port || $port =~ ^[0-9]+$ ]] || { echo "::error::X11_SMOKE_PORT must be a number"; exit 2; }
# A base port whose span (HTTPS -5 to RTSP +21) is free on TCP and UDP
[[ -n $port ]] || port=$(python3 "$here/free-port.py") || { echo "::error::no free base port from 20000 to 31970"; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
T=$(mktemp -d "$out/x11-smoke.XXXXXX")
mkdir -p "$T/home" "$T/xdg" "$T/data" "$T/state" "$T/cache" "$T/run"
chmod 700 "$T/run"
export HOME=$T/home XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state \
  XDG_CACHE_HOME=$T/cache XDG_RUNTIME_DIR=$T/run
# CONFIGURATION_DIRECTORY would come before XDG_CONFIG_HOME (test-instance.sh)
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG

# The container's config, then this run's additions. output_name = 0 (the first X monitor, the
# container's default too) makes x11grab log the size it captures
conf=$T/engine.conf
# log_path names the session logs, not a file: the engine writes logs/engine-<date>-<time>-<ms>.log
# beside it (logging.cpp, create_session_stream); $log is the newest once one exists
log_path=$T/engine.log
log=$T/logs/none-yet.log
find_log() {
  local f
  f=$(ls -t "$T"/logs/engine-*.log 2>/dev/null | head -n 1) || true
  [[ -n $f ]] && log=$f
  return 0
}
{
  cat "$conf_src"
  cat <<EOF

# engine-x11-smoke.sh
output_name = 0
port = $port
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $log_path
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
EOF
} > "$conf"
printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"
control=$T/pyrovision-control.json

# What engine.log must hold (fixed strings, or a regex after re:), with the check names written to
# checks.txt. The encoder lines match real logs; the two X11 lines come from the source (misc.cpp,
# x11grab.cpp), unseen in a real log so far. Linux logs no line for the control file ("Wrote ...
# at attempt" only after a failed first write, patch 0068): it is checked on disk and by the API
check_ids=(x11 size nvenc pyrowave)
checks=(
  "Screencasting with X11"
  "re:Streaming display: .* with res ${size} offset by"
  "Found H.264 encoder: h264_nvenc [nvenc_legacy]"
  "Found PyroWave encoder [Vulkan] (probe took"
)
has() {
  if [[ $1 == re:* ]]; then grep -Eq -- "${1#re:}" "$log"; else grep -Fq -- "$1" "$log"; fi
}
all_there() {
  find_log
  [[ -f $log && -s $control ]] || return 1
  local c
  for c in "${checks[@]}"; do has "$c" || return 1; done
}

# Sockets in this network namespace on the engine's ports (base -5 to +21: HTTPS -5, HTTP, API +1,
# streams +9 to +11, RTSP +21) and the ephemeral range, to sockets.txt and the job log. Run
# 2878's engine stopped at "Couldn't start http server on ports [48984, 48984]: bind: Address
# already in use" (the HTTPS port for either server). Jobs share the runner's network namespace,
# so its own connections count
sockets() {
  python3 - "$1" "$port" <<'PY' | tee -a "$out/sockets.txt"
import sys
states = {"01": "ESTABLISHED", "06": "TIME_WAIT", "07": "CLOSE", "08": "CLOSE_WAIT", "0A": "LISTEN"}
try:
    low, high = open("/proc/sys/net/ipv4/ip_local_port_range").read().split()
except OSError:
    low = high = "?"
base = int(sys.argv[2])
found = []
for proto in ("tcp", "tcp6", "udp", "udp6"):
    try:
        lines = open(f"/proc/net/{proto}").read().splitlines()[1:]
    except OSError:
        continue
    for line in lines:
        f = line.split()
        port = int(f[1].rsplit(":", 1)[1], 16)
        if base - 5 <= port <= base + 21:
            remote = int(f[2].rsplit(":", 1)[1], 16)
            found.append(f"  {proto} local port {port} remote port {remote} {states.get(f[3], f[3])} uid {f[7]}")
print(f"sockets {sys.argv[1]}: ephemeral ports {low}-{high}; {len(found)} on {base - 5}-{base + 21}")
for entry in found[:20]:
    print(entry)
PY
}
: > "$out/sockets.txt"
sockets "before the engine"

echo "Engine: $("$bin" --version 2>&1 | head -n 1) on DISPLAY $DISPLAY, state in $T"
if [[ -n ${X11_SMOKE_STREAM_SECS:-} ]]; then
  export PYROVISION_TIMING_TRACE=$T/engine-timing.trace
fi
"$bin" "$conf" > "$T/engine.out" 2>&1 &
pid=$!
stop() {
  if kill -0 "$pid" 2>/dev/null; then
    kill -TERM "$pid" 2>/dev/null || true
    local i
    for ((i = 0; i < 30; i++)); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    if kill -0 "$pid" 2>/dev/null; then
      echo "::warning::the engine (pid $pid) didn't stop within 15 s of SIGTERM; SIGKILL"
      kill -KILL "$pid" 2>/dev/null || true
    fi
    wait "$pid" 2>/dev/null || true
  fi
  find_log
  [[ -f $log ]] && cp "$log" "$out/engine.log"
  [[ -f $T/engine.out ]] && cp "$T/engine.out" "$out/engine.out"
  return 0
}
trap stop EXIT

# Up to 90 s for the start-up probe and the control file; at least 30 s running, so a crash just
# after the probe shows
start=$SECONDS
while ((SECONDS - start < 90)); do
  kill -0 "$pid" 2>/dev/null || break
  all_there && ((SECONDS - start >= 30)) && break
  sleep 1
done
alive=1
kill -0 "$pid" 2>/dev/null || alive=0
((alive)) || sockets "after the engine exited"

# The API with the control file's key, sent in a header from Python, never on a command line or
# in the log. Prints only the status and the app names
api=0
if ((alive)) && [[ -s $control ]]; then
  python3 - "$control" <<'PY' || api=$?
import json, ssl, sys, urllib.request
ctl = json.load(open(sys.argv[1]))
req = urllib.request.Request(f"https://127.0.0.1:{int(ctl['port'])}/api/apps",
                             headers={"Authorization": "Bearer " + ctl["key"]})
ctx = ssl.create_default_context()
ctx.check_hostname = False
ctx.verify_mode = ssl.CERT_NONE  # the engine's own self-signed certificate, on loopback
with urllib.request.urlopen(req, timeout=10, context=ctx) as r:
    status, body = r.status, json.load(r)
names = [a.get("name") for a in body.get("apps", [])]
print(f"GET /api/apps on port {int(ctl['port'])} with the control file's key: {status}, apps {names}")
sys.exit(0 if status == 200 and "Desktop" in names else 1)
PY
fi

# A Moonlight pairing with the shared test certificate must be listed by GET /api/pin with that
# certificate's fingerprint (patch 0260; the Host's PIN gate matches on it). The check cancels its
# request, so the stream step below can still register
pincert=1
if ((alive && api == 0)); then
  pincert=0
  python3 "$here/pin-cert-check.py" --control "$control" --http-port "$port" \
    --cert "$here/fixtures/pin-gate-client-cert.pem" || pincert=$?
fi

# The link-identity routes (patch 0261): the API's key and body rules, cert_sha256 in the client
# list, and the HTTPS route for a registered client only. The check unpairs what it registers
linkid=1
if ((alive && api == 0)); then
  linkid=0
  python3 "$here/link-identity-check.py" --control "$control" \
    --cert "$here/fixtures/pin-gate-client-cert.pem" || linkid=$?
fi

# X11_SMOKE_STREAM_SECS=<s> (engine.yml's x11-stream step, patch 0199): once the API answered,
# streams PyroWave 1920x1080@60 of the Xvfb screen for s seconds to pvclient on loopback
# (engine/scripts/test-loopback.sh with the TV's moonlight-common-c, like the container's
# pyrovision-test-stream), with the engine's per-frame trace. Leaves stream.txt (what the client
# got), stream-timings.txt (the "Stream timings" lines) and engine-timing.trace. The engine's
# environment picks the upload (PYROVISION_TEST_PYROWAVE_RAM_UPLOAD). Not a check
if ((alive && api == 0)) && [[ -n ${X11_SMOKE_STREAM_SECS:-} ]]; then
  loop=$here/../../engine/scripts/test-loopback.sh
  export PYRO_TEST_DIR=$T PYRO_TEST_PORT=$port PYRO_MCC=$here/../../tv/app/src/main/jni/moonlight-core/moonlight-common-c
  export PYRO_CODEC_MASK=0x10000 PVCLIENT_WIDTH=1920 PVCLIENT_HEIGHT=1080 PVCLIENT_FPS=60 \
    PVCLIENT_BITRATE=150000 PVCLIENT_PYROWAVE_LINK_MBPS=1000 PVCLIENT_TRACE=$out/pvclient.trace
  {
    "$loop" build && "$loop" register && "$loop" hold "$X11_SMOKE_STREAM_SECS"
  } > "$out/stream.txt" 2>&1 || echo "::warning::the stream step failed (exit $?; $out/stream.txt)"
  grep -E '^(built|engine uniqueid|display=|client received:)' "$out/stream.txt" | head -n 6 || true
  find_log
  grep -F 'Stream timings' "$log" > "$out/stream-timings.txt" 2>/dev/null || true
  echo "Stream timings: $(wc -l < "$out/stream-timings.txt") lines; the first and the last 3:"
  { head -n 1 "$out/stream-timings.txt"; tail -n 3 "$out/stream-timings.txt"; } | sed -E 's/^.*Stream timings: //; s/; last 5 s:.*//'
fi
stop
trap - EXIT
[[ -f $T/engine-timing.trace ]] && cp "$T/engine-timing.trace" "$out/engine-timing.trace"

# checks.txt: "ok <name>" or "fail <name>" per check, for the job's check steps
results=$out/checks.txt
: > "$results"
failed=0
fail() { echo "::error::$*"; failed=1; }
[[ -f $log ]] || fail "no session log in $T/logs (log_path = $log_path)"
result() { echo "$1 $2" >> "$results"; }
if ((alive)); then result ok running; else
  result fail running
  fail "the engine exited within $((SECONDS - start)) s (engine.out and engine.log: the job's artifact)"
fi
for i in "${!checks[@]}"; do
  c=${checks[$i]}
  if [[ -f $log ]] && has "$c"; then
    if [[ $c == re:* ]]; then line=$(grep -Em1 -- "${c#re:}" "$log"); else line=$(grep -Fm1 -- "$c" "$log"); fi
    echo "  ok    $line"
    result ok "${check_ids[$i]}"
  else
    result fail "${check_ids[$i]}"
    fail "engine.log has no line with: ${c#re:}"
  fi
done
if [[ -s $control ]] && python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if d.get("key") and d.get("port") else 1)' "$control"; then
  echo "  ok    $control holds a key and a port"
  result ok control
else
  result fail control
  fail "no control file with a key and a port at $control"
fi
if ((api == 0 && alive)) && [[ -s $control ]]; then result ok api; else
  result fail api
  fail "the API didn't answer GET /api/apps with Desktop"
fi
if ((pincert == 0)); then result ok pin-cert; else
  result fail pin-cert
  fail "GET /api/pin didn't list the test client's certificate fingerprint"
fi
if ((linkid == 0)); then result ok link-identity; else
  result fail link-identity
  fail "the link-identity routes or the client list's cert_sha256 failed their check"
fi
# What x11grab said about the X screen's RandR outputs, found or not
echo "engine.log's display lines:"
grep -E "Detected display|Configuring selected display|Streaming display|Couldn't get requested display|Could not stream display" "$log" 2>/dev/null | head -n 10 || true
if ((failed)); then
  echo "The last 40 lines of engine.log:"
  tail -n 40 "$log" 2>/dev/null || true
  exit 1
fi
echo "x11 smoke: passed"
