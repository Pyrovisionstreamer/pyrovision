#Requires -Version 5.1
# Compile and measure the real WPF layout of every setup and uninstall page without showing a
# window or installing anything; each page is saved as a PNG (to -OutputDir, or the test folder).
param([string]$OutputDir = '')
$ErrorActionPreference = 'Stop'
$testDir = Join-Path ([IO.Path]::GetTempPath()) ('vibeshine-layout-' + [Guid]::NewGuid())
[void][IO.Directory]::CreateDirectory($testDir)
$harness = Join-Path $testDir 'LayoutTest.cs'
@'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Reflection;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using VibepolloInstaller;

// Every setup and uninstall page (docs/design/Installer.dc.html, Uninstall.dc.html), laid out at
// the default size and the smallest: footer actions whole and at least 40 px, the body reachable
// by scrolling, every ticked mark centred in its box. Each page is also saved as a PNG at the
// default size, for review.
internal static class LayoutTest {
  static readonly BindingFlags Instance = BindingFlags.Instance | BindingFlags.NonPublic;

  static object Call(InstallerWindow window, string method, params object[] args) {
    foreach (var candidate in typeof(InstallerWindow).GetMethods(Instance)) {
      if (candidate.Name == method && candidate.GetParameters().Length == args.Length) {
        return candidate.Invoke(window, args);
      }
    }
    throw new Exception("No method " + method);
  }

  static T Field<T>(InstallerWindow window, string name) {
    return (T)typeof(InstallerWindow).GetField(name, Instance).GetValue(window);
  }

  static void SetField(InstallerWindow window, string name, object value) {
    typeof(InstallerWindow).GetField(name, Instance).SetValue(window, value);
  }

  // The done page owes the PC its boxes: a close, even of a window never shown, turns Start at login
  // on and starts the installed app. Both are cleared, so the test changes nothing on its PC.
  static void CloseUnchanged(InstallerWindow window) {
    SetField(window, "_startAtLoginOwed", false);
    SetField(window, "_appStartOwed", false);
    window.Close();
  }

  static InstallerResult Result(int exitCode, bool warning, string detail) {
    var result = new InstallerResult();
    result.Operation = InstallerOperation.Install;
    result.ExitCode = exitCode;
    result.Message = "Fixture result";
    result.UserDetail = detail;
    result.ComponentFailures = new List<string>();
    if (warning) {
      result.ComponentFailures.Add("Virtual gamepad driver: fixture warning");
    }
    return result;
  }

  static readonly string[] Pages = {
    "setup-1-welcome", "setup-2-licence", "setup-2b-licence-app-text", "setup-2c-licence-text",
    "setup-1b-driver-options", "setup-3-progress", "setup-4-done", "setup-4b-done-warning-restart",
    "setup-5-error-1618", "setup-5b-error-other-host", "setup-6-upgrade",
    "setup-6b-upgrade-stream", "setup-6c-update-current", "uninstall-1-confirm", "uninstall-1b-confirm-reset", "uninstall-1c-confirm-stream", "uninstall-3b-done-kept", "uninstall-2-progress",
    "uninstall-3-done", "uninstall-4-done-restart", "uninstall-5-not-installed"
  };

  static void Nothing() {
  }

  static int failed;

  // A failed check is reported and the others still run: one run on Windows shows every fault.
  static void Check(string name, Action check) {
    try {
      check();
    } catch (Exception error) {
      ++failed;
      var cause = error is TargetInvocationException && error.InnerException != null ? error.InnerException : error;
      Console.WriteLine("FAILED " + name + ": " + cause.Message);
    }
  }

  // An uninstall page has the drivers' toggles only when the setup was opened to uninstall, or when
  // Pyrovision is installed: always the first, so that a PC without it lays out the same page.
  static InstallerWindow NewWindow(string page) {
    return new InstallerWindow(new InstallerArguments { UninstallUiRequested = page.StartsWith("uninstall-") });
  }

