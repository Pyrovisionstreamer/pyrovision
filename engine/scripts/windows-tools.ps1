#Requires -Version 5.1
# Installs the engine build's tools on a clean Windows machine (a windows-2025 runner), all at
# pinned versions and checked by SHA-256 before anything of them runs: MSYS2 with the packages of
# engine/packaging/windows/msys2-packages.txt, and the WiX Toolset. The machine's own MSYS2 and
# WiX, whose versions move, stay unused.
#   windows-tools.ps1 -Root C:\pv
# Then, for each command:
#   $env:MSYSTEM = 'UCRT64'; C:\pv\msys64\usr\bin\bash.exe -lc '<command>'
# -lc, with CHERE_INVOKING=1 to stay in the current folder. The commands need C:\pv\wix on PATH
# (/etc/profile.d/pyrovision.sh puts it there).
param(
    [Parameter(Mandatory = $true)]
    [string]$Root
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest crawls with its progress bar on

# When moving a version, move its SHA-256 too
$base = @{ Sha256 = '4f6dadfdb2c9be5fc1938e30b635cb72bb4344c35e8b6fd225bc3250fcab5897'
    Url = 'https://github.com/msys2/msys2-installer/releases/download/2026-11-20/msys2-base-x86_64-20261120.sfx.exe' }
$wix = @{ Sha256 = '6ac824e1642d6f7277d0ed7ea09411a508f6116ba6fae0aa5f2c7daa2ff43d31'
    Url = 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' }

if (Test-Path -LiteralPath $Root) { throw "$Root exists already" }
$downloads = Join-Path $Root 'downloads'
$packages = Join-Path $downloads 'packages'
New-Item -ItemType Directory -Path $packages | Out-Null

function Get-Pinned([string]$Url, [string]$Sha256, [string]$Folder) {
    $path = Join-Path $Folder ($Url -split '/')[-1]
    for ($try = 1; ; $try++) {
        try { Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $path; break }
        catch { if ($try -ge 4) { throw "$Url`: $_" }; Start-Sleep -Seconds (5 * $try) }
    }
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash
    if ($got -ne $Sha256) { Remove-Item -LiteralPath $path; throw "$Url has SHA-256 $got, expected $Sha256" }
    return $path
}

function Invoke-Bash([string]$Command) {
    & (Join-Path $Root 'msys64\usr\bin\bash.exe') -lc $Command
    if ($LASTEXITCODE -ne 0) { throw "bash -lc '$Command' ended with $LASTEXITCODE" }
}

$list = Join-Path $PSScriptRoot '..\packaging\windows\msys2-packages.txt'
$pins = @(Get-Content -LiteralPath $list | Where-Object { $_ -and -not $_.StartsWith('#') })
foreach ($pin in $pins) {
    if ($pin -cnotmatch '^([0-9a-f]{64}) ((?:msys/x86_64|mingw/ucrt64)/[A-Za-z0-9_+.~-]+\.pkg\.tar\.zst)$') { throw "a bad line in $list`: $pin" }
    Get-Pinned "https://repo.msys2.org/$($matches[2])" $matches[1] $packages | Out-Null
}
$sfx = Get-Pinned $base.Url $base.Sha256 $downloads
$wixZip = Get-Pinned $wix.Url $wix.Sha256 $downloads

$run = Start-Process -Wait -PassThru -FilePath $sfx -ArgumentList @('-y', "-o$Root\")
if ($run.ExitCode -ne 0) { throw "unpacking MSYS2 ended with $($run.ExitCode)" }
Expand-Archive -LiteralPath $wixZip -DestinationPath (Join-Path $Root 'wix')

$env:MSYSTEM = 'UCRT64'
Invoke-Bash 'true'   # the first start sets the installation up
# The files are checked above; no package database is fetched, so nothing else gets in
$env:PV_PACKAGES = $packages
Invoke-Bash 'pacman -U --noconfirm "$(cygpath -u "$PV_PACKAGES")"/*.pkg.tar.zst'
$env:PV_WIX = Join-Path $Root 'wix'
# PowerShell and csc.exe's folders; bash -l starts with a short PATH of its own
Invoke-Bash 'printf "export PATH=\"\$PATH:%s:%s\"\n" "$(cygpath -u "$PV_WIX")" "$(cygpath -u "$SYSTEMROOT")/System32/WindowsPowerShell/v1.0" > /etc/profile.d/pyrovision.sh'
Invoke-Bash 'pacman -Dk'
Invoke-Bash 'command -v gcc cmake cpack ninja git make nasm candle.exe light.exe dark.exe powershell.exe'
