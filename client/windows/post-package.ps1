# SPDX-License-Identifier: GPL-3.0-only
# post-package.ps1 - Pyrovision's packaging step for the Windows Moonlight client (ARM64 and x64).
# Runs after Nonary/moonlight-qt's scripts\build-arch.bat. Takes its deploy folder, adds the GPL
# files and the third-party notices, turns portable mode ON, checks the build, and writes a new portable zip plus its SHA-256.
#
# Reconstructed 2026-11-11 from a Windows test VM's build report of 2026-11-04 and the first test
# zip (MoonlightPortable-arm64-6.2.0-daily.196.zip, +pv.5): the original copy was lost in a disk cleanup.
# Lives in the repo at client/windows/post-package.ps1. Windows PowerShell 5.1, ASCII only.
#
# What it adds (GPL-3 sections 5(a) and 6):
#   CHANGES-PYROVISION.txt  dated "modified by Pyrovision" note listing every patch
#   SOURCE.txt              upstream URL, tag, full commit, how to apply the patches
#   patches\                the patch files, byte for byte
#   LICENSE.txt             the fork's LICENSE (its own zip has none)
#   LICENSE-PyroWave-Granite.txt  the notices of PyroWave, Granite and volk (MIT) and LZ4 (BSD-2-Clause),
#                           all compiled into Moonlight.exe, copied from the source tree's
#                           pyrowave/pyrowave/LICENSE, pyrowave/pyrowave/Granite/LICENSE,
#                           pyrowave/pyrowave/Granite/third_party/volk/LICENSE.md and
#                           third-party/lz4/LICENSE, checked against their SHA-256
#   portable.dat            portable mode ON (build-arch.bat writes portable.dat.inactive when CI_VERSION
#                           is set, and CI_VERSION is what stamps the version, so it is fixed here)
#
# -SourceTree must be the git clone of the tag with the patches applied by `git am`: the script
# checks that HEAD~<number of patches> is -UpstreamCommit, the commit SOURCE.txt names.
#
# Example (ARM64):
#   powershell -NoProfile -ExecutionPolicy Bypass -File post-package.ps1 `
#     -DeployFolder C:\build\src\build\deploy-arm64-release -Arch arm64 `
#     -SourceTree C:\build\src -PatchDir C:\build\pyrovision\client\windows\moonlight-patches `
#     -BuildString 6.2.0-daily.196+pv.13 -OutDir C:\build\out

param(
    [Parameter(Mandatory = $true)] [string] $DeployFolder,
    [Parameter(Mandatory = $true)] [ValidateSet('arm64', 'x64')] [string] $Arch,
    [Parameter(Mandatory = $true)] [string] $SourceTree,
    [Parameter(Mandatory = $true)] [string] $PatchDir,
    [Parameter(Mandatory = $true)] [string] $BuildString,
    [Parameter(Mandatory = $true)] [string] $OutDir,
    [string] $UpstreamUrl = 'https://github.com/Nonary/moonlight-qt',
    [string] $UpstreamTag = 'v6.2.0-daily.196',
    [string] $UpstreamCommit = '76ee502543a2305afe06205644611975e3636737',
    [string] $Date = (Get-Date -Format 'yyyy-MM-dd')
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# .NET calls resolve relative paths against the process folder, not $PWD: make every path absolute first
$DeployFolder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($DeployFolder)
$SourceTree   = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($SourceTree)
$PatchDir     = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($PatchDir)
$OutDir       = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)

function Fail([string]$m) { Write-Host "post-package: FAILED: $m"; exit 1 }
function Say([string]$m) { Write-Host "post-package: $m" }

