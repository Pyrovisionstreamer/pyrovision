#!/usr/bin/env python3
"""Tests of g2g_samples.py on captures with known delays. Only the camera case needs ffmpeg:

    python3 tools/latency/test_g2g_samples.py
"""
import contextlib
import csv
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
import g2g_samples  # noqa: E402
import pvlat  # noqa: E402
from test_g2g_core import half_crossing, random_flips, square_wave  # noqa: E402

PC = "pc-monotonic:0a1b2c3d"
BOOT = "11112222"

# test.sh --ci sets it. The reason starts with "long:", so that test.sh names the test
long = unittest.skipIf(os.environ.get("PV_SHORT_TESTS"), "long: run it by hand")


def later(flips, ms):
    return [(t + ms / 1000, pol) for t, pol in flips]


def run(script, *args):
    return subprocess.run([sys.executable, os.path.join(HERE, script), *map(str, args)],
                          capture_output=True, text=True)


def delayed(flips, seed=2):
    """The same flips 47.3 +-1.5 ms later, and those delays in ms."""
    rnd = random.Random(seed)
    delays = [0.0473 + rnd.gauss(0, 0.0015) for _ in flips]
    return [(t + d, pol) for (t, pol), d in zip(flips, delays)], [d * 1000 for d in delays]


class SamplesTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.json = self.path("out.json")

    def path(self, name):
        return os.path.join(self.dir, name)

    def events(self, name, domain=PC, boot=BOOT, recording=None, **channels):
        meta = {"source": "flip", **{"domain." + ch: domain for ch in channels}}
        if recording:
            meta["recording"] = recording
        if boot:
            meta["boot"] = boot
        pvlat.write_events(self.path(name), meta,
                           [{"channel": ch, "t": t, "pol": pol} for ch, flips in channels.items() for t, pol in flips])
        return self.path(name)

    def samples(self, name, domain=PC, boot=BOOT, rate=2000, duration=20, gaps=(), pwm_hz=0, noise=0.5,
                tau=(0.002, 0.005), clock_error=None, **channels):
        times = [i / rate for i in range(rate * duration)]
        times = [t for t in times if not any(a < t < b for a, b in gaps)]
        meta = {"source": "photodiode", **{"domain." + ch: domain for ch in channels}}
        if boot:
            meta["boot"] = boot
        if clock_error is not None:
            meta["clock_error_us_max"] = clock_error
        pvlat.write_samples(self.path(name), meta, times, {
            ch: square_wave(times, flips, 15, 235, *tau, noise, 3, pwm_hz) for ch, flips in channels.items()})
        return self.path(name)

    def analyse(self, code, *args):
        r = run("g2g_samples.py", *args, "--json", self.json)
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        self.assertLessEqual(len(r.stdout.splitlines()), 20)
        with open(self.json) as f:
            return r, json.load(f)

    def refused(self, message, *args):
        r = run("g2g_samples.py", *args)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(message, r.stderr)
        self.assertNotIn("Traceback", r.stderr)


