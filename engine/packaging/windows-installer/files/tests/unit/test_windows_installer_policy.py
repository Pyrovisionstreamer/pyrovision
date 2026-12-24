#!/usr/bin/env python3
"""Pyrovision (0052): the Windows installer's decisions, checked in the sources on any OS.

The setup EXE, the MSI and the driver scripts only build and run on Windows; these checks
read them as text so a change that brings back a take-over path, a PATH entry, the Vulkan
layer at install, a wipe of the user's settings, a removal of another host's drivers or
upstream's names fails on Linux too (owner decisions and review of 2026-11-03).

Each section reports its own failures; a missing file or element is a failure, never a crash.
"""

import hashlib
import json
import pathlib
import re
import sys
import traceback
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parents[2]
WIX = ROOT / "packaging" / "windows" / "wix"
failures = []


def check(condition, message):
    if not condition:
        failures.append(message)


def read(*parts):
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def section(function):
    try:
        function()
    except Exception:  # a broken assumption is a failure of that section, reported with the rest
        failures.append(f"{function.__name__}: crashed:\n{traceback.format_exc()}")
    return function


UNINSTALL = 'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'
# Owner decision 2026-11-08: the uninstall's choices, each a public MSI property ("1" = remove),
# with the MSI's defaults; the setup EXE's UninstallChoices constant that names it.
UNINSTALL_CHOICES = {"REMOVEVIRTUALDISPLAYDRIVER": "1", "REMOVEVIRTUALGAMEPADDRIVER": "1", "FACTORYRESET": "0",
                     "REMOVELOGS": "1", "REMOVESTARTATLOGIN": "1", "REMOVEAPPDATA": "1"}
UNINSTALL_CHOICE_CONSTANTS = {"REMOVEVIRTUALDISPLAYDRIVER": ("DisplayDriverProperty", "RemoveDisplayDriver"),
                              "REMOVEVIRTUALGAMEPADDRIVER": ("GamepadDriverProperty", "RemoveGamepadDriver"),
                              "FACTORYRESET": ("SettingsProperty", "RemoveSettings"),
                              "REMOVELOGS": ("LogsProperty", "RemoveLogs"),
                              "REMOVESTARTATLOGIN": ("StartAtLoginProperty", "RemoveStartAtLogin"),
                              "REMOVEAPPDATA": ("AppDataProperty", "RemoveAppData")}


def msi_parts():
    fragment = ET.fromstring(read("packaging", "windows", "wix", "patch_custom_actions.wxs")).find("CPackWiXFragment")
    properties = {p.get("Id"): p for p in fragment.findall("Property")}
    execute = {c.get("Action"): c for c in fragment.find("InstallExecuteSequence").findall("Custom")}
    ui = {c.get("Action"): c for c in fragment.find("InstallUISequence").findall("Custom")}
    refusal = [c for c in fragment.findall("Condition") if "[PvOtherStreamHost]" in (c.get("Message") or "")]
    return properties, execute, ui, refusal


def launch_conditions():
    fragment = ET.fromstring(read("packaging", "windows", "wix", "patch_custom_actions.wxs")).find("CPackWiXFragment")
    return [(c.text or "").strip() for c in fragment.findall("Condition")]


def condition(sequence, action):
    node = sequence.get(action)
    return None if node is None else (node.text or "").strip()


@section
def msi_defaults():
    properties, _, _, _ = msi_parts()
    value = lambda name: properties[name].get("Value") if name in properties else None
    check(value("INSTALL_SUDOVDA") == "0", "SudoVDA must be off by default (INSTALL_SUDOVDA=0)")
    check(value("INSTALL_USBIP_TRANSPORT") == "0", "USB/IP must stay off by default (INSTALL_USBIP_TRANSPORT=0)")
    check(value("FACTORYRESET") == "0", "an uninstall must keep settings, credentials and pairings unless asked (FACTORYRESET=0)")
    for name in ("REMOVEVIRTUALDISPLAYDRIVER", "REMOVEVIRTUALGAMEPADDRIVER"):
        check(value(name) == "1", f"{name}=1: a plain msiexec /x removes the drivers this product installed")
    # Owner decision 2026-11-08: one public property per uninstall choice, "1" = remove; only
    # pairings and settings are kept by default.
    for name, default in UNINSTALL_CHOICES.items():
        check(value(name) == default and name in properties and properties[name].get("Secure") == "yes",
              f"{name} is a public Secure property, default {default}")
    # Every decision property is private (mixed case): no command line can set one.
    check("PvOtherStreamHost" not in properties, "PvOtherStreamHost (the name) is set only by FindOtherStreamHost")
    decision = ("PvOtherHostFound", "PvHostCheckRan", "PvClaimPresent", "PvEarlierTracksOwnership", "PvOwnsSunshineVdd",
                "PvOwnsSudoVda", "PvOwnsVhfGamepad", "PvOwnsSunshineVddCert", "PvOwnsSudoVdaCert", "PvRecorded", "PvExeClaim")
    for name in decision:
        check(name in properties and name != name.upper() and properties[name].get("Secure") is None,
              f"{name} must be a private property")
    for name in decision:
        check(value(name) == "0", f"{name} defaults to 0 (a failed search or skipped script never leaves it empty)")
    check(not any(name.startswith("PV_") or name in ("OTHER_STREAM_HOST", "PYROVISION_PREVIOUS_INSTALL") for name in properties),
          "no public decision property is left")
    # WiX (CNDL0012): a property filled by AppSearch must be public; Secure only on public ones.
    for name, node in properties.items():
        if node.find("RegistrySearch") is not None or node.find("ComponentSearch") is not None or node.find("DirectorySearch") is not None:
            check(name == name.upper() and not name.startswith("Pv"), f"{name}: a search property must be public (all upper case)")
        if node.get("Secure") == "yes":
            check(name == name.upper(), f"{name}: Secure only on a public property")
    for name in decision:
        check(name in properties and len(list(properties[name])) == 0, f"{name}: no AppSearch (the script reads it)")
    check("LEGACY_SUNSHINE_PRESENT" not in properties and "LEGACY_SUNSHINE_UNINSTALL" not in properties,
          "no legacy Sunshine take-over properties")


def msi_parts_conditions():
    root = ET.fromstring(read("packaging", "windows", "wix", "patch_custom_actions.wxs"))
    return [c for c in root.iter() if c.tag.rsplit("}", 1)[-1] == "Condition" and c.get("Message")]


def powershell_scope_errors(text):
    """`$name:` inside double-quoted strings, where name isn't a PowerShell scope or drive.

    Windows PowerShell reads it as a scoped variable, and the script doesn't parse ("Variable
    reference is not valid") or the variable reads empty: it needs ${name}.
    """
    allowed = {"env", "script", "global", "local", "private", "using", "function", "variable", "alias", "workflow"}
    # PowerShell reads the typographic quotes as quotes too
    double_quotes, single_quotes = '"\u201c\u201d\u201e', "'\u2018\u2019\u201a\u201b"
    # A # starts a comment at the start of a token: not inside a bare word like a#b
    in_word = re.compile(r"[A-Za-z0-9_$./\\:=+*%@-]")
    found = []

    def code(i, stop=None):
        depth = 0
        while i < len(text):
            c = text[i]
            if c == "#" and (i == 0 or not in_word.match(text[i - 1])):
                i = text.find("\n", i)
                i = len(text) if i < 0 else i
            elif text.startswith("<#", i):
                i = text.find("#>", i)
                i = len(text) if i < 0 else i + 1
            elif text.startswith('@"', i) and text[i + 2:i + 4].strip(" \t") in ("\n", "\r\n", "\r"):
                i = double(i + 2, here=True)
                continue
            elif text.startswith("@'", i) and text[i + 2:i + 4].strip(" \t") in ("\n", "\r\n", "\r"):
                end = text.find("\n'@", i)
                i = len(text) if end < 0 else end + 2
            elif c == "`":
                i += 1
            elif c in single_quotes:
                i += 1
                while i < len(text):
                    if text[i] in single_quotes:
                        if text[i + 1:i + 2] and text[i + 1] in single_quotes:
                            i += 1
                        else:
                            break
                    i += 1
            elif c in double_quotes:
                i = double(i)
                continue
            elif stop and c == "(":
                depth += 1
            elif stop and c == ")":
                if depth == 0:
                    return i + 1
                depth -= 1
            i += 1
        return i

    def double(i, here=False):
        i += 1
        while i < len(text):
            c = text[i]
            if here and text.startswith('\n"@', i):
                return i + 3
            if not here and c in double_quotes:
                if text[i + 1:i + 2] and text[i + 1] in double_quotes:
                    i += 2
                    continue
                return i + 1
            if c == "`":
                i += 2
                continue
            if text.startswith("$(", i):
                i = code(i + 2, stop=True)
                continue
            if c == "$":
                match = re.match(r"\$([A-Za-z_][A-Za-z0-9_]*):(.?)", text[i:], re.S)
                # A scope needs a name after it: "$env: x" doesn't parse either
                if match and (match.group(1).lower() not in allowed or not re.match(r"[A-Za-z0-9_{?]", match.group(2))):
                    found.append(text.count("\n", 0, i) + 1)
            i += 1
        return i

    code(0)
    return found


@section
def powershell_variables_before_a_colon():
    # sudovda/install.ps1 didn't parse for one "...\\$storeName: ...", so the driver was never removed.
    scripts = []
    for top in ("src_assets", "packaging", "scripts"):
        scripts += [p for p in (ROOT / top).rglob("*.ps1") if "node_modules" not in p.parts] if (ROOT / top).exists() else []
    check(len(scripts) >= 5, f"the PowerShell scripts are found: {len(scripts)}")
    for script in scripts:
        for line in powershell_scope_errors(script.read_text(encoding="utf-8-sig")):
            check(False, f"{script.relative_to(ROOT)}:{line}: a variable before a colon in a string needs ${{name}}")
    for good in ('"$env:TEMP"', '"${name}: x"', '"$($a): x"', "'$name: x'", '"`$name: x"', "# \"$name: x\"\n", '$script:a = 1'):
        check(powershell_scope_errors(good) == [], f"not a finding: {good}")
    for good in ('{# don"t\n}', '(# don"t\n)', '"a"# don"t\n', "$a = 'x'# don't\n"):
        check(powershell_scope_errors(good) == [], f"a comment doesn't start a string: {good!r}")
    for bad in ('{# don"t\n"$name: x"\n}', '"a"# don"t\n"$name: x"', '"$env: x"', '"$script: x"', '\u201c$name: x\u201d',
                '\u201cfirst\u201d "$name: x"', '"$name: x"', '"\\$name: $($x)"', '"$(Get-Foo "$name: x")"', '@"\n$name: x\n"@\n'):
        check(powershell_scope_errors(bad) != [], f"a finding: {bad}")


@section
def vbscript_logging():
    # The Session object has no Log method; On Error Resume Next hid that, so no line ever reached
    # the log. A log line is an info record, and logging can't change a decision.
    wix = ROOT / "packaging" / "windows" / "wix"
    for script in sorted(wix.glob("*.vbs")):
        check("Session.Log" not in script.read_text(encoding="utf-8"), f"{script.name}: the Session object has no Log method")
    vbs = read("packaging", "windows", "wix", "remove_conflicting_products.vbs")
    log = re.search(r"Private Sub LogMessage\(message\)(.*?)\nEnd Sub", vbs, re.S)
    check(log is not None, "LogMessage exists")
    if log:
        body = [line.strip() for line in log.group(1).strip().splitlines()]
        check(body[0] == "On Error Resume Next", "a failed log line can't stop a check")
        check("Set record = Session.Installer.CreateRecord(0)" in body and "record.StringData(0) = message" in body
              and "Session.Message &H04000000, record" in body, "the line goes out as an INSTALLMESSAGE_INFO record")
        check(body[-1] == "Err.Clear", "Err is clear afterwards, for the caller's checks")
        check(not any("Session.Property" in line for line in body), "logging sets no property")
    # A caller that has logged an error must not read Err afterwards: LogMessage has cleared it
    lines = vbs.splitlines()
    for i, line in enumerate(lines):
        if line.strip().startswith("LogMessage ") and i + 1 < len(lines):
            check("Err.Number" not in lines[i + 1], f"Err is read right after a log line: {lines[i + 1].strip()}")


@section
def msi_refusal():
    _, execute, ui, refusal = msi_parts()
    check(len(refusal) == 1, "one launch condition names the other host")
    if refusal:
        text = (refusal[0].text or "").strip()
        check(text == 'Installed OR PvOtherHostFound = "0"',
              f"the refusal blocks every first install with another host found (whatever REMOVE= or SKIP_ says), never a repair or uninstall: {text!r}")
    for sequence, label in ((execute, "execute"), (ui, "UI")):
        finder = sequence.get("FindOtherStreamHost")
        check(finder is not None and finder.get("Before") == "LaunchConditions",
              f"FindOtherStreamHost runs before LaunchConditions in the {label} sequence")
    check('Installed OR PvHostCheckRan = "1"' in launch_conditions(), "an install whose host check didn't complete is refused")
    check(condition(execute, "FindOtherStreamHost") == f"NOT Installed OR ({UNINSTALL})",
          "FindOtherStreamHost runs on any first install (a REMOVE= too, or it gets the wrong refusal) and at a full uninstall (driver conditions)")
    check(condition(ui, "FindOtherStreamHost") == "NOT Installed",
          "FindOtherStreamHost runs on any first install in the UI sequence")
    # The Description column holds 255 characters and a longer text is cut off in the message
    # box. A host name of 40 characters still has to fit, well under the limit.
    messages = [c.get("Message") or "" for c in msi_parts_conditions() if "Pyrovision" in (c.get("Message") or "")]
    check(len(messages) == 2, f"two refusals name the product: {len(messages)}")
    for message in messages:
        filled = message.replace("[PvOtherStreamHost]", "H" * 40)
        check(len(filled) <= 230, f"a refusal must stay well under 255 characters ({len(filled)}): {message!r}")
    found = [m for m in messages if "[PvOtherStreamHost]" in m]
    check(len(found) == 1 and "can't run beside it" in found[0] and "Settings > Apps > Installed apps" in found[0],
          "the refusal names the host, says they can't run together and how to remove it")
    unchecked = [m for m in messages if "[PvOtherStreamHost]" not in m]
    check(len(unchecked) == 1 and "Settings > System > Optional features" in unchecked[0] and "add VBScript" in unchecked[0],
          "the failed check says to add VBScript in Optional features")


@section
def msi_sequences():
    _, execute, _, _ = msi_parts()
    for action in ("RegisterVulkanHdrLayer", "SetRegisterVulkanHdrLayer", "UpdatePathAdd", "SetUpdatePathAdd",
                   "AskUninstallLegacySunshine", "WaitForLegacyUninstall", "BlockLegacySunshineStillPresent",
                   "BlockUserCancelledLegacy"):
        check(action not in execute, f"{action} must not be scheduled")
    for action in ("UpdatePathRemove", "UpdatePathCleanup", "UnregisterVulkanHdrLayer", "UninstallVirtualDisplayDriver",
                   "UninstallSudovda", "RemoveConflictingProducts", "CleanupEmptyInstallRoot", "SnapshotDriverOwnership",
                   "RecordDriverOwnership", "ReleaseSunshineVddOwnership", "ReleaseSudoVdaOwnership",
                   "ReleaseGamepadOwnership", "LogDriverOwnership", "DecideDriverClaim"):
        check(action in execute, f"{action} must be scheduled")
    check(UNINSTALL in (condition(execute, "UpdatePathRemove") or ""), "UpdatePathRemove runs at uninstall")
    check(condition(execute, "UpdatePathCleanup") == "NOT REMOVE", "UpdatePathCleanup runs at install and upgrade")
    sudovda = condition(execute, "InstallSudovda") or ""
    check('INSTALL_SUDOVDA = "1"' in sudovda and 'INSTALL_VIRTUAL_DISPLAY_DRIVER = "0"' in sudovda,
          "SudoVDA installs only when asked for or chosen instead of the Sunshine driver")
    stop, kill = execute.get("SetStopSvcQuietImmediate"), execute.get("SetKillProcsQuietImmediate")
    check(stop is not None and stop.get("Before") == "InstallValidate" and kill is not None and kill.get("After") == "StopSvcQuietImmediate",
          "the service stops before its processes are killed (else the wrapper relaunches the engine)")
    # Drivers: removed only when asked (default), ours, and no other host is installed.
    for action, owner, flag in (("UninstallVirtualDisplayDriver", "PvOwnsSunshineVdd", "REMOVEVIRTUALDISPLAYDRIVER"),
                                ("SetUninstallVirtualDisplayDriver", "PvOwnsSunshineVdd", "REMOVEVIRTUALDISPLAYDRIVER"),
                                ("UninstallSudovda", "PvOwnsSudoVda", "REMOVEVIRTUALDISPLAYDRIVER"),
                                ("SetUninstallSudovda", "PvOwnsSudoVda", "REMOVEVIRTUALDISPLAYDRIVER"),
                                ("RemoveVirtualGamepadRoot", "PvOwnsVhfGamepad", "REMOVEVIRTUALGAMEPADDRIVER"),
                                ("SetRemoveVirtualGamepadRoot", "PvOwnsVhfGamepad", "REMOVEVIRTUALGAMEPADDRIVER")):
        text = condition(execute, action) or ""
        check(text.startswith(UNINSTALL) and f'{owner} = "1"' in text and 'AND PvOtherHostFound = "0" AND PvHostCheckRan = "1"' in text
              and (flag is None or f'{flag} = "1"' in text),
              f"{action} only for drivers this product installed and with no other host installed: {text!r}")
    check("ReleaseDriverOwnership" not in execute, "no release of every record at once")
    # A record goes only with what was removed: the same condition as its removal.
    for release, removal, extra in (("ReleaseSunshineVddOwnership", "UninstallVirtualDisplayDriver", ""),
                                    ("SetReleaseSunshineVddOwnership", "UninstallVirtualDisplayDriver", ""),
                                    ("ReleaseSudoVdaOwnership", "UninstallSudovda", ""),
                                    ("SetReleaseSudoVdaOwnership", "UninstallSudovda", ""),
                                    ("ReleaseGamepadOwnership", "RemoveVirtualGamepadRoot", ""),
                                    ("SetReleaseGamepadOwnership", "RemoveVirtualGamepadRoot", "")):
        check(condition(execute, release) is not None and condition(execute, release) == (condition(execute, removal) or "") + extra,
              f"{release} has exactly {removal}'s condition{extra}")
    check(condition(execute, "DecideDriverClaim") == "NOT REMOVE", "DecideDriverClaim runs at every install")
    # Before InstallInitialize (so a bare-MSI major upgrade still sees the old product, which
    # RemoveExistingProducts removes after InstallInitialize): LaunchConditions comes first.
    chain = [(execute.get("DecideDriverClaim"), "After", "LogDriverOwnership"),
             (execute.get("LogDriverOwnership"), "After", "FindOtherStreamHost"),
             (execute.get("FindOtherStreamHost"), "Before", "LaunchConditions")]
    check(all(node is not None and node.get(attribute) == target for node, attribute, target in chain),
          "DecideDriverClaim is scheduled before LaunchConditions, so before InstallInitialize")
    any_data = ' AND (FACTORYRESET = "1" OR REMOVELOGS = "1" OR REMOVEAPPDATA = "1")'
    for action in ("SetPvAppRemoveUserData", "PvAppRemoveUserData"):
        check(condition(execute, action) == UNINSTALL + any_data,
              f"{action}: at a full uninstall, when settings, logs or app data are to go (no DELETEINSTALLDIR alias)")
    # Track W (backlog): factory-reset-appdata.ps1 at every full uninstall, so an uninstall that
    # keeps everything still removes the empty ProgramData\Pyrovision folders; never at an upgrade
    for action in ("SetFactoryResetAppData", "FactoryResetAppData"):
        check(condition(execute, action) == UNINSTALL,
              f"{action}: at every full uninstall (its choices decide what goes), never at an upgrade")
    reset_tail = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    reset_tail = reset_tail[reset_tail.rindex("Remove-DirectoryIfEmpty $root $config"):]
    check("Test-On" not in reset_tail and reset_tail.rstrip().endswith("exit 0")
          and "Remove-DirectoryIfEmpty $programData $ourData" in reset_tail,
          "the script's empty-folder tail runs whatever the choices are")
    cs_exe = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    empty_own = re.search(r"(?ms)^    private static void TryRemoveEmptyOwnCacheFolders\(.*?^    \}\n", cs_exe)
    empty_own = empty_own.group(0) if empty_own else ""
    check("} else if (userChoices != null && (code == 0 || code == 3010 || code == 1605)) {\n"
          "          // Logs kept" in cs_exe
          and "TryDeleteEmptyAdminFolders(programData, EmbeddedMsiCacheOwnedParents(root));" in empty_own
          and "GetLegacyEmbeddedMsiExtractRoots" not in empty_own
          and "RemoveIn" not in empty_own,
          "the uninstaller removes our empty cache folders also when the logs (and caches) are kept")
    for action in ("SetPvAppUninstall", "PvAppUninstall"):
        check(condition(execute, action) == UNINSTALL + ' AND REMOVESTARTATLOGIN = "1"', f"{action}: Start at login only when chosen")
    for action in ("SetPvFirewallRemove", "PvFirewallRemove", "SetPvTidyRegistry", "PvTidyRegistry"):
        check(condition(execute, action) == UNINSTALL, f"{action}: at every full uninstall (always, no choice)")
    check(condition(execute, "SnapshotDriverOwnership") == "NOT REMOVE" and condition(execute, "RecordDriverOwnership") == "NOT REMOVE",
          "ownership is recorded at every install, repair and upgrade")


@section
def msi_actions():
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    check('Id="FindOtherStreamHost" BinaryKey="RemoveConflictingProductsVbs" VBScriptCall="FindOtherStreamHost"' in custom,
          "FindOtherStreamHost is the VBScript's function")
    check('Id="LogDriverOwnership" BinaryKey="RemoveConflictingProductsVbs" VBScriptCall="LogDriverOwnership"' in custom,
          "LogDriverOwnership is the VBScript's function")
    check("update-path.bat&quot; add" not in custom, "no custom action adds the PATH entry")
    check("[ProgramFiles64Folder]Pyrovision" in custom, "an empty Program Files\\Pyrovision is removed at uninstall")
    binaries = re.findall(r'<Binary Id="[^"]+" SourceFile="[^"]*?([A-Za-z_]+\.vbs)"', custom)
    for dead in ("ask_uninstall_legacy_sunshine.vbs", "wait_for_legacy_uninstall.vbs", "ask_uninstall_apollo.vbs",
                 "wait_for_apollo_uninstall.vbs"):
        check(dead not in binaries, f"{dead} must not ship in the MSI")
        check(not (WIX / dead).exists(), f"{dead} must be deleted")
    stops = re.findall(r'<CustomAction Id="SetStopSvcQuiet(?:Immediate)?"\s+Property="[^"]+"\s+Value="([^"]+)"', custom)
    check(len(stops) == 2, "two service stop setters")
    for value in stops:
        check("Stop-Service -Name $name -Force -NoWait" in value and "WaitForStatus('Stopped','00:00:30')" in value
              and "try {" in value, "the service stop is bounded: -NoWait, then at most 30 s")
    check('<RegistryValue Name="OwnershipTracking" Type="string" Value="1"/>' in custom,
          "an install of this product marks that it tracks driver ownership (removed with the product)")
    for action in ("Snapshot", "Record", "Release"):
        check(re.search(r"driver-ownership\.ps1&quot; -Action " + action, custom) is not None,
              f"the ownership script's {action} action is wired")
    check("-Action Record -ClaimPresent &quot;[PvClaimPresent]&quot;" in custom, "Record gets DecideDriverClaim's decision")
    check('Id="DecideDriverClaim" BinaryKey="RemoveConflictingProductsVbs" VBScriptCall="DecideDriverClaim"' in custom,
          "DecideDriverClaim is the VBScript's function")
    for action, names in (("SetReleaseSunshineVddOwnership", "SunshineVirtualDisplay,SunshineVirtualDisplayCert"),
                          ("SetReleaseSudoVdaOwnership", "SudoVDA,SudoVDACert"), ("SetReleaseGamepadOwnership", "VhfGamepad")):
        check(re.search(r'Id="' + action + r'" Property="[^"]+" Value=\'[^\']*-Action Release -Names ' + names + "'", custom) is not None,
              f"{action} releases exactly {names}")
    for script, prop in (("sudovda", "PvOwnsSudoVdaCert"), ("sunshine", "PvOwnsSunshineVddCert")):
        check(f"drivers\\{script}\\install.ps1&quot; -Uninstall -CertificateOwned &quot;[{prop}]&quot;" in custom,
              f"the {script} uninstall removes its certificate only when we added it ({prop})")
    kill = ("$r=('[INSTALL_ROOT]').TrimEnd('\\'); $d=@($r, ($r + '\\tools')); if ($r.Length -gt 3) { foreach($p in $n){ "
            "Get-Process -Name $p -ErrorAction SilentlyContinue | Where-Object { $_.Path -and ($d -icontains [IO.Path]::GetDirectoryName($_.Path)) } "
            "| Stop-Process -Force -ErrorAction SilentlyContinue } }")
    names = "$n='pyrovision','pyrovision-engine','pyrovision-service','sunshine_wgc_capture','sunshine_display_helper','vibepollo_dualsense_haptics'; "
    kills = re.findall(r'<CustomAction Id="SetKillProcsQuiet(?:Immediate)?"\s+Property="[^"]+"\s+Value="([^"]+)"', custom)
    check(len(kills) == 2 and all(names + kill in value for value in kills),
          "the process kill: our program names only, directly in our folder or its tools folder")
    check(not (WIX / "ask_delete_install_dir.vbs").exists() and "DELETEINSTALLDIR" not in custom, "no DELETEINSTALLDIR alias")


@section
def vbscript():
    vbs = read("packaging", "windows", "wix", "remove_conflicting_products.vbs")
    finder = re.search(r"Function FindOtherStreamHost\(\)(.*?)\nEnd Function", vbs, re.S)
    check(finder is not None, "FindOtherStreamHost exists")
    if finder:
        body = finder.group(1)
        check('Session.Property("PvOtherStreamHost")' in body, "it sets PvOtherStreamHost")
        check("ownCodes = OwnProductCodes()" in body and 'InStr(1, ownCodes, ";" & UCase(CStr(subKeys(i))) & ";"' in body,
              "it skips our own products by key, never by display name")
        code = re.sub(r"(?m)^\s*'.*$", "", body).lower()
        check(not re.search(r"msiexec|uninstallstring|\.run\b|\.exec\b|deletekey|setstringvalue", code),
              "FindOtherStreamHost only reads")
    backstop = re.search(r"Function RemoveConflictingProducts\(\)(.*?)\nEnd Function", vbs, re.S)
    check(backstop is not None and re.search(
        r'ownCodes = OwnProductCodes\(\).*?If InStr\(1, ownCodes, ";" & UCase\(subKeyName\) & ";", vbBinaryCompare\) > 0 Then\s*'
        r'displayName = ""\s*Else\s*displayName = ReadStringValue', backstop.group(1), re.S) is not None,
        "the RemoveConflictingProducts backstop skips our own products")
    decide = re.search(r"Function DecideDriverClaim\(\)(.*?)\nEnd Function", vbs, re.S)
    check(decide is not None and re.search(r'\n    Session\.Property\("PvClaimPresent"\) = ClaimDecision\(recorded, ownInstalled, earlierTracks, exeClaim\)', decide.group(1)) is not None
          and decide.group(1).lstrip().startswith('On Error Resume Next\n    Session.Property("PvClaimPresent") = "0"')
          and re.search(r'DecideDriverClaim = 1\s*[^\n]*\n\s*If Session\.Property\("PvHostCheckRan"\) <> "1" Then\s*LogMessage [^\n]*\s*Exit Function', decide.group(1)) is not None
          and 'earlierTracks = (Session.Property("PvEarlierTracksOwnership") = "1")' in decide.group(1)
          and 'recorded = (Session.Property("PvRecorded") = "1")' in decide.group(1)
          and 'exeClaim = (Session.Property("PvExeClaim") = "1")' in decide.group(1)
          and "ownInstalled = OwnEarlierProductInstalled()" in decide.group(1),
          "DecideDriverClaim always sets PvClaimPresent from the records, our installed product and the EXE's note")
    earlier = re.search(r"Private Function OwnEarlierProductInstalled\(\)(.*?)\nEnd Function", vbs, re.S)
    check(earlier is not None and 'RelatedProducts(Session.Property("UpgradeCode"))' in earlier.group(1)
          and 'If UCase(code) <> this Then OwnEarlierProductInstalled = True' in earlier.group(1),
          "our earlier product: one of our UpgradeCode other than this package")
    reader = re.search(r"Private Function ReadOwnershipRecords\(\)(.*?)\nEnd Function", vbs, re.S)
    body = reader.group(1) if reader else ""
    expected = [("PvRecorded", "Recorded"), ("PvOwnsSunshineVdd", "SunshineVirtualDisplay"), ("PvOwnsSudoVda", "SudoVDA"),
                ("PvOwnsVhfGamepad", "VhfGamepad"), ("PvOwnsSunshineVddCert", "SunshineVirtualDisplayCert"),
                ("PvOwnsSudoVdaCert", "SudoVDACert"), ("PvExeClaim", "ClaimPresent"), ("PvEarlierTracksOwnership", "OwnershipTracking")]
    props = re.search(r"props = Array\((.*?)\)\n", body)
    names = re.search(r"names = Array\((.*?)\)\n", body)
    pairs = list(zip(re.findall(r'"(\w+)"', props.group(1)), re.findall(r'"(\w+)"', names.group(1)))) if props and names else []
    check(pairs == expected, f"ReadOwnershipRecords reads each record into its property: {pairs}")
    check(re.search(r'For i = 0 To 7\s*Session\.Property\(props\(i\)\) = "0"\s*Next\s*If Not OpenRegistry64\(reg, ctx\) Then', body) is not None,
          "every record property starts at 0, before anything is read")
    check(re.search(r'For i = 0 To 6\s*values\(i\) = ReadString64\(reg, ctx, "SOFTWARE\\Pyrovision\\Engine\\Installer\\Drivers", names\(i\), ok\)\s*Next\s*'
                    r'values\(7\) = ReadString64\(reg, ctx, "SOFTWARE\\Pyrovision\\Engine\\Installer\\DriverSelections", names\(7\), ok\)\s*'
                    r'If Not ok Then\s*LogMessage [^\n]*\s*Exit Function\s*End If\s*For i = 0 To 7\s*If values\(i\) = "1" Then Session\.Property\(props\(i\)\) = "1"\s*Next\s*ReadOwnershipRecords = True\s*$', body) is not None,
          "the records come from the right keys, and any read error leaves them all 0 (and the check unfinished)")
    opener = re.search(r"Private Function OpenRegistry64\(reg, ctx\)(.*?)\nEnd Function", vbs, re.S)
    check(opener is not None and 'ctx.Add "__ProviderArchitecture", 64' in opener.group(1) and 'ctx.Add "__RequiredArchitecture", True' in opener.group(1),
          "the records are read in the 64-bit registry view")
    read64 = re.search(r"Private Function ReadString64\(reg, ctx, path, name, ok\)(.*?)\nEnd Function", vbs, re.S)
    check(read64 is not None and re.search(r'If Err\.Number <> 0 Then\s*ok = False', read64.group(1)) is not None
          and re.search(r'ElseIf rc <> 1 And rc <> 2 Then\s*ok = False', read64.group(1)) is not None,
          "a read error (not a missing value) makes the records unreadable")
    finder = re.search(r"Function FindOtherStreamHost\(\)(.*?)\nEnd Function", vbs, re.S)
    check(finder is not None and "recordsOk = ReadOwnershipRecords()" in finder.group(1)
          and 'If recordsOk Then Session.Property("PvHostCheckRan") = "1"' in finder.group(1)
          and re.search(r'If scanFailed Or Not recordsOk Then\s*LogMessage', finder.group(1)) is not None,
          "the host check counts as complete only when the ownership records were read")
    check(finder is not None and re.search(r'If scanFailed Or Not recordsOk Then\s*LogMessage [^\n]*\s*Else\s*Session\.Property\("PvHostCheckRan"\) = "1"\s*End If\s*$', finder.group(1)) is not None
          and finder.group(1).count('Session.Property("PvHostCheckRan") = "1"') == 2
          and finder.group(1).count('Session.Property("PvHostCheckRan") = "1"') == finder.group(1).count("PvHostCheckRan")
          and re.search(r'enumResult = reg\.EnumKey\(hive, root, subKeys\)\s*If Err\.Number <> 0 Then\s*scanFailed = True', finder.group(1)) is not None
          and "ReadDisplayNameChecked(reg, hive, root & \"\\\" & CStr(subKeys(i)), scanFailed)" in finder.group(1)
          and 'Session.Property("PvOtherHostFound") = "1"' in finder.group(1),
          "PvHostCheckRan = 1 only when the host check completed without a registry error (found or not)")
    checked = re.search(r"Private Function ReadDisplayNameChecked\(reg, hive, path, failed\)(.*?)\nEnd Function", vbs, re.S)
    check(checked is not None and checked.group(1).lstrip().startswith("On Error Resume Next") and checked.group(1).count("If Err.Number <> 0 Then\n") == 2 and checked.group(1).count("failed = True") == 2,
          "every DisplayName read reports a WMI error")
    log = re.search(r"Function LogDriverOwnership\(\)(.*?)\nEnd Function", vbs, re.S)
    check(log is not None and 'If Session.Property("PvHostCheckRan") <> "1" Then' in log.group(1),
          "the log says every driver stays when the host check didn't run")
    own = re.search(r"Private Function OwnProductCodes\(\)(.*?)\nEnd Function", vbs, re.S)
    check(own is not None and 'RelatedProducts(Session.Property("UpgradeCode"))' in own.group(1)
          and 'Session.Property("WIX_UPGRADE_DETECTED")' in own.group(1) and ";PYROVISIONENGINE;" in own.group(1),
          "our products: our UpgradeCode's, the ones being upgraded, our custom entry")


