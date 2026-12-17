#!/usr/bin/env python3
"""Tests of engine/packaging/arch/pyrovision-stream, the engine's session hook (stay awake).

    scripts/ci/test-pyrovision-stream.py

The hook runs against fakes of omarchy, hyprctl, systemctl, systemd-run, busctl and the Host's
`pyrovision` that log their arguments. PATH holds only the fakes and links to the few real
programs the hook needs, so nothing on the machine is called. Checked:
- Hyprland (by HYPRLAND_INSTANCE_SIGNATURE or XDG_CURRENT_DESKTOP): only the Omarchy calls and
  the marker file, unchanged by GNOME and KDE support.
- GNOME and KDE: `start` runs the holder unit bound to the engine's unit, a second `start`
  starts nothing, `stop` stops it and is quiet when nothing runs; with XDG_CURRENT_DESKTOP unset
  the session bus's names pick the desktop; no Host or no known desktop: one line, exit 0,
  nothing started; `stop` with no desktop still stops a running holder; outside a user service
  the holder binds to the packaged engine only while it runs.
No systemd, D-Bus or desktop needed; files go to a temporary folder.
"""

import os
import shutil
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
HOOK = os.path.join(REPO, "engine", "packaging", "arch", "pyrovision-stream")
BASH = shutil.which("bash") or "/bin/bash"
failed = 0

FAKE = r"""#!{bash}
echo "$(basename "$0") $*" >> "$FAKE_LOG"
case "$(basename "$0") $*" in
  "omarchy toggle idle status") cat "$FAKE_DIR/idle-status" 2>/dev/null ;;
  "omarchy system wake") exit "$(cat "$FAKE_DIR/wake-rc" 2>/dev/null || echo 0)" ;;
  "systemctl --user is-active --quiet pyrovision-stay-awake.service") [[ -e $FAKE_DIR/active ]]; exit ;;
  "systemctl --user stop pyrovision-stay-awake.service") rm -f "$FAKE_DIR/active" ;;
  "systemctl --user is-active --quiet pyrovision-engine.service") [[ -e $FAKE_DIR/engine-active ]]; exit ;;
  "systemd-run "*)
    if [[ -e $FAKE_DIR/run-fails ]]; then touch "$FAKE_DIR/active"; exit 1; fi
    if [[ -e $FAKE_DIR/run-fails-once ]]; then rm -f "$FAKE_DIR/run-fails-once"; exit 1; fi
    if [[ -e $FAKE_DIR/run-fails-always ]]; then exit 1; fi
    touch "$FAKE_DIR/active" ;;
  "busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus NameHasOwner s "*)
    if grep -qxF -- "${{@: -1}}" "$FAKE_DIR/owner" 2>/dev/null; then echo 'b true'; else echo 'b false'; fi ;;
esac
exit 0
"""

REAL = ["bash", "cat", "mkdir", "touch", "rm", "timeout", "basename", "grep"]


def check(name, cond, detail=""):
    global failed
    if cond:
        print(f"ok   {name}")
    else:
        failed += 1
        print(f"FAIL {name}{': ' + detail if detail else ''}")


class Box:
    """A fake PATH, a log of the fakes' calls and a home folder."""

    def __init__(self, root, fakes=("omarchy", "hyprctl", "systemctl", "systemd-run", "busctl", "pyrovision", "sleep")):
        self.root = root
        self.bin = os.path.join(root, "bin")
        self.state = os.path.join(root, "state")
        self.home = os.path.join(root, "home")
        for d in (self.bin, self.state, self.home):
            os.makedirs(d, exist_ok=True)
        for f in fakes:
            p = os.path.join(self.bin, f)
            with open(p, "w") as fh:
                fh.write(FAKE.format(bash=BASH))
            os.chmod(p, 0o755)
        for r in REAL:
            src = shutil.which(r)
            dst = os.path.join(self.bin, r)
            if src and not os.path.exists(dst):
                os.symlink(src, dst)
        self.log = os.path.join(root, "calls.log")
        self.cgroup = os.path.join(root, "cgroup")
        with open(self.cgroup, "w") as fh:
            fh.write("0::/user.slice/user-1000.slice/user@1000.service/app.slice/pyrovision-engine.service\n")

    def set(self, name, text=""):
        with open(os.path.join(self.state, name), "w") as fh:
            fh.write(text)

    def has(self, name):
        return os.path.exists(os.path.join(self.state, name))

    def run(self, arg, env=None):
        open(self.log, "w").close()
        e = {
            "PATH": self.bin,
            "HOME": self.home,
            "FAKE_LOG": self.log,
            "FAKE_DIR": self.state,
            "PYROVISION_STREAM_CGROUP_FILE": self.cgroup,
        }
        e.update(env or {})
        p = subprocess.run([BASH, HOOK, arg], env=e, capture_output=True, text=True, timeout=30)
        with open(self.log) as fh:
            calls = [l.rstrip("\n") for l in fh]
        return p.returncode, calls, p.stderr