class Inputs(SamplesTest):
    def test_dut_samples_plus_ref_events(self):
        flips = random_flips(20, 1)
        late, truth = delayed(flips)
        # events are the 0 % point of the flip, samples are timed at 50 %
        truth = [d + half_crossing(pol) * 1000 for d, (_, pol) in zip(truth, flips)]
        r, js = self.analyse(0, self.samples("dut.csv", dut=late), self.events("ref.csv", ref=flips))
        self.assertLess(abs(js["delay"]["p50"] - statistics.median(truth)), 0.5)
        self.assertEqual(js["latency_ms"], (js["rise"]["p50"] + js["fall"]["p50"]) / 2)
        halves = [statistics.median(d for d, (_, p) in zip(truth, flips) if p == pol) for pol in (1, -1)]
        self.assertLess(abs(js["latency_ms"] - statistics.mean(halves)), 0.5)
        self.assertRegex(r.stdout, r"\nlatency      \d\d\.[05] ms \(.*; 0 of %d flips unmatched; " % len(flips))
        self.assertNotIn("lag", r.stdout + json.dumps(js))
        self.assertEqual((js["source"], js["domain"], js["boot"]), ("flip+photodiode", PC, BOOT))
        self.assertEqual((js["matched"], js["unpaired_ref"], js["unpaired_dut"]), (len(flips), 0, 0))

    def test_both_channels_in_one_samples_file(self):
        flips = random_flips(20, 1)
        late, truth = delayed(flips)
        _, js = self.analyse(0, self.samples("s.csv", domain="device:pico", boot=None, ref=flips, dut=late))
        self.assertLess(abs(js["delay"]["p50"] - statistics.median(truth)), 0.5)

    def test_two_events_files(self):
        flips = random_flips(20, 1)
        late, truth = delayed(flips)
        out, log = self.path("out.csv"), self.path("log")
        _, js = self.analyse(0, self.events("ref.csv", ref=flips), self.events("dut.csv", dut=late[1:]),
                             "--csv", out, "--log", log)
        self.assertAlmostEqual(js["delay"]["p50"], statistics.median(truth[1:] + [math.inf]), delta=0.002)
        self.assertEqual((js["flips_ref"], js["flips_dut"]), (len(flips), len(flips) - 1))
        self.assertEqual((js["matched"], js["unpaired_ref"], js["unpaired_dut"]), (len(flips) - 1, 1, 0))
        with open(out) as f:
            rows = list(csv.DictReader(f))
        self.assertEqual(len(rows), len(flips))
        self.assertEqual((rows[0]["delay_ms"], rows[1]["ref_frame"], rows[1]["ref_contrast"]), ("", "", ""))
        with open(log) as f:
            self.assertIn("event 0 rise at %.3f s: unpaired" % flips[0][0], f.read())

    def test_delays_only(self):
        pvlat.write_delays(self.path("d.csv"), {"source": "osltt"}, range(40, 60))
        r, js = self.analyse(0, self.path("d.csv"), "--csv", self.path("out.csv"))
        self.assertEqual((js["latency_ms"], js["delay"]["n"]), (49.5, 20))
        # It has no times
        self.assertRegex(r.stdout, r"\nlatency .*; NOT CHECKED: sensor clock, slow drift\)\n")
        self.assertEqual((js["not_checked"], js["verdict"]), (["sensor clock", "slow drift"], "not checked"))
        with open(self.path("out.csv")) as f:
            self.assertEqual([r["delay_ms"] for r in csv.DictReader(f)][:2], ["40.0", "41.0"])

    def test_refuses_wrong_sets_of_files(self):
        flips = random_flips(5, 1)
        both = self.events("both.csv", ref=flips, dut=flips)
        ref = self.events("ref.csv", ref=flips)
        dut = self.samples("dut.csv", duration=5, dut=flips)
        pvlat.write_delays(self.path("d.csv"), {"source": "osltt"}, [40])
        self.refused("ref is in both", both, ref)
        self.refused("no ref channel", dut)
        self.refused("a delays file goes alone", self.path("d.csv"), ref)
        self.refused("at most two files", ref, dut, both)
        self.refused("No such file", self.path("none.csv"))
        self.refused("must be", ref, dut, "--min-pairs", 0)
        self.refused("must be", ref, dut, "--window", "nan")

    def test_delays_in_another_unit(self):
        for value, name in ((0.047, "s"), (47000, "us")):
            pvlat.write_delays(self.path(name), {"source": "osltt"}, [value] * 20)
            r, js = self.analyse(1, self.path(name))
            self.assertIn("is the file really in ms?", r.stdout)
            self.assertIsNone(js["latency_ms"])

    def test_a_refused_run_leaves_no_old_result(self):
        for name in ("out.json", "out.csv"):
            with open(self.path(name), "w") as f:
                f.write('{"latency_ms": 47}')
        src = self.events("ref.csv", ref=random_flips(5, 1))
        for path in (self.path("none"), "--window=0"):
            self.refused("", src, path, "--json", self.json, "--csv", self.path("out.csv"), "--log", src)
            self.assertFalse(os.path.exists(self.json) or os.path.exists(self.path("out.csv")))
            self.assertTrue(os.path.exists(src))


