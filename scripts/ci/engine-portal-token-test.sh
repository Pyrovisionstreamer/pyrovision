#!/bin/bash
# The portal capture's saved restore token (patch 0235), end to end on a stand-in portal that
# stores tokens like xdg-desktop-portal 1.20.3 (scripts/ci/portal-token-store.c, built here with
# the image's GLib): a request naming the token deletes it from the store; only a Start that
# succeeds stores it again. Each case runs the engine (capture = portal) on a private session bus
# (dbus-run-session) with its own state folder:
#   restore    valid token: Start answers at once, no dialog, the token stays stored
#   stop       SIGTERM while the portal restores (its Start answers after 1.5 s): the engine exits
#              0 within STOP_TEST_LIMIT, the portal stored the token again, and a second engine
#              restores it without a dialog
#   stale      the engine's token is not the portal's: the start-up probe's dialog goes unanswered
#              for its 10 s, then the engine asks in the background (one more dialog, answered),
#              keeps the old token file until the new token comes, saves it and restarts; the
#              restarted engine restores it without a dialog
#   layout     the portal gives no stream for the saved token (monitors gone, Sunshine #6112): one
#              dialog, new token saved, restart, restored without a dialog
#   locked     (patch 0240) valid token, engine started under GNOME's lock screen (the stand-in
#              refuses RemoteDesktop sessions for 5 s): no ScreenCast-only session, token kept;
#              after the unlock it restores without a dialog, restarts and restores again; at most
#              three refusals while locked (the request waits for the unlock, it does not poll)
#   locked-new (patch 0240) no token, started while locked (4 s): no ScreenCast-only session (its
#              token would not restore the RemoteDesktop session); after the unlock one dialog on
#              a RemoteDesktop session, and the restarted engine restores without one (a
#              ScreenCast-only grant's token brought a second dialog: P1.12 bug B2)
#   locked-refuse (patch 0240) locked-new with the lock screen also refusing ScreenCast sessions
#              (PORTAL_LOCKED_SCREENCAST=refuse, P1.12 bug B4): same checks
#   late-inhibit (patch 0240) locked-new with RemoteDesktop refused for 4 s after the unlock, past
#              the engine's 2 s wait (Shell lifting its inhibit late): the engine asks again a few
#              times instead of a ScreenCast-only session: same checks
#   inhibited  (patch 0244) valid token, RemoteDesktop refused for 4 s with no lock screen
#              (GetActive false: Shell lifting its inhibit late): the startup check starts the
#              background request, which retries and restores without a dialog; the engine
#              restarts and restores again (before 0244 capture stayed off until a manual restart)
#   rd-refused (patch 0240) no token, the portal refuses RemoteDesktop's SelectDevices (no lock
#              screen): no ScreenCast-only session (its token would not restore the RemoteDesktop
#              session the next start asks for), no dialog, no token, no restart
#   no-rd      (patch 0240) no token, portal without RemoteDesktop (as xdg-desktop-portal-wlr): one
#              dialog on a ScreenCast-only session; the restarted engine falls back the same way
#              and restores without one
#   engine-portal-token-test.sh <engine binary> <out dir> [case...]   (default: all eleven)
# Exit 1 on any failed check. <out dir>/<case>/ keeps engine.log, engine.out, portal.log;
# <out dir>/checks.txt has "ok <case>-<name>" or "fail <case>-<name>" per check. Run as the
# build user (the engine refuses root in a container). No display; core dumps off.
# STOP_TEST_LIMIT (default 8, under the watchdog's 10) bounds every stop. STOP_TEST_PORT is the
# engine's base port (default: a free base below the ephemeral range, per case; a runner's jobs
# share one network namespace, so a fixed base can clash, and an engine that cannot bind stops
# itself). Token values never reach a log: the stand-in prints a hash. threads-<run>.txt
# (engine-threads.sh) says what an engine that had to be killed was waiting on.
set -euo pipefail

