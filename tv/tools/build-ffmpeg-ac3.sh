#!/bin/bash
# Builds the TV app's AC-3 encoder libraries, libavcodec.so and libavutil.so, from the pinned
# FFmpeg release tarball: only the ac3_fixed encoder, LGPL-2.1-or-later (no --enable-gpl, no
# --enable-nonfree), shared libraries so a user can swap in their own build (LGPL 2.1 section 6).
# See tv/app/src/main/jni/ac3enc/prebuilt/README.md and docs/design/tv-ac3-output.md.
#
# NOT FOR RELEASE until counsel clears the AC-3 patents (owner decision 2026-12-07): the release
# build leaves these libraries out of the APK (tv/app/build.gradle, PYRO_AC3_OUTPUT).
#
#   tv/tools/build-ffmpeg-ac3.sh [--abi armeabi-v7a,arm64-v8a,x86,x86_64] [--out DIR]
#                                [--sources DIR] [--jobs 4] [--offline] [--install]
#   tv/tools/build-ffmpeg-ac3.sh --host --out DIR [--sources DIR] [--jobs 4] [--offline]
#   tv/tools/build-ffmpeg-ac3.sh --print-ndk
#
#   --abi      Android ABIs (default all four; release keeps only the ARM two), with the NDK
#              tv/app/build.gradle names, under $ANDROID_HOME (default ~/Android/Sdk)
#   --host     the same configuration for this Linux PC (tv/tools/test-ac3enc-native.sh)
#   --out      work folder (default tv/app/build/ffmpeg-ac3); libraries land in OUT/lib/<abi>
#   --sources  tarball cache (default ~/pv-dev/ffmpeg-sources); the tarball is fetched once
#              and always checked against FFMPEG_SHA256 before use
#   --offline  never download; fail when the tarball is not in the cache
#   --install  copy the libraries and headers into the prebuilt folder and write its PROVENANCE
set -euo pipefail

FFMPEG_VERSION=9.1
FFMPEG_URL=https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
ANDROID_API=30

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
prebuilt="$tv_dir/app/src/main/jni/ac3enc/prebuilt"
abis=armeabi-v7a,arm64-v8a,x86,x86_64
out="$tv_dir/app/build/ffmpeg-ac3"
sources="$HOME/pv-dev/ffmpeg-sources"
jobs=4 offline=0 install=0 host=0 print_ndk=0
while (($#)); do
  case $1 in
    --abi) abis=$2; shift 2 ;;
    --out) out=$(realpath -m "$2"); shift 2 ;;
    --sources) sources=$(realpath -m "$2"); shift 2 ;;
    --jobs) jobs=$2; shift 2 ;;
    --offline) offline=1; shift ;;
    --install) install=1; shift ;;
    --host) host=1; shift ;;
    --print-ndk) print_ndk=1; shift ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "build-ffmpeg-ac3.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
die() { printf 'build-ffmpeg-ac3.sh: %s\n' "$*" >&2; exit 1; }
log() { printf '== %s\n' "$*"; }
[[ $jobs =~ ^[1-4]$ ]] || die "--jobs takes 1 to 4"
((host && install)) && die "--host does not go with --install"

ndk_version=$(sed -n -E 's@^[[:space:]]*ndkVersion[[:space:]]+"([0-9.]+)".*$@\1@p' "$tv_dir/app/build.gradle")
[[ $(grep -c . <<< "$ndk_version") == 1 ]] || die "tv/app/build.gradle needs exactly one ndkVersion"
if ((print_ndk)); then printf '%s\n' "$ndk_version"; exit 0; fi

tarball="$sources/ffmpeg-$FFMPEG_VERSION.tar.xz"
mkdir -p "$sources"
if [[ ! -f $tarball ]]; then
  ((offline)) && die "$tarball missing and --offline given"
  log "fetching $FFMPEG_URL"
  curl -sSfL --proto '=https' -o "$tarball.part" "$FFMPEG_URL"
  mv "$tarball.part" "$tarball"
fi
echo "$FFMPEG_SHA256  $tarball" | sha256sum -c --quiet - || die "$tarball: SHA-256 differs from the pin"

export SOURCE_DATE_EPOCH=0 LC_ALL=C TZ=UTC
rm -rf "$out/src" "$out/build" "$out/stage" "$out/lib" "$out/bin"
mkdir -p "$out/src"
tar -xJf "$tarball" -C "$out/src"
src="$out/src/ffmpeg-$FFMPEG_VERSION"

common=(--disable-everything --disable-autodetect --disable-programs --disable-doc
  --disable-avdevice --disable-avformat --disable-avfilter --disable-swscale --disable-swresample
  --disable-network --disable-debug --enable-small --enable-pic --enable-shared --disable-static
  --enable-encoder=ac3_fixed)
mkdir -p "$out/bin"
make_cc() {
  printf '#!/bin/sh\nexec %q -ffile-prefix-map=%q=/ffmpeg -ffile-prefix-map=%q=/out "$@"\n' \
    "$2" "$src" "$out" > "$out/bin/$1"
  chmod +x "$out/bin/$1"
}
export PATH="$out/bin:$PATH"

