#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Regenerate client/windows/moonlight-patches/0006-PyroWave-decode-speed-patch-0015.patch from
# tv/tools/pyrowave/patches/0015-pyrovision-decode-speed.patch (the one decoder patch set that
# pwprobe, a maintainer tool the public repository does not include, uses too).
#
#   client/pyrowave-decoder/make-moonlight-patch.sh
#
# The fork vendors pyrowave as patches/ plus the applied tree (pyrowave/VENDOR.txt explains each
# local patch, and vendor-pyrowave.ps1 rewrites VENDOR.txt). So 0006, like 0005 did for 0014:
#   - adds pyrowave/patches/0015-pyrovision-decode-speed.patch, byte-identical to ours;
#   - applies it to pyrowave/pyrowave/ (patch -p1 --fuzz=0);
#   - adds its paragraph to pyrowave/VENDOR.txt and to the VENDOR block in vendor-pyrowave.ps1.
# Base: Nonary/moonlight-qt v6.2.0-daily.196 (76ee5025, the tag's source archive, checked by its
# SHA-256 below and by its embedded commit id) with our 0001-0005. Output is deterministic (fixed date, sorted files).
# Then 0007 on top of 0006: vendors 0016-pyrovision-decode-fixes-c-api.patch the same way, logs
# the decode fixes in use (moonlight-0007-edit.py) and sets the +pv.7 build string.
# Then 0008 on top of 0007: vendors 0017-pyrovision-selftest-and-pipeline-cache-c-api.patch, logs
# the decoder's self-test, keeps the pipeline cache file (moonlight-0008-edit.py) and sets +pv.8.
# Then 0009 on top of 0008: vendors 0018-pyrovision-granite-bounded-waits.patch (Granite: no wait
# without a bound, a lost device marked) and 0019-pyrovision-lost-device-c-api.patch, recreates
# the decoder on a lost device (moonlight-0009-edit.py) and sets +pv.9.
# Then 0010 on top of 0009: vendors 0020-pyrovision-granite-test-fault-hook.patch (Granite: the
# test-only lost-device / GPU-stall hook), logs when its variables are set (moonlight-0010-edit.py)
# and sets +pv.10.
# Then 0011 on top of 0010: vendors 0021-pyrovision-dequant-narrow-subgroups.patch (the per-band
# dequant fix for subgroups below 16, upstream a32b05e) and sets +pv.11 (moonlight-0011-edit.py).
# Then 0012 on top of 0011: app edits only (moonlight-0012-edit.py): the D3D11 surfaces ask the
# library per adapter LUID whether the driver takes the fragment path (vendor ids as fallback) and +pv.12.
# Then 0013 on top of 0012: vendors 0022-pyrovision-payload-tail.patch (pads the payload with
# zero bytes) and 0023-pyrovision-granite-lost-device-instance.patch, and sets +pv.13
# (moonlight-0013-edit.py). 0009's text calls 0019 client only; the TV's library has it too now.
# Scratch: $PV_SCRATCH or ~/Work/.scratch/pyrowave-adreno/work, folder moonlight/ (never /tmp).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
patches=$repo/client/windows/moonlight-patches
shared=$repo/tv/tools/pyrowave/patches
# MOONLIGHT_PATCHES_OUT: write the patches there instead (the maintainers' check.sh regenerates into scratch).
outdir=${MOONLIGHT_PATCHES_OUT:-$patches}
mkdir -p "$outdir"
p0015=$shared/0015-pyrovision-decode-speed.patch
out=$outdir/0006-PyroWave-decode-speed-patch-0015.patch
scratch=${PV_SCRATCH:-$HOME/Work/.scratch/pyrowave-adreno/work}/moonlight
base_commit=76ee502543a2305afe06205644611975e3636737
# SHA-256 of the archive $url serves (downloaded 2026-11-11 and again 2026-12-11: the same bytes).
archive_sha256=8cf9219b772d9515c835876865f7c2151be00bb6340e826abf1f6ce01d3867f9
archive=$scratch/dl/moonlight-qt-v6.2.0-daily.196.tar.gz
url=https://codeload.github.com/Nonary/moonlight-qt/tar.gz/refs/tags/v6.2.0-daily.196

mkdir -p "$scratch/dl"
if [[ ! -f $archive ]]; then
  curl -sSLf -o "$archive.part" "$url"
  got=$(sha256sum "$archive.part" | cut -c1-64)
  if [[ $got != "$archive_sha256" ]]; then
    echo "error: $url downloaded with sha256 $got, want $archive_sha256 (left in $archive.part)" >&2
    exit 1
  fi
  mv "$archive.part" "$archive"
fi
got=$(sha256sum "$archive" | cut -c1-64)
if [[ $got != "$archive_sha256" ]]; then
  echo "error: $archive has sha256 $got, want $archive_sha256" >&2
  exit 1
fi
got=$(python3 -I -c 'import sys, tarfile; print(tarfile.open(sys.argv[1]).pax_headers.get("comment", ""))' "$archive")
if [[ $got != "$base_commit" ]]; then
  echo "error: $archive is commit '$got', want $base_commit" >&2
  exit 1
