"""Try the queue branch on a newer upstream commit, and keep the conflict resolutions.

    fork-branch rebase-try --onto <tag:latest|master|canary|40hex> [--mirror DIR] [--engine DIR]
        [--repo DIR] [--branch NAME] [--rerere DIR] [--out DIR] [--log FILE]
    fork-branch rerere-save [--engine DIR] [--repo DIR] [--to DIR]

rebase-try copies the branch to pyrovision/pin-try in <engine>/work/fork-branch-try, rebases
it with git's 3-way merge and a shared rerere cache, and writes one result per patch to
<out>/pin-try-<YYYY-MM-DD>-<target 12>.{json,md}. The source branch never moves. Exit 0
whenever the try ran, 2 on a usage, fetch or git error.
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
import shutil
import sys
from pathlib import Path

from . import envelope, gitx

ENGINE = Path(__file__).resolve().parents[2]
GIT_FLOOR = (2, 26, 0)
RESULTS = ("clean", "rerere", "conflict", "empty")
# The rebase writes commits; the sealed config has no identity and a runner may not guess one
COMMITTER = {"GIT_COMMITTER_NAME": "Pyrovision", "GIT_COMMITTER_EMAIL": "pyrovision@users.noreply.github.com"}
RERERE = ("-c", "rerere.enabled=true", "-c", "rerere.autoupdate=true")
# The mirror is a blobless partial clone: a lookup of a missing object must not reach GitHub
# (git 2.45 and newer honour this; older git may fetch lazily)
MIRROR_ENV = {"GIT_NO_LAZY_FETCH": "1"}
_HEX = re.compile(r"[0-9a-f]{40}\Z")
_RR_ID = re.compile(r"[0-9a-f]{40,64}\Z")
_DESCRIBE = re.compile(r"-(\d+)-g([0-9a-f]+)\Z")
ROWS = 15


class TryError(Exception):
    """The try could not run: exit 2 with this message."""


def empty_flag(version: tuple[int, int, int]) -> str:
    # --empty=stop is new in 2.45; ask is its older name (2.56 still takes it, with a warning)
    return "--empty=stop" if tuple(version) >= (2, 45, 0) else "--empty=ask"


def describe_version(describe: str) -> str:
    """UPSTREAM's version form of a `git describe --tags --abbrev=7` line."""
    v = describe.strip()
    if v.startswith("v"):
        v = v[1:]
    return _DESCRIBE.sub(r".\1.g\2", v)


def read_upstream(engine: Path) -> dict[str, str]:
    """The key=value lines of <engine>/UPSTREAM (a shell file; only plain assignments matter)."""
    values = {}
    for line in (engine / "UPSTREAM").read_text(encoding="utf-8").splitlines():
        m = re.match(r"([A-Za-z_][A-Za-z0-9_]*)=(.*)\Z", line)
        if m:
            values[m.group(1)] = m.group(2).strip().strip('"')
    for key in ("repo", "commit"):
        if key not in values:
            raise TryError(f"{engine / 'UPSTREAM'} has no {key}=")
    return values


def _commit(repo: Path, rev: str, env: dict[str, str] | None = None) -> str | None:
    out = gitx.git(repo, "rev-parse", "-q", "--verify", rev + "^{commit}", check=False, env=env)
    return out.strip() if out.returncode == 0 else None


def resolve_onto(onto: str, mirror: Path | None) -> tuple[str, str | None, str | None]:
    """(target sha, target_ref, mirror master sha or None). Runs before anything is written, so
    a bad --onto leaves no worktree and no report."""
    master = None
    if mirror is not None:
        master = (_commit(mirror, "refs/heads/master", MIRROR_ENV)
                  or _commit(mirror, "refs/remotes/origin/master", MIRROR_ENV))
    if _HEX.match(onto):
        return onto, None, master
    if onto not in ("tag:latest", "master", "canary"):
        raise TryError(f"--onto takes tag:latest, master, canary or a 40-hex commit, not {onto!r}")
    if mirror is None:
        raise TryError(f"--onto {onto} needs --mirror")
    if onto == "canary":
        # No fallback to master: a try on the wrong target would read as canary's
        sha = _commit(mirror, "refs/heads/canary", MIRROR_ENV)
        if sha is None:
            raise TryError(f"the mirror {mirror} has no refs/heads/canary")
        return sha, "refs/heads/canary", master
    if master is None:
        raise TryError(f"the mirror {mirror} has no refs/heads/master or refs/remotes/origin/master")
    if onto == "master":
        return master, "master", master
    tag = gitx.git(mirror, "describe", "--tags", "--abbrev=0", master, check=False, env=MIRROR_ENV)
    if tag.returncode != 0:
        raise TryError(f"no tag before master in {mirror}")
    tag = tag.strip()
    return _commit(mirror, f"refs/tags/{tag}", MIRROR_ENV), tag, master


