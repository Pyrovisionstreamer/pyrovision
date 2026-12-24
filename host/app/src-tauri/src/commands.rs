//! Commands the web UI calls (`invoke`). Errors come back as their message.

use pyrovision_host_core::diagnostics::RedactGroup;
use pyrovision_host_core::health::HealthCheck;
use pyrovision_host_core::host::{
    AppTest, CodeDevice, DriverView, EngineInfo, MoonlightRequests, SettingsInput, UiState,
    UpdateCheckView, UpdateScan,
};
use pyrovision_host_core::model::{AppDetail, AppEntry, SourceKind, SourceRef};
use pyrovision_host_core::picker::{self, PickerApp, SteamLibrary};
use pyrovision_host_core::platform::admin::Driver;
use pyrovision_host_core::report::{Preview, Reports, Saved};
use pyrovision_host_core::store::{DeviceScreen, ScreenSettings, StreamScreen};
use pyrovision_host_core::util::{base64, base64_decode};
use pyrovision_host_core::Host;
use std::collections::HashSet;
use std::sync::Mutex;
use tauri::{Manager, State};

type R<T> = Result<T, String>;

/// The window shows the sentence only; a raw detail goes to the log (`hlog!`: the journal
/// on Linux, the capped log file elsewhere, which the report's host.log reads), never into
/// the toast.
fn msg(e: pyrovision_host_core::Error) -> String {
    e.log_detail("window");
    e.message
}

/// A background task (a picker scan, an icon read) that ended without an answer.
fn task_failed(e: tauri::Error) -> String {
    pyrovision_host_core::hlog!("pyrovision: window task: {e}");
    "Pyrovision Host couldn't finish that. Try again.".into()
}

/// Start `exe` again two seconds from now, outside this process, and quit (the restart
/// button, and the restart after an update replaced the running program; `minimized`
/// starts it in the tray).
#[cfg(target_os = "linux")]
pub fn relaunch(app: &tauri::AppHandle, exe: &str, minimized: bool) -> R<()> {
    let suffix = std::process::id()
        ^ (std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .subsec_nanos()
            & 0xff_ffff);
    let argv = pyrovision_host_core::updates::relaunch_argv(exe, suffix & 0xff_ffff, minimized);
    let out = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .map_err(|e| restart_failed(format_args!("{}: {e}", argv[0])))?;
    if !out.status.success() {
        return Err(restart_failed(String::from_utf8_lossy(&out.stderr).trim()));
    }
    app.exit(0);
    Ok(())
}

/// "Restart Pyrovision Host" didn't get going: why goes to the log.
#[cfg(target_os = "linux")]
fn restart_failed(why: impl std::fmt::Display) -> String {
    pyrovision_host_core::hlog!("pyrovision: couldn't schedule the restart: {why}");
    "Couldn't restart Pyrovision Host. Quit and reopen it.".into()
}

fn kind(s: &str) -> R<SourceKind> {
    match s {
        "display" => Ok(SourceKind::Display),
        "program" => Ok(SourceKind::Program),
        "screen" => Ok(SourceKind::Screen),
        _ => Err(format!("Unknown source kind {s}")),
    }
}

#[tauri::command]
pub async fn get_state(host: State<'_, Host>) -> R<UiState> {
    host.ui_state().await.map_err(msg)
}

#[tauri::command]
pub async fn select_source(host: State<'_, Host>, kind: String, id: String) -> R<()> {
    let kind = self::kind(&kind)?;
    host.select(SourceRef { kind, id })
        .await
        .map(|_| ())
        .map_err(msg)
}

#[tauri::command]
pub async fn rename_display(host: State<'_, Host>, id: String, name: String) -> R<()> {
    host.rename_display(&id, &name)
        .await
        .map(|_| ())
        .map_err(msg)
}

#[tauri::command]
pub async fn set_display_hidden(host: State<'_, Host>, id: String, hidden: bool) -> R<()> {
    host.set_display_hidden(&id, hidden).await.map_err(msg)
}

