#!/usr/bin/env python3
"""Pyrovision: the installer's config migrations (installer-migrations.ps1) never change what the
engine reads, except where they mean to (the display driver the setup chose; a legacy split-encode
value in its new spelling).

No PowerShell here. The script's own regular expressions, and how it calls them (match operator,
Regex options, replace count), are read from it and drive a model of its steps. The engine is read
two ways: a Python transliteration of config.cpp's parse_option/parse_config, and, when a C++
compiler is given, those functions themselves, cut out of src/config.cpp and compiled; both must
agree on every file the test makes. The same rules run on Windows in VM 0020 K1.

    test_installer_config_repeats.py [<repository root> [<C++ compiler>]]
"""

import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parents[2]
COMPILER = sys.argv[2] if len(sys.argv) > 2 else None
SCRIPT = (ROOT / "src_assets" / "windows" / "misc" / "migration" / "installer-migrations.ps1").read_text(encoding="utf-8")
failures = []
CONFIG_SOURCE = (ROOT / "src" / "config.cpp").read_text(encoding="utf-8")
NVENC_CONFIG = (ROOT / "src" / "nvenc" / "nvenc_config.h").read_text(encoding="utf-8")


def check(condition, message):
    if not condition:
        failures.append(message)


check("split_encode_mode split_encode_mode = nvenc::split_encode_mode::auto_mode;" in NVENC_CONFIG, "split encode's default is auto")


def function_body(name):
    found = re.search(r"^function " + name + r"\b.*?^\}", SCRIPT, re.M | re.S)
    if not found:
        raise SystemExit(f"installer-migrations.ps1 has no function {name}")
    return found.group(0)


def ps_string(text):
    return text.replace("''", "'")


def ps_var(name):
    """A $script: variable: a literal, or literals and other such variables joined with +."""
    found = re.search(r"^\$script:" + name + r" = (.+)$", SCRIPT, re.M)
    if not found:
        raise SystemExit(f"installer-migrations.ps1 has no $script:{name}")
    value = ""
    for part in re.findall(r"'((?:[^']|'')*)'|\$script:(\w+)", found.group(1)):
        value += ps_string(part[0]) if not part[1] else ps_var(part[1])
    return value


# ------------------------------------------------------------------ the script, as it calls things

PREFIX, KEY_START, KEY_END = ps_var("ConfigKeyLinePrefix"), ps_var("ConfigKeyLineStart"), ps_var("ConfigKeyLineEnd")
MODERN, LEGACY, RENAME = ps_var("SplitEncodeModernLine"), ps_var("SplitEncodeLegacyLine"), ps_var("SplitEncodeLegacyRename")
MANAGED = re.findall(r"'([^']+)'", re.search(r"^\$script:ManagedConfigKeys = @\((.*)\)$", SCRIPT, re.M).group(1))

SETTER_BODY = function_body("Set-SunshineConfigOption")
setter_pattern = re.search(r"\$pattern = '\(\?m\)\^\(' \+ \$script:ConfigKeyLinePrefix \+ '\)' \+ "
                           r"\[System\.Text\.RegularExpressions\.Regex\]::Escape\(\$Name\) \+ '((?:[^']|'')*)'", SETTER_BODY)
check(setter_pattern is not None, "the setter's pattern is the prefix, the key, then its own tail")
SETTER_TAIL = ps_string(setter_pattern.group(1)) if setter_pattern else ""


def regex_flags(options_text):
    """RegexOptions as PowerShell passes them: names, or a number (1 = IgnoreCase)."""
    flags = 0
    if options_text is None:
        return flags
    text = options_text.strip()
    if re.search(r"IgnoreCase", text, re.I) or (text.isdigit() and int(text) & 1):
        flags |= re.I
    return flags


# The setter's replace: the instance Regex.Replace(input, evaluator, count). Upstream called the
# static Regex.Replace(input, pattern, evaluator, 1), whose fourth argument is RegexOptions (1 =
# IgnoreCase) and which replaces every match; the model reads whichever form is there.
instance = re.search(r"\(\[regex\]::new\(\$pattern(?:,\s*([^)]*))?\)\)\.Replace\(\$original,\s*"
                     r"\[System\.Text\.RegularExpressions\.MatchEvaluator\]\$replaceFirst,\s*(\d+)\)", SETTER_BODY)
static = re.search(r"\[System\.Text\.RegularExpressions\.Regex\]::Replace\(\s*\$original,\s*\$pattern,.*?\},\s*([^\s)]+)\s*\)",
                   SETTER_BODY, re.S)
