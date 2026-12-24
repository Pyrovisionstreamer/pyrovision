#!/usr/bin/env python3
"""Tests of pvlat.py, the text format the latency sensors write:

    python3 tools/latency/test_pvlat.py
"""
import hashlib
import os
import resource
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pvlat  # noqa: E402

PC = "pc-monotonic:0a1b2c3d"
META = {"source": "synthetic", "domain.ref": PC, "domain.dut": PC}
DUT = "# pvlat-samples 1\n# source=synthetic\n# domain.dut=camera\nt_s,dut\n"
EVENTS = "# pvlat-events 1\n# source=flip\n# domain.ref=camera\n# domain.dut=camera\nchannel,t_s,pol\n"
DELAYS = "# pvlat-delays 1\n# source=osltt\nevent,delay_ms\n"


class PvlatTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name

    def path(self, name):
        return os.path.join(self.dir, name)

    def file(self, text, name="in.csv"):
        p = self.path(name)
        with open(p, "wb") as f:
            f.write(text if isinstance(text, bytes) else text.encode())
        return p

    def rejects(self, text, regex):
        with self.assertRaisesRegex(pvlat.PvlatError, regex):
            pvlat.read(self.file(text))


class Read(PvlatTest):
    def test_rejects_time_going_back(self):
        self.rejects(DUT + "0.002,1\n0.001,2\n", r"line 6: t_s 0.001 < 0.002")

    def test_equal_times_are_allowed(self):
        c = pvlat.read(self.file(DUT + "0.002,1\n0.002,2\n"))
        self.assertEqual(c.channels["dut"].times, [0.002, 0.002])

    def test_event_times_are_ordered_per_channel(self):
        c = pvlat.read(self.file(EVENTS + "ref,1.0,1\nref,2.0,-1\ndut,1.05,1\ndut,2.05,-1\n"))
        self.assertEqual([e["t"] for e in c.events], [1.0, 2.0, 1.05, 2.05])
        self.rejects(EVENTS + "ref,1.0,1\ndut,3.0,1\nref,0.5,-1\n", r"line 8: t_s 0.5 < 1.0")

    def test_rejects_unknown_version(self):
        self.rejects(DUT.replace("samples 1", "samples 2"), "version 2")

    def test_rejects_other_files(self):
        for text in ("", "t_s,dut\n0,1\n", "# pvlat-traces 1\n", "# pvlat-samples\n", b"\x89PNG\xff\xfe\n"):
            with self.subTest(text=text):
                self.rejects(text, "not a pvlat file|unknown kind|not UTF-8")

    def test_rejects_nan(self):
        for row in ("0.0,nan", "nan,1", "0.0,inf", "0.0,1e999"):
            with self.subTest(row=row):
                self.rejects(DUT + row + "\n", "line 5: .* not finite")
        self.rejects(EVENTS + "ref,nan,1\n", "not finite")
        self.rejects(DELAYS + "0,nan\n", "not finite")

    def test_rejects_malformed_rows(self):
        self.rejects(DUT + "0.0\n", "line 5: expected 2 columns, found 1")
        self.rejects(DUT + "0.0,x\n", "line 5: dut 'x' is not a number")
        self.rejects(DELAYS + "one,41.0\n", "line 4: event 'one' is not an integer")

    def test_rejects_a_cut_last_line(self):
        # "1,40.0" cut to "1,4" still parses, as a wrong number
        self.rejects(DELAYS + "0,41.0\n1,4", "line 5: .*cut short")
        self.rejects(DUT + "0.0,190.0\n0.0005,1", "line 6: .*cut short")
        self.rejects(EVENTS + "ref,1.0,1", "line 6: .*cut short")

    def test_rejects_numbers_outside_the_format(self):
        for text in ("4_1.0", "\u0664\u0661", " 41.0", "41.0\r", "0x29"):
            with self.subTest(text=text):
                self.rejects(DUT + "0.0," + text + "\n", "line 5: dut .* is not a number")
                self.rejects(DELAYS + "0," + text + "\n", "line 4: delay_ms .* is not a number")
        self.rejects(EVENTS + "ref,0.0,1\r\n", "line 6: pol must be")
        c = pvlat.read(self.file(DELAYS + "0,-1.5\n1,2e-05\n2,3\n"))
        self.assertEqual(c.delays, [-1.5, 2e-05, 3.0])

    def test_event_numbers_must_increase(self):
        self.rejects(DELAYS + "0,40\n0,40\n", "line 5: event 0 after 0")
        self.rejects(DELAYS + "0,40\n2,41\n1,42\n", "line 6: event 1 after 2")
        self.assertEqual(pvlat.read(self.file(DELAYS + "0,40\n9,41\n10,42\n")).delays, [40.0, 41.0, 42.0])

    def test_rejects_times_that_are_not_seconds(self):
        self.rejects(DUT + "1400120000000,1\n", "line 5: t_s .* not in seconds")
        self.rejects(EVENTS + "ref,1400120000000,1\n", "line 6: t_s .* not in seconds")

    def test_one_samples_file_has_one_clock(self):
        text = f"# pvlat-samples 1\n# source=synthetic\n# domain.ref={PC}\n# domain.dut=camera\nt_s,ref,dut\n"
        self.rejects(text, "clock domains differ: ref pc-monotonic:0a1b2c3d, dut camera")

    def test_units_of_a_literal_file(self):
        self.assertEqual(pvlat.read(self.file(DELAYS + "0,40.0\n1,41.25\n")).delays, [40.0, 41.25])
        c = pvlat.read(self.file(DUT + "0.0005,190.0\n"))
        self.assertEqual(c.channels["dut"], pvlat.Channel([0.0005], [190.0]))
        c = pvlat.read(self.file(EVENTS + "ref,1.5,-1\n"))
        self.assertEqual(c.events, [{"channel": "ref", "t": 1.5, "pol": -1}])

    def test_events_pol_must_be_pm1(self):
        self.rejects(EVENTS + "ref,0.0,0\n", "pol must be 1 or -1")

    def test_rejects_bad_headers(self):
        for header in ("t_s", "t_s,tv", "t_s,dut,dut", "time,dut", "t_s,dut\r"):
            with self.subTest(header=header):
                self.rejects(DUT.replace("t_s,dut", header), "line 4: .*header")
        self.rejects(EVENTS.replace("t_s,pol", "pol,t_s"), "line 5: events header")
        self.rejects(DELAYS.replace("delay_ms", "delay_s") + "0,0.04\n", "line 3: delays header")
        self.rejects("# pvlat-samples 1\n# source=camera\n", "no CSV header")
        self.rejects(EVENTS + "tv,0.0,1\n", "unknown channel 'tv'")

    def test_rejects_bad_meta(self):
        self.rejects(DUT.replace("# source=synthetic\n", ""), "missing meta source=")
        self.rejects(DUT.replace("synthetic", "webcam"), "unknown source 'webcam'")
        self.rejects(DUT.replace("domain.dut", "domain.ref"), "missing meta domain.dut=")
        self.rejects(DUT.replace("=camera", "=pc-monotonic"), "unknown clock domain 'pc-monotonic'")
        self.rejects(EVENTS.replace("# domain.ref=camera\n", "") + "ref,0.0,1\n", "missing meta domain.ref=")
        self.rejects(DUT.replace("t_s,", "# source=camera\nt_s,"), "line 4: meta source is given twice")
        self.rejects(DUT.replace("t_s,", "# a note\nt_s,"), "line 4: expected # key=value")

    def test_every_listed_domain_is_accepted(self):
        for domain in (PC, "camera", "capture", "device:stick-1"):
            c = pvlat.read(self.file(DUT.replace("=camera", "=" + domain)))
            self.assertEqual(c.domain("dut"), domain)
        with self.assertRaisesRegex(pvlat.PvlatError, "missing meta domain.ref="):
            c.domain("ref")


