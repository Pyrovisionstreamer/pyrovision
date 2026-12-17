#!/usr/bin/env python3
"""Check that every action a workflow uses is pinned by its full commit id (GH-0.8, plan H9).

    check-action-pins.py [--repo DIR] [--verify] [--actions-url URL] [FILE ...]

Reads every `uses:` line (key may be quoted) of .gitea/workflows/*.yml and *.yaml, the drafts
under ci/ (ci/**/*.yml, *.yaml; ci/play-release/ goes to its own repository) and the public
GitHub workflows (public/.github/workflows/). FILE names other files instead. A line passes when
it is one of:

    uses: owner/repo[/path]@<40 hex digits> # <tag>     the tag the commit was resolved from
    uses: ./path                                         an action in this repository
    uses: docker://image@sha256:<64 hex digits>          an image by digest

Anything else fails: a tag or branch (`@v7.0.1`, `@main`), a short commit, a commit without its
tag comment, an expression, a `docker://` image by tag, or a `uses:` this check can't read.
Lines whose first non-blank character is `#` are skipped (a commented-out job is checked once
turned back on). An action and tag must name the same commit everywhere, and an action and
commit the same tag.

--verify also asks the action's source which commit each tag names now (git ls-remote, peeled)
and fails when it is not the pinned commit. The source is --actions-url/<owner>/<repo> (default
https://github.com: Gitea's DEFAULT_ACTIONS_URL is `github` unless the server sets `self`, and
ours mirrors no actions; docs/ci.md). Run it when moving a pin by hand: the sweep bot moves no
commit pin (tools/dev/sweep/bot-policy.json). Without --verify no network is needed.

Exit status 0 when every line passes, 1 with each problem listed (at most 20), 2 on a usage
error.
"""

import argparse
import glob
import os
import re
import subprocess
import sys

DEFAULT_GLOBS = [".gitea/workflows/*.yml", ".gitea/workflows/*.yaml", "ci/**/*.yml", "ci/**/*.yaml",
                 "public/.github/workflows/*.yml", "public/.github/workflows/*.yaml"]
USES = re.compile(r"""^\s*(?:-\s+)?(?P<k>['"]?)uses(?P=k)\s*:\s*(?P<q>['"]?)(?P<ref>[^\s'"#]+)(?P=q)\s*(?:#\s*(?P<tag>\S+)\s*)?$""")
ANY_USES = re.compile(r"""(?:^|[\s{,'"-])uses['"]?\s*:""")
REMOTE = re.compile(r"^(?P<repo>[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)(?P<path>/[^@]*)?@(?P<ver>.+)$")
COMMIT = re.compile(r"^[0-9a-f]{40}$")
DIGEST = re.compile(r"^docker://[^\s@]+@sha256:[0-9a-f]{64}$")
SHOWN = 20


def workflow_files(repo, names):
    if names:
        return [os.path.join(repo, n) if not os.path.isabs(n) else n for n in names]
    out = []
    for pat in DEFAULT_GLOBS:
        for f in sorted(glob.glob(os.path.join(repo, pat), recursive=True)):
            if os.path.isfile(f) and f not in out:
                out.append(f)
    return out


def scan(path, rel):
    """(problems, pins) for one file: pins [(rel, line, repo, commit, tag)]."""
    problems, pins = [], []
    with open(path, encoding="utf-8", errors="replace") as fh:
        lines = fh.read().split("\n")
    for n, line in enumerate(lines, 1):
        if line.lstrip().startswith("#") or not ANY_USES.search(line):
            continue
        m = USES.match(line)
        if not m:
            problems.append(f"{rel}:{n}: a uses: this check can't read (one `uses: <action>` per line): {line.strip()}")
            continue
        ref, tag = m.group("ref"), m.group("tag")
        if ref.startswith("./"):
            continue
        if ref.startswith("docker://"):
            if not DIGEST.match(ref):
                problems.append(f"{rel}:{n}: {ref} is not pinned by digest (docker://image@sha256:<64 hex>)")
            continue
        r = REMOTE.match(ref)
        if not r or "${{" in ref:
            problems.append(f"{rel}:{n}: {ref} is not an action this check knows (owner/repo@commit)")
            continue
        if not COMMIT.match(r.group("ver")):
            problems.append(f"{rel}:{n}: {ref} is not pinned by a full commit id (owner/repo@<40 hex> # <tag>)")
            continue
        if not tag:
            problems.append(f"{rel}:{n}: {ref} has no tag comment (# <tag> after the commit)")
            continue
        pins.append((rel, n, r.group("repo"), r.group("ver"), tag))
    return problems, pins


