param([Parameter(Mandatory=$true)][string]$OutputDirectory, [string]$Published200MsiPath = '')
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..'))
$source = Join-Path $repo 'packaging/windows/bootstrapper/VibeshineInstaller.cs'
$theme = Join-Path $repo 'packaging/windows/bootstrapper/PyrovisionTheme.cs'
$safeFs = Join-Path $repo 'packaging/windows/safe-fs/PyrovisionSafeFs.cs'
$sourceText = Get-Content -LiteralPath $source -Raw -Encoding UTF8
$namespace = if ($sourceText.Contains('namespace VibepolloInstaller')) { 'VibepolloInstaller' } else { 'VibeshineInstaller' }
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$harness = Join-Path $OutputDirectory 'migration-regression.cs'
[IO.File]::WriteAllText($harness, (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'migration_regression.cs') -Raw -Encoding UTF8).Replace('PRODUCT_NAMESPACE', $namespace), [Text.UTF8Encoding]::new($false))
$framework = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319'
$output = Join-Path $OutputDirectory 'migration-regression.exe'
$references = @()
foreach ($reference in @('System.dll','System.Core.dll','System.Data.dll','System.Xml.dll','System.Xaml.dll','System.Windows.Forms.dll','System.Runtime.Serialization.dll','WPF/WindowsBase.dll','WPF/PresentationCore.dll','WPF/PresentationFramework.dll','WPF/UIAutomationProvider.dll','WPF/UIAutomationTypes.dll')) { $references += '/reference:' + (Join-Path $framework $reference) }
& (Join-Path $framework 'csc.exe') /nologo /target:exe /main:MigrationRegression "/out:$output" @references $source $theme $safeFs $harness
if ($LASTEXITCODE -ne 0) { throw 'Production installer compilation failed' }
$wix = Join-Path ${env:ProgramFiles(x86)} 'WiX Toolset v3.14/bin'
if (!(Test-Path -LiteralPath (Join-Path $wix 'candle.exe'))) { throw 'WiX required for real MSI metadata regression' }
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'payload.txt'), 'Metadata fixture only; never install.')
$fixtureSource = @'
<?xml version="1.0" encoding="utf-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="{11111111-1111-1111-1111-111111111111}" Name="Metadata fixture - never install" Language="1033" Version="2.0.100" Manufacturer="Test" UpgradeCode="{33333333-3333-3333-3333-333333333333}">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perMachine"/>
    <MediaTemplate EmbedCab="yes"/>
    <Property Id="VIBESHINE_TRANSACTIONAL_REPLACEMENT" Value="1"/>
    <Property Id="VIBEPOLLO_TRANSACTIONAL_REPLACEMENT" Value="1"/>
    <Directory Id="TARGETDIR" Name="SourceDir"><Directory Id="ProgramFilesFolder"><Directory Id="INSTALL_ROOT" Name="FixtureNeverInstall">
      <Component Id="HostExecutable" Guid="{22222222-2222-2222-2222-222222222222}"><File Id="Host" Name="sunshine.exe" Source="$(var.FixtureRoot)/payload.txt" KeyPath="yes"/></Component>
    </Directory></Directory></Directory>
    <Feature Id="Application" Level="1"><ComponentRef Id="HostExecutable"/></Feature>
  </Product>
</Wix>
'@
$fixtureWxs = Join-Path $OutputDirectory 'metadata-fixture.wxs'
[IO.File]::WriteAllText($fixtureWxs, $fixtureSource)
& (Join-Path $wix 'candle.exe') -nologo "-dFixtureRoot=$OutputDirectory" -out (Join-Path $OutputDirectory 'metadata-fixture.wixobj') $fixtureWxs
if ($LASTEXITCODE -ne 0) { throw 'Metadata fixture WiX compile failed' }
$fixtureMsi = Join-Path $OutputDirectory 'metadata-fixture.msi'
& (Join-Path $wix 'light.exe') -nologo -sval -out $fixtureMsi (Join-Path $OutputDirectory 'metadata-fixture.wixobj')
if ($LASTEXITCODE -ne 0) { throw 'Metadata fixture WiX link failed' }
if ($Published200MsiPath) { $Published200MsiPath = [IO.Path]::GetFullPath($Published200MsiPath) }
& $output $fixtureMsi $Published200MsiPath
if ($LASTEXITCODE -ne 0) { throw 'Installer upgrade regression failed' }

