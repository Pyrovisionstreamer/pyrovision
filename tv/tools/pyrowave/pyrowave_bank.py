#!/usr/bin/env python3
"""The SPIR-V bank of PyroWave's generated shaders/slangmosh.hpp, for tv/tools/build-pyrowave.sh.

    pyrowave_bank.py list HPP
        one line per loader entry: name, condition, SPIR-V bytes and sha256, reflection sha256
    pyrowave_bank.py splice BASE OUT [--take PREFIX DONOR PARENT]... [--report FILE]
        BASE with the SPIR-V modules of every entry named PREFIX (or PREFIX[i]) replaced by the
        same entry's modules in DONOR. PARENT is DONOR's parent commit's header: each replaced
        module must be the same in BASE and PARENT (so the donor commit changed only that
        shader), each reflection blob the same in BASE and DONOR, and every other module of
        OUT must equal BASE's. The bank keeps upstream's layout: one copy of each module in
        the order of BASE, offsets rewritten, 8 words per line.
    pyrowave_bank.py bank-sha256 HPP
        sha256 of the header's SPIR-V bank as it is laid out in a binary (little-endian words)
    pyrowave_bank.py find-bank SO HPP...
        which header's bank the library embeds, byte for byte (exit 1 if none)
    pyrowave_bank.py elf-info SO READELF
        size, sha256, NEEDED, SONAME, the defined exported symbols and their sha256, the LOAD
        alignments, as KEY=VALUE lines (READELF: llvm-readelf, from the NDK or the system)

No dependencies beyond Python 3.8. Run it with python3 -I.
"""
import hashlib
import re
import struct
import subprocess
import sys

BANK_RE = re.compile(r"(static const uint32_t spirv_bank\[\] =\n\{\n)(.*?)(\n\};\n)", re.S)
REFL_RE = re.compile(r"static const uint8_t reflection_bank\[\] =\s*\{(.*?)\n\};", re.S)
ENTRY_RE = re.compile(r"layout\.unserialize\(reflection_bank \+ (\d+), (\d+)\);\s*"
                      r"this->(\w+)(?:\[(\d+)\])? = device\.request_(program|shader)\(spirv_bank \+ (\d+), (\d+), &layout\);")
COND_RE = re.compile(r'if \(resolver\("(\w+)", "(\w+)"\) == (\d+)\)\s*\{\s*$')


class BankError(Exception):
    pass


def sha(b):
    return hashlib.sha256(b).hexdigest()


def parse(text):
    """(words, reflection bytes, entries). An entry: dict name, cond, refl (off, size), spv_off
    (words), spv_size (bytes), span of the request call's offset and size in text."""
    m = BANK_RE.search(text)
    if not m:
        raise BankError("no spirv_bank in the header")
    words = [int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]{8})u", m.group(2))]
    r = REFL_RE.search(text)
    if not r:
        raise BankError("no reflection_bank in the header")
    refl = bytes(int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]{2})", r.group(1)))
    entries = []
    for e in ENTRY_RE.finditer(text):
        before = text[:e.start()]
        cond = ""
        last_if = before.rfind("if (resolver(")
        if last_if >= 0 and "}" not in before[last_if:]:
            c = COND_RE.search(before[last_if:])
            if c:
                cond = f"{c.group(2)}={c.group(3)}"
        name = e.group(3) + (f"[{e.group(4)}]" if e.group(4) else "")
        spv_off, spv_size = int(e.group(6)), int(e.group(7))
        if spv_size % 4 or spv_off * 4 + spv_size > len(words) * 4:
            raise BankError(f"{name}: module outside the bank")
        entries.append({"name": name, "base": e.group(3), "cond": cond, "kind": e.group(5),
                        "refl": (int(e.group(1)), int(e.group(2))), "spv_off": spv_off, "spv_size": spv_size,
                        "span": e.span(6)[0], "span_end": e.span(7)[1]})
    if not entries:
        raise BankError("no loader entries in the header")
    return words, refl, entries


