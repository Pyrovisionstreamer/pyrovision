#!/usr/bin/env python3
"""Pyrovision release versions: check them, bump them, tag a release.

    scripts/release.py check [--tag vX.Y.Z]   versions consistent (and newer than the
                                              last release tag); with --tag, the tag
                                              must name VERSION (the release workflow)
    scripts/release.py bump X.Y.Z [--tv-code N]
                                              set the product version in VERSION, the
                                              Host files, the TV versionName and the
                                              packages' pkgver (pkgrel back to 1), and
                                              raise the TV versionCode by one (or to N)
    scripts/release.py play-check [--tag vX.Y.Z]
                                              before a Google Play upload: the TV
                                              versionCode is above the last one in
                                              docs/play-version-codes.txt (reads the tree
                                              only: a shallow checkout of the tag will do)
    scripts/release.py notes [--tag vX.Y.Z]   print the release manifest (the tag message);
                                              its previous release is never --tag nor a
                                              v* tag on HEAD (a tag run's own tag)
    scripts/release.py tag [--drop NN] [--dry-run] [--unsigned]
                                              check, then create the signed tag vX.Y.Z
                                              (public) or drop-X.Y.Z-eNN (--drop NN: a tester
                                              drop, 01 to 98, one up each time) at HEAD with
                                              `git tag -s`: the key and the format (SSH or
                                              OpenPGP) come from git config. It refuses to
                                              make an unsigned tag unless --unsigned (tests
                                              only). It never pushes. Check a tag with
                                              scripts/release-verify-tag.py
    scripts/release.py host-licence DIR [--ref REF]
                                              write the Host's licence (host/app/LICENSE at
                                              REF, default HEAD) into DIR as its own release
                                              file, pyrovision-host-X.Y.Z-LICENSE.txt (X.Y.Z:
                                              VERSION at REF)
    scripts/release.py host-licence --check DIR [--sums FILE] [--ref REF]
                                              fail unless that file is in DIR, byte-identical
                                              to host/app/LICENSE at REF, and listed with
                                              its sha256 in FILE (a sha256sum list); with
                                              --ref vX.Y.Z it checks a published release
                                              from any private checkout that has
                                              the tag
    scripts/release.py source-archive --check DIR [--ref REF] [--work WORK]
                                              before a release page gets it: fail unless
                                              pyrovision-X.Y.Z-source.tar.gz is in DIR,
                                              holds host/app/LICENSE as at REF, and passes
                                              scripts/public-export.py check-archive and
                                              check-source at REF (a private checkout:
                                              the export script and its settings)

The scheme (docs/release.md, "Versions"):
  - VERSION (repo root) is the product version, X.Y.Z (SemVer; a pre-release such as
    0.2.0-rc.1 is allowed). The release tag is vX.Y.Z; a tester drop's is drop-X.Y.Z-eNN,
    NN a counter from 01 to 98 within one X.Y.Z. Both are signed by the owner (docs/release.md, "Signed tags").
  - Host: tauri.conf.json, the Cargo workspace version, package.json and the two lock
    files all equal VERSION.
  - TV: versionName equals VERSION; versionCode is an integer that goes up by at least
    one with every release (and every build given to a store) and is never reused.
    docs/play-version-codes.txt records each Play upload; `check` refuses a code below its
    last line, `play-check` (the upload) one that isn't above it.
  - Engine: its own counter, <Vibepollo version>-pyrovision.<release> from
    engine/UPSTREAM. A release ships whatever engine release the tree holds; release must
    go up when engine/patches or engine/UPSTREAM change.
  - Arch package: one package (engine/packaging/arch/PKGBUILD: pyrovision), version
    <epoch>:<VERSION without '-'>-<pkgrel>. Its pkgver must match VERSION; the package
    version (VERSION or pkgrel) must go up when anything that goes into the package changes,
    a new engine release included.
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))

VERSION_FILE = "VERSION"
# The pyrovision-site commit a release publishes (docs/release.md, "The site pin"): one line,
# a full 40-hex lower-case commit id; the sign box's pv-release refuses a request without it
SITE_COMMIT_FILE = "SITE_COMMIT"
TAURI_CONF = "host/app/src-tauri/tauri.conf.json"
CARGO_TOML = "host/app/Cargo.toml"
CARGO_LOCK = "host/app/Cargo.lock"
# The fuzz targets' own lock names the Host core; the public tree doesn't have it
FUZZ_LOCK = "fuzz/rust/Cargo.lock"
PACKAGE_JSON = "host/app/package.json"
PACKAGE_LOCK = "host/app/package-lock.json"
HOST_CRATES = ("pyrovision-host", "pyrovision-host-core", "pyrovision-headless")
TV_GRADLE = "tv/app/build.gradle"
TV_UPSTREAM = "tv/UPSTREAM"
# Every TV versionCode Google Play has been given, one line per upload (docs/release.md, D5)
PLAY_CODES = "docs/play-version-codes.txt"
ENGINE_UPSTREAM = "engine/UPSTREAM"
PKGBUILD = "engine/packaging/arch/PKGBUILD"
# The Host's licence (GPL-3.0-only, the same text as LICENSE), published as its own file on every
# release page (docs/release.md, "Licence and NOTICE files in each artifact")
HOST_LICENSE = "host/app/LICENSE"
PYROWAVE_VENDOR = "engine/work/vibepollo/third-party/pyrowave/VENDOR.txt"
# The TV's PyroWave library: its pins (the build script) and its own source bundle
TV_PYROWAVE_BUILD = "tv/tools/build-pyrowave.sh"
TV_PYROWAVE_PINS = ("PYROWAVE_COMMIT", "PYROWAVE_IDWT_FIX_COMMIT", "PYROWAVE_DEQUANT_FIX_COMMIT",
                    "GRANITE_COMMIT", "VOLK_COMMIT", "VULKAN_HEADERS_COMMIT")
# Engine paths whose change needs a new engine release number (the binary changes)
ENGINE_SOURCE_PATHS = ("engine/patches", "engine/UPSTREAM")
# Paths that go into the Arch packages (a change needs a new VERSION, release or pkgrel)
PACKAGE_PATHS = ("engine/patches", "engine/UPSTREAM", "engine/NOTICE", "engine/scripts/build.sh",
                 "engine/scripts/fetch.sh", "engine/scripts/apply.sh",
                 "engine/scripts/cuda-architectures.cmake", "engine/scripts/tests-without-lto.cmake",
                 "engine/packaging/arch",
                 "host/app/core", "host/app/src-tauri", "host/app/src", "host/app/index.html",
                 "host/app/package.json", "host/app/package-lock.json", "host/app/Cargo.toml",
                 "host/app/Cargo.lock", "host/app/vite.config.ts", "host/app/tsconfig.json",
                 "host/app/NOTICE", "host/app/LICENSE", "LICENSE")

SEMVER = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?$")


class Problem(Exception):
    pass


def git(*args, check=True):
    r = subprocess.run(["git", "-C", REPO, *args], capture_output=True, text=True)
    if check and r.returncode != 0:
        raise Problem(f"git {' '.join(args)}: {r.stderr.strip()}")
    return r.stdout


def read(path, ref=None):
    """A file of the working tree, or of a git ref (None when it doesn't exist there)."""
    if ref is None:
        try:
            with open(os.path.join(REPO, path), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return None
    r = subprocess.run(["git", "-C", REPO, "show", f"{ref}:{path}"], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def read_bytes(path, ref):
    """A file of a git ref, as its exact bytes (None when it doesn't exist there)."""
    r = subprocess.run(["git", "-C", REPO, "show", f"{ref}:{path}"], capture_output=True)
    return r.stdout if r.returncode == 0 else None


def semver_key(v):
    m = SEMVER.match(v)
    if not m:
        raise Problem(f"{v!r} is not a version X.Y.Z")
    major, minor, patch, pre = m.groups()
    # A pre-release sorts before its release; compare pre-release fields as SemVer does
    pre_key = (1,) if pre is None else (0, *[(0, int(p), "") if p.isdigit() else (1, 0, p) for p in pre.split(".")])
    return (int(major), int(minor), int(patch), pre_key)


def shell_vars(text):
    """KEY=value lines of a sourced shell file (UPSTREAM, PKGBUILD top level)."""
    out = {}
    for line in text.splitlines():
        m = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)=(.*)$", line)
        if m:
            val = m.group(2).strip()
            if len(val) >= 2 and val[0] == val[-1] and val[0] in "'\"":
                val = val[1:-1]
            out[m.group(1)] = val
    return out


def versions(ref=None):
    """Every version the release scheme ties together, read from the tree (or a ref)."""
    v = {}
    text = read(VERSION_FILE, ref)
    v["product"] = text.strip() if text else None

    conf = read(TAURI_CONF, ref)
    v["host.tauri"] = json.loads(conf).get("version") if conf else None
    cargo = read(CARGO_TOML, ref)
    v["host.cargo"] = tomllib.loads(cargo).get("workspace", {}).get("package", {}).get("version") if cargo else None
    pkg = read(PACKAGE_JSON, ref)
    v["host.package.json"] = json.loads(pkg).get("version") if pkg else None
    lock = read(PACKAGE_LOCK, ref)
    if lock:
        lj = json.loads(lock)
        v["host.package-lock"] = lj.get("version")
        v["host.package-lock.root"] = lj.get("packages", {}).get("", {}).get("version")
    clock = read(CARGO_LOCK, ref)
    if clock:
        found = {p["name"]: p["version"] for p in tomllib.loads(clock).get("package", []) if p["name"] in HOST_CRATES}
        for crate in HOST_CRATES:
            v[f"host.Cargo.lock.{crate}"] = found.get(crate)
    fuzz = read(FUZZ_LOCK, ref)
    if fuzz:
        found = {p["name"]: p["version"] for p in tomllib.loads(fuzz).get("package", [])}
        v[f"host.{FUZZ_LOCK}.pyrovision-host-core"] = found.get("pyrovision-host-core")

    gradle = read(TV_GRADLE, ref) or ""
    m = re.search(r'^\s*versionName\s+"([^"]+)"', gradle, re.M)
    v["tv.versionName"] = m.group(1) if m else None
    m = re.search(r"^\s*versionCode\s*=?\s*(\d+)", gradle, re.M)
    v["tv.versionCode"] = int(m.group(1)) if m else None

    up = shell_vars(read(ENGINE_UPSTREAM, ref) or "")
    v["engine.upstream.repo"] = up.get("repo")
    v["engine.upstream.commit"] = up.get("commit")
    v["engine.upstream.version"] = up.get("version")
    v["engine.release"] = up.get("release")
    pb = shell_vars(read(PKGBUILD, ref) or "")
    v["engine.pkgver"] = pb.get("pkgver")
    v["engine.pkgrel"] = pb.get("pkgrel")
    v["engine.epoch"] = pb.get("epoch")
    return v


def engine_version(v):
    return f"{v['engine.upstream.version']}-pyrovision.{v['engine.release']}"


def package_version(v):
    epoch = f"{v['engine.epoch']}:" if v.get("engine.epoch") else ""
    return f"{epoch}{v['engine.pkgver']}-{v['engine.pkgrel']}"


def want_pkgver(product):
    """The Arch pkgver for a product version: 0.2.0-rc.1 is 0.2.0rc.1 (pacman versions can't
    hold '-'; 0.2.0rc.1 sorts before 0.2.0)."""
    return (product or "").replace("-", "")


def last_release_tag(exclude=None):
    """The highest vX.Y.Z tag that is an ancestor of HEAD (None before the first release). `exclude`
    is a tag name or a set of them."""
    skip = {exclude} if isinstance(exclude, str) else set(exclude or ())
    tags = [t for t in git("tag", "--list", "v*", "--merged", "HEAD").split() if t not in skip]
    good = []
    for t in tags:
        try:
            good.append((semver_key(t[1:]), t))
        except Problem:
            pass
    return max(good)[1] if good else None


def previous_release_tag(tag=None):
    """The release before this one, for the notes: last_release_tag() without `tag` and without any
    v* tag on HEAD itself. On a tag run (release.yml) HEAD carries the tag being released, which is
    not its own previous release."""
    at_head = set(git("tag", "--points-at", "HEAD", "--list", "v*").split())
    return last_release_tag(exclude=at_head | ({tag} if tag else set()))


def last_installed_tag(exclude=None, pattern="pyrovision-*"):
    """The newest `pattern` tag that is an ancestor of HEAD. pyrovision-*: what an installed build was
    made from (docs/release.md); drop-*: a tester drop. None when there's none."""
    tags = git("tag", "--list", pattern, "--merged", "HEAD", "--sort=-creatordate").split()
    return next((t for t in tags if t != exclude), None)


def drop_tag_name(v, number):
    """A tester drop's tag: drop-<VERSION>-e<NN> (docs/design/release-json.md section 6)."""
    if not re.fullmatch(r"0[1-9]|[1-8][0-9]|9[0-8]", number):
        raise Problem(f"--drop {number}: a drop's number is two digits, 01 to 98")
    return f"drop-{v['product']}-e{number}"


SIGNATURE_STARTS = ("-----BEGIN SSH SIGNATURE-----", "-----BEGIN PGP SIGNATURE-----",
                    "-----BEGIN SIGNED MESSAGE-----")


def make_tag(tag, message, signed=True):
    """Create the annotated tag at HEAD: signed with `git tag -s` (key and format from git config:
    gpg.format, user.signingKey, gpg.ssh.defaultKeyCommand; no key path here, so a hardware key
    behind ssh-agent or gpg-agent works), or unsigned with --no-sign for tests. A signed tag that
    comes out without a signature is deleted and refused."""
    with tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False) as f:
        f.write(message)
    try:
        if signed:
            # Not captured: a hardware key asks for a touch (or gpg for a PIN) on this terminal
            r = subprocess.run(["git", "-C", REPO, "tag", "-s", tag, "-F", f.name, "HEAD"])
            if r.returncode != 0:
                raise Problem("git tag -s failed (above), so no tag was made. "
                              "Set up tag signing in git config first (docs/release.md, \"Signed tags\"), "
                              "or pass --unsigned for a test tag")
        else:
            # --no-sign: tag.gpgSign=true in someone's config must not sign a test tag
            git("tag", "-a", "--no-sign", tag, "-F", f.name, "HEAD")
    finally:
        os.unlink(f.name)
    if signed:
        body = git("cat-file", "tag", f"refs/tags/{tag}")
        if not any(line in SIGNATURE_STARTS for line in body.splitlines()):
            git("tag", "-d", tag)
            raise Problem(f"git tag -s made {tag} without a signature; deleted it")
        fmt = git("config", "--get", "gpg.format", check=False).strip() or "openpgp"
        if fmt != "ssh":
            print(f"warning: {tag} is signed with gpg.format={fmt}; the release pipeline checks SSH "
                  "signatures only (an allowed_signers file)", file=sys.stderr)


def play_codes(text=None):
    """[(versionCode, versionName, rest of the line)] of PLAY_CODES, in file order. Raises Problem
    on a malformed line, a code that isn't above the one before it, or no entry at all."""
    if text is None:
        text = read(PLAY_CODES)
    if text is None:
        raise Problem(f"{PLAY_CODES} is missing")
    out = []
    for n, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        m = re.fullmatch(r"([1-9]\d*)\s+(\S+)(?:\s+(.*))?", line)
        if not m or not SEMVER.match(m.group(2)):
            raise Problem(f"{PLAY_CODES}:{n}: expected '<versionCode> <versionName> [notes]', got {line!r}")
        code = int(m.group(1))
        if out and code <= out[-1][0]:
            raise Problem(f"{PLAY_CODES}:{n}: versionCode {code} is not above {out[-1][0]} on the line before")
        out.append((code, m.group(2), m.group(3) or ""))
    if not out:
        raise Problem(f"{PLAY_CODES} has no entry")
    return out


def play_check(tag=None):
    """Errors that refuse a Google Play upload of the tree: the release checks that need no
    history (VERSION and the TV versionName agree, the tag names VERSION) and a versionCode
    above every one Play has been given (D5: a fresh code for every upload)."""
    v = versions()
    errors = []
    if v["tv.versionName"] != v["product"]:
        errors.append(f"tv.versionName is {v['tv.versionName']!r}, VERSION is {v['product']!r}")
    if tag is not None and tag != f"v{v['product']}":
        errors.append(f"tag {tag} doesn't match VERSION {v['product']} (expected v{v['product']})")
    try:
        last = play_codes()[-1]
    except Problem as e:
        return v, [str(e)]
    if not isinstance(v["tv.versionCode"], int):
        errors.append(f"tv.versionCode not found in {TV_GRADLE}")
    elif v["tv.versionCode"] <= last[0]:
        errors.append(f"tv.versionCode {v['tv.versionCode']} is not above {last[0]} ({last[1]}), the last Play "
                      f"upload in {PLAY_CODES}; Play refuses a code it has seen (release.py bump raises it)")
    return v, errors


def _safe_codes():
    try:
        return play_codes()
    except Problem:
        return []


def changed(ref, paths):
    # Against the working tree, so `check` before committing a bump already sees it
    r = subprocess.run(["git", "-C", REPO, "diff", "--quiet", ref, "--", *paths])
    return r.returncode != 0


def site_commit_errors(text=None):
    """SITE_COMMIT is one line: a full 40-hex lower-case commit id and a newline (pv-release on the
    sign box also takes it without the newline; nothing else). `text`: bytes to check, else the file."""
    if text is None:
        path = os.path.join(REPO, SITE_COMMIT_FILE)
        if not os.path.lexists(path):
            return [f"{SITE_COMMIT_FILE} is missing (the pyrovision-site commit a release publishes)"]
        if os.path.islink(path) or os.access(path, os.X_OK):
            return [f"{SITE_COMMIT_FILE} must be a plain, non-executable file (pv-release refuses others)"]
        with open(path, "rb") as f:
            text = f.read()
    if not re.fullmatch(rb"[0-9a-f]{40}\n", text):
        return [f"{SITE_COMMIT_FILE}: not one line of 40 lower-case hex (a full pyrovision-site commit id)"]
    return []


def check(tag=None, drop=False):
    """`drop`: for `tag --drop`. A v* tag on HEAD itself is then not the last release: a tester drop
    may be cut from the commit of a public release of the same version."""
    v = versions()
    errors = []
    product = v["product"]
    if not product:
        errors.append(f"{VERSION_FILE} is missing or empty")
    elif not SEMVER.match(product):
        errors.append(f"{VERSION_FILE}: {product!r} is not X.Y.Z or X.Y.Z-pre")

    for key in [k for k in v if k.startswith("host.")] + ["tv.versionName"]:
        if v[key] != product:
            errors.append(f"{key} is {v[key]!r}, VERSION is {product!r}")
    if not isinstance(v["tv.versionCode"], int) or v["tv.versionCode"] < 1:
        errors.append(f"tv.versionCode not found or not a positive integer in {TV_GRADLE}")
    # Equal is fine (the tree of the last upload); below means a code Play has seen comes back
    try:
        last = play_codes()[-1]
        if isinstance(v["tv.versionCode"], int) and v["tv.versionCode"] < last[0]:
            errors.append(f"tv.versionCode {v['tv.versionCode']} is below {last[0]} ({last[1]}), the last Play "
                          f"upload in {PLAY_CODES}")
    except Problem as e:
        errors.append(str(e))

    errors += site_commit_errors()

    if not re.fullmatch(r"[0-9a-f]{40}", v["engine.upstream.commit"] or ""):
        errors.append(f"{ENGINE_UPSTREAM}: commit is not a full 40-hex SHA")
    if not re.fullmatch(r"[1-9]\d*", v["engine.release"] or ""):
        errors.append(f"{ENGINE_UPSTREAM}: release {v['engine.release']!r} is not a positive integer")
    want = want_pkgver(product)
    if v["engine.pkgver"] != want:
        errors.append(f"{PKGBUILD}: pkgver is {v['engine.pkgver']!r}, {VERSION_FILE} says {want!r}")
    if v["engine.epoch"] != "2":
        errors.append(f"{PKGBUILD}: epoch is {v['engine.epoch']!r}; it must stay 2 (the engine-only package "
                      "was 1:2.0.2..., which every product version has to sort above)")

    if tag is not None and product and tag != f"v{product}":
        errors.append(f"tag {tag} doesn't match VERSION {product} (expected v{product})")

    prev = previous_release_tag() if drop else last_release_tag(exclude=tag)
    if prev:
        p = versions(prev)
        if product and p["product"] and SEMVER.match(product) and SEMVER.match(p["product"]) \
                and semver_key(product) <= semver_key(p["product"]):
            errors.append(f"VERSION {product} is not newer than the last release {prev}")
        if isinstance(v["tv.versionCode"], int) and isinstance(p["tv.versionCode"], int) \
                and v["tv.versionCode"] <= p["tv.versionCode"]:
            errors.append(f"tv.versionCode {v['tv.versionCode']} is not above {p['tv.versionCode']} of {prev}; "
                          "stores refuse a code they have seen")
    # What went out to anyone counts: a public release, an installed build's tag or a tester drop
    went_out = (prev, last_installed_tag(exclude=tag), last_installed_tag(exclude=tag, pattern="drop-*"))
    for ref in dict.fromkeys(filter(None, went_out)):
        p = versions(ref)
        same_engine = (v["engine.upstream.commit"], v["engine.release"]) == (p["engine.upstream.commit"], p["engine.release"])
        if same_engine and changed(ref, ENGINE_SOURCE_PATHS):
            errors.append(f"engine/patches or engine/UPSTREAM changed since {ref} but the engine is still "
                          f"pyrovision.{v['engine.release']}: bump release in {ENGINE_UPSTREAM}")
        elif package_version(v) == package_version(p) and changed(ref, PACKAGE_PATHS):
            errors.append(f"the package changed since {ref} but is still {package_version(v)}: "
                          f"bump VERSION or pkgrel in {PKGBUILD}")
    return v, prev, errors


def tv_pyrowave_pins(text):
    """The TV PyroWave library's upstream pins in build-pyrowave.sh: {KEY: commit}."""
    found = dict(re.findall(r"^([A-Z_]+_COMMIT)=([0-9a-f]{40})$", text or "", re.M))
    return {k: found[k] for k in TV_PYROWAVE_PINS if k in found}


def notes(v, prev):
    lines = [f"Pyrovision {v['product']}", ""]
    lines.append(f"Host    {v['host.tauri']} (deb, rpm, AppImage)")
    tv_up = {}
    for line in (read(TV_UPSTREAM) or "").splitlines():
        k, sep, val = line.partition(":")
        if sep and k.strip() in ("Upstream", "Tag", "Commit"):
            tv_up[k.strip()] = (val.split() or [''])[0]
    lines.append(f"TV      versionName {v['tv.versionName']}, versionCode {v['tv.versionCode']}")
    lines.append(f"        moonlight-android {tv_up.get('Tag', '?')} {tv_up.get('Commit', '?')} "
                 "(vendored in tv/, submodules in tv/UPSTREAM)")
    tv_pins = tv_pyrowave_pins(read(TV_PYROWAVE_BUILD))
    if len(tv_pins) == len(TV_PYROWAVE_PINS):
        lines.append(f"        PyroWave library: pyrowave {tv_pins['PYROWAVE_COMMIT']} "
                     "+ the patches in tv/tools/pyrowave/patches/series, "
                     f"shader modules of {tv_pins['PYROWAVE_IDWT_FIX_COMMIT'][:7]} and "
                     f"{tv_pins['PYROWAVE_DEQUANT_FIX_COMMIT'][:7]};")
        lines.append(f"        Granite {tv_pins['GRANITE_COMMIT']}, volk {tv_pins['VOLK_COMMIT'][:7]}, "
                     f"Vulkan-Headers {tv_pins['VULKAN_HEADERS_COMMIT'][:7]} ({TV_PYROWAVE_BUILD})")
    else:
        # The corresponding-source statement would be wrong: fail the notes (and the release)
        missing = ", ".join(k for k in TV_PYROWAVE_PINS if k not in tv_pins)
        raise SystemExit(f"release.py notes: {TV_PYROWAVE_BUILD} has no {missing} line (KEY=<40 hex>): "
                         "the TV PyroWave library's pins can't be named")
    lines.append(f"Engine  {engine_version(v)}")
    lines.append(f"        Vibepollo {v['engine.upstream.commit']} ({v['engine.upstream.repo']})")
    patches = sorted(f for f in os.listdir(os.path.join(REPO, "engine/patches")) if f.endswith(".patch"))
    lines.append(f"        + {len(patches)} patches in engine/patches ({patches[0][:4]}..{patches[-1][:4]})"
                 if patches else "        no patches")
    vendor = read(PYROWAVE_VENDOR)
    pins = re.findall(r"^(pyrowave|Granite|volk|vulkan-headers):\s+([0-9a-f]{40})", vendor or "", re.M)
    if pins:
        for name, sha in pins:
            lines.append(f"        {name} {sha} (vendored in Vibepollo third-party/pyrowave)")
    else:
        lines.append("        PyroWave, Granite, volk: vendored in Vibepollo at that commit, "
                     "third-party/pyrowave/VENDOR.txt")
    lines.append(f"Arch    pyrovision {package_version(v)}")
    lines.append("")
    lines.append(f"Previous release: {prev or 'none'}")
    lines.append("Corresponding source: this tag, plus the two source bundles the release workflow")
    lines.append("builds: the engine's (pyrovision-engine-...-source.tar.zst) and the TV PyroWave")
    lines.append(f"library's (pyrovision-tv-pyrowave-{v['product']}-source.tar.zst); docs/release.md.")
    return "\n".join(lines) + "\n"


def host_licence_name(version):
    """The Host licence's release file name: says whose licence it is, as the other release
    files say their component (pyrovision-tv-..., pyrovision-engine-...)."""
    return f"pyrovision-host-{version}-LICENSE.txt"


def _host_licence(ref):
    version = versions(ref)["product"]
    if not version:
        raise Problem(f"no {VERSION_FILE} at {ref}")
    text = read_bytes(HOST_LICENSE, ref)
    if not text:
        raise Problem(f"no {HOST_LICENSE} at {ref}")
    return host_licence_name(version), text


def write_host_licence(folder, ref="HEAD"):
    """Write host/app/LICENSE at ref into folder under its release name; returns the name."""
    name, text = _host_licence(ref)
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, name), "wb") as f:
        f.write(text)
    return name