  static void Show(InstallerWindow window, string page) {
    // The window has read what this PC has installed. The pages are laid out for a PC with nothing.
    SetField(window, "_installedProduct", null);
    SetField(window, "_earlierSeparateInstall", false);
    if (page == "setup-1-welcome") Call(window, "ShowWelcomePage");
    else if (page == "setup-1b-driver-options") {
      Call(window, "ShowWelcomePage");
      Call(window, "ShowDriverOptionsAsync");
    }
    else if (page == "setup-2-licence") Call(window, "ShowLicencePage");
    else if (page == "setup-2b-licence-app-text") {
      Call(window, "ShowLicencePage");
      Call(window, "ShowLicenseDialogAsync", "Pyrovision app licence", Field<string>(window, "_appLicenseText"));
    }
    else if (page == "setup-2c-licence-text") {
      Call(window, "ShowLicencePage");
      Call(window, "ShowLicenseDialogAsync", "Pyrovision service licence", Field<string>(window, "_licenseText"));
    }
    else if (page == "setup-3-progress") {
      Call(window, "ShowProgressPage", false);
      Call(window, "SetProgressIndex", 2);
    }
    else if (page == "setup-4-done") Call(window, "ShowDonePage", Result(0, false, null));
    else if (page == "setup-4b-done-warning-restart") Call(window, "ShowDonePage", Result(3010, true, "Fixture log line"));
    else if (page == "setup-5-error-1618") Call(window, "ShowErrorPage", "Setup couldn't finish",
      "Windows is installing something else. Wait until it's done, then try again (code 1618).", true, true, true, null, null);
    else if (page == "setup-5b-error-other-host") Call(window, "ShowErrorPage", "Sunshine is installed",
      InstallerRunner.BuildOtherStreamHostMessage("Sunshine"), true, false, false, "Open Settings", new Action(Nothing));
    else if (page == "setup-6-upgrade") {
      SetField(window, "_earlierSeparateInstall", true);
      Call(window, "ShowUpgradePage");
      Check(page, () => CheckHelp(window, "Pyrovision becomes one app with one entry in Windows Apps. Your pairings, apps and settings stay."));
    }
    else if (page == "setup-6c-update-current") {
      SetField(window, "_bundleVersion", new Version(2, 1, 100, 0));
      SetField(window, "_installedProduct", new InstallerRunner.InstalledProductInfo { Version = new Version(2, 1, 90, 0) });
      Call(window, "ShowUpgradePage");
      Check(page, () => CheckHelp(window, "Your pairings, apps and settings stay."));
    }
    else if (page == "setup-6b-upgrade-stream") {
      SetField(window, "_earlierSeparateInstall", true);
      Call(window, "ShowUpgradePage");
      Call(window, "ShowStreamNote", "Basement Fire TV");
    }
    else if (page == "uninstall-1-confirm") Call(window, "ShowUninstallConfirmPage");
    else if (page == "uninstall-1c-confirm-stream") {
      Call(window, "ShowUninstallConfirmPage");
      Call(window, "ShowStreamNote", "Basement Fire TV");
    }
    else if (page == "uninstall-1b-confirm-reset") {
      Call(window, "ShowUninstallConfirmPage");
      Field<CheckBox>(window, "_removeSettingsCheckBox").IsChecked = true;
    }
    else if (page == "uninstall-3b-done-kept") {
      var kept = Result(0, false, null);
      kept.Leftovers = new List<LeftoverItem> {
        new LeftoverItem { What = "gamepad driver", Why = "installed by another program before Pyrovision" },
        new LeftoverItem { What = "pairings and settings", Why = "you chose to keep them" },
        new LeftoverItem { What = "files Pyrovision didn't make, in its folders (C:\\Program Files\\Pyrovision\\config\\notes.txt)",
          Why = "Pyrovision removes only what it made" }
      };
      Call(window, "ShowUninstallDonePage", kept);
    }
    else if (page == "uninstall-2-progress") {
      Call(window, "ShowProgressPage", true);
      Call(window, "SetProgressIndex", 2);
    }
    else if (page == "uninstall-3-done") Call(window, "ShowUninstallDonePage", Result(0, false, null));
    else if (page == "uninstall-4-done-restart") Call(window, "ShowUninstallDonePage", Result(3010, false, null));
    else if (page == "uninstall-5-not-installed") Call(window, "ShowNotInstalledPage");
    else throw new Exception("Unknown page " + page);
  }

