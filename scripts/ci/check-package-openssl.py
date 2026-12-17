#!/usr/bin/env python3
"""Does this Pyrovision package link OpenSSL 3 only?

    scripts/ci/check-package-openssl.py PACKAGE...

The package must start on a system that still has OpenSSL 3 (libssl.so.3), as well as on an
OpenSSL 4 one with Arch's openssl-3. Release 53 pkgrel 17 was built on OpenSSL 4 and its engine
failed at once there ("libssl.so.4: cannot open shared object file"). For each package:
  - every ELF file under usr/ links no OpenSSL other than 3: no libssl.so.N or libcrypto.so.N
    in its NEEDED with N != 3 (readelf -d)
  - usr/bin/pyrovision-engine links libssl.so.3 and libcrypto.so.3
  - no ELF file under usr/bin has an RPATH or RUNPATH (the build tree's binary may carry
    /usr/lib/openssl-3; `cmake --install` drops it)
  - .PKGINFO depends on libssl.so=3-64 and libcrypto.so=3-64, and on no other version of them
The Host (usr/bin/pyrovision) uses rustls and links no OpenSSL; it is checked like the rest.

Exit status: 0 good, 1 a problem (each one is printed), 2 usage or setup error.
"""

import os
import re
import subprocess
import sys
import tarfile
import tempfile

ENGINE = "usr/bin/pyrovision-engine"
NEEDED_RE = re.compile(r"\(NEEDED\)\s+Shared library: \[([^]]+)\]")
PATH_RE = re.compile(r"\((RPATH|RUNPATH)\)\s+Library (?:rpath|runpath): \[([^]]*)\]")
OPENSSL_LIB_RE = re.compile(r"^lib(ssl|crypto)\.so(?:\.(.+))?$")
OPENSSL_DEP_RE = re.compile(r"^lib(ssl|crypto)\.so(.*)$")


def dynamic(path):
    """NEEDED and RPATH/RUNPATH entries of an ELF file (readelf -d)."""
    out = subprocess.run(["readelf", "-d", "-W", path], check=True, capture_output=True, text=True).stdout
    return NEEDED_RE.findall(out), PATH_RE.findall(out)


def check(package):
    problems = []
    with tempfile.TemporaryDirectory(prefix="check-openssl.") as tmp, tarfile.open(package, "r:zst") as tar:
        pkginfo = None
        elves = []
        for member in tar:
            if member.name == ".PKGINFO":
                pkginfo = tar.extractfile(member).read().decode()
                continue
            if not member.isfile() or not member.name.startswith("usr/"):
                continue
            f = tar.extractfile(member)
            if f.read(4) != b"\x7fELF":
                continue
            dest = os.path.join(tmp, str(len(elves)))
            with open(dest, "wb") as out:
                out.write(b"\x7fELF")
                out.write(f.read())
            elves.append((member.name, dest))

        if pkginfo is None:
            problems.append(".PKGINFO is missing")
        else:
            deps = [line.split(" = ", 1)[1] for line in pkginfo.splitlines() if line.startswith("depend = ")]
            ssl_deps = [d for d in deps if OPENSSL_DEP_RE.match(d)]
            print(f"  .PKGINFO OpenSSL depends: {', '.join(ssl_deps) or 'none'}"
                  f" (openssl: {', '.join(d for d in deps if re.match(r'^openssl\b', d)) or 'none'})")
            for d in ssl_deps:
                if d not in ("libssl.so=3-64", "libcrypto.so=3-64"):
                    problems.append(f".PKGINFO depends on {d}: only libssl.so=3-64 and libcrypto.so=3-64 may be there")
            for want in ("libssl.so=3-64", "libcrypto.so=3-64"):
                if want not in ssl_deps:
                    problems.append(f".PKGINFO doesn't depend on {want}")

        names = [n for n, _ in elves]
        if ENGINE not in names:
            problems.append(f"{ENGINE} is missing")
        for name, path in elves:
            needed, paths = dynamic(path)
            ssl = sorted(n for n in needed if OPENSSL_LIB_RE.match(n))
            if name.startswith("usr/bin/"):
                print(f"  {name}: OpenSSL {', '.join(ssl) or 'none'}; "
                      f"{'; '.join(f'{k} {v}' for k, v in paths) or 'no RPATH/RUNPATH'}")
            for n in ssl:
                if OPENSSL_LIB_RE.match(n).group(2) != "3":
                    problems.append(f"{name} links {n}, not OpenSSL 3")
            if name == ENGINE and ssl != ["libcrypto.so.3", "libssl.so.3"]:
                problems.append(f"{name} links {ssl or 'no OpenSSL'}: it must link libssl.so.3 and libcrypto.so.3")
            if name.startswith("usr/bin/") and paths:
                problems.append(f"{name} has {', '.join(f'{k} {v}' for k, v in paths)}")
    return problems


def main(argv):
    if not argv or any(a.startswith("-") for a in argv):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    status = 0
    for package in argv:
        print(f"{package}:")
        try:
            problems = check(package)
        except (OSError, tarfile.TarError, subprocess.CalledProcessError) as e:
            print(f"error: {package}: {e}", file=sys.stderr)
            return 2
        for p in problems:
            print(f"::error::{os.path.basename(package)}: {p}")
        if problems:
            status = 1
        else:
            print("  OpenSSL 3 only: good")
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
