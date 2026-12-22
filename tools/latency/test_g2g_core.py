#!/usr/bin/env python3
"""Tests of g2g_core.py on synthetic marker traces with known flip times. No video needed:

    python3 tools/latency/test_g2g_core.py
"""
import bisect
import contextlib
import io
import json
import math
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import g2g_analyze  # noqa: E402
import g2g_core  # noqa: E402
import pvlat  # noqa: E402

RISE_S, FALL_S = 0.002, 0.005


def random_flips(duration, seed):
    """Alternating (time, polarity) flips 300-700 ms apart, like the pattern's marker."""
    rnd = random.Random(seed)
    out, t = [], 0.4
    while t < duration - 0.3:
        out.append((t, -1 if len(out) % 2 else 1))
        t += rnd.uniform(0.3, 0.7)
    return out


FLIPS_20S = random_flips(20, 1)


def half_crossing(pol):
    """Time from a flip to the 50 % level of its exponential."""
    return (RISE_S if pol == 1 else FALL_S) * math.log(2)


def square_wave(times, flips, lo, hi, rise_s, fall_s, noise, seed, pwm_hz=0):
    rnd = random.Random(seed)
    starts = [t for t, _ in flips]
    out = []
    for t in times:
        i = bisect.bisect_right(starts, t)
        if i == 0:
            u = 0.0
        else:
            start, pol = flips[i - 1]
            left = math.exp(-(t - start) / (rise_s if pol == 1 else fall_s))
            u = 1 - left if pol == 1 else left
        if pwm_hz and (t * pwm_hz) % 1.0 >= 0.5:
            u = 0.0
        out.append(lo + (hi - lo) * u + rnd.gauss(0, noise))
    return out


# Frozen copies of edges_timed and what it calls, as g2g_analyze.py had them at
# 0b50c479, with the windows in frames. The accuracy table in docs/design/latency-measurement.md
# was measured with them.
def frame_based_percentile(values, q):
    if not values:
        return float("nan")
    s = sorted(values)
    k = (len(s) - 1) * q / 100.0
    lo, hi = math.floor(k), math.ceil(k)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def frame_based_hysteresis(trace, lo, hi, low=0.3, high=0.7):
    span = hi - lo
    state = None
    edges = []
    for i, v in enumerate(trace):
        u = (v - lo) / span
        if state is None:
            if u > high:
                state = 1
            elif u < low:
                state = 0
            continue
        if state == 0 and u > high:
            state = 1
            edges.append((i, 1))
        elif state == 1 and u < low:
            state = 0
            edges.append((i, -1))
    return edges


def frame_based_edges_timed(trace, times, min_hold_s=0.1):
    lo, hi = frame_based_percentile(trace, 5), frame_based_percentile(trace, 95)
    raw = frame_based_hysteresis(trace, lo, hi)
    # drop flips that undo themselves faster than any marker state (glitches, reflections)
    clean = []
    for e in raw:
        if clean and times[e[0]] - times[clean[-1][0]] < min_hold_s and e[1] != clean[-1][1]:
            clean.pop()
            continue
        clean.append(e)
    out = []
    n = len(trace)
    for k, pol in clean:
        tk = times[k]
        before = [trace[j] for j in range(max(0, k - 40), k) if 0.020 <= tk - times[j] <= 0.080]
        after = [trace[j] for j in range(k, min(n, k + 40)) if 0.020 <= times[j] - tk <= 0.080]
        if not before:
            before = [trace[max(0, k - 3)]]
        if not after:
            after = [trace[min(n - 1, k + 2)]]
        b, a = statistics.median(before), statistics.median(after)
        if a == b:
            continue
        u = lambda j: (trace[j] - b) / (a - b)
        best = None
        for j in range(max(1, k - 12), min(n, k + 3)):
            if u(j - 1) < 0.5 <= u(j):
                if best is None or abs(j - k) < abs(best - k):
                    best = j
        if best is None:
            best = k
            frac = 0.0
        else:
            u0, u1 = u(best - 1), u(best)
            frac = (0.5 - u0) / (u1 - u0)
        t = times[best - 1] + frac * (times[best] - times[best - 1]) if best > 0 else times[best]
        out.append({"t": t, "pol": pol, "frame": k, "contrast": abs(a - b) / (hi - lo)})
    return out


