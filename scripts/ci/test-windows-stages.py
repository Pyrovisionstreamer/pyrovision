#!/usr/bin/env python3
"""engine/scripts/build-windows.sh in one go and in stages, on Linux: made-up PE files, scripts
and MSIs, and stand-ins for everything Windows (CPack, WiX, PowerShell, pacman, cygpath). Checks
the stage logic, each refusal, the sign list and the environment. No compiler, CPack or WiX runs,
and no real signature is made or checked."""
import hashlib
import importlib.util
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = os.path.realpath(os.path.join(os.path.dirname(__file__), "..", ".."))
SCRIPTS = os.path.join(ROOT, "engine/scripts")
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("windows_stage", os.path.join(SCRIPTS, "windows-stage.py"))
ws = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ws)
LIST = os.path.join(ROOT, "engine/packaging/windows/sign-list.txt")
PINS = "host/app/core/src/release_install.rs"
WINDOWS_JOBS = ["win-host", "win-build", "win-sign-programs", "win-msi", "win-sign-msi", "win-setup",
                "win-sign-setup", "win-record"]


# ------------------------------------------------------------------ made-up files

def pe(text, plus=True):
    """The headers ws.pe_parts reads, then text"""
    head = bytearray(0x40 + 24 + (240 if plus else 224))
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 0x40)
    head[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<H", head, 0x58, 0x20B if plus else 0x10B)
    struct.pack_into("<I", head, 0x58 + (108 if plus else 92), 16)
    return bytes(head) + text


def ole(streams):
    """A compound file with these streams under its root, every one in whole sectors"""
    names = sorted(streams)
    sectors, starts = [], {}
    fat = [0xFFFFFFFD, 0xFFFFFFFE]  # the table itself, the directory
    entries = 1 + len(names)
    dir_sectors = (entries + 3) // 4
    fat = [0xFFFFFFFD] + [i + 2 for i in range(dir_sectors - 1)] + [0xFFFFFFFE]
    for n in names:
        count = (len(streams[n]) + 511) // 512
        starts[n] = len(fat) if count else 0xFFFFFFFE
        fat += [len(fat) + i + 1 for i in range(count - 1)] + [0xFFFFFFFE] * bool(count)
        sectors.append(streams[n].ljust(count * 512, b"\0"))
    assert len(fat) <= 128

    def entry(name, kind, right, child, start, size):
        raw = name.encode("utf-16-le")
        return struct.pack("<64sHBBIII16sIQQIQ", raw, len(raw) + 2, kind, 1, 0xFFFFFFFF, right, child,
                           b"\x84" * 16 if kind == 5 else bytes(16), 0, 0, 0, start, size)

    directory = entry("Root Entry", 5, 0xFFFFFFFF, 1 if names else 0xFFFFFFFF, 0xFFFFFFFE, 0)
    for i, n in enumerate(names):
        directory += entry(n, 2, i + 2 if i + 1 < len(names) else 0xFFFFFFFF, 0xFFFFFFFF, starts[n], len(streams[n]))
    header = struct.pack("<8s16sHHHHH6sIIIIIIIII", ws.OLE_MAGIC, bytes(16), 0x3E, 3, 0xFFFE, 9, 6, bytes(6),
                         0, 1, 1, 0, 0, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0) + struct.pack("<I", 0) + b"\xff" * 432
    table = struct.pack("<128I", *fat, *[0xFFFFFFFF] * (128 - len(fat)))
    return header + table + directory.ljust(dir_sectors * 512, b"\0") + b"".join(sectors)


def streams_of(data):
    return {e[0][1]: e[4] for e in ws.cfb_entries(data, "msi") if len(e[0]) == 2}


def sign(path):
    """What a signing tool does to the file, with junk for a signature"""
    data = ws.read(path)
    if path.endswith(".msi"):
        data = ole({**streams_of(data), "\x05DigitalSignature": b"S" * 700, "\x05MsiDigitalSignatureEx": b"E" * 32})
    elif path.endswith(".ps1"):
        data += b"\r\n# SIG # Begin signature block\r\n# U0lH\r\n# SIG # End signature block\r\n"
    else:
        checksum, entry, _, _ = ws.pe_parts(data, path)
        data = bytearray(data + bytes(-len(data) % 8))
        struct.pack_into("<II", data, entry, len(data), 16)
        struct.pack_into("<I", data, checksum, 1234)
        data += struct.pack("<IHH", 16, 0x200, 2) + b"SIGNEDOK"
    with open(path, "wb") as f:
        f.write(data)


class Refusals(unittest.TestCase):
    """What a file may differ in after signing"""

    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dir)

    def signed(self, name, data):
        path = os.path.join(self.dir, name)
        with open(path, "wb") as f:
            f.write(data)
        entry = ws.describe(data, name, True)
        sign(path)
        return entry, ws.read(path)

    def refused(self, entry, data, name, why):
        with self.assertRaisesRegex(SystemExit, why):
            ws.check_signed(data, entry, name)

    def test_pe(self):
        for plus in (True, False):
            for text in (b"program!", b"unaligned"):
                original = pe(text, plus)
                entry, good = self.signed("a.exe", original)
                ws.check_signed(good, entry, "a.exe")
                self.refused(entry, original, "a.exe", "without a signature")
                at = good.index(text)
                self.refused(entry, good[:at] + b"X" + good[at + 1:], "a.exe", "other than by signing")
                self.refused(entry, good + b"more", "a.exe", "end of the file")
                other, longer = self.signed("a.exe", original + bytes(16))
                self.refused(entry, longer, "a.exe", "other than by signing")
                self.refused(entry, good[:30], "a.exe", "cut-off")

    def test_padding_may_only_be_zeros(self):
        entry, good = self.signed("a.exe", pe(b"unaligned"))
        at = good.index(b"unaligned") + 9
        self.refused(entry, good[:at] + b"X" + good[at + 1:], "a.exe", "other than by signing")

    def test_script(self):
        entry, good = self.signed("a.ps1", b"exit 0\n")
        ws.check_signed(good, entry, "a.ps1")
        self.refused(entry, b"exit 0\n", "a.ps1", "without a signature")
        self.refused(entry, good.replace(b"exit 0", b"exit 1"), "a.ps1", "other than by signing")
        self.refused(entry, good + b"Remove-Item x\r\n", "a.ps1", "more than a signature block")
        self.refused(entry, good.replace(b"# U0lH\r\n", b"# U0lH\r\nevil\r\n"), "a.ps1", "more than a signature block")

    def test_msi(self):
        streams = {"Property": b"p" * 600, "cab": b"c" * 1500, "empty": b""}
        entry, good = self.signed("a.msi", ole(streams))
        ws.check_signed(good, entry, "a.msi")
        self.assertEqual(streams_of(ole(streams)), streams)
        self.refused(entry, ole(streams), "a.msi", "without a signature")
        ex = {"\x05DigitalSignature": b"S" * 700}
        self.refused(entry, ole({**streams, **ex, "cab": b"d" * 1500}), "a.msi", "other than by signing")
        self.refused(entry, ole({**streams, **ex, "new": b"n"}), "a.msi", "other than by signing")
        self.refused(entry, good[:1024], "a.msi", "outside the file|damaged")
        loop = bytearray(good)
        struct.pack_into("<I", loop, 512 + 4, 1)
        self.refused(entry, bytes(loop), "a.msi", "loop")

    def test_signed_before(self):
        _, good = self.signed("a.exe", pe(b"program!"))
        with self.assertRaisesRegex(SystemExit, "has a signature already"):
            ws.describe(good, "a.exe", True)