# Short, plain descriptions for CHANGES-PYROVISION.txt. A patch not listed here gets its Subject line.
$Descriptions = @{
    '0001' = @('PyroWave: enable the Windows decoder on ARM64',
               'The PyroWave codec was built for x64 Windows only; ARM64 gets it too.')
    '0002' = @('PyroWave: NEON for Granite on MSVC ARM64',
               'Lets the vendored Granite math code use NEON with Microsoft''s ARM64 compiler.')
    '0003' = @('PyroWave: prefer Qualcomm''s driver over Dozen; log the decode device',
               'Picks Qualcomm''s Vulkan driver before Microsoft''s Dozen for the same GPU,',
               'and logs the Vulkan device and driver used.')
    '0004' = @('Log the Pyrovision build first; no update offers',
               'The first log line names this build; the update check is off.')
    '0005' = @('PyroWave: render-target surfaces for the fragment path; log failures',
               'On Qualcomm the decoder renders into its output surfaces, so they are',
               'created as render targets; PV_PYROWAVE_FORCE_COMPUTE=1 uses the compute',
               'path instead; failures are logged with the device and reason.')
    '0006' = @('PyroWave: faster decode on Adreno (decoder patch 0015)',
               'An edge fix for the fragment path (on by default) and two faster decode',
               'steps that are off unless PYROWAVE_PV_OPT=all (or f0,f2,f3) is set;',
               'PYROWAVE_PV_OPT=none gives the previous decode. No bitstream change.')
    '0007' = @('PyroWave: log the decode fixes in use',
               'One log line after "PyroWave decoder ready" names the decode fixes that ran (F0, F2, F3).')
    '0008' = @('PyroWave: log the decoder self-test; keep a pipeline cache file',
               'The decoder''s start-up self-test of F2 and F3 is logged. The Vulkan pipeline',
               'cache is saved in Moonlight''s cache folder when the decoder closes and loaded',
               'at the next start, so later starts build fewer shaders.')
    '0009' = @('PyroWave: bounded GPU waits; recreate the decoder on a lost GPU',
               'GPU waits in the vendored Granite library give up after 5 s and mark the device',
               'lost; the client then recreates the decoder, at most 3 times a minute, and after',
               'that ends the stream with an error dialog.')
    '0010' = @('PyroWave: a test-only GPU fault hook',
               'Makes lost-device and GPU-stall faults on purpose, for testing. Off unless',
               'PYROWAVE_PV_TEST_LOSE_DEVICE or PYROWAVE_PV_TEST_STALL_GPU is set; when one is,',
               'the log says so at every decoder start.')
    '0011' = @('PyroWave: dequantisation fix for compute subgroups below 16',
               'Upstream PyroWave''s fix a32b05e: a GPU whose compute subgroups are narrower than',
               '16 decoded garbage. Nothing changes at 16 and above.')
    '0012' = @('PyroWave: the fragment path on Snapdragon',
               'Whether the decode surfaces are render targets is asked of the PyroWave library',
               'for each GPU instead of judged from the DXGI vendor id, so Snapdragon laptops',
               'take the faster fragment path.')
    '0013' = @('PyroWave: pad the payload with zero bytes; keep a lost GPU''s Vulkan instance',
               'The padding is the longest block''s size. After a lost GPU the driver stays',
               'loaded, since one of its threads may still run.')
}
# The notices of the third-party code compiled into Moonlight.exe on the PyroWave path, as in the
# pinned tree: the fork's vendored PyroWave (pyrowave 186f0393, Granite b6cffd5c, volk 47cddf7e per
# pyrowave/VENDOR.txt) under MIT, and the fork's vendored LZ4 1.10.0 (used for PyroWave compression)
# under BSD-2-Clause. The list keeps its old name. SHA-256 of each file with LF line ends; no patch
# changes them.
$MitNotices = @(
    @('PyroWave', 'https://github.com/Themaister/pyrowave', 'pyrowave/pyrowave/LICENSE',
      '2bda201d3849fcb515f784a299c4eb0c3e0c86f4a134484e73af29684e51bb15'),
    @('Granite', 'https://github.com/Themaister/Granite', 'pyrowave/pyrowave/Granite/LICENSE',
      '66f103da5c0ce5b9980adecb1c63ce834e14b8bbfd3f6b78a016a221e664b8ca'),
    @('volk', 'https://github.com/zeux/volk', 'pyrowave/pyrowave/Granite/third_party/volk/LICENSE.md',
      '04a0693a84f19e53d281ca98bbb0c86ca77251ab13769c6168e6684feb9a1436'),
    @('LZ4', 'https://github.com/lz4/lz4', 'third-party/lz4/LICENSE',
      '8b58c446121a109ccf32edc094bba3010a3d85e4ee3702950db55e4d3e87736c')
)
$NumberWords = @{ 1 = 'one'; 2 = 'two'; 3 = 'three'; 4 = 'four'; 5 = 'five'; 6 = 'six'; 7 = 'seven'; 8 = 'eight'; 9 = 'nine' }

