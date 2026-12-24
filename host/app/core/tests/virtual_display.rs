//! The device's own screen on the fake platform
//! and the mock engine: the engine's `display prepare|release`, the order everything is
//! made and put back in, crash recovery from the state file, several devices, the
//! watchdog, `virtualDisplay=0`, link v1.10 and the Windows engine configuration.

mod common;

use common::*;
use pyrovision_host_core::health::CheckState;
use pyrovision_host_core::model::{Event, Monitor, SourceKind, SourceRef};
use pyrovision_host_core::platform::RunningProgram;
use pyrovision_host_core::store::{DeviceScreen, ScreenPolicy, StreamScreen};
use pyrovision_host_core::vdisplay::{self, MovedWorkspace, PrepareRequest, StandIn, VdState};
use serde_json::{json, Value};
use std::time::Duration;

fn prepare(w: u32, h: u32, hz: u32) -> PrepareRequest {
    PrepareRequest {
        width: w,
        height: h,
        refresh_mhz: u64::from(hz) * 1000,
        client_uuid: String::new(),
        client_name: "Laptop".into(),
        ..Default::default()
    }
}

fn state_file(h: &Harness) -> Option<VdState> {
    vdisplay::load(&h.state_dir)
}

fn monitor(h: &Harness, connector: &str) -> Option<Monitor> {
    h.fake
        .state
        .lock()
        .unwrap()
        .monitors
        .iter()
        .find(|m| m.connector == connector)
        .cloned()
}

/// The stream starts, as the engine reports it, and the Host sees it.
async fn stream_on(h: &Harness) {
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().display = "PYRO-1".into();
    h.host.poll_status().await;
}

/// The Windows ARM laptop at 2496x1664@120: the engine asks, the Host makes the screen with
/// the workspace on it, the stream runs on it, and at the end everything goes back in order.
#[tokio::test]
async fn prepare_stream_end_restores_in_order() {
    let h = Harness::new().await;
    let out = h
        .host
        .display_prepare(prepare(2496, 1664, 120))
        .await
        .unwrap();
    assert_eq!(out, "PYRO-1");
    // 2 x 120 = 240 Hz (owner decision 4's default), far right of the desk; scale 1.5
    // would make 1109.33 px, so the nearest whole one, 1.6 (1560x1040)
    let mode = h.fake.state.lock().unwrap().screen_mode.unwrap();
    assert_eq!((mode.width, mode.height, mode.refresh), (2496, 1664, 240));
    assert_eq!(mode.scale, 1.6);
    assert_eq!(mode.position, Some((5120 + vdisplay::ISOLATION_GAP, 0)));
    // Created, then the focused monitor's workspace moved onto it, focus and pointer there
    assert_eq!(
        h.fake.log(),
        vec![
            "create_virtual 2496x1664@240",
            "move_workspace 1 PYRO-1",
            "show 1",
            "focus PYRO-1",
            "warp PYRO-1",
        ]
    );
    // DP-1 shows another workspace; nothing physical was modeset
    let dp1 = monitor(&h, "DP-1").unwrap();
    assert_ne!(dp1.active_workspace, "1");
    assert_eq!((dp1.width, dp1.height), (2560, 1440));
    assert_eq!(monitor(&h, "PYRO-1").unwrap().active_workspace, "1");
    // Steam (workspace 1 on DP-1) went with it
    let steam = h.fake.state.lock().unwrap().windows[0].clone();
    assert_eq!(steam.monitor, "PYRO-1");
    // The state file says what to put back
    let st = state_file(&h).unwrap();
    assert_eq!(st.outputs, vec!["PYRO-1"]);
    assert!(st.desktop);
    assert_eq!(
        st.workspace,
        Some(MovedWorkspace {
            id: "1".into(),
            home: "DP-1".into(),
            home_id: LG_ID.into(),
            on_screen: true,
            // The empty workspace DP-1 shows since
            stand_in: Some(StandIn {
                id: dp1.active_workspace.clone(),
                name: dp1.active_workspace.clone(),
            }),
        })
    );

    // The stream runs on it: the screen is the source and `screen` says so (v1.10)
    stream_on(&h).await;
    let s = h.host.status().await;
    assert_eq!(
        s.source,
        Some(SourceRef {
            kind: SourceKind::Screen,
            id: "screen".into()
        })
    );
    let scr = s.screen.unwrap();
    assert!(scr.active);
    assert_eq!(scr.policy, "match");
    assert_eq!(
        (scr.mode.unwrap().width, scr.mode.unwrap().refresh),
        (2496, 240)
    );
    let src = h.host.sources().await.unwrap();
    assert!(src.screen.active);
    assert!(src.displays.iter().all(|d| !d.active));
    // The screen isn't listed as a display
    assert_eq!(src.displays.len(), 2);

    // A program on the screen while it shows the desktop
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1003".into(),
        })
        .await
        .unwrap();
    assert!(state_file(&h).unwrap().windows.contains_key("win:0x1003"));
    assert_eq!(
        h.fake
            .log()
            .iter()
            .filter(|l| l.starts_with("create_virtual"))
            .count(),
        1
    );

    // The stream ends: the screen waits for the engine's release (a fast reconnect finds
    // it), then programs home, the workspace home, the screen removed, the file gone
    let before = h.fake.log().len();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_some());
    // Idle control waits for the release too (a drop's 15 s hold, patch 0123)
    assert!(h.fake.log()[before..].is_empty(), "{:?}", h.fake.log());
    h.host.display_release("").await.unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log.first().map(String::as_str),
        Some("allow_idle"),
        "{log:?}"
    );
    let at = |p: &str| {
        log.iter()
            .position(|l| l.starts_with(p))
            .unwrap_or_else(|| panic!("{p} missing in {log:?}"))
    };
    assert!(
        at("restore win:0x1003") < at("move_workspace 1 DP-1"),
        "{log:?}"
    );
    assert!(
        at("move_workspace 1 DP-1") < at("remove_virtual"),
        "{log:?}"
    );
    assert!(monitor(&h, "PYRO-1").is_none());
    assert_eq!(monitor(&h, "DP-1").unwrap().active_workspace, "1");
    assert!(state_file(&h).is_none());
    // A second release finds nothing to do
    h.host.display_release("").await.unwrap();
    assert_eq!(
        h.fake
            .log()
            .iter()
            .filter(|l| *l == "remove_virtual")
            .count(),
        1
    );
}

/// The engine's release (a launch that aborted before any stream) puts it all back.
#[tokio::test]
async fn release_without_a_stream() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(
        h.fake.state.lock().unwrap().screen_mode.unwrap().refresh,
        120
    );
    h.host.display_release("u").await.unwrap();
    let log = h.fake.log();
    // The focus was on the screen: workspace shown, focus and pointer home, then the screen goes
    assert_eq!(
        &log[log.len() - 5..],
        &[
            "move_workspace 1 DP-1",
            "show 1",
            "focus DP-1",
            "warp DP-1",
            "remove_virtual"
        ]
    );
    assert!(state_file(&h).is_none());
}

/// A prepare whose stream never comes, and no release: put back after the grace.
#[tokio::test]
async fn a_screen_without_a_stream_is_put_back_after_the_grace() {
    let h = Harness::new().await;
    h.host.poll_status().await; // the first tick at start
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_some(), "kept within the grace");
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_none());
    assert!(state_file(&h).is_none());
}

/// Several devices (decision 2): the first sizes the screen; a second prepare while it
/// streams changes nothing.
#[tokio::test]
async fn a_second_device_does_not_recreate() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    let before = h.fake.log();
    let out = h
        .host
        .display_prepare(prepare(2560, 1440, 120))
        .await
        .unwrap();
    assert_eq!(out, "PYRO-1");
    assert_eq!(h.fake.log(), before, "nothing created, resized or moved");
    assert_eq!(monitor(&h, "PYRO-1").unwrap().width, 1920);
}

/// A new launch while the screen waits (the device came back): resized, not recreated.
#[tokio::test]
async fn a_new_launch_resizes_the_waiting_screen() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    h.host
        .display_prepare(prepare(3840, 2160, 120))
        .await
        .unwrap();
    let log = h.fake.log();
    assert_eq!(
        log.iter()
            .filter(|l| l.starts_with("create_virtual"))
            .count(),
        1
    );
    assert!(
        log.contains(&"set_virtual_mode 3840x2160@240".to_string()),
        "{log:?}"
    );
    let mode = h.fake.state.lock().unwrap().screen_mode.unwrap();
    assert_eq!(mode.scale, 2.0);
    // Its isolated position is kept
    assert_eq!(mode.position, Some((5120 + vdisplay::ISOLATION_GAP, 0)));
    // The workspace moved once
    assert_eq!(
        log.iter()
            .filter(|l| l.starts_with("move_workspace"))
            .count(),
        1
    );
}

/// The guards (§2.8) hold for the engine's request too: monitors asleep and not waking
/// means no screen, and the engine streams the physical monitor.
#[tokio::test]
async fn prepare_refuses_while_the_monitors_sleep() {
    let h = Harness::new().await;
    for m in h.fake.state.lock().unwrap().monitors.iter_mut() {
        m.dpms_off = true;
    }
    let e = h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap_err();
    assert!(e.message.contains("DPMS"), "{}", e.message);
    assert_eq!(h.fake.log(), vec!["wake"]);
    assert!(state_file(&h).is_none());
    // They wake: woken first, then created
    h.fake.state.lock().unwrap().wake_lights = true;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(
        &h.fake.log()[1..3],
        &["wake", "create_virtual 1920x1080@120"]
    );
}

/// A failure half-way undoes what was done: the workspace can't move, so the screen goes.
#[tokio::test]
async fn a_failed_workspace_move_removes_the_screen() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().move_workspace_error = Some("no such dispatcher".into());
    assert!(h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .is_err());
    assert!(monitor(&h, "PYRO-1").is_none());
    assert!(state_file(&h).is_none());
    // And a screen that can't be made leaves no state behind
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().create_error = Some("headless backend missing".into());
    assert!(h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .is_err());
    assert!(state_file(&h).is_none());
}

/// The choice: a device's row wins over the PC setting; "fixed" uses its own size and rate;
/// "A PC monitor" names that monitor and makes nothing.
#[tokio::test]
async fn policies_and_device_overrides() {
    let h = Harness::new().await;
    let p = h.pair_with("tv", Some(TV_CERT)).await;
    assert_eq!(p["status"], "approved");
    let uuid = h.engine.state.lock().unwrap().clients[0].uuid.clone();
    let req = |w, hgt, hz| PrepareRequest {
        client_uuid: uuid.clone(),
        ..prepare(w, hgt, hz)
    };

    // A PC monitor for this device: the GIGABYTE as it is
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Monitor,
                monitor: Some(GIGA_ID.into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        h.host.display_prepare(req(1920, 1080, 60)).await.unwrap(),
        "DP-2"
    );
    assert!(h.fake.log().is_empty(), "{:?}", h.fake.log());

    // Fixed for this device: its own size and rate, whatever the launch says
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Fixed,
                monitor: None,
                width: 1280,
                height: 720,
                fps: 30,
            }),
        )
        .await
        .unwrap();
    h.host.display_prepare(req(3840, 2160, 120)).await.unwrap();
    assert_eq!(h.fake.log()[0], "create_virtual 1280x720@60");
    h.host.display_release("").await.unwrap();

    // Bad fixed sizes are refused
    assert!(h
        .host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Fixed,
                monitor: None,
                width: 1234,
                height: 5,
                fps: 60
            })
        )
        .await
        .is_err());

    // Follow the PC setting again; the PC says 120 Hz at most (the decision-4 fallback)
    h.host.set_device_screen("tv", None).await.unwrap();
    let mut s = StreamScreen {
        refresh_cap: 120,
        ..Default::default()
    };
    h.host.set_stream_screen(s.clone()).await.unwrap();
    h.host.display_prepare(req(2496, 1664, 120)).await.unwrap();
    assert!(h
        .fake
        .log()
        .contains(&"create_virtual 2496x1664@120".to_string()));
    h.host.display_release("").await.unwrap();
    s.refresh_cap = 144;
    assert!(h.host.set_stream_screen(s).await.is_err());

    // Another client (no device row) follows the PC setting
    h.host
        .set_stream_screen(StreamScreen {
            policy: ScreenPolicy::Monitor,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        h.host
            .display_prepare(prepare(1920, 1080, 60))
            .await
            .unwrap(),
        "DP-2"
    ); // the leftmost: Monitor 1
}

/// `virtualDisplay=0` (the TV's "Show a PC monitor"): the engine never asks, the stream
/// runs on a monitor and nothing is made. Picking "This TV's screen" later makes it then,
/// at that device's stream mode, and a monitor pick sends the workspace home.
#[tokio::test]
async fn virtual_display_0_then_the_screen_on_demand() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(h.fake.log().iter().all(|l| !l.starts_with("create")));
    let st: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["screen"]["active"], false);
    assert_eq!(st["screen"]["mode"], Value::Null);
    assert_eq!(st["source"], json!({"kind": "display", "id": LG_ID}));

    let mut rx = h.host.subscribe();
    let r = h
        .post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["source"]["kind"], "screen");
    // The mock session is 1920x1080 at 60 fps
    assert!(h
        .fake
        .log()
        .contains(&"create_virtual 1920x1080@120".to_string()));
    assert!(h
        .fake
        .log()
        .contains(&"move_workspace 1 PYRO-1".to_string()));
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["PYRO-1"]);
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let Event::SourceChanged { source, live } = ev {
            assert_eq!(source.kind, SourceKind::Screen);
            assert!(live);
            break;
        }
    }
    let st: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["source"], json!({"kind": "screen", "id": "screen"}));
    assert_eq!(st["screen"]["active"], true);
    assert_eq!(
        st["screen"]["mode"],
        json!({"width": 1920, "height": 1080, "refresh": 120})
    );
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(src["screen"]["active"], true);

    // "Monitor 2": its windows go home first; the screen stays until the stream ends
    h.host
        .select(SourceRef {
            kind: SourceKind::Display,
            id: GIGA_ID.into(),
        })
        .await
        .unwrap();
    assert!(h.fake.log().contains(&"move_workspace 1 DP-1".to_string()));
    assert!(monitor(&h, "PYRO-1").is_some());
    // `screen.active` follows what the engine captures, as the status poll reads it
    h.host.poll_status().await;
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(src["screen"]["active"], false);
    // And back: the workspace returns, the engine goes back to the screen
    h.post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        h.fake
            .log()
            .iter()
            .filter(|l| *l == "move_workspace 1 PYRO-1")
            .count(),
        2
    );
    assert_eq!(
        h.fake
            .log()
            .iter()
            .filter(|l| l.starts_with("create_virtual"))
            .count(),
        1
    );
}

