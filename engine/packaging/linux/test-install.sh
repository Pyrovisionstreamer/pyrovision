#!/bin/bash
# Install test of the deb or rpm packages, as root in a fresh Debian 13 or Fedora container
# (CI: .gitea/workflows/linux-packages.yml). Never on a real system: it installs and removes.
#   test-install.sh deb|rpm <dir>
#     <dir>/*.deb or *.rpm             the packages to test (build-deb.sh, build-rpm.sh)
#     <dir>/previous/*.deb or *.rpm    the older pair (--previous)
# First it checks the per-desktop dependencies: the packages declare them, each named package is
# in the repositories, and a simulated GNOME or KDE install with the new pair (recommends on)
# pulls in nothing of the other desktop. Then it installs the older pair with the package manager
# (apt install ./x.deb, dnf install ./x.rpm), upgrades to the new one, then removes the engine,
# which must take the Host with it. It checks after each install: the version, every file of the
# layout, the unit, KWin's permission file, the udev rule, no file capabilities, every linked
# library found, `pyrovision-engine --version` as a user, and the package manager's own verify;
# after the upgrade, that the older package's extra file is gone; after the removal, that nothing
# of either package is left. Needs no systemd running: nothing starts.
set -euo pipefail

kind=${1:-} dir=${2:-}
[[ ($kind == deb || $kind == rpm) && -d $dir ]] || { sed -n '2,15p' "$0" >&2; exit 2; }
dir=$(cd "$dir" && pwd)
shopt -s nullglob
new=("$dir"/*."$kind") old=("$dir"/previous/*."$kind")
((${#new[@]} == 2 && ${#old[@]} == 2)) || { echo "error: expected two new and two previous .$kind files in $dir" >&2; exit 1; }
log=$(mktemp)

failures=0
ok() { echo "  ok    $*"; }
fail() { echo "::error::$*"; echo "  FAIL  $*"; failures=$((failures + 1)); }
step() { echo; echo "== $*"; }

# KWin's screen capture permission (stage.sh), under the name the engine looks for
kwin_desktop=/usr/share/applications/io.github.Nonary.vibepollo.kwin.desktop
# The layout (stage.sh): files and links of both packages
files=(
  /usr/bin/pyrovision-engine
  /usr/share/pyrovision/engine.conf
  /usr/share/pyrovision/pyrovision-stream
  /usr/lib/udev/rules.d/60-pyrovision.rules
  /usr/lib/modules-load.d/60-pyrovision.conf
  "$kwin_desktop"
  /usr/lib/systemd/user/pyrovision-engine.service
  /usr/share/licenses/pyrovision/engine/LICENSE
  /usr/share/licenses/pyrovision/engine/NOTICE
  /usr/share/licenses/pyrovision/engine/NOTICE.vibepollo
  /usr/bin/pyrovision
  /usr/share/applications/pyrovision.desktop
  /usr/share/icons/hicolor/32x32/apps/pyrovision.png
  /usr/share/icons/hicolor/128x128/apps/pyrovision.png
  /usr/share/icons/hicolor/256x256/apps/pyrovision.png
  /usr/share/icons/hicolor/512x512/apps/pyrovision.png
  /usr/share/licenses/pyrovision/app/LICENSE
  /usr/share/licenses/pyrovision/app/NOTICE
  /usr/share/licenses/pyrovision/app/THIRD-PARTY-NOTICES
)
links=(
  '/usr/bin/pyrovision-host pyrovision'
  '/usr/share/pyrovision-engine/pyrovision-stream ../pyrovision/pyrovision-stream'
)
# Not in these packages (the root auto-installer takes pacman packages only), and nothing
# Vibepollo installs under its own names
absent=(/usr/share/pyrovision/installer /usr/bin/vibepollo /usr/bin/sunshine)
gone_after_remove=(/usr/share/pyrovision /usr/share/pyrovision-engine /usr/share/licenses/pyrovision
  "${files[@]}" /usr/bin/pyrovision-host)

pm_install() {  # the package files, through the package manager
  if [[ $kind == deb ]]; then
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@"
  else
    dnf install -y --setopt=install_weak_deps=False "$@"
  fi
}
pm_version() {  # epoch:version-release of an installed package, or nothing
  if [[ $kind == deb ]]; then
    dpkg-query -W -f='${db:Status-Abbrev} ${Version}\n' "$1" 2> /dev/null | sed -n 's/^ii  *//p'
  else
    rpm -q --qf '%{EPOCH}:%{VERSION}-%{RELEASE}\n' "$1" 2> /dev/null || true
  fi
}
pkg_version() {  # the version a package file carries
  if [[ $kind == deb ]]; then dpkg-deb -f "$1" Version; else rpm -qp --qf '%{EPOCH}:%{VERSION}-%{RELEASE}\n' "$1" 2> /dev/null; fi
}
pkg_name() {
  if [[ $kind == deb ]]; then dpkg-deb -f "$1" Package; else rpm -qp --qf '%{NAME}\n' "$1" 2> /dev/null; fi
}

