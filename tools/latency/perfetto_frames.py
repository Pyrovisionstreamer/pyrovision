#!/usr/bin/env python3
"""The app's submit-to-release time per frame, out of a Perfetto trace of the TV
(perfetto_capture.sh). It prints one summary line. The per-frame times are in the app's own frame
trace, in more detail; present times come from sf_latency.sh.

    perfetto_frames.py TRACE [--tp TRACE_PROCESSOR_SHELL] [--log FILE] [--query-results DIR]
                       [--allow-no-app-counters]

  submit    the app's pv.submit counter: the frame's data is queued to the decoder
  release   its pv.release counter: the app has handed the decoded frame on for display

The value of a counter is the frame number. Submit to release is the decode time plus the app's
pacing hold. A frame released before its submit is left out and counted. The app writes the counters
only while its frame trace is on, and only with MediaCodec: a PyroWave stream has none. Use the debug
build: Android is not expected to record the counters of a release build, which is neither debuggable
nor profileable.

An older --log file is removed first.

--query-results reads clocks.csv, counters.csv and health.csv from DIR, the output of
perfetto/*.sql, instead of running trace_processor on TRACE.

Exit codes: 1 the trace can't be trusted or read (lost data, cut short, more than one stream, over
1 % of the frames released before their submit, under 100 frames), 2 no clock snapshot or wrong use, 3 no counters of the app.
"""
import argparse
import csv
import io
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
COLUMNS = {"clocks": ["snapshot_id", "boottime_ns", "monotonic_ns"],
           "counters": ["ts", "upid", "process", "counter", "frame"],
           "health": ["kind", "name", "value"]}
INTEGERS = {"boottime_ns", "monotonic_ns", "ts", "upid", "frame", "value"}
CLOCK_JUMP_NS = 1_000_000
MAX_EARLY_SHARE = 0.01
MIN_FRAMES = 100  # fewer give no p95


class TraceError(Exception):
    def __init__(self, text, code=1):
        super().__init__(text)
        self.code = code


# ------------------------------------------------------------------ reading

def check_complete(path):
    """trace_processor ignores a half packet at the end, so a trace cut short looks complete."""
    size = os.path.getsize(path)
    pos = 0
    with open(path, "rb") as f:
        while pos < size:
            f.seek(pos)
            head = f.read(11)
            length = shift = 0
            for i, byte in enumerate(head[1:], 2):
                length |= (byte & 127) << shift
                shift += 7
                if byte < 128:
                    break
            else:
                break
            if head[0] != 0x0a:  # field 1, a TracePacket
                break
            pos += i + length
    if pos != size or not size:
        raise TraceError(f"{path} is not a complete Perfetto trace")


def parse_table(name, text):
    reader = csv.reader(io.StringIO(text))
    if next(reader, None) != COLUMNS[name]:
        raise TraceError(f"{name}.csv: expected the columns {','.join(COLUMNS[name])}")
    rows = []
    for values in reader:
        if not values:
            continue
        try:
            rows.append({k: None if v == "[NULL]" else int(v) if k in INTEGERS else v
                         for k, v in zip(COLUMNS[name], values, strict=True)})
        except ValueError as e:
            raise TraceError(f"{name}.csv: bad row {values}: {e}") from None
    return rows


def find_trace_processor():
    r = subprocess.run(["bash", os.path.join(HERE, "fetch-trace-processor.sh"), "--path"], capture_output=True, text=True)
    if r.returncode != 0:
        raise TraceError(r.stderr + "no trace_processor_shell: run tools/latency/fetch-trace-processor.sh, or give --tp")
    return r.stdout.strip()


def query(tp, trace, name, log):
    # Without --format it prints markdown when a coding agent runs it
    r = subprocess.run([tp, "query", "--quiet", "--format", "csv", "-f", os.path.join(HERE, "perfetto", name + ".sql"), trace],
                       capture_output=True, text=True, errors="replace")
    if log:
        log.write(f"== {name}.sql, exit code {r.returncode}\n{r.stderr}")
    if r.returncode != 0:
        raise TraceError(f"trace_processor failed on {name}.sql: {(r.stderr.strip() or 'no message').splitlines()[-1]}")
    return r.stdout


def read_tables(args):
    if args.query_results:
        tables = {}
        for name in COLUMNS:
            with open(os.path.join(args.query_results, name + ".csv")) as f:
                tables[name] = parse_table(name, f.read())
        return tables
    check_complete(args.trace)
    tp = args.tp or find_trace_processor()
    log = open(args.log, "w") if args.log else None
    try:
        return {name: parse_table(name, query(tp, args.trace, name, log)) for name in COLUMNS}
    finally:
        if log:
            log.close()


