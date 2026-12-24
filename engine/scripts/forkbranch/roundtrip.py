"""fork-branch roundtrip: export the patch files, regenerate them from the branch and compare.

    fork-branch roundtrip [--engine DIR] [--repo DIR] [--exceptions FILE] [--base-exceptions FILE]
                          [--base-patches DIR] [--log FILE]

Works in its own folder, <engine>/work/fork-branch-roundtrip, replaced on each run: a fresh
`git clone --shared` of --repo (default <engine>/work/vibepollo, the clone fetch.sh makes), so
the source clone gets no branch and its own config and info/attributes stay out of the output.

Passes when every regenerated file equals its patch file byte for byte, apart from the files
named in the exceptions file and from the data lines of binary hunks (zlib's, not git's; the
verdict counts those files apart), and when three trees agree: the exported tip's, a plain
`git am --no-3way` of engine/patches (apply.sh's call) and the same of the regenerated files.
The tree check is what lets a listed file differ: it may differ in bytes, never in what it
changes. With --base-exceptions (the exceptions file at the merge-base with main), a name
listed now but not there fails, so the list can only shrink; with --base-patches (engine/patches
at the merge-base), a listed file is excused only while it is byte-identical to its copy there.
The binary hunks of engine/patches, which the compare skips, must make the blobs their index
lines name, forward and reverse.

Exit status: 0 ok, 1 a difference, 2 usage or tool error.
"""

from __future__ import annotations

import argparse
import shutil
import sys
from pathlib import Path

from forkbranch import export, regen
from forkbranch.gitx import GitError, git, git_version

ENGINE = Path(__file__).resolve().parents[2]
MAX_SHOWN = 15  # compare lines; the plan's FAIL output
MAX_LINES = 20
# apply.sh's identity; the trees do not depend on it
AM_IDENTITY = ("-c", "user.name=pyrovision", "-c", "user.email=pyrovision@localhost")


class RoundtripError(ValueError):
    def __init__(self, code: int, message: str):
        super().__init__(message)
        self.code = code


def am_tree(repo: Path, pin: str, files: list[Path], wt: Path, what: str) -> str:
    """The tree of `git am --no-3way` of files on the pin, one file per call as apply.sh does."""
    git(repo, "worktree", "add", "-q", "--detach", str(wt), pin)
    try:
        for f in files:
            r = git(wt, *AM_IDENTITY, "am", "-q", "--no-3way", str(f), check=False)
            if r.returncode:
                git(wt, "am", "--abort", check=False)
                raise RoundtripError(1, f"git am of {what}: {Path(f).name} does not apply")
        applied = int(git(wt, "rev-list", "--count", f"{pin}..HEAD"))
        if applied != len(files):
            raise RoundtripError(1, f"git am of {what}: {len(files)} file(s) but {applied} commit(s)")
        return git(wt, "rev-parse", "HEAD^{tree}").strip()
    finally:
        git(repo, "worktree", "remove", "--force", str(wt), check=False)


def _fresh_clone(src: Path, root: Path) -> Path:
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)
    if not (src / ".git").exists() and not (src / "HEAD").exists():
        raise RoundtripError(2, f"{src} is not a git repository: {export.FETCH_HINT}")
    repo = root / "repo"
    git(root, "clone", "-q", "--shared", "--no-checkout", str(src.resolve()), str(repo))
    return repo


def roundtrip(engine: Path, src: Path, exceptions: Path, base_exceptions: Path | None,
              log: list[str], base_patches: Path | None = None) -> tuple[list[str], str]:
    """Problem lines and the verdict line."""
    pin = export.upstream_commit(engine)
    log.append(git_version_line())
    root = engine / "work" / "fork-branch-roundtrip"
    repo = _fresh_clone(src, root)
    branch = f"pyrovision/roundtrip-{pin[:12]}"
    export_log: list[str] = []
    tip = export.export(engine, repo, branch, root / "export", False, export_log)
    log += [f"pin {pin}", f"branch {branch} at {tip}"] + ["export: " + line for line in export_log]

    out = root / "out"
    written = regen.regen(repo, pin, branch, out, None)
    if base_patches is not None and not Path(base_patches).is_dir():
        raise RoundtripError(2, f"--base-patches {base_patches}: no such folder")
    failing, excused, notes, detail, identical, binary = regen.verdict(out, engine / "patches", exceptions,
                                                                      base_patches)
    failing += binary_problems(repo, export.patch_files(engine))
    exc_name = Path(exceptions).name
    if base_exceptions is not None:
        if not Path(base_exceptions).is_file():
            raise RoundtripError(2, f"--base-exceptions {base_exceptions}: no such file")
        added = set(regen.load_exceptions(exceptions)) - set(regen.load_exceptions(base_exceptions))
        failing += [f"{n}: listed in {exc_name} but not at the merge-base; a new patch file must be "
                    "what git format-patch writes" for n in sorted(added)]

    trees = {
        "export tip": git(repo, "rev-parse", f"{tip}^{{tree}}").strip(),
        "git am of engine/patches": am_tree(repo, pin, export.patch_files(engine), root / "am-patches",
                                            "engine/patches"),
        "git am of the regenerated files": am_tree(repo, pin, written, root / "am-regen", "the regenerated files"),
    }
    if len(set(trees.values())) == 1:
        log.append(f"tree {trees['export tip']}: {', '.join(trees)} agree")
        tree_lines = []
    else:
        tree_lines = [f"tree {sha[:12]}: {what}" for what, sha in trees.items()]
        log += tree_lines
    log += failing + notes + detail

    problems = failing[:MAX_SHOWN] + ([f"... {len(failing) - MAX_SHOWN} more"] if len(failing) > MAX_SHOWN else [])
    problems += tree_lines + notes
    if failing and git_version() < CHECKED_GIT:
        problems.insert(0, f"{git_version_line()}: engine/patches was checked with git "
                        f"{'.'.join(map(str, CHECKED_GIT))}; an older git can shape a hunk another way")
    if failing or tree_lines:
        what = [f"{len(failing)} file(s) differ"] if failing else []
        what += ["trees differ"] if tree_lines else []
        return problems, "FAIL: " + "; ".join(what)
    tail = f"; {len(binary)} equal apart from binary hunk data" if binary else ""
    tail += f"; {len(excused)} listed in {exc_name} differ(s)" if excused else ""
    return problems, f"OK: {identical} files byte-identical{tail}; branch {branch} at {tip}"


