#!/usr/bin/env python3
"""Synthetic camera video of two screens running the latency pattern, with known delays.

Proves g2g_analyze.py without a camera: models a phone slow-motion video of the PC monitor and
the TV, and writes the per-event ground truth:

  - PC marker flips at random 300-700 ms intervals on a 165 Hz vsync grid.
  - The TV shows each flip after base + U(0, 1/60 s) (capture wait) + N(0, jitter), snapped
    to the next 60 Hz vsync with a random phase, then an exponential pixel response with
    separate rise and fall constants. The truth is the 50 % crossing on each screen.
  - The camera integrates each frame over its exposure (sub-frame brightness), optionally
    with a rolling shutter, VFR timestamps or a 30 fps slow-motion tag; the TV has a PWM
    backlight; levels and gamma differ per screen; ffmpeg adds blur, noise and H.264.

    synth_g2g.py out.mp4 truth.csv [--base-ms 47.3] [--duration 60] [--exposure-ms 2.08]
                 [--rs-ms 0] [--tv-dy 0] [--swap] [--vfr] [--tag-fps 240] [--seed 1]
                 [--press presses.txt]
"""
import argparse
import bisect
import csv
import math
import random
import subprocess
import sys

W, H = 320, 180
CAP = 240.0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("truth")
    ap.add_argument("--base-ms", type=float, default=47.3, help="fixed part of the delay")
    ap.add_argument("--jitter-ms", type=float, default=1.5, help="sd of the random part besides the capture wait")
    ap.add_argument("--duration", type=float, default=60)
    ap.add_argument("--exposure-ms", type=float, default=2.08, help="camera exposure per frame (<= 4.17)")
    ap.add_argument("--rs-ms", type=float, default=0.0, help="rolling-shutter readout top->bottom")
    ap.add_argument("--tv-dy", type=int, default=0, help="move the TV marker down by this many pixels")
    ap.add_argument("--swap", action="store_true", help="TV on the left, PC on the right")
    ap.add_argument("--vfr", action="store_true", help="jittered (variable) frame timestamps")
    ap.add_argument("--tag-fps", type=float, default=CAP, help="container frame rate (30 = slow-motion tag)")
    ap.add_argument("--tau-rise-ms", type=float, default=2.0)
    ap.add_argument("--tau-fall-ms", type=float, default=5.0)
    ap.add_argument("--noise", type=int, default=10)
    ap.add_argument("--tv-levels", default="35,160", help="TV marker black,white in recorded values (dim TV: 30,90)")
    ap.add_argument("--pwm-off", type=float, default=0.25, help="fraction of each 200 Hz backlight cycle that is dimmed (0 = none)")
    ap.add_argument("--press", help="also write press frame numbers (input mode: press 20-60 ms before each PC flip)")
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    rnd = random.Random(a.seed)
    tv_lo, tv_hi = (float(x) for x in a.tv_levels.split(","))

    # PC flips on the 165 Hz grid; TV flips after the modelled delay on a 60 Hz grid
    lg, tvp, phase = 1 / 165.0, 1 / 60.0, rnd.uniform(0, 1 / 60.0)
    pc, t = [], 0.4
    while t < a.duration - 1.0:
        pc.append(math.ceil(t / lg) * lg)
        t = pc[-1] + rnd.uniform(0.3, 0.7)
    tv = []
    for T in pc:
        d = a.base_ms / 1000 + rnd.uniform(0, 1 / 60.0) + rnd.gauss(0, a.jitter_ms / 1000)
        tv.append(phase + math.ceil((T + d - phase) / tvp) * tvp)
    taus = (a.tau_rise_ms / 1000, a.tau_fall_ms / 1000)

    def level(flips, t, tau_up, tau_down):
        """0..1 drive of a marker whose flips (starting black) are at `flips`."""
        i = bisect.bisect_right(flips, t)
        if i == 0:
            return 0.0
        target = 1.0 if i % 2 == 1 else 0.0
        tau = tau_up if target == 1.0 else tau_down
        if tau <= 0:
            return target
        k = 1 - math.exp(-(t - flips[i - 1]) / tau)
        return (1 - target) + (2 * target - 1) * k

    with open(a.truth, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["event", "polarity", "pc_t_s", "tv_t_s", "delay_ms"])
        for i, (p, q) in enumerate(zip(pc, tv)):
            # recorded = lo + (hi - lo) * light^(1/2.2): the recorded half way is light
            # 0.5^2.2 = 0.218, reached 0.246 tau into a rise and 1.523 tau into a fall
            q50 = q + (taus[0] * -math.log(1 - 0.5 ** 2.2) if i % 2 == 0 else taus[1] * -math.log(0.5 ** 2.2))
            w.writerow([i, "rise" if i % 2 == 0 else "fall", "%.6f" % p, "%.6f" % q50, "%.4f" % ((q50 - p) * 1000)])

    # Layout: PC screen big and near, TV smaller and further
    pcx, tvx = (10, 175) if not a.swap else (175, 10)
    pc_scr, tv_scr = (pcx, 30, pcx + 140, 125), (tvx + 5, 45, tvx + 135, 125)
    pc_mk = (pcx + 15, 55, pcx + 55, 95)
    tv_mk = (tvx + 20, 61 + a.tv_dy, tvx + 48, 89 + a.tv_dy)
    digits = [(pcx + 80 + 12 * i, 70, pcx + 86 + 12 * i, 79) for i in range(4)]
    tv_digits = [(tvx + 70 + 9 * i, 72 + a.tv_dy, tvx + 74 + 9 * i, 79 + a.tv_dy) for i in range(4)]

    bg = bytearray([12]) * (W * H)
    for (x0, y0, x1, y1), v in ((pc_scr, 22), (tv_scr, 30)):
        for y in range(y0, y1):
            bg[y * W + x0:y * W + x1] = bytes([v]) * (x1 - x0)

    exp = a.exposure_ms / 1000
    sub = [exp * (s + 0.5) / 8 for s in range(8)]

    def tv_backlight(t):  # 200 Hz PWM: dimmed to 80 % for part of each cycle
        return 0.8 if (t * 200) % 1.0 >= 1.0 - a.pwm_off else 1.0

    def frame_time(k):
        return (k + (0.3 * math.sin(k * 0.7) if a.vfr else 0)) / CAP

    vf = "gblur=sigma=0.7,noise=alls=%d:allf=t" % a.noise
    if a.vfr:
        vf += ",setpts='(N+0.3*sin(N*0.7))/%g/TB'" % CAP
    cmd = ["ffmpeg", "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "%dx%d" % (W, H),
           "-framerate", "%g" % (CAP if a.vfr else a.tag_fps), "-i", "-", "-vf", vf,
           "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-g", "240", "-pix_fmt", "yuv420p",
           "-video_track_timescale", "240000", "-fps_mode", "passthrough", "-y", a.out]
    enc = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    nframes = int(a.duration * CAP)
    for k in range(nframes):
        tk = frame_time(k)
        fr = bytearray(bg)
        # PC: 15..235, gamma 1; digits change every monitor refresh
        for y in range(pc_mk[1], pc_mk[3]):
            t0 = tk + (y / H) * a.rs_ms / 1000
            v = sum(level(pc, t0 + s, 0, 0) for s in sub) / 8
            fr[y * W + pc_mk[0]:y * W + pc_mk[2]] = bytes([int(15 + 220 * v)]) * (pc_mk[2] - pc_mk[0])
        seed = int(tk * 165)
        for i, (x0, y0, x1, y1) in enumerate(digits):
            g = 40 + (seed * 7919 + i * 104729) % 150
            for y in range(y0, y1):
                fr[y * W + x0:y * W + x1] = bytes([g]) * (x1 - x0)
        # TV: --tv-levels, gamma 2.2, PWM backlight, pixel response
        for y in range(tv_mk[1], tv_mk[3]):
            t0 = tk + (y / H) * a.rs_ms / 1000
            v = sum(tv_backlight(t0 + s) * (tv_lo + (tv_hi - tv_lo) * level(tv, t0 + s, *taus) ** (1 / 2.2)) for s in sub) / 8
            fr[y * W + tv_mk[0]:y * W + tv_mk[2]] = bytes([min(255, int(v))]) * (tv_mk[2] - tv_mk[0])
        seed = int(tk * 60)
        for i, (x0, y0, x1, y1) in enumerate(tv_digits):
            g = 40 + (seed * 7919 + i * 104729) % 110
            for y in range(y0, y1):
                fr[y * W + x0:y * W + x1] = bytes([g]) * (x1 - x0)
        enc.stdin.write(fr)
    enc.stdin.close()
    if enc.wait() != 0:
        sys.exit("ffmpeg failed")

    if a.press:
        with open(a.press, "w") as f:
            for T in pc:
                p = T - rnd.uniform(0.02, 0.06)
                f.write("%d\n" % round(p * CAP))
    print("wrote %s (%d frames, %d events)" % (a.out, nframes, len(pc)))


if __name__ == "__main__":
    main()
