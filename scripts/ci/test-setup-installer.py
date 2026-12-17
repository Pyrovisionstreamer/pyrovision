#!/usr/bin/env python3
"""Tests of engine/packaging/installer/setup-installer.sh, which the owner runs once with sudo.

    scripts/ci/test-setup-installer.py

Runs a copy with its system paths in a temporary folder and a stand-in systemctl. No root, nothing
touched outside that folder: the copy's root check, `-o root` and `-o <user>` (the only parts that
need root) are taken out, and the stand-in's folder goes before /usr/bin in its fixed PATH. The
point: running the script again finishes a run that stopped halfway.
"""

import os
import stat
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
INSTALLER = os.path.join(REPO, "engine", "packaging", "installer")
UNITS = ("pyrovision-engine-install.path", "pyrovision-engine-install.service")
failed = 0


def check(ok, what, detail=""):
    global failed
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}{': ' + detail[-600:] if detail and not ok else ''}")
    failed += 0 if ok else 1


class World:
    def __init__(self, tmp):
        self.root = tmp
        self.src = os.path.join(tmp, "src")
        os.makedirs(self.src)
        for name in ("pyrovision-engine-install", *UNITS):
            with open(os.path.join(INSTALLER, name), "rb") as a, open(os.path.join(self.src, name), "wb") as b:
                b.write(a.read())
        with open(os.path.join(INSTALLER, "setup-installer.sh")) as f:
            text = f.read()
        self.bin = os.path.join(tmp, "bin")
        for old, new in (
                ("export PATH=/usr/bin\n", f"export PATH={self.bin}:/usr/bin\n"),
                ("/usr/local/lib/pyrovision-installer", f"{tmp}/usr-local"),
                ("/var/lib/pyrovision-installer", f"{tmp}/var-lib"),
                ("/etc/systemd/system/", f"{tmp}/etc-systemd/"),
                ("-o root -g root ", ""),
                ('-o "$owner" -g "$(id -gn "$owner")" ', ""),
                ("$EUID -ne 0", "1 -eq 0")):
            assert old in text, old
            text = text.replace(old, new)
        self.script = os.path.join(self.src, "setup-installer.sh")
        with open(self.script, "w") as f:
            f.write(text)
        os.makedirs(f"{tmp}/etc-systemd")
        os.makedirs(self.bin)
        self.calls = os.path.join(tmp, "systemctl-calls")
        self.fail_on = os.path.join(tmp, "systemctl-fails-on")
        stub = os.path.join(self.bin, "systemctl")
        with open(stub, "w") as f:
            f.write(f'#!/bin/bash\necho "$*" >> {self.calls}\n'
                    f'[[ -f {self.fail_on} && "$1" == "$(cat {self.fail_on})" ]] && exit 1\n'
                    '[[ $1 == is-enabled || $1 == is-active ]] && echo stub\nexit 0\n')
        os.chmod(stub, os.stat(stub).st_mode | stat.S_IXUSR)

    def run(self, answer="y\n", owner="someone", path=None, umask=None):
        env = {"PATH": path or "/usr/bin:/bin"}
        if owner:
            env["SUDO_USER"] = owner
        if os.path.exists(self.calls):
            os.unlink(self.calls)
        old = os.umask(umask) if umask is not None else None
        try:
            return subprocess.run(["/usr/bin/bash", self.script], input=answer, capture_output=True, text=True,
                                  env=env)
        finally:
            if old is not None:
                os.umask(old)

    def systemctl(self):
        return open(self.calls).read().splitlines() if os.path.exists(self.calls) else []

    def exists(self, path):
        return os.path.exists(os.path.join(self.root, path))


