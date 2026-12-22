//! The headless Host's one "Desktop" display against the mock engine: what `/v1/sources`
//! lists, that a select of it never reaches the engine, what status says while streaming,
//! and the refusals (`kind: screen`, focus, programs, apps).

mod common;

use common::*;
use pyrovision_host_core::error::Code;
use pyrovision_host_core::host::FocusTarget;
use pyrovision_host_core::model::{Event, SourceKind, SourceRef};
use pyrovision_host_core::platform::headless::{self, ExternalEngine, ScreenSize};
use pyrovision_host_core::store::{HostConfig, ScreenPolicy, Store, StreamScreen};
use std::time::{Duration, Instant};

/// The one display's id: a TV remembers its tile by it, so it must never change.
const DESKTOP_ID: &str = "edid::PC monitor:@screen";

fn memory_store() -> Store {
    Store::memory(HostConfig {
        host_name: "testpc".into(),
        ..Default::default()
    })
}

async fn headless_host(store: Store, screen: Option<ScreenSize>) -> Harness {
    Harness::with_platform(
        store,
        |_| {},
        move |engine, _| {
            headless::platform_with_screen(ExternalEngine::at(&engine.control).plain_http(), screen)
        },
    )
    .await
}

fn desktop() -> SourceRef {
    SourceRef {
        kind: SourceKind::Display,
        id: DESKTOP_ID.into(),
    }
}

/// The engine requests that weren't a GET, apart from the link key (memory only in the
/// engine, no setting).
fn writes(h: &Harness) -> Vec<(String, String)> {
    let s = h.engine.state.lock().unwrap();
    s.calls
        .iter()
        .filter(|(m, p)| m != "GET" && p != "/api/pyrovision/link-identity")
        .cloned()
        .collect()
}

#[tokio::test]
async fn one_desktop_display_with_the_size_given() {
    let size = headless::parse_screen("2560x1440@59.94");
    let h = headless_host(memory_store(), size).await;
    let src = h.host.sources().await.unwrap();
    assert_eq!(src.displays.len(), 1, "{:?}", src.displays);
    let d = &src.displays[0];
    assert_eq!(d.id, DESKTOP_ID);
    assert_eq!(d.name, "Desktop");
    assert_eq!(d.model, "PC monitor");
    assert_eq!(d.connector, "screen");
    assert_eq!((d.width, d.height, d.refresh), (2560, 1440, 59.94));
    assert!(src.programs.is_empty() && src.apps.is_empty());
    // A host that makes no screen: the real monitor as it is, no screen mode
    let v = serde_json::to_value(&src).unwrap();
    assert_eq!(v["screen"]["policy"], "monitor", "{v}");
    assert!(v["screen"]["mode"].is_null(), "{v}");
    // Named by the platform: no "Monitor N" number kept for it
    assert!(h.host.store().read(|c| c.monitor_numbers.is_empty()));
}

#[tokio::test]
async fn without_a_size_the_desktop_is_0x0() {
    let h = headless_host(memory_store(), None).await;
    let d = &h.host.sources().await.unwrap().displays[0];
    assert_eq!(
        (d.name.as_str(), d.width, d.height, d.refresh),
        ("Desktop", 0, 0, 0.0)
    );
}

