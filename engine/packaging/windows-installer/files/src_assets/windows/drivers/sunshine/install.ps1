param(
    [switch]$Uninstall,
    [switch]$ValidateOnly,
    [switch]$AllowUnsignedCatalogForValidation,
    [switch]$RegisterVulkanLayerOnly,
    [switch]$UnregisterVulkanLayerOnly,
    [ValidateSet(0, 1)]
    [int]$DailyUnsignedPolicy = 0,
    [switch]$InstallerBestEffort,
    # Pyrovision: at -Uninstall, remove the certificate only when it is '1' (the MSI passes
    # PvOwnsSunshineVddCert: this product added it). A hand run keeps upstream's removal.
    [string]$CertificateOwned = '1',
    # Pyrovision: at an install, 1 when both the driver that is here and its certificate are recorded as
    # ours (driver-ownership.ps1). Once the device runs this driver, both go.
    [ValidateSet(0, 1)]
    [int]$RemoveReplaced = 0
)

$ErrorActionPreference = 'Stop'
$scriptDir = Split-Path -Parent $PSCommandPath
$hardwareId = 'Root\SunshineVirtualDisplay'
$classGuid = '{4D36E968-E325-11CE-BFC1-08002BE10318}'
$deviceGroupId = 'SunshineVirtualDisplayGroup'
$nefConc = Join-Path $scriptDir 'nefconc.exe'
$infPath = Join-Path $scriptDir 'SunshineVirtualDisplayDriver.inf'
$dllPath = Join-Path $scriptDir 'SunshineVirtualDisplayDriver.dll'
$catPath = Join-Path $scriptDir 'SunshineVirtualDisplayDriver.cat'
$certPath = Join-Path $scriptDir 'SunshineVirtualDisplayDriver.cer'
$probePath = Join-Path $scriptDir 'virtualdisplay_probe.exe'
# Pyrovision: the programs this script runs, as the pinned releases have them
$toolHashes = @{
    'nefconc.exe' = '99ED0D588A1EB7C4306AC59AA5BC47F7458FB70D2870957829962203C7FB989D'
    'virtualdisplay_probe.exe' = '74C1F9A3204CD372CDDD09449EE7AA9183959D890F81D6279CD05621BE09A63C'
}
$vulkanLayerDir = Join-Path $scriptDir 'vulkan-layer'
$vulkanLayerDllPath = Join-Path $vulkanLayerDir 'VkLayer_sunshine_hdr.dll'
$vulkanLayerJsonPath = Join-Path $vulkanLayerDir 'VkLayer_sunshine_hdr.json'
$vulkanLayers = @(
    @{ View = [Microsoft.Win32.RegistryView]::Registry64; Manifest = $vulkanLayerJsonPath; Dll = $vulkanLayerDllPath; Machine = 0x8664 },
    @{ View = [Microsoft.Win32.RegistryView]::Registry32; Manifest = (Join-Path $vulkanLayerDir 'VkLayer_sunshine_hdr_x86.json'); Dll = (Join-Path $vulkanLayerDir 'VkLayer_sunshine_hdr_x86.dll'); Machine = 0x014c }
)
$vulkanImplicitLayersSubKey = 'SOFTWARE\Khronos\Vulkan\ImplicitLayers'
$userModeDriversSid = 'S-1-5-84-0-0-0-0-0'
# Sticky for this invocation: an old active driver passing a probe cannot
# make changes which Windows deferred until reboot effective.
$script:rebootRequired = $false
$script:apolloServiceWasRunning = $false
$script:virtualDisplayBrokerWasRunning = $false
$script:controlDeviceAccessDenied = $false
$script:packagesBefore = $null
$script:deviceBefore = $false
$script:disabledBefore = $false
$script:notConfirmed = $false
$script:undoing = $false
$script:deadline = [Diagnostics.Stopwatch]::StartNew()
# Pyrovision: this PC keeps a driver that isn't this one, with the same version or a newer one
$driverKeptExitCode = 10
# Pyrovision: Windows' question about the publisher got no yes
$notConfirmedExitCode = 13

trap {
    $failure = $_
    try {
        Undo-FailedDriverInstall
    } catch {
        Write-Warning "[SunshineVirtualDisplay] The failed install left parts of the driver: $($_.Exception.Message)"
    }
    if ($script:rebootRequired) {
        Write-DriverRestartRequired
    }
    try {
        Start-VirtualDisplayBrokerIfNeeded
    } catch {
        Write-Warning "[SunshineVirtualDisplay] Unable to restore the virtual display broker after failure: $($_.Exception.Message)"
    }
    try {
        Start-ApolloServiceIfNeeded
    } catch {
        Write-Warning "[SunshineVirtualDisplay] Unable to restore the Apollo service after failure: $($_.Exception.Message)"
    }

    if ($InstallerBestEffort) {
        Write-Warning '[SunshineVirtualDisplay] VIRTUAL_DISPLAY_DRIVER_WARNING: Optional virtual display driver setup did not complete.'
        Write-Warning "[SunshineVirtualDisplay] Installer best-effort driver action failed: $($failure.Exception.Message)"
        exit 0
    }
    if ($script:notConfirmed) {
        Write-Warning $failure.Exception.Message
        exit $notConfirmedExitCode
    }

    throw
}

function Write-DriverRestartRequired {
    Write-Warning '[SunshineVirtualDisplay] VIRTUAL_DISPLAY_RESTART_REQUIRED: Windows restart is required to finalize virtual display driver changes; further driver repair is deferred.'
    Write-Host '[SunshineVirtualDisplay] A reboot is required to finalize driver installation.'
}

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
        [bool]$LocalTestPackage = $false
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
    if ($LocalTestPackage) { throw "$WarningMarker`: Unreviewed local display package rejected; installed driver retained." }
    # Only the pinned release signer or the existing trusted production publisher
    # may become eligible; verify INF/DLL catalog membership before any trust.
    $null = Assert-ExpectedDisplayPackage -InfPath $InfPath -CatalogPath $CatalogPath -HardwareId $HardwareId
    return $true
}
# DRIVER_INSTALL_SAFETY_END