HOLD = lambda unit, d: (
    f"systemd-run --user --quiet --collect --unit=pyrovision-stay-awake.service "
    + (f"-p BindsTo={unit} -p After={unit} " if unit else "")
    + f"-- BIN/pyrovision stay-awake --desktop {d}"
)


def norm(box, calls):
    return [c.replace(box.bin, "BIN") for c in calls]


def test_hyprland():
    for env in ({"HYPRLAND_INSTANCE_SIGNATURE": "abc", "XDG_CURRENT_DESKTOP": "Hyprland"},
                {"XDG_CURRENT_DESKTOP": "Hyprland"}):
        tag = "signature" if "HYPRLAND_INSTANCE_SIGNATURE" in env else "XDG_CURRENT_DESKTOP"
        with tempfile.TemporaryDirectory() as t:
            b = Box(t)
            b.set("idle-status", '{"enabled":false}')
            rc, calls, err = b.run("start", env)
            marker = os.path.join(b.home, ".local/state/pyrovision/set-stay-awake")
            check(f"hyprland ({tag}) start: Omarchy calls as before", rc == 0 and calls == [
                "omarchy system wake", "omarchy toggle idle status", "omarchy toggle idle stay-awake", "sleep 1",
            ], f"rc={rc} {calls} {err}")
            check(f"hyprland ({tag}) start: marker written", os.path.exists(marker))
            rc, calls, err = b.run("stop", env)
            check(f"hyprland ({tag}) stop: allow-idle and the marker gone",
                  rc == 0 and calls == ["omarchy toggle idle allow-idle"] and not os.path.exists(marker),
                  f"rc={rc} {calls} {err}")
            # Stay Awake already on: start leaves it, stop doesn't turn it off
            b.set("idle-status", '{"enabled":true}')
            rc, calls, _ = b.run("start", env)
            check(f"hyprland ({tag}) start with Stay Awake on: no toggle",
                  calls == ["omarchy system wake", "omarchy toggle idle status", "sleep 1"], f"{calls}")
            rc, calls, _ = b.run("stop", env)
            check(f"hyprland ({tag}) stop with Stay Awake on: nothing", rc == 0 and calls == [], f"{calls}")
            # No omarchy wake: hyprctl's dpms
            b.set("wake-rc", "1")
            rc, calls, _ = b.run("start", env)
            check(f"hyprland ({tag}) start: hyprctl wakes when omarchy can't",
                  calls[:2] == ["omarchy system wake", 'hyprctl dispatch hl.dsp.dpms({ action = "enable" })'],
                  f"{calls}")


def test_session(d, env):
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        rc, calls, err = b.run("start", env)
        want = ["systemctl --user is-active --quiet pyrovision-stay-awake.service",
                HOLD("pyrovision-engine.service", d), "sleep 1"]
        check(f"{d} ({sorted(env)}) start: holder unit bound to the engine",
              rc == 0 and norm(b, calls) == want, f"rc={rc} {norm(b, calls)} {err}")
        check(f"{d} start: no Omarchy call", not any(c.startswith(("omarchy", "hyprctl")) for c in calls))
        rc, calls, err = b.run("start", env)
        check(f"{d} second start: no error, nothing new started",
              rc == 0 and calls == ["systemctl --user is-active --quiet pyrovision-stay-awake.service"],
              f"rc={rc} {calls} {err}")
        rc, calls, err = b.run("stop", env)
        check(f"{d} stop: holder stopped", rc == 0 and calls[-1] == "systemctl --user stop pyrovision-stay-awake.service"
              and not b.has("active"), f"rc={rc} {calls} {err}")
        rc, calls, err = b.run("stop", env)
        check(f"{d} stop with nothing running: no error, no stop", rc == 0 and calls == [
            "systemctl --user is-active --quiet pyrovision-stay-awake.service"], f"rc={rc} {calls} {err}")


