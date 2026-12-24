#!/usr/bin/env python3
"""Unit tests of check-prebuilt.py's comparisons (no build, no network).
Run: python3 -I tv/tools/pyrowave/test_check_prebuilt.py (tv/tools/test-pyrowave-native.sh does)."""
import importlib.util
import hashlib
import os
import shutil
import struct
import tempfile
import unittest

here = os.path.dirname(os.path.abspath(__file__))


def _read(path):
    with open(path, "rb") as f:
        return f.read()

spec = importlib.util.spec_from_file_location("check_prebuilt", os.path.join(here, "check-prebuilt.py"))
cp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cp)

PROV = """# libpyrowave-shared.so, built by tv/tools/build-pyrowave.sh (patched)
pyrowave https://github.com/Themaister/pyrowave 186f0393b77f7755953b5ecde994bb1cec2e4155
pyrowave-shaders-idwt_fs https://github.com/Themaister/pyrowave a0d2e71e98b85f6a23f62407df21a39e9745b875
pyrowave-shaders-wavelet_dequant https://github.com/Themaister/pyrowave a32b05e03d70826b19d4d11ff74fe166ed74371b
granite https://github.com/Themaister/Granite b6cffd5ce81f540f0855e6778428483e14763d9b
volk https://github.com/zeux/volk 47cddf7ed97b94118a08aacb548a411188e016cc
vulkan-headers https://github.com/KhronosGroup/Vulkan-Headers 6802bb4733b63ed5efd3adb308a6c885ef180ea1
patch 0001-a.patch 1111111111111111111111111111111111111111111111111111111111111111
patch 0002-b.patch 2222222222222222222222222222222222222222222222222222222222222222
patch 0003-c.patch 3333333333333333333333333333333333333333333333333333333333333333
licence MIT and GPL-3.0
slangmosh.hpp aaaa
spirv_bank bbbb
api_version 0.6.0
pyrowave.h cccc
ndk 29.0.14206865
cmake 4.4.4
[arm64-v8a]
sha256=dddd
size=10
"""


