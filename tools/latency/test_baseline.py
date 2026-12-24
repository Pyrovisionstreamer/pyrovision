#!/usr/bin/env python3
"""Tests of baseline.py on the summary join_traces.py makes from the real loopback pair in
testdata/. No engine needed:

    python3 tools/latency/test_baseline.py
"""
import argparse
import copy
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import join_traces as jt  # noqa: E402

TOOL = os.path.join(HERE, "baseline.py")
STAGES = ["H", "Hq", "S", "N"]
CONTEXT = {"card": "Test GPU", "driver": "1.2.3", "resolution": "1920x1080", "codec": "pyrowave", "scenario": "test"}
# Made up for these tests; no build is judged by them. Ten runs, i = 0 to 9, are the p50 + i * step
# and the p95 + i * step; so the spread is 9 steps, the median p50 + 4.5 steps and the limit may be
# 18 to 27 steps above the p50, a tolerance of 13.5 to 22.5 steps
VALUES = {"H": (5.0, 8.0), "Hq": (0.01, 0.02), "S": (0.04, 0.06), "N": (-0.03, 0.09)}
STEP = {"H": 0.1, "Hq": 0.001, "S": 0.002, "N": 0.002}
TOLERANCE = {st: {"p50_ms": 18 * step, "p95_ms": 20 * step} for st, step in STEP.items()}


def real_summary():
    args = argparse.Namespace(engine=os.path.join(HERE, "testdata", "loopback-engine.trace"),
                              pvclient=os.path.join(HERE, "testdata", "loopback-pvclient.trace"),
                              tv=None, sf=None, csv=None, json=None)
    return jt.run(args, out=io.StringIO())


