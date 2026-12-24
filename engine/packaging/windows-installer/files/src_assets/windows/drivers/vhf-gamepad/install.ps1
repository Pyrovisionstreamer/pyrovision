[CmdletBinding()]
param(
    [switch] $Uninstall,
    # Pyrovision (0274): this one and the AllowLocal and Consent ones do nothing. The MSI's install
    # row, which never runs, still passes them.
    [ValidateSet(0, 1)]
    [int]$DailyUnsignedPolicy = 0,
    [switch]$InstallerBestEffort,
    [ValidateSet(0, 1)]
    [int] $AllowLocalTestCertificate = 0,
    [ValidateSet(0, 1)]
    [int] $AllowLocalGamepadCertificateTrust = 0,
    [string] $ConsentCertificateThumbprint = '',
    [ValidateSet(0, 1)]
    [int] $RemoveDriverStorePackage = 0
)

$ErrorActionPreference = 'Stop'

# DRIVER_INTEROP_COMPILER_BEGIN
# Windows PowerShell 5's Add-Type uses CodeDOM's ANSI environment block and
# rejects otherwise valid environments above 65535 bytes (#610). Invoke the
# same framework compiler directly so Windows inherits the full environment.
# Keep this helper inline: the driver scripts also ship as standalone files.
function Add-DriverInteropType {
    param(
        [Parameter(Mandatory = $true)][string]$TypeDefinition,
        [string[]]$ReferencedAssemblies = @('System', 'System.Core')
    )
    # PowerShell Core compiles in-process and has no Framework csc.exe.
    if ($PSVersionTable.PSEdition -eq 'Core') {
        Add-Type @PSBoundParameters
        return
    }
    $runtime = [Runtime.InteropServices.RuntimeEnvironment]::GetRuntimeDirectory()
    $compiler = Join-Path $runtime 'csc.exe'
    $temporary = Join-Path ([IO.Path]::GetTempPath()) ('driver-interop-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $temporary -ErrorAction Stop
    try {
        $source = Join-Path $temporary 'interop.cs'
        $assembly = Join-Path $temporary 'interop.dll'
        [IO.File]::WriteAllText($source, $TypeDefinition, [Text.UTF8Encoding]::new($true))
        $compilerArguments = @('/nologo', '/noconfig', '/target:library', "/out:$assembly")
        foreach ($reference in $ReferencedAssemblies) {
            $compilerArguments += '/reference:' + (Join-Path $runtime ($reference + '.dll'))
        }
        $compilerArguments += $source
        $diagnostics = & $compiler @compilerArguments 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw "Driver interop compilation failed (exit $LASTEXITCODE): $($diagnostics -join [Environment]::NewLine)"
        }
        # Load bytes so no assembly file remains locked when the scratch is removed.
        $null = [Reflection.Assembly]::Load([IO.File]::ReadAllBytes($assembly))
    } finally {
        Remove-Item -LiteralPath $temporary -Recurse -Force -ErrorAction Stop
    }
}
# DRIVER_INTEROP_COMPILER_END


$packageFiles = @(
    'driver/PyrovisionVhfGamepad.inf',
    'driver/PyrovisionVhfGamepad.dll',
    'driver/PyrovisionVhfGamepad.cat',
    'tools/PyrovisionVhfGamepadDeviceSetup.exe',
    'manifest.json',
    'release-lock.json'
)
$manifestPayload = @(
    'driver/PyrovisionVhfGamepad.inf',
    'driver/PyrovisionVhfGamepad.dll',
    'driver/PyrovisionVhfGamepad.cat',
    'tools/PyrovisionVhfGamepadDeviceSetup.exe'
)
$localTestCertificate = 'driver/PyrovisionVhfGamepad.cer'
# Pyrovision (0274): the package has no version here. The build writes release-lock.json from the pins
# in cmake/packaging/windows_virtual_gamepad_contract.cmake; lock and manifest must agree.
$msiRequestChannel = 'msi-request-signing'

# We sign these two after the manifest was written, so it can't have their hashes. The catalog covers
# the INF and the DLL.
$downstreamSignedFiles = @(
    'driver/PyrovisionVhfGamepad.cat',
    'tools/PyrovisionVhfGamepadDeviceSetup.exe'
)
$rebootExitCode = 3010
# Pyrovision: this PC keeps a driver that isn't this one, with the same version or a newer one
$driverKeptExitCode = 10
# Pyrovision: Windows' question about the publisher got no yes
$notConfirmedExitCode = 13
$script:undoing = $false
$script:deadline = [Diagnostics.Stopwatch]::StartNew()

# DRIVER_INSTALL_SAFETY_BEGIN
# Kept inline so pinned producer packages do not need a new runtime file.
function ConvertTo-DriverComponentVersion {
    param([string]$Value)
    if ($Value -notmatch '^\d+\.\d+\.\d+\.\d+$') { throw "Unknown driver component version: '$Value'. Driver unchanged." }
    foreach ($part in $Value.Split('.')) {
        if ([uint64]$part -gt 65535) { throw "Invalid driver component version: '$Value'. Driver unchanged." }
    }
    return [version]$Value
}

