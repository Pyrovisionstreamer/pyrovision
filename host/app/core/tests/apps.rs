//! Host "Apps": the user's own apps, started on request, their
//! window matched and streamed. Fake platform and mock engine: nothing is started on the
//! real desktop and no window is moved.

mod common;

use common::*;
use futures_util::StreamExt;
use pyrovision_host_core::host::{AppSelect, QuitStop};
use pyrovision_host_core::model::{
    AppEntry, AppState, Event, IfRunning, LaunchState, OnEnd, SourceKind, SourceRef, Window,
};
use pyrovision_host_core::platform::fake::HeldList;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

fn game_window(id: &str, class: &str, title: &str) -> Window {
    Window {
        id: id.into(),
        app: class.into(),
        title: title.into(),
        monitor: "DP-2".into(),
        workspace: "1".into(),
        pid: 4242,
        width: 1920,
        height: 1080,
        ..Default::default()
    }
}

fn game() -> AppEntry {
    let mut a = AppEntry::new("My Game", "mygame --fullscreen");
    a.window.class = Some("mygame*".into());
    a
}

async fn wait_for(rx: &mut Receiver<Event>, pred: impl Fn(&Event) -> bool) -> Event {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("event in time")
            .unwrap();
        if pred(&ev) {
            return ev;
        }
    }
}

async fn wait_launch(rx: &mut Receiver<Event>, want: LaunchState) -> Event {
    wait_for(rx, |e| matches!(e, Event::Launch(l) if l.state == want)).await
}

fn spawns(h: &Harness) -> Vec<Vec<String>> {
    h.fake
        .state
        .lock()
        .unwrap()
        .spawns
        .iter()
        .map(|s| s.argv.clone())
        .collect()
}

/// The program is started by the launch task, just after `select` answers.
async fn wait_spawns(h: &Harness, n: usize) -> Vec<Vec<String>> {
    for _ in 0..200 {
        let s = spawns(h);
        if s.len() >= n {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("expected {n} started programs, got {:?}", spawns(h));
}

/// Add a window after a short delay, as if the program opened it.
fn open_later(h: &Harness, w: Window, after_ms: u64) {
    let fake = h.fake.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(after_ms)).await;
        fake.add_window(w);
    });
}

#[tokio::test]
async fn apps_reach_the_tv_without_their_commands() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let mut shown = game();
    shown.env.insert("SECRET_FLAG".into(), "hunter2".into());
    shown.working_dir = Some("/home/u/games".into());
    let shown = h.host.add_app(shown).unwrap();
    let mut hidden = AppEntry::new("Hidden", "hidden-thing");
    hidden.hidden = true;
    h.host.add_app(hidden).unwrap();

    let body = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&body).unwrap();
    let apps = v["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 1, "the hidden app is left out: {apps:?}");
    assert_eq!(
        apps[0],
        json!({"id": shown.id, "name": "My Game", "state": "stopped", "program": null, "icon": null})
    );
    // The TV learns names, states and icons; nothing of how to run anything
    for secret in [
        "mygame --fullscreen",
        "SECRET_FLAG",
        "hunter2",
        "/home/u/games",
        "hidden-thing",
    ] {
        assert!(!body.contains(secret), "{secret} leaked: {body}");
    }
    // The desktop UI sees everything
    assert_eq!(h.host.ui_sources().await.unwrap().apps.len(), 2);
}

#[tokio::test]
async fn selecting_an_app_starts_it_and_streams_its_window() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "app", "id": app.id}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["launch"]["app_id"], app.id);
    assert_eq!(v["launch"]["state"], "starting");
    assert_eq!(
        wait_spawns(&h, 1).await,
        vec![vec!["mygame".to_string(), "--fullscreen".to_string()]]
    );

    // While it starts: the status says so, and the app is "starting"
    let st: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["launch"]["state"], "starting");
    assert_eq!(st["launch"]["name"], "My Game");
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(src["apps"][0]["state"], "starting");

    // The program opens its window: it goes onto the Pyrovision screen like any program
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x2001 PYRO-1".to_string()),
        "{log:?}"
    );
    assert!(
        log.contains(&"fullscreen win:0x2001 true".to_string()),
        "{log:?}"
    );

    let st: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["launch"]["state"], "ready");
    assert!(st["launch"]["message"].is_null());
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(src["apps"][0]["state"], "running");
    assert_eq!(src["apps"][0]["program"], "win:0x2001");
    let prog = src["programs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "win:0x2001")
        .expect("the window is a program too");
    assert_eq!(prog["active"], true);
}

#[tokio::test]
async fn an_app_that_is_already_running_is_streamed_not_started_again() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    // The fake desktop already has Steam (class "steam", win:0x1001)
    let mut a = AppEntry::new("Steam Big Picture", "steam -gamepadui");
    a.window.class = Some("steam".into());
    let a = h.host.add_app(a).unwrap();
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "app", "id": a.id}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["source"], json!({"kind": "program", "id": "win:0x1001"}));
    assert!(spawns(&h).is_empty(), "nothing was started");
    assert!(h.fake.log().contains(&"move win:0x1001 PYRO-1".to_string()));

    // Without a rule, the program name finds it (class "steam")
    let h2 = Harness::new().await;
    let a2 = h2
        .host
        .add_app(AppEntry::new("Steam", "/usr/bin/steam"))
        .unwrap();
    let out = h2.host.select_app(&a2.id).await.unwrap();
    assert!(matches!(out, AppSelect::Selected(s) if s.id == "win:0x1001"));
    assert!(spawns(&h2).is_empty());
}