class Write(PvlatTest):
    def test_samples_round_trip(self):
        p = self.path("s.csv")
        pvlat.write_samples(p, META, [0.0, 0.0005, 0.001], {"ref": [10.0, 200.0, 201.0], "dut": [11.0, 12.0, 190.0]})
        c = pvlat.read(p)
        self.assertEqual(c.kind, "samples")
        self.assertEqual(c.channels["dut"].values, [11.0, 12.0, 190.0])
        self.assertEqual(c.channels["ref"].times, [0.0, 0.0005, 0.001])
        self.assertEqual(c.domain("ref"), PC)
        self.assertEqual(c.meta, META)

    def test_file_layout(self):
        p = self.path("s.csv")
        pvlat.write_samples(p, {"source": "camera", "domain.dut": "camera"}, [0, 0.5], {"dut": [1, 2.5]})
        with open(p, "rb") as f:
            self.assertEqual(f.read(), b"# pvlat-samples 1\n# source=camera\n# domain.dut=camera\n"
                                       b"t_s,dut\n0.0,1.0\n0.5,2.5\n")

    def test_units_written(self):
        # A round trip can't see a unit both sides get wrong
        p = self.path("d.csv")
        pvlat.write_delays(p, {"source": "osltt"}, [40.0, 41.25])
        with open(p, "rb") as f:
            self.assertEqual(f.read(), b"# pvlat-delays 1\n# source=osltt\nevent,delay_ms\n0,40.0\n1,41.25\n")
        pvlat.write_events(p, {"source": "flip", "domain.ref": "camera"}, [{"channel": "ref", "t": 1.5, "pol": -1}])
        with open(p, "rb") as f:
            self.assertEqual(f.read(), b"# pvlat-events 1\n# source=flip\n# domain.ref=camera\n"
                                       b"channel,t_s,pol\nref,1.5,-1\n")

    def test_times_keep_full_precision(self):
        # CLOCK_MONOTONIC after months of uptime, one sample apart at 10 kHz
        times = [9_000_000.123456789, 9_000_000.123556789]
        p = self.path("s.csv")
        pvlat.write_samples(p, META, times, {"dut": [1 / 3, 2 / 3]})
        self.assertEqual(pvlat.read(p).channels["dut"], pvlat.Channel(times, [1 / 3, 2 / 3]))

    def test_events_round_trip(self):
        events = [{"channel": "ref", "t": 1.0, "pol": 1}, {"channel": "ref", "t": 1.5, "pol": -1}]
        p = self.path("e.csv")
        # A logger adds numbers of its own; they are read back as text
        pvlat.write_events(p, {"source": "flip", "domain.ref": PC, "issue_us_p95": 812.5}, events)
        c = pvlat.read(p)
        self.assertEqual((c.kind, c.events, c.channels), ("events", events, {}))
        self.assertEqual(c.meta["issue_us_p95"], "812.5")

    def test_delays_round_trip(self):
        p = self.path("d.csv")
        pvlat.write_delays(p, {"source": "osltt"}, [40.0, 41.25])
        c = pvlat.read(p)
        self.assertEqual((c.kind, c.delays), ("delays", [40.0, 41.25]))

    def test_refuses_what_read_would_refuse_and_writes_nothing(self):
        p = self.path("bad.csv")
        cases = (
            ("t_s 1.0 < 2.0", lambda: pvlat.write_samples(p, META, [2.0, 1.0], {"dut": [1, 2]})),
            ("not finite", lambda: pvlat.write_delays(p, {"source": "osltt"}, [float("nan")])),
            ("pol must be 1 or -1", lambda: pvlat.write_events(p, META, [{"channel": "ref", "t": 0, "pol": 0}])),
            ("missing meta source=", lambda: pvlat.write_delays(p, {}, [1.0])),
            ("dut has 1 values for 2 times", lambda: pvlat.write_samples(p, META, [0, 1], {"dut": [1]})),
            ("meta note", lambda: pvlat.write_delays(p, {"source": "osltt", "note": "a\n# b=c"}, [1.0])),
            ("meta a=b", lambda: pvlat.write_delays(p, {"source": "osltt", "a=b": "c"}, [1.0])),
        )
        for regex, write in cases:
            with self.subTest(regex=regex):
                with self.assertRaisesRegex(pvlat.PvlatError, regex):
                    write()
                self.assertFalse(os.path.exists(p))

    def failed_write_keeps_the_old_file(self, error, write):
        p = self.path("d.csv")
        pvlat.write_delays(p, {"source": "osltt"}, [40.0])
        with self.assertRaises(error):
            write(p)
        self.assertEqual(pvlat.read(p).delays, [40.0])
        self.assertEqual(os.listdir(self.dir), ["d.csv"])

    def test_full_disk_keeps_the_old_file(self):
        # A file size limit stands in for the full disk
        soft, hard = resource.getrlimit(resource.RLIMIT_FSIZE)
        resource.setrlimit(resource.RLIMIT_FSIZE, (4096, hard))
        self.addCleanup(resource.setrlimit, resource.RLIMIT_FSIZE, (soft, hard))
        self.failed_write_keeps_the_old_file(
            OSError, lambda p: pvlat.write_delays(p, {"source": "osltt"}, [40.123] * 50000))

    def test_failed_fsync_keeps_the_old_file(self):
        with mock.patch.object(os, "fsync", side_effect=[None, OSError("no space")]):
            self.failed_write_keeps_the_old_file(OSError, lambda p: pvlat.write_delays(p, {"source": "osltt"}, [1.0]))

    def test_unencodable_meta_keeps_the_old_file(self):
        meta = {"source": "osltt", "note": "\udcff"}
        self.failed_write_keeps_the_old_file(pvlat.PvlatError, lambda p: pvlat.write_delays(p, meta, [1.0]))

    def test_write_follows_a_link_and_the_umask(self):
        p, link = self.path("d.csv"), self.path("link.csv")
        os.symlink("d.csv", link)
        self.addCleanup(os.umask, os.umask(0o022))
        pvlat.write_delays(link, {"source": "osltt"}, [40.0])
        self.assertTrue(os.path.islink(link))
        self.assertEqual(pvlat.read(p).delays, [40.0])
        self.assertEqual(os.stat(p).st_mode & 0o777, 0o644)