#[tauri::command]
pub async fn set_screen(
    host: State<'_, Host>,
    width: u32,
    height: u32,
    fps: u32,
    match_tv: bool,
) -> R<bool> {
    // true: saved, applies the next time the TV screen is made (a program runs on it)
    host.set_screen(ScreenSettings {
        width,
        height,
        fps,
        match_tv,
    })
    .await
    .map_err(msg)
}

/// Settings › Streaming: what devices see.
#[tauri::command]
pub async fn set_stream_screen(host: State<'_, Host>, screen: StreamScreen) -> R<()> {
    host.set_stream_screen(screen).await.map_err(msg)
}

/// A device row's own screen choice (`null`: follow the PC setting).
#[tauri::command]
pub async fn set_device_screen(
    host: State<'_, Host>,
    device_id: String,
    screen: Option<DeviceScreen>,
) -> R<()> {
    host.set_device_screen(&device_id, screen)
        .await
        .map_err(msg)
}

#[tauri::command]
pub fn dismiss_screen_notice(host: State<'_, Host>) -> R<()> {
    host.dismiss_screen_notice().map_err(msg)
}

/// End the stream for every device and the app ("End for everyone").
#[tauri::command]
pub async fn stop_stream(host: State<'_, Host>) -> R<()> {
    host.quit().await.map_err(msg)
}

/// End one device's stream; the app and the other devices keep streaming.
#[tauri::command]
pub async fn disconnect_session(host: State<'_, Host>, client_uuid: String) -> R<()> {
    host.disconnect(&client_uuid).await.map_err(msg)
}

#[tauri::command]
pub async fn apply_profile(host: State<'_, Host>, id: String) -> R<()> {
    host.apply_profile(&id).await.map_err(msg)
}

#[tauri::command]
pub async fn restart_engine(host: State<'_, Host>) -> R<()> {
    host.restart_engine().await.map_err(msg)
}

#[tauri::command]
pub async fn start_engine(host: State<'_, Host>) -> R<()> {
    host.start_engine().await.map_err(msg)
}

#[tauri::command]
pub async fn stop_engine(host: State<'_, Host>) -> R<()> {
    host.stop_engine().await.map_err(msg)
}

/// Windows: end the stream so an action's approval prompt (UAC) shows at the PC, not on the
/// streaming device. Returns once no stream is left.
#[tauri::command]
pub async fn end_stream_for_approval(host: State<'_, Host>) -> R<()> {
    host.end_stream_for_approval().await.map_err(msg)
}

/// The engine service and package versions, read now (Settings opens).
#[tauri::command]
pub async fn engine_info(host: State<'_, Host>) -> R<EngineInfo> {
    Ok(host.refresh_engine_info().await)
}

#[tauri::command]
pub fn set_stop_engine_on_quit(host: State<'_, Host>, on: bool) -> R<()> {
    host.set_stop_engine_on_quit(on).map_err(msg)
}

/// Pyrovision packages in a folder or next to a package file (Settings > Updates).
#[tauri::command]
pub async fn scan_updates(host: State<'_, Host>, path: String) -> R<UpdateScan> {
    host.scan_updates(&path).await.map_err(msg)
}

/// Hand a package set to the auto-installer; progress comes as `config` events.
#[tauri::command]
pub async fn start_update(host: State<'_, Host>, paths: Vec<String>) -> R<()> {
    host.start_update(paths).await.map_err(msg)
}

/// Settings › Updates "Check now" (works with automatic checks off).
#[tauri::command]
pub async fn check_updates_now(host: State<'_, Host>) -> R<UpdateCheckView> {
    host.check_for_updates().await.map_err(msg)
}

/// Settings › Updates "Install" (Windows): the offered release, if it is still `version_code`.
#[tauri::command]
pub async fn install_update(host: State<'_, Host>, version_code: u64) -> R<UpdateCheckView> {
    host.install_update(version_code).await.map_err(msg)
}

/// A driver row's "Turn on" or "Turn off" (Windows).
#[tauri::command]
pub async fn switch_driver(host: State<'_, Host>, driver: Driver, on: bool) -> R<DriverView> {
    host.switch_driver(driver, on).await.map_err(msg)
}

