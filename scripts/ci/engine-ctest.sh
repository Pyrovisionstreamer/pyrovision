#!/bin/bash
# Runs one shard of the engine's unit tests from a makepkg build tree made with
# _run_unit_tests=build (tests built and only listed): the tree of engine.yml's build job
# (OpenSSL 4; its test job runs them) or the package job's own (OpenSSL 3). engine.yml runs it
# under scripts/ci/with-xvfb.sh for an X server of the job's own. Same run as
# engine/scripts/build.sh --tests: a throwaway HOME and XDG_CONFIG_HOME under engine/work, the
# open-file limit raised to the hard limit, the PKGBUILD's skip list (_skip_tests),
# --output-on-failure, CTEST_PARALLEL_LEVEL at a time (else test-jobs.sh's count). Shard K of N
# takes tests K, K+N, K+2N, ... (ctest -I K,,N), so N shards run every test once. With
# PV_MIN_TESTS set, fewer tests than that in all (after the skip list) fails.
#   engine-ctest.sh <engine dir> <K> <N>
# Run as the build user: some tests refuse root.
set -euo pipefail

engine_dir=$(cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
shard=$2 shards=$3
[[ $shard =~ ^[0-9]+$ && $shards =~ ^[0-9]+$ ]] && (( shard >= 1 && shard <= shards )) \
  || { echo "engine-ctest.sh: shard $shard of $shards?" >&2; exit 2; }
out=$engine_dir/work/build
[[ -f $out/CTestTestfile.cmake ]] || { echo "engine-ctest.sh: no test tree in $out" >&2; exit 1; }

# The skip list from the PKGBUILD itself, so the two can't drift apart
skip=$(bash -c 'source <(grep "^_skip_tests=" "$1"); printf "%s" "$_skip_tests"' _ "$engine_dir/packaging/arch/PKGBUILD")
[[ -n $skip ]] || { echo "engine-ctest.sh: no _skip_tests in the PKGBUILD" >&2; exit 1; }

# The tests' environment from the build job (BUILD_VERSION, COMMIT, makepkg's flags, ...), which
# build.sh writes next to the tests: some tests configure CMake projects that need it
[[ -f $out/test-env.sh ]] || { echo "engine-ctest.sh: no $out/test-env.sh (an older build.sh?)" >&2; exit 1; }
# shellcheck source=/dev/null
source "$out/test-env.sh"

testhome=$(mktemp -d -p "$engine_dir/work" test-home.XXXXXX)
trap 'rm -rf "$testhome"' EXIT
ulimit -Sn "$(ulimit -Hn)" 2>/dev/null || true
echo "Open-file limit for the tests: soft $(ulimit -Sn), hard $(ulimit -Hn)"

cd "$out"
total=$(ctest -N -E "$skip" | awk '/^Total Tests:/ {print $3}')
mine=$(ctest -N -E "$skip" -I "$shard,,$shards" | awk '/^Total Tests:/ {print $3}')
echo "Shard $shard of $shards: $mine of the $total tests (skipping: $skip)"
(( total >= ${PV_MIN_TESTS:-0} )) || {
  echo "::error::engine-ctest.sh: $total tests, fewer than PV_MIN_TESTS=$PV_MIN_TESTS (set where this" \
    "script is called: engine.yml's package job; lower it there when tests were removed on purpose)" >&2
  exit 1
}
XDG_CONFIG_HOME="$testhome" HOME="$testhome" ctest --output-on-failure \
  -j"${CTEST_PARALLEL_LEVEL:-$("$here/test-jobs.sh")}" -E "$skip" -I "$shard,,$shards"
