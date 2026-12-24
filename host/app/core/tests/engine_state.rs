//! `engine.state` in `GET /v1/status` (link v1.9): running, restarting, stopped or
//! unreachable, from the engine's API and its service's state. The service manager is
//! the fake platform here, and a fake `systemctl` program for the Linux reader.

mod common;

use common::*;
use pyrovision_host_core::platform::{ServicePhase, ServiceRunState};
use pyrovision_host_core::QuitStop;
use serde_json::Value;

async fn engine_of(h: &Harness, token: &str) -> Value {
    let s: Value = h
        .get(token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    s["engine"].clone()
}

fn service(h: &Harness, phase: ServicePhase, restarts: u32, detail: &str) {
    service_since(h, phase, restarts, Some(2), detail)
}

/// The unit's state, active for `active_for_s` seconds.
fn service_since(
    h: &Harness,
    phase: ServicePhase,
    restarts: u32,
    active_for_s: Option<u64>,
    detail: &str,
) {
    h.fake.state.lock().unwrap().engine_run_state = Some(ServiceRunState {
        phase,
        restarts,
        active_for_s,
        detail: detail.into(),
    });
}

#[tokio::test]
async fn running_when_the_api_answers() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    // The service manager isn't asked when the engine answers
    service(&h, ServicePhase::Starting, 2, "activating/auto-restart");
    let e = engine_of(&h, &token).await;
    assert_eq!(e["running"], true);
    assert_eq!(e["state"], "running");
}

#[tokio::test]
async fn a_down_engine_says_why() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.stop().await;

    // No service manager answer (Windows, no unit): unreachable
    let e = engine_of(&h, &token).await;
    assert_eq!(e["running"], false);
    assert_eq!(e["state"], "unreachable");
    assert_eq!(e["version"], Value::Null);

    // Crashed: systemd waits before restarting it
    service(&h, ServicePhase::Starting, 1, "activating/auto-restart");
    let e = engine_of(&h, &token).await;
    assert_eq!(e["running"], false, "older TVs still see running false");
    assert_eq!(e["state"], "restarting");

    // Started again (2 s ago) but not answering yet
    service(&h, ServicePhase::Active, 1, "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    // Long after that automatic restart, a running unit that doesn't answer is unreachable
    service_since(&h, ServicePhase::Active, 1, Some(45), "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
    service_since(&h, ServicePhase::Active, 1, None, "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");

    // Runs, never restarted, doesn't answer: unreachable, not restarting
    service(&h, ServicePhase::Active, 0, "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");

    service(&h, ServicePhase::Stopping, 0, "deactivating/stop-sigterm");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    service(&h, ServicePhase::Stopped, 0, "inactive/dead");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
}

#[tokio::test]
async fn a_refused_key_is_not_restarting() {
    // The engine runs and answers, but refuses the key in its control file
    let h = Harness::new().await;
    h.engine.refuse_the_key();
    let token = h.pair("tv").await;
    // Even a service manager that says "starting" doesn't make it "restarting": the
    // engine answered
    service(&h, ServicePhase::Starting, 3, "activating/auto-restart");
    let e = engine_of(&h, &token).await;
    assert_eq!(e["running"], false);
    assert_eq!(e["state"], "unreachable");
}

#[tokio::test]
async fn the_status_event_carries_the_state() {
    let h = Harness::new().await;
    h.engine.stop().await;
    service(&h, ServicePhase::Starting, 1, "activating/auto-restart");
    let s = h.host.status().await;
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["engine"]["state"], "restarting");
    assert_eq!(v["engine"]["running"], false);
    // The body round-trips (the Host's own types), and a v1.8 body without the field
    // reads as unreachable
    let back: pyrovision_host_core::model::Status = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(back, s);
    let mut old = v;
    old["engine"].as_object_mut().unwrap().remove("state");
    let back: pyrovision_host_core::model::Status = serde_json::from_value(old).unwrap();
    assert_eq!(
        back.engine.state,
        pyrovision_host_core::model::EngineState::Unreachable
    );
}

