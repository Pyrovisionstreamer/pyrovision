#!/usr/bin/env python3
"""Tests of scripts/ci/check-engine-queue.py on small patch queues made here by git format-patch.

    scripts/ci/test-check-engine-queue.py
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "check-engine-queue.py"
NSI = "packaging/windows/a.nsi"
WEB = "src_assets/common/assets/web/config.html"
LOGO = "src_assets/common/assets/web/public/images/logo.png"
OVERLAY = "engine/packaging/windows-installer"
PATHS = SCRIPT.parents[2] / OVERLAY / "paths.txt"
OWN = "packaging/windows/own.ps1"


class CheckEngineQueue(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="engine-queue."))
        self.addCleanup(shutil.rmtree, self.dir)
        self.tree = self.dir / "tree"      # stands for the patched engine tree
        self.repo = self.dir / "repo"      # stands for this repository
        (self.repo / "engine/patches").mkdir(parents=True)
        self.tree.mkdir()
        self.write(f"{OVERLAY}/paths.txt", PATHS.read_text(encoding="utf-8"))
        self.git("init", "-q", "-b", "main")
        self.commit({NSI: b"v1\n", WEB: b"<p>1</p>\n", LOGO: b"\x89PNG\0one", "src/x.c": b"int x;\n"})
        self.patch("0265-w.patch", {OWN: b"own\n"})
        self.write(f"{OVERLAY}/files/{OWN}", "own\n")
        self.write(f"{OVERLAY}/deleted.txt", "")
        self.write_base(OWN)

    def git(self, *args):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
                   GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid",
                   GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        return subprocess.run(["git", "-C", str(self.tree), *args], check=True, capture_output=True, env=env).stdout

    def commit(self, files, message="c"):
        for path, data in files.items():
            full = self.tree / path
            if data is None:
                full.unlink()
                continue
            full.parent.mkdir(parents=True, exist_ok=True)
            full.write_bytes(data)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)

    def patch(self, name, files, message="c"):
        """Commits files ({path: bytes, or None to delete}) and writes the commit as patch `name`."""
        self.commit(files, message)
        (self.repo / "engine/patches" / name).write_bytes(
            self.git("format-patch", "-1", "--stdout", "--full-index", "--binary"))

    def write(self, path, text):
        full = self.repo / path
        full.parent.mkdir(parents=True, exist_ok=True)
        full.write_bytes(text.encode())

    def write_base(self, *paths):
        """base.txt for paths, as they were before the last commit."""
        rows = []
        for p in sorted(paths):
            entry = self.git("ls-tree", "HEAD~1", "--", p).decode().split()
            rows.append(f"{entry[0]} {entry[2]} {p}\n" if entry else f"000000 {'0' * 40} {p}\n")
        self.write(f"{OVERLAY}/base.txt", "".join(rows))

    def run_check(self, *args):
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo), *args],
                           capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def assert_fails(self, *lines):
        rc, out = self.run_check()
        self.assertEqual(rc, 1, out)
        for line in lines:
            self.assertIn(line, out.splitlines())

    def assert_passes(self):
        rc, out = self.run_check()
        self.assertEqual(rc, 0, out)
        return out

    def test_installer_and_web_paths(self):
        self.patch("0060-w.patch", {WEB: b"<p>2</p>\n"})  # the last that may change the web UI
        self.patch("0076-z.patch", {LOGO: b"\x89PNG\0two"})
        self.assert_passes()
        self.patch("0100-x.patch", {"packaging/windows/b.nsi": b"new\n"})
        self.patch("0147-y.patch", {WEB: b"<p>3</p>\n"})
        self.assert_fails("0100-x.patch: packaging/windows/b.nsi is an installer path outside 0265",
                          f"0147-y.patch: {WEB} is web UI after 0060",
                          "FAIL: 1 file(s) break rule 1, 1 break rule 2")

    def test_every_installer_path(self):
        paths = [NSI, "src_assets/windows/misc/a.ps1", "src_assets/windows/drivers/x/install.ps1",
                 "cmake/packaging/windows.cmake", "cmake/packaging/windows_wix.cmake",
                 "tests/unit/test_windows_installer_policy.py", "tests/unit/test_installer_config_repeats.py"]
        self.patch("0100-x.patch", {p: b"new\n" for p in paths})
        self.assert_fails(*(f"0100-x.patch: {p} is an installer path outside 0265" for p in paths))

    def test_a_rename_out_of_the_installer_counts(self):
        self.commit({NSI: b"one\ntwo\nthree\nfour\n"})
        self.patch("0100-x.patch", {NSI: None, "src/a.nsi": b"one\ntwo\nthree\nfour\n"})
        self.assert_fails(f"0100-x.patch: {NSI} is an installer path outside 0265")

    def test_text_that_looks_like_a_section_is_not_one(self):
        # In the message, and as hunk lines that read "+++ ..." and "-- "
        self.commit({"src/x.sql": b"- \nend\n"})
        self.patch("0100-x.patch", {"src/x.sql": f"end\n++ b/{NSI}\n".encode()},
                   f"c\n\ndiff --git a/{NSI} b/{NSI}\n")
        self.assert_passes()

    def test_a_file_with_no_newline_at_the_end(self):
        self.commit({"src/x.c": b"int x;"})
        self.patch("0100-x.patch", {"src/x.c": b"int y;", NSI: b"v2\n"})
        self.assert_fails(f"0100-x.patch: {NSI} is an installer path outside 0265")

    def test_an_ambiguous_path_fails(self):
        self.patch("0100-x.patch", {"src/a b/x.c": b"int y;\n"})
        self.assertIn("FAIL: 0100-x.patch: can't read", self.run_check()[1])

    def test_a_file_without_a_readable_diff_fails(self):
        self.patch("0100-x.patch", {"src/x.c": b"int y;\n"})
        path = self.repo / "engine/patches/0100-x.patch"
        whole = path.read_bytes()
        path.write_bytes(whole[:whole.index(b"+int y;")])
        self.assertEqual(self.run_check(), (1, "FAIL: 0100-x.patch: a hunk ends early\n"))
        path.write_bytes(b"Subject: empty\n---\n")
        self.assertEqual(self.run_check(), (1, "FAIL: 0100-x.patch: no diff\n"))

    def test_no_patches_fails(self):
        (self.repo / "engine/patches/0265-w.patch").unlink()
        self.assertEqual(self.run_check(), (1, "FAIL: no patch files in engine/patches\n"))

    def test_paths_txt_names_the_installer_paths(self):
        self.patch("0100-x.patch", {NSI: b"v2\n"})
        self.write(f"{OVERLAY}/paths.txt", "# installer\n^src/y\\.c$\n^src/x\\.c$\n")
        self.assert_passes()
        self.patch("0101-x.patch", {"src/x.c": b"int y;\n"})
        self.assert_fails("0101-x.patch: src/x.c is an installer path outside 0265")
        (self.repo / OVERLAY / "paths.txt").unlink()
        self.assert_fails(f"FAIL: {self.repo / OVERLAY / 'paths.txt'}: missing or no regex")

    def overlay(self):
        """A 0265 that agrees with files/, deleted.txt and base.txt."""
        (self.repo / OVERLAY / "files" / OWN).unlink()
        self.commit({"packaging/windows/old.vbs": b"old\n"})
        self.patch("0265-w.patch", {NSI: b"v2\r\n", "packaging/windows/old.vbs": None})
        self.write(f"{OVERLAY}/files/{NSI}", "v2\r\n")
        self.write(f"{OVERLAY}/deleted.txt", "packaging/windows/old.vbs\n")
        self.write_base(NSI, "packaging/windows/old.vbs")

    def test_overlay_matches(self):
        self.overlay()
        self.assertIn("0265 matches 1 file(s) and 1 deletion(s)", self.assert_passes())

    def test_overlay_differs(self):
        self.overlay()
        self.write(f"{OVERLAY}/files/{NSI}", "v3\r\n")
        self.assert_fails(f"0265-w.patch: {NSI} differs from files/; run overlay.py make, or pull after a pin move", "FAIL: 1 break(s) of rule 3")

    def test_overlay_file_on_one_side_only(self):
        self.overlay()
        self.write(f"{OVERLAY}/files/packaging/windows/b.nsi", "b\n")
        self.write(f"{OVERLAY}/deleted.txt", "packaging/windows/c.vbs\n")
        self.assert_fails("0265-w.patch: packaging/windows/b.nsi is in files/ but not in the patch; run overlay.py make",
                          "0265-w.patch: packaging/windows/c.vbs is in deleted.txt but not deleted; run overlay.py make",
                          "0265-w.patch: packaging/windows/old.vbs is deleted but not in deleted.txt")
        (self.repo / OVERLAY / "files" / NSI).unlink()
        self.assert_fails(f"0265-w.patch: {NSI} is not in files/")

    def rename_overlay(self, new_text):
        """A 0265 that renames old.vbs to new.vbs, with files/ and deleted.txt in step."""
        (self.repo / OVERLAY / "files" / OWN).unlink()
        text = "".join(f"line {i}\n" for i in range(30))
        self.commit({"packaging/windows/old.vbs": text.encode()})
        self.patch("0265-w.patch", {"packaging/windows/old.vbs": None, "packaging/windows/new.vbs": new_text(text).encode()})
        self.assertIn(b"rename from", (self.repo / "engine/patches/0265-w.patch").read_bytes())
        self.write(f"{OVERLAY}/files/packaging/windows/new.vbs", new_text(text))
        self.write(f"{OVERLAY}/deleted.txt", "packaging/windows/old.vbs\n")
        self.write_base("packaging/windows/old.vbs", "packaging/windows/new.vbs")

    def test_overlay_renames_a_file(self):
        self.rename_overlay(lambda text: text)  # no index line
        self.assertIn("0265 matches 1 file(s) and 1 deletion(s)", self.assert_passes())
        self.write(f"{OVERLAY}/deleted.txt", "")
        self.assert_fails("0265-w.patch: packaging/windows/old.vbs is deleted but not in deleted.txt")

    def test_overlay_renames_and_edits_a_file(self):
        self.rename_overlay(lambda text: text + "one more\n")
        self.assertIn("0265 matches 1 file(s) and 1 deletion(s)", self.assert_passes())
        self.write(f"{OVERLAY}/files/packaging/windows/new.vbs", "other\n")
        self.assert_fails("0265-w.patch: packaging/windows/new.vbs differs from files/; run overlay.py make, or pull after a pin move")

    def test_overlay_without_its_patch(self):
        self.patch("0100-x.patch", {"src/x.c": b"int y;\n"})
        (self.repo / "engine/patches/0265-w.patch").unlink()
        self.assert_fails("0265: no patch file in engine/patches", "FAIL: 1 break(s) of rule 3")
        shutil.rmtree(self.repo / OVERLAY / "files")
        for name in ("deleted.txt", "base.txt"):
            (self.repo / OVERLAY / name).unlink()
        self.assert_fails("0265: no patch file in engine/patches", "FAIL: 1 break(s) of rule 3")

    def test_overlay_without_its_folder(self):
        shutil.rmtree(self.repo / OVERLAY / "files")
        for name in ("deleted.txt", "base.txt"):
            (self.repo / OVERLAY / name).unlink()
        self.assert_fails(f"0265-w.patch: {OWN} is not in files/", "0265-w.patch: deleted.txt is missing",
                          "0265-w.patch: base.txt is missing; run overlay.py pull", "FAIL: 3 break(s) of rule 3")

    def test_overlay_modes(self):
        self.overlay()
        path = self.repo / OVERLAY / "files" / NSI
        path.chmod(0o755)
        self.assert_fails(f"0265-w.patch: {NSI} is 100755 in files/, 100644 in the patch; run overlay.py make",
                          "FAIL: 1 break(s) of rule 3")
        # 0265 makes it executable, with no edit
        (self.repo / OVERLAY / "deleted.txt").write_text("")
        (self.tree / NSI).chmod(0o755)
        self.patch("0265-w.patch", {})
        self.write_base(NSI)
        self.assert_passes()
        path.chmod(0o644)
        self.assert_fails(f"0265-w.patch: {NSI} is 100644 in files/, 100755 in the patch; run overlay.py make")

    def test_a_new_file_s_mode(self):
        (self.repo / OVERLAY / "files" / OWN).chmod(0o755)
        self.assert_fails(f"0265-w.patch: {OWN} is 100755 in files/, 100644 in the patch; run overlay.py make")

    def test_a_renamed_file_s_mode(self):
        self.rename_overlay(lambda text: text)  # the patch doesn't show the mode; base.txt has it
        (self.repo / OVERLAY / "files/packaging/windows/new.vbs").chmod(0o755)
        self.assert_fails("0265-w.patch: packaging/windows/new.vbs is 100755 in files/, 100644 in the patch; "
                          "run overlay.py make")

    def test_base_txt(self):
        self.overlay()
        base = self.repo / OVERLAY / "base.txt"
        good = base.read_text()
        nsi, old = good.splitlines()
        blob = nsi.split()[1]
        for text, problem in (
                ("junk\n" + good, "base.txt: can't read 'junk'; run overlay.py pull"),
                (good + nsi + "\n", f"base.txt lists {NSI} twice; run overlay.py pull"),
                (old + "\n", f"{NSI} is not in base.txt; run overlay.py pull"),
                (good + f"000000 {'0' * 40} packaging/windows/c.vbs\n",
                 "packaging/windows/c.vbs is in base.txt but not in the patch; run overlay.py pull"),
                (good.replace(blob, "1" * 40),
                 f"{NSI} is 100644 {'1' * 40} in base.txt, but the patch changes 100644 {blob}; run overlay.py pull"),
                (good.replace("100644", "100755", 1),
                 f"{NSI} is 100755 {blob} in base.txt, but the patch changes 100644 {blob}; run overlay.py pull")):
            with self.subTest(problem):
                base.write_text(text)
                self.assert_fails(f"0265-w.patch: {problem}", "FAIL: 1 break(s) of rule 3")

    def test_report(self):
        (self.repo / "engine/patches/0265-w.patch").unlink()
        self.patch("0100-x.patch", {NSI: b"v2\n", "packaging/windows/b.nsi": b"1\n2\n"})
        self.patch("0101-x.patch", {"packaging/windows/b.nsi": b"1\n", "src/x.c": b"int y;\n"})
        self.patch("0102-x.patch", {"packaging/windows/b.nsi": None, "packaging/windows/c.nsi": b"1\n"})  # renamed
        self.patch("0147-y.patch", {WEB: b"<p>3</p>\n"})
        self.assertEqual(self.run_check("--report"), (0,
                         "O: 3 paths (2 new, 1 upstream) in 3 patches; whole 2, split 1; +3/-2\n"
                         "W: 1 patches after 0060; +1/-1\n"))

    def test_output_is_short_and_the_log_whole(self):
        self.patch("0100-x.patch", {f"packaging/windows/{i}.nsi": b"x\n" for i in range(30)})
        log = self.dir / "log"
        rc, out = self.run_check("--log", str(log))
        self.assertEqual(rc, 1)
        self.assertEqual(len(out.splitlines()), 20)
        self.assertIn("FAIL: 1 file(s) break rule 1", out.splitlines()[-1])
        self.assertEqual(log.read_text().count("is an installer path"), 30)


if __name__ == "__main__":
    unittest.main()