function Initialize-DisplayPackageValidation {
    if ('DisplayPackageValidation' -as [type]) { return }
    Add-Type -ReferencedAssemblies @('System', 'System.Core', 'System.Security') -TypeDefinition @"
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography.Pkcs;
public static class DisplayPackageValidation {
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
            throw new InvalidOperationException("Package CMS signer is not the expected release certificate.");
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

# Pyrovision: -AcceptEarlierSigner also takes the driver's own release certificate and SignPath.
# For a driver already on the PC, and for the build's check of the release before we sign it.
function Assert-ExpectedDisplayPackage {
    param([string]$InfPath = $script:infPath, [string]$CatalogPath = $script:catPath,
          [string]$HardwareId = $script:hardwareId, [string]$CertificatePath = $script:certPath,
          [string]$DriverPath = $script:dllPath, [switch]$AcceptEarlierSigner)
    $isSudo = $HardwareId -ieq 'ROOT\SUDOMAKER\SUDOVDA'
    if (!$isSudo -and $HardwareId -ine 'ROOT\SunshineVirtualDisplay') { throw 'Unknown display hardware identity.' }
    $expectedPin = if ($isSudo) { '3C918FC73525AD8B1521B6DB26B71F694277CC49' } else { '37E100B2B382866FA7CE04EE33FE53DF53AEDC6D' }
    $expectedInf = if ($isSudo) { 'SudoVDA.inf' } else { 'SunshineVirtualDisplayDriver.inf' }
    $expectedDll = if ($isSudo) { 'SudoVDA.dll' } else { 'SunshineVirtualDisplayDriver.dll' }
    $expectedCat = if ($isSudo) { 'sudovda.cat' } else { 'SunshineVirtualDisplayDriver.cat' }
    if ([IO.Path]::GetFileName($InfPath) -ine $expectedInf -or
        [IO.Path]::GetFileName($DriverPath) -ine $expectedDll -or
        [IO.Path]::GetFileName($CatalogPath) -ine $expectedCat) { throw 'Display package filenames do not match the hardware identity.' }
    $inf = (Get-Content -LiteralPath $InfPath -ErrorAction Stop | ForEach-Object { ($_ -split ';',2)[0] }) -join "`n"
    if ($inf -notmatch '(?im)^\s*Class\s*=\s*Display\s*$' -or
        $inf -notmatch '(?im)^\s*ClassGuid\s*=\s*\{4d36e968-e325-11ce-bfc1-08002be10318\}\s*$' -or
        $inf -notmatch ('(?im)^\s*CatalogFile\s*=\s*' + [regex]::Escape($expectedCat) + '\s*$') -or
        $inf -notmatch ('(?im)^\s*%[^%]+%\s*=\s*[^,\r\n]+,\s*' + [regex]::Escape($HardwareId) + '\s*$')) {
        throw 'Display INF class, catalog or hardware identity mismatch.'
    }
    Initialize-DisplayPackageValidation
    $cms = New-Object Security.Cryptography.Pkcs.SignedCms
    $cms.Decode([IO.File]::ReadAllBytes($CatalogPath))
    if ($cms.SignerInfos.Count -ne 1 -or !$cms.SignerInfos[0].Certificate) { throw 'Display catalog must have one identifiable signer.' }
    $signer = $cms.SignerInfos[0].Certificate
    $selfSigned = [string]::Equals($signer.Subject,$signer.Issuer,[StringComparison]::OrdinalIgnoreCase)
    $signPath = $signer.Subject -ieq 'CN=SignPath Foundation, O=SignPath Foundation, L=Lewes, S=Delaware, C=US'
    if (-not ($AcceptEarlierSigner -and ($selfSigned -or $signPath))) {
        if ((Assert-PyrovisionSignature -Path $CatalogPath).Thumbprint -ine $signer.Thumbprint) { throw 'The display catalog has two different signers.' }
    } elseif ($selfSigned) {
        $bytes = [IO.File]::ReadAllBytes($CertificatePath)
        if ([Security.Cryptography.X509Certificates.X509Certificate2]::GetCertContentType($bytes) -ne [Security.Cryptography.X509Certificates.X509ContentType]::Cert) { throw 'Display package certificate must be a public DER certificate.' }
        $bundled = [Security.Cryptography.X509Certificates.X509Certificate2]::new($bytes)
        if ($bundled.HasPrivateKey -or $bundled.Thumbprint -ine $expectedPin -or $signer.Thumbprint -ine $expectedPin -or
            [DateTime]::Now -lt $bundled.NotBefore -or [DateTime]::Now -gt $bundled.NotAfter) { throw 'Display catalog does not match the pinned, currently valid release certificate.' }
        $eku = @($bundled.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.37' })
        $constraints = @($bundled.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.19' })
        if ($eku.Count -ne 1 -or @($eku[0].EnhancedKeyUsages).Count -ne 1 -or $eku[0].EnhancedKeyUsages[0].Value -ne '1.3.6.1.5.5.7.3.3' -or
            @($constraints | Where-Object { $_.CertificateAuthority }).Count -ne 0) { throw 'Pinned display certificate is not a non-CA code-signing certificate.' }
    } else {
        # Retain the existing production publisher identity and Windows chain validation.
        $signature = Get-AuthenticodeSignature -LiteralPath $CatalogPath -ErrorAction Stop
        if ($isSudo -or $signer.Subject -ine 'CN=SignPath Foundation, O=SignPath Foundation, L=Lewes, S=Delaware, C=US' -or
            $signature.Status -ne 'Valid' -or !$signature.SignerCertificate -or $signature.SignerCertificate.Thumbprint -ine $signer.Thumbprint) {
            throw 'Display production catalog publisher or trusted chain mismatch.'
        }
    }
    [DisplayPackageValidation]::VerifyCatalog($CatalogPath, $signer.Thumbprint, @($InfPath,$DriverPath))
    return [pscustomobject]@{ Certificate=$signer; SelfSigned=$selfSigned; CatalogPath=$CatalogPath }
}

function Assert-Administrator {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw '[SunshineVirtualDisplay] Administrator privileges are required to install or remove the virtual display driver.'
    }
}

function Resolve-SystemToolPath {
    param([Parameter(Mandatory = $true)][string]$ToolName)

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

function ConvertTo-ProcessArgumentString {
    param([string[]]$ArgumentList = @())

    $quoted = @()
    foreach ($argument in $ArgumentList) {
        $arg = [string]$argument
        if ($arg.Length -eq 0) {
            $quoted += '""'
            continue
        }
        if ($arg -notmatch '[\s"]') {
            $quoted += $arg
            continue
        }

        $builder = [System.Text.StringBuilder]::new()
        [void]$builder.Append('"')
        $backslashes = 0
        foreach ($ch in $arg.ToCharArray()) {
            if ($ch -eq '\') {
                $backslashes++
                continue
            }
            if ($ch -eq '"') {
                [void]$builder.Append(('\' * (($backslashes * 2) + 1)))
                [void]$builder.Append('"')
                $backslashes = 0
                continue
            }
            if ($backslashes -gt 0) {
                [void]$builder.Append(('\' * $backslashes))
                $backslashes = 0
            }
            [void]$builder.Append($ch)
        }
        if ($backslashes -gt 0) {
            [void]$builder.Append(('\' * ($backslashes * 2)))
        }
        [void]$builder.Append('"')
        $quoted += $builder.ToString()
    }

    return ($quoted -join ' ')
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

function Invoke-DriverProcess {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$ArgumentList = @(),
        [int[]]$AllowedExitCodes = @(0, 259, 3010),
        [int]$TimeoutSeconds = 300
    )
    $TimeoutSeconds = Limit-StepSeconds $TimeoutSeconds

    $process = Start-Process -FilePath $FilePath -ArgumentList (ConvertTo-ProcessArgumentString -ArgumentList $ArgumentList) -WorkingDirectory $scriptDir -PassThru -WindowStyle Hidden
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        try {
            $process.Kill()
        } catch {
            $null = $_
        }
        throw "[SunshineVirtualDisplay] $FilePath timed out after $TimeoutSeconds seconds."
    }
    if ($process.ExitCode -notin $AllowedExitCodes) {
        throw "[SunshineVirtualDisplay] $FilePath failed with exit code $($process.ExitCode)."
    }
    if ($process.ExitCode -eq 3010) {
        $script:rebootRequired = $true
    }
}

function Invoke-DriverProcessCapture {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$ArgumentList = @(),
        [int[]]$AllowedExitCodes = @(0),
        [int]$TimeoutSeconds = 120
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $FilePath
    $startInfo.Arguments = ConvertTo-ProcessArgumentString -ArgumentList $ArgumentList
    $startInfo.WorkingDirectory = $scriptDir
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    try {
        [void]$process.Start()
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()

        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            try {
                $process.Kill()
            } catch {
                $null = $_
            }
            throw "[SunshineVirtualDisplay] $FilePath timed out after $TimeoutSeconds seconds."
        }

        $process.WaitForExit()
        $stdout = if ($stdoutTask.Wait(5000)) { $stdoutTask.Result } else { '' }
        $stderr = if ($stderrTask.Wait(5000)) { $stderrTask.Result } else { '' }
        $output = (@($stdout -split "`r?`n") + @($stderr -split "`r?`n")) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }

        if ($process.ExitCode -notin $AllowedExitCodes) {
            $detail = ($output | ForEach-Object { [string]$_ }) -join "`n"
            throw "[SunshineVirtualDisplay] $FilePath failed with exit code $($process.ExitCode). $detail"
        }

        return @($output | ForEach-Object { [string]$_ })
    } finally {
        $process.Dispose()
    }
}

function Invoke-DriverHealthProcess {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$ArgumentList = @(),
        [int]$TimeoutSeconds = 120
    )
    $TimeoutSeconds = Limit-StepSeconds $TimeoutSeconds

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $FilePath
    $startInfo.Arguments = ConvertTo-ProcessArgumentString -ArgumentList $ArgumentList
    $startInfo.WorkingDirectory = $scriptDir
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    try {
        [void]$process.Start()
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()

        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            try {
                $process.Kill()
            } catch {
                $null = $_
            }
            return [pscustomobject]@{
                ExitCode = -1
                Output = "$FilePath timed out after $TimeoutSeconds seconds."
            }
        }

        $process.WaitForExit()
        $stdout = if ($stdoutTask.Wait(5000)) { $stdoutTask.Result } else { '' }
        $stderr = if ($stderrTask.Wait(5000)) { $stderrTask.Result } else { '' }
        $output = (@($stdout -split "`r?`n") + @($stderr -split "`r?`n")) |
            Where-Object { -not [string]::IsNullOrWhiteSpace($_) }

        return [pscustomobject]@{
            ExitCode = $process.ExitCode
            Output = (($output | ForEach-Object { [string]$_ }) -join "`n")
        }
    } finally {
        $process.Dispose()
    }
}

function Assert-Artifact {
    param([Parameter(Mandatory = $true)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "[SunshineVirtualDisplay] Required driver artifact missing: $Path"
    }
    if ((Get-Item -LiteralPath $Path).Length -le 0) {
        throw "[SunshineVirtualDisplay] Required driver artifact is empty: $Path"
    }
}

function Assert-DriverTool {
    param([Parameter(Mandatory = $true)][string]$Path)

    Assert-Artifact -Path $Path
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash -ine $toolHashes[[IO.Path]::GetFileName($Path)]) {
        throw "[SunshineVirtualDisplay] Not the pinned release's program: $Path"
    }
}

function Assert-InfContent {
    $infText = Get-Content -LiteralPath $infPath -Raw
    foreach ($required in @(
        'Root\SunshineVirtualDisplay',
        'SunshineVirtualDisplayDriver.dll',
        'CatalogFile=SunshineVirtualDisplayDriver.cat',
        'AddInterface={5f894d6c-3a69-48a2-86ef-e4c671932d63},,ControlInterface',
        '[ControlInterface_AddReg]',
        'HKR,,Security,,"D:P(A;;GA;;;SY)(A;;GA;;;S-1-5-80-2333729190-1599198784-3320592948-2337414441-3098439965)"',
        'HKR,,"ConfigVersion",0x00010001,1',
        'UmdfExtensions=IddCx0102',
        'SunshineVirtualDisplayGroup'
    )) {
        if ($infText -notlike "*$required*") {
            throw "[SunshineVirtualDisplay] INF is missing expected content: $required"
        }
    }
}

function Assert-CatalogSignature {
    try { $null = Assert-ExpectedDisplayPackage -AcceptEarlierSigner:$ValidateOnly } catch {
        if ($ValidateOnly -and $AllowUnsignedCatalogForValidation) {
            Write-Warning "[SunshineVirtualDisplay] Package validation explicitly allowed an unverified local catalog: $($_.Exception.Message)"
            return
        }
        throw
    }
}

function Assert-Package {
    if ($Uninstall) {
        # Nothing of the package is installed here; only this program runs, when it's there.
        if (Test-Path -LiteralPath $nefConc -PathType Leaf) { Assert-DriverTool -Path $nefConc }
        return
    }
    foreach ($artifact in @($infPath, $dllPath, $catPath)) {
        Assert-Artifact -Path $artifact
    }
    foreach ($tool in @($nefConc, $probePath)) {
        Assert-DriverTool -Path $tool
    }
    if (Test-Path -LiteralPath $certPath -PathType Leaf) {
        Assert-Artifact -Path $certPath
    }

    Assert-VulkanLayerPackage
    Assert-InfContent
    Assert-CatalogSignature
}

function Assert-VulkanLayerPackage {
    foreach ($layer in $vulkanLayers) {
        Assert-Artifact -Path $layer.Dll
        Assert-Artifact -Path $layer.Manifest
        $bytes = [System.IO.File]::ReadAllBytes($layer.Dll)
        if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4d -or $bytes[1] -ne 0x5a) {
            throw "[SunshineVirtualDisplay] Invalid Vulkan layer DLL: $($layer.Dll)"
        }
        $peOffset = [System.BitConverter]::ToInt32($bytes, 0x3c)
        if ($peOffset -lt 0 -or $peOffset -gt ($bytes.Length - 6) -or
            [System.BitConverter]::ToUInt32($bytes, $peOffset) -ne 0x00004550 -or
            [System.BitConverter]::ToUInt16($bytes, $peOffset + 4) -ne $layer.Machine) {
            throw "[SunshineVirtualDisplay] Wrong Vulkan layer DLL architecture for $($layer.View): $($layer.Dll)"
        }
        $manifest = Get-Content -LiteralPath $layer.Manifest -Raw | ConvertFrom-Json
        $expectedLibrary = '.\' + [System.IO.Path]::GetFileName($layer.Dll)
        if ($manifest.layer.name -cne 'VK_LAYER_SUNSHINE_virtual_hdr' -or
            $manifest.layer.library_path -cne $expectedLibrary -or
            $manifest.layer.functions.vkGetInstanceProcAddr -cne 'vkGetInstanceProcAddr') {
            throw "[SunshineVirtualDisplay] Vulkan layer manifest does not match its architecture: $($layer.Manifest)"
        }
    }
}

function Open-LocalMachineRegistryKey {
    param(
        [Parameter(Mandatory = $true)]
        [Microsoft.Win32.RegistryView]$View,

        [Parameter(Mandatory = $true)]
        [string]$SubKey,

        [bool]$Writable = $false,
        [bool]$Create = $false
    )

    $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, $View)
    try {
        if ($Create) {
            return $baseKey.CreateSubKey($SubKey, $Writable)
        }

        return $baseKey.OpenSubKey($SubKey, $Writable)
    } finally {
        $baseKey.Dispose()
    }
}

function Register-VulkanLayer {
    # Check both DLL/manifest pairs before removing any working registration.
    Assert-VulkanLayerPackage
    Unregister-VulkanLayer
    foreach ($layer in $vulkanLayers) {
        $jsonFullPath = (Resolve-Path -LiteralPath $layer.Manifest).Path
        $key = Open-LocalMachineRegistryKey `
            -View $layer.View `
            -SubKey $vulkanImplicitLayersSubKey `
            -Writable $true `
            -Create $true
        if (-not $key) {
            throw "[SunshineVirtualDisplay] Unable to open HKLM:\$vulkanImplicitLayersSubKey in $($layer.View)."
        }
        try {
            $key.SetValue($jsonFullPath, 0, [Microsoft.Win32.RegistryValueKind]::DWord)
            Write-Host "[SunshineVirtualDisplay] Vulkan HDR implicit layer registered in $($layer.View): $jsonFullPath"
        } finally {
            $key.Dispose()
        }
    }
}

function Test-OwnVulkanLayerManifest {
    param([string]$ValueName)
    if ([System.IO.Path]::GetFileName($ValueName) -notin @('VkLayer_sunshine_hdr.json', 'VkLayer_sunshine_hdr_x86.json')) {
        return $false
    }
    try {
        $directory = [System.IO.Path]::GetFullPath([System.IO.Path]::GetDirectoryName($ValueName)).TrimEnd('\', '/')
    } catch {
        return $false
    }
    foreach ($layer in $vulkanLayers) {
        $own = [System.IO.Path]::GetFullPath([System.IO.Path]::GetDirectoryName($layer.Manifest)).TrimEnd('\', '/')
        if ([string]::Equals($directory, $own, [System.StringComparison]::OrdinalIgnoreCase)) {
            return $true
        }
    }
    return $false
}

function Unregister-VulkanLayer {
    foreach ($view in @([Microsoft.Win32.RegistryView]::Registry64, [Microsoft.Win32.RegistryView]::Registry32)) {
        $key = Open-LocalMachineRegistryKey `
            -View $view `
            -SubKey $vulkanImplicitLayersSubKey `
            -Writable $true
        if (-not $key) {
            continue
        }

        try {
            $removed = 0
            foreach ($valueName in @($key.GetValueNames())) {
                # Pyrovision: only registrations of our own manifests (this install's folder);
                # another product's VkLayer_sunshine_hdr.json is never touched.
                if ((Test-OwnVulkanLayerManifest -ValueName $valueName)) {
                    $key.DeleteValue($valueName, $false)
                    $removed++
                }
            }

            if ($removed -gt 0) {
                Write-Host "[SunshineVirtualDisplay] Vulkan HDR implicit layer registrations removed from ${view}: $removed"
            }
        } finally {
            $key.Dispose()
        }
    }
}

function Remove-CertificateIfPresent {
    param([Parameter(Mandatory = $true)][string]$StoreName)

    if (-not (Test-Path -LiteralPath $certPath -PathType Leaf)) {
        return
    }

    $cert = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new([System.IO.File]::ReadAllBytes($certPath))
    $store = [System.Security.Cryptography.X509Certificates.X509Store]::new($StoreName, 'LocalMachine')
    try {
        $store.Open([System.Security.Cryptography.X509Certificates.OpenFlags]::ReadWrite)
        $existing = $store.Certificates.Find([System.Security.Cryptography.X509Certificates.X509FindType]::FindByThumbprint, $cert.Thumbprint, $false)
        foreach ($entry in $existing) {
            $store.Remove($entry)
            Write-Host "[SunshineVirtualDisplay] Certificate removed from LocalMachine\$StoreName."
        }
    } finally {
        $store.Close()
    }
}

# Pyrovision: our service is PyrovisionEngine. ApolloService, and a program running
# from another folder, belong to a user's own Apollo/Vibepollo/Sunshine: left alone.
function Stop-ApolloForDriverInstall {
    $service = Get-Service -Name 'PyrovisionEngine' -ErrorAction SilentlyContinue
    if ($service -and $service.Status -eq 'Running') {
        $script:apolloServiceWasRunning = $true
    }
    if ($service -and $service.Status -ne 'Stopped') {
        Write-Host '[SunshineVirtualDisplay] Stopping the Pyrovision Engine service before driver repair.'
        # Pyrovision: never an unbounded stop; after 30 s its processes are stopped below.
        Stop-Service -Name 'PyrovisionEngine' -Force -NoWait -ErrorAction Stop
        try {
            $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
        } catch {
            Write-Warning '[SunshineVirtualDisplay] The Pyrovision Engine service did not stop within 30 seconds; stopping its processes.'
        }
    }

    # This script is <install root>\drivers\sunshine\install.ps1
    $installRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($scriptDir, '..', '..')).TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
    foreach ($process in @(Get-Process -Name 'pyrovision-engine', 'pyrovision-service', 'sunshine', 'sunshinesvc' -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -and $_.Path.StartsWith($installRoot, [System.StringComparison]::OrdinalIgnoreCase)
    })) {
        Write-Host "[SunshineVirtualDisplay] Stopping Pyrovision Engine process $($process.Id) before driver repair."
        Stop-Process -Id $process.Id -Force -ErrorAction Stop
    }
}

function Start-ApolloServiceIfNeeded {
    if (-not $script:apolloServiceWasRunning) {
        return
    }

    $service = Get-Service -Name 'PyrovisionEngine' -ErrorAction SilentlyContinue
    if (-not $service) {
        $script:apolloServiceWasRunning = $false
        return
    }
    if ($service.Status -eq 'Running') {
        $script:apolloServiceWasRunning = $false
        return
    }

    Write-Host '[SunshineVirtualDisplay] Restarting the Pyrovision Engine service after driver repair.'
    Start-Service -Name 'PyrovisionEngine' -ErrorAction Stop
    $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    $script:apolloServiceWasRunning = $false
}

function Stop-VirtualDisplayBrokerForDriverInstall {
    $service = Get-Service -Name 'SunshineVirtualDisplayBroker' -ErrorAction SilentlyContinue
    if ($service -and $service.Status -eq 'Running') {
        $script:virtualDisplayBrokerWasRunning = $true
    }
    if ($service -and $service.Status -ne 'Stopped') {
        Write-Host '[SunshineVirtualDisplay] Stopping virtual display broker before driver repair.'
        Stop-Service -Name 'SunshineVirtualDisplayBroker' -Force -ErrorAction Stop
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }

    foreach ($process in @(Get-Process -Name 'virtualdisplay_broker' -ErrorAction SilentlyContinue)) {
        Write-Host "[SunshineVirtualDisplay] Stopping stale virtual display broker process $($process.Id)."
        Stop-Process -Id $process.Id -Force -ErrorAction Stop
    }
}

function Start-VirtualDisplayBrokerIfNeeded {
    if (-not $script:virtualDisplayBrokerWasRunning) {
        return
    }

    $service = Get-Service -Name 'SunshineVirtualDisplayBroker' -ErrorAction SilentlyContinue
    if (-not $service) {
        $script:virtualDisplayBrokerWasRunning = $false
        return
    }
    if ($service.Status -eq 'Running') {
        $script:virtualDisplayBrokerWasRunning = $false
        return
    }

    Write-Host '[SunshineVirtualDisplay] Starting virtual display broker after driver replacement.'
    Start-Service -Name 'SunshineVirtualDisplayBroker' -ErrorAction Stop
    $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    $script:virtualDisplayBrokerWasRunning = $false
}

function Stop-SunshineVirtualDisplayDriverHost {
    $hosts = @(
        Get-CimInstance Win32_Process -Filter "name='WUDFHost.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -match [regex]::Escape("-DeviceGroupId:$deviceGroupId") }
    )

    foreach ($hostProcess in $hosts) {
        Write-Host "[SunshineVirtualDisplay] Stopping stale UMDF host $($hostProcess.ProcessId) for $deviceGroupId."
        Stop-Process -Id $hostProcess.ProcessId -Force -ErrorAction SilentlyContinue
    }
}

function Restart-SunshineVirtualDisplayRuntime {
    if ($script:rebootRequired) { return }
    Stop-VirtualDisplayBrokerForDriverInstall
    Stop-SunshineVirtualDisplayDriverHost
    Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') -AllowedExitCodes @(0, 259, 3010)
    Start-VirtualDisplayBrokerIfNeeded
}

function Install-DriverPackage {
    if ($script:rebootRequired) { return }
    Write-Host '[SunshineVirtualDisplay] Installing driver package.'
    Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/add-driver', $infPath, '/install')
}

function Grant-RegistryKeyAccess {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Identity,
        [switch]$InheritToChildKeys
    )

    $identityReference = if ($Identity -match '^S-\d-\d+(-\d+)+$') {
        [System.Security.Principal.SecurityIdentifier]::new($Identity)
    } else {
        [System.Security.Principal.NTAccount]::new($Identity)
    }
    $rights = [System.Security.AccessControl.RegistryRights]'ReadKey, WriteKey, CreateSubKey, SetValue'
    $inheritance = if ($InheritToChildKeys) {
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit
    } else {
        [System.Security.AccessControl.InheritanceFlags]::None
    }
    $rule = [System.Security.AccessControl.RegistryAccessRule]::new(
        $identityReference,
        $rights,
        $inheritance,
        [System.Security.AccessControl.PropagationFlags]::None,
        [System.Security.AccessControl.AccessControlType]::Allow
    )

    if ($Path.StartsWith('HKLM:\', [System.StringComparison]::OrdinalIgnoreCase)) {
        $subPath = $Path.Substring('HKLM:\'.Length)
        $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
            $subPath,
            [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
            [System.Security.AccessControl.RegistryRights]::ChangePermissions
        )
        if (-not $key) {
            throw "[SunshineVirtualDisplay] Registry key not found: $Path"
        }
        try {
            $acl = $key.GetAccessControl()
            $acl.SetAccessRule($rule)
            $key.SetAccessControl($acl)
        } finally {
            $key.Dispose()
        }
        return
    }

    $acl = Get-Acl -LiteralPath $Path
    $acl.SetAccessRule($rule)
    Set-Acl -LiteralPath $Path -AclObject $acl
}

function Initialize-DriverStateRegistryAccess {
    $enumRoot = 'HKLM:\SYSTEM\CurrentControlSet\Enum\ROOT\DISPLAY'
    if (-not (Test-Path -LiteralPath $enumRoot -PathType Container)) {
        return
    }

    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        $applied = $false
        foreach ($deviceKey in @(Get-ChildItem -LiteralPath $enumRoot -ErrorAction SilentlyContinue)) {
            $properties = Get-ItemProperty -LiteralPath $deviceKey.PSPath -ErrorAction SilentlyContinue
            if (-not $properties -or -not ($properties.HardwareID -contains $hardwareId)) {
                continue
            }

            $devicePath = 'HKLM:\' + $deviceKey.Name.Substring('HKEY_LOCAL_MACHINE\'.Length)
            $parametersPath = Join-Path $devicePath 'Device Parameters'
            if (-not (Test-Path -LiteralPath $parametersPath -PathType Container)) {
                New-Item -Path $parametersPath -Force -ErrorAction SilentlyContinue | Out-Null
            }
            if (-not (Test-Path -LiteralPath $parametersPath -PathType Container)) {
                continue
            }

            Grant-RegistryKeyAccess -Path $parametersPath -Identity $userModeDriversSid -InheritToChildKeys
            Write-Host "[SunshineVirtualDisplay] Driver state registry access is ready at $parametersPath."
            $applied = $true
        }

        if ($applied) {
            return
        }

        Start-Sleep -Milliseconds 500
    }

    throw '[SunshineVirtualDisplay] Unable to prepare driver state registry access.'
}

function Test-DeviceNodePresent {
    $enumRoot = 'HKLM:\SYSTEM\CurrentControlSet\Enum\ROOT\DISPLAY'
    if (-not (Test-Path -LiteralPath $enumRoot -PathType Container)) {
        return $false
    }

    foreach ($deviceKey in @(Get-ChildItem -LiteralPath $enumRoot -ErrorAction SilentlyContinue)) {
        $properties = Get-ItemProperty -LiteralPath $deviceKey.PSPath -ErrorAction SilentlyContinue
        if ($properties -and ($properties.HardwareID -contains $hardwareId)) {
            return $true
        }
    }

    return $false
}

function Get-SunshineDeviceHealth {
    # A signed/staged package is not evidence that a present device can start.
    # Use numeric PnP properties, not localized pnputil labels or registry ghosts.
    $nodes = @(Get-CimInstance -ClassName Win32_PnPEntity -ErrorAction Stop | Where-Object {
        @($_.HardwareID) -icontains $hardwareId
    })
    foreach ($node in $nodes) {
        if ($null -eq $node.Present -or $null -eq $node.ConfigManagerErrorCode) {
            throw 'Unknown virtual display device health; retained packages unchanged.'
        }
    }
    $present = @($nodes | Where-Object { $_.Present -eq $true })
    if ($present.Count -gt 1) { throw 'Multiple present virtual display devices; automatic repair deferred.' }
    $signed = @(Get-CimInstance -ClassName Win32_PnPSignedDriver -ErrorAction Stop | Where-Object {
        @($_.HardwareID) -icontains $hardwareId -or
        @($nodes.DeviceID) -icontains ([string]$_.DeviceID)
    })
    # A node without a driver has no version.
    $signed = @($signed | Where-Object { -not [string]::IsNullOrEmpty([string]$_.DriverVersion) })
    $versions = @($signed | ForEach-Object { ConvertTo-DriverComponentVersion ([string]$_.DriverVersion) })
    $active = @($signed | Where-Object { @($present.DeviceID) -icontains ([string]$_.DeviceID) })
    if ($active.Count -gt 1) { throw 'Ambiguous active virtual display driver versions; automatic repair deferred.' }
    return [pscustomobject]@{
        Node = if ($present.Count) { $present[0] } else { $null }
        Version = if ($active.Count) { ConvertTo-DriverComponentVersion ([string]$active[0].DriverVersion) } else { $null }
        Versions = $versions
    }
}

function Get-RetainedSunshinePackage {
    param([Parameter(Mandatory = $true)][version]$MinimumVersion)
    $storeRoot = [IO.Path]::GetFullPath((Join-Path $env:windir 'System32/DriverStore/FileRepository')) + [IO.Path]::DirectorySeparatorChar
    $candidates = @()
    foreach ($package in @(Get-WindowsDriver -Online -All -ErrorAction Stop)) {
        $path = [string]$package.OriginalFileName
        if ([IO.Path]::GetFileName($path) -ine 'SunshineVirtualDisplayDriver.inf') { continue }
        if (-not [IO.Path]::IsPathRooted($path) -or [string]$package.Driver -notmatch '^oem\d+\.inf$') {
            throw 'Unknown retained virtual display package identity.'
        }
        $path = [IO.Path]::GetFullPath($path)
        if (-not $path.StartsWith($storeRoot, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Retained virtual display package is outside the Windows Driver Store.'
        }
        $version = Get-InfComponentVersion $path
        $publishedInf = Join-Path (Join-Path $env:windir 'INF') ([string]$package.Driver)
        if ((Get-InfComponentVersion $publishedInf) -ne $version) { throw 'Retained published INF version mismatch.' }
        if ($version -ge $MinimumVersion) { $candidates += [pscustomobject]@{ InfPath=$path; Version=$version } }
    }
    $selected = $candidates | Sort-Object Version -Descending | Select-Object -First 1
    if ($null -eq $selected) { throw 'No retained display package can repair the device without a component downgrade.' }
    $directory = Split-Path -Parent $selected.InfPath
    $catalog = Join-Path $directory 'SunshineVirtualDisplayDriver.cat'
    $driver = Join-Path $directory 'SunshineVirtualDisplayDriver.dll'
    # Verify the selected stored payload, not the bundled (possibly older) DLL.
    # Existing Windows trust is required; this recovery never provisions trust.
    $verified = Assert-ExpectedDisplayPackage -InfPath $selected.InfPath -CatalogPath $catalog -HardwareId $hardwareId -CertificatePath $certPath -DriverPath $driver -AcceptEarlierSigner
    $signature = Get-AuthenticodeSignature -LiteralPath $catalog -ErrorAction Stop
    if ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate -or
        $signature.SignerCertificate.Thumbprint -ine $verified.Certificate.Thumbprint) {
        throw 'Windows does not trust the retained display catalog; device repair deferred.'
    }
    return $selected
}

function Repair-RetainedSunshineDevice {
    if ($script:rebootRequired) { Write-DriverRestartRequired; return }
    $target = Get-InfComponentVersion $infPath
    $health = Get-SunshineDeviceHealth
    if ($health.Node -and $health.Node.ConfigManagerErrorCode -eq 0 -and $health.Version -and $health.Version -ge $target) {
        Write-Host '[SunshineVirtualDisplay] Present equal/newer device reports healthy; no device changes required.'
        return
    }
    if ($health.Node -and $health.Node.ConfigManagerErrorCode -eq 22) {
        throw 'The retained virtual display device is disabled. Enable it explicitly in Device Manager before retrying; automatic repair preserves this choice.'
    }
    if ($health.Node -and $health.Node.ConfigManagerErrorCode -eq 14) {
        $script:rebootRequired = $true
        Write-DriverRestartRequired
        return
    }
    if ($health.Node -and -not $health.Version) {
        throw 'Unknown active virtual display component version; retained device unchanged. Automatic repair deferred.'
    }
    $minimum = @(@($target) + @($health.Versions)) | Sort-Object -Descending | Select-Object -First 1
    $package = Get-RetainedSunshinePackage -MinimumVersion $minimum
    Assert-Administrator
    $script:pnputil = Resolve-SystemToolPath -ToolName 'pnputil.exe'
    if (-not $health.Node) { Assert-DriverTool -Path $nefConc }
    try {
        Stop-ApolloForDriverInstall
        Stop-VirtualDisplayBrokerForDriverInstall
        if (-not $health.Node) {
            Write-Host "[SunshineVirtualDisplay] Recreating missing device using retained component $($package.Version)."
            Invoke-DriverProcess -FilePath $nefConc -ArgumentList @('--create-device-node', '--class-name', 'Display', '--class-guid', $classGuid, '--hardware-id', $hardwareId)
            if ($script:rebootRequired) { Write-DriverRestartRequired; return }
        }
        # Never enter bundled-payload reconciliation, remove packages, or force a
        # driver downgrade. Windows still chooses the applicable signed driver.
        Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/add-driver', $package.InfPath, '/install') -AllowedExitCodes @(0, 3010)
        if ($script:rebootRequired) { Write-DriverRestartRequired; return }
        if ($health.Node) {
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/restart-device', ([string]$health.Node.DeviceID)) -AllowedExitCodes @(0, 3010)
            if ($script:rebootRequired) { Write-DriverRestartRequired; return }
        }
        Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') -AllowedExitCodes @(0, 3010)
        if ($script:rebootRequired) { Write-DriverRestartRequired; return }
        $repaired = Get-SunshineDeviceHealth
        if (-not $repaired.Node -or $repaired.Node.ConfigManagerErrorCode -ne 0 -or
            -not $repaired.Version -or $repaired.Version -lt $minimum) {
            throw 'Retained virtual display device is still missing, unhealthy or reports an older component; no packages were removed. Native Windows repair is required.'
        }
        Initialize-DriverStateRegistryAccess
        Write-Host '[SunshineVirtualDisplay] Retained virtual display device reports healthy after repair.'
    } finally {
        try { Start-VirtualDisplayBrokerIfNeeded } finally { Start-ApolloServiceIfNeeded }
    }
}

function Add-MatchingDriverPublishedName {
    param(
        [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[string]]$PublishedNames,
        [Parameter(Mandatory = $true)][System.Collections.Generic.HashSet[string]]$ExpectedOriginalNames,
        [string]$PublishedName,
        [string]$OriginalName
    )

    if ([string]::IsNullOrWhiteSpace($PublishedName) -or [string]::IsNullOrWhiteSpace($OriginalName)) {
        return
    }

    $publishedLeaf = [System.IO.Path]::GetFileName($PublishedName.Trim()).ToLowerInvariant()
    $originalLeaf = [System.IO.Path]::GetFileName($OriginalName.Trim())
    if (-not $ExpectedOriginalNames.Contains($originalLeaf)) {
        return
    }

    # Only names issued by Windows for third-party INF packages are safe to
    # pass to pnputil /delete-driver. Never accept a path or arbitrary token
    # from parsed command output.
    if ($publishedLeaf -notmatch '^oem[0-9]+\.inf$') {
        Write-Warning "[SunshineVirtualDisplay] Ignoring unsafe published driver name '$PublishedName'."
        return
    }

    if (-not $PublishedNames.Contains($publishedLeaf)) {
        [void]$PublishedNames.Add($publishedLeaf)
    }
}

function Get-SunshineDriverPublishedNamesFromInfCache {
    $publishedNames = [System.Collections.Generic.List[string]]::new()
    $systemRoot = if ([string]::IsNullOrWhiteSpace($env:SystemRoot)) { 'C:\Windows' } else { $env:SystemRoot }
    $windowsInfRoot = Join-Path $systemRoot 'INF'
    if (-not (Test-Path -LiteralPath $windowsInfRoot -PathType Container)) {
        return @()
    }

    foreach ($publishedInf in @(Get-ChildItem -LiteralPath $windowsInfRoot -File -Filter 'oem*.inf' -ErrorAction SilentlyContinue)) {
        try {
            $content = [System.IO.File]::ReadAllText($publishedInf.FullName)
        } catch {
            continue
        }

        # This fallback is intentionally strict: all three package-owned
        # identifiers must match before an OEM INF can be selected for removal.
        $matchesClass = $content -match '(?im)^\s*ClassGuid\s*=\s*\{4d36e968-e325-11ce-bfc1-08002be10318\}\s*$'
        $matchesCatalog = $content -match '(?im)^\s*CatalogFile(?:\.[^=]+)?\s*=\s*SunshineVirtualDisplayDriver\.cat\s*$'
        $matchesHardware = $content -match '(?im)^\s*[^;\r\n]+\s*=\s*[^,\r\n]+,\s*Root\\SunshineVirtualDisplay\s*$'
        if ($matchesClass -and $matchesCatalog -and $matchesHardware) {
            $publishedName = $publishedInf.Name.ToLowerInvariant()
            if ($publishedName -match '^oem[0-9]+\.inf$' -and -not $publishedNames.Contains($publishedName)) {
                [void]$publishedNames.Add($publishedName)
            }
        }
    }

    return @($publishedNames)
}

function Get-DisplayDriverPublishedNamesByOriginalName {
    param([Parameter(Mandatory = $true)][string[]]$OriginalNames)

    $publishedNames = [System.Collections.Generic.List[string]]::new()
    $expectedOriginalNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($name in $OriginalNames) {
        if (-not [string]::IsNullOrWhiteSpace($name)) {
            [void]$expectedOriginalNames.Add([System.IO.Path]::GetFileName($name.Trim()))
        }
    }

    $machineReadableEnumerationSucceeded = $false
    try {
        $xmlOutput = Invoke-DriverProcessCapture -FilePath $pnputil -ArgumentList @('/enum-drivers', '/class', $classGuid, '/format', 'xml')
        $xmlText = ($xmlOutput | ForEach-Object { [string]$_ }) -join "`n"
        if ([string]::IsNullOrWhiteSpace($xmlText)) {
            throw 'pnputil returned empty XML output.'
        }

        [xml]$document = $xmlText
        if ($null -eq $document.PnpUtil) {
            throw 'pnputil XML output did not contain the expected root element.'
        }

        foreach ($driver in @($document.PnpUtil.Driver)) {
            Add-MatchingDriverPublishedName `
                -PublishedNames $publishedNames `
                -ExpectedOriginalNames $expectedOriginalNames `
                -PublishedName ([string]$driver.DriverName) `
                -OriginalName ([string]$driver.OriginalName)
        }
        $machineReadableEnumerationSucceeded = $true
    } catch {
        Write-Warning "[SunshineVirtualDisplay] Machine-readable driver enumeration failed; using compatibility fallback: $($_.Exception.Message)"
    }

    if (-not $machineReadableEnumerationSucceeded) {
        # Older pnputil versions do not support XML. The capture helper removes
        # blank lines, so a new Published Name must also close the prior record.
        $output = Invoke-DriverProcessCapture -FilePath $pnputil -ArgumentList @('/enum-drivers', '/class', $classGuid)
        $publishedName = ''
        $originalName = ''

        foreach ($line in $output) {
            if ($line -match '^\s*Published Name\s*:\s*(.+?)\s*$') {
                Add-MatchingDriverPublishedName `
                    -PublishedNames $publishedNames `
                    -ExpectedOriginalNames $expectedOriginalNames `
                    -PublishedName $publishedName `
                    -OriginalName $originalName
                $publishedName = $Matches[1]
                $originalName = ''
            } elseif ($line -match '^\s*Original Name\s*:\s*(.+?)\s*$') {
                $originalName = $Matches[1]
            }
        }

        Add-MatchingDriverPublishedName `
            -PublishedNames $publishedNames `
            -ExpectedOriginalNames $expectedOriginalNames `
            -PublishedName $publishedName `
            -OriginalName $originalName

        # The protected Windows INF cache is a language-independent fallback
        # for legacy pnputil builds whose text labels may be localized.
        foreach ($publishedName in @(Get-SunshineDriverPublishedNamesFromInfCache)) {
            if (-not $publishedNames.Contains($publishedName)) {
                [void]$publishedNames.Add($publishedName)
            }
        }
    }

    return @($publishedNames | Select-Object -Unique)
}

function Get-SunshineDriverPublishedNames {
    Get-DisplayDriverPublishedNamesByOriginalName -OriginalNames @('SunshineVirtualDisplayDriver.inf')
}

function Get-CurrentDriverStoreDllPaths {
    $systemRoot = if ([string]::IsNullOrWhiteSpace($env:SystemRoot)) { 'C:\Windows' } else { $env:SystemRoot }
    $driverStoreRoot = Join-Path $systemRoot 'System32\DriverStore\FileRepository'
    if (-not (Test-Path -LiteralPath $driverStoreRoot -PathType Container)) {
        return @()
    }

    return @(
        Get-ChildItem -LiteralPath $driverStoreRoot -Directory -Filter 'sunshinevirtualdisplaydriver.inf_*' -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'SunshineVirtualDisplayDriver.dll' } |
            Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
            Select-Object -Unique
    )
}

function Test-DriverStoreMatchesPackagedPayload {
    # Pyrovision: this package is there, beside any other. The catalog tells it from one with the same DLL.
    $packagedDll = (Get-FileHash -Algorithm SHA256 -LiteralPath $dllPath).Hash
    $packagedCatalog = (Get-FileHash -Algorithm SHA256 -LiteralPath $catPath).Hash
    foreach ($storedDll in @(Get-CurrentDriverStoreDllPaths)) {
        $storedCatalog = Join-Path (Split-Path -Parent $storedDll) 'SunshineVirtualDisplayDriver.cat'
        if ((Test-Path -LiteralPath $storedCatalog -PathType Leaf) -and
            (Get-FileHash -Algorithm SHA256 -LiteralPath $storedCatalog).Hash -eq $packagedCatalog -and
            (Get-FileHash -Algorithm SHA256 -LiteralPath $storedDll).Hash -eq $packagedDll) {
            return $true
        }
    }
    return $false
}

# Pyrovision: whether this package drives the device. Before a needed restart only the store can tell.
function Test-PackagedDriverInUse {
    if (-not (Test-DriverStoreMatchesPackagedPayload)) { return $false }
    if ($script:rebootRequired) { return $true }
    return (Get-SunshineDeviceHealth).Version -eq (Get-InfComponentVersion $infPath)
}

function Assert-PackagedDriverInUse {
    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-PackagedDriverInUse)) {
        if ($stopwatch.Elapsed.TotalSeconds -ge 10) { throw '[SunshineVirtualDisplay] The virtual display device does not run this driver.' }
        Start-Sleep -Milliseconds 250
    }
}

function Wait-DriverStoreMatchesPackagedPayload {
    param([int]$TimeoutSeconds = 5)

    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        if (Test-DriverStoreMatchesPackagedPayload) {
            return $true
        }
        Start-Sleep -Milliseconds 250
    } while ($stopwatch.Elapsed -lt [TimeSpan]::FromSeconds($TimeoutSeconds))

    return Test-DriverStoreMatchesPackagedPayload
}

function Write-DriverStorePayloadDiagnostics {
    $packagedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $dllPath).Hash
    Write-Host "[SunshineVirtualDisplay] Packaged driver DLL SHA256: $packagedHash"

    $currentDllPaths = @(Get-CurrentDriverStoreDllPaths)
    if ($currentDllPaths.Count -eq 0) {
        Write-Host '[SunshineVirtualDisplay] DriverStore contains no Sunshine virtual display DLL payloads.'
        return
    }

    foreach ($currentDllPath in $currentDllPaths) {
        try {
            $currentHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $currentDllPath).Hash
            Write-Host "[SunshineVirtualDisplay] DriverStore DLL SHA256: $currentHash ($currentDllPath)"
        } catch {
            Write-Warning "[SunshineVirtualDisplay] Unable to hash DriverStore payload '$currentDllPath': $($_.Exception.Message)"
        }
    }
}

