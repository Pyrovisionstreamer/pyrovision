#!/usr/bin/env python3
"""Keep the Windows installer's sources as plain files, with one engine patch that applies them.

    overlay.py pull TREE [--pin SHA] [--force]
        copy the installer files that TREE (a git tree with the whole queue applied) changes
        against the pin into files/, and list the ones it removes in deleted.txt. base.txt
        records what each of them was in the pin
    overlay.py rewrite --repo DIR --pin SHA --branch IN --out OUT --installer [--log FILE]
        replay the queue branch IN (fork-branch export) as OUT, which is replaced: installer
        paths leave every patch, and the installer patch sets them
    overlay.py make [--repo DIR]
        write the installer patch again after an edit in files/; no other patch file changes

Every command takes --engine DIR (default: this tree's engine folder). paths.txt says which paths
are the installer's. Nothing here lists patches: rewrite takes the queue as it is, and refuses
when files/ is not what the queue leaves, naming the patch. make refuses a queue where a patch
other than the installer patch touches an installer path, and a pin that has another version of
a file than base.txt: files/ would undo upstream's change. The same input gives the same commits
and files.

Exit status: 0 ok, 1 refused, 2 usage or tool error.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import sys
import tempfile
from dataclasses import dataclass, field, replace
from pathlib import Path

ENGINE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ENGINE / "scripts"))
from forkbranch import envelope, export, regen, roundtrip  # noqa: E402
from forkbranch.gitx import ATTR_SOURCE, GitError, git  # noqa: E402

SUBJECT = "windows: installer sources from engine/packaging"
INSTALLER = "0265-windows-installer-sources-from-engine-packaging.patch"
BODY = """The Windows installer's sources are plain files in engine/packaging/windows-installer/files.
overlay.py there writes this patch from them: edit the files, then run overlay.py make.
"""
ABSENT = ("000000", "0" * 40)  # base.txt: the pin has no such file
# myers gives up on VibeshineInstaller.cs and writes thousands of lines more. Of the algorithms
# fork-branch reads back (envelope.ALGOS), histogram finds the short diff
ALGO = "histogram"
MAX_SHOWN = 12


class Refused(ValueError):
    """The queue or files/ is not in a state the tool may work on."""


@dataclass
class RewriteResult:
    dropped: list[str]  # patches left without a change
    tip: str
    shrunk: list[str] = field(default_factory=list)  # patches that lost a part


@dataclass
class Commit:
    sha: str
    author: tuple[str, str, str]  # name, email, raw date
    message: str
    env: envelope.Envelope | None

    @property
    def label(self) -> str:
        return self.env.name if self.env else self.message.split("\n", 1)[0]

    @property
    def is_installer(self) -> bool:
        return self.label in (INSTALLER, SUBJECT)


def overlay_dir(engine: Path) -> Path:
    return Path(engine) / "packaging" / "windows-installer"


def path_rule(overlay: Path):
    """Whether a path is the installer's, from paths.txt."""
    lines = (overlay / "paths.txt").read_text(encoding="utf-8").splitlines()
    rules = [re.compile(line) for line in lines if line.strip() and not line.startswith("#")]
    if not rules:
        raise ValueError(f"{overlay / 'paths.txt'} has no pattern")
    return lambda path: any(r.match(path) for r in rules)


# Git trees as {path: (mode, blob)}

def entries(repo: Path, rev: str) -> dict[str, tuple[str, str]]:
    out = {}
    for row in git(repo, "ls-tree", "-r", "-z", "--full-tree", rev).split("\0")[:-1]:
        head, path = row.split("\t", 1)
        mode, _, blob = head.split(" ")
        out[path] = (mode, blob)
    return out


def write_tree(repo: Path, tree: dict[str, tuple[str, str]]) -> str:
    gitdir = git(repo, "rev-parse", "--absolute-git-dir").strip()
    with tempfile.TemporaryDirectory(prefix="overlay-", dir=gitdir) as d:
        env = {"GIT_INDEX_FILE": os.path.join(d, "index")}
        rows = "".join(f"{mode} {blob}\t{path}\0" for path, (mode, blob) in tree.items())
        git(repo, "update-index", "-z", "--index-info", input=rows, env=env)
        return git(repo, "write-tree", env=env).strip()


def changed(a: dict, b: dict) -> set[str]:
    return {p for p in a.keys() | b.keys() if a.get(p) != b.get(p)}


