$ErrorActionPreference = 'Stop'

$repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..'))
$installScript = Join-Path $repositoryRoot 'src_assets/windows/drivers/vhf-gamepad/install.ps1'
$workflowPath = Join-Path $repositoryRoot '.github/workflows/ci-windows.yml'
$windowsPackagingCmake = Join-Path $repositoryRoot 'cmake/packaging/windows.cmake'
$expectedSignPathFoundationSignerSubject = 'CN=SignPath Foundation, O=SignPath Foundation, L=Lewes, S=Delaware, C=US'
$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
    $installScript,
    [ref] $tokens,
    [ref] $parseErrors)
if ($parseErrors.Count -ne 0) {
    throw "install.ps1 has parse errors: $($parseErrors.Message -join '; ')"
}

# Pyrovision (0274): the script trusts no publisher; it needs our signature before PnPUtil runs.
$installFileText = Get-Content -LiteralPath $installScript -Raw
if ($installFileText -match 'X509Store|Import-Certificate|Cert:') {
    throw 'install.ps1 touches a certificate store.'
}
$functionText = @{}
foreach ($name in @('Install-DriverPackage', 'Assert-DriverPackage')) {
    $functionText[$name] = $ast.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
    }.GetNewClosure(), $true).Extent.Text
}
if (!$functionText['Assert-DriverPackage'].Contains('Assert-PyrovisionSignature -Path $catalogPath')) {
    throw 'The package check does not ask for our signature.'
}
$checkOffset = $functionText['Install-DriverPackage'].IndexOf('Assert-DriverPackage -Root', [System.StringComparison]::Ordinal)
$pnpOffset = $functionText['Install-DriverPackage'].IndexOf("Invoke-PnpUtil -Arguments @('/add-driver'", [System.StringComparison]::Ordinal)
if ($checkOffset -lt 0 -or $pnpOffset -lt 0 -or $checkOffset -ge $pnpOffset) {
    throw 'The package is not checked before PnPUtil driver staging.'
}

$expectedGate = @'
      - name: Test VHF publisher trust policy
        if: inputs.build_tests
        shell: pwsh
        run: .\packaging\windows\virtual_gamepad_driver\tests\test_publisher_trust.ps1
'@

function Test-WorkflowContainsPublisherTrustGate {
    param(
        [Parameter(Mandatory = $true)][string] $WorkflowText,
        [Parameter(Mandatory = $true)][string] $ExpectedGate
    )

    $normalizedWorkflowText = $WorkflowText.Replace("`r`n", "`n").Replace("`r", "`n")
    $normalizedExpectedGate = $ExpectedGate.Replace("`r`n", "`n").Replace("`r", "`n").TrimEnd()
    return $normalizedWorkflowText.IndexOf(
        $normalizedExpectedGate,
        [System.StringComparison]::Ordinal) -ge 0
}

$lfGateFixture = $expectedGate.Replace("`r`n", "`n").Replace("`r", "`n").TrimEnd()
$crlfGateFixture = $lfGateFixture.Replace("`n", "`r`n")
foreach ($validGateFixture in @($lfGateFixture, $crlfGateFixture)) {
    if (-not (Test-WorkflowContainsPublisherTrustGate `
            -WorkflowText $validGateFixture `
            -ExpectedGate $expectedGate)) {
        throw 'The publisher trust workflow gate rejected a valid newline style.'
    }
}
$missingGateFixture = $lfGateFixture.Replace(
    '.\packaging\windows\virtual_gamepad_driver\tests\test_publisher_trust.ps1',
    '.\packaging\windows\virtual_gamepad_driver\tests\missing.ps1')
if (Test-WorkflowContainsPublisherTrustGate `
        -WorkflowText $missingGateFixture `
        -ExpectedGate $expectedGate) {
    throw 'The publisher trust workflow gate accepted a missing policy test.'
}

$workflowText = Get-Content -LiteralPath $workflowPath -Raw
if (-not (Test-WorkflowContainsPublisherTrustGate `
        -WorkflowText $workflowText `
        -ExpectedGate $expectedGate)) {
    throw 'The ordinary/release Windows build does not run this publisher trust policy test.'
}

