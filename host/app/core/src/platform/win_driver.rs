//! The driver verbs' work (`admin.rs`: `display-driver-on`, `gamepad-driver-off`, …), in the
//! elevated copy: the private screen's driver and the controller's.
//!
//! The caller names a driver and on or off, nothing else. The files come from the installed
//! program's folder, as HKLM's Apps entry names it: only administrators can write there, and the
//! elevated program itself runs from it. [`check_files`] refuses links on the way to them, which
//! would lead out of that folder. Who signed a driver package is for its own `install.ps1` to
//! check.
//!
//! The logic is here, over [`DriverSystem`], so it is compiled and tested on every OS.

use super::admin::{self, Driver, ServiceAction};
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::time::Duration;

/// Whether this build can turn `driver` on and off. Until then a release build refuses the verbs
/// and no build shows the driver's row (`host_drivers.rs`). True once the package's script accepts
/// our signer and imports no certificate (E3 for the screen, E4 for the controller). Debug
/// builds run the verbs, for the VM tests.
pub const fn switch_ready(driver: Driver) -> bool {
    match driver {
        Driver::Display => false,
        Driver::Gamepad => false,
    }
}

/// The machine-wide mutexes a verb holds while it works. Two verbs would share
/// [`PRESENT_BEFORE`], and the setup writes the same records and stops the same service. The
/// second one is Windows Installer's own: while a verb holds it, an install ends with
/// "another installation is running" (1618).
pub const LOCKS: [&str; 2] = [r"Global\PyrovisionDrivers", r"Global\_MSIExecute"];

/// How long one of the drivers' scripts may take, Windows' question to the user included. Then it
/// is ended with everything it started, and the verb goes on as after a script that failed: until
/// then no installation can run on this PC and nothing can stream.
pub const SCRIPT_LIMIT: Duration = Duration::from_secs(600);
/// How long starting or stopping the streaming service may take.
pub const SERVICE_LIMIT: Duration = Duration::from_secs(120);
/// How long one try to enable a device may take: the guard makes one before the service starts.
pub const ENABLE_LIMIT: Duration = Duration::from_secs(60);

/// What a verb tells its guard ([`watch`]), a byte each: the streaming service ran, so it has to
/// come back; [`PRESENT_BEFORE`] is this verb's, which turns this driver on; the verb is done.
pub const RAN: u8 = b'r';
pub const DISPLAY_SNAPSHOT: u8 = b'v';
pub const GAMEPAD_SNAPSHOT: u8 = b'g';
pub const DONE: u8 = b'd';

fn snapshot_byte(driver: Driver) -> u8 {
    match driver {
        Driver::Display => DISPLAY_SNAPSHOT,
        Driver::Gamepad => GAMEPAD_SNAPSHOT,
    }
}

/// The script that records which drivers Pyrovision put on the PC, in the install folder.
const OWNERSHIP_SCRIPT: &str = r"scripts\driver-ownership.ps1";

/// Where [`OWNERSHIP_SCRIPT`] keeps its records, under HKLM: a value `1` per driver and
/// certificate Pyrovision added, and [`PRESENT_BEFORE`] between its Snapshot and its Record.
pub const RECORDS_KEY: &str = r"SOFTWARE\Pyrovision\Engine\Installer\Drivers";
/// The names present at the snapshot, a list.
pub const PRESENT_BEFORE: &str = "PresentBefore";

/// What a driver's package is made of.
struct Package {
    /// Its folder in the install folder.
    dir: &'static str,
    /// The files in `dir` that `install.ps1` runs or installs, itself first.
    files: &'static [&'static str],
    /// Files `install.ps1` reads when they are there.
    optional: &'static [&'static str],
    /// Its name in the ownership records.
    record: &'static str,
    /// Its certificate, for a package that trusted one (the screen driver until E3).
    certificate: Option<Certificate>,
    /// What `install.ps1` prints when Windows has to restart; the exit code says it too, but
    /// the screen's script ends with 0.
    restart_marker: &'static str,
}

struct Certificate {
    /// Its name in the ownership records.
    record: &'static str,
    /// As [`OWNERSHIP_SCRIPT`] looks for it.
    thumbprint: &'static str,
}

fn package(driver: Driver) -> Package {
    match driver {
        Driver::Display => Package {
            dir: r"drivers\sunshine",
            files: &[
                "install.ps1",
                "SunshineVirtualDisplayDriver.inf",
                "SunshineVirtualDisplayDriver.dll",
                "SunshineVirtualDisplayDriver.cat",
                "nefconc.exe",
                "virtualdisplay_probe.exe",
            ],
            optional: &["SunshineVirtualDisplayDriver.cer"],
            record: "SunshineVirtualDisplay",
            certificate: Some(Certificate {
                record: "SunshineVirtualDisplayCert",
                thumbprint: "37E100B2B382866FA7CE04EE33FE53DF53AEDC6D",
            }),
            restart_marker: "VIRTUAL_DISPLAY_RESTART_REQUIRED",
        },
        Driver::Gamepad => Package {
            dir: r"drivers\vhf-gamepad",
            files: &[
                "install.ps1",
                r"driver\PyrovisionVhfGamepad.inf",
                r"driver\PyrovisionVhfGamepad.dll",
                r"driver\PyrovisionVhfGamepad.cat",
                r"tools\PyrovisionVhfGamepadDeviceSetup.exe",
                "manifest.json",
                "release-lock.json",
            ],
            optional: &[r"driver\PyrovisionVhfGamepad.cer"],
            record: "VhfGamepad",
            certificate: None,
            restart_marker: "VIRTUAL_GAMEPAD_RESTART_REQUIRED",
        },
    }
}

/// What a path names, without following it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    File,
    Folder,
    /// A symbolic link, a junction or any other reparse point.
    Link,
    /// Nothing there, or it can't be read.
    Missing,
}

/// Whether a stream runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    None,
    Running,
    /// The engine runs and didn't say.
    Unknown,
}

/// How a script ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRun {
    /// `None`: it didn't start, took longer than [`SCRIPT_LIMIT`], or Windows ended it.
    pub code: Option<i32>,
    pub output: String,
}

/// What the verbs need from Windows, already elevated.
pub trait DriverSystem {
    /// Lets go of a lock when dropped.
    type Lock;
    /// The way to the guard. When it closes without [`DONE`], the verb was ended.
    type Guard;
    /// Start the guard: this program again, elevated too, running [`watch`].
    fn guard(&self) -> Option<Self::Guard>;
    fn tell(&self, guard: &mut Self::Guard, what: u8);
    /// Take one of [`LOCKS`], waiting a moment at most; `None`: something else holds it.
    fn lock(&self, name: &str) -> Option<Self::Lock>;
    /// The installed program's folder (HKLM's Apps entry), without a trailing `\`.
    fn install_dir(&self) -> Option<String>;
    fn entry(&self, path: &str) -> Entry;
    fn stream(&self) -> Stream;
    /// Whether another streaming host is installed (a folder without a program isn't one): it may
    /// use the same driver and certificate.
    fn other_host(&self) -> bool;
    /// Run a PowerShell script of the install folder, [`SCRIPT_LIMIT`] at most. `args` are this
    /// file's own text, never the caller's.
    fn script(&self, path: &str, args: &[&str]) -> ScriptRun;
    /// Remove a certificate from this PC's trusted ones ([`remove_certificate_script`]); whether
    /// it is gone.
    fn remove_certificate(&self, thumbprint: &str) -> bool;
    /// Whether [`RECORDS_KEY`] says Pyrovision added `name`.
    fn recorded(&self, name: &str) -> bool;
    /// Write `name`'s record, on the disk when this returns; whether it worked.
    fn record(&self, name: &str) -> bool;
    /// Delete a value of [`RECORDS_KEY`].
    fn forget(&self, name: &str);
    /// [`PRESENT_BEFORE`]; `None` when there is no snapshot.
    fn present_before(&self) -> Option<Vec<String>>;
    /// Whether `driver`'s device is there and disabled.
    fn disabled(&self, driver: Driver) -> bool;
    /// Enable `driver`'s device; whether Windows says it has to restart for that.
    fn enable(&self, driver: Driver) -> bool;
    /// Disable `driver`'s device; whether Windows says it has to restart for that.
    fn disable(&self, driver: Driver) -> bool;
    /// Wait a few seconds before the next try.
    fn pause(&self);
    /// Whether our service runs (or is starting).
    fn service_running(&self) -> bool;
    /// Start, stop or restart our service; whether it worked.
    fn service(&self, action: ServiceAction) -> bool;
    /// Wait, with a limit, until the engine answers; whether it did.
    fn engine_answers(&self) -> bool;
}

/// Takes a certificate out of the two stores a driver package's goes into.
pub fn remove_certificate_script(thumbprint: &str) -> String {
    format!(
        "foreach ($name in 'TrustedPublisher', 'Root') {{
$store = New-Object Security.Cryptography.X509Certificates.X509Store -ArgumentList $name, 'LocalMachine'
$store.Open('ReadWrite')
try {{
foreach ($c in $store.Certificates.Find('FindByThumbprint', {}, $false)) {{ $store.Remove($c) }}
}} finally {{ $store.Close() }}
}}",
        super::command::ps_quote(thumbprint)
    )
}

