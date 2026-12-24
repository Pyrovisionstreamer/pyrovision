#!/usr/bin/env python3
"""Synthetic light-sensor captures of the latency pattern, with known delays.

    synth_samples.py OUTDIR --mode two-channel|dut-plus-events [--rate-hz 2000] [--duration 30]
                     [--base-ms 47.3] [--jitter-ms 1.5] [--rise-ms 2] [--fall-ms 5] [--pwm-hz 0]
                     [--noise 0.005] [--dut-levels 0.1,0.7] [--lost 0]
                     [--drift-ms 0] [--fault other-boot|other-recording] [--seed 1]

The delay model is synth_g2g.py's: PC flips at random 300-700 ms intervals on a 165 Hz grid, shown
on the device after base + U(0, 1/60 s) + N(0, jitter) at the next 60 Hz vsync, then an
exponential rise or fall. --pwm-hz turns the backlight off for half of each cycle. --lost is the
share of the flips that the device never shows, in pairs: a black or white phase goes missing.

OUTDIR gets samples.csv, for dut-plus-events also events.csv (when the PC drew each flip), and
truth.csv: event,pc_t_s,delay_ms, both at the 50 % level. delay_ms is empty for a lost flip.

--drift-ms needs dut-plus-events: how far the sensor's clock runs ahead of the PC's by the end.
truth.csv keeps the PC's times.

--fault needs dut-plus-events. Its flip times come from another boot or another recording, whose
clock is 200 ms ahead: subtracting them gives a believable, wrong delay.
"""
import argparse
import csv
import math
import os
import random

import pvlat

PC = "pc-monotonic:0a1b2c3d"
REF_LEVELS, REF_TAU_S = (0.05, 0.95), 0.001
FAULT_SHIFT_S = 0.2


def waveform(times, flips, levels, taus, rnd, noise, pwm_hz=0):
    """Brightness at times. flips are (time, polarity), alternating from dark; taus are rise, fall."""
    lo, hi = levels
    out, i, start, pol = [], 0, -1e9, -1
    for t in times:
        while i < len(flips) and flips[i][0] <= t:
            start, pol = flips[i]
            i += 1
        left = math.exp((start - t) / taus[0 if pol == 1 else 1])
        u = 1 - left if pol == 1 else left
        if pwm_hz and t * pwm_hz % 1 >= 0.5:
            u = 0
        out.append(lo + (hi - lo) * u + rnd.gauss(0, noise))
    return out


def lost_flips(n, share):
    """Indices of the flips to lose: whole pairs, spread evenly."""
    pairs = [k for k in range(n // 2) if int((k + 1) * share) > int(k * share)]
    return {i for k in pairs for i in (2 * k, 2 * k + 1)}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("outdir")
    ap.add_argument("--mode", choices=("two-channel", "dut-plus-events"), required=True)
    ap.add_argument("--rate-hz", type=float, default=2000)
    ap.add_argument("--duration", type=float, default=30)
    ap.add_argument("--base-ms", type=float, default=47.3)
    ap.add_argument("--jitter-ms", type=float, default=1.5)
    ap.add_argument("--rise-ms", type=float, default=2, help="time constant of the device's rise")
    ap.add_argument("--fall-ms", type=float, default=5, help="time constant of the device's fall")
    ap.add_argument("--pwm-hz", type=float, default=0)
    ap.add_argument("--noise", type=float, default=0.005, help="sd, as a share of full scale")
    ap.add_argument("--dut-levels", default="0.1,0.7", help="the device's dark and bright level")
    ap.add_argument("--lost", type=float, default=0)
    ap.add_argument("--drift-ms", type=float, default=0)
    ap.add_argument("--fault", choices=("other-boot", "other-recording"))
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    if (a.fault or a.drift_ms) and a.mode != "dut-plus-events":
        ap.error("--fault and --drift-ms need --mode dut-plus-events")
    rnd = random.Random(a.seed)
    os.makedirs(a.outdir, exist_ok=True)

    pc, t = [], 0.4
    while t < a.duration - 1:
        pc.append(math.ceil(t * 165) / 165)
        t = pc[-1] + rnd.uniform(0.3, 0.7)
    phase, dut = rnd.uniform(0, 1 / 60), []
    for t in pc:
        t += a.base_ms / 1000 + rnd.uniform(0, 1 / 60) + rnd.gauss(0, a.jitter_ms / 1000)
        dut.append(phase + math.ceil((t - phase) * 60) / 60)
    pol = [-1 if i % 2 else 1 for i in range(len(pc))]
    lost = lost_flips(len(pc), a.lost)
    shown = [(t, p) for i, (t, p) in enumerate(zip(dut, pol)) if i not in lost]

    taus = (a.rise_ms / 1000, a.fall_ms / 1000)
    two = a.mode == "two-channel"
    ref_half = REF_TAU_S * math.log(2) if two else 0
    with open(os.path.join(a.outdir, "truth.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["event", "pc_t_s", "delay_ms"])
        for i, (p, q) in enumerate(zip(pc, dut)):
            half = q + taus[i % 2] * math.log(2)
            w.writerow([i, "%.6f" % (p + ref_half), "" if i in lost else "%.4f" % ((half - p - ref_half) * 1000)])

    times = [i / a.rate_hz for i in range(int(a.duration * a.rate_hz))]
    channels = {}
    if two:
        channels["ref"] = waveform(times, list(zip(pc, pol)), REF_LEVELS, (REF_TAU_S, REF_TAU_S), rnd, a.noise)
    channels["dut"] = waveform(times, shown, [float(x) for x in a.dut_levels.split(",")], taus, rnd, a.noise, a.pwm_hz)

    if a.drift_ms:
        times = [t * (1 + a.drift_ms / 1000 / a.duration) for t in times]

    # Two recordings of one PC boot do share a clock, so other-recording is a sensor's own clock
    if a.fault == "other-recording":
        domain, proof, other = "device:synth", {"recording": "aaaa0001"}, {"recording": "aaaa0002"}
    else:
        domain, proof = PC, {"boot": "aaaa0001"}
        other = {"boot": "aaaa0002"} if a.fault else proof
    pvlat.write_samples(os.path.join(a.outdir, "samples.csv"),
                        {"source": "synthetic", **{"domain." + ch: domain for ch in channels}, **proof}, times, channels)
    if not two:
        shift = FAULT_SHIFT_S if a.fault else 0
        pvlat.write_events(os.path.join(a.outdir, "events.csv"), {"source": "synthetic", "domain.ref": domain, **other},
                           [{"channel": "ref", "t": t - shift, "pol": p} for t, p in zip(pc, pol)])


if __name__ == "__main__":
    main()