def consistency(pins):
    problems = []
    by_tag, by_commit = {}, {}
    for rel, n, repo, commit, tag in pins:
        first = by_tag.setdefault((repo.lower(), tag), (commit, rel, n))
        if first[0] != commit:
            problems.append(f"{rel}:{n}: {repo} {tag} is {commit} here but {first[0]} at {first[1]}:{first[2]}")
        first = by_commit.setdefault((repo.lower(), commit), (tag, rel, n))
        if first[0] != tag:
            problems.append(f"{rel}:{n}: {repo}@{commit} is called {tag} here but {first[0]} at {first[1]}:{first[2]}")
    return problems


def remote_commit(url, tag):
    """The commit tag names at url (an annotated tag peeled), or None; raises on a git error."""
    r = subprocess.run(["git", "ls-remote", "--", url, f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
                       capture_output=True, text=True, timeout=120,
                       env=dict(os.environ, GIT_TERMINAL_PROMPT="0"))
    if r.returncode != 0:
        raise RuntimeError((r.stderr.strip().splitlines() or ["git ls-remote failed"])[-1])
    refs = dict(reversed(ln.split("\t", 1)) for ln in r.stdout.splitlines() if "\t" in ln)
    return refs.get(f"refs/tags/{tag}^{{}}") or refs.get(f"refs/tags/{tag}")


def verify(pins, actions_url):
    problems, seen = [], {}
    for rel, n, repo, commit, tag in pins:
        key = (repo.lower(), tag)
        if key not in seen:
            url = f"{actions_url.rstrip('/')}/{repo}"
            try:
                seen[key] = ("ok", remote_commit(url, tag))
            except (RuntimeError, OSError, subprocess.TimeoutExpired) as e:
                seen[key] = ("error", str(e))
        state, got = seen[key]
        if state == "error":
            problems.append(f"{rel}:{n}: {repo} {tag}: can't ask {actions_url}: {got}")
        elif got is None:
            problems.append(f"{rel}:{n}: {repo} has no tag {tag} at {actions_url}")
        elif got != commit:
            problems.append(f"{rel}:{n}: {repo} {tag} is {got} at {actions_url}, not the pinned {commit}")
    return problems, len(seen)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--repo", default=os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..")))
    ap.add_argument("--verify", action="store_true", help="ask the actions' source which commit each tag names")
    ap.add_argument("--actions-url", default="https://github.com")
    ap.add_argument("files", nargs="*")
    a = ap.parse_args(argv)
    files = workflow_files(a.repo, a.files)
    if not files:
        print("check-action-pins: no workflow files found", file=sys.stderr)
        return 2
    problems, pins = [], []
    for f in files:
        if not os.path.isfile(f):
            problems.append(f"{f}: no such file")
            continue
        p, q = scan(f, os.path.relpath(f, a.repo))
        problems += p
        pins += q
    problems += consistency(pins)
    asked = 0
    if a.verify and not problems:
        p, asked = verify(pins, a.actions_url)
        problems += p
    for line in problems[:SHOWN]:
        print(line)
    if len(problems) > SHOWN:
        print(f"... and {len(problems) - SHOWN} more")
    if problems:
        print(f"check-action-pins: {len(problems)} problem(s) in {len(files)} file(s)")
        return 1
    extra = f"; {asked} tag(s) checked at {a.actions_url}" if a.verify else ""
    print(f"check-action-pins: {len(pins)} pinned uses in {len(files)} file(s), all by commit{extra}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
