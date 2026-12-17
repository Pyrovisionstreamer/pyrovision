#!/bin/bash
# Build Pyrovision Engine (patched Vibepollo) from engine/work/vibepollo, with CUDA when the
# toolkit is found (see CUDA below); the log says which.
#   build.sh                      build into engine/work/build, laid out as the package installs
#                                 it (assets in /usr/share/pyrovision)
#   build.sh --dev                into engine/work/build-dev, assets (shaders) in the tree so
#                                 the binary runs in place (scripts/test-instance.sh); not for
#                                 installing
#   build.sh --cuda | --no-cuda   require CUDA (fail without nvcc) | build without it even if
#                                 installed; overrides PYROVISION_CUDA
#   build.sh --dry-run            print the CUDA choice and the cmake arguments, then stop
#                                 (engine/work/vibepollo needn't exist)
#   build.sh --configure-only     run cmake and stop; the GPL source bundle's check
#                                 (scripts/ci/check-source-bundle.sh) uses it
#   build.sh --test-swenc         TEST ONLY engine for the GNOME/KDE test VMs (no hardware
#                                 encoder): FFmpeg with x264 (build-ffmpeg.sh --test-x264; the
#                                 build-deps x264 submodule is fetched first) and cmake
#                                 PYROVISION_TEST_SOFTWARE_ENCODER=ON (patch 0233: software
#                                 H.264 probed after the hardware encoders). Own trees,
#                                 engine/work/build-swenc (build-dev-swenc with --dev), and
#                                 -testswenc on the version. Never ship it:
#                                 scripts/ci/check-licences.sh engine refuses one.
#                                 PYROVISION_TEST_SWENC=1 is the same.
#   build.sh [--dev] --tests [ctest args]
#                                 also build and run the unit tests, e.g.
#                                 --tests -E 'pyrowave_linux_gpu'
# --dev, --cuda, --no-cuda, --test-swenc, --dry-run and --configure-only go before --tests:
# everything after it is ctest's, and one of them there is an error.
# CUDA: NVIDIA hosts need it (NVENC without CUDA adds ~11 ms of host latency, so no package or
# release may lack it); AMD and Intel (VA-API) don't use it.
#   auto (default)                CUDA if a toolkit is found: nvcc in $CUDA_PATH/bin, or with
#                                 CUDA_PATH unset in /opt/cuda (Arch), /usr/local/cuda or on
#                                 PATH. No quiet fallback: once nvcc is found, a CUDA cmake
#                                 can't use (unsupported host compiler) fails the build, and a
#                                 CUDA_PATH without nvcc is an error.
#   on  (--cuda)                  CUDA, or an error without nvcc
#   off (--no-cuda)               SUNSHINE_ENABLE_CUDA=OFF whatever is installed (e.g. to test
#                                 the no-CUDA build on NVIDIA); CUDA settings below are ignored
# Set by PYROVISION_CUDA=auto|on|off (1/yes/true = on, 0/no/false = off) or the flag, which
# wins. The PKGBUILD (so CI and releases) sets on, plus PYROVISION_CUDA_FROM_PKGBUILD=1 so the
# no-nvcc error suggests no flag makepkg can't take: makedepends has cuda, and a package without
# CUDA must be impossible. Without CUDA, build locally with --no-cuda.
# Environment:
#   PYROVISION_CUDA               auto, on or off, as above (default auto)
#   PYROVISION_CUDA_FROM_PKGBUILD 1: set by the PKGBUILD (changes only the no-nvcc error text)
#   PYROVISION_TESTS_UNBUILT      1, with --tests -N: tests configured and listed, not built
#                                 (the PKGBUILD's _run_unit_tests=configure)
#   CMAKE_BUILD_PARALLEL_LEVEL    parallel jobs (default: all cores)
#   CTEST_PARALLEL_LEVEL          parallel tests, if different (default: as above)
#   CUDA_ARCHITECTURES            CUDA architectures, in CMake's syntax:
#                                   86      RTX 30 series (sm_86) only (local build on one)
#                                   dist    $dist_cuda_architectures below: SASS for Turing,
#                                           Ampere, Ada and Blackwell GeForce plus PTX for newer
#                                           GPUs (CI and releases)
#                                 (default: Vibepollo's list, 7.5 to 12.1 with PTX for each,
#                                 much slower). Vibepollo's cmake overwrites
#                                 CMAKE_CUDA_ARCHITECTURES, so scripts/cuda-architectures.cmake
#                                 applies the choice to the targets afterwards.
#   PYROVISION_OPENSSL            the OpenSSL to link (patch 0180: builds against 3 or 4):
#                                   system  (default) the one cmake finds, /usr/include/openssl
#                                   3       the system one if 3.x, else Arch's openssl-3 beside
#                                           OpenSSL 4 (headers /usr/include/openssl-3, libraries
#                                           /usr/lib/openssl-3, libssl.so.3, libcrypto.so.3),
#                                           else an error.
#                                 The PKGBUILD passes 3 (the package needs OpenSSL 3 to start);
#                                 Gitea's build and test jobs use system (OpenSSL 4 in the image)
#   CUDA_PATH                     the CUDA toolkit (default: looked for, see CUDA above)
#   NVCC_CCBIN                    nvcc's host compiler (default: /usr/bin/g++-<N> for the gcc
#                                 N that Arch's cuda package depends on, else g++)
#   CMAKE_C_COMPILER_LAUNCHER, CMAKE_CXX_COMPILER_LAUNCHER, CMAKE_CUDA_COMPILER_LAUNCHER
#                                 CMake's compiler launchers, e.g. ccache (Gitea's engine.yml
#                                 sets all three). If the C or C++ one is set, both are passed
#                                 (empty if unset); the CUDA one is read when a tree has none
#   PYROVISION_ENGINE_LAUNCHER    the C and C++ launcher when neither is set. Changing a tree's
#                                 launcher recompiles all of it, hence three cases:
#                                   a launcher (tools/dev's pv-gate, pv-lock: sccache with the
#                                   engine's own cache)   passed as both
#                                   off, empty, or PV_ENGINE_SCCACHE=0   passed empty: the
#                                   tree's launcher is cleared
#                                   unset                     nothing passed: the tree keeps
#                                   its own (none for a new tree)
#   COMMIT                        the commit the engine reports (--version, log, API). Default:
#                                 the last commit that changed engine/, so commits elsewhere
#                                 change no compile command (every source gets it as
#                                 -DPROJECT_VERSION_COMMIT). The PKGBUILD passes HEAD.
set -euo pipefail

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
source "$engine_dir/UPSTREAM"
src="$engine_dir/work/vibepollo"
# Test homes a killed run left (SIGKILL skips the EXIT trap); only those over a day old, so
# another build's running tests keep theirs
if [[ -d $engine_dir/work ]]; then
  find "$engine_dir/work" -mindepth 1 -maxdepth 1 -type d -name 'test-home.*' -mtime +0 \
    -exec rm -rf {} + 2>/dev/null || true
