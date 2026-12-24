param(
    [string]$InstallVirtualDisplayDriver = ''
)

$ErrorActionPreference = 'Stop'

# Windows PowerShell 5.1 treats UTF-8 files without a BOM as ANSI when using
# Get-Content. Configuration and JSON files are UTF-8, so use explicit .NET
# APIs for every upgrade migration read/write and keep the result BOM-free.
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Read-Utf8TextFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    return [System.IO.File]::ReadAllText($Path, $utf8NoBom)
}

function Write-Utf8TextFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,

        [AllowEmptyString()]
        [string]$Value
    )

    [System.IO.File]::WriteAllText($Path, $Value, $utf8NoBom)
}

function Convert-InstallerBooleanValue {
    param(
        [AllowNull()]
        [string]$Value
    )

    if ([string]::IsNullOrWhiteSpace($Value)) {
        return $null
    }

    switch ($Value.Trim().ToLowerInvariant()) {
        { $_ -in @('1', 'true', 'yes', 'on', 'enable', 'enabled') } { return $true }
        { $_ -in @('0', 'false', 'no', 'off', 'disable', 'disabled') } { return $false }
        default { return $null }
    }
}

# Pyrovision: a line that sets a key as the engine reads it (config.cpp parse_option, parse_config):
# spaces or tabs, then anything that is no letter, digit or '_' (normalize_config_key drops it: "; key"
# is the key), the key, case-sensitive, spaces or tabs, '=' and at least one more character (only a
# line that ends at '=' is skipped). Only '#' starts a comment, never ';'. Never \s, which crosses
# lines.
$script:ConfigKeyLinePrefix = '[ \t]*[^A-Za-z0-9_#=\r\n]*'
$script:ConfigKeyLineStart = '^' + $script:ConfigKeyLinePrefix
$script:ConfigKeyLineEnd = '[ \t]*=[^\r\n]'
function Get-ConfigKeyLinePattern([string]$Name) {
    return $script:ConfigKeyLineStart + [System.Text.RegularExpressions.Regex]::Escape($Name) + $script:ConfigKeyLineEnd
}

function Set-SunshineConfigOption {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ConfigPath,

        [Parameter(Mandatory = $true)]
        [string]$Name,

        [Parameter(Mandatory = $true)]
        [string]$Value
    )

    $configDir = Split-Path -Parent $ConfigPath
    if (-not (Test-Path -LiteralPath $configDir)) {
        New-Item -ItemType Directory -Force -Path $configDir | Out-Null
    }

    $line = '{0} = {1}' -f $Name, $Value
    if (-not (Test-Path -LiteralPath $ConfigPath)) {
        Write-Utf8TextFile -Path $ConfigPath -Value ($line + [Environment]::NewLine)
        return $true
    }

    $original = Read-Utf8TextFile -Path $ConfigPath
    # Pyrovision: the first line the engine reads for the key (Get-ConfigKeyLinePattern's rules:
    # case-sensitive, one line, a CRLF's \r left in place), and only that one. Its value is written
    # right before a comment, with no space: the engine keeps a value's trailing spaces ("enabled "
    # is no boolean). Upstream's static Regex.Replace(input, pattern, evaluator, 1) had no count:
    # that 1 was RegexOptions.IgnoreCase, and every line of the key, in any case, was replaced.
    $pattern = '(?m)^(' + $script:ConfigKeyLinePrefix + ')' + [System.Text.RegularExpressions.Regex]::Escape($Name) + '([ \t]*=)([^\r\n]+)'
    # Pyrovision: whether the key is there decides whether a line is added, not whether the
    # replace changed the text. A value already right changes nothing, and that read as "not
    # found", so every install added the line again (a VM had four).
    $present = [System.Text.RegularExpressions.Regex]::IsMatch($original, $pattern)
    $replaceFirst = {
        param($match)
        $rest = $match.Groups[3].Value
        $hash = $rest.IndexOf('#')
        $comment = if ($hash -ge 0) { $rest.Substring($hash) } else { '' }
        return $match.Groups[1].Value + $Name + $match.Groups[2].Value + ' ' + $Value + $comment
    }.GetNewClosure()
    $updated = ([regex]::new($pattern)).Replace($original, [System.Text.RegularExpressions.MatchEvaluator]$replaceFirst, 1)

    if (-not $present) {
        $separator = if ($original.Length -eq 0 -or $original.EndsWith("`n") -or $original.EndsWith("`r")) { '' } else { [Environment]::NewLine }
        $updated = $original + $separator + $line + [Environment]::NewLine
    }

    if ($updated -ceq $original) {
        return $false
    }

    Write-Utf8TextFile -Path $ConfigPath -Value $updated
    return $true
}

