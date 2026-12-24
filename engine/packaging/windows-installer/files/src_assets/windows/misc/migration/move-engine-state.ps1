<#
Pyrovision: moves the engine's state to the one install's folder without ever making a new
identity.

The engine keeps its state in <its folder>\config: the GameStream certificate and uniqueid every
paired device trusts (credentials\, sunshine_state.json, vibeshine_state.json), the pairings and
the settings. Before 0.2.0 that was C:\Program Files\Pyrovision\Engine\config (or a custom
folder); since 0.2.0 the engine is pyrovision-engine.exe in C:\Program Files\Pyrovision and reads
config\engine.conf. A start on an empty folder makes a new identity and every device has to pair
again, so the folder moves whole:

- The MSI runs this as SYSTEM right after InstallFiles, once the earlier product is removed
  (RemoveExistingProducts runs right after InstallInitialize), before any driver step and before
  the service starts (deferred, Return="check"). PvCheckEngineStateMove (an immediate check before
  InstallInitialize, remove_conflicting_products.vbs) has already refused an upgrade whose old
  config\ holds a file in use, so a doomed move fails before anything is changed.
- A link anywhere in <old>\config (junction, symbolic link, mount point, any reparse point, or a
  file with more than one name) refuses the move in either mode, before anything changes; the
  check before InstallInitialize refuses it too. An r24 in a custom folder may sit where users can
  write, so the folder is looked at again by handle (pyrovision-safe-fs.dll) once it is ours.
- Same drive: one rename of <old>\config to <new>\config, never a copy, on the handle that was
  checked (SafeFs.MoveFolder: opened once without following it, looked at for links, that handle
  renamed into the install folder's handle). The record config.move-transaction is readable by
  SYSTEM and Administrators only. Another drive (an r24 in a custom folder there; -Mode copy from the check, or the rename
  says ERROR_NOT_SAME_DEVICE): <new>\config.incoming gets config\'s protected list and
  credentials\'s closed list first, the files are copied into it through handles (any link
  refuses the copy), every file is read back and compared (SHA-256) with the bytes read from its
  source, copied=1 is recorded, and config.incoming is renamed to config. The source stays as it
  was until the commit. If either fails, the install fails with the reason and Windows Installer
  rolls the whole upgrade back.
- What this run did is written to <new>\config.move-transaction (outside config\), its first line
  this transaction's id (ProductCode.Date.Time); a record of another transaction is never acted
  on. -Action Rollback decides from the disk, not from a flag: a rename (mode=rename) with
  <old>\config missing and <new>\config there is renamed back (our processes in the install
  folder stopped first, a few tries); a copy (mode=copy) is rolled back as a copy: never renamed,
  only config.incoming and the copy deleted, and the copy only while the source is there. Both
  there after a rename: both are kept, never one picked, and that is a failure. A rollback that
  can't finish says so (ERROR lines, exit code 1) and keeps the record, never silently.
  -Action Commit (the commit action) deletes the copy's source (by handle, never through a link,
  and only when SYSTEM or Administrators own all of it), the earlier engine's folder when empty,
  and the record.
- Which folder holds the identity: a new config with a certificate wins and the old one is left
  alone (logged, never merged). A new one without a certificate is set aside as
  config.no-certificate.<time> and the old one moves in. Neither: nothing moves (a fresh start).
- The config file: engine.conf is written next to sunshine.conf (a copy with paths under the old
  folder, with \ \\ or / separators, pointed at the new one); sunshine.conf stays, unused, so a
  rollback has nothing to undo in it but deleting engine.conf. Same folder or no earlier engine:
  only that copy.
- A rename keeps the folder's own list, which an earlier version left inheriting from its parent:
  the protected list of config\ and credentials\ is applied again after the move, and any other
  explicit entry is removed (credentials\: SYSTEM and Administrators only), Administrators own
  config\ and everything in it, and every other entry inherits. All of it through handles
  (SafeFs.SecureConfig, no icacls): credentials\ is closed first, each entry is checked (no link,
  one name) on the handle its owner and list are set on, and a folder's list is set before it is
  listed, so nothing planted meanwhile is followed or changed.
- pyrovision-safe-fs.dll (precompiled, installed beside this script) is loaded by its full path,
  and only where it is needed: the rollback of a rename never loads it.