/// Every file of `driver`'s package, and the ownership script, is a plain file reached through
/// plain folders from `install_dir`; an optional one may be missing. `Err`: the first one that
/// isn't.
fn check_files(sys: &impl DriverSystem, install_dir: &str, driver: Driver) -> Result<(), String> {
    let p = package(driver);
    let files = p
        .files
        .iter()
        .chain(p.optional)
        .map(|f| format!(r"{}\{f}", p.dir))
        .chain([OWNERSHIP_SCRIPT.to_string()]);
    let optional = |path: &str| p.optional.iter().any(|f| path.ends_with(&format!(r"\{f}")));
    if sys.entry(install_dir) != Entry::Folder {
        return Err(format!("{install_dir} isn't a plain folder"));
    }
    for file in files {
        let parts: Vec<&str> = file.split('\\').collect();
        let mut path = install_dir.to_string();
        for (i, part) in parts.iter().enumerate() {
            path = format!(r"{path}\{part}");
            let (want, what) = if i + 1 == parts.len() {
                (Entry::File, "file")
            } else {
                (Entry::Folder, "folder")
            };
            let found = sys.entry(&path);
            if found != want && !(found == Entry::Missing && optional(&path)) {
                return Err(format!("{path} isn't a plain {what}"));
            }
        }
    }
    Ok(())
}

/// pnputil's exit codes when Windows' question about a driver's publisher wasn't answered with
/// Install: the setup errors for a signer nobody trusted (as Windows and as HRESULT), and
/// ERROR_CANCELLED.
const NOT_CONFIRMED: [i32; 6] = [
    0xE000_0242_u32 as i32,
    0xE000_0243_u32 as i32,
    0x800F_0242_u32 as i32,
    0x800F_0243_u32 as i32,
    0x8007_04C7_u32 as i32,
    1223,
];

/// What PowerShell printed, readable: without its colours, and without the XML it writes errors in
/// when it isn't told `-OutputFormat Text` (an element per line, a line break as `_x000A_`).
fn plain(output: &str) -> String {
    let mut text = output.to_string();
    if text.contains("#< CLIXML") {
        let mut inside = false;
        text.retain(|c| {
            let tag = inside || c == '<';
            inside = tag && c != '>';
            !tag
        });
        for (code, c) in [("_x000D_", "\r"), ("_x000A_", "\n"), ("_x001B_", "\u{1b}")] {
            text = text.replace(code, c);
        }
    }
    let mut parts = text.split("\u{1b}[");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |all, part| {
        let colour = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
        all + colour.strip_prefix('m').unwrap_or(colour)
    })
}

/// The number `word` starts with, whatever follows it.
fn leading_number(word: &str) -> Option<i64> {
    let digits = word.strip_prefix('-').unwrap_or(word);
    let end = digits.find(|c: char| !c.is_ascii_digit());
    let len = word.len() - digits.len() + end.unwrap_or(digits.len());
    word[..len].parse().ok()
}

/// Whether a failed script says so: by its exit code, or by pnputil's in what it printed.
/// PowerShell breaks an error's lines anywhere between words.
fn not_confirmed(run: &ScriptRun) -> bool {
    let output = plain(&run.output);
    let words: Vec<&str> = output.split_whitespace().collect();
    let said = words
        .windows(5)
        .filter(|w| w[..4] == ["failed", "with", "exit", "code"])
        .filter_map(|w| leading_number(w[4]))
        .any(|c| NOT_CONFIRMED.contains(&(c as i32)));
    run.code == Some(admin::EXIT_NOT_CONFIRMED) || said
}

/// How a verb ended: the exit code (`admin.rs`), and why when it isn't done.
type Ended = (i32, Option<String>);

/// Turn `driver` on or off.
pub fn switch(sys: &impl DriverSystem, driver: Driver, on: bool) -> Ended {
    let mut held = Vec::new();
    for name in LOCKS {
        let Some(lock) = sys.lock(name) else {
            return (admin::EXIT_BUSY, Some(format!("{name} is held")));
        };
        held.push(lock);
    }
    let Some(dir) = sys.install_dir() else {
        return (
            admin::EXIT_DRIVER_FILES,
            Some("Pyrovision's install folder is unknown".into()),
        );
    };
    if let Err(why) = check_files(sys, &dir, driver) {
        return (admin::EXIT_DRIVER_FILES, Some(why));
    }
    match sys.stream() {
        Stream::None => {}
        Stream::Running => return (admin::EXIT_STREAMING, Some("a stream runs".into())),
        Stream::Unknown => {
            return (
                admin::EXIT_STREAMING,
                Some("the engine didn't say whether a stream runs".into()),
            )
        }
    }
    let package = package(driver);
    if !on && !sys.recorded(package.record) {
        return (
            admin::EXIT_NOT_OURS,
            Some("there is no record that Pyrovision added the driver".into()),
        );
    }
    if !on && sys.other_host() {
        return (
            admin::EXIT_OTHER_HOST,
            Some("another streaming program may use this driver".into()),
        );
    }
    let Some(guard) = sys.guard() else {
        return failed("nothing would start the Pyrovision service again if this were ended");
    };
    let work = Work {
        sys,
        dir,
        driver,
        package,
        guard: RefCell::new(guard),
    };
    let ended = if on { work.turn_on() } else { work.turn_off() };
    work.tell(DONE);
    ended
}

/// The guard's work, in a process of its own: wait for the verb, which tells how far it is through
/// `verb`. A verb that was ended (Task Manager) took its driver script with it. A device that
/// script had disabled is enabled again, the streaming service comes back, and what the verb had
/// added is recorded as ours, so "off" can remove it.
pub fn watch(sys: &impl DriverSystem, mut verb: impl Read) -> Ended {
    let mut told = Vec::new();
    // Until the pipe closes: a pipe that can't be read is closed too
    let _ = verb.read_to_end(&mut told);
    if told.contains(&DONE) {
        return (admin::EXIT_OK, None);
    }
    // The verb may still be letting go of it. Taken for longer: another verb is at work, and the
    // snapshot is its own
    let lock = (0..3).find_map(|i| {
        if i > 0 {
            sys.pause();
        }
        sys.lock(LOCKS[0])
    });
    let driver = [Driver::Display, Driver::Gamepad]
        .into_iter()
        .find(|d| lock.is_some() && told.contains(&snapshot_byte(*d)));
    // Before the service: the engine looks for the controller's driver once per start. Once, so
    // a device that hangs doesn't keep the engine down
    let first = driver.map_or(Device::Fine, |d| bring_back(sys, d, 1));
    let ran = told.contains(&RAN);
    // More than once: a service that is still stopping can't start
    let start = || tries(sys, 20, || sys.service(ServiceAction::Start));
    let mut started = !ran || start();
    // Again: Windows may have finished the script's disabling only now
    let late = driver.is_some_and(|d| sys.disabled(d));
    let device = first.then(driver.map_or(Device::Fine, |d| bring_back(sys, d, 3)));
    if late && device == Device::Fine && ran && started {
        // For an engine that started without it, unless that cuts a stream
        if sys.engine_answers() && sys.stream() == Stream::None {
            // One that fails may have stopped it
            started = sys.service(ServiceAction::Restart) || start();
        }
    }
    // Last: the script can take minutes
    if let (Some(driver), Some(dir)) = (driver, sys.install_dir()) {
        if sys.present_before().is_some() {
            ownership(sys, &dir, &["-Action", "Record"]);
        }
        release(sys, &dir, &package(driver));
    }
    match (started, device) {
        (false, _) => failed("the Pyrovision service didn't start again"),
        (_, Device::Disabled) => (admin::EXIT_DRIVER_DISABLED, Some(STILL_DISABLED.into())),
        (_, Device::NeedsRestart) => (admin::EXIT_RESTART_WINDOWS, None),
        _ => (admin::EXIT_OK, None),
    }
}

/// `what` until it works, `times` at most.
fn tries(sys: &impl DriverSystem, times: usize, what: impl Fn() -> bool) -> bool {
    (0..times).any(|i| {
        if i > 0 {
            sys.pause();
        }
        what()
    })
}

const STILL_DISABLED: &str = "the driver's device is still disabled";

/// A driver's device after [`bring_back`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device {
    /// Enabled, or not there.
    Fine,
    /// Enabled once Windows restarts.
    NeedsRestart,
    Disabled,
}

impl Device {
    /// After a second look. A device that waits for the restart no longer reads as disabled, so
    /// that look alone would call it fine.
    fn then(self, next: Device) -> Device {
        match (self, next) {
            (Device::NeedsRestart, Device::Fine) => Device::NeedsRestart,
            _ => next,
        }
    }
}

/// Enable `driver`'s device if it is disabled: a script that was ended between disabling and
/// enabling it leaves it so, also after a restart, and then refuses to run again.
fn bring_back(sys: &impl DriverSystem, driver: Driver, times: usize) -> Device {
    if !sys.disabled(driver) {
        return Device::Fine;
    }
    let restart = Cell::new(false);
    let enabled = tries(sys, times, || {
        restart.set(sys.enable(driver));
        restart.get() || !sys.disabled(driver)
    });
    match (enabled, restart.get()) {
        (true, true) => Device::NeedsRestart,
        (true, false) => Device::Fine,
        (false, _) => Device::Disabled,
    }
}

/// Disable `driver`'s device again after a run that enabled it and didn't turn the driver on.
fn put_away(sys: &impl DriverSystem, driver: Driver) -> Device {
    if sys.disabled(driver) {
        return Device::Fine;
    }
    if sys.disable(driver) {
        return Device::NeedsRestart;
    }
    if !sys.disabled(driver) {
        eprintln!("pyrovision --admin: the driver's device was disabled before and is enabled now");
    }
    Device::Fine
}

/// Best effort: the script always exits 0, and what it wrote is read back.
fn ownership(sys: &impl DriverSystem, dir: &str, args: &[&str]) {
    sys.script(&format!(r"{dir}\{OWNERSHIP_SCRIPT}"), args);
}

