#!/usr/bin/env python3
"""Refuse a Windows driver package signed by us that Windows, or our script, would not take as an update.

  check-driver-version.py display|gamepad DIR

DIR holds the package's INF and catalog. A catalog other than the upstream release's is one we signed.
Its INF's DriverVer must be above the version that PCs already have, SHIPPED below: with the same
version the driver scripts keep the installed driver, so "Update driver" changes nothing. The date must
not be older: Windows ranks drivers by date before version. The release's own catalog passes.

After a release with a driver we signed, SHIPPED takes that DriverVer.

Exit status 0 when the package may ship, 1 when not, 2 when it can't be read.
"""

import datetime
import hashlib
import os
import re
import sys

# driver: (INF and catalog name, the DriverVer shipped before, the release catalog's SHA-256)
SHIPPED = {
    "display": ("SunshineVirtualDisplayDriver", "10/04/2026,1.6.4.0",
                "dda44aec62847122c0a1362fc15d556b90d5f8cbc85f753914054d0c9ca95fa3"),
    # Ours has its own hardware id, and none has shipped. Fill this in with the first one that does.
    "gamepad": ("PyrovisionVhfGamepad", None, None),
}


def version_of(driver_ver):
    """'MM/DD/YYYY,a.b.c.d' as (date, (a, b, c, d))"""
    m = re.fullmatch(r"(\d\d?)/(\d\d?)/(\d{4}),(\d{1,5})\.(\d{1,5})\.(\d{1,5})\.(\d{1,5})", driver_ver, re.ASCII)
    if not m:
        raise ValueError(f"{driver_ver!r} isn't a DriverVer (MM/DD/YYYY,a.b.c.d)")
    month, day, year, *parts = map(int, m.groups())
    if max(parts) > 65535:
        raise ValueError(f"{driver_ver}: a version part is over 65535")
    return datetime.date(year, month, day), tuple(parts)


def driver_ver(inf):
    """The DriverVer of the INF's [Version] section, without spaces"""
    text = inf.decode("utf-16" if inf[:2] in (b"\xff\xfe", b"\xfe\xff") else "utf-8-sig")
    found, inside = [], False
    for line in text.splitlines():
        line = line.split(";", 1)[0].strip()
        if line.startswith("["):
            inside = line.lower() == "[version]"
        elif inside and (m := re.fullmatch(r"DriverVer\s*=\s*(.+)", line, re.IGNORECASE)):
            found.append(re.sub(r"\s", "", m[1]))
    if len(found) != 1:
        raise ValueError(f"the INF has {len(found)} DriverVer lines, expected 1")
    return found[0]


def check(driver, folder):
    """(may ship, why)"""
    name, shipped, release_catalog = SHIPPED[driver]
    with open(os.path.join(folder, name + ".inf"), "rb") as f:
        found = driver_ver(f.read())
    with open(os.path.join(folder, name + ".cat"), "rb") as f:
        catalog = hashlib.sha256(f.read()).hexdigest()
    date, version = version_of(found)
    if shipped is None:
        return True, f"DriverVer {found}, and none has shipped before"
    old_date, old_version = version_of(shipped)
    if catalog == release_catalog:
        return True, f"DriverVer {found}, with the release's own catalog"
    if version <= old_version or date < old_date:
        return False, f"DriverVer {found} isn't above the shipped {shipped}: a PC that has it would keep its old driver"
    return True, f"DriverVer {found} is above the shipped {shipped}"


def main(argv):
    if len(argv) != 2 or argv[0] not in SHIPPED:
        print(__doc__.split("\n\n")[1].strip(), file=sys.stderr)
        return 2
    try:
        good, why = check(*argv)
    except (OSError, ValueError) as e:
        print(f"check-driver-version.py: {argv[0]}: {e}", file=sys.stderr)
        return 2
    print(f"check-driver-version.py: {argv[0]}: {why}", file=sys.stdout if good else sys.stderr)
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
