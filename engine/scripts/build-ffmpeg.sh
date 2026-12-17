#!/bin/bash
# Build the engine's static FFmpeg (Linux, and Windows in an MSYS2 UCRT64 shell) from the
# pinned build-deps sources with no software video encoder (no x264, x265 or SVT-AV1: hardware
# encoders only). Called by build.sh and build-windows.sh; the last line printed is the prefix,
# <out>/ffmpeg, laid out like LizardByte's prebuilt archives (lib/, include/).
#   build-ffmpeg.sh <build-deps dir> <out dir>
#   build-ffmpeg.sh --test-x264 <build-deps dir> <out dir>
#       TEST ONLY, Linux only (build.sh --test-swenc, for the GNOME/KDE test VMs, which have no
#       hardware encoder): the same FFmpeg plus x264 (BUILD_FFMPEG_X264 on, with its patches);
#       never x265 or SVT-AV1. Needs build-deps' x264 submodule (third-party/FFmpeg/x264;
#       build.sh --test-swenc fetches it). Keep its <out> apart from a release one: the checks
#       below then want libx264, not its absence.
# It runs build-deps' own CMake (cmake/ffmpeg: the configure line, patches and libcbs of
# LizardByte's Linux-x86_64 and Windows-AMD64 prebuilts) with these options off:
#   BUILD_FFMPEG_X264, _X265, _SVT_AV1   the software encoders
#   BUILD_FFMPEG_AMF                     Linux only: AMD's AMF is Windows-only for the engine
#                                        (no AMF encoder in its Linux probe list); on Windows
#                                        it stays on (amdvce_ffmpeg)
#   BUILD_FFMPEG_CUDA_LLVM               CUDA filters via clang; no libavfilter is built, so
#                                        it changes no object
# On Windows build-deps turns VA-API and Vulkan off and adds D3D11VA and QSV (libvpl); Media
# Foundation (the mediafoundation encoder, hardware MFTs only) and NVENC stay on.
# Inputs, Linux: build-deps' submodules FFmpeg, nv-codec-headers, Vulkan-Headers and
# Vulkan-Loader (engine/UPSTREAM nested_submodules; fetch.sh), libva at build-deps'
# package-lock tag (cloned by CPM), and nasm: the one on PATH, else nasm $nasm_version built
# here from its tarball (sha256 pinned below; not in the CI image) into <out>/nasm-<version>,
# the tarball kept beside <out> (CI caches that, not the build).
# Inputs, Windows: FFmpeg, nv-codec-headers and AMF's public headers (amf/public/include; the
# rest of that 1.2 GB submodule is never read; scripts/ci/engine-source.sh fetch checks them
# out), and MSYS2's packages (build-deps' Windows list at the pin, .github/workflows/ci.yml):
# make, pkgconf, diffutils (msys), mingw-w64-ucrt-x86_64-nasm and -libvpl (pacman's
# mingw-w64-ucrt-x86_64-onevpl installs it). build-deps runs configure and make in its own
# login shell (msys2_shell.cmd), which drops this PATH: nasm must be pacman's.
# The result is kept in <out> and rebuilt only when an input changes (the stamp: contents of
# build-deps' build files and used sources, this script, and on Windows the MSYS2 toolchain
# and library package versions); a kept result is checked like a new one.
# Makepkg's CFLAGS/LDFLAGS are not passed on (no LTO objects in the archives, as in the
# prebuilt). CMAKE_BUILD_PARALLEL_LEVEL (default: all cores) limits the jobs. Log:
# <out>/build.log. On success libavcodec's encoders are checked: no libx264, libx265 or
# libsvtav1, and all the hardware ones.
set -euo pipefail

nasm_version=3.02
nasm_sha256=87336eba53b4acfe917424ab5d500d2b0054d9f5148d35c2273ccf2cfb712f0d

test_x264=0
if [[ ${1:-} == --test-x264 ]]; then
  test_x264=1
  shift
fi
deps=${1:?usage: build-ffmpeg.sh [--test-x264] <build-deps dir> <out dir>}
out=${2:?usage: build-ffmpeg.sh [--test-x264] <build-deps dir> <out dir>}
deps=$(cd "$deps" && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)
jobs=${CMAKE_BUILD_PARALLEL_LEVEL:-$(nproc)}
log=$out/build.log
prefix=$out/ffmpeg
script_dir=$(cd "$(dirname "$0")" && pwd)