# Compile an isolated copy of production source with only registry enumeration
# and external uninstaller launch stubbed. Execute the real competing-products
# dispatcher; no MSI install, process/service stop, or registry write occurs.
function Replace-TestMethod([string]$text, [string]$name, [string]$replacement) {
    $pattern = '(?ms)^    (?:private|public) static [^\r\n]+\b' + $name + '\(.*?^    \}\r?\n'
    $matches = [regex]::Matches($text, $pattern)
    if ($matches.Count -ne 1) { throw "Cannot locate production method $name" }
    return $text.Remove($matches[0].Index, $matches[0].Length).Insert($matches[0].Index, $replacement + "`n")
}
$dispatchSource = Replace-TestMethod $sourceText 'GetInstalledProductRegistrations' @'
    private static List<InstalledProductInfo> GetInstalledProductRegistrations(bool includeSunshine) {
      return LegacyDispatch.Products;
    }
'@
$dispatchSource = Replace-TestMethod $dispatchSource 'RunUninstallCommand' @'
    private static int RunUninstallCommand(InstalledProductInfo product, bool hiddenWindow, bool requestElevationIfNeeded) {
      LegacyDispatch.Calls++;
      LegacyDispatch.Elevated = requestElevationIfNeeded;
      return LegacyDispatch.ExitCode;
    }
'@
$dispatchSource = Replace-TestMethod $dispatchSource 'GetInstalledVibepolloProduct' @'
    public static InstalledProductInfo GetInstalledVibepolloProduct() {
      return LegacyDispatch.OwnProduct;
    }