def with_paths(tree: dict, rule, source: dict) -> dict:
    """tree with the paths of rule as source has them."""
    out = {p: e for p, e in tree.items() if not rule(p)}
    out.update((p, e) for p, e in source.items() if rule(p))
    return out


# files/ and deleted.txt

def pull(tree: Path, pin: str, overlay: Path, force: bool = False) -> str:
    """Fill files/ and deleted.txt from the commit checked out in tree. Returns the count line."""
    tree, overlay = Path(tree), Path(overlay)
    rule = path_rule(overlay)
    if git(tree, "merge-base", "--is-ancestor", pin, "HEAD", check=False).returncode:
        raise Refused(f"{tree} is not a tree with patches on {pin}")
    old = {p: e for p, e in entries(tree, pin).items() if rule(p)}
    new = {p: e for p, e in entries(tree, "HEAD").items() if rule(p)}
    dirty = [p for p in (git(tree, "diff", "--name-only", "-z", "HEAD")
                         + git(tree, "ls-files", "--others", "--exclude-standard", "-z")).split("\0") if p and rule(p)]
    if dirty:
        raise Refused(f"{tree} has uncommitted changes in {dirty[0]}; pull reads the commit")
    keep = sorted(p for p, e in new.items() if old.get(p) != e)
    odd = [p for p in keep if new[p][0] not in ("100644", "100755")]
    if odd:
        raise Refused(f"{odd[0]} is not a regular file")
    deleted = sorted(old.keys() - new.keys())
    logged = set(git(tree, "log", "--no-renames", "--format=", "--name-only", "-z", f"{pin}..HEAD").split("\0"))
    transient = {p for p in logged if p and rule(p)} - old.keys() - new.keys()

    files = overlay / "files"
    want = {p: (new[p][0], git(tree, "cat-file", "blob", new[p][1]).encode("utf-8", "surrogateescape")) for p in keep}
    have = {p: (mode, path.read_bytes()) for p, mode, path in _on_disk(files)}
    text = "".join(p + "\n" for p in deleted)
    listing, base = overlay / "deleted.txt", overlay / "base.txt"
    base_text = _base_text({p: old.get(p, ABSENT) for p in keep + deleted})
    if have != want or _text(listing) != text or _text(base) != base_text:
        if not force and (regen._unsaved(files) or any(f.exists() and _unsaved_file(f) for f in (listing, base))):
            raise Refused(f"{overlay} has files git does not have; commit them or pass --force")
        base.unlink(missing_ok=True)  # written last: without it, make refuses what a stopped pull left
        if files.exists():
            shutil.rmtree(files)
        for p, (mode, data) in want.items():
            dest = files / p
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
            dest.chmod(0o755 if mode == "100755" else 0o644)
        listing.write_text(text, encoding="utf-8")
        base.write_text(base_text, encoding="utf-8")
    total = len(keep) + len(deleted) + len(transient)
    return f"{total} paths: {len(keep)} files, {len(deleted)} deleted, {len(transient)} transient"


def _text(path: Path) -> str | None:
    return path.read_text(encoding="utf-8") if path.is_file() else None


def _base_text(base: dict[str, tuple[str, str]]) -> str:
    return "".join(f"{mode} {blob} {p}\n" for p, (mode, blob) in sorted(base.items()))


def _unsaved_file(path: Path) -> bool:
    top = next((d for d in path.resolve().parents if (d / ".git").exists()), None)
    return bool(top and git(top, "status", "--porcelain", "--ignored", "--", str(path.resolve())).strip())


def _on_disk(files: Path):
    """(path, mode, file) of everything in files/."""
    for path in sorted(files.rglob("*")):
        if path.is_symlink() or path.is_file():
            if path.is_symlink():
                raise Refused(f"{path} is a symbolic link")
            yield path.relative_to(files).as_posix(), "100755" if path.stat().st_mode & 0o100 else "100644", path