# ------------------------------------------------------------------ the script with stand-ins

STAND_IN = r'''#!@PYTHON@
import importlib.util, os, shutil, struct, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("t", "@TEST@")
t = importlib.util.module_from_spec(spec); spec.loader.exec_module(t)
tool, args = os.path.basename(sys.argv[0]), sys.argv[1:]
def put(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    open(path, "wb").write(data)
def after(option): return args[args.index(option) + 1]
def pack(top, payload):
    """_CPack_Packages/win64/WIX and the MSI, as CPack leaves them"""
    staged = top + "/_CPack_Packages/win64/WIX/Pyrovision"
    streams = {str(i): t.ws.read(os.path.join(staged, p)) for i, p in enumerate(t.ws.files_in(staged))}
    streams["service"] = t.ws.read(payload + "/tools/pyrovision-service.exe")
    files = "".join('<File Source="%s"/>' % os.path.join(staged, p) for p in t.ws.files_in(staged))
    for n in ("directories", "features", "files", "main"):
        put(staged + "/../" + n + ".wxs", (n + files * (n == "files")).encode())
    put(staged + "/../wix.log", b"log")
    # One stream: the made-up compound file's table holds 128 sectors only
    put(top + "/Pyrovision.msi", t.ole({"all": repr(streams).encode()}))
if tool == "cmake" and args[0] == "--version":
    print("cmake version " + os.environ.get("TEST_CMAKE", "4.4.5"))
elif tool == "cmake" and "package_msi" in args:
    build = after("--build")
    shutil.copytree("@PACKAGE@/staged", build + "/cpack_artifacts/_CPack_Packages/win64/WIX/Pyrovision")
    shutil.copytree("@PACKAGE@/payload", build + "/wix_payload", dirs_exist_ok=True)
    shutil.copy("@PACKAGE@/staged/application/uninstall.exe", build)
    pack(build + "/cpack_artifacts", build + "/wix_payload")
    put(build + "/CPackConfig.cmake", f'set(CPACK_WIX_LIGHT_EXTRA_FLAGS "-b;PayloadRoot={build}/wix_payload/")\n'.encode())
    put(build + "/generated_versioninfo/windows_versioninfo_generated.h", b"#define RC_VERSION_MAJOR 2\n")
elif tool == "cmake" and "--build" in args:
    put(after("--build") + "/pyrovision-engine.exe", b"engine")
elif tool == "cpack":
    here = os.getcwd()
    shutil.copytree(here + "/staged", here + "/cpack_artifacts/_CPack_Packages/win64/WIX/Pyrovision")
    exec(os.environ.get("TEST_CPACK", ""))
    pack(here + "/cpack_artifacts", here + "/wix_payload")
    if "TEST_AFTER_PACK" in os.environ:
        put(here + "/cpack_artifacts/_CPack_Packages/win64/WIX/" + os.environ["TEST_AFTER_PACK"], b"other")
elif tool == "dark.exe":
    for k, v in eval(t.streams_of(t.ws.read(args[-1]))["all"]).items():
        put(after("-x") + "/File/" + k, v)
elif tool == "powershell.exe" and args[args.index("-File") + 1].endswith("check-signatures.ps1"):
    if "TEST_BAD_SIGNATURE" in os.environ: sys.exit("HashMismatch")
    if after("-ProfileEku") + "/" + after("-Organization") != os.environ.get("TEST_PINS", "1.3.6.1.4.1.311.97.1.2.3/Test Signer Inc."): sys.exit("bad pins")
    test = "TEST_CERTIFICATE" in os.environ
    if test and "-AllowTestCertificate" not in args: sys.exit("UnknownError")
    print("test\r" if test else "valid\r")
elif tool == "powershell.exe":
    setup = t.pe(t.ws.read(after("-MsiPath")) + after("-ReleaseTag").encode())
    put(after("-BuildDir") + "/cpack_artifacts/PyrovisionSetup.exe", setup)
elif tool == "pacman":
    print("mingw-w64-ucrt-x86_64-gcc 16.2.0-6")
elif tool == "gcc":
    print("16.2.0")
elif tool == "ninja":
    print("1.13.2")
elif tool == "nm":
    print("0 T ff_h264_nvenc_encoder")
elif tool == "candle.exe":
    print("Windows Installer XML Toolset Compiler version 3.14.1.8722")
'''
TOOLS = ("cmake", "cpack", "ninja", "gcc", "pacman", "nm", "candle.exe", "light.exe",
         "dark.exe", "powershell.exe")


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb" if isinstance(data, bytes) else "w") as f:
        f.write(data)


def sha(data):
    return hashlib.sha256(data).hexdigest()