def check_host_licence(folder, sums=None, ref="HEAD"):
    """Errors: the Host licence file is missing from folder, differs from host/app/LICENSE at
    ref, or (with sums, a sha256sum list) isn't listed there with its sha256."""
    name, text = _host_licence(ref)
    path = os.path.join(folder, name)
    try:
        with open(path, "rb") as f:
            have = f.read()
    except FileNotFoundError:
        return [f"{name} is missing from {folder}"]
    errors = []
    if have != text:
        errors.append(f"{name} differs from {HOST_LICENSE} at {ref}")
    if sums is not None:
        want = hashlib.sha256(have).hexdigest()
        listed = []
        try:
            with open(sums, encoding="utf-8") as f:
                for line in f:
                    m = re.match(r"^([0-9a-f]{64}) [ *](.+)$", line.rstrip("\n"))
                    if m and m.group(2) == name:
                        listed.append(m.group(1))
        except FileNotFoundError:
            return errors + [f"no checksum list {sums}"]
        if not listed:
            errors.append(f"{name} is not listed in {sums}")
        elif listed != [want]:
            errors.append(f"{name}'s sha256 in {sums} is not the file's")
    return errors


def source_archive_name(version):
    """The source archive's release file name and its one top folder, as release.yml makes them."""
    return f"pyrovision-{version}-source.tar.gz", f"pyrovision-{version}"