def _name(repo: Path, sha: str) -> str:
    """The patch file name from the commit's trailer; a commit without one (an edit not yet
    regenerated) is named by its sha and subject."""
    msg = gitx.git(repo, "log", "-1", "--format=%B", sha)
    _, env = envelope.split_message(msg)
    if env is not None:
        return env.name
    return f"{sha[:12]} {msg.splitlines()[0] if msg.strip() else ''}".rstrip()


def _touched(repo: Path, sha: str) -> set[str]:
    out = gitx.git(repo, "diff-tree", "--no-commit-id", "--name-only", "-r", "--no-renames", sha)
    return set(out.splitlines())


def _git_path(wt: Path, name: str) -> Path:
    # Relative to the worktree on older git; --path-format=absolute is newer than the floor
    p = Path(gitx.git(wt, "rev-parse", "--git-path", name).strip())
    return p if p.is_absolute() else wt / p


def _rr_ids(folder: Path):
    if not folder.is_dir():
        return []
    return sorted(d for d in folder.iterdir() if d.is_dir() and _RR_ID.match(d.name))


def _prepare_worktree(repo: Path, wt: Path, branch: str, log) -> None:
    listed = gitx.git(repo, "worktree", "list", "--porcelain")
    paths = {Path(line[len("worktree "):]).resolve() for line in listed.splitlines() if line.startswith("worktree ")}
    if wt.resolve() in paths:
        gitx.git(repo, "worktree", "remove", "--force", "--force", str(wt))
        log(f"removed the last try's worktree {wt}")
    gitx.git(repo, "worktree", "prune")
    if wt.exists():
        raise TryError(f"{wt} exists and is not a worktree of {repo}; remove it")
    wt.parent.mkdir(parents=True, exist_ok=True)
    gitx.git(repo, "worktree", "add", "-q", "--force", "-B", "pyrovision/pin-try", str(wt), branch)


def _rebase(wt: Path, *args: str):
    return gitx.git(wt, *RERERE, "rebase", *args, check=False, env={**COMMITTER, "GIT_EDITOR": "true"})


