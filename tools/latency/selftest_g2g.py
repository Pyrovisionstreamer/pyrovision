#!/usr/bin/env python3
"""Accuracy test of g2g_analyze.py on synthetic videos (synth_g2g.py) with known delays.

    selftest_g2g.py WORKDIR [--duration 60] [--keep]

Per case: generate a video, analyse it, compare every paired event with the ground truth
(error = measured - true delay). The videos (a few MB each) are deleted unless --keep.
"""
import argparse
import csv
import json
import os
import statistics
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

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


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("workdir")
    ap.add_argument("--duration", type=float, default=60)
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--only", type=int, nargs="*", help="case numbers to run")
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
            rows.append((n, name, "FAILED: " + r.stderr.strip().splitlines()[-1]))
            continue
        summary = json.load(open(base + ".json"))
        tr = {int(x["event"]): float(x["delay_ms"]) for x in csv.DictReader(open(truth))}
        ev = list(csv.DictReader(open(out)))
        # analysed events are numbered by detection order; join on the PC flip time
        truth_rows = list(csv.DictReader(open(truth)))
        tt = [float(x["pc_t_s"]) for x in truth_rows]
        errs, missing = [], 0
        for e in ev:
            if e["delay_ms"] == "":
                missing += 1
                continue
            t = float(e["ref_t_s"])
            i = min(range(len(tt)), key=lambda k: abs(tt[k] - t))
            errs.append(float(e["delay_ms"]) - tr[i])
        true_d = list(tr.values())
        meas_d = [float(e["delay_ms"]) for e in ev if e["delay_ms"] != ""]
        line = ("events %3d/%3d  err mean %+5.2f sd %4.2f p95|err| %4.2f max|err| %4.2f ms  "
                "p50 %.1f vs %.1f  p95 %.1f vs %.1f" % (
                    len(errs), len(tr), statistics.fmean(errs), statistics.stdev(errs),
                    pct([abs(x) for x in errs], 95), max(abs(x) for x in errs),
                    pct(meas_d, 50), pct(true_d, 50), pct(meas_d, 95), pct(true_d, 95)))
        if "press_to_ref" in summary:
            line += "  press->PC p50 %.1f ms" % summary["press_to_ref"]["p50"]
        rows.append((n, name, line))
        print("%2d %-50s %s" % rows[-1], flush=True)
        if not a.keep:
            os.remove(video)
    print()
    print("case  description                                        result (measured vs true)")
    for n, name, line in rows:
        print("%2d    %-50s %s" % (n, name, line))


if __name__ == "__main__":
    main()
