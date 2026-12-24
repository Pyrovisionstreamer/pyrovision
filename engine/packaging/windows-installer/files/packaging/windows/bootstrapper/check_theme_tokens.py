#!/usr/bin/env python3
"""Pyrovision theme check for the Windows setup/uninstall EXE (python3, no dependencies).

1. No colour literal in the bootstrapper's C# outside PyrovisionTheme.cs: no #RRGGBB or
   #AARRGGBB, no Color.FromRgb/FromArgb/FromScRgb with numbers, no Brushes.<Name> or
   Colors.<Name> other than Transparent, no ColorConverter/BrushConverter strings.
2. Every palette value in PyrovisionTheme.cs (Hex("#...")) is a Pyrovision design token, read
   from docs/design/ui-guidelines.md and docs/design/Look.dc.html (plus the token sources
   docs/design/check_tokens.py compares, when present: tv/app/src/main/res/values/
   pyro_colors.xml and host/app/src/style.css). A palette name that has a pyro_<snake> twin
   in pyro_colors.xml must also have its value.
3. No Segoe UI outside PyrovisionTheme.cs (the token font is Outfit with Segoe UI fallback).

Usage: check_theme_tokens.py [--design-root PYROVISION_REPO]
The Pyrovision repo (the one with docs/design) is found by walking up from this file (the
engine checkout lives at engine/work/vibepollo inside it); pass --design-root or set
PYROVISION_ROOT when the engine is checked out elsewhere. Exit 0 = pass, 1 = problems,
2 = design tokens not found.
"""
import argparse
import os
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
THEME = HERE / "PyrovisionTheme.cs"

HEX_LITERAL = re.compile(r"#(?:[0-9A-Fa-f]{8}|[0-9A-Fa-f]{6})(?![0-9A-Za-z_])")
COLOR_CALL = re.compile(r"\bColor\.From(?:Rgb|Argb|ScRgb|Values)\s*\(([^;]*?)\)")
NAMED = re.compile(r"\b(Brushes|Colors)\.([A-Za-z]+)\b")
CONVERTER = re.compile(r"\b(ColorConverter|BrushConverter)\b")
SEGOE = re.compile(r"Segoe UI", re.IGNORECASE)
ALL_LITERAL = re.compile(r"^\s*(?:\(byte\)\s*)?(?:0x[0-9A-Fa-f]+|\d+(?:\.\d+)?f?)\s*(?:,\s*(?:\(byte\)\s*)?(?:0x[0-9A-Fa-f]+|\d+(?:\.\d+)?f?)\s*)*$")
NUMBER = re.compile(r"(?<![A-Za-z_])(?:0x[0-9A-Fa-f]+|\d)")
PALETTE = re.compile(r"\bColor\s+([A-Z][A-Za-z0-9]*)\s*=\s*Hex\(\s*\"(#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?)\"\s*\)")


def find_design_root(explicit):
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    if os.environ.get("PYROVISION_ROOT"):
        candidates.append(Path(os.environ["PYROVISION_ROOT"]))
    candidates.extend(HERE.parents)
    for c in candidates:
        if (c / "docs/design/ui-guidelines.md").is_file():
            return c.resolve()
    return None


def design_tokens(root):
    """Return (set of allowed #RRGGBB / #AARRGGBB values, {pyro_name: value})."""
    allowed, named = set(), {}
    guide = (root / "docs/design/ui-guidelines.md").read_text(encoding="utf-8")
    # Token tables: rows like | Night | `pyro_night` | `--night` | #140F16 | ... |
    for row in guide.splitlines():
        if row.startswith("|") and "pyro_" in row:
            allowed.update(v.upper() for v in HEX_LITERAL.findall(row))
    look = root / "docs/design/Look.dc.html"
    if look.is_file():
        allowed.update(v.upper() for v in HEX_LITERAL.findall(look.read_text(encoding="utf-8")))
    tv = root / "tv/app/src/main/res/values/pyro_colors.xml"
    if tv.is_file():
        for name, value in re.findall(r'<color name="(pyro_[a-z0-9_]+)">\s*(#[0-9A-Fa-f]{6,8})\s*<',
                                      tv.read_text(encoding="utf-8")):
            named[name] = value.upper()
            allowed.add(value.upper())
    host = root / "host/app/src/style.css"
    if host.is_file():
        css = host.read_text(encoding="utf-8")
        start = css.find(":root {")
        if start >= 0:
            block = css[start:css.index("}", start)]
            allowed.update(v.upper() for v in re.findall(r"--[a-z0-9-]+:\s*(#[0-9a-fA-F]{6})\b", block))
    return allowed, named


