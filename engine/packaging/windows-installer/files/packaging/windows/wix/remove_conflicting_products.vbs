Const HKEY_CURRENT_USER = &H80000001
Const HKEY_LOCAL_MACHINE = &H80000002

Function RemoveConflictingProducts()
    On Error Resume Next

    Dim reg
    Set reg = GetObject("winmgmts:\\.\root\default:StdRegProv")

    If Err.Number <> 0 Then
        LogMessage "RemoveConflictingProducts: failed to initialize registry provider: " & Err.Description
        RemoveConflictingProducts = 3
        Exit Function
    End If

    Dim hives(1), roots(1)
    hives(0) = HKEY_LOCAL_MACHINE
    hives(1) = HKEY_CURRENT_USER
    roots(0) = "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"
    roots(1) = "SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"

    Dim hive, root, enumResult, subKeys, i
    Dim foundAny, ownCodes
    foundAny = False
    ownCodes = OwnProductCodes()

    For Each hive In hives
        For Each root In roots
            enumResult = reg.EnumKey(hive, root, subKeys)
            If enumResult = 0 And IsArray(subKeys) Then
                For i = 0 To UBound(subKeys)
                    Dim subKeyName, fullPath, displayName
                    subKeyName = CStr(subKeys(i))
                    fullPath = root & "\" & subKeyName
                    ' Pyrovision: our own products never block, whatever their display name.
                    If InStr(1, ownCodes, ";" & UCase(subKeyName) & ";", vbBinaryCompare) > 0 Then
                        displayName = ""
                    Else
                        displayName = ReadStringValue(reg, hive, fullPath, "DisplayName")
                    End If

                    If IsTargetProduct(displayName) Then
                        foundAny = True
                        LogMessage "RemoveConflictingProducts: blocking install because conflicting product remains installed: " & displayName & " (" & fullPath & ")"
                    End If
                Next
            End If
        Next
    Next

    If foundAny Then
        LogMessage "RemoveConflictingProducts: conflicting products must be removed by the bootstrapper or by the user before running the MSI."
        RemoveConflictingProducts = 3
    Else
        LogMessage "RemoveConflictingProducts: no conflicting products detected."
        RemoveConflictingProducts = 1
    End If
End Function

