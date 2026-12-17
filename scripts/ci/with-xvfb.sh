#!/bin/bash
# Runs a command with its own X server: Xvfb on a display no other job on the runner holds,
# DISPLAY set to it, stopped when the command ends. Exits with the command's status; fails before
# running it if the server isn't up within 30 seconds.
#   with-xvfb.sh <command> [args...]
# XVFB_SCREEN is WIDTHxHEIGHTxDEPTH (default 1024x768x24; the x11-smoke job uses 1920x1080x24).
# e.g. scripts/ci/with-xvfb.sh runuser -u builder -- scripts/ci/engine-ctest.sh "$ENGINE_SRC" 1 1
# (runuser -u keeps DISPLAY: it sets only HOME, SHELL, USER and LOGNAME).
#
# Why not a fixed display: a runner's jobs share its network namespace, and so its abstract Unix
# sockets. A second job's Xvfb :1 finds @/tmp/.X11-unix/X1 in use and exits unnoticed in the
# background ("server already running", "Cannot establish any listening sockets"), while its
# clients (libxcb tries the abstract socket first) talk to the first job's server, which goes
# away when that job ends. With -displayfd the server tries successively higher display numbers
# and writes the first free one to the fd (Xserver(1)); a number whose socket another job holds
# is not free, so each job gets its own. The number is written once the server listens; no
# number means it didn't come up.
set -euo pipefail

(($#)) || { echo "usage: $0 <command> [args...]" >&2; exit 2; }
screen=${XVFB_SCREEN:-1024x768x24}
[[ $screen =~ ^[0-9]+x[0-9]+x[0-9]+$ ]] || { echo "with-xvfb.sh: XVFB_SCREEN=$screen is not WIDTHxHEIGHTxDEPTH" >&2; exit 2; }

dir=$(mktemp -d)
pid=
stop() {
  if [[ -n $pid ]] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$dir"
}
trap stop EXIT

# A FIFO, not a file: read returns as soon as the server writes the line, and at once (EOF)
# when it exits without writing one
mkfifo "$dir/displayfd"
Xvfb -displayfd 3 -screen 0 "$screen" 3>"$dir/displayfd" >"$dir/xvfb.log" 2>&1 &
pid=$!
display=
read -r -t 30 display <"$dir/displayfd" || true
if [[ ! $display =~ ^[0-9]+$ ]] || ! kill -0 "$pid" 2>/dev/null; then
  echo "::error::Xvfb didn't come up (no display number within 30 s, or it exited). Its log:"
  cat "$dir/xvfb.log" || true
  exit 1
fi
export DISPLAY=":$display"
echo "Xvfb: display $DISPLAY (pid $pid, screen $screen), private to this job"

rc=0
"$@" || rc=$?
if ! kill -0 "$pid" 2>/dev/null; then
  echo "::warning::Xvfb ($DISPLAY) exited while the command ran; a test that needed it failed or" \
    "was skipped. Its log:"
  cat "$dir/xvfb.log" || true
fi
exit "$rc"
