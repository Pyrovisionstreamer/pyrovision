# Pyrovision (0273): what the display driver script leaves behind after an update: which driver, package and
# certificate, and its exit code. The script runs whole, in a child, on a modelled Windows; nothing is installed.
param(
    [string]$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path,
    [string]$FixtureCase,
    [string]$Scratch
)
$ErrorActionPreference = 'Stop'
$ownArguments = @('-RemoveReplaced', '1')
# Store and Active name the packages by published name; what a run ends with has the same form.
$cases = [ordered]@{
    'clean PC' = @{ Before = @(); Exit = 0; Store = 'ours'; Active = 'ours'; Trusted = $true }
    'update' = @{ Before = @('old'); Exit = 0; Store = 'old ours'; Active = 'ours'; Trusted = $true }
    'update of our own driver' = @{ Before = @('old'); Arguments = $ownArguments; Exit = 0; Store = 'ours'; Active = 'ours'; Trusted = $false }
    'another driver has the certificate' = @{ Before = @('old', 'other'); Arguments = $ownArguments; Exit = 0; Store = 'other ours'; Active = 'ours'; Trusted = $true }
    'second run cleans up' = @{ Before = @('old', 'ours'); Arguments = $ownArguments; Exit = 0; Store = 'ours'; Active = 'ours'; Trusted = $false }
    'the user says no' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'refused'; Exit = 13; Store = 'old'; Active = 'old'; Trusted = $true }
    'nobody answers, but Windows added the driver' = @{ Before = @('old'); Fault = 'silence'; Exit = 13; Store = 'old'; Active = 'old'; Trusted = $true }
    'the user says no, the setup' = @{ Before = @('old'); Arguments = @('-InstallerBestEffort'); Fault = 'refused'; Exit = 0; Store = 'old'; Active = 'old'; Trusted = $true }
    'the first step fails' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'stage'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'the recovery leaves the device disabled' = @{ Before = @('old'); Fault = 'enable'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'the user says no, and the device was disabled' = @{ Before = @('old'); Disabled = $true; Fault = 'refused'; Exit = 13; Store = 'old'; Active = 'old'; Trusted = $true }
    'the recovery enables a device that was disabled' = @{ Before = @('old'); Disabled = $true; Fault = 'probe'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'the device is left disabled, and the undo cannot delete' = @{ Before = @('old'); Fault = 'enable'; UndoFault = '/delete-driver'; Exit = 1; Store = 'old ours'; Active = 'ours'; Trusted = $true }
    'the device is left disabled, and the undo cannot scan' = @{ Before = @('old'); Fault = 'enable'; UndoFault = '/scan-devices'; Exit = 1; Store = 'old'; Active = 'none'; Trusted = $true }
    'the device was disabled, and the undo cannot delete' = @{ Before = @('old'); Disabled = $true; Fault = 'probe'; UndoFault = '/delete-driver'; Exit = 1; Store = 'old ours'; Active = 'ours'; Trusted = $true }
    'the device was disabled, and the undo cannot scan' = @{ Before = @('old'); Disabled = $true; Fault = 'probe'; UndoFault = '/scan-devices'; Exit = 1; Store = 'old'; Active = 'none'; Trusted = $true }
    'the disable needs a restart' = @{ Before = @('ours'); Fault = 'disable'; Exit = 0; Store = 'ours'; Active = 'ours'; Trusted = $true }
    'the install fails' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'install'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'the device keeps the old driver' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'bind'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'the new driver does not work' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'probe'; Exit = 1; Store = 'old'; Active = 'old'; Trusted = $true }
    'an update needs a restart' = @{ Before = @('old'); Arguments = $ownArguments; Fault = 'restart'; Exit = 0; Store = 'old ours'; Active = 'old'; Trusted = $true }
    'the same version by another signer' = @{ Before = @('same'); Arguments = $ownArguments; Exit = 10; Store = 'same'; Active = 'same'; Trusted = $true }
    'a newer driver' = @{ Before = @('newer'); Exit = 10; Store = 'newer'; Active = 'newer'; Trusted = $true }
    'a newer driver, the setup' = @{ Before = @('newer'); Arguments = @('-InstallerBestEffort'); Exit = 0; Store = 'newer'; Active = 'newer'; Trusted = $true }
    'a device without a driver' = @{ Before = @(); Device = $true; Exit = 0; Store = 'ours'; Active = 'ours'; Trusted = $true }
    'the clean restage fails' = @{ Before = @(); Fault = 'restage'; Exit = 1; Store = ''; Active = ''; Trusted = $true }
    'uninstall' = @{ Before = @('ours'); Arguments = @('-Uninstall'); Exit = 0; Store = ''; Active = ''; Trusted = $false }
    'uninstall leaves the device' = @{ Before = @('ours'); Arguments = @('-Uninstall'); Fault = 'remove'; Exit = 1; Store = ''; Active = 'none'; Trusted = $false }
}
if (!$FixtureCase) {
    $hostPath = (Get-Process -Id $PID).Path
    $folder = Join-Path ([IO.Path]::GetTempPath()) ('display-update-' + [guid]::NewGuid().ToString('N'))
    try {
        foreach ($name in $cases.Keys) {
            $case = $cases[$name]
            if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
            New-Item -ItemType Directory -Path $folder | Out-Null
            $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
            $output = & $hostPath -NoLogo -NoProfile -NonInteractive -File $PSCommandPath -RepositoryRoot $RepositoryRoot -FixtureCase $name -Scratch $folder 2>&1 | Out-String
            $code = $LASTEXITCODE; $ErrorActionPreference = $saved
            $end = Get-Content -LiteralPath (Join-Path $folder 'end.json') -Raw | ConvertFrom-Json
            $got = "exit $code, store '$($end.Store)', active '$($end.Active)', certificate trusted $($end.Trusted)"
            $want = "exit $($case.Exit), store '$($case.Store)', active '$($case.Active)', certificate trusted $($case.Trusted)"
            if ($got -ne $want) { throw "${name}: $got; expected $want`n$($end.Calls -join "`n")`n$output" }
            if ($end.Disabled -ne [bool]$case.Disabled) { throw "${name}: the device must end enabled or disabled as it was`n$($end.Calls -join "`n")" }
            if ($output.Contains('VIRTUAL_DISPLAY_DRIVER_KEPT') -ne ($case.Exit -eq 10)) { throw "${name}: wrong marker for a kept driver`n$output" }
        }
    } finally {
        if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
    }
    Write-Host "Display driver script: $($cases.Count) installs, updates and removals passed on a modelled Windows."
    exit 0
}

$case = $cases[$FixtureCase]
$source = Join-Path $RepositoryRoot 'src_assets/windows/drivers/sunshine'
$tokens = $null; $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $source 'install.ps1'), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw 'The script must parse' }
# Everything that asks or changes Windows is replaced below; the rest is the script's own text.
$replaced = @('Assert-Administrator', 'Assert-Package', 'Assert-ExpectedDisplayPackage', 'Assert-DriverTool', 'Resolve-SystemToolPath', 'Invoke-DriverProcess', 'Invoke-DriverHealthProcess',
    'Get-SunshineDriverPublishedNames', 'Get-CurrentDriverStoreDllPaths', 'Get-SunshineDeviceInstanceId', 'Test-DeviceNodePresent', 'Test-ControlDeviceAccessDenied', 'Remove-CertificateIfPresent',
    'Initialize-DriverStateRegistryAccess', 'Unregister-VulkanLayer', 'Stop-ApolloForDriverInstall', 'Start-ApolloServiceIfNeeded', 'Stop-VirtualDisplayBrokerForDriverInstall',
    'Start-VirtualDisplayBrokerIfNeeded', 'Stop-SunshineVirtualDisplayDriverHost')
