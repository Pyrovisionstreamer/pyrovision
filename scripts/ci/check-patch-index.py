#!/usr/bin/env python3
"""Check engine/patches against the patch index in engine/README.md ("## Patches") and the
change list in engine/NOTICE.

    check-patch-index.py [--engine DIR]

Every patch file (NNNN-*.patch, or NNNNa-*.patch for parts of one change, such as 0176a and 0176b)
needs its number's row in the index, and every row a patch file unless it says "(reserved". One
row per number. Every patch number also needs its entry in engine/NOTICE's change list ("Changes
made by Pyrovision", the GPL section 5(a) notice), and every entry a patch file. Exit status 0
when they agree, 1 with each problem listed.

engine/scripts/apply.sh checks each file became a commit; this check keeps a patch from being
added, renamed or dropped without its README row.
"""

import argparse
import pathlib
import re
import sys

PATCH = re.compile(r"^(\d{4})([a-z]?)-[^/]+\.patch$")
ROW = re.compile(r"^\|\s*(\d{4})\s*\|(.*)$")
ENTRY = re.compile(r"^(\d{4})[a-z]? ")


def index_rows(readme):
    """{number: [row text, ...]} from the table under "## Patches", up to the next heading."""
    rows = {}
    in_section = False
    for line in readme.splitlines():
        if line.startswith("## "):
            in_section = line.strip() == "## Patches"
            continue
        if in_section:
            m = ROW.match(line)
            if m:
                rows.setdefault(m.group(1), []).append(m.group(2))
    return rows


def notice_entries(notice):
    """Patch numbers in NOTICE's change list: lines starting with the number, after "Changes made
    by Pyrovision" up to the first line that is neither an entry nor its indented continuation."""
    numbers, in_list, started = set(), False, False
    for line in notice.splitlines():
        if line.startswith("Changes made by Pyrovision"):
            in_list = True
            continue
        if not in_list:
            continue
        m = ENTRY.match(line)
        if m:
            numbers.add(m.group(1))
            started = True
        elif started and not line.startswith("     "):
            break
    return numbers


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--engine", default=str(pathlib.Path(__file__).resolve().parents[2] / "engine"))
    engine = pathlib.Path(parser.parse_args().engine)

    problems = []
    files = sorted(p.name for p in (engine / "patches").iterdir() if p.is_file())
    numbers = {}
    for name in files:
        m = PATCH.match(name)
        if not m:
            problems.append(f"patches/{name}: not a patch name (NNNN-*.patch or NNNNa-*.patch)")
            continue
        numbers.setdefault(m.group(1), []).append(m.group(1) + m.group(2))
    for number, parts in numbers.items():
        if len(parts) != len(set(parts)):
            problems.append(f"patches: two files numbered {parts[0]}")

    rows = index_rows((engine / "README.md").read_text(encoding="utf-8"))
    if not rows:
        problems.append("README.md: no patch rows under \"## Patches\"")
    for number, texts in sorted(rows.items()):
        if len(texts) > 1:
            problems.append(f"README.md: {len(texts)} rows for {number}")
        reserved = all("(reserved" in text for text in texts)
        if number in numbers and reserved:
            problems.append(f"README.md: {number}'s row says reserved, but patches/ has {', '.join(numbers[number])}")
        if number not in numbers and not reserved:
            problems.append(f"README.md: a row for {number}, which has no patch file (mark it \"(reserved\" if it is)")
    for number in sorted(numbers):
        if number not in rows:
            problems.append(f"patches/{numbers[number][0]}-*: no row for {number} in README.md's index")

    entries = notice_entries((engine / "NOTICE").read_text(encoding="utf-8"))
    if not entries:
        problems.append("NOTICE: no change list (\"Changes made by Pyrovision\")")
    for number in sorted(numbers):
        if entries and number not in entries:
            problems.append(f"patches/{numbers[number][0]}-*: no entry for {number} in NOTICE's change list")
    for number in sorted(entries - set(numbers)):
        problems.append(f"NOTICE: an entry for {number}, which has no patch file")

    reserved = sorted(n for n in rows if n not in numbers)
    if problems:
        for problem in problems:
            print("FAIL:", problem)
        return 1
    print(f"OK: {sum(len(p) for p in numbers.values())} patch files under {len(numbers)} numbers, "
          f"each with its README row and NOTICE entry; {len(reserved)} reserved row(s){': ' + ', '.join(reserved) if reserved else ''}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
