# Pyrovision (0274): the gamepad driver script's package check, install and removal. Windows, PnPUtil
# and the setup tool are mocked; the package is made here. Runs on any OS; nothing is installed.
param([string]$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path)
$ErrorActionPreference = 'Stop'
function Assert-That([bool]$Condition, [string]$Message) { if (!$Condition) { throw $Message } }
function Assert-Fails([scriptblock]$Action, [string]$Message) {
    $failed = $false
    try { $null = & $Action } catch { $failed = $true }
    Assert-That $failed $Message
}
$source = Join-Path $RepositoryRoot 'src_assets/windows/drivers/vhf-gamepad'
function Import-Functions([string]$Path, [string[]]$Skip) {
    $tokens = $null; $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errors)
    Assert-That (!$errors.Count) "$Path must parse"
    $ast.EndBlock.Statements | Where-Object { $_ -is [Management.Automation.Language.AssignmentStatementAst] -or
        ($_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -notin $Skip) } | ForEach-Object { $_.Extent.Text }
}
. ([scriptblock]::Create((Import-Functions (Join-Path $source 'install.ps1') @(
    'Assert-Administrator', 'Test-SafeDriverInstall', 'Assert-PyrovisionSignature', 'Initialize-LocalGamepadTrustValidation', 'Invoke-PnpUtil', 'Invoke-SetupTool')) -join "`n"))
Add-Type -TypeDefinition 'public static class VhfLocalTrustValidation { public static bool Covered = true; public static void VerifyCatalog(string c, string t, string[] f) { if (!Covered) throw new System.Exception("not covered"); } }'

