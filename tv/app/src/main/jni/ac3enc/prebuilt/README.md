# FFmpeg prebuilt libraries (AC-3 encoder)

`libavcodec.so` and `libavutil.so` for `armeabi-v7a`, `arm64-v8a`, `x86` and `x86_64`: FFmpeg
9.1 with only the `ac3_fixed` encoder, LGPL-2.1-or-later (no `--enable-gpl`, no
`--enable-nonfree`), shared so they can be replaced (LGPL 2.1 section 6). Used by `libpyroac3.so`
(`../ac3enc_core.c`, `../ac3enc_jni.c`) for 5.1 as AC-3 over HDMI ARC
(`docs/design/tv-ac3-output.md`). Licence text and source pointer: `tv/NOTICE`.

**Not in release builds** until counsel clears the AC-3 patents (owner decision 2026-12-07):
`tv/app/build.gradle` leaves these and `libpyroac3.so` out of release APKs and sets
`BuildConfig.AC3_OUTPUT` false there. The public source leaves the libraries out too; a debug
build without them has no AC-3 output.

## Provenance

Built by `tv/tools/build-ffmpeg-ac3.sh --install` (2026-12-07); `PROVENANCE` is its record
(tarball URL and SHA-256, NDK, compiler, the configure line per ABI, and per library its size,
SHA-256 and needed libraries).

- Source: https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz, SHA-256
  `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`. The hash was taken after
  `gpg --verify ffmpeg-9.1.tar.xz.asc` gave `VALIDSIG FCF986EA15E6E293A5644F10B4322F04D67658D8`,
  the release key that https://ffmpeg.org/download.html names (key file
  https://ffmpeg.org/ffmpeg-devel.asc), 2026-12-07.
- NDK `30.0.16248370` (the one `tv/app/build.gradle` names), API 30 (the app's minSdk), LOAD
  segments 16 KB aligned, build id sha1, `llvm-strip --strip-unneeded`. The x86 ABIs (emulator
  only) are built without hand-written x86 assembly (no nasm needed); ARM keeps NEON.
- Reproducible on the PC that built them: two builds in different folders gave the same bytes
  (2026-12-07). Folder paths are mapped out by a compiler wrapper, so configure's arguments
  (embedded by `avcodec_configuration()`) hold no path.
- Not rebuilt in CI: that would download the tarball at CI time (an owner decision; see the
  design note). Check by hand: `tv/tools/build-ffmpeg-ac3.sh --out DIR` prints each library's
  SHA-256; compare with `PROVENANCE`.

## Tests

`tv/tools/test-ac3enc-native.sh` builds the same configuration for the PC and checks the
wrapper: a bit rate outside the AC-3 table is refused, every frame is 2560 bytes at 640 kbit/s
and starts `0B 77`, ffprobe reads 6-channel AC-3 at 48 kHz, each test tone decodes on its own
channel, and it prints the encode time per frame.