/// Drop the records of what is really gone.
fn release(sys: &impl DriverSystem, dir: &str, package: &Package) {
    let mut names = package.record.to_string();
    if let Some(c) = &package.certificate {
        names = format!("{names},{}", c.record);
    }
    ownership(sys, dir, &["-Action", "Release", "-Names", &names]);
}

/// The version in the `DriverVer` line of a driver's INF, read as its script reads it.
pub fn inf_version(inf: &str) -> Option<[u16; 4]> {
    let mut in_version = false;
    let mut found = None;
    for line in inf.trim_start_matches('\u{feff}').lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_version = section.eq_ignore_ascii_case("Version");
        } else if let Some((key, value)) = line.split_once('=').filter(|_| in_version) {
            if key.trim().eq_ignore_ascii_case("DriverVer") {
                let version = driver_version(value.split_once(',')?.1)?;
                if found.replace(version).is_some() {
                    return None;
                }
            }
        }
    }
    found
}

/// A driver's version, `1.6.4.0`.
pub fn driver_version(text: &str) -> Option<[u16; 4]> {
    let parts: Option<Vec<u16>> = text.trim().split('.').map(|p| p.parse().ok()).collect();
    parts?.try_into().ok()
}

/// `driver`'s name in the ownership records, and its INF in the install folder.
pub fn record_and_inf(driver: Driver) -> (&'static str, String) {
    let p = package(driver);
    let inf = p.files.iter().find(|f| f.ends_with(".inf"));
    (p.record, format!(r"{}\{}", p.dir, inf.unwrap_or(&"")))
}

struct Work<'a, S: DriverSystem> {
    sys: &'a S,
    dir: String,
    driver: Driver,
    package: Package,
    guard: RefCell<S::Guard>,
}

impl<S: DriverSystem> Work<'_, S> {
    fn tell(&self, what: u8) {
        self.sys.tell(&mut self.guard.borrow_mut(), what);
    }

    fn turn_on(&self) -> Ended {
        let mut was_running = self.sys.service_running();
        // Windows' question can wait for minutes. A stream that started meanwhile would be cut
        // by the driver's script or by the restart, so none can start
        if let Err(why) = self.stop(was_running) {
            return self.finish(why, was_running);
        }
        let record = self.package.record;
        let replaces = self.replaced_certificate();
        ownership(self.sys, &self.dir, &["-Action", "Snapshot"]);
        // Without it nothing could say later whose driver this is, so "off" would refuse
        let Some(before) = self.sys.present_before() else {
            let why = "the drivers already on this PC couldn't be recorded";
            return self.finish(failed(why), was_running);
        };
        self.tell(snapshot_byte(self.driver));
        let adds = !before.iter().any(|n| n == record);
        // Before the change: if the PC goes down during it, "off" and the uninstall know whose
        // driver is left. Dropped below, or by either of them, when there is none
        if adds && !self.sys.record(record) {
            let why = "the driver couldn't be recorded as Pyrovision's";
            return self.finish(failed(why), was_running);
        }
        // By hand, or by a run that was cut off. The script refuses a disabled device, so it is
        // enabled either way
        let was_disabled = !adds && self.sys.disabled(self.driver);
        let first = match adds {
            true => Device::Fine,
            false => bring_back(self.sys, self.driver, 3),
        };
        let run = self.install(match replaces {
            Some(_) => &["-RemoveReplaced", "1"],
            None => &[],
        });
        let kept = run.code == Some(admin::EXIT_DRIVER_KEPT);
        let mut result = self.result(&run);
        let device = if adds {
            Device::Fine
        } else if first == Device::Disabled {
            // The script had no chance
            bring_back(self.sys, self.driver, 3)
        } else if was_disabled && (kept || result.is_err()) {
            first.then(put_away(self.sys, self.driver))
        } else {
            // Also after a script that ran out of time between disabling the device and enabling it
            first.then(bring_back(self.sys, self.driver, 3))
        };
        if kept {
            // Nothing was added, so there is nothing to take off or to record
            if adds {
                self.sys.forget(record);
            }
            self.sys.forget(PRESENT_BEFORE);
            let why = "another driver, as new or newer, stays".into();
            let code = match device {
                Device::NeedsRestart => admin::EXIT_FAILED_RESTART,
                _ => admin::EXIT_DRIVER_KEPT,
            };
            return self.finish((code, Some(why)), was_running);
        }
        let mut restart = device == Device::NeedsRestart;
        if result.is_err() {
            restart |= self.roll_back(&before);
        }
        // After a failure too: it claims what couldn't be taken off, for a later "off"
        ownership(self.sys, &self.dir, &["-Action", "Record"]);
        if result.is_err() && adds {
            release(self.sys, &self.dir, &self.package);
        }
        result = match (result, device) {
            // The script asked for the restart that enables the device, or Windows did
            (Ok(true), _) | (Ok(_), Device::NeedsRestart) => Ok(true),
            (result, Device::Disabled) => {
                let why = result.err().and_then(|(_, why)| why);
                let why = why.map_or(STILL_DISABLED.into(), |w| format!("{w}; {STILL_DISABLED}"));
                Err((admin::EXIT_DRIVER_DISABLED, Some(why)))
            }
            (Err((_, why)), _) if restart => Err((admin::EXIT_FAILED_RESTART, why)),
            (result, _) => result,
        };
        if let (Ok(false), Some(c)) = (&result, replaces) {
            // It went with the old driver. A record left behind would claim it for "off" after
            // another program added it
            let args = ["-Action", "Release", "-Names", c.record];
            ownership(self.sys, &self.dir, &args);
        }
        // The engine looks for the gamepad driver once per start, so one started meanwhile needs
        // another, unless that cuts a stream
        if result == Ok(false) && self.sys.service_running() {
            let stopped = self.sys.engine_answers()
                && self.sys.stream() == Stream::None
                && self.stop(true).is_ok();
            if !stopped {
                return (
                    admin::EXIT_ON_AT_NEXT_START,
                    Some("the Pyrovision service was started meanwhile".into()),
                );
            }
            was_running = true;
        }
        let ended = match ended(result) {
            (admin::EXIT_OK, _) if !self.sys.recorded(record) => (
                admin::EXIT_ON_NOT_OURS,
                Some("there is no record that Pyrovision added the driver".into()),
            ),
            ended => ended,
        };
        self.finish(ended, was_running)
    }

    /// The certificate of the driver this one replaces, when both are recorded as ours: the
    /// driver's script then removes both. They stay when another streaming host may use them.
    fn replaced_certificate(&self) -> Option<&Certificate> {
        let c = self.package.certificate.as_ref()?;
        let ours = self.sys.recorded(self.package.record) && self.sys.recorded(c.record);
        (ours && !self.sys.other_host()).then_some(c)
    }

    /// Take off what this run added: a driver or a certificate in `before` stays. Whether Windows
    /// has to restart for it.
    fn roll_back(&self, before: &[String]) -> bool {
        let added = |name: &str| !before.iter().any(|n| n == name);
        let restart = added(self.package.record) && self.result(&self.uninstall()) == Ok(true);
        // Not left to the driver's script: it takes the certificate off only with the driver
        if let Some(c) = &self.package.certificate {
            if added(c.record) && !self.sys.remove_certificate(c.thumbprint) {
                eprintln!("pyrovision --admin: the driver's certificate is still trusted");
            }
        }
        restart
    }

    fn turn_off(&self) -> Ended {
        let was_running = self.sys.service_running();
        // The engine holds the driver open, and a driver in use needs a restart to go
        if let Err(why) = self.stop(was_running) {
            return self.finish(why, was_running);
        }
        let run = self.uninstall();
        release(self.sys, &self.dir, &self.package);
        let ended = match ended(self.result(&run)) {
            (admin::EXIT_OK, _) if self.sys.recorded(self.package.record) => {
                failed("the driver is still on this PC")
            }
            ended => ended,
        };
        self.finish(ended, was_running)
    }

    fn stop(&self, running: bool) -> Result<(), Ended> {
        if running {
            self.tell(RAN);
        }
        if running && !self.sys.service(ServiceAction::Stop) {
            return Err(failed("the Pyrovision service didn't stop"));
        }
        Ok(())
    }

    fn install(&self, args: &[&str]) -> ScriptRun {
        let script = format!(r"{}\{}\install.ps1", self.dir, self.package.dir);
        self.sys.script(&script, args)
    }

    fn uninstall(&self) -> ScriptRun {
        match &self.package.certificate {
            // A certificate that was trusted before Pyrovision stays
            Some(c) => {
                let owned = if self.sys.recorded(c.record) {
                    "1"
                } else {
                    "0"
                };
                self.install(&["-Uninstall", "-CertificateOwned", owned])
            }
            None => self.install(&["-Uninstall", "-RemoveDriverStorePackage", "1"]),
        }
    }

    /// `Ok(true)`: done once Windows restarts.
    fn result(&self, run: &ScriptRun) -> Result<bool, Ended> {
        match run.code {
            Some(0) => Ok(run.output.contains(self.package.restart_marker)),
            Some(admin::EXIT_RESTART_WINDOWS) => Ok(true),
            code => {
                let why = format!(
                    "the driver's script ended with {}: {}",
                    code.map_or("no exit code".to_string(), |c| format!("exit code {c}")),
                    run.output.trim()
                );
                let code = if not_confirmed(run) {
                    admin::EXIT_NOT_CONFIRMED
                } else {
                    admin::EXIT_FAILED
                };
                Err((code, Some(why)))
            }
        }
    }

    /// Bring the service back when it ran before; how the verb ended, with that in it.
    fn finish(&self, (code, why): Ended, was_running: bool) -> Ended {
        let back = !was_running
            || ((self.sys.service(ServiceAction::Start) || self.sys.service_running())
                && self.sys.engine_answers());
        // The restart brings the service back too
        let restart = [admin::EXIT_RESTART_WINDOWS, admin::EXIT_FAILED_RESTART].contains(&code);
        if back || restart {
            return (code, why);
        }
        let down = "the Pyrovision service didn't come back";
        let why = why.map_or(down.into(), |w| format!("{w}; {down}"));
        (admin::ENGINE_DOWN + code, Some(why))
    }
}