  // The page has one line of help, with these words.
  static void CheckHelp(InstallerWindow window, string text) {
    if (Call(window, "GetInstallActionKind").ToString() != "Upgrade") {
      throw new Exception("one-app: the page isn't an update's");
    }
    var found = new List<string>();
    foreach (var child in ((StackPanel)Field<ScrollViewer>(window, "_bodyScroll").Content).Children) {
      var words = child as TextBlock;
      if (words != null && words.Text.Contains("pairings")) {
        found.Add(words.Text);
      }
    }
    if (found.Count != 1 || found[0] != text) {
      throw new Exception("one-app: the page says \"" + string.Join("\", \"", found) + "\", not \"" + text + "\"");
    }
  }

  static Rect Place(FrameworkElement element, Visual root) {
    return element.TransformToAncestor(root).TransformBounds(new Rect(element.RenderSize));
  }

  // The note has its page's words and is whole between the body and the footer, without scrolling.
  static void CheckNoteInSight(InstallerWindow window, string page) {
    var text = page == "setup-6b-upgrade-stream" ? "A stream to Basement Fire TV is running. Updating ends it."
      : page == "uninstall-1c-confirm-stream" ? "A stream to Basement Fire TV is running. Uninstalling ends it."
      : null;
    var note = Field<Border>(window, "_noteRow").Child as Border;
    if (text == null) {
      if (note != null) {
        throw new Exception(page + ": a note without a stream");
      }
      return;
    }
    var row = note == null ? null : note.Child as DockPanel;
    var words = row == null ? null : row.Children[row.Children.Count - 1] as TextBlock;
    if (words == null || words.Text != text) {
      throw new Exception("stream-note: \"" + text + "\" isn't in its place");
    }
    var scroll = Field<ScrollViewer>(window, "_bodyScroll");
    var footer = Field<Border>(window, "_footer");
    var root = (Visual)VisualTreeHelper.GetParent(footer);
    var place = Place(note, root);
    if (place.Height < 40 || place.Top < Place(scroll, root).Bottom || place.Bottom > Place(footer, root).Top) {
      throw new Exception(page + ": the note is at " + place + ", not between the page and its buttons");
    }
  }

  // The note comes up to two seconds after its page: what is there by then stays where it is. A
  // part can get narrower: in the smallest window the note brings the scroll bar.
  static void CheckNoteMovesNothing(string page, Size size) {
    var window = NewWindow(page);
    Show(window, page);
    var root = (Grid)window.Content;
    window.Content = null;
    root.Measure(size);
    root.Arrange(new Rect(size));
    root.UpdateLayout();
    var parts = new List<FrameworkElement>();
    foreach (var panel in new[] { (StackPanel)Field<ScrollViewer>(window, "_bodyScroll").Content,
        Field<StackPanel>(window, "_footerLeft"), Field<StackPanel>(window, "_footerRight") }) {
      foreach (FrameworkElement part in panel.Children) {
        parts.Add(part);
      }
    }
    var before = new List<Rect>();
    foreach (var part in parts) {
      before.Add(Place(part, root));
    }
    var height = Field<ScrollViewer>(window, "_bodyScroll").ActualHeight;
    Call(window, "ShowStreamNote", "Basement Fire TV");
    root.UpdateLayout();
    if (Field<ScrollViewer>(window, "_bodyScroll").ActualHeight > height - 40) {
      throw new Exception("note-moves: " + page + " at " + size + ": the note took no room from the body");
    }
    for (var i = 0; i < parts.Count; ++i) {
      var now = Place(parts[i], root);
      if (Math.Abs(now.Left - before[i].Left) > 0.1 || Math.Abs(now.Top - before[i].Top) > 0.1) {
        throw new Exception("note-moves: " + page + " at " + size + ": part " + i + " went from " + before[i] + " to " + now);
      }
    }
    CloseUnchanged(window);
  }

  // The first streaming session with a name, else none (the engine's GET /api/session).
  static void CheckStreamNames() {
    var tv = "{\"client_name\":\"Basement Fire TV\",\"client_address\":\"192.0.2.7\",\"state\":\"running\",\"width\":3840,\"hdr\":true}";
    var cases = new[,] {
      { tv, "Basement Fire TV" },
      { tv.Replace("running", "stopped"), null },
      { tv.Replace("running", "stopping"), null },
      { tv.Replace("Basement Fire TV", ""), null },
      { tv.Replace("Basement Fire TV", "") + "," + tv.Replace("Basement", "Bedroom") + "," + tv, "Bedroom Fire TV" },
      { "", null }
    };
    for (var i = 0; i < cases.GetLength(0); ++i) {
      var json = "{\"status\":true,\"app\":{\"id\":7,\"name\":\"Desktop\"},\"encoder\":\"nvenc\",\"sessions\":[" + cases[i, 0] + "]}";
      var name = InstallerRunner.StreamNameFromSession(json);
      if (name != cases[i, 1]) {
        throw new Exception("stream-names: case " + i + " gives " + (name ?? "none"));
      }
    }
  }