fi
# Distribution list: SASS for sm_75 (GTX 16 / RTX 20), sm_86 (RTX 30), sm_89 (RTX 40) and
# sm_120 (RTX 50), plus compute_120 PTX for newer GPUs to JIT. See docs/release.md.
dist_cuda_architectures='75-real;86-real;89-real;120'
out="$engine_dir/work/build"

dev=0
test_swenc=0
[[ ${PYROVISION_TEST_SWENC:-} == 1 ]] && test_swenc=1
tests=OFF
dry_run=0
configure_only=0
cuda_mode=${PYROVISION_CUDA:-auto}
cuda_why=auto-detect
from_pkgbuild=0
if [[ -n ${PYROVISION_CUDA:-} ]]; then
  cuda_why="PYROVISION_CUDA=$PYROVISION_CUDA"
  [[ ${PYROVISION_CUDA_FROM_PKGBUILD:-} == 1 ]] && { from_pkgbuild=1; cuda_why+=", set by the PKGBUILD"; }
fi
while (($#)); do
  case $1 in
    --dev) dev=1 ;;
    --cuda) cuda_mode=on cuda_why=--cuda from_pkgbuild=0 ;;
    --no-cuda) cuda_mode=off cuda_why=--no-cuda from_pkgbuild=0 ;;
    --test-swenc) test_swenc=1 ;;
    --dry-run) dry_run=1 ;;
    --configure-only) configure_only=1 ;;
    --tests) tests=ON; shift; break ;;
    *) echo "error: unknown argument '$1' (see the top of $0)" >&2; exit 2 ;;
  esac
  shift