#[tokio::test]
async fn selecting_the_screen_needs_a_stream() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    // Other kinds still need an id
    let r = h
        .post(&token, "/v1/sources/select", json!({"kind": "display"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert!(h.fake.log().is_empty());
}

/// Guard 4: a monitor that loses its picture after the screen appears: the engine is
/// switched to a lit monitor, the workspace goes home and the screen is removed.
#[tokio::test]
async fn watchdog_switches_the_engine_and_puts_everything_back() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    {
        let mut st = h.fake.state.lock().unwrap();
        let m = st
            .monitors
            .iter_mut()
            .find(|m| m.connector == "DP-1")
            .unwrap();
        m.width = 0;
        m.height = 0;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while monitor(&h, "PYRO-1").is_some() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(monitor(&h, "PYRO-1").is_none(), "{:?}", h.fake.log());
    // DP-1 (the workspace's home) is dark, so the stream went to DP-2
    assert_eq!(h.engine.state.lock().unwrap().switches, vec!["DP-2"]);
    assert!(h.fake.log().contains(&"move_workspace 1 DP-1".to_string()));
    assert!(state_file(&h).is_none());
}

/// The watchdog stops once its window is over and doesn't touch a later screen.
#[tokio::test]
async fn watchdog_is_quiet_when_the_monitors_stay_lit() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(monitor(&h, "PYRO-1").is_some());
    assert!(!h.fake.log().contains(&"remove_virtual".to_string()));
}

/// A Host that crashed or restarted mid-stream: at start, with the engine answering and no
/// stream, the state file is put back; when Hyprland lost the screen, it is only forgotten.
#[tokio::test]
async fn crash_recovery_from_the_state_file() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-vd-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    let state = VdState {
        outputs: vec!["PYRO-1".into()],
        mode: Some(pyrovision_host_core::model::Mode::new(1920, 1080, 120)),
        desktop: true,
        client_uuid: None,
        client_name: "Fire TV".into(),
        workspace: Some(MovedWorkspace {
            id: "1".into(),
            home: "DP-1".into(),
            home_id: LG_ID.into(),
            on_screen: true,
            stand_in: None,
        }),
        windows: [(
            "win:0x1003".to_string(),
            pyrovision_host_core::model::Placement {
                monitor: "DP-2".into(),
                workspace: "2".into(),
                fullscreen: false,
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        )]
        .into_iter()
        .collect(),
    };
    vdisplay::save(&dir, &state).unwrap();
    let d = dir.clone();
    let h = Harness::with(move |o| o.state_dir = Some(d)).await;
    // The desktop as the crash left it: the screen with workspace 1 and Firefox on it
    h.fake
        .platform()
        .outputs
        .create_virtual(pyrovision_host_core::model::Mode::new(1920, 1080, 120))
        .unwrap();
    h.fake
        .platform()
        .windows
        .move_workspace("1", "PYRO-1")
        .unwrap();
    h.fake
        .platform()
        .windows
        .move_to_output("win:0x1003", "PYRO-1")
        .unwrap();
    let before = h.fake.log().len();
    h.host.poll_status().await;
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec![
            "restore win:0x1003 DP-2",
            // At Host start the focus is on DP-1, not the screen: the workspace goes home,
            // and nothing touches the user's focus, pointer or visible workspace
            "move_workspace 1 DP-1",
            "remove_virtual"
        ]
    );
    assert!(vdisplay::load(&dir).is_none());

    // Hyprland restarted: the screen is gone with it, so the file is only cleared
    vdisplay::save(&dir, &state).unwrap();
    let d = dir.clone();
    let h = Harness::with(move |o| o.state_dir = Some(d)).await;
    h.host.poll_status().await;
    assert!(h.fake.log().is_empty(), "{:?}", h.fake.log());
    assert!(vdisplay::load(&dir).is_none());

    // A stream still running at start: the screen is adopted, nothing changes
    vdisplay::save(&dir, &state).unwrap();
    let d = dir.clone();
    let h = Harness::with(move |o| o.state_dir = Some(d)).await;
    h.fake
        .platform()
        .outputs
        .create_virtual(pyrovision_host_core::model::Mode::new(1920, 1080, 120))
        .unwrap();
    let before = h.fake.log().len();
    stream_on(&h).await;
    assert!(h.fake.log()[before..]
        .iter()
        .all(|l| l == "wake" || l == "stay_awake"));
    assert!(vdisplay::load(&dir).is_some());
    let s = h.host.status().await;
    assert_eq!(s.source.unwrap().kind, SourceKind::Screen);
    let _ = std::fs::remove_dir_all(dir);
}

/// The engine crashed mid-stream: the screen waits `screen_grace` for the device to come
/// back (a fresh launch prepares it again), then goes.
#[tokio::test]
async fn engine_crash_keeps_the_screen_for_the_grace() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    // The engine stops answering the Host (as an engine that is down or restarting would)
    h.engine.stop().await;
    h.host.poll_status().await;
    assert!(!h.host.status().await.streaming);
    assert!(monitor(&h, "PYRO-1").is_some(), "kept during the grace");
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.engine.restart().await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_none());
    assert!(state_file(&h).is_none());
}

