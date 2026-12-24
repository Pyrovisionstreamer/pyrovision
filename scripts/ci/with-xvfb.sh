#!/bin/bash
# Runs a command with its own X server: Xvfb on a display no other job on the runner holds,
# DISPLAY set to it, stopped when the command ends. Exits with the command's status; fails before
# running it if the server isn't up within 30 seconds.
#   with-xvfb.sh <command> [args...]
# XVFB_SCREEN is WIDTHxHEIGHTxDEPTH (default 1024x768x24; the x11-smoke job uses 1920x1080x24).
# e.g. scripts/ci/with-xvfb.sh runuser -u builder -- scripts/ci/engine-ctest.sh "$ENGINE_SRC" 1 1
# (runuser -u keeps DISPLAY: it sets only HOME, SHELL, USER and LOGNAME).
#
# Why the number is picked here: with -displayfd Xvfb ignores the /tmp/.X<n>-lock files and
# deletes the socket file of the server that has the number, and left to choose it starts at :0,
# a desktop's display. So the script takes a random number whose lock file it can create and
# whose socket nobody has, by file or in /proc/net/unix: a runner's jobs may share a network
# namespace, and so abstract sockets, but not /tmp. If another job is still faster, Xvfb exits
# and the script tries another number.
set -euo pipefail

(($#)) || { echo "usage: $0 <command> [args...]" >&2; exit 2; }
screen=${XVFB_SCREEN:-1024x768x24}
[[ $screen =~ ^[0-9]+x[0-9]+x[0-9]+$ ]] || { echo "with-xvfb.sh: XVFB_SCREEN=$screen is not WIDTHxHEIGHTxDEPTH" >&2; exit 2; }

dir=$(mktemp -d)
pid=
lock=
stop() {
  if [[ -n $pid ]] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$dir"
  [[ -z $lock ]] || rm -f "$lock"
}
trap stop EXIT

# Sets number and lock
claim() {
  local try
  for ((try = 0; try < 200; try++)); do
    number=$((100 + RANDOM % 900))
    # noclobber: fails when the file exists. The lock first, then the socket, as X servers do
    (set -o noclobber; printf '%10d\n' $$ >"/tmp/.X$number-lock") 2>/dev/null || continue
    lock=/tmp/.X$number-lock
    [[ -e /tmp/.X11-unix/X$number ]] || grep -q "/tmp/\.X11-unix/X$number\$" /proc/net/unix || return 0
    rm -f "$lock"
    lock=
  done
  echo "::error::with-xvfb.sh: no free X display number"
  exit 1
}

# A FIFO, not a file: read returns as soon as the server writes the line, and at once (EOF)
# when it exits without writing one
mkfifo "$dir/displayfd"
display=
for _ in 1 2 3 4 5; do
  claim
  # pdeathsig: a killed script must not leave its server behind
  setpriv --pdeathsig TERM Xvfb ":$number" -displayfd 3 -screen 0 "$screen" 3>"$dir/displayfd" >"$dir/xvfb.log" 2>&1 &
  pid=$!
  got=0
  read -r -t 30 display <"$dir/displayfd" || got=$?
  # Over 128 is the timeout, else it exited
  [[ -z $display ]] && ((got <= 128)) || break
  wait "$pid" || true
  rm -f "$lock"
  lock=
done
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
