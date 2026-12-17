#!/usr/bin/env python3
"""The PyroWave self-test's reference frame: the source picture (an independent copy of
pyrowave_reference.h's generator), the pass levels, and the generated data header.

    reference_tool.py source OUT
        Write the source planes (Y, then U, then V, tightly packed) to OUT.
    reference_tool.py check [--require-measured]
        GPU-free consistency check (tv/tools/test-pyrowave-native.sh runs it): this generator
        matches the source sha256 recorded in pyrowave_reference_data.h, the embedded bitstream
        matches its recorded sha256 and size, and REFERENCE agrees with the header. A placeholder
        (no bitstream yet) passes with a warning, or fails with --require-measured (the default
        in test-pyrowave-native.sh, and release.yml: a placeholder build has no PyroWave).
    reference_tool.py write --blob FILE --bpp N --patched SCORES --upstream SCORES
                            --patched-provenance FILE --upstream-provenance FILE
        Compute the pass levels from decode_test's host scores (--score-reference output) of
        the patched and the unpatched library, refuse when they can't tell the two apart, and
        write pyrowave_reference_data.h and REFERENCE. Run by tv/tools/make-pyrowave-reference.sh.
"""
import argparse
import hashlib
import os
import re
import sys

here = os.path.dirname(os.path.abspath(__file__))
tv = os.path.dirname(os.path.dirname(here))
JNI = os.path.join(tv, "app", "src", "main", "jni", "pyrowave-renderer")
HEADER = os.path.join(JNI, "pyrowave_reference.h")
DATA = os.path.join(JNI, "pyrowave_reference_data.h")
RECORD = os.path.join(here, "REFERENCE")

PLANES = ("Y", "U", "V")
STRIPS = ("top", "bottom", "left", "right")
REGIONS = ("whole",) + STRIPS
BORDER_BAND = 16

DISCRIMINATING_GAP = 10.0
ABOVE_BUG = 4.0
GARBAGE_MARGIN = 8.0
GARBAGE_CAP = 32.0
FLOOR = 20.0
MIN_REJECT = 3.0
MIN_HEADROOM = 6.0
AGREEMENT_DB = 40.0
AGREEMENT_CLEARANCE = 6.0


def read_text(path):
    with open(path) as f:
        return f.read()


def read_bytes(path):
    with open(path, "rb") as f:
        return f.read()


def dims():
    text = read_text(HEADER)
    w = int(re.search(r"constexpr int kWidth = (\d+);", text).group(1))
    h = int(re.search(r"constexpr int kHeight = (\d+);", text).group(1))
    return w, h


def tri(t, period):
    m = t % period
    return m if m < period // 2 else period - m


