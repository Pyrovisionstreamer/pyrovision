"""The patch files back from the queue branch.

    fork-branch regen [--engine DIR] [--repo DIR] [--branch NAME] [--out DIR] [--first-new NNNN]
                      [--force] [--log FILE]
    fork-branch regen --check [--engine DIR] [--repo DIR] [--branch NAME] [--exceptions FILE]
                      [--log FILE]

Each commit in pin..branch becomes one file. A commit with a Pyrovision-Patch trailer gets the
trailer's file name and envelope back; one without it is new. New commits after the last
trailered one are numbered from --first-new; a new commit between two trailered ones gets the
next letter suffix of the file before it (0176 gives 0176a). New files go through
clean-patch.py; trailered files must already pass its --check.

Write mode replaces the *.patch files of --out (default <engine>/patches). Without --force it
refuses an --out inside a git checkout that holds files git does not have (changed, untracked
or ignored). --check writes to <engine>/work/fork-branch-out and compares with
<engine>/patches; files named in the exceptions file may differ.

The commits are read from the branch ref, never from a worktree's HEAD. A clone whose own git
config sets a key that changes the output (diff.*, format.*, ...) is refused.

Exit status: 0 ok, 1 a difference, an order mismatch or an unclean file, 2 usage or tool error.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from forkbranch import envelope
from forkbranch.export import binary_hunks_out, format_patch, upstream_commit
from forkbranch.gitx import ATTR_SOURCE, git, refuse_local_config

ENGINE = Path(__file__).resolve().parents[2]
REPO = ENGINE.parent
CLEAN_PATCH = Path(__file__).resolve().parents[1] / "clean-patch.py"
EXCEPTIONS = REPO / "tools" / "dev" / "fork-branch" / "roundtrip-exceptions.txt"
MAX_LINES = 20
# The name becomes out/<name>, so nothing that can leave the folder or hide in it.
_NAME = re.compile(r"([0-9]{4})([a-z]?)-[A-Za-z0-9._-]+\.patch\Z")


class RegenError(ValueError):
    """A refusal with its exit code: 1 check failed, 2 usage or tool error. A ValueError, so one
    that leaves main (a caller of regen()) still gets the dispatcher's exit 2, not a traceback."""

    def __init__(self, code: int, message: str):
        super().__init__(message)
        self.code = code


def check_name(name: str) -> str:
    if not _NAME.match(name) or ".." in name:
        raise RegenError(2, f"{name!r} is not a plain patch file name (NNNN[a-z]-<slug>.patch)")
    return name


def sorts_both_ways(names: list[str]) -> bool:
    """apply.sh globs under the caller's locale, where glibc collation ignores "-". Names equal
    once "-" is dropped and case folded have no order both ways agree on."""
    keys = [n.replace("-", "").lower() for n in names]
    return sorted(names) == names and keys == sorted(keys) and len(set(keys)) == len(keys)


def _commits(repo: Path, pin: str, branch: str) -> list[str]:
    if git(repo, "rev-parse", "-q", "--verify", f"{pin}^{{commit}}", check=False).returncode:
        raise RegenError(2, f"pin {pin} is not in {repo}: run engine/scripts/fetch.sh --commit-only first")
    refuse_local_config(repo)
    # The ref, not a name git may read as HEAD, a tag or a worktree's detached HEAD
    tip = git(repo, "rev-parse", "-q", "--verify", f"refs/heads/{branch}^{{commit}}", check=False)
    if tip.returncode:
        raise RegenError(2, f"no branch {branch} in {repo}")
    tip = tip.strip()
    if git(repo, "merge-base", "--is-ancestor", pin, tip, check=False).returncode:
        raise RegenError(2, f"{branch} does not start from the pin {pin}")
    if git(repo, "rev-list", "--merges", f"{pin}..{tip}").strip():
        raise RegenError(2, f"{branch} has merge commits; the queue must be linear")
    shas = git(repo, "rev-list", "--reverse", f"{pin}..{tip}").split()
    if not shas:
        # Writing nothing would delete every *.patch file in --out
        raise RegenError(2, f"no commits in {pin[:12]}..{branch}; nothing to write")
    return shas


def _next_suffix(prev: str) -> str | None:
    m = _NAME.match(prev)
    letter = m.group(2)
    if letter == "z":
        return None
    return m.group(1) + (chr(ord(letter) + 1) if letter else "a")