if instance:
    SETTER_FLAGS, SETTER_COUNT = regex_flags(instance.group(1)), int(instance.group(2))
elif static:
    SETTER_FLAGS, SETTER_COUNT = regex_flags(static.group(1)), 0
else:
    SETTER_FLAGS, SETTER_COUNT = 0, 0
    check(False, "the setter's replace call has a known shape")
check(instance is not None and instance.group(1) is None and instance.group(2) == "1" and static is None,
      "the setter replaces once, case-sensitively: ([regex]::new($pattern)).Replace($original, $evaluator, 1)")
check(".GetNewClosure()" in SETTER_BODY, "the setter's evaluator keeps $Name and $Value")
# The evaluators, as modelled below: the value right after '= ', the comment right after the value
check("return $match.Groups[1].Value + $Name + $match.Groups[2].Value + ' ' + $Value + $comment" in SETTER_BODY,
      "the setter writes <prefix><key><spaces>= <value><comment>")
SETTER_FLAGS |= re.I if "(?i" in SETTER_TAIL or "(?i" in PREFIX else 0
check("(?i" not in SETTER_TAIL + PREFIX + KEY_START + KEY_END + MODERN + LEGACY + RENAME, "no pattern ignores case")
check("[System.Text.RegularExpressions.Regex]::IsMatch($original, $pattern)" in SETTER_BODY,
      "the setter's presence check is the static IsMatch (case-sensitive)")

DEDUPE_BODY = function_body("Remove-DuplicateConfigKeys")
dedupe_ops = re.findall(r"\$lines\[\$i\] -(\w+) \(Get-ConfigKeyLinePattern \$name\)", DEDUPE_BODY)
check(dedupe_ops == ["cmatch", "cmatch"], f"the dedupe matches case-sensitively (-cmatch), not {dedupe_ops}")
DEDUPE_FLAGS = 0 if dedupe_ops == ["cmatch", "cmatch"] else re.I

SPLIT_BODY = function_body("Update-SplitFrameEncodingInConfig")
check("[System.Text.RegularExpressions.Regex]::IsMatch($original, $script:SplitEncodeModernLine)" in SPLIT_BODY
      and "[System.Text.RegularExpressions.Regex]::Replace($original, $script:SplitEncodeLegacyLine, '')" in SPLIT_BODY
      and re.search(r"\[System\.Text\.RegularExpressions\.Regex\]::Replace\(\s*\$original,\s*\$script:SplitEncodeLegacyRename,\s*\{.*?\}\s*\)",
                    SPLIT_BODY, re.S) is not None,
      "the split migration's calls are the three-argument static ones (case-sensitive, every match)")
check("return $match.Groups[1].Value + 'nvenc_split_encode' + $match.Groups[2].Value + $convertedValue + $comment" in SPLIT_BODY
      and "$trimmed = $raw.Trim(' ', \"`t\")" in SPLIT_BODY
      and "$convertedValue = if ($trimmed.Length -gt 0) { ' ' + (Convert-LegacySplitEncodeValue $trimmed) } else { '' }" in SPLIT_BODY,
      "the rename writes <prefix>nvenc_split_encode<spaces>=[ <converted value>]<comment>, no space without a value")
for body, what in ((SETTER_BODY, "setter"), (SPLIT_BODY, "rename")):
    check("$rest.IndexOf('#')" in body and "';'" not in body and "[#;]" not in body,
          f"the {what} takes only '#' as a comment, as the engine does")


# ------------------------------------------------------------------ the engine, in Python

def parse_option(text, begin):
    """config.cpp parse_option, character for character: returns (endl, (key, value) or None)."""
    end = len(text)
    whitespace = " \t\r\n"
    while begin < end and text[begin] in whitespace:
        begin += 1
    endl = begin
    while endl < end and text[endl] not in "\r\n":
        endl += 1
    endc = text.find("#", begin, endl)
    endc = endl if endc < 0 else endc
    while endc > begin and text[endc - 1] in whitespace:
        endc -= 1
    eq = text.find("=", begin, endc)
    if eq < 0 or eq == begin:
        return endl, None
    end_name = eq
    while end_name > begin and text[end_name - 1] in " \t":
        end_name -= 1
    begin_val = eq + 1
    while begin_val < endc and text[begin_val] in " \t":
        begin_val += 1
    if begin_val == endl:
        return endl, None
    if text[begin_val] == "[":
        stack, skipper = 1, begin_val + 1
        while skipper < end and stack:
            stack += {"[": 1, "]": -1}.get(text[skipper], 0)
            skipper += 1
        endl = skipper
        if endl == end and end == begin_val + 1:
            return endl, None

    def to_string(a, b):
        out, pos = "", a
        while pos != b:
            comment = text.find("#", pos, b)
            comment = b if comment < 0 else comment
            line_end = comment
            while line_end < b and text[line_end] not in "\r\n":
                line_end += 1
            out += text[pos:comment]
            pos = line_end
        return out

    return endl, (to_string(begin, end_name), to_string(begin_val, endl))


