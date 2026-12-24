#!/usr/bin/env python3
"""The patch series (tools/pyrowave/patches/series) and how build-pyrowave.sh uses it: only the
listed patches, in the listed order (a --host build adds the fault hook), and no build from a bad series. Also PYROWAVE_EXTRA_CFLAGS.
The script runs as a copy with fixture pins and stand-ins for cmake, the NDK and pyrowave_bank.py.
No network, no compiler.
Run: python3 -I tv/tools/pyrowave/test_series.py (tv/tools/test-pyrowave-native.sh does)."""
import hashlib
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

here = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True


def load(name):
    spec = importlib.util.spec_from_file_location(name, os.path.join(here, name + ".py"))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


SB, FC = load("source_bundle"), load("test_fetch_cache")

# Stand-ins: the script runs to its end without a compiler. The compile command has CMake's order:
# the flags the script gives, then Release's own.
CMAKE = """#!/bin/sh
case $1 in
  --version) echo cmake version 0; exit ;;
  --build) : > "$2/libpyrowave-shared.so"; exit ;;
esac
printf '%s\\n' "$@" > "$4/cmake-args"
for a; do case $a in -DCMAKE_CXX_FLAGS=*) flags=${a#*=} ;; esac; done
echo "[{\\"file\\": \\"/pyrowave_c.cpp\\", \\"command\\": \\"c++ $flags -O3 -DNDEBUG -c\\"}]" > "$4/compile_commands.json"
: > "$4/CMakeCache.txt"
"""
STRIP = """#!/bin/sh
while [ "$1" != -o ]; do shift; done
cp "$3" "$2"
"""
NDK = "1.2.3"


def write(path, text, mode=0o644):
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, mode)


HOOK = "0020-pyrovision-granite-test-fault-hook.patch"


def idwt_patch(old, new, context="b"):
    return f"--- a/shaders/idwt.frag\n+++ b/shaders/idwt.frag\n@@ -1,2 +1,2 @@\n-{old}\n+{new}\n {context}\n"


class Scratch(unittest.TestCase):
    def setUp(self):
        base = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
        if base == "/tmp" or base.startswith("/tmp/"):
            base = os.path.join(os.path.expanduser("~"), ".cache", "pyrovision-tests")
        os.makedirs(base, exist_ok=True)
        self.dir = tempfile.mkdtemp(prefix="pyrowave-series-", dir=base)
        self.addCleanup(shutil.rmtree, self.dir)


class ReadSeries(Scratch):
    def setUp(self):
        super().setUp()
        for n in ("0001-a.patch", "0002-b.patch", "0015-c.patch"):
            write(os.path.join(self.dir, n), "patch\n")

    def series(self, text):
        write(os.path.join(self.dir, "series"), text)
        return SB.read_series(self.dir)

    def test_listed_patches_in_order(self):
        self.assertEqual(self.series("# c\n0001-a.patch\n\n0002-b.patch\n"), ["0001-a.patch", "0002-b.patch"])
        self.assertEqual(self.series("0015-c.patch\n0001-a.patch"), ["0015-c.patch", "0001-a.patch"])
        self.assertEqual(self.series("  # c\n 0001-a.patch \r\n\t\n"), ["0001-a.patch"])

    def test_bad_series_is_refused(self):
        write(os.path.join(self.dir, "0016-empty.patch"), "")
        for text, message in (("0009-x.patch\n", "0009-x.patch"), ("0001-a.patch\n0001-a.patch\n", "twice"),
                              ("./0001-a.patch\n", "./0001-a.patch"),
                              ("0016-empty.patch\n", "0016-empty.patch is empty"), ("# none\n", "no patch")):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, re.escape(message)):
                self.series(text)

    def test_the_real_series_is_what_the_prebuilt_was_built_from(self):
        prov = os.path.join(here, "..", "..", "app", "src", "main", "jni", "pyrowave-renderer", "prebuilt", "PROVENANCE")
        with open(prov) as f:
            text = f.read()
        self.assertEqual(SB.read_series(os.path.join(here, "patches")), re.findall(r"(?m)^patch (\S+) ", text))
        # The release job refuses other compile lines (an NDK or CMake change can move the flags)
        compiles = re.findall(r"(?m)^compile .*$", text)
        self.assertEqual([bool(SB.PLAIN_FLAGS_RE.search(c)) for c in compiles], [True, True])