def elf(sections):
    """A minimal ELF64 LE file: a null section, the given (name, bytes) sections, .shstrtab."""
    names = b"\0" + b"".join(n.encode() + b"\0" for n, _ in sections) + b".shstrtab\0"
    body = bytearray(b"\0" * 64)
    offs = []
    for _, data in sections:
        offs.append((len(body), len(data)))
        body += data
    str_off = len(body)
    body += names
    shoff = len(body)
    heads = [struct.pack("<IIQQQQIIQQ", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)]
    pos = 1
    for (n, _), (off, size) in zip(sections, offs):
        heads.append(struct.pack("<IIQQQQIIQQ", pos, 1, 0, 0, off, size, 0, 0, 1, 0))
        pos += len(n) + 1
    heads.append(struct.pack("<IIQQQQIIQQ", pos, 3, 0, 0, str_off, len(names), 0, 0, 1, 0))
    body += b"".join(heads)
    body[0:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", body, 0x28, shoff)
    struct.pack_into("<HHH", body, 0x3A, 64, len(heads), len(heads) - 1)
    return bytes(body)


class Provenance(unittest.TestCase):
    def setUp(self):
        self.base = cp.parse_provenance(PROV)

    def other(self, old, new):
        self.assertIn(old, PROV)
        return cp.parse_provenance(PROV.replace(old, new))

    def test_parse_keeps_every_patch_in_order(self):
        self.assertEqual(self.base["patches"], [("0001-a.patch", "1" * 64), ("0002-b.patch", "2" * 64),
                                                ("0003-c.patch", "3" * 64)])
        self.assertEqual(self.base["arm64-v8a"]["sha256"], "dddd")
        self.assertEqual(self.base[""]["ndk"], "29.0.14206865")

    def test_same_sources_pass(self):
        self.assertEqual(cp.compare_sources(self.base, cp.parse_provenance(PROV)), [])
        self.assertEqual(cp.compare_sources(self.base, self.other("cmake 4.4.4", "cmake 3.28.3")), [])

    def test_an_edited_patch_fails(self):
        for old, new in (("0001-a.patch 1111111111111111111111111111111111111111111111111111111111111111", "0001-a.patch 9999999999999999999999999999999999999999999999999999999999999999"),
                         ("0002-b.patch 2222222222222222222222222222222222222222222222222222222222222222", "0002-b.patch 9999999999999999999999999999999999999999999999999999999999999999"),
                         ("patch 0003-c.patch 3333333333333333333333333333333333333333333333333333333333333333\n", ""),
                         ("patch 0003-c.patch 3333333333333333333333333333333333333333333333333333333333333333\n", "patch 0003-c.patch 3333333333333333333333333333333333333333333333333333333333333333\npatch 0004-d.patch 4444444444444444444444444444444444444444444444444444444444444444\n")):
            self.assertTrue(cp.compare_sources(self.base, self.other(old, new)), old)

    def test_reordered_patches_fail(self):
        swapped = PROV.replace("patch 0001-a.patch 1111111111111111111111111111111111111111111111111111111111111111\npatch 0002-b.patch 2222222222222222222222222222222222222222222222222222222222222222",
                               "patch 0002-b.patch 2222222222222222222222222222222222222222222222222222222222222222\npatch 0001-a.patch 1111111111111111111111111111111111111111111111111111111111111111")
        self.assertTrue(cp.compare_sources(self.base, cp.parse_provenance(swapped)))

    def test_extra_compiler_flags_fail_on_either_side(self):
        extra = self.other("cmake 4.4.4", "cmake 4.4.4\nextra_cflags -g")
        for pre, fresh in ((extra, self.base), (self.base, extra), (extra, extra)):
            self.assertIn("extra compiler flags", " ".join(cp.compare_sources(pre, fresh)))

    def test_every_source_record_is_compared(self):
        for old, new in (("186f0393b77f7755953b5ecde994bb1cec2e4155", "0" * 40),
                         ("a0d2e71e98b85f6a23f62407df21a39e9745b875", "0" * 40),
                         ("a32b05e03d70826b19d4d11ff74fe166ed74371b", "0" * 40),
                         ("b6cffd5ce81f540f0855e6778428483e14763d9b", "0" * 40),
                         ("47cddf7ed97b94118a08aacb548a411188e016cc", "0" * 40),
                         ("6802bb4733b63ed5efd3adb308a6c885ef180ea1", "0" * 40),
                         ("slangmosh.hpp aaaa", "slangmosh.hpp 9999"),
                         ("spirv_bank bbbb", "spirv_bank 9999"),
                         ("pyrowave.h cccc", "pyrowave.h 9999"),
                         ("api_version 0.6.0", "api_version 0.7.0")):
            self.assertTrue(cp.compare_sources(self.base, self.other(old, new)), old)


class Identity(unittest.TestCase):
    a = elf([(".text", b"code"), (".rodata", b"data"), (".comment", b"clang")])

    def test_sections(self):
        s = cp.elf_sections(self.a)
        self.assertEqual(sorted(s), sorted(["<null>", ".text", ".rodata", ".comment", ".shstrtab"]))

    def test_identical(self):
        prov = cp.parse_provenance(PROV)
        self.assertEqual(cp.identity_findings(prov, "29.0.14206865", self.a, self.a), [])

    def test_different_bytes_name_the_sections(self):
        b = elf([(".text", b"code"), (".rodata", b"DATA"), (".comment", b"gcc!!")])
        prov = cp.parse_provenance(PROV)
        out = cp.identity_findings(prov, "29.0.14206865", self.a, b)
        self.assertEqual(len(out), 1)
        self.assertIn(".rodata", out[0])
        self.assertIn(".comment", out[0])
        self.assertNotIn(".text", out[0])

    def test_ndk_mismatch_is_a_finding(self):
        prov = cp.parse_provenance(PROV)
        out = cp.identity_findings(prov, "30.0.16248370", self.a, self.a)
        self.assertEqual(len(out), 1)
        self.assertIn("30.0.16248370", out[0])

    def test_switch_turns_findings_into_errors(self):
        r = cp.Report(require_identical=True)
        r.identity("x")
        self.assertEqual((len(r.errors), len(r.warnings)), (1, 0))
        r = cp.Report(require_identical=False)
        r.identity("x")
        self.assertEqual((len(r.errors), len(r.warnings)), (0, 1))



HPP = """static const uint32_t spirv_bank[] =
{
\t0x07230203u, 0x00010300u, 0x12345678u, 0x9abcdef0u,
};

static const uint8_t reflection_bank[] =
{
\t0x01, 0x02,
};
\tlayout.unserialize(reflection_bank + 0, 2);
\tthis->x = device.request_program(spirv_bank + 0, 16, &layout);
"""
BANK = struct.pack("<4I", 0x07230203, 0x00010300, 0x12345678, 0x9abcdef0)


def fake_elf_info(path, _readelf):
    data = _read(path)
    return ({"size": str(len(data)), "sha256": hashlib.sha256(data).hexdigest(), "needed": "libc.so liblog.so",
             "load_align": "0x4000"}, ["pyrowave_get_api_version"])


class Main(unittest.TestCase):
    """main() on temporary folders: a fresh build and a checked-in prebuilt."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="check-prebuilt-")
        self.addCleanup(shutil.rmtree, self.dir)
        self.pre, self.fresh = os.path.join(self.dir, "pre"), os.path.join(self.dir, "fresh")
        self.lib = {abi: elf([(".text", abi.encode()), (".rodata", BANK)]) for abi in cp.ABIS}
        self.write(self.fresh, "src/pyrowave/pyrowave.h", b"header")
        self.write(self.fresh, "src/pyrowave/shaders/slangmosh.hpp", HPP.encode())
        self.write(self.pre, "include/pyrowave/pyrowave.h", b"header")
        for abi in cp.ABIS:
            self.write(self.fresh, f"{abi}/libpyrowave-shared.so", self.lib[abi])
            self.write(self.pre, f"{abi}/libpyrowave-shared.so", self.lib[abi])
        self.write(self.fresh, "PROVENANCE", self.provenance().encode())
        self.write(self.pre, "PROVENANCE", self.provenance().encode())

    def write(self, root, rel, data):
        path = os.path.join(root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)

    def provenance(self, libs=None):
        libs = libs or self.lib
        text = PROV.split("[arm64-v8a]")[0]
        for abi in cp.ABIS:
            text += f"[{abi}]\nsha256={hashlib.sha256(libs[abi]).hexdigest()}\n"
        return text

    def run_main(self, env=None, ndk="29.0.14206865"):
        args = ["check-prebuilt.py", self.pre, self.fresh, "readelf"] + (["--ndk", ndk] if ndk else [])
        with open(os.devnull, "w") as null:
            import contextlib
            with contextlib.redirect_stdout(null):
                return cp.main(args, elf_info=fake_elf_info, env=env or {})

    def test_matching_passes(self):
        self.assertEqual(self.run_main(), 0)

    def test_missing_provenance_fails_with_or_without_the_switch(self):
        os.remove(os.path.join(self.pre, "PROVENANCE"))
        self.assertEqual(self.run_main(), 1)
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "0"}), 1)

    def test_missing_library_fails(self):
        os.remove(os.path.join(self.pre, "x86_64", "libpyrowave-shared.so"))
        self.assertEqual(self.run_main(), 1)

    def test_switch(self):
        other = dict(self.lib, **{"arm64-v8a": elf([(".text", b"other"), (".rodata", BANK)])})
        self.write(self.pre, "arm64-v8a/libpyrowave-shared.so", other["arm64-v8a"])
        self.write(self.pre, "PROVENANCE", self.provenance(other).encode())
        self.assertEqual(self.run_main(), 1)
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "1"}), 1)
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "0"}), 0)
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "yes"}), 1)

    def test_ndk_mismatch(self):
        self.assertEqual(self.run_main(ndk="30.0.16248370"), 1)
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "0"}, ndk="30.0.16248370"), 0)

    def test_crlf_and_trailing_blanks_parse(self):
        text = "".join(line + "  \r\n" for line in self.provenance().splitlines())
        self.write(self.pre, "PROVENANCE", text.encode())
        self.assertEqual(self.run_main(), 0)

    def test_duplicate_key_fails(self):
        self.write(self.pre, "PROVENANCE", (self.provenance() + "[x86_64]\nsha256=00\n").encode())
        self.assertEqual(self.run_main(), 1)
        text = self.provenance().replace("granite ", "volk https://x 0\ngranite ", 1)
        self.write(self.pre, "PROVENANCE", text.encode())
        self.assertEqual(self.run_main(), 1)

    def test_reordered_patches_fail(self):
        text = self.provenance()
        a, b = "patch 0001-a.patch " + "1" * 64, "patch 0002-b.patch " + "2" * 64
        self.write(self.pre, "PROVENANCE", text.replace(a, "@").replace(b, a).replace("@", b).encode())
        self.assertEqual(self.run_main(), 1)

    def test_tampered_library_fails(self):
        self.write(self.pre, "arm64-v8a/libpyrowave-shared.so", elf([(".text", b"evil"), (".rodata", BANK)]))
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": "0"}), 1)

    def test_the_fault_hook_fails(self):
        # Both sides alike, as a build from a series that lists 0020 would leave them
        lib = dict(self.lib, x86_64=elf([(".text", b"x86_64"), (".rodata", BANK + b"PYROWAVE_PV_TEST_LOSE_DEVICE\0")]))
        for root in (self.pre, self.fresh):
            self.write(root, "x86_64/libpyrowave-shared.so", lib["x86_64"])
            self.write(root, "PROVENANCE", self.provenance(lib).encode())
        self.assertEqual(self.run_main(), 1)

    def test_bad_switch_value(self):
        self.assertEqual(self.run_main({"PYROWAVE_REQUIRE_IDENTICAL": ""}), 1)


if __name__ == "__main__":
    unittest.main()
