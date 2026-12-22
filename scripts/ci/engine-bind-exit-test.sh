#!/bin/bash
# Holds one of the engine's ports with another program, starts the engine, and fails unless it
# stops by itself within a time limit with exit code 69 and one log line naming that port and
# saying another program may be using it (patch 0243). Before 0243 such an engine only raised its
# shutdown event and exited 0, so the packaged unit (pyrovision-engine.service,
# Restart=on-failure) left it stopped. One more start holds nothing: it must come up (save its
# pairing state), keep running, and stop with status 0 on SIGTERM.
#   engine-bind-exit-test.sh <engine binary> <out dir>
# Ports held, one per start (a TCP listener on 0.0.0.0 from a small Python holder): nvhttp's
# HTTPS (base - 5), its HTTP (base), the configuration server (base + 1, bound before the
# start-up probe) and RTSP (base + 21). The stream ports (base + 9 to + 11) bind only when a
# session starts, which this test does not do. capture = x11 with no display, so the start-up
# probe fails at once and the listeners start; a stand-in portal that never answers
# (scripts/ci/portal-never-answers.c) owns the portal's name, so no real portal is bus-activated.
# No display or GPU; a private session bus (dbus-run-session) per start; discovery off. Run as the
# build user (the engine's capability check refuses root in a container). All state lives in a
# new folder under <out dir>; leaves engine-<start>.out, portal-<start>.log and checks.txt ("ok
# <name>" or "fail <name>" per check) there, and threads-<start>.txt (engine-threads.sh) for an
# engine it had to kill, threads-<start>-5s.txt for one whose port is held and that still ran after
# 5 s (its watchdog ends it at 10 s, before any kill). BIND_TEST_PORT is the engine's base port
# (default: a free base below the ephemeral range, per start, as engine-portal-token-test.sh picks
# it; a runner's jobs share one network namespace).
# BIND_TEST_LIMIT (s, default 60) bounds how long a start with a held port may take to exit (the
# RTSP and nvhttp listeners start after the start-up probe).
set -euo pipefail