#[tokio::test]
async fn a_restart_the_host_asks_for_reads_restarting_until_the_api_answers() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    // systemd alone would say: it runs, never restarted, so "unreachable" while down
    service(&h, ServicePhase::Active, 0, "active/running");
    h.engine.stop().await;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");

    // The Host restarts it (its API is down, so through the platform)
    h.host.restart_engine().await.unwrap();
    assert!(
        h.fake.log().contains(&"engine restart".to_string()),
        "a real restart"
    );
    let e = engine_of(&h, &token).await;
    assert_eq!(e["state"], "restarting");
    assert_eq!(e["running"], false);

    // It answers again: running, and the restart is over
    h.engine.restart().await;
    assert_eq!(engine_of(&h, &token).await["state"], "running");
    h.engine.stop().await;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");

    // Starting it from the Host (Settings, the Health fix) counts too
    h.host.start_engine().await.unwrap();
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    // The fix runs Health after the start, and Health can take longer than the grace (2 s
    // here; on Windows each engine check waits out a 1 s connect timeout): the restart
    // counts from after it (VM report 2026-11-03-0007)
    h.fake.state.lock().unwrap().firewall_check_delay =
        Some(std::time::Duration::from_millis(2500));
    h.host.run_fix("engine").await.unwrap();
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
}

/// A status check during the fix's Health (Windows' Health takes about 10 s) mustn't use up
/// the restart's grace: the restart counts from after Health (VM report 2026-11-05-0017).
#[tokio::test]
async fn a_status_check_during_the_fixs_health_keeps_the_restart() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    service(&h, ServicePhase::Active, 0, "active/running");
    h.engine.stop().await;
    // Longer than the 2 s grace, with a check landing after the grace ran out
    h.fake.state.lock().unwrap().firewall_check_delay =
        Some(std::time::Duration::from_millis(3000));
    let during = async {
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        h.host.status().await
    };
    let (fix, _) = tokio::join!(h.host.run_fix("engine"), during);
    fix.unwrap();
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
}

/// Health's engine row while the engine is still starting (GNOME/KDE finding 2026-11-30: the
/// window opened 50 ms after the Host started the engine showed "isn't answering"): not a
/// failure while it starts, a failure once it should have answered, and Health runs again at
/// Host start once it answers.
#[tokio::test]
async fn health_waits_for_an_engine_that_is_starting() {
    let engine_row = |checks: &[pyrovision_host_core::health::HealthCheck]| {
        let c = checks.iter().find(|c| c.id == "engine").unwrap().clone();
        // Starting is no failure, and a failed engine stops every device
        assert_eq!(
            c.blocks_all,
            c.state == pyrovision_host_core::health::CheckState::Fail,
            "{c:?}"
        );
        // The window asks again only while it starts
        assert_eq!(
            c.pending,
            c.state == pyrovision_host_core::health::CheckState::Unknown,
            "{c:?}"
        );
        (serde_json::to_value(c.state).unwrap(), c.detail)
    };
    let h = Harness::new().await;
    h.engine.stop().await;
    // Stopped, with a Start button
    h.fake.state.lock().unwrap().engine_active = false;
    let checks = h.host.health().await;
    assert_eq!(engine_row(&checks).0, "fail");
    assert!(checks.iter().any(|c| c.id == "engine" && c.fix.is_some()));
    h.fake.state.lock().unwrap().engine_active = true;
    // Its service became active 2 s ago (at login, before the Host): starting
    service_since(&h, ServicePhase::Active, 0, Some(2), "active/running");
    let (state, detail) = engine_row(&h.host.health().await);
    assert_eq!(state, "unknown", "{detail}");
    assert!(detail.contains("starting"), "{detail}");
    // Active for minutes and silent: a failure
    service_since(&h, ServicePhase::Active, 0, Some(300), "active/running");
    assert_eq!(engine_row(&h.host.health().await).0, "fail");
    // systemd restarted it a moment ago: starting, as `engine.state` reads it; long ago: a
    // failure
    service_since(&h, ServicePhase::Active, 4, Some(2), "active/running");
    assert_eq!(engine_row(&h.host.health().await).0, "unknown");
    service_since(&h, ServicePhase::Active, 4, Some(300), "active/running");
    assert_eq!(engine_row(&h.host.health().await).0, "fail");

    // The Host starts it, and it answers a moment later: Health ran in between
    service_since(&h, ServicePhase::Active, 0, Some(300), "active/running");
    h.host.start_engine().await.unwrap();
    assert_eq!(engine_row(&h.host.health().await).0, "unknown");
    let eng = h.engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        eng.restart().await;
    });
    assert!(
        h.host
            .wait_for_engine_start(std::time::Duration::from_secs(10))
            .await
    );
    assert_eq!(engine_row(&h.host.cached_health()).0, "ok");
    // An engine that never answers: the wait ends at its limit
    h.engine.stop().await;
    let began = std::time::Instant::now();
    assert!(
        !h.host
            .wait_for_engine_start(std::time::Duration::from_millis(600))
            .await
    );
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
}

