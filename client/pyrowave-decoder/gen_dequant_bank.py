#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Rebuild the three wavelet_dequant modules in a vendored tree's shaders/slangmosh.hpp
(patch 0021 for the client fork, tools/win-probe/patches/0002 for the probe).

    gen_dequant_bank.py PYROWAVE_DIR [--check-source] [--donor SLANGMOSH_HPP] [--workdir DIR]

PYROWAVE_DIR is a vendored pyrowave/pyrowave. In both trees the dequant modules are the last
three of the bank; this replaces them with the tree's shaders/wavelet_dequant.comp compiled
the way that tree's modules were built, rewrites their offsets, and keeps everything else
(every other module word for word, every reflection blob) unchanged. The tree is told apart
by its source:

- The client fork's (Nonary/moonlight-qt: 186f0393 plus the fork's patches; its patch 0006,
  "RADV coalesced dequant stores", put a CoalescedStores specialisation constant into the
  shader): the fork rebuilt these modules with its scripts/regenerate-pyrowave-dequant.py,
  glslangValidator -V --target-env vulkan1.1 -Os -g0. Here: glslangValidator -V -g0, then
  -Os's pass list as SPIRV-Tools v2026.4 has it minus --eliminate-dead-members (a pass newer
  than the fork's compiler: it drops the push block's unused `resolution` member). With that
  list the fork's unchanged source compiles to the fork's shipped modules exactly apart from
  the numbering of result IDs: equal byte for byte after `spirv-opt --canonicalize-ids`.
