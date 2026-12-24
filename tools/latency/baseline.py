#!/usr/bin/env python3
"""Compare a build's stage times with a recorded baseline (latency-measurement.md 4.1).

    baseline.py check --summary join.json --baseline FILE --card NAME --driver VERSION
        --resolution WxH --codec NAME --scenario NAME [--log FILE] [--section pvclient|tv]
    baseline.py update --logs 101.txt 102.txt ... --out FILE --note TEXT [--section pvclient|tv]

check reads join_traces.py's --json file and prints the run as a BASELINE-CANDIDATE {...} line, then
the verdict. It exits 0 when no stage is over its limit, 1 when one is, and 2 with "COULD NOT CHECK:
<reason>" on any bad or missing input, a stream with too few matched frames, or a baseline from
another card, driver, resolution, codec or scenario. It only reports, and exits 0 whatever the
times, while there is no baseline file or the file has no "tolerance".

update makes a baseline of check's saved outputs: every run and the median per stage. Name each file
after its run. It prints the tolerances the runs allow and never writes one: a person adds it.

    "tolerance": {"H": {"p50_ms": .., "p95_ms": ..}, ...every stage...}

A limit is the median + the tolerance. It must lie one to two spreads (slowest - fastest recorded
run) above the slowest recorded run, and needs MIN_RUNS runs.
"""
import argparse
import json
import math
import os
import statistics
import sys

# pvclient's A and W are the test client's own times, not the build's
STAGES = {"pvclient": ["H", "Hq", "S", "N"], "tv": ["H", "Hq", "S", "N", "A", "W", "D", "K", "P"]}
ABOVE_ZERO = ("H", "Hq", "S")  # one clock, in order; N can be negative
VALUES = ("p50_ms", "p95_ms")
CONTEXT = ("card", "driver", "resolution", "codec", "scenario")
RUN = ("context", "frames", "matched", "stages")
CANDIDATE = "BASELINE-CANDIDATE "
# The step's stream is 45 s at 60 fps, 2700 frames. Fewer than 2000 means that it broke off
MIN_FRAMES = 2000
# The p95 leaves out the slowest 5 %. With more than that missing, the slow frames may be the
# missing ones
MIN_SHARE = 0.95
# The range of n runs holds the next run n - 1 times in n + 1: half the time for 3 runs, 9 in 11 for 10
MIN_RUNS = 10


class Bad(Exception):
    """Input that gives no verdict: exit 2."""


def exact(value, keys, what):
    """The value, a dict with these keys and no other: a mistyped key must not turn a check off."""
    if not isinstance(value, dict) or set(value) != set(keys):
        found = ", ".join(map(str, value)) if isinstance(value, dict) else type(value).__name__
        raise Bad("%s: want %s; found %s" % (what, ", ".join(keys), found or "nothing"))
    return value


def number(value, what):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise Bad("%s is not a number: %r" % (what, value))
    return value


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def enough(count, frames, what):
    if number(count, what) < MIN_FRAMES or count < MIN_SHARE * number(frames, "frames") or count > frames:
        raise Bad("%s: %s of %s frames, want at least %d and %.0f %%" % (what, count, frames, MIN_FRAMES, 100 * MIN_SHARE))


def checked(run, section, what):
    """The run, if it is a full measurement."""
    exact(run, RUN, what)
    for key, value in exact(run["context"], CONTEXT, "%s: context" % what).items():
        if not isinstance(value, str) or not value.strip():
            raise Bad("%s: the %s is unknown" % (what, key))
    enough(run["matched"], run["frames"], "%s: matched" % what)
    stages = run["stages"]
    # Which stages a TV has depends on its decoder path; the loopback always has all four
    want = [st for st in STAGES[section] if section == "pvclient" or st in stages]
    for st, v in exact(stages, want or STAGES[section], "%s: stages" % what).items():
        p50, p95 = (number(exact(v, VALUES, "%s: %s" % (what, st))[p], "%s: %s %s" % (what, st, p)) for p in VALUES)
        if p95 < p50 or (st in ABOVE_ZERO and p50 <= 0):
            raise Bad("%s: impossible times for %s: p50 %s, p95 %s" % (what, st, p50, p95))
    return run