# Pyrovision: the keys this script writes, each kept once. The setter above added a line at
# every install while the value was already right; the repeats go and the FIRST one stays: the
# engine's parse_config (config.cpp) keeps the first line of a key (unordered_map::emplace
# ignores later ones), and the setter's replace updates the first match too. A line counts as the
# engine reads it (Get-ConfigKeyLinePattern): a key with no value is neither kept nor removed.
$script:ManagedConfigKeys = @('dd_use_sunshine_virtual_display_driver', 'nvenc_split_encode')

function Remove-DuplicateConfigKeys {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ConfigPath,

        [Parameter(Mandatory = $true)]
        [string[]]$Names
    )

    if (-not (Test-Path -LiteralPath $ConfigPath -PathType Leaf)) {
        return $false
    }
    $original = Read-Utf8TextFile -Path $ConfigPath
    $lines = [System.Text.RegularExpressions.Regex]::Split($original, '(?<=\n)')
    $first = @{}
    for ($i = 0; $i -lt $lines.Count; $i++) {
        foreach ($name in $Names) {
            if (-not $first.ContainsKey($name) -and $lines[$i] -cmatch (Get-ConfigKeyLinePattern $name)) {
                $first[$name] = $i
            }
        }
    }
    $kept = New-Object System.Text.StringBuilder
    $removed = 0
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $drop = $false
        foreach ($name in $Names) {
            if ($first.ContainsKey($name) -and $first[$name] -ne $i -and $lines[$i] -cmatch (Get-ConfigKeyLinePattern $name)) {
                $drop = $true
            }
        }
        if ($drop) { $removed++ } else { [void]$kept.Append($lines[$i]) }
    }
    if ($removed -eq 0) {
        return $false
    }
    Write-Utf8TextFile -Path $ConfigPath -Value $kept.ToString()
    # Write-Host: output of a function called in an if is its result, not the log
    Write-Host "Removed $removed repeated line(s) of $($Names -join ', ') from $ConfigPath (the first of each stays: the one the engine reads)"
    return $true
}

# Pyrovision: the engine's config file since 0.2.0 (engine.conf; move-engine-state.ps1 ran
# first), else the older name in a folder it didn't touch.
function Get-EngineConfigPath {
    param([Parameter(Mandatory = $true)][string]$RootDir)
    $current = Join-Path $RootDir 'config\engine.conf'
    $older = Join-Path $RootDir 'config\sunshine.conf'
    if ((Test-Path -LiteralPath $older -PathType Leaf) -and -not (Test-Path -LiteralPath $current)) {
        return $older
    }
    return $current
}