/// The CLI's socket round trip: `display prepare` answers the output name, a refusal an
/// error; `release` answers ok.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn socket_prepare_and_release() {
    let h = Harness::new().await;
    // A socket path must fit in 108 bytes: the runtime directory, as the Host's own
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let dir = base.join(format!(
        "pv-t-{}",
        &pyrovision_host_core::store::random_uuid()[..8]
    ));
    let path = dir.join("host.sock");
    let host = h.host.clone();
    let p = path.clone();
    let server = tokio::spawn(async move { vdisplay::serve(host, p).await });
    for _ in 0..200 {
        if path.exists() || server.is_finished() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(path.exists(), "the socket is up");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let p = path.clone();
    let r = tokio::task::spawn_blocking(move || {
        vdisplay::request(
            &p,
            &vdisplay::Request::Prepare(prepare(2496, 1664, 120)),
            Duration::from_secs(5),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(r, vdisplay::Response::output("PYRO-1".into()));
    let p = path.clone();
    let r = tokio::task::spawn_blocking(move || {
        vdisplay::request(
            &p,
            &vdisplay::Request::Release {
                client_uuid: String::new(),
                end_kind: "dropped".into(),
            },
            Duration::from_secs(5),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(r.ok);
    assert!(monitor(&h, "PYRO-1").is_none());
    // A refusal comes back as an error (the engine then streams the monitor)
    let p = path.clone();
    let r = tokio::task::spawn_blocking(move || {
        vdisplay::request(
            &p,
            &vdisplay::Request::Prepare(prepare(0, 0, 60)),
            Duration::from_secs(5),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(!r.ok && r.error.is_some());
    // A second Host can't take the socket from a live one
    assert!(vdisplay::serve(h.host.clone(), path.clone()).await.is_err());
    server.abort();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

/// Link v1.10: `POST /v1/client/display` (the TV's shape) is kept and shown on the device's
/// row; a fixed device reports its mode even with the screen off.
#[tokio::test]
async fn client_display_and_per_device_screen_status() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let body = json!({"panel": {"width": 3840, "height": 2160, "refresh": 60.0}, "hdr": true,
        "vrr": null, "stream": {"width": 1920, "height": 1080, "fps": 60}, "pc_screen": "match",
        "future_field": 1});
    let r = h
        .post(&token, "/v1/client/display", body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let d = h.host.devices()[0].display.clone().unwrap();
    assert_eq!(d.panel.unwrap().width, 3840);
    assert_eq!(d.vrr, None);
    assert_eq!(d.pc_screen.as_deref(), Some("match"));
    assert_eq!(d.desktop, None);
    // the TV app from 2026-11-02: desktops from real monitors only
    let r = h
        .post(
            &token,
            "/v1/client/display",
            json!({"pc_screen": "monitor", "desktop": "monitors"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        h.host.devices()[0]
            .display
            .clone()
            .unwrap()
            .desktop
            .as_deref(),
        Some("monitors")
    );
    // a value a newer TV may send: kept, never a 400 that loses the size report
    let r = h
        .post(
            &token,
            "/v1/client/display",
            json!({"desktop": "screen", "stream": {"width": 1280, "height": 720, "fps": 60}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        h.host.devices()[0]
            .display
            .clone()
            .unwrap()
            .stream
            .unwrap()
            .width,
        1280
    );
    for bad in [
        json!({"panel": {"width": 0, "height": 2160, "refresh": 60.0}}),
        json!({"stream": {"width": 1920, "height": 1080, "fps": 5000}}),
        json!({"pc_screen": "both"}),
        json!([1]),
    ] {
        let r = h
            .post(&token, "/v1/client/display", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
    }

    // Fixed for this device: `screen.mode` is the fixed mode while the screen is off
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Fixed,
                monitor: None,
                width: 2560,
                height: 1440,
                fps: 120,
            }),
        )
        .await
        .unwrap();
    let src: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(src["screen"]["policy"], "fixed");
    assert_eq!(
        src["screen"]["mode"],
        json!({"width": 2560, "height": 1440, "refresh": 240})
    );
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let st: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["screen"]["policy"], "fixed");
    assert_eq!(st["screen"]["mode"]["refresh"], 240);
    // Another device follows the PC setting
    let other = h.pair("phone").await;
    let st: Value = h
        .get(&other, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["screen"]["policy"], "match");
    assert_eq!(st["screen"]["mode"], Value::Null);
}

/// §4.3 on Linux: an existing engine config gets the two hook lines once; removed by hand
/// (the rollback), they are not added again.
#[tokio::test]
async fn engine_display_hooks_are_added_once() {
    let h = Harness::new().await;
    assert!(h
        .host
        .add_engine_display_hooks("/usr/bin/pyrovision-host")
        .await
        .unwrap());
    let cfg = h.engine.state.lock().unwrap().config.clone();
    assert_eq!(
        cfg["display_prepare_cmd"],
        "/usr/bin/pyrovision-host display prepare"
    );
    assert_eq!(
        cfg["display_release_cmd"],
        "/usr/bin/pyrovision-host display release"
    );
    assert_eq!(cfg["capture"], "wlr");
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
    h.engine
        .state
        .lock()
        .unwrap()
        .config
        .remove("display_prepare_cmd");
    assert!(!h
        .host
        .add_engine_display_hooks("/usr/bin/pyrovision-host")
        .await
        .unwrap());
    assert!(h
        .engine
        .state
        .lock()
        .unwrap()
        .config
        .get("display_prepare_cmd")
        .is_none());
    // A config that has them already (a new install): nothing written, no restart
    let h = Harness::new().await;
    h.engine
        .state
        .lock()
        .unwrap()
        .config
        .insert("display_prepare_cmd".into(), json!("x"));
    h.engine
        .state
        .lock()
        .unwrap()
        .config
        .insert("display_release_cmd".into(), json!("y"));
    assert!(!h
        .host
        .add_engine_display_hooks("/usr/bin/pyrovision-host")
        .await
        .unwrap());
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);
}

/// The one-time notice (§4.3): shown until dismissed.
#[tokio::test]
async fn migration_notice_is_dismissed_once() {
    let h = Harness::new().await;
    h.host
        .store()
        .update(|c| c.stream_screen.notice = true)
        .unwrap();
    assert!(h.host.ui_state().await.unwrap().stream_screen.notice);
    h.host.dismiss_screen_notice().unwrap();
    assert!(!h.host.ui_state().await.unwrap().stream_screen.notice);
    // Saving the setting doesn't bring it back
    h.host
        .set_stream_screen(StreamScreen::default())
        .await
        .unwrap();
    assert!(!h.host.store().read(|c| c.stream_screen.notice));
}

/// An engine the Host didn't start as its service (one run by hand with its own config,
/// the VM's 2026-11-02 run): its config is never written and it is never restarted, at
/// Host start or on a setting change. Once our service runs, the setting is written.
#[tokio::test]
async fn windows_an_engine_run_by_hand_is_left_alone() {
    let h = Harness::new().await;
    {
        let mut f = h.fake.state.lock().unwrap();
        f.engine_makes_virtual = true;
        f.engine_not_installed = true;
    }
    h.pair_with("tv", Some(TV_CERT)).await;
    let config = h.engine.state.lock().unwrap().config.clone();
    let updates = h.engine.state.lock().unwrap().client_updates.len();
    let untouched = |h: &Harness, case: &str| {
        let e = h.engine.state.lock().unwrap();
        assert_eq!(e.config, config, "{case}");
        assert_eq!(e.restarts, 0, "{case}");
        assert_eq!(e.client_updates.len(), updates, "{case}");
        assert!(
            !h.fake.log().iter().any(|l| l.starts_with("engine ")),
            "{case}"
        );
    };
    // No engine service installed: an engine run by hand answers
    h.host.sync_engine_screen().await;
    h.host
        .set_stream_screen(StreamScreen {
            keep_monitors_on: true,
            ..Default::default()
        })
        .await
        .unwrap();
    untouched(&h, "not installed");
    // Installed but stopped: what answers isn't the service
    {
        let mut f = h.fake.state.lock().unwrap();
        f.engine_not_installed = false;
        f.engine_active = false;
    }
    h.host.sync_engine_screen().await;
    untouched(&h, "stopped");
    h.fake.state.lock().unwrap().engine_active = true;
    // Our running service at this PC's engine: written and restarted
    h.host.sync_engine_screen().await;
    let e = h.engine.state.lock().unwrap();
    assert_eq!(e.config["virtual_display_layout"], "extended_primary");
    assert!(e.restarts >= 1);
}

/// A Windows Host that started with no engine: its setting isn't written yet.
async fn windows_host_before_the_engine() -> Harness {
    let h = Harness::new().await;
    {
        let mut f = h.fake.state.lock().unwrap();
        f.engine_makes_virtual = true;
        f.engine_not_installed = true;
    }
    h.engine.stop().await;
    h.host.sync_engine_screen().await;
    h.host.poll_status().await;
    h
}

fn screen_setting_written(h: &Harness) -> bool {
    h.engine
        .state
        .lock()
        .unwrap()
        .config
        .contains_key("virtual_display_layout")
}

/// The e21 sitting (2026-12-22): the Host ran first, the engine was installed minutes later
/// and never got the Host's screen setting.
#[tokio::test]
async fn windows_an_engine_installed_while_the_host_runs_gets_the_setting() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
    let restarts = h.engine.state.lock().unwrap().restarts;
    assert_eq!(restarts, 1);
    // Its restart, and any later one, writes and restarts nothing more
    for _ in 0..3 {
        h.engine.stop().await;
        h.host.poll_status().await;
        h.engine.restart().await;
        h.host.poll_status().await;
    }
    assert_eq!(h.engine.state.lock().unwrap().restarts, restarts);
}

/// The same for a service that was installed but stopped when the Host looked.
#[tokio::test]
async fn windows_an_engine_started_while_the_host_runs_gets_the_setting() {
    let h = windows_host_before_the_engine().await;
    {
        let mut f = h.fake.state.lock().unwrap();
        f.engine_not_installed = false;
        f.engine_active = false;
    }
    h.host.sync_engine_screen().await;
    h.host.poll_status().await;
    h.fake.state.lock().unwrap().engine_active = true;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
}

/// Our service runs, but its API came up later than the Host waited at its start.
#[tokio::test]
async fn windows_an_engine_slow_to_answer_gets_the_setting() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.engine.stop().await;
    h.host.sync_engine_screen().await;
    h.host.poll_status().await;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
}

/// An engine installed later whose first use comes at once: the setting waits for the
/// stream and the app to end.
#[tokio::test]
async fn windows_a_late_engine_in_use_gets_the_setting_afterwards() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.set_streaming(true);
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(!screen_setting_written(&h), "a stream is up");
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Game".into());
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert!(!screen_setting_written(&h), "an app runs");
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);
    h.engine.state.lock().unwrap().app_without_stream = None;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
}

/// An engine run by hand that answers later stays untouched.
#[tokio::test]
async fn windows_an_engine_run_by_hand_later_is_left_alone() {
    let h = windows_host_before_the_engine().await;
    h.engine.restart().await;
    for _ in 0..3 {
        h.host.poll_status().await;
    }
    assert!(!screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);
}

/// An engine that doesn't keep what is written is restarted once, not at every start.
#[tokio::test]
async fn windows_a_setting_that_doesnt_stick_restarts_the_engine_once() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.state.lock().unwrap().config_not_kept = true;
    for _ in 0..4 {
        h.engine.restart().await;
        h.host.poll_status().await;
        h.engine.stop().await;
        h.host.poll_status().await;
    }
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
}

/// A write the engine refuses is tried again later, and restarts nothing until it works.
#[tokio::test]
async fn windows_a_setting_the_engine_refuses_is_written_later() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.state.lock().unwrap().config_write_fails = true;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(!screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);

    h.engine.state.lock().unwrap().config_write_fails = false;
    // An engine that stopped answering in between is asked again at once
    h.engine.stop().await;
    h.host.poll_status().await;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
}

/// The engine is installed and a Moonlight client asks to pair at once. A restart would lose
/// that pairing, which the engine keeps in memory: the setting waits.
#[tokio::test]
async fn windows_a_pairing_that_waits_for_its_pin_holds_the_setting() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.restart().await;
    assert!(h.engine.request_pairing("p1", "Phone", "192.0.2.70"));
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert!(!screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);

    h.engine.state.lock().unwrap().pairings.clear();
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
}

/// An app starts, or a client asks to pair, as the setting is written: the restart waits for
/// it, and comes once.
#[tokio::test]
async fn windows_an_app_started_during_the_write_holds_the_restart() {
    for pairing in [false, true] {
        let h = windows_host_before_the_engine().await;
        h.fake.state.lock().unwrap().engine_not_installed = false;
        h.engine.state.lock().unwrap().busy_after_config_write = Some(pairing);
        h.engine.restart().await;
        h.host.poll_status().await;
        h.host.poll_status().await;
        assert!(screen_setting_written(&h));
        assert_eq!(h.engine.state.lock().unwrap().restarts, 0, "{pairing}");

        {
            let mut e = h.engine.state.lock().unwrap();
            e.app_without_stream = None;
            e.pairings.clear();
        }
        for _ in 0..3 {
            h.host.poll_status().await;
        }
        assert_eq!(h.engine.state.lock().unwrap().restarts, 1, "{pairing}");
    }
}

/// An engine without the pairing API gets the setting all the same.
#[tokio::test]
async fn windows_an_engine_without_the_pairing_api_gets_the_setting() {
    let h = windows_host_before_the_engine().await;
    h.fake.state.lock().unwrap().engine_not_installed = false;
    h.engine.state.lock().unwrap().no_pin_api = true;
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(screen_setting_written(&h));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
}

/// Windows (§3.2): the engine makes the screens. The Host writes its keys into the engine's
/// config (only what differs) and each device's own choice into its client record, with
/// the rest of the record kept; it never makes a screen itself there.
#[tokio::test]
async fn windows_engine_configuration_round_trip() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.engine.state.lock().unwrap().metadata = Some(json!({
        "gpus": [
            {"description": "AMD Radeon(TM) Graphics", "dedicated_video_memory": 536870912u64},
            {"description": "AMD Radeon RX 7900 XT", "dedicated_video_memory": 21458059264u64}
        ],
        "virtual_display_driver": {"configured": "vibeshine", "status": "ready", "active": "vibeshine"}
    }));
    h.pair_with("tv", Some(TV_CERT)).await;
    let perm = h.engine.state.lock().unwrap().clients[0].perm;

    h.host
        .set_stream_screen(StreamScreen {
            keep_monitors_on: true,
            ..Default::default()
        })
        .await
        .unwrap();
    let cfg = h.engine.state.lock().unwrap().config.clone();
    assert_eq!(cfg["virtual_display_mode"], "per_client");
    assert_eq!(cfg["virtual_display_layout"], "extended_primary");
    assert_eq!(cfg["dd_virtual_display_scale"], "-1");
    // Games first (windows-new-features.md §4 a): no revert under a game when a TV drops,
    // the display kept until the app quits, written explicitly
    assert_eq!(cfg["dd_config_revert_on_disconnect"], "false");
    assert_eq!(cfg["dd_paused_virtual_display_timeout_secs"], "0");
    // The engine picks the GPU itself (the one with the most memory): never written
    assert!(cfg.get("adapter_name").is_none(), "{cfg:?}");
    assert_eq!(cfg["dd_resolution_option"], "auto");
    // Unrelated keys stay
    assert_eq!(cfg["capture"], "wlr");
    let restarts = h.engine.state.lock().unwrap().restarts;
    assert!(restarts >= 1, "the engine takes it at a restart");
    // The same again: nothing written, no restart
    let updates = h.engine.state.lock().unwrap().client_updates.len();
    h.host.sync_engine_screen().await;
    assert_eq!(h.engine.state.lock().unwrap().restarts, restarts);
    assert_eq!(h.engine.state.lock().unwrap().client_updates.len(), updates);

    // A device set to a PC monitor: its client record says so, everything else kept
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Monitor,
                monitor: Some(LG_ID.into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let last = h
        .engine
        .state
        .lock()
        .unwrap()
        .client_updates
        .last()
        .cloned()
        .unwrap();
    assert_eq!(last["virtual_display_mode"], "disabled");
    assert_eq!(last["output_name_override"], "DP-1");
    assert_eq!(last["perm"], perm);
    assert_eq!(last["name"], h.engine.state.lock().unwrap().clients[0].name);
    assert!(last.get("connected").is_none() && last.get("last_seen").is_none());
    // Fixed for the device: its display_mode
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Fixed,
                monitor: None,
                width: 1920,
                height: 1080,
                fps: 120,
            }),
        )
        .await
        .unwrap();
    let last = h
        .engine
        .state
        .lock()
        .unwrap()
        .client_updates
        .last()
        .cloned()
        .unwrap();
    assert_eq!(last["display_mode"], "1920x1080x120");
    assert_eq!(last["virtual_display_mode"], "per_client");
    assert_eq!(last["output_name_override"], "");

    // The PC-wide fixed choice and the monitors turned off
    h.host
        .store()
        .update(|c| {
            c.screen.width = 2560;
            c.screen.height = 1440;
            c.screen.fps = 60;
        })
        .unwrap();
    h.host
        .set_stream_screen(StreamScreen {
            policy: ScreenPolicy::Fixed,
            ..Default::default()
        })
        .await
        .unwrap();
    let cfg = h.engine.state.lock().unwrap().config.clone();
    // The default keeps the monitors on (owner decision 2026-11-03); "Turn off" is a choice
    assert_eq!(cfg["virtual_display_layout"], "extended_primary");
    assert_eq!(cfg["dd_resolution_option"], "manual");
    assert_eq!(cfg["dd_manual_resolution"], "2560x1440");
    assert_eq!(cfg["dd_manual_refresh_rate"], "60");
    h.host
        .set_stream_screen(StreamScreen {
            policy: ScreenPolicy::Fixed,
            keep_monitors_on: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().config["virtual_display_layout"],
        "exclusive"
    );

    // The Host never makes a screen there
    assert!(h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .is_err());
    // Health reads the engine's driver instead of pnputil
    let checks = h.host.health().await;
    let c = checks.iter().find(|c| c.id == "virtual_display").unwrap();
    assert_eq!(serde_json::to_value(c.state).unwrap(), "ok");
    assert!(c.detail.contains("RX 7900 XT"), "{}", c.detail);
}

// ------------------------------------------------------------ review fixes (2026-10-28)

/// HIGH 1: a program the TV picked before the launch keeps the screen: the prepare makes the
/// screen only (no workspace move) and the stage holds, so the stream starts on the program.
#[tokio::test]
async fn a_staged_program_keeps_the_screen() {
    let h = Harness::new().await;
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1002".into(),
        })
        .await
        .unwrap();
    let out = h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(out, "PYRO-1");
    assert!(
        h.fake
            .log()
            .iter()
            .all(|l| !l.starts_with("move_workspace")),
        "{:?}",
        h.fake.log()
    );
    stream_on(&h).await;
    assert_eq!(
        h.host.status().await.source,
        Some(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1002".into()
        })
    );
    assert!(h
        .fake
        .log()
        .iter()
        .all(|l| !l.starts_with("move_workspace")));
}

/// HIGH 2: a fast reconnect: the stream ends and a new launch prepares before the engine's
/// release; nothing is torn down, and a stale grace doesn't undo the new prepare.
#[tokio::test]
async fn a_fast_reconnect_keeps_its_screen() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    // Longer than the grace with no stream, then the device is back
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_some(), "{:?}", h.fake.log());
    stream_on(&h).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_some());
    let log = h.fake.log();
    assert!(!log.contains(&"remove_virtual".to_string()), "{log:?}");
    assert_eq!(
        log.iter()
            .filter(|l| l.starts_with("move_workspace"))
            .count(),
        1,
        "{log:?}"
    );
}

/// MEDIUM 3: after a wake, a monitor missing from the list (a Deep-Sleep DP monitor
/// reconnecting) holds the creation until it is back and the set stays up for the settle
/// time; one that never comes back refuses.
#[tokio::test]
async fn a_monitor_reconnecting_after_the_wake_holds_the_screen() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.monitors[1].dpms_off = true;
        st.wake_lights = true;
        st.wake_drops = vec!["DP-2".into()];
    }
    let fake = h.fake.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        fake.bring_back();
    });
    let started = std::time::Instant::now();
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    // Back at 120 ms, then up for the 60 ms settle
    assert!(started.elapsed() >= Duration::from_millis(170));
    assert!(monitor(&h, "DP-2").is_some());

    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.monitors[1].dpms_off = true;
        st.wake_lights = true;
        st.wake_drops = vec!["DP-2".into()];
    }
    let e = h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap_err();
    assert!(e.message.contains("reconnecting"), "{}", e.message);
    assert!(h.fake.log().iter().all(|l| !l.starts_with("create")));
}

/// MEDIUM 4: a resize goes through the guards; refused, the old mode stays.
#[tokio::test]
async fn a_resize_is_guarded() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    for m in h.fake.state.lock().unwrap().monitors.iter_mut() {
        if !m.is_virtual {
            m.dpms_off = true;
        }
    }
    let out = h
        .host
        .display_prepare(prepare(3840, 2160, 120))
        .await
        .unwrap();
    assert_eq!(out, "PYRO-1");
    assert!(h
        .fake
        .log()
        .iter()
        .all(|l| !l.starts_with("set_virtual_mode")));
    assert_eq!(monitor(&h, "PYRO-1").unwrap().width, 1920);
}

