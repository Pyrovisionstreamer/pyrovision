//! The engine's Windows service, and only ours. Since engine patch 0050 our engine installs
//! as the service `PyrovisionEngine`; since 0.2.0 with the app, one install in
//! `C:\Program Files\Pyrovision` (`pyrovision.exe`, `pyrovision-engine.exe`,
//! `tools\pyrovision-service.exe`, `config\engine.conf`). A user's own
//! Apollo, Vibepollo, Vibeshine or Sunshine (`ApolloService`, `SunshineService`, ...) is
//! never started, stopped or restarted by the Host, and its log is not read as ours; when only
//! such a host is installed, Health says so and nothing else happens.
//!
//! The logic is here, over [`WinSystem`], so it is compiled and tested on every OS;
//! `windows.rs` supplies the real `sc` / PowerShell / file system.

use super::admin::{Driver, ServiceAction, Verb};
use super::{command, win_driver};
use super::{DriverState, EngineService, ServicePhase, ServiceRunState, ServiceStatus};
use crate::error::{Error, Result};
use crate::health::{CheckState, HealthCheck};

/// Our engine's service (patch 0050: WiX, `sunshinesvc`, `service_startup.h`).
pub const OWN_SERVICE: &str = "PyrovisionEngine";
/// The one install's folder under Program Files (engine patch 0077:
/// `CPACK_PACKAGE_INSTALL_DIRECTORY`).
pub const OWN_INSTALL_DIR: &str = "Pyrovision";
/// The engine's folder before 0.2.0 (patch 0050), which the installer moves from.
pub const LEGACY_INSTALL_DIR: &str = r"Pyrovision\Engine";
/// The engine's program since 0.2.0 (patch 0076), then its name before.
pub const ENGINE_EXE_NAMES: [&str; 2] = ["pyrovision-engine.exe", "sunshine.exe"];
/// The engine's config and log in its `config` folder since 0.2.0, then their names before.
const CONFIG_NAMES: [&str; 2] = ["engine.conf", "sunshine.conf"];
const LOG_NAMES: [&str; 2] = ["engine.log", "sunshine.log"];
/// Where the engine writes its log since release 50: `config\logs\<base>-<stamp>.log`, one
/// file per engine start, `<base>` being `log_path`'s stem (upstream `logging.cpp`,
/// `create_session_stream`). Tried before [`LOG_NAMES`], which stay for older engines.
const SESSION_LOG_DIR: &str = "logs";
const SESSION_LOG_BASES: [&str; 2] = ["engine", "sunshine"];
/// An explicit service name (development): the Host then drives that service instead.
pub const OVERRIDE_ENV: &str = "PYROVISION_ENGINE_SERVICE";

/// Other Sunshine-family hosts' services. Upstream Vibepollo installs `ApolloService` like
/// Apollo does. Health names them by what Windows lists, never by a name of ours.
const OTHER_SERVICES: &[&str] = &["ApolloService", "SunshineService", "VibeshineService"];
/// The most of the engine's log file read at once: more than a report or the window keeps.
const LOG_READ_MAX: u64 = 8 * 1024 * 1024;
/// The display helper's logs (`sunshine_display_helper*`: the helper the engine starts in the
/// signed-in user's session to set the monitors up) are in that user's `%APPDATA%`, where the
/// Host, running as the same user, reads them unelevated (VM 0017). `Pyrovision\logs` since
/// 0.2.0 (engine patch 0076; VM 0020 K4), `Sunshine\logs` before: an engine of 0.1.x still
/// writes there, so that folder is read only when the new one has no helper log.
const HELPER_LOG_DIRS: &[&str] = &[r"Pyrovision\logs", r"Sunshine\logs"];
const HELPER_LOG_PREFIX: &str = "sunshine_display_helper";
/// The most of the display helper's log read at once.
const HELPER_LOG_READ_MAX: u64 = 2 * 1024 * 1024;
/// The gamepad driver the engine takes first (`gamepad = auto`): a kernel driver with a service.
const GAMEPAD_SERVICE: &str = "ViGEmBus";
/// Our own, which it takes next: a user-mode driver, so there is no service of its name to ask
/// `sc` about, only its root device (`drivers\vhf-gamepad\install.ps1`).
const GAMEPAD_DEVICE: &str = r"ROOT\PYROVISIONVIRTUALGAMEPAD";
/// The root devices of the drivers the engine makes screens with (`drivers\sunshine` and
/// `drivers\sudovda`, each `install.ps1`'s `$hardwareId`).
const SCREEN_DEVICES: [&str; 2] = [r"ROOT\SUNSHINEVIRTUALDISPLAY", r"ROOT\SUDOMAKER\SUDOVDA"];

/// The hardware id of the device our `driver` works through.
pub fn driver_device(driver: Driver) -> &'static str {
    match driver {
        Driver::Display => SCREEN_DEVICES[0],
        Driver::Gamepad => GAMEPAD_DEVICE,
    }
}
/// Their folders under Program Files.
const OTHER_DIRS: &[&str] = &["Apollo", "Vibepollo", "Vibeshine", "Sunshine"];

/// What the engine service needs from Windows. Read-only except [`WinSystem::elevated`].
pub trait WinSystem: Send + Sync {
    fn env(&self, key: &str) -> Option<String>;
    /// `sc query <name>`'s listing; `None` when there is no such service.
    fn sc_query(&self, name: &str) -> Option<String>;
    /// `sc qc <name>`'s listing; `None` when there is no such service.
    fn sc_qc(&self, name: &str) -> Option<String>;
    /// `sc query <name>`, telling a service that isn't there from one that can't be read.
    fn sc_query_state(&self, name: &str) -> ScQuery;
    /// The device a driver of ours works through, by its hardware id (any case).
    fn root_device(&self, hardware_id: &str) -> RootDevice;
    /// The version of the driver that device has, as Windows names it (`1.6.4.0`).
    fn driver_version(&self, hardware_id: &str) -> Option<String>;
    /// Whether the ownership records say Pyrovision put `name` on this PC (`win_driver.rs`).
    fn driver_recorded(&self, name: &str) -> bool;
    /// Whether a driver verb, or its guard, holds its lock (`win_driver::LOCKS`).
    fn driver_change_running(&self) -> bool;
    /// The installed program's folder.
    fn install_dir(&self) -> Option<String>;
    fn is_file(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    fn read_file(&self, path: &str) -> Option<String>;
    /// The last `max` bytes of a file at most, invalid UTF-8 replaced; may start mid-line.
    fn read_file_tail(&self, path: &str, max: u64) -> Option<String>;
    /// The most recently written file in `dir` whose name starts with `prefix` (any case), as
    /// a full path; `None` when there is none or the folder can't be read.
    fn newest_file(&self, dir: &str, prefix: &str) -> Option<String>;
    /// The names (not paths) of the files in `dir`; empty when it can't be read.
    fn file_names(&self, dir: &str) -> Vec<String>;
    /// Run a verb in this program relaunched elevated (one UAC prompt that names
    /// Pyrovision, `admin.rs`).
    fn elevated(&self, verb: &Verb) -> Result<()>;
}

/// What `sc query` said about a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScQuery {
    Listing(String),
    /// Exit code 1060: Windows has no such service.
    NotFound,
    /// `sc` didn't run or failed some other way: this says nothing about the service.
    Unreadable,
}

/// What Windows' device list says about a root device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootDevice {
    /// There, with its driver started.
    Started,
    /// There, but its driver isn't started (disabled, failed, waiting for a restart).
    NotStarted,
    NotFound,
    /// The list couldn't be read: this says nothing about the device.
    Unreadable,
}

/// The state of an `sc query` listing (`STATE : 4  RUNNING`), as a phase and its words; `None`
/// for a listing without one. The label isn't read: only the state line has these pairs.
pub fn sc_phase(listing: &str) -> Option<(ServicePhase, String)> {
    listing.lines().find_map(|line| {
        let (_, value) = line.split_once(':')?;
        let mut words = value.split_whitespace();
        let number: u32 = words.next()?.parse().ok()?;
        let name = words.next()?;
        let phase = match (number, name) {
            (1, "STOPPED") => ServicePhase::Stopped,
            (2, "START_PENDING") | (5, "CONTINUE_PENDING") => ServicePhase::Starting,
            (3, "STOP_PENDING") | (6, "PAUSE_PENDING") => ServicePhase::Stopping,
            (4, "RUNNING") => ServicePhase::Active,
            // Paused: not running for anyone
            (7, "PAUSED") => ServicePhase::Stopped,
            // Another line (TYPE : 10  WIN32_OWN_PROCESS)
            _ => return None,
        };
        Some((phase, name.to_lowercase()))
    })
}

/// The program of an `sc qc` listing's `BINARY_PATH_NAME`, without quotes or arguments.
pub fn sc_binary_path(output: &str) -> Option<String> {
    let v = output
        .lines()
        .find_map(|l| l.trim().strip_prefix("BINARY_PATH_NAME"))?
        .trim_start()
        .strip_prefix(':')?
        .trim();
    let path = match v.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => v.split(' ').next()?,
    };
    (!path.is_empty()).then(|| path.to_string())
}