#[tokio::test]
async fn an_app_set_to_start_again_ignores_the_window_that_was_there() {
    let h = Harness::new().await;
    let mut a = AppEntry::new("Terminal", "alacritty");
    a.window.class = Some("alacritty".into());
    a.if_running = IfRunning::Launch;
    let a = h.host.add_app(a).unwrap();
    let mut rx = h.host.subscribe();
    // The fake desktop has Alacritty (win:0x1004) already
    let out = h.host.select_app(&a.id).await.unwrap();
    assert!(matches!(out, AppSelect::Launching(_)));
    wait_spawns(&h, 1).await;
    open_later(
        &h,
        game_window("win:0x3001", "Alacritty", "new terminal"),
        80,
    );
    wait_launch(&mut rx, LaunchState::Ready).await;
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x3001 PYRO-1".to_string()),
        "{log:?}"
    );
    assert!(
        !log.iter().any(|l| l.starts_with("move win:0x1004")),
        "{log:?}"
    );
}

#[tokio::test]
async fn the_window_pattern_ignores_other_new_windows() {
    let h = Harness::new().await;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();
    h.host.select_app(&app.id).await.unwrap();
    // Something else opens first (a notification helper); the app is not that
    open_later(&h, game_window("win:0x4001", "popup-helper", "Update"), 40);
    open_later(&h, game_window("win:0x4002", "mygame", "My Game"), 250);
    wait_launch(&mut rx, LaunchState::Ready).await;
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x4002 PYRO-1".to_string()),
        "{log:?}"
    );
    assert!(
        !log.iter().any(|l| l.starts_with("move win:0x4001")),
        "{log:?}"
    );
}

#[tokio::test]
async fn without_a_pattern_the_first_big_new_window_is_the_app() {
    let h = Harness::new().await;
    let app = h
        .host
        .add_app(AppEntry::new("Odd Program", "oddprog"))
        .unwrap();
    let mut rx = h.host.subscribe();
    h.host.select_app(&app.id).await.unwrap();
    let mut splash = game_window("win:0x5001", "OddSplash", "Loading");
    splash.width = 200;
    splash.height = 100;
    open_later(&h, splash, 30);
    open_later(
        &h,
        game_window("win:0x5002", "oddprog.bin", "Odd Program"),
        200,
    );
    wait_launch(&mut rx, LaunchState::Ready).await;
    assert!(h.fake.log().contains(&"move win:0x5002 PYRO-1".to_string()));
}

#[tokio::test]
async fn a_launch_that_opens_no_window_says_so() {
    let h = Harness::new().await;
    // Below the 5 s the UI allows, so the test is quick: store it directly
    let mut a = game();
    a.id = "app:00000001".into();
    a.start_timeout_s = 1;
    h.host.store().update(|c| c.apps.push(a)).unwrap();
    let mut rx = h.host.subscribe();
    h.host.select_app("app:00000001").await.unwrap();
    let ev = wait_launch(&mut rx, LaunchState::Failed).await;
    let Event::Launch(l) = ev else { unreachable!() };
    let msg = l.message.unwrap();
    assert!(msg.contains("My Game"), "{msg}");
    assert!(msg.contains("window pattern"), "{msg}");
    assert!(msg.contains("1 s"), "{msg}");
    // Nothing was moved, killed or closed
    let log = h.fake.log();
    assert!(
        !log.iter()
            .any(|x| x.starts_with("move") || x.starts_with("close")),
        "{log:?}"
    );
    let st = h.host.status().await;
    assert_eq!(st.launch.unwrap().state, LaunchState::Failed);
    let src = h.host.sources().await.unwrap();
    assert_eq!(src.apps[0].state, AppState::Stopped);
}

#[tokio::test]
async fn a_program_that_cannot_start_fails_at_once() {
    let h = Harness::new().await;
    let app = h.host.add_app(game()).unwrap();
    h.fake.state.lock().unwrap().spawn_error = Some("mygame: No such file or directory".into());
    let mut rx = h.host.subscribe();
    h.host.select_app(&app.id).await.unwrap();
    let Event::Launch(l) = wait_launch(&mut rx, LaunchState::Failed).await else {
        unreachable!()
    };
    // The sentence only: the OS's reason goes to the log (and so the report)
    assert_eq!(
        l.message.as_deref(),
        Some("My Game didn't start. Check its command in Pyrovision Host on the PC.")
    );
    // Test, where the user looks for why, says it in the window's own words (it is
    // Pyrovision Host) with the cause on its own line
    let t = h.host.test_app(&app.id).await.unwrap();
    assert!(!t.found && !t.started);
    assert_eq!(t.message, "My Game didn't start. Check its command.");
    assert_eq!(
        t.reason.as_deref(),
        Some("mygame: No such file or directory")
    );
}

#[test]
fn a_refusal_the_user_can_fix_keeps_its_own_words() {
    use pyrovision_host_core::host::{launch_failed_reason, launch_failed_text};
    use pyrovision_host_core::Error;
    let not_found =
        Error::not_found("Couldn't find mygame. Check its command in Pyrovision Host on the PC.");
    assert_eq!(
        launch_failed_text("My Game", &not_found),
        "Couldn't find mygame. Check its command in Pyrovision Host on the PC."
    );
    assert_eq!(launch_failed_reason("My Game", &not_found), None);
    let os = Error::internal("mygame didn't start.").with_detail("permission denied");
    assert_eq!(
        launch_failed_text("My Game", &os),
        "My Game didn't start. Check its command in Pyrovision Host on the PC."
    );
    assert_eq!(
        launch_failed_reason("My Game", &os).as_deref(),
        Some("permission denied")
    );
}