# ---- inputs ----
if (-not (Test-Path -LiteralPath (Join-Path $DeployFolder 'Moonlight.exe'))) { Fail "no Moonlight.exe in $DeployFolder" }
$license = Join-Path $SourceTree 'LICENSE'
if (-not (Test-Path -LiteralPath $license)) { Fail "no LICENSE in $SourceTree" }
$patches = @(Get-ChildItem -LiteralPath $PatchDir -Filter '*.patch' | Sort-Object Name)
if ($patches.Count -lt 1) { Fail "no .patch files in $PatchDir" }
for ($i = 0; $i -lt $patches.Count; $i++) {
    $want = '{0:D4}-' -f ($i + 1)
    if (-not $patches[$i].Name.StartsWith($want)) { Fail "patches must be numbered 0001.. without gaps; found $($patches[$i].Name)" }
}
$expectPv = '+pv.' + $patches.Count
if (-not $BuildString.EndsWith($expectPv)) { Fail "build string $BuildString doesn't end in $expectPv ($($patches.Count) patches)" }

# ---- HEAD~<number of patches> is the commit SOURCE.txt names (the commits and uncommitted edits are not checked) ----
if (-not (Get-Command git -ErrorAction SilentlyContinue)) { Fail 'git is not on PATH (needed to check the source commit)' }
$base = & git -C $SourceTree rev-parse --verify --quiet ("HEAD~{0}^{{commit}}" -f $patches.Count)
if ($LASTEXITCODE -ne 0 -or -not $base) { Fail "$SourceTree is not a git clone with $($patches.Count) commits on top of $UpstreamCommit (clone the tag, then git am the patches)" }
if ($base.Trim() -ne $UpstreamCommit) { Fail "$SourceTree is $($patches.Count) commits on top of $($base.Trim()), want $UpstreamCommit" }
Say "check source: $($patches.Count) commits on top of $UpstreamCommit"

# ---- the third-party notices, byte for byte as pinned ----
$sha256 = [System.Security.Cryptography.SHA256]::Create()
$mitText = @{}
foreach ($m in $MitNotices) {
    $p = Join-Path $SourceTree $m[2]
    if (-not (Test-Path -LiteralPath $p)) { Fail "no $($m[2]) in $SourceTree" }
    $t = [System.IO.File]::ReadAllText($p, [System.Text.Encoding]::ASCII).Replace("`r`n", "`n")
    $h = (($sha256.ComputeHash([System.Text.Encoding]::ASCII.GetBytes($t)) | ForEach-Object { $_.ToString('x2') }) -join '')
    if ($h -ne $m[3]) { Fail "$($m[2]) in $SourceTree is not the pinned one (sha256 $h, want $($m[3]))" }
    $mitText[$m[0]] = $t
}

