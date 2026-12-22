#!/bin/bash
# Check the TV app's own source as it ships next to the APK (its Corresponding Source: a
# `git archive` of tv/ and LICENSE) for personal details:
#
#   check-tv-source.sh [--public-tree] [<ref>]
#                                    (default HEAD; run from the repository's top folder)
#
# Unpacks `git archive <ref> tv LICENSE`, no prefix, into $CHECK_DIR (default
# ./.tv-app-source-check, removed after a pass) and runs scripts/public-export.py scrub
# --check-only over it: the source bundles' token and private-address check, with tv/'s
# allowances (TV_ALLOWED_IPS, HEX_DATA_TOKENS) keyed by the archive's paths (tv/...). It fails
# closed, each with its own message:
#   - without the denylist: in CI the PYROVISION_PUBLIC_DENYLIST secret (unset, empty, or only
#     blank and comment lines); off CI the variable when set, else
#     ~/.config/pyrovision/public-denylist;
#   - in a shallow clone (this repository's or the script's): forbidden author names come from
#     the whole history (CI: actions/checkout with fetch-depth: 0);
#   - with a CHECK_DIR that is a symlink, can't be listed, or holds anything but this script's
#     marker, tv and LICENSE (it only ever empties a folder it made).
#
# --public-tree: the repository is a public source snapshot (scripts/ci/public-tree.sh; refused in
# the private one). Only the archive's shape is checked: the export scrubbed its content. <ref>
# must be HEAD.
set -euo pipefail

here=$(cd "$(dirname "$0")/../.." && pwd)
fail() {
  echo "FAIL: $*" >&2
  exit 1
}
# shellcheck source=scripts/ci/public-tree.sh
source "$here/scripts/ci/public-tree.sh"
public_tree=0
if [[ ${1:-} == --public-tree ]]; then
  public_tree=1
  shift
fi
ref=${1:-HEAD}
top=$(git rev-parse --show-toplevel 2> /dev/null) || fail "not in a git repository"
sha=$(git rev-parse --verify "$ref^{commit}" 2> /dev/null) || fail "$ref is not a commit"

if ((public_tree)); then
  for repo in "$top" "$here"; do
    why=$(not_public_tree "$repo")
    [[ -z $why ]] || fail "--public-tree: $why"
  done
  [[ $sha == "$(git rev-parse HEAD)" ]] || fail "--public-tree checks HEAD only, not $ref"
else
  [[ -f $here/scripts/public-export.py ]] \
    || fail "scripts/public-export.py isn't here, so nothing can scrub the source (in a public source snapshot: --public-tree)"
  for repo in "$top" "$here"; do
    [[ $(git -C "$repo" rev-parse --is-shallow-repository) == false ]] \
      || fail "$repo is a shallow clone: the scrub's forbidden author names come from the whole history (CI: fetch-depth: 0)"
  done

  if [[ -n ${CI:-} && -z ${PYROVISION_PUBLIC_DENYLIST:-} ]]; then
    fail "no denylist for the scrub: the PYROVISION_PUBLIC_DENYLIST secret is unset or empty in this job"
  fi
  # The denylist as public-export.py's denylist_lines resolves it; only blank/comment lines is none
  rc=0
  python3 -I -B - "$here/scripts/public-export.py" << 'EOF2' || rc=$?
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
EOF2
  case $rc in
    0) ;;
    1) fail "no denylist for the scrub: PYROVISION_PUBLIC_DENYLIST (CI: the repository secret) has no token (unset, empty, or blank and comment lines only), and when unset ~/.config/pyrovision/public-denylist has none" ;;
    *) fail "the denylist pre-check itself failed (the error is above); the scrub does not run without it" ;;
  esac
fi

check_dir=${CHECK_DIR:-$top/.tv-app-source-check}
while [[ $check_dir == ?*/ ]]; do check_dir=${check_dir%/}; done
# Only ever empty a folder this script made: new, empty, or holding its marker and only tv and
# LICENSE. A symlink is refused (rm -rf of its resolved path empties the target).
marker=.pyrovision-tv-source-check
[[ ! -L $check_dir ]] || fail "CHECK_DIR $check_dir is a symlink: refusing to use it"
if [[ -e $check_dir ]]; then
  [[ -d $check_dir ]] || fail "CHECK_DIR $check_dir exists and is not a folder"
  [[ -r $check_dir && -x $check_dir ]] || fail "CHECK_DIR $check_dir can't be listed: refusing to empty it"
  # By glob, so any name works
  shopt -s nullglob dotglob
  for entry in "$check_dir"/*; do
    case ${entry##*/} in
      "$marker" | tv | LICENSE) [[ -f $check_dir/$marker ]] && continue ;;
    esac
    fail "CHECK_DIR $check_dir is not empty and not one this script made: refusing to empty it"
  done
  shopt -u nullglob dotglob
  rm -rf -- "$check_dir"
fi
mkdir -p -- "$check_dir"
: > "$check_dir/$marker"
git -C "$top" archive "$sha" tv LICENSE | tar -x -C "$check_dir"
[[ -d $check_dir/tv && -f $check_dir/LICENSE ]] || fail "the archive of $ref has no tv/ or LICENSE"

if ((public_tree)); then
  skipped_scrub "the TV app's source"
else
  python3 "$here/scripts/public-export.py" scrub --check-only "$check_dir" \
    || fail "personal details in the TV app's source at ${sha:0:12} (the places are above)"
fi
rm -rf -- "$check_dir"
echo "PASS: the TV app's source at ${sha:0:12} (tv/ and LICENSE)"