fail() { echo "error: build-ffmpeg.sh: $*" >&2; exit 1; }

# No software encoder, and every hardware one the engine probes; no libx264.a, libx265.a or
# libSvtAv1Enc.a beside it (the engine's cmake links them when present). --test-x264: libx264
# and libx264.a must be there. Also run on a kept build (the stamp can't see <out> change)
check_libs() {
  [[ -f $prefix/lib/libavcodec.a && -f $prefix/lib/libcbs.a ]] || fail "no libavcodec.a or libcbs.a in $prefix/lib"
  for lib in "${absent_libs[@]}"; do
    [[ ! -e $prefix/lib/$lib ]] || fail "$prefix/lib has $lib"
  done
  encoders=$(nm -g --defined-only "$prefix/lib/libavcodec.a" 2>/dev/null | grep -o 'ff_[a-z0-9_]*_encoder$' | sort -u)
  for bad in "${absent_encoders[@]}"; do
    ! grep -qx "$bad" <<< "$encoders" || fail "libavcodec.a has $bad"
  done
  if ((test_x264)); then
    [[ -f $prefix/lib/libx264.a ]] || fail "--test-x264: no libx264.a in $prefix/lib"
    grep -qx ff_libx264_encoder <<< "$encoders" || fail "--test-x264: libavcodec.a lacks ff_libx264_encoder"
  fi
  for good in "${hardware[@]}"; do
    grep -qx "ff_${good}_encoder" <<< "$encoders" || fail "libavcodec.a lacks ff_${good}_encoder"
  done
}

# Windows only in an MSYS2 UCRT64 shell (as build-windows.sh)
if [[ ${MSYSTEM:-} == UCRT64 ]]; then
  platform=windows
  # Of AMF only its public headers (amf.cmake copies nothing else)
  used=(FFmpeg nv-codec-headers AMF)
  inputs=(third-party/FFmpeg/FFmpeg third-party/FFmpeg/nv-codec-headers third-party/FFmpeg/AMF/amf/public/include)
  generator="MSYS Makefiles"
  amf=ON
  # cbs and AMF patches (MF's when build-deps has any)
  patch_dirs=(cbs AMF MF)
  # The encoders the engine's Windows probe list asks FFmpeg for (video.cpp: quicksync,
  # amdvce_ffmpeg, mediafoundation; nvenc is native, FFmpeg's kept as build-deps builds it)
  hardware=(h264_qsv hevc_qsv av1_qsv h264_amf hevc_amf av1_amf h264_mf hevc_mf av1_mf h264_nvenc hevc_nvenc av1_nvenc)
  configure_needs=(--enable-amf --enable-libvpl --enable-mediafoundation --enable-nvenc --enable-d3d11va)
  missing_hint="run scripts/ci/engine-source.sh fetch (all of build-deps' FFmpeg sources)"
  # build-deps runs make, configure and pkg-config through msys2_shell.cmd under MSYS2_ROOT
  # (default C:/msys64): this shell's MSYS2 root
  MSYS2_ROOT=$(cygpath -m /)
  export MSYS2_ROOT
  native() { cygpath -m "$1"; }
else
  platform=linux
  used=(FFmpeg nv-codec-headers Vulkan-Headers Vulkan-Loader)
  inputs=("${used[@]/#/third-party/FFmpeg/}")
  generator="Unix Makefiles"
  amf=OFF
  patch_dirs=(cbs)
  hardware=(h264_nvenc hevc_nvenc h264_vaapi hevc_vaapi av1_vaapi h264_vulkan)
  configure_needs=(--enable-vaapi --enable-vulkan --enable-nvenc)
  missing_hint="run engine/scripts/fetch.sh (engine/UPSTREAM nested_submodules)"
  native() { echo "$1"; }
fi
absent_libs=(libx264.a libx265.a libSvtAv1Enc.a libhdr10plus.a)
absent_encoders=(ff_libx264_encoder ff_libx265_encoder ff_libsvtav1_encoder)
absent_configure=(--enable-libx264 --enable-libx265 --enable-libsvtav1)
x264=OFF
if ((test_x264)); then
  [[ $platform == linux ]] || fail "--test-x264 is for the Linux test engine only"
  absent_libs=(libx265.a libSvtAv1Enc.a libhdr10plus.a)
  absent_encoders=(ff_libx265_encoder ff_libsvtav1_encoder)
  absent_configure=(--enable-libx265 --enable-libsvtav1)
  configure_needs+=(--enable-libx264)
  used+=(x264)
  inputs+=(third-party/FFmpeg/x264)
  patch_dirs+=(x264)
  x264=ON
  missing_hint+="; for --test-x264: git -C <build-deps> submodule update --init --depth 1 third-party/FFmpeg/x264"