def summary_run(args):
    """The run in a join_traces.py summary."""
    data = json.loads(read(args.summary))
    part = data.get(args.section) if isinstance(data, dict) else None
    if not isinstance(part, dict) or not isinstance(part.get("stages"), dict):
        raise Bad("%s has no %s stages" % (args.summary, args.section))
    stages = {}
    for st in STAGES[args.section]:
        if st in part["stages"]:
            s = part["stages"][st]
            enough(s["n"], part["frames"], "%s: %s" % (args.summary, st))
            stages[st] = {p: round(number(s[p[:3]], "%s: %s %s" % (args.summary, st, p)), 4) for p in VALUES}
    return checked({"context": {k: getattr(args, k).strip() for k in CONTEXT}, "frames": part["frames"],
                    "matched": part["matched"], "stages": stages}, args.section, args.summary)


def values(runs, st, p):
    return [r["stages"][st][p] for r in runs]


def medians(runs):
    """{stage: {"p50_ms": .., "p95_ms": ..}} of runs that belong together."""
    first = runs[0]
    for i, r in enumerate(runs):
        same_as(r, first, "%s and %s" % (r["run"], first["run"]))
        for other in runs[:i]:
            if r["run"] == other["run"]:
                raise Bad("two runs are named %s: name each file after its run" % r["run"])
            if r["stages"] == other["stages"]:
                raise Bad("%s and %s hold the same values: the same run twice?" % (other["run"], r["run"]))
    return {st: {p: round(statistics.median(values(runs, st, p)), 4) for p in VALUES} for st in first["stages"]}


def same_as(run, other, what):
    """Refuses runs whose times don't compare."""
    differ = ["%s %s / %s" % (k, run["context"][k], other["context"][k])
              for k in CONTEXT if run["context"][k] != other["context"][k]]
    if set(run["stages"]) != set(other["stages"]):
        differ.append("stages %s / %s" % (" ".join(run["stages"]), " ".join(other["stages"])))
    if differ:
        raise Bad("%s differ: %s" % (what, "; ".join(differ)))


def band(recorded):
    """The lowest and highest limit these values allow."""
    top = max(recorded)
    spread = top - min(recorded)
    return round(top + spread, 4), round(top + 2 * spread, 4)


def load_baseline(path, section):
    """-> (runs, medians, limits or None)"""
    b = json.loads(read(path))
    limited = isinstance(b, dict) and "tolerance" in b
    exact(b, ("version", "note", "runs", "stages") + (("tolerance",) if limited else ()), path)
    if b["version"] != 1 or not isinstance(b["runs"], list) or not b["runs"]:
        raise Bad("%s: want version 1 and a list of runs" % path)
    runs = b["runs"]
    for r in runs:
        name = "%s: run %s" % (path, exact(r, ("run",) + RUN, "%s: a run" % path)["run"])
        checked({k: r[k] for k in RUN}, section, name)
    base = medians(runs)
    if b["stages"] != base:
        raise Bad("%s: stages are not the medians of the runs" % path)
    if not limited:
        return runs, base, None
    if len(runs) < MIN_RUNS:
        raise Bad("%s: a tolerance needs at least %d runs, this has %d" % (path, MIN_RUNS, len(runs)))
    limits = {}
    for st, tolerance in exact(b["tolerance"], list(base), "%s: tolerance" % path).items():
        limits[st] = {}
        for p in VALUES:
            what = "%s: tolerance %s %s" % (path, st, p)
            limits[st][p] = got = round(base[st][p] + number(exact(tolerance, VALUES, what)[p], what), 4)
            low, high = band(values(runs, st, p))
            if not max(values(runs, st, p)) < low <= got <= high:
                raise Bad("%s gives the limit %.4f, the runs allow %.4f to %.4f" % (what, got, low, high))
    return runs, base, limits


