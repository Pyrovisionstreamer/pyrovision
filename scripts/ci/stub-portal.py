#!/usr/bin/python3
# A stand-in org.freedesktop.portal.Desktop for the GNOME job (scripts/ci/desktop-capture.sh)
# that never answers, like a portal dialog nobody clicks. ScreenCast and RemoteDesktop's
# CreateSession, SelectSources, SelectDevices and Start return a Request path at once, as the real
# portal does, and never send its Response. Each call is a log line, so the job can show the
# engine reached the portal. Owns the name only on its own session bus (dbus-run-session).
#   stub-portal.py <log file>
# Needs python3-gi (Debian) or python3-gobject (Fedora). Runs until SIGTERM.
import signal
import sys

from gi.repository import Gio, GLib

NAME = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"

XML = """
<node>
  <interface name="org.freedesktop.portal.ScreenCast">
    <method name="CreateSession"><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <method name="SelectSources"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <method name="Start"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <method name="OpenPipeWireRemote"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="h" direction="out"/></method>
    <property name="AvailableSourceTypes" type="u" access="read"/>
    <property name="AvailableCursorModes" type="u" access="read"/>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.RemoteDesktop">
    <method name="CreateSession"><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <method name="SelectDevices"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <method name="Start"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    <property name="AvailableDeviceTypes" type="u" access="read"/>
    <property name="version" type="u" access="read"/>
  </interface>
</node>
"""

# xdg-desktop-portal's values: monitor and window sources (1 | 2), hidden, embedded and
# metadata cursors (1 | 2 | 4), keyboard and pointer (1 | 2); ScreenCast 5, RemoteDesktop 2
PROPS = {
    "org.freedesktop.portal.ScreenCast": {"AvailableSourceTypes": 3, "AvailableCursorModes": 7, "version": 5},
    "org.freedesktop.portal.RemoteDesktop": {"AvailableDeviceTypes": 3, "version": 2},
}

log = open(sys.argv[1], "a", buffering=1)
count = 0


def request_path(sender, options):
    # As the caller computes it: /org/freedesktop/portal/desktop/request/<sender>/<token>
    token = options.get("handle_token") or f"stub{count}"
    return f"{PATH}/request/{sender.lstrip(':').replace('.', '_')}/{token}"


def on_call(conn, sender, path, iface, method, params, invocation):
    global count
    count += 1
    args = params.unpack()
    options = next((a for a in reversed(args) if isinstance(a, dict)), {})
    log.write(f"{iface.rsplit('.', 1)[1]}.{method} from {sender}\n")
    if method == "OpenPipeWireRemote":
        invocation.return_dbus_error("org.freedesktop.portal.Error.NotAllowed", "stub portal: no session was started")
        return
    # The Request object is never exported and never sends Response: the caller waits
    invocation.return_value(GLib.Variant("(o)", (request_path(sender, options),)))


def on_get(conn, sender, path, iface, prop):
    return GLib.Variant("u", PROPS[iface][prop])


def on_bus(conn, name):
    for info in Gio.DBusNodeInfo.new_for_xml(XML).interfaces:
        conn.register_object(PATH, info, on_call, on_get, None)


def on_name(conn, name):
    log.write(f"owns {name}\n")


def on_lost(conn, name):
    log.write(f"lost {name}\n")
    loop.quit()


loop = GLib.MainLoop()
Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE, on_bus, on_name, on_lost)
GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, loop.quit)  # GLibUnix.signal_add on newer PyGObject; this one works on both
loop.run()
