//! How the Host reaches the engine: the key and port in its control file, re-read when the key
//! rotates, and never for another streaming host on the port (fake platform, mock engine).

mod common;

use common::*;
use pyrovision_host_core::engine::{is_not_ours, is_not_reachable, EngineClient, Rechecks};
use pyrovision_host_core::health::HealthCheck;
use pyrovision_host_core::model::Event;
use serde_json::Value;
use std::time::Duration;

fn check<'a>(checks: &'a [HealthCheck], id: &str) -> &'a HealthCheck {
    checks.iter().find(|c| c.id == id).unwrap()
}

fn state(c: &HealthCheck) -> Value {
    serde_json::to_value(c.state).unwrap()
}

const NOT_OURS_START: &str = "Another streaming program holds Pyrovision Engine's port.";

/// How many requests with the key reached the other host.
fn keys_given(h: &Harness) -> usize {
    h.engine
        .state
        .lock()
        .unwrap()
        .foreign_requests
        .iter()
        .filter(|(_, _, with_key)| *with_key)
        .count()
}

/// The calls that carried the key to `path`.
fn calls_to(e: &MockEngine, path: &str) -> usize {
    let s = e.state.lock().unwrap();
    s.calls.iter().filter(|(_, p)| p == path).count()
}

#[tokio::test]
async fn calls_carry_the_key_and_need_no_login() {
    let h = Harness::new().await;
    h.host.engine().displays().await.unwrap();
    h.host
        .engine()
        .update_config(&[("capture".into(), "kms".into())])
        .await
        .unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().config["capture"],
        Value::from("kms")
    );
    // No CSRF token was asked for: the mock has no such route
    assert_eq!(calls_to(&h.engine, "/api/csrf-token"), 0);
    assert_eq!(
        h.host.engine().base_url().as_deref(),
        Some(h.engine.url.as_str())
    );
    let checks = h.host.health().await;
    assert_eq!(state(check(&checks, "engine")), "ok");
    assert!(!checks.iter().any(|c| c.id == "engine_login"));
}

/// The key rotates when the engine restarts: a 401 reads the file again and the call goes
/// once more, so the person never sees it.
#[tokio::test]
async fn a_new_key_is_read_after_a_401_and_the_call_goes_again() {
    let h = Harness::new().await;
    let e = h.engine.client();
    e.displays().await.unwrap();
    let new = "pv-rotated-key";
    h.engine.state.lock().unwrap().key = new.into();
    h.engine.write_control(new, h.engine.port());
    let asks = h.engine.state.lock().unwrap().identity_asks;
    e.config().await.unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().identity_asks,
        asks,
        "same port: no need to ask who answers"
    );
    assert_eq!(calls_to(&h.engine, "/api/config"), 1);

    // A POST goes the same way, and happens once: the 401 refused the first
    let new = "pv-rotated-again";
    h.engine.state.lock().unwrap().key = new.into();
    h.engine.write_control(new, h.engine.port());
    e.switch_display("DP-2").await.unwrap_err();
    h.engine.set_streaming(true);
    e.switch_display("DP-2").await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().switches, ["DP-2"]);
}

/// A stopped engine, then a start: not answering meanwhile, its new key after.
#[tokio::test]
async fn an_engine_that_restarts_is_found_again_with_its_new_key() {
    let h = Harness::new().await;
    let e = h.engine.client();
    e.displays().await.unwrap();
    h.engine.stop().await;
    assert!(is_not_reachable(&e.displays().await.unwrap_err()));
    let rechecks = Rechecks {
        down: Duration::ZERO,
        ..Rechecks::default()
    };
    let e = e.with_rechecks(rechecks);
    h.engine.restart().await;
    e.displays().await.unwrap();
}

