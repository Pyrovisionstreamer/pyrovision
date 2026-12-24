#!/usr/bin/env python3
"""Check which paths the engine's patch files may change.

    check-engine-queue.py [--repo DIR] [--log FILE]
    check-engine-queue.py --report    count the installer and web UI sections instead

  1. Only 0265-* changes a Windows installer path: the regexes in
     engine/packaging/windows-installer/paths.txt.
  2. No patch after 0060 changes the web UI, which the engine package doesn't build.
  3. There is a 0265. It makes exactly the files in windows-installer/files/, with their modes,
     and deletes exactly the paths in deleted.txt. base.txt has what each of them was before.

Exit status 0 or 1. Patch numbers, README rows and NOTICE entries are check-patch-index.py's;
reserved numbers are `engine/scripts/fork-branch numbers check`'s.
"""

import argparse
import dataclasses
import hashlib
import pathlib
import re
import sys

# public/images/ is installed and used by the Windows package, so it may change
WEB = re.compile(r"^src_assets/common/assets/web(-legacy/|/(?!public/images/))")
WEB_LAST = "0060"
OVERLAY = "0265-"
MAX_LINES = 20

_DIFF = re.compile(r"diff --git a/(.+) b/(.+)")
_INDEX = re.compile(r"index ([0-9a-f]+)\.\.([0-9a-f]+)(?: (\d{6}))?")
_MODE = re.compile(r"(old|new|new file|deleted file) mode (\d{6})")
_HUNK = re.compile(r"@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@")
_BASE = re.compile(r"(\d{6}) ([0-9a-f]{40}) (.+)")
ABSENT = ("000000", "0" * 40)  # base.txt: there was no such file


@dataclasses.dataclass
class Section:
    path: str
    old_path: str | None  # None for a new file
    added: int = 0
    removed: int = 0
    new_blob: str = ""    # all zeros for a deleted file; empty for a rename or mode change with no edit
    renamed: bool = False
    old_blob: str = ""
    old_mode: str = ""    # both modes are empty for a rename with no edit
    new_mode: str = ""

    @property
    def deleted(self):
        return bool(self.new_blob) and not self.new_blob.strip("0")

    def match(self, regex):
        """The section's path that regex matches, or None. A rename counts on both sides."""
        return next((p for p in (self.path, self.old_path) if p and regex.search(p)), None)


def sections(patch):
    """The file sections of a git format-patch file. Hunk lines are counted off by their @@
    line, so no content is read as a header."""
    found, in_diff, old, new = [], False, 0, 0
    for line in patch.read_bytes().decode("utf-8", "surrogateescape").split("\n"):
        if old > 0 or new > 0:
            if line.startswith("+"):
                new -= 1
                found[-1].added += 1
            elif line.startswith("-"):
                old -= 1
                found[-1].removed += 1
            elif line.startswith(" "):
                old, new = old - 1, new - 1
            elif not line.startswith("\\"):
                break
        elif line == "---":
            in_diff = True
        elif in_diff and line.startswith("diff --git "):
            m = _DIFF.fullmatch(line)
            if not m or line.count(" b/") > 1:  # a " b/" inside a path: where one ends is a guess
                raise ValueError(f"{patch.name}: can't read {line!r}")
            found.append(Section(path=m[2], old_path=m[1]))
        elif found and (m := _MODE.fullmatch(line)):
            if m[1] == "new file":
                found[-1].old_path = None
            if m[1].startswith("new"):
                found[-1].new_mode = m[2]
            else:
                found[-1].old_mode = m[2]
        elif found and line.startswith("rename from "):
            found[-1].renamed = True
        elif found and (m := _INDEX.match(line)):
            found[-1].old_blob, found[-1].new_blob = m[1], m[2]
            if m[3]:
                found[-1].old_mode = found[-1].new_mode = m[3]
        elif found and (m := _HUNK.match(line)):
            old, new = int(m[1] or 1), int(m[2] or 1)
    if old > 0 or new > 0:
        raise ValueError(f"{patch.name}: a hunk ends early")
    if not found:
        raise ValueError(f"{patch.name}: no diff")
    return found