fi

work=$(mktemp -d "$scratch/make.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/pre"
tar -C "$work/pre" --strip-components=1 -xzf "$archive"
for p in "$patches"/000[1-5]-*.patch; do
  patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/pre" < "$p"
done
cp -a "$work/pre" "$work/post"

# The vendored change.
cp "$p0015" "$work/post/pyrowave/patches/0015-pyrovision-decode-speed.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post/pyrowave/pyrowave" < "$p0015"
para='Local patch 0015-pyrovision-decode-speed.patch (Pyrovision) speeds up decoding on
mobile GPUs without changing the bitstream: upstream a0d2e71'"'"'s fragment iDWT edge
fix (F0), one dequantisation dispatch for the whole frame (F2, bit-exact with patch 0021) and each
level'"'"'s two vertical passes in one render pass (F3, bit-exact to F0).
The default is F0 only; PYROWAVE_PV_OPT=f0,f2,f3 (or all) opts in to F2 and F3,
and none gives the previous decode.'
printf '\n%s\n' "$para" >> "$work/post/pyrowave/VENDOR.txt"
python3 -I - "$work/post/pyrowave/vendor-pyrowave.ps1" "$para" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY

# Only the files that changed, staged under a/ and b/ for the diff.
mapfile -t files < <(cd "$work/post" && { echo pyrowave/VENDOR.txt; echo pyrowave/vendor-pyrowave.ps1;
  echo pyrowave/patches/0015-pyrovision-decode-speed.patch;
  sed -n 's#^+++ b/#pyrowave/pyrowave/#p' "$p0015"; } | LC_ALL=C sort -u)
for f in "${files[@]}"; do
  mkdir -p "$work/a/$(dirname "$f")" "$work/b/$(dirname "$f")"
  [[ -f $work/pre/$f ]] && cp "$work/pre/$f" "$work/a/$f"
  cp "$work/post/$f" "$work/b/$f"
done

diff=$work/body.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a b || true) |
  sed -e 's#SRC/[ab]/#a/#g; s#DST/[ab]/#b/#g' > "$diff"
[[ -s $diff ]] || { echo "error: empty diff" >&2; exit 1; }

{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Wed, 11 Nov 2026 17:00:00 +0000"
  echo "Subject: [PATCH 6/6] PyroWave: faster decode on Adreno (vendored patch 0015:"
  echo " F0 edge fix, F2 one dequant dispatch, F3 fused vertical pass)"
  cat <<'MSG'

Vendors Pyrovision's decoder patch as pyrowave/patches/0015-pyrovision-decode-speed.patch
and applies it to pyrowave/pyrowave/. Decoder only: no bitstream, protocol or app change.

- F0: upstream pyrowave a0d2e71's fragment iDWT edge fix (top-edge test < 2.0 instead of
  < 1.0, and the chroma edge fix-ups the INPUT_SAMPLES typo disabled). Qualcomm takes the
  fragment path; on RADV at precision 1 its largest difference from the compute path drops
  from about 20 code values to 1 (Y PSNR 57.6 -> 58.3 dB mean).
- F2: one dequantisation dispatch over every 32x32 block of the frame instead of 42 per-band
  dispatches (4:2:0), with upstream pyrowave a32b05e's fix for dequantisation run with 4- or
  8-wide subgroups (PR 35). Bit-exact with subgroups of 16 or more; below 16 once the per-band
  dequant has the same fix (0011, vendored patch 0021): without it F2 differs and its
  self-test turns it off.
- F3: fragment path: each level's even and odd vertical passes in one render pass, edges
  handled per pixel: 16 render passes become 11 at 1920x1080, 15 become 10 at 2304x1536.
  Bit-exact to F0.

