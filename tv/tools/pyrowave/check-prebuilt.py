#!/usr/bin/env python3
"""Compare the checked-in PyroWave libraries with a fresh tv/tools/build-pyrowave.sh build.

    check-prebuilt.py PREBUILT_DIR FRESH_OUT READELF [--ndk VERSION]

PREBUILT_DIR: tv/app/src/main/jni/pyrowave-renderer/prebuilt (<abi>/libpyrowave-shared.so,
include/pyrowave/pyrowave.h, PROVENANCE). FRESH_OUT: build-pyrowave.sh --out (its PROVENANCE,
<abi>/, src/). --ndk: the NDK tv/app/build.gradle names; by default asked from
build-pyrowave.sh --print-ndk (the one parser of build.gradle).

Errors, always:
- PREBUILT_DIR's PROVENANCE missing or unparseable (a duplicate key, a malformed line), and
  likewise the fresh build's;
- its source records differ from the fresh build's (every source commit, the patch list with
  each sha256 in order, the slangmosh.hpp, SPIR-V bank and pyrowave.h hashes, the API
  version), so a patch or pin changed without rebuilding the libraries fails;
- either PROVENANCE records extra compiler flags (PYROWAVE_EXTRA_CFLAGS);
- an ABI's library missing on either side; a library's sha256 not the one PROVENANCE records;
  exported symbols other than the fresh build's; NEEDED beyond libc, libm, libdl and liblog; a
  LOAD segment aligned below 16 KB; the fresh build's SPIR-V bank not embedded; the header the
  app compiles against not the source tree's pyrowave.h; a C API other than 0.6.x;
- PYROWAVE_REQUIRE_IDENTICAL set to anything but 0 or 1.

Byte identity: PROVENANCE names the NDK build.gradle names, and each library equals the fresh
build byte for byte (a difference lists the ELF sections that differ). Errors when
PYROWAVE_REQUIRE_IDENTICAL is 1 or unset (the default), warnings when it is 0.

Exit 0 when there is no error, 1 otherwise, 2 for a usage error. Tests: test_check_prebuilt.py
(run by tv/tools/test-pyrowave-native.sh).
"""
import hashlib
import importlib.util
import os
import re
import struct
import subprocess
import sys

ABIS = ("arm64-v8a", "x86_64")
ALLOWED_NEEDED = {"libc.so", "libm.so", "libdl.so", "liblog.so"}
SOURCE_KEYS = ("pyrowave", "pyrowave-shaders-idwt_fs", "pyrowave-shaders-wavelet_dequant", "granite", "volk",
               "vulkan-headers", "slangmosh.hpp", "spirv_bank", "api_version", "pyrowave.h")

here = os.path.dirname(os.path.abspath(__file__))


def _read(path):
    with open(path, "rb") as f:
        return f.read()

spec = importlib.util.spec_from_file_location("pyrowave_bank", os.path.join(here, "pyrowave_bank.py"))
bank = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bank)


class ProvenanceError(Exception):
    pass


def parse_provenance(text):
    """{'': {key: value}, '<abi>': {key: value}, 'patches': [(name, sha256), ...] in order}.
    CRLF line ends and trailing blanks are ignored; a duplicate key or section, or a line with
    no value, raises ProvenanceError."""
    out, sect = {"": {}, "patches": []}, ""
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.rstrip()
        if not line or line.startswith("#"):
            continue
        m = re.match(r"^\[(.+)\]$", line)
        if m:
            sect = m.group(1)
            if sect in out:
                raise ProvenanceError(f"line {n}: section [{sect}] twice")
            out[sect] = {}
            continue
        first = line.split(" ", 1)[0]
        k, _, v = line.partition("=") if "=" in first else line.partition(" ")
        if not k or not v.strip():
            raise ProvenanceError(f"line {n}: no value: {line!r}")
        if sect == "" and k == "patch":
            name, _, digest = v.partition(" ")
            if not re.fullmatch(r"[0-9a-f]{64}", digest):
                raise ProvenanceError(f"line {n}: a patch line needs a name and a sha256: {line!r}")
            if any(name == p for p, _ in out["patches"]):
                raise ProvenanceError(f"line {n}: patch {name} twice")
            out["patches"].append((name, digest))
        else:
            if k in out[sect]:
                raise ProvenanceError(f"line {n}: {k} twice in [{sect or 'top'}]")
            out[sect][k] = v
    return out


