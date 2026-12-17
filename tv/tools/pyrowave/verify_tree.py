#!/usr/bin/env python3
"""Check that a folder holds exactly a git tree's files, hashing them here (no git filters).

    verify_tree.py DIR LS_TREE_FILE

LS_TREE_FILE: `git ls-tree -r -z <commit>` output. Every blob entry must exist in DIR with the
same blob id (sha1 of "blob <size>\\0" + content; a symlink's target for mode 120000) and the
same kind (regular, executable, symlink); submodule entries (commit) must be empty or absent
folders; DIR must hold nothing else. Exit 0 when it matches, 1 with the differences otherwise.
"""
import hashlib
import os
import stat
import sys


def blob_id(data):
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def main(argv):
    if len(argv) != 3:
        print(__doc__)
        return 2
    root, listing = argv[1], open(argv[2], "rb").read()
    want, gitlinks = {}, set()
    for rec in listing.split(b"\0"):
        if not rec:
            continue
        meta, _, path = rec.partition(b"\t")
        mode, typ, oid = meta.split(b" ")
        p = os.fsdecode(path)
        if typ == b"blob":
            want[p] = (mode.decode(), oid.decode())
        elif typ == b"commit":
            gitlinks.add(p)
        else:
            print(f"verify_tree: unexpected entry {rec!r}")
            return 1
    if not want:
        print("verify_tree: the tree listing is empty")
        return 1
    problems = []
    seen = set()
    for top, dirs, files in os.walk(root):
        rel_top = os.path.relpath(top, root)
        for name in files + [d for d in dirs if os.path.islink(os.path.join(top, d))]:
            full = os.path.join(top, name)
            rel = os.path.normpath(os.path.join(rel_top, name))
            seen.add(rel)
            if rel not in want:
                problems.append(f"extra file {rel}")
                continue
            mode, oid = want[rel]
            st = os.lstat(full)
            if stat.S_ISLNK(st.st_mode):
                kind, data = "120000", os.fsencode(os.readlink(full))
            elif stat.S_ISREG(st.st_mode):
                kind = "100755" if st.st_mode & 0o111 else "100644"
                with open(full, "rb") as f:
                    data = f.read()
            else:
                problems.append(f"{rel}: not a file or symlink")
                continue
            if kind != mode:
                problems.append(f"{rel}: mode {kind}, the tree says {mode}")
            if blob_id(data) != oid:
                problems.append(f"{rel}: content differs from blob {oid}")
        dirs[:] = [d for d in dirs if not os.path.islink(os.path.join(top, d))]
    for p in sorted(set(want) - seen):
        problems.append(f"missing {p}")
    for g in sorted(gitlinks):
        full = os.path.join(root, g)
        if os.path.exists(full) and (not os.path.isdir(full) or os.listdir(full)):
            problems.append(f"submodule path {g} is not empty")
    for p in problems[:20]:
        print(f"verify_tree: {p}")
    if len(problems) > 20:
        print(f"verify_tree: ... {len(problems) - 20} more")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
