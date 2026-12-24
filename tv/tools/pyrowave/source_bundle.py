#!/usr/bin/env python3
"""The TV PyroWave library's Corresponding Source bundle, for tv/tools/build-pyrowave.sh
(--source-bundle, --check-source-bundle, --from-bundle). It holds only the upstream sources the
prebuilt library is built from, exactly as pinned, plus SOURCES.txt and manifest/.

    source_bundle.py make   --gits DIR --entries FILE --pins FILE --version V --out-dir DIR
    source_bundle.py verify --bundle FILE --entries FILE --pins FILE --version V --work DIR
                            [--cache DIR]
    source_bundle.py prebuilt --prebuilt DIR --patches DIR --entries FILE --pins FILE
    source_bundle.py series PATCHES_DIR

entries: one line per tree, "<folder> <repo> <commit> <url>". <commit> is a full id, or ^<folder>
for the first parent of that folder's commit (the shader splice reads each fix commit's parent).
pins: the build script's KEY=VALUE pins, listed in SOURCES.txt as they are.

make: exports each commit from the build's fresh, fsck'ed repositories (<gits>/<repo>.git),
checks the files against the commit's tree (hashed here, no git filters), and writes
pyrovision-tv-pyrowave-<V>-source.tar.zst: a tar with sorted names, mtime 0, owner 0, fixed
modes, compressed with zstd -19 --long=27 -T1, so the same pins (and the same zstd) give the
same bytes.

verify (default): proves the bundle's CONTENT is exactly the pinned sources. The file must be one
zstd frame with nothing before or after it (the frame and block headers are parsed here; a few
trivial padding tricks are refused: a dictionary ID, the reserved or unused header bit, a block
over 128 KiB, an empty raw or RLE block other than an empty last raw block). Its decompressed
content (at most DECOMPRESSED_MAX bytes) is first walked here as raw tar blocks against an
allow-list of exactly what canonical_tar writes (walk_tar: a regular file, a folder, a GNU long
name of at most LONGNAME_MAX bytes before one of them; canonical owner, mode, time and padding
fields; valid checksums; the writer's end of archive), streaming and in bounded memory, before
tarfile reads it. Then it is unpacked and must be byte for byte the canonical tar make writes of
the verified tree: exactly the entries' trees (each folder's files hash to the git tree of a
commit object in manifest/commits that hashes to the pinned id), with SOURCES.txt and
manifest/trees.txt byte for byte the ones make writes. It does NOT prove that the compressed
encoding carries nothing else: zstd lets an encoder make choices that decompress to the same
content, and only strict mode closes that.

verify --strict: also proves the ENCODING: the file must be byte for byte what make (this
zstd, ZSTD's settings) makes of the verified tree. That holds only where the checker's zstd
encodes as the maker's did (the release job, made and checked on one runner; anyone with the same
zstd version); a mismatch whose content is the pinned sources says so and names the zstd. With --cache it then writes the verified objects into the build's source
cache (<cache>/<repo>.git, shallow at the bundled commits), so build-pyrowave.sh --offline can
build from the bundle alone. Needs no network and no git objects but the bundle's own.

prebuilt: ties the bundle's pins to the libraries the app ships: the checked-in PROVENANCE names
exactly these upstream commits and URLs, the patches that the patches folder's series file lists
(names and sha256, in order) and the pinned spliced slangmosh.hpp, and each <abi>/libpyrowave-shared.so
has the sha256 PROVENANCE records. (That the PROVENANCE is what these sources build is
tv-app's pyrowave job: it rebuilds them and compares byte for byte.)

series: prints the patches the series file lists, one name per line, in the order they apply.
"""
import argparse
import hashlib
import io
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import zlib

ZSTD = ["zstd", "-q", "-19", "--long=27", "-T1"]
COMPRESSED_MAX = 64 << 20
DECOMPRESSED_MAX = 512 << 20
MEMBERS_MAX = 100_000
LONGNAME_MAX = 4096
MESSAGE_MAX = 400
SMALL_FILE_MAX = 1 << 20
COMMIT_MAX = 64 << 10
COMMITS_MAX = 64
ZSTD_MAGIC = 0xFD2FB528
BLOCK_MAX = 128 << 10


def zstd_version():
    r = subprocess.run(["zstd", "--version"], capture_output=True, text=True)
    return one_line(r.stdout or r.stderr) or "unknown"


def one_line(text):
    """The first line of a tool's message, printable characters only, at most 200."""
    line = (text or "").strip().splitlines()[0] if (text or "").strip() else ""
    return "".join(c if c.isprintable() else "?" for c in line)[:200]


def q(value, limit=120, backslash=True):
    """Anything taken from the candidate file, for a message: printable ASCII only (every other
    character or byte escaped; a backslash too unless backslash is False, for a message whose
    parts are escaped already), at most limit characters."""
    keep = 0x5C if not backslash else -1
    value = value[:limit] if isinstance(value, bytes) else str(value)[:limit]
    if isinstance(value, bytes):
        text = "".join(chr(b) if (0x20 <= b < 0x7F and b != 0x5C) or b == keep else f"\\x{b:02x}" for b in value)
    else:
        text = "".join(c if (0x20 <= ord(c) < 0x7F and c != "\\") or ord(c) == keep else
                       (f"\\x{ord(c):02x}" if ord(c) < 0x100 else f"\\u{ord(c):04x}") for c in value)
    return text if len(text) <= limit else text[:limit] + "..."


