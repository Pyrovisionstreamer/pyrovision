"""The envelope: what a patch file holds that `git format-patch --full-index` of its commit does
not give back. Export stores it in the commit's last line as a trailer; regen puts it back.

    Pyrovision-Patch: name=<file> from=<40hex> num=<NN/MM|-> sig=<text> abbrev=<spec> sep=<n> date=<git|pad> algo=<myers|histogram>

<spec> is one number when every index line has that length on both sides, "-" when the patch
has no index line, otherwise one "old.new" per index line, comma separated.

sep, date and algo are how the file was made, not what git am keeps: sep blank lines before
"---" (clean-patch.py drops a Co-Authored-By line and leaves the blank before it), date=pad
for clean-patch.py's zero-padded day, and the diff algorithm format-patch must be given. A
trailer without them reads as sep=0 date=git algo=myers. read_patch cannot see the algorithm;
the caller that has git finds it by trying.

Text is handled as str split on "\\n" only, so a CR in a hunk survives.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from pathlib import Path

TRAILER_KEY = "Pyrovision-Patch"

_FROM = re.compile(r"From ([0-9a-f]{40}) Mon Sep 17 00:00:00 2001\Z")
_SUBJECT = re.compile(r"Subject: \[PATCH(?: (\d+/\d+))?\]")
_SIG = re.compile(r"\n-- \n([^\n]+)\n\n\Z")
_INDEX = re.compile(r"index ([0-9a-f]+)\.\.([0-9a-f]+)((?: [0-7]+)?)\Z")
_NUM = re.compile(r"\d+/\d+\Z")
_SHA = re.compile(r"[0-9a-f]{40}\Z")
_TRAILER = re.compile(TRAILER_KEY + r": name=(\S+) from=(\S+) num=(\S+) sig=(\S+) abbrev=(\S+)"
                      r"(?: sep=(\S+) date=(\S+) algo=(\S+))?\Z")
_DATE = re.compile(r"(Date: [A-Z][a-z]{2}, )(\d) ")
_PADDED = re.compile(r"Date: [A-Z][a-z]{2}, 0\d ")
DATES = ("git", "pad")
ALGOS = ("myers", "histogram")


@dataclass(frozen=True)
class Envelope:
    name: str                          # "0003-api-list-displays.patch"
    from_sha: str                      # 40 hex, the file's line 1
    num: str | None                    # "03/13"; None for "[PATCH]"
    sig: str                           # "2.56.0", the line after "-- "
    abbrev: tuple[tuple[int, int], ...]  # (old, new) hex length per "index " line
    sep: int = 0                       # blank lines before "---" that git am drops
    date: str = "git"                  # "pad": the header's day is zero-padded
    algo: str = "myers"                # format-patch --diff-algorithm

    def __post_init__(self):
        # One (n, n) pair stands for every index line, the way the trailer writes it, so an
        # envelope compares equal to its trailer's.
        pairs = tuple((int(o), int(n)) for o, n in self.abbrev)
        if len(set(pairs)) == 1 and pairs[0][0] == pairs[0][1]:
            pairs = pairs[:1]
        object.__setattr__(self, "abbrev", pairs)


def _index_lines(lines):
    """(position, match) of each "index " line of a diff header: after "diff --git", before
    the hunks or the binary data, so a message or hunk line is never taken for one."""
    in_header = False
    for i, line in enumerate(lines):
        if line.startswith("diff --git "):
            in_header = True
        elif in_header and line.startswith(("@@", "--- ", "+++ ", "GIT binary patch", "Binary files ")):
            in_header = False
        elif in_header and line.startswith("index "):
            m = _INDEX.match(line)
            if not m:
                raise ValueError(f"unexpected index line: {line!r}")
            yield i, m


def read_patch_text(name: str, text: str) -> Envelope:
    lines = text.split("\n")
    m = _FROM.match(lines[0])
    if not m:
        raise ValueError(f"{name}: line 1 is not a format-patch From line")
    from_sha = m.group(1)
    header = lines[:lines.index("")] if "" in lines else lines
    subject = next((line for line in header if line.startswith("Subject: ")), None)
    sm = _SUBJECT.match(subject or "")
    if not sm:
        raise ValueError(f"{name}: no Subject: [PATCH...] line")
    sig = _SIG.search(text)
    if not sig:
        raise ValueError(f"{name}: no signature at the end")
    abbrev = tuple((len(mi.group(1)), len(mi.group(2))) for _, mi in _index_lines(lines))
    date = next((line for line in header if line.startswith("Date: ")), "")
    return Envelope(name=name, from_sha=from_sha, num=sm.group(1), sig=sig.group(1), abbrev=abbrev,
                    sep=_blank_before_separator(lines), date="pad" if _PADDED.match(date) else "git")


def _blank_before_separator(lines):
    """Blank lines right before the last "---" ahead of the first diff, not counting the
    header's own blank line."""
    header_end = lines.index("") if "" in lines else len(lines)
    first_diff = next((i for i, line in enumerate(lines) if line.startswith("diff --git ")), len(lines))
    seps = [i for i in range(header_end + 1, first_diff) if lines[i] == "---"]
    if not seps:
        return 0
    i = seps[-1] - 1
    while i > header_end and lines[i] == "":
        i -= 1
    return seps[-1] - 1 - i


def read_patch(path: Path) -> Envelope:
    path = Path(path)
    return read_patch_text(path.name, path.read_bytes().decode("utf-8", "surrogateescape"))


def _abbrev_spec(abbrev):
    if not abbrev:
        return "-"
    if len(abbrev) == 1 and abbrev[0][0] == abbrev[0][1]:
        return str(abbrev[0][0])
    return ",".join(f"{o}.{n}" for o, n in abbrev)


