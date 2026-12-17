# SPDX-License-Identifier: GPL-3.0-only
"""Granite's serialised Vulkan::ResourceLayout (version 7), as slangmosh writes it.

Layout (little endian): uint16 magic 'G','R','A',7; then ResourceLayout: 4 descriptor sets of
12 uint32 masks + 32 uint8 per-binding meta (array_size:7, requires_descriptor_size:1), then
input_mask, output_mask, push_constant_size, spec_constant_mask, bindless_set_mask. 348 bytes.
"""
import struct

MASKS = ("sampled_image", "storage_image", "uniform_buffer", "storage_buffer", "rtas",
         "sampled_texel_buffer", "storage_texel_buffer", "input_attachment", "sampler",
         "separate_image", "fp", "immutable_sampler")
TAIL = ("input_mask", "output_mask", "push_constant_size", "spec_constant_mask", "bindless_set_mask")
MAGIC = struct.pack("<4H", ord("G"), ord("R"), ord("A"), 7)
SIZE = 348


def decode(blob):
    assert len(blob) == SIZE and blob[:8] == MAGIC, "not a v7 ResourceLayout"
    out = {"sets": []}
    pos = 8
    for _ in range(4):
        masks = struct.unpack_from("<12I", blob, pos)
        meta = list(blob[pos + 48:pos + 80])
        out["sets"].append({**dict(zip(MASKS, masks)), "meta": meta})
        pos += 80
    out.update(dict(zip(TAIL, struct.unpack_from("<5I", blob, pos))))
    return out


def encode(layout):
    b = bytearray(MAGIC)
    for s in layout["sets"]:
        b += struct.pack("<12I", *(s.get(k, 0) for k in MASKS))
        b += bytes(s.get("meta", [0] * 32))
    b += struct.pack("<5I", *(layout.get(k, 0) for k in TAIL))
    assert len(b) == SIZE
    return bytes(b)


def make(set0, input_mask=0, output_mask=0, push_constant_size=0, spec_constant_mask=0):
    """A layout on descriptor set 0 only. set0 maps mask names to binding lists; each binding
    gets array size 1, as Granite's reflection gives a non-array resource."""
    s = {k: 0 for k in MASKS}
    meta = [0] * 32
    for kind, bindings in set0.items():
        for b in bindings:
            s[kind] |= 1 << b
            if kind != "fp":
                meta[b] = 1
    s["meta"] = meta
    empty = {**{k: 0 for k in MASKS}, "meta": [0] * 32}
    return encode({"sets": [s, empty, dict(empty), dict(empty)], "input_mask": input_mask,
                   "output_mask": output_mask, "push_constant_size": push_constant_size,
                   "spec_constant_mask": spec_constant_mask})