function Assert-Administrator { }
function Write-Host { param($Object) $script:output += "$Object`n" }
function Test-SafeDriverInstall { return !$script:upToDate }
function Start-Sleep { }
function Initialize-LocalGamepadTrustValidation { }
function Assert-PyrovisionSignature { param($Path) if (!$script:signed -or [IO.Path]::GetFileName($Path) -eq $script:unsigned) { throw 'not ours' }; return [pscustomobject]@{ Thumbprint = 'AB' * 20 } }
function Get-Command { param($Name, $ErrorAction) return [pscustomobject]@{ Name = $Name } }
function Get-WindowsDriver {
    param([switch]$Online, [switch]$All, $ErrorAction)
    foreach ($name in $script:store) {
        # This package's own files are in the Driver Store as oem9.inf.
        $folder = if ($name -eq 'oem9.inf') { Join-Path $scratch 'driver' } else { Join-Path $scratch $name }
        [pscustomobject]@{ Driver = $name; OriginalFileName = "$folder\pyrovisionvhfgamepad.inf" }
    }
    [pscustomobject]@{ Driver = 'oem90.inf'; OriginalFileName = 'C:\Windows\System32\DriverStore\FileRepository\other.inf_amd64_1\other.inf' }
}
function Get-CimInstance {
    param($ClassName, $ErrorAction)
    if ($ClassName -eq 'Win32_PnPSignedDriver') {
        if ($script:device) { [pscustomobject]@{ DeviceID = 'ROOT\PYROVISIONVIRTUALGAMEPAD\0000'; DriverVersion = $script:active } }
        return
    }
    if ($script:device) { [pscustomobject]@{ PNPDeviceID = 'ROOT\PYROVISIONVIRTUALGAMEPAD\0000' } }
    [pscustomobject]@{ PNPDeviceID = 'ROOT\OTHER\0000' }
}
function Invoke-PnpUtil {
    param([string[]]$Arguments)
    $script:calls += $Arguments[0]
    if ($Arguments[0] -eq '/add-driver') {
        if ($script:refused) { throw $script:refused }
        $script:store = @($script:store) + 'oem9.inf'
    }
    if ($Arguments[0] -eq '/delete-driver') { $script:deleted += $Arguments[1]; $script:store = @($script:store | Where-Object { $_ -ne $Arguments[1] }); return $script:deleteCode }
    return 0
}
function Invoke-SetupTool {
    param([string[]]$Arguments)
    $script:calls += $Arguments[0]
    if ($Arguments[0] -eq 'remove') { $script:device = $false; return 0 }
    $script:device = $true
    if ($script:setupFails) { throw $script:setupFails }
    if (!$script:keepsOld) { $script:active = '0.1.0.54' }
    return $script:setupCode
}
function Reset-Case([string[]]$Store = @(), [bool]$Device = $false) {
    $script:store = $Store; $script:device = $Device; $script:upToDate = $false; $script:signed = $true; $script:unsigned = ''; $script:undoing = $false; $script:refused = $false
    $script:keepsOld = $false; $script:active = '0.1.0.53'; $script:setupFails = $false; $script:setupCode = 0; $script:deleteCode = 0; $script:calls = @(); $script:deleted = @(); $script:output = ''
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('gamepad-install-' + [guid]::NewGuid().ToString('N'))
foreach ($folder in @('', 'driver', 'tools')) { New-Item -ItemType Directory -Path (Join-Path $scratch $folder) | Out-Null }
try {
    Copy-Item -Path (Join-Path $source '*.ps1') -Destination $scratch
    $files = foreach ($path in $manifestPayload) {
        $(if ($path.EndsWith('.inf')) { "[Version]`nDriverVer=10/17/2026,0.1.0.54" } else { $path }) | Set-Content -LiteralPath (Join-Path $scratch $path)
        [ordered]@{ path = $path; sha256 = Get-Sha256 (Join-Path $scratch $path) }
    }
    [ordered]@{ schema_version = 1; platform = 'x64'; source_revision = 'a' * 40; driver_ver = '10/17/2026,0.1.0.54'; protocol_version = 2
        signing = @{ channel = $msiRequestChannel; signed_downstream = $downstreamSignedFiles }; files = $files } |
        ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $scratch 'manifest.json')
    $payload = [ordered]@{}; foreach ($file in $files) { $payload[$file.path] = $file.sha256 }
    $scripts = [ordered]@{}; foreach ($name in @('install.ps1', 'cleanup.ps1')) { $scripts[$name] = Get-Sha256 (Join-Path $scratch $name) }
    [ordered]@{ schema_version = 2; channel = 'production'; signing_channel = $msiRequestChannel; signed_downstream = $downstreamSignedFiles
        source_revision = 'a' * 40; driver_ver = '10/17/2026,0.1.0.54'; protocol_version = 2
        manifest_sha256 = Get-Sha256 (Join-Path $scratch 'manifest.json'); producer_payload_sha256 = $payload; installer_script_sha256 = $scripts } |
        ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $scratch 'release-lock.json')
    # The functions read the folder of the script they come from; here that is this file's.
    foreach ($name in @('Install-DriverPackage', 'Uninstall-DriverPackage', 'Test-PackagedDriverInUse')) {
        $body = (Get-Item "function:$name").ScriptBlock.ToString().Replace('$PSScriptRoot', '$scratch')
        Set-Item "function:$name" ([scriptblock]::Create($body))
    }

    # The native catalog check is the display script's, whose own test covers it on Windows too.
    $checks = foreach ($driver in @('sunshine', 'vhf-gamepad')) {
        $text = [IO.File]::ReadAllText((Join-Path $RepositoryRoot "src_assets/windows/drivers/$driver/install.ps1")) -replace '\r\n', "`n"
        $match = [regex]::Match($text, "(?s)public static class (?:DisplayPackageValidation|VhfLocalTrustValidation)(.*?)\n`"@")
        Assert-That $match.Success "$driver has no native catalog check"
        $match.Groups[1].Value.Replace('exact consent certificate', 'expected release certificate')
    }
    Assert-That ($checks[0] -ceq $checks[1]) 'The two native catalog checks must stay the same'

    # The package check
    Reset-Case
    Assert-That ((Assert-DriverPackage -Root $scratch).EndsWith('PyrovisionVhfGamepad.inf')) 'The released package with our signature must pass'
    foreach ($path in @('driver/PyrovisionVhfGamepad.inf', 'driver/PyrovisionVhfGamepad.dll', 'manifest.json', 'cleanup.ps1')) {
        $file = Join-Path $scratch $path; $bytes = [IO.File]::ReadAllBytes($file)
        [IO.File]::WriteAllBytes($file, $bytes + [byte]32)
        Assert-Fails { Assert-DriverPackage -Root $scratch } "A changed $path must be refused"
        [IO.File]::WriteAllBytes($file, $bytes)
    }
    foreach ($name in @('PyrovisionVhfGamepad.cat', 'PyrovisionVhfGamepadDeviceSetup.exe')) {
        $script:unsigned = $name
        Assert-Fails { Assert-DriverPackage -Root $scratch } "A $name without our signature must be refused"
    }
    $script:unsigned = ''; [VhfLocalTrustValidation]::Covered = $false
    Assert-Fails { Assert-DriverPackage -Root $scratch } 'A catalog that does not cover the driver must be refused'
    [VhfLocalTrustValidation]::Covered = $true

    # Install
    Reset-Case
    Assert-That ((Install-DriverPackage) -eq 0 -and $script:device -and ($script:calls -join ' ') -eq '/add-driver install') 'A new install stages the package, then sets the device up'
    Reset-Case -Store @('oem9.inf') -Device $true; $script:upToDate = $true; $script:active = '0.1.0.54'
    Assert-That ((Install-DriverPackage) -eq 0 -and !$script:calls) 'An up-to-date driver with its device is left alone'
    foreach ($store in @('oem5.inf', 'oem5.inf oem9.inf')) {
        Reset-Case -Store ($store -split ' ') -Device $true; $script:upToDate = $true; $script:active = '0.1.0.60'
        Assert-That ((Install-DriverPackage) -eq 10 -and !$script:calls -and $script:output.Contains('VIRTUAL_GAMEPAD_DRIVER_KEPT')) 'A driver that is not this one stays and is not called a success'
    }
    Reset-Case -Store @('oem5.inf'); $script:upToDate = $true
    Assert-That ((Install-DriverPackage) -eq 0 -and $script:device) 'A package without its device gets the device back'
    Reset-Case; $script:setupCode = 3010
    Assert-That ((Install-DriverPackage) -eq 3010 -and $script:output.Contains('VIRTUAL_GAMEPAD_RESTART_REQUIRED')) 'A needed restart is reported'
    Reset-Case; $script:signed = $false
    Assert-Fails { Install-DriverPackage } 'An unsigned package must not be installed'
    Assert-That (!$script:calls) 'An unsigned package must not reach Windows'

    # A failed install leaves nothing it added
    Reset-Case; $script:refused = 'refused'
    Assert-Fails { Install-DriverPackage } 'A package that Windows refuses fails the install'
    Assert-That (!$script:store -and !$script:device -and !$script:deleted) 'A refused package leaves nothing'
    foreach ($no in @('pnputil failed with exit code -536870333.', 'pnputil.exe /add-driver timed out after 300 seconds.')) {
        Reset-Case; $script:refused = $no
        Assert-That ((Install-DriverPackage) -eq 13 -and !$script:store -and !$script:device) "No to Windows' question ends with 13 and leaves nothing: $no"
        Reset-Case -Store @('oem5.inf') -Device $true; $script:setupFails = $no
        Assert-That ((Install-DriverPackage) -eq 13 -and ($script:store -join ' ') -eq 'oem5.inf' -and $script:device) "No to the setup tool's question ends with 13 and keeps the driver that was here: $no"
    }
    Reset-Case; $script:setupFails = 'setup failed'
    Assert-Fails { Install-DriverPackage } 'A failed setup fails the install'
    Assert-That (!$script:store -and !$script:device) 'A failed setup leaves no package and no device'
    Reset-Case -Store @('oem5.inf') -Device $true; $script:setupFails = 'setup failed'
    Assert-Fails { Install-DriverPackage } 'A failed update fails'
    Assert-That (($script:store -join ' ') -eq 'oem5.inf' -and $script:device -and $script:calls[-1] -eq '/scan-devices') 'A failed update keeps the driver that was here'

    Reset-Case -Store @('oem5.inf') -Device $true; $script:keepsOld = $true
    Assert-Fails { Install-DriverPackage } 'An update that leaves the device on the old driver fails'
    Assert-That (($script:store -join ' ') -eq 'oem5.inf' -and $script:device) 'That update keeps the driver that was here, without this package'

    # Removal
    $RemoveDriverStorePackage = 1
    Reset-Case -Store @('oem5.inf', 'oem6.inf') -Device $true; $script:unsigned = 'PyrovisionVhfGamepad.cat'
    Assert-That ((Uninstall-DriverPackage) -eq 0 -and !$script:device -and ($script:deleted -join ' ') -eq 'oem5.inf oem6.inf') 'Removal takes the device and our packages, not another'
    Reset-Case -Store @('oem5.inf') -Device $true; $script:deleteCode = 3010
    Assert-That ((Uninstall-DriverPackage) -eq 3010 -and $script:output.Contains('VIRTUAL_GAMEPAD_RESTART_REQUIRED')) 'A restart needed by a removal is reported'
    $RemoveDriverStorePackage = 0
    Reset-Case -Store @('oem5.inf') -Device $true
    Assert-That ((Uninstall-DriverPackage) -eq 0 -and !$script:deleted) 'Removal keeps the package unless asked'

    # Another program's driver of the same origin: its device and package stay, and it isn't ours to update.
    $upstream = 'C:\Windows\System32\DriverStore\FileRepository\vibeshinevhfgamepad.inf_amd64_1\VibeshineVhfGamepad.inf'
    function Get-WindowsDriver { param([switch]$Online, [switch]$All, $ErrorAction) [pscustomobject]@{ Driver = 'oem7.inf'; OriginalFileName = $upstream } }
    function Get-CimInstance { param($ClassName, $ErrorAction) [pscustomobject]@{ PNPDeviceID = 'ROOT\VIBESHINEVIRTUALGAMEPAD\0000'; DeviceID = 'ROOT\VIBESHINEVIRTUALGAMEPAD\0000'; DriverVersion = '0.1.0.54' } }
    Assert-That (!(Test-SourceDevicePresent) -and !@(Get-OwnedPackageNames) -and !(Test-PackagedDriverInUse)) 'install.ps1 must not take another program''s driver for ours'
    . ([scriptblock]::Create((Import-Functions (Join-Path $source 'cleanup.ps1') @('Assert-Administrator', 'Write-DriverMessage', 'Resolve-SystemToolPath')) -join "`n"))
    function Resolve-SystemToolPath { return (Join-Path $scratch 'manifest.json') }
    function Write-DriverMessage { param($Message) $script:output += "$Message`n" }
    $script:output = ''
    Assert-That (!(Remove-OwnedRootDevices) -and !(Remove-OwnedDriverStorePackages) -and $script:output -notmatch 'Removing') 'cleanup.ps1 must leave another program''s device and package'

    # A program that doesn't end is stopped
    if (Get-Item '/bin/sleep' -ErrorAction SilentlyContinue) {
        $failure = ''; try { Invoke-DriverProgram -Path '/bin/sleep' -Arguments @('30') -TimeoutSeconds 1 } catch { $failure = $_.Exception.Message }
        Assert-That (Test-NotConfirmed $failure) 'A step without an end must time out'
        Assert-That ((Invoke-DriverProgram -Path '/bin/sh' -Arguments @('-c', 'exit 7')) -eq 7) 'The exit code must come back, with a quoted argument'
    }
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
[Console]::Out.WriteLine('Gamepad driver script: package check, install, failed install and removal passed.')
