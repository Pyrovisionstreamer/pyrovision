#!/usr/bin/env python3
"""Tests of scripts/ci/changed-paths.py, which engine.yml's changes job uses for its optional
jobs, and of path lists that two workflows share.

    scripts/ci/test-changed-paths.py

Each case runs the script in a small git repository made here, with an origin/main ref.
"""

import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPT = os.path.join(REPO, "scripts", "ci", "changed-paths.py")
OUTS = ["--out", "package", "engine/packaging/arch/**", "engine/patches/*-packaging-*", "VERSION",
        "--out", "gpu", "engine/patches/*-pyrowave-*", "!engine/patches/*-windows-*"]


class ChangedPaths(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="changed-paths.")
        self.addCleanup(shutil.rmtree, self.dir)
        self.git("init", "-q", "-b", "main")
        self.commit({"README.md": "x"})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def git(self, *args):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
                   GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid", GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_CONFIG_NOSYSTEM="1")
        return subprocess.run(["git", "-C", self.dir, *args], check=True, capture_output=True, text=True,
                              env=env).stdout.strip()

    def commit(self, files):
        for path, text in files.items():
            full = os.path.join(self.dir, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w") as f:
                f.write(text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c")
        return self.git("rev-parse", "HEAD")

    def run_script(self, *extra, event="push"):
        out = os.path.join(self.dir, ".gh-output")
        env = dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_OUTPUT=out)
        r = subprocess.run([sys.executable, SCRIPT, *extra, *OUTS], cwd=self.dir, capture_output=True, text=True,
                           env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(out) as f:
            answers = dict(ln.split("=", 1) for ln in f.read().split())
        os.unlink(out)
        return answers, r.stdout

    def branch(self):
        self.git("checkout", "-q", "-b", "agent/x")

    def test_schedule_and_dispatch_run_everything(self):
        self.branch()
        self.commit({"docs/a.md": "x"})
        for event in ("schedule", "workflow_dispatch"):
            answers, _ = self.run_script(event=event)
            self.assertEqual(answers, {"package": "true", "gpu": "true"}, event)

    def test_a_branch_that_changes_no_matching_file(self):
        self.branch()
        self.commit({"host/app/src/main.rs": "x", "engine/patches/0300-stream-x.patch": "x"})
        answers, out = self.run_script()
        self.assertEqual(answers, {"package": "false", "gpu": "false"})
        self.assertIn("2 file(s) changed", out)

    def test_the_whole_branch_counts_not_only_the_last_push(self):
        self.branch()
        before = self.commit({"engine/packaging/arch/PKGBUILD": "x"})
        self.commit({"docs/a.md": "x"})
        # second push's before is the first push's head; the branch's first commit still counts
        answers, out = self.run_script("--base", before)
        self.assertEqual(answers["package"], "true")
        self.assertIn("engine/packaging/arch/PKGBUILD", out)

    def test_globs_and_exclusions(self):
        self.branch()
        self.commit({"VERSION": "1", "engine/patches/0301-pyrowave-windows-y.patch": "x"})
        answers, _ = self.run_script()
        self.assertEqual(answers, {"package": "true", "gpu": "false"})  # '!' excludes again
        self.git("checkout", "-q", "main")
        self.git("checkout", "-q", "-b", "agent/y")
        self.commit({"engine/patches/sub/0302-pyrowave-z.patch": "x", "engine/VERSION": "2"})
        answers, _ = self.run_script()
        self.assertEqual(answers, {"package": "false", "gpu": "false"})  # '*' stays in one folder

    def test_the_base_first_push_runs_nothing_optional(self):
        # base-first push of a new branch at main's head (pv-ci push): before is all zeros
        answers, out = self.run_script("--base", "0" * 40)
        self.assertEqual(answers, {"package": "false", "gpu": "false"})
        self.assertIn("nothing optional runs", out)

    def test_no_base_runs_everything(self):
        answers, out = self.run_script("--base", "1234567" * 5 + "12345")  # on main, not in the clone
        self.assertEqual(answers, {"package": "true", "gpu": "true"})
        self.assertIn("everything runs", out)
        answers, _ = self.run_script()  # on main, no base given (a re-run with no before)
        self.assertEqual(answers, {"package": "true", "gpu": "true"})
        # all zeros but no origin/main to tell main's head: everything
        self.branch()
        self.commit({"docs/a.md": "x"})
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        answers, _ = self.run_script("--base", "0" * 40)
        self.assertEqual(answers, {"package": "true", "gpu": "true"})

    def test_on_main_the_push_s_commits(self):
        before = self.git("rev-parse", "HEAD")
        self.commit({"engine/patches/0303-pyrowave-q.patch": "x"})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        answers, _ = self.run_script("--base", before)
        self.assertEqual(answers, {"package": "false", "gpu": "true"})

    def test_no_origin_main_uses_the_base(self):
        self.branch()
        before = self.git("rev-parse", "HEAD")
        self.commit({"engine/packaging/arch/x": "x"})
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        answers, _ = self.run_script("--base", before)
        self.assertEqual(answers, {"package": "true", "gpu": "false"})

    def test_a_number_bump_only_is_not_a_change(self):
        self.commit({"engine/packaging/arch/PKGBUILD": "pkgver=1\npkgrel=28\nsource=a\n"})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.branch()
        self.commit({"engine/packaging/arch/PKGBUILD": "pkgver=1\npkgrel=29\nsource=a\n"})
        bump = ["--bump-only", "engine/packaging/arch/PKGBUILD=pkgrel=[0-9]+$"]
        answers, out = self.run_script(*bump)
        self.assertEqual(answers["package"], "false")
        self.assertIn("a number bump only", out)
        answers, _ = self.run_script()  # without --bump-only it counts
        self.assertEqual(answers["package"], "true")
        self.commit({"engine/packaging/arch/PKGBUILD": "pkgver=1\npkgrel=29\nsource=b\n"})
        answers, _ = self.run_script(*bump)  # any other line counts
        self.assertEqual(answers["package"], "true")

    def test_a_file_moved_out_of_a_listed_folder_counts(self):
        self.commit({"engine/packaging/arch/pyrovision.install": "a long enough file to be seen as a rename\n" * 5})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.branch()
        os.makedirs(os.path.join(self.dir, "docs"))
        self.git("mv", "engine/packaging/arch/pyrovision.install", "docs/old.install")
        self.git("commit", "-q", "-m", "move")
        answers, out = self.run_script()
        self.assertEqual(answers["package"], "true", out)

    def test_a_name_with_non_ascii_characters(self):
        self.branch()
        self.commit({"engine/patches/0002-caf\u00e9-packaging-x.patch": "x"})
        answers, out = self.run_script()
        self.assertEqual(answers["package"], "true", out)

    def test_a_removed_line_that_reads_like_a_header_counts(self):
        self.commit({"engine/packaging/arch/PKGBUILD": "pkgrel=28\n-- danger\n++ more\n"})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.branch()
        self.commit({"engine/packaging/arch/PKGBUILD": "pkgrel=29\n++ more\n"})
        answers, out = self.run_script("--bump-only", "engine/packaging/arch/PKGBUILD=pkgrel=[0-9]+$")
        self.assertEqual(answers["package"], "true", out)

    def test_a_patch_counts_by_the_files_it_patches(self):
        touch = ["--touching", "package", "engine/patches/*.patch", r"(?m)^\+\+\+ b/src/nvhttp|^[+-].*SSL_"]
        self.commit({"engine/patches/0400-api-x.patch": "+++ b/src/nvhttp.cpp\n+int a;\n",
                     "engine/patches/0402-gone.patch": "+++ b/src/nvhttp.h\n+int c;\n"})
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.branch()
        self.commit({"engine/patches/0401-stream-y.patch": "+++ b/src/stream.cpp\n+int s;\n"})
        answers, out = self.run_script(*touch)
        self.assertEqual(answers["package"], "false", out)  # another file, no TLS API: no
        self.commit({"engine/patches/0401-stream-y.patch": "+++ b/src/stream.cpp\n+SSL_free(s);\n"})
        answers, out = self.run_script(*touch)
        self.assertEqual(answers["package"], "true", out)  # the TLS API in another file: yes
        self.commit({"engine/patches/0401-stream-y.patch": "+++ b/src/stream.cpp\n+int s;\n"})
        # an edit of a TLS patch with no keyword in the changed line (M4)
        self.commit({"engine/patches/0400-api-x.patch": "+++ b/src/nvhttp.cpp\n+int a;\n+int b;\n"})
        answers, out = self.run_script(*touch)
        self.assertEqual(answers["package"], "true", out)
        self.assertIn("0400-api-x.patch", out)
        self.assertEqual(answers["gpu"], "false")  # only the named out
        self.git("checkout", "-q", "main")
        self.git("checkout", "-q", "-b", "agent/z")
        self.git("rm", "-q", "engine/patches/0402-gone.patch")
        self.git("commit", "-q", "-m", "drop")
        answers, out = self.run_script(*touch)  # a deleted patch: its text at the base
        self.assertEqual(answers["package"], "true", out)
        r = subprocess.run([sys.executable, SCRIPT, "--touching", "nope", "x", "y", *OUTS], cwd=self.dir,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)

    def test_engine_yml_real_touching_regex(self):
        # the regex engine.yml really passes (L4), not a stand-in: a reflow of the YAML fails here
        with open(os.path.join(REPO, ".gitea", "workflows", "engine.yml")) as f:
            m = re.search(r"--touching package 'engine/patches/\*\.patch' \\\n\s*'([^']+)'", f.read())
        self.assertIsNotNone(m, "engine.yml: no --touching package 'engine/patches/*.patch' '<regex>'")
        touch = ["--touching", "package", "engine/patches/*.patch", m.group(1)]
        self.branch()
        self.commit({"engine/patches/0401-stream-y.patch":
                     "diff --git a/src/stream.cpp b/src/stream.cpp\n--- a/src/stream.cpp\n+++ b/src/stream.cpp\n"
                     "@@ -1 +1 @@\n-int s;\n+int t;\n"})
        answers, out = self.run_script(*touch)
        self.assertEqual(answers["package"], "false", out)  # an unrelated patch: no
        self.commit({"engine/patches/0400-tls-x.patch":
                     "diff --git a/src/nvhttp.cpp b/src/nvhttp.cpp\n--- a/src/nvhttp.cpp\n+++ b/src/nvhttp.cpp\n"
                     "@@ -1 +1 @@\n-int a;\n+int b;\n"})
        answers, out = self.run_script(*touch)
        self.assertEqual(answers["package"], "true", out)  # a patch of the TLS server: yes

    def test_usage_error(self):
        r = subprocess.run([sys.executable, SCRIPT, "--out", "bad name!", "x"], cwd=self.dir, capture_output=True,
                           text=True)
        self.assertEqual(r.returncode, 2)


class WorkflowLists(unittest.TestCase):
    def test_linux_packages_list_is_its_push_paths(self):
        # linux-packages' changes job decides for the whole workflow: its list = the push paths
        sys.path.insert(0, os.path.join(REPO, "tools", "dev"))
        import pvsweep_bot
        import re
        import shlex
        with open(os.path.join(REPO, ".gitea", "workflows", "linux-packages.yml")) as f:
            text = f.read()
        push = pvsweep_bot.workflow_filter(text, "push")["paths"]
        run = text.split("--out packages", 1)[1].split("\n\n", 1)[0]
        listed = [a for a in shlex.split(run.replace("\\\n", " ")) if not a.startswith("-")]
        self.assertTrue(listed and re.match(r"^engine/", listed[0]), listed)
        self.assertEqual(sorted(listed), sorted(push))

    def test_powershell_yml_starts_on_the_setup_sources(self):
        # it compiles them (setup-cs-check): a .cs change must start it, on a push and on a pull request
        sys.path.insert(0, os.path.join(REPO, "tools", "dev"))
        import pvsweep_bot
        with open(os.path.join(REPO, ".gitea", "workflows", "powershell.yml")) as f:
            text = f.read()
        push, pull = (pvsweep_bot.workflow_filter(text, event)["paths"] for event in ("push", "pull_request"))
        self.assertEqual(push, pull)
        for path in ("engine/packaging/windows-installer/files/packaging/windows/bootstrapper/VibeshineInstaller.cs",
                     "engine/packaging/windows-installer/files/packaging/windows/safe-fs/PyrovisionSafeFs.cs",
                     "tools/dev/setup-cs-check", "tools/dev/tests/test_setup_cs_check.py",
                     "tools/dev/tests/test_setup_stream_note.py"):
            self.assertTrue(os.path.isfile(os.path.join(REPO, path)), path)
            self.assertTrue(pvsweep_bot.path_in(path, push), path)
        self.assertFalse(pvsweep_bot.path_in("README.md", push))

    def test_published_host_job_starts_on_host_app_paths(self):
        # checks.yml has its own copy of the paths that Host tests read. Its script runs here with
        # one changed file at a time; `git` is a function that answers for it
        sys.path.insert(0, os.path.join(REPO, "tools", "dev"))
        import pvsweep_bot
        spec = importlib.util.spec_from_file_location("public_export", os.path.join(REPO, "scripts", "public-export.py"))
        export = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(export)
        with open(os.path.join(REPO, "public", ".github", "workflows", "checks.yml")) as f:
            step = f.read().split("- id: diff\n", 1)[1].split("        run: |\n", 1)[1].split("\n\n", 1)[0]
        with open(os.path.join(REPO, ".gitea", "workflows", "host-app.yml")) as f:
            text = f.read()
        tracked = subprocess.run(["git", "-C", REPO, "ls-files", "-z"], check=True, capture_output=True,
                                 text=True).stdout.split("\0")[:-1]
        published = [p for p in tracked if export.published(p)]
        out = os.path.join(tempfile.mkdtemp(prefix="changed-paths."), "out")
        self.addCleanup(shutil.rmtree, os.path.dirname(out))

        def starts_host(path):
            with open(out, "w"):
                pass
            script = "git() { [[ $1 != diff ]] || printf '%s\\n' \"$CHANGED\"; }\n" + textwrap.dedent(step)
            subprocess.run(["bash", "-e", "-o", "pipefail", "-c", script], check=True, capture_output=True,
                           env=dict(os.environ, CHANGED=path, GITHUB_OUTPUT=out, GITHUB_EVENT_NAME="push"))
            with open(out) as f:
                return "host=true\n" in f.readlines()

        self.assertFalse(starts_host("README.md"))
        for event in ("push", "pull_request"):
            patterns = pvsweep_bot.workflow_filter(text, event)["paths"]
            self.assertIn("engine/packaging/windows-installer/files/**", patterns)
            self.assertIn("engine/packaging/arch/pyrovision.install", patterns)
            for pattern in patterns:
                # A pattern that matches no published file has nothing to start there
                files = [p for p in published if pvsweep_bot.path_in(p, [pattern])]
                for path in files[:1] if pattern == "host/app/**" else files:
                    self.assertTrue(starts_host(path), f"{path} ({pattern}) starts host-app.yml, not checks.yml's host")


if __name__ == "__main__":
    unittest.main(verbosity=1)
