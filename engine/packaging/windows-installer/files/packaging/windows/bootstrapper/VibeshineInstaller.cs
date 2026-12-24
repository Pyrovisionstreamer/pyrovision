using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using Microsoft.Win32;
using System.Reflection;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace VibepolloInstaller {
  internal static class BuildFlavor {
#if UNINSTALL_ONLY
    public static readonly bool IsUninstallOnly = true;
#else
    public static readonly bool IsUninstallOnly = false;
#endif
  }

  internal static class Program {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SetCurrentProcessExplicitAppUserModelID(string appID);

    private static void TrySetExplicitAppUserModelId() {
      try {
        SetCurrentProcessExplicitAppUserModelID(ShellIdentity.InstallerAppUserModelId);
      } catch {
      }
    }

    [STAThread]
    private static int Main(string[] args) {
      if (InstallerArguments.IsHelpRequested(args)) {
        InstallerArguments.WriteHelp();
        return 0;
      }

      var parsed = InstallerArguments.Parse(args);
      if (BuildFlavor.IsUninstallOnly) {
        parsed.UninstallUiRequested = true;
      }
      if (parsed.UninstallUiRequested && !parsed.ShowUi && !parsed.InternalElevatedUninstall) {
        // Pyrovision: the MSI's defaults unless a property on the command line says otherwise
        // (uninstall.exe /quiet FACTORYRESET=1 ...), the same as the screen and msiexec /x.
        var uninstallResult = InstallerRunner.RunInteractiveUninstall(parsed, UninstallChoices.FromProperties(parsed.ForwardedArguments));
        if (!string.IsNullOrWhiteSpace(uninstallResult.Message)) {
          Console.WriteLine(uninstallResult.Message);
        }
        foreach (var kept in uninstallResult.Leftovers ?? new List<LeftoverItem>()) {
          Console.WriteLine(kept.ToLine());
        }
        return uninstallResult.ExitCode == 1605 ? 0 : uninstallResult.ExitCode;
      }
      if (parsed.InternalElevatedInstall) {
        InstallerRunner.AppStartedByWindow = true;
        var installPath = string.IsNullOrWhiteSpace(parsed.InternalInstallPath)
          ? InstallerRunner.DefaultInstallDirectory
          : parsed.InternalInstallPath;
        var internalInstall = InstallerRunner.RunInteractiveInstall(
          parsed,
          installPath,
          parsed.InternalInstallVirtualDisplay,
          parsed.InternalInstallVirtualGamepad,
          parsed.InternalInstallUsbIpTransport,
          parsed.InternalInstallSaveLogs,
          false);
        InstallerRunner.TryWriteInternalInstallResult(parsed.InternalInstallResultPath, internalInstall);
        return internalInstall.ExitCode;
      }

      if (parsed.InternalElevatedUninstall) {
        var internalUninstall = InstallerRunner.RunInteractiveUninstall(
          parsed,
          parsed.InternalUninstallChoices,
          allowSelfElevation: false);
        InstallerRunner.TryWriteInternalInstallResult(parsed.InternalUninstallResultPath, internalUninstall);
        return internalUninstall.ExitCode;
      }

      if (!parsed.ShowUi) {
        var cliResult = InstallerRunner.RunCli(parsed);
        InstallerRunner.TryWriteInternalInstallResult(parsed.InternalInstallResultPath, cliResult);
        if (string.IsNullOrWhiteSpace(parsed.InternalInstallResultPath)) {
          // The process the user started (an elevated child reports to it instead)
          InstallerRunner.TryWriteQuietFailureLog(cliResult);
          InstallerRunner.ApplyQuietStartAtLogin(parsed, cliResult);
        }
        if (!string.IsNullOrWhiteSpace(cliResult.Message)) {
          Console.WriteLine(cliResult.Message);
        }
        return cliResult.ExitCode;
      }

      TrySetExplicitAppUserModelId();

      var app = new Application {
        ShutdownMode = ShutdownMode.OnMainWindowClose
      };
      var window = new InstallerWindow(parsed);
      app.Run(window);
      return window.ProcessExitCode;
    }
  }

  internal sealed class InstallerDriverSelections {
    public bool DisplayEnabled { get; private set; }
    public bool GamepadEnabled { get; private set; }
    private readonly Action<string, bool> _save;
    public InstallerDriverSelections(Func<string, int?> read, Action<string, bool> save) {
      // Pyrovision (0271): the setup installs no driver, so a saved "DisplayEnabled" (1 on every PC
      // an earlier setup gave the display driver) is not read.
      DisplayEnabled = false;
      // Pyrovision: the gamepad driver only when chosen (saved as 1); it is off by default. Saved
      // under a new name: "GamepadEnabled" holds 1 on every PC whose earlier install took the old
      // default (on), which would turn the failing driver on again at the upgrade.
      GamepadEnabled = read(GamepadChoiceName) == 1;
      _save = save;
    }
    public void SelectDisplay(bool selected) { DisplayEnabled = selected; _save("DisplayEnabled", selected); }
    public void SelectGamepad(bool selected) { GamepadEnabled = selected; _save(GamepadChoiceName, selected); }
    internal const string GamepadChoiceName = "GamepadDriverChosen";
  }
  internal static class InstallerDriverSelectionStore {
    private const string KeyPath = @"SOFTWARE\Pyrovision\Engine\Installer\DriverSelections";
    public static InstallerDriverSelections Load() { return new InstallerDriverSelections(Read, Save); }
    private static int? Read(string name) {
      try {
        using (var user = Registry.CurrentUser.OpenSubKey(KeyPath)) {
          var value = Parse(user == null ? null : user.GetValue(name));
          if (value.HasValue) return value;
        }
        using (var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var key = machine.OpenSubKey(KeyPath)) { return Parse(key == null ? null : key.GetValue(name)); }
      } catch { return null; }
    }
    internal static int? Parse(object value) {
      int number;
      return value != null && int.TryParse(Convert.ToString(value), out number) && (number == 0 || number == 1) ? (int?)number : null;
    }
    private static void Save(string name, bool selected) {
      // Draft choices survive cancel/reopen; MSI commits machine choices only
      // after an authorized install. This never touches certificate trust.
      try { using (var key = Registry.CurrentUser.CreateSubKey(KeyPath)) { key.SetValue(name, selected ? "1" : "0", RegistryValueKind.String); } }
      catch { /* A restricted profile still retains this window's choices. */ }
    }
  }

  // Pyrovision (step 4): the setup and uninstall screens of docs/design/Installer.dc.html and
  // Uninstall.dc.html. One window, one page at a time: welcome (or update) › licence › progress
  // › done or error; uninstall: confirm › progress › done. The install logic is InstallerRunner's,
  // unchanged; the pages only call it. Colours, the font and the focus ring are PyrovisionTheme's.
  internal sealed class InstallerWindow : Window {
    private enum SetupPage {
      Welcome,
      Licence,
      Upgrade,
      Progress,
      Done,
      Error,
      UninstallConfirm,
      UninstallDone,
      NotInstalled
    }

    private enum ButtonKind {
      Primary,
      Secondary,
      Danger,
      Small,
      Link
    }

    // One line of the progress list: its words while waiting or running and when done, and the
    // MSI log actions that mean it has started.
    private sealed class ProgressStep {
      public string Now;
      public string Done;
      public string[] Markers;
      public Grid Dot;
      public TextBlock Label;
    }

    // The bar over the progress list. A Border has no automation peer, so a screen reader would
    // find nothing here.
    private sealed class StepTrack : Border {
      public int Finished { get; private set; }
      public int Count { get; private set; }

      public void SetSteps(int finished, int count) {
        var before = Finished;
        Finished = finished;
        Count = count;
        // No peer yet: nothing has asked for one
        var peer = UIElementAutomationPeer.FromElement(this);
        if (peer != null && before != finished) {
          peer.RaisePropertyChangedEvent(RangeValuePatternIdentifiers.ValueProperty, (double)before, (double)finished);
        }
      }

      protected override AutomationPeer OnCreateAutomationPeer() {
        return new StepTrackPeer(this);
      }
    }

    // A read-only progress bar: the finished steps of all of them, as the bar is filled.
    private sealed class StepTrackPeer : FrameworkElementAutomationPeer, IRangeValueProvider {
      public StepTrackPeer(StepTrack track) : base(track) {
      }

      private StepTrack Track {
        get { return (StepTrack)Owner; }
      }

      protected override AutomationControlType GetAutomationControlTypeCore() {
        return AutomationControlType.ProgressBar;
      }

      protected override string GetClassNameCore() {
        return "StepTrack";
      }

      public override object GetPattern(PatternInterface patternInterface) {
        return patternInterface == PatternInterface.RangeValue ? this : base.GetPattern(patternInterface);
      }

      public double Value {
        get { return Track.Finished; }
      }

      public double Minimum {
        get { return 0; }
      }

      public double Maximum {
        get { return Track.Count; }
      }

      public bool IsReadOnly {
        get { return true; }
      }

      // No steps to take: the value can't be set
      public double SmallChange {
        get { return double.NaN; }
      }

      public double LargeChange {
        get { return double.NaN; }
      }

      public void SetValue(double value) {
        throw new InvalidOperationException();
      }
    }

    private readonly InstallerArguments _arguments;
    private readonly InstallerDriverSelections _driverSelections;
    private readonly Version _bundleVersion;
    private readonly InstallerRunner.InstalledProductInfo _installedProduct;
    // An earlier Pyrovision made of separate parts (0.1.x, e21: the engine's MSI under our
    // UpgradeCode, named "Pyrovision Engine", and/or the separate Pyrovision Host) that isn't
    // _installedProduct. Only the pages use it: the Update page, its title, text and button, and the
    // done page's text (VM 0021 #13). The install itself is the same as before (the MSI's upgrade and
    // pyrovision-app.ps1 replace those parts), and the Update page offers no Uninstall then.
    private readonly bool _earlierSeparateInstall;
    private InstallerRunner.PayloadMsiInfo _payloadMsiInfo;
    private readonly string _licenseText;
    private readonly string _appLicenseText;
    private readonly string _preferredInstallDirectory;
    private readonly bool _useSudoVdaSelectedInConfig;
    private readonly bool _showInstallDisplayDriverOption;
    private readonly bool _showInstallVirtualGamepadOption;
    private readonly bool _showInstallUsbIpTransportOption;
    private readonly bool _uninstallUiRequested;

    // Driver options (setup: Welcome or Update › Driver options), kept across pages.
    private readonly StackPanel _driverOptionsPanel;
    private readonly CheckBox _virtualDisplayDriverCheckBox;
    private readonly RadioButton _standardDisplayDriverRadio;
    private readonly RadioButton _fallbackDisplayDriverRadio;
    private readonly CheckBox _virtualGamepadDriverCheckBox;
    private readonly CheckBox _usbIpTransportCheckBox;

    // Uninstall (owner decision 2026-11-08): one toggle for each thing Pyrovision put on this PC
    // that could stay, each worded "Remove …" so on always means remove, each an MSI property
    // (UninstallChoices). Pairings and settings default to off (kept), everything else to on.
    private readonly StackPanel _uninstallChoicesPanel;
    private readonly CheckBox _removeDisplayDriverCheckBox;
    private readonly CheckBox _removeGamepadDriverCheckBox;
    private readonly CheckBox _removeSettingsCheckBox;
    private readonly TextBlock _removeSettingsHelpText;
    private readonly CheckBox _removeLogsCheckBox;
    private readonly CheckBox _removeStartAtLoginCheckBox;
    private readonly CheckBox _removeAppDataCheckBox;

    private readonly CheckBox _openNowCheckBox;
    // The done page's "Start Pyrovision when I sign in" (owner, 2026-11-12): ticked by default
    private readonly CheckBox _startAtLoginCheckBox;

    // Frame: title bar, the page body (scrolls when the window is small), the footer.
    private readonly Button _titleCloseButton;
    private readonly ScrollViewer _bodyScroll;
    private readonly Border _noteRow;
    private readonly Border _footer;
    private readonly StackPanel _footerLeft;
    private readonly StackPanel _footerRight;
    private SetupPage _page;
    private string _pageTitle = string.Empty;
    private string _pageMessage = string.Empty;
    private Control _pageFocus;
    private Button _installPrimaryButton;
    private UninstallChoices _lastUninstallChoices = UninstallChoices.Defaults();
    private InstallerResult _lastResult;
    private string _lastFailureDetail;
    private bool _lastOperationWasUninstall;

    // Progress page
    private readonly List<ProgressStep> _progressSteps = new List<ProgressStep>();
    private StepTrack _progressTrack;
    private ColumnDefinition _progressDoneColumn;
    private ColumnDefinition _progressLeftColumn;
    private TextBlock _progressFooterText;
    private int _progressIndex;
    private DispatcherTimer _progressTimer;
    private DateTime _progressStartUtc;
    private string _progressLogPattern;
    private string _progressLogPath;
    private long _progressLogOffset;
    private Encoding _progressLogEncoding;
    private string _progressLogTail = string.Empty;
    private bool _progressPollBusy;

    // Overlay: a dialog centred in this window (licence text, driver options, low disk space).
    private readonly Grid _overlayGrid;
    private readonly TextBlock _overlayTitleText;
    private readonly TextBlock _overlayMessageText;
    private readonly TextBlock _overlayHintText;
    private readonly ProgressBar _overlayAutoCloseProgressBar;
    private readonly StackPanel _overlayContentHost;
    private readonly Button _overlayPrimaryButton;
    private readonly Button _overlaySecondaryButton;
    private TaskCompletionSource<string> _overlayTcs;
    private DispatcherTimer _overlayAutoCloseTimer;
    private int _overlayAutoCloseSecondsRemaining;
    private int _overlayAutoCloseTotalSeconds;
    private DateTime _overlayAutoCloseDeadlineUtc;
    private bool _isBusy;

    private static readonly IntPtr HWND_TOPMOST = new IntPtr(-1);
    private static readonly IntPtr HWND_NOTOPMOST = new IntPtr(-2);
    private const uint SWP_NOMOVE = 0x0002;
    private const uint SWP_NOSIZE = 0x0001;
    private const uint SWP_NOACTIVATE = 0x0010;
    private const int SW_RESTORE = 9;

    // The app's own licence (GPL-3.0-only since 2026-12-11), embedded by build_bootstrapper.ps1
    // from the app's LICENSE; License.txt is the streaming service's GPL. Neither takes a tick:
    // the GPL needs no acceptance to run a program (section 9), so the licence page only shows
    // them and an update never comes back to it. Older setups kept the accepted app licence's
    // hash in HKCU\Software\Pyrovision\Setup (AcceptedAppLicence); this one neither reads nor
    // writes it, and leaves it there for an older setup run later.
    private const string AppLicenseResourceName = "AppLicense.txt";
    // "Get source": the streaming service's Corresponding Source (GPL-3.0 section 6(d)) for this
    // exact engine version: upstream Vibepollo at the pinned commit, our patches and the build
    // scripts. The app card's "Get source" opens the same link (one source link, built from
    // the tag; docs/release.md says where a release carries the app's source). The one place
    // this URL is written.
    // Until the public pyrovision repo opens at full release, it is the GPL source bundle on the
    // testers' release page of this build: the release step fills in the release's tag
    // (build_bootstrapper.ps1 -ReleaseTag, docs/release.md "Windows GPL source bundle"); a build
    // without one opens the list of releases (SourceOfferLink). At full release this constant
    // switches to the public pyrovision repo's release of the same tag (Pyrovisionstreamer/
    // pyrovision, releases/tag/<tag>), whose source archive and bundle are the same files.
    private const string SourceOfferUrl = "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/@PYROVISION_RELEASE_TAG@";

    private static readonly Style FocusRingStyle = CreateFocusRingStyle(14, 5);
    private static readonly Style ToggleFocusRingStyle = CreateFocusRingStyle(8, 4);

    public int ProcessExitCode { get; private set; }

    public InstallerWindow(InstallerArguments arguments) {
      _arguments = arguments;
      InstallerRunner.AppStartedByWindow = true;
      _driverSelections = InstallerDriverSelectionStore.Load();
      _bundleVersion = Assembly.GetExecutingAssembly().GetName().Version ?? new Version(0, 0, 0, 0);
      _licenseText = LoadEmbeddedLicenseText();
      _appLicenseText = LoadEmbeddedText(AppLicenseResourceName,
        "This test build has no copy of the app's licence. Pyrovision installs it in licenses\\pyrovision.");
      _installedProduct = InstallerRunner.GetInstalledVibepolloProduct();
      _earlierSeparateInstall = _installedProduct == null && !BuildFlavor.IsUninstallOnly
        && InstallerRunner.HasEarlierSeparatePyrovision();
      // Read the payload metadata before the UI chooses its version text and
      // install button label.  MsiOpenPackageEx uses ignore-machine-state below
      // so this inspects the package database without triggering maintenance on
      // already-installed products.
      _payloadMsiInfo = InstallerRunner.TryGetPayloadMsiInfo(_arguments);
      _preferredInstallDirectory = ResolvePreferredInstallDirectory();
      _useSudoVdaSelectedInConfig = IsSudoVdaSelectedInConfiguration(_preferredInstallDirectory);
      _uninstallUiRequested = BuildFlavor.IsUninstallOnly || arguments.UninstallUiRequested;
      // Pyrovision (0271): the setup installs no driver, so it shows no driver option. The MSI's
      // rows need PvSetupInstallsDrivers = "1", which it never is.
      _showInstallDisplayDriverOption = false;
      _showInstallVirtualGamepadOption = false;
      _showInstallUsbIpTransportOption = false;

      // The uninstaller has no payload: its title names the installed product's version (0.2.3), not
      // its own file's (2.1.<release>) (VM 0021 #10)
      Title = BuildFlavor.IsUninstallOnly ? BuildUninstallTitle() : "Pyrovision setup " + GetTargetVersionText();
      // WorkArea and WPF window dimensions are both device-independent units.
      // Keep the initial window on screen even with a large display scale.
      var workArea = SystemParameters.WorkArea;
      Width = Math.Min(600, workArea.Width);
      Height = Math.Min(540, workArea.Height);
      MinWidth = Math.Min(480, workArea.Width);
      MinHeight = Math.Min(400, workArea.Height);
      WindowStartupLocation = WindowStartupLocation.CenterScreen;
      // A fixed window (the boards' size). A resizable one keeps WS_THICKFRAME, and without a
      // caption (WindowStyle.None) Windows 10 and 11 paint the top of that sizing frame as a light
      // bar above our title row (tester 1, release 50); the grip went with it.
      ResizeMode = ResizeMode.NoResize;
      WindowStyle = WindowStyle.None;
      AllowsTransparency = false;
      Background = PyrovisionTheme.WindowBackground;
      BorderBrush = PyrovisionTheme.WindowBorder;
      BorderThickness = new Thickness(1);
      FontFamily = PyrovisionTheme.FontFamily;
      Foreground = PyrovisionTheme.TextPrimary;
      UseLayoutRounding = true;

      var root = new Grid {
        Background = PyrovisionTheme.PageBackground
      };
      root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
      root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
      root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
      root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
      Content = root;

      // Title bar (.su-bar): the mark, "Pyrovision setup", minimise and close.
      var titleBar = new Border {
        Height = 40,
        Background = PyrovisionTheme.TitleBarBackground,
        BorderBrush = PyrovisionTheme.TitleBarBorder,
        BorderThickness = new Thickness(0, 0, 0, 1)
      };
      titleBar.MouseLeftButtonDown += TitleBarMouseLeftButtonDown;
      Grid.SetRow(titleBar, 0);
      root.Children.Add(titleBar);

      var titleGrid = new Grid();
      titleGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
      titleGrid.ColumnDefinitions.Add(new ColumnDefinition());
      titleGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
      titleGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
      titleBar.Child = titleGrid;

      var titleMark = CreateMark(18, 2.6, false);
      titleMark.Margin = new Thickness(14, 0, 10, 0);
      titleMark.VerticalAlignment = VerticalAlignment.Center;
      titleGrid.Children.Add(titleMark);

      var titleBarText = new TextBlock {
        Text = "Pyrovision setup",
        Foreground = PyrovisionTheme.TitleBarCaption,
        FontSize = 13,
        VerticalAlignment = VerticalAlignment.Center
      };
      Grid.SetColumn(titleBarText, 1);
      titleGrid.Children.Add(titleBarText);

      var titleMinimizeButton = CreateTitleButton(Geometry.Parse("M6,12 L18,12"), "Minimize");
      titleMinimizeButton.Margin = new Thickness(0, 6, 2, 6);
      titleMinimizeButton.MouseEnter += TitleMinimizeMouseEnter;
      titleMinimizeButton.MouseLeave += TitleButtonMouseLeave;
      titleMinimizeButton.Click += MinimizeClicked;
      Grid.SetColumn(titleMinimizeButton, 2);
      titleGrid.Children.Add(titleMinimizeButton);

      _titleCloseButton = CreateTitleButton(Geometry.Parse("M6,6 L18,18 M18,6 L6,18"), "Close");
      _titleCloseButton.Margin = new Thickness(0, 6, 8, 6);
      _titleCloseButton.MouseEnter += TitleCloseMouseEnter;
      _titleCloseButton.MouseLeave += TitleButtonMouseLeave;
      _titleCloseButton.Click += (sender, eventArgs) => Close();
      Grid.SetColumn(_titleCloseButton, 3);
      titleGrid.Children.Add(_titleCloseButton);

      // Body: one page at a time. Only the body scrolls; the footer always keeps its height.
      _bodyScroll = new ScrollViewer {
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
        Focusable = false
      };
      Grid.SetRow(_bodyScroll, 1);
      root.Children.Add(_bodyScroll);

      // The stream note's row (ShowStreamNote), empty and without height until a stream is found
      _noteRow = new Border();
      Grid.SetRow(_noteRow, 2);
      root.Children.Add(_noteRow);

      // Footer (.su-foot): actions on the right; Close, Uninstall, Save report or a short note
      // on the left.
      _footer = new Border {
        Background = PyrovisionTheme.FooterBackground,
        BorderBrush = PyrovisionTheme.FooterBorder,
        BorderThickness = new Thickness(0, 1, 0, 0),
        Padding = new Thickness(20, 14, 20, 14),
        MinHeight = 69
      };
      Grid.SetRow(_footer, 3);
      root.Children.Add(_footer);
      var footerDock = new DockPanel { LastChildFill = true };
      _footer.Child = footerDock;
      _footerLeft = new StackPanel {
        Orientation = Orientation.Horizontal,
        VerticalAlignment = VerticalAlignment.Center
      };
      DockPanel.SetDock(_footerLeft, Dock.Left);
      footerDock.Children.Add(_footerLeft);
      _footerRight = new StackPanel {
        Orientation = Orientation.Horizontal,
        HorizontalAlignment = HorizontalAlignment.Right,
        VerticalAlignment = VerticalAlignment.Center
      };
      footerDock.Children.Add(_footerRight);

      // Overlay: a dialog centred in this window (Dialog.dc.html). The "During a stream" rule
      // (pop-ups top right) is about the streamed picture; setup draws nothing there.
      _overlayGrid = new Grid {
        Background = PyrovisionTheme.OverlayScrim,
        Visibility = Visibility.Collapsed
      };
      Panel.SetZIndex(_overlayGrid, 50);
      Grid.SetRowSpan(_overlayGrid, 4);
      root.Children.Add(_overlayGrid);

      var overlayCard = new Border {
        CornerRadius = new CornerRadius(20),
        Padding = new Thickness(22, 20, 22, 18),
        Background = PyrovisionTheme.DialogBackground,
        BorderBrush = PyrovisionTheme.DialogBorder,
        BorderThickness = new Thickness(1),
        HorizontalAlignment = HorizontalAlignment.Stretch,
        VerticalAlignment = VerticalAlignment.Center,
        Margin = new Thickness(20),
        MaxWidth = 520
      };
      KeyboardNavigation.SetTabNavigation(overlayCard, KeyboardNavigationMode.Cycle);
      _overlayGrid.Children.Add(overlayCard);

      var overlayLayout = new Grid();
      overlayLayout.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
      overlayLayout.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
      overlayCard.Child = overlayLayout;

      var overlayBodyScroll = new ScrollViewer {
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
        Margin = new Thickness(0, 0, 0, 14),
        Focusable = false
      };
      overlayLayout.Children.Add(overlayBodyScroll);

      var overlayStack = new StackPanel {
        Orientation = Orientation.Vertical
      };
      overlayBodyScroll.Content = overlayStack;

      _overlayTitleText = new TextBlock {
        FontSize = 18,
        FontWeight = FontWeights.SemiBold,
        Foreground = PyrovisionTheme.TextPrimary,
        Margin = new Thickness(0, 0, 0, 8),
        TextWrapping = TextWrapping.Wrap
      };
      overlayStack.Children.Add(_overlayTitleText);

      _overlayMessageText = new TextBlock {
        FontSize = 15,
        Foreground = PyrovisionTheme.TextSecondary,
        Margin = new Thickness(0, 0, 0, 10),
        LineHeight = 21,
        TextWrapping = TextWrapping.Wrap
      };
      overlayStack.Children.Add(_overlayMessageText);

      _overlayHintText = new TextBlock {
        FontSize = 13,
        Foreground = PyrovisionTheme.TextHint,
        Margin = new Thickness(0, 0, 0, 8),
        Visibility = Visibility.Collapsed,
        TextWrapping = TextWrapping.Wrap
      };
      overlayStack.Children.Add(_overlayHintText);

      _overlayAutoCloseProgressBar = new ProgressBar {
        Height = 4,
        Minimum = 0,
        Maximum = 5,
        Value = 0,
        Visibility = Visibility.Collapsed,
        Margin = new Thickness(2, 0, 2, 12),
        Foreground = PyrovisionTheme.ProgressFill,
        Background = PyrovisionTheme.ProgressTrack,
        BorderThickness = new Thickness(0)
      };
      overlayStack.Children.Add(_overlayAutoCloseProgressBar);

      _overlayContentHost = new StackPanel {
        Orientation = Orientation.Vertical
      };
      overlayStack.Children.Add(_overlayContentHost);

      var overlayButtons = new StackPanel {
        Orientation = Orientation.Horizontal,
        HorizontalAlignment = HorizontalAlignment.Right
      };
      Grid.SetRow(overlayButtons, 1);
      overlayLayout.Children.Add(overlayButtons);

      _overlaySecondaryButton = MakeButton("Cancel", ButtonKind.Secondary, (sender, eventArgs) => ResolveOverlay("secondary"));
      _overlaySecondaryButton.Margin = new Thickness(0, 0, 10, 0);
      overlayButtons.Children.Add(_overlaySecondaryButton);

      _overlayPrimaryButton = MakeButton("OK", ButtonKind.Primary, (sender, eventArgs) => ResolveOverlay("primary"));
      _overlayPrimaryButton.IsDefault = true;
      overlayButtons.Children.Add(_overlayPrimaryButton);

      // Done page
      _openNowCheckBox = MakeCheckBox("Open Pyrovision now", true);
      _startAtLoginCheckBox = MakeCheckBox("Start Pyrovision when I sign in", true);

      // Driver choices, as before (the display driver and its fallback, the gamepad driver,
      // DualSense USB), behind Welcome or Update › Driver options.
      _driverOptionsPanel = new StackPanel { Orientation = Orientation.Vertical };

      _virtualDisplayDriverCheckBox = MakeCheckBox("Add or update the display driver", _driverSelections.DisplayEnabled);
      _virtualDisplayDriverCheckBox.Checked += (sender, e) => _driverSelections.SelectDisplay(true);
      _virtualDisplayDriverCheckBox.Unchecked += (sender, e) => _driverSelections.SelectDisplay(false);
      _virtualDisplayDriverCheckBox.Checked += (sender, e) => UpdateDriverOptionsState();
      _virtualDisplayDriverCheckBox.Unchecked += (sender, e) => UpdateDriverOptionsState();
      _standardDisplayDriverRadio = MakeRadioButton("Standard driver (recommended)", !_useSudoVdaSelectedInConfig);
      _fallbackDisplayDriverRadio = MakeRadioButton("Fallback driver", _useSudoVdaSelectedInConfig);
      _standardDisplayDriverRadio.Margin = new Thickness(30, 10, 0, 0);
      _fallbackDisplayDriverRadio.Margin = new Thickness(30, 8, 0, 0);
      var displaySection = MakeOptionSection("Display driver", true);
      displaySection.Children.Add(_virtualDisplayDriverCheckBox);
      displaySection.Children.Add(_standardDisplayDriverRadio);
      displaySection.Children.Add(_fallbackDisplayDriverRadio);
      displaySection.Children.Add(MakeOptionHint(
        "Gives each device a display at its own size. Pick the fallback only if the standard driver doesn't work on this PC."));
      if (_showInstallDisplayDriverOption) {
        _driverOptionsPanel.Children.Add(displaySection);
      }

      _virtualGamepadDriverCheckBox = MakeCheckBox("Add the gamepad driver", _driverSelections.GamepadEnabled);
      _virtualGamepadDriverCheckBox.Checked += (sender, e) => _driverSelections.SelectGamepad(true);
      _virtualGamepadDriverCheckBox.Unchecked += (sender, e) => _driverSelections.SelectGamepad(false);
      if (_showInstallVirtualGamepadOption) {
        var gamepadSection = MakeOptionSection("Gamepad driver", false);
        gamepadSection.Children.Add(_virtualGamepadDriverCheckBox);
        gamepadSection.Children.Add(MakeOptionHint("Lets a device's controller play as a gamepad on this PC."));
        if (_payloadMsiInfo != null && _payloadMsiInfo.HasLocalGamepadCertificate) {
          gamepadSection.Children.Add(MakeOptionHint(
            "Adding a missing or newer test version of this driver also makes the whole PC trust its signing certificate, for good. "
            + "An installed driver of the same or a newer version stays as it is. Windows security stays on."));
        }
        _driverOptionsPanel.Children.Add(gamepadSection);
      }

      _usbIpTransportCheckBox = MakeCheckBox("Add the USB/IP driver", _arguments.InstallUsbIpTransportRequested);
      if (_showInstallUsbIpTransportOption) {
        var usbIpSection = MakeOptionSection("DualSense haptics", false);
        usbIpSection.Children.Add(_usbIpTransportCheckBox);
        usbIpSection.Children.Add(MakeOptionHint(
          "For a device app that supports it: games see its DualSense as a wired one, with haptics. "
          + "Adds Microsoft-signed usbip-win2, which stays after Pyrovision is uninstalled. "
          + "USB devices may reconnect, and Windows may need a restart."));
        _driverOptionsPanel.Children.Add(usbIpSection);
      }

      // Uninstall (Uninstall.dc.html, Confirm; owner decision 2026-11-08): everything Pyrovision
      // put on this PC that could stay, one toggle each, every one "Remove …" (on removes). The
      // defaults are the MSI's (a property given with --ui presets one). A driver Pyrovision
      // didn't install is shown greyed and off with why it stays; one that isn't on the PC (the
      // gamepad driver is off unless chosen) greyed and off too, so the six toggles are always
      // there (the plan and the board; VM 0020 G3 found five).
      var choices = UninstallChoices.FromProperties(_arguments.ForwardedArguments);
      _uninstallDefaults = choices;
      _uninstallChoicesPanel = new StackPanel { Orientation = Orientation.Vertical };
      _removeDisplayDriverCheckBox = MakeCheckBox("Remove the display driver and its certificate", choices.RemoveDisplayDriver);
      _removeGamepadDriverCheckBox = MakeCheckBox("Remove the gamepad driver", choices.RemoveGamepadDriver);
      var usbIpPresent = false;
      if (_uninstallUiRequested || _installedProduct != null) {
        AddDriverChoice(_removeDisplayDriverCheckBox, InstallerRunner.GetDriverChoiceState(true), "Only when Pyrovision added them.");
        AddDriverChoice(_removeGamepadDriverCheckBox, InstallerRunner.GetDriverChoiceState(false), "Only when Pyrovision added it.");
        usbIpPresent = InstallerRunner.IsUsbIpDriverPresent();
      }
      _removeSettingsCheckBox = MakeCheckBox("Remove my pairings and settings", choices.RemoveSettings);
      _removeSettingsHelpText = AddUninstallChoice(_removeSettingsCheckBox, string.Empty);
      _removeSettingsCheckBox.Checked += (sender, e) => UpdateRemoveSettingsHelp();
      _removeSettingsCheckBox.Unchecked += (sender, e) => UpdateRemoveSettingsHelp();
      UpdateRemoveSettingsHelp();
      _removeLogsCheckBox = MakeCheckBox("Remove logs and the installer cache", choices.RemoveLogs);
      AddUninstallChoice(_removeLogsCheckBox, "Logs, crash reports and the copy of the installer kept for repairs.");
      _removeStartAtLoginCheckBox = MakeCheckBox("Remove Start at login", choices.RemoveStartAtLogin);
      AddUninstallChoice(_removeStartAtLoginCheckBox, "The entry that opens Pyrovision when you sign in.");
      _removeAppDataCheckBox = MakeCheckBox("Remove the app's data", choices.RemoveAppData);
      AddUninstallChoice(_removeAppDataCheckBox, "Stream history, display snapshots and the app's web data on this account.");
      var always = MakeOptionHint("The firewall rules Pyrovision added are always removed.");
      always.Margin = new Thickness(0, 16, 0, 0);
      _uninstallChoicesPanel.Children.Add(always);
      if (usbIpPresent) {
        _uninstallChoicesPanel.Children.Add(MakeOptionHint("The USB/IP driver for DualSense stays: other programs may use it."));
      }

      UpdateDriverOptionsState();
      ShowStartPage();
      Loaded += InstallerWindowLoaded;
    }

    private void ShowStartPage() {
      if (_uninstallUiRequested) {
        if (_installedProduct == null) {
          ShowNotInstalledPage();
        } else {
          ShowUninstallConfirmPage();
        }
      } else if (_installedProduct != null || _earlierSeparateInstall) {
        ShowUpgradePage();
      } else {
        ShowWelcomePage();
      }
    }

    // ---- Pages --------------------------------------------------------------------------

    private StackPanel BeginPage(SetupPage page) {
      _page = page;
      _pageTitle = string.Empty;
      _pageMessage = string.Empty;
      _pageFocus = null;
      _installPrimaryButton = null;
      _footerLeft.Children.Clear();
      _footerRight.Children.Clear();
      _noteRow.Child = null;
      var body = new StackPanel {
        Orientation = Orientation.Vertical,
        Margin = new Thickness(30, 26, 30, 18)
      };
      _bodyScroll.Content = body;
      _bodyScroll.ScrollToTop();
      return body;
    }

    private void EndPage(string title, string message, Control focus) {
      _pageTitle = title ?? string.Empty;
      _pageMessage = message ?? string.Empty;
      _pageFocus = focus;
      if (IsLoaded) {
        Dispatcher.BeginInvoke(new Action(FocusDefaultActionControl), DispatcherPriority.Input);
      }
    }

    // What the welcome page says and the disk check asks for (docs/design/Installer.dc.html)
    private const long InstallSizeMb = 500;

    private void ShowWelcomePage() {
      var body = BeginPage(SetupPage.Welcome);
      body.Children.Add(CreateMark(56, 1.8, true));
      body.Children.Add(WithGap(MakeTitleBlock("Install Pyrovision",
        "Show this PC's screen on your TV, phone or another PC."), 16));
      var facts = new StackPanel { Orientation = Orientation.Vertical };
      facts.Children.Add(MakeIconRow(DriveIconGeometry(), "Needs about " + InstallSizeMb + " MB"));
      facts.Children.Add(WithGap(MakeIconRow(ShieldIconGeometry(), "Windows asks for approval once"), 8));
      body.Children.Add(WithGap(facts, 16));
      // No folder choice (always Program Files\Pyrovision), so the board's "Install to" row
      // isn't shown.
      if (HasDriverOptions()) {
        body.Children.Add(MakeOptionsLink(async (sender, e) => await ShowDriverOptionsAsync()));
      }

      AddFooterButton(_footerRight, MakeCancelButton("Cancel", (sender, e) => Close()));
      var next = MakeButton("Next", ButtonKind.Primary, (sender, e) => ShowLicencePage());
      next.IsDefault = true;
      AddFooterButton(_footerRight, next);
      EndPage("Install Pyrovision", string.Empty, next);
    }

    // Both programs are GPL-3.0 (the app since 2026-12-11): two cards, each with its licence and
    // its source, and no tick. Install is on from the start.
    private void ShowLicencePage() {
      var body = BeginPage(SetupPage.Licence);
      body.Margin = new Thickness(30, 20, 30, 18);
      body.Children.Add(MakeTitleBlock("Free software",
        "Pyrovision is two programs that install together, both free software under the GNU GPL version 3."));

      var appCard = MakeCard();
      appCard.Margin = new Thickness(0, 12, 0, 0);
      var appStack = (StackPanel)appCard.Child;
      appStack.Children.Add(MakeCardHeader("Pyrovision app", MakeTag("Open source · GPL 3.0", true)));
      appStack.Children.Add(MakeCardText(
        "The window, tray and pairing. Free software you may use, study, share and change, with nothing to accept."));
      var appLinks = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-4, 2, 0, 0) };
      appLinks.Children.Add(MakeButton("Read licence", ButtonKind.Link,
        async (sender, e) => await ShowLicenseDialogAsync("Pyrovision app licence", _appLicenseText)));
      var appSource = MakeButton("Get source", ButtonKind.Link, (sender, e) => OpenExternalUrl(SourceOfferLink()));
      appSource.ToolTip = SourceOfferLink();
      appSource.Margin = new Thickness(4, 0, 0, 0);
      appLinks.Children.Add(appSource);
      appStack.Children.Add(appLinks);
      body.Children.Add(appCard);

      var gplCard = MakeCard();
      gplCard.Margin = new Thickness(0, 12, 0, 0);
      var gplStack = (StackPanel)gplCard.Child;
      gplStack.Children.Add(MakeCardHeader("Pyrovision service", MakeTag("Open source · GPL 3.0", true)));
      gplStack.Children.Add(MakeCardText(
        "Sends the picture and sound. Free software you may use, study, share and change, with nothing to accept."));
      var gplLinks = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(-4, 2, 0, 0) };
      gplLinks.Children.Add(MakeButton("Read licence", ButtonKind.Link,
        async (sender, e) => await ShowLicenseDialogAsync("Pyrovision service licence", _licenseText)));
      var source = MakeButton("Get source", ButtonKind.Link, (sender, e) => OpenExternalUrl(SourceOfferLink()));
      source.ToolTip = SourceOfferLink();
      source.Margin = new Thickness(4, 0, 0, 0);
      gplLinks.Children.Add(source);
      gplStack.Children.Add(gplLinks);
      body.Children.Add(gplCard);

      AddFooterButton(_footerRight, MakeCancelButton("Back", (sender, e) => ShowWelcomePage()));
      var install = MakeButton("Install", ButtonKind.Primary,
        async (sender, e) => await StartInstallAsync());
      install.IsDefault = true;
      AddFooterButton(_footerRight, install);
      _installPrimaryButton = install;
      UpdateInstallButtonState();
      EndPage("Free software", string.Empty, install);
    }

    private void ShowUpgradePage() {
      var body = BeginPage(SetupPage.Upgrade);
      var kind = GetInstallActionKind();
      var title = kind == InstallActionKind.Upgrade ? "Update Pyrovision"
        : kind == InstallActionKind.Downgrade ? "Install an older Pyrovision"
        : "Reinstall Pyrovision";
      body.Children.Add(MakeTitle(title));

      var versions = new Grid { Margin = new Thickness(0, 18, 0, 0) };
      versions.ColumnDefinitions.Add(new ColumnDefinition());
      versions.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
      versions.ColumnDefinitions.Add(new ColumnDefinition());
      versions.Children.Add(MakeVersionCard("Installed", GetInstalledVersionText() + SameVersionRelease(true), false));
      var arrow = CreateIcon(Geometry.Parse("M5,12 L19,12 M13,6 L19,12 L13,18"), PyrovisionTheme.TextHint, 22, 2);
      arrow.Margin = new Thickness(12, 0, 12, 0);
      arrow.VerticalAlignment = VerticalAlignment.Center;
      Grid.SetColumn(arrow, 1);
      versions.Children.Add(arrow);
      var setupCard = MakeVersionCard("This setup", GetTargetVersionText() + SameVersionRelease(false), true);
      Grid.SetColumn(setupCard, 2);
      versions.Children.Add(setupCard);
      body.Children.Add(versions);

      var help = kind == InstallActionKind.Downgrade
        ? "Your pairings, apps and settings stay. An older version may not read settings a newer one saved."
        : _earlierSeparateInstall ? "Pyrovision becomes one app with one entry in Windows Apps. Your pairings, apps and settings stay."
        : "Your pairings, apps and settings stay.";
      body.Children.Add(WithGap(MakeHelp(help), 18));
      if (HasDriverOptions()) {
        body.Children.Add(MakeOptionsLink(async (sender, e) => await ShowDriverOptionsAsync()));
      }

      // Uninstalling stays reachable from setup, as before (and from Windows Apps › Pyrovision); not
      // over an earlier install of separate parts, which this setup's uninstall doesn't know
      if (_installedProduct != null) {
        AddFooterButton(_footerLeft, MakeButton("Uninstall", ButtonKind.Danger, (sender, e) => ShowUninstallConfirmPage()), 0);
      }
      AddFooterButton(_footerRight, MakeCancelButton("Cancel", (sender, e) => Close()));
      // No licence page on an update: nothing on it takes a tick
      var go = MakeButton(BuildInstallButtonLabel(), ButtonKind.Primary,
        async (sender, e) => await StartInstallAsync());
      go.IsDefault = true;
      AddFooterButton(_footerRight, go);
      EndPage(title, help, go);
      // The note says "Updating ends it.": not on a reinstall or an older version
      if (kind == InstallActionKind.Upgrade) {
        StartStreamCheck();
      }
    }

    private void ShowProgressPage(bool uninstall) {
      var body = BeginPage(SetupPage.Progress);
      var title = uninstall ? "Uninstalling Pyrovision…" : "Installing Pyrovision…";
      body.Children.Add(MakeTitle(title));

      _progressTrack = new StepTrack {
        Height = 8,
        CornerRadius = new CornerRadius(4),
        Background = PyrovisionTheme.ProgressTrack,
        BorderBrush = PyrovisionTheme.PageCardBorder,
        // Under a contrast theme the empty bar has the page's colour
        BorderThickness = new Thickness(PyrovisionTheme.ContrastTheme ? 1 : 0),
        Margin = new Thickness(0, 18, 0, 0),
        ClipToBounds = true
      };
      var trackGrid = new Grid();
      _progressDoneColumn = new ColumnDefinition { Width = new GridLength(0, GridUnitType.Star) };
      _progressLeftColumn = new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) };
      trackGrid.ColumnDefinitions.Add(_progressDoneColumn);
      trackGrid.ColumnDefinitions.Add(_progressLeftColumn);
      trackGrid.Children.Add(new Border {
        CornerRadius = new CornerRadius(4),
        Background = PyrovisionTheme.ProgressGradient
      });
      _progressTrack.Child = trackGrid;
      AutomationProperties.SetName(_progressTrack, title);
      body.Children.Add(_progressTrack);
      if (!uninstall) {
        // The board's "About 1 minute left": setup can't know the time left, so a typical one.
        body.Children.Add(new TextBlock {
          FontSize = 13,
          Foreground = PyrovisionTheme.TextHint,
          Margin = new Thickness(0, 8, 0, 0),
          Text = "Usually takes about a minute"
        });
      }

      _progressSteps.Clear();
      if (uninstall) {
        AddProgressStep("Ending the stream", "Ended the stream", "StopSvcQuietImmediate", "KillProcsQuietImmediate");
        AddProgressStep("Removing the firewall rules", "Removed the firewall rules", "PvFirewallRemove");
        // Only for a driver that is there: one shown as "Not on this PC." sends the MSI's default
        // (remove) and the MSI decides, but there is nothing to show removing
        if (_lastUninstallChoices.RemoveDisplayDriver && !_driversNotFound.Contains(_removeDisplayDriverCheckBox)) {
          AddProgressStep("Removing the display driver", "Removed the display driver",
            "UninstallVirtualDisplayDriver", "UninstallSudovda");
        }
        AddProgressStep("Removing the app", "Removed the app", "RemoveFiles");
      } else {
        // "Checked Windows" covers the WebView2 check and the approval prompt; the MSI log
        // appearing means it's done (Installer.dc.html, Progress). Then the steps in the order the
        // MSI's script runs them, each reached only when the script starts its action (VM 0029 #3:
        // the immediate phase's "Action start" lines, InstallFinalize's among them, come ~2 min
        // before the script runs, and the firewall runs after the service starts)
        AddProgressStep("Checking Windows", "Checked Windows");
        AddProgressStep("Installing the app", "Installed the app", "InstallFiles", "PvMoveEngineState");
        if (_showInstallDisplayDriverOption && _virtualDisplayDriverCheckBox.IsChecked == true) {
          AddProgressStep("Adding the display driver", "Added the display driver", "InstallSudovda", "InstallVirtualDisplayDriver");
        }
        AddProgressStep("Installing the Pyrovision service", "Installed the Pyrovision service",
          "MigrateConfig", "RunInstallerMigrations", "PvAppInstall", "InstallServices");
        AddProgressStep("Starting Pyrovision", "Started Pyrovision", "StartServices");
        AddProgressStep("Letting devices through the firewall", "Let devices through the firewall", "PvFirewall");
      }
      var list = new StackPanel { Orientation = Orientation.Vertical, Margin = new Thickness(0, 18, 0, 0) };
      for (var i = 0; i < _progressSteps.Count; i++) {
        list.Children.Add(BuildProgressRow(_progressSteps[i], i == 0 ? 0 : 10));
      }
      body.Children.Add(list);

      // No Cancel: Windows Installer finishes or rolls back by itself, and a button that can't
      // stop it would be a dead one (Uninstall.dc.html, Progress).
      _progressFooterText = new TextBlock {
        FontSize = 13,
        Foreground = PyrovisionTheme.TextHint,
        VerticalAlignment = VerticalAlignment.Center
      };
      _footerLeft.Children.Add(_progressFooterText);
      SetProgressIndex(0);
      EndPage(title, string.Empty, null);
    }

    private void AddProgressStep(string now, string done, params string[] markers) {
      _progressSteps.Add(new ProgressStep { Now = now, Done = done, Markers = markers });
    }

    private UIElement BuildProgressRow(ProgressStep step, double gap) {
      var row = new StackPanel {
        Orientation = Orientation.Horizontal,
        Margin = new Thickness(0, gap, 0, 0)
      };
      step.Dot = new Grid { Width = 20, Height = 20, VerticalAlignment = VerticalAlignment.Center };
      step.Label = new TextBlock {
        FontSize = 15,
        Margin = new Thickness(12, 0, 0, 0),
        VerticalAlignment = VerticalAlignment.Center,
        TextWrapping = TextWrapping.Wrap
      };
      row.Children.Add(step.Dot);
      row.Children.Add(step.Label);
      return row;
    }

    // Steps before index are done, the one at index runs, the rest wait. Never goes back.
    private void SetProgressIndex(int index) {
      if (_progressSteps.Count == 0) {
        return;
      }
      index = Math.Max(0, Math.Min(index, _progressSteps.Count - 1));
      _progressIndex = index;
      for (var i = 0; i < _progressSteps.Count; i++) {
        var step = _progressSteps[i];
        step.Dot.Children.Clear();
        if (i < index) {
          step.Dot.Children.Add(new System.Windows.Shapes.Ellipse {
            Fill = PyrovisionTheme.StepDoneBackground,
            Stroke = PyrovisionTheme.StepDoneEdge,
            StrokeThickness = 1.5
          });
          step.Dot.Children.Add(CreateIcon(CheckGeometry(), PyrovisionTheme.StepDoneEdge, 11, 3.5));
          step.Label.Text = step.Done;
          step.Label.Foreground = PyrovisionTheme.TextSecondary;
          step.Label.FontWeight = FontWeights.Normal;
        } else if (i == index) {
          step.Dot.Children.Add(CreateSpinner());
          step.Label.Text = step.Now + "…";
          step.Label.Foreground = PyrovisionTheme.TextPrimary;
          step.Label.FontWeight = FontWeights.Medium;
        } else {
          step.Dot.Children.Add(new System.Windows.Shapes.Ellipse {
            Stroke = PyrovisionTheme.StepTodoEdge,
            StrokeThickness = 1.5
          });
          step.Label.Text = step.Now;
          step.Label.Foreground = PyrovisionTheme.TextSecondary;
          step.Label.FontWeight = FontWeights.Normal;
        }
      }
      // Finished steps only: without the MSI log the index stays 0, and a part-filled bar looks stuck
      var fraction = (double)index / _progressSteps.Count;
      _progressDoneColumn.Width = new GridLength(fraction, GridUnitType.Star);
      _progressLeftColumn.Width = new GridLength(1 - fraction, GridUnitType.Star);
      _progressTrack.SetSteps(index, _progressSteps.Count);
      if (_progressFooterText != null) {
        _progressFooterText.Text = index == _progressSteps.Count - 1 ? "Almost done" : string.Empty;
      }
    }

    private void ShowDonePage(InstallerResult result) {
      var body = BeginPage(SetupPage.Done);
      body.Children.Add(MakeBadge(true, CheckGeometry(), 28, 2.5));
      var fresh = _installedProduct == null && !_earlierSeparateInstall;
      var help = fresh
        ? "Open Pyrovision on your TV and choose Pair a PC. Approve it on this PC when the codes match."
        : "Your devices connect as before.";
      body.Children.Add(WithGap(MakeTitleBlock("Pyrovision is ready", help), 18));
      if (fresh) {
        // The next step is on the TV, in the same words as the Devices page.
        var tvCard = new Border {
          CornerRadius = new CornerRadius(16),
          Background = PyrovisionTheme.PageCardBackground,
          BorderBrush = PyrovisionTheme.PageCardBorder,
          BorderThickness = new Thickness(1),
          Padding = new Thickness(16, 14, 16, 14),
          Margin = new Thickness(0, 18, 0, 0)
        };
        var tvRow = new DockPanel();
        var tvIcon = CreateIcon(TvIconGeometry(), PyrovisionTheme.IconStroke, 40, 1.6);
        tvIcon.Margin = new Thickness(0, 0, 14, 0);
        tvRow.Children.Add(tvIcon);
        var path = new TextBlock {
          FontSize = 14,
          Foreground = PyrovisionTheme.TextHint,
          VerticalAlignment = VerticalAlignment.Center,
          TextWrapping = TextWrapping.Wrap
        };
        path.Inlines.Add(new Run("On the TV: "));
        path.Inlines.Add(new Run("Pyrovision") { Foreground = PyrovisionTheme.TextPrimary, FontWeight = FontWeights.SemiBold });
        path.Inlines.Add(new Run(" › "));
        path.Inlines.Add(new Run("Pair a PC") { Foreground = PyrovisionTheme.TextPrimary, FontWeight = FontWeights.SemiBold });
        tvRow.Children.Add(path);
        tvCard.Child = tvRow;
        body.Children.Add(tvCard);
      }

      var warning = result != null && result.PartiallySucceeded;
      var restart = result != null && result.ExitCode == 3010;
      var message = help;
      if (warning) {
        message = "Some drivers didn't install. Save the report and send it to us.";
        body.Children.Add(WithGap(MakeNote(false, message, null), 18));
      }
      if (restart) {
        var restartText = "Restart the PC to finish adding the display driver.";
        message = warning ? message : restartText;
        body.Children.Add(WithGap(MakeNote(false, restartText, RestartIconGeometry()), warning ? 10 : 18));
      }
      Detach(_openNowCheckBox);
      _openNowCheckBox.Margin = new Thickness(0, 22, 0, 0);
      body.Children.Add(_openNowCheckBox);
      Detach(_startAtLoginCheckBox);
      _startAtLoginCheckBox.Margin = new Thickness(0, 10, 0, 0);
      body.Children.Add(_startAtLoginCheckBox);

      if (warning) {
        var warningDetail = BuildComponentFailureDetail(result.ComponentFailures);
        if (!string.IsNullOrWhiteSpace(result.UserDetail)) {
          warningDetail += "\n" + result.UserDetail;
        }
        AddFooterButton(_footerLeft, MakeButton("Save report", ButtonKind.Secondary,
          async (sender, e) => await SaveInstallWarningSupportBundleAsync(warningDetail, result)), 0);
      }
      _restartButton = null;
      if (restart) {
        _restartButton = MakeButton("Restart now", ButtonKind.Secondary, (sender, e) => LeaveDonePage(false, true));
        AddFooterButton(_footerRight, _restartButton);
      }
      _appStartOwed = true;
      _startAtLoginOwed = true;
      _startAtLoginFresh = fresh;
      _startAtLoginLog = result == null ? null : result.LogPath;
      // An update's box shows Start at login as it was before the install (review of track W, L6:
      // this account's logon task or Run value, read off the UI thread when the install started);
      // a fresh install's is ticked (the owner's default), as is one whose state couldn't be read
      _startAtLoginWas = null;
      if (!fresh) {
        string why;
        if (_startAtLoginRead == null) {
          why = "not read";
        } else if (_startAtLoginRead.Status == TaskStatus.RanToCompletion && _startAtLoginRead.Result != null) {
          _startAtLoginWas = _startAtLoginRead.Result.On;
          why = _startAtLoginRead.Result.Why;
        } else {
          why = "not read: the read hadn't finished (" + _startAtLoginRead.Status + ")";
        }
        // A second look at the Run value (VM 0029 C2: it was there and read as off): the install
        // never adds one (it only points an existing one here), so one there now was there before
        if (_startAtLoginWas != true) {
          var where = InstallerRunner.RunsAsSessionUser() ? InstallerRunner.FindOwnRunValue() : null;
          if (where != null) {
            why += "; read again now: this account's Run value (" + where + ")";
            _startAtLoginWas = true;
          }
        }
        if (!string.IsNullOrWhiteSpace(_startAtLoginLog)) {
          InstallerRunner.LogSetupLine(_startAtLoginLog, "Start at login before the update: "
            + (_startAtLoginWas == true ? "on" : _startAtLoginWas == false ? "off" : "unknown, so the box is ticked") + " (" + why + ").");
        }
      }
      _startAtLoginCheckBox.IsChecked = fresh || _startAtLoginWas != false;
      var done = MakeButton("Done", ButtonKind.Primary, (sender, e) => LeaveDonePage(_openNowCheckBox.IsChecked == true, false));
      _doneButton = done;
      done.IsDefault = true;
      AddFooterButton(_footerRight, done);
      EndPage("Pyrovision is ready", message, done);
    }

    // What happened, then what to do; a code ends the sentence and the details go into the
    // report (voice.md, Errors). nothingChanged: it never started, or a first install rolled back.
    private void ShowErrorPage(string title, string message, bool nothingChanged, bool canRetry, bool canSaveReport,
      string primaryText, Action primaryAction) {
      var body = BeginPage(SetupPage.Error);
      body.Children.Add(MakeBadge(false, Geometry.Parse("M12,7 L12,13 M12,17 L12.01,17"), 28, 2.5));
      var titleBlock = MakeTitleBlock(title, message);
      ((TextBlock)titleBlock.Children[1]).Foreground = PyrovisionTheme.TextPrimary;
      body.Children.Add(WithGap(titleBlock, 18));
      if (nothingChanged) {
        body.Children.Add(WithGap(MakeNote(true, "Nothing changed on this PC", CheckGeometry()), 18));
      }

      var close = MakeCancelButton("Close", (sender, e) => Close());
      AddFooterButton(_footerLeft, close, 0);
      if (canSaveReport) {
        AddFooterButton(_footerRight, MakeButton("Save report", ButtonKind.Secondary,
          async (sender, e) => await SaveInstallFailureSupportBundleAsync(_lastFailureDetail ?? message, _lastResult)));
      }
      Button primary = null;
      if (!string.IsNullOrEmpty(primaryText) && primaryAction != null) {
        primary = MakeButton(primaryText, ButtonKind.Primary, (sender, e) => primaryAction());
      } else if (canRetry) {
        primary = MakeButton("Try again", ButtonKind.Primary, async (sender, e) => {
          if (_lastOperationWasUninstall) {
            await RunUninstallAsync(_lastUninstallChoices);
          } else {
            await StartInstallAsync();
          }
        });
      }
      if (primary != null) {
        primary.IsDefault = true;
        AddFooterButton(_footerRight, primary);
      }
      EndPage(title, message, primary ?? close);
    }

    private void ShowUninstallConfirmPage() {
      var body = BeginPage(SetupPage.UninstallConfirm);
      body.Children.Add(MakeBadge(false,
        Geometry.Parse("M4,7 L20,7 M10,11 L10,17 M14,11 L14,17 M6,7 L7,20 L17,20 L18,7 M9,7 L9,4 L15,4 L15,7"), 26, 2));
      var summary = "Removes the app and the Pyrovision service from this PC, and what you choose below.";
      body.Children.Add(WithGap(MakeTitleBlock("Uninstall Pyrovision?", summary), 18));
      var card = MakeCard();
      card.Margin = new Thickness(0, 18, 0, 0);
      var stack = (StackPanel)card.Child;
      Detach(_uninstallChoicesPanel);
      stack.Children.Add(_uninstallChoicesPanel);
      body.Children.Add(card);

      // Focus starts on Cancel, as for every destructive action.
      var cancel = MakeCancelButton("Cancel", (sender, e) => {
        if (!_uninstallUiRequested && _installedProduct != null) {
          ShowUpgradePage();
        } else {
          Close();
        }
      });
      AddFooterButton(_footerRight, cancel);
      AddFooterButton(_footerRight, MakeButton("Uninstall", ButtonKind.Danger, async (sender, e) => await RunUninstallFlow()));
      EndPage("Uninstall Pyrovision?", summary, cancel);
      StartStreamCheck();
    }

    private const int StreamCheckTimeoutMs = 2000;

    // An update and an uninstall end a running stream, so their pages say when one runs. The page
    // doesn't wait for the engine's answer. The Dispatcher by name, not await: the first page is made
    // before the application runs, where await would come back on a worker thread.
    private void StartStreamCheck() {
      var page = _bodyScroll.Content;
      Task.Run(() => {
        var name = InstallerRunner.RunningStreamName(InstallerRunner.EngineControlFile, StreamCheckTimeoutMs);
        if (name == null) {
          return;
        }
        Dispatcher.BeginInvoke(new Action(() => {
          if (!_windowClosed && ReferenceEquals(_bodyScroll.Content, page)) {
            ShowStreamNote(name);
          }
        }));
      });
    }

    private void ShowStreamNote(string name) {
      var text = _page == SetupPage.UninstallConfirm
        ? "A stream to " + name + " is running. Uninstalling ends it."
        : "A stream to " + name + " is running. Updating ends it.";
      // In its own row, not in the page: the page is in use by now, and nothing on it may move
      var note = MakeNote(false, text, null);
      note.Margin = new Thickness(30, 12, 30, 14);
      _noteRow.Child = note;
    }

    // Says what stayed and why, from what the uninstall found (InstallerRunner.FindUninstallLeftovers:
    // the ownership records read before it, what is still on the PC after it), not from the
    // toggles alone.
    private void ShowUninstallDonePage(InstallerResult result) {
      var body = BeginPage(SetupPage.UninstallDone);
      body.Children.Add(MakeBadge(true, CheckGeometry(), 28, 2.5));
      var kept = result == null || result.Leftovers == null ? new List<LeftoverItem>() : result.Leftovers;
      var help = kept.Count == 0
        ? "Nothing Pyrovision put on this PC is left."
        : "These stay on this PC:";
      body.Children.Add(WithGap(MakeTitleBlock("Pyrovision is uninstalled", help), 18));
      if (kept.Count > 0) {
        var card = MakeCard();
        card.Margin = new Thickness(0, 14, 0, 0);
        var stack = (StackPanel)card.Child;
        foreach (var item in kept) {
          stack.Children.Add(new TextBlock {
            Text = "Kept: " + item.What,
            FontSize = 15,
            Foreground = PyrovisionTheme.TextPrimary,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, stack.Children.Count == 0 ? 0 : 10, 0, 0)
          });
          var why = MakeOptionHint(item.Why);
          why.Margin = new Thickness(0, 2, 0, 0);
          stack.Children.Add(why);
        }
        body.Children.Add(card);
      }
      var restart = result != null && result.ExitCode == 3010;
      var restartText = "Restart the PC to finish removing the display driver.";
      if (restart) {
        body.Children.Add(WithGap(MakeNote(false, restartText, RestartIconGeometry()), 18));
      }
      if (result != null && !string.IsNullOrWhiteSpace(result.UserDetail)) {
        body.Children.Add(WithGap(MakeDetail(result.UserDetail), 10));
      }
      // The board's "Remove them" (a second chance to remove what was kept) would need an
      // elevated removal after the product is gone, which setup doesn't have: not offered.
      if (restart) {
        // Focus starts on Later: a restart closes everything else that's open.
        var later = MakeCancelButton("Later", (sender, e) => Close());
        AddFooterButton(_footerRight, later);
        AddFooterButton(_footerRight, MakeButton("Restart now", ButtonKind.Primary, (sender, e) => {
          if (RestartNow()) {
            Close();
          }
        }));
        EndPage("Pyrovision is uninstalled", restartText, later);
      } else {
        var close = MakeButton("Close", ButtonKind.Primary, (sender, e) => Close());
        close.IsDefault = true;
        close.IsCancel = true;
        AddFooterButton(_footerRight, close);
        EndPage("Pyrovision is uninstalled", help, close);
      }
    }

    private void ShowNotInstalledPage() {
      var body = BeginPage(SetupPage.NotInstalled);
      body.Children.Add(CreateMark(56, 1.8, true));
      body.Children.Add(WithGap(MakeTitleBlock("Pyrovision isn't installed", "There's nothing to remove on this PC."), 16));
      var close = MakeButton("Close", ButtonKind.Primary, (sender, e) => Close());
      close.IsDefault = true;
      close.IsCancel = true;
      AddFooterButton(_footerRight, close);
      EndPage("Pyrovision isn't installed", "There's nothing to remove on this PC.", close);
    }

    // ---- Flow ---------------------------------------------------------------------------

    private async Task StartInstallAsync() {
      if (_isBusy) {
        return;
      }
      await RunInstallFlow();
    }

    private async Task RunInstallFlow() {
      _lastOperationWasUninstall = false;
      _lastResult = null;
      _lastFailureDetail = null;
      string selectedPath = null;
      string installPathFailureDetail = null;
      try {
        // Pyrovision: always Program Files\Pyrovision (owner decision, review of step 4): no
        // custom folder, which could have a parent its users can write
        selectedPath = NormalizeInstallPath(InstallerRunner.DefaultInstallDirectory);
      } catch (Exception ex) {
        installPathFailureDetail = BuildFailureDetail(ex.Message);
      }
      if (!string.IsNullOrWhiteSpace(installPathFailureDetail)) {
        _lastFailureDetail = installPathFailureDetail;
        ShowErrorPage("Setup couldn't finish", "Program Files isn't usable on this PC. Save the report and send it to us.",
          true, false, true, null, null);
        return;
      }

      // Pyrovision: another Sunshine-family host is never uninstalled, migrated or replaced.
      // Refuse before anything changes, naming the host and how to remove it.
      var otherStreamHost = InstallerRunner.FindOtherInstalledStreamHost();
      if (otherStreamHost != null) {
        var refusal = InstallerRunner.BuildOtherStreamHostMessage(otherStreamHost);
        ShowErrorPage(otherStreamHost + " is installed", refusal, true, false, false,
          "Open Settings", () => OpenExternalUrl(InstallerRunner.InstalledAppsSettingsUri));
        return;
      }

      // Start at login as it is before an update changes anything, for the done page's box (review
      // of track W, L6); off the UI thread (Task Scheduler)
      _startAtLoginRead = _installedProduct != null || _earlierSeparateInstall
        ? Task.Run(() => InstallerRunner.ReadStartAtLoginAsUser())
        : null;

      // Warn about low disk space but allow the user to proceed
      var spaceWarning = CheckDiskSpace(selectedPath);
      if (spaceWarning != null) {
        var proceed = await ShowOverlayConfirmAsync("Low disk space", spaceWarning, "Install anyway", "Cancel", false);
        if (!proceed) {
          return;
        }
      }

      await RunOperationAsync(async () => {
        var installVirtualDisplayDriver = ShouldInstallVirtualDisplayDriver();
        var installVirtualGamepadDriver = ShouldInstallVirtualGamepadDriver();
        var installUsbIpTransport = ShouldInstallUsbIpTransport();
        _arguments.InstallDisplayDriversRequested = _showInstallDisplayDriverOption && _virtualDisplayDriverCheckBox.IsChecked == true;
        InstallerRunner.ApplySelectedGamepadTrust(_arguments, _payloadMsiInfo, installVirtualGamepadDriver);
        return await Task.Run(() => InstallerRunner.RunInteractiveInstall(
          _arguments,
          selectedPath,
          installVirtualDisplayDriver,
          installVirtualGamepadDriver,
          installUsbIpTransport,
          false));
      }, "Install", "Installing Pyrovision…", "Pyrovision is ready");
    }

    private bool ShouldInstallVirtualDisplayDriver() {
      return _fallbackDisplayDriverRadio.IsChecked != true;
    }

    private bool ShouldInstallVirtualGamepadDriver() {
      return _showInstallVirtualGamepadOption && _virtualGamepadDriverCheckBox.IsChecked == true;
    }

    private bool ShouldInstallUsbIpTransport() {
      return _showInstallUsbIpTransportOption && _usbIpTransportCheckBox.IsChecked == true;
    }

    private async Task RunUninstallFlow() {
      if (_installedProduct == null) {
        ShowNotInstalledPage();
        return;
      }
      await RunUninstallAsync(CurrentUninstallChoices());
    }

    // The toggles as MSI properties (on = "1", remove).
    private UninstallChoices CurrentUninstallChoices() {
      return new UninstallChoices {
        // A driver this screen didn't find keeps the MSI's default: the MSI removes only what its
        // ownership records say Pyrovision added, so a leftover the detection missed (its
        // certificate, say) still goes, and nothing that isn't ours is touched.
        RemoveDisplayDriver = _driversNotFound.Contains(_removeDisplayDriverCheckBox)
          ? _uninstallDefaults.RemoveDisplayDriver
          : _removeDisplayDriverCheckBox.IsChecked == true,
        RemoveGamepadDriver = _driversNotFound.Contains(_removeGamepadDriverCheckBox)
          ? _uninstallDefaults.RemoveGamepadDriver
          : _removeGamepadDriverCheckBox.IsChecked == true,
        RemoveSettings = _removeSettingsCheckBox.IsChecked == true,
        RemoveLogs = _removeLogsCheckBox.IsChecked == true,
        RemoveStartAtLogin = _removeStartAtLoginCheckBox.IsChecked == true,
        RemoveAppData = _removeAppDataCheckBox.IsChecked == true
      };
    }

    private async Task RunUninstallAsync(UninstallChoices uninstallChoices) {
      if (_isBusy) {
        return;
      }
      _lastOperationWasUninstall = true;
      _lastUninstallChoices = uninstallChoices;
      _lastResult = null;
      _lastFailureDetail = null;
      await RunOperationAsync(
        () => Task.Run(() => InstallerRunner.RunInteractiveUninstall(_arguments, uninstallChoices)),
        "Uninstall",
        "Uninstalling Pyrovision…",
        "Pyrovision is uninstalled");
    }

    // Runs the install or uninstall with the progress page up, then shows where it ended:
    // done, done with a restart, nothing to remove, or the error page. ProcessExitCode is set as
    // before (0 on success, the result's code otherwise).
    private async Task RunOperationAsync(Func<Task<InstallerResult>> actionFactory, string actionLabel, string inProgressText, string successText) {
      var uninstall = string.Equals(actionLabel, "Uninstall", StringComparison.OrdinalIgnoreCase);
      _lastOperationWasUninstall = uninstall;
      SetBusyState(true);
      ShowProgressPage(uninstall);
      StartProgressWatch(uninstall);
      InstallerResult result = null;
      Exception failure = null;
      try {
        result = await actionFactory();
      } catch (Exception ex) {
        failure = ex;
      } finally {
        StopProgressWatch();
        SetBusyState(false);
      }

      if (failure != null || result == null) {
        ProcessExitCode = 1;
        _lastFailureDetail = BuildFailureDetail(failure == null ? null : failure.Message);
        _lastResult = new InstallerResult {
          Operation = uninstall ? InstallerOperation.Uninstall : InstallerOperation.Install,
          ExitCode = 1,
          Message = _lastFailureDetail
        };
        var refusal = InstallerRunner.RefusalOf(failure);
        ShowErrorPage(uninstall ? "Uninstall couldn't finish" : "Setup couldn't finish",
          refusal == null ? "Setup stopped unexpectedly. Save the report and send it to us." : DescribeRefusal(refusal, 1),
          false, true, true, null, null);
        return;
      }

      _lastResult = result;
      if (result.Succeeded) {
        ProcessExitCode = 0;
        if (uninstall) {
          ShowUninstallDonePage(result);
        } else {
          ShowDonePage(result);
        }
        return;
      }

      if (uninstall && result.ExitCode == 1605) {
        ProcessExitCode = 0;
        ShowNotInstalledPage();
        return;
      }

      ProcessExitCode = result.ExitCode;
      _lastFailureDetail = BuildFailureDetail(result.Message);
      var started = result.ExitCode != 1223 && result.ExitCode != 1618 && result.ExitCode != 1602;
      ShowErrorPage(
        uninstall ? "Uninstall couldn't finish" : "Setup couldn't finish",
        string.IsNullOrWhiteSpace(result.Refusal) ? DescribeFailure(result.ExitCode, uninstall) : DescribeRefusal(result.Refusal, result.ExitCode),
        !uninstall && (!started || _installedProduct == null),
        true,
        true,
        null,
        null);
    }

    // A refusal's line: what is in the way and what to do, then the code.
    private static string DescribeRefusal(string refusal, int exitCode) {
      return refusal.Trim().TrimEnd('.') + " (code " + exitCode + ").";
    }

    // The error line for an exit code (voice.md: what happened, what to do, then the code).
    private static string DescribeFailure(int exitCode, bool uninstall) {
      switch (exitCode) {
        case 1618:
          return "Windows is installing something else. Wait until it's done, then try again (code 1618).";
        case 1223:
          return "Windows didn't get approval. Try again and choose Yes (code 1223).";
        case 1602:
          return "Windows Installer was stopped. Try again when you're ready (code 1602).";
        default:
          return (uninstall ? "Pyrovision couldn't be removed." : "Pyrovision couldn't be installed.")
            + " Save the report and send it to us (code " + exitCode + ").";
      }
    }

    // ---- Progress from the MSI log --------------------------------------------------------
    // The install runs in an elevated copy of this EXE; its MSI log (vibeshine_install_*.log or
    // vibeshine_uninstall_remove_*.log in %TEMP%) is read here, only read, to move the step list
    // on. When it can't be read (another account approved the prompt, so another %TEMP%), the
    // list stays on its first step until the result comes.

    private readonly HashSet<string> _progressSeenMarkers = new HashSet<string>(StringComparer.Ordinal);
    // The progress markers that are immediate actions (they run when the log says "Action start")
    private static readonly HashSet<string> ProgressImmediateMarkers = new HashSet<string>(StringComparer.Ordinal) {
      "StopSvcQuietImmediate", "KillProcsQuietImmediate"
    };

    private void StartProgressWatch(bool uninstall) {
      StopProgressWatch();
      _progressStartUtc = DateTime.UtcNow.AddSeconds(-2);
      _progressLogPattern = uninstall ? "vibeshine_uninstall_*.log" : "vibeshine_install_*.log";
      _progressLogPath = null;
      _progressLogOffset = 0;
      _progressLogEncoding = null;
      _progressLogTail = string.Empty;
      _progressSeenMarkers.Clear();
      _progressTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(700) };
      _progressTimer.Tick += ProgressTimerTick;
      _progressTimer.Start();
    }

    private void StopProgressWatch() {
      if (_progressTimer == null) {
        return;
      }
      _progressTimer.Stop();
      _progressTimer.Tick -= ProgressTimerTick;
      _progressTimer = null;
    }

    private async void ProgressTimerTick(object sender, EventArgs e) {
      if (_progressPollBusy || _progressTimer == null) {
        return;
      }
      _progressPollBusy = true;
      try {
        var reached = await Task.Run(() => PollProgressLog());
        if (_progressTimer != null && _page == SetupPage.Progress && reached > _progressIndex) {
          SetProgressIndex(reached);
        }
      } catch {
      } finally {
        _progressPollBusy = false;
      }
    }

    private int PollProgressLog() {
      var newest = FindProgressLog();
      if (newest == null) {
        return 0;
      }
      if (!string.Equals(newest, _progressLogPath, StringComparison.OrdinalIgnoreCase)) {
        _progressLogPath = newest;
        _progressLogOffset = 0;
        _progressLogEncoding = null;
        _progressLogTail = string.Empty;
      }
      using (var stream = new FileStream(_progressLogPath, FileMode.Open, FileAccess.Read,
        FileShare.ReadWrite | FileShare.Delete)) {
        if (stream.Length > _progressLogOffset) {
          stream.Seek(_progressLogOffset, SeekOrigin.Begin);
          var buffer = new byte[Math.Min(stream.Length - _progressLogOffset, 4L * 1024 * 1024)];
          var read = stream.Read(buffer, 0, buffer.Length);
          var start = 0;
          if (_progressLogEncoding == null) {
            if (read >= 2 && buffer[0] == 0xFF && buffer[1] == 0xFE) {
              _progressLogEncoding = Encoding.Unicode;
              start = 2;
            } else if (read >= 3 && buffer[0] == 0xEF && buffer[1] == 0xBB && buffer[2] == 0xBF) {
              _progressLogEncoding = Encoding.UTF8;
              start = 3;
            } else if (read >= 2 && buffer[1] == 0) {
              _progressLogEncoding = Encoding.Unicode;
            } else {
              _progressLogEncoding = Encoding.Default;
            }
          }
          var usable = read - start;
          if (_progressLogEncoding == Encoding.Unicode) {
            usable -= usable % 2;
          }
          if (usable > 0) {
            var text = _progressLogTail + _progressLogEncoding.GetString(buffer, start, usable);
            foreach (var step in _progressSteps) {
              foreach (var marker in step.Markers) {
                // The script's own line when it starts the action ("Executing op: ActionStart(Name=
                // X,..."), never the immediate phase's "Action start hh:mm:ss: X." (that is the
                // script being written, minutes before it runs: VM 0029 #3), except for the
                // uninstall's two actions that really run there
                if (text.IndexOf("ActionStart(Name=" + marker + ",", StringComparison.Ordinal) >= 0
                  || (ProgressImmediateMarkers.Contains(marker) && text.IndexOf(": " + marker + ".", StringComparison.Ordinal) >= 0)) {
                  _progressSeenMarkers.Add(marker);
                }
              }
            }
            _progressLogTail = text.Length > 256 ? text.Substring(text.Length - 256) : text;
          }
          _progressLogOffset += start + Math.Max(usable, 0);
        }
      }
      // A log means Windows approved and Windows Installer started: the first step is done.
      var reached = _lastOperationWasUninstall ? 0 : 1;
      for (var i = 0; i < _progressSteps.Count; i++) {
        foreach (var marker in _progressSteps[i].Markers) {
          if (_progressSeenMarkers.Contains(marker)) {
            reached = Math.Max(reached, i);
          }
        }
      }
      return reached;
    }

    private string FindProgressLog() {
      try {
        var temp = Path.GetTempPath();
        string newest = null;
        var newestTime = DateTime.MinValue;
        foreach (var path in Directory.GetFiles(temp, _progressLogPattern, SearchOption.TopDirectoryOnly)) {
          var name = Path.GetFileName(path) ?? string.Empty;
          // Setup's own removal of an earlier install writes *_remove_* logs: not this step list.
          if (!_lastOperationWasUninstall && name.IndexOf("_remove", StringComparison.OrdinalIgnoreCase) >= 0) {
            continue;
          }
          var written = File.GetLastWriteTimeUtc(path);
          if (written >= _progressStartUtc && written > newestTime) {
            newest = path;
            newestTime = written;
          }
        }
        return newest;
      } catch {
        return null;
      }
    }

    // ---- State ----------------------------------------------------------------------------

    private void SetBusyState(bool busy) {
      _isBusy = busy;
      _titleCloseButton.IsEnabled = !busy;
      _titleCloseButton.Opacity = busy ? 0.6 : 1.0;
      UpdateInstallButtonState();
      UpdateDriverOptionsState();
    }

    private void UpdateRemoveSettingsHelp() {
      _removeSettingsHelpText.Text = _removeSettingsCheckBox.IsChecked == true
        ? "Every device will need to pair again."
        : "Reinstall later and your devices connect without pairing again.";
    }

    // One uninstall toggle and its hint line (.su-chk with a .su-help under it).
    private TextBlock AddUninstallChoice(CheckBox box, string hint) {
      box.Margin = new Thickness(0, _uninstallChoicesPanel.Children.Count == 0 ? 0 : 14, 0, 0);
      _uninstallChoicesPanel.Children.Add(box);
      var text = new TextBlock {
        Text = hint,
        FontSize = 13,
        LineHeight = 19,
        Foreground = PyrovisionTheme.TextHint,
        TextWrapping = TextWrapping.Wrap,
        Margin = new Thickness(30, 4, 0, 0)
      };
      _uninstallChoicesPanel.Children.Add(text);
      return text;
    }

    // The hint of a driver toggle when that driver isn't on this PC: nothing of it to remove.
    internal const string DriverNotOnThisPc = "Not on this PC.";
    // The driver toggles shown as "Not on this PC.", and the MSI's defaults they send instead.
    private readonly HashSet<CheckBox> _driversNotFound = new HashSet<CheckBox>();
    private UninstallChoices _uninstallDefaults = UninstallChoices.Defaults();

    // A driver's toggle: greyed and off when the driver isn't on this PC, or, with why it
    // stays, when Pyrovision didn't install it (driver-ownership.ps1's records) or another host
    // is installed; else on by default.
    private void AddDriverChoice(CheckBox box, InstallerRunner.DriverChoiceState state, string hint) {
      if (state == null || !state.Present) {
        box.IsChecked = false;
        box.IsEnabled = false;
        _driversNotFound.Add(box);
        AddUninstallChoice(box, DriverNotOnThisPc);
        return;
      }
      if (!string.IsNullOrWhiteSpace(state.KeptBecause)) {
        box.IsChecked = false;
        box.IsEnabled = false;
        AddUninstallChoice(box, "Stays: " + state.KeptBecause + ".");
        return;
      }
      AddUninstallChoice(box, hint);
    }

    private void UpdateInstallButtonState() {
      if (_installPrimaryButton != null) {
        _installPrimaryButton.IsEnabled = !_isBusy;
      }
    }

    private void UpdateDriverOptionsState() {
      var displayOn = !_isBusy && _virtualDisplayDriverCheckBox.IsChecked == true;
      _standardDisplayDriverRadio.IsEnabled = displayOn;
      _fallbackDisplayDriverRadio.IsEnabled = displayOn;
      _virtualDisplayDriverCheckBox.IsEnabled = !_isBusy;
      _virtualGamepadDriverCheckBox.IsEnabled = !_isBusy && _showInstallVirtualGamepadOption;
      _usbIpTransportCheckBox.IsEnabled = !_isBusy && _showInstallUsbIpTransportOption;
    }

    private bool HasDriverOptions() {
      return _showInstallDisplayDriverOption || _showInstallVirtualGamepadOption || _showInstallUsbIpTransportOption;
    }

    private async Task ShowDriverOptionsAsync() {
      await ShowOverlayAsync(
        "Driver options",
        "Pyrovision adds these drivers. Change them only if one doesn't work on this PC.",
        "Done",
        string.Empty,
        false,
        content => content.Children.Add(_driverOptionsPanel),
        0);
    }

    // The one Apps entry Pyrovision writes (custom_actions.wxs, ArpCustomUninstallEntry), in the
    // 64-bit registry, holds the product's version as PyrovisionVersion. The installed product
    // the setup finds is the MSI's own {ProductCode} registration, which doesn't (review 2 M1).
    internal const string PyrovisionAppsEntryKey = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Pyrovision";
    internal const string PyrovisionVersionValue = "PyrovisionVersion";

    private static string ReadInstalledPyrovisionVersion() {
      try {
        using (var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var key = machine.OpenSubKey(PyrovisionAppsEntryKey)) {
          return key == null ? string.Empty : (Convert.ToString(key.GetValue(PyrovisionVersionValue)) ?? string.Empty).Trim();
        }
      } catch {
        return string.Empty;
      }
    }

    private static string BuildUninstallTitle() {
      var installed = ReadInstalledPyrovisionVersion();
      return string.IsNullOrWhiteSpace(installed) ? "Uninstall Pyrovision" : "Uninstall Pyrovision " + installed;
    }

    // When the installed product and this setup show the same version (0.2.3), the engine release
    // tells them apart: the MSI's version is 2.1.<release>.0 (VM 0021 #13: "0.2.3 / 0.2.3" on the
    // downgrade page). Empty otherwise.
    private string SameVersionRelease(bool installed) {
      if (_installedProduct == null || _installedProduct.Version == null || _payloadMsiInfo == null || _payloadMsiInfo.Version == null
          || !string.Equals(GetInstalledVersionText(), GetTargetVersionText(), StringComparison.OrdinalIgnoreCase)
          || _installedProduct.Version.Build < 0 || _payloadMsiInfo.Version.Build < 0
          || _installedProduct.Version.Build == _payloadMsiInfo.Version.Build) {
        return string.Empty;
      }
      return " (release " + (installed ? _installedProduct.Version.Build : _payloadMsiInfo.Version.Build) + ")";
    }

    private string GetInstalledVersionText() {
      // Pyrovision: the product's version (0.2.3), not the MSI's (2.1.<release>); an install from before
      // it was recorded is just "Earlier version"
      if (_installedProduct != null && _installedProduct.Kind == InstallerRunner.InstalledProductKind.Vibepollo) {
        var installed = ReadInstalledPyrovisionVersion();
        return string.IsNullOrWhiteSpace(installed) ? "Earlier version" : installed;
      }
      if (_installedProduct == null || _installedProduct.Version == null) {
        return "Earlier version";
      }
      var version = _installedProduct.Version;
      return version.Build >= 0 ? version.ToString(3) : version.ToString();
    }

    // The uninstall's done page, and the install's through LeaveDonePage once the box is applied;
    // the caller closes the window. False when the restart couldn't start.
    private bool RestartNow() {
      try {
        var shutdown = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "shutdown.exe");
        Process.Start(new ProcessStartInfo(shutdown, "/r /t 0") {
          UseShellExecute = false,
          CreateNoWindow = true
        });
        // The PC restarts: the done page's app start isn't owed any more (review of the r39 fixes,
        // L7; only once the restart started, round 2 L3)
        _appStartOwed = false;
      } catch {
        return false;
      }
      return true;
    }

    // ---- Building blocks (Installer.dc.html classes in brackets) ----------------------------

    // Focus (.pv-btn:focus-visible): a 3 px bubblegum ring outside the control, keyboard only.
    private static Style CreateFocusRingStyle(double radius, double offset) {
      var ring = new FrameworkElementFactory(typeof(Border));
      ring.SetValue(Border.BorderBrushProperty, PyrovisionTheme.FocusRing);
      ring.SetValue(Border.BorderThicknessProperty, new Thickness(3));
      ring.SetValue(Border.CornerRadiusProperty, new CornerRadius(radius));
      ring.SetValue(FrameworkElement.MarginProperty, new Thickness(-offset));
      ring.SetValue(UIElement.SnapsToDevicePixelsProperty, true);
      var template = new ControlTemplate(typeof(Control)) { VisualTree = ring };
      var style = new Style(typeof(Control));
      style.Setters.Add(new Setter(Control.TemplateProperty, template));
      style.Seal();
      return style;
    }

    // Buttons (.pv-btn, .primary, .danger, .small, .link).
    private static Button MakeButton(string text, ButtonKind kind, RoutedEventHandler click) {
      var button = new Button {
        Content = text,
        FontSize = 15,
        FontWeight = FontWeights.SemiBold,
        Padding = new Thickness(18, 0, 18, 0),
        MinHeight = 40,
        MinWidth = 88,
        HorizontalContentAlignment = HorizontalAlignment.Center,
        VerticalContentAlignment = VerticalAlignment.Center,
        Background = PyrovisionTheme.ButtonBackground,
        Foreground = PyrovisionTheme.ButtonText,
        BorderBrush = PyrovisionTheme.ButtonBorder,
        BorderThickness = new Thickness(1)
      };
      double radius = 12;
      Brush hover = PyrovisionTheme.ButtonHoverBackground;
      var disabledLook = false;
      switch (kind) {
        case ButtonKind.Primary:
          button.Background = PyrovisionTheme.PrimaryGradient;
          button.Foreground = PyrovisionTheme.PrimaryText;
          button.BorderThickness = new Thickness(0);
          hover = null;
          disabledLook = true;
          break;
        case ButtonKind.Danger:
          button.Foreground = PyrovisionTheme.DangerOutlineText;
          break;
        case ButtonKind.Small:
          button.FontSize = 13;
          button.Padding = new Thickness(12, 0, 12, 0);
          button.MinHeight = 30;
          button.MinWidth = 0;
          radius = 10;
          break;
        case ButtonKind.Link:
          button.Background = Brushes.Transparent;
          button.BorderThickness = new Thickness(0);
          button.Foreground = PyrovisionTheme.LinkText;
          button.FontSize = 14;
          button.FontWeight = FontWeights.Medium;
          button.Padding = new Thickness(4, 6, 4, 6);
          button.MinHeight = 0;
          button.MinWidth = 0;
          radius = 8;
          hover = null;
          break;
      }
      button.Template = CreateButtonTemplate(radius, hover, disabledLook, kind == ButtonKind.Link);
      button.OverridesDefaultStyle = true;
      button.FocusVisualStyle = FocusRingStyle;
      button.Cursor = Cursors.Hand;
      if (click != null) {
        button.Click += click;
      }
      return button;
    }

    private static ControlTemplate CreateButtonTemplate(double cornerRadius, Brush hoverBackground, bool primaryDisabledLook, bool fadeOnHover) {
      var border = new FrameworkElementFactory(typeof(Border));
      border.Name = "Bd";
      border.SetValue(Border.CornerRadiusProperty, new CornerRadius(cornerRadius));
      border.SetValue(Border.SnapsToDevicePixelsProperty, true);
      border.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
      border.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
      border.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));

      var content = new FrameworkElementFactory(typeof(ContentPresenter));
      content.Name = "Label";
      content.SetValue(ContentPresenter.RecognizesAccessKeyProperty, true);
      content.SetValue(ContentPresenter.SnapsToDevicePixelsProperty, true);
      content.SetValue(ContentPresenter.ContentProperty, new TemplateBindingExtension(ContentControl.ContentProperty));
      content.SetValue(ContentPresenter.ContentTemplateProperty, new TemplateBindingExtension(ContentControl.ContentTemplateProperty));
      content.SetValue(ContentPresenter.HorizontalAlignmentProperty, new TemplateBindingExtension(Control.HorizontalContentAlignmentProperty));
      content.SetValue(ContentPresenter.VerticalAlignmentProperty, new TemplateBindingExtension(Control.VerticalContentAlignmentProperty));
      content.SetValue(ContentPresenter.MarginProperty, new TemplateBindingExtension(Control.PaddingProperty));
      content.SetValue(TextElement.ForegroundProperty, new TemplateBindingExtension(Control.ForegroundProperty));
      border.AppendChild(content);

      var template = new ControlTemplate(typeof(Button));
      template.VisualTree = border;

      if (hoverBackground != null) {
        var hoverTrigger = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
        hoverTrigger.Setters.Add(new Setter(Border.BackgroundProperty, hoverBackground, "Bd"));
        template.Triggers.Add(hoverTrigger);
      }
      if (fadeOnHover) {
        var fadeTrigger = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
        fadeTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.85));
        template.Triggers.Add(fadeTrigger);
      }

      var pressedTrigger = new Trigger {
        Property = Button.IsPressedProperty,
        Value = true
      };
      pressedTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.92));
      template.Triggers.Add(pressedTrigger);

      var disabledTrigger = new Trigger {
        Property = UIElement.IsEnabledProperty,
        Value = false
      };
      if (primaryDisabledLook) {
        // .pv-btn.primary:disabled: a raised panel with an edge and faint text.
        disabledTrigger.Setters.Add(new Setter(Border.BackgroundProperty, PyrovisionTheme.PrimaryDisabledBackground, "Bd"));
        disabledTrigger.Setters.Add(new Setter(Border.BorderBrushProperty, PyrovisionTheme.PrimaryDisabledBorder, "Bd"));
        disabledTrigger.Setters.Add(new Setter(Border.BorderThicknessProperty, new Thickness(1), "Bd"));
        // On the label: the button's own Foreground wins over a trigger
        disabledTrigger.Setters.Add(new Setter(TextElement.ForegroundProperty, PyrovisionTheme.PrimaryDisabledText, "Label"));
      } else {
        disabledTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.58));
      }
      template.Triggers.Add(disabledTrigger);
      return template;
    }

    private static Button MakeCancelButton(string text, RoutedEventHandler click) {
      var button = MakeButton(text, ButtonKind.Secondary, click);
      button.IsCancel = true;
      return button;
    }

    private static void AddFooterButton(StackPanel row, Button button) {
      AddFooterButton(row, button, 10);
    }

    private static void AddFooterButton(StackPanel row, Button button, double gap) {
      button.Margin = new Thickness(row.Children.Count == 0 ? 0 : gap, 0, 0, 0);
      row.Children.Add(button);
    }

    private static Button CreateTitleButton(Geometry glyph, string toolTip) {
      var button = new Button {
        Content = CreateIcon(glyph, PyrovisionTheme.TitleBarGlyph, 14, 2),
        Width = 32,
        Height = 28,
        Background = Brushes.Transparent,
        Foreground = PyrovisionTheme.TitleBarGlyph,
        BorderBrush = Brushes.Transparent,
        BorderThickness = new Thickness(0),
        ToolTip = toolTip,
        IsTabStop = false,
        HorizontalContentAlignment = HorizontalAlignment.Center,
        VerticalContentAlignment = VerticalAlignment.Center
      };
      System.Windows.Automation.AutomationProperties.SetName(button, toolTip);
      button.Template = CreateButtonTemplate(8, null, false, false);
      button.OverridesDefaultStyle = true;
      button.FocusVisualStyle = null;
      return button;
    }

    // Check box and radio button (.su-chk, .su-box): a 20 px sink well with a hover-edge border;
    // when on, it fills bubblegum with a dark tick (a dot for a radio button).
    private static CheckBox MakeCheckBox(string text, bool isChecked) {
      var box = new CheckBox {
        IsChecked = isChecked,
        Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap },
        FontSize = 15,
        Foreground = PyrovisionTheme.TextPrimary,
        Cursor = Cursors.Hand,
        FocusVisualStyle = ToggleFocusRingStyle,
        HorizontalAlignment = HorizontalAlignment.Left
      };
      box.Template = CreateToggleTemplate(typeof(CheckBox), false);
      box.OverridesDefaultStyle = true;
      return box;
    }

    private static RadioButton MakeRadioButton(string text, bool isChecked) {
      var radio = new RadioButton {
        IsChecked = isChecked,
        GroupName = "PyrovisionDisplayDriver",
        Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap },
        FontSize = 15,
        Foreground = PyrovisionTheme.TextPrimary,
        Cursor = Cursors.Hand,
        FocusVisualStyle = ToggleFocusRingStyle,
        HorizontalAlignment = HorizontalAlignment.Left
      };
      radio.Template = CreateToggleTemplate(typeof(RadioButton), true);
      radio.OverridesDefaultStyle = true;
      return radio;
    }

    // The square the check box's tick path is drawn in (its centre is the tick's).
    private const double CheckMarkBox = 17.0;

    private static ControlTemplate CreateToggleTemplate(Type type, bool round) {
      var dock = new FrameworkElementFactory(typeof(DockPanel));
      dock.SetValue(Panel.BackgroundProperty, Brushes.Transparent);
      dock.SetValue(DockPanel.LastChildFillProperty, true);

      var box = new FrameworkElementFactory(typeof(Border));
      box.Name = "Box";
      box.SetValue(DockPanel.DockProperty, Dock.Left);
      box.SetValue(FrameworkElement.WidthProperty, 20.0);
      box.SetValue(FrameworkElement.HeightProperty, 20.0);
      box.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Top);
      box.SetValue(FrameworkElement.MarginProperty, new Thickness(0, 1, 10, 0));
      box.SetValue(Border.CornerRadiusProperty, new CornerRadius(round ? 10 : 6));
      box.SetValue(Border.BorderThicknessProperty, new Thickness(1.5));
      box.SetValue(Border.BackgroundProperty, PyrovisionTheme.ToggleBackground);
      box.SetValue(Border.BorderBrushProperty, PyrovisionTheme.ToggleBorder);

      FrameworkElementFactory mark;
      if (round) {
        mark = new FrameworkElementFactory(typeof(System.Windows.Shapes.Ellipse));
        mark.SetValue(FrameworkElement.WidthProperty, 8.0);
        mark.SetValue(FrameworkElement.HeightProperty, 8.0);
        mark.SetValue(System.Windows.Shapes.Shape.FillProperty, PyrovisionTheme.ToggleMark);
      } else {
        // The board's 13 px tick (its 24-unit path at 0.54), drawn about (8.5, 8.5): the centre of
        // a 17 px square. The Path is that square, centred in the box's inner area. Without the
        // size, a Path measures from its origin to the far edge of its stroke (13.25 x 12.15), so
        // centring that slot put the tick 1.9 px right and 2.4 px low (tester 1, release 50).
        mark = new FrameworkElementFactory(typeof(System.Windows.Shapes.Path));
        mark.SetValue(FrameworkElement.WidthProperty, CheckMarkBox);
        mark.SetValue(FrameworkElement.HeightProperty, CheckMarkBox);
        mark.SetValue(System.Windows.Shapes.Path.DataProperty, Geometry.Parse("M4.7,8.5 L7.4,11.2 L12.3,5.8"));
        mark.SetValue(System.Windows.Shapes.Shape.StrokeProperty, PyrovisionTheme.ToggleMark);
        mark.SetValue(System.Windows.Shapes.Shape.StrokeThicknessProperty, 1.9);
        mark.SetValue(System.Windows.Shapes.Shape.StrokeStartLineCapProperty, PenLineCap.Round);
        mark.SetValue(System.Windows.Shapes.Shape.StrokeEndLineCapProperty, PenLineCap.Round);
        mark.SetValue(System.Windows.Shapes.Shape.StrokeLineJoinProperty, PenLineJoin.Round);
      }
      mark.Name = "Mark";
      mark.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
      mark.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
      mark.SetValue(UIElement.VisibilityProperty, Visibility.Collapsed);
      box.AppendChild(mark);
      dock.AppendChild(box);

      var content = new FrameworkElementFactory(typeof(ContentPresenter));
      content.SetValue(ContentPresenter.RecognizesAccessKeyProperty, true);
      content.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
      content.SetValue(ContentPresenter.ContentProperty, new TemplateBindingExtension(ContentControl.ContentProperty));
      dock.AppendChild(content);

      var template = new ControlTemplate(type) { VisualTree = dock };
      var hoverTrigger = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
      hoverTrigger.Setters.Add(new Setter(Border.BorderBrushProperty, PyrovisionTheme.ToggleOnBackground, "Box"));
      template.Triggers.Add(hoverTrigger);
      var checkedTrigger = new Trigger { Property = System.Windows.Controls.Primitives.ToggleButton.IsCheckedProperty, Value = true };
      checkedTrigger.Setters.Add(new Setter(Border.BackgroundProperty, PyrovisionTheme.ToggleOnBackground, "Box"));
      checkedTrigger.Setters.Add(new Setter(Border.BorderBrushProperty, PyrovisionTheme.ToggleOnBackground, "Box"));
      checkedTrigger.Setters.Add(new Setter(UIElement.VisibilityProperty, Visibility.Visible, "Mark"));
      template.Triggers.Add(checkedTrigger);
      var disabledTrigger = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
      disabledTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.58));
      template.Triggers.Add(disabledTrigger);
      return template;
    }

    // Text (.su-title 24/600, .su-help 15 soft, hints 13-14 muted).
    private static TextBlock MakeTitle(string text) {
      return new TextBlock {
        Text = text,
        FontSize = 24,
        FontWeight = FontWeights.SemiBold,
        Foreground = PyrovisionTheme.TextPrimary,
        TextWrapping = TextWrapping.Wrap
      };
    }

    private static TextBlock MakeHelp(string text) {
      return new TextBlock {
        Text = text,
        FontSize = 15,
        LineHeight = 22,
        Foreground = PyrovisionTheme.TextSecondary,
        TextWrapping = TextWrapping.Wrap
      };
    }

    private static StackPanel MakeTitleBlock(string title, string help) {
      var block = new StackPanel { Orientation = Orientation.Vertical };
      block.Children.Add(MakeTitle(title));
      var helpText = MakeHelp(help);
      helpText.Margin = new Thickness(0, 6, 0, 0);
      block.Children.Add(helpText);
      return block;
    }

    private static TextBlock MakeDetail(string text) {
      return new TextBlock {
        Text = text,
        FontSize = 13,
        Foreground = PyrovisionTheme.TextHint,
        TextWrapping = TextWrapping.Wrap
      };
    }

    private static FrameworkElement WithGap(FrameworkElement element, double gap) {
      var margin = element.Margin;
      element.Margin = new Thickness(margin.Left, gap, margin.Right, margin.Bottom);
      return element;
    }

    private static void Detach(FrameworkElement element) {
      var panel = element.Parent as Panel;
      if (panel != null) {
        panel.Children.Remove(element);
      }
    }

    // .su-row: an icon and a fact.
    private static FrameworkElement MakeIconRow(Geometry icon, string text) {
      var row = new StackPanel { Orientation = Orientation.Horizontal };
      var glyph = CreateIcon(icon, PyrovisionTheme.TextSecondary, 18, 2);
      glyph.Margin = new Thickness(0, 0, 10, 0);
      glyph.VerticalAlignment = VerticalAlignment.Center;
      row.Children.Add(glyph);
      row.Children.Add(new TextBlock {
        Text = text,
        FontSize = 15,
        Foreground = PyrovisionTheme.TextSecondary,
        VerticalAlignment = VerticalAlignment.Center
      });
      return row;
    }

    private static Button MakeOptionsLink(RoutedEventHandler click) {
      var link = MakeButton("Driver options", ButtonKind.Link, click);
      link.HorizontalAlignment = HorizontalAlignment.Left;
      link.Margin = new Thickness(-4, 12, 0, 0);
      return link;
    }

    // .su-card: panel dim, mid edge, 16 px corners.
    private static Border MakeCard() {
      return new Border {
        CornerRadius = new CornerRadius(16),
        Background = PyrovisionTheme.PageCardBackground,
        BorderBrush = PyrovisionTheme.PageCardBorder,
        BorderThickness = new Thickness(1),
        Padding = new Thickness(16, 12, 16, 12),
        Child = new StackPanel { Orientation = Orientation.Vertical }
      };
    }

    private static UIElement MakeCardHeader(string name, UIElement tag) {
      var header = new DockPanel { LastChildFill = true };
      DockPanel.SetDock(tag, Dock.Right);
      header.Children.Add(tag);
      header.Children.Add(new TextBlock {
        Text = name,
        FontSize = 16,
        FontWeight = FontWeights.SemiBold,
        Foreground = PyrovisionTheme.TextPrimary,
        VerticalAlignment = VerticalAlignment.Center,
        TextWrapping = TextWrapping.Wrap,
        Margin = new Thickness(0, 0, 8, 0)
      });
      return header;
    }

    private static TextBlock MakeCardText(string text) {
      return new TextBlock {
        Text = text,
        FontSize = 14,
        LineHeight = 20,
        Foreground = PyrovisionTheme.TextSecondary,
        TextWrapping = TextWrapping.Wrap,
        Margin = new Thickness(0, 6, 0, 0)
      };
    }

    // .su-tag: a pill; mint on a green edge for the open-source one.
    private static UIElement MakeTag(string text, bool openSource) {
      return new Border {
        CornerRadius = new CornerRadius(999),
        BorderThickness = new Thickness(1),
        BorderBrush = openSource ? PyrovisionTheme.OpenSourceTagBorder : PyrovisionTheme.TagBorder,
        Padding = new Thickness(10, 3, 10, 3),
        VerticalAlignment = VerticalAlignment.Center,
        Child = new TextBlock {
          Text = text,
          FontSize = 12,
          FontWeight = FontWeights.SemiBold,
          Foreground = openSource ? PyrovisionTheme.OpenSourceTagText : PyrovisionTheme.TagText
        }
      };
    }

    private static FrameworkElement MakeVersionCard(string label, string version, bool isNew) {
      var stack = new StackPanel { Orientation = Orientation.Vertical };
      stack.Children.Add(new TextBlock { Text = label, FontSize = 13, Foreground = PyrovisionTheme.TextHint });
      stack.Children.Add(new TextBlock {
        Text = version,
        FontSize = 18,
        FontWeight = FontWeights.SemiBold,
        Foreground = isNew ? PyrovisionTheme.VersionNewText : PyrovisionTheme.TextPrimary,
        Margin = new Thickness(0, 2, 0, 0),
        TextTrimming = TextTrimming.CharacterEllipsis
      });
      return new Border {
        CornerRadius = new CornerRadius(14),
        Background = PyrovisionTheme.PageCardBackground,
        BorderBrush = isNew ? PyrovisionTheme.VersionNewBorder : PyrovisionTheme.PageCardBorder,
        BorderThickness = new Thickness(1),
        Padding = new Thickness(14, 10, 14, 10),
        Child = stack
      };
    }

    // The 56 px status badge: green check on a green tint, or a red glyph on a red tint.
    private static FrameworkElement MakeBadge(bool success, Geometry glyph, double size, double stroke) {
      var badge = new Border {
        Width = 56,
        Height = 56,
        CornerRadius = new CornerRadius(18),
        BorderThickness = new Thickness(1),
        Background = success ? PyrovisionTheme.SuccessBadgeBackground : PyrovisionTheme.DangerBadgeBackground,
        BorderBrush = success ? PyrovisionTheme.SuccessBadgeBorder : PyrovisionTheme.DangerBadgeBorder,
        HorizontalAlignment = HorizontalAlignment.Left
      };
      var icon = CreateIcon(glyph, success ? PyrovisionTheme.SuccessGlyph : PyrovisionTheme.DangerGlyph, size, stroke);
      icon.HorizontalAlignment = HorizontalAlignment.Center;
      icon.VerticalAlignment = VerticalAlignment.Center;
      badge.Child = icon;
      return badge;
    }

    // .su-note: amber (heads-up) or green (reassurance), an icon and one line.
    private static FrameworkElement MakeNote(bool green, string text, Geometry glyph) {
      var row = new DockPanel { LastChildFill = true };
      var icon = CreateIcon(glyph ?? TvIconGeometry(), green ? PyrovisionTheme.SuccessGlyph : PyrovisionTheme.WarningGlyph, 18, green ? 2.5 : 2);
      icon.Margin = new Thickness(0, 1, 10, 0);
      icon.VerticalAlignment = VerticalAlignment.Top;
      DockPanel.SetDock(icon, Dock.Left);
      row.Children.Add(icon);
      row.Children.Add(new TextBlock {
        Text = text,
        FontSize = 14,
        LineHeight = 20,
        Foreground = PyrovisionTheme.TextPrimary,
        TextWrapping = TextWrapping.Wrap
      });
      return new Border {
        CornerRadius = new CornerRadius(14),
        Padding = new Thickness(14, 12, 14, 12),
        BorderThickness = new Thickness(1),
        Background = green ? PyrovisionTheme.SuccessNoteBackground : PyrovisionTheme.WarningNoteBackground,
        BorderBrush = green ? PyrovisionTheme.SuccessNoteBorder : PyrovisionTheme.WarningNoteBorder,
        Child = row
      };
    }

    // A section of the driver-options dialog.
    private static StackPanel MakeOptionSection(string title, bool first) {
      var section = new StackPanel {
        Orientation = Orientation.Vertical,
        Margin = new Thickness(0, first ? 4 : 18, 0, 0)
      };
      section.Children.Add(new TextBlock {
        Text = title,
        FontSize = 15,
        FontWeight = FontWeights.SemiBold,
        Foreground = PyrovisionTheme.TextPrimary,
        Margin = new Thickness(0, 0, 0, 8)
      });
      return section;
    }

    private static TextBlock MakeOptionHint(string text) {
      return new TextBlock {
        Text = text,
        FontSize = 13,
        LineHeight = 19,
        Foreground = PyrovisionTheme.TextHint,
        TextWrapping = TextWrapping.Wrap,
        Margin = new Thickness(0, 8, 0, 0)
      };
    }

    // The mark: a flame (bubblegum) with a goggle lens (peach), drawn on a 34-unit box as in the
    // boards; the 56 px one on Welcome adds the lens glint.
    private static FrameworkElement CreateMark(double size, double flameStroke, bool glint) {
      var canvas = new Canvas { Width = 34, Height = 34 };
      canvas.Children.Add(new System.Windows.Shapes.Path {
        Data = Geometry.Parse("M17,3 C19,8 25,11 25,18 A8,8 0 0 1 9,18 C9,14 11,12 12,10 C13,13 14,14 15,14 C15,10 14,7 17,3 Z"),
        Stroke = PyrovisionTheme.MarkFlame,
        StrokeThickness = flameStroke,
        StrokeLineJoin = PenLineJoin.Round
      });
      canvas.Children.Add(new System.Windows.Shapes.Path {
        Data = new EllipseGeometry(new Point(17, 19.5), 4.2, 3.4),
        Stroke = PyrovisionTheme.MarkLens,
        StrokeThickness = glint ? 1.6 : 2.4
      });
      if (glint) {
        canvas.Children.Add(new System.Windows.Shapes.Path {
          Data = new EllipseGeometry(new Point(18.4, 18.6), 0.9, 0.9),
          Fill = PyrovisionTheme.MarkGlint
        });
      }
      return new Viewbox {
        Width = size,
        Height = size,
        Child = canvas,
        HorizontalAlignment = HorizontalAlignment.Left
      };
    }

    // An icon on the 24-unit grid (ui-guidelines.md: round strokes, no fills).
    private static FrameworkElement CreateIcon(Geometry geometry, Brush stroke, double size, double strokeWidth) {
      var canvas = new Canvas { Width = 24, Height = 24 };
      canvas.Children.Add(new System.Windows.Shapes.Path {
        Data = geometry,
        Stroke = stroke,
        StrokeThickness = strokeWidth,
        StrokeStartLineCap = PenLineCap.Round,
        StrokeEndLineCap = PenLineCap.Round,
        StrokeLineJoin = PenLineJoin.Round
      });
      return new Viewbox { Width = size, Height = size, Child = canvas };
    }

    // .su-dot.now: a mid-edge ring with a peach arc that turns (still when Windows' animations
    // are off).
    private static FrameworkElement CreateSpinner() {
      var grid = new Grid { Width = 20, Height = 20 };
      grid.Children.Add(new System.Windows.Shapes.Ellipse {
        Stroke = PyrovisionTheme.StepNowTrack,
        StrokeThickness = 2.5
      });
      var arc = new System.Windows.Shapes.Path {
        Data = Geometry.Parse("M3.81,3.81 A8.75,8.75 0 0 1 16.19,3.81"),
        Stroke = PyrovisionTheme.StepNowArc,
        StrokeThickness = 2.5,
        StrokeStartLineCap = PenLineCap.Round,
        StrokeEndLineCap = PenLineCap.Round,
        Width = 20,
        Height = 20,
        RenderTransformOrigin = new Point(0.5, 0.5)
      };
      var rotate = new RotateTransform(0);
      arc.RenderTransform = rotate;
      grid.Children.Add(arc);
      if (SystemParameters.ClientAreaAnimation) {
        rotate.BeginAnimation(RotateTransform.AngleProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 360,
          new Duration(TimeSpan.FromSeconds(0.9))) { RepeatBehavior = System.Windows.Media.Animation.RepeatBehavior.Forever });
      }
      return grid;
    }

    private static Geometry CheckGeometry() {
      return Geometry.Parse("M5,12 L10,17 L19,7");
    }

    private static Geometry DriveIconGeometry() {
      return Geometry.Parse("M6,5 L18,5 A3,3 0 0 1 21,8 L21,16 A3,3 0 0 1 18,19 L6,19 A3,3 0 0 1 3,16 L3,8 A3,3 0 0 1 6,5 Z M7,15 L11,15");
    }

    private static Geometry ShieldIconGeometry() {
      return Geometry.Parse("M12,3 L19,6 L19,11 C19,15.5 16,19 12,21 C8,19 5,15.5 5,11 L5,6 Z");
    }

    private static Geometry TvIconGeometry() {
      return Geometry.Parse("M4,5 L20,5 A2,2 0 0 1 22,7 L22,16 A2,2 0 0 1 20,18 L4,18 A2,2 0 0 1 2,16 L2,7 A2,2 0 0 1 4,5 Z M7,21 L17,21");
    }

    private static Geometry RestartIconGeometry() {
      return Geometry.Parse("M20,12 A8,8 0 1 1 17.7,6.3 M20,4 L20,9 L15,9");
    }

    // ---- Window plumbing ----------------------------------------------------------------

    private void TitleBarMouseLeftButtonDown(object sender, MouseButtonEventArgs e) {
      if (e.ChangedButton == MouseButton.Left) {
        DragMove();
      }
    }

    private void MinimizeClicked(object sender, RoutedEventArgs e) {
      WindowState = WindowState.Minimized;
    }

    private void InstallerWindowLoaded(object sender, RoutedEventArgs e) {
      BringWindowToFront();
      FocusDefaultActionControl();
      Dispatcher.BeginInvoke(new Action(() => {
        BringWindowToFront();
        FocusDefaultActionControl();
      }), DispatcherPriority.ContextIdle);
    }

    protected override void OnSourceInitialized(EventArgs e) {
      base.OnSourceInitialized(e);
      // Apply shell identity to the concrete top-level window handle as early as
      // possible so Windows does not briefly bucket the installer under the
      // installed app or temporary generic taskbar identities while WPF loads.
      ShellIdentity.TryApplyInstallerWindowIdentity(
        new WindowInteropHelper(this).Handle,
        BuildFlavor.IsUninstallOnly ? "Pyrovision Uninstaller" : "Pyrovision Setup"
      );
      ApplyWindowCorners(new WindowInteropHelper(this).Handle);
    }

    // Without WS_THICKFRAME Windows 11 no longer rounds the window by itself: ask DWM for the
    // rounded corners (DWM's own radius, about 8 px, not the boards' 12 px .su-win radius) and a
    // border in the window's edge colour, which DWM draws along the rounded outline. Windows 10 has neither attribute and refuses both; the
    // window then stays square with its own 1 px border.
    private static void ApplyWindowCorners(IntPtr handle) {
      if (handle == IntPtr.Zero) {
        return;
      }
      try {
        var round = DWMWCP_ROUND;
        DwmSetWindowAttribute(handle, DWMWA_WINDOW_CORNER_PREFERENCE, ref round, sizeof(int));
        if (!PyrovisionTheme.ContrastTheme) {
          var edge = PyrovisionTheme.Edge;
          var colorRef = edge.R | (edge.G << 8) | (edge.B << 16);
          DwmSetWindowAttribute(handle, DWMWA_BORDER_COLOR, ref colorRef, sizeof(int));
        }
      }
      catch (DllNotFoundException) {
      }
      catch (EntryPointNotFoundException) {
      }
    }

    // Enter is the page's primary action (IsDefault) and Esc its Cancel, Back or Close
    // (IsCancel); focus starts where the board says (Cancel on destructive pages).
    private void FocusDefaultActionControl() {
      if (_overlayGrid.Visibility == Visibility.Visible) {
        return;
      }
      if (_pageFocus != null && _pageFocus.IsVisible && _pageFocus.IsEnabled) {
        _pageFocus.Focus();
      }
    }

    private void BringWindowToFront() {
      if (WindowState == WindowState.Minimized) {
        WindowState = WindowState.Normal;
      }

      Show();
      Activate();

      var handle = new WindowInteropHelper(this).Handle;
      if (handle == IntPtr.Zero) {
        return;
      }

      ShowWindow(handle, SW_RESTORE);
      SetWindowPos(handle, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
      SetWindowPos(handle, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
      BringWindowToTop(handle);
      SetForegroundWindow(handle);
    }

    // A close while the done page's box is owed (the title bar's X, Alt+F4, the taskbar) leaves
    // the page as Done does, without the app's window; a close while that runs waits for it
    // (review of track W, L5). Only LeaveDonePage's own Close() goes through.
    // While setup works no close goes through: msiexec would run on with no window, and nothing would
    // start the app. The X is greyed then, but Alt+F4 and the taskbar's Close don't ask it.
    protected override void OnClosing(CancelEventArgs e) {
      if (_isBusy) {
        e.Cancel = true;
        return;
      }
      if (!e.Cancel && _donePageLeave != DonePageLeave.Left && (_startAtLoginOwed || _donePageLeave == DonePageLeave.Leaving)) {
        e.Cancel = true;
        LeaveDonePage(false, false);
      }
      base.OnClosing(e);
    }

    protected override void OnClosed(EventArgs e) {
      _windowClosed = true;
      StopOverlayAutoClose();
      StopProgressWatch();
      // Closed with the box still owed (a close that couldn't wait): applied as shown, never on
      // the UI thread (the app's switch is waited for up to 60 s) but on a foreground thread, which
      // keeps the process until it is done; then the app starts, to the tray
      if (_startAtLoginOwed) {
        _startAtLoginOwed = false;
        var on = _startAtLoginCheckBox.IsChecked == true;
        var appOwed = _appStartOwed;
        _appStartOwed = false;
        new Thread(() => {
          ApplyStartAtLogin(on);
          if (appOwed) {
            InstallerRunner.StartAppFromWindow(InstallerRunner.DefaultInstallDirectory, false);
          }
        }) { IsBackground = false }.Start();
      }
      StartOwedApp(false);
      base.OnClosed(e);
    }

    private enum DonePageLeave { Not, Leaving, Left }
    private DonePageLeave _donePageLeave;
    private bool _windowClosed;
    private Button _doneButton;
    private Button _restartButton;

    // Leaves the done page, whichever way (Done, the title bar's X, Alt+F4, Restart now), once
    // (review of track W, L5): Done, Restart now, the X and the boxes are disabled meanwhile; the
    // box is applied off the UI thread (the app's switch takes a few seconds: it makes a logon
    // task), then the PC restarts or the app starts, then the window closes, unless it already has.
    private async void LeaveDonePage(bool showApp, bool restart) {
      if (_donePageLeave != DonePageLeave.Not) {
        return;
      }
      _donePageLeave = DonePageLeave.Leaving;
      SetDonePageEnabled(false);
      if (_startAtLoginOwed) {
        _startAtLoginOwed = false;
        var on = _startAtLoginCheckBox.IsChecked == true;
        await Task.Run(() => ApplyStartAtLogin(on));
      }
      if (_windowClosed) {
        return;
      }
      if (restart && !RestartNow()) {
        // The restart didn't start: the page stays (the box is applied), Done still leaves it
        _donePageLeave = DonePageLeave.Not;
        SetDonePageEnabled(true);
        return;
      }
      StartOwedApp(showApp);
      _donePageLeave = DonePageLeave.Left;
      if (!_windowClosed) {
        Close();
      }
    }

    private void SetDonePageEnabled(bool enabled) {
      _titleCloseButton.IsEnabled = enabled;
      _titleCloseButton.Opacity = enabled ? 1.0 : 0.6;
      foreach (var control in new Control[] { _doneButton, _restartButton, _openNowCheckBox, _startAtLoginCheckBox }) {
        if (control != null) {
          control.IsEnabled = enabled;
        }
      }
    }

    // Set by the done page of an install: the app is started once, when the page is left.
    private bool _appStartOwed;
    // Likewise "Start Pyrovision when I sign in": applied once when the done page is left, whichever
    // way (Done, the title bar's X, Restart now), before the app starts.
    private bool _startAtLoginOwed;
    private bool _startAtLoginFresh;
    private string _startAtLoginLog;
    // Start at login before an update (review of track W, L6): read when the install started; null
    // when it couldn't be read or for a fresh install
    private Task<InstallerRunner.StartAtLoginState> _startAtLoginRead;
    private bool? _startAtLoginWas;

    // Ticked: on. Unticked: off, except where nothing is there to turn off (a fresh install, or an
    // update where it was off).
    private void ApplyStartAtLogin(bool on) {
      if (!on && (_startAtLoginFresh || _startAtLoginWas == false)) {
        return;
      }
      var outcome = InstallerRunner.SetStartAtLoginAsUser(InstallerRunner.DefaultInstallDirectory, on);
      if (!string.IsNullOrWhiteSpace(_startAtLoginLog)) {
        InstallerRunner.LogSetupLine(_startAtLoginLog, "Start Pyrovision when I sign in (" + (on ? "ticked" : "unticked") + "): " + outcome + ".");
      }
    }

    private void StartOwedApp(bool showWindow) {
      if (!_appStartOwed) {
        return;
      }
      _appStartOwed = false;
      InstallerRunner.StartAppFromWindow(InstallerRunner.DefaultInstallDirectory, showWindow);
    }

    private const int DWMWA_WINDOW_CORNER_PREFERENCE = 33;
    private const int DWMWA_BORDER_COLOR = 34;
    private const int DWMWCP_ROUND = 2;

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool BringWindowToTop(IntPtr hWnd);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowPos(
      IntPtr hWnd,
      IntPtr hWndInsertAfter,
      int X,
      int Y,
      int cx,
      int cy,
      uint uFlags);

    private void TitleMinimizeMouseEnter(object sender, MouseEventArgs e) {
      var button = sender as Button;
      if (button == null) {
        return;
      }
      button.Background = PyrovisionTheme.TitleButtonHoverBackground;
    }

    private void TitleCloseMouseEnter(object sender, MouseEventArgs e) {
      _titleCloseButton.Background = PyrovisionTheme.TitleCloseHoverBackground;
      SetTitleGlyph(_titleCloseButton, PyrovisionTheme.TitleCloseHoverText);
    }

    private void TitleButtonMouseLeave(object sender, MouseEventArgs e) {
      var button = sender as Button;
      if (button == null) {
        return;
      }
      button.Background = Brushes.Transparent;
      SetTitleGlyph(button, PyrovisionTheme.TitleBarGlyph);
    }

    private static void SetTitleGlyph(Button button, Brush brush) {
      var viewbox = button.Content as Viewbox;
      var canvas = viewbox == null ? null : viewbox.Child as Canvas;
      if (canvas == null) {
        return;
      }
      foreach (var child in canvas.Children) {
        var shape = child as System.Windows.Shapes.Shape;
        if (shape != null) {
          shape.Stroke = brush;
        }
      }
    }

    private static string BuildComponentFailureDetail(IReadOnlyList<string> componentFailures) {
      if (componentFailures == null || componentFailures.Count == 0) {
        return "The operation completed with warnings.";
      }

      var lines = new List<string> {
        "The operation completed, but some components failed:"
      };
      foreach (var failure in componentFailures.Where(item => !string.IsNullOrWhiteSpace(item))) {
        lines.Add("- " + failure.Trim());
      }
      return string.Join("\n", lines);
    }

    private static string NormalizeInstallPath(string installPath) {
      var trimmedPath = (installPath ?? string.Empty).Trim();
      if (trimmedPath.Length == 0) {
        throw new InvalidOperationException("Choose an install folder before clicking Install or Update.");
      }

      string fullPath;
      try {
        fullPath = Path.GetFullPath(trimmedPath);
      } catch (Exception ex) {
        if (ex is ArgumentException || ex is NotSupportedException || ex is PathTooLongException) {
          throw new InvalidOperationException("The install folder path is invalid. Choose a different folder and try again.");
        }
        throw;
      }

      // Block UNC / network paths — Windows services cannot reliably run from network locations
      if (fullPath.StartsWith(@"\\", StringComparison.Ordinal)) {
        throw new InvalidOperationException("Network paths (UNC) are not supported. Pyrovision runs as a Windows service and must be installed on a local drive.");
      }

      // Verify the drive exists
      var root = Path.GetPathRoot(fullPath);
      if (!string.IsNullOrEmpty(root) && !Directory.Exists(root)) {
        throw new InvalidOperationException("The drive " + root.TrimEnd('\\') + " does not exist. Choose an install folder on an available local drive.");
      }

      return fullPath;
    }

    /// <summary>
    /// Checks available disk space and returns a warning message, or null if space is sufficient.
    /// </summary>
    private static string CheckDiskSpace(string installPath) {
      try {
        var root = Path.GetPathRoot(installPath);
        if (string.IsNullOrEmpty(root)) return null;
        var driveInfo = new DriveInfo(root);
        if (driveInfo.IsReady && driveInfo.AvailableFreeSpace < InstallSizeMb * 1024 * 1024) {
          var availableMb = driveInfo.AvailableFreeSpace / (1024 * 1024);
          return "Drive " + root.TrimEnd('\\') + " has " + availableMb + " MB free. "
            + "Pyrovision needs about " + InstallSizeMb + " MB, so it may not install.";
        }
      } catch {
        // Non-fatal — skip the check if drive info is unavailable
      }
      return null;
    }

    private static string BuildFailureDetail(string message) {
      if (!string.IsNullOrWhiteSpace(message)) {
        return message;
      }
      return "The operation did not complete as expected. Check the MSI log in " + Path.GetTempPath() + " for details, or try running the installer as Administrator.";
    }

    private enum InstallActionKind {
      Install,
      Upgrade,
      Downgrade,
      Reinstall
    }

    private InstallActionKind GetInstallActionKind() {
      if (_installedProduct == null) {
        // An earlier Pyrovision of separate parts is always older than the one install
        return _earlierSeparateInstall ? InstallActionKind.Upgrade : InstallActionKind.Install;
      }

      var targetVersion = _payloadMsiInfo == null ? _bundleVersion : _payloadMsiInfo.Version;
      if (_installedProduct.Version != null && targetVersion != null && _installedProduct.Version > targetVersion) {
        return InstallActionKind.Downgrade;
      }

      if (_installedProduct.Version != null && targetVersion != null && _installedProduct.Version < targetVersion) {
        return InstallActionKind.Upgrade;
      }

      var sameVersionAction = GetSameVersionProductCodeAction();
      if (sameVersionAction.HasValue) {
        return sameVersionAction.Value;
      }

      return InstallActionKind.Reinstall;
    }

    private InstallActionKind? GetSameVersionProductCodeAction() {
      if (_installedProduct == null || _payloadMsiInfo == null) {
        return null;
      }
      if (string.IsNullOrWhiteSpace(_installedProduct.ProductCode) || string.IsNullOrWhiteSpace(_payloadMsiInfo.ProductCode)) {
        return null;
      }

      string installedProductCode;
      string payloadProductCode;
      if (!InstallerRunner.TryNormalizeSortableProductCode(_installedProduct.ProductCode, out installedProductCode)
        || !InstallerRunner.TryNormalizeSortableProductCode(_payloadMsiInfo.ProductCode, out payloadProductCode)) {
        return null;
      }

      var comparison = string.CompareOrdinal(payloadProductCode, installedProductCode);
      if (comparison > 0) {
        return InstallActionKind.Upgrade;
      }
      if (comparison < 0) {
        return InstallActionKind.Downgrade;
      }

      return InstallActionKind.Reinstall;
    }

    private string GetTargetVersionText() {
      if (_payloadMsiInfo != null && !string.IsNullOrWhiteSpace(_payloadMsiInfo.ProductVersionText)) {
        return _payloadMsiInfo.ProductVersionText.Trim();
      }
      if (_payloadMsiInfo != null && !string.IsNullOrWhiteSpace(_payloadMsiInfo.VersionText)) {
        return _payloadMsiInfo.VersionText;
      }
      return _bundleVersion.ToString(3);
    }

    private string BuildInstallButtonLabel() {
      switch (GetInstallActionKind()) {
        case InstallActionKind.Install:
          return "Install";
        case InstallActionKind.Upgrade:
          return "Update";
        case InstallActionKind.Downgrade:
          return "Downgrade";
        default:
          return "Reinstall";
      }
    }

    private string ResolvePreferredInstallDirectory() {
      var candidates = new[] {
        _installedProduct == null ? null : _installedProduct.InstallLocation
      };

      foreach (var candidate in candidates) {
        // Pyrovision: the engine's own default folder before 0.2.0 becomes the one install's;
        // the MSI moves its state (move-engine-state.ps1). A custom folder is kept.
        if (InstallerRunner.IsLegacyDefaultInstallDirectory(candidate)) {
          return InstallerRunner.DefaultInstallDirectory;
        }
        if (!string.IsNullOrWhiteSpace(candidate)) {
          return candidate;
        }
      }

      return InstallerRunner.DefaultInstallDirectory;
    }

    private static bool IsSudoVdaSelectedInConfiguration(string installDirectory) {
      return InstallerRunner.IsSudoVdaSelectedInConfiguration(installDirectory);
    }

    // "Read licence" opens the full text in this window (Installer.dc.html, Licence).
    private async Task ShowLicenseDialogAsync(string title, string text) {
      var textHeight = ActualHeight - 300;
      if (double.IsNaN(textHeight) || textHeight < 140) {
        textHeight = 140;
      }
      if (textHeight > 260) {
        textHeight = 260;
      }

      await ShowOverlayAsync(
        title,
        string.Empty,
        "Close",
        string.Empty,
        false,
        content => {
          var licenseTextBox = new TextBox {
            Text = text,
            IsReadOnly = true,
            AcceptsReturn = true,
            TextWrapping = TextWrapping.Wrap,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            MinHeight = textHeight,
            MaxHeight = textHeight,
            FontSize = 13,
            Background = PyrovisionTheme.InputBackground,
            Foreground = PyrovisionTheme.InputText,
            BorderBrush = PyrovisionTheme.ReadOnlyFieldBorder,
            CaretBrush = PyrovisionTheme.InputCaret,
            Padding = new Thickness(12)
          };
          content.Children.Add(licenseTextBox);
        },
        0);
    }

    private static string LoadEmbeddedLicenseText() {
      return LoadEmbeddedText("License.txt", "This test build has no copy of the licence. It's the GNU GPL 3.0: https://www.gnu.org/licenses/gpl-3.0.txt");
    }

    private static string LoadEmbeddedText(string resourceName, string fallbackText) {
      try {
        var assembly = Assembly.GetExecutingAssembly();
        using (var stream = assembly.GetManifestResourceStream(resourceName)) {
          if (stream == null) {
            return fallbackText;
          }

          using (var reader = new StreamReader(stream)) {
            var content = reader.ReadToEnd();
            if (string.IsNullOrWhiteSpace(content)) {
              return fallbackText;
            }
            return content;
          }
        }
      } catch {
        return fallbackText;
      }
    }

    private void ResolveOverlay(string result) {
      StopOverlayAutoClose();
      var tcs = _overlayTcs;
      if (tcs == null || tcs.Task.IsCompleted) {
        return;
      }
      _overlayGrid.Visibility = Visibility.Collapsed;
      _bodyScroll.IsEnabled = true;
      _footer.IsEnabled = true;
      _overlayTcs = null;
      tcs.TrySetResult(result);
      Dispatcher.BeginInvoke(new Action(FocusDefaultActionControl), DispatcherPriority.Input);
    }

    private Task<string> ShowOverlayAsync(
      string title,
      string message,
      string primaryText,
      string secondaryText,
      bool showSecondary,
      Action<StackPanel> buildContent,
      int autoCloseSeconds) {
      if (_overlayTcs != null && !_overlayTcs.Task.IsCompleted) {
        _overlayTcs.TrySetResult("secondary");
      }
      StopOverlayAutoClose();

      _overlayTitleText.Text = title ?? string.Empty;
      _overlayMessageText.Text = message ?? string.Empty;
      _overlayMessageText.Visibility = string.IsNullOrEmpty(message) ? Visibility.Collapsed : Visibility.Visible;
      _overlayContentHost.Children.Clear();
      if (buildContent != null) {
        buildContent(_overlayContentHost);
      }

      _overlayPrimaryButton.Content = primaryText ?? "OK";
      _overlayPrimaryButton.Background = PyrovisionTheme.PrimaryGradient;

      _overlaySecondaryButton.Content = secondaryText ?? "Cancel";
      _overlaySecondaryButton.Visibility = showSecondary ? Visibility.Visible : Visibility.Collapsed;
      _overlayPrimaryButton.IsCancel = !showSecondary;
      _overlaySecondaryButton.IsCancel = showSecondary;
      if (autoCloseSeconds > 0 && !showSecondary) {
        _overlayHintText.Visibility = Visibility.Visible;
        _overlayAutoCloseProgressBar.Visibility = Visibility.Visible;
        StartOverlayAutoClose(autoCloseSeconds);
      } else {
        _overlayHintText.Text = string.Empty;
        _overlayHintText.Visibility = Visibility.Collapsed;
        _overlayAutoCloseProgressBar.Visibility = Visibility.Collapsed;
        _overlayAutoCloseProgressBar.Value = 0;
      }

      // Else Enter, Esc and Tab still reach the page behind the dialog. Only its two parents: the
      // buttons' own IsEnabled follows the page's state.
      _bodyScroll.IsEnabled = false;
      _footer.IsEnabled = false;
      _overlayGrid.Visibility = Visibility.Visible;
      _overlayPrimaryButton.Focus();

      _overlayTcs = new TaskCompletionSource<string>();
      return _overlayTcs.Task;
    }

    private void StartOverlayAutoClose(int seconds) {
      _overlayAutoCloseSecondsRemaining = seconds <= 0 ? 0 : seconds;
      if (_overlayAutoCloseSecondsRemaining <= 0) {
        return;
      }

      _overlayAutoCloseDeadlineUtc = DateTime.UtcNow.AddSeconds(_overlayAutoCloseSecondsRemaining);
      _overlayAutoCloseTotalSeconds = _overlayAutoCloseSecondsRemaining;
      _overlayAutoCloseProgressBar.Minimum = 0;
      _overlayAutoCloseProgressBar.Maximum = _overlayAutoCloseTotalSeconds;
      _overlayAutoCloseProgressBar.Value = 0;
      UpdateOverlayAutoCloseCountdownUi();
      _overlayAutoCloseTimer = new DispatcherTimer {
        Interval = TimeSpan.FromMilliseconds(100)
      };
      _overlayAutoCloseTimer.Tick += OverlayAutoCloseTimerTick;
      _overlayAutoCloseTimer.Start();
    }

    private void StopOverlayAutoClose() {
      if (_overlayAutoCloseTimer == null) {
        return;
      }
      _overlayAutoCloseTimer.Stop();
      _overlayAutoCloseTimer.Tick -= OverlayAutoCloseTimerTick;
      _overlayAutoCloseTimer = null;
      _overlayAutoCloseSecondsRemaining = 0;
      _overlayAutoCloseTotalSeconds = 0;
      _overlayAutoCloseProgressBar.Value = 0;
    }

    private void OverlayAutoCloseTimerTick(object sender, EventArgs e) {
      if (UpdateOverlayAutoCloseCountdownUi()) {
        ResolveOverlay("primary");
      }
    }

    private bool UpdateOverlayAutoCloseCountdownUi() {
      var secondsRemaining = (_overlayAutoCloseDeadlineUtc - DateTime.UtcNow).TotalSeconds;
      if (secondsRemaining < 0) {
        secondsRemaining = 0;
      }

      var secondsElapsed = _overlayAutoCloseTotalSeconds - secondsRemaining;
      if (secondsElapsed < 0) {
        secondsElapsed = 0;
      }
      if (secondsElapsed > _overlayAutoCloseProgressBar.Maximum) {
        secondsElapsed = _overlayAutoCloseProgressBar.Maximum;
      }
      _overlayAutoCloseProgressBar.Value = secondsElapsed;
      var displaySeconds = (int)Math.Ceiling(secondsRemaining);
      if (displaySeconds <= 0) {
        _overlayHintText.Text = "Closing…";
        return true;
      }

      _overlayHintText.Text = "Closes in " + displaySeconds + " s";
      return false;
    }

    private async Task<bool> ShowOverlayConfirmAsync(string title, string message, string confirmText, string cancelText, bool destructive) {
      var task = ShowOverlayAsync(title, message, confirmText, cancelText, true, null, 0);
      if (destructive) {
        _overlayPrimaryButton.Background = PyrovisionTheme.DangerBackground;
      }
      var result = await task;
      return string.Equals(result, "primary", StringComparison.OrdinalIgnoreCase);
    }

    private async Task ShowOverlayInfoAsync(string title, string message) {
      await ShowOverlayAsync(
        title,
        message,
        "OK",
        string.Empty,
        false,
        null,
        0);
    }

    private const string ReportNotSaved = "The report couldn't be saved. Choose another folder.";

    private async Task SaveInstallFailureSupportBundleAsync(string failureDetail, InstallerResult installResult) {
      var timestamp = DateTime.Now.ToString("yyyyMMdd_HHmmss");
      var saveDialog = new SaveFileDialog {
        Title = "Save report",
        Filter = "Log report (*.txt)|*.txt",
        DefaultExt = ".txt",
        AddExtension = true,
        OverwritePrompt = true,
        FileName = "pyrovision-engine-install-logs-" + timestamp + ".txt",
        InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)
      };

      var selected = saveDialog.ShowDialog(this);
      if (selected != true || string.IsNullOrWhiteSpace(saveDialog.FileName)) {
        return;
      }

      var failed = false;
      var outputPath = saveDialog.FileName;
      try {
        await Task.Run(() => WriteInstallFailureSupportReport(outputPath, failureDetail, installResult));
      } catch (Exception) {
        failed = true;
      }

      if (failed) {
        await ShowOverlayInfoAsync("Report not saved", ReportNotSaved);
        return;
      }

      if (await ShowOverlayConfirmAsync(
        "Report saved",
        "Saved to " + outputPath + ". Send it with a tester report.",
        "Open form",
        "Close",
        false)) {
        OpenExternalUrl(SupportReportUrl);
      }
    }

    private async Task SaveInstallWarningSupportBundleAsync(string warningDetail, InstallerResult installResult) {
      var timestamp = DateTime.Now.ToString("yyyyMMdd_HHmmss");
      var saveDialog = new SaveFileDialog {
        Title = "Save report",
        Filter = "Log report (*.txt)|*.txt",
        DefaultExt = ".txt",
        AddExtension = true,
        OverwritePrompt = true,
        FileName = "pyrovision-engine-install-warnings-" + timestamp + ".txt",
        InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)
      };

      var selected = saveDialog.ShowDialog(this);
      if (selected != true || string.IsNullOrWhiteSpace(saveDialog.FileName)) {
        return;
      }

      var failed = false;
      var outputPath = saveDialog.FileName;
      try {
        await Task.Run(() => WriteInstallWarningSupportReport(outputPath, warningDetail, installResult));
      } catch (Exception) {
        failed = true;
      }

      if (failed) {
        await ShowOverlayInfoAsync("Report not saved", ReportNotSaved);
        return;
      }

      if (await ShowOverlayConfirmAsync(
        "Report saved",
        "Saved to " + outputPath + ". Send it with a tester report.",
        "Open form",
        "Close",
        false)) {
        OpenExternalUrl(SupportReportUrl);
      }
    }

    private void WriteInstallFailureSupportReport(string outputPath, string failureDetail, InstallerResult installResult) {
      var candidateLogs = CollectSupportLogFiles(installResult == null ? null : installResult.LogPath);
      var destination = "Pyrovision tester report";
      var executionVersion = _bundleVersion.ToString(3);
      SaveReportFile(outputPath, writer => {
        writer.WriteLine(BuildSupportSummary(destination, executionVersion, failureDetail, installResult, candidateLogs.Count, "Pyrovision install failure report", "Failure detail:"));
        writer.WriteLine();

        if (candidateLogs.Count == 0) {
          writer.WriteLine("No installer logs were found.");
          return;
        }

        foreach (var file in candidateLogs) {
          WriteReportLog(writer, file);
        }
      });
    }

    private void WriteInstallWarningSupportReport(string outputPath, string warningDetail, InstallerResult installResult) {
      var candidateLogs = CollectSupportLogFiles(installResult == null ? null : installResult.LogPath);
      var destination = "Pyrovision tester report";
      var executionVersion = _bundleVersion.ToString(3);
      SaveReportFile(outputPath, writer => {
        writer.WriteLine(BuildSupportSummary(destination, executionVersion, warningDetail, installResult, candidateLogs.Count, "Pyrovision install warning report", "Warning detail:"));
        writer.WriteLine();

        if (candidateLogs.Count == 0) {
          writer.WriteLine("No installer logs were found.");
          return;
        }

        foreach (var file in candidateLogs) {
          WriteReportLog(writer, file);
        }
      });
    }

    // The report gets the chosen name only when it is whole: a failed save keeps an older report and
    // leaves no part of the new one.
    private static void SaveReportFile(string outputPath, Action<StreamWriter> write) {
      var partPath = outputPath + "." + Guid.NewGuid().ToString("N") + ".part";
      FileStream part = null;
      try {
        part = new FileStream(partPath, FileMode.CreateNew, FileAccess.Write, FileShare.None);
      } catch (UnauthorizedAccessException) {
      } catch (PathTooLongException) {
      }
      if (part == null) {
        // The folder takes no second file, or its name gets too long: written in place
        using (var writer = new StreamWriter(outputPath, false)) {
          write(writer);
        }
        return;
      }
      try {
        using (var writer = new StreamWriter(part)) {
          write(writer);
        }
        // Not File.Replace: when that fails, the older report can already be gone
        if (!MoveFileEx(partPath, outputPath, MoveFileReplaceExisting)) {
          throw new Win32Exception(Marshal.GetLastWin32Error());
        }
      } catch {
        try {
          File.Delete(partPath);
        } catch {
        }
        throw;
      }
    }

    private const int MoveFileReplaceExisting = 1;

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool MoveFileEx(string existingFile, string newFile, int flags);

    // A log that can't be read is noted in its place. A write that fails throws: the report isn't saved.
    private static void WriteReportLog(StreamWriter writer, string file) {
      writer.WriteLine("===== BEGIN LOG: " + file + " =====");
      StreamReader reader = null;
      try {
        while (true) {
          string line;
          try {
            reader = reader ?? new StreamReader(new LogSnapshot(file));
            line = reader.ReadLine();
          } catch (Exception ex) {
            writer.WriteLine("[Could not read this log file: " + ex.Message + "]");
            break;
          }
          if (line == null) {
            break;
          }
          writer.WriteLine(line);
        }
      } finally {
        if (reader != null) {
          reader.Dispose();
        }
      }
      writer.WriteLine("===== END LOG: " + file + " =====");
      writer.WriteLine();
    }

    // A log as long as it was when opened, so one that still grows can't keep the save going. Its
    // writer, such as the running engine, keeps it open.
    private sealed class LogSnapshot : FileStream {
      private readonly long _end;

      public LogSnapshot(string path) : base(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete) {
        _end = Length;
      }

      public override int Read(byte[] array, int offset, int count) {
        return base.Read(array, offset, (int)Math.Min(count, Math.Max(0, _end - Position)));
      }
    }

    private static List<string> CollectSupportLogFiles(string preferredLogPath) {
      var collected = new List<string>();
      var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

      TryAddLogFile(collected, seen, preferredLogPath);

      var tempPath = Path.GetTempPath();
      TryAddRecentLogs(collected, seen, tempPath, "vibeshine_install_*.log", 8);
      TryAddRecentLogs(collected, seen, tempPath, "vibeshine_preinstall_remove_*.log", 8);
      TryAddRecentLogs(collected, seen, tempPath, "vibeshine_uninstall_*.log", 4);

      // Pyrovision: the engine's own logs (default folder), never another host's.
      var engineLogs = Path.Combine(InstallerRunner.DefaultInstallDirectory, "config", "logs");
      TryAddRecentLogs(collected, seen, engineLogs, "*.log", 8);

      return collected;
    }

    private static void TryAddRecentLogs(List<string> collected, HashSet<string> seen, string directory, string pattern, int limit) {
      if (string.IsNullOrWhiteSpace(directory) || !Directory.Exists(directory)) {
        return;
      }

      IEnumerable<string> files;
      try {
        files = Directory
          .GetFiles(directory, pattern, SearchOption.TopDirectoryOnly)
          .OrderByDescending(path => {
            try {
              return File.GetLastWriteTimeUtc(path);
            } catch {
              return DateTime.MinValue;
            }
          })
          .Take(limit);
      } catch {
        return;
      }

      foreach (var file in files) {
        TryAddLogFile(collected, seen, file);
      }
    }

    private static void TryAddLogFile(List<string> collected, HashSet<string> seen, string path) {
      if (string.IsNullOrWhiteSpace(path)) {
        return;
      }

      string fullPath;
      try {
        fullPath = Path.GetFullPath(path);
      } catch {
        return;
      }

      if (!File.Exists(fullPath) || seen.Contains(fullPath)) {
        return;
      }

      seen.Add(fullPath);
      collected.Add(fullPath);
    }

    private static string BuildSupportSummary(
      string destination,
      string installerVersion,
      string detail,
      InstallerResult result,
      int collectedLogCount,
      string reportTitle,
      string detailLabel) {
      var lines = new List<string> {
        string.IsNullOrWhiteSpace(reportTitle) ? "Pyrovision install support report" : reportTitle,
        "Generated (UTC): " + DateTime.UtcNow.ToString("yyyy-MM-dd HH:mm:ss"),
        "Destination: " + destination,
        "Installer version: " + installerVersion,
        "Exit code: " + (result == null ? "unknown" : result.ExitCode.ToString()),
        "Operation: " + (result == null ? "install" : result.Operation.ToString()),
        "Collected logs: " + collectedLogCount,
        string.Empty,
        string.IsNullOrWhiteSpace(detailLabel) ? "Detail:" : detailLabel,
        detail ?? "Unknown error",
        string.Empty,
        "Next step:",
        "Attach this file to a Pyrovision tester report: " + SupportReportUrl
      };
      return string.Join(Environment.NewLine, lines);
    }

    // Pyrovision: support reports go to the testers' report form (host/app core/src/report.rs),
    // not to upstream's issue tracker or Discord.
    private const string SupportReportUrl = "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new";

    // SourceOfferUrl with the release's tag, or the list of releases when this build has none
    // (the token is spelled in two parts here so the release step's replacement touches only
    // SourceOfferUrl).
    private static string SourceOfferLink() {
      const string token = "@PYROVISION_" + "RELEASE_TAG@";
      return SourceOfferUrl.Contains(token)
        ? SourceOfferUrl.Substring(0, SourceOfferUrl.IndexOf("/tag/", StringComparison.Ordinal))
        : SourceOfferUrl;
    }

    private static void OpenExternalUrl(string url) {
      if (string.IsNullOrWhiteSpace(url)) {
        return;
      }

      try {
        Process.Start(new ProcessStartInfo {
          FileName = url,
          UseShellExecute = true
        });
      } catch {
      }
    }
  }

  internal enum InstallerOperation {
    Install,
    Uninstall
  }

  // Pyrovision (owner decision 2026-11-08): what an uninstall removes. Nothing stays on the PC
  // without the user seeing and choosing it: one choice per thing Pyrovision put there that
  // could stay, each an MSI property, "1" = remove (patch_custom_actions.wxs). The defaults are
  // the MSI's own, so the uninstaller's screen, its /quiet and a bare msiexec /x agree: pairings
  // and settings kept, everything else of ours removed. The firewall rules always go; a driver
  // another program installed, and the shared USB/IP driver, always stay.
  internal sealed class UninstallChoices {
    internal const string DisplayDriverProperty = "REMOVEVIRTUALDISPLAYDRIVER";
    internal const string GamepadDriverProperty = "REMOVEVIRTUALGAMEPADDRIVER";
    internal const string SettingsProperty = "FACTORYRESET";
    internal const string LogsProperty = "REMOVELOGS";
    internal const string StartAtLoginProperty = "REMOVESTARTATLOGIN";
    internal const string AppDataProperty = "REMOVEAPPDATA";

    public bool RemoveDisplayDriver { get; set; }
    public bool RemoveGamepadDriver { get; set; }
    public bool RemoveSettings { get; set; }
    public bool RemoveLogs { get; set; }
    public bool RemoveStartAtLogin { get; set; }
    public bool RemoveAppData { get; set; }

    // The MSI's defaults (patch_custom_actions.wxs).
    public static UninstallChoices Defaults() {
      return new UninstallChoices {
        RemoveDisplayDriver = true,
        RemoveGamepadDriver = true,
        RemoveSettings = false,
        RemoveLogs = true,
        RemoveStartAtLogin = true,
        RemoveAppData = true
      };
    }

    // An older caller's three flags; the newer choices keep (their callers replace a product).
    public static UninstallChoices FromFlags(bool removeSettings, bool removeDisplayDriver, bool removeGamepadDriver) {
      return new UninstallChoices {
        RemoveDisplayDriver = removeDisplayDriver,
        RemoveGamepadDriver = removeGamepadDriver,
        RemoveSettings = removeSettings
      };
    }

    // NAME=1 or NAME=0 among the arguments (msiexec's syntax), over the defaults. The last one
    // wins and, as in the MSI's conditions (NAME = "1"), only "1" removes.
    public static UninstallChoices FromProperties(IEnumerable<string> arguments) {
      var choices = Defaults();
      foreach (var argument in arguments ?? new string[0]) {
        var split = (argument ?? string.Empty).IndexOf('=');
        if (split <= 0) {
          continue;
        }
        var name = argument.Substring(0, split).Trim().ToUpperInvariant();
        var on = argument.Substring(split + 1).Trim().Trim('"') == "1";
        switch (name) {
          case DisplayDriverProperty: choices.RemoveDisplayDriver = on; break;
          case GamepadDriverProperty: choices.RemoveGamepadDriver = on; break;
          case SettingsProperty: choices.RemoveSettings = on; break;
          case LogsProperty: choices.RemoveLogs = on; break;
          case StartAtLoginProperty: choices.RemoveStartAtLogin = on; break;
          case AppDataProperty: choices.RemoveAppData = on; break;
        }
      }
      return choices;
    }

    // Every choice, always all six, for msiexec /x (and the elevated copy of this EXE).
    public List<string> ToMsiProperties() {
      return new List<string> {
        SettingsProperty + "=" + (RemoveSettings ? "1" : "0"),
        DisplayDriverProperty + "=" + (RemoveDisplayDriver ? "1" : "0"),
        GamepadDriverProperty + "=" + (RemoveGamepadDriver ? "1" : "0"),
        LogsProperty + "=" + (RemoveLogs ? "1" : "0"),
        StartAtLoginProperty + "=" + (RemoveStartAtLogin ? "1" : "0"),
        AppDataProperty + "=" + (RemoveAppData ? "1" : "0")
      };
    }

    // The uninstall part of --help, for the setup and the uninstaller alike.
    public static void WriteHelp(string command) {
      Console.WriteLine("What an uninstall removes: 1 = remove, 0 = keep. The defaults below are the same in the");
      Console.WriteLine("uninstall screen, " + command + " /quiet and msiexec /x; any of them can be changed:");
      Console.WriteLine("  " + DisplayDriverProperty + "=1  The display driver and its certificate, when Pyrovision installed them");
      Console.WriteLine("  " + GamepadDriverProperty + "=1  The gamepad driver, when Pyrovision installed it");
      Console.WriteLine("  " + SettingsProperty + "=0                Pairings and settings (kept: a reinstall connects without pairing again)");
      Console.WriteLine("  " + LogsProperty + "=1                  Logs, crash reports and the installer cache");
      Console.WriteLine("  " + StartAtLoginProperty + "=1          Start at login");
      Console.WriteLine("  " + AppDataProperty + "=1               The app's data: session history, display snapshots, web data");
      Console.WriteLine("  Always removed: the firewall rules. Never removed: a driver another program installed,");
      Console.WriteLine("  the USB/IP driver (shared). The uninstall ends with a \"Kept:\" line for each thing left, and why.");
    }
  }

  // Something of Pyrovision's still on the PC after an uninstall, and why.
  internal sealed class LeftoverItem {
    public string What { get; set; }
    public string Why { get; set; }

    public string ToLine() {
      return "Kept: " + What + " (" + Why + ")";
    }
  }

  // Pyrovision: a refusal the user can act on (a folder in the way, VM 0021 D7/H2): its message
  // is shown on the error page as it is, and logged with /qn, not only in the report.
  internal sealed class SetupRefusedException : InvalidOperationException {
    public SetupRefusedException(string message) : base(message) { }
  }

  internal sealed class InstallerResult {
    public InstallerOperation Operation { get; set; }
    public int ExitCode { get; set; }
    public string Message { get; set; }
    public string UserDetail { get; set; }
    // A SetupRefusedException's message: what is in the way and what to do (the error page's line)
    public string Refusal { get; set; }
    public string LogPath { get; set; }
    public List<string> ComponentFailures { get; set; }
    public string ProductCode { get; set; }
    public string ProductDisplayName { get; set; }
    public InstallerRunner.InstalledProductKind ProductKind { get; set; }
    public bool InstallDeferredForRestart { get; set; }
    // Uninstall: what stayed, and why (InstallerRunner.FindUninstallLeftovers).
    public List<LeftoverItem> Leftovers { get; set; }
    public bool Succeeded {
      get { return !InstallDeferredForRestart && (ExitCode == 0 || ExitCode == 3010); }
    }
    public bool PartiallySucceeded {
      get { return Succeeded && ComponentFailures != null && ComponentFailures.Count > 0; }
    }
  }

  internal sealed class InternalInstallResultSnapshot {
    public int ExitCode { get; set; }
    public string Message { get; set; }
    public string UserDetail { get; set; }
    public string Refusal { get; set; }
    public string LogPath { get; set; }
    public List<string> ComponentFailures { get; set; }
    public bool InstallDeferredForRestart { get; set; }
    public List<LeftoverItem> Leftovers { get; set; }
  }

  internal sealed class InstallerArguments {
    private static readonly string[] HelpTokens = { "/?", "/h", "-h", "--help" };
    private static readonly string[] UiTokens = { "--ui" };
    private static readonly string[] NoUiTokens = { "--no-ui" };
    private static readonly string[] UninstallUiTokens = { "--uninstall-ui", "--uninstall", "/uninstall" };
    private static readonly string[] QuietTokens = { "/quiet", "/qn", "/qb", "/passive" };
    private const string InternalElevatedInstallToken = "--internal-elevated-install";
    private const string InternalElevatedUninstallToken = "--internal-elevated-uninstall";
    private const string InternalInstallPathToken = "--internal-install-path";
    private const string InternalInstallVirtualDisplayDriverToken = "--internal-install-virtual-display-driver";
    private const string InternalInstallVirtualGamepadDriverToken = "--internal-install-virtual-gamepad-driver";
    private const string InternalInstallUsbIpTransportToken = "--internal-install-usbip-transport";
    private const string InternalInstallSaveLogsToken = "--internal-install-save-logs";
    private const string InternalInstallResultPathToken = "--internal-install-result-path";
    // Pyrovision: the uninstall's choices as NAME=0/1 list (UninstallChoices), and the account
    // that asked (whose data the done screen calls "yours").
    private const string InternalUninstallChoicesToken = "--internal-uninstall-choices";
    private const string InternalUninstallUserSidToken = "--internal-uninstall-user-sid";
    private const string InternalUninstallResultPathToken = "--internal-uninstall-result-path";

    public bool ShowUi { get; set; }
    public bool UninstallUiRequested { get; set; }
    public bool InternalElevatedInstall { get; set; }
    public bool InternalElevatedUninstall { get; set; }
    public string InternalInstallPath { get; set; }
    public bool InternalInstallVirtualDisplay { get; set; }
    public bool InternalInstallVirtualGamepad { get; set; }
    public bool InternalInstallUsbIpTransport { get; set; }
    // Pyrovision (0271): off, the setup installs no driver
    private bool _installDisplayDriversRequested = false;
    public bool InstallDisplayDriversRequested { get { return _installDisplayDriversRequested; } set { _installDisplayDriversRequested = value; } }
    public bool AllowLocalGamepadCertificateTrust { get; set; }
    public string ConsentCertificateThumbprint { get; set; }
    public bool InternalInstallSaveLogs { get; set; }
    public string InternalInstallResultPath { get; set; }
    public UninstallChoices InternalUninstallChoices { get; set; }
    public string InternalUninstallUserSid { get; set; }
    public string InternalUninstallResultPath { get; set; }
    public string MsiPathOverride { get; set; }
    public List<string> ForwardedArguments { get; private set; }

    public bool InstallUsbIpTransportRequested {
      get {
        return string.Equals(ForwardedArguments.LastOrDefault(arg =>
          arg.StartsWith("INSTALL_USBIP_TRANSPORT=", StringComparison.OrdinalIgnoreCase)),
          "INSTALL_USBIP_TRANSPORT=1", StringComparison.OrdinalIgnoreCase);
      }
    }

    public InstallerArguments() {
      InternalInstallVirtualDisplay = true;
      InternalUninstallChoices = UninstallChoices.Defaults();
      ForwardedArguments = new List<string>();
    }

    public static bool IsHelpRequested(string[] args) {
      return args.Any(arg => HelpTokens.Contains(arg, StringComparer.OrdinalIgnoreCase));
    }

    public static InstallerArguments Parse(string[] args) {
      var parsed = new InstallerArguments();
      var showUiFlag = false;
      var noUiFlag = false;

      for (var index = 0; index < args.Length; index++) {
        var arg = args[index];
        if (UiTokens.Contains(arg, StringComparer.OrdinalIgnoreCase)) {
          showUiFlag = true;
          continue;
        }
        if (NoUiTokens.Contains(arg, StringComparer.OrdinalIgnoreCase)) {
          noUiFlag = true;
          continue;
        }
        if (UninstallUiTokens.Contains(arg, StringComparer.OrdinalIgnoreCase)) {
          parsed.UninstallUiRequested = true;
          continue;
        }
        if (string.Equals(arg, InternalElevatedInstallToken, StringComparison.OrdinalIgnoreCase)) {
          parsed.InternalElevatedInstall = true;
          continue;
        }
        if (string.Equals(arg, InternalElevatedUninstallToken, StringComparison.OrdinalIgnoreCase)) {
          parsed.InternalElevatedUninstall = true;
          continue;
        }
        if (string.Equals(arg, InternalInstallPathToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallPath = args[++index];
          continue;
        }
        if (string.Equals(arg, InternalInstallVirtualDisplayDriverToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallVirtualDisplay = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, InternalInstallVirtualGamepadDriverToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallVirtualGamepad = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, InternalInstallUsbIpTransportToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallUsbIpTransport = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, "--internal-gamepad-certificate-trust", StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.AllowLocalGamepadCertificateTrust = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, "--internal-install-display-drivers", StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InstallDisplayDriversRequested = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, "--internal-gamepad-consent-thumbprint", StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.ConsentCertificateThumbprint = args[++index];
          continue;
        }
        if (string.Equals(arg, InternalInstallSaveLogsToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallSaveLogs = ParseBooleanToken(args[++index]);
          continue;
        }
        if (string.Equals(arg, InternalInstallResultPathToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalInstallResultPath = args[++index];
          continue;
        }
        if (string.Equals(arg, InternalUninstallChoicesToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalUninstallChoices = UninstallChoices.FromProperties(args[++index].Split(','));
          continue;
        }
        if (string.Equals(arg, InternalUninstallUserSidToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalUninstallUserSid = args[++index];
          continue;
        }
        if (string.Equals(arg, InternalUninstallResultPathToken, StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.InternalUninstallResultPath = args[++index];
          continue;
        }
        if (string.Equals(arg, "--msi", StringComparison.OrdinalIgnoreCase) && index + 1 < args.Length) {
          parsed.MsiPathOverride = args[++index];
          continue;
        }
        parsed.ForwardedArguments.Add(arg);
      }

      if (showUiFlag) {
        parsed.ShowUi = true;
      } else if (noUiFlag) {
        parsed.ShowUi = false;
      } else {
        parsed.ShowUi = parsed.ForwardedArguments.Count == 0;
      }

      return parsed;
    }

    private static bool ParseBooleanToken(string value) {
      return value == "1"
        || value.Equals("true", StringComparison.OrdinalIgnoreCase)
        || value.Equals("yes", StringComparison.OrdinalIgnoreCase);
    }

    public static void WriteHelp() {
#if UNINSTALL_ONLY
      Console.WriteLine("Pyrovision Uninstaller");
      Console.WriteLine("  Self-contained graphical uninstaller for Pyrovision.");
      Console.WriteLine();
      Console.WriteLine("Usage:");
      Console.WriteLine("  uninstall.exe                          Launch graphical uninstall UI");
      Console.WriteLine("  uninstall.exe /quiet [PROPERTY=0|1 ...]  Uninstall without the UI");
      Console.WriteLine("  uninstall.exe --ui [PROPERTY=0|1 ...]    The UI with these choices preset");
      Console.WriteLine();
      Console.WriteLine("Quiet switches: /quiet, /qn, /qb, /passive");
      Console.WriteLine();
      UninstallChoices.WriteHelp("uninstall.exe");
      Console.WriteLine();
      Console.WriteLine("Examples:");
      Console.WriteLine("  uninstall.exe");
      Console.WriteLine("  uninstall.exe /quiet");
      Console.WriteLine("  uninstall.exe /quiet FACTORYRESET=1");
      Console.WriteLine("  uninstall.exe /quiet REMOVEVIRTUALGAMEPADDRIVER=0 REMOVELOGS=0");
#else
      Console.WriteLine("Pyrovision Setup");
      Console.WriteLine("  Shows this PC's screen on your other devices.");
      Console.WriteLine();
      Console.WriteLine("Usage:");
      Console.WriteLine("  PyrovisionSetup.exe                Launch graphical installer UI");
      Console.WriteLine("  PyrovisionSetup.exe [MSI options]  Pass options to msiexec");
      Console.WriteLine();
      Console.WriteLine("Wrapper options:");
      Console.WriteLine("  --msi <path>    Use a specific MSI payload instead of the embedded one");
      Console.WriteLine("  --ui            Force graphical mode (default when no arguments given)");
      Console.WriteLine("  --no-ui         Force command-line passthrough mode");
      Console.WriteLine("  --uninstall-ui  Open graphical UI in uninstall mode");
      Console.WriteLine("  /uninstall      Open graphical UI in uninstall mode (used by ARP)");
      Console.WriteLine("  /?, /h, --help  Show this help message");
      Console.WriteLine();
      Console.WriteLine("Supported MSI properties:");
      Console.WriteLine("  Pyrovision always installs in %ProgramFiles%\\Pyrovision (INSTALL_ROOT is refused)");
      Console.WriteLine("  The setup installs no driver and ignores the driver properties of earlier versions");
      Console.WriteLine("  STARTATLOGIN=1  Start Pyrovision when this account signs in (a quiet install started unelevated;");
      Console.WriteLine("                  the window asks on its done page)");
      Console.WriteLine();
      UninstallChoices.WriteHelp("PyrovisionSetup.exe /uninstall");
      Console.WriteLine();
      Console.WriteLine("Examples:");
      Console.WriteLine("  PyrovisionSetup.exe /qn");
      Console.WriteLine("  PyrovisionSetup.exe /qn");
      Console.WriteLine("  PyrovisionSetup.exe /x {PRODUCT-CODE} /qn");
      Console.WriteLine("  PyrovisionSetup.exe /qn STARTATLOGIN=1");
      Console.WriteLine("  PyrovisionSetup.exe /uninstall");
      Console.WriteLine("  PyrovisionSetup.exe /uninstall /quiet");
      Console.WriteLine("  PyrovisionSetup.exe --msi C:\\temp\\Pyrovision.msi /passive");
#endif
    }

    public bool IsCliQuietMode() {
      return ForwardedArguments.Any(arg => QuietTokens.Contains(arg, StringComparer.OrdinalIgnoreCase));
    }
  }

  internal static class InstallerRunner {
    private const int MsiExecTimeoutMilliseconds = 30 * 60 * 1000;
    private const int MsiExecTimeoutExitCode = 258;
    private static readonly string[] OperationTokens = {
      "/i",
      "/package",
      "/a",
      "/x",
      "/uninstall",
      "/f",
      "/update"
    };
    private static readonly string[] UninstallRegistryRoots = {
      @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
      @"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
    };
    private static readonly RegistryKey[] UninstallRegistryHives = {
      Registry.LocalMachine,
      Registry.CurrentUser
    };
    private static readonly InstalledProductKind[] MsiRegistrationRecoveryKinds = {
      InstalledProductKind.Vibeshine,
      InstalledProductKind.Vibepollo
    };
    private static readonly string[] MsiCacheFailureLogMarkers = {
      "This installation source for this product is not available",
      "The installation source for this product is not available",
      "No valid source could be found for product",
      "Error 1706",
      "failed to resolve source",
      "cached MSI",
      "cached package",
      "source is absent",
      "The configuration data for this product is corrupt",
      "MainEngineThread is returning 1612",
      "MainEngineThread is returning 1610"
    };
    private const string MsiFirewallExceptionUninstallFailureLogMarker =
      "CustomAction WixExecFirewallExceptionsUninstall returned actual error code 1603";
    // Pyrovision: only our own service. A user's ApolloService/SunshineService is not ours.
    private static readonly string[] RelatedServiceNames = {
      "PyrovisionEngine"
    };
    // Pyrovision: since 0.2.0 pyrovision-engine and pyrovision-service, and the app (pyrovision);
    // sunshine and sunshinesvc for an older install of ours (only ever under our own folder).
    private static readonly string[] RelatedProcessNames = {
      "pyrovision-engine",
      "pyrovision-service",
      "pyrovision",
      "sunshine",
      "sunshinesvc",
      "sunshine_wgc_capture",
      "sunshine_display_helper",
      "vibepollo_dualsense_haptics"
    };

    internal sealed class InstalledProductInfo {
      public string ProductCode { get; set; }
      public string DisplayName { get; set; }
      public Version Version { get; set; }
      public InstalledProductKind Kind { get; set; }
      public bool IsWindowsInstaller { get; set; }
      public bool IsPerUser { get; set; }
      public string InstallLocation { get; set; }
      public string UninstallString { get; set; }
      public string QuietUninstallString { get; set; }
      public string RegistryPath { get; set; }
    }

    internal sealed class PayloadMsiInfo {
      public string ProductCode { get; set; }
      public string UpgradeCode { get; set; }
      public string VersionText { get; set; }
      public Version Version { get; set; }
      public bool SupportsTransactionalReplacement { get; set; }
      public bool HasBundledVirtualGamepadDriver { get; set; }
      public bool HasBundledUsbIpTransport { get; set; }
      public bool HasLocalGamepadCertificate { get; set; }
      public string LocalGamepadCertificateThumbprint { get; set; }
      public string LocalGamepadCertificateSubject { get; set; }
      public string LocalGamepadDriverVersion { get; set; }
      // Pyrovision: the product's version (PYROVISION_PRODUCT_VERSION), for the pages
      public string ProductVersionText { get; set; }
    }

    // Copy of the currently installed Vibeshine MSI (from the Windows
    // Installer package cache), taken before a legacy uninstall-then-install
    // workaround removes the product, so a failed install phase can restore
    // the previous version instead of leaving nothing installed.
    internal sealed class StashedVibeshinePayload {
      public string MsiPath { get; set; }
      public string ProductCode { get; set; }
      public string InstallLocation { get; set; }
      public string RecoveryDirectory { get; set; }
    }

    private sealed class MsiRegistrationCleanupResult {
      public int TargetCount { get; set; }
      public int RemovedItems { get; set; }
      public List<string> Errors { get; private set; }

      public MsiRegistrationCleanupResult() {
        Errors = new List<string>();
      }

      public bool Succeeded {
        get { return TargetCount > 0 && RemovedItems > 0 && Errors.Count == 0; }
      }
    }

    internal enum InstalledProductKind {
      Unknown,
      Vibeshine,
      Vibepollo,
      Apollo,
      Sunshine
    }

    // Pyrovision: C:\Program Files\Pyrovision\Engine, the MSI's own default
    // (CPACK_PACKAGE_INSTALL_DIRECTORY); never a user's Apollo folder. The setup EXE
    // passes this to the MSI as INSTALL_ROOT, so it decides where a fresh install goes.
    public static string DefaultInstallDirectory {
      get {
        return Path.Combine(
          Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
          "Pyrovision");
      }
    }

    // Where the engine writes its API's key and port at each start (patch 0059). A service whose
    // config is elsewhere has its file there, and gets no note.
    internal static string EngineControlFile {
      get { return Path.Combine(DefaultInstallDirectory, "config", "pyrovision-control.json"); }
    }

    // The device the engine streams to, or null: no engine, no stream, or no answer in time. Blocks
    // for up to twice timeoutMs, so never call it on the UI thread.
    internal static string RunningStreamName(string controlFile, int timeoutMs) {
      try {
        var control = ReadJson<EngineControl>(File.ReadAllText(controlFile));
        if (string.IsNullOrEmpty(control.Key) || control.Port < 1 || control.Port > 65535) {
          return null;
        }
        // The Framework's default for this EXE leaves TLS 1.2 out, and the engine takes nothing older
        System.Net.ServicePointManager.SecurityProtocol |= System.Net.SecurityProtocolType.Tls12;
        var request = (System.Net.HttpWebRequest)System.Net.WebRequest.Create("https://127.0.0.1:" + control.Port + "/api/session");
        // The engine's certificate is self-signed. This request only, never ServicePointManager's
        // callback: that one would also cover the WebView2 download.
        request.ServerCertificateValidationCallback = (sender, certificate, chain, errors) => true;
        request.Headers["Authorization"] = "Bearer " + control.Key;
        request.Proxy = null;
        request.AllowAutoRedirect = false;
        request.KeepAlive = false;
        request.Timeout = timeoutMs;
        request.ReadWriteTimeout = timeoutMs;
        var watch = Stopwatch.StartNew();
        using (var response = request.GetResponse())
        using (var stream = response.GetResponseStream())
        using (var reader = new StreamReader(stream, Encoding.UTF8)) {
          var json = new StringBuilder();
          var buffer = new char[8192];
          for (var read = reader.Read(buffer, 0, buffer.Length); read > 0; read = reader.Read(buffer, 0, buffer.Length)) {
            json.Append(buffer, 0, read);
            if (json.Length > 1024 * 1024 || watch.ElapsedMilliseconds > timeoutMs) {
              return null;
            }
          }
          return StreamNameFromSession(json.ToString());
        }
      } catch {
        return null;
      }
    }

    // The first session that streams and has a name, by the app's own rule (EngineSession::streaming).
    internal static string StreamNameFromSession(string json) {
      var reply = ReadJson<EngineSessionReply>(json);
      foreach (var session in reply.Sessions ?? new List<EngineSessionEntry>()) {
        if (session.State != "stopped" && session.State != "stopping" && !string.IsNullOrWhiteSpace(session.ClientName)) {
          return session.ClientName;
        }
      }
      return null;
    }

    private static T ReadJson<T>(string json) {
      using (var stream = new MemoryStream(Encoding.UTF8.GetBytes(json))) {
        return (T)new System.Runtime.Serialization.Json.DataContractJsonSerializer(typeof(T)).ReadObject(stream);
      }
    }

    [System.Runtime.Serialization.DataContract]
    private sealed class EngineControl {
      [System.Runtime.Serialization.DataMember(Name = "key")]
      public string Key { get; set; }
      [System.Runtime.Serialization.DataMember(Name = "port")]
      public int Port { get; set; }
    }

    [System.Runtime.Serialization.DataContract]
    private sealed class EngineSessionReply {
      [System.Runtime.Serialization.DataMember(Name = "sessions")]
      public List<EngineSessionEntry> Sessions { get; set; }
    }

    [System.Runtime.Serialization.DataContract]
    private sealed class EngineSessionEntry {
      [System.Runtime.Serialization.DataMember(Name = "client_name")]
      public string ClientName { get; set; }
      [System.Runtime.Serialization.DataMember(Name = "state")]
      public string State { get; set; }
    }

    // Pyrovision: the engine's default folder before 0.2.0 (Program Files\Pyrovision\Engine).
    internal static bool IsLegacyDefaultInstallDirectory(string path) {
      if (string.IsNullOrWhiteSpace(path)) {
        return false;
      }
      var legacy = Path.Combine(DefaultInstallDirectory, "Engine");
      return string.Equals(
        path.Trim().Trim('"').TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
        legacy,
        StringComparison.OrdinalIgnoreCase);
    }

    // Pyrovision: a user's own Sunshine-family host (Sunshine, Apollo, Vibepollo,
    // Vibeshine) is never uninstalled, stopped or replaced by this installer. While one
    // is installed, installing is refused up front, with the names the MSI's
    // RemoveConflictingProducts blocks on (remove_conflicting_products.vbs).
    internal static bool IsOtherStreamHostName(string displayName) {
      if (string.IsNullOrWhiteSpace(displayName)) {
        return false;
      }
      var name = displayName.Trim();
      return string.Equals(name, "Sunshine", StringComparison.OrdinalIgnoreCase)
        || string.Equals(name, "Apollo", StringComparison.OrdinalIgnoreCase)
        || string.Equals(name, "Vibepollo", StringComparison.OrdinalIgnoreCase)
        || name.StartsWith("Vibeshine", StringComparison.OrdinalIgnoreCase);
    }

    // Pyrovision: the MSI's driver ownership records (scripts\driver-ownership.ps1).
    internal const string DriverOwnershipKeyPath = @"SOFTWARE\Pyrovision\Engine\Installer\Drivers";

    // Written by every install that tracks driver ownership (r20+, custom_actions.wxs).
    internal const string DriverSelectionsKeyPath = @"SOFTWARE\Pyrovision\Engine\Installer\DriverSelections";

    // Pyrovision: this setup removes our earlier install before the MSI runs, so the MSI can't
    // find it by our UpgradeCode. When that install predates the ownership records (r18-19), a
    // registry note (never a command-line property, which anyone could pass) tells the MSI's
    // DecideDriverClaim that the drivers present came with it. Only when our product is really
    // installed (by UpgradeCode), doesn't track ownership itself (no OwnershipTracking value) and
    // no record was ever written. Cleared again unless the install succeeds.
    internal static void TryNoteDriverClaimForUpgrade() {
      try {
        if (GetOwnProductCodes().Count == 0 || !IsProcessElevated()) {
          return;
        }
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64)) {
          using (var selections = baseKey.OpenSubKey(DriverSelectionsKeyPath, false)) {
            if (selections != null && string.Equals(Convert.ToString(selections.GetValue("OwnershipTracking")), "1", StringComparison.Ordinal)) {
              return;
            }
          }
          using (var key = baseKey.CreateSubKey(DriverOwnershipKeyPath)) {
            if (key == null || string.Equals(Convert.ToString(key.GetValue("Recorded")), "1", StringComparison.Ordinal)) {
              return;
            }
            key.SetValue("ClaimPresent", "1", RegistryValueKind.String);
          }
        }
      } catch {
      }
    }

    // Pyrovision: an install that failed, was cancelled or deferred leaves no claim note behind.
    internal static void TryClearDriverClaimNote() {
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var key = baseKey.OpenSubKey(DriverOwnershipKeyPath, true)) {
          if (key != null) {
            key.DeleteValue("ClaimPresent", false);
          }
        }
      } catch {
      }
    }

    internal static InstallerResult ClearDriverClaimNoteUnlessSucceeded(InstallerResult result) {
      if (result == null || !result.Succeeded) {
        TryClearDriverClaimNote();
      }
      return result;
    }

    // Pyrovision's UpgradeCode (cmake/packaging/windows_wix.cmake). Products registered under it
    // are ours whatever their display name says, and never count as another host.
    internal const string OwnUpgradeCode = "{63BECEBA-33F1-49CD-A405-9B4FFEFE766F}";
    // Our custom Apps & Features entry (custom_actions.wxs, ArpCustomUninstallEntry).
    // Pyrovision: the one install's Apps entry since 0.2.0; the engine's before.
    internal const string OwnArpKeyName = "Pyrovision";
    internal const string LegacyOwnArpKeyName = "PyrovisionEngine";

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiEnumRelatedProducts(string upgradeCode, uint reserved, uint productIndex, StringBuilder productCode);

    internal static HashSet<string> GetOwnProductCodes() {
      var codes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
      try {
        for (uint index = 0; index < 64; index++) {
          var buffer = new StringBuilder(39);
          if (MsiEnumRelatedProducts(OwnUpgradeCode, 0, index, buffer) != 0) {
            break;
          }
          codes.Add(buffer.ToString());
        }
      } catch {
      }
      return codes;
    }

    // Whether an Apps & Features entry is ours: our custom entry or a product of our UpgradeCode.
    internal static bool IsOwnRegistration(string subKeyName, ICollection<string> ownProductCodes) {
      if (string.IsNullOrWhiteSpace(subKeyName)) {
        return false;
      }
      return string.Equals(subKeyName, OwnArpKeyName, StringComparison.OrdinalIgnoreCase)
        || string.Equals(subKeyName, LegacyOwnArpKeyName, StringComparison.OrdinalIgnoreCase)
        || (ownProductCodes != null && ownProductCodes.Contains(subKeyName));
    }

    internal static string FindOtherInstalledStreamHost() {
      var ownProductCodes = GetOwnProductCodes();
      foreach (var hive in new[] { RegistryHive.LocalMachine, RegistryHive.CurrentUser }) {
        foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 }) {
          try {
            using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (var uninstallRoot = baseKey.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", false)) {
              if (uninstallRoot == null) {
                continue;
              }
              foreach (var subKeyName in uninstallRoot.GetSubKeyNames()) {
                if (IsOwnRegistration(subKeyName, ownProductCodes)) {
                  continue;
                }
                using (var productKey = uninstallRoot.OpenSubKey(subKeyName, false)) {
                  if (productKey == null) {
                    continue;
                  }
                  var displayName = Convert.ToString(productKey.GetValue("DisplayName")) ?? string.Empty;
                  if (IsOtherStreamHostName(displayName)) {
                    return displayName.Trim();
                  }
                }
              }
            }
          } catch {
          }
        }
      }
      return null;
    }

    // Windows' Installed apps page, where the user uninstalls the other host.
    internal const string InstalledAppsSettingsUri = "ms-settings:appsfeatures";

    // The same text as the MSI's launch condition (patch_custom_actions.wxs, PvOtherStreamHost).
    internal static string BuildOtherStreamHostMessage(string otherHost) {
      return otherHost + " is installed. Pyrovision can't run beside it: they use the same ports and drivers. "
        + "Uninstall it in Settings > Apps > Installed apps, then run this installer again.";
    }

    internal static InstallerResult BuildOtherStreamHostInstalledResult(string otherHost) {
      return new InstallerResult {
        Operation = InstallerOperation.Install,
        ExitCode = 1603,
        Message = BuildOtherStreamHostMessage(otherHost)
      };
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, int dwProcessId);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool QueryFullProcessImageName(IntPtr hProcess, int dwFlags, StringBuilder lpExeName, ref int lpdwSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private const uint ProcessQueryLimitedInformation = 0x1000;

    private static string TryGetProcessImagePath(Process process) {
      var handle = IntPtr.Zero;
      try {
        handle = OpenProcess(ProcessQueryLimitedInformation, false, process.Id);
        if (handle == IntPtr.Zero) {
          return null;
        }
        var size = 32768;
        var buffer = new StringBuilder(size);
        return QueryFullProcessImageName(handle, 0, buffer, ref size) ? buffer.ToString(0, size) : null;
      } catch {
        return null;
      } finally {
        if (handle != IntPtr.Zero) {
          CloseHandle(handle);
        }
      }
    }

    // Pyrovision: sunshine.exe, sunshinesvc.exe and the helper names are shared by every
    // Sunshine-family host, so a process is ours only when it runs from our install folder
    // (the default one or where an installed Pyrovision lives). Unknown path: not ours.
    private static bool IsOwnInstallProcess(Process process) {
      var imagePath = TryGetProcessImagePath(process);
      if (string.IsNullOrWhiteSpace(imagePath)) {
        return false;
      }
      var roots = new List<string> { DefaultInstallDirectory };
      try {
        foreach (var product in GetInstalledProductRegistrations(true)) {
          if (product.Kind == InstalledProductKind.Vibepollo && !string.IsNullOrWhiteSpace(product.InstallLocation)) {
            roots.Add(product.InstallLocation);
          }
        }
      } catch {
      }
      return roots.Any(root => PathIsUnderDirectory(imagePath, root));
    }

    public static bool IsSunshineVirtualDisplayDriverEnabledInConfiguration(string installDirectory) {
      foreach (var configPath in BuildSunshineConfigPathCandidates(installDirectory)) {
        bool enabled;
        if (TryReadSunshineVirtualDisplayDriverEnabled(configPath, out enabled)) {
          return enabled;
        }
      }

      return false;
    }

    public static bool IsSudoVdaSelectedInConfiguration(string installDirectory) {
      foreach (var configPath in BuildSunshineConfigPathCandidates(installDirectory)) {
        bool enabled;
        if (TryReadSunshineVirtualDisplayDriverEnabled(configPath, out enabled)) {
          return !enabled;
        }
      }

      return false;
    }

    private static bool TryReadSunshineVirtualDisplayDriverEnabledInConfiguration(string installDirectory, out bool enabled) {
      foreach (var configPath in BuildSunshineConfigPathCandidates(installDirectory)) {
        if (TryReadSunshineVirtualDisplayDriverEnabled(configPath, out enabled)) {
          return true;
        }
      }

      enabled = false;
      return false;
    }

    private static IEnumerable<string> BuildSunshineConfigPathCandidates(string installDirectory) {
      if (!string.IsNullOrWhiteSpace(installDirectory)) {
        yield return Path.Combine(installDirectory, "config", "sunshine.conf");
        yield return Path.Combine(installDirectory, "sunshine.conf");
      }

    }

    private static bool TryReadSunshineVirtualDisplayDriverEnabled(string configPath, out bool enabled) {
      enabled = false;
      if (string.IsNullOrWhiteSpace(configPath) || !File.Exists(configPath)) {
        return false;
      }

      try {
        foreach (var rawLine in File.ReadLines(configPath)) {
          var line = rawLine.Trim();
          if (line.Length == 0 || line.StartsWith("#", StringComparison.Ordinal) || line.StartsWith(";", StringComparison.Ordinal)) {
            continue;
          }

          var equalsIndex = line.IndexOf('=');
          if (equalsIndex <= 0) {
            continue;
          }

          var key = line.Substring(0, equalsIndex).Trim();
          if (!string.Equals(key, "dd_use_sunshine_virtual_display_driver", StringComparison.OrdinalIgnoreCase)) {
            continue;
          }

          var value = line.Substring(equalsIndex + 1).Trim().Trim('"');
          enabled = IsTruthyConfigValue(value);
          return true;
        }
      } catch {
        return false;
      }

      return false;
    }

    private static bool IsTruthyConfigValue(string value) {
      return string.Equals(value, "true", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "1", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "yes", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "on", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "enabled", StringComparison.OrdinalIgnoreCase);
    }

    public static InstalledProductInfo GetInstalledVibeshineProduct() {
      return GetInstalledProducts(false)
        .Where(product => product.Kind == InstalledProductKind.Vibeshine)
        .OrderByDescending(product => product.Version ?? new Version(0, 0, 0, 0))
        .FirstOrDefault();
    }

    public static InstalledProductInfo GetInstalledVibepolloProduct() {
      return GetInstalledProducts(false)
        .Where(product => product.Kind == InstalledProductKind.Vibepollo)
        .OrderByDescending(product => product.Version ?? new Version(0, 0, 0, 0))
        .FirstOrDefault();
    }

    // The separate Pyrovision Host of 0.1.x (its NSIS Apps entry, as pyrovision-app.ps1 reads it).
    internal const string SeparateHostAppsEntryKey = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Pyrovision Host";

    // An earlier Pyrovision of separate parts (VM 0021 #13): a product registered under our
    // UpgradeCode whatever its name (e21's engine MSI is "Pyrovision Engine", which
    // GetInstalledVibepolloProduct doesn't take), or the separate Pyrovision Host's Apps entry.
    // For the setup's pages only.
    internal static bool HasEarlierSeparatePyrovision() {
      if (GetOwnProductCodes().Count > 0) {
        return true;
      }
      foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 }) {
        try {
          using (var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view))
          using (var key = machine.OpenSubKey(SeparateHostAppsEntryKey)) {
            if (key != null) {
              return true;
            }
          }
        } catch {
        }
      }
      return false;
    }

    public static PayloadMsiInfo TryGetPayloadMsiInfo(InstallerArguments arguments) {
      try {
        var msiPath = ResolveMsiPath(arguments == null ? null : arguments.MsiPathOverride);
        return TryGetPayloadMsiInfo(msiPath);
      } catch {
        return null;
      }
    }

    private static PayloadMsiInfo TryGetPayloadMsiInfo(string msiPath) {
      if (string.IsNullOrWhiteSpace(msiPath) || !File.Exists(msiPath)) {
        return null;
      }

      IntPtr packageHandle;
      var openCode = MsiOpenPackageEx(msiPath, MsiOpenPackageIgnoreMachineState, out packageHandle);
      if (openCode != MsiErrorSuccess || packageHandle == IntPtr.Zero) {
        return null;
      }

      try {
        var productCode = ReadMsiProperty(packageHandle, "ProductCode");
        var upgradeCode = ReadMsiProperty(packageHandle, "UpgradeCode");
        var versionText = ReadMsiProperty(packageHandle, "ProductVersion");
        var transactionalReplacement = ReadMsiProperty(packageHandle, "VIBESHINE_TRANSACTIONAL_REPLACEMENT");
        var virtualGamepadDriverBundled = ReadMsiProperty(packageHandle, "VhfGamepadDriverBundled");
        var usbIpTransportBundled = ReadMsiProperty(packageHandle, "USBIP_TRANSPORT_BUNDLED");
        var localGamepadCertificateThumbprint = ReadMsiProperty(packageHandle, "LOCAL_GAMEPAD_CERTIFICATE_THUMBPRINT");
        var localGamepadPackage = ReadMsiProperty(packageHandle, "ALLOW_LOCAL_VIRTUAL_GAMEPAD_TEST_PACKAGE");
        if (string.IsNullOrWhiteSpace(productCode) && string.IsNullOrWhiteSpace(versionText) && string.IsNullOrWhiteSpace(upgradeCode)) {
          return null;
        }

        return new PayloadMsiInfo {
          ProductCode = productCode ?? string.Empty,
          UpgradeCode = upgradeCode ?? string.Empty,
          VersionText = versionText ?? string.Empty,
          Version = ParseVersion(versionText),
          SupportsTransactionalReplacement = string.Equals(transactionalReplacement, "1", StringComparison.Ordinal),
          HasBundledVirtualGamepadDriver = string.Equals(virtualGamepadDriverBundled, "1", StringComparison.Ordinal),
          HasBundledUsbIpTransport = string.Equals(usbIpTransportBundled, "1", StringComparison.Ordinal),
          HasLocalGamepadCertificate = string.Equals(localGamepadPackage, "1", StringComparison.Ordinal) && IsCertificateThumbprint(localGamepadCertificateThumbprint),
          LocalGamepadCertificateThumbprint = localGamepadCertificateThumbprint ?? string.Empty,
          LocalGamepadCertificateSubject = ReadMsiProperty(packageHandle, "LOCAL_GAMEPAD_CERTIFICATE_SUBJECT") ?? string.Empty,
          LocalGamepadDriverVersion = ReadMsiProperty(packageHandle, "LOCAL_GAMEPAD_DRIVER_VERSION") ?? string.Empty,
          ProductVersionText = ReadMsiProperty(packageHandle, "PYROVISION_PRODUCT_VERSION") ?? string.Empty
        };
      } finally {
        MsiCloseHandle(packageHandle);
      }
    }

    private static string ReadMsiProperty(IntPtr packageHandle, string propertyName) {
      if (packageHandle == IntPtr.Zero || string.IsNullOrWhiteSpace(propertyName)) {
        return null;
      }

      uint length = 256;
      var buffer = new StringBuilder((int)length);
      var getCode = MsiGetProperty(packageHandle, propertyName, buffer, ref length);
      if (getCode == MsiErrorMoreData) {
        length += 1;
        buffer = new StringBuilder((int)length);
        getCode = MsiGetProperty(packageHandle, propertyName, buffer, ref length);
      }
      if (getCode != MsiErrorSuccess) {
        return string.Empty;
      }

      return buffer.ToString();
    }

    private static List<InstalledProductInfo> GetInstalledProducts(bool includeSunshine) {
      var installedProducts = new List<InstalledProductInfo>();
      foreach (var hive in UninstallRegistryHives) {
        foreach (var root in UninstallRegistryRoots) {
          using (var uninstallRoot = hive.OpenSubKey(root)) {
            if (uninstallRoot != null) {
              CollectProductsFromRoot(hive, uninstallRoot, root, installedProducts, includeSunshine);
            }
          }
        }
      }

      return installedProducts
        .GroupBy(product => product.ProductCode, StringComparer.OrdinalIgnoreCase)
        .Select(group => group.OrderByDescending(item => item.Version ?? new Version(0, 0, 0, 0)).First())
        .ToList();
    }

    private static List<InstalledProductInfo> GetInstalledProductRegistrations(bool includeSunshine) {
      var installedProducts = new List<InstalledProductInfo>();
      foreach (var hive in UninstallRegistryHives) {
        foreach (var root in UninstallRegistryRoots) {
          using (var uninstallRoot = hive.OpenSubKey(root)) {
            if (uninstallRoot != null) {
              CollectProductRegistrationsFromRoot(hive, uninstallRoot, root, installedProducts, includeSunshine);
            }
          }
        }
      }

      return ResolveInstalledProductFacades(installedProducts,
        code => MsiQueryProductState(NormalizeProductCode(code)) == MsiInstallStateDefault)
        .GroupBy(BuildProductRegistrationIdentity, StringComparer.OrdinalIgnoreCase)
        .Select(MergeInstalledProductGroup)
        .ToList();
    }

    // The released 2.0.0 custom uninstall.exe entry is a facade for a hidden
    // MSI, not a separate legacy installation. Match branded entries only to
    // one live machine MSI of the same kind and verified executable root.
    internal static List<InstalledProductInfo> ResolveInstalledProductFacades(
      IEnumerable<InstalledProductInfo> registrations,
      Func<string, bool> isLiveMsi) {
      var products = registrations.ToList();
      var resolved = new List<InstalledProductInfo>();
      foreach (var product in products) {
        if (product.IsWindowsInstaller
            || (product.Kind != InstalledProductKind.Vibeshine && product.Kind != InstalledProductKind.Vibepollo)) {
          resolved.Add(product);
          continue;
        }
        var root = TryGetFullPathOrNull(product.InstallLocation);
        var matches = products.Where(candidate => candidate.IsWindowsInstaller
          && !candidate.IsPerUser && !product.IsPerUser
          && candidate.Kind == product.Kind && root != null
          && string.Equals(root, TryGetFullPathOrNull(candidate.InstallLocation), StringComparison.OrdinalIgnoreCase)
          && isLiveMsi(candidate.ProductCode)).ToList();
        if (matches.Select(candidate => NormalizeProductCode(candidate.ProductCode))
            .Distinct(StringComparer.OrdinalIgnoreCase).Count() > 1) {
          throw new InvalidOperationException("Multiple live MSI products claim the installation at " + root + ". No changes were made.");
        }
        resolved.Add(matches.Count == 0 ? product : matches[0]);
      }
      return resolved.GroupBy(product => product.IsWindowsInstaller
        ? "msi|" + NormalizeProductCode(product.ProductCode)
        : BuildProductRegistrationIdentity(product), StringComparer.OrdinalIgnoreCase)
        .Select(group => group.First()).ToList();
    }

    private static string ReadMsiRecordString(IntPtr record, uint field) {
      uint length = 1024;
      var value = new StringBuilder((int)length);
      var result = MsiRecordGetString(record, field, value, ref length);
      if (result == MsiErrorMoreData) {
        value = new StringBuilder((int)++length);
        result = MsiRecordGetString(record, field, value, ref length);
      }
      return result == 0 ? value.ToString() : string.Empty;
    }

    private static string ReadInstalledMsiRoot(string productCode) {
      return ReadCachedMsiInstallRoot(TryGetProductLocalPackagePath(productCode), productCode, ReadRegisteredMsiComponentPath);
    }

    private static string ReadRegisteredMsiComponentPath(string productCode, string component) {
      uint length = 32768;
      var path = new StringBuilder((int)length);
      // Component LOCAL is 3; product DEFAULT is 5. These are distinct
      // Windows Installer states even for a healthy installed product.
      return MsiGetComponentPath(productCode, component, path, ref length) == 3 ? path.ToString() : null;
    }

    internal static bool IsOwnEngineFileName(string name) {
      return string.Equals(name, "pyrovision-engine.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(name, "sunshine.exe", StringComparison.OrdinalIgnoreCase);
    }

    internal static string ReadCachedMsiInstallRoot(string cache, string productCode, Func<string, string, string> componentPath) {
      IntPtr database = IntPtr.Zero, view = IntPtr.Zero;
      try {
        if (string.IsNullOrWhiteSpace(cache) || MsiOpenDatabase(cache, IntPtr.Zero, out database) != 0) return null;
        const string query = "SELECT `Component`.`ComponentId`, `File`.`FileName` FROM `Component`, `File` WHERE `Component`.`Component` = `File`.`Component_` AND `Component`.`KeyPath` = `File`.`File`";
        if (MsiDatabaseOpenView(database, query, out view) != 0 || MsiViewExecute(view, IntPtr.Zero) != 0) return null;
        IntPtr record;
        while (MsiViewFetch(view, out record) == 0 && record != IntPtr.Zero) {
          try {
            var name = ReadMsiRecordString(record, 2).Split('|').Last();
            // Pyrovision: pyrovision-engine.exe since 0.2.0, sunshine.exe before
            if (!IsOwnEngineFileName(name)) continue;
            var component = ReadMsiRecordString(record, 1);
            var path = componentPath(productCode, component);
            if (!string.IsNullOrWhiteSpace(path) && IsOwnEngineFileName(Path.GetFileName(path))) return Path.GetDirectoryName(path);
          } finally { MsiCloseHandle(record); }
        }
      } catch { return null; }
      finally {
        if (view != IntPtr.Zero) { MsiViewClose(view); MsiCloseHandle(view); }
        if (database != IntPtr.Zero) MsiCloseHandle(database);
      }
      return null;
    }

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern int MsiGetComponentPath(string productCode, string componentCode, StringBuilder path, ref uint length);
    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiRecordGetString(IntPtr record, uint field, StringBuilder value, ref uint length);

    private static string BuildRegistryPath(RegistryKey hive, string rootPath, string subKeyName) {
      var hivePrefix = hive == Registry.LocalMachine ? "HKLM" : "HKCU";
      return hivePrefix + "\\" + rootPath + "\\" + subKeyName;
    }

    private static void CollectProductsFromRoot(RegistryKey hive, RegistryKey rootKey, string rootPath, List<InstalledProductInfo> output, bool includeSunshine) {
      foreach (var subKeyName in rootKey.GetSubKeyNames()) {
        if (string.IsNullOrWhiteSpace(subKeyName) || !LooksLikeProductCode(subKeyName)) {
          continue;
        }

        using (var productKey = rootKey.OpenSubKey(subKeyName)) {
          if (productKey == null) {
            continue;
          }

          var displayName = Convert.ToString(productKey.GetValue("DisplayName"));
          if (!IsWindowsInstallerProduct(productKey)) {
            continue;
          }

          var kind = GetInstalledProductKind(displayName);
          if (kind == InstalledProductKind.Unknown) {
            continue;
          }
          var uninstallString = Convert.ToString(productKey.GetValue("UninstallString")) ?? string.Empty;
          var quietUninstallString = Convert.ToString(productKey.GetValue("QuietUninstallString")) ?? string.Empty;
          if (IsBrowserWebAppRegistration(productKey, uninstallString, quietUninstallString)) {
            continue;
          }
          if (!includeSunshine && kind == InstalledProductKind.Sunshine) {
            continue;
          }

          var versionText = Convert.ToString(productKey.GetValue("DisplayVersion"));
          var parsedVersion = ParseVersion(versionText);

          output.Add(new InstalledProductInfo {
            ProductCode = subKeyName,
            DisplayName = displayName ?? string.Empty,
            Version = parsedVersion,
            Kind = kind,
            IsWindowsInstaller = true,
            IsPerUser = hive == Registry.CurrentUser,
            InstallLocation = IsWindowsInstallerProduct(productKey) && hive == Registry.LocalMachine
              && (kind == InstalledProductKind.Vibeshine || kind == InstalledProductKind.Vibepollo)
              ? (ReadInstalledMsiRoot(subKeyName) ?? string.Empty)
              : ResolveInstallLocation(productKey, uninstallString, quietUninstallString),
            UninstallString = uninstallString,
            QuietUninstallString = quietUninstallString,
            RegistryPath = BuildRegistryPath(hive, rootPath, subKeyName)
          });
        }
      }
    }

    private static void CollectProductRegistrationsFromRoot(RegistryKey hive, RegistryKey rootKey, string rootPath, List<InstalledProductInfo> output, bool includeSunshine) {
      foreach (var subKeyName in rootKey.GetSubKeyNames()) {
        if (string.IsNullOrWhiteSpace(subKeyName)) {
          continue;
        }

        using (var productKey = rootKey.OpenSubKey(subKeyName)) {
          if (productKey == null) {
            continue;
          }

          var displayName = Convert.ToString(productKey.GetValue("DisplayName"));
          var kind = GetInstalledProductKind(displayName);
          if (kind == InstalledProductKind.Unknown) {
            continue;
          }
          var uninstallString = Convert.ToString(productKey.GetValue("UninstallString")) ?? string.Empty;
          var quietUninstallString = Convert.ToString(productKey.GetValue("QuietUninstallString")) ?? string.Empty;
          if (IsBrowserWebAppRegistration(productKey, uninstallString, quietUninstallString)) {
            continue;
          }
          if (!includeSunshine && kind == InstalledProductKind.Sunshine) {
            continue;
          }

          output.Add(new InstalledProductInfo {
            ProductCode = LooksLikeProductCode(subKeyName) ? subKeyName : string.Empty,
            DisplayName = displayName ?? string.Empty,
            Version = ParseVersion(Convert.ToString(productKey.GetValue("DisplayVersion"))),
            Kind = kind,
            IsWindowsInstaller = IsWindowsInstallerProduct(productKey) && LooksLikeProductCode(subKeyName),
            IsPerUser = hive == Registry.CurrentUser,
            InstallLocation = IsWindowsInstallerProduct(productKey) && hive == Registry.LocalMachine
              && (kind == InstalledProductKind.Vibeshine || kind == InstalledProductKind.Vibepollo)
              ? (ReadInstalledMsiRoot(subKeyName) ?? string.Empty)
              : ResolveInstallLocation(productKey, uninstallString, quietUninstallString),
            UninstallString = uninstallString,
            QuietUninstallString = quietUninstallString,
            RegistryPath = BuildRegistryPath(hive, rootPath, subKeyName)
          });
        }
      }
    }

    private static bool IsWindowsInstallerProduct(RegistryKey productKey) {
      try {
        var value = productKey.GetValue("WindowsInstaller");
        if (value == null) {
          return false;
        }
        if (value is int) {
          return (int)value == 1;
        }
        if (value is string) {
          return string.Equals((string)value, "1", StringComparison.Ordinal);
        }
      } catch {
      }
      return false;
    }

    private static bool LooksLikeProductCode(string value) {
      return !string.IsNullOrWhiteSpace(value)
        && value.Length == 38
        && value.StartsWith("{", StringComparison.Ordinal)
        && value.EndsWith("}", StringComparison.Ordinal);
    }

    private static InstalledProductKind GetInstalledProductKind(string displayName) {
      if (string.IsNullOrWhiteSpace(displayName)) {
        return InstalledProductKind.Unknown;
      }

      // Pyrovision: "Vibepollo" is this installer's own product kind, which is now
      // "Pyrovision". A user's real Vibepollo, Vibeshine, Apollo or Sunshine is
      // never treated as ours or as a migration source, so this installer never
      // uninstalls them; the MSI's RemoveConflictingProducts blocks the install instead.
      var trimmedDisplayName = displayName.Trim();
      if (string.Equals(trimmedDisplayName, "Pyrovision", StringComparison.OrdinalIgnoreCase)) {
        return InstalledProductKind.Vibepollo;
      }
      return InstalledProductKind.Unknown;
    }

    private static bool IsBrowserWebAppRegistration(
      RegistryKey productKey,
      string uninstallString,
      string quietUninstallString) {
      if (productKey == null) {
        return false;
      }

      var installLocation = Convert.ToString(productKey.GetValue("InstallLocation")) ?? string.Empty;
      var displayIcon = Convert.ToString(productKey.GetValue("DisplayIcon")) ?? string.Empty;
      if (ReferencesBrowserWebAppPath(installLocation) || ReferencesBrowserWebAppPath(displayIcon)) {
        return true;
      }

      return IsBrowserWebAppUninstallCommand(uninstallString)
        || IsBrowserWebAppUninstallCommand(quietUninstallString);
    }

    private static bool ReferencesBrowserWebAppPath(string value) {
      if (string.IsNullOrWhiteSpace(value)) {
        return false;
      }

      var normalized = Environment.ExpandEnvironmentVariables(value)
        .Trim()
        .Trim('"')
        .Replace(Path.AltDirectorySeparatorChar, Path.DirectorySeparatorChar);
      return normalized.IndexOf(@"\Web Applications\", StringComparison.OrdinalIgnoreCase) >= 0
        && normalized.IndexOf("_crx_", StringComparison.OrdinalIgnoreCase) >= 0;
    }

    private static bool IsBrowserWebAppUninstallCommand(string commandLine) {
      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return false;
      }

      return IsBrowserExecutable(executablePath)
        && arguments.IndexOf("--uninstall-app-id", StringComparison.OrdinalIgnoreCase) >= 0;
    }

    private static bool IsBrowserExecutable(string executablePath) {
      if (string.IsNullOrWhiteSpace(executablePath)) {
        return false;
      }

      var fileName = Path.GetFileName(executablePath.Trim().Trim('"'));
      return string.Equals(fileName, "chrome.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "msedge.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "brave.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "vivaldi.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "opera.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "opera_gx.exe", StringComparison.OrdinalIgnoreCase);
    }

    private static Version ParseVersion(string value) {
      if (string.IsNullOrWhiteSpace(value)) {
        return null;
      }

      Version encoded;
      if (TryEncodeSemanticVersion(value.Trim(), out encoded)) {
        return encoded;
      }

      Version parsed;
      if (Version.TryParse(value, out parsed)) {
        return parsed;
      }

      var numeric = new string(value.TakeWhile(ch => char.IsDigit(ch) || ch == '.').ToArray());
      if (Version.TryParse(numeric, out parsed)) {
        return parsed;
      }

      return null;
    }

    // Maps a three-part semantic version, optionally carrying a prerelease
    // suffix (the ARP DisplayVersion written by new installers, e.g.
    // "1.18.0-beta.2"), into the ordinal-encoded space used by new-scheme MSI
    // ProductVersions: third field = patch * 100 + ordinal, where alpha.N = N,
    // beta.N = 30 + N, rc.N = 60 + N, stable[.N] = 99 (mirrors
    // cmake/packaging/windows_wix.cmake). Keeps comparisons between ARP
    // registrations and MSI ProductVersions in one consistent ordering.
    // Four-part numeric strings are already ProductVersions and pass through
    // untouched via ParseVersion's Version.TryParse fallback.
    private static bool TryEncodeSemanticVersion(string value, out Version encoded) {
      encoded = null;
      if (string.IsNullOrWhiteSpace(value)) {
        return false;
      }
      // Pyrovision: "...-pyrovision.<release>" is MSI ProductVersion 2.1.<release>.0, as
      // cmake/packaging/pyrovision_msi_version.cmake sets it, so the installed product's
      // DisplayVersion and a payload's ProductVersion compare in one ordering (VM 0020 F10).
      if (TryEncodePyrovisionRelease(value, out encoded)) {
        return true;
      }

      var core = value;
      var prerelease = string.Empty;
      var plusIndex = core.IndexOf('+');
      if (plusIndex >= 0) {
        core = core.Substring(0, plusIndex);
      }
      var dashIndex = core.IndexOf('-');
      if (dashIndex >= 0) {
        prerelease = core.Substring(dashIndex + 1);
        core = core.Substring(0, dashIndex);
      }

      var parts = core.Split('.');
      if (parts.Length != 3) {
        return false;
      }

      int major;
      int minor;
      int patch;
      if (!int.TryParse(parts[0], out major)
          || !int.TryParse(parts[1], out minor)
          || !int.TryParse(parts[2], out patch)) {
        return false;
      }
      if (major < 0 || minor < 0 || patch < 0 || patch > 654) {
        return false;
      }

      encoded = new Version(major, minor, patch * 100 + GetPrereleaseOrdinal(prerelease), 0);
      return true;
    }

    internal const int PyrovisionMsiMajor = 2;
    internal const int PyrovisionMsiMinor = 1;
    private const string PyrovisionReleaseMarker = "-pyrovision.";

    internal static bool TryEncodePyrovisionRelease(string value, out Version encoded) {
      encoded = null;
      var at = value.LastIndexOf(PyrovisionReleaseMarker, StringComparison.Ordinal);
      if (at < 0) {
        return false;
      }
      var digits = value.Substring(at + PyrovisionReleaseMarker.Length);
      int release;
      if (digits.Length == 0 || digits.Length > 5 || digits[0] == '0' || !digits.All(char.IsDigit)
          || !int.TryParse(digits, out release) || release > 65534) {
        return false;
      }
      encoded = new Version(PyrovisionMsiMajor, PyrovisionMsiMinor, release, 0);
      return true;
    }

    private static int GetPrereleaseOrdinal(string prerelease) {
      if (string.IsNullOrWhiteSpace(prerelease)) {
        return 99;
      }

      var segments = prerelease.Split('.');
      var tag = segments[0].ToLowerInvariant();
      var number = 1;
      if (segments.Length > 1) {
        int parsedNumber;
        if (int.TryParse(segments[1], out parsedNumber)) {
          number = parsedNumber;
        }
      }
      if (number < 1) {
        number = 1;
      }
      if (number > 29) {
        number = 29;
      }

      if (string.Equals(tag, "alpha", StringComparison.Ordinal)) {
        return number;
      }
      if (string.Equals(tag, "beta", StringComparison.Ordinal)) {
        return 30 + number;
      }
      if (string.Equals(tag, "rc", StringComparison.Ordinal)) {
        return 60 + number;
      }
      if (string.Equals(tag, "stable", StringComparison.Ordinal)) {
        // Stable respins share the stable ordinal; sortable ProductCodes order
        // distinct MSI packages within that channel.
        return 99;
      }
      return 90;
    }

    private static void MergeProductMetadata(InstalledProductInfo target, InstalledProductInfo fallback) {
      if (target == null || fallback == null) {
        return;
      }

      if (string.IsNullOrWhiteSpace(target.InstallLocation)) {
        target.InstallLocation = fallback.InstallLocation ?? string.Empty;
      }
      if (string.IsNullOrWhiteSpace(target.UninstallString)) {
        target.UninstallString = fallback.UninstallString ?? string.Empty;
      }
      if (string.IsNullOrWhiteSpace(target.QuietUninstallString)) {
        target.QuietUninstallString = fallback.QuietUninstallString ?? string.Empty;
      }
      if (string.IsNullOrWhiteSpace(target.RegistryPath)) {
        target.RegistryPath = fallback.RegistryPath ?? string.Empty;
      }
    }

    private static InstalledProductInfo MergeInstalledProductGroup(IEnumerable<InstalledProductInfo> products) {
      var orderedProducts = products
        .OrderByDescending(product => product.Version ?? new Version(0, 0, 0, 0))
        .ThenByDescending(product => product.IsWindowsInstaller ? 1 : 0)
        .ThenByDescending(product => string.IsNullOrWhiteSpace(product.InstallLocation) ? 0 : 1)
        .ToList();
      var primary = orderedProducts.First();

      return new InstalledProductInfo {
        ProductCode = orderedProducts.Select(product => product.ProductCode).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty,
        DisplayName = orderedProducts.Select(product => product.DisplayName).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty,
        Version = orderedProducts.Select(product => product.Version).FirstOrDefault(value => value != null),
        Kind = primary.Kind,
        IsWindowsInstaller = orderedProducts.Any(product => product.IsWindowsInstaller),
        IsPerUser = primary.IsPerUser,
        InstallLocation = orderedProducts.Select(product => product.InstallLocation).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty,
        UninstallString = orderedProducts.Select(product => product.UninstallString).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty,
        QuietUninstallString = orderedProducts.Select(product => product.QuietUninstallString).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty,
        RegistryPath = orderedProducts.Select(product => product.RegistryPath).FirstOrDefault(value => !string.IsNullOrWhiteSpace(value)) ?? string.Empty
      };
    }

    private static string BuildProductRegistrationIdentity(InstalledProductInfo product) {
      if (product == null) {
        return string.Empty;
      }

      // Registry path is the uninstall-entry identity; separate hives can legitimately share a folder.
      if (!string.IsNullOrWhiteSpace(product.RegistryPath)) {
        return product.Kind + "|reg|" + product.RegistryPath;
      }
      if (product.IsWindowsInstaller && !string.IsNullOrWhiteSpace(product.ProductCode)) {
        return product.Kind + "|msi|" + product.ProductCode;
      }

      var command = string.IsNullOrWhiteSpace(product.QuietUninstallString)
        ? product.UninstallString
        : product.QuietUninstallString;
      if (!string.IsNullOrWhiteSpace(command)) {
        return product.Kind + "|cmd|" + NormalizeCommandIdentity(command);
      }

      if (!string.IsNullOrWhiteSpace(product.InstallLocation)) {
        return product.Kind + "|loc|" + product.InstallLocation;
      }

      return product.Kind + "|display|" + (product.DisplayName ?? string.Empty);
    }

    private static string ResolveInstallLocation(RegistryKey productKey, string uninstallString, string quietUninstallString) {
      var installLocation = NormalizeDirectoryPath(Convert.ToString(productKey.GetValue("InstallLocation")));
      if (!string.IsNullOrWhiteSpace(installLocation)) {
        return installLocation;
      }

      installLocation = TryResolveDirectoryFromFileReference(Convert.ToString(productKey.GetValue("DisplayIcon")));
      if (!string.IsNullOrWhiteSpace(installLocation)) {
        return installLocation;
      }

      installLocation = TryResolveDirectoryFromCommand(quietUninstallString);
      if (!string.IsNullOrWhiteSpace(installLocation)) {
        return installLocation;
      }

      return TryResolveDirectoryFromCommand(uninstallString);
    }

    private static string TryResolveDirectoryFromFileReference(string pathValue) {
      var trimmed = (pathValue ?? string.Empty).Trim();
      if (trimmed.Length == 0) {
        return string.Empty;
      }

      var commaIndex = trimmed.IndexOf(',');
      if (commaIndex > 0) {
        trimmed = trimmed.Substring(0, commaIndex);
      }

      trimmed = trimmed.Trim().Trim('"');
      if (trimmed.Length == 0) {
        return string.Empty;
      }

      var fullPath = NormalizePath(trimmed);
      if (string.IsNullOrWhiteSpace(fullPath)) {
        return string.Empty;
      }
      if (Directory.Exists(fullPath)) {
        return fullPath;
      }

      var parent = Path.GetDirectoryName(fullPath);
      return NormalizeDirectoryPath(parent);
    }

    private static string TryResolveDirectoryFromCommand(string commandLine) {
      if (string.IsNullOrWhiteSpace(commandLine)) {
        return string.Empty;
      }

      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return string.Empty;
      }

      var fullPath = NormalizePath(executablePath);
      if (string.IsNullOrWhiteSpace(fullPath) || IsMsiexecExecutable(fullPath)) {
        return string.Empty;
      }
      if (Directory.Exists(fullPath)) {
        return fullPath;
      }

      var parent = Path.GetDirectoryName(fullPath);
      return NormalizeDirectoryPath(parent);
    }

    private static string NormalizeDirectoryPath(string value) {
      var fullPath = NormalizePath(value);
      if (string.IsNullOrWhiteSpace(fullPath)) {
        return string.Empty;
      }
      if (Directory.Exists(fullPath)) {
        return fullPath;
      }

      var root = Path.GetPathRoot(fullPath);
      if (!string.IsNullOrWhiteSpace(root) && string.Equals(fullPath, root, StringComparison.OrdinalIgnoreCase)) {
        return root;
      }

      return fullPath;
    }

    private static string NormalizePath(string value) {
      var trimmed = Environment.ExpandEnvironmentVariables((value ?? string.Empty).Trim().Trim('"'));
      if (trimmed.Length == 0) {
        return string.Empty;
      }

      try {
        var fullPath = Path.GetFullPath(trimmed);
        var root = Path.GetPathRoot(fullPath);
        if (!string.IsNullOrWhiteSpace(root) && string.Equals(fullPath, root, StringComparison.OrdinalIgnoreCase)) {
          return root;
        }
        return fullPath.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      } catch {
        return string.Empty;
      }
    }

    private static bool PathIsUnderDirectory(string path, string directory) {
      var normalizedPath = NormalizePath(path);
      var normalizedDirectory = NormalizePath(directory);
      if (string.IsNullOrWhiteSpace(normalizedPath) || string.IsNullOrWhiteSpace(normalizedDirectory)) {
        return false;
      }

      var directoryWithSeparator = normalizedDirectory.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
        + Path.DirectorySeparatorChar;
      return normalizedPath.Equals(normalizedDirectory, StringComparison.OrdinalIgnoreCase)
        || normalizedPath.StartsWith(directoryWithSeparator, StringComparison.OrdinalIgnoreCase);
    }

    private static string NormalizeCommandIdentity(string commandLine) {
      return Environment.ExpandEnvironmentVariables(commandLine ?? string.Empty).Trim();
    }

    private static bool CanUninstallProduct(InstalledProductInfo product) {
      if (product == null) {
        return false;
      }

      if (product.IsWindowsInstaller && !string.IsNullOrWhiteSpace(product.ProductCode)) {
        return true;
      }

      return HasUsableUninstallCommand(product);
    }

    private static bool HasUsableUninstallCommand(InstalledProductInfo product) {
      var commandLine = BuildSilentUninstallCommand(product);
      if (string.IsNullOrWhiteSpace(commandLine)) {
        return false;
      }

      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return false;
      }

      return IsUsableExecutableReference(executablePath);
    }

    private static bool IsUsableExecutableReference(string executablePath) {
      if (string.IsNullOrWhiteSpace(executablePath)) {
        return false;
      }

      var trimmed = Environment.ExpandEnvironmentVariables(executablePath).Trim().Trim('"');
      if (trimmed.Length == 0) {
        return false;
      }

      var looksLikePath = trimmed.IndexOf('\\') >= 0 || trimmed.IndexOf('/') >= 0;
      if (!looksLikePath) {
        return true;
      }

      var fullPath = NormalizePath(trimmed);
      return !string.IsNullOrWhiteSpace(fullPath) && File.Exists(fullPath);
    }

    private const uint MsiErrorSuccess = 0;
    private const uint MsiErrorMoreData = 234;
    private const uint MsiErrorNoMoreItems = 259;
    private const uint MsiOpenPackageIgnoreMachineState = 1;
    private const int MsiNullInteger = int.MinValue;
    private const int MsiModifyUpdate = 2;
    // INSTALLSTATE_DEFAULT: Windows Installer reports the product as installed
    // and usable in the calling context.  Every other INSTALLSTATE value
    // (UNKNOWN, ADVERTISED, ABSENT, INVALIDARG, ...) means the ProductCode is
    // not a live per-machine installation.
    private const int MsiInstallStateDefault = 5;
    private static readonly IntPtr MsiDbOpenTransact = new IntPtr(1);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiOpenPackageEx(string szPackagePath, uint dwOptions, out IntPtr hProduct);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiGetProperty(IntPtr hInstall, string szName, StringBuilder szValueBuf, ref uint pchValueBuf);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern int MsiQueryProductState(string szProduct);

    [DllImport("msi.dll")]
    private static extern uint MsiCloseHandle(IntPtr hAny);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiGetProductInfo(string szProduct, string szAttribute, StringBuilder lpValueBuf, ref uint pcchValueBuf);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiOpenDatabase(string szDatabasePath, IntPtr szPersist, out IntPtr phDatabase);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiDatabaseOpenView(IntPtr hDatabase, string szQuery, out IntPtr phView);

    [DllImport("msi.dll")]
    private static extern uint MsiViewExecute(IntPtr hView, IntPtr hRecord);

    [DllImport("msi.dll")]
    private static extern uint MsiViewFetch(IntPtr hView, out IntPtr phRecord);

    [DllImport("msi.dll")]
    private static extern int MsiRecordGetInteger(IntPtr hRecord, uint iField);

    [DllImport("msi.dll")]
    private static extern uint MsiRecordSetInteger(IntPtr hRecord, uint iField, int iValue);

    [DllImport("msi.dll")]
    private static extern uint MsiViewModify(IntPtr hView, int eModifyMode, IntPtr hRecord);

    [DllImport("msi.dll")]
    private static extern uint MsiViewClose(IntPtr hView);

    [DllImport("msi.dll")]
    private static extern uint MsiDatabaseCommit(IntPtr hDatabase);

    // Add/Remove Programs keys outlive failed uninstalls, so registry evidence
    // alone cannot say whether a ProductCode is a real installation.  Ask
    // Windows Installer instead, and fail closed whenever it does not clearly
    // claim the product.
    private static bool IsInstalledProductCode(string productCode) {
      var normalized = NormalizeProductCode(productCode);
      if (!LooksLikeProductCode(normalized)) {
        return false;
      }

      try {
        if (MsiQueryProductState(normalized) == MsiInstallStateDefault) {
          return true;
        }
        // A ProductCode whose cached package is still registered is equally
        // real, and a cached package is exactly what the firewall-cleanup
        // recovery needs in order to act on the product at all.
        return !string.IsNullOrWhiteSpace(TryGetProductLocalPackagePath(normalized));
      } catch {
        return false;
      }
    }

    private static bool CanOpenMsiPackage(string msiPath) {
      if (string.IsNullOrWhiteSpace(msiPath) || !File.Exists(msiPath)) {
        return false;
      }

      IntPtr packageHandle;
      var openCode = MsiOpenPackageEx(msiPath, MsiOpenPackageIgnoreMachineState, out packageHandle);
      if (openCode != MsiErrorSuccess || packageHandle == IntPtr.Zero) {
        return false;
      }

      try {
        return true;
      } finally {
        MsiCloseHandle(packageHandle);
      }
    }

    public static InstallerResult RunInteractiveInstall(
      InstallerArguments arguments,
      string installDirectory,
      bool installVirtualDisplayDriver,
      bool installVirtualGamepadDriver,
      bool installUsbIpTransport,
      bool saveInstallLogs,
      bool allowSelfElevation = true) {
      InstallerResult result = null;
      try {
        result = RunInteractiveInstallCore(
          arguments,
          installDirectory,
          installVirtualDisplayDriver,
          installVirtualGamepadDriver,
          installUsbIpTransport,
          saveInstallLogs,
          allowSelfElevation);
      } finally {
        ClearDriverClaimNoteUnlessSucceeded(result);
      }
      // Pyrovision: the elevated install starts the app for the signed-in user (through Explorer,
      // so it runs as them, unelevated), as the separate Host's installer did; not for the setup's
      // window, which starts it when its done page is left (VM 0021 #12: the app's window opened
      // over the done page before Done).
      if (result != null && (result.ExitCode == 0 || result.ExitCode == 3010) && IsProcessElevated() && !AppStartedByWindow) {
        StartAppForSignedInUser(installDirectory);
      }
      return result;
    }

    // Pyrovision: WebView2, which the app's window needs. Windows 11 has it; a Windows 10 PC may
    // not. Only when it is missing is Microsoft's Evergreen bootstrapper downloaded and run
    // (silently, per machine), as the separate Host's NSIS installer did. Best effort: the app
    // installs either way, and a missing runtime is reported in the log.
    internal const string WebView2ClientKey = @"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    internal const string WebView2BootstrapperUrl = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

    internal static bool IsUsableWebView2Version(string version) {
      return !string.IsNullOrWhiteSpace(version) && version.Trim() != "0.0.0.0";
    }

    internal static bool IsWebView2Installed() {
      foreach (var view in new[] { RegistryView.Registry32, RegistryView.Registry64 }) {
        foreach (var hive in new[] { RegistryHive.LocalMachine, RegistryHive.CurrentUser }) {
          try {
            using (var root = RegistryKey.OpenBaseKey(hive, view))
            using (var key = root.OpenSubKey(WebView2ClientKey)) {
              if (key != null && IsUsableWebView2Version(key.GetValue("pv") as string)) {
                return true;
              }
            }
          } catch {
          }
        }
      }
      return false;
    }

    // The bootstrapper goes into a new folder of a random name (review of the r39 fixes, round 2,
    // H1: a fixed %TEMP%\PyrovisionInstaller\webview2 was C:\Windows\Temp as SYSTEM, where any user
    // can make that folder or a junction first): as SYSTEM under ProgramData\Pyrovision\InstallerCache
    // (SYSTEM's and Administrators' only), else in the account's own %TEMP%; elevated, the folder gets
    // the SYSTEM-and-Administrators-only list. It runs only when Windows trusts its Authenticode
    // signature and Microsoft Corporation signed it.
    internal static void EnsureWebView2Runtime(string logPath) {
      if (IsWebView2Installed()) {
        AppendInstallerLogMessage(logPath, "WebView2 is installed.");
        return;
      }
      string folder = null;
      string setup = null;
      try {
        folder = CreateWebView2DownloadFolder();
        setup = Path.Combine(folder, "MicrosoftEdgeWebview2Setup.exe");
        System.Net.ServicePointManager.SecurityProtocol |= System.Net.SecurityProtocolType.Tls12;
        using (var client = new System.Net.WebClient()) {
          client.DownloadFile(WebView2BootstrapperUrl, setup);
        }
        var untrusted = MicrosoftSignatureProblem(setup);
        if (untrusted != null) {
          AppendInstallerLogMessage(logPath, "WebView2's bootstrapper wasn't run: " + untrusted
            + ". Pyrovision's window needs it: install Microsoft Edge WebView2 Runtime.");
          return;
        }
        using (var process = Process.Start(new ProcessStartInfo(setup, "/silent /install") {
          UseShellExecute = false,
          CreateNoWindow = true
        })) {
          process.WaitForExit();
          AppendInstallerLogMessage(logPath, "WebView2's bootstrapper returned " + process.ExitCode + ".");
        }
      } catch (Exception ex) {
        AppendInstallerLogMessage(logPath, "WebView2 isn't installed and its bootstrapper couldn't run: " + ex.Message
          + ". Pyrovision's window needs it: install Microsoft Edge WebView2 Runtime.");
      } finally {
        if (setup != null) {
          TryDeleteFile(setup);
        }
        if (folder != null) {
          TryDeleteDirectoryIfEmpty(folder);
        }
      }
    }

    // A new folder of a random name for the WebView2 bootstrapper, never one that was there. The
    // same parent as the MSI's extraction (GetEmbeddedMsiExtractRoot): whenever the setup is
    // elevated (as SYSTEM or as an administrator), ProgramData\Pyrovision\InstallerCache, both
    // levels real folders owned by SYSTEM or Administrators with their list only; unelevated, the
    // account's own %TEMP%.
    private static string CreateWebView2DownloadFolder() {
      var elevated = IsProcessElevated();
      var parent = GetEmbeddedMsiExtractRoot();
      if (elevated) {
        if (!IsProgramDataCache(parent, Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData))) {
          throw new IOException("ProgramData couldn't be found");
        }
        EnsureAdminOwnedDirectory(Path.GetDirectoryName(parent));
        EnsureAdminOwnedDirectory(parent);
      } else {
        Directory.CreateDirectory(parent);
      }
      var folder = Path.Combine(parent, "webview2_" + Guid.NewGuid().ToString("N"));
      var info = new DirectoryInfo(folder);
      if (info.Exists) {
        throw new IOException(folder + " already exists");
      }
      if (elevated) {
        info.Create(BuildInstallerRecoveryDirectorySecurity());
        info.SetAccessControl(BuildInstallerRecoveryDirectorySecurity());
      } else {
        info.Create();
      }
      info.Refresh();
      if ((info.Attributes & FileAttributes.ReparsePoint) != 0) {
        throw new IOException(folder + " is a link");
      }
      return folder;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private sealed class WinTrustFileInfo {
      public int StructSize = Marshal.SizeOf(typeof(WinTrustFileInfo));
      public string FilePath;
      public IntPtr File = IntPtr.Zero;
      public IntPtr KnownSubject = IntPtr.Zero;
    }

    [StructLayout(LayoutKind.Sequential)]
    private sealed class WinTrustData {
      public int StructSize = Marshal.SizeOf(typeof(WinTrustData));
      public IntPtr PolicyCallbackData = IntPtr.Zero;
      public IntPtr SipClientData = IntPtr.Zero;
      public int UiChoice = 2;           // WTD_UI_NONE
      public int RevocationChecks = 0;   // WTD_REVOKE_NONE
      public int UnionChoice = 1;        // WTD_CHOICE_FILE
      public IntPtr FileInfo = IntPtr.Zero;
      public int StateAction = 0;        // WTD_STATEACTION_IGNORE
      public IntPtr StateData = IntPtr.Zero;
      public IntPtr UrlReference = IntPtr.Zero;
      public int ProvFlags = 0x10;       // WTD_REVOCATION_CHECK_NONE
      public int UiContext = 0;
      public IntPtr SignatureSettings = IntPtr.Zero;
    }

    [DllImport("wintrust.dll", ExactSpelling = true)]
    private static extern int WinVerifyTrust(IntPtr window, ref Guid action, IntPtr data);

    // WINTRUST_ACTION_GENERIC_VERIFY_V2: Authenticode, the chain to a root Windows trusts
    private static readonly Guid GenericVerifyV2 = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");

    // Why a downloaded file isn't Microsoft's, or null when Windows trusts its Authenticode
    // signature and its signer is Microsoft Corporation.
    internal static string MicrosoftSignatureProblem(string path) {
      var fileInfo = new WinTrustFileInfo { FilePath = path };
      var filePointer = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(WinTrustFileInfo)));
      var dataPointer = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(WinTrustData)));
      try {
        Marshal.StructureToPtr(fileInfo, filePointer, false);
        Marshal.StructureToPtr(new WinTrustData { FileInfo = filePointer }, dataPointer, false);
        var action = GenericVerifyV2;
        var trust = WinVerifyTrust(new IntPtr(-1), ref action, dataPointer);
        if (trust != 0) {
          return "Windows doesn't trust its signature (0x" + trust.ToString("X8") + ")";
        }
      } finally {
        Marshal.DestroyStructure(filePointer, typeof(WinTrustFileInfo));
        Marshal.FreeHGlobal(filePointer);
        Marshal.FreeHGlobal(dataPointer);
      }
      try {
        var signer = new X509Certificate2(X509Certificate.CreateFromSignedFile(path));
        var name = signer.GetNameInfo(X509NameType.SimpleName, false);
        if (!string.Equals(name, "Microsoft Corporation", StringComparison.Ordinal)
            || signer.Subject.IndexOf("O=Microsoft Corporation", StringComparison.Ordinal) < 0) {
          return "it is signed by " + signer.Subject + ", not Microsoft Corporation";
        }
      } catch (Exception ex) {
        return "its signer couldn't be read (" + ex.Message + ")";
      }
      return null;
    }

    // The setup's window (or the elevated install run for it) leaves starting the app to the window.
    internal static bool AppStartedByWindow;

    // From the setup's window, when its done page is left: unelevated (the usual case: only the
    // install itself was elevated), the app is started directly as this user, to the tray
    // (--minimized) unless its window was asked for. An elevated window can start it as the
    // signed-in user only through Explorer, which passes no arguments, so its window opens then.
    internal static void StartAppFromWindow(string installDirectory, bool showWindow) {
      if (IsProcessElevated()) {
        StartAppForSignedInUser(installDirectory);
        return;
      }
      try {
        var app = Path.Combine(installDirectory ?? DefaultInstallDirectory, "pyrovision.exe");
        if (!File.Exists(app)) {
          return;
        }
        Process.Start(new ProcessStartInfo(app, showWindow ? string.Empty : "--minimized") { UseShellExecute = false });
      } catch {
      }
    }

    internal const string StartAtLoginProperty = "STARTATLOGIN";

    [DllImport("wtsapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool WTSQuerySessionInformationW(IntPtr server, int sessionId, int infoClass, out IntPtr buffer, out int bytes);

    [DllImport("wtsapi32.dll")]
    private static extern void WTSFreeMemory(IntPtr memory);

    // WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION; WTSUserName = 5, WTSDomainName = 7
    private static string QueryOwnSessionText(int infoClass) {
      IntPtr buffer;
      int bytes;
      if (!WTSQuerySessionInformationW(IntPtr.Zero, -1, infoClass, out buffer, out bytes) || buffer == IntPtr.Zero) {
        return null;
      }
      try {
        return Marshal.PtrToStringUni(buffer);
      } finally {
        WTSFreeMemory(buffer);
      }
    }

    // This process runs as the account signed in to its session: not SYSTEM, not another
    // account (an administrator's, typed into a prompt, or Run as different user).
    internal static bool RunsAsSessionUser() {
      try {
        using (var identity = WindowsIdentity.GetCurrent()) {
          if (identity.IsSystem || identity.User == null) {
            return false;
          }
          var user = QueryOwnSessionText(5);
          if (string.IsNullOrWhiteSpace(user)) {
            return false;
          }
          var domain = QueryOwnSessionText(7);
          var account = new NTAccount(string.IsNullOrWhiteSpace(domain) ? user : domain + "\\" + user);
          return identity.User.Equals(account.Translate(typeof(SecurityIdentifier)));
        }
      } catch {
        return false;
      }
    }

    // Start at login (owner, 2026-11-12): the installed app's own switch, the code behind Settings'
    // Start at login (pyrovision.exe start-at-login on|off: a logon task for this account, else its
    // Run value; never both), run as this process's account and waited for. Only when that is the
    // account signed in here (another account's setting would be set instead), and only unelevated
    // (the usual window: the setup asks for elevation for the install alone). What happened, for
    // the log.
    internal static string SetStartAtLoginAsUser(string installDirectory, bool on) {
      if (!RunsAsSessionUser()) {
        return "left as it is: this setup doesn't run as the account signed in here (Pyrovision's Settings can turn it on)";
      }
      var app = Path.Combine(installDirectory ?? DefaultInstallDirectory, "pyrovision.exe");
      // Elevated, the app would make the logon task from an elevated process, which the user's own
      // (unelevated) app can't remove later (VM 0029 #2): on stays with Settings; off removes this
      // account's own entries, and only those (RemoveOwnStartAtLoginElevated)
      if (IsProcessElevated()) {
        return on ? "left as it is: this setup runs elevated (Pyrovision's Settings can turn it on)" : RemoveOwnStartAtLoginElevated(app);
      }
      if (!File.Exists(app)) {
        return "left as it is: " + app + " isn't there";
      }
      try {
        using (var process = Process.Start(new ProcessStartInfo(app, "start-at-login " + (on ? "on" : "off")) {
          UseShellExecute = false,
          CreateNoWindow = true,
          RedirectStandardOutput = true,
          RedirectStandardError = true
        })) {
          // What the app said, for the log (its "Start at login is still on: ..." when it couldn't)
          var output = process.StandardOutput.ReadToEndAsync();
          var error = process.StandardError.ReadToEndAsync();
          if (!process.WaitForExit(60000)) {
            return "the app didn't finish within 60 s";
          }
          if (process.ExitCode == 0) {
            return on ? "on" : "off";
          }
          var said = string.Empty;
          try {
            if (Task.WaitAll(new Task[] { output, error }, 5000)) {
              said = (error.Result + " " + output.Result).Trim();
            }
          } catch {
          }
          return "the app didn't change it (code " + process.ExitCode + (said.Length > 0 ? ": " + said : string.Empty) + ")";
        }
      } catch (Exception ex) {
        return "the app couldn't be started (" + ex.Message + ")";
      }
    }

    // Start at login as Settings reads it (review of track W, L6; the Host's TaskAutostart::enabled):
    // this account's Run value "Pyrovision Host" or its logon task of that name, with how it was
    // read, for the setup's log (VM 0029 C2: a Run value alone read as off, and nothing said why).
    // Only as the account signed in here (another account's setting isn't this one's); elevated
    // too, since reading changes nothing. On null: not read, Why says why.
    internal sealed class StartAtLoginState {
      public bool? On;
      public string Why;
    }

    internal static StartAtLoginState ReadStartAtLoginAsUser() {
      if (!RunsAsSessionUser()) {
        return new StartAtLoginState { On = null, Why = "not read: this setup doesn't run as the account signed in here" };
      }
      try {
        var where = FindOwnRunValue();
        if (where != null) {
          return new StartAtLoginState { On = true, Why = "this account's Run value \"" + StartAtLoginName + "\" (" + where + ")" };
        }
        if (OwnLoginTaskExists()) {
          return new StartAtLoginState { On = true, Why = "this account's logon task \"" + StartAtLoginName + "\"" };
        }
        return new StartAtLoginState { On = false, Why = "no Run value \"" + StartAtLoginName + "\" and no logon task of this account" };
      } catch (Exception ex) {
        return new StartAtLoginState { On = null, Why = "not read: " + ex.Message };
      }
    }

    // This account's Run value "Pyrovision Host", wherever this process sees it: HKEY_CURRENT_USER,
    // and the account's own hive under HKEY_USERS by its SID in the 64-bit and the 32-bit view
    // (HKCU's Run key isn't redirected; read every way, as the uninstall's list does). Where it
    // was found, or null.
    internal static string FindOwnRunValue() {
      const string runKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
      try {
        using (var run = Registry.CurrentUser.OpenSubKey(runKey, false)) {
          if (run != null && run.GetValue(StartAtLoginName) != null) {
            return "HKEY_CURRENT_USER";
          }
        }
      } catch {
      }
      string sid;
      using (var identity = WindowsIdentity.GetCurrent()) {
        sid = identity.User == null ? null : identity.User.Value;
      }
      if (sid == null) {
        return null;
      }
      foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 }) {
        try {
          using (var users = RegistryKey.OpenBaseKey(RegistryHive.Users, view))
          using (var run = users.OpenSubKey(sid + "\\" + runKey, false)) {
            if (run != null && run.GetValue(StartAtLoginName) != null) {
              return @"HKEY_USERS\" + sid + (view == RegistryView.Registry32 ? ", 32-bit view" : string.Empty);
            }
          }
        } catch {
        }
      }
      return null;
    }

    // This account's logon task (the Host's LoginTask::Mine): "\Pyrovision Host" whose principal is
    // this process's account (its SID, or a name that resolves to it), read through Task Scheduler's
    // COM API, late bound. A task that isn't there, that this account can't read, or another
    // account's, isn't this one's.
    private static bool OwnLoginTaskExists() {
      object folder;
      string program;
      return OpenOwnLoginTask(out folder, out program) != null;
    }

    // "\Pyrovision Host" when it is this account's (as OwnLoginTaskExists): the task, the root folder
    // it is in and the program its first action starts (without quotes); else null.
    private static object OpenOwnLoginTask(out object folder, out string program) {
      folder = null;
      program = null;
      object task;
      string userId;
      try {
        var type = Type.GetTypeFromProgID("Schedule.Service");
        if (type == null) {
          return null;
        }
        var service = Activator.CreateInstance(type);
        service.GetType().InvokeMember("Connect", BindingFlags.InvokeMethod, null, service, null);
        folder = service.GetType().InvokeMember("GetFolder", BindingFlags.InvokeMethod, null, service, new object[] { "\\" });
        task = folder.GetType().InvokeMember("GetTask", BindingFlags.InvokeMethod, null, folder, new object[] { StartAtLoginName });
        var definition = task.GetType().InvokeMember("Definition", BindingFlags.GetProperty, null, task, null);
        var principal = definition.GetType().InvokeMember("Principal", BindingFlags.GetProperty, null, definition, null);
        userId = Convert.ToString(principal.GetType().InvokeMember("UserId", BindingFlags.GetProperty, null, principal, null));
        try {
          var actions = definition.GetType().InvokeMember("Actions", BindingFlags.GetProperty, null, definition, null);
          var first = actions.GetType().InvokeMember("Item", BindingFlags.GetProperty, null, actions, new object[] { 1 });
          program = Convert.ToString(first.GetType().InvokeMember("Path", BindingFlags.GetProperty, null, first, null)).Trim().Trim('"');
        } catch {
          program = null;
        }
      } catch {
        folder = null;
        return null;
      }
      using (var identity = WindowsIdentity.GetCurrent()) {
        if (identity.User == null || string.IsNullOrWhiteSpace(userId)) {
          return null;
        }
        if (string.Equals(userId.Trim(), identity.User.Value, StringComparison.OrdinalIgnoreCase)) {
          return task;
        }
        try {
          return identity.User.Equals(new NTAccount(userId.Trim()).Translate(typeof(SecurityIdentifier))) ? task : null;
        } catch {
          return null;
        }
      }
    }

    // The done page unticked while this setup runs elevated as the account signed in here (VM 0029
    // #2): a logon task an elevated process made (an older installer, an administrator's prompt) is
    // one the account's own app can't remove, so this setup removes this account's entries itself,
    // and nothing else: only "\Pyrovision Host" (the fixed name), only when its principal is this
    // account and its action starts this install's pyrovision.exe, and this account's own Run value.
    // Nothing here comes from a file, a property or the command line, so no other account can point
    // it at another task. Turning it on stays with Settings (a task made from here would be one the
    // app can't remove later).
    internal static string RemoveOwnStartAtLoginElevated(string app) {
      var done = new List<string>();
      var left = new List<string>();
      object folder;
      string program;
      var task = OpenOwnLoginTask(out folder, out program);
      if (task != null) {
        if (program == null || !string.Equals(NormalizePath(program), NormalizePath(app), StringComparison.OrdinalIgnoreCase)) {
          left.Add("the logon task starts " + (program ?? "something else") + ", not " + app);
        } else {
          try {
            folder.GetType().InvokeMember("DeleteTask", BindingFlags.InvokeMethod, null, folder, new object[] { StartAtLoginName, 0 });
            done.Add("removed the logon task");
          } catch (Exception ex) {
            left.Add("the logon task couldn't be removed (" + (ex.InnerException ?? ex).Message + ")");
          }
        }
      }
      try {
        using (var run = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run", true)) {
          if (run != null && run.GetValue(StartAtLoginName) != null) {
            run.DeleteValue(StartAtLoginName, false);
            done.Add("removed the Run value");
          }
        }
      } catch (Exception ex) {
        left.Add("the Run value couldn't be removed (" + ex.Message + ")");
      }
      if (left.Count > 0) {
        return "still on: " + string.Join("; ", left) + (done.Count > 0 ? " (" + string.Join(", ", done) + ")" : string.Empty);
      }
      return done.Count > 0 ? "off (" + string.Join(", ", done) + ", elevated)" : "off (nothing was there)";
    }

    // A quiet install keeps Start at login as it is unless STARTATLOGIN=1 is given (the last one
    // counts); then, once it succeeded, the process the user started turns it on for them.
    internal static bool QuietStartAtLoginRequested(IEnumerable<string> arguments) {
      string value = null;
      foreach (var argument in arguments ?? Enumerable.Empty<string>()) {
        var trimmed = (argument ?? string.Empty).Trim();
        if (trimmed.StartsWith(StartAtLoginProperty + "=", StringComparison.OrdinalIgnoreCase)) {
          value = trimmed.Substring(StartAtLoginProperty.Length + 1).Trim().Trim('"');
        }
      }
      return value == "1";
    }

    // A line in the setup's log, for the window
    internal static void LogSetupLine(string logPath, string line) {
      AppendInstallerLogMessage(logPath, line);
    }

    internal static void ApplyQuietStartAtLogin(InstallerArguments arguments, InstallerResult result) {
      if (arguments == null || result == null || result.Operation != InstallerOperation.Install || !result.Succeeded
          || !QuietStartAtLoginRequested(arguments.ForwardedArguments)) {
        return;
      }
      // An install only: no operation switch (the setup's own install) or /i; never /x, a repair or another
      var operation = arguments.ForwardedArguments.FirstOrDefault(IsOperationSwitch);
      if (operation != null && !string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)) {
        return;
      }
      var outcome = SetStartAtLoginAsUser(DefaultInstallDirectory, true);
      Console.WriteLine("Start at login: " + outcome + ".");
      if (!string.IsNullOrWhiteSpace(result.LogPath)) {
        AppendInstallerLogMessage(result.LogPath, "STARTATLOGIN=1: Start at login " + outcome + ".");
      }
    }

    internal static void StartAppForSignedInUser(string installDirectory) {
      try {
        var app = Path.Combine(installDirectory ?? DefaultInstallDirectory, "pyrovision.exe");
        if (!File.Exists(app)) {
          return;
        }
        var explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
        Process.Start(new ProcessStartInfo(explorer, "\"" + app + "\"") { UseShellExecute = false });
      } catch {
      }
    }

    private static InstallerResult RunInteractiveInstallCore(
      InstallerArguments arguments,
      string installDirectory,
      bool installVirtualDisplayDriver,
      bool installVirtualGamepadDriver,
      bool installUsbIpTransport,
      bool saveInstallLogs,
      bool allowSelfElevation) {
      var otherStreamHost = FindOtherInstalledStreamHost();
      if (otherStreamHost != null) {
        return BuildOtherStreamHostInstalledResult(otherStreamHost);
      }
      if (allowSelfElevation && !IsProcessElevated()) {
        return RunElevatedBootstrapperInstall(
          arguments,
          installDirectory,
          installVirtualDisplayDriver,
          installVirtualGamepadDriver,
          installUsbIpTransport,
          saveInstallLogs);
      }

      SweepStaleInstallerRecoveryDirectories();
      EnsureWebView2Runtime(null);

      string msiPath;
      try {
        msiPath = ResolveMsiPath(arguments == null ? null : arguments.MsiPathOverride);
      } catch (Exception ex) {
        return new InstallerResult {
          Operation = InstallerOperation.Install,
          ExitCode = 1603,
          Message = "The installer could not resolve a valid MSI payload: " + ex.Message,
          Refusal = RefusalOf(ex)
        };
      }
      var recoveryDetails = new List<string>();
      StashedVibeshinePayload stashedPreviousPayload = null;
      TryNoteDriverClaimForUpgrade();
      var uninstallCompetingProductsResult = UninstallCompetingProducts(
        "install_remove_competing",
        true,
        false);
      var competingProductsRequireRestart = uninstallCompetingProductsResult.ExitCode == 3010;
      if (!uninstallCompetingProductsResult.Succeeded) {
        string recoveryDetail;
        if (TryRepairBustedMsiRegistration(
          uninstallCompetingProductsResult,
          new[] { InstalledProductKind.Vibepollo },
          "competing product pre-uninstall",
          out recoveryDetail)) {
          recoveryDetails.Add(recoveryDetail);
        } else {
          return new InstallerResult {
            Operation = InstallerOperation.Install,
            ExitCode = uninstallCompetingProductsResult.ExitCode,
            Message = BuildCompetingProductUninstallFailureMessage(uninstallCompetingProductsResult.Message),
            LogPath = uninstallCompetingProductsResult.LogPath
          };
        }
      }

      var restartRequired = competingProductsRequireRestart;

      StashedVibeshinePayload downgradeStash;
      var uninstallDowngradeSourceResult = TryPreUninstallDowngradeSourceVersion(
        msiPath,
        "install_remove_vibeshine_downgrade",
        true,
        false,
        out downgradeStash);
      AdoptStashedPayload(ref stashedPreviousPayload, downgradeStash);
      if (uninstallDowngradeSourceResult != null) {
        restartRequired |= uninstallDowngradeSourceResult.ExitCode == 3010;
        if (!uninstallDowngradeSourceResult.Succeeded) {
          string recoveryDetail;
          if (TryRepairBustedMsiRegistration(
            uninstallDowngradeSourceResult,
            new[] { InstalledProductKind.Vibeshine },
            "downgrade source pre-uninstall",
            out recoveryDetail)) {
            recoveryDetails.Add(recoveryDetail);
          } else {
            return ApplyStashedPayloadRecovery(new InstallerResult {
              Operation = InstallerOperation.Install,
              ExitCode = uninstallDowngradeSourceResult.ExitCode,
              Message = BuildDowngradeSourcePreUninstallFailureMessage(uninstallDowngradeSourceResult.Message),
              LogPath = uninstallDowngradeSourceResult.LogPath
            }, stashedPreviousPayload, "install_restore_previous");
          }
        }
      }

      var installResult = RunInstallAttempt(
        msiPath,
        installDirectory,
        installVirtualDisplayDriver,
        installVirtualGamepadDriver,
        installUsbIpTransport,
        saveInstallLogs,
        restartRequired,
        "install", arguments);

      if (ShouldRetryInstallWithFreshPayload(arguments, msiPath, installResult)) {
        TryDeleteFile(msiPath);
        var initialLogPath = installResult.LogPath;
        string refreshedMsiPath;
        try {
          refreshedMsiPath = ResolveMsiPath(null, true);
        } catch (Exception ex) {
          var refreshFailure = new InstallerResult {
            Operation = InstallerOperation.Install,
            ExitCode = 1603,
            Message = "The installer could not extract a fresh MSI payload: " + ex.Message,
            Refusal = RefusalOf(ex),
            LogPath = initialLogPath
          };
          AppendRecoveryDetails(refreshFailure, recoveryDetails);
          return ApplyStashedPayloadRecovery(
            refreshFailure,
            stashedPreviousPayload,
            "install_restore_previous");
        }
        installResult = RunInstallAttempt(
          refreshedMsiPath,
          installDirectory,
          installVirtualDisplayDriver,
          installVirtualGamepadDriver,
          installUsbIpTransport,
          saveInstallLogs,
          restartRequired,
          "install_recovery", arguments);
        msiPath = refreshedMsiPath;
        if (!installResult.Succeeded && !string.IsNullOrWhiteSpace(initialLogPath)) {
          installResult.Message += " Initial attempt log: " + initialLogPath;
        }
      }

      bool firewallRecoveryRequiresRestart;
      string firewallRecoveryDetail;
      StashedVibeshinePayload firewallRecoveryStash;
      if (TryRecoverMsiFirewallCleanupFailure(
        installResult,
        MsiRegistrationRecoveryKinds,
        "install upgrade",
        true,
        false,
        out firewallRecoveryRequiresRestart,
        out firewallRecoveryDetail,
        out firewallRecoveryStash)) {
        AdoptStashedPayload(ref stashedPreviousPayload, firewallRecoveryStash);
        recoveryDetails.Add(firewallRecoveryDetail);
        restartRequired |= firewallRecoveryRequiresRestart;
        var initialLogPath = installResult.LogPath;
        installResult = RunInstallAttempt(
          msiPath,
          installDirectory,
          installVirtualDisplayDriver,
          installVirtualGamepadDriver,
          installUsbIpTransport,
          saveInstallLogs,
          restartRequired,
          "install_firewall_cleanup_recovery", arguments);
        if (!installResult.Succeeded && !string.IsNullOrWhiteSpace(initialLogPath)) {
          installResult.Message += " Initial attempt log: " + initialLogPath;
        }
      }

      if (ShouldRepairBustedMsiRegistration(installResult, MsiRegistrationRecoveryKinds)) {
        string recoveryDetail;
        if (TryRepairBustedMsiRegistration(
          installResult,
          MsiRegistrationRecoveryKinds,
          "install upgrade",
          out recoveryDetail)) {
          recoveryDetails.Add(recoveryDetail);
          var initialLogPath = installResult.LogPath;
          installResult = RunInstallAttempt(
            msiPath,
            installDirectory,
            installVirtualDisplayDriver,
            installVirtualGamepadDriver,
            installUsbIpTransport,
            saveInstallLogs,
            restartRequired,
            "install_registration_recovery", arguments);
          if (!installResult.Succeeded && !string.IsNullOrWhiteSpace(initialLogPath)) {
            installResult.Message += " Initial attempt log: " + initialLogPath;
          }
        }
      }

      AppendRecoveryDetails(installResult, recoveryDetails);
      return ApplyStashedPayloadRecovery(installResult, stashedPreviousPayload, "install_restore_previous");
    }

    private static bool IsCertificateThumbprint(string value) {
      return value != null && value.Length == 40 && value.All(character =>
        (character >= '0' && character <= '9') || (character >= 'A' && character <= 'F'));
    }

    internal static void ApplySelectedGamepadTrust(InstallerArguments arguments, PayloadMsiInfo payload, bool installGamepad) {
      var approved = installGamepad && payload != null && payload.HasLocalGamepadCertificate
        && string.Equals(payload.LocalGamepadCertificateThumbprint, "7F1868BF86698A8674F40E686B02C8C702BD3B88", StringComparison.OrdinalIgnoreCase);
      arguments.AllowLocalGamepadCertificateTrust = approved;
      arguments.ConsentCertificateThumbprint = approved ? payload.LocalGamepadCertificateThumbprint : string.Empty;
    }
    internal static IEnumerable<string> BuildDriverSelectionArguments(InstallerArguments arguments, bool useVirtualDisplay, bool installGamepad) {
      return new[] {
        "INSTALL_DISPLAY_DRIVERS=" + (arguments != null && arguments.InstallDisplayDriversRequested ? "1" : "0"),
        "INSTALL_VIRTUAL_DISPLAY_DRIVER=" + (useVirtualDisplay ? "1" : "0"),
        "INSTALL_VIRTUAL_GAMEPAD_DRIVER=" + (installGamepad ? "1" : "0")
      };
    }
    private static IEnumerable<string> BuildLocalGamepadTrustArguments(InstallerArguments arguments, bool installGamepad) {
      var consent = installGamepad && arguments != null && arguments.AllowLocalGamepadCertificateTrust
        && IsCertificateThumbprint(arguments.ConsentCertificateThumbprint);
      return new[] {
        "ALLOW_LOCAL_GAMEPAD_CERTIFICATE_TRUST=" + (consent ? "1" : "0"),
        "LOCAL_GAMEPAD_CERTIFICATE_THUMBPRINT=" + (consent ? arguments.ConsentCertificateThumbprint : "none")
      };
    }

    private static InstallerResult RunInstallAttempt(
      string msiPath,
      string installDirectory,
      bool installVirtualDisplayDriver,
      bool installVirtualGamepadDriver,
      bool installUsbIpTransport,
      bool saveInstallLogs,
      bool competingProductsRequireRestart,
      string logPhase, InstallerArguments arguments = null) {
      var logPath = BuildLogPath(logPhase);
      var args = new List<string> {
        "/i",
        msiPath,
        "/qn",
        "/norestart",
        "/l*v",
        logPath,
        CreatePropertyArgument("INSTALL_ROOT", installDirectory),
        "INSTALL_USBIP_TRANSPORT=" + (installUsbIpTransport ? "1" : "0"),
        // Pyrovision: no SKIP_REMOVE_CONFLICTING_PRODUCTS=1. This installer no longer
        // removes another host first, so the MSI's own block stays in force.
        "REBOOT=ReallySuppress",
        "SUPPRESSMSGBOXES=1"
      };
      TryAppendSameProductReinstallProperties(args, msiPath);

      args.AddRange(BuildDriverSelectionArguments(arguments, installVirtualDisplayDriver, installVirtualGamepadDriver));
      args.AddRange(BuildLocalGamepadTrustArguments(arguments, installVirtualGamepadDriver));

      AppendInstallerLogMessage(logPath, "Quiescing related services and helper processes before MSI install attempt.");
      TryStopRelatedServicesAndProcesses(logPath);

      var registrationRecoveryProduct =
        TryGetUnambiguousMsiRegistrationRecoveryProduct(InstalledProductKind.Vibepollo);
      var exitCode = RunMsiexec(args, true, false);
      exitCode = RetryInstallWithSameProductReinstallIfNeeded(exitCode, args, msiPath, true, false);
      if (exitCode == 0 && competingProductsRequireRestart) {
        exitCode = 3010;
      }
      if (exitCode != 0 && exitCode != 3010) {
        TryRecoverServiceStateAfterFailedInstall();
      }
      if (exitCode == 0 && InstallLogIndicatesDriverRebootRequired(logPath)) {
        exitCode = 3010;
      }
      string validationFailure;
      if ((exitCode == 0 || exitCode == 3010) && !ValidatePayloadRegisteredAfterInstall(msiPath, logPath, out validationFailure)) {
        AppendInstallerLogMessage(logPath, validationFailure);
        exitCode = 1603;
      }

      var componentFailures = CollectInstallComponentFailures(logPath, installVirtualDisplayDriver);
      var savedLogPath = string.Empty;
      var saveLogsWarning = string.Empty;
      var saveLogsDetail = string.Empty;
      if (saveInstallLogs) {
        try {
          savedLogPath = PersistInstallLog(logPath, installDirectory, logPhase);
        } catch (Exception ex) {
          saveLogsWarning = ex.Message;
        }
      }

      var resultMessage = BuildResultMessage("Install", exitCode, logPath);
      if (saveInstallLogs) {
        if (!string.IsNullOrWhiteSpace(savedLogPath)) {
          resultMessage += " Saved log copy: " + savedLogPath;
          saveLogsDetail = "Saved installer log: " + savedLogPath;
        } else if (!string.IsNullOrWhiteSpace(saveLogsWarning)) {
          resultMessage += " Could not save install log copy: " + saveLogsWarning;
          saveLogsDetail = "Could not save installer log copy: " + saveLogsWarning;
        } else {
          resultMessage += " Could not save install log copy.";
          saveLogsDetail = "Could not save installer log copy.";
        }
      }

      if (componentFailures.Count > 0) {
        var componentSummary = "Component warnings: " + string.Join(" ", componentFailures);
        resultMessage += " " + componentSummary;
        if (string.IsNullOrWhiteSpace(saveLogsDetail)) {
          saveLogsDetail = componentSummary;
        } else {
          saveLogsDetail += "\n" + componentSummary;
        }
      }

      var result = new InstallerResult {
        Operation = InstallerOperation.Install,
        ExitCode = exitCode,
        Message = resultMessage,
        UserDetail = saveLogsDetail,
        LogPath = logPath,
        ComponentFailures = componentFailures
      };
      AttachMsiRegistrationRecoveryProduct(result, registrationRecoveryProduct);
      return result;
    }

    private static bool ValidatePayloadRegisteredAfterInstall(string msiPath, string logPath, out string failureMessage) {
      failureMessage = string.Empty;

      var payloadMsiInfo = TryGetPayloadMsiInfo(msiPath);
      var payloadProductCode = NormalizeProductCode(payloadMsiInfo == null ? null : payloadMsiInfo.ProductCode);
      if (!LooksLikeProductCode(payloadProductCode)) {
        return true;
      }

      var installedProduct = GetInstalledProducts(true)
        .FirstOrDefault(product => string.Equals(
          NormalizeProductCode(product.ProductCode),
          payloadProductCode,
          StringComparison.OrdinalIgnoreCase));
      if (installedProduct != null) {
        return true;
      }

      failureMessage = "MSI reported success, but the expected product registration was not found after install. Expected ProductCode: "
        + payloadProductCode + ".";
      if (!string.IsNullOrWhiteSpace(logPath)) {
        failureMessage += " Log: " + logPath;
      }
      return false;
    }

    private static bool ShouldRetryInstallWithFreshPayload(
      InstallerArguments arguments,
      string attemptedMsiPath,
      InstallerResult installResult) {
      if (installResult == null || installResult.Succeeded) {
        return false;
      }
      if (arguments != null && !string.IsNullOrWhiteSpace(arguments.MsiPathOverride)) {
        return false;
      }
      if (string.IsNullOrWhiteSpace(attemptedMsiPath) || !IsInstallerPayloadPath(attemptedMsiPath)) {
        return false;
      }

      return LogShowsMsiAccessFailure(installResult.LogPath, attemptedMsiPath)
        || !WaitForMsiPackageAvailability(attemptedMsiPath, 1, 0);
    }

    private static bool IsInstallerPayloadPath(string msiPath) {
      if (string.IsNullOrWhiteSpace(msiPath)) {
        return false;
      }

      try {
        foreach (var root in GetEmbeddedMsiExtractRoots()) {
          if (PathIsUnderDirectory(msiPath, root)) {
            return true;
          }
        }
      } catch {
      }

      return false;
    }

    private static bool LogShowsMsiAccessFailure(string logPath, string msiPath) {
      if (string.IsNullOrWhiteSpace(logPath) || !File.Exists(logPath)) {
        return false;
      }

      var expectedPath = msiPath ?? string.Empty;
      var expectedFileName = Path.GetFileName(expectedPath);

      try {
        foreach (var line in File.ReadLines(logPath)) {
          if (string.IsNullOrWhiteSpace(line)) {
            continue;
          }

          var hasAccessFailureText =
            line.IndexOf("Failed to access database:", StringComparison.OrdinalIgnoreCase) >= 0
            || line.IndexOf("The installation package could not be opened", StringComparison.OrdinalIgnoreCase) >= 0;
          if (!hasAccessFailureText) {
            continue;
          }

          if (expectedPath.Length == 0) {
            return true;
          }
          if (line.IndexOf(expectedPath, StringComparison.OrdinalIgnoreCase) >= 0) {
            return true;
          }
          if (!string.IsNullOrWhiteSpace(expectedFileName)
              && line.IndexOf(expectedFileName, StringComparison.OrdinalIgnoreCase) >= 0) {
            return true;
          }
        }
      } catch {
      }

      return false;
    }

    private static bool ShouldRepairBustedMsiRegistration(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds) {
      if (failureResult == null || failureResult.Succeeded) {
        return false;
      }
      return IsRecoverableMsiCacheFailure(failureResult.ExitCode, failureResult.LogPath);
    }

    private static bool IsRecoverableMsiCacheFailure(int exitCode, string logPath) {
      if (exitCode == 1612 || exitCode == 1610) {
        return true;
      }
      if (exitCode != 1603) {
        return false;
      }
      return LogShowsMsiCacheOrSourceFailure(logPath);
    }

    private static bool IsRecoverableMsiFirewallCleanupFailure(int exitCode, string logPath) {
      return exitCode == 1603 && LogContainsMarker(logPath, MsiFirewallExceptionUninstallFailureLogMarker);
    }

    private const string InstallerRecoveryDirectoryPrefix = "VibepolloInstallerRecovery_";

    // A retained recovery stash is only useful while the user is still acting
    // on the failure message that named it, so keep it for an hour and then let
    // the next elevated install/uninstall reclaim the space.  Without this the
    // per-attempt directories (each holding a full cached MSI) accumulated
    // forever under %WINDIR%\Temp.
    private static readonly TimeSpan StaleInstallerRecoveryDirectoryAge = TimeSpan.FromHours(1);

    // Recovery directories created by this process are never swept, no matter
    // how long the run takes.
    private static readonly HashSet<string> ActiveInstallerRecoveryDirectories =
      new HashSet<string>(StringComparer.OrdinalIgnoreCase);

    private static string TryGetFullPathOrNull(string path) {
      try {
        if (string.IsNullOrWhiteSpace(path)) {
          return null;
        }
        return Path.GetFullPath(path)
          .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      } catch {
        return null;
      }
    }

    private static void RegisterActiveInstallerRecoveryDirectory(string recoveryDirectory) {
      var fullPath = TryGetFullPathOrNull(recoveryDirectory);
      if (string.IsNullOrWhiteSpace(fullPath)) {
        return;
      }
      lock (ActiveInstallerRecoveryDirectories) {
        ActiveInstallerRecoveryDirectories.Add(fullPath);
      }
    }

    private static bool IsActiveInstallerRecoveryDirectory(string recoveryDirectory) {
      var fullPath = TryGetFullPathOrNull(recoveryDirectory);
      if (string.IsNullOrWhiteSpace(fullPath)) {
        // Unresolvable paths are treated as in use so the sweep never guesses.
        return true;
      }
      lock (ActiveInstallerRecoveryDirectories) {
        return ActiveInstallerRecoveryDirectories.Contains(fullPath);
      }
    }

    // Swept once on entry to an elevated install/uninstall flow, before this
    // run creates any recovery directory of its own.  Deletion is delegated to
    // TryDeleteInstallerRecoveryDirectory so the parent-directory and name
    // guards there remain the single place that authorizes a removal.
    private static void SweepStaleInstallerRecoveryDirectories() {
      try {
        if (!IsProcessElevated()) {
          return;
        }
        var windowsDirectory = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        if (string.IsNullOrWhiteSpace(windowsDirectory)) {
          return;
        }
        var recoveryRoot = Path.Combine(windowsDirectory, "Temp");
        if (!Directory.Exists(recoveryRoot)) {
          return;
        }

        var cutoffUtc = DateTime.UtcNow - StaleInstallerRecoveryDirectoryAge;
        foreach (var candidate in Directory.GetDirectories(recoveryRoot, InstallerRecoveryDirectoryPrefix + "*")) {
          try {
            if (IsActiveInstallerRecoveryDirectory(candidate)) {
              continue;
            }
            var candidateInfo = new DirectoryInfo(candidate);
            if ((candidateInfo.Attributes & FileAttributes.ReparsePoint) != 0) {
              continue;
            }
            // A concurrently running bootstrapper's freshly created stash is
            // still young, so the age check also protects other processes.
            if (candidateInfo.CreationTimeUtc > cutoffUtc || candidateInfo.LastWriteTimeUtc > cutoffUtc) {
              continue;
            }
            TryDeleteInstallerRecoveryDirectory(candidateInfo.FullName);
          } catch {
          }
        }
      } catch {
      }
    }

    private static DirectorySecurity BuildInstallerRecoveryDirectorySecurity() {
      var security = new DirectorySecurity();
      security.SetAccessRuleProtection(true, false);
      var fullControl = FileSystemRights.FullControl;
      var inheritance = InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit;
      var administratorsSid = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
      security.SetOwner(administratorsSid);
      security.AddAccessRule(new FileSystemAccessRule(
        new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null),
        fullControl,
        inheritance,
        PropagationFlags.None,
        AccessControlType.Allow));
      security.AddAccessRule(new FileSystemAccessRule(
        administratorsSid,
        fullControl,
        inheritance,
        PropagationFlags.None,
        AccessControlType.Allow));
      return security;
    }

    private static bool TryCreateSecureInstallerRecoveryDirectory(
      out string recoveryDirectory,
      out string errorMessage) {
      recoveryDirectory = string.Empty;
      errorMessage = string.Empty;
      try {
        var windowsDirectory = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        if (string.IsNullOrWhiteSpace(windowsDirectory)) {
          errorMessage = "The Windows directory could not be resolved.";
          return false;
        }

        recoveryDirectory = Path.Combine(
          windowsDirectory,
          "Temp",
          InstallerRecoveryDirectoryPrefix + Guid.NewGuid().ToString("N"));
        RegisterActiveInstallerRecoveryDirectory(recoveryDirectory);
        var recoveryInfo = new DirectoryInfo(recoveryDirectory);
        recoveryInfo.Create(BuildInstallerRecoveryDirectorySecurity());
        recoveryInfo.SetAccessControl(BuildInstallerRecoveryDirectorySecurity());
        recoveryInfo.Refresh();
        if ((recoveryInfo.Attributes & FileAttributes.ReparsePoint) != 0) {
          errorMessage = "The installer recovery directory is a reparse point.";
          return false;
        }
        return true;
      } catch (Exception ex) {
        errorMessage = ex.Message;
        return false;
      }
    }

    private static void TryDeleteInstallerRecoveryDirectory(string recoveryDirectory) {
      try {
        if (string.IsNullOrWhiteSpace(recoveryDirectory) || !Directory.Exists(recoveryDirectory)) {
          return;
        }
        var windowsDirectory = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        if (string.IsNullOrWhiteSpace(windowsDirectory)) {
          return;
        }
        var recoveryRoot = Path.GetFullPath(Path.Combine(windowsDirectory, "Temp"))
          .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        var fullRecoveryDirectory = Path.GetFullPath(recoveryDirectory)
          .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        var recoveryName = Path.GetFileName(fullRecoveryDirectory);
        if (!string.Equals(
              Path.GetDirectoryName(fullRecoveryDirectory),
              recoveryRoot,
              StringComparison.OrdinalIgnoreCase)
            || string.IsNullOrWhiteSpace(recoveryName)
            || !recoveryName.StartsWith(InstallerRecoveryDirectoryPrefix, StringComparison.Ordinal)) {
          return;
        }
        // By handle (review of the r39 fixes, round 2, M2): C:\Windows\Temp lets users make folders,
        // so a folder of this name goes only when SYSTEM or Administrators own all of it and nothing
        // in it is a link (SafeFs.RemoveIn, the whole tree looked at first); otherwise it stays
        using (var temp = global::Pyrovision.SafeFs.OpenFolder(recoveryRoot)) {
          if (temp != null) {
            global::Pyrovision.SafeFs.RemoveIn(temp, recoveryName, CacheEntryRules);
          }
        }
      } catch {
      }
    }

    private static bool TryCreateFirewallTolerantMsiCopy(
      string productCode,
      out string recoveryDirectory,
      out string originalMsiPath,
      out string workingMsiPath,
      out string errorMessage) {
      recoveryDirectory = string.Empty;
      originalMsiPath = string.Empty;
      workingMsiPath = string.Empty;
      errorMessage = string.Empty;

      var normalizedProductCode = NormalizeProductCode(productCode);
      if (!LooksLikeProductCode(normalizedProductCode)) {
        errorMessage = "The failed MSI product code was not valid.";
        return false;
      }

      var cachedMsiPath = TryGetProductLocalPackagePath(normalizedProductCode);
      if (string.IsNullOrWhiteSpace(cachedMsiPath) || !File.Exists(cachedMsiPath)) {
        errorMessage = "Windows Installer did not expose an accessible cached package for " + normalizedProductCode + ".";
        return false;
      }

      IntPtr modifiedDatabase = IntPtr.Zero;
      IntPtr view = IntPtr.Zero;
      try {
        if (!TryCreateSecureInstallerRecoveryDirectory(out recoveryDirectory, out errorMessage)) {
          return false;
        }

        originalMsiPath = Path.Combine(recoveryDirectory, "original_cached.msi");
        workingMsiPath = Path.Combine(recoveryDirectory, "firewall_cleanup.msi");
        File.Copy(cachedMsiPath, originalMsiPath, false);
        File.Copy(originalMsiPath, workingMsiPath, false);

        var copiedMsiInfo = TryGetPayloadMsiInfo(originalMsiPath);
        if (copiedMsiInfo == null
            || !string.Equals(
              NormalizeProductCode(copiedMsiInfo.ProductCode),
              normalizedProductCode,
              StringComparison.OrdinalIgnoreCase)) {
          errorMessage = "The cached MSI ProductCode did not match the exact failed product.";
          return false;
        }
        copiedMsiInfo = TryGetPayloadMsiInfo(workingMsiPath);
        if (copiedMsiInfo == null
            || !string.Equals(
              NormalizeProductCode(copiedMsiInfo.ProductCode),
              normalizedProductCode,
              StringComparison.OrdinalIgnoreCase)) {
          errorMessage = "The working MSI copy did not match the exact failed product.";
          return false;
        }

        var openCode = MsiOpenDatabase(workingMsiPath, MsiDbOpenTransact, out modifiedDatabase);
        if (openCode != MsiErrorSuccess || modifiedDatabase == IntPtr.Zero) {
          errorMessage = "Could not open the copied MSI database for a transactional edit (error " + openCode + ").";
          return false;
        }

        var viewCode = MsiDatabaseOpenView(
          modifiedDatabase,
          "SELECT `WixFirewallException`, `Attributes` FROM `WixFirewallException`",
          out view);
        if (viewCode != MsiErrorSuccess || view == IntPtr.Zero) {
          errorMessage = "Could not query the WixFirewallException table (error " + viewCode + ").";
          return false;
        }

        var executeCode = MsiViewExecute(view, IntPtr.Zero);
        if (executeCode != MsiErrorSuccess) {
          errorMessage = "Could not read the WixFirewallException table (error " + executeCode + ").";
          return false;
        }

        var updatedRows = 0;
        uint fetchCode;
        IntPtr record;
        while ((fetchCode = MsiViewFetch(view, out record)) == MsiErrorSuccess) {
          try {
            var attributes = MsiRecordGetInteger(record, 2);
            if (attributes == MsiNullInteger) {
              attributes = 0;
            }
            if ((attributes & 0x1) != 0) {
              continue;
            }
            var setCode = MsiRecordSetInteger(record, 2, attributes | 0x1);
            if (setCode != MsiErrorSuccess) {
              errorMessage = "Could not update a firewall exception row (error " + setCode + ").";
              return false;
            }
            var modifyCode = MsiViewModify(view, MsiModifyUpdate, record);
            if (modifyCode != MsiErrorSuccess) {
              errorMessage = "Could not persist a firewall exception row (error " + modifyCode + ").";
              return false;
            }
            updatedRows++;
          } finally {
            if (record != IntPtr.Zero) {
              MsiCloseHandle(record);
            }
          }
        }
        if (fetchCode != MsiErrorNoMoreItems) {
          errorMessage = "Could not finish reading the WixFirewallException table (error " + fetchCode + ").";
          return false;
        }
        if (updatedRows == 0) {
          errorMessage = "The cached MSI had no firewall exception rows requiring the IgnoreFailure flag.";
          return false;
        }

        MsiViewClose(view);
        MsiCloseHandle(view);
        view = IntPtr.Zero;

        var commitCode = MsiDatabaseCommit(modifiedDatabase);
        if (commitCode != MsiErrorSuccess) {
          errorMessage = "Could not commit the temporary MSI edit (error " + commitCode + ").";
          return false;
        }

        MsiCloseHandle(modifiedDatabase);
        modifiedDatabase = IntPtr.Zero;

        copiedMsiInfo = TryGetPayloadMsiInfo(workingMsiPath);
        if (copiedMsiInfo == null
            || !string.Equals(
              NormalizeProductCode(copiedMsiInfo.ProductCode),
              normalizedProductCode,
              StringComparison.OrdinalIgnoreCase)) {
          errorMessage = "The edited MSI copy no longer matched the exact failed ProductCode.";
          return false;
        }
        return true;
      } catch (Exception ex) {
        errorMessage = ex.Message;
        return false;
      } finally {
        if (view != IntPtr.Zero) {
          MsiViewClose(view);
          MsiCloseHandle(view);
        }
        if (modifiedDatabase != IntPtr.Zero) {
          MsiCloseHandle(modifiedDatabase);
        }
      }
    }

    private static bool TryRunFirewallTolerantUninstall(
      InstalledProductInfo product,
      IReadOnlyList<string> originalArguments,
      string originalLogPath,
      string retryLogPhase,
      bool hiddenWindow,
      bool requestElevationIfNeeded,
      bool preserveOriginalPayload,
      out int retryExitCode,
      out string retryLogPath,
      out string recoveryDetail,
      out StashedVibeshinePayload stashedPayload) {
      retryExitCode = 1603;
      retryLogPath = originalLogPath ?? string.Empty;
      recoveryDetail = string.Empty;
      stashedPayload = null;
      if (!IsProcessElevated()
          || product == null
          || !IsRecoveryKindAllowed(product.Kind, MsiRegistrationRecoveryKinds)
          || !LooksLikeProductCode(product.ProductCode)
          || originalArguments == null) {
        return false;
      }

      string recoveryDirectory;
      string originalMsiPath;
      string workingMsiPath;
      string copyError;
      if (!TryCreateFirewallTolerantMsiCopy(
        product.ProductCode,
        out recoveryDirectory,
        out originalMsiPath,
        out workingMsiPath,
        out copyError)) {
        AppendInstallerLogMessage(
          originalLogPath,
          "Exact-product firewall cleanup recovery was not available: " + copyError);
        if (!string.IsNullOrWhiteSpace(recoveryDirectory)) {
          TryDeleteInstallerRecoveryDirectory(recoveryDirectory);
        }
        return false;
      }

      try {
        retryLogPath = BuildLogPath(retryLogPhase);
        var retryArguments = new List<string>(originalArguments);
        if (!ReplaceMsiUninstallTarget(
          retryArguments,
          product.ProductCode,
          workingMsiPath)) {
          AppendInstallerLogMessage(
            originalLogPath,
            "Exact-product firewall cleanup recovery could not replace the validated uninstall target with the edited MSI copy.");
          return false;
        }
        if (!ReplaceArgumentValue(retryArguments, originalLogPath, retryLogPath)) {
          retryArguments.Add("/l*v");
          retryArguments.Add(retryLogPath);
        }

        AppendInstallerLogMessage(
          originalLogPath,
          "Retrying normal MSI uninstall for exact product " + NormalizeProductCode(product.ProductCode)
          + " from a secured, ProductCode-verified copy of its cached package that marks only firewall-rule cleanup failures non-fatal.");
        retryExitCode = RunMsiexec(retryArguments, hiddenWindow, requestElevationIfNeeded);
        recoveryDetail = "Retried the exact cached MSI copy with firewall cleanup marked non-fatal. Retry log: "
          + retryLogPath;
        AppendInstallerLogMessage(retryLogPath, recoveryDetail);
        if (preserveOriginalPayload
            && product.Kind == InstalledProductKind.Vibepollo
            && (retryExitCode == 0 || retryExitCode == 3010 || retryExitCode == 1605)) {
          stashedPayload = new StashedVibeshinePayload {
            MsiPath = originalMsiPath,
            ProductCode = NormalizeProductCode(product.ProductCode),
            InstallLocation = product.InstallLocation ?? string.Empty,
            RecoveryDirectory = recoveryDirectory
          };
        }
        return true;
      } finally {
        if (stashedPayload == null) {
          TryDeleteInstallerRecoveryDirectory(recoveryDirectory);
        } else {
          TryDeleteFile(workingMsiPath);
        }
      }
    }

    private static bool TryRecoverMsiFirewallCleanupFailure(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds,
      string context,
      bool hiddenWindow,
      bool requestElevationIfNeeded,
      out bool restartRequired,
      out string recoveryDetail,
      out StashedVibeshinePayload stashedPayload) {
      restartRequired = false;
      recoveryDetail = string.Empty;
      stashedPayload = null;
      if (failureResult == null
          || !IsRecoverableMsiFirewallCleanupFailure(failureResult.ExitCode, failureResult.LogPath)
          || !HasConcreteMsiRegistrationRecoveryProduct(failureResult, allowedKinds)) {
        return false;
      }

      var installedProduct = GetInstalledProducts(false).FirstOrDefault(candidate =>
        candidate.Kind == failureResult.ProductKind
        && string.Equals(
          NormalizeProductCode(candidate.ProductCode),
          NormalizeProductCode(failureResult.ProductCode),
          StringComparison.OrdinalIgnoreCase));
      var product = new InstalledProductInfo {
        ProductCode = NormalizeProductCode(failureResult.ProductCode),
        DisplayName = failureResult.ProductDisplayName ?? string.Empty,
        Kind = failureResult.ProductKind,
        IsWindowsInstaller = true,
        InstallLocation = installedProduct == null ? string.Empty : installedProduct.InstallLocation
      };
      var retryLogPhase = (context ?? "msi").Replace(' ', '_') + "_firewall_cleanup_recovery";
      var args = new List<string> {
        "/x",
        product.ProductCode,
        "/qn",
        "/norestart",
        "/l*v",
        failureResult.LogPath,
        "REBOOT=ReallySuppress",
        "SUPPRESSMSGBOXES=1"
      };
      // Pyrovision: this removes the earlier version before an install: keep its drivers and settings.
      args.AddRange(ReplacementUninstallProperties);

      int retryExitCode;
      string retryLogPath;
      if (!TryRunFirewallTolerantUninstall(
        product,
        args,
        failureResult.LogPath,
        retryLogPhase,
        hiddenWindow,
        requestElevationIfNeeded,
        true,
        out retryExitCode,
        out retryLogPath,
        out recoveryDetail,
        out stashedPayload)) {
        return false;
      }
      if (retryExitCode != 0 && retryExitCode != 3010 && retryExitCode != 1605) {
        AppendInstallerLogMessage(
          retryLogPath,
          "Exact-product firewall cleanup recovery failed with exit code " + retryExitCode + ".");
        return false;
      }
      restartRequired = retryExitCode == 3010;

      recoveryDetail = "Recovered from the previous MSI firewall cleanup failure by normally uninstalling "
        + BuildProductDisplayName(product)
        + " from a secured, exact-product copy of its cached MSI. Retry log: "
        + retryLogPath;
      AppendInstallerLogMessage(retryLogPath, recoveryDetail);
      return true;
    }

    private static bool LogShowsMsiCacheOrSourceFailure(string logPath) {
      if (string.IsNullOrWhiteSpace(logPath) || !File.Exists(logPath)) {
        return false;
      }

      try {
        foreach (var line in File.ReadLines(logPath)) {
          if (string.IsNullOrWhiteSpace(line)) {
            continue;
          }
          foreach (var marker in MsiCacheFailureLogMarkers) {
            if (line.IndexOf(marker, StringComparison.OrdinalIgnoreCase) >= 0) {
              return true;
            }
          }
        }
      } catch {
      }

      return false;
    }

    private static bool LogContainsMarker(string logPath, string marker) {
      if (string.IsNullOrWhiteSpace(logPath) || string.IsNullOrWhiteSpace(marker) || !File.Exists(logPath)) {
        return false;
      }

      try {
        return File.ReadLines(logPath).Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf(marker, StringComparison.OrdinalIgnoreCase) >= 0);
      } catch {
        return false;
      }
    }

    private static bool TryRepairBustedMsiRegistration(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds,
      string context,
      out string recoveryDetail) {
      recoveryDetail = string.Empty;
      if (!ShouldRepairBustedMsiRegistration(failureResult, allowedKinds)) {
        return false;
      }

      var targets = BuildMsiRegistrationRecoveryTargets(failureResult, allowedKinds);
      if (targets.Count == 0) {
        AppendInstallerLogMessage(
          failureResult.LogPath,
          "MSI registration repair was considered for " + (context ?? "install")
          + ", but no validated Pyrovision product registrations were found.");
        return false;
      }

      AppendInstallerLogMessage(
        failureResult.LogPath,
        "Detected a recoverable previous MSI failure during " + (context ?? "install")
        + " (exit code " + failureResult.ExitCode + "). Attempting guarded Pyrovision MSI registration repair.");

      TryStopRelatedServicesAndProcesses(failureResult.LogPath);
      var cleanupResult = CleanupMsiRegistrations(targets, failureResult.LogPath);
      if (cleanupResult.Succeeded || cleanupResult.RemovedItems > 0) {
        recoveryDetail = "Recovered from a previous MSI failure by removing "
          + cleanupResult.RemovedItems
          + " stale registry item(s) for "
          + BuildRecoveryTargetSummary(targets)
          + ".";
        if (cleanupResult.Errors.Count > 0) {
          recoveryDetail += " Some registry items could not be removed: " + string.Join("; ", cleanupResult.Errors.Take(3));
        }
        AppendInstallerLogMessage(failureResult.LogPath, recoveryDetail);
        return true;
      }

      recoveryDetail = "MSI registration repair found "
        + cleanupResult.TargetCount
        + " validated target(s), but did not remove any stale registry items.";
      if (cleanupResult.Errors.Count > 0) {
        recoveryDetail += " Errors: " + string.Join("; ", cleanupResult.Errors.Take(3));
      }
      AppendInstallerLogMessage(failureResult.LogPath, recoveryDetail);
      return false;
    }

    private static List<InstalledProductInfo> BuildMsiRegistrationRecoveryTargets(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds) {
      var targets = new List<InstalledProductInfo>();
      var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
      var allowed = allowedKinds == null || allowedKinds.Count == 0
        ? MsiRegistrationRecoveryKinds
        : allowedKinds;
      var hasSpecificFailureProduct = failureResult != null
        && (!string.IsNullOrWhiteSpace(failureResult.ProductCode)
          || failureResult.ProductKind != InstalledProductKind.Unknown
          || !string.IsNullOrWhiteSpace(failureResult.ProductDisplayName));
      var hasConcreteFailureProduct = HasConcreteMsiRegistrationRecoveryProduct(failureResult, allowed);

      if (hasConcreteFailureProduct) {
        AddMsiRegistrationRecoveryTarget(targets, seen, new InstalledProductInfo {
          ProductCode = NormalizeProductCode(failureResult.ProductCode),
          DisplayName = failureResult.ProductDisplayName ?? string.Empty,
          Kind = failureResult.ProductKind,
          IsWindowsInstaller = true
        });
      }
      if (hasSpecificFailureProduct) {
        return targets;
      }

      var installedTargets = GetInstalledProductRegistrations(false)
        .Where(product =>
          product.IsWindowsInstaller
          && LooksLikeProductCode(product.ProductCode)
          && IsRecoveryKindAllowed(product.Kind, allowed))
        .ToList();
      foreach (var product in installedTargets) {
        AddMsiRegistrationRecoveryTarget(targets, seen, product);
      }

      return targets;
    }

    private static bool HasConcreteMsiRegistrationRecoveryProduct(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds) {
      return failureResult != null
        && IsRecoveryKindAllowed(failureResult.ProductKind, allowedKinds)
        && LooksLikeProductCode(failureResult.ProductCode);
    }

    private static InstalledProductInfo TryGetUnambiguousMsiRegistrationRecoveryProduct(
      InstalledProductKind productKind) {
      if (!IsRecoveryKindAllowed(productKind, MsiRegistrationRecoveryKinds)) {
        return null;
      }

      // Ambiguity must be measured over products Windows Installer actually
      // owns.  A single orphaned uninstall key left behind by an earlier failed
      // uninstall - precisely the machine state this recovery exists for -
      // would otherwise look like a second product and silently disable
      // recovery.  Genuinely ambiguous machines still fail closed because two
      // MSI-installed products both survive this filter.
      var candidates = GetInstalledProducts(false)
        .Where(product =>
          product.Kind == productKind
          && product.IsWindowsInstaller
          && !product.IsPerUser
          && LooksLikeProductCode(product.ProductCode)
          && IsInstalledProductCode(product.ProductCode))
        .ToList();
      return candidates.Count == 1 ? candidates[0] : null;
    }

    private static void AttachMsiRegistrationRecoveryProduct(
      InstallerResult result,
      InstalledProductInfo product) {
      if (result == null || product == null) {
        return;
      }

      var productCode = NormalizeProductCode(product.ProductCode);
      if (!LooksLikeProductCode(productCode)
          || !IsRecoveryKindAllowed(product.Kind, MsiRegistrationRecoveryKinds)) {
        return;
      }

      result.ProductCode = productCode;
      result.ProductDisplayName = product.DisplayName ?? string.Empty;
      result.ProductKind = product.Kind;
    }

    private static void AddMsiRegistrationRecoveryTarget(
      List<InstalledProductInfo> targets,
      HashSet<string> seen,
      InstalledProductInfo product) {
      if (targets == null || seen == null || product == null) {
        return;
      }
      var productCode = NormalizeProductCode(product.ProductCode);
      if (!LooksLikeProductCode(productCode)) {
        return;
      }
      if (product.Kind != InstalledProductKind.Vibeshine && product.Kind != InstalledProductKind.Vibepollo) {
        return;
      }
      if (seen.Contains(productCode)) {
        return;
      }
      seen.Add(productCode);
      product.ProductCode = productCode;
      targets.Add(product);
    }

    private static bool IsRecoveryKindAllowed(
      InstalledProductKind kind,
      IReadOnlyCollection<InstalledProductKind> allowedKinds) {
      if (kind != InstalledProductKind.Vibeshine && kind != InstalledProductKind.Vibepollo) {
        return false;
      }
      if (allowedKinds == null || allowedKinds.Count == 0) {
        return true;
      }
      return allowedKinds.Contains(kind);
    }

    private static string NormalizeProductCode(string productCode) {
      var value = (productCode ?? string.Empty).Trim();
      if (value.Length == 36) {
        value = "{" + value + "}";
      }
      return value.ToUpperInvariant();
    }

    internal static bool TryNormalizeSortableProductCode(string productCode, out string normalizedProductCode) {
      normalizedProductCode = string.Empty;

      Guid parsed;
      if (!Guid.TryParse(productCode, out parsed)) {
        return false;
      }

      // Compare canonical UUID text/hex, not Guid.CompareTo() or
      // Guid.ToByteArray(), because those use Windows GUID byte ordering and
      // would destroy the timestamp-first sort order used by UUIDv7.
      var canonicalHex = parsed.ToString("N").ToUpperInvariant();
      if (canonicalHex.Length != 32) {
        return false;
      }

      // Only UUIDv7 ProductCodes generated by the current packaging path are
      // sortable.  Legacy/random ProductCodes are not safely ordered.
      if (canonicalHex[12] != '7') {
        return false;
      }
      var variant = canonicalHex[16];
      if (variant != '8' && variant != '9' && variant != 'A' && variant != 'B') {
        return false;
      }

      normalizedProductCode = canonicalHex;
      return true;
    }

    private static string BuildRecoveryTargetSummary(IReadOnlyCollection<InstalledProductInfo> targets) {
      if (targets == null || targets.Count == 0) {
        return "no products";
      }
      return string.Join(
        ", ",
        targets.Select(product =>
          (string.IsNullOrWhiteSpace(product.DisplayName) ? product.Kind.ToString() : product.DisplayName)
          + " "
          + product.ProductCode));
    }

    private static void AppendRecoveryDetails(InstallerResult result, IReadOnlyCollection<string> recoveryDetails) {
      if (result == null || recoveryDetails == null || recoveryDetails.Count == 0) {
        return;
      }
      var detail = string.Join(" ", recoveryDetails.Where(item => !string.IsNullOrWhiteSpace(item)));
      if (string.IsNullOrWhiteSpace(detail)) {
        return;
      }
      result.Message = string.IsNullOrWhiteSpace(result.Message)
        ? detail
        : result.Message + " " + detail;
      if (string.IsNullOrWhiteSpace(result.UserDetail)) {
        result.UserDetail = detail;
      } else {
        result.UserDetail += "\n" + detail;
      }
      AppendInstallerLogMessage(result.LogPath, detail);
    }

    private static void AppendInstallerLogMessage(string logPath, string message) {
      if (string.IsNullOrWhiteSpace(logPath) || string.IsNullOrWhiteSpace(message)) {
        return;
      }
      try {
        var encoding = DetectTextFileEncodingForAppend(logPath);
        using (var writer = new StreamWriter(logPath, true, encoding)) {
          writer.WriteLine();
          writer.Write("[Pyrovision Setup ");
          writer.Write(DateTime.UtcNow.ToString("yyyy-MM-dd HH:mm:ss"));
          writer.Write(" UTC] ");
          writer.WriteLine(message);
        }
      } catch {
      }
    }

    private static Encoding DetectTextFileEncodingForAppend(string path) {
      try {
        if (!string.IsNullOrWhiteSpace(path) && File.Exists(path)) {
          var preamble = new byte[4];
          int bytesRead;
          using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite)) {
            bytesRead = stream.Read(preamble, 0, preamble.Length);
          }
          if (bytesRead >= 2) {
            if (preamble[0] == 0xFF && preamble[1] == 0xFE) {
              return Encoding.Unicode;
            }
            if (preamble[0] == 0xFE && preamble[1] == 0xFF) {
              return Encoding.BigEndianUnicode;
            }
          }
          if (bytesRead >= 3 && preamble[0] == 0xEF && preamble[1] == 0xBB && preamble[2] == 0xBF) {
            return Encoding.UTF8;
          }
          if (bytesRead >= 4
              && preamble[0] == 0x00
              && preamble[1] == 0x00
              && preamble[2] == 0xFE
              && preamble[3] == 0xFF) {
            return Encoding.UTF32;
          }
        }
      } catch {
      }

      // Windows Installer verbose logs are UTF-16LE on modern Windows.
      return Encoding.Unicode;
    }

    private static void TryStopRelatedServicesAndProcesses(string logPath) {
      foreach (var serviceName in RelatedServiceNames.Distinct(StringComparer.OrdinalIgnoreCase)) {
        try {
          var scPath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "System32", "sc.exe");
          var exitCode = RunProcess(scPath, "stop " + QuoteArgument(serviceName), true, false);
          AppendInstallerLogMessage(logPath, "Requested service stop for " + serviceName + " (exit code " + exitCode + ").");
        } catch (Exception ex) {
          AppendInstallerLogMessage(logPath, "Unable to request service stop for " + serviceName + ": " + ex.Message);
        }
      }

      Thread.Sleep(1000);

      foreach (var processName in RelatedProcessNames.Distinct(StringComparer.OrdinalIgnoreCase)) {
        try {
          foreach (var process in Process.GetProcessesByName(processName)) {
            using (process) {
              try {
                if (process.Id == Process.GetCurrentProcess().Id) {
                  continue;
                }
                if (!IsOwnInstallProcess(process)) {
                  AppendInstallerLogMessage(logPath, "Left process " + processName + " (PID " + process.Id + ") running: not from the Pyrovision install folder.");
                  continue;
                }
                if (!process.HasExited) {
                  process.CloseMainWindow();
                  process.WaitForExit(1500);
                }
                if (!process.HasExited) {
                  process.Kill();
                  process.WaitForExit(5000);
                }
                AppendInstallerLogMessage(logPath, "Stopped process " + processName + " (PID " + process.Id + ").");
              } catch (Exception ex) {
                AppendInstallerLogMessage(logPath, "Unable to stop process " + processName + " (PID " + process.Id + "): " + ex.Message);
              }
            }
          }
        } catch (Exception ex) {
          AppendInstallerLogMessage(logPath, "Unable to enumerate process " + processName + ": " + ex.Message);
        }
      }
    }

    private static MsiRegistrationCleanupResult CleanupMsiRegistrations(
      IReadOnlyCollection<InstalledProductInfo> targets,
      string logPath) {
      var result = new MsiRegistrationCleanupResult();
      if (targets == null || targets.Count == 0) {
        return result;
      }

      result.TargetCount = targets.Count;
      foreach (var target in targets) {
        var productCode = NormalizeProductCode(target.ProductCode);
        if (!LooksLikeProductCode(productCode)) {
          continue;
        }

        var packedProductCode = PackMsiGuid(productCode);
        if (string.IsNullOrWhiteSpace(packedProductCode)) {
          continue;
        }

        DeleteRegistrySubKeyAcrossViews(
          @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
          productCode,
          "ARP uninstall entry",
          result,
          logPath);
        DeleteRegistrySubKeyAcrossViews(
          @"SOFTWARE\Classes\Installer\Products",
          packedProductCode,
          "MSI Products entry",
          result,
          logPath);
        DeleteRegistrySubKeyAcrossViews(
          @"SOFTWARE\Classes\Installer\Features",
          packedProductCode,
          "MSI Features entry",
          result,
          logPath);
        DeleteRegistrySubKeyAcrossViews(
          @"SOFTWARE\Microsoft\Installer\Products",
          packedProductCode,
          "per-user MSI Products entry",
          result,
          logPath);
        DeleteRegistrySubKeyAcrossViews(
          @"SOFTWARE\Microsoft\Installer\Features",
          packedProductCode,
          "per-user MSI Features entry",
          result,
          logPath);
        DeleteUserDataProductRegistrations(packedProductCode, result, logPath);
        DeleteUpgradeCodeProductReferences(packedProductCode, result, logPath);
      }

      return result;
    }

    private static bool UserDataProductRegistrationExists(
      RegistryHive hive,
      RegistryView view,
      string sid,
      string packedProductCode) {
      if (string.IsNullOrWhiteSpace(sid) || string.IsNullOrWhiteSpace(packedProductCode)) {
        return false;
      }

      try {
        using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
        using (var productKey = baseKey.OpenSubKey(
          @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\" + sid + @"\Products\" + packedProductCode,
          false)) {
          if (productKey != null) {
            return true;
          }
        }
      } catch {
      }

      return false;
    }

    private static int CleanupStaleComponentClientsForInstallLocation(string installLocation, string logPath) {
      var normalizedInstallLocation = NormalizePath(installLocation);
      if (string.IsNullOrWhiteSpace(normalizedInstallLocation) || !Directory.Exists(normalizedInstallLocation)) {
        return 0;
      }

      var removed = 0;
      foreach (var hive in GetRegistryCleanupHives()) {
        foreach (var view in GetRegistryCleanupViews()) {
          try {
            using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (var userDataRoot = baseKey.OpenSubKey(
              @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData",
              false)) {
              if (userDataRoot == null) {
                continue;
              }

              foreach (var sid in userDataRoot.GetSubKeyNames()) {
                var componentsPath = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\" + sid + @"\Components";
                using (var componentsRoot = baseKey.OpenSubKey(componentsPath, true)) {
                  if (componentsRoot == null) {
                    continue;
                  }

                  foreach (var componentKeyName in componentsRoot.GetSubKeyNames()) {
                    using (var componentKey = componentsRoot.OpenSubKey(componentKeyName, true)) {
                      if (componentKey == null) {
                        continue;
                      }

                      foreach (var clientProductCode in componentKey.GetValueNames()) {
                        if (string.IsNullOrWhiteSpace(clientProductCode)
                            || UserDataProductRegistrationExists(hive, view, sid, clientProductCode)) {
                          continue;
                        }

                        var componentPath = Convert.ToString(componentKey.GetValue(clientProductCode)) ?? string.Empty;
                        if (!PathIsUnderDirectory(componentPath, normalizedInstallLocation)) {
                          continue;
                        }

                        componentKey.DeleteValue(clientProductCode, false);
                        removed++;
                        AppendInstallerLogMessage(
                          logPath,
                          "Removed stale MSI component client " + clientProductCode
                          + " for component " + componentKeyName
                          + " pointing at " + componentPath + ".");
                      }
                    }

                    TryDeleteRegistrySubKeyIfEmpty(
                      hive,
                      view,
                      componentsPath,
                      componentKeyName,
                      null,
                      logPath);
                  }
                }
              }
            }
          } catch (Exception ex) {
            AppendInstallerLogMessage(
              logPath,
              "Unable to inspect stale MSI component clients in " + hive + " " + view + ": " + ex.Message);
          }
        }
      }

      if (removed > 0) {
        AppendInstallerLogMessage(
          logPath,
          "Removed " + removed + " stale MSI component client(s) under " + normalizedInstallLocation + " before uninstall.");
      }

      return removed;
    }

    private static void DeleteUserDataProductRegistrations(
      string packedProductCode,
      MsiRegistrationCleanupResult result,
      string logPath) {
      foreach (var hive in GetRegistryCleanupHives()) {
        foreach (var view in GetRegistryCleanupViews()) {
          try {
            using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (var userDataRoot = baseKey.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData", false)) {
              if (userDataRoot == null) {
                continue;
              }
              foreach (var sid in userDataRoot.GetSubKeyNames()) {
                DeleteRegistrySubKey(
                  hive,
                  view,
                  @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\" + sid + @"\Products",
                  packedProductCode,
                  "MSI UserData Products entry",
                  result,
                  logPath);
                DeleteRegistrySubKey(
                  hive,
                  view,
                  @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\" + sid + @"\Features",
                  packedProductCode,
                  "MSI UserData Features entry",
                  result,
                  logPath);
              }
            }
          } catch (Exception ex) {
            AddCleanupError(result, "Unable to inspect MSI UserData in " + hive + " " + view + ": " + ex.Message);
          }
        }
      }
    }

    private static void DeleteUpgradeCodeProductReferences(
      string packedProductCode,
      MsiRegistrationCleanupResult result,
      string logPath) {
      var roots = new[] {
        @"SOFTWARE\Classes\Installer\UpgradeCodes",
        @"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UpgradeCodes",
        @"SOFTWARE\Microsoft\Installer\UpgradeCodes"
      };
      foreach (var root in roots) {
        foreach (var hive in GetRegistryCleanupHives()) {
          foreach (var view in GetRegistryCleanupViews()) {
            try {
              using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
              using (var upgradeRoot = baseKey.OpenSubKey(root, true)) {
                if (upgradeRoot == null) {
                  continue;
                }
                foreach (var upgradeCodeKeyName in upgradeRoot.GetSubKeyNames()) {
                  using (var upgradeKey = upgradeRoot.OpenSubKey(upgradeCodeKeyName, true)) {
                    if (upgradeKey == null) {
                      continue;
                    }
                    if (!upgradeKey.GetValueNames().Contains(packedProductCode, StringComparer.OrdinalIgnoreCase)) {
                      continue;
                    }
                    upgradeKey.DeleteValue(packedProductCode, false);
                    result.RemovedItems++;
                    AppendInstallerLogMessage(
                      logPath,
                      "Removed MSI UpgradeCodes value " + packedProductCode + " from "
                      + hive + "\\" + root + "\\" + upgradeCodeKeyName + " (" + view + ").");
                  }

                  TryDeleteRegistrySubKeyIfEmpty(hive, view, root, upgradeCodeKeyName, result, logPath);
                }
              }
            } catch (Exception ex) {
              AddCleanupError(result, "Unable to inspect MSI UpgradeCodes in " + hive + "\\" + root + " (" + view + "): " + ex.Message);
            }
          }
        }
      }
    }

    private static void DeleteRegistrySubKeyAcrossViews(
      string parentPath,
      string subKeyName,
      string description,
      MsiRegistrationCleanupResult result,
      string logPath) {
      foreach (var hive in GetRegistryCleanupHives()) {
        foreach (var view in GetRegistryCleanupViews()) {
          DeleteRegistrySubKey(hive, view, parentPath, subKeyName, description, result, logPath);
        }
      }
    }

    private static void DeleteRegistrySubKey(
      RegistryHive hive,
      RegistryView view,
      string parentPath,
      string subKeyName,
      string description,
      MsiRegistrationCleanupResult result,
      string logPath) {
      if (string.IsNullOrWhiteSpace(parentPath) || string.IsNullOrWhiteSpace(subKeyName)) {
        return;
      }

      try {
        using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
        using (var parentKey = baseKey.OpenSubKey(parentPath, true)) {
          if (parentKey == null) {
            return;
          }
          if (!parentKey.GetSubKeyNames().Contains(subKeyName, StringComparer.OrdinalIgnoreCase)) {
            return;
          }
          parentKey.DeleteSubKeyTree(subKeyName, false);
          if (result != null) {
            result.RemovedItems++;
          }
          AppendInstallerLogMessage(
            logPath,
            "Removed " + description + " " + hive + "\\" + parentPath + "\\" + subKeyName + " (" + view + ").");
        }
      } catch (Exception ex) {
        AddCleanupError(
          result,
          "Unable to remove " + description + " " + hive + "\\" + parentPath + "\\" + subKeyName + " (" + view + "): " + ex.Message);
      }
    }

    private static void TryDeleteRegistrySubKeyIfEmpty(
      RegistryHive hive,
      RegistryView view,
      string parentPath,
      string subKeyName,
      MsiRegistrationCleanupResult result,
      string logPath) {
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
        using (var parentKey = baseKey.OpenSubKey(parentPath, true))
        using (var childKey = parentKey == null ? null : parentKey.OpenSubKey(subKeyName, false)) {
          if (parentKey == null || childKey == null) {
            return;
          }
          if (childKey.GetValueNames().Length > 0 || childKey.GetSubKeyNames().Length > 0) {
            return;
          }
          parentKey.DeleteSubKeyTree(subKeyName, false);
          if (result != null) {
            result.RemovedItems++;
          }
          AppendInstallerLogMessage(
            logPath,
            "Removed empty MSI UpgradeCodes key " + hive + "\\" + parentPath + "\\" + subKeyName + " (" + view + ").");
        }
      } catch {
      }
    }

    private static IEnumerable<RegistryHive> GetRegistryCleanupHives() {
      yield return RegistryHive.LocalMachine;
      yield return RegistryHive.CurrentUser;
    }

    private static IEnumerable<RegistryView> GetRegistryCleanupViews() {
      if (Environment.Is64BitOperatingSystem) {
        yield return RegistryView.Registry64;
        yield return RegistryView.Registry32;
      } else {
        yield return RegistryView.Default;
      }
    }

    private static void AddCleanupError(MsiRegistrationCleanupResult result, string message) {
      if (result == null || string.IsNullOrWhiteSpace(message)) {
        return;
      }
      if (result.Errors.Count < 10) {
        result.Errors.Add(message);
      }
    }

    private static string PackMsiGuid(string guidText) {
      Guid parsed;
      if (!Guid.TryParse(guidText, out parsed)) {
        return string.Empty;
      }

      var value = parsed.ToString("D").ToUpperInvariant();
      var parts = value.Split('-');
      if (parts.Length != 5) {
        return string.Empty;
      }

      return ReverseString(parts[0])
        + ReverseString(parts[1])
        + ReverseString(parts[2])
        + ReversePairs(parts[3])
        + ReversePairs(parts[4]);
    }

    private static string ReverseString(string value) {
      if (string.IsNullOrEmpty(value)) {
        return string.Empty;
      }
      var chars = value.ToCharArray();
      Array.Reverse(chars);
      return new string(chars);
    }

    private static string ReversePairs(string value) {
      if (string.IsNullOrEmpty(value)) {
        return string.Empty;
      }
      var builder = new StringBuilder(value.Length);
      for (var index = 0; index + 1 < value.Length; index += 2) {
        builder.Append(value[index + 1]);
        builder.Append(value[index]);
      }
      return builder.ToString();
    }

    private static bool TrySplitExecutableAndArguments(string commandLine, out string executablePath, out string arguments) {
      executablePath = string.Empty;
      arguments = string.Empty;
      var value = Environment.ExpandEnvironmentVariables(commandLine ?? string.Empty).Trim();
      if (value.Length == 0) {
        return false;
      }

      if (value.StartsWith("\"", StringComparison.Ordinal)) {
        var closingQuote = value.IndexOf('"', 1);
        if (closingQuote <= 1) {
          return false;
        }

        executablePath = value.Substring(1, closingQuote - 1).Trim();
        arguments = value.Substring(closingQuote + 1).Trim();
        return executablePath.Length > 0;
      }

      var exeIndex = value.IndexOf(".exe", StringComparison.OrdinalIgnoreCase);
      if (exeIndex > 0) {
        executablePath = value.Substring(0, exeIndex + 4).Trim();
        arguments = value.Substring(exeIndex + 4).Trim();
        return executablePath.Length > 0;
      }

      var firstSpace = value.IndexOfAny(new[] { ' ', '\t' });
      if (firstSpace < 0) {
        executablePath = value;
        return true;
      }

      executablePath = value.Substring(0, firstSpace).Trim();
      arguments = value.Substring(firstSpace + 1).Trim();
      return executablePath.Length > 0;
    }

    private static int RunUninstallCommand(InstalledProductInfo product, bool hiddenWindow, bool requestElevationIfNeeded) {
      var commandLine = BuildSilentUninstallCommand(product);
      if (string.IsNullOrWhiteSpace(commandLine)) {
        return 1;
      }

      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return 1;
      }

      if (product != null && !product.IsWindowsInstaller && IsNsisUninstaller(executablePath)
          && arguments.IndexOf("_?=", StringComparison.Ordinal) < 0) {
        // NSIS normally spawns a temporary copy and exits before removal is done.
        // Waiting for that launcher races the old file/service cleanup with MSI.
        // Run our own copy so the old uninstaller can delete its original file,
        // without scheduling the replacement uninstall.exe for deletion at reboot.
        var installDirectory = Path.GetDirectoryName(Path.GetFullPath(executablePath));
        var temporaryDirectory = Path.Combine(Path.GetTempPath(), "vibepollo_legacy_uninstall_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temporaryDirectory);
        var temporaryUninstaller = Path.Combine(temporaryDirectory, "uninstall.exe");
        try {
          File.Copy(executablePath, temporaryUninstaller);
          // NSIS requires _?= last and unquoted, including paths with spaces.
          return RunProcess(temporaryUninstaller, arguments + " _?=" + installDirectory, hiddenWindow, requestElevationIfNeeded);
        } finally {
          TryDeleteFile(temporaryUninstaller);
          try {
            Directory.Delete(temporaryDirectory);
          } catch {
          }
        }
      }

      return RunProcess(executablePath, arguments, hiddenWindow, requestElevationIfNeeded);
    }

    private static bool IsNsisUninstaller(string executablePath) {
      // NSIS firstheader is aligned to 512 bytes; require the uninstall flag
      // and all signature words so MSI, Inno, and other EXEs keep their commands.
      // https://github.com/kichik/nsis/blob/master/Source/exehead/fileform.h
      try {
        using (var reader = new BinaryReader(File.OpenRead(executablePath))) {
          for (long offset = 0; offset + 28 <= reader.BaseStream.Length; offset += 512) {
            reader.BaseStream.Position = offset;
            var flags = reader.ReadUInt32();
            if ((flags & 1) != 0 && (flags & ~15u) == 0
                && reader.ReadUInt32() == 0xDEADBEEF
                && reader.ReadUInt32() == 0x6C6C754E
                && reader.ReadUInt32() == 0x74666F73
                && reader.ReadUInt32() == 0x74736E49) {
              return true;
            }
          }
        }
      } catch (IOException) {
      } catch (UnauthorizedAccessException) {
      } catch (ArgumentException) {
      } catch (NotSupportedException) {
      }
      return false;
    }

    private static string BuildSilentUninstallCommand(InstalledProductInfo product) {
      var commandLine = string.IsNullOrWhiteSpace(product == null ? null : product.QuietUninstallString)
        ? (product == null ? string.Empty : product.UninstallString)
        : product.QuietUninstallString;
      if (string.IsNullOrWhiteSpace(commandLine)) {
        return string.Empty;
      }

      var normalized = commandLine.Trim();
      if (!string.IsNullOrWhiteSpace(product == null ? null : product.QuietUninstallString)) {
        return normalized;
      }
      if (CommandTargetsMsiexec(normalized)) {
        if (!HasCommandToken(normalized, "/qn") && !HasCommandToken(normalized, "/quiet")) {
          normalized += " /qn";
        }
        if (!HasCommandToken(normalized, "/norestart")) {
          normalized += " /norestart";
        }
        if (!ContainsPropertyAssignment(normalized, "REBOOT")) {
          normalized += " REBOOT=ReallySuppress";
        }
        if (!ContainsPropertyAssignment(normalized, "SUPPRESSMSGBOXES")) {
          normalized += " SUPPRESSMSGBOXES=1";
        }
        return normalized;
      }
      if (!HasQuietCommandSwitch(normalized)) {
        normalized += " /S";
      }
      return normalized;
    }

    private static bool HasQuietCommandSwitch(string commandLine) {
      return HasCommandToken(commandLine, "/s")
        || HasCommandToken(commandLine, "/silent")
        || HasCommandToken(commandLine, "/verysilent")
        || HasCommandToken(commandLine, "/quiet")
        || HasCommandToken(commandLine, "/qn");
    }

    private static bool HasCommandToken(string commandLine, string token) {
      var expanded = " " + Environment.ExpandEnvironmentVariables(commandLine ?? string.Empty).ToUpperInvariant() + " ";
      return expanded.IndexOf(" " + token.ToUpperInvariant() + " ", StringComparison.Ordinal) >= 0;
    }

    private static bool ContainsPropertyAssignment(string commandLine, string propertyName) {
      return Environment.ExpandEnvironmentVariables(commandLine ?? string.Empty)
        .IndexOf(propertyName + "=", StringComparison.OrdinalIgnoreCase) >= 0;
    }

    private static bool CommandTargetsMsiexec(string commandLine) {
      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return false;
      }

      return IsMsiexecExecutable(executablePath);
    }
    private static bool IsMsiexecExecutable(string executablePath) {
      if (string.IsNullOrWhiteSpace(executablePath)) {
        return false;
      }
      var fileName = Path.GetFileName(executablePath.Trim().Trim('"'));
      return string.Equals(fileName, "msiexec.exe", StringComparison.OrdinalIgnoreCase)
        || string.Equals(fileName, "msiexec", StringComparison.OrdinalIgnoreCase);
    }

    private static bool HasQuietUninstallSwitch(string uninstallArguments) {
      if (string.IsNullOrWhiteSpace(uninstallArguments)) {
        return false;
      }

      var tokens = uninstallArguments
        .Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries)
        .Select(token => token.Trim('"', '\''))
        .ToArray();
      return tokens.Any(token =>
        token.Equals("/quiet", StringComparison.OrdinalIgnoreCase) ||
        token.Equals("/qn", StringComparison.OrdinalIgnoreCase) ||
        token.Equals("/qb", StringComparison.OrdinalIgnoreCase) ||
        token.Equals("/passive", StringComparison.OrdinalIgnoreCase) ||
        token.Equals("/s", StringComparison.OrdinalIgnoreCase) ||
        token.Equals("/silent", StringComparison.OrdinalIgnoreCase));
    }

    // Pyrovision: a user's uninstall, with the user's choices (UninstallChoices). Before it, the
    // driver ownership records and whether another host is installed; after it, what is still
    // on the PC (FindUninstallLeftovers), which the done screen and the CLI list as "Kept".
    public static InstallerResult RunInteractiveUninstall(
      InstallerArguments arguments,
      UninstallChoices choices,
      bool allowSelfElevation = true) {
      choices = choices ?? UninstallChoices.Defaults();
      if (allowSelfElevation && !IsProcessElevated()) {
        return RunElevatedBootstrapperUninstall(arguments, choices);
      }

      SweepStaleInstallerRecoveryDirectories();

      var product = GetInstalledProducts(true).FirstOrDefault(item => item.Kind == InstalledProductKind.Vibepollo);
      var userSid = string.IsNullOrWhiteSpace(arguments.InternalUninstallUserSid)
        ? CurrentUserSid()
        : arguments.InternalUninstallUserSid;
      var before = TakeUninstallSnapshot(
        product == null || string.IsNullOrWhiteSpace(product.InstallLocation) ? DefaultInstallDirectory : product.InstallLocation,
        userSid);

      var uninstallResult = UninstallInstalledProducts(
        "uninstall",
        true,
        false,
        choices.RemoveSettings,
        choices.RemoveDisplayDriver,
        true,
        new[] { InstalledProductKind.Vibepollo },
        choices.RemoveGamepadDriver,
        choices);
      uninstallResult.Operation = InstallerOperation.Uninstall;
      if (uninstallResult.Succeeded) {
        if (choices.RemoveSettings) {
          TryRemoveSetupChoices(userSid);
        }
        if (choices.RemoveLogs) {
          TryRemoveOwnSetupLogs(uninstallResult.LogPath);
        }
        TryPruneEmptyPyrovisionKeys();
        uninstallResult.Leftovers = FindUninstallLeftovers(before, choices, uninstallResult.ExitCode, uninstallResult.LogPath);
        // This uninstall's own log: gone with the other logs, unless something couldn't be
        // removed (then it says why, and stays for a report; listed like the rest).
        if (choices.RemoveLogs && !string.IsNullOrWhiteSpace(uninstallResult.LogPath)) {
          if (uninstallResult.Leftovers.Any(item => item.Why.StartsWith(CouldNotRemove, StringComparison.Ordinal))) {
            uninstallResult.Leftovers.Add(new LeftoverItem {
              What = "this uninstall's log, " + uninstallResult.LogPath,
              Why = "kept because something couldn't be removed: it says why"
            });
          } else {
            TryDeleteFile(uninstallResult.LogPath);
          }
        }
      }
      return uninstallResult;
    }

    public static InstallerResult RunCli(InstallerArguments arguments) {
      InstallerResult result = null;
      try {
        result = RunCliCore(arguments);
      } finally {
        ClearDriverClaimNoteUnlessSucceeded(result);
      }
      return result;
    }

    private static InstallerResult RunCliCore(InstallerArguments arguments) {
      var cliArgs = new List<string>(arguments.ForwardedArguments);
      var hasOperation = cliArgs.Any(IsOperationSwitch);
      var installMsiPath = string.Empty;
      string injectedMsiPath = null;
      var recoveryDetails = new List<string>();

      SweepStaleInstallerRecoveryDirectories();

      if (!IsProcessElevated()
          && string.IsNullOrWhiteSpace(arguments.MsiPathOverride)
          && ShouldElevateCliForEmbeddedPayload(cliArgs, hasOperation)) {
        return RunElevatedBootstrapperCli(arguments);
      }

      try {
        if (!hasOperation) {
          installMsiPath = ResolveMsiPath(arguments.MsiPathOverride);
          injectedMsiPath = installMsiPath;
          cliArgs.Insert(0, installMsiPath);
          cliArgs.Insert(0, "/i");
        } else {
          injectedMsiPath = TryInjectDefaultMsi(cliArgs, arguments);
        }
      } catch (Exception ex) {
        return new InstallerResult {
          Operation = IsMsiUninstallOperation(cliArgs)
            ? InstallerOperation.Uninstall
            : InstallerOperation.Install,
          ExitCode = 1603,
          Message = "The installer could not resolve a valid MSI payload: " + ex.Message,
          Refusal = RefusalOf(ex)
        };
      }

      string operationTargetFailure;
      if (!TryNormalizeAndValidateMsiOperationTarget(
        cliArgs,
        out operationTargetFailure)) {
        return new InstallerResult {
          Operation = IsMsiUninstallOperation(cliArgs)
            ? InstallerOperation.Uninstall
            : InstallerOperation.Install,
          ExitCode = 1603,
          Message = operationTargetFailure
        };
      }
      var isInstallOperation = IsMsiInstallOperation(cliArgs);
      var isUninstallOperation = IsMsiUninstallOperation(cliArgs);
      if (isInstallOperation) {
        installMsiPath = GetMsiPathArgument(cliArgs) ?? string.Empty;
        var otherStreamHost = FindOtherInstalledStreamHost();
        if (otherStreamHost != null) {
          return BuildOtherStreamHostInstalledResult(otherStreamHost);
        }
      }
      var cliUninstallRecoveryProduct = isUninstallOperation
        ? TryResolveCliMsiUninstallRecoveryProduct(cliArgs)
        : null;
      if (!IsProcessElevated() && (isInstallOperation || isUninstallOperation)) {
        return RunElevatedBootstrapperCli(arguments, cliArgs);
      }

      if (!HasRestartBehavior(cliArgs)) {
        cliArgs.Add("/norestart");
      }
      if (!HasProperty(cliArgs, "REBOOT")) {
        cliArgs.Add("REBOOT=ReallySuppress");
      }
      if (!HasProperty(cliArgs, "SUPPRESSMSGBOXES")) {
        cliArgs.Add("SUPPRESSMSGBOXES=1");
      }
      // Pyrovision: always %ProgramFiles%\Pyrovision (the MSI sets it); a folder given on the
      // command line is refused, and the earlier install's folder is never passed on
      if (IsMsiInstallOperation(cliArgs) && HasProperty(cliArgs, "INSTALL_ROOT")) {
        return new InstallerResult {
          Operation = InstallerOperation.Install,
          ExitCode = 87,
          Message = "Pyrovision installs only in %ProgramFiles%\\Pyrovision: INSTALL_ROOT isn't accepted."
        };
      }
      PreserveCliVirtualDisplayDriverSelection(cliArgs);

      var logPath = TryGetMsiLogPath(cliArgs);
      if (!HasLogSwitch(cliArgs)) {
        logPath = BuildLogPath("cli");
        InsertMsiSwitchAfterOperation(cliArgs, "/l*v", logPath);
      }

      var uninstallCompetingProducts = ShouldPreUninstallCompetingProducts(cliArgs);
      if (isInstallOperation) {
        TryNoteDriverClaimForUpgrade();
      }
      var competingProductsRequireRestart = false;
      var vibeshineSourceRequiresRestart = false;
      StashedVibeshinePayload stashedPreviousPayload = null;
      if (uninstallCompetingProducts) {
        var uninstallCompetingProductsResult = UninstallCompetingProducts(
          "cli_remove_competing",
          arguments.IsCliQuietMode(),
          true);
        if (!uninstallCompetingProductsResult.Succeeded) {
          if (ShouldRerunCliElevatedForMsiRecovery(uninstallCompetingProductsResult, new[] { InstalledProductKind.Vibepollo })) {
            return RunElevatedBootstrapperCli(arguments);
          }
          string recoveryDetail;
          if (TryRepairBustedMsiRegistration(
            uninstallCompetingProductsResult,
            new[] { InstalledProductKind.Vibepollo },
            "CLI competing product pre-uninstall",
            out recoveryDetail)) {
            recoveryDetails.Add(recoveryDetail);
          } else {
            return new InstallerResult {
              Operation = InstallerOperation.Install,
              ExitCode = uninstallCompetingProductsResult.ExitCode,
              Message = BuildCompetingProductUninstallFailureMessage(uninstallCompetingProductsResult.Message),
              LogPath = uninstallCompetingProductsResult.LogPath
            };
          }
        }
        competingProductsRequireRestart = uninstallCompetingProductsResult.ExitCode == 3010;
      }

      // Pyrovision: no SKIP_REMOVE_CONFLICTING_PRODUCTS=1 here either: the competing
      // products removed above are only our own, so the MSI's block stays in force.

      if (ShouldPreUninstallVibeshineInstallSource(cliArgs)) {
        StashedVibeshinePayload downgradeStash;
        var uninstallDowngradeSourceResult = TryPreUninstallDowngradeSourceVersion(
          GetMsiPathArgument(cliArgs),
          "cli_remove_vibeshine_same_or_downgrade",
          arguments.IsCliQuietMode(),
          true,
          out downgradeStash);
        AdoptStashedPayload(ref stashedPreviousPayload, downgradeStash);
        if (uninstallDowngradeSourceResult != null) {
          if (!uninstallDowngradeSourceResult.Succeeded) {
            if (ShouldRerunCliElevatedForMsiRecovery(uninstallDowngradeSourceResult, new[] { InstalledProductKind.Vibeshine })) {
              return ApplyStashedPayloadRecovery(
                RunElevatedBootstrapperCli(arguments),
                stashedPreviousPayload,
                "cli_restore_previous");
            }
            string recoveryDetail;
            if (TryRepairBustedMsiRegistration(
              uninstallDowngradeSourceResult,
              new[] { InstalledProductKind.Vibeshine },
              "CLI same-version or downgrade source pre-uninstall",
              out recoveryDetail)) {
              recoveryDetails.Add(recoveryDetail);
            } else {
              return ApplyStashedPayloadRecovery(new InstallerResult {
                Operation = InstallerOperation.Install,
                ExitCode = uninstallDowngradeSourceResult.ExitCode,
                Message = BuildDowngradeSourcePreUninstallFailureMessage(uninstallDowngradeSourceResult.Message),
                LogPath = uninstallDowngradeSourceResult.LogPath
              }, stashedPreviousPayload, "cli_restore_previous");
            }
          }
          vibeshineSourceRequiresRestart |= uninstallDowngradeSourceResult.ExitCode == 3010;
        }
      }

      if (isInstallOperation && !string.IsNullOrWhiteSpace(installMsiPath)) {
        TryAppendSameProductReinstallProperties(cliArgs, installMsiPath);
      }

      AppendInstallerLogMessage(logPath, "Quiescing related services and helper processes before CLI MSI operation.");
      TryStopRelatedServicesAndProcesses(logPath);

      var registrationRecoveryProduct = isInstallOperation
        ? TryGetUnambiguousMsiRegistrationRecoveryProduct(InstalledProductKind.Vibepollo)
        : null;
      var exitCode = RunMsiexec(cliArgs, arguments.IsCliQuietMode(), true);
      if (isInstallOperation) {
        exitCode = RetryInstallWithSameProductReinstallIfNeeded(
          exitCode,
          cliArgs,
          installMsiPath,
          arguments.IsCliQuietMode(),
          true);
      }
      if (!string.IsNullOrWhiteSpace(injectedMsiPath)
          && ShouldRetryInstallWithFreshPayload(arguments, injectedMsiPath, new InstallerResult {
            Operation = isUninstallOperation ? InstallerOperation.Uninstall : InstallerOperation.Install,
            ExitCode = exitCode,
            LogPath = logPath
          })) {
        TryDeleteFile(injectedMsiPath);
        string refreshedMsiPath;
        try {
          refreshedMsiPath = ResolveMsiPath(null, true);
        } catch (Exception ex) {
          var refreshFailure = new InstallerResult {
            Operation = isUninstallOperation ? InstallerOperation.Uninstall : InstallerOperation.Install,
            ExitCode = 1603,
            Message = "The installer could not extract a fresh MSI payload: " + ex.Message,
            LogPath = logPath
          };
          AppendRecoveryDetails(refreshFailure, recoveryDetails);
          return ApplyStashedPayloadRecovery(
            refreshFailure,
            stashedPreviousPayload,
            "cli_restore_previous");
        }
        var retryArgs = new List<string>(cliArgs);
        ReplaceArgumentValue(retryArgs, injectedMsiPath, refreshedMsiPath);
        if (!string.IsNullOrWhiteSpace(logPath)) {
          var retryLogPath = BuildLogPath("cli_recovery");
          if (ReplaceArgumentValue(retryArgs, logPath, retryLogPath)) {
            logPath = retryLogPath;
          }
        }

        cliArgs = retryArgs;
        installMsiPath = refreshedMsiPath;
        injectedMsiPath = refreshedMsiPath;
        exitCode = RunMsiexec(cliArgs, arguments.IsCliQuietMode(), true);
        if (isInstallOperation) {
          exitCode = RetryInstallWithSameProductReinstallIfNeeded(
            exitCode,
            cliArgs,
            installMsiPath,
            arguments.IsCliQuietMode(),
            true);
        }
      }

      if (isUninstallOperation
          && cliUninstallRecoveryProduct != null
          && IsRecoverableMsiFirewallCleanupFailure(exitCode, logPath)) {
        var uninstallFailure = new InstallerResult {
          Operation = InstallerOperation.Uninstall,
          ExitCode = exitCode,
          LogPath = logPath
        };
        AttachMsiRegistrationRecoveryProduct(uninstallFailure, cliUninstallRecoveryProduct);
        if (ShouldRerunCliElevatedForMsiRecovery(uninstallFailure, MsiRegistrationRecoveryKinds)) {
          return ApplyStashedPayloadRecovery(
            RunElevatedBootstrapperCli(arguments),
            stashedPreviousPayload,
            "cli_restore_previous");
        }

        int retryExitCode;
        string retryLogPath;
        string recoveryDetail;
        StashedVibeshinePayload ignoredStashedPayload;
        if (TryRunFirewallTolerantUninstall(
          cliUninstallRecoveryProduct,
          cliArgs,
          logPath,
          "cli_uninstall_firewall_cleanup_recovery",
          arguments.IsCliQuietMode(),
          true,
          false,
          out retryExitCode,
          out retryLogPath,
          out recoveryDetail,
          out ignoredStashedPayload)) {
          exitCode = retryExitCode;
          logPath = retryLogPath;
          recoveryDetails.Add(recoveryDetail);
        }
      }

      if (isInstallOperation) {
        var repairFailure = new InstallerResult {
          Operation = InstallerOperation.Install,
          ExitCode = exitCode,
          LogPath = logPath
        };
        AttachMsiRegistrationRecoveryProduct(repairFailure, registrationRecoveryProduct);
        if (ShouldRerunCliElevatedForMsiRecovery(repairFailure, MsiRegistrationRecoveryKinds)) {
          return ApplyStashedPayloadRecovery(
            RunElevatedBootstrapperCli(arguments),
            stashedPreviousPayload,
            "cli_restore_previous");
        }
        bool firewallRecoveryRequiresRestart;
        string firewallRecoveryDetail;
        StashedVibeshinePayload firewallRecoveryStash;
        if (TryRecoverMsiFirewallCleanupFailure(
          repairFailure,
          MsiRegistrationRecoveryKinds,
          "CLI install upgrade",
          arguments.IsCliQuietMode(),
          true,
          out firewallRecoveryRequiresRestart,
          out firewallRecoveryDetail,
          out firewallRecoveryStash)) {
          AdoptStashedPayload(ref stashedPreviousPayload, firewallRecoveryStash);
          recoveryDetails.Add(firewallRecoveryDetail);
          vibeshineSourceRequiresRestart |= firewallRecoveryRequiresRestart;
          var retryArgs = new List<string>(cliArgs);
          if (!string.IsNullOrWhiteSpace(logPath)) {
            var retryLogPath = BuildLogPath("cli_firewall_cleanup_recovery");
            if (ReplaceArgumentValue(retryArgs, logPath, retryLogPath)) {
              logPath = retryLogPath;
            }
          }
          cliArgs = retryArgs;
          exitCode = RunMsiexec(cliArgs, arguments.IsCliQuietMode(), true);
          repairFailure = new InstallerResult {
            Operation = InstallerOperation.Install,
            ExitCode = exitCode,
            LogPath = logPath
          };
          AttachMsiRegistrationRecoveryProduct(repairFailure, registrationRecoveryProduct);
        }
        if (ShouldRepairBustedMsiRegistration(repairFailure, MsiRegistrationRecoveryKinds)) {
          if (ShouldRerunCliElevatedForMsiRecovery(repairFailure, MsiRegistrationRecoveryKinds)) {
            return ApplyStashedPayloadRecovery(
              RunElevatedBootstrapperCli(arguments),
              stashedPreviousPayload,
              "cli_restore_previous");
          }
          string recoveryDetail;
          if (TryRepairBustedMsiRegistration(
            repairFailure,
            MsiRegistrationRecoveryKinds,
            "CLI install upgrade",
            out recoveryDetail)) {
            recoveryDetails.Add(recoveryDetail);
            var retryArgs = new List<string>(cliArgs);
            if (!string.IsNullOrWhiteSpace(logPath)) {
              var retryLogPath = BuildLogPath("cli_registration_recovery");
              if (ReplaceArgumentValue(retryArgs, logPath, retryLogPath)) {
                logPath = retryLogPath;
              }
            }
            cliArgs = retryArgs;
            exitCode = RunMsiexec(cliArgs, arguments.IsCliQuietMode(), true);
          }
        }
      }
      if (exitCode == 0 && (competingProductsRequireRestart || vibeshineSourceRequiresRestart || InstallLogIndicatesDriverRebootRequired(logPath))) {
        exitCode = 3010;
      }
      if ((exitCode == 0 || exitCode == 3010) && isInstallOperation) {
        var installedMsiPath = GetMsiPathArgument(cliArgs);
        string validationFailure;
        if (!string.IsNullOrWhiteSpace(installedMsiPath)
            && !ValidatePayloadRegisteredAfterInstall(installedMsiPath, logPath, out validationFailure)) {
          AppendInstallerLogMessage(logPath, validationFailure);
          exitCode = 1603;
        }
      }
      if (exitCode != 0 && exitCode != 3010) {
        TryRecoverServiceStateAfterFailedInstall();
      }
      var cliResult = new InstallerResult {
        Operation = isUninstallOperation ? InstallerOperation.Uninstall : InstallerOperation.Install,
        ExitCode = exitCode,
        Message = BuildResultMessage("CLI operation", exitCode, logPath),
        LogPath = logPath
      };
      if (isInstallOperation) {
        // The VHF custom action is best-effort. Surface its own log markers in
        // direct /i and forwarded-msiexec use just as the interactive flow
        // does, without assuming which virtual-display option was chosen.
        var componentWarnings = CollectInstallComponentFailures(logPath, false);
        if (componentWarnings.Count > 0) {
          cliResult.Message += " Component warnings: " + string.Join(" ", componentWarnings);
        }
      }
      AppendRecoveryDetails(cliResult, recoveryDetails);
      return ApplyStashedPayloadRecovery(cliResult, stashedPreviousPayload, "cli_restore_previous");
    }

    // Pyrovision: only our own service (the preinstall migration cleanup is gone).
    private static readonly string[] PostInstallServiceNames = {
      "PyrovisionEngine"
    };

    private static void TryKillProcessesByName(string processName) {
      if (string.IsNullOrWhiteSpace(processName)) {
        return;
      }

      Process[] processes;
      try {
        processes = Process.GetProcessesByName(processName);
      } catch {
        return;
      }

      foreach (var process in processes) {
        try {
          if (process.HasExited || !IsOwnInstallProcess(process)) {
            continue;
          }
          process.Kill();
          process.WaitForExit(5000);
        } catch {
        } finally {
          process.Dispose();
        }
      }
    }

    private static void TryRunUtilityProcess(string executable, string arguments) {
      if (string.IsNullOrWhiteSpace(executable)) {
        return;
      }

      try {
        var startInfo = new ProcessStartInfo {
          FileName = executable,
          Arguments = arguments ?? string.Empty,
          UseShellExecute = false,
          CreateNoWindow = true,
          WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory
        };

        using (var process = Process.Start(startInfo)) {
          if (process == null) {
            return;
          }
          if (!process.WaitForExit(10000)) {
            try {
              process.Kill();
              process.WaitForExit(5000);
            } catch {
            }
          }
        }
      } catch {
      }
    }

    private static void TryStopServiceAndWait(string serviceName) {
      if (string.IsNullOrWhiteSpace(serviceName)) {
        return;
      }

      TryRunUtilityProcess("net.exe", "stop " + serviceName);
      WaitForServiceStateStopped(serviceName, TimeSpan.FromSeconds(15));
    }

    private static void TryRecoverServiceStateAfterFailedInstall() {
      foreach (var serviceName in PostInstallServiceNames) {
        TryStartServiceAndWait(serviceName);
      }
    }

    private static void TryStartServiceAndWait(string serviceName) {
      if (string.IsNullOrWhiteSpace(serviceName)) {
        return;
      }

      TryRunUtilityProcess("net.exe", "start " + serviceName);
      WaitForServiceStateRunning(serviceName, TimeSpan.FromSeconds(15));
    }

    private static void WaitForServiceStateStopped(string serviceName, TimeSpan timeout) {
      if (string.IsNullOrWhiteSpace(serviceName) || timeout <= TimeSpan.Zero) {
        return;
      }

      var deadline = DateTime.UtcNow + timeout;
      while (DateTime.UtcNow < deadline) {
        if (IsServiceStopped(serviceName)) {
          return;
        }
        System.Threading.Thread.Sleep(500);
      }
    }

    private static void WaitForServiceStateRunning(string serviceName, TimeSpan timeout) {
      if (string.IsNullOrWhiteSpace(serviceName) || timeout <= TimeSpan.Zero) {
        return;
      }

      var deadline = DateTime.UtcNow + timeout;
      while (DateTime.UtcNow < deadline) {
        if (IsServiceRunning(serviceName)) {
          return;
        }
        System.Threading.Thread.Sleep(500);
      }
    }

    private static bool IsServiceStopped(string serviceName) {
      try {
        var startInfo = new ProcessStartInfo {
          FileName = "sc.exe",
          Arguments = "query " + serviceName,
          UseShellExecute = false,
          CreateNoWindow = true,
          RedirectStandardOutput = true,
          RedirectStandardError = true,
          WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory
        };

        using (var process = Process.Start(startInfo)) {
          if (process == null) {
            return false;
          }
          var output = process.StandardOutput.ReadToEnd();
          process.WaitForExit(5000);
          return output.IndexOf("STATE", StringComparison.OrdinalIgnoreCase) >= 0 &&
                 output.IndexOf("STOPPED", StringComparison.OrdinalIgnoreCase) >= 0;
        }
      } catch {
        return false;
      }
    }

    private static bool IsServiceRunning(string serviceName) {
      try {
        var startInfo = new ProcessStartInfo {
          FileName = "sc.exe",
          Arguments = "query " + serviceName,
          UseShellExecute = false,
          CreateNoWindow = true,
          RedirectStandardOutput = true,
          RedirectStandardError = true,
          WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory
        };

        using (var process = Process.Start(startInfo)) {
          if (process == null) {
            return false;
          }
          var output = process.StandardOutput.ReadToEnd();
          process.WaitForExit(5000);
          return output.IndexOf("STATE", StringComparison.OrdinalIgnoreCase) >= 0 &&
                 output.IndexOf("RUNNING", StringComparison.OrdinalIgnoreCase) >= 0;
        }
      } catch {
        return false;
      }
    }

    private static void PreserveCliVirtualDisplayDriverSelection(List<string> cliArgs) {
      if (!IsMsiInstallOperation(cliArgs) || HasProperty(cliArgs, "INSTALL_VIRTUAL_DISPLAY_DRIVER")) {
        return;
      }

      bool useSunshineDriver;
      if (!TryReadCliSunshineVirtualDisplayDriverSelection(cliArgs, out useSunshineDriver)) {
        return;
      }

      cliArgs.Add("INSTALL_VIRTUAL_DISPLAY_DRIVER=" + (useSunshineDriver ? "1" : "0"));
    }

    private static bool IsMsiInstallOperation(List<string> cliArgs) {
      var operation = cliArgs == null ? null : cliArgs.FirstOrDefault(IsOperationSwitch);
      return string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)
        || string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase);
    }

    private static bool IsMsiUninstallOperation(List<string> cliArgs) {
      var operation = cliArgs == null ? null : cliArgs.FirstOrDefault(IsOperationSwitch);
      return string.Equals(operation, "/x", StringComparison.OrdinalIgnoreCase);
    }

    private static bool TryNormalizeAndValidateMsiOperationTarget(
      List<string> cliArgs,
      out string failureMessage) {
      failureMessage = string.Empty;
      if (cliArgs == null) {
        failureMessage = "The MSI operation arguments were not available.";
        return false;
      }

      var operationIndex = cliArgs.FindIndex(IsOperationSwitch);
      if (operationIndex < 0) {
        return true;
      }
      var operation = cliArgs[operationIndex];
      var isInstall = string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)
        || string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase);
      var isUninstall = string.Equals(operation, "/x", StringComparison.OrdinalIgnoreCase);
      if (!isInstall && !isUninstall) {
        return true;
      }
      if (operationIndex + 1 >= cliArgs.Count || LooksLikeSwitch(cliArgs[operationIndex + 1])) {
        failureMessage = "The MSI operation did not include a package or ProductCode target.";
        return false;
      }

      var candidate = (cliArgs[operationIndex + 1] ?? string.Empty).Trim().Trim('"');
      if (isUninstall && LooksLikeProductCode(NormalizeProductCode(candidate))) {
        return true;
      }

      string fullPath;
      try {
        fullPath = Path.GetFullPath(candidate);
      } catch (Exception ex) {
        failureMessage = "The MSI package path was invalid: " + ex.Message;
        return false;
      }
      if (!File.Exists(fullPath)) {
        failureMessage = "The MSI package was not found: " + fullPath;
        return false;
      }
      var payloadInfo = TryGetPayloadMsiInfo(fullPath);
      if (payloadInfo == null || !LooksLikeProductCode(payloadInfo.ProductCode)) {
        failureMessage = "The MSI package could not be opened or did not contain a valid ProductCode: " + fullPath;
        return false;
      }

      cliArgs[operationIndex + 1] = fullPath;
      return true;
    }

    private static InstalledProductInfo TryResolveCliMsiUninstallRecoveryProduct(List<string> cliArgs) {
      int targetIndex;
      string productCode;
      if (!TryResolveMsiUninstallTarget(cliArgs, out targetIndex, out productCode)) {
        return null;
      }

      var candidates = GetInstalledProducts(false)
        .Where(product =>
          product.IsWindowsInstaller
          && !product.IsPerUser
          && IsRecoveryKindAllowed(product.Kind, MsiRegistrationRecoveryKinds)
          && string.Equals(
            NormalizeProductCode(product.ProductCode),
            productCode,
            StringComparison.OrdinalIgnoreCase)
          && IsInstalledProductCode(product.ProductCode))
        .ToList();
      return candidates.Count == 1 ? candidates[0] : null;
    }

    private static bool CliInstallUsesSunshineVirtualDisplayDriver(List<string> cliArgs) {
      bool useSunshineDriver;
      return TryReadCliSunshineVirtualDisplayDriverSelection(cliArgs, out useSunshineDriver) && useSunshineDriver;
    }

    private static bool TryReadCliSunshineVirtualDisplayDriverSelection(List<string> cliArgs, out bool useSunshineDriver) {
      foreach (var installDirectory in ResolveCliInstallDirectoryCandidates(cliArgs)) {
        if (TryReadSunshineVirtualDisplayDriverEnabledInConfiguration(installDirectory, out useSunshineDriver)) {
          return true;
        }
      }

      useSunshineDriver = false;
      return false;
    }

    private static IEnumerable<string> ResolveCliInstallDirectoryCandidates(List<string> cliArgs) {
      var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
      var installRoot = GetPropertyValue(cliArgs, "INSTALL_ROOT");
      if (!string.IsNullOrWhiteSpace(installRoot)) {
        var normalizedInstallRoot = NormalizeDirectoryPath(installRoot);
        if (seen.Add(normalizedInstallRoot)) {
          yield return normalizedInstallRoot;
        }
      }

      foreach (var installedProduct in new[] {
        GetInstalledVibepolloProduct()
      }) {
        if (installedProduct == null || string.IsNullOrWhiteSpace(installedProduct.InstallLocation)) {
          continue;
        }

        var normalizedInstallLocation = NormalizeDirectoryPath(installedProduct.InstallLocation);
        if (seen.Add(normalizedInstallLocation)) {
          yield return normalizedInstallLocation;
        }
      }

      var defaultInstallDirectory = DefaultInstallDirectory;
      if (seen.Add(defaultInstallDirectory)) {
        yield return defaultInstallDirectory;
      }
    }

    private static bool ShouldElevateCliForEmbeddedPayload(IReadOnlyList<string> cliArgs, bool hasOperation) {
      if (!hasOperation) {
        return true;
      }
      if (cliArgs == null) {
        return false;
      }

      for (var index = 0; index < cliArgs.Count; index++) {
        var operation = cliArgs[index];
        if (!IsOperationSwitch(operation)) {
          continue;
        }
        if (!string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)
            && !string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase)
            && !string.Equals(operation, "/a", StringComparison.OrdinalIgnoreCase)
            && !string.Equals(operation, "/x", StringComparison.OrdinalIgnoreCase)) {
          return false;
        }

        return index + 1 >= cliArgs.Count || LooksLikeSwitch(cliArgs[index + 1]);
      }

      return false;
    }

    private static string BuildCompetingProductUninstallFailureMessage(string uninstallMessage) {
      var prefix = "Failed to uninstall the earlier Pyrovision before installing this one.";
      if (string.IsNullOrWhiteSpace(uninstallMessage)) {
        return prefix;
      }
      return prefix + " " + uninstallMessage;
    }

    private static string BuildDowngradeSourcePreUninstallFailureMessage(string uninstallMessage) {
      var prefix = "Failed to uninstall the installed version before starting this replacement."
        + " Downgrades and same-version replacements require uninstall/reinstall because MSI cannot safely order them from the numeric product version alone.";
      if (string.IsNullOrWhiteSpace(uninstallMessage)) {
        return prefix;
      }
      return prefix + " " + uninstallMessage;
    }

    private static bool ShouldRerunCliElevatedForMsiRecovery(
      InstallerResult failureResult,
      IReadOnlyCollection<InstalledProductKind> allowedKinds) {
      if (IsProcessElevated()) {
        return false;
      }

      if (failureResult != null
          && IsRecoverableMsiFirewallCleanupFailure(failureResult.ExitCode, failureResult.LogPath)) {
        return HasConcreteMsiRegistrationRecoveryProduct(failureResult, allowedKinds);
      }
      if (!ShouldRepairBustedMsiRegistration(failureResult, allowedKinds)) {
        return false;
      }
      return BuildMsiRegistrationRecoveryTargets(failureResult, allowedKinds).Count > 0;
    }

    private static string TryGetProductLocalPackagePath(string productCode) {
      var normalized = NormalizeProductCode(productCode);
      if (!LooksLikeProductCode(normalized)) {
        return null;
      }

      uint length = 1024;
      var buffer = new StringBuilder((int)length);
      var getCode = MsiGetProductInfo(normalized, "LocalPackage", buffer, ref length);
      if (getCode == MsiErrorMoreData) {
        length += 1;
        buffer = new StringBuilder((int)length);
        getCode = MsiGetProductInfo(normalized, "LocalPackage", buffer, ref length);
      }
      if (getCode != MsiErrorSuccess) {
        return null;
      }

      var localPackage = buffer.ToString();
      return string.IsNullOrWhiteSpace(localPackage) ? null : localPackage;
    }

    private static StashedVibeshinePayload TryStashInstalledProductPayload(
      InstalledProductInfo installedProduct,
      string logPhase) {
      string recoveryDirectory = null;
      try {
        if (installedProduct == null) {
          return null;
        }

        var localPackage = TryGetProductLocalPackagePath(installedProduct.ProductCode);
        if (string.IsNullOrWhiteSpace(localPackage) || !File.Exists(localPackage)) {
          return null;
        }

        string recoveryError;
        if (!TryCreateSecureInstallerRecoveryDirectory(out recoveryDirectory, out recoveryError)) {
          if (!string.IsNullOrWhiteSpace(recoveryDirectory)) {
            TryDeleteInstallerRecoveryDirectory(recoveryDirectory);
          }
          return null;
        }
        var stashPath = Path.Combine(recoveryDirectory, "previous_cached.msi");
        File.Copy(localPackage, stashPath, false);
        var stashedMsiInfo = TryGetPayloadMsiInfo(stashPath);
        if (stashedMsiInfo == null
            || !string.Equals(
              NormalizeProductCode(stashedMsiInfo.ProductCode),
              NormalizeProductCode(installedProduct.ProductCode),
              StringComparison.OrdinalIgnoreCase)) {
          TryDeleteInstallerRecoveryDirectory(recoveryDirectory);
          return null;
        }

        return new StashedVibeshinePayload {
          MsiPath = stashPath,
          ProductCode = NormalizeProductCode(installedProduct.ProductCode),
          InstallLocation = installedProduct.InstallLocation ?? string.Empty,
          RecoveryDirectory = recoveryDirectory
        };
      } catch {
        if (!string.IsNullOrWhiteSpace(recoveryDirectory)) {
          TryDeleteInstallerRecoveryDirectory(recoveryDirectory);
        }
        return null;
      }
    }

    private static InstallerResult BuildRollbackPreservationFailure(InstalledProductInfo installedProduct) {
      return new InstallerResult {
        Operation = InstallerOperation.Uninstall,
        ExitCode = 1603,
        Message = "The installer could not preserve an exact rollback copy of "
          + BuildProductDisplayName(installedProduct)
          + " before the required uninstall. The existing installation was left unchanged.",
        ProductCode = installedProduct == null ? string.Empty : (installedProduct.ProductCode ?? string.Empty),
        ProductDisplayName = installedProduct == null ? string.Empty : (installedProduct.DisplayName ?? string.Empty),
        ProductKind = installedProduct == null ? InstalledProductKind.Unknown : installedProduct.Kind
      };
    }

    private static void TryDeleteStashedPayload(StashedVibeshinePayload stashedPayload) {
      if (stashedPayload == null) {
        return;
      }
      if (!string.IsNullOrWhiteSpace(stashedPayload.RecoveryDirectory)) {
        TryDeleteInstallerRecoveryDirectory(stashedPayload.RecoveryDirectory);
      } else {
        TryDeleteFile(stashedPayload.MsiPath);
      }
    }

    private static void AdoptStashedPayload(
      ref StashedVibeshinePayload selectedPayload,
      StashedVibeshinePayload candidatePayload) {
      if (candidatePayload == null || object.ReferenceEquals(selectedPayload, candidatePayload)) {
        return;
      }
      if (selectedPayload == null) {
        selectedPayload = candidatePayload;
        return;
      }
      TryDeleteStashedPayload(candidatePayload);
    }

    private static string TryRestoreStashedVibeshinePayload(StashedVibeshinePayload stashedPayload, string logPhase) {
      if (stashedPayload == null || string.IsNullOrWhiteSpace(stashedPayload.MsiPath) || !File.Exists(stashedPayload.MsiPath)) {
        return null;
      }

      try {
        if (GetInstalledVibepolloProduct() != null || GetInstalledVibeshineProduct() != null) {
          // A product is still (or again) registered; leave it alone.
          return null;
        }

        var logPath = BuildLogPath(logPhase);
        var args = new List<string> {
          "/i",
          stashedPayload.MsiPath,
          "/qn",
          "/norestart",
          "/l*v",
          logPath,
          "SKIP_REMOVE_CONFLICTING_PRODUCTS=1",
          "REBOOT=ReallySuppress",
          "SUPPRESSMSGBOXES=1"
        };
        if (!string.IsNullOrWhiteSpace(stashedPayload.InstallLocation)) {
          args.Add(CreatePropertyArgument("INSTALL_ROOT", stashedPayload.InstallLocation));
        }

        AppendInstallerLogMessage(logPath, "Restoring previously installed version from stashed package: " + stashedPayload.MsiPath);
        var exitCode = RunMsiexec(args, true, false);
        if ((exitCode == 0 || exitCode == 3010) && (GetInstalledVibepolloProduct() != null || GetInstalledVibeshineProduct() != null)) {
          return "The previously installed version was automatically restored. Restore log: " + logPath;
        }

        return "Automatic restore of the previously installed version failed (exit code " + exitCode
          + "). The previous package was saved to: " + stashedPayload.MsiPath
          + " and can be run manually, but Windows Installer's cached package is not a complete standalone installer, so restoring the prior version may require the original installer source. Restore log: "
          + logPath;
      } catch (Exception ex) {
        return "Automatic restore of the previously installed version failed: " + ex.Message
          + " The previous package was saved to: " + stashedPayload.MsiPath
          + " and can be run manually, but Windows Installer's cached package is not a complete standalone installer, so restoring the prior version may require the original installer source.";
      }
    }

    private static InstallerResult ApplyStashedPayloadRecovery(
      InstallerResult installResult,
      StashedVibeshinePayload stashedPayload,
      string logPhase) {
      if (installResult == null || stashedPayload == null) {
        return installResult;
      }

      if (installResult.Succeeded) {
        if (!string.IsNullOrWhiteSpace(stashedPayload.RecoveryDirectory)) {
          TryDeleteInstallerRecoveryDirectory(stashedPayload.RecoveryDirectory);
        } else {
          TryDeleteFile(stashedPayload.MsiPath);
        }
        return installResult;
      }

      var restoreMessage = TryRestoreStashedVibeshinePayload(stashedPayload, logPhase);
      if (!string.IsNullOrWhiteSpace(restoreMessage)) {
        installResult.Message = string.IsNullOrWhiteSpace(installResult.Message)
          ? restoreMessage
          : installResult.Message.TrimEnd() + " " + restoreMessage;
      }
      var restoredVibepollo = GetInstalledVibepolloProduct();
      var restoredVibeshine = GetInstalledVibeshineProduct();
      var restoredExactProduct =
        (restoredVibepollo != null
          && string.Equals(
            NormalizeProductCode(restoredVibepollo.ProductCode),
            NormalizeProductCode(stashedPayload.ProductCode),
            StringComparison.OrdinalIgnoreCase))
        || (restoredVibeshine != null
          && string.Equals(
            NormalizeProductCode(restoredVibeshine.ProductCode),
            NormalizeProductCode(stashedPayload.ProductCode),
            StringComparison.OrdinalIgnoreCase));
      if (restoredExactProduct) {
        if (!string.IsNullOrWhiteSpace(stashedPayload.RecoveryDirectory)) {
          TryDeleteInstallerRecoveryDirectory(stashedPayload.RecoveryDirectory);
        } else {
          TryDeleteFile(stashedPayload.MsiPath);
        }
      }
      return installResult;
    }

    private static InstallerResult TryPreUninstallDowngradeSourceVersion(
      string msiPath,
      string logPhase,
      bool hiddenWindow,
      bool requestElevationIfNeeded,
      out StashedVibeshinePayload stashedPayload) {
      stashedPayload = null;
      var installedVibeshine = GetInstalledVibeshineProduct();
      if (!RequiresPreUninstallDowngradeWorkaround(installedVibeshine, msiPath)) {
        return null;
      }

      stashedPayload = TryStashInstalledProductPayload(installedVibeshine, logPhase + "_stash");
      if (stashedPayload == null) {
        return BuildRollbackPreservationFailure(installedVibeshine);
      }
      return UninstallInstalledProducts(
        logPhase,
        hiddenWindow,
        requestElevationIfNeeded,
        false,
        false,
        false,
        new[] { InstalledProductKind.Vibeshine });
    }

    private static bool RequiresPreUninstallDowngradeWorkaround(InstalledProductInfo installedProduct, string msiPath) {
      if (installedProduct == null || installedProduct.Kind != InstalledProductKind.Vibeshine || installedProduct.Version == null) {
        return false;
      }

      var payloadMsiInfo = TryGetPayloadMsiInfo(msiPath);
      if (payloadMsiInfo == null || payloadMsiInfo.Version == null) {
        return false;
      }

      if (PayloadSupportsTransactionalReplacement(payloadMsiInfo)) {
        // The payload authors MajorUpgrade AllowDowngrades="yes" with an
        // ordinal-encoded ProductVersion: same-version and downgrade
        // replacement runs inside the MSI transaction and rolls back to the
        // installed version if anything fails. A standalone pre-uninstall
        // would reintroduce the unprotected window where neither version is
        // installed, so it must be skipped.
        return false;
      }

      if (installedProduct.Version > payloadMsiInfo.Version) {
        return true;
      }

      return installedProduct.Version.CompareTo(payloadMsiInfo.Version) == 0
        && HasDifferentProductCode(installedProduct.ProductCode, payloadMsiInfo.ProductCode);
    }

    private static bool PayloadSupportsTransactionalReplacement(PayloadMsiInfo payloadMsiInfo) {
      // Set by VIBESHINE_TRANSACTIONAL_REPLACEMENT=1 in WIX.template.in; only
      // legacy payloads (which block downgrades and same-version installs)
      // lack it and still need the uninstall-then-install workaround.
      return payloadMsiInfo != null && payloadMsiInfo.SupportsTransactionalReplacement;
    }

    private static bool HasDifferentProductCode(string installedProductCode, string payloadProductCode) {
      var installed = NormalizeProductCode(installedProductCode);
      var payload = NormalizeProductCode(payloadProductCode);
      return LooksLikeProductCode(installed)
        && LooksLikeProductCode(payload)
        && !string.Equals(installed, payload, StringComparison.OrdinalIgnoreCase);
    }

    private static InstallerResult UninstallCompetingProducts(
      string logPhase,
      bool hiddenWindow,
      bool requestElevationIfNeeded) {
      // Pyrovision: only our own earlier install (kind Vibepollo, "Pyrovision") is
      // replaced here. A user's Apollo or Sunshine is never uninstalled, even if a future
      // change classified one again; the install is refused instead.
      var installedProducts = GetInstalledProductRegistrations(true)
        .Where(product => product.Kind == InstalledProductKind.Vibepollo)
        .GroupBy(BuildProductRegistrationIdentity, StringComparer.OrdinalIgnoreCase)
        .Select(MergeInstalledProductGroup)
        .ToList();
      if (installedProducts.Count == 0) {
        return new InstallerResult {
          Operation = InstallerOperation.Uninstall,
          ExitCode = 0,
          Message = "No earlier Pyrovision installation was found."
        };
      }

      var finalCode = 0;
      var lastLogPath = string.Empty;
      foreach (var product in installedProducts) {
        if (!CanUninstallProduct(product)) {
          // Stale ARP entry with no usable uninstall command — skip rather
          // than blocking installation over a leftover registry key.
          continue;
        }

        int code;
        string logPath = string.Empty;
        if (product.IsWindowsInstaller && !string.IsNullOrWhiteSpace(product.ProductCode)) {
          logPath = BuildLogPath(logPhase + "_remove");
          lastLogPath = logPath;
          var args = new List<string> {
            "/x",
            product.ProductCode,
            "/qn",
            "/norestart",
            "/l*v",
            logPath,
            "REBOOT=ReallySuppress",
            "SUPPRESSMSGBOXES=1"
          };
          // Preserve driver devices while replacing the application, including VHF root cleanup.
          // Pyrovision: and the settings, explicitly, whatever the MSI's defaults are.
          if (logPhase.StartsWith("install_", StringComparison.OrdinalIgnoreCase) || logPhase.StartsWith("cli_remove_", StringComparison.OrdinalIgnoreCase)) {
            args.AddRange(ReplacementUninstallProperties);
          }
          AppendInstallerLogMessage(logPath, "Quiescing related services and helper processes before MSI uninstall attempt.");
          TryStopRelatedServicesAndProcesses(logPath);
          CleanupStaleComponentClientsForInstallLocation(product.InstallLocation, logPath);
          code = RunMsiexec(args, hiddenWindow, requestElevationIfNeeded);
          if (IsRecoverableMsiFirewallCleanupFailure(code, logPath)) {
            int retryCode;
            string retryLogPath;
            string recoveryDetail;
            StashedVibeshinePayload ignoredStashedPayload;
            if (TryRunFirewallTolerantUninstall(
              product,
              args,
              logPath,
              logPhase + "_remove_firewall_cleanup_recovery",
              hiddenWindow,
              requestElevationIfNeeded,
              false,
              out retryCode,
              out retryLogPath,
              out recoveryDetail,
              out ignoredStashedPayload)) {
              code = retryCode;
              logPath = retryLogPath;
              lastLogPath = retryLogPath;
            }
          }
          if (code == 0 || code == 3010 || code == 1605) {
            CleanupCustomArpRegistration(product.InstallLocation, logPath);
            ScheduleSelfDeleteAndEmptyInstallRootCleanup(product.InstallLocation, logPath);
          }
        } else {
          // Never elevate non-MSI uninstall commands sourced from HKCU since
          // those registry values are user-writable and could be tampered with.
          var allowElevation = requestElevationIfNeeded && !product.IsPerUser;
          code = RunUninstallCommand(product, hiddenWindow, allowElevation);
        }

        if (code == 3010) {
          finalCode = 3010;
          continue;
        }
        if (code == 0 || code == 1605) {
          continue;
        }

        return new InstallerResult {
          Operation = InstallerOperation.Uninstall,
          ExitCode = code,
          Message = BuildProductUninstallFailureMessage(product, code, logPath),
          LogPath = logPath,
          ProductCode = product.ProductCode ?? string.Empty,
          ProductDisplayName = product.DisplayName ?? string.Empty,
          ProductKind = product.Kind
        };
      }

      return new InstallerResult {
        Operation = InstallerOperation.Uninstall,
        ExitCode = finalCode,
        Message = BuildResultMessage("Uninstall", finalCode, lastLogPath),
        LogPath = lastLogPath
      };
    }

    private static InstallerResult UninstallInstalledProducts(
      string logPhase,
      bool hiddenWindow,
      bool requestElevationIfNeeded,
      bool factoryResetAppData,
      bool removeVirtualDisplayDriver,
      bool failWhenMissing,
      IReadOnlyCollection<InstalledProductKind> uninstallKinds,
      bool removeVirtualGamepadDriver = false,
      UninstallChoices choices = null) {
      var kinds = uninstallKinds ?? Array.Empty<InstalledProductKind>();
      var installedProducts = GetInstalledProducts(true)
        .Where(product => kinds.Count == 0 || kinds.Contains(product.Kind))
        .ToList();
      if (installedProducts.Count == 0) {
        var missingMessage = "No matching installations were found.";
        if (kinds.Count == 1) {
          var singleKind = kinds.First();
          missingMessage = "No existing " + singleKind + " installation was found.";
        }
        return new InstallerResult {
          Operation = InstallerOperation.Uninstall,
          ExitCode = failWhenMissing ? 1605 : 0,
          Message = missingMessage
        };
      }

      var finalCode = 0;
      var lastLogPath = string.Empty;
      var cleanupWarnings = new List<string>();
      foreach (var product in installedProducts) {
        var logPath = BuildLogPath(logPhase + "_remove");
        lastLogPath = logPath;

        // Preserve driver devices and settings while replacing the application, including VHF
        // root cleanup (Pyrovision: the four properties explicitly, whatever the caller asked).
        var replacingProduct = logPhase.StartsWith("install_", StringComparison.OrdinalIgnoreCase)
          || logPhase.StartsWith("cli_remove_", StringComparison.OrdinalIgnoreCase);
        // A user's uninstall: every choice passed (UninstallChoices); a replacement keeps all.
        var userChoices = replacingProduct
          ? null
          : (choices ?? UninstallChoices.FromFlags(factoryResetAppData, removeVirtualDisplayDriver, removeVirtualGamepadDriver));
        var args = new List<string> {
          "/x",
          product.ProductCode,
          "/qn",
          "/norestart",
          "/l*v",
          logPath,
          "REBOOT=ReallySuppress",
          "SUPPRESSMSGBOXES=1"
        };
        if (replacingProduct) {
          args.AddRange(ReplacementUninstallProperties);
        } else {
          args.AddRange(userChoices.ToMsiProperties());
        }
        AppendInstallerLogMessage(logPath, "Quiescing related services and helper processes before MSI uninstall attempt.");
        TryStopRelatedServicesAndProcesses(logPath);
        CleanupStaleComponentClientsForInstallLocation(product.InstallLocation, logPath);

        var code = RunMsiexec(args, hiddenWindow, requestElevationIfNeeded);
        if (IsRecoverableMsiFirewallCleanupFailure(code, logPath)) {
          int retryCode;
          string retryLogPath;
          string recoveryDetail;
          StashedVibeshinePayload ignoredStashedPayload;
          if (TryRunFirewallTolerantUninstall(
            product,
            args,
            logPath,
            logPhase + "_remove_firewall_cleanup_recovery",
            hiddenWindow,
            requestElevationIfNeeded,
            false,
            out retryCode,
            out retryLogPath,
            out recoveryDetail,
            out ignoredStashedPayload)) {
            code = retryCode;
            logPath = retryLogPath;
            lastLogPath = retryLogPath;
          }
        }
        if (code == 0 && InstallLogIndicatesDriverRebootRequired(logPath)) {
          code = 3010;
        }
        cleanupWarnings.AddRange(CollectVirtualGamepadCleanupWarnings(logPath));
        if (code == 0 || code == 3010 || code == 1605) {
          CleanupCustomArpRegistration(product.InstallLocation, logPath);
          ScheduleSelfDeleteAndEmptyInstallRootCleanup(product.InstallLocation, logPath);
        }
        if (userChoices != null && (code == 0 || code == 3010 || code == 1605)) {
          TryRemoveKnownEngineData(product.InstallLocation, userChoices);
        }
        if (userChoices != null && userChoices.RemoveLogs && (code == 0 || code == 3010 || code == 1605)) {
          TryRemoveEmbeddedMsiCache(logPath);
        } else if (userChoices != null && (code == 0 || code == 3010 || code == 1605)) {
          // Logs kept: the caches stay, but their folders go when empty (track W, backlog: an
          // uninstall that kept everything left the empty ProgramData\Pyrovision folders)
          TryRemoveEmptyOwnCacheFolders();
        }
        if (code == 3010) {
          finalCode = 3010;
          continue;
        }
        if (code == 0 || code == 1605) {
          continue;
        }

        return new InstallerResult {
          Operation = InstallerOperation.Uninstall,
          ExitCode = code,
          Message = BuildResultMessage("Uninstall", code, logPath),
          LogPath = logPath,
          ProductCode = product.ProductCode ?? string.Empty,
          ProductDisplayName = product.DisplayName ?? string.Empty,
          ProductKind = product.Kind
        };
      }

      return new InstallerResult {
        Operation = InstallerOperation.Uninstall,
        ExitCode = finalCode,
        Message = BuildResultMessage("Uninstall", finalCode, lastLogPath)
          + (cleanupWarnings.Count == 0 ? string.Empty : " Component warnings: " + string.Join(" ", cleanupWarnings)),
        // Successful cleanup actions are intentionally best-effort so an MSI
        // uninstall is not rolled back by a stale PnP node. Keep the warning in
        // UserDetail as well as the machine-readable message: the WPF success
        // path displays UserDetail for both install and uninstall operations.
        UserDetail = cleanupWarnings.Count == 0 ? string.Empty : string.Join("\n", cleanupWarnings),
        LogPath = lastLogPath
      };
    }

    private static void CleanupCustomArpRegistration(string installLocation, string logPath) {
      var normalizedInstallLocation = NormalizePath(installLocation);
      if (string.IsNullOrWhiteSpace(normalizedInstallLocation)) {
        return;
      }

      foreach (var hive in GetRegistryCleanupHives()) {
        foreach (var view in GetRegistryCleanupViews()) {
          try {
            using (var baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (var uninstallRoot = baseKey.OpenSubKey(
              @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
              true)) {
              if (uninstallRoot == null || !uninstallRoot.GetSubKeyNames().Contains("Vibeshine", StringComparer.OrdinalIgnoreCase)) {
                continue;
              }

              using (var vibeshineKey = uninstallRoot.OpenSubKey("Vibeshine", false)) {
                if (vibeshineKey == null) {
                  continue;
                }

                var displayName = Convert.ToString(vibeshineKey.GetValue("DisplayName")) ?? string.Empty;
                var keyInstallLocation = Convert.ToString(vibeshineKey.GetValue("InstallLocation")) ?? string.Empty;
                var uninstallString = Convert.ToString(vibeshineKey.GetValue("UninstallString")) ?? string.Empty;
                var quietUninstallString = Convert.ToString(vibeshineKey.GetValue("QuietUninstallString")) ?? string.Empty;
                var matchesInstallLocation =
                  PathIsUnderDirectory(keyInstallLocation, normalizedInstallLocation)
                  || CommandReferencesInstallLocation(uninstallString, normalizedInstallLocation)
                  || CommandReferencesInstallLocation(quietUninstallString, normalizedInstallLocation);
                if (!displayName.StartsWith("Vibeshine", StringComparison.OrdinalIgnoreCase) || !matchesInstallLocation) {
                  continue;
                }
              }

              uninstallRoot.DeleteSubKeyTree("Vibeshine", false);
              AppendInstallerLogMessage(
                logPath,
                "Removed orphan Vibeshine ARP uninstall entry from " + hive
                + @"\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Vibeshine (" + view + ").");
            }
          } catch (Exception ex) {
            AppendInstallerLogMessage(
              logPath,
              "Unable to remove orphan Vibeshine ARP uninstall entry in " + hive + " " + view + ": " + ex.Message);
          }
        }
      }
    }

    private static bool CommandReferencesInstallLocation(string commandLine, string installLocation) {
      string executablePath;
      string arguments;
      if (!TrySplitExecutableAndArguments(commandLine, out executablePath, out arguments)) {
        return false;
      }
      return PathIsUnderDirectory(executablePath, installLocation);
    }

    private static void ScheduleSelfDeleteAndEmptyInstallRootCleanup(string installLocation, string logPath) {
      var normalizedInstallLocation = NormalizePath(installLocation);
      var executablePath = NormalizePath(Assembly.GetExecutingAssembly().Location);
      if (string.IsNullOrWhiteSpace(normalizedInstallLocation)
          || string.IsNullOrWhiteSpace(executablePath)
          || !PathIsUnderDirectory(executablePath, normalizedInstallLocation)
          || !string.Equals(Path.GetFileName(executablePath), "uninstall.exe", StringComparison.OrdinalIgnoreCase)) {
        return;
      }

      try {
        var cmdPath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "cmd.exe");
        var command = "ping 127.0.0.1 -n 3 > nul"
          + " & del /F /Q " + QuoteForCmd(executablePath) + " > nul 2> nul"
          + " & rd " + QuoteForCmd(normalizedInstallLocation) + " 2> nul";
        Process.Start(new ProcessStartInfo {
          FileName = cmdPath,
          Arguments = "/D /C " + command,
          UseShellExecute = false,
          CreateNoWindow = true,
          WindowStyle = ProcessWindowStyle.Hidden
        });
        AppendInstallerLogMessage(logPath, "Scheduled uninstall.exe self-delete and empty install root cleanup.");
      } catch (Exception ex) {
        AppendInstallerLogMessage(logPath, "Unable to schedule uninstall.exe self-delete: " + ex.Message);
      }
    }

    private static string QuoteForCmd(string value) {
      return "\"" + (value ?? string.Empty).Replace("\"", string.Empty) + "\"";
    }

    // Pyrovision: the engine's files in its config folder (and directly in the install folder,
    // where older versions kept them), by kind, the same names factory-reset-appdata.ps1 removes.
    // Only these names: anything else someone put there stays, and the done screen lists it.
    internal static readonly string[] EngineSettingsNames = {
      "apps.json", "engine.conf", "sunshine.conf", "sunshine_state.json", "sunshine_state.json.bak",
      "vibeshine_state.json", "vibeshine_state.json.bak", "credentials", "covers"
    };
    internal static readonly string[] EngineLogNames = {
      "logs", "engine.log", "engine.log.backup", "sunshine.log", "sunshine.log.backup", "sunshine_playnite.log",
      "vibepollo.log", "vibepollo.log.old"
    };
    internal static readonly string[] EngineRuntimeNames = {
      "virtual_display_cache.json", "nvprefs_undo.json", "session_history", "pyrovision-control.json",
      "pyrovision_display_restore_owed", "pyrovision_desk_sink", "steam_audio_visibility_recovery.txt"
    };
    // ProgramData\Pyrovision (and the display helper's folder in a profile): crash recovery.
    internal static readonly string[] CrashRecoveryNames = {
      "nvprefs_undo.json", "nvcp_overrides.json", "rtss_overrides.json", "display_golden_restore.json",
      "display_golden_restore_status.json", "display_session_current.json", "display_session_previous.json",
      "vibeshine_state.json"
    };

    // After the MSI: what an older MSI (or a failed script) left of the chosen kinds.
    private static void TryRemoveKnownEngineData(string installLocation, UninstallChoices choices) {
      if (string.IsNullOrWhiteSpace(installLocation) || choices == null) {
        return;
      }

      try {
        var root = Path.GetFullPath(installLocation.Trim().Trim('"'));
        if (!IsSafeInstallRootForFactoryReset(root)) {
          return;
        }

        var knownItems = new List<string>();
        if (choices.RemoveSettings) {
          knownItems.AddRange(EngineSettingsNames);
        }
        if (choices.RemoveLogs) {
          knownItems.AddRange(EngineLogNames);
        }
        if (choices.RemoveAppData) {
          knownItems.AddRange(EngineRuntimeNames);
        }

        var config = Path.Combine(root, "config");
        foreach (var item in knownItems) {
          TryDeleteKnownPath(Path.Combine(config, item));
        }
        foreach (var item in knownItems) {
          TryDeleteKnownPath(Path.Combine(root, item));
        }
        TryDeleteDirectoryIfEmpty(config);
      } catch {
        // Best-effort. MSI-owned files are still removed by Windows Installer, and files
        // someone else put there are preserved (and listed by FindUninstallLeftovers).
      }
    }

    private static bool IsSafeInstallRootForFactoryReset(string root) {
      if (string.IsNullOrWhiteSpace(root) || !Directory.Exists(root)) {
        return false;
      }

      var fullRoot = Path.GetFullPath(root).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      var pathRoot = Path.GetPathRoot(fullRoot);
      if (string.IsNullOrWhiteSpace(fullRoot)
          || string.Equals(
            fullRoot,
            (pathRoot ?? string.Empty).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
            StringComparison.OrdinalIgnoreCase)) {
        return false;
      }

      var sentinelFiles = new[] {
        Path.Combine(fullRoot, "pyrovision-engine.exe"),
        Path.Combine(fullRoot, "sunshine.exe"),
        Path.Combine(fullRoot, "uninstall.exe"),
        Path.Combine(fullRoot, "scripts", "factory-reset-appdata.ps1")
      };
      return sentinelFiles.Any(File.Exists);
    }

    // Never through a link: a link (or junction) is removed as itself, and a folder is emptied
    // one entry at a time the same way.
    private static void TryDeleteKnownPath(string path) {
      try {
        if (string.IsNullOrWhiteSpace(path)) {
          return;
        }
        DeleteWithoutFollowingLinks(path);
      } catch {
      }
    }

    private static void DeleteWithoutFollowingLinks(string path) {
      FileAttributes attributes;
      try {
        attributes = File.GetAttributes(path);
      } catch {
        return;
      }
      if ((attributes & FileAttributes.ReparsePoint) != 0) {
        if ((attributes & FileAttributes.Directory) != 0) {
          Directory.Delete(path, false);
        } else {
          File.Delete(path);
        }
        return;
      }
      if ((attributes & FileAttributes.Directory) != 0) {
        foreach (var entry in Directory.GetFileSystemEntries(path)) {
          DeleteWithoutFollowingLinks(entry);
        }
        Directory.Delete(path, false);
        return;
      }
      if ((attributes & FileAttributes.ReadOnly) != 0) {
        File.SetAttributes(path, attributes & ~FileAttributes.ReadOnly);
      }
      File.Delete(path);
    }

    private static void TryDeleteDirectoryIfEmpty(string path) {
      try {
        if (string.IsNullOrWhiteSpace(path) || !Directory.Exists(path)) {
          return;
        }
        if (!Directory.EnumerateFileSystemEntries(path).Any()) {
          Directory.Delete(path, false);
        }
      } catch {
      }
    }

    private static string BuildProductDisplayName(InstalledProductInfo product) {
      if (product == null || string.IsNullOrWhiteSpace(product.DisplayName)) {
        return "the conflicting product";
      }
      return product.DisplayName.Trim();
    }

    private static string BuildProductUninstallFailureMessage(InstalledProductInfo product, int exitCode, string logPath) {
      var message = "Failed to uninstall " + BuildProductDisplayName(product) + ".";
      if (!string.IsNullOrWhiteSpace(logPath)) {
        message += " MSI log: " + logPath;
      } else {
        message += " Exit code: " + exitCode + ".";
      }
      return message;
    }

    private static string ResolveMsiPath(string overridePath, bool forceFreshExtract = false) {
      if (!string.IsNullOrWhiteSpace(overridePath)) {
        var explicitPath = Path.GetFullPath(overridePath);
        if (!File.Exists(explicitPath)) {
          throw new FileNotFoundException("Specified MSI payload was not found.", explicitPath);
        }
        return ValidateResolvedMsiPayload(explicitPath);
      }

      // Pyrovision: the embedded payload only. Upstream fell back to the newest *.msi next to
      // the EXE, which any file dropped in a Downloads folder could be.
      return ValidateResolvedMsiPayload(ExtractEmbeddedMsi(forceFreshExtract));
    }

    private static string ValidateResolvedMsiPayload(string msiPath) {
      var payloadInfo = TryGetPayloadMsiInfo(msiPath);
      if (payloadInfo == null || !LooksLikeProductCode(payloadInfo.ProductCode)) {
        throw new InvalidDataException(
          "The MSI payload could not be opened or did not contain a valid ProductCode: " + msiPath);
      }
      return msiPath;
    }

    private static string ExtractEmbeddedMsi(bool forceFreshExtract = false) {
      using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("Payload.msi")) {
        if (stream == null) {
          throw new InvalidOperationException(
            "No MSI payload was found. The installer may be corrupted.\n\n"
            + "Try downloading the installer again, "
            + "or use the --msi option to specify a payload manually.");
        }

        var versionToken = ComputeStreamSha256Hex(stream);
        var extractDirectory = BuildEmbeddedMsiExtractDirectory(versionToken, forceFreshExtract);
        CreateEmbeddedMsiExtractDirectory(extractDirectory);

        var msiPath = Path.Combine(extractDirectory, "Pyrovision.msi");
        var shouldWrite = forceFreshExtract
          || !File.Exists(msiPath)
          || new FileInfo(msiPath).Length != stream.Length
          || !FileHashMatches(msiPath, versionToken);
        if (shouldWrite) {
          WriteStreamAtomically(stream, msiPath);
        }

        if (!WaitForMsiPackageAvailability(msiPath, 12, 250)) {
          if (!forceFreshExtract) {
            TryDeleteFile(msiPath);
            return ExtractEmbeddedMsi(true);
          }

          throw new InvalidOperationException(
            "The extracted MSI payload could not be opened by Windows Installer.\n\n"
            + "The bootstrapper removed the stale payload and re-extracted a fresh copy, "
            + "but Windows still could not open it.");
        }

        return msiPath;
      }
    }

    // Pyrovision: elevated, the MSI is written to a new folder each time, made with a protected
    // access list (SYSTEM and Administrators only), under ProgramData\Pyrovision\InstallerCache,
    // whose two folders must be real folders owned by SYSTEM or Administrators (a folder someone
    // made there first is refused, never used) and get the same list. Through one handle (review
    // of track W, M1: by path, a junction swapped in between the look, the owner and the new list
    // let the elevated setup rewrite the list of any folder Administrators own):
    // SafeFs.SecureAdminFolder opens the folder from ProgramData's handle without following a link
    // (making it with the list when it isn't there), and on that same handle checks it and sets
    // the list (SetSecurityInfo).
    internal static void EnsureAdminOwnedDirectory(string path) {
      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      var descriptor = BuildInstallerRecoveryDirectorySecurity().GetSecurityDescriptorBinaryForm();
      var refused = global::Pyrovision.SafeFs.SecureAdminFolder(programData, path, descriptor);
      if (refused == global::Pyrovision.SafeFs.RefusedLink) {
        throw new SetupRefusedException(path + " is a link, not a folder. Delete it, then run the setup again.");
      }
      if (refused != null) {
        throw new SetupRefusedException(path + " belongs to another account. Delete it, then run the setup again.");
      }
    }

    private static void CreateEmbeddedMsiExtractDirectory(string extractDirectory) {
      if (!IsProcessElevated()) {
        Directory.CreateDirectory(extractDirectory);
        return;
      }
      var cacheRoot = GetEmbeddedMsiExtractRoot();
      EnsureAdminOwnedDirectory(Path.GetDirectoryName(cacheRoot));
      EnsureAdminOwnedDirectory(cacheRoot);
      if (Directory.Exists(extractDirectory)) {
        throw new InvalidOperationException(extractDirectory + " already exists.");
      }
      var info = new DirectoryInfo(extractDirectory);
      info.Create(BuildInstallerRecoveryDirectorySecurity());
      info.SetAccessControl(BuildInstallerRecoveryDirectorySecurity());
    }

    private static string BuildEmbeddedMsiExtractDirectory(string versionToken, bool forceFreshExtract) {
      if (IsProcessElevated()) {
        // Always a new name: never a folder that was there before
        return Path.Combine(GetEmbeddedMsiExtractRoot(), versionToken + "_" + Guid.NewGuid().ToString("N"));
      }
      var root = Path.Combine(GetEmbeddedMsiExtractRoot(), versionToken);
      if (!forceFreshExtract) {
        return root;
      }

      return Path.Combine(root, "recovery_" + Guid.NewGuid().ToString("N"));
    }

    private static string GetEmbeddedMsiExtractRoot() {
      // Windows Installer may run in the service context and fail to read per-user temp payloads.
      if (IsProcessElevated()) {
        var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
        if (!string.IsNullOrWhiteSpace(programData)) {
          return Path.Combine(programData, "Pyrovision", "InstallerCache");
        }
      }

      return Path.Combine(Path.GetTempPath(), "PyrovisionInstaller");
    }

    // Pyrovision: the properties of an msiexec /x that replaces our earlier install (an upgrade
    // step, never a user's uninstall): drivers, gamepad package and settings all stay.
    internal static readonly string[] ReplacementUninstallProperties = {
      "UPGRADINGPRODUCTCODE=1",
      "FACTORYRESET=0",
      "REMOVEVIRTUALDISPLAYDRIVER=0",
      "REMOVEVIRTUALGAMEPADDRIVER=0",
      "REMOVELOGS=0",
      "REMOVESTARTATLOGIN=0",
      "REMOVEAPPDATA=0"
    };

    // ---- Pyrovision: what an uninstall leaves (owner decision 2026-11-08) --------------------
    // Nothing stays on the PC without the user seeing it: the done screen (and the CLI) lists
    // everything of ours still there after the uninstall, and why. The facts come from what the
    // uninstall did: the driver ownership records (driver-ownership.ps1) and whether another
    // host is installed, read before it (TakeUninstallSnapshot); existence checks after it
    // (FindUninstallLeftovers), never from the toggles alone.

    internal const string CouldNotRemove = "couldn't be removed";

    internal sealed class OwnedDriver {
      public string Record;
      public string Inf;
      public string What;
      public string CertRecord;
      public string CertThumbprint;
      public bool Display;
    }

    // driver-ownership.ps1's records: the record name, the package's INF in the driver store, and
    // the pinned certificate the driver scripts trust.
    internal static readonly OwnedDriver[] OwnedDrivers = {
      new OwnedDriver {
        Record = "SunshineVirtualDisplay", Inf = "SunshineVirtualDisplayDriver.inf", What = "display driver",
        CertRecord = "SunshineVirtualDisplayCert", CertThumbprint = "37E100B2B382866FA7CE04EE33FE53DF53AEDC6D", Display = true
      },
      new OwnedDriver {
        Record = "SudoVDA", Inf = "SudoVDA.inf", What = "fallback display driver (SudoVDA)",
        CertRecord = "SudoVDACert", CertThumbprint = "3C918FC73525AD8B1521B6DB26B71F694277CC49", Display = true
      },
      new OwnedDriver { Record = "VhfGamepad", Inf = "PyrovisionVhfGamepad.inf", What = "gamepad driver", Display = false }
    };
    // usbip-win2: installed only when asked for, shared, never removed.
    private static readonly string[] UsbIpInfs = { "usbip2_ude.inf", "usbip2_filter.inf" };
    // Our firewall rules, current and older names (host app core/src/platform/win_firewall.rs).
    private static readonly string[] OwnFirewallRuleNames = {
      "Pyrovision stream TCP", "Pyrovision stream UDP", "Pyrovision Host link", "Pyrovision Host discovery",
      "PyrovisionEngine", "Pyrovision TCP", "Pyrovision UDP", "Pyrovision Engine (Private)", "Pyrovision Engine (Domain)",
      "Pyrovision Engine Service (Private)", "Pyrovision Engine Service (Domain)"
    };
    // Start at login: the logon task and the Run values (pyrovision-app.ps1).
    private const string StartAtLoginName = "Pyrovision Host";
    // The display helper's restore task (upstream's name; ours only when it starts our program).
    private const string DisplayRestoreTaskName = "VibepolloDisplayRestore";
    // The app's files in a profile, by kind (pyrovision-app.ps1 -Action RemoveUserData).
    private static readonly string[] AppSettingsFiles = {
      @"AppData\Roaming\Pyrovision\host.json", @"AppData\Roaming\Pyrovision\host.json.tmp", @"AppData\Roaming\Pyrovision\app-icons",
      @"AppData\Roaming\Pyrovision\link-identity.key", @"AppData\Roaming\Pyrovision\link-identity.key.tmp"
    };
    // The display and capture helpers' logs as SYSTEM (systemprofile's Roaming\Pyrovision), single-file
    // and per session in logs\ (logging.cpp: <label>.log, rolled over to <label>.log.N);
    // factory-reset-appdata.ps1's $helperLogNames, in both.
    private static readonly string[] HelperLogNames = {
      "sunshine_display_helper*.log", "sunshine_display_helper*.log.*", "sunshine_wgc_helper*.log",
      "sunshine_wgc_helper*.log.*", @"logs\sunshine_display_helper*.log", @"logs\sunshine_display_helper*.log.*",
      @"logs\sunshine_wgc_helper*.log", @"logs\sunshine_wgc_helper*.log.*"
    };
    private static readonly string[] AppLogFiles = {
      @"AppData\Local\Pyrovision\host.log", @"AppData\Local\Pyrovision\host.log.1", @"AppData\Local\Pyrovision\reports",
      @"AppData\Local\Pyrovision\crash", @"AppData\Roaming\Pyrovision\sunshine_display_helper*.log",
      @"AppData\Roaming\Pyrovision\sunshine_display_helper*.log.*", @"AppData\Roaming\Pyrovision\sunshine_wgc_helper*.log",
      @"AppData\Roaming\Pyrovision\sunshine_wgc_helper*.log.*", @"AppData\Roaming\Pyrovision\logs\sunshine_display_helper*.log",
      @"AppData\Roaming\Pyrovision\logs\sunshine_display_helper*.log.*", @"AppData\Roaming\Pyrovision\logs\sunshine_wgc_helper*.log",
      @"AppData\Roaming\Pyrovision\logs\sunshine_wgc_helper*.log.*", @"AppData\Local\Temp\PyrovisionInstaller",
      @"AppData\Local\Temp\PyrovisionEngineInstaller"
    };
    private static readonly string[] AppDataFiles = {
      @"AppData\Local\Pyrovision\sessions.jsonl", @"AppData\Local\Pyrovision\sessions.jsonl.*.tmp",
      @"AppData\Local\Pyrovision\vdisplay.json", @"AppData\Local\Pyrovision\vdisplay.json.tmp",
      @"AppData\Local\Pyrovision\desktop-since.json", @"AppData\Local\Pyrovision\update-manifest.json",
      @"AppData\Local\Pyrovision\update-manifest.json.minisig", @"AppData\Local\Pyrovision\.update-manifest.json.tmp",
      @"AppData\Local\Pyrovision\.update-manifest.json.minisig.tmp", @"AppData\Roaming\app.pyrovision.host",
      @"AppData\Local\app.pyrovision.host"
    };
    private static readonly string[] AppFolders = {
      @"AppData\Roaming\Pyrovision", @"AppData\Local\Pyrovision", @"AppData\Roaming\app.pyrovision.host", @"AppData\Local\app.pyrovision.host"
    };

    internal sealed class UninstallSnapshot {
      public bool Recorded;
      public HashSet<string> Owned = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
      public string OtherHost;
      public string InstallLocation;
      public string UserSid;
    }

    // Before the uninstall: which drivers and certificates the records say are ours, whether this
    // PC has records at all, and another host.
    internal static UninstallSnapshot TakeUninstallSnapshot(string installLocation, string userSid) {
      var snapshot = new UninstallSnapshot { InstallLocation = installLocation, UserSid = userSid };
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var key = baseKey.OpenSubKey(DriverOwnershipKeyPath, false)) {
          if (key != null) {
            snapshot.Recorded = Convert.ToString(key.GetValue("Recorded")) == "1";
            foreach (var driver in OwnedDrivers) {
              foreach (var name in new[] { driver.Record, driver.CertRecord }) {
                if (name != null && Convert.ToString(key.GetValue(name)) == "1") {
                  snapshot.Owned.Add(name);
                }
              }
            }
          }
        }
      } catch {
      }
      snapshot.OtherHost = FindOtherInstalledStreamHost();
      return snapshot;
    }

    // For the uninstall screen: a display (or gamepad) driver on this PC, and why it stays
    // whatever is chosen (not ours, or another host is installed); null when it can go.
    internal sealed class DriverChoiceState {
      public bool Present;
      public string KeptBecause;
    }

    internal static DriverChoiceState GetDriverChoiceState(bool display) {
      var state = new DriverChoiceState();
      try {
        var snapshot = TakeUninstallSnapshot(null, null);
        var ours = false;
        foreach (var driver in OwnedDrivers.Where(item => item.Display == display)) {
          if (!DriverPackagePresent(driver.Inf)) {
            continue;
          }
          state.Present = true;
          ours = ours || snapshot.Owned.Contains(driver.Record);
        }
        if (state.Present && !ours) {
          state.KeptBecause = NotOursReason(snapshot.Recorded, false);
        } else if (state.Present && snapshot.OtherHost != null) {
          state.KeptBecause = snapshot.OtherHost + " is installed and uses it";
        }
      } catch {
      }
      return state;
    }

    internal static bool IsUsbIpDriverPresent() {
      return UsbIpInfs.Any(DriverPackagePresent);
    }

    private static string NotOursReason(bool recorded, bool certificate) {
      if (!recorded) {
        return certificate ? "Pyrovision has no record of adding it" : "Pyrovision has no record of installing it";
      }
      return certificate ? "it was trusted before Pyrovision was installed" : "installed by another program before Pyrovision";
    }

    private static string DriverKeptReason(UninstallSnapshot before, string record, bool chosen, bool restart, bool certificate) {
      if (!before.Owned.Contains(record)) {
        return NotOursReason(before.Recorded, certificate);
      }
      if (!chosen) {
        return certificate ? "you chose to keep its driver" : "you chose to keep it";
      }
      if (before.OtherHost != null) {
        return before.OtherHost + " is installed and may use it";
      }
      if (restart) {
        return "Windows hasn't finished removing it: restart the PC";
      }
      return CouldNotRemove + ": the uninstall log says why";
    }

    // System32 (the 64-bit one, also from a 32-bit process) joined with the parts.
    private static string System64Path(params string[] parts) {
      var windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
      var system = Environment.Is64BitOperatingSystem && !Environment.Is64BitProcess ? "Sysnative" : "System32";
      return Path.Combine(new[] { windows, system }.Concat(parts).ToArray());
    }

    // A driver package is in the driver store (FileRepository\<inf>_<arch>_<hash>).
    internal static bool DriverPackagePresent(string inf) {
      try {
        var repository = System64Path("DriverStore", "FileRepository");
        return Directory.Exists(repository) && Directory.GetDirectories(repository, inf + "_*").Length > 0;
      } catch {
        return false;
      }
    }

    private static bool CertificatePresent(string thumbprint) {
      foreach (var storeName in new[] { StoreName.Root, StoreName.TrustedPublisher }) {
        try {
          var store = new X509Store(storeName, StoreLocation.LocalMachine);
          store.Open(OpenFlags.ReadOnly | OpenFlags.OpenExistingOnly);
          try {
            if (store.Certificates.Find(X509FindType.FindByThumbprint, thumbprint, false).Count > 0) {
              return true;
            }
          } finally {
            store.Close();
          }
        } catch {
        }
      }
      return false;
    }

    internal static string CurrentUserSid() {
      try {
        var identity = WindowsIdentity.GetCurrent();
        return identity.User == null ? string.Empty : identity.User.Value;
      } catch {
        return string.Empty;
      }
    }

    private sealed class ProfileFolder {
      public string Sid;
      public string Path;
    }

    // The PC's user profiles (ProfileList), not the service accounts.
    private static List<ProfileFolder> GetProfiles() {
      var profiles = new List<ProfileFolder>();
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var list = baseKey.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList", false)) {
          if (list == null) {
            return profiles;
          }
          foreach (var sid in list.GetSubKeyNames()) {
            if (!sid.StartsWith("S-1-5-21-", StringComparison.OrdinalIgnoreCase) || sid.EndsWith(".bak", StringComparison.OrdinalIgnoreCase)) {
              continue;
            }
            using (var key = list.OpenSubKey(sid, false)) {
              var path = key == null ? null : Convert.ToString(key.GetValue("ProfileImagePath"));
              if (!string.IsNullOrWhiteSpace(path)) {
                profiles.Add(new ProfileFolder { Sid = sid, Path = Environment.ExpandEnvironmentVariables(path) });
              }
            }
          }
        }
      } catch {
      }
      return profiles;
    }

    private static IEnumerable<string> LoadedUserSids() {
      try {
        return Registry.Users.GetSubKeyNames()
          .Where(sid => sid.StartsWith("S-1-5-21-", StringComparison.OrdinalIgnoreCase) && !sid.EndsWith("_Classes", StringComparison.OrdinalIgnoreCase))
          .ToList();
      } catch {
        return new List<string>();
      }
    }

    // The paths of these names under root that exist; a name with * matches files in its folder.
    private static List<string> ExistingPaths(string root, IEnumerable<string> relatives) {
      var found = new List<string>();
      if (string.IsNullOrWhiteSpace(root)) {
        return found;
      }
      foreach (var relative in relatives) {
        try {
          var full = Path.Combine(root, relative);
          var name = Path.GetFileName(full);
          var folder = Path.GetDirectoryName(full);
          if (name.Contains("*")) {
            if (Directory.Exists(folder)) {
              found.AddRange(Directory.GetFileSystemEntries(folder, name));
            }
          } else if (File.Exists(full) || Directory.Exists(full)) {
            found.Add(full);
          }
        } catch {
        }
      }
      return found;
    }

    // The entries of `relatives` below `folder`, relative to it (@"logs\x.log" stays two levels).
    private static IEnumerable<string> Below(IEnumerable<string> relatives, string folder) {
      var prefix = folder.TrimEnd('\\') + @"\";
      return relatives.Where(r => r.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)).Select(r => r.Substring(prefix.Length));
    }

    // What's in `folder` that none of `known` (names relative to it) names: someone else's. Its logs\
    // folder (the helpers' session logs) is looked into instead of being taken whole, by the names
    // under logs\ only; a name is matched in its own folder, never in another.
    private static List<string> OthersIn(string folder, IEnumerable<string> known) {
      var names = known.ToList();
      var here = names.Where(n => n.IndexOf('\\') < 0).ToList();
      var inLogs = Below(names, "logs").Where(n => n.IndexOf('\\') < 0).ToList();
      var logs = Path.Combine(folder, "logs");
      var lookInLogs = inLogs.Count > 0 && Directory.Exists(logs);
      var found = SafeEntries(folder)
        .Where(path => !(lookInLogs && string.Equals(path, logs, StringComparison.OrdinalIgnoreCase)))
        .Where(path => !MatchesAny(Path.GetFileName(path), here)).ToList();
      if (lookInLogs) {
        found.AddRange(SafeEntries(logs).Where(path => !MatchesAny(Path.GetFileName(path), inLogs)));
      }
      return found;
    }

    private static bool MatchesAny(string name, IEnumerable<string> patterns) {
      foreach (var pattern in patterns) {
        var regex = "^" + System.Text.RegularExpressions.Regex.Escape(Path.GetFileName(pattern)).Replace(@"\*", ".*") + "$";
        if (System.Text.RegularExpressions.Regex.IsMatch(name, regex, System.Text.RegularExpressions.RegexOptions.IgnoreCase)) {
          return true;
        }
      }
      return false;
    }

    private static IEnumerable<string> SafeEntries(string folder) {
      try {
        return Directory.Exists(folder) ? Directory.GetFileSystemEntries(folder) : new string[0];
      } catch {
        return new string[0];
      }
    }

    private static void AddKept(List<LeftoverItem> kept, string what, IEnumerable<string> present, bool chosenRemove, string keptByChoice) {
      var paths = present.Distinct(StringComparer.OrdinalIgnoreCase).ToList();
      if (paths.Count == 0) {
        return;
      }
      kept.Add(new LeftoverItem {
        What = what,
        Why = chosenRemove
          ? CouldNotRemove + ": " + paths[0] + (paths.Count > 1 ? " and " + (paths.Count - 1) + " more" : string.Empty)
          : keptByChoice
      });
    }

    // A scheduled task (its file under System32\Tasks) that starts a program in our folder.
    private static bool TaskStartsFrom(string taskName, string root) {
      try {
        var file = System64Path("Tasks", taskName);
        return !string.IsNullOrWhiteSpace(root) && File.Exists(file)
          && File.ReadAllText(file).IndexOf(root, StringComparison.OrdinalIgnoreCase) >= 0;
      } catch {
        return false;
      }
    }

    // The firewall rules of these names that exist (Windows Firewall's COM API, late bound).
    private static List<string> FindFirewallRules(IEnumerable<string> names) {
      var wanted = new HashSet<string>(names, StringComparer.OrdinalIgnoreCase);
      var found = new List<string>();
      try {
        var type = Type.GetTypeFromProgID("HNetCfg.FwPolicy2");
        if (type == null) {
          return found;
        }
        var policy = Activator.CreateInstance(type);
        var rules = policy.GetType().InvokeMember("Rules", BindingFlags.GetProperty, null, policy, null) as System.Collections.IEnumerable;
        if (rules == null) {
          return found;
        }
        foreach (var rule in rules) {
          var name = Convert.ToString(rule.GetType().InvokeMember("Name", BindingFlags.GetProperty, null, rule, null));
          if (!string.IsNullOrEmpty(name) && wanted.Contains(name)) {
            found.Add(name);
          }
        }
      } catch {
      }
      return found;
    }

    // The values left under HKLM\SOFTWARE\Pyrovision, except a kept driver's own record (its
    // line already says it stays; the record lets a later uninstall remove it).
    private static List<string> RemainingPyrovisionRegistry(ICollection<string> keptRecords) {
      var left = new List<string>();
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64)) {
          CollectRegistryValues(baseKey, @"SOFTWARE\Pyrovision", keptRecords, left);
        }
      } catch {
      }
      return left;
    }

    private static void CollectRegistryValues(RegistryKey baseKey, string path, ICollection<string> keptRecords, List<string> left) {
      using (var key = baseKey.OpenSubKey(path, false)) {
        if (key == null) {
          return;
        }
        var records = string.Equals(path, DriverOwnershipKeyPath, StringComparison.OrdinalIgnoreCase);
        foreach (var name in key.GetValueNames()) {
          if (records && (keptRecords.Contains(name) || (name == "Recorded" && keptRecords.Count > 0))) {
            continue;
          }
          left.Add(@"HKLM\" + path + (string.IsNullOrEmpty(name) ? string.Empty : @"\" + name));
        }
        if (key.ValueCount == 0 && key.SubKeyCount == 0) {
          left.Add(@"HKLM\" + path);
        }
        foreach (var sub in key.GetSubKeyNames()) {
          CollectRegistryValues(baseKey, path + @"\" + sub, keptRecords, left);
        }
      }
    }

    // After the uninstall: everything of ours still on the PC, and why.
    internal static List<LeftoverItem> FindUninstallLeftovers(UninstallSnapshot before, UninstallChoices choices, int exitCode, string currentLog) {
      var kept = new List<LeftoverItem>();
      var restart = exitCode == 3010;

      // Drivers and their certificates: ours only when the records say so.
      var keptRecords = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
      foreach (var driver in OwnedDrivers) {
        var chosen = driver.Display ? choices.RemoveDisplayDriver : choices.RemoveGamepadDriver;
        if (DriverPackagePresent(driver.Inf)) {
          kept.Add(new LeftoverItem { What = driver.What, Why = DriverKeptReason(before, driver.Record, chosen, restart, false) });
          keptRecords.Add(driver.Record);
        }
        if (driver.CertThumbprint != null && CertificatePresent(driver.CertThumbprint)) {
          kept.Add(new LeftoverItem { What = driver.What + "'s certificate", Why = DriverKeptReason(before, driver.CertRecord, chosen, restart, true) });
          keptRecords.Add(driver.CertRecord);
        }
      }
      if (IsUsbIpDriverPresent()) {
        kept.Add(new LeftoverItem {
          What = "USB/IP driver for DualSense (usbip-win2)",
          Why = "shared: other programs may use it, so Pyrovision never removes it"
        });
      }

      var root = (before.InstallLocation ?? string.Empty).Trim().Trim('"').TrimEnd('\\');
      var config = string.IsNullOrWhiteSpace(root) ? string.Empty : Path.Combine(root, "config");
      var engineFolders = string.IsNullOrWhiteSpace(root) ? new string[0] : new[] { config, root };
      var profiles = GetProfiles();
      var mine = profiles.FirstOrDefault(profile => string.Equals(profile.Sid, before.UserSid, StringComparison.OrdinalIgnoreCase));
      var programData = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Pyrovision");
      var systemTemp = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Temp");
      var systemRoaming = System64Path("config", "systemprofile", "AppData", "Roaming", "Pyrovision");

      // Pairings and settings: the engine's, the app's (this account) and the setup's choices.
      var settings = engineFolders.SelectMany(folder => ExistingPaths(folder, EngineSettingsNames)).ToList();
      if (mine != null) {
        settings.AddRange(ExistingPaths(mine.Path, AppSettingsFiles));
      }
      foreach (var sid in SetupChoicesAccounts(before.UserSid)) {
        foreach (var key in new[] { SetupChoicesKeyPath, SetupDriverSelectionsKeyPath }) {
          try {
            using (var user = Registry.Users.OpenSubKey(sid + @"\" + key, false)) {
              if (user != null) {
                settings.Add(string.Equals(sid, before.UserSid, StringComparison.OrdinalIgnoreCase)
                  ? @"HKCU\" + key
                  : @"HKEY_USERS\" + sid + @"\" + key);
              }
            }
          } catch {
          }
        }
      }
      AddKept(kept, "pairings and settings", settings, choices.RemoveSettings, "you chose to keep them");
      // The app's own settings file sits in the user's profile, apart from the rest: named on the
      // line, so a kept host.json is never unseen (VM 0020 F2/F4/F6).
      var appSettingsKept = settings.FirstOrDefault(path => path.EndsWith(@"\Roaming\Pyrovision\host.json", StringComparison.OrdinalIgnoreCase));
      if (appSettingsKept != null && kept.Count > 0 && kept[kept.Count - 1].What == "pairings and settings") {
        kept[kept.Count - 1].What = "pairings and settings, the app's in " + appSettingsKept;
      }

      // Logs and the installer cache.
      var logs = engineFolders.SelectMany(folder => ExistingPaths(folder, EngineLogNames)).ToList();
      logs.AddRange(ExistingPaths(Path.Combine(programData, "Engine"), new[] { "pyrovision-engine.log", "ca-bundle.pem" }));
      logs.AddRange(ExistingPaths(systemTemp, new[] { "pyrovision-engine.log" }));
      if (before.OtherHost == null) {
        logs.AddRange(ExistingPaths(systemTemp, new[] { "sunshine-ca-bundle.pem" }));
      }
      logs.AddRange(ExistingPaths(systemRoaming, HelperLogNames));
      // The caches below ProgramData by handle: what an elevated cleanup keeps (anyone else's, a
      // link) is listed with the files Pyrovision didn't make, not as one it couldn't remove
      var commonData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      var cacheStrangers = new List<string>();
      foreach (var cacheRoot in GetEmbeddedMsiExtractRoots()) {
        if (!IsProgramDataCache(cacheRoot, commonData)) {
          if (!IsRunningAsSystem() && Directory.Exists(cacheRoot)) {
            logs.Add(cacheRoot);
          }
          continue;
        }
        foreach (var entry in ProgramDataCacheEntries(commonData, cacheRoot, null)) {
          (CacheEntryKeptReason(commonData, entry) == null ? logs : cacheStrangers).Add(entry);
        }
      }
      foreach (var legacy in GetLegacyEmbeddedMsiExtractRoots()) {
        if (IsProgramDataCache(legacy, commonData)) {
          // Upstream's shared folder: only this product's entries are ours to list
          logs.AddRange(ProgramDataCacheEntries(commonData, legacy, null).Where(entry => LegacyCacheEntryKeptReason(commonData, entry) == null));
        } else if (!IsRunningAsSystem() && Directory.Exists(legacy)) {
          logs.AddRange(OwnLegacyCacheEntries(legacy));
        }
      }
      if (mine != null) {
        logs.AddRange(ExistingPaths(mine.Path, AppLogFiles));
      }
      logs.AddRange(OwnSetupLogs(currentLog));
      AddKept(kept, "logs and the installer cache", logs, choices.RemoveLogs, "you chose to keep them");

      // Start at login: the logon task and the Run values of the accounts signed in (the
      // uninstall also removes those of accounts that aren't).
      var startAtLogin = new List<string>();
      if (File.Exists(System64Path("Tasks", StartAtLoginName))) {
        startAtLogin.Add(@"Task Scheduler\" + StartAtLoginName);
      }
      foreach (var sid in LoadedUserSids()) {
        try {
          using (var run = Registry.Users.OpenSubKey(sid + @"\Software\Microsoft\Windows\CurrentVersion\Run", false)) {
            if (run != null && run.GetValue(StartAtLoginName) != null) {
              startAtLogin.Add(@"HKEY_USERS\" + sid + @"\Software\Microsoft\Windows\CurrentVersion\Run\" + StartAtLoginName);
            }
          }
        } catch {
        }
      }
      AddKept(kept, "Start at login", startAtLogin, choices.RemoveStartAtLogin, "you chose to keep it");

      // The app's data: the engine's runtime and crash-recovery files, the display restore task
      // when it starts our program, this account's app files.
      var appData = engineFolders.SelectMany(folder => ExistingPaths(folder, EngineRuntimeNames)).ToList();
      appData.AddRange(ExistingPaths(programData, CrashRecoveryNames));
      appData.AddRange(ExistingPaths(systemRoaming, CrashRecoveryNames));
      if (TaskStartsFrom(DisplayRestoreTaskName, root)) {
        appData.Add(@"Task Scheduler\" + DisplayRestoreTaskName);
      }
      if (mine != null) {
        appData.AddRange(ExistingPaths(mine.Path, AppDataFiles.Concat(CrashRecoveryNames.Select(name => @"AppData\Roaming\Pyrovision\" + name))));
      }
      AddKept(kept, "the app's data", appData, choices.RemoveAppData, "you chose to keep it");

      // Other accounts' app folders: removed only as that account (no link is ever followed).
      foreach (var profile in profiles) {
        if (mine != null && ReferenceEquals(profile, mine)) {
          continue;
        }
        var theirs = ExistingPaths(profile.Path, AppFolders);
        if (theirs.Count > 0) {
          kept.Add(new LeftoverItem {
            What = "Pyrovision's files in the account " + Path.GetFileName(profile.Path) + " (" + theirs[0] + ")",
            Why = "an uninstall removes only your own account's files: that account can delete them"
          });
        }
      }

      // Anything else in our folders: someone else put it there, so it stays.
      var known = EngineSettingsNames.Concat(EngineLogNames).Concat(EngineRuntimeNames).ToList();
      var others = SafeEntries(config).Where(path => !MatchesAny(Path.GetFileName(path), known)).ToList();
      others.AddRange(SafeEntries(root).Where(path => !MatchesAny(Path.GetFileName(path), known.Concat(new[] { "config", "uninstall.exe" }))));
      others.AddRange(SafeEntries(programData).Where(path => !MatchesAny(Path.GetFileName(path), CrashRecoveryNames.Concat(new[] { "InstallerCache", "Engine" }))));
      others.AddRange(OthersIn(systemRoaming, CrashRecoveryNames.Concat(HelperLogNames)));
      others.AddRange(cacheStrangers);
      if (mine != null) {
        var appKnown = AppSettingsFiles.Concat(AppLogFiles).Concat(AppDataFiles).ToList();
        others.AddRange(OthersIn(Path.Combine(mine.Path, @"AppData\Roaming\Pyrovision"),
          Below(appKnown, @"AppData\Roaming\Pyrovision").Concat(CrashRecoveryNames)));
        others.AddRange(OthersIn(Path.Combine(mine.Path, @"AppData\Local\Pyrovision"), Below(appKnown, @"AppData\Local\Pyrovision")));
      }
      if (others.Count > 0) {
        kept.Add(new LeftoverItem {
          What = "files Pyrovision didn't make, in its folders (" + others[0] + (others.Count > 1 ? " and " + (others.Count - 1) + " more" : string.Empty) + ")",
          Why = restart ? "Windows may remove some when the PC restarts; Pyrovision removes only what it made" : "Pyrovision removes only what it made"
        });
      }

      // Always removed: the firewall rules and the service. Listed only when one is still there.
      var rules = FindFirewallRules(OwnFirewallRuleNames);
      if (rules.Count > 0) {
        kept.Add(new LeftoverItem {
          What = "firewall rules (" + string.Join(", ", rules.Distinct(StringComparer.OrdinalIgnoreCase)) + ")",
          Why = CouldNotRemove + ": delete them in Windows Defender Firewall"
        });
      }
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var service = baseKey.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PyrovisionEngine", false)) {
          if (service != null) {
            kept.Add(new LeftoverItem {
              What = "the Pyrovision service (PyrovisionEngine)",
              Why = restart ? "Windows removes it when the PC restarts" : CouldNotRemove + ": the uninstall log says why"
            });
          }
        }
      } catch {
      }
      var registry = RemainingPyrovisionRegistry(keptRecords);
      if (registry.Count > 0) {
        kept.Add(new LeftoverItem {
          What = "registry entries (" + registry[0] + (registry.Count > 1 ? " and " + (registry.Count - 1) + " more" : string.Empty) + ")",
          Why = CouldNotRemove + ": the uninstall log says why"
        });
      }
      return kept;
    }

    // The setup's remembered choices in the user's registry (the app licence an older setup
    // recorded as accepted under Setup, the driver choices under Engine\Installer): part of
    // "pairings and settings". Every signed-in account's (its hive is loaded), not only
    // the uninstalling user's: an uninstall run by another account, or elevated as another
    // administrator, left the signed-in user's HKCU\Software\Pyrovision\Setup behind with no Kept
    // line naming it (VM 0020 F3).
    private const string SetupChoicesKeyPath = @"Software\Pyrovision\Setup";
    private const string SetupDriverSelectionsKeyPath = @"SOFTWARE\Pyrovision\Engine\Installer\DriverSelections";

    private static IEnumerable<string> SetupChoicesAccounts(string userSid) {
      var sids = new List<string>();
      if (!string.IsNullOrWhiteSpace(userSid)) {
        sids.Add(userSid);
      }
      sids.AddRange(LoadedUserSids());
      return sids.Distinct(StringComparer.OrdinalIgnoreCase).ToList();
    }

    private static void TryRemoveSetupChoices(string userSid) {
      foreach (var sid in SetupChoicesAccounts(userSid)) {
        try {
          using (var user = Registry.Users.OpenSubKey(sid, true)) {
            if (user == null) {
              continue;
            }
            user.DeleteSubKeyTree(SetupChoicesKeyPath, false);
            user.DeleteSubKeyTree(SetupDriverSelectionsKeyPath, false);
            foreach (var path in new[] { @"Software\Pyrovision\Engine\Installer", @"Software\Pyrovision\Engine", @"Software\Pyrovision" }) {
              DeleteKeyIfEmpty(user, path);
            }
          }
        } catch {
        }
      }
    }

    private static void DeleteKeyIfEmpty(RegistryKey parent, string path) {
      try {
        bool empty;
        using (var key = parent.OpenSubKey(path, false)) {
          if (key == null) {
            return;
          }
          empty = key.ValueCount == 0 && key.SubKeyCount == 0;
        }
        if (empty) {
          parent.DeleteSubKey(path, false);
        }
      } catch {
      }
    }

    // HKLM\SOFTWARE\Pyrovision after the uninstall (an older MSI's leftovers too): the driver
    // records key when no record is left (the Recorded mark alone means nothing once the product
    // is gone), then every empty key up to SOFTWARE\Pyrovision. A kept driver's record stays.
    private static void TryPruneEmptyPyrovisionKeys() {
      try {
        using (var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64)) {
          var anyRecord = false;
          using (var records = baseKey.OpenSubKey(DriverOwnershipKeyPath, false)) {
            if (records != null) {
              anyRecord = OwnedDrivers.Any(driver => records.GetValue(driver.Record) != null
                || (driver.CertRecord != null && records.GetValue(driver.CertRecord) != null));
            }
          }
          if (!anyRecord) {
            baseKey.DeleteSubKeyTree(DriverOwnershipKeyPath, false);
          }
          foreach (var path in new[] {
            DriverSelectionsKeyPath, @"SOFTWARE\Pyrovision\Engine\Installer", @"SOFTWARE\Pyrovision\Engine",
            @"SOFTWARE\Pyrovision\Installer", @"SOFTWARE\Pyrovision" }) {
            DeleteKeyIfEmpty(baseKey, path);
          }
        }
      } catch {
      }
    }

    // Earlier setup logs of ours in %TEMP% (the setup's vibeshine_*.log names are upstream's, so
    // only those that mention Pyrovision), never the one named.
    private static List<string> OwnSetupLogs(string exclude) {
      var own = new List<string>();
      // As SYSTEM, %TEMP% is C:\Windows\Temp: its vibeshine_*.log files may be anyone's (review of
      // the r39 fixes, round 2, L1)
      if (IsRunningAsSystem()) {
        return own;
      }
      try {
        foreach (var path in Directory.GetFiles(Path.GetTempPath(), "vibeshine_*.log")) {
          if (!string.IsNullOrWhiteSpace(exclude) && string.Equals(Path.GetFullPath(path), Path.GetFullPath(exclude), StringComparison.OrdinalIgnoreCase)) {
            continue;
          }
          if (FileMentionsPyrovision(path)) {
            own.Add(path);
          }
        }
      } catch {
      }
      return own;
    }

    private static bool FileMentionsPyrovision(string path) {
      try {
        using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
          var buffer = new byte[(int)Math.Min(stream.Length, 4L * 1024 * 1024)];
          var read = 0;
          while (read < buffer.Length) {
            var count = stream.Read(buffer, read, buffer.Length - read);
            if (count <= 0) {
              break;
            }
            read += count;
          }
          return Encoding.ASCII.GetString(buffer, 0, read).IndexOf("Pyrovision", StringComparison.Ordinal) >= 0
            || Encoding.Unicode.GetString(buffer, 0, read - (read % 2)).IndexOf("Pyrovision", StringComparison.Ordinal) >= 0;
        }
      } catch {
        return false;
      }
    }

    private static void TryRemoveOwnSetupLogs(string currentLog) {
      if (IsRunningAsSystem()) {
        return;
      }
      foreach (var path in OwnSetupLogs(currentLog)) {
        TryDeleteFile(path);
      }
    }

    // Pyrovision: the setup extracts its MSI to ProgramData\Pyrovision\InstallerCache\<sha256>\
    // Pyrovision.msi (elevated) or %TEMP%\PyrovisionInstaller since 0.2.0 (ProgramData\Pyrovision\
    // Engine\InstallerCache\<sha256>\Vibepollo.msi and %TEMP%\PyrovisionEngineInstaller before); an
    // uninstall deletes those, ours alone. Releases 18-19 used upstream Vibepollo's folders (ProgramData\Vibepollo\
    // InstallerCache, %TEMP%\VibepolloInstaller), which a user's Vibepollo shares: there only the
    // entries whose MSI has our UpgradeCode are deleted. Windows Installer records the package
    // name as the installed product's source, and a same-version reinstall from a renamed package
    // fails: the name changed with 0.2.0, whose builds are all new products (a fresh ProductCode),
    // and stays Pyrovision.msi from then on.
    //
    // ProgramData lets any user create folders (and, in upstream's shared folder, files), and this
    // runs elevated (VM 0021 I4): there each entry is looked at and deleted by handle, never through
    // a link (Pyrovision.SafeFs, compiled into this EXE: the installed DLL is gone by now). An entry
    // goes only when it, every folder above it up to ProgramData, and everything in it are real
    // folders and plain files SYSTEM or Administrators own; a link, a file with more than one name or
    // anyone else's entry keeps it, logged "kept: <why>". The %TEMP% folders are the elevated
    // account's own.
    private static void TryRemoveEmbeddedMsiCache(string logPath) {
      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      foreach (var root in GetEmbeddedMsiExtractRoots()) {
        if (IsProgramDataCache(root, programData)) {
          RemoveAdminOwnedCacheEntries(programData, root, null, logPath);
          TryDeleteEmptyAdminFolders(programData, EmbeddedMsiCacheOwnedParents(root));
          continue;
        }
        if (IsRunningAsSystem()) {
          // SYSTEM's %TEMP% is C:\Windows\Temp, where any user can plant folders and links
          continue;
        }
        try {
          if (Directory.Exists(root)) {
            DeleteWithoutFollowingLinks(root);
            AppendInstallerLogMessage(logPath, "Removed the installer cache " + root + ".");
          }
        } catch (Exception ex) {
          AppendInstallerLogMessage(logPath, "Could not remove the installer cache " + root + ": " + ex.Message);
        }
        TryDeleteEmptyDirectories(EmbeddedMsiCacheOwnedParents(root));
      }
      foreach (var root in GetLegacyEmbeddedMsiExtractRoots()) {
        if (IsProgramDataCache(root, programData)) {
          var own = new List<string>();
          foreach (var entry in ProgramDataCacheEntries(programData, root, logPath)) {
            var reason = LegacyCacheEntryKeptReason(programData, entry);
            if (reason == null) {
              own.Add(Path.GetFileName(entry));
            } else {
              AppendInstallerLogMessage(logPath, "The installer cache " + entry + " stays: " + reason + ".");
            }
          }
          RemoveAdminOwnedCacheEntries(programData, root, own, logPath);
          TryDeleteEmptyAdminFolders(programData, EmbeddedMsiCacheOwnedParents(root));
          continue;
        }
        // As SYSTEM, %TEMP% is C:\Windows\Temp: no MSI planted there is opened, nothing deleted
        if (IsRunningAsSystem() || !Directory.Exists(root)) {
          continue;
        }
        foreach (var entry in OwnLegacyCacheEntries(root)) {
          try {
            DeleteWithoutFollowingLinks(entry);
            AppendInstallerLogMessage(logPath, "Removed this product's installer cache " + entry + ".");
          } catch (Exception ex) {
            AppendInstallerLogMessage(logPath, "Could not remove the installer cache " + entry + ": " + ex.Message);
          }
        }
        TryDeleteEmptyDirectories(EmbeddedMsiCacheOwnedParents(root));
      }
    }

    // The process runs as LocalSystem (its %TEMP% is C:\Windows\Temp, which users can write to):
    // the %TEMP% cache folders are then skipped (review of the r39 fixes, M1).
    internal static bool IsRunningAsSystem() {
      try {
        using (var identity = WindowsIdentity.GetCurrent()) {
          return identity.IsSystem;
        }
      } catch {
        return true;
      }
    }

    // A cache folder below ProgramData (not %TEMP%).
    private static bool IsProgramDataCache(string root, string programData) {
      return !string.IsNullOrWhiteSpace(programData) && PathIsUnderDirectory(root, programData)
        && !string.Equals(NormalizePath(root), NormalizePath(programData), StringComparison.OrdinalIgnoreCase);
    }

    // SafeFs.RemoveIn's rules for a ProgramData cache entry: the whole entry is looked at first, and
    // a link, a file with more than one name, or an entry SYSTEM or Administrators don't own anywhere
    // in it keeps all of it (nothing is deleted).
    internal const int CacheEntryRules = global::Pyrovision.SafeFs.AdminOwnedOnly | global::Pyrovision.SafeFs.RefuseLinks;

    // Deletes the entries `names` (null: every entry) of a ProgramData cache folder by handle, each
    // only when SYSTEM or Administrators own all of it and nothing in it is a link; the rest stay,
    // logged with the reason.
    private static void RemoveAdminOwnedCacheEntries(string programData, string root, IEnumerable<string> names, string logPath) {
      Microsoft.Win32.SafeHandles.SafeFileHandle folder;
      try {
        folder = global::Pyrovision.SafeFs.OpenBelow(programData, root);
      } catch (Exception ex) {
        AppendInstallerLogMessage(logPath, "The installer cache " + root + " stays: kept: " + ex.Message + ".");
        return;
      }
      if (folder == null) {
        return;
      }
      using (folder) {
        List<string> entries;
        try {
          entries = names != null ? names.ToList() : global::Pyrovision.SafeFs.List(folder);
        } catch (Exception ex) {
          AppendInstallerLogMessage(logPath, "Could not list the installer cache " + root + ": " + ex.Message);
          return;
        }
        foreach (var name in entries) {
          var entry = Path.Combine(root, name);
          try {
            var result = global::Pyrovision.SafeFs.RemoveIn(folder, name, CacheEntryRules);
            if (result == null) {
              continue;
            }
            if (result.StartsWith("kept", StringComparison.Ordinal)) {
              AppendInstallerLogMessage(logPath, "The installer cache " + entry + " stays: " + result + ".");
            } else {
              AppendInstallerLogMessage(logPath, "Removed the installer cache " + entry + ".");
            }
          } catch (IOException ex) {
            // RefuseLinks and AdminOwnedOnly refuse with an IOException before anything is deleted
            AppendInstallerLogMessage(logPath, "The installer cache " + entry + " stays: kept: " + ex.Message + ".");
          } catch (Exception ex) {
            AppendInstallerLogMessage(logPath, "Could not remove the installer cache " + entry + ": " + ex.Message);
          }
        }
      }
    }

    // The entries of a ProgramData cache folder, listed by handle (the folder and those above it
    // real folders SYSTEM or Administrators own); none when it isn't there or isn't such a folder.
    private static List<string> ProgramDataCacheEntries(string programData, string root, string logPath) {
      var entries = new List<string>();
      try {
        using (var folder = global::Pyrovision.SafeFs.OpenBelow(programData, root)) {
          if (folder != null) {
            entries.AddRange(global::Pyrovision.SafeFs.List(folder).Select(name => Path.Combine(root, name)));
          }
        }
      } catch (Exception ex) {
        if (logPath != null) {
          AppendInstallerLogMessage(logPath, "The installer cache " + root + " stays: kept: " + ex.Message + ".");
        }
      }
      return entries;
    }

    // Why an elevated cleanup keeps an entry of a ProgramData cache folder, or null when it may go:
    // the entry and the folders above it up to ProgramData must be real folders (never a link)
    // SYSTEM or Administrators own, and so everything in it, with no file of more than one name.
    internal static string CacheEntryKeptReason(string programData, string entry) {
      try {
        using (var folder = global::Pyrovision.SafeFs.OpenBelow(programData, entry)) {
          if (folder == null) {
            return null;
          }
          var found = global::Pyrovision.SafeFs.FindLinkOrStranger(folder, entry, true);
          return found == null ? null : "kept: " + found;
        }
      } catch (Exception ex) {
        return "kept: " + ex.Message;
      }
    }

    // Why an entry of upstream's shared ProgramData cache isn't this product's to delete, or null
    // when it is: CacheEntryKeptReason's rules, and an MSI with our UpgradeCode that is a plain file
    // SYSTEM or Administrators own, held open (read-shared only) while it is read, so nothing is
    // swapped in meanwhile. Nothing is opened through a link: the folder is checked first.
    internal static string LegacyCacheEntryKeptReason(string programData, string entry) {
      var kept = CacheEntryKeptReason(programData, entry);
      if (kept != null) {
        return kept;
      }
      try {
        using (var folder = global::Pyrovision.SafeFs.OpenBelow(programData, entry)) {
          if (folder == null) {
            return "kept: not there";
          }
          foreach (var name in new[] { "Vibepollo.msi", "Pyrovision.msi" }) {
            using (var held = global::Pyrovision.SafeFs.OpenAdminOwnedFile(folder, name)) {
              if (held == null) {
                continue;
              }
              var info = TryGetPayloadMsiInfo(Path.Combine(entry, name));
              if (info != null && string.Equals(NormalizeProductCode(info.UpgradeCode), OwnUpgradeCode, StringComparison.OrdinalIgnoreCase)) {
                return null;
              }
            }
          }
        }
      } catch (Exception ex) {
        return "kept: " + ex.Message;
      }
      return "kept: not this product's installer (no MSI with its UpgradeCode)";
    }

    // The entries of a %TEMP% copy of upstream's cache folder whose MSI has our UpgradeCode.
    private static List<string> OwnLegacyCacheEntries(string root) {
      var own = new List<string>();
      foreach (var entry in SafeGetDirectories(root)) {
        foreach (var name in new[] { "Vibepollo.msi", "Pyrovision.msi" }) {
          PayloadMsiInfo info = null;
          try {
            info = TryGetPayloadMsiInfo(Path.Combine(entry, name));
          } catch {
          }
          if (info != null && string.Equals(NormalizeProductCode(info.UpgradeCode), OwnUpgradeCode, StringComparison.OrdinalIgnoreCase)) {
            own.Add(entry);
            break;
          }
        }
      }
      return own;
    }

    private static IEnumerable<string> SafeGetDirectories(string root) {
      try {
        return Directory.GetDirectories(root);
      } catch {
        return new string[0];
      }
    }

    // The cache root and the parents created for it, deepest first, never %TEMP% or
    // ProgramData itself: ProgramData\Pyrovision\Engine\InstallerCache, \Engine, \Pyrovision;
    // ProgramData\Vibepollo\InstallerCache, \Vibepollo; a %TEMP% root alone.
    internal static List<string> EmbeddedMsiCacheOwnedParents(string root) {
      var owned = new List<string>();
      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      var current = (root ?? string.Empty).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      if (string.IsNullOrWhiteSpace(current)) {
        return owned;
      }
      owned.Add(current);
      if (string.IsNullOrWhiteSpace(programData) || !PathIsUnderDirectory(current, programData)) {
        return owned;
      }
      var top = programData.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      var parent = Path.GetDirectoryName(current);
      while (!string.IsNullOrWhiteSpace(parent) && !string.Equals(parent.TrimEnd(Path.DirectorySeparatorChar), top, StringComparison.OrdinalIgnoreCase)
          && PathIsUnderDirectory(parent, top)) {
        owned.Add(parent);
        parent = Path.GetDirectoryName(parent);
      }
      return owned;
    }

    // Deletes each folder in order while it is empty; never one with anything left in it.
    private static void TryDeleteEmptyDirectories(IEnumerable<string> directories) {
      foreach (var directory in directories) {
        try {
          if (!Directory.Exists(directory)) {
            continue;
          }
          if (Directory.EnumerateFileSystemEntries(directory).Any()) {
            return;
          }
          Directory.Delete(directory, false);
        } catch {
          return;
        }
      }
    }

    // Our own ProgramData cache folders (ProgramData\Pyrovision\InstallerCache, ...\Engine\InstallerCache)
    // and their parents up to ProgramData, each only when empty, by handle; nothing in them is removed.
    private static void TryRemoveEmptyOwnCacheFolders() {
      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      foreach (var root in GetEmbeddedMsiExtractRoots()) {
        if (IsProgramDataCache(root, programData)) {
          TryDeleteEmptyAdminFolders(programData, EmbeddedMsiCacheOwnedParents(root));
        }
      }
    }

    // TryDeleteEmptyDirectories below ProgramData: each folder in order (deepest first) while it is
    // there, empty, no link and SYSTEM's or Administrators' (SafeFs.RemoveIfEmpty, by handle).
    private static void TryDeleteEmptyAdminFolders(string programData, IEnumerable<string> directories) {
      foreach (var directory in directories) {
        try {
          using (var self = global::Pyrovision.SafeFs.OpenBelow(programData, directory)) {
            if (self == null) {
              continue;
            }
          }
          using (var parent = global::Pyrovision.SafeFs.OpenBelow(programData, Path.GetDirectoryName(directory))) {
            if (parent == null || !global::Pyrovision.SafeFs.RemoveIfEmpty(parent, Path.GetFileName(directory))) {
              return;
            }
          }
        } catch {
          return;
        }
      }
    }

    private static IEnumerable<string> GetEmbeddedMsiExtractRoots() {
      var roots = new List<string> {
        Path.Combine(Path.GetTempPath(), "PyrovisionInstaller"),
        Path.Combine(Path.GetTempPath(), "PyrovisionEngineInstaller")
      };

      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      if (!string.IsNullOrWhiteSpace(programData)) {
        roots.Add(Path.Combine(programData, "Pyrovision", "InstallerCache"));
        roots.Add(Path.Combine(programData, "Pyrovision", "Engine", "InstallerCache"));
      }

      return roots;
    }

    // Upstream Vibepollo's extraction folders, used by releases 18-19 of this setup.
    private static IEnumerable<string> GetLegacyEmbeddedMsiExtractRoots() {
      var roots = new List<string> {
        Path.Combine(Path.GetTempPath(), "VibepolloInstaller")
      };

      var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
      if (!string.IsNullOrWhiteSpace(programData)) {
        roots.Add(Path.Combine(programData, "Vibepollo", "InstallerCache"));
      }

      return roots;
    }

    private static void WriteStreamAtomically(Stream input, string destinationPath) {
      if (input == null) {
        throw new InvalidOperationException("The embedded MSI payload could not be read.");
      }

      var destinationDirectory = Path.GetDirectoryName(destinationPath);
      if (string.IsNullOrWhiteSpace(destinationDirectory)) {
        throw new InvalidOperationException("The MSI extraction directory is invalid.");
      }

      Directory.CreateDirectory(destinationDirectory);
      var tempPath = destinationPath + "." + Guid.NewGuid().ToString("N") + ".tmp";
      try {
        input.Position = 0;
        using (var output = new FileStream(tempPath, FileMode.Create, FileAccess.Write, FileShare.None)) {
          input.CopyTo(output);
          output.Flush();
        }

        if (File.Exists(destinationPath)) {
          File.Delete(destinationPath);
        }
        File.Move(tempPath, destinationPath);
      } finally {
        TryDeleteFile(tempPath);
      }
    }

    private static string ComputeStreamSha256Hex(Stream stream) {
      if (stream == null) {
        return "unknown";
      }

      if (stream.CanSeek) {
        var originalPosition = stream.Position;
        try {
          using (var hasher = SHA256.Create()) {
            var hash = hasher.ComputeHash(stream);
            return string.Concat(hash.Select(b => b.ToString("x2")));
          }
        } finally {
          stream.Position = originalPosition;
        }
      }

      using (var hasher = SHA256.Create()) {
        var hash = hasher.ComputeHash(stream);
        return string.Concat(hash.Select(b => b.ToString("x2")));
      }
    }

    private static string ComputeFileSha256Hex(string path) {
      using (var stream = File.OpenRead(path)) {
        return ComputeStreamSha256Hex(stream);
      }
    }

    private static bool FileHashMatches(string path, string expectedSha256Hex) {
      if (string.IsNullOrWhiteSpace(path) || string.IsNullOrWhiteSpace(expectedSha256Hex) || !File.Exists(path)) {
        return false;
      }

      try {
        return string.Equals(
          ComputeFileSha256Hex(path),
          expectedSha256Hex,
          StringComparison.OrdinalIgnoreCase);
      } catch {
        return false;
      }
    }

    private static bool WaitForMsiPackageAvailability(string msiPath, int attempts, int delayMs) {
      if (string.IsNullOrWhiteSpace(msiPath) || attempts <= 0) {
        return false;
      }

      for (var attempt = 0; attempt < attempts; attempt++) {
        if (CanOpenMsiPackage(msiPath)) {
          return true;
        }

        if (delayMs > 0 && attempt + 1 < attempts) {
          Thread.Sleep(delayMs);
        }
      }

      return false;
    }

    private static bool IsOperationSwitch(string value) {
      return OperationTokens.Contains(value, StringComparer.OrdinalIgnoreCase);
    }

    private static string TryInjectDefaultMsi(List<string> cliArgs, InstallerArguments arguments) {
      var operationIndex = cliArgs.FindIndex(IsOperationSwitch);
      if (operationIndex < 0) {
        return null;
      }

      var operation = cliArgs[operationIndex];
      var hasValueAfterOperation = operationIndex + 1 < cliArgs.Count && !LooksLikeSwitch(cliArgs[operationIndex + 1]);
      if (hasValueAfterOperation) {
        return null;
      }

      if (!string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase) &&
          !string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase) &&
          !string.Equals(operation, "/a", StringComparison.OrdinalIgnoreCase) &&
          !string.Equals(operation, "/x", StringComparison.OrdinalIgnoreCase)) {
        return null;
      }

      var resolvedMsiPath = ResolveMsiPath(arguments.MsiPathOverride);
      cliArgs.Insert(operationIndex + 1, resolvedMsiPath);
      return resolvedMsiPath;
    }

    private static bool TryResolveMsiUninstallTarget(
      IReadOnlyList<string> arguments,
      out int targetIndex,
      out string productCode) {
      targetIndex = -1;
      productCode = string.Empty;
      if (arguments == null) {
        return false;
      }

      for (var index = 0; index < arguments.Count; index++) {
        if (!string.Equals(arguments[index], "/x", StringComparison.OrdinalIgnoreCase)) {
          continue;
        }
        if (index + 1 >= arguments.Count || LooksLikeSwitch(arguments[index + 1])) {
          return false;
        }

        targetIndex = index + 1;
        var candidate = (arguments[targetIndex] ?? string.Empty).Trim().Trim('"');
        var normalizedProductCode = NormalizeProductCode(candidate);
        if (LooksLikeProductCode(normalizedProductCode)) {
          productCode = normalizedProductCode;
          return true;
        }

        try {
          var fullPath = Path.GetFullPath(candidate);
          if (!File.Exists(fullPath)) {
            return false;
          }
          var payloadInfo = TryGetPayloadMsiInfo(fullPath);
          normalizedProductCode = NormalizeProductCode(payloadInfo == null ? null : payloadInfo.ProductCode);
          if (!LooksLikeProductCode(normalizedProductCode)) {
            return false;
          }
          productCode = normalizedProductCode;
          return true;
        } catch {
          return false;
        }
      }

      return false;
    }

    private static bool ReplaceMsiUninstallTarget(
      List<string> arguments,
      string expectedProductCode,
      string replacementMsiPath) {
      if (arguments == null || string.IsNullOrWhiteSpace(replacementMsiPath)) {
        return false;
      }

      int targetIndex;
      string resolvedProductCode;
      if (!TryResolveMsiUninstallTarget(arguments, out targetIndex, out resolvedProductCode)
          || !string.Equals(
            resolvedProductCode,
            NormalizeProductCode(expectedProductCode),
            StringComparison.OrdinalIgnoreCase)) {
        return false;
      }

      arguments[targetIndex] = replacementMsiPath;
      return true;
    }

    private static bool ReplaceArgumentValue(List<string> arguments, string oldValue, string newValue) {
      if (arguments == null || string.IsNullOrWhiteSpace(oldValue) || string.IsNullOrWhiteSpace(newValue)) {
        return false;
      }

      var argumentIndex = arguments.FindIndex(arg => string.Equals(arg, oldValue, StringComparison.OrdinalIgnoreCase));
      if (argumentIndex >= 0) {
        arguments[argumentIndex] = newValue;
        return true;
      }
      return false;
    }

    private static bool LooksLikeSwitch(string value) {
      if (string.IsNullOrWhiteSpace(value)) {
        return true;
      }
      if (value.StartsWith("{", StringComparison.Ordinal) && value.EndsWith("}", StringComparison.Ordinal)) {
        return false;
      }
      if (value.Length >= 2 && value[1] == ':') {
        return false;
      }
      return value.StartsWith("/", StringComparison.Ordinal) || value.StartsWith("-", StringComparison.Ordinal);
    }

    private static bool HasRestartBehavior(List<string> args) {
      return args.Any(arg =>
        string.Equals(arg, "/norestart", StringComparison.OrdinalIgnoreCase) ||
        string.Equals(arg, "/promptrestart", StringComparison.OrdinalIgnoreCase) ||
        string.Equals(arg, "/forcerestart", StringComparison.OrdinalIgnoreCase));
    }

    private static bool HasProperty(List<string> args, string propertyName) {
      var prefix = propertyName + "=";
      return args.Any(arg => arg.StartsWith(prefix, StringComparison.OrdinalIgnoreCase));
    }

    private static int RetryInstallWithSameProductReinstallIfNeeded(
      int exitCode,
      List<string> args,
      string msiPath,
      bool hiddenWindow,
      bool requestElevationIfNeeded) {
      const int anotherVersionInstalled = 1638;
      if (exitCode != anotherVersionInstalled || args == null) {
        return exitCode;
      }
      if (HasProperty(args, "REINSTALL") && HasProperty(args, "REINSTALLMODE")) {
        return exitCode;
      }
      if (string.IsNullOrWhiteSpace(msiPath) || !File.Exists(msiPath)) {
        return exitCode;
      }

      var retryArgs = new List<string>(args);
      if (!HasProperty(retryArgs, "REINSTALL")) {
        retryArgs.Add("REINSTALL=ALL");
      }
      if (!HasProperty(retryArgs, "REINSTALLMODE")) {
        retryArgs.Add("REINSTALLMODE=vams");
      }
      return RunMsiexec(retryArgs, hiddenWindow, requestElevationIfNeeded);
    }

    private static void TryAppendSameProductReinstallProperties(List<string> args, string msiPath) {
      if (args == null || string.IsNullOrWhiteSpace(msiPath)) {
        return;
      }
      if (!ShouldUseSameProductReinstall(msiPath)) {
        return;
      }

      if (!HasProperty(args, "REINSTALL")) {
        args.Add("REINSTALL=ALL");
      }
      if (!HasProperty(args, "REINSTALLMODE")) {
        // Use vams (no 'u') to preserve existing HKCU settings during same-product reinstalls.
        args.Add("REINSTALLMODE=vams");
      }
    }

    private static bool ShouldUseSameProductReinstall(string msiPath) {
      if (string.IsNullOrWhiteSpace(msiPath) || !File.Exists(msiPath)) {
        return false;
      }

      var payloadInfo = TryGetPayloadMsiInfo(new InstallerArguments {
        MsiPathOverride = msiPath
      });
      if (payloadInfo == null || string.IsNullOrWhiteSpace(payloadInfo.ProductCode)) {
        return false;
      }

      if (IsInstalledProductCode(payloadInfo.ProductCode)) {
        return true;
      }

      return GetInstalledProducts(true).Any(product =>
        !string.IsNullOrWhiteSpace(product.ProductCode) &&
        string.Equals(product.ProductCode, payloadInfo.ProductCode, StringComparison.OrdinalIgnoreCase));
    }

    private static string GetPropertyValue(List<string> args, string propertyName) {
      if (args == null || string.IsNullOrWhiteSpace(propertyName)) {
        return string.Empty;
      }

      var prefix = propertyName + "=";
      var argument = args.FirstOrDefault(arg => arg.StartsWith(prefix, StringComparison.OrdinalIgnoreCase));
      if (string.IsNullOrWhiteSpace(argument)) {
        return string.Empty;
      }

      return argument.Substring(prefix.Length).Trim().Trim('"');
    }

    private static bool HasLogSwitch(List<string> args) {
      return args.Any(arg =>
        arg.StartsWith("/l", StringComparison.OrdinalIgnoreCase) ||
        string.Equals(arg, "/log", StringComparison.OrdinalIgnoreCase));
    }

    private static void InsertMsiSwitchAfterOperation(List<string> args, string switchName, string switchValue) {
      if (args == null) {
        return;
      }

      var insertIndex = 0;
      var operationIndex = args.FindIndex(IsOperationSwitch);
      if (operationIndex >= 0) {
        insertIndex = operationIndex + 1;
        if (insertIndex < args.Count && !LooksLikeSwitch(args[insertIndex])) {
          insertIndex++;
        }
      }

      args.Insert(insertIndex, switchName);
      args.Insert(insertIndex + 1, switchValue);
    }

    private static string TryGetMsiLogPath(List<string> args) {
      if (args == null) {
        return string.Empty;
      }

      for (var index = 0; index < args.Count; index++) {
        var arg = args[index] ?? string.Empty;
        if (string.Equals(arg, "/log", StringComparison.OrdinalIgnoreCase)) {
          if (index + 1 < args.Count) {
            return args[index + 1] ?? string.Empty;
          }
          return string.Empty;
        }
        if (!arg.StartsWith("/l", StringComparison.OrdinalIgnoreCase)) {
          continue;
        }
        if (arg.Length > 2 && !arg.StartsWith("/log", StringComparison.OrdinalIgnoreCase)) {
          var compactPathIndex = arg.IndexOf(':');
          if (compactPathIndex > 0 && compactPathIndex - 1 < arg.Length) {
            return arg.Substring(compactPathIndex - 1).Trim().Trim('"');
          }
        }
        if (index + 1 < args.Count && !LooksLikeSwitch(args[index + 1])) {
          return args[index + 1] ?? string.Empty;
        }
      }

      return string.Empty;
    }

    private static bool ShouldPreUninstallCompetingProducts(List<string> args) {
      var operation = args.FirstOrDefault(IsOperationSwitch);
      if (string.IsNullOrWhiteSpace(operation)) {
        return false;
      }

      return string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)
        || string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase);
    }

    private static bool ShouldPreUninstallVibeshineInstallSource(List<string> args) {
      return IsMsiInstallOperation(args);
    }

    private static string GetMsiPathArgument(List<string> args) {
      if (args == null) {
        return null;
      }

      var operationIndex = args.FindIndex(IsOperationSwitch);
      if (operationIndex < 0 || operationIndex + 1 >= args.Count) {
        return null;
      }

      var operation = args[operationIndex];
      if (!string.Equals(operation, "/i", StringComparison.OrdinalIgnoreCase)
          && !string.Equals(operation, "/package", StringComparison.OrdinalIgnoreCase)) {
        return null;
      }

      var candidate = args[operationIndex + 1];
      return LooksLikeSwitch(candidate) ? null : candidate;
    }

    // The message of a SetupRefusedException in an exception's chain; null when there is none.
    internal static string RefusalOf(Exception ex) {
      for (var current = ex; current != null; current = current.InnerException) {
        if (current is SetupRefusedException) {
          return current.Message;
        }
      }
      return null;
    }

    // Pyrovision: a quiet run (/qn) that failed before Windows Installer wrote a log of its own (a
    // refusal, a payload that couldn't be read) leaves its message in %TEMP%\vibeshine_setup_<time>.log
    // (VM 0021 D7: nothing was logged anywhere). The uninstall's log cleanup knows the vibeshine_ names.
    internal static string TryWriteQuietFailureLog(InstallerResult result) {
      // A refusal is always written: an unelevated run's LogPath is only the newest vibeshine_cli*.log
      // in %TEMP%, which may be an earlier run's
      if (result == null || result.Succeeded || string.IsNullOrWhiteSpace(result.Message)
          || (string.IsNullOrWhiteSpace(result.Refusal)
              && !string.IsNullOrWhiteSpace(result.LogPath) && File.Exists(result.LogPath))) {
        return null;
      }
      try {
        // CreateNew, under BuildLogPath's unguessable name: never a file or link someone put there
        // first (as SYSTEM, %TEMP% is C:\Windows\Temp; review of the r39 fixes, L3)
        var path = BuildLogPath("setup");
        using (var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read))
        using (var writer = new StreamWriter(stream, new UTF8Encoding(false))) {
          writer.WriteLine("Pyrovision setup " + DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + ": exit code " + result.ExitCode);
          writer.WriteLine(string.IsNullOrWhiteSpace(result.Refusal) ? result.Message : result.Refusal);
          writer.WriteLine(string.IsNullOrWhiteSpace(result.Refusal) ? string.Empty : result.Message);
        }
        return path;
      } catch {
        return null;
      }
    }

    // Pyrovision: a random part in the name, so nobody can put a file or link there first (the
    // names stay vibeshine_<phase>_*.log for the progress watch and the log cleanup)
    private static string BuildLogPath(string phase) {
      var timestamp = DateTime.UtcNow.ToString("yyyyMMdd_HHmmss");
      return Path.Combine(Path.GetTempPath(), "vibeshine_" + phase + "_" + timestamp + "_" + Guid.NewGuid().ToString("N").Substring(0, 12) + ".log");
    }

    private static List<string> CollectInstallComponentFailures(string installLogPath, bool installVirtualDisplayDriver) {
      var failures = new List<string>();
      if (string.IsNullOrWhiteSpace(installLogPath) || !File.Exists(installLogPath)) {
        return failures;
      }

      try {
        var lines = File.ReadAllLines(installLogPath);
        if (installVirtualDisplayDriver || lines.Any(line => line != null && line.IndexOf("VIRTUAL_DISPLAY_DRIVER_WARNING", StringComparison.OrdinalIgnoreCase) >= 0)) {
          var virtualDisplayDriverFailed = lines.Any(line =>
            !string.IsNullOrWhiteSpace(line)
            && line.IndexOf("CustomAction InstallVirtualDisplayDriver returned actual error code", StringComparison.OrdinalIgnoreCase) >= 0);
          var virtualDisplayDriverRestartRequired = lines.Any(line =>
            !string.IsNullOrWhiteSpace(line)
            && line.IndexOf("VIRTUAL_DISPLAY_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0);
          var virtualDisplayDriverWarning = lines.Any(line =>
            !string.IsNullOrWhiteSpace(line)
            && line.IndexOf("VIRTUAL_DISPLAY_DRIVER_WARNING", StringComparison.OrdinalIgnoreCase) >= 0);
          if (virtualDisplayDriverFailed || virtualDisplayDriverRestartRequired || virtualDisplayDriverWarning) {
            failures.Add(virtualDisplayDriverRestartRequired
              ? "Virtual display driver installed, but Windows restart is required before virtual display can function."
              : "Virtual display driver setup failed. Virtual display may be unavailable.");
            var detail = ExtractDriverFailureDetail(lines, installVirtualDisplayDriver ? "[SunshineVirtualDisplay]" : "[SudoVDA]");
            if (!string.IsNullOrWhiteSpace(detail)) {
              failures.Add("Driver detail: " + detail);
            }
          }
        }

        // Unlike the display choice, the VHF package is controlled by the MSI
        // build contract. Always scan its markers when they appear so a
        // SudoVDA install cannot hide a gamepad setup warning.
        var virtualGamepadDriverFailed = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("CustomAction InstallVirtualGamepadDriver returned actual error code", StringComparison.OrdinalIgnoreCase) >= 0);
        var virtualGamepadDriverRestartRequired = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("VIRTUAL_GAMEPAD_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0);
        var virtualGamepadDriverWarning = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("VIRTUAL_GAMEPAD_DRIVER_WARNING", StringComparison.OrdinalIgnoreCase) >= 0);
        if (virtualGamepadDriverFailed || virtualGamepadDriverRestartRequired || virtualGamepadDriverWarning) {
          failures.Add(virtualGamepadDriverRestartRequired
            ? "Virtual gamepad driver installed, but Windows restart is required before virtual gamepad can function."
            : "Virtual gamepad driver setup failed. Virtual gamepad may be unavailable.");
          var detail = ExtractDriverFailureDetail(lines, "[PyrovisionVhfGamepad]");
          if (!string.IsNullOrWhiteSpace(detail)) {
            failures.Add("Gamepad driver detail: " + detail);
          }
        }

        var usbIpTransportFailed = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("CustomAction InstallUsbIpTransport returned actual error code", StringComparison.OrdinalIgnoreCase) >= 0);
        var usbIpTransportRestartRequired = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("USBIP_TRANSPORT_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0);
        var usbIpTransportWarning = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("USBIP_TRANSPORT_WARNING", StringComparison.OrdinalIgnoreCase) >= 0);
        // Optional runtime readiness is diagnostic only. A restart marker still
        // promotes the successful MSI result to 3010, without a failure dialog.
        // Keep actual setup errors/warnings visible; do not suppress exceptions.
        if (usbIpTransportFailed || usbIpTransportWarning) {
          failures.Add(usbIpTransportRestartRequired
            ? "USB/IP driver installed, but Windows restart is required before DualSense USB waveform haptics can function."
            : "USB/IP driver setup failed. DualSense USB waveform haptics may be unavailable.");
          var detail = ExtractDriverFailureDetail(lines, "[VibepolloUsbIp]");
          if (!string.IsNullOrWhiteSpace(detail)) {
            failures.Add("USB/IP driver detail: " + detail);
          }
        }
      } catch {
        // Keep install success semantics even if warning extraction fails.
      }

      return failures;
    }

    private static List<string> CollectVirtualGamepadCleanupWarnings(string uninstallLogPath) {
      var warnings = new List<string>();
      if (string.IsNullOrWhiteSpace(uninstallLogPath) || !File.Exists(uninstallLogPath)) {
        return warnings;
      }

      try {
        var lines = File.ReadAllLines(uninstallLogPath);
        var actionFailed = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("CustomAction RemoveVirtualGamepadRoot returned actual error code", StringComparison.OrdinalIgnoreCase) >= 0);
        var restartRequired = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("VIRTUAL_GAMEPAD_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0);
        var warning = lines.Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && line.IndexOf("VIRTUAL_GAMEPAD_DRIVER_WARNING", StringComparison.OrdinalIgnoreCase) >= 0);
        if (!actionFailed && !restartRequired && !warning) {
          return warnings;
        }

        warnings.Add(restartRequired
          ? "Virtual gamepad cleanup completed, but Windows restart is required before all device changes take effect."
          : "Virtual gamepad cleanup did not complete. Existing virtual gamepad devices may need manual removal.");
        var detail = ExtractDriverFailureDetail(lines, "[PyrovisionVhfGamepad]");
        if (!string.IsNullOrWhiteSpace(detail)) {
          warnings.Add("Gamepad cleanup detail: " + detail);
        }
      } catch {
        // Keep uninstall success semantics even if optional-warning extraction fails.
      }

      return warnings;
    }

    private static bool InstallLogIndicatesDriverRebootRequired(string installLogPath) {
      if (string.IsNullOrWhiteSpace(installLogPath) || !File.Exists(installLogPath)) {
        return false;
      }

      try {
        return File.ReadLines(installLogPath).Any(line =>
          !string.IsNullOrWhiteSpace(line)
          && (line.IndexOf("VIRTUAL_DISPLAY_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0
            || line.IndexOf("VIRTUAL_GAMEPAD_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0
            || line.IndexOf("USBIP_TRANSPORT_RESTART_REQUIRED", StringComparison.OrdinalIgnoreCase) >= 0
            || line.IndexOf("[SunshineVirtualDisplay] A reboot is required", StringComparison.OrdinalIgnoreCase) >= 0
            || line.IndexOf("[SudoVDA] A reboot is required", StringComparison.OrdinalIgnoreCase) >= 0));
      } catch {
        return false;
      }
    }

    private static string ExtractDriverFailureDetail(string[] lines, string driverMarker) {
      if (lines == null || lines.Length == 0) {
        return string.Empty;
      }

      for (var index = lines.Length - 1; index >= 0; index--) {
        var line = lines[index];
        if (string.IsNullOrWhiteSpace(line)) {
          continue;
        }

        var isWixOutput = line.IndexOf("WixQuietExec:", StringComparison.OrdinalIgnoreCase) >= 0;
        if (!isWixOutput) {
          continue;
        }

        var isErrorMarker =
          line.IndexOf("Error 0x", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("QuietExec Failed", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("ExecCommon method", StringComparison.OrdinalIgnoreCase) >= 0;
        if (isErrorMarker) {
          continue;
        }

        var looksRelevant =
          line.IndexOf(driverMarker, StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("Failed to", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("Unable to", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("Required driver artifact", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("Exception calling", StringComparison.OrdinalIgnoreCase) >= 0
          || line.IndexOf("invalid", StringComparison.OrdinalIgnoreCase) >= 0;
        if (!looksRelevant) {
          continue;
        }

        return line.Replace("WixQuietExec:", string.Empty).Trim();
      }

      return string.Empty;
    }

    private static string PersistInstallLog(string sourceLogPath, string installDirectory, string phase) {
      if (string.IsNullOrWhiteSpace(sourceLogPath) || !File.Exists(sourceLogPath)) {
        throw new InvalidOperationException("The install log was not found in the temporary folder.");
      }
      if (string.IsNullOrWhiteSpace(installDirectory)) {
        throw new InvalidOperationException("Install directory is not available.");
      }

      var fullInstallDirectory = Path.GetFullPath(installDirectory);
      var logDirectory = Path.Combine(fullInstallDirectory, "config", "logs", "installer");
      Directory.CreateDirectory(logDirectory);

      var timestamp = DateTime.UtcNow.ToString("yyyyMMdd_HHmmss");
      var destinationFileName = "vibeshine_" + phase + "_" + timestamp + ".log";
      var destinationPath = Path.Combine(logDirectory, destinationFileName);
      File.Copy(sourceLogPath, destinationPath, true);
      return destinationPath;
    }

    private static InstallerResult RunElevatedBootstrapperInstall(
      InstallerArguments arguments,
      string installDirectory,
      bool installVirtualDisplayDriver,
      bool installVirtualGamepadDriver,
      bool installUsbIpTransport,
      bool saveInstallLogs) {
      string normalizedMsiOverride = null;
      if (!string.IsNullOrWhiteSpace(arguments.MsiPathOverride)) {
        try {
          normalizedMsiOverride = ResolveMsiPath(arguments.MsiPathOverride);
        } catch (Exception ex) {
          return new InstallerResult {
            Operation = InstallerOperation.Install,
            ExitCode = 1603,
            Message = "The installer could not resolve a valid MSI payload: " + ex.Message,
            Refusal = RefusalOf(ex)
          };
        }
      }
      var resultPath = Path.Combine(Path.GetTempPath(), "vibeshine_install_result_" + Guid.NewGuid().ToString("N") + ".txt");
      var elevatedArgs = new List<string> {
        "--internal-elevated-install",
        "--internal-install-path",
        installDirectory,
        "--internal-install-display-drivers",
        arguments.InstallDisplayDriversRequested ? "1" : "0",
        "--internal-install-virtual-display-driver",
        installVirtualDisplayDriver ? "1" : "0",
        "--internal-install-virtual-gamepad-driver",
        installVirtualGamepadDriver ? "1" : "0",
        "--internal-install-usbip-transport",
        installUsbIpTransport ? "1" : "0",
        "--internal-gamepad-certificate-trust",
        arguments.AllowLocalGamepadCertificateTrust && installVirtualGamepadDriver ? "1" : "0",
        "--internal-gamepad-consent-thumbprint",
        arguments.ConsentCertificateThumbprint ?? string.Empty,
        "--internal-install-save-logs",
        saveInstallLogs ? "1" : "0",
        "--internal-install-result-path",
        resultPath
      };
      if (!string.IsNullOrWhiteSpace(normalizedMsiOverride)) {
        elevatedArgs.Add("--msi");
        elevatedArgs.Add(normalizedMsiOverride);
      }

      var exitCode = RunElevatedBootstrapper(elevatedArgs);
      var snapshot = TryReadInternalInstallResult(resultPath);
      var installLogPath = FindMostRecentLog(Path.GetTempPath(), "vibeshine_install_*.log");
      if (snapshot != null && !string.IsNullOrWhiteSpace(snapshot.LogPath)) {
        installLogPath = snapshot.LogPath;
      }
      TryDeleteFile(resultPath);
      return new InstallerResult {
        Operation = InstallerOperation.Install,
        ExitCode = exitCode,
        Message = snapshot == null
          ? BuildResultMessage("Install", exitCode, installLogPath)
          : string.IsNullOrWhiteSpace(snapshot.Message)
            ? BuildResultMessage("Install", exitCode, installLogPath)
            : snapshot.Message,
        UserDetail = snapshot == null ? string.Empty : snapshot.UserDetail,
        Refusal = snapshot == null ? null : snapshot.Refusal,
        LogPath = installLogPath,
        ComponentFailures = snapshot == null ? new List<string>() : (snapshot.ComponentFailures ?? new List<string>()),
        InstallDeferredForRestart = snapshot != null && snapshot.InstallDeferredForRestart
      };
    }

    private static InstallerResult RunElevatedBootstrapperCli(
      InstallerArguments arguments,
      IReadOnlyList<string> normalizedCliArgs = null) {
      var forwardedArguments = normalizedCliArgs == null
        ? new List<string>(arguments.ForwardedArguments)
        : new List<string>(normalizedCliArgs);
      var elevatedOperation = IsMsiUninstallOperation(forwardedArguments)
        ? InstallerOperation.Uninstall
        : InstallerOperation.Install;
      var resultPath = Path.Combine(Path.GetTempPath(), "vibeshine_cli_result_" + Guid.NewGuid().ToString("N") + ".txt");
      var elevatedArgs = new List<string> {
        "--no-ui",
        "--internal-install-result-path",
        resultPath
      };
      if (normalizedCliArgs == null && !string.IsNullOrWhiteSpace(arguments.MsiPathOverride)) {
        elevatedArgs.Add("--msi");
        elevatedArgs.Add(arguments.MsiPathOverride);
      }
      elevatedArgs.AddRange(forwardedArguments);

      var exitCode = RunElevatedBootstrapper(elevatedArgs);
      var snapshot = TryReadInternalInstallResult(resultPath);
      var cliLogPath = FindMostRecentLog(Path.GetTempPath(), "vibeshine_cli*.log");
      if (snapshot != null && !string.IsNullOrWhiteSpace(snapshot.LogPath)) {
        cliLogPath = snapshot.LogPath;
      }
      var componentWarnings = snapshot == null
        ? elevatedOperation == InstallerOperation.Install
          ? CollectInstallComponentFailures(cliLogPath, false)
          : CollectVirtualGamepadCleanupWarnings(cliLogPath)
        : new List<string>();
      if (snapshot == null && exitCode == 0 && InstallLogIndicatesDriverRebootRequired(cliLogPath)) {
        exitCode = 3010;
      }
      TryDeleteFile(resultPath);
      var installDeferred = snapshot != null && snapshot.InstallDeferredForRestart;
      var resultMessage = installDeferred
        ? string.IsNullOrWhiteSpace(snapshot.Message)
          ? "Installation is deferred. Migration cleanup completed and Windows must restart before installation can continue."
          : snapshot.Message
        : snapshot != null && !string.IsNullOrWhiteSpace(snapshot.Message)
          ? snapshot.Message
          : BuildResultMessage("CLI operation", exitCode, cliLogPath);
      if (componentWarnings.Count > 0) {
        resultMessage += " Component warnings: " + string.Join(" ", componentWarnings);
      }
      return new InstallerResult {
        Operation = elevatedOperation,
        ExitCode = exitCode,
        Message = resultMessage,
        UserDetail = snapshot == null ? string.Empty : snapshot.UserDetail,
        Refusal = snapshot == null ? null : snapshot.Refusal,
        LogPath = cliLogPath,
        ComponentFailures = snapshot == null ? componentWarnings : (snapshot.ComponentFailures ?? new List<string>()),
        InstallDeferredForRestart = installDeferred
      };
    }

    private static InstallerResult RunElevatedBootstrapperUninstall(
      InstallerArguments arguments,
      UninstallChoices choices) {
      var resultPath = Path.Combine(Path.GetTempPath(), "vibeshine_uninstall_result_" + Guid.NewGuid().ToString("N") + ".txt");
      var elevatedArgs = new List<string> {
        "--internal-elevated-uninstall",
        "--internal-uninstall-choices",
        string.Join(",", choices.ToMsiProperties()),
        "--internal-uninstall-user-sid",
        CurrentUserSid(),
        "--internal-uninstall-result-path",
        resultPath
      };
      if (!string.IsNullOrWhiteSpace(arguments.MsiPathOverride)) {
        elevatedArgs.Add("--msi");
        elevatedArgs.Add(arguments.MsiPathOverride);
      }

      var exitCode = RunElevatedBootstrapper(elevatedArgs);
      var snapshot = TryReadInternalInstallResult(resultPath);
      var uninstallLogPath = FindMostRecentLog(Path.GetTempPath(), "vibeshine_uninstall_*.log")
        ?? FindMostRecentLog(Path.GetTempPath(), "vibeshine_uninstall_remove_*.log");
      if (snapshot != null && !string.IsNullOrWhiteSpace(snapshot.LogPath)) {
        uninstallLogPath = snapshot.LogPath;
      }
      TryDeleteFile(resultPath);
      return new InstallerResult {
        Operation = InstallerOperation.Uninstall,
        ExitCode = exitCode,
        Message = snapshot == null || string.IsNullOrWhiteSpace(snapshot.Message)
          ? BuildResultMessage("Uninstall", exitCode, uninstallLogPath)
          : snapshot.Message,
        UserDetail = snapshot == null ? string.Empty : snapshot.UserDetail,
        Refusal = snapshot == null ? null : snapshot.Refusal,
        LogPath = uninstallLogPath,
        ComponentFailures = snapshot == null ? new List<string>() : (snapshot.ComponentFailures ?? new List<string>()),
        Leftovers = snapshot == null ? new List<LeftoverItem>() : (snapshot.Leftovers ?? new List<LeftoverItem>())
      };
    }

    private static string FindMostRecentLog(string directory, string pattern) {
      if (string.IsNullOrWhiteSpace(directory) || !Directory.Exists(directory)) {
        return null;
      }

      try {
        return Directory
          .GetFiles(directory, pattern, SearchOption.TopDirectoryOnly)
          .OrderByDescending(File.GetLastWriteTimeUtc)
          .FirstOrDefault();
      } catch {
        return null;
      }
    }

    internal static void TryWriteInternalInstallResult(string resultPath, InstallerResult result) {
      if (string.IsNullOrWhiteSpace(resultPath) || result == null) {
        return;
      }

      try {
        var failures = result.ComponentFailures == null
          ? string.Empty
          : string.Join("\n", result.ComponentFailures.Where(item => !string.IsNullOrWhiteSpace(item)));
        var lines = new[] {
          "ExitCode=" + result.ExitCode,
          "MessageB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(result.Message ?? string.Empty)),
          "UserDetailB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(result.UserDetail ?? string.Empty)),
          "RefusalB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(result.Refusal ?? string.Empty)),
          "LogPathB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(result.LogPath ?? string.Empty)),
          "ComponentFailuresB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(failures)),
          "LeftoversB64=" + Convert.ToBase64String(Encoding.UTF8.GetBytes(string.Join("\n",
            (result.Leftovers ?? new List<LeftoverItem>()).Select(item => (item.What ?? string.Empty).Replace("\t", " ").Replace("\n", " ")
              + "\t" + (item.Why ?? string.Empty).Replace("\t", " ").Replace("\n", " "))))),
          "InstallDeferredForRestart=" + (result.InstallDeferredForRestart ? "1" : "0")
        };
        File.WriteAllLines(resultPath, lines, Encoding.UTF8);
      } catch {
      }
    }

    private static InternalInstallResultSnapshot TryReadInternalInstallResult(string resultPath) {
      if (string.IsNullOrWhiteSpace(resultPath) || !File.Exists(resultPath)) {
        return null;
      }

      try {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var line in File.ReadAllLines(resultPath, Encoding.UTF8)) {
          if (string.IsNullOrWhiteSpace(line)) {
            continue;
          }
          var splitIndex = line.IndexOf('=');
          if (splitIndex <= 0) {
            continue;
          }
          var key = line.Substring(0, splitIndex);
          var value = splitIndex + 1 < line.Length ? line.Substring(splitIndex + 1) : string.Empty;
          map[key] = value;
        }

        int parsedExitCode;
        if (!int.TryParse(map.ContainsKey("ExitCode") ? map["ExitCode"] : "0", out parsedExitCode)) {
          parsedExitCode = 0;
        }

        var failures = DecodeBase64Utf8(map, "ComponentFailuresB64")
          .Split(new[] { "\r\n", "\n" }, StringSplitOptions.RemoveEmptyEntries)
          .Select(item => item.Trim())
          .Where(item => item.Length > 0)
          .ToList();

        var leftovers = DecodeBase64Utf8(map, "LeftoversB64")
          .Split(new[] { "\n" }, StringSplitOptions.RemoveEmptyEntries)
          .Select(line => line.Split(new[] { '\t' }, 2))
          .Where(parts => parts.Length == 2)
          .Select(parts => new LeftoverItem { What = parts[0], Why = parts[1] })
          .ToList();

        return new InternalInstallResultSnapshot {
          Leftovers = leftovers,
          ExitCode = parsedExitCode,
          Message = DecodeBase64Utf8(map, "MessageB64"),
          UserDetail = DecodeBase64Utf8(map, "UserDetailB64"),
          Refusal = DecodeBase64Utf8(map, "RefusalB64"),
          LogPath = DecodeBase64Utf8(map, "LogPathB64"),
          ComponentFailures = failures,
          InstallDeferredForRestart =
            map.ContainsKey("InstallDeferredForRestart")
            && map["InstallDeferredForRestart"] == "1"
        };
      } catch {
        return null;
      }
    }

    private static string DecodeBase64Utf8(IDictionary<string, string> values, string key) {
      if (values == null || string.IsNullOrWhiteSpace(key) || !values.ContainsKey(key)) {
        return string.Empty;
      }

      var raw = values[key] ?? string.Empty;
      if (raw.Length == 0) {
        return string.Empty;
      }

      try {
        return Encoding.UTF8.GetString(Convert.FromBase64String(raw));
      } catch {
        return string.Empty;
      }
    }

    private static void TryDeleteFile(string path) {
      if (string.IsNullOrWhiteSpace(path)) {
        return;
      }
      try {
        if (File.Exists(path)) {
          File.Delete(path);
        }
      } catch {
      }
    }

    private static int RunElevatedBootstrapper(IReadOnlyList<string> arguments) {
      var executablePath = Assembly.GetExecutingAssembly().Location;
      var startInfo = new ProcessStartInfo {
        FileName = executablePath,
        Arguments = BuildCommandLine(arguments),
        UseShellExecute = true,
        Verb = "runas",
        WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory
      };

      try {
        using (var process = Process.Start(startInfo)) {
          if (process == null) {
            return 1;
          }
          process.WaitForExit();
          return process.ExitCode;
        }
      } catch (Win32Exception ex) {
        if (ex.NativeErrorCode == 1223) {
          return 1223;
        }
        return ex.NativeErrorCode == 0 ? 1 : ex.NativeErrorCode;
      }
    }

    private static int RunMsiexec(IReadOnlyList<string> arguments, bool hiddenWindow, bool requestElevationIfNeeded) {
      return RunProcess(
        ResolveMsiexecPath(),
        BuildCommandLine(arguments),
        hiddenWindow,
        requestElevationIfNeeded,
        MsiExecTimeoutMilliseconds,
        MsiExecTimeoutExitCode,
        TryGetMsiLogPath(arguments == null ? new List<string>() : arguments.ToList()));
    }

    private static int RunProcess(string executablePath, string arguments, bool hiddenWindow, bool requestElevationIfNeeded) {
      return RunProcess(executablePath, arguments, hiddenWindow, requestElevationIfNeeded, 0, 0, null);
    }

    private static int RunProcess(
      string executablePath,
      string arguments,
      bool hiddenWindow,
      bool requestElevationIfNeeded,
      int timeoutMilliseconds,
      int timeoutExitCode,
      string timeoutLogPath) {
      var shouldElevate = requestElevationIfNeeded && !IsProcessElevated();
      var workingDirectory = AppDomain.CurrentDomain.BaseDirectory;
      try {
        var executableDirectory = Path.GetDirectoryName(NormalizePath(executablePath));
        if (!string.IsNullOrWhiteSpace(executableDirectory) && Directory.Exists(executableDirectory)) {
          workingDirectory = executableDirectory;
        }
      } catch {
      }

      var startInfo = new ProcessStartInfo {
        FileName = executablePath,
        Arguments = arguments ?? string.Empty,
        UseShellExecute = shouldElevate,
        WorkingDirectory = workingDirectory
      };

      if (shouldElevate) {
        startInfo.Verb = "runas";
      } else {
        startInfo.CreateNoWindow = hiddenWindow;
      }

      try {
        using (var process = Process.Start(startInfo)) {
          if (process == null) {
            return 1;
          }
          if (timeoutMilliseconds > 0 && !process.WaitForExit(timeoutMilliseconds)) {
            AppendInstallerLogMessage(
              timeoutLogPath,
              Path.GetFileName(executablePath) + " did not exit within "
              + TimeSpan.FromMilliseconds(timeoutMilliseconds).TotalMinutes.ToString("0")
              + " minutes; terminating process " + process.Id + ".");
            try {
              process.Kill();
            } catch {
            }
            try {
              process.WaitForExit(10000);
            } catch {
            }
            return timeoutExitCode;
          }
          process.WaitForExit();
          return process.ExitCode;
        }
      } catch (Win32Exception ex) {
        if (ex.NativeErrorCode == 1223) {
          return 1223;
        }
        throw;
      }
    }

    private static string ResolveMsiexecPath() {
      var windowsDirectory = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
      if (Environment.Is64BitOperatingSystem && !Environment.Is64BitProcess) {
        return Path.Combine(windowsDirectory, "Sysnative", "msiexec.exe");
      }
      return Path.Combine(windowsDirectory, "System32", "msiexec.exe");
    }

    private static string BuildCommandLine(IEnumerable<string> arguments) {
      return string.Join(" ", arguments.Select(QuoteArgument));
    }

    private static string QuoteArgument(string argument) {
      if (string.IsNullOrEmpty(argument)) {
        return "\"\"";
      }
      string msiPropertyArgument;
      if (TryQuoteMsiPropertyArgument(argument, out msiPropertyArgument)) {
        return msiPropertyArgument;
      }
      if (argument.IndexOfAny(new[] {' ', '\t', '"'}) < 0) {
        return argument;
      }

      var builder = new StringBuilder();
      builder.Append('"');
      var backslashes = 0;
      foreach (var ch in argument) {
        if (ch == '\\') {
          backslashes++;
          continue;
        }

        if (ch == '"') {
          builder.Append('\\', backslashes * 2 + 1);
          builder.Append('"');
          backslashes = 0;
          continue;
        }

        if (backslashes > 0) {
          builder.Append('\\', backslashes);
          backslashes = 0;
        }
        builder.Append(ch);
      }

      if (backslashes > 0) {
        builder.Append('\\', backslashes * 2);
      }
      builder.Append('"');
      return builder.ToString();
    }

    private static string CreatePropertyArgument(string propertyName, string propertyValue) {
      var escaped = (propertyValue ?? string.Empty).Replace("\"", "\"\"");
      return propertyName + "=\"" + escaped + "\"";
    }

    private static bool TryQuoteMsiPropertyArgument(string argument, out string quotedArgument) {
      quotedArgument = null;
      var splitIndex = string.IsNullOrEmpty(argument) ? -1 : argument.IndexOf('=');
      if (splitIndex <= 0 || !IsMsiPropertyName(argument.Substring(0, splitIndex))) {
        return false;
      }

      var propertyName = argument.Substring(0, splitIndex);
      var propertyValue = argument.Substring(splitIndex + 1);
      if (propertyValue.Length >= 2
          && propertyValue[0] == '"'
          && propertyValue[propertyValue.Length - 1] == '"') {
        quotedArgument = argument;
        return true;
      }

      if (propertyValue.IndexOfAny(new[] {' ', '\t', '"'}) < 0) {
        return false;
      }

      quotedArgument = propertyName + "=\"" + propertyValue.Replace("\"", "\"\"") + "\"";
      return true;
    }

    private static bool IsMsiPropertyName(string propertyName) {
      if (string.IsNullOrEmpty(propertyName)) {
        return false;
      }

      foreach (var ch in propertyName) {
        if ((ch < 'A' || ch > 'Z') && (ch < '0' || ch > '9') && ch != '_') {
          return false;
        }
      }

      return true;
    }

    private static bool IsProcessElevated() {
      using (var identity = WindowsIdentity.GetCurrent()) {
        var principal = new WindowsPrincipal(identity);
        return principal.IsInRole(WindowsBuiltInRole.Administrator);
      }
    }

    private static string BuildResultMessage(string operationName, int exitCode, string logPath) {
      if (exitCode == 0 || exitCode == 3010) {
        return operationName + " succeeded.";
      }
      if (exitCode == 1223) {
        return operationName + " cancelled.";
      }

      var message = operationName + " failed (error " + exitCode + ").";
      if (exitCode == 1603) {
        message += " A fatal error occurred during installation. Ensure no Pyrovision processes are running and try again.";
      } else if (exitCode == 1618) {
        message += " Another installation is already in progress. Wait for it to finish, then try again.";
      } else if (exitCode == 1602) {
        message += " The installation was cancelled by the user.";
      } else if (exitCode == 1605) {
        message += " No existing Pyrovision installation was found.";
      }
      if (!string.IsNullOrWhiteSpace(logPath)) {
        message += " Log: " + logPath;
      }
      return message;
    }
  }

  internal static class ShellIdentity {
    internal const string InstallerAppUserModelId = "Vibepollo.Installer";

    private static readonly PropertyKey AppUserModelIdKey =
      new PropertyKey(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 5);
    private static readonly PropertyKey RelaunchCommandKey =
      new PropertyKey(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 2);
    private static readonly PropertyKey RelaunchDisplayNameKey =
      new PropertyKey(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 4);
    private static readonly PropertyKey RelaunchIconKey =
      new PropertyKey(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 3);
    private static readonly Guid PropertyStoreGuid =
      new Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99");

    [ComImport]
    [Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore {
      [PreserveSig] int GetCount(out uint cProps);
      [PreserveSig] int GetAt(uint iProp, out PropertyKey pkey);
      [PreserveSig] int GetValue(ref PropertyKey key, out PropVariant pv);
      [PreserveSig] int SetValue(ref PropertyKey key, ref PropVariant pv);
      [PreserveSig] int Commit();
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PropertyKey {
      public Guid FormatId;
      public uint PropertyId;

      public PropertyKey(Guid formatId, uint propertyId) {
        FormatId = formatId;
        PropertyId = propertyId;
      }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PropVariant : IDisposable {
      private ushort _valueType;
      private ushort _reserved1;
      private ushort _reserved2;
      private ushort _reserved3;
      private IntPtr _pointerValue;
      private int _int32Value;

      public static PropVariant FromString(string value) {
        return new PropVariant {
          _valueType = 31,
          _pointerValue = Marshal.StringToCoTaskMemUni(value ?? string.Empty)
        };
      }

      public void Dispose() {
        PropVariantClear(ref this);
      }
    }

    [DllImport("shell32.dll")]
    private static extern int SHGetPropertyStoreForWindow(
      IntPtr hwnd,
      [In] ref Guid iid,
      [Out, MarshalAs(UnmanagedType.Interface)] out IPropertyStore propertyStore
    );

    [DllImport("ole32.dll")]
    private static extern int PropVariantClear(ref PropVariant propVariant);

    internal static void TryApplyInstallerWindowIdentity(IntPtr windowHandle, string displayName) {
      if (windowHandle == IntPtr.Zero) {
        return;
      }

      try {
        IPropertyStore propertyStore;
        var propertyStoreGuid = PropertyStoreGuid;
        var hr = SHGetPropertyStoreForWindow(windowHandle, ref propertyStoreGuid, out propertyStore);
        if (hr != 0 || propertyStore == null) {
          return;
        }

        try {
          SetStringProperty(propertyStore, AppUserModelIdKey, InstallerAppUserModelId);

          if (!string.IsNullOrWhiteSpace(displayName)) {
            SetStringProperty(propertyStore, RelaunchDisplayNameKey, displayName);
          }

          var executablePath = GetExecutablePath();
          if (!string.IsNullOrWhiteSpace(executablePath)) {
            SetStringProperty(propertyStore, RelaunchCommandKey, QuoteForCommandLine(executablePath));
            SetStringProperty(propertyStore, RelaunchIconKey, executablePath + ",0");
          }

          propertyStore.Commit();
        } finally {
          Marshal.FinalReleaseComObject(propertyStore);
        }
      } catch {
      }
    }

    private static void SetStringProperty(IPropertyStore propertyStore, PropertyKey key, string value) {
      var propVariant = PropVariant.FromString(value);
      try {
        propertyStore.SetValue(ref key, ref propVariant);
      } finally {
        propVariant.Dispose();
      }
    }

    private static string GetExecutablePath() {
      try {
        var entryAssembly = Assembly.GetEntryAssembly();
        if (entryAssembly != null && !string.IsNullOrWhiteSpace(entryAssembly.Location)) {
          return Path.GetFullPath(entryAssembly.Location);
        }
      } catch {
      }

      try {
        using (var process = Process.GetCurrentProcess()) {
          if (process.MainModule != null && !string.IsNullOrWhiteSpace(process.MainModule.FileName)) {
            return Path.GetFullPath(process.MainModule.FileName);
          }
        }
      } catch {
      }

      return string.Empty;
    }

    private static string QuoteForCommandLine(string path) {
      return string.IsNullOrWhiteSpace(path) ? string.Empty : "\"" + path + "\"";
    }
  }

  internal static class ModernFolderPicker {
    private const uint FOS_PICKFOLDERS = 0x00000020;
    private const uint FOS_FORCEFILESYSTEM = 0x00000040;
    private const uint FOS_PATHMUSTEXIST = 0x00000800;
    private const uint SIGDN_FILESYSPATH = 0x80058000;

    [ComImport]
    [Guid("42F85136-DB7E-439C-85F1-E4075D135FC8")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileDialog {
      [PreserveSig] int Show(IntPtr parent);
      void SetFileTypes(uint cFileTypes, IntPtr rgFilterSpec);
      void SetFileTypeIndex(uint iFileType);
      void GetFileTypeIndex(out uint piFileType);
      void Advise(IntPtr pfde, out uint pdwCookie);
      void Unadvise(uint dwCookie);
      void SetOptions(uint fos);
      void GetOptions(out uint pfos);
      void SetDefaultFolder(IShellItem psi);
      void SetFolder(IShellItem psi);
      void GetFolder(out IShellItem ppsi);
      void GetCurrentSelection(out IShellItem ppsi);
      void SetFileName([MarshalAs(UnmanagedType.LPWStr)] string pszName);
      void GetFileName([MarshalAs(UnmanagedType.LPWStr)] out string pszName);
      void SetTitle([MarshalAs(UnmanagedType.LPWStr)] string pszTitle);
      void SetOkButtonLabel([MarshalAs(UnmanagedType.LPWStr)] string pszText);
      void SetFileNameLabel([MarshalAs(UnmanagedType.LPWStr)] string pszLabel);
      void GetResult(out IShellItem ppsi);
      void AddPlace(IShellItem psi, int fdap);
      void SetDefaultExtension([MarshalAs(UnmanagedType.LPWStr)] string pszDefaultExtension);
      void Close(int hr);
      void SetClientGuid(ref Guid guid);
      void ClearClientData();
      void SetFilter(IntPtr pFilter);
    }

    [ComImport]
    [Guid("D57C7288-D4AD-4768-BE02-9D969532D960")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOpenDialog : IFileDialog {
      void GetResults(out IntPtr ppenum);
      void GetSelectedItems(out IntPtr ppsai);
    }

    [ComImport]
    [Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem {
      void BindToHandler(IntPtr pbc, ref Guid bhid, ref Guid riid, out IntPtr ppv);
      void GetParent(out IShellItem ppsi);
      void GetDisplayName(uint sigdnName, out IntPtr ppszName);
      void GetAttributes(uint sfgaoMask, out uint psfgaoAttribs);
      void Compare(IShellItem psi, uint hint, out int piOrder);
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = true)]
    private static extern int SHCreateItemFromParsingName([MarshalAs(UnmanagedType.LPWStr)] string pszPath, IntPtr pbc, [In] ref Guid riid, [Out] out IShellItem ppv);

    public static string TryPickFolder(Window owner, string title, string initialPath) {
      object dialogComObject = null;
      try {
        var dialogType = Type.GetTypeFromCLSID(new Guid("DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7"));
        if (dialogType == null) {
          return null;
        }

        dialogComObject = Activator.CreateInstance(dialogType);
        var dialog = (IFileOpenDialog)dialogComObject;

        uint options;
        dialog.GetOptions(out options);
        options |= FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
        dialog.SetOptions(options);

        if (!string.IsNullOrWhiteSpace(title)) {
          dialog.SetTitle(title);
        }

        var normalizedInitial = NormalizeExistingFolder(initialPath);
        if (!string.IsNullOrWhiteSpace(normalizedInitial)) {
          var iidShellItem = new Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE");
          IShellItem folderItem;
          var hrFolder = SHCreateItemFromParsingName(normalizedInitial, IntPtr.Zero, ref iidShellItem, out folderItem);
          if (hrFolder == 0 && folderItem != null) {
            dialog.SetFolder(folderItem);
          }
        }

        var ownerHandle = owner == null ? IntPtr.Zero : new WindowInteropHelper(owner).Handle;
        var hr = dialog.Show(ownerHandle);
        if (hr != 0) {
          return null;
        }

        IShellItem result;
        dialog.GetResult(out result);
        if (result == null) {
          return null;
        }

        IntPtr pathPtr;
        result.GetDisplayName(SIGDN_FILESYSPATH, out pathPtr);
        if (pathPtr == IntPtr.Zero) {
          return null;
        }

        try {
          return Marshal.PtrToStringUni(pathPtr);
        } finally {
          Marshal.FreeCoTaskMem(pathPtr);
        }
      } catch {
        return null;
      } finally {
        if (dialogComObject != null) {
          try {
            Marshal.FinalReleaseComObject(dialogComObject);
          } catch {
          }
        }
      }
    }

    private static string NormalizeExistingFolder(string path) {
      if (string.IsNullOrWhiteSpace(path)) {
        return null;
      }
      try {
        var full = Path.GetFullPath(path);
        if (Directory.Exists(full)) {
          return full;
        }
        var parent = Path.GetDirectoryName(full);
        if (!string.IsNullOrWhiteSpace(parent) && Directory.Exists(parent)) {
          return parent;
        }
      } catch {
      }
      return null;
    }
  }
}