def snake(name):
    return "pyro_" + re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def strip_line_comment(line):
    # Good enough for this code base: drop // comments that are not inside a string.
    in_str = False
    for i, ch in enumerate(line):
        if ch == '"' and (i == 0 or line[i - 1] != "\\"):
            in_str = not in_str
        elif not in_str and line.startswith("//", i):
            return line[:i]
    return line


def check_sources(problems):
    sources = sorted(p for p in HERE.glob("*.cs") if p.name != THEME.name)
    if not any(p.name == "VibeshineInstaller.cs" for p in sources):
        problems.append("VibeshineInstaller.cs not found next to this script")
    for path in sources:
        for n, raw in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), 1):
            where = f"{path.name}:{n}"
            for m in HEX_LITERAL.finditer(raw):
                problems.append(f"{where}: colour literal {m.group(0)}")
            line = strip_line_comment(raw)
            for m in COLOR_CALL.finditer(line):
                if NUMBER.search(m.group(1)):
                    problems.append(f"{where}: literal colour {m.group(0)}")
            for m in NAMED.finditer(line):
                if m.group(2) != "Transparent":
                    problems.append(f"{where}: named colour {m.group(0)} (use a PyrovisionTheme token)")
            for m in CONVERTER.finditer(line):
                problems.append(f"{where}: {m.group(1)} (colours come from PyrovisionTheme)")
            if SEGOE.search(line):
                problems.append(f"{where}: Segoe UI set directly (use PyrovisionTheme.FontFamily)")
    return len(sources)


def check_theme(problems, allowed, named):
    text = THEME.read_text(encoding="utf-8-sig")
    palette = PALETTE.findall(text)
    if not palette:
        problems.append("PyrovisionTheme.cs: no palette entries (Color X = Hex(\"#...\")) found")
    body = "\n".join(strip_line_comment(l) for l in text.splitlines())
    hexes_in_code = {v.upper() for v in HEX_LITERAL.findall(body)}
    declared = {v.upper() for _, v in palette}
    for stray in sorted(hexes_in_code - declared):
        problems.append(f"PyrovisionTheme.cs: {stray} outside a palette entry")
    for m in COLOR_CALL.finditer(body):
        # Hex() itself calls Color.FromArgb with shifted bytes; only all-literal calls count.
        if ALL_LITERAL.match(m.group(1)):
            problems.append(f"PyrovisionTheme.cs: literal colour {m.group(0)} (use Hex(\"#...\") palette entries)")
    for name, value in palette:
        value = value.upper()
        if value not in allowed:
            problems.append(f"PyrovisionTheme.cs: {name} = {value} is not a Pyrovision design token")
        twin = named.get(snake(name))
        if twin is not None and twin != value:
            problems.append(f"PyrovisionTheme.cs: {name} = {value} but {snake(name)} = {twin}")
    return palette


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--design-root", help="Pyrovision repo root (contains docs/design)")
    args = ap.parse_args()
    root = find_design_root(args.design_root)
    if root is None:
        print("ERROR: Pyrovision design tokens not found (docs/design/ui-guidelines.md); "
              "pass --design-root or set PYROVISION_ROOT", file=sys.stderr)
        return 2
    allowed, named = design_tokens(root)
    problems = []
    n_sources = check_sources(problems)
    palette = check_theme(problems, allowed, named)
    for p in problems:
        print("PROBLEM:", p)
    print(f"checked {n_sources} source file(s) and {len(palette)} palette token(s) against "
          f"{len(allowed)} design values from {root}; {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
