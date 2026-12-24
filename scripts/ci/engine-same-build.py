#!/usr/bin/env python3
"""Check that two patch queues give the same engine.

    engine-same-build.py tree A B [--allow REGEX] [--repo DIR]
                                        the two commits' trees are equal, or differ only in
                                        paths that match REGEX
    engine-same-build.py noop BUILD     ninja has nothing to do in BUILD
    engine-same-build.py stage BUILD OUT   list everything `cmake --install` installs
    engine-same-build.py bin BUILD OUT     list the engine binary, its objects and static libraries
    engine-same-build.py pp BUILD OUT      list each source's preprocessed text and compiler flags
    engine-same-build.py compare M1 M2     compare two lists from the same mode

stage, bin and pp write "<value>  <name>" lines. They refuse a BUILD that ninja would change, and
one where a source file or folder changed after BUILD was started: ninja can't see files that
CMake read when it configured, plain globs, or a source with an older time.
Every mode takes --log FILE (default engine/work/same-build.log) for the full result.

Recipe for two builds, before and after a change to the patches:
  1. Make both in the same folder (paths are compiled in), each from an empty engine/work/build:
     delete the folder or move it away before the second build.
  2. Build with engine/scripts/build.sh and the same COMMIT= (any fixed word),
     PYROVISION_ENGINE_LAUNCHER=off, PYTHONDONTWRITEBYTECODE=1 (else the build adds __pycache__
     folders to the source, and the lists are refused), build options, installed packages and umask.
  3. Keep release= in engine/UPSTREAM as it is until compare says SAME, then raise it. COMMIT= and
     release= are compiled in. The release date is the upstream commit's, so it doesn't change.
  4. Write the lists after each build, before the source changes again, and compare them.
tree needs no build. If it says SAME without --allow, both sides build from the same source.

Not compared:
  - file times and owners of installed files: they say when and by whom it was installed.
  - pp leaves -D, -U and the include folders out of the flags: they act only through the
    preprocessed text, which is compared. It skips .cu files, which nvcc compiles in several
    passes, and FFmpeg, which isn't in compile_commands.json. bin covers both.

Limits:
  - compare refuses a list against itself, but can't tell a copied list, or two lists of one
    build, from a second build.
  - The source is the folder CMake was run on. A change outside it (packages, engine/scripts,
    the target of a link) isn't seen.
  - A copied build folder looks new, as does an old one after the clock was set back.
  - noop says only what ninja knows. It is no proof that a build matches its source.
  - Code that uses __DATE__ or __TIME__ always differs.

Exit status: 0 same, 1 different, 2 the check couldn't be made.
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import pathlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

ENGINE = pathlib.Path(__file__).resolve().parents[2] / "engine"
MAX_LINES = 15
JOBS = 4
DEPFILE_ALONE = {"-MD", "-MMD", "-c"}
DEPFILE_PAIR = {"-o", "-MF", "-MT", "-MQ"}
PREPROCESSOR = ("-D", "-U", "-I", "-isystem", "-iquote", "-idirafter", "-include")


class CannotCheck(Exception):
    pass


def run(cmd, **kwargs):
    r = subprocess.run([str(c) for c in cmd], capture_output=True, **kwargs)
    if r.returncode:
        raise CannotCheck(f"{shlex.join(map(str, cmd))[:200]}: exit {r.returncode}\n"
                          + r.stderr.decode(errors="replace")[-1500:])
    return r.stdout


def sha(data):
    return hashlib.sha256(data).hexdigest()


def tree(repo, a, b, allow):
    """(problems, verdict) for the paths that differ between two commits or trees."""
    ids = [run(["git", "-C", repo, "rev-parse", "--verify", "--end-of-options", x + "^{tree}"]).decode().strip()
           for x in (a, b)]
    # Without renames both names of a moved file are listed, and both must be allowed
    names = run(["git", "-C", repo, "diff-tree", "-r", "-z", "--no-renames", "--ignore-submodules=none",
                 "--name-only", *ids])
    paths = [os.fsdecode(p) for p in names.split(b"\0") if p]
    bad = [p for p in paths if not (allow and re.search(allow, p))]
    if bad:
        return bad, f"DIFF ({len(bad)} paths)"
    if paths:
        return [], f"SAME ({len(paths)} allowed paths differ)"
    if ids[0] != ids[1]:
        raise CannotCheck(f"trees {ids[0]} and {ids[1]} differ, but git lists no path")
    return [], f"SAME (tree {ids[0]})"


def noop(build):
    """What ninja would do in build; empty when it is up to date."""
    # With a glob, `ninja -n` always says it would re-run CMake: it can't tell that checking the
    # glob changes nothing. So check it here as ninja does, and leave that step out of a copy.
    globs = build / "CMakeFiles/VerifyGlobs.cmake"
    if globs.exists():
        run(["cmake", "-P", globs], cwd=build)
    text = (build / "build.ninja").read_text(encoding="utf-8")
    text = re.sub(r"(?m)^(build \S*cmake\.verify_globs: VERIFY_GLOBS) \|.*$", r"\1", text)
    with tempfile.NamedTemporaryFile("w", dir=build, suffix=".ninja", encoding="utf-8") as copy:
        copy.write(text)
        copy.flush()
        out = run(["ninja", "-C", build, "-f", copy.name, "-n", "-d", "explain", "all", "build.ninja"],
                  stdin=subprocess.DEVNULL, env=dict(os.environ, NINJA_STATUS=""))
    lines = out.decode(errors="replace").splitlines()
    if "ninja: no work to do." in lines:
        return []
    return [ln for ln in lines if not ln.startswith("ninja: Entering")] or ["ninja said nothing"]


def changed_source(build):
    """A source file or folder that changed after the build was started, or None."""
    cache = (build / "CMakeCache.txt").read_text(encoding="utf-8")
    source = re.search(r"(?m)^CMAKE_HOME_DIRECTORY:INTERNAL=(.+)$", cache)
    if not source:
        raise CannotCheck(f"{build}/CMakeCache.txt names no source folder")
    # ctime, because cp -p, tar and rsync set the other one back. If the build's oldest file is
    # newer than every source, so is everything built. A folder's ctime shows a removed file.
    started = min(p.lstat().st_ctime_ns for p in build.rglob("*"))
    for folder, folders, files in os.walk(source[1], onerror=fail):
        folders[:] = [d for d in folders if d != ".git" and pathlib.Path(folder, d) != build]
        for path in (folder, *(os.path.join(folder, f) for f in [*folders, *files] if f != ".git")):
            if os.lstat(path).st_ctime_ns >= started:
                return path
    return None


def fail(error):
    raise error


def stage(build, out):
    """{path: value} of every file, link and folder the build installs."""
    root = pathlib.Path(tempfile.mkdtemp(prefix="stage.", dir=out.parent))
    try:
        env = dict(os.environ, DESTDIR=str(root))
        env.pop("CMAKE_INSTALL_MODE", None)  # it can install links to the files instead
        run(["cmake", "--install", build], env=env)
        found = {}
        for path in root.rglob("*"):
            mode = f"{path.lstat().st_mode & 0o7777:o}"
            if path.is_symlink():
                value = "link:" + sha(os.fsencode(os.readlink(path)))
            else:
                value = f"dir:{mode}" if path.is_dir() else f"{sha(path.read_bytes())}:{mode}"
            found[str(path.relative_to(root))] = value
        return found
    finally:
        shutil.rmtree(root)


def commands(build):
    return json.loads((build / "compile_commands.json").read_text(encoding="utf-8"))


def output(entry, build):
    return os.path.relpath(os.path.join(entry["directory"], entry["output"]), build)


def binaries(build, _out):
    """{path: sha256}. The objects and libraries are there to name what changed in the binary."""
    # The objects compile_commands.json names, not every .o: an old one may be left over
    names = {output(e, build) for e in commands(build)} | {str(p.relative_to(build)) for p in build.rglob("*.a")}
    found = {n: sha((build / n).read_bytes()) if (build / n).is_file() else "missing" for n in names}
    found["vibepollo"] = sha((build / "vibepollo").read_bytes())
    return found


def preprocess(entry):
    """(sha256 of the preprocessed text, sha256 of the flags that act after it)."""
    args = iter(shlex.split(entry["command"]))
    cmd, flags = [], []
    for arg in args:
        if arg in DEPFILE_PAIR:
            next(args)
        elif arg not in DEPFILE_ALONE:
            cmd.append(arg)
            if arg in PREPROCESSOR:
                cmd.append(next(args))
            elif not arg.startswith(PREPROCESSOR):
                flags.append(arg)
    # To stdout, so no object or depfile in the build changes
    text = run([*cmd, "-E", "-P"], cwd=entry["directory"])
    return sha(text), sha("\0".join(flags).encode())


def preprocessed(build, _out):
    entries = [e for e in commands(build) if not e["file"].endswith(".cu")]
    found = {}
    with concurrent.futures.ThreadPoolExecutor(JOBS) as pool:
        for entry, (text, flags) in zip(entries, pool.map(preprocess, entries)):
            name = output(entry, build)
            found[name], found[name + " (flags)"] = text, flags
    return found


def read_manifest(path):
    lines = path.read_text(encoding="utf-8", errors="surrogateescape").splitlines()
    pairs = [ln.split("  ", 1) for ln in lines]
    if not pairs or any(len(p) != 2 for p in pairs):
        raise CannotCheck(f"{path} is empty or isn't a list from this tool")
    return {name: value for value, name in pairs}


def manifest_diff(a, b):
    """One line for each entry that differs between two manifest files."""
    if os.path.samefile(a, b):
        raise CannotCheck(f"{a} and {b} are the same file")
    old, new = read_manifest(a), read_manifest(b)
    lines = []
    for name in sorted(old.keys() | new.keys()):
        if name not in new or name not in old:
            lines.append(f"{name}: only in {a if name in old else b}")
        elif old[name] != new[name]:
            # The mode follows the hash, so a change of only the mode stays visible
            short = [re.sub(r"[0-9a-f]{64}", lambda m: m[0][:12], v[name]) for v in (old, new)]
            lines.append(f"{name}: {short[0]} != {short[1]}")
    return lines


def write_manifest(make, build, out):
    out.unlink(missing_ok=True)  # a failed run must not leave an earlier list
    if work := noop(build):
        raise CannotCheck(f"{build} isn't up to date, build it first: {work[0]}")
    if path := changed_source(build):
        raise CannotCheck(f"{path} changed after {build} was started, build again from an empty folder")
    found = make(build, out)
    out.write_text("".join(f"{found[name]}  {name}\n" for name in sorted(found)), encoding="utf-8",
                   errors="surrogateescape")
    return [], f"{len(found)} entries in {out}"


def check(args):
    if args.mode == "tree":
        return tree(args.repo, args.a, args.b, args.allow)
    if args.mode == "noop":
        work = noop(args.build.resolve())
        return work, "DIFF (ninja has work to do)" if work else "ninja: no work to do."
    if args.mode == "compare":
        lines = manifest_diff(args.a, args.b)
        total = len(read_manifest(args.a).keys() | read_manifest(args.b).keys())
        return lines, f"DIFF ({len(lines)} of {total} entries)" if lines else f"SAME ({total} entries)"
    make = {"stage": stage, "bin": binaries, "pp": preprocessed}[args.mode]
    return write_manifest(make, args.build.resolve(), args.out.resolve())


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = parser.add_subparsers(dest="mode", required=True)
    for mode, names in (("tree", "a b"), ("noop", "build"), ("stage", "build out"), ("bin", "build out"),
                        ("pp", "build out"), ("compare", "a b")):
        sub = modes.add_parser(mode)
        for name in names.split():
            sub.add_argument(name, type=str if mode == "tree" else pathlib.Path)
        sub.add_argument("--log", type=pathlib.Path, default=ENGINE / "work/same-build.log")
        if mode == "tree":
            sub.add_argument("--allow", metavar="REGEX")
            sub.add_argument("--repo", type=pathlib.Path, default=ENGINE / "work/vibepollo")
    args = parser.parse_args()
    try:
        lines, verdict = check(args)
        status = 1 if lines else 0
    except (CannotCheck, OSError, ValueError, KeyError, re.error) as e:
        lines, verdict, status = [], f"FAIL: couldn't check: {e}", 2
    args.log.parent.mkdir(parents=True, exist_ok=True)
    args.log.write_text("".join(ln + "\n" for ln in [*lines, verdict]), encoding="utf-8", errors="surrogateescape")
    if len(lines) > MAX_LINES:
        lines = [*lines[:MAX_LINES], f"... {len(lines) - MAX_LINES} more in {args.log}"]
    for line in [*lines, *verdict.splitlines()[:4]]:
        print(line[:300].encode(errors="replace").decode())
    return status


if __name__ == "__main__":
    sys.exit(main())