def check_source_archive(folder, ref="HEAD", work=None):
    """Errors, before a release page gets the archive (docs/release.md, "Publish the release"):
    pyrovision-X.Y.Z-source.tar.gz (VERSION at ref) is missing from folder, holds no
    host/app/LICENSE identical to ref's, or fails scripts/public-export.py check-archive (exactly
    ref's public snapshot, as `archive` makes it from ref) or check-source (ref's published paths
    clean). The export script is private: this runs from a private checkout that has ref."""
    sha = git("rev-parse", "--verify", f"{ref}^{{commit}}").strip()
    version = versions(sha)["product"]
    if not version:
        raise Problem(f"no {VERSION_FILE} at {ref}")
    name, prefix = source_archive_name(version)
    path = os.path.join(folder, name)
    if not os.path.isfile(path):
        return [f"{name} is missing from {folder}"]
    export = os.path.join(REPO, "scripts", "public-export.py")
    if not os.path.isfile(export):
        raise Problem("scripts/public-export.py isn't in this checkout: run this from a private one")
    errors = []
    licence = read_bytes(HOST_LICENSE, sha)
    try:
        with tarfile.open(path, "r:gz") as tar:
            member = tar.getmember(f"{prefix}/{HOST_LICENSE}")
            have = tar.extractfile(member).read() if member.isfile() else None
    except KeyError:
        have = None
    except (OSError, EOFError, tarfile.TarError) as e:
        return [f"{name} can't be read as a tar.gz ({type(e).__name__})"]
    if have is None:
        errors.append(f"{name} holds no {prefix}/{HOST_LICENSE}")
    elif have != licence:
        errors.append(f"{name}'s {HOST_LICENSE} differs from {ref}'s")
    extra = ["--work", work] if work else []
    for what, args in (("check-archive", [path, "--prefix", prefix]), ("check-source", [])):
        r = subprocess.run([sys.executable, export, what, *args, "--ref", sha, *extra])
        if r.returncode != 0:
            errors.append(f"public-export.py {what} failed for {name} at {ref} (exit {r.returncode})")
    return errors