def source_pixel(plane, x, y, w, h):
    """pyrowave_reference.h sourcePixel(), integer for integer."""
    d = min(x, y, w - 1 - x, h - 1 - y)
    band = d < BORDER_BAND
    step = ((x // 24 + y // 24) & 1) != 0
    if plane == 0:
        v = 48 + tri(3 * x + 2 * y, 128) * 96 // 64 + tri(x + 5 * y + 17, 46) * 40 // 23 + (12 if step else 0)
        if band:
            v += tri(2 * x + 3 * y, 10) * 6 - 15
    elif plane == 1:
        v = 104 + tri(2 * x + 7 * y + 5, 60) * 48 // 30 + (0 if step else 8)
        if band:
            v += tri(3 * x + y, 8) * 4 - 8
    else:
        v = 152 - tri(5 * x + 3 * y + 11, 52) * 44 // 26 + (6 if step else 0)
        if band:
            v += tri(x + 3 * y + 1, 8) * 4 - 8
    return max(16, min(240, v))


def source_planes(w, h):
    out = []
    for p in range(3):
        pw, ph = (w // 2, h // 2) if p else (w, h)
        out.append(bytes(source_pixel(p, x, y, pw, ph) for y in range(ph) for x in range(pw)))
    return out


def source_sha256(w, h):
    return hashlib.sha256(b"".join(source_planes(w, h))).hexdigest()


def parse_data(text):
    """The generated header's constants: dict with have, bytes, words, sha256s, bpp, levels."""
    def one(pattern):
        m = re.search(pattern, text)
        if not m:
            raise ValueError("pyrowave_reference_data.h: no match for " + pattern)
        return m.group(1)
    d = {
        "have": one(r"constexpr bool kHaveReference = (true|false);") == "true",
        "source_sha256": one(r'constexpr char kSourceSha256\[\] = "([0-9a-f]*)";'),
        "blob_sha256": one(r'constexpr char kBitstreamSha256\[\] = "([0-9a-f]*)";'),
        "bytes": int(one(r"constexpr size_t kBitstreamBytes = (\d+);")),
        "bpp": float(one(r"constexpr double kEncodedBitsPerPixel = ([0-9.]+);")),
    }
    m = re.search(r"constexpr Thresholds kSource = \{\{\{([^}]*)\}, \{([^}]*)\}, \{([^}]*)\}\}\};", text)
    if not m:
        raise ValueError("pyrowave_reference_data.h: no kSource levels")
    d["levels"] = [[float(v) for v in m.group(i).split(",")] for i in (1, 2, 3)]
    body = one(r"kBitstreamWords\[\] = \{([^}]*)\};")
    d["words"] = [int(v, 16) for v in re.findall(r"0x([0-9a-f]{8})", body)]
    return d


def blob_bytes(d):
    raw = b"".join(w.to_bytes(4, "little") for w in d["words"])
    return raw[:d["bytes"]]


def render_data(*, have, source_sha, blob=b"", bpp=0.0, levels=None, notes=()):
    levels = levels or [[0.0] * len(REGIONS) for _ in PLANES]
    padded = blob + b"\0" * (-len(blob) % 4)
    words = [int.from_bytes(padded[i:i + 4], "little") for i in range(0, len(padded), 4)] or [0]
    lines = [
        "// Generated by tv/tools/pyrowave/reference_tool.py (tv/tools/make-pyrowave-reference.sh). Do not edit.",
        "// The self-test's reference bitstream (pyrowave_reference.h's picture, one packet as",
        "// pyrowave_decoder_push_packet takes it, little-endian words) and its pass levels.",
    ]
    lines += ["// " + n for n in notes]
    if not have:
        lines += [
            "//",
            "// PLACEHOLDER: no bitstream yet. A build with this file fails the PyroWave self-test on",
            "// every device (\"no reference frame in this build\"), so PyroWave is off. Make the real",
            "// one on a PC with a Vulkan GPU: tools/dev/pv-lock run --no-cargo-env -- tv/tools/make-pyrowave-reference.sh",
        ]
    fmt = lambda xs: ", ".join(f"{x:.1f}" for x in xs)
    lines += [
        "#pragma once",
        "",
        "#include <cstddef>",
        "#include <cstdint>",
        "",
        '#include "pyrowave_reference.h"',
        "",
        "namespace PyroReference {",
        "",
        f"constexpr bool kHaveReference = {'true' if have else 'false'};",
        f'constexpr char kSourceSha256[] = "{source_sha}";',
        f'constexpr char kBitstreamSha256[] = "{hashlib.sha256(blob).hexdigest() if have else ""}";',
        f"constexpr size_t kBitstreamBytes = {len(blob)};",
        f"constexpr double kEncodedBitsPerPixel = {bpp:.2f};",
        "// Per plane (Y, U, V) and region (whole, top, bottom, left, right), against the source.",
        "constexpr Thresholds kSource = {{" + ", ".join("{" + fmt(row) + "}" for row in levels) + "}};",
        "",
        "alignas(4) inline constexpr uint32_t kBitstreamWords[] = {",
    ]
    for i in range(0, len(words), 8):
        lines.append("    " + " ".join(f"0x{w:08x}," for w in words[i:i + 8]))
    lines += ["};", "", "}  // namespace PyroReference", ""]
    return "\n".join(lines)


def parse_scores(text):
    out = {}
    for line in text.splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


def db(scores, path, plane, region):
    key = f"{path}.src.{plane}.{region}"
    if key not in scores:
        raise ValueError("scores lack " + key)
    return float(scores[key])


def judge(scores, path, levels):
    """pyrowave_reference.h judge(): (pass, smallest margin)."""
    margin = None
    for p, plane in enumerate(PLANES):
        for ri, region in enumerate(REGIONS):
            m = db(scores, path, plane, region) - levels[p][ri]
            margin = m if margin is None else min(margin, m)
    return cents(margin) >= 0, margin


class Refused(ValueError):
    """The scores can't give levels that tell the upstream fragment path from a clean decode."""

    def __init__(self, message, notes):
        super().__init__(message)
        self.notes = notes


def cents(x):
    """x in integer hundredths of a dB: every comparison in this tool is on these, so float
    error (35.30 - 25.30 = 9.999999999999996) can't move a boundary. The scores have 2 decimals."""
    return round(x * 100)


def floor1(x):
    """Down to 0.1 dB, from the hundredths."""
    return (cents(x) // 10) / 10.0


def thresholds(patched, upstream):
    """Pass levels per plane and region from the host scores: levels[3][5] and notes (a table:
    check, lowest clean score C, upstream fragment B, level, headroom C - level, the rule; then
    the patched paths' agreement). Raises Refused (with the table) when the levels can't tell
    the upstream fragment path from a clean decode, ValueError when a score is missing."""
    clean_sets = [(patched, "compute"), (patched, "fragment"), (upstream, "compute")]
    levels = []
    notes = ["check          clean C  upstream B   level  headroom  rule"]
    strip_discriminating = False
    for plane in PLANES:
        row = []
        for region in REGIONS:
            c = min(db(s_, path, plane, region) for s_, path in clean_sets)
            b = db(upstream, "fragment", plane, region)
            if cents(c - b) >= cents(DISCRIMINATING_GAP):
                level, rule = max(floor1(b + ABOVE_BUG), FLOOR), f"B + {ABOVE_BUG:g} (discriminating)"
                strip_discriminating |= region != "whole"
            else:
                level, rule = max(FLOOR, min(floor1(c - GARBAGE_MARGIN), GARBAGE_CAP)), \
                    f"min(C - {GARBAGE_MARGIN:g}, {GARBAGE_CAP:g}), floor {FLOOR:g} (garbage only)"
            row.append(level)
            notes.append(f"{plane} {region:6}  {c:8.2f}  {b:10.2f}  {level:6.1f}  {c - level:8.2f}  {rule}")
        levels.append(row)
    worst = min((float(patched[f"agree.{plane}.{r}"]), f"{plane} {r}") for plane in PLANES for r in REGIONS)
    notes.append(f"patched paths agree at {worst[0]:.2f} dB at worst ({worst[1]}); kAgreementDb is {AGREEMENT_DB}")
    if not strip_discriminating:
        raise Refused(f"no border strip where the upstream fragment path is {DISCRIMINATING_GAP:g} dB or more below "
                      "the clean decodes: the picture or rate can't show the bug", notes)
    ok, m = judge(upstream, "fragment", levels)
    if ok or cents(m) > -cents(MIN_REJECT):
        raise Refused(f"the levels don't reject the upstream fragment path by {MIN_REJECT:g} dB (margin {m:.2f})", notes)
    for path in ("compute", "fragment"):
        ok, m = judge(patched, path, levels)
        if cents(m) < cents(MIN_HEADROOM):
            raise Refused(f"the patched {path} decode passes the levels by only {m:.2f} dB (needs {MIN_HEADROOM:g})", notes)
    if not judge(upstream, "compute", levels)[0]:
        raise Refused("the upstream compute decode fails the levels", notes)
    if cents(worst[0]) < cents(AGREEMENT_DB + AGREEMENT_CLEARANCE):
        raise Refused(f"the patched paths agree at only {worst[0]:.2f} dB in {worst[1]}", notes)
    return levels, notes


def sha256_file(path):
    return hashlib.sha256(read_bytes(path)).hexdigest()


def read_record():
    rec = {}
    for line in read_text(RECORD).splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            k, _, v = line.partition(" ")
            rec[k] = v
    return rec


def record_scores():
    """REFERENCE's host_patched and host_upstream lines, as score dicts."""
    patched, upstream = {}, {}
    for line in read_text(RECORD).splitlines():
        kind, _, kv = line.strip().partition(" ")
        if kind in ("host_patched", "host_upstream") and "=" in kv:
            k, v = kv.split("=", 1)
            (patched if kind == "host_patched" else upstream)[k.strip()] = v.strip()
    return patched, upstream


def cmd_source(args):
    w, h = dims()
    with open(args.out, "wb") as f:
        f.write(b"".join(source_planes(w, h)))


def cmd_check(args):
    w, h = dims()
    d = parse_data(read_text(DATA))
    rec = read_record()
    errors = []
    src = source_sha256(w, h)
    if d["source_sha256"] != src:
        errors.append(f"the source picture's sha256 is {src}, the header records {d['source_sha256']}")
    if rec.get("source_sha256") != d["source_sha256"]:
        errors.append("REFERENCE and the header record different source sha256s")
    if rec.get("size") != f"{w}x{h}":
        errors.append(f"REFERENCE says size {rec.get('size')}, pyrowave_reference.h {w}x{h}")
    if d["have"]:
        blob = blob_bytes(d)
        if len(blob) != d["bytes"] or d["bytes"] == 0 or len(d["words"]) != (d["bytes"] + 3) // 4:
            errors.append(f"the header has {len(d['words'])} words for {d['bytes']} bytes")
        actual = hashlib.sha256(blob).hexdigest()
        if actual != d["blob_sha256"]:
            errors.append(f"the embedded bitstream's sha256 is {actual}, the header records {d['blob_sha256']}")
        if rec.get("status") != "measured" or rec.get("blob_sha256") != actual or rec.get("blob_bytes") != str(len(blob)):
            errors.append("REFERENCE does not record this bitstream (status, blob_sha256, blob_bytes)")
        if min(min(row) for row in d["levels"]) < FLOOR:
            errors.append(f"a pass level is below {FLOOR:g}: the levels were not measured")
        patched, upstream = record_scores()
        try:
            levels, _ = thresholds(patched, upstream)
        except ValueError as e:
            errors.append(f"REFERENCE's host scores give no levels: {e}")
        else:
            for p, plane in enumerate(PLANES):
                for ri, region in enumerate(REGIONS):
                    if cents(levels[p][ri]) != cents(d["levels"][p][ri]):
                        errors.append(f"level {plane} {region} is {d['levels'][p][ri]:.1f} in the header, "
                                      f"{levels[p][ri]:.1f} from REFERENCE's host scores")
    else:
        if d["bytes"] != 0 or d["blob_sha256"] or d["words"] != [0]:
            errors.append("a placeholder header with bitstream data")
        if rec.get("status") != "placeholder":
            errors.append("REFERENCE is not a placeholder, the header is")
    if errors:
        for e in errors:
            print("reference_tool.py check: " + e, file=sys.stderr)
        return 1
    if d["have"]:
        print(f"reference frame: {w}x{h}, {d['bytes']} bytes, sha256 {d['blob_sha256']}, source matches")
    elif getattr(args, "require_measured", False):
        print("reference_tool.py check: pyrowave_reference_data.h is the PLACEHOLDER (no reference bitstream): a build "
              "with it turns PyroWave off on every device. Make it on a PC with a Vulkan GPU: tools/dev/pv-lock run "
              "--no-cargo-env -- tv/tools/make-pyrowave-reference.sh, then commit pyrowave_reference_data.h and "
              "tv/tools/pyrowave/REFERENCE", file=sys.stderr)
        return 1
    else:
        print(f"WARNING: reference frame is a PLACEHOLDER ({w}x{h}, source sha256 matches): the PyroWave self-test "
              "fails on every device until tv/tools/make-pyrowave-reference.sh has run")
    return 0


def cmd_write(args):
    w, h = dims()
    blob = read_bytes(args.blob)
    if not blob:
        raise SystemExit("reference_tool.py write: empty bitstream")
    patched = parse_scores(read_text(args.patched))
    upstream = parse_scores(read_text(args.upstream))
    try:
        levels, notes = thresholds(patched, upstream)
    except Refused as e:
        print("\n".join(e.notes), file=sys.stderr)
        print(f"reference_tool.py write: REFUSED: {e}\n"
              f"  the scores: {args.patched} (patched library), {args.upstream} (upstream library)\n"
              "  nothing written. Raise --bpp (a cleaner decode widens the gap to the bug), or change the picture\n"
              "  (pyrowave_reference.h sourcePixel and reference_tool.py source_pixel together, then\n"
              "  reference_tool.py placeholder) and run make-pyrowave-reference.sh again", file=sys.stderr)
        return 1
    except ValueError as e:
        print("reference_tool.py write: " + str(e), file=sys.stderr)
        return 1
    src = source_sha256(w, h)
    lib = sha256_file(args.patched_provenance)
    up = sha256_file(args.upstream_provenance)
    head = [f"{w}x{h} 4:2:0, {len(blob)} bytes ({8 * len(blob) / (w * h):.2f} bits per pixel, asked {args.bpp})",
            f"encoded and scored by the host library whose PROVENANCE has sha256 {lib}"]
    with open(DATA, "w") as f:
        f.write(render_data(have=True, source_sha=src, blob=blob, bpp=args.bpp, levels=levels, notes=head))
    with open(RECORD, "w") as f:
        f.write("# The PyroWave self-test's reference frame (tv/tools/make-pyrowave-reference.sh;\n"
                "# tv/tools/pyrowave/reference_tool.py check compares it with pyrowave_reference_data.h)\n")
        f.write(f"status measured\nsize {w}x{h}\nsource_sha256 {src}\nblob_sha256 {hashlib.sha256(blob).hexdigest()}\n"
                f"blob_bytes {len(blob)}\nbpp_asked {args.bpp}\npatched_provenance_sha256 {lib}\n"
                f"upstream_provenance_sha256 {up}\n")
        for n in notes:
            f.write("level " + n + "\n")
        for k in sorted(patched):
            f.write(f"host_patched {k}={patched[k]}\n")
        for k in sorted(upstream):
            f.write(f"host_upstream {k}={upstream[k]}\n")
    print("\n".join(notes))
    print(f"wrote {DATA} and {RECORD}")
    return 0


def cmd_placeholder(_args):
    """Rewrite the placeholder header and record (the source sha256 from this generator)."""
    w, h = dims()
    src = source_sha256(w, h)
    with open(DATA, "w") as f:
        f.write(render_data(have=False, source_sha=src))
    with open(RECORD, "w") as f:
        f.write("# The PyroWave self-test's reference frame (tv/tools/make-pyrowave-reference.sh;\n"
                "# tv/tools/pyrowave/reference_tool.py check compares it with pyrowave_reference_data.h)\n")
        f.write(f"status placeholder\nsize {w}x{h}\nsource_sha256 {src}\n")
    return 0


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("source")
    s.add_argument("out")
    ck = sub.add_parser("check")
    ck.add_argument("--require-measured", action="store_true",
                    help="fail while the data header is the placeholder (CI, the gate, release builds)")
    sub.add_parser("placeholder")
    wr = sub.add_parser("write")
    wr.add_argument("--blob", required=True)
    wr.add_argument("--bpp", type=float, required=True)
    wr.add_argument("--patched", required=True)
    wr.add_argument("--upstream", required=True)
    wr.add_argument("--patched-provenance", required=True)
    wr.add_argument("--upstream-provenance", required=True)
    args = ap.parse_args(argv)
    return {"source": cmd_source, "check": cmd_check, "write": cmd_write, "placeholder": cmd_placeholder}[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
