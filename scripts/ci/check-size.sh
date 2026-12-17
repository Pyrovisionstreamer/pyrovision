#!/bin/bash
# Size budget for release artifacts: print each file's size and fail when one is over.
#   scripts/ci/check-size.sh <label> <budget MB> <file>...
# MB is 1,000,000 bytes, as the stores count. Budgets are env values at the top of each
# workflow (ENGINE_PACKAGE_BUDGET_MB, HOST_APPIMAGE_BUDGET_MB, TV_APK_BUDGET_MB, TV_AAB_BUDGET_MB).
set -euo pipefail

if (($# < 3)); then
  echo "usage: $0 <label> <budget MB> <file>..." >&2
  exit 2
fi
label=$1 budget_mb=$2
shift 2
if ! [[ $budget_mb =~ ^[0-9]+([.][0-9]+)?$ ]]; then
  echo "error: budget '$budget_mb' is not a number of MB" >&2
  exit 2
fi
budget=$(awk -v mb="$budget_mb" 'BEGIN { printf "%d", mb * 1000000 }')

status=0
for f in "$@"; do
  if [[ ! -f $f ]]; then
    echo "::error::$label: $f not found"
    status=1
    continue
  fi
  bytes=$(stat -c %s "$f")
  line=$(awk -v b="$bytes" -v lim="$budget" -v mb="$budget_mb" -v name="${f##*/}" \
    'BEGIN { printf "%s: %.2f MB (%d bytes; %.2f MiB) of %s MB, %.2f MB left", name, b / 1e6, b, b / 1048576, mb, (lim - b) / 1e6 }')
  if ((bytes > budget)); then
    echo "::error::$label over budget: $line"
    status=1
  else
    echo "$label size: $line"
  fi
  # Shown on the run page when the runner supports it
  if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then
    echo "- $label: $line" >> "$GITHUB_STEP_SUMMARY" 2>/dev/null || true
  fi
done
exit $status
