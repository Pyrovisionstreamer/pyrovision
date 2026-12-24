#!/bin/bash
# Build the Windows app for the engine's installer: the folder build-windows.sh --host-dir takes
# (pyrovision-host.exe, LICENSE, NOTICE, THIRD-PARTY-NOTICES, and host-build.txt, this build's
# record). Runs on Windows in Git Bash, with Node.js, Python and Rust's MSVC toolchain.
#   build-windows.sh --out DIR [--release-version-code N --release-channel testers|public [--release-floors JSON]]
#
# The --release-* options compile the new update client in (core/src/release_update.rs). Without
# them it is off, whatever PYROVISION_RELEASE_* and PYROVISION_STAGING_* the shell holds: they are
# dropped first. A staging build is tools/dev/staging-app/build.sh's.
set -euo pipefail

# In any case: Windows' variable names have none, so rustc would find a lower-case one too
while IFS= read -r v; do
  case ${v^^} in PYROVISION_RELEASE_* | PYROVISION_STAGING_*) unset "$v" ;; esac
done < <(compgen -e)

die() {
  echo "build-windows.sh: error: $*" >&2
  exit 1
}

out=
code=
channel=
floors=
while (($#)); do
  case $1 in
    --out) out=${2:?}; shift ;;
    --release-version-code) code=${2:?}; shift ;;
    --release-channel) channel=${2:?}; shift ;;
    --release-floors) floors=${2:?}; shift ;;
    -h | --help) sed -n '2,/^set -euo pipefail$/p' "$0" | sed '$d'; exit 0 ;;
    *) die "unknown argument '$1' (--help)" ;;
  esac
  shift
done
[[ -n $out ]] || die "--out is required (--help)"
update_client=off
if [[ -n $code$channel$floors ]]; then
  # The app takes bad values as "off" without a word
  [[ $code =~ ^[1-9][0-9]*$ ]] || die "--release-version-code must be a number above 0"
  [[ $channel == testers || $channel == public ]] || die "--release-channel is testers or public"
  export PYROVISION_RELEASE_VERSION_CODE=$code PYROVISION_RELEASE_CHANNEL=$channel
  [[ -z $floors ]] || export PYROVISION_RELEASE_FLOORS=$floors
  update_client="on $channel $code"
fi
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || die "--out $out isn't empty"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."

# Only the MSVC build links WebView2's loader statically and can be shipped (src-tauri/build.rs)
host=$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')
[[ $host == x86_64-pc-windows-msvc ]] || die "rustc builds for $host, not x86_64-pc-windows-msvc"
# With -dirty when a tracked file differs
commit=$(git describe --always --abbrev=40 --exclude='*' --dirty 2> /dev/null | tr -d '\r') || commit=unknown
npm ci --no-audit --no-fund --ignore-scripts
npx tauri build --no-bundle -- --locked

cp "${CARGO_TARGET_DIR:-target}/release/pyrovision-host.exe" LICENSE NOTICE "$out/"
cp THIRD-PARTY-NOTICES.windows "$out/THIRD-PARTY-NOTICES"
{
  echo "sha256 $(sha256sum < "$out/pyrovision-host.exe" | cut -d' ' -f1)"
  echo "update_client $update_client"
  echo "source_commit $commit"
  echo "rustc $(rustc --version | tr -d '\r')"
  echo "node $(node --version | tr -d '\r')"
} > "$out/host-build.txt"
echo "build-windows.sh: wrote $out (update client: $update_client)"
