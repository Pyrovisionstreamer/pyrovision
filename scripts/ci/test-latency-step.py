#!/usr/bin/env python3
"""Runs the script of engine.yml's step "Advisory: stage times against the baseline" (job
x11-smoke) on the recorded traces in tools/latency/testdata, with a stand-in nvidia-smi. No GPU,
no engine: whether the real stream gives such traces shows only on the GPU runner.

    python3 scripts/ci/test-latency-step.py
"""
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
STREAM = "Advisory: PyroWave X11 stream timings"
STEP = "Advisory: stage times against the baseline"


def x11_steps():
    """[(name, text)] of the x11-smoke job's steps, in order."""
    text = (ROOT / ".gitea/workflows/engine.yml").read_text()
    job = re.search(r"^  x11-smoke:\n(.*?)(?=^  \S)", text, re.M | re.S).group(1)
    steps = re.split(r"^      - ", job.split("    steps:\n", 1)[1], flags=re.M)[1:]
    return [(re.match(r'(?:name: |uses: )"?([^"\n]*)', s).group(1), s) for s in steps]


class LatencyStep(unittest.TestCase):
    def setUp(self):
        self.steps = x11_steps()
        self.names = [n for n, _ in self.steps]
        self.assertIn(STEP, self.names)
        self.text = self.steps[self.names.index(STEP)][1]
        tmp = tempfile.TemporaryDirectory(prefix="test-latency-step-")
        self.addCleanup(tmp.cleanup)
        self.dir = pathlib.Path(tmp.name)
        self.kept = self.dir / "x11-stream-kept"
        self.kept.mkdir()
        shutil.copytree(ROOT / "tools/latency", self.dir / "tools/latency", ignore=shutil.ignore_patterns("__pycache__"))
        bin_ = self.dir / "bin"
        bin_.mkdir()
        self.smi = bin_ / "nvidia-smi"
        self.smi.write_text("#!/bin/sh\necho 'Test GPU, 1.2.3'\n")
        self.smi.chmod(0o755)

    def traces(self, copies=16):
        """The recorded pair, 137 frames, that many times in a row: the check wants a full stream."""
        data = ROOT / "tools/latency/testdata"
        engine, client = [], []
        for i in range(copies):
            frames, ns = i * 1000, i * 10**10

            def later(match):
                key, value = match.group(1), int(match.group(2))
                return "%s=%d" % (key, value + (frames if key == "frame" else ns))
            for line in (data / "loopback-engine.trace").read_text().splitlines():
                # Every frame gets a capture time, as in the X11 runs; the recorded session has 15
                line = line.replace("synthetic_ns=", "frame_ns=")
                engine.append(re.sub(r"\b(frame|\w+_ns)=(\d+)", later, line))
            for line in (data / "loopback-pvclient.trace").read_text().splitlines():
                f = line.split(" ")
                if line.startswith("# clock"):
                    if i == 0:
                        client.append(line)
                elif not line.startswith("#"):
                    f[1], f[5], f[6] = int(f[1]) + frames, int(f[5]) + ns // 1000, int(f[6]) + ns // 1000
                    client.append(" ".join(map(str, f)))
        (self.kept / "engine-timing.trace").write_text("\n".join(engine) + "\n")
        (self.kept / "pvclient.trace").write_text("\n".join(client) + "\n")

    def run_step(self):
        script = textwrap.dedent(self.text.split("run: |\n", 1)[1])
        self.assertNotIn("${{", script)
        # How the runner starts a step with shell: bash
        return subprocess.run(["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script], cwd=self.dir,
                              env=dict(os.environ, PATH="%s:%s" % (self.dir / "bin", os.environ["PATH"])),
                              capture_output=True, text=True)

    def test_order_and_advisory(self):
        """After the streams, before the upload, and a failure can't fail the job."""
        stream = next(i for i, n in enumerate(self.names) if n.startswith(STREAM))
        upload = next(i for i, n in enumerate(self.names) if n.startswith("actions/upload-artifact"))
        self.assertLess(stream, self.names.index(STEP))
        self.assertLess(self.names.index(STEP), upload)
        self.assertIn("\n        continue-on-error: true\n", self.text)
        self.assertIn("for arm in per-frame kept transfer", self.steps[stream][1])
        for name in ("pvclient.trace", "join.json", "baseline.txt"):
            self.assertIn("\n            x11-stream-*/%s\n" % name, self.steps[upload][1])

    def could_not_check(self, reason):
        r = self.run_step()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        log = (self.kept / "baseline.txt").read_text()
        self.assertTrue(log.startswith("COULD NOT CHECK: "), log)
        self.assertIn(reason, log)
        self.assertTrue(r.stdout.endswith(log), r.stdout)
        self.assertNotIn("Traceback", r.stdout + r.stderr)
        return r.stdout

    def test_good_traces_give_a_candidate(self):
        self.traces()
        r = self.run_step()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = (self.kept / "baseline.txt").read_text()
        self.assertTrue(r.stdout.endswith(log), r.stdout)
        run = json.loads(log.splitlines()[0].partition("BASELINE-CANDIDATE ")[2])
        self.assertEqual(run["context"], {"card": "Test GPU", "driver": "1.2.3", "resolution": "1920x1080",
                                          "codec": "pyrowave", "scenario": "x11-pyrowave-1080p60"})
        self.assertEqual((run["frames"], run["matched"], list(run["stages"])), (2192, 2192, ["H", "Hq", "S", "N"]))
        self.assertIn("REPORT ONLY: no baseline at tools/latency/baselines/x11-pyrowave-1080p60.json", log)

    def test_the_path_is_the_baseline(self):
        """A mistyped path would only report, for ever."""
        path = "tools/latency/baselines/x11-pyrowave-1080p60.json"
        self.assertIn(" --baseline %s " % path, self.text)
        self.assertIn(path, (ROOT / "docs/design/latency-measurement.md").read_text())
        if (ROOT / path).parent.exists():
            self.assertTrue((ROOT / path).is_file())

    def test_the_stream_is_what_the_context_says(self):
        stream = next(text for name, text in self.steps if name.startswith(STREAM))
        self.assertIn('"x11-stream-$arm" 1920x1080 ', stream)
        self.assertIn("X11_SMOKE_STREAM_SECS=45 ", stream)

    def test_the_step_has_a_timeout(self):
        self.assertIn("\n        timeout-minutes: 2\n", self.text)

    def test_no_card_name(self):
        self.traces()
        self.smi.write_text("#!/bin/sh\necho 'NVIDIA-SMI has failed, no driver'\nexit 9\n")
        self.could_not_check("the card is unknown")

    def test_a_short_stream(self):
        self.traces(copies=2)
        self.could_not_check("274 of 274 frames, want at least 2000")

    def test_a_missing_or_empty_trace(self):
        for name in ("pvclient.trace", "engine-timing.trace"):
            with self.subTest(name):
                self.traces()
                (self.kept / name).unlink()
                self.assertIn("No such file or directory: 'x11-stream-kept/%s'" % name, self.could_not_check("join.json"))
        self.traces()
        (self.kept / "pvclient.trace").write_text("")
        self.could_not_check("join.json")


if __name__ == "__main__":
    unittest.main()
