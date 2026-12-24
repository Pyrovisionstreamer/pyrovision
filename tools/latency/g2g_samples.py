#!/usr/bin/env python3
"""Latency from pvlat captures (pvlat.py), whichever sensor wrote them.

    g2g_samples.py INPUT [INPUT] [--max-lag 1000] [--window 150] [--min-pairs 10]
                   [--pwm-window-ms 0] [--csv out.csv] [--json out.json] [--log FILE]

INPUT is one delays file, or one or two samples or events files that hold the channels ref and
dut between them. Two files must share a clock: the same PC and `boot=`, or the same `recording=`.

The latency is the mean of the median rise and the median fall. A reference flip without a device
flip counts as later than every other. Where a percentile lands on one, it reads "over N ms",
and null in the JSON. A flip in a gap between samples is left out, since its time is a guess.
A samples file's clock_error_us_max may be 1000 at most; without it the sensor's clock is not checked.
slope_ms in the JSON is how much the delay grows from the first to the last measured flip, good to
+-slope_error_ms. Over 5 ms fails. Where the error itself is over 5 ms, only a growth over 5 ms plus the
error fails; any other run counts as not checked for a slow drift: record longer. Delays spread evenly
over 17 ms take about 60 s, over 33 ms about 3 minutes.
What was not checked stands on the latency line and in the JSON as not_checked, with "verdict":
ok, "not checked" or refused.
--pwm-window-ms is for a PWM backlight: give one PWM period or more. It applies to both channels.

Exit status: 0 a latency, whether or not everything was checked; 1 when the capture can't support a
number, with the reasons and no latency; 2 for an input or usage error. After exit 1 the JSON has null
for latency_ms, delay, rise and fall, and keeps the last three under "diagnostic".
"""
import argparse
import bisect
import collections
import csv
import itertools
import json
import math
import os
import statistics
import sys

import pvlat
from g2g_core import TIME_EPS_S, edges_timed, envelope, pair_rows, percentile, stats

MIN_RATE_HZ = 50
MIN_SHARE = 0.5
MAX_GAP_SHARE = 0.1
NEVER = 1e9  # the delay of an unmatched flip, ms
GAP_STEPS = 3  # a gap is longer than this many median sample intervals
MAX_CHANGE_MS = 5
MAX_CLOCK_ERROR_US = 1000
SIGMAS = 2.5  # of the confidence intervals
SLOPE_FLIPS = 1000  # pairs of these are compared, so the time grows with the square
MAX_TIED = 0.25
SLICES = 5
WINDOW_FLIPS = 12
MIN_SPREAD_MS = 100
MAX_SETTLE_MS = 2
SMALL_SAMPLE = 40
MAX_MEMORY = 4e9
ROW_BYTES = 200  # peak of pvlat.read() per row, on top of twice the file size
FIELDS = ["event", "polarity", "ref_t_s", "ref_frame", "dut_t_s", "dut_frame", "delay_ms",
          "ref_contrast", "dut_contrast", "gap"]


def die(msg):
    print("g2g_samples: %s" % msg, file=sys.stderr)
    sys.exit(2)


def check_size(paths):
    need = lines = 0
    for path in paths:
        with open(path, "rb") as f:
            n = sum(block.count(b"\n") for block in iter(lambda: f.read(1 << 20), b""))
            need += 2 * f.tell() + ROW_BYTES * n
            lines += n
    if need > MAX_MEMORY:
        raise ValueError("%d lines need about %.1f GB of memory, the limit is %.1f GB: "
                         "split the capture or sample more slowly" % (lines, need / 1e9, MAX_MEMORY / 1e9))