/// Test runs inside Pyrovision Host, so its sentences don't send the user there; the TV's
/// launch message keeps the shared words (above).
#[test]
fn test_says_it_in_the_windows_own_words() {
    use pyrovision_host_core::host::{launch_failed_reason, test_failed_text};
    use pyrovision_host_core::platform::command::not_found_sentence;
    use pyrovision_host_core::Error;
    let not_found = Error::not_found(not_found_sentence("mygame"));
    assert_eq!(
        test_failed_text("My Game", "mygame", &not_found),
        "Couldn't find mygame. Check its command."
    );
    // Nothing more to say under it, as on the TV
    assert_eq!(launch_failed_reason("My Game", &not_found), None);
    let os = Error::internal("mygame didn't start.").with_detail("permission denied");
    assert_eq!(
        test_failed_text("My Game", "mygame", &os),
        "My Game didn't start. Check its command."
    );
    // The launcher's other refusals are already the window's words
    let setting = Error::bad_request(
        "The command starts with a setting (NAME=…). Put it in the app's environment instead.",
    );
    assert_eq!(
        test_failed_text("My Game", "the command", &setting),
        setting.message
    );
}

#[tokio::test]
async fn hidden_unknown_and_malformed_apps_are_refused() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let mut hid = AppEntry::new("Hidden", "x");
    hid.hidden = true;
    let hid = h.host.add_app(hid).unwrap();
    for id in [hid.id.as_str(), "app:deadbeef", "../../etc/passwd", ""] {
        let r = h
            .post(
                &token,
                "/v1/sources/select",
                json!({"kind": "app", "id": id}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{id}");
    }
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "launcher", "id": "x"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert!(spawns(&h).is_empty());
    // An unpaired caller cannot start anything
    let r = h
        .post(
            "nope",
            "/v1/sources/select",
            json!({"kind": "app", "id": hid.id}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn the_stream_ending_closes_or_leaves_the_window_as_the_app_says() {
    for (on_end, closed) in [(OnEnd::CloseWindow, true), (OnEnd::Leave, false)] {
        let h = Harness::new().await;
        let mut a = AppEntry::new("Steam", "steam -gamepadui");
        a.window.class = Some("steam".into());
        a.on_end = on_end;
        let a = h.host.add_app(a).unwrap();
        h.engine.set_streaming(true);
        h.host.poll_status().await;
        h.host.select_app(&a.id).await.unwrap();
        h.engine.set_streaming(false);
        h.host.poll_status().await;
        // A window left open stays on the screen for a quick reconnect until the engine's
        // release (game-screen-resize-crash.md §3 item 2), then goes home
        // A window to close waits for it too (a dropped session's 15 s hold, patch 0123)
        let log = h.fake.log();
        assert!(
            !log.iter()
                .any(|l| l.starts_with("restore win:0x1001") || l.starts_with("close")),
            "{log:?}"
        );
        h.host.display_release("").await.unwrap();
        let log = h.fake.log();
        if closed {
            assert!(log.contains(&"close win:0x1001".to_string()), "{log:?}");
            assert!(
                !log.iter().any(|l| l.starts_with("restore win:0x1001")),
                "{log:?}"
            );
        } else {
            assert!(
                log.iter().any(|l| l.starts_with("restore win:0x1001")),
                "{log:?}"
            );
            assert!(!log.iter().any(|l| l.starts_with("close")), "{log:?}");
        }
    }
}

/// A device back within the screen's hold (a dropped session's automatic reconnect) finds
/// the app set to close still open, and idle still off.
#[tokio::test]
async fn a_reconnect_within_the_hold_keeps_the_app_to_close() {
    let h = Harness::new().await;
    let mut a = AppEntry::new("Steam", "steam -gamepadui");
    a.window.class = Some("steam".into());
    a.on_end = OnEnd::CloseWindow;
    let a = h.host.add_app(a).unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.host.select_app(&a.id).await.unwrap();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let log = h.fake.log();
    assert!(!log.iter().any(|l| l.starts_with("close")), "{log:?}");
    assert!(!log.contains(&"allow_idle".to_string()), "{log:?}");
    assert!(h.fake.state.lock().unwrap().stay_awake);
    // That stream's own end closes it, at its release
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(!h.fake.log().iter().any(|l| l.starts_with("close")));
    h.host.display_release("").await.unwrap();
    let log = h.fake.log();
    assert_eq!(
        log.iter().filter(|l| *l == "close win:0x1001").count(),
        1,
        "{log:?}"
    );
    assert!(!h.fake.state.lock().unwrap().stay_awake);
}

/// A streamed app set to close, then the stream's end: the screen's hold (no release yet).
async fn in_the_hold(h: &Harness) {
    let mut a = AppEntry::new("Steam", "steam -gamepadui");
    a.window.class = Some("steam".into());
    a.on_end = OnEnd::CloseWindow;
    let a = h.host.add_app(a).unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.host.select_app(&a.id).await.unwrap();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(!h.fake.log().iter().any(|l| l.starts_with("close")));
    assert!(h.fake.state.lock().unwrap().stay_awake);
}

fn settled(h: &Harness) {
    let log = h.fake.log();
    assert_eq!(
        log.iter().filter(|l| *l == "close win:0x1001").count(),
        1,
        "{log:?}"
    );
    assert!(!h.fake.state.lock().unwrap().stay_awake, "{log:?}");
}

/// No release from the engine: `screen_grace` settles the stream's end with the screen.
#[tokio::test]
async fn the_hold_ends_at_the_grace_without_a_release() {
    let h = Harness::new().await;
    in_the_hold(&h).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    settled(&h);
    assert!(h.fake.log().contains(&"remove_virtual".to_string()));
}

/// The screen vanished in the hold (Hyprland restarted): the stream's end is settled.
#[tokio::test]
async fn the_hold_ends_when_the_screen_vanishes() {
    let h = Harness::new().await;
    in_the_hold(&h).await;
    h.fake
        .state
        .lock()
        .unwrap()
        .monitors
        .retain(|m| m.connector != "PYRO-1");
    h.host.poll_status().await;
    settled(&h);
}

/// Quit in the hold: idle comes back and the apps set to close close before the Host goes
/// (the stay-awake marker would outlive it).
#[tokio::test]
async fn quit_in_the_hold_settles_the_stream_end() {
    let h = Harness::new().await;
    in_the_hold(&h).await;
    h.host.on_quit(QuitStop::Skip);
    settled(&h);
    // Nothing owed is left for a release that comes after
    h.host.display_release("").await.unwrap();
    settled(&h);
}

#[tokio::test]
async fn editing_apps_is_validated_and_saved() {
    let h = Harness::new().await;
    let bad = AppEntry::new("  ", "x");
    assert!(h.host.add_app(bad).is_err());
    let mut e = AppEntry::new("A", "");
    assert!(h.host.add_app(e.clone()).is_err());
    e.command = "a 'unclosed".into();
    assert!(h.host.add_app(e).is_err());

    let a = h.host.add_app(AppEntry::new("  First  ", "first")).unwrap();
    let b = h.host.add_app(AppEntry::new("Second", "second")).unwrap();
    assert_eq!(a.name, "First", "names are trimmed");
    assert!(a.id.starts_with("app:") && a.id.len() == 12);
    assert_ne!(a.id, b.id);

    // update keeps the id (and the icon) and checks the new values
    let mut a2 = a.clone();
    a2.command = "first --flag".into();
    a2.on_end = OnEnd::CloseWindow;
    let saved = h.host.update_app(a2.clone()).unwrap();
    assert_eq!(saved.command, "first --flag");
    a2.start_timeout_s = 1;
    assert!(h.host.update_app(a2).is_err());
    let mut ghost = a.clone();
    ghost.id = "app:ffffffff".into();
    assert_eq!(h.host.update_app(ghost).unwrap_err().message, "Unknown app");

    // order, then delete
    h.host.reorder_apps(&[b.id.clone(), a.id.clone()]).unwrap();
    let names: Vec<String> = h
        .host
        .store()
        .get()
        .apps
        .into_iter()
        .map(|a| a.name)
        .collect();
    assert_eq!(names, ["Second", "First"]);
    h.host.delete_app(&a.id).unwrap();
    assert_eq!(h.host.store().get().apps.len(), 1);
    assert!(h.host.delete_app(&a.id).is_err());
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];

#[tokio::test]
async fn app_icons_are_served_and_checked() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let a = h.host.add_app(game()).unwrap();
    // No icon yet
    let r = h
        .get(
            &token,
            &format!("/v1/thumbnails/app/{}", a.id.replace(':', "%3A")),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    // Not an image, too big, not an app
    assert!(h.host.set_app_icon(&a.id, b"<svg/>".to_vec()).is_err());
    assert!(h.host.set_app_icon(&a.id, vec![0x89; 2_000_000]).is_err());
    assert!(h.host.set_app_icon("app:ffffffff", PNG.to_vec()).is_err());
    assert!(h.host.set_app_icon("../x", PNG.to_vec()).is_err());

    h.host.set_app_icon(&a.id, PNG.to_vec()).unwrap();
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let icon = src["apps"][0]["icon"].as_str().unwrap().to_string();
    assert_eq!(
        icon,
        format!("/v1/thumbnails/app/{}", a.id.replace(':', "%3A"))
    );
    let r = h.get(&token, &icon).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.headers()["cache-control"], "max-age=3600");
    assert_eq!(r.bytes().await.unwrap().as_ref(), PNG);
    // Needs a token like everything else
    let r = h
        .http
        .get(format!("{}{icon}", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn testing_an_app_reports_the_window_and_moves_nothing() {
    let h = Harness::new().await;
    let app = h.host.add_app(game()).unwrap();
    open_later(
        &h,
        game_window("win:0x6001", "mygame", "My Game - Level 1"),
        100,
    );
    let t = h.host.test_app(&app.id).await.unwrap();
    assert!(t.found && !t.was_running);
    assert_eq!(t.class, "mygame");
    assert_eq!(t.title, "My Game - Level 1");
    assert_eq!(spawns(&h).len(), 1);
    // Running now: a second test starts nothing
    let t = h.host.test_app(&app.id).await.unwrap();
    assert!(t.found && t.was_running);
    assert_eq!(spawns(&h).len(), 1);
    let log = h.fake.log();
    assert!(
        !log.iter()
            .any(|l| l.starts_with("move") || l.starts_with("create_virtual")),
        "a test never touches the Pyrovision screen: {log:?}"
    );
}

#[tokio::test]
async fn launch_progress_reaches_the_websocket() {
    let h = Harness::new().await;
    let token = h.pair("tv-ws").await;
    let app = h.host.add_app(game()).unwrap();
    let url = format!("{}/v1/events", h.link.replace("http://", "ws://"));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let _first = ws.next().await; // the initial status

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x7001", "mygame", "My Game"), 120);
    let mut states = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while states.last().map(String::as_str) != Some("ready") {
        let msg = tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("frames in time")
            .unwrap()
            .unwrap();
        let tokio_tungstenite::tungstenite::Message::Text(t) = msg else {
            continue;
        };
        let v: Value = serde_json::from_str(t.as_str()).unwrap();
        if v["type"] == "launch" {
            assert_eq!(v["app_id"], app.id);
            assert!(v["message"].is_null());
            states.push(v["state"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(states, ["starting", "ready"]);
}

#[tokio::test]
async fn a_newer_launch_takes_over_from_an_older_one() {
    let h = Harness::new().await;
    let slow = h.host.add_app(AppEntry::new("Slow", "slowprog")).unwrap();
    let mut fast = AppEntry::new("Fast", "fastprog");
    fast.window.class = Some("fast".into());
    let fast = h.host.add_app(fast).unwrap();
    let mut rx = h.host.subscribe();
    h.host.select_app(&slow.id).await.unwrap();
    h.host.select_app(&fast.id).await.unwrap();
    open_later(&h, game_window("win:0x8001", "fast", "Fast"), 80);
    let Event::Launch(l) = wait_launch(&mut rx, LaunchState::Ready).await else {
        unreachable!()
    };
    assert_eq!(l.app_id, fast.id);
    // The older one stopped waiting: it never grabs a window, not even a later one
    open_later(&h, game_window("win:0x8002", "slowprog", "Slow"), 20);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x8001 PYRO-1".to_string()),
        "{log:?}"
    );
    assert!(
        !log.iter().any(|l| l.starts_with("move win:0x8002")),
        "{log:?}"
    );
    assert_eq!(h.host.status().await.launch.unwrap().app_id, fast.id);
}

#[tokio::test]
async fn selecting_an_app_that_is_still_starting_starts_it_once() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let mut a = game();
    // Even an app set to start another copy each time: a press while it starts is the same
    a.if_running = IfRunning::Launch;
    let app = h.host.add_app(a).unwrap();
    let mut rx = h.host.subscribe();
    let select = || {
        let (h, token, id) = (&h, token.clone(), app.id.clone());
        async move {
            h.post(
                &token,
                "/v1/sources/select",
                json!({"kind": "app", "id": id}),
            )
            .send()
            .await
            .unwrap()
        }
    };
    // Two at once, then a third while it still starts: all answer the one launch
    let (r1, r2) = tokio::join!(select(), select());
    let r3 = select().await;
    for r in [r1, r2, r3] {
        assert_eq!(r.status(), 202);
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["launch"]["app_id"], app.id);
        assert_eq!(v["launch"]["state"], "starting");
    }
    wait_spawns(&h, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(spawns(&h).len(), 1, "{:?}", spawns(&h));
    open_later(&h, game_window("win:0x5001", "mygame", "My Game"), 20);
    wait_launch(&mut rx, LaunchState::Ready).await;
    // Once it is up, selecting it again follows the app's own rule (start another copy)
    let r = select().await;
    assert_eq!(r.status(), 202);
    wait_spawns(&h, 2).await;
}

/// An app the Host starts during a stream: its window gets the keyboard and the pointer once,
/// after it is on the screen (virtual-display-default.md §2.2).
#[tokio::test]
async fn a_launched_app_gets_the_keyboard_once() {
    let h = Harness::new().await;
    let app = h.host.add_app(game()).unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let mut rx = h.host.subscribe();
    let start = h.fake.log().len();
    h.host.select_app(&app.id).await.unwrap();
    wait_spawns(&h, 1).await;
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 50);
    wait_launch(&mut rx, LaunchState::Ready).await;
    let log = h.fake.log()[start..].to_vec();
    let calls: Vec<&String> = log
        .iter()
        .filter(|l| l.starts_with("focus-window") || l.starts_with("warp"))
        .collect();
    assert_eq!(
        calls,
        vec!["focus-window win:0x2001", "warp PYRO-1"],
        "{log:?}"
    );
    let at = |p: &str| log.iter().position(|l| l == p).unwrap();
    assert!(at("fullscreen win:0x2001 true") < at("focus-window win:0x2001"));
}

/// Windows (the engine's display): the started program's window gets the foreground once,
/// after its window was found and streamed (backlog: "The game does not get focus over the
/// stream on Windows"), so the TV's keyboard and pad reach it.
#[tokio::test]
async fn on_windows_a_launched_app_gets_the_foreground_once() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&app.id).await.unwrap();
    wait_spawns(&h, 1).await;
    // Started, no window yet: nothing to bring to the front
    assert!(
        !h.fake.log().iter().any(|l| l.starts_with("focus-window")),
        "{:?}",
        h.fake.log()
    );
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;

    let log = h.fake.log();
    let focus: Vec<usize> = log
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("focus-window"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(focus.len(), 1, "once: {log:?}");
    assert_eq!(log[focus[0]], "focus-window win:0x2001");
    // After the window was handed to the stream, not before
    let last_other = log
        .iter()
        .rposition(|l| l.contains("win:0x2001") && !l.starts_with("focus-window"));
    assert!(
        last_other.is_none_or(|i| i < focus[0]),
        "the foreground comes last: {log:?}"
    );
    assert_eq!(
        h.fake.state.lock().unwrap().focused_window.as_deref(),
        Some("win:0x2001")
    );
}

/// Windows may refuse the foreground (its foreground rules): the launch is still ready and
/// streams; the refusal is only logged, never retried.
#[tokio::test]
async fn a_refused_foreground_still_streams_the_app() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.engine_makes_virtual = true;
        st.focus_window_error = Some("refused".into());
    }
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    let ev = wait_launch(&mut rx, LaunchState::Ready).await;
    let Event::Launch(l) = ev else { unreachable!() };
    assert!(l.message.is_none(), "{l:?}");
    // Asked once, never again
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 1);
}

/// A launch the user left (another app picked while its window was still being put on the
/// screen) doesn't take the foreground when its select finishes: the newer one does.
#[tokio::test]
async fn a_launch_overtaken_during_its_select_leaves_the_foreground() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.engine_makes_virtual = true;
        st.move_delay = Some(Duration::from_millis(600));
    }
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let a = h.host.add_app(game()).unwrap();
    let mut other = AppEntry::new("Other Game", "othergame");
    other.window.class = Some("othergame*".into());
    let b = h.host.add_app(other).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&a.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 50);
    // A's window is being moved onto the screen (its select runs): the user picks B
    let mut moving = false;
    for _ in 0..300 {
        if h.fake.log().iter().any(|l| l == "move win:0x2001 PYRO-1") {
            moving = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(moving, "{:?}", h.fake.log());
    h.host.select_app(&b.id).await.unwrap();
    open_later(&h, game_window("win:0x3001", "othergame", "Other Game"), 50);
    wait_launch(&mut rx, LaunchState::Ready).await;

    let log = h.fake.log();
    assert!(
        !log.iter().any(|l| l == "focus-window win:0x2001"),
        "the overtaken launch took the foreground: {log:?}"
    );
    assert!(
        log.iter().any(|l| l == "focus-window win:0x3001"),
        "{log:?}"
    );
}

fn focus_calls(h: &Harness) -> Vec<String> {
    h.fake
        .log()
        .into_iter()
        .filter(|l| l.starts_with("focus-window"))
        .collect()
}

/// The TV's usual flow (HomeActivity.chooseApp, not streaming: pick the app, wait for
/// Ready, then start the stream): the launch only stages its window, so nothing is brought
/// to the front then (review L4); the stream that shows it does it, once.
#[tokio::test]
async fn on_windows_a_launch_staged_before_the_stream_gets_the_foreground_at_its_start() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.engine_makes_virtual = true;
        st.create_error = Some("no display before the stream".into());
    }
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 0);

    h.fake.state.lock().unwrap().create_error = None;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(focus_calls(&h), vec!["focus-window win:0x2001"]);
    assert_eq!(
        h.fake.state.lock().unwrap().focused_window.as_deref(),
        Some("win:0x2001")
    );
    // Never twice: the window staged again for the next stream owes nothing
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x2001".into(),
        })
        .await
        .unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 1);
}