def expression(source, language):
    """A boolean expression of the PowerShell or VBScript source, as Python."""
    if language == "ps":
        source = re.sub(r"\$(\w+)", r"\1", source)
        source = source.replace("-or", " or ").replace("-and", " and ").replace("-not", " not ")
    else:
        source = re.sub(r"\bNot\b", " not ", re.sub(r"\bAnd\b", " and ", re.sub(r"\bOr\b", " or ", source)))
    return compile(source, "<decision>", "eval")


@section
def ownership_decisions():
    script = read("src_assets", "windows", "misc", "migration", "driver-ownership.ps1")
    vbs = read("packaging", "windows", "wix", "remove_conflicting_products.vbs")
    ps = re.search(r"function Test-OursAfterInstall \{\s*param\(\[bool\]\$AlreadyOurs, \[bool\]\$SnapshotTaken, "
                   r"\[bool\]\$PresentBefore, \[bool\]\$ClaimPresent, \[bool\]\$IsCertificate\)\s*return (\(.*?\))\n\}", script, re.S)
    vb = re.search(r"Private Function ClaimDecision\(recorded, ownInstalled, earlierTracks, exeClaim\)\s*If (.*?) Then\s*"
                   r'ClaimDecision = "1"\s*Else\s*ClaimDecision = "0"', vbs, re.S)
    check(ps is not None, "Test-OursAfterInstall is one expression of its five inputs")
    check(vb is not None, "ClaimDecision is one expression of its four inputs")
    if not (ps and vb):
        return
    ours, claim = expression(ps.group(1), "ps"), expression(vb.group(1), "vbs")
    bools = (False, True)
    for recorded in bools:
        for own in bools:
            for tracks in bools:
                for exe in bools:
                    expected = (not recorded) and ((own and not tracks) or exe)
                    got = eval(claim, {}, {"recorded": recorded, "ownInstalled": own, "earlierTracks": tracks, "exeClaim": exe})
                    check(got == expected, f"claim(recorded={recorded}, own={own}, tracks={tracks}, exe={exe}) = {got}, want {expected}")
    for already in bools:
        for snapshot in bools:
            for before in bools:
                for c in bools:
                    for cert in bools:
                        expected = already or (snapshot and not before) or (c and not cert)
                        got = eval(ours, {}, {"AlreadyOurs": already, "SnapshotTaken": snapshot, "PresentBefore": before, "ClaimPresent": c,
                                              "IsCertificate": cert})
                        check(got == expected, f"ours(already={already}, snapshot={snapshot}, before={before}, claim={c}, cert={cert}) = {got}, want {expected}")
    # The scenarios, end to end: what an install records for a driver present now.
    def record(recorded, own, exe, already, snapshot, before, tracks=False, cert=False):
        c = eval(claim, {}, {"recorded": recorded, "ownInstalled": own, "earlierTracks": tracks, "exeClaim": exe})
        return eval(ours, {}, {"AlreadyOurs": already, "SnapshotTaken": snapshot, "PresentBefore": before, "ClaimPresent": c,
                               "IsCertificate": cert})
    check(not record(False, True, False, False, True, True, cert=True), "the first upgrade (bare MSI) never claims a certificate trusted before it")
    check(not record(False, False, True, False, True, True, cert=True), "the first upgrade through the setup EXE never claims one either (the VM's CN=sudovda@su.mk)")
    check(record(False, True, False, False, True, False, cert=True), "a certificate the snapshot saw arrive is ours")
    check("-IsCertificate $certificates.Contains($name)" in script, "Record says which records are certificates")
    check(not record(False, False, False, False, True, True), "a fresh install never claims a driver that was already there")
    check(record(False, False, False, False, True, False), "a fresh install owns the driver it put there")
    check(not record(False, False, False, False, False, False), "without a snapshot a fresh install claims nothing")
    check(record(False, True, False, False, True, True), "the first upgrade of r18-19 (bare MSI) owns what r18-19 put there")
    check(record(False, False, True, False, True, True), "the first upgrade of r18-19 through the setup EXE owns it too")
    check(not record(True, True, True, False, True, True), "once records exist, an upgrade or reinstall trusts the snapshot")
    check(record(True, True, False, True, True, True), "a driver once ours stays ours")
    check(not record(False, True, False, False, False, True, tracks=True),
          "an r20+ upgrade never claims, even when the earlier install's ownership records were lost")
    check(not record(False, False, False, False, True, True), "a failed or cancelled setup-EXE install leaves no note to claim with")
    # The claim is never a command-line property, and the Record step drops the transients.
    check("$ClaimPresent -eq '1'" in script, "only an exact 1 claims")
    snap = re.search(r"'Snapshot' \{(.*?)\n        \}", script, re.S)
    check(snap is not None and -1 < snap.group(1).find("SetValue('Recorded', '1'") < snap.group(1).find("Get-PresentNames"),
          "Snapshot marks the PC as tracked before probing (a failed Record never reopens the claim)")
    check(snap is not None and snap.group(1).find("DeleteValue('PresentBefore'") != -1
          and snap.group(1).find("DeleteValue('PresentBefore'") < snap.group(1).find("Get-PresentNames"),
          "Snapshot drops a stale PresentBefore before probing")
    rec = re.search(r"'Record' \{(.*?)\n        \}", script, re.S)
    check(rec is not None and -1 < rec.group(1).find("SetValue('Recorded', '1'") < rec.group(1).find("Get-PresentNames"),
          "Record marks the PC as tracked first")
    check(rec is not None and re.search(r"\} finally \{\s*foreach \(\$name in \$transient\) \{ \$key\.DeleteValue\(\$name, \$false\) \}", rec.group(1)) is not None,
          "Record drops PresentBefore and ClaimPresent in a finally")
    check("$transient = @('PresentBefore', 'ClaimPresent')" in script, "the transient values")
    release = re.search(r"'Release' \{(.*?)\n        \}\n    \}", script, re.S)
    check(release is not None, "the Release action exists")
    if release:
        body = release.group(1)
        check(-1 < body.find("Get-PresentNames") < body.find("DeleteValue($name, $false)"),
              "Release looks at what is on the PC before it drops a record (a failed look drops nothing)")
        check(re.search(r"if \(\$present -contains \$name\) \{.{0,120}?record kept.{0,60}?\} else \{\s*\$key\.DeleteValue\(\$name, \$false\)", body, re.S) is not None,
              "a record is dropped only when its driver or certificate is gone")


def cs_string_literals(text):
    """String literals of C# source (comments, char and verbatim literals handled)."""
    out, i, n = [], 0, len(text)
    while i < n:
        if text.startswith("//", i):
            i = text.find("\n", i)
            i = n if i < 0 else i
        elif text.startswith("/*", i):
            i = text.find("*/", i + 2) + 2
        elif text[i] == "'":
            j = i + 1
            while text[j] != "'":
                j += 2 if text[j] == "\\" else 1
            i = j + 1
        elif text.startswith('@"', i):
            j, value = i + 2, []
            while True:
                if text.startswith('""', j):
                    value.append('"')
                    j += 2
                elif text[j] == '"':
                    break
                else:
                    value.append(text[j])
                    j += 1
            out.append("".join(value))
            i = j + 1
        elif text[i] == '"':
            j = i + 1
            while text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            out.append(text[i + 1:j])
            i = j + 1
        else:
            i += 1
    return out


def programdata_removals(wxs):
    """The removal commands (rd, rmdir, del, erase, any arguments) in a WiX file's Value attributes
    that name a path below a ProgramData folder, whatever its spelling (review of the r39 fixes,
    round 2, M1): SYSTEM follows a junction in an earlier part of such a path."""
    import html
    spelled = (r"(?:\[CommonAppDataFolder\]|(?:\[%ProgramData\]|\[%ALLUSERSPROFILE\]|%ProgramData%|%ALLUSERSPROFILE%"
               r"|\bProgramData)[\\/])")
    removal = re.compile(r"(?i)\b(?:rd|rmdir|del|erase)\b[^&|\r\n]*?" + spelled + r"[^\s\"'&|\\/]+[\\/]")
    hits = []
    for value in re.findall(r"""\bValue=(?:"([^"]*)"|'([^']*)')""", wxs):
        text = html.unescape(value[0] or value[1])
        hits += [m.group(0) for m in removal.finditer(text)]
    return hits


PS_PROGRAMDATA = re.compile(r"(?i)\$\{?env:(?:ProgramData|ALLUSERSPROFILE)\b|%(?:ProgramData|ALLUSERSPROFILE)%"
                            r"|GetEnvironmentVariable\(\s*['\"](?:ProgramData|ALLUSERSPROFILE)['\"]"
                            r"|'CommonApplicationData'|\"CommonApplicationData\"|SpecialFolder\]::CommonApplicationData|\bProgramData\\")
# A command that changes something by path: the cmdlets and commands by name anywhere; their short
# aliases (ri, mi, move, copy, ni, ren, ...; review of track W, L1) where a command starts, as
# ordinary words appear in messages too; and .NET's by-path calls, static or on an object
# (DirectoryInfo/FileInfo's .Delete(), .MoveTo(), ...).
PS_CHANGE_BY_PATH = re.compile(r"(?i)(?<![\w-])(?:Move-Item|Copy-Item|New-Item|Remove-Item|Rename-Item|Set-Content|Add-Content"
                               r"|Clear-Content|Out-File|Set-Acl|Set-ItemProperty|mkdir|md|rd|rmdir|del|erase|icacls|takeown"
                               r"|robocopy|xcopy)(?![\w-])"
                               r"|(?:^|[;|{(]|&&)\s*(?:&\s*)?(?:ri|rm|mi|mv|move|cpi|cp|copy|ni|ren|rni|sc|ac|clc)(?![\w.:-])"
                               r"|\[(?:System\.)?IO\.(?:File|Directory|FileInfo|DirectoryInfo)\]::\w+"
                               r"|\.(?:Delete|MoveTo|CopyTo|Create|CreateSubdirectory|SetAccessControl|Encrypt|Decrypt)\(")
# Creates only its last part (never through a link), with the admin-only list, and is opened by
# handle at once after (SafeFs.OpenBelow refuses a link or a folder someone else owns)
PS_PROGRAMDATA_ALLOWED = {"[void][System.IO.Directory]::CreateDirectory($newData, $list)"}


def ps_logical_lines(script):
    """A PowerShell script's statements as lines (review of track W, L1): block and line comments
    out, a backtick at a line's end joins the next line, and a hashtable (@{ ... }, splatting's
    tables are written over several lines) or a parenthesis left open goes on to the line that
    closes it (at most 40 lines; past that each line stands alone)."""
    code = re.sub(r"(?s)<#.*?#>", "", script)
    code = re.sub(r"`[ \t]*\r?\n[ \t]*", " ", code)
    raw = [line.split(" #", 1)[0] for line in code.splitlines() if not line.lstrip().startswith("#")]
    lines, i = [], 0
    while i < len(raw):
        j, joined = i, raw[i]
        while j + 1 < len(raw) and j - i < 40 and (
                ("@{" in joined and joined.count("{") > joined.count("}")) or joined.count("(") > joined.count(")")):
            j += 1
            joined += " " + raw[j].strip()
        if ("@{" in joined and joined.count("{") > joined.count("}")) or joined.count("(") > joined.count(")"):
            lines.append(raw[i])
            i += 1
        else:
            lines.append(joined)
            i = j + 1
    return lines


def ps_programdata_by_path(script):
    """Lines of a PowerShell script that change something below ProgramData by path (track W2):
    any user can make folders, files and links there, so as SYSTEM that goes by handle (SafeFs).
    A variable holds a ProgramData path when its value names ProgramData or such a variable; it is
    used as $name, ${name} or splatted (@name)."""
    lines = ps_logical_lines(script)

    def uses(text, names):
        return any(re.search(r"(?i)(?:[$@]|\$\{)" + n + r"\b", text) for n in names)

    tainted, grew = set(), True
    while grew:
        grew = False
        for line in lines:
            m = re.match(r"\s*(?:\[[\w.]+\]\s*)?\$\{?(\w+)\}?\s*=\s*(.+)", line)
            if not m or m.group(1).lower() in tainted:
                continue
            rhs = m.group(2)
            if PS_PROGRAMDATA.search(rhs) or uses(rhs, tainted):
                tainted.add(m.group(1).lower())
                grew = True
    hits = []
    for line in lines:
        if line.strip() in PS_PROGRAMDATA_ALLOWED or not PS_CHANGE_BY_PATH.search(line):
            continue
        if PS_PROGRAMDATA.search(line) or uses(line, tainted):
            hits.append(line.strip())
    return hits


def unquoted_public_properties(value):
    """The public properties ([ALL_CAPS]) in a command line that sit outside double quotes (track
    W5): a value with a space would be read as more arguments. cmd /C "<command line>" takes the
    outer quotes off (cmd's /C rule with more than two quotes), so inside them counts as it stands."""
    wrapped = re.search(r'(?i)\bcmd\.exe"?\s+/C\s+"', value)
    if wrapped and value.rstrip().endswith('"'):
        end = value.rstrip().rfind('"')
        value = value[:wrapped.end() - 1] + value[wrapped.end():end] + value[end + 1:]
    hits = []
    for m in re.finditer(r"\[([A-Z][A-Z0-9_]*)\]", value):
        if value.count('"', 0, m.start()) % 2 == 0:
            hits.append(m.group(1))
    return hits


def custom_actions(wxs):
    """Each <CustomAction> of a WiX file as a dict of its attributes (any order, any line), values unescaped."""
    import html
    out = []
    for m in re.finditer(r"<CustomAction\b(.*?)/?>", wxs, re.S):
        attributes = re.finditer(r"""(\w+)=(?:"([^"]*)"|'([^']*)')""", m.group(1))
        out.append({a.group(1): html.unescape(a.group(2) if a.group(2) is not None else a.group(3)) for a in attributes})
    return out


def command_values(wxs):
    """(Id, unescaped Value) of every sequenced Set action whose Value is a command line (review of
    track W, L1): the Property it sets is an exec action's (WixQuietExec, CAQuietExec: its
    CustomActionData) or QtExecCmdLine, whatever program it runs (PowerShell, cmd, icacls, the app),
    in this file or the other WiX files of its folder, which hold the sequences and the exec actions."""
    folder = ROOT / "packaging" / "windows" / "wix"
    texts = [wxs] + [p.read_text(encoding="utf-8") for p in sorted(folder.glob("*.wxs"))]
    every = [a for text in texts for a in custom_actions(text)]
    execs = {a["Id"] for a in every if "Id" in a and "QuietExec" in a.get("DllEntry", "")} | {"QtExecCmdLine"}
    sequenced = set(re.findall(r'<Custom\b[^>]*?\bAction="([^"]+)"', "\n".join(texts)))
    return [(a["Id"], a["Value"]) for a in custom_actions(wxs)
            if "Property" in a and "Value" in a and a["Property"] in execs and a.get("Id") in sequenced]


def method(cs, name):
    found = re.search(r"(?ms)^    (?:private|public|internal) static [^\n(]*\b" + name + r"\(.*?^    \}\n", cs)
    return found.group(0) if found else ""