done
# A build.sh option after --tests would build everything, then kill ctest
for arg in "$@"; do
  case $arg in
    --dev | --cuda | --no-cuda | --test-swenc | --dry-run | --configure-only)
      echo "error: $arg is an option of build.sh, not of ctest: put it before --tests" >&2
      exit 2
      ;;
  esac
done
case ${cuda_mode,,} in
  on|1|yes|true) cuda_mode=on ;;
  off|0|no|false) cuda_mode=off ;;
  auto|'') cuda_mode=auto ;;
  *) echo "error: PYROVISION_CUDA must be auto, on or off, not '$cuda_mode'" >&2; exit 2 ;;
esac
if ((dev)); then
  out="$engine_dir/work/build-dev"
fi
if ((test_swenc)); then
  out+=-swenc
  echo "build.sh: TEST ONLY build with the software H.264 encoder (x264) into $out: never ship it"
fi
# --dev: assets in the tree, after the -swenc suffix (else a --dev --test-swenc engine looks in
# build-dev/assets, finds no shaders and VAAPI falls back to x264)
if ((dev)); then
  assets_dir="$out/assets"
else
  assets_dir="share/pyrovision"
fi

# Prints the toolkit's nvcc path, or nothing (order: see CUDA at the top; /usr/local/cuda is
# NVIDIA's installer's and Debian's, Ubuntu's and Fedora's). A wrong CUDA_PATH is reported below
find_nvcc() {
  local dir nvcc
  if [[ -n ${CUDA_PATH:-} ]]; then
    [[ -x $CUDA_PATH/bin/nvcc ]] && printf '%s\n' "$CUDA_PATH/bin/nvcc"
    return 0
  fi
  for dir in /opt/cuda /usr/local/cuda; do
    [[ -x $dir/bin/nvcc ]] && { printf '%s\n' "$dir/bin/nvcc"; return 0; }
  done
  nvcc=$(command -v nvcc || true)
  [[ -n $nvcc ]] && printf '%s\n' "$nvcc"
  return 0
}

use_cuda=0
cuda_state=OFF
nvcc=
pkgbuild_hint="The package always builds with CUDA (the PKGBUILD sets PYROVISION_CUDA=on, and makepkg"
pkgbuild_hint+=" can't take --no-cuda). A local build without CUDA is engine/scripts/build.sh --no-cuda."
if [[ $cuda_mode != off ]]; then
  nvcc=$(find_nvcc)
  if [[ -n $nvcc ]]; then
    use_cuda=1
    cuda_state=ON
  elif [[ -n ${CUDA_PATH:-} ]]; then
    if ((from_pkgbuild)); then
      echo "error: CUDA_PATH=$CUDA_PATH has no bin/nvcc; fix or unset it. $pkgbuild_hint" >&2
    else
      echo "error: CUDA_PATH=$CUDA_PATH has no bin/nvcc; fix or unset it, or build without CUDA" \
           "with --no-cuda" >&2
    fi
    exit 1
  elif [[ $cuda_mode == on ]]; then
    if ((from_pkgbuild)); then
      echo "error: there's no nvcc in /opt/cuda, /usr/local/cuda or on PATH. Install the toolkit" \
           "(Arch: pacman -S cuda) or set CUDA_PATH. $pkgbuild_hint" >&2
    else
      echo "error: CUDA was asked for ($cuda_why) but there's no nvcc in /opt/cuda, /usr/local/cuda" \
           "or on PATH; install the toolkit (Arch: pacman -S cuda), set CUDA_PATH, or build without" \
           "it with --no-cuda (NVENC without CUDA adds ~11 ms of host latency)" >&2
    fi
    exit 1
  fi
