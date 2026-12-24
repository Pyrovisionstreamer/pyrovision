#!/usr/bin/env python3
"""Tests of join_traces.py and sf_latency.sh on synthetic traces with known stage times, clock
offsets and drift, and on a real loopback pair (testdata/, engine release 7 test instance,
2026-10-22). No device, no engine needed:

    python3 tools/latency/test_join_traces.py
"""
import io
import os
import random
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import join_traces as jt  # noqa: E402


class Args:
    def __init__(self, **kw):
        self.engine = self.pvclient = self.tv = self.sf = self.csv = self.json = None
        self.__dict__.update(kw)


def write(path, lines):
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")


# Known per-frame stages (ms) of the synthetic chain
H_MS, S_MS, N_MS, A_MS, W_MS, D_MS, K_MS, P_MS = 3.6, 0.8, 2.5, 0.6, 0.3, 4.8, 0.2, 21.0


def synth(n=600, fps=60, tv=False, tv_offset_ns=0, tv_drift=0.0, li_epoch_ns=0, li_drift=0.0, seed=1):
    """Engine records plus one client trace. Host clock = CLOCK_MONOTONIC of the PC.

    The client's LiGetMicroseconds runs at (1 + li_drift), epoch at li_epoch_ns of its
    CLOCK_MONOTONIC. The TV's CLOCK_MONOTONIC = host - tv_offset_ns, drifting by tv_drift
    (relative rate). Returns (engine lines, client lines, sf lines)."""
    rnd = random.Random(seed)
    t0_host = 9_000_000_000_000  # 2.5 h of uptime: every clock stays positive
    period = 1e9 / fps
    eng, cli, sf = [], [], []

    def tv_of_host(h):  # TV CLOCK_MONOTONIC for a host time
        return int((h - t0_host) * (1 + tv_drift) + t0_host - tv_offset_ns)

    def client_mono(h):
        return tv_of_host(h) if tv else h

    def li_of_mono(m):  # client LiGetMicroseconds for a client CLOCK_MONOTONIC
        return int(((m - li_epoch_ns) * (1 + li_drift)) / 1000)

    if tv:
        cli.append("# pyrovision frametrace v1 synthetic")
    else:
        cli.append("# pvclient trace: mono_ms frame type bytes host_ms receive_us enqueue_us rtp [LOSS]")
    # clock pairs every 10 s
    for k in range(0, int(n / fps) + 2, 10):
        m = client_mono(t0_host + int(k * 1e9))
        cli.append("# clock mono_ns=%d li_us=%d" % (m, li_of_mono(m)) if not tv
                   else "# clock li_us=%d mono_ns=%d" % (li_of_mono(m), m))
    if tv:
        # /v1/time bursts every 10 s: 10 jittery, asymmetric exchanges; the fastest is symmetric
        # (0.4 ms each way), so the best offset is exact to rounding
        for k in range(0, int(n / fps) + 2, 10):
            base = t0_host + int(k * 1e9)
            for j in range(10):
                up = 400_000 if j == 3 else rnd.randint(500_000, 6_000_000)
                down = 400_000 if j == 3 else rnd.randint(500_000, 6_000_000)
                h_rx = base + j * 30_000_000
                h_tx = h_rx + 20_000
                cli.append("# hosttime t0_ns=%d rx_ns=%d tx_ns=%d t3_ns=%d"
                           % (tv_of_host(h_rx - up), h_rx, h_tx, tv_of_host(h_tx + down)))
        cli.append(",".join(["frame", "rtp", "host_us10", "receive_us", "enqueue_us", "submit_ns", "queued_ns", "pts_us",
                             "output_ns", "release_ns", "target_ns", "rendered_ns", "status"]))
    for i in range(1, n + 1):
        cap = t0_host + int(i * period)
        header = cap + int(H_MS * 1e6)
        send = header + int(S_MS * 1e6)
        rtp = (i * 1500) & 0xffffffff
        eng.append("kind=rtp frame=%d timestamp_source=drm raw_ns=%d rtp=%d send_ns=%d wall_ns=%d header_ns=%d "
                   "host_us10=%d enqueue_ns=%d pop_ns=%d bytes=50000 packets=40 idr=%d"
                   % (i, cap, rtp, send, 1_790_000_000_000_000_000 + cap, header, int(H_MS * 10), header - 300_000,
                      header - 200_000, 1 if i == 1 else 0))
        enq_h = send + int(N_MS * 1e6)
        recv_h = enq_h - int(A_MS * 1e6)
        enq_c, recv_c = client_mono(enq_h), client_mono(recv_h)
        if not tv:
            cli.append("%.6f %d %d %d %.1f %d %d %d" % ((enq_c + W_MS * 1e6) / 1e6, i, 1 if i == 1 else 0, 50000, H_MS,
                                                        li_of_mono(recv_c), li_of_mono(enq_c), rtp))
        else:
            submit = enq_c + int(W_MS * 1e6)
            output = submit + int(D_MS * 1e6)
            release = output + int(K_MS * 1e6)
            rendered = release + int(P_MS * 1e6)
            fence = release + int((P_MS + 1.0) * 1e6)  # the fence is 1 ms after onFrameRendered here
            cli.append(",".join(str(x) for x in [i, rtp, int(H_MS * 10), li_of_mono(recv_c), li_of_mono(enq_c), submit,
                                                 submit + 50_000, 1000 + i * 16_667, output, release, release, rendered,
                                                 "shown"]))
            sf.append("%d %d %d" % (release, fence, output))
    return eng, cli, sf


