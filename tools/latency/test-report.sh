#!/bin/bash
# What tools/latency/test.sh and tools/lab/test.sh print from the log of `unittest -v`. Sourced.

# The first failures: test, lines in the test files, first line of the error. $1: the log
failures() {
  awk '
    function flush() {
      if (head != "" && ++n <= 4) {
        print substr(head, 1, 170)
        if (error != "") print substr("  " at ": " error, 1, 300)
      }
      head = at = error = ""
    }
    /^(FAIL|ERROR|UNEXPECTED SUCCESS): / { flush(); head = $0; next }
    /^Ran [0-9]+ test/ { flush() }
    head == "" { next }
    /^Traceback / { at = error = ""; next }
    /^  File ".*\/test_[^\/]*\.py", line / {
      file = $2; gsub(/.*\/|",/, "", file)
      line = $4; sub(/,/, "", line)
      at = at (at == "" ? "" : " > ") file ":" line
      next
    }
    error == "" && /^[A-Za-z_][A-Za-z_0-9.]*(:|$)/ { error = $0 }
    END {
      flush()
      if (n > 4) print "and " n - 4 " more"
      if (n == 0) exit 1
    }' "$1" || tail -n 3 "$1" | cut -c 1-300 # the run broke off
}

# For a run that a time limit ends: unittest prints its failures only at the end. $1: the log
stopped() {
  echo "stopped by SIGTERM in:"
  tail -n 2 "$1" | cut -c 1-300
  awk '
    /^ *(test_[^ ]*|setUp[^ ]*|tearDown[^ ]*) \(/ { name = $1 " " $2 }
    /(FAIL|ERROR|unexpected success)$/ && name != "" && !seen[name]++ {
      if (++n == 1) print "failed before that:"
      if (n <= 5) print "  " substr(name, 1, 170)
    }
    END { if (n > 5) print "and " n - 5 " more" }' "$1"
}

# How many tests were skipped, and why: a pass alone would hide it. $1: the log
skipped() {
  local why
  why=$(grep -oE "skipped ['\"].*['\"]\$" "$1" | grep -v "^skipped 'long:" | sort | uniq -c | sort -rn | cut -c 1-150) || return 0
  echo "skipped tests:"
  echo "$why"
}

# The tests that --ci leaves out, by name. $1: the log
long_tests() {
  local names
  names=$(awk '/^test_/ { name = $1 } / skipped .long:/ { print name }' "$1" | paste -sd ' ')
  [[ -z $names ]] || fold -s -w 320 <<< "NOT CHECKED with --ci, long tests: $names"
}
