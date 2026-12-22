"""fork-branch export: the patch files onto the pinned upstream commit, one commit per file, each
ending in its envelope trailer.

Commits are deterministic: the committer is a fixed identity at the author's date, so the same
files on the same pin give the same tip sha anywhere. Export never fetches and never touches
the build tree; it works in its own detached worktree and sets the branch only when every file
applied.

The envelope's diff algorithm is not in the file. Export tries myers, then histogram, and keeps
the one whose format-patch output, with the envelope put back, equals the file. A file neither
gives back still exports, with myers; --log lists it as unmatched (F3's roundtrip-exceptions.txt).
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import re
import sys
import zlib
from dataclasses import replace
from pathlib import Path

from . import envelope
from .gitx import ATTR_SOURCE, GitError, git, refuse_local_config

ENGINE = Path(__file__).resolve().parents[2]
COMMITTER = {"GIT_COMMITTER_NAME": "Pyrovision", "GIT_COMMITTER_EMAIL": "pyrovision@users.noreply.github.com"}
FETCH_HINT = "run engine/scripts/fetch.sh --commit-only first"


class ExportError(ValueError):
    """A refusal: the dispatcher prints it and exits 2."""


def upstream_commit(engine: Path) -> str:
    text = (engine / "UPSTREAM").read_text()
    found = re.findall(r"^commit=([0-9a-f]{40})$", text, re.M)
    if len(found) != 1:
        # fetch.sh and apply.sh source the file, where the last line would win
        raise ExportError(f"{engine / 'UPSTREAM'}: {'no' if not found else 'more than one'} commit=<40 hex> line")
    return found[0]


def patch_files(engine: Path) -> list[Path]:
    files = sorted((engine / "patches").glob("*.patch"), key=lambda p: p.name)
    names = [p.name for p in files]
    # apply.sh globs under the caller's locale, where glibc collation ignores "-"; two names
    # equal under that key have no order both agree on
    keys = [n.replace("-", "").lower() for n in names]
    if keys != sorted(keys) or len(set(keys)) != len(keys):
        raise ExportError("patch names sort differently in C and in a locale that ignores '-'; "
                          "apply.sh order would differ from export's")
    return files


def format_patch(repo: Path, rev: str, env: envelope.Envelope) -> str:
    """The patch file regen would write for a trailered commit. F3 must pass the same flags."""
    prefix = "PATCH " + env.num if env.num else "PATCH"
    out = git(repo, ATTR_SOURCE, "format-patch", "-1", "--stdout", "-N", "--full-index", "--binary",
              f"--diff-algorithm={env.algo}", f"--subject-prefix={prefix}", f"--signature={env.sig}", rev)
    return envelope.apply_envelope(out, env)


_FULL_INDEX = re.compile(rb"index ([0-9a-f]{40})\.\.([0-9a-f]{40})( [0-7]+)?\Z")
_HUNK = re.compile(rb"(literal|delta) (\d+)\Z")
_B85 = re.compile(rb"[0-9A-Za-z!#$%&()*+\-;<=>?@^_`{|}~]*\Z")  # git's base85 alphabet, Python's b85
ZERO = "0" * 40
# The most a binary hunk may declare or make. The queue's largest hunk is 178436 bytes and the
# largest blob in the upstream clone 6.5 MB; the cap only keeps a bad hunk from filling memory
MAX_BLOB = 64 << 20


def _data_size(line: bytes) -> int | None:
    """The byte count of one data line of a binary hunk (a length character, A-Z 1-26 and a-z
    27-52, then five base85 characters per four bytes), or None when it is not one."""
    if not line or not (65 <= line[0] <= 90 or 97 <= line[0] <= 122):
        return None
    n = line[0] - 64 if line[0] <= 90 else line[0] - 70
    return n if len(line) - 1 == (n + 3) // 4 * 5 and _B85.match(line, 1) else None


def binary_parts(lines: list[bytes]) -> list[tuple[int, int, str, str, list]]:
    """(start, end, pre, post, hunks) for each `GIT binary patch` of the diff part of a patch
    file: lines[start:end] are its two hunks with their blank lines, pre and post the blobs of
    the full index line just above it, hunks [(kind, size, data lines)], forward then reverse.
    Only after the `---` line that ends the message, only straight after a full index line, and
    only when both hunks have git's shape; anything else is not a binary part."""
    parts, in_diff = [], False
    for i, line in enumerate(lines):
        if line == b"---":
            in_diff = True
        if not (in_diff and line == b"GIT binary patch" and i and _FULL_INDEX.match(lines[i - 1])):
            continue
        pre, post = (h.decode() for h in _FULL_INDEX.match(lines[i - 1]).groups()[:2])
        j, hunks = i + 1, []
        for _ in range(2):
            head = _HUNK.match(lines[j]) if j < len(lines) else None
            if not head:
                break
            k = j + 1
            while k < len(lines) and _data_size(lines[k]):
                k += 1
            if k >= len(lines) or lines[k] != b"":
                break
            hunks.append((head.group(1).decode(), int(head.group(2)), lines[j + 1:k]))
            j = k + 1
        if len(hunks) == 2:
            parts.append((i + 1, j, pre, post, hunks))
    return parts