/// Settings › Updates "Check for updates automatically".
#[tauri::command]
pub fn set_update_auto(host: State<'_, Host>, on: bool) -> R<()> {
    host.set_update_auto(on).map_err(msg)
}

/// "Download": the signed manifest's release page, in the browser.
#[tauri::command]
pub fn open_update_page(host: State<'_, Host>) -> R<()> {
    host.open_update_page().map_err(msg)
}

/// The page the tray asked for before the window's script was there to hear it.
#[derive(Default)]
pub struct PendingPage(pub Mutex<Option<String>>);

#[tauri::command]
pub fn take_pending_page(pending: State<'_, PendingPage>) -> Option<String> {
    pending.0.lock().unwrap().take()
}

/// What the tray had to say before the window's script was there to hear it (a Quit that
/// stopped short, say, with the Host started `--minimized`).
#[derive(Default)]
pub struct PendingNotice(pub Mutex<Option<String>>);

#[tauri::command]
pub fn take_pending_notice(pending: State<'_, PendingNotice>) -> Option<String> {
    pending.0.lock().unwrap().take()
}

/// Quit and start the installed Host again (after its package was updated).
#[tauri::command]
pub fn restart_host(app: tauri::AppHandle) -> R<()> {
    #[cfg(target_os = "linux")]
    {
        let exe = pyrovision_host_core::platform::linux::installed_exe()
            .ok_or("Only the installed Pyrovision Host can restart itself. Quit and reopen it.")?;
        relaunch(&app, &exe, false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        Err("Quit and reopen Pyrovision Host.".into())
    }
}

#[tauri::command]
pub async fn approve_pairing(host: State<'_, Host>, request_id: String) -> R<()> {
    host.approve_pairing(&request_id)
        .await
        .map(|_| ())
        .map_err(msg)
}

#[tauri::command]
pub fn deny_pairing(host: State<'_, Host>, request_id: String) -> R<()> {
    host.deny_pairing(&request_id).map_err(msg)
}

/// Devices: the Moonlight clients waiting for a PIN (the window polls this while it shows them).
#[tauri::command]
pub async fn moonlight_requests(host: State<'_, Host>) -> R<MoonlightRequests> {
    Ok(host.moonlight_requests().await)
}

/// Devices: the PIN a Moonlight shows; waits for its handshake. Returns the name it got.
#[tauri::command]
pub async fn pair_moonlight(
    host: State<'_, Host>,
    id: String,
    pin: String,
    name: String,
) -> R<String> {
    host.pair_moonlight(&id, &pin, &name).await.map_err(msg)
}

/// Devices: those paired with a code.
#[tauri::command]
pub async fn code_devices(host: State<'_, Host>) -> R<Vec<CodeDevice>> {
    host.code_devices().await.map_err(msg)
}

#[tauri::command]
pub async fn unpair_code_device(host: State<'_, Host>, uuid: String) -> R<()> {
    host.unpair_code_device(&uuid).await.map_err(msg)
}

#[tauri::command]
pub async fn rename_code_device(host: State<'_, Host>, uuid: String, name: String) -> R<String> {
    host.rename_code_device(&uuid, &name).await.map_err(msg)
}

/// Health (Windows): end any stream and put the PC's monitors back.
#[tauri::command]
pub async fn restore_displays(host: State<'_, Host>) -> R<()> {
    host.restore_displays().await.map_err(msg)
}

/// Health: the engine's recent log.
#[tauri::command]
pub async fn engine_log_view(host: State<'_, Host>) -> R<String> {
    host.engine_log_view().await.map_err(msg)
}

#[tauri::command]
pub async fn cancel_moonlight(host: State<'_, Host>, id: String) -> R<()> {
    host.cancel_moonlight(&id).await.map_err(msg)
}

#[tauri::command]
pub fn rename_device(host: State<'_, Host>, device_id: String, name: String) -> R<()> {
    host.rename_device(&device_id, &name).map_err(msg)
}

/// Settings › Advanced › "Encryption key".
#[tauri::command]
pub async fn reset_link_identity(host: State<'_, Host>) -> R<()> {
    host.reset_link_identity().map_err(msg)
}

#[tauri::command]
pub async fn unpair_device(host: State<'_, Host>, device_id: String) -> R<()> {
    host.unpair(&device_id).await.map_err(msg)
}

#[tauri::command]
pub async fn run_health(host: State<'_, Host>) -> R<Vec<HealthCheck>> {
    Ok(host.health().await)
}

/// Only ever reached from a click on the fix button.
#[tauri::command]
pub async fn run_fix(app: tauri::AppHandle, host: State<'_, Host>, id: String) -> R<()> {
    // GNOME (P1.12 B8): the engine asks with no parent window, so GNOME may draw its
    // screen-sharing window over the Host's yet leave the keys and clicks with the Host.
    // Minimized, the Host is out of its way; shown again when the fix fails
    let window = host
        .fix_opens_gnome_share(&id)
        .then(|| app.get_webview_window("main"))
        .flatten();
    with_window_aside(window.as_ref(), async {
        host.run_fix(&id).await.map_err(msg)
    })
    .await
}

/// A window [`run_fix`] puts out of the way during a fix.
trait Aside {
    fn put_aside(&self);
    fn bring_back(&self);
}

impl<Rt: tauri::Runtime> Aside for tauri::WebviewWindow<Rt> {
    fn put_aside(&self) {
        let _ = self.minimize();
    }
    fn bring_back(&self) {
        let _ = self.unminimize();
        let _ = self.set_focus();
    }
}

/// `fix` with `window` minimized, brought back when the fix fails so its error is seen. That
/// GNOME on Wayland really raises it again is not tested (FIX-HOST review low 1).
async fn with_window_aside<W: Aside>(
    window: Option<&W>,
    fix: impl std::future::Future<Output = R<()>>,
) -> R<()> {
    if let Some(w) = window {
        w.put_aside();
    }
    let r = fix.await;
    if let (Err(_), Some(w)) = (&r, window) {
        w.bring_back();
    }
    r
}

#[tauri::command]
pub fn save_settings(host: State<'_, Host>, input: SettingsInput) -> R<()> {
    host.save_settings(input).map_err(msg)
}

#[tauri::command]
pub async fn set_autostart(host: State<'_, Host>, on: bool) -> R<()> {
    host.set_autostart(on).await.map_err(msg)
}

/// A JPEG thumbnail as a data URL, or `None` when there is none.
#[tauri::command]
pub async fn thumbnail(host: State<'_, Host>, kind: String, id: String) -> R<Option<String>> {
    let img = if kind == "current" {
        host.current_thumbnail().await
    } else {
        host.thumbnail(self::kind(&kind)?, &id).await
    };
    Ok(img
        .ok()
        .map(|b| format!("data:image/jpeg;base64,{}", base64(&b))))
}

// ------------------------------------------------------------ Apps

/// Icon paths the picker listed. Reading an icon by path is allowed only for these, so the
/// web UI can't read arbitrary files through `picker_icon` / `set_app_icon_file`.
#[derive(Default)]
pub struct PickerIcons(pub Mutex<HashSet<String>>);

impl PickerIcons {
    fn remember<'a>(&self, apps: impl IntoIterator<Item = &'a PickerApp>) {
        let mut set = self.0.lock().unwrap();
        set.extend(apps.into_iter().filter_map(|a| a.icon.clone()));
    }

    fn allowed(&self, path: &str) -> bool {
        self.0.lock().unwrap().contains(path)
    }
}

