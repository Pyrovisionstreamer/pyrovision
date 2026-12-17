#!/usr/bin/env python3
"""Unit tests of reference_tool.py: the pass levels from host scores, and the generated
header's round trip (no GPU). Run: python3 -I -B tv/tools/pyrowave/test_reference_tool.py
(tv/tools/test-pyrowave-native.sh does)."""
import contextlib
import hashlib
import importlib.util
import io
import os
import shutil
import tempfile
import unittest

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("reference_tool", os.path.join(here, "reference_tool.py"))
rt = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rt)


def scores(paths, agree=57.5):
    """paths: {path: (whole_db, {region: db})}; every plane gets the same numbers."""
    out = {}
    for path, (whole, strips) in paths.items():
        for plane in rt.PLANES:
            out[f"{path}.src.{plane}.whole"] = str(whole)
            for r in rt.STRIPS:
                out[f"{path}.src.{plane}.{r}"] = str(strips.get(r, whole))
    for plane in rt.PLANES:
        for r in rt.REGIONS:
            out[f"agree.{plane}.{r}"] = str(agree)
    return out


CLEAN = (47.0, {"top": 46.0, "left": 46.5})
BUGGY = (45.0, {"top": 31.0, "left": 32.0, "bottom": 44.0})


def row(notes, check):
    """The table row of `check` ("Y top")."""
    return [n for n in notes if n.startswith(check + " ")][0]


class Levels(unittest.TestCase):
    patched = scores({"compute": CLEAN, "fragment": CLEAN})

    def test_discriminating_checks_sit_above_the_bug_and_the_rest_only_catch_garbage(self):
        upstream = scores({"compute": CLEAN, "fragment": BUGGY})
        levels, notes = rt.thresholds(self.patched, upstream)
        self.assertEqual(levels, [[32.0, 35.0, 32.0, 36.0, 32.0]] * 3)
        self.assertIn("B + 4 (discriminating)", row(notes, "Y top"))
        self.assertIn("(garbage only)", row(notes, "Y whole"))
        self.assertIn("11.00", row(notes, "Y top"))
        self.assertIn("patched paths agree at 57.50 dB at worst", notes[-1])
        ok, m = rt.judge(upstream, "fragment", levels)
        self.assertFalse(ok)
        self.assertAlmostEqual(m, 31.0 - 35.0)
        self.assertGreaterEqual(rt.judge(self.patched, "fragment", levels)[1], 6.0)

    def test_gaps_below_10_db_only_catch_garbage(self):
        for gap in (3.0, 5.0, 7.0, 9.9):
            upstream = scores({"compute": CLEAN, "fragment": (47.0, {"top": 46.0 - gap})})
            with self.assertRaisesRegex(rt.Refused, "no border strip", msg=str(gap)) as e:
                rt.thresholds(self.patched, upstream)
            self.assertIn("(garbage only)", row(e.exception.notes, "Y top"))
        upstream = scores({"compute": CLEAN, "fragment": (47.0, {"top": 36.0})})
        levels, notes = rt.thresholds(self.patched, upstream)
        self.assertEqual(levels[0][1], 40.0)
        self.assertIn("6.00", row(notes, "Y top"))

    def test_boundaries_are_exact_in_hundredths(self):
        clean = (47.0, {"top": 35.30})
        patched = scores({"compute": clean, "fragment": clean})
        levels, notes = rt.thresholds(patched, scores({"compute": clean, "fragment": (47.0, {"top": 25.30})}))
        self.assertEqual(levels[0][1], 29.3)
        self.assertIn("discriminating", row(notes, "Y top"))
        with self.assertRaisesRegex(rt.Refused, "no border strip"):
            rt.thresholds(patched, scores({"compute": clean, "fragment": (47.0, {"top": 25.31})}))
        low = (26.00, {"top": 46.0})
        patched = scores({"compute": low, "fragment": low})
        levels, _ = rt.thresholds(patched, scores({"compute": low, "fragment": (26.0, {"top": 31.0})}))
        self.assertEqual(levels[0][0], 20.0)
        low = (25.99, {"top": 46.0})
        patched = scores({"compute": low, "fragment": low})
        with self.assertRaisesRegex(rt.Refused, "passes the levels by only 5.99"):
            rt.thresholds(patched, scores({"compute": low, "fragment": (25.99, {"top": 31.0})}))
        self.assertEqual(rt.cents(9.999999999999996), 1000)
        self.assertEqual(rt.floor1(29.299999999999997), 29.3)
        self.assertEqual(rt.floor1(-3.95), -4.0)

    def test_the_agreement_boundary(self):
        upstream = scores({"compute": CLEAN, "fragment": BUGGY})
        rt.thresholds(scores({"compute": CLEAN, "fragment": CLEAN}, agree=46.0), upstream)
        with self.assertRaisesRegex(rt.Refused, "agree at only 45.99"):
            rt.thresholds(scores({"compute": CLEAN, "fragment": CLEAN}, agree=45.99), upstream)

    def test_a_whole_plane_alone_is_not_enough(self):
        upstream = scores({"compute": CLEAN, "fragment": (30.0, {r: 46.5 for r in rt.STRIPS})})
        with self.assertRaisesRegex(rt.Refused, "no border strip"):
            rt.thresholds(self.patched, upstream)

    def test_identical_scores_and_a_very_low_bug(self):
        perfect = (99.0, {"top": 99.0, "bottom": 99.0, "left": 99.0, "right": 99.0})
        patched = scores({"compute": perfect, "fragment": perfect})
        upstream = scores({"compute": perfect, "fragment": (99.0, {"top": 10.0})})
        levels, notes = rt.thresholds(patched, upstream)
        self.assertEqual(levels[0], [32.0, 20.0, 32.0, 32.0, 32.0])
        self.assertIn("B + 4 (discriminating)", row(notes, "Y top"))

    def test_a_low_clean_decode_stays_above_the_floor(self):
        low = (26.0, {"top": 25.0})
        patched = scores({"compute": low, "fragment": low})
        with self.assertRaisesRegex(rt.Refused, "passes the levels by only"):
            rt.thresholds(patched, scores({"compute": low, "fragment": (25.5, {"top": 14.0})}))

    def test_refuses_when_the_patched_paths_disagree(self):
        patched = scores({"compute": CLEAN, "fragment": CLEAN}, agree=44.0)
        upstream = scores({"compute": CLEAN, "fragment": BUGGY})
        with self.assertRaisesRegex(rt.Refused, "agree at only 44.00"):
            rt.thresholds(patched, upstream)

    def test_missing_scores_are_an_error(self):
        with self.assertRaisesRegex(ValueError, "scores lack"):
            rt.thresholds({}, {})