/// An "engine" that takes each connection and closes it after `after` without a word.
async fn silent_engine(after: std::time::Duration) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                drop(s);
            });
        }
    });
    port
}

/// Windows answers a closed loopback port only once the connect times out (it retries the
/// connection). A failure that takes longer than the restart's grace still reads
/// `restarting`: the answer is as of when it was asked.
#[tokio::test]
async fn a_slow_failure_counts_from_when_it_was_asked() {
    let h = Harness::with(|o| o.engine_restart_grace = std::time::Duration::from_millis(500)).await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    h.host.restart_engine().await.unwrap();
    let slow = silent_engine(std::time::Duration::from_millis(900)).await;
    h.engine.write_control(KEY, slow);
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    // Asked after the grace: over
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

#[tokio::test]
async fn the_restart_state_is_bounded() {
    let h = Harness::with(|o| o.engine_restart_grace = std::time::Duration::from_millis(300)).await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    h.host.restart_engine().await.unwrap();
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    // Never came back: the service manager's view again (none here)
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

#[tokio::test]
async fn the_old_engine_answering_right_after_the_restart_doesnt_end_it() {
    let h = Harness::with(|o| o.engine_restart_settle = std::time::Duration::from_secs(5)).await;
    let token = h.pair("tv").await;
    // The API restart answers; the old process still answers a poll, then goes away
    h.host.restart_engine().await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().restarts, 1);
    assert_eq!(engine_of(&h, &token).await["state"], "running");
    // Health doesn't settle for its answer either
    let checks = h.host.health().await;
    let engine = checks.iter().find(|c| c.id == "engine").unwrap();
    assert!(engine.pending, "{engine:?}");
    h.engine.stop().await;
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
}

#[tokio::test]
async fn a_refused_key_restarts_through_the_service() {
    let h = Harness::new().await;
    h.engine.refuse_the_key();
    let token = h.pair("tv").await;
    // The API refuses the key its control file gives: only a new start gives a new key, and
    // the API can't be asked for that
    h.host.restart_engine().await.unwrap();
    assert!(h.fake.log().contains(&"engine restart".to_string()));
    assert_eq!(h.engine.state.lock().unwrap().restarts, 0);
    let e = engine_of(&h, &token).await;
    assert_eq!(e["state"], "unreachable", "it answered: not restarting");
}

/// Another program on the port: restarting our service wouldn't move it.
#[tokio::test]
async fn another_program_on_the_port_is_no_reason_to_restart_the_service() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().foreign = true;
    let err = h.host.restart_engine().await.unwrap_err();
    assert!(pyrovision_host_core::engine::is_not_ours(&err), "{err:?}");
    assert!(!h.fake.log().contains(&"engine restart".to_string()));
}

