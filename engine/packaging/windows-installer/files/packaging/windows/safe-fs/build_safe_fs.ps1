#Requires -Version 5.1
# Pyrovision: compiles PyrovisionSafeFs.cs into pyrovision-safe-fs.dll with the .NET Framework 4.8
# compiler (C# 5), at build time (cmake target pyrovision_safe_fs). The MSI installs the DLL beside
# the scripts that load it by full path (factory-reset-appdata.ps1, move-engine-state.ps1), so
# nothing is compiled on the user's PC.
param(
    [Parameter(Mandatory = $true)][string]$Source,
    [Parameter(Mandatory = $true)][string]$Output
)
$ErrorActionPreference = 'Stop'
# csc reads a source path with forward slashes (as cmake passes it) as a name in the current folder
$Source = [System.IO.Path]::GetFullPath($Source)
$Output = [System.IO.Path]::GetFullPath($Output)
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc -PathType Leaf)) { throw "No .NET Framework 4 compiler at $csc" }
$dir = Split-Path -Parent $Output
if ($dir) { [void][System.IO.Directory]::CreateDirectory($dir) }
& $csc /nologo /target:library /optimize+ /warnaserror+ "/out:$Output" $Source
if ($LASTEXITCODE -ne 0) { throw "csc failed ($LASTEXITCODE) on $Source" }
Write-Host "[safe-fs] built $Output"