class PcDomain(PvlatTest):
    def domain_of(self, text):
        return "pc-monotonic:" + hashlib.sha256(text).hexdigest()[:8]

    def test_pc_domain_from_file(self):
        p = self.file("0123456789abcdef\n", "machine-id")
        with mock.patch.dict(os.environ, {"PV_MACHINE_ID_FILE": p}):
            self.assertEqual(pvlat.pc_domain(), self.domain_of(b"0123456789abcdef"))

    def test_falls_back_past_missing_and_empty_files(self):
        # Container images ship an empty /etc/machine-id: hashing it would give them all one domain
        paths = (self.path("none"), self.file("\n", "empty"), self.file("uninitialized\n", "first-boot"),
                 self.file("b007-1d\n", "boot_id"))
        with mock.patch.dict(os.environ), mock.patch.object(pvlat, "MACHINE_ID_FILES", paths):
            os.environ.pop("PV_MACHINE_ID_FILE", None)
            self.assertEqual(pvlat.pc_domain(), self.domain_of(b"b007-1d"))

    def test_override_does_not_fall_back(self):
        with mock.patch.dict(os.environ, {"PV_MACHINE_ID_FILE": self.path("none")}):
            with self.assertRaisesRegex(pvlat.PvlatError, "no machine id in .*none"):
                pvlat.pc_domain()

    def test_pc_boot(self):
        with mock.patch.object(pvlat, "BOOT_ID_FILE", self.file("b007-1d\n", "boot_id")):
            self.assertEqual(pvlat.pc_boot(), hashlib.sha256(b"b007-1d").hexdigest()[:8])
        for path in (self.path("none"), self.file("\n", "empty")):
            with mock.patch.object(pvlat, "BOOT_ID_FILE", path), self.assertRaisesRegex(pvlat.PvlatError, "no boot id"):
                pvlat.pc_boot()


class Cli(PvlatTest):
    def check(self, *paths):
        return subprocess.run([sys.executable, os.path.join(HERE, "pvlat.py"), "check", *paths],
                              capture_output=True, text=True)

    def test_check(self):
        good = [self.file(DUT + "0,1\n1,2\n", "s.csv"), self.file(EVENTS + "ref,0,1\n", "e.csv"),
                self.file(DELAYS + "0,40\n1,41\n2,42\n", "d.csv")]
        r = self.check(*good)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(r.stdout.splitlines(), [f"ok {good[0]} samples 2", f"ok {good[1]} events 1",
                                                 f"ok {good[2]} delays 3"])

    def test_check_stops_at_the_first_bad_file(self):
        good, bad = self.file(DELAYS, "d.csv"), self.file(DUT + "0,nan\n", "bad.csv")
        for broken, why in ((bad, "not finite"), (self.path("none"), "No such file")):
            r = self.check(good, broken, good)
            self.assertEqual(r.returncode, 2)
            self.assertEqual(r.stdout, f"ok {good} delays 0\n")
            self.assertIn(broken, r.stderr)
            self.assertIn(why, r.stderr)
            self.assertNotIn("Traceback", r.stderr)


if __name__ == "__main__":
    unittest.main()