def _parse_abbrev(spec):
    if spec == "-":
        return ()
    if re.fullmatch(r"\d+", spec):
        return ((int(spec), int(spec)),)
    if not re.fullmatch(r"\d+\.\d+(,\d+\.\d+)*", spec):
        raise ValueError(f"bad abbrev {spec!r}")
    return tuple((int(o), int(n)) for o, n in (p.split(".") for p in spec.split(",")))


def to_trailer(env: Envelope) -> str:
    for field, value in (("name", env.name), ("sig", env.sig)):
        if not value or re.search(r"\s", value):
            raise ValueError(f"{field} {value!r} is empty or holds a space")
    if not _SHA.match(env.from_sha):
        raise ValueError(f"from {env.from_sha!r} is not 40 hex")
    if env.num is not None and not _NUM.match(env.num):
        raise ValueError(f"num {env.num!r} is not NN/MM")
    _check_made(env.sep, env.date, env.algo)
    return (f"{TRAILER_KEY}: name={env.name} from={env.from_sha} num={env.num or '-'} "
            f"sig={env.sig} abbrev={_abbrev_spec(env.abbrev)} sep={env.sep} date={env.date} algo={env.algo}")


def _check_made(sep, date, algo):
    if not isinstance(sep, int) or sep < 0:
        raise ValueError(f"sep {sep!r} is not a count")
    if date not in DATES:
        raise ValueError(f"date {date!r} is not one of {DATES}")
    if algo not in ALGOS:
        raise ValueError(f"algo {algo!r} is not one of {ALGOS}")


def from_trailer(line: str) -> Envelope:
    m = _TRAILER.match(line)
    if not m:
        raise ValueError(f"not a {TRAILER_KEY} trailer: {line!r}")
    name, from_sha, num, sig, spec, sep, date, algo = m.groups()
    if not _SHA.match(from_sha):
        raise ValueError(f"from {from_sha!r} is not 40 hex")
    if num != "-" and not _NUM.match(num):
        raise ValueError(f"num {num!r} is not NN/MM")
    if sep is None:
        sep, date, algo = "0", "git", "myers"
    if not re.fullmatch(r"\d+", sep):
        raise ValueError(f"sep {sep!r} is not a count")
    _check_made(int(sep), date, algo)
    return Envelope(name=name, from_sha=from_sha, num=None if num == "-" else num, sig=sig,
                    abbrev=_parse_abbrev(spec), sep=int(sep), date=date, algo=algo)


def split_message(msg: str) -> tuple[str, Envelope | None]:
    """Remove "\\n\\n" + trailer and the newlines after it from the end of a commit message;
    any number of them, since git log --format=%B adds one. A message with no trailer line comes
    back as it is, with None. A trailer line anywhere else, or a malformed last one, raises
    ValueError: regen would otherwise take the commit for a new patch and renumber it."""
    body = msg.rstrip("\n")
    last = body.rsplit("\n", 1)[-1]
    key = TRAILER_KEY + ":"
    if last.startswith(key):
        if not body.endswith("\n\n" + last):
            raise ValueError(f"{TRAILER_KEY} trailer without a blank line before it")
        return body[:-len(last) - 2], from_trailer(last)
    if any(line.startswith(key + " name=") for line in body.split("\n")):
        raise ValueError(f"{TRAILER_KEY} trailer is not the message's last line")
    return msg, None


def apply_envelope(patch_text: str, env: Envelope) -> str:
    """format-patch --full-index --diff-algorithm=<env.algo> output of a trailered commit back
    to the patch file: line 1's sha, the header's Date day padded for date=pad, the trailer line
    and the blank line before it replaced by env.sep blank lines (the header's own blank line
    stays when the message has no body), each index hash cut to its recorded length."""
    lines = patch_text.split("\n")
    if not lines[0].startswith("From ") or not _FROM.match(lines[0]):
        raise ValueError(f"{env.name}: line 1 is not a format-patch From line")
    lines[0] = f"From {env.from_sha}" + lines[0][45:]
    header_end = lines.index("")
    first_diff = next((i for i, line in enumerate(lines) if line.startswith("diff --git ")), None)
    if first_diff is None:
        raise ValueError(f"{env.name}: no diff")
    seps = [i for i in range(header_end + 1, first_diff) if lines[i] == "---"]
    if not seps or not lines[seps[-1] - 1].startswith(TRAILER_KEY + ":"):
        raise ValueError(f"{env.name}: no {TRAILER_KEY} trailer before the diffstat")
    t = seps[-1] - 1
    cut = t - 1 if lines[t - 1] == "" and t - 1 != header_end else t
    lines[cut:t + 1] = [""] * env.sep
    if env.date == "pad":
        d = next((i for i in range(header_end) if lines[i].startswith("Date: ")), None)
        if d is None:
            raise ValueError(f"{env.name}: no Date line to pad")
        lines[d] = _DATE.sub(r"\g<1>0\2 ", lines[d], count=1)

    hits = list(_index_lines(lines))
    if len(env.abbrev) == 1 and env.abbrev[0][0] == env.abbrev[0][1]:
        lengths = env.abbrev * len(hits)
    else:
        lengths = env.abbrev
    if len(lengths) != len(hits):
        raise ValueError(f"{env.name}: {len(hits)} index lines, envelope has {len(env.abbrev)}")
    for (i, m), (o, n) in zip(hits, lengths):
        old, new = m.group(1), m.group(2)
        if len(old) < o or len(new) < n:
            raise ValueError(f"{env.name}: index line shorter than the envelope: {lines[i]!r}")
        lines[i] = f"index {old[:o]}..{new[:n]}{m.group(3)}"
    return "\n".join(lines)
