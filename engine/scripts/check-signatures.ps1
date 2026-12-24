#Requires -Version 5.1
# The Authenticode check of build-windows.sh's later stages: every program, script and MSI under
# -Folder has a signature Windows trusts, with a timestamp (the signing certificates live for
# days), by the signer that release_install.rs pins, checked as its check_signer does: the
# Artifact Signing profile's own EKU and the organization. Prints "valid", or "test" when
# -AllowTestCertificate let another certificate pass; a file changed after signing fails either way.
param(
    [Parameter(Mandatory = $true)]
    [string]$Folder,
    [string]$ProfileEku,
    [string]$Organization,
    [switch]$AllowTestCertificate
)
$ErrorActionPreference = 'Stop'
$codeSigning = '1.3.6.1.5.5.7.3.3'
$publicTrust = '1.3.6.1.4.1.311.97.1.0'

# Why $Certificate isn't the pinned signer's; nothing when it is
function Test-Signer($Certificate) {
    if (-not $ProfileEku -or -not $Organization) { return 'no signer is pinned' }
    if ($ProfileEku -notmatch '^1\.3\.6\.1\.4\.1\.311\.97(\.[0-9]+)+$' -or $ProfileEku -eq $publicTrust) {
        return "the pinned $ProfileEku is no certificate profile's EKU"
    }
    $ekus = @($Certificate.Extensions |
        Where-Object { $_ -is [Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension] } |
        ForEach-Object { $_.EnhancedKeyUsages } | ForEach-Object { $_.Value })
    foreach ($eku in @($codeSigning, $publicTrust, $ProfileEku)) {
        if ($ekus -cnotcontains $eku) { return "the signer's certificate lacks EKU $eku" }
    }
    # One name part a line, without quotes
    $flags = [Security.Cryptography.X509Certificates.X500DistinguishedNameFlags]'UseNewLines, DoNotUseQuotes'
    $names = @($Certificate.SubjectName.Decode($flags) -split '\r?\n' | Where-Object { $_ -clike 'O=*' })
    if ($names.Count -ne 1 -or $names[0].Substring(2) -cne $Organization) {
        return "the signer is $($Certificate.Subject), expected the organization $Organization"
    }
}

$files = @(Get-ChildItem -LiteralPath $Folder -Recurse -File -Force | Where-Object { $_.Name -ne 'SHA256SUMS' })
if ($files.Count -eq 0) { throw "no files under $Folder" }
$signers = @{}
$result = 'valid'
foreach ($file in $files) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file.FullName
    if ($null -eq $signature.SignerCertificate) { throw "$($file.FullName) has no signature ($($signature.Status))" }
    if ($signature.Status -eq 'Valid') {
        $why = Test-Signer $signature.SignerCertificate
        if ($null -eq $signature.TimeStamperCertificate) { $why = 'no timestamp' }
        if ($why) {
            if (-not $AllowTestCertificate) { throw "$($file.FullName): $why" }
            $result = 'test'
        }
    } elseif ($AllowTestCertificate -and @('UnknownError', 'NotTrusted') -contains [string]$signature.Status) {
        # What Windows says of an intact signature whose root it doesn't trust; a changed file is HashMismatch
        $result = 'test'
    } else {
        throw "$($file.FullName): $($signature.Status), $($signature.StatusMessage)"
    }
    $signers[$signature.SignerCertificate.Subject] = $true
}
if ($signers.Count -ne 1) { throw "more than one signer: $(@($signers.Keys) -join '; ')" }
[Console]::Error.WriteLine("$($files.Count) files signed by $(@($signers.Keys)[0])")
Write-Output $result