function Get-InfComponentVersion {
    param([Parameter(Mandatory = $true)][string]$Path)
    $inVersion = $false
    $versions = @()
    foreach ($line in (Get-Content -LiteralPath $Path -ErrorAction Stop)) {
        $text = ($line -split ';', 2)[0].Trim()
        if ($text -match '^\[(.+)\]$') { $inVersion = $Matches[1] -ieq 'Version'; continue }
        if ($inVersion -and $text -match '^DriverVer\s*=\s*[^,]+,\s*(\S+)\s*$') {
            $versions += ConvertTo-DriverComponentVersion $Matches[1]
        }
    }
    if ($versions.Count -ne 1) { throw "Missing or ambiguous INF DriverVer: $Path. Driver unchanged." }
    return $versions[0]
}

function Test-SafeDriverInstall {
    param(
        [Parameter(Mandatory = $true)][string]$InfPath,
        [Parameter(Mandatory = $true)][string]$CatalogPath,
        [Parameter(Mandatory = $true)][string]$HardwareId,
        [string]$WarningMarker = 'VIRTUAL_DISPLAY_DRIVER_WARNING',
        [bool]$LocalTestPackage = $false,
        [bool]$AllowUntrustedLocalPackage = $false
    )
    $target = Get-InfComponentVersion $InfPath
    $infName = [IO.Path]::GetFileName($InfPath)
    # Both queries must succeed. An empty successful query means missing;
    # errors, missing active versions, and unreadable store INFs mean unknown.
    $packages = @(Get-WindowsDriver -Online -All -ErrorAction Stop | Where-Object {
        [IO.Path]::GetFileName([string]$_.OriginalFileName) -ieq $infName
    })
    $devices = @(Get-CimInstance -ClassName Win32_PnPSignedDriver -ErrorAction Stop | Where-Object {
        ([string]$_.DeviceID).StartsWith($HardwareId, [StringComparison]::OrdinalIgnoreCase) -or
        ([string]$_.HardwareID).Equals($HardwareId, [StringComparison]::OrdinalIgnoreCase)
    })
    $installed = @()
    foreach ($device in $devices) {
        # Pyrovision: a device node that has no driver, as an incomplete removal leaves it
        if ([string]::IsNullOrEmpty([string]$device.DriverVersion)) { continue }
        # CIM reports the active INF's numeric DriverVersion (not DriverDate).
        $installed += ConvertTo-DriverComponentVersion ([string]$device.DriverVersion)
    }
    foreach ($package in $packages) {
        $path = [string]$package.OriginalFileName
        if (-not [IO.Path]::IsPathRooted($path)) {
            if ([string]$package.Driver -notmatch '^oem\d+\.inf$') {
                throw 'Unknown published INF identity. Driver unchanged.'
            }
            $path = Join-Path (Join-Path $env:windir 'INF') ([string]$package.Driver)
        }
        $installed += Get-InfComponentVersion $path
    }
    if (@($installed | Where-Object { $_ -ge $target }).Count -gt 0) {
        Write-Host "Driver component $target skipped: an equal or newer active/Driver Store component exists; installed driver retained."
        return $false
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $CatalogPath -ErrorAction Stop
    $signer = $signature.SignerCertificate
    if ($null -eq $signer -or ($signature.Status -ne 'Valid' -and
        (-not ($LocalTestPackage -and $AllowUntrustedLocalPackage -and
            [string]$signature.Status -in @('NotTrusted', 'UnknownError'))))) {
        throw "$WarningMarker`: Driver component $target is missing or newer, but its catalog is unsigned or not trusted by Windows. Installed driver retained. Catalog signature status: $($signature.Status); detail: $($signature.StatusMessage). Windows requires deliberate trust/security setup before this local driver can be used; manual security review is required. Self-signed artifacts require existing Windows trust or independent validation and informed exact-certificate recipient consent; platform security policy may still reject the driver. This installer changes local certificate trust only after independent package validation and exact-certificate recipient consent. It never changes Secure Boot or enables test signing."
    }
    return $true
}
# DRIVER_INSTALL_SAFETY_END

function Write-DriverMessage {
    param([Parameter(Mandatory = $true)][string] $Message)
    Write-Host "[PyrovisionVhfGamepad] $Message"
}

function Assert-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Run this script from an elevated Administrator session because it changes PnP devices and the Driver Store.'
    }
}

function Assert-File {
    param([Parameter(Mandatory = $true)][string] $Path)

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "[PyrovisionVhfGamepad] Required package artifact is missing: $Path"
    }
    if ((Get-Item -LiteralPath $Path).Length -le 0) {
        throw "[PyrovisionVhfGamepad] Required package artifact is empty: $Path"
    }
}