/// The key goes only to a port that was asked about: a 401 whose file now names another port
/// asks that port first, and another host there gets nothing.
#[tokio::test]
async fn a_moved_port_is_asked_about_before_the_key_goes() {
    let h = Harness::new().await;
    let other = MockEngine::start().await;
    other.state.lock().unwrap().foreign = true;
    let e = h.engine.client();
    e.displays().await.unwrap();
    // The file says another port and another key, and the old port refuses the old key
    h.engine.refuse_the_key();
    h.engine.write_control("pv-moved-key", other.port());
    let err = e.displays().await.unwrap_err();
    assert!(is_not_ours(&err), "{err:?}");
    let seen = other.state.lock().unwrap().foreign_requests.clone();
    assert_eq!(
        seen,
        [(
            "GET".to_string(),
            "/api/pyrovision/identity".to_string(),
            false
        )],
    );
}

/// No control file, or one that can't be read: the engine isn't answering, and nothing goes
/// anywhere. Once it is there, calls work.
#[tokio::test]
async fn no_usable_control_file_is_not_answering() {
    let h = Harness::new().await;
    let good = std::fs::read(&h.engine.control).unwrap();
    std::fs::remove_file(&h.engine.control).unwrap();
    let rechecks = Rechecks {
        down: Duration::ZERO,
        ..Rechecks::default()
    };
    let e = h.engine.client().with_rechecks(rechecks);
    let err = e.displays().await.unwrap_err();
    assert!(is_not_reachable(&err), "{err:?}");
    assert!(err.message.contains("isn't answering"), "{}", err.message);
    assert_eq!(e.base_url(), None);

    for bad in ["", "{", r#"{"key":"","port":47990}"#, r#"{"key":"x"}"#] {
        std::fs::write(&h.engine.control, bad).unwrap();
        let err = e.displays().await.unwrap_err();
        assert!(is_not_reachable(&err), "{bad}: {err:?}");
    }
    assert_eq!(h.engine.state.lock().unwrap().identity_asks, 0);

    std::fs::write(&h.engine.control, good).unwrap();
    e.displays().await.unwrap();

    // No engine to find a control file for says the same
    let client = EngineClient::new(|| None).unwrap().plain_http();
    assert!(is_not_reachable(&client.displays().await.unwrap_err()));
}

/// The file's key is the wrong one for what answers (a publish that failed, leaving an old
/// file): one attempt, a plain sentence, and Health says it.
#[tokio::test]
async fn a_refused_key_is_reported() {
    let h = Harness::new().await;
    h.engine.refuse_the_key();
    let err = h.host.engine().displays().await.unwrap_err();
    assert!(!is_not_ours(&err) && !is_not_reachable(&err), "{err:?}");
    assert_eq!(
        err.message,
        "Pyrovision Engine refused Pyrovision Host. Restart the engine."
    );
    let checks = h.host.health().await;
    let engine = check(&checks, "engine");
    assert_eq!(state(engine), "fail");
    assert_eq!(engine.detail, err.message);
}

/// Another streaming host on the engine's port (Windows: Apollo, Vibepollo or Sunshine
/// installed beside Pyrovision): the Host asks without its key, sees that it isn't Pyrovision
/// Engine, and then sends it nothing: no key, no pairing, no config. Health says so.
#[tokio::test]
async fn another_streaming_host_on_the_port_is_left_alone() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().foreign = true;

    let checks = h.host.health().await;
    let engine = check(&checks, "engine");
    assert_eq!(state(engine), "fail");
    assert!(engine.blocks_all, "{engine:?}");
    assert!(engine.detail.starts_with(NOT_OURS_START), "{engine:?}");

    let e = h
        .host
        .engine()
        .update_config(&[("capture".into(), "kms".into())])
        .await
        .unwrap_err();
    assert!(is_not_ours(&e));
    // A TV pairs with Pyrovision Host; its certificate doesn't go to the other host
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert!(p["engine"].is_null(), "{p}");

    // It only ever saw the Host's question, without the key (the recorder takes every
    // method and path: a request to a path the mock doesn't route is recorded too)
    let seen = h.engine.state.lock().unwrap().foreign_requests.clone();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|(method, path, with_key)| method == "GET"
            && path == "/api/pyrovision/identity"
            && !with_key),
        "{seen:?}"
    );

    // Our engine back on the port: everything works again
    h.engine.state.lock().unwrap().foreign = false;
    assert_eq!(state(check(&h.host.health().await, "engine")), "ok");
}

