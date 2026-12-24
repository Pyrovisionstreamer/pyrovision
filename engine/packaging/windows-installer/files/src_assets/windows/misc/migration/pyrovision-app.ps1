<#
Pyrovision: the app's part of the one install (what the separate Host's NSIS hooks did before
0.2.0). Run by the MSI as SYSTEM (deferred, best effort).

  -Action Install    After the files are in place: the separate Pyrovision Host of 0.1.x is
                     uninstalled (its own uninstaller, /S /UPDATE, run in place: its Start menu
                     and Apps entries and rules go, its users' settings and Start at login stay),
                     and Start at login that started it starts pyrovision.exe instead: the logon
                     task and every signed-in user's Run value. Also what
                     the separate Host leaves once its program is gone is removed: its
                     all-users shortcuts and the firewall rules for its program (Windows
                     makes block rules when its prompt goes unanswered), its NSIS keys.
  -Action Uninstall  A full uninstall (not an upgrade) with REMOVESTARTATLOGIN=1: the logon task
                     and this app's Run value of every account: a signed-in one's in its loaded
                     settings, another's in its settings file loaded for a moment under a name of
                     ours (reg.exe; skipped, and said, when Windows has it open).
  -Action RemoveUserData
                     The app's own files by the uninstall's choices (each value with a trailing
                     "."): -Settings (FACTORYRESET) host.json, the app list's icons and the setup's
                     remembered choices; -Logs (REMOVELOGS) the app's and the helpers' logs, crash
                     reports, the setup's caches and earlier logs in Temp (never -CurrentLog, this
                     uninstall's own); -AppData (REMOVEAPPDATA) the rest: sessions, display
                     snapshots, the update check's copy, the WebView's folders. Run impersonated,
                     as the user (never SYSTEM: a link they made can only reach what they could
                     delete themselves), and only when that user is the one signed in at the
                     console, so an administrator who typed a password into the prompt never has
                     their own data removed instead. Links and junctions are never followed, at
                     any level.
#>
param(
    [ValidateSet('Install', 'Uninstall', 'RemoveUserData')]
    [string]$Action = 'Install',
    [Parameter(Mandatory = $true)]
    [string]$InstallRoot,
    [string]$Settings = '0.',
    [string]$Logs = '0.',
    [string]$AppData = '0.',
    [string]$UpgradeCode = '.',
    [string]$CurrentLog = '.'
)

$ErrorActionPreference = 'Continue'
$root = [System.IO.Path]::GetFullPath($InstallRoot.Trim().Trim('"')).TrimEnd('\')
$app = Join-Path $root 'pyrovision.exe'
$runKey = 'Software\Microsoft\Windows\CurrentVersion\Run'
$taskName = 'Pyrovision Host'
$legacyKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Pyrovision Host'

function Write-Step([string]$Message) { Write-Output "pyrovision-app: $Message" }

# The SIDs of users with a loaded hive (signed in), not the service accounts
function Get-SignedInSids {
    Get-ChildItem -LiteralPath 'Registry::HKEY_USERS' -ErrorAction SilentlyContinue |
        Where-Object { $_.PSChildName -match '^S-1-5-21-[\d-]+$' } |
        ForEach-Object { $_.PSChildName }
}

# The program a Run value or a task action starts, without quotes and arguments
function Get-Program([string]$CommandLine) {
    $v = $CommandLine.Trim()
    if ($v.StartsWith('"')) { return $v.Substring(1).Split('"')[0] }
    return $v.Split(' ')[0]
}

# Ours: the separate Host of 0.1.x anywhere (per machine or per user), or this app
function Test-OurProgram([string]$Program) {
    $name = [System.IO.Path]::GetFileName($Program)
    return ($name -ieq 'pyrovision-host.exe') -or ($Program -ieq $app)
}

if ($Action -eq 'Install') {
    # 1. The separate Host of 0.1.x, per machine: its own uninstaller, in place, kept data
    $location = (Get-ItemProperty -LiteralPath $legacyKey -ErrorAction SilentlyContinue).InstallLocation
    $programFiles = [Environment]::GetFolderPath('ProgramFiles').TrimEnd('\')
    if ($location) {
        $dir = $location.Trim().Trim('"').TrimEnd('\')
    }
    # The separate Host's programs: the default folder, and the one its Apps entry named
    $oldHostExes = @((Join-Path $programFiles 'Pyrovision Host\pyrovision-host.exe'))
    if ($location -and [System.IO.Path]::GetFullPath($dir).StartsWith($programFiles + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
        $oldHostExes += [System.IO.Path]::GetFullPath((Join-Path $dir 'pyrovision-host.exe'))
    }
    # Any sign of it (installed now, or its key or a shortcut left by an earlier upgrade): only then
    # are the firewall's rules read (slow on a PC with many)
    $hadOldHost = [bool]$location -or (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Pyrovision\Pyrovision Host') -or
        @(@([Environment]::GetFolderPath('CommonPrograms'), [Environment]::GetFolderPath('CommonDesktopDirectory')) |
            Where-Object { $_ -and (Test-Path -LiteralPath (Join-Path $_ 'Pyrovision Host.lnk')) }).Count -gt 0
    # Only from under Program Files (only administrators can write there): never run, as
    # SYSTEM, an uninstaller from a folder a user could have changed
    if ($location -and -not ([System.IO.Path]::GetFullPath($dir).StartsWith($programFiles + '\', [System.StringComparison]::OrdinalIgnoreCase))) {
        Write-Step "the separate Pyrovision Host in $dir stays: not under $programFiles"
        $location = $null
    }
    if ($location) {
        $uninstaller = Join-Path $dir 'uninstall.exe'
        $uninstallString = (Get-ItemProperty -LiteralPath $legacyKey).UninstallString
        if ((Test-Path -LiteralPath $uninstaller -PathType Leaf) -and ($uninstallString.Trim() -ieq ('"' + $uninstaller + '"'))) {
            Get-Process -Name 'pyrovision-host' -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -and ([System.IO.Path]::GetDirectoryName($_.Path) -ieq $dir) } |
                Stop-Process -Force -ErrorAction SilentlyContinue
            # /UPDATE: the hooks keep Start at login and the users' data; _?= runs it in place
            $p = Start-Process -FilePath $uninstaller -ArgumentList @('/S', '/UPDATE', "_?=$dir") -Wait -PassThru
            if ($p.ExitCode -eq 0 -and -not (Test-Path -LiteralPath (Join-Path $dir 'pyrovision-host.exe'))) {
                Remove-Item -LiteralPath $uninstaller -Force -ErrorAction SilentlyContinue
                Remove-Item -LiteralPath $dir -Force -ErrorAction SilentlyContinue
                Write-Step "removed the separate Pyrovision Host in $dir"
            } else {
                Write-Step "the separate Pyrovision Host in $dir stays: its uninstaller returned $($p.ExitCode)"
            }
        }
    }
    # 2. Start at login: the logon task (one per PC, whoever's) and each signed-in user's Run value
    $task = Get-ScheduledTask -TaskPath '\' -TaskName $taskName -ErrorAction SilentlyContinue
    if ($task) {
        $exe = ([string]$task.Actions[0].Execute).Trim('"')
        if ((Test-OurProgram $exe) -and $exe -ine $app) {
            Set-ScheduledTask -TaskPath '\' -TaskName $taskName `
                -Action (New-ScheduledTaskAction -Execute $app -Argument '--minimized') `
                -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)) | Out-Null
            Write-Step "the logon task starts $app"
        }
    }
    foreach ($sid in Get-SignedInSids) {
        $key = "Registry::HKEY_USERS\$sid\$runKey"
        $value = (Get-ItemProperty -LiteralPath $key -Name $taskName -ErrorAction SilentlyContinue).$taskName
        if ($value -and (Test-OurProgram (Get-Program $value)) -and (Get-Program $value) -ine $app) {
            Set-ItemProperty -LiteralPath $key -Name $taskName -Value ('"' + $app + '" --minimized')
            Write-Step "$sid's Start at login starts $app"
        }
    }
    # 3. What the separate Host leaves once its program is gone (VM 0021 #4, #5, #11): its NSIS
    #    uninstaller in update mode (/UPDATE) keeps its shortcuts; Windows made inbound block rules
    #    for its program when its firewall prompt went unanswered; its NSIS keys. Only entries that
    #    name exactly one of $oldHostExes, and only while that program isn't there.
    $goneExes = @($oldHostExes | Select-Object -Unique | Where-Object { -not (Test-Path -LiteralPath $_) })
    if ($hadOldHost -and $goneExes.Count -gt 0) {
        $shell = New-Object -ComObject WScript.Shell
        foreach ($folder in @([Environment]::GetFolderPath('CommonPrograms'), [Environment]::GetFolderPath('CommonDesktopDirectory'))) {
            if (-not $folder) { continue }
            $lnk = Join-Path $folder 'Pyrovision Host.lnk'
            $item = Get-Item -LiteralPath $lnk -Force -ErrorAction SilentlyContinue
            $parent = Get-Item -LiteralPath $folder -Force -ErrorAction SilentlyContinue
            # A plain file in a real folder (a link is never followed or removed)
            if (-not $item -or -not $parent -or $item.PSIsContainer -or
                ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
            $target = ''
            try { $target = [string]$shell.CreateShortcut($lnk).TargetPath } catch { }
            if ($target -and ($goneExes -icontains [Environment]::ExpandEnvironmentVariables($target))) {
                try {
                    [IO.File]::Delete($item.FullName)
                    Write-Step "removed the separate Host's shortcut $lnk"
                } catch {
                    Write-Step "the separate Host's shortcut $lnk stays: $($_.Exception.Message)"
                }
            }
        }
        # Rules of any name and action whose program is exactly the old Host's (the local store
        # only, never a group policy's)
        foreach ($filter in @(Get-NetFirewallApplicationFilter -PolicyStore PersistentStore -ErrorAction SilentlyContinue)) {
            $program = [string]$filter.Program
            if (-not $program -or $program -eq 'Any') { continue }
            if ($goneExes -icontains [Environment]::ExpandEnvironmentVariables($program)) {
                foreach ($rule in @($filter | Get-NetFirewallRule -ErrorAction SilentlyContinue)) {
                    try {
                        Remove-NetFirewallRule -Name $rule.Name -PolicyStore PersistentStore -ErrorAction Stop
                        Write-Step "removed the firewall rule '$($rule.DisplayName)' ($($rule.Direction) $($rule.Action)) for $program"
                    } catch {
                        Write-Step "the firewall rule '$($rule.DisplayName)' for $program stays: $($_.Exception.Message)"
                    }
                }
            }
        }
    }
    # Its NSIS keys (Software\Pyrovision\Pyrovision Host: its folder and installer language), once
    # it is no longer installed: per machine, and each signed-in account's twin
    if ($hadOldHost -and -not (Test-Path -LiteralPath $legacyKey) -and $goneExes.Count -eq @($oldHostExes | Select-Object -Unique).Count) {
        $nsisKeys = @('HKLM:\SOFTWARE\Pyrovision\Pyrovision Host')
        foreach ($sid in Get-SignedInSids) { $nsisKeys += "Registry::HKEY_USERS\$sid\Software\Pyrovision\Pyrovision Host" }
        foreach ($nsis in $nsisKeys) {
            $k = Get-Item -LiteralPath $nsis -ErrorAction SilentlyContinue
            if (-not $k) { continue }
            if ($k.SubKeyCount -gt 0) {
                Write-Step "$nsis stays: it has subkeys the separate Host didn't make"
                continue
            }
            Remove-Item -LiteralPath $nsis -Force -ErrorAction SilentlyContinue
            if (-not (Test-Path -LiteralPath $nsis)) { Write-Step "removed the separate Host's key $nsis" }
            $parentKey = Split-Path -Parent $nsis
            $p = Get-Item -LiteralPath $parentKey -ErrorAction SilentlyContinue
            if ($p -and $p.SubKeyCount -eq 0 -and $p.ValueCount -eq 0) { Remove-Item -LiteralPath $parentKey -Force -ErrorAction SilentlyContinue }
        }
    }
    # 4. Crash-recovery files in ProgramData\Sunshine stay where they are. The engine reads its own in
    #    ProgramData\Pyrovision since 0.2.0; the same names in ProgramData\Sunshine may be another
    #    host's (Sunshine, Apollo or Vibepollo installed beside us, which restores them at its own
    #    start), and nothing tells them from a 0.1.x engine's, so none is moved: only said. By handle
    #    (SafeFs, as factory-reset-appdata.ps1 does; track W2): the folder is opened from ProgramData
    #    without following a link and listed only when SYSTEM or Administrators own it.
    $programData = [Environment]::GetFolderPath('CommonApplicationData')
    $oldData = Join-Path $programData 'Sunshine'
    $recoveryNames = @('nvprefs_undo.json', 'nvcp_overrides.json', 'rtss_overrides.json',
                       'display_golden_restore.json', 'display_golden_restore_status.json',
                       'display_session_current.json', 'display_session_previous.json')
    # Precompiled, loaded by its full path in this (Program Files) folder: nothing is compiled here
    if (-not ('Pyrovision.SafeFs' -as [type])) {
        [void][System.Reflection.Assembly]::LoadFile((Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'))
    }
    $fromDir = $null
    try {
        $fromDir = [Pyrovision.SafeFs]::OpenBelow($programData, $oldData)
        if ($null -ne $fromDir) {
            foreach ($name in @([Pyrovision.SafeFs]::List($fromDir) | Where-Object { $recoveryNames -contains $_ })) {
                Write-Step "$(Join-Path $oldData $name) stays (it may be another host's)"
            }
        }
    } catch {
        Write-Step "the crash-recovery files in $oldData stay: $($_.Exception.Message)"
    } finally {
        if ($null -ne $fromDir) { $fromDir.Dispose() }
    }
    # ProgramData\Sunshine itself when empty, by handle: only a real folder SYSTEM or Administrators own
    $topDir = $null
    try {
        $topDir = [Pyrovision.SafeFs]::OpenFolder($programData)
        if ($null -ne $topDir) { [void][Pyrovision.SafeFs]::RemoveIfEmpty($topDir, 'Sunshine') }
    } catch {
    } finally {
        if ($null -ne $topDir) { $topDir.Dispose() }
    }
    exit 0
}

if ($Action -eq 'Uninstall') {
    $task = Get-ScheduledTask -TaskPath '\' -TaskName $taskName -ErrorAction SilentlyContinue
    if ($task -and (Test-OurProgram ([string]$task.Actions[0].Execute).Trim('"'))) {
        Unregister-ScheduledTask -TaskPath '\' -TaskName $taskName -Confirm:$false
        Write-Step 'removed the logon task'
    }
    $signedIn = @(Get-SignedInSids)
    foreach ($sid in $signedIn) {
        $key = "Registry::HKEY_USERS\$sid\$runKey"
        $value = (Get-ItemProperty -LiteralPath $key -Name $taskName -ErrorAction SilentlyContinue).$taskName
        if ($value -and (Test-OurProgram (Get-Program $value))) {
            Remove-ItemProperty -LiteralPath $key -Name $taskName
            Write-Step "removed $sid's Start at login"
        }
    }
    # Accounts not signed in: their settings file (NTUSER.DAT) loaded for a moment with reg.exe
    # (no handle of this script stays open on it), only our Run value removed, unloaded again.
    $reg = Join-Path ([Environment]::SystemDirectory) 'reg.exe'
    $profiles = Get-ChildItem -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' -ErrorAction SilentlyContinue |
        Where-Object { $_.PSChildName -match '^S-1-5-21-[\d-]+$' }
    foreach ($entryKey in $profiles) {
        $sid = $entryKey.PSChildName
        if ($signedIn -contains $sid) { continue }
        $folder = [Environment]::ExpandEnvironmentVariables([string](Get-ItemProperty -LiteralPath $entryKey.PSPath -ErrorAction SilentlyContinue).ProfileImagePath)
        if (-not $folder) { continue }
        $hive = Join-Path $folder 'NTUSER.DAT'
        if (-not (Test-Path -LiteralPath $hive -PathType Leaf)) { continue }
        $mount = "HKU\PyrovisionUninstall_$sid"
        & $reg load $mount $hive 2>&1 | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Step "${sid}'s Start at login not checked: Windows has its settings open"
            continue
        }
        try {
            $line = @(& $reg query "$mount\$runKey" /v $taskName 2>$null) |
                Where-Object { $_ -match ('^\s+' + [regex]::Escape($taskName) + '\s+REG_\w+\s+(.*)$') } | Select-Object -First 1
            if ($line -and ($line -match ('^\s+' + [regex]::Escape($taskName) + '\s+REG_\w+\s+(.*)$')) -and (Test-OurProgram (Get-Program $Matches[1]))) {
                & $reg delete "$mount\$runKey" /v $taskName /f 2>&1 | Out-Null
                Write-Step "removed ${sid}'s Start at login (not signed in)"
            }
        } finally {
            & $reg unload $mount 2>&1 | Out-Null
        }
    }
    exit 0
}

# Deletes `$Path` without ever following a link or junction: the path and every folder above it
# up to `$Base` must be real folders, and inside it a reparse point is removed as itself.
function Remove-WithoutLinks([string]$Base, [string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (-not $item) { return }
    $p = $item.FullName
    while ($p.Length -gt $Base.Length) {
        $i = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
        if ($i -and ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) -and $p -ne $item.FullName) { return }
        $p = Split-Path -Parent $p
    }
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        # The link itself, not its target
        if ($item.PSIsContainer) { [IO.Directory]::Delete($item.FullName) } else { [IO.File]::Delete($item.FullName) }
        return
    }
    if ($item.PSIsContainer) {
        foreach ($child in Get-ChildItem -LiteralPath $item.FullName -Force -ErrorAction SilentlyContinue) {
            Remove-WithoutLinks $Base $child.FullName
        }
    }
    Remove-Item -LiteralPath $item.FullName -Force -ErrorAction SilentlyContinue
}

function Test-NoLinkAbove([string]$Path) {
    $p = $Path
    while ($p) {
        $i = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
        if ($i -and ($i.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return $false }
        $parent = Split-Path -Parent $p
        if ($parent -eq $p) { break }
        $p = $parent
    }
    return $true
}

# RemoveUserData, as the user: their own app files (store.rs, host_apps.rs, hostlog.rs,
# session_log.rs, vdisplay.rs, host_vdisplay.rs, host_update_check.rs, report.rs, crash.rs), the
# display and capture helpers' files in the same folder, and the WebView's folders (Tauri: the
# identifier), by kind. The same names as the setup EXE's AppSettingsFiles, AppLogFiles and
# AppDataFiles, which the done screen checks. Folders go only when nothing else is left.
function Test-On([string]$Value) { return $Value.Trim().TrimEnd('.') -eq '1' }

$me = "$env:USERDOMAIN\$env:USERNAME"
$console = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue).UserName
if (-not $console -or $console -ine $me) {
    Write-Step "the app data stays: this runs as $me, and $console is signed in"
    exit 0
}
$roaming = Join-Path $env:APPDATA 'Pyrovision'
$local = Join-Path $env:LOCALAPPDATA 'Pyrovision'
$temp = [System.IO.Path]::GetTempPath().TrimEnd('\')
$files = @()
if (-not (Test-On $Settings) -and (Test-Path -LiteralPath (Join-Path $roaming 'host.json'))) {
    # Kept with the pairings and settings: said in the MSI's log too, for an uninstall without the
    # setup EXE's done screen (msiexec /x; VM 0020 F6)
    Write-Step "kept: the app's settings $(Join-Path $roaming 'host.json') (Remove my pairings and settings was off)"
}
if (Test-On $Settings) {
    $files += @(
        (Join-Path $roaming 'host.json'),
        (Join-Path $roaming 'host.json.tmp'),
        (Join-Path $roaming 'app-icons'),
        (Join-Path $roaming 'link-identity.key'),
        (Join-Path $roaming 'link-identity.key.tmp')
    )
}
if (Test-On $Logs) {
    $files += @(
        (Join-Path $local 'host.log'),
        (Join-Path $local 'host.log.1'),
        (Join-Path $local 'reports'),
        (Join-Path $local 'crash'),
        (Join-Path $roaming 'sunshine_display_helper*.log'),
        (Join-Path $roaming 'sunshine_display_helper*.log.*'),
        (Join-Path $roaming 'sunshine_wgc_helper*.log'),
        (Join-Path $roaming 'sunshine_wgc_helper*.log.*'),
        # The helpers log per session into logs\ (logging.cpp: <name>-<date>-<time>.log, rolled
        # over to <name>-<date>-<time>.log.N)
        (Join-Path $roaming 'logs\sunshine_display_helper*.log'),
        (Join-Path $roaming 'logs\sunshine_display_helper*.log.*'),
        (Join-Path $roaming 'logs\sunshine_wgc_helper*.log'),
        (Join-Path $roaming 'logs\sunshine_wgc_helper*.log.*'),
        (Join-Path $temp 'PyrovisionInstaller'),
        (Join-Path $temp 'PyrovisionEngineInstaller')
    )
}
if (Test-On $AppData) {
    $files += @(
        (Join-Path $local 'sessions.jsonl'),
        (Join-Path $local 'sessions.jsonl.*.tmp'),
        (Join-Path $local 'vdisplay.json'),
        (Join-Path $local 'vdisplay.json.tmp'),
        (Join-Path $local 'desktop-since.json'),
        (Join-Path $local 'update-manifest.json'),
        (Join-Path $local 'update-manifest.json.minisig'),
        (Join-Path $local '.update-manifest.json.tmp'),
        (Join-Path $local '.update-manifest.json.minisig.tmp'),
        (Join-Path $env:APPDATA 'app.pyrovision.host'),
        (Join-Path $env:LOCALAPPDATA 'app.pyrovision.host')
    )
    # The display helper's snapshots (when it ran as this user)
    foreach ($name in @('nvprefs_undo.json', 'nvcp_overrides.json', 'rtss_overrides.json', 'display_golden_restore.json',
                        'display_golden_restore_status.json', 'display_session_current.json', 'display_session_previous.json',
                        'vibeshine_state.json')) {
        $files += (Join-Path $roaming $name)
    }
}
$profileDir = $env:USERPROFILE
foreach ($f in $files) {
    # Wildcard entries are expanded; each match is checked like the others
    foreach ($match in @(Get-Item -Path $f -Force -ErrorAction SilentlyContinue)) {
        if (Test-NoLinkAbove (Split-Path -Parent $match.FullName)) {
            Remove-WithoutLinks $profileDir $match.FullName
        }
    }
}
if (Test-On $Logs) {
    # The helpers' logs folder, once their logs are gone and nothing else is in it
    $helperLogs = Join-Path $roaming 'logs'
    if ((Test-NoLinkAbove $roaming) -and (Test-Path -LiteralPath $helperLogs -PathType Container) -and
        -not ((Get-Item -LiteralPath $helperLogs -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        -not @(Get-ChildItem -LiteralPath $helperLogs -Force -ErrorAction SilentlyContinue).Count) {
        Remove-Item -LiteralPath $helperLogs -Force -ErrorAction SilentlyContinue
    }
}
if (Test-On $Logs) {
    # Earlier setup logs of ours in Temp (vibeshine_*.log is upstream's name too: only those that
    # mention Pyrovision), never this uninstall's own log; the setup's caches of releases 18-19
    # in upstream's shared Temp folder, only the entries whose MSI has our UpgradeCode.
    $current = $CurrentLog.Trim().TrimEnd('.')
    if (Test-NoLinkAbove $temp) {
        foreach ($log in @(Get-ChildItem -LiteralPath $temp -Filter 'vibeshine_*.log' -File -Force -ErrorAction SilentlyContinue)) {
            if ($current -and ($log.FullName -ieq [System.IO.Path]::GetFullPath($current))) { continue }
            if ($log.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
            if (Select-String -LiteralPath $log.FullName -Pattern 'Pyrovision' -SimpleMatch -Quiet -ErrorAction SilentlyContinue) {
                Remove-WithoutLinks $profileDir $log.FullName
            }
        }
        $ourCode = $UpgradeCode.Trim().TrimEnd('.')
        $shared = Join-Path $temp 'VibepolloInstaller'
        if ($ourCode -and (Test-Path -LiteralPath $shared -PathType Container)) {
            foreach ($entry in @(Get-ChildItem -LiteralPath $shared -Directory -Force -ErrorAction SilentlyContinue)) {
                $msi = Join-Path $entry.FullName 'Vibepollo.msi'
                if (-not (Test-Path -LiteralPath $msi -PathType Leaf)) { continue }
                try {
                    $installer = New-Object -ComObject WindowsInstaller.Installer
                    $database = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @($msi, 0))
                    $view = $database.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $database,
                        @("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'UpgradeCode'"))
                    $view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null) | Out-Null
                    $record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)
                    $code = if ($record) { [string]$record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, 1) } else { '' }
                } catch {
                    $code = ''
                }
                if ($code -ieq $ourCode) {
                    Remove-WithoutLinks $profileDir $entry.FullName
                }
            }
            Remove-Item -LiteralPath $shared -Force -ErrorAction SilentlyContinue  # only when empty
        }
    }
}
if (Test-On $Settings) {
    # The setup's remembered choices (an older setup's accepted app licence, the driver choices), then empty keys of ours
    foreach ($key in @('HKCU:\Software\Pyrovision\Setup', 'HKCU:\Software\Pyrovision\Engine\Installer\DriverSelections')) {
        Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue
    }
    foreach ($key in @('HKCU:\Software\Pyrovision\Engine\Installer', 'HKCU:\Software\Pyrovision\Engine', 'HKCU:\Software\Pyrovision')) {
        $item = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
        if ($item -and $item.SubKeyCount -eq 0 -and $item.ValueCount -eq 0) {
            Remove-Item -LiteralPath $key -Force -ErrorAction SilentlyContinue
        }
    }
}
foreach ($d in @($roaming, $local)) {
    Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue  # only when empty
}
Write-Step "removed the app's data of $me (settings $Settings logs $Logs other $AppData)"
exit 0
