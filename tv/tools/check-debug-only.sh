#!/bin/bash
# The lab activity (ca.pyrovision.tv.debuglab) is exported, so no release may have it: neither the
# manifest entry nor the classes. The debug APK must have both, or the check looks for the wrong
# name.
#   tv/tools/check-debug-only.sh <release.apk> <debug.apk>
# aapt2 comes from $ANDROID_HOME, else from ~/.local/share/android-build/sdk.
set -euo pipefail

if (($# != 2)); then
  echo "usage: $0 <release.apk> <debug.apk>" >&2
  exit 2
fi
sdk=${ANDROID_HOME:-$HOME/.local/share/android-build/sdk}
aapt2=$(printf '%s\n' "$sdk"/build-tools/*/aapt2 | sort -V | tail -n 1)
if [[ ! -x $aapt2 ]]; then
  echo "check-debug-only: no aapt2 under $sdk/build-tools" >&2
  exit 2
fi

status=0
# expect <yes|no> <apk> <manifest|classes>: each reads the whole output, so that a failed tool
# ends the script and a match doesn't close the pipe early
expect() {
  local n
  if [[ $3 == manifest ]]; then
    n=$("$aapt2" dump xmltree --file AndroidManifest.xml "$2" | { grep -c 'ca\.pyrovision\.tv\.debuglab' || true; })
  else
    n=$(unzip -p "$2" 'classes*.dex' | { grep -ac 'Lca/pyrovision/tv/debuglab/' || true; })
  fi
  if [[ $1 == yes && $n == 0 ]]; then
    echo "FAIL ${2##*/}: no debuglab in its $3"
    status=1
  elif [[ $1 == no && $n != 0 ]]; then
    echo "FAIL ${2##*/}: debuglab in its $3"
    status=1
  else
    echo "ok   ${2##*/}: debuglab in its $3: $1"
  fi
}
for part in manifest classes; do
  expect no "$1" "$part"
  expect yes "$2" "$part"
done
exit $status
