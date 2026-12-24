//! Source switching against the mock engine and the fake platform: displays,
//! programs on the Pyrovision screen, auto stream refresh, the power watchdog.

mod common;

use common::*;
use pyrovision_host_core::error::Code;
use pyrovision_host_core::model::{Event, SourceKind, SourceRef};
use pyrovision_host_core::store::ScreenSettings;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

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

fn display(id: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::Display,
        id: id.into(),
    }
}

fn program(id: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::Program,
        id: id.into(),
    }
}

#[tokio::test]
async fn display_switch_needs_a_stream() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "display", "id": GIGA_ID}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "no_session");
    for bad in [
        json!({"kind": "display", "id": "edid:nope"}),
        json!({"kind": "program", "id": "win:0xdead"}),
    ] {
        let r = h
            .post(&token, "/v1/sources/select", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{bad}");
    }
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "window", "id": "x"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
}

#[tokio::test]
async fn display_switch_is_confirmed_live() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let mut rx = h.host.subscribe();

    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "display", "id": GIGA_ID}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"source": {"kind": "display", "id": GIGA_ID}, "devices": 1})
    );
    // Friendly id -> EDID -> the connector the engine knows.
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["DP-2"]);

    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        ev,
        Event::SourceChanged {
            source: display(GIGA_ID),
            live: true
        }
    );
    let s = h.host.status().await;
    assert_eq!(s.source, Some(display(GIGA_ID)));
    let src = h.host.sources().await.unwrap();
    assert!(src.displays.iter().any(|d| d.id == GIGA_ID && d.active));
    // Displays never touch windows or the virtual output.
    assert!(h
        .fake
        .log()
        .iter()
        .all(|l| !l.starts_with("move") && !l.starts_with("create")));
}

/// GNOME and KDE (for now): a monitor picked mid-stream goes to the engine by the adapter's
/// name, with no `GET /api/displays` (with capture = portal it opens a second portal
/// session: a dialog on an unattended PC, or a new restore token under the stream's).
#[tokio::test]
async fn a_desk_only_display_switch_asks_the_engine_no_display_list() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().desk_only = true;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let mut rx = h.host.subscribe();
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "display", "id": GIGA_ID}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["DP-2"]);
    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        ev,
        Event::SourceChanged {
            source: display(GIGA_ID),
            live: true
        }
    );
    let calls = h.engine.state.lock().unwrap().calls.clone();
    assert!(calls.iter().all(|(_, p)| p != "/api/displays"), "{calls:?}");
}

/// Once after the Host starts, when the engine answers with no stream, what an earlier Host
/// left on mid-stream is undone (GNOME: its stay-awake holder, bound to the engine); never
/// while a stream runs, and only once.
#[tokio::test]
async fn an_earlier_hosts_stay_awake_is_undone_once_with_no_stream() {
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(h.fake.state.lock().unwrap().leftover_clears, 0);
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(h.fake.state.lock().unwrap().leftover_clears, 1);
    let h = Harness::new().await;
    h.host.poll_status().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert_eq!(h.fake.state.lock().unwrap().leftover_clears, 1);
}

#[tokio::test]
async fn gives_up_after_the_timeout() {
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().ignore_switch = true;
    let mut rx = h.host.subscribe();
    let started = std::time::Instant::now();
    h.host.select(display(GIGA_ID)).await.unwrap();
    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        ev,
        Event::SourceChanged {
            source: display(GIGA_ID),
            live: false
        }
    );
    // The harness uses a 600 ms timeout instead of 3 s.
    assert!(started.elapsed() >= Duration::from_millis(550));
}

#[tokio::test]
async fn program_is_staged_then_streamed_on_the_screen() {
    let h = Harness::new().await;
    // Not streaming: programs can be staged.
    h.host.select(program("win:0x1002")).await.unwrap();
    assert_eq!(
        h.fake.log(),
        vec![
            "create_virtual 1920x1080@120",
            // The desktop's bar comes to the new screen before the program goes full
            // screen over it, and before the move (no second resize)
            "wait_panels PYRO-1",
            "move win:0x1002 PYRO-1",
            "fullscreen win:0x1002 true",
        ]
    );
    assert!(h.engine.state.lock().unwrap().switches.is_empty());
    let src = h.host.sources().await.unwrap();
    // The Pyrovision screen is never a display entry.
    assert_eq!(src.displays.len(), 2);
    assert!(src
        .programs
        .iter()
        .any(|p| p.id == "win:0x1002" && p.active));

    // The stream starts: power watchdog and the staged program goes live on PYRO-1.
    let mut rx = h.host.subscribe();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(h.fake.log().contains(&"wake".to_string()));
    assert!(h.fake.log().contains(&"stay_awake".to_string()));
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        ev,
        Event::SourceChanged {
            source: program("win:0x1002"),
            live: true
        }
    );
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));

    // Another program: the first goes home, the second takes the screen, the
    // engine stays on PYRO-1 (no second display switch).
    h.host.select(program("win:0x1003")).await.unwrap();
    let log = h.fake.log();
    assert!(
        log.contains(&"restore win:0x1002 DP-1".to_string()),
        "{log:?}"
    );
    assert!(log.contains(&"move win:0x1003 PYRO-1".to_string()));
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    assert_eq!(
        log.iter()
            .filter(|l| l.starts_with("create_virtual"))
            .count(),
        1
    );

    // The client leaves: the program stays on the screen for a quick reconnect
    // (game-screen-resize-crash.md §3 item 2) until the engine's release, then goes home;
    // idle comes back with the release too.
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    let log = h.fake.log();
    assert!(!log.contains(&"allow_idle".to_string()), "{log:?}");
    assert!(
        !log.iter().any(|l| l.starts_with("restore win:0x1003")),
        "{log:?}"
    );
    h.host.display_release("").await.unwrap();
    let log = h.fake.log();
    assert!(log.contains(&"allow_idle".to_string()), "{log:?}");
    assert!(
        log.contains(&"restore win:0x1003 DP-2".to_string()),
        "{log:?}"
    );
    // ...and then the Pyrovision screen goes away
    let restore = log.iter().position(|l| l == "restore win:0x1003 DP-2");
    let remove = log.iter().position(|l| l == "remove_virtual");
    assert!(remove > restore, "{log:?}");
    assert_eq!(h.host.status().await.source, None);
}

#[tokio::test]
async fn program_mid_stream_switches_engine_to_the_screen() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let mut rx = h.host.subscribe();
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1001"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert!(matches!(ev, Event::SourceChanged { live: true, .. }));

    // Back to a monitor.
    h.host.select(display(LG_ID)).await.unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().switches,
        vec!["PYRO-1", "DP-1"]
    );
}

#[tokio::test]
async fn program_chosen_as_the_stream_starts_goes_live() {
    // The TV selects a program and starts the stream at once; the stream starts while
    // the Host is still putting the window on the screen.
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.state.lock().unwrap().stream_after_reads = Some(1);
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1001"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
}

