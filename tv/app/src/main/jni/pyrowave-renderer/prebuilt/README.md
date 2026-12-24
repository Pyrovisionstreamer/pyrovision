# PyroWave prebuilt libraries

`libpyrowave-shared.so` for `arm64-v8a` and `x86_64`, C API 0.6.0: Hans-Kristian Arntzen's
PyroWave with Granite (MIT), volk (MIT) and the Vulkan headers (Apache-2.0 or MIT), plus the
patch series below. Patch 0001 comes from Vibepollo and is GPL-3.0, so the library as shipped
is distributed under GPL-3.0 with the app (GPL-3.0), the MIT notices kept; licence texts in
`tv/NOTICE` and `third_party/pyrowave/`.

## Provenance

`tv/tools/build-pyrowave.sh` built them (2026-12-22) from pinned sources. `PROVENANCE` next to
this file is that script's record: source commits, patch and header sha256, the embedded SPIR-V
bank, NDK, compile line, and per ABI the sha256, needed libraries, exported-symbol hash and
alignment.

| Source | Commit |
|---|---|
| PyroWave, https://github.com/Themaister/pyrowave | `186f0393b77f7755953b5ecde994bb1cec2e4155` (the engine's; bitstream id `186f0393`) |
| Granite, https://github.com/Themaister/Granite | `53090429539bf3404250d18fe58db971f0907c04` (newer than the `b6cffd5` PyroWave's `checkout_granite.sh` names; see below) |
| volk | `47cddf7ed97b94118a08aacb548a411188e016cc` (Granite's submodule) |
| Vulkan-Headers | `6802bb4733b63ed5efd3adb308a6c885ef180ea1` (Granite's submodule) |

The engine vendors the same PyroWave, volk and Vulkan-Headers commits (Vibepollo's
`third-party/pyrowave/VENDOR.txt`), with Granite `b6cffd5`, the commit 186f0393's
`checkout_granite.sh` names. The TV library takes Granite `53090429` instead (2026-11-13) for
Vulkan 1.1 devices such as the NVIDIA Shield TV: it brings upstream fa034b8e (a fix for a
self-deadlock on devices without timeline semaphores) and 68b76c13 (the emulation paths for
devices without synchronization2). On a device with synchronization2 and timeline semaphores,
as the renderer has on Vulkan 1.3, the decoder makes the same Vulkan calls as with `b6cffd5`.
`build-pyrowave.sh` still checks that `checkout_granite.sh` names exactly `b6cffd5`
(`PYROWAVE_NAMED_GRANITE_COMMIT`), so a PyroWave change that moves it fails the build.

Build settings: NDK `30.0.16248370` (the one `tv/app/build.gradle` names), android-26, Release,
CMake with Ninja, `-ffile-prefix-map` for the source, build and NDK folders, LOAD segments 16 KB
aligned, build id sha1, stripped with `llvm-strip --strip-unneeded`. The libraries link only
libc, libm, libdl and liblog (libc++ static).

| ABI | Size | SHA-256 |
|---|---|---|
| arm64-v8a | 1,306,296 | `d28c2bce747378e775173cb14272478fd56a08f17b856c471c64ccb8c9c8a575` |
| x86_64 | 1,369,120 | `15811c110c9b9e8510aae5d86c3a6c09ba15031ac8d8bdb50fb044f01e121d7e` |

The build is reproducible: two builds on the PC that built them gave these bytes. CI's `tv-app /
pyrowave` job rebuilds them on every TV change and fails when the bytes differ or when
`PROVENANCE` names another NDK than `build.gradle` (`PYROWAVE_REQUIRE_IDENTICAL: '1'` in
`tv-app.yml`; `'0'` turns both into warnings). It always fails when a source record in
`PROVENANCE` differs from the fresh build's. `release.yml` neither rebuilds nor checks them: a
tagged tree's libraries were checked by `tv-app` on the push that last changed `tv/`, if that run
was green, and nothing in `release.yml` enforces it.

## Patches (`tv/tools/pyrowave/patches`)

The build applies the patches that the folder's `series` file lists, in that order. A patch in
the folder that `series` doesn't list isn't built; the build names it in a warning.

1. `0001-decoder-reject-short-block.patch`: the decoder refuses a block shorter than its header
   (a zero-length duplicate block made it loop forever on network input). Taken from the
   engine's Vibepollo patch 0003 (GPL-3.0; it credits Punktfunk's patch 0008): the same check
   and log line, a shorter comment.
2. `0002-idwt-frag-edge-handling-a0d2e71.patch`: upstream a0d2e71 (2026-10-13), fragment-path
   iDWT edge handling (upstream issue 29).
3. `0003-dequant-narrow-subgroups-a32b05e.patch`: upstream a32b05e (2026-11-11, PR 35),
   dequantisation offsets on GPUs whose compute subgroups are narrower than 16.

The patches from 0015 are ours (MIT) and the Windows client uses the same files:

4. `0015-pyrovision-decode-speed.patch`: faster decode paths. F0, the fragment path's edge fix,
   is on by default; F2 and F3 are off unless `PYROWAVE_PV_OPT` asks for them.
5. `0016-pyrovision-decode-fixes-c-api.patch`: the C API says which of those a decoder uses.
6. `0017-pyrovision-selftest-and-pipeline-cache-c-api.patch`: the C API gives F2 and F3's
   self-test result, and saves and loads the device's pipeline cache.
7. `0018-pyrovision-granite-bounded-waits.patch`: a GPU wait gives up after 5 s and marks the
   device lost. Two waits keep no bound: a driver that blocks in the query read-back of each
   frame (lavapipe does), and `vkDeviceWaitIdle` on a device without timeline semaphores (Vulkan
   1.1). `tv/tools/pyrowave/granite_wait_audit.py` fails CI when the waits with no timeout are not
   the ones it lists, or when one of this patch's main guards is gone; its docstring names what it
   can't see.
8. `0019-pyrovision-lost-device-c-api.patch`: `pyrowave_device_is_lost()` and
   `PYROWAVE_ERROR_DEVICE_LOST`.
9. `0022-pyrovision-payload-tail.patch`: pads the payload with 2560 zero bytes, the longest
   block's size rounded up.
10. `0023-pyrovision-granite-lost-device-instance.patch`: a lost device's `VkInstance` is leaked
    with it if the library made it. The app lends its own device and instance.

`0020-pyrovision-granite-test-fault-hook.patch` isn't in `series`: it lets an environment
variable fake a lost or stalled GPU. Only `build-pyrowave.sh --host`, the test library, adds it,
and `check-prebuilt.py` fails if a shipped library has it.

Patches 2 and 3 change shader sources only. The compiled modules are upstream's own: the build
splices a0d2e71's `idwt_fs[0..2]` and a32b05e's `wavelet_dequant[0..2]` into 186f0393's
`shaders/slangmosh.hpp` (`tv/tools/pyrowave/pyrowave_bank.py`), checks that nothing else in the
bank changed, and pins the result's sha256. There's no wire-format change: the encoder side is
untouched, and upstream changed no bitstream code between 186f0393 and a32b05e.

## Why it replaced the Artemis prebuilt

Until 2026-11-13 these were the libraries from joemossjr16's Artemis PyroWave fork
(https://github.com/joemossjr16/artemis-android-pyrowave, commit `387d3a5`), with no recorded
source. They were unmodified upstream 186f0393 and lacked both shader fixes above. Without
a0d2e71, the fragment path's 8 px strips along the top and left edges decode at 32.5 dB in luma
and chroma is wrong at all four edges, against 57.4 dB inside the picture (host decode test,
RADV). With it every strip is 57.0 to 58.1 dB. On a GPU with 4- or 8-wide compute subgroups the
old library decoded garbage. The new libraries keep its 42 exported functions, needed libraries
and C API version, and add the 5 functions of patches 0016, 0017 and 0019.

Only 64-bit ABIs: the app's renderer accepts Vulkan 1.1 GPUs (the Shield TV runs 64-bit apps;
tested on a PC with RADV forced to 1.1, not on a Shield). The 32-bit devices it ships to (the Fire
TV 4K Max gen 2 runs 32-bit userspace) fail its other checks (no `shaderInt16`). The library loads
Vulkan itself. `include/pyrowave/pyrowave.h` is 186f0393's header with those patches' additions, and
the renderer refuses any other API minor at runtime.

## The self-test's reference frame

The capability self-test decodes a known bitstream on both decode paths
(`../pyrowave_reference.h`). That bitstream and its pass levels are in
`../pyrowave_reference_data.h`, made by `tv/tools/make-pyrowave-reference.sh` on a PC with a
Vulkan GPU. `tv/tools/pyrowave/REFERENCE` records its sha256 and size, and
`tv/tools/pyrowave/reference_tool.py check` (in `test-pyrowave-native.sh`) checks the embedded
bytes against it. Encoding again gives the same picture but not the same bytes, so the
checked-in bitstream is the artifact, not something to rebuild and compare. The levels come from
one desktop GPU (RADV), and the first device run must record every `*.src.marginDb` and any
`nearLevel` before they're trusted.

Without the reference, the file is a placeholder that turns PyroWave off on every device:
`test-pyrowave-native.sh` (the gate, `tv-app` CI) fails on it unless
`PYROWAVE_ALLOW_PLACEHOLDER=1`, and `release.yml` always does. The libraries' patches don't
change the bitstream format, so a library rebuild doesn't need a new reference; a new PyroWave
commit does.

## Rebuilding

```
tv/tools/build-pyrowave.sh --check tv/app/src/main/jni/pyrowave-renderer/prebuilt
```

then copy `<out>/<abi>/libpyrowave-shared.so` and `<out>/PROVENANCE` here (`<out>` defaults to
`~/Work/.scratch/pv-dev/pyrowave-build/patched`) and update the table above. A change to the
NDK pin (`ndkVersion` in `build.gradle`) must rebuild and commit these libraries and
`PROVENANCE` in the same change: `tv-app / pyrowave` fails while `PROVENANCE` names another NDK.
So must a change to a patch or a source pin.

## Source of a release (the TV PyroWave source bundle)

Each release attaches `pyrovision-tv-pyrowave-X.Y.Z-source.tar.zst` (with
`SOURCES-tv-pyrowave.txt` beside it): the upstream trees these libraries are built from, exactly
as pinned, unpatched and without `.git`. It also has `SOURCES.txt` (each tree's upstream, commit,
git tree, licence files and file-listing sha256, and the script's pins) and `manifest/` (the
commit objects and trees). Our part (the script, the patches and these libraries with
`PROVENANCE`) is in the tag's `pyrovision-X.Y.Z-source.tar.gz`. `release.yml` makes the bundle
with `tv/tools/build-pyrowave.sh --source-bundle` and checks it with
`scripts/ci/check-tv-source-bundle.sh`. The same pins, VERSION and zstd give the same bytes.

To check a bundle (from the tag's tree; no network):

```
tv/tools/build-pyrowave.sh --check-source-bundle pyrovision-tv-pyrowave-X.Y.Z-source.tar.zst
```

This proves the bundle's **content** is exactly the pinned sources: one zstd frame of a tar that
is byte for byte the canonical tar of the verified tree, in which every file hashes to the git
tree of a commit object with the pinned id. It also checks that this folder's `PROVENANCE` names
those pins and the patch series and records these libraries' sha256. It does **not** prove that
the compressed encoding carries nothing else; `--strict-bytes` adds that, but only holds with the
zstd version that made the bundle. The check works in a private folder in `$TMPDIR` (or `/tmp`),
removed on exit; with `--out DIR` it works there and leaves its inputs `bundle-entries.txt` and
`bundle-pins.txt` in DIR.

To rebuild these libraries from the tag and the bundle alone, with no network (the NDK
`tv/app/build.gradle` names must be installed; `--sources` is required and must be a new or
empty folder, else the script refuses):

```
tv/tools/build-pyrowave.sh --from-bundle pyrovision-tv-pyrowave-X.Y.Z-source.tar.zst \
  --sources ~/pyrowave-from-bundle --check tv/app/src/main/jni/pyrowave-renderer/prebuilt
```

It checks the bundle as above, writes its objects into the source cache, builds with `--offline`
and compares the result with this folder byte for byte. Done once on 2026-11-14 for both ABIs
(NDK 30.0.16248370, an empty cache): identical, with nothing fetched.
