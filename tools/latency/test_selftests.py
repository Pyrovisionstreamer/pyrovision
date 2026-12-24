#!/usr/bin/env python3
"""The accuracy selftests pass, and fail when a delay is wrong. Needs ffmpeg:

    python3 tools/latency/test_selftests.py
"""
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
# test.sh --ci sets it. The reason starts with "long:", so that test.sh names the test
long = unittest.skipIf(os.environ.get("PV_SHORT_TESTS"), "long: run it by hand")


class SelftestsTest(unittest.TestCase):
    def selftest(self, script, *args, bias=None):
        """(exit status, last line, whole output)"""
        env = {k: v for k, v in os.environ.items() if k != "PV_SELFTEST_BIAS_MS"}
        if bias:
            env["PV_SELFTEST_BIAS_MS"] = bias
        with tempfile.TemporaryDirectory() as tmp:
            r = subprocess.run([sys.executable, os.path.join(HERE, script), tmp, *args], env=env,
                               capture_output=True, text=True)
        out = r.stdout + r.stderr
        return r.returncode, (out.splitlines() or [""])[-1], out

    def test_samples_selftest_passes(self):
        # 10 s have too few flips for the drift check of g2g_samples.py
        code, last, out = self.selftest("selftest_samples.py", "--duration", "20")
        self.assertEqual((code, last), (0, "PASS 15/15"), out)

    def test_samples_selftest_fails_on_bias(self):
        # Only the accuracy cases measure anything
        code, last, out = self.selftest("selftest_samples.py", "--duration", "10", "--only", "0", "1", "5", "9", "14", bias="1.7")
        self.assertEqual((code, last), (1, "FAIL 4/5"), out)

    def test_g2g_selftest_passes(self):
        # Case 3 is the furthest from the limits in so short a video. 10 is the dim TV. 6 alone has
        # --capture-fps, and in 8 s its mean error is 0.95 of the 1 ms allowed
        for cases, seconds in ((("3", "10"), "8"), (("6",), "16")):
            with self.subTest(cases=cases):
                code, last, out = self.selftest("selftest_g2g.py", "--only", *cases, "--duration", seconds)
                self.assertEqual((code, last), (0, f"PASS {len(cases)}/{len(cases)}"), out)

    @long  # the short run has the samples selftest's, which counts the errors with the same code
    def test_g2g_selftest_fails_on_bias(self):
        code, last, out = self.selftest("selftest_g2g.py", "--only", "3", "--duration", "8", bias="5")
        self.assertEqual((code, last), (1, "FAIL 1/1"), out)


if __name__ == "__main__":
    unittest.main()