class BuildScript(Scratch):
    def setUp(self):
        super().setUp()
        up = os.path.join(self.dir, "up")
        os.makedirs(up)
        volk = FC.make_repo(up, "volk", {"volk.h": "volk\n"})[-1]
        vh = FC.make_repo(up, "vulkan-headers", {"include/vulkan/vulkan_core.h": "vk\n"})[-1]
        granite = FC.make_repo(up, "granite", {"CMakeLists.txt": "granite\n"},
                               {"third_party/volk": volk, "third_party/khronos/vulkan-headers": vh})[-1]
        pw = FC.make_repo(up, "pyrowave", {"checkout_granite.sh": f"GRANITE_COMMIT={granite}\n",
                                           "shaders/idwt.frag": "v@N\nb\n", "shaders/wavelet_dequant.comp": "w\n",
                                           "shaders/slangmosh.hpp": "bank\n", "pyrowave.h": "h\n"}, history=3)
        pins = {"PYROWAVE_COMMIT": pw[0], "PYROWAVE_IDWT_FIX_COMMIT": pw[2], "PYROWAVE_DEQUANT_FIX_COMMIT": pw[2],
                "GRANITE_COMMIT": granite, "PYROWAVE_NAMED_GRANITE_COMMIT": granite, "VOLK_COMMIT": volk,
                "VULKAN_HEADERS_COMMIT": vh, "PYROWAVE_URL": f"file://{up}/pyrowave.git",
                "GRANITE_URL": f"file://{up}/granite.git", "VOLK_URL": f"file://{up}/volk.git",
                "VULKAN_HEADERS_URL": f"file://{up}/vulkan-headers.git",
                "SPLICED_SLANGMOSH_SHA256": hashlib.sha256(b"bank\n").hexdigest()}
        with open(FC.SCRIPT) as f:
            text = f.read()
        for k, v in pins.items():
            text, n = re.subn(rf"(?m)^{k}=.*$", lambda _: f"{k}={v}", text)
            self.assertEqual(n, 1, k)
        tools = os.path.join(self.dir, "tv", "tools")
        self.patches = os.path.join(tools, "pyrowave", "patches")
        os.makedirs(self.patches)
        self.script = os.path.join(tools, "build-pyrowave.sh")
        write(self.script, text)
        for n in ("source_bundle.py", "verify_tree.py"):
            shutil.copy(os.path.join(here, n), os.path.join(tools, "pyrowave"))
        write(os.path.join(tools, "pyrowave", "pyrowave_bank.py"), "")
        os.makedirs(os.path.join(self.dir, "tv", "app"))
        write(os.path.join(self.dir, "tv", "app", "build.gradle"), f'    ndkVersion "{NDK}"\n')
        self.ndk = os.path.join(self.dir, "ndk")
        ndk_bin = os.path.join(self.ndk, "toolchains", "llvm", "prebuilt", "linux-x86_64", "bin")
        os.makedirs(ndk_bin)
        write(os.path.join(self.ndk, "source.properties"), f"Pkg.Revision = {NDK}\n")
        os.makedirs(os.path.join(self.dir, "bin"))
        for path, text in ((os.path.join(self.dir, "bin", "cmake"), CMAKE), (os.path.join(ndk_bin, "llvm-strip"), STRIP),
                           (os.path.join(ndk_bin, "clang"), "#!/bin/sh\necho clang\n"),
                           (os.path.join(ndk_bin, "llvm-readelf"), "#!/bin/sh\n")):
            write(path, text, 0o755)
        self.out = os.path.join(self.dir, "out")
        write(os.path.join(self.patches, HOOK), "--- /dev/null\n+++ b/hook\n@@ -0,0 +1 @@\n+hook\n")

    def run_script(self, *extra, ok=True, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "PYROWAVE_", "ANDROID_"))}
        e.update(PATH=os.path.join(self.dir, "bin") + os.pathsep + os.environ["PATH"], PV_SCRATCH=self.dir,
                 TMPDIR=self.dir, PYROWAVE_CMAKE_GENERATOR="Ninja", ANDROID_NDK_ROOT=self.ndk, **env)
        r = subprocess.run(["bash", self.script, *extra, "--out", self.out], env=e, capture_output=True, text=True)
        self.assertEqual(r.returncode == 0, ok, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def provenance(self, key):
        with open(os.path.join(self.out, "PROVENANCE")) as f:
            return re.findall(rf"(?m)^{key} (.*)$", f.read())

    def test_applies_the_series_and_nothing_else(self):
        # The order in the file, not the names', and 0015 would not apply
        texts = {"0002-b.patch": idwt_patch("v0", "v1"), "0001-a.patch": idwt_patch("v1", "v2"),
                 "0015-c.patch": idwt_patch("other", "v3")}
        for n, text in texts.items():
            write(os.path.join(self.patches, n), text)
        with open(os.path.join(self.patches, HOOK)) as f:
            texts[HOOK] = f.read()
        write(os.path.join(self.patches, "series"), "# c\n0002-b.patch\n\n0001-a.patch\n")
        for target, applied in ((["--abi", "x86_64"], ["0002-b.patch", "0001-a.patch"]),
                                (["--host"], ["0002-b.patch", "0001-a.patch", HOOK])):
            with self.subTest(target=target):
                out = self.run_script(*target)
                self.assertEqual(re.findall(r"(?m)^== patch (.*)$", out), applied, out)
                self.assertIn(f"source_bundle: warning: not in series, so not applied: 0015-c.patch, {HOOK}\n", out)
                with open(os.path.join(self.out, "src", "pyrowave", "shaders", "idwt.frag")) as f:
                    self.assertEqual(f.read(), "v2\nb\n", out)
                self.assertEqual(os.path.exists(os.path.join(self.out, "src", "pyrowave", "hook")), HOOK in applied)
                self.assertEqual(self.provenance("patch"), [f"{n} {hashlib.sha256(texts[n].encode()).hexdigest()}"
                                                            for n in applied])
                self.assertEqual(self.provenance("extra_cflags"), [])

    def test_a_patch_needs_its_exact_context(self):
        write(os.path.join(self.patches, "0001-a.patch"), idwt_patch("v0", "v2", context="other"))
        write(os.path.join(self.patches, "series"), "0001-a.patch\n")
        self.assertIn("FAILED", self.run_script("--host", ok=False))

    def test_a_bad_series_stops_the_build(self):
        write(os.path.join(self.patches, "0001-a.patch"), idwt_patch("v0", "v2"))
        for text in ("0001-a.patch\n0009-x.patch\n", "# none\n", None):
            with self.subTest(series=text):
                series = os.path.join(self.patches, "series")
                if text is None:
                    os.remove(series)
                else:
                    write(series, text)
                out = self.run_script("--host", ok=False)
                self.assertIn("build-pyrowave.sh: no usable patch series", out)
                self.assertNotIn("== patch ", out)

    def test_extra_cflags(self):
        o, flags = self.out, "-DPV_FLAG_PROBE=1 -g"
        for abis, target in ((["host"], ["--host"]), (["arm64-v8a", "x86_64"], [])):
            for env, extra in (({}, ""), ({"PYROWAVE_EXTRA_CFLAGS": ""}, ""), ({"PYROWAVE_EXTRA_CFLAGS": flags}, " " + flags)):
                with self.subTest(abis=abis, env=env):
                    self.run_script("--upstream", *target, **env)
                    self.assertEqual(self.provenance("extra_cflags"), [flags] if extra else [])
                    for abi in abis:
                        with open(os.path.join(o, "build-" + abi, "cmake-args")) as f:
                            got = {k: v for k, _, v in (a.partition("=") for a in f.read().splitlines())}
                        want = (f"-ffile-prefix-map={o}/src=/pyrowave/src -ffile-prefix-map={o}/build-{abi}=/pyrowave/build"
                                + ("" if target else f" -ffile-prefix-map={self.ndk}=/ndk") + extra)
                        self.assertEqual((got["-DCMAKE_C_FLAGS"], got["-DCMAKE_CXX_FLAGS"]), (want, want), abi)

    def test_check_refuses_extra_cflags(self):
        out = self.run_script("--upstream", "--check", self.dir, ok=False, PYROWAVE_EXTRA_CFLAGS="-g")
        self.assertIn("build-pyrowave.sh: --check does not go with PYROWAVE_EXTRA_CFLAGS", out)
        self.assertFalse(os.path.exists(self.out), out)


if __name__ == "__main__":
    unittest.main()
