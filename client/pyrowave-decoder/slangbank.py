#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""List or extract the SPIR-V modules and reflection blobs in a slangmosh-generated header.

    slangbank.py shaders/slangmosh.hpp                       one line per entry: name, bytes, sha256
    slangbank.py shaders/slangmosh.hpp NAME INDEX OUT.spv [OUT.refl]
                                                             write entry NAME's INDEX-th module
"""
import hashlib
import re
import struct
import sys


def parse(text):
    bank = re.search(r"static const uint32_t spirv_bank\[\] =\s*\{(.*?)\n\};", text, re.S)
    words = [int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]+)", bank[1])]
    refl = re.search(r"static const uint8_t reflection_bank\[\] =\s*\{(.*?)\n\};", text, re.S)
    rbytes = bytes(int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]+)", refl[1]))
    out = {}
    pat = (r"layout\.unserialize\(reflection_bank \+ (\d+), (\d+)\);\s*this->(\w+)(?:\[(\d+)\])? = "
           r"device\.request_(?:program|shader)\(spirv_bank \+ (\d+), (\d+), &layout\);")
    for m in re.finditer(pat, text):
        name = m[3] + (f"[{m[4]}]" if m[4] else "")
        off, size = int(m[5]), int(m[6])
        out.setdefault(name, []).append((words[off:off + size // 4], rbytes[int(m[1]):int(m[1]) + int(m[2])]))
    return out


def blob(words):
    return struct.pack(f"<{len(words)}I", *words)


def main():
    d = parse(open(sys.argv[1]).read())
    if len(sys.argv) > 4:
        w, r = d[sys.argv[2]][int(sys.argv[3])]
        open(sys.argv[4], "wb").write(blob(w))
        if len(sys.argv) > 5:
            open(sys.argv[5], "wb").write(r)
        return
    for k, v in d.items():
        for w, r in v:
            print(k, len(w) * 4, hashlib.sha256(blob(w)).hexdigest()[:16], hashlib.sha256(r).hexdigest()[:12])


if __name__ == "__main__":
    main()
