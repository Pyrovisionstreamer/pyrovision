#!/usr/bin/env python3
"""Pyrovision Host's third-party notices, made offline from its lock files.

    scripts/host-notices.py              write host/app/THIRD-PARTY-NOTICES
    scripts/host-notices.py --check      exit 1 if that file is not what the inputs give
    scripts/host-notices.py --output F   write F instead (- for stdout)

Nothing is downloaded. The inputs, all local:
- Rust crates: the normal and build dependencies of the host/app workspace for --target
  (x86_64-unknown-linux-gnu, the deb/rpm/AppImage/Arch builds), resolved by
  `cargo metadata --offline --locked`. The crates must be in Cargo's registry
  (~/.cargo/registry, after `cargo fetch --locked` or any build); each crate's own licence
  files are used.
- npm packages: the packages host/app/package-lock.json does not mark as dev (what the
  built frontend bundles, the Outfit font among them), plus Vite, whose module-preload
  helper is in the bundle; the texts from host/app/node_modules (after `npm ci`).

For a component offered under a choice of licences ("MIT OR Apache-2.0") the first licence
in PREFERENCE that it ships a text for is used. A crate that ships no text at all for a
licence without a copyright line (Apache-2.0, MPL-2.0, ...) gets the standard text other
crates in the build ship; a crate whose repository's licence file is kept in REPOSITORY_TEXTS
(for the commit it was published from) gets that; one without any usable text is listed with
what its manifest says.
Identical texts are printed once, after the list of every component that uses them.
The output depends only on the lock files and the published packages, so CI can run
--check (host-app.yml, release.yml) and the Arch package installs the committed file.
"""

import argparse
import difflib
import functools
import json
import os
import re
import shutil
import subprocess
import sys

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
APP = os.path.join(REPO, "host", "app")
DEFAULT_OUTPUT = os.path.join(APP, "THIRD-PARTY-NOTICES")
DEFAULT_TARGET = "x86_64-unknown-linux-gnu"

# The licence used when a component offers a choice: fewest conditions first
PREFERENCE = [
    "MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "ISC", "Zlib", "0BSD", "MIT-0",
    "Unlicense", "CC0-1.0", "BSL-1.0", "Unicode-3.0", "Unicode-DFS-2016",
    "Apache-2.0 WITH LLVM-exception", "MPL-2.0", "CDLA-Permissive-2.0", "OFL-1.1",
]
# Texts that carry no copyright line, so any copy of them is the licence
STANDARD = {"Apache-2.0", "MPL-2.0", "BSL-1.0", "Unlicense", "CC0-1.0", "CDLA-Permissive-2.0"}

# devDependencies whose code ends up in the built frontend, and what of their licence applies
BUNDLED_DEV = {
    "vite": ("# Licenses of bundled dependencies",
             "Vite's own licence only: the frontend bundle contains Vite's module-preload "
             "helper; the dependencies Vite itself bundles stay in the build tool."),
}

