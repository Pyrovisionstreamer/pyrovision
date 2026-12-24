//! Tray icon: streaming state, quick source switch, stop stream (requirements §2.4 item 6).

use pyrovision_host_core::error::Code;
use pyrovision_host_core::host::{UiState, PIN_REFUSAL_KEPT};
use pyrovision_host_core::model::{SourceKind, SourceRef, Status};
use pyrovision_host_core::platform::PointerSide;
use pyrovision_host_core::Host;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindowBuilder};

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray.png");
const ICON_LIVE: &[u8] = include_bytes!("../icons/tray-live.png");
pub const TRAY_ID: &str = "pyrovision";
/// How long Quit waits for the engine to stop (when the user chose that) before exiting.
const QUIT_WAIT: Duration = Duration::from_secs(5);

/// Shows the main window, creating it the first time (optimization plan H-2: the window
/// is `create: false` in tauri.conf.json, so a tray-only session never starts WebKit's
/// processes, about 370 MB). Closing hides it; see main.rs.
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    let window = app.get_webview_window("main").or_else(|| {
        let config = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == "main")?;
        match WebviewWindowBuilder::from_config(app, config).and_then(|b| b.build()) {
            Ok(w) => Some(w),
            Err(e) => {
                pyrovision_host_core::hlog!("pyrovision: can't open the window: {e}");
                None
            }
        }
    });
    if let Some(w) = window {
        // Only a window that exists makes the Host poll at the "UI visible" rate
        if let Some(host) = app.try_state::<Host>() {
            host.set_ui_visible(true);
        }
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// A TV asks to pair (VM 0020 B2, where the code expired unseen; the gate in main.rs decides
/// when). A pairing request never maps, shows, restores or focuses the window, so nothing covers
/// or interrupts a game (coordinator, review 5: a window shown behind tao's back broke its own
/// state):
/// - closed to the tray, or never made: the tray says who wants to pair (its tooltip, and the
///   menu's first item, which opens Devices: `build_menu`); on Windows also a notification, which
///   opens Devices when selected while it is on screen (Focus Assist / Do Not Disturb hold it back
///   during a fullscreen game). The next open of the window lands on Devices (PendingPage);
/// - minimized: as closed to the tray (the notification, the next restore lands on Devices),
///   and its taskbar button flashes (VM 0021 #6);
/// - on screen: its taskbar button flashes (Windows) or the urgency hint is set (Linux), and the
///   page shows a toast that opens Devices.
pub fn ask_to_pair<R: Runtime>(app: &AppHandle<R>, name: &str) {
    let window = app.get_webview_window("main");
    // Minimized is out of sight too (VM 0021 #6: Windows reports a minimized window visible, so
    // it only flashed): it gets the notification as well, and its taskbar button flashes
    let minimized = window
        .as_ref()
        .is_some_and(|w| w.is_minimized().unwrap_or(false));
    let on_screen = !minimized
        && window
            .as_ref()
            .is_some_and(|w| w.is_visible().unwrap_or(false));
    if on_screen || minimized {
        if let Some(w) = &window {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
        }
    }
    if on_screen {
        return;
    }
    // A window made later asks for the page once its script runs; one that exists hidden or
    // minimized gets the event (and keeps it out of sight: nothing is restored)
    *app.state::<crate::commands::PendingPage>()
        .0
        .lock()
        .unwrap() = Some("tvs".into());
    let _ = app.emit(
        "pv-event",
        serde_json::json!({ "type": "open_page", "page": "tvs" }),
    );
    #[cfg(windows)]
    notify_pairing(app, name);
    #[cfg(not(windows))]
    let _ = name;
}

/// Opens the window on Devices, where the code is (the user asked: the tray item, the notification).
pub fn open_devices<R: Runtime>(app: &AppHandle<R>) {
    *app.state::<crate::commands::PendingPage>()
        .0
        .lock()
        .unwrap() = Some("tvs".into());
    show_main(app);
    let _ = app.emit(
        "pv-event",
        serde_json::json!({ "type": "open_page", "page": "tvs" }),
    );
}

/// Windows: "<name> wants to pair" as a native notification (tauri-plugin-notification). The
/// plugin reports a click on it while it is on screen (main.rs `on_action` opens Devices).
#[cfg(windows)]
fn notify_pairing<R: Runtime>(app: &AppHandle<R>, name: &str) {
    use tauri_plugin_notification::NotificationExt;
    let shown = app
        .notification()
        .builder()
        .title(format!("{name} wants to pair"))
        .body("Select to see the code in Pyrovision Host.")
        .show();
    match shown {
        Ok(()) => pyrovision_host_core::hlog!("pyrovision: pairing: notification shown for {name}"),
        Err(e) => pyrovision_host_core::hlog!("pyrovision: pairing: no notification: {e}"),
    }
}

/// No TV waits for its code and no refused relayed PIN waits for one: the pairing notifications
/// have nothing left to open.
pub fn pairing_toasts_done(pending: usize, refusals: usize) -> bool {
    pending == 0 && refusals == 0
}

/// When to look again whether [`pairing_toasts_done`]: a moment after the next code expires or
/// the oldest refusal is dropped, whichever is sooner (neither emits an event). `None` when
/// nothing waits.
pub fn pairing_toasts_next_check(
    pending_expiry: Option<u64>,
    refusal_ages: &[Duration],
) -> Option<Duration> {
    let code = pending_expiry.map(Duration::from_secs);
    // An age read after `pin_refusals` filtered can be past the limit already
    let refusal = refusal_ages
        .iter()
        .max()
        .map(|age| PIN_REFUSAL_KEPT.saturating_sub(*age));
    let first = code.into_iter().chain(refusal).min()?;
    Some(first + Duration::from_secs(1))
}

/// [`pairing_toasts_next_check`] for what waits at `host` now, as a moment for the event loop.
pub fn pairing_toasts_due(host: &Host) -> Option<tokio::time::Instant> {
    let pending = host.pending_pairings().iter().map(|r| r.expires_in).min();
    let ages: Vec<Duration> = host.pin_refusals().iter().map(|r| r.at.elapsed()).collect();
    pairing_toasts_next_check(pending, &ages).map(|wait| tokio::time::Instant::now() + wait)
}

/// Windows: takes the pairing notifications out of the notification center, where a click on one
/// does nothing. It clears every notification of the app; pairing is the only kind there is.
/// Works only in the installed build: the plugin sets the app's identity outside `target/`.
/// Only the event loop in main.rs calls it: it also shows a new request's notification, so a
/// clear can't take away one shown after the loop looked.
pub fn withdraw_pairing_toasts<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::UI::Notifications::ToastNotificationManager;
        let id = HSTRING::from(app.config().identifier.as_str());
        if let Err(e) = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&id)) {
            pyrovision_host_core::hlog!("pyrovision: pairing: notifications not cleared: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

fn status_line(s: &Status, screens_off_for: Option<&str>) -> String {
    if !s.engine.running {
        return "Pyrovision service not reachable".into();
    }
    if !s.streaming {
        if let Some(name) = screens_off_for {
            // Windows, exclusive layout: the game keeps the engine's display (owner decision)
            // (the End stream item below says how to get them back)
            return format!("PC monitors off while {name} runs");
        }
        return "Not streaming".into();
    }
    let who = s.streaming_to();
    match (who, &s.latency_ms) {
        // One device: its latency; several: each has its own (the window lists them)
        (Some(who), Some(l)) if s.sessions.len() <= 1 => {
            format!("Streaming to {who} · PC {:.1} ms", l.host_avg)
        }
        (Some(who), _) => format!("Streaming to {who}"),
        (None, _) => "Streaming".into(),
    }
}

/// Devices streaming now: switching a source changes the picture for all of them.
fn watchers(ui: &UiState) -> usize {
    if ui.status.streaming {
        ui.status.sessions.len()
    } else {
        0
    }
}

/// The status's part of [`signature`]: what of it decides the entries. The status line isn't in
/// it: [`update`] changes that in place.
fn status_key(status: &Status) -> String {
    let mut s = format!("{}|", status.streaming);
    // One device is named only in the status line; several have an item each
    if status.streaming && status.sessions.len() > 1 {
        for sess in &status.sessions {
            s.push_str(&format!(
                "s{}{};",
                sess.client_name,
                sess.client_uuid.as_deref().unwrap_or("")
            ));
        }
    }
    s
}

/// The menu's entries, without the status line's text; the menu is rebuilt only when this changes.
fn signature(ui: &UiState) -> String {
    let mut s = format!(
        "{}|{}|{:?}|",
        status_key(&ui.status),
        pointer_label(ui).unwrap_or_default(),
        ui.screens_off_for
    );
    if let Some(label) = update_label(ui) {
        s.push_str(&label);
    }
    for p in &ui.pending {
        s.push_str(&format!("p{};", p.request_id));
    }
    for d in &ui.sources.displays {
        s.push_str(&format!(
            "d{}{}{}{};",
            d.view.id, d.view.name, d.view.active, d.hidden
        ));
    }
    for p in &ui.sources.programs {
        s.push_str(&format!("p{}{}{};", p.view.id, p.view.title, p.view.active));
    }
    s
}

/// "Version X is available" while the last update check found a newer version.
fn update_label(ui: &UiState) -> Option<String> {
    let a = ui.update_check.available.as_ref()?;
    Some(format!("Version {} is available", a.version))
}

/// The pointer item while the TV's screen exists (with the shortcut's keys when it has them).
fn pointer_label(ui: &UiState) -> Option<String> {
    use pyrovision_host_core::platform::ShortcutState;
    let state = ui.screen_shortcut.as_ref()?;
    if *state == ShortcutState::Unsupported {
        // No toggle on this compositor (Hyprland before the Lua config)
        return None;
    }
    if ui.engine_makes_screen && !ui.stream_screen.keep_monitors_on {
        // Windows' exclusive layout: the desk monitors are off (the keys offer to stop)
        return None;
    }
    Some(match state {
        ShortcutState::Active { keys } => pointer_text(Some(keys.as_str())),
        _ => pointer_text(None),
    })
}

fn pointer_text(keys: Option<&str>) -> String {
    match keys {
        Some(keys) => format!("Pointer: PC monitors / TV display ({keys})"),
        None => "Pointer: PC monitors / TV display".to_string(),
    }
}

/// The Displays submenu shows only where a device can get a screen of its own and there is
/// a display to pick (GNOME and KDE stream a desk monitor as it is: nothing to choose).
fn shows_displays(makes_screen: bool, visible_displays: usize) -> bool {
    makes_screen && visible_displays > 0
}

/// The menu, and its status item for [`update`] to change in place.
fn build_menu<R: Runtime>(
    app: &AppHandle<R>,
    ui: &UiState,
    line: &str,
) -> tauri::Result<(Menu<R>, MenuItem<R>)> {
    let status = MenuItem::with_id(app, "status", line, false, None::<&str>)?;
    // Several devices share one picture: say so where the switch is made
    let n = watchers(ui);
    let (displays_label, programs_label) = if n > 1 {
        (
            format!("Displays (switches for everyone, {n} devices)"),
            format!("Programs (switches for everyone, {n} devices)"),
        )
    } else {
        ("Displays".to_string(), "Programs".to_string())
    };
    let visible_displays = ui.sources.displays.iter().filter(|d| !d.hidden).count();
    let displays = shows_displays(ui.makes_screen, visible_displays)
        .then(|| Submenu::with_id(app, "displays", displays_label, true))
        .transpose()?;
    for d in ui.sources.displays.iter().filter(|d| !d.hidden) {
        let Some(displays) = &displays else { break };
        displays.append(&CheckMenuItem::with_id(
            app,
            format!("src:display:{}", d.view.id),
            &d.view.name,
            ui.status.streaming,
            d.view.active,
            None::<&str>,
        )?)?;
    }
    let programs = ui
        .manages_windows
        .then(|| Submenu::with_id(app, "programs", programs_label, true))
        .transpose()?;
    for p in ui.sources.programs.iter().take(20) {
        let Some(programs) = &programs else { break };
        let title: String = p.view.title.chars().take(48).collect();
        programs.append(&CheckMenuItem::with_id(
            app,
            format!("src:program:{}", p.view.id),
            title,
            true,
            p.view.active,
            None::<&str>,
        )?)?;
    }
    let stop = MenuItem::with_id(
        app,
        "stop",
        if n > 1 {
            "End for everyone"
        } else if ui.screens_off_for.is_some() {
            "End stream (monitors back on)"
        } else {
            "End stream"
        },
        ui.status.streaming || ui.screens_off_for.is_some(),
        None::<&str>,
    )?;
    // With several devices: end one device's stream, the others keep watching
    let mut disconnects = Vec::new();
    if n > 1 {
        for sess in &ui.status.sessions {
            if let Some(uuid) = &sess.client_uuid {
                disconnects.push(MenuItem::with_id(
                    app,
                    format!("disc:{uuid}"),
                    format!("Disconnect {}", sess.client_name),
                    true,
                    None::<&str>,
                )?);
            }
        }
    }
    let pointer = pointer_label(ui)
        .map(|label| MenuItem::with_id(app, "pointer", label, true, None::<&str>))
        .transpose()?;
    let update = update_label(ui)
        .map(|label| MenuItem::with_id(app, "updates", label, true, None::<&str>))
        .transpose()?;
    let show = MenuItem::with_id(app, "show", "Open Pyrovision Host", true, None::<&str>)?;
    let restart = MenuItem::with_id(
        app,
        "restart_engine",
        "Restart Pyrovision service",
        !ui.status.streaming,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let separator2 = PredefinedMenuItem::separator(app)?;
    // A TV waiting for its code to be approved: first, and it opens Devices (on Linux, where a
    // tray has no tooltip and a hidden window isn't shown, this is the cue)
    let pairing = pyrovision_host_core::pairing::waiting_line(&ui.pending)
        .map(|line| MenuItem::with_id(app, "pairing", line, true, None::<&str>))
        .transpose()?;
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<R>> = Vec::new();
    if let Some(p) = &pairing {
        items.push(p);
    }
    items.extend([&status as &dyn tauri::menu::IsMenuItem<R>, &separator]);
    // GNOME and KDE (for now): no screen choice and no program list, so no empty submenus
    if let Some(d) = &displays {
        items.push(d);
    }
    if let Some(p) = &programs {
        items.push(p);
    }
    for d in &disconnects {
        items.push(d);
    }
    if let Some(p) = &pointer {
        items.push(p);
    }
    items.extend([&stop as &dyn tauri::menu::IsMenuItem<R>, &separator2]);
    if let Some(u) = &update {
        items.push(u);
    }
    items.extend([&show as &dyn tauri::menu::IsMenuItem<R>, &restart, &quit]);
    let menu = Menu::with_items(app, &items)?;
    Ok((menu, status))
}

/// The tray's Quit, also Settings' Quit where the desktop shows no tray (stock GNOME, P1.11).
/// Stops the engine first when the user chose that (off by default). Not on the calling
/// (GTK) thread: `systemctl stop` waits for the engine, up to the unit's stop timeout. Exits
/// when it's done or after QUIT_WAIT; the stop job stays queued in systemd either way.
pub fn quit<R: Runtime>(app: &AppHandle<R>, host: Host) {
    let app = app.clone();
    std::thread::spawn(move || {
        // Windows: the engine's stop asks for approval, so the streams end first
        // (else the prompt would show on the device). A stream that doesn't end:
        // nothing is stopped, the Host stays and says why, on Settings.
        // An engine that can't say what streams: quit, leaving it running.
        let stop = match tauri::async_runtime::block_on(host.end_streams_before_quit()) {
            Ok(stop) => stop,
            Err(e) => {
                // A window made just now (started --minimized) takes both once its
                // script runs; one already there gets the events
                *app.state::<crate::commands::PendingPage>()
                    .0
                    .lock()
                    .unwrap() = Some("settings".into());
                let notice = leave_notice(&app, &e.message);
                show_main(&app);
                let _ = app.emit(
                    "pv-event",
                    serde_json::json!({ "type": "open_page", "page": "settings" }),
                );
                let _ = app.emit(
                    "pv-event",
                    serde_json::json!({ "type": "notice", "message": notice }),
                );
                return;
            }
        };
        let (done, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            host.on_quit(stop);
            let _ = done.send(());
        });
        let _ = stopped.recv_timeout(QUIT_WAIT);
        app.exit(0)
    });
}

/// What the window says when a tray action failed. Nothing for a stream that had already ended:
/// what was asked for is so, and a window would come up for no reason.
fn failure_notice(e: &pyrovision_host_core::Error) -> Option<String> {
    (e.code != Code::NoSession).then(|| e.message.clone())
}

/// `waiting` is a notice no window has shown yet (the settings were fixed at start): `message`
/// goes after it.
fn joined_notice(waiting: Option<&str>, message: &str) -> String {
    match waiting {
        // The same action failed again
        Some(w) if w.ends_with(message) => w.to_string(),
        Some(w) => format!("{}. {message}", w.trim_end_matches('.')),
        None => message.to_string(),
    }
}

/// Leaves `message` for a window whose script isn't there yet. Returns all that waits.
fn leave_notice<R: Runtime>(app: &AppHandle<R>, message: &str) -> String {
    let pending = app.state::<crate::commands::PendingNotice>();
    let mut slot = pending.0.lock().unwrap();
    let notice = joined_notice(slot.as_deref(), message);
    *slot = Some(notice.clone());
    notice
}

/// Opens the window with `message`, on the page it is on.
fn show_failure<R: Runtime>(app: &AppHandle<R>, message: String) {
    // A window made just now takes it once its script runs; one already there gets the event
    let notice = leave_notice(app, &message);
    show_main(app);
    let _ = app.emit(
        "pv-event",
        serde_json::json!({ "type": "notice", "message": notice }),
    );
}

pub fn create<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<TrayIcon<R>> {
    let menu = Menu::with_items(
        app,
        &[&MenuItem::with_id(
            app,
            "show",
            "Open Pyrovision Host",
            true,
            None::<&str>,
        )?],
    )?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_IDLE)?)
        .tooltip("Pyrovision Host")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_string();
            let host = app.state::<Host>().inner().clone();
            let failed = {
                let app = app.clone();
                move |e: &pyrovision_host_core::Error| {
                    if let Some(message) = failure_notice(e) {
                        show_failure(&app, message);
                    }
                }
            };
            match id.as_str() {
                "show" => show_main(app),
                // Devices, where the code is
                "pairing" => open_devices(app),
                "updates" => {
                    // Settings › Updates, with the notes and "Download". A window
                    // made just now asks for the page once its script runs.
                    *app.state::<crate::commands::PendingPage>()
                        .0
                        .lock()
                        .unwrap() = Some("settings".into());
                    show_main(app);
                    let _ = app.emit(
                        "pv-event",
                        serde_json::json!({ "type": "open_page", "page": "settings" }),
                    );
                }
                "quit" => quit(app, host),
                "restart_engine" => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.restart_engine().await {
                            pyrovision_host_core::hlog!("pyrovision: engine restart failed: {e}");
                            failed(&e);
                        }
                    });
                }
                "stop" => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.quit().await {
                            pyrovision_host_core::hlog!("pyrovision: tray end stream failed: {e}");
                            failed(&e);
                        }
                    });
                }
                "pointer" => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.pointer(PointerSide::Toggle).await {
                            pyrovision_host_core::hlog!(
                                "pyrovision: tray pointer move failed: {e}"
                            );
                            failed(&e);
                        }
                    });
                }
                _ if id.starts_with("disc:") => {
                    let uuid = id.trim_start_matches("disc:").to_string();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.disconnect(&uuid).await {
                            pyrovision_host_core::hlog!("pyrovision: tray disconnect failed: {e}");
                            failed(&e);
                        }
                    });
                }
                _ => {
                    let source = if let Some(rest) = id.strip_prefix("src:display:") {
                        Some(SourceRef {
                            kind: SourceKind::Display,
                            id: rest.to_string(),
                        })
                    } else {
                        id.strip_prefix("src:program:").map(|rest| SourceRef {
                            kind: SourceKind::Program,
                            id: rest.to_string(),
                        })
                    };
                    if let Some(source) = source {
                        tauri::async_runtime::spawn(async move {
                            if let Err(e) = host.select(source).await {
                                pyrovision_host_core::hlog!("pyrovision: tray switch failed: {e}");
                                failed(&e);
                            }
                        });
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)
}

