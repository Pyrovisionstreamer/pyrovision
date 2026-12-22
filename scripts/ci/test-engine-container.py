#!/usr/bin/env python3
"""Tests of engine/packaging/container's scripts (the engine's container image, a prototype).

    scripts/ci/test-engine-container.py [PACKAGE]

install-engine.sh must put the engine, and nothing of the Host, into the image, and leave
the Host's dependencies out. Checked on a made-up package that has both programs, and, given
PACKAGE (a real pyrovision-*.pkg.tar.zst, engine.yml's), on that too. Then pyrovision-container's
`pin`: what it refuses, and that the key reaches curl on stdin, not its command line (a stand-in
curl). The Containerfile's targets: the default one is the engine alone, `test-x` adds the test
desktop. `run` with stand-in engine and Host programs: the Host starts only when it is an
executable file (a folder there is said and skipped), the engine's exit ends the container with
its code, a Host that exits starts again after a growing delay while the engine runs on, TERM
reaches both and the container waits for both, the engine port applies at every start.
PYROVISION_SCREEN from a stand-in xrandr: set only when one active output fills the screen, its
rate only when plain, a given value wins, never a failed start. `status` never prints the key; `pair` reaches the Host with its socket. `status`
and `pin` as `docker exec` runs them (the image's ENV and USER), with keys of the engine's
alphabet (patch 0059) in a 0600 control file. The
files a tester may get carry no private address and no home folder. Needs bsdtar and jq; no root,
no container tool, nothing outside a temporary folder.
"""

import fnmatch
import glob
import importlib.util
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
CONTAINER = os.path.join(REPO, "engine", "packaging", "container")
INSTALL = os.path.join(CONTAINER, "install-engine.sh")
ENTRY = os.path.join(CONTAINER, "pyrovision-container")
CONTAINERFILE = os.path.join(CONTAINER, "Containerfile")
# The owner's sitting script (its file name names a home machine, so no published file does):
# the one sitting-*.sh of the container folder; None in the public tree, which leaves it out
SITTINGS = sorted(glob.glob(os.path.join(CONTAINER, "sitting-*.sh")))
SITTING = SITTINGS[0] if len(SITTINGS) == 1 else None
TEST_X_ONLY = ("xorg-server-xvfb", "xorg-xauth", "ffmpeg", "pulseaudio", "vulkan-tools")
HOST_PATHS = ("usr/bin/pyrovision", "usr/bin/pyrovision-host", "usr/share/licenses/pyrovision/app",
              "usr/share/applications/pyrovision.desktop")
HOST_DEPS = {"webkit2gtk-4.1", "libsoup3", "libayatana-appindicator"}
# The engine's key: 48 characters of crypto::rand_alphabet's default alphabet (patch 0059 calls
# `crypto::rand_alphabet(48)`; src/crypto.h of the pinned commit). Sitting A (2026-11-23) found
# `status` refusing such keys: the entrypoint allowed none of `!%&()`.
KEY_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!%&()=-"
# A key as the engine writes it, with every character outside letters and digits
ENGINE_KEY = ("!%&()=-" + KEY_ALPHABET * 2)[:48]
failed = 0


def check(ok, what, detail=""):
    global failed
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}{': ' + detail[-600:] if detail and not ok else ''}")
    failed += 0 if ok else 1


def write(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, mode)


def fake_package(tmp):
    """A package with the engine, the Host and the private-repo package's dependency list."""
    tree = os.path.join(tmp, "tree")
    write(os.path.join(tree, ".PKGINFO"), "pkgname = pyrovision\n" + "".join(
        f"depend = {d}\n" for d in ("avahi", "libssl.so=3-64", "gtk3", "vulkan-icd-loader", "coreutils",
                                    "cairo", "glibc", "webkit2gtk-4.1", "libsoup3", "libayatana-appindicator")))
    write(os.path.join(tree, "usr/bin/pyrovision-engine"), "#!/bin/sh\n", 0o755)
    write(os.path.join(tree, "usr/share/pyrovision/engine.conf"), "capture = wlr\n")
    write(os.path.join(tree, "usr/share/pyrovision/shaders/a.spv"), "x")
    write(os.path.join(tree, "usr/share/pyrovision/pyrovision-stream"), "#!/bin/sh\n", 0o755)
    write(os.path.join(tree, "usr/share/pyrovision/installer/setup-installer.sh"), "#!/bin/sh\n", 0o755)
    write(os.path.join(tree, "usr/share/licenses/pyrovision/engine/LICENSE"), "GPL-3.0\n")
    write(os.path.join(tree, "usr/bin/pyrovision"), "closed\n", 0o755)
    os.symlink("pyrovision", os.path.join(tree, "usr/bin/pyrovision-host"))
    write(os.path.join(tree, "usr/share/licenses/pyrovision/app/LICENSE"), "GPL-3.0-only\n")
    write(os.path.join(tree, "usr/share/applications/pyrovision.desktop"), "[Desktop Entry]\n")
    pkg = os.path.join(tmp, "pyrovision-2:0.0.0-1-x86_64.pkg.tar")
    subprocess.run(["bsdtar", "-cf", pkg, "-C", tree, ".PKGINFO", "usr"], check=True)
    return pkg


def install(pkg, root):
    return subprocess.run(["bash", INSTALL, pkg, "--root", root, "--no-deps"], capture_output=True, text=True)


def check_install(pkg, root, label):
    r = install(pkg, root)
    check(r.returncode == 0, f"{label}: install-engine.sh extracts the engine", r.stderr)
    if r.returncode:
        return
    check(os.access(os.path.join(root, "usr/bin/pyrovision-engine"), os.X_OK), f"{label}: the engine is there")
    check(os.path.isfile(os.path.join(root, "usr/share/licenses/pyrovision/engine/LICENSE")),
          f"{label}: the engine's licence is there")
    leaked = [p for p in HOST_PATHS if os.path.lexists(os.path.join(root, p))]
    check(not leaked, f"{label}: nothing of the Host", ", ".join(leaked))
    for p in ("usr/share/pyrovision/installer", "usr/share/pyrovision/pyrovision-stream"):
        check(not os.path.lexists(os.path.join(root, p)), f"{label}: no {p}")
    deps = set(r.stdout.split())
    check(not deps & HOST_DEPS, f"{label}: no Host-only dependency", ", ".join(sorted(deps & HOST_DEPS)))
    check("vulkan-icd-loader" in deps and any(d.startswith("libssl.so") for d in deps),
          f"{label}: the engine's dependencies stay",
          " ".join(sorted(deps)))


def test_install(tmp, real):
    pkg = fake_package(tmp)
    check_install(pkg, os.path.join(tmp, "root"), "made-up package")
    # A package without the engine is refused
    empty = os.path.join(tmp, "empty")
    write(os.path.join(empty, ".PKGINFO"), "depend = avahi\n")
    write(os.path.join(empty, "usr/bin/pyrovision"), "closed\n", 0o755)
    bad = os.path.join(tmp, "bad.pkg.tar")
    subprocess.run(["bsdtar", "-cf", bad, "-C", empty, ".PKGINFO", "usr"], check=True)
    r = install(bad, os.path.join(tmp, "root-bad"))
    check(r.returncode != 0, "a package without the engine is refused")
    if real:
        check_install(real, os.path.join(tmp, "root-real"), os.path.basename(real))


def test_pin(tmp):
    conf = os.path.join(tmp, "config")
    engine = os.path.join(conf, "pyrovision/engine")
    os.makedirs(engine)
    bindir = os.path.join(tmp, "bin")
    log = os.path.join(tmp, "curl.log")
    # Records its arguments and its stdin (the --config lines), one file each
    write(os.path.join(bindir, "curl"),
          f'#!/bin/bash\nprintf "%s\\n" "$@" > "{log}.args"\ncat > "{log}.stdin"\necho \'{{"status":true}}\'\n', 0o755)
    env = dict(os.environ, CONFIGURATION_DIRECTORY=conf, PATH=bindir + os.pathsep + os.environ["PATH"])

    def pin(*args):
        return subprocess.run(["bash", ENTRY, "pin", *args], env=env, capture_output=True, text=True)

    r = pin("1234")
    check(r.returncode == 1 and "is the engine running" in r.stderr, "pin without the engine's control file", r.stderr)
    key = ENGINE_KEY
    write(os.path.join(engine, "pyrovision-control.json"), json.dumps({"key": key, "port": 48990}), 0o600)
    for bad in (("12345",), ("12a4",), ("1234", 'Shield"}, "x": "'), ("1234", "x" * 65)):
        r = pin(*bad)
        check(r.returncode == 2, f"pin refuses {bad!r}", r.stderr)
    r = pin("0421", "Living room Shield")
    check(r.returncode == 0, "pin with a PIN and a name", r.stderr)
    with open(log + ".args") as f:
        args = f.read()
    with open(log + ".stdin") as f:
        stdin = f.read()
    check(key not in args, "the key is not on curl's command line")
    check(f'header = "Authorization: Bearer {key}"\n' == stdin, "the engine's key reaches curl on stdin, as it is")
    check("https://127.0.0.1:48990/api/pin" in args, "pin asks the engine's loopback API", args)
    body = args.splitlines()[args.splitlines().index("--data") + 1]
    check(json.loads(body) == {"pin": "0421", "name": "Living room Shield"}, "pin sends the PIN and the name", body)
    with open(os.path.join(engine, "pyrovision-control.json"), "w") as f:
        json.dump({"key": "a key; with spaces", "port": 48990}, f)
    r = pin("1234")
    check(r.returncode == 1 and "no usable key" in r.stderr, "pin refuses a key it couldn't pass safely", r.stderr)