/// The id is the same on every Host, on the same or a fresh settings file, whatever size.
#[tokio::test]
async fn the_desktop_id_never_changes() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-headless-tile-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("host.json");
    let mut ids = vec![];
    for size in [None, headless::parse_screen("1920x1080@60")] {
        let h = headless_host(Store::open(&path).unwrap(), size).await;
        ids.push(h.host.sources().await.unwrap().displays[0].id.clone());
    }
    for size in [headless::parse_screen("3840x2160"), None] {
        let h = headless_host(memory_store(), size).await;
        ids.push(h.host.sources().await.unwrap().displays[0].id.clone());
    }
    assert_eq!(ids, vec![DESKTOP_ID; 4]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_rename_wins_over_desktop() {
    let h = headless_host(memory_store(), None).await;
    let d = h
        .host
        .rename_display(DESKTOP_ID, "Living room PC")
        .await
        .unwrap();
    assert_eq!(d.name, "Living room PC");
    let src = h.host.sources().await.unwrap();
    assert_eq!(src.displays[0].name, "Living room PC");
    // Cleared: back to the platform's name
    h.host.rename_display(DESKTOP_ID, "").await.unwrap();
    assert_eq!(h.host.sources().await.unwrap().displays[0].name, "Desktop");
}

#[tokio::test]
async fn a_select_while_idle_is_no_session() {
    let h = headless_host(memory_store(), None).await;
    let e = h.host.select(desktop()).await.unwrap_err();
    assert_eq!(e.code, Code::NoSession, "{e:?}");
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

/// Every stream start and reconnect selects it: answered at once, never a switch (which
/// would rebuild the engine's capture), confirmed live once frames flow.
#[tokio::test]
async fn a_select_while_streaming_changes_nothing_in_the_engine() {
    let h = headless_host(memory_store(), None).await;
    h.engine.set_streaming(true);
    let mut rx = h.host.subscribe();
    for _ in 0..2 {
        let t = Instant::now();
        let got = h.host.select(desktop()).await.unwrap();
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert_eq!(got, desktop());
        let live = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
        assert_eq!(
            live,
            Event::SourceChanged {
                source: desktop(),
                live: true
            }
        );
    }
    let switches = h.engine.state.lock().unwrap().switches.clone();
    assert!(switches.is_empty(), "{switches:?}");
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
    let src = h.host.sources().await.unwrap();
    assert!(src.displays[0].active);
    // The stream ends and a new one starts: still nothing written, and the select still works
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert_eq!(h.host.status().await.source, None);
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert_eq!(h.host.select(desktop()).await.unwrap(), desktop());
    let switches = h.engine.state.lock().unwrap().switches.clone();
    assert!(switches.is_empty(), "{switches:?}");
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

/// A TV selects as soon as its stream runs, often before the Host has seen the stream start
/// (which forgets a selection made before it): the display reads active while the stream
/// runs, whichever came first, and not after it.
#[tokio::test]
async fn the_desktop_is_active_while_a_stream_runs() {
    let h = headless_host(memory_store(), None).await;
    let active = |h: &Harness| {
        let host = h.host.clone();
        async move { host.sources().await.unwrap().displays[0].active }
    };
    assert!(!active(&h).await);
    h.engine.set_streaming(true);
    // The select first, then the Host's poll sees the stream start
    h.host.select(desktop()).await.unwrap();
    assert!(active(&h).await);
    h.host.poll_status().await;
    assert!(active(&h).await, "the stream start forgot the display");
    // A stream nobody selected for (a second start without a select) shows it too
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    assert!(!active(&h).await);
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(active(&h).await);
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

/// The engine's session names no display the Host knows: still live once frames flow.
#[tokio::test]
async fn a_select_is_live_whatever_the_engine_calls_its_display() {
    let h = headless_host(memory_store(), None).await;
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().display = String::new();
    let mut rx = h.host.subscribe();
    h.host.select(desktop()).await.unwrap();
    let live = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        live,
        Event::SourceChanged {
            source: desktop(),
            live: true
        }
    );
}

/// Continue with nothing selected: status still names the one display while streaming,
/// though the engine calls it something else ("DP-1" in the mock).
#[tokio::test]
async fn status_shows_the_desktop_while_streaming() {
    let h = headless_host(memory_store(), None).await;
    assert_eq!(h.host.status().await.source, None);
    h.engine.set_streaming(true);
    assert_eq!(h.host.status().await.source, Some(desktop()));
    h.engine.set_streaming(false);
    assert_eq!(h.host.status().await.source, None);
}

#[tokio::test]
async fn the_screen_is_refused_at_once() {
    for streaming in [false, true] {
        let h = headless_host(memory_store(), None).await;
        h.engine.set_streaming(streaming);
        let t = Instant::now();
        let e = h
            .host
            .select(SourceRef {
                kind: SourceKind::Screen,
                id: "screen".into(),
            })
            .await
            .unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        assert!(e.message.contains("one monitor"), "{}", e.message);
        assert!(writes(&h).is_empty(), "{:?}", writes(&h));
        // The display is still there and still the source
        assert_eq!(h.host.sources().await.unwrap().displays.len(), 1);
        if streaming {
            assert_eq!(h.host.status().await.source, Some(desktop()));
        }
    }
}

#[tokio::test]
async fn focus_is_not_found_for_every_target() {
    let h = headless_host(memory_store(), None).await;
    for streaming in [false, true] {
        h.engine.set_streaming(streaming);
        for target in [FocusTarget::Current, FocusTarget::Next] {
            let e = h
                .host
                .focus_for("tv-1", None, target)
                .await
                .expect_err("focus");
            assert_eq!(e.code, Code::NotFound, "{target:?}: {e:?}");
        }
    }
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

#[tokio::test]
async fn programs_and_apps_are_refused_cleanly() {
    let h = headless_host(memory_store(), None).await;
    h.engine.set_streaming(true);
    let e = h
        .host
        .select(SourceRef {
            kind: SourceKind::Program,
            id: "0x1234".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(e.code, Code::NotFound, "{e:?}");
    let e = h
        .host
        .select_app_for("no-such-app", Some("tv-1".into()))
        .await
        .expect_err("app select");
    assert_eq!(e.code, Code::NotFound, "{e:?}");
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

/// Nothing was switched, so new frames aren't needed: a still screen under a capture that
/// sends only on change is live as soon as the engine streams.
#[tokio::test]
async fn a_select_is_live_with_no_new_frames() {
    let h = headless_host(memory_store(), None).await;
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().frames_frozen = true;
    let mut rx = h.host.subscribe();
    h.host.select(desktop()).await.unwrap();
    let live = wait_for(&mut rx, |e| matches!(e, Event::SourceChanged { .. })).await;
    assert_eq!(
        live,
        Event::SourceChanged {
            source: desktop(),
            live: true
        }
    );
}

/// Hidden from the TVs (by hand in host.json): status doesn't name it either.
#[tokio::test]
async fn status_never_names_a_hidden_desktop() {
    let h = headless_host(memory_store(), None).await;
    h.host.set_display_hidden(DESKTOP_ID, true).await.unwrap();
    h.engine.set_streaming(true);
    assert_eq!(h.host.status().await.source, None);
    assert!(h.host.sources().await.unwrap().displays.is_empty());
}

/// The engine is outside the Host's hands: display prepare never hands it a name, also for a
/// device set to the Desktop.
#[tokio::test]
async fn display_prepare_is_refused_whatever_the_setting() {
    let store = Store::memory(HostConfig {
        host_name: "testpc".into(),
        stream_screen: StreamScreen {
            policy: ScreenPolicy::Monitor,
            monitor: Some(DESKTOP_ID.into()),
            ..Default::default()
        },
        ..Default::default()
    });
    let h = headless_host(store, None).await;
    let e = h
        .host
        .display_prepare(pyrovision_host_core::vdisplay::PrepareRequest {
            width: 1920,
            height: 1080,
            refresh_mhz: 60_000,
            ..Default::default()
        })
        .await
        .expect_err("display prepare");
    assert_eq!(e.code, Code::Conflict, "{e:?}");
    assert!(writes(&h).is_empty(), "{:?}", writes(&h));
}

async fn wait_for(
    rx: &mut tokio::sync::broadcast::Receiver<Event>,
    pred: impl Fn(&Event) -> bool,
) -> Event {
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
