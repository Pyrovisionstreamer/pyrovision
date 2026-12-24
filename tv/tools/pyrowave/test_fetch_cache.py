#!/usr/bin/env python3
"""build-pyrowave.sh's source cache, without network or GPU: fixture repositories stand in for
the upstreams (PYROWAVE_TEST_UPSTREAM, --fetch-only). Cold cache, warm cache (--offline), the
cache through a tar round trip (as actions/cache stores it), and damaged caches, which must be
fetched again (or fail clearly with --offline), never break the build on their own. The Granite
pin split: the built Granite (GRANITE_COMMIT) is newer than the one PyroWave's checkout_granite.sh
names (PYROWAVE_NAMED_GRANITE_COMMIT), which is checked exactly. The source bundle
(--source-bundle, --check-source-bundle, --from-bundle; tools/pyrowave/source_bundle.py): its
contents, byte-reproducible, checked, refused when tampered with or made for other pins, and
enough to fill an empty cache and extract with --offline.
Run: python3 -I tv/tools/pyrowave/test_fetch_cache.py (tv/tools/test-pyrowave-native.sh does)."""
import copy
import glob
import hashlib
import importlib.util
import io
import os
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import unittest

here = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(here), "build-pyrowave.sh")
sys.dont_write_bytecode = True
_spec = importlib.util.spec_from_file_location("source_bundle", os.path.join(here, "source_bundle.py"))
SB = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(SB)

GIT_ENV = {"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_AUTHOR_NAME": "t",
           "GIT_AUTHOR_EMAIL": "t@example.invalid", "GIT_COMMITTER_NAME": "t",
           "GIT_COMMITTER_EMAIL": "t@example.invalid", "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
           "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"}