The way back to r24: stop the service, uninstall 0.2.0 keeping settings, rename
C:\Program Files\Pyrovision\config to C:\Program Files\Pyrovision\Engine\config, install r24.
r24 reads sunshine.conf, which is the file as it was at the upgrade: settings changed since the
upgrade (they are in engine.conf) are lost on the way back.

Usage (the MSI passes the folders; the old one comes from the earlier install's Apps entry, the
mode from the check; each with a trailing '.', as an empty argument doesn't reach the script):
  move-engine-state.ps1 -Action Move|Rollback|Commit -OldRoot <folder> -NewRoot <folder> -Transaction <id> [-Mode rename|copy|none]
#>
param(
    [ValidateSet('Move', 'Rollback', 'Commit')]
    [string]$Action = 'Move',
    [AllowEmptyString()]
    [string]$OldRoot = '',
    [Parameter(Mandatory = $true)]
    [string]$NewRoot,
    [string]$Transaction = '',
    [AllowEmptyString()]
    [string]$Mode = ''
)

$ErrorActionPreference = 'Stop'

function Write-Step([string]$Message) {
    Write-Output "move-engine-state: $Message"
}

function Write-Failure([string]$Message) {
    Write-Output "move-engine-state: ERROR: $Message"
}

function Get-FullFolder([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    $p = $Path.Trim().Trim('"')
    if (-not [System.IO.Path]::IsPathRooted($p)) { return '' }
    return [System.IO.Path]::GetFullPath($p).TrimEnd('\', '/')
}

# The files whose presence makes a folder an identity: the engine's certificate and key.
function Test-HasIdentity([string]$ConfigDir) {
    if (-not $ConfigDir) { return $false }
    foreach ($name in @('credentials\cacert.pem', 'credentials\cakey.pem')) {
        if (Test-Path -LiteralPath (Join-Path $ConfigDir $name) -PathType Leaf) { return $true }
    }
    return $false
}

function Test-IsLink($Item) {
    return (($Item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)
}

# Precompiled, loaded by its full path in this (Program Files) folder, only where needed: the
# rollback of a rename never loads it
function Use-SafeFs {
    if (-not ('Pyrovision.SafeFs' -as [type])) {
        [void][System.Reflection.Assembly]::LoadFile((Join-Path $PSScriptRoot 'pyrovision-safe-fs.dll'))
    }
}

# The first link (junction, symbolic link, mount point, any reparse point, a file with more than
# one name) at or below a folder, read by handle without ever entering one; '' when there is none.
function Find-Link([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if (Test-IsLink $item) { return $item.FullName }
    Use-SafeFs
    $found = [Pyrovision.SafeFs]::FindLink($Path)
    if ($found) { return $found }
    return ''
}

# Deletes a folder tree by handle and never through a link: the folder is opened from its parent
# without following it, the whole tree is looked at first, and any link, or any entry SYSTEM or
# Administrators don't own, refuses the removal (nothing deleted); each entry is looked at again
# through its own handle right before it goes.
function Remove-TreeWithoutLinks([string]$Path) {
    Use-SafeFs
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    $parent = [Pyrovision.SafeFs]::OpenFolder((Split-Path -Parent $full))
    if ($null -eq $parent) { return }
    try {
        $result = [Pyrovision.SafeFs]::RemoveIn($parent, (Split-Path -Leaf $full),
            ([Pyrovision.SafeFs]::RefuseLinks -bor [Pyrovision.SafeFs]::AdminOwnedOnly))
        if ($result -and $result.StartsWith('kept')) { throw "$full is $result" }
    } finally {
        $parent.Dispose()
    }
}

# Copies a folder tree through handles, never through a link: any link fails the copy, nothing is
# overwritten, and every copied file is read back and compared (SHA-256) with the bytes read from
# its source. A copied file takes the list of the folder it lands in.
function Copy-TreeWithoutLinks([string]$From, [string]$To) {
    Use-SafeFs
    return [Pyrovision.SafeFs]::CopyTree($From, $To)
}

# The copy has exactly the files copied, no other.
function Assert-SameTree([string]$To, [int]$Copied) {
    $copyFiles = @(Get-ChildItem -LiteralPath $To -Force -Recurse -File)
    if ($copyFiles.Count -ne $Copied) {
        throw "the copy has $($copyFiles.Count) files, $Copied were copied"
    }
}

# The protected access list of config\ (consolidation plan section 5), SIDs so it works in every
# language: SYSTEM and Administrators full control, Users read (the app reads the engine's log and
# its key file, which the engine itself limits further); credentials\: SYSTEM and Administrators
# only, set first; every other entry inherits; Administrators own all of it. By handle
# (SafeFs.SecureConfig): the tree is looked at first and a link or a file with more than one name
# refuses it before anything changes, then each entry is checked again on the handle its owner and
# list are set on. No icacls: it would act on whatever a path names by then.
function Protect-ConfigFolder([string]$ConfigDir) {
    Use-SafeFs
    [Pyrovision.SafeFs]::SecureConfig($ConfigDir)
}

# config\ once it is ours: no link at any depth, protected and owned (the same walk refuses a link
# planted since the look before the move).
function Protect-MovedConfig([string]$ConfigDir) {
    $link = Find-Link $ConfigDir
    if ($link) { throw "$link is a link" }
    Protect-ConfigFolder $ConfigDir
}

# engine.conf from sunshine.conf, paths under the old folder pointed at the new one (raw,
# JSON-escaped and with forward slashes), the old default log name following the config's.
# sunshine.conf is left as it was.
function Write-EngineConf([string]$ConfigDir, [string]$From, [string]$To) {
    $oldConf = Join-Path $ConfigDir 'sunshine.conf'
    $newConf = Join-Path $ConfigDir 'engine.conf'
    if (-not (Test-Path -LiteralPath $oldConf -PathType Leaf) -or (Test-Path -LiteralPath $newConf)) { return $false }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $text = [System.IO.File]::ReadAllText($oldConf, $utf8)
    if ($From -and $To -and $From -ine $To) {
        $pairs = @(
            @($From, $To),
            @($From.Replace('\', '\\'), $To.Replace('\', '\\')),
            @($From.Replace('\', '/'), $To.Replace('\', '/'))
        )
        foreach ($pair in $pairs) {
            $text = [System.Text.RegularExpressions.Regex]::Replace(
                $text,
                [System.Text.RegularExpressions.Regex]::Escape($pair[0]) + '(?=[\\"/\r\n]|$)',
                $pair[1].Replace('$', '$$'),
                [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
        }
    }
    $text = [System.Text.RegularExpressions.Regex]::Replace($text,
        '(?im)^(\s*log_path\s*=\s*)' + [System.Text.RegularExpressions.Regex]::Escape((Join-Path $ConfigDir 'sunshine.log')) + '\s*$',
        '${1}' + (Join-Path $ConfigDir 'engine.log').Replace('$', '$$'))
    [System.IO.File]::WriteAllText($newConf, $text, $utf8)
    return $true
}

$new = Get-FullFolder $NewRoot
$old = Get-FullFolder $OldRoot
if (-not $new) { throw "no install folder" }
$newConfig = Join-Path $new 'config'
$incoming = Join-Path $new 'config.incoming'
$transaction = Join-Path $new 'config.move-transaction'
$requestedMode = $Mode.Trim().TrimEnd('.').ToLowerInvariant()

function Add-Step([string]$Line) {
    Add-Content -LiteralPath $transaction -Value $Line -Encoding UTF8
}

# The record, made empty and readable by SYSTEM and Administrators only (protected): nobody else
# can watch it to time a swap of a folder on the way
function New-Record {
    $security = New-Object System.Security.AccessControl.FileSecurity
    $security.SetAccessRuleProtection($true, $false)
    foreach ($sid in @('S-1-5-18', 'S-1-5-32-544')) {
        $who = New-Object System.Security.Principal.SecurityIdentifier($sid)
        $security.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($who, 'FullControl', 'Allow')))
    }
    $security.SetOwner((New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')))
    $stream = [System.IO.File]::Create($transaction, 4096, [System.IO.FileOptions]::None, $security)
    $stream.Dispose()
}

function Test-OwnRecord {
    if (-not (Test-Path -LiteralPath $transaction -PathType Leaf)) { return $false }
    $first = (Get-Content -LiteralPath $transaction -TotalCount 1)
    return $Transaction -and ($first -ceq "txn=$Transaction")
}

# The record's steps; a later line of the same name wins (mode=copy after mode=rename).
function Read-Record {
    $steps = @{}
    foreach ($line in Get-Content -LiteralPath $transaction) {
        $k, $v = $line -split '=', 2
        if ($k) { $steps[$k.Trim()] = $v }
    }
    return $steps
}

# Our programs running from the install folder or its tools\ folder (never another host's): the
# service wrapper first, or it starts the engine again.
function Stop-OurProcesses {
    if ($new.Length -le 3) { return }
    $dirs = @($new, (Join-Path $new 'tools'))
    foreach ($name in @('pyrovision-service', 'pyrovision-engine', 'pyrovision')) {
        foreach ($process in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
            $path = $null
            try { $path = $process.Path } catch { $path = $null }
            if ($path -and ($dirs -icontains [System.IO.Path]::GetDirectoryName($path))) {
                Write-Step "stopping $path (process $($process.Id))"
                Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
            }
        }
    }
}

function Move-FolderWithRetry([string]$From, [string]$To) {
    for ($attempt = 1; ; $attempt++) {
        try {
            [System.IO.Directory]::Move($From, $To)
            return
        } catch {
            if ($attempt -ge 5) { throw }
            Write-Step "try $attempt to move $From back failed ($($_.Exception.Message)); trying again"
            Stop-OurProcesses
            Start-Sleep -Seconds 2
        }
    }
}

function Get-Win32Code($ErrorRecord) {
    $e = $ErrorRecord.Exception
    while ($e.InnerException) { $e = $e.InnerException }
    return ($e.HResult -band 0xFFFF)
}

if ($Action -eq 'Commit') {
    if (-not (Test-OwnRecord)) { exit 0 }
    $steps = Read-Record
    $from = Get-FullFolder $steps['from']
    if ($from -and -not [string]::Equals($from, $new, [System.StringComparison]::OrdinalIgnoreCase)) {
        $source = Join-Path $from 'config'
        # The copy's source, once the copy is in use: only when the copy holds the identity the source held
        if ($steps['copied'] -and (Test-Path -LiteralPath $source -PathType Container)) {
            $stranger = $null
            try { Use-SafeFs; $stranger = [Pyrovision.SafeFs]::FindStranger($source) } catch { $stranger = $_.Exception.Message }
            if ((Test-HasIdentity $source) -and -not (Test-HasIdentity $newConfig)) {
                Write-Failure "$newConfig has no identity while $source has: $source is kept"
            } elseif ($stranger) {
                # Never a tree someone else owns (an r24 in a custom folder users can write to)
                Write-Failure "$source is kept: $stranger"
            } else {
                try {
                    Remove-TreeWithoutLinks $source
                    Write-Step "removed $source (copied to $newConfig)"
                } catch {
                    Write-Failure "$source is kept: $($_.Exception.Message)"
                }
            }
        }
        # The earlier engine's folder, now empty (its product is removed); only when empty, never a link
        try {
            $folder = Get-Item -LiteralPath $from -Force -ErrorAction SilentlyContinue
            if ($folder -and $folder.PSIsContainer -and -not (Test-IsLink $folder) -and
                -not (Get-ChildItem -LiteralPath $from -Force)) {
                [System.IO.Directory]::Delete($from, $false)
                Write-Step "removed the empty folder $from"
            }
        } catch {
            Write-Step "$from is kept: $($_.Exception.Message)"
        }
    }
    Remove-Item -LiteralPath $transaction -Force -ErrorAction SilentlyContinue
    exit 0
}

if ($Action -eq 'Rollback') {
    if (-not (Test-OwnRecord)) { Write-Step 'nothing of this transaction to roll back'; exit 0 }
    $steps = Read-Record
    $failures = @()
    if ($steps['confcopy'] -and (Test-Path -LiteralPath (Join-Path $newConfig 'engine.conf'))) {
        try { Remove-Item -LiteralPath (Join-Path $newConfig 'engine.conf') -Force } catch { $failures += "engine.conf: $($_.Exception.Message)" }
    }
    $from = Get-FullFolder $steps['from']
    if ($from) {
        $back = Join-Path $from 'config'
        if ($steps['incoming'] -and (Test-Path -LiteralPath $incoming)) {
            try { Remove-TreeWithoutLinks $incoming; Write-Step "removed $incoming" } catch { $failures += "$incoming is left: $($_.Exception.Message)" }
        }
        # From the disk: where the folder is now decides, not what the record says was done
        $oldThere = Test-Path -LiteralPath $back -PathType Container
        $newThere = Test-Path -LiteralPath $newConfig -PathType Container
        if ($steps['mode'] -eq 'copy') {
            # A copy is rolled back as a copy, never renamed: the source was never touched, so
            # only the copy goes (copied=1 is recorded before it is renamed into place), and only
            # while the source is there
            if (-not $oldThere) {
                $failures += "$back is missing after a copy, so $newConfig is kept: move it to $back by hand"
            } elseif ($newThere -and $steps['copied']) {
                try { Remove-TreeWithoutLinks $newConfig; Write-Step "removed the copy $newConfig; $back is in use again" }
                catch { $failures += "the copy $newConfig is left: $($_.Exception.Message)" }
            } elseif ($newThere) {
                $failures += "both $back and $newConfig are there, and no copy was recorded; both are kept"
            }
        } elseif (-not $oldThere -and $newThere) {
            try {
                Stop-OurProcesses
                [void][System.IO.Directory]::CreateDirectory($from)
                Move-FolderWithRetry $newConfig $back
                Write-Step "$back is back"
            } catch {
                $failures += "couldn't move $newConfig back to ${back}: $($_.Exception.Message). Move it by hand before starting the earlier version"
            }
        } elseif ($oldThere -and $newThere) {
            # Never pick one: an identity in either may be the one the devices trust. A failure:
            # the record stays and the rollback says so
            $failures += "both $back and $newConfig are there (an identity in the new one: $(Test-HasIdentity $newConfig)); both are kept"
        } elseif (-not $oldThere) {
            $failures += "neither $back nor $newConfig is there"
        }
    }
    if ($steps['setaside'] -and -not (Test-Path -LiteralPath $newConfig)) {
        try {
            Rename-Item -LiteralPath (Join-Path $new $steps['setaside']) -NewName 'config'
            Write-Step "$newConfig is back"
        } catch {
            $failures += "couldn't rename $($steps['setaside']) back to config: $($_.Exception.Message)"
        }
    }
    if ($failures.Count -gt 0) {
        foreach ($f in $failures) { Write-Failure $f }
        Write-Failure "the rollback didn't finish; $transaction is kept"
        exit 1
    }
    Remove-Item -LiteralPath $transaction -Force
    exit 0
}

# Move. A record left by an earlier transaction (its commit didn't run) is stale: this one starts its own
Remove-Item -LiteralPath $transaction -Force -ErrorAction SilentlyContinue
if (-not $Transaction) { throw 'no transaction id' }
New-Record
Add-Step "txn=$Transaction"

$oldConfig = if ($old) { Join-Path $old 'config' } else { '' }
$sameFolder = $old -and [string]::Equals($old, $new, [System.StringComparison]::OrdinalIgnoreCase)
if (-not $old -or $sameFolder -or -not (Test-Path -LiteralPath $oldConfig -PathType Container)) {
    # Same folder, or no earlier engine: the config file's new name only
    if (Test-Path -LiteralPath $newConfig -PathType Container) {
        if (Write-EngineConf $newConfig '' '') {
            Add-Step 'confcopy=1'
            Write-Step "wrote engine.conf from sunshine.conf in $newConfig"
        }
        Protect-ConfigFolder $newConfig
    }
    exit 0
}

# A link anywhere in it refuses the move, in either mode, before anything changes
$link = ''
try { $link = Find-Link $oldConfig } catch { $link = "$oldConfig couldn't be looked at ($($_.Exception.Message))" }
if ($link) {
    throw "Pyrovision didn't move its settings and pairings: $link is a link (or $oldConfig holds one). Nothing was changed. Replace it with the folder itself, then run the setup again."
}

if (Test-Path -LiteralPath $newConfig -PathType Container) {
    if (Test-HasIdentity $newConfig) {
        Write-Step "$newConfig already holds an identity: it stays in use, and $oldConfig is left as it is"
        Protect-ConfigFolder $newConfig
        exit 0
    }
    if (-not (Test-HasIdentity $oldConfig)) {
        Write-Step "neither folder holds an identity: $newConfig stays"
        Protect-ConfigFolder $newConfig
        exit 0
    }
    $stamp = (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssZ')
    Add-Step "setaside=config.no-certificate.$stamp"
    Rename-Item -LiteralPath $newConfig -NewName "config.no-certificate.$stamp"
    Write-Step "set $newConfig aside (no certificate) as config.no-certificate.$stamp"
}

# Same drive: a rename, never a copy. Another drive: a copy, compared, then renamed into place.
$sameDrive = [string]::Equals([System.IO.Path]::GetPathRoot($old), [System.IO.Path]::GetPathRoot($new), [System.StringComparison]::OrdinalIgnoreCase)
$moveMode = if ($sameDrive) { 'rename' } else { 'copy' }
if ($requestedMode -and $requestedMode -ne $moveMode) {
    Write-Step "the check before the install said '$requestedMode', the folders' drives say '$moveMode': $moveMode"
}
Add-Step "from=$old"
Add-Step "mode=$moveMode"

if ($moveMode -eq 'rename') {
    try {
        # On the handle that was checked: opened once, looked at for links, then that handle renamed
        # into the install folder (by its handle), so a parent swapped for a junction after the
        # look never makes another folder the one moved
        Use-SafeFs
        [Pyrovision.SafeFs]::MoveFolder($oldConfig, $new, 'config')
        Write-Step "moved $oldConfig to $newConfig"
    } catch {
        if ((Get-Win32Code $_) -ne 17) {
            throw ("Pyrovision couldn't move its settings and pairings from $oldConfig to $newConfig, so nothing " +
                "was changed: $($_.Exception.Message) Close any program using that folder and run the setup again.")
        }
        # ERROR_NOT_SAME_DEVICE: another volume behind the same drive letter (a mount point)
        Write-Step "$oldConfig and $newConfig are on different volumes: copying instead"
        $moveMode = 'copy'
        Add-Step 'mode=copy'
    }
    if ($moveMode -eq 'rename') {
        # Ours now: looked at again by handle, protected and owned, looked at once more; a link
        # that slipped in since the look above fails the install, and the rollback renames it back
        try {
            Protect-MovedConfig $newConfig
        } catch {
            throw ("Pyrovision moved its settings and pairings to $newConfig but couldn't make that folder safe: " +
                "$($_.Exception.Message) The setup rolls the move back.")
        }
    }
}

if ($moveMode -eq 'copy') {
    try {
        if (Test-Path -LiteralPath $incoming) {
            # Left by an earlier run that failed: never in use, and only ours
            Remove-TreeWithoutLinks $incoming
        }
        Add-Step 'incoming=1'
        $link = Find-Link $oldConfig
        if ($link) { throw "$link is a link, which isn't copied" }
        [void][System.IO.Directory]::CreateDirectory($incoming)
        if (Test-Path -LiteralPath (Join-Path $oldConfig 'credentials') -PathType Container) {
            [void][System.IO.Directory]::CreateDirectory((Join-Path $incoming 'credentials'))
        }
        # The lists first, so no copied file is ever readable by more than the final list allows
        Protect-ConfigFolder $incoming
        $copied = Copy-TreeWithoutLinks $oldConfig $incoming
        Assert-SameTree $incoming $copied
        # Recorded before the rename into place: the rollback then deletes the copy, never the source
        Add-Step 'copied=1'
        [System.IO.Directory]::Move($incoming, $newConfig)
    } catch {
        throw ("Pyrovision couldn't copy its settings and pairings from $oldConfig to $newConfig, so nothing " +
            "was changed: $($_.Exception.Message) Close any program using that folder and run the setup again.")
    }
    Write-Step "copied $oldConfig to $newConfig (SHA-256 of every file compared); $oldConfig goes at the commit"
}

Protect-ConfigFolder $newConfig
if (Write-EngineConf $newConfig $old $new) {
    Add-Step 'confcopy=1'
    Write-Step 'wrote engine.conf from sunshine.conf'
}
exit 0