def main():
    with tempfile.TemporaryDirectory() as tmp:
        w = World(os.path.join(tmp, "a"))
        print("No owner for the inbox")
        r = w.run(owner=None)
        check(r.returncode != 0 and "own account" in r.stderr, "says who it needs", r.stderr)
        check(not w.exists("usr-local") and not w.exists("var-lib") and not os.listdir(f"{w.root}/etc-systemd"),
              "and nothing has been written yet")

        print("Answering no")
        r = w.run(answer="n\n")
        check(r.returncode != 0 and not w.exists("usr-local/pyrovision-engine-install"), "changes nothing", r.stdout)
        check(w.systemctl() == [], "and touches no service", str(w.systemctl()))

        print("A first run")
        r = w.run()
        check(r.returncode == 0, "succeeds", r.stdout + r.stderr)
        check(w.exists("usr-local/pyrovision-engine-install") and w.exists("var-lib/inbox") and w.exists("var-lib/work"),
              "checker, inbox and work folder are there")
        check(all(w.exists(f"etc-systemd/{u}") for u in UNITS), "both units are there")
        check(w.systemctl()[:3] == ["daemon-reload", "enable pyrovision-engine-install.path",
                                    "restart pyrovision-engine-install.path"], "the new units are the ones watching",
              str(w.systemctl()))

        print("Run again, nothing to change")
        r = w.run(answer="")
        check(r.returncode == 0 and "the same" in r.stdout and "Installed /" not in r.stdout, "installs nothing", r.stdout)
        check("restart pyrovision-engine-install.path" in w.systemctl(), "and still makes sure it's watching",
              str(w.systemctl()))

        for step in ("daemon-reload", "enable", "restart"):
            print(f"systemctl fails at {step}, after everything was installed")
            w = World(os.path.join(tmp, f"b-{step}"))
            with open(w.fail_on, "w") as f:
                f.write(step)
            r = w.run()
            check(r.returncode != 0, "the run says so", r.stdout)
            os.unlink(w.fail_on)
            r = w.run(answer="")
            check(r.returncode == 0, "running it again finishes the job", r.stdout + r.stderr)
            check("restart pyrovision-engine-install.path" in w.systemctl(), "with the path unit restarted",
                  str(w.systemctl()))

        print("Stopped halfway through installing")
        w = World(os.path.join(tmp, "c"))
        r = w.run()
        os.unlink(f"{w.root}/etc-systemd/{UNITS[0]}")  # checker in, a unit not
        os.rmdir(f"{w.root}/var-lib/work")
        r = w.run()
        check(r.returncode == 0 and "New unit:" in r.stdout, "it sees the difference and shows it", r.stdout)
        check(w.exists(f"etc-systemd/{UNITS[0]}") and w.exists("var-lib/work"), "and puts it back")

        print("The caller's PATH and umask")
        w = World(os.path.join(tmp, "e"))
        evil = os.path.join(tmp, "evil-bin")
        os.makedirs(evil)
        marker = os.path.join(tmp, "evil-ran")
        tools = ("dirname", "mktemp", "rm", "chmod", "install", "python3", "sha256sum", "cut", "cmp", "diff",
                 "cat", "id", "systemctl")
        for tool in tools:
            fake = os.path.join(evil, tool)
            with open(fake, "w") as f:
                f.write(f"#!/bin/sh\necho {tool} >> {marker}\nexit 0\n")
            os.chmod(fake, 0o755)
        r = w.run(path=f"{evil}:/usr/bin:/bin", umask=0)
        check(r.returncode == 0, "succeeds", r.stdout + r.stderr)
        check(not os.path.exists(marker), "runs none of the caller's PATH",
              open(marker).read() if os.path.exists(marker) else "")
        missing = [t for t in tools if t != "systemctl" and not os.access(f"/usr/bin/{t}", os.X_OK)]
        check(not missing, "every tool it runs is in /usr/bin", " ".join(missing))
        modes = {p: stat.S_IMODE(os.stat(os.path.join(w.root, p)).st_mode)
                 for p in ("usr-local", "usr-local/pyrovision-engine-install", f"etc-systemd/{UNITS[0]}",
                           "var-lib", "var-lib/inbox", "var-lib/work")}
        check(modes == {"usr-local": 0o755, "usr-local/pyrovision-engine-install": 0o755,
                        f"etc-systemd/{UNITS[0]}": 0o644, "var-lib": 0o755, "var-lib/inbox": 0o700,
                        "var-lib/work": 0o700},
              "a caller's umask 000 leaves every mode as the script sets it", str({k: oct(v) for k, v in modes.items()}))
        text = open(os.path.join(INSTALLER, "setup-installer.sh")).read()
        order = [text.find(x) for x in ("set -euo pipefail\n", "\nexport PATH=/usr/bin\n", "\numask 022\n",
                                        "\nhere=$(")]
        check(-1 not in order and order == sorted(order),
              "static: the real script sets PATH and umask before anything else runs")

        print("The checker changed")
        w = World(os.path.join(tmp, "d"))
        w.run()
        with open(f"{w.root}/usr-local/pyrovision-engine-install", "a") as f:
            f.write("# \x1b[2Kan old line\n")
        r = w.run(answer="n\n")
        check("^[[2K" in r.stdout and "\x1b" not in r.stdout, "the diff can't hide anything with terminal codes", r.stdout)
        check(r.returncode != 0, "no means no")

    print("passed" if not failed else f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