/// Where the platform's restart needs elevation (Windows' UAC prompt, here the fake without
/// a user unit), nothing is noted while it runs, only once it succeeded.
#[tokio::test]
async fn an_elevated_restart_is_noted_only_once_it_returned() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    let (mut entered, go) = gate_restart(&h);
    let host = h.host.clone();
    let task = tokio::spawn(async move { host.restart_engine().await });
    entered.recv().await.unwrap();
    service(&h, ServicePhase::Stopping, 0, "deactivating/stop-sigterm");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    go.send(()).unwrap();
    task.await.unwrap().unwrap();
    service_since(&h, ServicePhase::Active, 0, Some(0), "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
}

/// A crash loop systemd keeps at for ever: `restarting` only until the API has been silent
/// for the loop limit, then `unreachable`; an answer starts the count again.
#[tokio::test]
async fn a_crash_loop_is_not_restarting_for_ever() {
    let h = Harness::with(|o| o.engine_loop_limit = std::time::Duration::from_millis(300)).await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    service_since(
        &h,
        ServicePhase::Starting,
        6,
        None,
        "activating/auto-restart",
    );
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
    service_since(&h, ServicePhase::Active, 7, Some(1), "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
    // It answered again: a new loop is counted from scratch
    h.engine.restart().await;
    assert_eq!(engine_of(&h, &token).await["state"], "running");
    h.engine.stop().await;
    service_since(
        &h,
        ServicePhase::Starting,
        8,
        None,
        "activating/auto-restart",
    );
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
}

/// The loop's clock runs only while systemd itself is restarting the engine: an engine
/// stopped for longer than the limit and then started (from a terminal, say) is
/// `restarting` from its start, not `unreachable` at once.
#[tokio::test]
async fn a_start_after_a_long_stop_is_restarting() {
    let h = Harness::with(|o| o.engine_loop_limit = std::time::Duration::from_millis(300)).await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    service_since(&h, ServicePhase::Stopped, 0, None, "inactive/dead");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    service_since(&h, ServicePhase::Starting, 0, None, "activating/start");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    // A loop from there is still bounded
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

/// Hold the fake's next `restart` until the test lets it go: returns (entered, release).
fn gate_restart(h: &Harness) -> (tokio::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (entered_tx, entered_rx) = tokio::sync::mpsc::channel(1);
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = std::sync::Mutex::new(go_rx);
    let hook: pyrovision_host_core::platform::fake::EngineHook = Box::new(move |what: &str| {
        if what == "restart" {
            let _ = entered_tx.blocking_send(());
            let _ = go_rx.lock().unwrap().recv();
        }
    });
    *h.fake.on_engine_command.lock().unwrap() = Some(std::sync::Arc::new(hook));
    (entered_rx, go_tx)
}

#[tokio::test]
async fn the_units_stop_phase_reads_restarting_while_the_host_restarts_it() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    // The unit restarts through systemd (Linux's user unit)
    h.fake.state.lock().unwrap().engine_unit_restarts = true;
    h.engine.stop().await;
    let (mut entered, go) = gate_restart(&h);
    let host = h.host.clone();
    let task = tokio::spawn(async move { host.restart_engine().await });
    entered.recv().await.unwrap();
    // systemctl restart is stopping the unit: not "stopped"
    service(&h, ServicePhase::Stopping, 0, "deactivating/stop-sigterm");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    service(&h, ServicePhase::Stopped, 0, "inactive/dead");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    go.send(()).unwrap();
    task.await.unwrap().unwrap();
    // Returned, starting up: restarting until the API answers
    service_since(&h, ServicePhase::Active, 0, Some(0), "active/running");
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    // Once the command returned, systemd's failed or inactive wins
    service(&h, ServicePhase::Stopped, 0, "failed/failed");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
}

#[tokio::test]
async fn a_restart_command_that_fails_ends_the_note() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    {
        let mut f = h.fake.state.lock().unwrap();
        f.engine_unit_restarts = true;
        f.engine_action_error = Some("Job for the unit failed".into());
    }
    h.engine.stop().await;
    service_since(&h, ServicePhase::Active, 0, Some(1), "active/running");
    assert!(h.host.restart_engine().await.is_err());
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
    assert!(h.host.start_engine().await.is_err());
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

#[tokio::test]
async fn a_restart_that_reached_nothing_is_not_restarting() {
    // The API doesn't answer, so it can't restart the engine, and the platform's restart
    // fails too: nothing restarted, nothing to report
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.fake.state.lock().unwrap().engine_action_error = Some("no engine service".into());
    h.engine.stop().await;
    service_since(&h, ServicePhase::Active, 0, Some(1), "active/running");
    assert!(h.host.restart_engine().await.is_err());
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

#[tokio::test]
async fn stopping_the_engine_or_quitting_ends_the_note() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    h.host.restart_engine().await.unwrap();
    assert!(h.fake.log().contains(&"engine restart".to_string()));
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    h.host.stop_engine().await.unwrap();
    service(&h, ServicePhase::Stopped, 0, "inactive/dead");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    h.fake.state.lock().unwrap().engine_run_state = None;
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");

    h.host.start_engine().await.unwrap();
    assert_eq!(engine_of(&h, &token).await["state"], "restarting");
    h.host.on_quit(QuitStop::Skip);
    assert_eq!(engine_of(&h, &token).await["state"], "unreachable");
}

#[tokio::test]
async fn windows_doesnt_connect_to_a_stopped_service() {
    // Windows' closed loopback port takes about 2 s to refuse: the service's state comes first
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.fake.state.lock().unwrap().engine_service_first = true;
    h.engine.stop().await;
    service(&h, ServicePhase::Stopped, 0, "stopped");
    // The first check after it answered connects (and finds nothing), then reads the service
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    // While the service says stopped nothing connects, even to an engine answering there
    h.engine.restart().await;
    let calls = h.engine.state.lock().unwrap().calls.len();
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    assert_eq!(h.engine.state.lock().unwrap().calls.len(), calls);
    // Starting: the API is asked again
    service(&h, ServicePhase::Starting, 0, "start_pending");
    assert_eq!(engine_of(&h, &token).await["state"], "running");
    // Answering: the service isn't asked first any more
    service(&h, ServicePhase::Stopped, 0, "stopped");
    assert_eq!(engine_of(&h, &token).await["state"], "running");
}

#[tokio::test]
async fn quit_ends_the_stream_before_a_stop_that_asks_for_approval() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.set_streaming(true);
    // Asked of the engine, not the Host's last poll
    let stop = h.host.end_streams_before_quit().await.unwrap();
    assert_eq!(stop, QuitStop::Stop);
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
    assert!(!h.engine.state.lock().unwrap().streaming);
    h.host.on_quit(stop);
    assert!(h.fake.log().contains(&"engine stop".to_string()));
}

