//! Pyrovision Host: the Tauri shell around `pyrovision-host-core`.
//!
//! Starts the engine service when it isn't running, the host service (status and source
//! polling), the Pyrovision link server for the TV with its mDNS advertisement, the tray
//! icon, and the web UI. Quitting from the tray also stops the engine when the user chose
//! that (Settings; off by default).
//! `--minimized` starts in the tray (autostart). `PYROVISION_FAKE_PLATFORM=1` uses the
//! in-memory platform, so nothing on the desktop is touched.
//! `--diagnostics <folder> [--redact | --no-redact]` writes a local diagnostics bundle and
//! exits (`pyrovision_host_core::diagnostics`); it starts nothing and sends nothing.
//! `--admin <verb> …` (Windows) is this program relaunched elevated for one checked verb
//! (`pyrovision_host_core::platform::admin`): the service, the firewall, an update's MSI.
//! A panic writes a crash file to the state directory (`pyrovision_host_core::crash`).
//! `start-at-login on|off` sets Start at login as Settings' switch does and exits (the Windows
//! setup's done page runs it as the user); it starts nothing.
//! `display prepare|release` is the engine's hook for the device's own screen
//! (`pyrovision_host_core::vdisplay`): it asks the running Host over its local socket and
//! exits; it starts nothing. `screen desk|tv|toggle` moves the pointer between the desk and
//! the TV's screen through the running Host the same way.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
#[cfg(target_os = "linux")]
mod settings_dialog;
mod tray;

use pyrovision_host_core::host::HostOptions;
use pyrovision_host_core::mdns::Advertisement;
use pyrovision_host_core::model::Event;
use pyrovision_host_core::platform::Platform;
use pyrovision_host_core::store::{self, Store};
use pyrovision_host_core::Host;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use tauri::{Emitter, Manager, WindowEvent};

/// Keeps the mDNS advertisement alive for the app's lifetime.
struct Mdns(#[allow(dead_code)] Mutex<Option<Advertisement>>);

/// The Host on this PC's platform and settings. `read_only` never writes `host.json`
/// (the diagnostics run).
fn build_host(read_only: bool) -> Result<Host, String> {
    let platform = Platform::detect();
    let path = store::default_path();
    let store = if read_only {
        Store::open_read_only(&path)
    } else {
        Store::open(&path)
    }
    .map_err(|e| format!("{}: {e}", path.display()))?;
    Host::new(platform, store, HostOptions::default()).map_err(|e| e.to_string())
}

fn event_type(e: &Event) -> &'static str {
    match e {
        Event::Sources => "sources",
        Event::Status(_) => "status",
        Event::SourceChanged { .. } => "source_changed",
        Event::Launch(_) => "launch",
        Event::Unpaired { .. } => "pairing",
        Event::Pairing => "pairing",
        Event::Config => "config",
    }
}

/// `--diagnostics …`: the bundle, then the exit code.
fn diagnostics(rest: &[String]) -> i32 {
    match build_host(true) {
        Ok(host) => pyrovision_host_core::diagnostics::cli(host, rest),
        Err(e) => {
            eprintln!("pyrovision-host --diagnostics: {e}");
            1
        }
    }
}

