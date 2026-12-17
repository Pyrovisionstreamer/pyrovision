#!/bin/bash
# Stops a first-ever engine after it created its credentials but before it saved its first
# pairing state, starts it again, and fails unless the second start comes up and saves that state
# (patch 0239). Before 0239 the second start logged "No valid pairing snapshot; refusing to create
# a replacement identity." and exited 0, so the packaged unit (Restart=on-failure) never started
# it again and every later start refused the same way. A third start, after the state and its
# backup are deleted (a profile that lost its state), must still refuse: 0239 must not turn a
# lost state into a new identity.
#   engine-first-restart-test.sh <engine binary> <out dir>
# The first start asks a stand-in portal that never answers (scripts/ci/portal-never-answers.c,
# as engine-stop-test.sh does) for a screen, which holds it in its start-up encoder probe, between
# http::init() (the credentials) and nvhttp's load_state() (the state): SIGTERM there. Later
# starts use capture = x11 with no display, so the probe fails at once and nvhttp loads the state;
# the stand-in still owns the portal's name, so no real portal is bus-activated. No display or
# GPU; a private session bus (dbus-run-session); discovery off. Run as the build user (the
# engine's capability check refuses root in a container). All state lives in a new folder under
# <out dir>, as in engine-stop-test.sh; leaves engine-<start>.out, portal.log and checks.txt ("ok
# <name>" or "fail <name>" per check) there. RESTART_TEST_PORT is the engine's base port
# (default: a free base below the ephemeral range, per start, as engine-portal-token-test.sh picks
# it; a runner's jobs share one network namespace, so a fixed base can clash, and an engine that
# cannot bind a port stops itself with status 0).
set -euo pipefail

