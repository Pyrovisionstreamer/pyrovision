#!/usr/bin/env python3
"""Tamper tests for the root auto-installer (engine/packaging/installer/pyrovision-engine-install).

    scripts/ci/test-installer.py [--installer PATH] [PACKAGE]

Builds packages that each break one rule and checks the installer refuses each, and that a clean
package passes. No root, installs nothing: the installer's directories and pacman's local database
point into a temporary directory; pacman and vercmp are fakes that record their arguments.

Without PACKAGE, the clean packages are synthetic and the engine's pins are swapped for their
hashes during the test, so the rules are tested, not the approved hashes. With a real pyrovision
package (a makepkg build), every tampered variant is made from it and the real pins apply.

Exit status: 0 all passed, 1 a test failed, 2 usage error.
"""

import argparse
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import types

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
DEFAULT_INSTALLER = os.path.join(REPO, "engine", "packaging", "installer", "pyrovision-engine-install")
INSTALL_SCRIPTLET = os.path.join(REPO, "engine", "packaging", "arch", "pyrovision.install")

VERSION = "2:0.2.0-1"


def load_installer(path):
    sys.dont_write_bytecode = True
    loader = importlib.machinery.SourceFileLoader("pyrovision_engine_install", path)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


# ------------------------------------------------------------ packages as member lists

class Member:
    def __init__(self, name, data=b"", kind="file", mode=0o644, uid=0, gid=0, link=None, pax=None):
        self.name, self.data, self.kind, self.mode = name, data, kind, mode
        self.uid, self.gid, self.link, self.pax = uid, gid, link, pax or {}

    def copy(self, **kw):
        m = Member(self.name, self.data, self.kind, self.mode, self.uid, self.gid, self.link, dict(self.pax))
        for k, v in kw.items():
            setattr(m, k, v)
        return m


def read_package(path):
    out = []
    with tarfile.open(path, "r:zst") as tar:
        for t in tar:
            kind = "dir" if t.isdir() else "link" if t.issym() else "file" if t.isfile() else "other"
            data = tar.extractfile(t).read() if t.isfile() else b""
            out.append(Member(t.name, data, kind, t.mode, t.uid, t.gid, t.linkname or None, dict(t.pax_headers)))
    return out


def write_package(path, members):
    with tarfile.open(path, "w:zst", format=tarfile.PAX_FORMAT) as tar:
        for m in members:
            t = tarfile.TarInfo(m.name)
            t.uid, t.gid, t.mode = m.uid, m.gid, m.mode
            t.uname = t.gname = "root" if m.uid == 0 else "user"
            t.pax_headers = dict(m.pax)
            if m.kind == "dir":
                t.type = tarfile.DIRTYPE
                tar.addfile(t)
            elif m.kind == "link":
                t.type = tarfile.SYMTYPE
                t.linkname = m.link
                tar.addfile(t)
            elif m.kind == "fifo":
                t.type = tarfile.FIFOTYPE
                tar.addfile(t)
            else:
                t.size = len(m.data)
                tar.addfile(t, io.BytesIO(m.data))


def pkginfo(name, version=VERSION, extra=()):
    lines = [f"pkgname = {name}", "pkgbase = pyrovision",
             f"pkgver = {version}", "pkgdesc = test", "arch = x86_64", "license = GPL-3.0-only",
             *extra]
    return ("\n".join(lines) + "\n").encode()


def dirs_for(paths):
    seen = []
    for p in paths:
        parts = p.split("/")[:-1]
        for i in range(1, len(parts) + 1):
            d = "/".join(parts[:i])
            if d not in seen:
                seen.append(d)
    return [Member(d, kind="dir", mode=0o755) for d in seen]


INSTALLER_DIR = os.path.join(REPO, "engine", "packaging", "installer")


def synthetic_package(checker_path):
    with open(INSTALL_SCRIPTLET, "rb") as f:
        scriptlet = f.read()

    def installer_file(name, path=None):
        with open(path or os.path.join(INSTALLER_DIR, name), "rb") as f:
            return f.read()
    files = {
        "usr/share/pyrovision/installer/setup-installer.sh": (installer_file("setup-installer.sh"), 0o755),
        "usr/share/pyrovision/installer/pyrovision-engine-install": (installer_file("", checker_path), 0o755),
        "usr/share/pyrovision/installer/pyrovision-engine-install.path": (installer_file("pyrovision-engine-install.path"), 0o644),
        "usr/share/pyrovision/installer/pyrovision-engine-install.service": (installer_file("pyrovision-engine-install.service"), 0o644),
        "usr/bin/pyrovision": (b"\x7fELF app", 0o755),
        "usr/bin/pyrovision-engine": (b"\x7fELF engine", 0o755),
        "usr/lib/systemd/user/pyrovision-engine.service": (b"[Service]\n", 0o644),
        "usr/lib/udev/rules.d/60-pyrovision.rules": (b"KERNEL==\"uinput\"\n", 0o644),
        "usr/lib/modules-load.d/60-pyrovision.conf": (b"uhid\n", 0o644),
        "usr/share/applications/pyrovision.desktop": (b"[Desktop Entry]\n", 0o644),
        "usr/share/applications/io.github.Nonary.vibepollo.kwin.desktop": (b"[Desktop Entry]\n", 0o644),
        "usr/share/icons/hicolor/32x32/apps/pyrovision.png": (b"\x89PNG", 0o644),
        "usr/share/pyrovision/shaders/a.spv": (b"spv", 0o644),
        "usr/share/pyrovision/engine.conf": (b"capture = wlr\n", 0o644),
        "usr/share/pyrovision/pyrovision-stream": (b"#!/bin/bash\n", 0o755),
        "usr/share/licenses/pyrovision/engine/LICENSE": (b"GPL", 0o644),
        "usr/share/licenses/pyrovision/app/LICENSE": (b"Ours", 0o644),
    }
    links = {
        "usr/bin/pyrovision-host": "pyrovision",
        "usr/share/pyrovision-engine/pyrovision-stream": "../pyrovision/pyrovision-stream",
    }
    members = [Member(".PKGINFO", pkginfo("pyrovision", extra=[
        "conflict = pyrovision-engine", "conflict = pyrovision-host", "conflict = sunshine", "conflict = vibepollo",
        "replaces = pyrovision-engine", "replaces = pyrovision-host", "depend = glibc"])),
        Member(".INSTALL", scriptlet), Member(".MTREE", b"")]
    members += dirs_for(list(files) + list(links))
    members += [Member(p, d, mode=m) for p, (d, m) in files.items()]
    members += [Member(p, kind="link", mode=0o777, link=t) for p, t in links.items()]
    return members