def git(cwd, *args, inp=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_ENV)
    r = subprocess.run(["git", "-c", "init.defaultBranch=main", *args], cwd=cwd, env=env, input=inp,
                       capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError(f"git {args}: {r.stderr}")
    return r.stdout.strip()


def make_repo(root, name, files, gitlinks=None, history=1):
    """A bare fixture repository; returns its commit ids, oldest first (history commits)."""
    work = os.path.join(root, "work-" + name)
    os.makedirs(work)
    git(work, "init", "-q")
    ids = []
    for i in range(history):
        for path, text in files.items():
            full = os.path.join(work, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w") as f:
                f.write(text.replace("@N", str(i)))
        git(work, "add", "-A")
        for path, sha in (gitlinks or {}).items():
            git(work, "update-index", "--add", "--cacheinfo", f"160000,{sha},{path}")
        git(work, "commit", "-q", "-m", f"{name} {i}")
        ids.append(git(work, "rev-parse", "HEAD"))
    git(root, "clone", "-q", "--bare", work, os.path.join(root, name + ".git"))
    shutil.rmtree(work)
    return ids


def write_pins(up, pins):
    with open(os.path.join(up, "pins.env"), "w") as f:
        f.write("".join(f"{k}={v}\n" for k, v in pins.items()))


class FetchCache(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        base = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
        if base == "/tmp" or base.startswith("/tmp/"):
            base = os.path.join(os.path.expanduser("~"), ".cache", "pyrovision-tests")
        os.makedirs(base, exist_ok=True)
        cls.root = tempfile.mkdtemp(prefix="pyrowave-fetch-", dir=base)
        up = cls.up = os.path.join(cls.root, "upstream")
        os.makedirs(up)
        volk = make_repo(up, "volk", {"volk.h": "volk\n"})[-1]
        vh = make_repo(up, "vulkan-headers", {"include/vulkan/vulkan_core.h": "vk\n"})[-1]
        granites = cls.granites = make_repo(up, "granite", {"CMakeLists.txt": "granite @N\n", "run.sh": "#!/bin/sh\n"},
                                            {"third_party/volk": volk, "third_party/khronos/vulkan-headers": vh},
                                            history=2)
        pw = cls.pw = make_repo(up, "pyrowave", {"checkout_granite.sh": f"GRANITE_COMMIT={granites[0]}\n",
                                                 "shaders/idwt.frag": "v@N\n"}, history=5)
        cls.pins = {"PYROWAVE_COMMIT": pw[0], "PYROWAVE_IDWT_FIX_COMMIT": pw[2],
                    "PYROWAVE_DEQUANT_FIX_COMMIT": pw[4], "GRANITE_COMMIT": granites[1],
                    "PYROWAVE_NAMED_GRANITE_COMMIT": granites[0], "VOLK_COMMIT": volk,
                    "VULKAN_HEADERS_COMMIT": vh}
        write_pins(up, cls.pins)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.root)

    def setUp(self):
        self.dir = tempfile.mkdtemp(dir=self.root)
        self.sources = os.path.join(self.dir, "sources")

    def run_script(self, *extra, sources=None, up=None, plain=False, tmp=None):
        """The script in test mode; with --fetch-only --sources --out, or only extra when plain."""
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update({"PYROWAVE_TEST_UPSTREAM": up or self.up, "PV_SCRATCH": self.dir, "TMPDIR": tmp or self.dir})
        base = [] if plain else ["--fetch-only", "--sources", sources or self.sources, "--out", os.path.join(self.dir, "out")]
        r = subprocess.run(["bash", SCRIPT, *base, *extra], env=env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def assertOk(self, res):
        self.assertEqual(res[0], 0, res[1])
        self.assertIn("fetch-only: every source fetched, checked and extracted", res[1])
        self.assertTrue(os.path.isfile(os.path.join(self.dir, "out", "src", "pyrowave", "Granite", "third_party",
                                                    "volk", "volk.h")))

    def cold(self):
        res = self.run_script()
        self.assertOk(res)
        self.assertIn("fetch pyrowave", res[1])
        return res

    def test_cold_then_warm(self):
        self.cold()
        res = self.run_script("--offline")
        self.assertOk(res)
        self.assertNotIn("== fetch ", res[1])

    def test_tar_round_trip(self):
        self.cold()
        archive = os.path.join(self.dir, "cache.tar")
        with tarfile.open(archive, "w", format=tarfile.PAX_FORMAT) as t:
            t.add(self.sources, arcname="sources")
        restored = os.path.join(self.dir, "restored")
        with tarfile.open(archive) as t:
            t.extractall(restored, filter="tar")
        res = self.run_script("--offline", sources=os.path.join(restored, "sources"))
        self.assertOk(res)
        self.assertNotIn("== fetch ", res[1])

    def damage(self, name, how):
        """Damage one object of the cache's <name>.git: 'garbage' rewrites a file in objects/,
        'remove' deletes one."""
        objs = os.path.join(self.sources, name + ".git", "objects")
        files = sorted(os.path.join(d, f) for d, _, fs in os.walk(objs) for f in fs
                       if "/info" not in d and not f.endswith((".idx", ".keep", ".rev")))
        self.assertTrue(files)
        victim = files[len(files) // 2]
        os.chmod(victim, 0o644)
        if how == "remove":
            os.remove(victim)
        else:
            with open(victim, "r+b") as f:
                f.seek(max(0, os.path.getsize(victim) // 2))
                f.write(b"\xff" * 16)

    def test_damaged_cache_is_fetched_again(self):
        for name, how in (("pyrowave", "garbage"), ("granite", "remove")):
            with self.subTest(name=name, how=how):
                self.setUp()
                self.cold()
                self.damage(name, how)
                res = self.run_script()
                self.assertOk(res)
                self.assertIn(f"{name}: the cached source is unusable", res[1])

    def test_damaged_cache_offline_fails_clearly(self):
        self.cold()
        self.damage("pyrowave", "remove")
        code, out = self.run_script("--offline")
        self.assertEqual(code, 1, out)
        self.assertIn("unusable (above) and --offline was given", out)

    def other_upstream(self, pins=None, checkout_granite=None):
        """A copy of the fixture upstreams with other pins, or a PyroWave whose checkout_granite.sh
        is the given text (its commit ids then differ, so the PyroWave pins follow)."""
        up = os.path.join(self.dir, "upstream")
        shutil.copytree(self.up, up)
        p = dict(self.pins, **(pins or {}))
        if checkout_granite is not None:
            shutil.rmtree(os.path.join(up, "pyrowave.git"))
            pw = make_repo(up, "pyrowave", {"checkout_granite.sh": checkout_granite, "shaders/idwt.frag": "v@N\n"},
                           history=5)
            p.update(PYROWAVE_COMMIT=pw[0], PYROWAVE_IDWT_FIX_COMMIT=pw[2], PYROWAVE_DEQUANT_FIX_COMMIT=pw[4])
        write_pins(up, p)
        return up

    def test_built_granite_newer_than_named(self):
        self.assertNotEqual(self.pins["GRANITE_COMMIT"], self.pins["PYROWAVE_NAMED_GRANITE_COMMIT"])
        self.assertOk(self.run_script())
        with open(os.path.join(self.dir, "out", "src", "pyrowave", "Granite", "CMakeLists.txt")) as f:
            self.assertEqual(f.read(), "granite 1\n")

    def test_wrong_named_granite_fails(self):
        up = self.other_upstream(pins={"PYROWAVE_NAMED_GRANITE_COMMIT": self.granites[1]})
        code, out = self.run_script(up=up)
        self.assertEqual(code, 1, out)
        self.assertIn(f"checkout_granite.sh says 'GRANITE_COMMIT={self.granites[0]}', expected "
                      f"PYROWAVE_NAMED_GRANITE_COMMIT={self.granites[1]}", out)
        self.assertFalse(os.path.exists(os.path.join(self.dir, "out", "checkout_granite.sh")))

    def test_checkout_granite_without_commit_line_fails(self):
        up = self.other_upstream(checkout_granite="#!/bin/sh\ngit clone granite\n")
        code, out = self.run_script(up=up)
        self.assertEqual(code, 1, out)
        self.assertIn("checkout_granite.sh says 'no GRANITE_COMMIT line', expected "
                      f"PYROWAVE_NAMED_GRANITE_COMMIT={self.granites[0]}", out)
        self.assertFalse(os.path.exists(os.path.join(self.dir, "out", "checkout_granite.sh")))

    def make_bundle(self, where, sources=None):
        res = self.run_script("--source-bundle", where, "--sources", sources or self.sources,
                              "--out", os.path.join(self.dir, "out"), plain=True)
        self.assertEqual(res[0], 0, res[1])
        found = glob.glob(os.path.join(where, "pyrovision-tv-pyrowave-*-source.tar.zst"))
        self.assertEqual(len(found), 1, res[1])
        return found[0], res[1]

    def check_bundle(self, bundle, up=None, strict=False):
        return self.run_script("--check-source-bundle", bundle, *(["--strict-bytes"] if strict else []), up=up,
                               plain=True)

    @staticmethod
    def sha(path):
        with open(path, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()

    def unpack(self, bundle):
        dest = tempfile.mkdtemp(dir=self.dir)
        raw = subprocess.run(["zstd", "-d", "-q", "--long=27", "-c", bundle], capture_output=True, check=True).stdout
        with tarfile.open(fileobj=io.BytesIO(raw)) as t:
            t.extractall(dest, filter="data")
        (top,) = os.listdir(dest)
        return dest, top

    def repack(self, dest, top, path):
        SB.deterministic_tar(dest, top, path)
        return path

    def test_bundle_contents_reproducible_and_checked(self):
        first, log = self.make_bundle(os.path.join(self.dir, "b1"))
        self.assertIn("PASS: ", log)
        self.assertIn("test mode: the checked-in libraries are not checked", log)
        second, _ = self.make_bundle(os.path.join(self.dir, "b2"))
        self.assertEqual(self.sha(first), self.sha(second))
        dest, top = self.unpack(first)
        root = os.path.join(dest, top)
        self.assertEqual(sorted(os.listdir(root)),
                         ["SOURCES.txt", "granite", "manifest", "pyrowave", "pyrowave-dequant-fix",
                          "pyrowave-dequant-fix-parent", "pyrowave-idwt-fix", "pyrowave-idwt-fix-parent",
                          "volk", "vulkan-headers"])
        with open(os.path.join(root, "SOURCES.txt")) as f:
            sources = f.read()
        for key, value in self.pins.items():
            self.assertIn(f"  {key}={value}\n", sources)
        self.assertIn(f"the parent of pyrowave-idwt-fix/ ({self.pw[2][:7]})", sources)
        self.assertIn(f"pyrowave-idwt-fix-parent/  file://{self.up}/pyrowave.git  {self.pw[1]}", sources)
        with open(os.path.join(root, "granite", "CMakeLists.txt")) as f:
            self.assertEqual(f.read(), "granite 1\n")
        self.assertEqual(os.listdir(os.path.join(root, "granite", "third_party", "volk")), [])
        with open(os.path.join(dest, "..", "b1", "SOURCES-tv-pyrowave.txt")) as f:
            self.assertEqual(f.read(), sources)
        res = self.check_bundle(first)
        self.assertEqual(res[0], 0, res[1])
        self.assertIn("PASS: ", res[1])

    def test_bundle_tampering_is_refused(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))

        def change_byte(root):
            p = os.path.join(root, "pyrowave", "shaders", "idwt.frag")
            with open(p, "a") as f:
                f.write("x")

        def extra_in_tree(root):
            with open(os.path.join(root, "volk", "extra.h"), "w") as f:
                f.write("x\n")

        def extra_on_top(root):
            with open(os.path.join(root, "notes.txt"), "w") as f:
                f.write("x\n")

        def edit_sources(root):
            with open(os.path.join(root, "SOURCES.txt"), "a") as f:
                f.write("more\n")

        cases = ((change_byte, "pyrowave/: the files make tree"), (extra_in_tree, "volk/: the files make tree"),
                 (extra_on_top, "unexpected files in the bundle: notes.txt"),
                 (edit_sources, "SOURCES.txt is not the one these pins and files give"))
        for how, message in cases:
            with self.subTest(how=how.__name__):
                dest, top = self.unpack(bundle)
                how(os.path.join(dest, top))
                bad = self.repack(dest, top, os.path.join(self.dir, f"bad-{how.__name__}.tar.zst"))
                code, out = self.check_bundle(bad)
                self.assertEqual(code, 1, out)
                self.assertIn(message, out)

    def test_bundle_for_other_pins_is_refused(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        up = self.other_upstream(pins={"GRANITE_COMMIT": self.granites[0]})
        code, out = self.check_bundle(bundle, up=up)
        self.assertEqual(code, 1, out)
        self.assertIn(f"granite/ is granite {self.granites[1]}, the pin is granite {self.granites[0]}", out)

    def test_from_bundle_fills_an_empty_cache(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        empty = os.path.join(self.dir, "empty-sources")
        res = self.run_script("--from-bundle", bundle, sources=empty)
        self.assertOk(res)
        self.assertNotIn("== fetch ", res[1])
        self.assertIn("the bundle's objects are in the source cache", res[1])
        with open(os.path.join(self.dir, "out", "src", "pyrowave", "Granite", "CMakeLists.txt")) as f:
            self.assertEqual(f.read(), "granite 1\n")

    def test_prebuilt_must_be_recorded_from_the_pins(self):
        d = tempfile.mkdtemp(dir=self.dir)
        pre, patches = os.path.join(d, "prebuilt"), os.path.join(d, "patches")
        os.makedirs(os.path.join(pre, "arm64-v8a"))
        os.makedirs(patches)
        with open(os.path.join(pre, "arm64-v8a", "libpyrowave-shared.so"), "wb") as f:
            f.write(b"\x7fELF lib")
        with open(os.path.join(patches, "0001-a.patch"), "w") as f:
            f.write("patch\n")
        with open(os.path.join(patches, "series"), "w") as f:
            f.write("# applied\n0001-a.patch\n")
        url = "https://example.invalid/"
        pins = {"PYROWAVE_COMMIT": "1" * 40, "PYROWAVE_IDWT_FIX_COMMIT": "2" * 40,
                "PYROWAVE_DEQUANT_FIX_COMMIT": "3" * 40, "GRANITE_COMMIT": "4" * 40, "VOLK_COMMIT": "5" * 40,
                "VULKAN_HEADERS_COMMIT": "6" * 40, "SPLICED_SLANGMOSH_SHA256": "7" * 64}
        with open(os.path.join(d, "pins"), "w") as f:
            f.write("".join(f"{k}={v}\n" for k, v in pins.items()))
        with open(os.path.join(d, "entries"), "w") as f:
            for folder, key in (("pyrowave", "PYROWAVE_COMMIT"), ("pyrowave-idwt-fix", "PYROWAVE_IDWT_FIX_COMMIT"),
                                ("pyrowave-dequant-fix", "PYROWAVE_DEQUANT_FIX_COMMIT"), ("granite", "GRANITE_COMMIT"),
                                ("volk", "VOLK_COMMIT"), ("vulkan-headers", "VULKAN_HEADERS_COMMIT")):
                f.write(f"{folder} {folder.split('-')[0]} {pins[key]} {url}{folder}\n")

        def provenance(**change):
            lines = ["# libpyrowave-shared.so"]
            for name, key in SB.PROVENANCE_SOURCES:
                folder = {"pyrowave-shaders-idwt_fs": "pyrowave-idwt-fix",
                          "pyrowave-shaders-wavelet_dequant": "pyrowave-dequant-fix"}.get(name, name)
                lines.append(f"{name} {url}{folder} {change.get(name, pins[key])}")
            lines.append(f"patch 0001-a.patch {change.get('patch', hashlib.sha256(b'patch' + bytes([10])).hexdigest())}")
            lines.append(f"slangmosh.hpp {pins['SPLICED_SLANGMOSH_SHA256']}")
            lines += change.get("top", [])
            lines += ["[arm64-v8a]", f"compile c++ -ffile-prefix-map=<ndk>=/ndk{change.get('flags', '')} -O3 -DNDEBUG -c",
                      f"sha256={change.get('so', self.sha(os.path.join(pre, 'arm64-v8a', 'libpyrowave-shared.so')))}"]
            with open(os.path.join(pre, "PROVENANCE"), "w") as f:
                f.write("\n".join(lines) + "\n")

        def run():
            return subprocess.run([sys.executable, "-I", "-B", os.path.join(here, "source_bundle.py"), "prebuilt",
                                   "--prebuilt", pre, "--patches", patches, "--entries", os.path.join(d, "entries"),
                                   "--pins", os.path.join(d, "pins")], capture_output=True, text=True)
        provenance()
        r = run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with self.subTest("a patch that is not in the series"):
            with open(os.path.join(patches, "0015-c.patch"), "w") as f:
                f.write("patch c\n")
            r = run()
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("warning: not in series, so not applied: 0015-c.patch", r.stderr)
        for change, message in ((dict(granite="8" * 40), "PROVENANCE granite"), (dict(patch="0" * 64), "patches"),
                                (dict(so="0" * 64), "arm64-v8a/libpyrowave-shared.so has sha256"),
                                (dict(top=["extra_cflags -g"]), "extra compiler flags: -g"),
                                (dict(flags=" -DPV_FLAG_PROBE=1"), "arm64-v8a's compile line")):
            with self.subTest(change=change):
                provenance(**change)
                r = run()
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn(message, r.stderr)
        c = hashlib.sha256(b"patch c\n").hexdigest()
        for series, listed, code in (("0001-a.patch\n0015-c.patch\n", [f"patch 0015-c.patch {c}"], 0),
                                     ("0015-c.patch\n0001-a.patch\n", [f"patch 0015-c.patch {c}"], 1),
                                     ("0001-a.patch\n0015-c.patch\n", [], 1),
                                     ("0001-a.patch\n", [f"patch 0015-c.patch {c}"], 1)):
            with self.subTest(series=series, listed=listed):
                with open(os.path.join(patches, "series"), "w") as f:
                    f.write(series)
                provenance(top=listed)
                r = run()
                self.assertEqual(r.returncode, code, r.stdout + r.stderr)
                self.assertIn("PROVENANCE's patches" if code else "OK: ", r.stdout + r.stderr)

    def members(self, bundle):
        raw = subprocess.run(["zstd", "-d", "-q", "--long=27", "-c", bundle], capture_output=True, check=True).stdout
        with tarfile.open(fileobj=io.BytesIO(raw)) as t:
            return [(m, t.extractfile(m).read() if m.isfile() else None) for m in t.getmembers()]

    def pack(self, path, members, after_tar=b"", after_frame=b"", before_frame=b"", fmt=tarfile.GNU_FORMAT):
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w", format=fmt) as t:
            for m, d in members:
                m = copy.copy(m)
                if d is not None:
                    m.size = len(d)
                    t.addfile(m, io.BytesIO(d))
                else:
                    t.addfile(m)
        z = subprocess.run(["zstd", "-q", "-3", "-c"], input=buf.getvalue() + after_tar, capture_output=True,
                           check=True).stdout
        with open(path, "wb") as f:
            f.write(before_frame + z + after_frame)
        return path

    TOKEN = b"zzqq-hidden-token"

    def test_hidden_bytes_are_refused(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        ms = self.members(bundle)
        top = ms[0][0].name
        i = next(k for k, (m, _) in enumerate(ms) if m.name == top + "/SOURCES.txt")
        j = next(k for k, (m, _) in enumerate(ms) if m.name == top + "/manifest/trees.txt")
        extra = tarfile.TarInfo(top + "/notes.txt")
        second_tar = io.BytesIO()
        with tarfile.open(fileobj=second_tar, mode="w", format=tarfile.GNU_FORMAT) as t:
            extra.size = len(self.TOKEN)
            t.addfile(extra, io.BytesIO(self.TOKEN))
        skippable = (0x184D2A50).to_bytes(4, "little") + len(self.TOKEN).to_bytes(4, "little") + self.TOKEN
        trees, sources = ms[j][1], ms[i][1]
        cases = {
            "SOURCES.txt twice, the first hiding a token": (
                dict(members=ms[:i] + [(ms[i][0], b"secret " + self.TOKEN + b"\n")] + ms[i:]), "is in the archive twice"),
            "bytes after the tar's end": (dict(members=ms, after_tar=b"secret " + self.TOKEN), "the tar's end at byte"),
            "a second tar appended": (dict(members=ms, after_tar=second_tar.getvalue()), "the tar's end at byte"),
            "a skippable zstd frame after the frame": (dict(members=ms, after_frame=skippable), "after the zstd frame"),
            "a skippable zstd frame first": (dict(members=ms, before_frame=skippable), "a zstd skippable frame"),
            "a comment line in trees.txt": (
                dict(members=ms[:j] + [(ms[j][0], trees + b"# " + self.TOKEN + b"\n")] + ms[j + 1:]),
                "manifest/trees.txt is not the one"),
            "a duplicate tree line in trees.txt": (
                dict(members=ms[:j] + [(ms[j][0], trees.replace(b"tree pyrowave ", b"tree pyrowave x " + self.TOKEN
                                                                + b" 0\ntree pyrowave ", 1))] + ms[j + 1:]),
                "manifest/trees.txt is not the one"),
            "a member's metadata other than the canonical (owner)": (
                dict(members=[(self.owned(m), d) for m, d in ms]), "fields that are not empty"),
        }
        self.assertEqual(sources, sources)
        for what, (how, message) in cases.items():
            with self.subTest(what):
                bad = self.pack(os.path.join(self.dir, "bad.tar.zst"), **how)
                code, out = self.check_bundle(bad)
                self.assertEqual(code, 1, out)
                self.assertIn(message, out)
                self.assertNotIn("Traceback", out)
        code, out = self.check_bundle(self.pack(os.path.join(self.dir, "recompressed.tar.zst"), ms))
        self.assertEqual(code, 0, out)

    @staticmethod
    def owned(m):
        m = copy.copy(m)
        if m.isfile():
            m.uname = "someone"
        return m

    @staticmethod
    def frame_parts(z):
        """(header length, the frame's bytes) of a zstd frame without a checksum."""
        fhd = z[4]
        single, dict_flag, fcs_flag = (fhd >> 5) & 1, fhd & 3, fhd >> 6
        return 5 + (0 if single else 1) + (0, 1, 2, 4)[dict_flag] + (1 if single else 0, 2, 4, 8)[fcs_flag]

    @staticmethod
    def block_header(last, btype, size):
        return (last | (btype << 1) | (size << 3)).to_bytes(3, "little")

    def test_hidden_encodings_are_refused_by_default(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        raw = subprocess.run(["zstd", "-d", "-q", "--long=27", "-c", bundle], capture_output=True, check=True).stdout
        z = subprocess.run(["zstd", "-q", "-19", "--long=27", "--no-check", "-c"], input=raw, capture_output=True,
                           check=True).stdout
        h = self.frame_parts(z)
        bh = self.block_header
        cases = {
            "RLE blocks of size 0": (z[:h] + b"".join(bh(0, 1, 0) + bytes([c]) for c in self.TOKEN) + z[h:],
                                     "an empty zstd block"),
            "an empty raw block": (z[:h] + bh(0, 0, 0) + z[h:], "an empty zstd block"),
            "a block over 128 KiB": (z[:h] + bh(0, 0, (128 << 10) + 1) + z[h:], "the format's limit"),
            "the unused header bit": (z[:4] + bytes([z[4] | 0x10]) + z[5:], "reserved or unused bit"),
            "a dictionary ID of 0": (z[:4] + bytes([z[4] | 3]) + z[5:6] + b"\0\0\0\0" + z[6:], "dictionary ID field"),
        }
        for what, (data, message) in cases.items():
            with self.subTest(what):
                path = os.path.join(self.dir, "bad.tar.zst")
                with open(path, "wb") as f:
                    f.write(data)
                code, out = self.check_bundle(path)
                self.assertEqual(code, 1, out)
                self.assertIn(message, out)
        path = os.path.join(self.dir, "empty-cblock.tar.zst")
        with open(path, "wb") as f:
            f.write(z[:h] + bh(0, 2, 2) + b"\0\0" + z[h:])
        self.assertEqual(self.check_bundle(path)[0], 0)
        code, out = self.check_bundle(path, strict=True)
        self.assertEqual(code, 1, out)
        self.assertIn("the encoding differs", out)
        path = os.path.join(self.dir, "plain.tar.zst")
        with open(path, "wb") as f:
            f.write(z)
        code, out = self.check_bundle(path)
        self.assertEqual(code, 0, out)
        self.assertIn("its content is exactly the pinned sources (the encoding is not checked", out)

    def test_strict_mode_checks_the_encoding(self):
        bundle, log = self.make_bundle(os.path.join(self.dir, "b"))
        self.assertIn("made with zstd -q -19 --long=27 -T1: ", log)
        code, out = self.check_bundle(bundle, strict=True)
        self.assertEqual(code, 0, out)
        self.assertIn("its bytes are exactly the bundle make writes", out)
        other = self.pack(os.path.join(self.dir, "other-level.tar.zst"), self.members(bundle))
        self.assertEqual(self.check_bundle(other)[0], 0)
        code, out = self.check_bundle(other, strict=True)
        self.assertEqual(code, 1, out)
        self.assertIn("strict: the content is exactly the pinned sources, but the encoding differs from what", out)
        self.assertIn(f"bundle sha256 {self.sha(other)}", out)
        check = os.path.join(here, "..", "..", "..", "scripts", "ci", "check-tv-source-bundle.sh")
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update({"PYROWAVE_TEST_UPSTREAM": self.up, "TMPDIR": self.dir, "CI": "true",
                    "PYROVISION_PUBLIC_DENYLIST": "a-denylisted-token\n"})
        r = subprocess.run(["bash", check, bundle], env=env, capture_output=True, text=True)
        self.assertIn("OK: strict: the file is byte for byte what", r.stdout + r.stderr)
        r = subprocess.run(["bash", check, other], env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("the encoding differs", r.stdout + r.stderr)

    def test_a_sparse_member_is_refused_before_unpacking(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        ms = self.members(bundle)
        sparse = tarfile.TarInfo(ms[0][0].name + "/pyrowave/sparse.bin")
        sparse.type = tarfile.GNUTYPE_SPARSE
        path = self.pack(os.path.join(self.dir, "sparse.tar.zst"), ms + [(sparse, b"")])
        code, out = self.check_bundle(path)
        self.assertEqual(code, 1, out)
        self.assertIn("tar type S (the bundle has only regular files, folders", out)

    def test_a_zstd_failure_is_one_line(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        with open(bundle, "rb") as f:
            z = bytearray(f.read())
        z[len(z) // 2] ^= 0xFF
        path = os.path.join(self.dir, "broken.tar.zst")
        with open(path, "wb") as f:
            f.write(z)
        code, out = self.check_bundle(path)
        self.assertEqual(code, 1, out)
        fails = [line for line in out.splitlines() if "FAIL" in line]
        self.assertEqual(len(fails), 1, out)
        self.assertEqual(SB.one_line("x.zst : Decoding error (36)\nzstd: 2 more lines\nlast"), "x.zst : Decoding error (36)")
        self.assertEqual(SB.one_line("bad\x1b[31m name"), "bad?[31m name")
        self.assertEqual(len(SB.one_line("y" * 1000)), 200)

    def hostile(self, extra, fmt=tarfile.GNU_FORMAT):
        """The fixture bundle with extra members after its top folder, packed as given."""
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        ms = self.members(bundle)
        return self.pack(os.path.join(self.dir, "hostile.tar.zst"), ms[:1] + extra + ms[1:], fmt=fmt), ms[0][0].name

    def ti(self, name, **kw):
        m = tarfile.TarInfo(name)
        for k, v in kw.items():
            setattr(m, k, v)
        return m

    def assertRefused(self, path, message):
        code, out = self.check_bundle(path)
        self.assertEqual(code, 1, out[-2000:])
        self.assertIn(message, out)
        self.assertNotIn("Traceback", out)
        for line in out.splitlines():
            self.assertFalse(line.startswith("PASS"), line[:200])
            self.assertLess(len(line), 1000)
        self.assertLess(len(out), 4000)

    def test_only_the_writers_tar_types_pass(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        top = self.members(bundle)[0][0].name
        for ty in (tarfile.LNKTYPE, tarfile.SYMTYPE, tarfile.CHRTYPE, tarfile.BLKTYPE, tarfile.FIFOTYPE,
                   tarfile.CONTTYPE, tarfile.GNUTYPE_SPARSE, tarfile.GNUTYPE_LONGLINK, b"V", b"M", b"N", b"D"):
            with self.subTest(type=ty):
                m = self.ti(f"{top}/pyrowave/zz-t", type=ty, linkname="x" if ty in (b"1", b"2") else "")
                path, _ = self.hostile([(m, None)])
                self.assertRefused(path, f"tar type {ty.decode()} (the bundle has only regular files, folders")

    def test_pax_headers_never_reach_tarfile(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        top = self.members(bundle)[0][0].name
        cases = {
            "many records": {f"k{i}": "v" for i in range(20000)},
            "sparse keys": {"GNU.sparse.map": "0,1", "GNU.sparse.size": str(400 << 20), "GNU.sparse.name": top + "/s"},
            "a size override": {"size": str(3 << 30)},
        }
        ms = self.members(bundle)
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w", format=tarfile.GNU_FORMAT) as t:
            for m, d in ms:
                t.addfile(copy.copy(m), io.BytesIO(d) if d is not None else None)
        gnu = buf.getvalue()
        for what, keys in cases.items():
            with self.subTest(what):
                m = self.ti(f"{top}/pyrowave/zz-pax", size=1)
                m.pax_headers = keys
                member = m.tobuf(tarfile.PAX_FORMAT) + b"x".ljust(512, b"\0")
                path = os.path.join(self.dir, "pax.tar.zst")
                with open(path, "wb") as f:
                    f.write(subprocess.run(["zstd", "-q", "-3", "-c"], input=gnu[:512] + member + gnu[512:],
                                           capture_output=True, check=True).stdout)
                self.assertRefused(path, "tar type x (the bundle has only regular files, folders")

    def test_a_long_name_is_bounded(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        top = self.members(bundle)[0][0].name
        long = f"{top}/pyrowave/" + "a" * (1 << 20)
        path, _ = self.hostile([(self.ti(long, size=1), b"x")])
        self.assertRefused(path, "bytes (at most 4096)")

    def test_owner_and_time_must_be_the_writers(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        top = self.members(bundle)[0][0].name
        for what, kw in {"uid": dict(uid=1), "mtime": dict(mtime=5), "uname": dict(uname="someone"),
                         "mode": dict(mode=0o600)}.items():
            with self.subTest(what):
                path, _ = self.hostile([(self.ti(f"{top}/pyrowave/zz-f", size=1, **kw), b"x")])
                self.assertRefused(path, "is not the writer's" if what == "mode" else
                                   ("not empty" if what == "uname" else "owner or time fields other than the writer's"))

    def test_hostile_names_are_escaped_and_bounded(self):
        forged = "zz\nPASS: forged line\x1b[2K"
        path, _ = self.hostile([(self.ti(forged, size=1), b"x")])
        self.assertRefused(path, "unexpected member zz\\x0aPASS: forged line\\x1b[2K")
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        top = self.members(bundle)[0][0].name
        path, _ = self.hostile([(self.ti(top + "/pyrowave/\udcff\udcfe", size=1), b"x")])
        self.assertRefused(path, "a name that is not UTF-8")

    def test_the_bundles_small_files_are_bounded(self):
        """trees.txt, SOURCES.txt and the commit objects are read whole: a huge one is refused by its
        size, and what a message quotes from them is cut before it is escaped."""
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        ms = self.members(bundle)
        top = ms[0][0].name

        def with_file(rel, data):
            out = []
            for m, d in ms:
                out.append((m, data if m.name == f"{top}/{rel}" else d))
            self.assertTrue(any(m.name == f"{top}/{rel}" for m, _ in ms), rel)
            return out
        commit = next(m.name for m, d in ms if m.name.startswith(f"{top}/manifest/commits/") and d is not None)
        cases = {
            "a huge line in trees.txt": (with_file("manifest/trees.txt", b"\x01" * (3 << 20)), "manifest/trees.txt is 3145728 bytes"),
            "a huge SOURCES.txt": (with_file("SOURCES.txt", b"y" * (2 << 20)), "SOURCES.txt is 2097152 bytes"),
            "a huge commit object": (with_file(commit[len(top) + 1:], b"z" * (1 << 20)), "bytes (at most 65536)"),
            "a long bad line in trees.txt": (with_file("manifest/trees.txt", b"\x01" * 100000 + b" PASS\n"),
                                             "manifest/trees.txt: bad line \\x01\\x01"),
            "trees.txt that is not UTF-8": (with_file("manifest/trees.txt", b"tree \xff\xfe\n"), "manifest/trees.txt is not UTF-8"),
        }
        for what, (members, message) in cases.items():
            with self.subTest(what):
                self.assertRefused(self.pack(os.path.join(self.dir, "small.tar.zst"), members), message)
        self.assertEqual(SB.q("a\nPASS: x"), "a\\x0aPASS: x")
        self.assertLess(len(SB.q(b"\x01" * (8 << 20))), 500)
        self.assertLess(len(SB.q("y" * (8 << 20))), 200)

    def test_bad_bundles_get_one_line_not_a_traceback(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        ms = self.members(bundle)
        top = ms[0][0].name

        def link(name, target):
            m = tarfile.TarInfo(name)
            m.type, m.linkname = tarfile.SYMTYPE, target
            return m
        cases = {
            "a symlink out of the bundle": (ms + [(link(top + "/pyrowave/sl", "../../../../etc/passwd"), None)],
                                            "tar type 2"),
            "the top folder a symlink": ([(link(top, "real"), None)] + ms[1:], "tar type 2"),
            "not zstd at all": (None, "not a zstd archive"),
        }
        for what, (members, message) in cases.items():
            with self.subTest(what):
                path = os.path.join(self.dir, "bad.tar.zst")
                if members is None:
                    with open(path, "wb") as f:
                        f.write(b"hello")
                else:
                    self.pack(path, members)
                code, out = self.check_bundle(path)
                self.assertEqual(code, 1, out)
                self.assertIn(message, out)
                self.assertNotIn("Traceback", out)

    def test_decompression_is_capped(self):
        bomb = os.path.join(self.dir, "bomb.tar.zst")
        with open(bomb, "wb") as f:
            subprocess.run(["zstd", "-q", "-1", "-c"], input=b"\0" * (4 << 20), stdout=f, check=True)
        old = SB.DECOMPRESSED_MAX
        SB.DECOMPRESSED_MAX = 1 << 20
        try:
            with self.assertRaisesRegex(SB.BundleError, "bytes decompressed: larger than any bundle"):
                SB.decompress_capped(bomb, os.path.join(self.dir, "out.tar"), os.path.join(self.dir, "err"))
        finally:
            SB.DECOMPRESSED_MAX = old

    def test_check_creates_no_folder_and_leaves_nothing(self):
        bundle, _ = self.make_bundle(os.path.join(self.dir, "b"))
        tmp = os.path.join(self.dir, "tmp")
        os.makedirs(tmp)
        before = sorted(os.listdir(self.dir))
        for good in (True, False):
            path = bundle if good else self.pack(os.path.join(self.dir, "b", "bad.tar.zst"), self.members(bundle),
                                                 after_tar=b"x")
            code, out = self.run_script("--check-source-bundle", path, plain=True, tmp=tmp)
            self.assertEqual(code, 0 if good else 1, out)
            self.assertEqual(os.listdir(tmp), [], "the check left its work folder")
            self.assertEqual(sorted(os.listdir(self.dir)), before, "the check made a folder (pyrowave-build, sources)")

    def test_bundle_option_conflicts_are_refused(self):
        bundle = os.path.join(self.dir, "x.tar.zst")
        with open(bundle, "wb") as f:
            f.write(b"x")
        nonempty = os.path.join(self.dir, "full")
        os.makedirs(os.path.join(nonempty, "a"))
        cases = [
            (("--check-source-bundle", bundle, "--source-bundle", self.dir), "exclude each other"),
            (("--check-source-bundle", bundle, "--from-bundle", bundle), "exclude each other"),
            (("--check-source-bundle", bundle, "--host"), "--check-source-bundle does not go with --host"),
            (("--check-source-bundle", bundle, "--sources", self.dir), "does not go with --sources"),
            (("--source-bundle", self.dir, "--check", self.dir), "--source-bundle does not go with --check"),
            (("--source-bundle", self.dir, "--host"), "--source-bundle does not go with --host"),
            (("--source-bundle", self.dir, "--abi", "x86_64"), "--source-bundle does not go with --abi"),
            (("--source-bundle", self.dir, "--upstream"), "--source-bundle does not go with --upstream"),
            (("--from-bundle", bundle, "--fetch-only"), "--from-bundle needs --sources"),
            (("--from-bundle", bundle, "--fetch-only", "--sources", nonempty), "must be new or empty"),
            (("--from-bundle", bundle, "--fetch-only", "--sources", ""), "--sources needs a value"),
            (("--check-source-bundle", ""), "--check-source-bundle needs a value"),
            (("--source-bundle", "", "--sources", self.dir), "--source-bundle needs a value"),
            (("--print-ndk", "--check-source-bundle", bundle), "--print-ndk does not go with a bundle mode"),
            (("--strict-bytes", "--source-bundle", self.dir), "--strict-bytes goes only with --check-source-bundle"),
        ]
        for args, message in cases:
            with self.subTest(args=args):
                code, out = self.run_script(*args, plain=True)
                self.assertNotEqual(code, 0, out)
                self.assertIn(message, out)

    def test_sources_text_has_nothing_of_this_machine(self):
        top = tempfile.mkdtemp(dir=self.dir)
        os.makedirs(os.path.join(top, "pyrowave"))
        with open(os.path.join(top, "pyrowave", "LICENSE"), "w") as f:
            f.write("MIT\n")
        resolved = [{"folder": "pyrowave", "repo": "pyrowave", "commit": "1" * 40, "tree": "2" * 40,
                     "url": "https://github.com/Themaister/pyrowave"}]
        text = SB.sources_text("1.2.3", top, resolved, {}, [("PYROWAVE_COMMIT", "1" * 40)])
        for private in (os.path.expanduser("~"), top, self.dir, socket.gethostname(), os.environ.get("USER", "")):
            if private:
                self.assertNotIn(private, text)
        self.assertIn("licence: LICENSE", text)

    def test_test_mode_needs_fetch_only(self):
        env = dict(os.environ, PYROWAVE_TEST_UPSTREAM=self.up)
        r = subprocess.run(["bash", SCRIPT, "--sources", self.sources, "--out", os.path.join(self.dir, "o")],
                           env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main()