def read_small(path, limit, what, binary=False):
    """A file of the candidate bundle that is read whole: refused when larger than limit."""
    size = os.path.getsize(path)
    if size > limit:
        raise BundleError(f"{what} is {size} bytes (at most {limit})")
    with open(path, "rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise BundleError(f"{what} is larger than {limit} bytes")
    if binary:
        return data
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        raise BundleError(f"{what} is not UTF-8")


LICENCE_RE = re.compile(r"^(licen[cs]e|copying|notice|copyright)", re.I)


class BundleError(Exception):
    pass


def bundle_name(version):
    return f"pyrovision-tv-pyrowave-{version}-source"


def git_object_id(kind, data):
    return hashlib.sha1(b"%s %d\0" % (kind.encode(), len(data)) + data).hexdigest()


def read_entries(path):
    out = []
    with open(path) as f:
        for line in f:
            if line.strip() and not line.startswith("#"):
                folder, repo, commit, url = line.split()
                out.append({"folder": folder, "repo": repo, "commit": commit, "url": url})
    folders = [e["folder"] for e in out]
    if len(set(folders)) != len(folders) or not out:
        raise BundleError(f"{path}: empty or a folder twice")
    for e in out:
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", e["folder"]):
            raise BundleError(f"bad folder name {e['folder']!r}")
    return out


def read_pins(path):
    pins = []
    with open(path) as f:
        for line in f:
            line = line.strip()
            if line:
                k, _, v = line.partition("=")
                pins.append((k, v))
    return pins


def commit_tree_and_parents(data):
    tree, parents = None, []
    for line in data.split(b"\n"):
        if not line:
            break
        if line.startswith(b"tree "):
            tree = line[5:].decode()
        elif line.startswith(b"parent "):
            parents.append(line[7:].decode())
    if not tree:
        raise BundleError("a commit object without a tree")
    return tree, parents


def git_sort_key(entry):
    mode, name, _ = entry
    return name + (b"/" if mode == b"40000" else b"")


def blob_id_of_file(path, size):
    """git's blob id of a file, read in chunks (memory stays bounded whatever its size)."""
    h = hashlib.sha1(b"blob %d\0" % size)
    n = 0
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
            n += len(chunk)
    if n != size:
        raise BundleError(f"{path} changed while it was read")
    return h.hexdigest()


def tree_of(root, links, objects=None):
    """The git tree id of folder root, with the gitlinks {relative path: commit} as submodule
    entries (their folders must be empty). objects, if given, collects every blob and tree as
    {id: (kind, data)}, a file's blob as ("blob-file", path)."""
    def walk(rel):
        full = os.path.join(root, rel) if rel else root
        entries = []
        for name in sorted(os.listdir(full)):
            r = os.path.join(rel, name) if rel else name
            p = os.path.join(full, name)
            st = os.lstat(p)
            bname = os.fsencode(name)
            if r in links:
                if not stat.S_ISDIR(st.st_mode) or os.listdir(p):
                    raise BundleError(f"submodule path {r} is not an empty folder")
                entries.append((b"160000", bname, bytes.fromhex(links[r])))
            elif stat.S_ISLNK(st.st_mode):
                data = os.fsencode(os.readlink(p))
                oid = git_object_id("blob", data)
                if objects is not None:
                    objects[oid] = ("blob", data)
                entries.append((b"120000", bname, bytes.fromhex(oid)))
            elif stat.S_ISDIR(st.st_mode):
                sub = walk(r)
                if sub is None:
                    raise BundleError(f"empty folder {r} (git has none)")
                entries.append((b"40000", bname, bytes.fromhex(sub)))
            elif stat.S_ISREG(st.st_mode):
                oid = blob_id_of_file(p, st.st_size)
                if objects is not None:
                    objects[oid] = ("blob-file", p)
                entries.append((b"100755" if st.st_mode & 0o111 else b"100644", bname, bytes.fromhex(oid)))
            else:
                raise BundleError(f"{q(r)}: not a file, folder or symlink")
        if not entries:
            return None
        data = b"".join(m + b" " + n + b"\0" + s for m, n, s in sorted(entries, key=git_sort_key))
        oid = git_object_id("tree", data)
        if objects is not None:
            objects[oid] = ("tree", data)
        return oid
    missing = [p for p in links if not os.path.isdir(os.path.join(root, p))]
    if missing:
        raise BundleError(f"submodule folder(s) missing: {q(', '.join(sorted(missing)))}")
    oid = walk("")
    if oid is None:
        raise BundleError(f"{root} is empty")
    return oid


def files_digest(root):
    """(file count, sha256 of the sha256sum-style listing of every file, sorted by path; a symlink
    is listed by its target)."""
    lines = []
    for top, dirs, files in os.walk(root):
        dirs.sort()
        for name in files + [d for d in dirs if os.path.islink(os.path.join(top, d))]:
            p = os.path.join(top, name)
            rel = os.path.relpath(p, root)
            if os.path.islink(p):
                lines.append(f"symlink:{os.readlink(p)}  {rel}\n")
            else:
                h = hashlib.sha256()
                with open(p, "rb") as f:
                    for chunk in iter(lambda: f.read(1 << 20), b""):
                        h.update(chunk)
                lines.append(f"{h.hexdigest()}  {rel}\n")
    lines.sort(key=lambda s: s.split("  ", 1)[1])
    return len(lines), hashlib.sha256("".join(lines).encode()).hexdigest()


def sources_text(version, top, resolved, links, pins):
    """SOURCES.txt: a function of the pins and the bundled files only (no dates, no paths of the
    machine that made it), so it is reproducible and verify can compare it byte for byte."""
    out = [f"Pyrovision TV {version}: Corresponding Source of the PyroWave decoder library",
           "(libpyrowave-shared.so in the TV app, tv/app/src/main/jni/pyrowave-renderer/prebuilt)",
           "",
           "The upstream sources tv/tools/build-pyrowave.sh builds the prebuilt library from, exactly",
           "as pinned: unpatched, without .git. Pyrovision's own part (the build script, the patches",
           "that tv/tools/pyrowave/patches/series lists, the shader splice",
           "tv/tools/pyrowave/pyrowave_bank.py, the prebuilt libraries and their PROVENANCE) is in",
           "the release tag v" + version + " of the Pyrovision repository",
           "(pyrovision-" + version + "-source.tar.gz); it is not repeated here.",
           "",
           "Trees: folder, upstream, commit, git tree, licence files, and the sha256 of the listing",
           "of every file's sha256 sorted by path (sha256sum's format; a symlink as symlink:<target>).",
           ""]
    roles = {}
    for e in resolved:
        keys = [k for k, v in pins if v == e["commit"]]
        roles[e["folder"]] = e.get("role") or ("pin " + ", ".join(keys) if keys else "")
    bundled = {e["commit"]: e["folder"] for e in resolved}
    for e in resolved:
        d = os.path.join(top, e["folder"])
        lic = sorted(n for n in os.listdir(d) if LICENCE_RE.match(n))
        count, digest = files_digest(d)
        out.append(f"{e['folder']}/  {e['url']}  {e['commit']}")
        if roles[e["folder"]]:
            out.append(f"  {roles[e['folder']]}")
        out.append(f"  tree {e['tree']}")
        out.append(f"  licence: {', '.join(lic) if lic else 'none at the top of the tree'}")
        out.append(f"  files: {count}, listing sha256 {digest}")
        unused = sorted((p, c) for p, c in links.get(e["folder"], {}).items())
        if unused:
            out.append("  submodule entries (empty folders here; the build uses only the bundled ones):")
            out.extend(f"    {p}  {c}" + (f"  (bundled: {bundled[c]}/)" if c in bundled else "") for p, c in unused)
        out.append("")
    out.append("The build script's pins (tv/tools/build-pyrowave.sh):")
    out.extend(f"  {k}={v}" for k, v in pins)
    out += ["",
            "How the build uses them: pyrowave/ is the library's source; granite/ goes to its Granite/",
            "folder, volk/ to Granite/third_party/volk, vulkan-headers/ to",
            "Granite/third_party/khronos/vulkan-headers. The patches (tag) change the decoder and two",
            "shader sources; the generated shaders/slangmosh.hpp is 186f0393's with the idwt_fs",
            "modules of pyrowave-idwt-fix/ and the wavelet_dequant modules of pyrowave-dequant-fix/",
            "spliced in, each checked against its parent (the -parent folders) by pyrowave_bank.py.",
            "",
            "To check this bundle: tv/tools/build-pyrowave.sh --check-source-bundle <this archive>",
            "(from the tag). To build from it without network: tv/tools/build-pyrowave.sh",
            "--from-bundle <this archive> --sources <an empty folder> [--abi ... | --host]",
            "(it verifies the bundle, fills the source cache from it and builds with --offline);",
            "tv/app/src/main/jni/pyrowave-renderer/prebuilt/README.md has the steps.",
            ""]
    return "\n".join(out)


class HashWriter:
    """A write-only file that keeps only the sha256 and the length of what is written."""

    def __init__(self):
        self.h, self.n = hashlib.sha256(), 0

    def write(self, data):
        self.h.update(data)
        self.n += len(data)
        return len(data)

    def tell(self):
        return self.n


def canonical_tar(stage, name, fileobj):
    """The bundle's tar of stage/name: sorted names, mtime 0, owner 0, fixed modes, GNU format."""
    with tarfile.open(fileobj=fileobj, mode="w", format=tarfile.GNU_FORMAT) as t:
        paths = [name]
        for top, dirs, files in os.walk(os.path.join(stage, name)):
            for n in dirs + files:
                paths.append(os.path.relpath(os.path.join(top, n), stage))
        for rel in sorted(paths, key=lambda p: p.split(os.sep)):
            full = os.path.join(stage, rel)
            st = os.lstat(full)
            ti = tarfile.TarInfo(rel)
            ti.mtime, ti.uid, ti.gid, ti.uname, ti.gname = 0, 0, 0, "", ""
            if stat.S_ISLNK(st.st_mode):
                ti.type, ti.linkname, ti.mode = tarfile.SYMTYPE, os.readlink(full), 0o777
                t.addfile(ti)
            elif stat.S_ISDIR(st.st_mode):
                ti.type, ti.mode = tarfile.DIRTYPE, 0o755
                t.addfile(ti)
            else:
                ti.mode = 0o755 if st.st_mode & 0o111 else 0o644
                ti.size = st.st_size
                with open(full, "rb") as f:
                    t.addfile(ti, f)


def deterministic_tar(stage, name, out_path):
    """canonical_tar, zstd-compressed into out_path (via out_path.part, removed on failure)."""
    buf = io.BytesIO()
    canonical_tar(stage, name, buf)
    tmp = out_path + ".part"
    try:
        with open(tmp, "wb") as f:
            subprocess.run(ZSTD + ["-c"], input=buf.getvalue(), stdout=f, check=True)
        os.replace(tmp, out_path)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)