fn ended(result: Result<bool, Ended>) -> Ended {
    match result {
        Err(ended) => ended,
        Ok(true) => (admin::EXIT_RESTART_WINDOWS, None),
        Ok(false) => (admin::EXIT_OK, None),
    }
}

fn failed(why: &str) -> Ended {
    (admin::EXIT_FAILED, Some(why.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;

    const DIR: &str = r"C:\Program Files\Pyrovision";

    const CERT: &str = "SunshineVirtualDisplayCert";

    struct Fake {
        dir: Option<String>,
        entries: HashMap<String, Entry>,
        stream: Stream,
        /// The drivers and certificates on the PC, and the records of ours.
        present: RefCell<HashSet<String>>,
        records: RefCell<HashSet<String>>,
        before: RefCell<Option<Vec<String>>>,
        snapshot_fails: bool,
        /// The registry takes no record.
        record_fails: bool,
        /// Whether the device is disabled, `install.ps1` leaves it so, and Windows enables it.
        disabled: Cell<bool>,
        install_disables: bool,
        enable_fails: bool,
        /// Windows enables it at its next restart.
        enable_restarts: bool,
        /// Until then the device reads as waiting for the restart, not as disabled.
        enable_waits: bool,
        /// Windows disables it once the service starts.
        disabled_late: Cell<bool>,
        /// The PC goes down at the end of `install.ps1`.
        power_fails: Cell<bool>,
        pauses: Cell<usize>,
        /// The pause in which whatever holds the locks lets go; 0: none.
        lock_freed_after: usize,
        /// What `install.ps1` ends with, and whether it adds or removes its driver.
        install: (Option<i32>, &'static str, bool),
        uninstall: (i32, &'static str, bool),
        running: Cell<bool>,
        answers: bool,
        /// Someone starts the service while `install.ps1` runs.
        started_meanwhile: bool,
        /// What the engine says once it was started meanwhile.
        stream_then: Stream,
        service_works: bool,
        /// A restart stops the service and doesn't start it again.
        restart_fails: bool,
        /// Nor does a start after that.
        then_stays_down: bool,
        other_host: bool,
        guard_fails: bool,
        /// What the guard was told.
        told: Rc<RefCell<Vec<u8>>>,
        steps: RefCell<Vec<String>>,
        /// The locks held now, by a verb or by something else.
        locks: Rc<RefCell<HashSet<String>>>,
    }

    struct FakeLock(String, Rc<RefCell<HashSet<String>>>);

    impl Drop for FakeLock {
        fn drop(&mut self) {
            self.1.borrow_mut().remove(&self.0);
        }
    }

    impl Fake {
        /// Both packages installed, nothing streaming.
        fn new() -> Fake {
            let mut entries = HashMap::from([(DIR.to_string(), Entry::Folder)]);
            let files = [Driver::Display, Driver::Gamepad]
                .into_iter()
                .flat_map(|d| {
                    let p = package(d);
                    p.files.iter().map(move |f| format!(r"{}\{f}", p.dir))
                })
                .chain([OWNERSHIP_SCRIPT.to_string()]);
            for f in files {
                let full = format!(r"{DIR}\{f}");
                let mut at = full.as_str();
                while let Some(i) = at.rfind('\\').filter(|i| *i > DIR.len()) {
                    at = &at[..i];
                    entries.insert(at.to_string(), Entry::Folder);
                }
                entries.insert(full.clone(), Entry::File);
            }
            Fake {
                dir: Some(DIR.into()),
                entries,
                stream: Stream::None,
                present: RefCell::default(),
                records: RefCell::default(),
                before: RefCell::default(),
                snapshot_fails: false,
                record_fails: false,
                disabled: Cell::new(false),
                install_disables: false,
                enable_fails: false,
                enable_restarts: false,
                enable_waits: false,
                disabled_late: Cell::new(false),
                power_fails: Cell::new(false),
                pauses: Cell::new(0),
                lock_freed_after: 0,
                install: (Some(0), "", true),
                uninstall: (0, "", true),
                running: Cell::new(true),
                answers: true,
                started_meanwhile: false,
                stream_then: Stream::None,
                service_works: true,
                restart_fails: false,
                then_stays_down: false,
                other_host: false,
                guard_fails: false,
                told: Rc::default(),
                steps: RefCell::default(),
                locks: Rc::default(),
            }
        }

        /// `names` are on the PC, put there by Pyrovision or not.
        fn having(self, names: &[&str], ours: bool) -> Fake {
            let names = names.iter().map(|n| n.to_string());
            self.present.borrow_mut().extend(names.clone());
            if ours {
                self.records.borrow_mut().extend(names);
            }
            self
        }

        fn is_present(&self, name: &str) -> bool {
            self.present.borrow().contains(name)
        }

        fn steps(&self) -> Vec<String> {
            self.steps.borrow().clone()
        }

        fn with(mut self, path: &str, entry: Entry) -> Fake {
            self.entries.insert(format!(r"{DIR}\{path}"), entry);
            self
        }
    }

    impl DriverSystem for Fake {
        type Lock = FakeLock;
        type Guard = Rc<RefCell<Vec<u8>>>;
        fn guard(&self) -> Option<Self::Guard> {
            self.told.take();
            (!self.guard_fails).then(|| self.told.clone())
        }
        fn tell(&self, guard: &mut Self::Guard, what: u8) {
            guard.borrow_mut().push(what);
        }
        fn other_host(&self) -> bool {
            self.other_host
        }
        fn lock(&self, name: &str) -> Option<FakeLock> {
            let free = self.locks.borrow_mut().insert(name.to_string());
            free.then(|| FakeLock(name.to_string(), self.locks.clone()))
        }
        fn install_dir(&self) -> Option<String> {
            self.dir.clone()
        }
        fn entry(&self, path: &str) -> Entry {
            self.entries.get(path).copied().unwrap_or(Entry::Missing)
        }
        fn stream(&self) -> Stream {
            if self.steps().is_empty() {
                self.stream
            } else {
                self.stream_then
            }
        }
        /// `driver-ownership.ps1` and both `install.ps1`, as far as the records go.
        fn script(&self, path: &str, args: &[&str]) -> ScriptRun {
            assert!(self.locks.borrow().contains(LOCKS[0]));
            let file = path.strip_prefix(&format!(r"{DIR}\")).unwrap();
            self.steps
                .borrow_mut()
                .push(format!("{file} {}", args.join(" ")).trim().to_string());
            let mut present = self.present.borrow_mut();
            let mut records = self.records.borrow_mut();
            let mut before = self.before.borrow_mut();
            let ended = |code, output: &str| ScriptRun {
                code,
                output: output.into(),
            };
            let done = |code, output: &str| ended(Some(code), output);
            if file == OWNERSHIP_SCRIPT {
                match args[1] {
                    "Snapshot" if self.snapshot_fails => {}
                    "Snapshot" => *before = Some(present.iter().cloned().collect()),
                    "Record" => {
                        let before = before.take().unwrap();
                        records.extend(present.iter().filter(|n| !before.contains(n)).cloned());
                    }
                    "Release" => {
                        for n in args[3].split(',') {
                            if !present.contains(n) {
                                records.remove(n);
                            }
                        }
                    }
                    other => panic!("{other}"),
                }
                return done(0, "");
            }
            let record = if file.starts_with(r"drivers\sunshine\") {
                "SunshineVirtualDisplay"
            } else {
                "VhfGamepad"
            };
            if args.contains(&"-Uninstall") {
                if self.uninstall.2 {
                    present.remove(record);
                    if args.ends_with(&["-CertificateOwned", "1"]) {
                        present.remove(CERT);
                    }
                }
                done(self.uninstall.0, self.uninstall.1)
            } else {
                // Nobody can start a stream while Windows asks
                assert!(!self.running.get());
                let driver = match record {
                    "VhfGamepad" => Driver::Gamepad,
                    _ => Driver::Display,
                };
                assert!(self.told.borrow().contains(&snapshot_byte(driver)));
                self.running.set(self.started_meanwhile);
                if self.disabled.get() {
                    return done(1, "the device is disabled");
                }
                self.disabled.set(self.install_disables);
                // The certificate of the driver this one replaces; ours brings none
                if args == ["-RemoveReplaced", "1"] && self.install.0 == Some(0) {
                    present.remove(CERT);
                }
                if self.install.2 {
                    present.insert(record.into());
                    if record == "SunshineVirtualDisplay" {
                        present.insert(CERT.into());
                    }
                }
                if self.power_fails.take() {
                    panic!("the PC went down");
                }
                ended(self.install.0, self.install.1)
            }
        }
        fn remove_certificate(&self, thumbprint: &str) -> bool {
            let c = package(Driver::Display).certificate.unwrap();
            assert_eq!(c.thumbprint, thumbprint);
            self.present.borrow_mut().remove(c.record);
            true
        }
        fn recorded(&self, name: &str) -> bool {
            self.records.borrow().contains(name)
        }
        fn record(&self, name: &str) -> bool {
            if !self.record_fails {
                self.records.borrow_mut().insert(name.into());
            }
            !self.record_fails
        }
        fn forget(&self, name: &str) {
            if name == PRESENT_BEFORE {
                self.before.take();
            } else {
                self.records.borrow_mut().remove(name);
            }
        }
        fn disabled(&self, _: Driver) -> bool {
            self.disabled.get()
        }
        fn enable(&self, _: Driver) -> bool {
            self.steps.borrow_mut().push("Enable".into());
            let refused = self.enable_restarts && !self.enable_waits;
            self.disabled.set(self.enable_fails || refused);
            self.enable_restarts
        }
        fn disable(&self, _: Driver) -> bool {
            self.steps.borrow_mut().push("Disable".into());
            self.disabled.set(true);
            false
        }
        fn pause(&self) {
            self.pauses.set(self.pauses.get() + 1);
            if self.pauses.get() == self.lock_freed_after {
                self.locks.borrow_mut().clear();
            }
        }
        fn present_before(&self) -> Option<Vec<String>> {
            self.before.borrow().clone()
        }
        fn service_running(&self) -> bool {
            self.running.get()
        }
        fn service(&self, action: ServiceAction) -> bool {
            // The guard knows before anything stops
            assert!(action != ServiceAction::Stop || self.told.borrow().contains(&RAN));
            self.steps.borrow_mut().push(format!("{action:?}"));
            let restarted = || self.steps.borrow().contains(&"Restart".into());
            if self.restart_fails
                && (action == ServiceAction::Restart || self.then_stays_down && restarted())
            {
                self.running.set(false);
                return false;
            }
            if self.service_works {
                self.running.set(action != ServiceAction::Stop);
            }
            if self.disabled_late.take() {
                self.disabled.set(true);
            }
            self.service_works
        }
        fn engine_answers(&self) -> bool {
            self.steps.borrow_mut().push("answers".into());
            self.answers
        }
    }

    #[test]
    fn no_release_build_offers_a_driver_yet() {
        // True shows the row in the window too: after the driver scripts and a VM test
        assert!(!switch_ready(Driver::Display) && !switch_ready(Driver::Gamepad));
    }

    #[test]
    fn only_plain_files_of_the_install_folder_are_used() {
        let code = |f: &Fake, d| switch(f, d, true).0;
        assert_ne!(
            code(&Fake::new(), Driver::Display),
            admin::EXIT_DRIVER_FILES
        );
        assert_ne!(
            code(&Fake::new(), Driver::Gamepad),
            admin::EXIT_DRIVER_FILES
        );
        for (path, entry) in [
            ("drivers", Entry::Link),
            (r"drivers\sunshine", Entry::Link),
            (r"drivers\sunshine\install.ps1", Entry::Link),
            (r"drivers\sunshine\install.ps1", Entry::Missing),
            (r"drivers\sunshine\nefconc.exe", Entry::Missing),
            (
                r"drivers\sunshine\SunshineVirtualDisplayDriver.cat",
                Entry::Folder,
            ),
            (
                r"drivers\sunshine\SunshineVirtualDisplayDriver.cer",
                Entry::Link,
            ),
            ("scripts", Entry::Link),
            (OWNERSHIP_SCRIPT, Entry::Missing),
        ] {
            let f = Fake::new().with(path, entry);
            assert_eq!(
                code(&f, Driver::Display),
                admin::EXIT_DRIVER_FILES,
                "{path} {entry:?}"
            );
        }
        let f = Fake::new().with(r"drivers\vhf-gamepad\driver", Entry::Link);
        assert_eq!(code(&f, Driver::Gamepad), admin::EXIT_DRIVER_FILES);
        assert_ne!(code(&f, Driver::Display), admin::EXIT_DRIVER_FILES);
        let mut f = Fake::new();
        f.entries.insert(DIR.into(), Entry::Link);
        assert_eq!(code(&f, Driver::Display), admin::EXIT_DRIVER_FILES);
        f.dir = None;
        assert_eq!(code(&f, Driver::Display), admin::EXIT_DRIVER_FILES);
    }

    #[test]
    fn a_stream_or_a_silent_engine_refuses() {
        for on in [true, false] {
            for stream in [Stream::Running, Stream::Unknown] {
                let f = Fake {
                    stream,
                    ..Fake::new()
                };
                assert_eq!(switch(&f, Driver::Display, on).0, admin::EXIT_STREAMING);
                assert_eq!(switch(&f, Driver::Gamepad, on).0, admin::EXIT_STREAMING);
            }
        }
    }

    #[test]
    fn one_verb_or_installation_at_a_time() {
        for name in LOCKS {
            let f = Fake::new().having(&["VhfGamepad"], true);
            let other = f.lock(name).unwrap();
            for on in [true, false] {
                assert_eq!(switch(&f, Driver::Display, on).0, admin::EXIT_BUSY);
                assert_eq!(switch(&f, Driver::Gamepad, on).0, admin::EXIT_BUSY);
            }
            assert!(f.steps().is_empty(), "{:?}", f.steps());
            drop(other);
            assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::EXIT_OK);
            assert!(f.locks.borrow().is_empty());
        }
    }

    #[test]
    fn refusals_change_nothing() {
        for f in [
            Fake {
                stream: Stream::Running,
                ..Fake::new()
            },
            Fake::new().with(OWNERSHIP_SCRIPT, Entry::Link),
        ] {
            switch(&f, Driver::Display, true);
            switch(&f, Driver::Display, false);
            assert!(f.steps().is_empty(), "{:?}", f.steps());
        }
    }

    #[test]
    fn on_then_off_leaves_nothing() {
        let f = Fake::new();
        assert_eq!(switch(&f, Driver::Display, true), (admin::EXIT_OK, None));
        assert!(f.recorded("SunshineVirtualDisplay"));
        assert_eq!(
            f.steps.take(),
            [
                "Stop",
                r"scripts\driver-ownership.ps1 -Action Snapshot",
                r"drivers\sunshine\install.ps1",
                r"scripts\driver-ownership.ps1 -Action Record",
                "Start",
                "answers",
            ]
        );
        assert_eq!(switch(&f, Driver::Display, false), (admin::EXIT_OK, None));
        assert!(f.present.borrow().is_empty() && f.records.borrow().is_empty());
        assert_eq!(
            f.steps.take(),
            [
                "Stop",
                r"drivers\sunshine\install.ps1 -Uninstall -CertificateOwned 1",
                r"scripts\driver-ownership.ps1 -Action Release -Names SunshineVirtualDisplay,SunshineVirtualDisplayCert",
                "Start",
                "answers",
            ]
        );
        assert_eq!(switch(&f, Driver::Gamepad, true).0, admin::EXIT_OK);
        assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::EXIT_OK);
        assert!(f.present.borrow().is_empty() && f.records.borrow().is_empty());
        assert!(f.steps().contains(
            &r"drivers\vhf-gamepad\install.ps1 -Uninstall -RemoveDriverStorePackage 1".to_string()
        ));
    }

    #[test]
    fn a_failed_on_takes_off_only_what_it_added() {
        // Declined or refused halfway: the half goes
        let f = Fake {
            install: (Some(1), "declined", true),
            ..Fake::new()
        };
        let (code, why) = switch(&f, Driver::Display, true);
        assert_eq!(code, admin::EXIT_FAILED);
        assert!(why.unwrap().contains("declined"));
        assert!(f.present.borrow().is_empty() && f.records.borrow().is_empty());
        // The service ran before, so it runs again
        assert!(f.steps().ends_with(&["Start".into(), "answers".into()]));

        // An update that fails keeps the driver that was there, ours or not
        for ours in [true, false] {
            let f = Fake {
                install: (Some(1), "", false),
                ..Fake::new()
            }
            .having(&["SunshineVirtualDisplay"], ours);
            assert_eq!(switch(&f, Driver::Display, true).0, admin::EXIT_FAILED);
            assert!(f.is_present("SunshineVirtualDisplay"));
            assert_eq!(f.recorded("SunshineVirtualDisplay"), ours);
        }

        // What couldn't be taken off is ours, so a later "off" can
        let f = Fake {
            install: (Some(1), "", true),
            uninstall: (1, "", false),
            ..Fake::new()
        };
        assert_eq!(switch(&f, Driver::Gamepad, true).0, admin::EXIT_FAILED);
        assert!(f.recorded("VhfGamepad"));
    }

    #[test]
    fn a_failed_on_leaves_no_new_trusted_certificate() {
        let display = "SunshineVirtualDisplay";
        for (had, stays) in [
            (&[][..], &[][..]),
            // Trusted before, by the user or another host
            (&[CERT][..], &[CERT][..]),
            // A failed update of a driver that trusted no certificate
            (&[display][..], &[display][..]),
            (&[display, CERT][..], &[display, CERT][..]),
        ] {
            let f = Fake {
                install: (Some(1), "the device didn't start", true),
                ..Fake::new()
            }
            .having(had, false);
            assert_eq!(switch(&f, Driver::Display, true).0, admin::EXIT_FAILED);
            let stays: HashSet<String> = stays.iter().map(|n| n.to_string()).collect();
            assert_eq!(*f.present.borrow(), stays, "{had:?}");
            assert!(f.records.borrow().is_empty(), "{had:?}");
        }
    }

    #[test]
    fn the_certificate_is_the_one_the_ownership_script_looks_for() {
        let c = package(Driver::Display).certificate.unwrap();
        let line = format!("'{}' = '{}'", c.record, c.thumbprint);
        let ownership = super::super::engine_installer_file(
            "src_assets/windows/misc/migration/driver-ownership.ps1",
        );
        assert!(ownership.contains(&line), "{line}");
        let script = remove_certificate_script(c.thumbprint);
        assert!(script.contains(&format!("'FindByThumbprint', '{}', $false", c.thumbprint)));
        assert!(script.contains("'TrustedPublisher', 'Root'"));
    }

    #[test]
    fn the_gamepad_files_are_the_ones_its_script_needs() {
        let script = super::super::engine_installer_file(
            "src_assets/windows/drivers/vhf-gamepad/install.ps1",
        );
        let list = script.split_once("$packageFiles = @(").unwrap().1;
        let list = list.split_once(')').unwrap().0;
        let needs: Vec<String> = list
            .split('\'')
            .skip(1)
            .step_by(2)
            .map(|f| f.replace('/', r"\"))
            .collect();
        let p = package(Driver::Gamepad);
        assert_eq!(p.files[0], "install.ps1");
        assert_eq!(p.files[1..], needs[..]);
    }

    #[test]
    fn on_is_never_ok_without_a_record() {
        for driver in [Driver::Display, Driver::Gamepad] {
            // "Off" could never take it away again, so it isn't installed
            let f = Fake {
                record_fails: true,
                ..Fake::new()
            };
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_FAILED);
            assert!(f.present.borrow().is_empty(), "{:?}", f.present);
            assert!(!f.steps().join("\n").contains("install.ps1"));

            // Another program's: it stays that program's
            let name = package(driver).record;
            let f = Fake::new().having(&[name], false);
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_ON_NOT_OURS);
            assert!(f.is_present(name) && !f.recorded(name));
            assert_eq!(switch(&f, driver, false).0, admin::EXIT_NOT_OURS);

            // Ours already
            let f = Fake::new().having(&[name], true);
            assert_eq!(switch(&f, driver, true), (admin::EXIT_OK, None));
        }
    }

    #[test]
    fn no_snapshot_no_install() {
        let f = Fake {
            snapshot_fails: true,
            ..Fake::new()
        };
        assert_eq!(switch(&f, Driver::Display, true).0, admin::EXIT_FAILED);
        assert_eq!(
            f.steps(),
            [
                "Stop",
                r"scripts\driver-ownership.ps1 -Action Snapshot",
                "Start",
                "answers",
            ]
        );
    }

    #[test]
    fn a_stream_started_meanwhile_is_not_cut() {
        for (stream_then, code, stops) in [
            (Stream::Running, admin::EXIT_ON_AT_NEXT_START, 1),
            (Stream::Unknown, admin::EXIT_ON_AT_NEXT_START, 1),
            (Stream::None, admin::EXIT_OK, 2),
        ] {
            // Also when it didn't run before
            for running in [true, false] {
                let f = Fake {
                    started_meanwhile: true,
                    stream_then,
                    running: Cell::new(running),
                    ..Fake::new()
                };
                assert_eq!(switch(&f, Driver::Gamepad, true).0, code);
                assert!(f.recorded("VhfGamepad") && f.running.get());
                let stopped = f.steps().iter().filter(|s| *s == "Stop").count();
                assert_eq!(stopped, stops - usize::from(!running), "{:?}", f.steps());
            }
        }
    }

    #[test]
    fn off_removes_only_our_driver_and_our_certificate() {
        let f = Fake::new().having(&["SunshineVirtualDisplay"], false);
        assert_eq!(switch(&f, Driver::Display, false).0, admin::EXIT_NOT_OURS);
        assert!(f.steps().is_empty());

        for ours in [true, false] {
            let f = Fake::new()
                .having(&["SunshineVirtualDisplay"], true)
                .having(&[CERT], ours);
            assert_eq!(switch(&f, Driver::Display, false).0, admin::EXIT_OK);
            assert_eq!(f.is_present(CERT), !ours);
        }

        // The script says done, but Windows still has the driver
        let f = Fake {
            uninstall: (0, "", false),
            ..Fake::new()
        }
        .having(&["VhfGamepad"], true);
        assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::EXIT_FAILED);
        assert!(f.recorded("VhfGamepad"));
        assert!(f.steps().ends_with(&["Start".into(), "answers".into()]));
    }

    #[test]
    fn a_restart_is_read_from_the_code_or_the_marker() {
        for (driver, code, output) in [
            (Driver::Gamepad, admin::EXIT_RESTART_WINDOWS, ""),
            (Driver::Display, admin::EXIT_RESTART_WINDOWS, ""),
            (Driver::Display, 0, "x VIRTUAL_DISPLAY_RESTART_REQUIRED: y"),
        ] {
            let f = Fake {
                install: (Some(code), output, true),
                // Still listed until the restart
                uninstall: (code, output, false),
                ..Fake::new()
            };
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_RESTART_WINDOWS);
            assert_eq!(switch(&f, driver, false).0, admin::EXIT_RESTART_WINDOWS);
        }
    }

    #[test]
    fn the_service_comes_back_only_if_it_ran() {
        let f = Fake {
            running: Cell::new(false),
            ..Fake::new()
        };
        assert_eq!(switch(&f, Driver::Gamepad, true).0, admin::EXIT_OK);
        assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::EXIT_OK);
        assert!(f.steps().iter().all(|s| s.contains(".ps1")));

        let f = Fake {
            answers: false,
            ..Fake::new()
        };
        assert_eq!(switch(&f, Driver::Gamepad, true).0, admin::ENGINE_DOWN);
        assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::ENGINE_DOWN);

        let f = Fake {
            service_works: false,
            ..Fake::new()
        };
        // It couldn't be stopped: no driver is added, and one that is there stays
        assert_eq!(switch(&f, Driver::Gamepad, true).0, admin::EXIT_FAILED);
        assert!(!f.is_present("VhfGamepad"));
        let f = f.having(&["VhfGamepad"], true);
        assert_eq!(switch(&f, Driver::Gamepad, false).0, admin::EXIT_FAILED);
        assert!(f.is_present("VhfGamepad"));
    }

    #[test]
    fn a_failure_says_that_streaming_is_down_too() {
        for (driver, name) in [
            (Driver::Display, "SunshineVirtualDisplay"),
            (Driver::Gamepad, "VhfGamepad"),
        ] {
            for answers in [true, false] {
                let f = Fake {
                    install: (Some(1), "refused", true),
                    uninstall: (1, "in use", false),
                    answers,
                    ..Fake::new()
                };
                let want = if answers {
                    admin::EXIT_FAILED
                } else {
                    admin::ENGINE_DOWN + admin::EXIT_FAILED
                };
                let (code, why) = switch(&f, driver, true);
                assert_eq!(code, want);
                assert!(why.unwrap().contains("refused"));
                let f = f.having(&[name], true);
                let (code, why) = switch(&f, driver, false);
                assert_eq!(code, want);
                assert!(why.unwrap().contains("in use"));
            }
        }
    }

    #[test]
    fn a_script_out_of_time_is_rolled_back() {
        let f = Fake {
            install: (None, "", true),
            ..Fake::new()
        };
        assert_eq!(switch(&f, Driver::Display, true).0, admin::EXIT_FAILED);
        assert!(f.present.borrow().is_empty() && f.records.borrow().is_empty());
        assert!(f.running.get() && f.locks.borrow().is_empty());
    }

    #[test]
    fn another_driver_that_stays_is_no_success_and_no_failure() {
        for driver in [Driver::Display, Driver::Gamepad] {
            let name = package(driver).record;
            for (answers, want) in [
                (true, admin::EXIT_DRIVER_KEPT),
                (false, admin::ENGINE_DOWN + admin::EXIT_DRIVER_KEPT),
            ] {
                let f = Fake {
                    install: (Some(admin::EXIT_DRIVER_KEPT), "", false),
                    answers,
                    ..Fake::new()
                }
                .having(&[name], false);
                assert_eq!(switch(&f, driver, true).0, want);
                assert!(f.is_present(name) && !f.recorded(name));
                let steps = f.steps().join("\n");
                assert!(!steps.contains("-Uninstall") && !steps.contains("Record"));
            }
        }
    }

    #[test]
    fn an_update_removes_the_old_certificate_only_when_both_are_ours() {
        const RUN: &str = r"drivers\sunshine\install.ps1";
        const DISPLAY: &str = "SunshineVirtualDisplay";
        let release = format!("{OWNERSHIP_SCRIPT} -Action Release -Names {CERT}");
        for (driver_ours, cert_ours, other_host) in [
            (true, true, false),
            (true, true, true),
            (true, false, false),
            (false, true, false),
            (false, false, false),
        ] {
            let removes = driver_ours && cert_ours && !other_host;
            let f = Fake {
                // Ours brings no certificate
                install: (Some(0), "", false),
                other_host,
                ..Fake::new()
            }
            .having(&[DISPLAY], driver_ours)
            .having(&[CERT], cert_ours);
            switch(&f, Driver::Display, true);
            let run = format!("{RUN} -RemoveReplaced 1");
            assert_eq!(f.steps().contains(&run), removes);
            assert_eq!(f.steps().contains(&release), removes);
            assert_eq!(f.is_present(CERT), !removes);
            assert_eq!(f.recorded(CERT), cert_ours && !removes);
            assert_eq!(f.recorded(DISPLAY), driver_ours);
        }
        // No update made, or only after the restart: the record stays with the certificate
        for (code, output) in [
            (1, ""),
            (0, "VIRTUAL_DISPLAY_RESTART_REQUIRED"),
            (admin::EXIT_DRIVER_KEPT, ""),
        ] {
            let f = Fake {
                install: (Some(code), output, false),
                ..Fake::new()
            }
            .having(&[DISPLAY, CERT], true);
            switch(&f, Driver::Display, true);
            assert!(!f.steps().contains(&release));
            assert!(f.recorded(CERT));
        }
        // The controller's has no certificate to remove
        let f = Fake::new().having(&["VhfGamepad", CERT], true);
        switch(&f, Driver::Gamepad, true);
        assert!(!f.steps().join("\n").contains("-RemoveReplaced"));
    }

    #[test]
    fn a_verb_that_is_ended_leaves_the_service_running() {
        let ended = |told: &[u8], f: &Fake| watch(f, told);
        let half_done = || {
            let f = Fake::new();
            f.running.set(false);
            f.before.replace(Some(Vec::new()));
            f.having(&["VhfGamepad"], false)
        };
        let settled = [
            format!("{OWNERSHIP_SCRIPT} -Action Record"),
            format!("{OWNERSHIP_SCRIPT} -Action Release -Names VhfGamepad"),
        ];

        // The service first: the script can take minutes
        let f = half_done();
        let told = [RAN, GAMEPAD_SNAPSHOT];
        assert_eq!(ended(&told, &f), (admin::EXIT_OK, None));
        assert_eq!(f.steps(), [&["Start".to_string()][..], &settled].concat());
        assert!(f.running.get() && f.recorded("VhfGamepad"));
        // It had recorded its driver and added none
        let f = Fake::new();
        f.before.replace(Some(Vec::new()));
        f.record("VhfGamepad");
        ended(&told, &f);
        assert!(!f.recorded("VhfGamepad"));
        // Before its snapshot: the one that is there is an older run's
        let f = half_done();
        ended(&[RAN], &f);
        assert_eq!(f.steps(), ["Start"]);
        // It didn't run before the verb
        let f = half_done();
        ended(&[GAMEPAD_SNAPSHOT], &f);
        assert_eq!(f.steps(), settled);
        // The next verb is already at work
        let f = half_done();
        let _next = f.lock(LOCKS[0]);
        f.disabled.set(true);
        ended(&told, &f);
        assert_eq!(f.steps(), ["Start"]);
        // Done, or it never began
        for told in [&[RAN, GAMEPAD_SNAPSHOT, DONE][..], &[]] {
            let f = half_done();
            assert_eq!(ended(told, &f), (admin::EXIT_OK, None));
            assert!(f.steps().is_empty());
        }
        let f = Fake {
            service_works: false,
            ..Fake::new()
        };
        // A service that is still stopping gets time between the tries. The rest is done anyway
        f.before.replace(Some(Vec::new()));
        assert_eq!(ended(&told, &f).0, admin::EXIT_FAILED);
        assert_eq!(f.pauses.get(), 19);
        assert!(f.steps().ends_with(&settled));
    }

    #[test]
    fn a_verb_that_is_ended_leaves_no_disabled_device() {
        for (told, name) in [
            (DISPLAY_SNAPSHOT, "SunshineVirtualDisplay"),
            (GAMEPAD_SNAPSHOT, "VhfGamepad"),
        ] {
            for enable_fails in [false, true] {
                let f = Fake {
                    disabled: Cell::new(true),
                    enable_fails,
                    ..Fake::new()
                }
                .having(&[name], true);
                f.before.replace(Some(vec![name.into()]));
                let (code, why) = watch(&f, &[RAN, told][..]);
                assert_eq!(f.disabled.get(), enable_fails);
                assert_eq!(code == admin::EXIT_OK, !enable_fails, "{why:?}");
                // The controller's driver is looked for when the engine starts
                assert_eq!(f.steps()[0], "Enable");
                assert!(f.running.get() && f.recorded(name));
            }
        }
    }

    #[test]
    fn the_guard_waits_for_the_verb_that_still_lets_go() {
        for (freed, enabled) in [(2, true), (0, false)] {
            let f = Fake {
                disabled: Cell::new(true),
                lock_freed_after: freed,
                ..Fake::new()
            }
            .having(&["SunshineVirtualDisplay"], true);
            f.before.replace(Some(Vec::new()));
            std::mem::forget(f.lock(LOCKS[0]));
            watch(&f, &[RAN, DISPLAY_SNAPSHOT][..]);
            assert!(f.running.get());
            assert_eq!(f.disabled.get(), !enabled);
            assert_eq!(f.before.borrow().is_none(), enabled);
        }
    }

    #[test]
    fn a_device_disabled_after_the_guards_first_look_comes_back() {
        for (stream_then, restarts) in [(Stream::None, true), (Stream::Running, false)] {
            let f = Fake {
                disabled_late: Cell::new(true),
                stream_then,
                ..Fake::new()
            }
            .having(&["VhfGamepad"], true);
            assert_eq!(watch(&f, &[RAN, GAMEPAD_SNAPSHOT][..]).0, admin::EXIT_OK);
            assert!(!f.disabled.get() && f.running.get());
            assert_eq!(f.steps()[..3], ["Start", "Enable", "answers"]);
            assert_eq!(f.steps().contains(&"Restart".into()), restarts);
        }
    }

    #[test]
    fn a_device_that_hangs_keeps_the_engine_down_for_one_try() {
        let f = Fake {
            disabled: Cell::new(true),
            enable_fails: true,
            ..Fake::new()
        }
        .having(&["SunshineVirtualDisplay"], true);
        let (code, _) = watch(&f, &[RAN, DISPLAY_SNAPSHOT][..]);
        assert_eq!(code, admin::EXIT_DRIVER_DISABLED);
        assert_eq!(f.steps()[..2], ["Enable", "Start"]);
    }

    #[test]
    fn an_enable_that_needs_a_restart_is_no_failure() {
        const MARKER: &str = "VIRTUAL_DISPLAY_RESTART_REQUIRED";
        for (install, marker, enable_restarts, want) in [
            // The script's own enable said so: Windows keeps refusing until the restart
            (Some(0), MARKER, false, admin::EXIT_RESTART_WINDOWS),
            (Some(3010), "", false, admin::EXIT_RESTART_WINDOWS),
            // Ours did
            (Some(0), "", true, admin::EXIT_RESTART_WINDOWS),
            (Some(1), "", true, admin::EXIT_FAILED_RESTART),
            (None, "", true, admin::EXIT_FAILED_RESTART),
        ] {
            for ours in [true, false] {
                let f = Fake {
                    install: (install, marker, false),
                    install_disables: true,
                    enable_fails: !enable_restarts,
                    enable_restarts,
                    // The restart brings the engine back too
                    answers: false,
                    ..Fake::new()
                }
                .having(&["SunshineVirtualDisplay"], ours);
                assert_eq!(switch(&f, Driver::Display, true).0, want, "{install:?}");
                assert_eq!(f.recorded("SunshineVirtualDisplay"), ours);
            }
        }
    }

    #[test]
    fn a_restart_the_first_enable_asked_for_is_kept() {
        let half_done = || {
            Fake {
                disabled: Cell::new(true),
                enable_restarts: true,
                enable_waits: true,
                ..Fake::new()
            }
            .having(&["VhfGamepad"], true)
        };
        for (install, want) in [
            (Some(0), admin::EXIT_RESTART_WINDOWS),
            (Some(1), admin::EXIT_FAILED_RESTART),
            (Some(admin::EXIT_DRIVER_KEPT), admin::EXIT_FAILED_RESTART),
        ] {
            let f = Fake {
                install: (install, "", false),
                ..half_done()
            };
            assert_eq!(switch(&f, Driver::Gamepad, true).0, want, "{install:?}");
        }
        // The guard's
        let f = half_done();
        f.before.replace(Some(vec!["VhfGamepad".into()]));
        let (code, _) = watch(&f, &[RAN, GAMEPAD_SNAPSHOT][..]);
        assert_eq!(code, admin::EXIT_RESTART_WINDOWS);
        assert!(f.running.get());
    }

    #[test]
    fn a_late_restart_that_fails_leaves_the_engine_running_or_says_so() {
        for (then_stays_down, want) in [(false, admin::EXIT_OK), (true, admin::EXIT_FAILED)] {
            let f = Fake {
                disabled_late: Cell::new(true),
                restart_fails: true,
                then_stays_down,
                ..Fake::new()
            }
            .having(&["VhfGamepad"], true);
            assert_eq!(watch(&f, &[RAN, GAMEPAD_SNAPSHOT][..]).0, want);
            assert_eq!(f.running.get(), !then_stays_down);
            assert!(f.steps().contains(&"Restart".into()));
        }
    }

    #[test]
    fn a_failure_keeps_the_restart_its_undo_needs() {
        for install in [Some(1), Some(admin::EXIT_NOT_CONFIRMED), None] {
            let f = Fake {
                install: (install, "why", true),
                // Still listed until the restart
                uninstall: (admin::EXIT_RESTART_WINDOWS, "", false),
                ..Fake::new()
            };
            let (code, why) = switch(&f, Driver::Gamepad, true);
            assert_eq!(code, admin::EXIT_FAILED_RESTART);
            assert!(why.unwrap().contains("why"));
            assert!(f.recorded("VhfGamepad"));
        }
    }

    #[test]
    fn a_device_disabled_before_is_enabled_only_when_the_driver_is_on() {
        for (driver, name) in [
            (Driver::Display, "SunshineVirtualDisplay"),
            (Driver::Gamepad, "VhfGamepad"),
        ] {
            for (install, want, stays) in [
                (Some(0), admin::EXIT_OK, false),
                (
                    Some(admin::EXIT_NOT_CONFIRMED),
                    admin::EXIT_NOT_CONFIRMED,
                    true,
                ),
                (Some(admin::EXIT_DRIVER_KEPT), admin::EXIT_DRIVER_KEPT, true),
                (Some(1), admin::EXIT_FAILED, true),
                (None, admin::EXIT_FAILED, true),
            ] {
                // What the script leaves changes nothing
                for install_disables in [false, true] {
                    let f = Fake {
                        disabled: Cell::new(true),
                        install: (install, "", false),
                        install_disables,
                        ..Fake::new()
                    }
                    .having(&[name], true);
                    assert_eq!(switch(&f, driver, true).0, want, "{install:?}");
                    assert_eq!(f.disabled.get(), stays, "{install:?}");
                }
                // One that was enabled stays so
                let f = Fake {
                    install: (install, "", false),
                    install_disables: true,
                    ..Fake::new()
                }
                .having(&[name], true);
                assert_eq!(switch(&f, driver, true).0, want, "{install:?}");
                assert!(!f.disabled.get(), "{install:?}");
            }
        }
    }

    #[test]
    fn an_update_out_of_time_leaves_the_device_on_and_works_again() {
        for (driver, name) in [
            (Driver::Display, "SunshineVirtualDisplay"),
            (Driver::Gamepad, "VhfGamepad"),
        ] {
            for ours in [true, false] {
                let mut f = Fake {
                    install: (None, "", false),
                    install_disables: true,
                    ..Fake::new()
                }
                .having(&[name], ours);
                assert_eq!(switch(&f, driver, true).0, admin::EXIT_FAILED);
                assert!(!f.disabled.get() && f.is_present(name));
                assert_eq!(f.recorded(name), ours);

                // Left disabled by an older run, or by hand: "on" is on
                f.disabled.set(true);
                (f.install, f.install_disables) = ((Some(0), "", true), false);
                let code = switch(&f, driver, true).0;
                assert_eq!(code == admin::EXIT_OK, ours);
                assert!(!f.disabled.get() && f.recorded(name) == ours);
            }
            // Windows doesn't enable it: never a success
            for install in [Some(0), Some(1), None] {
                let f = Fake {
                    install: (install, "", false),
                    install_disables: true,
                    enable_fails: true,
                    ..Fake::new()
                }
                .having(&[name], true);
                let (code, why) = switch(&f, driver, true);
                assert_eq!(code, admin::EXIT_DRIVER_DISABLED);
                assert!(why.unwrap().contains(STILL_DISABLED));
                assert_eq!(f.pauses.get(), 2);
            }
        }
    }

    #[test]
    fn a_driver_stays_ours_when_the_pc_goes_down() {
        let goes_down = |f: &Fake, driver| {
            f.power_fails.set(true);
            let run = std::panic::AssertUnwindSafe(|| switch(f, driver, true));
            assert!(std::panic::catch_unwind(run).is_err());
            f.running.set(true);
        };
        for (driver, name) in [
            (Driver::Display, "SunshineVirtualDisplay"),
            (Driver::Gamepad, "VhfGamepad"),
        ] {
            // The uninstall reads the same record
            let f = Fake::new();
            goes_down(&f, driver);
            assert!(f.is_present(name) && f.recorded(name));
            assert_eq!(switch(&f, driver, true), (admin::EXIT_OK, None));
            let f = Fake::new();
            goes_down(&f, driver);
            assert_eq!(switch(&f, driver, false), (admin::EXIT_OK, None));
            assert!(!f.is_present(name) && !f.recorded(name));

            // It was there before Pyrovision
            let f = Fake::new().having(&[name], false);
            goes_down(&f, driver);
            assert!(!f.recorded(name));
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_ON_NOT_OURS);

            // Down before the driver was added: the next change drops the record
            let mut f = Fake {
                install: (Some(1), "", false),
                ..Fake::new()
            };
            goes_down(&f, driver);
            assert!(f.recorded(name));
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_FAILED);
            assert!(!f.recorded(name));
            goes_down(&f, driver);
            assert_eq!(switch(&f, driver, false).0, admin::EXIT_OK);
            assert!(!f.recorded(name));

            // Another driver stays, of a kind the snapshot doesn't see: nothing of ours
            f.install = (Some(admin::EXIT_DRIVER_KEPT), "", false);
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_DRIVER_KEPT);
            assert!(!f.recorded(name) && f.before.borrow().is_none());
        }
    }

    #[test]
    fn off_leaves_a_driver_another_streaming_program_may_use() {
        for (driver, name) in [
            (Driver::Display, "SunshineVirtualDisplay"),
            (Driver::Gamepad, "VhfGamepad"),
        ] {
            let f = Fake {
                other_host: true,
                ..Fake::new()
            };
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_OK);
            f.steps.take();
            assert_eq!(switch(&f, driver, false).0, admin::EXIT_OTHER_HOST);
            assert!(f.steps().is_empty() && f.is_present(name) && f.recorded(name));
        }
    }

    #[test]
    fn a_refused_question_is_told_from_a_failure() {
        let ended = "pnputil.exe failed with exit code";
        for (code, output, want) in [
            (
                Some(admin::EXIT_NOT_CONFIRMED),
                String::new(),
                admin::EXIT_NOT_CONFIRMED,
            ),
            (
                Some(1),
                format!("{ended} -536870334."),
                admin::EXIT_NOT_CONFIRMED,
            ),
            (
                Some(1),
                format!("{ended} 3758096963."),
                admin::EXIT_NOT_CONFIRMED,
            ),
            (
                Some(1),
                format!("{ended} -2146500030. The"),
                admin::EXIT_NOT_CONFIRMED,
            ),
            // As PowerShell wraps it
            (
                Some(1),
                "x failed with\r\n    exit code 1223.".into(),
                admin::EXIT_NOT_CONFIRMED,
            ),
            // pwsh 7.7's own output for G's Write-Error, as XML and with -OutputFormat Text
            (
                Some(1),
                r#"#< CLIXML
<Objs Version="1.1.0.1" xmlns="http://schemas.microsoft.com/powershell/2004/04"><S S="Error">_x001B_[31;1mWrite-Error: _x001B_[0m_x000A_</S><S S="Error">_x001B_[36;1m     | _x001B_[31;1m[PyrovisionVhfGamepad] pnputil failed with exit code -536870333._x001B_[0m_x000A_</S></Objs>"#
                    .into(),
                admin::EXIT_NOT_CONFIRMED,
            ),
            (
                Some(1),
                "\u{1b}[31;1m[PyrovisionVhfGamepad] pnputil failed with exit code -536870333.\u{1b}[0m\n"
                    .into(),
                admin::EXIT_NOT_CONFIRMED,
            ),
            // The shape review 2 gives for Windows PowerShell 5.1: an element per wrapped line
            (
                Some(1),
                r#"#< CLIXML
<Objs Version="1.1.0.1"><S S="Error">pnputil failed with exit _x000D__x000A_</S><S S="Error">code -536870333._x000D__x000A_</S></Objs>"#
                    .into(),
                admin::EXIT_NOT_CONFIRMED,
            ),
            (
                Some(1),
                "#< CLIXML\n<Objs><S S=\"Error\">failed with exit code 5._x000D__x000A_</S></Objs>"
                    .into(),
                admin::EXIT_FAILED,
            ),
            (Some(1), format!("{ended} 5."), admin::EXIT_FAILED),
            (Some(1), format!("{ended} -"), admin::EXIT_FAILED),
            (Some(1), format!("{ended} -536870352."), admin::EXIT_FAILED),
            (Some(1), "1223".into(), admin::EXIT_FAILED),
            (None, String::new(), admin::EXIT_FAILED),
        ] {
            let output: &'static str = output.leak();
            let f = Fake {
                install: (code, output, false),
                ..Fake::new()
            };
            assert_eq!(switch(&f, Driver::Display, true).0, want, "{output}");
            assert!(f.records.borrow().is_empty());
        }
    }

    #[test]
    fn a_verb_tells_its_guard_when_it_is_done() {
        for driver in [Driver::Display, Driver::Gamepad] {
            let f = Fake::new();
            switch(&f, driver, true);
            assert_eq!(f.told.take(), [RAN, snapshot_byte(driver), DONE]);
            switch(&f, driver, false);
            assert_eq!(f.told.take(), [RAN, DONE]);
            f.running.set(false);
            switch(&f, driver, true);
            assert_eq!(f.told.take(), [snapshot_byte(driver), DONE]);
            // Without a guard nothing starts
            let f = Fake {
                guard_fails: true,
                ..Fake::new()
            };
            assert_eq!(switch(&f, driver, true).0, admin::EXIT_FAILED);
            assert!(f.steps().is_empty());
        }
    }

    #[test]
    fn a_drivers_version_is_read_from_its_inf() {
        let inf = "\u{feff}; x\r\n[Version]\r\nSignature=\"$Windows NT$\"\r\nDriverVer = 08/07/2026,1.6.3.0 ; built\r\n[Other]\r\nDriverVer=01/01/2020,9.0.0.0\r\n";
        assert_eq!(inf_version(inf), Some([1, 6, 3, 0]));
        assert!(inf_version(inf) < driver_version("1.6.10.0"));
        for bad in [
            "",
            "DriverVer=08/07/2026,1.6.3.0",
            "[Version]\nDriverVer=1.6.3.0",
            "[Version]\nDriverVer=08/07/2026,1.6.3",
            "[Version]\nDriverVer=08/07/2026,1.6.3.70000",
            "[Version]\nDriverVer=08/07/2026,1.6.3.0\nDriverVer=08/07/2026,1.6.4.0",
        ] {
            assert_eq!(inf_version(bad), None, "{bad}");
        }
        for driver in [Driver::Display, Driver::Gamepad] {
            assert!(record_and_inf(driver).1.ends_with(".inf"));
        }
    }
}
