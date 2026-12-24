//! Turning the Windows drivers on and off as the unelevated Host does it: the two rows (the
//! devices' own displays, the controllers), the one UAC prompt per change, and what the elevated
//! verb's exit code means to the user (`platform/admin.rs`, `platform/win_driver.rs`). A child
//! module of `host`, so it shares that module's private state.

use super::*;
use crate::platform::admin::{self, Driver};
use crate::platform::DriverState;

/// The elevated change. Behind a trait so the Host's tests run without Windows
/// (`HostOptions::driver_switch`).
pub trait DriverSwitch: Send + Sync + std::fmt::Debug {
    /// Whether this build turns `driver` on and off. Not ready: its row isn't shown.
    fn ready(&self, driver: Driver) -> bool;
    /// Do it, and wait until it ends (blocking). `approved` runs once Windows' permission is
    /// given and the work starts.
    fn switch(&self, driver: Driver, on: bool, approved: &dyn Fn()) -> Result<SwitchEnd>;
}

/// The switch of a Windows build, which shows nothing until `win_driver::switch_ready`.
#[cfg(windows)]
#[derive(Debug)]
struct WinSwitch;

#[cfg(windows)]
impl DriverSwitch for WinSwitch {
    fn ready(&self, driver: Driver) -> bool {
        crate::platform::win_driver::switch_ready(driver)
    }
    fn switch(&self, driver: Driver, on: bool, approved: &dyn Fn()) -> Result<SwitchEnd> {
        crate::platform::windows::switch_driver(driver, on, approved)
    }
}

/// The switch this build has: none but on Windows.
pub(super) fn default_switch() -> Option<Arc<dyn DriverSwitch>> {
    #[cfg(windows)]
    return Some(Arc::new(WinSwitch));
    #[cfg(not(windows))]
    None
}

pub(super) const CHANGE_RUNS: &str = "A driver change is still running. Try again when it's done.";

/// How a change ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchEnd {
    Done,
    RestartWindows,
    /// The UAC prompt was declined.
    Declined,
    Failed,
    Refused,
    Streaming,
    DriverFiles,
    /// It ended like this, and the engine didn't come back.
    EngineDown(Box<SwitchEnd>),
    /// Another driver for the same job stays: nothing was installed.
    Kept,
    NotOurs,
    /// "Off", and another streaming program may use the driver.
    OtherHost,
    /// Windows didn't trust the driver's publisher: its question wasn't answered with Install, or
    /// it couldn't ask.
    NotConfirmed,
    /// Not installed, and Windows has to restart before the next try.
    FailedRestart,
    /// The driver is there, and Windows didn't enable its device.
    Disabled,
    /// Another change or a Windows installation runs.
    Busy,
    /// On, without a record that Pyrovision added it, so Pyrovision won't turn it off.
    OnNotOurs,
    /// On, and the engine finds it at its next start.
    OnAtNextStart,
    /// A code this Host doesn't know: a crash, or Windows ended it.
    Stopped(i32),
    /// The elevated copy didn't start, or Windows lost track of it: the sentence that says so.
    NotRun(String),
}