function Test-DriverPackageRefreshNeeded {
    $publishedNames = @(Get-SunshineDriverPublishedNames)
    if ($publishedNames.Count -eq 0) {
        Write-Host '[SunshineVirtualDisplay] No installed Sunshine virtual display driver package was found; driver install is required.'
        return $true
    }

    # Pyrovision: a re-signed driver has the same DLL as the one before it, so its hash can't show
    # that the device still runs the older package.
    $target = Get-InfComponentVersion $infPath
    $drivers = @(Get-CimInstance -ClassName Win32_PnPSignedDriver -ErrorAction Stop | Where-Object { @($_.HardwareID) -icontains $hardwareId })
    $older = @($drivers | Where-Object { -not $_.DriverVersion -or (ConvertTo-DriverComponentVersion ([string]$_.DriverVersion)) -lt $target })
    if ($older.Count -gt 0) {
        Write-Host "[SunshineVirtualDisplay] The device has no driver or an older one than $target; driver replacement is required."
        return $true
    }

    $currentDllPaths = @(Get-CurrentDriverStoreDllPaths)
    if ($currentDllPaths.Count -eq 0) {
        Write-Host '[SunshineVirtualDisplay] No DriverStore Sunshine virtual display DLL was found; driver install is required.'
        return $true
    }

    $packagedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $dllPath).Hash
    $currentHashes = @(
        $currentDllPaths |
            ForEach-Object { (Get-FileHash -Algorithm SHA256 -LiteralPath $_).Hash } |
            Select-Object -Unique
    )

    if ($currentHashes.Count -eq 1 -and [string]::Equals($currentHashes[0], $packagedHash, [System.StringComparison]::OrdinalIgnoreCase)) {
        Write-Host '[SunshineVirtualDisplay] Installed driver package already matches packaged driver payload; skipping driver replacement.'
        return $false
    }

    Write-Host '[SunshineVirtualDisplay] Packaged driver payload differs from the installed driver package; driver replacement is required.'
    return $true
}