fi

# OpenSSL (PYROVISION_OPENSSL, see the top). FindOpenSSL caches its results, so both modes set
# them: 3 names the files; system drops entries naming Arch's openssl-3 (an earlier 3 build) so
# cmake looks again
openssl_mode=${PYROVISION_OPENSSL:-system}
openssl_compat_include=/usr/include/openssl-3
openssl_compat_lib=/usr/lib/openssl-3
openssl_args=()
# Major version of the OpenSSL headers in directory $1, or nothing
openssl_major() {
  grep -Pom1 '^#\s*define\s+OPENSSL_VERSION_MAJOR\s+\K[0-9]+' "$1/openssl/opensslv.h" 2>/dev/null || true
}
case $openssl_mode in
  system)
    if grep -q "^OPENSSL_INCLUDE_DIR:PATH=$openssl_compat_include\$" "$out/CMakeCache.txt" 2>/dev/null; then
      openssl_args+=(-U OPENSSL_INCLUDE_DIR -U OPENSSL_SSL_LIBRARY -U OPENSSL_CRYPTO_LIBRARY)
    fi
    echo "build.sh: OpenSSL: the system's (PYROVISION_OPENSSL=system), headers" \
         "$(openssl_major /usr/include || true).x in /usr/include"
    ;;
  3)
    if [[ $(openssl_major /usr/include) == 3 ]]; then
      openssl_args+=(-D OPENSSL_INCLUDE_DIR=/usr/include
                     -D OPENSSL_SSL_LIBRARY=/usr/lib/libssl.so
                     -D OPENSSL_CRYPTO_LIBRARY=/usr/lib/libcrypto.so)
      echo "build.sh: OpenSSL 3 (PYROVISION_OPENSSL=3): the system's"
    elif [[ $(openssl_major "$openssl_compat_include") == 3 && -e $openssl_compat_lib/libssl.so && -e $openssl_compat_lib/libcrypto.so ]]; then
      openssl_args+=(-D OPENSSL_INCLUDE_DIR="$openssl_compat_include"
                     -D OPENSSL_SSL_LIBRARY="$openssl_compat_lib/libssl.so"
                     -D OPENSSL_CRYPTO_LIBRARY="$openssl_compat_lib/libcrypto.so")
      echo "build.sh: OpenSSL 3 (PYROVISION_OPENSSL=3): Arch's openssl-3 beside the system's" \
           "OpenSSL $(openssl_major /usr/include || true) ($openssl_compat_include, $openssl_compat_lib)"
    else
      echo "error: PYROVISION_OPENSSL=3, but the system's OpenSSL headers aren't 3.x and there's no" \
           "OpenSSL 3 in $openssl_compat_include and $openssl_compat_lib (Arch: pacman -S openssl-3)" >&2
      exit 1
    fi
    ;;
  *) echo "error: PYROVISION_OPENSSL must be system or 3, not '$openssl_mode'" >&2; exit 2 ;;
esac

cuda_architectures=${CUDA_ARCHITECTURES:-}
[[ $cuda_architectures == dist ]] && cuda_architectures=$dist_cuda_architectures
if ((use_cuda)); then
  export CUDA_PATH=${CUDA_PATH:-$(dirname "$(dirname "$nvcc")")}
  # The gcc Arch's cuda package depends on (g++-15 for CUDA 13.3; gcc 16 is too new), else
  # the system g++
  cuda_gcc=
  if command -v pacman &>/dev/null; then
    cuda_gcc=$(LC_ALL=C pacman -Qi cuda 2>/dev/null | grep -Pom1 '^Depends On\s*:.*\bgcc\K[0-9]+\b' || true)
  fi
  export NVCC_CCBIN=${NVCC_CCBIN:-/usr/bin/g++${cuda_gcc:+-$cuda_gcc}}
  cuda_version=$("$nvcc" --version 2>/dev/null | grep -Pom1 'release \K[0-9.]+' || true)
  echo "build.sh: CUDA ON ($cuda_why): $nvcc, CUDA ${cuda_version:-?}, host compiler $NVCC_CCBIN," \
       "architectures ${cuda_architectures:-the Vibepollo default list}"