/// Another host takes the port while the Host knows the engine as ours. Its own API answers
/// our key with 401 (as Sunshine, Apollo and Vibepollo do): the call that got it asks again at
/// once and reads "another streaming program", so the key went there once, and a key that has
/// stopped working, since it needs our engine gone. After the "ours" answer runs out, calls
/// (concurrent ones too) wait for the question, and the key never goes.
#[tokio::test]
async fn a_port_taken_over_gets_the_key_at_most_once() {
    let h = Harness::new().await;
    // Known as ours (for the default 5 min), then taken over
    let e = h.engine.client();
    e.config().await.unwrap();
    h.engine.state.lock().unwrap().foreign = true;
    let rechecks = Rechecks {
        other: Duration::from_secs(10),
        ..Rechecks::default()
    };
    let e = e.with_rechecks(rechecks);
    let err = e.config().await.unwrap_err();
    assert!(is_not_ours(&err), "named, not a refused key: {err:?}");
    for _ in 0..3 {
        assert!(is_not_ours(&e.config().await.unwrap_err()));
    }
    assert_eq!(keys_given(&h), 1, "only the call that found out");

    // With the "ours" answer run out, concurrent calls ask first, once: the key never goes
    h.engine.state.lock().unwrap().foreign = false;
    let short = Rechecks {
        ours: Duration::from_millis(100),
        ..Rechecks::default()
    };
    let e = h.engine.client().with_rechecks(short);
    e.config().await.unwrap();
    {
        let mut s = h.engine.state.lock().unwrap();
        s.foreign = true;
        s.foreign_requests.clear();
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (a, b) = tokio::join!(e.config(), e.apps());
    assert!(is_not_ours(&a.unwrap_err()));
    assert!(is_not_ours(&b.unwrap_err()));
    assert_eq!(keys_given(&h), 0);
    let seen = h.engine.state.lock().unwrap().foreign_requests.clone();
    assert_eq!(seen.len(), 1, "one question: {seen:?}");
}

/// Nothing answers at the port (Windows: each connection to a closed loopback port waits out a
/// 1 s connect timeout): concurrent calls share one question and its answer, instead of each
/// waiting in turn.
#[tokio::test]
async fn concurrent_calls_to_a_silent_engine_ask_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    // Takes each connection and drops it after 400 ms without a word
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let n = accepted.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            n.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                drop(s);
            });
        }
    });
    let engine = MockEngine::start().await;
    engine.write_control(KEY, port);
    let e = Arc::new(engine.client());
    let started = std::time::Instant::now();
    let calls: Vec<_> = (0..8)
        .map(|_| {
            let e = e.clone();
            tokio::spawn(async move { e.displays().await })
        })
        .collect();
    for c in calls {
        let err = c.await.unwrap().unwrap_err();
        assert!(is_not_reachable(&err), "{err:?}");
    }
    let took = started.elapsed();
    assert_eq!(accepted.load(Ordering::SeqCst), 1, "one question");
    assert!(took < Duration::from_millis(1500), "{took:?}");
    // And for a moment after it, calls don't wait either
    let t = std::time::Instant::now();
    assert!(e.displays().await.is_err());
    assert!(t.elapsed() < Duration::from_millis(100));
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}