def binary_hunks_out(lines: list[bytes]) -> list[bytes]:
    """lines without the hunks of each binary part (binary_parts). zlib versions deflate the
    same bytes differently (Arch's zlib 1.4 and Ubuntu 24.04's 1.3 do), and git writes a delta
    or a literal by which deflates smaller, so the hunk bytes are not git's to reproduce. The
    full index line stays and is compared; binary_hunk_problems checks what the hunks make."""
    out, at = [], 0
    for start, end, *_ in binary_parts(lines):
        out += lines[at:start]
        at = end
    return out + lines[at:]


def _inflate(size: int, data: list[bytes]) -> bytes:
    if size > MAX_BLOB:
        raise ValueError(f"the hunk declares {size} bytes, over the {MAX_BLOB}-byte cap")
    packed = b"".join(base64.b85decode(line[1:])[:_data_size(line)] for line in data)
    raw = zlib.decompressobj().decompress(packed, size + 1)  # stops one past the size
    if len(raw) != size:
        raise ValueError(f"{len(raw)} bytes, header says {size}")
    return raw


def _varint(d: bytes, i: int) -> tuple[int, int]:
    v = shift = 0
    while True:
        b = d[i]
        i += 1
        v |= (b & 0x7F) << shift
        shift += 7
        if not b & 0x80:
            return v, i


def apply_delta(base: bytes, delta: bytes) -> bytes:
    """git's binary delta (pack-format copy and insert ops) applied to base. A truncated or
    malformed delta raises ValueError."""
    try:
        return _apply_delta(base, delta)
    except IndexError:
        raise ValueError("the delta ends inside an op") from None


def _apply_delta(base: bytes, delta: bytes) -> bytes:
    src, i = _varint(delta, 0)
    dst, i = _varint(delta, i)
    if src != len(base):
        raise ValueError(f"delta is for {src} bytes, the blob has {len(base)}")
    if dst > MAX_BLOB:
        raise ValueError(f"delta makes {dst} bytes, over the {MAX_BLOB}-byte cap")
    out = bytearray()
    while i < len(delta):
        c = delta[i]
        i += 1
        if c & 0x80:
            off = size = 0
            for k in range(4):
                if c & (1 << k):
                    off |= delta[i] << (8 * k)
                    i += 1
            for k in range(3):
                if c & (0x10 << k):
                    size |= delta[i] << (8 * k)
                    i += 1
            size = size or 0x10000
            if off + size > len(base):
                raise ValueError("delta copies past the blob")
            out += base[off:off + size]
        elif c:
            if i + c > len(delta):
                raise ValueError("the delta ends inside an insert")
            out += delta[i:i + c]
            i += c
        else:
            raise ValueError("delta op 0")
        if len(out) > dst:
            raise ValueError(f"delta makes more than the {dst} bytes its header says")
    if len(out) != dst:
        raise ValueError(f"delta makes {len(out)} bytes, header says {dst}")
    return bytes(out)