class SameAsFrameBased(unittest.TestCase):
    def check(self, trace, times):
        new, old = g2g_core.edges_timed(trace, times), frame_based_edges_timed(trace, times)
        self.assertEqual(new, old)
        return new

    def test_same_as_frame_based_at_240fps(self):
        times = [i / 240 for i in range(240 * 20)]
        trace = square_wave(times, FLIPS_20S, 15, 235, RISE_S, FALL_S, noise=2.0, seed=3)
        self.assertEqual(len(self.check(trace, times)), len(FLIPS_20S))

    def test_same_with_microsecond_timestamps_and_noise(self):
        # ffprobe prints pts to 1 us, so frame k-12 can be a little over 50 ms before frame k
        times = [round(i / 240, 6) for i in range(240 * 20)]
        for seed in range(5):
            trace = square_wave(times, FLIPS_20S, 15, 235, 0.02, 0.03, noise=20.0, seed=seed)
            self.check(trace, times)

    def test_same_when_a_flip_has_no_plateau_on_one_side(self):
        # the plateaus need 20 ms; nearer to an end, single samples stand in for them
        for ms in range(4, 40):
            times = [i / 240 for i in range(240)]
            flips = [(ms / 1000, 1), (0.5, -1), (1 - ms / 1000, 1)]
            trace = square_wave(times, flips, 15, 235, RISE_S, FALL_S, noise=1.0, seed=ms)
            self.check(trace, times)

    def test_same_when_the_level_stalls_past_half(self):
        # passes 50 % at frame 51 and 70 % only at frame 62: the search has to look back 46 ms
        for start in range(200):
            times = [round((start + i) / 240, 6) for i in range(200)]
            got = self.check([0.0] * 51 + [60.0] * 11 + [100.0] * 138, times)
            self.assertEqual(got[0]["frame"], 62)
            self.assertLess(got[0]["t"], times[51])

    def test_pwm_window_off_by_default(self):
        times = [i / 240 for i in range(240 * 5)]
        trace = square_wave(times, random_flips(5, 2), 15, 235, RISE_S, FALL_S, noise=2.0, seed=7, pwm_hz=100)
        self.check(trace, times)


class KilohertzRates(unittest.TestCase):
    def test_edges_2khz_exponential(self):
        times = [i / 2000 for i in range(2000 * 20)]
        trace = square_wave(times, FLIPS_20S, 0.05, 0.9, RISE_S, FALL_S, noise=0.005, seed=4)
        got = g2g_core.edges_timed(trace, times)
        self.assertEqual(len(got), len(FLIPS_20S))
        for e, (t, pol) in zip(got, FLIPS_20S):
            self.assertEqual(e["pol"], pol)
            self.assertLess(abs(e["t"] - (t + half_crossing(pol))), 0.0002)
            self.assertAlmostEqual(e["contrast"], 1.0, delta=0.05)

    def test_slow_panel_at_2khz(self):
        # 30 ms response: the 50 % crossing is 15 ms (30 samples) before the 70 % one
        times = [i / 2000 for i in range(2000 * 20)]
        trace = square_wave(times, FLIPS_20S, 0.05, 0.9, 0.03, 0.03, noise=0.001, seed=8)
        got = g2g_core.edges_timed(trace, times)
        self.assertEqual(len(got), len(FLIPS_20S))
        for e, (t, _) in zip(got, FLIPS_20S):
            self.assertLess(abs(e["t"] - (t + 0.03 * math.log(2))), 0.003)

    def test_pwm_200hz_envelope(self):
        times = [i / 2000 for i in range(2000 * 20)]
        trace = square_wave(times, FLIPS_20S, 0.05, 0.9, RISE_S, FALL_S, noise=0.005, seed=5, pwm_hz=200)
        got = g2g_core.edges_timed(trace, times, pwm_window_s=0.006)
        self.assertEqual([e["pol"] for e in got], [pol for _, pol in FLIPS_20S])
        errs = {1: [], -1: []}
        for e, (t, pol) in zip(got, FLIPS_20S):
            errs[pol].append(e["t"] - (t + half_crossing(pol)))
        rise, fall = statistics.fmean(errs[1]), statistics.fmean(errs[-1])
        self.assertLess(abs(rise + fall) / 2, 0.0005)
        self.assertLess(abs(rise), 0.0035)
        self.assertLess(abs(fall), 0.0035)

    def test_envelope_is_a_centred_moving_max(self):
        times = [i / 1000 for i in range(60)]
        rnd = random.Random(6)
        trace = [rnd.random() for _ in times]
        want = [max(trace[max(0, i - 3):i + 4]) for i in range(60)]
        self.assertEqual(g2g_core.envelope(trace, times, 0.006), want)