class HostScript(unittest.TestCase):
    """host/app/scripts/build-windows.sh with a stand-in compiler"""

    def setUp(self):
        self.top = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.top)
        app = self.top + "/app"
        os.makedirs(app + "/scripts")
        shutil.copy(os.path.join(ROOT, "host/app/scripts/build-windows.sh"), app + "/scripts")
        for n in ("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.windows"):
            write(f"{app}/{n}", n)
        # The "app" is the variables its compiler would have seen
        for tool, text in {"rustc": 'echo "host: ${TEST_HOST:-x86_64-pc-windows-msvc}"', "node": "echo v24", "npm": ":",
                           "npx": "mkdir -p target/release; env | grep -i pyrovision_ | sort"
                                  " > target/release/pyrovision-host.exe; true"}.items():
            write(f"{self.top}/bin/{tool}", f"#!/bin/bash\n{text}\n")
            os.chmod(f"{self.top}/bin/{tool}", 0o755)

    def build(self, *args, ok=True, **env):
        out = tempfile.mkdtemp(dir=self.top)
        r = subprocess.run([self.top + "/app/scripts/build-windows.sh", "--out", out, *args], capture_output=True,
                           text=True, env={**os.environ, "CARGO_TARGET_DIR": "target",
                                      "PATH": f"{self.top}/bin:{os.environ['PATH']}", **env})
        self.assertEqual(r.returncode == 0, ok, r.stderr)
        return (ws.read(out + "/pyrovision-host.exe").decode(), ws.read(out + "/host-build.txt").decode()) if ok else r.stderr

    def test_environment(self):
        inherited = {n: "9" for n in ("PYROVISION_RELEASE_VERSION_CODE", "PYROVISION_RELEASE_CHANNEL",
                                      "PYROVISION_RELEASE_FLOORS", "PYROVISION_STAGING_GITHUB_API",
                                      "PYROVISION_STAGING_ROOT_JSON", "pyrovision_release_channel")}
        seen, record = self.build(PYROVISION_COMMIT="abc", **inherited)
        self.assertEqual(seen, "PYROVISION_COMMIT=abc\n")
        self.assertIn("\nupdate_client off\nsource_commit unknown\n", record)
        seen, record = self.build("--release-version-code", "107", "--release-channel", "testers", **inherited)
        self.assertEqual(seen, "PYROVISION_RELEASE_CHANNEL=testers\nPYROVISION_RELEASE_VERSION_CODE=107\n")
        self.assertIn("\nupdate_client on testers 107\n", record)

    def test_refusals(self):
        self.assertIn("must be a number", self.build("--release-channel", "public", ok=False))
        self.assertIn("testers or public", self.build("--release-version-code", "7", ok=False))
        self.assertIn("not x86_64-pc-windows-msvc", self.build(ok=False, TEST_HOST="x86_64-pc-windows-gnu"))