/// The name in an `sc qc` listing's `DISPLAY_NAME`, what Windows lists the service as.
fn sc_display_name(output: &str) -> Option<String> {
    let name = output
        .lines()
        .find_map(|l| l.trim().strip_prefix("DISPLAY_NAME"))?
        .trim_start()
        .strip_prefix(':')?
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Whether a Windows path is absolute: `C:\…` (or `C:/…`) or `\\server\…`.
fn is_absolute_win(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with(r"\\")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

/// A config file (`*.conf`) among the arguments of an `sc qc` listing's
/// `BINARY_PATH_NAME`, after the program; quotes are taken off. Options (`-x`, `--x=a.conf`)
/// are not it; a relative path is taken in `base_dir` (the engine's folder), and one that
/// climbs out with `..` or names a drive without a root (`C:a.conf`) is ignored.
pub fn sc_config_arg(output: &str, base_dir: &str) -> Option<String> {
    let v = output
        .lines()
        .find_map(|l| l.trim().strip_prefix("BINARY_PATH_NAME"))?
        .trim_start()
        .strip_prefix(':')?
        .trim();
    // The program first (quoted or not), then the arguments, each quoted or not
    let mut rest = match v.strip_prefix('"') {
        Some(r) => r.split_once('"').map(|(_, a)| a).unwrap_or(""),
        None => v.split_once(' ').map(|(_, a)| a).unwrap_or(""),
    }
    .trim_start();
    while !rest.is_empty() {
        let (arg, next) = match rest.strip_prefix('"') {
            Some(r) => r.split_once('"').unwrap_or((r, "")),
            None => rest.split_once(' ').unwrap_or((rest, "")),
        };
        rest = next.trim_start();
        if arg.starts_with('-') || !arg.to_ascii_lowercase().ends_with(".conf") {
            continue;
        }
        if is_absolute_win(arg) {
            return Some(arg.to_string());
        }
        let climbs = arg.split(['\\', '/']).any(|p| p == "..");
        if climbs || arg.contains(':') || arg.starts_with(['\\', '/']) {
            continue;
        }
        let rel = arg.strip_prefix(r".\").unwrap_or(arg);
        return Some(format!(r"{base_dir}\{rel}"));
    }
    None
}

/// The one install's uninstall key (the MSI's own Apps entry, engine patch 0077), under
/// HKLM: its `InstallLocation` holds the app.
pub const HOST_UNINSTALL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Pyrovision";
/// The app in the install folder.
pub const HOST_EXE_NAME: &str = "pyrovision.exe";
/// The separate Host's uninstall key before 0.2.0 (Tauri's NSIS: `…\Uninstall\<productName>`),
/// HKLM for the per-machine install (0.1.2 to 0.1.x) and HKCU for an older per-user one,
/// which the app removes as its user ([`leftover_user_install`]).
pub const LEGACY_HOST_UNINSTALL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Pyrovision Host";
/// The separate Host's executable before 0.2.0 (`mainBinaryName`).
pub const LEGACY_HOST_EXE_NAME: &str = "pyrovision-host.exe";

/// The `InstallLocation` value of a `reg query <key> /v InstallLocation` listing, without
/// the quotes Tauri's installer writes around it or a trailing `\`.
pub fn reg_install_location(output: &str) -> Option<String> {
    let line = output
        .lines()
        .find(|l| l.trim_start().starts_with("InstallLocation"))?;
    let (_, value) = line.split_once("REG_SZ")?;
    let v = value.trim().trim_matches('"').trim_end_matches('\\');
    (!v.is_empty()).then(|| v.to_string())
}

/// The installed Host's executable: `exe` itself when an uninstall key names its folder;
/// else in the install folder an uninstall key names (first of `locations`, the
/// `reg query` listings to try, HKLM's then HKCU's, that holds the program); else `exe`
/// itself when its folder holds the uninstaller the installer writes (`uninstall.exe`). A
/// build folder (`target\release`) is never it. `None`: no installed Host.
pub fn installed_host_exe(
    exe: &str,
    locations: &[Option<String>],
    is_file: impl Fn(&str) -> bool,
) -> Option<String> {
    let registered: Vec<String> = locations
        .iter()
        .flatten()
        .filter_map(|o| reg_install_location(o))
        .map(|dir| format!(r"{dir}\{HOST_EXE_NAME}"))
        .filter(|p| is_file(p))
        .collect();
    // Two installs (a per-user one left beside the per-machine one): the one running
    if let Some(me) = registered.iter().find(|p| p.eq_ignore_ascii_case(exe)) {
        return Some(me.clone());
    }
    if let Some(first) = registered.into_iter().next() {
        return Some(first);
    }
    let dir = parent(exe)?;
    is_file(&format!(r"{dir}\uninstall.exe")).then(|| exe.to_string())
}

/// The value `name` (REG_SZ or REG_EXPAND_SZ) of a `reg query <key> /v <name>` listing, as
/// written (quotes kept).
pub fn reg_value(output: &str, name: &str) -> Option<String> {
    output.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix(name)?;
        let (ty, v) = rest.trim_start().split_once(char::is_whitespace)?;
        ty.starts_with("REG_")
            .then(|| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

/// The folder of an older per-user install (0.1.1 and before) left beside the per-machine
/// one, to uninstall as its user: from that user's own uninstall key (HKCU), only where it
/// must be, `<local_app_data>\Pyrovision Host` (`InstallLocation`, in quotes as Tauri
/// writes it), with `UninstallString` exactly its `uninstall.exe` (a value pointing anywhere
/// else is never run), and not the folder of `installed`, the Host that stays (the installed
/// one, [`installed_host_exe`]: the running one when it is that install). `None`: nothing
/// to do.
pub fn leftover_user_install(
    uninstall_string: Option<&str>,
    install_location: Option<&str>,
    local_app_data: &str,
    installed: &str,
) -> Option<String> {
    let base = local_app_data.trim_end_matches('\\');
    if base.is_empty() {
        return None;
    }
    let dir = format!(r"{base}\Pyrovision Host");
    let location = install_location?
        .trim()
        .trim_matches('"')
        .trim_end_matches('\\');
    let ours = location.eq_ignore_ascii_case(&dir)
        && uninstall_string?
            .trim()
            .eq_ignore_ascii_case(&format!("\"{dir}\\uninstall.exe\""))
        && !parent(installed).is_some_and(|p| p.eq_ignore_ascii_case(&dir));
    ours.then_some(dir)
}

/// The logon task's name ("Start at login" when the Host can make one; else the Run value).
/// Task names are one per PC: another account may have made it.
pub const LOGIN_TASK: &str = "Pyrovision Host";

/// The script that reads the logon task as one line of JSON, UTF-8 (any path matches):
/// the program it starts, whether it is this account's (its principal resolved to a SID,
/// against this process's; never a bare user name, which another domain may share) and
/// whether its settings let it run (not AC-only, not stopped on battery, no time limit).
/// Nothing printed: no task.
pub fn login_task_query_script() -> String {
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$t = Get-ScheduledTask -TaskPath '\\' -TaskName {name}
if ($t) {{
  $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $id = [string]$t.Principal.UserId
  $sid = try {{ (New-Object Security.Principal.NTAccount($id)).Translate([Security.Principal.SecurityIdentifier]).Value }} catch {{ $id }}
  $s = $t.Settings
  $ok = -not $s.DisallowStartIfOnBatteries -and -not $s.StopIfGoingOnBatteries -and @('', 'PT0S') -contains [string]$s.ExecutionTimeLimit
  ConvertTo-Json -Compress -InputObject @{{ execute = [string]$t.Actions[0].Execute; mine = [bool]($sid -eq $me); settings_ok = [bool]$ok }}
}}",
        name = command::ps_quote(LOGIN_TASK)
    )
}

/// The script that (re)creates the logon task for `exe` (`--minimized`), for this account's
/// logon only, with settings that never stop it: it may start and keep running on battery,
/// and has no time limit (schtasks' defaults are AC power only and 72 hours).
pub fn login_task_create_script(exe: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'
$u = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$a = New-ScheduledTaskAction -Execute {exe} -Argument '--minimized'
$t = New-ScheduledTaskTrigger -AtLogOn -User $u
$p = New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Limited
$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskPath '\\' -TaskName {name} -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null",
        exe = command::ps_quote(exe),
        name = command::ps_quote(LOGIN_TASK)
    )
}

/// The logon task as [`login_task_query_script`] read it.
#[derive(Debug, Clone, PartialEq)]
pub enum LoginTask {
    None,
    /// This account's, starting `program`; `settings_ok`: nothing stops it (battery, time).
    Mine {
        program: String,
        settings_ok: bool,
    },
    /// Another account's: left alone (and not "on" for this one).
    Others,
}

impl LoginTask {
    /// This account's task starts `exe` (then the Run value is one too many: both would
    /// start a copy at login, and the second shows the window).
    pub fn starts(&self, exe: &str) -> bool {
        matches!(self, LoginTask::Mine { program, .. } if program.eq_ignore_ascii_case(exe))
    }

    /// This account's task needs making again for `exe`: it starts another copy, or has
    /// settings that stop it.
    pub fn needs_remaking(&self, exe: &str) -> bool {
        matches!(self, LoginTask::Mine { settings_ok, .. } if !self.starts(exe) || !settings_ok)
    }
}

pub fn login_task(json: &str) -> LoginTask {
    // PowerShell may start its UTF-8 output with a byte order mark
    let json = json.trim().trim_start_matches('\u{feff}');
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return LoginTask::None;
    };
    if v["mine"].as_bool() != Some(true) {
        return LoginTask::Others;
    }
    let exe = v["execute"].as_str().unwrap_or("").trim().trim_matches('"');
    LoginTask::Mine {
        program: exe.to_string(),
        settings_ok: v["settings_ok"].as_bool() != Some(false),
    }
}

/// The value of the Run key's "Pyrovision Host" entry (Start at login) for `exe`.
pub fn host_run_value(exe: &str) -> String {
    format!("\"{exe}\" --minimized")
}

/// The Run value to write instead, when a `reg query` listing of the Run key's
/// "Pyrovision Host" entry starts another program than the installed Host `installed` (a
/// per-user install left from before the per-machine one, a build folder); `None` when it
/// starts that one already, or there is no such entry.
pub fn run_value_repair(output: &str, installed: &str) -> Option<String> {
    let line = output.lines().find(|l| l.contains("REG_SZ"))?;
    let (_, value) = line.split_once("REG_SZ")?;
    let value = value.trim();
    let program = match value.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => value.split(' ').next()?,
    };
    (!program.is_empty() && !program.eq_ignore_ascii_case(installed))
        .then(|| host_run_value(installed))
}

/// The script that removes the logon task and answers in one word, by Task Scheduler's error
/// code, never by Windows's translated messages: `removed`; `none` (no task of that name);
/// `denied` (this account may not remove it: an elevated process, such as an older installer,
/// made it); `failed 0x…` (anything else). Always exit code 0: the word is the answer.
pub fn login_task_delete_script() -> String {
    format!(
        "$ErrorActionPreference = 'Stop'
function Word($e) {{
  while ($e.InnerException) {{ $e = $e.InnerException }}
  $c = '0x{{0:X8}}' -f $e.HResult
  if ($c -eq '0x80070002') {{ 'none' }} elseif ($c -eq '0x80070005') {{ 'denied' }} else {{ 'failed ' + $c }}
}}
try {{
  $s = New-Object -ComObject Schedule.Service
  $s.Connect()
  $f = $s.GetFolder('\\')
  $f.DeleteTask({name}, 0)
  'removed'
}} catch {{ Word $_.Exception }}",
        name = command::ps_quote(LOGIN_TASK)
    )
}

/// What [`login_task_delete_script`] answered.
#[derive(Debug, Clone, PartialEq)]
pub enum TaskRemoval {
    Removed,
    NotThere,
    /// This account may not remove it (made by an elevated process).
    Denied,
    /// Anything else, with the error code or what was printed.
    Failed(String),
}

pub fn login_task_removal(out: &str) -> TaskRemoval {
    let word = out
        .trim()
        .trim_start_matches('\u{feff}')
        .lines()
        .last()
        .unwrap_or("")
        .trim();
    match word {
        "removed" => TaskRemoval::Removed,
        "none" => TaskRemoval::NotThere,
        "denied" => TaskRemoval::Denied,
        w => TaskRemoval::Failed(
            w.strip_prefix("failed ")
                .filter(|c| !c.is_empty())
                .unwrap_or(if w.is_empty() { "no answer" } else { w })
                .to_string(),
        ),
    }
}

/// This account's Start at login entries, as [`turn_off_login_entries`] reads and removes them
/// (Windows: the logon task through Task Scheduler, the Run value in the registry).
pub trait LoginEntries {
    fn task(&mut self) -> LoginTask;
    fn remove_task(&mut self) -> TaskRemoval;
    fn run_value(&mut self) -> bool;
    fn remove_run_value(&mut self) -> std::result::Result<(), String>;
}

/// What [`turn_off_login_entries`] couldn't turn off: the sentence a person reads (the window,
/// the command line) and the raw causes, for the log.
#[derive(Debug, Clone, PartialEq)]
pub struct StillOn {
    pub message: String,
    pub detail: Option<String>,
}

/// Start at login off (VM 0029 #2): the logon task, unless it is another account's, and the Run
/// value, each result checked. A task or a value that isn't there is already off. `Err` when an
/// entry is left that still starts Pyrovision: never "off" then.
pub fn turn_off_login_entries(e: &mut impl LoginEntries) -> std::result::Result<(), StillOn> {
    let mut denied = false;
    let mut causes = Vec::new();
    // A task that couldn't be read is removed too (a query that failed reads as none), so
    // "off" is off; another account's stays (and doesn't start Pyrovision for this one)
    if e.task() != LoginTask::Others {
        match e.remove_task() {
            TaskRemoval::Removed | TaskRemoval::NotThere => {}
            TaskRemoval::Denied => denied = true,
            TaskRemoval::Failed(code) => causes.push(format!("logon task: {code}")),
        }
    }
    if e.run_value() {
        let removed = e.remove_run_value();
        if e.run_value() {
            causes.push(match removed {
                Err(why) => format!("Run value: {why}"),
                Ok(()) => "Run value: still there after its removal".to_string(),
            });
        }
    }
    let detail = (!causes.is_empty()).then(|| causes.join("; "));
    if denied {
        return Err(StillOn {
            message: format!(
                "Start at login is still on: this account can't remove its task. Remove \
                 \"{LOGIN_TASK}\" in Task Scheduler as an administrator."
            ),
            detail,
        });
    }
    match detail {
        None => Ok(()),
        Some(d) => Err(StillOn {
            message: "Start at login is still on: Windows didn't let it be removed.".to_string(),
            detail: Some(d),
        }),
    }
}

/// The engine's current log among `names` (one folder's file names): the latest
/// `<base>-<stamp>.log`, by its stamp (`%Y%m%d-%H%M%S-<ms>` local time, upstream
/// `make_session_label`, so the names sort by time). A rolled-over part
/// (`<base>-<stamp>.log.1`) and any other name are not one; `base` is matched in any case.
pub fn newest_session_log<'a>(names: &'a [String], base: &str) -> Option<&'a str> {
    names
        .iter()
        .filter_map(|name| {
            let head = name.get(..base.len() + 1)?;
            if !head.eq_ignore_ascii_case(&format!("{base}-")) {
                return None;
            }
            let rest = &name[base.len() + 1..];
            let dot = rest.len().checked_sub(4)?;
            let (stamp, ext) = (rest.get(..dot)?, rest.get(dot..)?);
            let is_stamp = stamp.len() >= 15
                && stamp.as_bytes()[..8].iter().all(u8::is_ascii_digit)
                && stamp.bytes().all(|b| b.is_ascii_digit() || b == b'-');
            (ext.eq_ignore_ascii_case(".log") && is_stamp).then_some((stamp, name.as_str()))
        })
        .max_by(|a, b| a.0.cmp(b.0))
        .map(|(_, name)| name)
}

