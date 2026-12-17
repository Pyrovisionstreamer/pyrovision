#!/bin/bash
# Stops a build tree's engine with SIGTERM while it waits on a portal that never answers, and
# fails unless it exits by itself, at once and without a signal. The engine (capture = portal)
# asks a stand-in portal (scripts/ci/portal-never-answers.c, built here with the image's GLib) on
# a private session bus (dbus-run-session) for a screen, like a GNOME or KDE share dialog nobody
# answers. Before patch 0232 the engine kept waiting there after SIGTERM until its shutdown
# watchdog raised SIGTRAP 10 s later and dumped core.
#   engine-stop-test.sh <engine binary> <out dir>
# Exit 1 when the engine is gone before the portal call or before SIGTERM, is killed by a signal
# (a core dump is one: SIGTRAP from the watchdog, SIGABRT, SIGSEGV), exits non-zero, still runs
# STOP_TEST_LIMIT seconds (default 8, under the watchdog's 10) after SIGTERM, or logs the
# watchdog's "forcing shutdown" line. Run as the build user (the engine's capability check refuses
# root in a container). Core dumps are off (ulimit -c 0), so none reaches the runner host's
# handler; the wait status still shows the signal. All state (HOME, XDG_*, config, credentials)
# lives in a new folder under <out dir>, as scripts/ci/engine-x11-smoke.sh does; no display.
# Leaves engine.log, engine.out, portal.log and checks.txt ("ok <name>" or "fail <name>" per
# check) there. STOP_TEST_PORT is the
# engine's base port (default: a free base below the ephemeral range from scripts/ci/free-port.py;
# a runner's jobs share one network namespace, so a fixed base can clash, and an engine that
# cannot bind a port stops itself with status 69, patch 0243).
set -euo pipefail

