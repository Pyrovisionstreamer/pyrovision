# Building Pyrovision's Windows Moonlight client (x64 and ARM64)

The client is Nonary/moonlight-qt `v6.2.0-daily.196` plus the patches in
`client/windows/moonlight-patches/`, built with the fork's own `scripts\build-arch.bat` and
packaged by `client/windows/post-package.ps1`. Apply all the patches (0001-0013) and give
`post-package.ps1` the build string `6.2.0-daily.196+pv.13`: it requires `+pv.N` for N patches,
and it rejects a build without the decode-fixes log line that 0007 adds.

The toolchain and steps below are the ones recorded for the test zips built on a Windows test VM
on 2026-11-12 (`+pv.6` from 0001-0006, `+pv.7` from 0001-0007). Later builds (`+pv.8` and on)
weren't recorded here.

Everything in the toolchain table comes from outside this repository. This folder has the four
files the build uses: `build-arm64.cmd`, `build-x64.cmd`, `7z-standin.c` and `post-package.ps1`.
Since those builds, their comments and example paths have changed. The default Qt and tools paths
of the two wrappers (`QT_ARM64` / `QT_X64`, `TOOLS`) are now `C:\build\...` placeholders: edit
them. Two later changes haven't run on Windows yet:

- `post-package.ps1` checks that the source tree's commit as many commits back from `HEAD` as
  there are patches is the pinned one, adds `LICENSE-PyroWave-Granite.txt` (now with the volk
  and LZ4 notices too) and describes patches 0008-0013 in `CHANGES-PYROVISION.txt`;
- `7z-standin.c` bounds its command line, doubles a `'` in a path and refuses a path with `"`,
  `%` or a non-ASCII character.

## Toolchain

| Tool | Version | From |
|---|---|---|
| VS 2022 Build Tools | 17.14, MSVC 14.44.35207, with `Microsoft.VisualStudio.Component.VC.Tools.ARM64` | Visual Studio Installer |
| VC++ runtime | 14.44.35112 (`VC\Redist\MSVC\…\x64`, `\arm64`) | with the tools |
| Python | 3.12.10, python.org NuGet `python.3.12.10.nupkg` (`0eb85c2dfccccf1b17352de4c397f69194035b7d37149eacc16f1147d93de3b8`), unpacked, not installed | nuget.org |
| aqtinstall | git `073e34d7c2ab4ae6961ed7cca690b3abd5ba5a7e` (3.3.1.dev94, the CI's pin); the released 3.3.0 can't find 6.11.1 | `pip install --target … git+https://github.com/miurahr/aqtinstall@073e34d7…` |
| Qt | 6.11.1 `win64_msvc2022_64` + `win64_msvc2022_arm64_cross_compiled` | aqt → download.qt.io |
| moonlight-qt-deps | v8: `windows-x64.zip` `9f906c7e4c10ce41bda3c9b499f74c5a4b07f37ddea84e5d871e1c681267a3a0`, `windows-ARM64.zip` `f798185f54ce0f703be5337178724a1a279ee26c85980564a97ea5109b3f99a2` | github.com/moonlight-stream/moonlight-qt-deps/releases |
| WiX | `WixToolset.Sdk/7.0.0` (the wixproj's), restored by `msbuild -Restore` | nuget.org |

## Workarounds (outside the patches)

1. **Build Tools aren't found.** build-arch.bat runs `vswhere -latest` without `-products *`, which
   never matches Build Tools. `build-x64.cmd` / `build-arm64.cmd` call `vcvarsall.bat x64` /
   `x64_arm64` first and preset `VC_REDIST_DLL_PATH`; build-arch.bat's own lookups then find
   nothing and keep them.
2. **No 7-Zip.** build-arch.bat zips the symbols with `7z a`. `7z-standin.c` builds a `7z.exe` that
   does just that with `Compress-Archive` (`gcc -O2 -static -o 7z.exe 7z-standin.c`; MSVC `cl
   7z-standin.c` works too). It's an exe, not a .cmd, so the batch returns without editing
   build-arch.bat. Put it in the wrappers' `TOOLS` folder.
3. **Pass aqt an absolute output folder** (`-O C:\…\Qt`). Otherwise the ARM64 package's
   `host-qmake.bat` and `host-qtpaths.bat` point at a relative x64 Qt path.
4. **Unpack the deps with `tar -xf`**, not `Expand-Archive`, which left out half of the x64 zip once.
   A `Release` build doesn't run `setup-deps.ps1` (only `signed-release` does), so unpack both
   zips into `<src>\libs\windows` first.

## Steps

```
git clone --recurse-submodules --branch v6.2.0-daily.196 https://github.com/Nonary/moonlight-qt src
cd src
git rev-parse HEAD                                   (must print 76ee502543a2305afe06205644611975e3636737)
git am <pyrovision>\client\windows\moonlight-patches\*.patch   (no --3way; LF patches, core.autocrlf=false)
tar -xf windows-x64.zip   -C libs\windows
tar -xf windows-ARM64.zip -C libs\windows
set CI_VERSION=6.2.0-daily.196                       (the wrappers default to it)
<pyrovision>\client\windows\build-arm64.cmd       -> build\deploy-arm64-release
<pyrovision>\client\windows\build-x64.cmd         -> build\deploy-x64-release
powershell -NoProfile -ExecutionPolicy Bypass -File <pyrovision>\client\windows\post-package.ps1 ^
  -DeployFolder build\deploy-arm64-release -Arch arm64 -SourceTree . ^
  -PatchDir <pyrovision>\client\windows\moonlight-patches -BuildString 6.2.0-daily.196+pv.13 -OutDir <out>
```

`<pyrovision>` is a checkout of this repository and `<out>` any output folder. Edit the paths at
the top of the two wrappers (VS, Qt, the tools folder). On a 6-core VM, ARM64 takes about 12
minutes to build and x64 about 10.

`post-package.ps1` refuses:

- a `Moonlight.exe` that lacks the build string or the PyroWave decoder, or still has the "not
  available in this build" stub;
- a source tree whose commit as many commits back from `HEAD` as there are patches isn't
  `76ee5025` (it doesn't compare those commits with the patches or look for uncommitted edits);
- PyroWave, Granite, volk or LZ4 licence files that aren't the pinned ones (it checks their
  SHA-256; `LICENSE-PyroWave-Granite.txt` carries all four: PyroWave, Granite and volk under MIT,
  LZ4 under BSD-2-Clause).

It writes `MoonlightPortable-<arch>-<build>.zip` (portable mode on, plus LICENSE.txt,
LICENSE-PyroWave-Granite.txt, SOURCE.txt, CHANGES-PYROVISION.txt and patches\) and its
`.sha256`.