/// A Windows path's folder (string-based, so it works the same on every OS).
fn parent(path: &str) -> Option<&str> {
    path.rfind(['\\', '/']).map(|i| &path[..i])
}

/// The PowerShell the elevated copy runs for a service verb on `service` (found by the
/// elevated copy itself: our `PyrovisionEngine`, or the development override set for it).
pub fn service_script(action: ServiceAction, service: &str) -> String {
    let cmdlet = match action {
        ServiceAction::Start => "Start-Service",
        ServiceAction::Stop => "Stop-Service",
        ServiceAction::Restart => "Restart-Service",
    };
    format!("{cmdlet} -Name {}", command::ps_quote(service))
}

pub struct WinEngine<S: WinSystem> {
    pub sys: S,
}

impl<S: WinSystem> WinEngine<S> {
    fn program_files(&self) -> String {
        self.sys
            .env("ProgramFiles")
            .unwrap_or_else(|| r"C:\Program Files".into())
    }

    fn own_dir(&self) -> String {
        format!(r"{}\{OWN_INSTALL_DIR}", self.program_files())
    }

    /// Our engine's service: the explicit override, else `PyrovisionEngine` when it is
    /// installed. Never another host's service.
    pub fn service(&self) -> Option<String> {
        // Development only: a release build (and so every elevated run) ignores it, because
        // the user's own environment (HKCU\\Environment) could set it
        if let Some(s) = self
            .sys
            .env(OVERRIDE_ENV)
            .filter(|s| cfg!(debug_assertions) && !s.trim().is_empty())
        {
            return Some(s.trim().to_string());
        }
        self.sys
            .sc_query(OWN_SERVICE)
            .is_some()
            .then(|| OWN_SERVICE.to_string())
    }

    /// `pyrovision-engine.exe` (`sunshine.exe` before 0.2.0) next to our service's binary or
    /// one folder up (the service is `tools\pyrovision-service.exe`), else in our install
    /// folder (or the engine's own before 0.2.0).
    pub fn engine_exe(&self, service: &str) -> Option<String> {
        let mut dirs: Vec<String> = vec![];
        if let Some(bin) = self.sys.sc_qc(service).and_then(|o| sc_binary_path(&o)) {
            let mut d = parent(&bin);
            for _ in 0..2 {
                let Some(dir) = d else { break };
                dirs.push(dir.to_string());
                d = parent(dir);
            }
        }
        dirs.push(self.own_dir());
        dirs.push(format!(r"{}\{LEGACY_INSTALL_DIR}", self.program_files()));
        dirs.iter()
            .flat_map(|d| ENGINE_EXE_NAMES.iter().map(move |n| format!(r"{d}\{n}")))
            .find(|p| self.sys.is_file(p))
    }

    /// The config file our service's engine uses: one its command line names, else the
    /// engine's default `config\engine.conf` (`sunshine.conf` before 0.2.0) next to `exe` when
    /// it is there. `None`: the engine's own default.
    pub fn engine_config(&self, service: &str, exe: &str) -> Option<String> {
        let dir = parent(exe)?;
        if let Some(c) = self.sys.sc_qc(service).and_then(|o| sc_config_arg(&o, dir)) {
            return Some(c);
        }
        CONFIG_NAMES
            .iter()
            .map(|n| format!(r"{dir}\config\{n}"))
            .find(|p| self.sys.is_file(p))
    }

    /// Whether the installed program's folder has a newer driver than `device` runs. Only for one
    /// Pyrovision put there: another program's is that program's to update.
    fn driver_update_waits(&self, driver: Driver, device: &str) -> bool {
        let (record, inf) = win_driver::record_and_inf(driver);
        let versions = || {
            let has = win_driver::driver_version(&self.sys.driver_version(device)?)?;
            let inf = format!(r"{}\{inf}", self.sys.install_dir()?);
            Some(win_driver::inf_version(&self.sys.read_file(&inf)?)? > has)
        };
        self.sys.driver_recorded(record) && versions().unwrap_or(false)
    }

    /// Other streaming hosts installed on this PC, in order and without repeats: a service by
    /// its display name, a folder by its name. Only looked at; never acted on.
    pub fn other_hosts(&self) -> Vec<String> {
        let pf = self.program_files();
        let mut v: Vec<String> = OTHER_SERVICES
            .iter()
            .filter(|svc| self.sys.sc_query(svc).is_some())
            .map(|svc| {
                self.sys
                    .sc_qc(svc)
                    .and_then(|out| sc_display_name(&out))
                    .unwrap_or_else(|| svc.to_string())
            })
            .collect();
        for dir in OTHER_DIRS {
            // A folder whose service is already listed ("Apollo", "Apollo Service") isn't news
            let said = v
                .iter()
                .any(|n| n.to_lowercase().contains(&dir.to_lowercase()));
            if !said && self.sys.is_dir(&format!(r"{pf}\{dir}")) {
                v.push(dir.to_string());
            }
        }
        v
    }

    /// Whether one of them may still use a driver: a folder an uninstall left behind counts only
    /// with a program in it.
    pub fn other_host_works(&self) -> bool {
        let pf = self.program_files();
        let program = |f: &String| f.to_ascii_lowercase().ends_with(".exe");
        OTHER_SERVICES
            .iter()
            .any(|svc| self.sys.sc_query(svc).is_some())
            || OTHER_DIRS.iter().any(|dir| {
                self.sys
                    .file_names(&format!(r"{pf}\{dir}"))
                    .iter()
                    .any(program)
            })
    }

    /// Whether streams can make a virtual gamepad: with ViGEmBus or with our own driver.
    fn gamepad_check(&self) -> HealthCheck {
        let vigem = self.sys.sc_query_state(GAMEPAD_SERVICE);
        let ours = self.sys.root_device(GAMEPAD_DEVICE);
        let (state, detail) = match (vigem, ours) {
            (ScQuery::Listing(s), _) if s.contains("RUNNING") => {
                (CheckState::Ok, "ViGEmBus is running.")
            }
            (_, RootDevice::Started) => (CheckState::Ok, "Pyrovision's gamepad driver is running."),
            (ScQuery::Unreadable, _) | (_, RootDevice::Unreadable) => (
                CheckState::Unknown,
                "Windows didn't say whether a gamepad driver is installed.",
            ),
            (_, RootDevice::NotStarted) => (
                CheckState::Warn,
                "Pyrovision's gamepad driver isn't running, so streams can't use a virtual \
                 gamepad. Keyboard and mouse still work.",
            ),
            (ScQuery::Listing(_), RootDevice::NotFound) => (
                CheckState::Warn,
                "ViGEmBus isn't running, so streams can't use a virtual gamepad. Keyboard and \
                 mouse still work.",
            ),
            // Name Settings' Turn on here once `win_driver::switch_ready` lets its row show
            (ScQuery::NotFound, RootDevice::NotFound) => (
                CheckState::Warn,
                "No gamepad driver is installed, so streams can't use a virtual gamepad. \
                 Keyboard and mouse still work.",
            ),
        };
        HealthCheck::new("gamepad_driver", "Gamepad driver", state, detail)
    }

