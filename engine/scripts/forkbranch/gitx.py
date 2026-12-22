"""Every fork-branch git call, sealed from the user's and the system's git config.

The output has to be what plain git writes, so settings such as diff.algorithm, core.abbrev
or format.signature must not reach it, and an inherited GIT_DIR or GIT_INDEX_FILE must not
point a call at another repository.
"""

from __future__ import annotations

import os
import re
import subprocess
from pathlib import Path

# Hooks are looked up as files under this path; /dev/null is not a folder, so none is found
# and there is no empty folder to create or clean up. The attributes and excludes files
# default to ~/.config/git/{attributes,ignore} even without global config: "*.c -diff" there
# makes a text diff binary, "*.patch" hides an untracked patch from status.
SEALED_CONFIG = ("-c", f"core.hooksPath={os.devnull}", "-c", f"core.attributesFile={os.devnull}",
                 "-c", f"core.excludesFile={os.devnull}", "-c", "diff.renames=true", "-c", "commit.gpgsign=false",
                 # git's default; a small value in the clone turns text diffs into binary hunks
                 "-c", "core.bigFileThreshold=512m")


# Repo-local keys that change what format-patch, am, apply, commit or log write. Pinning them
# with -c cannot work: format.headers, format.to and format.cc add up, and a -c cannot clear
# them. New keys in these sections appear with new git versions, so whole sections are refused.
# include.* and includeIf.* are refused too: a conditional include can match only export's
# worktree, so listing the main clone would not show what it brings.
_OUTPUT_KEY = re.compile(r"(diff|format|apply|am|mailinfo|i18n|notes|mailmap|include|includeif)\.|"
                         r"core\.(quotepath|autocrlf|eol|safecrlf|whitespace|abbrev|commentchar|commentstring)\Z")


# format-patch reads .gitattributes from the work tree it runs in (regen: the user's checkout).
# Attributes from the empty tree mean none at all, as the core.attributesFile seal intends.
EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
ATTR_SOURCE = f"--attr-source={EMPTY_TREE}"
# --attr-source came in git 2.42 (rev-parse --path-format in 2.31). export and regen refuse
# an older git rather than run half sealed.
GIT_FLOOR = (2, 42, 0)


class LocalConfigError(ValueError):
    """The repository's own config sets a key that would change the output: the dispatcher
    prints it and exits 2."""


class GitError(RuntimeError):
    def __init__(self, args, returncode, stderr):
        self.args_ = list(args)
        self.returncode = returncode
        self.stderr = stderr
        tail = " ".join(stderr.strip().splitlines()[-3:])
        super().__init__(f"git {' '.join(self.args_)}: exit {returncode}: {tail}")


class GitOutput(str):
    """git's stdout, unchanged (format-patch needs its final newlines), with the exit code and
    stderr for calls made with check=False."""
    returncode: int
    stderr: str


def sealed_env(env: dict[str, str] | None = None, ceiling: Path | None = None) -> dict[str, str]:
    """This environment without any GIT_* variable and without global or system config or
    attributes; env goes on after the scrub."""
    e = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    e["GIT_CONFIG_GLOBAL"] = os.devnull
    e["GIT_CONFIG_NOSYSTEM"] = "1"
    e["GIT_ATTR_NOSYSTEM"] = "1"  # /etc/gitattributes
    e["GIT_NO_REPLACE_OBJECTS"] = "1"  # a replace ref would swap a queue commit for another
    e["GIT_GRAFT_FILE"] = os.devnull  # info/grafts would rewrite parents, even with the above
    if ceiling is not None:
        e["GIT_CEILING_DIRECTORIES"] = str(ceiling)
    if env:
        e.update(env)
    return e