def blob_name(data: bytes) -> str:
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def binary_hunk_problems(text: bytes, blob) -> list[str]:
    """For each binary part of a patch file, whether its forward hunk makes the index line's
    post blob from its pre blob and its reverse hunk the pre blob from the post blob; blob(sha)
    gives a blob's bytes. git apply checks this only when it lacks the blob it would make, so a
    store that holds both (any clone after apply.sh, and always for reverse hunks) checks
    nothing. Returns `line N: ...` problems."""
    problems = []
    lines = text.split(b"\n")
    for start, _, pre, post, hunks in binary_parts(lines):
        for (kind, size, data), base, want, way in ((hunks[0], pre, post, "forward"),
                                                    (hunks[1], post, pre, "reverse")):
            try:
                raw = _inflate(size, data)
                made = raw if kind == "literal" else apply_delta(b"" if base == ZERO else blob(base), raw)
                got = ZERO if want == ZERO and not made else blob_name(made)
            except (ValueError, IndexError, zlib.error) as e:
                got = f"nothing ({e})"
            if got != want:
                problems.append(f"line {start}: the {way} binary hunk makes {got}, the index line says {want}")
    return problems


def same_output(got: str, want: str) -> bool:
    """Whether format-patch output equals a patch file: byte for byte, apart from the data of
    binary hunks (binary_hunks_out)."""
    if got == want:
        return True
    a = got.encode("utf-8", "surrogateescape").split(b"\n")
    b = want.encode("utf-8", "surrogateescape").split(b"\n")
    return b"GIT binary patch" in b and binary_hunks_out(a) == binary_hunks_out(b)


def _commit_file(wt: Path, path: Path, env: envelope.Envelope) -> tuple[envelope.Envelope, bool]:
    """Apply one file on HEAD and give the commit its trailer. Returns the envelope stored and
    whether format-patch gives the file back byte for byte."""
    try:
        git(wt, "-c", "am.keepcr=false", "am", "-q", "--no-3way", "--no-scissors", str(path), env=COMMITTER)
    except GitError as e:
        # GitError keeps the last stderr lines, which for am are hints about a worktree that is
        # removed next; the reason is in the error: lines.
        why = [line for line in e.stderr.splitlines() if line.startswith(("error:", "fatal:"))]
        raise ExportError(f"{path.name}: git am failed: {' '.join(why[:3]) or e}") from e
    message = git(wt, "cat-file", "commit", "HEAD").split("\n\n", 1)[1]
    message = message[:-1] if message.endswith("\n") else message
    key = envelope.TRAILER_KEY + ":"
    if any(line.startswith(key) for line in message.split("\n")):
        raise ExportError(f"{path.name}: a message line starts with {key!r}, which the trailer reserves")
    date = git(wt, "log", "-1", "--format=%ad", "--date=raw").strip()
    committer = {**COMMITTER, "GIT_COMMITTER_DATE": date}

    def amend(e):
        git(wt, "commit", "-q", "--amend", "--cleanup=verbatim", "-F", "-",
            input=message + "\n\n" + envelope.to_trailer(e) + "\n", env=committer)
        stored = envelope.split_message(git(wt, "log", "-1", "--format=%B"))
        if stored != (message, e):
            raise ExportError(f"{path.name}: the trailer does not come back from the commit message")

    want = path.read_bytes().decode("utf-8", "surrogateescape")
    amend(env)
    # apply_envelope does not read algo, so one commit serves both tries
    for algo in envelope.ALGOS:
        try:
            got = format_patch(wt, "HEAD", replace(env, algo=algo))
        except ValueError:
            continue  # apply_envelope refuses this output (e.g. another count of index lines)
        if same_output(got, want):
            if algo != env.algo:
                env = replace(env, algo=algo)
                amend(env)
            return env, True
    return env, False


