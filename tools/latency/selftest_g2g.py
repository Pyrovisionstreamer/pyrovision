#!/usr/bin/env python3
"""Accuracy test of g2g_analyze.py on synthetic videos (synth_g2g.py) with known delays.

    selftest_g2g.py WORKDIR [--duration 60] [--keep] [--only N ...]

Per case: generate a video, analyse it, compare every paired event with the ground truth
(error = measured - true delay). A case passes when every event is paired, the mean error is
within 1 ms and the p95 of |error| within 3.5 ms. The videos (a few MB each) are deleted unless
--keep. The last line is PASS n/n or FAIL k/n (k cases failed); exit status 0 or 1.

PV_SELFTEST_BIAS_MS is added to every measured delay, to prove that a wrong delay fails.
"""
import argparse
import csv
import json
import os
import statistics
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
BIAS_MS = float(os.environ.get("PV_SELFTEST_BIAS_MS", "0"))
# The worst values in docs/design/latency-measurement.md section 2 are 0.72 and 3.00
MEAN_MS, P95_MS = 1.0, 3.5

# name, synth args, analyze args
CASES = [
    ("baseline 47.3 ms", [], []),
    ("no TV backlight PWM", ["--pwm-off", "0"], []),
    ("short exposure 0.5 ms", ["--exposure-ms", "0.5"], []),
    ("long delay 180 ms (A4-like)", ["--base-ms", "180", "--jitter-ms", "8"], []),
    ("TV on the left", ["--swap"], []),
    ("variable frame timestamps", ["--vfr"], []),
    ("slow-motion tag 30 fps", ["--tag-fps", "30"], ["--capture-fps", "240"]),
    ("rolling shutter 4 ms, TV 40 px lower, uncorrected", ["--rs-ms", "4", "--tv-dy", "40"], []),
    ("rolling shutter 4 ms, TV 40 px lower, corrected", ["--rs-ms", "4", "--tv-dy", "40"], ["--rs-readout-ms", "4"]),
    ("heavy noise", ["--noise", "25"], []),
    ("dim TV (30..90 vs PC 15..235)", ["--tv-levels", "30,90"], []),
    ("input mode presses", ["--press", "{press}"], ["--press", "{press}"]),
]


def pct(values, q):
    s = sorted(values)
    k = (len(s) - 1) * q / 100.0
    lo, hi = int(k), min(int(k) + 1, len(s) - 1)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def compare(truth, events):
    """Join the analyser's events (rows of its CSV) with truth, a list of (time, delay or None if
    never shown), on the time of the PC flip: the analyser numbers events by detection order.

    Returns (text, errors by polarity, whether exactly the shown flips are paired).
    """
    errs, joined, wrong = {1: [], -1: []}, [], 0
    for e in events:
        t = float(e["ref_t_s"])
        i = min(range(len(truth)), key=lambda k: abs(truth[k][0] - t))
        joined.append(i)
        if (e["delay_ms"] == "") != (truth[i][1] is None):
            wrong += 1
        elif e["delay_ms"] != "":
            errs[-1 if i % 2 else 1].append(float(e["delay_ms"]) + BIAS_MS - truth[i][1])
    every = errs[1] + errs[-1]
    text = "events %3d/%3d" % (len(every), sum(1 for _, d in truth if d is not None))
    if every:
        size = [abs(x) for x in every]
        text += "  err mean %+5.2f sd %4.2f p95|err| %4.2f max|err| %4.2f ms" % (
            statistics.fmean(every), statistics.pstdev(every), pct(size, 95), max(size))
    return text, errs, wrong == 0 and joined == list(range(len(truth)))


def print_table(rows):
    """rows are (number, name, result text, ok). Returns the exit status."""
    print("case  description                                        result (measured vs true)")
    for n, name, text, ok in rows:
        print("%2d    %-50s %s  %s" % (n, name, "ok  " if ok else "FAIL", text))
    failed = sum(1 for row in rows if not row[3])
    print("FAIL %d/%d" % (failed, len(rows)) if failed or not rows else "PASS %d/%d" % (len(rows), len(rows)))
    return 1 if failed or not rows else 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("workdir")
    ap.add_argument("--duration", type=float, default=60)
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--only", type=int, nargs="*", choices=range(len(CASES)), help="case numbers to run")
    a = ap.parse_args()
    os.makedirs(a.workdir, exist_ok=True)
    rows = []
    for n, (name, sargs, aargs) in enumerate(CASES):
        if a.only and n not in a.only:
            continue
        base = os.path.join(a.workdir, "case%d" % n)
        video, truth, out, press = base + ".mp4", base + "-truth.csv", base + "-events.csv", base + "-press.txt"
        sub = lambda args: [x.replace("{press}", press) for x in args]
        subprocess.run([sys.executable, os.path.join(HERE, "synth_g2g.py"), video, truth,
                        "--duration", str(a.duration), "--seed", str(n + 1)] + sub(sargs),
                       check=True, stdout=subprocess.DEVNULL)
        r = subprocess.run([sys.executable, os.path.join(HERE, "g2g_analyze.py"), video, "--csv", out,
                            "--json", base + ".json"] + sub(aargs), capture_output=True, text=True)
        if r.returncode != 0:
            rows.append((n, name, "exit %d: %s" % (r.returncode, r.stderr.strip().splitlines()[-1]), False))
            continue
        with open(base + ".json") as f:
            summary = json.load(f)
        with open(truth) as f:
            true = [(float(x["pc_t_s"]), float(x["delay_ms"])) for x in csv.DictReader(f)]
        with open(out) as f:
            ev = list(csv.DictReader(f))
        line, errs, ok = compare(true, ev)
        errs = errs[1] + errs[-1]
        if errs:
            true_d = [d for _, d in true]
            meas_d = [float(e["delay_ms"]) for e in ev if e["delay_ms"] != ""]
            line += "  p50 %.1f vs %.1f  p95 %.1f vs %.1f" % (
                pct(meas_d, 50), pct(true_d, 50), pct(meas_d, 95), pct(true_d, 95))
            ok = ok and abs(statistics.fmean(errs)) <= MEAN_MS and pct([abs(x) for x in errs], 95) <= P95_MS
        if "press_to_ref" in summary:
            line += "  press->PC p50 %.1f ms" % summary["press_to_ref"]["p50"]
        rows.append((n, name, line, ok))
        if not a.keep:
            os.remove(video)
    return print_table(rows)


if __name__ == "__main__":
    sys.exit(main())