#[tokio::test]
async fn screen_change_mid_stream_never_resizes_under_a_program() {
    // game-screen-resize-crash.md §3 item 1: with a program on the screen its size stays
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.host.select(program("win:0x1002")).await.unwrap();
    let deferred = h
        .host
        .set_screen(ScreenSettings {
            width: 2560,
            height: 1440,
            fps: 120,
            match_tv: false,
        })
        .await
        .unwrap();
    // Saved for the next time the screen is made (and the UI told so); nothing resized now
    assert!(deferred);
    assert!(
        h.fake
            .log()
            .iter()
            .all(|l| !l.starts_with("set_virtual_mode")),
        "{:?}",
        h.fake.log()
    );
    assert_eq!(
        h.host
            .store()
            .read(|c| (c.screen.width, c.screen.height, c.screen.fps)),
        (2560, 1440, 120)
    );
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
}

#[tokio::test]
async fn screen_change_mid_stream_resizes_a_desktop_screen() {
    let h = Harness::new().await;
    h.host
        .display_prepare(pyrovision_host_core::vdisplay::PrepareRequest {
            width: 1920,
            height: 1080,
            refresh_mhz: 60_000,
            ..Default::default()
        })
        .await
        .unwrap();
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().display = "PYRO-1".into();
    h.host.poll_status().await;
    h.host
        .set_screen(ScreenSettings {
            width: 2560,
            height: 1440,
            fps: 120,
            match_tv: false,
        })
        .await
        .unwrap();
    assert!(h
        .fake
        .log()
        .contains(&"set_virtual_mode 2560x1440@240".to_string()));
    let s = h.host.sources().await.unwrap();
    assert_eq!(
        (s.screen.width, s.screen.height, s.screen.refresh),
        (2560, 1440, 240)
    );

    // Match TV takes the session's size.
    h.host
        .set_screen(ScreenSettings {
            width: 0,
            height: 0,
            fps: 60,
            match_tv: true,
        })
        .await
        .unwrap();
    assert!(h
        .fake
        .log()
        .contains(&"set_virtual_mode 1920x1080@120".to_string()));

    let bad = h
        .host
        .set_screen(ScreenSettings {
            width: 1234,
            height: 567,
            fps: 60,
            match_tv: false,
        })
        .await;
    assert!(bad.is_err());
    let bad = h
        .host
        .set_screen(ScreenSettings {
            width: 1920,
            height: 1080,
            fps: 75,
            match_tv: false,
        })
        .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn closed_windows_drop_out() {
    let h = Harness::new().await;
    h.host.select(program("win:0x1004")).await.unwrap();
    let mut rx = h.host.subscribe();
    h.fake.remove_window("win:0x1004");
    h.host.refresh_sources().await;
    wait_for(&mut rx, |e| *e == Event::Sources).await;
    let s = h.host.sources().await.unwrap();
    assert_eq!(s.programs.len(), 3);
    assert!(s.programs.iter().all(|p| !p.active));
}

#[tokio::test]
async fn profiles_write_engine_config() {
    let h = Harness::new().await;
    h.host.apply_profile("couch").await.unwrap();
    let config = h.engine.state.lock().unwrap().config.clone();
    assert_eq!(config["max_bitrate"], "40000");
    // The rest of the config survives (POST /api/config replaces the file).
    assert_eq!(config["capture"], "wlr");
    assert_eq!(config["output_name"], "DP-1");
    assert!(!config.contains_key("version"));
    assert_eq!(h.host.profiles().1.as_deref(), Some("couch"));
    assert!(h.host.apply_profile("nope").await.is_err());
}

/// Start at login's slow part (Windows: the logon task, read through PowerShell) is read
/// by Health only: the status ticks (every second while streaming) and the window's state
/// the tray reads on each of them never read it again.
#[tokio::test]
async fn status_ticks_never_read_start_at_login_again() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().streaming = true;
    for _ in 0..20 {
        h.host.poll_status().await;
        h.host.ui_state().await.unwrap();
    }
    assert_eq!(h.fake.state.lock().unwrap().autostart_refreshes, 0);
    h.host.health().await;
    assert_eq!(h.fake.state.lock().unwrap().autostart_refreshes, 1);
}

#[tokio::test]
async fn health_checks_and_fixes() {
    let h = Harness::new().await;
    let checks = h.host.health().await;
    let state = |id: &str| {
        checks
            .iter()
            .find(|c| c.id == id)
            .map(|c| serde_json::to_value(c.state).unwrap())
            .unwrap_or(Value::Null)
    };
    assert_eq!(state("engine"), "ok");
    assert_eq!(state("engine_login"), Value::Null, "there is no login");
    assert_eq!(state("engine_build"), "ok");
    assert_eq!(state("firewall"), "fail");
    assert_eq!(state("autostart"), "warn");
    let fw = checks.iter().find(|c| c.id == "firewall").unwrap();
    assert!(fw.fix.as_ref().unwrap().command.is_some());
    // First run with the link port closed: say so first, by port.
    assert!(
        fw.detail
            .starts_with("TCP 47970 (Pyrovision link) isn't allowed"),
        "{}",
        fw.detail
    );
    assert!(fw.detail.contains("UDP 47998-48000"), "{}", fw.detail);
    assert!(fw.blocks_all, "the stream ports are closed: {fw:?}");

    // A failing check with nothing its fix may change (Windows: only the user's own
    // blocking rules) offers no fix
    h.fake.state.lock().unwrap().firewall_no_fix = true;
    let checks = h.host.health().await;
    let fw = checks.iter().find(|c| c.id == "firewall").unwrap();
    assert_eq!(serde_json::to_value(fw.state).unwrap(), "fail");
    assert!(fw.fix.is_none(), "{fw:?}");
    h.fake.state.lock().unwrap().firewall_no_fix = false;

    // Rules it can't read (Linux: firewalld's "server" polkit policy): a warning, not a list
    // of closed ports, that keeps its fix, also after the fix ran
    h.fake.state.lock().unwrap().firewall_unread = true;
    for _ in 0..2 {
        let checks = h.host.health().await;
        let fw = checks.iter().find(|c| c.id == "firewall").unwrap();
        assert_eq!(serde_json::to_value(fw.state).unwrap(), "warn");
        assert_eq!(fw.detail, "Fake firewall hides its rules");
        assert!(!fw.blocks_all, "{fw:?}");
        assert!(fw.fix.as_ref().unwrap().command.is_some(), "{fw:?}");
        h.host.run_fix("firewall").await.unwrap();
    }
    {
        let mut s = h.fake.state.lock().unwrap();
        s.firewall_unread = false;
        s.firewall_open = false;
    }

    h.host.run_fix("firewall").await.unwrap();
    h.host.run_fix("autostart").await.unwrap();
    let checks = h.host.health().await;
    assert!(checks
        .iter()
        .all(|c| c.state != pyrovision_host_core::health::CheckState::Fail));

    // The CUDA guard.
    h.engine.state.lock().unwrap().log.push_str(
        "[x]: Warning: NVENC without CUDA support. Reverting back to GPU -> RAM -> GPU\n",
    );
    let checks = h.host.health().await;
    let b = checks.iter().find(|c| c.id == "engine_build").unwrap();
    assert_eq!(serde_json::to_value(b.state).unwrap(), "fail");
}

