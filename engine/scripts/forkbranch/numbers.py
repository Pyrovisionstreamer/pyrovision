"""Patch-number reservations: tools/dev/fork-branch/reservations.tsv.

    fork-branch numbers next [--owner BRANCH]
    fork-branch numbers reserve --count N --owner GLOB --until YYYY-MM-DD --note TEXT
    fork-branch numbers check [--branch NAME] [--main-patches DIR] [--main-file TSV]
                              [--base-file TSV] [--today YYYY-MM-DD]

A row holds first, last, owner (a branch glob), until and a note, tab separated, under the
header line. A branch that lands a patch inside a row must match its owner. README "(reserved"
rows stay in engine/README.md; a file row must not overlap one. With --main-file, main's rows
also decide ownership, and a branch may remove or change only its own rows and rows every
number of which has a patch on main. With --base-file (the file at the merge-base with main),
only rows that were there already count as removed: a row main added later is not the branch's.

Exit status: 0 ok, 1 check failed or request refused, 2 usage or tool error.
"""

import argparse
import datetime
import fnmatch
import importlib.util
import re
import sys
from dataclasses import dataclass
from pathlib import Path

ENGINE = Path(__file__).resolve().parents[2]
REPO = ENGINE.parent
RESERVATIONS = REPO / "tools" / "dev" / "fork-branch" / "reservations.tsv"
INDEX_CHECK = REPO / "scripts" / "ci" / "check-patch-index.py"
HEADER = ["first", "last", "owner", "until", "note"]
NUMBER = re.compile(r"^\d{4}$")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
MAX_LINES = 20


@dataclass(frozen=True)
class Row:
    first: str
    last: str
    owner: str
    until: str
    note: str

    def numbers(self):
        return [f"{n:04d}" for n in range(int(self.first), int(self.last) + 1)]

    def span(self):
        return self.first if self.first == self.last else f"{self.first}-{self.last}"


def _date(text):
    if not DATE.match(text):
        raise ValueError
    return datetime.date.fromisoformat(text)


def load(path):
    """Rows of the reservations file; none when it is missing (the published tree has no
    tools/dev). ValueError names the first bad line."""
    path = Path(path)
    if not path.exists():
        return []
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0].split("\t") != HEADER:
        raise ValueError(f"{path}: line 1 must be the header {'<tab>'.join(HEADER)}")
    rows = []
    for i, line in enumerate(lines[1:], start=2):
        if not line.strip() or line.startswith("#"):
            continue
        cells = line.split("\t")
        if len(cells) != len(HEADER):
            raise ValueError(f"{path}: line {i}: {len(cells)} fields, want {len(HEADER)}")
        row = Row(*cells)
        try:
            _date(row.until)
        except ValueError:
            raise ValueError(f"{path}: line {i}: until {row.until!r} is not YYYY-MM-DD") from None
        if not (NUMBER.match(row.first) and NUMBER.match(row.last)) or row.first > row.last:
            raise ValueError(f"{path}: line {i}: {row.first}-{row.last} is not a range of four-digit numbers")
        if not row.owner:
            raise ValueError(f"{path}: line {i}: no owner")
        rows.append(row)
    return rows


def _index_check():
    # The README index parser lives in the CI check; load it so both read rows the same way
    spec = importlib.util.spec_from_file_location("check_patch_index", INDEX_CHECK)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def readme_rows(engine):
    """{number: [row text, ...]} from engine/README.md's patch index."""
    return _index_check().index_rows((Path(engine) / "README.md").read_text(encoding="utf-8"))


def patch_numbers(folder):
    """{number: [file name, ...]} for the patch files in folder; 0176a counts as 0176."""
    pattern = _index_check().PATCH
    found = {}
    for p in sorted(Path(folder).iterdir()):
        m = pattern.match(p.name)
        if p.is_file() and m:
            found.setdefault(m.group(1), []).append(p.name)
    return found


def owns(branch, row):
    return branch == row.owner or fnmatch.fnmatchcase(branch, row.owner)


def next_free(engine, owner, path=RESERVATIONS):
    """With no owner, one past the highest patch file, README row and reservation. With an
    owner, the first number of its row that has no patch file. LookupError when there is none."""
    engine = Path(engine)
    rows = load(path)
    files = patch_numbers(engine / "patches")
    if owner is None:
        used = [int(n) for n in files] + [int(n) for n in readme_rows(engine)] + [int(r.last) for r in rows]
        return f"{max(used, default=0) + 1:04d}"
    mine = [r for r in rows if owns(owner, r)]
    if not mine:
        raise LookupError(f"no reservation for {owner}; run 'numbers reserve' first")
    for row in mine:
        for n in row.numbers():
            if n not in files:
                return n
    raise LookupError(f"every number reserved for {owner} has a patch file; reserve more")