(($# == 2)) || { echo "usage: $0 <engine binary> <out dir>" >&2; exit 2; }
bin=$1 out=$2
here=$(cd "$(dirname "$0")" && pwd)
limit=${STOP_TEST_LIMIT:-8}
port=${STOP_TEST_PORT:-}
[[ -z $port || $port =~ ^[0-9]+$ ]] || { echo "::error::STOP_TEST_PORT must be a number"; exit 2; }
[[ -x $bin ]] || { echo "::error::no engine binary at $bin"; exit 1; }
[[ $limit =~ ^[0-9]+$ ]] && ((limit >= 1 && limit < 10)) || { echo "::error::STOP_TEST_LIMIT must be 1-9 s (the watchdog fires at 10)"; exit 2; }
command -v dbus-run-session > /dev/null || { echo "::error::no dbus-run-session (package dbus)"; exit 1; }
# A base port whose span (HTTPS -5 to RTSP +21) is free on TCP and UDP
[[ -n $port ]] || port=$(python3 "$here/free-port.py") || { echo "::error::no free base port from 20000 to 31970"; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
T=$(mktemp -d "$out/stop-test.XXXXXX")
mkdir -p "$T/home" "$T/xdg" "$T/data" "$T/state" "$T/cache" "$T/run"
chmod 700 "$T/run"

# The stand-in portal, from source: the image has GLib's headers and a compiler
cc -O1 -o "$T/portal-never-answers" "$here/portal-never-answers.c" $(pkg-config --cflags --libs gio-2.0) \
  || { echo "::error::could not build the stand-in portal"; exit 1; }

cat > "$T/engine.conf" <<EOF
# engine-stop-test.sh: portal capture, a portal that never answers
capture = portal
pyrowave = disabled
system_tray = disabled
update_check_interval = 0
virtual_display_mode = disabled
min_log_level = debug
port = $port
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $T/engine.log
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
EOF
printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"

# The run itself, inside the private bus. Writes "<name> <value>" lines to $T/run.txt
cat > "$T/inner.sh" <<'EOF'
set -uo pipefail
T=$1 bin=$2 limit=$3
export HOME=$T/home XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state \
  XDG_CACHE_HOME=$T/cache XDG_RUNTIME_DIR=$T/run
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG WAYLAND_DISPLAY DISPLAY
ulimit -c 0
r() { echo "$1 $2" >> "$T/run.txt"; }
"$T/portal-never-answers" > "$T/portal.log" 2>&1 &
portal=$!
for ((i = 0; i < 100; i++)); do grep -q '^owns ' "$T/portal.log" && break; kill -0 "$portal" 2> /dev/null || break; sleep 0.1; done
grep -q '^owns ' "$T/portal.log" && r portal ok || { r portal fail; exit 0; }
"$bin" "$T/engine.conf" > "$T/engine.out" 2>&1 &
engine=$!
# Up to 90 s for the start-up probe to reach the portal
for ((i = 0; i < 900; i++)); do grep -q '^call ' "$T/portal.log" && break; kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
if grep -q '^call ' "$T/portal.log"; then r asked ok; else r asked fail; fi
# A moment inside the wait, then the stop
sleep 1
if kill -0 "$engine" 2> /dev/null; then r running ok; else r running fail; fi
kill -TERM "$engine" 2> /dev/null
start=$(date +%s%N)
for ((i = 0; i < limit * 10; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
if kill -0 "$engine" 2> /dev/null; then
  r stopped "running after ${limit} s"
  kill -KILL "$engine" 2> /dev/null
  wait "$engine"
  r status "SIGKILL by the test"
else
  wait "$engine"
  rc=$?
  r stopped "$((($(date +%s%N) - start) / 1000000)) ms"
  r status "$rc"
fi
kill -TERM "$portal" 2> /dev/null
wait "$portal" 2> /dev/null
exit 0
EOF

echo "Engine: $("$bin" --version 2>&1 | head -n 1), state in $T"
dbus-run-session -- bash "$T/inner.sh" "$T" "$bin" "$limit" || true
log=$(ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1) || true
[[ -n $log && -f $log ]] || log=$T/engine.log
[[ -f $log ]] && cp "$log" "$out/engine.log"
for f in engine.out portal.log; do [[ -f $T/$f ]] && cp "$T/$f" "$out/$f"; done
touch "$T/run.txt"
val() { sed -n "s/^$1 //p" "$T/run.txt" | head -n 1; }

failed=0
results=$out/checks.txt
: > "$results"
check() { echo "$1 $2" >> "$results"; [[ $1 == ok ]] || { echo "::error::$2: $3"; failed=1; }; }
[[ $(val portal) == ok ]] && check ok portal || check fail portal "the stand-in portal did not own its name (portal.log)"
[[ $(val asked) == ok ]] && check ok portal-asked || check fail portal-asked "the engine never called the portal (engine.out, portal.log)"
[[ $(val running) == ok ]] && check ok running-at-stop || check fail running-at-stop "the engine exited before SIGTERM (engine.out)"
status=$(val status) stopped=$(val stopped)
echo "SIGTERM: stopped after $stopped, exit status $status"
if [[ $status =~ ^[0-9]+$ ]] && ((status > 128)); then
  check fail no-signal "killed by signal $((status - 128)) ($(kill -l $((status - 128)) 2> /dev/null || echo '?')) after SIGTERM"
elif [[ $status == 0 ]]; then
  check ok no-signal
else
  check fail no-signal "exit status ${status:-none} after SIGTERM (want 0)"
fi
[[ $stopped == *' ms' ]] && check ok stopped-in-time || check fail stopped-in-time "still running ${limit} s after SIGTERM"
if grep -qa 'yet Pyrovision Engine is still running: forcing shutdown' "$out/engine.out" "$out/engine.log" 2> /dev/null; then
  check fail no-watchdog "the shutdown watchdog fired (engine.out)"
else
  check ok no-watchdog
fi
cat "$results"
exit "$failed"