/// What the tray shows now, kept by the event loop for the next [`update`].
pub struct Shown<R: Runtime> {
    entries: String,
    line: String,
    status: MenuItem<R>,
}

#[derive(Debug, PartialEq)]
enum Refresh {
    Nothing,
    Line,
    Menu,
}

/// What a refresh has to change; `shown` is the entries' key and the status line of the last one.
fn refresh_for(shown: Option<(&str, &str)>, entries: &str, line: &str) -> Refresh {
    match shown {
        Some((e, l)) if e == entries && l == line => Refresh::Nothing,
        Some((e, _)) if e == entries => Refresh::Line,
        _ => Refresh::Menu,
    }
}

/// Brings the tray up to date. A new menu closes an open one or loses its click (Windows), so a
/// new status line, whose latency changes all through a stream, only sets the item's text.
pub fn update<R: Runtime>(app: &AppHandle<R>, ui: &UiState, shown: &mut Option<Shown<R>>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let entries = signature(ui);
    let line = status_line(&ui.status, ui.screens_off_for.as_deref());
    let last = shown
        .as_ref()
        .map(|s| (s.entries.as_str(), s.line.as_str()));
    match (refresh_for(last, &entries, &line), shown.as_mut()) {
        (Refresh::Nothing, _) => return,
        (Refresh::Line, Some(s)) => {
            let _ = s.status.set_text(&line);
            s.line.clone_from(&line);
        }
        _ => {
            // After a failure the next refresh tries again
            *shown = None;
            if let Ok((menu, status)) = build_menu(app, ui, &line) {
                if tray.set_menu(Some(menu)).is_ok() {
                    *shown = Some(Shown {
                        entries,
                        line: line.clone(),
                        status,
                    });
                }
            }
            let icon = if ui.status.streaming {
                ICON_LIVE
            } else {
                ICON_IDLE
            };
            if let Ok(img) = Image::from_bytes(icon) {
                let _ = tray.set_icon(Some(img));
            }
        }
    }
    // A TV waiting for its code to be approved comes first
    let tip = pyrovision_host_core::pairing::waiting_line(&ui.pending).unwrap_or(line);
    let _ = tray.set_tooltip(Some(format!("Pyrovision Host · {tip}")));
}