def check(engine, path=RESERVATIONS, branch=None, main_patches=None, today=None, main_file=None,
          base_file=None):
    """Problems as lines; a line starting with WARN does not fail the check."""
    engine = Path(engine)
    today = today or datetime.date.today()
    rows = load(path)
    main_rows = load(main_file) if main_file else []
    base_rows = load(base_file) if base_file else None
    here = patch_numbers(engine / "patches")
    on_main = patch_numbers(main_patches) if main_patches else here
    out = []
    # The branch's own file could drop a row to pass, so main's rows count too
    for r in main_rows:
        if r in rows or (branch and owns(branch, r)):
            continue
        if base_rows is not None and r not in base_rows:
            continue  # added or changed on main after the branch forked
        if main_patches and all(n in on_main for n in r.numbers()):
            continue  # consumed on main: the nightly asks for its removal, so anyone may remove it
        out.append(f"removes or changes main's row {r.first}-{r.last} ({r.owner}); only its owner may")
    for i, a in enumerate(rows):
        for b in rows[i + 1:]:
            if a.first <= b.last and b.first <= a.last:
                out.append(f"{a.span()} ({a.owner}) and {b.span()} ({b.owner}) overlap")
    reserved = {n for n, texts in readme_rows(engine).items() if all("(reserved" in t for t in texts)}
    for r in rows:
        clash = sorted(reserved.intersection(r.numbers()))
        if clash:
            out.append(f"{r.span()} ({r.owner}) overlaps README.md's reserved row(s) {', '.join(clash)}")

    owners = rows + [r for r in main_rows if r not in rows]
    for n in sorted(set(here) - set(on_main)):
        for r in owners:
            if n in r.numbers() and not (branch and owns(branch, r)):
                out.append(f"{', '.join(here[n])}: {n} is reserved for {r.owner} ({r.note})")
    for r in rows:
        if all(n in on_main for n in r.numbers()):
            line = f"{r.span()} ({r.owner}): every number has a patch on main; remove the row"
            out.append(line if branch == "main" else "WARN " + line)
        elif _date(r.until) < today:
            out.append(f"WARN {r.span()} ({r.owner}): reserved until {r.until}; extend or remove the row")
    return out


def _report(lines, log):
    if log:
        Path(log).write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    # The verdict line follows, so MAX_LINES - 1 lines are left, one of them for the "more" line
    shown = lines if len(lines) < MAX_LINES else lines[:MAX_LINES - 2]
    for line in shown:
        print(line)
    if len(shown) < len(lines):
        print(f"... {len(lines) - len(shown)} more" + (f" in {log}" if log else "; use --log FILE"))


def main(argv):
    parser = argparse.ArgumentParser(prog="fork-branch numbers", description=__doc__.splitlines()[0])
    parser.add_argument("--engine", default=str(ENGINE), help="engine folder (default: this tree's)")
    parser.add_argument("--file", default=str(RESERVATIONS), help="reservations file")
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("next", help="the next number to use")
    p.add_argument("--owner", help="branch name; gives its row's first number without a patch")
    p = sub.add_parser("reserve", help="append a row starting at the next free number")
    p.add_argument("--count", type=int, required=True)
    p.add_argument("--owner", required=True, help="branch glob, such as agent/X-*")
    p.add_argument("--until", required=True, help="YYYY-MM-DD")
    p.add_argument("--note", required=True)
    p = sub.add_parser("check", help="check the rows against the patch files")
    p.add_argument("--branch", help="the branch being checked; main makes a consumed row fail")
    p.add_argument("--main-patches", help="main's engine/patches; files missing there are this branch's")
    p.add_argument("--main-file", help="main's reservations file; its rows also count")
    p.add_argument("--base-file", help="the reservations file at the merge-base with main")
    p.add_argument("--today", help="YYYY-MM-DD (default: today)")
    p.add_argument("--log", help="write every line here")
    # The shared options also work after the subcommand
    for sp in sub.choices.values():
        sp.add_argument("--engine", default=argparse.SUPPRESS)
        sp.add_argument("--file", default=argparse.SUPPRESS)
    try:
        args = parser.parse_args(argv)
    except SystemExit as e:
        return 0 if e.code == 0 else 2

    try:
        if args.cmd == "next":
            try:
                print(next_free(args.engine, args.owner, args.file))
            except LookupError as e:
                print(f"fork-branch numbers: {e}", file=sys.stderr)
                return 1
            return 0

        if args.cmd == "reserve":
            try:
                _date(args.until)
            except ValueError:
                print(f"fork-branch numbers: --until {args.until!r} is not YYYY-MM-DD", file=sys.stderr)
                return 2
            if args.count < 1 or any(c in v for v in (args.owner, args.note) for c in "\t\r\n") or not args.owner:
                print("fork-branch numbers: --count must be 1 or more; owner and note one line, no tabs",
                      file=sys.stderr)
                return 2
            first = int(next_free(args.engine, None, args.file))
            row = Row(f"{first:04d}", f"{first + args.count - 1:04d}", args.owner, args.until, args.note)
            if int(row.last) > 9999:
                print("fork-branch numbers: past 9999", file=sys.stderr)
                return 2
            text = Path(args.file).read_text(encoding="utf-8")
            sep = "" if text.endswith("\n") else "\n"
            with open(args.file, "a", encoding="utf-8") as f:
                f.write(sep + "\t".join((row.first, row.last, row.owner, row.until, row.note)) + "\n")
            print(f"reserved {row.first}-{row.last} for {row.owner}; land this line on main before the patches")
            return 0

        today = None
        if args.today:
            try:
                today = _date(args.today)
            except ValueError:
                print(f"fork-branch numbers: --today {args.today!r} is not YYYY-MM-DD", file=sys.stderr)
                return 2
        try:
            lines = check(args.engine, args.file, args.branch, args.main_patches, today, args.main_file,
                          args.base_file)
        except ValueError as e:
            lines = [str(e)]
        failed = [line for line in lines if not line.startswith("WARN ")]
        _report(lines, args.log)
        if failed:
            print(f"FAIL: {len(failed)} problem(s) in {args.file}")
            return 1
        print(f"OK: {len(load(args.file))} reservation row(s)")
        return 0
    except (OSError, ValueError) as e:
        print(f"fork-branch numbers: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