check_installed() {  # $1: the version both packages must have
  local f name want link target caps missing out
  for name in pyrovision-engine pyrovision; do
    [[ $(pm_version "$name") == "$1" ]] && ok "$name $1 installed" || fail "$name: installed '$(pm_version "$name")', expected $1"
  done
  for f in "${files[@]}"; do [[ -f $f ]] && ok "$f" || fail "missing $f"; done
  for link in "${links[@]}"; do
    f=${link%% *} want=${link#* }
    target=$(readlink "$f" || true)
    [[ $target == "$want" && -e $f ]] && ok "$f -> $want" || fail "$f: link to '$target', expected $want (resolving)"
  done
  for f in "${absent[@]}"; do [[ ! -e $f ]] && ok "no $f" || fail "$f is installed"; done
  [[ -x /usr/bin/pyrovision-engine && -x /usr/bin/pyrovision && -x /usr/share/pyrovision/pyrovision-stream ]] \
    && ok "programs executable" || fail "a program is not executable"
  # The user unit: present, the engine's, enabled by nobody (as on Arch, the user enables it)
  grep -qx 'ExecStart=/usr/bin/pyrovision-engine' /usr/lib/systemd/user/pyrovision-engine.service \
    && ok "unit runs /usr/bin/pyrovision-engine" || fail "unit's ExecStart is not /usr/bin/pyrovision-engine"
  if compgen -G '/etc/systemd/user/*.wants/pyrovision-engine.service' > /dev/null; then
    fail "the package enabled the user unit globally"
  else
    ok "unit not enabled by the package"
  fi
  # KWin's permission file: a valid entry, out of app menus, for the engine's own path
  desktop-file-validate "$kwin_desktop" > "$log" 2>&1 \
    && ok "desktop-file-validate $kwin_desktop" || { cat "$log"; fail "desktop-file-validate $kwin_desktop"; }
  for want in 'Exec=/usr/bin/pyrovision-engine' 'NoDisplay=true' 'X-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1'; do
    grep -qx "$want" "$kwin_desktop" && ok "$kwin_desktop: $want" || fail "$kwin_desktop has no line $want"
  done
  # One engine.conf for every desktop: no capture line, so the engine picks the desktop's
  # capture at each start (patch 0230)
  out=$(grep -nE '^[[:space:]]*capture[[:space:]]*=' /usr/share/pyrovision/engine.conf || true)
  [[ -z $out ]] && ok "engine.conf has no capture line" || fail "engine.conf sets capture: $out"
  if udevadm verify --help > /dev/null 2>&1; then
    udevadm verify --resolve-names=never /usr/lib/udev/rules.d/60-pyrovision.rules > "$log" 2>&1 \
      && ok "udevadm verify 60-pyrovision.rules" || { cat "$log"; fail "udevadm verify 60-pyrovision.rules"; }
  else
    fail "no udevadm verify (systemd 255 or later) to check the udev rule"
  fi
  # No file capabilities, as on Arch: a setcap'd engine fails the capability sanitizer under the
  # systemd user manager. No setuid or setgid file either
  caps=$(getcap -r /usr/bin/pyrovision-engine /usr/bin/pyrovision /usr/share/pyrovision 2> /dev/null || true)
  [[ -z $caps ]] && ok "no file capabilities" || fail "file capabilities: $caps"
  out=$(find /usr/bin/pyrovision-engine /usr/bin/pyrovision /usr/share/pyrovision -perm /6000 2> /dev/null || true)
  [[ -z $out ]] && ok "no setuid or setgid file" || fail "setuid or setgid: $out"
  # Every library either binary links is there: the packages' dependencies are complete
  for f in /usr/bin/pyrovision-engine /usr/bin/pyrovision; do
    missing=$(ldd "$f" | grep 'not found' || true)
    [[ -z $missing ]] && ok "ldd $f: all found" || fail "ldd $f: $missing"
  done
  # And every library the engine loads with dlopen, which ldd cannot see (the Depends and
  # Requires build-deb.sh and pyrovision.spec add for them; NVIDIA's come with the driver)
  libs=$(ldconfig -p)
  for so in libEGL.so.1 libavahi-client.so.3 libavahi-common.so.3 libX11.so.6 libxcb.so.1 \
    libxcb-shm.so.0 libXfixes.so.3 libXrandr.so.2; do
    grep -qF $'\t'"$so (libc6,x86-64)" <<< "$libs" && ok "dlopen library $so" || fail "no $so (the engine loads it at run time)"
  done
  # --version reads no config and writes no log; as a user, since the engine refuses root
  out=$(runuser -u pvtest -- env HOME=/home/pvtest /usr/bin/pyrovision-engine --version 2>&1 || true)
  grep -q 'Pyrovision Engine version: .*-pyrovision\.' <<< "$out" \
    && ok "pyrovision-engine --version: $(grep -m1 'version' <<< "$out")" || { echo "$out"; fail "pyrovision-engine --version"; }
  if [[ $kind == deb ]]; then
    dpkg --verify pyrovision-engine pyrovision > "$log" 2>&1 && [[ ! -s $log ]] \
      && ok "dpkg --verify" || { cat "$log"; fail "dpkg --verify"; }
  else
    rpm -V pyrovision-engine pyrovision > "$log" 2>&1 && ok "rpm -V" || { cat "$log"; fail "rpm -V"; }
  fi
}

step "Prepare ($kind)"
if [[ $kind == deb ]]; then
  apt-get update > /dev/null
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libcap2-bin desktop-file-utils > /dev/null
else
  dnf install -y libcap util-linux shadow-utils desktop-file-utils > /dev/null
fi
id pvtest > /dev/null 2>&1 || useradd -m pvtest
for f in "${old[@]}" "${new[@]}"; do echo "  $(pkg_name "$f") $(pkg_version "$f")  ${f#"$dir"/}"; done
old_version=$(pkg_version "${old[0]}") new_version=$(pkg_version "${new[0]}")
[[ $(pkg_version "${old[1]}") == "$old_version" && $(pkg_version "${new[1]}") == "$new_version" ]] \
  || fail "the two packages of a pair have different versions"
if [[ $kind == deb ]]; then
  dpkg --compare-versions "$new_version" gt "$old_version" && ok "$new_version sorts after $old_version" \
    || fail "$new_version does not sort after $old_version"
fi

step "Dependencies of $new_version, per desktop"
# What build-deb.sh and pyrovision.spec declare for the desktops: PipeWire and the portal on
# every one, the GNOME and KDE pieces only on their own desktop (rpm: "A if B"; deb: Suggests,
# as Debian has no conditional relation). Each one must be in the distribution's repositories
for f in "${new[@]}"; do
  case $kind:$(pkg_name "$f") in
    deb:pyrovision-engine) fields=$(dpkg-deb -f "$f" Recommends Suggests)
      want=('Recommends: .*\bpipewire\b' 'Recommends: .*\bxdg-desktop-portal\b(,|$)'
        'Suggests: .*\bxdg-desktop-portal-gnome\b' 'Suggests: .*\bxdg-desktop-portal-kde\b' 'Suggests: .*\blibkscreen-bin\b') ;;
    deb:pyrovision) fields=$(dpkg-deb -f "$f" Depends Suggests)
      want=('Depends: .*\blibayatana-appindicator3-1\b' 'Suggests: .*\bgnome-shell-extension-appindicator\b') ;;
    rpm:pyrovision-engine) fields=$(rpm -qp --recommends "$f" 2> /dev/null)
      want=('^pipewire$' '^xdg-desktop-portal$' '^\(xdg-desktop-portal-gnome if gnome-shell\)$'
        '^\(xdg-desktop-portal-kde if kwin\)$' '^\(libkscreen if kwin\)$') ;;
    rpm:pyrovision) fields=$(printf '%s\n' "$(rpm -qp --requires "$f" 2> /dev/null)" "$(rpm -qp --recommends "$f" 2> /dev/null)")
      want=('^libayatana-appindicator-gtk3$' '^\(gnome-shell-extension-appindicator if gnome-shell\)$') ;;
  esac
  for w in "${want[@]}"; do
    grep -qE "$w" <<< "$fields" && ok "$(pkg_name "$f"): $w" || fail "$(pkg_name "$f") does not declare $w"
  done
