<#
Pyrovision: the engine's side of an uninstall's choices (owner decision 2026-11-08: nothing stays
on the PC without the user seeing and choosing it). Run by the MSI as SYSTEM (deferred, best
effort, before RemoveFiles) at every full uninstall; what goes is what these say (1 = remove).
With all of them 0, only the empty folders at the end go (ProgramData\Pyrovision and its caches):

  -Settings (FACTORYRESET)  pairings, credentials and settings in config\ (and directly in the
                            install folder, where older versions kept them)
  -Logs (REMOVELOGS)        the engine's logs; the service's log and the CA bundle in
                            ProgramData\Pyrovision\Engine (and in the system Temp folder, where
                            earlier builds wrote them; their CA bundle there only while no
                            other host is installed: Sunshine writes the same name); the
                            display and capture helpers' logs in SYSTEM's profile; the setup's MSI
                            caches in ProgramData (ours whole; in upstream Vibepollo's shared
                            folder only the entries whose MSI has our UpgradeCode)
  -AppData (REMOVEAPPDATA)  the engine's runtime files in config\, the crash-recovery files in
                            ProgramData\Pyrovision and SYSTEM's profile, and the display restore
                            task when it starts our program

Only known names, never whatever a folder holds: a file someone else put there stays (the
uninstaller's done screen lists it). Everything goes by handle (pyrovision-safe-fs.dll, built from
packaging/windows/safe-fs/PyrovisionSafeFs.cs and installed beside this script): each folder
is opened from the one above it without following a link, never entered unless SYSTEM or
Administrators own it, and each entry is checked and deleted through its own handle, so a folder
swapped for a junction after a check is never followed. A link is removed as itself. In the
system Temp folder, where any user can create files, folders and junctions, only a plain file
(no folder, no link, one name) owned by SYSTEM or Administrators is deleted.
Each value arrives with a trailing "." (so an empty one is never a missing argument).
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$InstallRoot,
    [string]$Settings = '0.',
    [string]$Logs = '0.',
    [string]$AppData = '0.',
    [string]$OtherHostFound = '1.',
    [string]$HostCheckRan = '0.',
    [string]$UpgradeCode = '.'
)

$ErrorActionPreference = 'Stop'

function Test-On([string]$Value) { return $Value.Trim().TrimEnd('.') -eq '1' }

function Write-Step([string]$Message) { Write-Output "factory-reset-appdata: $Message" }