def stages():
    """The Containerfile's stages: [(FROM line, [instruction lines])], continuation lines joined."""
    with open(CONTAINERFILE) as f:
        text = re.sub(r"\\\n", " ", f.read())
    out = []
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.upper().startswith("FROM "):
            out.append((line, []))
        elif out:
            out[-1][1].append(line)
    return out


def test_containerfile():
    st = stages()
    names = [f.split()[-1] if " AS " in f.upper() else None for f, _ in st]
    check(len(st) == 4 and names[:3] == ["engine", "pvclient", "test-x"],
          "stages: engine, pvclient, test-x, then the default", " | ".join(f for f, _ in st))
    if len(st) < 4:
        return
    check(st[1][0].split()[1] == "${BASE}", "pvclient builds on the base image, not the engine", st[1][0])
    st = [st[0], st[2], st[1], st[3]]  # engine, test-x, pvclient, default: the checks below by index
    check(st[1][0].split()[1] == "engine", "test-x builds on the engine stage", st[1][0])
    check(st[-1][0] == "FROM engine" and not st[-1][1], "a build without --target gives the engine stage",
          st[-1][0])
    engine_text = " ".join(st[0][1])
    leaked = [p for p in TEST_X_ONLY if re.search(rf"(^|\s){re.escape(p)}(\s|;|$)", engine_text)]
    check(not leaked, "the engine stage installs none of test-x's packages", ", ".join(leaked))
    check(re.search(r"pacman -Syyuu --noconfirm --needed jq xorg-xrandr(\s|;)", engine_text) is not None,
          "the engine stage installs xrandr (the entrypoint reads the screen's size with it)", engine_text)
    testx_text = " ".join(st[1][1])
    missing = [p for p in TEST_X_ONLY if p not in testx_text]
    check(not missing, "test-x installs Xvfb, xauth, ffmpeg, PulseAudio and vulkan-tools", ", ".join(missing))
    check('ENTRYPOINT ["/usr/bin/pyrovision-test-x"]' in st[1][1], "test-x's entrypoint is pyrovision-test-x")
    copies = [l for _, lines in st for l in lines if l.upper().startswith(("COPY", "ADD"))]
    check(not any("pkg" in l or "package" in l for l in copies), "no stage copies the package in", "; ".join(copies))
    check(any("--mount=type=bind,from=package" in l for l in st[0][1]), "the package comes in as a bind mount")
    pv = " ".join(st[2][1])
    check("from=loopback" in pv and "from=mcc" in pv and "-DPVCLIENT_MCC=/src/mcc" in pv,
          "pvclient is built from the loopback and mcc contexts (the TV's moonlight-common-c)", pv)
    check("COPY --from=pvclient /out/pvclient /opt/pv-loopback/work/loopback/build-pyro/pvclient" in st[1][1]
          and any(l.startswith("COPY --chmod=755 pyrovision-test-stream ") for l in st[1][1]),
          "test-x carries pvclient where test-loopback.sh finds it, and pyrovision-test-stream")
    check(all(f"COPY --from=loopback loopback/{n} /opt/pv-loopback/scripts/loopback/{n}" in st[1][1]
              for n in ("pv_launch.py", "pv_urls.py")),
          "test-x carries pv_launch.py and the pv_urls.py it imports")
    check(not any("pvclient" in l or "loopback" in l for l in st[0][1]), "the engine stage has no pvclient")
    with open(CONTAINERFILE) as f:
        cf = f.read()
    with open(os.path.join(REPO, "ci", "engine-image", "ubuntu-stack.yaml")) as f:
        ci = f.read()
    base = re.search(r"(?m)^ARG BASE=docker\.io/library/(\S+)$", cf)
    day = re.search(r"(?m)^ARG ARCH_ARCHIVE=(\S+)$", cf)
    check(base is not None and day is not None and f"FROM {base.group(1)}\n" in ci
          and f"archive.archlinux.org/repos/{day.group(1)}/" in ci,
          "the base image and the Arch Archive day are the CI image's (the package's build)",
          (base.group(0) if base else "no ARG BASE") + " " + (day.group(0) if day else "no ARG ARCH_ARCHIVE"))
    syu = re.findall(r"pacman -Sy\S* ", cf)
    check(cf.count("archive.archlinux.org/repos/${ARCH_ARCHIVE}/") == 2 and len(syu) == 5,
          "both stages FROM the base read the Archive before any pacman -Sy", " ".join(syu))
    runs = [l for _, lines in stages() for l in lines if "pacman -Sy" in l]
    bare = [m for l in runs for m in re.findall(r"(?:^|;)\s*(pacman -Sy\S*)", l)]
    check(len(runs) == 3 and not bare and all("retry() {" in l for l in runs),
          "every pacman -Sy is retried once (the Archive can be slow)", " ".join(bare) or str(len(runs)))
    with open(os.path.join(CONTAINER, "engine.conf")) as f:
        conf = f.read()
    check(re.search(r"(?m)^capture = x11$", conf) is not None, "engine.conf sets capture = x11 (patch 0197 needs it)")


def stub(path, name, log, on_term, exit_code="0", run_for="30", term_delay="0"):
    """A stand-in program: records its arguments, environment and TERM in log.<name>, then runs
    for run_for seconds and exits with exit_code, or with on_term term_delay seconds after a TERM."""
    write(path, f"""#!/bin/bash
trap 'echo term >> "{log}.{name}"; t=$((SECONDS + {term_delay})); while ((SECONDS < t)); do read -rt 0.1 <> <(:) || true; done; exit {on_term}' TERM
{{ echo "start $$"; printf 'arg %s\\n' "$@"; env | grep -E '^(PYROVISION_|XDG_STATE_HOME=)' | sed 's/^/env /'; }} >> "{log}.{name}"
end=$((SECONDS + {run_for}))
while ((SECONDS < end)); do read -rt 0.1 <> <(:) || true; done
exit {exit_code}
""", 0o755)


def read(path):
    try:
        with open(path) as f:
            return f.read()
    except FileNotFoundError:
        return ""