function Get-WorkflowLiteralRunBlock {
    param(
        [Parameter(Mandatory = $true)][AllowEmptyString()][string[]] $Lines,
        [Parameter(Mandatory = $true)][string] $StepName
    )

    $stepPattern = '^(?<indent>\s*)- name: ' + [regex]::Escape($StepName) + '\s*$'
    for ($stepIndex = 0; $stepIndex -lt $Lines.Count; ++$stepIndex) {
        $stepMatch = [regex]::Match($Lines[$stepIndex], $stepPattern)
        if (-not $stepMatch.Success) {
            continue
        }
        $stepIndent = $stepMatch.Groups['indent'].Value.Length
        for ($runIndex = $stepIndex + 1; $runIndex -lt $Lines.Count; ++$runIndex) {
            $line = $Lines[$runIndex]
            if ($line -match '^\s*$') {
                continue
            }
            $lineIndent = ([regex]::Match($line, '^\s*')).Value.Length
            if ($lineIndent -le $stepIndent) {
                break
            }
            if ($line -notmatch '^\s*run:\s*\|\s*$') {
                continue
            }

            $scriptLines = New-Object System.Collections.Generic.List[string]
            $scriptIndent = $null
            for ($scriptIndex = $runIndex + 1; $scriptIndex -lt $Lines.Count; ++$scriptIndex) {
                $scriptLine = $Lines[$scriptIndex]
                if ($scriptLine -notmatch '^\s*$') {
                    $currentIndent = ([regex]::Match($scriptLine, '^\s*')).Value.Length
                    if ($currentIndent -le $stepIndent) {
                        break
                    }
                    if ($null -eq $scriptIndent) {
                        $scriptIndent = $currentIndent
                    }
                }
                if ($null -eq $scriptIndent) {
                    $scriptLines.Add('')
                } else {
                    $scriptLines.Add($scriptLine.Substring([Math]::Min($scriptIndent, $scriptLine.Length)))
                }
            }
            return $scriptLines -join "`n"
        }
    }
    throw "Workflow literal run block was not found: $StepName"
}

$workflowLines = Get-Content -LiteralPath $workflowPath
$postSignScript = Get-WorkflowLiteralRunBlock -Lines $workflowLines -StepName 'Verify SignPath signatures'
$postSignTokens = $null
$postSignParseErrors = $null
[System.Management.Automation.Language.Parser]::ParseInput(
    $postSignScript,
    [ref] $postSignTokens,
    [ref] $postSignParseErrors) | Out-Null
if ($postSignParseErrors.Count -ne 0) {
    throw "Verify SignPath signatures has parse errors: $($postSignParseErrors.Message -join '; ')"
}
foreach ($requiredPostSignCheck in @(
    "`$expectedSignPathFoundationSigner = '$expectedSignPathFoundationSignerSubject'",
    "`$catalogSignature.SignerCertificate.Subject -ne `$expectedSignPathFoundationSigner",
    "`$vhfCatalogSignature.SignerCertificate.Thumbprint -cne `$vhfToolSignature.SignerCertificate.Thumbprint",
    "`$vhfCatalogSignature.SignerCertificate.Subject -ne `$expectedSignPathFoundationSigner",
    "`$vhfToolSignature.SignerCertificate.Subject -ne `$expectedSignPathFoundationSigner"
)) {
    if ($postSignScript.IndexOf($requiredPostSignCheck, [System.StringComparison]::Ordinal) -lt 0) {
        throw "Post-sign VHF verification lacks required signer check: $requiredPostSignCheck"
    }
}

$packagingText = Get-Content -LiteralPath $windowsPackagingCmake -Raw
if ($packagingText.IndexOf('test_publisher_trust.ps1', [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw 'The publisher trust policy test was added to the installed VHF payload.'
}
if (Test-Path -LiteralPath (Join-Path $repositoryRoot 'src_assets/windows/drivers/vhf-gamepad/tests/test_publisher_trust.ps1')) {
    throw 'The publisher trust policy test remains under the volatile installed payload root.'
}

Write-Host 'VHF publisher trust policy checks passed.'