#[tokio::test]
async fn a_close_that_answers_badly_is_judged_by_the_streams() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    // The close fails (or times out) but the stream did end: the list says so, the stop goes on
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().close_status = Some(500);
    assert_eq!(
        h.host.end_streams_before_quit().await.unwrap(),
        QuitStop::Stop
    );
    // The close fails and the stream goes on: no stop, Quit stays and says why
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().close_keeps_streaming = true;
    assert!(h.host.end_streams_before_quit().await.is_err());
    assert!(!h.fake.log().contains(&"engine stop".to_string()));
}

#[tokio::test]
async fn an_engine_that_cant_say_what_streams_is_left_running_without_blocking_quit() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.set_streaming(true);
    h.engine.refuse_the_key();
    let stop = h.host.end_streams_before_quit().await.unwrap();
    assert_eq!(stop, QuitStop::Skip);
    h.host.on_quit(stop);
    assert!(!h.fake.log().contains(&"engine stop".to_string()));
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
}

#[tokio::test]
async fn a_close_waits_while_another_runs() {
    // The engine turns a second close away (503) while one runs: it is asked again
    let h = Harness::new().await;
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().close_busy = 3;
    h.engine.client().close_app().await.unwrap();
    let s = h.engine.state.lock().unwrap();
    assert_eq!((s.close_busy, s.closes), (0, 1));
}