def installer_paths(repo: Path, pin_tree: dict, overlay: Path, rule) -> tuple[dict, str]:
    """The installer paths as files/ and deleted.txt set them on the pin, and base.txt with the
    files added by hand since the pull. Stores the blobs in repo."""
    recorded = _text(overlay / "base.txt")
    if not (overlay / "files").is_dir() or _text(overlay / "deleted.txt") is None or recorded is None:
        raise Refused(f"{overlay} has no files/, deleted.txt and base.txt; run overlay.py pull first")
    disk = list(_on_disk(overlay / "files"))
    deleted = _text(overlay / "deleted.txt").splitlines()
    upstream = {p: e for p, e in pin_tree.items() if rule(p)}
    base = {p: (mode, blob) for mode, blob, p in (line.split(" ", 2) for line in recorded.splitlines())}
    moved = [p for p, e in base.items() if upstream.get(p, ABSENT) != e]
    if moved:
        raise Refused("upstream changed these files since the last pull, and files/ would undo that. Run "
                      "engine/scripts/apply.sh, then overlay.py pull engine/work/vibepollo, which takes "
                      "both changes, then make:\n" + _shown(moved))
    missing = sorted(base.keys() - {p for p, _, _ in disk} - set(deleted))
    if missing:
        raise Refused("neither in files/ nor in deleted.txt. Restore the file, list it in deleted.txt, or, "
                      "to drop our change to it, take its line out of base.txt:\n" + _shown(missing))
    out = dict(upstream)
    for p in deleted:
        if p not in out:
            raise Refused(f"deleted.txt: {p} is not an installer path of the pin; run overlay.py pull")
        del out[p]
    for p, _, _ in disk:
        if not rule(p):
            raise Refused(f"files/{p} is not an installer path (paths.txt)")
        if p in deleted:
            raise Refused(f"{p} is in files/ and in deleted.txt")
    names = "".join(f"{path.resolve()}\n" for _, _, path in disk)
    blobs = git(repo, "hash-object", "-w", "--no-filters", "--stdin-paths", input=names).split()
    out.update((p, (mode, blob)) for (p, mode, _), blob in zip(disk, blobs, strict=True))
    return out, _base_text({p: upstream.get(p, ABSENT) for p in [d[0] for d in disk] + deleted})


# The queue

def read_commit(repo: Path, sha: str) -> Commit:
    head, message = git(repo, "cat-file", "commit", sha).split("\n\n", 1)
    who = next(line for line in head.split("\n") if line.startswith("author "))
    name, email, date = re.fullmatch(r"author (.*) <(.*)> (\d+ [+-]\d{4})", who).groups()
    return Commit(sha, (name, email, date), message, envelope.split_message(message)[1])


def commit_tree(repo: Path, tree: str, parent: str, author: tuple[str, str, str], message: str) -> str:
    name, email, date = author
    # The committer as export sets it, so the same commits come out anywhere
    env = {"GIT_AUTHOR_NAME": name, "GIT_AUTHOR_EMAIL": email, "GIT_AUTHOR_DATE": date,
           **export.COMMITTER, "GIT_COMMITTER_DATE": date}
    return git(repo, "commit-tree", tree, "-p", parent, input=message, env=env).strip()


def _index_headers(repo: Path, sha: str) -> list[str]:
    """The `diff --git` line above each index line of the commit's patch file."""
    lines = git(repo, ATTR_SOURCE, "format-patch", "-1", "--stdout", "--full-index", "--binary", sha).split("\n")
    return [next(line for line in reversed(lines[:i]) if line.startswith("diff --git "))
            for i, _ in envelope._index_lines(lines)]


def _fit_envelope(repo: Path, old: Commit, new_sha: str) -> envelope.Envelope:
    """old's envelope for a commit that lost files. A list of index hash lengths has one pair per
    index line, so the pairs of the lost lines go too."""
    pairs = old.env.abbrev
    if not pairs or (len(pairs) == 1 and pairs[0][0] == pairs[0][1]):
        return old.env
    by_file = dict(zip(_index_headers(repo, old.sha), pairs, strict=True))
    return replace(old.env, abbrev=tuple(by_file.get(h, (40, 40)) for h in _index_headers(repo, new_sha)))


def _with_envelope(message: str, env: envelope.Envelope) -> str:
    return envelope.split_message(message)[0] + "\n\n" + envelope.to_trailer(env) + "\n"