# ---- check the binary: our build line, PyroWave compiled in ----
function Find-Ascii([byte[]]$hay, [string]$needle) {
    $n = [System.Text.Encoding]::ASCII.GetBytes($needle)
    $last = $hay.Length - $n.Length
    $first = $n[0]
    for ($i = 0; $i -le $last; $i++) {
        $i = [Array]::IndexOf($hay, $first, $i)
        if ($i -lt 0 -or $i -gt $last) { return $false }
        $ok = $true
        for ($j = 1; $j -lt $n.Length; $j++) { if ($hay[$i + $j] -ne $n[$j]) { $ok = $false; break } }
        if ($ok) { return $true }
    }
    return $false
}
$exeBytes = [System.IO.File]::ReadAllBytes((Join-Path $DeployFolder 'Moonlight.exe'))
$checks = [ordered]@{
    'build string'                 = (Find-Ascii $exeBytes $BuildString)
    'Pyrovision build line'        = (Find-Ascii $exeBytes 'Pyrovision build %s')
    'PyroWave decoder compiled in' = (Find-Ascii $exeBytes 'PyroWave decoder ready')
    'PyroWave decode path log'     = (Find-Ascii $exeBytes 'PyroWave decode path')
    'compute override'             = (Find-Ascii $exeBytes 'PV_PYROWAVE_FORCE_COMPUTE')
    'decode fixes log line'        = (Find-Ascii $exeBytes 'PyroWave decoder options:')
}
$stub = Find-Ascii $exeBytes 'PyroWave decoding is not available in this build'
foreach ($k in $checks.Keys) { Say ("check {0}: {1}" -f $k, $(if ($checks[$k]) { 'yes' } else { 'NO' })) }
Say ("check PyroWave stub message absent: {0}" -f $(if (-not $stub) { 'yes' } else { 'NO' }))
if (($checks.Values -contains $false) -or $stub) { Fail 'Moonlight.exe is not the expected build (see the checks above)' }

# ---- stage ----
$zipName = "MoonlightPortable-$Arch-" + ($BuildString -replace '\+', '-') + '.zip'   # GitHub turns '+' into '.' in asset names
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$stage = Join-Path $OutDir "stage-$Arch"
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
Copy-Item -LiteralPath $DeployFolder -Destination $stage -Recurse
foreach ($n in @('portable.dat.inactive', 'portable.dat')) {
    $p = Join-Path $stage $n
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }
}
[System.IO.File]::WriteAllText((Join-Path $stage 'portable.dat'), "`r`n", [System.Text.Encoding]::ASCII)
Copy-Item -LiteralPath $license -Destination (Join-Path $stage 'LICENSE.txt')
$mit = New-Object System.Collections.Generic.List[string]
$mit.Add('Moonlight.exe includes PyroWave and the Granite library PyroWave vendors, both licensed')
$mit.Add('under the MIT licence, and two libraries compiled in with them: volk, which Granite vendors,')
$mit.Add('under the MIT licence, and LZ4, which the build uses for PyroWave compression, under the')
$mit.Add('BSD 2-Clause licence. Their notices follow, as in the source of this build (SOURCE.txt).')
$mit.Add('Of these, Pyrovision changes only PyroWave and Granite.')
$mit.Add('Pyrovision''s changes to them (PyroWave patches 0012-0023, carried by the files in the')
$mit.Add('patches folder) are under the same licence: New code (c) 2026 Pyrovision Inc., MIT.')
foreach ($m in $MitNotices) {
    $mit.Add('')
    $mit.Add("==== $($m[0]) ($($m[1]); $($m[2]) in the source) ====")
    $mit.Add('')
    foreach ($l in $mitText[$m[0]].TrimEnd("`n").Split("`n")) { $mit.Add($l) }
}
[System.IO.File]::WriteAllText((Join-Path $stage 'LICENSE-PyroWave-Granite.txt'), (($mit -join "`r`n") + "`r`n"), [System.Text.Encoding]::ASCII)
$stagePatches = Join-Path $stage 'patches'
New-Item -ItemType Directory -Force -Path $stagePatches | Out-Null
foreach ($p in $patches) { Copy-Item -LiteralPath $p.FullName -Destination (Join-Path $stagePatches $p.Name) }

