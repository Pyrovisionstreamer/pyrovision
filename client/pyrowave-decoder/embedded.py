#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Print the content of a file a git-format patch adds (new file), exactly.

    embedded.py OUTER.patch PATH
"""
import sys


def main():
    outer, path = sys.argv[1], sys.argv[2]
    lines = open(outer, "rb").read().split(b"\n")
    want = f"+++ b/{path}".encode()
    for i, line in enumerate(lines):
        if line == want:
            break
    else:
        sys.exit(f"{outer} does not add {path}")
    hunk = lines[i + 1]
    if not hunk.startswith(b"@@ -0,0 +1"):
        sys.exit("expected one hunk adding the whole file")
    count = int(hunk.split(b"+1,")[1].split(b" ")[0]) if b"+1," in hunk else 1
    body = lines[i + 2:i + 2 + count]
    out = bytearray()
    for b in body:
        if not b.startswith(b"+"):
            sys.exit("unexpected line in an added file")
        out += b[1:] + b"\n"
    # "\ No newline at end of file" follows the hunk when the file has no final newline.
    if i + 2 + count < len(lines) and lines[i + 2 + count].startswith(b"\\ No newline"):
        out = out[:-1]
    sys.stdout.buffer.write(bytes(out))


if __name__ == "__main__":
    main()