def _installer_commit(repo: Path, tree: str, parent: str, old: Commit | None, date: str) -> str:
    """The installer patch's commit. An existing one keeps its author, message and trailer, but for
    the diff algorithm."""
    if old and old.env:
        env = replace(old.env, abbrev=((40, 40),), algo=ALGO)
        return commit_tree(repo, tree, parent, old.author, _with_envelope(old.message, env))
    author = (export.COMMITTER["GIT_COMMITTER_NAME"], export.COMMITTER["GIT_COMMITTER_EMAIL"],
              date.split(" ")[0] + " +0000")
    message = f"{SUBJECT}\n\n{BODY}"
    # The trailer holds the number: patches with a higher one may follow, where regen's
    # --first-new does not reach. The file's From line names the commit without the trailer.
    env = envelope.Envelope(name=INSTALLER, from_sha=commit_tree(repo, tree, parent, author, message), num=None,
                            sig=".".join(map(str, roundtrip.CHECKED_GIT)), abbrev=((40, 40),), algo=ALGO)
    return commit_tree(repo, tree, parent, author, _with_envelope(message.rstrip("\n"), env))


def _shown(lines) -> str:
    more = f"\n... {len(lines) - MAX_SHOWN} more" if len(lines) > MAX_SHOWN else ""
    return "\n".join(lines[:MAX_SHOWN]) + more


def _refuse_touched(touched: dict[str, str], paths, why: str):
    """Refuse for paths, naming the patch that last touched each."""
    lines = [f"{touched.get(p, 'no patch')}: {p}" for p in sorted(paths)]
    if lines:
        raise Refused(f"{why}\n{_shown(lines)}")


def rewrite(repo: Path, pin: str, branch: str, out: str, overlay: Path | None = None,
            only_installer: bool = False) -> RewriteResult:
    """Replay pin..branch as out. only_installer (make) refuses a queue where another patch
    touches an installer path, and lets files/ differ from what the queue leaves."""
    repo = Path(repo)
    overlay = Path(overlay) if overlay else overlay_dir(ENGINE)
    if out == branch:
        raise ValueError("--out must be another branch than --branch")
    commits = [read_commit(repo, sha) for sha in regen._commits(repo, pin, branch)]
    if sum(c.is_installer for c in commits) > 1:
        raise Refused(f"{branch} has more than one installer patch")
    pin_tree = entries(repo, pin)
    trees = {c.sha: entries(repo, c.sha) for c in commits}

    rule = path_rule(overlay)
    ours, _ = installer_paths(repo, pin_tree, overlay, rule)
    touched, before = {}, pin_tree
    for c in commits:
        other = [p for p in changed(before, trees[c.sha]) if not rule(p)] if c.is_installer else []
        if other:
            raise Refused(f"{c.label} changes files that are not the installer's (paths.txt); move "
                          f"them to a patch of their own:\n{_shown(sorted(other))}")
        if not (only_installer and c.is_installer):
            touched.update((p, c.label) for p in changed(before, trees[c.sha]) if rule(p))
        before = trees[c.sha]
    if only_installer:
        _refuse_touched(touched, touched, "installer paths change in files/ only; pull and rewrite "
                        "the queue, or drop the change from")
    else:
        left = {p: e for p, e in before.items() if rule(p)}
        _refuse_touched(touched, changed(left, ours), "files/ and deleted.txt are not what the queue "
                        "leaves; run overlay.py pull on its tree. Last changed by")
    old_installer = next((c for c in commits if c.is_installer), None)
    commits = [c for c in commits if not c.is_installer]
    # Its place by number, or the end
    at = next((i for i, c in enumerate(commits) if c.env and c.env.name > INSTALLER), len(commits))

    result = RewriteResult([], "")
    parent, parent_tree = pin, git(repo, "rev-parse", f"{pin}^{{tree}}").strip()
    last_date = "0 +0000"

    def add_installer():
        nonlocal parent, parent_tree
        tree = write_tree(repo, with_paths(entries(repo, parent), rule, ours))
        if tree == parent_tree:
            raise Refused("files/ and deleted.txt change nothing against the pin")
        parent = _installer_commit(repo, tree, parent, old_installer, last_date)
        parent_tree = tree

    for i, c in enumerate(commits):
        if i == at:
            add_installer()
        was = trees[c.sha]
        new = with_paths(was, rule, ours if i >= at else pin_tree)
        last_date = c.author[2]
        tree = git(repo, "rev-parse", f"{c.sha}^{{tree}}").strip() if new == was else write_tree(repo, new)
        if tree == parent_tree:
            result.dropped.append(c.label)
            continue
        old_parent = git(repo, "rev-parse", f"{c.sha}^").strip()
        if (parent, new) == (old_parent, was):
            sha = c.sha
        else:
            sha = commit_tree(repo, tree, parent, c.author, c.message)
            lost = changed(entries(repo, old_parent), was) != changed(entries(repo, parent), new)
            if lost:
                result.shrunk.append(c.label)
                if c.env and (env := _fit_envelope(repo, c, sha)) != c.env:
                    sha = commit_tree(repo, tree, parent, c.author, _with_envelope(c.message, env))
        parent, parent_tree = sha, tree
    if at == len(commits):
        add_installer()

    if not only_installer:
        want = git(repo, "rev-parse", f"refs/heads/{branch}^{{tree}}").strip()
        if parent_tree != want:
            raise RuntimeError(f"the rewritten queue gives tree {parent_tree}, {branch} has {want}")
    git(repo, "branch", "-f", "--no-track", out, parent)
    result.tip = parent
    return result