/// MEDIUM 5: a desktop that can't be put back is kept (never a workspace stranded on a
/// removed output), shown in Health and retried.
#[tokio::test]
async fn a_failed_restore_is_kept_and_retried() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    h.fake.state.lock().unwrap().move_workspace_error = Some("dispatcher failed".into());
    h.host.display_release("").await.unwrap();
    assert!(
        monitor(&h, "PYRO-1").is_some(),
        "not removed with the workspace on it"
    );
    assert!(state_file(&h).unwrap().workspace.unwrap().on_screen);
    let checks = h.host.health().await;
    let c = checks.iter().find(|c| c.id == "screen_restore").unwrap();
    // The raw cause is on its own line, not in the sentence
    assert!(!c.detail.contains("dispatcher failed"), "{}", c.detail);
    assert!(
        c.reason
            .as_deref()
            .unwrap_or("")
            .contains("dispatcher failed"),
        "{:?}",
        c.reason
    );
    // The removal itself failing keeps it too
    h.fake.state.lock().unwrap().move_workspace_error = None;
    h.fake.state.lock().unwrap().remove_error = Some("busy".into());
    h.host.display_release("").await.unwrap();
    assert!(state_file(&h).is_some());
    // It works again: the reconcile retries after the grace
    h.fake.state.lock().unwrap().remove_error = None;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_none());
    assert!(state_file(&h).is_none());
    let checks = h.host.health().await;
    assert!(checks.iter().all(|c| c.id != "screen_restore"));
}

/// MEDIUM 6: the engine stopped waiting (its end of the socket closed before the answer):
/// what the prepare made is rolled back.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_prepare_is_rolled_back() {
    let h = Harness::new().await;
    // The wake and its settle make the prepare take a moment
    {
        let mut st = h.fake.state.lock().unwrap();
        st.monitors[0].dpms_off = true;
        st.wake_lights = true;
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let dir = base.join(format!(
        "pv-t-{}",
        &pyrovision_host_core::store::random_uuid()[..8]
    ));
    let path = dir.join("host.sock");
    let host = h.host.clone();
    let p = path.clone();
    let server = tokio::spawn(async move { vdisplay::serve(host, p).await });
    for _ in 0..200 {
        if path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let p = path.clone();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut s = std::os::unix::net::UnixStream::connect(&p).unwrap();
        let body =
            serde_json::to_string(&vdisplay::Request::Prepare(prepare(1920, 1080, 60))).unwrap();
        s.write_all(format!("{body}\n").as_bytes()).unwrap();
        // Gone before the answer, as an engine that hit its 6 s
    })
    .await
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut made = false;
    while std::time::Instant::now() < deadline {
        made |= h.fake.log().iter().any(|l| l.starts_with("create_virtual"));
        if made && monitor(&h, "PYRO-1").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(made, "{:?}", h.fake.log());
    assert!(monitor(&h, "PYRO-1").is_none(), "{:?}", h.fake.log());
    assert!(state_file(&h).is_none());
    server.abort();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

/// MEDIUM 7: the Host bounds what reaches it, whoever sends it.
#[tokio::test]
async fn prepare_inputs_are_bounded() {
    let h = Harness::new().await;
    assert!(h
        .host
        .display_prepare(prepare(20000, 1080, 60))
        .await
        .is_err());
    let mut r = prepare(1920, 1080, 60);
    r.refresh_mhz = 2_000_000;
    assert!(h.host.display_prepare(r.clone()).await.is_err());
    r.refresh_mhz = 0;
    assert!(h.host.display_prepare(r).await.is_err());
    assert!(h.fake.log().is_empty());
    // Too large a side is clamped to 8192; 1000 Hz is capped at the 240 Hz cap
    h.host
        .display_prepare(prepare(10000, 4000, 1000))
        .await
        .unwrap();
    assert_eq!(h.fake.log()[0], "create_virtual 8192x4000@240");
}

/// MEDIUM 8: "idle" is what the engine says, not the last poll: no restart mid-stream.
#[tokio::test]
async fn hooks_never_restart_a_streaming_engine() {
    let h = Harness::new().await;
    h.engine.set_streaming(true); // the Host hasn't polled yet
    assert!(h
        .host
        .add_engine_display_hooks("/usr/bin/pyrovision-host")
        .await
        .unwrap());
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);
}

/// LOW: a v1.9 TV gets the screen as a display-kind source; a v1.10 one (it posted
/// `client/display` or selected the screen) as itself.
#[tokio::test]
async fn older_clients_see_the_screen_as_a_display() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    let get = |t: String| {
        let h = &h;
        async move {
            h.get(&t, "/v1/status")
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    assert_eq!(
        get(token.clone()).await["source"],
        json!({"kind": "display", "id": "screen"})
    );
    let r = h
        .post(&token, "/v1/client/display", json!({"pc_screen": "match"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        get(token.clone()).await["source"],
        json!({"kind": "screen", "id": "screen"})
    );
    // Remembered with the pairing
    assert!(h.host.knows_screen("tv"));
}

/// LOW: a leftover screen without state is removed once the engine answers, not only on
/// the very first tick.
#[tokio::test]
async fn a_leftover_screen_goes_once_the_engine_is_up() {
    let h = Harness::new().await;
    h.fake
        .platform()
        .outputs
        .create_virtual(pyrovision_host_core::model::Mode::new(1920, 1080, 120))
        .unwrap();
    h.engine.stop().await;
    h.host.poll_status().await;
    assert!(
        monitor(&h, "PYRO-1").is_some(),
        "kept while the engine is away"
    );
    h.engine.restart().await;
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_none());
}

/// LOW: the socket never replaces a file that isn't a socket.
#[cfg(unix)]
#[tokio::test]
async fn the_socket_leaves_other_files_alone() {
    let h = Harness::new().await;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-f-{}",
        &pyrovision_host_core::store::random_uuid()[..8]
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("host.sock");
    std::fs::write(&path, b"not a socket").unwrap();
    assert!(vdisplay::serve(h.host.clone(), path.clone()).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"not a socket");
    let _ = std::fs::remove_dir_all(&dir);
}

fn focus_only(h: &Harness, connector: &str) {
    for m in h.fake.state.lock().unwrap().monitors.iter_mut() {
        m.focused = m.connector == connector;
    }
}

fn set_monitor(h: &Harness, connector: &str, f: impl FnOnce(&mut Monitor)) {
    let mut st = h.fake.state.lock().unwrap();
    f(st.monitors
        .iter_mut()
        .find(|m| m.connector == connector)
        .unwrap());
}

/// Showing the workspace is best effort: when it fails the move still counts, so the
/// release brings the workspace home before the screen is removed.
#[tokio::test]
async fn a_failed_show_still_counts_as_moved() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().show_workspace_error = Some("bad selector".into());
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert!(state_file(&h).unwrap().workspace.unwrap().on_screen);
    h.host.display_release("u").await.unwrap();
    let log = h.fake.log();
    let at = |l: &str| log.iter().position(|x| x == l).unwrap();
    assert!(at("move_workspace 1 DP-1") < at("remove_virtual"));
    assert!(state_file(&h).is_none());
}

/// A release while the user works at the desk (focus on DP-2, home showing another of
/// their workspaces) takes neither the focus nor the pointer and switches nothing.
#[tokio::test]
async fn a_release_leaves_a_user_at_the_desk_alone() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    focus_only(&h, "DP-2");
    // DP-1 now shows workspace 3, which holds a window
    set_monitor(&h, "DP-1", |m| m.active_workspace = "3".into());
    let before = h.fake.log().len();
    h.host.display_release("u").await.unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(log, vec!["move_workspace 1 DP-1", "remove_virtual"]);
}

/// The same with home showing the empty workspace Hyprland made when 1 left: still
/// nothing is shown (showing would move the user's focus and pointer), and with no monitor
/// reported focused the same holds.
#[tokio::test]
async fn a_release_at_the_desk_never_shows_or_focuses() {
    for focus in ["DP-2", "none"] {
        let h = Harness::new().await;
        h.host
            .display_prepare(prepare(1920, 1080, 60))
            .await
            .unwrap();
        // The screen shows the moved workspace (the show after the move did that)
        assert_eq!(monitor(&h, "PYRO-1").unwrap().active_workspace, "1");
        focus_only(&h, focus);
        let before = h.fake.log().len();
        h.host.display_release("u").await.unwrap();
        let log = h.fake.log()[before..].to_vec();
        assert_eq!(
            log,
            vec!["move_workspace 1 DP-1", "remove_virtual"],
            "{focus}"
        );
        assert!(monitor(&h, focus).is_none_or(|m| m.focused), "{focus}");
    }
}

/// Home went dark during the stream: the workspace still goes home, but focus and pointer
/// go to a lit monitor.
#[tokio::test]
async fn focus_and_pointer_go_to_a_lit_monitor_when_home_is_dark() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    set_monitor(&h, "DP-1", |m| m.dpms_off = true);
    let before = h.fake.log().len();
    h.host.display_release("u").await.unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec![
            "move_workspace 1 DP-1",
            "show 1",
            "focus DP-2",
            "warp DP-2",
            "remove_virtual"
        ]
    );
}

/// The moved workspace couldn't be shown at prepare: the screen keeps Hyprland's empty
/// workspace and the stream shows nothing, so Health warns (the raw cause on its own line)
/// until a show works: the next prepare tries again.
#[tokio::test]
async fn a_failed_show_at_prepare_is_a_health_warning_until_a_show_works() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().show_workspace_error = Some("bad selector".into());
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    let checks = h.host.health().await;
    let c = checks.iter().find(|c| c.id == "screen_show").unwrap();
    assert_eq!(c.state, CheckState::Warn);
    assert!(!c.detail.contains("bad selector"), "{}", c.detail);
    assert_eq!(c.reason.as_deref(), Some("bad selector"));
    // A prepare again (the stream started over) shows it this time
    h.fake.state.lock().unwrap().show_workspace_error = None;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(monitor(&h, "PYRO-1").unwrap().active_workspace, "1");
    let checks = h.host.health().await;
    assert!(checks.iter().all(|c| c.id != "screen_show"));
}

/// The warning also goes when the workspace goes home (the stream ended), and a prepare
/// with nothing failing never re-shows the workspace (the user may show another there).
#[tokio::test]
async fn a_failed_show_warning_goes_with_the_workspace() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().show_workspace_error = Some("bad selector".into());
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    h.fake.state.lock().unwrap().show_workspace_error = None;
    h.host.display_release("u").await.unwrap();
    let checks = h.host.health().await;
    assert!(checks.iter().all(|c| c.id != "screen_show"));

    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    set_monitor(&h, "PYRO-1", |m| m.active_workspace = "5".into());
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(monitor(&h, "PYRO-1").unwrap().active_workspace, "5");
}

/// A stream switched from the screen to a monitor: with focus on the screen, the workspace
/// goes home and is shown, and focus and pointer go to the monitor the stream shows now,
/// not home.
#[tokio::test]
async fn a_switch_to_a_monitor_takes_focus_and_pointer_to_it() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    let before = h.fake.log().len();
    h.host
        .select(SourceRef {
            kind: SourceKind::Display,
            id: GIGA_ID.into(),
        })
        .await
        .unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec!["move_workspace 1 DP-1", "show 1", "focus DP-2", "warp DP-2"]
    );
    // A dark one: home instead
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    set_monitor(&h, "DP-2", |m| m.dpms_off = true);
    let before = h.fake.log().len();
    h.host
        .select(SourceRef {
            kind: SourceKind::Display,
            id: GIGA_ID.into(),
        })
        .await
        .unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec!["move_workspace 1 DP-1", "show 1", "focus DP-1", "warp DP-1"]
    );
}

/// The same switch with the user at the desk (focus on DP-2): to home while home shows the
/// empty stand-in Hyprland made, the workspace is shown there (the device would stream an
/// empty desktop), the focus given back to DP-2 and the pointer put back exactly where it
/// was (the fake warps it on the show and the focus, as Hyprland does). Home showing
/// something of the user's, another workspace with the stand-in's id, a pointer that can't
/// be read, or a stream to another monitor, leaves it as before.
#[tokio::test]
async fn a_switch_to_home_from_the_desk_shows_the_workspace_over_the_empty_stand_in() {
    let switch_to = |h: &Harness, id: &'static str| {
        let host = h.host.clone();
        async move {
            host.select(SourceRef {
                kind: SourceKind::Display,
                id: id.into(),
            })
            .await
            .unwrap();
        }
    };
    let setup = || async {
        let h = Harness::new().await;
        h.host
            .display_prepare(prepare(1920, 1080, 60))
            .await
            .unwrap();
        stream_on(&h).await;
        focus_only(&h, "DP-2");
        // The user's pointer, somewhere on DP-2 (not its centre)
        h.fake.state.lock().unwrap().cursor = (100, 200);
        h
    };
    // Home shows the stand-in, nothing on it
    let h = setup().await;
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec![
            "move_workspace 1 DP-1",
            "show 1",
            "focus DP-2",
            "move_cursor 100 200"
        ]
    );
    assert_eq!(monitor(&h, "DP-1").unwrap().active_workspace, "1");
    assert!(monitor(&h, "DP-2").unwrap().focused);
    assert_eq!(h.fake.state.lock().unwrap().cursor, (100, 200));

    // A window list leaves out, on the stand-in
    let h = setup().await;
    let stand_in = monitor(&h, "DP-1").unwrap().active_workspace;
    h.fake
        .state
        .lock()
        .unwrap()
        .untitled_windows
        .insert(stand_in, 1);
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );

    // The same id, but not the same workspace (the user renamed it, or another was made)
    let h = setup().await;
    let stand_in = monitor(&h, "DP-1").unwrap().active_workspace;
    h.fake
        .state
        .lock()
        .unwrap()
        .workspace_names
        .insert(stand_in, "notes".into());
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );

    // The pointer can't be read: it couldn't be put back, so nothing is shown
    let h = setup().await;
    h.fake.state.lock().unwrap().cursor_unknown = true;
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );
    assert_eq!(h.fake.state.lock().unwrap().cursor, (100, 200));

    // The user put a window on the stand-in: it is theirs now
    let h = setup().await;
    let stand_in = monitor(&h, "DP-1").unwrap().active_workspace;
    {
        let mut st = h.fake.state.lock().unwrap();
        let w = st.windows.iter_mut().find(|w| w.monitor == "DP-2").unwrap();
        w.monitor = "DP-1".into();
        w.workspace = stand_in.clone();
    }
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );

    // Home shows another workspace of the user's
    let h = setup().await;
    set_monitor(&h, "DP-1", |m| m.active_workspace = "3".into());
    let before = h.fake.log().len();
    switch_to(&h, LG_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );

    // The stream goes to DP-2, not home: home isn't streamed, so nothing more
    let h = setup().await;
    let before = h.fake.log().len();
    switch_to(&h, GIGA_ID).await;
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec!["move_workspace 1 DP-1"]
    );
}