fn data_url(bytes: &[u8], mime: &str) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

/// All the user's apps (hidden ones too) with their live state.
#[tauri::command]
pub async fn list_apps(host: State<'_, Host>) -> R<Vec<AppDetail>> {
    host.ui_sources().await.map(|s| s.apps).map_err(msg)
}

#[tauri::command]
pub fn add_app(host: State<'_, Host>, entry: AppEntry) -> R<AppEntry> {
    host.add_app(entry).map_err(msg)
}

#[tauri::command]
pub fn update_app(host: State<'_, Host>, entry: AppEntry) -> R<AppEntry> {
    host.update_app(entry).map_err(msg)
}

#[tauri::command]
pub fn delete_app(host: State<'_, Host>, id: String) -> R<()> {
    host.delete_app(&id).map_err(msg)
}

#[tauri::command]
pub fn reorder_apps(host: State<'_, Host>, ids: Vec<String>) -> R<()> {
    host.reorder_apps(&ids).map_err(msg)
}

/// An icon the user chose (PNG or JPEG, at most 1 MB) as base64 or a data: URL.
#[tauri::command]
pub fn set_app_icon(host: State<'_, Host>, id: String, data: String) -> R<()> {
    let bytes =
        base64_decode(&data).ok_or("Pyrovision Host can't read that icon. Pick a PNG or JPEG.")?;
    host.set_app_icon(&id, bytes).map_err(msg)
}

