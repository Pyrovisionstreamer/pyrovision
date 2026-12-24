#!/usr/bin/env python3
"""check-patch-series.sh on spoiled copies of the real patches, and that tv/NOTICE and pwprobe's
SOURCE.txt name the patches their builds apply. Compiles nothing. Needs the sources that script
downloads, so .gitea/workflows/pyrowave-patches.yml runs it, not test-pyrowave-native.sh.
Run: python3 -I tv/tools/pyrowave/test_patch_series.py"""
import glob
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
PATCHES = "tv/tools/pyrowave/patches"
MOONLIGHT = "client/windows/moonlight-patches"
SERIES = PATCHES + "/series"
PROVENANCE = "tv/app/src/main/jni/pyrowave-renderer/prebuilt/PROVENANCE"
WORKFLOW = ".gitea/workflows/pyrowave-patches.yml"
OWN = ["0001-decoder-reject-short-block.patch", "0002-idwt-frag-edge-handling-a0d2e71.patch",
       "0003-dequant-narrow-subgroups-a32b05e.patch"]
FAULT_HOOK = "0020-pyrovision-granite-test-fault-hook.patch"  # build-pyrowave.sh --host adds it, series must not


def read(path):
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


def folder():
    return sorted(n for n in os.listdir(os.path.join(REPO, PATCHES)) if n.endswith(".patch"))


class CheckScript(unittest.TestCase):
    def setUp(self):
        base = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
        if base == "/tmp" or base.startswith("/tmp/"):
            base = os.path.join(os.path.expanduser("~"), ".cache", "pyrovision-tests")
        os.makedirs(base, exist_ok=True)
        self.dir = tempfile.mkdtemp(prefix="patch-series-", dir=base)
        self.addCleanup(shutil.rmtree, self.dir)
        for d in ("tv/tools", "client/pyrowave-decoder", MOONLIGHT):
            shutil.copytree(os.path.join(REPO, d), os.path.join(self.dir, d), ignore=shutil.ignore_patterns("__pycache__"))
        for f in (PROVENANCE, "tv/app/build.gradle"):
            os.makedirs(os.path.dirname(os.path.join(self.dir, f)), exist_ok=True)
            shutil.copy(os.path.join(REPO, f), os.path.join(self.dir, f))

    def path(self, pattern):
        [p] = glob.glob(os.path.join(self.dir, pattern))
        return p

    def edit(self, pattern, old, new):
        p = self.path(pattern)
        text = read(p)
        self.assertEqual(text.count(old), 1, old)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text.replace(old, new))

    def series(self, names):
        with open(os.path.join(self.dir, SERIES), "w", encoding="utf-8") as f:
            f.write("".join(n + "\n" for n in names))

    def check(self, *args, ok=False):
        r = subprocess.run(["bash", os.path.join(self.dir, "tv/tools/pyrowave/check-patch-series.sh"), *args,
                            "--log", os.path.join(self.dir, "log")], capture_output=True, text=True)
        out = r.stdout + r.stderr
        self.assertEqual((r.returncode, "PASS" in out), (0, True) if ok else (1, False), out)
        self.assertNotIn("no TV sources", out)
        self.assertNotIn("FETCH FAIL", out)
        return out

    def test_the_real_set_passes(self):
        for args in ((), ("--tv-only",), ("--fork-only",)):
            with self.subTest(args=args):
                self.check(*args, ok=True)

    def test_a_spoiled_context_line_fails(self):
        self.assertIn("0016 tv FAIL fork FAIL", self.check("--break", "0016"))

    # Each of these still applies to both trees with no fuzz

    def test_an_inverted_condition(self):
        self.edit(PATCHES + "/0018-*", "{ return pv_lost.load(", "{ return !pv_lost.load(")
        self.assertIn("0018 tv ok fork ok copy FAIL", self.check())
        self.assertIn("0018 tv ok copy FAIL", self.check("--tv-only"))

    def test_a_moved_line(self):
        check, ret = "+\tif (decoder->device->is_lost())\n", "+\t\treturn PYROWAVE_ERROR_DEVICE_LOST;\n"
        self.edit(PATCHES + "/0019-*", check + ret, ret + check)
        self.assertIn("0019 tv ok fork ok copy FAIL", self.check())

    def test_a_context_line_made_a_deletion(self):
        self.edit(PATCHES + "/0019-*", "@@ -535,6 +535,12 @@", "@@ -535,6 +535,11 @@")
        self.edit(PATCHES + "/0019-*", " \treturn file.size();\n", "-\treturn file.size();\n")
        self.assertIn("0019 tv ok fork ok copy FAIL", self.check())

    def test_the_client_only_patch_is_compared_too(self):
        self.edit("client/pyrowave-decoder/0021-*", "Subject: ", "Subject:  ")
        self.assertIn("0021 fork ok copy FAIL", self.check())

    def test_the_tree_the_client_is_built_from(self):
        # The vendored copy stays right; the applied change beside it doesn't
        self.edit(MOONLIGHT + "/0009-*", "\n+\tbool is_lost() const { return pv_lost", "\n+\tbool is_lost() const { return !pv_lost")
        out = self.check()
        self.assertNotIn("copy FAIL", out)
        self.assertIn("fork tree FAIL", out)

    def test_a_shared_patch_only_one_side_has(self):
        gone = self.path(PATCHES + "/0018-*")
        os.remove(gone)
        self.series(n for n in folder() if n not in (os.path.basename(gone), FAULT_HOOK))
        self.assertIn("the Moonlight patches add other patches", self.check())

    def test_the_series(self):
        self.assertIn(FAULT_HOOK, folder())
        every = [n for n in folder() if n != FAULT_HOOK]
        shared = every[len(OWN):]
        self.assertEqual(every[:len(OWN)], OWN)
        cases = {"early shared entry": [OWN[0], shared[1], *OWN[1:]], "swapped": [OWN[1], OWN[0], OWN[2]],
                 "one shared": [*OWN, shared[0]], "the fault hook": folder(), "the fault hook alone": [*OWN, FAULT_HOOK], "shared out of order": [*OWN, shared[3], *shared[:3], *shared[4:]]}
        cases.update({"without " + n: [x for x in every if x != n] for n in every})
        cases.update({"own without " + n: [x for x in OWN if x != n] for n in OWN})
        for name, names in cases.items():
            with self.subTest(name):
                self.series(names)
                self.assertIn("patches/series must list", self.check("--tv-only"))

    def test_a_patch_the_library_was_not_built_with(self):
        p = self.path(PATCHES + "/" + OWN[1])
        text = read(p)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write("A new first line\n" + text)
        self.assertIn("series FAIL", self.check("--tv-only"))
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        self.check("--tv-only", ok=True)
        # Gone from the folder and the list
        os.remove(self.path(PATCHES + "/" + OWN[2]))
        self.series(OWN[:2])
        self.assertIn("series FAIL", self.check("--tv-only"))