def export(engine: Path, repo: Path, branch: str, worktree: Path, force: bool,
           log: list[str] | None = None) -> str:
    engine, repo, worktree = Path(engine).resolve(), Path(repo).absolute(), Path(worktree).absolute()
    commit = upstream_commit(engine)
    files = patch_files(engine)
    envs = [envelope.read_patch(p) for p in files]
    if not (repo / ".git").exists() and not (repo / "HEAD").exists():
        raise ExportError(f"{repo} is not a git repository: {FETCH_HINT}")
    if git(repo, "cat-file", "-e", f"{commit}^{{commit}}", check=False).returncode != 0:
        raise ExportError(f"commit {commit} is not in {repo}: {FETCH_HINT}")
    refuse_local_config(repo)
    ref = f"refs/heads/{branch}"
    if git(repo, "check-ref-format", ref, check=False).returncode != 0:
        raise ExportError(f"{branch!r} is not a valid branch name")
    if git(repo, "rev-parse", "-q", "--verify", ref, check=False).returncode == 0 and not force:
        raise ExportError(f"branch {branch} exists; pass --force to replace it")

    # The worktree is export's own scratch copy; git refuses to remove it with changes in it
    git(repo, "worktree", "prune")
    registered = git(repo, "worktree", "list", "--porcelain").split("\n")
    if f"worktree {worktree}" in registered or f"worktree {worktree.resolve()}" in registered:
        # Commits made on its detached HEAD and kept on no branch would go with it (F2 review M3)
        loose = git(worktree, "rev-list", "HEAD", f"^{commit}", "--not", "--branches").split()
        if loose and not force:
            raise ExportError(f"{worktree} holds {len(loose)} commit(s) on no branch; put them on a branch "
                              "or pass --force to drop them")
        git(repo, "worktree", "remove", str(worktree))
    git(repo, "worktree", "add", "-q", "--detach", str(worktree), commit)
    try:
        # Seen from the worktree too: config can apply to one worktree only
        refuse_local_config(worktree)
        for path, env in zip(files, envs):
            stored, matched = _commit_file(worktree, path, env)
            if log is not None:
                log.append(f"{path.name} {stored.algo} {'matched' if matched else 'unmatched'}")
        applied = int(git(worktree, "rev-list", "--count", f"{commit}..HEAD"))
        if applied != len(files):
            raise ExportError(f"{len(files)} patch file(s) but {applied} commit(s) on {commit}")
        tip = git(worktree, "rev-parse", "HEAD").strip()
        git(repo, "branch", "-f" if force else "--no-track", branch, tip)
    except BaseException:
        git(worktree, "am", "--abort", check=False)
        git(repo, "worktree", "remove", "--force", str(worktree), check=False)
        raise
    return tip


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="fork-branch export", description=__doc__.splitlines()[0])
    parser.add_argument("--engine", default=str(ENGINE), help="engine folder (default: this tree's)")
    parser.add_argument("--repo", help="upstream clone holding the pin (default: <engine>/work/vibepollo)")
    parser.add_argument("--branch", help="branch to write (default: pyrovision/queue-<first 12 of the pin>)")
    parser.add_argument("--worktree", help="export's work tree (default: <engine>/work/fork-branch)")
    parser.add_argument("--force", action="store_true", help="replace an existing branch")
    parser.add_argument("--log", help="write one line per file: name, algorithm, matched or unmatched")
    args = parser.parse_args(argv)
    engine = Path(args.engine)
    commit = upstream_commit(engine.resolve())
    repo = Path(args.repo) if args.repo else engine / "work" / "vibepollo"
    branch = args.branch or f"pyrovision/queue-{commit[:12]}"
    worktree = Path(args.worktree) if args.worktree else engine / "work" / "fork-branch"
    if args.log and not Path(args.log).parent.is_dir():
        # Checked first: the log is written in a finally, where an OSError would hide the real error
        raise ExportError(f"--log {args.log}: no such folder")
    log: list[str] = []
    try:
        tip = export(engine, repo, branch, worktree, args.force, log)
    finally:
        if args.log:
            Path(args.log).write_text("".join(line + "\n" for line in log))
    print(f"Exported {len(log)} patches onto {commit[:9]}...: {branch} at {tip}")
    unmatched = sum(line.endswith(" unmatched") for line in log)
    if unmatched:
        print(f"{unmatched} of {len(log)} files do not come back byte for byte"
              + (f" (see {args.log})" if args.log else "; --log names them"))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
