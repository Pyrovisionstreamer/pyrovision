#!/bin/bash
# The engine package on a headless KDE or GNOME session in a debian:13 or fedora:45 container
# (linux-packages.yml's desktop jobs; GNOME/KDE plan task P0.3). No display, no login: the
# compositor's virtual output, a private session bus (dbus-run-session) and PipeWire.
#
#   desktop-capture.sh install <debian|fedora> <kde|gnome> <packages dir>
#       as root: the desktop's packages (kde: also Mesa and pvclient's build tools), and the
#       engine package from <packages dir> (the deb or rpm job's artifact; never the previous/ one)
#   desktop-capture.sh run <kde|gnome> <out dir>
#       as root: makes the user pvci and runs the session as that user (the engine refuses root)
#   desktop-capture.sh classify <out dir>
#       the KDE frames verdict from the files stream() leaves (status.txt, engine-session.log,
#       compositor-session.log, pvclient.log): "pass", the KNOWN line below, or "fail: <reason>"
#       (exit 1); scripts/ci/test-desktop-capture.py feeds it recorded logs
#
# debian-testing: Debian testing (forky) with the deb built on trixie. Forky no longer has
#   libminiupnpc18, which the trixie deb depends on (forky has libminiupnpc21; job 9312 failed
#   without it), so the install adds trixie's archive at pin priority 1: apt takes from it only
#   what forky lacks. The step prints the engine package's Depends and those that only trixie has.
# KWIN_KNOWN_SEGV=6.3.6 (desktop-kde-deb only): KWin 6.3.6's virtual backend on NVIDIA dies by
#   SIGSEGV once the DMA-BUF screencast streams (CI only; ASSUMED not on a real DRM desktop, plan
#   task P2.2 checks real hardware). With it, fewer than FRAMES frames still pass, as KNOWN, when
#   all of these hold: kwin_wayland is 6.3.6; after the launch (the engine and compositor logs are
#   both cut there) the engine created the NVENC H.264 encoder on its native CUDA backend and made
#   the KWin stream; KWin reached "streaming"; pvclient connected; then KWin exited by SIGSEGV
#   while the engine kept running. Anything else fails.
#
# kde: needs a GPU's render node in /dev/dri. KWin streams only with OpenGL compositing (kwin
#   6.3.6 plugins/screencast/screencaststream.cpp:372-376, 6.8.3 screencastmanager.cpp:43-56),
#   and its virtual backend has OpenGL only on a DRM device (backends/virtual/virtual_backend.cpp:
#   76-81); and the engine has hardware encoders only (patch 0196). kwin_wayland --virtual at
#   1920x1080, a moving client on it (weston-simple-shm), the engine with capture = kwin and no
#   encoder line (it probes, as the shipped config), then pvclient (engine/scripts/loopback)
#   streams Desktop for STREAM_SECS (default 10) and must get at least FRAMES frames (default 60).
#   Before that, the capture choice (plan task P1.2, patch 0230): the engine starts with no
#   capture line, then with capture = wlr (an old setting KWin lacks), and must pick kwin both
#   times without a portal session: the stub portal below runs on this bus too, and dbus-monitor
#   records every portal ScreenCast or RemoteDesktop call (portal-monitor.log); neither may see a
#   CreateSession.
#   No KWIN_WAYLAND_NO_PERMISSION_CHECKS: on KWin 6.3 the engine must pass KWin's permission check
#   as a packaged install would (today: the file it writes itself, kwingrab.cpp). KWin 6.3 finds
#   that file through ksycoca, which indexes no application without an XDG applications menu;
#   Plasma ships one (plasma-applications.menu), this bare session gets a minimal one.
# gnome: mutter --headless --virtual-monitor 1920x1080, scripts/ci/stub-portal.py as
#   org.freedesktop.portal.Desktop (takes CreateSession, never answers), the engine with
#   capture = portal. Passes when the engine's ports listen within PORTS_SECS (default 10) while
#   the portal never answers. Today the engine waits for the portal before it opens them, so
#   this fails until plan task P1.4 (Sunshine #6044); EXPECT_FAIL=1 turns that failure into a
#   pass and a pass into a failure, so the job notices when P1.4 lands.
#
# The engine is a test instance: its own HOME, XDG_* and config under <out dir>, and base port
# DESKTOP_PORT (base - 5 to base + 21). Unset: one of 16 slots from 49189 (49184 to 49660, clear
# of the test instance's 48984 to 49010, which engine.yml's x11-smoke uses on the GPU runner),
# seeded by the run id and job name; it moves on while any port of its range listens, as jobs
# share a runner's network namespace. Port checks count only the engine's own sockets.
# Leaves in <out dir>: checks.txt ("ok|fail <name>" per check), result.txt (frames=N, or
# ports=open|closed), and the logs (engine.log, compositor.log, pvclient.log, portal.log,
# pipewire.log). The API key is never printed.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
user=pvci

