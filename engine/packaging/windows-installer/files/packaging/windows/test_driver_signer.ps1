# Pyrovision (0273, 0274): the driver scripts' signer rule, with certificates made here, and the display
# script's choice to replace a driver whose DLL didn't change. Runs on any OS; nothing is installed.
param([string]$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path)
$ErrorActionPreference = 'Stop'
function Assert-That([bool]$Condition, [string]$Message) { if (!$Condition) { throw $Message } }
$drivers = @('sunshine', 'vhf-gamepad')

$profileEku = '1.3.6.1.4.1.311.97.521502538.634812374.330071205.283191661'
$ours = @('1.3.6.1.5.5.7.3.3', '1.3.6.1.4.1.311.97.1.0', $profileEku)
function New-Certificate([string]$Subject, [string[]]$Ekus) {
    $key = [Security.Cryptography.RSA]::Create(2048)
    $request = [Security.Cryptography.X509Certificates.CertificateRequest]::new($Subject, $key,
        [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $oids = [Security.Cryptography.OidCollection]::new()
    foreach ($eku in $Ekus) { [void]$oids.Add([Security.Cryptography.Oid]::new($eku)) }
    $request.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($oids, $false))
    return $request.CreateSelfSigned([DateTimeOffset]::Now.AddDays(-1), [DateTimeOffset]::Now.AddDays(1))
}
$subject = 'CN=Pyrovision Inc., O=Pyrovision Inc., L=Toronto, S=Ontario, C=CA'
$good = New-Certificate $subject $ours
$cases = @(
    @{ Name = 'ours'; Accepted = $true; Certificate = $good },
    @{ Name = 'not valid'; Certificate = $good; Status = 'NotTrusted' },
    @{ Name = 'changed file'; Certificate = $good; Status = 'HashMismatch' },
    @{ Name = 'unsigned'; Certificate = $null; Status = 'NotSigned' },
    @{ Name = 'no timestamp'; Certificate = $good; Timestamp = $null },
    @{ Name = 'another profile'; Certificate = (New-Certificate $subject @($ours[0], $ours[1], "${profileEku}1")) },
    @{ Name = 'no public trust'; Certificate = (New-Certificate $subject @($ours[0], $ours[2])) },
    @{ Name = 'not for code signing'; Certificate = (New-Certificate $subject @($ours[1], $ours[2])) },
    @{ Name = 'another organization'; Certificate = (New-Certificate 'CN=Pyrovision Inc., O=Other Inc., C=CA' $ours) },
    @{ Name = 'another case'; Certificate = (New-Certificate 'CN=Pyrovision Inc., O=PYROVISION INC., C=CA' $ours) },
    @{ Name = 'organization in the name only'; Certificate = (New-Certificate 'CN="Other, O=Pyrovision Inc.", C=CA' $ours) },
    @{ Name = 'two organizations'; Certificate = (New-Certificate 'CN=x, O=Pyrovision Inc., O=Other Inc., C=CA' $ours) }
)
function Get-AuthenticodeSignature {
    param($LiteralPath, $ErrorAction)
    return $script:signature
}
function Get-ScriptAst([string]$Driver) {
    $tokens = $null; $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $RepositoryRoot "src_assets/windows/drivers/$Driver/install.ps1"), [ref]$tokens, [ref]$errors)
    Assert-That (!$errors.Count) "$Driver must parse"
    return $ast
}
$blocks = @()
foreach ($driver in $drivers) {
    $text = (Get-ScriptAst $driver).Extent.Text
    $match = [regex]::Match($text, '(?s)# PYROVISION_SIGNER_BEGIN\r?\n(.*?)# PYROVISION_SIGNER_END')
    Assert-That $match.Success "$driver has no signer rule"
    $blocks += $match.Groups[1].Value
    . ([scriptblock]::Create($match.Groups[1].Value))
    foreach ($case in $cases) {
        $script:signature = [pscustomobject]@{
            Status = if ($case.Status) { $case.Status } else { 'Valid' }
            SignerCertificate = $case.Certificate
            TimeStamperCertificate = if ($case.ContainsKey('Timestamp')) { $case.Timestamp } else { $good }
        }
        $accepted = $true
        try { $null = Assert-PyrovisionSignature -Path 'mock.cat' } catch { $accepted = $false; $reason = $_.Exception.Message }
        Assert-That ($accepted -eq [bool]$case.Accepted) "${driver}: wrong answer for '$($case.Name)': $reason"
    }
}
Assert-That (@($blocks | Select-Object -Unique).Count -eq 1) 'The driver scripts must share one signer rule'

# The driver's old release and our re-signed one have the same DLL.
$ast = Get-ScriptAst 'sunshine'
foreach ($name in @('ConvertTo-DriverComponentVersion', 'Get-InfComponentVersion', 'Test-DriverPackageRefreshNeeded')) {
    . ([scriptblock]::Create($ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }.GetNewClosure(), $true).Extent.Text))
}
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('driver-signer-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $hardwareId = 'Root\SunshineVirtualDisplay'
    $infPath = Join-Path $scratch 'driver.inf'; $dllPath = Join-Path $scratch 'driver.dll'
    "[Version]`nDriverVer=10/05/2026,1.6.4.1" | Set-Content -LiteralPath $infPath
    'same DLL' | Set-Content -LiteralPath $dllPath
    function Get-SunshineDriverPublishedNames { return @('oem1.inf', 'oem2.inf') }
    function Get-CurrentDriverStoreDllPaths { return @($dllPath) }
    function Get-CimInstance { param($ClassName, $ErrorAction) return [pscustomobject]@{ HardwareID = $hardwareId; DriverVersion = $script:active } }
    $script:active = '1.6.4.0'
    Assert-That (Test-DriverPackageRefreshNeeded) 'A device on the older package must get the newer one'
    $script:active = '1.6.4.1'
    Assert-That (!(Test-DriverPackageRefreshNeeded)) 'A device on this package needs nothing'
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
Write-Host "Driver signer rule: $($cases.Count) certificates in $($drivers.Count) script(s), and the re-signed update, passed."