' Pyrovision: whether another Sunshine-family host is installed, for the launch conditions and
' the uninstall's driver conditions: PvOtherHostFound = 1 and its name in PvOtherStreamHost (the
' message), and PvHostCheckRan = 1 only when the scan completed without any registry error (so a
' failed check keeps every driver at an uninstall and refuses an install). Always returns success;
' RemoveConflictingProducts still blocks.
Function FindOtherStreamHost()
    On Error Resume Next
    FindOtherStreamHost = 1

    ' The ownership records first: if they can't be read, the check never counts as complete.
    Dim recordsOk
    recordsOk = ReadOwnershipRecords()

    Dim reg
    Set reg = GetObject("winmgmts:\\.\root\default:StdRegProv")
    If Err.Number <> 0 Then
        LogMessage "FindOtherStreamHost: failed to initialize registry provider: " & Err.Description
        Exit Function
    End If

    Dim hives(1), roots(1)
    hives(0) = HKEY_LOCAL_MACHINE
    hives(1) = HKEY_CURRENT_USER
    roots(0) = "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"
    roots(1) = "SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"

    Dim ownCodes
    ownCodes = OwnProductCodes()

    Dim hive, root, enumResult, subKeys, i, displayName, scanFailed
    scanFailed = False
    For Each hive In hives
        For Each root In roots
            Err.Clear
            enumResult = reg.EnumKey(hive, root, subKeys)
            If Err.Number <> 0 Then
                scanFailed = True
                LogMessage "FindOtherStreamHost: EnumKey failed: " & Err.Description
                Err.Clear
            ElseIf enumResult = 0 And IsArray(subKeys) Then
                For i = 0 To UBound(subKeys)
                    If InStr(1, ownCodes, ";" & UCase(CStr(subKeys(i))) & ";", vbBinaryCompare) > 0 Then
                        displayName = ""
                    Else
                        displayName = ReadDisplayNameChecked(reg, hive, root & "\" & CStr(subKeys(i)), scanFailed)
                    End If
                    If IsTargetProduct(displayName) Then
                        Session.Property("PvOtherStreamHost") = Trim(displayName)
                        Session.Property("PvOtherHostFound") = "1"
                        If recordsOk Then Session.Property("PvHostCheckRan") = "1"
                        LogMessage "FindOtherStreamHost: another streaming host is installed: " & Trim(displayName)
                        Exit Function
                    End If
                Next
            End If
        Next
    Next
    If scanFailed Or Not recordsOk Then
        LogMessage "FindOtherStreamHost: the check did not complete; drivers stay and installs are refused."
    Else
        Session.Property("PvHostCheckRan") = "1"
    End If
End Function

' Pyrovision: the driver ownership records (scripts\driver-ownership.ps1) and the r20+ marker,
' read here because private properties can't come from AppSearch. Every property starts at "0";
' it becomes "1" only when every value was read without an error (a missing key or value is "0").
' Returns False on any error, and then all of them stay "0".
Private Function ReadOwnershipRecords()
    On Error Resume Next
    ReadOwnershipRecords = False
    Dim props, names, i, reg, ctx, ok, values(7)
    props = Array("PvRecorded", "PvOwnsSunshineVdd", "PvOwnsSudoVda", "PvOwnsVhfGamepad", "PvOwnsSunshineVddCert", "PvOwnsSudoVdaCert", "PvExeClaim", "PvEarlierTracksOwnership")
    names = Array("Recorded", "SunshineVirtualDisplay", "SudoVDA", "VhfGamepad", "SunshineVirtualDisplayCert", "SudoVDACert", "ClaimPresent", "OwnershipTracking")
    For i = 0 To 7
        Session.Property(props(i)) = "0"
    Next
    If Not OpenRegistry64(reg, ctx) Then
        LogMessage "ReadOwnershipRecords: the 64-bit registry provider is unavailable; nothing is removed or claimed."
        Exit Function
    End If
    ok = True
    For i = 0 To 6
        values(i) = ReadString64(reg, ctx, "SOFTWARE\Pyrovision\Engine\Installer\Drivers", names(i), ok)
    Next
    values(7) = ReadString64(reg, ctx, "SOFTWARE\Pyrovision\Engine\Installer\DriverSelections", names(7), ok)
    If Not ok Then
        LogMessage "ReadOwnershipRecords: a record could not be read; nothing is removed or claimed."
        Exit Function
    End If
    For i = 0 To 7
        If values(i) = "1" Then Session.Property(props(i)) = "1"
    Next
    ReadOwnershipRecords = True
End Function

' Pyrovision: StdRegProv in the 64-bit registry view, whatever the script host's bitness.
Private Function OpenRegistry64(reg, ctx)
    On Error Resume Next
    OpenRegistry64 = False
    Dim locator, services
    Set ctx = CreateObject("WbemScripting.SWbemNamedValueSet")
    ctx.Add "__ProviderArchitecture", 64
    ctx.Add "__RequiredArchitecture", True
    Set locator = CreateObject("WbemScripting.SWbemLocator")
    Set services = locator.ConnectServer("", "root\default", "", "", , , , ctx)
    Set reg = services.Get("StdRegProv")
    If Err.Number <> 0 Then
        Err.Clear
        Exit Function
    End If
    OpenRegistry64 = True
End Function

' One HKLM string value in the 64-bit view. A missing key or value reads as ""; any other
' failure sets ok = False.
Private Function ReadString64(reg, ctx, path, name, ok)
    On Error Resume Next
    ReadString64 = ""
    Dim inParams, outParams, rc
    Err.Clear
    Set inParams = reg.Methods_("GetStringValue").InParameters.SpawnInstance_()
    inParams.hDefKey = HKEY_LOCAL_MACHINE
    inParams.sSubKeyName = path
    inParams.sValueName = name
    Set outParams = reg.ExecMethod_("GetStringValue", inParams, , ctx)
    If Err.Number <> 0 Then
        ok = False
        Err.Clear
        Exit Function
    End If
    rc = outParams.ReturnValue
    If rc = 0 Then
        If Not IsNull(outParams.sValue) Then ReadString64 = CStr(outParams.sValue)
    ElseIf rc <> 1 And rc <> 2 Then
        ok = False
    End If
End Function

' Pyrovision: a DisplayName read that sets failed = True on any WMI error (the caller fails closed).
Private Function ReadDisplayNameChecked(reg, hive, path, failed)
    On Error Resume Next
    Dim value
    value = ""
    Err.Clear
    reg.GetStringValue hive, path, "DisplayName", value
    If Err.Number <> 0 Then
        failed = True
        Err.Clear
        value = ""
    ElseIf IsNull(value) Or IsEmpty(value) Then
        value = ""
        reg.GetExpandedStringValue hive, path, "DisplayName", value
        If Err.Number <> 0 Then
            failed = True
            Err.Clear
            value = ""
        End If
    End If
    If IsNull(value) Or IsEmpty(value) Then value = ""
    ReadDisplayNameChecked = CStr(value)
End Function

' Pyrovision: ";"-separated, upper-case keys of our own Apps & Features entries: our custom
' entry, every product of our UpgradeCode, and the products WIX_UPGRADE_DETECTED is upgrading.
' Whatever their display name says, they are never another host.
Private Function OwnProductCodes()
    On Error Resume Next
    Dim codes, related, code, detected, part
    codes = ";PYROVISIONENGINE;"
    Set related = Session.Installer.RelatedProducts(Session.Property("UpgradeCode"))
    If Err.Number = 0 Then
        For Each code In related
            codes = codes & UCase(code) & ";"
        Next
    End If
    Err.Clear
    detected = Session.Property("WIX_UPGRADE_DETECTED")
    For Each part In Split(detected, ";")
        If Len(Trim(part)) > 0 Then codes = codes & UCase(Trim(part)) & ";"
    Next
    OwnProductCodes = codes
End Function

' Pyrovision: at an uninstall, log which drivers stay and why (the conditions are in
' patch_custom_actions.wxs: removed only when ours and no other host is installed).
Function LogDriverOwnership()
    On Error Resume Next
    LogDriverOwnership = 1
    Dim names, props, wanted, i, otherHost
    If Session.Property("PvHostCheckRan") <> "1" Then
        LogMessage "DriverOwnership: keeping every driver: the check for another streaming host did not run."
        Exit Function
    End If
    names = Array("Sunshine virtual display driver", "SudoVDA", "virtual gamepad driver package")
    props = Array("PvOwnsSunshineVdd", "PvOwnsSudoVda", "PvOwnsVhfGamepad")
    wanted = Array(Session.Property("REMOVEVIRTUALDISPLAYDRIVER"), Session.Property("REMOVEVIRTUALDISPLAYDRIVER"), Session.Property("REMOVEVIRTUALGAMEPADDRIVER"))
    otherHost = ""
    If Session.Property("PvOtherHostFound") = "1" Then otherHost = Session.Property("PvOtherStreamHost")
    For i = 0 To 2
        If wanted(i) <> "1" Then
            LogMessage "DriverOwnership: keeping the " & names(i) & ": not asked to remove it."
        ElseIf Session.Property(props(i)) <> "1" Then
            LogMessage "DriverOwnership: keeping the " & names(i) & ": Pyrovision Engine did not install it."
        ElseIf Len(otherHost) > 0 Then
            LogMessage "DriverOwnership: keeping the " & names(i) & ": " & otherHost & " is installed and may use it."
        Else
            LogMessage "DriverOwnership: removing the " & names(i) & " (installed by Pyrovision Engine)."
        End If
    Next
    If Session.Property("REMOVEVIRTUALGAMEPADDRIVER") <> "1" And Session.Property("PvOwnsVhfGamepad") = "1" And Len(otherHost) = 0 Then
        LogMessage "DriverOwnership: removing the virtual gamepad's device nodes only."
    End If
End Function

' Pyrovision: PvClaimPresent for driver-ownership.ps1's Record, always set here (so a command
' line can't set it). Claim the drivers already present only on the first upgrade of our own
' earlier install that predates the ownership records: no records yet (PvRecorded), and our
' product really installed (a product of our UpgradeCode other than this one) or the setup
' EXE's registry note that it removed it right before this install (PvExeClaim).
Function DecideDriverClaim()
    On Error Resume Next
    Session.Property("PvClaimPresent") = "0"
    DecideDriverClaim = 1
    ' Only after a complete host check, which includes reading the ownership records.
    If Session.Property("PvHostCheckRan") <> "1" Then
        LogMessage "DecideDriverClaim: the host check or the ownership records didn't complete -> 0"
        Exit Function
    End If
    Dim recorded, ownInstalled, earlierTracks, exeClaim
    recorded = (Session.Property("PvRecorded") = "1")
    earlierTracks = (Session.Property("PvEarlierTracksOwnership") = "1")
    exeClaim = (Session.Property("PvExeClaim") = "1")
    ownInstalled = OwnEarlierProductInstalled()
    Session.Property("PvClaimPresent") = ClaimDecision(recorded, ownInstalled, earlierTracks, exeClaim)
    LogMessage "DecideDriverClaim: recorded=" & recorded & " ownInstalled=" & ownInstalled & " earlierTracks=" & earlierTracks & " exeClaim=" & exeClaim & " -> " & Session.Property("PvClaimPresent")
End Function

' The decision, one expression (the policy test evaluates it over every input). An earlier
' install that tracks ownership itself (r20+, PvEarlierTracksOwnership) never leads to a claim;
' the setup EXE writes its note only for one that doesn't.
Private Function ClaimDecision(recorded, ownInstalled, earlierTracks, exeClaim)
    If (Not recorded) And ((ownInstalled And (Not earlierTracks)) Or exeClaim) Then
        ClaimDecision = "1"
    Else
        ClaimDecision = "0"
    End If
End Function

Private Function OwnEarlierProductInstalled()
    On Error Resume Next
    Dim related, code, this
    OwnEarlierProductInstalled = False
    this = UCase(Session.Property("ProductCode"))
    Set related = Session.Installer.RelatedProducts(Session.Property("UpgradeCode"))
    If Err.Number <> 0 Then Exit Function
    For Each code In related
        If UCase(code) <> this Then OwnEarlierProductInstalled = True
    Next
End Function

Private Function IsTargetProduct(displayName)
    Dim nameUpper
    nameUpper = UCase(Trim(displayName))
    ' Pyrovision: block (never remove) while another Sunshine-family host is installed;
    ' they share ports, drivers and the sunshine.exe process names.
    IsTargetProduct = (nameUpper = "SUNSHINE") _
        Or (nameUpper = "APOLLO") _
        Or (nameUpper = "VIBEPOLLO") _
        Or (Left(nameUpper, 9) = "VIBESHINE")
End Function

Private Function BuildMsiUninstallCommand(shell, productCode)
    Dim msiPath
    msiPath = shell.ExpandEnvironmentStrings("%WINDIR%\System32\msiexec.exe")
    BuildMsiUninstallCommand = Chr(34) & msiPath & Chr(34) _
        & " /x " & productCode _
        & " /qn /norestart REBOOT=ReallySuppress SUPPRESSMSGBOXES=1"
End Function

Private Function LooksLikeProductCode(value)
    Dim trimmed
    trimmed = Trim(value)
    LooksLikeProductCode = (Len(trimmed) = 38) _
        And (Left(trimmed, 1) = "{") _
        And (Right(trimmed, 1) = "}")
End Function

Private Function CommandHasQuietSwitch(commandLine)
    Dim upper
    upper = " " & UCase(commandLine) & " "
    CommandHasQuietSwitch = (InStr(upper, " /S ") > 0) _
        Or (InStr(upper, " /SILENT ") > 0) _
        Or (InStr(upper, " /VERYSILENT ") > 0) _
        Or (InStr(upper, " /QUIET ") > 0) _
        Or (InStr(upper, " /QN ") > 0)
End Function

Private Function CommandTargetsMsiexec(commandLine)
    Dim executable
    executable = LCase(GetExecutablePath(commandLine))
    If Right(executable, 12) = "\msiexec.exe" Then
        CommandTargetsMsiexec = True
        Exit Function
    End If
    If executable = "msiexec.exe" Or executable = "msiexec" Then
        CommandTargetsMsiexec = True
        Exit Function
    End If
    CommandTargetsMsiexec = False
End Function

Private Function GetExecutablePath(commandLine)
    Dim value, closingQuote, firstSpace
    value = Trim(commandLine)
    If Len(value) = 0 Then
        GetExecutablePath = ""
        Exit Function
    End If

    If Left(value, 1) = Chr(34) Then
        closingQuote = InStr(2, value, Chr(34))
        If closingQuote > 2 Then
            GetExecutablePath = Mid(value, 2, closingQuote - 2)
            Exit Function
        End If
    End If

    firstSpace = InStr(value, " ")
    If firstSpace <= 0 Then
        GetExecutablePath = value
    Else
        GetExecutablePath = Left(value, firstSpace - 1)
    End If
End Function

Private Function IsAcceptedExitCode(code)
    IsAcceptedExitCode = (code = 0) Or (code = 3010) Or (code = 1605)
End Function

Private Function ReadStringValue(reg, hive, path, valueName)
    On Error Resume Next
    Dim value, rc
    value = ""
    rc = reg.GetStringValue(hive, path, valueName, value)
    If rc <> 0 Or IsNull(value) Then
        value = ""
        rc = reg.GetExpandedStringValue(hive, path, valueName, value)
    End If
    If IsNull(value) Then
        value = ""
    End If
    ReadStringValue = CStr(value)
End Function

' The Session object has no Log method: a log line is an info record (INSTALLMESSAGE_INFO).
' Logging decides nothing: its failure is swallowed, and Err is left clear for the caller's checks.
Private Sub LogMessage(message)
    On Error Resume Next
    Dim record
    Set record = Session.Installer.CreateRecord(0)
    record.StringData(0) = message
    Session.Message &H04000000, record
    Err.Clear
End Sub

' Pyrovision (0.2.0): the check before an upgrade moves the engine's state
' (move-engine-state.ps1), while nothing is changed yet: before InstallInitialize, so before
' RemoveExistingProducts removes the earlier version. It only reads. PvMoveMode: "none" (nothing
' to move), "rename" (the same drive: one rename) or "copy" (another drive: copied, compared, then
' renamed into place), for the move. PvMoveRefusal: the message of PvMoveRefused, set only when
' the move can't succeed: a file in the old config\ is in use (open by any program), config\ is a
' link (or, for a copy, holds one), or the other drive lacks the room for the copy. Always returns
' success: a check that can't run refuses nothing (the move still fails safely on its own, and
' Windows Installer rolls the upgrade back).
Function CheckEngineStateMove()
    On Error Resume Next
    CheckEngineStateMove = 1
    Session.Property("PvMoveMode") = "none"
    Session.Property("PvMoveRefusal") = ""
    Dim fso, oldRoot, newRoot, oldConfig, newConfig, mode
    Set fso = CreateObject("Scripting.FileSystemObject")
    If Err.Number <> 0 Then
        LogMessage "CheckEngineStateMove: no FileSystemObject; the move checks by itself"
        Exit Function
    End If
    oldRoot = FolderPath(Session.Property("PVOLDENGINEROOT"))
    newRoot = FolderPath(Session.Property("INSTALL_ROOT"))
    If oldRoot = "" Or newRoot = "" Then
        LogMessage "CheckEngineStateMove: no earlier engine folder: nothing to move"
        Exit Function
    End If
    If StrComp(oldRoot, newRoot, vbTextCompare) = 0 Then
        LogMessage "CheckEngineStateMove: the earlier engine used " & newRoot & ": nothing to move"
        Exit Function
    End If
    oldConfig = oldRoot & "\config"
    newConfig = newRoot & "\config"
    If Not fso.FolderExists(oldConfig) Then
        LogMessage "CheckEngineStateMove: " & oldConfig & " isn't there: nothing to move"
        Exit Function
    End If
    If fso.FileExists(newConfig & "\credentials\cacert.pem") Or fso.FileExists(newConfig & "\credentials\cakey.pem") Then
        LogMessage "CheckEngineStateMove: " & newConfig & " already holds an identity: nothing moves"
        Exit Function
    End If
    If StrComp(fso.GetDriveName(oldRoot), fso.GetDriveName(newRoot), vbTextCompare) = 0 Then
        mode = "rename"
    Else
        mode = "copy"
    End If
    Session.Property("PvMoveMode") = mode
    LogMessage "CheckEngineStateMove: " & oldConfig & " goes to " & newConfig & " (" & mode & ")"

    If mode = "copy" Then
        Dim size, free
        Err.Clear
        size = CDbl(fso.GetFolder(oldConfig).Size)
        free = CDbl(fso.GetDrive(fso.GetDriveName(newRoot)).FreeSpace)
        If Err.Number <> 0 Then
            LogMessage "CheckEngineStateMove: couldn't measure the room for the copy; the copy checks by itself"
        ElseIf free < size + 104857600 Then
            Session.Property("PvMoveRefusal") = "Pyrovision needs " & CStr(Int((size + 104857600) / 1048576)) & " MB free on " & fso.GetDriveName(newRoot) & " to copy its settings and pairings from " & oldConfig & ". Nothing was changed. Free some space, then run the setup again."
            LogMessage "CheckEngineStateMove: refused: " & CStr(free) & " bytes free, " & CStr(size) & " to copy"
            Exit Function
        End If
    End If

    Dim code
    code = FilesInUseCheck(oldConfig, mode)
    If code = 0 Then
        LogMessage "CheckEngineStateMove: no file in " & oldConfig & " is in use"
    ElseIf code = 11 Then
        Session.Property("PvMoveRefusal") = "Pyrovision can't move its settings and pairings: " & oldConfig & " is or holds a link (junction or symbolic link). Nothing was changed. Replace it with the folder itself, then run the setup again."
        LogMessage "CheckEngineStateMove: refused: a link in " & oldConfig
    ElseIf code = 10 Then
        If CInt(Session.Property("UILevel")) >= 5 And EngineServiceRunning() Then
            ' Full UI: the service isn't stopped yet (the quiet stop is for the other UI levels), and
            ' its own files are open; the upgrade stops it, and a move that still fails rolls back.
            LogMessage "CheckEngineStateMove: files in " & oldConfig & " are in use while the engine service runs; the move checks again"
        Else
            Session.Property("PvMoveRefusal") = "Pyrovision can't move its settings and pairings now: a program is using a file in " & oldConfig & ". Nothing was changed. Close Pyrovision and any program using that folder, then run the setup again."
            LogMessage "CheckEngineStateMove: refused: a file in " & oldConfig & " is in use"
        End If
    Else
        LogMessage "CheckEngineStateMove: couldn't check the files in " & oldConfig & " (" & CStr(code) & "); the move checks by itself"
    End If
End Function

' A folder property as a full path without its trailing backslash ("" when empty or relative).
Private Function FolderPath(value)
    Dim p
    p = Trim(CStr(value))
    If Right(p, 1) = "." Then p = Left(p, Len(p) - 1)
    Do While Len(p) > 3 And Right(p, 1) = "\"
        p = Left(p, Len(p) - 1)
    Loop
    If Len(p) < 3 Or (Mid(p, 2, 2) <> ":\" And Left(p, 2) <> "\\") Then p = ""
    FolderPath = p
End Function

' Opens every file under the folder for reading with no sharing (FileShare None), a few tries
' each, and closes it: a file another program has open fails with a sharing violation. Never
' enters a link. Only reads: nothing is written, renamed or deleted. The folder and mode go in
' the child's environment, so no path is ever parsed as code. 0: none in use; 10: a file in use;
' 11: config\ is or holds a link, at any depth, in either mode (move-engine-state.ps1 refuses
' it too, and also a file with more than one name); anything else: the check couldn't run.
Private Function FilesInUseCheck(folder, mode)
    On Error Resume Next
    FilesInUseCheck = -1
    Dim shell, env, ps, script
    Set shell = CreateObject("WScript.Shell")
    If Err.Number <> 0 Then Exit Function
    Set env = shell.Environment("Process")
    env("PV_MOVE_CHECK_DIR") = folder
    env("PV_MOVE_CHECK_MODE") = mode
    ps = Session.Property("System64Folder") & "WindowsPowerShell\v1.0\powershell.exe"
    script = "$ErrorActionPreference = 'Stop'; try { " & _
        "$top = Get-Item -LiteralPath $env:PV_MOVE_CHECK_DIR -Force; " & _
        "if ($top.Attributes -band 1024) { exit 11 }; " & _
        "$held = 0; $links = 0; " & _
        "$todo = New-Object System.Collections.Stack; $todo.Push($top); " & _
        "while ($todo.Count -gt 0) { $dir = $todo.Pop(); " & _
        "foreach ($c in @(Get-ChildItem -LiteralPath $dir.FullName -Force)) { " & _
        "if ($c.Attributes -band 1024) { $links++; continue }; " & _
        "if ($c.PSIsContainer) { $todo.Push($c); continue }; " & _
        "$free = $false; " & _
        "for ($i = 0; $i -lt 3 -and -not $free; $i++) { " & _
        "try { $s = [System.IO.File]::Open($c.FullName, 'Open', 'Read', 'None'); $s.Dispose(); $free = $true } " & _
        "catch { $e = $_.Exception; while ($e.InnerException) { $e = $e.InnerException }; " & _
        "$w = $e.HResult -band 65535; if ($w -ne 32 -and $w -ne 33) { $free = $true } else { Start-Sleep -Milliseconds 300 } } }; " & _
        "if (-not $free) { $held++ } } }; " & _
        "if ($held -gt 0) { exit 10 }; if ($links -gt 0) { exit 11 }; exit 0 " & _
        "} catch { exit 2 }"
    FilesInUseCheck = shell.Run("""" & ps & """ -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command """ & script & """", 0, True)
    If Err.Number <> 0 Then FilesInUseCheck = -1
    env.Remove "PV_MOVE_CHECK_DIR"
    env.Remove "PV_MOVE_CHECK_MODE"
End Function

' Our engine service (PyrovisionEngine) not stopped, read through WMI.
Private Function EngineServiceRunning()
    On Error Resume Next
    EngineServiceRunning = False
    Dim wmi, services, service
    Set wmi = GetObject("winmgmts:\\.\root\cimv2")
    If Err.Number <> 0 Then Exit Function
    Set services = wmi.ExecQuery("SELECT State FROM Win32_Service WHERE Name = 'PyrovisionEngine'")
    For Each service In services
        If service.State <> "Stopped" Then EngineServiceRunning = True
    Next
End Function