function Remove-DriverPackage {
    if ((-not $Uninstall) -and $script:rebootRequired) { return }
    $publishedNames = @(Get-SunshineDriverPublishedNames)
    if ($publishedNames.Count -eq 0) {
        Write-Host '[SunshineVirtualDisplay] No Sunshine virtual display driver package was found in the driver store.'
        return
    }

    Write-Host "[SunshineVirtualDisplay] Found Sunshine driver package(s): $($publishedNames -join ', ')."
    foreach ($publishedName in $publishedNames) {
        Write-Host "[SunshineVirtualDisplay] Removing driver package $publishedName."
        Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/delete-driver', $publishedName, '/uninstall', '/force')
        if ((-not $Uninstall) -and $script:rebootRequired) { return }
    }

    # PnP package bookkeeping can settle just after pnputil exits. Retry any
    # still-registered package once before declaring the clean restage failed.
    Start-Sleep -Milliseconds 500
    $remainingNames = @(Get-SunshineDriverPublishedNames)
    foreach ($publishedName in $remainingNames) {
        Write-Host "[SunshineVirtualDisplay] Retrying removal of driver package $publishedName."
        Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/delete-driver', $publishedName, '/uninstall', '/force')
        if ((-not $Uninstall) -and $script:rebootRequired) { return }
    }
}

