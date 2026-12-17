#!/bin/bash
# The Host's build dependencies on Ubuntu 24.04 (Tauri 2's list, plus rpm for the rpm bundle)
# for host-app.yml's build and bundle jobs. The -dev packages also bring the test executables'
# libraries.
set -euo pipefail
sudo=; [[ $EUID -ne 0 ]] && sudo=sudo  # runner images run jobs as root
# Keep the .debs on the runner's volume when mounted (host-app.yml mounts it at /ccache), saving
# about 4 minutes of downloads. Concurrent jobs share the volume, and apt-get install doesn't
# wait for the folder's lock (held ~30 s through download and dpkg): it fails at once with "Could
# not get lock /ccache/host-apt/lock". So jobs take turns through flock, for 15 minutes at most.
# flock -o: apt-get, dpkg and package scripts don't inherit the lock's descriptor, so nothing they
# leave running keeps it; flock holds it until apt-get exits. A wait that runs out exits 75, not
# apt-get's 100.
apt=() lock=()
if [[ -d /ccache && -w /ccache ]]; then
  mkdir -p /ccache/host-apt/partial
  apt=(-o Dir::Cache::Archives=/ccache/host-apt)
  lock=(flock -o -E 75 -w 900 /ccache/host-apt/.pv-lock)
fi
$sudo apt-get update -qq
rc=0
$sudo "${lock[@]}" apt-get install "${apt[@]}" -y -qq --no-install-recommends \
  build-essential curl wget file pkg-config patchelf xdg-utils rpm \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev || rc=$?
if (( rc == 75 && ${#lock[@]} )); then
  echo "::error::another job held /ccache/host-apt/.pv-lock for 15 minutes (its apt-get install); run this job again"
fi
exit "$rc"