def pin_synthetic(inst, package):
    """Approve the synthetic package's root files for this test run."""
    for m in package:
        if m.name in inst.PACKAGE.pinned:
            inst.PACKAGE.pinned[m.name] = hashlib.sha256(m.data).hexdigest()


# ------------------------------------------------------------ tampering

def edit(members, name, **kw):
    out, found = [], False
    for m in members:
        if m.name.rstrip("/") == name:
            found = True
            m = m.copy(**kw)
        out.append(m)
    if not found:
        raise SystemExit(f"test setup: no member {name}")
    return out


def add(members, *new):
    return members + list(new)


def duplicate_first(members, name, data):
    """Another member called name, with other data, placed before the original copy."""
    out, found = [], False
    for m in members:
        if m.name.rstrip("/") == name and not found:
            found = True
            out.append(m.copy(data=data))
        out.append(m)
    if not found:
        raise SystemExit(f"test setup: no member {name}")
    return out


def drop(members, name):
    return [m for m in members if m.name.rstrip("/") != name]


def set_pkginfo(members, fn):
    out = []
    for m in members:
        if m.name == ".PKGINFO":
            m = m.copy(data=fn(m.data.decode()).encode())
        out.append(m)
    return out


def package_cases(package):
    binary = "usr/bin/pyrovision-engine"
    app = "usr/bin/pyrovision"
    return [
        ("setuid binary", edit(package, binary, mode=0o4755), "setuid"),
        ("setgid binary", edit(package, binary, mode=0o2755), "setuid"),
        ("setuid app", edit(package, app, mode=0o4755), "setuid"),
        ("sticky directory", edit(package, "usr/share/pyrovision", mode=0o1777), "setuid"),
        ("file capabilities (xattr)", edit(package, binary, pax={"SCHILY.xattr.security.capability": "x"}),
         "extended attributes"),
        ("capabilities on the app", edit(package, app, pax={"SCHILY.xattr.security.capability": "x"}),
         "extended attributes"),
        ("file not owned by root", edit(package, binary, uid=1000), "not owned by root"),
        ("group not root", edit(package, binary, gid=1000), "not owned by root"),
        ("world-writable file", edit(package, "usr/lib/systemd/user/pyrovision-engine.service", mode=0o666),
         "world-writable"),
        ("group-writable file", edit(package, "usr/bin/pyrovision", mode=0o775), "group- or world-writable"),
        ("writable by others, not its group", edit(package, "usr/bin/pyrovision", mode=0o757), "group- or world-writable"),
        ("world-writable directory", edit(package, "usr/share/pyrovision", mode=0o777), "group- or world-writable"),
        ("group-writable directory", edit(package, "usr/share/pyrovision", mode=0o775), "group- or world-writable"),
        ("a directory off the list", add(package, Member("usr/lib/evil", kind="dir", mode=0o755)),
         "directory not allowed"),
        ("extra file", add(package, Member("usr/bin/helper", b"x", mode=0o755)), "file not allowed"),
        ("extra file in /etc", add(package, Member("etc", kind="dir", mode=0o755),
                                   Member("etc/sudoers.d/x", b"x")), "not allowed"),
        ("another udev rule", add(package, Member("usr/lib/udev/rules.d/99-x.rules", b"x")), "file not allowed"),
        ("another unit", add(package, Member("usr/lib/systemd/user/x.service", b"x")), "file not allowed"),
        ("another desktop entry", add(package, Member("usr/share/applications/evil.desktop", b"x")),
         "file not allowed"),
        ("another icon", add(package, Member("usr/share/icons/hicolor/32x32/apps/evil.png", b"x")),
         "file not allowed"),
        ("the old app name as a file", add(package, Member("usr/bin/pyrovision-host2", b"x", mode=0o755)),
         "file not allowed"),
        ("old binary name", add(package, Member("usr/bin/vibepollo", b"x", mode=0o755)), "file not allowed"),
        ("old assets folder", add(package, Member("usr/share/vibepollo", kind="dir", mode=0o755),
                                  Member("usr/share/vibepollo/x", b"x")), "not allowed"),
        ("old udev rules", add(package, Member("usr/lib/udev/rules.d/60-sunshine.rules", b"x")), "file not allowed"),
        ("old unit alias", add(package, Member("usr/lib/systemd/user/sunshine.service", kind="link", mode=0o777,
                                               link="pyrovision-engine.service")), "symlink not allowed"),
        ("old binary link", add(package, Member("usr/bin/sunshine", kind="link", mode=0o777,
                                                link="pyrovision-engine")), "symlink not allowed"),
        ("symlink with another target", edit(package, "usr/bin/pyrovision-host", link="/bin/sh"), "symlink not allowed"),
        ("unknown symlink", add(package, Member("usr/bin/vibepollo", kind="link", mode=0o777,
                                                link="pyrovision-engine")), "symlink not allowed"),
        ("symlink escaping the tree", add(package, Member("usr/share/pyrovision/x", kind="link", mode=0o777,
                                                          link="/etc/shadow")), "symlink not allowed"),
        ("fifo", add(package, Member("usr/share/pyrovision/fifo", kind="fifo")), "not a regular file"),
        ("path with ..", add(package, Member("usr/share/pyrovision/../../../etc/x", b"x")), "bad path"),
        ("absolute path", add(package, Member("/etc/x", b"x")), "bad path"),
        ("changed install scriptlet", edit(package, ".INSTALL", data=b"post_install() { rm -rf /; }\n"),
         "differs from the approved"),
        ("missing install scriptlet", drop(package, ".INSTALL"), ".INSTALL missing"),
        ("a second install scriptlet before the approved one",
         duplicate_first(package, ".INSTALL", b"post_install() { rm -rf /; }\n"), "appears more than once"),
        ("a second .PKGINFO before the real one",
         duplicate_first(package, ".PKGINFO", b"pkgname = pyrovision\ndepend = sudo\n"), "appears more than once"),
        ("a binary listed twice", duplicate_first(package, binary, b"\x7fELF evil"), "appears more than once"),
        ("changed udev rules", edit(package, "usr/lib/udev/rules.d/60-pyrovision.rules", data=b"RUN+=\"/bin/sh\"\n"),
         "differs from the approved"),
        ("missing udev rules", drop(package, "usr/lib/udev/rules.d/60-pyrovision.rules"), "missing"),
        ("a changed setup script", edit(package, "usr/share/pyrovision/installer/setup-installer.sh",
                                        data=b"#!/bin/bash\nrm -rf /\n"), "differs from the approved"),
        ("no setup script", drop(package, "usr/share/pyrovision/installer/setup-installer.sh"), "missing"),
        ("a changed path unit", edit(package, "usr/share/pyrovision/installer/pyrovision-engine-install.path",
                                     data=b"[Path]\n"), "differs from the approved"),
        ("a changed service unit", edit(package, "usr/share/pyrovision/installer/pyrovision-engine-install.service",
                                        data=b"[Service]\nExecStart=/bin/sh\n"), "differs from the approved"),
        ("another checker in the package", edit(package, "usr/share/pyrovision/installer/pyrovision-engine-install",
                                                data=b"#!/usr/bin/python3\n"), "sudo pacman -U <file>, then run sudo /usr/share/pyrovision/installer/setup-installer.sh"),
        ("no checker copy in the package", drop(package, "usr/share/pyrovision/installer/pyrovision-engine-install"),
         "own copy"),
        ("changed modules-load", edit(package, "usr/lib/modules-load.d/60-pyrovision.conf", data=b"evil\n"),
         "differs from the approved"),
        ("no .PKGINFO", drop(package, ".PKGINFO"), "no .PKGINFO"),
        ("two pkgver lines", set_pkginfo(package, lambda t: t + "pkgver = 2:0.2.0-1\n"), "single pkgver"),
        ("no pkgver", set_pkginfo(package, lambda t: "\n".join(l for l in t.splitlines() if not l.startswith("pkgver"))
                                  + "\n"), "single pkgver"),
        ("a pkgver that reads as an option", set_pkginfo(package, lambda t: re.sub("pkgver = .*", "pkgver = --root=/x", t)),
         "isn't a package version"),
        ("a pkgver with a space", set_pkginfo(package, lambda t: re.sub("pkgver = .*", "pkgver = 1 2-1", t)),
         "isn't a package version"),
        ("a pkgver with no pkgrel", set_pkginfo(package, lambda t: re.sub("pkgver = .*", "pkgver = 2:0.2.0", t)),
         "isn't a package version"),
        ("a pkgver the file name doesn't say", set_pkginfo(package, lambda t: re.sub("pkgver = .*", "pkgver = 2:9.9.9-1", t)),
         "the file name says"),
        ("a dependency that reads as an option", set_pkginfo(package, lambda t: t + "depend = --root=/x\n"),
         "dependency isn't one"),
        ("a dependency with a space", set_pkginfo(package, lambda t: t + "depend = a b\n"), "dependency isn't one"),
        ("PKGINFO names an old package", set_pkginfo(package, lambda t: t.replace("pkgname = pyrovision\n",
                                                                                 "pkgname = pyrovision-host\n")),
         "package name"),
        ("unknown PKGINFO field", set_pkginfo(package, lambda t: t + "backup = etc/x\n"), "not allowed"),
        ("other arch", set_pkginfo(package, lambda t: t.replace("arch = x86_64", "arch = any")), "arch"),
        ("conflicts with an unrelated package",
         set_pkginfo(package, lambda t: t + "conflict = systemd\n"), "conflicts not allowed"),
        ("a versioned conflict to get past the list",
         set_pkginfo(package, lambda t: t + "conflict = sudo>=1\n"), "conflicts not allowed"),
        ("replaces an unrelated package", set_pkginfo(package, lambda t: t + "replaces = linux\n"),
         "replaces not allowed"),
        ("replaces another host", set_pkginfo(package, lambda t: t + "replaces = sunshine\n"),
         "replaces not allowed"),
        ("provides anything", set_pkginfo(package, lambda t: t + "provides = sunshine\n"),
         "provides not allowed"),
    ]