/// A freshly installed upstream Sunshine (no login yet) takes the port: it redirects our calls
/// to /welcome instead of answering 401. Recognised on that call, not 5 min later.
#[tokio::test]
async fn a_foreign_hosts_welcome_redirect_asks_who_answers() {
    let h = Harness::new().await;
    let e = h.engine.client();
    e.config().await.unwrap();
    {
        let mut s = h.engine.state.lock().unwrap();
        s.foreign = true;
        s.foreign_welcome = true;
    }
    let err = e.config().await.unwrap_err();
    assert!(is_not_ours(&err), "{err:?}");
}

/// Only our engine answers the question without the key with 401; a host that answers it any
/// other way gets no key, whatever the code.
#[tokio::test]
async fn only_a_401_to_the_question_is_ours() {
    use axum::http::StatusCode;
    use axum::routing::get;
    for code in [
        StatusCode::OK,
        StatusCode::FORBIDDEN,
        StatusCode::BAD_GATEWAY,
    ] {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let app =
            axum::Router::new().route("/api/pyrovision/identity", get(move || async move { code }));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let engine = MockEngine::start().await;
        engine.write_control(KEY, port);
        let err = engine.client().config().await.unwrap_err();
        assert!(is_not_ours(&err), "{code}: {err:?}");
    }
}

/// Our own engine answering 404 to a route an older build doesn't have (`/api/displays`)
/// is asked once and stays ours: the call keeps its own error ("code 404"), and the next
/// calls go through.
#[tokio::test]
async fn our_engines_own_404_keeps_it_ours() {
    let h = Harness::new().await;
    h.engine
        .state
        .lock()
        .unwrap()
        .missing_routes
        .push("/api/displays".into());
    let e = h.engine.client();
    let err = e.displays().await.unwrap_err();
    assert!(!is_not_ours(&err), "{err:?}");
    assert!(err.message.contains("(code 404)"), "{}", err.message);
    e.config().await.unwrap();
}

/// A burst of calls that all get a 401 (our own engine refusing the key) asks who answers
/// once, not once per call, and each keeps "refused".
#[tokio::test]
async fn a_burst_of_401s_asks_once() {
    let h = Harness::new().await;
    h.engine.refuse_the_key();
    let e = h.engine.client();
    e.ensure_ours().await.unwrap();
    let before = h.engine.state.lock().unwrap().identity_asks;
    let (a, b, c, d) = tokio::join!(e.config(), e.clients(), e.config(), e.clients());
    for r in [a.map(|_| ()), b.map(|_| ()), c.map(|_| ()), d.map(|_| ())] {
        let err = r.unwrap_err();
        assert!(!is_not_ours(&err), "{err:?}");
        assert!(err.message.contains("refused"), "{}", err.message);
    }
    let asks = h.engine.state.lock().unwrap().identity_asks - before;
    assert!(asks <= 1, "{asks} questions");
}

/// HACK-1 by itself: on the headless platform every engine writer refuses, or does nothing,
/// before it reaches the engine, also with a platform that says the engine makes the screen
/// (`sync_engine_screen` then stops at "not our engine service"). The mock sees reads only.
#[tokio::test]
async fn a_managed_outside_engine_is_never_written_started_or_restarted() {
    use pyrovision_host_core::platform::headless::{self, ExternalEngine, MANAGED_OUTSIDE};
    use pyrovision_host_core::store::{HostConfig, Store};
    let store = Store::memory(HostConfig {
        host_name: "testpc".into(),
        ..Default::default()
    });
    let h = Harness::with_platform(
        store,
        |_| {},
        |engine, fake| {
            let mut p = headless::platform(ExternalEngine::at(&engine.control).plain_http());
            // Outputs that say the engine makes the screen: only HACK-1 holds sync_engine_screen
            fake.state.lock().unwrap().engine_makes_virtual = true;
            p.outputs = fake.platform().outputs;
            p
        },
    )
    .await;
    let host = &h.host;
    let refused = |what: &str, r: pyrovision_host_core::Result<()>| {
        let e = r.expect_err(what);
        assert_eq!(e.message, MANAGED_OUTSIDE, "{what}");
    };
    refused("restart", host.restart_engine().await);
    refused("start", host.start_engine().await);
    refused("stop", host.stop_engine().await);
    let profile = host.profiles().0[0].id.clone();
    refused("profile", host.apply_profile(&profile).await);
    refused(
        "display hooks",
        host.add_engine_display_hooks("/usr/bin/pyrovision-host")
            .await
            .map(|_| ()),
    );
    for id in [
        "engine",
        "capture",
        "firewall",
        "autostart",
        "screen_share",
        "engine_binary",
        "another",
    ] {
        refused(id, host.run_fix(id).await);
    }
    host.ensure_engine_running().await;
    host.sync_engine_screen().await;
    let s = h.engine.state.lock().unwrap();
    let writes: Vec<_> = s.calls.iter().filter(|(m, _)| m != "GET").collect();
    assert!(writes.is_empty(), "{writes:?}");
}