def engine_vars(text, alias=True):
    """config.cpp parse_config (first line of a key wins, normalize_config_key), then
    nv::normalize_split_encode_alias."""
    found, pos = {}, 0
    while pos < len(text):
        endl, var = parse_option(text, pos)
        pos = endl
        if pos != len(text):
            pos += 2 if text[pos] == "\r" else 1
        if not var:
            continue
        key = re.sub(r"^[^A-Za-z0-9_]+", "", var[0], flags=re.A)
        if key:
            found.setdefault(key, var[1])
    if alias and "nvenc_force_split_encode" in found:
        legacy = found.pop("nvenc_force_split_encode")
        found.setdefault("nvenc_split_encode", legacy)
    return found


def to_bool(value):
    """config.cpp to_bool. Its std::tolower runs in a for_each whose result is dropped: the
    comparison is case-sensitive."""
    return value in ("true", "yes", "enable", "enabled", "on") or "1" in value


def split_mode(value):
    """config.cpp nv::split_encode_mode_from_view: exact text, anything else is auto."""
    return {"auto": "auto", "driver_decides": "auto", "enabled": "enabled", "disabled": "disabled"}.get(value, "auto")


def engine_reads(text):
    """What the settings these migrations touch are, as the engine applies them (bool_f and
    generic_f skip an empty value: the default stays)."""
    found = engine_vars(text)
    driver = found.get("dd_use_sunshine_virtual_display_driver", "")
    split = found.get("nvenc_split_encode", "")
    # The defaults (config.cpp default_video: use_sunshine_virtual_display_driver true; nvenc_config.h:
    # split_encode_mode auto_mode)
    check("true,  // use_sunshine_virtual_display_driver" in CONFIG_SOURCE, "the driver's default is on")
    return {"driver": to_bool(driver) if driver else True, "split": split_mode(split) if split else "auto"}


# ------------------------------------------------------------------ the engine, compiled

HARNESS = r'''
#include <algorithm>
#include <cctype>
#include <functional>
#include <iostream>
#include <iterator>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>
#include <unordered_map>
#define BOOST_LOG(x) std::cerr
#define KITTY_WHILE_LOOP(x, y, z) { x; while (y) z }
#define TUPLE_2D(a, b, expr) auto [a, b] = expr
using namespace std::literals;
CONFIG_KEY
namespace config {
PARSER
}
int main() {
  std::stringstream in;
  in << std::cin.rdbuf();
  const std::string text = in.str();
  for (const auto &[key, value] : config::parse_config(text)) {
    std::cout << key << '\x1f' << value << '\x1e';
  }
}
'''
compiled = None
if COMPILER:
    source = (ROOT / "src" / "config.cpp").read_text(encoding="utf-8")
    start = source.index("  bool endline(char ch) {")
    finish = source.index("    return vars;\n  }\n", start) + len("    return vars;\n  }\n")
    config_key = (ROOT / "src" / "config_key.h").read_text(encoding="utf-8").replace("#pragma once", "")
    program = HARNESS.replace("CONFIG_KEY", config_key).replace("PARSER", source[start:finish])
    temporary = tempfile.TemporaryDirectory(prefix="config-repeats-")
    path = pathlib.Path(temporary.name)
    (path / "parse.cpp").write_text(program, encoding="utf-8")
    compiled = path / "parse"
    subprocess.run([COMPILER, "-std=c++20", "-O0", str(path / "parse.cpp"), "-o", str(compiled)], check=True)


def compiled_vars(text):
    out = subprocess.run([str(compiled)], input=text.encode("utf-8"), capture_output=True, check=True).stdout.decode("utf-8")
    found = dict(entry.split("\x1f", 1) for entry in out.split("\x1e") if entry)
    if "nvenc_force_split_encode" in found:
        legacy = found.pop("nvenc_force_split_encode")
        found.setdefault("nvenc_split_encode", legacy)
    return found