    /// The control file next to the config file the service's engine uses (its default folder
    /// before the engine has written one). Never in another host's folder.
    pub fn installed_control_file(&self) -> Option<std::path::PathBuf> {
        let service = self.service()?;
        let exe = self.engine_exe(&service)?;
        let dir = match self.engine_config(&service, &exe) {
            Some(config) => parent(&config)?.to_string(),
            None => format!(r"{}\config", parent(&exe)?),
        };
        Some(format!(r"{dir}\{}", crate::engine::CONTROL_FILE).into())
    }

    fn own_service(&self) -> Result<String> {
        self.service().ok_or_else(|| {
            Error::not_found("Pyrovision Engine isn't installed (no PyrovisionEngine service)")
        })
    }
}

impl<S: WinSystem> EngineService for WinEngine<S> {
    fn status(&self) -> ServiceStatus {
        match self.service() {
            Some(name) => {
                let active = self
                    .sys
                    .sc_query(&name)
                    .map(|s| s.contains("RUNNING"))
                    .unwrap_or(false);
                ServiceStatus {
                    name,
                    installed: true,
                    active,
                }
            }
            None => ServiceStatus {
                name: String::new(),
                installed: false,
                active: false,
            },
        }
    }

    /// `sc query`'s state of our service. `None` when there is none or it says nothing known.
    fn run_state(&self) -> Option<ServiceRunState> {
        let name = self.service()?;
        let (phase, detail) = sc_phase(&self.sys.sc_query(&name)?)?;
        Some(ServiceRunState {
            phase,
            restarts: 0,
            active_for_s: None,
            detail,
        })
    }

    fn ask_service_first(&self) -> bool {
        true
    }

    fn control_raises_uac(&self) -> bool {
        true
    }

    /// The elevated copy finds the service again itself (`service_script`): no name is
    /// passed to it.
    fn start(&self) -> Result<()> {
        self.own_service()?;
        self.sys.elevated(&Verb::Service(ServiceAction::Start))
    }

    fn stop(&self) -> Result<()> {
        self.own_service()?;
        self.sys.elevated(&Verb::Service(ServiceAction::Stop))
    }

    fn restart(&self) -> Result<()> {
        self.own_service()?;
        self.sys.elevated(&Verb::Service(ServiceAction::Restart))
    }

    /// Our engine's log only, never another host's: the current `config\logs\engine-*.log`,
    /// else `config\engine.log` (`sunshine` before 0.2.0). Read from the files, so a stopped
    /// engine's log is there too.
    fn read_log(&self) -> Option<String> {
        let dir = self
            .service()
            .and_then(|s| self.engine_exe(&s))
            .and_then(|exe| parent(&exe).map(str::to_string))
            .unwrap_or_else(|| self.own_dir());
        let logs = format!(r"{dir}\config\{SESSION_LOG_DIR}");
        let names = self.sys.file_names(&logs);
        SESSION_LOG_BASES
            .iter()
            .filter_map(|base| newest_session_log(&names, base))
            .find_map(|n| {
                self.sys
                    .read_file_tail(&format!(r"{logs}\{n}"), LOG_READ_MAX)
            })
            .or_else(|| {
                LOG_NAMES.iter().find_map(|n| {
                    self.sys
                        .read_file_tail(&format!(r"{dir}\config\{n}"), LOG_READ_MAX)
                })
            })
    }

    fn read_display_helper_log(&self) -> Option<String> {
        let appdata = self.sys.env("APPDATA").filter(|a| !a.trim().is_empty())?;
        let appdata = appdata.trim_end_matches('\\');
        let file = HELPER_LOG_DIRS.iter().find_map(|dir| {
            self.sys
                .newest_file(&format!(r"{appdata}\{dir}"), HELPER_LOG_PREFIX)
        })?;
        self.sys.read_file_tail(&file, HELPER_LOG_READ_MAX)
    }

    fn screen_driver_installed(&self) -> Option<bool> {
        let found = SCREEN_DEVICES.map(|id| self.sys.root_device(id));
        if found
            .iter()
            .any(|d| matches!(d, RootDevice::Started | RootDevice::NotStarted))
        {
            return Some(true);
        }
        (!found.contains(&RootDevice::Unreadable)).then_some(false)
    }

    fn driver_ours(&self, driver: Driver) -> bool {
        self.sys
            .driver_recorded(win_driver::record_and_inf(driver).0)
    }

    fn driver_change_running(&self) -> bool {
        self.sys.driver_change_running()
    }

    fn driver_state(&self, driver: Driver) -> DriverState {
        let [_, sudovda] = SCREEN_DEVICES;
        let ours = driver_device(driver);
        match self.sys.root_device(ours) {
            RootDevice::Started if self.driver_update_waits(driver, ours) => {
                return DriverState::Update
            }
            RootDevice::Started => return DriverState::On,
            RootDevice::NotStarted => return DriverState::NotStarted,
            RootDevice::Unreadable => return DriverState::Unknown,
            RootDevice::NotFound => {}
        }
        // The other driver the engine takes for the same job
        let other = match driver {
            Driver::Display => self.sys.root_device(sudovda) == RootDevice::Started,
            Driver::Gamepad => matches!(self.sys.sc_query_state(GAMEPAD_SERVICE),
                ScQuery::Listing(s) if s.contains("RUNNING")),
        };
        if other {
            DriverState::Other
        } else {
            DriverState::Off
        }
    }

    fn platform_checks(&self) -> Vec<HealthCheck> {
        // The virtual display driver is the engine's own: the Host reads its status from
        // the engine (`/api/metadata`, host.rs `virtual_display_check`).
        if self.service().is_some() {
            return vec![self.gamepad_check()];
        }
        let others = self.other_hosts();
        if others.is_empty() {
            return Vec::new();
        }
        vec![HealthCheck::new(
            "other_host",
            "Another streaming host",
            CheckState::Warn,
            format!(
                "Another streaming host is installed: {}. Pyrovision Engine isn't, and \
                 Pyrovision Host leaves the other host alone. Install Pyrovision Engine to \
                 stream with Pyrovision.",
                others.join(", ")
            ),
        )]
    }

    fn fix(&self, check_id: &str) -> Result<()> {
        Err(Error::not_found(format!("No automatic fix for {check_id}")))
    }