def compare_sources(pre, fresh):
    """Problems (strings) where the checked-in PROVENANCE's source records differ from the fresh
    build's. Both are parse_provenance() results."""
    problems = []
    for name, prov in (("checked-in", pre), ("fresh build", fresh)):
        if "extra_cflags" in prov[""]:
            problems.append(f"PROVENANCE: {name} has extra compiler flags: {prov['']['extra_cflags']}")
    for k in SOURCE_KEYS:
        a, b = pre[""].get(k), fresh[""].get(k)
        if a != b:
            problems.append(f"PROVENANCE {k}: checked-in {a!r}, fresh build {b!r}")
    if pre["patches"] != fresh["patches"]:
        problems.append(f"PROVENANCE patches: checked-in {pre['patches']}, fresh build {fresh['patches']} "
                        "(a patch changed: rebuild the libraries and replace them)")
    return problems


def elf_sections(data):
    """{name: sha256} of an ELF64 little-endian file's sections with file content."""
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        raise ValueError("not a 64-bit little-endian ELF file")
    shoff, = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    heads = [struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize) for i in range(shnum)]
    stroff, strsize = heads[shstrndx][4], heads[shstrndx][5]
    strtab = data[stroff:stroff + strsize]
    out = {}
    for name_off, typ, _flags, _addr, off, size, *_ in heads:
        name = strtab[name_off:strtab.index(b"\0", name_off)].decode() or "<null>"
        body = b"" if typ == 8 else data[off:off + size]
        out[name] = hashlib.sha256(body).hexdigest()
    return out


def differing_sections(a, b):
    sa, sb = elf_sections(a), elf_sections(b)
    return sorted(n for n in set(sa) | set(sb) if sa.get(n) != sb.get(n))


def gradle_ndk():
    """The NDK tv/app/build.gradle names, from build-pyrowave.sh --print-ndk."""
    script = os.path.join(os.path.dirname(here), "build-pyrowave.sh")
    r = subprocess.run(["bash", script, "--print-ndk"], capture_output=True, text=True)
    if r.returncode != 0 or not re.fullmatch(r"[\d.]+", r.stdout.strip()):
        raise ProvenanceError(f"build-pyrowave.sh --print-ndk failed: {r.stderr.strip() or r.stdout.strip()}")
    return r.stdout.strip()


def require_identical_from_env(env):
    """True (the default when unset) or False; ValueError for any other value."""
    v = env.get("PYROWAVE_REQUIRE_IDENTICAL")
    if v is None or v == "1":
        return True
    if v == "0":
        return False
    raise ValueError(f"PYROWAVE_REQUIRE_IDENTICAL must be 0 or 1, not {v!r}")


def identity_findings(pre_prov, gradle_ndk_version, pre_bytes, fresh_bytes):
    """Byte-identity findings for one ABI: [] when the bytes are the same and the NDK matches."""
    out = []
    pre_ndk = pre_prov[""].get("ndk")
    if pre_ndk != gradle_ndk_version:
        out.append(f"the checked-in library was built with NDK {pre_ndk}, tv/app/build.gradle names "
                   f"{gradle_ndk_version}: rebuild it (build-pyrowave.sh) and replace it")
    elif pre_bytes != fresh_bytes:
        out.append("not byte-identical to the fresh build; sections that differ: "
                   + ", ".join(differing_sections(pre_bytes, fresh_bytes)))
    return out


class Report:
    def __init__(self, require_identical):
        self.errors, self.warnings, self.require_identical = [], [], require_identical

    def err(self, msg):
        self.errors.append(msg)
        print(f"::error::{msg}")

    def warn(self, msg):
        self.warnings.append(msg)
        print(f"::warning::{msg}")

    def identity(self, msg):
        if self.require_identical:
            self.err(msg)
        else:
            self.warn(msg + " (an error with PYROWAVE_REQUIRE_IDENTICAL=1)")


def bank_of(hpp):
    words, _, _ = bank.parse(open(hpp).read())
    return bank.bank_bytes(words)


def read_provenance(path, rep, what):
    try:
        with open(path, encoding="utf-8") as f:
            return parse_provenance(f.read())
    except (OSError, UnicodeDecodeError, ProvenanceError) as e:
        rep.err(f"{what} PROVENANCE ({path}): {e}")
        return None


