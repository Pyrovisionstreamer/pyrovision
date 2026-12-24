using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using PRODUCT_NAMESPACE;

internal static class InstallSuccessRegression {
  static readonly BindingFlags PrivateStatic = BindingFlags.NonPublic | BindingFlags.Static;
  static readonly BindingFlags PrivateInstance = BindingFlags.NonPublic | BindingFlags.Instance;
  static void Check(bool condition, string message) { if (!condition) throw new Exception(message); }
  static T Field<T>(InstallerWindow window, string name) {
    return (T)typeof(InstallerWindow).GetField(name, PrivateInstance).GetValue(window);
  }
  static List<string> Failures(string path) {
    return (List<string>)typeof(InstallerRunner).GetMethod("CollectInstallComponentFailures", PrivateStatic)
      .Invoke(null, new object[] { path, true });
  }
  static bool Reboot(string path) {
    return (bool)typeof(InstallerRunner).GetMethod("InstallLogIndicatesDriverRebootRequired", PrivateStatic)
      .Invoke(null, new object[] { path });
  }
  static void Finish(string directory, string name, int exitCode, string log, string title, bool warning, bool reboot) {
    var result = new InstallerResult {
      Operation = InstallerOperation.Install, ExitCode = exitCode, LogPath = log,
      Message = "Fixture MSI result", ComponentFailures = Failures(log)
    };
    Check(result.Succeeded == (exitCode == 0 || exitCode == 3010), name + ": exit classification");
    Check(result.PartiallySucceeded == (result.Succeeded && warning), name + ": partial success");
    var window = new InstallerWindow(new InstallerArguments());
    Func<Task<InstallerResult>> action = () => Task.FromResult(result);
    var operation = (Task)typeof(InstallerWindow).GetMethod("RunOperationAsync", PrivateInstance)
      .Invoke(window, new object[] { action, "Install", "Installing fixture...", "Fixture complete" });
    // The operation ends on a page (done or error), not a dialog: nothing to answer.
    operation.GetAwaiter().GetResult();
    Check(Field<string>(window, "_pageTitle") == title, name + ": final page title " + Field<string>(window, "_pageTitle"));
    var message = Field<string>(window, "_pageMessage");
    Check(message.Contains("Save the report") == (warning || !result.Succeeded), name + ": support report prompt");
    if (result.Succeeded && !warning) {
      Check(message.Contains("Restart the PC") == reboot, name + ": reboot note");
      Check(!message.Contains("couldn't") && !message.Contains("didn't"), name + ": no alarming message");
    }
    // Render the actual production completion page without showing a window.
    var root = (Grid)window.Content;
    window.Content = null;
    root.Measure(new Size(600, 540)); root.Arrange(new Rect(0, 0, 600, 540)); root.UpdateLayout();
    var bitmap = new RenderTargetBitmap(600, 540, 96, 96, PixelFormats.Pbgra32);
    bitmap.Render(root);
    var encoder = new PngBitmapEncoder(); encoder.Frames.Add(BitmapFrame.Create(bitmap));
    using (var stream = File.Create(Path.Combine(directory, name + ".png"))) encoder.Save(stream);
    Check(window.ProcessExitCode == (result.Succeeded ? 0 : exitCode), name + ": UI exit code");
    window.Close();
    Console.WriteLine(name + ": " + title + ", exit " + exitCode + ", " + result.ComponentFailures.Count + " component diagnostics");
  }
  [STAThread]
  static int Main(string[] args) {
    var directory = args[0];
    var diagnostic = Path.Combine(directory, "shared-unavailable.log");
    Check(File.ReadAllText(diagnostic).Contains("USBIP_TRANSPORT_INFO"), "Readiness detail remains in the MSI log");
    var saved = (string)typeof(InstallerRunner).GetMethod("PersistInstallLog", PrivateStatic)
      .Invoke(null, new object[] { diagnostic, Path.Combine(directory, "log-copy-fixture"), "install" });
    Check(File.ReadAllText(saved) == File.ReadAllText(diagnostic), "Production saved log preserves the informational diagnostic verbatim");
    foreach (var name in new[] { "shared-unavailable", "shared-ready", "new-ready" }) {
      var path = Path.Combine(directory, name + ".log");
      Check(Failures(path).Count == 0 && !Reboot(path), name + ": clean success classification");
      Finish(directory, name, 0, path, "Pyrovision is ready", false, false);
    }
    foreach (var name in new[] { "new-not-ready", "new-reboot" }) {
      var path = Path.Combine(directory, name + ".log");
      Check(Failures(path).Count == 0 && Reboot(path), name + ": reboot remains success");
      Finish(directory, name, 3010, path, "Pyrovision is ready", false, true);
    }
    var failure = Path.Combine(directory, "staging-failed.log");
    Check(Failures(failure).Count > 0, "USB/IP staging error must remain visible");
    Finish(directory, "optional-failure", 0, failure, "Pyrovision is ready", true, false);
    Finish(directory, "msi-failure", 1603, Path.Combine(directory, "new-ready.log"), "Setup couldn't finish", false, false);
    foreach (var marker in new[] { "VIRTUAL_DISPLAY_DRIVER_WARNING", "VIRTUAL_GAMEPAD_DRIVER_WARNING", "CustomAction InstallUsbIpTransport returned actual error code 1603" }) {
      var path = Path.Combine(directory, "required-failure.log");
      File.WriteAllText(path, marker);
      Check(Failures(path).Count > 0, marker + ": genuine component error retained");
    }
    Console.WriteLine("Production log classification and completion UI regressions passed; no installer, service, driver or trust actions executed.");
    return 0;
  }
}