def _name_new(repo: Path, shas: list[str], envs: list, first_new: str | None, slug_of) -> list[str]:
    """A file name per commit: the trailer's, or one made for a new commit."""
    names = [e.name if e else None for e in envs]
    trailered = [n for n in names if n]
    if len(set(trailered)) != len(trailered):
        dup = next(n for n in trailered if trailered.count(n) > 1)
        raise RegenError(2, f"two commits carry the name {dup}")
    if not sorts_both_ways(trailered):
        raise RegenError(1, "file names are not in commit order (C sort and a locale that ignores '-')")
    last = max((i for i, n in enumerate(names) if n), default=-1)
    taken = {_NAME.match(n).group(1) + _NAME.match(n).group(2) for n in trailered}
    number = int(first_new) if first_new else None
    for i, sha in enumerate(shas):
        if names[i]:
            continue
        if i > last:
            if number is None:
                raise RegenError(2, f"new commit {sha}: pass --first-new (fork-branch numbers next)")
            if number > 9999:
                raise RegenError(2, f"new commit {sha}: numbers run past 9999")
            num, number = f"{number:04d}", number + 1
            fail = f"new commit {sha}: number {num} is taken or sorts before the patch ahead of it"
        elif i == 0:
            raise RegenError(2, f"new commit {sha} before the first patch: if the branch was rebased onto a "
                             "newer upstream commit, set commit= in UPSTREAM to it first; otherwise renumber by hand")
        else:
            num = _next_suffix(names[i - 1])
            fail = f"no free suffix after {names[i - 1]}; renumber by hand"
            if num is None:
                raise RegenError(2, fail)
        name = f"{num}-{slug_of(sha)}.patch"
        check_name(name)
        if num in taken or not sorts_both_ways([n for n in names[:i] + [name] + names[i + 1:] if n]):
            raise RegenError(2, fail)
        taken.add(num)
        names[i] = name
    return names


def regen(repo: Path, pin: str, branch: str, out: Path, first_new: str | None) -> list[Path]:
    """Write one file per commit of pin..branch into out and delete the other *.patch files
    there. Everything is made and checked in a folder in repo's git dir first, so a refusal
    leaves out as it was. Raises RegenError."""
    repo, out = Path(repo), Path(out)
    if first_new is not None and not re.fullmatch(r"[0-9]{4}", first_new):
        raise RegenError(2, f"--first-new {first_new!r} is not NNNN")
    # A plain name only: "queue~2" would be read as an older commit and drop the files after it
    if branch.startswith("-") or git(repo, "check-ref-format", f"refs/heads/{branch}", check=False).returncode:
        raise RegenError(2, f"{branch!r} is not a valid branch name")
    shas = _commits(repo, pin, branch)
    envs = []
    for sha in shas:
        try:
            _, env = envelope.split_message(git(repo, "log", "-1", "--format=%B", sha))
        except ValueError as e:
            raise RegenError(2, f"commit {sha}: {e}") from None
        if env:
            check_name(env.name)
        envs.append(env)

    stage = Path(tempfile.mkdtemp(prefix="fork-branch-regen-", dir=git(repo, "rev-parse", "--absolute-git-dir").strip()))
    try:
        def slug_of(sha):
            d = Path(tempfile.mkdtemp(dir=stage))
            git(repo, ATTR_SOURCE, "format-patch", "-q", "-1", "--binary", "-o", str(d), sha)
            (made,) = d.iterdir()
            if b"\ndiff --git " not in made.read_bytes():
                raise RegenError(2, f"new commit {sha} has no diff; drop it or squash it")
            slug_of.files[sha] = made
            slug = made.name[len("0001-"):-len(".patch")]
            if not slug:
                raise RegenError(2, f"new commit {sha}: its subject gives no file name; give it an ASCII subject")
            return slug
        slug_of.files = {}

        names = _name_new(repo, shas, envs, first_new, slug_of)
        files = []
        for sha, env, name in zip(shas, envs, names):
            path = stage / name
            if env:
                path.write_bytes(format_patch(repo, sha, env).encode("utf-8", "surrogateescape"))
            else:
                slug_of.files[sha].rename(path)
            files.append(path)

        new = [str(f) for f, env in zip(files, envs) if not env]
        old = [str(f) for f, env in zip(files, envs) if env]
        if new:
            _clean_patch(new)
        if old:
            r = _clean_patch(["--check", *old], check=False)
            if r.returncode:
                unclean = [Path(line.split(":")[0]).name for line in r.stderr.splitlines() if "not clean" in line]
                raise RegenError(1, "not clean (clean-patch.py --check): " + " ".join(unclean[:5] or [r.stderr.strip()]))

        out.mkdir(parents=True, exist_ok=True)
        for p in out.glob("*.patch"):
            if p.name not in names:
                p.unlink()
        written = []
        for f in files:
            dest = out / f.name
            data = f.read_bytes()
            if not dest.is_file() or dest.read_bytes() != data:
                dest.write_bytes(data)
            written.append(dest)
        return written
    finally:
        shutil.rmtree(stage, ignore_errors=True)