else
  if [[ $cuda_mode == off ]]; then
    echo "build.sh: CUDA OFF ($cuda_why): SUNSHINE_ENABLE_CUDA=OFF, whether or not CUDA is installed"
  else
    echo "build.sh: CUDA OFF ($cuda_why): no nvcc in /opt/cuda, /usr/local/cuda or on PATH," \
         "so SUNSHINE_ENABLE_CUDA=OFF (--cuda requires it)"
  fi
  echo "build.sh: without CUDA an NVIDIA host's NVENC adds ~11 ms of host latency; AMD and Intel" \
       "(VA-API) hosts don't use CUDA"
  if [[ -n $cuda_architectures ]]; then
    echo "build.sh: CUDA_ARCHITECTURES=$cuda_architectures is ignored without CUDA"
    cuda_architectures=
  fi
fi
# Switching CUDA reconfigures the tree and rebuilds most of the engine (it changes the compile
# definitions)
old_cuda=$(grep -Pom1 '^SUNSHINE_ENABLE_CUDA:BOOL=\K\w+' "$out/CMakeCache.txt" 2>/dev/null || true)
if [[ -n $old_cuda && ${old_cuda^^} != "$cuda_state" ]]; then
  echo "build.sh: $out was configured with SUNSHINE_ENABLE_CUDA=$old_cuda; switching rebuilds" \
       "most of it (--dev for one kind and the default tree for the other keeps both)"
fi

# FFmpeg: built by scripts/build-ffmpeg.sh from the pinned build-deps sources, hardware encoders
# only (no x264, x265 or SVT-AV1), and handed to cmake; Vibepollo's own lookup
# (cmake/dependencies/ffmpeg.cmake) would download LizardByte's prebuilt, which has them.
# Rebuilt in _deps only when its inputs change. The Windows build still links the prebuilt
# (build-windows.sh).
ffmpeg_out=$out/_deps/ffmpeg-hw
ffmpeg_args=()
if ((test_swenc)); then
  ffmpeg_out=$out/_deps/ffmpeg-swenc
  ffmpeg_args=(--test-x264)
fi
ffmpeg_dir=$ffmpeg_out/ffmpeg
cmake_args=(
  -S "$src" -B "$out" -G Ninja -Wno-dev
  -D FFMPEG_PREPARED_BINARIES="$ffmpeg_dir"
  -D CMAKE_BUILD_TYPE=Release
  -D BUILD_DOCS=OFF
  -D BUILD_TESTS="$tests"
  -D CMAKE_INSTALL_PREFIX=/usr
  # The package's binary path (the build tree keeps Vibepollo's name, vibepollo); upstream's
  # generated files use it
  -D SUNSHINE_EXECUTABLE_PATH=/usr/bin/pyrovision-engine
  -D SUNSHINE_ASSETS_DIR="$assets_dir"
  -D SUNSHINE_ENABLE_CUDA="$cuda_state"
  -D SUNSHINE_PRODUCT_NAME='Pyrovision Engine'
  # Patch 0233, ON only with --test-swenc; always passed so a tree never keeps an old value
  -D PYROVISION_TEST_SOFTWARE_ENCODER="$( ((test_swenc)) && echo ON || echo OFF)"
  # One tray icon, the Host's: without tray support the engine shows none whatever its config
  # says (and needs no libayatana-appindicator).
  -D SUNSHINE_ENABLE_TRAY=OFF
  -D SUNSHINE_PUBLISHER_NAME='Pyrovision'
  # The product's address (decision D6), for the website and issues alike
  -D SUNSHINE_PUBLISHER_WEBSITE='https://pyrovision.app'
  -D SUNSHINE_PUBLISHER_ISSUE_URL='https://pyrovision.app'
)
# nvcc was found, so cmake rejecting it is an error, never a build quietly without CUDA
((use_cuda)) && cmake_args+=(-D CUDA_FAIL_ON_MISSING=ON -D CMAKE_CUDA_COMPILER="$nvcc")
# Tests only listed (ctest -N: the PKGBUILD's _run_unit_tests=build, engine.yml's build job; its
# test jobs run them): scripts/tests-without-lto.cmake (loaded by cuda-architectures.cmake)
# compiles them without makepkg's LTO, which the engine keeps. Tests run here run as built
list_only_tests=OFF
if [[ $tests == ON ]]; then
  for arg in "$@"; do
    [[ $arg == -N || $arg == --show-only* ]] && { list_only_tests=ON; break; }
  done