def test_run(tmp):
    base = os.path.join(tmp, "run")
    conf = os.path.join(base, "config")
    log = os.path.join(base, "log")
    engine, host = os.path.join(base, "bin", "engine"), os.path.join(base, "bin", "headless")
    default = os.path.join(base, "default.conf")
    write(default, "capture = x11\n")
    env = dict(os.environ, CONFIGURATION_DIRECTORY=conf, DISPLAY="", PYROVISION_ENGINE_BIN=engine,
               PYROVISION_HEADLESS_BIN=host, PYROVISION_DEFAULT_CONF=default)
    env.pop("PYROVISION_ENGINE_PORT", None)

    def reset():
        for name in ("engine", "host"):
            if os.path.exists(f"{log}.{name}"):
                os.unlink(f"{log}.{name}")

    def run(extra=None, timeout=30):
        return subprocess.run(["bash", ENTRY, "run"], env=dict(env, **(extra or {})), capture_output=True,
                              text=True, timeout=timeout)

    # No Host: the engine alone (exec), with the port on its command line, the config copied once
    reset()
    stub(engine, "engine", log, on_term=143, exit_code=7, run_for=0)
    r = run({"PYROVISION_ENGINE_PORT": "48989"})
    check(r.returncode == 7, "without the Host: the engine's exit code", r.stderr)
    check(not read(log + ".host"), "without the Host: no Host started")
    check("arg port=48989" in read(log + ".engine"), "the port reaches the engine on the first start",
          read(log + ".engine"))
    conf_file = os.path.join(conf, "pyrovision/engine/engine.conf")
    check(read(conf_file) == "capture = x11\n", "the default config is copied in, unchanged", read(conf_file))
    # The second start, with the engine.conf of the first still there (the config volume)
    write(conf_file, "capture = x11\n# kept\n")
    reset()
    r = run({"PYROVISION_ENGINE_PORT": "48989"})
    check("arg port=48989" in read(log + ".engine"), "the port reaches the engine on a second start",
          read(log + ".engine"))
    check(read(conf_file) == "capture = x11\n# kept\n", "an existing engine.conf is left alone")
    reset()
    r = run()
    check(r.returncode == 7 and "arg port=" not in read(log + ".engine"),
          "without PYROVISION_ENGINE_PORT: the engine's own ports", read(log + ".engine"))
    for bad in ("80", "4898x", "70000", "-1"):
        r = run({"PYROVISION_ENGINE_PORT": bad})
        check(r.returncode == 2, f"PYROVISION_ENGINE_PORT={bad} is refused", r.stderr)

    # A Host that is there but not executable is not started, and the log says so once
    write(host, "#!/bin/bash\nexit 0\n", 0o644)
    reset()
    r = run()
    check(r.returncode == 7 and not read(log + ".host") and r.stdout.count("is not an executable file") == 1,
          "a Host that isn't executable is not started, said in one line", r.stdout + r.stderr)
    # A folder at the Host's path (Docker makes one for a missing -v source): the engine alone
    os.unlink(host)
    os.makedirs(host)
    reset()
    r = run()
    check(r.returncode == 7 and "arg port=" not in read(log + ".engine") and "start" in read(log + ".engine")
          and r.stdout.count("is a folder, not the Host program") == 1,
          "a folder at the Host's path: one line, the engine runs alone", r.stdout + r.stderr)
    os.rmdir(host)

    # With the Host: both run; the engine stops first, so the container ends with its code and
    # the Host gets TERM
    stub(engine, "engine", log, on_term=143, exit_code=7, run_for=2)
    stub(host, "host", log, on_term=0)
    reset()
    r = run({"PYROVISION_ENGINE_PORT": "48989"})
    h, e = read(log + ".host"), read(log + ".engine")
    check(r.returncode == 7, "with the Host: the engine stops first, its code ends the container",
          f"{r.returncode} {r.stdout} {r.stderr}")
    check("arg serve" in h and "term" in h, "the Host ran `serve` and got TERM", h)
    check("arg port=48989" in e, "with the Host: the port reaches the engine", e)
    host_dir = os.path.join(conf, "pyrovision/host")
    want = {"PYROVISION_CONFIG": f"{host_dir}/host.json", "XDG_STATE_HOME": f"{host_dir}/state",
            "PYROVISION_HOST_SOCKET": f"{host_dir}/run/host.sock",
            "PYROVISION_ENGINE_CONTROL": os.path.join(conf, "pyrovision/engine/pyrovision-control.json")}
    check(all(f"env {k}={v}" in h for k, v in want.items()), "the Host gets its config, state, socket and control file",
          h)
    mode = os.stat(os.path.join(host_dir, "run")).st_mode & 0o777
    check(mode == 0o700, "the Host's socket folder is 0700", oct(mode))
    # The Host stops: the engine runs on (no TERM), the Host starts again 1 s, then 2 s later;
    # the engine's exit (code 7, after 5-6 s) ends the container
    stub(engine, "engine", log, on_term=0, exit_code=7, run_for=6)
    stub(host, "host", log, on_term=143, exit_code=5, run_for=0)
    reset()
    r = run()
    h, e = read(log + ".host"), read(log + ".engine")
    check(r.returncode == 7 and "term" not in e, "the Host stops: the engine runs on, its exit ends the container",
          f"{r.returncode} {e} {r.stdout} {r.stderr}")
    check(h.count("start ") >= 3 and "the Host stopped (exit 5)" in r.stdout
          and "starts again in 1 s" in r.stdout and "starts again in 2 s" in r.stdout,
          "the Host starts again, after a delay that grows", f"{h.count('start ')} starts; {r.stdout}")
    # A Host that stayed up PYROVISION_HOST_STEADY seconds starts again after the first delay
    stub(host, "host", log, on_term=143, exit_code=5, run_for=2)
    stub(engine, "engine", log, on_term=0, exit_code=7, run_for=7)
    reset()
    r = run({"PYROVISION_HOST_STEADY": "1"})
    check(r.returncode == 7 and r.stdout.count("starts again in 1 s") >= 2 and "starts again in 2 s" not in r.stdout,
          "a Host that stayed up a while starts again after the first delay", r.stdout + r.stderr)
    # The delay stops at its cap
    stub(host, "host", log, on_term=143, exit_code=5, run_for=0)
    stub(engine, "engine", log, on_term=0, exit_code=7, run_for=5)
    reset()
    r = run({"PYROVISION_HOST_RETRY_MAX": "1"})
    check(r.returncode == 7 and r.stdout.count("starts again in 1 s") >= 3 and "starts again in 2 s" not in r.stdout,
          "the delay stops at its cap", r.stdout + r.stderr)
    # The engine stops while the Host waits for its next start: the container ends at once
    stub(engine, "engine", log, on_term=0, exit_code=7, run_for=2)
    reset()
    t0 = time.monotonic()
    r = run({"PYROVISION_HOST_RETRY": "30"})
    took = time.monotonic() - t0
    check(r.returncode == 7 and took < 10 and read(log + ".host").count("start ") == 1,
          "the engine stops during the Host's delay: the container ends at once", f"{took:.1f} s {r.stdout}")

    def stop_with_term(extra, ready, settle=0.0):
        p = subprocess.Popen(["bash", ENTRY, "run"], env=dict(env, **extra), stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True)
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and not ready():
            time.sleep(0.05)
        time.sleep(settle)
        t0 = time.monotonic()
        p.send_signal(signal.SIGTERM)
        try:
            out, err = p.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            p.kill()
            out, err = p.communicate()
        return p.returncode, out + err, time.monotonic() - t0

    # TERM to the container reaches both at once; it waits for both, and the engine's code (42)
    # ends the container. The Host stops at once and is not started again.
    stub(engine, "engine", log, on_term=42, term_delay=2)
    stub(host, "host", log, on_term=43)
    reset()
    rc, out, took = stop_with_term({}, lambda: read(log + ".engine") and read(log + ".host"))
    h, e = read(log + ".host"), read(log + ".engine")
    check("term" in e and "term" in h, "TERM reaches the engine and the Host", e + h + out)
    check(rc == 42 and h.count("start ") == 1 and "starts again" not in out,
          "after TERM: the engine's exit code, after both stopped; no new Host", f"{rc} {out}")
    check(took >= 1.5, "after TERM: the container waits for the engine to stop", f"{took:.1f} s")
    # TERM while the Host waits for its next start: no new Host, the engine's code
    stub(engine, "engine", log, on_term=42)
    stub(host, "host", log, on_term=0, exit_code=5, run_for=0)
    reset()
    # The Host exits right after its log line; 1 s later it waits out its 30 s delay
    rc, out, took = stop_with_term({"PYROVISION_HOST_RETRY": "30"},
                                   lambda: read(log + ".engine") and read(log + ".host"), settle=1.0)
    check(rc == 42 and read(log + ".host").count("start ") == 1 and "starts again in 30 s" in out and took < 10,
          "TERM during the Host's delay: the engine's code at once, no new Host", f"{rc} {took:.1f} s {out}")


def x_answer(c):
    """An X stand-in's answer to one connection: read what the client sent, then close, as a real
    X server reads the setup bytes first. Closing at once makes curl report exit 7 (could not
    connect) on a connection that was taken, when the machine is busy: the test then fails
    with nothing wrong (review d4: 2 of 16 runs side by side; none with the read)."""
    try:
        c.settimeout(2)
        c.recv(64)
    except OSError:
        pass
    c.close()


def test_x_wait(tmp):
    """`run` waits for an X server that takes a connection, not for a socket file: an old X55
    file left by an unclean shutdown must not let the engine start before X is up."""
    base = os.path.join(tmp, "xw")
    xdir = os.path.join(base, "x")
    os.makedirs(xdir)
    engine, log = os.path.join(base, "engine"), os.path.join(base, "log")
    default = os.path.join(base, "default.conf")
    write(default, "capture = x11\n")
    stub(engine, "engine", log, on_term=143, exit_code=0, run_for=0)
    env = dict(os.environ, CONFIGURATION_DIRECTORY=os.path.join(base, "config"), DISPLAY=":55",
               PYROVISION_ENGINE_BIN=engine, PYROVISION_HEADLESS_BIN=os.path.join(base, "none"),
               PYROVISION_DEFAULT_CONF=default, PYROVISION_X_DIR=xdir, PYROVISION_X_WAIT="2")
    env.pop("PYROVISION_ENGINE_PORT", None)
    path = os.path.join(xdir, "X55")

    def run():
        return subprocess.run(["bash", ENTRY, "run"], env=env, capture_output=True, text=True, timeout=30)

    # A stale socket: the file is there, nothing listens
    stale = socket.socket(socket.AF_UNIX)
    stale.bind(path)
    stale.close()
    r = run()
    check(r.returncode == 0 and "waiting for the X server" in r.stdout
          and "no X server on" in r.stderr and "start" in read(log + ".engine"),
          "a stale X socket: run waits, then starts the engine anyway", r.stdout + r.stderr)
    os.unlink(path)
    # A live X server (a listener that takes and closes each connection): no wait
    live = socket.socket(socket.AF_UNIX)
    live.bind(path)
    live.listen(4)

    def serve():
        while True:
            try:
                c, _ = live.accept()
            except OSError:
                return
            x_answer(c)
    threading.Thread(target=serve, daemon=True).start()
    try:
        r = run()
    finally:
        live.close()
    check(r.returncode == 0 and "waiting" not in r.stdout and "no X server" not in r.stderr,
          "a live X socket: run starts the engine at once", r.stdout + r.stderr)


