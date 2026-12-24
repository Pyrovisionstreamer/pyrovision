# Licences of the files in client/

`client/` holds the Windows client's changes to two upstream projects, and Pyrovision's helper
scripts. Each part follows its upstream:

- **Moonlight patches** (`windows/moonlight-patches/0001-*.patch` to `0012-*.patch`): changes to
  Moonlight for Windows (https://github.com/Nonary/moonlight-qt, a fork of moonlight-qt), which is
  licensed under the GNU General Public License version 3. The patches are under that same licence.
  One exception: the PyroWave patches (next item), which these patches carry as
  `pyrowave/patches/00NN-*.patch` and also apply to the fork's vendored PyroWave source: that code
  follows PyroWave's licence as the next item says, in both places.
- **PyroWave patches**: changes to PyroWave (https://github.com/Themaister/pyrowave) and to the
  Granite library it vendors, both licensed under the MIT licence. They are numbered in the fork's
  own series of PyroWave patches, which is separate from the Moonlight patches' numbering:
  PyroWave patches 0012, 0013 and 0014 are carried inside Moonlight patches 0002, 0003 and 0005
  and have no separate copy here; PyroWave patches 0015 to 0020 are
  `../tv/tools/pyrowave/patches/0015-*.patch` to `0020-*.patch`, 0022 and 0023 are
  `../tv/tools/pyrowave/patches/0022-*.patch` to `0023-*.patch` (shared with the TV app's tree) and
  0021 is `pyrowave-decoder/0021-*.patch`, carried by Moonlight patches 0006 to 0011 and 0013.
  PyroWave patches 0012, 0018, 0020 and 0023 change Granite. Upstream's code keeps upstream's licence;
  the new code in each patch is MIT, as the patch's header says (for example "New code (c) 2026
  Pyrovision Inc., MIT."). `pyrowave-decoder/patch-header.txt` is the header of PyroWave patch 0015
  and, like it, MIT.
- **Scripts and other source of ours** (`*.sh`, `*.py`, in `windows/` the build wrappers `*.cmd`,
  the packaging script `post-package.ps1` and `7z-standin.c`, and the reset limiter
  `pyrowave-decoder/pyrowaveresetlimiter.h` with its test `reset-limiter-test.cpp`, the header that
  Moonlight patch 0009 copies into the fork): GPL-3.0-only, as the `SPDX-License-Identifier` line
  near the top of each says.
- **Documentation** (the `README.md` files, `windows/BUILD.md` and this file): GPL-3.0-only, like
  the scripts.

The full licence texts: the GNU General Public License version 3 is in the repository's `LICENSE`
file; PyroWave's and Granite's MIT licences are in their repositories' `LICENSE` files (in the
fork, at `pyrowave/pyrowave/LICENSE` and `pyrowave/pyrowave/Granite/LICENSE`). Two more libraries
are compiled into the Windows client's `Moonlight.exe` unchanged: volk (MIT), which Granite
vendors, at `pyrowave/pyrowave/Granite/third_party/volk/LICENSE.md` in the fork, and LZ4
(BSD-2-Clause), which the fork uses for PyroWave compression, at `third-party/lz4/LICENSE`. The
Windows zip's `LICENSE-PyroWave-Granite.txt` carries all four notices.