def main(argv, elf_info=None, env=None):
    elf_info = elf_info or bank.elf_info
    env = os.environ if env is None else env
    args = list(argv[1:])
    ndk = None
    if "--ndk" in args:
        i = args.index("--ndk")
        if i + 1 >= len(args):
            print(__doc__)
            return 2
        ndk = args[i + 1]
        del args[i:i + 2]
    if len(args) != 3:
        print(__doc__)
        return 2
    pre, fresh, readelf = args
    try:
        require = require_identical_from_env(env)
    except ValueError as e:
        print(f"::error::{e}")
        return 1
    rep = Report(require)
    print(f"check-prebuilt: byte identity and the NDK are {'required' if rep.require_identical else 'warnings'} "
          f"(PYROWAVE_REQUIRE_IDENTICAL={env.get('PYROWAVE_REQUIRE_IDENTICAL', 'unset, so 1')})")
    if ndk is None:
        try:
            ndk = gradle_ndk()
        except ProvenanceError as e:
            rep.err(str(e))
    fp = read_provenance(os.path.join(fresh, "PROVENANCE"), rep, "the fresh build's")
    pp = read_provenance(os.path.join(pre, "PROVENANCE"), rep, "the checked-in")

    hdr = os.path.join(pre, "include", "pyrowave", "pyrowave.h")
    try:
        if _read(hdr) != _read(os.path.join(fresh, "src", "pyrowave", "pyrowave.h")):
            rep.err(f"{hdr} differs from the built source's pyrowave.h")
    except OSError as e:
        rep.err(f"pyrowave.h: {e}")
    if fp is not None and not fp[""].get("api_version", "").startswith("0.6."):
        rep.err(f"the fresh build's C API is {fp[''].get('api_version')!r}; the TV renderer needs 0.6.x")
    if pp is not None and fp is not None:
        for problem in compare_sources(pp, fp):
            rep.err(problem)

    try:
        fresh_bank = bank_of(os.path.join(fresh, "src", "pyrowave", "shaders", "slangmosh.hpp"))
    except (OSError, bank.BankError) as e:
        rep.err(f"the fresh build's slangmosh.hpp: {e}")
        fresh_bank = None

    for abi in ABIS:
        p = os.path.join(pre, abi, "libpyrowave-shared.so")
        f = os.path.join(fresh, abi, "libpyrowave-shared.so")
        if not os.path.isfile(p) or not os.path.isfile(f):
            rep.err(f"{abi}: missing {p if not os.path.isfile(p) else f}")
            continue
        pi, ps = elf_info(p, readelf)
        fi, fs = elf_info(f, readelf)
        print(f"{abi}: checked-in {pi['size']} bytes {pi['sha256']}, fresh {fi['size']} bytes {fi['sha256']}")
        if ps != fs:
            rep.err(f"{abi}: exported symbols differ: only checked-in {sorted(set(ps) - set(fs))}, "
                    f"only fresh {sorted(set(fs) - set(ps))}")
        for name, info in (("checked-in", pi), ("fresh", fi)):
            extra = set(info["needed"].split()) - ALLOWED_NEEDED
            if extra:
                rep.err(f"{abi}: the {name} library needs {sorted(extra)} beyond libc, libm, libdl, liblog")
            for a in info["load_align"].split():
                if int(a, 16) < 0x4000:
                    rep.err(f"{abi}: the {name} library has a LOAD segment aligned to {a}, below 16 KB")
        pdata, fdata = _read(p), _read(f)
        for name, data in (("checked-in", pdata), ("fresh", fdata)):
            if b"PYROWAVE_PV_TEST_" in data:
                rep.err(f"{abi}: the {name} library has the test fault hook, patch 0020 (an environment variable arms it)")
        if pp is None:
            continue
        if pp.get(abi, {}).get("sha256") != pi["sha256"]:
            rep.err(f"{abi}: PROVENANCE records sha256 {pp.get(abi, {}).get('sha256')}, the checked-in library is "
                    f"{pi['sha256']}")
        if fresh_bank is None or pdata.count(fresh_bank) != 1:
            rep.err(f"{abi}: the checked-in library does not embed the fresh build's SPIR-V bank")
        findings = identity_findings(pp, ndk, pdata, fdata)
        for msg in findings:
            rep.identity(f"{abi}: {msg}")
        print(f"BYTE IDENTITY {abi}: {'identical' if pdata == fdata else 'DIFFERENT'}")
    print(f"check-prebuilt: {len(rep.errors)} error(s), {len(rep.warnings)} warning(s)")
    return 1 if rep.errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
