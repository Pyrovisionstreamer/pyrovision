#!/usr/bin/env python3
"""Tests of scripts/ci/check-elf-alignment.py: the 16 KB page check of the TV app's libraries.

    scripts/ci/test-elf-alignment.py

Builds small ELF files holding only the program headers the check reads, using the RELRO
examples of developer.android.com/guide/practices/page-sizes (1 fails; 2, 3, 4 pass), plus one
LOAD segment aligned to 4 KB, a 32-bit one, and App Bundle and APK zips holding them under
base/lib/<abi>/ and lib/<abi>/, with debug symbols where AGP puts them
(BUNDLE-METADATA/com.android.tools.build.debugsymbols/<abi>/*.so.dbg, as in the 0.2.3 App Bundle).
App Bundles carry a BundleConfig.pb encoded with bundletool's config.proto field numbers (see the
check's docstring). The check runs as in CI (subprocess, exit status, ::error:: lines). No NDK, no
network; files go to a temporary folder.
"""

import os
import struct
import subprocess
import sys
import tempfile
import zipfile

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "check-elf-alignment.py")
PT_LOAD, PT_GNU_RELRO = 1, 0x6474E552
failed = 0


def elf64(phdrs):
    """A little-endian ELF64 shared object with these (p_type, p_vaddr, p_memsz, p_align)."""
    phoff, phentsize = 64, 56
    hdr = b"\x7fELF" + bytes([2, 1, 1]) + bytes(9)
    hdr += struct.pack("<HHIQQQIHHHHHH", 3, 183, 1, 0, phoff, 0, 0, 64, phentsize, len(phdrs), 64, 0, 0)
    body = b"".join(struct.pack("<IIQQQQQQ", t, 4, v, v, v, m, m, a) for t, v, m, a in phdrs)
    return hdr + body


def elf32(phdrs):
    """A little-endian ELF32 shared object (armeabi-v7a)."""
    phoff, phentsize = 52, 32
    hdr = b"\x7fELF" + bytes([1, 1, 1]) + bytes(9)
    hdr += struct.pack("<HHIIIIIHHHHHH", 3, 40, 1, 0, phoff, 0, 0, 52, phentsize, len(phdrs), 40, 0, 0)
    body = b"".join(struct.pack("<IIIIIIII", t, v, v, v, m, m, 4, a) for t, v, m, a in phdrs)
    return hdr + body


TEXT = (PT_LOAD, 0x0, 0x0CFAF0, 0x4000)
# page-sizes, example 1: RELRO ends 0x1000 into a page and .data/.bss follow in its LOAD
RELRO_BAD = elf64([TEXT, (PT_LOAD, 0xDFAF0, 0x04510, 0x4000), (PT_GNU_RELRO, 0xDFAF0, 0x01510, 1)])
# example 2: RELRO ends on a 16 KB boundary
RELRO_ALIGNED = elf64([TEXT, (PT_LOAD, 0xDFAF0, 0x03510, 0x4000), (PT_GNU_RELRO, 0xDFAF0, 0x00510, 1)])
# example 3: no RELRO
NO_RELRO = elf64([(PT_LOAD, 0, 0x680, 0x4000), (PT_LOAD, 0x4680, 0x1D8, 0x4000)])
# example 4: RELRO fills its LOAD segment (NDK r28+ layout, as in the TV app's libraries)
RELRO_WHOLE = elf64([(PT_LOAD, 0, 0x680, 0x4000), (PT_LOAD, 0x4680, 0x980, 0x4000),
                     (PT_GNU_RELRO, 0x4680, 0x980, 1)])
# a library linked with -z max-page-size=4096
LOAD_4K = elf64([(PT_LOAD, 0, 0x680, 0x1000), (PT_LOAD, 0x1680, 0x980, 0x1000),
                 (PT_GNU_RELRO, 0x1680, 0x980, 1)])
# armeabi-v7a: 4 KB, which is correct there
ARM32 = elf32([(PT_LOAD, 0, 0x680, 0x1000), (PT_LOAD, 0x1680, 0x980, 0x1000), (PT_GNU_RELRO, 0x1680, 0x900, 1)])