class SyntheticTests(unittest.TestCase):
    def run_join(self, **kw):
        with tempfile.TemporaryDirectory() as d:
            paths = {}
            for k, lines in kw.items():
                paths[k] = os.path.join(d, k)
                write(paths[k], lines)
            return jt.run(Args(**paths), out=io.StringIO())

    def assertStage(self, stages, name, expect, tol):
        self.assertIn(name, stages)
        self.assertAlmostEqual(stages[name]["mean"], expect, delta=tol, msg=name)
        self.assertLessEqual(stages[name]["max"] - stages[name]["min"], 2 * tol, msg=name)

    def test_loopback_with_library_clock_drift(self):
        # LiGetMicroseconds: epoch 13 s into CLOCK_MONOTONIC, 80 ppm fast (a stress value; real
        # MONOTONIC_RAW vs slewed MONOTONIC drift is far less)
        eng, cli, _ = synth(n=1200, li_epoch_ns=13_000_000_000, li_drift=80e-6)
        r = self.run_join(engine=eng, pvclient=cli)["pvclient"]
        self.assertEqual(r["matched"], 1200)
        self.assertEqual(r["rtp_mismatches"], 0)
        s = r["stages"]
        for name, v in (("H", H_MS), ("S", S_MS), ("N", N_MS), ("A", A_MS), ("W", W_MS)):
            self.assertStage(s, name, v, 0.01)
        self.assertAlmostEqual(s["Hq"]["mean"], 0.1, delta=0.001)
        self.assertAlmostEqual(s["total"]["mean"], H_MS + S_MS + N_MS + W_MS, delta=0.02)

    def test_tv_with_offset_drift_and_asymmetric_paths(self):
        # TV clock 4321.987 s behind the PC, 25 ppm fast; library clock with its own epoch
        eng, cli, sf = synth(n=1800, tv=True, tv_offset_ns=4_321_987_000_123, tv_drift=25e-6,
                             li_epoch_ns=7_000_000_000, li_drift=-15e-6)
        r = self.run_join(engine=eng, tv=cli)["tv"]
        self.assertEqual(r["matched"], 1800)
        self.assertEqual(r["bursts"], 4)
        s = r["stages"]
        # N crosses the clocks: exact to well under the best sample's 0.4 ms one-way, as that
        # sample is symmetric; drift between bursts is interpolated
        self.assertStage(s, "N", N_MS, 0.02)
        for name, v in (("H", H_MS), ("S", S_MS), ("W", W_MS), ("D", D_MS), ("K", K_MS), ("P", P_MS)):
            self.assertStage(s, name, v, 0.02)
        self.assertAlmostEqual(s["A"]["mean"], A_MS, delta=0.02)
        total = H_MS + S_MS + N_MS + W_MS + D_MS + K_MS + P_MS
        self.assertAlmostEqual(s["total"]["mean"], total, delta=0.05)
        # with SurfaceFlinger's fences P is the fence (1 ms later in this synthetic chain)
        r = self.run_join(engine=eng, tv=cli, sf=sf)["tv"]
        self.assertStage(r["stages"], "P", P_MS + 1.0, 0.02)

    def test_without_host_times_the_tv_stages_still_split(self):
        eng, cli, _ = synth(n=300, tv=True, tv_offset_ns=10**12)
        cli = [line for line in cli if not line.startswith("# hosttime")]
        r = self.run_join(engine=eng, tv=cli)["tv"]
        self.assertNotIn("N", r["stages"])
        self.assertStage(r["stages"], "D", D_MS, 0.01)
        self.assertStage(r["stages"], "H", H_MS, 0.01)

    def test_rtp_mismatch_and_session_choice(self):
        eng1, cli, _ = synth(n=300, seed=1)
        # a second engine session (frame numbers restart) whose rtp values differ
        eng2 = [line.replace(" rtp=", " rtp=9") for line in eng1]
        r = self.run_join(engine=eng2 + eng1, pvclient=cli)["pvclient"]
        self.assertEqual(r["matched"], 300)      # the second session matches
        self.assertEqual(r["rtp_mismatches"], 0)
        r = self.run_join(engine=eng2, pvclient=cli)["pvclient"]
        self.assertEqual(r["matched"], 0)
        self.assertEqual(r["rtp_mismatches"], 300)

    def test_interleaved_sessions_are_told_apart_by_session(self):
        eng1, cli, _ = synth(n=300, seed=1)
        # another client's concurrent session (engine patch 0023 names each record's session):
        # its records interleave with ours and its rtp values differ
        eng2 = [line.replace(" rtp=", " rtp=9") + " session=0xb" for line in eng1]
        mixed = [x for pair in zip((line + " session=0xa" for line in eng1), eng2) for x in pair]
        r = self.run_join(engine=mixed, pvclient=cli)["pvclient"]
        self.assertEqual(r["matched"], 300)
        self.assertEqual(r["rtp_mismatches"], 0)
        self.assertEqual(len(jt.parse_engine(mixed)), 2)
        # a session address reused by a later stream (frame numbers restart) is a new session
        self.assertEqual(len(jt.parse_engine(mixed + [line + " session=0xa" for line in eng1])), 3)

    def test_offset_from_one_burst_and_negative_round_trips(self):
        f, bursts = jt.host_offset([(100, 1_000_150, 1_000_160, 300), (5, 100, 100, 1)])
        self.assertEqual(len(bursts), 1)
        self.assertEqual(f(0), 999_955)
        self.assertEqual(jt.host_offset([]), (None, []))

    def test_sf_parser_skips_pending_and_headers(self):
        sf = jt.parse_sf(["16666666", "100 200 50", "0 0 0", "300 9223372036854775807 280", "# sample 1", "100 200 50"])
        self.assertEqual(sf, {100: 200})


