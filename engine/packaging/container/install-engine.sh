#!/bin/bash
# Installs the engine, and only the engine, from a Pyrovision Arch package
# (pyrovision-<version>-x86_64.pkg.tar.zst) into a container image. The Containerfile next to this
# script runs it; docs/design/engine-container.md says why the image is built this way.
#
# A package built from a tree with host/app also carries Pyrovision Host: its program, desktop
# entry, icons and licence folder. The image is the engine's alone: this script extracts an
# allowlist of the engine's paths, so none of that can reach the image, and installs the
# package's dependencies without the ones only the Host needs.
#
#   install-engine.sh <package> [--root DIR] [--no-deps]
#     --root DIR   extract under DIR instead of / (tests)
#     --no-deps    install no dependencies; print the pacman targets instead (tests)
set -euo pipefail

usage() { echo "usage: install-engine.sh <package> [--root DIR] [--no-deps]" >&2; exit 2; }

pkg='' root=/ deps=1
while (($#)); do
  case $1 in
    --root) (($# >= 2)) || usage; root=$2; shift 2 ;;
    --no-deps) deps=0; shift ;;
    -*) usage ;;
    *) [[ -z $pkg ]] || usage; pkg=$1; shift ;;
  esac
done
[[ -n $pkg && -f $pkg ]] || usage

# The engine's paths (engine/packaging/arch/PKGBUILD, package()). Not its systemd user unit, the
# auto-installer, the udev rule or pyrovision-stream: a container has no user manager, installs
# nothing on the host, and has no Omarchy to keep awake.
engine_paths=(
  usr/bin/pyrovision-engine
  usr/share/pyrovision
  usr/share/licenses/pyrovision/engine
)
excluded=(
  'usr/share/pyrovision/installer'
  'usr/share/pyrovision/pyrovision-stream'
)
# What only the Host needs (the PKGBUILD's `if [[ $_with_host == true ]]` depends). coreutils and
# glibc are in every Arch image anyway; cairo, dbus and gdk-pixbuf2 come with gtk3 if it needs them.
host_only_deps=' coreutils cairo dbus gdk-pixbuf2 glibc libayatana-appindicator libsoup3 webkit2gtk-4.1 '

mkdir -p "$root"
exclude_args=()
for e in "${excluded[@]}"; do
  exclude_args+=(--exclude "$e")
done
bsdtar -xpf "$pkg" -C "$root" "${exclude_args[@]}" "${engine_paths[@]}"

# Nothing of the Host, whatever the package holds
for p in usr/bin/pyrovision usr/bin/pyrovision-host usr/share/licenses/pyrovision/app \
  usr/share/applications/pyrovision.desktop; do
  if [[ -e $root/$p || -L $root/$p ]]; then
    echo "install-engine.sh: $p was extracted: the image must not carry the Host" >&2
    exit 1
  fi
done
[[ -x $root/usr/bin/pyrovision-engine && -f $root/usr/share/licenses/pyrovision/engine/LICENSE ]] || {
  echo "install-engine.sh: $pkg has no engine or no engine licence" >&2
  exit 1
}

targets=()
while IFS= read -r line; do
  [[ $line == 'depend = '* ]] || continue
  dep=${line#depend = }
  [[ $host_only_deps == *" $dep "* ]] && continue
  targets+=("$dep")
done < <(bsdtar -xOf "$pkg" .PKGINFO)
((${#targets[@]})) || { echo "install-engine.sh: no dependencies in $pkg's .PKGINFO" >&2; exit 1; }

if ((deps)); then
  # Dependencies may be sonames (libssl.so=3-64): pacman resolves them to the package providing them
  pacman -S --noconfirm --needed --asdeps "${targets[@]}"
else
  printf '%s\n' "${targets[@]}"
fi