/// An engine on a raw socket: each connection's first request is answered with keep-alive
/// (401 to the question without the key, else 200 `{}`); a second request on the same
/// connection is read and the connection then closes without a byte, as an engine that
/// restarted (or timed the idle connection out) meanwhile does. Every request with
/// `dropped` in its first line is also read and left without an answer. Returns the port and
/// each request's first line with the connection it came on.
async fn closing_engine(
    dropped: Option<&'static str>,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<(usize, String)>>>) {
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        let mut conn = 0;
        while let Ok((s, _)) = l.accept().await {
            conn += 1;
            let log = log.clone();
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                for nth in 0.. {
                    let (mut first, mut len, mut key) = (String::new(), 0, false);
                    if s.read_line(&mut first).await.unwrap_or(0) == 0 {
                        return;
                    }
                    loop {
                        let mut h = String::new();
                        if s.read_line(&mut h).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let h = h.trim().to_ascii_lowercase();
                        if h.is_empty() {
                            break;
                        }
                        if let Some(v) = h.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap();
                        }
                        key |= h.starts_with("authorization:");
                    }
                    let mut body = vec![0; len];
                    s.read_exact(&mut body).await.unwrap();
                    let first = first.trim().to_string();
                    log.lock().unwrap().push((conn, first.clone()));
                    if nth > 0 || dropped.is_some_and(|d| first.contains(d)) {
                        return;
                    }
                    let (status, body) = if key {
                        ("200 OK", "{}")
                    } else {
                        ("401 Unauthorized", "")
                    };
                    let answer = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
                        body.len()
                    );
                    if s.get_mut().write_all(answer.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, seen)
}

/// The engine closed the connection the last call came back on (it restarted, or timed the
/// idle connection out): the next call doesn't go out on it, so it doesn't fail.
#[tokio::test]
async fn a_call_after_the_engine_closed_the_last_connection_goes_through() {
    let (port, seen) = closing_engine(None).await;
    let engine = MockEngine::start().await;
    engine.write_control(KEY, port);
    let e = engine.client();
    e.session().await.unwrap();
    e.session().await.unwrap();
    let seen = seen.lock().unwrap().clone();
    let lines: Vec<&str> = seen.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(
        lines,
        [
            "GET /api/pyrovision/identity HTTP/1.1",
            "GET /api/session HTTP/1.1",
            "GET /api/session HTTP/1.1",
        ],
        "each call sent once: {seen:?}"
    );
}

/// A write the engine took but never answered is not sent again: the call fails, and the
/// engine saw it once.
#[tokio::test]
async fn an_unanswered_write_is_sent_once() {
    let (port, seen) = closing_engine(Some("POST ")).await;
    let engine = MockEngine::start().await;
    engine.write_control(KEY, port);
    let e = engine.client();
    assert!(e.close_app().await.is_err());
    let seen = seen.lock().unwrap().clone();
    let posts = seen.iter().filter(|(_, l)| l.starts_with("POST ")).count();
    assert_eq!(posts, 1, "{seen:?}");
}