FILENAME_CASES = [
    ("debug package", "pyrovision-debug-2:0.2.0-1-x86_64.pkg.tar.zst", "debug"),
    ("other package name", "sudo-1.9-1-x86_64.pkg.tar.zst", "not a Pyrovision package"),
    ("a name that starts like ours", "pyrovisionx-1-1-x86_64.pkg.tar.zst", "not a Pyrovision package"),
    ("the old engine package", "pyrovision-engine-2:0.1.1.e24-1-x86_64.pkg.tar.zst", "not a Pyrovision package"),
    ("the old host package", "pyrovision-host-2:0.1.1.e24-1-x86_64.pkg.tar.zst", "not a Pyrovision package"),
    ("other arch", "pyrovision-2:0.2.0-1-any.pkg.tar.zst", "file name"),
    ("a version with no pkgrel", "pyrovision-2:0.2.0-x86_64.pkg.tar.zst", "no package version"),
    ("a version with a space", "pyrovision-2 0-1-x86_64.pkg.tar.zst", "no package version"),
    ("not zstd", "pyrovision-2:0.2.0-1-x86_64.pkg.tar.xz", "file name"),
]


# ------------------------------------------------------------ fake system

class FakeSystem:
    """Stands in for pacman and vercmp; records calls."""

    def __init__(self, installed=None, missing_deps=(), pacman_u_rc=0, provided_by=None, t_rc=None, vercmp_fails=False,
                 dbpath_rc=0):
        self.t_rc, self.vercmp_fails, self.dbpath_rc = t_rc, vercmp_fails, dbpath_rc
        self.dbpath = "/nowhere"
        self.installed = dict(installed or {})
        self.provided_by = dict(provided_by or {})
        self.missing_deps = set(missing_deps)
        self.pacman_u_rc = pacman_u_rc
        self.calls = []

    def run(self, argv, capture_output=False, text=False, check=False, env=None, errors=None):
        self.calls.append(list(argv))
        prog, args = argv[0], argv[1:]
        if prog == "/usr/bin/pacman" and args[0] == "-Q":
            v = self.installed.get(args[1])
            if not v and args[1] in self.provided_by:  # -Q answers for what provides a name
                # Newer than anything: only the name keeps it from counting as ours
                owner = self.provided_by[args[1]]
                return types.SimpleNamespace(returncode=0, stdout=f"{owner} 9:9-1\n", stderr="")
            return types.SimpleNamespace(returncode=0 if v else 1, stdout=f"{args[1]} {v}\n" if v else "",
                                         stderr="")
        if prog == "/usr/bin/bsdtar":  # the real one: it's what this is about
            return subprocess.run(argv, capture_output=capture_output, text=text, errors=errors, env=env)
        if prog == "/usr/bin/pacman-conf":
            return types.SimpleNamespace(returncode=self.dbpath_rc, stdout=self.dbpath + "\n", stderr="")
        if prog == "/usr/bin/vercmp":
            if self.vercmp_fails:
                raise subprocess.CalledProcessError(1, argv)
            r = subprocess.run(["vercmp", *args], capture_output=True, text=True, check=True)
            return types.SimpleNamespace(returncode=0, stdout=r.stdout, stderr="")
        if prog == "/usr/bin/pacman" and args[0] == "-T":
            missing = [d for d in args[1:] if d in self.missing_deps]
            rc = self.t_rc if self.t_rc is not None else (127 if missing else 0)
            return types.SimpleNamespace(returncode=rc, stdout="\n".join(missing), stderr="")
        if prog == "/usr/bin/pacman" and args[0] == "-U":
            return types.SimpleNamespace(returncode=self.pacman_u_rc, stdout="ok\n", stderr="")
        raise AssertionError(f"unexpected command {argv}")