/// A named workspace (Hyprland gives it a negative id; the Host names it by its name, in
/// the monitors and in `shown_workspace` alike) moved onto the screen: the stand-in is the
/// new workspace home shows, never the moved one, and a switch back to home from the desk
/// shows the moved one over it.
#[tokio::test]
async fn a_named_workspace_gets_its_stand_in_too() {
    let h = Harness::new().await;
    {
        let mut st = h.fake.state.lock().unwrap();
        for m in st.monitors.iter_mut().filter(|m| m.connector == "DP-1") {
            m.active_workspace = "notes".into();
        }
        for w in st.windows.iter_mut().filter(|w| w.workspace == "1") {
            w.workspace = "notes".into();
        }
    }
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    let ws = state_file(&h).unwrap().workspace.unwrap();
    assert_eq!(ws.id, "notes");
    let stand_in = ws.stand_in.unwrap();
    assert_ne!(stand_in.id, "notes");
    assert_eq!(stand_in.id, monitor(&h, "DP-1").unwrap().active_workspace);
    stream_on(&h).await;
    focus_only(&h, "DP-2");
    h.fake.state.lock().unwrap().cursor = (100, 200);
    let before = h.fake.log().len();
    h.host
        .select(SourceRef {
            kind: SourceKind::Display,
            id: LG_ID.into(),
        })
        .await
        .unwrap();
    assert_eq!(
        h.fake.log()[before..].to_vec(),
        vec![
            "move_workspace notes DP-1",
            "show notes",
            "focus DP-2",
            "move_cursor 100 200"
        ]
    );
    assert_eq!(monitor(&h, "DP-1").unwrap().active_workspace, "notes");
}

/// A select's stream hint that is ignored reaches the log as its shape only: none of the
/// device's values (a size out of range included) and none of its field names. Read from
/// the log file itself, so logging the hint again would fail here.
#[tokio::test]
async fn an_ignored_stream_hint_logs_its_shape_only() {
    let log = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-hintlog-{}/host.log",
        pyrovision_host_core::store::random_uuid()
    ));
    // The only test in this binary that installs the log file
    pyrovision_host_core::hostlog::install_file(log.clone());
    let h = Harness::new().await;
    // Made-up values, never a real secret. Other tests log hints into the same file, so
    // each hint here carries an unusual number of extra fields (11, 12, 13) that tells its
    // line apart
    let with_extra = |mut hint: Value, n: usize| {
        for i in 0..n {
            hint[format!("SECRET-HINTLOG-KEY-{i}")] = json!(format!("SECRET-HINTLOG-VAL-{i}"));
        }
        hint
    };
    let hints = [
        with_extra(json!({"width": "SECRET-HINTLOG-A", "height": 1080}), 11),
        with_extra(
            json!({"width": 1920, "height": 1080, "fps": "SECRET-HINTLOG-B"}),
            12,
        ),
        with_extra(json!({"width": 987_654_321u64, "height": 1080}), 13),
    ];
    for hint in &hints {
        assert!(h.host.stage_intended_stream("dev-x", hint).is_none());
    }
    let text = pyrovision_host_core::hostlog::read_existing(&log).unwrap();
    for (n, shape) in [
        (
            11,
            "{width: string, height: number, fps: missing, 11 other fields}",
        ),
        (
            12,
            "{width: number, height: number, fps: string, 12 other fields}",
        ),
        (
            13,
            "{width: number, height: number, fps: missing, 13 other fields}",
        ),
    ] {
        let mine: Vec<&str> = text.lines().filter(|l| l.ends_with(shape)).collect();
        assert_eq!(mine.len(), 1, "{n}: {text}");
        assert!(mine[0].contains("stream hint"), "{}", mine[0]);
        assert!(!mine[0].contains("987654321"), "{}", mine[0]);
    }
    // Nothing of these hints anywhere in the log
    assert!(!text.contains("SECRET-HINTLOG"), "{text}");
}

/// The move home reads only the monitors: windows that can't be listed don't turn a dark
/// home's release into focus and pointer on that dark monitor.
#[tokio::test]
async fn the_move_home_needs_only_the_monitors() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    set_monitor(&h, "DP-1", |m| m.dpms_off = true);
    h.fake.state.lock().unwrap().list_windows_error = Some("hyprctl clients failed".into());
    let before = h.fake.log().len();
    h.host.display_release("u").await.unwrap();
    let log = h.fake.log()[before..].to_vec();
    assert_eq!(
        log,
        vec![
            "move_workspace 1 DP-1",
            "show 1",
            "focus DP-2",
            "warp DP-2",
            "remove_virtual"
        ]
    );
}

// ---------------------------------------------------------------- resize safety

fn count(h: &Harness, prefix: &str) -> usize {
    h.fake
        .log()
        .iter()
        .filter(|l| l.starts_with(prefix))
        .count()
}

/// Items 1 and 2: a program on the screen, then the TV's automatic step-down (the stream
/// ends and a launch at another size follows): the screen and the program stay as they
/// are, nothing is resized, removed or moved, and the program shows again.
#[tokio::test]
async fn a_reconnect_at_another_size_keeps_the_program_and_its_screen() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    let game = SourceRef {
        kind: SourceKind::Program,
        id: "win:0x1002".into(),
    };
    h.host.select(game.clone()).await.unwrap();
    h.host
        .display_prepare(prepare(3840, 2160, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    assert_eq!(h.host.status().await.source, Some(game.clone()));
    let made = monitor(&h, "PYRO-1").unwrap();

    // The stream ends: nothing is put back yet
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert_eq!(count(&h, "restore"), 0, "{:?}", h.fake.log());
    assert_eq!(count(&h, "remove_virtual"), 0);

    // The TV comes back at 1080p: the screen keeps its size, the encoder scales
    let out = h
        .host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(out, "PYRO-1");
    stream_on(&h).await;
    assert_eq!(h.host.status().await.source, Some(game.clone()));
    let now = monitor(&h, "PYRO-1").unwrap();
    assert_eq!((now.width, now.height), (made.width, made.height));
    assert_eq!(count(&h, "set_virtual_mode"), 0, "{:?}", h.fake.log());
    assert_eq!(count(&h, "create_virtual"), 1);
    assert_eq!(count(&h, "move win:0x1002"), 1, "moved once only");
    assert_eq!(count(&h, "fullscreen win:0x1002"), 1);
    // Nor waits for the bar again: it is behind the program already
    assert_eq!(count(&h, "wait_panels"), 1);
    assert_eq!(count(&h, "move_workspace"), 0);

    // The final end: the program home, a moment later the screen goes
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.display_release("").await.unwrap();
    let log = h.fake.log();
    let at = |p: &str| log.iter().position(|l| l.starts_with(p)).unwrap();
    assert!(at("restore win:0x1002") < at("remove_virtual"), "{log:?}");
    assert!(state_file(&h).is_none());
}

/// Item 1: a game full screen in the desktop's workspace on the screen; a new launch at
/// another size within the grace keeps the screen's size.
#[tokio::test]
async fn a_fullscreen_game_on_the_desktop_screen_keeps_its_size() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(3840, 2160, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    // Steam (workspace 1) went with the workspace; it goes full screen there
    {
        let mut st = h.fake.state.lock().unwrap();
        let w = st
            .windows
            .iter_mut()
            .find(|w| w.id == "win:0x1001")
            .unwrap();
        assert_eq!(w.monitor, "PYRO-1");
        w.fullscreen = true;
    }
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(count(&h, "set_virtual_mode"), 0, "{:?}", h.fake.log());
    assert_eq!(monitor(&h, "PYRO-1").unwrap().width, 3840);

    // Without the game it is resized as before
    h.fake.state.lock().unwrap().windows[0].fullscreen = false;
    h.host
        .display_prepare(prepare(2560, 1440, 60))
        .await
        .unwrap();
    assert_eq!(
        count(&h, "set_virtual_mode 2560x1440"),
        1,
        "{:?}",
        h.fake.log()
    );
}

/// Item 3: a program picked on the TV before its stream starts gets the screen at the
/// device's own recorded size, not 1920x1080; the launch then changes nothing.
#[tokio::test]
async fn a_program_picked_before_the_stream_gets_the_devices_size() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let body = json!({"panel": {"width": 3840, "height": 2160, "refresh": 120.0},
        "stream": {"width": 2560, "height": 1440, "fps": 120}, "pc_screen": "match"});
    let r = h
        .post(&token, "/v1/client/display", body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1002"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        count(&h, "create_virtual 2560x1440@240"),
        1,
        "{:?}",
        h.fake.log()
    );
    h.host
        .display_prepare(prepare(2560, 1440, 120))
        .await
        .unwrap();
    assert_eq!(count(&h, "set_virtual_mode"), 0, "{:?}", h.fake.log());

    // Only a panel known: its size
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let body = json!({"panel": {"width": 3840, "height": 2160, "refresh": 60.0}});
    h.post(&token, "/v1/client/display", body)
        .send()
        .await
        .unwrap();
    h.post(
        &token,
        "/v1/sources/select",
        json!({"kind": "program", "id": "win:0x1002"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(
        count(&h, "create_virtual 3840x2160@120"),
        1,
        "{:?}",
        h.fake.log()
    );
}

/// Item 5: at the final end the programs go home, and the screen goes only after a pause.
#[tokio::test]
async fn programs_go_home_a_moment_before_the_screen_goes() {
    let h = Harness::with(|o| o.screen_remove_delay = Duration::from_millis(250)).await;
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1002".into(),
        })
        .await
        .unwrap();
    let t = std::time::Instant::now();
    h.host.display_release("").await.unwrap();
    assert!(t.elapsed() >= Duration::from_millis(250));
    let log = h.fake.log();
    assert_eq!(
        &log[log.len() - 2..],
        &["restore win:0x1002 DP-1", "remove_virtual"]
    );

    // With no window on it at all nothing waits; any window on it waits (review L7)
    let h = Harness::with(|o| o.screen_remove_delay = Duration::from_secs(5)).await;
    h.fake.state.lock().unwrap().windows.clear();
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    let t = std::time::Instant::now();
    h.host.display_release("").await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(monitor(&h, "PYRO-1").is_none());
}

// ---------------------------------------------------------------- the desk/TV shortcut

fn input_log(h: &Harness) -> Vec<String> {
    h.fake.state.lock().unwrap().input_log.clone()
}

/// The shortcut exists exactly while the screen does: registered (with the touch/pen pins)
/// when it is made, put back after a Hyprland reload dropped it, removed after the screen.
#[tokio::test]
async fn the_shortcut_lives_as_long_as_the_screen() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    assert!(input_log(&h).is_empty());
    assert_eq!(h.host.shortcut_state(), None);
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(input_log(&h), vec!["shortcut on DP-1"]);
    assert!(h.host.shortcut_state().unwrap().active());
    let ui = h.host.ui_state().await.unwrap();
    assert!(ui.screen_shortcut.unwrap().active());

    // A reload drops it: the next tick registers it again
    stream_on(&h).await;
    h.fake.state.lock().unwrap().shortcut = None;
    h.host.poll_status().await;
    assert_eq!(input_log(&h), vec!["shortcut on DP-1", "shortcut on DP-1"]);

    // The end: removed once the screen is gone
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert_eq!(input_log(&h).len(), 2, "kept within the grace");
    h.host.display_release("").await.unwrap();
    assert_eq!(input_log(&h).last().unwrap(), "shortcut off");
    assert_eq!(h.host.shortcut_state(), None);
    assert!(h.fake.state.lock().unwrap().shortcut.is_none());
}

/// Another binding on SUPER+CTRL+ESCAPE: nothing registered, Health says so, the tray item
/// and `screen` still work.
#[tokio::test]
async fn a_taken_shortcut_is_reported_and_the_cli_still_works() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().shortcut_taken = Some("Lock screen".into());
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert!(input_log(&h).is_empty());
    let health = h.host.health().await;
    let c = health
        .iter()
        .find(|c| c.id == "screen_shortcut")
        .expect("a shortcut check");
    assert!(c.detail.contains("Lock screen"), "{}", c.detail);

    // `pyrovision-host screen toggle` over the socket protocol
    let r = vdisplay::answer(
        &h.host,
        serde_json::from_str(r#"{"op":"screen","to":"toggle"}"#).unwrap(),
    )
    .await;
    assert!(r.ok, "{r:?}");
    assert_eq!(input_log(&h), vec!["pointer toggle DP-1"]);
    h.host.display_release("").await.unwrap();
    let r = vdisplay::answer(
        &h.host,
        vdisplay::Request::Screen {
            to: pyrovision_host_core::platform::PointerSide::Desk,
        },
    )
    .await;
    assert!(!r.ok);
    assert!(r.error.unwrap().contains("no TV display"));
}