function Update-SunshineVirtualDriverPreference {
    param(
        [Parameter(Mandatory = $true)]
        [string]$RootDir,

        [AllowNull()]
        [string]$InstallVirtualDisplayDriver
    )

    $enabled = Convert-InstallerBooleanValue -Value $InstallVirtualDisplayDriver
    if ($null -eq $enabled) {
        return $false
    }

    $configPath = Get-EngineConfigPath -RootDir $RootDir
    return Set-SunshineConfigOption `
        -ConfigPath $configPath `
        -Name 'dd_use_sunshine_virtual_display_driver' `
        -Value $(if ($enabled) { 'enabled' } else { 'disabled' })
}

function Convert-LegacySplitEncodeValue {
    param(
        [Parameter(Mandatory = $true)]
        [AllowNull()]
        [object]$Value
    )

    if ($null -eq $Value) {
        return $Value
    }

    if ($Value -is [bool]) {
        return $(if ($Value) { 'enabled' } else { 'disabled' })
    }

    if ($Value -is [byte] -or $Value -is [int16] -or $Value -is [int32] -or $Value -is [int64]) {
        if ([int64]$Value -eq 1) {
            return 'enabled'
        }
        if ([int64]$Value -eq 0) {
            return 'disabled'
        }
        return $Value
    }

    if ($Value -isnot [string]) {
        return $Value
    }

    $rawValue = $Value.Trim().ToLowerInvariant()
    switch ($rawValue) {
        { $_ -in @('true', 'yes', 'on', 'enable', 'enabled', '1') } { return 'enabled' }
        { $_ -in @('false', 'no', 'off', 'disable', 'disabled', '0') } { return 'disabled' }
        default { return $Value.Trim() }
    }
}

# Pyrovision: the engine prefers nvenc_split_encode to the legacy nvenc_force_split_encode
# whatever their order (config.cpp nv::normalize_split_encode_alias). With a modern line, the legacy
# lines go instead of being renamed (a renamed line above it would win the first-line dedupe and
# flip the setting), the rule the JSON migration's Test-SplitFrameEncodingKeyCollision follows.
# Lines as the engine reads them (Get-ConfigKeyLinePattern); the renamed value is written right before
# a comment ('#' only), as the setter writes.
$script:SplitEncodeModernLine = '(?m)^[ \t]*[^A-Za-z0-9_#=\r\n]*nvenc_split_encode[ \t]*=[^\r\n]'
$script:SplitEncodeLegacyLine = '(?m)^[ \t]*[^A-Za-z0-9_#=\r\n]*nvenc_force_split_encode[ \t]*=[^\r\n]*(?:\r?\n|$)'
$script:SplitEncodeLegacyRename = '(?m)^([ \t]*[^A-Za-z0-9_#=\r\n]*)nvenc_force_split_encode([ \t]*=)([^\r\n]+)'

function Update-SplitFrameEncodingInConfig {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ConfigPath
    )

    if (-not (Test-Path -LiteralPath $ConfigPath)) {
        return $false
    }

    $original = Read-Utf8TextFile -Path $ConfigPath
    if ([string]::IsNullOrWhiteSpace($original)) {
        return $false
    }

    if ([System.Text.RegularExpressions.Regex]::IsMatch($original, $script:SplitEncodeModernLine)) {
        $updated = [System.Text.RegularExpressions.Regex]::Replace($original, $script:SplitEncodeLegacyLine, '')
        if ($updated -ceq $original) {
            return $false
        }
        Write-Utf8TextFile -Path $ConfigPath -Value $updated
        # Write-Host: output of a function called in an if is its result, not the log
        Write-Host "Removed nvenc_force_split_encode from $ConfigPath (nvenc_split_encode is set, and the engine uses it)"
        return $true
    }

    $updated = [System.Text.RegularExpressions.Regex]::Replace(
        $original,
        $script:SplitEncodeLegacyRename,
        {
            param($match)

            # The value as the engine reads it: after spaces and tabs, up to '#'
            $rest = $match.Groups[3].Value
            $hash = $rest.IndexOf('#')
            $comment = if ($hash -ge 0) { $rest.Substring($hash) } else { '' }
            $raw = if ($hash -ge 0) { $rest.Substring(0, $hash) } else { $rest }
            # Nothing before '#' (or only spaces): no value to convert, and no space written either (the
            # engine would read " " as the value). Convert-LegacySplitEncodeValue's mandatory parameter
            # isn't given an empty string.
            $trimmed = $raw.Trim(' ', "`t")
            $convertedValue = if ($trimmed.Length -gt 0) { ' ' + (Convert-LegacySplitEncodeValue $trimmed) } else { '' }
            return $match.Groups[1].Value + 'nvenc_split_encode' + $match.Groups[2].Value + $convertedValue + $comment
        }
    )

    if ($updated -ceq $original) {
        return $false
    }

    Write-Utf8TextFile -Path $ConfigPath -Value $updated
    return $true
}

# Normalizes one raw JSON scalar token for the split encode option. Tokens that
# do not map to a known legacy value are returned verbatim, so the migration
# never rewrites user data it does not understand.
function Convert-LegacySplitEncodeJsonToken {
    param(
        [AllowEmptyString()]
        [string]$Token
    )

    if ([string]::IsNullOrEmpty($Token)) {
        return $Token
    }

    try {
        $decoded = ('{"value":' + $Token + '}' | ConvertFrom-Json).value
    } catch {
        return $Token
    }

    if ($null -eq $decoded) {
        return $Token
    }

    $converted = Convert-LegacySplitEncodeValue $decoded
    if ($converted -is [string]) {
        if ($converted -ceq 'enabled') {
            return '"enabled"'
        }
        if ($converted -ceq 'disabled') {
            return '"disabled"'
        }
    }

    return $Token
}