impl SwitchEnd {
    /// From the elevated copy's exit code.
    pub fn from_exit(code: i32) -> SwitchEnd {
        match code {
            admin::EXIT_OK => SwitchEnd::Done,
            admin::EXIT_FAILED => SwitchEnd::Failed,
            admin::EXIT_REFUSED => SwitchEnd::Refused,
            admin::EXIT_STREAMING => SwitchEnd::Streaming,
            admin::EXIT_DRIVER_FILES => SwitchEnd::DriverFiles,
            admin::EXIT_DRIVER_KEPT => SwitchEnd::Kept,
            admin::EXIT_NOT_OURS => SwitchEnd::NotOurs,
            admin::EXIT_OTHER_HOST => SwitchEnd::OtherHost,
            admin::EXIT_NOT_CONFIRMED => SwitchEnd::NotConfirmed,
            admin::EXIT_FAILED_RESTART => SwitchEnd::FailedRestart,
            admin::EXIT_DRIVER_DISABLED => SwitchEnd::Disabled,
            admin::EXIT_BUSY => SwitchEnd::Busy,
            admin::EXIT_ON_NOT_OURS => SwitchEnd::OnNotOurs,
            admin::EXIT_ON_AT_NEXT_START => SwitchEnd::OnAtNextStart,
            admin::EXIT_RESTART_WINDOWS => SwitchEnd::RestartWindows,
            c if (admin::ENGINE_DOWN..admin::ENGINE_DOWN + 100).contains(&c) => {
                match SwitchEnd::from_exit(c - admin::ENGINE_DOWN) {
                    SwitchEnd::Stopped(_) => SwitchEnd::Stopped(c),
                    end => SwitchEnd::EngineDown(Box::new(end)),
                }
            }
            c => SwitchEnd::Stopped(c),
        }
    }

    /// The change is made, whatever else there is to say.
    pub fn made(&self) -> bool {
        use SwitchEnd::*;
        matches!(self, Done | RestartWindows | OnNotOurs | OnAtNextStart)
    }

    /// The row's sentence; `None` when its state says it all.
    pub fn message(&self, on: bool) -> Option<String> {
        Some(match self {
            SwitchEnd::Done | SwitchEnd::RestartWindows => return None,
            SwitchEnd::Declined => {
                "Windows didn't get your permission. Nothing was changed.".into()
            }
            SwitchEnd::Failed if on => {
                "The driver didn't install. Try again and choose Install if Windows asks. If that doesn't help, restart Windows."
                    .into()
            }
            SwitchEnd::Failed => {
                "The driver couldn't be removed. Restart Windows, then try again.".into()
            }
            SwitchEnd::Refused => {
                "Pyrovision Host couldn't make this change. Install Pyrovision again.".into()
            }
            // The engine that doesn't say whether a stream runs ends the same way
            SwitchEnd::Streaming => {
                "Nothing was changed. End the stream or restart the engine, then try again.".into()
            }
            SwitchEnd::DriverFiles => {
                "The driver's files are missing or changed. Install Pyrovision again.".into()
            }
            SwitchEnd::EngineDown(end) if end.made() => {
                "The change is made, but the engine didn't come back. Restart the engine.".into()
            }
            SwitchEnd::EngineDown(_) => {
                "The change didn't go through, and the engine didn't come back. Restart the engine, then try again."
                    .into()
            }
            SwitchEnd::Kept => {
                "This PC already has a newer driver or another publisher's, so it stays. Nothing was installed."
                    .into()
            }
            SwitchEnd::NotOurs => {
                "Pyrovision has no record of adding this driver. Remove it in Windows' Device Manager."
                    .into()
            }
            SwitchEnd::OtherHost => {
                "Another streaming program on this PC may use this driver, so it stays. Remove that program first."
                    .into()
            }
            SwitchEnd::NotConfirmed => {
                "Windows didn't trust the driver's publisher or didn't get your OK. Try again and choose Install if Windows asks."
                    .into()
            }
            SwitchEnd::FailedRestart => {
                "The driver wasn't installed. Restart Windows, then try again.".into()
            }
            SwitchEnd::Disabled => {
                "The driver is on this PC, but Windows keeps it off. Restart Windows, then try again."
                    .into()
            }
            SwitchEnd::Busy => "Another installation is running. Try again when it's done.".into(),
            SwitchEnd::OnNotOurs => NOT_OURS.into(),
            SwitchEnd::OnAtNextStart => {
                "It works once the engine restarts. Restart it in Settings.".into()
            }
            SwitchEnd::Stopped(c) => {
                format!("The change didn't go through. Try again in a moment (code {c}).")
            }
            SwitchEnd::NotRun(why) => why.clone(),
        })
    }
}

/// Why a row has no "Turn off". The record can also be gone while the driver waits for a restart.
const NOT_OURS: &str = "Pyrovision has no record of adding this driver, so it can't turn it off.";