/// The icon the picker found for the app (only a path from a picker listing).
#[tauri::command]
pub async fn set_app_icon_file(
    host: State<'_, Host>,
    icons: State<'_, PickerIcons>,
    id: String,
    path: String,
) -> R<()> {
    if !icons.allowed(&path) {
        return Err("Unknown icon".into());
    }
    let (bytes, _) = tauri::async_runtime::spawn_blocking(move || picker::read_icon(path.as_ref()))
        .await
        .map_err(task_failed)?
        .ok_or("Pyrovision Host can't read that icon. Pick a PNG or JPEG.")?;
    host.set_app_icon(&id, bytes).map_err(msg)
}

/// The app's stored icon as a data: URL, or `None`.
#[tauri::command]
pub fn app_icon(host: State<'_, Host>, id: String) -> R<Option<String>> {
    Ok(host.app_icon(&id).ok().map(|(b, mime)| data_url(&b, mime)))
}

/// "Test": starts the app (unless it runs) and reports the window it would stream. Never
/// moves a window or creates the Pyrovision screen.
#[tauri::command]
pub async fn test_app(host: State<'_, Host>, id: String) -> R<AppTest> {
    host.test_app(&id).await.map_err(msg)
}

#[tauri::command]
pub async fn picker_installed(icons: State<'_, PickerIcons>) -> R<Vec<PickerApp>> {
    let apps = tauri::async_runtime::spawn_blocking(picker::installed_apps)
        .await
        .map_err(task_failed)?;
    icons.remember(&apps);
    Ok(apps)
}

#[tauri::command]
pub async fn picker_steam(icons: State<'_, PickerIcons>) -> R<SteamLibrary> {
    let lib = tauri::async_runtime::spawn_blocking(picker::steam_library)
        .await
        .map_err(task_failed)?;
    icons.remember(lib.games.iter().chain(lib.big_picture.iter()));
    Ok(lib)
}

/// A picker icon as a data: URL (only paths from a picker listing).
#[tauri::command]
pub async fn picker_icon(icons: State<'_, PickerIcons>, path: String) -> R<Option<String>> {
    if !icons.allowed(&path) {
        return Ok(None);
    }
    let img = tauri::async_runtime::spawn_blocking(move || picker::read_icon(path.as_ref()))
        .await
        .map_err(task_failed)?;
    Ok(img.map(|(b, mime)| data_url(&b, mime)))
}

// ------------------------------------------------------------------ Send a report…

/// "Send a report…": collect the diagnostics bundle in memory and preview it with every
/// personal detail removed (`pyrovision_host_core::report`). Nothing is written or sent.
#[tauri::command]
pub async fn report_prepare(host: State<'_, Host>, reports: State<'_, Reports>) -> R<Preview> {
    reports.prepare(&host).await.map_err(msg)
}

/// The preview with these kinds of personal details removed.
#[tauri::command]
pub async fn report_preview(
    reports: State<'_, Reports>,
    id: u64,
    remove: Vec<RedactGroup>,
) -> R<Preview> {
    reports.preview(id, &remove).await.map_err(msg)
}

/// One file's whole text as it will be saved.
#[tauri::command]
pub async fn report_file(
    reports: State<'_, Reports>,
    id: u64,
    remove: Vec<RedactGroup>,
    name: String,
) -> R<String> {
    reports.file(id, &remove, &name).await.map_err(msg)
}

