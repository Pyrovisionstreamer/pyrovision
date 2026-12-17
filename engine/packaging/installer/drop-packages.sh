#!/bin/bash
# Hand a Pyrovision package to the root auto-installer, as the app's Settings > Updates does,
# and wait for its answer. No sudo: the inbox belongs to you.
#
#   engine/packaging/installer/drop-packages.sh pyrovision-<ver>-x86_64.pkg.tar.zst
#
# The file goes in as .NAME.partial and is renamed to NAME once complete. Then it prints
# status.json once the installer has written a new one (up to 15 minutes: pacman may wait
# for its lock). It doesn't restart anything: after an install,
#   systemctl --user daemon-reload && systemctl --user restart pyrovision-engine
# and restart the app.
set -euo pipefail

base=${PYROVISION_INSTALLER_DIR:-/var/lib/pyrovision-installer}
inbox=$base/inbox
status=$base/status.json

if (($# != 1)); then
  sed -n '2,11p' "$0" >&2
  exit 2
fi
[[ -d $inbox && -w $inbox ]] || {
  echo "No writable inbox at $inbox: set up the installer first (setup-installer.sh, with sudo)" >&2
  exit 1
}

f=$1
name=${f##*/}
case $name in
  *-debug-*) echo "$name: debug packages are never installed by the installer" >&2; exit 1 ;;
  pyrovision-[0-9]*-x86_64.pkg.tar.zst) ;;
  *) echo "$name: not a pyrovision package" >&2; exit 1 ;;
esac
[[ -f $f ]] || { echo "$f: no such file" >&2; exit 1; }

before=$(cat "$status" 2> /dev/null || true)
rm -f "$inbox/.$name.partial"
cp -- "$f" "$inbox/.$name.partial"
sync -- "$inbox/.$name.partial"
mv -- "$inbox/.$name.partial" "$inbox/$name"
echo "Dropped $name"

for _ in $(seq 1 900); do
  now=$(cat "$status" 2> /dev/null || true)
  if [[ $now != "$before" ]]; then
    echo "$now"
    exit 0
  fi
  sleep 1
done
echo "No answer from the installer in 15 minutes: systemctl status pyrovision-engine-install.path" >&2
exit 1