def installer_regex(overlay):
    paths = overlay / "paths.txt"
    lines = paths.read_text(encoding="utf-8").splitlines() if paths.exists() else ()
    lines = [ln.strip() for ln in lines if ln.strip() and not ln.startswith("#")]
    if not lines:
        raise ValueError(f"{paths}: missing or no regex")
    return re.compile("|".join(f"(?:{ln})" for ln in lines))


def after_web(name):
    return name[:4] > WEB_LAST


def rule_overlay(queue, installer):
    """{patch file: [problem, ...]} of rule 1."""
    return {name: [f"{name}: {p} is an installer path outside 0265" for s in found if (p := s.match(installer))]
            for name, found in queue.items() if not name.startswith(OVERLAY)}


def rule_web(queue):
    """{patch file: [problem, ...]} of rule 2."""
    return {name: [f"{name}: {p} is web UI after {WEB_LAST}" for s in found if (p := s.match(WEB))]
            for name, found in queue.items() if after_web(name)}


def disk_mode(path):
    """The mode git gives the file."""
    return "100755" if path.stat().st_mode & 0o100 else "100644"


def read_base(path):
    """({path: (mode, blob)}, problems) of base.txt."""
    if not path.exists():
        return {}, ["base.txt is missing"]
    base, problems = {}, []
    for line in path.read_text(encoding="utf-8").splitlines():
        m = _BASE.fullmatch(line)
        if not m:
            problems.append(f"base.txt: can't read {line!r}")
        elif m[3] in base:
            problems.append(f"base.txt lists {m[3]} twice")
        else:
            base[m[3]] = m[1], m[2]
    return base, problems


def compare_base(found, base):
    """Where base.txt isn't what 0265 changes. No other patch may change these files (rule 1), so
    0265's old side is the pin's version."""
    before = {}
    for s in found:
        if s.old_path != s.path:
            before[s.path] = ABSENT
        if s.old_path:
            before[s.old_path] = s.old_mode, s.old_blob
    problems = [f"{p} is not in base.txt" for p in sorted(before.keys() - base.keys())]
    problems += [f"{p} is in base.txt but not in the patch" for p in sorted(base.keys() - before.keys())]
    # An empty mode or blob: the patch doesn't show it
    problems += [f"{p} is {' '.join(base[p])} in base.txt, but the patch changes {' '.join(filter(None, was))}"
                 for p, was in sorted(before.items()) if p in base and any(w and w != b for w, b in zip(was, base[p]))]
    return problems


def rule_overlay_blobs(queue, overlay):
    """(problems, what matched) of rule 3."""
    files, deleted = overlay / "files", overlay / "deleted.txt"
    name = next((n for n in queue if n.startswith(OVERLAY)), None)
    if name is None:
        return ["0265: no patch file in engine/patches"], ""
    # The raw bytes, as `git hash-object --no-filters`
    want = {p.relative_to(files).as_posix(): hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
            for p in sorted(files.rglob("*")) if p.is_file() for data in [p.read_bytes()]}
    gone = set(deleted.read_text(encoding="utf-8").split("\n")) - {""} if deleted.exists() else set()
    made = {s.path: s.new_blob for s in queue[name] if not s.deleted}
    dropped = {s.path for s in queue[name] if s.deleted} | {s.old_path for s in queue[name] if s.renamed}
    problems = [f"{p} differs from files/; run overlay.py make, or pull after a pin move" for p in made
                if p in want and made[p] and made[p] != want[p]]
    base, base_problems = read_base(overlay / "base.txt")
    for s in queue[name]:
        mode = s.new_mode or base.get(s.old_path, ("",))[0]
        if s.path in want and mode and mode != (have := disk_mode(files / s.path)):
            problems.append(f"{s.path} is {have} in files/, {mode} in the patch; run overlay.py make")
    problems += [f"{p} is not in files/" for p in made if p not in want]
    problems += [f"{p} is in files/ but not in the patch; run overlay.py make" for p in want if p not in made]
    problems += [f"{p} is in deleted.txt but not deleted; run overlay.py make" for p in sorted(gone - dropped)]
    problems += [f"{p} is deleted but not in deleted.txt" for p in sorted(dropped - gone)]
    problems += [] if deleted.exists() else ["deleted.txt is missing"]
    problems += [f"{p}; run overlay.py pull" for p in base_problems or compare_base(queue[name], base)]
    return [f"{name}: {p}" for p in problems], f"0265 matches {len(want)} file(s) and {len(gone)} deletion(s)"


