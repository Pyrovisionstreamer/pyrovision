#!/bin/bash
# The engine's build dependencies in a fresh Debian 13 or Fedora container, as root (CI:
# .gitea/workflows/linux-packages.yml): the distribution's packages Vibepollo's
# scripts/linux_build.sh lists for it (less docs, the tray and the CUDA .run file), the
# packaging tools, and the CUDA compiler from NVIDIA's repository. Never on a real system.
# Also what engine/scripts/build-ffmpeg.sh needs that Arch's base-devel brings: build-deps builds
# libva 2.23.0 from git with autogen.sh (autoconf, automake, libtool) and its configure asks
# pkg-config for x11 xext xfixes x11-xcb xcb xcb-dri3, gl, libdrm and wayland-client/-scanner.
#   build-deps.sh debian|fedora
# CUDA: the package must come out with CUDA (engine/scripts/build.sh: an NVIDIA host without it
# pays ~11 ms). NVIDIA's network repository, only the compiler and the runtime headers
# (cuda-minimal-build), not the 5 GB .run installer upstream downloads. Its signing key is
# checked against the fingerprint below before apt or dnf trusts it.
# nvcc's host compiler is the distribution's g++ (Debian 13: gcc 14, Fedora 45: gcc 16), which
# builds the rest of the engine; CUDA 13.5's crt/host_config.h refuses only gcc > 16. Not
# Fedora's compat gcc15-c++: its /usr/lib/gcc/x86_64-redhat-linux/15/libstdc++.so is a link
# stub without gcc 16's GLIBCXX_3.4.35/3.4.36 default symbols, and CMake puts that directory on
# the engine's link line, so gcc 16 objects fail to link (CI job 8494).
# NVIDIA's fedora45 repository had no CUDA toolkit on 2026-11-29 (only DCGM), so Fedora 45 takes
# fedora44's (cuda_repo below); move it when fedora45 has cuda-minimal-build.
# Also what Vibepollo's cmake wants on Linux beyond upstream's list (pinned commit, engine/patches
# applied): sqlite3 REQUIRED (cmake/dependencies/common.cmake), gio-2.0 gio-unix-2.0 REQUIRED
# (compile_definitions/linux.cmake); PNG, JPEG and webp (compile_definitions/common.cmake),
# optional on Linux but linked by the Arch engine (readelf of /usr/bin/pyrovision-engine:
# libpng16, libjpeg, libwebp, libsqlite3, libgio). Names checked on packages.debian.org/trixie/
# <name> and packages.fedoraproject.org/pkgs/<source>/<name> (Fedora 45 listed): libsqlite3-dev
# sqlite-devel, libglib2.0-dev glib2-devel, libpng-dev libpng-devel, libjpeg-dev
# libjpeg-turbo-devel, libwebp-dev libwebp-devel. Boost and nlohmann_json are not installed:
# cmake fetches the pinned versions (FetchContent), as on Arch.
# Debian only: the libraries the Host binary links (built on Ubuntu in the host job; readelf -d
# of the Arch /usr/bin/pyrovision: webkit2gtk-4.1, javascriptcoregtk-4.1, soup-3.0, gtk-3/gdk-3,
# cairo, gdk_pixbuf, dbus, glib). dpkg-shlibdeps reads their packages' shlibs/symbols files to
# write the Host's Depends and stops when one is missing (CI job 8534); rpmbuild takes its
# requires from the binary's sonames.
# bsdtar (Debian's libarchive-tools, Fedora's bsdtar): scripts/ci/check-licences.sh reads the
# packages with it (CI run 3808).
set -euo pipefail

distro=${1:-}
# CUDA 13.5: sm_75 to sm_120 (the build's `dist` list) and gcc 14
cuda_major_minor=13-5
cuda_dir=/usr/local/cuda-${cuda_major_minor/-/.}
# NVIDIA's repository signing keys, one per repository ("Kitmaker (<distribution>)
# <kitmaker@nvidia.com>"): the key file each repository serves is used only when it is this key.
# Read 2026-11-29: debian13/x86_64/8793F200.pub (its InRelease verified with it) and
# fedora44/x86_64/73CD9B30.pub (the gpgkey of that repository's cuda-fedora44.repo)
debian_key=8793F200.pub debian_key_fpr=02182E60104FCDC26EAE1B8597A5D4CB8793F200
fedora_key=73CD9B30.pub fedora_key_fpr=129994480EC63D2789BC98E490DFED2F73CD9B30

fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }
check_key() {  # $1 an armored public key file, $2 the one primary key it must hold
  local fprs
  fprs=$(gpg --show-keys --with-colons "$1" | awk -F: '$1 == "pub" { p = 1; next } p && $1 == "fpr" { print $10; p = 0 }')
  [[ $fprs == "$2" ]] \
    || { echo "error: $1 is not NVIDIA's repository key $2 (got: ${fprs:-none})" >&2; exit 1; }
}

