#!/usr/bin/env python3
"""Accuracy test of g2g_samples.py on synthetic captures (synth_samples.py) with known delays.

    selftest_samples.py WORKDIR [--duration 30] [--only N ...]

An accuracy case passes when every flip the device showed is paired, no other is, and the errors
(measured - true delay) and the printed latency are within the limits. A refusal case passes when
g2g_samples.py gives the expected reason and exit status, and no latency. A known-error case is a
fault below the limits of g2g_samples.py: it passes when the latency is given and is off by what
the fault explains, so that a change to those limits shows here.
The last line is PASS n/n or FAIL k/n (k cases failed); exit status 0 or 1.
"""
import argparse
import csv
import json
import os
import statistics
import subprocess
import sys

from selftest_g2g import BIAS_MS, HERE, compare, pct, print_table

MEAN_MS, P95_MS = 0.3, 1.0
PWM_MEAN_MS, PWM_EACH_MS = 0.5, 1.5

TWO, EVENTS = ["--mode", "two-channel"], ["--mode", "dut-plus-events"]
PWM = ["--pwm-window-ms", "6"]
# name, synth args, g2g_samples args, and what to expect: None, a refusal (exit status, text) or a
# known error (least, most) of the latency in ms
CASES = [
    ("baseline 47.3 ms", TWO, [], None),
    # With two channels the envelope moves both alike, and a wrong correction would cancel
    ("PWM 200 Hz, flip events", EVENTS + ["--pwm-hz", "200"], PWM, None),
    ("long delay 180 ms, jitter 8", TWO + ["--base-ms", "180", "--jitter-ms", "8"], [], None),
    ("noise 0.03", TWO + ["--noise", "0.03"], [], None),
    ("dim device (0.05-0.3)", TWO + ["--dut-levels", "0.05,0.3"], [], None),
    ("device samples and flip events", EVENTS, [], None),
    ("10 kHz", TWO + ["--rate-hz", "10000"], [], None),
    ("20% of the flips lost", EVENTS + ["--lost", "0.2"], [], None),
    ("60% of the flips lost", EVENTS + ["--lost", "0.6"], [], (1, "of the reference flips match")),
    ("flips from another boot", EVENTS + ["--fault", "other-boot"], [], (2, "may not share a clock")),
    ("flips from another recording", EVENTS + ["--fault", "other-recording"], [], (2, "may not share a clock")),
    ("clock drift, 60 ms over the run", EVENTS + ["--drift-ms", "60"], [], (1, "the delay changes by more than 5 ms")),
    ("slow panel, time constant 80 ms", EVENTS + ["--rise-ms", "80", "--fall-ms", "80"], [],
     (1, "the dut screen is too slow")),
    # Half the drift
    ("clock drift, 4 ms over the run", EVENTS + ["--drift-ms", "4"], [], (0.5, 3.0)),
    # The levels are read before the panel has settled
    ("slow panel, time constant 25 ms", EVENTS + ["--rise-ms", "25", "--fall-ms", "25"], [], (-2.0, -0.4)),
]


def latency_of(delays):
    """The latency g2g_samples.py should print: the mean of the rise and fall medians, where a lost
    flip (None) counts as later than any other."""
    ranked = [sorted(float("inf") if d is None else d for d in delays[k::2]) for k in (0, 1)]
    return sum(statistics.median(r) for r in ranked) / 2


def refusal(r, js, want):
    """(result text, ok)"""
    code, text = want
    reason = next((ln for ln in (r.stderr + r.stdout).splitlines() if text in ln), "")
    latency = js and js["latency_ms"]
    ok = r.returncode == code and bool(reason) and latency is None and "\nlatency " not in r.stdout
    return "%s, exit %d, latency %s" % ("refused" if reason else "expected reason not given", r.returncode,
                                        latency), ok


def latency_error(js, truth):
    return js["latency_ms"] + BIAS_MS - latency_of([d for _, d in truth])


def accuracy(js, truth, events, pwm):
    """(result text, ok)"""
    text, errs, ok = compare(truth, events)
    if not errs[1] or not errs[-1]:
        return text + "  no rise or no fall measured", False
    rise, fall = (statistics.fmean(errs[k]) for k in (1, -1))
    off = latency_error(js, truth)
    if pwm:
        # The envelope still moves rises and falls by up to 1.25 ms, half the dark phase, in
        # opposite directions. The mean of the two is the result; each alone has a wider limit.
        mean, limit = (rise + fall) / 2, PWM_MEAN_MS
        ok = ok and max(abs(rise), abs(fall)) <= PWM_EACH_MS
    else:
        mean, limit = statistics.fmean(errs[1] + errs[-1]), MEAN_MS
        ok = ok and pct([abs(x) for x in errs[1] + errs[-1]], 95) <= P95_MS
    lost = any(d is None for _, d in truth)
    # A 95th percentile that lands on a lost flip has no value
    ok = ok and (js["delay"]["p95"] is None) == lost
    return text + "  latency %+.2f" % off, ok and abs(mean) <= limit and abs(off) <= P95_MS


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("workdir")
    ap.add_argument("--duration", type=float, default=30)
    ap.add_argument("--only", type=int, nargs="*", choices=range(len(CASES)), help="case numbers to run")
    a = ap.parse_args()
    rows = []
    for n, (name, sargs, aargs, want) in enumerate(CASES):
        if a.only and n not in a.only:
            continue
        base = os.path.join(a.workdir, "case%d" % n)
        files = {k: os.path.join(base, k) for k in ("samples.csv", "events.csv", "truth.csv", "result.csv", "result.json")}
        subprocess.run([sys.executable, os.path.join(HERE, "synth_samples.py"), base, "--duration", str(a.duration),
                        "--seed", str(n + 1), *sargs], check=True)
        inputs = [files["samples.csv"]] + ([files["events.csv"]] if EVENTS[1] in sargs else [])
        for k in ("result.csv", "result.json"):
            if os.path.exists(files[k]):
                os.remove(files[k])
        r = subprocess.run([sys.executable, os.path.join(HERE, "g2g_samples.py"), *inputs, *aargs,
                            "--csv", files["result.csv"], "--json", files["result.json"]], capture_output=True, text=True)
        js = None
        if os.path.exists(files["result.json"]):
            with open(files["result.json"]) as f:
                js = json.load(f)
        if want and isinstance(want[1], str):
            result = refusal(r, js, want)
        elif r.returncode != 0:
            result = "exit %d: %s" % (r.returncode, (r.stderr + r.stdout).strip().splitlines()[-1]), False
        else:
            with open(files["truth.csv"]) as t, open(files["result.csv"]) as e:
                truth = [(float(x["pc_t_s"]), float(x["delay_ms"]) if x["delay_ms"] else None) for x in csv.DictReader(t)]
                if want:
                    off = latency_error(js, truth)
                    result = "latency %+.2f, expected %+.1f to %+.1f" % (off, *want), want[0] <= off <= want[1]
                else:
                    result = accuracy(js, truth, list(csv.DictReader(e)), bool(aargs))
        rows.append((n, name, *result))
    return print_table(rows)


if __name__ == "__main__":
    sys.exit(main())