class Baseline(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="test-baseline-")
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.raw = real_summary()

    def path(self, name):
        return os.path.join(self.dir, name)

    def save(self, name, data):
        with open(self.path(name), "w") as f:
            f.write(data if isinstance(data, str) else json.dumps(data))
        return self.path(name)

    def read(self, name):
        with open(self.path(name)) as f:
            return f.read()

    def summary(self, frames=2700, matched=None, n=None, i=4, **values):
        """The real summary with run i's times on a full-length stream; S=(p50, p95) replaces a stage's."""
        s = copy.deepcopy(self.raw)
        matched = frames if matched is None else matched
        s["pvclient"].update(frames=frames, matched=matched, rtp_mismatches=frames - matched)
        for st, (p50, p95) in VALUES.items():
            p50, p95 = values.get(st, (p50 + i * STEP[st], p95 + i * STEP[st]))
            s["pvclient"]["stages"][st].update(n=matched if n is None else n, p50=p50, p95=p95)
        return s

    def tool(self, *args, code=0):
        r = subprocess.run([sys.executable, TOOL, *args], capture_output=True, text=True)
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        self.assertLessEqual(len(r.stdout.splitlines()), 20)
        self.assertEqual(r.stderr, "")
        self.assertEqual("COULD NOT CHECK: " in r.stdout, code == 2, r.stdout)
        return r.stdout

    def check(self, summary, baseline="none.json", *more, code=0, **context):
        """The output, which is also in the log."""
        context = [a for k, v in dict(CONTEXT, **context).items() for a in ("--" + k, v)]
        out = self.tool("check", "--summary", self.save("join.json", summary), "--baseline", self.path(baseline),
                        "--log", self.path("log.txt"), *context, *more, code=code)
        self.assertEqual(self.read("log.txt"), out)
        return out

    def logs(self, *summaries, **context):
        files = []
        for i, s in enumerate(summaries):
            self.check(s, **context)
            files.append(self.save("%d.txt" % (101 + i), self.read("log.txt")))
        return files

    def update(self, *files, code=0):
        return self.tool("update", "--logs", *files, "--out", self.path("base.json"), "--note", "test", code=code)

    def baseline(self, tolerance=TOLERANCE, runs=10):
        """base.json, with a limit unless tolerance is None. -> its content"""
        if not os.path.exists(self.path("base.json")):
            self.update(*self.logs(*(self.summary(i=i) for i in range(runs))))
        base = json.loads(self.read("base.json"))
        if tolerance is not None:
            base["tolerance"] = copy.deepcopy(tolerance)
        self.save("base.json", base)
        return base

    def refused(self, base, reason):
        self.save("bad.json", base)
        self.assertIn(reason, self.check(self.summary(), "bad.json", code=2))

    # ---- check

    def test_within_the_limits(self):
        self.baseline()
        out = self.check(self.summary(i=22), "base.json")
        self.assertIn("H p50 7.200, baseline 5.450, limit 7.250: ok", out)
        self.assertEqual(out.splitlines()[-1], "within the limits")
        self.assertNotIn("REGRESSED", out)

    def test_each_value_has_its_own_limit(self):
        self.baseline()
        for st in STAGES:
            for p in (0, 1):
                with self.subTest(stage=st, percentile=p):
                    v = [VALUES[st][0], VALUES[st][1] + (0 if p else 20 * STEP[st])]
                    v[p] = VALUES[st][p] + (24.5 if p else 22.5) * STEP[st] + 0.0001
                    out = self.check(self.summary(**{st: v}), "base.json", code=1)
                    self.assertIn("%s %s %.3f, baseline %.3f, limit " % (
                        st, ("p50", "p95")[p], v[p], VALUES[st][p] + 4.5 * STEP[st]), out)
                    self.assertEqual(out.count(": OVER"), 1)
                    self.assertEqual(out.splitlines()[-1], "REGRESSED: 1 value(s) over the limit")

    def test_the_limit_itself_is_within(self):
        self.baseline()
        self.check(self.summary(H=(7.25, 10.45)), "base.json")

    def test_faster_is_no_regression(self):
        self.baseline()
        self.check(self.summary(H=(0.1, 0.1)), "base.json")

    def test_without_a_tolerance_it_only_reports(self):
        self.baseline(None)
        out = self.check(self.summary(S=(50.0, 90.0)), "base.json")
        self.assertIn("S p95 90.000, baseline 0.069\n", out)
        self.assertIn("REPORT ONLY: the baseline (10 runs) has no tolerance", out)
        self.assertNotIn("ok", out)

    def test_missing_baseline_prints_the_candidate(self):
        out = self.check(self.summary(matched=2690))
        run = json.loads(out.splitlines()[0].partition("BASELINE-CANDIDATE ")[2])
        self.assertEqual((run["context"], run["frames"], run["matched"]), (CONTEXT, 2700, 2690))
        self.assertEqual(list(run["stages"]), STAGES)
        self.assertEqual(run["stages"]["H"], {"p50_ms": 5.4, "p95_ms": 8.4})
        self.assertIn("2690 of 2700 frames matched, 99.6 % (want at least 2000 and 95 %)", out)
        self.assertIn("REPORT ONLY: no baseline", out)

    def test_too_few_frames(self):
        self.baseline()
        for baseline in ("base.json", "none.json"):
            self.check(self.summary(2000), baseline)
            self.check(self.summary(2105, matched=2000), baseline)
            for bad in (self.raw, self.summary(1999), self.summary(2106, matched=2000), self.summary(2700, matched=20),
                        self.summary(2700, matched=20, n=2700), self.summary(n=1999), self.summary(n=2701)):
                out = self.check(bad, baseline, code=2)
                self.assertIn("want at least 2000 and 95 %", out)
                self.assertNotIn("BASELINE-CANDIDATE", out)

    def test_bad_input(self):
        self.baseline()
        text = json.dumps(self.summary(S=(77, 99)))
        no_stage = self.summary()
        del no_stage["pvclient"]["stages"]["S"]
        no_count = self.summary()
        del no_count["pvclient"]["matched"]
        for name, bad in (("empty", ""), ("cut", text[:100]), ("list", "[]"), ("no section", "{}"), ("deep", "[" * 200000),
                          ("no stages", {"pvclient": {}}), ("stage list", {"pvclient": {"stages": []}}),
                          ("no stage", no_stage), ("no count", no_count),
                          ("400 digits", text.replace("77", "1" + "0" * 400)), ("5000 digits", text.replace("77", "1" * 5000))):
            for baseline in ("base.json", "none.json"):
                with self.subTest(name, baseline=baseline):
                    self.check(bad, baseline, code=2)
        for value in ("1", None, True, float("nan"), float("inf")):
            with self.subTest(value=value):
                self.check(self.summary(S=(value, 100.0)), "base.json", code=2)
        with open(self.path("bytes.json"), "wb") as f:
            f.write(b"\xff\xfe")
        context = [a for k, v in CONTEXT.items() for a in ("--" + k, v)]
        for name in ("absent.json", "bytes.json", "."):
            self.tool("check", "--summary", self.path(name), "--baseline", self.path("base.json"), *context, code=2)
        self.tool("check", "--summary", self.save("join.json", self.summary()), "--baseline", self.path("base.json"),
                  "--log", self.path("absent/log.txt"), *context, code=2)

    def test_impossible_times(self):
        for bad in ({"H": (5.0, 4.9)}, {"H": (0, 1.0)}, {"Hq": (-1.0, 1.0)}, {"S": (0, 0)}):
            with self.subTest(bad):
                self.assertIn("impossible", self.check(self.summary(**bad), code=2))
        self.check(self.summary(N=(-0.2, -0.1)))

    def test_another_context(self):
        self.baseline()
        for key in CONTEXT:
            with self.subTest(key):
                out = self.check(self.summary(), "base.json", code=2, **{key: "other"})
                self.assertIn("this run and the baseline differ: %s other / %s\n" % (key, CONTEXT[key]), out)
                # Or no run on a new card or driver could be recorded
                self.assertIn("BASELINE-CANDIDATE {", out)
                self.assertIn("the %s is unknown" % key, self.check(self.summary(), code=2, **{key: " "}))

    def test_bad_baseline(self):
        good = self.baseline()
        for name, change in (("version", {"version": 2}), ("stages", {"stages": {}}), ("no runs", {"runs": []}),
                             ("runs", {"runs": None}), ("run", {"runs": [1]}), ("typo", {"tolerence": TOLERANCE}),
                             ("surrogate", {"runs": [dict(good["runs"][0], run="\ud800")] * 2})):
            with self.subTest(name):
                self.check(self.summary(), os.path.basename(self.save("bad.json", dict(good, **change))), code=2)
        for text in ("{", "[]", "[" * 200000):
            self.check(self.summary(), os.path.basename(self.save("bad.json", text)), code=2)
        os.symlink("absent", self.path("link.json"))
        for name in (".", "link.json"):
            self.check(self.summary(), name, code=2)

    def test_the_tolerance_needs_every_stage_and_no_other_key(self):
        base = self.baseline()
        flat = {"p50_abs_ms": 1.0, "p50_rel": 0.15, "p95_abs_ms": 2.0, "p95_rel": 0.25}
        for tolerance in ({}, None, flat, dict(TOLERANCE, A=TOLERANCE["H"]), dict(TOLERANCE, S={}),
                          dict(TOLERANCE, S={"p50_ms": 0.036}), {k: v for k, v in TOLERANCE.items() if k != "Hq"}):
            with self.subTest(tolerance):
                self.refused(dict(base, tolerance=tolerance), "tolerance")

    def test_a_limit_lies_one_to_two_spreads_above_the_slowest_run(self):
        base = self.baseline()
        for st in STAGES:
            for p in ("p50_ms", "p95_ms"):
                for steps, ok in ((-1, 0), (0, 0), (4.6, 0), (13.4, 0), (13.5, 1), (22.5, 1), (22.6, 0), (1e9, 0)):
                    with self.subTest(stage=st, percentile=p, steps=steps):
                        base["tolerance"] = copy.deepcopy(TOLERANCE)
                        base["tolerance"][st][p] = steps * STEP[st]
                        if ok:
                            self.save("bad.json", base)
                            self.check(self.summary(), "bad.json")
                        else:
                            self.refused(base, "tolerance %s %s gives the limit" % (st, p))

    def test_no_limit_without_a_spread(self):
        flat = {"H": (5.0, 8.0)}
        self.update(*self.logs(*(self.summary(i=i, **flat) for i in range(10))))
        self.refused(self.baseline(dict(TOLERANCE, H={"p50_ms": 0, "p95_ms": 0})), "tolerance H p50_ms")

    def test_a_limit_needs_ten_runs(self):
        self.refused(self.baseline(runs=9), "at least 10 runs, this has 9")

    def test_runs_and_medians_must_agree(self):
        good = self.baseline()
        with self.subTest("a median"):
            base = copy.deepcopy(good)
            base["stages"]["H"]["p50_ms"] = 5.4501
            self.refused(base, "not the medians")
        with self.subTest("a copied run"):
            base = copy.deepcopy(good)
            base["runs"][3] = dict(base["runs"][2], run="copy")
            self.refused(base, "the same run twice")
        with self.subTest("a name twice"):
            base = copy.deepcopy(good)
            base["runs"][3]["run"] = "101"
            self.refused(base, "two runs are named 101")
        with self.subTest("one stage only"):
            base = copy.deepcopy(good)
            for part in base["runs"] + [base]:
                part["stages"] = {"Hq": part["stages"]["Hq"]}
            base["tolerance"] = {"Hq": TOLERANCE["Hq"]}
            self.refused(base, "want H, Hq, S, N; found Hq")
        with self.subTest("a short run"):
            base = copy.deepcopy(good)
            base["runs"][3]["matched"] = 20
            self.refused(base, "20 of 2700 frames")
        with self.subTest("a run on another card"):
            base = copy.deepcopy(good)
            base["runs"][3]["context"]["card"] = "other"
            self.refused(base, "104 and 101 differ: card other / Test GPU")

    def test_section_tv(self):
        def tv(p50, *stages):
            stage = {"n": 2700, "p50": p50, "p95": 9.0}
            return {"tv": {"frames": 2700, "matched": 2700, "stages": {st: stage for st in stages}}}
        out = self.check(tv(5.0, "D", "K", "P", "total"), "none.json", "--section", "tv")
        self.assertEqual(list(json.loads(out.splitlines()[0].partition(" ")[2])["stages"]), ["D", "K", "P"])
        self.check(tv(5.0, "D"), code=2)
        self.check(tv(5.0, "total"), "none.json", "--section", "tv", code=2)
        self.save("9.txt", out)
        self.tool("update", "--logs", self.path("9.txt"), "--out", self.path("tv.json"), "--note", "x", "--section", "tv")
        self.check(tv(6.0, "D", "K", "P"), "tv.json", "--section", "tv")
        for stages in (("D", "K"), ("D", "K", "P", "A")):
            self.assertIn("differ: stages", self.check(tv(6.0, *stages), "tv.json", "--section", "tv", code=2))

    # ---- update

    def test_update_takes_the_median_and_sets_no_limit(self):
        logs = self.logs(self.summary(H=(3.0, 5.0)), self.summary(H=(3.4, 7.0)), self.summary(H=(6.0, 6.0)))
        out = self.update(*logs)
        base = json.loads(self.read("base.json"))
        self.assertEqual(base["stages"]["H"], {"p50_ms": 3.4, "p95_ms": 6.0})
        self.assertEqual(list(base), ["version", "note", "runs", "stages"])
        self.assertEqual([r["run"] for r in base["runs"]], ["101", "102", "103"])
        self.assertEqual((base["runs"][2]["context"], base["runs"][2]["frames"]), (CONTEXT, 2700))
        # The spread is 3, so the limit may be 9 to 12
        self.assertIn("H p50 3.000 to 6.000, median 3.400, tolerance 5.6000 to 8.6000", out)

    def test_update_reads_a_timestamped_job_log(self):
        self.logs(self.summary())
        text = "".join("2026-12-22T01:02:03Z %s\n" % line for line in self.read("101.txt").splitlines())
        self.update(self.save("7.log", text))

    def test_update_never_overwrites_a_baseline(self):
        self.baseline()
        before = self.read("base.json")
        self.assertIn("exists", self.update(*self.logs(self.summary()), code=2))
        self.assertEqual(self.read("base.json"), before)

    def test_update_refuses(self):
        one, two = self.logs(self.summary(i=1), self.summary(i=2))
        other = self.save("other.txt", self.read("102.txt").replace("Test GPU", "Other GPU"))
        os.mkdir(self.path("a"))
        for files, reason in (((one, self.save("9.txt", self.read("101.txt"))), "the same run twice"),
                              ((one, self.save("a/101.txt", self.read("102.txt"))), "two runs are named 101"),
                              ((one, other), "differ: card Other GPU / Test GPU"),
                              ((self.save("both.txt", self.read("101.txt") + self.read("102.txt")),), "2 candidate lines"),
                              ((self.save("none.txt", "x\n"),), "0 candidate lines"),
                              ((self.save("cut.txt", self.read("101.txt")[:60]),), "bad input"),
                              ((self.save("short.txt", self.read("101.txt").replace('"matched": 2700', '"matched": 20')),),
                               "20 of 2700 frames")):
            with self.subTest(reason):
                self.assertIn(reason, self.update(*files, code=2))
                self.assertFalse(os.path.exists(self.path("base.json")))


if __name__ == "__main__":
    unittest.main()