case $distro in
  debian)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends \
      build-essential cmake ninja-build git ca-certificates curl gnupg file pkg-config nasm \
      python3 python3-jinja2 python3-setuptools appstream desktop-file-utils \
      libcap-dev libcurl4-openssl-dev libdrm-dev libevdev-dev libgbm-dev libminiupnpc-dev \
      libnotify-dev libnuma-dev libopus-dev libpipewire-0.3-dev libpulse-dev libssl-dev \
      libsystemd-dev systemd-dev libudev-dev udev libwayland-dev libx11-dev libxcb-shm0-dev \
      libxcb-xfixes0-dev libxcb1-dev libxfixes-dev libxrandr-dev libxtst-dev libvulkan-dev \
      glslang-tools glslc libva-dev libegl-dev libgl-dev \
      autoconf automake libtool libxext-dev libx11-xcb-dev libxcb-dri3-dev \
      libsqlite3-dev libglib2.0-dev libpng-dev libjpeg-dev libwebp-dev \
      dpkg-dev libarchive-tools \
      libwebkit2gtk-4.1-0 libjavascriptcoregtk-4.1-0 libsoup-3.0-0 libgtk-3-0t64 libcairo2 \
      libgdk-pixbuf-2.0-0 libdbus-1-3
    repo=https://developer.download.nvidia.com/compute/cuda/repos/debian13/x86_64
    fetch "$repo/$debian_key" /tmp/cuda.pub
    check_key /tmp/cuda.pub "$debian_key_fpr"
    gpg --dearmor < /tmp/cuda.pub > /usr/share/keyrings/cuda.gpg
    echo "deb [signed-by=/usr/share/keyrings/cuda.gpg] $repo/ /" > /etc/apt/sources.list.d/cuda.list
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends "cuda-minimal-build-$cuda_major_minor"
    nvcc_ccbin=/usr/bin/g++
    ;;
  fedora)
    # fedora:45 is pinned by digest, and the sweep reports only a new release (46): bring the
    # image's own packages up to date first, so the build has the release's security fixes
    dnf upgrade -y -q --refresh
    dnf install -y -q \
      gcc gcc-c++ cmake ninja-build git curl gnupg2 file pkgconf nasm which findutils \
      python3 python3-jinja2 python3-setuptools appstream desktop-file-utils \
      libcap-devel libcurl-devel libdrm-devel libevdev-devel mesa-libgbm-devel miniupnpc-devel \
      libnotify-devel numactl-devel opus-devel pipewire-devel pulseaudio-libs-devel openssl-devel \
      systemd-devel libX11-devel libxcb-devel libXfixes-devel libXrandr-devel libXtst-devel \
      vulkan-loader-devel glslang glslc libva-devel libglvnd-devel mesa-libGL-devel mesa-libEGL-devel \
      wayland-devel \
      autoconf automake libtool make libXext-devel \
      sqlite-devel glib2-devel libpng-devel libjpeg-turbo-devel libwebp-devel \
      rpm-build bsdtar
        # (a new repository has its own key: change fedora_key and its fingerprint with it)
    cuda_repo=https://developer.download.nvidia.com/compute/cuda/repos/fedora44/x86_64
    fetch "$cuda_repo/$fedora_key" /etc/pki/rpm-gpg/cuda.pub
    check_key /etc/pki/rpm-gpg/cuda.pub "$fedora_key_fpr"
    cat > /etc/yum.repos.d/cuda.repo <<REPO
[cuda]
name=NVIDIA CUDA
baseurl=$cuda_repo
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=file:///etc/pki/rpm-gpg/cuda.pub
REPO
    dnf install -y -q "cuda-minimal-build-$cuda_major_minor"
    nvcc_ccbin=/usr/bin/g++
    ;;
  *) sed -n '2,13p' "$0" >&2; exit 2 ;;
esac

[[ -x $cuda_dir/bin/nvcc ]] || { echo "error: no $cuda_dir/bin/nvcc after the install" >&2; exit 1; }
[[ -x $nvcc_ccbin ]] || { echo "error: no $nvcc_ccbin for nvcc" >&2; exit 1; }
"$cuda_dir/bin/nvcc" --version | tail -n 2
# For the next CI steps: build.sh finds nvcc through CUDA_PATH and takes NVCC_CCBIN as it is
if [[ -n ${GITHUB_ENV:-} ]]; then
  echo "CUDA_PATH=$cuda_dir" >> "$GITHUB_ENV"
  echo "NVCC_CCBIN=$nvcc_ccbin" >> "$GITHUB_ENV"
fi
