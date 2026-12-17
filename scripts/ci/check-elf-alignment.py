#!/usr/bin/env python3
"""16 KB page check of the native libraries in a TV App Bundle or APK (Google Play's rule).

    check-elf-alignment.py <*.aab | *.apk | *.so>...

Play refuses updates whose 64-bit native libraries don't support 16 KB pages (Android TV's
TV-G6 since 2026-08-01, every app targeting API 35+ from 2027-02-01). Rules from
developer.android.com/guide/practices/page-sizes ("Check the alignment of ELF segments",
"Check the RELRO security flag"), for each 64-bit (ELFCLASS64) library:
  - every PT_LOAD segment has p_align >= 0x4000;
  - each PT_GNU_RELRO ends on a 16 KB boundary ((p_vaddr + p_memsz) % 0x4000 == 0) or where
    its PT_LOAD ends (no writable .data or .bss after it), or there is none. Otherwise a 16 KB
    device's linker makes the rest of that page read-only and the app crashes writing there.
32-bit libraries (armeabi-v7a) run only on 4 KB pages: listed, not checked.

Libraries are lib/<abi>/*.so in an APK and <module>/lib/<abi>/*.so in an App Bundle (base/lib/
for the base module). AGP's debug symbols
(BUNDLE-METADATA/com.android.tools.build.debugsymbols/<abi>/*.so.dbg) don't match, and a
BUNDLE-METADATA module is skipped. No 64-bit library at all fails: the TV app has some,
so none means a layout change this check no longer sees.

An App Bundle (a zip with BundleConfig.pb, and every *.aab) must also ask bundletool for 16 KB
zip alignment of uncompressed native libraries in the APKs Play makes:
BundleConfig.optimizations.uncompress_native_libraries.alignment is PAGE_ALIGNMENT_16K (or
PAGE_ALIGNMENT_64K, a multiple). Unset means bundletool's 4 KB default and fails. The protobuf
is parsed in pure Python (no protoc or bundletool in the CI image) with the numbers from
https://github.com/google/bundletool/blob/master/src/main/proto/config.proto (read 2026-11-22):
BundleConfig.optimizations = 2, Optimizations.uncompress_native_libraries = 2,
UncompressNativeLibraries.enabled = 1 and .alignment = 2, PAGE_ALIGNMENT_4K = 1, _16K = 2,
_64K = 3.

No NDK: program headers are read from the ELF files. Exit 0 when every library passes, 1 with
each problem as a ::error:: line, 2 on bad usage. Tested by scripts/ci/test-elf-alignment.py.
"""

import re
import struct
import sys
import zipfile

PAGE_16K = 0x4000
PT_LOAD = 1
PT_GNU_RELRO = 0x6474E552
# bundletool config.proto (module docstring): UncompressNativeLibraries.PageAlignment
PAGE_ALIGNMENT = {0: "PAGE_ALIGNMENT_UNSPECIFIED (bundletool: 4 KB)", 1: "PAGE_ALIGNMENT_4K",
                  2: "PAGE_ALIGNMENT_16K", 3: "PAGE_ALIGNMENT_64K"}
PAGE_ALIGNMENT_OK = (2, 3)
# lib/<abi>/<name>.so at the top (APK) or under a module folder (App Bundle)
LIB = re.compile(r"^(?:(?P<module>[^/]+)/)?lib/(?P<abi>[^/]+)/[^/]+\.so$")


def program_headers(data):
    """(elf class 32 or 64, [(p_type, p_vaddr, p_memsz, p_align)]) of an ELF file's bytes.
    Raises ValueError when they aren't an ELF file or its program header table is cut short."""
    if len(data) < 16 or data[:4] != b"\x7fELF":
        raise ValueError("not an ELF file")
    cls, enc = data[4], data[5]
    if cls not in (1, 2) or enc not in (1, 2):
        raise ValueError(f"unknown ELF class {cls} or data encoding {enc}")
    e = "<" if enc == 1 else ">"
    if cls == 2:
        hdr, phdr = e + "16xHHIQQQIHHHHHH", e + "IIQQQQQQ"
    else:
        hdr, phdr = e + "16xHHIIIIIHHHHHH", e + "IIIIIIII"
    if len(data) < struct.calcsize(hdr):
        raise ValueError("ELF header cut short")
    f = struct.unpack_from(hdr, data)
    phoff, phentsize, phnum = f[4], f[8], f[9]
    if phnum and phentsize < struct.calcsize(phdr):
        raise ValueError(f"program header entries of {phentsize} bytes")
    if phoff + phnum * phentsize > len(data):
        raise ValueError("program header table cut short")
    out = []
    for i in range(phnum):
        p = struct.unpack_from(phdr, data, phoff + i * phentsize)
        if cls == 2:  # p_type, p_flags, p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_align
            out.append((p[0], p[3], p[6], p[7]))
        else:  # p_type, p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_flags, p_align
            out.append((p[0], p[2], p[5], p[7]))
    return (64 if cls == 2 else 32), out