XRANDR_ONE = """Screen 0: minimum 8 x 8, current 1920 x 1080, maximum 32767 x 32767
HDMI-0 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1920x1080     60.00 + 120.00*   59.94
   1280x720      60.00
"""
XRANDR_NORATE = """Screen 0: minimum 8 x 8, current 1600 x 900, maximum 32767 x 32767
HDMI-0 connected primary 1600x900+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1600x900      60.00 +
"""
XRANDR_TWO = """Screen 0: minimum 8 x 8, current 3840 x 1080, maximum 32767 x 32767
DP-0 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 600mm x 340mm
   1920x1080     60.00*+
HDMI-0 connected 1920x1080+1920+0 (normal left inverted right x axis y axis) 600mm x 340mm
   1920x1080     60.00*+
"""
# NVIDIA's shape: disconnected outputs listed before the one that shows the desktop
XRANDR_NVIDIA = """Screen 0: minimum 8 x 8, current 2560 x 1440, maximum 32767 x 32767
DVI-D-0 disconnected (normal left inverted right x axis y axis)
HDMI-0 connected primary 2560x1440+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   2560x1440     59.95*+ 143.97
   1920x1080     60.00
DP-0 disconnected (normal left inverted right x axis y axis)
"""
# Xvfb reports a rate of 0
XRANDR_XVFB = """Screen 0: minimum 1 x 1, current 1920 x 1080, maximum 1920 x 1080
screen connected primary 1920x1080+0+0 0mm x 0mm
   1920x1080      0.00*
"""
# One output, smaller than the screen (panned or scaled): what the engine takes is not certain
XRANDR_PART = """Screen 0: minimum 8 x 8, current 3840 x 2160, maximum 32767 x 32767
HDMI-0 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1920x1080     60.00*+
"""


def test_screen(tmp):
    """`run` gives the Host PYROVISION_SCREEN from xrandr, only when the engine's picture is
    certain; a given value wins; nothing about it ever stops the start."""
    base = os.path.join(tmp, "screen")
    xdir, bindir, tools = os.path.join(base, "x"), os.path.join(base, "bin"), os.path.join(base, "tools")
    os.makedirs(xdir)
    os.makedirs(tools)
    log = os.path.join(base, "log")
    engine, host = os.path.join(base, "engine"), os.path.join(base, "headless")
    default = os.path.join(base, "default.conf")
    write(default, "capture = x11\n# output_name = 0\n")
    stub(engine, "engine", log, on_term=0, exit_code=0, run_for=2)
    stub(host, "host", log, on_term=0)
    xout = os.path.join(base, "xrandr.out")
    write(os.path.join(bindir, "xrandr"),
          f'#!/bin/bash\necho "$*" >> "{log}.xrandr"\n[[ -e {xout}.fail ]] && exit 1\ncat "{xout}"\n', 0o755)
    # A PATH without xrandr: only what the entrypoint and the stand-ins use
    for tool in ("bash", "curl", "mkdir", "chmod", "cp", "env", "grep", "sed", "sleep", "timeout", "cat", "id"):
        os.symlink(shutil.which(tool), os.path.join(tools, tool))
    conf = os.path.join(base, "config")
    env = dict(os.environ, CONFIGURATION_DIRECTORY=conf, DISPLAY=":55", PYROVISION_ENGINE_BIN=engine,
               PYROVISION_HEADLESS_BIN=host, PYROVISION_DEFAULT_CONF=default, PYROVISION_X_DIR=xdir,
               PYROVISION_X_WAIT="2", PATH=bindir + os.pathsep + os.environ["PATH"])
    for k in ("PYROVISION_ENGINE_PORT", "PYROVISION_SCREEN"):
        env.pop(k, None)
    live = socket.socket(socket.AF_UNIX)
    live.bind(os.path.join(xdir, "X55"))
    live.listen(16)

    def serve():
        while True:
            try:
                c, _ = live.accept()
            except OSError:
                return
            x_answer(c)
    threading.Thread(target=serve, daemon=True).start()

    def run(xrandr, extra=None):
        for name in ("engine", "host", "xrandr"):
            if os.path.exists(f"{log}.{name}"):
                os.unlink(f"{log}.{name}")
        if os.path.exists(xout + ".fail"):
            os.unlink(xout + ".fail")
        if xrandr is None:
            write(xout + ".fail", "")
        else:
            write(xout, xrandr)
        r = subprocess.run(["bash", ENTRY, "run"], env=dict(env, **(extra or {})), capture_output=True,
                           text=True, timeout=30)
        got = re.findall(r"(?m)^env PYROVISION_SCREEN=(.*)$", read(log + ".host"))
        return r, (got[0] if got else None)

    try:
        cases = [
            ("one output, its current mode's rate", XRANDR_ONE, None, "1920x1080@120.00"),
            ("one output, no current rate", XRANDR_NORATE, None, "1600x900"),
            ("disconnected outputs listed first (NVIDIA)", XRANDR_NVIDIA, None, "2560x1440@59.95"),
            ("a rate of 0 (Xvfb) is left out", XRANDR_XVFB, None, "1920x1080"),
            ("two active outputs: unset", XRANDR_TWO, None, None),
            ("one output smaller than the screen: unset", XRANDR_PART, None, None),
            ("a side over 16384: unset", XRANDR_ONE.replace("1920 x 1080", "20000 x 1080")
             .replace("1920x1080+", "20000x1080+"), None, None),
            ("garbage: unset", "no protocol specified\ncan't open display\n", None, None),
            ("xrandr fails: unset", None, None, None),
            ("absent xrandr: unset", XRANDR_ONE, {"PATH": tools}, None),
            ("a given PYROVISION_SCREEN wins", XRANDR_ONE, {"PYROVISION_SCREEN": "1280x720@59.94"}, "1280x720@59.94"),
            ("no X server: unset", XRANDR_ONE, {"DISPLAY": ""}, None),
        ]
        for what, xr, extra, want in cases:
            r, got = run(xr, extra)
            lines = [l for l in r.stdout.splitlines() if "screen size" in l]
            check(r.returncode == 0 and "start" in read(log + ".host") and got == want and len(lines) == 1,
                  f"PYROVISION_SCREEN: {what}", f"got {got!r}, want {want!r}; {r.stdout} {r.stderr}")
        r, got = run(XRANDR_ONE, {"PYROVISION_SCREEN": "1280x720"})
        check(not read(log + ".xrandr"), "a given PYROVISION_SCREEN: xrandr is not run", read(log + ".xrandr"))
        r, got = run(XRANDR_ONE)
        check(read(log + ".xrandr").strip() == "--current", "xrandr reads the current state, once",
              read(log + ".xrandr"))
        # An X server that takes one connection and then none (the file stays, connect is
        # refused): the look that ended the wait is the answer, a second look would lose the size
        once = socket.socket(socket.AF_UNIX)
        once.bind(os.path.join(xdir, "X56"))
        once.listen(1)

        def serve_once():
            c, _ = once.accept()
            x_answer(c)
            once.close()
        threading.Thread(target=serve_once, daemon=True).start()
        r, got = run(XRANDR_ONE, {"DISPLAY": ":56"})
        check(r.returncode == 0 and got == "1920x1080@120.00" and "no X server" not in r.stderr,
              "PYROVISION_SCREEN: an X server that answers only the first look", f"got {got!r}; {r.stdout} {r.stderr}")
        # The engine's config names an output: its choice is not the first one, so unset
        with open(os.path.join(conf, "pyrovision/engine/engine.conf"), "a") as f:
            f.write("output_name = 1\n")
        r, got = run(XRANDR_ONE)
        check(r.returncode == 0 and got is None and "output_name" in r.stdout,
              "PYROVISION_SCREEN: engine.conf sets output_name: unset", r.stdout)
    finally:
        live.close()


