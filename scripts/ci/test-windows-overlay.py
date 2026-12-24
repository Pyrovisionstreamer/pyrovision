#!/usr/bin/env python3
"""Tests of engine/packaging/windows-installer/overlay.py on small repositories.

    python3 scripts/ci/test-windows-overlay.py

They build their queue with the fork-branch tests' fixture (tools/dev/tests), which the published
tree leaves out; there they are skipped.
"""

import filecmp
import importlib.util
import io
import os
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

REPO = Path(__file__).resolve().parents[2]
TOOL = REPO / "engine/packaging/windows-installer"
FIXTURE = REPO / "tools/dev/tests/forkbranch_fixture.py"
if not FIXTURE.is_file():
    print("SKIP: no tools/dev/tests/forkbranch_fixture.py (the published tree)")
    sys.exit(0)

sys.path.insert(0, str(FIXTURE.parent))
import forkbranch_fixture as fx  # noqa: E402
import test_engine_fork_branch_envelope as fib  # noqa: E402
from forkbranch import envelope, export, regen, roundtrip  # noqa: E402

spec = importlib.util.spec_from_file_location("overlay", TOOL / "overlay.py")
overlay = importlib.util.module_from_spec(spec)
sys.modules["overlay"] = overlay  # dataclasses looks its module up
spec.loader.exec_module(overlay)

NSI = "packaging/windows/a.nsi"
GONE = "packaging/windows/gone.vbs"
SAME = "packaging/windows/same.nsi"  # upstream's, which no patch touches
RTF = "packaging/windows/licence.rtf"


class Case(unittest.TestCase):
    def setUp(self):
        self.top = Path(tempfile.mkdtemp(prefix="overlay-test-"))
        self.addCleanup(shutil.rmtree, self.top)
        self.over = self.top / "engine/packaging/windows-installer"
        self.over.mkdir(parents=True)
        shutil.copy(TOOL / "paths.txt", self.over)

    def git(self, *args, **kw):
        return fx.sealed_git(self.repo, self.top, *args, **kw)

    def commit(self, message, **files):
        """Commit files ({path: text, or None to delete}) given as a dict."""
        for path, text in files["files"].items():
            if text is None:
                (self.repo / path).unlink()
            else:
                fx._write(self.repo, path, text)
        self.clock = getattr(self, "clock", 1790000000) + 3600
        return fx._commit(self.repo, self.top, message + "\n", str(self.clock))

    def tree(self, rev):
        return self.git("rev-parse", f"{rev}^{{tree}}")

    def subjects(self, rev):
        return self.git("log", "--reverse", "--format=%s", f"{self.pin}..{rev}").split("\n")

    def touched(self, sha):
        return self.git("show", "--no-renames", "--format=", "--name-only", sha).split("\n")