def sub_once(text, pattern, repl, what, count=1, flags=re.M):
    new, n = re.subn(pattern, repl, text, count=count, flags=flags)
    if n != count:
        raise Problem(f"couldn't update {what} (pattern matched {n} times, expected {count})")
    return new


def write(path, text):
    with open(os.path.join(REPO, path), "w", encoding="utf-8") as f:
        f.write(text)


def bump(new, tv_code=None):
    if not SEMVER.match(new):
        raise Problem(f"{new!r} is not X.Y.Z or X.Y.Z-pre")
    v = versions()
    old = v["product"]
    write(VERSION_FILE, new + "\n")
    q = re.escape
    write(TAURI_CONF, sub_once(read(TAURI_CONF), r'^(  "version": )"[^"]*"', rf'\g<1>"{new}"', TAURI_CONF))
    write(PACKAGE_JSON, sub_once(read(PACKAGE_JSON), r'^(  "version": )"[^"]*"', rf'\g<1>"{new}"', PACKAGE_JSON))
    lock = read(PACKAGE_LOCK)
    lock = sub_once(lock, r'^(  "version": )"[^"]*"', rf'\g<1>"{new}"', PACKAGE_LOCK)
    lock = sub_once(lock, r'^(    "": \{\n      "name": "pyrovision-host",\n      "version": )"[^"]*"',
                    rf'\g<1>"{new}"', PACKAGE_LOCK + ' packages[""]')
    write(PACKAGE_LOCK, lock)
    write(CARGO_TOML, sub_once(read(CARGO_TOML), r'(\[workspace\.package\]\n(?:[^\[\n].*\n)*?version = )"[^"]*"',
                               rf'\g<1>"{new}"', CARGO_TOML))
    clock = read(CARGO_LOCK)
    for crate in HOST_CRATES:
        clock = sub_once(clock, rf'^(name = "{q(crate)}"\nversion = )"[^"]*"', rf'\g<1>"{new}"', f"{CARGO_LOCK} {crate}")
    write(CARGO_LOCK, clock)
    if fuzz := read(FUZZ_LOCK):
        write(FUZZ_LOCK, sub_once(fuzz, r'^(name = "pyrovision-host-core"\nversion = )"[^"]*"', rf'\g<1>"{new}"', FUZZ_LOCK))
    gradle = read(TV_GRADLE)
    code = tv_code if tv_code is not None else v["tv.versionCode"] + 1
    if code <= v["tv.versionCode"]:
        raise Problem(f"--tv-code {code} is not above the current {v['tv.versionCode']}")
    gradle = sub_once(gradle, r'^(\s*versionName\s+)"[^"]*"', rf'\g<1>"{new}"', TV_GRADLE + " versionName")
    gradle = sub_once(gradle, r"^(\s*versionCode\s*=?\s*)\d+", rf"\g<1>{code}", TV_GRADLE + " versionCode")
    write(TV_GRADLE, gradle)
    pkgver = want_pkgver(new)
    pkgbuild = sub_once(read(PKGBUILD), r"^pkgver=.*$", f"pkgver={pkgver}", PKGBUILD + " pkgver")
    pkgbuild = sub_once(pkgbuild, r"^pkgrel=.*$", "pkgrel=1", PKGBUILD + " pkgrel")
    write(PKGBUILD, pkgbuild)
    print(f"Version {old} -> {new}; TV versionCode {v['tv.versionCode']} -> {code}; packages {pkgver}-1.")
    print("Engine release numbers are not changed by this; check them with `scripts/release.py check`.")