$count = $patches.Count
$countWord = if ($NumberWords.ContainsKey($count)) { $NumberWords[$count] } else { [string]$count }
$plural = if ($count -eq 1) { 'patch' } else { 'patches' }
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add("Modified by Pyrovision, $Date.")
$lines.Add('')
$lines.Add("This is Moonlight ($UpstreamUrl, tag $UpstreamTag,")
$lines.Add("commit $($UpstreamCommit.Substring(0, 8))), a fork of moonlight-qt, licensed under the GNU General Public")
$lines.Add("License version 3 (see LICENSE). Pyrovision changed it with these $countWord $plural")
$lines.Add('(in the patches folder; see SOURCE.txt):')
$lines.Add('')
foreach ($p in $patches) {
    $num = $p.Name.Substring(0, 4)
    if ($Descriptions.ContainsKey($num)) {
        $d = $Descriptions[$num]
        $lines.Add("  $num " + $d[0])
        for ($k = 1; $k -lt $d.Count; $k++) { $lines.Add('       ' + $d[$k]) }
    } else {
        $subj = (Select-String -LiteralPath $p.FullName -Pattern '^Subject: (\[PATCH[^\]]*\] )?(.*)$' | Select-Object -First 1)
        $text = if ($subj) { $subj.Matches[0].Groups[2].Value } else { $p.BaseName.Substring(5) }
        $lines.Add("  $num $text")
    }
}
$lines.Add('')
$lines.Add("Build: $BuildString ($Arch).")
[System.IO.File]::WriteAllText((Join-Path $stage 'CHANGES-PYROVISION.txt'), (($lines -join "`r`n") + "`r`n"), [System.Text.Encoding]::ASCII)

$src = @(
    'Source code for this build (GNU GPL v3, section 6)',
    '',
    "Upstream:  $UpstreamUrl",
    "Tag:       $UpstreamTag (commit $UpstreamCommit)",
    "Changes:   the $countWord patch files in the ""patches"" folder next to this file.",
    "Build:     $BuildString",
    '',
    'To get the exact source:',
    '',
    "  git clone --recurse-submodules --branch $UpstreamTag $UpstreamUrl",
    '  cd moonlight-qt',
    "  git rev-parse HEAD             (must print $UpstreamCommit)",
    '  git am path\to\patches\*.patch',
    '',
    'Build it as upstream does (scripts\build-arch.bat with Qt 6.11.1 and the',
    'moonlight-qt-deps v8 libraries; see .github/workflows/build-win-mac.yml),',
    'then Pyrovision''s client/windows/post-package.ps1 adds these files.'
)
[System.IO.File]::WriteAllText((Join-Path $stage 'SOURCE.txt'), (($src -join "`r`n") + "`r`n"), [System.Text.Encoding]::ASCII)

# ---- zip with forward-slash entry names (Compress-Archive in 5.1 writes backslashes) ----
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zipPath = Join-Path $OutDir $zipName
if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
$stageFull = (Resolve-Path -LiteralPath $stage).Path.TrimEnd('\')
$files = @(Get-ChildItem -LiteralPath $stageFull -Recurse -File | Sort-Object FullName)
$fs = [System.IO.File]::Open($zipPath, 'CreateNew')
try {
    $zip = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($f in $files) {
            $rel = $f.FullName.Substring($stageFull.Length + 1).Replace('\', '/')
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $f.FullName, $rel, [System.IO.Compression.CompressionLevel]::Optimal)
        }
    } finally { $zip.Dispose() }
} finally { $fs.Dispose() }

# ---- verify the zip ----
$z = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
try {
    $names = @($z.Entries | ForEach-Object { $_.FullName })
} finally { $z.Dispose() }
$must = @('Moonlight.exe', 'portable.dat', 'LICENSE.txt', 'LICENSE-PyroWave-Granite.txt', 'SOURCE.txt', 'CHANGES-PYROVISION.txt') + @($patches | ForEach-Object { 'patches/' + $_.Name })
foreach ($m in $must) { if ($names -notcontains $m) { Fail "the zip lacks $m" } }
if ($names -contains 'portable.dat.inactive') { Fail 'the zip still has portable.dat.inactive' }
if (@($names | Where-Object { $_ -like '*\*' }).Count -gt 0) { Fail 'a zip entry has a backslash' }

$sha = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
$size = (Get-Item -LiteralPath $zipPath).Length
$exeSha = (Get-FileHash -LiteralPath (Join-Path $stage 'Moonlight.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
"$sha  $zipName" | Set-Content -LiteralPath ($zipPath + '.sha256') -Encoding ASCII
Say "zip: $zipPath"
Say "entries: $($names.Count); size: $size bytes"
Say "sha256: $sha"
Say "Moonlight.exe sha256: $exeSha"
exit 0