/// A fix runs once at a time: a second click while it runs (Windows: the first UAC prompt
/// not up yet) is refused, not a second elevated script. The firewall fix runs what Health
/// showed, without checking again first, and Health checks after it (VM report
/// 2026-11-03-0010).
#[tokio::test]
async fn a_fix_runs_once_at_a_time_from_what_health_showed() {
    let h = Harness::new().await;
    h.host.health().await;
    assert_eq!(h.fake.state.lock().unwrap().firewall_checks, 1);
    h.fake.state.lock().unwrap().firewall_fix_delay = Some(Duration::from_millis(300));
    let first = tokio::spawn({
        let host = h.host.clone();
        async move { host.run_fix("firewall").await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let err = h.host.run_fix("firewall").await.unwrap_err();
    assert_eq!(err.code, pyrovision_host_core::error::Code::Conflict);
    assert_eq!(err.message, "This fix is already running.");
    // Another fix isn't held up by it
    h.host.run_fix("autostart").await.unwrap();
    first.await.unwrap().unwrap();
    let fixes = h.fake.log().iter().filter(|c| *c == "firewall fix").count();
    assert_eq!(fixes, 1);
    // Health's, then one in the Health after each fix: none before the firewall fix
    assert_eq!(h.fake.state.lock().unwrap().firewall_checks, 3);

    // Done: it can run again
    h.fake.state.lock().unwrap().firewall_fix_delay = None;
    h.host.run_fix("firewall").await.unwrap();
}

/// The firewall check is told the port the running engine reports, and nothing when it isn't
/// answering, in Health and in the fix.
#[tokio::test]
async fn the_firewall_check_gets_the_engines_own_port() {
    let port = |h: &Harness| h.fake.state.lock().unwrap().firewall_engine_port;
    let h = Harness::new().await;
    h.host.health().await;
    assert_eq!(port(&h), Some(47989));
    h.fake.state.lock().unwrap().firewall_open = false;
    h.host.run_fix("firewall").await.unwrap();
    assert_eq!(port(&h), Some(47989));
    h.engine.state.lock().unwrap().no_pyrovision_api = true;
    h.host.health().await;
    assert_eq!(port(&h), None);
}

/// The firewall fix runs the report Health showed only while it is for the same link port
/// and programs (`Firewall::inputs`) and recent; otherwise it checks again first.
#[tokio::test]
async fn the_firewall_fix_checks_again_when_what_health_showed_is_out_of_date() {
    let checks = |h: &Harness| h.fake.state.lock().unwrap().firewall_checks;
    let fix = |h: &Harness| {
        let s = &mut h.fake.state.lock().unwrap();
        s.firewall_open = false;
    };
    let h = Harness::new().await;
    // Another program than when Health checked (Windows: the engine reinstalled elsewhere)
    h.host.health().await;
    h.fake.state.lock().unwrap().firewall_inputs = "engine moved".into();
    let before = checks(&h);
    h.host.run_fix("firewall").await.unwrap();
    // One check before the fix, one in Health after it
    assert_eq!(checks(&h), before + 2);

    // Another link port
    fix(&h);
    h.host.health().await;
    let s = h.host.settings();
    h.host
        .save_settings(pyrovision_host_core::host::SettingsInput {
            link_port: 47971,
            host_name: s.host_name,
        })
        .unwrap();
    let before = checks(&h);
    h.host.run_fix("firewall").await.unwrap();
    assert_eq!(checks(&h), before + 2);

    // The same, recent: no check before the fix
    fix(&h);
    h.host.health().await;
    let before = checks(&h);
    h.host.run_fix("firewall").await.unwrap();
    assert_eq!(checks(&h), before + 1);

    // Too old
    let h = Harness::with(|o| {
        o.firewall_report_ttl = Duration::ZERO;
    })
    .await;
    h.host.health().await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let before = checks(&h);
    h.host.run_fix("firewall").await.unwrap();
    assert_eq!(checks(&h), before + 2);
}

/// Plan item H-3: no Pyrovision screen while a physical monitor reports 0x0 (asleep).
#[tokio::test]
async fn no_screen_while_a_monitor_is_dark() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.monitors[0].width = 0;
        st.monitors[0].height = 0;
    }
    let err = h.host.select(program("win:0x1002")).await.unwrap_err();
    assert_eq!(err.code.as_str(), "conflict");
    assert!(err.message.contains("0x0"), "{}", err.message);
    assert!(
        !h.fake
            .log()
            .iter()
            .any(|l| l.starts_with("create_virtual") || l.starts_with("move")),
        "{:?}",
        h.fake.log()
    );

    // It woke the displays first and waited for them
    assert!(h.fake.log().contains(&"wake".to_string()));

    // The monitor wakes up: the program goes on the screen as usual
    {
        let mut st = h.fake.state.lock().unwrap();
        st.monitors[0].width = 2560;
        st.monitors[0].height = 1440;
    }
    h.host.select(program("win:0x1002")).await.unwrap();
    assert!(h.fake.log().iter().any(|l| l.starts_with("create_virtual")));
}

/// The guard matrix (§2.8 guard 3): a monitor that is asleep (DPMS off) with its mode still
/// listed is as dark as one at 0x0. The Host wakes the displays and waits; it creates the
/// screen once they are up, and refuses when they stay down.
#[tokio::test]
async fn dpms_off_monitors_are_woken_first_or_refused() {
    use pyrovision_host_core::host::screen_guard;
    // The pure guard
    let fake = pyrovision_host_core::platform::fake::FakePlatform::new();
    let mut mons = fake.state.lock().unwrap().monitors.clone();
    assert!(screen_guard(&mons).is_ok());
    mons[1].dpms_off = true;
    let e = screen_guard(&mons).unwrap_err();
    assert_eq!(e.code.as_str(), "conflict");
    assert!(
        e.message.contains("DP-2") && e.message.contains("DPMS"),
        "{}",
        e.message
    );
    mons[1].dpms_off = false;
    mons[0].height = 0;
    assert!(screen_guard(&mons).unwrap_err().message.contains("0x0"));
    // A virtual output asleep or at 0x0 doesn't count
    mons[0].height = 1440;
    mons.push(pyrovision_host_core::model::Monitor {
        connector: "PYRO-1".into(),
        is_virtual: true,
        dpms_off: true,
        ..Default::default()
    });
    assert!(screen_guard(&mons).is_ok());

    // Both desk monitors asleep, as on 2026-10-28, and the wake doesn't take: refused,
    // after the wake and the wait, and nothing was created or moved
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        for m in st.monitors.iter_mut() {
            m.dpms_off = true;
        }
    }
    let started = std::time::Instant::now();
    let err = h.host.select(program("win:0x1002")).await.unwrap_err();
    assert_eq!(err.code.as_str(), "conflict");
    assert!(err.message.contains("DPMS"), "{}", err.message);
    // The harness waits 300 ms instead of 3 s
    assert!(started.elapsed() >= Duration::from_millis(280));
    assert_eq!(h.fake.log(), vec!["wake"]);

    // The wake takes: woken, then created, in that order
    h.fake.state.lock().unwrap().wake_lights = true;
    h.host.select(program("win:0x1002")).await.unwrap();
    let log = h.fake.log();
    assert_eq!(
        &log[1..3],
        &[
            "wake".to_string(),
            "create_virtual 1920x1080@120".to_string()
        ],
        "{log:?}"
    );
    assert!(h
        .fake
        .state
        .lock()
        .unwrap()
        .monitors
        .iter()
        .all(|m| !m.dpms_off));

    // Monitors already awake: no wake call at all before creating
    let h = Harness::new().await;
    h.host.select(program("win:0x1002")).await.unwrap();
    assert_eq!(h.fake.log()[0], "create_virtual 1920x1080@120");
}

