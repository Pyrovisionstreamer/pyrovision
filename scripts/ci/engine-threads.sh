#!/bin/bash
# Saves what each thread of a test engine waits on, for a test about to SIGKILL an engine that
# did not stop: name, state and kernel wait channel from /proc, then the stacks from gdb or
# eu-stack where one is installed and may attach. Never fails the caller; 20 s at most.
#   engine-threads.sh <pid> <file>
pid=$1 out=$2
{
  echo "pid $pid: thread, name, state, wait channel"
  for t in "/proc/$pid/task/"*/; do
    printf '%s %s %s %s\n' "$(basename "$t")" "$(tr ' ' _ < "$t/comm")" \
      "$(sed -n 's/^State:\t//p' "$t/status")" "$(cat "$t/wchan")"
  done
  if command -v gdb > /dev/null; then
    timeout -k 2 18 gdb -p "$pid" -batch -nx -iex 'set debuginfod enabled off' -ex 'thread apply all bt'
  elif command -v eu-stack > /dev/null; then
    timeout -k 2 18 eu-stack -p "$pid"
  else
    echo "no gdb or eu-stack here: no stacks"
  fi
} > "$out" 2>&1 < /dev/null
exit 0
