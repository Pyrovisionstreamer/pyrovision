# The rpm packages pyrovision (the Host) and pyrovision-engine, from the trees stage.sh wrote.
# build-rpm.sh fills in the @...@ values and the scriptlets, and runs rpmbuild -bb; nothing is
# compiled here. See common.sh for the names and versions, and stage.sh for the files.
%global debug_package %{nil}
%global _build_id_links none

Name:           pyrovision
Epoch:          @EPOCH@
Version:        @VERSION@
Release:        @PKGREL@%{?dist}
Summary:        Pyrovision: your PC's screen on your TV or phone
License:        GPL-3.0-only
URL:            @URL@
ExclusiveArch:  x86_64
# The engine of exactly this version (on Arch both are one package), the tray's
# libayatana-appindicator (loaded at run time) and hicolor-icon-theme (it owns the icon
# directories; the Arch package depends on it). It replaces the Tauri bundle pyrovision-host,
# whose /usr/bin/pyrovision-host this package has as a link.
# The appindicator stays required on every desktop: the tray crate (libappindicator-sys 0.9)
# panics when neither libayatana-appindicator3.so.1 nor libappindicator3.so.1 loads, and the
# library needs only GTK 3, which the Host links anyway. Recommends, on GNOME only: the
# AppIndicator extension, without which GNOME shows no tray icon
Requires:       pyrovision-engine = %{epoch}:%{version}-%{release}
Requires:       libayatana-appindicator-gtk3
Requires:       hicolor-icon-theme
Recommends:     (gnome-shell-extension-appindicator if gnome-shell)
Provides:       pyrovision-host = %{epoch}:%{version}-%{release}
Obsoletes:      pyrovision-host < %{epoch}:0

%description
Pyrovision Host picks what devices see (a whole monitor, or single programs on the device's
own display), shows latency and health, and pairs them.

%package -n pyrovision-engine
Summary:        Pyrovision Engine: sends your PC's screen to your TV or phone
License:        GPL-3.0-only
# udev for the rule, and what the engine loads at run time with dlopen, which rpm's generator
# cannot see (as build-deb.sh), by soname: EGL through libglvnd, avahi's client libraries (mDNS),
# the X11 capture's libraries. Recommends: the Arch package's avahi (the daemon the client talks
# to) and mesa's VA-API (in
# mesa-dri-drivers on Fedora 45) and Vulkan drivers (AMD and Intel encoding). Conflicts: what
# the Arch package conflicts with (another streaming host on the same ports)
Requires:       systemd-udev
Requires:       libglvnd-egl
Requires:       libavahi-client.so.3()(64bit)
Requires:       libavahi-common.so.3()(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libxcb.so.1()(64bit)
Requires:       libxcb-shm.so.0()(64bit)
Requires:       libXfixes.so.3()(64bit)
Requires:       libXrandr.so.2()(64bit)
Recommends:     avahi
Recommends:     mesa-dri-drivers
Recommends:     mesa-vulkan-drivers
# The kwin and portal capture's: PipeWire and the portal on every desktop; the portal's backend,
# and on KDE kscreen-doctor (libkscreen), only on their own desktop (gnome-shell, kwin), so a
# KDE install pulls nothing of GNOME and the reverse
Recommends:     pipewire
Recommends:     xdg-desktop-portal
Recommends:     (xdg-desktop-portal-gnome if gnome-shell)
Recommends:     (xdg-desktop-portal-kde if kwin)
Recommends:     (libkscreen if kwin)
Conflicts:      sunshine
Conflicts:      Sunshine
Conflicts:      vibepollo

%description -n pyrovision-engine
Captures the PC's screen and sound and sends them to your devices (a Vibepollo fork, GPL-3.0),
as the user unit pyrovision-engine.service. Pyrovision Host (the package pyrovision) is its app.

%install
cp -a @STAGE@/pyrovision-engine/. %{buildroot}/
cp -a @STAGE@/pyrovision/. %{buildroot}/
@PREVIOUS@

%post -n pyrovision-engine
@UDEV_RELOAD@

%postun -n pyrovision-engine
if [ "$1" -eq 0 ]; then
@REMOVED_MESSAGE@
fi

%files -f @LISTS@/host.files

%files -n pyrovision-engine -f @LISTS@/engine.files