fn main() {
    // Before anything loads a DLL: System32 only (platform/windows.rs)
    #[cfg(windows)]
    pyrovision_host_core::platform::windows::harden_dll_search();
    // Physical pixels everywhere, the command-line modes included (tao sets it only once its
    // event loop starts; windows-new-features.md §6)
    #[cfg(windows)]
    pyrovision_host_core::platform::windows::set_dpi_awareness();
    pyrovision_host_core::crash::install_panic_hook(store::state_dir());
    let args: Vec<String> = std::env::args().collect();
    // `--admin <verb> …`: this program relaunched elevated (a UAC prompt that names
    // Pyrovision) or run by the installer, for one checked verb (platform/admin.rs). First of
    // all: no Tauri, no host.json, no log file of the elevated account's, no engine started
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some(pyrovision_host_core::platform::admin::FLAG) {
        pyrovision_host_core::platform::windows::attach_parent_console();
        std::process::exit(pyrovision_host_core::platform::windows::admin_main(&args));
    }
    // The engine's display hook (patch 0038): a tiny client of the running Host, before
    // anything else (no Tauri, no host.json, no engine started)
    if args.get(1).map(String::as_str) == Some("display") {
        std::process::exit(pyrovision_host_core::vdisplay::cli(&args[2..]));
    }
    // The desk/TV pointer move, likewise
    if args.get(1).map(String::as_str) == Some("screen") {
        std::process::exit(pyrovision_host_core::vdisplay::screen_cli(&args[2..]));
    }
    // `stay-awake`: the GNOME/KDE inhibit holder the engine's session hook starts as a user
    // unit (platform/linux/stay_awake.rs), likewise
    #[cfg(target_os = "linux")]
    if args.get(1).map(String::as_str) == Some("stay-awake") {
        std::process::exit(pyrovision_host_core::platform::linux::stay_awake::cli(
            &args[2..],
        ));
    }
    // `start-at-login on|off` (the Windows setup's done page), likewise: no Tauri, no host.json
    if args.get(1).map(String::as_str) == Some("start-at-login") {
        #[cfg(windows)]
        pyrovision_host_core::platform::windows::attach_parent_console();
        std::process::exit(pyrovision_host_core::platform::start_at_login_cli(
            &Platform::detect(),
            &args[2..],
        ));
    }
    // Before anything else: no Tauri (the single-instance plugin would bring a running
    // Host's window up), no host.json written, no engine started
    if let Some(i) = args.iter().position(|a| a == "--diagnostics") {
        #[cfg(windows)]
        pyrovision_host_core::platform::windows::attach_parent_console();
        std::process::exit(diagnostics(&args[i + 1..]));
    }
    // No journal off Linux (and no console in a Windows release build): the log lines also
    // go to a capped file in the state folder, which the report's host.log reads
    #[cfg(not(target_os = "linux"))]
    pyrovision_host_core::hostlog::install_file(
        store::state_dir().join(pyrovision_host_core::hostlog::FILE),
    );
    // The build identity first in the log (the diagnostics bundle carries the log)
    pyrovision_host_core::hlog!(
        "pyrovision: Pyrovision Host {} ({})",
        pyrovision_host_core::VERSION,
        pyrovision_host_core::COMMIT
    );
    // WebKitGTK's DMA-BUF renderer dies with "Error 71 (Protocol error) dispatching to
    // Wayland display" on NVIDIA; set before any GTK/WebKit code runs.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: still single-threaded, so no other thread reads the environment while
        // it changes
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    let minimized = args.iter().any(|a| a == "--minimized");
    // A host.json that doesn't read: ask (restore the last copy, start fresh, quit) rather
    // than exit with only a log line; a start at login fixes it without asking and the
    // window says so when it opens
    #[cfg(target_os = "linux")]
    let start_notice = match settings_dialog::settings_usable(minimized) {
        Ok(notice) => notice,
        Err(()) => std::process::exit(1),
    };
    #[cfg(not(target_os = "linux"))]
    let start_notice: Option<String> = None;
    let host = match build_host(false) {
        Ok(h) => h,
        Err(e) => {
            pyrovision_host_core::hlog!("pyrovision: {e}");
            std::process::exit(1);
        }
    };

    // Settings › Remove Pyrovision: its items go again once the window is gone (below)
    #[cfg(target_os = "linux")]
    let removal = host.clone();
    let builder = tauri::Builder::default()
        // First, so a second launch exits before it binds the link port: it only
        // brings the running instance's window to the front.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main(app);
        }));
    // Windows: a TV asking to pair while the window is closed to the tray shows a notification
    // (tray::ask_to_pair); selecting it opens Devices (on_action, in setup)
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_notification::init());
    let app = builder
        .manage(host)
        .manage(Mdns(Mutex::new(None)))
        .manage(commands::PickerIcons::default())
        .manage(commands::PendingPage::default())
        .manage(commands::PendingNotice(Mutex::new(start_notice)))
        .manage(pyrovision_host_core::report::Reports::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::select_source,
            commands::rename_display,
            commands::set_display_hidden,
            commands::set_screen,
            commands::set_stream_screen,
            commands::set_device_screen,
            commands::dismiss_screen_notice,
            commands::stop_stream,
            commands::disconnect_session,
            commands::apply_profile,
            commands::restart_engine,
            commands::start_engine,
            commands::stop_engine,
            commands::end_stream_for_approval,
            commands::engine_info,
            commands::set_stop_engine_on_quit,
            commands::scan_updates,
            commands::start_update,
            commands::restart_host,
            commands::check_updates_now,
            commands::install_update,
            commands::switch_driver,
            commands::set_update_auto,
            commands::open_update_page,
            commands::take_pending_page,
            commands::take_pending_notice,
            commands::approve_pairing,
            commands::deny_pairing,
            commands::moonlight_requests,
            commands::pair_moonlight,
            commands::cancel_moonlight,
            commands::code_devices,
            commands::unpair_code_device,
            commands::rename_code_device,
            commands::engine_log_view,
            commands::restore_displays,
            commands::rename_device,
            commands::unpair_device,
            commands::reset_link_identity,
            commands::run_health,
            commands::run_fix,
            commands::save_settings,
            commands::set_autostart,
            commands::thumbnail,
            commands::list_apps,
            commands::add_app,
            commands::update_app,
            commands::delete_app,
            commands::reorder_apps,
            commands::set_app_icon,
            commands::set_app_icon_file,
            commands::app_icon,
            commands::test_app,
            commands::picker_installed,
            commands::picker_steam,
            commands::picker_icon,
            commands::report_prepare,
            commands::report_preview,
            commands::report_file,
            commands::report_save,
            commands::report_open_form,
            commands::report_show_file,
            commands::report_close,
            commands::leftovers,
            commands::remove_pyrovision,
            commands::quit_host,
            commands::quit_from_window,
        ])
        .setup(move |app| {
            let host = app.state::<Host>().inner().clone();
            let handle = app.handle().clone();
            // Subscribed before anything runs that can emit (an adoption of restored
            // settings, below, among them), so the mDNS check sees every event
            let mut rx = host.subscribe();

            // Windows: selecting a pairing notification (tray::ask_to_pair) opens Devices
            #[cfg(windows)]
            {
                use tauri_plugin_notification::NotificationExt;
                let opener = handle.clone();
                let _ = app.notification().on_action(move |_| {
                    // VM 0021 #6: which half fails, the notification or its click, shows here
                    pyrovision_host_core::hlog!(
                        "pyrovision: pairing: the notification was selected"
                    );
                    tray::open_devices(&opener)
                });
            }

            // The engine runs whenever the Host does (one product): start its service if
            // it is installed and stopped. Then background polling.
            let starter = host.clone();
            tauri::async_runtime::spawn(async move {
                starter.ensure_engine_running().await;
                // Its control file comes a moment after its service starts (GNOME/KDE
                // finding 2026-11-30: the hooks met "isn't answering" 50 ms after the start)
                starter
                    .wait_for_engine_start(std::time::Duration::from_secs(20))
                    .await;
                // The device's own screen: the engine's hooks (Linux, once) or its config
                // (Windows)
                #[cfg(target_os = "linux")]
                if starter.platform().name != "fake" {
                    // The Arch package's name, or the deb's and rpm's
                    let program = ["/usr/bin/pyrovision", "/usr/bin/pyrovision-host"]
                        .into_iter()
                        .find(|p| std::path::Path::new(p).exists());
                    if let Some(program) = program {
                        if let Err(e) = starter.add_engine_display_hooks(program).await {
                            pyrovision_host_core::hlog!("pyrovision: engine display hooks: {e}");
                        }
                    }
                }
                starter.sync_engine_screen().await;
            });
            tauri::async_runtime::spawn(host.clone().run());
            // A package upgrade replaced this program while it runs: a stale Host keeps the
            // old version's paths and rules (backlog, 11-09), so it restarts into the new one,
            // once the upgrade has settled (seen at two checks a minute apart) and nothing is
            // in use (no stream, the window not watched, no TV on the link, no update, fix or
            // removal running)
            #[cfg(target_os = "linux")]
            if host.platform().name != "fake" {
                let watcher = host.clone();
                let app = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let mut seen = false;
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                        let Some(exe) = pyrovision_host_core::platform::linux::replaced_exe()
                        else {
                            seen = false;
                            continue;
                        };
                        if !seen {
                            seen = true;
                            pyrovision_host_core::hlog!(
                                "pyrovision: an update replaced this program; it restarts once nothing is in use"
                            );
                            continue;
                        }
                        if !watcher.idle_for_restart() {
                            continue;
                        }
                        pyrovision_host_core::hlog!("pyrovision: restarting into the updated program");
                        // In the state it was in: a Host in the tray (the window hidden)
                        // starts in the tray again, so no window opens by itself. A failure
                        // is logged by relaunch; then quitting and reopening it by hand
                        // stays the way
                        let _ = commands::relaunch(&app, &exe, !watcher.ui_visible());
                        break;
                    }
                });
            }
            // Automatic update checks (Settings › Updates; a read of the public signed manifest)
            // (not on the fake platform: a development run never asks the internet)
            if host.platform().name != "fake" {
                tauri::async_runtime::spawn(host.clone().run_update_checks());
            }

            // The Pyrovision link for the TV, on all interfaces (LAN-only check inside).
            let (port, id, name) = host
                .store()
                .read(|c| (c.link_port, c.host_id.clone(), c.host_name.clone()));
            let link_host = host.clone();
            tauri::async_runtime::spawn(async move {
                let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
                match tokio::net::TcpListener::bind(addr).await {
                    Ok(l) => {
                        if let Err(e) = pyrovision_host_core::link::serve(link_host, l).await {
                            pyrovision_host_core::hlog!("pyrovision: link server stopped: {e}");
                        }
                    }
                    Err(e) => {
                        pyrovision_host_core::hlog!("pyrovision: can't listen on {addr}: {e}")
                    }
                }
            });
            // The engine's display hook reaches the Host here (Linux)
            #[cfg(unix)]
            if let Some(path) = pyrovision_host_core::vdisplay::socket_path() {
                let sock_host = host.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = pyrovision_host_core::vdisplay::serve(sock_host, path).await {
                        pyrovision_host_core::hlog!("pyrovision: no display socket: {e}");
                    }
                });
            }
            // (The engine's screen config is synced once the engine runs, above.)
            // What is advertised; `None` after a failed start, so the next event retries
            let mut advertised = match Advertisement::start(&id, &name, port, host.link_tls_advertised()) {
                Ok(ad) => {
                    *app.state::<Mdns>().0.lock().unwrap() = Some(ad);
                    Some((id, name))
                }
                Err(e) => {
                    pyrovision_host_core::hlog!("pyrovision: mDNS: {e}");
                    None
                }
            };

            if let Err(e) = tray::create(&handle) {
                pyrovision_host_core::hlog!("pyrovision: no tray icon: {e}");
            }

            // Fan events out to the UI and keep the tray current.
            let ev_host = host.clone();
            tauri::async_runtime::spawn(async move {
                let mut tray_shown = None;
                // The tray is refreshed a moment after the events that may change it, once
                // for a burst (a status tick and a sources tick often come together), from the
                // last snapshot rather than new compositor queries; a status event counts only
                // when what the tray shows of it changed, and at least every 30 s as a backstop
                // (optimization audit H01-host-rs-01: three `hyprctl` runs a second of every
                // stream before)
                let mut tray_due: Option<tokio::time::Instant> = None;
                let mut tray_status_key = String::new();
                let mut tray_built = std::time::Instant::now();
                // The window's page is told about status and sources only while someone
                // watches it; it refreshes once when it is watched again (H06-rest-tauri-01)
                let mut ui_watch = ev_host.ui_watch();
                let mut ui_watch_alive = true;
                // Which TVs' requests brought the window up, and when: once per request lifetime
                // per TV, at most once per 30 s in all (review 2 H1)
                let raise_gate = std::sync::Arc::new(std::sync::Mutex::new(
                    pyrovision_host_core::pairing::RaiseGate::default(),
                ));
                // Looks again when the cap held a waiting TV back (review 3 L-A)
                let mut retry_timer: Option<tauri::async_runtime::JoinHandle<()>> = None;
                // When a code expires or a refused PIN is dropped, which emit nothing: refreshes the
                // tooltip (L3, L-B), and takes the notifications away once nothing waits
                let mut toasts_due: Option<tokio::time::Instant> = None;
                // A failed mDNS start is tried again at most every 30 s
                let mut mdns_tried = advertised.is_none().then(std::time::Instant::now);
                loop {
                    let received = tokio::select! {
                        r = rx.recv() => Some(r),
                        _ = tokio::time::sleep_until(
                            tray_due.unwrap_or_else(tokio::time::Instant::now)
                        ), if tray_due.is_some() => None,
                        _ = tokio::time::sleep_until(
                            toasts_due.unwrap_or_else(tokio::time::Instant::now)
                        ), if toasts_due.is_some() => {
                            tray_due = Some(tokio::time::Instant::now());
                            toasts_due = tray::pairing_toasts_due(&ev_host);
                            if tray::pairing_toasts_done(
                                ev_host.pending_pairings().len(),
                                ev_host.pin_refusals().len(),
                            ) {
                                tray::withdraw_pairing_toasts(&handle);
                            }
                            continue;
                        }
                        changed = ui_watch.changed(), if ui_watch_alive => {
                            match changed {
                                // Watched again: one refresh for what it missed
                                Ok(()) if *ui_watch.borrow_and_update() => {
                                    let _ = handle.emit(
                                        "pv-event",
                                        serde_json::json!({ "type": "resync" }),
                                    );
                                }
                                Ok(()) => {}
                                Err(_) => ui_watch_alive = false,
                            }
                            continue;
                        }
                    };
                    let Some(received) = received else {
                        tray_due = None;
                        // Also after a failure: the backstop doesn't retry every second
                        tray_built = std::time::Instant::now();
                        if let Ok(ui) = ev_host.tray_state().await {
                            tray::update(&handle, &ui, &mut tray_shown);
                        }
                        continue;
                    };
                    // A lagged receiver missed events: refresh as for sources, and the pairing
                    // state too (review 2 L5)
                    let (ev, lagged) = match received {
                        Ok(ev) => (ev, false),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            (Event::Sources, true)
                        }
                        Err(_) => break,
                    };
                    let pairing_changed = lagged || matches!(ev, Event::Pairing);
                    // The launch event carries its status (the UI shows "Starting <app>…"), a
                    // status event its status (the page shows it without asking for everything
                    // again, H07-frontend-02)
                    let payload = match &ev {
                        Event::Launch(l) => serde_json::json!({ "type": "launch", "launch": l }),
                        Event::Status(s) => serde_json::json!({ "type": "status", "status": s }),
                        _ => serde_json::json!({ "type": event_type(&ev) }),
                    };
                    // Status and sources go to a page nobody sees only as the one refresh when
                    // it is watched again; the rest are rare and some ask for the window
                    let routine = matches!(ev, Event::Status(_) | Event::Sources) && !lagged;
                    if !routine || ev_host.ui_watched() {
                        let _ = handle.emit("pv-event", payload);
                    }
                    // Settings restored on disk were taken (a new id replaced), or the PC was
                    // renamed: advertise the link under what the settings say now. Checked
                    // on every event (a lagged receiver may have missed the config event).
                    let now = ev_host
                        .store()
                        .read(|c| (c.host_id.clone(), c.host_name.clone()));
                    let retry_due = mdns_tried.is_none_or(|t: std::time::Instant| {
                        t.elapsed() >= std::time::Duration::from_secs(30)
                    });
                    if advertised.as_ref() != Some(&now) && (advertised.is_some() || retry_due) {
                        mdns_tried = Some(std::time::Instant::now());
                        let mdns = handle.state::<Mdns>();
                        let mut slot = mdns.0.lock().unwrap();
                        // The old one withdraws before the new one starts
                        *slot = None;
                        match Advertisement::start(&now.0, &now.1, port, ev_host.link_tls_advertised()) {
                            Ok(ad) => {
                                *slot = Some(ad);
                                advertised = Some(now);
                            }
                            Err(e) => {
                                // Nothing is advertised now: retried after 30 s
                                advertised = None;
                                pyrovision_host_core::hlog!("pyrovision: mDNS: {e}");
                            }
                        }
                    }
                    if pairing_changed {
                        let pending = ev_host.pending_pairings();
                        let (raised, retry_at) = {
                            let mut gate = raise_gate.lock().unwrap();
                            let raised = gate.update_raised(&pending, std::time::Instant::now());
                            (raised, gate.retry_at())
                        };
                        // Named after the newest request the window comes up for (review 6 L1)
                        if let Some(r) = raised.last() {
                            tray::ask_to_pair(&handle, &r.device_name);
                        }
                        // Nothing waits any more (approved, denied, expired): a Devices page
                        // asked for by a request that nobody opened goes too (review 5 L-c). A
                        // refused relayed PIN still waits for its code there.
                        if tray::pairing_toasts_done(pending.len(), ev_host.pin_refusals().len()) {
                            tray::withdraw_pairing_toasts(&handle);
                            let pending_page = handle.state::<commands::PendingPage>();
                            let mut page = pending_page.0.lock().unwrap();
                            if page.as_deref() == Some("tvs") {
                                *page = None;
                            }
                        }
                        // After that clear, which would take away the page this asks for
                        if let Some(name) = ev_host.take_pin_refusal_notice() {
                            tray::ask_to_pair(&handle, &name);
                        }
                        if let Some(t) = retry_timer.take() {
                            t.abort();
                        }
                        if let Some(first) = retry_at {
                            // Looks again when the cap or a device's minute held a TV back, as
                            // often as the gate asks (review 3 L-A, review 5 M1)
                            let (handle, host, gate) =
                                (handle.clone(), ev_host.clone(), raise_gate.clone());
                            retry_timer = Some(tauri::async_runtime::spawn(async move {
                                let mut at = Some(first);
                                while let Some(when) = at {
                                    tokio::time::sleep_until(tokio::time::Instant::from_std(when))
                                        .await;
                                    let pending = host.pending_pairings();
                                    let (raised, next) = {
                                        let mut gate = gate.lock().unwrap();
                                        let raised =
                                            gate.update_raised(&pending, std::time::Instant::now());
                                        (raised, gate.retry_at())
                                    };
                                    if let Some(r) = raised.last() {
                                        tray::ask_to_pair(&handle, &r.device_name);
                                    }
                                    at = next;
                                }
                            }));
                        }
                        toasts_due = tray::pairing_toasts_due(&ev_host);
                    }
                    let tray_stale = match &ev {
                        Event::Status(s) => {
                            let key = ev_host.tray_status_key(s);
                            let changed = key != tray_status_key;
                            tray_status_key = key;
                            changed || tray_built.elapsed() >= std::time::Duration::from_secs(30)
                        }
                        Event::Sources
                        | Event::SourceChanged { .. }
                        // "Version X is available" comes with a config event
                        | Event::Config => true,
                        _ => pairing_changed,
                    };
                    if tray_stale && tray_due.is_none() {
                        tray_due = Some(
                            tokio::time::Instant::now() + std::time::Duration::from_millis(150),
                        );
                    }
                }
            });

            // The window is created on demand (tauri.conf.json: create false), so a
            // --minimized start never loads the webview.
            if !minimized {
                tray::show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps the app in the tray. It hides rather than destroys:
            // WebKitGTK keeps a destroyed window's web process running, so a new window per
            // open leaked about 185 MB each time (H-2 keeps only the on-demand creation).
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.app_handle().tray_by_id(tray::TRAY_ID).is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                    window.state::<Host>().set_ui_visible(false);
                }
            }
            // A window brought back some other way (its taskbar button, a restore) is visible
            // again: the Host polls at the UI's rate and relays Moonlight PIN requests to it
            // (review 5 M2)
            if matches!(
                event,
                WindowEvent::Focused(_) | WindowEvent::Resized(_) | WindowEvent::Moved(_)
            ) {
                let visible =
                    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
                window.state::<Host>().set_ui_visible(visible);
            }
            // Focus says someone looks at it; without it, the window manager decides whether
            // it is on screen (a window left on another workspace isn't, B02-02)
            if let WindowEvent::Focused(focused) = event {
                window.state::<Host>().set_ui_focused(*focused);
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running Pyrovision Host");
    let code = app.run_return(|_, _| {});
    // The window's web data and a last stream record can be written while the app shuts
    // down: the items Remove Pyrovision took go once more, now that nothing writes them,
    // once the engine is stopped and confirmed again (else the pass is skipped and logged).
    // What stays only goes to the log: a record on disk would itself be something left
    // behind, and after `pacman -R` there is no next start to show it. The result screen
    // already gave the `rm` command for each item, to run after Quit (and after a logout,
    // which skips this pass).
    #[cfg(target_os = "linux")]
    tauri::async_runtime::block_on(removal.finish_removal());
    std::process::exit(code);
}