- Upstream's (the probe's Vibepollo copy: 186f0393 plus Vibepollo's patches, none touching
  the dequant): slangmosh's pipeline as gen_shaders.py reproduces it, glslc -O
  --target-env=vulkan1.1 then spirv-opt --strip-debug: byte for byte upstream's modules.

  --check-source  only check, write nothing: the tree's current source, compiled here, must give
                  the tree's current modules (fork: after canonical ID renumbering; upstream:
                  byte for byte). Run it on a pristine tree, before the fix.
  --donor HPP     after compiling, require the modules to equal HPP's wavelet_dequant[0..2]
                  byte for byte (upstream tree only: a32b05e's slangmosh.hpp)

Without --check-source, writes PYROWAVE_DIR/shaders/slangmosh.hpp in place. Compiles in --workdir
(default: a temporary folder under $TMPDIR, removed afterwards), never inside the tree. The fork's
byte-for-byte reproduction was established with glslang 16.6.0 and SPIRV-Tools v2026.4; other
versions may fail --check-source.
"""
import argparse
import os
import re
import struct
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_shaders  # noqa: E402
import slangbank  # noqa: E402

# spirv-opt -Os of SPIRV-Tools v2026.4 (spirv-opt -Os --print-all lists it), without
# --eliminate-dead-members. glslangValidator -Os runs the same list.
FORK_PASSES = [
    "--wrap-opkill", "--eliminate-dead-branches", "--merge-return", "--inline-entry-points-exhaustive",
    "--eliminate-dead-functions", "--private-to-local", "--scalar-replacement=100", "--ssa-rewrite",
    "--ccp", "--loop-unroll", "--eliminate-dead-branches", "--simplify-instructions",
    "--scalar-replacement=100", "--eliminate-local-single-store", "--if-conversion",
    "--simplify-instructions", "--eliminate-dead-code-aggressive", "--eliminate-dead-branches",
    "--merge-blocks", "--convert-local-access-chains", "--eliminate-local-single-block",
    "--eliminate-dead-code-aggressive", "--copy-propagate-arrays", "--vector-dce",
    "--eliminate-dead-inserts", "--eliminate-local-single-store", "--merge-blocks", "--ssa-rewrite",
    "--redundancy-elimination", "--simplify-instructions", "--eliminate-dead-code-aggressive",
    "--cfg-cleanup",
]

BANK_RE = re.compile(r"static const uint32_t spirv_bank\[\] =\s*\{(.*?)\n\};", re.S)
REFL_RE = re.compile(r"static const uint8_t reflection_bank\[\] =\s*\{(.*?)\n\};", re.S)
ANY_ENTRY_RE = re.compile(r"this->(\w+(?:\[\d+\])?) = device\.request_(?:program|shader)\(spirv_bank \+ (\d+), (\d+)")
ENTRY_RE = re.compile(r"layout\.unserialize\(reflection_bank \+ (\d+), (\d+)\);\s*"
                      r"this->wavelet_dequant\[(\d+)\] = device\.request_program\(spirv_bank \+ (\d+), (\d+), &layout\);")


def run(cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True)


def compile_fork(shaders, variant, workdir):
    raw = os.path.join(workdir, f"fork_dq{variant}.raw.spv")
    out = os.path.join(workdir, f"fork_dq{variant}.spv")
    run(["glslangValidator", "-V", "--target-env", "vulkan1.1", "-g0", f"-DSTORAGE_MODE={variant}",
         f"-I{shaders}", os.path.join(shaders, "wavelet_dequant.comp"), "-o", raw])
    run(["spirv-opt"] + FORK_PASSES + [raw, "-o", out])
    run(["spirv-val", "--target-env", "vulkan1.1", out])
    data = open(out, "rb").read()
    os.remove(raw)
    os.remove(out)
    return data


def compile_upstream(shaders, variant, workdir):
    return gen_shaders.compile_module(shaders, "wavelet_dequant.comp", "comp", {"STORAGE_MODE": variant},
                                      workdir, f"up_dq{variant}")


def canonical(data, workdir, tag):
    src = os.path.join(workdir, tag + ".spv")
    dst = os.path.join(workdir, tag + ".canon.spv")
    open(src, "wb").write(data)
    run(["spirv-opt", "--canonicalize-ids", src, "-o", dst])
    out = open(dst, "rb").read()
    os.remove(src)
    os.remove(dst)
    return out


def parse(text):
    bank = BANK_RE.search(text)
    if not bank or not REFL_RE.search(text):
        sys.exit("unrecognised slangmosh bank format")
    words = [int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]+)", bank[1])]
    entries = list(ENTRY_RE.finditer(text))
    if [int(m[3]) for m in entries] != [0, 1, 2]:
        sys.exit("expected the three wavelet_dequant variants")
    start = end = int(entries[0][4])
    for m in entries:
        if int(m[4]) != end:
            sys.exit("the dequant modules are not contiguous")
        end += int(m[5]) // 4
    if end != len(words):
        sys.exit("the dequant modules are no longer the end of the bank")
    for m in ANY_ENTRY_RE.finditer(text):
        if m[1].startswith("wavelet_dequant["):
            continue
        if int(m[2]) >= start or int(m[2]) + int(m[3]) // 4 > start:
            sys.exit(f"{m[1]}'s module reaches into the dequant modules (word {m[2]}, {m[3]} bytes; "
                     f"they start at word {start}): this generator can't rewrite that bank")
    return bank, words, entries, start


FORK_VERSIONS = "glslang 16.6.0 (glslangValidator) and SPIRV-Tools v2026.4 (spirv-opt)"


def need_tools(fork):
    tools = (["glslangValidator"] if fork else ["glslc"]) + ["spirv-opt", "spirv-val"]
    missing = [t for t in tools if not shutil.which(t)]
    if missing:
        sys.exit(f"missing on PATH: {', '.join(missing)} (the {'fork' if fork else 'upstream'} tree needs "
                 + ", ".join(tools) + (f"; its byte-for-byte reproduction was made with {FORK_VERSIONS})" if fork else ")"))


def tool_versions(fork):
    out = []
    for tool in (("glslangValidator",) if fork else ("glslc",)) + ("spirv-opt",):
        r = run([tool, "--version"])
        out.append(f"{tool}: " + [l.strip() for l in (r.stdout + r.stderr).splitlines() if l.strip()][0])
    return "; ".join(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("pyrowave_dir")
    ap.add_argument("--check-source", action="store_true")
    ap.add_argument("--donor")
    ap.add_argument("--workdir", default=None, help="scratch folder (default: a temporary one under $TMPDIR)")
    a = ap.parse_args()
    if a.workdir:
        os.makedirs(a.workdir, exist_ok=True)
        generate(a, a.workdir)
    else:
        with tempfile.TemporaryDirectory(prefix="gen_dequant_bank.") as workdir:
            generate(a, workdir)


def generate(a, workdir):
    shaders = os.path.join(a.pyrowave_dir, "shaders")
    header = os.path.join(shaders, "slangmosh.hpp")
    raw = open(header, "rb").read()
    if b"\r\n" in raw:
        sys.exit("slangmosh.hpp has CRLF line ends; this writer keeps LF only")
    text = raw.decode()
    fork = "CoalescedStores" in open(os.path.join(shaders, "wavelet_dequant.comp")).read()
    tree = "fork" if fork else "upstream"
    if fork and a.donor:
        sys.exit("--donor is for the upstream tree: the fork's shader differs from upstream's")
    bank, words, entries, start = parse(text)
    need_tools(fork)

    build = compile_fork if fork else compile_upstream
    try:
        modules = [build(shaders, v, workdir) for v in range(3)]
    except subprocess.CalledProcessError as e:
        sys.exit(f"{tree} tree: {e.cmd[0]} failed:\n{(e.stderr or e.stdout or '').strip()}")
    if a.check_source:
        for v, m in enumerate(entries):
            off, size = int(m[4]), int(m[5])
            old = struct.pack(f"<{size // 4}I", *words[off:off + size // 4])
            same = (canonical(old, workdir, f"old{v}") == canonical(modules[v], workdir, f"new{v}")
                    if fork else old == modules[v])
            if not same:
                sys.exit(f"{tree} tree: wavelet_dequant[{v}]: this source and compiler don't reproduce the tree's module"
                         + (f" (made with {FORK_VERSIONS}; here: {tool_versions(fork)})" if fork else ""))
            print(f"source check ({tree} tree): wavelet_dequant[{v}] reproduces the tree's module "
                  + ("(byte for byte after canonical ID renumbering)" if fork else "byte for byte"))
        return
    if a.donor:
        donor = slangbank.parse(open(a.donor).read())
        for v in range(3):
            if modules[v] != slangbank.blob(donor[f"wavelet_dequant[{v}]"][0][0]):
                sys.exit(f"wavelet_dequant[{v}] differs from {a.donor}'s")
            print(f"donor check: wavelet_dequant[{v}] == {os.path.basename(a.donor)}'s byte for byte")

    new_words = words[:start]
    calls = []
    for v, m in enumerate(entries):
        offset = len(new_words)
        new_words.extend(struct.unpack(f"<{len(modules[v]) // 4}I", modules[v]))
        calls.append((m.start(), m.end(),
                      f"layout.unserialize(reflection_bank + {m[1]}, {m[2]});\n"
                      f"\tthis->wavelet_dequant[{v}] = device.request_program(spirv_bank + {offset}, {len(modules[v])}, &layout);"))
        print(f"wavelet_dequant[{v}]: {len(modules[v])} bytes at word {offset}")
    rows = "\n" + "\n".join("\t" + ", ".join(f"0x{x:08x}u" for x in new_words[i:i + 8]) + ","
                            for i in range(0, len(new_words), 8))
    edits = calls + [(bank.start(1), bank.end(1), rows)]
    for begin, end, repl in sorted(edits, reverse=True):
        text = text[:begin] + repl + text[end:]
    # Everything before the dequant modules, and the reflection bank, are unchanged.
    _, check_words, _, check_start = parse(text)
    if check_start != start or check_words[:start] != words[:start]:
        sys.exit("internal error: the bank before the dequant modules changed")
    if REFL_RE.search(text)[0] != REFL_RE.search(raw.decode())[0]:
        sys.exit("internal error: the reflection bank changed")
    open(header, "w", newline="").write(text)
    print(f"wrote {header} ({tree} tree; {tool_versions(fork)})")


if __name__ == "__main__":
    main()