build_one() {
  local name=$1; shift
  local b="$out/build/$name" s="$out/stage/$name"
  mkdir -p "$b"
  log "configure $name"
  (cd "$b" && "$src/configure" --prefix=/ "${common[@]}" "$@" > configure.log 2>&1) \
    || { tail -n 20 "$b/configure.log" >&2; die "configure $name failed (log $b/configure.log)"; }
  grep -q '^License: LGPL version 2.1 or later$' "$b/configure.log" \
    || die "$name: configure did not report 'License: LGPL version 2.1 or later'"
  log "make $name"
  make -C "$b" -j"$jobs" > "$b/make.log" 2>&1 || { tail -n 20 "$b/make.log" >&2; die "make $name failed"; }
  make -C "$b" install DESTDIR="$s" > "$b/install.log" 2>&1 || die "install $name failed"
}

if ((host)); then
  make_cc pv-ac3-host-cc "$(command -v cc)"
  build_one host --cc=pv-ac3-host-cc --disable-x86asm
  mkdir -p "$out/lib/host"
  cp -L "$out/stage/host/lib/libavcodec.so" "$out/stage/host/lib/libavutil.so" "$out/lib/host/"
  log "host libraries in $out/stage/host/lib, headers in $out/stage/host/include"
  exit 0
fi

ndk="${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/$ndk_version"
bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
[[ -x $bin/clang ]] || die "NDK $ndk_version not found at $ndk"
export PATH="$bin:$PATH"
ld16k="-Wl,-z,max-page-size=16384 -Wl,--build-id=sha1"
IFS=, read -r -a abi_list <<< "$abis"
for abi in "${abi_list[@]}"; do
  case $abi in
    armeabi-v7a) cc=armv7a-linux-androideabi$ANDROID_API-clang; arch=(--arch=arm --cpu=armv7-a --enable-neon) ;;
    arm64-v8a) cc=aarch64-linux-android$ANDROID_API-clang; arch=(--arch=aarch64 --enable-neon) ;;
    x86) cc=i686-linux-android$ANDROID_API-clang; arch=(--arch=x86 --disable-asm) ;;
    x86_64) cc=x86_64-linux-android$ANDROID_API-clang; arch=(--arch=x86_64 --disable-x86asm) ;;
    *) die "unknown ABI $abi" ;;
  esac
  make_cc "pv-ac3-$abi-cc" "$bin/$cc"
  build_one "$abi" --target-os=android --enable-cross-compile "${arch[@]}" --cc="pv-ac3-$abi-cc" \
    --ar=llvm-ar --nm=llvm-nm --ranlib=llvm-ranlib --strip=llvm-strip --extra-ldflags="$ld16k"
  mkdir -p "$out/lib/$abi"
  for l in libavcodec.so libavutil.so; do
    llvm-strip --strip-unneeded -o "$out/lib/$abi/$l" "$out/stage/$abi/lib/$l"
  done
done

for abi in "${abi_list[@]}"; do
  for l in libavcodec.so libavutil.so; do
    printf '%s/%s %s\n' "$abi" "$l" "$(sha256sum < "$out/lib/$abi/$l" | cut -d' ' -f1)"
  done
done

((install)) || exit 0
log "installing into $prebuilt"
first=${abi_list[0]}
rm -rf "$prebuilt/include"
mkdir -p "$prebuilt/include"
cp -r "$out/stage/$first/include/libavcodec" "$out/stage/$first/include/libavutil" "$prebuilt/include/"
{
  echo "# libavcodec.so + libavutil.so, built by tv/tools/build-ffmpeg-ac3.sh"
  echo "ffmpeg $FFMPEG_VERSION $FFMPEG_URL"
  echo "tarball_sha256 $FFMPEG_SHA256"
  echo "licence LGPL-2.1-or-later (configure: License: LGPL version 2.1 or later)"
  echo "ndk $ndk_version"
  echo "android_api $ANDROID_API"
  echo "compiler $(clang --version | head -n 1)"
  echo "configure ${common[*]} (plus the per-ABI line below)"
  for abi in "${abi_list[@]}"; do
    echo "[$abi]"
    grep -m1 -o 'FFMPEG_CONFIGURATION "[^"]*"' "$out/build/$abi/config.h" | sed 's/^FFMPEG_CONFIGURATION //'
    mkdir -p "$prebuilt/$abi"
    for l in libavcodec.so libavutil.so; do
      cp "$out/lib/$abi/$l" "$prebuilt/$abi/$l"
      echo "$l size=$(stat -c %s "$out/lib/$abi/$l") sha256=$(sha256sum < "$out/lib/$abi/$l" | cut -d' ' -f1)"
      echo "$l needed=$(llvm-readelf -d "$out/lib/$abi/$l" | sed -n -E 's/.*\(NEEDED\).*\[(.*)\]/\1/p' | sort | tr '\n' ' ')"
    done
  done
} > "$prebuilt/PROVENANCE"
log "wrote $prebuilt/PROVENANCE"