done
named=(pipewire xdg-desktop-portal xdg-desktop-portal-gnome xdg-desktop-portal-kde)
if [[ $kind == deb ]]; then
  named+=(libkscreen-bin gnome-shell-extension-appindicator libayatana-appindicator3-1)
  for p in "${named[@]}"; do
    [[ -n $(apt-cache show --no-all-versions "$p" 2> /dev/null) ]] && ok "$p is in the repositories" || fail "no package $p in the repositories"
  done
else
  named+=(libkscreen gnome-shell-extension-appindicator libayatana-appindicator-gtk3 gnome-shell kwin)
  for p in "${named[@]}"; do
    [[ -n $(dnf -q repoquery --latest-limit=1 "$p" 2> /dev/null) ]] && ok "$p is in the repositories" || fail "no package $p in the repositories"
  done
fi

step "What $new_version adds to a GNOME and to a KDE install (simulated, with recommends)"
# The packages the transaction would install, without and with the new pair; what the pair adds
# may hold nothing of the other desktop, and the desktop's own pieces must end up installed
sim_installs() {
  # dnf --assumeno always exits 1; an empty list is the failure the caller checks
  if [[ $kind == deb ]]; then
    { apt-get install -s "$@" 2> "$log" || true; } | sed -n 's/^Inst \([^ ]*\) .*/\1/p' | sort -u
  else
    { dnf install --assumeno --setopt=install_weak_deps=True "$@" 2> "$log" || true; } \
      | sed -n '/^Installing/,/^Transaction Summary/{s/^ \([^ ][^ ]*\) .*/\1/p}' | sort -u
  fi
}
gnome_re='^(gnome-shell.*|gnome-session.*|gnome-desktop.*|gdm.*|mutter.*|libmutter-.*|xdg-desktop-portal-gnome|nautilus)$'
kde_re='^(kwin.*|plasma-.*|xdg-desktop-portal-kde|libkscreen.*|kscreen|kf6-.*|libkf6.*)$'
for desk in gnome kde; do
  if [[ $kind == deb ]]; then
    base=task-$desk-desktop
    [[ $desk == gnome ]] && own=(pipewire xdg-desktop-portal xdg-desktop-portal-gnome) \
      || own=(pipewire xdg-desktop-portal xdg-desktop-portal-kde libkscreen-bin)
  else
    [[ $desk == gnome ]] && base=@workstation-product-environment || base=@kde-desktop-environment
    [[ $desk == gnome ]] && own=(pipewire xdg-desktop-portal xdg-desktop-portal-gnome gnome-shell-extension-appindicator) \
      || own=(pipewire xdg-desktop-portal xdg-desktop-portal-kde libkscreen)
  fi
  # The desktop bases already bring the portals, PipeWire and libkscreen, so those need only end
  # up installed; the Fedora GNOME extension must be in what the pair adds (Debian only
  # suggests it)
  [[ $kind:$desk == rpm:gnome ]] && own_added=(gnome-shell-extension-appindicator) || own_added=()
  [[ $desk == gnome ]] && other_re=$kde_re || other_re=$gnome_re
  sim_installs "$base" > "$log.without"
  with=$(sim_installs "$base" "${new[@]}")
  if [[ -z $with ]] || ! grep -qx pyrovision-engine <<< "$with"; then
    cat "$log"; fail "$desk: the simulated install of $base with the new pair resolved nothing"; continue
  fi
  added=$(comm -13 "$log.without" - <<< "$with")
  echo "  $desk ($base) + the new pair adds: $(tr '\n' ' ' <<< "$added")"
  wrong=$(grep -E "$other_re" <<< "$added" || true)
  [[ -z $wrong ]] && ok "$desk: adds nothing of the other desktop" || fail "$desk: the pair pulls in $(tr '\n' ' ' <<< "$wrong")"
  for p in "${own[@]}"; do
    grep -qx "$p" <<< "$with" && ok "$desk: $p installed" || fail "$desk: $p is not installed with $base and the pair"
  done
  for p in "${own_added[@]}"; do
    grep -qx "$p" <<< "$added" && ok "$desk: the pair adds $p" || fail "$desk: the pair does not add $p to $base"
  done