'@
$dispatchPath = Join-Path $OutputDirectory 'dispatch-production.cs'
[IO.File]::WriteAllText($dispatchPath, $dispatchSource, [Text.UTF8Encoding]::new($false))
$dispatchHarness = @'
using System;
using System.Collections.Generic;
using System.Reflection;
using PRODUCT_NAMESPACE;
internal static class LegacyDispatch {
  internal static List<InstallerRunner.InstalledProductInfo> Products;
  internal static InstallerRunner.InstalledProductInfo OwnProduct;
  internal static int Calls, ExitCode;
  internal static bool Elevated;
  static void Check(bool value, string name) { if (!value) throw new Exception(name); }
  static void Main() {
    var method = typeof(InstallerRunner).GetMethod("UninstallCompetingProducts", BindingFlags.Static | BindingFlags.NonPublic);
    // Pyrovision: only our own earlier install is uninstalled before an install.
    foreach (var perUser in new[] {false, true}) {
      foreach (var phase in new[] {"install_remove_competing", "cli_remove_competing"}) {
        foreach (var code in new[] {0, 3010, 1603}) {
          Products = new List<InstallerRunner.InstalledProductInfo> { new InstallerRunner.InstalledProductInfo {
            Kind = InstallerRunner.InstalledProductKind.Vibepollo, IsPerUser = perUser, IsWindowsInstaller = false, RegistryPath = "PyrovisionEngine", UninstallString = "legacy.exe /S" } };
          Calls = 0; ExitCode = code; Elevated = false;
          var result = (InstallerResult)method.Invoke(null, new object[] { phase, true, true });
          Check(Calls == 1, "our own earlier install must reach its uninstaller during " + phase);
          Check(result.ExitCode == code, "preserve success, reboot, and failure outcomes");
          Check(Elevated == !perUser, "preserve HKCU command elevation restriction");
        }
      }
    }
    Console.WriteLine("12 production own-product uninstall dispatch scenarios passed (launch boundary stubbed).");
    // Pyrovision: a user's Apollo or Sunshine is never uninstalled, even when classified as such.
    foreach (var kind in new[] {InstallerRunner.InstalledProductKind.Apollo, InstallerRunner.InstalledProductKind.Sunshine, InstallerRunner.InstalledProductKind.Vibeshine}) {
      foreach (var phase in new[] {"install_remove_competing", "cli_remove_competing"}) {
        Products = new List<InstallerRunner.InstalledProductInfo> { new InstallerRunner.InstalledProductInfo {
          Kind = kind, IsPerUser = false, IsWindowsInstaller = false, RegistryPath = kind.ToString(), UninstallString = "legacy.exe /S" } };
        Calls = 0; ExitCode = 1603; Elevated = false;
        var result = (InstallerResult)method.Invoke(null, new object[] { phase, true, true });
        Check(Calls == 0 && result.ExitCode == 0, kind + " must never be uninstalled during " + phase);
      }
    }
    var kindOf = typeof(InstallerRunner).GetMethod("GetInstalledProductKind", BindingFlags.Static | BindingFlags.NonPublic);
    foreach (var name in new[] {"Sunshine", "Apollo", "Vibepollo", "Vibeshine", "Vibeshine 1.4", " vibepollo "}) {
      Check((InstallerRunner.InstalledProductKind)kindOf.Invoke(null, new object[] {name}) == InstallerRunner.InstalledProductKind.Unknown, name + " is not our product");
      Check(InstallerRunner.IsOtherStreamHostName(name), name + " blocks the install");
    }
    Check((InstallerRunner.InstalledProductKind)kindOf.Invoke(null, new object[] {"Pyrovision"}) == InstallerRunner.InstalledProductKind.Vibepollo, "Pyrovision is our product");
    // r18-r24 "Pyrovision Engine" (same UpgradeCode) goes through the MSI's MajorUpgrade, not this cleanup
    Check((InstallerRunner.InstalledProductKind)kindOf.Invoke(null, new object[] {"Pyrovision Engine"}) == InstallerRunner.InstalledProductKind.Unknown, "Pyrovision Engine is left to the MSI's MajorUpgrade");
    foreach (var name in new[] {"Pyrovision Engine", "Apollo Justice", "Sunshine Browser", "", null}) {
      Check(!InstallerRunner.IsOtherStreamHostName(name), (name ?? "(none)") + " does not block the install");
    }
    Check(string.Equals(InstallerRunner.DefaultInstallDirectory, System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Pyrovision"), StringComparison.OrdinalIgnoreCase), "default install folder is Program Files\\Pyrovision");
    Console.WriteLine("9 other-host dispatch scenarios and 20 product-name checks passed: other hosts are never uninstalled and block the install.");
    // 0080: Pyrovision installs only in Program Files\Pyrovision; the earlier install's folder is never
    // passed on (PreserveCliInstallDirectory is gone) and INSTALL_ROOT on the command line is refused (87)
    Check(typeof(InstallerRunner).GetMethod("PreserveCliInstallDirectory", BindingFlags.Static | BindingFlags.NonPublic) == null, "no earlier install folder is passed on");
    Console.WriteLine("1 install-folder check passed: the earlier folder is never passed on.");
  }
}
'@
$dispatchHarnessPath = Join-Path $OutputDirectory 'dispatch-regression.cs'
[IO.File]::WriteAllText($dispatchHarnessPath, $dispatchHarness.Replace('PRODUCT_NAMESPACE', $namespace), [Text.UTF8Encoding]::new($false))
$dispatchOutput = Join-Path $OutputDirectory 'dispatch-regression.exe'
& (Join-Path $framework 'csc.exe') /nologo /target:exe /main:LegacyDispatch "/out:$dispatchOutput" @references $dispatchPath $theme $safeFs $dispatchHarnessPath
if ($LASTEXITCODE -ne 0) { throw 'Production legacy dispatcher compilation failed' }
& $dispatchOutput
if ($LASTEXITCODE -ne 0) { throw 'Legacy uninstall dispatcher regression failed' }

# Run the shared full-source rollback/transactional dispatch regression too.
& (Join-Path $PSScriptRoot 'test_bootstrap_rollback.ps1') -OutputDirectory (Join-Path $OutputDirectory 'rollback')

[xml]$patch = Get-Content -LiteralPath (Join-Path $repo 'packaging/windows/wix/patch_custom_actions.wxs') -Raw
[xml]$custom = Get-Content -LiteralPath (Join-Path $repo 'packaging/windows/wix/custom_actions.wxs') -Raw
$ns = New-Object Xml.XmlNamespaceManager($custom.NameTable)
$ns.AddNamespace('w', 'http://schemas.microsoft.com/wix/2006/wi')
foreach ($action in @('MigrateConfig','SetMigrateConfig','RunInstallerMigrations','SetRunInstallerMigrations','RemoveConflictingProducts')) {
    if ($patch.SelectNodes("//Custom[@Action='$action']").Count -ne 1 -or $custom.SelectNodes("//w:CustomAction[@Id='$action']", $ns).Count -ne 1) { throw "Existing MSI action must remain authored and scheduled: $action" }
}
# Pyrovision: the MSI never offers to uninstall a user's Sunshine (it blocks instead).
foreach ($action in @('AskUninstallLegacySunshine','WaitForLegacyUninstall','BlockUserCancelledLegacy','BlockLegacySunshineStillPresent')) {
    if ($patch.SelectNodes("//Custom[@Action='$action']").Count -ne 0) { throw "Pyrovision Engine must not schedule the legacy Sunshine uninstall flow: $action" }
}
if (!(Test-Path -LiteralPath (Join-Path $repo 'packaging/windows/wix/remove_conflicting_products.vbs'))) { throw 'Missing script: remove_conflicting_products.vbs' }
# Pyrovision: the legacy take-over scripts are not shipped at all.
foreach ($script in @('ask_uninstall_legacy_sunshine.vbs','wait_for_legacy_uninstall.vbs','ask_uninstall_apollo.vbs','wait_for_apollo_uninstall.vbs')) {
    if (Test-Path -LiteralPath (Join-Path $repo "packaging/windows/wix/$script")) { throw "Legacy take-over script still present: $script" }
}
if ($sourceText.Contains('UpgradeSourcePreUninstallVersion') -or $sourceText.Contains('RunWithBootstrapMigration')) { throw 'Superseded broad migration/version workaround remains' }
if ($namespace -eq 'VibepolloInstaller') {
    # Pyrovision: never touch a user's Apollo (its ARP entries or its ApolloService).
    foreach ($component in @('RemoveLegacyApolloUninstallKey','CtlStopApolloLegacy')) {
        if ($custom.SelectNodes("//w:Component[@Id='$component']", $ns).Count -ne 0 -or $patch.SelectNodes("//ComponentRef[@Id='$component']").Count -ne 0) { throw "Pyrovision Engine must not author $component" }
    }
}
# Pyrovision: services the MSI controls are ours only; quiet process kills are limited to
# our install folder; firewall rules open our stream ports from the local subnet on every profile.
foreach ($node in $custom.SelectNodes('//w:ServiceInstall | //w:ServiceControl', $ns)) {
    if ($node.GetAttribute('Name') -ne 'PyrovisionEngine') { throw "MSI controls a service that is not ours: $($node.GetAttribute('Name'))" }
}
foreach ($id in @('SetStopSvcQuietImmediate','SetStopSvcQuiet','SetStartSvcQuiet','SetRemoveServiceQuiet','SetKillProcsQuietImmediate','SetKillProcsQuiet')) {
    $value = $custom.SelectSingleNode("//w:CustomAction[@Id='$id']", $ns).GetAttribute('Value')
    foreach ($foreign in @('ApolloService','SunshineService','VibeshineService','ApolloSvc','delete sunshinesvc')) {
        if ($value.Contains($foreign)) { throw "$id acts on another host: $foreign" }
    }
    if ($id -like 'SetKillProcs*' -and !$value.Contains("(`$d -icontains [IO.Path]::GetDirectoryName(`$_.Path))")) { throw "$id must only stop processes directly in our install folder or its tools folder" }
}
$firewall = @($custom.SelectNodes("//*[local-name()='FirewallException']"))
# 0.2.0: the app makes the firewall rules (PvFirewall runs pyrovision.exe --admin firewall); the MSI authors none
if ($firewall.Count -ne 0) { throw 'The MSI must not author FirewallException rules: the app makes them.' }
Write-Output 'Existing MSI uninstall/configuration actions and focused upgrade workaround checks passed.'