/// The pointer goes back to the workspace's home monitor, not just any.
#[tokio::test]
async fn the_pointer_goes_back_to_the_workspaces_home() {
    let h = Harness::new().await;
    focus_only(&h, "DP-2");
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(input_log(&h), vec!["shortcut on DP-2"]);
    h.host
        .pointer(pyrovision_host_core::platform::PointerSide::Desk)
        .await
        .unwrap();
    assert_eq!(input_log(&h).last().unwrap(), "pointer desk DP-2");
    // A press of the shortcut (Linux: Hyprland runs it; here the fake) toggles
    assert!(h.fake.press_shortcut());
    assert_eq!(input_log(&h).last().unwrap(), "pointer toggle DP-2");
}

// ---------------------------------------------------------------- Windows (2026-11-01)
// (decided 2026-11-01)

/// Windows on the fake: the engine makes the screen; it shows up as PYRO-1 with a stream.
async fn windows_harness(keep_on: bool) -> Harness {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.host
        .store()
        .update(|c| c.stream_screen.keep_monitors_on = keep_on)
        .unwrap();
    h
}

fn engine_display_appears(h: &Harness) {
    h.fake.state.lock().unwrap().monitors.push(Monitor {
        connector: "PYRO-1".into(),
        model: "Vibepollo Display Driver".into(),
        width: 1920,
        height: 1080,
        refresh: 60.0,
        x: 5120,
        is_virtual: true,
        engine_name: Some("\\\\.\\DISPLAY3".into()),
        ..Default::default()
    });
}

async fn windows_stream_on(h: &Harness) {
    engine_display_appears(h);
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().display = "PYRO-1".into();
    h.host.poll_status().await;
}

/// A plain Desktop stream: after the grace the Host quits Desktop so the engine reverts
/// and the desk lights up; a quick reconnect within the grace keeps it.
#[tokio::test]
async fn windows_desktop_is_quit_after_the_stream() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().closes,
        0,
        "not within the grace"
    );
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
    // The next read finds no app: the screens are back
    h.host.poll_status().await;
    assert_eq!(h.host.ui_state().await.unwrap().screens_off_for, None);
}

/// A game still running after the stream (exclusive layout): the display stays, the tray
/// says the PC's screens are off, and Stop gives them back.
#[tokio::test]
async fn windows_a_game_keeps_the_screens_off_until_stop() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Elden Ring".into());
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().closes,
        0,
        "never quit under a game"
    );
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("Elden Ring")
    );
    // The tray's Stop: Quit with no stream left
    h.host.quit().await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
    h.host.poll_status().await;
    assert_eq!(h.host.ui_state().await.unwrap().screens_off_for, None);

    // Keep-on: the desk is lit anyway, nothing to say
    let h = windows_harness(true).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Elden Ring".into());
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(h.host.ui_state().await.unwrap().screens_off_for, None);
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
}

/// A screen setting changed while an app runs is written only once it quits (§4 h).
#[tokio::test]
async fn windows_engine_settings_wait_for_the_app() {
    let h = windows_harness(false).await;
    h.engine.state.lock().unwrap().app_without_stream = Some("Elden Ring".into());
    h.host
        .set_stream_screen(StreamScreen {
            keep_monitors_on: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(h
        .engine
        .state
        .lock()
        .unwrap()
        .config
        .get("virtual_display_layout")
        .is_none());
    h.host.poll_status().await;
    assert!(h
        .engine
        .state
        .lock()
        .unwrap()
        .config
        .get("virtual_display_layout")
        .is_none());
    h.engine.state.lock().unwrap().app_without_stream = None;
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().config["virtual_display_layout"],
        "extended_primary"
    );
}

/// The fixed size on Windows goes into the engine's config; its display is never modeset.
#[tokio::test]
async fn windows_set_screen_never_modesets() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host
        .set_screen(pyrovision_host_core::store::ScreenSettings {
            width: 2560,
            height: 1440,
            fps: 60,
            match_tv: false,
        })
        .await
        .unwrap();
    assert!(
        h.fake
            .log()
            .iter()
            .all(|l| !l.starts_with("set_virtual_mode")),
        "{:?}",
        h.fake.log()
    );
    assert_eq!(
        h.engine.state.lock().unwrap().config["dd_manual_resolution"],
        "2560x1440"
    );
}

/// Exclusive layout: the hotkey exists only while a stream has the engine's display, and
/// asks to stop (the fake user says yes): the stream ends.
#[tokio::test]
async fn windows_exclusive_hotkey_offers_to_stop() {
    let h = windows_harness(false).await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(input_log(&h).is_empty(), "no engine display yet");
    windows_stream_on(&h).await;
    assert_eq!(input_log(&h), vec!["shortcut on DP-1 exclusive"]);
    assert!(h.fake.press_shortcut());
    for _ in 0..50 {
        if h.engine.state.lock().unwrap().closes > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
    h.host.poll_status().await;
    assert_eq!(input_log(&h).last().unwrap(), "shortcut off");
    // Exclusive: the pointer is never moved (the desk is dark)
    assert!(input_log(&h).iter().all(|l| !l.starts_with("pointer")));
}

/// Keep-on: the pointer onto the engine's display at the start, the hotkey toggles, and it
/// goes back to the desk at the end.
#[tokio::test]
async fn windows_keep_on_moves_the_pointer_and_back() {
    let h = windows_harness(true).await;
    windows_stream_on(&h).await;
    assert_eq!(input_log(&h), vec!["shortcut on DP-1", "pointer tv DP-1"]);
    assert!(h.fake.press_shortcut());
    assert_eq!(input_log(&h).last().unwrap(), "pointer toggle DP-1");
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert_eq!(
        &input_log(&h)[3..],
        &["pointer desk DP-1".to_string(), "shortcut off".to_string()]
    );
}

/// v1.11 `status.fullscreen_game`: a full-screen game on a PC monitor, with whether a stream
/// would turn that monitor off; left out when there is none.
#[tokio::test]
async fn windows_status_reports_a_fullscreen_game() {
    let h = windows_harness(false).await;
    let token = h.pair("tv").await;
    let get = |h: &Harness, token: &str| {
        h.http
            .get(format!("{}/v1/status", h.link))
            .bearer_auth(token.to_string())
            .send()
    };
    let v: Value = get(&h, &token).await.unwrap().json().await.unwrap();
    assert!(v.get("fullscreen_game").is_none(), "{v}");
    h.fake.state.lock().unwrap().fullscreen_game =
        Some(pyrovision_host_core::model::FullscreenGame {
            app: "eldenring".into(),
            exclusive: true,
            screens_turn_off: false,
        });
    let v: Value = get(&h, &token).await.unwrap().json().await.unwrap();
    assert_eq!(
        v["fullscreen_game"],
        json!({"app": "eldenring", "exclusive": true, "screens_turn_off": true})
    );
    // Keep-on: the monitor stays on
    h.host
        .store()
        .update(|c| c.stream_screen.keep_monitors_on = true)
        .unwrap();
    let s = h.host.status().await;
    assert!(!s.fullscreen_game.unwrap().screens_turn_off);
    // Linux never asks
    h.fake.state.lock().unwrap().engine_makes_virtual = false;
    assert!(h.host.status().await.fullscreen_game.is_none());
}

// ---------------------------------------------------------------- review fixes (2026-11-01)

/// M2: the device's display is kept with the pairing, so after a Host restart (here: only
/// in the saved config) its first program still gets its size.
#[tokio::test]
async fn a_recorded_display_survives_a_restart() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let body = json!({"stream": {"width": 2560, "height": 1440, "fps": 120}});
    h.post(&token, "/v1/client/display", body)
        .send()
        .await
        .unwrap();
    let saved = h
        .host
        .store()
        .read(|c| c.devices[0].display.clone())
        .unwrap();
    assert_eq!(saved.stream.unwrap().width, 2560);

    // A Host that never heard from the TV this run, only its saved config
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.host
        .store()
        .update(|c| c.devices[0].display = Some(saved.clone()))
        .unwrap();
    h.post(
        &token,
        "/v1/sources/select",
        json!({"kind": "program", "id": "win:0x1002"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(
        count(&h, "create_virtual 2560x1440@240"),
        1,
        "{:?}",
        h.fake.log()
    );
}

/// M2: v1.11 `stream` in the select body names the stream about to start.
#[tokio::test]
async fn a_select_can_name_the_coming_stream() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1002",
                   "stream": {"width": 3840, "height": 2160, "fps": 60}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        count(&h, "create_virtual 3840x2160@120"),
        1,
        "{:?}",
        h.fake.log()
    );
    assert!(h.host.store().read(|c| c.devices[0].display.is_some()));
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1002",
                   "stream": {"width": 0, "height": 2160, "fps": 60}}),
        )
        .send()
        .await
        .unwrap();
    // A bad hint is ignored, the select still goes through
    assert_eq!(r.status(), 200);
    assert_eq!(
        h.host
            .store()
            .read(|c| c.devices[0].display.clone())
            .unwrap()
            .stream
            .unwrap()
            .width,
        3840
    );

    // A refused select keeps nothing; fps is optional
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0xdead",
                   "stream": {"width": 2560, "height": 1440}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    assert!(h.host.store().read(|c| c.devices[0].display.is_none()));
    let r = h
        .post(
            &token,
            "/v1/sources/select",
            json!({"kind": "program", "id": "win:0x1002",
                   "stream": {"width": 2560, "height": 1440}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        count(&h, "create_virtual 2560x1440@120"),
        1,
        "{:?}",
        h.fake.log()
    );
}

/// M3: a borderless game covering the screen (not "full screen") and windows that can't be
/// read both keep the screen's size.
#[tokio::test]
async fn borderless_games_and_unreadable_windows_keep_the_size() {
    let h = Harness::new().await;
    h.host
        .display_prepare(prepare(3840, 2160, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    {
        let mut st = h.fake.state.lock().unwrap();
        let w = st
            .windows
            .iter_mut()
            .find(|w| w.id == "win:0x1001")
            .unwrap();
        (w.width, w.height, w.fullscreen) = (3840, 2160, false);
    }
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert_eq!(count(&h, "set_virtual_mode"), 0, "{:?}", h.fake.log());

    // Can't read the windows: assume a program is there
    h.fake.state.lock().unwrap().windows[0].width = 100;
    h.fake.state.lock().unwrap().list_windows_error = Some("hyprctl failed".into());
    h.host
        .display_prepare(prepare(2560, 1440, 60))
        .await
        .unwrap();
    assert_eq!(count(&h, "set_virtual_mode"), 0, "{:?}", h.fake.log());
    h.fake.state.lock().unwrap().list_windows_error = None;
    h.host
        .display_prepare(prepare(2560, 1440, 60))
        .await
        .unwrap();
    assert_eq!(count(&h, "set_virtual_mode 2560x1440"), 1);
}

/// L8: a program the Host moved that has closed since doesn't keep the size.
#[tokio::test]
async fn a_closed_program_no_longer_keeps_the_size() {
    let h = Harness::new().await;
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1002".into(),
        })
        .await
        .unwrap();
    h.fake.remove_window("win:0x1002");
    h.host
        .display_prepare(prepare(2560, 1440, 60))
        .await
        .unwrap();
    assert_eq!(
        count(&h, "set_virtual_mode 2560x1440"),
        1,
        "{:?}",
        h.fake.log()
    );
}

// ---------------------------------------------------------------- Windows review fixes

/// H1 + H2 + H3: a game the Host put on the engine's display under the Desktop app. The TV
/// drops: nothing moves back, Desktop isn't quit after the grace (the game would lose its
/// display), the tray says the PC's screens are off, the hotkey stays and a press there
/// stops it; then the program goes home.
#[tokio::test]
async fn windows_a_game_under_desktop_is_never_pulled_from_under() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "win:0x1002".into(),
        })
        .await
        .unwrap();
    assert_eq!(count(&h, "move win:0x1002 PYRO-1"), 1);
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.host.poll_status().await;
    assert_eq!(count(&h, "restore"), 0, "{:?}", h.fake.log());
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0, "Desktop kept");
    assert_eq!(count(&h, "restore"), 0);
    let off = h.host.ui_state().await.unwrap().screens_off_for.unwrap();
    assert!(
        off.contains("steam_app_808910") || off.contains("Racer"),
        "{off}"
    );
    // The hotkey stays for the dark desk, and a press stops (no dialog with no stream)
    let spec = h.fake.state.lock().unwrap().shortcut.clone().unwrap();
    assert!(spec.exclusive && spec.no_stream);
    assert!(h.fake.press_shortcut());
    for _ in 0..50 {
        if h.engine.state.lock().unwrap().closes > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
    // No app: the display is gone, the program comes home, the hotkey goes
    h.host.poll_status().await;
    assert_eq!(count(&h, "restore win:0x1002"), 1, "{:?}", h.fake.log());
    assert_eq!(h.host.ui_state().await.unwrap().screens_off_for, None);
    assert_eq!(input_log(&h).last().unwrap(), "shortcut off");
}

/// H1: a full-screen foreground game (started from the desktop stream, not by the Host)
/// keeps Desktop too.
#[tokio::test]
async fn windows_a_fullscreen_game_keeps_desktop() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.fake.state.lock().unwrap().foreground_fullscreen = Some("eldenring".into());
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("eldenring")
    );
}