/// The app is picked again just after its stream ended, before a tick saw the end: that end
/// neither closes its window nor drops the foreground it is owed.
#[tokio::test]
async fn on_windows_an_app_picked_before_the_tick_saw_the_end_is_shown() {
    let h = Harness::new().await;
    let a = streaming_close_app(&h).await;
    assert_eq!(focus_calls(&h).len(), 1);

    h.engine.set_streaming(false);
    h.host.select_app(&a.id).await.unwrap();
    h.host.poll_status().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let log = h.fake.log();
    assert!(!log.iter().any(|l| l.starts_with("close ")), "{log:?}");
    assert_eq!(focus_calls(&h).len(), 2, "{log:?}");
}

/// Another device streams first: the staged app is brought to the front at its own
/// device's stream.
#[tokio::test]
async fn on_windows_a_staged_app_keeps_its_foreground_through_another_devices_stream() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.pair_with("tv", Some(TV_CERT)).await;
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    let mut a = AppEntry::new("Steam Big Picture", "steam -gamepadui");
    a.window.class = Some("steam".into());
    let a = h.host.add_app(a).unwrap();
    h.host
        .select_app_for(&a.id, Some("tv".into()))
        .await
        .unwrap();

    let stream_of = |uuid: &str| {
        vec![MockSession::new(
            uuid,
            "TV",
            "192.0.2.60",
            "hevc",
            1080,
            3.0,
        )]
    };
    h.engine.set_sessions(stream_of("someone-else"));
    h.host.poll_status().await;
    assert!(focus_calls(&h).is_empty(), "{:?}", h.fake.log());
    h.engine.set_sessions(vec![]);
    h.host.poll_status().await;
    h.engine.set_sessions(stream_of(&uuid));
    h.host.poll_status().await;
    assert_eq!(focus_calls(&h), vec!["focus-window win:0x1001"]);
}