def test_status_pair(tmp):
    base = os.path.join(tmp, "status")
    conf = os.path.join(base, "config")
    engine_dir = os.path.join(conf, "pyrovision/engine")
    bindir = os.path.join(base, "bin")
    host = os.path.join(base, "headless")
    key = ENGINE_KEY
    os.makedirs(engine_dir)
    write(os.path.join(engine_dir, "pyrovision-control.json"), json.dumps({"key": key, "port": 48990}), 0o600)
    # A curl that answers the app list, and also echoes the key back, to prove the mask
    write(os.path.join(bindir, "curl"), f"""#!/bin/bash
cat > /dev/null
echo '{{"apps":[{{"name":"Desktop"}},{{"name":"Steam Big Picture"}}],"echo":"{key}"}}'
""", 0o755)
    write(host, f"""#!/bin/bash
echo "headless $1 socket=$PYROVISION_HOST_SOCKET"
[[ $1 == status ]] && echo "engine reachable; key {key}"
exit 0
""", 0o755)
    env = dict(os.environ, CONFIGURATION_DIRECTORY=conf, PATH=bindir + os.pathsep + os.environ["PATH"],
               PYROVISION_HEADLESS_BIN=host)
    r = subprocess.run(["bash", ENTRY, "status"], env=env, capture_output=True, text=True)
    out = r.stdout + r.stderr
    check(r.returncode == 0 and "Desktop, Steam Big Picture" in out, "status: the engine answers, with its apps", out)
    check("headless status" in out, "status: the Host's own status", out)
    check(key not in out, "status never prints the key", out)
    # The curl fails: the reason is shown, still without the key
    write(os.path.join(bindir, "curl"), f"#!/bin/bash\ncat >/dev/null\necho 'refused {key}' >&2\nexit 7\n", 0o755)
    r = subprocess.run(["bash", ENTRY, "status"], env=env, capture_output=True, text=True)
    out = r.stdout + r.stderr
    check(r.returncode == 1 and "no answer" in out and key not in out, "status: an engine that doesn't answer, no key",
          out)
    r = subprocess.run(["bash", ENTRY, "status"], env=dict(env, PYROVISION_HEADLESS_BIN=host + "-none"),
                       capture_output=True, text=True)
    check("Host: not mounted" in r.stdout, "status: no Host mounted", r.stdout)
    r = subprocess.run(["bash", ENTRY, "pair", "approve", "1234"], env=env, capture_output=True, text=True)
    sock = os.path.join(conf, "pyrovision/host/run/host.sock")
    check(r.returncode == 0 and f"headless pair socket={sock}" in r.stdout,
          "pair reaches the Host, with the socket `run` makes", r.stdout + r.stderr)
    r = subprocess.run(["bash", ENTRY, "pair", "list"], env=dict(env, PYROVISION_HEADLESS_BIN=host + "-none"),
                       capture_output=True, text=True)
    check(r.returncode == 1 and "no Host" in r.stderr, "pair without a Host says so", r.stderr)
    # A folder at the Host's path (Docker's stand-in for a missing -v source) is no Host
    folder = os.path.join(base, "folder")
    os.makedirs(folder)
    r = subprocess.run(["bash", ENTRY, "status"], env=dict(env, PYROVISION_HEADLESS_BIN=folder),
                       capture_output=True, text=True)
    check("Host: " + folder + " is not an executable file" in r.stdout and "no answer to status" not in r.stdout,
          "status: a folder at the Host's path is said, not run", r.stdout + r.stderr)
    r = subprocess.run(["bash", ENTRY, "pair", "list"], env=dict(env, PYROVISION_HEADLESS_BIN=folder),
                       capture_output=True, text=True)
    check(r.returncode == 1 and "no Host" in r.stderr, "pair with a folder at the Host's path: no Host", r.stderr)


