#!/usr/bin/env python3
"""Which optional jobs a run needs, from the files the branch changes (engine.yml's changes job;
docs/ci.md, "What runs when").

    changed-paths.py [--base <commit>] [--bump-only <file>=<regex> ...]
                     --out <name> <pattern> [<pattern> ...] [--out ...]
                     [--touching <name> <pattern> <regex> ...]

Gitea filters paths per workflow, not per job, so this prints `<name>=true|false` for each --out
<name> on stdout and appends it to $GITHUB_OUTPUT when set. A job then runs
`if: needs.changes.outputs.<name> == 'true'`.

Every answer is `true` when $GITHUB_EVENT_NAME is schedule or workflow_dispatch, or when there is
no base to compare with: a run that can't tell runs everything. Every answer is `false` when --base
is all zeros and HEAD is on origin/main: the base-first push of a new branch (tools/dev/pv-ci push)
tests main's head, already tested. Otherwise <name> is `true` when a changed file matches its
patterns, read as a workflow's `paths:` ('*' within one folder, '**' across folders, '?' one
character, '!' excludes again, the last match wins).

--bump-only <file>=<regex>: <file> counts as unchanged when every line the diff adds or removes
matches <regex> (Python, from the line's start): the release bump every engine patch makes in
engine/UPSTREAM and the PKGBUILD isn't a packaging change.

--touching <name> <pattern> <regex>: also `true` when a changed file matching <pattern> contains
text <regex> finds (whole file at HEAD, or at the base if deleted; Python, use (?m) for ^ per
line): an engine patch counts by the files it patches (its diff --git and +++ lines: TLS code,
the build), whatever line changed.

Changed files: `git diff --name-only --no-renames <base> HEAD` (a file moved out of a listed folder
counts there). The base is found as scripts/ci/gitleaks.sh does: off origin/main (a branch, a pull
request), the commit where HEAD left origin/main, so the whole branch counts, including a push
whose run a newer push cancelled; otherwise <base> (the push's before commit or the PR base) when
it is a commit in the clone and not all zeros. Needs fetch-depth: 0. Exit 0 with the answers, 2
on a usage error.
"""

import argparse
import os
import re
import subprocess
import sys

ALWAYS = ("schedule", "workflow_dispatch")
NOTHING = "nothing"  # find_base: no change of the run's own


def glob_re(pattern):
    """A path filter pattern as GitHub and Gitea read it (like tools/dev/pvsweep_bot.py glob_re)."""
    out, i = "", 0
    while i < len(pattern):
        if pattern.startswith("**/", i):
            out, i = out + "(?:.*/)?", i + 3
        elif pattern.startswith("**", i):
            out, i = out + ".*", i + 2
        elif pattern[i] == "*":
            out, i = out + "[^/]*", i + 1
        elif pattern[i] == "?":
            out, i = out + "[^/]", i + 1
        else:
            out, i = out + re.escape(pattern[i]), i + 1
    return re.compile(out + r"\Z")


def path_in(path, patterns):
    hit = False
    for pat in patterns:
        neg = pat.startswith("!")
        if glob_re(pat[1:] if neg else pat).match(path):
            hit = not neg
    return hit