/// An app launched from a TV without a known engine client waits for the one stream from that
/// TV's address, never for any other.
#[tokio::test]
async fn on_windows_a_launch_without_an_engine_client_goes_by_address() {
    for (streams, shown) in [
        (&["192.0.2.63"][..], false),
        (&["127.0.0.1", "127.0.0.1"][..], false),
        (&["192.0.2.63", "127.0.0.1"][..], true),
    ] {
        let h = Harness::new().await;
        h.fake.state.lock().unwrap().engine_makes_virtual = true;
        h.pair_tv("tv").await;
        let mut a = AppEntry::new("Steam Big Picture", "steam -gamepadui");
        a.window.class = Some("steam".into());
        let a = h.host.add_app(a).unwrap();
        h.host
            .select_app_for(&a.id, Some("tv".into()))
            .await
            .unwrap();
        let session = |(i, ip): (usize, &&str)| {
            MockSession::new(&format!("client-{i}"), "TV", ip, "hevc", 1080, 3.0)
        };
        h.engine
            .set_sessions(streams.iter().enumerate().map(session).collect());
        h.host.poll_status().await;
        assert_eq!(!focus_calls(&h).is_empty(), shown, "{streams:?}");
        let moved = h.fake.log().iter().any(|l| l == "move win:0x1001 PYRO-1");
        assert_eq!(moved, shown, "{streams:?}");
    }
}