/// Save the report as a zip under the Host's state folder.
#[tauri::command]
pub async fn report_save(
    host: State<'_, Host>,
    reports: State<'_, Reports>,
    id: u64,
    remove: Vec<RedactGroup>,
) -> R<Saved> {
    reports.save(&host, id, &remove).await.map_err(msg)
}

/// Open the browser at the build's prefilled new-issue form (only that page: the private
/// tester repo's, or the public repository's in a public build). Uploads nothing.
#[tauri::command]
pub async fn report_open_form(host: State<'_, Host>, reports: State<'_, Reports>) -> R<()> {
    reports.open_form(&host).await.map(|_| ()).map_err(msg)
}

/// Open the folder that holds the saved report.
#[tauri::command]
pub async fn report_show_file(host: State<'_, Host>, reports: State<'_, Reports>) -> R<()> {
    reports.show_file(&host).await.map_err(msg)
}

/// The dialog closed: forget its collected draft (another draft's id changes nothing).
#[tauri::command]
pub fn report_close(reports: State<'_, Reports>, id: u64) {
    reports.close(id);
}

// ------------------------------------------------------------ Settings › Remove Pyrovision (Linux)

/// What `pacman -R pyrovision` leaves: the user's items and the root auto-installer's.
#[tauri::command]
pub fn leftovers(host: State<'_, Host>) -> R<pyrovision_host_core::leftovers::Leftovers> {
    #[cfg(target_os = "linux")]
    {
        use pyrovision_host_core::leftovers;
        Ok(host.scan_leftovers(&leftovers::UserEnv::current(), std::path::Path::new("/")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = host;
        Err("Not on Windows. Uninstall Pyrovision from Settings › Apps.".into())
    }
}

/// Remove the chosen user items (ids only; the paths are worked out in the core). First as
/// Quit does: streams close and the engine stops, and from then on nothing starts it again;
/// when the engine isn't confirmed stopped, nothing is removed and the error says what to do.
/// Each item's result comes back; the window then offers only Quit, and `main` goes over the
/// same items once more after the window closed, after confirming the engine stopped again.
#[tauri::command]
pub async fn remove_pyrovision(
    host: State<'_, Host>,
    ids: Vec<String>,
) -> R<pyrovision_host_core::leftovers::Outcome> {
    #[cfg(target_os = "linux")]
    {
        pyrovision_host_core::hlog!("pyrovision: removing {}", ids.join(", "));
        host.remove_leftovers(ids).await.map_err(msg)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (host, ids);
        Err("Not on Windows. Uninstall Pyrovision from Settings › Apps.".into())
    }
}

/// Quit as the tray's Quit does, from Settings where the desktop shows no tray (P1.11).
#[tauri::command]
pub fn quit_from_window(app: tauri::AppHandle, host: State<'_, Host>) {
    crate::tray::quit(&app, host.inner().clone());
}

/// Quit now (Remove Pyrovision's last step when something stayed).
#[tauri::command]
pub fn quit_host(app: tauri::AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::{with_window_aside, Aside};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Window(RefCell<Vec<&'static str>>);

    impl Aside for Window {
        fn put_aside(&self) {
            self.0.borrow_mut().push("aside");
        }
        fn bring_back(&self) {
            self.0.borrow_mut().push("back");
        }
    }

    /// GNOME's screen-sharing fix (P1.12 B8): the Host is minimized during the fix and comes
    /// back only when the fix fails, so its error toast is in sight.
    #[test]
    fn a_failed_fix_brings_the_window_back() {
        let run = |w: Option<&Window>, r: Result<(), String>| {
            tauri::async_runtime::block_on(with_window_aside(w, async { r }))
        };
        let w = Window::default();
        assert_eq!(run(Some(&w), Err("no".into())), Err("no".into()));
        assert_eq!(*w.0.borrow(), ["aside", "back"]);
        let w = Window::default();
        assert_eq!(run(Some(&w), Ok(())), Ok(()));
        assert_eq!(*w.0.borrow(), ["aside"]);
        // Other fixes leave the window alone
        assert_eq!(run(None, Err("no".into())), Err("no".into()));
    }
}