#[tokio::test]
async fn polling_slows_down_when_nothing_is_watching() {
    let h = Harness::new().await;
    // Nothing streams, no window, no TV: the idle rate
    assert!(!h.host.polling_is_active());
    // A TV request makes it active for a while (idle_after is 300 ms in the harness)
    let token = h.pair("tv").await;
    h.get(&token, "/v1/status").send().await.unwrap();
    assert!(h.host.polling_is_active());
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert!(!h.host.polling_is_active());
    // The desktop window
    h.host.set_ui_visible(true);
    assert!(h.host.polling_is_active());
    h.host.set_ui_visible(false);
    assert!(!h.host.polling_is_active());
    // An open link socket (a TV with the app open)
    h.host.link_socket(true);
    assert!(h.host.polling_is_active());
    h.host.link_socket(false);
    assert!(!h.host.polling_is_active());
    // A stream
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(h.host.polling_is_active());
}

/// After an update replaced its program, the Host restarts on its own only when nothing is in
/// use: no stream, nobody watching the window, no TV on the link.
#[tokio::test]
async fn the_host_restarts_after_an_update_only_when_idle() {
    let h = Harness::new().await;
    assert!(h.host.idle_for_restart());
    assert!(!h.host.ui_visible());
    h.host.set_ui_visible(true);
    assert!(!h.host.idle_for_restart());
    assert!(h.host.ui_visible());
    h.host.set_ui_visible(false);
    assert!(h.host.idle_for_restart());
    // A TV in the menus or pairing: a restart would drop its socket
    h.host.link_socket(true);
    assert!(!h.host.idle_for_restart());
    h.host.link_socket(false);
    assert!(h.host.idle_for_restart());
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(!h.host.idle_for_restart());
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(h.host.idle_for_restart());
}

#[tokio::test]
async fn a_window_nobody_can_see_does_not_count_as_watched() {
    let h = Harness::new().await;
    let mut feed = h.host.ui_watch();
    // Shown, the window manager can't tell where: watched, as before
    h.host.set_ui_visible(true);
    assert!(h.host.polling_is_active());
    assert!(feed.has_changed().unwrap() && *feed.borrow_and_update());
    // The window manager says it sits on a workspace no monitor shows (B02-02): idle rate,
    // and its page gets no events
    h.fake.state.lock().unwrap().own_window_shown = Some(false);
    h.host.refresh_sources().await;
    assert!(!h.host.ui_watched());
    assert!(!h.host.polling_is_active());
    assert!(feed.has_changed().unwrap() && !*feed.borrow_and_update());
    // Focus means someone looks at it, whatever the last snapshot said
    h.host.set_ui_focused(true);
    assert!(h.host.polling_is_active());
    h.host.set_ui_focused(false);
    assert!(!h.host.polling_is_active());
    // On screen again (its workspace shown)
    h.fake.state.lock().unwrap().own_window_shown = Some(true);
    h.host.refresh_sources().await;
    assert!(h.host.polling_is_active());
    // Closed to the tray, then opened again from it: watched until a snapshot says otherwise
    h.fake.state.lock().unwrap().own_window_shown = Some(false);
    h.host.refresh_sources().await;
    h.host.set_ui_visible(false);
    assert!(!h.host.polling_is_active());
    h.host.set_ui_visible(true);
    assert!(h.host.polling_is_active());
    // A focus or move event repeating "visible" keeps what the snapshot said
    h.host.refresh_sources().await;
    h.host.set_ui_visible(true);
    assert!(!h.host.polling_is_active());
}

#[tokio::test]
async fn the_status_tick_of_a_stream_reads_the_monitors_only() {
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    // The first tick starts the stream (its own work may list windows)
    h.host.poll_status().await;
    let lists = |h: &Harness| {
        let st = h.fake.state.lock().unwrap();
        (st.output_lists, st.window_lists)
    };
    let (outputs, windows) = lists(&h);
    h.host.poll_status().await;
    h.host.poll_status().await;
    let (outputs2, windows2) = lists(&h);
    // H01-host-rs-02: one monitor list a tick, no window list
    assert_eq!(windows2, windows);
    assert_eq!(outputs2, outputs + 2);
    assert!(h.host.current_status().unwrap().streaming);
}

#[tokio::test]
async fn the_tray_builds_from_the_last_snapshot() {
    let h = Harness::new().await;
    let lists = |h: &Harness| {
        let st = h.fake.state.lock().unwrap();
        (st.output_lists, st.window_lists)
    };
    // Nothing read yet: the tray asks once
    let before = lists(&h);
    let ui = h.host.tray_state().await.unwrap();
    assert_eq!(lists(&h), (before.0 + 1, before.1 + 1));
    // The sources tick read one: the tray uses it (H01-host-rs-01)
    h.host.refresh_sources().await;
    let after_tick = lists(&h);
    let again = h.host.tray_state().await.unwrap();
    assert_eq!(lists(&h), after_tick);
    assert_eq!(again.sources.displays.len(), ui.sources.displays.len());
    // The window's state is always read anew
    h.host.ui_state().await.unwrap();
    assert_eq!(lists(&h), (after_tick.0 + 1, after_tick.1 + 1));
    // Older than the idle sources period (1 s in the harness, plus one period): read again
    tokio::time::sleep(Duration::from_millis(1300)).await;
    h.host.tray_state().await.unwrap();
    assert_eq!(lists(&h), (after_tick.0 + 2, after_tick.1 + 2));
}

#[tokio::test]
async fn the_tray_key_ignores_the_latency() {
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let s = h.host.current_status().unwrap();
    let key = h.host.tray_status_key(&s);
    let mut later = s.clone();
    later.latency_ms = Some(pyrovision_host_core::model::Latency {
        host_avg: 9.5,
        host_max: 20.0,
    });
    assert_eq!(h.host.tray_status_key(&later), key);
    let mut ended = s.clone();
    ended.streaming = false;
    assert_ne!(h.host.tray_status_key(&ended), key);
    let mut switched = s.clone();
    switched.source = Some(display("other"));
    assert_ne!(h.host.tray_status_key(&switched), key);
}

// ------------------------------------------------- a program stream's keyboard (2026-11-14)

/// This binary's host log (installed once per process; the tests below read their own
/// window's lines from it).
fn host_log() -> std::path::PathBuf {
    let log = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("pv-switching-{}/host.log", std::process::id()));
    pyrovision_host_core::hostlog::install_file(log.clone());
    log
}

fn log_lines(log: &std::path::Path, needle: &str) -> usize {
    pyrovision_host_core::hostlog::read_existing(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains(needle))
        .count()
}

