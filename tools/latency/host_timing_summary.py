#!/usr/bin/env python3
"""Summarise the engine's host-side timing from what exists today (no engine changes).

    host_timing_summary.py [--log FILE ...] [--trace pvclient-trace.txt] [--since HH:MM:SS]

--log: engine logs at min_log_level = debug (the test instance from
  engine/scripts/test-instance.sh writes engine/work/test-instance/vibepollo.log and logs/).
  The engine's videoBroadcastThread (src/stream.cpp) prints min/max/avg windows (about every
  20 s) for:
    Frame processing latency          capture (screencopy ready) -> frame header; the per-frame
                                      value the clients show as "host processing latency"
    Frame capture interval            spacing of captured frames
    Video packet queue latency        encoder -> broadcast thread queue
    Network: frame send burst         first to last send_batch() of a frame (serialisation)
    Network: frame's overall network latency
  Only window aggregates exist: the per-frame values are not logged.

--trace: a pvclient trace (engine/scripts/test-loopback.sh bitrate, PVCLIENT_TRACE). Its
  columns are: CLOCK_MONOTONIC ms at receipt, frame number, frame type (1 = IDR), size and an
  optional LOSS. It gives frame arrival spacing, missing frame numbers and IDR sizes. pvclient
  since engine release 7 also writes host_ms (frameHostProcessingLatency / 10), receive_us,
  enqueue_us and rtp before LOSS, plus "# clock" lines (skipped here); those columns are
  summarised too. tools/latency/join_traces.py joins it with the engine trace per frame.
"""
import argparse
import math
import re
import statistics
import sys

LINE = re.compile(r"^\[(?P<ts>[\d-]+ (?P<hms>[\d:]+)\.\d+)\]: Debug: (?P<name>[^(]+?) \(min/max/avg\): "
                  r"(?P<min>-?[\d.]+)(?P<unit>ms|Mbps|packets)?/(?P<max>-?[\d.]+)\w*/(?P<avg>-?[\d.]+)\w*")
METRICS = ["Frame processing latency", "Frame capture interval", "Video packet queue latency",
           "Network: frame send burst", "Network: frame's overall network latency",
           "Network: each send_batch() latency", "Network: rate control sleep", "Network: rate control late"]


def pct(values, q):
    s = sorted(values)
    if not s:
        return math.nan
    k = (len(s) - 1) * q / 100.0
    lo, hi = math.floor(k), math.ceil(k)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def summarise_logs(paths, since):
    windows = {}
    for path in paths:
        try:
            lines = open(path, errors="replace")
        except OSError as e:
            print("skip %s: %s" % (path, e), file=sys.stderr)
            continue
        for line in lines:
            m = LINE.match(line)
            if not m or (since and m["hms"] < since):
                continue
            windows.setdefault(m["name"], []).append((m["ts"], float(m["min"]), float(m["max"]), float(m["avg"]), m["unit"] or ""))
    if not windows:
        print("no debug timing windows found (is min_log_level = debug?)")
        return
    print("engine log windows (each about 20 s); avg = mean of the window averages")
    print("%-42s %-7s %4s  %7s %7s %7s  %7s %7s" % ("metric", "unit", "n", "avg", "p50avg", "p95avg", "minmin", "maxmax"))
    for name in METRICS + sorted(set(windows) - set(METRICS)):
        w = windows.get(name)
        if not w:
            continue
        avgs = [x[3] for x in w]
        print("%-42s %-7s %4d  %7.2f %7.2f %7.2f  %7.2f %7.2f" % (
            name[:42], w[0][4], len(w), statistics.fmean(avgs), pct(avgs, 50), pct(avgs, 95), min(x[1] for x in w), max(x[2] for x in w)))
    first = min(x[0] for v in windows.values() for x in v)
    last = max(x[0] for v in windows.values() for x in v)
    print("from %s to %s" % (first, last))


def summarise_trace(path):
    rows = []
    for line in open(path):
        f = line.split()
        if len(f) < 4 or line.startswith("#"):  # "# clock ..." pairs (pvclient since engine release 7)
            continue
        rows.append(f)
    if not rows:
        print("empty trace")
        return
    t = [float(f[0]) for f in rows]
    nums = [int(f[1]) for f in rows]
    types = [int(f[2]) for f in rows]
    sizes = [int(f[3]) for f in rows]
    gaps = [b - a for a, b in zip(t, t[1:])]
    missing = sum(max(0, b - a - 1) for a, b in zip(nums, nums[1:]))
    dur = (t[-1] - t[0]) / 1000
    print("pvclient trace %s: %d frames in %.1f s (%.2f fps), %d frame numbers missing, %d IDR"
          % (path, len(rows), dur, (len(rows) - 1) / dur if dur else 0, missing, types.count(1)))
    print("  arrival gap ms: p50 %.2f  p95 %.2f  p99 %.2f  max %.2f" % (pct(gaps, 50), pct(gaps, 95), pct(gaps, 99), max(gaps)))
    p = [s for s, ty in zip(sizes, types) if ty != 1]
    i = [s for s, ty in zip(sizes, types) if ty == 1]
    print("  frame bytes: P p50 %d p95 %d max %d; IDR %s" % (
        pct(p, 50), pct(p, 95), max(p) if p else 0, ("p50 %d max %d" % (pct(i, 50), max(i))) if i else "none"))
    ext = [f for f in rows if len(f) >= 8 and f[4] != "LOSS"]
    if ext:
        host = [float(f[4]) for f in ext if float(f[4]) > 0]
        recv = [(int(f[6]) - int(f[5])) / 1000 for f in ext]
        print("  host ms (capture -> frame header): p50 %.2f  p95 %.2f  max %.2f  (%d frames with a value)"
              % (pct(host, 50), pct(host, 95), max(host), len(host)) if host else "  host ms: none reported")
        print("  first packet -> frame complete ms: p50 %.2f  p95 %.2f  max %.2f" % (pct(recv, 50), pct(recv, 95), max(recv)))
    else:
        print("  no per-frame host latency in this trace (pvclient does not record frameHostProcessingLatency yet)")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--log", nargs="*", default=[])
    ap.add_argument("--trace")
    ap.add_argument("--since", help="only windows logged at or after HH:MM:SS")
    a = ap.parse_args()
    if not a.log and not a.trace:
        ap.error("give --log and/or --trace")
    if a.log:
        summarise_logs(a.log, a.since)
    if a.trace:
        summarise_trace(a.trace)


if __name__ == "__main__":
    main()
