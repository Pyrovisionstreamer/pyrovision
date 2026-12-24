#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Rewrite 0015-pyrovision-decode-speed.patch from an edited pyrowave tree.
#
#   client/pyrowave-decoder/make-patch.sh BASE EDITED
#
# BASE is a pristine vendored pyrowave tree (for example the fork's pyrowave/pyrowave, or the
# probe's copy), EDITED the same tree with the patch applied and edited. The shaders are
# regenerated first (gen_shaders.py), then the patch is the diff of the files it owns, with
# the description in patch-header.txt on top. The maintainers' check.sh checks the result.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
base=$(cd "$1" && pwd)
edited=$(cd "$2" && pwd)
out=$here/../../tv/tools/pyrowave/patches/0015-pyrovision-decode-speed.patch
files=(pyrowave_decoder.cpp pyrowave_decoder.hpp shaders/pv_idwt.frag shaders/pv_dequant_batched.comp
       shaders/pv_shaders.hpp shaders/pv_selftest.hpp shaders/pv_selftest_frames.hpp pv_pipeline_cache.hpp)

python3 -I "$here/gen_shaders.py" "$edited"

stage=$(mktemp -d "${PV_SCRATCH:-$HOME/Work/.scratch/pyrowave-adreno/work}/patch.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/a/shaders" "$stage/b/shaders"
for f in "${files[@]}"; do
  [[ -f $base/$f ]] && cp "$base/$f" "$stage/a/$f"
  cp "$edited/$f" "$stage/b/$f"
done

{
  cat "$here/patch-header.txt"
  echo
  # git diff --no-index exits 1 when the trees differ.
  (cd "$stage" && git -c core.quotepath=off diff --no-index --no-color --src-prefix=SRC/ --dst-prefix=DST/ a b || true) |
    sed -e 's#SRC/[ab]/#a/#g; s#DST/[ab]/#b/#g'
} > "$out.part"
mv "$out.part" "$out"
echo "wrote $out ($(wc -c < "$out") bytes)"