/// A window of its own (an id no other test in this binary uses), on the desk.
fn own_window(h: &Harness, id: &str) {
    h.fake.add_window(pyrovision_host_core::model::Window {
        id: id.into(),
        title: "Terminal".into(),
        app: "foot".into(),
        monitor: "DP-1".into(),
        workspace: "1".into(),
        pid: 1000,
        width: 1280,
        height: 720,
        ..Default::default()
    });
}

/// Windows before a stream: the engine has not made the device's display yet.
fn windows_without_screen(h: &Harness) {
    let mut st = h.fake.state.lock().unwrap();
    st.engine_makes_virtual = true;
    st.create_error = Some("no display before the stream".into());
}

/// The engine makes the display before it reports the stream.
fn windows_stream_starts(h: &Harness) {
    h.fake.state.lock().unwrap().create_error = None;
    h.engine.set_streaming(true);
}

/// The TV picks a program, then starts the stream, and doesn't pick again.
#[tokio::test]
async fn on_windows_a_program_picked_before_the_stream_is_shown_at_its_start() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    h.host.select(program("win:0x1002")).await.unwrap();
    assert!(
        !h.fake.log().iter().any(|l| l.starts_with("move ")),
        "{:?}",
        h.fake.log()
    );
    assert!(h.engine.state.lock().unwrap().switches.is_empty());

    windows_stream_starts(&h);
    h.host.poll_status().await;
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x1002 PYRO-1".to_string()),
        "{log:?}"
    );
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// The stream starts while the pick is being staged, and its start found nothing staged: the
/// pick shows the program itself.
#[tokio::test]
async fn on_windows_a_stream_starting_during_the_pick_shows_the_program() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    // The pick's first session read says no stream, its second one says streaming
    h.engine.state.lock().unwrap().stream_after_reads = Some(1);
    h.host.select(program("win:0x1002")).await.unwrap();
    let log = h.fake.log();
    assert!(
        log.contains(&"move win:0x1002 PYRO-1".to_string()),
        "{log:?}"
    );
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
}

/// A stream on a monitor has no display for a program: the pick fails, and what the stream
/// shows stays selected.
#[tokio::test]
async fn on_windows_a_pick_on_a_monitor_stream_still_fails() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let before = h.host.status().await.source;
    h.host.select(program("win:0x1002")).await.unwrap_err();
    assert_eq!(h.host.status().await.source, before);
}

fn on_screen(h: &Harness, id: &str) -> bool {
    h.fake.log().contains(&format!("move {id} PYRO-1"))
}

/// The stream of the device whose engine client is `uuid` starts.
fn windows_stream_of(h: &Harness, uuid: &str) {
    windows_streams(h, &[(uuid, "192.0.2.60")]);
}

/// These engine clients stream, each from its address.
fn windows_streams(h: &Harness, clients: &[(&str, &str)]) {
    h.fake.state.lock().unwrap().create_error = None;
    h.engine.set_sessions(
        clients
            .iter()
            .map(|(uuid, ip)| MockSession::new(uuid, "TV", ip, "hevc", 1080, 3.0))
            .collect(),
    );
}

/// A PC whose engine makes the screen, with a TV that has an engine client; its uuid.
async fn windows_with_tv() -> (Harness, String) {
    let h = Harness::new().await;
    windows_without_screen(&h);
    h.pair_with("tv", Some(TV_CERT)).await;
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    (h, uuid)
}

async fn picked_by_tv(h: &Harness, id: &str) {
    h.host
        .select_for_device(program(id), None, Some("tv".into()))
        .await
        .unwrap();
}