fi
# PYROVISION_TESTS_UNBUILT (see the top; engine.yml's package job): the engine keeps a
# with-tests configuration; scripts/tests-without-lto.cmake leaves the test targets out of the
# build (none compiled without LTO)
unbuilt_tests=OFF
if [[ ${PYROVISION_TESTS_UNBUILT:-} == 1 ]]; then
  [[ $list_only_tests == ON ]] \
    || { echo "error: PYROVISION_TESTS_UNBUILT=1 needs --tests -N (tests that aren't built can't run)" >&2; exit 1; }
  unbuilt_tests=ON
  list_only_tests=OFF
fi
# Always passed, so a tree doesn't keep a previous list (empty: Vibepollo's list, or no CUDA)
cmake_args+=(
  -D CMAKE_PROJECT_Vibepollo_INCLUDE="$engine_dir/scripts/cuda-architectures.cmake"
  -D PYROVISION_CUDA_ARCHITECTURES="$cuda_architectures"
  -D PYROVISION_TESTS_WITHOUT_LTO="$list_only_tests"
  -D PYROVISION_TESTS_UNBUILT="$unbuilt_tests"
)
[[ -n $cuda_architectures ]] && cmake_args+=(-D CMAKE_CUDA_ARCHITECTURES="$cuda_architectures")
# OpenSSL: empty for a system build in a tree that never had openssl-3
((${#openssl_args[@]})) && cmake_args+=("${openssl_args[@]}")
# Launchers (see the top): a given one is passed, "off" clears the tree's, and nothing said
# keeps the tree's own (no full recompile)
if [[ -n ${CMAKE_C_COMPILER_LAUNCHER:-}${CMAKE_CXX_COMPILER_LAUNCHER:-} ]]; then
  cmake_args+=(-D CMAKE_C_COMPILER_LAUNCHER="${CMAKE_C_COMPILER_LAUNCHER:-}"
               -D CMAKE_CXX_COMPILER_LAUNCHER="${CMAKE_CXX_COMPILER_LAUNCHER:-}")
elif [[ ${PV_ENGINE_SCCACHE:-} == 0 || ${PYROVISION_ENGINE_LAUNCHER-unset} == off || ${PYROVISION_ENGINE_LAUNCHER-unset} == '' ]]; then
  cmake_args+=(-D CMAKE_C_COMPILER_LAUNCHER= -D CMAKE_CXX_COMPILER_LAUNCHER=)
elif [[ -n ${PYROVISION_ENGINE_LAUNCHER:-} ]]; then
  cmake_args+=(-D CMAKE_C_COMPILER_LAUNCHER="$PYROVISION_ENGINE_LAUNCHER"
               -D CMAKE_CXX_COMPILER_LAUNCHER="$PYROVISION_ENGINE_LAUNCHER")
fi

# COMMIT (see the top): the caller's wins; else the last commit that changed engine/ (finding
# E17-01), else HEAD, else the upstream commit
if [[ -z ${COMMIT:-} ]]; then
  COMMIT=$(git -C "$engine_dir" log -1 --format=%h -- . 2>/dev/null || true)
fi
export COMMIT=${COMMIT:-$(git -C "$engine_dir" rev-parse --short HEAD 2>/dev/null || echo "${commit:0:7}")}

if ((dry_run)); then
  echo "build.sh: --dry-run, so nothing is configured or built. COMMIT=$COMMIT; cmake arguments:"
  for ((i = 0; i < ${#cmake_args[@]}; i++)); do
    if [[ ${cmake_args[i]} == -D ]]; then echo "  -D ${cmake_args[++i]}"; else echo "  ${cmake_args[i]}"; fi
  done
  exit 0
fi

# Vibepollo reads the version from BUILD_VERSION (MAJOR.MINOR.PATCH plus an optional SemVer
# suffix), the commit from COMMIT and the date from RELEASE_DATE. Otherwise it asks git in the
# source tree, which holds our patch commits: no Pyrovision suffix, and today's date.
export BRANCH=pyrovision
export BUILD_VERSION="$version-pyrovision.$release"
# The TEST ONLY engine says so in its version (--version, the log, the API)
((test_swenc)) && BUILD_VERSION+=.testswenc
export RELEASE_DATE=${RELEASE_DATE:-$(git -C "$src" log -1 --format=%cI "$commit")}
# Same as upstream's PKGBUILD: makepkg's -Werror=format-security breaks the build
export CFLAGS="${CFLAGS:-}" CXXFLAGS="${CXXFLAGS:-}"
CFLAGS=${CFLAGS/-Werror=format-security/} CXXFLAGS=${CXXFLAGS/-Werror=format-security/}

[[ $(uname -m) == x86_64 ]] \
  || { echo "error: the engine's FFmpeg build is checked on x86_64 only, and this is $(uname -m)" >&2; exit 1; }
if ((test_swenc)); then
  # x264's source: build-deps' submodule, which fetch.sh leaves out (release builds have no x264)
  git -C "$src/third-party/build-deps" submodule update --init --depth 1 third-party/FFmpeg/x264
fi
"$engine_dir/scripts/build-ffmpeg.sh" "${ffmpeg_args[@]}" "$src/third-party/build-deps" "$ffmpeg_out"
[[ -f $ffmpeg_dir/lib/libavcodec.a ]] || { echo "error: no FFmpeg in $ffmpeg_dir" >&2; exit 1; }

cmake "${cmake_args[@]}"
if ((configure_only)); then
  echo "Configured $out (CUDA $cuda_state); --configure-only, so nothing was built"
  exit 0
fi
cmake --build "$out"

if [[ $tests == ON ]]; then
  # Vibepollo's tests are many small ctest executables; some need a display or a GPU (skip
  # them with -E <regex>). Tests may write below the config directory, so they get a home under
  # engine/work (git-ignored; not /tmp, a tmpfs wiped on every reboot)
  mkdir -p "$engine_dir/work"
  testhome=$(mktemp -d -p "$engine_dir/work" test-home.XXXXXX)
  trap 'rm -rf "$testhome"' EXIT
  # The TLS identity tests hold ~4,000 sockets open; many shells and containers start with a
  # soft limit of 1024 open files
  ulimit -Sn "$(ulimit -Hn)" 2>/dev/null || true
  echo "Open-file limit for the tests: soft $(ulimit -Sn), hard $(ulimit -Hn)"
  # Tests only listed (ctest -N): save the environment for engine.yml's test jobs, which run
  # them from this tree (scripts/ci/engine-ctest.sh sources it). An allowlist: the version set
  # above, compilers and makepkg's flags (some tests configure CMake projects), CUDA paths and
  # PATH. Nothing else, so no credential gets in
  for arg in "$@"; do
    [[ $arg == -N || $arg == --show-only* ]] || continue
    for name in BRANCH BUILD_VERSION COMMIT RELEASE_DATE CC CXX CFLAGS CXXFLAGS CPPFLAGS LDFLAGS \
      LTOFLAGS MAKEFLAGS CHOST CARCH CUDA_PATH NVCC_CCBIN PATH PKG_CONFIG_PATH SOURCE_DATE_EPOCH; do
      if [[ -v $name ]]; then declare -p "$name"; fi
    done > "$out/test-env.sh"
    break
  done
  (cd "$out" && XDG_CONFIG_HOME="$testhome" HOME="$testhome" ctest --output-on-failure \
    -j"${CTEST_PARALLEL_LEVEL:-${CMAKE_BUILD_PARALLEL_LEVEL:-$(nproc)}}" "$@")
fi
echo "Built $out/vibepollo (CUDA $cuda_state)"