install_pkgs() {
  local distro=$1 desktop=$2 pkgs=$3 f extra
  shopt -s nullglob
  case $distro:$desktop in
    debian:kde | debian-testing:kde) extra="kwin-wayland kwin-common pipewire wireplumber cmake ninja-build gcc g++ libc6-dev libssl-dev
                   python3-gi gir1.2-glib-2.0 dbus-bin libgl1-mesa-dri libegl-mesa0 mesa-va-drivers mesa-vulkan-drivers";;
    debian:gnome) extra="mutter python3-gi gir1.2-glib-2.0";;
    fedora:kde) extra="kwin pipewire wireplumber cmake ninja-build gcc gcc-c++ openssl-devel
                  python3-gobject dbus-tools mesa-dri-drivers mesa-va-drivers mesa-vulkan-drivers";;
    fedora:gnome) extra="mutter python3-gobject";;
    *) echo "usage: $0 install <debian|debian-testing|fedora> <kde|gnome> <packages dir>" >&2; exit 2;;
  esac
  if [[ $distro == debian-testing ]]; then
    # Trixie at priority 1: never upgrades or replaces a forky package (apt_preferences(5),
    # 0 < P < 100). The image's keyring (debian.sources' Signed-By) holds trixie's keys too.
    local keyring
    keyring=$(sed -n 's/^Signed-By: //p' /etc/apt/sources.list.d/debian.sources | head -n 1)
    [[ -n $keyring ]] || { echo "::error::no Signed-By in /etc/apt/sources.list.d/debian.sources"; exit 1; }
    printf 'Types: deb\nURIs: http://deb.debian.org/debian\nSuites: trixie\nComponents: main\nSigned-By: %s\n' "$keyring" \
      > /etc/apt/sources.list.d/trixie.sources
    printf 'Package: *\nPin: release n=trixie\nPin-Priority: 1\n' > /etc/apt/preferences.d/trixie.pref
  fi
  case $distro in
    debian | debian-testing)
      apt-get update -qq
      f=("$pkgs"/pyrovision-engine_*.deb)
      ((${#f[@]} == 1)) || { echo "::error::expected one pyrovision-engine_*.deb in $pkgs, got ${#f[@]}"; exit 1; }
      # shellcheck disable=SC2086 # the package list splits on purpose
      DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
        weston dbus dbus-daemon python3 procps curl ca-certificates openssl $extra "$(realpath "${f[0]}")" > /dev/null
      dpkg-query -W pyrovision-engine kwin-wayland mutter pipewire wireplumber 2> /dev/null || true
      if [[ $distro == debian-testing ]]; then
        echo "pyrovision-engine Depends: $(dpkg-query -W -f '${Depends}' pyrovision-engine)"
        # An "a | b" group is trixie-only when forky has none of its options
        local group dep only= alts
        while IFS= read -r group; do
          alts=$(tr '|' '\n' <<< "$group" | sed 's/(.*//; s/:.*//' | tr -d ' ' | grep -v '^$') || continue
          for dep in $alts; do
            [[ $(apt-cache madison "$dep" 2> /dev/null) == *' forky/'* ]] && continue 2
          done
          only+=" ${alts//$'\n'/|}"
        done < <(dpkg-query -W -f '${Depends}' pyrovision-engine | tr ',' '\n')
        echo "From trixie (forky lacks them):${only:- none}"
      fi;;
    fedora)
      f=("$pkgs"/pyrovision-engine-[0-9]*.rpm)
      ((${#f[@]} == 1)) || { echo "::error::expected one pyrovision-engine-[0-9]*.rpm in $pkgs, got ${#f[@]}"; exit 1; }
      # shellcheck disable=SC2086
      dnf install -y -q weston-demo dbus-daemon python3 procps-ng util-linux shadow-utils curl openssl $extra "$(realpath "${f[0]}")" > /dev/null
      rpm -q pyrovision-engine kwin mutter pipewire wireplumber | grep -v 'not installed' || true;;
  esac
  # KWin ships with file capability cap_sys_nice=ep (realtime scheduling). Docker's default
  # bounding set lacks CAP_SYS_NICE and gitea/runner drops --cap-add, so exec fails ("Operation
  # not permitted", exit 126). Drop it in this throwaway container; KWin runs without realtime.
  [[ $desktop == kde ]] && python3 -I - /usr/bin/kwin_wayland << 'EOF'
import os, sys
if "security.capability" in os.listxattr(sys.argv[1]):
    os.removexattr(sys.argv[1], "security.capability")
    print(sys.argv[1] + ": file capability removed (this container has no CAP_SYS_NICE)")
EOF
  command -v weston-simple-shm > /dev/null || { echo "::error::no weston-simple-shm"; exit 1; }
}

pick_port() {
  # $DESKTOP_PORT, or the first slot (seeded by run id and job name) with no port of its
  # range listening
  [[ -n ${DESKTOP_PORT:-} ]] && { echo "$DESKTOP_PORT"; return; }
  local seed k base
  seed=$(printf '%s' "${GITHUB_RUN_ID:-local}-${GITHUB_JOB:-$$}" | cksum | cut -d' ' -f1)
  for ((k = 0; k < 16; k++)); do
    base=$((49189 + 30 * ((seed + k) % 16)))
    # shellcheck disable=SC2046
    listening --any $(seq $((base - 5)) $((base + 21))) || { echo "$base"; return; }
  done
  echo "::error::no free port range in 49184 to 49660" >&2
  exit 1
}

port_selftest() {
  # With another process listening: pick_port skips its slot, and only that pid sees it via --pid
  local first held lp rc=0
  first=$(pick_port)
  python3 -I -c 'import socket, sys, time
s = socket.socket(socket.AF_INET6); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("::", int(sys.argv[1]))); s.listen(); time.sleep(30)' "$first" & lp=$!
  for _ in $(seq 20); do listening "$first" && break; sleep 0.25; done
  held=$(pick_port)
  [[ $held != "$first" ]] || { echo "::error::port self-test: pick_port took the held slot $first"; rc=1; }
  listening --pid "$lp" "$first" || { echo "::error::port self-test: listening --pid misses its own socket"; rc=1; }
  ! listening --pid $$ "$first" || { echo "::error::port self-test: listening --pid counts another process's socket"; rc=1; }
  kill "$lp" 2> /dev/null; wait "$lp" 2> /dev/null || true
  ((rc == 0)) && echo "Port self-test: ok (slot $first held, picked $held)"
  return $rc
}

run_as_user() {
  local desktop=$1 out=$2
  id "$user" > /dev/null 2>&1 || useradd -m "$user"
  out=$(mkdir -p "$out" && cd "$out" && pwd)
  chown "$user" "$out"
  # pvclient's build and the client identity go to engine/work/loopback (test-loopback.sh)
  install -d -o "$user" "$repo/engine/work"
  # The user needs the render node's group, whatever its gid here
  local node
  for node in /dev/dri/renderD*; do
    [[ -e $node ]] || continue
    local gid
    gid=$(stat -c %g "$node")
    getent group "$gid" > /dev/null || groupadd -g "$gid" "pvdri$gid" 2> /dev/null || continue
    usermod -a -G "$gid" "$user"
  done
  [[ -n ${DESKTOP_PORT:-} ]] || port_selftest
  local port
  port=$(pick_port)
  runuser -u "$user" -- env -i PATH=/usr/local/bin:/usr/bin:/bin HOME="/home/$user" LANG=C.UTF-8 \
    FRAMES="${FRAMES:-60}" KWIN_KNOWN_SEGV="${KWIN_KNOWN_SEGV:-}" STREAM_SECS="${STREAM_SECS:-10}" PORTS_SECS="${PORTS_SECS:-10}" EXPECT_FAIL="${EXPECT_FAIL:-0}" \
    DESKTOP_PORT="$port" \
    dbus-run-session -- "$0" session "$desktop" "$out"
}

# --- below: inside dbus-run-session, as the user ---

T= out= pids=()
cleanup() {
  local p
  for p in "${pids[@]}"; do kill -TERM "$p" 2> /dev/null || true; done
  for p in "${pids[@]}"; do
    for _ in $(seq 20); do kill -0 "$p" 2> /dev/null || break; sleep 0.5; done
    kill -KILL "$p" 2> /dev/null || true
  done
  wait 2> /dev/null || true
  local log
  log=$(ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1) || true
  [[ -n $log ]] && cp "$log" "$out/engine.log"
  [[ -f $T/engine.out ]] && cp "$T/engine.out" "$out/engine.out"
  return 0
}

listening() {
  # listening [--pid PID] [--any] PORT...: every PORT (with --any: one of them) in LISTEN (tcp
  # or tcp6); with --pid, only sockets PID holds open, so another job's engine never counts
  python3 -I - "$@" << 'PY'
import os, sys
args = sys.argv[1:]
pid = anyof = None
while args and args[0].startswith("--"):
    if args[0] == "--pid":
        pid, args = args[1], args[2:]
    elif args[0] == "--any":
        anyof, args = True, args[1:]
    else:
        sys.exit(2)
want = {int(p) for p in args}
inodes = None
if pid is not None:
    inodes = set()
    try:
        for fd in os.listdir(f"/proc/{pid}/fd"):
            try:
                link = os.readlink(f"/proc/{pid}/fd/{fd}")
            except OSError:
                continue
            if link.startswith("socket:["):
                inodes.add(link[8:-1])
    except OSError:
        sys.exit(1)
seen = set()
for proto in ("tcp", "tcp6"):
    try:
        lines = open(f"/proc/net/{proto}").read().splitlines()[1:]
    except OSError:
        continue
    for line in lines:
        f = line.split()
        if f[3] == "0A" and (inodes is None or f[9] in inodes):
            seen.add(int(f[1].rsplit(":", 1)[1], 16))
sys.exit(0 if (want & seen if anyof else want <= seen) else 1)
PY
}

start_engine() {
  local capture=$1 capture_line="capture = $1"
  [[ -z $capture ]] && capture_line="# capture: none, the engine selects"
  # engine/scripts/test-instance.sh's config with this job's capture. No encoder line: the
  # engine probes (patch 0196: no software encoder). VA-API gets the first render node.
  local node adapter=
  for node in /dev/dri/renderD*; do [[ -e $node ]] && { adapter="adapter_name = $node"; break; }; done
  cat > "$T/engine.conf" << EOF
$capture_line
$adapter
pyrowave = disabled
system_tray = disabled
virtual_display_mode = disabled
update_check_interval = 0
origin_web_ui_allowed = pc
min_log_level = debug
port = $DESKTOP_PORT
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $T/engine.log
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
EOF
  printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"
  echo "Engine: $(/usr/bin/pyrovision-engine --version 2>&1 | head -n 1), capture = ${capture:-(no line)}"
  /usr/bin/pyrovision-engine "$T/engine.conf" > "$T/engine.out" 2>&1 &
  engine=$!
  pids+=("$engine")
}

check() { echo "$1 $2" >> "$out/checks.txt"; [[ $1 == ok ]] && echo "  ok    $2${3:+: $3}" || echo "::error::$2${3:+: $3}"; }

session() {
  local desktop=$1
  out=$2
  T=$out/state
  rm -rf "$T" && mkdir -p "$T"/{xdg,data,state,cache,run,logs}
  chmod 700 "$T/run"
  : > "$out/checks.txt"
  # One set of XDG folders for the session, so KWin sees the permission file the engine writes
  # into $XDG_DATA_HOME/applications
  export XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state XDG_CACHE_HOME=$T/cache \
    XDG_RUNTIME_DIR=$T/run XDG_SESSION_TYPE=wayland WAYLAND_DISPLAY=pv-wayland
  unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG DISPLAY
  trap cleanup EXIT
  # No core dumps to the runner host's handler (SIGTERM while waiting on the portal dumps
  # core: P1.4)
  ulimit -c 0
  echo "Desktop port base: $DESKTOP_PORT"

  local comp kwin_version=
  case $desktop in
    kde)
      export XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6
      # NVIDIA via CDI may mount its GBM backend under Debian's path only; Fedora's Mesa looks in
      # /usr/lib64/gbm. Use both that exist (ASSUMED: not yet seen on the GPU runner)
      local g gbm=
      for g in /usr/lib64/gbm /usr/lib/x86_64-linux-gnu/gbm; do [[ -d $g ]] && gbm+=${gbm:+:}$g; done
      [[ -n $gbm ]] && export GBM_BACKENDS_PATH=$gbm
      compgen -G '/dev/dri/renderD*' > /dev/null || {
        check fail render-node "no /dev/dri/renderD*: KWin streams only with OpenGL compositing, which its virtual backend has only on a DRM device; and the engine needs a hardware encoder"
        exit 1
      }
      # The minimal applications menu (see the header): without it KWin 6.3 never finds the
      # engine's permission file
      mkdir -p "$XDG_CONFIG_HOME/menus"
      cat > "$XDG_CONFIG_HOME/menus/applications.menu" << 'EOF'
<!DOCTYPE Menu PUBLIC "-//freedesktop//DTD Menu 1.0//EN" "http://www.freedesktop.org/standards/menu-spec/menu-1.0.dtd">
<Menu><Name>Applications</Name><DefaultAppDirs/><DefaultDirectoryDirs/><Include><All/></Include></Menu>
EOF
      pipewire > "$out/pipewire.log" 2>&1 & pids+=($!)
      wireplumber >> "$out/pipewire.log" 2>&1 & pids+=($!)
      # The stub portal, and a record of every portal call on this bus
      python3 -I "$here/stub-portal.py" "$out/portal.log" & pids+=($!)
      dbus-monitor --session "interface='org.freedesktop.portal.ScreenCast'" \
        "interface='org.freedesktop.portal.RemoteDesktop'" > "$out/portal-monitor.log" 2>&1 & pids+=($!)
      # Version line only: Qt may warn first (QThreadStorage, KWin 6.3.6)
      kwin_version=$(kwin_wayland --version 2>&1 | grep -m 1 -o -E '^kwin[a-z_]* [0-9][0-9.]*') || true
      echo "${kwin_version:-kwin_wayland --version: no version line}"
      export QT_LOGGING_RULES='kwin_screencast*.debug=true'
      kwin_wayland --virtual --no-lockscreen --no-global-shortcuts --width 1920 --height 1080 --socket pv-wayland \
        > "$out/compositor.log" 2>&1 &
      comp=$!;;
    gnome)
      export XDG_CURRENT_DESKTOP=GNOME
      python3 -I "$here/stub-portal.py" "$out/portal.log" & pids+=($!)
      mutter --version 2>&1 | head -n 1
      local x11=--no-x11
      mutter --help 2>&1 | grep -q -- --no-x11 || x11=
      mutter --headless --virtual-monitor 1920x1080 --wayland-display pv-wayland $x11 > "$out/compositor.log" 2>&1 &
      comp=$!;;
    *) echo "usage: $0 run <kde|gnome> <out dir>" >&2; exit 2;;
  esac
  pids+=("$comp")
  local i
  for ((i = 0; i < 60; i++)); do [[ -S $XDG_RUNTIME_DIR/pv-wayland ]] && break; kill -0 "$comp" 2> /dev/null || break; sleep 0.5; done
  if [[ -S $XDG_RUNTIME_DIR/pv-wayland ]] && kill -0 "$comp" 2> /dev/null; then check ok compositor; else
    check fail compositor "the compositor did not come up (compositor.log)"
    tail -n 30 "$out/compositor.log"
    exit 1
  fi
  for ((i = 0; i < 20; i++)); do grep -q '^owns ' "$out/portal.log" 2> /dev/null && break; sleep 0.5; done
  grep -q '^owns ' "$out/portal.log" && check ok stub-portal || { check fail stub-portal "the stub portal did not take its name"; exit 1; }
  # Something that moves, so each frame is new
  weston-simple-shm > "$out/client.log" 2>&1 & pids+=($!)

  local engine
  if [[ $desktop == gnome ]]; then
    start_engine portal
    local opened=0 start=$SECONDS
    while ((SECONDS - start < PORTS_SECS)); do
      kill -0 "$engine" 2> /dev/null || break
      listening --pid "$engine" $((DESKTOP_PORT - 5)) "$DESKTOP_PORT" $((DESKTOP_PORT + 1)) && { opened=1; break; }
      sleep 0.5
    done
    local calls
    calls=$(grep -c 'CreateSession' "$out/portal.log" || true)
    echo "ports=$( ((opened)) && echo open || echo closed) after $((SECONDS - start)) s; CreateSession calls: $calls" | tee "$out/result.txt"
    kill -0 "$engine" 2> /dev/null && check ok engine-running || check fail engine-running "the engine exited (engine.log)"
    ((calls > 0)) && check ok portal-asked || check fail portal-asked "the engine never called CreateSession"
    if ((EXPECT_FAIL)); then
      if ((opened)); then
        check fail ports-open-xfail "the ports opened while the portal never answers: P1.4 works; remove EXPECT_FAIL from the GNOME job"
      else
        check ok ports-open-xfail "ports closed after ${PORTS_SECS} s, as expected until P1.4"
      fi
    else
      ((opened)) && check ok ports-open || check fail ports-open "the ports did not open within ${PORTS_SECS} s while the portal never answers"
    fi
  else
    choice "" no-line
    choice wlr wlr-line
    monitor_selftest
    start_engine kwin
    local up=0 start=$SECONDS
    while ((SECONDS - start < 60)); do
      kill -0 "$engine" 2> /dev/null || break
      [[ -s $T/pyrovision-control.json ]] && listening --pid "$engine" $((DESKTOP_PORT - 5)) "$DESKTOP_PORT" $((DESKTOP_PORT + 1)) && { up=1; break; }
      sleep 0.5
    done
    ((up)) && check ok engine-up "$((SECONDS - start)) s" || { check fail engine-up "no control file or ports within 60 s"; exit 1; }
    stream
  fi
  grep -q '^fail ' "$out/checks.txt" && exit 1
  echo "desktop-capture $desktop: passed"
}