# Pyrovision: -RemoveReplaced 1, once the device runs this driver: the older packages with the release's
# certificate go, then the certificate, unless a driver package on this PC still has it.
function Remove-ReplacedDriver {
    if ($RemoveReplaced -ne 1 -or $script:rebootRequired) { return }
    try {
        if (-not (Test-PackagedDriverInUse)) { return }
        Assert-Administrator
        $script:pnputil = Resolve-SystemToolPath -ToolName 'pnputil.exe'
        $thumbprint = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new([System.IO.File]::ReadAllBytes($certPath)).Thumbprint
        $signed = @(Get-DriverPackagesSignedBy -Thumbprint $thumbprint)
        $names = @(Get-SunshineDriverPublishedNames)
        foreach ($publishedName in @($signed | Where-Object { $names -contains $_ })) {
            Write-Host "[SunshineVirtualDisplay] Removing the replaced driver package $publishedName."
            # Without /force: Windows refuses while a device uses it.
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/delete-driver', $publishedName)
        }
        if ($script:rebootRequired) { return }
        if (@(Get-DriverPackagesSignedBy -Thumbprint $thumbprint).Count -gt 0) {
            Write-Host '[SunshineVirtualDisplay] Another driver package has the old certificate; it stays.'
            return
        }
        Remove-CertificateIfPresent -StoreName 'TrustedPublisher'
        Remove-CertificateIfPresent -StoreName 'Root'
    } catch {
        Write-Warning "[SunshineVirtualDisplay] The replaced driver or its certificate is still here: $($_.Exception.Message)"
    }
}