def _unsaved(out: Path) -> bool:
    """Whether out, inside a git checkout, holds files git does not have: changed, untracked or
    ignored. Outside any checkout there is nothing to ask, so nothing is refused."""
    if not out.is_dir():
        return False
    top = next((d for d in (out, *out.parents) if (d / ".git").exists()), None)
    if top is None:
        return False
    return bool(git(top, "status", "--porcelain", "--ignored", "--untracked-files=all", "--", str(out)).strip())


def _clean_patch(args, check=True):
    r = subprocess.run([sys.executable, str(CLEAN_PATCH), *args], capture_output=True, text=True)
    if check and r.returncode:
        raise RegenError(2, f"clean-patch.py failed: {r.stderr.strip()}")
    return r


def _section(lines: list[bytes], n: int) -> str:
    """Which part of a format-patch file line n (0-based) is in, by the anchors envelope.py uses."""
    header_end = lines.index(b"") if b"" in lines else len(lines)
    if n <= header_end:
        return "mail header"
    first_diff = next((i for i, line in enumerate(lines) if line.startswith(b"diff --git ")), len(lines))
    seps = [i for i in range(header_end + 1, first_diff) if lines[i] == b"---"]
    if n < (seps[-1] if seps else first_diff):
        return "message"
    if n < first_diff:
        return "stat"
    sig = max((i for i in range(first_diff, len(lines)) if lines[i] == b"-- "), default=len(lines))
    return "diff" if n < sig else "signature"


def compare(a: Path, b: Path) -> list[str]:
    """One line per *.patch file that differs between a (made) and b (the reference):
    "<name>: line <n> (<section>)", "<name>: missing" (only in b) or "<name>: extra" (only in a).
    The data of binary hunks is not compared (export.binary_hunks_out)."""
    names_a = {p.name for p in Path(a).glob("*.patch")}
    names_b = {p.name for p in Path(b).glob("*.patch")}
    out = []
    for name in sorted(names_a | names_b):
        if name not in names_a:
            out.append(f"{name}: missing")
            continue
        if name not in names_b:
            out.append(f"{name}: extra")
            continue
        la = (Path(a) / name).read_bytes().split(b"\n")
        lb = (Path(b) / name).read_bytes().split(b"\n")
        if la == lb or (b"GIT binary patch" in lb and binary_hunks_out(la) == binary_hunks_out(lb)):
            continue
        n = next((i for i, (x, y) in enumerate(zip(la, lb)) if x != y), min(len(la), len(lb)))
        out.append(f"{name}: line {n + 1} ({_section(lb if n < len(lb) else la, n)})")
    return out


def load_exceptions(path: Path) -> dict[str, str]:
    """Name to reason. No file means no exceptions: the published tree has no tools/dev."""
    path = Path(path)
    if not path.is_file():
        return {}
    rows = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            name, _, reason = line.strip().partition(" ")
            rows[name] = reason.strip()
    return rows


def _report(lines, log):
    if log:
        Path(log).write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    # The verdict line follows, so MAX_LINES - 1 lines are left, one of them for the "more" line
    shown = lines if len(lines) < MAX_LINES else lines[:MAX_LINES - 2]
    for line in shown:
        print(line)
    if len(shown) < len(lines):
        print(f"... {len(lines) - len(shown)} more" + (f" in {log}" if log else "; use --log FILE"))


