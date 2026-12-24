# Pyrovision: which virtual display and gamepad drivers, and which driver certificates, this
# product put on the PC.
#
# An uninstall removes a driver (and a certificate) only when Pyrovision Engine put it there and
# no other streaming host (Sunshine, Apollo, Vibepollo, Vibeshine) is installed: the MSI's
# uninstall conditions read the values written here (patch_custom_actions.wxs, PvOwns*).
#
#   -Action Snapshot   before the driver installs: the packages in the driver store and the
#                      certificates trusted in LocalMachine Root/TrustedPublisher right now
#   -Action Record     after them: what is present now and wasn't before is ours
#                      (Test-OursAfterInstall). -ClaimPresent 1 (the MSI's PvClaimPresent,
#                      decided by remove_conflicting_products.vbs: our own earlier install, from
#                      before these records existed, is being upgraded) claims the drivers present,
#                      never a certificate: one trusted before the snapshot may be the user's own,
#                      so it is ours only when the snapshot saw it arrive.
#   -Action Release -Names a,b   at an uninstall, after the removal was tried: forget the records of
#                      what is really gone (a removal that failed keeps its record, and so does
#                      everything when the check itself fails), and the whole key once none is left
#   -Action Tidy       at every full uninstall, after the releases: the records key when no driver
#                      or certificate record is left (the Recorded mark alone means nothing once
#                      the product is gone), then each empty key of ours up to SOFTWARE\Pyrovision.
#                      A kept driver keeps its record, so a later uninstall can still remove it.
#
# Best-effort: it never fails the install or the uninstall (always exits 0).
param(
    [Parameter(Mandatory = $true)][ValidateSet('Snapshot', 'Record', 'Release', 'Tidy')][string]$Action,
    [string]$ClaimPresent = '0',
    [string[]]$Names = @()
)

$ErrorActionPreference = 'Stop'
$keyPath = 'SOFTWARE\Pyrovision\Engine\Installer\Drivers'
# Record name => the package's INF file name in the driver store.
$drivers = [ordered]@{
    'SunshineVirtualDisplay' = 'SunshineVirtualDisplayDriver.inf'
    'SudoVDA'                = 'SudoVDA.inf'
    'VhfGamepad'             = 'PyrovisionVhfGamepad.inf'
}
# Record name => the pinned thumbprint the driver scripts trust (Assert-ExpectedDisplayPackage).
$certificates = [ordered]@{
    'SunshineVirtualDisplayCert' = '37E100B2B382866FA7CE04EE33FE53DF53AEDC6D'
    'SudoVDACert'                = '3C918FC73525AD8B1521B6DB26B71F694277CC49'
}
$transient = @('PresentBefore', 'ClaimPresent')

# The decision, one expression (the policy test evaluates it over every input).
function Test-OursAfterInstall {
    param([bool]$AlreadyOurs, [bool]$SnapshotTaken, [bool]$PresentBefore, [bool]$ClaimPresent, [bool]$IsCertificate)
    return ($AlreadyOurs -or ($SnapshotTaken -and -not $PresentBefore) -or ($ClaimPresent -and -not $IsCertificate))
}

function Open-BaseKey {
    return [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, [Microsoft.Win32.RegistryView]::Registry64)
}

function Get-PresentNames {
    $infs = @(Get-WindowsDriver -Online -All -ErrorAction Stop | ForEach-Object { [IO.Path]::GetFileName([string]$_.OriginalFileName) })
    $present = @()
    foreach ($entry in $drivers.GetEnumerator()) {
        if ($infs -icontains $entry.Value) { $present += $entry.Key }
    }
    foreach ($entry in $certificates.GetEnumerator()) {
        foreach ($storeName in @('Root', 'TrustedPublisher')) {
            $store = [Security.Cryptography.X509Certificates.X509Store]::new($storeName, 'LocalMachine')
            try {
                $store.Open([Security.Cryptography.X509Certificates.OpenFlags]::ReadOnly)
                if ($store.Certificates.Find([Security.Cryptography.X509Certificates.X509FindType]::FindByThumbprint, $entry.Value, $false).Count -gt 0) {
                    if ($present -notcontains $entry.Key) { $present += $entry.Key }
                }
            } finally {
                $store.Close()
            }
        }
    }
    return $present
}