class Script(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.top = tempfile.mkdtemp()
        cls.addClassCleanup(shutil.rmtree, cls.top)
        cls.engine = cls.top + "/repo/engine"
        src = cls.engine + "/work/vibepollo"
        for f in ("build-windows.sh", "windows-stage.py", "check-signatures.ps1", "check-driver-version.py"):
            os.makedirs(cls.engine + "/scripts", exist_ok=True)
            shutil.copy(os.path.join(SCRIPTS, f), cls.engine + "/scripts")
        write(cls.engine + "/packaging/windows/sign-list.txt", ws.read(LIST))
        write(cls.top + "/repo/VERSION", "0.2.4\n")
        write(cls.engine + "/NOTICE", "notice\n")
        write(cls.engine + "/scripts/build-ffmpeg.sh", '#!/bin/bash\nmkdir -p "$2/ffmpeg/lib"\n'
              'touch "$2/ffmpeg/lib/"lib{avcodec,avutil,swscale,cbs}.a\necho stamp > "$2/.stamp"\necho "$2/ffmpeg"\n')
        os.chmod(cls.engine + "/scripts/build-ffmpeg.sh", 0o755)
        # What the MSI carries: every file the sign list wants, its drivers and a few others
        cls.package = cls.top + "/package"
        signs, _ = ws.read_list(LIST)
        for p in signs:
            data = b"exit 0\n# " + p.encode() + b"\n" if p.endswith(".ps1") else pe(p.encode())
            write(f"{cls.package}/{p if p.startswith('payload/') else 'staged/' + p}", data)
        write(cls.top + "/repo/" + PINS, 'pub const X: S = S {\n    profile_eku: "no",\n};\n'
              '#[cfg(not(feature = "staging"))]\npub const SIGNER: SignerPolicy = SignerPolicy {\n'
              '    profile_eku: "1.3.6.1.4.1.311.97.1.2.3",\n    organization: "Test Signer Inc.",\n};\n')
        driver = {n: b"driver " + n.encode() for n in
                  (f"SunshineVirtualDisplayDriver.{e}" for e in ("inf", "cat", "dll"))}
        driver["SunshineVirtualDisplayDriver.inf"] = b"[Version]\nDriverVer=01/02/2027,1.6.4.1\n"
        for n, data in driver.items():
            write(f"{cls.package}/staged/virtual_display_driver/drivers/sunshine/{n}", data)
        gamepad = {"install.ps1": b"i\n", "cleanup.ps1": b"c\n", "manifest.json": b"{}\n"}
        lock = {"release_tag": "vhf-1", "release_asset_sha256": "ab" * 32, "manifest_sha256": sha(b"{}\n"),
                "install.ps1": sha(b"i\n"), "cleanup.ps1": sha(b"c\n")}
        where = cls.package + "/staged/virtual_gamepad_driver/drivers/vhf-gamepad/"
        write(where + "install.ps1", gamepad["install.ps1"])
        write(where + "manifest.json", gamepad["manifest.json"])
        write(where + "driver/PyrovisionVhfGamepad.inf", b"[Version]\nDriverVer=01/02/2027,0.1.0.54\n")
        write(where + "driver/PyrovisionVhfGamepad.cat", b"signed by us")
        write(where + "release-lock.json", json.dumps(lock, indent=1))
        write(cls.package + "/staged/assets/drivers/vhf-gamepad/cleanup.ps1", gamepad["cleanup.ps1"])
        write(cls.package + "/staged/assets/scripts/update-path.bat", "exit /b 0\r\n")
        # The patched tree: one patch on the pinned commit
        write(src + "/cmake/packaging/windows_virtual_gamepad_contract.cmake",
              'set(SUNSHINE_VHF_GAMEPAD_RELEASE_TAG\n  "vhf-1")\n'
              f'set(SUNSHINE_VHF_GAMEPAD_RELEASE_ASSET_SHA256\n  "{"ab" * 32}")\n')
        write(src + "/third-party/libvirtualdisplay-release/windows-x64.json", json.dumps(
            {"tag": "v1", "archive_sha256": "cd" * 32,
             "files": {f"driver/{n}": sha(d) for n, d in driver.items()}}, indent=2))
        write(src + "/src_assets/windows/drivers/keep.txt", "x\n")
        write(src + "/third-party/build-deps/x", "x\n")

        def git(*args):
            return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-C", src, *args],
                                  check=True, capture_output=True, text=True).stdout
        git("init", "-q")
        git("add", "-A")
        git("commit", "-qm", "upstream")
        commit = git("rev-parse", "HEAD").strip()
        write(src + "/patched.txt", "ours\n")
        git("add", "-A")
        write(cls.engine + "/patches/0001-x.patch", git("diff", "--cached"))
        git("commit", "-qm", "ours")
        cls.git = staticmethod(git)
        write(cls.engine + "/UPSTREAM", f"commit={commit}\nversion=2.0.2\nrelease=91\nwindows_version_anchor=1790812800\n"
              'submodules="third-party/build-deps"\nwindows_submodules=""\n')
        cls.host = cls.top + "/host"
        for n in ("pyrovision-host.exe", "LICENSE", "NOTICE"):
            write(f"{cls.host}/{n}", n)
        write(cls.host + "/host-build.txt", f"sha256 {sha(b'pyrovision-host.exe')}\nupdate_client off\n")
        write(cls.host + "/THIRD-PARTY-NOTICES", "(target x86_64-pc-windows-msvc)\n")
        write(cls.top + "/bin/cygpath", '#!/bin/sh\necho "$2"\n')
        os.chmod(cls.top + "/bin/cygpath", 0o755)
        for tool in TOOLS:
            path = f"{cls.top}/bin/{tool}"
            write(path, STAND_IN.replace("@PYTHON@", sys.executable).replace("@TEST@", os.path.realpath(__file__))
                  .replace("@PACKAGE@", cls.package))
            os.chmod(path, 0o755)

    def setUp(self):
        self.out = tempfile.mkdtemp(dir=self.top)
        self.expects = {}

    def run_script(self, *args, ok=True, why=None, **env):
        r = subprocess.run([self.engine + "/scripts/build-windows.sh", *args], capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, timeout=120, env={
                               **os.environ, "PATH": f"{self.top}/bin:{os.environ['PATH']}", "MSYSTEM": "UCRT64",
                               "PYTHON3": sys.executable, "GIT_CONFIG_GLOBAL": "/dev/null", **env})
        self.assertEqual(r.returncode == 0, ok, r.stdout + r.stderr)
        if why:
            self.assertRegex(r.stderr, why)
        return r

    def build(self, *more, **kw):
        return self.run_script("--host-dir", self.host, "--release-tag", "v0.2.4-pre.1", *more, **kw)

    def signer(self, stage):
        """The signing job: gets to-sign and nothing else, and reports what it signed"""
        got = f"{self.out}/{stage}-signed"
        shutil.copytree(f"{self.out}/{stage}/to-sign", got)
        subprocess.run(["sha256sum", "-c", "--quiet", "SHA256SUMS"], cwd=got, check=True)
        for p in ws.files_in(got):
            if p != "SHA256SUMS":
                sign(os.path.join(got, p))
        self.hand_over(stage)
        return got

    def hand_over(self, stage):
        """The hashes the two jobs of a stage put in their outputs"""
        name = {"build": "kit"}.get(stage, stage)
        self.expects[name] = sha(ws.read(f"{self.out}/{stage}/{name}/stage.json"))
        got = f"{self.out}/{stage}-signed"
        lines = "".join(f"{sha(ws.read(f'{got}/{p}'))}  {p}\n" for p in ws.files_in(got) if p != "SHA256SUMS")
        self.expects["signed" if stage == "build" else f"signed-{stage}"] = sha(lines.encode())

    def stage(self, name, *more, out=None, expects=None, **kw):
        o = self.out
        folders = {"kit": f"{o}/build/kit", "signed": f"{o}/build-signed", "msi": f"{o}/msi/msi",
                   "signed-msi": f"{o}/msi-signed", "setup": f"{o}/setup/setup", "signed-setup": f"{o}/setup-signed"}
        need = {"msi": ("kit", "signed"), "setup": ("kit", "msi", "signed-msi"), "record": tuple(folders)}[name]
        expects = {**self.expects, **(expects or {})}
        args = [x for n in need for x in (f"--{n}", folders[n], "--expect", f"{n}={expects[n]}")]
        return self.run_script("--stage", name, *args, "--out", out or f"{o}/{name}", *more, **kw)

    def up_to(self, last, **env):
        more = ["--allow-test-certificate"] if "TEST_CERTIFICATE" in env else []
        self.build("--stage", "build", "--out", f"{self.out}/build", **env)
        for name in ("build", "msi", "setup"):
            if name != "build":
                self.stage(name, *more, **env)
            self.signer(name)
            if name == last:
                return

    def refused(self, name, why, **kw):
        out = tempfile.mkdtemp(dir=self.top)
        self.stage(name, out=out, ok=False, why=why, **kw)
        self.assertEqual(os.listdir(out), [])

    def test_one_go(self):
        self.build("--out", self.out)
        self.assertEqual(sorted(os.listdir(self.out)), ["Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe",
                                                        "windows-build-licences.tar", "windows-build.txt"])
        record = ws.read(self.out + "/windows-build.txt").decode()
        self.assertNotIn("\nsigned ", record)
        self.assertEqual(re.findall("(?m)^signatures.*", record), ["signatures none"])
        for n in ("Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe", "windows-build-licences.tar"):
            self.assertIn(f"output {sha(ws.read(f'{self.out}/{n}'))} {n}\n", record)
        self.assertEqual(record.count("engine_version "), 1)
        for p in ws.files_in(self.package + "/staged"):
            self.assertIn(f" _CPack_Packages/win64/WIX/Pyrovision/{p}\n", record)

    def test_without_python(self):
        """One go works without Python and says what it didn't check; the stages need it"""
        tools = self.out + "/bin"
        os.mkdir(tools)
        for n in os.listdir("/usr/bin"):
            if not n.startswith("python"):
                os.symlink("/usr/bin/" + n, f"{tools}/{n}")
        env = {"PYTHON3": "", "PATH": f"{self.top}/bin:{tools}"}
        self.build("--out", self.out + "/a", why="warning: no Python", **env)
        self.assertIn("windows-build.txt", os.listdir(self.out + "/a"))
        self.build("--stage", "build", "--out", self.out + "/b", ok=False, why="--stage needs Python", **env)

    def test_stages(self):
        self.up_to("setup")
        self.stage("record")
        out = self.out + "/record"
        self.assertEqual(sorted(os.listdir(out)), ["Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe",
                                                   "windows-build-licences.tar", "windows-build.txt"])
        record = ws.read(out + "/windows-build.txt").decode()
        self.assertEqual(re.findall("(?m)^signatures.*", record), ["signatures valid"])
        for n in ("Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe"):
            data = ws.read(f"{out}/{n}")
            self.assertTrue((ws.msi_content if n.endswith("msi") else ws.pe_content)(data, n)[1], n)
            self.assertIn(f"output {sha(data)} {n}\n", record)
        # The packed programs are the signed ones; the drivers are the original ones
        signed = ws.read(self.out + "/build-signed/staged/application/pyrovision.exe")
        self.assertIn(f"input {sha(signed)} _CPack_Packages/win64/WIX/Pyrovision/application/pyrovision.exe\n", record)
        before = ws.read(self.package + "/staged/application/pyrovision.exe")
        self.assertIn(f"signed {sha(before)} {sha(signed)} staged/application/pyrovision.exe\n", record)
        cat = ws.read(self.package + "/staged/virtual_display_driver/drivers/sunshine/SunshineVirtualDisplayDriver.cat")
        self.assertIn(f"input {sha(cat)} _CPack_Packages/win64/WIX/Pyrovision/virtual_display_driver", record)
        self.assertEqual([p for p in ws.files_in(self.out + "/build/to-sign") if "/drivers/" in p],
                         ["staged/sudovda/drivers/sudovda/install.ps1",
                          "staged/virtual_display_driver/drivers/sunshine/install.ps1",
                          "staged/virtual_gamepad_driver/drivers/vhf-gamepad/tools/"
                          "PyrovisionVhfGamepadDeviceSetup.exe"])
        # The one-go record's lines, but for the hashes
        self.build("--out", self.out + "/one")
        keys = lambda text: [" ".join(w for w in l.split(" ") if len(w) != 64) for l in text.splitlines()
                             if not l.startswith(("signed ", "signatures "))]
        self.assertEqual(keys(record), keys(ws.read(self.out + "/one/windows-build.txt").decode()))

    def test_refusals(self):
        self.up_to("setup")
        o = self.out

        def change(path, data=None):
            """Changes one file for one check; None deletes it"""
            whole = f"{o}/{path}"
            old = ws.read(whole) if os.path.exists(whole) else None
            os.unlink(whole) if data is None else write(whole, data)
            return lambda: os.unlink(whole) if old is None else write(whole, old)

        exe = "staged/application/pyrovision.exe"
        unsigned = ws.read(f"{o}/build/kit/{exe}")
        other = pe(b"another program")
        cases = [
            ("msi", f"build/kit/{exe}", other, "changed since stage build"),
            ("msi", "build/kit/staged/virtual_display_driver/drivers/sunshine/SunshineVirtualDisplayDriver.cat", b"x", "changed since stage build"),
            ("msi", "build/kit/staged/application/new.exe", other, "doesn't hold the files its stage.json lists"),
            ("msi", "build/kit/package/record.txt", None, "doesn't hold the files its stage.json lists"),
            ("msi", f"build-signed/{exe}", unsigned, "without a signature"),
            ("msi", f"build-signed/{exe}", other, "other than by signing"),
            ("msi", f"build-signed/{exe}", None, "went out to be signed"),
            ("msi", "build-signed/staged/virtual_display_driver/drivers/sunshine/SunshineVirtualDisplayDriver.cat", b"x", "went out to be signed"),
            ("setup", "msi-signed/Pyrovision.msi", ws.read(f"{o}/msi/msi/Pyrovision.msi"), "without a signature"),
            ("setup", "msi-signed/Pyrovision.msi", ole({"all": b"x"}), "other than by signing"),
            ("setup", "msi/msi/packed.txt", b"x", "changed since stage msi"),
            ("record", "setup-signed/PyrovisionSetup.exe", ws.read(f"{o}/setup/setup/PyrovisionSetup.exe"),
             "without a signature"),
            ("record", "build/kit/package/record.txt", b"source_tree forged\n", "changed since stage build"),
        ]
        for stage, path, data, why in cases:
            with self.subTest(path=path, why=why):
                restore = change(path, data)
                self.refused(stage, why)
                restore()
        with self.subTest("another signing of the same file"):
            signed = f"build-signed/{exe}"
            data = ws.read(f"{o}/{signed}")
            restore = change(signed, data.replace(b"SIGNEDOK", b"SIGNEDNO"))
            self.refused("record", "the folder of signed isn't the one its job handed over")
            old = dict(self.expects)
            self.hand_over("build")
            self.refused("record", "isn't the one the next stage packed")
            self.expects = old
            restore()
        with self.subTest("a kit of another build"):
            stage_json = json.loads(ws.read(f"{o}/build/kit/stage.json"))
            stage_json["info"]["release_tag"] = "another"
            restore = change("build/kit/stage.json", json.dumps(stage_json).encode())
            self.refused("setup", "the folder of kit isn't the one its job handed over")
            self.refused("setup", "made from another build",
                         expects={"kit": sha(ws.read(f"{o}/build/kit/stage.json"))})
            restore()
        with self.subTest("no hash handed over"):
            for stage, names in (("msi", ("kit", "signed")), ("setup", ("kit", "msi", "signed-msi")),
                                 ("record", tuple(self.expects))):
                for n in names:
                    self.refused(stage, f"--expect {n}=<SHA-256> is needed once", expects={n: ""})
        with self.subTest("another CMake"):
            self.refused("msi", "had cmake 4.4.5, here it is 4.5.0", TEST_CMAKE="4.5.0")
        with self.subTest("CPack strips or drops a file"):
            packed = "here + '/cpack_artifacts/_CPack_Packages/win64/WIX/Pyrovision/application/pyrovision.exe'"
            self.refused("msi", "didn't pack the signed files", TEST_CPACK=f"put({packed}, b'stripped')")
            self.refused("msi", "didn't pack the signed files", TEST_CPACK=f"os.unlink({packed})")
        with self.subTest("the MSI holds the unsigned service"):
            self.refused("msi", "doesn't hold the signed payload/tools/pyrovision-service.exe",
                         TEST_CPACK="put(here + '/wix_payload/tools/pyrovision-service.exe', b'unsigned')")
        with self.subTest("CPack writes other instructions for WiX"):
            self.refused("msi", "features.wxs differs", TEST_AFTER_PACK="features.wxs")
        with self.subTest("Windows refuses a signature"):
            for stage in ("msi", "setup", "record"):
                self.refused(stage, "HashMismatch", TEST_BAD_SIGNATURE="1")
                self.refused(stage, "UnknownError", TEST_CERTIFICATE="1")
        with self.subTest("another tree"):
            self.git("commit", "-q", "--allow-empty", "-m", "same tree")
            write(self.engine + "/work/vibepollo/local.txt", "x")
            self.refused("setup", "uncommitted, untracked")
            self.git("add", "-A")
            self.git("commit", "-qm", "local")
            self.refused("setup", "had source_tree")
            self.git("revert", "--no-edit", "HEAD")
        self.stage("record")

    def test_forged_hand_over(self):
        """A build's artifacts replaced as a whole, consistent in themselves: pyrovision.exe is no
        longer to be signed, and a driver file is another"""
        self.up_to("build")
        o, exe = self.out, "staged/application/pyrovision.exe"
        cat = "staged/virtual_display_driver/drivers/sunshine/SunshineVirtualDisplayDriver.cat"
        kit = json.loads(ws.read(f"{o}/build/kit/stage.json"))
        for k in ("sign", "content"):
            del kit["files"][exe][k]
        write(f"{o}/build/kit/{cat}", b"forged")
        kit["files"][cat] = {"size": 6, "sha256": sha(b"forged")}
        write(f"{o}/build/kit/stage.json", json.dumps(kit))
        os.unlink(f"{o}/build-signed/{exe}")
        self.refused("msi", "the folder of kit isn't the one its job handed over")
        # Even from the job itself: the checkout's list decides
        self.hand_over("build")
        self.refused("msi", "stage.json is wrong about staged/application/pyrovision.exe, which is to be signed")
        kit["files"][exe].update(sign=True, content="0" * 64)
        write(f"{o}/build/kit/stage.json", json.dumps(kit))
        self.hand_over("build")
        self.refused("msi", "stage.json is wrong about staged/application/pyrovision.exe")
        write(f"{o}/build/kit/staged/application/new.exe", pe(b"new"))
        kit["files"]["staged/application/new.exe"] = ws.describe(pe(b"new"), "new.exe", False)
        write(f"{o}/build/kit/stage.json", json.dumps(kit))
        self.hand_over("build")
        self.refused("msi", "neither sign nor never for: application/new.exe")

    def test_signer_pins(self):
        self.up_to("build")
        pins = f"{self.top}/repo/{PINS}"
        self.addCleanup(write, pins, ws.read(pins))
        test_pins = ws.read(pins).decode()
        write(pins, test_pins.replace("1.3.6.1.4.1.311.97.1.2.3", "TODO-R0.17-profile-eku"))
        self.refused("msi", "no signer to check against")
        # The stand-in wants the pins, so an empty message is not the pass
        os.unlink(pins)
        self.refused("msi", "no signer to check against")
        # The product's own file: the check gets both its production values
        shutil.copy(os.path.join(ROOT, PINS), pins)
        real = re.findall(r'#\[cfg\(not\(feature = "staging"\)\)\]\npub const SIGNER\b[^}]*?profile_eku: "([\d.]+)",'
                          r'\s*organization: "([^"]+)"', ws.read(pins).decode())
        self.assertEqual(len(real), 1)
        self.assertTrue(real[0][0].startswith("1.3.6.1.4.1.311.97."))
        self.refused("msi", "bad pins")
        self.stage("msi", TEST_PINS="/".join(real[0]))

    def test_certificate(self):
        self.up_to("setup", TEST_CERTIFICATE="1")
        # The chain's own word counts, even if the last check calls the setup's signature valid
        self.refused("record", "signed with a test certificate")
        self.stage("record", "--allow-test-certificate", TEST_CERTIFICATE="1")
        self.assertIn("windows-build-test.txt", os.listdir(self.out + "/record"))
        self.assertNotIn("windows-build.txt", os.listdir(self.out + "/record"))
        record = self.out + "/record/windows-build-test.txt"
        self.assertEqual(re.findall("(?m)^signatures.*", ws.read(record).decode()), ["signatures test"])
        # Under the release's name too
        os.rename(record, self.out + "/windows-build.txt")
        r = subprocess.run([os.path.join(ROOT, "scripts/ci/check-source-bundle.sh"), "--windows-build",
                            self.out + "/windows-build.txt", LIST], capture_output=True, text=True)
        self.assertEqual((r.returncode, "signed with a test certificate" in r.stderr), (1, True), r.stderr)
        # And the last check's word, when the chain called every signature valid
        self.out = tempfile.mkdtemp(dir=self.top)
        self.up_to("setup")
        self.stage("record", "--allow-test-certificate", TEST_CERTIFICATE="1")
        self.assertIn("windows-build-test.txt", os.listdir(self.out + "/record"))

    def package_change(self, path, data):
        whole = f"{self.package}/staged/{path}"
        old = ws.read(whole) if os.path.exists(whole) else None
        os.unlink(whole) if data is None else write(whole, data)
        self.addCleanup(lambda: os.unlink(whole) if old is None else write(whole, old))

    def test_new_program_fails_every_build(self):
        for path in ("application/new.exe", "application/tools/helper.bin", "assets/scripts/new.ps1", "sudovda/x.sys",
                     "sudovda/drivers/sudovda/new.ps1", "virtual_display_driver/drivers/sunshine/new.exe"):
            with self.subTest(path):
                whole = f"{self.package}/staged/{path}"
                write(whole, pe(b"new") if path.endswith("bin") else b"new")
                for args in ((), ("--stage", "build")):
                    out = tempfile.mkdtemp(dir=self.top)
                    self.build("--out", out, *args, ok=False, why=f"neither sign nor never for: {path}")
                os.unlink(whole)

    def test_missing_and_signed_programs_fail(self):
        self.package_change("audio/tools/audio-info.exe", None)
        self.build("--out", self.out, ok=False, why="lacks files .* audio/tools/audio-info.exe")
        self.package_change("audio/tools/audio-info.exe", pe(b"audio"))
        sign(self.package + "/staged/audio/tools/audio-info.exe")
        self.build("--out", self.out, ok=False, why="audio-info.exe is to be signed but has a signature")

    def test_no_drivers_needed(self):
        # sign-list.txt's never lines may match nothing
        with tempfile.TemporaryDirectory() as d:
            shutil.copytree(self.package, d, dirs_exist_ok=True)
            shutil.rmtree(f"{d}/staged/assets/drivers")
            for c, kept in (("virtual_display_driver", "install.ps1"), ("virtual_gamepad_driver", "DeviceSetup.exe")):
                for p in ws.files_in(f"{d}/staged/{c}"):
                    if not p.endswith(kept):
                        os.unlink(f"{d}/staged/{c}/{p}")
            files = ws.package_files(d + "/staged", d + "/payload")
            self.assertEqual(ws.check_list(files, LIST), ws.read_list(LIST)[0])

    def test_update_client(self):
        """An app with the new update client goes in only when asked for by name"""
        record = f"sha256 {sha(b'pyrovision-host.exe')}\nupdate_client on testers 107\n"
        self.host_build(record)
        self.build("--out", self.out + "/a", ok=False, why="update client compiled in .on testers 107")
        self.build("--out", self.out + "/a", "--allow-update-client")
        self.assertIn("\nhost_build update_client on testers 107\n",
                      ws.read(self.out + "/a/windows-build.txt").decode())
        self.host_build(record.replace("on testers 107", "off").replace("sha256 ", "sha256 0"))
        self.build("--out", self.out + "/b", ok=False, why="another pyrovision-host.exe's")
        self.host_build(None)
        self.build("--out", self.out + "/b", ok=False, why="no host-build.txt")
        self.build("--stage", "build", "--allow-unknown-host", "--out", self.out + "/c", ok=False,
                   why="no host-build.txt")
        self.build("--out", self.out + "/b", "--allow-unknown-host")
        self.assertIn("\nhost_build update_client unknown\n", ws.read(self.out + "/b/windows-build.txt").decode())

    def host_build(self, text):
        path = self.host + "/host-build.txt"
        old = ws.read(path) if os.path.exists(path) else None
        os.unlink(path) if text is None else write(path, text)
        self.addCleanup(lambda: write(path, old) if old is not None else os.unlink(path))

    def test_options(self):
        self.build("--stage", "sign", "--out", self.out, ok=False, why="--stage is build, msi, setup or record")
        self.build("--kit", self.out, "--out", self.out + "/o", ok=False, why="isn't for a build in one go")
        self.run_script("--stage", "msi", "--kit", self.out, "--out", self.out + "/o", ok=False,
                        why="--stage msi needs the folder of signed")
        write(self.out + "/o/old", "x")
        self.build("--stage", "build", "--out", self.out + "/o", ok=False, why="isn't empty")