/// A monitor stream ends and a program is picked before a tick saw the end: the end the tick
/// then sees leaves the pick alone.
#[tokio::test]
async fn on_windows_a_pick_before_the_tick_saw_the_end_is_kept() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.engine.set_streaming(false);
    h.host.select(program("win:0x1002")).await.unwrap();
    h.host.poll_status().await;
    windows_stream_starts(&h);
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// The old stream ends and the next one starts between two ticks (0.33 s apart in the e21 log):
/// no start is seen, the program is shown all the same, once.
#[tokio::test]
async fn on_windows_a_gap_between_two_ticks_shows_the_picked_program() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.engine.set_streaming(false);
    h.host.select(program("win:0x1002")).await.unwrap();
    windows_stream_starts(&h);
    h.host.poll_status().await;
    h.host.poll_status().await;
    let moves = h.fake.log();
    let moves = moves.iter().filter(|l| l.starts_with("move ")).count();
    assert_eq!(moves, 1, "{:?}", h.fake.log());
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// Another device's stream never shows the program; the picking device's own stream after it
/// does.
#[tokio::test]
async fn on_windows_a_staged_program_waits_for_its_own_device() {
    let (h, uuid) = windows_with_tv().await;
    picked_by_tv(&h, "win:0x1002").await;
    windows_stream_of(&h, "someone-else");
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_ne!(h.host.status().await.source, Some(program("win:0x1002")));

    h.engine.set_sessions(vec![]);
    h.host.poll_status().await;
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// Its device joins the other one's stream: no start is seen then either.
#[tokio::test]
async fn on_windows_a_staged_program_is_shown_when_its_device_joins() {
    let (h, uuid) = windows_with_tv().await;
    picked_by_tv(&h, "win:0x1002").await;
    windows_stream_of(&h, "someone-else");
    h.host.poll_status().await;
    let tv = |uuid: &str, ip: &str| MockSession::new(uuid, "TV", ip, "hevc", 1080, 3.0);
    h.engine.set_sessions(vec![
        tv("someone-else", "192.0.2.60"),
        tv(&uuid, "192.0.2.61"),
    ]);
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// Another client behind the TV's address (a Moonlight client on the same NAT) streams first:
/// the TV's engine client is known, so the address says nothing.
#[tokio::test]
async fn on_windows_a_staged_program_ignores_another_client_at_its_address() {
    let (h, uuid) = windows_with_tv().await;
    picked_by_tv(&h, "win:0x1002").await;
    windows_streams(&h, &[("someone-else", "127.0.0.1")]);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());

    windows_streams(&h, &[("someone-else", "127.0.0.1"), (&uuid, "127.0.0.1")]);
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// A TV without a known engine client can't be told from another device when a stream starts:
/// its pick is refused with `no_session`, so its app picks again in its own stream.
#[tokio::test]
async fn on_windows_a_tv_without_an_engine_client_picks_in_its_stream() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    let token = h.pair_tv("tv").await;
    let pick = || {
        let body = json!({"kind": "program", "id": "win:0x1002"});
        h.post(&token, "/v1/sources/select", body)
    };
    let r = pick().send().await.unwrap();
    assert_eq!(r.status(), 409);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"], "no_session", "{v}");
    windows_streams(&h, &[("stranger", "192.0.2.63")]);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());

    h.engine.set_sessions(vec![]);
    h.host.poll_status().await;
    windows_streams(&h, &[("tvs-client", "127.0.0.1")]);
    h.host.poll_status().await;
    assert_eq!(pick().send().await.unwrap().status(), 200);
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// The same with the engine's display kept by an app: nothing moves there either.
#[tokio::test]
async fn on_windows_a_kept_display_takes_no_pick_without_an_engine_client() {
    let (h, _) = windows_kept_display(60_000).await;
    let r = h
        .host
        .select_for_device(program("win:0x1002"), None, Some("unknown".into()))
        .await;
    assert_eq!(r.unwrap_err().code, Code::NoSession);
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// Another device's stream starts while the pick is being staged: the pick waits for its own.
#[tokio::test]
async fn on_windows_another_stream_starting_during_the_pick_doesnt_get_it() {
    let (h, uuid) = windows_with_tv().await;
    windows_streams(&h, &[("someone-else", "192.0.2.60")]);
    {
        let mut s = h.engine.state.lock().unwrap();
        s.streaming = false;
        s.stream_after_reads = Some(1);
    }
    picked_by_tv(&h, "win:0x1002").await;
    assert!(h.engine.state.lock().unwrap().streaming);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_ne!(h.host.status().await.source, Some(program("win:0x1002")));

    windows_streams(&h, &[(&uuid, "192.0.2.61")]);
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// The TV picks another program and its stream starts meanwhile, before the display is listed:
/// the last pick waits for the display, and the one before it doesn't come up in its place.
#[tokio::test]
async fn on_windows_a_second_pick_as_the_stream_starts_replaces_the_first() {
    let (h, uuid) = windows_with_tv().await;
    picked_by_tv(&h, "win:0x1002").await;
    h.engine.set_sessions(vec![MockSession::new(
        &uuid,
        "TV",
        "192.0.2.60",
        "hevc",
        1080,
        3.0,
    )]);
    {
        let mut s = h.engine.state.lock().unwrap();
        s.streaming = false;
        s.stream_after_reads = Some(1);
    }
    h.host
        .select_for_device(program("win:0x1001"), None, Some("tv".into()))
        .await
        .unwrap();
    h.fake.state.lock().unwrap().create_error = None;
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x1001"), "{:?}", h.fake.log());
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// What another device picks on its own stream leaves the TV's waiting program alone.
#[tokio::test]
async fn on_windows_another_devices_pick_keeps_the_staged_program() {
    let display = SourceRef {
        kind: SourceKind::Display,
        id: LG_ID.into(),
    };
    let screen = SourceRef {
        kind: SourceKind::Screen,
        id: "screen".into(),
    };
    for other in [display, screen, program("win:0x1001")] {
        let (h, uuid) = windows_with_tv().await;
        picked_by_tv(&h, "win:0x1002").await;
        windows_streams(&h, &[("someone-else", "192.0.2.60")]);
        h.host.poll_status().await;
        let r = h
            .host
            .select_for_device(other.clone(), None, Some("phone".into()))
            .await;
        assert_eq!(r.is_ok(), other.kind != SourceKind::Screen, "{r:?}");
        h.engine.set_sessions(vec![]);
        h.host.poll_status().await;
        windows_streams(&h, &[(&uuid, "192.0.2.61")]);
        h.host.poll_status().await;
        assert!(on_screen(&h, "win:0x1002"), "{other:?}: {:?}", h.fake.log());
    }
}

/// The TV's own pick in its stream, or one at the PC, does replace it.
#[tokio::test]
async fn on_windows_a_later_pick_replaces_the_staged_program() {
    for by in [Some("tv".to_string()), None] {
        let (h, uuid) = windows_with_tv().await;
        picked_by_tv(&h, "win:0x1002").await;
        windows_streams(&h, &[("someone-else", "192.0.2.60")]);
        h.host.poll_status().await;
        h.host
            .select_for_device(program("win:0x1001"), None, by.clone())
            .await
            .unwrap();
        windows_streams(&h, &[(&uuid, "192.0.2.61")]);
        h.host.poll_status().await;
        assert!(!on_screen(&h, "win:0x1002"), "{by:?}: {:?}", h.fake.log());
    }
}

/// A TV's stream showed win:0x1001 and ended; a running app keeps the engine's display.
async fn windows_kept_display(ttl_ms: u64) -> (Harness, String) {
    let h = Harness::with(|o| o.stage_ttl = Duration::from_millis(ttl_ms)).await;
    windows_without_screen(&h);
    h.pair_with("tv", Some(TV_CERT)).await;
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    picked_by_tv(&h, "win:0x1001").await;
    h.engine.set_sessions(vec![]);
    h.engine.state.lock().unwrap().app_without_stream = Some("Some Game".into());
    h.host.poll_status().await;
    (h, uuid)
}

/// The stream before it is shown again when its device reconnects, and another device's waiting
/// program still waits.
#[tokio::test]
async fn on_windows_a_reconnect_keeps_another_devices_staged_program() {
    let (h, uuid) = windows_kept_display(60_000).await;
    h.pair_with("tv2", Some(&TV_CERT.replace("VFYg", "VFYh")))
        .await;
    let tv2 = h
        .engine
        .state
        .lock()
        .unwrap()
        .clients
        .last()
        .unwrap()
        .uuid
        .clone();
    assert_ne!(tv2, uuid);
    h.host
        .select_for_device(program("win:0x1002"), None, Some("tv2".into()))
        .await
        .unwrap();
    windows_streams(&h, &[(&uuid, "192.0.2.60")]);
    h.host.poll_status().await;
    assert_eq!(h.host.status().await.source, Some(program("win:0x1001")));
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());

    windows_streams(&h, &[(&uuid, "192.0.2.60"), (&tv2, "192.0.2.61")]);
    h.host.poll_status().await;
    assert_eq!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// The display is there without a stream (an app keeps it): the program goes to it only with
/// its stream, so one whose stream never comes isn't left where nobody sees it.
#[tokio::test]
async fn on_windows_a_program_whose_stream_never_comes_stays_off_the_kept_display() {
    let (h, uuid) = windows_kept_display(100).await;
    picked_by_tv(&h, "win:0x1002").await;
    let picked = h.fake.log();
    tokio::time::sleep(Duration::from_millis(150)).await;
    h.host.poll_status().await;
    assert_eq!(h.fake.log(), picked, "the expiry touches no window");
    let left_there = |h: &Harness| {
        let ws = h.fake.state.lock().unwrap().windows.clone();
        ws.iter()
            .any(|w| w.id == "win:0x1002" && w.monitor == "PYRO-1")
    };
    assert!(!left_there(&h), "{:?}", h.fake.log());

    // In time, it is shown
    picked_by_tv(&h, "win:0x1002").await;
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    assert!(left_there(&h), "{:?}", h.fake.log());
}

/// Only the gap between two ticks separates the device's stream from another one's.
#[tokio::test]
async fn on_windows_a_gap_before_another_devices_stream_shows_nothing() {
    let (h, uuid) = windows_with_tv().await;
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    h.engine.set_sessions(vec![]);
    picked_by_tv(&h, "win:0x1002").await;
    windows_stream_of(&h, "someone-else");
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_ne!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// The stream a program was picked for never came: a much later one doesn't show it.
#[tokio::test]
async fn on_windows_a_staged_program_expires() {
    let h = Harness::with(|o| o.stage_ttl = Duration::from_millis(100)).await;
    windows_without_screen(&h);
    h.host.select(program("win:0x1002")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    windows_stream_starts(&h);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
    assert_ne!(h.host.status().await.source, Some(program("win:0x1002")));
}

/// Picking the TV's screen or a monitor instead drops the staged program, though the pick
/// itself is refused without a stream.
#[tokio::test]
async fn on_windows_another_pick_drops_the_staged_program() {
    for (kind, id) in [(SourceKind::Screen, "screen"), (SourceKind::Display, LG_ID)] {
        let h = Harness::new().await;
        windows_without_screen(&h);
        h.host.select(program("win:0x1002")).await.unwrap();
        let other = SourceRef {
            kind,
            id: id.into(),
        };
        h.host.select(other).await.unwrap_err();
        windows_stream_starts(&h);
        h.host.poll_status().await;
        assert!(!on_screen(&h, "win:0x1002"), "{id}: {:?}", h.fake.log());
    }
}

/// The same through the Host's link API, as a TV asks.
#[tokio::test]
async fn on_windows_a_screen_pick_over_the_link_drops_the_staged_program() {
    let h = Harness::new().await;
    windows_without_screen(&h);
    let p = h.pair_with("tv", Some(TV_CERT)).await;
    let token = p["token"].as_str().unwrap().to_string();
    for (body, status) in [
        (json!({"kind": "program", "id": "win:0x1002"}), 200),
        (json!({"kind": "screen"}), 400),
    ] {
        let r = h.post(&token, "/v1/sources/select", body);
        assert_eq!(r.send().await.unwrap().status(), status);
    }
    windows_stream_starts(&h);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// A staged program that can't be shown is given up, not tried again at every tick or at the
/// next stream.
#[tokio::test]
async fn on_windows_a_staged_program_that_fails_is_given_up() {
    let h = Harness::with(|o| o.stage_display_wait = Duration::from_millis(100)).await;
    windows_without_screen(&h);
    h.host.select(program("win:0x1002")).await.unwrap();
    // A stream on a monitor: no display for the program
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    h.host.poll_status().await;
    h.fake.state.lock().unwrap().create_error = None;
    h.host.poll_status().await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    windows_stream_starts(&h);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// The TV's stream runs and the engine's display isn't listed yet.
async fn windows_waits_for_the_display() -> (Harness, String) {
    let (h, uuid) = windows_with_tv().await;
    picked_by_tv(&h, "win:0x1002").await;
    windows_streams(&h, &[(&uuid, "192.0.2.60")]);
    h.fake.state.lock().unwrap().create_error = Some("not listed yet".into());
    let before = h.fake.log().len();
    for _ in 0..3 {
        h.host.poll_status().await;
    }
    let tried = h.fake.log()[before..].to_vec();
    assert!(
        !tried.iter().any(|l| l.starts_with("create_virtual")),
        "only looked for: {tried:?}"
    );
    (h, uuid)
}

/// A device whose stream has just started picks before the display is listed: it is asked to
/// pick again (`no_session`, which the TV app retries) until `stage_display_wait` is over.
#[tokio::test]
async fn on_windows_an_early_pick_in_its_own_stream_is_asked_again() {
    let h = Harness::with(|o| o.stage_display_wait = Duration::from_millis(300)).await;
    windows_without_screen(&h);
    let token = h.pair_tv("tv").await;
    h.host.poll_status().await;
    let pick = || async {
        let body = json!({"kind": "program", "id": "win:0x1002"});
        let r = h.post(&token, "/v1/sources/select", body).send().await;
        let r = r.unwrap();
        let status = r.status().as_u16();
        (status, r.json::<Value>().await.unwrap())
    };
    windows_streams(&h, &[("tvs-client", "127.0.0.1")]);
    h.fake.state.lock().unwrap().create_error = Some("not listed yet".into());
    // Before the Host's first look at the stream, and after it
    for _ in 0..2 {
        let (status, v) = pick().await;
        assert_eq!((status, &v["error"]), (409, &json!("no_session")), "{v}");
        h.host.poll_status().await;
    }

    // No display by then (a stream on a monitor): the error at once, as before
    tokio::time::sleep(Duration::from_millis(350)).await;
    let (status, v) = pick().await;
    assert_eq!((status, &v["error"]), (404, &json!("not_found")), "{v}");

    h.fake.state.lock().unwrap().create_error = None;
    assert_eq!(pick().await.0, 200);
    assert!(on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// Only for the picking device's own new stream: not for another device, the PC, or a stream
/// that ran before the Host did.
#[tokio::test]
async fn on_windows_an_early_pick_for_another_stream_fails_at_once() {
    let code = |h: &Harness, by: Option<&str>| {
        let (host, by) = (h.host.clone(), by.map(String::from));
        async move {
            host.select_for_device(program("win:0x1002"), None, by)
                .await
                .unwrap_err()
                .code
        }
    };
    let (h, uuid) = windows_with_tv().await;
    h.pair_with("tv2", Some(&TV_CERT.replace("VFYg", "VFYh")))
        .await;
    h.host.poll_status().await;
    windows_stream_of(&h, &uuid);
    h.fake.state.lock().unwrap().create_error = Some("not listed yet".into());
    h.host.poll_status().await;
    assert_eq!(code(&h, Some("tv")).await, Code::NoSession);
    assert_eq!(code(&h, Some("tv2")).await, Code::NotFound);
    assert_eq!(code(&h, Some("unknown")).await, Code::NotFound);
    assert_eq!(code(&h, None).await, Code::NotFound);

    let (h, uuid) = windows_with_tv().await;
    windows_stream_of(&h, &uuid);
    h.fake.state.lock().unwrap().create_error = Some("no display".into());
    assert_eq!(code(&h, Some("tv")).await, Code::NotFound);
    h.host.poll_status().await;
    assert_eq!(code(&h, Some("tv")).await, Code::NotFound);
}

/// Windows lists the display some ticks after the stream starts: the program still comes up.
#[tokio::test]
async fn on_windows_a_display_listed_late_still_gets_the_program() {
    let log = host_log();
    let (h, uuid) = windows_with_tv().await;
    own_window(&h, "win:0x7a21");
    picked_by_tv(&h, "win:0x7a21").await;
    windows_stream_of(&h, &uuid);
    h.fake.state.lock().unwrap().create_error = Some("not listed yet".into());
    for _ in 0..3 {
        h.host.poll_status().await;
    }
    assert_eq!(
        log_lines(&log, "win:0x7a21 waits for the engine's display"),
        1
    );
    h.fake.state.lock().unwrap().create_error = None;
    h.host.poll_status().await;
    assert!(on_screen(&h, "win:0x7a21"), "{:?}", h.fake.log());
}

/// What is picked while the program waits for the display counts, from any device and also when
/// it fails; so does the stream's end.
#[tokio::test]
async fn on_windows_a_pick_or_the_streams_end_stops_the_wait_for_the_display() {
    let display = SourceRef {
        kind: SourceKind::Display,
        id: LG_ID.into(),
    };
    let screen = SourceRef {
        kind: SourceKind::Screen,
        id: "screen".into(),
    };
    for by in ["tv", "tv2"] {
        for source in [display.clone(), screen.clone(), program("win:0x1001")] {
            let (h, _) = windows_waits_for_the_display().await;
            let _ = h
                .host
                .select_for_device(source.clone(), None, Some(by.into()))
                .await;
            h.fake.state.lock().unwrap().create_error = None;
            h.host.poll_status().await;
            assert!(
                !on_screen(&h, "win:0x1002"),
                "{by} {source:?}: {:?}",
                h.fake.log()
            );
        }
    }

    let (h, uuid) = windows_waits_for_the_display().await;
    h.engine.set_sessions(vec![]);
    h.host.poll_status().await;
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());

    // Its stream ends and another device's goes on
    let (h, uuid) = windows_waits_for_the_display().await;
    windows_stream_of(&h, "someone-else");
    h.host.poll_status().await;
    windows_stream_of(&h, &uuid);
    h.host.poll_status().await;
    assert!(!on_screen(&h, "win:0x1002"), "{:?}", h.fake.log());
}

/// The TV picks the staged program again as its stream starts: the pick and the stream
/// start's re-select both run, and the program is focused once in all.
#[tokio::test]
async fn a_pick_racing_the_stream_start_focuses_once() {
    let log = host_log();
    let h = Harness::new().await;
    own_window(&h, "win:0x7a11");
    h.host.select(program("win:0x7a11")).await.unwrap();
    let start = h.fake.log().len();
    // Every session read waits, so the stream start reads the staged pick before the second
    // pick (two reads) records it as streaming
    h.engine.state.lock().unwrap().session_answer_delay = Some(Duration::from_millis(200));
    let (picked, ()) = tokio::join!(h.host.select(program("win:0x7a11")), async {
        h.engine.set_streaming(true);
        h.host.poll_status().await;
    });
    picked.unwrap();
    h.engine.state.lock().unwrap().session_answer_delay = None;
    // Both ran: the second pick and the stream start's re-select of the staged program
    assert_eq!(
        log_lines(
            &log,
            "program win:0x7a11 on the screen (streaming: switching)"
        ),
        2
    );
    let calls: Vec<String> = h.fake.log()[start..]
        .iter()
        .filter(|l| l.starts_with("focus-window") || l.starts_with("warp"))
        .cloned()
        .collect();
    assert_eq!(calls, vec!["focus-window win:0x7a11", "warp PYRO-1"]);
}

/// The focus and the warp failing are logged; the pick and the stream go on.
#[tokio::test]
async fn a_focus_that_fails_does_not_stop_the_pick() {
    let log = host_log();
    let h = Harness::new().await;
    own_window(&h, "win:0x7e11");
    {
        let mut st = h.fake.state.lock().unwrap();
        st.focus_window_error = Some("focus refused 7e11".into());
        st.warp_error = Some("warp refused 7e11".into());
    }
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let mut rx = h.host.subscribe();
    h.host.select(program("win:0x7e11")).await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    let ev = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        ev,
        Event::SourceChanged {
            source: program("win:0x7e11"),
            live: true
        }
    );
    assert_eq!(
        log_lines(&log, "couldn't focus win:0x7e11: focus refused 7e11"),
        1
    );
    assert_eq!(
        log_lines(&log, "couldn't move the pointer: warp refused 7e11"),
        1
    );
}

/// Live 2026-11-16: a program from a workspace no monitor showed went home after its stream,
/// and DP-1 switched to that workspace with the focus, because the program kept the keyboard
/// focus and the screen's removal focused it again (Omarchy's `monitor.removed` handler, as
/// the fake's `refocus_on_remove`). It goes home silently: DP-1 keeps its workspace and the
/// focus goes back to DP-2, where the user had it.
#[tokio::test]
async fn a_program_goes_home_without_switching_a_desk_monitor() {
    let h = Harness::new().await;
    h.fake.add_window(pyrovision_host_core::model::Window {
        id: "win:0x9a11".into(),
        title: "mpv".into(),
        app: "mpv".into(),
        monitor: "DP-1".into(),
        workspace: "9".into(),
        pid: 1001,
        width: 1280,
        height: 720,
        ..Default::default()
    });
    {
        let mut st = h.fake.state.lock().unwrap();
        st.refocus_on_remove = true;
        for m in st.monitors.iter_mut() {
            m.focused = m.connector == "DP-2";
        }
    }
    h.host.select(program("win:0x9a11")).await.unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(
        h.fake.state.lock().unwrap().focused_window.as_deref(),
        Some("win:0x9a11")
    );
    let start = h.fake.log().len();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.display_release("").await.unwrap();
    let log = h.fake.log()[start..].to_vec();
    let at = |l: &str| log.iter().position(|x| x == l);
    assert!(at("restore win:0x9a11 DP-1").is_some(), "{log:?}");
    // The focus left the program for the desk before the screen went, so nothing showed
    // its workspace
    assert!(at("focus DP-2") < at("remove_virtual"), "{log:?}");
    assert!(
        !log.iter()
            .any(|l| l == "show 9" || l.starts_with("focus-window")),
        "{log:?}"
    );
    let st = h.fake.state.lock().unwrap();
    let shown: Vec<(&str, &str, bool)> = st
        .monitors
        .iter()
        .map(|m| (m.connector.as_str(), m.active_workspace.as_str(), m.focused))
        .collect();
    assert_eq!(shown, vec![("DP-1", "1", false), ("DP-2", "2", true)]);
}

/// Hyprland drops an empty workspace no monitor shows: the program's home workspace 9 was gone
/// during the stream, and moving the program back made it again on the program's monitor, the
/// screen. It goes to its own monitor, hidden, before the screen goes.
#[tokio::test]
async fn a_program_whose_home_workspace_went_away_goes_back_to_its_monitor() {
    let h = Harness::new().await;
    h.fake.add_window(pyrovision_host_core::model::Window {
        id: "win:0x9a12".into(),
        title: "mpv".into(),
        app: "mpv".into(),
        monitor: "DP-1".into(),
        workspace: "9".into(),
        pid: 1001,
        width: 1280,
        height: 720,
        ..Default::default()
    });
    {
        let mut st = h.fake.state.lock().unwrap();
        st.refocus_on_remove = true;
        st.gone_workspaces.push("9".into());
        for m in st.monitors.iter_mut() {
            m.focused = m.connector == "DP-2";
        }
    }
    h.host.select(program("win:0x9a12")).await.unwrap();
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let start = h.fake.log().len();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.display_release("").await.unwrap();
    let log = h.fake.log()[start..].to_vec();
    let at = |l: &str| log.iter().position(|x| x == l);
    assert!(at("move_workspace 9 DP-1").is_some(), "{log:?}");
    assert!(
        at("restore win:0x9a12 DP-1") < at("move_workspace 9 DP-1"),
        "{log:?}"
    );
    assert!(
        at("move_workspace 9 DP-1") < at("remove_virtual"),
        "{log:?}"
    );
    assert!(!log.iter().any(|l| l == "show 9"), "{log:?}");
    let st = h.fake.state.lock().unwrap();
    let w = st.windows.iter().find(|w| w.id == "win:0x9a12").unwrap();
    assert_eq!((w.monitor.as_str(), w.workspace.as_str()), ("DP-1", "9"));
    let shown: Vec<(&str, &str, bool)> = st
        .monitors
        .iter()
        .map(|m| (m.connector.as_str(), m.active_workspace.as_str(), m.focused))
        .collect();
    assert_eq!(shown, vec![("DP-1", "1", false), ("DP-2", "2", true)]);
}