  static void CheckScroll(InstallerWindow window, Grid root, string page, Size size) {
    var scroll = Field<ScrollViewer>(window, "_bodyScroll");
    scroll.ScrollToEnd();
    root.UpdateLayout();
    if (Math.Abs(scroll.VerticalOffset - scroll.ScrollableHeight) > 0.1) {
      throw new Exception(page + ": cannot reach the bottom of the page at " + size);
    }
    scroll.ScrollToTop();
    root.UpdateLayout();
  }

  static void CheckFooter(InstallerWindow window, string page, Size size) {
    var buttons = new List<Button>();
    var rows = new[] { Field<StackPanel>(window, "_footerLeft"), Field<StackPanel>(window, "_footerRight") };
    foreach (var row in rows) {
      foreach (var child in row.Children) {
        var button = child as Button;
        if (button != null) {
          buttons.Add(button);
        }
      }
    }
    foreach (var button in buttons) {
      for (var parent = VisualTreeHelper.GetParent(button); parent != null; parent = VisualTreeHelper.GetParent(parent)) {
        var element = parent as FrameworkElement;
        if (element == null) {
          continue;
        }
        var bounds = button.TransformToAncestor(element).TransformBounds(new Rect(button.RenderSize));
        var clipped = bounds.Left < -0.1 || bounds.Top < -0.1
          || bounds.Right > element.ActualWidth + 0.1 || bounds.Bottom > element.ActualHeight + 0.1;
        if (button.ActualHeight < 40 || clipped) {
          throw new Exception(page + ": " + button.Content + " clipped at " + size + " by " + element.GetType().Name);
        }
      }
    }
  }

  // Whether the element and every element above it are Visible. IsVisible cannot be used: the
  // harness never shows the window and detaches the root from it, and WPF reports IsVisible false
  // for anything without a PresentationSource.
  static bool Shown(DependencyObject element) {
    for (var node = element; node != null; node = VisualTreeHelper.GetParent(node)) {
      var ui = node as UIElement;
      if (ui != null && ui.Visibility != Visibility.Visible) {
        return false;
      }
    }
    return true;
  }