fi
for d in "${inputs[@]}"; do
  [[ -n $(ls -A "$deps/$d" 2>/dev/null) ]] || fail "$deps/$d is empty: $missing_hint"
done

# MSYS2's tools, before the stamp (which asks pacman for their versions)
if [[ $platform == windows ]]; then
  # This shell's MSYS2 is the one build-deps' login shell uses (MSYS2_ROOT above)
  [[ -x /ucrt64/bin/nasm.exe ]] \
    || fail "no nasm in MSYS2's UCRT64: pacman -S --needed mingw-w64-ucrt-x86_64-nasm"
  for tool in make pkg-config cmp; do
    [[ -x /usr/bin/$tool.exe ]] \
      || fail "no $tool in MSYS2's /usr/bin: pacman -S --needed make pkgconf diffutils"
  done
  # Packages that build or go into the libraries: a pacman upgrade rebuilds
  toolchain=$(pacman -Q | grep -E '^(make|pkgconf|diffutils|mingw-w64-ucrt-x86_64-(gcc|gcc-libs|binutils|crt(-git)?|headers(-git)?|winpthreads(-git)?|libwinpthread(-git)?|libvpl|nasm|cmake)) ') \
    || fail "pacman -Q lists none of MSYS2's toolchain packages"
fi

# Hash the inputs' contents, not git commits: a GPL source bundle has no .git
stamp=$({
  echo "platform $platform"
  ((test_x264)) && echo "TEST ONLY x264"
  [[ $platform == linux ]] || echo "$toolchain"
  (cd "$deps" && find CMakeLists.txt package-lock.cmake cmake patches \
     "${inputs[@]}" -type f -not -path '*/.git/*' -print0 \
     | sort -z | xargs -0 sha256sum)
  sha256sum "$script_dir/build-ffmpeg.sh"
} | sha256sum | cut -d' ' -f1)
if [[ -f $prefix/lib/libavcodec.a && $(cat "$out/.stamp" 2>/dev/null) == "$stamp" ]]; then
  check_libs
  echo "build-ffmpeg.sh: FFmpeg is up to date ($prefix)"
  echo "$prefix"
  exit 0
fi
rm -rf "$prefix" "$out/src" "$out/build" "$out/.stamp"
: > "$log"
if ((test_x264)); then
  echo "build-ffmpeg.sh: building a TEST ONLY FFmpeg with x264 (H.264), no other software encoder ($jobs jobs; log $log)"
else
  echo "build-ffmpeg.sh: building FFmpeg without software encoders ($jobs jobs; log $log)"
fi

# nasm (FFmpeg's x86 assembly; configure stops without it)
if [[ $platform == linux ]] && ! command -v nasm > /dev/null; then
  nasm_dir=$out/nasm-$nasm_version
  if [[ ! -x $nasm_dir/bin/nasm ]]; then
    tarball=$out/../nasm-$nasm_version.tar.xz
    if [[ ! -f $tarball ]] || [[ $(sha256sum "$tarball" | cut -d' ' -f1) != "$nasm_sha256" ]]; then
      curl -fsSL --retry 3 -o "$tarball.part" \
        "https://www.nasm.us/pub/nasm/releasebuilds/$nasm_version/nasm-$nasm_version.tar.xz"
      mv "$tarball.part" "$tarball"
    fi
    [[ $(sha256sum "$tarball" | cut -d' ' -f1) == "$nasm_sha256" ]] \
      || { rm -f "$tarball"; fail "the nasm $nasm_version tarball isn't the pinned one (sha256); removed it"; }
    rm -rf "$out/nasm-src"
    mkdir -p "$out/nasm-src"
    tar -xJf "$tarball" -C "$out/nasm-src" --strip-components=1
    (cd "$out/nasm-src" && env -u CFLAGS -u LDFLAGS ./configure --prefix="$nasm_dir" \
      && make -j"$jobs" nasm ndisasm && make install) >> "$log" 2>&1 \
      || fail "building nasm $nasm_version failed (see $log)"
    rm -rf "$out/nasm-src"
  fi
  export PATH=$nasm_dir/bin:$PATH
  echo "build-ffmpeg.sh: nasm $nasm_version built in $nasm_dir (none on PATH)"
