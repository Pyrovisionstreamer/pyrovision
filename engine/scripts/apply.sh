#!/bin/bash
# Reset engine/work/vibepollo to the pinned commit and apply engine/patches in order.
set -euo pipefail

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
source "$engine_dir/UPSTREAM"
src="$engine_dir/work/vibepollo"

"$engine_dir/scripts/fetch.sh" --commit-only

# A git am stopped at a patch last time would refuse the next one
git -C "$src" am --abort &> /dev/null || true
git -C "$src" checkout -q --detach "$commit"
git -C "$src" reset -q --hard "$commit"
# -x: ignored files too (an earlier build's leftovers would reach the next build)
git -C "$src" clean -q -fdx
# Submodules follow the checked-out commit, so fetch them now (after an UPSTREAM bump they
# would stay at the old commit's)
"$engine_dir/scripts/fetch.sh"

shopt -s nullglob
patches=("$engine_dir"/patches/*.patch)
# --no-3way overrides a user's am.threeway: the Windows build (build-windows.sh) checks the tree
# with `git apply` and refuses a patch whose context only a 3-way merge finds, so Linux and CI
# must refuse it too. When moving to a newer Vibepollo, run `git am --3way` by hand (README,
# "Working on a patch").
for p in "${patches[@]}"; do
  echo "Applying $(basename "$p")"
  git -C "$src" -c user.name=pyrovision -c user.email=pyrovision@localhost am -q --no-3way "$p"
done
# One commit per patch file, so a patch git am took as empty or merged can't go unnoticed
applied=$(git -C "$src" rev-list --count "$commit..HEAD")
if [[ $applied != "${#patches[@]}" ]]; then
  echo "error: ${#patches[@]} patch file(s) in $engine_dir/patches, but $applied commit(s) on $commit" >&2
  exit 1
fi
echo "Applied ${#patches[@]} patch(es) on Vibepollo $version"