/// H3: the PC's screens being off comes from the engine (no stream, an app running), so a
/// Host started after the stream says it too and Stop works.
#[tokio::test]
async fn windows_screens_off_is_read_from_the_engine() {
    let h = windows_harness(false).await;
    h.engine.state.lock().unwrap().app_without_stream = Some("Steam Big Picture".into());
    h.host.poll_status().await;
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("Steam Big Picture")
    );
    // Linux's "End for everyone" is unchanged: no stream, nothing to end
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    assert!(h.host.quit().await.is_err());
}

// ---------------------------------------------------------------- Windows review, round 2

/// M-a + M-b: a game started from the Desktop stream (alt-tabbed, not in front) keeps
/// Desktop past the grace; once it exits, Desktop is quit. Steam's running game likewise.
#[tokio::test]
async fn windows_desktop_waits_for_programs_started_from_its_stream() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.fake.state.lock().unwrap().started_programs = vec![RunningProgram {
        pid: 77,
        name: "eldenring".into(),
        started: None,
    }];
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().closes,
        0,
        "kept for the game"
    );
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("eldenring")
    );
    // Only whether it runs is checked from now on (no new programs looked for)
    h.fake.state.lock().unwrap().started_programs.clear();
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    h.fake.state.lock().unwrap().exited_pids = vec![77];
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().closes,
        1,
        "quit once it ended"
    );

    // Steam's game
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.fake.state.lock().unwrap().steam_running = true;
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("A Steam game")
    );
    h.fake.state.lock().unwrap().steam_running = false;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

/// M-b: the foreground game that kept Desktop exits: Desktop is quit.
#[tokio::test]
async fn windows_a_kept_desktop_goes_when_the_game_quits() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.fake.state.lock().unwrap().foreground_fullscreen = Some("eldenring".into());
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    h.fake.state.lock().unwrap().exited_pids = vec![4242];
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

/// M-c: a Host that starts while Desktop runs with no stream: the screens read as off, the
/// hotkey is there (two presses stop), and after the grace Desktop is quit.
#[tokio::test]
async fn windows_desktop_found_at_start_gets_its_grace() {
    let h = windows_harness(false).await;
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.host.poll_status().await;
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("Desktop")
    );
    let spec = h.fake.state.lock().unwrap().shortcut.clone().unwrap();
    assert!(spec.exclusive && spec.no_stream);
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

/// After a restart the saved panel wins over a saved stream size (the TV may launch another
/// size this time); this run's report still prefers its stream.
#[tokio::test]
async fn a_saved_panel_wins_over_a_saved_stream_size() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let saved: pyrovision_host_core::model::ClientDisplay = serde_json::from_value(json!({
        "panel": {"width": 3840, "height": 2160, "refresh": 60.0},
        "stream": {"width": 1920, "height": 1080, "fps": 60}}))
    .unwrap();
    h.host
        .store()
        .update(|c| c.devices[0].display = Some(saved))
        .unwrap();
    h.post(
        &token,
        "/v1/sources/select",
        json!({"kind": "program", "id": "win:0x1002"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(
        count(&h, "create_virtual 3840x2160@120"),
        1,
        "{:?}",
        h.fake.log()
    );
}

// ---------------------------------------------------------------- Windows review, round 3

fn program(pid: u32, name: &str) -> RunningProgram {
    RunningProgram {
        pid,
        name: name.into(),
        started: None,
    }
}

async fn desktop_left_running(h: &Harness) {
    windows_stream_on(h).await;
    h.engine.set_streaming(false);
    h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
    h.host.poll_status().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    h.host.poll_status().await;
}

/// Owner decision 2026-11-01: only game-like programs keep the PC's screens off; a browser
/// opened from the TV doesn't.
#[tokio::test]
async fn windows_a_browser_does_not_keep_the_screens_off() {
    let h = windows_harness(false).await;
    {
        let mut st = h.fake.state.lock().unwrap();
        st.started_programs = vec![program(80, "firefox")];
        st.not_game_like = vec![80];
    }
    desktop_left_running(&h).await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

/// M3: a launcher that hands off to the game and exits doesn't end the wait: the full test
/// runs again and finds the game; once the game ends too, Desktop is quit.
#[tokio::test]
async fn windows_a_launcher_handing_off_keeps_desktop() {
    let h = windows_harness(false).await;
    h.fake.state.lock().unwrap().started_programs = vec![program(77, "launcher")];
    desktop_left_running(&h).await;
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    {
        let mut st = h.fake.state.lock().unwrap();
        st.started_programs = vec![program(78, "game")];
        st.exited_pids = vec![77];
    }
    h.host.poll_status().await;
    assert_eq!(
        h.engine.state.lock().unwrap().closes,
        0,
        "the game keeps it"
    );
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("game")
    );
    {
        let mut st = h.fake.state.lock().unwrap();
        st.started_programs.clear();
        st.exited_pids = vec![77, 78];
    }
    h.host.poll_status().await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

/// M2: the Desktop stream's start is saved; a stream already running at the Host's first
/// tick doesn't get the Host's start time.
#[tokio::test]
async fn windows_the_desktop_streams_start_is_kept() {
    let h = windows_harness(false).await;
    let file = h.state_dir.join("desktop-since.json");
    h.host.poll_status().await;
    windows_stream_on(&h).await;
    assert!(file.exists());
    // The app ends: forgotten
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(!file.exists());

    let h = windows_harness(false).await;
    let file = h.state_dir.join("desktop-since.json");
    windows_stream_on(&h).await;
    assert!(!file.exists(), "started before the Host: unknown");
}

/// Round 4: a browser in full screen (a video from the TV) fills the screen like a game but
/// is on the non-game list; a game next to it still keeps Desktop.
#[tokio::test]
async fn windows_a_fullscreen_browser_is_never_a_game() {
    let h = windows_harness(false).await;
    h.fake.state.lock().unwrap().started_programs =
        vec![program(81, "msedge"), program(82, "Discord.exe")];
    desktop_left_running(&h).await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);

    let h = windows_harness(false).await;
    h.fake.state.lock().unwrap().started_programs =
        vec![program(81, "chrome"), program(83, "eldenring")];
    desktop_left_running(&h).await;
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    assert_eq!(
        h.host.ui_state().await.unwrap().screens_off_for.as_deref(),
        Some("eldenring")
    );
}

/// Since 2026-11-04 Keep-on's display is the primary, so programs land on it: only a game-like
/// one keeps Desktop. Any other window on it must not keep the desk's primary on a display
/// nobody sees.
#[tokio::test]
async fn windows_keep_on_keeps_desktop_only_for_a_game_like_window_on_the_tv() {
    for (game_like, closes) in [(true, 0), (false, 1)] {
        let h = windows_harness(true).await;
        windows_stream_on(&h).await;
        h.host
            .select(SourceRef {
                kind: SourceKind::Program,
                id: "win:0x1002".into(),
            })
            .await
            .unwrap();
        if !game_like {
            h.fake.state.lock().unwrap().not_game_like = vec![1000];
        }
        h.engine.set_streaming(false);
        h.engine.state.lock().unwrap().app_without_stream = Some("Desktop".into());
        h.host.poll_status().await;
        tokio::time::sleep(Duration::from_millis(350)).await;
        h.host.poll_status().await;
        assert_eq!(
            h.engine.state.lock().unwrap().closes,
            closes,
            "game-like: {game_like}"
        );
    }
}

// ------------------------------------------------- a program stream's keyboard (2026-11-14)
// (virtual-display-default.md §2.2: a program the Host puts on the screen gets the focus and
// the pointer at its first stream, not again on a reconnect)

fn pick(id: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::Program,
        id: id.into(),
    }
}

/// The focus and pointer calls in the log from `from` on.
fn focus_calls(h: &Harness, from: usize) -> Vec<String> {
    h.fake.log()[from..]
        .iter()
        .filter(|l| l.starts_with("focus-window") || l.starts_with("warp"))
        .cloned()
        .collect()
}

/// A program picked before the stream: one focus and one warp, at the stream's start and
/// after the move and the fullscreen. The TV's quick reconnect shows it again without either.
#[tokio::test]
async fn a_picked_program_gets_the_keyboard_at_its_first_stream_only() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    let start = h.fake.log().len();
    h.host.select(pick("win:0x1002")).await.unwrap();
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
    stream_on(&h).await;
    assert_eq!(
        focus_calls(&h, start),
        vec!["focus-window win:0x1002", "warp PYRO-1"],
        "{:?}",
        h.fake.log()
    );
    let log = h.fake.log();
    let at = |p: &str| log.iter().position(|l| l == p).unwrap();
    assert!(at("move win:0x1002 PYRO-1") < at("fullscreen win:0x1002 true"));
    assert!(at("fullscreen win:0x1002 true") < at("focus-window win:0x1002"));
    assert!(at("focus-window win:0x1002") < at("warp PYRO-1"));
    let focused = monitor(&h, "PYRO-1").unwrap();
    assert!(focused.focused);

    // The step-down: the stream ends and starts again with the program still there
    let again = h.fake.log().len();
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host
        .display_prepare(prepare(1280, 720, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    assert_eq!(h.host.status().await.source, Some(pick("win:0x1002")));
    assert!(focus_calls(&h, again).is_empty(), "{:?}", h.fake.log());
}

/// Picked while a stream runs: the program gets the keyboard at once; a switch to another
/// program gives it to the new one; a second device joining, or the same program picked
/// again, changes nothing.
#[tokio::test]
async fn a_program_picked_mid_stream_gets_the_keyboard_once() {
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let start = h.fake.log().len();
    h.host.select(pick("win:0x1002")).await.unwrap();
    assert_eq!(
        focus_calls(&h, start),
        vec!["focus-window win:0x1002", "warp PYRO-1"],
        "{:?}",
        h.fake.log()
    );

    let next = h.fake.log().len();
    h.host.select(pick("win:0x1003")).await.unwrap();
    assert_eq!(
        focus_calls(&h, next),
        vec!["focus-window win:0x1003", "warp PYRO-1"],
        "{:?}",
        h.fake.log()
    );

    // A second device joins the running stream and picks what it shows
    let joined = h.fake.log().len();
    h.engine.set_sessions(vec![
        MockSession::new(
            "uuid-tv",
            "Living room Fire TV",
            "192.0.2.238",
            "hevc",
            1080,
            4.0,
        ),
        MockSession::new("uuid-laptop", "Laptop", "192.0.2.50", "hevc", 1080, 4.0),
    ]);
    h.engine.state.lock().unwrap().display = "PYRO-1".into();
    h.host.poll_status().await;
    h.host
        .select_for(pick("win:0x1003"), Some("uuid-laptop".into()))
        .await
        .unwrap();
    assert!(focus_calls(&h, joined).is_empty(), "{:?}", h.fake.log());
}

/// Sent home with the screen, then picked again: a new placement, so its next first stream
/// focuses it again.
#[tokio::test]
async fn a_program_sent_home_and_picked_again_gets_the_keyboard_again() {
    let h = Harness::new().await;
    h.host.poll_status().await;
    let start = h.fake.log().len();
    h.host.select(pick("win:0x1002")).await.unwrap();
    stream_on(&h).await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.host.display_release("").await.unwrap();
    assert!(monitor(&h, "PYRO-1").is_none(), "{:?}", h.fake.log());
    let home = h.fake.log().len();
    assert_eq!(
        focus_calls(&h, start)
            .iter()
            .filter(|l| l.starts_with("focus-window"))
            .count(),
        1
    );

    h.host.select(pick("win:0x1002")).await.unwrap();
    assert!(focus_calls(&h, home).is_empty());
    stream_on(&h).await;
    assert_eq!(
        focus_calls(&h, home),
        vec!["focus-window win:0x1002", "warp PYRO-1"],
        "{:?}",
        h.fake.log()
    );
}

/// A Host restarted with a program on the screen (from the state file): nothing is owed, so
/// the program picked again mid-stream gets no focus.
#[tokio::test]
async fn a_restarted_host_owes_no_focus() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-vd-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    let state = VdState {
        outputs: vec!["PYRO-1".into()],
        mode: Some(pyrovision_host_core::model::Mode::new(1920, 1080, 120)),
        desktop: false,
        client_uuid: None,
        client_name: "Fire TV".into(),
        workspace: None,
        windows: [(
            "win:0x1003".to_string(),
            pyrovision_host_core::model::Placement {
                monitor: "DP-2".into(),
                workspace: "2".into(),
                fullscreen: false,
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        )]
        .into_iter()
        .collect(),
    };
    vdisplay::save(&dir, &state).unwrap();
    let d = dir.clone();
    let h = Harness::with(move |o| o.state_dir = Some(d)).await;
    {
        let p = h.fake.platform();
        p.outputs
            .create_virtual(pyrovision_host_core::model::Mode::new(1920, 1080, 120))
            .unwrap();
        p.windows.move_to_output("win:0x1003", "PYRO-1").unwrap();
        p.windows.set_fullscreen("win:0x1003", true).unwrap();
    }
    let start = h.fake.log().len();
    stream_on(&h).await;
    h.host.select(pick("win:0x1003")).await.unwrap();
    assert_eq!(h.host.status().await.source, Some(pick("win:0x1003")));
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
    let _ = std::fs::remove_dir_all(dir);
}

/// Windows: the engine's display; a program stream doesn't focus or move the pointer (as
/// before).
#[tokio::test]
async fn windows_a_program_stream_moves_no_focus() {
    let h = windows_harness(false).await;
    windows_stream_on(&h).await;
    let start = h.fake.log().len();
    h.host.select(pick("win:0x1002")).await.unwrap();
    assert!(h.fake.log()[start..].contains(&"move win:0x1002 PYRO-1".to_string()));
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
}

// ------------------------------------------------- the TV asks for the keyboard (link v1.13)
// (`POST /v1/session/focus`: "current" gives the TV display the pointer and the focus, and
// the program the Host put there; "next" moves the focus to the next window there)

/// `POST /v1/session/focus` with `window`: the status and the body.
async fn focus(h: &Harness, token: &str, window: &str) -> (u16, Value) {
    let r = h
        .post(token, "/v1/session/focus", json!({ "window": window }))
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.json().await.unwrap())
}

/// A window of the test's own on the TV display (as `move_to_output` puts one there).
fn tv_window(h: &Harness, id: &str, title: &str) {
    h.fake.add_window(pyrovision_host_core::model::Window {
        id: id.into(),
        title: title.into(),
        app: "foot".into(),
        monitor: "PYRO-1".into(),
        workspace: "PYRO-1-ws".into(),
        pid: 1000,
        width: 1280,
        height: 720,
        ..Default::default()
    });
}

/// A paired TV streaming the program `win:0x1002` (Racer), which the pick focused.
async fn program_stream(h: &Harness) -> String {
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.host.select(pick("win:0x1002")).await.unwrap();
    assert_eq!(
        h.fake.state.lock().unwrap().focused_window.as_deref(),
        Some("win:0x1002")
    );
    token
}

#[tokio::test]
async fn focus_current_gives_the_program_the_keyboard() {
    let h = Harness::new().await;
    let token = program_stream(&h).await;
    let (start, inputs) = (h.fake.log().len(), input_log(&h).len());
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v,
        json!({"focused": "Star Wars Episode I: Racer", "windows": 1})
    );
    let pointer = input_log(&h)[inputs..].to_vec();
    assert_eq!(pointer.len(), 1, "{pointer:?}");
    assert!(pointer[0].starts_with("pointer tv"), "{pointer:?}");
    assert_eq!(
        focus_calls(&h, start),
        vec!["focus-window win:0x1002"],
        "{:?}",
        h.fake.log()
    );
}