def check(args, lines):
    """Adds the output to lines. -> exit code"""
    run = summary_run(args)
    # First, so that a run on a new card or driver can still be recorded
    lines.append(CANDIDATE + json.dumps(run))
    lines.append("%d of %d frames matched, %.1f %% (want at least %d and %.0f %%)" % (
        run["matched"], run["frames"], 100 * run["matched"] / run["frames"], MIN_FRAMES, 100 * MIN_SHARE))
    if not os.path.lexists(args.baseline):
        lines.append("REPORT ONLY: no baseline at %s" % args.baseline)
        return 0
    runs, base, limits = load_baseline(args.baseline, args.section)
    same_as(run, runs[0], "this run and the baseline")
    over = 0
    for st in base:
        for p in VALUES:
            got, want = run["stages"][st][p], base[st][p]
            line = "%s %s %.3f, baseline %.3f" % (st, p[:3], got, want)
            if limits:
                over += got > limits[st][p]
                line += ", limit %.3f: %s" % (limits[st][p], "OVER" if got > limits[st][p] else "ok")
            lines.append(line)
    if not limits:
        lines.append("REPORT ONLY: the baseline (%d runs) has no tolerance" % len(runs))
    else:
        lines.append("REGRESSED: %d value(s) over the limit" % over if over else "within the limits")
    return 1 if over else 0


def update(args, lines):
    """Adds the output to lines. -> exit code"""
    runs = []
    for path in args.logs:
        found = [line.split(CANDIDATE, 1)[1] for line in read(path).splitlines() if CANDIDATE in line]
        if len(found) != 1:
            raise Bad("%s has %d candidate lines, want one" % (path, len(found)))
        runs.append({"run": os.path.splitext(os.path.basename(path))[0],
                     **checked(json.loads(found[0]), args.section, path)})
    base = medians(runs)
    # "x": a baseline with a tolerance is never overwritten
    with open(args.out, "x", encoding="utf-8") as f:
        json.dump({"version": 1, "note": args.note, "runs": runs, "stages": base}, f, indent=1)
        f.write("\n")
    for st in base:
        for p in VALUES:
            v = values(runs, st, p)
            low, high = (limit - base[st][p] for limit in band(v))
            lines.append("%s %s %.3f to %.3f, median %.3f, tolerance %.4f to %.4f" % (
                st, p[:3], min(v), max(v), base[st][p], low, high))
    lines.append("%s: %d runs, no tolerance, so check only reports" % (args.out, len(runs)))
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    c = sub.add_parser("check")
    for name in ("summary", "baseline") + CONTEXT:
        c.add_argument("--" + name, required=True)
    c.add_argument("--log", help="also write the output to this file")
    u = sub.add_parser("update")
    u.add_argument("--logs", required=True, nargs="+")
    u.add_argument("--out", required=True)
    u.add_argument("--note", required=True)
    for p in (c, u):
        p.add_argument("--section", choices=sorted(STAGES), default="pvclient")
    args = ap.parse_args(argv)
    lines = []
    try:
        code = check(args, lines) if args.command == "check" else update(args, lines)
    except Exception as e:  # exit 1 means a regression, so nothing else may end in it
        code = 2
        reason = str(e) if isinstance(e, (Bad, OSError)) else "bad input, %s: %s" % (type(e).__name__, e)
        lines.append("COULD NOT CHECK: " + " ".join(reason.split())[:400])
    if args.command == "check" and args.log:
        try:
            with open(args.log, "w", encoding="utf-8", errors="backslashreplace") as f:
                f.write("\n".join(lines) + "\n")
        except OSError as e:
            code = 2
            lines.append("COULD NOT CHECK: no log: %s" % e)
    sys.stdout.reconfigure(errors="backslashreplace")
    print("\n".join(lines))
    return code


if __name__ == "__main__":
    sys.exit(main())
