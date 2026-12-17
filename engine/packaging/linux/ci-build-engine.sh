#!/bin/bash
# The engine build of linux-packages.yml's deb and rpm jobs, after build-deps.sh: release.yml's
# engine job without makepkg. Fetches the pinned Vibepollo with submodules and applies
# engine/patches (engine/scripts/apply.sh), fetches the FFmpeg sources so the package carries
# FFmpeg's licence (scripts/ci/engine-source.sh fetch), and builds with CUDA, as the PKGBUILD
# does, against the distribution's OpenSSL (Debian 13: 3, Fedora 45: 4). Prints the engine's
# version (as a user: its startup check refuses root) and the CUDA code it carries.
#   ci-build-engine.sh          (from the repository's root; CUDA_PATH and NVCC_CCBIN set)
# Environment: BUILD_JOBS (compile jobs), CUDA_ARCHITECTURES (default dist).
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
: "${CUDA_PATH:?run build-deps.sh first}" "${NVCC_CCBIN:?run build-deps.sh first}"

engine/scripts/apply.sh
scripts/ci/engine-source.sh fetch engine
# The engine reports the repository's HEAD, as in the PKGBUILD
COMMIT=$(git rev-parse --short HEAD) \
  PYROVISION_CUDA=on PYROVISION_OPENSSL=system CUDA_ARCHITECTURES=${CUDA_ARCHITECTURES:-dist} \
  CMAKE_BUILD_PARALLEL_LEVEL=${BUILD_JOBS:-4} \
  engine/scripts/build.sh

engine=engine/work/build/vibepollo
# The PKGBUILD's check(): no engine tray icon, and one OpenSSL. The PKGBUILD wants 3 (an Arch
# system may still have 3); here it is the distribution's, 3 or 4 (patch 0180 builds with both;
# Gitea's engine tests run 4), with libssl and libcrypto the same version
if readelf -d "$engine" | grep -q appindicator; then
  echo "error: the engine links libayatana-appindicator: it was built with its tray" >&2
  exit 1
fi
needed=$(readelf -d "$engine" | grep -Po '\(NEEDED\).*\[\Klib(ssl|crypto)\.so[^]]*' | sort | tr '\n' ' ')
[[ $needed == 'libcrypto.so.3 libssl.so.3 ' || $needed == 'libcrypto.so.4 libssl.so.4 ' ]] \
  || { echo "error: the engine's OpenSSL libraries are: ${needed:-none}" >&2; exit 1; }
id pvbuild > /dev/null 2>&1 || useradd -m pvbuild
chmod -R a+rX engine/work/build
runuser -u pvbuild -- env HOME=/home/pvbuild "$repo/$engine" --version | tee engine/work/version.txt
grep -q 'Pyrovision Engine version: .*-pyrovision\.' engine/work/version.txt
"$CUDA_PATH/bin/cuobjdump" --list-elf --list-ptx "$engine" || true