#[tokio::test]
async fn a_slow_engine_is_left_running_without_blocking_quit() {
    // A timeout isn't "nothing streams": it may be streaming, only slow
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().session_answer_delay = Some(std::time::Duration::from_secs(7));
    assert_eq!(
        h.host.end_streams_before_quit().await.unwrap(),
        QuitStop::Skip
    );
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
}

#[tokio::test]
async fn an_engine_that_doesnt_answer_at_all_is_stopped() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.stop().await;
    assert_eq!(
        h.host.end_streams_before_quit().await.unwrap(),
        QuitStop::Stop
    );
}

#[tokio::test]
async fn quit_leaves_the_engine_running_when_the_stream_wont_end() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_uac = true;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.set_streaming(true);
    h.engine.state.lock().unwrap().close_keeps_streaming = true;
    let e = h.host.end_streams_before_quit().await.unwrap_err();
    assert_eq!(
        e.message,
        "The stream didn't end, so Pyrovision Engine keeps running. End the stream, then quit again."
    );
    // The tray then doesn't quit: nothing was stopped
    assert!(!h.fake.log().contains(&"engine stop".to_string()));
}

#[tokio::test]
async fn quit_needs_no_stream_ending_without_approval() {
    // Linux (no UAC), or the setting off: nothing is ended first
    let h = Harness::new().await;
    h.host.set_stop_engine_on_quit(true).unwrap();
    h.engine.set_streaming(true);
    assert_eq!(
        h.host.end_streams_before_quit().await.unwrap(),
        QuitStop::Stop
    );
    assert_eq!(h.engine.state.lock().unwrap().closes, 0);
    // The setting off: nothing to stop
    h.host.set_stop_engine_on_quit(false).unwrap();
    assert_eq!(
        h.host.end_streams_before_quit().await.unwrap(),
        QuitStop::Skip
    );
}

#[tokio::test]
async fn linux_asks_the_api_first() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.stop().await;
    service(&h, ServicePhase::Stopped, 0, "inactive/dead");
    assert_eq!(engine_of(&h, &token).await["state"], "stopped");
    // An engine that answers is running, whatever systemd said last
    h.engine.restart().await;
    assert_eq!(engine_of(&h, &token).await["state"], "running");
}

/// The Linux reader runs `systemctl --user show -p ActiveState,SubState,NRestarts <unit>`
/// and nothing else; here `systemctl` is a script that records its arguments.
#[cfg(target_os = "linux")]
mod systemctl {
    use pyrovision_host_core::platform::linux::unit_run_state;
    use pyrovision_host_core::platform::ServicePhase;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn fake_systemctl(name: &str, exit: i32, output: &str) -> (PathBuf, PathBuf) {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "fake-systemctl-{name}-{}",
            pyrovision_host_core::store::random_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let args = dir.join("args");
        let script = dir.join("systemctl");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n[ \"$1\" = noop ] && exit 0\nprintf '%s\\n' \"$*\" >> '{}'\ncat <<'EOF'\n{output}EOF\nexit {exit}\n",
                args.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&script);
        (script, args)
    }

