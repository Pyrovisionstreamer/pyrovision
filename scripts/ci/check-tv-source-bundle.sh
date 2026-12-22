#!/bin/bash
# Check the TV PyroWave library's Corresponding Source bundle (tv/tools/build-pyrowave.sh
# --source-bundle) for a release:
#
#   check-tv-source-bundle.sh [--public-tree] <pyrovision-tv-pyrowave-…-source.tar.zst>
#   check-tv-source-bundle.sh [--public-tree] --scrub-only <unpacked bundle folder>
#
# 1. Upstream as pinned, in strict mode (tv/tools/build-pyrowave.sh --check-source-bundle
#    --strict-bytes, from the bundle alone): its content is exactly the canonical tar of the build
#    script's pinned trees (every file hashed to its commit's tree, the commit objects hashing to
#    the pins) with SOURCES.txt and manifest/trees.txt as the pins give them, and the file is byte
#    for byte what --source-bundle makes of that with this zstd, so no byte of it is unaccounted
#    for. That needs the maker's zstd: the release job makes and checks the bundle on one runner.
#    Also: the checked-in prebuilt's PROVENANCE names those pins and the patch series and records
#    the shipped libraries' sha256.
# 2. Nothing personal in what we wrote: scripts/public-export.py scrub --check-only over the
#    unpacked bundle, the same tokens and private-address check as the public export and the
#    engine bundle (it fails closed without the denylist: CI's PYROVISION_PUBLIC_DENYLIST
#    secret). Like the engine bundle's check, it leaves out the upstream trees and
#    manifest/commits (upstream's commit objects): step 1 proves them byte for byte upstream's,
#    so they hold nothing of ours, and their bytes trip rules meant for our own files (machine
#    words such as our GPU's model number in numeric data and fonts, upstream authors' GitHub
#    no-reply addresses, an IPv6-looking hex run in vk.xml). What remains, SOURCES.txt and
#    manifest/trees.txt, is ours and is checked (and any other top-level entry, dotfiles too,
#    fails). Without the denylist it fails with its own message. --scrub-only runs only this
#    step, on a folder. --public-tree (run from a public source snapshot, scripts/ci/
#    public-tree.sh; refused in the private repository) leaves out the scrub itself: the
#    top-level entries are still checked, and step 1 proves both our files' bytes.
#
# Unpacks into $CHECK_DIR (default: <bundle dir>/.tv-check), removed after a pass. Run from
# this repo. It only ever empties a folder it made: a CHECK_DIR that is a symlink, can't be
# listed, or holds anything but this script's marker, build-check and unpacked fails.
set -euo pipefail

here=$(cd "$(dirname "$0")/../.." && pwd)
fail() {
  echo "FAIL: $*" >&2
  exit 1
}
usage() {
  sed -n '2,29p' "$0" >&2
  exit 2
}
# shellcheck source=scripts/ci/public-tree.sh
source "$here/scripts/ci/public-tree.sh"
public_tree=0
if [[ ${1:-} == --public-tree ]]; then
  public_tree=1
  shift
  why=$(not_public_tree "$here")
  [[ -z $why ]] || fail "--public-tree: $why"
else
  [[ -f $here/scripts/public-export.py ]] || fail "scripts/public-export.py isn't here, so nothing can scrub the bundle (in a public source snapshot: --public-tree)"
fi