/// Another device starts streaming while the app a TV launched still opens its window: the app
/// waits for that TV's stream, and gets the foreground there.
#[tokio::test]
async fn on_windows_a_launch_waits_through_a_stream_that_starts_meanwhile() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.pair_with("tv", Some(TV_CERT)).await;
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();
    h.host
        .select_app_for(&app.id, Some("tv".into()))
        .await
        .unwrap();
    let stream_of = |uuid: &str| {
        let ip = "192.0.2.60";
        vec![MockSession::new(uuid, "TV", ip, "hevc", 1080, 3.0)]
    };
    h.engine.set_sessions(stream_of("someone-else"));
    h.host.poll_status().await;
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 0);
    wait_launch(&mut rx, LaunchState::Ready).await;
    h.host.poll_status().await;
    let moved = |h: &Harness| h.fake.log().iter().any(|l| l == "move win:0x2001 PYRO-1");
    assert!(!moved(&h), "{:?}", h.fake.log());

    h.engine.set_sessions(stream_of(&uuid));
    h.host.poll_status().await;
    assert!(moved(&h), "{:?}", h.fake.log());
    assert_eq!(focus_calls(&h), vec!["focus-window win:0x2001"]);
}

/// The window opens while its device streams, before the engine's display is listed.
#[tokio::test]
async fn on_windows_a_launch_waits_for_a_display_listed_late() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.pair_with("tv", Some(TV_CERT)).await;
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();
    h.host
        .select_app_for(&app.id, Some("tv".into()))
        .await
        .unwrap();
    h.fake.state.lock().unwrap().create_error = Some("not listed yet".into());
    let ip = "192.0.2.60";
    h.engine
        .set_sessions(vec![MockSession::new(&uuid, "TV", ip, "hevc", 1080, 3.0)]);
    h.host.poll_status().await;
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 0);
    wait_launch(&mut rx, LaunchState::Ready).await;
    h.host.poll_status().await;
    h.fake.state.lock().unwrap().create_error = None;
    h.host.poll_status().await;
    let log = h.fake.log();
    assert!(log.iter().any(|l| l == "move win:0x2001 PYRO-1"), "{log:?}");
    assert_eq!(focus_calls(&h), vec!["focus-window win:0x2001"]);
}