  // Every ticked check box's or chosen option's mark sits in the middle of its box (tester 1,
  // release 50: the tick was drawn low and right). Returns how many marks were checked.
  static int CheckMarks(DependencyObject parent, string page) {
    var count = 0;
    for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); ++i) {
      var child = VisualTreeHelper.GetChild(parent, i);
      var toggle = child as System.Windows.Controls.Primitives.ToggleButton;
      if (toggle != null && Shown(toggle) && toggle.IsChecked == true && toggle.Template != null) {
        var box = toggle.Template.FindName("Box", toggle) as Border;
        var mark = toggle.Template.FindName("Mark", toggle) as System.Windows.Shapes.Shape;
        if (box == null || mark == null || mark.Visibility != Visibility.Visible) {
          throw new Exception(page + ": " + toggle.Content + " is ticked without a visible mark");
        }
        var path = mark as System.Windows.Shapes.Path;
        var drawn = path != null
          ? path.Data.GetRenderBounds(new Pen(Brushes.Black, path.StrokeThickness) {
              StartLineCap = path.StrokeStartLineCap, EndLineCap = path.StrokeEndLineCap, LineJoin = path.StrokeLineJoin })
          : new Rect(mark.RenderSize);
        var bounds = mark.TransformToAncestor(box).TransformBounds(drawn);
        var dx = (bounds.Left + bounds.Right) / 2 - box.ActualWidth / 2;
        var dy = (bounds.Top + bounds.Bottom) / 2 - box.ActualHeight / 2;
        if (Math.Abs(dx) > 0.5 || Math.Abs(dy) > 0.5) {
          throw new Exception(page + ": the mark of " + toggle.Content + " is off centre by ("
            + dx.ToString("0.00") + ", " + dy.ToString("0.00") + ")");
        }
        ++count;
      }
      count += CheckMarks(child, page);
    }
    return count;
  }

  static void Save(FrameworkElement root, string path, Size size) {
    var bitmap = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
    bitmap.Render(root);
    var encoder = new PngBitmapEncoder();
    encoder.Frames.Add(BitmapFrame.Create(bitmap));
    using (var stream = File.Create(path)) {
      encoder.Save(stream);
    }
  }

  // Alt+F4 and the taskbar's Close reach OnClosing whatever the title bar's X says (WIN-S10).
  static void CheckBusyClose() {
    var window = new InstallerWindow(new InstallerArguments());
    Show(window, "setup-3-progress");
    foreach (var busy in new[] { true, false }) {
      Call(window, "SetBusyState", busy);
      var closing = new CancelEventArgs();
      Call(window, "OnClosing", closing);
      if (closing.Cancel != busy) {
        throw new Exception("busy-close: a close is " + (closing.Cancel ? "refused" : "let through") + " with busy " + busy);
      }
    }
    CloseUnchanged(window);
  }

  // With a dialog open, Esc and Enter are its own and the page behind takes no key (WIN-S8).
  static void CheckOverlayKeys() {
    var window = new InstallerWindow(new InstallerArguments());
    Show(window, "setup-1b-driver-options");
    Button cancel = null;
    foreach (var child in Field<StackPanel>(window, "_footerRight").Children) {
      var button = child as Button;
      if (button != null && button.IsCancel) {
        cancel = button;
      }
    }
    if (cancel == null) {
      throw new Exception("overlay-keys: the welcome page has no Cancel");
    }
    var primary = Field<Button>(window, "_overlayPrimaryButton");
    if (cancel.IsEnabled || Field<ScrollViewer>(window, "_bodyScroll").IsEnabled || !primary.IsEnabled || !primary.IsCancel || !primary.IsDefault) {
      throw new Exception("overlay-keys: the page behind the dialog takes Esc or Enter");
    }
    Call(window, "ResolveOverlay", "primary");
    if (!cancel.IsEnabled || !Field<ScrollViewer>(window, "_bodyScroll").IsEnabled) {
      throw new Exception("overlay-keys: the page stays disabled after the dialog");
    }
    CloseUnchanged(window);
  }

  // The done page disables Done while it applies the sign-in box: its label stays readable.
  static void CheckDisabledLabel() {
    var window = NewWindow("setup-4-done");
    Show(window, "setup-4-done");
    Call(window, "SetDonePageEnabled", false);
    var root = (Grid)window.Content;
    window.Content = null;
    root.Measure(new Size(600, 540));
    root.Arrange(new Rect(new Size(600, 540)));
    root.UpdateLayout();
    var done = Field<Button>(window, "_doneButton");
    var label = done.Template.FindName("Label", done) as ContentPresenter;
    var words = label == null || VisualTreeHelper.GetChildrenCount(label) == 0 ? null : VisualTreeHelper.GetChild(label, 0);
    if (words == null || done.IsEnabled || !ReferenceEquals(System.Windows.Documents.TextElement.GetForeground(words), PyrovisionTheme.PrimaryDisabledText)) {
      throw new Exception("disabled-label: Done keeps its own colour while it is disabled");
    }
    CloseUnchanged(window);
  }

  // The bar is empty at the first step and then shows the finished ones (WIN-S15), and UI
  // Automation reads them from it (WIN-S1).
  static void CheckProgressTrack() {
    foreach (var uninstall in new[] { false, true }) {
      var window = new InstallerWindow(new InstallerArguments());
      Call(window, "ShowProgressPage", uninstall);
      var count = Field<System.Collections.ICollection>(window, "_progressSteps").Count;
      for (var index = 0; index < count; ++index) {
        Call(window, "SetProgressIndex", index);
        var done = Field<ColumnDefinition>(window, "_progressDoneColumn").Width.Value;
        var left = Field<ColumnDefinition>(window, "_progressLeftColumn").Width.Value;
        if (Math.Abs(done - (double)index / count) > 0.001 || Math.Abs(done + left - 1) > 0.001) {
          throw new Exception("progress-track: " + done + " filled at step " + index + " of " + count);
        }
        var peer = UIElementAutomationPeer.CreatePeerForElement(Field<Border>(window, "_progressTrack"));
        var range = peer.GetPattern(PatternInterface.RangeValue) as IRangeValueProvider;
        if (range == null || range.Value != index || range.Minimum != 0 || range.Maximum != count || !range.IsReadOnly
            || peer.GetAutomationControlType() != AutomationControlType.ProgressBar || peer.GetName().Length == 0) {
          throw new Exception("progress-track: UI Automation doesn't read step " + index + " of " + count);
        }
      }
      CloseUnchanged(window);
    }
  }

  [STAThread]
  static int Main(string[] args) {
    var output = args.Length > 0 ? args[0] : Directory.GetCurrentDirectory();
    Directory.CreateDirectory(output);
    var sizes = new[] { new Size(600, 540), new Size(480, 400) };
    var checks = 0;
    var marks = 0;
    foreach (var page in Pages) {
      foreach (var size in sizes) {
        var name = page + " at " + size;
        Check(name, () => {
          var window = NewWindow(page);
          Show(window, page);
          var root = (Grid)window.Content;
          // Measure independently of the current desktop's resolution and DPI.
          window.Content = null;
          root.Measure(size);
          root.Arrange(new Rect(size));
          root.UpdateLayout();
          Check(name, () => CheckFooter(window, page, size));
          Check(name, () => marks += CheckMarks(root, page));
          Check(name, () => CheckScroll(window, root, page, size));
          Check(name, () => CheckNoteInSight(window, page));
          if (size.Width == 600) {
            Check(name, () => Save(root, Path.Combine(output, page + ".png"), size));
          }
          CloseUnchanged(window);
        });
        ++checks;
      }
    }
    foreach (var page in new[] { "setup-6-upgrade", "setup-6c-update-current", "uninstall-1-confirm", "uninstall-1b-confirm-reset" }) {
      foreach (var size in sizes) {
        Check(page + " at " + size, () => CheckNoteMovesNothing(page, size));
      }
    }
    Check("busy-close", CheckBusyClose);
    Check("overlay-keys", CheckOverlayKeys);
    Check("disabled-label", CheckDisabledLabel);
    Check("stream-names", CheckStreamNames);
    Check("progress-track", CheckProgressTrack);
    // The done pages tick "Open Pyrovision now" and "Start Pyrovision when I sign in".
    if (marks == 0) {
      ++failed;
      Console.WriteLine("FAILED marks: no ticked check box or chosen option was found to measure");
    }
    Console.WriteLine((failed == 0 ? "Passed " : failed + " failed checks in ") + checks + " WPF layout cases and " + marks + " centred marks; page pictures in " + output);
    return failed == 0 ? 0 : 1;
  }
}
'@ | Set-Content -LiteralPath $harness -Encoding UTF8
$framework = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319'
$compilerArgs = @('/nologo', '/target:exe', '/main:LayoutTest', "/out:$testDir/LayoutTest.exe")
foreach ($reference in @('System', 'System.Core', 'System.Data', 'System.Xml', 'System.Xaml', 'System.Windows.Forms', 'System.Runtime.Serialization')) {
    $compilerArgs += "/reference:$framework/$reference.dll"
}
foreach ($reference in @('WindowsBase', 'PresentationCore', 'PresentationFramework', 'UIAutomationProvider', 'UIAutomationTypes')) {
    $compilerArgs += "/reference:$framework/WPF/$reference.dll"
}
$compilerArgs += (Join-Path $PSScriptRoot 'VibeshineInstaller.cs')
$compilerArgs += (Join-Path $PSScriptRoot 'PyrovisionTheme.cs')
$compilerArgs += (Join-Path $PSScriptRoot '..\safe-fs\PyrovisionSafeFs.cs')
$compilerArgs += $harness
& "$framework/csc.exe" @compilerArgs
if ($LASTEXITCODE -ne 0) { throw 'Layout test compilation failed.' }
if ([string]::IsNullOrWhiteSpace($OutputDir)) { $OutputDir = Join-Path $testDir 'pages' }
& "$testDir/LayoutTest.exe" $OutputDir
if ($LASTEXITCODE -ne 0) { throw 'Layout test failed.' }