function Test-SafeInstallRoot {
    param([Parameter(Mandatory = $true)][string]$Path)

    if ([string]::IsNullOrWhiteSpace($Path) -or -not (Test-Path -LiteralPath $Path -PathType Container)) {
        return $false
    }

    $fullPath = [System.IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $pathRoot = [System.IO.Path]::GetPathRoot($fullPath).TrimEnd('\', '/')
    if ([string]::Equals($fullPath, $pathRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $false
    }

    foreach ($sentinel in @(
        (Join-Path -Path $fullPath -ChildPath 'pyrovision-engine.exe'),
        (Join-Path -Path $fullPath -ChildPath 'sunshine.exe'),
        (Join-Path -Path $fullPath -ChildPath 'uninstall.exe'),
        (Join-Path -Path (Join-Path -Path $fullPath -ChildPath 'scripts') -ChildPath 'factory-reset-appdata.ps1')
    )) {
        if (Test-Path -LiteralPath $sentinel -PathType Leaf) {
            return $true
        }
    }

    return $false
}

# Precompiled, loaded by its full path in this (Program Files) folder: nothing is compiled here
if (-not ('Pyrovision.SafeFs' -as [type])) {
    [void][System.Reflection.Assembly]::LoadFile((Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'))
}

# The known names in $Folder ("*" matches within the folder), by handle: $Folder is opened from
# $Top part by part (never a link, every part below $Top owned by SYSTEM or Administrators), and
# each name is removed through its own handle by SafeFs.RemoveIn's $Rules.
function Remove-Known([string]$Top, [string]$Folder, [string[]]$Names, [int]$Rules = 0) {
    $dir = $null
    try {
        $dir = [Pyrovision.SafeFs]::OpenBelow($Top, $Folder)
    } catch {
        Write-Step "$Folder stays: $($_.Exception.Message)"
        return
    }
    if ($null -eq $dir) { return }
    try {
        foreach ($name in $Names) {
            $found = if ($name.Contains('*')) {
                @([Pyrovision.SafeFs]::List($dir) | Where-Object { $_ -like $name })
            } else {
                @($name)
            }
            foreach ($match in $found) {
                $path = Join-Path $Folder $match
                try {
                    $result = [Pyrovision.SafeFs]::RemoveIn($dir, $match, $Rules)
                    if ($null -ne $result) { Write-Step "${path}: $result" }
                } catch {
                    Write-Step "couldn't remove ${path}: $($_.Exception.Message)"
                }
            }
        }
    } finally {
        $dir.Dispose()
    }
}

# $Folder (below $Top) when empty, not a link and owned by SYSTEM or Administrators.
function Remove-DirectoryIfEmpty([string]$Top, [string]$Folder) {
    $parent = $null
    try {
        $parent = [Pyrovision.SafeFs]::OpenBelow($Top, (Split-Path -Parent $Folder))
        if ($null -ne $parent) { [void][Pyrovision.SafeFs]::RemoveIfEmpty($parent, (Split-Path -Leaf $Folder)) }
    } catch {
    } finally {
        if ($null -ne $parent) { $parent.Dispose() }
    }
}

# The UpgradeCode of an MSI package, read-only; empty when it can't be read. Every COM object is
# released before it returns, so the file isn't held open and its cache entry can be deleted.
function Get-MsiUpgradeCode([string]$Path) {
    $installer = $null
    $database = $null
    $view = $null
    $record = $null
    try {
        $installer = New-Object -ComObject WindowsInstaller.Installer
        $database = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @($Path, 0))
        $view = $database.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $database,
            @("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'UpgradeCode'"))
        $view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null) | Out-Null
        $record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)
        if ($null -eq $record) { return '' }
        return [string]$record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, 1)
    } catch {
        return ''
    } finally {
        if ($null -ne $view) { try { $view.GetType().InvokeMember('Close', 'InvokeMethod', $null, $view, $null) | Out-Null } catch { } }
        foreach ($com in @($record, $view, $database, $installer)) {
            if ($null -ne $com) { try { [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($com) } catch { } }
        }
        [System.GC]::Collect()
        [System.GC]::WaitForPendingFinalizers()
    }
}

$root = [System.IO.Path]::GetFullPath($InstallRoot.Trim().Trim('"')).TrimEnd('\')
if (-not (Test-SafeInstallRoot -Path $root)) {
    Write-Warning "Refusing to remove app data for unsafe install root: $root"
    exit 0
}

$config = Join-Path -Path $root -ChildPath 'config'
$programData = [Environment]::GetFolderPath('CommonApplicationData')
$ourData = Join-Path $programData 'Pyrovision'
$systemTemp = Join-Path $env:SystemRoot 'Temp'
# SYSTEM's own profile (the display and capture helpers write there when the service starts them)
$isSystem = [Security.Principal.WindowsIdentity]::GetCurrent().IsSystem
# By path, not the ApplicationData folder: in the MSI's deferred SYSTEM action that is the
# installing user's Roaming, whose Pyrovision folder (the user's own) the by-handle delete refused,
# so every uninstall logged a failure and kept its log (VM 0020 F4). The same folder as the setup
# EXE's System64Path("config", "systemprofile", "AppData", "Roaming").
$systemProfile = Join-Path $env:SystemRoot 'System32\config\systemprofile\AppData\Roaming'
$systemRoaming = Join-Path $systemProfile 'Pyrovision'
$ourCode = $UpgradeCode.Trim().TrimEnd('.')

# The same names as the setup EXE (EngineSettingsNames, EngineLogNames, EngineRuntimeNames,
# CrashRecoveryNames in VibeshineInstaller.cs), which the done screen checks after the uninstall.
$settingsNames = @('apps.json', 'engine.conf', 'sunshine.conf', 'sunshine_state.json', 'sunshine_state.json.bak',
                   'vibeshine_state.json', 'vibeshine_state.json.bak', 'credentials', 'covers')
$logNames = @('logs', 'engine.log', 'engine.log.backup', 'sunshine.log', 'sunshine.log.backup', 'sunshine_playnite.log',
              'vibepollo.log', 'vibepollo.log.old')
$runtimeNames = @('virtual_display_cache.json', 'nvprefs_undo.json', 'session_history', 'pyrovision-control.json',
                  'pyrovision_display_restore_owed', 'pyrovision_desk_sink', 'steam_audio_visibility_recovery.txt')
$recoveryNames = @('nvprefs_undo.json', 'nvcp_overrides.json', 'rtss_overrides.json', 'display_golden_restore.json',
                   'display_golden_restore_status.json', 'display_session_current.json', 'display_session_previous.json',
                   'vibeshine_state.json')
# The helpers' logs, and their rollovers (logging.cpp: <label>.log.N)
$helperLogNames = @('sunshine_display_helper*.log', 'sunshine_display_helper*.log.*', 'sunshine_wgc_helper*.log',
                    'sunshine_wgc_helper*.log.*')

if (Test-On $Settings) {
    Remove-Known $root $config $settingsNames
    Remove-Known $root $root $settingsNames
}

if (Test-On $Logs) {
    Remove-Known $root $config $logNames
    Remove-Known $root $root $logNames
    # The service's log and the CA bundle (ProgramData\Pyrovision\Engine, SYSTEM and Administrators only)
    Remove-Known $programData (Join-Path $ourData 'Engine') @('pyrovision-engine.log', 'ca-bundle.pem')
    # Where earlier builds wrote them. Any user can plant files, folders and junctions here: plain
    # files SYSTEM or Administrators own only
    Remove-Known $systemTemp $systemTemp @('pyrovision-engine.log') ([Pyrovision.SafeFs]::PlainFilesOnly)
    if ((Test-On $HostCheckRan) -and $OtherHostFound.Trim().TrimEnd('.') -eq '0') {
        Remove-Known $systemTemp $systemTemp @('sunshine-ca-bundle.pem') ([Pyrovision.SafeFs]::PlainFilesOnly)
    }
    if ($isSystem) {
        Remove-Known $systemProfile $systemRoaming $helperLogNames
        # The helpers log per session into logs\ (logging.cpp: <name>-<date>-<time>.log)
        Remove-Known $systemProfile (Join-Path $systemRoaming 'logs') $helperLogNames
        Remove-DirectoryIfEmpty $systemProfile (Join-Path $systemRoaming 'logs')
    }
    # ProgramData lets users create folders: ours are entered only when SYSTEM or Administrators own
    # them, and a cache goes only when they own all of it and nothing in it is a link (VM 0021 I4)
    $cacheRules = [Pyrovision.SafeFs]::AdminOwnedOnly -bor [Pyrovision.SafeFs]::RefuseLinks
    Remove-Known $programData $ourData @('InstallerCache') $cacheRules
    Remove-Known $programData (Join-Path $ourData 'Engine') @('InstallerCache') $cacheRules
    Remove-DirectoryIfEmpty $programData (Join-Path $ourData 'Engine')
    # Releases 18-19 used upstream Vibepollo's cache folder, which a user's Vibepollo shares
    $shared = Join-Path $programData 'Vibepollo\InstallerCache'
    $cache = $null
    if ($ourCode) {
        try {
            $cache = [Pyrovision.SafeFs]::OpenBelow($programData, $shared)
        } catch {
            Write-Step "$shared stays: $($_.Exception.Message)"
        }
    }
    if ($null -ne $cache) {
        try {
            foreach ($name in @([Pyrovision.SafeFs]::List($cache))) {
                $entry = $null
                try {
                    $entry = [Pyrovision.SafeFs]::OpenBelow($programData, (Join-Path $shared $name))
                } catch {
                    continue  # a link, a file, or a folder SYSTEM or Administrators don't own
                }
                if ($null -eq $entry) { continue }
                $ours = $false
                try {
                    foreach ($msiName in @('Vibepollo.msi', 'Pyrovision.msi')) {
                        # Only an MSI SYSTEM or Administrators own (a user can plant one with our
                        # UpgradeCode), checked by handle and held open, read-shared only, while it
                        # is read, so it can't be swapped in between
                        $held = [Pyrovision.SafeFs]::OpenAdminOwnedFile($entry, $msiName)
                        if ($null -eq $held) { continue }
                        try {
                            if ((Get-MsiUpgradeCode (Join-Path (Join-Path $shared $name) $msiName)) -ieq $ourCode) { $ours = $true }
                        } finally {
                            $held.Dispose()
                        }
                    }
                } finally {
                    $entry.Dispose()
                }
                if ($ours) {
                    try {
                        $result = [Pyrovision.SafeFs]::RemoveIn($cache, $name, $cacheRules)
                        Write-Step "this product's installer cache $(Join-Path $shared $name): $result"
                    } catch {
                        Write-Step "couldn't remove $(Join-Path $shared $name): $($_.Exception.Message)"
                    }
                }
            }
        } finally {
            $cache.Dispose()
        }
        Remove-DirectoryIfEmpty $programData $shared
        Remove-DirectoryIfEmpty $programData (Split-Path -Parent $shared)
    }
}

if (Test-On $AppData) {
    Remove-Known $root $config $runtimeNames
    Remove-Known $root $root $runtimeNames
    Remove-Known $programData $ourData $recoveryNames
    if ($isSystem) {
        Remove-Known $systemProfile $systemRoaming $recoveryNames
    }
    # The display helper's restore task: upstream's name, so only when it starts our program
    $task = Get-ScheduledTask -TaskPath '\' -TaskName 'VibepolloDisplayRestore' -ErrorAction SilentlyContinue
    if ($task) {
        $exe = ([string]$task.Actions[0].Execute).Trim().Trim('"')
        $full = if ($exe) { [System.IO.Path]::GetFullPath($exe) } else { '' }
        if ($full -and $full.StartsWith($root + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
            try {
                Unregister-ScheduledTask -TaskPath '\' -TaskName 'VibepolloDisplayRestore' -Confirm:$false
                Write-Step 'removed the display restore task'
            } catch {
                Write-Step "couldn't remove the display restore task: $($_.Exception.Message)"
            }
        }
    }
}

Remove-DirectoryIfEmpty $root $config
if ($isSystem) {
    Remove-DirectoryIfEmpty $systemProfile $systemRoaming
}
# ProgramData\Pyrovision and its caches when empty, by handle (never through a link, only real
# folders SYSTEM or Administrators own): the MSI's rd no longer names them (review of the r39
# fixes, H1: rd as SYSTEM followed a junction in an earlier part of the path)
Remove-DirectoryIfEmpty $programData (Join-Path $ourData 'InstallerCache')
Remove-DirectoryIfEmpty $programData (Join-Path $ourData 'Engine\InstallerCache')
Remove-DirectoryIfEmpty $programData (Join-Path $ourData 'Engine')
Remove-DirectoryIfEmpty $programData $ourData
exit 0