class Clocks(SamplesTest):
    def test_refuses_mixed_domains(self):
        flips = random_flips(5, 1)
        self.refused("clock domains differ: ref pc-monotonic:0a1b2c3d, dut camera",
                     self.samples("dut.csv", domain="camera", boot=None, duration=5, dut=flips),
                     self.events("ref.csv", ref=flips))

    def test_refuses_two_boots(self):
        flips = random_flips(20, 1)
        dut = self.events("dut.csv", dut=flips)
        self.refused("ref has boot 33334444, recording none; dut has boot 11112222", dut,
                     self.events("r1.csv", boot="33334444", ref=flips))
        self.refused("ref has boot none", dut, self.events("r2.csv", boot=None, ref=flips))

    def test_refuses_two_recordings(self):
        # Every flip matches, at the difference between the two starts
        flips = random_flips(60, 1)
        for domain in ("camera", "capture", "device:p1"):
            for ids in ((None, None), ("a1", None), ("a1", "b2")):
                self.refused("may not share a clock", self.events("r.csv", domain, None, ids[0], ref=flips),
                             self.events("d.csv", domain, None, ids[1], dut=later(flips, 450)))
        self.refused("may not share a clock", self.events("r.csv", "camera", BOOT, ref=flips),
                     self.events("d.csv", "camera", BOOT, dut=later(flips, 450)))
        _, js = self.analyse(0, self.events("r.csv", "camera", None, "a1", ref=flips),
                             self.events("d.csv", "camera", None, "a1", dut=later(flips, 50)))
        self.assertAlmostEqual(js["latency_ms"], 50, delta=0.01)

    def test_two_boots_are_refused_despite_one_recording(self):
        flips = random_flips(60, 1)
        self.refused("may not share a clock", self.events("r.csv", recording="a1", ref=flips),
                     self.events("d.csv", boot="33334444", recording="a1", dut=later(flips, 750)))
        for boot in (BOOT, None):
            self.analyse(0, self.events("r.csv", recording="a1", ref=flips),
                         self.events("d.csv", boot=boot, recording="a1", dut=later(flips, 50)))

    def test_one_file_needs_no_boot(self):
        flips = random_flips(20, 1)
        self.analyse(0, self.events("both.csv", boot=None, ref=flips, dut=flips))