def test_fallbacks():
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        b.set("owner", "org.kde.Solid.PowerManagement")
        rc, calls, err = b.run("start", {})
        check("no XDG_CURRENT_DESKTOP, KDE's name owned: kde holder",
              rc == 0 and HOLD("pyrovision-engine.service", "kde") in norm(b, calls), f"{norm(b, calls)} {err}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        b.set("owner", "org.gnome.SessionManager")
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": ""})
        check("empty XDG_CURRENT_DESKTOP, GNOME's name owned: gnome holder",
              rc == 0 and HOLD("pyrovision-engine.service", "gnome") in norm(b, calls), f"{norm(b, calls)} {err}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t, fakes=("systemctl", "systemd-run", "busctl", "pyrovision", "sleep"))
        rc, calls, err = b.run("start", {})
        check("no desktop found, no Omarchy or Hyprland: one line, exit 0, nothing started",
              rc == 0 and not any(c.startswith(("systemd-run", "systemctl")) for c in calls)
              and len(err.strip().splitlines()) == 1, f"rc={rc} {calls} {err!r}")
        rc, calls, err = b.run("stop", {"XDG_CURRENT_DESKTOP": "XFCE"})
        check("XFCE stop, no Omarchy, no holder running: one line, exit 0, only the holder's state read",
              rc == 0 and len(err.strip().splitlines()) == 1
              and calls == ["systemctl --user is-active --quiet pyrovision-stay-awake.service"],
              f"rc={rc} {calls} {err!r}")
        # Holder started while the bus answered; at stop it doesn't (desktop "other")
        b.set("active")
        rc, calls, err = b.run("stop", {})
        check("stop that finds no desktop: the running holder is stopped all the same",
              rc == 0 and not b.has("active")
              and "systemctl --user stop pyrovision-stay-awake.service" in calls, f"rc={rc} {calls} {err!r}")
        b.set("owner", "org.gnome.SessionManager\norg.kde.Solid.PowerManagement\n")
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "XFCE"})
        check("XFCE start, GNOME's and KDE's names both owned: other (no bus lookup, nothing started)",
              rc == 0 and "XDG_CURRENT_DESKTOP=XFCE" in err and len(err.strip().splitlines()) == 1
              and not any(c.startswith(("systemd-run", "systemctl", "busctl")) for c in calls),
              f"rc={rc} {calls} {err!r}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t, fakes=("omarchy", "hyprctl", "systemctl", "systemd-run", "busctl", "sleep"))
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "GNOME"})
        check("GNOME without the Host: one line, exit 0, nothing started",
              rc == 0 and not any(c.startswith("systemd-run") for c in calls) and "not installed" in err,
              f"rc={rc} {calls} {err!r}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        b.set("run-fails")
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "KDE"})
        check("KDE: a start that loses the race to another start: exit 0", rc == 0, f"rc={rc} {calls} {err!r}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        b.set("run-fails-once")
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "KDE"})
        isact = "systemctl --user is-active --quiet pyrovision-stay-awake.service"
        hold = HOLD("pyrovision-engine.service", "kde")
        check("KDE: a start while the last holder is still stopping: waits for the stop, starts once more",
              rc == 0 and b.has("active") and norm(b, calls) == [
                  isact, hold, isact, "systemctl --user stop pyrovision-stay-awake.service", hold, "sleep 1"],
              f"rc={rc} {norm(b, calls)} {err!r}")
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        b.set("run-fails-always")
        rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "KDE"})
        check("KDE: the holder cannot start, also the second time: exit 1, one line",
              rc == 1 and "could not start" in err and len(err.strip().splitlines()) == 1
              and sum(c.startswith("systemd-run") for c in calls) == 2, f"rc={rc} {calls} {err!r}")


def test_engine_unit():
    # (cgroup, packaged engine active, unit the holder binds to ("" = not bound))
    outside = [
        "0::/user.slice/user-1000.slice/session-2.scope\n",
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-foot-1.scope\n",
        "0::/\n",
        "12:pids:/x.service\n0::/user.slice/user-1000.slice/user@1000.service/init.scope\n",
    ]
    cases = [("0::/user.slice/user-1000.slice/user@1000.service/app.slice/pv-test-4.service\n", False,
              "pv-test-4.service")]
    cases += [(text, True, "pyrovision-engine.service") for text in outside]
    # BindsTo= implies Requires=: bound to the stopped packaged unit, the holder would start it
    cases += [(text, False, "") for text in outside]
    for text, engine_active, unit in cases:
        with tempfile.TemporaryDirectory() as t:
            b = Box(t)
            with open(b.cgroup, "w") as fh:
                fh.write(text)
            if engine_active:
                b.set("engine-active")
            rc, calls, err = b.run("start", {"XDG_CURRENT_DESKTOP": "KDE"})
            got = norm(b, calls)
            check(f"engine unit from cgroup {text.strip()!r}, packaged engine "
                  f"{'active' if engine_active else 'stopped'}: {unit or 'not bound'}",
                  rc == 0 and HOLD(unit, "kde") in got
                  and sum(c.startswith("systemd-run") for c in got) == 1
                  and (unit or not any("BindsTo" in c for c in got)), f"{got} {err}")


def test_usage():
    with tempfile.TemporaryDirectory() as t:
        b = Box(t)
        rc, calls, err = b.run("bogus", {"XDG_CURRENT_DESKTOP": "GNOME"})
        check("usage error: exit 1, no calls", rc == 1 and calls == [] and "Usage" in err, f"rc={rc} {calls}")


def main():
    test_hyprland()
    test_session("gnome", {"XDG_CURRENT_DESKTOP": "GNOME"})
    test_session("gnome", {"XDG_CURRENT_DESKTOP": "ubuntu:GNOME"})
    test_session("kde", {"XDG_CURRENT_DESKTOP": "KDE"})
    test_fallbacks()
    test_engine_unit()
    test_usage()
    print("FAILED" if failed else "all passed", f"({failed} failed)" if failed else "")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