def read_both(text):
    if compiled is not None:
        model, real = engine_vars(text), compiled_vars(text)
        check(model == real, f"the model reads {model}, the engine {real}, in {text!r}")
    return engine_reads(text)


# ------------------------------------------------------------------ the script's steps, modelled

def comment_of(rest):
    return rest[rest.index("#"):] if "#" in rest else ""


def setter(text, name, value):
    pattern = re.compile(r"(?m)^(" + PREFIX + ")" + re.escape(name) + SETTER_TAIL, SETTER_FLAGS)
    if pattern.search(text):
        return pattern.sub(lambda m: m.group(1) + name + m.group(2) + " " + value + comment_of(m.group(3)), text, count=SETTER_COUNT)
    separator = "" if text == "" or text.endswith(("\n", "\r")) else "\r\n"
    return text + separator + f"{name} = {value}\r\n"


def convert_legacy(value):
    """Convert-LegacySplitEncodeValue on a string."""
    raw = value.strip().lower()
    if raw in ("true", "yes", "on", "enable", "enabled", "1"):
        return "enabled"
    if raw in ("false", "no", "off", "disable", "disabled", "0"):
        return "disabled"
    return value.strip()


def split_migration(text):
    if re.search(MODERN, text):
        return re.sub(LEGACY, "", text)

    def rename(m):
        rest = m.group(3)
        raw = rest[:rest.index("#")] if "#" in rest else rest
        trimmed = raw.strip(" \t")
        return m.group(1) + "nvenc_split_encode" + m.group(2) + (" " + convert_legacy(trimmed) if trimmed else "") + comment_of(rest)
    return re.sub(RENAME, rename, text)


def line_of(name, line):
    return re.search(KEY_START + re.escape(name) + KEY_END, line, DEDUPE_FLAGS) is not None


def dedupe(text):
    lines = re.split(r"(?<=\n)", text)
    first = {}
    for i, line in enumerate(lines):
        for name in MANAGED:
            if name not in first and line_of(name, line):
                first[name] = i
    return "".join(line for i, line in enumerate(lines)
                   if not any(name in first and first[name] != i and line_of(name, line) for name in MANAGED))


def upgrade(text, driver=None):
    """The script's order: the display-driver choice (every interactive install passes one:
    INSTALL_VIRTUAL_DISPLAY_DRIVER=1 or 0, written as enabled or disabled), the split
    migration, then the dedupe."""
    if driver is not None:
        text = setter(text, "dd_use_sunshine_virtual_display_driver", driver)
    return dedupe(split_migration(text))


# ------------------------------------------------------------------ the cases

