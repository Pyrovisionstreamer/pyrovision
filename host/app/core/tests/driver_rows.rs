//! The Windows driver rows as the window drives them: hidden until the build can switch a
//! driver, one change at a time, and the exit codes' sentences (fake switch, mock engine).

mod common;

use common::*;
use pyrovision_host_core::host::{DriverSwitch, DriverView, SwitchEnd};
use pyrovision_host_core::platform::admin::{self, Driver};
use pyrovision_host_core::platform::DriverState;
use pyrovision_host_core::{QuitStop, Result};
use std::sync::{mpsc, Arc, Mutex};

/// A switch whose UAC prompt and work end when the test says.
#[derive(Debug, Default)]
struct FakeSwitch {
    gamepad_only: bool,
    asked: Mutex<Vec<(Driver, bool)>>,
    /// The prompt's answer (`false`: declined), then the exit code.
    answer: Mutex<Option<mpsc::Receiver<bool>>>,
    code: Mutex<Option<mpsc::Receiver<i32>>>,
}

impl DriverSwitch for FakeSwitch {
    fn ready(&self, driver: Driver) -> bool {
        !self.gamepad_only || driver == Driver::Gamepad
    }
    fn switch(&self, driver: Driver, on: bool, approved: &dyn Fn()) -> Result<SwitchEnd> {
        self.asked.lock().unwrap().push((driver, on));
        if let Some(rx) = self.answer.lock().unwrap().take() {
            if !rx.recv().unwrap() {
                return Ok(SwitchEnd::Declined);
            }
        }
        approved();
        let code = self.code.lock().unwrap().take();
        Ok(SwitchEnd::from_exit(code.map_or(0, |c| c.recv().unwrap())))
    }
}

async fn row(h: &Harness, driver: Driver) -> DriverView {
    let rows = h.host.ui_state().await.unwrap().drivers;
    rows.into_iter().find(|r| r.driver == driver).unwrap()
}