    /// A script written a moment ago may not run yet: a child another test thread forked
    /// meanwhile holds the file open until it execs (ETXTBSY). Wait until it runs.
    pub fn wait_until_runnable(script: &std::path::Path) {
        for _ in 0..200 {
            match std::process::Command::new(script).arg("noop").status() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                _ => return,
            }
        }
    }

    #[test]
    fn reads_the_three_properties_only() {
        let (script, args) = fake_systemctl(
            "restart",
            0,
            "NRestarts=3\nActiveState=activating\nSubState=auto-restart\n",
        );
        let s = unit_run_state(script.to_str().unwrap(), "pyrovision-engine.service").unwrap();
        assert_eq!(s.phase, ServicePhase::Starting);
        assert_eq!(s.restarts, 3);
        assert_eq!(s.detail, "activating/auto-restart");
        assert_eq!(
            std::fs::read_to_string(&args).unwrap(),
            "--user show -p ActiveState,SubState,NRestarts,ActiveEnterTimestampMonotonic \
             pyrovision-engine.service\n"
        );

        let (script, _) = fake_systemctl(
            "running",
            0,
            "ActiveState=active\nSubState=running\nNRestarts=0\n",
        );
        let s = unit_run_state(script.to_str().unwrap(), "pyrovision-engine.service").unwrap();
        assert_eq!((s.phase, s.restarts), (ServicePhase::Active, 0));
    }

    /// The real `run_state`: the unit lookup (`show -p LoadState`), then the properties,
    /// each at most once in its cache time however often a poll asks.
    #[test]
    fn run_state_finds_the_unit_and_asks_once_a_second() {
        use pyrovision_host_core::platform::linux::{SystemdEngine, RUN_STATE_TTL};
        use pyrovision_host_core::platform::EngineService;
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "fake-systemctl-real-{}",
            pyrovision_host_core::store::random_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let args = dir.join("args");
        let script = dir.join("systemctl");
        // Became active 3 s ago on the monotonic clock, after 2 automatic restarts
        let entered = pyrovision_host_core::link::monotonic_ns() / 1000 - 3_000_000;
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n[ \"$1\" = noop ] && exit 0\nprintf '%s\\n' \"$*\" >> '{}'\n\
                 case \"$*\" in\n\
                 *LoadState*pyrovision-engine.service) echo loaded ;;\n\
                 *LoadState*) echo not-found ;;\n\
                 *ActiveState*) printf 'ActiveState=active\\nSubState=running\\nNRestarts=2\\n\
                 ActiveEnterTimestampMonotonic={entered}\\n' ;;\n\
                 *) exit 1 ;;\n\
                 esac\n",
                args.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&script);
        if std::env::var_os("PYROVISION_ENGINE_UNIT").is_some() {
            return; // the unit is set by hand here: no lookup to test
        }
        let engine = SystemdEngine::with_systemctl(script.to_str().unwrap());
        let s = engine.run_state().unwrap();
        assert_eq!((s.phase, s.restarts), (ServicePhase::Active, 2));
        assert!(
            matches!(s.active_for_s, Some(2..=4)),
            "{:?}",
            s.active_for_s
        );
        for _ in 0..5 {
            assert_eq!(engine.run_state().as_ref(), Some(&s));
        }
        let calls = std::fs::read_to_string(&args).unwrap();
        assert_eq!(
            calls,
            "--user show -p LoadState --value pyrovision-engine.service\n\
             --user show -p ActiveState,SubState,NRestarts,ActiveEnterTimestampMonotonic \
             pyrovision-engine.service\n"
        );
        // After the cache time: the properties again, the unit name still cached
        std::thread::sleep(RUN_STATE_TTL + std::time::Duration::from_millis(50));
        engine.run_state().unwrap();
        let calls = std::fs::read_to_string(&args).unwrap();
        assert_eq!(calls.lines().count(), 3, "{calls}");
        assert!(calls.lines().last().unwrap().contains("ActiveState"));
    }

    #[test]
    fn a_failing_systemctl_is_unknown() {
        // No user manager (a session without systemd): systemctl fails
        let (script, _) = fake_systemctl("fails", 1, "Failed to connect to bus\n");
        assert_eq!(
            unit_run_state(script.to_str().unwrap(), "pyrovision-engine.service"),
            None
        );
        let (script, _) = fake_systemctl("garbage", 0, "nothing useful\n");
        assert_eq!(
            unit_run_state(script.to_str().unwrap(), "pyrovision-engine.service"),
            None
        );
    }
}