def pb_field(field, value):
    """One protobuf field: an int as a varint, bytes as length-delimited (sizes below 128)."""
    if isinstance(value, int):
        assert value < 128
        return bytes([field << 3, value])
    assert len(value) < 128
    return bytes([field << 3 | 2, len(value)]) + value


def bundle_config(alignment):
    """BundleConfig.pb: bundletool 1.18.3, uncompressed native libraries with this PageAlignment
    (None: no alignment field, bundletool's 4 KB default). Like the 0.2.3 App Bundle's (protoc
    --decode_raw), it has splits_config (1) before uncompress_native_libraries (2) in
    optimizations, so the check must step over a field it doesn't read."""
    uncompress = pb_field(1, 1) + (pb_field(2, alignment) if alignment is not None else b"")
    splits = pb_field(1, pb_field(1, 2) + pb_field(2, 1))
    return pb_field(1, pb_field(2, b"1.18.3")) + pb_field(2, splits + pb_field(2, uncompress))


CONFIG_16K = bundle_config(2)
DEBUG_SYMBOLS = "BUNDLE-METADATA/com.android.tools.build.debugsymbols"


def run(*paths):
    r = subprocess.run([sys.executable, "-I", SCRIPT, *paths], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


def expect(name, cond, out=""):
    global failed
    if cond:
        print(f"ok    {name}")
    else:
        failed += 1
        print(f"FAIL  {name}\n" + "".join(f"      {l}\n" for l in out.splitlines()))


def write(folder, name, data):
    path = os.path.join(folder, name)
    with open(path, "wb") as f:
        f.write(data)
    return path


def bundle(folder, name, files, config=CONFIG_16K):
    """An App Bundle (*.aab: BundleConfig.pb unless config is None) or APK zip with these files."""
    path = os.path.join(folder, name)
    with zipfile.ZipFile(path, "w") as z:
        if name.endswith(".aab") and config is not None:
            z.writestr("BundleConfig.pb", config)
            z.writestr("base/manifest/AndroidManifest.xml", b"")
        else:
            z.writestr("AndroidManifest.xml", b"")
        for entry, data in files.items():
            z.writestr(entry, data)
    return path


def main():
    with tempfile.TemporaryDirectory(prefix="test-elf-alignment-") as d:
        for name, data in (("example 2 (RELRO ends on 16 KB)", RELRO_ALIGNED),
                           ("example 3 (no RELRO)", NO_RELRO),
                           ("example 4 (RELRO fills its LOAD)", RELRO_WHOLE)):
            rc, out = run(write(d, "good.so", data))
            expect(f"{name} passes", rc == 0 and "16 KB LOAD alignment and RELRO" in out, out)

        rc, out = run(write(d, "relro.so", RELRO_BAD))
        expect("example 1 (writable data after RELRO in its page) fails",
               rc == 1 and "::error::" in out and "GNU_RELRO 0xdfaf0-0xe1000 ends 0x1000" in out, out)
        expect("... and its LOAD alignment is not blamed", "below 16 KB" not in out, out)

        rc, out = run(write(d, "load4k.so", LOAD_4K))
        expect("a LOAD segment aligned to 4 KB fails",
               rc == 1 and "LOAD segment at 0x0 aligned to 0x1000, below 16 KB" in out, out)

        rc, out = run(write(d, "arm32.so", ARM32))
        expect("a 32-bit library is listed, not checked", rc == 0 and "32-bit" in out, out)

        rc, out = run(write(d, "junk.so", b"not an elf"))
        expect("a file that isn't ELF fails", rc == 1 and "not an ELF file" in out, out)
        rc, out = run(write(d, "short.so", RELRO_ALIGNED[:100]))
        expect("a cut-short program header table fails", rc == 1 and "cut short" in out, out)

        # Debug symbols misaligned on purpose: a check that read them would fail. The 64-bit one
        # also gets the .so name a looser pattern (any */lib/<abi>/*.so) would take.
        good = bundle(d, "good.aab", {"base/lib/arm64-v8a/liba.so": RELRO_WHOLE,
                                      "base/lib/armeabi-v7a/liba.so": ARM32,
                                      f"{DEBUG_SYMBOLS}/arm64-v8a/liba.so.dbg": LOAD_4K,
                                      f"{DEBUG_SYMBOLS}/armeabi-v7a/liba.so.dbg": LOAD_4K,
                                      "BUNDLE-METADATA/lib/arm64-v8a/liba.so": LOAD_4K})
        rc, out = run(good)
        checked = [l for l in out.splitlines() if l.startswith(("  ok  ", "  --  ", "::error::"))]
        expect("an App Bundle with good libraries passes; exactly its two base libraries and its "
               "BundleConfig.pb are read, never the debug symbols",
               rc == 0 and "BUNDLE-METADATA" not in out and len(checked) == 3
               and "good.aab:base/lib/arm64-v8a/liba.so: 16 KB" in out
               and "good.aab:base/lib/armeabi-v7a/liba.so: 32-bit" in out
               and "good.aab:BundleConfig.pb: PAGE_ALIGNMENT_16K" in out, out)

        feature = bundle(d, "feature.aab", {"base/lib/arm64-v8a/liba.so": RELRO_WHOLE,
                                            "extra/lib/arm64-v8a/libb.so": LOAD_4K})
        rc, out = run(feature)
        expect("a feature module's library is checked too",
               rc == 1 and "::error::feature.aab:extra/lib/arm64-v8a/libb.so" in out, out)

        libs = {"base/lib/arm64-v8a/liba.so": RELRO_WHOLE}
        for name, config, want in (("4k.aab", bundle_config(1), "PAGE_ALIGNMENT_4K"),
                                   ("unset.aab", bundle_config(None), "PAGE_ALIGNMENT_UNSPECIFIED"),
                                   ("noopt.aab", pb_field(1, pb_field(2, b"1.18.3")), "PAGE_ALIGNMENT_UNSPECIFIED")):
            rc, out = run(bundle(d, name, libs, config))
            expect(f"an App Bundle whose BundleConfig.pb says {want} fails ({name})",
                   rc == 1 and f"::error::{name}:BundleConfig.pb: {want}" in out, out)
        rc, out = run(bundle(d, "64k.aab", libs, bundle_config(3)))
        expect("PAGE_ALIGNMENT_64K (a multiple of 16 KB) passes", rc == 0 and "PAGE_ALIGNMENT_64K" in out, out)
        rc, out = run(bundle(d, "cut.aab", libs, CONFIG_16K[:-1]))
        expect("a cut-short BundleConfig.pb fails", rc == 1 and "cut short" in out, out)
        rc, out = run(bundle(d, "noconfig.aab", libs, None))
        expect("an .aab without BundleConfig.pb fails", rc == 1 and "no BundleConfig.pb" in out, out)

        bad = bundle(d, "bad.aab", {"base/lib/arm64-v8a/liba.so": RELRO_WHOLE,
                                    "base/lib/arm64-v8a/libmisaligned.so": LOAD_4K,
                                    "base/lib/armeabi-v7a/liba.so": ARM32})
        rc, out = run(bad)
        expect("an App Bundle with one misaligned library fails and names it",
               rc == 1 and "::error::bad.aab:base/lib/arm64-v8a/libmisaligned.so" in out
               and "16 KB page check FAILED" in out, out)

        apk = bundle(d, "app.apk", {"lib/arm64-v8a/liba.so": RELRO_BAD})
        rc, out = run(apk)
        expect("an APK's lib/<abi>/ is checked too", rc == 1 and "app.apk:lib/arm64-v8a/liba.so" in out, out)

        rc, out = run(bundle(d, "empty.aab", {"base/dex/classes.dex": b""}))
        expect("an App Bundle without native libraries fails", rc == 1 and "no 64-bit native library" in out, out)
        rc, out = run(bundle(d, "only32.aab", {"base/lib/armeabi-v7a/liba.so": ARM32}))
        expect("an App Bundle with only 32-bit libraries fails", rc == 1 and "no 64-bit native library" in out, out)

        rc, out = run(write(d, "notzip.aab", b"junk"))
        expect("a file that isn't a zip fails", rc == 1 and "::error::" in out, out)

        rc, out = run()
        expect("no argument is a usage error", rc == 2, out)

    print("all passed" if not failed else f"{failed} FAILED")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