# Read-only probe that reports whether any object already carries both the legacy
# and the modern key. Renaming in place would emit a duplicate JSON key there, and
# the modern value is the one that already wins, so such files are left untouched.
function Test-SplitFrameEncodingKeyCollision {
    param(
        [AllowNull()]
        [object]$Node
    )

    if ($null -eq $Node) {
        return $false
    }

    if ($Node -is [System.Management.Automation.PSCustomObject]) {
        $names = @($Node.PSObject.Properties | ForEach-Object { $_.Name })
        if (($names -ccontains 'nvenc_force_split_encode') -and ($names -ccontains 'nvenc_split_encode')) {
            return $true
        }

        foreach ($property in $Node.PSObject.Properties) {
            if (Test-SplitFrameEncodingKeyCollision -Node $property.Value) {
                return $true
            }
        }

        return $false
    }

    if ($Node -is [System.Collections.IEnumerable] -and $Node -isnot [string]) {
        foreach ($item in $Node) {
            if (Test-SplitFrameEncodingKeyCollision -Node $item) {
                return $true
            }
        }

        return $false
    }

    return $false
}

function Update-SplitFrameEncodingInJson {
    param(
        [Parameter(Mandatory = $true)]
        [string]$JsonPath
    )

    if (-not (Test-Path -LiteralPath $JsonPath)) {
        return $false
    }

    $original = Read-Utf8TextFile -Path $JsonPath
    if ([string]::IsNullOrWhiteSpace($original)) {
        return $false
    }

    # Never rebuild these documents from the PowerShell object model. Windows
    # PowerShell 5.1 cannot round-trip JSON: ConvertTo-Json has no -AsArray, and a
    # function that returns an array has that array unrolled into the pipeline, so
    # single element arrays come back as scalars and empty arrays come back as
    # $null. In apps.json that turns "apps" and "prep-cmd" into objects, which
    # process.cpp rejects with its is_array() guards, and its v1->v2 migration then
    # writes the emptied app list back to disk. Rewrite only the legacy key in the
    # raw text instead, exactly like the sunshine.conf migration above, so every
    # other byte of the user's file is preserved.
    $keyPattern = '(?<!\\)"nvenc_force_split_encode"'
    if ($original -cnotmatch ($keyPattern + '\s*:')) {
        return $false
    }

    try {
        $parsed = $original | ConvertFrom-Json
    } catch {
        return $false
    }

    if (Test-SplitFrameEncodingKeyCollision -Node $parsed) {
        return $false
    }

    $jsonScalar = '"(?:[^"\\]|\\.)*"|true|false|null|-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?'
    $updated = [System.Text.RegularExpressions.Regex]::Replace(
        $original,
        ($keyPattern + '(\s*:\s*)(' + $jsonScalar + ')?'),
        {
            param($match)

            return '"nvenc_split_encode"{0}{1}' -f `
                $match.Groups[1].Value, `
                (Convert-LegacySplitEncodeJsonToken -Token $match.Groups[2].Value)
        }
    )

    if ($updated -ceq $original) {
        return $false
    }

    # Fail safe: never write a document that stopped parsing.
    try {
        [void]($updated | ConvertFrom-Json)
    } catch {
        return $false
    }

    Write-Utf8TextFile -Path $JsonPath -Value $updated
    return $true
}

function Invoke-IcaclsBestEffort {
    param(
        [Parameter(Mandatory = $true)]
        [string[]]$Arguments
    )

    $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
    $output = & $icacls @Arguments 2>&1
    $exitCode = $LASTEXITCODE

    if ($output) {
        $output | ForEach-Object { Write-Output $_ }
    }
    if ($exitCode -ne 0) {
        Write-Output "icacls exited with code $exitCode for arguments: $($Arguments -join ' ')"
    }

    return ($exitCode -eq 0)
}

# Pyrovision: removes every explicit entry of a folder's list whose SID isn't kept (Users,
# Authenticated Users, Everyone, INTERACTIVE, CREATOR OWNER, a user's own SID, a deny entry...).
function Remove-OtherAclEntries {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,
        [Parameter(Mandatory = $true)]
        [string[]]$Keep
    )

    try {
        $acl = Get-Acl -LiteralPath $Path
        $rules = @($acl.GetAccessRules($true, $false, [System.Security.Principal.SecurityIdentifier]))
    } catch {
        Write-Output "Couldn't read the access list of ${Path}: $($_.Exception.Message)"
        return
    }
    foreach ($rule in $rules) {
        $sid = $rule.IdentityReference.Value
        if ($Keep -notcontains $sid) {
            [void](Invoke-IcaclsBestEffort -Arguments @($Path, '/remove', "*$sid"))
        }
    }
}