class Verdict(SamplesTest):
    def failed(self, message, *args):
        r, js = self.analyse(1, *args)
        self.assertIn(message, r.stdout)
        for key in ("latency_ms", "delay", "rise", "fall"):
            self.assertIsNone(js[key])
        self.assertNotIn(" p50 ", r.stdout)
        self.assertNotIn("\nlatency ", r.stdout)
        return js

    def test_too_few_pairs_exit_1(self):
        flips = random_flips(20, 1)[:5]
        js = self.failed("5 pairs, fewer than 10", self.events("e.csv", ref=flips, dut=flips))
        self.assertEqual({name: d["n"] for name, d in js["diagnostic"].items()}, {"delay": 5, "rise": 3, "fall": 2})

    def test_unrelated_captures_fail(self):
        js = self.failed("% of the reference flips match", self.events("e.csv", ref=random_flips(60, 1), dut=random_flips(60, 2)))
        self.assertGreaterEqual(js["diagnostic"]["delay"]["n"], 10)  # the pair count alone lets it through
        self.assertLess(js["matched_share"], 0.5)

    def test_inverted_polarity_fails(self):
        flips = random_flips(60, 1)
        self.failed("% of the reference flips match", self.events("e.csv", ref=flips, dut=[(t + 0.05, -p) for t, p in flips]))

    def test_share_is_of_the_reference_flips(self):
        flips = random_flips(60, 1)
        js = self.failed("only 34% of the reference flips match", self.events("e.csv", ref=flips, dut=flips[:40]))
        self.assertEqual((js["matched"], js["unpaired_ref"]), (40, len(flips) - 40))

    def test_slow_flips_stay_in_the_tail(self):
        flips = random_flips(60, 1)
        ref = self.events("ref.csv", ref=flips)
        slow = [(t + (0.27 if i % 5 == 0 else 0.05), pol) for i, (t, pol) in enumerate(flips)]
        r, js = self.analyse(0, self.samples("dut.csv", duration=60, dut=slow), ref)
        # A flip under 100 ms before the next one is lost too
        n = js["delay"]["unmatched"]
        self.assertGreaterEqual(n, len(range(0, len(flips), 5)))
        self.assertEqual((js["delay"]["p95"], js["delay"]["max"], js["delay"]["mean"]), (None, None, None))
        self.assertEqual(js["delay"]["n"], len(flips) - n)
        self.assertAlmostEqual(js["delay"]["over_ms"], 53.5, delta=0.5)
        self.assertRegex(r.stdout, r"p95 over 5[34]\.\d ")
        self.assertIn("%d of %d flips unmatched" % (n, len(flips)), r.stdout)

    def test_unmatched_flips_move_the_percentiles(self):
        flips = random_flips(60, 1)
        late = [50 + i * 37 % len(flips) / 10 for i in range(len(flips))]
        dut = [(t + ms / 1000, pol) for ms, (t, pol) in zip(late, flips)]
        lost = {10, 50, 90}
        js = self.analyse(0, self.events("e.csv", ref=flips, dut=[f for i, f in enumerate(dut) if i not in lost]))[1]
        ranked = sorted(ms for i, ms in enumerate(late) if i not in lost) + [1e9] * 3
        for q in (50, 95):
            self.assertAlmostEqual(js["delay"]["p%d" % q], g2g_samples.percentile(ranked, q), delta=0.002)

    def test_median_on_an_unmatched_flip_fails(self):
        flips = random_flips(60, 1)
        rises = [f for f in flips if f[1] == 1]
        self.failed("a median is unknown", self.events("e.csv", ref=flips, dut=sorted(
            later([f for f in flips if f[1] == -1] + rises[::3], 50))))

    def test_swapped_roles_fail(self):
        flips = random_flips(60, 1)
        self.failed("are ref and dut swapped?", self.events("e.csv", ref=later(flips, 50), dut=flips))

    def test_evenly_spaced_flips_fail(self):
        flips = [(1 + 0.5 * i, -1 if i % 2 else 1) for i in range(100)]
        self.failed("a delay 1000 ms longer fits as well", self.events("e.csv", ref=flips, dut=later(flips, 1100)))
        for spread, code in ((0.1, 1), (0.16, 0)):
            rnd, flips = random.Random(1), [(1, 1)]
            while len(flips) < 100:
                flips.append((flips[-1][0] + rnd.uniform(0.5 - spread / 2, 0.5 + spread / 2), -flips[-1][1]))
            r, _ = self.analyse(code, self.events("e.csv", ref=flips, dut=later(flips, 50)))
            self.assertEqual("the flips are evenly spaced" in r.stdout, code == 1)

    def test_clock_step_or_drift_fails(self):
        flips = random_flips(60, 1)
        for ms in (-20, 15, 100, 300):
            for part in (0.3, 0.6):
                at = part * len(flips)
                dut = [(t + 0.05 + (ms / 1000 if i >= at else 0), pol) for i, (t, pol) in enumerate(flips)]
                self.failed("a clock stepped or drifts", self.events("e.csv", ref=flips, dut=dut))
        long = random_flips(600, 1)
        for flips, ppm in ((long, 50), (long, 100), (flips, 100), (flips, -200)):
            dut = [((t + 0.05) * (1 + ppm / 1e6), pol) for t, pol in flips]
            self.failed("a clock stepped or drifts", self.events("e.csv", ref=flips, dut=dut))

    def test_sensor_clock_error(self):
        flips = random_flips(20, 1)
        ref = self.events("ref.csv", ref=flips)
        dut = lambda error: self.samples("dut.csv", clock_error=error, dut=later(flips, 50))
        for error in ("0", "1000"):
            r, js = self.analyse(0, dut(error), ref)
            self.assertNotIn("sensor clock", r.stdout)
            self.assertNotIn("NOT CHECKED", r.stdout)
            self.assertEqual((js["clock_error_us_max"], js["not_checked"], js["verdict"]), (float(error), [], "ok"))
        r, js = self.analyse(0, dut(None), ref)
        self.assertIn("\nwarning      sensor clock not checked", r.stdout)
        self.assertRegex(r.stdout, r"\nlatency .*; NOT CHECKED: sensor clock\)\n")
        self.assertEqual((js["not_checked"], js["verdict"]), (["sensor clock"], "not checked"))
        self.assertIsNone(js["clock_error_us_max"])
        js = self.failed("the sensor's clock is only good to 1000.1 us, at most 1000 is allowed", dut("1000.1"), ref)
        self.assertEqual((js["clock_error_us_max"], js["verdict"]), (1000.1, "refused"))
        for error in ("nan", "-1", "fine"):
            self.refused("clock_error_us_max", dut(error), ref)

    def test_worst_sensor_clock_counts(self):
        flips = random_flips(20, 1)
        dut = self.samples("dut.csv", clock_error="1500", dut=later(flips, 50))
        self.failed("only good to 1500.0 us", self.samples("ref.csv", clock_error="100", ref=flips), dut)
        r, js = self.analyse(1, self.samples("ref.csv", ref=flips), dut)
        self.assertIn("sensor clock not checked", r.stdout)
        self.assertEqual(js["clock_error_us_max"], 1500)

    def test_no_sensor_clock_without_samples(self):
        flips = random_flips(20, 1)
        r, _ = self.analyse(0, self.events("e.csv", ref=flips, dut=later(flips, 50)))
        self.assertNotIn("sensor clock", r.stdout)

    def drifting(self, seed, flips_s, ppm, scatter_ms, capture_s=60):
        """The JSON for a sensor file of capture_s with flips in its first flips_s."""
        rnd, flips = random.Random(seed), random_flips(flips_s, seed)
        dut = [(t * (1 + ppm / 1e6) + 0.05 + rnd.uniform(0, scatter_ms / 1000), pol) for t, pol in flips]
        files = (self.samples("dut.csv", rate=200, duration=capture_s, clock_error="100", dut=dut),
                 self.events("ref.csv", ref=flips))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = g2g_samples.main([*files, "--json", self.json])
        with open(self.json) as f:
            js = json.load(f)
        self.assertEqual(code, 1 if js["failed"] else 0)
        self.assertEqual("NOT CHECKED: slow drift" in out.getvalue(), js.get("not_checked") == ["slow drift"] and not js["failed"], out.getvalue())
        return js

    def test_steady_drift_fails(self):
        # The scatter of a 60 Hz screen hides this drift from the other checks
        for seconds, ppm in ((60, 180), (60, -180), (59, 180), (30, 500), (20, -900)):
            with self.subTest(seconds=seconds, ppm=ppm):
                js = self.drifting(1, seconds, ppm, 16.7, capture_s=seconds)
                self.assertIn("the delay changes steadily by", "".join(js["failed"]))
                self.assertEqual(js["verdict"], "refused")
                self.assertAlmostEqual(js["slope_ms"], seconds * ppm / 1000, delta=js["slope_error_ms"])

    @long
    def test_scatter_is_not_a_drift(self):
        """A good run is not refused, bar about 1 in 100, also when its flips can't tell a drift."""
        for flips_s, scatter, verdict in ((60, 16.7, "ok"), (60, 33.3, "not checked"), (20, 16.7, "not checked")):
            got = [self.drifting(seed, flips_s, 0, scatter) for seed in range(25)]
            with self.subTest(flips_s=flips_s, scatter=scatter):
                self.assertLessEqual(sum(bool(js["failed"]) for js in got), 1)
                self.assertGreaterEqual([js["verdict"] for js in got].count(verdict), 23)

    @long
    def test_a_drift_in_noise_never_passes(self):
        for seed in range(10):
            self.assertIn(self.drifting(seed, 60, 180, 33.3)["verdict"], ("refused", "not checked"))

    @long
    def test_an_uncertain_drift_is_not_refused(self):
        # 4 ms of drift is allowed. In some of these runs the slope is more than its error
        got = [self.drifting(seed, 20, 200, 16.7) for seed in range(25)]
        self.assertEqual({js["verdict"] for js in got}, {"not checked"})
        self.assertGreater(max(abs(js["slope_ms"]) - js["slope_error_ms"] for js in got), 0)

    def test_only_the_time_with_flips_counts(self):
        # 100 ppm over the 20 s with flips is 2 ms; over the 60 s of the file it would be 6
        js = self.drifting(1, 20, 100, 2)
        self.assertEqual((js["failed"], js["verdict"]), ([], "ok"))
        self.assertAlmostEqual(js["slope_ms"], 1.9, delta=0.7)
        self.assertAlmostEqual(js["slope_span_s"], 19, delta=0.7)

    @staticmethod
    def flips_with(delay, seconds=60, seed=1):
        return [{"event": i, "ref_t_s": t, "polarity": "rise", "delay_ms": delay(t)}
                for i, (t, _) in enumerate(random_flips(seconds, seed))]

    def test_error_of_the_slope(self):
        # Against that of a least-squares line, which holds for this scatter
        rnd = random.Random(1)
        rows = self.flips_with(lambda t: rnd.gauss(50, 5), 300)
        error = g2g_samples.slope(rows, {"rise": 50})[1]
        self.assertAlmostEqual(error, 2.5 * 5 * math.sqrt(12 / len(rows)), delta=0.2)

    def test_too_few_flips_for_a_slope(self):
        rows = self.flips_with(lambda t: 50)
        self.assertEqual(g2g_samples.slope(rows[:1], {"rise": 50}), (None, None, 0.0))
        self.assertEqual(g2g_samples.slope(rows[:5], {"rise": 50})[:2], (0, None))
        self.assertEqual(g2g_samples.slope(rows[:6], {"rise": 50})[:2], (0, 0))

    def test_whole_frames_hide_a_drift(self):
        # 50 or 66.7 ms, more and more often the latter: the median slope stays 0
        rnd = random.Random(1)
        rows = self.flips_with(lambda t: 66.7 if rnd.random() < 0.2 + t / 100 else 50)
        self.assertEqual(g2g_samples.slope(rows, {"rise": 50})[:2], (0, None))
        rnd = random.Random(1)  # a few late ones are no such case
        rows = self.flips_with(lambda t: 66.7 if rnd.random() < 0.05 else 50)
        self.assertEqual(g2g_samples.slope(rows, {"rise": 50})[:2], (0, 0))

    def test_late_flips_are_not_a_slope(self):
        for seed in range(20):
            rnd = random.Random(seed)
            rows = self.flips_with(lambda t: rnd.gauss(50, 1.5) + rnd.uniform(0, 16.7) + (140 if rnd.random() < 0.05 else 0))
            self.assertLess(abs(g2g_samples.slope(rows, {"rise": 58})[0]), g2g_samples.MAX_CHANGE_MS, seed)

    def test_polarity_is_not_a_slope(self):
        rows = [{"event": i, "ref_t_s": i, "delay_ms": 60 if i < 40 else 50, "polarity": "rise" if i < 40 else "fall"}
                for i in range(80)]
        self.assertEqual(g2g_samples.slope(rows, {"rise": 60, "fall": 50}), (0, 0, 79))

    def test_slope_of_a_long_run(self):
        rows = [{"event": i, "ref_t_s": i / 2, "polarity": "rise", "delay_ms": 50 + i / 1000} for i in range(7200)]
        self.assertAlmostEqual(g2g_samples.slope(rows, {"rise": 50})[0], 7.2, delta=0.01)

    def test_clock_step_near_an_end_fails(self):
        for duration, first, last in ((60, 5, 90), (300, 2, 97)):
            flips = random_flips(duration, 1)
            for ms in (-30, 30, 100, 300):
                rnd = random.Random(ms)
                for part in range(first, last + 1):
                    rows = [{"event": i, "ref_t_s": t, "polarity": "rise" if pol == 1 else "fall",
                             "delay_ms": rnd.gauss(50, 2) + (ms if i >= part / 100 * len(flips) else 0)}
                            for i, (t, pol) in enumerate(flips)]
                    if ms == 300:  # further than --window from the usual delay
                        usual = 50 if part >= 50 else 350
                        rows = [{**r, "delay_ms": r["delay_ms"] if abs(r["delay_ms"] - usual) < 150 else ""} for r in rows]
                    medians = {pol: statistics.median(r["delay_ms"] for r in rows
                                                      if r["polarity"] == pol and r["delay_ms"] != "")
                               for pol in ("rise", "fall")}
                    with self.subTest(duration=duration, ms=ms, part=part):
                        self.assertGreater(g2g_samples.change_ms(rows, medians), g2g_samples.MAX_CHANGE_MS)
        flips = random_flips(60, 1)
        for part in (0.05, 0.15, 0.85, 0.9):
            dut = [(t + 0.05 + (0.1 if i >= part * len(flips) else 0), pol) for i, (t, pol) in enumerate(flips)]
            self.failed("a clock stepped or drifts", self.events("e.csv", ref=flips, dut=dut))

    def test_short_change_fails(self):
        flips = random_flips(60, 1)
        dut = [(t + 0.05 + (0.06 if 0.4 <= i / len(flips) < 0.52 else 0), pol) for i, (t, pol) in enumerate(flips)]
        self.failed("a clock stepped or drifts", self.events("e.csv", ref=flips, dut=dut))

    def test_scatter_is_not_a_step(self):
        flips = random_flips(60, 1)
        for seed in range(100):
            rnd = random.Random(seed)
            for delay in (lambda: rnd.gauss(100, 25), lambda: rnd.choice((50, 66.7)), lambda: rnd.uniform(40, 90)):
                rows = [{"event": i, "ref_t_s": t, "delay_ms": delay(), "polarity": "rise"}
                        for i, (t, _) in enumerate(flips)]
                medians = {"rise": statistics.median(r["delay_ms"] for r in rows)}
                self.assertLess(g2g_samples.change_ms(rows, medians), g2g_samples.MAX_CHANGE_MS)

    def test_lost_flips_close_together_are_not_a_step(self):
        rnd = random.Random(1)
        rows = [{"event": i, "ref_t_s": i, "polarity": "rise", "delay_ms": "" if i in range(150, 158) else rnd.gauss(50, 2)}
                for i in range(300)]
        self.assertLess(g2g_samples.change_ms(rows, {"rise": 50}), g2g_samples.MAX_CHANGE_MS)

    def test_polarity_is_not_a_step(self):
        rows = [{"event": i, "ref_t_s": i, "delay_ms": 60 if i < 40 else 50, "polarity": "rise" if i < 40 else "fall"}
                for i in range(80)]
        self.assertEqual(g2g_samples.change_ms(rows, {"rise": 60, "fall": 50}), 0)

    def test_one_flip_does_not_move_the_headline(self):
        # Rises take 12 ms longer. The p50 of all flips jumps from one to the other
        flips = random_flips(60, 1)
        dut = [(t + (0.0634 if pol == 1 else 0.0514), pol) for t, pol in flips]
        got = [self.analyse(0, self.events("e.csv", ref=ref, dut=dut))[1] for ref in (flips, flips[1:-1])]
        for js in got:
            self.assertAlmostEqual(js["latency_ms"], 57.4, delta=0.01)
        self.assertGreater(abs(got[0]["delay"]["p50"] - got[1]["delay"]["p50"]), 10)

    def test_max_lag_and_window(self):
        flips = random_flips(60, 1)
        far = self.events("far.csv", ref=flips, dut=[(t + 1.2, p) for t, p in flips])
        self.failed("% of the reference flips match", far)
        self.assertAlmostEqual(self.analyse(0, far, "--max-lag", 1500)[1]["latency_ms"], 1200, delta=0.01)
        late = self.events("late.csv", ref=flips, dut=[(t + (0.1 if i % 5 else 0.18), p) for i, (t, p) in enumerate(flips)])
        self.assertEqual(self.analyse(0, late)[1]["unpaired_ref"], 0)
        self.assertEqual(self.analyse(0, late, "--window", 50)[1]["unpaired_ref"], len(range(0, len(flips), 5)))

    def test_channel_without_flips(self):
        # Such a file needs no domain for the channel
        flips = random_flips(20, 1)
        js = self.failed("0 pairs", self.events("ref.csv", ref=flips), self.events("dut.csv"))
        self.assertEqual((js["flips_ref"], js["flips_dut"], js["domain"]), (len(flips), 0, PC))
        self.failed("0 pairs", self.events("none.csv"))