class RealLoopbackTest(unittest.TestCase):
    def test_engine_and_pvclient_agree_on_frame_and_rtp(self):
        r = jt.run(Args(engine=os.path.join(HERE, "testdata", "loopback-engine.trace"),
                        pvclient=os.path.join(HERE, "testdata", "loopback-pvclient.trace")), out=io.StringIO())
        p = r["pvclient"]
        self.assertGreaterEqual(p["matched"], 130)
        self.assertEqual(p["matched"], p["frames"])
        self.assertEqual(p["rtp_mismatches"], 0)
        s = p["stages"]
        # loopback: last packet sent -> frame complete is about 0 (send_ns is taken after the
        # last send returns); the library-clock conversion must keep it there
        self.assertLess(abs(s["N"]["p50"]), 0.2)
        self.assertGreater(s["H"]["p50"], 0.5)      # captured frames carry a real host time
        self.assertLess(s["S"]["p50"], 1.0)


class SfLatencyScriptTest(unittest.TestCase):
    def test_with_a_fake_adb(self):
        with tempfile.TemporaryDirectory() as d:
            fake = os.path.join(d, "fake-adb")
            want = "\'SurfaceView[ca.pyrovision.tv/ca.pyrovision.tv.core.Game](BLAST)#12\'"
            write(fake, [
                "#!/bin/sh",
                'if [ "$4" = "--list" ]; then',
                '  printf "Display 0 HWC layer\\r\\nSurfaceView[ca.pyrovision.tv/ca.pyrovision.tv.core.Game](BLAST)#12\\r\\nStatusBar#3\\r\\n"',
                'elif [ "$4" = "--latency" ] && [ "$5" = "%s" ]; then' % want,
                '  printf "16666666\\r\\n1000 1500 900\\r\\n2000 2600 1900\\r\\n0 0 0\\r\\n"',
                'else echo "unexpected: $*" >&2; exit 3; fi',
            ])
            os.chmod(fake, os.stat(fake).st_mode | stat.S_IEXEC)
            out = os.path.join(d, "sf.txt")
            env = dict(os.environ, ADB=fake, SF_INTERVAL="0.2")
            p = subprocess.run(["bash", os.path.join(HERE, "sf_latency.sh"), out, "1"], env=env,
                               capture_output=True, text=True)
            self.assertEqual(p.returncode, 0, p.stderr)
            self.assertIn("layer [SurfaceView[ca.pyrovision.tv/ca.pyrovision.tv.core.Game](BLAST)#12]", p.stderr)
            with open(out) as f:
                text = f.read()
            self.assertIn("# sample ", text)
            self.assertEqual(jt.parse_sf(text.splitlines()), {1000: 1500, 2000: 2600})

    def test_whole_name_only_when_asked(self):
        # Android 11 lists a layer's container, which has no frames, first
        with tempfile.TemporaryDirectory() as d:
            fake = os.path.join(d, "fake-adb")
            write(fake, ["#!/bin/sh", 'if [ "$4" = "--list" ]; then printf "ab12 Launcher#0\\r\\nLauncher#0\\r\\n"; fi'])
            os.chmod(fake, os.stat(fake).st_mode | stat.S_IEXEC)
            for whole, layer in (("1", "Launcher#0"), ("", "ab12 Launcher#0")):
                p = subprocess.run(["bash", os.path.join(HERE, "sf_latency.sh"), os.path.join(d, "o"), "1", "Launcher#0"],
                                   env=dict(os.environ, ADB=fake, SF_INTERVAL="0.2", SF_WHOLE_NAME=whole), capture_output=True, text=True)
                self.assertIn(f"layer [{layer}]", p.stderr)

    def test_no_layer_fails_clearly(self):
        with tempfile.TemporaryDirectory() as d:
            fake = os.path.join(d, "fake-adb")
            write(fake, ["#!/bin/sh", 'printf "StatusBar#3\\n"'])
            os.chmod(fake, os.stat(fake).st_mode | stat.S_IEXEC)
            p = subprocess.run(["bash", os.path.join(HERE, "sf_latency.sh"), os.path.join(d, "o"), "1"],
                               env=dict(os.environ, ADB=fake), capture_output=True, text=True)
            self.assertEqual(p.returncode, 1)
            self.assertIn("no layer matching", p.stderr)


if __name__ == "__main__":
    unittest.main()