done

step "Install $old_version"
pm_install "${old[@]}"
check_installed "$old_version"
[[ -f /usr/share/pyrovision/upgrade-test-old-file ]] && ok "the older package's extra file" \
  || fail "the older package has no upgrade-test-old-file: not a --previous build"

step "Upgrade to $new_version"
pm_install "${new[@]}"
check_installed "$new_version"
[[ ! -e /usr/share/pyrovision/upgrade-test-old-file ]] && ok "the upgrade removed the older package's file" \
  || fail "upgrade-test-old-file is still there after the upgrade"

step "Remove pyrovision-engine (takes the Host with it)"
if [[ $kind == deb ]]; then
  DEBIAN_FRONTEND=noninteractive apt-get remove -y pyrovision-engine 2>&1 | tee "$log"
  # Nothing to purge (no conffiles); purge whatever dpkg kept, then nothing may be left
  dpkg --purge pyrovision pyrovision-engine > /dev/null 2>&1 || true
  left=$(dpkg-query -W -f='${binary:Package} ${db:Status-Abbrev}\n' pyrovision pyrovision-engine 2> /dev/null | grep -v ' un' || true)
else
  dnf remove -y pyrovision-engine 2>&1 | tee "$log"
  left=$(rpm -q pyrovision pyrovision-engine 2> /dev/null | grep -v 'not installed' || true)
fi
[[ -z $left ]] && ok "neither package is installed" || fail "still installed: $left"
grep -q 'Pyrovision is removed' "$log" && ok "the removal printed what is left to remove" \
  || fail "the removal did not print its message"
for f in "${gone_after_remove[@]}"; do [[ ! -e $f && ! -L $f ]] || fail "$f is left after the removal"; done
ok "no file of either package is left"

echo
if ((failures)); then
  echo "test-install.sh ($kind): $failures check(s) FAILED"
  exit 1
fi
echo "test-install.sh ($kind): every check passed"