(($# == 2)) || { echo "usage: $0 <engine binary> <out dir>" >&2; exit 2; }
bin=$1 out=$2
here=$(cd "$(dirname "$0")" && pwd)
fixed_port=${RESTART_TEST_PORT:-}
[[ -z $fixed_port || $fixed_port =~ ^[0-9]+$ ]] || { echo "::error::RESTART_TEST_PORT must be a number"; exit 2; }
# A base port whose span (HTTPS -5 to RTSP +21) is free on TCP and UDP (scripts/ci/free-port.py)
free_port() { python3 "$here/free-port.py"; }
[[ -x $bin ]] || { echo "::error::no engine binary at $bin"; exit 1; }
command -v dbus-run-session > /dev/null || { echo "::error::no dbus-run-session (package dbus)"; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
T=$(mktemp -d "$out/first-restart.XXXXXX")
mkdir -p "$T/home" "$T/xdg" "$T/data" "$T/state" "$T/cache" "$T/run"
chmod 700 "$T/run"

cc -O1 -o "$T/portal-never-answers" "$here/portal-never-answers.c" $(pkg-config --cflags --libs gio-2.0) \
  || { echo "::error::could not build the stand-in portal"; exit 1; }

cat > "$T/engine.conf" <<EOF
# engine-first-restart-test.sh: portal capture on a portal that never answers (the first start)
capture = portal
pyrowave = disabled
system_tray = disabled
update_check_interval = 0
enable_discovery = disabled
virtual_display_mode = disabled
min_log_level = debug
port = 0
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $T/engine.log
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
EOF
printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"

# One start, inside a private bus: writes "<start> <name> <value>" lines to $T/run.txt
cat > "$T/inner.sh" <<'EOF'
set -uo pipefail
T=$1 bin=$2 start=$3
export HOME=$T/home XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state \
  XDG_CACHE_HOME=$T/cache XDG_RUNTIME_DIR=$T/run
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG WAYLAND_DISPLAY DISPLAY
ulimit -c 0
r() { echo "$start $1 $2" >> "$T/run.txt"; }
"$T/portal-never-answers" >> "$T/portal.log" 2>&1 &
portal=$!
for ((i = 0; i < 100; i++)); do grep -q '^owns ' "$T/portal.log" && break; kill -0 "$portal" 2> /dev/null || break; sleep 0.1; done
grep -q '^owns ' "$T/portal.log" || { r portal fail; exit 0; }
"$bin" "$T/engine.conf" > "$T/engine-$start.out" 2>&1 &
engine=$!
if [[ $start == first ]]; then
  # Up to 90 s for the credentials and the probe's portal call, then the stop
  for ((i = 0; i < 900; i++)); do
    [[ -f $T/credentials/cacert.pem ]] && grep -q '^call ' "$T/portal.log" && break
    kill -0 "$engine" 2> /dev/null || break
    sleep 0.1
  done
  [[ -f $T/credentials/cacert.pem ]] && r credentials yes || r credentials no
  [[ -e $T/sunshine_state.json ]] && r state yes || r state no
  kill -0 "$engine" 2> /dev/null && r running yes || r running no
else
  # Up to 60 s for the state (or the exit), then 2 s more alive
  for ((i = 0; i < 600; i++)); do
    [[ -e $T/sunshine_state.json ]] && break
    kill -0 "$engine" 2> /dev/null || break
    sleep 0.1
  done
  for ((i = 0; i < 20; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
  kill -0 "$engine" 2> /dev/null && r running yes || r running no
  [[ -e $T/sunshine_state.json ]] && r state yes || r state no
fi
kill -TERM "$engine" 2> /dev/null
for ((i = 0; i < 80; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
kill -0 "$engine" 2> /dev/null && kill -KILL "$engine" 2> /dev/null
wait "$engine"
r status $?
[[ -e $T/credentials/cakey.pem.first-run ]] && r marker yes || r marker no
kill -TERM "$portal" 2> /dev/null
wait "$portal" 2> /dev/null
exit 0
EOF

# One start (first, second or lost) on a free base port, its log line "<start> port <base>"
start() {
  local port=$fixed_port
  [[ -n $port ]] || port=$(free_port) || { echo "::error::no free base port from 20000 to 31970"; exit 1; }
  sed -i "s/^port = .*/port = $port/" "$T/engine.conf"
  echo "$1 port $port" >> "$T/run.txt"
  dbus-run-session -- bash "$T/inner.sh" "$T" "$bin" "$1" || true
}

echo "Engine: $("$bin" --version 2>&1 | head -n 1), state in $T"
start first
# The later starts: a capture that fails at once, so nvhttp loads the state
sed -i 's/^capture = portal$/capture = x11/' "$T/engine.conf"
start second
# A profile that lost its state (and its backup) after a finished first run
rm -f "$T/sunshine_state.json" "$T"/sunshine_state.json.*
start lost
for f in engine-first.out engine-second.out engine-lost.out portal.log; do [[ -f $T/$f ]] && cp "$T/$f" "$out/$f"; done
touch "$T/run.txt"
val() { sed -n "s/^$1 //p" "$T/run.txt" | head -n 1; }
refused='No valid pairing snapshot; refusing to create a replacement identity.'

failed=0
results=$out/checks.txt
: > "$results"
check() { echo "$1 $2" >> "$results"; [[ $1 == ok ]] || { echo "::error::$2: $3"; failed=1; }; }
[[ $(val 'first credentials') == yes ]] && check ok first-credentials \
  || check fail first-credentials "the first start created no credentials (engine-first.out, portal.log)"
[[ $(val 'first state') == no && $(val 'first running') == yes ]] && check ok first-stopped-before-state \
  || check fail first-stopped-before-state "the first start was not stopped between its credentials and its state (engine-first.out)"
[[ $(val 'first marker') == yes ]] && check ok first-marker \
  || check fail first-marker "the first start left no first-run marker: http::init() wrote none (engine-first.out)"
if [[ $(val 'second running') == yes ]]; then
  check ok second-running
elif grep -qaE "Couldn't (bind|start)" "$out/engine-second.out" 2> /dev/null; then
  check fail second-running "the second start could not bind a port of base $(val 'second port') and stopped itself (status $(val 'second status'), engine-second.out)"
else
  check fail second-running "the second start exited by itself (status $(val 'second status'), engine-second.out)"
fi
[[ $(val 'second state') == yes ]] && check ok second-state \
  || check fail second-state "the second start saved no pairing state (engine-second.out)"
if grep -qaF "$refused" "$out/engine-second.out" 2> /dev/null; then
  check fail second-not-refused "the second start refused its own first run (engine-second.out)"
else
  check ok second-not-refused
fi
[[ $(val 'second marker') == no ]] && check ok marker-removed \
  || check fail marker-removed "the first-run marker is still there after the state was saved"
if grep -qaF "$refused" "$out/engine-lost.out" 2> /dev/null && [[ $(val 'lost state') == no ]]; then
  check ok lost-state-refused
else
  check fail lost-state-refused "a profile that lost its state got a new identity (engine-lost.out)"
fi
cat "$results"
exit "$failed"