def try_onto(engine: Path, repo: Path, branch: str | None, onto: str, mirror: Path | None,
             rerere: Path | None, log=lambda line: None) -> dict:
    """Run the try and return the report (the JSON fields of the plan)."""
    upstream = read_upstream(engine)
    pin = upstream["commit"]
    branch = branch or f"pyrovision/queue-{pin[:12]}"
    target, target_ref, master = resolve_onto(onto, mirror)
    log(f"pin {pin}; target {target} ({target_ref or 'commit'})")

    if mirror is not None and master is not None:
        has_pin = _commit(mirror, pin, MIRROR_ENV) is not None
        behind = int(gitx.git(mirror, "rev-list", "--count", f"{pin}..{master}", env=MIRROR_ENV)) if has_pin else None
        d = gitx.git(mirror, "describe", "--tags", "--abbrev=7", target, check=False, env=MIRROR_ENV)
        version = describe_version(d) if d.returncode == 0 and d.strip() else None
    else:
        behind = version = None

    if _commit(repo, pin) is None:
        raise TryError(f"pin {pin[:12]} is not in {repo}: run engine/scripts/fetch.sh --commit-only first")
    if _commit(repo, f"refs/heads/{branch}") is None:
        raise TryError(f"no branch {branch} in {repo}: run fork-branch export first")
    if rerere is not None and not rerere.is_dir():
        raise TryError(f"no rerere folder {rerere}")
    if _commit(repo, target) is None:
        log(f"fetching {target} at depth 1 from {upstream['repo']}")
        f = gitx.git(repo, "fetch", "-q", "--no-tags", "--depth", "1", upstream["repo"], target, check=False)
        if f.returncode != 0 or _commit(repo, "FETCH_HEAD") != target:
            raise TryError(f"fetch of {target[:12]} from {upstream['repo']} failed: "
                           + " ".join(f.stderr.strip().splitlines()[-2:]))
    target_date = gitx.git(repo, "log", "-1", "--format=%cI", target).strip()

    commits = gitx.git(repo, "rev-list", "--reverse", "--no-merges", f"{pin}..refs/heads/{branch}").split()
    names = {sha: _name(repo, sha) for sha in commits}
    touched = {sha: _touched(repo, sha) for sha in commits}

    wt = engine / "work" / "fork-branch-try"
    _prepare_worktree(repo, wt, branch, log)
    if rerere is not None:
        cache = _git_path(wt, "rr-cache")
        for d in _rr_ids(rerere):
            shutil.copytree(d, cache / d.name, dirs_exist_ok=True)
        log(f"copied {len(_rr_ids(rerere))} resolutions from {rerere} to {cache}")

    stops: dict[str, tuple[str, list[str]]] = {}
    r = _rebase(wt, "--onto", target, pin, "pyrovision/pin-try", empty_flag(gitx.git_version()))
    try:
        while r.returncode != 0:
            head = _commit(wt, "REBASE_HEAD")
            if head is None:
                raise TryError("rebase failed without stopping on a commit: "
                               + " ".join(r.stderr.strip().splitlines()[-2:]))
            if head in stops or head not in names:
                raise TryError(f"rebase stopped on {head[:12]} " + ("again" if head in stops else "outside the queue"))
            unmerged = gitx.git(wt, "diff", "--name-only", "--diff-filter=U").split("\n")
            unmerged = sorted(set(p for p in unmerged if p))
            if unmerged:
                stops[head] = ("conflict", unmerged)
                action = "--skip"
            elif gitx.git(wt, "diff", "--cached", "--quiet", "HEAD", check=False).returncode == 0:
                stops[head] = ("empty", [])
                action = "--skip"
            else:
                # rerere staged every path; it no longer lists them, so name what the pick changes
                staged = gitx.git(wt, "diff", "--cached", "--name-only", "HEAD").split("\n")
                stops[head] = ("rerere", sorted(p for p in staged if p))
                action = "--continue"
            log(f"{names[head]}: {stops[head][0]} {' '.join(stops[head][1])}")
            r = _rebase(wt, action)
    except BaseException:
        _rebase(wt, "--abort")
        raise

    # A commit that never stopped and is not on the result was dropped: empty, not clean. The
    # rebase's upstream is the pin, so git should drop nothing; this keeps a drop from reading clean
    landed = {_name(wt, sha) for sha in gitx.git(wt, "rev-list", f"{target}..pyrovision/pin-try").split()}
    patches = []
    skipped: list[str] = []
    for sha in commits:
        result, paths = stops.get(sha, ("clean" if names[sha] in landed else "empty", []))
        after = [s for s in skipped if touched[s] & touched[sha]]
        patches.append({"name": names[sha], "result": result, "paths": paths,
                        "after_skip": [names[s] for s in after]})
        if result == "conflict":
            skipped.append(sha)
    counts = {k: sum(1 for p in patches if p["result"] == k) for k in RESULTS}
    return {"pin": pin, "target": target, "target_ref": target_ref, "target_date": target_date,
            "version": version, "behind": behind, "patches": patches, "counts": counts}


def summary(report: dict) -> str:
    c = report["counts"]
    behind = "?" if report["behind"] is None else report["behind"]
    return (f"Pin try onto {report['target_ref'] or report['target'][:12]} ({report['target'][:12]}, "
            f"{report['target_date']}, {behind} commits after the pin): {c['clean']} clean, "
            f"{c['rerere']} rerere, {c['conflict']} conflict, {c['empty']} empty")


def _row(p: dict) -> str:
    row = f"{p['name']}: {' '.join(p['paths']) or '-'}"
    return row + (f" (after {', '.join(p['after_skip'])})" if p["after_skip"] else "")


def markdown(report: dict) -> str:
    lines = [f"# {summary(report)}", "",
             f"Pin `{report['pin']}`, target `{report['target']}`, version {report['version'] or 'unknown'}.", "",
             "| Patch | Result | Paths | After skipping |", "|---|---|---|---|"]
    for p in report["patches"]:
        lines.append(f"| {p['name']} | {p['result']} | {' '.join(p['paths'])} | {' '.join(p['after_skip'])} |")
    return "\n".join(lines) + "\n"