$body = foreach ($statement in $ast.EndBlock.Statements) {
    if ($statement -is [Management.Automation.Language.FunctionDefinitionAst] -and $statement.Name -in $replaced) { continue }
    $statement.Extent.Text
}
$package = Join-Path $Scratch 'package'; $repository = Join-Path $Scratch 'store'
New-Item -ItemType Directory -Path $package, $repository | Out-Null
$inf = Join-Path $package 'SunshineVirtualDisplayDriver.inf'
Copy-Item -LiteralPath (Join-Path $source 'SunshineVirtualDisplayDriver.cer') -Destination $package
$release = [Security.Cryptography.X509Certificates.X509Certificate2]::new((Join-Path $package 'SunshineVirtualDisplayDriver.cer')).Thumbprint
"[Version]`nDriverVer=01/02/2027,1.6.4.1" | Set-Content -LiteralPath $inf
'same DLL' | Set-Content -LiteralPath (Join-Path $package 'SunshineVirtualDisplayDriver.dll')
'ours' | Set-Content -LiteralPath (Join-Path $package 'SunshineVirtualDisplayDriver.cat')
'' | Set-Content -LiteralPath (Join-Path $package 'nefconc.exe')

$script:store = [ordered]@{}; $script:calls = @(); $script:trusted = $true; $script:active = $null; $script:disabled = [bool]$case.Disabled; $script:device = [bool]$case.Device; $script:installs = 0
function Add-Package([string]$Name) {
    if ($script:store.Contains($Name)) { return }
    $folder = Join-Path $repository $Name
    New-Item -ItemType Directory -Path $folder | Out-Null
    $script:store[$Name] = switch ($Name) { 'ours' { '1.6.4.1' } 'same' { '1.6.4.1' } 'newer' { '1.7.0.0' } default { '1.6.4.0' } }
    $file = if ($Name -eq 'other') { 'AnotherDriver' } else { 'SunshineVirtualDisplayDriver' }
    "[Version]`nDriverVer=01/01/2027,$($script:store[$Name])" | Set-Content -LiteralPath (Join-Path $folder "$file.inf")
    'same DLL' | Set-Content -LiteralPath (Join-Path $folder "$file.dll")
    $Name | Set-Content -LiteralPath (Join-Path $folder "$file.cat")
}
# Windows gives the device its newest matching package.
function Select-Driver {
    $best = $script:store.Keys | Where-Object { $_ -ne 'other' } | Sort-Object { [version]$script:store[$_] } -Descending | Select-Object -First 1
    $script:active = if ($script:device) { $best } else { $null }
}
$script:publishedAs = @{ old = 'oem1.inf'; other = 'oem2.inf'; same = 'oem3.inf'; newer = 'oem4.inf'; ours = 'oem9.inf' }
foreach ($name in $case.Before) { Add-Package $name }
if ($case.Before.Count) { $script:device = $true }
Select-Driver