class Texts(unittest.TestCase):
    def numbers(self, first, last):
        return [n for n in folder() if first <= n[:4] <= last]

    def test_notice(self):
        text = " ".join(read(os.path.join(REPO, "tv/NOTICE")).split())
        series = [line for line in read(os.path.join(REPO, SERIES)).split() if line.endswith(".patch")]
        built = re.findall(r"Built from PyroWave \w+ with patches ([\d, andto]+) of "
                           r"tools/pyrowave/patches, the ones its series file lists: (.*?) Upstream PyroWave and Granite are MIT;", text)
        self.assertEqual([[n for r in re.findall(r"(\d{4}) to (\d{4})", b[0]) for n in self.numbers(*r)] for b in built], [series])
        # The upstream commits it credits are the ones the patches' names end in
        self.assertEqual(re.findall(r"\b[0-9a-f]{7}\b", built[0][1]), re.findall(r"-([0-9a-f]{7})\.patch", " ".join(series)))
        rest = re.findall(r"That folder also has patch (\d{4}), a test hook; this library isn't built with it\.", text)
        self.assertEqual([self.numbers(r, r) for r in rest], [[n for n in folder() if n not in series]])

    @unittest.skipUnless(os.path.isdir(os.path.join(REPO, "tools/win-probe")), "pwprobe is not in the public repository")
    def test_pwprobe_source_txt(self):
        build = read(os.path.join(REPO, "tools/win-probe/build.sh"))
        [loop] = re.findall(r"(?m)^  for p in (.*); do\n    patch ", build)
        applied = []
        for word in loop.split():
            var = re.fullmatch(r'"\$(\w+_patch)"', word)
            if var:
                [word] = re.findall(rf"(?m)^{var[1]}=\$repo/(\S+)$", build)
            applied.append(word.replace('"$here"', "tools/win-probe"))
        package = read(os.path.join(REPO, "tools/win-probe/package.sh"))
        [named] = re.findall(r"plus Pyrovision's\s+patches: ([^;]*);", package)
        self.assertEqual(re.split(r",\s+|\s+and\s+", named), applied)
        for pattern in applied:
            self.assertTrue(glob.glob(os.path.join(REPO, pattern)), pattern)


@unittest.skipUnless(os.path.isfile(os.path.join(REPO, WORKFLOW)), "the workflow is not in the public repository")
class Workflow(unittest.TestCase):
    def test_every_file_the_job_reads_starts_it(self):
        sys.path.insert(0, os.path.join(REPO, "tools", "dev"))
        self.addCleanup(sys.path.pop, 0)
        from pvsweep_bot import workflow_filter
        spec = importlib.util.spec_from_file_location("changed_paths", os.path.join(REPO, "scripts/ci/changed-paths.py"))
        cp = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cp)
        text = read(os.path.join(REPO, WORKFLOW))
        push, pr = (workflow_filter(text, e)["paths"] for e in ("push", "pull_request"))
        self.assertEqual(push, pr)
        files = [SERIES, PROVENANCE, WORKFLOW, "tv/NOTICE", "tv/tools/build-pyrowave.sh", "tv/tools/pyrowave/check-patch-series.sh",
                 "client/pyrowave-decoder/embedded.py", "client/pyrowave-decoder/make-moonlight-patch.sh",
                 "tools/win-probe/build.sh", "tools/win-probe/package.sh"]
        for d in (PATCHES, "client/pyrowave-decoder", MOONLIGHT, "tools/win-probe/patches", "tools/win-probe/patches/post-0015"):
            found = glob.glob(os.path.join(REPO, d, "*.patch"))
            self.assertTrue(found, d)
            files += [os.path.relpath(f, REPO) for f in found]
        for f in files:
            self.assertTrue(cp.path_in(f, push), f)
        # Not the Android builds' or the client's other files
        for f in ("tv/app/build.gradle", "client/pyrowave-decoder/README.md", "tools/win-probe/README.md"):
            self.assertFalse(cp.path_in(f, push), f)


if __name__ == "__main__":
    unittest.main()