function Repair-ConfigAclInheritance {
    param(
        [Parameter(Mandatory = $true)]
        [string]$RootDir
    )

    $configDir = Join-Path $RootDir 'config'
    if (-not (Test-Path -LiteralPath $configDir)) {
        return
    }

    # Pyrovision: config\ gets an explicit, protected access list instead of the install
    # folder's: a custom folder (D:\Games\Pyrovision) inherits Authenticated Users: Modify,
    # which would let any program of the user rewrite engine.conf and the commands the engine
    # runs as SYSTEM. SYSTEM and Administrators: full control; Users: read. The files inside
    # inherit from it. The engine sets the same list at each start (state_storage.cpp).
    [void](Invoke-IcaclsBestEffort -Arguments @($configDir, '/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)(F)', '*S-1-5-32-544:(OI)(CI)(F)', '*S-1-5-32-545:(OI)(CI)(RX)'))
    Remove-OtherAclEntries -Path $configDir -Keep @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-32-545')

    $configFiles = @(
        (Join-Path $configDir 'sunshine_state.json'),
        (Join-Path $configDir 'sunshine_state.json.bak'),
        (Join-Path $configDir 'vibeshine_state.json'),
        (Join-Path $configDir 'sunshine.conf'),
        (Join-Path $configDir 'engine.conf'),
        (Join-Path $configDir 'apps.json')
    )

    foreach ($path in $configFiles) {
        if (Test-Path -LiteralPath $path) {
            [void](Invoke-IcaclsBestEffort -Arguments @($path, '/inheritance:e'))
            [void](Invoke-IcaclsBestEffort -Arguments @($path, '/reset'))
        }
    }

    # Re-harden the intentionally private certificate/key directory after the
    # shared config reset. Use SIDs so this works on localized Windows builds.
    # Pyrovision: SYSTEM and Administrators only (no Users read), in one call, and every other
    # explicit entry an earlier build left (Users:(R) among them) removed.
    $credentialsDir = Join-Path $configDir 'credentials'
    if (Test-Path -LiteralPath $credentialsDir) {
        [void](Invoke-IcaclsBestEffort -Arguments @($credentialsDir, '/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)(F)', '*S-1-5-32-544:(OI)(CI)(F)'))
        Remove-OtherAclEntries -Path $credentialsDir -Keep @('S-1-5-18', 'S-1-5-32-544')
    }
}

$rootDir = Split-Path -Parent $PSScriptRoot

Repair-ConfigAclInheritance -RootDir $rootDir

$candidateConfigs = @(
    (Join-Path $rootDir 'config\engine.conf'),
    (Join-Path $rootDir 'config\sunshine.conf'),
    (Join-Path $rootDir 'sunshine.conf')
) | Select-Object -Unique

$candidateJsonFiles = @(
    (Join-Path $rootDir 'config\apps.json'),
    (Join-Path $rootDir 'apps.json'),
    (Join-Path $rootDir 'config\sunshine_state.json'),
    (Join-Path $rootDir 'config\sunshine_state.json.bak'),
    (Join-Path $rootDir 'sunshine_state.json'),
    (Join-Path $rootDir 'sunshine_state.json.bak'),
    (Join-Path $rootDir 'config\vibeshine_state.json'),
    (Join-Path $rootDir 'vibeshine_state.json')
) | Select-Object -Unique

$changedAny = $false
if (Update-SunshineVirtualDriverPreference -RootDir $rootDir -InstallVirtualDisplayDriver $InstallVirtualDisplayDriver) {
    Write-Output 'Updated Vibepollo Display Driver preference from installer selection.'
    $changedAny = $true
}

foreach ($configPath in $candidateConfigs) {
    if (Update-SplitFrameEncodingInConfig -ConfigPath $configPath) {
        Write-Output "Migrated nvenc_force_split_encode to nvenc_split_encode in $configPath"
        $changedAny = $true
    }
}

foreach ($jsonPath in $candidateJsonFiles) {
    if (Update-SplitFrameEncodingInJson -JsonPath $jsonPath) {
        Write-Output "Migrated nvenc_force_split_encode to nvenc_split_encode in $jsonPath"
        $changedAny = $true
    }
}

# Pyrovision: after the migrations above, which can each leave a second line (the setter on
# older installs, the split-encode rename beside an existing nvenc_split_encode).
foreach ($configPath in $candidateConfigs) {
    if (Remove-DuplicateConfigKeys -ConfigPath $configPath -Names $script:ManagedConfigKeys) {
        $changedAny = $true
    }
}

if (-not $changedAny) {
    Write-Output 'No installer config migrations were needed.'
}