function Assert-Administrator { }
function Assert-Package { }
function Assert-ExpectedDisplayPackage { }
function Assert-DriverTool { }
function Resolve-SystemToolPath { param($ToolName) return $ToolName }
function Test-DeviceNodePresent { return $script:device }
function Test-ControlDeviceAccessDenied { return $false }
function Get-SunshineDeviceInstanceId { return 'ROOT\DISPLAY\0000' }
function Remove-CertificateIfPresent { param($StoreName) $script:trusted = $false }
foreach ($name in @('Initialize-DriverStateRegistryAccess', 'Unregister-VulkanLayer', 'Stop-ApolloForDriverInstall', 'Start-ApolloServiceIfNeeded', 'Stop-VirtualDisplayBrokerForDriverInstall',
    'Start-VirtualDisplayBrokerIfNeeded', 'Stop-SunshineVirtualDisplayDriverHost', 'Start-Sleep')) { Set-Item "function:$name" { } }
function Get-SunshineDriverPublishedNames { return @($script:store.Keys | Where-Object { $_ -ne 'other' } | ForEach-Object { $script:publishedAs[$_] }) }
function Get-CurrentDriverStoreDllPaths { return @($script:store.Keys | Where-Object { $_ -ne 'other' } | ForEach-Object { Join-Path $repository "$_/SunshineVirtualDisplayDriver.dll" }) }
function Get-WindowsDriver {
    param([switch]$Online, [switch]$All, $ErrorAction)
    foreach ($name in $script:store.Keys) {
        $path = Get-ChildItem -LiteralPath (Join-Path $repository $name) -Filter '*.inf'
        [pscustomobject]@{ Driver = $script:publishedAs[$name]; OriginalFileName = $path.FullName }
    }
}
function Get-CimInstance {
    param($ClassName, $ErrorAction)
    if (!$script:device) { return }
    if ($ClassName -eq 'Win32_PnPEntity') { return [pscustomobject]@{ HardwareID = @($hardwareId); DeviceID = 'ROOT\DISPLAY\0000'; Present = $true; ConfigManagerErrorCode = if ($script:disabled) { 22 } else { 0 } } }
    return [pscustomobject]@{ HardwareID = $hardwareId; DeviceID = 'ROOT\DISPLAY\0000'; DriverVersion = if ($script:active) { $script:store[$script:active] } }
}
function Get-AuthenticodeSignature {
    param($LiteralPath, $ErrorAction)
    $name = (Get-Content -LiteralPath $LiteralPath -Raw).Trim()
    return [pscustomobject]@{ Status = 'Valid'; SignerCertificate = [pscustomobject]@{ Thumbprint = if ($name -in @('old', 'other')) { $release } else { "signer of $name" } } }
}
function Invoke-DriverHealthProcess {
    param($FilePath, $ArgumentList, $TimeoutSeconds)
    $script:calls += "$ArgumentList"
    $failed = ($ArgumentList[0] -eq '--self-test-temp' -and $case.Fault -in @('probe', 'restage', 'enable', 'disable')) -or
        ($ArgumentList[0] -eq '/enable-device' -and $case.Fault -eq 'enable')
    if ($ArgumentList[0] -eq '/disable-device') { $script:disabled = $true; if ($case.Fault -eq 'disable') { return [pscustomobject]@{ ExitCode = 3010; Output = '' } } }
    if ($ArgumentList[0] -eq '/enable-device' -and !$failed) { $script:disabled = $false }
    return [pscustomobject]@{ ExitCode = [int]$failed; Output = '' }
}
function Invoke-DriverProcess {
    param($FilePath, $ArgumentList, $AllowedExitCodes)
    $script:calls += "$ArgumentList"
    if ($script:undoing -and $case.UndoFault -eq $ArgumentList[0]) { throw 'pnputil failed' }
    switch ($ArgumentList[0]) {
        '/add-driver' {
            $install = $ArgumentList -contains '/install'
            if ($install) { $script:installs++ }
            if ($case.Fault -eq 'stage' -or ($case.Fault -eq 'install' -and $install) -or ($case.Fault -eq 'restage' -and $script:installs -gt 2)) { throw 'pnputil failed' }
            if ($case.Fault -eq 'refused') { throw 'pnputil.exe failed with exit code -536870333.' }
            Add-Package 'ours'
            if ($case.Fault -eq 'silence') { throw 'pnputil.exe timed out after 300 seconds.' }
            if ($install -and $case.Fault -eq 'restart') { $script:rebootRequired = $true; return }
            if ($install -and $case.Fault -ne 'bind') { Select-Driver }
        }
        '/delete-driver' {
            $name = @($script:publishedAs.Keys | Where-Object { $script:publishedAs[$_] -eq $ArgumentList[1] })[0]
            if ($ArgumentList -notcontains '/uninstall' -and $script:active -eq $name) { throw 'The driver is in use' }
            $script:store.Remove($name)
            Remove-Item -LiteralPath (Join-Path $repository $name) -Recurse
            if ($script:active -eq $name) { $script:active = $null }
        }
        '/scan-devices' { if (!$script:active -and $script:device) { Select-Driver } }
        '/enable-device' { $script:disabled = $false }
        '/disable-device' { $script:disabled = $true }
        '--create-device-node' { $script:device = $true }
        '--remove-device-node' { if ($case.Fault -ne 'remove') { $script:device = $false; $script:active = $null } }
        default { throw "Unexpected: $ArgumentList" }
    }
}

# The script finds its files beside itself: here, in the made package.
$text = ($body -join "`n").Replace('Split-Path -Parent $PSCommandPath', '$package')
$text = "$($ast.ParamBlock.Extent.Text)`n$($ast.EndBlock.Traps.Extent.Text)`n$text"
$arguments = @{}
if ($case.Arguments) {
    $flag = $case.Arguments[0].TrimStart('-')
    $arguments[$flag] = if ($case.Arguments.Count -gt 1) { $case.Arguments[1] } else { $true }
}
try {
    . ([scriptblock]::Create($text)) @arguments
} finally {
    $active = if ($script:active) { $script:active } elseif ($script:device) { 'none' } else { '' }
    [pscustomobject]@{ Store = @($script:store.Keys) -join ' '; Active = $active; Trusted = $script:trusted; Disabled = $script:disabled; Calls = $script:calls } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Scratch 'end.json')
}
