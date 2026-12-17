#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compile patch 0015's shaders into shaders/pv_shaders.hpp (SPIR-V plus Granite reflection).

    gen_shaders.py PYROWAVE_DIR [--check-bank SLANGMOSH_HPP] [--check-a0d2e71 SLANGMOSH_HPP]

PYROWAVE_DIR is a pyrowave tree with the patch applied (shaders/pv_idwt.frag and
shaders/pv_dequant_batched.comp). The client and the probe cannot run a shader compiler, and
slangmosh (Granite's generator for shaders/slangmosh.hpp) isn't available here, so this
compiles with the pipeline that reproduces slangmosh's output byte for byte:
`glslc -O --target-env=vulkan1.1`, then `spirv-opt --strip-debug`, then `spirv-val`.

  --check-bank       recompile the tree's own shaders/idwt.frag (3 variants) and
                     wavelet_dequant.comp (3 variants) and require the bytes in that slangmosh.hpp
                     (proves the pipeline). 186f0393's dequant (the probe's tree) reproduces too;
                     the client's tree's dequant was rebuilt by its own glslangValidator script,
                     so a mismatch there is reported, not fatal;
  --check-a0d2e71    require the F0 modules to equal upstream a0d2e71's idwt_fs blobs and their
                     reflection.

The reflection for each module is written out here (reflection.py) and checked against the
module's own descriptor bindings and specialisation constant IDs.
"""
import argparse
import os
import re
import struct
import subprocess
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reflection  # noqa: E402
import slangbank  # noqa: E402

FRAG_PUSH = 24     # idwt.frag's Registers: vec2, vec2, float, int
DEQUANT_PUSH = 8   # pv_dequant_batched.comp's Registers: uint num_blocks, uint groups_x

ENTRIES = [
    # name, source, stage, defines, set-0 resources, input_mask, output_mask, push size
    ("idwt_fs_edge_fix_0", "pv_idwt.frag", "frag", {"CHROMA_CONFIG": 0},
     {"separate_image": [0, 1], "fp": [0, 1], "sampler": [2]}, 1, 0x1, FRAG_PUSH),
    ("idwt_fs_edge_fix_1", "pv_idwt.frag", "frag", {"CHROMA_CONFIG": 1},
     {"separate_image": [0, 1, 3, 4, 5, 6], "fp": [0, 1, 3, 4, 5, 6], "sampler": [2]}, 1, 0x3, FRAG_PUSH),
    ("idwt_fs_edge_fix_2", "pv_idwt.frag", "frag", {"CHROMA_CONFIG": 2},
     {"separate_image": [0, 1, 3, 4], "fp": [0, 1, 3, 4], "sampler": [2]}, 1, 0x7, FRAG_PUSH),
    ("idwt_fs_fused_vertical_0", "pv_idwt.frag", "frag", {"CHROMA_CONFIG": 0, "FUSED_VERTICAL": 1},
     {"separate_image": [0, 1, 7, 8], "fp": [0, 1, 7, 8], "sampler": [2]}, 1, 0x3, FRAG_PUSH),
    ("idwt_fs_fused_vertical_1", "pv_idwt.frag", "frag", {"CHROMA_CONFIG": 1, "FUSED_VERTICAL": 1},
     {"separate_image": [0, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
      "fp": [0, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], "sampler": [2]}, 1, 0xf, FRAG_PUSH),
    ("dequant_batched_0", "pv_dequant_batched.comp", "comp", {"STORAGE_MODE": 0},
     {"storage_image": [0, 1, 2, 3, 4], "fp": [0, 1, 2, 3, 4], "storage_buffer": [5, 6, 7]}, 0, 0, DEQUANT_PUSH),
    ("dequant_batched_1", "pv_dequant_batched.comp", "comp", {"STORAGE_MODE": 1},
     {"storage_image": [0, 1, 2, 3, 4], "fp": [0, 1, 2, 3, 4], "storage_buffer": [5, 6],
      "sampled_texel_buffer": [7, 8, 9]}, 0, 0, DEQUANT_PUSH),
    ("dequant_batched_2", "pv_dequant_batched.comp", "comp", {"STORAGE_MODE": 2},
     {"storage_image": [0, 1, 2, 3, 4], "fp": [0, 1, 2, 3, 4], "storage_buffer": [5, 6],
      "separate_image": [7, 8, 9]}, 0, 0, DEQUANT_PUSH),
]

GROUPS = [("idwt_fs_edge_fix", 3), ("idwt_fs_fused_vertical", 2), ("dequant_batched", 3)]


def run(cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True)


def compile_module(shaders, src, stage, defines, workdir, tag):
    raw = os.path.join(workdir, tag + ".raw.spv")
    out = os.path.join(workdir, tag + ".spv")
    cmd = ["glslc", "-O", "--target-env=vulkan1.1", f"-fshader-stage={stage}", f"-I{shaders}"]
    cmd += [f"-D{k}={v}" for k, v in defines.items()]
    run(cmd + [os.path.join(shaders, src), "-o", raw])
    run(["spirv-opt", "--strip-debug", raw, "-o", out])
    run(["spirv-val", "--target-env", "vulkan1.1", out])
    data = open(out, "rb").read()
    os.remove(raw)
    os.remove(out)
    return data


def module_interface(spv, workdir, tag):
    """(set, binding) pairs and specialisation constant IDs the module declares."""
    path = os.path.join(workdir, tag + ".spv")
    open(path, "wb").write(spv)
    dis = run(["spirv-dis", "--raw-id", path]).stdout
    os.remove(path)
    sets, bindings = {}, {}
    for m in re.finditer(r"OpDecorate %(\d+) DescriptorSet (\d+)", dis):
        sets[m[1]] = int(m[2])
    for m in re.finditer(r"OpDecorate %(\d+) Binding (\d+)", dis):
        bindings[m[1]] = int(m[2])
    pairs = {(sets[i], b) for i, b in bindings.items()}
    spec = {int(m[1]) for m in re.finditer(r"OpDecorate %\d+ SpecId (\d+)", dis)}
    return pairs, spec


def tool_versions():
    v = []
    for tool in ("glslc", "spirv-opt"):
        r = run([tool, "--version"])
        first = [l.strip() for l in (r.stdout + r.stderr).splitlines() if l.strip()]
        v.append(f"{tool}: " + " / ".join(first[:2]))
    return v


def words_text(data, indent="\t"):
    words = struct.unpack(f"<{len(data) // 4}I", data)
    lines = []
    for i in range(0, len(words), 8):
        lines.append(indent + ", ".join(f"0x{w:08x}" for w in words[i:i + 8]) + ",")
    return "\n".join(lines)


def bytes_text(data, indent="\t"):
    lines = []
    for i in range(0, len(data), 16):
        lines.append(indent + ", ".join(f"0x{b:02x}" for b in data[i:i + 16]) + ",")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("pyrowave_dir")
    ap.add_argument("--check-bank")
    ap.add_argument("--check-a0d2e71")
    ap.add_argument("--workdir", default=None, help="scratch folder (default: PYROWAVE_DIR/.pvgen)")
    a = ap.parse_args()
    shaders = os.path.join(a.pyrowave_dir, "shaders")
    workdir = a.workdir or os.path.join(a.pyrowave_dir, ".pvgen")
    os.makedirs(workdir, exist_ok=True)

    if a.check_bank:
        bank = slangbank.parse(open(a.check_bank).read())
        for i in range(3):
            got = compile_module(shaders, "idwt.frag", "frag", {"CHROMA_CONFIG": i}, workdir, f"chk_fs{i}")
            want = slangbank.blob(bank[f"idwt_fs[{i}]"][0][0])
            if got != want:
                sys.exit(f"pipeline check: idwt_fs[{i}] differs from {a.check_bank}")
            print(f"pipeline check: idwt_fs[{i}] reproduces the bank byte for byte")
        for i in range(3):
            got = compile_module(shaders, "wavelet_dequant.comp", "comp", {"STORAGE_MODE": i}, workdir, f"chk_dq{i}")
            want = slangbank.blob(bank[f"wavelet_dequant[{i}]"][0][0])
            print(f"pipeline check: wavelet_dequant[{i}] "
                  + ("reproduces the bank" if got == want else "differs (expected for the client's tree: its dequant was rebuilt with glslangValidator)"))

    modules = {}
    for name, src, stage, defines, set0, in_mask, out_mask, push in ENTRIES:
        spv = compile_module(shaders, src, stage, defines, workdir, name)
        pairs, spec = module_interface(spv, workdir, name)
        want = {(0, b) for kind, bs in set0.items() if kind != "fp" for b in bs}
        if pairs != want:
            sys.exit(f"{name}: module bindings {sorted(pairs)} != described {sorted(want)}")
        spec_mask = sum(1 << s for s in spec)
        refl = reflection.make(set0, in_mask, out_mask, push, spec_mask)
        modules[name] = (spv, refl)
        print(f"{name}: {len(spv)} bytes, bindings {sorted(b for _, b in pairs)}, spec ids {sorted(spec)}")

    if a.check_a0d2e71:
        bank = slangbank.parse(open(a.check_a0d2e71).read())
        for i in range(3):
            words, refl = bank[f"idwt_fs[{i}]"][0]
            spv, myrefl = modules[f"idwt_fs_edge_fix_{i}"]
            if spv != slangbank.blob(words) or myrefl != refl:
                sys.exit(f"idwt_fs_edge_fix_{i} is not upstream a0d2e71's idwt_fs[{i}]")
            print(f"idwt_fs_edge_fix_{i} == upstream a0d2e71 idwt_fs[{i}] (SPIR-V and reflection)")

    out = []
    out.append("// Generated by Pyrovision's client/pyrowave-decoder/gen_shaders.py for patch 0015. Do not edit;")
    out.append("// change shaders/pv_idwt.frag or shaders/pv_dequant_batched.comp and regenerate.")
    for v in tool_versions():
        out.append("// " + v)
    out.append("// Pipeline: glslc -O --target-env=vulkan1.1, spirv-opt --strip-debug, spirv-val (it reproduces")
    out.append("// slangmosh's idwt_fs modules byte for byte). idwt_fs_edge_fix_* are upstream a0d2e71's idwt_fs.")
    out.append("#pragma once")
    out.append("#include <stdint.h>")
    out.append("")
    out.append("namespace PyroWave")
    out.append("{")
    out.append("namespace PvShaders")
    out.append("{")
    out.append("struct Module")
    out.append("{")
    out.append("\tconst uint32_t *code;")
    out.append("\tuint32_t size;")
    out.append("\tconst uint8_t *reflection; // Granite ResourceLayout v7, serialized")
    out.append("};")
    out.append(f"static constexpr uint32_t ReflectionSize = {reflection.SIZE};")
    out.append("")
    for name, (spv, refl) in modules.items():
        out.append(f"static const uint32_t {name}_spirv[] =")
        out.append("{")
        out.append(words_text(spv))
        out.append("};")
        out.append(f"static const uint8_t {name}_reflection[] =")
        out.append("{")
        out.append(bytes_text(refl))
        out.append("};")
        out.append("")
    for group, n in GROUPS:
        out.append(f"static const Module {group}[{n}] =")
        out.append("{")
        for i in range(n):
            nm = f"{group}_{i}"
            out.append(f"\t{{ {nm}_spirv, uint32_t(sizeof({nm}_spirv)), {nm}_reflection }},")
        out.append("};")
    out.append("}")
    out.append("}")
    out.append("")
    path = os.path.join(shaders, "pv_shaders.hpp")
    open(path, "w").write("\n".join(out))
    try:
        os.rmdir(workdir)
    except OSError:
        pass
    print("wrote", path)


if __name__ == "__main__":
    main()