engine_log() { ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1 || true; }

stop_engine() {
  kill -TERM "$engine" 2> /dev/null || true
  local i
  for ((i = 0; i < 40; i++)); do kill -0 "$engine" 2> /dev/null || break; sleep 0.25; done
  kill -KILL "$engine" 2> /dev/null || true
  wait "$engine" 2> /dev/null || true
}

choice() {
  # choice <capture or ""> <name>: the engine must pick kwin and ask the portal for no session
  # (patch 0230); a configured method KWin lacks falls back to automatic.
  local capture=$1 name=$2 log calls watched up=0 start=$SECONDS
  local before_stub before_mon
  before_stub=$(grep -c 'CreateSession' "$out/portal.log" || true)
  before_mon=$(grep -c 'member=CreateSession' "$out/portal-monitor.log" || true)
  start_engine "$capture"
  while ((SECONDS - start < 60)); do
    kill -0 "$engine" 2> /dev/null || break
    [[ -s $T/pyrovision-control.json ]] && listening --pid "$engine" $((DESKTOP_PORT - 5)) "$DESKTOP_PORT" $((DESKTOP_PORT + 1)) && { up=1; break; }
    sleep 0.5
  done
  log=$(engine_log)
  cp "$log" "$out/engine-choice-$name.log" 2> /dev/null || true
  ((up)) && check ok "choice-$name-engine-up" "$((SECONDS - start)) s" || check fail "choice-$name-engine-up" "no control file or ports within 60 s"
  stop_engine
  grep -h -E 'capture method|Using KWin compositor|Screencasting with|portal' "$log" 2> /dev/null | head -n 8 || true
  grep -q 'Using KWin compositor capture' "$log" 2> /dev/null && check ok "choice-$name-kwin" \
    || check fail "choice-$name-kwin" "no 'Using KWin compositor capture' in engine-choice-$name.log"
  if [[ -n $capture ]]; then
    grep -q "Configured capture method \[$capture\] is not available" "$log" 2> /dev/null && check ok "choice-$name-fallback" \
      || check fail "choice-$name-fallback" "no fallback line for capture = $capture"
  fi
  grep -q -E 'Screencasting with (XDG portal|Wayland|KMS|X11)' "$log" 2> /dev/null \
    && check fail "choice-$name-only-kwin" "another capture method in engine-choice-$name.log" || check ok "choice-$name-only-kwin"
  calls=$(($(grep -c 'CreateSession' "$out/portal.log" || true) - before_stub))
  watched=$(($(grep -c 'member=CreateSession' "$out/portal-monitor.log" || true) - before_mon))
  echo "choice $name: CreateSession on the stub portal: $calls; seen by dbus-monitor: $watched"
  ((calls == 0 && watched == 0)) && check ok "choice-$name-no-portal" \
    || check fail "choice-$name-no-portal" "the engine asked the portal for a session ($calls, $watched)"
}