#[cfg(test)]
mod tests {
    use super::{
        failure_notice, joined_notice, pairing_toasts_done, pairing_toasts_next_check,
        pointer_text, refresh_for, shows_displays, status_key, status_line, Refresh,
    };
    use pyrovision_host_core::model::{EngineState, EngineStatus, Latency, Status, StreamSession};
    use pyrovision_host_core::Error;
    use std::time::Duration;

    /// A stream to `names`, with the host latency the engine reports.
    fn streaming(names: &[&str], host_avg: f64) -> Status {
        Status {
            streaming: true,
            engine: running_engine(),
            latency_ms: Some(Latency {
                host_avg,
                host_max: host_avg,
            }),
            sessions: names
                .iter()
                .map(|n| StreamSession {
                    client_name: n.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Status::offline()
        }
    }

    fn running_engine() -> EngineStatus {
        EngineStatus {
            running: true,
            version: None,
            state: EngineState::Running,
        }
    }

    /// What the refresh from `a` to `b` changes, with nothing else different.
    fn refresh(a: &Status, b: &Status) -> Refresh {
        let (key, line) = (status_key(a), status_line(a, None));
        refresh_for(Some((&key, &line)), &status_key(b), &status_line(b, None))
    }

    #[test]
    fn a_new_latency_changes_only_the_status_line() {
        let one = |ms| streaming(&["Fire TV"], ms);
        assert_eq!(refresh(&one(7.0), &one(9.0)), Refresh::Line);
        // The line shows one decimal, and none with several devices
        assert_eq!(refresh(&one(7.01), &one(7.02)), Refresh::Nothing);
        let two = |ms| streaming(&["Fire TV", "Phone"], ms);
        assert_eq!(refresh(&two(7.0), &two(9.0)), Refresh::Nothing);
    }

    #[test]
    fn new_entries_rebuild_the_menu() {
        let one = streaming(&["Fire TV"], 7.0);
        // End stream turns on or off; a second device gets its Disconnect
        assert_eq!(refresh(&one, &Status::offline()), Refresh::Menu);
        let two = streaming(&["Fire TV", "Phone"], 7.0);
        assert_eq!(refresh(&one, &two), Refresh::Menu);
        assert_eq!(
            refresh(&two, &streaming(&["Fire TV", "Tablet"], 7.0)),
            Refresh::Menu
        );
        assert_eq!(refresh_for(None, "", ""), Refresh::Menu);
    }

    #[test]
    fn displays_submenu_needs_a_screen_choice_and_a_display() {
        assert!(shows_displays(true, 2));
        assert!(!shows_displays(true, 0));
        assert!(!shows_displays(false, 2));
        assert!(!shows_displays(false, 0));
    }

    #[test]
    fn a_tray_failure_shows_the_core_sentence() {
        let e =
            Error::engine("Pyrovision Engine isn't answering").with_detail("connection refused");
        assert_eq!(
            failure_notice(&e).as_deref(),
            Some("Pyrovision Engine isn't answering")
        );
    }

    #[test]
    fn a_failure_keeps_the_notice_that_waits() {
        assert_eq!(joined_notice(None, "It failed"), "It failed");
        assert_eq!(
            joined_notice(Some("The old file is kept."), "It failed"),
            "The old file is kept. It failed"
        );
        assert_eq!(
            joined_notice(Some("The old file is kept. It failed"), "It failed"),
            "The old file is kept. It failed"
        );
    }

    #[test]
    fn nothing_to_end_shows_nothing() {
        assert_eq!(failure_notice(&Error::no_session()), None);
    }

    #[test]
    fn pairing_toasts_go_only_when_nothing_waits() {
        assert!(pairing_toasts_done(0, 0));
        assert!(!pairing_toasts_done(1, 0));
        assert!(!pairing_toasts_done(0, 1));
    }

    #[test]
    fn the_toast_check_waits_for_the_last_refusal() {
        let secs = Duration::from_secs;
        assert_eq!(pairing_toasts_next_check(None, &[]), None);
        assert_eq!(pairing_toasts_next_check(Some(30), &[]), Some(secs(31)));
        // A refused PIN with no TV pending
        assert_eq!(pairing_toasts_next_check(None, &[secs(599)]), Some(secs(2)));
        assert_eq!(
            pairing_toasts_next_check(Some(30), &[secs(100)]),
            Some(secs(31))
        );
        // The oldest refusal goes first
        assert_eq!(
            pairing_toasts_next_check(None, &[secs(590), secs(10)]),
            Some(secs(11))
        );
        // It aged out between the filter and the reading of its age
        assert_eq!(pairing_toasts_next_check(None, &[secs(600)]), Some(secs(1)));
        assert_eq!(pairing_toasts_next_check(None, &[secs(601)]), Some(secs(1)));
    }

    #[test]
    fn the_pointer_item_names_pc_monitors() {
        assert_eq!(
            pointer_text(Some("Super+P")),
            "Pointer: PC monitors / TV display (Super+P)"
        );
        assert_eq!(pointer_text(None), "Pointer: PC monitors / TV display");
    }

    #[test]
    fn a_stopped_engine_says_streaming_service() {
        assert_eq!(
            status_line(&Status::offline(), None),
            "Pyrovision service not reachable"
        );
    }
}