(($# >= 2)) || { echo "usage: $0 <engine binary> <out dir> [restore|stop|stale|layout|locked|locked-new|locked-refuse|late-inhibit|inhibited|rd-refused|no-rd...]" >&2; exit 2; }
bin=$1 out=$2
shift 2
cases=("$@")
((${#cases[@]})) || cases=(restore stop stale layout locked locked-new locked-refuse late-inhibit inhibited rd-refused no-rd)
here=$(cd "$(dirname "$0")" && pwd)
limit=${STOP_TEST_LIMIT:-8}
fixed_port=${STOP_TEST_PORT:-}
[[ -z $fixed_port || $fixed_port =~ ^[0-9]+$ ]] || { echo "::error::STOP_TEST_PORT must be a number"; exit 2; }
# A base port whose span (HTTPS -5 to RTSP +21) is free on TCP and UDP (scripts/ci/free-port.py)
free_port() { python3 "$here/free-port.py"; }
[[ -x $bin ]] || { echo "::error::no engine binary at $bin"; exit 1; }
[[ $limit =~ ^[0-9]+$ ]] && ((limit >= 1 && limit < 10)) || { echo "::error::STOP_TEST_LIMIT must be 1-9 s (the watchdog fires at 10)"; exit 2; }
command -v dbus-run-session > /dev/null || { echo "::error::no dbus-run-session (package dbus)"; exit 1; }

out=$(mkdir -p "$out" && cd "$out" && pwd)
work=$(mktemp -d "$out/token-test.XXXXXX")
cc -O1 -o "$work/portal-token-store" "$here/portal-token-store.c" $(pkg-config --cflags --libs gio-2.0) \
  || { echo "::error::could not build the stand-in portal"; exit 1; }

# inner.sh: one engine run on the private bus, steps per case; writes "<name> <value>" lines to
# $T/run.txt.
cat > "$work/inner.sh" <<'EOF'
set -uo pipefail
T=$1 bin=$2 limit=$3 case=$4 portal_bin=$5 here=$6
export HOME=$T/home XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state \
  XDG_CACHE_HOME=$T/cache XDG_RUNTIME_DIR=$T/run PORTAL_STORE=$T/store.txt
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG WAYLAND_DISPLAY DISPLAY
ulimit -c 0
r() { echo "$1 $2" >> "$T/run.txt"; }
# Waits up to $2 tenths of a second for a regex in a file; 0 when found
wait_for() { local i; for ((i = 0; i < $2; i++)); do grep -qE "$1" "$3" 2> /dev/null && return 0; sleep 0.1; done; return 1; }
# The token file the engine reads: the first one under the state folders
token_file() { find "$T/xdg" "$T/home" -name portal_token -type f 2> /dev/null | head -n 1; }
token_sum() { local f; f=$(token_file); [[ -n $f ]] && sha256sum < "$f" | cut -c1-12 || echo none; }

start_portal() { # [env assignments...]
  env "$@" "$portal_bin" >> "$T/portal.log" 2>&1 &
  portal=$!
  wait_for '^[0-9]+ owns ' 100 "$T/portal.log" || { r portal fail; return 1; }
  r portal ok
}
start_engine() { # <tag>
  echo "=== engine $1" >> "$T/portal.log"
  "$bin" "$T/engine.conf" >> "$T/engine.out" 2>&1 &
  engine=$!
}
stop_engine() { # <tag>: SIGTERM, then status and time
  local start i rc
  kill -0 "$engine" 2> /dev/null && r "$1-running" ok || r "$1-running" fail
  kill -TERM "$engine" 2> /dev/null
  start=$(date +%s%N)
  for ((i = 0; i < limit * 10; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.1; done
  if kill -0 "$engine" 2> /dev/null; then
    r "$1-stopped" "running after ${limit} s"
    bash "$here/engine-threads.sh" "$engine" "$T/threads-$1.txt"
    kill -KILL "$engine" 2> /dev/null
    wait "$engine"
    r "$1-status" "SIGKILL by the test"
  else
    wait "$engine"
    rc=$?
    r "$1-stopped" "$((($(date +%s%N) - start) / 1000000)) ms"
    r "$1-status" "$rc"
  fi
}
# Lines of the portal log from the last "=== engine <tag>" marker on
since() { awk -v tag="=== engine $1" '$0 == tag {keep = 1; next} /^=== engine / {keep = 0} keep' "$T/portal.log"; }
count() { since "$1" | grep -cE "$2" || true; }

case $case in
  restore)
    start_portal || exit 0
    start_engine run1
    wait_for 'answer Start' 900 "$T/portal.log" && r answered ok || r answered fail
    sleep 2
    r dialogs "$(count run1 'dialog shown')"
    r restores "$(count run1 'restore Start')"
    r store "$(grep -c 'store set .*restored token kept' "$T/portal.log")"
    stop_engine run1
    ;;
  stop)
    start_portal PORTAL_RESTORE_MS=1500 || exit 0
    start_engine run1
    # The stop lands while the portal restores (its Start answers 1.5 s after the call)
    if wait_for 'restore Start' 900 "$T/portal.log"; then r in-start ok; else r in-start fail; fi
    stop_engine run1
    r stored-again "$(count run1 'store set .*restored token kept')"
    r closed "$(count run1 'closed Start')"
    kill -TERM "$portal" 2> /dev/null; wait "$portal" 2> /dev/null
    # The next start, on a portal that restores at once
    start_portal || exit 0
    start_engine run2
    wait_for 'answer Start' 900 "$T/portal.log" && r answered ok || r answered fail
    sleep 2
    r dialogs "$(count run2 'dialog shown')"
    r restores "$(count run2 'restore Start')"
    stop_engine run2
    ;;
  stale|layout)
    if [[ $case == stale ]]; then
      # The probe's dialog stays up past its 10 s, the background request's is answered at 12 s
      start_portal PORTAL_DIALOG_MS=12000 || exit 0
    else
      # Answered at 8 s, as the stale case's at 12 s: an engine started for the first time that
      # restarts before it saved its pairing state (here at about 2 s) refuses to start again
      # ("No valid pairing snapshot"), which is not what this case tests
      start_portal PORTAL_DIALOG_MS=8000 "PORTAL_NO_STREAMS_FOR=$(cat "$T/store.txt")" || exit 0
    fi
    before=$(token_sum)
    start_engine run1
    # The background request's dialog: the old token file must still be there
    want=$([[ $case == stale ]] && echo 2 || echo 1)
    for ((i = 0; i < 900; i++)); do (($(count run1 'dialog shown') >= want)) && break; sleep 0.1; done
    r asked "$(count run1 'dialog shown')"
    [[ $(token_sum) == "$before" ]] && r kept ok || r kept "$(token_sum) (was $before)"
    # Saved and restarted: the restarted engine's probe restores the new token
    wait_for 'new token from the dialog' 300 "$T/portal.log" && r new-token ok || r new-token fail
    for ((i = 0; i < 600; i++)); do (($(count run1 'restore Start') >= ($([[ $case == layout ]] && echo 2 || echo 1)))) && break; sleep 0.1; done
    sleep 2
    r dialogs "$(count run1 'dialog shown')"
    r restores "$(count run1 'restore Start')"
    r closed "$(count run1 'closed Start')"
    r saved "$(grep -c 'store set .*new token from the dialog' "$T/portal.log")"
    [[ $(token_sum) != "$before" && $(token_sum) == "$(sha256sum < "$T/store.txt" | cut -c1-12)" ]] && r file-new ok || r file-new fail
    stop_engine run1
    ;;
  locked|locked-new|locked-refuse|late-inhibit|inhibited)
    if [[ $case == locked ]]; then
      start_portal PORTAL_LOCKED_MS=5000 PORTAL_DIALOG_MS=2000 || exit 0
    elif [[ $case == locked-refuse ]]; then
      start_portal PORTAL_LOCKED_MS=4000 PORTAL_DIALOG_MS=2000 PORTAL_LOCKED_SCREENCAST=refuse || exit 0
    elif [[ $case == late-inhibit ]]; then
      start_portal PORTAL_LOCKED_MS=4000 PORTAL_INHIBITED_MS=8000 PORTAL_DIALOG_MS=2000 || exit 0
    elif [[ $case == inhibited ]]; then
      start_portal PORTAL_INHIBITED_MS=4000 PORTAL_DIALOG_MS=2000 || exit 0
    else
      start_portal PORTAL_LOCKED_MS=4000 PORTAL_DIALOG_MS=2000 || exit 0
    fi
    before=$(token_sum)
    start_engine run1
    # The restarted engine's probe restores the token: two restores (locked, inhibited: the
    # background request's and the restart's) or one (locked-new: the restart's)
    want=$([[ $case =~ ^(locked|inhibited)$ ]] && echo 2 || echo 1)
    for ((i = 0; i < 900; i++)); do (($(count run1 'restore Start') >= want)) && break; sleep 0.1; done
    sleep 2
    r refused "$(count run1 'locked: remote-desktop CreateSession refused')"
    r inhibited "$(count run1 'inhibited: remote-desktop CreateSession refused')"
    r screencast "$(count run1 'call org.freedesktop.portal.ScreenCast.CreateSession')"
    r other-type "$(count run1 'other session type')"
    r dialogs "$(count run1 'dialog shown')"
    r rd-dialogs "$(count run1 'dialog shown .*remote-desktop')"
    r restores "$(count run1 'restore Start')"
    r restarted "$(grep -c 'restarting to capture with it' "$T/engine.out" 2> /dev/null || true)"
    r kind "$(cat "$T/store.txt.kind" 2> /dev/null || echo remote-desktop)"
    if [[ $case =~ ^(locked|inhibited)$ ]]; then
      [[ $(token_sum) == "$before" ]] && r file-kept ok || r file-kept "$(token_sum) (was $before)"
    else
      [[ $(token_sum) != none && $(token_sum) == "$(sha256sum < "$T/store.txt" | cut -c1-12)" ]] && r file-new ok || r file-new fail
    fi
    stop_engine run1
    ;;
  rd-refused)
    start_portal PORTAL_REFUSE_SELECT_DEVICES=1 PORTAL_DIALOG_MS=2000 || exit 0
    start_engine run1
    # The background request ends without a grant; then 3 s more for any ScreenCast session
    wait_for 'Portal permission was not granted' 300 "$T/engine.out" && r ended ok || r ended fail
    sleep 3
    r refused "$(count run1 'refused: SelectDevices answered 2')"
    r screencast "$(count run1 'call org.freedesktop.portal.ScreenCast.CreateSession')"
    r dialogs "$(count run1 'dialog shown')"
    r restarted "$(grep -c 'restarting to capture with it' "$T/engine.out" 2> /dev/null || true)"
    r token "$(token_sum)"
    stop_engine run1
    ;;
  no-rd)
    # Answered at 6 s: the first start saves its pairing state before the restart (see layout)
    start_portal PORTAL_NO_REMOTE_DESKTOP=1 PORTAL_DIALOG_MS=6000 || exit 0
    start_engine run1
    for ((i = 0; i < 900; i++)); do (($(count run1 'restore Start') >= 1)) && break; sleep 0.1; done
    sleep 2
    # The bus answers a call to the missing interface before the stand-in sees it: the engine's line
    r rd-calls "$(grep -c 'Could not create RemoteDesktop session' "$T/engine.out" 2> /dev/null || true)"
    r dialogs "$(count run1 'dialog shown')"
    r sc-dialogs "$(count run1 'dialog shown .*screencast')"
    r other-type "$(count run1 'other session type')"
    r restores "$(count run1 'restore Start')"
    r restarted "$(grep -c 'restarting to capture with it' "$T/engine.out" 2> /dev/null || true)"
    r kind "$(cat "$T/store.txt.kind" 2> /dev/null || echo remote-desktop)"
    [[ $(token_sum) != none && $(token_sum) == "$(sha256sum < "$T/store.txt" | cut -c1-12)" ]] && r file-new ok || r file-new fail
    stop_engine run1
    ;;
esac
kill -TERM "$portal" 2> /dev/null
wait "$portal" 2> /dev/null
exit 0
EOF

results=$out/checks.txt
: > "$results"
failed=0
check() { echo "$1 $2" >> "$results"; [[ $1 == ok ]] || { echo "::error::$2: $3"; failed=1; }; }
echo "Engine: $("$bin" --version 2>&1 | head -n 1), state in $work"

for c in "${cases[@]}"; do
  [[ $c =~ ^(restore|stop|stale|layout|locked|locked-new|locked-refuse|late-inhibit|inhibited|rd-refused|no-rd)$ ]] || { echo "::error::unknown case $c"; exit 2; }
  T=$work/$c
  port=$fixed_port
  [[ -n $port ]] || port=$(free_port) || { echo "::error::no free base port for the engine"; exit 1; }
  mkdir -p "$T/home" "$T/xdg/pyrovision/engine" "$T/data" "$T/state" "$T/cache" "$T/run"
  chmod 700 "$T/run"
  cat > "$T/engine.conf" <<CONF
# engine-portal-token-test.sh ($c): portal capture on a stand-in portal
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
CONF
  printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"
  # The portal holds a token from an earlier run; the engine holds it too, or (stale) another one
  token=$(cat /proc/sys/kernel/random/uuid)
  printf '%s' "$token" > "$T/store.txt"
  if [[ $c == stale ]]; then
    printf '%s' "$(cat /proc/sys/kernel/random/uuid)" > "$T/xdg/pyrovision/engine/portal_token"
  elif [[ $c =~ ^(locked-new|locked-refuse|late-inhibit|rd-refused|no-rd)$ ]]; then
    # A first start: neither the engine nor the portal holds a token
    : > "$T/store.txt"
  else
    printf '%s' "$token" > "$T/xdg/pyrovision/engine/portal_token"
  fi
  timeout 240 dbus-run-session -- bash "$work/inner.sh" "$T" "$bin" "$limit" "$c" "$work/portal-token-store" "$here" || true
  mkdir -p "$out/$c"
  log=$(ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1) || true
  [[ -n $log && -f $log ]] || log=$T/engine.log
  [[ -f $log ]] && cp "$log" "$out/$c/engine.log"
  for f in engine.out portal.log run.txt threads-run1.txt threads-run2.txt; do [[ -f $T/$f ]] && cp "$T/$f" "$out/$c/$f"; done
  touch "$T/run.txt"
  val() { sed -n "s/^$1 //p" "$T/run.txt" | head -n 1; }
  ok_is() { [[ $(val "$2") == "$3" ]] && check ok "$c-$1" || check fail "$c-$1" "$4 (got '$(val "$2")'; $out/$c/)"; }
  # The engine stops itself (status 0) when it cannot bind a port: say so in a failure
  bind_clash() {
    grep -qa 'Address already in use' "$out/$c/engine.out" "$out/$c/engine.log" 2> /dev/null \
      && echo "; the engine could not bind base port $port: Address already in use (another job's engine?)"
  }
  stopped_ok() { # <tag>
    local status stopped
    # Still running when SIGTERM came: an engine that had stopped by itself proves nothing
    ok_is "$1-running" "$1-running" ok "the engine had already exited before SIGTERM$(bind_clash)"
    status=$(val "$1-status") stopped=$(val "$1-stopped")
    [[ $status == 0 && $stopped == *' ms' ]] && check ok "$c-$1-stop" \
      || check fail "$c-$1-stop" "SIGTERM: status '${status:-none}', stopped '${stopped:-?}' (want 0 within ${limit} s)"
    if grep -qa 'yet Pyrovision Engine is still running: forcing shutdown' "$out/$c/engine.out" "$out/$c/engine.log" 2> /dev/null; then
      check fail "$c-$1-no-watchdog" "the shutdown watchdog fired"
    else
      check ok "$c-$1-no-watchdog"
    fi
  }
  ok_is portal portal ok "the stand-in portal did not own its name"
  case $c in
    restore)
      ok_is answered answered ok "the portal never answered a Start"
      ok_is no-dialog dialogs 0 "a valid token brought the dialog"
      ok_is restored restores 1 "want one restore"
      ok_is still-stored store 1 "the portal did not store the token again"
      stopped_ok run1
      ;;
    stop)
      ok_is in-start in-start ok "the engine never reached the restore's Start"
      stopped_ok run1
      ok_is stored-again stored-again 1 "the stop dropped the restore: the portal lost the token"
      ok_is not-dropped closed 0 "the engine closed the restore's Start"
      ok_is next-answered answered ok "the next engine got no answer"
      ok_is next-no-dialog dialogs 0 "the next start showed the dialog"
      ok_is next-restored restores 1 "want one restore on the next start"
      stopped_ok run2
      ;;
    stale|layout)
      want=$([[ $c == stale ]] && echo 2 || echo 1)
      ok_is asked asked "$want" "want $want dialog(s) before the answer"
      ok_is file-kept kept ok "the old token file changed before the portal gave a new token"
      ok_is new-token new-token ok "no dialog was answered"
      ok_is dialogs dialogs "$want" "want $want dialog(s) in all"
      ok_is saved saved 1 "want one new token"
      ok_is file-new file-new ok "the engine's token file does not hold the portal's new token"
      # stale: the restarted engine restores; layout: the first probe's restore, then the restart's
      ok_is restored-after-restart restores "$([[ $c == stale ]] && echo 1 || echo 2)" "the restarted engine did not restore the new token"
      [[ $c == stale ]] && ok_is probe-dialog-closed closed 1 "the probe's dialog was not taken down"
      stopped_ok run1
      ;;
    inhibited)
      [[ $(val inhibited) =~ ^[1-9][0-9]*$ ]] && check ok "$c-refused" \
        || check fail "$c-refused" "the stand-in never refused a RemoteDesktop session (got '$(val inhibited)'; $out/$c/)"
      ok_is never-locked refused 0 "the stand-in refused a session for a lock it should not have"
      ok_is no-screencast screencast 0 "the engine asked for a ScreenCast-only session"
      ok_is no-other-type other-type 0 "a token was named in a session of the other type"
      ok_is no-dialog dialogs 0 "a valid token brought the dialog"
      ok_is restored-after-restart restores 2 "want the token restored by the background request and after the restart"
      ok_is restarted restarted 1 "want one restart once the permission was there"
      ok_is kind kind remote-desktop "the portal stored the token for a ScreenCast-only session"
      ok_is file-kept file-kept ok "the token file changed"
      stopped_ok run1
      ;;
    locked|locked-new|locked-refuse|late-inhibit)
      if [[ $c == late-inhibit ]]; then
        [[ $(val inhibited) =~ ^[1-9][0-9]*$ ]] && check ok "$c-refused-after-unlock" \
          || check fail "$c-refused-after-unlock" "the stand-in never refused a session after the unlock (got '$(val inhibited)'; $out/$c/)"
      fi
      [[ $(val refused) =~ ^[1-9][0-9]*$ ]] && check ok "$c-refused-while-locked" \
        || check fail "$c-refused-while-locked" "the stand-in never refused a session for the lock (got '$(val refused)'; $out/$c/)"
      ok_is no-screencast screencast 0 "the engine asked for a ScreenCast-only session while locked"
      ok_is no-other-type other-type 0 "a token was named in a session of the other type"
      ok_is restored-after-restart restores "$([[ $c == locked ]] && echo 2 || echo 1)" "want the token restored after the unlock and after the restart"
      ok_is restarted restarted 1 "want one restart once the permission was there"
      ok_is kind kind remote-desktop "the portal stored the token for a ScreenCast-only session"
      if [[ $c == locked ]]; then
        # Three asks are refused at once (the startup's two and the background request's first);
        # then the request waits for the shield to drop. A fourth refusal in the 5 s lock means
        # it polled the portal (every ~2 s) instead of waiting.
        [[ $(val refused) =~ ^[0-9]+$ ]] && (($(val refused) <= 3)) && check ok "$c-waited-for-unlock" \
          || check fail "$c-waited-for-unlock" "want at most 3 refused sessions while locked, got '$(val refused)': the request asked again instead of waiting ($out/$c/)"
        ok_is no-dialog dialogs 0 "a valid token brought the dialog after the unlock"
        ok_is file-kept file-kept ok "the token file changed"
      else
        ok_is one-dialog dialogs 1 "want one dialog in all"
        ok_is dialog-remote-desktop rd-dialogs 1 "want the dialog on a RemoteDesktop session"
        ok_is file-new file-new ok "the engine's token file does not hold the portal's new token"
      fi
      stopped_ok run1
      ;;
    rd-refused)
      ok_is ended ended ok "the background request did not end as not granted"
      [[ $(val refused) =~ ^[1-9][0-9]*$ ]] && check ok "$c-refused" \
        || check fail "$c-refused" "the stand-in never refused SelectDevices (got '$(val refused)'; $out/$c/)"
      ok_is no-screencast screencast 0 "the engine asked for a ScreenCast-only session on a portal that has RemoteDesktop"
      ok_is no-dialog dialogs 0 "a dialog was shown"
      ok_is no-restart restarted 0 "the engine restarted without a permission"
      ok_is no-token token none "the engine saved a token"
      stopped_ok run1
      ;;
    no-rd)
      [[ $(val rd-calls) =~ ^[1-9][0-9]*$ ]] && check ok "$c-asked-remote-desktop" \
        || check fail "$c-asked-remote-desktop" "the engine never got the missing RemoteDesktop's error (got '$(val rd-calls)'; $out/$c/)"
      ok_is one-dialog dialogs 1 "want one dialog in all"
      ok_is dialog-screencast sc-dialogs 1 "want the dialog on a ScreenCast-only session"
      ok_is no-other-type other-type 0 "a token was named in a session of the other type"
      ok_is restored-after-restart restores 1 "the restarted engine did not restore the ScreenCast token"
      ok_is restarted restarted 1 "want one restart once the permission was there"
      ok_is kind kind screencast "the portal stored the token for another session type"
      ok_is file-new file-new ok "the engine's token file does not hold the portal's new token"
      stopped_ok run1
      ;;
  esac
  # A failed case's logs in the job log too (artifacts need a browser sign-in): the stand-in's
  # lines (token hashes only) and the engine's portal lines
  if grep -q "^fail $c-" "$results"; then
    clash=$(bind_clash) && echo "::error::$c:${clash#;}"
    echo "::group::$c: portal.log and the engine's portal lines"
    tail -n 60 "$out/$c/portal.log" 2> /dev/null
    grep -ahE '\[portalgrab\]|Fatal|restart' "$out/$c/engine.log" 2> /dev/null | grep -av "config: '" | tail -n 60
    echo "::endgroup::"
  fi
done
cat "$results"
exit "$failed"
