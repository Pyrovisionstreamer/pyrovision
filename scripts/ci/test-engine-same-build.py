#!/usr/bin/env python3
"""Tests of scripts/ci/engine-same-build.py on a small git repository and a small CMake + Ninja
project made here. Needs git, cmake, ninja and a C compiler; without one the tests fail, they
don't skip.

    scripts/ci/test-engine-same-build.py
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

SCRIPT = pathlib.Path(__file__).resolve().with_name("engine-same-build.py")
# The glob makes ninja re-check it before every build, as the engine's does
CMAKE = """cmake_minimum_required(VERSION 3.20)
project(small C)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
file(GLOB sources CONFIGURE_DEPENDS src/*.c)
file(GLOB plain plain/*.c)
file(READ text.txt text)
add_library(part STATIC part.c ${plain})
add_library(unbuilt STATIC EXCLUDE_FROM_ALL part.c)
add_executable(vibepollo ${sources})
target_link_libraries(vibepollo PRIVATE part)
target_include_directories(vibepollo PRIVATE first second)
target_compile_definitions(vibepollo PRIVATE "GREETING=\\"a b\\"")
install(TARGETS vibepollo DESTINATION bin)
install(FILES page.html link DESTINATION share)
install(DIRECTORY second DESTINATION share DIRECTORY_PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)
"""
MAIN = '#include <stdio.h>\nint helper(void);\nint main(void) { puts(GREETING); return helper(); }\n'


class SameBuild(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="same-build."))
        self.addCleanup(shutil.rmtree, self.dir)

    def tool(self, *args, status=0, **env):
        r = subprocess.run([sys.executable, SCRIPT, *args, "--log", self.dir / "log"], capture_output=True, text=True,
                           env=dict(os.environ, **env))
        self.assertEqual(r.returncode, status, r.stdout + r.stderr)
        self.assertLessEqual(len(r.stdout.splitlines()), 20)
        return r.stdout

    def write(self, name, text):
        path = self.dir / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def compare(self, a, b, status):
        return self.tool("compare", self.write("m1", a), self.write("m2", b), status=status)


class Tree(SameBuild):
    def git(self, *args):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid", GIT_COMMITTER_NAME="t",
                   GIT_COMMITTER_EMAIL="t@example.invalid", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        return subprocess.run(["git", "-C", self.dir, *args], check=True, capture_output=True, text=True,
                              env=env).stdout.strip()

    def test_tree(self):
        self.git("init", "-q")
        self.write("src/main.c", "x")
        self.write("web/x.html", "x")
        self.git("add", "src", "web")
        self.git("commit", "-qm", "A")
        self.git("commit", "-qm", "B", "--allow-empty")
        self.write("web/x.html", "y")
        self.git("commit", "-qam", "C")
        self.git("mv", "src/main.c", "web/main.c")
        self.git("commit", "-qm", "D")
        repo = ("--repo", self.dir)
        self.assertIn("SAME", self.tool("tree", "HEAD~3", "HEAD~2", *repo))
        self.assertIn("SAME", self.tool("tree", self.git("rev-parse", "HEAD~3^{tree}"), "HEAD~2", *repo))
        self.assertIn("web/x.html", self.tool("tree", "HEAD~2", "HEAD~1", *repo, status=1))
        self.assertIn("SAME", self.tool("tree", "HEAD~2", "HEAD~1", "--allow", "^web/", *repo))
        # A file moved into an allowed folder has still left the other one
        out = self.tool("tree", "HEAD~1", "HEAD", "--allow", "^web/", *repo, status=1)
        self.assertIn("src/main.c", out)
        self.assertNotIn("web/main.c", out)
        self.tool("tree", "HEAD", "nosuch", *repo, status=2)

    def test_tree_sees_an_ignored_submodule(self):
        self.git("init", "-q")
        self.write(".gitmodules", '[submodule "s"]\n\tpath = s\n\turl = ./s\n')
        self.git("add", ".gitmodules")
        for pin in "12":
            self.git("update-index", "--add", "--cacheinfo", f"160000,{pin * 40},s")
            self.git("commit", "-qm", pin)
        trees = ("tree", "HEAD~1", "HEAD", "--repo", self.dir)
        for config in ((), ("-f", self.dir / ".gitmodules")):
            with self.subTest(config=config):
                self.git("config", *config, "submodule.s.ignore", "all")
                self.assertIn("s\nDIFF", self.tool(*trees, status=1))
                self.assertIn("1 allowed", self.tool(*trees, "--allow", "^s$"))
                self.git("config", *config, "--unset", "submodule.s.ignore")

    def test_other_ids_are_not_same_without_a_path(self):
        # A replaced tree object makes git list no difference between two ids
        self.git("init", "-q")
        for text in "ab":
            self.write("f", text)
            self.git("add", "f")
            self.git("commit", "-qm", text)
        self.git("replace", self.git("rev-parse", "HEAD^{tree}"), self.git("rev-parse", "HEAD~1^{tree}"))
        self.tool("tree", "HEAD~1", "HEAD", "--repo", self.dir, status=2)


class Compare(SameBuild):
    def test_compare(self):
        self.assertIn("SAME (1 entries)", self.compare("a  f1\n", "a  f1\n", 0))
        self.assertIn("f1: a != b", self.compare("a  f1\n", "b  f1\n", 1))
        self.assertIn("f2: only in", self.compare("a  f1\n", "a  f1\nb  f2\n", 1))
        self.assertIn("f2: only in", self.compare("a  f1\nb  f2\n", "a  f1\n", 1))
        self.assertIn("40 of 40", self.compare("".join(f"a  f{i}\n" for i in range(40)),
                                               "".join(f"b  f{i}\n" for i in range(40)), 1))

    def test_nothing_to_compare_is_no_proof(self):
        self.compare("", "", 2)
        self.compare("garbage\n", "garbage\n", 2)
        self.tool("compare", self.dir / "none", self.dir / "none", status=2)

    def test_a_list_against_itself_is_no_proof(self):
        one = self.write("m1", "a  f1\n")
        (self.dir / "link").symlink_to(one)
        os.link(one, self.dir / "hard")
        for other in (one, self.dir / "link", self.dir / "hard"):
            self.assertIn("same file", self.tool("compare", one, other, status=2))


class Help(SameBuild):
    def test_help_has_the_recipe_and_the_limits(self):
        out = subprocess.run([sys.executable, SCRIPT, "--help"], check=True, capture_output=True, text=True).stdout
        for word in ("Recipe", "COMMIT=", "release=", "Limits", "copied"):
            self.assertIn(word, out)


class Build(SameBuild):
    def setUp(self):
        super().setUp()
        self.source = self.dir / "source"
        self.edit("CMakeLists.txt", CMAKE)
        self.edit("src/main.c", MAIN)
        self.edit("src/helper.c", '#include <r.h>\nint part(void);\nint helper(void) { return R + part(); }\n')
        self.edit("part.c", "int part(void) { return 0; }\n")
        self.edit("second/r.h", "#define R 0\n")
        self.edit("text.txt", "x")
        self.edit("page.html", "x")
        (self.source / "link").symlink_to("page.html")
        self.out = self.dir / "build"
        self.build()

    def edit(self, name, text):
        return self.write(f"source/{name}", text)

    def build(self, clean=True):
        if clean:
            shutil.rmtree(self.out, ignore_errors=True)
        # No launcher: the CI job's would put this project in its compiler cache
        env = {k: v for k, v in os.environ.items() if not k.endswith("_COMPILER_LAUNCHER")}
        for cmd in (["cmake", "-S", self.source, "-B", self.out, "-G", "Ninja"], ["ninja", "-C", self.out]):
            subprocess.run(cmd, check=True, capture_output=True, env=env)

    def manifests(self, name):
        for mode in ("stage", "bin", "pp"):
            self.tool(mode, self.out, self.dir / f"{name}.{mode}")

    def differs(self, mode, status=1):
        return self.tool("compare", self.dir / f"a.{mode}", self.dir / f"b.{mode}", status=status)

    def test_same_again_after_a_clean_build(self):
        self.manifests("a")
        self.build()
        self.manifests("b")
        for mode in ("stage", "bin", "pp"):
            self.differs(mode, status=0)

    def test_source_line(self):
        self.manifests("a")
        self.edit("src/helper.c", "int helper(void) { return 1; }\n")
        self.build()
        self.manifests("b")
        self.assertIn("usr/local/bin/vibepollo", self.differs("stage"))
        for mode in ("bin", "pp"):
            out = self.differs(mode)
            self.assertIn("helper.c", out)
            self.assertNotIn("main.c", out)

    def test_compiler_flag(self):
        self.manifests("a")
        self.edit("CMakeLists.txt", CMAKE + "set_source_files_properties("
                   f"{self.source}/src/helper.c PROPERTIES COMPILE_OPTIONS -O2)\n")
        self.build()
        self.manifests("b")
        self.assertIn("helper.c", self.differs("bin"))
        out = self.differs("pp")
        self.assertIn("helper.c.o (flags)", out)
        self.assertNotIn("helper.c.o:", out)

    def test_installed_mode(self):
        self.manifests("a")
        self.edit("CMakeLists.txt", CMAKE.replace("FILES page.html", "PROGRAMS page.html"))
        self.build()
        self.manifests("b")
        self.assertIn("page.html", self.differs("stage"))
        self.differs("bin", status=0)

    def test_installed_link(self):
        self.manifests("a")
        (self.source / "link").unlink()
        (self.source / "link").symlink_to("other")
        self.build()
        self.manifests("b")
        self.assertIn("share/link: link:", self.differs("stage"))

    def test_installed_folder_mode(self):
        self.manifests("a")
        self.edit("CMakeLists.txt", CMAKE.replace("OWNER_EXECUTE)", "OWNER_EXECUTE GROUP_READ)"))
        self.build()
        self.manifests("b")
        self.assertIn("share/second: dir:700 != dir:740", self.differs("stage"))

    def test_static_library(self):
        self.manifests("a")
        self.edit("part.c", "int part(void) { return 1; }\n")
        self.build()
        self.manifests("b")
        self.assertIn("libpart.a: ", self.differs("bin"))

    def test_linker_flag(self):
        self.manifests("a")
        self.edit("CMakeLists.txt", CMAKE + "target_link_options(vibepollo PRIVATE -Wl,-rpath,/x)\n")
        self.build()
        self.manifests("b")
        out = self.differs("bin")
        self.assertIn("vibepollo: ", out)
        self.assertIn("DIFF (1 of", out)

    def test_an_object_that_was_not_built_is_listed(self):
        self.tool("bin", self.out, self.dir / "a.bin")
        self.assertRegex((self.dir / "a.bin").read_text(), r"(?m)^missing  .*unbuilt.*part\.c")

    def test_stage_installs_files_not_links_to_them(self):
        self.tool("stage", self.out, self.dir / "a.stage")
        self.tool("stage", self.out, self.dir / "b.stage", CMAKE_INSTALL_MODE="ABS_SYMLINK")
        self.differs("stage", status=0)

    def test_lists_need_a_build_newer_than_every_source(self):
        """Changes ninja can't see: the build is old, though noop passes."""
        def older():
            text = (self.source / "part.c").read_text()
            os.utime(self.edit("part.c", text.replace("0", "7")), (1, 1))

        def folder():
            self.write("spare/r.h", "#define R 3\n")
            time.sleep(0.05)
            self.build()
            (self.dir / "spare").rename(self.source / "first")

        for name, change in (
                ("read by configure", lambda: self.edit("text.txt", "y")),
                ("plain glob", lambda: self.edit("plain/new.c", "int unused;\n")),
                ("older time", older),
                ("moved folder with a header that hides another", folder),
                ("removed", lambda: (self.source / "plain/README").unlink())):
            with self.subTest(name):
                self.edit("plain/README", "x")
                self.build()
                self.manifests("a")
                change()
                self.tool("noop", self.out)
                for mode in ("stage", "bin", "pp"):
                    self.assertIn("changed after", self.tool(mode, self.out, self.dir / "b", status=2))
                    self.assertFalse((self.dir / "b").exists())

    def test_a_second_run_in_the_same_folder_is_no_clean_build(self):
        self.edit("text.txt", "y")
        self.build(clean=False)
        self.tool("noop", self.out)
        self.assertIn("changed after", self.tool("bin", self.out, self.dir / "a.bin", status=2))

    def test_lists_need_a_finished_build(self):
        next(self.out.rglob("helper.c.o")).unlink()
        for mode in ("stage", "bin", "pp"):
            self.assertIn("isn't up to date", self.tool(mode, self.out, self.dir / "a", status=2))

    def test_a_failed_install_gives_no_list(self):
        self.write("fake/cmake", "#!/bin/sh\n[ \"$1\" = -P ]\n").chmod(0o755)
        self.tool("stage", self.out, self.dir / "a", status=2, PATH=f"{self.dir}/fake:{os.environ['PATH']}")

    def test_noop(self):
        self.assertIn("ninja: no work to do.", self.tool("noop", self.out))
        self.edit("page.html", "y")
        self.tool("noop", self.out)
        os.utime(self.source / "src/main.c")
        self.assertIn("main.c", self.tool("noop", self.out, status=1))
        # An old build proves nothing about the source: no manifest, also not an earlier one
        for mode in ("stage", "bin", "pp"):
            old = self.write(f"old.{mode}", "a  f1\n")
            self.tool(mode, self.out, old, status=2)
            self.assertFalse(old.exists())

    def test_noop_sees_cmake_inputs(self):
        self.edit("src/new.c", "int unused;\n")
        self.tool("noop", self.out, status=1)
        self.build(clean=False)
        self.tool("noop", self.out)
        os.utime(self.source / "CMakeLists.txt")
        self.tool("noop", self.out, status=1)

    def test_pp_leaves_the_build_alone(self):
        def state():
            return {p: p.stat().st_mtime_ns for p in self.out.rglob("*") if p.is_file()}
        before = state()
        self.tool("pp", self.out, self.dir / "a.pp")
        self.assertEqual(before, state())


if __name__ == "__main__":
    unittest.main()