    /// The environment's override, else [`WinEngine::installed_control_file`].
    fn control_file(&self) -> Option<std::path::PathBuf> {
        let over = self.sys.env(crate::engine::CONTROL_ENV);
        if let Some(p) = over.filter(|p| !p.trim().is_empty()) {
            return Some(p.trim().into());
        }
        self.installed_control_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    const PF: &str = r"C:\Program Files";

    /// A fake Windows: services (name to running, binary), files, folders, and every
    /// elevated script the engine ran.
    #[derive(Default)]
    struct FakeWin {
        env: HashMap<String, String>,
        services: HashMap<String, (bool, String)>,
        files: HashMap<String, String>,
        dirs: HashSet<String>,
        sc_broken: bool,
        devices: HashMap<&'static str, RootDevice>,
        driver_version: Option<&'static str>,
        driver_ours: bool,
        driver_change: bool,
        ran: Mutex<Vec<Verb>>,
    }

    impl FakeWin {
        fn with_service(mut self, name: &str, running: bool, dir: &str) -> Self {
            let bin = format!(r"{PF}\{dir}\tools\pyrovision-service.exe");
            self.services.insert(name.into(), (running, bin));
            self.dirs.insert(format!(r"{PF}\{dir}"));
            self.files
                .insert(format!(r"{PF}\{dir}\pyrovision-engine.exe"), String::new());
            self.files.insert(
                format!(r"{PF}\{dir}\config\engine.log"),
                format!("log of {name}"),
            );
            self
        }
        fn apollo(self) -> Self {
            self.with_service("ApolloService", true, "Apollo")
        }
        fn ours(self) -> Self {
            self.with_service(OWN_SERVICE, false, OWN_INSTALL_DIR)
        }
    }

    impl WinSystem for FakeWin {
        fn env(&self, key: &str) -> Option<String> {
            self.env.get(key).cloned()
        }
        fn sc_query(&self, name: &str) -> Option<String> {
            self.services.get(name).map(|(running, _)| {
                format!(
                    "SERVICE_NAME: {name}\n        STATE              : {}\n",
                    if *running { "4  RUNNING" } else { "1  STOPPED" }
                )
            })
        }
        fn sc_qc(&self, name: &str) -> Option<String> {
            self.services
                .get(name)
                .map(|(_, bin)| {
                    let shown = name.replace("Service", " Service");
                    format!(
                        "        BINARY_PATH_NAME   : \"{bin}\"\n        DISPLAY_NAME       : {shown}\n"
                    )
                })
        }
        fn sc_query_state(&self, name: &str) -> ScQuery {
            if self.sc_broken {
                return ScQuery::Unreadable;
            }
            self.sc_query(name)
                .map_or(ScQuery::NotFound, ScQuery::Listing)
        }
        fn root_device(&self, hardware_id: &str) -> RootDevice {
            self.devices
                .get(hardware_id)
                .copied()
                .unwrap_or(RootDevice::NotFound)
        }
        fn driver_version(&self, _: &str) -> Option<String> {
            self.driver_version.map(String::from)
        }
        fn driver_recorded(&self, _: &str) -> bool {
            self.driver_ours
        }
        fn driver_change_running(&self) -> bool {
            self.driver_change
        }
        fn install_dir(&self) -> Option<String> {
            Some(format!(r"{PF}\Pyrovision"))
        }
        fn is_file(&self, path: &str) -> bool {
            self.files.contains_key(path)
        }
        fn is_dir(&self, path: &str) -> bool {
            self.dirs.contains(path)
        }
        fn read_file(&self, path: &str) -> Option<String> {
            self.files.get(path).cloned()
        }
        fn read_file_tail(&self, path: &str, max: u64) -> Option<String> {
            let text = self.files.get(path)?;
            let from = text.len().saturating_sub(max as usize);
            Some(String::from_utf8_lossy(&text.as_bytes()[from..]).into_owned())
        }
        fn newest_file(&self, dir: &str, prefix: &str) -> Option<String> {
            // No times here: the last name stands in for the newest
            let start = format!(r"{dir}\{prefix}").to_lowercase();
            self.files
                .keys()
                .filter(|p| {
                    p.to_lowercase().starts_with(&start) && !p[dir.len() + 1..].contains('\\')
                })
                .max()
                .cloned()
        }
        fn file_names(&self, dir: &str) -> Vec<String> {
            let start = format!(r"{dir}\");
            self.files
                .keys()
                .filter_map(|p| p.strip_prefix(&start))
                .filter(|n| !n.contains('\\'))
                .map(str::to_string)
                .collect()
        }
        fn elevated(&self, verb: &Verb) -> Result<()> {
            self.ran.lock().unwrap().push(verb.clone());
            Ok(())
        }
    }

    fn engine(sys: FakeWin) -> WinEngine<FakeWin> {
        WinEngine { sys }
    }

    fn ran(e: &WinEngine<FakeWin>) -> Vec<Verb> {
        e.sys.ran.lock().unwrap().clone()
    }

    #[test]
    fn the_display_helpers_log_is_read_from_the_users_appdata() {
        let logs = r"C:\Users\jo\AppData\Roaming\Sunshine\logs";
        // No APPDATA (a service account): nothing
        assert_eq!(
            engine(FakeWin::default().ours()).read_display_helper_log(),
            None
        );
        let with_old_logs = || {
            let mut sys = FakeWin::default().ours();
            sys.env
                .insert("APPDATA".into(), r"C:\Users\jo\AppData\Roaming".into());
            sys.files
                .insert(format!(r"{logs}\sunshine.log"), "not the helper".into());
            sys.files.insert(
                format!(r"{logs}\sunshine_display_helper-20261107.log"),
                "older".into(),
            );
            sys.files.insert(
                format!(r"{logs}\sunshine_display_helper-20261108.log"),
                "[helper] applied the layout\n".into(),
            );
            sys.files.insert(
                format!(r"{logs}\old\sunshine_display_helper-9.log"),
                "deeper".into(),
            );
            sys
        };
        // A 0.1.x engine's folder, while 0.2.0's has none
        assert_eq!(
            engine(with_old_logs()).read_display_helper_log().as_deref(),
            Some("[helper] applied the layout\n")
        );
        // 0.2.0 on (engine patch 0076): Roaming\Pyrovision\logs comes first
        let mut sys = with_old_logs();
        sys.files.insert(
            r"C:\Users\jo\AppData\Roaming\Pyrovision\logs\sunshine_display_helper-20261110-171534-527.log"
                .into(),
            "[helper] 0.2.0\n".into(),
        );
        assert_eq!(
            engine(sys).read_display_helper_log().as_deref(),
            Some("[helper] 0.2.0\n")
        );
    }

    #[test]
    fn sc_query_states_read_as_phases() {
        let listing = |state: &str| {
            format!(
                "SERVICE_NAME: PyrovisionEngine\n        TYPE               : 10  WIN32_OWN_PROCESS\n        \
                 STATE              : {state}\n                                (STOPPABLE, NOT_PAUSABLE, ACCEPTS_SHUTDOWN)\n        \
                 WIN32_EXIT_CODE    : 0  (0x0)\n        CHECKPOINT         : 0x0\n"
            )
        };
        let phase = |state: &str| sc_phase(&listing(state)).map(|(p, _)| p);
        assert_eq!(phase("1  STOPPED"), Some(ServicePhase::Stopped));
        assert_eq!(phase("2  START_PENDING"), Some(ServicePhase::Starting));
        assert_eq!(phase("3  STOP_PENDING"), Some(ServicePhase::Stopping));
        assert_eq!(phase("4  RUNNING"), Some(ServicePhase::Active));
        assert_eq!(sc_phase(&listing("4  RUNNING")).unwrap().1, "running");
        assert_eq!(
            sc_phase("SERVICE_NAME: x\n TYPE : 10  WIN32_OWN_PROCESS\n"),
            None
        );
        assert_eq!(sc_phase(""), None);
    }

    #[test]
    fn the_service_state_is_ours_only() {
        let stopped = engine(FakeWin::default().ours());
        assert_eq!(
            stopped.run_state().map(|s| s.phase),
            Some(ServicePhase::Stopped)
        );
        let running = engine(FakeWin::default().with_service(OWN_SERVICE, true, OWN_INSTALL_DIR));
        assert_eq!(
            running.run_state().map(|s| s.phase),
            Some(ServicePhase::Active)
        );
        // Another host's state is none of ours
        assert_eq!(engine(FakeWin::default().apollo()).run_state(), None);
        assert!(stopped.ask_service_first() && stopped.control_raises_uac());
    }

    #[test]
    fn only_apollo_installed_is_never_acted_on() {
        let e = engine(FakeWin::default().apollo());
        let s = e.status();
        assert!(!s.installed && !s.active && s.name.is_empty(), "{s:?}");
        assert!(e.start().is_err());
        assert!(e.stop().is_err());
        assert!(e.restart().is_err());
        let err = e.restart().unwrap_err();
        assert!(
            err.message.contains("Pyrovision Engine isn't installed"),
            "{}",
            err.message
        );
        assert_eq!(e.control_file(), None);
        assert!(ran(&e).is_empty(), "{:?}", ran(&e));
        // Its log isn't ours either
        assert_eq!(e.read_log(), None);
        // Health says so, and offers no fix
        let checks = e.platform_checks();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].id, "other_host");
        assert_eq!(checks[0].state, CheckState::Warn);
        assert!(checks[0].fix.is_none());
        assert!(
            checks[0].detail.starts_with(
                "Another streaming host is installed: Apollo Service. Pyrovision Engine isn't"
            ),
            "{}",
            checks[0].detail
        );
    }

    #[test]
    fn the_gamepad_driver_is_read_from_windows() {
        let gamepad = |sys: FakeWin| {
            let checks = engine(sys).platform_checks();
            assert_eq!(checks.len(), 1);
            assert_eq!(checks[0].id, "gamepad_driver");
            assert!(checks[0].fix.is_none());
            (checks[0].state, checks[0].detail.clone())
        };
        let (state, detail) = gamepad(FakeWin::default().ours());
        assert_eq!(state, CheckState::Warn);
        assert!(
            detail.starts_with("No gamepad driver is installed"),
            "{detail}"
        );
        let (state, detail) = gamepad(FakeWin::default().ours().with_service(
            GAMEPAD_SERVICE,
            false,
            "x",
        ));
        assert_eq!(state, CheckState::Warn);
        assert!(detail.starts_with("ViGEmBus isn't running"), "{detail}");
        let (state, _) = gamepad(FakeWin::default().ours().with_service(
            GAMEPAD_SERVICE,
            true,
            "x",
        ));
        assert_eq!(state, CheckState::Ok);
        // A failure of sc itself doesn't claim anything about the driver
        let mut sys = FakeWin::default().ours();
        sys.sc_broken = true;
        let checks = engine(sys).platform_checks();
        assert_eq!(checks[0].state, CheckState::Unknown);
        assert!(
            !checks[0].detail.contains("streams can't"),
            "{}",
            checks[0].detail
        );
    }

    #[test]
    fn either_gamepad_driver_will_do() {
        let check = |vigem: Option<bool>, ours| {
            let mut sys = FakeWin::default().ours();
            if let Some(running) = vigem {
                sys = sys.with_service(GAMEPAD_SERVICE, running, "x");
            }
            sys.devices.insert(GAMEPAD_DEVICE, ours);
            let c = engine(sys).platform_checks().remove(0);
            (c.state, c.detail)
        };
        use RootDevice::*;
        for (vigem, ours, state, start) in [
            (
                None,
                Started,
                CheckState::Ok,
                "Pyrovision's gamepad driver is",
            ),
            (Some(false), Started, CheckState::Ok, "Pyrovision's gamepad"),
            (
                Some(true),
                NotStarted,
                CheckState::Ok,
                "ViGEmBus is running",
            ),
            (
                Some(true),
                Unreadable,
                CheckState::Ok,
                "ViGEmBus is running",
            ),
            (None, NotStarted, CheckState::Warn, "Pyrovision's gamepad"),
            (Some(false), NotFound, CheckState::Warn, "ViGEmBus isn't"),
            (None, Unreadable, CheckState::Unknown, "Windows didn't say"),
        ] {
            let (s, detail) = check(vigem, ours);
            assert_eq!(s, state, "{vigem:?} {ours:?}");
            assert!(detail.starts_with(start), "{detail}");
        }
    }