/// What the Host knows of the drivers (runtime only).
#[derive(Debug, Default)]
pub(super) struct DriversRt {
    /// Windows' answer, asked for with Health's checks and after a change, and whether
    /// Pyrovision put the driver there.
    seen: HashMap<Driver, (DriverState, bool)>,
    /// The one change under way.
    running: Option<Running>,
    /// Each driver's last change, until its next.
    ended: HashMap<Driver, Ended>,
}

#[derive(Debug, Clone, Copy)]
struct Running {
    driver: Driver,
    on: bool,
    /// It replaces our own older driver.
    updates: bool,
    /// Windows' permission is given.
    approved: bool,
}

#[derive(Debug)]
struct Ended {
    on: bool,
    end: SwitchEnd,
    /// The engine answered before the change and hasn't since.
    engine_down: bool,
    /// The engine start that doesn't have the driver yet ([`SwitchEnd::OnAtNextStart`]).
    engine_start: Option<u64>,
}

impl DriversRt {
    /// The engine answers, in the start `start` ([`EngineClient::start_mark`]): what the rows say
    /// about it being down is over, and about its next start once this is another one.
    pub(super) fn engine_is_back(&mut self, start: Option<u64>) {
        for e in self.ended.values_mut() {
            e.engine_down = false;
            if let SwitchEnd::EngineDown(end) = &e.end {
                e.end = *end.clone();
            }
            if e.end == SwitchEnd::OnAtNextStart {
                match (e.engine_start, start) {
                    (Some(old), Some(new)) if old != new => e.end = SwitchEnd::Done,
                    (None, _) => e.engine_start = start,
                    _ => {}
                }
            }
        }
    }
}

/// One row: Settings, and Sources before the first device is paired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriverView {
    pub driver: Driver,
    /// off, on, update, not_started, other or unknown ([`DriverState`]), asking (Windows asks
    /// for permission), working, or restart (Windows has to restart).
    pub state: &'static str,
    /// While asking or working: what it changes to.
    pub turning_on: bool,
    /// While asking or working: it replaces our own older driver.
    pub updating: bool,
    /// Pyrovision put the driver on this PC, so "Turn off" is there.
    pub ours: bool,
    /// What there is to say about the last change, else about a driver that isn't ours.
    pub message: Option<String>,
    /// The last change, if any, was made.
    pub made: bool,
    /// The last change left the engine stopped: the row offers to restart it.
    pub engine_down: bool,
}

impl Host {
    /// Whether a change of ours is under way.
    pub(super) fn driver_changes(&self) -> bool {
        self.0.rt.lock().unwrap().drivers.running.is_some()
    }

    /// The drivers this build can switch.
    fn switchable(&self) -> Vec<Driver> {
        let switch = self.0.opts.driver_switch.as_ref();
        [Driver::Display, Driver::Gamepad]
            .into_iter()
            .filter(|d| switch.is_some_and(|s| s.ready(*d)))
            .collect()
    }

    /// Ask Windows again which drivers are there.
    pub(super) async fn refresh_drivers(&self) {
        for driver in self.switchable() {
            let p = self.0.platform.clone();
            let seen =
                blocking(move || Ok((p.engine.driver_state(driver), p.engine.driver_ours(driver))))
                    .await
                    .unwrap_or((DriverState::Unknown, false));
            self.0.rt.lock().unwrap().drivers.seen.insert(driver, seen);
        }
    }

