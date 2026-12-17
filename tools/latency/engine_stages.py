#!/usr/bin/env python3
"""Per-session stage split of an engine timing trace (PYROVISION_TIMING_TRACE, engine patch 0023).

    engine_stages.py <engine trace> [--windows <file>] [--all]

Joins each frame's kind=enc record (encode thread) to its kind=rtp record (send thread) on
session + frame and prints, per session, p50/p95/p99 of each stage in ms: capture -> header
(the real host latency) against the value the header carried, capture delivery to the encode
thread, the encoder's stages (native NVENC: EGL import, GL convert, CUDA map, NVENC wait;
PyroWave: import with the EGL copy, GPU fence, packetize, framing), the send queue wait, the
wait for the previous frame's pacing, and the send itself. Repeats of an unchanged picture
(synthetic) and decoder nudges are left out.

--windows names a file of "<run> start|steady|end <CLOCK_MONOTONIC ns>" lines (one run per
name, as the loopback matrix driver writes them); each run is reported for its steady part
(after the last client joined), or from its start with --all. Without it the whole trace is
one run. Session addresses and frame numbers repeat across runs, so records are assigned to
a run by time first.
"""
import collections
import sys


def kv(line):
    out = {}
    for tok in line.split():
        k, _, v = tok.partition("=")
        out[k] = v
    return out


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(len(xs) * p))] if xs else float("nan")


NVENC_STAGES = [("import (EGL)", "convert_start_ns", "imported_ns"),
                ("GL convert issue", "imported_ns", "shader_ns"),
                ("CUDA map", "shader_ns", "mapped_ns"),
                ("copy issue+unmap", "mapped_ns", "convert_end_ns"),
                ("convert total", "convert_start_ns", "convert_end_ns"),
                ("stream sync", "encode_start_ns", "synced_ns"),
                ("NVENC submit", "synced_ns", "submitted_ns"),
                ("NVENC wait (lock)", "submitted_ns", "encoded_ns"),
                ("encoded->enqueue", "encoded_ns", "enqueue_ns")]
PYROWAVE_STAGES = [("pop->encode start", "pop_ns", "encode_start_ns"),
                   ("import (+EGL copy)", "import_start_ns", "import_end_ns"),
                   ("record+submit", "import_end_ns", "submitted_ns"),
                   ("GPU wait (fence)", "submitted_ns", "gpu_done_ns"),
                   ("packetize", "gpu_done_ns", "packetized_ns"),
                   ("frame", "packetized_ns", "encoded_ns"),
                   ("encoded->enqueue", "encoded_ns", "enqueue_ns")]


def report(name, lo, hi, enc_all, rtp_all, out):
    enc = {(r["session"], int(r["frame"])): r for r in enc_all
           if lo - 10**9 <= int(r.get("pop_ns") or r.get("encode_start_ns") or 0) <= hi + 10**9}
    rtp = {(r["session"], int(r["frame"])): r for r in rtp_all if lo - 10**9 <= int(r["header_ns"]) <= hi + 10**9}
    sessions = collections.defaultdict(list)
    for key, r in rtp.items():
        if "synthetic_ns" in r or r.get("nudge") == "1":
            continue
        cap = int(r.get("raw_ns") or r.get("frame_ns") or 0)
        if lo <= cap <= hi:
            sessions[(r["codec"], key[0])].append((r, enc.get(key)))
    print(f"== {name} ({(hi - lo) / 1e9:.1f} s)", file=out)
    for (codec, sess), rows in sorted(sessions.items()):
        st = collections.defaultdict(list)
        for r, e in rows:
            cap = int(r.get("raw_ns") or r.get("frame_ns"))
            hdr = int(r["header_ns"])
            st["H real (capture->header)"].append((hdr - cap) / 1e6)
            st["H sent (header value)"].append(int(r["host_us10"]) / 10)
            st["queue (enqueue->pop)"].append((int(r["pop_ns"]) - int(r["enqueue_ns"])) / 1e6)
            if "first_send_ns" in r:
                st["pacing wait (header->1st send)"].append((int(r["first_send_ns"]) - hdr) / 1e6)
                st["send (1st->last)"].append((int(r["send_ns"]) - int(r["first_send_ns"])) / 1e6)
            if not e:
                continue
            g = lambda k: int(e[k]) if k in e else None  # noqa: E731
            if g("pop_ns"):
                st["capture->pop (delivery)"].append((g("pop_ns") - cap) / 1e6)
                st["pop->header (engine)"].append((hdr - g("pop_ns")) / 1e6)
            for label, a, b in (PYROWAVE_STAGES if codec == "pyrowave" else NVENC_STAGES):
                if g(a) and g(b):
                    st[label].append((g(b) - g(a)) / 1e6)
            if g("enqueue_ns"):
                st["capture->enqueue"].append((g("enqueue_ns") - cap) / 1e6)
        print(f"   {codec} session {sess}: {len(rows)} frames      p50   p95   p99   max", file=out)
        for label, xs in st.items():
            print(f"      {label:32s} {pct(xs, .5):5.2f} {pct(xs, .95):5.2f} {pct(xs, .99):5.2f} {max(xs):6.2f}", file=out)
    by_capture = collections.defaultdict(dict)
    for (codec, sess), rows in sessions.items():
        for r, _ in rows:
            by_capture[int(r.get("raw_ns") or r.get("frame_ns"))][(codec, sess)] = int(r["enqueue_ns"])
    shared = [v for v in by_capture.values() if len(v) == 2]
    if shared:
        first = collections.Counter(min(v, key=v.get)[0] for v in shared)
        print(f"   captures both sessions encoded: {len(shared)}; first to its send queue: {dict(first)}", file=out)


def main(argv, out=sys.stdout):
    args = [a for i, a in enumerate(argv) if not a.startswith("--") and (i == 0 or argv[i - 1] != "--windows")]
    trace = args[0]
    windows_file = argv[argv.index("--windows") + 1] if "--windows" in argv else None
    enc_all, rtp_all = [], []
    for line in open(trace):
        if line.startswith("kind=enc "):
            enc_all.append(kv(line))
        elif line.startswith("kind=rtp ") and "session=" in line:
            rtp_all.append(kv(line))
    if not windows_file:
        times = [int(r["header_ns"]) for r in rtp_all]
        if times:
            report("whole trace", min(times), max(times), enc_all, rtp_all, out)
        return
    windows = collections.OrderedDict()
    for line in open(windows_file):
        f = line.split()
        if len(f) >= 3 and f[1] in ("start", "steady", "end"):
            windows.setdefault(f[0], {})[f[1]] = int(f[-1])
    for name, w in windows.items():
        lo = w["start"] if "--all" in argv or "steady" not in w else w["steady"]
        report(name, lo, w["end"], enc_all, rtp_all, out)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    main(sys.argv[1:])