/// An app set to close its window, picked again as its stream ended: when no stream comes for
/// it, its window closes after all.
#[tokio::test]
async fn on_windows_an_app_picked_again_for_no_stream_still_closes() {
    let ttl = Duration::from_secs(1);
    let h = Harness::with(|o| o.stage_ttl = ttl).await;
    let a = streaming_close_app(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Game".into());
    h.host.select_app(&a.id).await.unwrap();
    h.host.poll_status().await;
    assert!(!closed(&h));
    tokio::time::sleep(ttl).await;
    h.host.poll_status().await;
    assert!(closed(&h), "{:?}", h.fake.log());
}

/// Staged, then the user picks another program before the stream starts: the staged app
/// is no longer owed the foreground.
#[tokio::test]
async fn on_windows_a_staged_launch_overtaken_before_the_stream_leaves_the_foreground() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;
    // The fake desktop has Alacritty (win:0x1004): picked as a program, staged too
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1004".into(),
        })
        .await
        .unwrap();

    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 0);
    assert!(focus_calls(&h).is_empty(), "{:?}", h.fake.log());
}

/// The stream's select of the staged window fails: what was owed is dropped with it, so a
/// later stream of the same window (a plain pick, which owes nothing) doesn't focus it.
#[tokio::test]
async fn on_windows_a_failed_staged_select_drops_the_owed_foreground() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();
    let pick = || SourceRef {
        kind: SourceKind::Program,
        id: "win:0x2001".into(),
    };

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;
    // The stream starts but its select of the staged window fails
    h.fake.state.lock().unwrap().list_windows_error = Some("gone".into());
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.fake.state.lock().unwrap().list_windows_error = None;
    // (a select that worked would have focused it here)
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 0);

    // Later: the stream ends, the same window is picked by hand and streamed
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.select(pick()).await.unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(h.host.status().await.source, Some(pick()));
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 0);
}

/// An app already running (reused, nothing started) gets the foreground once too: at once
/// while a stream runs, else at the start of the stream it was staged for.
#[tokio::test]
async fn on_windows_a_reused_app_gets_the_foreground_once() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    // The fake desktop already has Steam (class "steam", win:0x1001)
    let mut a = AppEntry::new("Steam Big Picture", "steam -gamepadui");
    a.window.class = Some("steam".into());
    let a = h.host.add_app(a).unwrap();

    // No stream: staged only
    let out = h.host.select_app(&a.id).await.unwrap();
    assert!(matches!(out, AppSelect::Selected(s) if s.id == "win:0x1001"));
    assert_eq!(h.fake.state.lock().unwrap().focus_window_calls, 0);

    // The stream starts: brought to the front once
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(focus_calls(&h), vec!["focus-window win:0x1001"]);

    // Picked again during the stream: once more, at once
    let out = h.host.select_app(&a.id).await.unwrap();
    assert!(matches!(out, AppSelect::Selected(s) if s.id == "win:0x1001"));
    assert!(spawns(&h).is_empty(), "nothing was started");
    assert_eq!(
        focus_calls(&h),
        vec!["focus-window win:0x1001", "focus-window win:0x1001"]
    );
}

/// Linux keeps its own focus (`focus_if_owed`, at the stream that first shows the program):
/// the launch itself doesn't focus there.
#[tokio::test]
async fn on_linux_the_launch_itself_does_not_focus() {
    let h = Harness::new().await;
    let app = h.host.add_app(game()).unwrap();
    let mut rx = h.host.subscribe();

    h.host.select_app(&app.id).await.unwrap();
    open_later(&h, game_window("win:0x2001", "mygame", "My Game"), 100);
    wait_launch(&mut rx, LaunchState::Ready).await;
    let log = h.fake.log();
    assert!(
        !log.iter().any(|l| l.starts_with("focus-window")),
        "{log:?}"
    );
}

