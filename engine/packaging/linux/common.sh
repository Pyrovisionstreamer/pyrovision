# shellcheck shell=bash
# Shared by the deb and rpm scripts in this folder: the repo, the version and the package names.
# Sourced, not run. The packages copy the Arch package (engine/packaging/arch/PKGBUILD), split
# in two, one package per program:
#   pyrovision-engine  the engine: what the PKGBUILD's package() installs before the Host, less
#                      the root auto-installer (engine/packaging/installer takes pacman packages only)
#   pyrovision         the Host, laid out as in the Arch package; it depends on pyrovision-engine
#                      of the same version, since on Arch both are one package
# Versions (docs/release.md, "Versions"): the Arch package's epoch and pkgrel, from the PKGBUILD,
# and VERSION with '-' as '~', so a pre-release sorts before its final in dpkg and rpm as in
# pacman (0.2.0-rc.1 gives 0.2.0~rc.1):
#   deb  <epoch>:<VERSION>-<pkgrel>                 2:0.2.4-6
#   rpm  Epoch <epoch>, Version <VERSION>, Release <pkgrel><dist>   2:0.2.4-6.fc45
# PV_PKGREL overrides pkgrel (the install test builds an older pair with it).
# PV_TEST_SWENC=1: the TEST ONLY packages of the GNOME/KDE test VMs, from the engine that
# engine/scripts/build.sh --test-swenc built (work/build-swenc, patch 0233: the software H.264
# encoder). "~testswenc" follows pkgrel (2:0.2.4-6~testswenc), so they sort before the release of
# that number and a real package replaces them. Never shipped: stage.sh checks the engine is the
# test one, and scripts/ci/check-licences.sh engine refuses it in every release package job.
# SOURCE_DATE_EPOCH (reproducible-builds.org): the commit's time unless set, so two builds of a
# commit have the same file times and rpm build time (dpkg-deb and rpmbuild read it).

pv_repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
pv_pkgbuild=$pv_repo/engine/packaging/arch/PKGBUILD

pv_pkgbuild_value() {  # $1: epoch or pkgrel; the PKGBUILD's top-level assignment
  local v
  v=$(grep -Pom1 "^$1=\\K[0-9]+\$" "$pv_pkgbuild") \
    || { echo "error: no $1=<number> line in $pv_pkgbuild" >&2; return 1; }
  printf '%s' "$v"
}

pv_version=$(< "$pv_repo/VERSION")
pv_version=${pv_version//-/\~}
pv_epoch=$(pv_pkgbuild_value epoch)
pv_pkgrel=${PV_PKGREL:-$(pv_pkgbuild_value pkgrel)}
[[ $pv_version =~ ^[0-9][0-9A-Za-z.~]*$ ]] || { echo "error: VERSION '$pv_version' is not a package version" >&2; exit 1; }
[[ $pv_pkgrel =~ ^[0-9]+$ ]] || { echo "error: pkgrel '$pv_pkgrel' is not a number" >&2; exit 1; }
pv_engine_build=work/build
pv_test_suffix=
if [[ ${PV_TEST_SWENC:-} == 1 ]]; then
  pv_engine_build=work/build-swenc
  pv_test_suffix='~testswenc'
fi

if [[ -z ${SOURCE_DATE_EPOCH:-} ]]; then
  SOURCE_DATE_EPOCH=$(git -C "$pv_repo" log -1 --format=%ct 2> /dev/null) \
    || { echo "error: no git commit in $pv_repo for SOURCE_DATE_EPOCH: set it" >&2; exit 1; }
fi
[[ $SOURCE_DATE_EPOCH =~ ^[0-9]+$ ]] || { echo "error: SOURCE_DATE_EPOCH '$SOURCE_DATE_EPOCH' is not a number" >&2; exit 1; }
export SOURCE_DATE_EPOCH

pv_engine_name=pyrovision-engine
pv_host_name=pyrovision
pv_maintainer='Pyrovision Inc. <hello@pyrovision.app>'
pv_url='https://pyrovision.app'