def manifest_text(resolved, links):
    """manifest/trees.txt: a function of the pins and the trees only."""
    out = ["# tree <folder> <repo> <commit> <git tree>: the folder holds exactly that tree",
           "# link <folder> <path> <commit>: a submodule entry of that tree (an empty folder here)"]
    for e in resolved:
        out.append(f"tree {e['folder']} {e['repo']} {e['commit']} {e['tree']}")
        out.extend(f"link {e['folder']} {p} {c}" for p, c in sorted(links.get(e["folder"], {}).items()))
    return "\n".join(out) + "\n"


def zstd_single_frame(path):
    """Check that path is exactly one zstd frame (no skippable frame, no dictionary, nothing after
    it) by walking its frame and block headers; returns the frame's content size, or None when the
    header doesn't carry it."""
    size = os.path.getsize(path)
    if size > COMPRESSED_MAX:
        raise BundleError(f"{size} bytes: larger than any bundle ({COMPRESSED_MAX})")
    with open(path, "rb") as f:
        data = f.read()

    def need(pos, n):
        if pos + n > len(data):
            raise BundleError("the zstd frame is truncated")
    need(0, 5)
    magic = int.from_bytes(data[:4], "little")
    if 0x184D2A50 <= magic <= 0x184D2A5F:
        raise BundleError("a zstd skippable frame (the bundle is one frame and nothing else)")
    if magic != ZSTD_MAGIC:
        raise BundleError("not a zstd archive")
    fhd = data[4]
    fcs_flag, single, unused, reserved, checksum, dict_flag = \
        fhd >> 6, (fhd >> 5) & 1, (fhd >> 4) & 1, (fhd >> 3) & 1, (fhd >> 2) & 1, fhd & 3
    if reserved or unused:
        raise BundleError("a zstd frame header with its reserved or unused bit set")
    if dict_flag:
        raise BundleError("a zstd frame header with a dictionary ID field")
    pos = 5 + (0 if single else 1)
    fcs_size = (1 if single else 0, 2, 4, 8)[fcs_flag]
    need(pos, fcs_size)
    content = None
    if fcs_size:
        content = int.from_bytes(data[pos:pos + fcs_size], "little") + (256 if fcs_size == 2 else 0)
    pos += fcs_size
    while True:
        need(pos, 3)
        hdr = int.from_bytes(data[pos:pos + 3], "little")
        pos += 3
        last, btype, bsize = hdr & 1, (hdr >> 1) & 3, hdr >> 3
        if btype == 3:
            raise BundleError("a zstd block of the reserved type")
        if bsize > BLOCK_MAX:
            raise BundleError(f"a zstd block of {bsize} bytes (the format's limit is {BLOCK_MAX})")
        if bsize == 0 and (btype == 1 or not last):
            raise BundleError("an empty zstd block (each would carry bytes the content doesn't show)")
        pos += 1 if btype == 1 else bsize
        need(pos, 0)
        if last:
            break
    pos += 4 if checksum else 0
    need(pos, 0)
    if pos != len(data):
        raise BundleError(f"{len(data) - pos} byte(s) after the zstd frame (the bundle is one frame and nothing else)")
    if content is not None and content > DECOMPRESSED_MAX:
        raise BundleError(f"the frame says {content} bytes: larger than any bundle ({DECOMPRESSED_MAX})")
    return content