@section
def setup_exe():
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    for removed in ("BuildApolloInstallWarning", "BuildLegacyApolloMigrationWarning", "BuildLegacySunshineMigrationWarning",
                    "BuildVibeshineInstallWarning", "WaitForLegacyApolloRemoval", "WaitForLegacySunshineRemoval",
                    "UninstallLegacyApolloRegistration", "UninstallLegacySunshineRegistration", "GetLegacyApolloRegistration",
                    "GetLegacySunshineRegistration", "RunPreinstallMigrationCleanup", "GetInstalledApolloProduct",
                    "GetInstalledSunshineProduct", "_legacyApolloRegistration", "_legacySunshineRegistration"):
        check(removed not in cs, f"setup EXE still has {removed}")
    # Identifiers kept for upgrades (old cache folders and file name, recovery prefix, AUMID, log
    # tags) and the names of the other hosts the refusal looks for.
    # Also the files and the task an uninstall removes or lists under the names the engine and
    # its display helper still use (vibepollo.log of older engines, the restore task).
    allowed = {"Vibepollo", "Vibepollo.msi", "VibepolloInstaller", "VibepolloInstallerRecovery_", "Vibepollo.Installer",
               "Apollo", "Vibeshine", "[PyrovisionVhfGamepad]", "[VibepolloUsbIp]", "vibepollo_dualsense_haptics",
               "VIBESHINE_TRANSACTIONAL_REPLACEMENT", "VIBEPOLLO_TRANSACTIONAL_REPLACEMENT",
               "vibepollo.log", "vibepollo.log.old", "VibepolloDisplayRestore"}
    for literal in cs_string_literals(cs):
        if re.search(r"Vibepollo|Apollo|Nonary|discord", literal, re.I) and literal not in allowed:
            if not re.fullmatch(r"vibepollo_[a-z_]+|vibeshine_[a-z_*]+\.log|vibeshine_", literal):
                failures.append(f"setup EXE text still names upstream: {literal!r}")
    check("%ProgramFiles%\\\\Pyrovision" in cs and "%ProgramFiles%\\\\Pyrovision\\\\Engine" not in cs, "--help names the default folder")
    check("PyrovisionSetup.exe /qn" in cs, "--help names PyrovisionSetup.exe")
    check("pyrovision-tester-reports" in cs, "support reports go to the testers' report form")
    # Our own product by UpgradeCode, never by name.
    check('OwnUpgradeCode = "{63BECEBA-33F1-49CD-A405-9B4FFEFE766F}"' in cs, "the EXE knows our UpgradeCode")
    check(re.search(r"foreach \(var subKeyName in uninstallRoot\.GetSubKeyNames\(\)\) \{\s*if \(IsOwnRegistration\(subKeyName, ownProductCodes\)\) \{\s*continue;\s*\}\s*using \(var productKey",
                    method(cs, "FindOtherInstalledStreamHost")) is not None
          and "var ownProductCodes = GetOwnProductCodes();" in method(cs, "FindOtherInstalledStreamHost"),
          "the EXE's refusal skips our own products before reading their names")
    check(re.search(r'return string\.Equals\(subKeyName, OwnArpKeyName, StringComparison\.OrdinalIgnoreCase\)\s*\|\| string\.Equals\(subKeyName, LegacyOwnArpKeyName, StringComparison\.OrdinalIgnoreCase\)\s*\|\| \(ownProductCodes != null && ownProductCodes\.Contains\(subKeyName\)\);',
                    method(cs, "IsOwnRegistration")) is not None
          and 'OwnArpKeyName = "Pyrovision"' in cs and 'LegacyOwnArpKeyName = "PyrovisionEngine"' in cs, "own registration: our ARP key or one of our product codes")
    check(re.search(r"MsiEnumRelatedProducts\(OwnUpgradeCode, 0, index, buffer\) != 0", method(cs, "GetOwnProductCodes")) is not None,
          "our product codes come from our UpgradeCode")
    # Every /x that replaces our earlier install keeps drivers and settings.
    replacement = re.search(r"ReplacementUninstallProperties = \{(.*?)\};", cs, re.S)
    check(replacement is not None and all(p in replacement.group(1) for p in (
        '"UPGRADINGPRODUCTCODE=1"', '"FACTORYRESET=0"', '"REMOVEVIRTUALDISPLAYDRIVER=0"', '"REMOVEVIRTUALGAMEPADDRIVER=0"')),
        "the replacement uninstall properties keep drivers and settings")
    for name in ("TryRecoverMsiFirewallCleanupFailure", "UninstallCompetingProducts", "UninstallInstalledProducts"):
        check("args.AddRange(ReplacementUninstallProperties);" in method(cs, name), f"{name} uses the replacement uninstall properties")
    check(re.search(r'var replacingProduct = logPhase\.StartsWith\("install_", StringComparison\.OrdinalIgnoreCase\)\s*'
                    r'\|\| logPhase\.StartsWith\("cli_remove_", StringComparison\.OrdinalIgnoreCase\);.*?'
                    r'var userChoices = replacingProduct\s*\? null\s*:.*?'
                    r'if \(replacingProduct\) \{\s*args\.AddRange\(ReplacementUninstallProperties\);\s*\} else \{\s*'
                    r'args\.AddRange\(userChoices\.ToMsiProperties\(\)\);',
                    method(cs, "UninstallInstalledProducts"), re.S) is not None,
          "UninstallInstalledProducts: a replacing /x keeps everything, a user's uninstall passes the user's choices")
    check(re.search(r'if \(logPhase\.StartsWith\("install_", StringComparison\.OrdinalIgnoreCase\) \|\| logPhase\.StartsWith\("cli_remove_", StringComparison\.OrdinalIgnoreCase\)\) \{\s*'
                    r'args\.AddRange\(ReplacementUninstallProperties\);', method(cs, "UninstallCompetingProducts")) is not None,
          "UninstallCompetingProducts keeps everything when replacing")
    note = method(cs, "TryNoteDriverClaimForUpgrade")
    check("if (GetOwnProductCodes().Count == 0 || !IsProcessElevated()) {\n          return;" in note and 'GetValue("Recorded")' in note
          and 'GetValue("OwnershipTracking")' in note and 'SetValue("ClaimPresent", "1"' in note,
          "the EXE notes a claim only when elevated, for our installed product that predates tracking, without records")
    for name, core in (("RunInteractiveInstall", "RunInteractiveInstallCore("), ("RunCli", "RunCliCore(arguments)")):
        body = method(cs, name)
        check(core in body and re.search(r"\} finally \{\s*ClearDriverClaimNoteUnlessSucceeded\(result\);", body) is not None,
              f"{name} clears the claim note unless the install succeeded")
    check("if (result == null || !result.Succeeded) {\n        TryClearDriverClaimNote();" in method(cs, "ClearDriverClaimNoteUnlessSucceeded"),
          "the note is cleared for any result that isn't a success")
    # Our installer cache only.
    cache = method(cs, "TryRemoveEmbeddedMsiCache")
    check('"Pyrovision", "Engine", "InstallerCache"' in method(cs, "GetEmbeddedMsiExtractRoots")
          and '"Vibepollo", "InstallerCache"' not in method(cs, "GetEmbeddedMsiExtractRoots"),
          "new installs extract to our own cache folder")
    check("OwnLegacyCacheEntries(root)" in cache and "GetLegacyEmbeddedMsiExtractRoots" in cache
          and "OwnUpgradeCode" in method(cs, "OwnLegacyCacheEntries"),
          "in upstream's cache folders only entries with our UpgradeCode are deleted")
    # VM 0021 I4: below ProgramData (any user can create folders there) the elevated cleanup deletes
    # by handle only what SYSTEM or Administrators own, never a link, and keeps the rest with a reason
    check(re.search(r"if \(IsProgramDataCache\(root, programData\)\) \{\s*RemoveAdminOwnedCacheEntries\(programData, root, null, logPath\);\s*"
                    r"TryDeleteEmptyAdminFolders\(programData, EmbeddedMsiCacheOwnedParents\(root\)\);\s*continue;", cache) is not None,
          "our ProgramData caches: entry by entry by handle, never DeleteWithoutFollowingLinks")
    check(re.search(r"if \(IsProgramDataCache\(root, programData\)\) \{.*?LegacyCacheEntryKeptReason\(programData, entry\).*?"
                    r"RemoveAdminOwnedCacheEntries\(programData, root, own, logPath\);\s*TryDeleteEmptyAdminFolders\(programData, EmbeddedMsiCacheOwnedParents\(root\)\);\s*continue;",
                    cache, re.S) is not None and cache.count("DeleteWithoutFollowingLinks(") == 2,
          "upstream's ProgramData cache: only this product's admin-owned entries, by handle; the path delete is for %TEMP% alone")
    check("internal const int CacheEntryRules = global::Pyrovision.SafeFs.AdminOwnedOnly | global::Pyrovision.SafeFs.RefuseLinks;" in cs
          and "global::Pyrovision.SafeFs.RemoveIn(folder, name, CacheEntryRules)" in method(cs, "RemoveAdminOwnedCacheEntries")
          and '" stays: kept: " + ex.Message' in method(cs, "RemoveAdminOwnedCacheEntries")
          and '" stays: " + result' in method(cs, "RemoveAdminOwnedCacheEntries"),
          "a cache entry goes only when SYSTEM or Administrators own all of it and nothing in it is a link; else 'kept: <why>'")
    kept_reason = method(cs, "CacheEntryKeptReason")
    check("global::Pyrovision.SafeFs.OpenBelow(programData, entry)" in kept_reason
          and "global::Pyrovision.SafeFs.FindLinkOrStranger(folder, entry, true)" in kept_reason,
          "an entry is ours to delete only through real admin-owned folders, with no link or stranger in it")
    legacy_reason = method(cs, "LegacyCacheEntryKeptReason")
    check(legacy_reason.index("CacheEntryKeptReason(programData, entry)") < legacy_reason.index("OpenAdminOwnedFile(folder, name)")
          < legacy_reason.index("TryGetPayloadMsiInfo(") and "OwnUpgradeCode" in legacy_reason,
          "upstream's cache: the entry is checked before its MSI is read, and the MSI is admin-owned and held open while read")
    check("global::Pyrovision.SafeFs.RemoveIfEmpty(parent, Path.GetFileName(directory))" in method(cs, "TryDeleteEmptyAdminFolders"),
          "empty ProgramData cache parents go by handle (never a link)")
    safe_rm = method(read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs"), "RemoveIn")
    check(safe_rm.index("if ((rules & RefuseLinks) != 0) throw new IOException(name + \" is a link: nothing was removed\");")
          < safe_rm.index("DeleteByHandle(handle, name);\n          return \"removed the link itself\";")
          and 'if (!ours && (rules & (PlainFilesOnly | AdminOwnedOnly)) != 0) return "kept: owned by "' in safe_rm
          and "FindLinkOrStranger(handle, name, (rules & AdminOwnedOnly) != 0)" in safe_rm,
          "SafeFs.RemoveIn with AdminOwnedOnly | RefuseLinks keeps a link, a stranger and a tree holding either")
    bootstrapper_build = (ROOT / "packaging/windows/bootstrapper/build_bootstrapper.ps1").read_text(encoding="utf-8")
    check('$safeFsFile = Resolve-PathStrict (Join-Path $scriptDir "..\\safe-fs\\PyrovisionSafeFs.cs")' in bootstrapper_build
          and "$args += $safeFsFile" in bootstrapper_build,
          "the setup EXE and the uninstaller compile SafeFs in")
    reset_ps = (ROOT / "src_assets/windows/misc/migration/factory-reset-appdata.ps1").read_text(encoding="utf-8")
    check("$cacheRules = [Pyrovision.SafeFs]::AdminOwnedOnly -bor [Pyrovision.SafeFs]::RefuseLinks" in reset_ps
          and "Remove-Known $programData $ourData @('InstallerCache') $cacheRules" in reset_ps
          and "Remove-Known $programData (Join-Path $ourData 'Engine') @('InstallerCache') $cacheRules" in reset_ps
          and "[Pyrovision.SafeFs]::RemoveIn($cache, $name, $cacheRules)" in reset_ps
          and "RemoveIn($cache, $name, 0)" not in reset_ps,
          "the SYSTEM script's cache cleanup keeps links and anyone else's entries too")
    leftovers = method(cs, "FindUninstallLeftovers")
    check("(CacheEntryKeptReason(commonData, entry) == null ? logs : cacheStrangers).Add(entry);" in leftovers
          and "others.AddRange(cacheStrangers);" in leftovers,
          "the done screen lists kept cache strangers as files Pyrovision didn't make, not as a failed removal")
    check("PYROVISION_PREVIOUS_INSTALL" not in cs, "no command-line claim property")
    # Review of the r39 fixes, M1/L3/L7
    cache_fn = method(cs, "TryRemoveEmbeddedMsiCache")
    check(cache_fn.count("IsRunningAsSystem()") == 2 and "identity.IsSystem" in method(cs, "IsRunningAsSystem"),
          "as SYSTEM the %TEMP% caches (C:\\Windows\\Temp) are neither read nor deleted")
    check("FileMode.CreateNew" in method(cs, "TryWriteQuietFailureLog") and "Guid.NewGuid()" in method(cs, "BuildLogPath"),
          "setup logs: new files of unguessable names")
    restart = cs[cs.index("private bool RestartNow() {"):cs.index("private bool RestartNow() {") + 900]
    check(restart.index("Process.Start(") < restart.index("_appStartOwed = false;") < restart.index("} catch {"),
          "a restart from the done page owes no app start, once it started")
    # Round 2: H1 WebView2, M2 the recovery folders, L1 the setup's logs
    webview = method(cs, "EnsureWebView2Runtime")
    check("CreateWebView2DownloadFolder()" in webview and '"PyrovisionInstaller", "webview2"' not in cs
          and webview.index("MicrosoftSignatureProblem(setup)") < webview.index("Process.Start("),
          "WebView2's bootstrapper: a new folder, and Microsoft's signature checked before it runs")
    folder = method(cs, "CreateWebView2DownloadFolder")
    check("Guid.NewGuid()" in folder and "BuildInstallerRecoveryDirectorySecurity()" in folder and "already exists" in folder,
          "a new random folder, with the admin-only list when elevated")
    # Track W3: the MSI extraction's folder rule (elevated at all, not only as SYSTEM: an elevated
    # administrator's %TEMP% is also writable by that account's unelevated processes)
    extract_root = method(cs, "GetEmbeddedMsiExtractRoot")
    check("var elevated = IsProcessElevated();" in folder and "var parent = GetEmbeddedMsiExtractRoot();" in folder
          and "IsRunningAsSystem()" not in folder
          and folder.count("EnsureAdminOwnedDirectory(") == 2
          and "if (IsProcessElevated()) {" in extract_root and '"Pyrovision", "InstallerCache"' in extract_root,
          "WebView2's folder: the MSI extraction's parent, ProgramData\\Pyrovision\\InstallerCache whenever elevated")
    sig = method(cs, "MicrosoftSignatureProblem")
    check("WinVerifyTrust(" in sig and '"Microsoft Corporation"' in sig and "CreateFromSignedFile" in sig,
          "the signature: Windows trusts it, and Microsoft Corporation signed it")
    recovery = method(cs, "TryDeleteInstallerRecoveryDirectory")
    check("global::Pyrovision.SafeFs.RemoveIn(temp, recoveryName, CacheEntryRules)" in recovery and ".Delete(true)" not in recovery,
          "stale recovery folders go by handle, only SYSTEM's or Administrators' with no link")
    check("if (IsRunningAsSystem()) {\n        return own;" in method(cs, "OwnSetupLogs")
          and "if (IsRunningAsSystem()) {\n        return;" in method(cs, "TryRemoveOwnSetupLogs"),
          "as SYSTEM the setup's logs in %TEMP% are neither listed nor removed")
    # VM 0021 #10, #13: the uninstaller's title; the release when the versions read the same
    check('Title = BuildFlavor.IsUninstallOnly ? BuildUninstallTitle() : "Pyrovision setup " + GetTargetVersionText();' in cs
          and '"Uninstall Pyrovision " + installed' in cs, "the uninstaller is titled Uninstall Pyrovision <version>")
    check('MakeVersionCard("Installed", GetInstalledVersionText() + SameVersionRelease(true), false)' in cs
          and 'MakeVersionCard("This setup", GetTargetVersionText() + SameVersionRelease(false), true)' in cs
          and '" (release " +' in cs, "the same version on both cards shows each one's release")
    # VM 0021 #12: the app starts when the done page is left, not over it
    check("IsProcessElevated() && !AppStartedByWindow" in cs
          and "if (parsed.InternalElevatedInstall) {\n        InstallerRunner.AppStartedByWindow = true;" in cs
          and "_arguments = arguments;\n      InstallerRunner.AppStartedByWindow = true;" in cs,
          "the install run for the setup's window leaves starting the app to the window")
    check("LeaveDonePage(_openNowCheckBox.IsChecked == true, false)" in cs and "StartOwedApp(showApp);" in cs
          and "StartOwedApp(false);\n      base.OnClosed(e);" in cs
          and '"--minimized"' in method(cs, "StartAppFromWindow"),
          "Done starts the app (its window when Open now is ticked, else to the tray); closing the window otherwise starts it to the tray")
    # VM 0021 #8: a refusal's reason on the error page, and a log with /qn
    ensure = method(cs, "EnsureAdminOwnedDirectory")
    check(ensure.count("throw new SetupRefusedException(") == 2 and "throw new InvalidOperationException(" not in ensure,
          "the cache folder's refusals are SetupRefusedExceptions")
    # Review of track W, M1: through one handle, never by path (a junction swapped in between the
    # look, the owner and the new list had the elevated setup rewrite another folder's list)
    check("global::Pyrovision.SafeFs.SecureAdminFolder(programData, path, descriptor)" in ensure
          and "if (refused == global::Pyrovision.SafeFs.RefusedLink) {" in ensure
          and not re.search(r"AccessControl|DirectoryInfo|Directory\.|File\.|\.Create\(|\.Attributes|\.Exists", ensure),
          "the cache folders are checked and get their list through one handle (SafeFs.SecureAdminFolder), nothing by path")
    for caller in ("CreateWebView2DownloadFolder", "CreateEmbeddedMsiExtractDirectory"):
        body = method(cs, caller)
        check(body.count("EnsureAdminOwnedDirectory(") == 2
              and body.index("EnsureAdminOwnedDirectory(Path.GetDirectoryName(") < body.index("EnsureAdminOwnedDirectory(", body.index("EnsureAdminOwnedDirectory(Path.GetDirectoryName(") + 1),
              f"{caller}: ProgramData\\Pyrovision, then InstallerCache")
    safe = read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs")

    def safe_fs(name):
        found = re.search(r"(?ms)^    (?:public |private |internal )?static [^\n(]*\b" + name + r"\(.*?^    \}\n", safe)
        return found.group(0) if found else ""
    secure = safe_fs("SecureAdminFolder")
    order = ["OpenBelow(top, parentPath)", "CreateFolderIn(parent, name, descriptor)", "Attributes(handle)",
             "if ((attributes & ATTR_REPARSE_POINT) != 0) return RefusedLink;", "if (!OwnedByAdministrators(handle)) return RefusedOwner;",
             "SetProtectedList(handle, descriptor, full);"]
    check(all(x in secure for x in order) and [secure.index(x) for x in order] == sorted(secure.index(x) for x in order)
          and secure.count("SafeFileHandle") == 2 and "CreateFileW" not in secure and "OpenFolder(" not in secure,
          "SecureAdminFolder: the parent from ProgramData by handle, the folder opened (or made) once below it, looked at,"
          " and its list set, all on that one handle")
    create = safe_fs("CreateFolderIn")
    check("RootDirectory = folder.DangerousGetHandle()" in create and "SecurityDescriptor = security" in create
          and "FILE_OPEN_IF" in create and "FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT" in create
          and "WRITE_DAC" in create and "FILE_SHARE_READ | FILE_SHARE_WRITE," in create and "FILE_SHARE_DELETE" not in create,
          "CreateFolderIn: relative to the parent's handle, never following a link, made with the list, held without delete sharing")
    setlist = safe_fs("SetProtectedList")
    check("SetSecurityInfo(handle, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION," in setlist
          and "if (result != 0) throw" in setlist and "SetNamedSecurityInfo" not in safe,
          "the list is set on the handle (SetSecurityInfo, protected), and a failure throws")
    check(cs.count("Refusal = RefusalOf(ex)") == 4 and '"RefusalB64="' in cs and 'Refusal = DecodeBase64Utf8(map, "RefusalB64")' in cs
          and cs.count("Refusal = snapshot == null ? null : snapshot.Refusal,") == 3,
          "the refusal reaches the window through the elevated child's result")
    check("string.IsNullOrWhiteSpace(result.Refusal) ? DescribeFailure(result.ExitCode, uninstall) : DescribeRefusal(result.Refusal, result.ExitCode)" in cs,
          "the error page shows the refusal's reason, not only a code")
    check(re.search(r"if \(string\.IsNullOrWhiteSpace\(parsed\.InternalInstallResultPath\)\) \{.*?InstallerRunner\.TryWriteQuietFailureLog\(cliResult\);", cs, re.S) is not None
          and 'BuildLogPath("setup")' in method(cs, "TryWriteQuietFailureLog")
          and "(string.IsNullOrWhiteSpace(result.Refusal)\n              && !string.IsNullOrWhiteSpace(result.LogPath)" in method(cs, "TryWriteQuietFailureLog"),
          "a quiet run that failed before the MSI's log leaves its reason in %TEMP%")
    owned = method(cs, "EmbeddedMsiCacheOwnedParents")
    check("PathIsUnderDirectory(current, programData)" in owned and "!string.Equals(parent.TrimEnd(Path.DirectorySeparatorChar), top" in owned
          and "TryDeleteEmptyParents" not in cs, "the cache cleanup never walks up to %TEMP% or ProgramData")
    # The refusal reads the same in the setup EXE and the bare MSI.
    _, _, _, refusal = msi_parts()
    match = re.search(r"internal static string BuildOtherStreamHostMessage\(string otherHost\) \{\s*return (.*?);\n", cs, re.S)
    check(match is not None, "BuildOtherStreamHostMessage exists")
    if match and refusal:
        pieces = re.findall(r'"((?:\\.|[^"\\])*)"|otherHost', match.group(1))
        exe_text = "".join(p if p else "HOST" for p in pieces).replace("\\n", "\n")
        msi_text = refusal[0].get("Message").replace("[PvOtherStreamHost]", "HOST").replace("\r\n", "\n")
        check(exe_text == msi_text, f"the EXE and MSI refusals differ:\n{exe_text!r}\n{msi_text!r}")


@section
def packaging_name():
    config = read("packaging", "windows", "wix", "generate_sortable_product_guid.cmake")
    check('string(TOLOWER "${CPACK_PACKAGE_NAME}" _pyrovision_package_name_lower)' in config
          and 'MATCHES "^(sunshine|apollo|vibepollo|vibeshine.*)$"' in config and "FATAL_ERROR" in config,
          "packaging the MSI under an upstream product name fails at cpack time")
    check("FATAL_ERROR \"Windows packaging needs" not in read("cmake", "packaging", "windows_wix.cmake"),
          "a plain Windows configure isn't refused")


@section
def driver_scripts():
    vdd = read("src_assets", "windows", "drivers", "sunshine", "install.ps1")
    top_level = vdd.split("if ($Uninstall) {")[-1]
    check("Register-VulkanLayer" not in re.sub(r"(?m)^\s*#.*$", "", top_level), "the driver install doesn't register the Vulkan layer")
    check("VIRTUAL_DISPLAY_SERVICE_ONLY" in vdd and "native_error=5" in vdd,
          "the self-test explains access denied (the PyrovisionEngine service only) instead of asking for a reboot")
    unregister = re.search(r"function Unregister-VulkanLayer \{(.*?)\n\}", vdd, re.S)
    check(unregister is not None and "Test-OwnVulkanLayerManifest -ValueName $valueName" in unregister.group(1),
          "only our own Vulkan layer registrations are removed")
    stop = re.search(r"function Stop-ApolloForDriverInstall \{(.*?)\n\}", vdd, re.S)
    check(stop is not None and "-NoWait" in stop.group(1) and "FromSeconds(30)" in stop.group(1),
          "the driver script's service stop is bounded")
    check(re.search(r"if \(\$CertificateOwned -eq '1'\) \{\s*Remove-CertificateIfPresent -StoreName 'TrustedPublisher'\s*Remove-CertificateIfPresent -StoreName 'Root'\s*\} else", vdd) is not None,
          "the Sunshine driver's certificate goes only when we added it")
    # Pyrovision (0273): our signature or none, and Windows asks about the publisher
    check(re.search(r"\.Add\(\$(?!publishedLeaf|publishedName)", vdd) is None and "Install-CertificateIfPresent" not in vdd,
          "the display driver script adds no certificate to a store")
    check("$pyrovisionOrganization = 'Pyrovision Inc.'" in vdd
          and "$pyrovisionProfileEku = '1.3.6.1.4.1.311.97.521502538.634812374.330071205.283191661'" in vdd
          and "TimeStamperCertificate" in vdd, "the display driver script pins our signer and wants a timestamp")
    check(len(re.findall(r"-AcceptEarlierSigner(?!:\$ValidateOnly)(?= *$)", vdd, re.M)) == 1 and vdd.count("-AcceptEarlierSigner:$ValidateOnly") == 1,
          "the driver's earlier signer counts only for a driver already here and for the build's check")
    lock = json.loads(read("third-party", "libvirtualdisplay-release", "windows-x64.json"))
    check(lock["files"]["tools/virtualdisplay_probe.exe"].upper() in vdd, "the script runs the pinned release's virtualdisplay_probe.exe")
    nefconc = hashlib.sha256(ROOT.joinpath("src_assets", "windows", "drivers", "sunshine", "nefconc.exe").read_bytes()).hexdigest()
    check(nefconc.upper() in vdd, "the script runs the nefconc.exe we ship")
    # Pyrovision (0274): the gamepad driver's scripts
    pad = read("src_assets", "windows", "drivers", "vhf-gamepad", "install.ps1")
    cleanup = read("src_assets", "windows", "drivers", "vhf-gamepad", "cleanup.ps1")
    signer = re.compile(r"# PYROVISION_SIGNER_BEGIN.*?# PYROVISION_SIGNER_END", re.S)
    check(signer.search(pad) is not None and signer.search(pad).group(0) == signer.search(vdd).group(0),
          "both driver scripts have the same signer rule")
    check(re.search(r"X509Store|Import-Certificate|Cert:", pad) is None, "the gamepad driver script opens no certificate store")
    check(all("PublishedName" not in s and ".Driver -match" in s and ".OriginalFileName -split" in s
              for s in (pad, cleanup)), "the gamepad package is found by its file name, not by a full path")
    uninstall = vdd.split("if ($Uninstall) {")[-1].split("\n}\n")[0]
    check(re.search(r"if \(\$script:rebootRequired\) \{\s*Write-DriverRestartRequired\s*exit 3010", uninstall) is not None,
          "an uninstall that needs a restart says so (3010)")
    sudo = read("src_assets", "windows", "drivers", "sudovda", "install.ps1")
    check(re.search(r"function Remove-SudoVdaTrustIfUnused \{\s*if \(\$CertificateOwned -ne '1'\) \{", sudo) is not None,
          "the SudoVDA certificate goes only when we added it")
    check(re.search(r"if \(\$Uninstall\) \{\s*Invoke-SudoVdaUninstall\s*Remove-SudoVdaTrustIfUnused", sudo) is not None,
          "the SudoVDA uninstall removes its certificate when no SudoVDA package remains")


@section
def engine_defaults():
    check(re.search(r"\n\s*false,\s*// vulkan_hdr_layer", read("src", "config.cpp")) is not None, "vulkan_hdr_layer defaults to off")
    misc = read("src", "platform", "windows", "misc.cpp")
    own = re.search(r"bool value_name_is_our_manifest\(.*?\n    \}\n", misc, re.S)
    check(own is not None and "own_folder" in own.group(0), "the engine removes only its own Vulkan layer registrations")


@section
def one_install():
    """Pyrovision 0.2.0: the app and the engine in one install, the engine's state moved, the
    rules made by the app's own code, the config file's setter fixed."""
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    check("FirewallException" not in custom, "no WiX firewall rules: the app's --admin firewall makes them")
    check('Value="&quot;[INSTALL_ROOT]pyrovision.exe&quot; --admin firewall"' in custom
          and 'Value="&quot;[INSTALL_ROOT]pyrovision.exe&quot; --admin firewall-remove"' in custom,
          "install and uninstall run the app's firewall verbs")
    check(re.search(r'Id="PvMoveEngineState" [^>]*Execute="deferred" Return="check"', custom) is not None
          and re.search(r'Id="PvMoveEngineStateRollback" [^>]*Execute="rollback"', custom) is not None,
          "the state move fails the install on error, and has a rollback")
    check('Action="SetPvMoveTxn" After="InstallFiles"' in patch
          and 'Action="SetPvMoveEngineStateRollback" After="SetPvMoveTxn"' in patch
          and 'Action="PvMoveEngineStateRollback" After="SetPvMoveEngineStateRollback"' in patch
          and 'Action="SetPvMoveEngineState" After="PvMoveEngineStateRollback"' in patch
          and 'Action="PvMoveEngineState" After="SetPvMoveEngineState"' in patch
          and 'Action="SetSnapshotDriverOwnership" After="PvMoveEngineStateCommit"' in patch,
          "the move's chain hangs right off InstallFiles (rollback first), and the driver steps follow it")
    check('Key="SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pyrovision"' in custom
          and '<RegistryValue Name="DisplayName" Type="string" Value="Pyrovision" KeyPath="yes" />' in custom,
          "one Apps entry, Pyrovision")
    check('DisplayName="Pyrovision"' in custom, "the service is listed as Pyrovision")
    check('Name="Pyrovision"' in custom and 'Target="[INSTALL_ROOT]pyrovision.exe"' in custom
          and 'Key="System.AppUserModel.ID" Value="app.pyrovision.host"' in custom, "one Start entry, Pyrovision, for the app")
    check('Uninstall\\PyrovisionEngine" Name="InstallLocation"' in patch, "the earlier engine's folder is read before it is removed")
    migrations = read("src_assets", "windows", "misc", "migration", "installer-migrations.ps1")
    setter = re.search(r"function Set-SunshineConfigOption \{(.*?)\n\}", migrations, re.S)
    check(setter is not None and "$present = [System.Text.RegularExpressions.Regex]::IsMatch($original, $pattern)" in setter.group(1)
          and "if (-not $present) {" in setter.group(1) and "if ($updated -ceq $original) {\n        $separator" not in setter.group(1),
          "a key already set to the value isn't added again")
    check("Remove-DuplicateConfigKeys -ConfigPath $configPath -Names $script:ManagedConfigKeys" in migrations
          and "'dd_use_sunshine_virtual_display_driver'" in migrations, "repeated lines of the keys it writes go")
    dedupe = re.search(r"function Remove-DuplicateConfigKeys \{(.*?)\n\}", migrations, re.S)
    check(dedupe is not None and "-not $first.ContainsKey($name)" in dedupe.group(1)
          and "$first[$name] -ne $i" in dedupe.group(1) and "-match" not in dedupe.group(1),
          "of a repeated key the first line stays, matched case-sensitively as the engine reads it")
    tail = migrations.split("# Pyrovision: after the migrations above")
    check(len(tail) == 2 and "Remove-DuplicateConfigKeys" not in tail[0].split("$changedAny = $false")[-1]
          and "Remove-DuplicateConfigKeys -ConfigPath $configPath" in tail[1],
          "the repeats go after every migration that can add a line")
    config_source = read("src", "config.cpp")
    parse = re.search(r"parse_config\(const ::std::string_view &file_content\) \{(.*?)\n  \}", config_source, re.S)
    check(parse is not None and "vars.emplace(std::move(*var));" in parse.group(1),
          "the engine keeps the first line of a repeated key (emplace); the installer's dedupe relies on it")
    check("'/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)(F)', '*S-1-5-32-544:(OI)(CI)(F)', '*S-1-5-32-545:(OI)(CI)(RX)'" in migrations
          and "/inheritance:e" not in migrations.split("Repair-ConfigAclInheritance")[1].split("$configFiles")[0],
          "config\\ gets a protected access list, not the parent's")
    move = read("src_assets", "windows", "misc", "migration", "move-engine-state.ps1")
    marker = "# Same drive: a rename, never a copy. Another drive: a copy, compared, then renamed into place."
    body = move.split(marker)[1] if marker in move else ""
    check("$moveMode = if ($sameDrive) { 'rename' } else { 'copy' }" in body
          and "[System.IO.Path]::GetPathRoot($old), [System.IO.Path]::GetPathRoot($new)" in body
          and "if ($moveMode -eq 'rename') {\n    try {" in body
          and "[Pyrovision.SafeFs]::MoveFolder($oldConfig, $new, 'config')" in body.split("if ($moveMode -eq 'rename') {")[1].split("} catch {")[0]
          and "[System.IO.Directory]::Move($oldConfig" not in move
          and "Copy-Item" not in move and "config-moved-old" not in move,
          "the same drive is one rename of the folder; only another drive copies")
    check("if ((Get-Win32Code $_) -ne 17) {" in body and body.index("if ((Get-Win32Code $_) -ne 17) {") < body.index("$moveMode = 'copy'"),
          "a failed rename falls back to the copy only for ERROR_NOT_SAME_DEVICE (another volume)")
    copy = body.split("if ($moveMode -eq 'copy') {")[1] if "if ($moveMode -eq 'copy') {" in body else ""
    steps = ["Add-Step 'incoming=1'", "$link = Find-Link $oldConfig", "[void][System.IO.Directory]::CreateDirectory($incoming)",
             "[void][System.IO.Directory]::CreateDirectory((Join-Path $incoming 'credentials'))", "Protect-ConfigFolder $incoming",
             "$copied = Copy-TreeWithoutLinks $oldConfig $incoming", "Assert-SameTree $incoming $copied",
             "Add-Step 'copied=1'", "[System.IO.Directory]::Move($incoming, $newConfig)"]
    check(all(s in copy for s in steps) and [copy.index(s) for s in steps] == sorted(copy.index(s) for s in steps),
          "the copy: config.incoming with config\\'s and credentials\\'s lists first, copied without links, every file "
          "compared, copied=1 recorded, then renamed into place")
    safe = read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs")
    copy_file = safe.split("static void CopyFile(")[1].split("\n    }\n")[0] if "static void CopyFile(" in safe else ""
    check("$incoming = Join-Path $new 'config.incoming'" in move
          and "sha.TransformBlock(buffer, 0, count, null, 0);" in copy_file and "written = sha.ComputeHash(check);" in copy_file
          and "differs in the copy (SHA-256)" in copy_file and "FileMode.CreateNew" in copy_file
          and "if ($copyFiles.Count -ne $Copied)" in move, "every file's SHA-256 is compared, nothing is overwritten, and no file is extra")
    copier = re.search(r"static int CopyFolder\(.*?\n    \}", safe, re.S)
    check(copier is not None and "OpenIn(source, name," in copier.group(0)
          and copier.group(0).index("ATTR_REPARSE_POINT) != 0) throw") < copier.group(0).index("CopyFile(handle")
          and "LinkCount(handle) > 1) throw" in copier.group(0)
          and "[Pyrovision.SafeFs]::CopyTree($From, $To)" in move and "[System.IO.File]::Copy" not in move,
          "the copy goes through handles and never follows a link: any link fails it")
    check(body.index("Add-Step \"from=$old\"") < body.index("[System.IO.Directory]::Move") and "moved=1" not in move
          and body.index("Add-Step 'copied=1'") < body.index("[System.IO.Directory]::Move($incoming, $newConfig)")
          and body.index("[System.IO.Directory]::Move($incoming, $newConfig)") < body.index("Protect-ConfigFolder $newConfig"),
          "recorded before the rename or copy (copied=1 before the copy is renamed into place), protected again after it; no moved= flag")
    check("Move-FolderWithRetry $newConfig $back" in move, "the rollback renames it back")
    storage = read("src", "state_storage.cpp")
    check("PROTECTED_DACL_SECURITY_INFORMATION" in storage and "protect_engine_config_directory(dir)" in storage,
          "the engine keeps its config folder's protected access list at each start")


@section
def one_install_review():
    """The step 4 security review's fixes."""
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    template = read("packaging", "windows", "wix", "WIX.template.in")
    move = read("src_assets", "windows", "misc", "migration", "move-engine-state.ps1")
    safe = read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs")
    app = read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1")
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    check("config.move-transaction" in move and "Get-Content -LiteralPath $marker" not in move
          and "if ($Action -eq 'Commit')" in move, "the rollback acts only on this transaction's own record")
    check(re.search(r'Id="PvMoveEngineStateCommit" [^>]*Execute="commit"', custom) is not None
          and 'Action="PvMoveEngineStateCommit"' in patch, "a commit action clears the move's record")
    reset = custom.split('Id="SetResetAcls"')[1].split("/>")[0]
    check(re.search(r'Id="ResetAcls" [^>]*Return="check"', custom) is not None and "/inheritance:r" in reset
          and "/reset" not in reset and "/T" not in reset and 'Action="SetResetAcls" After="CreateFolders"' in patch,
          "the install folder gets a protected access list before any file is copied, nothing inside is reset")
    check(re.search(r'Id="PvSetOwner" [^>]*Return="check"', custom) is not None and "/setowner *S-1-5-32-544" in custom,
          "Administrators own the install folder")
    check(patch.count('Action="PvRootOutsideProgramFiles" After="CostFinalize"') == 2,
          "only in Program Files\\Pyrovision, in both sequences")
    check('-Transaction &quot;[PvMoveTxn]&quot;' in custom and custom.count('-Transaction &quot;[PvMoveTxn]&quot;') == 3
          and "Test-OwnRecord" in move, "the move's record is this transaction's alone")
    check(".pyrovision-moved-from" not in move and "config-moved-old" not in read("src", "main.cpp"), "nothing is kept aside, so nothing to clean up later")
    check('selectedPath = NormalizeInstallPath(InstallerRunner.DefaultInstallDirectory);' in cs and "PreserveCliInstallDirectory" not in cs
          and "INSTALL_ROOT isn't accepted" in cs, "the setup has no folder choice and passes none on")
    check(re.search(r'Id="PvAppRemoveUserData" [^>]*Impersonate="yes"', custom) is not None, "the user's data is removed as the user")
    check("function Remove-WithoutLinks" in app and "HKEY_USERS" not in app.split("RemoveUserData, as the user")[1] and "RemoveMovedState" not in app,
          "no link is followed, and no other account's folders are read")
    check("GetFolderPath('ProgramFiles')" in app, "the 0.1.x uninstaller runs only from Program Files")
    # VM 0021 #4, #5, #11: the separate Host's leftovers, by its exact program path, once it is gone
    install = app.split("if ($Action -eq 'Install') {")[1].split("if ($Action -eq 'Uninstall') {")[0]
    check("$oldHostExes = @((Join-Path $programFiles 'Pyrovision Host\\pyrovision-host.exe'))" in install
          and "Where-Object { -not (Test-Path -LiteralPath $_) }" in install,
          "the old Host's leftovers: only for its exact program paths, and only once that program is gone")
    check("($goneExes -icontains [Environment]::ExpandEnvironmentVariables($target))" in install
          and "[IO.FileAttributes]::ReparsePoint" in install and "GetFolderPath('CommonDesktopDirectory')" in install,
          "a dead 'Pyrovision Host.lnk' (all users' Start menu and desktop) goes when it points at the old program, never a link")
    check("($goneExes -icontains [Environment]::ExpandEnvironmentVariables($program))" in install
          and "Remove-NetFirewallRule -Name $rule.Name -PolicyStore PersistentStore" in install
          and "Remove-NetFirewallRule -DisplayName" not in install,
          "firewall rules go only when their program is exactly the old Host's (by rule name, the local store)")
    check("'HKLM:\\SOFTWARE\\Pyrovision\\Pyrovision Host'" in install and "$k.SubKeyCount -gt 0" in install
          and "-not (Test-Path -LiteralPath $legacyKey)" in install,
          "the old Host's NSIS keys go once it is no longer installed")
    check('Property="PVNEWERINSTALLED"' in template and 'PVALLOWDOWNGRADE = "1"' in template, "a downgrade must be asked for")
    check("FindSidecarMsi" not in cs and "EnsureAdminOwnedDirectory(cacheRoot)" in cs, "the MSI cache is ours, and no stray MSI is used")
    check('icacls "%NEW_DIR%" /reset' not in read("src_assets", "windows", "misc", "migration", "migrate-config.bat"),
          "config\\'s access list isn't reset before it is protected")

    # Round 7. The check before InstallInitialize: read-only, refuses a doomed move while nothing is changed.
    vbs = read("packaging", "windows", "wix", "remove_conflicting_products.vbs")
    check('<CustomAction Id="PvCheckEngineStateMove" BinaryKey="RemoveConflictingProductsVbs" VBScriptCall="CheckEngineStateMove" Execute="immediate" Return="ignore" />' in custom
          and '<CustomAction Id="PvMoveRefused" Error="[PvMoveRefusal]"/>' in custom,
          "the move's check is the VBScript's, and its refusal an Error action with the check's text")
    check('<Custom Action="PvCheckEngineStateMove" Before="InstallInitialize">NOT Installed AND NOT REMOVE</Custom>' in patch
          and '<Custom Action="PvMoveRefused" After="PvCheckEngineStateMove">NOT Installed AND NOT REMOVE AND PvMoveRefusal</Custom>' in patch,
          "the check and its refusal run at every first install or upgrade, before InstallInitialize")
    check('<Property Id="PvMoveMode" Value="none"/>' in patch and 'Id="PvMoveRefusal"' not in patch,
          "the check's properties are private, mixed case (no command line sets them)")
    checker = re.search(r"\nFunction CheckEngineStateMove\(\)(.*?)\nEnd Function", vbs, re.S)
    files = re.search(r"\nPrivate Function FilesInUseCheck\(folder, mode\)(.*?)\nEnd Function", vbs, re.S)
    body = (checker.group(1) if checker else "") + (files.group(1) if files else "")
    check(checker is not None and files is not None
          and 'Session.Property("PVOLDENGINEROOT")' in body and 'Session.Property("INSTALL_ROOT")' in body
          and 'Session.Property("PvMoveMode") = mode' in body and 'mode = "rename"' in body and 'mode = "copy"' in body
          and "fso.GetDriveName(oldRoot), fso.GetDriveName(newRoot)" in body,
          "the check reads the old and new folders and decides rename (same drive) or copy (another drive)")
    check("[System.IO.File]::Open($c.FullName, 'Open', 'Read', 'None')" in body and "if ($held -gt 0) { exit 10 }" in body
          and "$w -ne 32 -and $w -ne 33" in body and 'env("PV_MOVE_CHECK_DIR") = folder' in body
          and "$env:PV_MOVE_CHECK_DIR" in body and "ElseIf code = 10 Then" in body,
          "a file open elsewhere (a sharing violation on an exclusive open) refuses; the path goes in the environment, never in the code")
    code = re.sub(r"(?m)^\s*'.*$", "", body)
    check(not re.search(r"(?i)msiexec|\.Delete|DeleteFile|DeleteFolder|MoveFile|MoveFolder|CopyFile|CopyFolder|CreateFolder|CreateTextFile|"
                        r"OpenTextFile|Remove-Item|Rename-Item|Move-Item|Copy-Item|Set-Acl|icacls|WriteAll|Out-File|Set-Content|Add-Content|'Write'|ReadWrite",
                        code),
          "the check only reads: nothing is written, moved, copied or deleted")
    check(checker is not None and checker.group(1).count('Session.Property("PvMoveRefusal") = "Pyrovision') == 3
          and checker.group(1).lstrip().startswith('On Error Resume Next\n    CheckEngineStateMove = 1\n    Session.Property("PvMoveMode") = "none"\n    Session.Property("PvMoveRefusal") = ""'),
          "the check starts from nothing to move and no refusal; it refuses for a file in use, a link, or no room for the copy")
    check('-Mode &quot;[PvMoveMode].&quot;' in custom.split('Id="SetPvMoveEngineState"')[1].split("/>")[0],
          "the move gets the check's decision")
    # Rollback: from the disk, loud, never one identity picked
    rollback = move.split("if ($Action -eq 'Rollback') {")[1].split("\n# Move.")[0] if "if ($Action -eq 'Rollback') {" in move else ""
    check(re.search(r'Id="PvMoveEngineStateRollback" [^>]*Execute="rollback" Return="check"', custom) is not None,
          "a failed rollback of the move fails loudly (Return=check)")
    check("$oldThere = Test-Path -LiteralPath $back -PathType Container" in rollback
          and "$newThere = Test-Path -LiteralPath $newConfig -PathType Container" in rollback
          and "} elseif (-not $oldThere -and $newThere) {" in rollback and "$steps['moved']" not in rollback,
          "the rollback decides from the disk (old config missing, new one there), not from a flag")
    back = rollback.split("} elseif (-not $oldThere -and $newThere) {")[1] if "} elseif (-not $oldThere -and $newThere) {" in rollback else ""
    check(back.index("Stop-OurProcesses") < back.index("Move-FolderWithRetry $newConfig $back") if "Stop-OurProcesses" in back and "Move-FolderWithRetry" in back else False,
          "our processes stop before the folder moves back")
    retry = re.search(r"function Move-FolderWithRetry\(.*?\n\}", move, re.S)
    check(retry is not None and "if ($attempt -ge 5) { throw }" in retry.group(0) and "Stop-OurProcesses" in retry.group(0),
          "the move back is tried a few times, then fails")
    stopper = re.search(r"function Stop-OurProcesses \{.*?\n\}", move, re.S)
    check(stopper is not None and "@('pyrovision-service', 'pyrovision-engine', 'pyrovision')" in stopper.group(0)
          and "$dirs = @($new, (Join-Path $new 'tools'))" in stopper.group(0)
          and "($dirs -icontains [System.IO.Path]::GetDirectoryName($path))" in stopper.group(0),
          "only our programs, and only from the install folder or its tools folder")
    check("} elseif ($oldThere -and $newThere) {\n            # Never pick one" in rollback and "both are kept" in rollback,
          "both folders there: both kept and logged, none picked")
    check("if ($failures.Count -gt 0) {" in rollback and "exit 1" in rollback and "Write-Failure" in rollback
          and "SilentlyContinue" not in rollback,
          "a rollback that can't finish logs ERROR lines and exits non-zero, never silently")
    copy_back = rollback.split("if ($steps['mode'] -eq 'copy') {")[1].split("} elseif (-not $oldThere -and $newThere) {")[0] \
        if "if ($steps['mode'] -eq 'copy') {" in rollback else ""
    check("} elseif ($newThere -and $steps['copied']) {\n                try { Remove-TreeWithoutLinks $newConfig" in copy_back
          and "if (-not $oldThere) {\n                $failures +=" in copy_back and "Move-FolderWithRetry" not in copy_back
          and "Directory]::Move" not in copy_back,
          "a copy is rolled back as a copy (by mode=copy): never renamed, only the copy deleted, and only while the source is there")
    both = rollback.split("} elseif ($oldThere -and $newThere) {\n            # Never pick one")[1].split("} elseif")[0] \
        if "} elseif ($oldThere -and $newThere) {\n            # Never pick one" in rollback else ""
    check('$failures += "both $back and $newConfig are there (an identity' in both and "Write-Failure" not in both,
          "both folders there after a rename: a failure, so the record stays")
    # The old folder goes at the commit (only when empty); a copy's source too, never through a link
    moving = move.split("\n# Move.")[1] if "\n# Move." in move else ""
    check("Directory]::Delete" not in moving and "Remove-Item -LiteralPath $old" not in moving and "Remove-TreeWithoutLinks $oldConfig" not in moving,
          "the move deletes nothing of the earlier folder")
    commit = move.split("if ($Action -eq 'Commit') {")[1].split("if ($Action -eq 'Rollback') {")[0] if "if ($Action -eq 'Commit') {" in move else ""
    check("-not (Test-IsLink $folder)" in commit and "-not (Get-ChildItem -LiteralPath $from -Force)" in commit
          and "[System.IO.Directory]::Delete($from, $false)" in commit,
          "the commit removes the earlier engine's folder only when empty and not a link")
    check("if ($steps['copied'] -and (Test-Path -LiteralPath $source -PathType Container)) {" in commit
          and "Remove-TreeWithoutLinks $source" in commit and "Remove-Item -LiteralPath $source" not in commit,
          "the commit removes a copy's source, never through a link")
    check("$stranger = [Pyrovision.SafeFs]::FindStranger($source)" in commit
          and commit.index("} elseif ($stranger) {") < commit.index("Remove-TreeWithoutLinks $source"),
          "the commit never deletes a source tree SYSTEM or Administrators don't own, all of it")
    remover = re.search(r"function Remove-TreeWithoutLinks\(.*?\n\}", move, re.S)
    remove_in = re.search(r"public static string RemoveIn\(.*?\n    \}", safe, re.S)
    check(remover is not None and "[Pyrovision.SafeFs]::OpenFolder((Split-Path -Parent $full))" in remover.group(0)
          and "[Pyrovision.SafeFs]::RefuseLinks -bor [Pyrovision.SafeFs]::AdminOwnedOnly" in remover.group(0)
          and remove_in is not None and remove_in.group(0).index("FindLinkOrStranger(handle") < remove_in.group(0).index("Empty(handle")
          and "Remove-TreeChecked" not in move and "-Recurse" not in remover.group(0),
          "a tree goes by handle, only when it holds no link and SYSTEM or Administrators own all of it, each entry looked at again")
    # Links at any depth refuse the move, in either mode, before anything changes
    moving_head = moving.split("if (Test-Path -LiteralPath $newConfig -PathType Container) {\n    if (Test-HasIdentity $newConfig)")[0] if moving else ""
    check("try { $link = Find-Link $oldConfig }" in moving_head and "if ($link) {\n    throw" in moving_head
          and "[Pyrovision.SafeFs]::FindLink($Path)" in move and "Test-IsLink (Get-Item -LiteralPath $oldConfig -Force)" not in move,
          "a link anywhere in the old config\\ refuses the move in either mode, before any set-aside or rename")
    check("if ($held -gt 0) { exit 10 }; if ($links -gt 0) { exit 11 }" in vbs and "$copy -and $links" not in vbs,
          "the check before InstallInitialize refuses a link at any depth in either mode")
    renamed = moving.split("if ($moveMode -eq 'rename') {\n        # Ours now")[1] if "if ($moveMode -eq 'rename') {\n        # Ours now" in moving else ""
    check("Protect-MovedConfig $newConfig" in renamed, "after a rename the folder is looked at again, protected, and looked at once more")
    mover = re.search(r"function Protect-MovedConfig\(.*?\n\}", move, re.S)
    check(mover is not None and mover.group(0).index("Find-Link $ConfigDir") < mover.group(0).index("Protect-ConfigFolder $ConfigDir"),
          "links looked for before the protection (whose walk refuses any planted since)")
    protect = re.search(r"function Protect-ConfigFolder\(.*?\n\}", move, re.S)
    protect = protect.group(0) if protect else ""
    check("icacls" not in move.split("<#")[-1].split("#>")[-1].replace("No icacls", "") and "Get-Acl" not in move
          and "[Pyrovision.SafeFs]::SecureConfig($ConfigDir)" in protect,
          "the move sets owners and lists by handle (SafeFs.SecureConfig), never icacls on a path")
    secure = re.search(r"public static void SecureConfig\(.*?\n    \}", safe, re.S)
    secure = secure.group(0) if secure else ""
    order = ["FindLinkOrStranger(config, full, false)", 'OpenIn(config, "credentials"', "SetList(credentials, admins, closed, true, true)",
             "SecureChildren(credentials,", "SetList(config, admins, open, true, true)", 'SecureChildren(config, full, admins, open, "credentials")']
    check(all(x in secure for x in order) and [secure.index(x) for x in order] == sorted(secure.index(x) for x in order),
          "SecureConfig: the tree looked at first, credentials\\ closed (and its entries) before config\\ and the rest; "
          "credentials\\ never gets config\\'s list")
    children = re.search(r"static void SecureChildren\(.*?\n    \}", safe, re.S)
    children = children.group(0) if children else ""
    check(children.index("CheckEntry(handle, at)") < children.index("SetList(handle,") < children.index("SecureChildren(handle,")
          if all(x in children for x in ("CheckEntry(handle, at)", "SetList(handle,", "SecureChildren(handle,")) else False,
          "each entry checked (no link, one name) on its own handle, its list set before it is listed")
    check("SetKernelObjectSecurity(handle, info, bytes)" in safe and "LinkCount(handle) > 1) throw" in safe,
          "owner and list set through the checked handle; a hard link refuses")
    # credentials\: SYSTEM and Administrators only, any other explicit entry removed
    migrations = read("src_assets", "windows", "misc", "migration", "installer-migrations.ps1")
    check("S-1-5-32-545:(R)" not in migrations
          and "@($credentialsDir, '/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)(F)', '*S-1-5-32-544:(OI)(CI)(F)')" in migrations
          and "Remove-OtherAclEntries -Path $credentialsDir -Keep @('S-1-5-18', 'S-1-5-32-544')" in migrations
          and "Remove-OtherAclEntries -Path $configDir -Keep @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-32-545')" in migrations,
          "the migrations leave only SYSTEM and Administrators on credentials\\ (no Users read)")
    check("var closed = new[] { new KeyValuePair<SecurityIdentifier, int>(system, FullControl), new KeyValuePair<SecurityIdentifier, int>(admins, FullControl) };" in safe
          and "new KeyValuePair<SecurityIdentifier, int>(users, ReadAndExecute)" in safe,
          "the move leaves only SYSTEM and Administrators on credentials\\, Users read on the rest")
    # The helper is precompiled at build time and loaded by full path, never compiled on the PC
    cmake = read("cmake", "packaging", "windows.cmake")
    builder = read("packaging", "windows", "safe-fs", "build_safe_fs.ps1")
    check('install(FILES "${PYROVISION_SAFE_FS_DLL}"' in cmake and "build_safe_fs.ps1" in cmake
          and "add_dependencies(package_msi pyrovision_safe_fs)" in cmake and "/target:library" in builder,
          "pyrovision-safe-fs.dll is built with the package and installed beside the scripts")
    for script, name in ((move, "move-engine-state.ps1"), (read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1"), "factory-reset-appdata.ps1")):
        check("Add-Type" not in script and "[System.Reflection.Assembly]::LoadFile((Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'))" in script,
              f"{name} loads the precompiled DLL by full path, compiles nothing")
    check(not list((ROOT / "src_assets" / "windows" / "misc" / "migration").glob("*.cs")), "no C# source among the installed scripts")
    # Nothing written as SYSTEM by name in the system Temp folder (users create names there first)
    svc = read("tools", "sunshinesvc.cpp")
    http = read("src", "httpcommon.cpp")
    pdir = read("src", "platform", "windows", "protected_data_dir.h")
    check("GetTempPathW" not in svc and "pyrovision::protected_data_dir()" in svc
          and 'temp_directory_path() / "sunshine-ca-bundle.pem"' not in http and "pyrovision::protected_data_dir()" in http,
          "the service's log and the CA bundle go to ProgramData\\Pyrovision\\Engine, not Temp")
    check('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)' in pdir and "FILE_FLAG_OPEN_REPARSE_POINT" in pdir
          and "owned_by_system_or_administrators(handle)" in pdir and "PROTECTED_DACL_SECURITY_INFORMATION" in pdir,
          "that folder: made SYSTEM and Administrators only, never a link, owned by them, its list set again")
    fr = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    check("Remove-Known $programData (Join-Path $ourData 'Engine') @('pyrovision-engine.log', 'ca-bundle.pem')" in fr,
          "the uninstall removes them there")
    msi = fr.split("function Get-MsiUpgradeCode")[1].split("\n}\n")[0] if "function Get-MsiUpgradeCode" in fr else ""
    check("} finally {" in msi and "FinalReleaseComObject($com)" in msi.split("} finally {")[1],
          "the MSI's COM objects are released in finally, so its cache entry can go")
    mover_cs = re.search(r"public static void MoveFolder\(.*?\n    \}\n", safe, re.S)
    mover_cs = mover_cs.group(0) if mover_cs else ""
    order = ["OpenFolderFor(full, DELETE | READ_CONTROL)", "FindLinkOrStranger(source, full, false)", "OpenFolder(toParent)",
             "RenameInto(source, parent, name,"]
    rename_cs = re.search(r"static void RenameInto\(.*?\n    \}\n", safe, re.S)
    rename_cs = rename_cs.group(0) if rename_cs else ""
    check(all(x in mover_cs for x in order) and [mover_cs.index(x) for x in order] == sorted(mover_cs.index(x) for x in order)
          and "NtSetInformationFile(source, out status, buffer, (uint)size, 10)" in rename_cs
          and "for (int i = 0; i < size; i++) Marshal.WriteByte(buffer, i, 0);" in rename_cs,
          "the same-drive move: one handle opened, looked at for links, and that handle renamed into the install folder's handle"
          " (flags 0: never replacing)")
    # FILE_RENAME_INFORMATION's first byte is ReplaceIfExists: zeroed, and nothing writes at 0-7
    # after (review of track W, L1): only RootDirectory (8), FileNameLength (16) and the name (20)
    writes = re.findall(r"Marshal\.(Write\w+|Copy|StructureToPtr)\(([^;]*)\);", rename_cs)
    check([(w, a.split(",")[1].strip() if w.startswith("Write") else a) for w, a in writes]
          == [("WriteByte", "i"), ("WriteIntPtr", "8"), ("WriteInt32", "16"),
              ("Copy", "text, 0, new IntPtr(buffer.ToInt64() + 20), text.Length")]
          and "int size = 20 + text.Length + 2;" in rename_cs,
          f"RenameInto's ReplaceIfExists stays 0: the buffer is zeroed and written only at 8, 16 and 20 ({writes})")
    check("unchecked((int)0x80070000) | (error & 0xFFFF)" in safe, "a failed rename keeps its Win32 code (ERROR_NOT_SAME_DEVICE falls back to the copy)")
    record = re.search(r"function New-Record \{.*?\n\}", move, re.S)
    check(record is not None and "SetAccessRuleProtection($true, $false)" in record.group(0)
          and "@('S-1-5-18', 'S-1-5-32-544')" in record.group(0)
          and move.index("New-Record\nAdd-Step \"txn=$Transaction\"") > 0 if "New-Record\nAdd-Step \"txn=$Transaction\"" in move else False,
          "the move's record is readable by SYSTEM and Administrators only, made before its first line")
    rename_back = rollback.split("} elseif (-not $oldThere -and $newThere) {")[1].split("} elseif")[0] if "} elseif (-not $oldThere -and $newThere) {" in rollback else ""
    check(rename_back and "SafeFs" not in rename_back and "Remove-TreeWithoutLinks" not in rename_back and "Find-Link" not in rename_back
          and "Use-SafeFs" not in move.split("function Move-FolderWithRetry")[1].split("\n}\n")[0]
          and "Use-SafeFs" not in move.split("function Stop-OurProcesses")[1].split("\n}\n")[0],
          "the rollback of a rename never loads the DLL")
    # engine.conf: forward-slash paths too; the way back loses what changed since the upgrade
    check("@($From.Replace('\\', '/'), $To.Replace('\\', '/'))" in move, "paths written with / are pointed at the new folder too")
    check("r24 reads sunshine.conf, which is the file as it was at the upgrade: settings changed since the\nupgrade (they are in engine.conf) are lost on the way back." in move,
          "the way back says settings changed since the upgrade are lost")
    # A setup build without the app's licence fails, unless explicitly allowed
    boot = read("packaging", "windows", "bootstrapper", "build_bootstrapper.ps1")
    licence = boot.split("if (-not $UninstallOnly) {\n    if (-not [string]::IsNullOrWhiteSpace($AppLicensePath)")[1].split("\n}\n")[0] if "if (-not $UninstallOnly) {\n    if (-not [string]::IsNullOrWhiteSpace($AppLicensePath)" in boot else ""
    check("[switch]$AllowMissingAppLicense," in boot and "} elseif ($AllowMissingAppLicense) {" in licence
          and re.search(r"\} else \{\s*throw \"No app licence", licence) is not None,
          "a setup build without the app's licence fails unless -AllowMissingAppLicense is given; the uninstaller needs none")


# Windows Installer's standard actions in InstallExecuteSequence and InstallUISequence, by their
# standard sequence numbers (WiX 3 defaults), in the order the sequences run them.
STANDARD_EXECUTE = {
    "FindRelatedProducts": 25, "AppSearch": 50, "LaunchConditions": 100, "ValidateProductID": 700,
    "CostInitialize": 800, "FileCost": 900, "CostFinalize": 1000, "InstallValidate": 1400,
    "InstallInitialize": 1500, "RemoveExistingProducts": 1501, "ProcessComponents": 1600,
    "UnpublishFeatures": 1800, "StopServices": 1900, "DeleteServices": 2000,
    "RemoveRegistryValues": 2600, "RemoveFiles": 3500, "RemoveFolders": 3600,
    "CreateFolders": 3700, "MoveFiles": 3800, "InstallFiles": 4000, "WriteRegistryValues": 5000,
    "InstallServices": 5800, "StartServices": 5900, "RegisterUser": 6000, "RegisterProduct": 6100,
    "PublishFeatures": 6300, "PublishProduct": 6400, "InstallFinalize": 6600,
}
STANDARD_UI = {
    "FindRelatedProducts": 25, "AppSearch": 50, "LaunchConditions": 100, "ValidateProductID": 700,
    "CostInitialize": 800, "FileCost": 900, "CostFinalize": 1000, "MigrateFeatureStates": 1200,
    "ExecuteAction": 1300,
}
WIX = "{http://schemas.microsoft.com/wix/2006/wi}"
# Component GUIDs used by an earlier release for a key path that has since moved: never again.
RETIRED_COMPONENT_GUIDS = {
    "{CBA8A3D9-5A2A-4F76-9923-5B23D1EDFBB6}": r"ApolloSvc, Engine\tools\sunshinesvc.exe (r18-r24)",
    "{7229349C-BC66-4A1D-8019-9546CBD2620B}": "Fw_Exceptions (r18-r24)",
}


def sequence_order(patch_xml, sequence, standard):
    """The order Windows Installer runs a sequence in, placed as WiX places Before/After: each
    standard action becomes [its Before actions, each expanded the same way] + itself + [its
    After actions, likewise], in authoring order. Returns (order, entries, problems)."""
    import xml.etree.ElementTree as ET
    root = ET.fromstring(patch_xml)
    entries, problems = [], []
    for seq in root.iter(sequence):
        for node in seq:
            attrs = set(node.attrib)
            action = node.get("Action")
            if node.tag != "Custom" or not action:
                problems.append(f"{sequence}: an entry of unknown shape {node.tag} {sorted(attrs)}")
                continue
            if "Sequence" in attrs or len({"Before", "After"} & attrs) != 1 or attrs - {"Action", "Before", "After"}:
                problems.append(f"{sequence}: {action} is placed in a shape this test doesn't know ({sorted(attrs)})")
                continue
            how = "Before" if "Before" in attrs else "After"
            entries.append((action, how, node.get(how), (node.text or "").strip()))
    before, after = {}, {}
    for action, how, anchor, _ in entries:
        (before if how == "Before" else after).setdefault(anchor, []).append(action)

    def expand(name, depth=0):
        if depth > 300:
            raise RecursionError(name)
        out = []
        for b in before.get(name, []):
            out += expand(b, depth + 1)
        out.append(name)
        for a in after.get(name, []):
            out += expand(a, depth + 1)
        return out

    order = []
    for name in sorted(standard, key=standard.get):
        order += expand(name)
    placed = set(order)
    for action, how, anchor, _ in entries:
        if action not in placed:
            problems.append(f"{sequence}: {action} has no place ({how} {anchor}, which isn't in the sequence)")
    return order, entries, problems


def custom_action_shapes(custom_xml):
    """Every <CustomAction>, by the shape that says what it runs: 'set' (Property and Value),
    'exec' (WixCA's QuietExec of a property), 'script' (a VBScript in the Binary table), 'error'.
    Anything else is a problem: this test must know what each action runs."""
    import xml.etree.ElementTree as ET
    root = ET.fromstring(custom_xml)
    shapes, values, problems = {}, {}, []
    for node in root.iter(WIX + "CustomAction"):
        a = node.attrib
        keys = set(a) - {"Id", "Execute", "Return", "Impersonate"}
        if keys == {"Property", "Value"}:
            shapes[a["Id"]] = "set"
            values.setdefault(a["Property"], []).append((a["Id"], a["Value"]))
        elif keys == {"BinaryKey", "DllEntry"} and a["BinaryKey"] == "WixCA" and a["DllEntry"] in ("WixQuietExec", "WixQuietExec64", "CAQuietExec"):
            shapes[a["Id"]] = "exec"
        elif keys == {"BinaryKey", "VBScriptCall"}:
            shapes[a["Id"]] = "script"
        elif keys == {"Error"}:
            shapes[a["Id"]] = "error"
        else:
            problems.append(f"CustomAction {a.get('Id')} has a shape this test doesn't know: {sorted(keys)}")
    return shapes, values, problems


# The only actions that run a command (QuietExec) or run deferred, rollback or commit, that may
# sort before InstallFiles on an install, repair or upgrade: the install folder's own access list
# and owner (icacls by full path, right after CreateFolders, before any file is copied), and the
# quiet service stop and process kill (PowerShell by full path, our service and programs only).
# Every other one, whatever path it builds (from [INSTALL_ROOT], [ProgramFiles64Folder] or any
# other property), must sort after InstallFiles, unless its condition is a pure full uninstall.
ALLOWED_BEFORE_INSTALL_FILES = {
    "ResetAcls": "the install folder's protected list, before any file is copied",
    "PvSetOwner": "Administrators own the install folder",
    "StopSvcQuiet": "the service stops (deferred, after InstallInitialize)",
    "StopSvcQuietImmediate": "the service stops before InstallValidate (UI levels below full)",
    "KillProcsQuietImmediate": "our processes end before InstallValidate (UI levels below full)",
    # Immediate VBScript (remove_conflicting_products.vbs, from the Binary table, not the install
    # folder); each reads the registry or the old install's config\ and writes nothing
    "FindOtherStreamHost": "VBScript: another installed host, from the Uninstall keys (launch condition)",
    "DecideDriverClaim": "VBScript: may this install claim drivers already present (registry, related products)",
    "PvCheckEngineStateMove": "VBScript: the state move's read-only check (PowerShell by full path, the old config\\)",
    "RemoveConflictingProducts": "VBScript: refuses while a conflicting product is installed (Uninstall keys)",
}
# The only immediate actions in the UI sequence that run code (VBScript), before or after the files
ALLOWED_IN_UI_SEQUENCE = {
    "FindOtherStreamHost": "names another installed host for the launch condition",
    "RepairCompletePrompt": "the repair's done message, after ExecuteAction",
}
# The only setters of QtExecCmdLine, the command an immediate CAQuietExec runs: each is the action
# right before the one that runs it, with the same condition
ALLOWED_QTEXEC_SETTERS = {
    "SetStopSvcQuietImmediate": "StopSvcQuietImmediate",
    "SetKillProcsQuietImmediate": "KillProcsQuietImmediate",
}


def pure_remove(condition):
    """A condition that holds only on a full uninstall: REMOVE="ALL" as one of its top-level AND
    parts (an OR only inside parentheses, so it can't bypass that part)."""
    c = condition.replace("&quot;", '"')
    top = c
    while re.search(r"\([^()]*\)", top):
        top = re.sub(r"\([^()]*\)", "X", top)
    return not re.search(r"\bOR\b", top, re.I) and any(p.strip() == 'REMOVE="ALL"' for p in re.split(r"\bAND\b", top))


@section
def install_order():
    """No action that runs or reads a file of the install folder sorts before InstallFiles on an
    install: positions from WiX's exact placement, every action and entry accounted for."""
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    order, entries, problems = sequence_order(patch, "InstallExecuteSequence", STANDARD_EXECUTE)
    ui_order, ui_entries, ui_problems = sequence_order(patch, "InstallUISequence", STANDARD_UI)
    shapes, values, shape_problems = custom_action_shapes(custom)
    for p in problems + ui_problems + shape_problems:
        check(False, p)
    pos = {a: i for i, a in enumerate(order)}
    conditions = {a: c for a, _, _, c in entries}
    for action in shapes:
        check(action in pos or action in ui_order, f"CustomAction {action} has a place in a sequence")
    for action, _, _, _ in entries + ui_entries:
        check(action in shapes or action in STANDARD_EXECUTE or action in STANDARD_UI,
              f"{action} in a sequence is a known action")
    # Every action that runs something: a QuietExec (any Execute) or any deferred, rollback or
    # commit action, by its <CustomAction> element
    root = ET.fromstring(custom)
    executes = {n.get("Id"): (n.get("Execute") or "immediate") for n in root.iter(WIX + "CustomAction")}
    # ... and every VBScript, immediate or not: it runs code as much as a QuietExec does
    runners = sorted(a for a in shapes
                     if shapes[a] in ("exec", "script") or executes.get(a) in ("deferred", "rollback", "commit"))
    scripts = sorted(a for a in runners if shapes[a] == "script")
    check(len(scripts) >= 6, f"the order check saw the VBScript actions ({scripts})")
    for action in runners:
        check(action not in ui_order or action in ALLOWED_IN_UI_SEQUENCE,
              f"{action} runs something and is in the UI sequence (allowed there: {sorted(ALLOWED_IN_UI_SEQUENCE)})")
    for action in ALLOWED_IN_UI_SEQUENCE:
        check(shapes.get(action) == "script" and executes.get(action) == "immediate",
              f"{action} (allowed in the UI sequence) is an immediate VBScript")
    # QtExecCmdLine: the command line of every immediate QuietExec. Only the allowed setters set
    # it, each right before its runner with the same condition; Windows' PowerShell by full path,
    # without profile, inline (no script file); the only property in it besides the system
    # folder is INSTALL_ROOT, as a quoted string to compare with (MSI fixes it to Program Files)
    setters = sorted(a for a, v in values.get("QtExecCmdLine", []))
    check(setters == sorted(ALLOWED_QTEXEC_SETTERS),
          f"only {sorted(ALLOWED_QTEXEC_SETTERS)} set QtExecCmdLine: {setters}")
    immediate_exec = sorted(a for a in shapes if shapes[a] == "exec" and executes.get(a) == "immediate")
    check(immediate_exec == sorted(ALLOWED_QTEXEC_SETTERS.values()),
          f"the immediate QuietExec actions are exactly {sorted(ALLOWED_QTEXEC_SETTERS.values())}: {immediate_exec}")
    for setter, value in values.get("QtExecCmdLine", []):
        runner = ALLOWED_QTEXEC_SETTERS.get(setter)
        at = pos.get(setter)
        check(runner is not None and at is not None and at + 1 < len(order) and order[at + 1] == runner
              and conditions.get(setter) == conditions.get(runner),
              f"{setter} sets QtExecCmdLine right before {runner}, with its condition")
        check(re.match(r'^"\[System(?:64)?Folder\]WindowsPowerShell\\v1\.0\\powershell\.exe" ', value) is not None,
              f"{setter}: Windows' PowerShell by full path")
        check(re.search(r"(?i)\s-NoProfile\s", value) is not None and re.search(r"(?i)\s-(?:File|f)\s", value) is None
              and re.search(r"(?i)\s-Command\s", value) is not None,
              f"{setter}: PowerShell without profile, an inline command, no script file")
        props = set(re.findall(r"\[([A-Za-z_][A-Za-z0-9_]*)\]", value))
        check(props <= {"SystemFolder", "System64Folder", "INSTALL_ROOT"},
              f"{setter}: no property but the system folder and INSTALL_ROOT in the command: {sorted(props)}")
        check(value.count("[INSTALL_ROOT]") == value.count("('[INSTALL_ROOT]')"),
              f"{setter}: INSTALL_ROOT only as a quoted string, never a path that runs or is read")
    # The VBScript's own commands: only PowerShell from System64Folder, inline, without profile
    vbs = read("packaging", "windows", "wix", "remove_conflicting_products.vbs")
    runs = re.findall(r"(?i)\b(?:shell|wsh|oShell)\.(?:Run|Exec)\s*\(", vbs)
    check(len(runs) == 1 and 'ps = Session.Property("System64Folder") & "WindowsPowerShell\\v1.0\\powershell.exe"' in vbs
          and '""" & ps & """ -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command """' in vbs,
          f"remove_conflicting_products.vbs runs one command, PowerShell by full path, inline ({len(runs)} found)")
    check(re.search(r"(?i)\b(?:DeleteFile|DeleteFolder|MoveFile|MoveFolder|CopyFile|CopyFolder|CreateTextFile|OpenTextFile)\b", vbs) is None,
          "remove_conflicting_products.vbs changes no file")
    for name in ("RepairCompleteVbs", "RemoveConflictingProductsVbs"):
        check(f'<Binary Id="{name}" SourceFile="$(sys.SOURCEFILEDIR)' in custom, f"{name} is the package's own script (Binary table)")
    early, late = set(), 0
    for action in runners:
        if action not in pos or pure_remove(conditions.get(action, "")):
            continue
        if pos[action] < pos["InstallFiles"]:
            early.add(action)
            check(action in ALLOWED_BEFORE_INSTALL_FILES,
                  f"{action} must sort after InstallFiles (it sorts at {pos[action]}, InstallFiles at {pos['InstallFiles']}): "
                  f"only {sorted(ALLOWED_BEFORE_INSTALL_FILES)} may run before it on an install")
        else:
            late += 1
    check(early == set(ALLOWED_BEFORE_INSTALL_FILES),
          f"exactly the allowed actions run before InstallFiles on an install: {sorted(early)} (allowed {sorted(ALLOWED_BEFORE_INSTALL_FILES)})")
    check(late >= 15, f"the order check saw the install's actions after InstallFiles ({late})")
    check(len(runners) >= 30, f"the order check saw every action that runs something ({len(runners)})")
    p = pos.get
    chain = ["SetPvMoveTxn", "SetPvMoveEngineStateRollback", "PvMoveEngineStateRollback", "SetPvMoveEngineState",
             "PvMoveEngineState", "SetPvMoveEngineStateCommit", "PvMoveEngineStateCommit"]
    at = p("InstallFiles")
    check(order[at + 1:at + 1 + len(chain)] == chain if at is not None else False,
          f"the move's chain comes right after InstallFiles, before anything else: {order[at + 1:at + 1 + len(chain)] if at is not None else None}")
    drivers = ["SnapshotDriverOwnership", "InstallSudovda", "InstallVirtualDisplayDriver", "InstallVirtualGamepadDriver",
               "InstallUsbIpTransport", "RecordDriverOwnership"]
    check(None not in [p(a) for a in ["ResetAcls", "MigrateConfig", "RunInstallerMigrations", "StartServices"] + chain + drivers]
          and p("ResetAcls") < p("InstallFiles") < p("PvMoveEngineStateRollback") < p("PvMoveEngineState")
          < min(p(a) for a in drivers) and max(p(a) for a in drivers) < p("MigrateConfig") < p("RunInstallerMigrations") < p("StartServices"),
          "the folder's list before the files; the move's rollback, then the move, after them and before every driver step "
          "(those a rollback can't undo), then the migrations and the service")
    check(None not in (p("PvCheckEngineStateMove"), p("PvMoveRefused"), p("KillProcsQuietImmediate"))
          and p("CostFinalize") < p("KillProcsQuietImmediate") < p("InstallValidate") < p("PvCheckEngineStateMove")
          < p("PvMoveRefused") < p("InstallInitialize") < p("RemoveExistingProducts"),
          "the move's check and refusal: after costing and the quiet stop, before InstallInitialize and RemoveExistingProducts")
    check(p("PvFirewall") is not None and p("PvFirewall") > p("StartServices"), "the rules after the service is started")
    check(patch.count('<Custom Action="PvSetInstallRoot" Before="CostInitialize">1</Custom>') == 2
          and "NOT (INSTALL_ROOT ~= PvExpectedRoot)" in patch, "the install folder is set, then checked for equality")
    check("WIXUI_INSTALLDIR" not in read("packaging", "windows", "wix", "WIX.template.in"), "no folder picker")
    # Component rules: a GUID that served another key path is never used again
    for guid, was in RETIRED_COMPONENT_GUIDS.items():
        check(guid.lower() not in custom.lower(), f"component GUID {guid} ({was}) isn't used again")
    check("/setowner *S-1-5-32-544 /C /L /Q" in custom and "/setowner *S-1-5-32-544 /T" not in custom,
          "the owner of the install folder itself only, nothing inside it")


def method_any(cs, name):
    found = re.search(r"(?ms)^    (?:private|public|internal) [^\n(]*\b" + name + r"\(.*?^    \}\n", cs)
    return found.group(0) if found else ""


def ps_array(script, variable):
    """The string items of `$variable = @( ... )` in a PowerShell script."""
    found = re.search(r"\$" + variable + r" = @\((.*?)\)\n", script, re.S)
    return re.findall(r"'([^']*)'", found.group(1)) if found else None


def cs_array(cs, name):
    found = re.search(r"\b" + name + r" = \{(.*?)\};", cs, re.S)
    return re.findall(r'@?"([^"]*)"', found.group(1)) if found else None


@section
def uninstall_choices():
    """Owner decision 2026-11-08: nothing stays on the device without the user seeing and choosing
    it. Each toggle is an MSI property with the MSI's default, worded "Remove ..." (on = remove),
    passed whole by every caller; the quiet uninstall matches the defaults."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    choices = re.search(r"internal sealed class UninstallChoices \{(.*?)\n  \}\n", cs, re.S)
    body = choices.group(1) if choices else ""
    defaults = re.search(r"public static UninstallChoices Defaults\(\) \{(.*?)\n    \}", body, re.S)
    defaults = defaults.group(1) if defaults else ""
    to_msi = re.search(r"public List<string> ToMsiProperties\(\) \{(.*?)\n    \}", body, re.S)
    to_msi = to_msi.group(1) if to_msi else ""
    write_help = re.search(r"public static void WriteHelp\(string command\) \{(.*?)\n    \}", body, re.S)
    write_help = write_help.group(1) if write_help else ""
    for name, (constant, field) in UNINSTALL_CHOICE_CONSTANTS.items():
        default = UNINSTALL_CHOICES[name]
        check(f'internal const string {constant} = "{name}";' in body, f"UninstallChoices.{constant} names {name}")
        check(re.search(field + r" = " + ("true" if default == "1" else "false") + r"\b", defaults) is not None,
              f"UninstallChoices.Defaults(): {field} matches the MSI's {name}={default}")
        check(f'{constant} + "=" + ({field} ? "1" : "0")' in to_msi, f"ToMsiProperties passes {name}")
        check(f'" + {constant} + "={default} ' in write_help, f"--help documents {name}={default}")
        check(f"case {constant}: choices.{field} = on; break;" in body, f"FromProperties reads {name}")
    check('.Trim().Trim(\'"\') == "1";' in body, "as in the MSI's conditions, only \"1\" removes")
    check(cs.count("UninstallChoices.WriteHelp(") == 2, "the setup's and the uninstaller's --help both document the choices")
    # The quiet uninstall (uninstall.exe /quiet, PyrovisionSetup.exe /uninstall /quiet) takes the
    # defaults and the properties given; the elevated copy gets every choice.
    check("RunInteractiveUninstall(parsed, UninstallChoices.FromProperties(parsed.ForwardedArguments))" in cs,
          "a quiet uninstall matches the MSI's defaults, each changeable by property")
    check('string.Join(",", choices.ToMsiProperties())' in method(cs, "RunElevatedBootstrapperUninstall")
          and "UninstallChoices.FromProperties(args[++index].Split(','))" in cs, "the elevated uninstall gets every choice")
    check("RunInteractiveUninstall(_arguments, uninstallChoices)" in cs, "the screen passes its toggles")
    # Every /x that replaces our earlier install keeps everything, the new choices included.
    replacement = re.search(r"ReplacementUninstallProperties = \{(.*?)\};", cs, re.S)
    for name in UNINSTALL_CHOICES:
        check(replacement is not None and f'"{name}=0"' in replacement.group(1), f"a replacing /x passes {name}=0")
    # The screen: one "Remove ..." toggle per choice, pairings off (kept) by default with the
    # board's help line; no "Keep ..." wording left.
    for field, label in (("_removeDisplayDriverCheckBox", "Remove the display driver and its certificate"),
                         ("_removeGamepadDriverCheckBox", "Remove the gamepad driver"),
                         ("_removeSettingsCheckBox", "Remove my pairings and settings"),
                         ("_removeLogsCheckBox", "Remove logs and the installer cache"),
                         ("_removeStartAtLoginCheckBox", "Remove Start at login"),
                         ("_removeAppDataCheckBox", "Remove the app's data")):
        check(re.search(field + r' = MakeCheckBox\("' + re.escape(label) + r'", choices\.Remove\w+\);', cs) is not None,
              f"the uninstall screen has \"{label}\", preset from the MSI's defaults")
    check("Keep my pairings" not in cs and "MakeCheckBox(\"Keep" not in cs, "every toggle reads \"Remove ...\" (on = remove)")
    # The setup's remembered choices (HKCU\Software\Pyrovision\Setup, the driver choices) go with
    # "Remove my pairings and settings" from every signed-in account, and any that stay are listed
    # (VM 0020 F3: one survived FACTORYRESET=1 with no Kept line).
    accounts = method_any(cs, "SetupChoicesAccounts")
    check("sids.AddRange(LoadedUserSids());" in accounts, "the setup's choices: every signed-in account")
    check("foreach (var sid in SetupChoicesAccounts(userSid))" in method_any(cs, "TryRemoveSetupChoices"),
          "Remove my pairings and settings removes them from each")
    check("foreach (var sid in SetupChoicesAccounts(before.UserSid))" in cs, "the done screen looks in each for what stayed")
    check("Write-Step \"kept: the app's settings $(Join-Path $roaming 'host.json') (Remove my pairings and settings was off)\""
          in read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1"),
          "the MSI's log says a kept host.json too (msiexec /x has no done screen)")
    check('kept[kept.Count - 1].What = "pairings and settings, the app\'s in " + appSettingsKept;' in cs,
          "a kept host.json is named on the pairings and settings line (VM 0020 F4)")
    reset_script = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    check("$systemProfile = Join-Path $env:SystemRoot 'System32\\config\\systemprofile\\AppData\\Roaming'" in reset_script
          and "GetFolderPath('ApplicationData')" not in reset_script,
          "the SYSTEM step works in SYSTEM's own profile, never the installing user's Roaming")
    # Six toggles whatever is installed (VM 0020 G3): a driver that isn't on the PC keeps its
    # toggle, greyed and off, with the reason; none is left out.
    add_driver = method_any(cs, "AddDriverChoice")
    missing = add_driver.split("if (state == null || !state.Present) {")[1].split("}")[0] if "if (state == null || !state.Present) {" in add_driver else ""
    check("box.IsChecked = false;" in missing and "box.IsEnabled = false;" in missing
          and "AddUninstallChoice(box, DriverNotOnThisPc);" in missing,
          "a driver that isn't on the PC keeps its toggle, greyed and off, with why")
    check('internal const string DriverNotOnThisPc = "Not on this PC.";' in cs, "the missing driver's reason")
    # Review M3: such a toggle sends the MSI's default (the MSI's ownership guard decides), never a 0
    # that would keep an owned leftover the detection missed
    current = method_any(cs, "CurrentUninstallChoices")
    check("_driversNotFound.Add(box);" in missing
          and "_driversNotFound.Contains(_removeDisplayDriverCheckBox)\n          ? _uninstallDefaults.RemoveDisplayDriver" in current
          and "_driversNotFound.Contains(_removeGamepadDriverCheckBox)\n          ? _uninstallDefaults.RemoveGamepadDriver" in current
          and "_uninstallDefaults = choices;" in cs,
          "a driver shown as not on this PC sends the MSI's default, so the ownership guard decides")
    check("if (_lastUninstallChoices.RemoveDisplayDriver && !_driversNotFound.Contains(_removeDisplayDriverCheckBox)) {" in cs,
          "the progress list shows removing the display driver only when it is there (review 2 L1)")
    # The gamepad choice is saved under a new name, read by the MSI and the setup EXE alike: an earlier
    # install's "GamepadEnabled" is 1 wherever it took the old default (on), and must not count.
    patch_wxs = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    custom_wxs = read("packaging", "windows", "wix", "custom_actions.wxs")
    check('internal const string GamepadChoiceName = "GamepadDriverChosen";' in cs
          and 'GamepadEnabled = read(GamepadChoiceName) == 1;' in cs and '_save(GamepadChoiceName, selected)' in cs
          and 'Name="GamepadDriverChosen" Type="raw"' in patch_wxs
          and '<RegistryValue Name="GamepadDriverChosen" Type="string" Value="[INSTALL_VIRTUAL_GAMEPAD_DRIVER]"/>' in custom_wxs
          and 'GamepadEnabled"' not in patch_wxs + custom_wxs and 'read("GamepadEnabled")' not in cs,
          "the gamepad choice is saved and read as GamepadDriverChosen, never the old default's GamepadEnabled")
    check(': "Reinstall later and your devices connect without pairing again.";' in method_any(cs, "UpdateRemoveSettingsHelp"),
          "with pairings kept, the board's line says a reinstall connects without pairing again")
    check("The firewall rules Pyrovision added are always removed." in cs, "the firewall rules are shown, always removed")
    # The MSI's scripts get the choices (each value with a trailing ".", never an empty argument).
    reset = custom.split('Id="SetFactoryResetAppData"')[1].split("/>")[0]
    for argument in ("-Settings &quot;[FACTORYRESET].&quot;", "-Logs &quot;[REMOVELOGS].&quot;", "-AppData &quot;[REMOVEAPPDATA].&quot;",
                     "-OtherHostFound &quot;[PvOtherHostFound].&quot;", "-HostCheckRan &quot;[PvHostCheckRan].&quot;",
                     "-UpgradeCode &quot;[UpgradeCode].&quot;", "[System64Folder]WindowsPowerShell"):
        check(argument in reset, f"FactoryResetAppData gets {argument}")
    # Review of the r39 fixes, H1: rd as SYSTEM follows a junction in an earlier part of its path,
    # so no rd names a path below a ProgramData folder; those go by handle (SafeFs)
    # Round 2 M1: any removal command, any arguments, any ProgramData spelling, in every Value= of
    # every .wxs; proven on the reviewer's twelve variants and the allowed ProgramData\Sunshine
    wix_dir = ROOT / "packaging" / "windows" / "wix"
    for wxs in sorted(wix_dir.glob("*.wxs")):
        hits = programdata_removals(wxs.read_text(encoding="utf-8"))
        check(not hits, f"{wxs.name}: no rd/rmdir/del/erase below a ProgramData folder ({hits})")
    check("rd &quot;[CommonAppDataFolder]Sunshine&quot;" in custom, "the empty ProgramData\\Sunshine itself stays allowed")
    variants = [
        'rd &quot;[CommonAppDataFolder]Pyrovision\\InstallerCache&quot;',
        'rd /s /q &quot;[CommonAppDataFolder]Pyrovision\\InstallerCache&quot;',
        'rd /q &quot;[CommonAppDataFolder]Pyrovision\\Engine&quot;',
        'rmdir &quot;[CommonAppDataFolder]Pyrovision\\Engine&quot;',
        'RD &quot;[CommonAppDataFolder]Pyrovision\\InstallerCache&quot;',
        'rd  &quot;[CommonAppDataFolder]Pyrovision\\InstallerCache&quot;',
        'rd [CommonAppDataFolder]Pyrovision\\InstallerCache',
        'rd &quot;[%ProgramData]\\Pyrovision\\InstallerCache&quot;',
        'rd &quot;[%ALLUSERSPROFILE]\\Pyrovision\\InstallerCache&quot;',
        'rd &quot;C:\\ProgramData\\Pyrovision\\InstallerCache&quot;',
        'rd &quot;[CommonAppDataFolder]Pyrovision/Engine&quot;',
        'del /q &quot;[CommonAppDataFolder]Pyrovision\\x.txt&quot;',
    ]
    for v in variants:
        wrapped = '<CustomAction Id="X" Property="Y" Value="&quot;[SystemFolder]cmd.exe&quot; /C ' + v + ' 2&gt;nul &amp; exit /b 0"/>'
        check(programdata_removals(wrapped), f"the guard catches {v}")
    for allowed in ('rd &quot;[CommonAppDataFolder]Sunshine&quot;', 'rd &quot;[ProgramFiles64Folder]Pyrovision\\Engine&quot;'):
        wrapped = '<CustomAction Id="X" Property="Y" Value="&quot;[SystemFolder]cmd.exe&quot; /C ' + allowed + ' 2&gt;nul"/>'
        check(not programdata_removals(wrapped), f"the guard allows {allowed}")
    reset_script = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    tail = reset_script[reset_script.rindex("Remove-DirectoryIfEmpty $root $config"):]
    check(all(f"Remove-DirectoryIfEmpty $programData {p}" in tail for p in (
              "(Join-Path $ourData 'InstallerCache')", "(Join-Path $ourData 'Engine\\InstallerCache')",
              "(Join-Path $ourData 'Engine')", "$ourData")),
          "ProgramData\\Pyrovision and its caches go when empty, by handle, whatever the choices")
    # VM 0021 #3: a 32-bit WixQuietExec starts WOW64's PowerShell even from [System64Folder]
    for action_id, entry in re.findall(r'<CustomAction Id="(\w+)" BinaryKey="WixCA" DllEntry="(\w+)"', custom):
        command = re.search(r'Property="' + action_id + r'"\s+Value=(["\'])(.*?)\1', custom, re.S)
        if command and "[System64Folder]" in command.group(2):
            check(entry == "WixQuietExec64", f"{action_id} runs a 64-bit program, so its host is WixQuietExec64")
    check('<CustomAction Id="FactoryResetAppData" BinaryKey="WixCA" DllEntry="WixQuietExec64"' in custom,
          "factory-reset-appdata.ps1 runs in the 64-bit PowerShell")
    user = custom.split('Id="SetPvAppRemoveUserData"')[1].split("/>")[0]
    for argument in ("-Settings &quot;[FACTORYRESET].&quot;", "-Logs &quot;[REMOVELOGS].&quot;", "-AppData &quot;[REMOVEAPPDATA].&quot;",
                     "-CurrentLog &quot;[MsiLogFileLocation].&quot;"):
        check(argument in user, f"PvAppRemoveUserData gets {argument}")
    check(re.search(r'Id="PvTidyRegistry" [^>]*Impersonate="no"', custom) is not None
          and "driver-ownership.ps1&quot; -Action Tidy" in custom, "the registry is tidied as SYSTEM by driver-ownership.ps1")


@section
def uninstall_leftovers():
    """What an uninstall leaves is listed on the done screen and by the CLI, from the ownership
    records read before it and existence checks after it; every kind of thing Pyrovision puts on
    the PC is either removed by its choice or listed. The scripts and the EXE use the same names."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    reset = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    app = read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1")
    ownership = read("src_assets", "windows", "misc", "migration", "driver-ownership.ps1")
    run = method(cs, "RunInteractiveUninstall")
    check(run.index("TakeUninstallSnapshot(") < run.index("UninstallInstalledProducts(") < run.index("FindUninstallLeftovers(")
          if all(x in run for x in ("TakeUninstallSnapshot(", "UninstallInstalledProducts(", "FindUninstallLeftovers(")) else False,
          "the records are read before the uninstall, what is left is checked after it")
    snapshot = method(cs, "TakeUninstallSnapshot")
    check("DriverOwnershipKeyPath" in snapshot and 'GetValue("Recorded")' in snapshot and "FindOtherInstalledStreamHost()" in snapshot,
          "before: the ownership records and another host")
    find = method(cs, "FindUninstallLeftovers")
    for needle, what in (("DriverPackagePresent(driver.Inf)", "each driver package still in the driver store"),
                         ("CertificatePresent(driver.CertThumbprint)", "each driver certificate still trusted"),
                         ("DriverKeptReason(before, driver.Record, chosen, restart, false)", "why a driver stays, from the records"),
                         ("IsUsbIpDriverPresent()", "the USB/IP driver (never removed)"),
                         ('AddKept(kept, "pairings and settings", settings, choices.RemoveSettings', "pairings and settings"),
                         ('AddKept(kept, "logs and the installer cache", logs, choices.RemoveLogs', "logs and the caches"),
                         ('AddKept(kept, "Start at login", startAtLogin, choices.RemoveStartAtLogin', "Start at login"),
                         ('AddKept(kept, "the app\'s data", appData, choices.RemoveAppData', "the app's data"),
                         ('System64Path("Tasks", StartAtLoginName)', "the logon task"),
                         ("LoadedUserSids()", "the Run values"),
                         ('"pyrovision-engine.log"', "the service's log in the system Temp folder"),
                         ("GetEmbeddedMsiExtractRoots()", "our installer caches"),
                         ("OwnLegacyCacheEntries(legacy)", "our entries in upstream's shared cache"),
                         ("OwnSetupLogs(currentLog)", "the setup's own logs"),
                         ("ExistingPaths(programData, CrashRecoveryNames)", "ProgramData\\Pyrovision's crash-recovery files"),
                         ("TaskStartsFrom(DisplayRestoreTaskName, root)", "the display restore task"),
                         ("ExistingPaths(profile.Path, AppFolders)", "other accounts' app folders"),
                         ("FindFirewallRules(OwnFirewallRuleNames)", "the firewall rules"),
                         (r'@"SYSTEM\CurrentControlSet\Services\PyrovisionEngine"', "the service"),
                         ("RemainingPyrovisionRegistry(keptRecords)", "HKLM\\SOFTWARE\\Pyrovision")):
        check(needle in find, f"the done screen checks {what}")
    check("Path.GetFileName(path), known" in find and "Pyrovision removes only what it made" in find,
          "files someone else put in our folders are listed, not removed")
    reason = method(cs, "DriverKeptReason")
    check(reason.index("before.Owned.Contains(record)") < reason.index("!chosen") < reason.index("before.OtherHost") if all(
        x in reason for x in ("before.Owned.Contains(record)", "!chosen", "before.OtherHost")) else False,
          "a driver we didn't install is never ours to remove, whatever was chosen")
    check('"installed by another program before Pyrovision"' in cs and '"you chose to keep it"' in cs
          and '"you chose to keep them"' in cs, "the done screen's reasons")
    check("LeftoversB64=" in cs and 'DecodeBase64Utf8(map, "LeftoversB64")' in cs,
          "the elevated uninstall hands its list back")
    check("foreach (var kept in uninstallResult.Leftovers" in cs and "kept.ToLine()" in cs, "the CLI prints the list")
    check('Text = "Kept: " + item.What' in cs, "the done screen shows each kept thing and why")
    # The same names in the EXE's checks and the scripts that remove them.
    for cs_name, ps_name in (("EngineSettingsNames", "settingsNames"), ("EngineLogNames", "logNames"),
                             ("EngineRuntimeNames", "runtimeNames"), ("CrashRecoveryNames", "recoveryNames")):
        check(cs_array(cs, cs_name) is not None and cs_array(cs, cs_name) == ps_array(reset, ps_name),
              f"{cs_name} (EXE) and ${ps_name} (factory-reset-appdata.ps1) are the same list")
    removed = re.findall(r"Join-Path \$(roaming|local|temp|env:APPDATA|env:LOCALAPPDATA) '([^']+)'", app.split("RemoveUserData, as the user")[1])
    shown = {"roaming": r"AppData\Roaming\Pyrovision", "local": r"AppData\Local\Pyrovision", "temp": r"AppData\Local\Temp",
             "env:APPDATA": r"AppData\Roaming", "env:LOCALAPPDATA": r"AppData\Local"}
    listed = set(cs_array(cs, "AppSettingsFiles") or []) | set(cs_array(cs, "AppLogFiles") or []) | set(cs_array(cs, "AppDataFiles") or [])
    for folder, name in removed:
        if name in ("Pyrovision", "VibepolloInstaller", "logs"):  # the folders themselves (logs\\: the helpers', only
            continue                                             # when empty); the shared cache: entries of ours
        check(shown[folder] + "\\" + name in listed, f"the done screen checks the app file the script removes: {name}")
    check("function Remove-WithoutLinks" in app, "pyrovision-app.ps1 never follows a link")
    # As SYSTEM: by handle (pyrovision-safe-fs.cs); in the system Temp folder only plain files
    # SYSTEM or Administrators own; never a folder anyone else owns
    safe = read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs")
    check("[System.Reflection.Assembly]::LoadFile((Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'))" in reset
          and "Get-ChildItem" not in reset.split("# The UpgradeCode of an MSI package")[1]
          and "[System.IO.Directory]::Delete" not in reset and "[System.IO.File]::Delete" not in reset
          and "Remove-Item" not in reset, "factory-reset-appdata.ps1 deletes only through SafeFs handles")
    temp = [l for l in reset.splitlines() if "$systemTemp" in l and "Remove-Known" in l]
    check(len(temp) == 2 and all(l.rstrip().endswith("([Pyrovision.SafeFs]::PlainFilesOnly)") and "Remove-Known $systemTemp $systemTemp" in l for l in temp),
          f"in the system Temp folder only plain files SYSTEM or Administrators own: {temp}")
    remove_in = re.search(r"public static string RemoveIn\(.*?\n    \}", safe, re.S)
    remove_in = remove_in.group(0) if remove_in else ""
    check("if ((rules & PlainFilesOnly) != 0 && (link || isFolder)) return \"kept: not a plain file\";" in remove_in
          and "if (isFolder && !ours) return" in remove_in and "if (!ours && (rules & (PlainFilesOnly | AdminOwnedOnly)) != 0) return" in remove_in
          and remove_in.index("PlainFilesOnly) != 0 && (link") < remove_in.index("DeleteByHandle")
          and remove_in.index("if ((rules & PlainFilesOnly) != 0 && LinkCount(handle) > 1) return") < remove_in.index("DeleteByHandle"),
          "RemoveIn: plain files with one name only where asked, never a folder SYSTEM or Administrators don't own")
    delete = re.search(r"static void DeleteByHandle\(.*?\n    \}", safe, re.S)
    delete = delete.group(0) if delete else ""
    check("if (LinkCount(handle) > 1) throw" in delete and delete.index("LinkCount(handle) > 1") < delete.index("SetAttributes("),
          "read-only is never cleared on a file with more than one name")
    cache = reset.split("$ours = $false")[1].split("if ($ours)")[0] if "$ours = $false" in reset else ""
    check(cache.index("[Pyrovision.SafeFs]::OpenAdminOwnedFile($entry, $msiName)") < cache.index("Get-MsiUpgradeCode")
          and "$held.Dispose()" in cache if "Get-MsiUpgradeCode" in cache else False,
          "a cached MSI is read only when SYSTEM or Administrators own it (by handle, held while it is read)")
    open_in = re.search(r"static SafeFileHandle OpenIn\(SafeFileHandle folder, string name, uint access, uint share, uint options\).*?\n    \}", safe, re.S)
    check(open_in is not None and "RootDirectory = folder.DangerousGetHandle()" in open_in.group(0)
          and "FILE_OPEN_REPARSE_POINT | options" in open_in.group(0)
          and "return OpenIn(folder, name, access, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);" in safe,
          "each entry is opened relative to its folder's handle, never following a link, and can't be renamed meanwhile")
    check("FileDispositionInfoEx" in safe and "SetFileInformationByHandle(handle, FileDispositionInfo," in safe
          and "File.Delete" not in safe and "Directory.Delete" not in safe, "deleted through the handle that was checked")
    below = re.search(r"public static SafeFileHandle OpenBelow\(.*?\n    \}", safe, re.S)
    check(below is not None and "if (!OwnedByAdministrators(next)) throw" in below.group(0)
          and "ATTR_REPARSE_POINT) != 0) throw" in below.group(0), "no folder below the top is entered unless SYSTEM or Administrators own it")
    folder = re.search(r"public static SafeFileHandle OpenFolder\(.*?\n    \}", safe, re.S)
    check(folder is not None and "FILE_FLAG_OPEN_REPARSE_POINT" in folder.group(0) and "FinalPath(handle)" in folder.group(0),
          "a top folder is opened without following it, and must be where its path says")
    check("Remove-Item -LiteralPath $path -Recurse" not in reset, "factory-reset-appdata.ps1 has no recursive Remove-Item (it follows junctions)")
    check("Test-On $Settings" in reset and "Test-On $Logs" in reset and "Test-On $AppData" in reset
          and "Test-On $Settings" in app and "Test-On $Logs" in app and "Test-On $AppData" in app, "each kind only when chosen")
    check("($log.FullName -ieq [System.IO.Path]::GetFullPath($current))" in app, "this uninstall's own log is never removed by the MSI")
    check("& $reg unload $mount" in app.split("} finally {")[-1] or "& $reg unload $mount" in app, "a loaded account's settings are unloaded again")
    check("'Tidy'" in ownership and "DeleteSubKeyTree($keyPath, $false)" in ownership.split("'Tidy' {")[1],
          "the records key goes at the uninstall once no record is left")
    check("Directory.Delete(root, true)" not in cs and "Directory.Delete(entry, true)" not in cs,
          "the EXE's cache removal never follows a link")


@section
def helper_logs():
    """The display and capture helpers log per session into Roaming\\Pyrovision\\logs (logging.cpp's
    session mode turns <name>.log into logs\\<name>-<date>-<time>.log, rolled over to .log.N); the
    uninstall's Logs choice removes them there, as the user and as SYSTEM, and the done screen looks
    there, and lists anything else in logs\\ as someone else's."""
    logging = read("src", "logging.cpp")
    check('return parent / "logs";' in logging, "a log file's session logs go to logs\\ beside it")
    check('label_ + std::string(k_log_suffix) + "." + std::to_string(rollover_counter_)' in logging,
          "a session log rolls over to <label>.log.N")
    for tool, name in (("display_settings_helper_v2.cpp", 'L"sunshine_display_helper.log"'),
                       ("sunshine_wgc_capture.cpp", 'L"sunshine_wgc_helper.log"')):
        check(name in read("tools", tool), f"{tool} logs as {name}")
    patterns = [f"{where}{helper}{tail}" for where in ("", "logs\\") for helper in ("sunshine_display_helper", "sunshine_wgc_helper")
                for tail in ("*.log", "*.log.*")]
    app = read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1")
    logs_part = app.split("if (Test-On $Logs) {")[1].split("if (Test-On $AppData) {")[0] if "if (Test-On $Logs) {" in app else ""
    for pattern in patterns:
        check(f"(Join-Path $roaming '{pattern}')" in logs_part, f"the user's {pattern} go with the logs")
    helper_folder = app.split("# The helpers' logs folder")[1].split("\n}")[0] if "# The helpers' logs folder" in app else ""
    check("$helperLogs = Join-Path $roaming 'logs'" in helper_folder and "Test-NoLinkAbove $roaming" in helper_folder
          and "ReparsePoint" in helper_folder and "-not @(Get-ChildItem -LiteralPath $helperLogs" in helper_folder
          and "Remove-Item -LiteralPath $helperLogs -Force" in helper_folder and "-Recurse" not in helper_folder,
          "the user's logs\\ goes only when empty, never through a link, never recursively")
    check(app.index("# The helpers' logs folder") > app.index("Remove-WithoutLinks $profileDir $match.FullName"),
          "the folder is tried after its logs are removed")
    reset = read("src_assets", "windows", "misc", "migration", "factory-reset-appdata.ps1")
    check(set(ps_array(reset, "helperLogNames") or []) == {p for p in patterns if not p.startswith("logs")},
          "SYSTEM's helper log names include the rollovers")
    check("Remove-Known $systemProfile (Join-Path $systemRoaming 'logs') $helperLogNames" in reset
          and "Remove-DirectoryIfEmpty $systemProfile (Join-Path $systemRoaming 'logs')" in reset,
          "SYSTEM's helper logs in logs\\ go, then the folder when empty")
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    helper_names = cs_array(cs, "HelperLogNames") or []
    check(set(helper_names) == set(patterns) and "ExistingPaths(systemRoaming, HelperLogNames)" in cs,
          "the done screen looks for SYSTEM's helper logs and rollovers, in logs\\ too")
    app_logs = cs_array(cs, "AppLogFiles") or []
    check(all("AppData\\Roaming\\Pyrovision\\" + p in app_logs for p in patterns), "the done screen looks for the user's")
    known_lists = [cs_array(cs, n) or [] for n in ("HelperLogNames", "AppLogFiles", "AppSettingsFiles", "AppDataFiles", "CrashRecoveryNames")]
    check(not any(n.split("\\")[-1].lower() == "logs" for names in known_lists for n in names),
          "no list names a whole logs folder as ours: what's in it is looked at")
    others = method(cs, "OthersIn")
    check("SafeEntries(logs).Where(path => !MatchesAny(Path.GetFileName(path), inLogs))" in others
          and 'Below(names, "logs")' in others, "the done screen lists what isn't ours inside logs\\")
    check("OthersIn(systemRoaming, CrashRecoveryNames.Concat(HelperLogNames))" in cs
          and 'OthersIn(Path.Combine(mine.Path, @"AppData\\Roaming\\Pyrovision")' in cs
          and 'OthersIn(Path.Combine(mine.Path, @"AppData\\Local\\Pyrovision"), Below(appKnown, @"AppData\\Local\\Pyrovision"))' in cs,
          "each folder's names are matched in that folder only (Local\\Pyrovision\\logs isn't hidden by a name)")


@section
def no_playnite():
    """Step 4: the MSI carries nothing of Playnite (tools\\playnite-launcher.exe, plugins\\playnite,
    assets\\playnite_boxart.png). The engine's Playnite code stays, unreached."""
    tools = read("tools", "CMakeLists.txt")
    check(re.search(r"add_executable\(\s*playnite-launcher", tools) is None, "no playnite-launcher target")
    packaging = read("cmake", "packaging", "windows.cmake") + read("cmake", "targets", "windows.cmake")
    check("playnite-launcher" not in packaging and re.search(r"(?i)install\([^)]*plugins", packaging) is None
          and "dotnet" not in packaging.lower(), "no Playnite launcher or plugin installed, no .NET build")
    common = read("cmake", "packaging", "common.cmake")
    check('PATTERN "playnite_boxart.png" EXCLUDE' in common, "the common assets leave out playnite_boxart.png")
    windows_assets = ROOT / "src_assets" / "windows" / "assets"
    check(not any("playnite" in path.name.lower() for path in windows_assets.rglob("*")),
          "the Windows assets folder holds nothing of Playnite")


@section
def source_offer():
    """Owner decision 2026-11-08: "Get source" is the GPL Corresponding Source of that exact engine
    version, one constant built from the release's tag, the testers' release page until the public
    repo at full release. Since the app is GPL-3.0-only too (owner, 2026-12-11), its card's "Get
    source" is the same link, built from the same tag (one source link, no second address)."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    build = read("packaging", "windows", "bootstrapper", "build_bootstrapper.ps1")
    # Every Pyrovision address in the setup, on any host, but the support form's (by its exact string)
    support = "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new"
    urls = [lit for lit in cs_string_literals(cs) if "://" in lit and "pyrovision" in lit.lower() and lit != support]
    check(urls == ["https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/@PYROVISION_RELEASE_TAG@"],
          f"one source URL, the testers' release of this build's tag: {urls}")
    check(re.search(r'private const string SourceOfferUrl = "[^"]+";', cs) is not None and cs.count("@PYROVISION_RELEASE_TAG@") == 1,
          "the URL is one constant, the token written once")
    check("switches to the public pyrovision repo" in cs, "the constant says it switches to the public repo at full release")
    check('OpenExternalUrl(SourceOfferLink())' in cs and 'MakeButton("Get source"' in cs, "Get source opens the constant's link")
    get_source = 'MakeButton("Get source", ButtonKind.Link, (sender, e) => OpenExternalUrl(SourceOfferLink()));'
    check(cs.count('MakeButton("Get source"') == 2 and cs.count(get_source) == 2
          and cs.count(".ToolTip = SourceOfferLink();") == 2,
          "both Get source buttons (the app's and the service's) open and show the constant's link")
    check("$source.Replace('@PYROVISION_RELEASE_TAG@', $ReleaseTag)" in build and "[string]$ReleaseTag = $env:PYROVISION_RELEASE_TAG" in build
          and "^[A-Za-z0-9][A-Za-z0-9._-]*$" in build, "the release step fills the tag in (checked) at build time")


@section
def msi_product_version():
    """VM 0020 F10: every Pyrovision MSI was ProductVersion 2.0.290.0, so a newer installed one was
    never found (PVNEWERINSTALLED) and an older MSI over a newer one removed the engine's files. A
    build is 2.1.<release>.0 (cmake/packaging/pyrovision_msi_version.cmake), strictly increasing in
    the three fields Windows Installer compares and above every MSI shipped before; the setup EXE
    reads an installed DisplayVersion the same way."""
    import os
    import shutil
    import subprocess
    import tempfile
    cmake = os.environ.get("CMAKE_COMMAND") or shutil.which("cmake")
    check(cmake is not None, "cmake is on PATH (the MSI version is derived by cmake's own function)")
    if cmake is None:
        return
    module = ROOT / "cmake" / "packaging" / "pyrovision_msi_version.cmake"
    base = "2.0.2-daily.d20261019.1.6.g7ff7975"
    cases = [f"{base}-pyrovision.{r}" for r in (37, 38, 39)] + [base, "2.0.2"]
    with tempfile.TemporaryDirectory(prefix="pv-msi-version-") as scratch:
        script = pathlib.Path(scratch) / "derive.cmake"
        script.write_text(f'include("{module.as_posix()}")\n'
                          + "".join(f'pyrovision_msi_version("{v}" out)\nmessage(STATUS "{v}=${{out}}")\n' for v in cases),
                          encoding="utf-8")
        run = subprocess.run([cmake, "-P", str(script)], capture_output=True, text=True, check=False)
    check(run.returncode == 0, f"cmake -P derives the MSI versions: {run.stderr.strip()}")
    got = dict(line.split("-- ", 1)[1].rsplit("=", 1) for line in (run.stdout + run.stderr).splitlines()
               if line.startswith("-- ") and "=" in line)
    versions = []
    for release in (37, 38, 39):
        text = got.get(f"{base}-pyrovision.{release}", "")
        check(re.fullmatch(r"\d+\.\d+\.\d+\.0", text) is not None, f"release {release}: a four-part version ({text!r})")
        fields = tuple(int(f) for f in text.split(".")[:3]) if text else (0, 0, 0)
        check(fields[0] <= 255 and fields[1] <= 255 and fields[2] <= 65534, f"release {release}: {text} fits MSI's limits")
        check(fields > (2, 0, 290), f"release {release}: {text} upgrades every MSI shipped so far (2.0.290.0)")
        versions.append(fields)
    check(versions == sorted(set(versions)) and len(versions) == 3,
          f"releases 37, 38, 39 strictly increase in the first three fields: {versions}")
    check(versions[1] == (2, 1, 38), f"release 38 is 2.1.38.0 ({versions[1]})")
    check(got.get(base) == "" and got.get("2.0.2") == "", "a version without -pyrovision.<release> keeps upstream's encoding")
    wix = read("cmake", "packaging", "windows_wix.cmake")
    check('pyrovision_msi_version("${PROJECT_VERSION_FULL}" _pyrovision_msi_version)' in wix
          and 'set(CPACK_WIX_PRODUCT_VERSION "${_pyrovision_msi_version}")' in wix,
          "windows_wix.cmake sets the MSI's ProductVersion from it")
    template = read("packaging", "windows", "wix", "WIX.template.in")
    check('Version="$(var.CPACK_PACKAGE_VERSION)"' in template
          and '<UpgradeVersion Minimum="$(var.CPACK_PACKAGE_VERSION)" IncludeMinimum="no"' in template,
          "the Product version and the newer-installed check both use it")
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    check("internal const int PyrovisionMsiMajor = 2;" in cs and "internal const int PyrovisionMsiMinor = 1;" in cs
          and "new Version(PyrovisionMsiMajor, PyrovisionMsiMinor, release, 0)" in cs
          and "if (TryEncodePyrovisionRelease(value, out encoded))" in method_any(cs, "TryEncodeSemanticVersion"),
          "the setup EXE maps an installed DisplayVersion ...-pyrovision.<release> to the same 2.1.<release>.0")


@section
def engine_file_versions():
    """Review M1 and L2: the engine files' version resources are 2.1.<release>.<slot>
    (emit_windows_versioninfo.cmake through pyrovision_msi_version.cmake), so a file of a later
    release is always above one of an earlier release, whenever each was built and whatever
    upstream's version; the slot counts hours from engine/UPSTREAM's pinned anchor (no git tag,
    no 91-day stop). The MSI replaces every file at any major upgrade (REINSTALLMODE=amus), which
    covers the same release built twice. The reviewer's three cases: the same release rebuilt, an
    older release built after a newer one, and an upstream pin moving from -daily to -rc."""
    import os
    import shutil
    import subprocess
    import tempfile
    cmake = os.environ.get("CMAKE_COMMAND") or shutil.which("cmake")
    check(cmake is not None, "cmake is on PATH (the file versions are derived by the build's own script)")
    if cmake is None:
        return
    emit = ROOT / "cmake" / "prep" / "emit_windows_versioninfo.cmake"
    anchor = 1790812800  # 2026-10-01T00:00:00Z, as engine/UPSTREAM pins it
    hour = 3600

    def file_version(full, when, anchor=anchor, scratch=None):
        out = pathlib.Path(scratch) / f"v{abs(hash((full, when)))}.h"
        major, minor, patch = re.match(r"(\d+)\.(\d+)\.(\d+)", full).groups()
        args = [cmake, f"-DOUTPUT_FILE={out}", f"-DSOURCE_DIR={scratch}", f"-DPROJECT_VERSION_FULL={full}",
                f"-DPROJECT_VERSION_MAJOR={major}", f"-DPROJECT_VERSION_MINOR={minor}", f"-DPROJECT_VERSION_PATCH={patch}",
                f"-DTEST_SOURCE_TIME_EPOCH={when}"]
        if anchor is not None:
            args.append(f"-DPYROVISION_VERSION_ANCHOR={anchor}")
        run = subprocess.run(args + ["-P", str(emit)], capture_output=True, text=True, check=False)
        if run.returncode != 0:
            return None, run.stderr + run.stdout
        text = out.read_text(encoding="utf-8")
        fields = tuple(int(re.search(rf"#define RC_VERSION_{n} (\d+)", text).group(1))
                       for n in ("MAJOR", "MINOR", "BUILD", "REVISION"))
        return fields, ""

    daily = "2.0.2-daily.d20261019.1.6.g7ff7975"
    t0 = anchor + 41 * 24 * hour  # 2026-11-11
    with tempfile.TemporaryDirectory(prefix="pv-file-version-") as scratch:
        r38_early, err = file_version(f"{daily}-pyrovision.38", t0, scratch=scratch)
        check(r38_early is not None, f"release 38 gets a file version: {err}")
        if r38_early is None:
            return
        check(r38_early[:3] == (2, 1, 38) and r38_early[3] == 41 * 24 + 1,
              f"release 38 is 2.1.38.<hours since the anchor + 1> ({r38_early})")
        # 1. The same release rebuilt later: the same release fields, a higher slot. Installing the
        #    earlier build over the later one is an equal-version major upgrade, which replaces every
        #    file (REINSTALLMODE=amus below) instead of keeping the later build's and then removing them.
        r38_late, _ = file_version(f"{daily}-pyrovision.38", t0 + 5 * hour, scratch=scratch)
        check(r38_late is not None and r38_late[:3] == r38_early[:3] and r38_late[3] > r38_early[3],
              f"the same release rebuilt: same release, later slot ({r38_early} then {r38_late})")
        # 2. An older release built after a newer one: still below it
        r39, _ = file_version(f"{daily}-pyrovision.39", t0, scratch=scratch)
        r38_after_39, _ = file_version(f"{daily}-pyrovision.38", t0 + 30 * 24 * hour, scratch=scratch)
        check(r39 is not None and r38_after_39 is not None and r38_after_39 < r39,
              f"release 38 built a month after release 39 is still below it ({r38_after_39} < {r39})")
        # 3. The upstream pin moves from -daily (ordinal 90) to an -rc of the same or the next patch:
        #    the files don't fall, because upstream's version isn't in them
        r40_daily, _ = file_version(f"{daily}-pyrovision.40", t0, scratch=scratch)
        r41_rc, _ = file_version("2.0.2-rc.1-pyrovision.41", t0, scratch=scratch)
        r42_rc_next, _ = file_version("2.0.3-rc.1-pyrovision.42", t0, scratch=scratch)
        check(None not in (r40_daily, r41_rc, r42_rc_next) and r40_daily < r41_rc < r42_rc_next,
              f"a -daily to -rc pin move keeps the files rising ({r40_daily} < {r41_rc} < {r42_rc_next})")
        # Every file of a release from here on is above every file shipped so far (2.0.290.x)
        check(r38_early > (2, 0, 290, 65534), f"above every earlier file version 2.0.290.x ({r38_early})")
        # L2: no stop after 91 days; 7 years on the slot still fits, then the build says what to do
        later, err = file_version(f"{daily}-pyrovision.38", anchor + 7 * 365 * 24 * hour, scratch=scratch)
        check(later is not None and later[3] <= 65534, f"7 years after the anchor still builds ({later}) {err}")
        too_late, err = file_version(f"{daily}-pyrovision.38", anchor + 8 * 365 * 24 * hour, scratch=scratch)
        check(too_late is None and "windows_version_anchor" in err, "past 65534 hours the build stops and says to move the anchor")
        missing, err = file_version(f"{daily}-pyrovision.38", t0, anchor=None, scratch=scratch)
        check(missing is None and "PYROVISION_VERSION_ANCHOR" in err, "a Pyrovision build without the anchor stops and says so")
        # A build without the suffix keeps upstream's encoding (its MSI does too)
        upstream, err = file_version("2.0.2", t0, anchor=None, scratch=scratch)
        check(upstream is None or upstream[:2] == (2, 0), f"an upstream build keeps upstream's file versions ({upstream})")
    rc = read("src", "platform", "windows", "windows.rc")
    check("FILEVERSION     RC_VERSION_MAJOR,RC_VERSION_MINOR,RC_VERSION_BUILD,RC_VERSION_REVISION" in rc
          and "PRODUCTVERSION  RC_VERSION_MAJOR,RC_VERSION_MINOR,RC_VERSION_BUILD,RC_VERSION_REVISION" in rc,
          "the engine's own resource takes major and minor from the generated header too")
    check('"-DPYROVISION_VERSION_ANCHOR=${PYROVISION_VERSION_ANCHOR}"' in read("cmake", "compile_definitions", "windows.cmake"),
          "the build hands the anchor to the generator")
    # M1 (b): every file replaced at a major upgrade in either direction, before costing
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    check('<CustomAction Id="ReplaceEveryFileOnUpgrade" Property="REINSTALLMODE" Value="amus"/>' in custom,
          "the upgrade's file rule is amus (every file, whatever its version)")
    check('<Custom Action="ReplaceEveryFileOnUpgrade" After="DefaultDriverSelectionsRepairMode">'
          '(WIX_UPGRADE_DETECTED OR WIX_DOWNGRADE_DETECTED OR PVNEWERINSTALLED) AND NOT Installed AND NOT REMOVE</Custom>' in patch,
          "it applies at any major upgrade (newer, older or equal), before costing, never at a repair or uninstall")
    template = read("packaging", "windows", "wix", "WIX.template.in")
    check('Schedule="afterInstallInitialize"' in template and 'AllowDowngrades="yes"' in template,
          "the replacement stays one transaction (RemoveExistingProducts after InstallInitialize)")
    # L5: the product version on the setup's pages
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    check('<Property Id="PYROVISION_PRODUCT_VERSION" Value="$(var.PyrovisionProductVersion)"/>' in template
          and '<RegistryValue Name="PyrovisionVersion" Type="string" Value="$(var.PyrovisionProductVersion)" />' in custom
          and 'ReadMsiProperty(packageHandle, "PYROVISION_PRODUCT_VERSION")' in cs
          and 'internal const string PyrovisionAppsEntryKey = @"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pyrovision";' in cs
          and 'RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64)' in method_any(cs, "ReadInstalledPyrovisionVersion")
          and "machine.OpenSubKey(PyrovisionAppsEntryKey)" in method_any(cs, "ReadInstalledPyrovisionVersion")
          and "key.GetValue(PyrovisionVersionValue)" in method_any(cs, "ReadInstalledPyrovisionVersion")
          and "var installed = ReadInstalledPyrovisionVersion();" in method_any(cs, "GetInstalledVersionText")
          and '<RegistryKey Root="HKLM" Key="SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pyrovision">' in custom
          and "return _payloadMsiInfo.ProductVersionText.Trim();" in method_any(cs, "GetTargetVersionText")
          and "ProductVersionText" not in method_any(cs, "GetInstalledVersionText"),
          "the setup's pages show the product's version (0.2.2 -> 0.2.3), not the MSI's 2.1.x")


@section
def programdata_by_handle_in_scripts():
    """Track W2: no PowerShell script the MSI carries changes anything below ProgramData by path;
    pyrovision-app.ps1 lists ProgramData\\Sunshine's crash-recovery files by handle and moves none
    (0254: they may be another host's)."""
    scripts = []
    for top in ("src_assets/windows", "packaging/windows"):
        scripts += [p for p in (ROOT / top).rglob("*.ps1")
                    if "tests" not in p.parts and not p.name.startswith("test_")]
    check(len(scripts) > 10, f"the guard reads the scripts ({len(scripts)})")
    for script in sorted(scripts):
        for hit in ps_programdata_by_path(script.read_text(encoding="utf-8-sig")):
            check(False, f"{script.relative_to(ROOT)}: by path below ProgramData: {hit}")
    # The guard on what pyrovision-app.ps1 did before (0126's step 4), and on spellings
    old_step = """    $oldData = Join-Path $env:ProgramData 'Sunshine'
    $newData = Join-Path $env:ProgramData 'Pyrovision'
    foreach ($name in @('nvprefs_undo.json')) {
        $from = Join-Path $oldData $name
        $to = Join-Path $newData $name
        if ((Test-Path -LiteralPath $from -PathType Leaf) -and -not (Test-Path -LiteralPath $to)) {
            New-Item -ItemType Directory -Force -Path $newData | Out-Null
            Move-Item -LiteralPath $from -Destination $to
        }
    }
    Remove-Item -LiteralPath $oldData -Force -ErrorAction SilentlyContinue  # only when empty
"""
    check(len(ps_programdata_by_path(old_step)) == 3, f"the guard catches 0126's step 4 ({ps_programdata_by_path(old_step)})")
    for variant in ("$d = [Environment]::GetFolderPath('CommonApplicationData')\n$x = Join-Path $d 'P'\n[IO.File]::Delete($x)",
                    "Remove-Item -LiteralPath 'C:\\ProgramData\\Pyrovision\\x' -Force",
                    "$p = \"$env:ALLUSERSPROFILE\\Pyrovision\"\nCopy-Item a $p"):
        check(ps_programdata_by_path(variant), f"the guard catches {variant!r}")
    # Review of track W, L1: aliases, a backtick's continuation, the environment's other spellings,
    # splatting, and .NET's by-path calls on an object
    for variant in ("$o = Join-Path $env:ProgramData 'Sunshine'\nri $o -Recurse",
                    "$o = Join-Path $env:ProgramData 'Sunshine'\nmi $o C:\\x",
                    "$o = Join-Path $env:ProgramData 'Sunshine'\nmove $o C:\\x",
                    "$o = Join-Path $env:ProgramData 'Sunshine'\nif ($o) { copy $o C:\\x }",
                    "$o = Join-Path $env:ProgramData 'Pyrovision'\nni -ItemType Directory $o",
                    "$o = Join-Path $env:ProgramData 'Sunshine'\nren $o 'Old'",
                    "$old = Join-Path $env:ProgramData 'Sunshine'\nRemove-Item `\n    -LiteralPath $old -Force",
                    "Remove-Item -LiteralPath (Join-Path ${env:ProgramData} 'Pyrovision') -Recurse",
                    "$p = [Environment]::GetEnvironmentVariable('ProgramData')\nRemove-Item -LiteralPath \"$p\\Pyrovision\" -Recurse",
                    "$a = @{ LiteralPath = (Join-Path $env:ProgramData 'Pyrovision'); Recurse = $true }\nRemove-Item @a",
                    "$a = @{\n    LiteralPath = (Join-Path $env:ProgramData 'Pyrovision')\n    Recurse = $true\n}\nRemove-Item @a",
                    "$pd = [Environment]::GetFolderPath('CommonApplicationData')\n$info = New-Object System.IO.DirectoryInfo (Join-Path $pd 'Pyrovision')\n$info.Delete($true)",
                    "(Get-Item -LiteralPath (Join-Path $env:ProgramData 'Pyrovision')).Delete($true)"):
        check(ps_programdata_by_path(variant), f"the guard catches {variant!r}")
    check(not ps_programdata_by_path("$t = Join-Path $env:TEMP 'x'\nRemove-Item -LiteralPath $t"),
          "the guard leaves other folders alone")
    check(not ps_programdata_by_path("$o = Join-Path $env:ProgramData 'Sunshine'\nWrite-Step \"couldn't move or copy $o\""),
          "the aliases count only where a command starts, not as words in a message")
    app = read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1")
    step = app[app.index("# 4. Crash-recovery files"):app.index("if ($Action -eq 'Uninstall')")]
    check("[Pyrovision.SafeFs]::OpenBelow($programData, $oldData)" in step
          and "[Pyrovision.SafeFs]::List($fromDir)" in step
          and "[Pyrovision.SafeFs]::RemoveIfEmpty($topDir, 'Sunshine')" in step
          and "Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'" in step
          and "pyrovision-safe-fs.dll" not in app[:app.index("if ($Action -eq 'Install')")],
          "pyrovision-app.ps1 lists the crash-recovery files by handle, loading SafeFs only in -Action Install")
    # 0254 (review of track W, L4): ProgramData\Sunshine's same-named files may be another host's, so
    # none is moved or made a folder for; OpenFolder (no owner check) is used only on ProgramData
    check("MoveFileIn" not in step and "$newData" not in step and "$toDir" not in step
          and re.findall(r"OpenFolder\(([^)]*)\)", step) == ["$programData"],
          "pyrovision-app.ps1 moves no crash-recovery file out of ProgramData\\Sunshine")
    safe = read("packaging", "windows", "safe-fs", "PyrovisionSafeFs.cs")
    move = re.search(r"public static string MoveFileIn\(.*?\n    \}\n", safe, re.S)
    move = move.group(0) if move else ""
    order = ["OpenIn(from, name, DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES, FILE_SHARE_READ, 0)",
             "ATTR_REPARSE_POINT | ATTR_DIRECTORY", "LinkCount(handle) > 1", "OwnedByAdministrators(handle)",
             "RenameInto(handle, to, name,"]
    check(all(x in move for x in order) and [move.index(x) for x in order] == sorted(move.index(x) for x in order),
          "MoveFileIn: one handle, read-shared only, a plain admin-owned file with one name, renamed through that handle")


@section
def update_page_over_separate_parts():
    """VM 0021 #13: over e21 (the engine's MSI "Pyrovision Engine" under our UpgradeCode, and the
    separate Host) page 1 is the Update page, not "Install Pyrovision". Only the pages change:
    _installedProduct, which the install and uninstall flows read, stays as it was."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    found = method(cs, "HasEarlierSeparatePyrovision")
    check("GetOwnProductCodes().Count > 0" in found and "SeparateHostAppsEntryKey" in found
          and '@"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pyrovision Host"' in cs
          and "Uninstall\\Pyrovision Host'" in read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1"),
          "an earlier Pyrovision of separate parts: a product of our UpgradeCode, or the separate Host's Apps entry")
    check("_installedProduct = InstallerRunner.GetInstalledVibepolloProduct();\n"
          "      _earlierSeparateInstall = _installedProduct == null && !BuildFlavor.IsUninstallOnly\n"
          "        && InstallerRunner.HasEarlierSeparatePyrovision();" in cs,
          "read once, only when no one-install Pyrovision is found, never in the uninstaller")
    check(cs.count("_earlierSeparateInstall") == 7,
          f"used only by the start page, the Update page's text, the action kind, the done page and its Start at login box"
          f" ({cs.count('_earlierSeparateInstall')})")
    check("} else if (_installedProduct != null || _earlierSeparateInstall) {\n        ShowUpgradePage();" in cs
          and "return _earlierSeparateInstall ? InstallActionKind.Upgrade : InstallActionKind.Install;" in cs
          and "var fresh = _installedProduct == null && !_earlierSeparateInstall;" in cs,
          "page 1 is the Update page (Update Pyrovision, Update), and the done page says devices connect as before")
    check("if (_installedProduct != null) {\n        AddFooterButton(_footerLeft, MakeButton(\"Uninstall\", ButtonKind.Danger" in cs,
          "the Update page offers Uninstall only for a one-install Pyrovision")


@section
def start_at_login_on_the_done_page():
    """Owner decision 2026-11-12: the done page's "Start Pyrovision when I sign in", ticked by
    default, sets the app's own Start at login (pyrovision.exe start-at-login on|off, the code
    behind Settings' switch) as the signed-in account; a quiet install only with STARTATLOGIN=1."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    check('_startAtLoginCheckBox = MakeCheckBox("Start Pyrovision when I sign in", true);' in cs,
          "the owner's words, ticked by default")
    done = cs[cs.index("    private void ShowDonePage(InstallerResult result) {"):cs.index("    private void ShowErrorPage(")]
    check("body.Children.Add(_startAtLoginCheckBox);" in done and "_startAtLoginOwed = true;" in done
          and '(sender, e) => LeaveDonePage(_openNowCheckBox.IsChecked == true, false)' in done
          and '(sender, e) => LeaveDonePage(false, true)' in done and "RestartNow()" not in done and "Close()" not in done,
          "Done and Restart now leave the page through LeaveDonePage")

    def body_of(signature):
        at = cs.find(signature)
        return cs[at:cs.index("\n    }\n", at)] if at >= 0 else ""
    leave = body_of("    private async void LeaveDonePage(bool showApp, bool restart) {")
    order = ["if (_donePageLeave != DonePageLeave.Not) {\n        return;", "_donePageLeave = DonePageLeave.Leaving;",
             "SetDonePageEnabled(false);", "await Task.Run(() => ApplyStartAtLogin(on));", "if (_windowClosed) {\n        return;",
             "if (restart && !RestartNow()) {", "StartOwedApp(showApp);", "_donePageLeave = DonePageLeave.Left;",
             "if (!_windowClosed) {\n        Close();"]
    check(all(x in leave for x in order) and [leave.index(x) for x in order] == sorted(leave.index(x) for x in order)
          and leave.count("ApplyStartAtLogin(") == 1 and leave.count("Close()") == 1,
          "LeaveDonePage: once, the controls disabled, the box applied off the UI thread, then the restart or the app,"
          " then Close() only on a window still open (review of track W, L5)")
    enabled = body_of("    private void SetDonePageEnabled(bool enabled) {")
    check(all(x in enabled for x in ("_titleCloseButton.IsEnabled = enabled;", "_doneButton", "_restartButton", "_startAtLoginCheckBox")),
          "the title bar's X, Done, Restart now and the box are disabled while the box is applied")
    closing = body_of("    protected override void OnClosing(CancelEventArgs e) {")
    check("e.Cancel = true;" in closing and "LeaveDonePage(false, false);" in closing
          and "_donePageLeave != DonePageLeave.Left" in closing and "_donePageLeave == DonePageLeave.Leaving" in closing
          and "_startAtLoginOwed" in closing,
          "a close while the box is owed or applied (the X, Alt+F4) waits for LeaveDonePage instead")
    closed = body_of("    protected override void OnClosed(EventArgs e) {")
    check("_windowClosed = true;" in closed and "ApplyStartAtLogin(on);" in closed and "IsBackground = false" in closed
          and closed.index("new Thread(") < closed.index("ApplyStartAtLogin(on);")
          and "ApplyStartAtLogin(_startAtLoginCheckBox" not in closed and "Task.Run(" not in closed and ".Wait(" not in closed,
          "OnClosed never applies the box on the UI thread: a foreground thread does, then starts the app")
    restart = body_of("    private bool RestartNow() {")
    check("ApplyStartAtLogin" not in restart and "Close()" not in restart
          and cs.count("RestartNow()") == 3 and cs.count("if (RestartNow()) {\n") == 1
          and "RestartNow);" not in cs,
          "Restart now: the box applied before (LeaveDonePage), the window closed by its caller")
    apply = body_of("    private void ApplyStartAtLogin(bool on) {")
    check("if (!on && (_startAtLoginFresh || _startAtLoginWas == false)) {\n        return;" in apply
          and "InstallerRunner.SetStartAtLoginAsUser(InstallerRunner.DefaultInstallDirectory, on)" in apply,
          "ticked: on; unticked: off, but nothing to do after a fresh install or an update where it was off")
    # Review of track W, L6: an update's box shows Start at login as it was
    check("_startAtLoginCheckBox.IsChecked = fresh || _startAtLoginWas != false;" in done
          and "} else if (_startAtLoginRead.Status == TaskStatus.RanToCompletion && _startAtLoginRead.Result != null) {\n"
              "          _startAtLoginWas = _startAtLoginRead.Result.On;" in done
          and "_startAtLoginWas = null;" in done
          and done.index("_startAtLoginWas = null;") < done.index("_startAtLoginCheckBox.IsChecked = "),
          "the done page's box: ticked on a fresh install, else as Start at login was (ticked when that couldn't be read)")
    # VM 0029 C2: a Run value alone read as off, and nothing said why: the read and its reason go
    # to the setup's log, and a Run value there at the done page counts (the install never adds one)
    check("if (_startAtLoginWas != true) {" in done
          and "InstallerRunner.RunsAsSessionUser() ? InstallerRunner.FindOwnRunValue() : null" in done
          and done.index("InstallerRunner.FindOwnRunValue()") < done.index("_startAtLoginCheckBox.IsChecked = ")
          and 'InstallerRunner.LogSetupLine(_startAtLoginLog, "Start at login before the update: "' in done
          and done.index("Start at login before the update: ") < done.index("_startAtLoginCheckBox.IsChecked = "),
          "an update's done page logs how Start at login was read, and looks at the Run value again (VM 0029 C2)")
    flow = method_any(cs, "RunInstallFlow")
    check("_startAtLoginRead = _installedProduct != null || _earlierSeparateInstall\n        ? Task.Run(() => InstallerRunner.ReadStartAtLoginAsUser())" in flow
          and flow.index("InstallerRunner.ReadStartAtLoginAsUser()") < flow.index("CheckDiskSpace("),
          "read off the UI thread when an update starts, before anything changes")
    reader = method(cs, "ReadStartAtLoginAsUser")
    check("if (!RunsAsSessionUser()) {\n        return new StartAtLoginState { On = null," in reader
          and "IsProcessElevated" not in reader
          and reader.index("FindOwnRunValue()") < reader.index("OwnLoginTaskExists()")
          and "On = false" in reader and reader.count("On = true") == 2
          and "catch (Exception ex) {\n        return new StartAtLoginState { On = null," in reader,
          "Start at login is read as the app's Settings reads it: this account's Run value, then its logon task, as the"
          " account signed in here (elevated too: reading changes nothing); with the reason, for the log")
    run = method(cs, "FindOwnRunValue")
    check('const string runKey = @"Software\\Microsoft\\Windows\\CurrentVersion\\Run";' in run
          and "Registry.CurrentUser.OpenSubKey(runKey, false)" in run
          and "RegistryKey.OpenBaseKey(RegistryHive.Users, view)" in run
          and "new[] { RegistryView.Registry64, RegistryView.Registry32 }" in run
          and 'users.OpenSubKey(sid + "\\\\" + runKey, false)' in run and "identity.User.Value" in run
          and run.count("run.GetValue(StartAtLoginName) != null") == 2 and "SetValue" not in run and "DeleteValue" not in run,
          "the Run value is looked for in HKEY_CURRENT_USER and in the account's own hive by SID, both views, read-only")
    check("return OpenOwnLoginTask(out folder, out program) != null;" in method(cs, "OwnLoginTaskExists"),
          "the logon task counts as this account's as OpenOwnLoginTask says")
    task = method(cs, "OpenOwnLoginTask")
    check('Type.GetTypeFromProgID("Schedule.Service")' in task and "new object[] { StartAtLoginName }" in task
          and '"UserId"' in task and "identity.User.Equals(new NTAccount(" in task and "identity.User.Value" in task
          and "DeleteTask" not in task,
          "the logon task counts only when its principal is this account (read only)")
    setter = method(cs, "SetStartAtLoginAsUser")
    check(setter.index("if (!RunsAsSessionUser()) {") < setter.index("if (IsProcessElevated()) {") < setter.index("Process.Start(")
          and '"start-at-login " + (on ? "on" : "off")' in setter and "WaitForExit(60000)" in setter
          and "UseShellExecute = false" in setter,
          "the installed app's own switch, run only unelevated as the account signed in to this session, waited for")
    # VM 0029 #2: the app's "still on" is no "off": its code and what it said go to the log
    check("RedirectStandardError = true" in setter and "process.StandardError.ReadToEndAsync()" in setter
          and setter.index("ReadToEndAsync()") < setter.index("WaitForExit(60000)")
          and 'return on ? "on" : "off";' in setter and setter.index("if (process.ExitCode == 0) {") < setter.index('return on ? "on" : "off";')
          and '"the app didn\'t change it (code " + process.ExitCode' in setter,
          "the app's exit code decides; when it isn't 0, its code and its message are logged (VM 0029 #2)")
    # Elevated: on stays with Settings (a task made elevated is one the app can't remove later);
    # off removes this account's own entries only (VM 0029 #2)
    check('return on ? "left as it is: this setup runs elevated (Pyrovision\'s Settings can turn it on)" : RemoveOwnStartAtLoginElevated(app);' in setter,
          "elevated: on is left to Settings, off removes this account's own entries")
    remove = method(cs, "RemoveOwnStartAtLoginElevated")
    check("OpenOwnLoginTask(out folder, out program)" in remove
          and "string.Equals(NormalizePath(program), NormalizePath(app), StringComparison.OrdinalIgnoreCase)" in remove
          and remove.index("NormalizePath(program)") < remove.index('"DeleteTask"')
          and "new object[] { StartAtLoginName, 0 }" in remove and remove.count('"DeleteTask"') == 1
          and 'Registry.CurrentUser.OpenSubKey(@"Software\\Microsoft\\Windows\\CurrentVersion\\Run", true)' in remove
          and "run.DeleteValue(StartAtLoginName, false);" in remove
          and "Registry.Users" not in remove and "Registry.LocalMachine" not in remove
          and "schtasks" not in remove and "_arguments" not in remove and "Property" not in remove,
          "the elevated removal: only \\Pyrovision Host, only this account's, only when it starts this install's"
          " pyrovision.exe, and this account's own Run value; nothing named from outside")
    check(cs.count("RemoveOwnStartAtLoginElevated(") == 2,
          "the elevated removal has one caller: SetStartAtLoginAsUser with the box unticked")
    app_ps1 = read("src_assets", "windows", "misc", "migration", "pyrovision-app.ps1")
    uninstall = app_ps1[app_ps1.index("if ($Action -eq 'Uninstall') {"):]
    check("Get-ScheduledTask -TaskPath '\\' -TaskName $taskName" in uninstall
          and "if ($task -and (Test-OurProgram ([string]$task.Actions[0].Execute).Trim('\"'))) {\n        Unregister-ScheduledTask" in uninstall,
          "the uninstall (SYSTEM, REMOVESTARTATLOGIN=1) removes the logon task, whoever made it, only when it starts our program")
    session = method(cs, "RunsAsSessionUser")
    check("identity.IsSystem" in session and "QueryOwnSessionText(5)" in session and "QueryOwnSessionText(7)" in session
          and "identity.User.Equals(account.Translate(typeof(SecurityIdentifier)))" in session,
          "not SYSTEM, and the process's account is the session's user")
    quiet = method(cs, "ApplyQuietStartAtLogin")
    check("result.Operation != InstallerOperation.Install || !result.Succeeded" in quiet
          and "QuietStartAtLoginRequested(arguments.ForwardedArguments)" in quiet
          and "SetStartAtLoginAsUser(DefaultInstallDirectory, true)" in quiet
          and 'operation != null && !string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)' in quiet
          and "InstallerRunner.TryWriteQuietFailureLog(cliResult);\n          InstallerRunner.ApplyQuietStartAtLogin(parsed, cliResult);" in cs,
          "a quiet install: only with STARTATLOGIN=1, after it succeeded, in the process the user started")
    check('return value == "1";' in method(cs, "QuietStartAtLoginRequested"), "STARTATLOGIN=1 only")


@section
def progress_follows_the_msi_script():
    """VM 0029 #3: the progress list ran ~2 min ahead of the MSI. Its steps are reached by the
    script's own "ActionStart(Name=X," lines (written when an action runs), never the immediate
    phase's "Action start hh:mm:ss: X." (the script being built, InstallFinalize's among them),
    and they come in the order the script runs them (the firewall after the service starts)."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    poll = method_any(cs, "PollProgressLog")
    check('text.IndexOf("ActionStart(Name=" + marker + ",", StringComparison.Ordinal) >= 0' in poll
          and '(ProgressImmediateMarkers.Contains(marker) && text.IndexOf(": " + marker + ".", StringComparison.Ordinal) >= 0)' in poll
          and '"Name=" + marker' not in poll,
          "a step is reached when the script starts its action; \"Action start\" only for real immediate actions")
    immediate = cs[cs.index("ProgressImmediateMarkers = new HashSet<string>"):]
    immediate = immediate[:immediate.index("};")]
    check('"StopSvcQuietImmediate", "KillProcsQuietImmediate"' in immediate and immediate.count('"') == 4,
          "the immediate markers: the uninstall's service stop and process kill only")
    steps = re.findall(r'AddProgressStep\("([^"]+)", "[^"]+"((?:,\s*"[^"]+")*)\);', cs)
    described = re.search(r'Description="([^"]+)"\s+Type="ownProcess"', read("packaging", "windows", "wix", "custom_actions.wxs"))
    check(described and f'sc description %SERVICE_NAME% "{described.group(1)}"'
          in read("src_assets", "windows", "misc", "service", "install-service.bat"),
          "the MSI and install-service.bat give the service one description")
    markers = {name: re.findall(r'"([^"]+)"', rest) for name, rest in steps}
    install = ["Checking Windows", "Installing the app", "Adding the display driver", "Installing the Pyrovision service",
               "Starting Pyrovision", "Letting devices through the firewall"]
    check([n for n, _ in steps if n in install] == install, f"install steps in the script's order: {[n for n, _ in steps]}")
    check(markers.get("Starting Pyrovision") == ["StartServices"]
          and markers.get("Letting devices through the firewall") == ["PvFirewall"]
          and "InstallFinalize" not in cs[cs.index('AddProgressStep("Checking Windows"'):cs.index('AddProgressStep("Letting devices')+200],
          "the service start, then the firewall last; InstallFinalize (an immediate action) marks nothing")
    every = [m for ms in markers.values() for m in ms]
    check(not [m for m in every if m.startswith("Set")] and not {"CostInitialize", "InstallValidate", "InstallFinalize"} & set(every),
          f"no property-setting or immediate-phase action is a marker: {every}")
    # Every install marker is an action the script runs (deferred or a standard script action),
    # sequenced in that order: the firewall after StartServices
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    for m in ("PvMoveEngineState", "InstallSudovda", "InstallVirtualDisplayDriver", "MigrateConfig", "RunInstallerMigrations",
              "PvAppInstall", "PvFirewall"):
        defined = re.search(r'<CustomAction Id="' + m + r'"[^>]*>', patch + custom)
        check(defined is not None and 'Execute="deferred"' in defined.group(0), f"{m} is a deferred action")
    check('<Custom Action="SetPvFirewall" After="StartServices">' in patch, "the firewall runs after the service starts")


@section
def licence_page_and_driver_licences():
    """Pyrovision (owner, 2026-12-11): the app is GPL-3.0-only like the streaming service. The
    setup's licence page shows both licences with no tick, Install is on from the start, and an
    update never comes back to the page (the GPL needs no acceptance, section 9). The texts of
    the drivers from other projects are installed under licenses\\drivers, unchanged."""
    import hashlib
    import json
    setup = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    for gone in ("Closed source", "resell", "I accept the Pyrovision licence", "_acceptLicenceCheckBox",
                 "LicenceNeedsAcceptance", "RememberLicenceAccepted", "AppLicenceFingerprint",
                 "\"Two licences\"", "_licenceFromUpgrade"):
        check(gone not in setup, f"the setup has no {gone} (the app's licence takes no tick)")
    check('key.SetValue("AcceptedAppLicence"' not in setup and "SetValue(AcceptedLicenceValue" not in setup,
          "the setup never writes an accepted-licence hash")
    page = setup.split("private void ShowLicencePage() {")[1].split("\n    }\n")[0] if "private void ShowLicencePage() {" in setup else ""
    check('MakeTitleBlock("Free software",' in page
          and page.count('MakeTag("Open source · GPL 3.0", true)') == 2
          and page.count('OpenExternalUrl(SourceOfferLink())') == 2,
          "the licence page: \"Free software\", two GPL cards, each with Get source to the tag's release")
    check('EndPage("Free software", string.Empty, install);' in page, "the licence page's focus is on Install")
    check("_installPrimaryButton.IsEnabled = !_isBusy;" in setup, "Install is on unless the setup is busy")
    upgrade = setup.split("private void ShowUpgradePage() {")[1].split("\n    }\n")[0] if "private void ShowUpgradePage() {" in setup else ""
    check(upgrade and "ShowLicencePage" not in upgrade and "async (sender, e) => await StartInstallAsync());" in upgrade,
          "an update, reinstall or downgrade goes straight to the install, never to the licence page")
    layout = read("packaging", "windows", "bootstrapper", "test_layout.ps1")
    check("_acceptLicenceCheckBox" not in layout and '"ShowLicencePage", false' not in layout,
          "test_layout.ps1 follows the page (no tick, no fromUpgrade argument)")
    # The driver licence texts: installed with the app, and the upstream texts unchanged
    cmake = read("cmake", "packaging", "windows.cmake")
    block = re.search(r'install\(FILES "\$\{CMAKE_SOURCE_DIR\}/packaging/windows/driver_licenses/README\.txt".*?\)', cmake, re.S)
    check(block is not None and all(f"driver_licenses/{n}" in block.group(0) for n in
                                    ("libvirtualdisplay-LICENSE.txt", "nefcon-LICENSE.txt", "SudoVDA-licence-statement.txt",
                                     "Windows-driver-samples-LICENSE.txt"))
          and 'DESTINATION "licenses/drivers" COMPONENT application' in block.group(0),
          "the driver licence texts go to licenses\\drivers with the app")
    texts = ROOT / "packaging" / "windows" / "driver_licenses"
    # cmake installs these bytes as they are: CRLF from a checkout with core.autocrlf would differ
    # from the texts committed (the hashes below)
    crlf = sorted(p.name for p in texts.iterdir() if p.is_file() and b"\r" in p.read_bytes())
    check(not crlf, f"the driver licence texts keep their LF line ends (installed byte for byte): CR in {crlf}")
    pin = json.loads(read("third-party", "libvirtualdisplay-release", "windows-x64.json"))
    lvd = (texts / "libvirtualdisplay-LICENSE.txt").read_bytes()
    # The release archive's LICENSE has CRLF line ends; the copy here has LF
    check(b"\r" not in lvd and hashlib.sha256(lvd.replace(b"\n", b"\r\n")).hexdigest() == pin["files"]["LICENSE"],
          "libvirtualdisplay-LICENSE.txt is the pinned release archive's LICENSE (bump it with the pin)")
    check(pin["tag"] == "v1.6.4" and "libvirtualdisplay v1.6.4" in (texts / "README.txt").read_text(encoding="utf-8"),
          "README.txt names the pinned libvirtualdisplay release")
    nef = (texts / "nefcon-LICENSE.txt").read_bytes()
    check(hashlib.sha256(nef).hexdigest() == "19be8cb05e2604e7dad1c8970b2605288275abbe8519746bbc6421ed55a9df73"
          and b"Copyright (c) 2022-2025 Nefarius Software Solutions e.U." in nef,
          "nefcon-LICENSE.txt is nefcon's LICENSE at v1.14.0 (nefconc.exe 1.14.0.0)")
    sudo = (texts / "SudoVDA-licence-statement.txt").read_text(encoding="utf-8")
    check("\nMIT and CC0 or Public Domain (for changes I made, please consult Microsoft for their license), "
          "choose the least restrictive option.\n" in sudo
          and "a4b09fa2aa731a964d0cb5d139cb1e6240e4da12" in sudo and "https://github.com/SudoMaker/SudoVDA" in sudo,
          "SudoVDA's README statement is quoted word for word, with the repository and commit")
    mspl = (texts / "Windows-driver-samples-LICENSE.txt").read_bytes()
    check(hashlib.sha256(mspl).hexdigest() == "07639618c7b94ab9953cc61715f6325877e1854dca611ed9b1bd54497cf5e93a"
          and mspl.startswith(b"The Microsoft Public License (MS-PL)\n"),
          "Windows-driver-samples-LICENSE.txt is the MS-PL LICENSE of Windows-driver-samples at d43983a9, unchanged")
    check("\n\nCopyright (c) Microsoft Corporation\n\n" in sudo and "Windows-driver-samples-LICENSE.txt" in sudo,
          "the SudoVDA file carries its Driver.cpp's Microsoft copyright notice and names the MS-PL text")
    readme = (texts / "README.txt").read_text(encoding="utf-8")
    check("\nWindows-driver-samples-LICENSE.txt\n" in readme and "d43983a97c79e5e7eafb4948fd2678f5e709838b" in readme,
          "README.txt names the MS-PL text with the commit it was taken at")


@section
def public_properties_on_system_command_lines():
    """Track W5: every public property in a PowerShell or cmd command line sits inside double
    quotes, and is made plain in the execute sequence before costing: a 0/1 choice becomes "1" or
    "0", any other text is emptied when it holds a double quote. INSTALL_ROOT is pinned instead
    (PvSetInstallRoot, condition 1, in both sequences, then checked for equality)."""
    import html
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    used = set()
    for wxs in sorted((ROOT / "packaging" / "windows" / "wix").glob("*.wxs")):
        for action, value in command_values(wxs.read_text(encoding="utf-8")):
            loose = unquoted_public_properties(value)
            check(not loose, f"{wxs.name} {action}: {', '.join(loose)} outside double quotes")
            used.update(re.findall(r"\[([A-Z][A-Z0-9_]*)\]", value))
    check({"DAILY_UNSIGNED_DRIVER_POLICY", "REMOVEVIRTUALGAMEPADDRIVER", "FACTORYRESET"} <= used,
          f"the guard reads the command lines ({sorted(used)})")
    # Every exec action's command line is read, whatever it runs (review of track W, L1: icacls and
    # the app's own command lines too, not only PowerShell and cmd)
    every = [a for w in sorted((ROOT / "packaging" / "windows" / "wix").glob("*.wxs")) for a in custom_actions(w.read_text(encoding="utf-8"))]
    execs = {a["Id"] for a in every if "QuietExec" in a.get("DllEntry", "") and a.get("Execute") in ("deferred", "commit", "rollback")}
    by_id = {a.get("Id"): a for a in every}
    read_for = {by_id[i]["Property"] for w in sorted((ROOT / "packaging" / "windows" / "wix").glob("*.wxs"))
                for i, _ in command_values(w.read_text(encoding="utf-8"))}
    check(len(execs) > 30 and execs <= read_for and {"PvSetOwner", "ResetAcls", "PvFirewall", "MigrateConfig"} <= read_for,
          f"every deferred exec action's command line is read ({sorted(execs - read_for)} not)")
    # The guard itself, on the forms 0130 had and on the colon form
    for old in ('"x.ps1" -DailyUnsignedPolicy [DAILY_UNSIGNED_DRIVER_POLICY]',
                '"x.ps1" -RemoveDriverStorePackage:[REMOVEVIRTUALGAMEPADDRIVER]',
                '"x.ps1" -A "[FACTORYRESET]." -B [REMOVELOGS]'):
        check(unquoted_public_properties(old), f"the guard catches {old}")
    for ok in ('"x.ps1" -DailyUnsignedPolicy "[DAILY_UNSIGNED_DRIVER_POLICY]"', '"x.ps1" -R:"[REMOVELOGS]"',
               '"cmd" /C "$r=(\'[INSTALL_ROOT]\')"', '"x" [System64Folder] [PvOwnsSudoVdaCert]'):
        check(not unquoted_public_properties(ok), f"the guard allows {ok}")
    execute = patch[patch.index("<InstallExecuteSequence>"):patch.index("</InstallExecuteSequence>")]
    ui = patch[patch.index("<InstallUISequence>"):patch.index("</InstallUISequence>")]
    for seq in (execute, ui):
        check('<Custom Action="PvSetInstallRoot" Before="CostInitialize">1</Custom>' in seq,
              "INSTALL_ROOT is pinned in every sequence (so it needs no plain-making)")
    afters = dict(re.findall(r'<Custom Action="([^"]+)" After="([^"]+)"', execute))
    check('<Property Id="PvDoubleQuote" Value="&quot;"/>' in custom, "the double quote to look for")
    for prop in sorted(used - {"INSTALL_ROOT"}):
        zero = re.search(r'<CustomAction Id="([^"]+)" Property="' + prop + r'" Value="0"/>', custom)
        empty = re.search(r'<CustomAction Id="([^"]+)" Property="' + prop + r'" Value="\[PvNoValue\]"/>', custom)
        found = zero or empty
        check(found is not None, f"{prop} is made plain before the command lines")
        if not found:
            continue
        action = found.group(1)
        cond = f'{prop} &lt;&gt; "1"' if zero else f"{prop} &gt;&lt; PvDoubleQuote"
        check(f'<Custom Action="{action}" After="{afters.get(action, "")}">{cond}</Custom>' in execute,
              f"{action} runs when {html.unescape(cond)}")
        # Chained after PvSetExpectedRoot (before CostInitialize, after AppSearch)
        at, steps = action, 0
        while at in afters and at != "PvSetExpectedRoot" and steps < 40:
            at, steps = afters[at], steps + 1
        check(at == "PvSetExpectedRoot", f"{action} runs before costing, after PvSetExpectedRoot ({at})")
        # Free text (review of track W, L2): a trailing backslash before its closing quote would
        # escape the quote (\" is a literal quote to CommandLineToArgvW and PowerShell's -File) and
        # run on into the next argument, so it carries a suffix inside the quotes ("[P].") or ends
        # the command line
        if empty:
            for wxs in sorted((ROOT / "packaging" / "windows" / "wix").glob("*.wxs")):
                for action, value in command_values(wxs.read_text(encoding="utf-8")):
                    for m in re.finditer(r'\[' + prop + r'\]"', value):
                        check(value[m.end():].strip() == "",
                              f"{wxs.name} {action}: [{prop}] ends its quotes with nothing after it and isn't the last argument")
        # A 0/1 choice is read as "1" = on everywhere, so "0" for anything else changes nothing
        if zero:
            check(not re.search(prop + r'\s*(?:=|&lt;&gt;)\s*"0"', patch + custom),
                  f"no condition tells {prop}=\"0\" from another value that isn't \"1\"")


DRIVER_STEPS = ("Sudovda", "VirtualDisplayDriver", "VirtualGamepadDriver", "UsbIpTransport")


@section
def setup_installs_no_driver():
    """0271: no setup installs a driver or, through a driver's script, adds a certificate. Every
    driver install row needs PvSetupInstallsDrivers = "1", a private property authored "0" and set
    to "0" again before any Set* step. The removal rows don't use it."""
    properties, execute, _, _ = msi_parts()
    custom = read("packaging", "windows", "wix", "custom_actions.wxs")
    patch = read("packaging", "windows", "wix", "patch_custom_actions.wxs")
    gate = 'PvSetupInstallsDrivers = "1"'
    for step in DRIVER_STEPS:
        for action in (f"SetInstall{step}", f"Install{step}"):
            text = condition(execute, action) or ""
            # The gate is the last AND of a condition with no OR outside brackets
            check(text.endswith(f" AND {gate}") and " OR " not in re.sub(r"\([^()]*\)", "", text), f"{action} runs only with {gate}: {text!r}")
    # Any other step that runs a driver's script is one of the known removals
    runs = {a.get("Property") for a in custom_actions(custom) if "[INSTALL_ROOT]drivers\\" in (a.get("Value") or "")}
    installs = {f"Install{step}" for step in DRIVER_STEPS}
    removals = {"UninstallSudovda", "UninstallVirtualDisplayDriver", "RemoveVirtualGamepadRoot", "UnregisterVulkanHdrLayer"}
    check(runs == installs | removals, f"the steps that run a driver's script are the known ones: {sorted(runs ^ (installs | removals))}")
    for action in sorted(removals):
        text = condition(execute, action) or ""
        check(UNINSTALL in text and "PvSetupInstallsDrivers" not in text, f"{action} runs at an uninstall, whatever the gate: {text!r}")
    for wxs in sorted((ROOT / "packaging" / "windows" / "wix").glob("*.wxs")):
        text = wxs.read_text(encoding="utf-8")
        check(not re.search(r"certutil|Import-Certificate|<iis:Certificate", text, re.I), f"{wxs.name} imports no certificate itself")
    node = properties.get("PvSetupInstallsDrivers")
    check(node is not None and node.get("Value") == "0" and node.get("Secure") is None, 'PvSetupInstallsDrivers is a private property, "0"')
    setters = [a for a in custom_actions(custom) + custom_actions(patch) if a.get("Property") == "PvSetupInstallsDrivers"]
    check([(a.get("Id"), a.get("Value")) for a in setters] == [("PvNoSetupDrivers", "0")], "only PvNoSetupDrivers sets PvSetupInstallsDrivers, to 0")
    row = execute.get("PvNoSetupDrivers")
    check(row is not None and row.get("After") == "PvPlainInstallDisplayDriver" and condition(execute, "PvNoSetupDrivers") == "1",
          "PvNoSetupDrivers runs every time, before costing")
    default = [a for a in custom_actions(custom) if a.get("Id") == "DefaultDisplayDriverSelection"]
    check(len(default) == 1 and default[0].get("Value") == "0", "INSTALL_DISPLAY_DRIVERS defaults to 0")
    restore = condition(execute, "RestoreSavedDisplayDriverSelection") or ""
    check(restore == 'INSTALL_DISPLAY_DRIVERS="" AND SAVED_DISPLAY_DRIVER_SELECTION="0"', f"a saved display choice of 1 is not restored: {restore!r}")
    # A fresh PC with INSTALL_VIRTUAL_DISPLAY_DRIVER=0 would get a backend whose driver nothing installs
    migrations = [a.get("Value") for a in custom_actions(custom) if a.get("Id") == "SetRunInstallerMigrations"]
    check(len(migrations) == 1 and "INSTALL_VIRTUAL_DISPLAY_DRIVER" not in migrations[0], "INSTALL_VIRTUAL_DISPLAY_DRIVER doesn't change engine.conf's backend")
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    for flag in ("_showInstallDisplayDriverOption", "_showInstallVirtualGamepadOption", "_showInstallUsbIpTransportOption"):
        check(re.findall(rf"\b{flag} = ([^;]+);", cs) == ["false"], f"the setup shows no driver option: {flag}")
    link = "body.Children.Add(MakeOptionsLink(async (sender, e) => await ShowDriverOptionsAsync()));"
    check(cs.count(link) == len(re.findall(r"if \(HasDriverOptions\(\)\) \{\s*" + re.escape(link), cs)) == 2, "the Driver options link shows only with an option")
    check("if (_showInstallDisplayDriverOption && _virtualDisplayDriverCheckBox.IsChecked == true) {" in cs, "no progress step names a driver install")
    check("private bool _installDisplayDriversRequested = false;" in cs, "InstallerArguments: the display driver is off by default")
    check('"INSTALL_DISPLAY_DRIVERS=" + (arguments != null && arguments.InstallDisplayDriversRequested ? "1" : "0")' in cs,
          "BuildDriverSelectionArguments: no arguments means off")
    check("DisplayEnabled = false;" in cs and 'read("DisplayEnabled")' not in cs, "a saved DisplayEnabled is not read")


def cs_member(cs, signature):
    """A member of a class in VibeshineInstaller.cs, from its signature to its closing brace."""
    at = cs.find("    " + signature + " {\n")
    return cs[at:cs.index("\n    }\n", at)] if at >= 0 else ""


@section
def setup_close_while_busy():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S10: Alt+F4 and the taskbar's Close go past the greyed X. While msiexec runs they closed
    the window: the install went on unseen and the app never started."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    closing = cs_member(cs, "protected override void OnClosing(CancelEventArgs e)")
    guard = "OnClosing(CancelEventArgs e) {\n      if (_isBusy) {\n        e.Cancel = true;\n        return;\n      }\n"
    check(guard in closing and "DonePageLeave.Leaving" in closing.split(guard)[-1],
          "OnClosing refuses a close while setup works, before the done page's rule")
    busy = cs_member(cs, "private void SetBusyState(bool busy)")
    check("_isBusy = busy;" in busy, "SetBusyState sets the state OnClosing reads")
    run = cs_member(cs, "private async Task RunOperationAsync(Func<Task<InstallerResult>> actionFactory, string actionLabel, string inProgressText, string successText)")
    check("SetBusyState(true);\n      ShowProgressPage(uninstall);" in run, "an operation is busy from its progress page on")
    check("finally {\n        StopProgressWatch();\n        SetBusyState(false);\n      }" in run,
          "a failed operation gives the close back too")
    check('Call(window, "OnClosing", closing);' in read("packaging", "windows", "bootstrapper", "test_layout.ps1"),
          "test_layout.ps1 closes a busy window")


@section
def layout_test_changes_nothing():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """test_layout.ps1 closed done pages with their boxes owed: on a PC with Pyrovision that turned Start
    at login on and started the app."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    layout = read("packaging", "windows", "bootstrapper", "test_layout.ps1")
    check("""  static void CloseUnchanged(InstallerWindow window) {
    SetField(window, "_startAtLoginOwed", false);
    SetField(window, "_appStartOwed", false);
    window.Close();
  }
""" in layout and layout.count(".Close()") == 1, "every page is closed with nothing owed")
    owed = set(re.findall(r"^    private bool (_\w+Owed);", cs, re.M))
    check(owed == {"_startAtLoginOwed", "_appStartOwed"}, f"the test clears everything a page can owe: {sorted(owed)}")
    # What the test reaches in the setup. A new name here: first read what it does to the PC
    pages = {"ShowWelcomePage", "ShowDriverOptionsAsync", "ShowLicencePage", "ShowLicenseDialogAsync", "ShowProgressPage", "ShowDonePage",
             "ShowErrorPage", "ShowUpgradePage", "ShowStreamNote", "ShowUninstallConfirmPage", "ShowUninstallDonePage", "ShowNotInstalledPage"}
    called = re.findall(r"\bCall\((?!InstallerWindow )(\w+), (?:\"(\w+)\")?", layout)
    check({name for _, name in called} == pages | {"SetProgressIndex", "SetBusyState", "SetDonePageEnabled", "OnClosing", "ResolveOverlay",
                                                   "GetInstallActionKind"}, f"the methods the test calls: {sorted({n for _, n in called})}")
    check(set(re.findall(r"InstallerRunner\.(\w+)", layout)) == {"BuildOtherStreamHostMessage", "StreamNameFromSession", "InstalledProductInfo"},
          "the test runs nothing of the installer itself")
    check(not re.search(r"\bResult\([^;]*LogPath|\.LogPath|Registry|Process\.|\.Show\(|ShowDialog|RaiseEvent|Dispatcher|MsiPathOverride|/resource", layout),
          "no log to write to, no shown window, no message loop, no payload to unpack")
    check(re.findall(r'"(_\w+)"\)\.IsChecked = ', layout) == ["_removeSettingsCheckBox"], "no driver box is ticked: that is saved in the registry")


@section
def overlay_owns_the_keys():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S8: with a dialog open, Esc and Enter pressed the page's Cancel and Next behind it, and Tab
    left it. The page is disabled by its two parents: SetBusyState and UpdateInstallButtonState set the
    buttons' own IsEnabled."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    show = cs_member(cs, """private Task<string> ShowOverlayAsync(
      string title,
      string message,
      string primaryText,
      string secondaryText,
      bool showSecondary,
      Action<StackPanel> buildContent,
      int autoCloseSeconds)""")
    order = ["_bodyScroll.IsEnabled = false;", "_footer.IsEnabled = false;", "_overlayGrid.Visibility = Visibility.Visible;",
             "_overlayPrimaryButton.Focus();"]
    check(all(show.count(x) == 1 for x in order) and [show.index(x) for x in order] == sorted(show.index(x) for x in order),
          "an open dialog disables the page and the footer, then takes the focus")
    for line in ("_overlayPrimaryButton.IsCancel = !showSecondary;", "_overlaySecondaryButton.IsCancel = showSecondary;"):
        check(show.count(line) == 1, f"Esc presses the dialog's Cancel, or its only button: {line}")
    for line in ('_overlaySecondaryButton = MakeButton("Cancel", ButtonKind.Secondary, (sender, eventArgs) => ResolveOverlay("secondary"));',
                 '_overlayPrimaryButton = MakeButton("OK", ButtonKind.Primary, (sender, eventArgs) => ResolveOverlay("primary"));'):
        check(cs.count(line) == 1, f"each button gives its own answer: {line}")
    check(cs.count("_overlayPrimaryButton.IsDefault = true;") == 1, "Enter presses the dialog's primary button")
    check(cs.count("KeyboardNavigation.SetTabNavigation(overlayCard, KeyboardNavigationMode.Cycle);") == 1, "Tab stays in the dialog")
    resolve = cs_member(cs, "private void ResolveOverlay(string result)")
    # The awaiting code may run inside TrySetResult and open the next dialog
    order = ["_bodyScroll.IsEnabled = true;", "_footer.IsEnabled = true;", "tcs.TrySetResult(result);"]
    check(all(resolve.count(x) == 1 for x in order) and [resolve.index(x) for x in order] == sorted(resolve.index(x) for x in order),
          "a closed dialog gives the page and the footer back before its caller goes on")
    check(len(re.findall(r"(?:_bodyScroll|_footer)\.IsEnabled = ", cs)) == 4, "nothing else disables the page")
    check(", CheckOverlayKeys);" in read("packaging", "windows", "bootstrapper", "test_layout.ps1"), "test_layout.ps1 opens a dialog and reads the keys' owners")


@section
def stream_note():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S12: an update or an uninstall ends a running stream, so its page says so. The engine is
    asked off the UI thread and for at most two seconds, and its self-signed certificate is taken on
    that request alone: the process downloads WebView2 too. The request and its answer run for real in
    the Pyrovision repository's tools/dev/tests/test_setup_stream_note.py."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    ask = method(cs, "RunningStreamName")
    check("ServerCertificateValidationCallback = " in ask and cs.count("ServerCertificateValidationCallback") == 1
          and not re.search(r"ServicePointManager\s*\.\s*ServerCertificateValidationCallback|\bCertificatePolicy\b", cs),
          "the engine's certificate is accepted on its own request only")
    for line in ('"https://127.0.0.1:" + control.Port + "/api/session"', "request.Timeout = timeoutMs;",
                 "request.ReadWriteTimeout = timeoutMs;", "request.Proxy = null;", "request.AllowAutoRedirect = false;",
                 "request.KeepAlive = false;", 'request.Headers["Authorization"] = "Bearer " + control.Key;',
                 "System.Net.ServicePointManager.SecurityProtocol |= System.Net.SecurityProtocolType.Tls12;"):
        check(ask.count(line) == 1, f"the engine's session list is asked for as the app does, bounded: {line}")
    check(re.search(r"\} catch \{\n        return null;\n      \}\n    \}\n$", ask) is not None, "any failure means no note")
    check("private const int StreamCheckTimeoutMs = 2000;" in cs, "two seconds at most")
    start = cs_member(cs, "private void StartStreamCheck()")
    order = ["var page = _bodyScroll.Content;", "Task.Run(() => {", "InstallerRunner.RunningStreamName(InstallerRunner.EngineControlFile, StreamCheckTimeoutMs)",
             "Dispatcher.BeginInvoke(", "if (!_windowClosed && ReferenceEquals(_bodyScroll.Content, page)) {\n            ShowStreamNote(name);"]
    check(all(start.count(x) == 1 for x in order) and [start.index(x) for x in order] == sorted(start.index(x) for x in order),
          "asked on a worker thread; the note goes only onto the page that asked")
    check(cs.count("RunningStreamName(") == 2, "nothing asks on the UI thread")
    check('Path.Combine(DefaultInstallDirectory, "config", "pyrovision-control.json")' in cs, "the engine's control file (patch 0059)")
    for page in ("ShowUpgradePage", "ShowUninstallConfirmPage"):
        check(cs_member(cs, f"private void {page}()").count("StartStreamCheck();") == 1, f"{page} asks for a running stream")
    check("if (kind == InstallActionKind.Upgrade) {\n        StartStreamCheck();\n      }" in cs_member(cs, "private void ShowUpgradePage()"),
          "a reinstall and an older version get no note: its words are an update's")
    note = cs_member(cs, "private void ShowStreamNote(string name)")
    # The answer can come two seconds after the page: a note in the page would move a toggle under the pointer
    check(re.search(r"\n      var note = MakeNote\(false, text, null\);\n      note\.Margin = [^\n]*\n      _noteRow\.Child = note;\Z", note)
          and "_bodyScroll" not in note and "_footer" not in note, "the amber note goes in its own row, and the page stays as it is")
    root = cs[cs.index("var root = new Grid {"):cs.index("      var overlayBodyScroll = ")]
    check(re.findall(r"root\.RowDefinitions\.Add\(new RowDefinition \{ Height = (.*) \}\);", root)
          == ["GridLength.Auto", "new GridLength(1, GridUnitType.Star)", "GridLength.Auto", "GridLength.Auto"],
          "only the body gives way to the note, so the footer keeps its place")
    for line in ("Grid.SetRow(_bodyScroll, 1);", "Grid.SetRow(_noteRow, 2);", "Grid.SetRow(_footer, 3);", "Grid.SetRowSpan(_overlayGrid, 4);",
                 "_noteRow = new Border();"):
        check(root.count(line) == 1, f"the note's row is between the body and the footer, and a dialog covers all: {line}")
    check(cs_member(cs, "private StackPanel BeginPage(SetupPage page)").count("_noteRow.Child = null;") == 1 and cs.count("_noteRow.Child = ") == 2,
          "the next page starts without the note")
    # B-S1 and B-S2 (docs/design/Installer.dc.html, Uninstall.dc.html); docs/design/voice.md's limits
    check('var text = _page == SetupPage.UninstallConfirm\n        ? "A stream to " + name + " is running. Uninstalling ends it."\n        : "' in note, "each page has its own words")
    said = re.findall(r'"A stream to " \+ name \+ "([^"]*)"', note)
    check(said == [" is running. Uninstalling ends it.", " is running. Updating ends it."], f"the note's words are the boards': {said}")
    for text in said:
        words = [w for w in re.findall(r"[A-Za-z']+", "A stream to" + text) if w.lower() not in ("a", "an", "the")]
        check(text.count(".") == 2 and len(words) <= 15, f"two short sentences: {text}")
    layout = read("packaging", "windows", "bootstrapper", "test_layout.ps1")
    check(all(x in layout for x in ('"setup-6b-upgrade-stream"', '"uninstall-1c-confirm-stream"', ", CheckStreamNames);", "CheckNoteInSight(window, page));", "CheckNoteMovesNothing(page, size)")),
          "test_layout.ps1 lays out both notes, measures that they move nothing, and reads the session list's cases")
    # At 480x400 the note brings the scroll bar, which narrows the page: a width is not a move
    moves = layout[layout.index("  static void CheckNoteMovesNothing("):layout.index("  // The first streaming session with a name")]
    check("now.Left" in moves and "now.Top" in moves and "now.Width" not in moves and "now.Height" not in moves,
          "the note check compares places, not sizes")
    main = layout[layout.index("  static int Main("):layout.index("\n'@ | Set-Content")]
    check(main.count("    Check(") >= 9 and not re.search(r"^ *(?:marks \+= )?Check(?!\()\w*\(", main, re.M) and "throw " not in main
          and "return failed == 0 ? 0 : 1;" in main, "each check of test_layout.ps1 reports by itself, and the script fails at the end")
    check("""    try {
      check();
    } catch (Exception error) {
      ++failed;
""" in layout and len(re.findall(r"\bfailed\b *[-+*/]?=[^=]|--failed|failed--", layout)) == 0, "a failed check of test_layout.ps1 is counted, and nothing resets the count")
    check(layout.rstrip().endswith("""
& "$testDir/LayoutTest.exe" $OutputDir
if ($LASTEXITCODE -ne 0) { throw 'Layout test failed.' }"""), "test_layout.ps1 throws when a check failed")


@section
def report_failure_waits():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S6: a failed report save closed its own dialog after five seconds, read or not."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    info = cs_member(cs, "private async Task ShowOverlayInfoAsync(string title, string message)")
    check(info.rstrip().endswith("null,\n        0);"), "ShowOverlayInfoAsync's dialog stays until it is closed")
    check(cs.count('await ShowOverlayInfoAsync("Report not saved", ReportNotSaved);') == 2 == cs.count("await ShowOverlayInfoAsync("),
          "both failed report saves use it, and nothing else does")


@section
def one_app_sentence():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S11: every update said that Pyrovision becomes one app. Only an earlier install of
    separate parts was more than one."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    page = cs_member(cs, "private void ShowUpgradePage()")
    said = "Pyrovision becomes one app with one entry in Windows Apps."
    check(f': _earlierSeparateInstall ? "{said} Your pairings, apps and settings stay."\n'
          '        : "Your pairings, apps and settings stay.";' in page and cs.count(said) == 1,
          "the one-app sentence shows only over an earlier install of separate parts")
    check('? "Your pairings, apps and settings stay. An older version may not read settings a newer one saved."' in page,
          "the downgrade's text")
    layout = read("packaging", "windows", "bootstrapper", "test_layout.ps1")
    check('"setup-6c-update-current"' in layout and layout.count('CheckHelp(window, "') == 2, "test_layout.ps1 reads both texts")
    # The window reads the PC's install, and LayoutTest.exe is version 0.0.0.0: an installed Pyrovision made every page an older version's
    show = layout[layout.index("  static void Show("):layout.index("  static void CheckHelp(")]
    first = show.index('if (page == "')
    check(0 <= show.find('SetField(window, "_installedProduct", null);') < first and 0 <= show.find('SetField(window, "_earlierSeparateInstall", false);') < first,
          "test_layout.ps1's pages don't depend on what the PC has installed")
    check(layout.count("new InstallerWindow(") == 1 + layout.count("var window = new InstallerWindow(new InstallerArguments());") and "UninstallUiRequested" in layout,
          "the uninstall pages have every toggle on any PC")


@section
def one_install_size():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S14: the welcome page said 450 MB while the disk check asked for 500."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    welcome, space = cs_member(cs, "private void ShowWelcomePage()"), method(cs, "CheckDiskSpace")
    check(cs.count("private const long InstallSizeMb = 500;") == 1, "one install size, in MB")
    check('"Needs about " + InstallSizeMb + " MB"' in welcome, "the welcome page shows it")
    check("driveInfo.AvailableFreeSpace < InstallSizeMb * 1024 * 1024" in space
          and '+ "Pyrovision needs about " + InstallSizeMb + " MB, so it may not install."' in space,
          "the disk check compares with it and shows it")
    check(welcome and space and not re.search(r"\b(?!1024\b)\d{3,}|\d\s*MB", welcome + space), "no other size in either")


@section
def bar_counts_finished_steps():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S15: without the MSI log the bar sat half a step in from start to end."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    progress = cs_member(cs, "private void SetProgressIndex(int index)")
    check("var fraction = (double)index / _progressSteps.Count;" in progress, "the bar is filled by the finished steps over all of them")
    check("_progressDoneColumn.Width = new GridLength(fraction, GridUnitType.Star);" in progress
          and "_progressLeftColumn.Width = new GridLength(1 - fraction, GridUnitType.Star);" in progress, "the fill and the rest")
    check(", CheckProgressTrack);" in read("packaging", "windows", "bootstrapper", "test_layout.ps1"), "test_layout.ps1 reads the bar at each step")


@section
def track_has_a_range():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S1: the step track was a plain Border, which UI Automation doesn't show at all. Its peer is
    a read-only progress bar: the finished steps of all of them."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    page = cs_member(cs, "private void ShowProgressPage(bool uninstall)")
    check("_progressTrack = new StepTrack {" in page and "AutomationProperties.SetName(_progressTrack, title);" in page,
          "the track is a StepTrack, named after the page")
    check("_progressTrack.SetSteps(index, _progressSteps.Count);" in cs_member(cs, "private void SetProgressIndex(int index)"),
          "each step reaches the track")
    at = cs.find("    private sealed class StepTrack : Border {\n")
    track = cs[at:cs.index("\n    }\n", at)] if at >= 0 else ""
    check("protected override AutomationPeer OnCreateAutomationPeer() {\n        return new StepTrackPeer(this);" in track, "the track has its own peer")
    check('''
      public void SetSteps(int finished, int count) {
        var before = Finished;
        Finished = finished;
        Count = count;
        // No peer yet: nothing has asked for one
        var peer = UIElementAutomationPeer.FromElement(this);
        if (peer != null && before != finished) {
          peer.RaisePropertyChangedEvent(RangeValuePatternIdentifiers.ValueProperty, (double)before, (double)finished);
        }
      }
''' in track, "the track keeps both numbers and announces a new value")
    check(page.count("SetProgressIndex(") == 1 and "\n      SetProgressIndex(0);\n" in page, "the page starts at the first step")
    at = cs.find("    private sealed class StepTrackPeer : FrameworkElementAutomationPeer, IRangeValueProvider {\n")
    peer = cs[at:cs.index("\n    }\n", at)] if at >= 0 else ""
    for part in ("return AutomationControlType.ProgressBar;", "patternInterface == PatternInterface.RangeValue ? this : base.GetPattern(patternInterface)",
                 "public double Value {\n        get { return Track.Finished; }", "public double Minimum {\n        get { return 0; }",
                 "public double Maximum {\n        get { return Track.Count; }", "public bool IsReadOnly {\n        get { return true; }"):
        check(peer.count(part) == 1, f"a read-only progress bar with the steps as its range: {part}")
    check("LiveSetting" not in cs, "no live region: the EXE names no target framework, so .NET may leave it off")


@section
def high_contrast_roles():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S2: setup kept its own colours under a contrast theme. Windows promises contrast for a pair
    only: WindowText or GrayText on Window, HighlightText on Highlight."""
    theme = read("packaging", "windows", "bootstrapper", "PyrovisionTheme.cs")
    check("public static Color Role(Color brand, Color system) {\n      return SystemParameters.HighContrast ? system : brand;\n    }" in theme,
          "Role gives Windows' colour under a contrast theme")
    system = {}
    for names, colour in (("Night Charcoal Panel PanelRaised PanelDim Sink Scrim GreenTint AmberTint RedTint", "Window"),
                          ("Edge EdgeMid EdgeHover EdgeSoft PeachEdge GreenEdge AmberEdge RedEdge", "WindowText"),
                          ("Text TextSoft TextMuted Green Amber Red Mint Lilac", "WindowText"),
                          ("Peach Bubblegum", "Highlight"), ("OnAccent", "HighlightText"), ("TextDisabled TextFaint", "GrayText")):
        system.update((name, colour) for name in names.split())
    # By what the brush is for, not by its brand colour: text in an accent, a red ground, a disabled edge
    other = {"VersionNewText": "WindowText", "LinkText": "WindowText", "PrimaryDisabledBorder": "GrayText",
             "TitleCloseHoverBackground": "Highlight", "DangerBackground": "Highlight", "DangerHoverBackground": "Highlight"}
    brushes = re.findall(r"public static readonly Brush (\w+) = (.*);", theme)
    check(len(brushes) >= 90 and set(other) <= {name for name, _ in brushes}, f"the role brushes are read: {len(brushes)}")
    for name, made in brushes:
        solid = re.fullmatch(r"Solid\(Role\((\w+), SystemColors\.(\w+)Color\)\)", made)
        if solid:
            wanted = other.get(name, system.get(solid.group(1)))
            check(solid.group(2) == wanted, f"{name} is {wanted} under a contrast theme, not {solid.group(2)}")
        else:
            check(made == "SystemParameters.HighContrast ? Solid(Role(Peach, SystemColors.HighlightColor)) : Gradient(Peach, Bubblegum)",
                  f"{name} has no colour for a contrast theme: {made}")


@section
def done_page_no_detail():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S5: the Done page showed raw log text. It belongs in the report."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    done = method_any(cs, "ShowDonePage")
    check(done.count("body.Children.Add(") > 3 and "MakeDetail(" not in done, "the Done page has no log line")
    check('warningDetail += "\\n" + result.UserDetail;' in done and "SaveInstallWarningSupportBundleAsync(warningDetail, result)" in done,
          "the report has it")
    check('"ShowDonePage", Result(3010, true, "Fixture log line")' in read("packaging", "windows", "bootstrapper", "test_layout.ps1"),
          "test_layout.ps1 gives the page one, so its picture shows that it isn't there")


@section
def no_restart_first_page():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """Nothing sets InstallDeferredForRestart since 0052, so its error page could not show."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    layout = read("packaging", "windows", "bootstrapper", "test_layout.ps1")
    for gone in ("InstallDeferredRebootRequiredExitCode", "Restart the PC, then run setup again.", "if (result.InstallDeferredForRestart)"):
        check(gone not in cs, f"the restart-first page is gone: {gone}")
    check("restart-first" not in layout and "run setup again" not in layout, "test_layout.ps1 lays out no such page")
    check(cs.count("public bool InstallDeferredForRestart { get; set; }") == 2, "the property stays: the result file has it")


@section
def report_failure_words():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """WIN-S6: the dialog showed the exception's own message, and with an empty one the setup said "Report saved"."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    # B-S4; docs/design/voice.md's limits
    said = re.findall(r'private const string ReportNotSaved = "([^"]*)";', cs)
    check(said == ["The report couldn't be saved. Choose another folder."], f"the approved words: {said}")
    for name in ("SaveInstallFailureSupportBundleAsync", "SaveInstallWarningSupportBundleAsync"):
        save = cs_member(cs, next((line.strip()[:-2] for line in cs.split("\n") if f" async Task {name}(" in line), "?"))
        check(re.search(r"""\n      var failed = false;
      var outputPath = saveDialog\.FileName;
      try \{
        await Task\.Run\(\(\) => Write\w+\(outputPath, \w+, installResult\)\);
      \} catch \(Exception\) \{
        failed = true;
      \}

      if \(failed\) \{
        await ShowOverlayInfoAsync\("Report not saved", ReportNotSaved\);
        return;
      \}

      if \(await ShowOverlayConfirmAsync\(
        "Report saved",""", save) is not None and save.count("failed") == 3, f"{name} says that it failed, whatever the exception's message is")


@section
def compile_lists_agree():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """Every script that compiles VibeshineInstaller.cs has its own list of references: one that misses
    an assembly fails only on Windows."""
    folder = ROOT / "packaging" / "windows" / "bootstrapper"
    lists = {p.name: p.read_text(encoding="utf-8-sig") for p in sorted([*folder.glob("*.ps1"), *folder.glob("tests/*.ps1")])}
    lists = {name: text for name, text in lists.items() if "PresentationFramework" in text}
    wanted = {"build_bootstrapper.ps1", "test_layout.ps1", "test_bootstrap_migration.ps1", "test_bootstrap_rollback.ps1", "test_driver_selections.ps1",
              "test_gamepad_certificate_consent.ps1", "test_install_success.ps1", "test_upgrade_classification.ps1"}
    check(wanted <= set(lists), f"the scripts that compile the setup: {sorted(wanted - set(lists))} no longer do")
    for name, text in lists.items():
        for assembly in ("System.Runtime.Serialization", "UIAutomationProvider", "UIAutomationTypes"):
            check(text.count(assembly) == text.count("PresentationFramework"), f"{name} compiles without {assembly}")


@section
def contrast_left_overs():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """B9-B12 review: what a disabled button says, the bar's edge and the border that Windows draws."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    theme = read("packaging", "windows", "bootstrapper", "PyrovisionTheme.cs")
    template = cs_member(cs, "private static ControlTemplate CreateButtonTemplate(double cornerRadius, Brush hoverBackground, bool primaryDisabledLook, bool fadeOnHover)")
    # On the button itself the trigger loses to the Foreground that MakeButton sets
    check('content.Name = "Label";' in template and "Setter(Control.ForegroundProperty" not in template
          and 'disabledTrigger.Setters.Add(new Setter(TextElement.ForegroundProperty, PyrovisionTheme.PrimaryDisabledText, "Label"));' in template,
          "a disabled primary button's label has the disabled colour")
    # Without the trigger in the template no disabled button changes at all
    check(template.endswith("\n      }\n      template.Triggers.Add(disabledTrigger);\n      return template;"), "the template has its disabled look")
    button = cs_member(cs, "private static Button MakeButton(string text, ButtonKind kind, RoutedEventHandler click)")
    # ButtonText is WindowText under a contrast theme, which has no promised contrast on Highlight
    check("""        case ButtonKind.Primary:
          button.Background = PyrovisionTheme.PrimaryGradient;
          button.Foreground = PyrovisionTheme.PrimaryText;
          button.BorderThickness = new Thickness(0);
          hover = null;
          disabledLook = true;
          break;
""" in button and button.count("button.Foreground = ") == 3, "a primary button's label is HighlightText on Highlight under a contrast theme")
    check('", CheckDisabledLabel);' in read("packaging", "windows", "bootstrapper", "test_layout.ps1"), "test_layout.ps1 reads the disabled Done button's colour")
    check("public static readonly bool ContrastTheme = SystemParameters.HighContrast;" in theme, "the theme is asked once")
    page = cs_member(cs, "private void ShowProgressPage(bool uninstall)")
    check("BorderBrush = PyrovisionTheme.PageCardBorder," in page and "BorderThickness = new Thickness(PyrovisionTheme.ContrastTheme ? 1 : 0)," in page,
          "the empty bar has an edge under a contrast theme")
    corners = cs_member(cs, "private static void ApplyWindowCorners(IntPtr handle)")
    check(re.search(r"if \(!PyrovisionTheme\.ContrastTheme\) \{\n[^}]*DWMWA_BORDER_COLOR[^}]*\}", corners) is not None and corners.count("DWMWA_BORDER_COLOR") == 1,
          "Windows draws the window's border in its own colour under a contrast theme")


@section
def report_writer():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """B9-B12 review: a failed write to the report was taken for an unreadable log, or could be swallowed."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    for kind in ("Failure", "Warning"):
        name = f"WriteInstall{kind}SupportReport"
        writer = cs_member(cs, f"private void {name}(string outputPath, string {kind.lower()}Detail, InstallerResult installResult)")
        check("SaveReportFile(outputPath, writer => {\n" in writer and writer.endswith("\n      });") and "WriteReportLog(writer, file);" in writer
              and "catch" not in writer and "new StreamWriter" not in writer and writer.count("return;") == 1
              and 'writer.WriteLine("No installer logs were found.");\n          return;' in writer, f"{name} throws when a write fails")
    check(cs_member(cs, "private static void SaveReportFile(string outputPath, Action<StreamWriter> write)").endswith("""
      var partPath = outputPath + "." + Guid.NewGuid().ToString("N") + ".part";
      FileStream part = null;
      try {
        part = new FileStream(partPath, FileMode.CreateNew, FileAccess.Write, FileShare.None);
      } catch (UnauthorizedAccessException) {
      } catch (PathTooLongException) {
      }
      if (part == null) {
        // The folder takes no second file, or its name gets too long: written in place
        using (var writer = new StreamWriter(outputPath, false)) {
          write(writer);
        }
        return;
      }
      try {
        using (var writer = new StreamWriter(part)) {
          write(writer);
        }
        // Not File.Replace: when that fails, the older report can already be gone
        if (!MoveFileEx(partPath, outputPath, MoveFileReplaceExisting)) {
          throw new Win32Exception(Marshal.GetLastWin32Error());
        }
      } catch {
        try {
          File.Delete(partPath);
        } catch {
        }
        throw;
      }"""), "a report replaces an older one only when it is whole, and a failed save leaves no part of it")
    check("private const int MoveFileReplaceExisting = 1;" in cs, "MOVEFILE_REPLACE_EXISTING")
    check(cs_member(cs, "private static void WriteReportLog(StreamWriter writer, string file)").endswith("""
      StreamReader reader = null;
      try {
        while (true) {
          string line;
          try {
            reader = reader ?? new StreamReader(new LogSnapshot(file));
            line = reader.ReadLine();
          } catch (Exception ex) {
            writer.WriteLine("[Could not read this log file: " + ex.Message + "]");
            break;
          }
          if (line == null) {
            break;
          }
          writer.WriteLine(line);
        }
      } finally {
        if (reader != null) {
          reader.Dispose();
        }
      }
      writer.WriteLine("===== END LOG: " + file + " =====");
      writer.WriteLine();"""), "only a failed read is noted in the report; a failed write ends the save")
    # File.ReadLines refuses a log that another process writes. The report then had none of its text
    check(""" : base(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete) {
        _end = Length;
      }

      public override int Read(byte[] array, int offset, int count) {
        return base.Read(array, offset, (int)Math.Min(count, Math.Max(0, _end - Position)));
      }
    }
""" in cs, "a log in use is read, and only as far as it went when opened")


@section
def colours_and_pages_pinned():
    # source-text: Windows-only WPF code, no Windows runner (D8)
    """B9-B12 review: broken versions of the theme, the note's row and the pages that passed every other check."""
    cs = read("packaging", "windows", "bootstrapper", "VibeshineInstaller.cs")
    theme = read("packaging", "windows", "bootstrapper", "PyrovisionTheme.cs")
    # The boards' colour of each brush, without a contrast theme
    brand = {
        "Night": "WindowBackground TitleBarBackground FooterBackground",
        "EdgeSoft": "TitleBarBorder FooterBorder",
        "Text": "TitleBarText MarkGlint TextPrimary InputText InputCaret ButtonText PrimaryHoverBorder DangerHoverBorder StatusNormal",
        "PanelRaised": "TitleButtonHoverBackground PrimaryDisabledBackground ButtonHoverBackground",
        "Red": "TitleCloseHoverBackground DangerGlyph DangerBackground DangerBorder DangerHoverBackground DangerOutlineText "
            "StatusError",
        "OnAccent": "TitleCloseHoverText ToggleMark PrimaryText DangerText",
        "Charcoal": "CardBackground PageBackground",
        "Edge": "CardBorder SectionBorder Divider WindowBorder TagBorder ReadOnlyFieldBorder ButtonBorder PrimaryDisabledBorder",
        "Panel": "SectionBackground DialogBackground ButtonBackground",
        "PanelDim": "InfoBackground PageCardBackground",
        "EdgeMid": "InfoBorder PageCardBorder StepNowTrack",
        "Scrim": "OverlayScrim",
        "EdgeHover": "DialogBorder ToggleBorder InputBorder",
        "TextMuted": "TitleBarCaption TextHint",
        "TextSoft": "TitleBarGlyph TagText IconStroke TextSecondary",
        "GreenEdge": "OpenSourceTagBorder SuccessBadgeBorder SuccessNoteBorder",
        "Mint": "OpenSourceTagText",
        "PeachEdge": "VersionNewBorder",
        "Peach": "VersionNewText MarkLens LinkText StepNowArc PrimaryBackground PrimaryHoverBackground ProgressFill",
        "Bubblegum": "MarkFlame FocusRing ToggleOnBackground PrimaryBorder",
        "GreenTint": "SuccessBadgeBackground SuccessNoteBackground StepDoneBackground",
        "Green": "SuccessGlyph StepDoneEdge StatusSuccess",
        "RedTint": "DangerBadgeBackground",
        "RedEdge": "DangerBadgeBorder",
        "AmberTint": "WarningNoteBackground",
        "AmberEdge": "WarningNoteBorder",
        "Amber": "WarningGlyph StatusWarning",
        "TextDisabled": "StepTodoEdge",
        "Sink": "ToggleBackground InputBackground ProgressTrack",
        "TextFaint": "PrimaryDisabledText",
        "Lilac": "StatusBusy",
    }
    made = re.findall(r"public static readonly Brush (\w+) = Solid\(Role\((\w+), SystemColors\.(\w+)Color\)\);", theme)
    check({name: colour for name, colour, _ in made} == {name: colour for colour, names in brand.items() for name in names.split()},
          "each brush keeps its own brand colour")
    check("private static Brush Solid(Color color) {\n      var brush = new SolidColorBrush(color);\n      brush.Freeze();\n      return brush;" in theme
          and "new LinearGradientBrush(start, end, " in theme, "a brush has the colour it is given")
    check(set(re.findall(r"\bBrushes\.(\w+)", cs)) == {"Transparent"} and re.search(r"new \w*Brush\(|\bColors\.|Color\.From|SystemColors\.", cs) is None
          and set(re.findall(r"PyrovisionTheme\.(\w+)", cs)) & set(re.findall(r"static readonly Color (\w+)", theme)) == {"Edge"},
          "the setup takes its colours from the theme's brushes only")
    # Text in a text colour, grounds in a ground colour
    system = {name: colour for name, _, colour in made}
    system.update(PrimaryGradient="Highlight", ProgressGradient="Highlight")
    for role, right in (("Foreground", {"WindowText", "GrayText", "HighlightText"}), ("Background", {"Window", "Highlight"})):
        used = [name for value in re.findall(rf"\b{role}(?: = |Property, )([^;,\n]*)", cs) for name in re.findall(r"PyrovisionTheme\.(\w+)", value)]
        # The countdown's Foreground is its filled part
        wrong = sorted(name for name in used if system.get(name) not in right and not (role == "Foreground" and name == "ProgressFill"))
        check(len(used) > 10 and not wrong, f"{role} with a brush for something else: {wrong}")

    check("      Grid.SetRow(_noteRow, 2);\n      root.Children.Add(_noteRow);\n" in cs, "the note's row is in the window")
    check("      note.Margin = new Thickness(30, 12, 30, 14);\n" in cs_member(cs, "private void ShowStreamNote(string name)"), "the note has the page's margins")
    check(method_any(cs, "ShowDonePage").count("UserDetail") == 2, "the Done page puts the detail in the report only")
    check("    public bool Succeeded {\n      get { return !InstallDeferredForRestart && (ExitCode == 0 || ExitCode == 3010); }\n" in cs, "0 and 3010 are a success, a deferred install isn't")
    check(cs.count("      var restart = result != null && result.ExitCode == 3010;\n") == 2, "both done pages ask for a restart after 3010")


if failures:
    print("\n".join(failures))
    sys.exit(1)
print("Windows installer policy: all checks passed")
