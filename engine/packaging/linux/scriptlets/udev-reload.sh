# Engine package install/upgrade scriptlet (deb postinst configure, rpm post), Arch's
# do_udev_reload (engine/packaging/arch/pyrovision.install): load the udev rule and kernel
# modules for virtual input. No percent sign in this file: rpm would read it as a macro. It
# prints nothing and never fails the install: a container or chroot has no udev to reload,
# and the rule applies at next boot.
if command -v udevadm > /dev/null 2>&1 && [ -d /run/udev ]; then
  udevadm control --reload-rules || true
  udevadm trigger --property-match=DEVNAME=/dev/uinput || true
  udevadm trigger --property-match=DEVNAME=/dev/uhid || true
  udevadm trigger --subsystem-match=hidraw || true
  udevadm trigger --subsystem-match=input || true
fi
if command -v modprobe > /dev/null 2>&1; then
  modprobe uinput > /dev/null 2>&1 || true
  modprobe uhid > /dev/null 2>&1 || true
fi
