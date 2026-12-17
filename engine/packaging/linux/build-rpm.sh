#!/bin/bash
# Builds the two rpm packages from the trees stage.sh wrote, on Fedora, with rpmbuild (rpm-build):
#   build-rpm.sh [--previous] <stage dir> <out dir>
#     <stage dir>/pyrovision-engine  ->  <out dir>/pyrovision-engine-<version>.x86_64.rpm
#     <stage dir>/pyrovision         ->  <out dir>/pyrovision-<version>.x86_64.rpm
# The version is common.sh's (Epoch 2, Version <VERSION>, Release <pkgrel><dist>). --previous
# builds the install test's older pair, as build-deb.sh does. Requires: what the binaries link
# (rpm's own dependency generator) plus pyrovision.spec's.
set -euo pipefail
source "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)

previous=0
[[ ${1:-} == --previous ]] && { previous=1; shift; }
(($# == 2)) || { sed -n '2,8p' "$0" >&2; exit 2; }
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

work=$(mktemp -d "$out/.build-rpm.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/lists"

# One tree's %files list: every file and link, the package's own directories (/usr/bin and the
# like belong to the system's filesystem packages), licence files marked %license (rpm -qL).
# $3: a directory the other package owns
file_list() {
  local root=$1 not_owned=${3:-} path
  (
    cd "$root"
    find usr -mindepth 1 -type d | sort | while IFS= read -r path; do
      [[ $path =~ ^usr/share/(pyrovision|pyrovision-engine|licenses/pyrovision)(/|$) ]] || continue
      [[ -n $not_owned && $path == "$not_owned" ]] && continue
      printf '%%dir "/%s"\n' "$path"
    done
    find usr \( -type f -o -type l \) | sort | while IFS= read -r path; do
      if [[ $path == usr/share/licenses/* ]]; then
        printf '%%license "/%s"\n' "$path"
      else
        printf '"/%s"\n' "$path"
      fi
    done
  ) > "$2"
}
file_list "$stage/$pv_engine_name" "$work/lists/engine.files"
file_list "$stage/$pv_host_name" "$work/lists/host.files" usr/share/licenses/pyrovision
previous_line=
if ((previous)); then
  marker=usr/share/pyrovision/upgrade-test-old-file
  previous_line="echo 'only in the install test''s older package; the upgrade removes it' > %{buildroot}/$marker"
  echo "\"/$marker\"" >> "$work/lists/engine.files"
fi

# The spec with its values and scriptlet bodies, each value's characters kept as they are
python3 -I - "$here/pyrovision.spec" "$work/pyrovision.spec" <<PY
import sys
text = open(sys.argv[1]).read()
values = {
    "@EPOCH@": "$pv_epoch", "@VERSION@": "$pv_version", "@PKGREL@": "$pv_pkgrel$pv_test_suffix",
    "@URL@": "$pv_url", "@STAGE@": "$stage", "@LISTS@": "$work/lists",
    "@PREVIOUS@": """$previous_line""",
    "@UDEV_RELOAD@": open("$here/scriptlets/udev-reload.sh").read().rstrip("\n"),
    "@REMOVED_MESSAGE@": open("$here/scriptlets/removed-message.sh").read().rstrip("\n"),
}
for key, value in values.items():
    if key not in text:
        sys.exit(f"pyrovision.spec has no {key}")
    if "%" in value and key in ("@UDEV_RELOAD@", "@REMOVED_MESSAGE@"):
        sys.exit(f"{key}: a '%' would be read as an rpm macro")
    text = text.replace(key, value)
open(sys.argv[2], "w").write(text)
PY

# _buildhost keeps the build container's name out of every package header. Build and file
# times come from SOURCE_DATE_EPOCH (common.sh); the spec has no %changelog date
rpmbuild -bb --quiet \
  --define "_topdir $work/rpmbuild" \
  --define "_buildhost pyrovision-ci" \
  --define "source_date_epoch_from_changelog 0" \
  --define "use_source_date_epoch_as_buildtime 1" \
  --define "clamp_mtime_to_source_date_epoch 1" \
  "$work/pyrovision.spec"
find "$work/rpmbuild/RPMS" -name '*.rpm' -exec mv -t "$out" {} +
for f in "$out"/pyrovision-*.rpm; do echo "build-rpm.sh: $f"; done
