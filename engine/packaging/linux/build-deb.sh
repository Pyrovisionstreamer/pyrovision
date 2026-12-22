#!/bin/bash
# Builds the two Debian packages from the trees stage.sh wrote, on Debian 13 (trixie), with
# dpkg-deb and dpkg-shlibdeps (dpkg-dev):
#   build-deb.sh [--previous] <stage dir> <out dir>
#     <stage dir>/pyrovision-engine  ->  <out dir>/pyrovision-engine_<version>_amd64.deb
#     <stage dir>/pyrovision         ->  <out dir>/pyrovision_<version>_amd64.deb
# The version is common.sh's (2:<VERSION>-<pkgrel>). --previous builds the install test's older
# pair: pkgrel one lower, and the engine with one more file, which the upgrade must remove.
# Depends: the libraries the binaries link (dpkg-shlibdeps), plus what the Arch package
# depends on that nothing links (below).
# Debian Policy 12.5 and 12.7: each package has /usr/share/doc/<package>/copyright (it points to
# the licence files) and changelog.Debian.gz. File times: SOURCE_DATE_EPOCH (common.sh).
set -euo pipefail
source "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)

previous=0
[[ ${1:-} == --previous ]] && { previous=1; shift; }
(($# == 2)) || { sed -n '2,10p' "$0" >&2; exit 2; }
stage=$(cd "$1" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)
for p in "$pv_engine_name" "$pv_host_name"; do
  [[ -d $stage/$p/usr ]] || { echo "error: $stage/$p is not a staged package (stage.sh)" >&2; exit 1; }
done
if ((previous)); then
  ((pv_pkgrel > 0)) || { echo "error: --previous needs pkgrel above 0" >&2; exit 1; }
  pv_pkgrel=$((pv_pkgrel - 1))
fi
version=$pv_epoch:$pv_version-$pv_pkgrel$pv_test_suffix
file_version=$pv_version-$pv_pkgrel$pv_test_suffix

pv_debian_suite=trixie
work=$(mktemp -d "$out/.build-deb.XXXXXX")
trap 'rm -rf "$work"' EXIT

# ${shlibs:Depends} of the given ELF files: dpkg-shlibdeps reads debian/control in its working directory
shlibs() {
  mkdir -p "$work/shlibs/debian"
  printf 'Source: pyrovision\n\nPackage: %s\nArchitecture: amd64\n' "$1" > "$work/shlibs/debian/control"
  shift
  (cd "$work/shlibs" && dpkg-shlibdeps -O "$@") | sed -n 's/^shlibs:Depends=//p'
}

# A maintainer script: $1 its path, $2 the case pattern (dpkg's action, the script's own $1)
# that runs $3, a body from scriptlets/
maint_script() {
  {
    echo '#!/bin/sh'
    echo 'set -e'
    echo 'case "$1" in'
    echo "  $2)"
    # not indented: removed-message.sh's here-document ends at a line that is END alone
    cat "$here/scriptlets/$3"
    echo '    ;;'
    echo 'esac'
    echo 'exit 0'
  } > "$1"
  chmod 755 "$1"
}

# /usr/share/doc/<package>/: copyright, which points to the package's licence directory (the
# texts stay where the Arch package has them), and a one-entry changelog.Debian.gz. $1 package, $2 root
doc_files() {
  local name=$1 doc=$2/usr/share/doc/$1 what
  install -d -m755 "$doc"
  if [[ $name == "$pv_engine_name" ]]; then
    what="Pyrovision Engine, a fork of Vibepollo (Sunshine), is free software under the GNU General
Public License version 3 (GPL-3.0-only). Its licence, its NOTICE files and the licences of the
components built into it are in /usr/share/licenses/pyrovision/engine/. On Debian systems the
GPL version 3 is also in /usr/share/common-licenses/GPL-3."
  else
    what="Pyrovision Host is free software under the GNU General Public License version 3
(GPL-3.0-only). Its licence, its NOTICE and the notices of the third-party components in it
are in /usr/share/licenses/pyrovision/app/. On Debian systems the GPL version 3 is also in
/usr/share/common-licenses/GPL-3."
  fi
  printf '%s\n\nUpstream: %s\n' "$what" "$pv_url" > "$doc/copyright"
  {
    echo "$name ($version) $pv_debian_suite; urgency=medium"
    echo
    echo "  * Pyrovision $pv_version, package release $pv_pkgrel."
    echo
    echo " -- $pv_maintainer  $(LC_ALL=C date -u -R -d "@$SOURCE_DATE_EPOCH")"
  } | gzip -9n > "$doc/changelog.Debian.gz"
  chmod 644 "$doc/copyright" "$doc/changelog.Debian.gz"
}

# $1 package name, $2 the control fields after Version and Depends, $3 Depends
build() {
  local name=$1 fields=$2 depends=$3 root=$work/$1
  cp -a "$stage/$name" "$root"
  if ((previous)) && [[ $name == "$pv_engine_name" ]]; then
    echo 'only in the install test'"'"'s older package; the upgrade removes it' > "$root/usr/share/pyrovision/upgrade-test-old-file"
  fi
  doc_files "$name" "$root"
  install -d -m755 "$root/DEBIAN"
  (cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"
  {
    echo "Package: $name"
    echo "Version: $version"
    echo "Architecture: amd64"
    echo "Maintainer: $pv_maintainer"
    echo "Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)"
    echo "Depends: $depends"
    printf '%s\n' "$fields"
    echo "Homepage: $pv_url"
  } > "$root/DEBIAN/control"
  if [[ $name == "$pv_engine_name" ]]; then
    maint_script "$root/DEBIAN/postinst" 'configure' udev-reload.sh
    maint_script "$root/DEBIAN/postrm" 'remove' removed-message.sh
  fi
  dpkg-deb --root-owner-group -Zxz --build "$root" "$out/${name}_${file_version}_amd64.deb" > /dev/null
  echo "build-deb.sh: $out/${name}_${file_version}_amd64.deb"
}

engine_depends=$(shlibs "$pv_engine_name" "$stage/$pv_engine_name/usr/bin/pyrovision-engine")
host_depends=$(shlibs "$pv_host_name" "$stage/$pv_host_name/usr/bin/pyrovision")
[[ -n $engine_depends && -n $host_depends ]] || { echo "error: dpkg-shlibdeps found no libraries" >&2; exit 1; }

# The engine: udev for the rule, and what it loads at run time with dlopen, which
# dpkg-shlibdeps cannot see (strings of the Arch engine, less its NEEDED list, 2026-11-29): EGL
# through libglvnd, avahi's client libraries (mDNS: without them TVs do not find the PC; Debian's
# avahi-daemon does not depend on them) and the X11 capture's libraries, all in the Arch
# package's depends. NVIDIA's libcuda and libnvidia-encode come with the driver. Recommends: the
# Arch package's avahi (the daemon the client talks to), mesa's VA-API
# and Vulkan drivers (AMD and Intel encoding), and PipeWire and the portal (the kwin and portal
# capture's) on every desktop. Debian has no "A if B" relation, and an alternative or a virtual
# package makes apt install a backend nobody chose (xdg-desktop-portal-backend: phosh's, on a
# system without one), so the desktop's own pieces are Suggests: its portal backend and on KDE
# kscreen-doctor (libkscreen-bin). Debian's task-gnome-desktop and task-kde-desktop install them
# already (apt-get install -s, 2026-11-29). Conflicts: what the Arch package conflicts with
# (another streaming host on the same ports)
build "$pv_engine_name" "Recommends: avahi-daemon, mesa-va-drivers, mesa-vulkan-drivers, pipewire, xdg-desktop-portal
Suggests: nvidia-driver, xdg-desktop-portal-gnome, xdg-desktop-portal-kde, libkscreen-bin
Conflicts: sunshine, vibepollo
Section: video
Priority: optional
Description: Pyrovision Engine: sends your PC's screen to your TV or phone${pv_test_suffix:+ (TEST ONLY build, never ship)}
 Captures the PC's screen and sound and sends them to your devices (a Vibepollo
 fork, GPL-3.0), as the user unit pyrovision-engine.service. Pyrovision Host
 (the package pyrovision) is its app." "$engine_depends, udev, libegl1, libavahi-client3, libavahi-common3, libx11-6, libxcb1, libxcb-shm0, libxfixes3, libxrandr2"

# The Host: the engine of exactly this version (on Arch both are one package), the tray's
# libayatana-appindicator (loaded at run time) and hicolor-icon-theme (it owns the icon
# directories; the Arch package depends on it). It replaces the Tauri bundle pyrovision-host,
# whose /usr/bin/pyrovision-host this package has as a link. The appindicator stays a Depends on
# every desktop: the tray crate (libappindicator-sys 0.9) panics when neither
# libayatana-appindicator3.so.1 nor libappindicator3.so.1 loads. Suggests: GNOME's AppIndicator
# extension, without which GNOME shows no tray icon; not a Recommends, which would install
# GNOME Shell on KDE (it depends on gnome-shell)
build "$pv_host_name" "Suggests: gnome-shell-extension-appindicator
Conflicts: pyrovision-host
Replaces: pyrovision-host
Provides: pyrovision-host (= $version)
Section: video
Priority: optional
Description: Pyrovision: your PC's screen on your TV or phone
 Pyrovision Host picks what devices see (a whole monitor, or single programs
 on the device's own display), shows latency and health, and pairs them." \
  "$pv_engine_name (= $version), $host_depends, libayatana-appindicator3-1, hicolor-icon-theme"