fi

# A copy of build-deps with only the used sources, each its own git repository: build-deps
# applies patches with `git apply`, which inside another repository (this tree) takes paths from
# that one's top and silently skips the patch. cmake/ffmpeg/_main.cmake runs `git fetch --tags`
# in x265_git and SVT-AV1 whatever the options (a repository without a remote succeeds).
src=$out/src
mkdir -p "$src/third-party/FFmpeg"
cp -a "$deps/CMakeLists.txt" "$deps/package-lock.cmake" "$deps/cmake" "$deps/patches" "$src/"
[[ -f $deps/msys2.cmd.in ]] && cp -a "$deps/msys2.cmd.in" "$src/"
for d in "${used[@]}"; do
  if [[ $d == AMF ]]; then
    mkdir -p "$src/third-party/FFmpeg/AMF/amf/public"
    cp -a "$deps/third-party/FFmpeg/AMF/amf/public/include" "$src/third-party/FFmpeg/AMF/amf/public/"
    continue
  fi
  cp -a "$deps/third-party/FFmpeg/$d" "$src/third-party/FFmpeg/"
  rm -rf "$src/third-party/FFmpeg/$d/.git"
done
for d in "${used[@]}" x265_git SVT-AV1; do
  mkdir -p "$src/third-party/FFmpeg/$d"
  git -C "$src/third-party/FFmpeg/$d" init -q
done

build=$out/build
# The && chain: set -e is off inside ( ... ) ||, so an install after a failed build would put
# its own errors at the log's end
(
  # As the prebuilt: no makepkg flags (LTO objects would end up in the archives)
  unset CFLAGS CXXFLAGS CPPFLAGS LDFLAGS
  cmake -S "$(native "$src")" -B "$(native "$build")" -G "$generator" -Wno-dev \
    -D CMAKE_BUILD_TYPE=Release \
    -D CMAKE_INSTALL_PREFIX="$(native "$out/install")" \
    -D FFMPEG_INSTALL_PREFIX="$(native "$prefix")" \
    -D PARALLEL_BUILDS="$jobs" \
    -D BUILD_ALL=OFF -D BUILD_FFMPEG=ON \
    -D BUILD_FFMPEG_X264="$x264" -D BUILD_FFMPEG_X265=OFF -D BUILD_FFMPEG_SVT_AV1=OFF \
    -D BUILD_FFMPEG_AMF="$amf" -D BUILD_FFMPEG_CUDA_LLVM=OFF \
    && cmake --build "$build" -j"$jobs" \
    && cmake --install "$build"
) >> "$log" 2>&1 || { tail -n 15 "$log" >&2; fail "the FFmpeg build failed (see $log)"; }

# Every build-deps patch for what was built applied (git apply skips one that doesn't fit)
expected=0
for d in "${patch_dirs[@]}"; do
  [[ -d $src/patches/FFmpeg/FFmpeg/$d ]] || continue
  expected=$((expected + $(find "$src/patches/FFmpeg/FFmpeg/$d" -name '*.patch' | wc -l)))
done
applied=$(grep -c '^Applying git patch ' "$log" || true)
((applied == expected)) || fail "$applied of $expected build-deps FFmpeg patches applied (see $log)"

# build-deps logs its configure line: no software encoder library, all the hardware APIs
configure=$(grep -m1 'FFmpeg configure options:' "$log") || fail "no 'FFmpeg configure options:' line in $log"
for bad in "${absent_configure[@]}"; do
  [[ $configure != *"$bad"* ]] || fail "FFmpeg was configured with $bad"
done
for need in "${configure_needs[@]}"; do
  [[ $configure == *"$need"* ]] || fail "FFmpeg was configured without $need"
done

check_libs
rm -rf "$src" "$build"
echo "$stamp" > "$out/.stamp"
echo "build-ffmpeg.sh: FFmpeg built, encoders: $(sed 's/^ff_//; s/_encoder$//' <<< "$encoders" | tr '\n' ' ')"
echo "$prefix"