def events(flips, delay=0.0):
    return [{"t": t + delay, "pol": pol, "frame": i, "contrast": 1.0} for i, (t, pol) in enumerate(flips)]


class Basics(unittest.TestCase):
    def test_stats_exact(self):
        s = g2g_core.stats([float(v) for v in range(20, 0, -1)])
        self.assertEqual((s["n"], s["min"], s["max"], s["mean"], s["p50"]), (20, 1, 20, 10.5, 10.5))
        self.assertAlmostEqual(s["p95"], 19.05)
        self.assertAlmostEqual(s["sd"], math.sqrt(35))

    def test_hysteresis_thresholds(self):
        self.assertEqual(g2g_core.hysteresis([0, 69, 71, 31, 29, 69, 71], 0, 100), [(2, 1), (4, -1), (6, 1)])

    def test_flat_trace_names_its_channel(self):
        times = [i / 240 for i in range(480)]
        with self.assertRaisesRegex(ValueError, "^dut trace is flat"):
            g2g_core.edges_timed([7.0] * 480, times, channel="dut")
        with self.assertRaisesRegex(ValueError, "flat"):  # bright for 2 % of the time
            g2g_core.edges_timed([7.0] * 470 + [200.0] * 10, times)

    def test_times_must_match_the_trace(self):
        with self.assertRaisesRegex(ValueError, "ref trace has 480 samples and 479 times"):
            g2g_core.edges_timed([0.0, 1.0] * 240, [i / 240 for i in range(479)], channel="ref")


def steady_flips(n, interval):
    return [(1 + i * interval, -1 if i % 2 else 1) for i in range(n)]