const LINK_IDENTITY: &str = "/api/pyrovision/link-identity";

/// The SPKI hash of the Host's link key now, as the engine is told it.
fn link_spki(h: &Harness) -> String {
    pyrovision_host_core::link_identity::spki_hex(&h.host.link_identity())
}

fn engine_holds(h: &Harness) -> Option<Vec<String>> {
    h.engine.state.lock().unwrap().link_identity.clone()
}

/// Wait until `done`, 5 s at most.
async fn until(what: &str, done: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(std::time::Instant::now() < end, "never: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn link_identity_posted_at_start() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().link_identity_route = true;
    h.host.poll_status().await;
    assert_eq!(engine_holds(&h), Some(vec![link_spki(&h)]));
    // Once per engine start, not every tick
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 1);
}

#[tokio::test]
async fn link_identity_reposted_after_engine_restart() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().link_identity_route = true;
    h.host.poll_status().await;
    // A restart faster than a poll never reads as down: the new key tells it
    h.engine.restart().await;
    assert_eq!(engine_holds(&h), None);
    h.host.poll_status().await;
    assert_eq!(engine_holds(&h), Some(vec![link_spki(&h)]));
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 2);
}

#[tokio::test]
async fn link_identity_reposted_after_reset() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().link_identity_route = true;
    h.host.poll_status().await;
    let before = link_spki(&h);
    h.host.reset_link_identity().unwrap();
    assert_ne!(link_spki(&h), before);
    h.host.poll_status().await;
    assert_eq!(engine_holds(&h), Some(vec![link_spki(&h)]));
}

/// A problem on the engine's side passes: the next tick posts again.
#[tokio::test]
async fn link_identity_retried_after_a_server_error() {
    let h = Harness::new().await;
    {
        let mut s = h.engine.state.lock().unwrap();
        s.link_identity_route = true;
        s.link_identity_status = 500;
    }
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 2);
    h.engine.state.lock().unwrap().link_identity_status = 0;
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 3);
}

/// A request the engine turned down stays turned down until it restarts.
#[tokio::test]
async fn link_identity_refused_is_final_for_the_start() {
    let h = Harness::new().await;
    {
        let mut s = h.engine.state.lock().unwrap();
        s.link_identity_route = true;
        s.link_identity_status = 400;
    }
    h.host.poll_status().await;
    h.host.poll_status().await;
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 1);
    h.engine.restart().await;
    h.host.poll_status().await;
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 2);
}

/// The post of a new key fails after the engine took it, then the old key is restored: the
/// engine is told the old key again.
#[tokio::test]
async fn link_identity_reposted_when_a_failed_post_landed() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-link-restore-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let json = dir.join("host.json");
    let key = dir.join(pyrovision_host_core::link_identity::KEY_FILE);
    let store = pyrovision_host_core::store::Store::open(&json)
        .unwrap()
        .without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    h.engine.state.lock().unwrap().link_identity_route = true;
    h.host.poll_status().await;
    let old = link_spki(&h);
    let old_key = std::fs::read(&key).unwrap();
    let mut old_json: Value = serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
    h.host.reset_link_identity().unwrap();
    h.engine.state.lock().unwrap().link_identity_status = 500;
    h.host.poll_status().await;
    assert_eq!(engine_holds(&h), Some(vec![link_spki(&h)]));
    h.engine.state.lock().unwrap().link_identity_status = 0;
    // The restore: other settings (another id) with the old key
    old_json["host_id"] = "11111111-2222-4333-8444-555555555555".into();
    std::fs::write(&key, old_key).unwrap();
    std::fs::write(&json, serde_json::to_vec(&old_json).unwrap()).unwrap();
    assert!(h.host.store().adopt_restored());
    assert_eq!(link_spki(&h), old);
    h.host.poll_status().await;
    assert_eq!(engine_holds(&h), Some(vec![old]));
}