class Sampling(SamplesTest):
    def test_flip_in_a_gap_is_not_measured(self):
        flips = random_flips(20, 1)
        late = [(t + 0.0473, pol) for t, pol in flips]
        for k in (4, 5):  # a rise and a fall
            for pwm in (0, 6):
                gap = (late[k][0] - 0.005, late[k][0] + 0.095)
                dut = self.samples("dut.csv", gaps=[gap], dut=late)
                r, js = self.analyse(0, dut, self.events("ref.csv", ref=flips), "--csv", self.path("out.csv"),
                                     "--pwm-window-ms", pwm)
                self.assertEqual(js["flips_in_gaps"], {"ref": 0, "dut": 1})
                self.assertEqual(js["delay"]["n"], len(flips) - 1)
                self.assertLess(js["delay"]["max"], 53)
                self.assertIn("1 flips fall in a gap", r.stdout)
                with open(self.path("out.csv")) as f:
                    self.assertEqual([i for i, row in enumerate(csv.DictReader(f)) if row["gap"] == "dut"], [k])

    def test_gap_between_flips_is_harmless(self):
        flips = random_flips(20, 1)
        gap = (flips[4][0] + 0.1, flips[4][0] + 0.2)
        _, js = self.analyse(0, self.samples("s.csv", gaps=[gap], ref=flips, dut=flips))
        self.assertEqual((js["flips_in_gaps"], js["delay"]["n"]), ({"ref": 0, "dut": 0}, len(flips)))

    def test_many_flips_in_gaps_fail(self):
        flips = random_flips(60, 1)
        ref = self.events("ref.csv", ref=flips)
        slow = [(t + (0.05 if i < 12 else 0.12), pol) for i, (t, pol) in enumerate(flips)]
        dut = self.samples("dut.csv", duration=60, dut=slow, gaps=[(t - 0.02, t + 0.02) for t, _ in slow[12:]])
        r, js = self.analyse(1, dut, ref)
        self.assertIn("90% of the reference flips are in gaps", r.stdout)
        self.assertIsNone(js["latency_ms"])
        self.assertNotIn(" p50 ", r.stdout)

    def test_slow_panel_is_never_silently_wrong(self):
        flips = random_flips(60, 1)
        ref = self.events("ref.csv", ref=flips)
        for tau in (0.01, 0.02, 0.03, 0.04, 0.05, 0.08, 0.15, 0.3):
            dut = self.samples("dut.csv", duration=60, rate=1000, tau=(tau, tau), dut=later(flips, 50))
            r = run("g2g_samples.py", dut, ref, "--json", self.json)
            with open(self.json) as f:
                js = json.load(f)
            got = js["latency_ms"]
            with self.subTest(tau=tau):
                if tau <= 0.03:
                    self.assertEqual(r.returncode, 0, r.stdout)
                    self.assertLess(abs(got - 50 - tau * 1000 * math.log(2)), 2.5)
                else:
                    self.assertEqual(r.returncode, 1, r.stdout)
                    self.assertIn("the dut screen is too slow", r.stdout)
                    if tau <= 0.08:
                        error = abs(js["diagnostic"]["delay"]["p50"] - 50 - tau * 1000 * math.log(2))
                        self.assertLess(abs(js["settle_error_ms"]["dut"] - error), 1.5)

    def test_slow_panel_limit_by_rate(self):
        # 100/s and up: 2 ms. Below: one sample interval
        flips = random_flips(60, 1)
        ref = self.events("ref.csv", ref=flips)
        for rate, code in ((240, 1), (100, 1), (60, 0)):
            dut = self.samples("dut.csv", duration=60, rate=rate, tau=(0.05, 0.05), dut=later(flips, 50))
            with self.subTest(rate=rate):
                r, js = self.analyse(code, dut, ref)
                self.assertGreater(js["settle_error_ms"]["dut"], 2)
                self.assertEqual("the dut screen is too slow" in r.stdout, code == 1)

    def test_60_fps_grab(self):
        flips = random_flips(60, 1)
        dut = self.samples("dut.csv", rate=60, duration=60, dut=later(flips, 50))
        r, js = self.analyse(0, dut, self.events("ref.csv", ref=flips))
        self.assertAlmostEqual(js["resolution_ms"], 16.7, delta=0.1)
        self.assertLess(abs(js["latency_ms"] - 52.4), 8.3)
        self.assertIn("time resolution 16.7 ms", r.stdout)
        self.assertRegex(r.stdout, r"\nlatency      50 ms ")  # a whole number of frames
        self.assertNotRegex(r.stdout.split("matched", 1)[1], r"\d\.\d")

    def test_refuses_unusable_samples(self):
        flips = random_flips(20, 1)
        ref = self.events("ref.csv", ref=flips)
        self.refused("dut is sampled at 30 Hz, at least 50 is needed", self.samples("slow.csv", rate=30, dut=flips), ref)
        self.refused("dut trace is flat", self.samples("flat.csv", noise=0, dut=[(99, 1)]), ref)
        self.refused("dut has 0 samples", self.samples("empty.csv", duration=0, dut=flips), ref)

    def test_pwm_window_is_corrected_per_polarity(self):
        flips = random_flips(20, 1)
        _, js = self.analyse(0, self.samples("dut.csv", pwm_hz=200, dut=[(t + 0.05, p) for t, p in flips]),
                             self.events("ref.csv", ref=flips), "--pwm-window-ms", 6)
        self.assertEqual(js["delay"]["n"], len(flips))
        for pol, name in ((1, "rise"), (-1, "fall")):
            self.assertLess(abs(js[name]["mean"] - 50 - half_crossing(pol) * 1000), 2)

    def test_refuses_a_capture_too_large_for_memory(self):
        path = self.samples("dut.csv", duration=5, dut=random_flips(5, 1))
        err = io.StringIO()
        with mock.patch.object(g2g_samples, "MAX_MEMORY", 1_000_000), mock.patch.object(pvlat, "read") as read, \
                contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as e:
            g2g_samples.main([path])
        self.assertEqual(e.exception.code, 2)
        read.assert_not_called()
        self.assertRegex(err.getvalue(), r"10005 lines need about .* GB of memory.*split the capture")


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "ffmpeg")
class CameraVideo(SamplesTest):
    def test_camera_path_equals_samples_path(self):
        video, a, b, s = (self.path(n) for n in ("v.mp4", "a.csv", "b.csv", "s.csv"))
        # The TV is on the left, so the analyser has to swap the two traces it finds
        subprocess.run([sys.executable, os.path.join(HERE, "synth_g2g.py"), video, self.path("truth.csv"),
                        "--duration", "10", "--swap", "--vfr"], check=True, stdout=subprocess.DEVNULL)
        r = run("g2g_analyze.py", video, "--csv", a, "--samples-out", s)
        self.assertEqual(r.returncode, 0, r.stderr)
        c = pvlat.read(s)
        self.assertEqual((c.meta["source"], c.domain("ref"), c.domain("dut")), ("camera",) * 3)
        self.analyse(0, s, "--csv", b)
        with open(a) as fa, open(b) as fb:
            rows_a, rows_b = list(csv.DictReader(fa)), list(csv.DictReader(fb))
        self.assertGreater(len(rows_a), 10)
        for row in rows_b:
            self.assertEqual(row.pop("gap"), "")
        self.assertEqual(rows_a, rows_b)

        r = run("g2g_analyze.py", video, "--samples-out", s, "--rs-readout-ms", "4")
        self.assertEqual(r.returncode, 2)
        self.assertIn("--rs-readout-ms", r.stderr)


if __name__ == "__main__":
    unittest.main()