# ------------------------------------------------------------------ checks

def check_clocks(clocks):
    if not clocks:
        raise TraceError("no clock snapshot with BOOTTIME and MONOTONIC: the times can't be converted", 2)
    offsets = [c["boottime_ns"] - c["monotonic_ns"] for c in clocks]
    if max(offsets) - min(offsets) > CLOCK_JUMP_NS:
        raise TraceError("the device slept during the capture: its clocks moved apart")


def check_health(health):
    lost = [f"{h['name']} {h['value']}" for h in health if h["kind"] == "lost"]
    if lost:
        raise TraceError("the trace lost data: " + ", ".join(lost))
    if not info(health, "buffer_bytes"):
        raise TraceError("the trace has no buffer statistics, so lost data would not show")


def info(health, name):
    return next((h["value"] for h in health if h["kind"] == "info" and h["name"] == name), 0)


def check_one_stream(counters):
    owners = sorted({f"{c['process']} ({c['upid']})" for c in counters})
    if len(owners) > 1:
        raise TraceError("two processes wrote stream counters: " + ", ".join(owners))
    last = {}
    for c in counters:
        if c["frame"] <= last.get(c["counter"], -1):
            raise TraceError(f"more than one stream: {c['counter']} went from frame {last[c['counter']]} to {c['frame']}")
        last[c["counter"]] = c["frame"]


# ------------------------------------------------------------------ frames

def frame_times(counters):
    """{frame: ns} of the submits and of the releases."""
    times = {"pv.submit": {}, "pv.release": {}}
    for c in counters:
        times[c["counter"]][c["frame"]] = c["ts"]
    return times["pv.submit"], times["pv.release"]


def percentile(values, q):
    return sorted(values)[round((len(values) - 1) * q / 100)]


def run(args):
    if args.log and os.path.exists(args.log):
        if os.path.exists(args.trace) and os.path.samefile(args.log, args.trace):
            raise TraceError(f"{args.log} is the trace itself", 2)
        os.remove(args.log)
    tables = read_tables(args)
    clocks, counters, health = tables["clocks"], tables["counters"], tables["health"]
    check_clocks(clocks)
    check_health(health)
    if {c["counter"] for c in counters} != {"pv.submit", "pv.release"}:
        if not args.allow_no_app_counters:
            raise TraceError("no pv.submit/pv.release counters: is it the debug build, with its frame trace on and a "
                             "stream other than PyroWave?", 3)
        print(f"{info(health, 'surfaceflinger_slices')} SurfaceFlinger slices, {len(clocks)} clock snapshots")
        return
    check_one_stream(counters)
    submit, release = frame_times(counters)
    both = [(release[f] - submit[f]) / 1e6 for f in submit.keys() & release.keys()]
    if not both:
        raise TraceError("no frame has both a pv.submit and a pv.release")
    frames, both = len(both), [ms for ms in both if ms >= 0]
    early = frames - len(both)
    if early > MAX_EARLY_SHARE * frames:
        raise TraceError(f"{early} of {frames} frames were released before their submit: more than one stream?")
    if frames < MIN_FRAMES:
        raise TraceError(f"only {frames} frames have both a pv.submit and a pv.release, at least {MIN_FRAMES} must: "
                         "trace for longer")
    print(f"{len(submit.keys() | release.keys())} frames, {len(submit)} with a pv.submit, {len(release)} with a pv.release; "
          f"submit to release p50 {percentile(both, 50):.2f} p95 {percentile(both, 95):.2f} ms (n={len(both)})"
          + (f"; {early} left out: released before the submit" if early else ""))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("trace")
    ap.add_argument("--tp", metavar="TRACE_PROCESSOR_SHELL", help="used as it is, without a hash check")
    ap.add_argument("--query-results", metavar="DIR")
    ap.add_argument("--allow-no-app-counters", action="store_true",
                    help="without counters, print how much SurfaceFlinger traced and exit 0")
    ap.add_argument("--log", metavar="FILE", help="trace_processor's messages")
    args = ap.parse_args(argv)
    try:
        run(args)
    except (TraceError, OSError) as e:
        print(f"perfetto_frames: {e}", file=sys.stderr)
        return getattr(e, "code", 1)
    return 0


if __name__ == "__main__":
    sys.exit(main())