try {
    switch ($Action) {
        'Snapshot' {
            $base = Open-BaseKey
            try {
                $key = $base.CreateSubKey($keyPath)
                try {
                    # This PC now tracks ownership: a later install never claims again, even
                    # when this one's Record fails.
                    $key.SetValue('Recorded', '1', [Microsoft.Win32.RegistryValueKind]::String)
                    # A stale snapshot from an interrupted install never stands in for this one.
                    $key.DeleteValue('PresentBefore', $false)
                    $present = @(Get-PresentNames)
                    $key.SetValue('PresentBefore', [string[]]$present, [Microsoft.Win32.RegistryValueKind]::MultiString)
                } finally {
                    $key.Dispose()
                }
            } finally {
                $base.Dispose()
            }
            Write-Output "[DriverOwnership] Present before this install: $($present -join ', ')"
        }
        'Record' {
            $base = Open-BaseKey
            try {
                $key = $base.CreateSubKey($keyPath)
                try {
                    $key.SetValue('Recorded', '1', [Microsoft.Win32.RegistryValueKind]::String)
                    # Without a snapshot (it failed) nothing new is claimed.
                    $snapshot = $key.GetValue('PresentBefore', $null)
                    $before = @($snapshot)
                    $claim = $ClaimPresent -eq '1'
                    $present = @(Get-PresentNames)
                    foreach ($name in $present) {
                        $ours = Test-OursAfterInstall -AlreadyOurs (([string]$key.GetValue($name, '')) -eq '1') `
                            -SnapshotTaken ($null -ne $snapshot) -PresentBefore ($before -contains $name) -ClaimPresent $claim `
                            -IsCertificate $certificates.Contains($name)
                        if ($ours) {
                            $key.SetValue($name, '1', [Microsoft.Win32.RegistryValueKind]::String)
                            Write-Output "[DriverOwnership] ${name}: put on this PC by Pyrovision Engine."
                        } else {
                            Write-Output "[DriverOwnership] ${name}: was on this PC before Pyrovision Engine; an uninstall leaves it."
                        }
                    }
                } finally {
                    foreach ($name in $transient) { $key.DeleteValue($name, $false) }
                    $key.Dispose()
                }
            } finally {
                $base.Dispose()
            }
        }
        'Release' {
            $base = Open-BaseKey
            try {
                $key = $base.OpenSubKey($keyPath, $true)
                if ($null -eq $key) { break }
                try {
                    # A failed look ends here (the catch below): every record stays.
                    $present = @(Get-PresentNames)
                    foreach ($name in @($Names | ForEach-Object { $_ -split ',' } | Where-Object { $_ } | ForEach-Object { $_.Trim() })) {
                        if ($present -contains $name) {
                            Write-Output "[DriverOwnership] ${name}: still on this PC, record kept."
                        } else {
                            $key.DeleteValue($name, $false)
                            Write-Output "[DriverOwnership] ${name}: removed, record dropped."
                        }
                    }
                    $left = @($key.GetValueNames() | Where-Object { $drivers.Contains($_) -or $certificates.Contains($_) })
                } finally {
                    $key.Dispose()
                }
                if ($left.Count -eq 0) {
                    $base.DeleteSubKeyTree($keyPath, $false)
                    Write-Output '[DriverOwnership] No driver records left.'
                } else {
                    Write-Output "[DriverOwnership] Kept records (drivers left on this PC): $($left -join ', ')"
                }
            } finally {
                $base.Dispose()
            }
        }
        'Tidy' {
            $base = Open-BaseKey
            try {
                $key = $base.OpenSubKey($keyPath, $false)
                if ($null -ne $key) {
                    try {
                        $left = @($key.GetValueNames() | Where-Object { $drivers.Contains($_) -or $certificates.Contains($_) })
                    } finally {
                        $key.Dispose()
                    }
                    if ($left.Count -eq 0) {
                        $base.DeleteSubKeyTree($keyPath, $false)
                        Write-Output '[DriverOwnership] No driver records left: removed the records key.'
                    }
                }
                # Deepest first; a key with anything in it stays.
                foreach ($path in @('SOFTWARE\Pyrovision\Engine\Installer\DriverSelections', 'SOFTWARE\Pyrovision\Engine\Installer',
                                    'SOFTWARE\Pyrovision\Engine', 'SOFTWARE\Pyrovision\Installer', 'SOFTWARE\Pyrovision')) {
                    $sub = $base.OpenSubKey($path, $false)
                    if ($null -eq $sub) { continue }
                    try {
                        $empty = ($sub.ValueCount -eq 0) -and ($sub.SubKeyCount -eq 0)
                    } finally {
                        $sub.Dispose()
                    }
                    if ($empty) {
                        $base.DeleteSubKey($path, $false)
                        Write-Output "[DriverOwnership] Removed the empty key HKLM\$path."
                    }
                }
            } finally {
                $base.Dispose()
            }
        }
    }
} catch {
    Write-Output "[DriverOwnership] $Action did not complete: $($_.Exception.Message)"
}
exit 0