    /// The rows; none where this build can't switch a driver.
    pub(super) async fn drivers_view(&self) -> Vec<DriverView> {
        let drivers = self.switchable();
        let known = {
            let rt = self.0.rt.lock().unwrap();
            drivers.iter().all(|d| rt.drivers.seen.contains_key(d))
        };
        if !known {
            self.refresh_drivers().await;
        }
        let rt = self.0.rt.lock().unwrap();
        drivers
            .into_iter()
            .map(|driver| {
                let ended = rt.drivers.ended.get(&driver);
                let running = rt.drivers.running.filter(|r| r.driver == driver);
                let seen = rt.drivers.seen.get(&driver).copied();
                let (seen, ours) = seen.unwrap_or((DriverState::Unknown, false));
                let foreign = !ours && matches!(seen, DriverState::On | DriverState::NotStarted);
                let state = match running {
                    Some(r) if r.approved => "working",
                    Some(_) => "asking",
                    None if ended.is_some_and(|e| e.end == SwitchEnd::RestartWindows) => "restart",
                    None => seen.word(),
                };
                DriverView {
                    driver,
                    state,
                    turning_on: running.is_some_and(|r| r.on),
                    updating: running.is_some_and(|r| r.updates),
                    ours,
                    message: ended
                        .and_then(|e| e.end.message(e.on))
                        .or_else(|| (foreign && running.is_none()).then(|| NOT_OURS.into())),
                    made: ended.is_none_or(|e| e.end.made()),
                    engine_down: ended.is_some_and(|e| e.engine_down),
                }
            })
            .collect()
    }

    /// A row's "Turn on", "Update driver" (`on` too) or "Turn off": one UAC prompt, then the
    /// elevated copy does it. Waits until it ends; how is in the row.
    pub async fn switch_driver(&self, driver: Driver, on: bool) -> Result<DriverView> {
        let switch = self.0.opts.driver_switch.clone();
        let Some(switch) = switch.filter(|s| s.ready(driver)) else {
            return Err(Error::conflict("This build can't turn drivers on or off."));
        };
        let running = {
            let mut rt = self.0.rt.lock().unwrap();
            // The removal looks for a change after it said so, under the same lock
            if rt.removing {
                return Err(Error::conflict(REMOVING));
            }
            if rt.drivers.running.is_some() {
                return Err(Error::conflict(CHANGE_RUNS));
            }
            let running = Running {
                driver,
                on,
                updates: on
                    && matches!(rt.drivers.seen.get(&driver), Some((DriverState::Update, _))),
                approved: false,
            };
            rt.drivers.running = Some(running);
            rt.drivers.ended.remove(&driver);
            running
        };
        self.emit(Event::Config);
        // The verb checks this too; here it saves a UAC prompt that would show on the device
        let session = self.engine().session().await;
        let engine_ran = session.is_ok();
        let streaming = matches!(session, Ok(s) if s.streaming());
        let end = if streaming {
            SwitchEnd::Streaming
        } else {
            let host = self.clone();
            blocking(move || {
                switch.switch(driver, on, &|| {
                    host.0.rt.lock().unwrap().drivers.running = Some(Running {
                        approved: true,
                        ..running
                    });
                    host.emit(Event::Config);
                })
            })
            .await
            .unwrap_or_else(|e| SwitchEnd::NotRun(e.message))
        };
        crate::hlog!("pyrovision: {driver:?} driver, on: {on}, ended: {end:?}");
        self.refresh_drivers().await;
        // Asked again whatever the code says: a copy ended by hand can't say it
        let says_down = matches!(end, SwitchEnd::EngineDown(_));
        let answers = self.engine().session().await.is_ok();
        let engine_down = (engine_ran || says_down) && !answers;
        let engine_start = self.engine().start_mark().filter(|_| answers);
        if engine_down {
            // The window's other places that offer to start it
            self.refresh_engine_info().await;
        }
        {
            let mut rt = self.0.rt.lock().unwrap();
            rt.drivers.running = None;
            let ended = Ended {
                on,
                end,
                engine_down: engine_down || says_down,
                engine_start,
            };
            rt.drivers.ended.insert(driver, ended);
            if answers {
                rt.drivers.engine_is_back(engine_start);
            }
        }
        self.emit(Event::Config);
        let mut rows = self.drivers_view().await;
        rows.retain(|r| r.driver == driver);
        rows.pop()
            .ok_or_else(|| Error::internal("Windows didn't say how the change went."))
    }
}