class Plain(Case):
    """Commits without a trailer."""

    def setUp(self):
        super().setUp()
        self.repo = self.top / "repo"
        self.repo.mkdir()
        self.git("init", "-q", "-b", "queue")
        self.pin = self.commit("base", files={NSI: "v1\n", GONE: "x\n", SAME: "s\n", "src/x.c": "int x;\n"})
        self.commit("0001", files={NSI: "v1\none\n"})
        self.commit("0002", files={NSI: "v1\ntwo\n", GONE: None, RTF: b"a\r\n\x00\xff\r\n", "src/x.c": "int x2;\n"})
        self.commit("0003", files={"src/x.c": "int x3;\n"})

    def pull(self, **kw):
        return overlay.pull(self.repo, self.pin, self.over, **kw)

    def rewrite(self, branch="queue", out="out"):
        return overlay.rewrite(self.repo, self.pin, branch, out, self.over)

    def test_installer(self):
        self.assertEqual(self.pull(), "3 paths: 2 files, 1 deleted, 0 transient")
        self.assertEqual((self.over / "deleted.txt").read_text(), GONE + "\n")
        self.assertFalse((self.over / "files" / SAME).exists())
        self.assertEqual((self.over / "files" / RTF).read_bytes(), b"a\r\n\x00\xff\r\n")
        r = self.rewrite()
        self.assertEqual((r.dropped, r.shrunk), (["0001"], ["0002"]))
        self.assertEqual(self.tree("out"), self.tree("queue"))
        self.assertEqual(self.subjects("out"), ["0002", "0003", overlay.SUBJECT])
        self.assertEqual([self.touched(f"out~{n}") for n in (2, 1, 0)], [["src/x.c"], ["src/x.c"], [NSI, GONE, RTF]])
        for made, source in (("out~2", "queue~1"), ("out", "queue")):  # the installer patch: the last patch's date
            self.assertEqual(*(self.git("log", "-1", "--format=%at", rev) for rev in (made, source)))

    def test_twice_and_on_its_own_output(self):
        self.pull()
        self.assertEqual(self.pull(), "3 paths: 2 files, 1 deleted, 0 transient")
        first = self.rewrite().tip
        self.assertEqual(self.rewrite().tip, first)
        self.assertEqual(self.rewrite("out", "again").tip, first)

    def test_transient_paths(self):
        self.commit("0004", files={"packaging/windows/tmp.cs": "t\n"})
        self.commit("0005", files={"packaging/windows/tmp.cs": None})
        self.assertEqual(self.pull(), "4 paths: 2 files, 1 deleted, 1 transient")
        self.assertEqual(self.rewrite().dropped, ["0001", "0004", "0005"])

    def test_a_patch_after_the_pull_is_refused_and_named(self):
        self.pull()
        self.commit("0004 later", files={NSI: "v1\nlater\n"})
        with self.assertRaisesRegex(overlay.Refused, f"0004 later: {NSI}"):
            self.rewrite()
        self.assertEqual(self.git("branch", "--list", "out"), "")
        self.commit("0005 new", files={NSI: "v1\ntwo\n", "packaging/windows/new.ps1": "n\n"})
        with self.assertRaisesRegex(overlay.Refused, "0005 new: packaging/windows/new.ps1"):
            self.rewrite()

    def test_modes(self):
        (self.repo / NSI).chmod(0o755)
        self.commit("0004", files={})
        self.pull()
        self.assertEqual(self.tree(self.rewrite().tip), self.tree("queue"))
        (self.over / "files" / NSI).chmod(0o644)
        with self.assertRaises(overlay.Refused):
            self.rewrite()

    def test_pull_keeps_unsaved_edits(self):
        fx.sealed_git(self.top, self.top, "init", "-q", ".")
        self.pull()
        (self.over / "files" / NSI).write_text("mine\n")
        with self.assertRaisesRegex(overlay.Refused, "--force"):
            self.pull()
        self.pull(force=True)
        self.assertEqual((self.over / "files" / NSI).read_text(), "v1\ntwo\n")

    def test_pull_refuses_untracked_files(self):
        fx.sealed_git(self.top, self.top, "init", "-q", ".")
        self.pull()
        extra = self.over / "files/packaging/windows/mine.nsi"
        extra.write_text("mine\n")
        with self.assertRaisesRegex(overlay.Refused, "--force"):
            self.pull()
        self.assertTrue(extra.exists())
        extra.unlink()
        fx._write(self.repo, "packaging/windows/new.nsi", "not committed\n")
        with self.assertRaisesRegex(overlay.Refused, "packaging/windows/new.nsi"):
            self.pull()

    def test_upstream_drift_stops_the_installer_patch(self):
        self.pull()
        self.rewrite()
        patch = self.top / "last.patch"
        patch.write_text(self.git("format-patch", "-1", "--stdout", "--full-index", "--binary", "out", strip=False),
                         newline="")
        self.git("checkout", "-q", "--detach", self.pin)
        self.git("am", "-q", "--no-3way", str(patch))  # applies on the old base
        self.git("checkout", "-q", "--detach", self.pin)
        self.commit("moved", files={NSI: "v2\n"})
        with self.assertRaises(fx.subprocess.CalledProcessError) as e:
            self.git("am", "-q", "--no-3way", str(patch))
        self.assertIn(b"patch does not apply", e.exception.stderr)