class PairRows(unittest.TestCase):
    def pair(self, ref, dut, **kw):
        """pair_rows, checking that each row holds its own flip: events carry their number in frame."""
        rows, lag, hits, unpaired = g2g_core.pair_rows(ref, dut, **kw)
        self.assertEqual(self.wrong(rows), [])
        self.assertEqual([r["polarity"] for r in rows], ["rise" if e["pol"] == 1 else "fall" for e in ref])
        return rows, lag, hits, unpaired

    def wrong(self, rows):
        return [r["event"] for r in rows if r["dut_frame"] not in ("", r["ref_frame"])]

    def test_pair_rows_finds_lag(self):
        rows, lag, hits, unpaired = self.pair(events(FLIPS_20S), events(FLIPS_20S, 0.0473))
        self.assertAlmostEqual(lag, 0.0473, delta=1e-9)
        self.assertEqual((hits, unpaired), (len(FLIPS_20S), 0))
        self.assertEqual([r["delay_ms"] for r in rows], [47.3] * len(FLIPS_20S))

    def test_best_lag_matches_flips_within_20_ms(self):
        lag, hits = g2g_core.best_lag(events(FLIPS_20S), events(FLIPS_20S, 0.0473))
        self.assertAlmostEqual(lag, 0.028)
        self.assertEqual(hits, len(FLIPS_20S))

    def test_device_before_the_reference(self):
        rows, lag, hits, unpaired = self.pair(events(FLIPS_20S), events(FLIPS_20S, -0.0473))
        self.assertAlmostEqual(lag, -0.0473, delta=1e-9)
        self.assertEqual((hits, unpaired), (len(FLIPS_20S), 0))
        self.assertEqual({r["delay_ms"] for r in rows}, {-47.3})

    def test_late_flips_stay_in(self):
        flips, rnd = random_flips(60, 9), random.Random(9)
        dut = events(flips)
        for i, e in enumerate(dut):
            e["t"] += rnd.gauss(0.0473, 0.0015) + (0.140 if i % 10 == 5 else 0)
        rows, lag, _, unpaired = self.pair(events(flips), dut)
        self.assertEqual(unpaired, 0)
        self.assertAlmostEqual(lag, 0.0473, delta=0.001)
        self.assertAlmostEqual(g2g_core.stats([r["delay_ms"] for r in rows])["p95"], 187, delta=2)

    def test_lag_is_the_median_delay(self):
        dut = events(FLIPS_20S, 0.0473)
        for e in dut[::4]:
            e["t"] += 0.015
        self.assertAlmostEqual(self.pair(events(FLIPS_20S), dut)[1], 0.0473, delta=1e-9)

    def test_window_narrower_than_the_lag_tolerance(self):
        self.assertEqual(self.pair(events(FLIPS_20S), events(FLIPS_20S, 0.0473), window_s=0.005)[3], 0)

    def test_steady_300ms_flips_never_pair_a_wrong_event(self):
        # 300 ms is the pattern's shortest interval; same-polarity flips are then 600 ms apart
        flips, rnd = steady_flips(60, 0.3), random.Random(10)
        for delay_ms in (-295, -150, -5, 5, 47, 150, 255, 295):
            for late in (0, 0.140, 0.440):
                dut = events(flips, delay_ms / 1000)
                for e in rnd.sample(dut, 6):
                    e["t"] += late
                missing = {0, 59, *rnd.sample(range(60), 10)}
                dut = [e for e in dut if e["frame"] not in missing]
                _, lag, _, unpaired = self.pair(events(flips), dut)
                self.assertAlmostEqual(lag, delay_ms / 1000, delta=1e-6)
                if late <= 0.140:
                    self.assertEqual(unpaired, len(missing))

    def test_limits_at_steady_300ms_flips(self):
        # What pair_rows' docstring warns of: past these, a wrong event does fit
        flips = steady_flips(60, 0.3)
        for delay, ref, dut in ((0.310, 0, 2), (0.0473, 1, 2)):  # flips lost: first of ref, last of dut
            rows = g2g_core.pair_rows(events(flips)[ref:], events(flips, delay)[:-dut])[0]
            self.assertNotEqual(self.wrong(rows), [])
        dut = [e for e in events(flips, 0.0473) if e["frame"] != 22]
        dut[20]["t"] += 0.460  # event 20 lands 140 ms before event 22's missing flip
        self.assertEqual(self.wrong(g2g_core.pair_rows(events(flips), dut)[0]), [22])

    def test_polarity_decides_between_equal_lags(self):
        # without polarity, -10 ms would fit as many flips as 290 ms once the last one is lost
        flips = steady_flips(40, 0.3)
        rows, lag, _, unpaired = g2g_core.pair_rows(events(flips), events(flips, 0.290)[:-1])
        self.assertAlmostEqual(lag, 0.290, delta=1e-9)
        self.assertEqual((self.wrong(rows), unpaired), ([], 1))

    def test_missing_and_extra_flips(self):
        dut = []
        for e in events(FLIPS_20S, 0.0473):
            i = e["frame"]
            if i % 7 == 3:  # lost, with a glitch of the other polarity in its place
                dut.append(dict(e, pol=-e["pol"], frame=1000 + i))
                continue
            if i % 7 == 5:  # an extra flip of the same polarity 60 ms earlier
                dut.append(dict(e, t=e["t"] - 0.060, frame=1000 + i))
            dut.append(dict(e, contrast=0.4))
        rows, lag, _, unpaired = self.pair(events(FLIPS_20S), dut)
        lost = [i for i in range(len(FLIPS_20S)) if i % 7 == 3]
        self.assertAlmostEqual(lag, 0.0473, delta=1e-9)
        self.assertEqual(([r["event"] for r in rows if r["delay_ms"] == ""], unpaired), (lost, len(lost)))
        self.assertEqual({r["delay_ms"] for r in rows}, {47.3, ""})
        self.assertEqual({r["dut_contrast"] for r in rows}, {0.4, ""})
        self.assertEqual({r["ref_contrast"] for r in rows}, {1.0})

    def test_max_lag_and_window(self):
        ref, dut = events(FLIPS_20S), events(FLIPS_20S, 0.200)
        self.assertEqual(g2g_core.pair_rows(ref, dut)[3], 0)
        rows, lag, _, unpaired = g2g_core.pair_rows(ref, dut, max_lag_s=0.1, window_s=0.05)
        self.assertLessEqual(abs(lag), 0.12)
        self.assertEqual(unpaired, len(rows))

    def test_rolling_shutter_is_added_to_the_delay_only(self):
        rows, lag, _, _ = self.pair(events(FLIPS_20S), events(FLIPS_20S, 0.0473), rs_s=0.002)
        self.assertEqual({r["delay_ms"] for r in rows}, {49.3})
        self.assertEqual(rows[0]["dut_t_s"], 0.4473)
        self.assertAlmostEqual(lag, 0.0473, delta=1e-9)

    def test_known_lag_is_used_as_given(self):
        ref, dut = events(FLIPS_20S), events(FLIPS_20S, 0.0473)
        rows, lag, hits, unpaired = g2g_core.pair_rows(ref, dut, window_s=0.01, lag_hits=(0.045, 7))
        self.assertEqual((lag, hits, unpaired), (0.045, 7, 0))

    def test_events_from_a_pvlat_file(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "events.csv")
            both = [{"channel": ch, "t": t + delay, "pol": pol}
                    for ch, delay in (("ref", 0.0), ("dut", 0.0473)) for t, pol in FLIPS_20S]
            pvlat.write_events(path, {"source": "synthetic", "domain.ref": "camera", "domain.dut": "camera"}, both)
            got = pvlat.read(path).events
        ref, dut = ([e for e in got if e["channel"] == ch] for ch in ("ref", "dut"))
        rows, _, _, unpaired = g2g_core.pair_rows(ref, dut)
        self.assertEqual(unpaired, 0)
        self.assertEqual({r["delay_ms"] for r in rows}, {47.3})
        blank = {r[k] for r in rows for k in ("ref_frame", "dut_frame", "ref_contrast", "dut_contrast")}
        self.assertEqual(blank, {""})


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "ffmpeg")
class CameraVideo(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.dir.cleanup)
        cls.video = os.path.join(cls.dir.name, "v.mp4")
        subprocess.run([sys.executable, os.path.join(HERE, "synth_g2g.py"), cls.video,
                        os.path.join(cls.dir.name, "truth.csv"), "--duration", "5", "--noise", "0"],
                       check=True, stdout=subprocess.DEVNULL)

    def test_flat_region_is_an_error_message(self):
        for flag, other, name in (("--roi-ref", "--roi-dut", "ref"), ("--roi-dut", "--roi-ref", "dut")):
            r = subprocess.run([sys.executable, os.path.join(HERE, "g2g_analyze.py"), self.video,
                                flag, "0,0,8,8", other, "35,65,20,20"], capture_output=True, text=True)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("g2g_analyze: %s trace is flat" % name, r.stderr)
            self.assertNotIn("Traceback", r.stderr)

    def test_the_screen_that_flips_first_is_the_reference(self):
        flips = random_flips(20, 11)
        out = os.path.join(self.dir.name, "out.json")
        for delay in (0.008, 0.0473):
            for first in (0.0, delay):  # flip times of the region found first
                both = [events(flips, first), events(flips, delay - first)]
                with mock.patch.object(g2g_analyze, "edges_timed", side_effect=both), \
                        mock.patch.object(sys, "argv", ["g2g_analyze.py", self.video, "--json", out]), \
                        contextlib.redirect_stdout(io.StringIO()):
                    g2g_analyze.main()
                with open(out) as f:
                    js = json.load(f)
                self.assertAlmostEqual(js["delay"]["p50"], delay * 1000, delta=0.001)
                self.assertAlmostEqual(js["lag_ms"], delay * 1000, delta=0.001)


if __name__ == "__main__":
    unittest.main()