def module(words, e):
    return struct.pack(f"<{e['spv_size'] // 4}I", *words[e["spv_off"]:e["spv_off"] + e["spv_size"] // 4])


def reflection(refl, e):
    off, size = e["refl"]
    return refl[off:off + size]


def bank_bytes(words):
    return struct.pack(f"<{len(words)}I", *words)


def key(e):
    return (e["name"], e["cond"])


def segments(words, entries):
    """The bank's distinct modules in bank order: [(offset words, size bytes)]. They must tile
    the bank exactly (upstream writes each distinct module once, back to back)."""
    segs = sorted({(e["spv_off"], e["spv_size"]) for e in entries})
    pos = 0
    for off, size in segs:
        if off != pos:
            raise BankError(f"bank layout: a module at word {off}, expected {pos} (gap or overlap)")
        pos = off + size // 4
    if pos != len(words):
        raise BankError(f"bank layout: modules end at word {pos}, the bank has {len(words)}")
    return segs


def format_bank(words):
    lines = []
    for i in range(0, len(words), 8):
        lines.append("\t" + ", ".join(f"0x{w:08x}u" for w in words[i:i + 8]) + ",")
    return "\n".join(lines)


def splice(base_text, takes):
    """takes: [(prefix, donor_text, parent_text)]. Returns (new text, report lines)."""
    words, refl, entries = parse(base_text)
    segs = segments(words, entries)
    replace = {}
    origin = {}
    report = []
    for prefix, donor_text, parent_text in takes:
        dwords, drefl, dentries = parse(donor_text)
        pwords, prefl, pentries = parse(parent_text)
        dmap = {key(e): e for e in dentries}
        pmap = {key(e): e for e in pentries}
        hit = 0
        for e in entries:
            if e["base"] != prefix:
                continue
            hit += 1
            k = key(e)
            if k not in dmap or k not in pmap:
                raise BankError(f"{e['name']} {e['cond']}: not in the donor or its parent")
            d, p = dmap[k], pmap[k]
            old = module(words, e)
            if module(pwords, p) != old:
                raise BankError(f"{e['name']}: the donor's parent has another module than the base, so the "
                                "donor's module is not the fix alone; regenerate it instead")
            if reflection(drefl, d) != reflection(refl, e):
                raise BankError(f"{e['name']}: the donor's reflection differs from the base's")
            new = module(dwords, d)
            seg = (e["spv_off"], e["spv_size"])
            if seg in replace and replace[seg] != new:
                raise BankError(f"{e['name']}: one base module would get two different replacements")
            replace[seg] = new
            origin[seg] = prefix
            report.append(f"{e['name']}{' ' + e['cond'] if e['cond'] else ''}: {sha(old)[:16]} -> {sha(new)[:16]} "
                          f"({len(old)} -> {len(new)} bytes)")
        if not hit:
            raise BankError(f"no entry named {prefix} in the base")
    for e in entries:
        seg = (e["spv_off"], e["spv_size"])
        if seg in replace and e["base"] != origin[seg]:
            raise BankError(f"{e['name']} shares a replaced module with {origin[seg]}")
    new_words = []
    remap = {}
    for off, size in segs:
        blob = replace.get((off, size), bank_bytes(words[off:off + size // 4]))
        remap[(off, size)] = (len(new_words), len(blob))
        new_words.extend(struct.unpack(f"<{len(blob) // 4}I", blob))
    text = base_text
    for e in sorted(entries, key=lambda e: e["span"], reverse=True):
        off, size = remap[(e["spv_off"], e["spv_size"])]
        text = text[:e["span"]] + f"{off}, {size}" + text[e["span_end"]:]
    m = BANK_RE.search(text)
    text = text[:m.start(2)] + format_bank(new_words) + text[m.end(2):]
    return text, report


def verify_splice(base_text, out_text, takes):
    """Independent re-parse: every OUT entry equals the donor's (taken prefixes) or the base's
    (all others), module and reflection, and the reflection bank is unchanged."""
    bw, br, be = parse(base_text)
    ow, orf, oe = parse(out_text)
    if br != orf:
        raise BankError("the reflection bank changed")
    if [key(e) for e in be] != [key(e) for e in oe]:
        raise BankError("the loader entries changed")
    donors = {p: {key(e): (dw, e) for e in de} for p, dt, _ in takes for dw, _, de in [parse(dt)]}
    segments(ow, oe)
    lines = []
    for b, o in zip(be, oe):
        if reflection(br, b) != reflection(orf, o) or b["refl"] != o["refl"]:
            raise BankError(f"{o['name']}: reflection moved or changed")
        if o["base"] in donors:
            dw, de = donors[o["base"]][key(o)]
            want, src = module(dw, de), o["base"]
        else:
            want, src = module(bw, b), "base"
        got = module(ow, o)
        if got != want:
            raise BankError(f"{o['name']} {o['cond']}: not byte-equal to the {src} module")
        lines.append((o["name"] + (" " + o["cond"] if o["cond"] else ""), len(got), sha(got), src))
    return lines


def cmd_list(path):
    words, refl, entries = parse(open(path).read())
    for e in entries:
        print(f"{e['name']:32} {e['cond']:8} {e['spv_size']:6} {sha(module(words, e))} {sha(reflection(refl, e))[:16]}")
    print(f"bank {len(words) * 4} bytes sha256 {sha(bank_bytes(words))}")


def cmd_find_bank(so, hpps):
    data = open(so, "rb").read()
    found = 1
    for h in hpps:
        words, _, _ = parse(open(h).read())
        b = bank_bytes(words)
        n = data.count(b)
        print(f"{h}: bank {len(b)} bytes sha256 {sha(b)}: {'embedded' if n == 1 else 'not embedded' if n == 0 else f'{n} copies'}")
        if n == 1:
            found = 0
    return found


def readelf(tool, *args):
    return subprocess.run([tool, *args], check=True, capture_output=True, text=True).stdout


def elf_info(so, tool):
    data = open(so, "rb").read()
    dyn = readelf(tool, "-d", so)
    needed = re.findall(r"\(NEEDED\)\s+Shared library: \[([^\]]+)\]", dyn)
    soname = re.findall(r"\(SONAME\)\s+Library soname: \[([^\]]+)\]", dyn)
    syms = set()
    for line in readelf(tool, "--dyn-syms", "-W", so).splitlines():
        f = line.split()
        if len(f) >= 8 and f[4] in ("GLOBAL", "WEAK") and f[6] != "UND":
            syms.add(f[7].split("@")[0])
    aligns = sorted({line.split()[-1] for line in readelf(tool, "-lW", so).splitlines() if line.strip().startswith("LOAD")})
    notes = readelf(tool, "-n", so)
    build_id = re.findall(r"Build ID: ([0-9a-f]+)", notes)
    sym_list = "\n".join(sorted(syms)) + "\n"
    return {
        "size": str(len(data)),
        "sha256": sha(data),
        "needed": " ".join(sorted(needed)),
        "soname": " ".join(soname),
        "exported_symbols": str(len(syms)),
        "exported_symbols_sha256": sha(sym_list.encode()),
        "load_align": " ".join(aligns),
        "build_id": " ".join(build_id) or "none",
    }, sorted(syms)


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    cmd = argv[1]
    try:
        if cmd == "list":
            cmd_list(argv[2])
            return 0
        if cmd == "bank-sha256":
            words, _, _ = parse(open(argv[2]).read())
            print(sha(bank_bytes(words)))
            return 0
        if cmd == "find-bank":
            return cmd_find_bank(argv[2], argv[3:])
        if cmd == "elf-info":
            info, syms = elf_info(argv[2], argv[3])
            for k, v in info.items():
                print(f"{k}={v}")
            if len(argv) > 4:
                open(argv[4], "w").write("\n".join(syms) + "\n")
            return 0
        if cmd == "splice":
            base, out = argv[2], argv[3]
            rest = argv[4:]
            takes, report_path = [], None
            while rest:
                if rest[0] == "--take" and len(rest) >= 4:
                    takes.append((rest[1], open(rest[2]).read(), open(rest[3]).read()))
                    rest = rest[4:]
                elif rest[0] == "--report" and len(rest) >= 2:
                    report_path, rest = rest[1], rest[2:]
                else:
                    raise BankError(f"unexpected argument {rest[0]}")
            base_text = open(base).read()
            text, report = splice(base_text, takes)
            lines = verify_splice(base_text, text, takes)
            with open(out, "w") as f:
                f.write(text)
            rep = ["Replaced modules (base sha256 -> new sha256):"] + ["  " + r for r in report]
            rep.append("Every module of the result (name, bytes, sha256, taken from):")
            rep += [f"  {n:40} {s:6} {h} {src}" for n, s, h, src in lines]
            words, _, _ = parse(text)
            rep.append(f"SPIR-V bank: {len(words) * 4} bytes, sha256 {sha(bank_bytes(words))}")
            if report_path:
                with open(report_path, "w") as f:
                    f.write("\n".join(rep) + "\n")
            else:
                print("\n".join(rep))
            return 0
    except BankError as e:
        print(f"pyrowave_bank.py: {e}", file=sys.stderr)
        return 1
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