class Queue(Case):
    """The fixture's six patch files, and more with chosen numbers, through export and regen."""

    def setUp(self):
        super().setUp()
        self.repo, self.pin, _ = fx.make_upstream(self.top)
        self.engine = self.top / "engine"
        self.patches = self.engine / "patches"
        fx.make_queue(self.repo, self.pin, self.patches)
        self.tip = fx.make_branch(self.repo, self.pin, sorted(self.patches.glob("*.patch")), "q")

    def add(self, name, change, lengths=None):
        """One more patch file on the queue."""
        self.commit(name[5:].removesuffix(".patch"), files=change)
        text = self.git("format-patch", "-1", "--stdout", "--full-index", "--binary", "HEAD", strip=False)
        if lengths:
            text = fx._cut_index(text, lengths, name)
        (self.patches / name).write_text(text, newline="")
        self.assertEqual(overlay.regen._clean_patch([str(self.patches / name)]).returncode, 0)

    def upstream(self):
        (self.engine / "UPSTREAM").write_text(f"commit={self.pin}\n")

    def fold(self):
        """Q4's steps: export, pull, rewrite, regen."""
        self.upstream()
        self.git("checkout", "-q", "--detach", "HEAD")
        export.export(self.engine, self.repo, "in", self.top / "wt", True)
        self.git("checkout", "-q", "--detach", "in")
        overlay.pull(self.repo, self.pin, self.over, force=True)
        r = overlay.rewrite(self.repo, self.pin, "in", "out", self.over)
        regen.regen(self.repo, self.pin, "out", self.patches, None)
        return r

    def installer_queue(self):
        self.add("0100-mixed.patch", {NSI: "one\n", "src/one.c": "1\n", "src/zz.c": "z\n"}, ((7, 7), (7, 8), (9, 9)))
        self.add("0101-installer-only.patch", {NSI: "two\n"})
        self.add("0270-after.patch", {"src/one.c": "2\n"})

    def test_fold_with_a_patch_above_0265(self):
        self.installer_queue()
        saved = {p.name: p.read_bytes() for p in self.patches.glob("*.patch")}
        r = self.fold()
        self.assertEqual((r.dropped, r.shrunk), (["0101-installer-only.patch"], ["0100-mixed.patch"]))
        self.assertEqual(self.tree("out"), self.tree("in"))
        now = {p.name: p.read_bytes() for p in self.patches.glob("*.patch")}
        self.assertEqual(set(now) - set(saved), {overlay.INSTALLER})
        self.assertEqual([n for n in now if n in saved and now[n] != saved[n]], ["0100-mixed.patch"])
        # The two index lines left keep their lengths
        self.assertEqual(envelope.read_patch(self.patches / "0100-mixed.patch").abbrev, ((7, 8), (9, 9)))
        problems, verdict = roundtrip.roundtrip(self.engine, self.repo, self.top / "none", None, [])
        self.assertEqual((problems, verdict[:3]), ([], "OK:"))
        # The same again from the folded queue
        self.assertEqual(self.fold().dropped, [])
        self.assertEqual({p.name: p.read_bytes() for p in self.patches.glob("*.patch")}, now)

    def test_make(self):
        self.installer_queue()
        self.fold()
        self.assertFalse(overlay.make(self.engine, self.repo))
        before = self.top / "before"
        shutil.copytree(self.patches, before)
        (self.over / "files" / NSI).write_text("v3\n")
        self.assertTrue(overlay.make(self.engine, self.repo))
        differ = [p.name for p in before.iterdir() if not filecmp.cmp(p, self.patches / p.name, shallow=False)]
        self.assertEqual(differ, [overlay.INSTALLER])
        blob = self.git("hash-object", "--no-filters", str(self.over / "files" / NSI))
        self.assertIn(f"..{blob}", (self.patches / overlay.INSTALLER).read_text())
        first = (self.patches / overlay.INSTALLER).read_bytes()
        self.assertFalse(overlay.make(self.engine, self.repo))
        self.assertEqual((self.patches / overlay.INSTALLER).read_bytes(), first)

    def test_the_installer_patch_is_a_histogram_diff(self):
        """Whatever the user's git config says, and fork-branch gives the file back."""
        self.git("checkout", "-q", "--detach", self.pin)
        self.pin = self.commit("upstream's", files={NSI: fib.FIB_OLD})
        self.add("0100-installer.patch", {NSI: fib.FIB_NEW, "src/new.c": "1\n"})
        config = self.top / "user.gitconfig"
        config.write_text("[diff]\n\talgorithm = minimal\n")
        with mock.patch.dict(os.environ, {"GIT_CONFIG_GLOBAL": str(config)}):
            self.fold()
            hunks = {a: self.git("diff", "--full-index", f"--diff-algorithm={a}", self.pin, "out", "--", NSI, strip=False)
                     for a in ("myers", "minimal", "histogram")}
            self.assertNotIn(hunks["histogram"], (hunks["myers"], hunks["minimal"]))
            made = (self.patches / overlay.INSTALLER).read_text()
            self.assertIn(hunks["histogram"], made)
            # A 0265 written with myers, as before, becomes a histogram one
            (self.patches / overlay.INSTALLER).write_text(made.replace(hunks["histogram"], hunks["myers"]))
            self.assertTrue(overlay.make(self.engine, self.repo))
            self.assertEqual((self.patches / overlay.INSTALLER).read_text(), made)
            log = []
            self.assertEqual(roundtrip.roundtrip(self.engine, self.repo, self.top / "none", None, log)[0], [])

    def test_make_refuses_another_patch_on_an_installer_path(self):
        self.installer_queue()
        self.fold()
        self.git("checkout", "-q", "--detach", "out")
        self.add("0271-turn-on.patch", {NSI: "x\n"})
        before = (self.patches / overlay.INSTALLER).read_bytes()
        with self.assertRaisesRegex(overlay.Refused, f"0271-turn-on.patch: {NSI}"):
            overlay.make(self.engine, self.repo)
        self.assertEqual((self.patches / overlay.INSTALLER).read_bytes(), before)
        # pull and rewrite take the new patch in
        self.assertEqual(self.fold().dropped, ["0271-turn-on.patch"])

    def test_make_refuses_a_file_upstream_changed_since_the_pull(self):
        ps1 = "src_assets/windows/misc/setup.ps1"
        lines = [f"line {n}\n" for n in range(1, 31)]
        self.git("checkout", "-q", "--detach", self.pin)
        self.pin = self.commit("installer files", files={ps1: "".join(lines)})
        fx.make_branch(self.repo, self.pin, sorted(self.patches.glob("*.patch")), "q2")
        lines[2] = "ours\n"
        self.add("0100-setup.patch", {ps1: "".join(lines), NSI: "one\n"})
        self.fold()

        # Upstream adds a line far from ours, so 0265 still applies
        self.git("checkout", "-q", "--detach", self.pin)
        self.pin = self.commit("fix", files={ps1: self.git("show", f"{self.pin}:{ps1}") + "\nfix\n"})
        self.upstream()
        (self.over / "files" / NSI).write_text("edited\n")
        before = (self.patches / overlay.INSTALLER).read_bytes()
        with self.assertRaisesRegex(overlay.Refused, f"(?s)overlay.py pull.*{ps1}"):
            overlay.make(self.engine, self.repo)
        self.assertEqual((self.patches / overlay.INSTALLER).read_bytes(), before)

        # The way the message gives: pull on the patched tree of the new pin, then make
        (self.over / "files" / NSI).write_text("one\n")
        export.export(self.engine, self.repo, "in", self.top / "wt", True)
        self.git("checkout", "-q", "--detach", "in")
        overlay.pull(self.repo, self.pin, self.over, force=True)
        text = (self.over / "files" / ps1).read_text()
        self.assertEqual((text.count("ours\n"), text.count("fix\n")), (1, 1))
        overlay.make(self.engine, self.repo)
        self.assertFalse(overlay.make(self.engine, self.repo))

    def test_make_refuses_a_missing_file(self):
        self.installer_queue()
        self.fold()
        (self.over / "files" / NSI).unlink()
        with self.assertRaisesRegex(overlay.Refused, f"(?s)deleted.txt.*{NSI}"):
            overlay.make(self.engine, self.repo)
        # A file added by hand is recorded too, and goes again with its line in base.txt
        fx._write(self.over / "files", NSI, "two\n")
        fx._write(self.over / "files", RTF, "r\n")
        self.assertTrue(overlay.make(self.engine, self.repo))
        (self.over / "files" / RTF).unlink()
        with self.assertRaisesRegex(overlay.Refused, RTF):
            overlay.make(self.engine, self.repo)
        base = self.over / "base.txt"
        base.write_text("".join(x for x in base.read_text().splitlines(True) if RTF not in x))
        self.assertTrue(overlay.make(self.engine, self.repo))
        base.unlink()  # as an interrupted pull leaves it
        with self.assertRaisesRegex(overlay.Refused, "base.txt"):
            overlay.make(self.engine, self.repo)

    def test_make_refuses_other_hunks_in_the_installer_patch(self):
        self.installer_queue()
        self.fold()
        patch = self.patches / overlay.INSTALLER
        self.git("checkout", "-q", "--detach", "out~1")  # out~1 is 0265; 0270 comes after it
        fx._write(self.repo, "src/extra.c", "e\n")
        self.git("add", "-A")
        self.git("commit", "-q", "--amend", "--no-edit")
        env = envelope.read_patch(patch)
        patch.write_text(export.format_patch(self.repo, "HEAD", env))
        with self.assertRaisesRegex(overlay.Refused, "src/extra.c"):
            overlay.make(self.engine, self.repo)

    def test_command_line(self):
        self.upstream()
        err, out = io.StringIO(), io.StringIO()
        with redirect_stderr(err), redirect_stdout(out):
            code = overlay.main(["make", "--engine", str(self.engine), "--repo", str(self.repo)])
        self.assertEqual(code, 1)
        self.assertIn("rewrite --installer makes it", err.getvalue())


if __name__ == "__main__":
    unittest.main(verbosity=1)