def write_report(report: dict, out: Path, today: datetime.date) -> Path:
    out.mkdir(parents=True, exist_ok=True)
    stem = out / f"pin-try-{today.isoformat()}-{report['target'][:12]}"
    stem.with_suffix(".md").write_text(markdown(report), encoding="utf-8")
    path = stem.with_suffix(".json")
    path.write_text(json.dumps(report, indent=1) + "\n", encoding="utf-8")
    return path


def save_rerere(repo: Path, to: Path) -> int:
    """Copy each resolution (an rr-cache entry with a postimage) of repo into to; return how
    many were new."""
    added = 0
    for d in _rr_ids(_git_path(repo, "rr-cache")):
        if not any(f.name.startswith("postimage") for f in d.iterdir()):
            continue
        if not (to / d.name).exists():
            added += 1
        shutil.copytree(d, to / d.name, dirs_exist_ok=True)
    return added


def _usage_error(parser, argv):
    try:
        return parser.parse_args(argv), None
    except SystemExit as e:
        return None, (0 if e.code == 0 else 2)


def main(argv: list[str]) -> int:
    cmd, rest = argv[0], argv[1:]
    if cmd == "rerere-save":
        p = argparse.ArgumentParser(prog="fork-branch rerere-save")
        p.add_argument("--engine", default=str(ENGINE))
        p.add_argument("--repo", help="default <engine>/work/vibepollo")
        p.add_argument("--to", help="default tools/dev/fork-branch/rr-cache beside the engine")
        args, code = _usage_error(p, rest)
        if args is None:
            return code
        engine = Path(args.engine)
        to = Path(args.to) if args.to else engine.parent / "tools" / "dev" / "fork-branch" / "rr-cache"
        to.mkdir(parents=True, exist_ok=True)
        n = save_rerere(Path(args.repo) if args.repo else engine / "work" / "vibepollo", to)
        print(f"rerere-save: {n} new resolutions in {to}")
        return 0

    p = argparse.ArgumentParser(prog="fork-branch rebase-try")
    p.add_argument("--onto", required=True, help="tag:latest, master, canary or a 40-hex commit")
    p.add_argument("--mirror", help="bare upstream mirror for refs, tags and distance")
    p.add_argument("--engine", default=str(ENGINE))
    p.add_argument("--repo", help="default <engine>/work/vibepollo")
    p.add_argument("--branch", help="default pyrovision/queue-<first 12 of the pin>")
    p.add_argument("--rerere", help="saved resolutions (default tools/dev/fork-branch/rr-cache beside the engine)")
    p.add_argument("--out", help="report folder (default <engine>/work/pin-try)")
    p.add_argument("--log", help="write every line here")
    args, code = _usage_error(p, rest)
    if args is None:
        return code
    # Before any other git call: an old git would fail later in a less clear way
    if gitx.git_version() < GIT_FLOOR:
        print("fork-branch: git 2.26 or newer needed", file=sys.stderr)
        return 2
    engine = Path(args.engine)
    lines: list[str] = []
    if args.rerere:
        rerere = Path(args.rerere)
    else:
        rerere = engine.parent / "tools" / "dev" / "fork-branch" / "rr-cache"
        rerere = rerere if rerere.is_dir() else None
    try:
        report = try_onto(engine, Path(args.repo) if args.repo else engine / "work" / "vibepollo", args.branch,
                          args.onto, Path(args.mirror) if args.mirror else None, rerere, lines.append)
    except TryError as e:
        print(f"fork-branch rebase-try: {e}", file=sys.stderr)
        _write_log(args.log, lines + [f"error: {e}"])
        return 2
    # The report's date is the run's (the upstream watch ages it from the name), in UTC like CI
    path = write_report(report, Path(args.out) if args.out else engine / "work" / "pin-try",
                        datetime.datetime.now(datetime.timezone.utc).date())
    conflicts = [p for p in report["patches"] if p["result"] == "conflict"]
    out = [summary(report)] + [_row(p) for p in conflicts[:ROWS]]
    if len(conflicts) > ROWS:
        out.append(f"... and {len(conflicts) - ROWS} more conflicts")
    out.append(f"Report: {path}")
    print("\n".join(out))
    _write_log(args.log, lines + [_row(p) + f" [{p['result']}]" for p in report["patches"]] + out)
    return 0


def _write_log(log: str | None, lines: list[str]) -> None:
    if log:
        Path(log).parent.mkdir(parents=True, exist_ok=True)
        Path(log).write_text("\n".join(lines) + "\n", encoding="utf-8")