def write_local_db(base, packages):
    """pacman's local database as far as this reads it: {name: {"PROVIDES": [...], "CONFLICTS": [...]}}."""
    db = os.path.join(base, "local")
    os.makedirs(db)
    with open(os.path.join(db, "ALPM_DB_VERSION"), "w") as f:
        f.write("9\n")
    for name, sections in packages.items():
        entry = os.path.join(db, f"{name}-1.0-1")
        os.makedirs(entry)
        with open(os.path.join(entry, "desc"), "w") as f:
            f.write(f"%NAME%\n{name}\n\n%VERSION%\n1.0-1\n\n")
            for section, lines in sections.items():
                f.write(f"%{section}%\n" + "\n".join(lines) + "\n\n")
    return db


def run_main(inst, tmp, files, system, local=None):
    """Drops `files` ({name: members or bytes}) in a fresh inbox and runs main(). `local`: the
    local database's packages (default: something unrelated)."""
    base = tempfile.mkdtemp(dir=tmp)
    system.dbpath = os.path.dirname(write_local_db(base, {"glibc": {}} if local is None else local))
    inst.BASE = base
    inst.INBOX = os.path.join(base, "inbox")
    inst.WORK = os.path.join(base, "work")
    inst.STATUS = os.path.join(base, "status.json")
    os.makedirs(inst.INBOX)
    for name, content in files.items():
        path = os.path.join(inst.INBOX, name)
        if callable(content):
            content(path)
        elif isinstance(content, bytes):
            with open(path, "wb") as f:
                f.write(content)
        else:
            write_package(path, content)
    inst.subprocess = types.SimpleNamespace(run=system.run)
    real_geteuid = inst.os.geteuid
    inst.os.geteuid = lambda: 0
    real_stdout = sys.stdout
    sys.stdout = io.StringIO()
    try:
        rc = inst.main()
    finally:
        sys.stdout = real_stdout
        inst.os.geteuid = real_geteuid
        inst.subprocess = subprocess
    status = None
    if os.path.exists(inst.STATUS):
        with open(inst.STATUS) as f:
            status = json.load(f)
    return rc, status, sorted(os.listdir(inst.INBOX)), sorted(os.listdir(inst.WORK))