def test_exec_env(tmp):
    """`docker exec <engine container> pyrovision-container status|pin`: the environment and user
    docker exec gives (the image's ENV and USER, nothing of `run`'s), and the engine's key format."""
    with open(os.path.join(REPO, "engine", "patches",
                           "0059-api-no-login-a-key-in-a-file-the-operating-system-pr.patch")) as f:
        patch = f.read()
    check("current_key() = crypto::rand_alphabet(48);" in patch,
          "the engine's key is rand_alphabet(48) with its default alphabet (KEY_ALPHABET here)")
    st = stages()
    env_lines = [l for l in st[0][1] if l.upper().startswith("ENV ")]
    image_env = dict(t.split("=", 1) for l in env_lines for t in l.split()[1:] if "=" in t)
    check(image_env.get("CONFIGURATION_DIRECTORY") == "/config",
          "the engine image sets CONFIGURATION_DIRECTORY=/config (docker exec gets it)", repr(image_env))
    check("USER ${PUID}:${PGID}" in st[0][1], "docker exec runs as the engine's user (the image's USER)")
    if SITTING:
        with open(SITTING) as f:
            execs = [l for l in f if "docker exec pv-test-engine pyrovision-container" in l]
        over = [l.strip() for l in execs if re.search(r"exec\s.*\s(-u|--user|-e|--env|-w|--workdir)\b", l)]
        check(execs and not over, "the sitting's docker exec overrides neither the user nor the environment",
              "; ".join(over) or "no docker exec line")

    base = os.path.join(tmp, "exec")
    conf = os.path.join(base, "config")
    control = os.path.join(conf, "pyrovision/engine/pyrovision-control.json")
    bindir = os.path.join(base, "bin")
    write(os.path.join(bindir, "curl"),
          "#!/bin/bash\ncat > /dev/null\necho '{\"apps\":[{\"name\":\"Desktop\"}]}'\n", 0o755)
    # docker exec's environment: the image's ENV, PATH, HOSTNAME and HOME; CONFIGURATION_DIRECTORY
    # points at the test's folder instead of /config
    env = dict(image_env, CONFIGURATION_DIRECTORY=conf, HOSTNAME="pv-test-engine", HOME=base,
               PATH=bindir + os.pathsep + "/usr/local/sbin:/usr/local/bin:/usr/bin",
               PYROVISION_HEADLESS_BIN=os.path.join(base, "no-host"))

    def entry(*args, env=env):
        r = subprocess.run(["bash", ENTRY, *args], env=env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    write(control, json.dumps({"key": ENGINE_KEY, "port": 48990}), 0o600)
    rc, out = entry("status")
    check(rc == 0 and "engine: answers on 127.0.0.1:48990" in out and "engine apps: Desktop" in out,
          "status in docker exec's environment reads a 0600 control file with the engine's key", out)
    check(ENGINE_KEY not in out, "status never prints the engine's key", out)
    rc, out = entry("pin", "1234")
    check(rc == 0, "pin in docker exec's environment, with the engine's key", out)
    # Every character of the alphabet, alone, in a key
    bad = []
    for c in KEY_ALPHABET:
        write(control, json.dumps({"key": c * 48, "port": 48990}), 0o600)
        if entry("status")[0] != 0:
            bad.append(c)
    check(not bad, "status takes a key of any character of the engine's alphabet", "".join(bad))
    for key in ('a"b' * 16, "a b" * 16, "a\\b" * 16, ""):
        write(control, json.dumps({"key": key, "port": 48990}), 0o600)
        rc, out = entry("status")
        check(rc == 1 and "has no usable key" in out, f"status refuses a key curl's config can't take: {key[:3]!r}",
              out)
    write(control, json.dumps({"key": ENGINE_KEY, "port": "48990"}), 0o600)
    rc, out = entry("status")
    check(rc == 1 and "has no usable port" in out and ENGINE_KEY not in out, "status says the port is unusable",
          out)
    if os.geteuid() != 0:
        write(control, json.dumps({"key": ENGINE_KEY, "port": 48990}), 0o000)
        rc, out = entry("status")
        check(rc == 1 and "can't be read by uid" in out, "status says when the control file can't be read", out)
        os.chmod(control, 0o600)
    os.remove(control)
    rc, out = entry("status")
    check(rc == 1 and "isn't there: is the engine running?" in out, "status says when there is no control file",
          out)
    rc, out = entry("status", env={k: v for k, v in env.items() if k != "CONFIGURATION_DIRECTORY"})
    check(rc != 0 and "CONFIGURATION_DIRECTORY" in out,
          "without CONFIGURATION_DIRECTORY the entrypoint stops, it reads no other path", out)


def test_privacy():
    """What may reach a tester (the container folder through the public export) names nothing of
    home: the owner's sitting script is left out of the export, the rest has no private address
    (the export's own finder) and no home folder. Skipped where the export tool is not (the public
    tree)."""
    if not os.path.exists(os.path.join(REPO, "scripts", "public-export.py")):
        print("  skip  no scripts/public-export.py here (the public tree)")
        return
    spec = importlib.util.spec_from_file_location("public_export", os.path.join(REPO, "scripts", "public-export.py"))
    export = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(export)
    kit_rel = os.path.relpath(CONTAINER, REPO).replace(os.sep, "/")
    left_out = [p for p in export.EXCLUDE if p.startswith(kit_rel + "/")]
    check(len(left_out) == 1, "the public export leaves out the owner's sitting script", ", ".join(left_out))
    sitting = left_out[0] if left_out else None
    with open(os.path.join(REPO, "scripts", "ci", "public-tree.sh")) as f:
        bundle = f.read()
    rule = re.search(r"':\(exclude,glob\)(engine/packaging/container/sitting-\*\.sh)'", bundle)
    check(bool(sitting) and len(SITTINGS) == 1 and rule is not None and fnmatch.fnmatchcase(sitting, rule.group(1)),
          "the engine's source bundle leaves it out too, by a pattern that does not name it")
    kit = os.path.relpath(CONTAINER, REPO)
    found = []
    for name in sorted(os.listdir(CONTAINER)):
        rel = f"{kit}/{name}"
        if rel == sitting:
            continue
        with open(os.path.join(CONTAINER, name), "rb") as f:
            data = f.read()
        for m in list(export.PRIVATE_IPV4.finditer(data)) + list(export.PRIVATE_IPV6.finditer(data)):
            found.append(f"{name}: {m.group(0).decode()}")
        for m in re.finditer(rb"/home/[A-Za-z0-9_.-]+|~[a-z][a-z0-9_-]*/", data):
            if m.group(0) not in (b"/home/pyrovision",):
                found.append(f"{name}: {m.group(0).decode()}")
    check(not found, "the container folder holds no private address or home folder", "; ".join(found))


def test_sitting(tmp):
    """The owner's sitting script: gpu-check's vulkaninfo runs with DISPLAY empty (no X server
    there), and logs stay in the owner's folder; publish copies them into a fresh folder of the
    agent's staging, and a planted link there or in the owner's folder redirects no write."""
    if not SITTING:
        print("  skip  no sitting script here (the public tree)")
        return
    sitting = SITTING
    r = subprocess.run(["bash", sitting, "--dry-run", "gpu-check"], capture_output=True, text=True)
    line = [ln for ln in (r.stdout + r.stderr).splitlines() if "--entrypoint vulkaninfo" in ln]
    check(r.returncode == 0 and len(line) == 1 and " -e DISPLAY= " in line[0],
          "gpu-check: vulkaninfo with DISPLAY empty", r.stdout + r.stderr)
    base = os.path.join(tmp, "sitting")
    home, staging, victim, bindir = (os.path.join(base, d) for d in ("home", "staging", "victim", "bin"))
    for d in (home, os.path.join(staging, "logs"), victim):
        os.makedirs(d)
    with open(sitting) as f:
        text = f.read()
    check(text.count("\nSTAGING=") == 1, "the sitting script sets STAGING once")
    script = os.path.join(base, "copy", os.path.basename(sitting))
    write(script, re.sub(r"(?m)^STAGING=.*$", lambda _: f"STAGING={staging}", text), 0o755)
    write(os.path.join(bindir, "docker"), "#!/bin/bash\nexit 0\n", 0o755)
    env = dict(os.environ, HOME=home, PATH=bindir + os.pathsep + os.environ["PATH"])
    pub = os.path.join(staging, "logs")
    own = os.path.join(home, "headless-sitting-logs")

    def run():
        return subprocess.run(["bash", script, "down"], env=env, capture_output=True, text=True)

    r = run()
    got = sorted(os.listdir(pub))
    check(r.returncode == 0 and len(got) == 1 and "-down-" in got[0]
          and any(n.startswith("sitting-") for n in os.listdir(os.path.join(pub, got[0])))
          and os.path.isdir(own) and not os.path.islink(own),
          "down: logs in the owner's folder, copied to a new folder in staging", r.stdout + r.stderr)
    planted = os.path.join(victim, "file")
    write(planted, "untouched\n")
    for n in os.listdir(own):
        if n.startswith("sitting-"):
            os.symlink(planted, os.path.join(pub, n))
    os.rename(pub, pub + ".real")
    os.symlink(victim, pub)
    r = run()
    check(r.returncode == 0 and "not copied" in r.stdout and sorted(os.listdir(victim)) == ["file"],
          "publish refuses a staging logs folder that is a link", r.stdout + r.stderr)
    os.remove(pub)
    os.rename(pub + ".real", pub)
    r = run()
    check(r.returncode == 0 and read(planted) == "untouched\n" and len(os.listdir(pub)) == 3,
          "a link planted in staging is not written through", r.stdout + r.stderr)
    # another local account swaps the fresh folder for a link to a folder of the owner's, between mktemp and cd
    real_mktemp = shutil.which("mktemp")
    write(os.path.join(bindir, "mktemp"), f"""#!/bin/bash
d=$({real_mktemp} "$@") || exit 1
mv "$d" "$d.moved" && ln -s {victim} "$d" && echo "$d"
""", 0o755)
    r = run()
    os.remove(os.path.join(bindir, "mktemp"))
    check(r.returncode == 0 and "not copied" in r.stdout and sorted(os.listdir(victim)) == ["file"],
          "publish refuses its folder swapped for a link after mktemp", r.stdout + r.stderr)
    for n in [n for n in os.listdir(pub) if "-down-" in n]:  # the swapped folder and its link
        p = os.path.join(pub, n)
        if n.endswith(".moved"):
            os.rmdir(p)
        elif os.path.islink(p):
            os.remove(p)
    os.rename(own, own + ".real")
    os.symlink(victim, own)
    r = run()
    check(r.returncode == 1 and len(os.listdir(pub)) == 3 and sorted(os.listdir(victim)) == ["file"],
          "a link for the owner's logs folder: refused, nothing published", r.stdout + r.stderr)


FAKE_DOCKER = r"""#!/bin/bash
# A stand-in docker for the sitting script: the GPU runner's state in $FAKE/state (true, false, or
# stopping: a stop Docker sent that waits for the runner's job; Docker shows it running), its start
# time in $FAKE/started, the job containers in $FAKE/jobs ("name mode" per line), the test
# containers in $FAKE/test (a name per line), every call in $FAKE/calls. Flags, files in $FAKE:
# stop_hangs (the runner took a job: the stop times out), job_ends (docker wait sees it exit),
# run_fails (docker run -d of that name fails), still (the engine's newest log has no new pictures)
echo "$*" >> "$FAKE/calls"
runner=pyrovision-act-runner-ubuntu-gpu
state=$(cat "$FAKE/state")
case "$1 $2 $3" in
  "inspect --format {{.State.Running}}") [[ $state == stopping ]] && echo true || echo "$state"; exit 0 ;;
  "inspect --format {{.State.StartedAt}}") cat "$FAKE/started" 2>/dev/null || echo 2026-11-01T00:00:00.123456789Z; exit 0 ;;
  "inspect --format {{.Id}}") echo runnerid0123; exit 0 ;;
  "inspect --format {{.RestartCount}}") echo 0; exit 0 ;;
  "inspect --format {{.HostConfig.NetworkMode}}") awk -v n="$4" '$1 == n {print $2}' "$FAKE/jobs"; exit 0 ;;
esac
case "$1 $2" in
  "info --format")
    case "$3" in
      *DockerRootDir*) echo "$FAKE" ;;
      *CDISpecDirs*) echo "[/etc/cdi /var/run/cdi]" ;;
      *) echo "io.containerd.runc.v2 runc" ;;
    esac
    exit 0 ;;
  "cp pv-test-engine:/config/pyrovision/engine/logs")
    mkdir -p "$3"
    line() { echo "Info: Stream timings: \"Sitting test client\" 127.0.0.1, PyroWave 1920x1080@60 148732 kbps: $1; last 5 s: client asked IDR 0"; }
    # An earlier start's log, with new pictures: only the newest log counts
    for i in 1 2 3 4 5; do line "60.0 fps (59.8 new), 150.1 Mbit/s; ms p50/p95 host 4.0/6.0, encode 3.0/3.5, queue 0.0/0.0, send 3.1/3.1"; done \
      > "$3/engine-20261123-090000-000.log"
    touch -d '1 hour ago' "$3/engine-20261123-090000-000.log"
    { echo "Info: Screencasting with X11"; echo "Info: Found H.264 encoder: h264_nvenc [nvenc_legacy]"
      echo "Info: Found PyroWave encoder [Vulkan] (probe took 70.1 ms)"
      line "19.5 fps (0.2 new), 51.8 Mbit/s; ms p50/p95 host 10.6/10.6, encode 10.5/10.5, queue 0.0/0.0, send 3.1/3.1"
      for i in 1 2 3 4 5 6 7 8 9 10 11; do
        if [[ -e $FAKE/still ]]; then
          line "19.5 fps (0.0 new), 52.7 Mbit/s; ms p50/p95 host -, encode -, queue 0.0/0.0, send 3.1/3.1"
        else
          line "60.0 fps (59.8 new), 150.1 Mbit/s; ms p50/p95 host 4.0/6.0, encode 3.0/3.5, queue 0.0/0.0, send 3.1/3.1"
        fi
      done; } > "$3/engine-20261123-100000-000.log"
    exit 0 ;;
  "exec pv-test-x") [[ $3 == pyrovision-test-stream ]] && for i in $(seq 4); do
      echo "test-stream: session: display=:55 app=Desktop sessions=[('running', '1920x1080@60', 'pyrowave')]"
      echo "test-stream: client received: pvclient: frames=4000"; echo "test-stream: FAILED: line $i"; done; exit 0 ;;
  "exec pv-test-engine") [[ $3 == pyrovision-container ]] && for i in $(seq 10); do echo "status line $i"; done; exit 0 ;;
esac
case "$1" in
  ps)
    if [[ "$*" == *"label=pv.headless-test=1"* || "$*" == *"name=pv-test-"* ]]; then cat "$FAKE/test" 2>/dev/null
    else cut -d' ' -f1 "$FAKE/jobs"; for i in 1 2 3 4 5 6 7 8; do echo "other-container-$i"; done; fi ;;
  run)
    if [[ $2 == -d ]]; then
      name=$4
      [[ -e $FAKE/run_fails && $(cat "$FAKE/run_fails") == "$name" ]] && { echo "docker: Error response from daemon" >&2; exit 125; }
      grep -qx "$name" "$FAKE/test" 2>/dev/null && { echo "Conflict. The container name \"/$name\" is already in use" >&2; exit 125; }
      echo "$name" >> "$FAKE/test"
    fi
    case "$*" in
      *"--entrypoint nvidia-smi"*) echo "GPU 0: NVIDIA GeForce RTX 3060 (UUID: GPU-0badc0de-1234-5678-9abc-def012345678)" ;;
      *"--entrypoint vulkaninfo"*) printf '%s\n' "GPU0:" "	apiVersion = 1.4.312" "	deviceName = NVIDIA GeForce RTX 3060" \
          "	deviceUUID = 0badc0de-1234-5678-9abc-def012345678" "	driverUUID = 0badc0de-aaaa-bbbb-cccc-def012345678" \
          "	driverName = NVIDIA" ;;
    esac ;;
  stop) if [[ ${@: -1} == "$runner" ]]; then
          if [[ -e $FAKE/stop_hangs ]]; then echo stopping > "$FAKE/state"; exit 1; fi
          echo false > "$FAKE/state"
        else : > "$FAKE/test"; fi ;;
  rm) : > "$FAKE/test" ;;
  wait) if [[ $state == stopping && -e $FAKE/job_ends ]]; then echo false > "$FAKE/state"; echo 0; exit 0; fi
        [[ $state == false ]] && { echo 0; exit 0; }
        exit 1 ;;
  # A start of a running container does nothing, also while a stop is pending
  start) [[ $state == false ]] && { echo true > "$FAKE/state"; date -u +%Y-%m-%dT%H:%M:%S.000000000Z > "$FAKE/started"; } ;;
  stats) echo "pv-test-engine 812.5MiB / 3GiB 40%"; echo "pv-test-x 120MiB / 1GiB 9%" ;;
  logs) echo "level=info msg=\"runner: pyrovision-ubuntu-gpu, with labels: [gpu], declare successfully\"" ;;
  images) echo "secret-image:1 abc123 1GB"; echo "archlinux:base-devel-20261108.0.623074 def456 500MB" ;;
  volume) echo "secret-volume"; echo "pyrovision-test-config" ;;
esac
exit 0
"""

FAKE_SS = r"""#!/bin/bash
echo "tcp LISTEN 0 4096 0.0.0.0:5432 0.0.0.0:*"
echo "tcp LISTEN 0 4096 0.0.0.0:48989 0.0.0.0:*"
"""


def test_sitting_ci(tmp):
    """The sitting script's CI window: ci-stop leaves a GPU runner that runs a job alone (its job
    containers share its network) and stops it only with Docker's long timeout; the heavy commands
    wait while it runs or while two jobs run; ci-start starts it again. fetch keeps no package whose
    hash is not the pinned one. Each prints at most 20 lines."""
    if not SITTING:
        print("  skip  no sitting script here (the public tree)")
        return
    base = os.path.join(tmp, "sitting-ci")
    home, fake, bindir, staging = (os.path.join(base, d) for d in ("home", "fake", "bin", "staging"))
    for d in (home, fake, bindir, os.path.join(staging, "logs")):
        os.makedirs(d)
    with open(SITTING) as f:
        text = f.read()
    copy = os.path.join(base, "repo", "engine", "packaging", "container")
    shutil.copytree(CONTAINER, copy)
    script = os.path.join(copy, os.path.basename(SITTING))
    cdi = os.path.join(base, "nvidia.yaml")
    write(cdi, "cdiVersion: 0.5.0\nkind: nvidia.com/gpu\ndevices:\n  - name: \"0\"\n  - name: all\n")
    text = re.sub(r"(?m)^CDI_SPECS=.*$", lambda _: f"CDI_SPECS=({cdi})", text)
    write(script, re.sub(r"(?m)^STAGING=.*$", lambda _: f"STAGING={staging}", text), 0o755)
    for rel in ("engine/scripts/test-loopback.sh", "engine/scripts/loopback/pvclient.c",
                "engine/scripts/loopback/pv_launch.py", "engine/scripts/loopback/pv_urls.py",
                "tv/app/src/main/jni/moonlight-core/moonlight-common-c/CMakeLists.txt"):
        os.makedirs(os.path.dirname(os.path.join(base, "repo", rel)), exist_ok=True)
        write(os.path.join(base, "repo", rel), "")
    write(os.path.join(bindir, "docker"), FAKE_DOCKER, 0o755)
    env = dict(os.environ, HOME=home, FAKE=fake, PV_SITTING_NO_SLEEP="1",
               PATH=bindir + os.pathsep + os.environ["PATH"])

    write(os.path.join(bindir, "ss"), FAKE_SS, 0o755)
    # Docker's disk: enough, so that preflight goes on to its baseline
    write(os.path.join(bindir, "df"), "#!/bin/bash\necho Avail; echo 100G\n", 0o755)
    logs = os.path.join(home, "headless-sitting-logs")
    pending = os.path.join(logs, "ci-stop-pending.txt")
    flags = ("stop_hangs", "job_ends", "run_fails", "still", "started", "test")

    def run(*args, state="true", jobs="", **files):
        write(os.path.join(fake, "state"), state + "\n")
        write(os.path.join(fake, "jobs"), jobs)
        write(os.path.join(fake, "calls"), "")
        for n in flags:
            if os.path.exists(os.path.join(fake, n)):
                os.remove(os.path.join(fake, n))
        for n, v in files.items():
            write(os.path.join(fake, n), v)
        r = subprocess.run(["bash", script, *args], env=env, capture_output=True, text=True, timeout=120)
        return r, read(os.path.join(fake, "calls")), read(os.path.join(fake, "state")).strip()

    def started(calls):
        return any(c.startswith("start ") for c in calls.splitlines())

    gpu_job = "GITEA-ACTIONS-TASK-7_gpu container:runnerid0123\n"
    cpu_job = "GITEA-ACTIONS-TASK-8_build container:cpurunner\n"
    r, calls, state = run("ci-stop", jobs=gpu_job + cpu_job)
    check(r.returncode == 3 and "stop" not in calls.split() and state == "true" and "nothing was stopped" in r.stdout,
          "ci-stop waits while the GPU runner runs a job, and sends no stop", r.stdout + r.stderr)
    r, calls, state = run("ci-stop", jobs=cpu_job)
    check(r.returncode == 0 and state == "false" and "stop -t 18000 pyrovision-act-runner-ubuntu-gpu" in calls
          and "inspect --format {{.Env}}" not in calls and len(r.stdout.splitlines()) <= 20,
          "ci-stop stops the GPU runner alone, with Docker's long timeout, when only a CPU job runs",
          r.stdout + r.stderr + calls)
    r, calls, _ = run("ci-stop", state="false")
    check(r.returncode == 0 and "already stopped" in r.stdout and "stop" not in calls.split(),
          "ci-stop on a stopped runner changes nothing", r.stdout + r.stderr)
    # The runner takes a job between the look and the stop: the stop stays pending (Docker shows it running)
    r, calls, state = run("ci-stop", jobs=cpu_job, stop_hangs="")
    check(r.returncode == 3 and state == "stopping" and "pending" in r.stdout and os.path.exists(pending)
          and len(r.stdout.splitlines()) <= 20,
          "ci-stop whose stop times out: exit 3, the pending stop recorded", r.stdout + r.stderr)
    r, calls, _ = run("ci-stop", state="stopping", jobs=gpu_job)
    check(r.returncode == 3 and "stop is pending" in r.stdout and "stop" not in calls.split(),
          "ci-stop again while the pending stop's job runs: exit 3, no second stop", r.stdout + r.stderr)
    r, calls, _ = run("build", state="stopping")
    check(r.returncode == 3 and "pending" in r.stdout and "buildx" not in calls,
          "build waits while a stop is pending", r.stdout + r.stderr)
    r, calls, state = run("ci-start", state="stopping", jobs=gpu_job)
    check(r.returncode == 3 and not started(calls) and "wait" not in calls.split() and state == "stopping"
          and os.path.exists(pending) and "ci-start again" in r.stdout,
          "ci-start while the pending stop's job runs: exit 3, nothing started, the record kept", r.stdout + r.stderr)
    r, calls, state = run("ci-start", state="stopping")
    check(r.returncode == 3 and not started(calls) and "wait pyrovision-act-runner-ubuntu-gpu" in calls
          and os.path.exists(pending), "ci-start: a pending stop that does not end in 2 min: exit 3",
          r.stdout + r.stderr + calls)
    r, calls, state = run("ci-start", state="stopping", job_ends="")
    check(r.returncode == 0 and state == "true" and started(calls) and "registered" in r.stdout
          and not os.path.exists(pending) and len(r.stdout.splitlines()) <= 20,
          "ci-start waits for the pending stop's exit, then starts the runner and sees it register",
          r.stdout + r.stderr + calls)
    # A record left from a pending stop, but the runner was started since (Dockhand): it runs
    write(pending, "2026-11-23T10:00:00Z\n")
    r, calls, state = run("ci-start", state="true", started="2026-11-23T11:00:00.5Z\n")
    check(r.returncode == 0 and "already running" in r.stdout and not started(calls) and "wait" not in calls.split()
          and not os.path.exists(pending), "ci-start: a runner started after the pending stop is running",
          r.stdout + r.stderr + calls)
    write(pending, "2026-11-23T10:00:00Z\n")
    r, calls, _ = run("ci-stop", state="false")
    check(r.returncode == 0 and not os.path.exists(pending), "ci-stop on a stopped runner clears a pending record",
          r.stdout + r.stderr)
    r, calls, _ = run("build", state="true")
    check(r.returncode == 3 and "buildx" not in calls, "build waits while the GPU runner runs", r.stdout + r.stderr)
    r, calls, _ = run("stream", state="false", jobs=cpu_job + cpu_job.replace("8_", "9_"))
    check(r.returncode == 3 and "run -d" not in calls, "stream waits while two CI jobs run", r.stdout + r.stderr)
    r, calls, state = run("ci-start", state="false")
    check(r.returncode == 0 and state == "true" and "start pyrovision-act-runner-ubuntu-gpu" in calls
          and "registered" in r.stdout and len(r.stdout.splitlines()) <= 20,
          "ci-start starts the GPU runner and sees it register", r.stdout + r.stderr)
    # The test containers: a failed start leaves none (none holds the GPU); a leftover goes first
    r, calls, _ = run("smoke", state="false", run_fails="pv-test-engine")
    left = read(os.path.join(fake, "test")).split()
    check(r.returncode == 1 and left == [] and "removed the test containers" in r.stdout
          and len(r.stdout.splitlines()) <= 20,
          "smoke: the engine's container fails to start: the test-x container is removed", r.stdout + r.stderr + calls)
    r, calls, _ = run("stream", state="false", test="pv-test-x\npv-test-engine\n")
    lines = calls.splitlines()
    rm = [i for i, c in enumerate(lines) if c.startswith("rm -f")]
    first_run = [i for i, c in enumerate(lines) if c.startswith("run -d")]
    check(r.returncode == 0 and rm and first_run and rm[0] < first_run[0] and "earlier run" in r.stdout,
          "stream: containers left from an earlier run are removed before the start", r.stdout + r.stderr + calls)
    # The stream must show new pictures in this start's log (an older log's lines do not count)
    r, calls, _ = run("stream", state="false", still="")
    check(r.returncode == 1 and "encoded no new pictures" in r.stdout and read(os.path.join(fake, "test")) == ""
          and len(r.stdout.splitlines()) <= 20,
          "stream: a still picture (no encode times in the newest log) fails, containers down", r.stdout + r.stderr)
    # fetch: an artifact whose package does not have the pinned hash leaves nothing behind
    m = re.search(r"(?m)^PKG_FILE=(\S+)$", text)
    pkg = m.group(1) if m else "pyrovision-x.pkg.tar.zst"
    art = os.path.join(base, "artifact")
    os.makedirs(art)
    write(os.path.join(art, pkg), "not the package\n")
    subprocess.run(["tar", "-cf", os.path.join(art, "pyrovision-packages.tar"), "-C", art, "--", pkg], check=True)
    import zipfile
    with zipfile.ZipFile(os.path.join(art, "a.zip"), "w") as z:
        z.write(os.path.join(art, "pyrovision-packages.tar"), "pyrovision-packages.tar")
    # Gitea needs a sign-in and this machine has no token: the zip comes from a browser, never curl
    m = re.search(r"(?m)^PKG_RUN=(\d+)$", text)
    zipname = f"pyrovision-packages-run{m.group(1) if m else '0'}.zip"
    pkgdir = os.path.join(home, "headless-sitting-package")
    write(os.path.join(bindir, "curl"), "#!/bin/bash\necho curl ran >&2; exit 99\n", 0o755)
    r, _, _ = run("fetch")
    check(r.returncode == 1 and "signed-in browser" in r.stdout and zipname in r.stdout
          and "curl ran" not in r.stdout + r.stderr,
          "fetch without the downloaded zip names where it goes and downloads nothing", r.stdout + r.stderr)
    os.makedirs(pkgdir, exist_ok=True)
    shutil.copy(os.path.join(art, "a.zip"), os.path.join(pkgdir, zipname))
    r, _, _ = run("fetch")
    left = os.listdir(pkgdir)
    check(r.returncode == 1 and "sha256" in r.stdout and left == [zipname],
          "fetch keeps no package whose hash is not the pinned one", r.stdout + r.stderr + repr(left))
    # The owner's screen: 20 lines at most, also where every list is long
    for cmd, state, want in (("preflight", "true", "CDI: nvidia.com/gpu=all is defined"),
                             ("smoke", "false", "ok   PyroWave probe"),
                             ("stream", "false", "11 with new pictures")):
        r, _, _ = run(cmd, state=state, jobs=cpu_job)
        n = len(r.stdout.splitlines())
        # preflight may stop at the disk check (the test's own disk): the lines before it count
        check((r.returncode == 0 or "GB free for Docker" in r.stdout) and want in r.stdout and n <= 20,
              f"{cmd} prints at most 20 lines ({n})", r.stdout + r.stderr)
    # What reaches the published logs: no GPU or driver UUID, none of the host's other containers,
    # images, volumes or listening ports
    r1, _, _ = run("gpu-check", state="false")
    r2, _, _ = run("status", state="false", test="pv-test-engine\n")
    r3, _, _ = run("preflight", state="false")
    found = []
    for d in (os.path.join(staging, "logs"), logs):
        for root, _, names in os.walk(d):
            for n in names:
                text_ = read(os.path.join(root, n))
                found += [f"{n}: {w}" for w in ("0badc0de", "secret-image", "secret-volume", "5432", "other-container")
                          if w in text_]
    check(r1.returncode == 0 and "RTX 3060" in r1.stdout and "listening tcp 0.0.0.0:48989" in r2.stdout
          and "baseline saved" in r3.stdout and not found,
          "the logs carry no UUID and nothing of the host's other containers, images, volumes or ports",
          "; ".join(found[:8]) + r1.stdout + r2.stdout + r3.stdout)
    write(cdi, "cdiVersion: 0.5.0\nkind: nvidia.com/gpu\ndevices:\n  - name: \"0\"\n")
    r, _, _ = run("preflight")
    check(r.returncode == 1 and "no CDI device nvidia.com/gpu=all" in r.stdout,
          "preflight fails without the CDI device all", r.stdout + r.stderr)
    write(os.path.join(fake, "state"), "")
    write(os.path.join(bindir, "docker"), "#!/bin/bash\necho 'Cannot connect to the Docker daemon' >&2; exit 1\n", 0o755)
    r = subprocess.run(["bash", script, "build"], env=env, capture_output=True, text=True, timeout=60)
    check(r.returncode == 1 and "cannot tell whether" in r.stdout,
          "build fails when Docker cannot say whether the GPU runner runs", r.stdout + r.stderr)
    write(os.path.join(bindir, "docker"), FAKE_DOCKER, 0o755)
    for cmd in ("ci-stop", "fetch", "build", "smoke", "stream", "ci-start"):
        r = subprocess.run(["bash", script, "--dry-run", cmd], env=env, capture_output=True, text=True)
        check(r.returncode == 0, f"--dry-run {cmd}", r.stdout + r.stderr)
    r = subprocess.run(["bash", script, "--dry-run", "build"], env=env, capture_output=True, text=True)
    check("--build-context mcc=" in r.stdout and "--build-context loopback=" in r.stdout,
          "build passes the pvclient sources as build contexts", r.stdout)


def main():
    real = sys.argv[1] if len(sys.argv) > 1 else None
    if real and not os.path.isfile(real):
        print(f"no such package: {real}", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="pv-container-test-") as tmp:
        print("install-engine.sh:")
        test_install(tmp, real)
        print("pyrovision-container pin:")
        test_pin(tmp)
        print("Containerfile:")
        test_containerfile()
        print("pyrovision-container run:")
        test_run(tmp)
        test_x_wait(tmp)
        test_screen(tmp)
        print("pyrovision-container status and pair:")
        test_status_pair(tmp)
        print("pyrovision-container in docker exec's environment:")
        test_exec_env(tmp)
        print("the owner's sitting script:")
        test_sitting(tmp)
        test_sitting_ci(tmp)
        print("what a tester may get:")
        test_privacy()
    print("all passed" if not failed else f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