class Header(unittest.TestCase):
    def test_round_trip(self):
        blob = bytes(range(251)) * 3
        levels = [[44.1, 41.0, 41.1, 41.2, 41.3], [40.2, 38.5, 38.6, 38.7, 38.8], [40.3, 32.0, 32.0, 20.0, 99.0]]
        text = rt.render_data(have=True, source_sha="ab" * 32, blob=blob, bpp=6.0, levels=levels, notes=["note"])
        d = rt.parse_data(text)
        self.assertTrue(d["have"])
        self.assertEqual(d["bytes"], len(blob))
        self.assertEqual(rt.blob_bytes(d), blob)
        self.assertEqual(d["blob_sha256"], hashlib.sha256(blob).hexdigest())
        self.assertEqual(d["levels"], levels)
        self.assertEqual(d["bpp"], 6.0)

    def test_placeholder(self):
        d = rt.parse_data(rt.render_data(have=False, source_sha="cd" * 32))
        self.assertFalse(d["have"])
        self.assertEqual(d["bytes"], 0)
        self.assertEqual(d["words"], [0])
        self.assertEqual(d["blob_sha256"], "")

    def test_checked_in_header_parses(self):
        d = rt.parse_data(rt.read_text(rt.DATA))
        w, h = rt.dims()
        self.assertEqual(d["source_sha256"], rt.source_sha256(w, h))

    def test_generator_basics(self):
        self.assertEqual([rt.tri(t, 10) for t in range(12)], [0, 1, 2, 3, 4, 5, 4, 3, 2, 1, 0, 1])
        planes = rt.source_planes(40, 20)
        self.assertEqual([len(p) for p in planes], [800, 200, 200])