def make(engine: Path, repo: Path | None = None) -> bool:
    """Write the installer patch from files/. Returns whether its file changed."""
    engine = Path(engine).resolve()
    repo = Path(repo) if repo else engine / "work" / "vibepollo"
    patch = engine / "patches" / INSTALLER
    if not patch.is_file():
        raise Refused(f"engine/patches has no {INSTALLER}; overlay.py rewrite --installer makes it")
    pin = export.upstream_commit(engine)
    # Branches of its own: --force would drop unfinished work on fork-branch's
    export.export(engine, repo, "pyrovision/overlay-in", engine / "work" / "overlay", True)
    rewrite(repo, pin, "pyrovision/overlay-in", "pyrovision/overlay-out", overlay_dir(engine), only_installer=True)
    # Only this file is copied: regen also normalises the files in roundtrip-exceptions.txt
    out = engine / "work" / "overlay-out"
    regen.regen(repo, pin, "pyrovision/overlay-out", out, None)
    data = (out / INSTALLER).read_bytes()
    wrote = patch.read_bytes() != data
    if wrote:
        patch.write_bytes(data)
    overlay = overlay_dir(engine)
    (overlay / "base.txt").write_text(
        installer_paths(repo, entries(repo, pin), overlay, path_rule(overlay))[1], encoding="utf-8")
    return wrote


def _report(result: RewriteResult, out: str, log: str | None):
    lines = [f"dropped {n}" for n in result.dropped] + [f"shrunk {n}" for n in result.shrunk]
    if log:
        Path(log).write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    for line in lines[:MAX_SHOWN]:
        print(line)
    if len(lines) > MAX_SHOWN:
        print(f"... {len(lines) - MAX_SHOWN} more" + (f" in {log}" if log else "; use --log FILE"))
    print(f"{out} at {result.tip}: {len(result.dropped)} patches dropped, {len(result.shrunk)} shrunk")


def main(argv: list[str]) -> int:
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--engine", default=str(ENGINE), help="engine folder (default: this tree's)")
    parser = argparse.ArgumentParser(prog="overlay.py", description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("pull", parents=[common])
    p.add_argument("tree")
    p.add_argument("--pin", help="upstream commit (default: commit= of UPSTREAM)")
    p.add_argument("--force", action="store_true", help="replace files git does not have")
    p = sub.add_parser("rewrite", parents=[common])
    for name in ("--repo", "--pin", "--branch", "--out"):
        p.add_argument(name, required=True)
    p.add_argument("--installer", action="store_true", required=True)
    p.add_argument("--log", help="write every changed patch here")
    p = sub.add_parser("make", parents=[common])
    p.add_argument("--repo", help="upstream clone holding the pin (default: <engine>/work/vibepollo)")
    args = parser.parse_args(argv)
    engine = Path(args.engine).resolve()
    try:
        if args.command == "pull":
            print(pull(Path(args.tree), args.pin or export.upstream_commit(engine), overlay_dir(engine), args.force))
        elif args.command == "make":
            print(f"{'Wrote' if make(engine, args.repo) else 'Unchanged:'} {INSTALLER}")
        else:
            _report(rewrite(Path(args.repo), args.pin, args.branch, args.out, overlay_dir(engine)), args.out, args.log)
        return 0
    except (Refused, regen.RegenError) as e:
        print(f"overlay.py {args.command}: {e}", file=sys.stderr)
        return getattr(e, "code", 1)
    except (GitError, OSError, ValueError, RuntimeError) as e:
        print(f"overlay.py {args.command}: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