DD = "dd_use_sunshine_virtual_display_driver"
cases = {
    "legacy above modern": "a = 1\r\nnvenc_force_split_encode = enabled\r\nb = 2\r\nnvenc_split_encode = disabled\r\n",
    "modern above legacy": "nvenc_split_encode = disabled\nnvenc_force_split_encode = enabled\n",
    "legacy only, twice": "nvenc_force_split_encode = enabled\nnvenc_force_split_encode = disabled\n",
    "legacy with a comment": "nvenc_force_split_encode = enabled # mine\n",
    "modern without a value": "nvenc_split_encode =\nnvenc_force_split_encode = enabled\n",
    "modern with only a space": "nvenc_split_encode = \nnvenc_force_split_encode = enabled\n",
    "a ';' in front is the key": "; nvenc_split_encode = disabled\nnvenc_force_split_encode = enabled\nnvenc_split_encode = enabled\n",
    "a ';' modern line below the legacy one": "nvenc_force_split_encode = enabled\n; nvenc_split_encode = disabled\n",
    "a commented-out line is no line": f"# {DD} = false\n{DD} = true\n",
    "a commented-out modern line is no line": "# nvenc_split_encode = disabled\nnvenc_force_split_encode = enabled\n",
    "a legacy line with only a comment": "nvenc_force_split_encode =# c\n",
    "a legacy line with spaces and a comment": "nvenc_force_split_encode =   # c\nnvenc_force_split_encode = disabled\n",
    "a ';' value is no comment": f"{DD} = true;false\n{DD} = false\n",
    "four driver lines, first differs": f"{DD} = true\r\n" + f"{DD} = false\r\n" * 3,
    "a valueless line first": f"{DD} =\n{DD} = false\n{DD} = true\n",
    "other case is another key": f"{DD.upper()} = x\n{DD} = true\n{DD} = false\n",
    "comments and indents": f"  {DD}\t= true # mine\n# {DD} = false\n{DD} = false\n",
    "a value right before a comment": f"{DD} = enabled# chosen\r\n{DD} = false\r\n",
    "a comment after '='": f"{DD} =# none\n{DD} = true\n",
    "spaces only after '='": f"{DD} = \n{DD} = true\n",
    "VM K1": (f"{DD} = true\r\n" + f"{DD} = false\r\n" * 3 + f"{DD} =\r\nnvenc_force_split_encode = enabled\r\n"
              f"x = 1\r\nnvenc_split_encode = disabled\r\n{DD.upper()} = x\r\n"),
    "no final newline": "x = 1\nnvenc_split_encode = disabled\nnvenc_force_split_encode = enabled",
}
for label, text in cases.items():
    before = read_both(text)
    for driver in (None, "enabled", "disabled"):
        after_text = upgrade(text, driver)
        after = read_both(after_text)
        expected = dict(before)
        if driver is not None:
            expected["driver"] = driver == "enabled"
        # Decided by the engine's reading, not by the script's own patterns
        raw_keys = engine_vars(text, alias=False)
        legacy_only = "nvenc_force_split_encode" in raw_keys and "nvenc_split_encode" not in raw_keys
        if legacy_only:
            # The legacy value in its new spelling (Convert-LegacySplitEncodeValue), as meant
            legacy_value = engine_vars(text).get("nvenc_split_encode", "")
            converted = convert_legacy(legacy_value) if legacy_value.strip(" \t") else ""
            expected["split"] = split_mode(converted) if converted else "auto"
        check(after == expected, f"{label}, driver {driver}: the engine reads {after} after, expected {expected}\n{after_text!r}")
        for name in MANAGED:
            # Counted as the engine parses each line, not by the script's own pattern
            live = [line for line in after_text.split("\n")
                    if (var := parse_option(line, 0)[1]) and re.sub(r"^[^A-Za-z0-9_]+", "", var[0], flags=re.A) == name]
            check(len(live) <= 1, f"{label}, driver {driver}: {name} on {len(live)} lines the engine reads")
        check("nvenc_force_split_encode" not in after_text, f"{label}, driver {driver}: the legacy key is gone")
        check(upgrade(after_text, driver) == after_text, f"{label}, driver {driver}: a second run changes nothing")
        check(f"{DD.upper()} = x" in after_text or f"{DD.upper()} = x" not in text,
              f"{label}, driver {driver}: a line of another case stays")

k1 = upgrade(cases["VM K1"], "enabled")
check(read_both(k1) == {"driver": True, "split": "disabled"}, f"VM K1: enabled, split disabled: {k1!r}")
check(read_both(upgrade(cases["legacy above modern"]))["split"] == "disabled", "force=enabled above split=disabled stays disabled")
after = upgrade(cases["a legacy line with only a comment"])
check(after == "nvenc_split_encode =# c\n" and engine_vars(after)["nvenc_split_encode"] == "",
      f"a legacy line with no value is renamed with no space added (the engine would read ' '): {after!r}")
# The setter: one line, the first one, case-sensitive, never across lines; the value right before a comment
text = f"{DD} = false\r\n{DD} = false\r\n"
after = upgrade(text, "enabled")
check(after == f"{DD} = enabled\r\n", f"the choice replaces the first line, the repeat goes: {after!r}")
check(upgrade(after, "enabled") == after, "the same choice again changes nothing")
text = f"{DD.upper()} = false\n"
after = upgrade(text, "enabled")
check(after == f"{DD.upper()} = false\n{DD} = enabled\r\n", f"another case is left, ours added: {after!r}")
text = f"\n\n{DD} = false\n"
check(upgrade(text, "enabled") == f"\n\n{DD} = enabled\n", "blank lines above stay")
text = f"{DD} = false # chosen\r\nx = 1\r\n"
after = upgrade(text, "enabled")
check(after == f"{DD} = enabled# chosen\r\nx = 1\r\n", f"a comment and CRLF stay, the value right before it: {after!r}")
check(engine_vars(after)[DD] == "enabled", "the engine reads exactly the value written")

if failures:
    print("\n".join(failures))
    sys.exit(1)
print("Installer config migrations: the engine reads what it read before (or what the setup chose)"
      + (", checked against config.cpp's parser compiled" if compiled is not None else ""))