(($# == 2)) || { echo "usage: $0 <engine binary> <out dir>" >&2; exit 2; }
bin=$1 out=$2
here=$(cd "$(dirname "$0")" && pwd)
fixed_port=${BIND_TEST_PORT:-}
limit=${BIND_TEST_LIMIT:-60}
[[ -z $fixed_port || $fixed_port =~ ^[0-9]+$ ]] || { echo "::error::BIND_TEST_PORT must be a number"; exit 2; }
[[ $limit =~ ^[0-9]+$ ]] && ((limit >= 5 && limit <= 240)) || { echo "::error::BIND_TEST_LIMIT must be 5-240 s"; exit 2; }
# A base port whose span (HTTPS -5 to RTSP +21) is free on TCP and UDP (scripts/ci/free-port.py)
free_port() { python3 "$here/free-port.py"; }
[[ -x $bin ]] || { echo "::error::no engine binary at $bin"; exit 1; }
command -v dbus-run-session > /dev/null || { echo "::error::no dbus-run-session (package dbus)"; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
T=$(mktemp -d "$out/bind-exit.XXXXXX")

cc -O1 -o "$T/portal-never-answers" "$here/portal-never-answers.c" $(pkg-config --cflags --libs gio-2.0) \
  || { echo "::error::could not build the stand-in portal"; exit 1; }

# The holder: listens on TCP <port> on all addresses, writes "held <port>" to <ready file>, then
# waits to be stopped
cat > "$T/hold.py" <<'EOF'
import signal, socket, sys
port, ready = int(sys.argv[1]), sys.argv[2]
s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
s.bind(("0.0.0.0", port))
s.listen(4)
with open(ready, "w") as f:
    f.write(f"held {port}\n")
signal.sigwait({signal.SIGTERM, signal.SIGINT})
EOF

# One start inside a private bus: writes "<start> <name> <value>" lines to $T/run.txt.
# <held port> is empty for the normal start.
cat > "$T/inner.sh" <<'EOF'
set -uo pipefail
T=$1 bin=$2 start=$3 held=$4 limit=$5 here=$6 S=$1/$3
export HOME=$S/home XDG_CONFIG_HOME=$S/xdg XDG_DATA_HOME=$S/data XDG_STATE_HOME=$S/state \
  XDG_CACHE_HOME=$S/cache XDG_RUNTIME_DIR=$S/run
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG WAYLAND_DISPLAY DISPLAY
ulimit -c 0
r() { echo "$start $1 $2" >> "$T/run.txt"; }
"$T/portal-never-answers" >> "$T/portal-$start.log" 2>&1 &
portal=$!
stop_portal() { kill -TERM "$portal" 2> /dev/null; wait "$portal" 2> /dev/null; }
for ((i = 0; i < 100; i++)); do grep -q '^owns ' "$T/portal-$start.log" && break; kill -0 "$portal" 2> /dev/null || break; sleep 0.1; done
grep -q '^owns ' "$T/portal-$start.log" || { r portal fail; stop_portal; exit 0; }
holder=
if [[ -n $held ]]; then
  python3 "$T/hold.py" "$held" "$S/held" 2>> "$T/holder-$start.log" &
  holder=$!
  for ((i = 0; i < 50; i++)); do [[ -s $S/held ]] && break; kill -0 "$holder" 2> /dev/null || break; sleep 0.1; done
  [[ -s $S/held ]] || { r holder fail; stop_portal; exit 0; }
fi
"$bin" "$S/engine.conf" > "$T/engine-$start.out" 2>&1 &
engine=$!
began=$SECONDS
if [[ -n $held ]]; then
  # Up to <limit> s for the engine to stop by itself
  for ((i = 0; i < limit * 10; i++)); do
    kill -0 "$engine" 2> /dev/null || break
    ((i != 50)) || bash "$here/engine-threads.sh" "$engine" "$T/threads-$start-5s.txt"
    sleep 0.1
  done
  kill -0 "$engine" 2> /dev/null && r exited no || r exited yes
else
  # Up to 60 s for the state (or the exit), then 3 s more alive
  for ((i = 0; i < 600; i++)); do
    [[ -e $S/sunshine_state.json ]] && break
    kill -0 "$engine" 2> /dev/null || break
    sleep 0.1
  done
  for ((i = 0; i < 30; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
  kill -0 "$engine" 2> /dev/null && r running yes || r running no
  [[ -e $S/sunshine_state.json ]] && r state yes || r state no
fi
r seconds $((SECONDS - began))
kill -TERM "$engine" 2> /dev/null
for ((i = 0; i < 80; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
if kill -0 "$engine" 2> /dev/null; then
  bash "$here/engine-threads.sh" "$engine" "$T/threads-$start.txt"
  kill -KILL "$engine" 2> /dev/null
fi
wait "$engine"
r status $?
[[ -n $holder ]] && { kill -TERM "$holder" 2> /dev/null; wait "$holder" 2> /dev/null; }
stop_portal
exit 0
EOF

# One start: <name> <offset from the base of the port to hold, or "none">
start() {
  local name=$1 offset=$2 port=$fixed_port S=$T/$1 held=
  [[ -n $port ]] || port=$(free_port) || { echo "::error::no free base port from 20000 to 31970"; exit 1; }
  [[ $offset == none ]] || held=$((port + offset))
  mkdir -p "$S/home" "$S/xdg" "$S/data" "$S/state" "$S/cache" "$S/run"
  chmod 700 "$S/run"
  cat > "$S/engine.conf" <<CONF
# engine-bind-exit-test.sh ($name): x11 capture with no display, a port held by another program
capture = x11
pyrowave = disabled
system_tray = disabled
update_check_interval = 0
enable_discovery = disabled
virtual_display_mode = disabled
min_log_level = debug
port = $port
file_apps = $S/apps.json
file_state = $S/sunshine_state.json
credentials_file = $S/credentials.json
log_path = $S/engine.log
pkey = $S/credentials/cakey.pem
cert = $S/credentials/cacert.pem
CONF
  printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$S/apps.json"
  echo "$name port $port" >> "$T/run.txt"
  echo "$name held ${held:-none}" >> "$T/run.txt"
  dbus-run-session -- bash "$T/inner.sh" "$T" "$bin" "$name" "$held" "$limit" "$here" || true
}

echo "Engine: $("$bin" --version 2>&1 | head -n 1), state in $T"
start normal none
start https -5
start http 0
start config 1
start rtsp 21
touch "$T/run.txt"
for f in "$T"/engine-*.out "$T"/portal-*.log "$T"/holder-*.log "$T"/threads-*.txt "$T/run.txt"; do [[ -f $f ]] && cp "$f" "$out/"; done
val() { sed -n "s/^$1 //p" "$T/run.txt" | head -n 1; }

failed=0
results=$out/checks.txt
: > "$results"
check() { echo "$1 $2" >> "$results"; [[ $1 == ok ]] || { echo "::error::$2: $3"; failed=1; }; }
if [[ $(val 'normal running') == yes && $(val 'normal state') == yes ]]; then
  check ok normal-start-runs
else
  check fail normal-start-runs "with no port held the engine did not come up and keep running (status $(val 'normal status'), engine-normal.out)"
fi
[[ $(val 'normal status') == 0 ]] && check ok normal-stop-status-0 \
  || check fail normal-stop-status-0 "with no port held SIGTERM stopped the engine with status $(val 'normal status'), not 0 (engine-normal.out; threads-normal.txt if it had to be killed)"
# <start> <server as the log line names it>
held_check() {
  local name=$1 server=$2 port
  port=$(val "$name held")
  if [[ $(val "$name portal") == fail || $(val "$name holder") == fail ]]; then
    check fail "$name-setup" "the stand-in portal or the port holder did not start (portal-$name.log)"
    return
  fi
  [[ $(val "$name exited") == yes ]] && check ok "$name-exits" \
    || check fail "$name-exits" "with port $port held the engine still ran after $limit s (engine-$name.out)"
  [[ $(val "$name status") == 69 ]] && check ok "$name-status-69" \
    || check fail "$name-status-69" "with port $port held the engine exited with status $(val "$name status"), not 69 (133: the shutdown watchdog fired; engine-$name.out, threads-$name-5s.txt)"
  # One line: the server, the port, and the other program
  if grep -aF "Couldn't bind $server to port [$port]: " "$T/engine-$name.out" 2> /dev/null \
    | grep -qaF "Another program may be using this port. Pyrovision Engine stops with exit code 69."; then
    check ok "$name-log-line"
  else
    check fail "$name-log-line" "with port $port held the log has no line naming $server, the port and another program (engine-$name.out)"
  fi
}
held_check https "HTTPS server"
held_check http "HTTP server"
held_check config "Configuration HTTPS server"
held_check rtsp "RTSP server"
cat "$results"
exit "$failed"