def binary_problems(repo: Path, files: list[Path]) -> list[str]:
    """export.binary_hunk_problems for each file, with the blobs from repo (the export put
    every blob the queue makes there)."""
    def blob(sha: str) -> bytes:
        r = git(repo, "cat-file", "blob", sha, check=False)
        if r.returncode:
            raise ValueError(f"no blob {sha[:12]}")
        return str(r).encode("utf-8", "surrogateescape")
    out = []
    for f in files:
        text = Path(f).read_bytes()
        if b"GIT binary patch" in text:
            out += [f"{Path(f).name}: {p}" for p in export.binary_hunk_problems(text, blob)]
    return out


# The git the queue's round trip was proven on (the dev desktop and CI's runner image). 2.43.0 and 2.47.3
# wrote one hunk of 0134, now in 0265, another way (myers, same tree), so a fail names the version
CHECKED_GIT = (2, 56, 1)


def git_version_line() -> str:
    # Format-patch output can change with git's version (F2 review M4); the log says which wrote it
    return "git version " + ".".join(map(str, git_version()))


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="fork-branch roundtrip", description=__doc__.splitlines()[0])
    parser.add_argument("--engine", default=str(ENGINE), help="engine folder (default: this tree's)")
    parser.add_argument("--repo", help="upstream clone holding the pin (default: <engine>/work/vibepollo)")
    parser.add_argument("--exceptions", default=str(regen.EXCEPTIONS), help="names that may differ")
    parser.add_argument("--base-exceptions", help="the exceptions file at the merge-base; new names fail")
    parser.add_argument("--base-patches", help="engine/patches at the merge-base; a listed file changed "
                        "since then is not excused")
    parser.add_argument("--log", help="full detail (default: <engine>/work/fork-branch-roundtrip.log)")
    try:
        args = parser.parse_args(argv)
    except SystemExit as e:
        return 0 if e.code == 0 else 2
    engine = Path(args.engine).resolve()
    log_path = Path(args.log) if args.log else engine / "work" / "fork-branch-roundtrip.log"
    log: list[str] = []
    try:
        if not log_path.parent.is_dir():
            if args.log:
                raise RoundtripError(2, f"--log {args.log}: no such folder")
            log_path.parent.mkdir(parents=True)
        src = Path(args.repo) if args.repo else engine / "work" / "vibepollo"
        problems, verdict = roundtrip(engine, src, Path(args.exceptions),
                                      Path(args.base_exceptions) if args.base_exceptions else None, log,
                                      Path(args.base_patches) if args.base_patches else None)
    except (ValueError, GitError, OSError) as e:
        # A patch file that does not apply, parse or keep its trailer (an error naming the file,
        # RoundtripError 1) is a failed check; the rest (usage, config, git, disk) is a tool
        # error. The reason goes to the log either way: CI keeps the log
        named = isinstance(e, ValueError) and str(e).split(": ", 1)[0].endswith(".patch")
        code = getattr(e, "code", 1 if named else 2)
        log.append(str(e))
        print(f"fork-branch roundtrip: {e}", file=sys.stderr)
        return code
    finally:
        if log_path.parent.is_dir():
            log_path.write_text("".join(line + "\n" for line in log), encoding="utf-8")
    if len(problems) > MAX_LINES - 1:
        problems = problems[:MAX_LINES - 2] + [f"... {len(problems) - MAX_LINES + 2} more in {log_path}"]
    for line in problems:
        print(line)
    print(verdict)
    return 1 if verdict.startswith("FAIL") else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
