#!/bin/bash
# Ends a stream while its capture waits on a portal that never answers; fails unless the engine
# lives on and ends the session (patch 0238). The engine (capture = portal) runs on a private
# session bus (dbus-run-session) with the stand-in portal scripts/ci/portal-never-answers.c.
# While the file named by PORTAL_GRANT_WHILE exists, the stand-in grants every request (one
# monitor stream), so the engine starts with portal capture; the file is removed once the client
# is registered, and the capture thread then waits on a request never answered, like a GNOME or
# KDE share dialog nobody answers while the TV waits.
# The headless client (pvclient of engine/scripts/test-loopback.sh) streams PyroWave for HOLD
# seconds (default 4) and is killed. Before 0238 the session's join then waited on the capture
# thread until its 10 s deadline logged "Hang detected! Session failed to terminate in 10 seconds"
# and raised SIGTRAP: a core dump that ended every other stream too.
#   engine-session-stop-test.sh <engine binary> <out dir>
# A local test, not a CI step; run it under tools/dev/pv-lock. Needs a GPU with Vulkan for the
# PyroWave probe and pvclient built with the TV's moonlight-common-c
# (PYRO_MCC=tv/app/src/main/jni/moonlight-core/moonlight-common-c engine/scripts/test-loopback.sh
# build). Portal capture needs a Wayland display with EGL: a headless sway runs in the test's
# private runtime folder (no PC output is touched). No PipeWire: the stand-in's PipeWire
# descriptor is /dev/null, so every encoder but PyroWave fails its probe.
# Exit 1 when the engine dies (a signal: SIGTRAP from the deadline), logs "Hang detected", keeps
# the session past SESSION_TEST_LIMIT s (default 8) after the client left, or then does not exit
# 0 within 8 s of SIGTERM. All state lives in a new folder under <out dir>; leaves engine.log,
# engine.out, portal.log, client.log and checks.txt there.
# SESSION_TEST_PORT is the engine's base port (default: the first free one of 49189, 49489, ...).
set -euo pipefail