/// Wait until `driver`'s row is in `state`.
async fn reaches(h: &Harness, driver: Driver, state: &str) -> DriverView {
    for _ in 0..500 {
        let r = row(h, driver).await;
        if r.state == state {
            return r;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{driver:?} never got to {state}");
}

#[tokio::test]
async fn no_row_and_no_change_where_the_build_cant_switch() {
    // This build's own switch: none on Linux, not ready on Windows
    let h = Harness::new().await;
    assert!(h.host.ui_state().await.unwrap().drivers.is_empty());
    let e = h
        .host
        .switch_driver(Driver::Display, true)
        .await
        .unwrap_err();
    assert!(e.message.contains("can't turn drivers"), "{}", e.message);
    // One driver ready, the other not
    let fake = Arc::new(FakeSwitch {
        gamepad_only: true,
        ..Default::default()
    });
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    let rows = h.host.ui_state().await.unwrap().drivers;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].driver, Driver::Gamepad);
    assert!(h.host.switch_driver(Driver::Display, true).await.is_err());
    assert!(fake.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_row_asks_works_and_says_how_it_ended() {
    let fake = Arc::new(FakeSwitch::default());
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    let (answer, rx) = mpsc::channel();
    *fake.answer.lock().unwrap() = Some(rx);
    let (code, rx) = mpsc::channel();
    *fake.code.lock().unwrap() = Some(rx);
    let host = h.host.clone();
    let run = tokio::spawn(async move { host.switch_driver(Driver::Display, true).await });
    assert!(reaches(&h, Driver::Display, "asking").await.turning_on);
    // One change at a time, whichever driver
    let e = h
        .host
        .switch_driver(Driver::Gamepad, true)
        .await
        .unwrap_err();
    assert!(e.message.contains("still running"), "{}", e.message);
    answer.send(true).unwrap();
    assert!(reaches(&h, Driver::Display, "working").await.turning_on);
    code.send(admin::EXIT_FAILED).unwrap();
    let r = run.await.unwrap().unwrap();
    assert_eq!(r, row(&h, Driver::Display).await);
    assert!(!r.made && r.message.unwrap().contains("didn't install"));
    // Declined, then done: each change replaces the last one's sentence
    let (answer, rx) = mpsc::channel();
    *fake.answer.lock().unwrap() = Some(rx);
    answer.send(false).unwrap();
    let r = h.host.switch_driver(Driver::Display, true).await.unwrap();
    assert!(r.message.unwrap().contains("Nothing was changed"));
    let r = h.host.switch_driver(Driver::Display, true).await.unwrap();
    assert_eq!(r.message, None);
    // On, with something to say about it: not a change that went wrong
    let (code, rx) = mpsc::channel();
    *fake.code.lock().unwrap() = Some(rx);
    code.send(admin::EXIT_ON_NOT_OURS).unwrap();
    let r = h.host.switch_driver(Driver::Display, true).await.unwrap();
    assert!(r.made && r.message.is_some());
    // A restart is owed until Windows restarts, whatever its device list says
    let (code, rx) = mpsc::channel();
    *fake.code.lock().unwrap() = Some(rx);
    code.send(admin::EXIT_RESTART_WINDOWS).unwrap();
    let r = h.host.switch_driver(Driver::Display, false).await.unwrap();
    assert_eq!((r.state, r.message), ("restart", None));
    assert_eq!(fake.asked.lock().unwrap().len(), 5);
}

#[tokio::test]
async fn a_change_that_leaves_the_engine_down_offers_it_back() {
    let fake = Arc::new(FakeSwitch::default());
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    // By its code, or ended by hand, which reads like a failure or a crash
    for (code, made, then) in [
        (admin::ENGINE_DOWN + admin::EXIT_OK, false, None),
        (
            admin::ENGINE_DOWN + admin::EXIT_FAILED,
            false,
            Some("didn't install"),
        ),
        // What else the change said comes back with the engine
        (
            admin::ENGINE_DOWN + admin::EXIT_DRIVER_KEPT,
            false,
            Some("so it stays"),
        ),
        (
            admin::ENGINE_DOWN + admin::EXIT_ON_NOT_OURS,
            false,
            Some("no record"),
        ),
        (admin::EXIT_FAILED, false, Some("didn't install")),
        (101, false, Some("code 101")),
        (admin::EXIT_DRIVER_KEPT, false, Some("so it stays")),
        (admin::EXIT_RESTART_WINDOWS, true, None),
    ] {
        let (answer, rx) = mpsc::channel();
        *fake.answer.lock().unwrap() = Some(rx);
        let (exit, rx) = mpsc::channel();
        *fake.code.lock().unwrap() = Some(rx);
        let host = h.host.clone();
        let run = tokio::spawn(async move { host.switch_driver(Driver::Display, true).await });
        reaches(&h, Driver::Display, "asking").await;
        answer.send(true).unwrap();
        h.engine.stop().await;
        exit.send(code).unwrap();
        let r = run.await.unwrap().unwrap();
        assert!(r.engine_down, "{code}");
        assert_eq!(r.made, made, "{code}");
        h.engine.restart().await;
        h.host.status().await;
        let r = row(&h, Driver::Display).await;
        assert!(!r.engine_down, "{code}");
        match then {
            Some(text) => assert!(r.message.unwrap().contains(text), "{code}"),
            None => assert_eq!(r.message, None, "{code}"),
        }
    }
    // The engine runs: nothing to offer
    let (code, rx) = mpsc::channel();
    *fake.code.lock().unwrap() = Some(rx);
    code.send(admin::EXIT_FAILED).unwrap();
    let r = h.host.switch_driver(Driver::Display, true).await.unwrap();
    assert!(!r.engine_down);
}

#[tokio::test]
async fn a_stream_stops_a_change_before_the_prompt() {
    let fake = Arc::new(FakeSwitch::default());
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    h.engine.set_streaming(true);
    let r = h.host.switch_driver(Driver::Gamepad, true).await.unwrap();
    assert!(r.message.unwrap().contains("End the stream"));
    assert!(fake.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn at_the_next_start_is_over_once_the_engine_restarts() {
    let fake = Arc::new(FakeSwitch::default());
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    let (code, rx) = mpsc::channel();
    *fake.code.lock().unwrap() = Some(rx);
    code.send(admin::EXIT_ON_AT_NEXT_START).unwrap();
    let r = h.host.switch_driver(Driver::Gamepad, true).await.unwrap();
    assert!(r.message.unwrap().contains("once the engine restarts"));
    // It answers, but it is the engine that started without the driver
    h.host.status().await;
    let r = row(&h, Driver::Gamepad).await;
    assert!(r.message.is_some() && r.made);
    h.engine.restart().await;
    h.host.status().await;
    assert_eq!(row(&h, Driver::Gamepad).await.message, None);
}

#[tokio::test]
async fn a_driver_that_was_here_before_has_no_way_off() {
    let h = Harness::with(|o| o.driver_switch = Some(Arc::new(FakeSwitch::default()))).await;
    for (state, ours, says) in [
        (DriverState::On, false, true),
        (DriverState::NotStarted, false, true),
        (DriverState::On, true, false),
        (DriverState::Off, false, false),
        (DriverState::Other, false, false),
    ] {
        h.fake
            .state
            .lock()
            .unwrap()
            .drivers
            .insert(Driver::Display, (state, ours));
        // Reads the drivers again
        h.host.health().await;
        let r = row(&h, Driver::Display).await;
        assert_eq!(r.ours, ours);
        let said = r.message.is_some_and(|m| m.contains("no record"));
        assert_eq!(said, says, "{state:?} {ours}");
    }
}

#[tokio::test]
async fn nothing_starts_or_stops_the_engine_during_a_change() {
    let fake = Arc::new(FakeSwitch::default());
    let s = fake.clone();
    let h = Harness::with(|o| o.driver_switch = Some(s)).await;
    h.fake.state.lock().unwrap().engine_active = false;
    let refused = || async {
        for r in [
            h.host.restart_engine().await,
            h.host.start_engine().await,
            h.host.stop_engine().await,
            h.host.run_fix("engine").await,
        ] {
            assert!(r.unwrap_err().message.contains("still running"));
        }
        h.host.ensure_engine_running().await;
        assert!(!h.fake.log().iter().any(|l| l.starts_with("engine ")));
    };
    // This Host's own change
    let (answer, rx) = mpsc::channel();
    *fake.answer.lock().unwrap() = Some(rx);
    let host = h.host.clone();
    let run = tokio::spawn(async move { host.switch_driver(Driver::Display, true).await });
    reaches(&h, Driver::Display, "asking").await;
    refused().await;
    answer.send(true).unwrap();
    run.await.unwrap().unwrap();
    // Another one's, or a guard that still works
    h.fake.state.lock().unwrap().driver_change = true;
    refused().await;
    // Quit leaves the engine to the change
    h.host.on_quit(QuitStop::Stop);
    assert!(!h.fake.log().iter().any(|l| l.starts_with("engine ")));
    h.fake.state.lock().unwrap().driver_change = false;
    h.host.on_quit(QuitStop::Stop);
    assert!(h.fake.log().contains(&"engine stop".to_string()));
    h.host.start_engine().await.unwrap();
    assert!(h.fake.log().contains(&"engine start".to_string()));
}

#[test]
fn every_exit_code_has_its_own_sentence() {
    let codes = [
        admin::EXIT_FAILED,
        admin::EXIT_REFUSED,
        admin::EXIT_STREAMING,
        admin::EXIT_DRIVER_FILES,
        admin::ENGINE_DOWN + admin::EXIT_OK,
        admin::EXIT_NOT_OURS,
        admin::EXIT_BUSY,
        admin::EXIT_ON_NOT_OURS,
        admin::EXIT_ON_AT_NEXT_START,
        admin::EXIT_DRIVER_KEPT,
        admin::EXIT_OTHER_HOST,
        admin::EXIT_NOT_CONFIRMED,
        admin::EXIT_FAILED_RESTART,
        admin::EXIT_DRIVER_DISABLED,
        admin::ENGINE_DOWN + admin::EXIT_FAILED,
        // Windows' code for a program that still runs isn't one of ours
        259,
        // A panic, and an access violation as the exit code reads
        101,
        0xC000_0005_u32 as i32,
    ];
    for on in [true, false] {
        let said: std::collections::HashSet<_> = codes
            .iter()
            .map(|c| SwitchEnd::from_exit(*c).message(on).unwrap())
            .chain(SwitchEnd::Declined.message(on))
            .collect();
        assert_eq!(said.len(), codes.len() + 1);
    }
    for c in [admin::EXIT_OK, admin::EXIT_RESTART_WINDOWS] {
        assert_eq!(SwitchEnd::from_exit(c).message(true), None);
    }
}
