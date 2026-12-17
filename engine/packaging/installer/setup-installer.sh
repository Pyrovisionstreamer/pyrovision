#!/bin/bash
# Pyrovision auto-installer: install or update the root checker. Run it yourself, with sudo:
#
#   sudo /usr/share/pyrovision/installer/setup-installer.sh
#
# That copy came from a package pacman installed as root. Running the repo's copy with sudo runs a
# file the user can write, and installs a checker from there too.
#
# What it does, in order:
#   1. copies pyrovision-engine-install and its two units (next to this script) to a root-only
#      temporary folder and checks that the checker is Python that parses;
#   2. shows the checker's sha256, the installed copy's, and the diff of all three, and asks;
#   3. installs those copies as /usr/local/lib/pyrovision-installer/pyrovision-engine-install
#      (root:root, 0755) and /etc/systemd/system/pyrovision-engine-install.{path,service}
#      (pyrovision-engine-install.path watches
#      /var/lib/pyrovision-installer/inbox/pyrovision-[0-9]*.pkg.tar.zst and starts
#      pyrovision-engine-install.service);
#   4. creates the inbox if it isn't there (owned by the user who ran sudo);
#   5. reloads systemd and restarts the path unit, so the new units are the ones watching.
# Steps 4 and 5 always run, so if anything stopped it halfway, running it again finishes the job.
# After this the installer takes only the one `pyrovision` package, and no longer the two old
# ones. It installs no package and changes nothing else.
set -euo pipefail
# Root runs only system tools, and makes no file more open than its mode says, whatever the caller's
# PATH and umask. Every program below is in /usr/bin on Arch, Debian and Fedora (merged /usr).
export PATH=/usr/bin
umask 022

here=$(cd "$(dirname "$0")" && pwd)
src=$here/pyrovision-engine-install
dir=/usr/local/lib/pyrovision-installer
dest=$dir/pyrovision-engine-install
base=/var/lib/pyrovision-installer
units=(pyrovision-engine-install.path pyrovision-engine-install.service)

if [[ $EUID -ne 0 ]]; then
  echo "Run this with sudo: sudo $0" >&2
  exit 1
fi

# Before anything is written: who owns the inbox, if it has to be made
owner=${SUDO_USER:-}
if [[ ! -d $base/inbox && -z $owner ]]; then
  echo "Run this with sudo from your own account: the inbox needs an owner." >&2
  exit 1
fi

# The repo is writable by the user: review and install the same bytes
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
chmod 700 "$tmp"
install -m 0644 "$src" "$tmp/new"
for unit in "${units[@]}"; do
  install -m 0644 "$here/$unit" "$tmp/$unit"
done
/usr/bin/python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$tmp/new"

echo "New checker:       $(sha256sum < "$tmp/new" | cut -d' ' -f1)  ($src)"
if [[ -e $dest ]]; then
  echo "Installed checker: $(sha256sum < "$dest" | cut -d' ' -f1)  ($dest)"
  same=1
  cmp -s "$dest" "$tmp/new" || same=0
  for unit in "${units[@]}"; do
    cmp -s "/etc/systemd/system/$unit" "$tmp/$unit" || same=0
  done
  if ((same)); then
    echo "The checker and its units are the same; making sure they're running."
  else
    echo
    diff -u --label "installed $dest" --label "new $src" "$dest" "$tmp/new" | cat -v || true
  fi
else
  same=0
  echo "No checker installed yet ($dest)."
fi
if ((!same)); then
  for unit in "${units[@]}"; do
    if [[ -e /etc/systemd/system/$unit ]]; then
      diff -u --label "installed $unit" --label "new $unit" "/etc/systemd/system/$unit" "$tmp/$unit" | cat -v || true
    else
      echo "New unit: $unit"
      cat -v "$tmp/$unit"
    fi
  done
  echo
  read -r -p "Install this checker and these units? [y/N] " answer
  [[ $answer == [yY]* ]] || { echo "Nothing changed."; exit 1; }

  install -d -o root -g root -m 0755 "$dir"
  install -o root -g root -m 0755 "$tmp/new" "$dest"
  echo "Installed $dest"
  for unit in "${units[@]}"; do
    install -o root -g root -m 0644 "$tmp/$unit" "/etc/systemd/system/$unit"
    echo "Installed /etc/systemd/system/$unit"
  done
fi

install -d -o root -g root -m 0755 "$base"
if [[ ! -d $base/inbox ]]; then
  install -d -o "$owner" -g "$(id -gn "$owner")" -m 0700 "$base/inbox"
fi
install -d -o root -g root -m 0700 "$base/work"
systemctl daemon-reload
systemctl enable pyrovision-engine-install.path
systemctl restart pyrovision-engine-install.path
echo "Path unit: $(systemctl is-enabled pyrovision-engine-install.path), $(systemctl is-active pyrovision-engine-install.path)"
echo "Done. The next package dropped in $base/inbox is checked by the new rules, and only pyrovision-<version> is taken."
