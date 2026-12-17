#!/bin/bash
# Build and run one engine unit test binary in seconds, plain or under ASan/UBSan, against this
# worktree's patched tree. Used for every N6 suite, mutant and differential
# (docs/design/n6-handbook.md §4).
#
#   build_unit.sh <name> [plain|asan] [gtest filter] -- <sources relative to tests/unit, or src/...>
#   e.g. build_unit.sh latch plain '*' -- test_pyrovision_burst_latch.cpp
#
# Needs a configured engine build with compile_commands.json and gtest built (scripts/build.sh
# --tests makes one in engine/work/build). Run under the heavy lock, one build at a time, from
# the repository's top:
#   tools/dev/pv-lock run --wait 90m -- nice -n 19 ionice -c 3 engine/scripts/n6/build_unit.sh ...
# Environment: REF_BUILD (the configured build), REF_SRC (the tree it was made from), SRC (the
# tree to compile; default REF_SRC), OUT (outputs; default engine/work/unit-<mode>).
set -euo pipefail
name=$1; mode=${2:-plain}; filter=${3:-*}; shift 3; [[ ${1:-} == -- ]] && shift
here=$(cd "$(dirname "$0")" && pwd)
engine=$(cd "$here/../.." && pwd)
ref_build=${REF_BUILD:-$engine/work/build}
ref_src=${REF_SRC:-$engine/work/vibepollo}
src=${SRC:-$ref_src}
out=${OUT:-$engine/work/unit-$mode}
mkdir -p "$out"
case $mode in
  plain) extra=(-O2 -g -Wall -Wextra -Werror) ;;
  asan) extra=(-O1 -g -fno-omit-frame-pointer -fsanitize=address,undefined -fno-sanitize-recover=undefined -Wall -Wextra -Werror) ;;
  *) echo "mode: plain or asan" >&2; exit 2 ;;
esac
# Any unit test's compile command gives the include and define flags, source root swapped
flags=$(python3 -I "$here/flags.py" "$ref_build" "$ref_src" "$src" test_pyrovision_link_pacing.cpp)
libs=("$ref_build/lib/libgtest.a")
if [[ ! -f $out/main.o ]]; then
  eval "c++ -O2 -g $flags -c $src/tests/tests_main.cpp -o $out/main.o"
fi
objs=()
for f in "$@"; do
  o=$out/$(basename "$f" .cpp).o
  case $f in src/*) path=$src/$f ;; *) path=$src/tests/unit/$f ;; esac
  eval "c++ ${extra[*]} $flags -c $path -o $o"
  objs+=("$o")
done
c++ "${extra[@]}" "$out/main.o" "${objs[@]}" "${libs[@]}" -lpthread -o "$out/$name"
cd "$out" && "$out/$name" --gtest_filter="$filter"