def count(broken):
    """"56 file(s) break rule 1, 9 break rule 2" from {rule: number of files}"""
    text = ", ".join(f"{n} break rule {rule}" for rule, n in sorted(broken.items()))
    return text.replace(" break", " file(s) break", 1)


def tally(queue, regex):
    """(patch files with a matching section, those with no other section, {path: is new}, "+added/-removed")"""
    ours = {name: [s for s in found if s.match(regex)] for name, found in queue.items()}
    ours = {name: found for name, found in ours.items() if found}
    hits = [s for found in ours.values() for s in found]
    paths = {}
    for s in hits:
        paths.setdefault(s.path, s.old_path != s.path)  # its first section made it: added, or a rename's new name
    whole = sum(len(found) == len(queue[name]) for name, found in ours.items())
    return len(ours), whole, paths, f"+{sum(s.added for s in hits)}/-{sum(s.removed for s in hits)}"


def report(queue, installer):
    patches, whole, paths, lines = tally(queue, installer)
    new = sum(paths.values())
    web = tally({name: found for name, found in queue.items() if after_web(name)}, WEB)
    return [f"O: {len(paths)} paths ({new} new, {len(paths) - new} upstream) in {patches} patches; "
            f"whole {whole}, split {patches - whole}; {lines}",
            f"W: {web[0]} patches after {WEB_LAST}; {web[3]}"]


def check(queue, installer, overlay):
    """(problem lines, verdict line, exit status)"""
    problems, broken = [], {}
    for rule, by_file in ((1, rule_overlay(queue, installer)), (2, rule_web(queue))):
        by_file = {name: lines for name, lines in by_file.items() if lines}
        if by_file:
            broken[rule] = len(by_file)
        problems += [line for lines in by_file.values() for line in lines]
    blobs, matched = rule_overlay_blobs(queue, overlay)
    problems += blobs
    if problems:
        verdict = [count(broken)] if broken else []
        verdict += [f"{len(blobs)} break(s) of rule 3"] if blobs else []
        return problems, "FAIL: " + ", ".join(verdict), 1
    return [], f"OK: {len(queue)} patch files; {matched}; no web UI after {WEB_LAST}", 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", type=pathlib.Path, default=pathlib.Path(__file__).resolve().parents[2])
    parser.add_argument("--report", action="store_true")
    parser.add_argument("--log", type=pathlib.Path, help="write every line here")
    args = parser.parse_args()
    overlay = args.repo / "engine/packaging/windows-installer"
    try:
        queue = {p.name: sections(p) for p in sorted((args.repo / "engine/patches").glob("*.patch"))}
        if not queue:
            raise ValueError("no patch files in engine/patches")
        installer = installer_regex(overlay)
        if args.report:
            lines, verdict, status = report(queue, installer), None, 0
        else:
            lines, verdict, status = check(queue, installer, overlay)
    except (ValueError, re.error) as e:
        lines, verdict, status = [], f"FAIL: {e}", 1
    if args.log:
        args.log.write_text("".join(ln + "\n" for ln in [*lines, *([verdict] if verdict else [])]), encoding="utf-8")
    room = MAX_LINES - 1
    if len(lines) > room:
        where = f" in {args.log}" if args.log else "; use --log FILE"
        lines = lines[:room - 1] + [f"... {len(lines) - room + 1} more{where}"]
    for line in lines + ([verdict] if verdict else []):
        print(line)
    return status


if __name__ == "__main__":
    sys.exit(main())