def problems(data):
    """(elf class, [problem, ...]) of one library: empty when it supports 16 KB pages."""
    cls, phs = program_headers(data)
    if cls != 64:
        return cls, []
    errs = []
    loads = [p for p in phs if p[0] == PT_LOAD]
    if not loads:
        errs.append("no LOAD segment")
    for _, vaddr, _, align in loads:
        if align < PAGE_16K:
            errs.append(f"LOAD segment at {vaddr:#x} aligned to {align:#x}, below 16 KB")
    for _, vaddr, memsz, _ in (p for p in phs if p[0] == PT_GNU_RELRO):
        end = vaddr + memsz
        if end % PAGE_16K == 0:
            continue
        home = [l for l in loads if l[1] <= vaddr < l[1] + l[2]]
        if home and home[0][1] + home[0][2] == end:
            continue  # nothing writable after RELRO in its LOAD segment
        errs.append(f"GNU_RELRO {vaddr:#x}-{end:#x} ends {end % PAGE_16K:#x} into a 16 KB page "
                    f"and writable data follows it in its LOAD segment")
    return cls, errs


def proto_fields(data):
    """{field number: [value, ...]} of one protobuf message: an int for a varint, bytes for a
    length-delimited field. Raises ValueError on a message cut short or an unknown wire type."""
    def varint(i):
        n = shift = 0
        while True:
            if i >= len(data) or shift > 63:
                raise ValueError("protobuf varint cut short")
            b = data[i]
            n |= (b & 0x7F) << shift
            i += 1
            if not b & 0x80:
                return n, i
            shift += 7
    out = {}
    i = 0
    while i < len(data):
        key, i = varint(i)
        field, wire = key >> 3, key & 7
        if wire == 0:
            value, i = varint(i)
        elif wire == 2:
            size, i = varint(i)
            if i + size > len(data):
                raise ValueError("protobuf field cut short")
            value, i = data[i:i + size], i + size
        elif wire in (1, 5):
            size = 8 if wire == 1 else 4
            if i + size > len(data):
                raise ValueError("protobuf field cut short")
            value, i = data[i:i + size], i + size
        else:
            raise ValueError(f"protobuf wire type {wire}")
        out.setdefault(field, []).append(value)
    return out


def page_alignment(bundle_config):
    """UncompressNativeLibraries.alignment of a BundleConfig.pb (0 when unset). The last value
    of a repeated singular field wins, as in protobuf."""
    level = bundle_config
    for field in (2, 2):  # optimizations, uncompress_native_libraries
        found = [v for v in proto_fields(level).get(field, []) if isinstance(v, bytes)]
        if not found:
            return 0
        level = found[-1]
    found = [v for v in proto_fields(level).get(2, []) if isinstance(v, int)]
    return found[-1] if found else 0


def check_bundle_config(label, data):
    """Print the verdict of an App Bundle's BundleConfig.pb: True when it asks for 16 KB."""
    try:
        value = page_alignment(data)
    except ValueError as e:
        print(f"::error::{label}: {e}")
        return False
    name = PAGE_ALIGNMENT.get(value, f"unknown alignment {value}")
    if value in PAGE_ALIGNMENT_OK:
        print(f"  ok  {label}: {name}")
        return True
    print(f"::error::{label}: {name}; the APKs Play makes from it need PAGE_ALIGNMENT_16K")
    return False


def check_one(label, data):
    """Print the verdict of one library: (passes, was checked as 64-bit)."""
    try:
        cls, errs = problems(data)
    except ValueError as e:
        print(f"::error::{label}: {e}")
        return False, False
    if cls != 64:
        print(f"  --  {label}: 32-bit, 4 KB pages only (not checked)")
        return True, False
    for e in errs:
        print(f"::error::{label}: {e}")
    if not errs:
        print(f"  ok  {label}: 16 KB LOAD alignment and RELRO")
    return not errs, True


def check_archive(path):
    ok = True
    checked = 0
    with zipfile.ZipFile(path) as z:
        names = set(z.namelist())
        if "BundleConfig.pb" in names:
            ok &= check_bundle_config(f"{path.rsplit('/', 1)[-1]}:BundleConfig.pb", z.read("BundleConfig.pb"))
        elif path.endswith(".aab"):
            print(f"::error::{path}: no BundleConfig.pb (not an App Bundle)")
            ok = False
        for name in sorted(names):
            m = LIB.match(name)
            if not m or m.group("module") == "BUNDLE-METADATA":
                continue
            passed, was64 = check_one(f"{path.rsplit('/', 1)[-1]}:{name}", z.read(name))
            ok &= passed
            checked += was64
    if not checked:
        print(f"::error::{path}: no 64-bit native library (lib/<abi>/*.so or <module>/lib/<abi>/*.so)")
        return False
    return ok


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    ok = True
    for path in argv:
        print(f"== {path.rsplit('/', 1)[-1]}")
        try:
            if path.endswith(".so"):
                with open(path, "rb") as f:
                    ok &= check_one(path, f.read())[0]
            else:
                ok &= check_archive(path)
        except (OSError, zipfile.BadZipFile) as e:
            print(f"::error::{path}: {e}")
            ok = False
    print("16 KB page check passed" if ok else "16 KB page check FAILED (docs/release.md, \"16 KB pages\")")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
