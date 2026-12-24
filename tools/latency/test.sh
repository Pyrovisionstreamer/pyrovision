#!/bin/bash
# Tests of tools/latency: the unit tests, then both accuracy selftests. Needs python3 and ffmpeg.
#   tools/latency/test.sh            selftests on 60 s captures
#   tools/latency/test.sh --quick    on 20 s captures
#   tools/latency/test.sh --ci       no selftests and no long unit tests; it names them. The unit
#                                    tests have a short accuracy check of both analysers
# Also runs shellcheck on the shell scripts when installed (or SHELLCHECK=<path>). With CI set it
# must be installed, and so must the trace processor (fetch-trace-processor.sh). The full logs go
# to a new folder in $PV_LATENCY_LOGS (default <repo>/research/latency-logs).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
case $*:$# in
  :0) duration=60 ;;
  --quick:1) duration=20 ;;
  --ci:1) duration= && export PV_SHORT_TESTS=1 ;;
  *) echo "usage: test.sh [--quick | --ci]" >&2; exit 2 ;;
esac
# Nothing in /tmp (a tmpfs wiped on reboot): test folders go under TMPDIR
case ${TMPDIR:-/tmp} in
  /tmp | /tmp/*) export TMPDIR=$repo/research/latency-logs/tmp ;;
esac
logs=${PV_LATENCY_LOGS:-$repo/research/latency-logs}/test-$(date +%Y%m%d-%H%M%S)-$$
mkdir -p "$TMPDIR" "$logs"
work=$(mktemp -d "$TMPDIR/selftest-XXXXXX")
trap 'rm -r "$work"' EXIT
export PYTHONDONTWRITEBYTECODE=1
status=0
log=/dev/null
# A time limit ends it with SIGTERM: say in what
trap 'stopped "$log"; exit 143' TERM
# shellcheck source-path=SCRIPTDIR source=test-report.sh
. "$here/test-report.sh"

# $1: the step's name, also its log's; $2: which lines of the log to show, or "tests" for unittest's;
# the rest: its command
step() {
  local name=$1 show=$2
  shift 2
  log=$logs/$name.log
  if "$@" > "$log" 2>&1; then
    echo "$name: ok"
  else
    echo "$name: FAILED"
    status=1
    if [[ $show == tests ]]; then failures "$log"; else grep -E "$show" "$log" | cut -c 1-150 | head -n 4 || true; fi
  fi
}

sc=${SHELLCHECK:-$(command -v shellcheck || true)}
if [[ -n $sc ]]; then
  step shellcheck 'SC[0-9]|rror' "$sc" -x "$here"/*.sh
elif [[ -n ${CI:-} ]]; then
  echo "shellcheck: FAILED (not installed)"
  status=1
else
  echo "shellcheck: skipped (not installed)"
fi
step unit-tests tests python3 -m unittest discover -v -s "$here" -t "$here" -p 'test_*.py'
skipped "$log"
long_tests "$log"
if [[ -n $duration ]]; then
  step selftest-samples ' FAIL |^FAIL|Error' python3 "$here/selftest_samples.py" "$work/samples" --duration "$duration"
  step selftest-g2g ' FAIL |^FAIL|Error' python3 "$here/selftest_g2g.py" "$work/g2g" --duration "$duration"
else
  echo "NOT CHECKED with --ci: selftest-samples (15 cases, 60 s each), selftest-g2g (12 cases, 60 s each)"
fi
echo "logs: $logs"
if ((status)); then echo "latency tools: FAIL"; else echo "latency tools: PASS"; fi
exit "$status"