def git(*args):
    r = subprocess.run(["git", *args], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None


def find_base(arg):
    head = git("rev-parse", "HEAD")
    if head is None:
        return None, "no HEAD"
    left = git("merge-base", "HEAD", "refs/remotes/origin/main") if git(
        "rev-parse", "-q", "--verify", "refs/remotes/origin/main") else None
    if left and left != head:
        return left, f"where HEAD left origin/main ({left[:12]})"
    if left == head and arg and re.fullmatch(r"0+", arg):
        return NOTHING, "a new branch's first push at main's head (the base-first push): nothing of its own"
    if arg and not re.fullmatch(r"0+", arg) and git("cat-file", "-e", f"{arg}^{{commit}}") is not None:
        base = git("rev-parse", f"{arg}^{{commit}}")
        if base and base != head:
            return base, f"the given base {base[:12]}"
    return None, "no base to compare with (a new branch at main's head, or the base is not in the clone)"


def changed_lines(base, path):
    """Lines the diff <base>..HEAD adds or removes in <path>, without +/-; hunks only, so a removed
    line "-- x" counts and is not taken for a file header."""
    diff = git("diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", base, "HEAD", "--", path)
    out, in_hunk = [], False
    for ln in (diff or "").split("\n"):
        if ln.startswith("diff --git "):
            in_hunk = False
        elif ln.startswith("@@"):
            in_hunk = True
        elif in_hunk and ln.startswith(("+", "-")):
            out.append(ln[1:])
    return out


def whole_text(base, path):
    """<path> at HEAD and at <base> (either may be missing), one string."""
    return "\n".join(t for t in (git("show", f"HEAD:{path}"), git("show", f"{base}:{path}")) if t)


def bump_only(base, path, regex):
    """True when every line the diff <base>..HEAD adds or removes in <path> matches regex."""
    lines = changed_lines(base, path)
    return bool(lines) and all(regex.match(ln) for ln in lines)


def main(argv=None):
    ap = argparse.ArgumentParser(prog="changed-paths.py")
    ap.add_argument("--base", default="")
    ap.add_argument("--bump-only", action="append", default=[], metavar="FILE=REGEX")
    ap.add_argument("--out", nargs="+", action="append", required=True, metavar=("NAME", "PATTERN"))
    ap.add_argument("--touching", nargs=3, action="append", default=[], metavar=("NAME", "PATTERN", "REGEX"))
    args = ap.parse_args(argv)
    outs = {}
    for name, *patterns in args.out:
        if not re.fullmatch(r"[A-Za-z0-9_-]+", name) or not patterns:
            ap.error(f"--out {name}: a name ([A-Za-z0-9_-]) and at least one pattern")
        outs[name] = patterns
    bumps = {}
    for item in args.bump_only:
        path, sep, regex = item.partition("=")
        if not sep or not path or not regex:
            ap.error(f"--bump-only {item!r}: <file>=<regex>")
        try:
            bumps[path] = re.compile(regex)
        except re.error as e:
            ap.error(f"--bump-only {item!r}: {e}")
    touching = {}
    for name, pattern, regex in args.touching:
        if name not in outs:
            ap.error(f"--touching {name}: no --out {name}")
        try:
            touching.setdefault(name, []).append((pattern, re.compile(regex)))
        except re.error as e:
            ap.error(f"--touching {name} {pattern} {regex!r}: {e}")

    event = os.environ.get("GITHUB_EVENT_NAME", "")
    files = None
    if event in ALWAYS:
        print(f"changed-paths: a {event} run: everything runs")
    else:
        base, why = find_base(args.base)
        if base is None:
            print(f"changed-paths: {why}: everything runs")
        elif base == NOTHING:
            print(f"changed-paths: {why}: nothing optional runs")
            files = []
        else:
            # -z: no C quoting of non-ASCII names
            listed = git("diff", "--name-only", "--no-renames", "-z", base, "HEAD")
            if listed is None:
                print(f"changed-paths: git diff against {base[:12]} failed: everything runs")
            else:
                files = [f for f in listed.split("\0") if f]
                print(f"changed-paths: {len(files)} file(s) changed since {why}")
                for f in [f for f in files if f in bumps and bump_only(base, f, bumps[f])]:
                    print(f"changed-paths: {f}: a number bump only, not counted")
                    files.remove(f)

    lines = []
    for name, patterns in outs.items():
        if files is None:
            lines.append(f"{name}=true")
            continue
        hits = [f for f in files if path_in(f, patterns)]
        for pattern, regex in touching.get(name, []):
            for f in files:
                if f not in hits and glob_re(pattern).match(f) and regex.search(whole_text(base, f)):
                    hits.append(f)
        lines.append(f"{name}={'true' if hits else 'false'}")
        shown = ", ".join(hits[:5]) + (f" and {len(hits) - 5} more" if len(hits) > 5 else "")
        print(f"changed-paths: {name}: " + (f"{len(hits)} matching file(s): {shown}" if hits else "no matching file"))
    print("\n".join(lines))
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a") as f:
            f.write("\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