def settle_error(trace, times, flips, step):
    """How far the flips' 50 % points move, in seconds, once the levels are the settled ones.

    edges_timed takes its levels 20 to 80 ms from the edge, too early for a slow panel. Here each
    level is the 90th or 10th percentile of the whole time between two flips.
    """
    if not flips:
        return 0.0
    ends = [0, *(e["frame"] for e in flips), len(trace)]
    states = [-flips[0]["pol"], *(e["pol"] for e in flips)]
    levels = [percentile(trace[a:b], 90 if pol == 1 else 10) for a, b, pol in zip(ends, ends[1:], states)]
    at = [times[0], *(e["t"] for e in flips), times[-1]]
    moved = {1: [], -1: []}
    for i, e in enumerate(flips):
        mid, pol = (levels[i] + levels[i + 1]) / 2, e["pol"]
        first, here, last = (bisect.bisect_left(times, t) for t in
                             ((at[i] + e["t"]) / 2, e["t"], (e["t"] + at[i + 2]) / 2))
        early = sum((v - mid) * pol >= 0 for v in trace[first:here])
        late = sum((v - mid) * pol < 0 for v in trace[here:last])
        moved[pol].append((late - early) * step)
    return max(abs(statistics.median(m)) for m in moved.values() if m)


def flips_in(ch, channel, pwm_s):
    """(flips, indices of the samples that end a flip in a gap, median sample interval, settle_error)"""
    times, trace = channel.times, channel.values
    if len(times) < 2:
        raise ValueError("%s has %d samples" % (ch, len(times)))
    steps = sorted(b - a for a, b in zip(times, itertools.islice(times, 1, None)))
    step = steps[len(steps) // 2]
    del steps
    if step <= 0:
        raise ValueError("%s has the same time on most samples" % ch)
    if step > 1 / MIN_RATE_HZ + TIME_EPS_S:
        raise ValueError("%s is sampled at %.0f Hz, at least %d is needed" % (ch, 1 / step, MIN_RATE_HZ))
    gaps = [(a, b) for a, b in zip(times, itertools.islice(times, 1, None)) if b - a > GAP_STEPS * step]
    if pwm_s > 0:
        trace = envelope(trace, times, pwm_s)
    flips, in_gap = edges_timed(trace, times, channel=ch), set()
    settle = settle_error(trace, times, flips, step)
    for e in flips:
        # The envelope moves a rise earlier and a fall later by half its window
        seen, e["t"] = e["t"], e["t"] + e["pol"] * pwm_s / 2
        if any(a <= max(seen, e["t"]) and min(seen, e["t"]) <= b for a, b in gaps):
            in_gap.add(e["frame"])
    return flips, in_gap, step, settle


def one_clock(caps, holder):
    """The clock domain of both channels. holder maps a channel with data to its file.

    A domain names a kind of clock. Two files also need proof that it is the same clock.
    """
    domains = {ch: caps[path].domain(ch) for ch, path in holder.items()}
    if len(set(domains.values())) > 1:
        raise ValueError("clock domains differ: ref %(ref)s, dut %(dut)s" % domains)
    domain = next(iter(domains.values()), None)
    if len(set(holder.values())) > 1:
        ref, dut = (caps[holder[ch]].meta for ch in ("ref", "dut"))
        same = lambda key: ref.get(key) and ref.get(key) == dut.get(key)
        pc = domain.startswith("pc-monotonic:")
        two_boots = pc and ref.get("boot") and dut.get("boot") and not same("boot")
        if two_boots or not same("recording") and not (pc and same("boot")):
            raise ValueError("the two files may not share a clock: that takes a PC clock with the same boot=, or the "
                             "same recording=. ref has boot %s, recording %s; dut has boot %s, recording %s"
                             % tuple(m.get(key) or "none" for m in (ref, dut) for key in ("boot", "recording")))
    return domain


def clock_error(caps):
    """(the largest clock_error_us_max of the samples files or None, whether each has one)"""
    errors = []
    texts = [cap.meta.get("clock_error_us_max") for cap in caps.values() if cap.kind == "samples"]
    for text in texts:
        if text is not None:
            try:
                errors.append(float(text))
            except ValueError:
                errors.append(math.nan)
            if not 0 <= errors[-1] < math.inf:
                raise ValueError("clock_error_us_max=%s is not a number of us" % text)
    return max(errors, default=None), len(errors) == len(texts)


def paired(caps, a):
    """(rows, summary) of one or two samples or events files"""
    holder, flips, in_gap = {}, {"ref": [], "dut": []}, {"ref": set(), "dut": set()}
    step, settle = [], {}
    for path, cap in caps.items():
        # domain() raises for a channel without rows, so only channels with data count
        for ch in cap.channels or sorted({e["channel"] for e in cap.events}):
            if ch in holder:
                raise ValueError("%s is in both %s and %s" % (ch, holder[ch], path))
            holder[ch] = path
    for ch in flips:
        if ch not in holder and all(cap.kind == "samples" for cap in caps.values()):
            raise ValueError("no %s channel in %s" % (ch, ", ".join(caps)))
    domain = one_clock(caps, holder)
    for ch, path in holder.items():
        cap = caps[path]
        if cap.kind == "samples":
            flips[ch], in_gap[ch], dt, moved = flips_in(ch, cap.channels[ch], a.pwm_window_ms / 1000)
            step.append(dt)
            settle[ch] = moved * 1000
        else:
            flips[ch] = [e for e in cap.events if e["channel"] == ch]
    rows, _, matched, unpaired = pair_rows(flips["ref"], flips["dut"], a.max_lag / 1000, a.window / 1000)
    for r in rows:
        r["gap"] = "+".join(ch for ch in ("ref", "dut") if r[ch + "_frame"] in in_gap[ch])
    meta = [caps[path].meta for path in holder.values()]
    error, checked = clock_error(caps)
    intervals = [(q["t"] - p["t"]) * 1000 for p, q in zip(flips["ref"], flips["ref"][1:])]
    return rows, {
        "domain": domain, "boot": meta[0].get("boot") if meta else None,
        "clock_error_us_max": error, "clock_checked": checked,
        "resolution_ms": max(step) * 1000 if step else None, "settle_error_ms": settle,
        "interval_ms": {"p10": percentile(intervals, 10), "p90": percentile(intervals, 90)} if intervals else None,
        "flips_ref": len(flips["ref"]), "flips_dut": len(flips["dut"]),
        "matched": matched, "matched_share": matched / len(rows) if rows else 0.0,
        "unpaired_ref": unpaired,
        "unpaired_dut": len(flips["dut"]) - (len(rows) - unpaired),
        "flips_in_gaps": {ch: len(s) for ch, s in in_gap.items()},
        "gap_share": sum(1 for r in rows if r["gap"]) / len(rows) if rows else 0.0}


def summary(rows):
    """stats() of the delays, with the unmatched flips as later than any other. Mean and sd need them all."""
    delays = [r["delay_ms"] for r in rows if r["delay_ms"] != ""]
    out = {"n": len(delays), "unmatched": len(rows) - len(delays), "over_ms": None,
           **dict.fromkeys(("mean", "sd", "min", "p50", "p95", "max")), **stats(delays)}
    if delays and out["unmatched"]:
        ranked = delays + [math.inf] * out["unmatched"]
        for name, q in (("p50", 50), ("p95", 95), ("max", 100)):
            v = percentile(ranked, q)
            out[name] = v if math.isfinite(v) else None
        out.update(mean=None, sd=None, over_ms=max(delays))
    return out


def change_ms(rows, medians):
    """How much the delay changes over the run, beyond its scatter: the larger of drift_ms and step_ms."""
    at = [r["event"] if r["ref_t_s"] == "" else r["ref_t_s"] for r in rows]
    delays = [NEVER if r["delay_ms"] == "" else r["delay_ms"] - medians[r["polarity"]] for r in rows]
    return max(drift_ms(at, delays), step_ms(delays))


def drift_ms(at, delays):
    """Compares confidence intervals (2.5 sigma, by rank) of the median delay in equal slices of time."""
    n = max(2, min(SLICES, len(delays) // 8))
    slices = [[] for _ in range(n)]
    for d, t in zip(delays, at):
        slices[min(n - 1, int((t - at[0]) / ((at[-1] - at[0]) or 1) * n))].append(d)
    bounds = []
    for k, s in enumerate(slices):
        if s:
            s.sort()
            half, mid = 2.5 * math.sqrt(len(s)) / 2, (len(s) - 1) / 2
            bounds.append((k, s[max(0, math.floor(mid - half))], s[min(len(s) - 1, math.ceil(mid + half))]))
    # A drift reaches further than the middles of the slices
    return max((lo - hi) * (n / (n - 1) if {j, k} == {0, n - 1} else 1)
               for j, lo, _ in bounds for k, _, hi in bounds)


def slope(rows, medians):
    """(how much the delay grows from the first to the last flip in ms, its error or None, those seconds)

    The growth is the median slope between any two flips (Theil-Sen): a least-squares line follows a
    few late flips and would refuse good runs. The error is Sen's confidence interval, by rank. It is
    None where the flips can't give one.
    """
    flips = [(r["ref_t_s"], r["delay_ms"] - medians[r["polarity"]]) for r in rows if r["delay_ms"] != ""]
    flips = flips[::math.ceil(len(flips) / SLOPE_FLIPS)]
    slopes = sorted((e - d) / (u - t) for (t, d), (u, e) in itertools.combinations(flips, 2) if u > t)
    if not slopes:
        return None, None, 0.0
    n, span = len(flips), flips[-1][0] - flips[0][0]
    middle = statistics.median(slopes)
    rank = math.floor((len(slopes) - SIGMAS * math.sqrt(n * (n - 1) * (2 * n + 5) / 18)) / 2)
    delays = [d for _, d in flips]
    if rank < 0 or percentile(delays, 90) - percentile(delays, 10) > MAX_CHANGE_MS and tied(delays) > MAX_TIED:
        return middle * span, None, span
    return middle * span, max(slopes[-1 - rank] - middle, middle - slopes[rank]) * span, span


def tied(delays):
    """The share of the pairs with the same delay. In whole frames most pairs can be, and the median
    slope is then 0 whatever the drift."""
    counts = collections.Counter(round(d, 1) for d in delays)
    return sum(k * (k - 1) for k in counts.values()) / (len(delays) * (len(delays) - 1))


def step_ms(delays):
    """Compares the median delay of WINDOW_FLIPS flips in a row with that of the rest of the run.

    It finds a step too near an end for drift_ms. The scatter is the usual one within a window:
    unlike that of the whole run, a step hardly changes it. Unmatched flips count only at the two
    ends, where a step leaves nothing else. Anywhere else a few can be close together by chance.
    """
    matched = [d for d in delays if d != NEVER]
    if len(matched) < 2 * WINDOW_FLIPS:
        return 0.0
    moved, scatter = [], []
    windows = [(delays, 0), (delays, len(delays) - WINDOW_FLIPS)]
    windows += [(matched, i) for i in range(0, len(matched) - WINDOW_FLIPS + 1, WINDOW_FLIPS // 2)]
    for run, i in windows:
        window = run[i:i + WINDOW_FLIPS]
        moved.append(abs(statistics.median(window) - statistics.median(run[:i] + run[i + WINDOW_FLIPS:])))
        scatter.append(percentile(window, 90) - percentile(window, 10))
    return max(moved) - statistics.median(scatter)


def reasons(js, used, a):
    """Why the capture can't support a latency."""
    out = []
    parts = [js["rise"], js["fall"]] if "matched" in js else [js["delay"]]
    if "matched" in js:
        if (js["clock_error_us_max"] or 0) > MAX_CLOCK_ERROR_US:
            out.append("the sensor's clock is only good to %.1f us, at most %d is allowed"
                       % (js["clock_error_us_max"], MAX_CLOCK_ERROR_US))
        if js["matched_share"] < MIN_SHARE:
            out.append("only %.0f%% of the reference flips match, at least %.0f%% must"
                       % (js["matched_share"] * 100, MIN_SHARE * 100))
        if js["gap_share"] > MAX_GAP_SHARE:
            out.append("%.0f%% of the reference flips are in gaps between samples, at most %.0f%% may be"
                       % (js["gap_share"] * 100, MAX_GAP_SHARE * 100))
        for ch, moved in js["settle_error_ms"].items():
            # Edges are timed between samples, but under 100/s not to 2 ms
            if moved > (MAX_SETTLE_MS if js["resolution_ms"] <= 10 + TIME_EPS_S * 1000 else js["resolution_ms"]):
                out.append("the %s screen is too slow: its level still moves 20 to 80 ms after a flip, "
                           "and times are off by about %.0f ms" % (ch, moved))
        spread = js["interval_ms"]
        if spread and spread["p90"] - spread["p10"] < MIN_SPREAD_MS:
            out.append("the flips are evenly spaced, so a delay %.0f ms longer fits as well: use random intervals"
                       % (spread["p10"] + spread["p90"]))
    if js["delay"]["n"] < a.min_pairs:
        out.append("%d pairs, fewer than %d" % (js["delay"]["n"], a.min_pairs))
    if any(p["p50"] is None for p in parts):
        out.append("a median is unknown: too few rises or falls match")
        return out
    if min(p["p50"] for p in parts) < 0:
        out.append("the delay is negative: are ref and dut swapped?")
    elif "matched" not in js and not 1 <= js["delay"]["p50"] <= 2000:
        out.append("a median delay of %g ms: is the file really in ms?" % js["delay"]["p50"])
    medians = {"rise": js["rise"]["p50"], "fall": js["fall"]["p50"], "": js["delay"]["p50"]}
    if "matched" in js:
        js["slope_ms"], js["slope_error_ms"], js["slope_span_s"] = slope(used, medians)
        # An error over the limit can't tell a good run from a drift
        js["drift_checked"] = js["slope_error_ms"] is not None and js["slope_error_ms"] <= MAX_CHANGE_MS
    if change_ms(used, medians) > MAX_CHANGE_MS:
        out.append("the delay changes by more than %d ms during the run: a clock stepped or drifts, "
                   "or the latency itself changed" % MAX_CHANGE_MS)
    elif js["slope_error_ms"] is not None and \
            abs(js["slope_ms"]) > MAX_CHANGE_MS + (0 if js["drift_checked"] else js["slope_error_ms"]):
        out.append("the delay changes steadily by %.1f +-%.1f ms over the run, at most %d: a clock drifts, "
                   "or the latency itself changed" % (js["slope_ms"], js["slope_error_ms"], MAX_CHANGE_MS))
    return out


def report(rows, js, a):
    """The lines for stdout; completes js."""
    used = [r for r in rows if not r["gap"]]
    for name, pols in (("delay", ("rise", "fall", "")), ("rise", ("rise",)), ("fall", ("fall",))):
        js[name] = summary([r for r in used if r["polarity"] in pols])
    res = js.get("resolution_ms")

    def ms(v, over=None):
        if v is None:
            return "-" if over is None else "over " + ms(over)
        return "%.1f" % v if not res else "%.*f" % (1 if res < 1 else 0, round(v / res) * res)

    out = ["input        %s, clock %s, time resolution %s"
           % (js["source"], js["domain"] or "none", "%.1f ms" % res if res else "not given")]
    if "matched" in js:
        out.append("flips        reference %(flips_ref)d, device %(flips_dut)d; matched %(matched)d; "
                   "unpaired reference %(unpaired_ref)d, device %(unpaired_dut)d" % js)
        gaps = sum(js["flips_in_gaps"].values())
        if gaps:
            out.append("warning      %d flips fall in a gap between samples; their delays are left out" % gaps)
        low = sum(1 for r in used if r["dut_contrast"] != "" and r["dut_contrast"] < 0.5)
        if low:
            out.append("warning      %d device flips with under 50%% of the usual contrast" % low)
        if not js["clock_checked"]:
            out.append("warning      sensor clock not checked: no clock_error_us_max in a samples file")
    js.update(slope_ms=None, slope_error_ms=None, slope_span_s=None, drift_checked=False)
    js["failed"] = reasons(js, used, a)
    js["not_checked"] = [what for what, key in (("sensor clock", "clock_checked"), ("slow drift", "drift_checked"))
                         if not js[key]]
    js["verdict"] = "refused" if js["failed"] else "not checked" if js["not_checked"] else "ok"
    js["latency_ms"] = None
    if js["failed"]:
        # Not where a reader looks for a result
        js["diagnostic"] = {name: js[name] for name in ("delay", "rise", "fall")}
        js.update(dict.fromkeys(js["diagnostic"]))
        return out + ["FAIL         " + reason for reason in js["failed"]]
    if not js["drift_checked"]:
        out.append("warning      slow drift not checked: " + (
            "no times" if "matched" not in js else "the flips can't show one" if js["slope_error_ms"] is None else
            "%.1f +-%.1f ms over %.0f s of flips: record longer" % (js["slope_ms"], js["slope_error_ms"], js["slope_span_s"])))
    if js["delay"]["n"] < SMALL_SAMPLE:
        out.append("warning      small sample: %d delays" % js["delay"]["n"])
    for name in ("delay", "rise", "fall"):
        d = js[name]
        if d["n"]:
            out.append("%-12s n=%-4d p50 %s  p95 %s  min %s  max %s  mean %s  sd %s ms" % (
                name, d["n"], ms(d["p50"]), ms(d["p95"], d["over_ms"]), ms(d["min"]), ms(d["max"], d["over_ms"]),
                ms(d["mean"]), ms(d["sd"])))
    if "matched" in js:
        js["latency_ms"], how = (js["rise"]["p50"] + js["fall"]["p50"]) / 2, "mean of the rise and fall p50"
    else:
        js["latency_ms"], how = js["delay"]["p50"], "p50"
    unchecked = "; NOT CHECKED: " + ", ".join(js["not_checked"]) if js["not_checked"] else ""
    out.append("latency      %s ms (%s; %d of %d flips unmatched%s)"
               % (ms(js["latency_ms"]), how, js["delay"]["unmatched"], len(used), unchecked))
    return out


def write_outputs(a, rows, js, lines):
    if a.csv:
        with open(a.csv, "w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=FIELDS)
            w.writeheader()
            w.writerows(rows)
    if a.json:
        with open(a.json, "w") as f:
            json.dump(js, f, indent=1)
    if a.log:
        with open(a.log, "w") as f:
            f.write("\n".join(lines) + "\n")
            for r in rows:
                note = "unpaired" if r["delay_ms"] == "" else "in a gap (%s)" % r["gap"] if r["gap"] else ""
                if note:
                    f.write("event %d %s at %.3f s: %s\n" % (r["event"], r["polarity"], r["ref_t_s"], note))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("inputs", nargs="+", metavar="INPUT")
    ap.add_argument("--max-lag", type=float, default=1000, help="largest delay searched, ms (default 1000)")
    ap.add_argument("--window", type=float, default=150, help="how far a delay may be from the usual one, ms (default 150)")
    ap.add_argument("--min-pairs", type=int, default=10, help="fewest delays for a result (default 10)")
    ap.add_argument("--pwm-window-ms", type=float, default=0, help="PWM envelope, one backlight period or more (default off)")
    ap.add_argument("--csv", help="per-event CSV")
    ap.add_argument("--json", help="summary JSON")
    ap.add_argument("--log", help="the summary and each unpaired or unmeasured reference flip")
    a = ap.parse_args(argv)
    try:
        if not (0 < a.max_lag < math.inf and 0 < a.window < math.inf and 0 <= a.pwm_window_ms < math.inf
                and a.min_pairs > 0):
            raise ValueError("--max-lag, --window and --min-pairs must be above 0, --pwm-window-ms 0 or more")
        if len(a.inputs) > 2:
            raise ValueError("at most two files, one per channel")
        check_size(a.inputs)
        caps = {path: pvlat.read(path) for path in a.inputs}
        source = "+".join(sorted({cap.meta["source"] for cap in caps.values()}))
        if any(cap.kind == "delays" for cap in caps.values()):
            if len(caps) > 1:
                raise ValueError("a delays file goes alone")
            delays = caps[a.inputs[0]].delays
            rows = [{**dict.fromkeys(FIELDS, ""), "event": i, "delay_ms": d} for i, d in enumerate(delays)]
            js = {"source": source, "domain": None, "clock_checked": False}
        else:
            rows, js = paired(caps, a)
            js = {"source": source, **js}
        lines = report(rows, js, a)
        write_outputs(a, rows, js, lines)
    except (ValueError, OSError) as e:
        # Results of an earlier run must not pass for this one's
        inputs = [os.path.realpath(path) for path in a.inputs]
        for path in (a.csv, a.json, a.log):
            if path and os.path.isfile(path) and os.path.realpath(path) not in inputs:
                os.unlink(path)
        die(e)
    print("\n".join(lines))
    return 1 if js["failed"] else 0


if __name__ == "__main__":
    sys.exit(main())