def git(repo: Path, *args: str, input: bytes | None = None, check: bool = True,
        env: dict[str, str] | None = None) -> str:
    """Run git in repo, which must be a repository, worktree or bare repository top: the work
    trees sit under engine/work/ inside the product checkout, and a folder there that is not a
    repository yet must fail, not reach the checkout's own .git."""
    if isinstance(input, str):
        input = input.encode("utf-8", "surrogateescape")
    ceiling = Path(repo).resolve().parent
    r = subprocess.run(["git", "-C", str(repo), *SEALED_CONFIG, *args], input=input,
                       capture_output=True, env=sealed_env(env, ceiling))
    stderr = r.stderr.decode("utf-8", "replace")
    if check and r.returncode != 0:
        raise GitError(args, r.returncode, stderr)
    out = GitOutput(r.stdout.decode("utf-8", "surrogateescape"))
    out.returncode = r.returncode
    out.stderr = stderr
    return out


def refuse_local_config(repo: Path) -> None:
    """Raise LocalConfigError when repo's local or worktree config sets a key that changes
    format-patch or am output, or any include, or when its info/attributes file has a rule that
    sets more than -text (global and system config and attributes are already off). Also refuses a git older than
    GIT_FLOOR, and a clone that does not use SHA-1 (EMPTY_TREE is the SHA-1 empty tree)."""
    have = git_version()
    if have < GIT_FLOOR:
        raise LocalConfigError(f"git {'.'.join(map(str, have))} is older than {'.'.join(map(str, GIT_FLOOR))}, "
                               "which fork-branch needs to keep the user's attributes out of the output")
    fmt = git(repo, "rev-parse", "--show-object-format").strip()
    if fmt != "sha1":
        raise LocalConfigError(f"{repo} uses {fmt} object names; fork-branch reads attributes from the "
                               "SHA-1 empty tree, so it works on SHA-1 clones only")
    listed = git(repo, "config", "--list", "--show-scope", "--name-only")
    keys = sorted({name for scope, _, name in (line.partition("\t") for line in listed.splitlines())
                   if scope != "command" and _OUTPUT_KEY.match(name.lower())})
    if keys:
        raise LocalConfigError(f"{repo} sets {', '.join(keys)} in its own git config, which would change the "
                               f"patch output; unset them (git -C {repo} config --unset <key>)")
    dirs = git(repo, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir").split("\n")
    for d in dict.fromkeys(filter(None, dirs)):
        attrs = Path(repo).absolute() / d / "info" / "attributes"  # d is absolute; this guards old git
        if attrs.is_file() and any(_changes_output(line) for line in attrs.read_bytes().split(b"\n")):
            raise LocalConfigError(f"{attrs} has attribute rules, which would change the patch output; "
                                   "empty or remove it")


def _changes_output(line: bytes) -> bool:
    """True for an info/attributes line that sets anything but -text. fetch.sh writes
    `packaging/windows/driver_licenses/* -text`: unsetting text only turns line-end conversion
    off, which is already off here (core.autocrlf and core.eol are refused above), so it cannot
    change what format-patch writes or what am makes. Split as git's attr.c does: lines on LF
    only, fields on space, tab, CR and LF only, a comment only when # is the first other byte."""
    fields = [f for f in re.split(rb"[ \t\r\n]+", line) if f]
    if not fields or fields[0].startswith(b"#"):
        return False
    # git ends a quoted pattern at its closing quote (`"a.bin"diff` sets diff), and an [attr]
    # line redefines a macro such as binary: refuse both rather than parse them
    return fields[0].startswith((b'"', b"[attr]")) or len(fields) < 2 or set(fields[1:]) != {b"-text"}


def git_version() -> tuple[int, int, int]:
    """The first three numbers of `git --version` of the git on PATH now (not cached: tests
    put a fake git first)."""
    r = subprocess.run(["git", "--version"], capture_output=True, env=sealed_env(), check=True)
    m = re.search(r"(\d+)\.(\d+)(?:\.(\d+))?", r.stdout.decode("utf-8", "replace"))
    if not m:
        raise ValueError(f"cannot read the git version from {r.stdout!r}")
    return int(m.group(1)), int(m.group(2)), int(m.group(3) or 0)