#[tokio::test]
async fn focus_current_on_a_desktop_stream_moves_only_the_pointer() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.host
        .display_prepare(prepare(1920, 1080, 60))
        .await
        .unwrap();
    stream_on(&h).await;
    let (start, inputs) = (h.fake.log().len(), input_log(&h).len());
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 200, "{v}");
    // The fake's pointer move doesn't focus a window
    assert_eq!(v["focused"], "");
    assert!(v["windows"].is_u64());
    let pointer = input_log(&h)[inputs..].to_vec();
    assert_eq!(pointer.len(), 1, "{pointer:?}");
    assert!(pointer[0].starts_with("pointer tv"), "{pointer:?}");
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
}

/// The TV asks before the Host saw its stream start: the focus the program was owed is paid
/// by the ask, and the stream start doesn't focus it a second time.
#[tokio::test]
async fn focus_current_pays_an_owed_first_stream_focus() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.host.poll_status().await;
    let start = h.fake.log().len();
    h.host.select(pick("win:0x1002")).await.unwrap();
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
    // The engine streams; the Host hasn't polled yet
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().display = "PYRO-1".into();
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(focus_calls(&h, start), vec!["focus-window win:0x1002"]);
    h.host.poll_status().await;
    assert_eq!(h.host.status().await.source, Some(pick("win:0x1002")));
    assert_eq!(
        focus_calls(&h, start),
        vec!["focus-window win:0x1002"],
        "{:?}",
        h.fake.log()
    );
}

#[tokio::test]
async fn focus_next_cycles_the_tv_displays_windows() {
    let h = Harness::new().await;
    let token = program_stream(&h).await;
    tv_window(&h, "win:0x2001", "Two");
    tv_window(&h, "win:0x2002", "Three");
    for (id, title) in [
        ("win:0x2001", "Two"),
        ("win:0x2002", "Three"),
        ("win:0x1002", "Star Wars Episode I: Racer"),
    ] {
        let start = h.fake.log().len();
        let (status, v) = focus(&h, &token, "next").await;
        assert_eq!(status, 200, "{v}");
        assert_eq!(v, json!({"focused": title, "windows": 3}));
        // The pointer first, so a pointer-follows-focus setting can't undo the focus
        assert_eq!(
            focus_calls(&h, start),
            vec!["warp PYRO-1".to_string(), format!("focus-window {id}")]
        );
    }
}

#[tokio::test]
async fn focus_next_with_one_window_or_none() {
    let h = Harness::new().await;
    let token = program_stream(&h).await;
    // One, already focused: nothing new is focused
    let start = h.fake.log().len();
    let (status, v) = focus(&h, &token, "next").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v,
        json!({"focused": "Star Wars Episode I: Racer", "windows": 1})
    );
    assert_eq!(focus_calls(&h, start), vec!["warp PYRO-1"]);
    // One, with the focus at the desk: it gets the focus
    h.fake.state.lock().unwrap().focused_window = Some("win:0x1003".into());
    let start = h.fake.log().len();
    let (status, v) = focus(&h, &token, "next").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v,
        json!({"focused": "Star Wars Episode I: Racer", "windows": 1})
    );
    assert_eq!(
        focus_calls(&h, start),
        vec!["warp PYRO-1", "focus-window win:0x1002"]
    );
    // None (the program closed): nothing at all
    h.fake.remove_window("win:0x1002");
    let start = h.fake.log().len();
    let (status, v) = focus(&h, &token, "next").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v, json!({"focused": "", "windows": 0}));
    assert_eq!(h.fake.log().len(), start, "{:?}", h.fake.log());
}

#[tokio::test]
async fn focus_next_from_a_desk_window_starts_at_the_first() {
    let h = Harness::new().await;
    let token = program_stream(&h).await;
    tv_window(&h, "win:0x2001", "Two");
    tv_window(&h, "win:0x2002", "Three");
    // Firefox on DP-2 has the focus
    h.fake.state.lock().unwrap().focused_window = Some("win:0x1003".into());
    let start = h.fake.log().len();
    let (status, v) = focus(&h, &token, "next").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v,
        json!({"focused": "Star Wars Episode I: Racer", "windows": 3})
    );
    assert_eq!(
        focus_calls(&h, start),
        vec!["warp PYRO-1", "focus-window win:0x1002"]
    );
}

/// A stream of a real monitor: no TV display. A `conflict`, never a 404 (a TV takes a 404 as
/// "this Host can't" and stops offering the route).
#[tokio::test]
async fn focus_without_a_tv_display_is_a_conflict() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_none());
    for window in ["current", "next"] {
        let (status, v) = focus(&h, &token, window).await;
        assert_eq!(status, 409, "{window}: {v}");
        assert_eq!(
            v,
            json!({"error": "conflict", "message": "There's no TV display right now"}),
            "{window}"
        );
    }
}

/// The TV display exists but the stream shows a monitor at the desk ("Monitor 2"): a
/// `conflict` that says so, and neither the pointer nor the focus moves (they would go to a
/// display the device isn't showing). Back on the screen, the route works again.
#[tokio::test]
async fn focus_while_a_desk_monitor_is_shown_is_a_conflict() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let r = h
        .post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    tv_window(&h, "win:0x2001", "Two");
    h.host
        .select(SourceRef {
            kind: SourceKind::Display,
            id: GIGA_ID.into(),
        })
        .await
        .unwrap();
    h.host.poll_status().await;
    assert!(monitor(&h, "PYRO-1").is_some());
    let (start, inputs) = (h.fake.log().len(), input_log(&h).len());
    for window in ["current", "next"] {
        let (status, v) = focus(&h, &token, window).await;
        assert_eq!(status, 409, "{window}: {v}");
        assert_eq!(
            v,
            json!({
                "error": "conflict",
                "message": "The stream shows a monitor at the desk, not the TV display"
            }),
            "{window}"
        );
    }
    assert!(focus_calls(&h, start).is_empty(), "{:?}", h.fake.log());
    assert_eq!(input_log(&h)[inputs..], [] as [String; 0]);

    h.post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    h.host.poll_status().await;
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 200, "{v}");
}

/// Windows (the engine's display): not supported yet, 404, and nothing happens.
#[tokio::test]
async fn focus_on_windows_is_not_found() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.fake.state.lock().unwrap().engine_makes_virtual = true;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    let (log, inputs) = (h.fake.log(), input_log(&h));
    for window in ["current", "next"] {
        let (status, v) = focus(&h, &token, window).await;
        assert_eq!(status, 404, "{window}: {v}");
        assert_eq!(v["error"], "not_found", "{window}");
    }
    assert_eq!(h.fake.log(), log);
    assert_eq!(input_log(&h), inputs);
}

/// A focus that fails is the answer: the user asked for exactly that. Never a 404.
#[tokio::test]
async fn focus_that_fails_is_the_answer() {
    let h = Harness::new().await;
    let token = program_stream(&h).await;
    tv_window(&h, "win:0x2001", "Two");
    h.fake.state.lock().unwrap().focus_window_error = Some("focus refused".into());
    let inputs = input_log(&h).len();
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 500, "{v}");
    assert_eq!(v["error"], "internal");
    // The pointer went to the TV first
    assert_eq!(input_log(&h).len(), inputs + 1);
    let start = h.fake.log().len();
    let (status, v) = focus(&h, &token, "next").await;
    assert_eq!(status, 500, "{v}");
    assert_eq!(v["error"], "internal");
    assert_eq!(focus_calls(&h, start), vec!["warp PYRO-1"]);
    // The program closed behind the Host's back: its "No such window" is a conflict
    h.fake.state.lock().unwrap().focus_window_error = None;
    h.fake.remove_window("win:0x1002");
    let (status, v) = focus(&h, &token, "current").await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["error"], "conflict");
}

/// GNOME and KDE (for now): the engine streams a desk monitor as it is. `display prepare` is
/// refused at once unless the device is set to one connected PC monitor (then that monitor's
/// name, at once), so the engine streams its `output_name` without waiting; nothing is woken,
/// made or moved, and the window hides the screen choices and Programs.
#[tokio::test]
async fn a_desk_only_desktop_refuses_prepare_at_once() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().desk_only = true;
    let ui = h.host.ui_state().await.unwrap();
    assert!(!ui.makes_screen && !ui.manages_windows);
    for policy in [
        ScreenPolicy::Match,
        ScreenPolicy::Monitor,
        ScreenPolicy::Fixed,
    ] {
        h.host
            .set_stream_screen(StreamScreen {
                policy,
                ..Default::default()
            })
            .await
            .unwrap();
        let t = std::time::Instant::now();
        let e = h
            .host
            .display_prepare(prepare(1920, 1080, 60))
            .await
            .unwrap_err();
        assert!(t.elapsed() < Duration::from_millis(500), "{policy:?}");
        assert!(e.message.contains("PC monitor"), "{}", e.message);
    }
    assert!(h.fake.log().is_empty(), "{:?}", h.fake.log());
    assert!(state_file(&h).is_none());
    // Set to one PC monitor (GNOME's names are the portal's, P1.9): its name, at once, with
    // nothing woken, made or moved; one that isn't connected is refused at once
    for (monitor, want) in [(GIGA_ID, Some("DP-2")), ("edid:XXX:gone:1", None)] {
        h.host
            .set_stream_screen(StreamScreen {
                policy: ScreenPolicy::Monitor,
                monitor: Some(monitor.into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let t = std::time::Instant::now();
        let got = h.host.display_prepare(prepare(1920, 1080, 60)).await;
        assert!(t.elapsed() < Duration::from_millis(500), "{monitor}");
        match want {
            Some(name) => assert_eq!(got.unwrap(), name),
            None => assert!(got.unwrap_err().message.contains("PC monitor")),
        }
    }
    assert!(h.fake.log().is_empty(), "{:?}", h.fake.log());
    assert!(state_file(&h).is_none());
    // Hyprland's adapter: both on
    h.fake.state.lock().unwrap().desk_only = false;
    let ui = h.host.ui_state().await.unwrap();
    assert!(ui.makes_screen && ui.manages_windows);
}

/// GNOME and KDE (for now): a device is told it gets a PC monitor (`screen.policy` `monitor`,
/// no mode) in its status and its sources, whatever its row or the PC setting stores, so it
/// offers no screen choice the Host would refuse (P1.7 review, low 5).
#[tokio::test]
async fn a_desk_only_desktop_tells_devices_they_get_a_monitor() {
    let h = Harness::new().await;
    let p = h.pair_with("tv", Some(TV_CERT)).await;
    assert_eq!(p["status"], "approved");
    h.host
        .set_device_screen(
            "tv",
            Some(DeviceScreen {
                policy: ScreenPolicy::Fixed,
                monitor: None,
                width: 1280,
                height: 720,
                fps: 30,
            }),
        )
        .await
        .unwrap();
    let seen = |h: &Harness| {
        let host = h.host.clone();
        async move {
            let st = host.status().await;
            let base = st.screen.clone().unwrap();
            let dev = host.status_for_device(&st, "tv", None).screen.unwrap();
            let src = host.sources_for(Some("tv")).await.unwrap().screen;
            (base.policy, dev.policy, dev.mode, src.policy, src.mode)
        }
    };
    // Hyprland: the stored choice, with the fixed mode
    let (_, dev, mode, src, src_mode) = seen(&h).await;
    assert_eq!((dev.as_str(), src.as_str()), ("fixed", "fixed"));
    assert!(mode.is_some() && src_mode.is_some());
    // A desk-only desktop: a PC monitor, no mode
    h.fake.state.lock().unwrap().desk_only = true;
    let (base, dev, mode, src, src_mode) = seen(&h).await;
    assert_eq!(
        (base.as_str(), dev.as_str(), src.as_str()),
        ("monitor", "monitor", "monitor")
    );
    assert_eq!((mode, src_mode), (None, None));
}