class SigningJobs(unittest.TestCase):
    """The signing jobs of the release workflow, which lives in another repository:
    PV_RELEASE_WORKFLOW=<its build.yml>. Each has its files' names written in it."""

    def setUp(self):
        path = os.environ.get("PV_RELEASE_WORKFLOW")
        if not path:
            self.skipTest("PV_RELEASE_WORKFLOW isn't set")
        with open(path, encoding="utf-8") as f:
            text = f.read()
        self.text = "\n" + text.split("\njobs:\n")[1]
        self.jobs = {}
        for job in ("win-sign-programs", "win-sign-msi", "win-sign-setup"):
            body = text.split(f"\n  {job}:\n")[1].split("\n\n  win-")[0]
            step = body.split("name: this job's files, and no other\n")[1].split("\n      - ")[0]
            run = textwrap.dedent(step.split("run: |\n")[1])
            self.jobs[job] = run, run.split("<<'NAMES'\n")[1].split("\nNAMES\n")[0].split("\n")

    def test_names(self):
        signs = [p if p.startswith("payload/") else f"staged/{p}" for p in ws.read_list(LIST)[0]]
        self.assertEqual({j: names for j, (_, names) in self.jobs.items()},
                         {"win-sign-programs": sorted(signs), "win-sign-msi": ["Pyrovision.msi"],
                          "win-sign-setup": ["PyrovisionSetup.exe"]})

    def test_the_check_before_signing(self):
        def check(job, files, forged=None, extra=None, listed=None):
            with tempfile.TemporaryDirectory() as d:
                lines = "".join(f"{sha(n.encode())}  {n}\n" for n in sorted(listed or files))
                for n in [*files, *([extra] if extra else [])]:
                    write(f"{d}/win/{n}", n)
                write(f"{d}/win/SHA256SUMS", lines)
                return subprocess.run(["bash", "-e", "-c", self.jobs[job][0]], cwd=d, capture_output=True,
                                      env={**os.environ, "LIST": forged or sha(lines.encode())}).returncode == 0
        for job, (_, names) in self.jobs.items():
            with self.subTest(job):
                self.assertTrue(check(job, names))
                self.assertFalse(check(job, names, forged="0" * 64))
                self.assertFalse(check(job, names, forged=" "))
                self.assertFalse(check(job, names[1:]))
                self.assertFalse(check(job, names, extra="new.exe"))
                self.assertFalse(check(job, names, listed=[*names, names[0]]))
                for n in ("staged/sudovda/nefconc.exe", "jsign.exe"):
                    self.assertFalse(check(job, [*names, n]))
                    self.assertFalse(check(job, [*names[1:], n]))

    def body(self, job):
        return re.split(r"\n  [a-z][\w-]*:\n", self.text.split(f"\n  {job}:\n")[1])[0]

    def wants(self, job, needs, platform, stub, attempt="1"):
        """What the job's own if: says. NEEDS: {job: result}; every variable is set."""
        body = self.body(job)
        direct = re.split(r"[,\s]+", re.search(r"\n    needs: \[([^]]*)\]", body)[1].strip())
        text = re.search(r"\n    if: >-\n\s*\$\{\{(.*?)\}\}\n    runs-on", body, re.S)[1]
        self.assertIn("!cancelled()", text)  # without it GitHub skips a job after any skipped one
        outputs = {"windows": platform, "stub": stub, "attempt": attempt, "linux": "1", "android": "1"}

        def value(m):
            word = m[0]
            if word[0] == "'":
                return word
            if word.startswith("vars."):
                return "'x'"
            known = {"github.run_attempt": "1", "github.ref": "refs/heads/main"}
            if word not in known:
                _, need, kind, *name = word.split(".")
                self.assertIn(need, direct, f"{job} reads a job it doesn't need")
                known[word] = needs[need] if kind == "result" else outputs[name[0]]
            return repr(known[word])
        text = re.sub(r"'[^']*'|[a-z][\w-]*(?:\.[\w-]+)+", value, text.replace("!cancelled()", "True"))
        return eval(" ".join(text.replace("&&", " and ").replace("||", " or ").split()), {"__builtins__": {}})

    def run_all(self, platform="1", stub="0", ends=None, **kw):
        """({job: result} of the Windows jobs, whether the manifest job runs). ENDS: jobs that run
        and end in another way than success."""
        needs = {j: "success" for j in re.findall(r"\n  ([a-z][\w-]*):(?=\n)", self.text)}
        needs.update({j: "success" for j in ("verify-tag", "versions", "engine", "tv", "deb-test", "rpm-test",
                                             "metadata", "sign-apk")})
        needs["stub-payload"] = "success" if stub == "1" else "skipped"
        needs["sign-windows"] = "success" if (stub, platform) == ("1", "1") else "skipped"
        needs.update({j: r for j, r in (ends or {}).items() if j not in WINDOWS_JOBS})
        for j in WINDOWS_JOBS:
            needs[j] = (ends or {}).get(j, "success") if self.wants(j, needs, platform, stub, **kw) else "skipped"
        return {j: needs[j] for j in WINDOWS_JOBS}, self.wants("manifest", needs, platform, stub, **kw)

    def test_when_the_jobs_run(self):
        self.assertEqual(re.findall(r"\n  (win-[\w-]+):(?=\n)", self.text), WINDOWS_JOBS)
        every, none = dict.fromkeys(WINDOWS_JOBS, "success"), dict.fromkeys(WINDOWS_JOBS, "skipped")
        # Wanted and built
        self.assertEqual(self.run_all(), (every, True))
        # Wanted and failed, cancelled, or skipped (no Azure variables): each job stops all after it
        for i, job in enumerate(WINDOWS_JOBS):
            for end in ("failure", "cancelled", "skipped"):
                with self.subTest(job, end=end):
                    results, manifest = self.run_all(ends={job: end})
                    self.assertEqual(list(results.values()),
                                     ["success"] * i + [end] + ["skipped"] * (len(WINDOWS_JOBS) - i - 1))
                    self.assertFalse(manifest)
        # Not wanted and skipped
        self.assertEqual(self.run_all(platform="0"), (none, True))
        # Not wanted, yet a job ran
        for job in WINDOWS_JOBS:
            for end in ("success", "failure", "cancelled"):
                with self.subTest(job, end=end):
                    needs = {**dict.fromkeys(("verify-tag", "versions", "engine", "tv", "deb-test", "rpm-test",
                                              "metadata", "sign-apk"), "success"),
                             "stub-payload": "skipped", "sign-windows": "skipped", **none}
                    self.assertTrue(self.wants("manifest", needs, "0", "0"))
                    self.assertFalse(self.wants("manifest", {**needs, job: end}, "0", "0"))
        # A stub round has its own files, signed by sign-windows
        for platform in "01":
            self.assertEqual(self.run_all(platform=platform, stub="1"), (none, True))
        self.assertEqual(self.run_all(stub="1", ends={"sign-windows": "failure"}), (none, False))
        # A tag check that failed, or passed in an earlier attempt only
        self.assertEqual(self.run_all(ends={"verify-tag": "failure"}), (none, False))
        self.assertEqual(self.run_all(attempt="2"), (none, False))

    def test_what_the_manifest_takes(self):
        body = self.body("manifest").split("name: the Windows files the record names, and no other\n")[1]
        self.assertIn("RECORD: ${{ needs.win-record.outputs.record }}\n", body)
        step = textwrap.dedent(body.split("\n      - ")[0].split("run: |\n")[1])
        names = ["Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe", "windows-build-licences.tar"]

        def take(files=names, listed=names, signatures="signatures valid\n", forged=None, changed=None):
            """What goes into the release, or None when the step fails"""
            with tempfile.TemporaryDirectory() as d:
                record = "# record\n" + signatures + "".join(f"output {sha(n.encode())} {n}\n" for n in listed)
                for n in files:
                    write(f"{d}/win-built/{n}", "other" if n == changed else n)
                write(f"{d}/win-built/windows-build.txt", record)
                env = {**os.environ, "VERSION": "1.2.3-e01",
                       "RECORD": sha(record.encode()) if forged is None else forged}
                r = subprocess.run(["bash", "-e", "-c", step], cwd=d, capture_output=True, env=env)
                return sorted(os.listdir(d + "/win")) if r.returncode == 0 else None
        self.assertEqual(take(), ["Pyrovision-Host-1.2.3-e01-x64-setup.exe", "Pyrovision-Host-1.2.3-e01-x64.msi",
                                  "pyrovision-windows-build-1.2.3-e01.txt",
                                  "pyrovision-windows-licences-1.2.3-e01.tar"])
        for bad in ({"forged": ""}, {"forged": "0" * 64}, {"signatures": ""}, {"signatures": "signatures test\n"},
                    {"signatures": "signatures valid\nsignatures test\n"}, {"files": [*names, "new.exe"]},
                    {"files": [*names, "new.exe"], "listed": [*names, "new.exe"]}, {"listed": [*names, names[0]]},
                    *({"changed": n} for n in names), *({"files": [m for m in names if m != n]} for n in names),
                    *({"listed": [m for m in names if m != n]} for n in names)):
            with self.subTest(bad):
                self.assertIsNone(take(**bad))


if __name__ == "__main__":
    unittest.main()