def verdict(out: Path, ref: Path, exceptions: Path, base: Path | None = None):
    """compare(out, ref) split by the exceptions file. Returns (failing, excused, notes, detail,
    identical, binary): failing and excused are compare lines, notes are rows that no longer fit
    (the file is byte-identical or gone, or no longer excused), detail is excused with each row's
    reason, binary names the files equal only apart from binary hunk data. With base (the patch
    folder at the merge-base with main), a listed file is excused only when it is there and
    byte-identical to it: a listed name gives no leave to change the file or to reuse the name."""
    out, ref = Path(out), Path(ref)
    listed = load_exceptions(exceptions)
    diffs = compare(out, ref)
    changed = []
    if base is not None:
        changed = sorted(n for n in listed if (ref / n).is_file() and not (
            (Path(base) / n).is_file() and (Path(base) / n).read_bytes() == (ref / n).read_bytes()))
        listed = {n: why for n, why in listed.items() if n not in changed}
    differing = {line.split(": ", 1)[0] for line in diffs}
    excused = [line for line in diffs if line.split(": ", 1)[0] in listed
               and not line.endswith((": missing", ": extra"))]
    failing = [line for line in diffs if line not in excused]
    made = {p.name for p in out.glob("*.patch")}
    stale = sorted(n for n in listed if n in made and n not in differing and (ref / n).is_file())
    absent = sorted(n for n in listed if n not in made and not (ref / n).is_file())
    name = Path(exceptions).name
    notes = ([f"listed in {name} but byte-identical: {n}" for n in stale]
             + [f"listed in {name} but absent: {n}" for n in absent])
    notes += [f"listed in {name} but not as at the merge-base, so not excused: {n}" for n in changed
              if n in differing]
    detail = [f"excused ({listed[line.split(': ', 1)[0]]}): {line}" for line in excused]
    binary = sorted(n for n in made - differing if (ref / n).is_file()
                    and (out / n).read_bytes() != (ref / n).read_bytes())
    detail += [f"equal apart from binary hunk data: {n}" for n in binary]
    return failing, excused, notes, detail, len(made) - len(excused) - len(binary), binary


def _check(engine, repo, pin, branch, first_new, exceptions, log):
    # regen() itself deletes the *.patch files it does not write, after its own checks
    out = engine / "work" / "fork-branch-out"
    regen(repo, pin, branch, out, first_new)
    failing, excused, notes, detail, identical, binary = verdict(out, engine / "patches", exceptions)
    lines = failing + notes
    _report(lines, log)
    if log:
        Path(log).write_text("".join(line + "\n" for line in lines + detail), encoding="utf-8")
    if failing:
        print(f"FAIL: {len(failing)} file(s) differ")
        return 1
    tail = f"; {len(binary)} equal apart from binary hunk data" if binary else ""
    tail += f"; {len(excused)} listed in {Path(exceptions).name} differ(s)" if excused else ""
    print(f"OK: {identical} files byte-identical{tail}")
    return 0


def main(argv):
    parser = argparse.ArgumentParser(prog="fork-branch regen", description=__doc__.splitlines()[0])
    parser.add_argument("--engine", default=str(ENGINE), help="engine folder (default: this tree's)")
    parser.add_argument("--repo", help="Vibepollo repository (default: <engine>/work/vibepollo)")
    parser.add_argument("--branch", help="queue branch (default: pyrovision/queue-<first 12 of the pin>)")
    parser.add_argument("--out", help="folder to write (default: <engine>/patches)")
    parser.add_argument("--check", action="store_true", help="write to <engine>/work/fork-branch-out and compare")
    parser.add_argument("--first-new", help="first number for new commits at the end, NNNN")
    parser.add_argument("--force", action="store_true", help="write over a dirty engine/patches")
    parser.add_argument("--exceptions", default=str(EXCEPTIONS), help="names --check lets differ")
    parser.add_argument("--log", help="write every line here")
    try:
        args = parser.parse_args(argv)
    except SystemExit as e:
        return 0 if e.code == 0 else 2
    engine = Path(args.engine).resolve()
    try:
        if args.log and not Path(args.log).parent.is_dir():
            raise RegenError(2, f"--log {args.log}: no such folder")
        pin = upstream_commit(engine)
        repo = Path(args.repo) if args.repo else engine / "work" / "vibepollo"
        branch = args.branch or f"pyrovision/queue-{pin[:12]}"
        if args.check:
            if args.out:
                raise RegenError(2, "--check writes to <engine>/work/fork-branch-out; it takes no --out")
            return _check(engine, repo, pin, branch, args.first_new, args.exceptions, args.log)
        out = Path(args.out).resolve() if args.out else engine / "patches"
        if not args.force and _unsaved(out):
            raise RegenError(2, f"{out} has files git does not have; commit them or pass --force")
        before = {p.name for p in out.glob("*.patch")} if out.is_dir() else set()
        written = regen(repo, pin, branch, out, args.first_new)
        names = {p.name for p in written}
        lines = [f"new {n}" for n in sorted(names - before)] + [f"deleted {n}" for n in sorted(before - names)]
        _report(lines, args.log)
        print(f"Wrote {len(written)} patch files to {out}")
        return 0
    except RegenError as e:
        print(f"fork-branch regen: {e}", file=sys.stderr)
        return e.code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