# The published names of the driver packages on this PC whose catalog has that signer
function Get-DriverPackagesSignedBy {
    param([Parameter(Mandatory = $true)][string]$Thumbprint)
    foreach ($package in @(Get-WindowsDriver -Online -ErrorAction Stop)) {
        $folder = Split-Path -Parent ([string]$package.OriginalFileName)
        foreach ($catalog in @(Get-ChildItem -LiteralPath $folder -Filter '*.cat' -File -ErrorAction Stop)) {
            $signer = (Get-AuthenticodeSignature -LiteralPath $catalog.FullName -ErrorAction Stop).SignerCertificate
            if ($signer -and $signer.Thumbprint -ieq $Thumbprint) { ([string]$package.Driver).ToLowerInvariant(); break }
        }
    }
}

# Pyrovision: an install that fails leaves no package or device it added. A driver that was here
# before stays, enabled or disabled as it was.
function Undo-FailedDriverInstall {
    if ($null -eq $script:packagesBefore) { return }
    $before = @($script:packagesBefore)
    $script:packagesBefore = $null
    $script:undoing = $true
    try {
        if (-not $script:deviceBefore) { Remove-DeviceNode }
        foreach ($publishedName in @(Get-SunshineDriverPublishedNames)) {
            if ($before -contains $publishedName) { continue }
            Write-Host "[SunshineVirtualDisplay] The install failed; removing driver package $publishedName."
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/delete-driver', $publishedName, '/uninstall', '/force')
        }
        # Windows binds the device to the older package again.
        if ($script:deviceBefore) { Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') }
    } finally {
        # The recovery disables the device before it enables it, and can fail in between.
        $node = if ($script:deviceBefore) { (Get-SunshineDeviceHealth).Node }
        if ($node -and ($node.ConfigManagerErrorCode -eq 22) -ne $script:disabledBefore) {
            $change = if ($script:disabledBefore) { '/disable-device' } else { '/enable-device' }
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @($change, ([string]$node.DeviceID))
        }
    }
}

function Remove-DeviceNodeForHardwareId {
    param(
        [Parameter(Mandatory = $true)][string]$HardwareId,
        [Parameter(Mandatory = $true)][string]$Label
    )

    if (-not (Test-Path -LiteralPath $nefConc -PathType Leaf)) {
        Write-Host '[SunshineVirtualDisplay] nefconc.exe is missing; skipping device-node removal.'
        return
    }

    try {
        Write-Host "[SunshineVirtualDisplay] Removing $Label device node for $HardwareId."
        Invoke-DriverProcess -FilePath $nefConc -ArgumentList @('--remove-device-node', '--hardware-id', $HardwareId, '--class-guid', $classGuid)
    } catch {
        Write-Warning $_.Exception.Message
    }
}

function Remove-DeviceNode {
    Remove-DeviceNodeForHardwareId -HardwareId $hardwareId -Label 'Sunshine virtual display'
}

# Pyrovision: the driver's INF lets only LocalSystem (and the SunshineVirtualDisplayBroker
# service, which isn't shipped) open its control device. Run from an elevated shell, the
# self-test gets ERROR_ACCESS_DENIED (5), which no device restart or reboot changes. The
# engine opens it as the PyrovisionEngine service (LocalSystem), where it works.
function Test-ControlDeviceAccessDenied {
    param([string]$Output)
    if ([string]::IsNullOrWhiteSpace($Output) -or $Output -notmatch 'open control device failed:\s*\S+\s+native_error=5\b') {
        return $false
    }
    return -not [Security.Principal.WindowsIdentity]::GetCurrent().IsSystem
}

function Test-TemporaryVirtualDisplay {
    Write-Host '[SunshineVirtualDisplay] Running temporary display self-test.'
    $result = Invoke-DriverHealthProcess -FilePath $probePath -ArgumentList @('--self-test-temp', '1920', '1080', '60') -TimeoutSeconds 60
    if ($result.ExitCode -eq 0) {
        Write-Host '[SunshineVirtualDisplay] Temporary display self-test passed.'
        return $true
    }
    if (Test-ControlDeviceAccessDenied -Output $result.Output) {
        $script:controlDeviceAccessDenied = $true
    }

    if (-not [string]::IsNullOrWhiteSpace($result.Output)) {
        Write-Warning "[SunshineVirtualDisplay] Temporary display self-test failed with exit code $($result.ExitCode): $($result.Output)"
    } else {
        Write-Warning "[SunshineVirtualDisplay] Temporary display self-test failed with exit code $($result.ExitCode)."
    }
    return $false
}

function Get-SunshineDeviceInstanceId {
    try {
        $output = Invoke-DriverProcessCapture -FilePath $pnputil -ArgumentList @('/enum-devices', '/deviceid', $hardwareId, '/deviceids', '/drivers') -AllowedExitCodes @(0) -TimeoutSeconds 120
        foreach ($line in $output) {
            if ($line -match '^\s*Instance ID\s*:\s*(.+?)\s*$') {
                return $Matches[1].Trim()
            }
        }
    } catch {
        Write-Warning $_.Exception.Message
    }

    return $null
}

function Reset-SunshineVirtualDisplayDeviceNode {
    if ($script:rebootRequired) { return $false }
    Write-Host '[SunshineVirtualDisplay] Clean-restaging the driver and device node after failed runtime revive.'

    try {
        Stop-VirtualDisplayBrokerForDriverInstall
        Remove-DeviceNode
        if ($script:rebootRequired) { return $false }
        Remove-DriverPackage
        if ($script:rebootRequired) { return $false }
        Install-DriverPackage
        if ($script:rebootRequired) { return $false }
        if (-not (Wait-DriverStoreMatchesPackagedPayload -TimeoutSeconds 10)) {
            Write-DriverStorePayloadDiagnostics
            throw '[SunshineVirtualDisplay] DriverStore payload did not match the packaged driver after recovery restaging.'
        }

        Invoke-DriverProcess -FilePath $nefConc -ArgumentList @('--create-device-node', '--class-name', 'Display', '--class-guid', $classGuid, '--hardware-id', $hardwareId)
        if ($script:rebootRequired) { return $false }
        Install-DriverPackage
        if ($script:rebootRequired) { return $false }
        Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') -AllowedExitCodes @(0, 259, 3010)
        if ($script:rebootRequired) { return $false }
        Initialize-DriverStateRegistryAccess
        Start-VirtualDisplayBrokerIfNeeded

        if (Test-TemporaryVirtualDisplay) {
            Write-Host '[SunshineVirtualDisplay] Clean driver and device-node restaging restored the virtual display driver without a restart.'
            return $true
        }
    } catch {
        Write-Warning "[SunshineVirtualDisplay] Clean driver and device-node restaging failed: $($_.Exception.Message)"
    } finally {
        try {
            Start-VirtualDisplayBrokerIfNeeded
        } catch {
            Write-Warning $_.Exception.Message
        }
    }

    return $false
}

function Invoke-InstallerHealthCheck {
    # A successful old driver can answer the probe while a replacement is still
    # pending reboot. Health observations cannot cancel a native 3010 result.
    if ($script:rebootRequired) { return }
    if (Test-TemporaryVirtualDisplay) {
        return
    }
    if ($script:controlDeviceAccessDenied) {
        Write-Warning '[SunshineVirtualDisplay] VIRTUAL_DISPLAY_SERVICE_ONLY: The self-test could not open the virtual display driver (access denied): it is not running as the system account. The driver accepts only the engine running as the PyrovisionEngine service, so a restart or reboot does not change this. Installed or repaired by the Pyrovision Engine installer, the self-test runs as the system and passes; an engine started by hand streams the active display only.'
        return
    }

    $instanceId = Get-SunshineDeviceInstanceId
    if ([string]::IsNullOrWhiteSpace($instanceId)) {
        Write-Warning "[SunshineVirtualDisplay] Unable to resolve device instance ID for $hardwareId; attempting clean restaging."
    } else {
        Write-Host "[SunshineVirtualDisplay] Restarting device instance after failed temporary display self-test: $instanceId"
        $restart = Invoke-DriverHealthProcess -FilePath $pnputil -ArgumentList @('/restart-device', $instanceId) -TimeoutSeconds 120
        if ($restart.ExitCode -eq 3010) {
            $script:rebootRequired = $true
            return
        } elseif ($restart.ExitCode -ne 0) {
            if (-not [string]::IsNullOrWhiteSpace($restart.Output)) {
                Write-Warning "[SunshineVirtualDisplay] pnputil restart-device failed with exit code $($restart.ExitCode): $($restart.Output)"
            } else {
                Write-Warning "[SunshineVirtualDisplay] pnputil restart-device failed with exit code $($restart.ExitCode)."
            }
        }

        try {
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') -AllowedExitCodes @(0, 259, 3010)
        } catch {
            Write-Warning $_.Exception.Message
        }
        if ($script:rebootRequired) { return }
        if (Test-TemporaryVirtualDisplay) {
            return
        }

        Write-Host "[SunshineVirtualDisplay] Disabling/enabling device instance after failed restart revive: $instanceId"
        $disable = Invoke-DriverHealthProcess -FilePath $pnputil -ArgumentList @('/disable-device', $instanceId, '/force') -TimeoutSeconds 120
        if ($disable.ExitCode -eq 3010) {
            $script:rebootRequired = $true
            # Without this the device is still disabled after the restart.
            $null = Invoke-DriverHealthProcess -FilePath $pnputil -ArgumentList @('/enable-device', $instanceId) -TimeoutSeconds 120
            return
        } elseif ($disable.ExitCode -ne 0) {
            if (-not [string]::IsNullOrWhiteSpace($disable.Output)) {
                Write-Warning "[SunshineVirtualDisplay] pnputil disable-device failed with exit code $($disable.ExitCode): $($disable.Output)"
            } else {
                Write-Warning "[SunshineVirtualDisplay] pnputil disable-device failed with exit code $($disable.ExitCode)."
            }
        }

        $enable = Invoke-DriverHealthProcess -FilePath $pnputil -ArgumentList @('/enable-device', $instanceId) -TimeoutSeconds 120
        if ($enable.ExitCode -eq 3010) {
            $script:rebootRequired = $true
            return
        } elseif ($enable.ExitCode -ne 0) {
            if (-not [string]::IsNullOrWhiteSpace($enable.Output)) {
                Write-Warning "[SunshineVirtualDisplay] pnputil enable-device failed with exit code $($enable.ExitCode): $($enable.Output)"
            } else {
                Write-Warning "[SunshineVirtualDisplay] pnputil enable-device failed with exit code $($enable.ExitCode)."
            }
        }

        try {
            Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices') -AllowedExitCodes @(0, 259, 3010)
        } catch {
            Write-Warning $_.Exception.Message
        }
        if ($script:rebootRequired) { return }
        if (Test-TemporaryVirtualDisplay) {
            return
        }

        Write-Host '[SunshineVirtualDisplay] Recycling virtual display broker and UMDF host after failed PnP revive.'
        try {
            Restart-SunshineVirtualDisplayRuntime
        } catch {
            Write-Warning $_.Exception.Message
        }
        if ($script:rebootRequired) { return }
        if (Test-TemporaryVirtualDisplay) {
            return
        }
    }

    # Pyrovision: the clean restage would take the driver that was here before with it.
    if (@($script:packagesBefore).Count -gt 0) { throw '[SunshineVirtualDisplay] The new driver failed its self-test.' }
    if (Reset-SunshineVirtualDisplayDeviceNode) {
        return
    }
    # A restart can't help without the driver.
    if (-not $script:rebootRequired -and (@(Get-SunshineDriverPublishedNames).Count -eq 0 -or -not (Test-DeviceNodePresent))) {
        throw '[SunshineVirtualDisplay] The clean restage left no virtual display driver.'
    }

    $script:rebootRequired = $true
}

function Install-SunshineVirtualDisplayDriver {
    # Once Windows requests a reboot, only the common completion/service restore
    # path may run. Do not diagnose an old active payload as a failed replacement.
    if ($script:rebootRequired) { return }
    $driverPackageRefreshNeeded = Test-DriverPackageRefreshNeeded
    $deviceNodePresent = Test-DeviceNodePresent
    Stop-ApolloForDriverInstall
    Stop-VirtualDisplayBrokerForDriverInstall

    if ((-not $driverPackageRefreshNeeded) -and $deviceNodePresent) {
        Initialize-DriverStateRegistryAccess
        Invoke-InstallerHealthCheck
        return
    }

    Install-DriverPackage
    if ($script:rebootRequired) { return }

    # Pyrovision: the packages that were here stay until the device runs this one.
    if (-not (Wait-DriverStoreMatchesPackagedPayload -TimeoutSeconds 10)) {
        Write-DriverStorePayloadDiagnostics
        throw '[SunshineVirtualDisplay] Windows did not add this driver package.'
    }

    if (-not (Test-DeviceNodePresent)) {
        Write-Host '[SunshineVirtualDisplay] Creating device node.'
        Invoke-DriverProcess -FilePath $nefConc -ArgumentList @('--create-device-node', '--class-name', 'Display', '--class-guid', $classGuid, '--hardware-id', $hardwareId)
        if ($script:rebootRequired) { return }
        Install-DriverPackage
        if ($script:rebootRequired) { return }
    }

    Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/scan-devices')
    if ($script:rebootRequired) { return }
    Restart-SunshineVirtualDisplayRuntime
    if ($script:rebootRequired) { return }
    Assert-PackagedDriverInUse
    Initialize-DriverStateRegistryAccess
    Invoke-InstallerHealthCheck
}

if ($RegisterVulkanLayerOnly -and $UnregisterVulkanLayerOnly) {
    throw '[SunshineVirtualDisplay] RegisterVulkanLayerOnly and UnregisterVulkanLayerOnly cannot be used together.'
}

if ($RegisterVulkanLayerOnly) {
    Assert-VulkanLayerPackage
    if ($ValidateOnly) {
        Write-Host '[SunshineVirtualDisplay] Vulkan HDR layer package validated.'
        exit 0
    }

    Assert-Administrator
    Register-VulkanLayer
    Write-Host '[SunshineVirtualDisplay] Vulkan HDR layer registration complete.'
    exit 0
}

if ($UnregisterVulkanLayerOnly) {
    if ($ValidateOnly) {
        Write-Host '[SunshineVirtualDisplay] Vulkan HDR layer unregister action validated.'
        exit 0
    }

    Assert-Administrator
    Unregister-VulkanLayer
    Write-Host '[SunshineVirtualDisplay] Vulkan HDR layer unregister complete.'
    exit 0
}

if (-not $Uninstall -and -not $ValidateOnly) {
    try {
        $retainedComponent = -not (Test-SafeDriverInstall -InfPath $infPath -CatalogPath $catPath -HardwareId $hardwareId)
    } catch {
        # No service or driver mutation has occurred when the guard rejects.
        if ($InstallerBestEffort) {
            Write-Warning "[SunshineVirtualDisplay] VIRTUAL_DISPLAY_DRIVER_WARNING: Optional driver update skipped; driver state unchanged; virtual display may be unavailable. $($_.Exception.Message)"
            exit 0
        }
        throw
    }
    if ($retainedComponent) {
        try {
            Repair-RetainedSunshineDevice
        } catch {
            if (-not $InstallerBestEffort) { throw }
            Write-Warning "[SunshineVirtualDisplay] VIRTUAL_DISPLAY_DRIVER_WARNING: Retained-device repair did not complete; virtual display may be unavailable. $($_.Exception.Message)"
        }
        if ($InstallerBestEffort) { exit 0 }
        if (-not (Test-PackagedDriverInUse)) {
            Write-Warning '[SunshineVirtualDisplay] VIRTUAL_DISPLAY_DRIVER_KEPT: Another virtual display driver with the same version or a newer one stays; this one was not installed.'
            exit $driverKeptExitCode
        }
        Remove-ReplacedDriver
        exit 0
    }
}

Assert-Package

$pnputil = Resolve-SystemToolPath -ToolName 'pnputil.exe'

if ($ValidateOnly) {
    Write-Host '[SunshineVirtualDisplay] Driver installer package validated.'
    exit 0
}

Assert-Administrator

if ($Uninstall) {
    Write-Host '[SunshineVirtualDisplay] Removing device node.'
    # Let PnP removal unload the UMDF host. Forcing WUDFHost.exe closed records
    # a critical user-mode driver crash event even when the install succeeds.
    Unregister-VulkanLayer
    Remove-DeviceNode
    Remove-DriverPackage
    if ($CertificateOwned -eq '1') {
        Remove-CertificateIfPresent -StoreName 'TrustedPublisher'
        Remove-CertificateIfPresent -StoreName 'Root'
    } else {
        Write-Host '[SunshineVirtualDisplay] The driver certificate was trusted before Pyrovision Engine; it stays.'
    }
    if ($script:rebootRequired) {
        Write-DriverRestartRequired
        exit 3010
    }
    if ((Get-SunshineDeviceHealth).Node -or @(Get-SunshineDriverPublishedNames).Count -gt 0) {
        throw '[SunshineVirtualDisplay] The virtual display driver is still on this PC.'
    }
    Write-Host '[SunshineVirtualDisplay] Uninstall complete.'
    exit 0
}

# Pyrovision: no certificate goes into Root or TrustedPublisher, so Windows asks whether to install
# this publisher's driver. A "no" fails this step, before any service stops or device change.
$script:deviceBefore = Test-DeviceNodePresent
$nodeBefore = (Get-SunshineDeviceHealth).Node
$script:disabledBefore = [bool]($nodeBefore -and $nodeBefore.ConfigManagerErrorCode -eq 22)
$script:packagesBefore = @(Get-SunshineDriverPublishedNames)
try {
    Invoke-DriverProcess -FilePath $pnputil -ArgumentList @('/add-driver', $infPath) -AllowedExitCodes @(0, 3010)
} catch {
    # The trap above undoes the install, then ends with this result.
    $script:notConfirmed = Test-NotConfirmed $_.Exception.Message
    throw
}
# Pyrovision: no Vulkan HDR layer registration with the driver. The layer loads into every
# Vulkan program; the engine registers or removes it at start from its vulkan_hdr_layer
# setting (off by default). -RegisterVulkanLayerOnly still registers it on request.

Install-SunshineVirtualDisplayDriver
$script:packagesBefore = $null
Remove-ReplacedDriver
Start-VirtualDisplayBrokerIfNeeded
Start-ApolloServiceIfNeeded

Write-Host '[SunshineVirtualDisplay] Driver install complete.'
if ($script:rebootRequired) {
    Write-DriverRestartRequired
    exit 0
}