- Self-test: when F2 or F3 is asked for, decoder init decodes a small embedded test frame
  (160x136, the stream's chroma, path and payload mode) with and without each, in fresh
  decoders whose intermediate images and planes are poisoned first, reads the planes back and
  keeps a fix only if they are identical (a pipeline Granite fails to create is dropped
  silently, so this is the only way to know a fix ran). A failed fix is off for that decoder.
- pv_pipeline_cache.hpp: the device's Vulkan pipeline cache as a file per GPU and driver
  version, checked before use (used by the client through patch 0017).

The default is F0 only; F2 and F3 are opt-in. PYROWAVE_PV_OPT in the environment overrides
the default: a comma list of f0, f2, f3, "all", or "none" for the previous decode (the
fallback), plus "noselftest". The decoder logs the options it uses ("pv: decode options: ...").

The same 0015 file is applied to pwprobe (Pyrovision's Windows probe) by
tools/win-probe/build.sh, so the probe measures exactly this decoder. Generated by
client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff")
  echo
  cat "$diff"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out.part"
mv "$out.part" "$out"
echo "wrote $out ($(wc -c < "$out") bytes, sha256 $(sha256sum "$out" | cut -c1-64))"

# ---- 0007: the decode-fix log line (vendored C API patch 0016) and the +pv.7 build string ----
# On top of base + 0001-0006 (= the tree 0006 produced above).
p0016=$shared/0016-pyrovision-decode-fixes-c-api.patch
out7=$outdir/0007-PyroWave-log-the-decode-fixes-in-use-build-pv.7.patch
cp -a "$work/post" "$work/post7"
cp "$p0016" "$work/post7/pyrowave/patches/0016-pyrovision-decode-fixes-c-api.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post7/pyrowave/pyrowave" < "$p0016"
para7='Local patch 0016-pyrovision-decode-fixes-c-api.patch (Pyrovision) adds
pyrowave_decoder_get_pv_decode_fixes(): the decode fixes of patch 0015 a decoder was
asked for and the ones it uses, so the client can log them (the C API'"'"'s null logger
swallows the decoder'"'"'s own log line).'
printf '\n%s\n' "$para7" >> "$work/post7/pyrowave/VENDOR.txt"
python3 -I - "$work/post7/pyrowave/vendor-pyrowave.ps1" "$para7" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0007-edit.py" "$work/post7"

mapfile -t files7 < <(LC_ALL=C sort -u <<EOF
pyrowave/VENDOR.txt
pyrowave/vendor-pyrowave.ps1
pyrowave/patches/0016-pyrovision-decode-fixes-c-api.patch
pyrowave/pyrowave/pyrowave.h
pyrowave/pyrowave/pyrowave_c.cpp
app/streaming/video/pyrowave/pyrowavedecoder.cpp
app/app.pro
EOF
)
rm -rf "$work/a7" "$work/b7"
for f in "${files7[@]}"; do
  mkdir -p "$work/a7/$(dirname "$f")" "$work/b7/$(dirname "$f")"
  [[ -f $work/post/$f ]] && cp "$work/post/$f" "$work/a7/$f"
  cp "$work/post7/$f" "$work/b7/$f"
done
diff7=$work/body7.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a7 b7 || true) |
  sed -e 's#SRC/a7/#a/#g; s#DST/b7/#b/#g' > "$diff7"
[[ -s $diff7 ]] || { echo "error: empty 0007 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Thu, 12 Nov 2026 17:00:00 +0000"
  echo "Subject: [PATCH 7/7] PyroWave: log the decode fixes in use; build +pv.7"
  cat <<'MSG'

The decoder's own "pv: decode options" line never reaches the log: the C API sets a
null logger at every entry point. So the client asks the decoder and logs one line
right after "PyroWave decoder ready":

  PyroWave decoder options: F0 on, F2 off, F3 off, payload storage mode 2 (PYROWAVE_PV_OPT=unset)

Each fix is "on", "off" (not asked for), "UNAVAILABLE" (asked for, fell back to
upstream's path) or "n/a (compute path)" (F0 and F3 are fragment-path fixes).
The query is pyrowave_decoder_get_pv_decode_fixes(), vendored as
pyrowave/patches/0016-pyrovision-decode-fixes-c-api.patch.

The build string 0004 sets becomes 6.2.0-daily.196+pv.7 (app/app.pro), so a build of
0001-0007 needs no edit to 0004.

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff7")
  echo
  cat "$diff7"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out7.part"
mv "$out7.part" "$out7"
echo "wrote $out7 ($(wc -c < "$out7") bytes, sha256 $(sha256sum "$out7" | cut -c1-64))"

# ---- 0008: the self-test log line, the pipeline cache file (vendored C API patch 0017), +pv.8 ----
# On top of base + 0001-0007 (= the tree 0007 produced above).
p0017=$shared/0017-pyrovision-selftest-and-pipeline-cache-c-api.patch
out8=$outdir/0008-PyroWave-self-test-log-and-pipeline-cache-build-pv.8.patch
cp -a "$work/post7" "$work/post8"
cp "$p0017" "$work/post8/pyrowave/patches/0017-pyrovision-selftest-and-pipeline-cache-c-api.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post8/pyrowave/pyrowave" < "$p0017"
para8='Local patch 0017-pyrovision-selftest-and-pipeline-cache-c-api.patch (Pyrovision) adds
pyrowave_decoder_get_pv_selftest() (the result of patch 0015'"'"'s init-time self-test of
F2 and F3) and pyrowave_device_load_pipeline_cache() / pyrowave_device_get_pipeline_cache()
(the device'"'"'s Vulkan pipeline cache as a checked file, patch 0015'"'"'s pv_pipeline_cache.hpp).'
printf '\n%s\n' "$para8" >> "$work/post8/pyrowave/VENDOR.txt"
python3 -I - "$work/post8/pyrowave/vendor-pyrowave.ps1" "$para8" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0008-edit.py" "$work/post8"

mapfile -t files8 < <(LC_ALL=C sort -u <<EOF
pyrowave/VENDOR.txt
pyrowave/vendor-pyrowave.ps1
pyrowave/patches/0017-pyrovision-selftest-and-pipeline-cache-c-api.patch
pyrowave/pyrowave/pyrowave.h
pyrowave/pyrowave/pyrowave_c.cpp
app/streaming/video/pyrowave/pyrowavedecoder.cpp
app/app.pro
EOF
)
rm -rf "$work/a8" "$work/b8"
for f in "${files8[@]}"; do
  mkdir -p "$work/a8/$(dirname "$f")" "$work/b8/$(dirname "$f")"
  [[ -f $work/post7/$f ]] && cp "$work/post7/$f" "$work/a8/$f"
  cp "$work/post8/$f" "$work/b8/$f"
done
diff8=$work/body8.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a8 b8 || true) |
  sed -e 's#SRC/a8/#a/#g; s#DST/b8/#b/#g' > "$diff8"
[[ -s $diff8 ]] || { echo "error: empty 0008 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Thu, 12 Nov 2026 23:00:00 +0000"
  echo "Subject: [PATCH 8/8] PyroWave: log the decoder self-test, keep a pipeline cache file;"
  echo " build +pv.8"
  cat <<'MSG'

Two client changes on top of 0006's decoder (vendored patch 0015):

- The decoder's init-time self-test of F2 and F3 is logged right after 0007's
  "PyroWave decoder options:" line, when F2 or F3 was asked for (this PC's numbers):

    PyroWave decoder self-test: F2 passed, F3 passed, reference Y PSNR 31.1 dB, 51.7 ms

  A fix the self-test turned off reads "OUTPUT DIFFERS (off)", "TEST DECODE FAILED (off)" or
  "REFERENCE DECODE FAILED (off)" here and "UNAVAILABLE" in the options line.
- The start-up shader cache: the decoder device's Vulkan pipeline cache is loaded when the
  device is created and saved (atomically, only when it grew) when the decoder is destroyed,
  as pyrowave-pipelines-<vendor>-<device>-<driver version>.bin in Moonlight's cache folder
  (portable: cache\ next to the exe). The library checks the file (size, hash, GPU, driver
  version and pipelineCacheUUID, Vulkan's own cache header) and ignores one it can't use;
  log lines "PyroWave pipeline cache: loaded ... / starting empty (...) / saved ...".

The queries are pyrowave_decoder_get_pv_selftest(), pyrowave_device_load_pipeline_cache() and
pyrowave_device_get_pipeline_cache(), vendored as
pyrowave/patches/0017-pyrovision-selftest-and-pipeline-cache-c-api.patch.

The build string becomes 6.2.0-daily.196+pv.8 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff8")
  echo
  cat "$diff8"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out8.part"
mv "$out8.part" "$out8"
echo "wrote $out8 ($(wc -c < "$out8") bytes, sha256 $(sha256sum "$out8" | cut -c1-64))"

# ---- 0009: Granite's bounded waits (vendored patch 0018), +pv.9 ----
# On top of base + 0001-0008 (= the tree 0008 produced above).
p0018=$shared/0018-pyrovision-granite-bounded-waits.patch
p0019=$shared/0019-pyrovision-lost-device-c-api.patch
out9=$outdir/0009-PyroWave-recreate-the-decoder-on-a-lost-GPU-build-pv.9.patch
cp -a "$work/post8" "$work/post9"
cp "$p0018" "$work/post9/pyrowave/patches/0018-pyrovision-granite-bounded-waits.patch"
cp "$p0019" "$work/post9/pyrowave/patches/0019-pyrovision-lost-device-c-api.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post9/pyrowave/pyrowave" < "$p0018"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post9/pyrowave/pyrowave" < "$p0019"
para9='Local patch 0018-pyrovision-granite-bounded-waits.patch (Pyrovision) bounds every wait
Granite makes with no timeout (frame contexts, fences, timelines, query results, wait_idle,
device teardown) to 5 s (GRANITE_BOUNDED_WAIT_MS) and marks the device lost on such a timeout
or a failed submit (Device::is_lost()), so a hung GPU can no longer block the client forever.
Local patch 0019-pyrovision-lost-device-c-api.patch (Pyrovision) adds pyrowave_device_is_lost()
and PYROWAVE_ERROR_DEVICE_LOST, which the decode calls return on a lost device.'
printf '\n%s\n' "$para9" >> "$work/post9/pyrowave/VENDOR.txt"
python3 -I - "$work/post9/pyrowave/vendor-pyrowave.ps1" "$para9" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0009-edit.py" "$work/post9"

mapfile -t files9 < <({ printf '%s\n' pyrowave/VENDOR.txt pyrowave/vendor-pyrowave.ps1 \
  pyrowave/patches/0018-pyrovision-granite-bounded-waits.patch \
  pyrowave/patches/0019-pyrovision-lost-device-c-api.patch app/app.pro \
  app/streaming/video/pyrowave/pyrowavedecoder.h app/streaming/video/pyrowave/pyrowavedecoder.cpp \
  app/streaming/video/ffmpeg.h app/streaming/video/ffmpeg.cpp \
  app/streaming/session.h app/streaming/session.cpp app/streaming/video/pyrowave/pyrowaveresetlimiter.h;
  sed -n 's#^+++ b/#pyrowave/pyrowave/#p' "$p0018" "$p0019"; } | LC_ALL=C sort -u)
rm -rf "$work/a9" "$work/b9"
for f in "${files9[@]}"; do
  mkdir -p "$work/a9/$(dirname "$f")" "$work/b9/$(dirname "$f")"
  [[ -f $work/post8/$f ]] && cp "$work/post8/$f" "$work/a9/$f"
  cp "$work/post9/$f" "$work/b9/$f"
done
diff9=$work/body9.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false -c diff.mnemonicPrefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a9 b9 || true) |
  sed -e 's#SRC/a9/#a/#g; s#DST/b9/#b/#g' > "$diff9"
[[ -s $diff9 ]] || { echo "error: empty 0009 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Fri, 13 Nov 2026 01:00:00 +0000"
  echo "Subject: [PATCH 9/9] PyroWave: bounded GPU waits; recreate the decoder on a lost GPU"
  echo " (vendored patches 0018, 0019); build +pv.9"
  cat <<'MSG'

Granite waited with no timeout in PerFrame::begin() (every reused frame context),
Fence::wait(), wait_timeline(), QueryPool::begin() (query results with WAIT_BIT), wait_idle()
and device teardown. After a failed submit (the timeline value is recorded but never
signalled) or a GPU hang the driver doesn't report, the decoder thread blocked there
forever: pwprobe 0.2's bench children did exactly that on an Adreno X1-85, and the client
could after the decoder self-test's own 2 s timeout.

- pyrowave/patches/0018-pyrovision-granite-bounded-waits.patch: those waits give up after 5 s
  (GRANITE_BOUNDED_WAIT_MS); such a timeout or a failed vkQueueSubmit2 marks the device lost
  (logged once). A lost device's frame contexts are abandoned (no query readback, nothing
  reset or freed: the GPU may still own it), wait_idle and teardown skip vkDeviceWaitIdle,
  and a lost VkDevice is leaked rather than destroyed (a driver can block in vkDestroyDevice
  on a submission that will never complete).
- pyrowave/patches/0019-pyrovision-lost-device-c-api.patch: pyrowave_device_is_lost(), and
  the decode calls return PYROWAVE_ERROR_DEVICE_LOST on a lost device instead of decoding.
- On the loss, Granite's destroy/free/reset entry points become no-ops for that device, and
  the VkDevice itself is leaked: nothing a lost device might still execute is freed, so a stall
  that recovers (standby, another app's TDR) can't run late work on freed objects. Each loss
  leaks about 100 kB and a driver thread (RADV, measured over 25 cycles); the cap below
  bounds it.
- The client: a decode that fails on a lost device sends SDL_RENDER_DEVICE_RESET, Moonlight's
  own decoder reset (the event the FFmpeg path sends after 20 failed decodes), once per
  decoder: the session destroys the decoder, whose teardown no longer waits on the lost device,
  and creates a new one on a new device. Session::pyroWaveDeviceLost() (pyrowaveresetlimiter.h)
  caps it per session: at most 3 resets in 60 s, the second after 2 s and the third after 4 s
  of backoff; a 4th loss within the minute ends the stream with an error dialog ("The graphics
  chip stopped responding to the video decoder several times in a row...") the way a
  terminated connection does. A 5 s stall that wasn't a real loss (standby, a lid close,
  another app's TDR) costs one recreate, not a frozen stream.

The same 0018 is applied to pwprobe by tools/win-probe/build.sh (0019 is client only).
The build string becomes 6.2.0-daily.196+pv.9 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff9")
  echo
  cat "$diff9"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out9.part"
mv "$out9.part" "$out9"
echo "wrote $out9 ($(wc -c < "$out9") bytes, sha256 $(sha256sum "$out9" | cut -c1-64))"

# ---- 0010: Granite's test-only fault hook (vendored patch 0020), +pv.10 ----
# On top of base + 0001-0009 (= the tree 0009 produced above).
p0020=$shared/0020-pyrovision-granite-test-fault-hook.patch
out10=$outdir/0010-PyroWave-test-only-GPU-fault-hook-build-pv.10.patch
cp -a "$work/post9" "$work/post10"
cp "$p0020" "$work/post10/pyrowave/patches/0020-pyrovision-granite-test-fault-hook.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post10/pyrowave/pyrowave" < "$p0020"
para10='Local patch 0020-pyrovision-granite-test-fault-hook.patch (Pyrovision) adds a test-only
fault hook to Granite, off unless the environment has PYROWAVE_PV_TEST_LOSE_DEVICE=<n>[,<period_s>]
(devices marked lost on purpose, as by patch 0018) or PYROWAVE_PV_TEST_STALL_GPU=<n>[,<ms>]
(a GPU stall that recovers). It logs a banner on stderr when armed.'
printf '\n%s\n' "$para10" >> "$work/post10/pyrowave/VENDOR.txt"
python3 -I - "$work/post10/pyrowave/vendor-pyrowave.ps1" "$para10" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0010-edit.py" "$work/post10"

mapfile -t files10 < <({ printf '%s\n' pyrowave/VENDOR.txt pyrowave/vendor-pyrowave.ps1 \
  pyrowave/patches/0020-pyrovision-granite-test-fault-hook.patch app/app.pro \
  app/streaming/video/pyrowave/pyrowavedecoder.cpp;
  sed -n 's#^+++ b/#pyrowave/pyrowave/#p' "$p0020"; } | LC_ALL=C sort -u)
rm -rf "$work/a10" "$work/b10"
for f in "${files10[@]}"; do
  mkdir -p "$work/a10/$(dirname "$f")" "$work/b10/$(dirname "$f")"
  [[ -f $work/post9/$f ]] && cp "$work/post9/$f" "$work/a10/$f"
  cp "$work/post10/$f" "$work/b10/$f"
done
diff10=$work/body10.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false -c diff.mnemonicPrefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a10 b10 || true) |
  sed -e 's#SRC/a10/#a/#g; s#DST/b10/#b/#g' > "$diff10"
[[ -s $diff10 ]] || { echo "error: empty 0010 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Fri, 13 Nov 2026 03:00:00 +0000"
  echo "Subject: [PATCH 10/10] PyroWave: a test-only GPU fault hook (vendored patch 0020);"
  echo " build +pv.10"
  cat <<'MSG'

0009's lost-device reset (3 resets a minute with 2 s and 4 s backoff, then the stream
ends with an error dialog) could not be triggered on a healthy GPU: the Windows test VM's RTX 30-series GPU
finished every wait in under 1 ms, so GRANITE_BOUNDED_WAIT_MS=1 never fired, and another
process's GPU spin didn't stall the client. This adds a hook that makes the faults on
purpose, through the same code paths. It is off unless one of these is in the environment:

- PYROWAVE_PV_TEST_LOSE_DEVICE=<n>: one device (the first to reach its n-th frame
  context, about its n-th decode) is marked lost the way a real loss is (Granite's
  mark_lost(); the decode returns PYROWAVE_ERROR_DEVICE_LOST and 0009 resets).
- PYROWAVE_PV_TEST_LOSE_DEVICE=<n>,<period_s>: every device, at its n-th frame context or
  period_s seconds after its first, whichever is later: the reset ladder, then the dialog.
- PYROWAVE_PV_TEST_STALL_GPU=<n>[,<ms>]: once, the decoder's GPU queue waits <ms> (default
  6000) on a semaphore only the hook signals: a stall on a GPU that is still alive. Past
  the 5 s bound it costs one recreate; destroying the device releases it at once.

Only those names (case-insensitive on Windows), digits only; a malformed value leaves the hook off. Armed, Granite
prints "PYROVISION TEST FAULT HOOK ARMED: ..." once and a line at every fault on stderr
(past the C API's null logger), and the client logs a warning at every decoder creation:

  PyroWave TEST FAULT HOOK: PYROWAVE_PV_TEST_LOSE_DEVICE=120,1 is set: ...

The same 0020 is applied to pwprobe and pw-decodecheck by tools/win-probe/build.sh.
The build string becomes 6.2.0-daily.196+pv.10 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff10")
  echo
  cat "$diff10"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out10.part"
mv "$out10.part" "$out10"
echo "wrote $out10 ($(wc -c < "$out10") bytes, sha256 $(sha256sum "$out10" | cut -c1-64))"

# ---- 0011: the per-band dequant fix for subgroups below 16 (vendored patch 0021), +pv.11 ----
# On top of base + 0001-0010 (= the tree 0010 produced above).
p0021=$here/0021-pyrovision-dequant-narrow-subgroups.patch
out11=$outdir/0011-PyroWave-dequant-fix-for-subgroups-below-16-build-pv.11.patch
cp -a "$work/post10" "$work/post11"
cp "$p0021" "$work/post11/pyrowave/patches/0021-pyrovision-dequant-narrow-subgroups.patch"
patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post11/pyrowave/pyrowave" < "$p0021"
para11='Local patch 0021-pyrovision-dequant-narrow-subgroups.patch (Pyrovision) takes upstream
pyrowave a32b05e (PR 35): with 4- or 8-wide compute subgroups the dequantisation read its
plane offsets and sign bits from the wrong place. Below 16 the plane costs are summed through
shared memory; at 16 and above nothing changes. The three dequant modules are rebuilt as patch
0006 built them.'
printf '\n%s\n' "$para11" >> "$work/post11/pyrowave/VENDOR.txt"
python3 -I - "$work/post11/pyrowave/vendor-pyrowave.ps1" "$para11" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0011-edit.py" "$work/post11"

mapfile -t files11 < <({ printf '%s\n' pyrowave/VENDOR.txt pyrowave/vendor-pyrowave.ps1 \
  pyrowave/patches/0021-pyrovision-dequant-narrow-subgroups.patch app/app.pro;
  sed -n 's#^+++ b/#pyrowave/pyrowave/#p' "$p0021"; } | LC_ALL=C sort -u)
rm -rf "$work/a11" "$work/b11"
for f in "${files11[@]}"; do
  mkdir -p "$work/a11/$(dirname "$f")" "$work/b11/$(dirname "$f")"
  [[ -f $work/post10/$f ]] && cp "$work/post10/$f" "$work/a11/$f"
  cp "$work/post11/$f" "$work/b11/$f"
done
diff11=$work/body11.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false -c diff.mnemonicPrefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a11 b11 || true) |
  sed -e 's#SRC/a11/#a/#g; s#DST/b11/#b/#g' > "$diff11"
[[ -s $diff11 ]] || { echo "error: empty 0011 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Fri, 13 Nov 2026 17:00:00 +0000"
  echo "Subject: [PATCH 11/11] PyroWave: dequantisation fix for compute subgroups below 16"
  echo " (vendored patch 0021, upstream a32b05e); build +pv.11"
  cat <<'MSG'

Upstream pyrowave a32b05e (PR 35): the per-band dequantisation took its 16 plane byte offsets
from a subgroup scan over the first 16 threads, which covers them only when the subgroup is
at least 16 wide. The decoder asks for 16-128 and falls back to 4-128, so a GPU that can't
run compute 16 wide (Mali-G52: 8) decoded garbage. Below 16 the plane costs are now summed
through shared memory; at 16 and above the old statements run unchanged.

Vendored as pyrowave/patches/0021-pyrovision-dequant-narrow-subgroups.patch: upstream's hunk in
shaders/wavelet_dequant.comp (it applies unchanged next to the fork's 0006 coalesced stores)
and the three wavelet_dequant modules in shaders/slangmosh.hpp rebuilt the way 0006 built
them (glslangValidator, -Os's passes minus eliminate-dead-members: the unchanged source gives
0006's modules exactly, apart from SPIR-V result ID numbering). Nothing else changes.

With 0006's F2 shader fixed the same way, the decoder's self-test reference (this per-band
decode) is right on such GPUs too, so F2 can stay on there. pwprobe gets the same hunk with
upstream's own modules (tools/win-probe/patches/0002).
The build string becomes 6.2.0-daily.196+pv.11 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff11")
  echo
  cat "$diff11"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out11.part"
mv "$out11.part" "$out11"
echo "wrote $out11 ($(wc -c < "$out11") bytes, sha256 $(sha256sum "$out11" | cut -c1-64))"

# ---- 0012: the fragment path on Snapdragon (ask the library per adapter LUID), +pv.12 ----
# On top of base + 0001-0011 (= the tree 0011 produced above). App edits only (moonlight-0012-edit.py).
out12=$outdir/0012-PyroWave-fragment-path-on-Snapdragon-build-pv.12.patch
cp -a "$work/post11" "$work/post12"
python3 -I "$here/moonlight-0012-edit.py" "$work/post12"

files12=(app/app.pro app/streaming/video/ffmpeg-renderers/d3d11pyrowave.cpp
  app/streaming/video/ffmpeg-renderers/d3d11pyrowave.h app/streaming/video/pyrowave/pyrowavecalibrator.cpp
  app/streaming/video/pyrowave/pyrowavedecoder.cpp)
rm -rf "$work/a12" "$work/b12"
for f in "${files12[@]}"; do
  mkdir -p "$work/a12/$(dirname "$f")" "$work/b12/$(dirname "$f")"
  cp "$work/post11/$f" "$work/a12/$f"
  cp "$work/post12/$f" "$work/b12/$f"
done
diff12=$work/body12.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false -c diff.mnemonicPrefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a12 b12 || true) |
  sed -e 's#SRC/a12/#a/#g; s#DST/b12/#b/#g' > "$diff12"
[[ -s $diff12 ]] || { echo "error: empty 0012 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Sun, 15 Nov 2026 17:00:00 +0000"
  echo "Subject: [PATCH 12/12] PyroWave: the fragment path on Snapdragon (ask the library per"
  echo " adapter, not the DXGI vendor id); build +pv.12"
  cat <<'MSG'

0005 decides whether the decode planes are also render targets (the fragment path renders into
them) from DXGI_ADAPTER_DESC.VendorId, accepting only 0x5143 (Qualcomm) and 0x13B5 (Arm). On an
ARM64 laptop (Adreno X1-85) DXGI reports Qualcomm's ACPI id 0x4D4F4351 ("QCOM") while
Vulkan reports 0x5143, so the client logged

  PyroWave surfaces: storage (adapter vendor 4d4f4351: this GPU's driver decodes with compute)
  PyroWave decode path: compute (the driver prefers fragment, but the surfaces aren't render targets)

and never took the fragment path, which pwprobe measures 24-27 % faster on that laptop.

Now D3D11PyroWaveSurfaces::renderTargetsFor asks the PyroWave library: it makes a device for
the adapter's LUID the way the decoder does (pyrowave_create_device_by_compat), asks
pyrowave_decoder_device_prefers_fragment_path, destroys the device and remembers the answer per
LUID for the process. The calibrator, which already makes that device per adapter, hands its
answer to the same cache. Only when the library makes no device for the adapter does the vendor
id decide, and that list now has 0x4D4F4351 as well. The surfaces' log line says which:
"(asked the PyroWave library)" or "(by vendor id: ...)". NVIDIA, AMD and Intel drivers prefer
compute, so their planes get exactly the flags they had. PV_PYROWAVE_FORCE_COMPUTE=1 still
forces the compute path.

The build string becomes 6.2.0-daily.196+pv.12 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff12")
  echo
  cat "$diff12"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out12.part"
mv "$out12.part" "$out12"
echo "wrote $out12 ($(wc -c < "$out12") bytes, sha256 $(sha256sum "$out12" | cut -c1-64))"

# ---- 0013: payload tail and a lost device's instance (vendored 0022 and 0023), +pv.13 ----
# On top of base + 0001-0012 (= the tree 0012 produced above).
p0022=$shared/0022-pyrovision-payload-tail.patch
p0023=$shared/0023-pyrovision-granite-lost-device-instance.patch
out13=$outdir/0013-PyroWave-payload-tail-and-lost-device-instance-build-pv.13.patch
cp -a "$work/post12" "$work/post13"
for p in "$p0022" "$p0023"; do
  cp "$p" "$work/post13/pyrowave/patches/"
  patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$work/post13/pyrowave/pyrowave" < "$p"
done
para13='Local patch 0022-pyrovision-payload-tail.patch (Pyrovision) pads the payload of every frame
with 2560 zero bytes, the size of the longest block rounded up. Local patch
0023-pyrovision-granite-lost-device-instance.patch (Pyrovision) keeps the VkInstance of a lost
device, since a driver thread may still run. The TV library is built with both, and
with 0018 and 0019.'
printf '\n%s\n' "$para13" >> "$work/post13/pyrowave/VENDOR.txt"
python3 -I - "$work/post13/pyrowave/vendor-pyrowave.ps1" "$para13" <<'PY'
import sys
path, para = sys.argv[1], sys.argv[2]
s = open(path, newline="").read()
marker = '"@ | Set-Content -Encoding utf8 (Join-Path (Split-Path $Destination) "VENDOR.txt")'
assert s.count(marker) == 1, "VENDOR block end not found"
s = s.replace(marker, "\n" + para + "\n" + marker)
open(path, "w", newline="").write(s)
PY
python3 -I "$here/moonlight-0013-edit.py" "$work/post13"

mapfile -t files13 < <({ printf '%s\n' pyrowave/VENDOR.txt pyrowave/vendor-pyrowave.ps1 app/app.pro \
  "pyrowave/patches/${p0022##*/}" "pyrowave/patches/${p0023##*/}";
  sed -n 's#^+++ b/#pyrowave/pyrowave/#p' "$p0022" "$p0023"; } | LC_ALL=C sort -u)
rm -rf "$work/a13" "$work/b13"
for f in "${files13[@]}"; do
  mkdir -p "$work/a13/$(dirname "$f")" "$work/b13/$(dirname "$f")"
  [[ -f $work/post12/$f ]] && cp "$work/post12/$f" "$work/a13/$f"
  cp "$work/post13/$f" "$work/b13/$f"
done
diff13=$work/body13.diff
(cd "$work" && git -c core.quotepath=off -c diff.noprefix=false -c diff.mnemonicPrefix=false diff --no-index --no-color --no-ext-diff \
  --src-prefix=SRC/ --dst-prefix=DST/ a13 b13 || true) |
  sed -e 's#SRC/a13/#a/#g; s#DST/b13/#b/#g' > "$diff13"
[[ -s $diff13 ]] || { echo "error: empty 0013 diff" >&2; exit 1; }
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: Pyrovision <pyrovision@users.noreply.github.com>"
  echo "Date: Tue, 22 Dec 2026 17:00:00 +0000"
  echo "Subject: [PATCH 13/13] PyroWave: pad the payload with zero bytes, and keep a lost"
  echo " device's VkInstance (vendored patches 0022 and 0023); build +pv.13"
  cat <<'MSG'

0022: the decoder pads the payload of every frame with 2560 zero bytes, the longest block's size
rounded up.

0023: the client's decoder device comes from pyrowave_create_device_by_compat, so the library
owns its VkInstance. After a lost GPU, 0009 recreates the decoder. Granite leaks the lost VkDevice
(0018) and its VkInstance, which keeps the driver loaded: one of its threads may still run.

Both are vendored as pyrowave/patches/0022-... and 0023-... plus their applied hunks. The TV app's
library is built with them too, and since 2026-12-22 with 0015-0019: 0019 is not client only.
The build string becomes 6.2.0-daily.196+pv.13 (app/app.pro).

Generated by client/pyrowave-decoder/make-moonlight-patch.sh in the Pyrovision repository.
---
MSG
  (cd "$work" && git apply --stat "$diff13")
  echo
  cat "$diff13"
  echo "-- "
  echo "2.51.0"
  echo
} > "$out13.part"
mv "$out13.part" "$out13"
echo "wrote $out13 ($(wc -c < "$out13") bytes, sha256 $(sha256sum "$out13" | cut -c1-64))"