(($# == 2)) || { echo "usage: $0 <engine binary> <out dir>" >&2; exit 2; }
bin=$(realpath "$1") out=$2
here=$(cd "$(dirname "$0")" && pwd)
loopback=$here/../../engine/scripts/test-loopback.sh
limit=${SESSION_TEST_LIMIT:-8}
port=${SESSION_TEST_PORT:-}
if [[ -z $port ]]; then
  # The first base port whose 22 ports (the engine's span) nothing listens on
  for port in 49189 49489 49789 50089 50389; do
    ss -Hltun | awk '{print $5}' | grep -qE ":($(seq -s '|' "$port" $((port + 21))))\$" || break
  done
fi
hold=${HOLD:-4}
mcc=${PYRO_MCC:-$here/../../tv/app/src/main/jni/moonlight-core/moonlight-common-c}
[[ -x $bin ]] || { echo "no engine binary at $bin" >&2; exit 1; }
[[ -d $mcc/src ]] || { echo "no PyroWave moonlight-common-c at $mcc (PYRO_MCC)" >&2; exit 1; }
[[ $limit =~ ^[0-9]+$ ]] && ((limit >= 1 && limit < 10)) || { echo "SESSION_TEST_LIMIT must be 1-9 s (the deadline fires at 10)" >&2; exit 2; }
command -v dbus-run-session > /dev/null || { echo "no dbus-run-session (package dbus)" >&2; exit 1; }
command -v sway > /dev/null || { echo "no sway (a headless Wayland display for the portal capture)" >&2; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
T=$(mktemp -d "$out/session-test.XXXXXX")
mkdir -p "$T/home" "$T/xdg" "$T/data" "$T/state" "$T/cache"
# The runtime folder holds sway's Wayland socket, whose path must stay under 108 bytes: a short
# folder in ~/.cache, linked as $T/run and removed at the end
R=$(mkdir -p "$HOME/.cache" && mktemp -d "$HOME/.cache/pvst.XXXXXX")
trap 'rm -rf "$R"' EXIT
chmod 700 "$R"
ln -s "$R" "$T/run"

cc -O1 -o "$T/portal-never-answers" "$here/portal-never-answers.c" $(pkg-config --cflags --libs gio-2.0) \
  || { echo "could not build the stand-in portal" >&2; exit 1; }
# pvclient with PyroWave (built once per worktree, in engine/work/loopback/build-pyro)
PYRO_MCC=$mcc "$loopback" build > /dev/null || { echo "could not build pvclient" >&2; exit 1; }

cat > "$T/engine.conf" <<EOF
# engine-session-stop-test.sh: portal capture, a portal that stops answering
capture = portal
pyrowave = enabled
system_tray = disabled
update_check_interval = 0
virtual_display_mode = disabled
min_log_level = debug
ping_timeout = 3000
port = $port
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $T/engine.log
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
EOF
printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"

cat > "$T/inner.sh" <<'EOF'
set -uo pipefail
T=$1 bin=$2 limit=$3 port=$4 hold=$5 loopback=$6 mcc=$7
export HOME=$T/home XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state \
  XDG_CACHE_HOME=$T/cache XDG_RUNTIME_DIR=$(readlink "$T/run")
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG WAYLAND_DISPLAY DISPLAY
ulimit -c 0
r() { echo "$1 $2" >> "$T/run.txt"; }
log() { cat "$T"/logs/*.log "$T/engine.log" "$T/engine.out" 2> /dev/null || true; }
# The portal capture needs a Wayland display with EGL: a headless sway in the private runtime
# folder (no output of this PC is touched)
: > "$T/sway.conf"
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=1 sway -c "$T/sway.conf" > "$T/sway.log" 2>&1 &
sway=$!
for ((i = 0; i < 100; i++)); do [[ -S $T/run/wayland-1 ]] && break; kill -0 "$sway" 2> /dev/null || break; sleep 0.1; done
[[ -S $T/run/wayland-1 ]] && r wayland ok || { r wayland fail; exit 0; }
export WAYLAND_DISPLAY=wayland-1
touch "$T/grant"
PORTAL_GRANT_WHILE=$T/grant "$T/portal-never-answers" > "$T/portal.log" 2>&1 &
portal=$!
for ((i = 0; i < 100; i++)); do grep -q '^owns ' "$T/portal.log" && break; kill -0 "$portal" 2> /dev/null || break; sleep 0.1; done
grep -q '^owns ' "$T/portal.log" && r portal ok || { r portal fail; exit 0; }
# A saved restore token in the engine's appdata: without one, patch 0231 asks for permission in
# the background and leaves portal capture off until a restart, so the session would capture with
# wlgrab and never wait on the portal. The stand-in ignores its value.
mkdir -p "$XDG_CONFIG_HOME/pyrovision/engine"
printf 'stand-in\n' > "$XDG_CONFIG_HOME/pyrovision/engine/portal_token"
"$bin" "$T/engine.conf" > "$T/engine.out" 2>&1 &
engine=$!
# Up to 120 s for the start-up probe (the granted display list; no PipeWire, so no encoder but PyroWave) and the API key
for ((i = 0; i < 1200; i++)); do
  ctl=$(find "$T" -name pyrovision-control.json 2> /dev/null | head -n 1)
  [[ -n $ctl ]] && log | grep -aq 'Failed to probe encoders during startup\|PyroWave clients can still stream\|Found PyroWave encoder' && break
  kill -0 "$engine" 2> /dev/null || break
  sleep 0.1
done
[[ -n ${ctl:-} && $ctl != "$T/pyrovision-control.json" ]] && ln -sf "$ctl" "$T/pyrovision-control.json"
log | grep -aq 'Found PyroWave encoder' && r pyrowave ok || r pyrowave fail
export PYRO_TEST_DIR=$T PYRO_TEST_PORT=$port PYRO_MCC=$mcc PYRO_CODEC_MASK=0x10000
for ((i = 0; i < 30; i++)); do
  "$loopback" register > "$T/register.log" 2>&1 && grep -q 'stream it with' "$T/register.log" && break
  kill -0 "$engine" 2> /dev/null || break
  sleep 1
done
grep -q 'stream it with' "$T/register.log" && r registered ok || { r registered fail; kill -TERM "$engine"; wait "$engine"; kill -TERM "$portal"; exit 0; }
# The launch (its encoder probe still gets the granted portal), then from here on the portal never
# answers: the session's capture waits on it. pvclient streams for HOLD s and is killed, as a TV
# that gives up; the engine ends the session at its ping timeout (3 s here)
L=$(dirname "$loopback")/../work/loopback
args=$(python3 -I "$(dirname "$loopback")/loopback/pv_launch.py" "$L/onepair" Desktop 2> "$T/launch.log")
[[ -n $args ]] && r launch ok || r launch fail
rm -f "$T/grant"
read -r rikey rikeyid url appversion modes <<< "$args"
"$L/build-pyro/pvclient" 127.0.0.1 "$appversion" "$url" "$rikey" "$rikeyid" 0x10000 3600 "$modes" > "$T/client.log" 2>&1 &
client=$!
sleep "$hold"
kill -0 "$client" 2> /dev/null && r client ok || r client "gone before $hold s"
kill -KILL "$client" 2> /dev/null
wait "$client" 2> /dev/null
grep -q '(never answered)' "$T/portal.log" && r capture-waited ok || r capture-waited fail
left=$(date +%s%N)
# The session must end (its join returns) within the limit, with the engine still running
for ((i = 0; i < limit * 10; i++)); do
  log | grep -aq 'Session ended' && break
  kill -0 "$engine" 2> /dev/null || break
  sleep 0.1
done
if log | grep -aq 'Session ended'; then
  r session-ended "$((($(date +%s%N) - left) / 1000000)) ms"
else
  r session-ended "not within ${limit} s"
fi
# Past the 10 s deadline of a join that began at the ping timeout (3 s after the kill): the engine
# must still be running
sleep 6
kill -0 "$engine" 2> /dev/null && r alive ok || r alive fail
kill -TERM "$engine" 2> /dev/null
start=$(date +%s%N)
for ((i = 0; i < 80; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
if kill -0 "$engine" 2> /dev/null; then
  r stopped "running after 8 s"
  kill -KILL "$engine" 2> /dev/null
  wait "$engine"
  r status "SIGKILL by the test"
else
  wait "$engine"
  rc=$?
  r stopped "$((($(date +%s%N) - start) / 1000000)) ms"
  r status "$rc"
fi
kill -TERM "$portal" "$sway" 2> /dev/null
wait "$portal" "$sway" 2> /dev/null
exit 0
EOF

echo "Engine: $("$bin" --version 2>&1 | head -n 1), state in $T"
dbus-run-session -- bash "$T/inner.sh" "$T" "$bin" "$limit" "$port" "$hold" "$loopback" "$mcc" || true
cat "$T"/logs/*.log "$T/engine.log" 2> /dev/null > "$out/engine.log" || true
for f in engine.out portal.log client.log register.log launch.log sway.log; do [[ -f $T/$f ]] && cp "$T/$f" "$out/$f"; done
touch "$T/run.txt"
val() { sed -n "s/^$1 //p" "$T/run.txt" | head -n 1; }

failed=0
results=$out/checks.txt
: > "$results"
check() { echo "$1 $2" >> "$results"; [[ $1 == ok ]] || { echo "FAIL $2: $3"; failed=1; }; }
for name in wayland portal pyrowave registered launch client capture-waited alive; do
  [[ $(val $name) == ok ]] && check ok $name || check fail $name "$(val $name) (see $out)"
done
[[ $(val session-ended) == *' ms' ]] && check ok session-ended || check fail session-ended "$(val session-ended)"
if grep -aq 'Hang detected' "$out/engine.log" "$out/engine.out" 2> /dev/null; then
  check fail no-hang "the session's join deadline fired (engine.log)"
else
  check ok no-hang
fi
status=$(val status)
echo "session ended after the client left: $(val session-ended); SIGTERM: $(val stopped), exit status $status"
[[ $status == 0 ]] && check ok clean-exit || check fail clean-exit "exit status ${status:-none} after SIGTERM (want 0; >128 is a signal)"
cat "$results"
exit "$failed"