/// The route takes the post and doesn't answer: the status event and the next ticks don't wait
/// for it, and one post runs at a time.
#[tokio::test]
async fn a_hung_link_identity_post_holds_no_status() {
    let h = Harness::new().await;
    {
        let mut s = h.engine.state.lock().unwrap();
        s.link_identity_route = true;
        s.link_identity_delay = Duration::from_secs(4);
    }
    let mut events = h.host.subscribe();
    let began = std::time::Instant::now();
    let run = tokio::spawn(h.host.clone().run());
    until("the post is sent", || {
        calls_to(&h.engine, LINK_IDENTITY) == 1
    })
    .await;
    let event = async { while !matches!(events.recv().await.unwrap(), Event::Status(_)) {} };
    tokio::time::timeout(Duration::from_secs(2), event)
        .await
        .expect("the status event");
    let ticks = calls_to(&h.engine, "/api/session");
    until("more ticks", || {
        calls_to(&h.engine, "/api/session") > ticks + 1
    })
    .await;
    h.host.poll_status().await;
    assert!(began.elapsed() < Duration::from_secs(4));
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 1);
    run.abort();
}

/// A reset reaches the engine at once, not at the next idle tick, also when it comes while an
/// earlier post is under way.
#[tokio::test]
async fn a_reset_wakes_the_poll() {
    for delay in [Duration::ZERO, Duration::from_millis(500)] {
        let slow = Duration::from_secs(600);
        let h = Harness::with(|o| {
            o.status_interval = slow;
            o.sources_interval = slow;
            o.idle_status_interval = slow;
            o.idle_sources_interval = slow;
        })
        .await;
        {
            let mut s = h.engine.state.lock().unwrap();
            s.link_identity_route = true;
            s.link_identity_delay = delay;
        }
        let run = tokio::spawn(h.host.clone().run());
        let first = link_spki(&h);
        until("the first key", || {
            engine_holds(&h) == Some(vec![first.clone()])
        })
        .await;
        h.host.reset_link_identity().unwrap();
        let now = link_spki(&h);
        until("the new key", || {
            engine_holds(&h) == Some(vec![now.clone()])
        })
        .await;
        run.abort();
    }
}

/// This binary's host.log: the first install wins, so every test that reads it shares one.
fn host_log() -> std::path::PathBuf {
    static LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let log = LOG
        .get_or_init(|| {
            let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
                "pv-engine-control-{}",
                pyrovision_host_core::store::random_uuid()
            ));
            std::fs::create_dir_all(&d).unwrap();
            d.join("host.log")
        })
        .clone();
    pyrovision_host_core::hostlog::install_file(log.clone());
    log
}

#[tokio::test]
async fn engine_without_route_logs_once() {
    let log = host_log();
    let h = Harness::new().await;
    for _ in 0..3 {
        h.host.poll_status().await;
    }
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 1);
    h.engine.restart().await;
    for _ in 0..3 {
        h.host.poll_status().await;
    }
    assert_eq!(calls_to(&h.engine, LINK_IDENTITY), 2);
    let ours = format!("127.0.0.1:{} has no link-identity route", h.engine.port());
    let text = pyrovision_host_core::hostlog::read_existing(&log).unwrap_or_default();
    assert_eq!(
        text.lines().filter(|l| l.contains(&ours)).count(),
        2,
        "{text}"
    );
}

#[tokio::test]
async fn post_link_identity_replaces_the_list() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().link_identity_route = true;
    let e = h.engine.client();
    let a = "a".repeat(64);
    e.post_link_identity(std::slice::from_ref(&a))
        .await
        .unwrap();
    assert_eq!(engine_holds(&h), Some(vec![a]));
    e.post_link_identity(&[]).await.unwrap();
    assert_eq!(engine_holds(&h), Some(vec![]));
}
