#!/usr/bin/env python3
"""Tests of scripts/ci/check-action-pins.py: every Gitea action pinned by commit (GH-0.8).

    scripts/ci/test-action-pins.py

The check runs as in CI (subprocess, exit status, output lines) on small workflow files made here
and once on this repository's workflows. --verify runs against local git repositories (a
lightweight and an annotated tag) given as --actions-url: no network.
"""

import os
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "check-action-pins.py")
A = "3d3c42e5aac5ba805825da76410c181273ba90b1"
B = "55cc8345863c7cc4c66a329aec7e433d2d1c52a9"
DIGEST = "sha256:" + "ab" * 32
failed = 0


def run(*args, cwd=None):
    r = subprocess.run([sys.executable, SCRIPT, *args], capture_output=True, text=True, cwd=cwd)
    return r.returncode, r.stdout + r.stderr


def expect(name, cond, detail=""):
    global failed
    if cond:
        print(f"ok    {name}")
    else:
        failed += 1
        print(f"FAIL  {name}: {detail.strip()[:400]}")


def check_text(tmp, name, text, *extra):
    path = os.path.join(tmp, name + ".yml")
    with open(path, "w") as fh:
        fh.write(text)
    return run("--repo", tmp, path, *extra)


def steps(*uses):
    return "jobs:\n  done:\n    steps:\n" + "".join(f"      - uses: {u}\n" for u in uses)


def git(cwd, *args):
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid", GIT_CONFIG_GLOBAL=os.devnull)
    return subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True, text=True, env=env).stdout.strip()


def main():
    rc, out = run()
    expect("this repository's workflows pass", rc == 0, out)

    with tempfile.TemporaryDirectory() as tmp:
        passing = {
            "a commit with its tag": steps(f"actions/checkout@{A} # v7.0.1"),
            "a quoted commit": steps(f"'actions/checkout@{A}' # v7.0.1"),
            "an action in a sub-folder": steps(f"github/codeql-action/init@{B} # v4.1.0"),
            "a local action": steps("./.gitea/actions/setup"),
            "an image by digest": steps(f"docker://alpine:3.22@{DIGEST}"),
            "a commented-out tag pin": "jobs:\n  #   - uses: actions/checkout@v7.0.1\n",
            "a quoted key": f'steps:\n  - "uses": actions/checkout@{A} # v7.0.1\n  - \'uses\': actions/checkout@{A} # v7.0.1\n',
            "a name step before uses": "steps:\n  - name: x\n    uses: actions/checkout@" + A + " # v7.0.1\n",
            "no uses at all": "jobs: {}\n",
        }
        for name, text in passing.items():
            rc, out = check_text(tmp, "p", text)
            expect(f"passes: {name}", rc == 0, out)

        failing = {
            "a tag pin": (steps("actions/checkout@v7.0.1"), "not pinned by a full commit id"),
            "a branch pin": (steps("actions/checkout@main"), "not pinned by a full commit id"),
            "a short commit": (steps(f"actions/checkout@{A[:12]} # v7.0.1"), "not pinned by a full commit id"),
            "an upper-case commit": (steps(f"actions/checkout@{A.upper()} # v7.0.1"), "not pinned"),
            "a commit without its tag": (steps(f"actions/checkout@{A}"), "no tag comment"),
            "no version at all": (steps("actions/checkout"), "not an action this check knows"),
            "an expression": (steps("${{ vars.ACTION }}"), "can't read"),
            "an image by tag": (steps("docker://alpine:3.22"), "not pinned by digest"),
            "a flow mapping": ("steps:\n  - {uses: actions/checkout@v7.0.1}\n", "can't read"),
            "a tag pin under a double-quoted key": ('steps:\n  - "uses": actions/checkout@v4\n', "actions/checkout@v4"),
            "a branch pin under a single-quoted key": ("steps:\n  - 'uses': evil/act@main\n", "evil/act@main"),
            "mismatched key quotes": ("steps:\n  - \"uses': evil/act@main\n", "can't read"),
            "a tag pin after a name": ("steps:\n  - name: x\n    uses: actions/cache@v6.1.0\n", "actions/cache@v6.1.0"),
            "one tag, two commits": (steps(f"actions/checkout@{A} # v7.0.1", f"actions/checkout@{B} # v7.0.1"),
                                     f"is {B} here but {A}"),
            "one commit, two tags": (steps(f"actions/checkout@{A} # v7.0.1", f"actions/checkout@{A} # v7.0.2"),
                                     "is called v7.0.2 here but v7.0.1"),
        }
        for name, (text, want) in failing.items():
            rc, out = check_text(tmp, "f", text)
            expect(f"fails: {name}", rc == 1 and want in out and "f.yml:" in out, out)

        rc, out = check_text(tmp, "many", steps(*[f"o/r{i}@v1" for i in range(30)]))
        expect("prints at most 20 problems", rc == 1 and "... and 10 more" in out and len(out.splitlines()) <= 22, out)

        # --verify against a local source: actions/x with a lightweight v1.0.0 and an annotated v2.0.0
        src = os.path.join(tmp, "src", "actions", "x")
        os.makedirs(src)
        git(src, "init", "-q", "-b", "main")
        git(src, "commit", "-q", "--allow-empty", "-m", "one")
        one = git(src, "rev-parse", "HEAD")
        git(src, "tag", "v1.0.0")
        git(src, "commit", "-q", "--allow-empty", "-m", "two")
        two = git(src, "rev-parse", "HEAD")
        git(src, "tag", "-a", "-m", "two", "v2.0.0")
        tag_object = git(src, "rev-parse", "v2.0.0")
        url = os.path.join(tmp, "src")
        rc, out = check_text(tmp, "v", steps(f"actions/x@{one} # v1.0.0", f"actions/x@{two} # v2.0.0"),
                             "--verify", "--actions-url", url)
        expect("verify: a lightweight and a peeled annotated tag pass", rc == 0 and "2 tag(s) checked" in out, out)
        rc, out = check_text(tmp, "v", steps(f"actions/x@{tag_object} # v2.0.0"), "--verify", "--actions-url", url)
        expect("verify: the annotated tag's own object fails", rc == 1 and f"is {two} at" in out, out)
        rc, out = check_text(tmp, "v", steps(f"actions/x@{one} # v2.0.0"), "--verify", "--actions-url", url)
        expect("verify: a commit the tag doesn't name fails", rc == 1 and "not the pinned" in out, out)
        git(src, "tag", "-f", "v1.0.0", two)
        rc, out = check_text(tmp, "v", steps(f"actions/x@{one} # v1.0.0"), "--verify", "--actions-url", url)
        expect("verify: a moved tag fails", rc == 1 and "not the pinned" in out, out)
        rc, out = check_text(tmp, "v", steps(f"actions/x@{one} # v9.9.9"), "--verify", "--actions-url", url)
        expect("verify: a missing tag fails", rc == 1 and "has no tag v9.9.9" in out, out)
        rc, out = check_text(tmp, "v", steps(f"actions/none@{one} # v1.0.0"), "--verify", "--actions-url", url)
        expect("verify: an unreachable source fails", rc == 1 and "can't ask" in out, out)

    print(f"{'FAILED' if failed else 'passed'}: check-action-pins tests ({failed} failure(s))")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