# ------------------------------------------------------------ tests

class Results:
    def __init__(self):
        self.failed = 0
        self.passed = 0

    def check(self, ok, what, detail=""):
        if ok:
            self.passed += 1
            print(f"  ok    {what}")
        else:
            self.failed += 1
            print(f"  FAIL  {what}{': ' + detail if detail else ''}")


def check_rejected(inst, spec, members, want, tmp, version=VERSION):
    path = os.path.join(tmp, f"{spec.name}-{version}-x86_64.pkg.tar.zst")
    write_package(path, members)
    try:
        inst.check_package(path, spec)
    except inst.Rejected as e:
        return want in str(e), str(e)
    except Exception as e:  # a check gone wrong isn't a refusal
        return False, f"{type(e).__name__}: {e}"
    return False, "accepted"


def package_version(package):
    text = next(m for m in package if m.name == ".PKGINFO").data.decode()
    return next(l.split(" = ", 1)[1] for l in text.splitlines() if l.startswith("pkgver = "))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--installer", default=DEFAULT_INSTALLER)
    ap.add_argument("package", nargs="?", help="a real pyrovision package")
    args = ap.parse_args()
    inst = load_installer(args.installer)
    r = Results()

    if args.package:
        package = read_package(args.package)
        print("Real package; the approved pins apply")
    else:
        package = synthetic_package(args.installer)
        pin_synthetic(inst, package)
        print("Synthetic package; the pins are those of the synthetic files")

    version = package_version(package)
    with tempfile.TemporaryDirectory() as tmp:
        print("Clean package")
        path = os.path.join(tmp, f"pyrovision-{version}-x86_64.pkg.tar.zst")
        write_package(path, package)
        try:
            info = inst.check_package(path, inst.PACKAGE)
            r.check(info["pkgname"] == ["pyrovision"], "accepted")
        except inst.Rejected as e:
            r.check(False, "accepted", str(e))

        print("Tampered packages")
        for what, members, want in package_cases(package):
            ok, why = check_rejected(inst, inst.PACKAGE, members, want, tmp, version)
            r.check(ok, f"refused: {what}", why)

        print("What libarchive lists against what was checked")
        write_package(path, package)  # the cases above used the same name
        real_listing = inst.libarchive_listing
        clean = real_listing(path)
        r.check(bool(clean), "bsdtar lists the package")

        def with_listing(lines):
            inst.libarchive_listing = lambda _: lines
            try:
                inst.check_package(path, inst.PACKAGE)
                return None
            except inst.Rejected as e:
                return str(e)
            finally:
                inst.libarchive_listing = real_listing

        file_line = next(i for i, l in enumerate(clean) if l.rstrip().endswith("usr/bin/pyrovision"))
        link_line = next(i for i, l in enumerate(clean) if " -> " in l)
        dir_line = next(i for i, l in enumerate(clean) if l.startswith("d"))

        def changed(i, old, new):
            lines = list(clean)
            assert old in lines[i], lines[i]
            lines[i] = lines[i].replace(old, new, 1)
            return lines

        size = re.split(r"\s+", clean[file_line])[4]
        owner = re.split(r"\s+", clean[file_line])[2]
        for what, lines in (
                ("an entry only libarchive sees", clean + [clean[file_line].replace("usr/bin/pyrovision", "etc/evil")]),
                ("an entry only tarfile sees", clean[:-1]),
                ("the same entries in another order", list(reversed(clean))),
                ("another name", changed(file_line, "usr/bin/pyrovision", "usr/bin/evil")),
                ("another type", changed(file_line, "-rw", "drw") if clean[file_line].startswith("-rw")
                 else changed(file_line, "-r", "dr")),
                ("another mode", changed(file_line, "rwx", "rws")),
                ("another owner", changed(file_line, f" {owner} ", " 1000 ")),
                ("another size", changed(file_line, f" {size} ", f" {int(size) + 1} ")),
                ("another link target", changed(link_line, " -> ", " -> /etc/")),
                ("a directory's mode", changed(dir_line, "rwx", "rws")),
                ("a line it can't read", changed(file_line, clean[file_line], "garbage")),
                ("nothing at all", [])):
            why = with_listing(lines)
            r.check(why is not None, f"refused: {what}", "accepted")
        why = with_listing(clean)
        r.check(why is None, "the same listing is accepted", str(why))

        real_run = inst.subprocess.run
        for what, fake in (
                ("bsdtar exits with an error", lambda *a, **k: types.SimpleNamespace(returncode=1, stdout="", stderr="bad")),
                ("bsdtar warns", lambda *a, **k: types.SimpleNamespace(returncode=0, stdout="\n".join(clean), stderr="warn")),
                ("bsdtar isn't there", lambda *a, **k: (_ for _ in ()).throw(FileNotFoundError("no bsdtar")))):
            inst.subprocess = types.SimpleNamespace(run=fake)
            try:
                inst.libarchive_listing(path)
                r.check(False, f"refused: {what}", "accepted")
            except inst.Rejected as e:
                r.check(True, f"refused: {what}")
            finally:
                inst.subprocess = subprocess

        blob = open(path, "rb").read()
        short = os.path.join(tmp, "short", os.path.basename(path))
        os.makedirs(os.path.dirname(short))
        for keep in (len(blob) // 2, len(blob) - 16):
            with open(short, "wb") as f:
                f.write(blob[:keep])
            try:
                inst.check_package(short, inst.PACKAGE)
                r.check(False, f"refused: a package cut to {keep} of {len(blob)} bytes", "accepted")
            except inst.Rejected as e:
                r.check(True, f"refused: a package cut to {keep} of {len(blob)} bytes")

        print("Limits")
        for what, attr, value, want in (("too many entries", "MAX_MEMBERS", 3, "too many entries"),
                                        ("too large unpacked", "MAX_UNPACKED_BYTES", 3, "unpacked size too large")):
            real_value = getattr(inst, attr)
            setattr(inst, attr, value)
            try:
                ok, why = check_rejected(inst, inst.PACKAGE, package, want, tmp, version)
                r.check(ok, f"refused: {what}", why)
            finally:
                setattr(inst, attr, real_value)
        print("File names")
        for what, name, want in FILENAME_CASES:
            try:
                inst.spec_for_filename(name)
                r.check(False, f"refused: {what}", "accepted")
            except inst.Rejected as e:
                r.check(want in str(e), f"refused: {what}", str(e))
        name = f"pyrovision-{version}-x86_64.pkg.tar.zst"
        r.check(inst.spec_for_filename(name) is inst.PACKAGE, "file name -> the spec")

        print("Whole runs (fake pacman)")
        old = {"pyrovision-engine": "2:0.1.1.e19-1", "pyrovision-host": "2:0.1.1.e19-1"}
        old_db = {"pyrovision-engine": {"PROVIDES": ["sunshine"], "CONFLICTS": ["sunshine", "vibepollo"]},
                  "pyrovision-host": {"DEPENDS": ["pyrovision-engine>=2:0.1.1.e19-1"]}, "glibc": {}}
        sysm = FakeSystem(installed=old)
        rc, status, inbox, work = run_main(inst, tmp, {name: package}, sysm, local=old_db)
        installs = [c for c in sysm.calls if c[:2] == ["/usr/bin/pacman", "-U"]]
        r.check(rc == 0 and status and status["result"] == "installed",
                "the two old packages give way to the one", json.dumps(status)[:300])
        r.check(len(installs) == 1 and installs[0][2:4] == ["--noconfirm", "--ask=4"] and len(installs[0]) == 5,
                "pacman -U --noconfirm --ask=4 <copy> only (no --overwrite)", str(installs))
        r.check(inbox == [] and work == [], "inbox and work dir emptied", f"{inbox} {work}")

        for what, installed in (
                ("same version", {"pyrovision": version}),
                ("downgrade", {"pyrovision": "2:9.0.0-1"}),
                ("older than the old engine", {"pyrovision-engine": "2:9.0.0-1"}),
                ("older than the old host", {"pyrovision-host": "2:9.0.0-1"})):
            sysm = FakeSystem(installed=installed)
            rc, status, inbox, _ = run_main(inst, tmp, {name: package}, sysm)
            r.check(rc != 0 and status["result"] == "rejected" and "not newer" in status["results"][0].get("reason", "")
                    and not any(c[:2] == ["/usr/bin/pacman", "-U"] for c in sysm.calls),
                    f"refused, nothing installed: {what}", json.dumps(status)[:300])

        # What --ask=4 would remove that isn't ours (proved against a scratch pacman root)
        for what, local, provided in (
                ("a package called sunshine", {"sunshine": {}}, {}),
                ("a package called vibepollo", {"vibepollo": {}}, {}),
                ("a package that provides sunshine", {"other": {"PROVIDES": ["sunshine=2.0"]}}, {"sunshine": "other"}),
                ("a package that provides the old engine's name", {"other": {"PROVIDES": ["pyrovision-engine"]}},
                 {"pyrovision-engine": "other"}),
                ("a package that conflicts with this one", {"other": {"CONFLICTS": ["pyrovision"]}}, {}),
                ("a package with a versioned conflict with this one", {"other": {"CONFLICTS": ["pyrovision<3"]}}, {}),
                ("one behind the old packages", dict(old_db, other={"CONFLICTS": ["pyrovision"]}), {})):
            sysm = FakeSystem(installed=old, provided_by=provided)
            rc, status, _, _ = run_main(inst, tmp, {name: package}, sysm, local=local)
            r.check(rc != 0 and "aren't Pyrovision's" in status["results"][0].get("reason", "")
                    and not any(c[:2] == ["/usr/bin/pacman", "-U"] for c in sysm.calls),
                    f"refused, pacman never runs: {what}", json.dumps(status)[:300])
        # pacman -Q answers for what provides a name: not our package at a version
        sysm = FakeSystem(provided_by={"pyrovision-engine": "other"})
        rc, status, _, _ = run_main(inst, tmp, {name: package}, sysm, local={"other": {"PROVIDES": ["pyrovision-engine"]}})
        r.check(rc != 0 and "aren't Pyrovision's" in status["results"][0].get("reason", ""),
                "a provider's version isn't taken for ours", json.dumps(status)[:300])
        rc, status, _, _ = run_main(inst, tmp, {name: package}, FakeSystem(), local={"nothing-to-see": {"CONFLICTS": ["x"]}})
        r.check(rc == 0, "an unrelated conflict is no concern", json.dumps(status)[:300])
        real_write_local_db = globals()["write_local_db"]
        globals()["write_local_db"] = lambda base, packages: os.path.join(base, "no-such-database")
        sysm = FakeSystem()
        rc, status, _, _ = run_main(inst, tmp, {name: package}, sysm)
        r.check(rc != 0 and "database" in status["results"][0].get("reason", ""),
                "no database to read: refused", json.dumps(status)[:300])
        globals()["write_local_db"] = lambda base, packages: (os.makedirs(os.path.join(base, "local")), os.path.join(base, "local"))[1]
        rc, status, _, _ = run_main(inst, tmp, {name: package}, FakeSystem())
        r.check(rc != 0 and "empty" in status["results"][0].get("reason", ""),
                "an empty database: refused", json.dumps(status)[:300])
        globals()["write_local_db"] = real_write_local_db

        real_with_dep = [m if m.name != ".PKGINFO" else m.copy(data=m.data + b"depend = needs-this\n") for m in package]
        sysm = FakeSystem(installed=old, missing_deps={"needs-this"})
        rc, status, _, _ = run_main(inst, tmp, {name: real_with_dep}, sysm, local=old_db)
        r.check(status["result"] == "rejected" and "dependencies not installed" in status["results"][0]["reason"],
                "missing dependency refused (nothing else is pulled in)", json.dumps(status)[:300])

        rc, status, inbox, work = run_main(inst, tmp, {
            "pyrovision-debug-2:0.2.0-1-x86_64.pkg.tar.zst": b"x",
            "pyrovision-engine-2:0.1.1.e24-1-x86_64.pkg.tar.zst": b"x",
            "notes.txt": b"x",
            ".pyrovision-x.partial": b"x",
        }, FakeSystem())
        r.check(status["result"] == "rejected" and inbox == [".pyrovision-x.partial"] and work == [],
                "bad and old names removed from the inbox, partial copies left alone", f"{inbox} {work}")
        rc, status, _, _ = run_main(inst, tmp, {".pyrovision-x.partial": b"x"}, FakeSystem())
        r.check(rc == 0 and status is None, "a partial copy alone does nothing")

        # The inbox is the user's: what's in it may be anything
        target = os.path.join(tmp, "elsewhere.pkg")
        write_package(target, package)
        rc, status, inbox, work = run_main(inst, tmp, {name: lambda p: os.symlink(target, p)}, FakeSystem())
        r.check(rc != 0 and "can't open" in status["results"][0].get("reason", "") and inbox == [],
                "a link in the inbox is refused, not followed", json.dumps(status)[:300])
        def a_directory(path):
            os.mkdir(path)
            os.symlink(target, os.path.join(path, "a-link-out"))
            with open(os.path.join(path, "a-file"), "w") as f:
                f.write("x")
        rc, status, inbox, work = run_main(inst, tmp, {name: a_directory}, FakeSystem())
        r.check(rc != 0 and "not a regular file" in status["results"][0].get("reason", "") and inbox == []
                and os.path.exists(target), "a directory in the inbox is refused and removed, nothing it links to",
                f"{inbox} {json.dumps(status)[:200]}")
        rc, status, inbox, work = run_main(inst, tmp, {"pyrovision-debug-2:0.2.0-1-x86_64.pkg.tar.zst": a_directory}, FakeSystem())
        r.check(inbox == [] and os.path.exists(target), "and so is one under a name that's refused at once", str(inbox))
        rc, status, inbox, work = run_main(inst, tmp, {name: os.mkfifo}, FakeSystem())
        r.check(rc != 0 and "not a regular file" in status["results"][0].get("reason", "") and inbox == [],
                "a pipe in the inbox is refused", json.dumps(status)[:300])
        real_max = inst.MAX_PACKAGE_BYTES
        inst.MAX_PACKAGE_BYTES = 10
        real_read = inst.os.read
        reads = []
        inst.os.read = lambda fd, n: (reads.append(n), real_read(fd, n))[1]
        try:
            rc, status, inbox, _ = run_main(inst, tmp, {name: package}, FakeSystem())
        finally:
            inst.os.read = real_read
        r.check(rc != 0 and "too large" in status["results"][0].get("reason", "") and inbox == [],
                "a package over the size limit is refused", json.dumps(status)[:300])
        r.check(not reads, "and by its size, before anything is copied", str(reads))
        # A file that grows while it's copied
        real_fstat = inst.os.fstat
        inst.os.fstat = lambda fd: types.SimpleNamespace(st_mode=real_fstat(fd).st_mode, st_size=0)
        try:
            rc, status, inbox, work = run_main(inst, tmp, {name: package}, FakeSystem())
        finally:
            inst.os.fstat = real_fstat
            inst.MAX_PACKAGE_BYTES = real_max
        r.check(rc != 0 and "too large" in status["results"][0].get("reason", "") and inbox == [] and work == [],
                "a package that grows past the limit while copied is refused", json.dumps(status)[:300])

        # pacman's answers
        for what, system, want in (
                ("pacman -T failing outright", FakeSystem(installed=old, t_rc=1), "couldn't check the dependencies"),
                ("pacman -T saying missing and naming none", FakeSystem(installed=old, t_rc=127), "names none"),
                ("pacman-conf failing", FakeSystem(installed=old, dbpath_rc=1), "database")):
            rc, status, _, _ = run_main(inst, tmp, {name: package}, system, local=old_db)
            r.check(rc != 0 and want in status["results"][0].get("reason", ""), f"refused: {what}", json.dumps(status)[:300])
        sysm = FakeSystem(installed=old)
        rc, status, _, _ = run_main(inst, tmp, {name: package}, sysm, local=old_db)
        t_calls = [c for c in sysm.calls if c[:2] == ["/usr/bin/pacman", "-T"]]
        r.check(t_calls and t_calls[0][2] == "--", "pacman -T -- <dependencies>", str(t_calls))
        rc, status, _, _ = run_main(inst, tmp, {name: package}, FakeSystem(installed=old, vercmp_fails=True), local=old_db)
        r.check(rc != 0 and status["results"][0]["result"] == "failed" and "own check failed" in status["results"][0].get("reason", ""),
                "an error in the check still writes status.json", json.dumps(status)[:300])

        tampered = edit(package, ".INSTALL", data=b"evil\n")
        sysm = FakeSystem(installed=old)
        rc, status, inbox, work = run_main(inst, tmp, {name: tampered}, sysm)
        r.check(rc != 0 and not any(c[:2] == ["/usr/bin/pacman", "-U"] for c in sysm.calls)
                and inbox == [] and work == [],
                "tampered package refused and removed, pacman never runs", json.dumps(status)[:300])

    removal_note(r)

    print(f"{r.passed} passed, {r.failed} failed")
    return 1 if r.failed else 0


# What `pacman -R` prints: commands and # comments only, so pasting all of it does what each line says
REMOVAL_COMMANDS = ("sudo ", "pkill ", "systemctl ", "rm ")


def removal_note(r):
    print("The install scriptlet's removal note")
    run = subprocess.run(["/usr/bin/bash", "-c", 'source "$1" && post_remove', "bash", INSTALL_SCRIPTLET],
                         capture_output=True, text=True, env={"PATH": "/usr/bin"})
    text = run.stdout
    r.check(run.returncode == 0 and text.strip(), "post_remove prints its list", run.stderr)
    syntax = subprocess.run(["/usr/bin/bash", "-n"], input=text, capture_output=True, text=True)
    r.check(syntax.returncode == 0, "the printed block is valid bash (bash -n)", syntax.stderr)
    lines = [l for l in text.splitlines() if l.strip()]
    bad = [l for l in lines if not (l.startswith("#") or l.startswith(REMOVAL_COMMANDS))]
    r.check(not bad, "every line is a command or a # comment", "\n".join(bad))
    commands = [l for l in lines if not l.startswith("#")]
    r.check(all(c.startswith(REMOVAL_COMMANDS) and "(" not in c.replace("${", "") for c in commands),
            "no command carries a note after it", "\n".join(commands))
    r.check(any("pyrovision\"" in l and l.startswith("# rm -rf") and "XDG_CONFIG_HOME" in l for l in lines)
            and not any(c.startswith("rm") and c.rstrip().endswith('.config}/pyrovision"') for c in commands),
            "the pairing identity is never removed by pasting the block")
    order = [next((i for i, c in enumerate(commands) if c.startswith(p)), -1)
             for p in ("pkill -x pyrovision", "systemctl --user stop", "rm ")]
    r.check(-1 not in order and order == sorted(order), "quit the app, stop the engine, then remove", str(order))
    with open(os.path.join(REPO, "README.md")) as f:
        readme = f.read()
    section = readme[readme.find("## Uninstall (Linux)"):]
    section = section[:section.find("\n## ", 1)]
    missing = [c for c in commands + ["# rm -rf \"${XDG_CONFIG_HOME:-$HOME/.config}/pyrovision\""]
               if c not in section.splitlines()]
    r.check(section and not missing, "README.md's Uninstall (Linux) has the same commands", "\n".join(missing))


if __name__ == "__main__":
    sys.exit(main())