def report(v, prev, errors):
    print(f"Product {v['product']}  Host {v['host.tauri']}  TV {v['tv.versionName']} ({v['tv.versionCode']})  "
          f"Engine {engine_version(v)}  Packages {package_version(v)}")
    print(f"Last release tag: {prev or 'none'}")
    for e in errors:
        print(f"::error::{e}")
    print("Versions OK" if not errors else f"{len(errors)} version problem(s)")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check")
    c.add_argument("--tag")
    b = sub.add_parser("bump")
    b.add_argument("version")
    b.add_argument("--tv-code", type=int)
    pc = sub.add_parser("play-check")
    pc.add_argument("--tag")
    n = sub.add_parser("notes")
    n.add_argument("--tag")
    t = sub.add_parser("tag")
    t.add_argument("--dry-run", action="store_true")
    t.add_argument("--drop", metavar="NN", help="a tester drop: drop-X.Y.Z-eNN, NN 01 to 98")
    t.add_argument("--unsigned", action="store_true",
                   help="an unsigned annotated tag, for tests only: the release pipeline refuses it")
    hl = sub.add_parser("host-licence")
    hl.add_argument("folder")
    hl.add_argument("--check", action="store_true")
    hl.add_argument("--sums")
    hl.add_argument("--ref", default="HEAD")
    sa = sub.add_parser("source-archive")
    sa.add_argument("folder")
    sa.add_argument("--check", action="store_true", required=True)
    sa.add_argument("--ref", default="HEAD")
    sa.add_argument("--work", help="the export's work folder (default: its own)")
    args = ap.parse_args()
    try:
        if args.cmd == "source-archive":
            errors = check_source_archive(args.folder, args.ref, args.work)
            for e in errors:
                print(f"::error::{e}")
            if not errors:
                name, _ = source_archive_name(versions(args.ref)["product"])
                print(f"{name}: {args.ref}'s public snapshot with {HOST_LICENSE}; "
                      "check-archive and check-source passed")
            return 1 if errors else 0
        if args.cmd == "host-licence":
            if not args.check:
                if args.sums:
                    raise Problem("--sums goes with --check")
                print(write_host_licence(args.folder, args.ref))
                return 0
            errors = check_host_licence(args.folder, args.sums, args.ref)
            for e in errors:
                print(f"::error::{e}")
            if not errors:
                print(f"{host_licence_name(versions(args.ref)['product'])}: identical to "
                      f"{HOST_LICENSE} at {args.ref}" + (", sha256 listed" if args.sums else ""))
            return 1 if errors else 0
        if args.cmd == "bump":
            bump(args.version, args.tv_code)
            return 0
        if args.cmd == "check":
            v, prev, errors = check(args.tag)
            report(v, prev, errors)
            return 1 if errors else 0
        if args.cmd == "play-check":
            v, errors = play_check(args.tag)
            codes = _safe_codes()
            last = f"{codes[-1][0]} ({codes[-1][1]})" if codes else "none"
            print(f"TV {v['tv.versionName']} ({v['tv.versionCode']}); last Play upload: {last}")
            for e in errors:
                print(f"::error::{e}")
            print("Play upload OK" if not errors else f"{len(errors)} Play upload problem(s)")
            return 1 if errors else 0
        if args.cmd == "notes":
            v, _, _ = check()
            sys.stdout.write(notes(v, previous_release_tag(args.tag)))
            return 0
        # tag
        v, prev, errors = check(drop=args.drop is not None)
        report(v, prev, errors)
        if errors:
            return 1
        tag = drop_tag_name(v, args.drop) if args.drop is not None else f"v{v['product']}"
        if git("status", "--porcelain", "--untracked-files=no").strip():
            raise Problem("the working tree has uncommitted changes; commit them first")
        if git("rev-parse", "-q", "--verify", f"refs/tags/{tag}", check=False).strip():
            raise Problem(f"tag {tag} already exists")
        message = notes(v, prev)
        head = git("rev-parse", "HEAD").strip()
        kind = "unsigned annotated" if args.unsigned else "signed"
        if args.dry_run:
            print(f"--- would tag {head[:12]} as {tag} ({kind}) with:\n{message}---")
            return 0
        make_tag(tag, message, signed=not args.unsigned)
        print(f"Created {kind} tag {tag} at {head[:12]}. Nothing was pushed.")
        if args.unsigned:
            print("warning: an unsigned tag is for tests only. Don't push it: a pushed v* tag starts "
                  "release.yml, which checks no signature yet (only the planned release pipeline refuses "
                  f"an unsigned tag). Delete it with: git tag -d {tag}")
        elif tag.startswith("v"):
            print(f"To publish it (this starts the release workflow): git push origin {tag}")
        else:
            print(f"To publish it: git push origin {tag}")
        return 0
    except Problem as e:
        print(f"error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