# Scrub an unpacked bundle, skipping manifest/commits and exactly the trees manifest/trees.txt names
scrub() {
  local top=$1 skips=() f
  [[ -f $top/SOURCES.txt && -f $top/manifest/trees.txt ]] || fail "$top is not an unpacked TV source bundle"
  while read -r kind f _; do
    [[ $kind == tree ]] || continue
    [[ $f =~ ^[a-z0-9][a-z0-9-]*$ && -d $top/$f ]] || fail "manifest/trees.txt names a tree $f that is not a folder of the bundle"
    skips+=(--skip "$f")
  done < "$top/manifest/trees.txt"
  ((${#skips[@]})) || fail "manifest/trees.txt names no tree"
  local entries
  entries=$(shopt -s dotglob nullglob; for f in "$top"/*; do printf '%s\n' "${f##*/}"; done)
  while IFS= read -r f; do
    [[ -n $f ]] || continue
    case " ${skips[*]} " in *" $f "*) continue ;; esac
    [[ $f == SOURCES.txt || $f == manifest ]] || fail "$f is in the bundle but is neither ours nor a pinned tree"
  done <<< "$entries"
  if ((public_tree)); then
    skipped_scrub "SOURCES.txt and manifest/trees.txt"
    return
  fi
  # The scrub fails closed without its denylist: say so, not "personal details". Resolved like
  # public-export.py's denylist_lines: the variable if set (even empty), else the owner's file
  local rc=0
  python3 -I -B - "$here/scripts/public-export.py" << 'EOF' || rc=$?
import importlib.util, sys
try:
    spec = importlib.util.spec_from_file_location("public_export", sys.argv[1])
    pe = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pe)
    found = pe.denylist_lines(required=False)
except Exception as e:  # noqa: BLE001
    print(f"denylist pre-check: {type(e).__name__}: {e}"[:300], file=sys.stderr)
    sys.exit(2)
sys.exit(0 if found else 1)
EOF
  case $rc in
    0) ;;
    1) fail "no denylist for the scrub: PYROVISION_PUBLIC_DENYLIST (CI: the repository secret) is unset, empty or only comment lines, and when unset ~/.config/pyrovision/public-denylist has no token" ;;
    *) fail "the denylist pre-check itself failed (the error is above); the scrub does not run without it" ;;
  esac
  python3 "$here/scripts/public-export.py" scrub --check-only "$top" "${skips[@]}" --skip manifest/commits \
    || fail "personal details in the bundle's own files"
  echo "OK: no personal details in SOURCES.txt and manifest/trees.txt (upstream trees: step 1)"
}

if [[ ${1:-} == --scrub-only ]]; then
  [[ -d ${2:-} ]] || usage
  scrub "$(realpath "$2")"
  exit 0
fi
bundle=${1:-}
[[ -f $bundle ]] || usage
bundle=$(realpath "$bundle")
check_dir=${CHECK_DIR:-$(dirname "$bundle")/.tv-check}
while [[ $check_dir == ?*/ ]]; do check_dir=${check_dir%/}; done
# Only ever empty a folder this script made: new, empty, or holding its marker and only
# build-check and unpacked. A symlink is refused (rm -rf of its resolved path empties the target).
marker=.pyrovision-tv-source-bundle-check
[[ ! -L $check_dir ]] || fail "CHECK_DIR $check_dir is a symlink: refusing to use it"
if [[ -e $check_dir ]]; then
  [[ -d $check_dir ]] || fail "CHECK_DIR $check_dir exists and is not a folder"
  [[ -r $check_dir && -x $check_dir ]] || fail "CHECK_DIR $check_dir can't be listed: refusing to empty it"
  # By glob, so any name works
  shopt -s nullglob dotglob
  for entry in "$check_dir"/*; do
    case ${entry##*/} in
      "$marker" | build-check | unpacked) [[ -f $check_dir/$marker ]] && continue ;;
    esac
    fail "CHECK_DIR $check_dir is not empty and not one this script made: refusing to empty it"
  done
  shopt -u nullglob dotglob
  rm -rf -- "$check_dir"
fi
mkdir -p -- "$check_dir"
: > "$check_dir/$marker"

# 1. Upstream as pinned, and the shipped libraries recorded from those pins
"$here/tv/tools/build-pyrowave.sh" --check-source-bundle "$bundle" --strict-bytes --out "$check_dir/build-check" \
  || fail "step 1, the bundle check, failed (the reason is above)"

# 2. Nothing personal in our files
mkdir -- "$check_dir/unpacked"
tar -I zstd -xf "$bundle" -C "$check_dir/unpacked"
top=$(find "$check_dir/unpacked" -mindepth 1 -maxdepth 1)
[[ $(wc -l <<< "$top") == 1 && -d $top ]] || fail "not one folder at the bundle's top"
scrub "$top"

rm -rf -- "$check_dir"
echo "PASS: $(basename "$bundle")"