monitor_selftest() {
  # One CreateSession of our own: both records must see it, or their zeros above prove nothing
  python3 -I -c 'from gi.repository import Gio, GLib
Gio.bus_get_sync(Gio.BusType.SESSION).call_sync("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
    "org.freedesktop.portal.ScreenCast", "CreateSession", GLib.Variant("(a{sv})", ({},)), None, 0, 5000, None)' \
    || { check fail portal-monitor-selftest "the CreateSession call failed"; return; }
  local i
  for ((i = 0; i < 20; i++)); do grep -q 'member=CreateSession' "$out/portal-monitor.log" && break; sleep 0.25; done
  grep -q 'CreateSession' "$out/portal.log" && grep -q 'member=CreateSession' "$out/portal-monitor.log" \
    && check ok portal-monitor-selftest "a test CreateSession reached the stub portal and dbus-monitor" \
    || check fail portal-monitor-selftest "a test CreateSession was not recorded (portal.log, portal-monitor.log)"
}

stream() {
  local loop=$repo/engine/scripts/test-loopback.sh
  export PYRO_TEST_DIR=$T PYRO_TEST_PORT=$DESKTOP_PORT PYRO_MCC=$repo/tv/app/src/main/jni/moonlight-core/moonlight-common-c PYRO_CODEC_MASK=0x1
  local L=$repo/engine/work/loopback
  # test-loopback.sh build's cmake, with the configure output kept
  { cmake -S "$repo/engine/scripts/loopback" -B "$L/build-pyro" -G Ninja -Wno-dev -DCMAKE_BUILD_TYPE=Release \
      -DPVCLIENT_MCC="$PYRO_MCC" -DPVCLIENT_NO_FEC_STATUS=OFF && cmake --build "$L/build-pyro" --parallel 4; } > "$out/pvclient-build.log" 2>&1 \
    || { check fail pvclient-build "$(tail -n 5 "$out/pvclient-build.log")"; exit 1; }
  "$loop" register > "$out/register.log" 2>&1 || { check fail register "register.log"; exit 1; }
  local log before lines
  log=$(ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1) || true
  before=$(grep -c '\[kwingrab\] stream created' "$log" 2> /dev/null || true)
  # Both logs from here on are the session's: the start-up probe creates encoders too (and
  # might make KWin stream)
  lines=$(wc -l < "$log" 2> /dev/null || echo 0)
  local comp_lines
  comp_lines=$(wc -l < "$out/compositor.log" 2> /dev/null || echo 0)
  local args rikey rikeyid url appversion modes
  args=$(python3 -I "$repo/engine/scripts/loopback/pv_launch.py" "$L/onepair" Desktop) || { check fail launch "pv_launch.py"; exit 1; }
  read -r rikey rikeyid url appversion modes <<< "$args"
  PVCLIENT_WIDTH=1280 PVCLIENT_HEIGHT=720 PVCLIENT_FPS=30 \
    timeout $((STREAM_SECS + 30)) "$L/build-pyro/pvclient" 127.0.0.1 "$appversion" "$url" "$rikey" "$rikeyid" "$PYRO_CODEC_MASK" \
    "$STREAM_SECS" "$modes" > "$out/pvclient.log" 2>&1 || true
  local frames
  frames=$(grep -o 'stopped, frames=[0-9]*' "$out/pvclient.log" | tail -n 1 | cut -d= -f2)
  echo "frames=${frames:-0} in ${STREAM_SECS} s" | tee "$out/result.txt"
  log=$(ls -t "$T"/logs/engine-*.log 2> /dev/null | head -n 1) || true
  grep -h -m 3 -E '\[kwingrab\] (stream created|Screencasting|Found output|Created temporary|Found matching)' "$log" 2> /dev/null || true
  # Count only the session's "stream created" (the probe logs one too)
  local after
  after=$(grep -c '\[kwingrab\] stream created' "$log" 2> /dev/null || true)
  ((${after:-0} > ${before:-0})) && check ok kwin-stream || check fail kwin-stream "no '[kwingrab] stream created' in engine.log after the launch"
  tail -n "+$((${lines:-0} + 1))" "$log" > "$out/engine-session.log" 2> /dev/null || true
  tail -n "+$((${comp_lines:-0} + 1))" "$out/compositor.log" > "$out/compositor-session.log" 2> /dev/null || true
  local cst=running est=running rc
  kill -0 "$comp" 2> /dev/null || { rc=0; wait "$comp" || rc=$?; cst="exit $rc"; }
  kill -0 "$engine" 2> /dev/null || { rc=0; wait "$engine" || rc=$?; est="exit $rc"; }
  printf 'frames=%s\nneed=%s\nkwin=%s\nknown=%s\ncompositor=%s\nengine=%s\n' "${frames:-0}" "$FRAMES" \
    "${kwin_version##* }" "${KWIN_KNOWN_SEGV:-}" "$cst" "$est" > "$out/status.txt"
  local verdict
  verdict=$(classify "$out") || true
  case $verdict in
    pass) check ok frames "${frames} frames, at least ${FRAMES}";;
    KNOWN:*)
      echo "$verdict"
      check ok frames-known "${frames:-0} frames, fewer than ${FRAMES}: $verdict"
      stream_diag "$log";;
    *)
      check fail frames "${frames:-0} frames, fewer than ${FRAMES}; ${verdict#fail: }"
      stream_diag "$log";;
  esac
}

