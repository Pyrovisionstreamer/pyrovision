#!/usr/bin/env python3
"""Would the root auto-installer accept this Pyrovision package?

    scripts/ci/check-engine-package.py [--installer PATH] PACKAGE...
    scripts/ci/check-engine-package.py --source-only

Loads engine/packaging/installer/pyrovision-engine-install (the file the user installs as root)
with importlib and runs its check_package() on each package, so a change the installer would reject
(a new path or symlink, a changed pinned file: .INSTALL, udev rules, modules-load file, or the
setup script and units under usr/share/pyrovision/installer) fails the build, not the install.

check_package() stops at the first problem; this also lists every path outside the allowlist and
every pinned file whose hash changed, with the new sha256, so everything needing the user's
re-approval (a sudo edit of the installed copy) is named at once.

--source-only compares the pins with their source files in engine/packaging/arch, without a
package.

Exit status: 0 accepted, 1 rejected, 2 usage or setup error.
"""

import argparse
import hashlib
import importlib.machinery
import importlib.util
import os
import sys
import tarfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
DEFAULT_INSTALLER = os.path.join(REPO, "engine", "packaging", "installer", "pyrovision-engine-install")
ARCH = os.path.join(REPO, "engine", "packaging", "arch")
INSTALLER = os.path.join(REPO, "engine", "packaging", "installer")
# Each pinned file of the package, and the repo file it must equal byte for byte
PIN_SOURCES = {
    ".INSTALL": os.path.join(ARCH, "pyrovision.install"),
    "usr/lib/udev/rules.d/60-pyrovision.rules": os.path.join(ARCH, "60-pyrovision.rules"),
    "usr/lib/modules-load.d/60-pyrovision.conf": os.path.join(ARCH, "60-pyrovision.conf"),
    "usr/share/pyrovision/installer/setup-installer.sh": os.path.join(INSTALLER, "setup-installer.sh"),
    "usr/share/pyrovision/installer/pyrovision-engine-install.path": os.path.join(INSTALLER, "pyrovision-engine-install.path"),
    "usr/share/pyrovision/installer/pyrovision-engine-install.service": os.path.join(INSTALLER, "pyrovision-engine-install.service"),
}


def load_installer(path):
    # No .py suffix, so name the loader. Importing runs only definitions (main() is behind
    # `if __name__ == "__main__"`). Write no __pycache__ next to it.
    sys.dont_write_bytecode = True
    loader = importlib.machinery.SourceFileLoader("pyrovision_engine_install", path)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    for name in ("check_package", "Rejected", "SPECS", "PACKAGE", "spec_for_filename", "METADATA",
                 "SUFFIX", "MAX_PACKAGE_BYTES"):
        if not hasattr(module, name):
            raise SystemExit(f"error: {path} has no {name}; update this script with the installer")
    return module


def survey(inst, spec, path):
    """Every reason the installer would refuse the package, not only the first."""
    problems = []
    pins = {}
    seen = set()
    with tarfile.open(path, "r:zst") as tar:
        for m in tar:
            name = m.name[2:] if m.name.startswith("./") else m.name
            name = name.rstrip("/")
            if not name:
                continue
            if name in seen:
                problems.append(f"appears more than once (the installer refuses repeated names): {name}")
            seen.add(name)
            if m.uid != 0 or m.gid != 0:
                problems.append(f"not owned by root: {name}")
            if m.mode & 0o7000:
                problems.append(f"setuid/setgid/sticky: {name}")
            if m.pax_headers and any("xattr" in k.lower() for k in m.pax_headers):
                problems.append(f"extended attributes: {name}")
            if not m.issym() and m.mode & 0o022:
                problems.append(f"group- or world-writable: {name}")
            if m.isdir():
                if name not in inst.METADATA and not spec.dir_allowed(name):
                    problems.append(f"new directory (allowlist: {spec.name} dir_trees/files): {name}")
            elif m.issym():
                if spec.links.get(name) != m.linkname:
                    problems.append(f"new or changed symlink (allowlist: {spec.name} links): {name} -> {m.linkname}")
            elif m.isfile():
                if name == ".INSTALL" and ".INSTALL" not in spec.pinned:
                    problems.append(f"install scriptlet in {spec.name}, which may not have one")
                if name not in inst.METADATA and not spec.file_allowed(name):
                    problems.append(f"new file (allowlist: {spec.name} files): {name}")
                if name in spec.pinned:
                    pins[name] = hashlib.sha256(tar.extractfile(m).read()).hexdigest()
            else:
                problems.append(f"not a regular file, directory or symlink: {name}")
    for name, digest in spec.pinned.items():
        if name not in pins:
            problems.append(f"pinned file missing: {name}")
        elif pins[name] != digest:
            problems.append(f"PIN CHANGED: {name}\n      approved sha256 {digest}\n      package  sha256 {pins[name]}")
    return problems


def check(inst, path):
    base = os.path.basename(path)
    print(f"== {base}")
    ok = True
    try:
        spec = inst.spec_for_filename(base)
    except inst.Rejected as e:
        print(f"   REJECTED: {e} (don't put this file in the inbox)")
        return False
    size = os.path.getsize(path)
    if size > inst.MAX_PACKAGE_BYTES:
        print(f"   REJECTED: {size} bytes is over the installer's MAX_PACKAGE_BYTES ({inst.MAX_PACKAGE_BYTES})")
        ok = False
    try:
        info = inst.check_package(path, spec)
        print(f"   check_package: accepted, pkgver {info['pkgver'][0]}")
    except inst.Rejected as e:
        print(f"   check_package: REJECTED: {e}")
        ok = False
    problems = survey(inst, spec, path)
    if problems:
        print("   Needs the user's re-approval (sudo edit of the installed installer) or a packaging fix:")
        for p in problems:
            print(f"    - {p}")
    return ok and not problems


def source_only(inst):
    ok = True
    if set(PIN_SOURCES) != set(inst.PACKAGE.pinned):
        print(f"The installer pins {sorted(inst.PACKAGE.pinned)}; this script knows {sorted(PIN_SOURCES)}")
        ok = False
    for pin, path in PIN_SOURCES.items():
        with open(path, "rb") as f:
            digest = hashlib.sha256(f.read()).hexdigest()
        approved = inst.PACKAGE.pinned.get(pin)
        where = os.path.relpath(path, REPO)
        if digest == approved:
            print(f"{pin} pin matches {where} ({digest})")
        else:
            print(f"PIN CHANGED: {pin} ({where})\n"
                  f"   approved sha256 {approved}\n   repo     sha256 {digest}\n"
                  "   The installer will reject every package built from this tree until the user "
                  "approves the new file.")
            ok = False
    return ok


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--installer", default=DEFAULT_INSTALLER)
    ap.add_argument("--source-only", action="store_true")
    ap.add_argument("packages", nargs="*")
    args = ap.parse_args()
    if not args.source_only and not args.packages:
        ap.error("give a package, or --source-only")
    inst = load_installer(args.installer)
    ok = source_only(inst)
    for p in args.packages:
        ok = check(inst, p) and ok
    print("RESULT: the auto-installer would accept this" if ok else
          "RESULT: the auto-installer would REJECT this (see above)")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