function Get-Sha256 {
    param([Parameter(Mandatory = $true)][string] $Path)

    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $hasher = [System.Security.Cryptography.SHA256]::Create()
        try {
            return ([System.BitConverter]::ToString($hasher.ComputeHash($stream))).Replace('-', '').ToLowerInvariant()
        } finally {
            $hasher.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

function Assert-ExactList {
    param(
        [Parameter(Mandatory = $true)][AllowEmptyCollection()][object[]] $Actual,
        [Parameter(Mandatory = $true)][AllowEmptyCollection()][object[]] $Expected,
        [Parameter(Mandatory = $true)][string] $Name
    )

    $actualText = @($Actual | ForEach-Object { [string] $_ }) -join "`n"
    $expectedText = @($Expected | ForEach-Object { [string] $_ }) -join "`n"
    if ($actualText -cne $expectedText) {
        throw "[PyrovisionVhfGamepad] $Name does not match.`nExpected:`n$expectedText`nActual:`n$actualText"
    }
}

# PYROVISION_SIGNER_BEGIN
# Pyrovision: the signer of the drivers we install, the one the Host pins for its updates
# (release_install.rs, SIGNER). Its certificates last three days: the profile's EKU is what
# stays the same, and only a timestamp keeps a signature valid. Nothing here asks online whether the
# certificate was revoked.
$pyrovisionOrganization = 'Pyrovision Inc.'
$pyrovisionProfileEku = '1.3.6.1.4.1.311.97.521502538.634812374.330071205.283191661'
function Assert-PyrovisionSignature {
    param([Parameter(Mandatory = $true)][string]$Path)
    $name = [IO.Path]::GetFileName($Path)
    $signature = Get-AuthenticodeSignature -LiteralPath $Path -ErrorAction Stop
    $certificate = $signature.SignerCertificate
    if ([string]$signature.Status -ne 'Valid' -or !$certificate) { throw "$name has no signature that Windows accepts (status: $($signature.Status))." }
    if (!$signature.TimeStamperCertificate) { throw "The signature of $name has no timestamp." }
    # From the certificate itself: PowerShell's EnhancedKeyUsageList can include the store's own additions.
    $ekus = @($certificate.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.37' } | ForEach-Object { $_.EnhancedKeyUsages } | ForEach-Object { $_.Value })
    # Code signing, Artifact Signing's public trust, our certificate profile
    foreach ($eku in @('1.3.6.1.5.5.7.3.3', '1.3.6.1.4.1.311.97.1.0', $pyrovisionProfileEku)) {
        if ($ekus -notcontains $eku) { throw "$name is not signed with Pyrovision's certificate profile (no EKU $eku)." }
    }
    $lines = $certificate.SubjectName.Decode([Security.Cryptography.X509Certificates.X500DistinguishedNameFlags]::UseNewLines) -split '\r?\n'
    $organizations = @($lines | Where-Object { $_ -match '^\s*O=' } | ForEach-Object { $_.Trim() })
    if ($organizations.Count -ne 1 -or $organizations[0] -cne "O=$pyrovisionOrganization") { throw "$name is signed by another organization." }
    return $certificate
}
# PYROVISION_SIGNER_END

function Get-RequiredStringProperty {
    param(
        [Parameter(Mandatory = $true)] $Object,
        [Parameter(Mandatory = $true)][string] $Name,
        [Parameter(Mandatory = $true)][string] $Context
    )

    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property -or [string]::IsNullOrWhiteSpace([string] $property.Value)) {
        throw "[PyrovisionVhfGamepad] $Context lacks required '$Name'."
    }
    return [string] $property.Value
}

function Assert-ReleaseLock {
    param(
        [Parameter(Mandatory = $true)][string] $Root,
        [Parameter(Mandatory = $true)] $Manifest
    )

    $lockPath = Join-Path $Root 'release-lock.json'
    Assert-File -Path $lockPath
    $lock = Get-Content -LiteralPath $lockPath -Raw | ConvertFrom-Json
    if ($null -eq $lock -or $lock.schema_version -ne 2) {
        throw "[PyrovisionVhfGamepad] Release lock is incomplete or unsupported: $lockPath"
    }
    $sourceRevision = Get-RequiredStringProperty -Object $lock -Name 'source_revision' -Context 'Release lock'
    $driverVer = Get-RequiredStringProperty -Object $lock -Name 'driver_ver' -Context 'Release lock'
    $manifestSha256 = Get-RequiredStringProperty -Object $lock -Name 'manifest_sha256' -Context 'Release lock'
    if ($lock.channel -cne 'production' -or
        $lock.signing_channel -cne $msiRequestChannel -or
        (@($lock.signed_downstream) -join ',') -cne ($downstreamSignedFiles -join ',') -or
        $sourceRevision -ine $Manifest.source_revision -or
        $driverVer -cne $Manifest.driver_ver -or
        [uint16] $lock.protocol_version -ne [uint16] $Manifest.protocol_version -or
        $manifestSha256 -ine (Get-Sha256 -Path (Join-Path $Root 'manifest.json'))) {
        throw '[PyrovisionVhfGamepad] Release lock does not describe this VHF package.'
    }
    foreach ($entry in @($Manifest.files)) {
        $property = $lock.producer_payload_sha256.PSObject.Properties[[string] $entry.path]
        if ($null -eq $property -or [string] $property.Value -cne [string] $entry.sha256) {
            throw "[PyrovisionVhfGamepad] Release lock payload hash mismatch for '$($entry.path)'."
        }
    }
    foreach ($name in @('install.ps1', 'cleanup.ps1')) {
        $property = $lock.installer_script_sha256.PSObject.Properties[$name]
        if ($null -eq $property -or [string] $property.Value -cne (Get-Sha256 -Path (Join-Path $Root $name))) {
            throw "[PyrovisionVhfGamepad] Release lock installer-script hash mismatch for '$name'."
        }
    }
}

function Get-ManifestEntry {
    param(
        [Parameter(Mandatory = $true)] $Manifest,
        [Parameter(Mandatory = $true)][string] $RelativePath
    )

    $entry = @($Manifest.files | Where-Object { $_.path -eq $RelativePath })
    if ($entry.Count -ne 1 -or [string]::IsNullOrWhiteSpace($entry[0].sha256) -or
        $entry[0].sha256 -notmatch '^[0-9a-fA-F]{64}$') {
        throw "[PyrovisionVhfGamepad] Manifest lacks one valid SHA-256 for '$RelativePath'."
    }
    return $entry[0]
}

function Assert-ManifestHash {
    param(
        [Parameter(Mandatory = $true)] $Manifest,
        [Parameter(Mandatory = $true)][string] $Root,
        [Parameter(Mandatory = $true)][string] $RelativePath
    )

    $entry = Get-ManifestEntry -Manifest $Manifest -RelativePath $RelativePath
    $path = Join-Path $Root ($RelativePath -replace '/', '\\')
    Assert-File -Path $path
    $actual = Get-Sha256 -Path $path
    if ($actual -ne $entry.sha256.ToLowerInvariant()) {
        throw "[PyrovisionVhfGamepad] Manifest hash mismatch for '$RelativePath'."
    }
}

function Assert-ManifestPayloadContract {
    param(
        [Parameter(Mandatory = $true)] $Manifest,
        [Parameter(Mandatory = $true)][string] $Root
    )

    $expectedPayload = @($manifestPayload)
    if ([string] $Manifest.signing.channel -eq 'self-signed-local-test') {
        $expectedPayload += $localTestCertificate
    }
    Assert-ExactList `
        -Actual @($Manifest.files | ForEach-Object { [string] $_.path } | Sort-Object) `
        -Expected @($expectedPayload | Sort-Object) `
        -Name 'manifest file list'

    # manifest.json cannot hash itself: it is metadata written after the
    # immutable payload hashes are known. Hash-check every channel-owned file.
    $signedDownstream = [string] $Manifest.signing.channel -eq $msiRequestChannel
    foreach ($relativePath in $expectedPayload) {
        if ($signedDownstream -and $downstreamSignedFiles -contains $relativePath) {
            # Re-signed after this manifest was written, so the recorded hash
            # is expected not to match. Its signature is checked below.
            continue
        }
        Assert-ManifestHash -Manifest $Manifest -Root $Root -RelativePath $relativePath
    }
}

function Initialize-LocalGamepadTrustValidation {
    if ('VhfLocalTrustValidation' -as [type]) { return }
    Add-DriverInteropType -ReferencedAssemblies @('System', 'System.Core', 'System.Security') -TypeDefinition @"
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography.Pkcs;
public static class VhfLocalTrustValidation {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct FileInfo {
        public uint Size; [MarshalAs(UnmanagedType.LPWStr)] public string Path; public IntPtr File, Subject;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct TrustData {
        public uint Size; public IntPtr Callback, Sip; public uint UI, Revocation, Choice;
        public IntPtr File; public uint StateAction; public IntPtr StateData;
        public IntPtr Url; public uint Flags, Context; public IntPtr SignatureSettings;
    }
    [DllImport("wintrust.dll", ExactSpelling=true, CharSet=CharSet.Unicode)]
    static extern int WinVerifyTrust(IntPtr window, ref Guid action, ref TrustData data);
    [DllImport("wintrust.dll", ExactSpelling=true, CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr CryptCATOpen(string path, uint flags, IntPtr provider, uint version, uint encoding);
    [DllImport("wintrust.dll", SetLastError=true)] static extern bool CryptCATClose(IntPtr catalog);
    [DllImport("wintrust.dll", SetLastError=true)] static extern IntPtr CryptCATEnumerateMember(IntPtr catalog, IntPtr previous);
    [DllImport("wintrust.dll", ExactSpelling=true, CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool CryptCATAdminAcquireContext2(out IntPtr context, IntPtr subsystem, string algorithm, IntPtr policy, uint flags);
    [DllImport("wintrust.dll", SetLastError=true)]
    static extern bool CryptCATAdminCalcHashFromFileHandle2(IntPtr context, IntPtr file, ref uint length, byte[] hash, uint flags);
    [DllImport("wintrust.dll", SetLastError=true)] static extern bool CryptCATAdminReleaseContext(IntPtr context, uint flags);
    [StructLayout(LayoutKind.Sequential)] struct MemberHead { public uint Size; public IntPtr Tag, FileName; }
    static void CheckCms(byte[] encoded, string expectedThumbprint) {
        var cms = new SignedCms(); cms.Decode(encoded);
        if (cms.SignerInfos.Count != 1 || cms.SignerInfos[0].Certificate == null ||
            !String.Equals(cms.SignerInfos[0].Certificate.Thumbprint, expectedThumbprint, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Package CMS signer is not the exact consent certificate.");
        cms.CheckSignature(true); // Cryptographic verification; no chain trust is granted.
    }
    static byte[] PeCms(string path) {
        byte[] bytes=File.ReadAllBytes(path);
        if (bytes.Length<64 || BitConverter.ToUInt16(bytes,0)!=0x5a4d) throw new InvalidOperationException("Invalid signed PE file.");
        int pe=BitConverter.ToInt32(bytes,0x3c);
        if (pe<0 || pe>bytes.Length-160 || BitConverter.ToUInt32(bytes,pe)!=0x4550) throw new InvalidOperationException("Invalid PE header.");
        int optional=pe+24; ushort magic=BitConverter.ToUInt16(bytes,optional);
        int directories=magic==0x20b ? optional+112 : magic==0x10b ? optional+96 : -1;
        if (directories<0 || directories>bytes.Length-40) throw new InvalidOperationException("Invalid PE directories.");
        uint offset=BitConverter.ToUInt32(bytes,directories+32), size=BitConverter.ToUInt32(bytes,directories+36);
        if (offset>bytes.Length-8 || size<8 || (ulong)offset+size>(ulong)bytes.Length) throw new InvalidOperationException("Missing PE signature.");
        uint length=BitConverter.ToUInt32(bytes,(int)offset);
        if (length<8 || length>size || BitConverter.ToUInt16(bytes,(int)offset+6)!=2 || ((length+7u)&~7u)!=size)
            throw new InvalidOperationException("Unsupported or ambiguous PE signatures.");
        byte[] encoded=new byte[length-8]; Buffer.BlockCopy(bytes,(int)offset+8,encoded,0,encoded.Length); return encoded;
    }
    static void CheckWindowsSignature(string path) {
        var file=new FileInfo { Size=(uint)Marshal.SizeOf(typeof(FileInfo)), Path=path };
        IntPtr pointer=Marshal.AllocHGlobal(Marshal.SizeOf(typeof(FileInfo)));
        try {
            Marshal.StructureToPtr(file,pointer,false);
            var data=new TrustData { Size=(uint)Marshal.SizeOf(typeof(TrustData)), UI=2, Choice=1, File=pointer, StateAction=1, Flags=0x1010 };
            Guid action=new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");
            try {
                int status=WinVerifyTrust(new IntPtr(-1),ref action,ref data);
                if (status!=0 && unchecked((uint)status)!=0x800B0109u)
                    throw new InvalidOperationException("Windows signature integrity/chain validation failed: 0x"+unchecked((uint)status).ToString("X8"));
            } finally { data.StateAction=2; WinVerifyTrust(new IntPtr(-1),ref action,ref data); }
        } finally { Marshal.DestroyStructure(pointer,typeof(FileInfo)); Marshal.FreeHGlobal(pointer); }
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct CatalogInfo {
        public uint Size, Version;
        [MarshalAs(UnmanagedType.LPWStr)] public string Catalog, Tag, Member;
        public IntPtr File, Hash; public uint HashLength; public IntPtr CatalogContext, Admin;
    }
    static bool CheckCatalogMember(string catalog, string path, string tag, string algorithm) {
        IntPtr context;
        if (!CryptCATAdminAcquireContext2(out context,IntPtr.Zero,algorithm,IntPtr.Zero,0)) throw new InvalidOperationException("Catalog hash context unavailable.");
        try {
            using(var stream=File.Open(path,FileMode.Open,FileAccess.Read,FileShare.Read)) {
                uint length=0; IntPtr file=stream.SafeFileHandle.DangerousGetHandle();
                if (!CryptCATAdminCalcHashFromFileHandle2(context,file,ref length,null,0) || length==0) throw new InvalidOperationException("Catalog member hash unavailable.");
                byte[] hash=new byte[length];
                if (!CryptCATAdminCalcHashFromFileHandle2(context,file,ref length,hash,0)) throw new InvalidOperationException("Catalog member hash failed.");
                var pinned=GCHandle.Alloc(hash,GCHandleType.Pinned);
                IntPtr pointer=Marshal.AllocHGlobal(Marshal.SizeOf(typeof(CatalogInfo)));
                try {
                    var info=new CatalogInfo { Size=(uint)Marshal.SizeOf(typeof(CatalogInfo)), Catalog=Path.GetFullPath(catalog), Tag=tag,
                        Member=Path.GetFullPath(path), File=file, Hash=pinned.AddrOfPinnedObject(), HashLength=length, Admin=context };
                    Marshal.StructureToPtr(info,pointer,false);
                    var data=new TrustData { Size=(uint)Marshal.SizeOf(typeof(TrustData)), UI=2, Choice=2, File=pointer, StateAction=1, Flags=0x1010 };
                    Guid action=new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");
                    try {
                        int status=WinVerifyTrust(new IntPtr(-1),ref action,ref data);
                        return status==0 || unchecked((uint)status)==0x800B0109u;
                    } finally { data.StateAction=2; WinVerifyTrust(new IntPtr(-1),ref action,ref data); }
                } finally { Marshal.DestroyStructure(pointer,typeof(CatalogInfo)); Marshal.FreeHGlobal(pointer); pinned.Free(); }
            }
        } finally { CryptCATAdminReleaseContext(context,0); }
    }
    public static void VerifyCatalog(string catalog, string thumbprint, string[] memberFiles) {
        CheckCms(File.ReadAllBytes(catalog),thumbprint); CheckWindowsSignature(catalog);
        IntPtr handle=CryptCATOpen(catalog,0,IntPtr.Zero,0x200,0);
        if(handle==new IntPtr(-1) || handle==IntPtr.Zero) throw new InvalidOperationException("Cannot open driver catalog.");
        try {
            var tags=new System.Collections.Generic.List<string>();
            IntPtr member=IntPtr.Zero;
            while((member=CryptCATEnumerateMember(handle,member))!=IntPtr.Zero) {
                var entry=(MemberHead)Marshal.PtrToStructure(member,typeof(MemberHead));
                tags.Add(Marshal.PtrToStringUni(entry.Tag));
            }
            foreach(string path in memberFiles) {
                bool verified=false;
                foreach(string tag in tags) {
                    if (CheckCatalogMember(catalog,path,tag,"SHA256") || CheckCatalogMember(catalog,path,tag,"SHA1")) { verified=true; break; }
                }
                if (!verified) throw new InvalidOperationException("Driver file is not authenticated by this catalog: "+path);
            }
        } finally { CryptCATClose(handle); }
    }
    public static void VerifyTool(string tool, string thumbprint) { CheckCms(PeCms(tool),thumbprint); CheckWindowsSignature(tool); }
    public static void Verify(string catalog, string tool, string thumbprint, string[] memberFiles) {
        VerifyCatalog(catalog,thumbprint,memberFiles);
        VerifyTool(tool,thumbprint);
    }
}
"@
}

# The manifest, the lock and the setup tool: what an uninstall needs too.
function Get-PackageManifest {
    param([Parameter(Mandatory = $true)][string] $Root)

    foreach ($relativePath in $packageFiles) {
        Assert-File -Path (Join-Path $Root $relativePath)
    }
    $manifestPath = Join-Path $Root 'manifest.json'
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    if ($null -eq $manifest -or $manifest.schema_version -ne 1 -or $manifest.platform -ne 'x64' -or
        [string]::IsNullOrWhiteSpace($manifest.source_revision) -or
        [string]::IsNullOrWhiteSpace($manifest.driver_ver) -or
        [uint16] $manifest.protocol_version -eq 0 -or
        $null -eq $manifest.files -or $null -eq $manifest.signing) {
        throw "[PyrovisionVhfGamepad] Manifest is incomplete or unsupported: $manifestPath"
    }
    if ($manifest.signing.channel -cne $msiRequestChannel -or
        (@($manifest.signing.signed_downstream) -join "`n") -cne ($downstreamSignedFiles -join "`n")) {
        throw '[PyrovisionVhfGamepad] The manifest is not one of a release that we sign.'
    }
    Assert-ReleaseLock -Root $Root -Manifest $manifest
    $null = Assert-PyrovisionSignature -Path (Join-Path $Root 'tools/PyrovisionVhfGamepadDeviceSetup.exe')
    return $manifest
}

function Assert-DriverPackage {
    param([Parameter(Mandatory = $true)][string] $Root)

    $manifest = Get-PackageManifest -Root $Root
    Assert-ManifestPayloadContract -Manifest $manifest -Root $Root
    $infPath = Join-Path $Root 'driver/PyrovisionVhfGamepad.inf'
    $catalogPath = Join-Path $Root 'driver/PyrovisionVhfGamepad.cat'
    $signer = Assert-PyrovisionSignature -Path $catalogPath
    Initialize-LocalGamepadTrustValidation
    [VhfLocalTrustValidation]::VerifyCatalog($catalogPath, $signer.Thumbprint, @($infPath, (Join-Path $Root 'driver/PyrovisionVhfGamepad.dll')))
    return $infPath
}

function Resolve-SystemToolPath {
    param([Parameter(Mandatory = $true)][string] $ToolName)

    $systemRoot = if ([string]::IsNullOrWhiteSpace($env:SystemRoot)) { 'C:\Windows' } else { $env:SystemRoot }
    foreach ($candidate in @(
        (Join-Path $systemRoot "Sysnative\$ToolName"),
        (Join-Path $systemRoot "System32\$ToolName"),
        (Join-Path $systemRoot "SysWOW64\$ToolName")
    )) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return $candidate
        }
    }

    return Join-Path $systemRoot "System32\$ToolName"
}

# Pyrovision: pnputil's codes for a publisher nobody trusted, and for Cancel. No answer in time counts as no.
function Test-NotConfirmed([string]$Message) {
    # SetupAPI.h ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED and ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED, the same
    # two as an HRESULT, then WinError.h ERROR_CANCELLED as an HRESULT and as it is
    $codes = @(-536870334, -536870333, -2146500030, -2146500029, -2147023673, 1223)
    $code = if ($Message -match 'failed with exit code (-?\d+)') { [int]$Matches[1] } else { 0 }
    return $code -in $codes -or $Message -match 'timed out after'
}

# Pyrovision: the Host ends this script after 600 s. Stop before that, so that the undo can run.
function Limit-StepSeconds([int]$Seconds) {
    if ($script:undoing) { return $Seconds }
    return [int][Math]::Max(1, [Math]::Min($Seconds, 540 - $script:deadline.Elapsed.TotalSeconds))
}

# Runs a program with its output on this console. 0 seconds means no limit.
function Invoke-DriverProgram {
    param(
        [Parameter(Mandatory = $true)][string] $Path,
        [Parameter(Mandatory = $true)][string[]] $Arguments,
        [int] $TimeoutSeconds = 0
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Path
    $startInfo.Arguments = @($Arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    $startInfo.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::Start($startInfo)
    try {
        if ($TimeoutSeconds -gt 0) {
            $limit = Limit-StepSeconds $TimeoutSeconds
            if (-not $process.WaitForExit($limit * 1000)) {
                try { $process.Kill() } catch { $null = $_ }
                throw "[PyrovisionVhfGamepad] $([IO.Path]::GetFileName($Path)) $($Arguments[0]) timed out after $limit seconds."
            }
        } else {
            $process.WaitForExit()
        }
        return $process.ExitCode
    } finally {
        $process.Dispose()
    }
}

function Invoke-PnpUtil {
    param(
        [Parameter(Mandatory = $true)][string[]] $Arguments,
        [int[]] $AllowedExitCodes = @(0, 3010)
    )

    $pnputil = Resolve-SystemToolPath -ToolName 'pnputil.exe'
    Assert-File -Path $pnputil
    # Adding a driver can wait for the user's answer.
    $exitCode = Invoke-DriverProgram -Path $pnputil -Arguments $Arguments -TimeoutSeconds $(if ($Arguments[0] -eq '/add-driver') { 300 } else { 0 })
    if ($exitCode -notin $AllowedExitCodes) {
        throw "[PyrovisionVhfGamepad] pnputil failed with exit code $exitCode."
    }
    return $exitCode
}

function Get-OwnedPackageNames {
    if ($null -eq (Get-Command Get-WindowsDriver -ErrorAction SilentlyContinue)) {
        throw '[PyrovisionVhfGamepad] Get-WindowsDriver is unavailable; refusing to guess Driver Store package names.'
    }
    # OriginalFileName is a full path in the Driver Store; Driver is the published oemNN.inf.
    foreach ($package in @(Get-WindowsDriver -Online -All -ErrorAction Stop)) {
        if (([string] $package.OriginalFileName -split '[\\/]')[-1] -ieq 'PyrovisionVhfGamepad.inf' -and
            [string] $package.Driver -match '^oem\d+\.inf$') {
            [string] $package.Driver
        }
    }
}

function Remove-DriverStorePackage {
    param([string[]] $Keep = @())

    $rebootRequired = $false
    foreach ($name in @(Get-OwnedPackageNames)) {
        if ($Keep -contains $name) { continue }
        Write-DriverMessage "Removing owned Driver Store package $name."
        $exitCode = Invoke-PnpUtil -Arguments @('/delete-driver', $name, '/uninstall')
        $rebootRequired = $rebootRequired -or ($exitCode -eq $rebootExitCode)
    }
    return $rebootRequired
}

function Test-SourceDevicePresent {
    return @(Get-CimInstance -ClassName Win32_PnPEntity -ErrorAction Stop | Where-Object {
        ([string] $_.PNPDeviceID).StartsWith('ROOT\PYROVISIONVIRTUALGAMEPAD\', [System.StringComparison]::OrdinalIgnoreCase)
    }).Count -gt 0
}

# Whether this package drives the device: it is in the Driver Store, and the device has its version.
function Test-PackagedDriverInUse {
    $infPath = Join-Path $PSScriptRoot 'driver/PyrovisionVhfGamepad.inf'
    $stored = $false
    foreach ($package in @(Get-WindowsDriver -Online -All -ErrorAction Stop)) {
        $folder, $name = [string] $package.OriginalFileName -split '[\\/](?=[^\\/]*$)'
        if ($name -ine 'PyrovisionVhfGamepad.inf') { continue }
        $changed = @('PyrovisionVhfGamepad.cat', 'PyrovisionVhfGamepad.dll' | Where-Object {
            $file = Join-Path $folder $_
            -not (Test-Path -LiteralPath $file -PathType Leaf) -or
                (Get-Sha256 $file) -ne (Get-Sha256 (Join-Path (Join-Path $PSScriptRoot 'driver') $_))
        })
        if (-not $changed) { $stored = $true }
    }
    $target = [string](Get-InfComponentVersion $infPath)
    return $stored -and @(Get-CimInstance -ClassName Win32_PnPSignedDriver -ErrorAction Stop | Where-Object {
        ([string] $_.DeviceID).StartsWith('ROOT\PYROVISIONVIRTUALGAMEPAD\', [System.StringComparison]::OrdinalIgnoreCase) -and
            [string] $_.DriverVersion -eq $target
    }).Count -gt 0
}

function Invoke-SetupTool {
    param([Parameter(Mandatory = $true)][string[]] $Arguments)

    $exitCode = Invoke-DriverProgram -Path (Join-Path $PSScriptRoot 'tools/PyrovisionVhfGamepadDeviceSetup.exe') -Arguments $Arguments -TimeoutSeconds $(if ($Arguments[0] -eq 'install') { 300 } else { 0 })
    if ($exitCode -ne 0 -and $exitCode -ne $rebootExitCode) {
        throw "[PyrovisionVhfGamepad] Root-device setup '$($Arguments[0])' failed with exit code $exitCode."
    }
    return $exitCode
}

function Install-DriverPackage {
    Assert-Administrator
    $deviceBefore = Test-SourceDevicePresent
    # A package without its device is what an incomplete removal leaves: set the device up again.
    if (-not (Test-SafeDriverInstall -InfPath (Join-Path $PSScriptRoot 'driver/PyrovisionVhfGamepad.inf') -CatalogPath (Join-Path $PSScriptRoot 'driver/PyrovisionVhfGamepad.cat') -HardwareId 'ROOT\PYROVISIONVIRTUALGAMEPAD' -WarningMarker 'VIRTUAL_GAMEPAD_DRIVER_WARNING') -and $deviceBefore) {
        if (Test-PackagedDriverInUse) { return 0 }
        Write-DriverMessage 'VIRTUAL_GAMEPAD_DRIVER_KEPT: Another virtual gamepad driver with the same version or a newer one stays; this one was not installed.'
        return $driverKeptExitCode
    }
    $infPath = Assert-DriverPackage -Root $PSScriptRoot
    $packagesBefore = @(Get-OwnedPackageNames)
    try {
        # No certificate goes into Root or TrustedPublisher, so Windows asks whether to install this
        # publisher's driver. The setup tool of this release lets Windows ask as well (install flags 0).
        $pnputilExitCode = Invoke-PnpUtil -Arguments @('/add-driver', $infPath)
        $setupExitCode = Invoke-SetupTool -Arguments @('install', '--inf', $infPath)
        # The device's record can lag behind the setup tool.
        for ($try = 0; $setupExitCode -eq 0 -and $try -lt 40 -and -not (Test-PackagedDriverInUse); $try++) { Start-Sleep -Milliseconds 250 }
        if ($setupExitCode -eq 0 -and $try -eq 40) { throw '[PyrovisionVhfGamepad] The virtual gamepad device does not run this driver.' }
    } catch {
        $failure = $_
        $script:undoing = $true
        try {
            if (-not $deviceBefore -and (Test-SourceDevicePresent)) { $null = Invoke-SetupTool -Arguments @('remove') }
            $null = Remove-DriverStorePackage -Keep $packagesBefore
            # Windows binds the device to the older package again.
            if ($deviceBefore) { $null = Invoke-PnpUtil -Arguments @('/scan-devices') }
        } catch {
            Write-DriverMessage "VIRTUAL_GAMEPAD_DRIVER_WARNING: The failed install left parts of the driver: $($_.Exception.Message)"
        }
        if (Test-NotConfirmed $failure.Exception.Message) {
            Write-DriverMessage $failure.Exception.Message
            return $notConfirmedExitCode
        }
        throw $failure
    }
    # The setup tool's zero exit code is a stronger result than PnPUtil's
    # advisory 3010: it has reloaded the exact owned source node, opened its
    # private interface, completed the versioned query handshake, and (when
    # PnP requested a restart) attested the selected DriverVer. Do not request
    # a reboot that Windows no longer needs just because the initial Driver
    # Store staging step asked for one.
    if ($setupExitCode -eq 0) {
        if ($pnputilExitCode -eq $rebootExitCode) {
            Write-DriverMessage 'Windows requested restart while staging the package, but the VHF source device is live now.'
        }
        Write-DriverMessage 'Installed and verified the VHF source device.'
        return 0
    }
    Write-DriverMessage 'VIRTUAL_GAMEPAD_RESTART_REQUIRED'
    return $rebootExitCode
}

function Uninstall-DriverPackage {
    Assert-Administrator
    $null = Get-PackageManifest -Root $PSScriptRoot
    $setupExitCode = Invoke-SetupTool -Arguments @('remove')
    $driverStoreRebootRequired = $false
    if ($RemoveDriverStorePackage -ne 0) {
        $driverStoreRebootRequired = Remove-DriverStorePackage
    }
    if ($setupExitCode -eq $rebootExitCode -or $driverStoreRebootRequired) {
        Write-DriverMessage 'VIRTUAL_GAMEPAD_RESTART_REQUIRED'
        return $rebootExitCode
    }
    Write-DriverMessage 'Removed only our VHF source devices.'
    return 0
}

try {
    $exitCode = if ($Uninstall) { Uninstall-DriverPackage } else { Install-DriverPackage }
    if ($exitCode -in @($rebootExitCode, $driverKeptExitCode, $notConfirmedExitCode) -and $InstallerBestEffort) {
        exit 0
    }
    exit $exitCode
} catch {
    $message = $_.Exception.Message
    if ($InstallerBestEffort) {
        Write-DriverMessage "VIRTUAL_GAMEPAD_DRIVER_WARNING: $message"
        exit 0
    }
    Write-Error "[PyrovisionVhfGamepad] $message" -ErrorAction Continue
    exit 1
}