def scratch_root():
    base = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
    if base == "/tmp" or base.startswith("/tmp/"):
        base = os.path.join(os.path.expanduser("~"), ".cache", "pyrovision-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.mkdtemp(prefix="pyrowave-reference-", dir=base)


class WriteThenCheck(unittest.TestCase):
    """The owner's one command's last steps (write, check) on fabricated scores, into a scratch
    copy of the data header and record: the measured branch runs before any GPU does."""

    def setUp(self):
        self.dir = scratch_root()
        self.saved = rt.DATA, rt.RECORD
        rt.DATA = os.path.join(self.dir, "pyrowave_reference_data.h")
        rt.RECORD = os.path.join(self.dir, "REFERENCE")
        rt.cmd_placeholder(None)
        self.blob = os.path.join(self.dir, "reference.bin")
        with open(self.blob, "wb") as f:
            f.write(bytes((i * 37 + 11) & 255 for i in range(1001)))
        for name in ("patched-PROVENANCE", "upstream-PROVENANCE"):
            with open(os.path.join(self.dir, name), "w") as f:
                f.write(name + "\n")

    def tearDown(self):
        rt.DATA, rt.RECORD = self.saved
        shutil.rmtree(self.dir)

    def scores_file(self, name, s):
        path = os.path.join(self.dir, name)
        with open(path, "w") as f:
            f.write("library x: C API 0.6.0\n" + "".join(f"{k}={v}\n" for k, v in s.items()))
        return path

    def write(self, upstream_fragment):
        args = ["write", "--blob", self.blob, "--bpp", "6",
                "--patched", self.scores_file("patched.txt", scores({"compute": CLEAN, "fragment": CLEAN})),
                "--upstream", self.scores_file("upstream.txt", scores({"compute": CLEAN, "fragment": upstream_fragment})),
                "--patched-provenance", os.path.join(self.dir, "patched-PROVENANCE"),
                "--upstream-provenance", os.path.join(self.dir, "upstream-PROVENANCE")]
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = rt.main(args)
        return rc, out.getvalue(), err.getvalue()

    def check(self, *extra):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = rt.main(["check", *extra])
        return rc, out.getvalue() + err.getvalue()

    def test_placeholder_checks_with_a_warning_and_fails_when_measured_is_required(self):
        rc, text = self.check()
        self.assertEqual(rc, 0)
        self.assertIn("PLACEHOLDER", text)
        rc, text = self.check("--require-measured")
        self.assertEqual(rc, 1)
        self.assertIn("tv/tools/make-pyrowave-reference.sh", text)

    def test_measured_writes_and_checks(self):
        rc, out, err = self.write(BUGGY)
        self.assertEqual(rc, 0, err)
        d = rt.parse_data(rt.read_text(rt.DATA))
        self.assertTrue(d["have"])
        self.assertEqual(d["bytes"], 1001)
        self.assertEqual(d["levels"], [[32.0, 35.0, 32.0, 36.0, 32.0]] * 3)
        self.assertEqual(d["bpp"], 6.0)
        rec = rt.read_record()
        self.assertEqual(rec["status"], "measured")
        self.assertEqual(rec["blob_bytes"], "1001")
        self.assertIn("host_patched", rt.read_text(rt.RECORD))
        rc, text = self.check()
        self.assertEqual(rc, 0, text)
        self.assertIn("1001 bytes", text)
        rc, text = self.check("--require-measured")
        self.assertEqual(rc, 0, text)
        text = rt.read_text(rt.DATA)
        i = text.index("kBitstreamWords[] = {") + len("kBitstreamWords[] = {\n    0x")
        with open(rt.DATA, "w") as f:
            f.write(text[:i] + ("0" if text[i] != "0" else "1") + text[i + 1:])
        rc, text = self.check()
        self.assertEqual(rc, 1)
        self.assertIn("embedded bitstream's sha256", text)

    def test_a_refused_write_shows_the_numbers_and_writes_nothing(self):
        before = rt.read_text(rt.DATA), rt.read_text(rt.RECORD)
        rc, out, err = self.write((46.8, {"top": 44.0}))
        self.assertEqual(rc, 1)
        self.assertIn("REFUSED", err)
        self.assertIn("no border strip", err)
        self.assertIn("44.00", [ln for ln in err.splitlines() if ln.startswith("Y top ")][0])
        self.assertIn("upstream.txt", err)
        self.assertEqual(before, (rt.read_text(rt.DATA), rt.read_text(rt.RECORD)))

    def test_a_hand_edited_level_fails_the_check(self):
        self.assertEqual(self.write(BUGGY)[0], 0)
        text = rt.read_text(rt.DATA)
        edited = text.replace("{32.0, 35.0, 32.0, 36.0, 32.0}", "{32.0, 33.0, 32.0, 36.0, 32.0}", 1)
        self.assertNotEqual(text, edited)
        with open(rt.DATA, "w") as f:
            f.write(edited)
        rc, out = self.check()
        self.assertEqual(rc, 1)
        self.assertIn("level Y top is 33.0 in the header, 35.0 from REFERENCE's host scores", out)

    def test_record_and_header_must_agree(self):
        self.assertEqual(self.write(BUGGY)[0], 0)
        text = rt.read_text(rt.RECORD).replace("status measured", "status placeholder")
        with open(rt.RECORD, "w") as f:
            f.write(text)
        rc, text = self.check()
        self.assertEqual(rc, 1)
        self.assertIn("REFERENCE does not record this bitstream", text)


class NativeKeyFormat(unittest.TestCase):
    """decode_test and the device print scores with pyrowave_reference.h appendScores: the keys
    this tool reads must be the ones it writes (test-pyrowave-native.sh passes a sample)."""

    @unittest.skipUnless(os.environ.get("REFERENCE_SAMPLE_SCORES"), "no REFERENCE_SAMPLE_SCORES from reference_test")
    def test_every_key_is_there(self):
        s = rt.parse_scores(rt.read_text(os.environ["REFERENCE_SAMPLE_SCORES"]))
        for path in ("compute", "fragment"):
            for plane in rt.PLANES:
                for region in rt.REGIONS:
                    self.assertGreater(rt.db(s, path, plane, region), 40.0)
        for plane in rt.PLANES:
            for region in rt.REGIONS:
                self.assertEqual(float(s[f"agree.{plane}.{region}"]), 99.0)


if __name__ == "__main__":
    unittest.main()