classify() {
  # classify <dir>: "pass" when frames >= need; KNOWN for exactly the KWin 6.3.6 SIGSEGV case in
  # the header with >= 1 frame; else "fail: <reason>", exit 1
  local d=$1 frames need kwin known cst est
  [[ -f $d/status.txt ]] || { echo "fail: no status.txt"; return 1; }
  frames=$(sed -n 's/^frames=//p' "$d/status.txt"); need=$(sed -n 's/^need=//p' "$d/status.txt")
  kwin=$(sed -n 's/^kwin=//p' "$d/status.txt"); known=$(sed -n 's/^known=//p' "$d/status.txt")
  cst=$(sed -n 's/^compositor=//p' "$d/status.txt"); est=$(sed -n 's/^engine=//p' "$d/status.txt")
  [[ $frames =~ ^[0-9]+$ && $need =~ ^[0-9]+$ ]] || { echo "fail: no frame count"; return 1; }
  ((frames >= need)) && { echo pass; return 0; }
  local why=
  ((frames >= 1)) || why+="; no frame reached the client (an encoder created is not an encoder that works)"
  [[ $known == 6.3.6 && $kwin == 6.3.6 ]] || why+="; not the known case (KWin '$kwin', KWIN_KNOWN_SEGV '$known')"
  grep -q 'NvEnc: created encoder H\.264' "$d/engine-session.log" 2> /dev/null || why+="; no NVENC H.264 encoder after the launch"
  grep -q 'NvEnc: experimental native CUDA backend initialized' "$d/engine-session.log" 2> /dev/null ||
    why+="; no native CUDA backend after the launch"
  ! grep -q 'native device creation failed' "$d/engine-session.log" 2> /dev/null || why+="; native device creation failed"
  grep -q '\[kwingrab\] stream created' "$d/engine-session.log" 2> /dev/null || why+="; no KWin stream after the launch"
  grep -q -E 'state changed paused +-> +streaming' "$d/compositor-session.log" 2> /dev/null ||
    why+="; KWin never reached streaming after the launch"
  grep -q '^pvclient: connection started' "$d/pvclient.log" 2> /dev/null || why+="; pvclient never connected"
  [[ $cst == "exit 139" ]] || why+="; KWin did not die by SIGSEGV (compositor: $cst)"
  [[ $est == running ]] || why+="; the engine exited ($est)"
  if [[ -z $why ]]; then
    echo "KNOWN: KWin 6.3.6 virtual backend segfault on NVIDIA (Debian 13); encoder started"
    return 0
  fi
  echo "fail: ${why#; }"
  return 1
}