def decompress_capped(bundle, out_path, err_path):
    """zstd -d of bundle into out_path, stopped (a BundleError) past DECOMPRESSED_MAX bytes."""
    total = 0
    with open(out_path, "wb") as out, open(err_path, "wb") as err:
        proc = subprocess.Popen(["zstd", "-d", "-q", "--long=27", "-c", bundle], stdout=subprocess.PIPE, stderr=err)
        try:
            for chunk in iter(lambda: proc.stdout.read(1 << 20), b""):
                total += len(chunk)
                if total > DECOMPRESSED_MAX:
                    raise BundleError(f"more than {DECOMPRESSED_MAX} bytes decompressed: larger than any bundle")
                out.write(chunk)
        except BaseException:
            proc.kill()
            raise
        finally:
            proc.stdout.close()
            rc = proc.wait()
    if rc:
        with open(err_path, errors="replace") as f:
            raise BundleError(f"zstd could not decompress it ({one_line(f.read())})")
    return total


def sha256_stream_file(path):
    h, n = hashlib.sha256(), 0
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
            n += len(chunk)
    return h.hexdigest(), n


def git(gits, repo, *args, binary=False):
    r = subprocess.run(["git", "-C", os.path.join(gits, repo + ".git"), *args], capture_output=True, check=False)
    if r.returncode:
        raise BundleError(f"git {' '.join(args)} in {repo}: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout if binary else r.stdout.decode().strip()


def resolve_with(entries, parent_of):
    by_folder = {e["folder"]: e for e in entries}
    out = []
    for e in entries:
        e = dict(e)
        if e["commit"].startswith("^"):
            base = by_folder.get(e["commit"][1:])
            if base is None or base["commit"].startswith("^"):
                raise BundleError(f"{e['folder']}: {e['commit']} names no pinned folder")
            e["commit"] = parent_of(base)
            e["role"] = f"the parent of {base['folder']}/ ({base['commit'][:7]})"
        elif not re.fullmatch(r"[0-9a-f]{40}", e["commit"]):
            raise BundleError(f"{e['folder']}: bad commit {e['commit']}")
        out.append(e)
    return out


def links_of_listing(listing):
    links = {}
    for line in listing.splitlines():
        meta, _, path = line.partition("\t")
        mode, typ, oid = meta.split()
        if typ == "commit":
            links[path] = oid
    return links


def cmd_make(a):
    entries, pins = read_entries(a.entries), read_pins(a.pins)

    def parent_of(base):
        return git(a.gits, base["repo"], "rev-parse", "--verify", base["commit"] + "^1^{commit}")
    resolved = resolve_with(entries, parent_of)
    name = bundle_name(a.version)
    os.makedirs(a.out_dir, exist_ok=True)
    stage = os.path.join(a.out_dir, "." + name + ".stage")
    shutil.rmtree(stage, ignore_errors=True)
    try:
        make_in(a, resolved, pins, name, stage)
    finally:
        shutil.rmtree(stage, ignore_errors=True)


def make_in(a, resolved, pins, name, stage):
    top = os.path.join(stage, name)
    os.makedirs(os.path.join(top, "manifest", "commits"))
    links = {}
    for e in resolved:
        d = os.path.join(top, e["folder"])
        os.makedirs(d)
        tar = git(a.gits, e["repo"], "archive", "--format=tar", e["commit"], binary=True)
        with tarfile.open(fileobj=io.BytesIO(tar)) as t:
            t.extractall(d, filter="tar")
        cobj = git(a.gits, e["repo"], "cat-file", "commit", e["commit"], binary=True)
        if git_object_id("commit", cobj) != e["commit"]:
            raise BundleError(f"{e['repo']} {e['commit']}: the commit object does not hash to its id")
        want_tree, _ = commit_tree_and_parents(cobj)
        links[e["folder"]] = links_of_listing(git(a.gits, e["repo"], "ls-tree", "-r", e["commit"]))
        for p in links[e["folder"]]:
            os.makedirs(os.path.join(d, p), exist_ok=True)
        got = tree_of(d, links[e["folder"]])
        if got != want_tree:
            raise BundleError(f"{e['folder']}: the exported files make tree {got}, {e['commit']} has {want_tree}")
        e["tree"] = got
        with open(os.path.join(top, "manifest", "commits", e["commit"]), "wb") as f:
            f.write(cobj)
    with open(os.path.join(top, "manifest", "trees.txt"), "w") as f:
        f.write(manifest_text(resolved, links))
    with open(os.path.join(top, "SOURCES.txt"), "w") as f:
        f.write(sources_text(a.version, top, resolved, links, pins))
    out = os.path.join(a.out_dir, name + ".tar.zst")
    deterministic_tar(stage, name, out)
    shutil.copy(os.path.join(top, "SOURCES.txt"), os.path.join(a.out_dir, "SOURCES-tv-pyrowave.txt"))
    print(f"made with {' '.join(ZSTD)}: {zstd_version()}", file=sys.stderr)
    print(out)


_ZERO8 = b"\0" * 8


def _octal_field(field, width):
    """An octal number field as tarfile writes it: width-1 digits and a NUL."""
    if len(field) != width or field[-1:] != b"\0" or not all(48 <= b <= 55 for b in field[:-1]):
        return None
    return int(field[:-1], 8)


def walk_tar(path, name):
    """Walk the decompressed stream as raw 512-byte tar blocks, streaming (headers only; file data
    is skipped, never read), and allow exactly what canonical_tar writes: a regular file (mode 644 or
    755) or a folder (755) under name/, each optionally after one GNU long-name header of at most
    LONGNAME_MAX bytes; owner 0, empty user and group names, mtime 0, GNU magic, no link, no
    device, nothing in the GNU extension fields; valid checksums; then the writer's end of archive.
    Returns the member count. Anything else is a BundleError naming the offset."""
    size_total = os.path.getsize(path)
    members = 0
    declared = 0
    longname = None
    with open(path, "rb") as f:
        pos = 0
        while True:
            hdr = f.read(512)
            if len(hdr) < 512:
                raise BundleError(f"the tar ends inside a header at byte {pos}")
            if hdr == b"\0" * 512:
                if longname is not None:
                    raise BundleError(f"a long name with no member after it at byte {pos}")
                rest = size_total - pos
                if rest < 1024 or rest >= 1024 + 10240 or size_total % 10240:
                    raise BundleError(f"the tar's end at byte {pos} is not the writer's (two zero blocks, then "
                                      "zeros to a 10240-byte record)")
                f.seek(pos)
                for chunk in iter(lambda: f.read(1 << 16), b""):
                    if chunk.count(0) != len(chunk):
                        raise BundleError(f"data after the tar's end at byte {pos}")
                return members
            where = f"the header at byte {pos}"
            stored = _octal_field(hdr[148:155], 7)
            if hdr[155:156] != b" " or stored is None or \
                    stored != sum(hdr[:148]) + 256 + sum(hdr[156:]):
                raise BundleError(f"{where}: a bad checksum field")
            typeflag = hdr[156:157]
            if typeflag not in (b"0", b"5", b"L"):
                raise BundleError(f"{where}: tar type {q(typeflag)} (the bundle has only regular files, folders "
                                  "and GNU long names)")
            if longname is not None and typeflag == b"L":
                raise BundleError(f"{where}: two long names in a row")
            want_mode = {b"0": (b"0000644\0", b"0000755\0"), b"5": (b"0000755\0",), b"L": (b"0000000\0",)}[typeflag]
            if hdr[100:108] not in want_mode:
                raise BundleError(f"{where}: mode {q(hdr[100:108])} is not the writer's")
            if hdr[108:116] != b"0000000\0" or hdr[116:124] != b"0000000\0" or hdr[136:148] != b"00000000000\0":
                raise BundleError(f"{where}: owner or time fields other than the writer's (owner 0, mtime 0)")
            if hdr[257:265] != b"ustar  \0":
                raise BundleError(f"{where}: not the writer's GNU magic")
            if hdr[157:257].count(0) != 100 or hdr[265:500].count(0) != 235 or hdr[500:512].count(0) != 12:
                raise BundleError(f"{where}: link, user, group, device or GNU extension fields that are not empty")
            size = _octal_field(hdr[124:136], 12)
            if size is None:
                raise BundleError(f"{where}: a size field other than the writer's")
            if typeflag == b"5" and size:
                raise BundleError(f"{where}: a folder with data")
            data_end = pos + 512 + (size + 511) // 512 * 512
            if data_end > size_total:
                raise BundleError(f"{where}: declares {size} bytes, more than the stream holds")
            raw_name = hdr[:100]
            nul = raw_name.find(b"\0")
            field = raw_name if nul < 0 else raw_name[:nul]
            if nul >= 0 and raw_name[nul:].count(0) != 100 - nul:
                raise BundleError(f"{where}: bytes after the name's end")
            if typeflag == b"L":
                if field != b"././@LongLink":
                    raise BundleError(f"{where}: a long-name header named {q(field)}")
                if not 0 < size <= LONGNAME_MAX:
                    raise BundleError(f"{where}: a long name of {size} bytes (at most {LONGNAME_MAX})")
                data = f.read(size)
                if len(data) != size or data[-1:] != b"\0" or data.count(0) != 1:
                    raise BundleError(f"{where}: a long name that is not one NUL-terminated name")
                longname = data[:-1]
                f.seek(data_end)
                pos = data_end
                continue
            full = longname if longname is not None else field
            if longname is not None and not longname.startswith(field):
                raise BundleError(f"{where}: its name is not the start of the long name before it")
            longname = None
            try:
                text = full.decode("utf-8")
            except UnicodeDecodeError:
                raise BundleError(f"{where}: a name that is not UTF-8: {q(full)}")
            is_dir = typeflag == b"5"
            if is_dir != text.endswith("/"):
                raise BundleError(f"{where}: {q(text)}: a folder's name ends in /, a file's doesn't")
            parts = text.rstrip("/").split("/")
            if parts[0] != name or ".." in parts or "." in parts or "" in parts:
                raise BundleError(f"{where}: unexpected member {q(text)} (everything is under {name}/)")
            if len(parts) == 1 and not is_dir:
                raise BundleError(f"{name} is not a folder")
            members += 1
            if members > MEMBERS_MAX:
                raise BundleError(f"more than {MEMBERS_MAX} members: larger than any bundle")
            declared += size
            if declared > DECOMPRESSED_MAX:
                raise BundleError(f"members of more than {DECOMPRESSED_MAX} bytes: larger than any bundle")
            if (size + 511) // 512 * 512 - size:
                f.seek(pos + 512 + size)
                pad = f.read((size + 511) // 512 * 512 - size)
                if pad.count(0) != len(pad):
                    raise BundleError(f"{where}: data in the padding after the file")
            f.seek(data_end)
            pos = data_end


def safe_members(t, name):
    seen = set()
    total = 0
    for m in t:
        parts = m.name.rstrip("/").split("/")
        if parts[0] != name or ".." in parts or "" in parts or m.name.startswith("/"):
            raise BundleError(f"unexpected member {q(m.name)} (everything is under {name}/)")
        if m.type not in (tarfile.REGTYPE, tarfile.AREGTYPE, tarfile.DIRTYPE):
            raise BundleError(f"{q(m.name)}: not a regular file or folder (tar type {q(m.type)})")
        if len(seen) >= MEMBERS_MAX:
            raise BundleError(f"more than {MEMBERS_MAX} members: larger than any bundle")
        total += m.size
        if total > DECOMPRESSED_MAX:
            raise BundleError(f"members of more than {DECOMPRESSED_MAX} bytes: larger than any bundle")
        if len(parts) == 1 and not m.isdir():
            raise BundleError(f"{name} is not a folder")
        if m.name.rstrip("/") in seen:
            raise BundleError(f"{q(m.name)} is in the archive twice")
        seen.add(m.name.rstrip("/"))
        yield m


def write_loose_file(cache_git, oid, path):
    """A blob from a file, compressed in chunks."""
    d = os.path.join(cache_git, "objects", oid[:2])
    p = os.path.join(d, oid[2:])
    if os.path.exists(p):
        return
    os.makedirs(d, exist_ok=True)
    tmp = p + ".tmp"
    z = zlib.compressobj()
    with open(path, "rb") as src, open(tmp, "wb") as f:
        f.write(z.compress(b"blob %d\0" % os.fstat(src.fileno()).st_size))
        for chunk in iter(lambda: src.read(1 << 20), b""):
            f.write(z.compress(chunk))
        f.write(z.flush())
    os.chmod(tmp, 0o444)
    os.replace(tmp, p)


def write_loose(cache_git, oid, kind, data):
    d = os.path.join(cache_git, "objects", oid[:2])
    p = os.path.join(d, oid[2:])
    if os.path.exists(p):
        return
    os.makedirs(d, exist_ok=True)
    tmp = p + ".tmp"
    with open(tmp, "wb") as f:
        f.write(zlib.compress(b"%s %d\0" % (kind.encode(), len(data)) + data))
    os.chmod(tmp, 0o444)
    os.replace(tmp, p)


def cmd_verify(a):
    entries, pins = read_entries(a.entries), read_pins(a.pins)
    name = bundle_name(a.version)
    shutil.rmtree(a.work, ignore_errors=True)
    os.makedirs(a.work)
    zstd_single_frame(a.bundle)
    raw_tar = os.path.join(a.work, "bundle.tar")
    decompress_capped(a.bundle, raw_tar, os.path.join(a.work, "zstd.err"))
    unpacked = os.path.join(a.work, "unpacked")
    os.makedirs(unpacked)
    walk_tar(raw_tar, name)
    try:
        with tarfile.open(raw_tar, mode="r:") as t:
            members = list(safe_members(t, name))
            t.extractall(unpacked, members=members, filter="data")
    except (tarfile.TarError, OSError, UnicodeError) as e:
        raise BundleError(f"the archive does not unpack safely: {type(e).__name__}: {e}")
    top = os.path.join(unpacked, name)
    if os.path.islink(top) or not os.path.isdir(top):
        raise BundleError(f"no {name}/ in the bundle (is it the bundle of Pyrovision {a.version}?)")
    commits_dir = os.path.join(top, "manifest", "commits")
    commit_objs = {}
    names = sorted(os.listdir(commits_dir))
    if len(names) > COMMITS_MAX:
        raise BundleError(f"manifest/commits holds {len(names)} entries (at most {COMMITS_MAX})")
    for n in names:
        data = read_small(os.path.join(commits_dir, n), COMMIT_MAX, f"manifest/commits/{q(n)}", binary=True)
        if git_object_id("commit", data) != n:
            raise BundleError(f"manifest/commits/{q(n)} does not hash to its name")
        commit_objs[n] = data
    trees, links = {}, {}
    trees_txt = read_small(os.path.join(top, "manifest", "trees.txt"), SMALL_FILE_MAX, "manifest/trees.txt")
    for line in trees_txt.splitlines():
        w = line.split()
        if not w or w[0].startswith("#"):
            continue
        if w[0] == "tree" and len(w) == 5:
            trees[w[1]] = {"repo": w[2], "commit": w[3], "tree": w[4]}
        elif w[0] == "link" and len(w) == 4:
            links.setdefault(w[1], {})[w[2]] = w[3]
        else:
            raise BundleError(f"manifest/trees.txt: bad line {q(line.strip())}")

    def parent_of(base):
        data = commit_objs.get(base["commit"])
        if data is None:
            raise BundleError(f"the bundle has no commit object for {base['folder']}/ ({base['commit']})")
        _, parents = commit_tree_and_parents(data)
        if not parents:
            raise BundleError(f"{base['commit']} has no parent")
        return parents[0]
    resolved = resolve_with(entries, parent_of)
    want = {e["folder"]: e for e in resolved}
    if set(trees) != set(want):
        raise BundleError(f"the bundle's trees {q(' '.join(sorted(trees)))} are not the pinned {' '.join(sorted(want))}")
    extra = sorted(set(os.listdir(top)) - set(want) - {"SOURCES.txt", "manifest"})
    if extra:
        raise BundleError(f"unexpected files in the bundle: {q(', '.join(extra))}")
    if set(os.listdir(os.path.join(top, "manifest"))) != {"commits", "trees.txt"}:
        raise BundleError("manifest/ holds more than commits/ and trees.txt")
    for e in resolved:
        m = trees[e["folder"]]
        if (m["repo"], m["commit"]) != (e["repo"], e["commit"]):
            raise BundleError(f"{e['folder']}/ is {q(m['repo'])} {q(m['commit'])}, the pin is {e['repo']} {e['commit']}")
    if set(commit_objs) != {e["commit"] for e in resolved}:
        raise BundleError("manifest/commits is not exactly the pinned commits")
    objects = {}
    for e in resolved:
        m = trees[e["folder"]]
        obj = {} if a.cache else None
        got = tree_of(os.path.join(top, e["folder"]), links.get(e["folder"], {}), obj)
        ctree, _ = commit_tree_and_parents(commit_objs[e["commit"]])
        if not got == m["tree"] == ctree:
            raise BundleError(f"{e['folder']}/: the files make tree {got}, the manifest says {q(m['tree'])}, "
                              f"the commit {ctree}")
        e["tree"] = got
        objects[e["folder"]] = obj
        print(f"OK: {e['folder']}/ = {e['repo']} {e['commit']} (tree {got})")
    sources = read_small(os.path.join(top, "SOURCES.txt"), SMALL_FILE_MAX, "SOURCES.txt")
    if sources != sources_text(a.version, top, resolved, links, pins):
        raise BundleError("SOURCES.txt is not the one these pins and files give")
    print("OK: SOURCES.txt as the pins give it")
    if trees_txt != manifest_text(resolved, links):
        raise BundleError("manifest/trees.txt is not the one these pins and trees give")
    print("OK: manifest/trees.txt as the pins and trees give it")
    canon = HashWriter()
    canonical_tar(unpacked, name, canon)
    got_sha, got_len = sha256_stream_file(raw_tar)
    if (got_sha, got_len) != (canon.h.hexdigest(), canon.n):
        raise BundleError(f"the archive's tar ({got_len} bytes) is not the canonical tar of its verified tree "
                          f"({canon.n} bytes): it holds something unpacking hides (a duplicate or extra "
                          "member, data after the end, other metadata)")
    print(f"OK: one zstd frame whose content is exactly the canonical tar ({got_len} bytes, sha256 {got_sha})")
    if a.strict:
        remade = os.path.join(a.work, "remade.tar.zst")
        deterministic_tar(unpacked, name, remade)
        want, have = sha256_file(remade), sha256_file(a.bundle)
        if want != have:
            raise BundleError(f"strict: the content is exactly the pinned sources, but the encoding differs from what "
                              f"{zstd_version()} makes of it with {' '.join(ZSTD)} (bundle sha256 {have}, remade "
                              f"{want}): strict mode needs the maker's zstd")
        print(f"OK: strict: the file is byte for byte what {' '.join(ZSTD)} ({zstd_version()}) makes of it")
    if a.cache:
        for e in resolved:
            cache_git = os.path.join(a.cache, e["repo"] + ".git")
            if not os.path.isdir(cache_git):
                subprocess.run(["git", "init", "-q", "--bare", "--template=", cache_git], check=True,
                               env={k: v for k, v in os.environ.items() if not k.startswith("GIT_")})
            for oid, (kind, data) in objects[e["folder"]].items():
                if kind == "blob-file":
                    write_loose_file(cache_git, oid, data)
                else:
                    write_loose(cache_git, oid, kind, data)
            write_loose(cache_git, e["commit"], "commit", commit_objs[e["commit"]])
        for repo in sorted({e["repo"] for e in resolved}):
            cache_git = os.path.join(a.cache, repo + ".git")
            mine = {e["commit"] for e in resolved if e["repo"] == repo}
            shallow_path = os.path.join(cache_git, "shallow")
            shallow = set()
            if os.path.exists(shallow_path):
                with open(shallow_path) as f:
                    shallow = {x.strip() for x in f if x.strip()}
            for c in mine:
                _, parents = commit_tree_and_parents(commit_objs[c])
                if any(p not in mine for p in parents):
                    shallow.add(c)
                ref = os.path.join(cache_git, "refs", "pins", c)
                os.makedirs(os.path.dirname(ref), exist_ok=True)
                with open(ref, "w") as f:
                    f.write(c + "\n")
            with open(shallow_path, "w") as f:
                f.write("".join(s + "\n" for s in sorted(shallow)))
        print(f"OK: the bundle's objects are in the source cache {a.cache}")
    print(f"PASS: {q(os.path.basename(a.bundle))}: " + ("its bytes are exactly the bundle make writes of the pinned sources"
          if a.strict else "its content is exactly the pinned sources (the encoding is not checked; strict mode does)"))


PROVENANCE_SOURCES = (("pyrowave", "PYROWAVE_COMMIT"), ("pyrowave-shaders-idwt_fs", "PYROWAVE_IDWT_FIX_COMMIT"),
                      ("pyrowave-shaders-wavelet_dequant", "PYROWAVE_DEQUANT_FIX_COMMIT"),
                      ("granite", "GRANITE_COMMIT"), ("volk", "VOLK_COMMIT"),
                      ("vulkan-headers", "VULKAN_HEADERS_COMMIT"))


# PYROWAVE_EXTRA_CFLAGS would stand between the script's last flag and CMake's Release flags
PLAIN_FLAGS_RE = re.compile(r" -ffile-prefix-map=\S+ +-O3 ")


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def read_series(patches_dir):
    """The patch names in <patches_dir>/series, in order. One name per line; blank lines and
    lines starting with # don't count."""
    with open(os.path.join(patches_dir, "series")) as f:
        lines = [line.strip() for line in f]
    names = []
    for name in lines:
        if not name or name.startswith("#"):
            continue
        if "/" in name or not os.path.isfile(os.path.join(patches_dir, name)):
            raise ValueError(f"series: {name} is not a file in the patches folder")
        if name in names:
            raise ValueError(f"series: {name} is listed twice")
        if not os.path.getsize(os.path.join(patches_dir, name)):
            raise ValueError(f"series: {name} is empty")  # patch(1) accepts it and changes nothing
        names.append(name)
    if not names:
        raise ValueError("series: no patch is listed")
    unlisted = sorted(n for n in os.listdir(patches_dir) if n.endswith(".patch") and n not in names)
    if unlisted:
        # Not an error: a patch can be here for the Windows client before the TV applies it
        print("source_bundle: warning: not in series, so not applied: " + ", ".join(unlisted), file=sys.stderr)
    return names


def cmd_series(a):
    print("\n".join(read_series(a.patches)))


def cmd_prebuilt(a):
    entries, pins = read_entries(a.entries), dict(read_pins(a.pins))
    url_of = {e["commit"]: e["url"] for e in entries}
    with open(os.path.join(a.prebuilt, "PROVENANCE")) as f:
        lines = f.read().splitlines()
    problems = []
    sources, patches, abis, section = {}, [], {}, None
    for line in lines:
        w = line.split()
        if not w or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
            abis[section] = None
        elif section is not None:
            if line.startswith("sha256="):
                abis[section] = line[len("sha256="):]
            elif w[0] == "compile" and not PLAIN_FLAGS_RE.search(line):
                problems.append(f"{section}'s compile line has other flags than the build script's between "
                                "-ffile-prefix-map and -O3")
        elif w[0] == "extra_cflags":
            problems.append(f"built with extra compiler flags: {' '.join(w[1:])}")
        elif w[0] == "patch":
            patches.append((w[1], w[2]))
        elif w[0] == "slangmosh.hpp":
            sources["slangmosh.hpp"] = w[1]
        elif len(w) == 3 and w[0] in dict(PROVENANCE_SOURCES):
            if w[0] in sources:
                problems.append(f"PROVENANCE names {w[0]} twice")
            sources[w[0]] = (w[1], w[2])
    for name, key in PROVENANCE_SOURCES:
        want = (url_of.get(pins[key], "?"), pins[key])
        if sources.get(name) != want:
            problems.append(f"PROVENANCE {name}: {sources.get(name)}, the bundle's pin is {want}")
    if sources.get("slangmosh.hpp") != pins["SPLICED_SLANGMOSH_SHA256"]:
        problems.append(f"PROVENANCE slangmosh.hpp {sources.get('slangmosh.hpp')}, the pin is {pins['SPLICED_SLANGMOSH_SHA256']}")
    have = [(n, sha256_file(os.path.join(a.patches, n))) for n in read_series(a.patches)]
    if patches != have:
        problems.append(f"PROVENANCE's patches {patches} are not {a.patches}'s {have}")
    libs = sorted(d for d in os.listdir(a.prebuilt) if os.path.isfile(os.path.join(a.prebuilt, d, "libpyrowave-shared.so")))
    if sorted(abis) != libs or not libs:
        problems.append(f"PROVENANCE's ABIs {sorted(abis)} are not the libraries' {libs}")
    for abi in libs:
        got = sha256_file(os.path.join(a.prebuilt, abi, "libpyrowave-shared.so"))
        if abis.get(abi) != got:
            problems.append(f"{abi}/libpyrowave-shared.so has sha256 {got}, PROVENANCE says {abis.get(abi)}")
    if problems:
        raise BundleError("the shipped libraries are not recorded as built from these pins: " + "; ".join(problems))
    print(f"OK: {a.prebuilt}: PROVENANCE names the bundle's pins and patch series, and the "
          f"{len(libs)} libraries ({', '.join(libs)}) are the ones it records")


def main(argv):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("make")
    v = sub.add_parser("verify")
    pb = sub.add_parser("prebuilt")
    pb.add_argument("--prebuilt", required=True)
    pb.add_argument("--patches", required=True)
    sub.add_parser("series").add_argument("patches")
    for s in (m, v, pb):
        s.add_argument("--entries", required=True)
        s.add_argument("--pins", required=True)
    for s in (m, v):
        s.add_argument("--version", required=True)
    m.add_argument("--gits", required=True)
    m.add_argument("--out-dir", required=True)
    v.add_argument("--bundle", required=True)
    v.add_argument("--work", required=True)
    v.add_argument("--cache")
    v.add_argument("--strict", action="store_true", help="also require the file's bytes to be what make writes")
    a = p.parse_args(argv)
    try:
        {"make": cmd_make, "verify": cmd_verify, "prebuilt": cmd_prebuilt, "series": cmd_series}[a.cmd](a)
    except BundleError as e:
        print(f"source_bundle: FAIL: {q(str(e), MESSAGE_MAX, backslash=False)}", file=sys.stderr)
        return 1
    except Exception as e:  # noqa: BLE001 - a bad bundle gets a one-line reason, never a traceback
        print(f"source_bundle: FAIL: {a.cmd}: {type(e).__name__}: {q(str(e), MESSAGE_MAX)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