# Licence texts kept here for crates that publish none in the package, copied from their
# repository at the commit the published crates were made from (.cargo_vcs_info.json).
# Used only while a package's recorded commit is that one; another commit leaves it
# without a text until its repository's file is checked and this entry updated.
# repository (lower case, no .git) -> (licence, file, commit, text)
REPOSITORY_TEXTS = {
    "https://github.com/openbytedev/dlopen2": ("MIT", "LICENSE", "cc80e4a0a90d499b677fdf7743699b4b3a43a989", """\
MIT License

Copyright (c) 2017 Szymon Wieloch
Copyright (C) 2019 Ahmed Masud <ahmed.masud@saf.ai>
Copyright (C) 2022 OpenByte <development.openbyte@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""),
}

LICENCE_NAME = re.compile(r"(?i)^(licen[cs]e|copying|notice|copyright|unlicense)")
# LICENSE, LICENSE-MIT, LICENSE_APACHE-2.0.md, COPYING, UNLICENSE, ...: a licence of the
# component itself. Other names (NOTICE, COPYRIGHT, LICENSE-THIRD-PARTY, LICENSE-BoringSSL)
# are extras, always included.
PRIMARY = re.compile(
    r"(?i)^(?:(?:licen[cs]e|copying)(?:[-_.](?P<id>mit|apache|apache-2\.0|"
    r"apache-2\.0_with_llvm-exception|bsd|bsd-3-clause|isc|zlib|0bsd|boost|unicode|unlicense))?"
    r"|(?P<unl>unlicense))(?:\.md|\.txt)?$")
NAME_IDS = {
    "mit": {"MIT"}, "apache": {"Apache-2.0"}, "apache-2.0": {"Apache-2.0"},
    "apache-2.0_with_llvm-exception": {"Apache-2.0 WITH LLVM-exception"},
    "bsd": {"BSD-3-Clause", "BSD-2-Clause"}, "bsd-3-clause": {"BSD-3-Clause"}, "isc": {"ISC"},
    "zlib": {"Zlib"}, "0bsd": {"0BSD"}, "boost": {"BSL-1.0"},
    "unicode": {"Unicode-3.0", "Unicode-DFS-2016"}, "unlicense": {"Unlicense"},
}


def content_ids(text):
    """The licences a text contains, from phrases each licence has."""
    # Some packages ship the text as a source comment ("// Permission to use, ...")
    t = " ".join(re.sub(r"^\s*(?://+|#+|/?\*+/?|;+)", "", line) for line in text.split("\n"))
    t = " ".join(t.split())
    ids = set()
    if "Apache License" in t and "Version 2.0" in t:
        ids.add("Apache-2.0")
        if "LLVM Exceptions" in t:
            ids.add("Apache-2.0 WITH LLVM-exception")
    if "MIT No Attribution" in t:
        ids.add("MIT-0")
    elif "Permission is hereby granted, free of charge" in t:
        ids.add("MIT")
    if "Redistribution and use in source and binary forms" in t:
        ids.add("BSD-3-Clause" if re.search(r"Neither the name|endorse or promote", t) else "BSD-2-Clause")
    if "Permission to use, copy, modify, and/or distribute this software" in t:
        ids.add("ISC" if "provided that the above copyright notice" in t else "0BSD")
    if "This is free and unencumbered software released into the public domain" in t:
        ids.add("Unlicense")
    if re.search(r"Mozilla Public License,? [Vv]ersion 2\.0", t):
        ids.add("MPL-2.0")
    if "Boost Software License" in t:
        ids.add("BSL-1.0")
    if re.search(r"This software is provided ['‘]as-is['’]", t):
        ids.add("Zlib")
    if "UNICODE LICENSE V3" in t:
        ids.add("Unicode-3.0")
    if "UNICODE, INC. LICENSE AGREEMENT" in t:
        ids.add("Unicode-DFS-2016")
    if "Community Data License Agreement" in t and "Permissive" in t:
        ids.add("CDLA-Permissive-2.0")
    if "CC0 1.0 Universal" in t:
        ids.add("CC0-1.0")
    if "SIL OPEN FONT LICENSE" in t.upper() and "Version 1.1" in t:
        ids.add("OFL-1.1")
    return ids


# --- SPDX expressions, as a list of alternatives (each a set of licences that all apply) ---

def alternatives(expr):
    tokens = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def take():
        nonlocal pos
        if pos >= len(tokens):
            raise ValueError(f"can't parse licence expression {expr!r}")
        pos += 1
        return tokens[pos - 1]

    def atom():
        if peek() == "(":
            take()
            r = disjunction()
            if take() != ")":
                raise ValueError(expr)
            return r
        lic = take()
        if peek() == "WITH":
            take()
            lic = f"{lic} WITH {take()}"
        return [frozenset([lic])]

    def conjunction():
        r = atom()
        while peek() == "AND":
            take()
            right = atom()
            r = [a | b for a in r for b in right]
        return r

    def disjunction():
        r = conjunction()
        while peek() == "OR":
            take()
            r = r + conjunction()
        return r

    result = disjunction()
    if pos != len(tokens):
        raise ValueError(f"can't parse licence expression {expr!r}")
    return result


def rank(lic):
    return PREFERENCE.index(lic) if lic in PREFERENCE else len(PREFERENCE)


# --- Texts ---

def normalise(text):
    text = text.lstrip("﻿").replace("\r\n", "\n").replace("\r", "\n")
    lines = [line.rstrip() for line in text.split("\n")]
    while lines and not lines[0]:
        lines.pop(0)
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(lines) + "\n"


def read(path):
    with open(path, "rb") as f:
        return normalise(f.read().decode("utf-8", errors="replace"))


class Component:
    def __init__(self, kind, name, version, declared, directory, note=""):
        self.kind = kind          # "crate" or "npm"
        self.name = name
        self.version = version
        self.declared = declared  # the licence expression the manifest gives
        self.directory = directory
        self.note = note
        self.used = ""            # the licence(s) used, e.g. "MIT"
        self.texts = []           # [(file label, normalised text)]
        self.missing = ""         # why a text is missing
        self.repository = ""
        self.authors = []
        self.cut = None           # licence text after this line doesn't apply (BUNDLED_DEV)

    @property
    def label(self):
        return f"{self.name} {self.version}"


@functools.lru_cache(maxsize=None)
def licence_files(directory, cut=None):
    """[(name, text, ids, primary)] for the licence-like files in a package directory."""
    out = []
    for f in sorted(os.listdir(directory)):
        path = os.path.join(directory, f)
        if not os.path.isfile(path) or not LICENCE_NAME.match(f) or f.lower().endswith(".spdx"):
            continue
        text = read(path)
        if cut and cut in text:
            text = normalise(text.split(cut, 1)[0])
        m = PRIMARY.match(f)
        if m:
            key = (m.group("id") or m.group("unl") or "").lower()
            ids = set(NAME_IDS.get(key, set())) or content_ids(text)
            if key and NAME_IDS.get(key) and len(NAME_IDS[key]) > 1:
                ids = (content_ids(text) & NAME_IDS[key]) or NAME_IDS[key]
            out.append((f, text, ids, True))
        else:
            out.append((f, text, content_ids(text), False))
    return out


def choose(component, borrow, cut=None):
    """Pick the licence used and the texts to print for one component."""
    files = licence_files(component.directory, cut) if component.directory else []
    try:
        alts = alternatives(component.declared) if component.declared else []
    except ValueError:
        alts = []
    declared_ids = set().union(*alts) if alts else set()

    def trusted(f, ids, primary):
        # A plain LICENSE/COPYING whose text the phrases don't place among the licences the
        # manifest names is taken to be those licences
        plain = primary and not (PRIMARY.match(f).group("id") or PRIMARY.match(f).group("unl"))
        if plain and not ids & declared_ids:
            return set(declared_ids)
        return ids or (set(declared_ids) if primary else set())

    files = [(f, t, trusted(f, ids, p), p) for f, t, ids, p in files]
    extras = [x for x in files if not x[3]]
    have = set().union(*(x[2] for x in files)) if files else set()

    if not alts:
        component.used = component.declared or "unknown"
        component.texts = [(f, t) for f, t, _, _ in files]
        if not files:
            component.missing = "no licence file in the package"
        return
    ordered = sorted(alts, key=lambda a: (sum(rank(x) for x in a), sorted(a)))
    # The alternative with the fewest licences lacking any text, then the fewest borrowed
    # texts, then the preferred licences
    best = min(ordered, key=lambda a: (sum(1 for x in a - have if borrow(component, x) is None),
                                       len(a - have), ordered.index(a)))
    component.used = " AND ".join(sorted(best, key=rank))
    chosen = [(f, t) for f, t, ids, p in files if p and ids & best]
    chosen += [(f, t) for f, t, _, _ in extras]
    lacking = []
    for lic in sorted(best - have, key=rank):
        b = borrow(component, lic)
        if b:
            chosen.append(b)
        else:
            lacking.append(lic)
    if lacking:
        component.missing = (f"no {' or '.join(lacking)} text in the package or its repository's other "
                             f"packages; its manifest names {component.declared}")
    component.texts = chosen


def borrower(components, standard):
    """borrow(component, licence): a text for a licence the component ships none of: the
    licence file of another package from the same repository, or a STANDARD text."""
    by_repo = {}
    for c in components:
        if c.repository:
            by_repo.setdefault(c.repository.rstrip("/").removesuffix(".git").lower(), []).append(c)

    def borrow(component, lic):
        repo = (component.repository or "").rstrip("/").removesuffix(".git").lower()
        for sib in sorted(by_repo.get(repo, []), key=lambda c: (c.name, c.version)):
            if sib is component or not sib.directory:
                continue
            for f, t, ids, primary in licence_files(sib.directory):
                if primary and ids == {lic}:
                    return (f"{f} of {sib.label}, from the same repository; this package ships none", t)
        kept = REPOSITORY_TEXTS.get(repo)
        if kept and kept[0] == lic and vcs_commit(component.directory) == kept[2]:
            name = repo.removeprefix("https://")
            return (f"{kept[1]} of {name} at commit {kept[2][:8]}, the commit this package was "
                    "published from; this package ships none", normalise(kept[3]))
        if lic in standard:
            return (f"standard {lic} text; this package ships none", standard[lic])
        return None

    return borrow


def vcs_commit(directory):
    """The git commit a crate was published from (Cargo's .cargo_vcs_info.json), or None."""
    try:
        with open(os.path.join(directory or "", ".cargo_vcs_info.json"), encoding="utf-8") as f:
            return json.load(f).get("git", {}).get("sha1")
    except (OSError, ValueError, AttributeError):
        return None


def standard_texts(components):
    """The most common single-licence copy of each STANDARD text among the components."""
    seen = {}
    for c in components:
        if not c.directory:
            continue
        for f, t, ids, primary in licence_files(c.directory):
            if primary and len(ids) == 1 and next(iter(ids)) in STANDARD:
                seen.setdefault(next(iter(ids)), {}).setdefault(t, 0)
                seen[next(iter(ids))][t] += 1
    return {lic: sorted(texts.items(), key=lambda kv: (-kv[1], kv[0]))[0][0] for lic, texts in seen.items()}


# --- Inputs ---

def cargo():
    for c in (os.environ.get("CARGO"), shutil.which("cargo"), os.path.expanduser("~/.cargo/bin/cargo")):
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    sys.exit("error: cargo not found (set CARGO)")


def crates(app, target):
    cmd = [cargo(), "metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", target]
    try:
        out = subprocess.run(cmd, cwd=app, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout
    except subprocess.CalledProcessError as e:
        sys.exit(f"error: {' '.join(cmd)} failed (are the crates fetched? `cargo fetch --locked`):\n"
                 + e.stderr.decode(errors="replace"))
    meta = json.loads(out)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    seen, stack = set(), list(members)
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        for dep in nodes[i]["deps"]:
            if any(k["kind"] != "dev" for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    out = []
    for i in sorted(seen - members, key=lambda i: (packages[i]["name"], packages[i]["version"])):
        p = packages[i]
        declared = p.get("license") or ""
        if not declared and p.get("license_file"):
            declared = f"see {p['license_file']}"
        c = Component("crate", p["name"], p["version"], declared, os.path.dirname(p["manifest_path"]))
        c.authors = p.get("authors") or []
        c.repository = p.get("repository") or ""
        out.append(c)
    return out


def npm_packages(app):
    with open(os.path.join(app, "package-lock.json"), encoding="utf-8") as f:
        lock = json.load(f)
    out = []
    for path, p in sorted(lock.get("packages", {}).items()):
        if not path.startswith("node_modules/"):
            continue
        name = path[len("node_modules/"):].split("/node_modules/")[-1]
        bundled_dev = name in BUNDLED_DEV
        if p.get("dev") and not bundled_dev:
            continue
        directory = os.path.join(app, path)
        if not os.path.isdir(directory):
            sys.exit(f"error: {directory} is missing: run `npm ci` in host/app first")
        c = Component("npm", name, p.get("version", "?"), p.get("license", ""), directory,
                      BUNDLED_DEV[name][1] if bundled_dev else "")
        if bundled_dev:
            c.cut = BUNDLED_DEV[name][0]
        out.append(c)
    return out


# --- Output ---

def render(app, target):
    rust = crates(app, target)
    npm = npm_packages(app)
    borrow = borrower(rust + npm, standard_texts(rust + npm))
    for c in rust + npm:
        choose(c, borrow, c.cut)

    numbers, blocks = {}, []
    for c in rust + npm:
        c.refs = []
        for label, text in c.texts:
            if text not in numbers:
                numbers[text] = len(blocks) + 1
                blocks.append((text, []))
            n = numbers[text]
            blocks[n - 1][1].append(f"{c.label} ({label})")
            if n not in c.refs:
                c.refs.append(n)

    lines = [
        "Pyrovision Host: third-party notices",
        "====================================",
        "",
        "Pyrovision Host is free software under the GNU GPL version 3 only (LICENSE and NOTICE next",
        "to this file). The program and its built-in web frontend contain the third-party components",
        "below, each under its own licence. Where a component offers a choice of licences, \"used",
        "under\" names the one used here, and its text is the one the component ships. Identical",
        "texts are printed once, with every component that uses them.",
        "",
        f"Generated by scripts/host-notices.py from host/app/Cargo.lock (target {target}) and",
        "host/app/package-lock.json. Do not edit by hand: run the script after changing either.",
        "",
        f"Rust crates: {len(rust)}. npm packages: {len(npm)}. Licence texts: {len(blocks)}.",
        "",
    ]
    for title, group in (("Rust crates (crates.io)", rust), ("npm packages (the frontend bundle)", npm)):
        lines += [title, "-" * len(title), ""]
        for c in group:
            refs = ", ".join(f"[{n}]" for n in c.refs) or "-"
            used = "" if c.used == c.declared else f"; used under {c.used}"
            lines.append(f"{c.label}: {c.declared or 'no licence given'}{used}; text {refs}")
            if c.note:
                lines.append(f"    {c.note}")
            if c.missing:
                who = f" (authors: {', '.join(c.authors)})" if c.authors else ""
                lines.append(f"    No licence text: {c.missing}{who}.")
        lines.append("")
    lines += ["Licence texts", "-------------", ""]
    for n, (text, users) in enumerate(blocks, 1):
        lines.append("=" * 78)
        lines.append(f"[{n}] used by:")
        for u in users:
            lines.append(f"    {u}")
        lines.append("=" * 78)
        lines.append("")
        lines.append(text.rstrip("\n"))
        lines.append("")
    missing = [c.label for c in rust + npm if c.missing]
    return "\n".join(lines).rstrip("\n") + "\n", missing


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="fail if the output file is out of date")
    ap.add_argument("--output", default=DEFAULT_OUTPUT, help="the file to write or check (- for stdout)")
    ap.add_argument("--target", default=DEFAULT_TARGET, help="the Rust target the crates are resolved for")
    ap.add_argument("--app-dir", default=APP, help="the Host workspace (host/app)")
    args = ap.parse_args()

    text, missing = render(os.path.abspath(args.app_dir), args.target)
    if missing:
        print(f"note: no licence text for {len(missing)} package(s): {', '.join(missing)} "
              "(listed in the file with their manifest's licence)", file=sys.stderr)
    if args.output == "-":
        sys.stdout.write(text)
        return 0
    rel = os.path.relpath(args.output, REPO)
    if args.check:
        try:
            with open(args.output, encoding="utf-8") as f:
                current = f.read()
        except FileNotFoundError:
            current = ""
        if current == text:
            print(f"{rel} is up to date")
            return 0
        diff = list(difflib.unified_diff(current.splitlines(), text.splitlines(), rel, "generated", lineterm="", n=1))
        print("\n".join(diff[:60]))
        cmd = "scripts/host-notices.py"
        if args.target != DEFAULT_TARGET:
            cmd += f" --target {args.target}"
        if os.path.abspath(args.output) != os.path.abspath(DEFAULT_OUTPUT):
            cmd += f" --output {rel}"
        print(f"::error::{rel} is out of date: run {cmd} and commit it")
        return 1
    with open(args.output, "w", encoding="utf-8") as f:
        f.write(text)
    print(f"wrote {rel} ({len(text.encode())} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
