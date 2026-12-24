# Pyrovision's Moonlight patches for Windows on ARM

Base: `v6.2.0-daily.196` of https://github.com/Nonary/moonlight-qt (`76ee5025`). Apply the
patches in order with `git am`; `client/windows/BUILD.md` says how to build and package the
client. The zip's GPL files (`CHANGES-PYROVISION.txt`, `SOURCE.txt`, `patches\`, `LICENSE.txt`)
come from the packaging script `client/windows/post-package.ps1`.

| Patch | What it does |
|---|---|
| 0001 | Enables the PyroWave decoder on Windows ARM64 |
| 0002 | NEON for Granite on MSVC ARM64 |
| 0003 | Prefers Qualcomm's Vulkan driver over Dozen and logs the decode device |
| 0004 | Logs the Pyrovision build first; no update offers |
| 0005 | Render-target surfaces for PyroWave's fragment path, and logs failures |
| 0006 | Vendors the decoder patch `tv/tools/pyrowave/patches/0015-pyrovision-decode-speed.patch` (fixes F0, F2 and F3) |
| 0007 | Logs the decode fixes in use, through a new C call (`pyrowave_decoder_get_pv_decode_fixes()`, vendored 0016) |
| 0008 | Logs the self-test result, and keeps a PyroWave pipeline cache file per GPU and driver version (vendored 0017) |
| 0009 | Recreates the decoder when the GPU is lost (vendored 0018 and 0019) |
| 0010 | A test-only GPU fault hook (vendored 0020) |
| 0011 | The per-band dequant fix for subgroups below 16 (vendored 0021) |
| 0012 | Lets the fragment path run on Snapdragon |
| 0013 | The payload is padded with zero bytes, and a lost GPU's Vulkan instance is kept (vendored 0022 and 0023) |

0006-0013 are generated, not hand-edited: `client/pyrowave-decoder/make-moonlight-patch.sh`
rebuilds them, and the maintainers' `check.sh` (not in this repository; see
`client/pyrowave-decoder/README.md`) checks that the vendored copies are byte-identical. pwprobe,
the maintainers' decode benchmark, applies the same 0015, so the probe and the client run one
decoder.

**Decoder options.** The default is F0 only; F2 and F3 are opt-in (`PYROWAVE_PV_OPT=f0,f2,f3`
or `all`). With F2 or F3 asked for, the decoder runs a self-test when it's created and turns off
a fix whose output isn't identical. `PYROWAVE_PV_OPT=none` falls back to the previous decode, and
`noselftest` skips the self-test. 0007 logs one line right after "PyroWave decoder ready":
`PyroWave decoder options: F0 on, F2 off, F3 off, payload storage mode 2
(PYROWAVE_PV_OPT=unset)`; each fix is on, off, UNAVAILABLE (asked for, fell back) or "n/a
(compute path)".

**Lost GPU.** After 0009, a GPU wait that takes longer than 5 s, or a failed submit, marks the
device lost. The client then resets the decoder (`SDL_RENDER_DEVICE_RESET`) at most 3 times a
minute per session; a 4th loss within the minute ends the stream with an error dialog. Each loss
leaks about 100 kB and a driver thread (RADV, 25 cycles). The test hook in 0010 is off unless the
environment has `PYROWAVE_PV_TEST_LOSE_DEVICE=<n>`, `PYROWAVE_PV_TEST_LOSE_DEVICE=<n>,<period_s>`
or `PYROWAVE_PV_TEST_STALL_GPU=<n>[,<ms>]`. When it's armed, the client logs
`PyroWave TEST FAULT HOOK: <name>=<value> is set` at every decoder creation.

**Snapdragon.** DXGI reports an Adreno X1-85's vendor as 0x4D4F4351 ("QCOM"), not 0x5143, so up
to 0011 that laptop never took the fragment path. 0012 asks the PyroWave library per adapter
whether the driver prefers the fragment path, and keeps compute when D3D11 interop rejects
render targets. `PV_PYROWAVE_FORCE_COMPUTE=1` forces compute.

## Status

- 0001-0005 built as `6.2.0-daily.196+pv.5` (build id `70a3c40826`) and were checked on a
  Windows test machine; that report is not in this repository.
- As of 2026-11-15, the zips given to testers so far are `+pv.10`, and no client build with 0011
  or 0012 exists.
- PyroWave's fragment path (0005) hasn't run anywhere yet: it needs an Adreno.
- Nothing has run at a dequant subgroup size below 16.

Each patch from 0007 sets the build string `6.2.0-daily.196+pv.N` in `app/app.pro`, so 0001-0013
build `+pv.13`.