/// Select the app on the running stream and wait out the status poll that follows a
/// switch, which would otherwise see what the test does next. The poll takes its turn before
/// the event can be read here, so ours comes after it.
async fn select_app_settled(h: &Harness, id: &str) {
    let mut rx = h.host.subscribe();
    h.host.select_app(id).await.unwrap();
    wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    h.host.poll_status().await;
}

/// An app set to close its window, on the running stream, with the select's own status poll
/// done: only the test's ticks see what comes next.
async fn streaming_close_app(h: &Harness) -> AppEntry {
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    let mut a = AppEntry::new("Steam Big Picture", "steam -gamepadui");
    a.window.class = Some("steam".into());
    a.on_end = OnEnd::CloseWindow;
    let a = h.host.add_app(a).unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    select_app_settled(h, &a.id).await;
    a
}

type Pick = tokio::task::JoinHandle<pyrovision_host_core::error::Result<AppSelect>>;

/// A pick of the app `id`, held after it read its window list number `list` (0: the first
/// look, 1: the look under the lock, 2: the select's own) until the sender is used.
async fn held_pick(h: &Harness, id: &str, list: u32) -> (Pick, std::sync::mpsc::Sender<()>) {
    let (taken_tx, taken) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    h.fake.state.lock().unwrap().held_window_list = Some(HeldList {
        skip: list,
        taken: taken_tx,
        release: release_rx,
    });
    let (host, app) = (h.host.clone(), id.to_string());
    let pick = tokio::spawn(async move { host.select_app(&app).await });
    tokio::time::timeout(Duration::from_secs(5), taken)
        .await
        .expect("the pick reads that list")
        .unwrap();
    (pick, release)
}

/// Pick the app `id` with a status tick, then `meanwhile`, in the middle of it
/// ([`held_pick`]). The tick must wait for the pick: it gets half a second to show
/// otherwise.
async fn pick_across_a_tick(h: &Harness, id: &str, list: u32, meanwhile: impl FnOnce()) {
    let (pick, release) = held_pick(h, id, list).await;
    let host = h.host.clone();
    let mut tick = tokio::spawn(async move { host.poll_status().await });
    let early = tokio::time::timeout(Duration::from_millis(500), &mut tick).await;
    meanwhile();
    release.send(()).unwrap();
    let picked = pick.await.unwrap();
    assert!(matches!(picked, Ok(AppSelect::Selected(_))), "{picked:?}");
    if early.is_err() {
        tick.await.unwrap();
    }
}

fn closed(h: &Harness) -> bool {
    h.fake.log().iter().any(|l| l.starts_with("close "))
}

/// A tick sees the older stream's end while the app is being picked again: the pick is
/// accepted, so its window stays open and the next stream shows it.
#[tokio::test]
async fn on_windows_a_stream_end_during_a_pick_leaves_the_picked_app_open() {
    for list in [1, 2] {
        let h = Harness::new().await;
        let a = streaming_close_app(&h).await;
        h.engine.set_streaming(false);
        pick_across_a_tick(&h, &a.id, list, || ()).await;
        assert!(!closed(&h), "list {list}: {:?}", h.fake.log());
        h.engine.set_streaming(true);
        h.host.poll_status().await;
        assert!(!closed(&h), "list {list}: {:?}", h.fake.log());
        assert_eq!(focus_calls(&h).len(), 2, "list {list}: {:?}", h.fake.log());
    }
}

/// The tick closes the window before the pick has the lock: the app starts again.
#[tokio::test]
async fn on_windows_an_app_closed_as_it_is_picked_starts_again() {
    let h = Harness::new().await;
    let a = streaming_close_app(&h).await;
    h.engine.set_streaming(false);
    let (pick, release) = held_pick(&h, &a.id, 0).await;
    h.host.poll_status().await;
    assert!(closed(&h), "{:?}", h.fake.log());
    release.send(()).unwrap();
    let picked = pick.await.unwrap();
    assert!(matches!(picked, Ok(AppSelect::Launching(_))), "{picked:?}");
}

/// The same when the next stream starts before the pick is done: the end that tick saw is
/// over, and the app is on the new stream.
#[tokio::test]
async fn on_windows_an_old_end_leaves_an_app_picked_onto_the_next_stream_open() {
    let h = Harness::new().await;
    let a = streaming_close_app(&h).await;
    h.engine.set_streaming(false);
    pick_across_a_tick(&h, &a.id, 1, || h.engine.set_streaming(true)).await;
    h.host.poll_status().await;
    assert!(!closed(&h), "{:?}", h.fake.log());
    let log = h.fake.log();
    assert!(!log.iter().any(|l| l.starts_with("restore ")), "{log:?}");
    assert_eq!(focus_calls(&h).len(), 2, "{:?}", h.fake.log());
}

/// The same when the tick forgets an earlier pick whose stream didn't come.
#[tokio::test]
async fn on_windows_an_expiry_during_a_pick_leaves_the_picked_app_open() {
    let ttl = Duration::from_secs(1);
    let h = Harness::with(|o| o.stage_ttl = ttl).await;
    let a = streaming_close_app(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Game".into());
    h.host.select_app(&a.id).await.unwrap();
    h.host.poll_status().await;
    assert!(!closed(&h), "{:?}", h.fake.log());
    tokio::time::sleep(ttl).await;
    pick_across_a_tick(&h, &a.id, 1, || ()).await;
    assert!(!closed(&h), "{:?}", h.fake.log());
}