    #[test]
    fn the_screen_driver_is_looked_for_in_the_device_list() {
        let installed = |devices: &[(&'static str, RootDevice)]| {
            let mut sys = FakeWin::default().ours();
            sys.devices.extend(devices.iter().copied());
            engine(sys).screen_driver_installed()
        };
        let [ours, sudovda] = SCREEN_DEVICES;
        assert_eq!(installed(&[]), Some(false));
        assert_eq!(installed(&[(ours, RootDevice::Started)]), Some(true));
        assert_eq!(installed(&[(ours, RootDevice::NotStarted)]), Some(true));
        assert_eq!(installed(&[(sudovda, RootDevice::Started)]), Some(true));
        assert_eq!(installed(&[(ours, RootDevice::Unreadable)]), None);
    }

    #[test]
    fn an_update_is_offered_for_our_own_older_driver() {
        let state = |driver, device, seen, ours, has, ships: &str| {
            let mut sys = FakeWin::default().ours();
            sys.devices.insert(device, seen);
            sys.driver_ours = ours;
            sys.driver_version = has;
            let inf = win_driver::record_and_inf(driver).1;
            let text = format!("[Version]\nDriverVer=12/22/2026,{ships}\n");
            sys.files.insert(format!(r"{PF}\Pyrovision\{inf}"), text);
            engine(sys).driver_state(driver)
        };
        use RootDevice::*;
        let has = Some("1.6.4.0");
        for (driver, device) in [
            (Driver::Display, SCREEN_DEVICES[0]),
            (Driver::Gamepad, GAMEPAD_DEVICE),
        ] {
            let state = |seen, ours, has, ships| state(driver, device, seen, ours, has, ships);
            assert_eq!(state(Started, true, has, "1.6.10.0"), DriverState::Update);
            for (seen, ours, has, ships, want) in [
                (Started, true, has, "1.6.4.0", DriverState::On),
                (Started, true, has, "1.6.3.9", DriverState::On),
                (Started, false, has, "1.6.10.0", DriverState::On),
                (Started, true, None, "1.6.10.0", DriverState::On),
                (Started, true, has, "x", DriverState::On),
                (NotStarted, true, has, "1.6.10.0", DriverState::NotStarted),
            ] {
                assert_eq!(
                    state(seen, ours, has, ships),
                    want,
                    "{seen:?} {ours} {ships}"
                );
            }
        }
    }

    #[test]
    fn whose_driver_and_whether_one_changes_come_from_windows() {
        for yes in [true, false] {
            let mut sys = FakeWin::default().ours();
            (sys.driver_ours, sys.driver_change) = (yes, yes);
            let e = engine(sys);
            assert_eq!(e.driver_ours(Driver::Display), yes);
            assert_eq!(e.driver_ours(Driver::Gamepad), yes);
            assert_eq!(e.driver_change_running(), yes);
        }
    }

    #[test]
    fn a_drivers_row_is_read_from_windows() {
        let state = |driver, devices: &[(&'static str, RootDevice)], vigem: Option<bool>| {
            let mut sys = FakeWin::default().ours();
            sys.devices.extend(devices.iter().copied());
            if let Some(running) = vigem {
                sys = sys.with_service(GAMEPAD_SERVICE, running, "x");
            }
            engine(sys).driver_state(driver)
        };
        use RootDevice::*;
        let [ours, sudovda] = SCREEN_DEVICES;
        for (driver, device) in [(Driver::Display, ours), (Driver::Gamepad, GAMEPAD_DEVICE)] {
            assert_eq!(state(driver, &[], None), DriverState::Off);
            for (seen, want) in [
                (Started, DriverState::On),
                (NotStarted, DriverState::NotStarted),
                (Unreadable, DriverState::Unknown),
            ] {
                assert_eq!(state(driver, &[(device, seen)], None), want);
            }
        }
        // Another driver for the same job: nothing of ours to turn off
        let display = |seen| state(Driver::Display, &[(sudovda, seen)], Some(true));
        assert_eq!(display(Started), DriverState::Other);
        assert_eq!(display(NotStarted), DriverState::Off);
        let gamepad = |running| state(Driver::Gamepad, &[], Some(running));
        assert_eq!(gamepad(true), DriverState::Other);
        assert_eq!(gamepad(false), DriverState::Off);
    }

    #[test]
    fn the_display_name_comes_from_sc_qc() {
        let out = "SERVICE_NAME: X\n        BINARY_PATH_NAME   : x.exe\n        DISPLAY_NAME       : My Host : v2\n";
        assert_eq!(sc_display_name(out).as_deref(), Some("My Host : v2"));
        assert_eq!(
            sc_display_name("        BINARY_PATH_NAME   : x.exe\n"),
            None
        );
        assert_eq!(sc_display_name("        DISPLAY_NAME       :   \n"), None);
    }

    #[test]
    fn with_both_installed_only_ours_is_driven() {
        let e = engine(FakeWin::default().apollo().ours());
        let s = e.status();
        assert_eq!(s.name, OWN_SERVICE);
        assert!(s.installed);
        // Apollo's service runs, ours doesn't: the status is ours
        assert!(!s.active);
        e.start().unwrap();
        e.stop().unwrap();
        e.restart().unwrap();
        assert_eq!(
            ran(&e),
            [
                Verb::Service(ServiceAction::Start),
                Verb::Service(ServiceAction::Stop),
                Verb::Service(ServiceAction::Restart),
            ]
        );
        // What the elevated copy runs names only ours
        for a in [
            ServiceAction::Start,
            ServiceAction::Stop,
            ServiceAction::Restart,
        ] {
            let script = service_script(a, OWN_SERVICE);
            assert!(
                script.contains("'PyrovisionEngine'") && !script.contains("Apollo"),
                "{script}"
            );
        }
        assert_eq!(e.read_log().as_deref(), Some("log of PyrovisionEngine"));
        // Ours is installed: nothing to warn about
        assert!(e.platform_checks().iter().all(|c| c.id != "other_host"));
    }

    /// The control file is next to the config the service's engine reads: one its command
    /// line names, else the default next to pyrovision-engine.exe, config file there yet or
    /// not.
    #[test]
    fn the_control_file_is_next_to_the_services_config() {
        let shown = |e: &WinEngine<FakeWin>| e.control_file().unwrap().display().to_string();
        let dir = format!(r"{PF}\{OWN_INSTALL_DIR}");
        let default = format!(r"{dir}\config\pyrovision-control.json");
        assert_eq!(shown(&engine(FakeWin::default().ours())), default);

        let mut sys = FakeWin::default().ours();
        sys.files
            .insert(format!(r"{dir}\config\engine.conf"), String::new());
        assert_eq!(shown(&engine(sys)), default);

        let mut sys = FakeWin::default().ours();
        sys.services.get_mut(OWN_SERVICE).unwrap().1 =
            format!(r#"{dir}\tools\sunshinesvc.exe" "D:\pv test\my.conf"#);
        assert_eq!(shown(&engine(sys)), r"D:\pv test\pyrovision-control.json");

        // The override, as PYROVISION_ENGINE_SERVICE: blank is no override
        let mut sys = FakeWin::default().ours();
        sys.env
            .insert(crate::engine::CONTROL_ENV.into(), r"D:\dev\key.json".into());
        assert_eq!(shown(&engine(sys)), r"D:\dev\key.json");
        let mut sys = FakeWin::default().ours();
        sys.env
            .insert(crate::engine::CONTROL_ENV.into(), " ".into());
        assert_eq!(shown(&engine(sys)), default);
    }

    #[test]
    fn only_an_installed_host_counts_as_installed() {
        let installed = r"C:\Users\jo\AppData\Local\Pyrovision Host\pyrovision.exe";
        let have = |p: &str| {
            p == r"C:\Users\jo\AppData\Local\Pyrovision Host\uninstall.exe" || p == installed
        };
        let build = r"C:\pvwork\pv-main\host\app\target\release\pyrovision.exe";
        assert_eq!(
            installed_host_exe(installed, &[], have).as_deref(),
            Some(installed)
        );
        assert_eq!(installed_host_exe(build, &[], have), None);
        assert_eq!(installed_host_exe("pyrovision.exe", &[], have), None);
        // A build run while the Host is installed: the uninstall key names the installed one
        // (Tauri writes the folder in quotes)
        let hkcu = format!(
            "\r\nHKEY_CURRENT_USER\\{HOST_UNINSTALL_KEY}\r\n    InstallLocation    REG_SZ    \"C:\\Users\\jo\\AppData\\Local\\Pyrovision Host\"\r\n"
        );
        assert_eq!(
            installed_host_exe(build, &[None, Some(hkcu.clone())], have).as_deref(),
            Some(installed)
        );
        // Both kinds installed (a per-user install left beside the per-machine one): the one
        // running, else HKLM's (listed first)
        let pf = r"C:\Program Files\Pyrovision Host\pyrovision.exe";
        let hklm = format!(
            "\r\nHKEY_LOCAL_MACHINE\\{HOST_UNINSTALL_KEY}\r\n    InstallLocation    REG_SZ    \"C:\\Program Files\\Pyrovision Host\"\r\n"
        );
        let both = |p: &str| have(p) || p == pf;
        let keys = [Some(hklm), Some(hkcu.clone())];
        assert_eq!(installed_host_exe(pf, &keys, both).as_deref(), Some(pf));
        assert_eq!(
            installed_host_exe(installed, &keys, both).as_deref(),
            Some(installed)
        );
        assert_eq!(installed_host_exe(build, &keys, both).as_deref(), Some(pf));
        // A key whose folder has no Host any more: not it
        let gone = "    InstallLocation    REG_SZ    D:\\Old\\\r\n".to_string();
        assert_eq!(installed_host_exe(build, &[Some(gone)], have), None);
        assert_eq!(
            reg_install_location("    InstallLocation    REG_SZ    D:\\Old\\\r\n").as_deref(),
            Some(r"D:\Old")
        );
        assert_eq!(reg_install_location("ERROR: not found"), None);
    }

    /// Start at login (the Run value) that starts another copy than the installed Host (a
    /// per-user install's, from before the per-machine one) is pointed at the installed one.
    #[test]
    fn start_at_login_follows_the_installed_host() {
        let pf = r"C:\Program Files\Pyrovision Host\pyrovision-host.exe";
        let listing = |v: &str| {
            format!(
                "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    Pyrovision Host    REG_SZ    {v}\r\n"
            )
        };
        let old = listing(
            r#""C:\Users\jo\AppData\Local\Pyrovision Host\pyrovision-host.exe" --minimized"#,
        );
        assert_eq!(
            run_value_repair(&old, pf).as_deref(),
            Some(r#""C:\Program Files\Pyrovision Host\pyrovision-host.exe" --minimized"#)
        );
        // Already the installed one (in any case): nothing to do
        let mine = listing(&host_run_value(&pf.to_uppercase()));
        assert_eq!(run_value_repair(&mine, pf), None);
        // No entry
        assert_eq!(
            run_value_repair("ERROR: The system was unable to find the value", pf),
            None
        );
    }

    /// An older per-user install is cleaned up by the Host as its own user, only from where
    /// it must be and only with its own uninstaller.
    #[test]
    fn a_leftover_per_user_install_only_from_its_own_folder() {
        let lad = r"C:\Users\jo\AppData\Local";
        let dir = r"C:\Users\jo\AppData\Local\Pyrovision Host";
        let pf = r"C:\Program Files\Pyrovision Host\pyrovision-host.exe";
        let us = format!("\"{dir}\\uninstall.exe\"");
        let loc = format!("\"{dir}\"");
        let hkcu = format!(
            "\r\nHKEY_CURRENT_USER\\{HOST_UNINSTALL_KEY}\r\n    UninstallString    REG_SZ    {us}\r\n"
        );
        assert_eq!(reg_value(&hkcu, "UninstallString"), Some(us.clone()));
        assert_eq!(reg_value("ERROR: not found", "UninstallString"), None);
        assert_eq!(
            leftover_user_install(Some(&us), Some(&loc), lad, pf).as_deref(),
            Some(dir)
        );
        // Case and a trailing backslash don't matter
        assert!(leftover_user_install(
            Some(&us.to_uppercase()),
            Some(&format!("{dir}\\")),
            &format!("{lad}\\"),
            pf
        )
        .is_some());
        // Elsewhere, another uninstaller, extra arguments, no key: never run
        for (u, l) in [
            (us.clone(), r#""D:\Pyrovision Host""#.to_string()),
            (r#""C:\Windows\evil.exe""#.to_string(), loc.clone()),
            (format!("{us} /S"), loc.clone()),
            (format!("\"{lad}\\Other\\uninstall.exe\""), loc.clone()),
        ] {
            assert_eq!(
                leftover_user_install(Some(&u), Some(&l), lad, pf),
                None,
                "{u} {l}"
            );
        }
        assert_eq!(leftover_user_install(None, Some(&loc), lad, pf), None);
        assert_eq!(leftover_user_install(Some(&us), None, lad, pf), None);
        assert_eq!(leftover_user_install(Some(&us), Some(&loc), "", pf), None);
        // The Host that stays is that install (the only one): not a leftover
        let me = format!(r"{dir}\pyrovision-host.exe");
        assert_eq!(leftover_user_install(Some(&us), Some(&loc), lad, &me), None);
    }

    /// A fake account's entries for [`turn_off_login_entries`]: what is there, what removal
    /// answers, and every call in order.
    struct Entries {
        task: LoginTask,
        removal: TaskRemoval,
        run_value: bool,
        run_value_sticks: Option<String>,
        calls: Vec<&'static str>,
    }

    impl Entries {
        fn new(task: LoginTask, removal: TaskRemoval, run_value: bool) -> Self {
            Entries {
                task,
                removal,
                run_value,
                run_value_sticks: None,
                calls: Vec::new(),
            }
        }
    }

    impl LoginEntries for Entries {
        fn task(&mut self) -> LoginTask {
            self.calls.push("task");
            self.task.clone()
        }
        fn remove_task(&mut self) -> TaskRemoval {
            self.calls.push("remove task");
            if matches!(self.removal, TaskRemoval::Removed) {
                self.task = LoginTask::None;
            }
            self.removal.clone()
        }
        fn run_value(&mut self) -> bool {
            self.calls.push("run value");
            self.run_value
        }
        fn remove_run_value(&mut self) -> std::result::Result<(), String> {
            self.calls.push("remove run value");
            match &self.run_value_sticks {
                Some(why) => Err(why.clone()),
                None => {
                    self.run_value = false;
                    Ok(())
                }
            }
        }
    }

    /// Start at login off (VM 0029 #2): every result checked; a task or value that isn't there
    /// is already off; a task this account can't remove (an elevated installer made it) or a
    /// Run value that stays is "still on", never "off".
    #[test]
    fn start_at_login_off_checks_every_result() {
        let mine = LoginTask::Mine {
            program: r"C:\Program Files\Pyrovision\pyrovision.exe".into(),
            settings_ok: true,
        };
        // Both there, both removed
        let mut e = Entries::new(mine.clone(), TaskRemoval::Removed, true);
        assert_eq!(turn_off_login_entries(&mut e), Ok(()));
        assert!(!e.run_value && e.task == LoginTask::None);
        // Nothing there (schtasks and reg would both fail here): already off
        let mut e = Entries::new(LoginTask::None, TaskRemoval::NotThere, false);
        assert_eq!(turn_off_login_entries(&mut e), Ok(()));
        assert_eq!(e.calls, vec!["task", "remove task", "run value"]);
        // Only the Run value (the VM's C2): removed, the task's absence is fine
        let mut e = Entries::new(LoginTask::None, TaskRemoval::NotThere, true);
        assert_eq!(turn_off_login_entries(&mut e), Ok(()));
        assert!(!e.run_value);
        // The VM's case: a task an elevated process made; this account may not remove it
        let mut e = Entries::new(mine.clone(), TaskRemoval::Denied, true);
        let still = turn_off_login_entries(&mut e).unwrap_err();
        assert_eq!(
            still.message,
            "Start at login is still on: this account can't remove its task. Remove \
             \"Pyrovision Host\" in Task Scheduler as an administrator."
        );
        assert_eq!(still.detail, None);
        assert!(!e.run_value, "the Run value goes all the same");
        // A task that couldn't be read (reads as none) is removed too, and its refusal counts
        let mut e = Entries::new(LoginTask::None, TaskRemoval::Denied, false);
        assert!(turn_off_login_entries(&mut e).is_err());
        // Any other failure: still on, with the code for the log
        let mut e = Entries::new(
            mine.clone(),
            TaskRemoval::Failed("0x80041318".into()),
            false,
        );
        let still = turn_off_login_entries(&mut e).unwrap_err();
        assert_eq!(
            still.message,
            "Start at login is still on: Windows didn't let it be removed."
        );
        assert_eq!(still.detail.as_deref(), Some("logon task: 0x80041318"));
        // A Run value that stays
        let mut e = Entries::new(LoginTask::None, TaskRemoval::NotThere, true);
        e.run_value_sticks = Some("reg: access is denied".into());
        let still = turn_off_login_entries(&mut e).unwrap_err();
        assert_eq!(
            still.detail.as_deref(),
            Some("Run value: reg: access is denied")
        );
        // Another account's task stays and isn't touched; this account's Run value goes
        let mut e = Entries::new(LoginTask::Others, TaskRemoval::Denied, true);
        assert_eq!(turn_off_login_entries(&mut e), Ok(()));
        assert!(!e.calls.contains(&"remove task"));
        assert!(!e.run_value);
    }

    /// The removal script answers in one word by Task Scheduler's error code, never by
    /// Windows's translated messages.
    #[test]
    fn the_logon_task_removal_answers() {
        assert_eq!(login_task_removal("removed\r\n"), TaskRemoval::Removed);
        assert_eq!(login_task_removal("\u{feff}none"), TaskRemoval::NotThere);
        assert_eq!(login_task_removal("denied"), TaskRemoval::Denied);
        assert_eq!(
            login_task_removal("failed 0x80041318"),
            TaskRemoval::Failed("0x80041318".into())
        );
        assert_eq!(
            login_task_removal(""),
            TaskRemoval::Failed("no answer".into())
        );
        assert_eq!(
            login_task_removal("Zugriff verweigert"),
            TaskRemoval::Failed("Zugriff verweigert".into())
        );
        let d = login_task_delete_script();
        assert!(d.contains("$f.DeleteTask('Pyrovision Host', 0)"));
        assert!(d.contains("$f = $s.GetFolder('\\')"));
        assert!(d.contains("'0x80070002') { 'none' }") && d.contains("'0x80070005') { 'denied' }"));
        assert!(d.contains("'0x{0:X8}' -f $e.HResult"));
        assert!(!d.contains("schtasks"));
    }

    /// The logon task as the query script reads it (JSON, UTF-8, so a non-ASCII path comes
    /// through whole), and the task it creates.
    #[test]
    fn the_logon_task_read_and_made() {
        let old = r"C:\Users\Zoë\AppData\Local\Pyrovision Host\pyrovision-host.exe";
        let pf = r"C:\Program Files\Pyrovision Host\pyrovision-host.exe";
        let json = r#"{"execute":"\"C:\\Users\\Zoë\\AppData\\Local\\Pyrovision Host\\pyrovision-host.exe\"","mine":true,"settings_ok":true}"#;
        let t = login_task(json);
        assert_eq!(
            t,
            LoginTask::Mine {
                program: old.into(),
                settings_ok: true
            }
        );
        // With a byte order mark in front: the same
        assert_eq!(login_task(&format!("\u{feff}{json}\r\n")), t);
        // Another copy: made again; the Run value isn't one too many
        assert!(t.starts(old) && !t.starts(pf));
        assert!(t.needs_remaking(pf) && !t.needs_remaking(old));
        // This copy but AC only or a time limit: made again too
        let ac_only = LoginTask::Mine {
            program: pf.into(),
            settings_ok: false,
        };
        assert!(ac_only.starts(pf) && ac_only.needs_remaking(pf));
        assert!(!LoginTask::Others.needs_remaking(pf) && !LoginTask::Others.starts(pf));
        assert!(!LoginTask::None.needs_remaking(pf));
        assert_eq!(
            login_task(r#"{"execute":"C:\\x.exe","mine":false}"#),
            LoginTask::Others
        );
        assert_eq!(login_task(""), LoginTask::None);
        let q = login_task_query_script();
        assert!(q.contains("[Console]::OutputEncoding = [System.Text.Encoding]::UTF8"));
        // This account's by SID, never the bare user name
        assert!(q.contains("mine = [bool]($sid -eq $me)"));
        assert!(!q.contains("$env:USERNAME"));
        assert!(
            q.contains("-not $s.DisallowStartIfOnBatteries -and -not $s.StopIfGoingOnBatteries")
        );
        assert!(q.contains("-TaskName 'Pyrovision Host'"));
        let c = login_task_create_script(r"C:\Program Files\Pyrovision Host\pyrovision-host.exe");
        for part in [
            r"-Execute 'C:\Program Files\Pyrovision Host\pyrovision-host.exe' -Argument '--minimized'",
            "New-ScheduledTaskTrigger -AtLogOn -User $u",
            "-AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)",
            "-LogonType Interactive -RunLevel Limited",
            "-Force",
        ] {
            assert!(c.contains(part), "{part} not in {c}");
        }
        // A Host run as administrator gives it no USERNAME (`command::system_env`)
        assert!(!c.contains("$env:"));
        // A quote in the path stays inside its string
        assert!(login_task_create_script(r"C:\Jo's\pyrovision-host.exe")
            .contains(r"-Execute 'C:\Jo''s\pyrovision-host.exe'"));
    }

    /// The uninstall's "Remove settings and pairings" (the installer's pyrovision-app.ps1)
    /// names every file and folder the app writes there, and nothing that isn't the app's (the
    /// whole folders go only when empty).
    #[test]
    fn the_uninstaller_deletes_the_hosts_own_files() {
        let script = super::super::engine_installer_file(
            "src_assets/windows/misc/migration/pyrovision-app.ps1",
        );
        // The setup EXE's done screen names them again
        let setup = super::super::engine_installer_file(
            "packaging/windows/bootstrapper/VibeshineInstaller.cs",
        );
        // The names the code writes, and their temporary copies as the code makes them
        let tmp = |name: &str, ext: &str| {
            std::path::Path::new(name)
                .with_extension(ext)
                .display()
                .to_string()
        };
        let roaming = [
            crate::store::CONFIG_FILE.to_string(),
            tmp(crate::store::CONFIG_FILE, "json.tmp"),
            crate::host::ICON_DIR.to_string(),
            crate::link_identity::KEY_FILE.to_string(),
            tmp(crate::link_identity::KEY_FILE, "key.tmp"),
        ];
        let local = [
            crate::hostlog::FILE.to_string(),
            format!("{}.1", crate::hostlog::FILE),
            crate::session_log::FILE.to_string(),
            format!("{}.*.tmp", crate::session_log::FILE),
            crate::vdisplay::STATE_FILE.to_string(),
            tmp(crate::vdisplay::STATE_FILE, "json.tmp"),
            crate::host::DESKTOP_SINCE_FILE.to_string(),
            crate::host::SAVED_MANIFEST.to_string(),
            crate::host::SAVED_SIGNATURE.to_string(),
            format!(".{}.tmp", crate::host::SAVED_MANIFEST),
            format!(".{}.tmp", crate::host::SAVED_SIGNATURE),
            crate::report::REPORTS_DIR.to_string(),
            crate::crash::CRASH_DIR.to_string(),
        ];
        let named = roaming
            .iter()
            .map(|f| format!("(Join-Path $roaming '{f}')"))
            .chain(local.iter().map(|f| format!("(Join-Path $local '{f}')")));
        // An entry of a list, not a mention elsewhere in the script
        let listed = |f: &str| script.lines().any(|l| l.trim().trim_end_matches(',') == f);
        let shown = roaming
            .iter()
            .map(|f| format!(r#"@"AppData\Roaming\Pyrovision\{f}""#))
            .chain(
                local
                    .iter()
                    .map(|f| format!(r#"@"AppData\Local\Pyrovision\{f}""#)),
            );
        for (f, cs) in named.zip(shown) {
            assert!(listed(&f), "{f} not in pyrovision-app.ps1");
            assert!(setup.contains(&cs), "{cs} not in VibeshineInstaller.cs");
        }
        // The folders themselves only when empty (no -Recurse on them)
        assert!(script.contains(
            "    Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue  # only when empty"
        ));
    }

    #[test]
    fn config_arguments_of_a_service_command_line() {
        let qc = |v: &str| format!("        BINARY_PATH_NAME   : {v}\n");
        let arg = |v: &str| sc_config_arg(&qc(v), r"C:\PF\Engine");
        assert_eq!(arg(r#""C:\P F\svc.exe""#), None);
        assert_eq!(
            arg(r#""C:\P F\svc.exe" --x "C:\P F\a.conf""#).as_deref(),
            Some(r"C:\P F\a.conf")
        );
        assert_eq!(
            arg(r"C:\svc.exe C:\cfg\B.CONF").as_deref(),
            Some(r"C:\cfg\B.CONF")
        );
        assert_eq!(
            arg(r"C:\svc.exe \\nas\pv\a.conf").as_deref(),
            Some(r"\\nas\pv\a.conf")
        );
        // Relative: in the engine's folder
        assert_eq!(
            arg(r"C:\svc.exe config\mine.conf").as_deref(),
            Some(r"C:\PF\Engine\config\mine.conf")
        );
        assert_eq!(
            arg(r"C:\svc.exe .\a.conf").as_deref(),
            Some(r"C:\PF\Engine\a.conf")
        );
        // Options, climbing out, a drive without a root: not a config file
        assert_eq!(arg(r"C:\svc.exe --config=C:\a.conf"), None);
        assert_eq!(arg(r"C:\svc.exe -c.conf"), None);
        assert_eq!(arg(r"C:\svc.exe ..\x.conf"), None);
        assert_eq!(arg(r"C:\svc.exe C:a.conf"), None);
        assert_eq!(arg(r"C:\svc.exe \a.conf"), None);
        assert_eq!(sc_config_arg("nothing", "C:"), None);
    }

    #[test]
    fn the_control_file_is_never_another_hosts() {
        // Our service exists but its binary is gone: no fallback to Apollo's folder
        let mut sys = FakeWin::default().apollo().ours();
        sys.files
            .remove(r"C:\Program Files\Pyrovision\pyrovision-engine.exe");
        assert_eq!(engine(sys).control_file(), None);
    }

    #[test]
    fn nothing_installed_says_nothing() {
        let e = engine(FakeWin::default());
        assert!(!e.status().installed);
        assert!(e.start().is_err());
        assert!(ran(&e).is_empty());
        assert!(e.platform_checks().iter().all(|c| c.id != "other_host"));
        assert_eq!(e.read_log(), None);
    }

    #[test]
    fn names_each_other_host_once() {
        let mut sys =
            FakeWin::default()
                .apollo()
                .with_service("SunshineService", false, "Sunshine");
        sys.dirs.insert(format!(r"{PF}\Vibepollo"));
        sys.dirs.insert(format!(r"{PF}\Vibeshine"));
        let e = engine(sys);
        assert_eq!(
            e.other_hosts(),
            [
                "Apollo Service",
                "Sunshine Service",
                "Vibepollo",
                "Vibeshine"
            ]
        );
        // A folder alone (service removed) still counts
        let mut sys = FakeWin::default();
        sys.dirs.insert(format!(r"{PF}\Sunshine"));
        let e = engine(sys);
        assert_eq!(e.other_hosts(), ["Sunshine"]);
        // Nothing in it uses a driver
        assert!(!e.other_host_works());
    }

    #[test]
    fn a_leftover_folder_uses_no_driver() {
        let works = |file: &str| {
            let mut sys = FakeWin::default();
            sys.dirs.insert(format!(r"{PF}\Sunshine"));
            sys.files
                .insert(format!(r"{PF}\Sunshine\{file}"), String::new());
            engine(sys).other_host_works()
        };
        assert!(works("sunshine.exe") && works("Sunshine.EXE"));
        assert!(!works("sunshine.log"));
        assert!(engine(FakeWin::default().apollo()).other_host_works());
        assert!(!engine(FakeWin::default()).other_host_works());
    }

    #[test]
    fn the_explicit_override_is_used() {
        let mut sys = FakeWin::default().apollo();
        sys.env.insert(OVERRIDE_ENV.into(), "MyDevEngine".into());
        let e = engine(sys);
        assert_eq!(e.status().name, "MyDevEngine");
        e.restart().unwrap();
        assert_eq!(ran(&e), [Verb::Service(ServiceAction::Restart)]);
        // An empty override is no override
        let mut sys = FakeWin::default().apollo();
        sys.env.insert(OVERRIDE_ENV.into(), " ".into());
        assert!(!engine(sys).status().installed);
    }

    #[test]
    fn the_newest_session_log_is_picked_by_its_stamp() {
        let names = |v: &[&str]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let n = names(&[
            "engine-20261114-235959-999.log",
            "engine-20261115-185952-120.log",
            // Rolled-over parts of the newest run, and of a later one: not the current log
            "engine-20261115-185952-120.log.1",
            "engine-20261116-010000-000.log.2",
            "engine-20261115-090000-500.log",
            "engine.log",
            "engine-backup.log",
            "sunshine-20261201-000000-000.log",
            "sunshine_display_helper-20261201-000000-000.log",
        ]);
        assert_eq!(
            newest_session_log(&n, "engine"),
            Some("engine-20261115-185952-120.log")
        );
        assert_eq!(
            newest_session_log(&n, "sunshine"),
            Some("sunshine-20261201-000000-000.log")
        );
        // Without the milliseconds, and in another case (Windows names are case-blind)
        let n = names(&[
            "Engine-20261115-120000.LOG",
            "engine-20261115-110000-001.log",
        ]);
        assert_eq!(
            newest_session_log(&n, "engine"),
            Some("Engine-20261115-120000.LOG")
        );
        assert_eq!(
            newest_session_log(&names(&["engine.log", "engine-.log"]), "engine"),
            None
        );
        assert_eq!(newest_session_log(&[], "engine"), None);
    }

    #[test]
    fn a_stopped_engines_log_is_read_from_its_logs_folder() {
        let logs = format!(r"{PF}\{OWN_INSTALL_DIR}\config\logs");
        let mut sys = FakeWin::default().ours();
        sys.files.insert(
            format!(r"{logs}\engine-20261115-185952-120.log"),
            "current run\n".into(),
        );
        sys.files.insert(
            format!(r"{logs}\engine-20261115-090000-500.log"),
            "earlier run\n".into(),
        );
        sys.files.insert(
            format!(r"{logs}\engine-20261115-185952-120.log.1"),
            "rolled over\n".into(),
        );
        // The service is stopped (ours() is) and the old config\engine.log is still there
        assert_eq!(engine(sys).read_log().as_deref(), Some("current run\n"));
        // The cap holds for the new files too
        let mut sys = FakeWin::default().ours();
        let big = "x".repeat(LOG_READ_MAX as usize + 10);
        sys.files
            .insert(format!(r"{logs}\engine-20261115-185952-120.log"), big);
        assert_eq!(
            engine(sys).read_log().map(|l| l.len()),
            Some(LOG_READ_MAX as usize)
        );
        // A 0.1.x engine's session logs, when there is no engine-*.log
        let mut sys = FakeWin::default().ours();
        sys.files.insert(
            format!(r"{logs}\sunshine-20261001-100000-000.log"),
            "0.1.x\n".into(),
        );
        assert_eq!(engine(sys).read_log().as_deref(), Some("0.1.x\n"));
    }

    #[test]
    fn program_files_from_the_environment() {
        let mut sys = FakeWin::default();
        sys.env.insert("ProgramFiles".into(), r"D:\Apps".into());
        sys.files.insert(
            r"D:\Apps\Pyrovision\config\engine.log".into(),
            "ours".into(),
        );
        assert_eq!(engine(sys).read_log().as_deref(), Some("ours"));
    }

    #[test]
    fn parses_sc_qc() {
        let out = "        TYPE               : 10  WIN32_OWN_PROCESS\n        BINARY_PATH_NAME   : \"C:\\Program Files\\Pyrovision\\Engine\\tools\\sunshinesvc.exe\" --flag\n";
        assert_eq!(
            sc_binary_path(out).as_deref(),
            Some("C:\\Program Files\\Pyrovision\\Engine\\tools\\sunshinesvc.exe")
        );
        assert_eq!(
            sc_binary_path("BINARY_PATH_NAME : C:\\x\\svc.exe -k").as_deref(),
            Some("C:\\x\\svc.exe")
        );
        assert_eq!(sc_binary_path("nothing"), None);
    }
}
