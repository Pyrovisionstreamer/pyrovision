//! Tray icon: streaming state, quick source switch, stop stream (requirements §2.4 item 6).

use pyrovision_host_core::host::UiState;
use pyrovision_host_core::model::{SourceKind, SourceRef};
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
        .body("Select to see the code in Pyrovision.")
        .show();
    match shown {
        Ok(()) => pyrovision_host_core::hlog!("pyrovision: pairing: notification shown for {name}"),
        Err(e) => pyrovision_host_core::hlog!("pyrovision: pairing: no notification: {e}"),
    }
}

fn status_line(ui: &UiState) -> String {
    let s = &ui.status;
    if !s.engine.running {
        return "Engine not reachable".into();
    }
    if !s.streaming {
        if let Some(name) = &ui.screens_off_for {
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

/// What the menu shows; the menu is rebuilt only when this changes.
pub fn signature(ui: &UiState) -> String {
    let mut s = format!(
        "{}|{}|{}|{:?}|",
        ui.status.streaming,
        ui.status.engine.running,
        pointer_label(ui).unwrap_or_default(),
        ui.screens_off_for
    );
    if let Some(label) = update_label(ui) {
        s.push_str(&label);
    }
    if let Some(sess) = &ui.status.session {
        s.push_str(&sess.client_name);
    }
    for p in &ui.pending {
        s.push_str(&format!("p{};", p.request_id));
    }
    for sess in &ui.status.sessions {
        s.push_str(&format!(
            "s{}{};",
            sess.client_name,
            sess.client_uuid.as_deref().unwrap_or("")
        ));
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
        ShortcutState::Active { keys } => format!("Pointer: desk / TV display ({keys})"),
        _ => "Pointer: desk / TV display".to_string(),
    })
}

/// The Displays submenu shows only where a device can get a screen of its own and there is
/// a display to pick (GNOME and KDE stream a desk monitor as it is: nothing to choose).
fn shows_displays(makes_screen: bool, visible_displays: usize) -> bool {
    makes_screen && visible_displays > 0
}

fn build_menu<R: Runtime>(app: &AppHandle<R>, ui: &UiState) -> tauri::Result<Menu<R>> {
    let status = MenuItem::with_id(app, "status", status_line(ui), false, None::<&str>)?;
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
        "Restart engine",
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
    Menu::with_items(app, &items)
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
                *app.state::<crate::commands::PendingNotice>()
                    .0
                    .lock()
                    .unwrap() = Some(e.message.clone());
                show_main(&app);
                let _ = app.emit(
                    "pv-event",
                    serde_json::json!({ "type": "open_page", "page": "settings" }),
                );
                let _ = app.emit(
                    "pv-event",
                    serde_json::json!({ "type": "notice", "message": e.message }),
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
                        }
                    });
                }
                "stop" => {
                    tauri::async_runtime::spawn(async move {
                        let _ = host.quit().await;
                    });
                }
                "pointer" => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.pointer(PointerSide::Toggle).await {
                            pyrovision_host_core::hlog!(
                                "pyrovision: tray pointer move failed: {e}"
                            );
                        }
                    });
                }
                _ if id.starts_with("disc:") => {
                    let uuid = id.trim_start_matches("disc:").to_string();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = host.disconnect(&uuid).await {
                            pyrovision_host_core::hlog!("pyrovision: tray disconnect failed: {e}");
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

pub fn update<R: Runtime>(app: &AppHandle<R>, ui: &UiState) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    if let Ok(menu) = build_menu(app, ui) {
        let _ = tray.set_menu(Some(menu));
    }
    let icon = if ui.status.streaming {
        ICON_LIVE
    } else {
        ICON_IDLE
    };
    if let Ok(img) = Image::from_bytes(icon) {
        let _ = tray.set_icon(Some(img));
    }
    // A TV waiting for its code to be approved comes first
    let line =
        pyrovision_host_core::pairing::waiting_line(&ui.pending).unwrap_or_else(|| status_line(ui));
    let _ = tray.set_tooltip(Some(format!("Pyrovision Host · {line}")));
}

#[cfg(test)]
mod tests {
    use super::shows_displays;

    #[test]
    fn displays_submenu_needs_a_screen_choice_and_a_display() {
        assert!(shows_displays(true, 2));
        assert!(!shows_displays(true, 0));
        assert!(!shows_displays(false, 2));
        assert!(!shows_displays(false, 0));
    }
}
