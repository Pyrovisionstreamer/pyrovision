#!/usr/bin/env python3
"""with-xvfb.sh must leave every display that exists alone.

    python3 scripts/ci/test-with-xvfb.py

Runs in mount, network and PID namespaces with its own /tmp, so no fault can reach a real display
and no server outlives the test. Skipped, with a warning, where the system allows none. Without
Xvfb a stand-in takes its place.
"""
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "with-xvfb.sh")
SOCKETS = "/tmp/.X11-unix"
INSIDE = "PV_TEST_WITH_XVFB_PRIVATE_TMP"
ENTER = ["setpriv", "--pdeathsig", "KILL", "unshare", "-Urmnp", "--fork", "--kill-child", "--mount-proc", "sh", "-c",
         f'mount -t tmpfs tmpfs /tmp && mkdir -m 1777 {SOCKETS} && exec "$@"', "sh"]
# As Xvfb does with -displayfd: ignores the lock and replaces the socket file
STAND_IN = f"""#!{sys.executable}
import os, signal, socket, sys, time
n = sys.argv[1].lstrip(":") if sys.argv[1].startswith(":") else "0"
path = "{SOCKETS}/X" + n
if os.path.exists(path):
    os.unlink(path)
s = socket.socket(socket.AF_UNIX)
s.bind(path)
s.listen()
def stop(*_):
    os.unlink(path)
    os._exit(0)
signal.signal(signal.SIGTERM, stop)
os.write(3, (n + "\\n").encode())
time.sleep(60)
"""


class WithXvfb(unittest.TestCase):
    def setUp(self):
        self.assertEqual(os.listdir(SOCKETS), [])  # never against a real display
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.env = {**os.environ, "TMPDIR": tmp.name}
        if not shutil.which("Xvfb"):
            exe = os.path.join(tmp.name, "Xvfb")
            with open(exe, "w", encoding="utf-8") as f:
                f.write(STAND_IN)
            os.chmod(exe, 0o755)
            self.env["PATH"] = tmp.name + os.pathsep + self.env["PATH"]

    def tearDown(self):
        for folder, names in (("/tmp", [n for n in os.listdir("/tmp") if n.startswith(".X") and n.endswith("-lock")]),
                              (SOCKETS, os.listdir(SOCKETS))):
            for name in names:
                os.unlink(os.path.join(folder, name))

    def desktop(self, n):
        """A socket file such as an Xwayland has"""
        s = socket.socket(socket.AF_UNIX)
        self.addCleanup(s.close)
        s.bind(f"{SOCKETS}/X{n}")
        s.listen()
        return os.lstat(f"{SOCKETS}/X{n}").st_ino

    def lock(self, n):
        with open(f"/tmp/.X{n}-lock", "w", encoding="utf-8") as f:
            f.write(f"{os.getpid():10d}\n")

    def run_script(self, *command):
        return subprocess.run([SCRIPT, *command], env=self.env, capture_output=True, text=True, timeout=60)

    def number(self, r):
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return int(re.search(r"^got :(\d+)$", r.stdout, re.M)[1])

    def test_leaves_the_desktop_alone_and_cleans_up(self):
        inode = self.desktop(0)
        n = self.number(self.run_script("sh", "-c", f'echo "got $DISPLAY"; test -S {SOCKETS}/X"${{DISPLAY#:}}"'))
        self.assertGreaterEqual(n, 100)
        self.assertEqual(os.listdir(SOCKETS), ["X0"])
        self.assertEqual(os.lstat(f"{SOCKETS}/X0").st_ino, inode)
        self.assertFalse(os.path.exists(f"/tmp/.X{n}-lock"))

    def test_takes_the_one_free_number(self):
        """Locks, socket files and sockets whose file is gone each make a number taken"""
        inodes = {}
        for n in range(100, 1000):
            if n == 555:
                continue
            if n % 3 == 0:
                self.lock(n)
            else:
                inodes[n] = self.desktop(n)
                if n % 3 == 1:
                    os.unlink(f"{SOCKETS}/X{n}")
                    del inodes[n]
        # 200 tries at 900 numbers miss the free one in 4 of 5 runs
        for _ in range(60):
            r = self.run_script("sh", "-c", 'echo "got $DISPLAY"')
            if r.returncode == 0:
                break
            self.assertIn("no free X display number", r.stdout)
        self.assertEqual(self.number(r), 555)
        self.assertEqual({n: os.lstat(f"{SOCKETS}/X{n}").st_ino for n in inodes}, inodes)
        self.assertEqual(len([n for n in os.listdir("/tmp") if n.endswith("-lock")]), 300 - (555 % 3 == 0))

    def test_tries_again_when_another_job_was_faster(self):
        folder = tempfile.mkdtemp(dir=self.env["TMPDIR"])
        real = shutil.which("Xvfb", path=self.env["PATH"])
        with open(os.path.join(folder, "Xvfb"), "w", encoding="utf-8") as f:
            f.write(f'#!/bin/sh\n[ -e {folder}/once ] || {{ touch {folder}/once; exit 1; }}\nexec {real} "$@"\n')
        os.chmod(os.path.join(folder, "Xvfb"), 0o755)
        self.env["PATH"] = folder + os.pathsep + self.env["PATH"]
        self.number(self.run_script("sh", "-c", 'echo "got $DISPLAY"'))
        self.assertEqual([n for n in os.listdir("/tmp") if n.endswith("-lock")], [])

    def test_a_killed_script_takes_its_server_along(self):
        with subprocess.Popen([SCRIPT, "cat"], env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True) as p:
            self.assertRegex(p.stdout.readline(), "^Xvfb: display :")
            self.assertEqual(len(os.listdir(SOCKETS)), 1)
            p.kill()
        end = time.monotonic() + 5
        while os.listdir(SOCKETS):
            self.assertLess(time.monotonic(), end, "the server still runs")
            time.sleep(0.02)

    def test_passes_the_status_on(self):
        self.assertEqual(self.run_script("sh", "-c", "exit 7").returncode, 7)


if __name__ == "__main__":
    if os.environ.get(INSIDE):
        unittest.main()
    if not shutil.which("unshare") or subprocess.run([*ENTER, "true"], capture_output=True).returncode:
        text = "with-xvfb.sh is NOT TESTED here: the system allows no private namespaces"
        print(f"::warning::{text}")
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
                f.write(f"SKIPPED: {text}\n")
        sys.exit(0)
    os.environ[INSIDE] = "1"
    os.execvp(ENTER[0], [*ENTER, sys.executable, os.path.abspath(__file__), *sys.argv[1:]])
