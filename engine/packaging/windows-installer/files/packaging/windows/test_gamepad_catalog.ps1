# Pyrovision (0274): the gamepad driver script's native catalog check, on SudoVDA's signed files. Windows only;
# it reads and hashes, and changes no trust store, driver or service.
param([string]$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path)
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $RepositoryRoot 'src_assets/windows/drivers/vhf-gamepad/install.ps1'), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
foreach ($name in @('Add-DriverInteropType', 'Initialize-LocalGamepadTrustValidation')) {
    . ([scriptblock]::Create($ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }.GetNewClosure(), $true).Extent.Text))
}
Initialize-LocalGamepadTrustValidation
$fixture = Join-Path $RepositoryRoot 'src_assets/windows/drivers/sudovda'
$catalog = Join-Path $fixture 'SudoVDA.cat'; $inf = Join-Path $fixture 'SudoVDA.inf'; $dll = Join-Path $fixture 'SudoVDA.dll'
$signer = (Get-AuthenticodeSignature -LiteralPath $catalog).SignerCertificate
if (!$signer) { throw 'SudoVDA.cat must be signed' }
function Assert-Refused([string]$Case, [string]$Catalog, [string]$Thumbprint, [string[]]$Files) {
    $refused = $false
    try { [VhfLocalTrustValidation]::VerifyCatalog($Catalog, $Thumbprint, $Files) } catch { $refused = $true }
    if (!$refused) { throw "The native catalog check accepted $Case" }
}
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('gamepad-catalog-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch | Out-Null
# A copy with one bit changed, $FromEnd bytes before its end
function New-ChangedCopy([string]$Path, [int]$FromEnd) {
    $bytes = [IO.File]::ReadAllBytes($Path); $at = $bytes.Length - $FromEnd
    $bytes[$at] = $bytes[$at] -bxor 1
    $copy = Join-Path $scratch ([IO.Path]::GetFileName($Path))
    [IO.File]::WriteAllBytes($copy, $bytes)
    return $copy
}
try {
    [VhfLocalTrustValidation]::VerifyCatalog($catalog, $signer.Thumbprint, @($inf, $dll))
    Assert-Refused 'a changed INF' $catalog $signer.Thumbprint @((New-ChangedCopy $inf 12), $dll)
    Assert-Refused 'a changed DLL' $catalog $signer.Thumbprint @($inf, (New-ChangedCopy $dll ([int]((Get-Item -LiteralPath $dll).Length / 2))))
    Assert-Refused 'a changed catalog' (New-ChangedCopy $catalog 12) $signer.Thumbprint @($inf, $dll)
    Assert-Refused 'another signer' $catalog ('0' * 40) @($inf, $dll)
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
Write-Host 'Gamepad driver script: the native catalog check took the signed files and refused a changed INF, DLL and catalog, and another signer.'