stream_diag() {
  # Into the job log: this Gitea's API lists no artifact of upload-artifact v3
  echo "::group::diagnostics: render nodes, GBM, compositor, engine, client"
  ls -l /dev/dri 2>&1 || true
  echo "GBM_BACKENDS_PATH=${GBM_BACKENDS_PATH:-}"; ls ${GBM_BACKENDS_PATH//:/ } 2>&1 || true # shellcheck disable=SC2086
  ls /usr/share/glvnd/egl_vendor.d /etc/glvnd/egl_vendor.d 2>&1 || true
  kill -0 "$comp" 2> /dev/null && echo "compositor: running" || echo "compositor: exited"
  echo "--- compositor.log (last 60)"; tail -n 60 "$out/compositor.log" 2>&1 || true
  echo "--- engine log (kwingrab, encoder, errors; last 60)"
  grep -h -i -E 'kwingrab|encoder|nvenc|cuda|vaapi|egl|gbm|dmabuf|error|fatal|warn' "$1" 2>&1 | tail -n 60 || true
  echo "--- pvclient.log (last 20)"; tail -n 20 "$out/pvclient.log" 2>&1 || true
  echo "::endgroup::"
}

case ${1:-} in
  install) (($# == 4)) || { echo "usage: $0 install <debian|fedora> <kde|gnome> <packages dir>" >&2; exit 2; }; install_pkgs "$2" "$3" "$4";;
  run) (($# == 3)) || { echo "usage: $0 run <kde|gnome> <out dir>" >&2; exit 2; }; run_as_user "$2" "$3";;
  classify) (($# == 2)) || { echo "usage: $0 classify <out dir>" >&2; exit 2; }; classify "$2";;
  session) session "$2" "$3";;
  *) sed -n '2,50p' "$0" >&2; exit 2;;
esac
