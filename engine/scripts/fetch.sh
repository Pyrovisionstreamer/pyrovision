#!/bin/bash
# Check out the pinned upstream Vibepollo commit into engine/work/vibepollo.
# A shallow fetch of that one commit and of the submodules the Linux build needs
# (about 200 MB), not a clone: Vibepollo's history and its libwebrtc submodule are huge.
# Safe to run on an existing work tree: it only fetches what is missing and never touches
# the checked-out files (scripts/apply.sh resets them). The submodules come from the
# gitlinks of whatever is checked out, so apply.sh runs it again after the reset.
#   fetch.sh [--commit-only]     with --commit-only, skip the submodules
set -euo pipefail

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
source "$engine_dir/UPSTREAM"
src="$engine_dir/work/vibepollo"

if [[ ! -d $src/.git ]]; then
  mkdir -p "$src"
  git -C "$src" init -q
  git -C "$src" remote add origin "$repo"
fi
# The driver licence texts (patch 0259) go into the MSI byte for byte: no line-end conversion,
# whatever core.autocrlf says (Git for Windows' default is true). A .gitattributes line in the
# patch would come too late (git am writes the files before it reads it), and this rule leaves
# every other file of an existing tree as it is
rule='packaging/windows/driver_licenses/* -text'
mkdir -p "$src/.git/info"
grep -qxF "$rule" "$src/.git/info/attributes" 2> /dev/null || echo "$rule" >> "$src/.git/info/attributes"

if ! git -C "$src" cat-file -e "$commit^{commit}" 2> /dev/null; then
  git -C "$src" fetch -q --depth 1 origin "$commit"
  actual=$(git -C "$src" rev-parse 'FETCH_HEAD^{commit}')
  if [[ $actual != "$commit" ]]; then
    echo "error: fetched $actual, expected $commit" >&2
    exit 1
  fi
fi
if ! git -C "$src" rev-parse -q --verify HEAD > /dev/null; then
  git -C "$src" checkout -q --detach --force "$commit"
fi

if [[ ${1:-} == --commit-only ]]; then
  exit 0
fi

# The submodule commits come from the checked-out tree, which the patches don't change.
# shellcheck disable=SC2086  # the lists are space-separated paths
git -C "$src" submodule update --init --depth 1 $submodules
for nested in $nested_submodules; do
  git -C "$src/${nested%%:*}" submodule update --init --depth 1 "${nested#*:}"
done
echo "Fetched Vibepollo $version ($commit)"
