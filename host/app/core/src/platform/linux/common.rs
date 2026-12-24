//! Linux, any desktop: commands, the session launcher (`systemd-run --user`), Omarchy power,
//! the systemd user engine unit, ufw and firewalld, XDG autostart and `xdg-open`.

use super::*;

/// `xdg-open`, started like the user's apps ([`SessionLauncher`]: through the user manager
/// with the session's environment, not the Host's AppImage one, and not a child of the
/// Host).
pub(super) struct XdgOpen;

impl XdgOpen {
    fn open(&self, target: &str) -> Result<()> {
        // Only an absolute path or an https URL: never something xdg-open could read as
        // an option
        if !(target.starts_with('/') || target.starts_with("https://")) {
            return Err(Error::bad_request("Only a page or a folder opens here"));
        }
        SessionLauncher.spawn(&LaunchSpec {
            name: "open".into(),
            argv: vec!["xdg-open".into(), target.into()],
            working_dir: None,
            env: Default::default(),
        })
    }
}

impl Opener for XdgOpen {
    fn open_url(&self, url: &str) -> Result<()> {
        self.open(url)
    }

    fn open_folder(&self, path: &Path) -> Result<()> {
        self.open(
            path.to_str()
                .ok_or_else(|| Error::bad_request("The folder's name isn't UTF-8"))?,
        )
    }
}

#[cfg(test)]
thread_local! {
    /// Tests, inside [`spy_commands`]: the command lines this thread would have run.
    static SPIED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// Tests: run `f` with no command started on this thread ([`run`], [`run_args`] and
/// [`run_bytes`] fail at once); returns the command lines it would have run.
#[cfg(test)]
pub(super) fn spy_commands(f: impl FnOnce()) -> Vec<String> {
    SPIED.with(|s| *s.borrow_mut() = Some(Vec::new()));
    f();
    SPIED.with(|s| s.borrow_mut().take().unwrap_or_default())
}

/// Inside [`spy_commands`]: notes the command line and gives the error to return instead.
#[cfg(test)]
fn spied<'a>(cmd: &'a str, args: impl Iterator<Item = &'a str>) -> Option<Error> {
    SPIED.with(|s| {
        let mut s = s.borrow_mut();
        let seen = s.as_mut()?;
        seen.push(
            std::iter::once(cmd)
                .chain(args)
                .collect::<Vec<_>>()
                .join(" "),
        );
        Some(Error::not_found(format!("{cmd}: not run in a test")))
    })
}

/// Run a command and return stdout. A non-zero exit becomes an error with stderr.
pub(super) fn run(cmd: &str, args: &[&str]) -> Result<String> {
    run_args(cmd, &command::plain(args))
}

/// [`run`] for arguments that may hold a secret: the error shows a secret one as
/// `<redacted>` and keeps its value out of the program's echoed output too.
pub fn run_args(cmd: &str, args: &[CmdArg]) -> Result<String> {
    #[cfg(test)]
    if let Some(e) = spied(cmd, args.iter().map(CmdArg::value)) {
        return Err(e);
    }
    let out = Command::new(cmd)
        .args(args.iter().map(CmdArg::value))
        .output()
        .map_err(|e| Error::internal(format!("{cmd}: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = if err.trim().is_empty() {
            String::from_utf8_lossy(&out.stdout).to_string()
        } else {
            err.to_string()
        };
        return Err(Error::internal(command::failure_message(cmd, args, &msg)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn run_bytes(cmd: &str, args: &[&str]) -> Result<Vec<u8>> {
    #[cfg(test)]
    if let Some(e) = spied(cmd, args.iter().copied()) {
        return Err(e);
    }
    let out = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| Error::internal(format!("{cmd}: {e}")))?;
    // coreutils timeout: 124 after SIGTERM, 137 after the SIGKILL that follows
    if cmd == "timeout" && matches!(out.status.code(), Some(124 | 137)) {
        return Err(Error::not_found(format!(
            "{} timed out",
            args.get(3).unwrap_or(&cmd)
        )));
    }
    if !out.status.success() {
        return Err(Error::not_found(format!(
            "{cmd}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}

/// Whether this desktop shows tray icons: a StatusNotifier host is registered (KDE's panel,
/// waybar, GNOME's AppIndicator extension). Stock GNOME on Debian 13 and Fedora 45 has none
/// (GNOME/KDE plan §4.7 item 9, task P1.11): the Host's window is then reached from the app
/// launcher. Read at most every 30 s; `true` when it can't be read (busctl missing), as before.
pub fn tray_shown() -> bool {
    static LAST: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((at, shown)) = *last {
        if at.elapsed() < std::time::Duration::from_secs(30) {
            return shown;
        }
    }
    let shown = if have("busctl") {
        run(
            "busctl",
            &[
                "--user",
                "--timeout=2",
                "get-property",
                "org.kde.StatusNotifierWatcher",
                "/StatusNotifierWatcher",
                "org.kde.StatusNotifierWatcher",
                "IsStatusNotifierHostRegistered",
            ],
        )
        // No watcher on the bus: an error (the name has no owner)
        .is_ok_and(|out| out.trim() == "b true")
    } else {
        true
    };
    *last = Some((std::time::Instant::now(), shown));
    shown
}

pub(super) fn have(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

pub(super) fn lua_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Starts the user's apps through the systemd user manager: a transient service, so the app
/// is not a child of the Host (it outlives a Host restart or update), starts with the
/// user's session environment (Omarchy imports it into the manager at login) instead of the
/// Host's AppImage one, and logs to the journal. Without systemd-run it starts the program
/// itself, detached, with the Host's environment cleaned of the AppImage runtime.
pub(super) struct SessionLauncher;

impl Launcher for SessionLauncher {
    fn spawn(&self, spec: &LaunchSpec) -> Result<()> {
        let Some(first) = spec.argv.first() else {
            return Err(Error::bad_request("The command is empty"));
        };
        // Errors name the program only: never an argument or an environment value
        let label = command::program_label(&spec.argv);
        if command::is_env_assignment(first) {
            return Err(Error::bad_request(command::SETTING_FIRST));
        }
        // The program is looked up in the Host's PATH without the AppImage's entries; see
        // `resolve_program` for why systemd-run must not do it
        let env = crate::launch::clean_env(std::env::vars(), &spec.env);
        let path = env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let resolved = crate::launch::resolve_program(first, path)
            .ok_or_else(|| Error::not_found(command::not_found_sentence(&label)))?;
        let program = &resolved;
        if have("systemd-run") {
            let unit = format!(
                "app-pyrovision-{}-{:06x}.service",
                crate::launch::slug(&spec.name),
                rand::random::<u32>() & 0xff_ffff
            );
            run_systemd_run("systemd-run", spec, &unit, &resolved)
        } else {
            use std::os::unix::process::CommandExt;
            use std::process::Stdio;
            let mut cmd = Command::new(program);
            cmd.args(&spec.argv[1..])
                .env_clear()
                .envs(env)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0);
            if let Some(dir) = &spec.working_dir {
                cmd.current_dir(dir);
            }
            let mut child = cmd
                .spawn()
                .map_err(|e| Error::internal(format!("{label} didn't start.")).with_detail(e))?;
            // Reap it when it exits, so it never lingers as a zombie of the Host
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
    }
}

/// Start an app with `systemd_run` (the program to run, so tests can put a fake in its
/// place). Its error names the program; its detail (the log) says why: the exit status and
/// the first line systemd-run printed, with every value of the app's arguments and
/// environment taken out. Both reach the journal (and the sentence the desktop and the TV,
/// `status.launch.message`), so neither carries them: no rule can tell which are secret.
pub fn run_systemd_run(
    systemd_run: &str,
    spec: &LaunchSpec,
    unit: &str,
    program: &str,
) -> Result<()> {
    let label = command::program_label(&spec.argv);
    let out = Command::new(systemd_run)
        .args(systemd_run_args(spec, unit, program))
        .output()
        .map_err(|e| {
            Error::internal(format!("{label} didn't start."))
                .with_detail(format_args!("systemd-run: {e}"))
        })?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let printed = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        stderr.into_owned()
    };
    let values: Vec<&str> = spec
        .argv
        .iter()
        .map(String::as_str)
        .chain(spec.env.values().map(String::as_str))
        .chain(spec.working_dir.as_deref())
        .collect();
    let reason = command::launch_reason(&printed, &values);
    // The sentence names the program; systemd-run's status and words are the detail (the
    // log), with the same values taken out
    Err(
        Error::internal(format!("{label} didn't start.")).with_detail(format_args!(
            "systemd-run {}{}",
            out.status,
            if reason.is_empty() {
                String::new()
            } else {
                format!(": {reason}")
            }
        )),
    )
}

/// `systemd-run` arguments for an app (never shown: see [`run_systemd_run`]).
pub fn systemd_run_args(spec: &LaunchSpec, unit: &str, program: &str) -> Vec<String> {
    let mut args = vec![
        "--user".to_string(),
        "--collect".into(),
        "--quiet".into(),
        format!("--unit={unit}"),
        format!("--description=Pyrovision app: {}", spec.name),
    ];
    if let Some(dir) = &spec.working_dir {
        args.push(format!("--working-directory={dir}"));
    }
    for (k, v) in &spec.env {
        args.push(format!("--setenv={k}={v}"));
    }
    args.push("--".into());
    args.push(program.to_string());
    args.extend(spec.argv.iter().skip(1).cloned());
    args
}

// ---------------------------------------------------------------- Power (Omarchy)

/// Same marker as `engine/packaging/arch/pyrovision-stream` (the engine's session hook),
/// so the script and the app agree on who turned stay-awake on:
/// `${XDG_STATE_HOME:-$HOME/.local/state}/pyrovision/set-stay-awake`.
fn stay_awake_marker() -> PathBuf {
    crate::store::state_dir().join(STAY_AWAKE_MARKER)
}

const STAY_AWAKE_MARKER: &str = "set-stay-awake";

/// Where the script kept the marker before 2026-10-26 (`$HOME/.local/state` whatever
/// `XDG_STATE_HOME` said), when that is another file than `current`: a stream that
/// started before the update may have left it there.
/// The marker under the user manager's `XDG_STATE_HOME` (`systemctl --user
/// show-environment` output), when it is absolute and another file than `known`.
pub fn manager_stay_awake_marker(show_env: &str, known: &[PathBuf]) -> Option<PathBuf> {
    let value = show_env
        .lines()
        .find_map(|l| l.strip_prefix("XDG_STATE_HOME="))?;
    // systemd quotes a value with special characters as $'…'; such a path isn't one ours
    let dir = PathBuf::from(value.trim());
    if !dir.is_absolute() {
        return None;
    }
    let m = dir.join("pyrovision").join(STAY_AWAKE_MARKER);
    (!known.contains(&m)).then_some(m)
}

pub fn legacy_stay_awake_marker(home: Option<&std::ffi::OsStr>, current: &Path) -> Option<PathBuf> {
    let old = PathBuf::from(home.filter(|h| !h.is_empty())?)
        .join(".local/state/pyrovision")
        .join(STAY_AWAKE_MARKER);
    (old != current).then_some(old)
}

pub struct OmarchyPower;

impl Power for OmarchyPower {
    fn wake_displays(&self) -> Result<()> {
        if have("omarchy") && run("omarchy", &["system", "wake"]).is_ok() {
            return Ok(());
        }
        let hypr = Hyprland::default();
        match hypr.syntax() {
            Syntax::Lua => hypr.dispatch(&["hl.dsp.dpms({ action = \"enable\" })"]),
            Syntax::Classic => hypr.dispatch(&["dpms", "on"]),
        }
    }

    fn begin_stream(&self) -> Result<()> {
        if !have("omarchy") {
            return Ok(());
        }
        let status = run("omarchy", &["toggle", "idle", "status"]).unwrap_or_default();
        if !status.contains("\"enabled\":true") {
            let marker = stay_awake_marker();
            if let Some(d) = marker.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&marker, b"")?;
            run("omarchy", &["toggle", "idle", "stay-awake"])?;
        }
        Ok(())
    }

    fn end_stream(&self) -> Result<()> {
        let marker = stay_awake_marker();
        let legacy = legacy_stay_awake_marker(std::env::var_os("HOME").as_deref(), &marker);
        let mut candidates: Vec<PathBuf> = std::iter::once(marker).chain(legacy).collect();
        if !candidates.iter().any(|m| m.exists()) {
            // The engine's session hook runs with the user manager's environment, which may
            // set XDG_STATE_HOME otherwise than the Host's session (read-only)
            if let Ok(env) = run("systemctl", &["--user", "show-environment"]) {
                candidates.extend(manager_stay_awake_marker(&env, &candidates));
            }
        }
        let mut ours = false;
        for m in candidates {
            if m.exists() {
                let _ = std::fs::remove_file(&m);
                ours = true;
            }
        }
        if ours && have("omarchy") {
            run("omarchy", &["toggle", "idle", "allow-idle"])?;
        }
        Ok(())
    }

    /// The marker of a Host that quit or crashed mid-stream (or in a stream's hold) with no
    /// stream now: stay-awake is a file that outlives the Host and the boot
    fn clear_leftover(&self) -> Result<()> {
        self.end_stream()
    }
}

// ---------------------------------------------------------------- Engine service

pub struct SystemdEngine {
    /// The `systemctl` program (tests put a fake in its place).
    systemctl: String,
    /// The engine unit last found, and when (a status poll asks often while the engine is
    /// down; a unit appears or goes only with a package install).
    unit: std::sync::Mutex<Option<(std::time::Instant, Option<String>)>>,
    /// `run_state` for [`RUN_STATE_TTL`], so a poll costs at most one `systemctl` a second.
    run_state: std::sync::Mutex<Option<(std::time::Instant, Option<ServiceRunState>)>>,
    /// GNOME or KDE: Health checks the settings a PC nobody touches needs (P1.14).
    session: Option<super::session_ready::Desk>,
}

impl Default for SystemdEngine {
    fn default() -> Self {
        Self::with_systemctl("systemctl")
    }
}

/// How long `run_state` reuses its answer.
pub const RUN_STATE_TTL: std::time::Duration = std::time::Duration::from_secs(1);
/// How long a found engine unit (or none) is reused.
const UNIT_TTL: std::time::Duration = std::time::Duration::from_secs(60);
const NO_UNIT_TTL: std::time::Duration = std::time::Duration::from_secs(10);

const ENGINE_UNITS: &[&str] = &["pyrovision-engine.service"];

/// The Pyrovision package (engine/packaging/arch/PKGBUILD), and the two it replaced: the first
/// update finds those.
pub const PACKAGES: [&str; 3] = ["pyrovision", "pyrovision-engine", "pyrovision-host"];

/// `pacman -Q` output -> package name to version.
pub fn parse_pacman_q(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.to_string()))
        })
        .collect()
}

/// Health's "package" line. `pacman`: whether pacman lists `pyrovision` (`None`: no pacman);
/// `system`: a package of ours that dpkg or rpm lists ([`SystemdEngine::system_package`]);
/// `other_managers`: dpkg or rpm is there to ask.
pub fn package_check(
    pacman: Option<bool>,
    system: Option<&SystemPackage>,
    other_managers: bool,
) -> HealthCheck {
    const ID: &str = "package";
    const TITLE: &str = "Package";
    if pacman == Some(true) {
        return HealthCheck::new(ID, TITLE, CheckState::Ok, "pyrovision is installed");
    }
    if let Some(p) = system {
        let manager = match p.manager {
            PackageManager::Pacman => "pacman",
            PackageManager::Dpkg => "dpkg",
            PackageManager::Rpm => "rpm",
        };
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Ok,
            format!("{} {} is installed ({manager})", p.name, p.version),
        );
    }
    if pacman.is_some() || other_managers {
        HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "Not running from the pyrovision package.",
        )
    } else {
        HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "No pacman, dpkg or rpm here. Make sure updates can't replace the engine.",
        )
    }
}

/// `systemctl is-enabled` states that start the unit at login.
pub fn unit_state_enabled(state: &str) -> bool {
    matches!(
        state.trim(),
        "enabled" | "enabled-runtime" | "linked" | "linked-runtime" | "alias"
    )
}

/// The executable behind `/proc/<pid>/exe`, and whether it was deleted (replaced by an
/// update while running: the kernel appends " (deleted)").
pub fn exe_link(target: &str) -> (&str, bool) {
    match target.strip_suffix(" (deleted)") {
        Some(t) => (t, true),
        None => (target, false),
    }
}

impl SystemdEngine {
    pub fn with_systemctl(systemctl: &str) -> Self {
        SystemdEngine {
            systemctl: systemctl.to_string(),
            unit: std::sync::Mutex::new(None),
            run_state: std::sync::Mutex::new(None),
            session: None,
        }
    }

    /// Also check, and fix on request, the GNOME or KDE settings of
    /// [`super::session_ready`].
    pub fn with_session(mut self, desk: Option<super::session_ready::Desk>) -> Self {
        self.session = desk;
        self
    }

    fn systemctl(&self, args: &[&str]) -> Result<String> {
        run(&self.systemctl, args)
    }

    /// After the Host changed the unit, the next `run_state` asks systemd again.
    fn forget_run_state(&self) {
        *self.run_state.lock().unwrap() = None;
    }

    /// The running engine's executable and whether an update replaced it on disk. Found
    /// by the unit's main PID and `/proc/<pid>/exe`, never by process name: the kernel
    /// keeps 15 characters of a name ("pyrovision-engi").
    fn running_exe(&self) -> Option<(String, bool)> {
        let u = self.unit()?;
        let pid = self
            .systemctl(&["--user", "show", "-p", "MainPID", "--value", &u])
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|p| *p > 0)?;
        let target = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        let target = target.to_string_lossy();
        let (path, deleted) = exe_link(&target);
        Some((path.to_string(), deleted))
    }

    /// Is the package installed? And did the engine stop because it couldn't move its folder?
    fn package_checks(&self) -> Vec<HealthCheck> {
        let mut checks = state_move_checks(&config_home(), self.run_state().as_ref());
        let pacman = have("pacman").then(|| run("pacman", &["-Q", "pyrovision"]).is_ok());
        let system = match pacman {
            Some(true) => None,
            _ => self.system_package(),
        };
        checks.push(package_check(
            pacman,
            system.as_ref(),
            have("dpkg-query") || have("rpm"),
        ));
        checks
    }

    fn unit(&self) -> Option<String> {
        if let Ok(u) = std::env::var("PYROVISION_ENGINE_UNIT") {
            return Some(u);
        }
        let mut cached = self.unit.lock().unwrap();
        if let Some((at, u)) = &*cached {
            let ttl = if u.is_some() { UNIT_TTL } else { NO_UNIT_TTL };
            if at.elapsed() < ttl {
                return u.clone();
            }
        }
        let found = ENGINE_UNITS
            .iter()
            .find(|u| {
                self.systemctl(&["--user", "show", "-p", "LoadState", "--value", u])
                    .map(|s| s.trim() == "loaded")
                    .unwrap_or(false)
            })
            .map(|u| u.to_string());
        *cached = Some((std::time::Instant::now(), found.clone()));
        found
    }
}

/// The properties `run_state` reads (link v1.9 `engine.state`).
pub const RUN_STATE_PROPERTIES: &str =
    "ActiveState,SubState,NRestarts,ActiveEnterTimestampMonotonic";

/// `systemctl show -p` [`RUN_STATE_PROPERTIES`] output: `Key=value` lines in systemd's
/// order. `None` without a known `ActiveState`. A systemd without `NRestarts` (before 235)
/// counts as no restarts. `now_us` is `CLOCK_MONOTONIC` in microseconds, the clock of
/// `ActiveEnterTimestampMonotonic` (0 or missing: unknown).
pub fn parse_run_state(show: &str, now_us: u64) -> Option<ServiceRunState> {
    let mut props: HashMap<&str, &str> = HashMap::new();
    for line in show.lines() {
        if let Some((k, v)) = line.split_once('=') {
            props.insert(k.trim(), v.trim());
        }
    }
    let active = *props.get("ActiveState")?;
    let phase = match active {
        "active" | "refreshing" => ServicePhase::Active,
        "activating" | "reloading" => ServicePhase::Starting,
        "deactivating" => ServicePhase::Stopping,
        "inactive" | "failed" | "maintenance" => ServicePhase::Stopped,
        _ => return None,
    };
    let sub = props.get("SubState").copied().unwrap_or("");
    let entered: u64 = props
        .get("ActiveEnterTimestampMonotonic")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    Some(ServiceRunState {
        phase,
        restarts: props
            .get("NRestarts")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0),
        active_for_s: (entered > 0 && entered <= now_us).then(|| (now_us - entered) / 1_000_000),
        detail: if sub.is_empty() {
            active.to_string()
        } else {
            format!("{active}/{sub}")
        },
    })
}

/// The run state of the user unit `unit`, read with `systemctl` (the program to run, so
/// tests can put a fake one in its place). Only `show`: it changes nothing.
pub fn unit_run_state(systemctl: &str, unit: &str) -> Option<ServiceRunState> {
    let out = run(
        systemctl,
        &["--user", "show", "-p", RUN_STATE_PROPERTIES, unit],
    )
    .ok()?;
    parse_run_state(&out, crate::link::monotonic_ns() / 1000)
}

/// Why the engine couldn't move its folder (it won't start until that's dealt with), from the
/// note it leaves next to the folder; a good start removes the note.
fn read_note(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let reason = text.trim();
    (!reason.is_empty()).then(|| reason.to_string())
}

/// Why the engine still runs from its old folder: the rename to the new one couldn't be done
/// (patch 0061). It tries again at each start, and the note goes once it moves.
fn read_not_moved(config_home: &Path) -> Option<String> {
    read_note(&config_home.join("vibepollo/pyrovision-not-moved"))
}

/// Why the engine waits instead of starting (exit 75): another engine on its folder, a link to a
/// folder that isn't there, or one it can't read. systemd tries again; the note goes once it starts.
fn read_waiting(config_home: &Path) -> Option<String> {
    read_note(&config_home.join("pyrovision/engine-waiting"))
}

/// A config the engine set aside unused when both its names were there: the one in use, and where
/// the other went, while that file is still there.
fn read_config_set_aside(config_home: &Path) -> Option<(String, String)> {
    let text =
        std::fs::read_to_string(config_home.join("pyrovision/engine/pyrovision-config-set-aside"))
            .ok()?;
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let (used, aside) = (lines.next()?.to_string(), lines.next()?.to_string());
    Path::new(&aside).exists().then_some((used, aside))
}

fn config_set_aside_check(used: &str, aside: &str) -> HealthCheck {
    HealthCheck::new(
        "engine_config_set_aside",
        "Engine settings",
        CheckState::Warn,
        format!("Using {used}. {aside} wasn't read: it was set aside because both config names were there. Copy anything you need from it, then delete it."),
    )
}

/// What the engine's folder move left for Health in `config_home`: waiting to start (only while
/// systemd still tries, see [`waiting_applies`]) or still on the old folder, and a config set aside.
fn state_move_checks(config_home: &Path, run: Option<&ServiceRunState>) -> Vec<HealthCheck> {
    let mut checks = vec![];
    let waiting = read_waiting(config_home).filter(|_| waiting_applies(run));
    if let Some(reason) = waiting {
        checks.push(waiting_check(&reason));
    } else if let Some(reason) = read_not_moved(config_home) {
        checks.push(not_moved_check(&reason));
    }
    if let Some((used, aside)) = read_config_set_aside(config_home) {
        checks.push(config_set_aside_check(&used, &aside));
    }
    checks
}

/// The waiting note counts only while systemd is still trying to start the engine: a service the
/// user stopped leaves the note behind (the engine never got to remove it), and isn't waiting.
/// Unknown (no unit, systemctl failed): shown, as before.
fn waiting_applies(run: Option<&ServiceRunState>) -> bool {
    !matches!(
        run,
        Some(ServiceRunState {
            phase: ServicePhase::Stopped,
            ..
        })
    )
}

fn waiting_check(reason: &str) -> HealthCheck {
    HealthCheck::new(
        "state_move",
        "Settings and pairings",
        CheckState::Fail,
        format!("The Pyrovision service is waiting to start: {reason}"),
    )
    .with_blocks_all()
}

fn not_moved_check(reason: &str) -> HealthCheck {
    HealthCheck::new(
        "state_move",
        "Settings and pairings",
        CheckState::Warn,
        format!(
            "Still using the old folder, ~/.config/vibepollo: it couldn't be moved ({reason}). Streaming works; it tries again at each start."
        ),
    )
}

/// `systemctl show -p LoadState -p ActiveState` output -> whether the unit is stopped:
/// `Some(true)` inactive or failed, or not found at all; `Some(false)` any other known state;
/// `None` without a usable answer.
pub fn unit_stopped(show: &str) -> Option<bool> {
    let prop = |k: &str| {
        show.lines()
            .find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('='))
            .map(str::trim)
    };
    if prop("LoadState") == Some("not-found") {
        return Some(true);
    }
    match prop("ActiveState")? {
        "inactive" | "failed" => Some(true),
        "active" | "activating" | "deactivating" | "reloading" | "refreshing" | "maintenance" => {
            Some(false)
        }
        _ => None,
    }
}

impl EngineService for SystemdEngine {
    fn stopped_now(&self) -> Option<bool> {
        // Every candidate unit, without the cached lookup: a failed query is "unknown"
        let units: Vec<String> = match std::env::var("PYROVISION_ENGINE_UNIT") {
            Ok(u) => vec![u],
            Err(_) => ENGINE_UNITS.iter().map(|u| u.to_string()).collect(),
        };
        for u in units {
            let out = self
                .systemctl(&["--user", "show", "-p", "LoadState", "-p", "ActiveState", &u])
                .ok()?;
            if !unit_stopped(&out)? {
                return Some(false);
            }
        }
        Some(true)
    }

    fn status(&self) -> ServiceStatus {
        match self.unit() {
            Some(name) => {
                let active = self
                    .systemctl(&["--user", "is-active", &name])
                    .map(|s| s.trim() == "active")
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

    fn run_state(&self) -> Option<ServiceRunState> {
        let mut cached = self.run_state.lock().unwrap();
        if let Some((at, st)) = &*cached {
            if at.elapsed() < RUN_STATE_TTL {
                return st.clone();
            }
        }
        let st = self
            .unit()
            .and_then(|u| unit_run_state(&self.systemctl, &u));
        *cached = Some((std::time::Instant::now(), st.clone()));
        st
    }

    fn start(&self) -> Result<()> {
        let u = self
            .unit()
            .ok_or_else(|| Error::not_found("No engine unit"))?;
        let r = self.systemctl(&["--user", "start", &u]).map(|_| ());
        self.forget_run_state();
        r
    }

    fn stop(&self) -> Result<()> {
        let u = self
            .unit()
            .ok_or_else(|| Error::not_found("No engine unit"))?;
        let r = self.systemctl(&["--user", "stop", &u]).map(|_| ());
        self.forget_run_state();
        r
    }

    fn restart(&self) -> Result<()> {
        let u = self
            .unit()
            .ok_or_else(|| Error::not_found("No engine unit"))?;
        // A package update may have changed the unit file (and the binary it starts)
        self.systemctl(&["--user", "daemon-reload"])?;
        let r = self.systemctl(&["--user", "restart", &u]).map(|_| ());
        self.forget_run_state();
        r
    }

    fn restart_without_elevation(&self) -> bool {
        true
    }

    fn enabled(&self) -> Result<bool> {
        let Some(u) = self.unit() else {
            return Ok(false);
        };
        // `is-enabled` exits 1 for a disabled unit; its output is the answer either way
        let out = Command::new(&self.systemctl)
            .args(["--user", "is-enabled", &u])
            .output()
            .map_err(|e| {
                Error::internal("Pyrovision Host couldn't ask systemd. Try again.")
                    .with_detail(format_args!("systemctl: {e}"))
            })?;
        Ok(unit_state_enabled(&String::from_utf8_lossy(&out.stdout)))
    }

    fn set_enabled(&self, on: bool) -> Result<()> {
        let u = self
            .unit()
            .ok_or_else(|| Error::not_found("No engine unit"))?;
        let verb = if on { "enable" } else { "disable" };
        self.systemctl(&["--user", verb, &u]).map(|_| ())
    }

    fn package_versions(&self) -> BTreeMap<String, String> {
        if !have("pacman") {
            return BTreeMap::new();
        }
        // pacman -Q exits 1 when one of them isn't installed, and still lists the others
        Command::new("pacman")
            .arg("-Q")
            .args(PACKAGES)
            .output()
            .map(|o| parse_pacman_q(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }

    fn system_package(&self) -> Option<SystemPackage> {
        // Who reports one of ours installed decides, not which tool exists: dpkg can be on
        // an rpm system and the other way round. Both exit 1 when one of the names isn't
        // installed, and still print the others.
        if have("dpkg-query") {
            let found = Command::new("dpkg-query")
                .args([
                    "-W",
                    "--showformat=${db:Status-Abbrev}\t${Package}\t${Version}\n",
                ])
                .args(PACKAGES)
                .output()
                .map(|o| pkgver::parse_dpkg_query(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            if let Some(p) = pkgver::pick(PackageManager::Dpkg, &PACKAGES, &found) {
                return Some(p);
            }
        }
        if have("rpm") {
            let found = Command::new("rpm")
                .args(["-q", "--qf", &pkgver::rpm_query_format()])
                .args(PACKAGES)
                .output()
                .map(|o| pkgver::parse_rpm_q(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            return pkgver::pick(PackageManager::Rpm, &PACKAGES, &found);
        }
        None
    }

    fn read_log(&self) -> Option<String> {
        let u = self.unit()?;
        run(
            "journalctl",
            &[
                "--user",
                "-u",
                &u,
                "-b",
                "--no-pager",
                "-o",
                "cat",
                "-n",
                "5000",
            ],
        )
        .ok()
        .filter(|s| !s.trim().is_empty())
    }

    fn read_host_log(&self) -> Option<String> {
        // The uwsm autostart unit logs the Host's stderr under the name it ran as: `pyrovision`,
        // or `pyrovision-host` from an entry written before the rename
        run(
            "journalctl",
            &[
                "--user",
                "-b",
                "--no-pager",
                "-o",
                "short-iso",
                "-t",
                "pyrovision",
                "-t",
                "pyrovision-host",
                "-n",
                "5000",
            ],
        )
        .ok()
        .filter(|s| !s.trim().is_empty())
    }

    fn platform_checks(&self) -> Vec<HealthCheck> {
        let mut checks = self.package_checks();
        if let Some((exe, true)) = self.running_exe() {
            checks.push(
                HealthCheck::new(
                    "engine_binary",
                    "Engine up to date",
                    CheckState::Warn,
                    format!(
                        "The engine still runs the {exe} that an update replaced. Restart it \
                         to run the new version (this ends a running stream)."
                    ),
                )
                .with_fix("Restart the engine", None),
            );
        }
        if let Some(desk) = self.session {
            checks.extend(super::session_ready::checks(desk));
        }
        checks
    }

    fn fix(&self, check_id: &str) -> Result<()> {
        match check_id {
            "engine_binary" => self.restart(),
            _ => match self.session {
                Some(desk) if super::session_ready::fix_here(desk, check_id)? => Ok(()),
                _ => Err(Error::not_found(format!("No fix for {check_id}"))),
            },
        }
    }

    // Whatever desktop runs now: the kept values' keys tell which desktop they are for
    fn session_kept(&self) -> Vec<(&'static str, &'static str)> {
        super::session_ready::kept(&super::session_ready::undo_file())
    }

    fn put_back_session(&self) -> Result<Vec<(&'static str, Result<()>)>> {
        super::session_ready::undo_all_here()
    }

    fn control_file(&self) -> Option<PathBuf> {
        let over = std::env::var_os(crate::engine::CONTROL_ENV);
        Some(control_file_in(over, &config_home()))
    }
}

/// The engine's control file: `over`, else next to its config file (the packaged unit passes it
/// none): in its folder, or in the old one while the engine still runs from there (patch 0061),
/// whichever the engine wrote last.
fn control_file_in(over: Option<std::ffi::OsString>, config_home: &Path) -> PathBuf {
    if let Some(p) = over.filter(|p| !p.to_string_lossy().trim().is_empty()) {
        return p.into();
    }
    let new = config_home
        .join("pyrovision")
        .join("engine")
        .join(crate::engine::CONTROL_FILE);
    let old = config_home
        .join("vibepollo")
        .join(crate::engine::CONTROL_FILE);
    let written = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    match (written(&new), written(&old)) {
        (Some(n), Some(o)) if o > n => old,
        (None, Some(_)) => old,
        _ => new,
    }
}

// ---------------------------------------------------------------- Firewall (ufw)

pub struct Ufw;

/// The LAN subnet to allow, from the first private address of a physical interface.
pub fn lan_subnet() -> Subnet {
    run("ip", &["-j", "-4", "addr", "show", "scope", "global"])
        .ok()
        .and_then(|j| parse_ip_addr_json(&j).into_iter().next())
        .unwrap_or_else(|| Subnet::parse("192.168.1.0/24").unwrap())
}

fn parse_ports(s: &str) -> Vec<(u16, u16)> {
    if s == "any" {
        return vec![(0, u16::MAX)];
    }
    s.split(',')
        .filter_map(|p| match p.split_once(':') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => p.parse().ok().map(|v| (v, v)),
        })
        .collect()
}

/// Ports a firewall lets in from the LAN: `proto` `tcp`, `udp` or `any`.
struct Allow {
    proto: String,
    ports: Vec<(u16, u16)>,
}

/// Which of `rules` no allow covers: every port of a rule must be in one.
fn uncovered(rules: &[PortRule], allows: &[Allow]) -> Vec<PortRule> {
    rules
        .iter()
        .filter(|r| {
            let proto = match r.proto {
                Proto::Tcp => "tcp",
                Proto::Udp => "udp",
            };
            !(r.from..=r.to).all(|p| {
                allows.iter().any(|a| {
                    (a.proto == proto || a.proto == "any")
                        && a.ports.iter().any(|(lo, hi)| (*lo..=*hi).contains(&p))
                })
            })
        })
        .copied()
        .collect()
}

/// Which of `rules` the ufw `user.rules` tuples leave closed to `lan`.
pub fn ufw_missing(user_rules: &str, rules: &[PortRule], lan: &Subnet) -> Vec<PortRule> {
    let allows: Vec<Allow> = user_rules
        .lines()
        .filter_map(|l| l.strip_prefix("### tuple ###"))
        .filter_map(|t| {
            let f: Vec<&str> = t.split_whitespace().collect();
            // allow <proto> <dport> <dst> <sport> <src> <direction> [comment]
            if f.len() < 7 || !(f[0] == "allow" || f[0] == "limit") || f[6] != "in" {
                return None;
            }
            let src = Subnet::parse(f[5])?;
            if !src.covers(lan) {
                return None;
            }
            Some(Allow {
                proto: f[1].to_string(),
                ports: parse_ports(f[2]),
            })
        })
        .collect();
    uncovered(rules, &allows)
}

/// `ufw allow` commands for the missing rules, one per protocol.
pub fn ufw_fix_commands(missing: &[PortRule], lan: &Subnet) -> Vec<String> {
    let mut out = vec![];
    for (proto, name) in [(Proto::Tcp, "tcp"), (Proto::Udp, "udp")] {
        let ports: Vec<String> = missing
            .iter()
            .filter(|r| r.proto == proto)
            .map(|r| {
                if r.from == r.to {
                    r.from.to_string()
                } else {
                    format!("{}:{}", r.from, r.to)
                }
            })
            .collect();
        if !ports.is_empty() {
            out.push(format!(
                "ufw allow from {lan} to any port {} proto {name}",
                ports.join(",")
            ));
        }
    }
    out
}

/// ufw's verdict from its rules file, `None` when it can't be read (Debian and Ubuntu: only root
/// may): unknown, so a warning that keeps the fix, as [`firewalld_unread_report`].
fn ufw_report(text: Option<&str>, rules: &[PortRule], lan: &Subnet) -> FirewallReport {
    let (missing, detail) = match text {
        Some(text) => {
            let m = ufw_missing(text, rules, lan);
            let d = if m.is_empty() {
                format!("Stream and link ports are open to {lan}")
            } else {
                format!("{} port rule(s) missing for {lan}", m.len())
            };
            (m, d)
        }
        None => (
            rules.to_vec(),
            "Can't read the ufw rules without root.".to_string(),
        ),
    };
    let cmds = ufw_fix_commands(&missing, lan);
    FirewallReport {
        ok: text.is_none() || missing.is_empty(),
        detail,
        fix_command: (!cmds.is_empty()).then(|| format!("pkexec sh -c '{}'", cmds.join(" && "))),
        missing,
        warning: text.is_none(),
        blocks_all: false,
    }
}

impl Firewall for Ufw {
    fn check(&self, rules: &[PortRule], _engine_port: Option<u16>) -> FirewallReport {
        if !have("ufw") {
            return FirewallReport {
                ok: true,
                detail: "ufw isn't installed and firewalld isn't running. Check any other \
                         firewall by hand."
                    .into(),
                missing: vec![],
                fix_command: None,
                warning: false,
                blocks_all: false,
            };
        }
        let conf = std::fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
        if conf.lines().any(|l| l.trim() == "ENABLED=no") {
            return FirewallReport {
                ok: true,
                detail: "ufw is off, so nothing blocks the stream ports.".into(),
                missing: vec![],
                fix_command: None,
                warning: false,
                blocks_all: false,
            };
        }
        let lan = lan_subnet();
        let text = std::fs::read_to_string("/etc/ufw/user.rules").ok();
        ufw_report(text.as_deref(), rules, &lan)
    }

    fn fix(&self, report: &FirewallReport) -> Result<()> {
        let lan = lan_subnet();
        let cmds = ufw_fix_commands(&report.missing, &lan);
        if cmds.is_empty() {
            return Ok(());
        }
        run("pkexec", &["sh", "-c", &cmds.join(" && ")]).map(|_| ())
    }
}

// ---------------------------------------------------------------- Firewall (firewalld)

/// firewalld (Fedora, and Debian when installed). Read with `firewall-cmd`; its output formats
/// are from firewalld's `src/firewall-cmd.in` and `src/firewall/command.py`
/// (`print_zone_policy_info`), rich rules from firewalld.richlanguage(5)
/// (<https://firewalld.org/documentation/man-pages/firewalld.richlanguage.html>).
pub struct Firewalld;

/// One zone of `firewall-cmd --get-active-zones`: `name [(default)]`, then indented
/// `interfaces:` and `sources:` lines (each left out when empty).
#[derive(Debug, Default, PartialEq)]
pub struct ActiveZone {
    pub name: String,
    pub interfaces: Vec<String>,
    pub sources: Vec<String>,
}

pub fn parse_firewalld_active_zones(out: &str) -> Vec<ActiveZone> {
    let mut zones: Vec<ActiveZone> = vec![];
    for line in out.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            if let Some(name) = line.split_whitespace().next() {
                zones.push(ActiveZone {
                    name: name.to_string(),
                    ..Default::default()
                });
            }
            continue;
        }
        let Some(z) = zones.last_mut() else { continue };
        if let Some((key, value)) = line.trim().split_once(':') {
            let items = value.split_whitespace().map(str::to_string);
            match key {
                "interfaces" => z.interfaces.extend(items),
                "sources" => z.sources.extend(items),
                _ => {}
            }
        }
    }
    zones
}

/// The zone firewalld puts LAN traffic in: one bound to a source that covers the whole LAN
/// first, then the one bound to the LAN's interface, else the default zone (firewalld's own
/// order: sources before interfaces). `None` when nothing says (the default zone applies).
pub fn firewalld_lan_zone(
    active: &[ActiveZone],
    default_zone: Option<&str>,
    iface: Option<&str>,
    lan: &Subnet,
) -> Option<String> {
    active
        .iter()
        .find(|z| {
            z.sources
                .iter()
                .any(|s| Subnet::parse(s).is_some_and(|s| s.covers(lan)))
        })
        .or_else(|| iface.and_then(|i| active.iter().find(|z| z.interfaces.iter().any(|n| n == i))))
        .map(|z| z.name.clone())
        .or_else(|| default_zone.map(str::to_string))
}

/// What a zone (`firewall-cmd --zone=Z --list-all`) or a service (`--info-service=S`, the
/// same `  key: value` lines) lets in.
#[derive(Debug, Default, PartialEq)]
pub struct FirewalldRules {
    /// `ACCEPT` lets everything in.
    pub target: String,
    pub services: Vec<String>,
    /// `port[-port]/proto`.
    pub ports: Vec<String>,
    /// Whole protocols (`tcp` opens every TCP port).
    pub protocols: Vec<String>,
    /// One rule per line, as firewalld prints them (values in double quotes).
    pub rich_rules: Vec<String>,
}

pub fn parse_firewalld_rules(out: &str) -> FirewalldRules {
    let mut r = FirewalldRules::default();
    let mut key = String::new();
    for line in out.lines() {
        // `forward-ports:` and `rich rules:` put each entry on its own line after a tab
        if let Some(entry) = line.strip_prefix('\t') {
            if key == "rich rules" && !entry.trim().is_empty() {
                r.rich_rules.push(entry.trim().to_string());
            }
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            key.clear();
            continue;
        }
        let Some((k, value)) = line.trim().split_once(':') else {
            continue;
        };
        key = k.to_string();
        let items = value.split_whitespace().map(str::to_string);
        match k {
            "target" => r.target = value.trim().to_string(),
            "services" => r.services.extend(items),
            "ports" => r.ports.extend(items),
            "protocols" => r.protocols.extend(items),
            _ => {}
        }
    }
    r
}

/// `47998-48000/udp` -> (`udp`, 47998, 48000).
fn firewalld_port(spec: &str) -> Option<Allow> {
    let (ports, proto) = spec.split_once('/')?;
    let range = match ports.split_once('-') {
        Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
        None => {
            let p = ports.parse().ok()?;
            (p, p)
        }
    };
    Some(Allow {
        proto: proto.to_string(),
        ports: vec![range],
    })
}

/// The allow a rich rule gives `lan`, if any: an `accept` of a `port` or a whole `protocol`
/// with no source or a source address that covers `lan`, for IPv4. Anything it can't be sure
/// of (`source NOT`, a MAC or ipset source, a destination, a service) gives none.
fn firewalld_rich_allow(rule: &str, lan: &Subnet) -> Option<Allow> {
    let words: Vec<&str> = rule.split_whitespace().collect();
    let attr = |name: &str| {
        words.iter().find_map(|w| {
            w.strip_prefix(name)
                .and_then(|v| v.strip_prefix('='))
                .map(|v| v.trim_matches('"'))
        })
    };
    if words.first() != Some(&"rule")
        || !words.contains(&"accept")
        || words
            .iter()
            .any(|w| matches!(*w, "reject" | "drop" | "mark"))
    {
        return None;
    }
    if words
        .iter()
        .any(|w| matches!(*w, "NOT" | "not" | "destination" | "service"))
    {
        return None;
    }
    if attr("family").is_some_and(|f| f != "ipv4") {
        return None;
    }
    if words.contains(&"source") {
        let src = Subnet::parse(attr("address")?)?;
        if !src.covers(lan) {
            return None;
        }
    }
    let element = words
        .iter()
        .position(|w| *w == "port" || *w == "protocol")?;
    if words[element] == "protocol" {
        return Some(Allow {
            proto: attr("value")?.to_string(),
            ports: vec![(0, u16::MAX)],
        });
    }
    firewalld_port(&format!("{}/{}", attr("port")?, attr("protocol")?))
}

/// Which of `rules` the zone leaves closed to `lan`. `services`: each of the zone's services
/// as `--info-service` printed it (one it couldn't read opens nothing).
pub fn firewalld_missing(
    zone: &FirewalldRules,
    services: &BTreeMap<String, FirewalldRules>,
    rules: &[PortRule],
    lan: &Subnet,
) -> Vec<PortRule> {
    if zone.target == "ACCEPT" {
        return vec![];
    }
    let opened = std::iter::once(zone).chain(zone.services.iter().filter_map(|s| services.get(s)));
    let mut allows = vec![];
    for r in opened {
        allows.extend(r.ports.iter().filter_map(|p| firewalld_port(p)));
        allows.extend(r.protocols.iter().map(|p| Allow {
            proto: p.clone(),
            ports: vec![(0, u16::MAX)],
        }));
    }
    allows.extend(
        zone.rich_rules
            .iter()
            .filter_map(|r| firewalld_rich_allow(r, lan)),
    );
    uncovered(rules, &allows)
}

/// A zone name safe to put in the shell command (firewalld's own names are letters, digits,
/// `_` and `-`).
fn firewalld_zone_ok(zone: &str) -> bool {
    !zone.is_empty()
        && zone
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The fix: one rich rule per missing rule, from `lan` only (as ufw's), added to the running
/// firewall and to the saved one (no `--reload`: that would drop others' runtime-only rules).
/// `zone`: `None` adds to the default zone. Empty when there is nothing to add or the zone's
/// name isn't safe in a command.
pub fn firewalld_fix_commands(
    zone: Option<&str>,
    missing: &[PortRule],
    lan: &Subnet,
) -> Vec<String> {
    if missing.is_empty() || zone.is_some_and(|z| !firewalld_zone_ok(z)) {
        return vec![];
    }
    let rules: Vec<String> = missing
        .iter()
        .map(|r| {
            let proto = match r.proto {
                Proto::Tcp => "tcp",
                Proto::Udp => "udp",
            };
            let port = if r.from == r.to {
                r.from.to_string()
            } else {
                format!("{}-{}", r.from, r.to)
            };
            format!(
                "--add-rich-rule=\"rule family=ipv4 source address={lan} port port={port} \
                 protocol={proto} accept\""
            )
        })
        .collect();
    let zone = zone.map(|z| format!(" --zone={z}")).unwrap_or_default();
    let rules = rules.join(" ");
    vec![
        format!("firewall-cmd{zone} {rules}"),
        format!("firewall-cmd --permanent{zone} {rules}"),
    ]
}

/// The LAN subnet and its interface, as [`lan_subnet`] picks it.
fn lan_iface_subnet() -> (Option<String>, Subnet) {
    match run("ip", &["-j", "-4", "addr", "show", "scope", "global"])
        .ok()
        .and_then(|j| crate::net::parse_ip_addr_ifaces(&j).into_iter().next())
    {
        Some((iface, lan)) => (Some(iface), lan),
        None => (None, lan_subnet()),
    }
}

/// `pkcheck --process` for this process: `pid,start-time,uid` (pkcheck(1): never the bare
/// pid), from `/proc/self/stat` (start time: field 22) and `/proc/self/status` (`Uid:`).
pub fn polkit_process(stat: &str, status: &str) -> Option<String> {
    let pid: u32 = stat.split_whitespace().next()?.parse().ok()?;
    // The name in parentheses may hold spaces; the fields after it start at field 3
    let (_, rest) = stat.rsplit_once(')')?;
    let start: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
    let uid: u32 = status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(format!("{pid},{start},{uid}"))
}

/// Whether this user may read firewalld's zone settings with no password. firewalld asks
/// polkit for `org.fedoraproject.FirewallD1.config.info` and lets polkit ask for a password
/// (`CheckAuthorization` flag 1, firewalld `server/decorators.py`); its "server" policy wants
/// one (`auth_admin_keep`), the "desktop" policy doesn't (firewalld `config/*.policy.in`).
/// Health must never pop up a password dialog, so it asks `pkcheck` first, which without
/// `--allow-user-interaction` never prompts (exit 0: allowed; pkcheck(1)).
fn firewalld_may_read() -> bool {
    let (Ok(stat), Ok(status)) = (
        std::fs::read_to_string("/proc/self/stat"),
        std::fs::read_to_string("/proc/self/status"),
    ) else {
        return false;
    };
    let Some(process) = polkit_process(&stat, &status) else {
        return false;
    };
    have("pkcheck")
        && run(
            "pkcheck",
            &[
                "--action-id",
                "org.fedoraproject.FirewallD1.config.info",
                "--process",
                &process,
            ],
        )
        .is_ok()
}

impl Firewalld {
    /// The zone LAN traffic lands in, read now (polkit lets anyone read the zone names).
    fn lan_zone(iface: Option<&str>, lan: &Subnet) -> Option<String> {
        let active = run("firewall-cmd", &["--get-active-zones"])
            .map(|o| parse_firewalld_active_zones(&o))
            .unwrap_or_default();
        let default = run("firewall-cmd", &["--get-default-zone"])
            .ok()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        firewalld_lan_zone(&active, default.as_deref(), iface, lan)
    }
}

/// polkit hides firewalld's rules without a password (its "server" policy): unknown, so a
/// warning that keeps the fix, not a failure that stays on after the fix worked. `missing`
/// stays every rule: the fix adds each (firewalld only warns about one it already has).
fn firewalld_unread_report(rules: &[PortRule], cmds: Vec<String>) -> FirewallReport {
    FirewallReport {
        ok: true,
        detail: "Can't read the firewalld rules without a password. If devices can't connect, \
                 select “Open the ports to the LAN”."
            .to_string(),
        fix_command: (!cmds.is_empty()).then(|| format!("pkexec sh -c '{}'", cmds.join(" && "))),
        missing: rules.to_vec(),
        warning: true,
        blocks_all: false,
    }
}

impl Firewall for Firewalld {
    fn check(&self, rules: &[PortRule], _engine_port: Option<u16>) -> FirewallReport {
        let (iface, lan) = lan_iface_subnet();
        let zone = Firewalld::lan_zone(iface.as_deref(), &lan);
        let zone_arg = zone.as_ref().map(|z| format!("--zone={z}"));
        let mut args = vec!["--list-all"];
        args.extend(zone_arg.as_deref());
        let named = zone
            .as_deref()
            .map(|z| format!("firewalld zone {z}"))
            .unwrap_or_else(|| "firewalld's default zone".to_string());
        let read = if firewalld_may_read() {
            run("firewall-cmd", &args)
        } else {
            Err(Error::internal("no polkit grant"))
        };
        let (missing, detail) = match read {
            Ok(out) => {
                let z = parse_firewalld_rules(&out);
                let services = z
                    .services
                    .iter()
                    .filter_map(|s| {
                        let info = run("firewall-cmd", &[&format!("--info-service={s}")]).ok()?;
                        Some((s.clone(), parse_firewalld_rules(&info)))
                    })
                    .collect();
                let m = firewalld_missing(&z, &services, rules, &lan);
                let d = if m.is_empty() {
                    format!("Stream and link ports are open to {lan} ({named})")
                } else {
                    // The fix command shows the zone
                    format!("{} port rule(s) missing for {lan}", m.len())
                };
                (m, d)
            }
            Err(_) => {
                let cmds = firewalld_fix_commands(zone.as_deref(), rules, &lan);
                return firewalld_unread_report(rules, cmds);
            }
        };
        let cmds = firewalld_fix_commands(zone.as_deref(), &missing, &lan);
        FirewallReport {
            ok: missing.is_empty(),
            detail,
            fix_command: (!cmds.is_empty())
                .then(|| format!("pkexec sh -c '{}'", cmds.join(" && "))),
            missing,
            warning: false,
            blocks_all: false,
        }
    }

    fn fix(&self, report: &FirewallReport) -> Result<()> {
        let (iface, lan) = lan_iface_subnet();
        let zone = Firewalld::lan_zone(iface.as_deref(), &lan);
        let cmds = firewalld_fix_commands(zone.as_deref(), &report.missing, &lan);
        if cmds.is_empty() {
            return Ok(());
        }
        run("pkexec", &["sh", "-c", &cmds.join(" && ")]).map(|_| ())
    }
}

/// Whichever firewall runs: firewalld when its service is active, else ufw (which says when
/// it isn't installed).
pub struct LinuxFirewall;

fn firewalld_running() -> bool {
    have("firewall-cmd") && run("systemctl", &["is-active", "--quiet", "firewalld.service"]).is_ok()
}

impl Firewall for LinuxFirewall {
    fn check(&self, rules: &[PortRule], engine_port: Option<u16>) -> FirewallReport {
        if firewalld_running() {
            Firewalld.check(rules, engine_port)
        } else {
            Ufw.check(rules, engine_port)
        }
    }

    fn fix(&self, report: &FirewallReport) -> Result<()> {
        if firewalld_running() {
            Firewalld.fix(report)
        } else {
            Ufw.fix(report)
        }
    }

    /// A report from one firewall isn't fixed with the other.
    fn inputs(&self) -> String {
        if firewalld_running() {
            "firewalld"
        } else {
            "ufw"
        }
        .to_string()
    }
}

// ---------------------------------------------------------------- Autostart

pub struct XdgAutostart;

/// `$XDG_CONFIG_HOME` (absolute only), else `~/.config`: [`crate::store::config_home`].
fn config_home() -> PathBuf {
    crate::store::config_home()
}

fn autostart_file() -> PathBuf {
    config_home()
        .join("autostart")
        .join("pyrovision-host.desktop")
}

impl Autostart for XdgAutostart {
    fn enabled(&self) -> Result<bool> {
        match std::fs::read_to_string(autostart_file()) {
            Ok(s) => Ok(!s.lines().any(|l| l.trim() == "Hidden=true")),
            Err(_) => Ok(false),
        }
    }

    fn set_enabled(&self, on: bool) -> Result<()> {
        let path = autostart_file();
        if !on {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        // An AppImage runs from a temporary mount; $APPIMAGE is the real file. The packaged
        // Host's path without the " (deleted)" an update leaves on the running copy.
        let exe = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .or_else(|| installed_exe().map(PathBuf::from))
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| Error::internal("Can't find the app's executable"))?;
        let body = format!(
            "[Desktop Entry]\nType=Application\nName=Pyrovision\nComment=Your PC's screen on your TV\nExec=\"{}\" --minimized\nIcon=pyrovision\nX-GNOME-Autostart-enabled=true\nTerminal=false\n",
            exe.display()
        );
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&path, body)?;
        Ok(())
    }

    fn repair(&self) -> Result<bool> {
        // Only the installed Host takes the entry over (not a dev build or an AppImage)
        let Some(exe) = installed_exe() else {
            return Ok(false);
        };
        let Ok(text) = std::fs::read_to_string(autostart_file()) else {
            return Ok(false);
        };
        if text.lines().any(|l| l.trim() == "Hidden=true") {
            return Ok(false);
        }
        match autostart_program(&text) {
            Some(p) if p == exe => Ok(false),
            _ => {
                self.set_enabled(true)?;
                Ok(true)
            }
        }
    }
}

/// This Host's executable when it is the packaged one (/usr/bin/pyrovision), with
/// the " (deleted)" the kernel shows after an update replaced it.
pub fn installed_exe() -> Option<String> {
    if std::env::var_os("APPIMAGE").is_some() {
        return None;
    }
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    let exe = exe.to_string_lossy();
    let (path, _) = exe_link(&exe);
    path.starts_with("/usr/").then(|| path.to_string())
}

/// The packaged Host's path when an update replaced its executable while it runs
/// (`/proc/self/exe` reads "<path> (deleted)") and a new file is at that path. `None`
/// otherwise: not replaced, not the packaged Host, or the package removed.
pub fn replaced_exe() -> Option<String> {
    if std::env::var_os("APPIMAGE").is_some() {
        return None;
    }
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    replaced_exe_from(&exe.to_string_lossy(), |p| Path::new(p).is_file())
}

/// [`replaced_exe`] from a `/proc/self/exe` target; `exists` says whether a file is at a path.
pub fn replaced_exe_from(target: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let (path, deleted) = exe_link(target);
    (deleted && path.starts_with("/usr/") && exists(path)).then(|| path.to_string())
}

/// The program an autostart entry's `Exec=` starts (quoted or not).
pub fn autostart_program(entry: &str) -> Option<String> {
    let exec = entry
        .lines()
        .find_map(|l| l.trim().strip_prefix("Exec="))?
        .trim();
    if let Some(rest) = exec.strip_prefix('"') {
        return rest.split_once('"').map(|(p, _)| p.to_string());
    }
    exec.split_whitespace().next().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_file_is_next_to_the_engines_config_or_the_override() {
        let home = Path::new("/home/jo/.config");
        let default = "/home/jo/.config/pyrovision/engine/pyrovision-control.json";
        assert_eq!(control_file_in(None, home), Path::new(default));
        assert_eq!(control_file_in(Some(" ".into()), home), Path::new(default));
        assert_eq!(
            control_file_in(Some("/dev/key.json".into()), home),
            Path::new("/dev/key.json")
        );
    }

    #[test]
    fn ufw_rules() {
        let rules_txt = "\
### tuple ### allow udp 53317 0.0.0.0/0 any 0.0.0.0/0 in
### tuple ### allow any 53 0.0.0.0/0 any 0.0.0.0/0 in_waydroid0
### tuple ### allow tcp 47984,47989,48010 0.0.0.0/0 any 192.168.7.0/24 in
### tuple ### allow udp 47998:48000,48010 0.0.0.0/0 any 192.168.7.0/24 in
";
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let req = required_ports(47970);
        let missing = ufw_missing(rules_txt, &req, &lan);
        assert_eq!(missing, vec![PortRule::tcp(47970)]);
        assert_eq!(
            ufw_fix_commands(&missing, &lan),
            vec!["ufw allow from 192.168.7.0/24 to any port 47970 proto tcp"]
        );
        // A rule for another subnet doesn't count.
        let other = Subnet::parse("10.0.0.0/24").unwrap();
        assert_eq!(ufw_missing(rules_txt, &req, &other).len(), req.len());
        // Partial range coverage is a miss.
        let partial = "### tuple ### allow udp 47998 0.0.0.0/0 any 0.0.0.0/0 in\n";
        assert!(ufw_missing(partial, &[PortRule::udp(47998, 48000)], &lan).len() == 1);
        let cmds = ufw_fix_commands(&req, &lan);
        assert_eq!(
            cmds[1],
            "ufw allow from 192.168.7.0/24 to any port 47998:48000 proto udp"
        );
    }

    #[test]
    fn firewalld_zone_for_the_lan() {
        let out = "\
FedoraWorkstation (default)
  interfaces: enp1s0
trusted
  sources: 10.0.0.0/8
";
        let z = parse_firewalld_active_zones(out);
        assert_eq!(
            z,
            vec![
                ActiveZone {
                    name: "FedoraWorkstation".into(),
                    interfaces: vec!["enp1s0".into()],
                    sources: vec![],
                },
                ActiveZone {
                    name: "trusted".into(),
                    interfaces: vec![],
                    sources: vec!["10.0.0.0/8".into()],
                },
            ]
        );
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let zone = |iface, lan: &Subnet| firewalld_lan_zone(&z, Some("public"), iface, lan);
        assert_eq!(
            zone(Some("enp1s0"), &lan).as_deref(),
            Some("FedoraWorkstation")
        );
        // A source zone that covers the LAN comes first
        let ten = Subnet::parse("10.0.2.0/24").unwrap();
        assert_eq!(zone(Some("enp1s0"), &ten).as_deref(), Some("trusted"));
        // An interface in no zone: the default
        assert_eq!(zone(Some("wlan0"), &lan).as_deref(), Some("public"));
        assert_eq!(firewalld_lan_zone(&[], None, None, &lan), None);
    }

    #[test]
    fn firewalld_rules() {
        let list_all = "\
public (default, active)
  target: default
  ingress-priority: 0
  egress-priority: 0
  icmp-block-inversion: no
  interfaces: enp1s0
  sources: 
  services: dhcpv6-client ssh sunshine
  ports: 47984/tcp 48010/tcp
  protocols: 
  forward: yes
  masquerade: no
  forward-ports: 
\tport=48010:proto=tcp:toport=48011:toaddr=
  source-ports: 
  icmp-blocks: 
  rich rules: 
\trule family=\"ipv4\" source address=\"192.168.0.0/16\" port port=\"47998-48000\" protocol=\"udp\" accept
\trule family=\"ipv4\" source address=\"10.9.0.0/16\" port port=\"47970\" protocol=\"tcp\" accept
\trule family=\"ipv4\" source NOT address=\"10.9.0.0/16\" port port=\"47970\" protocol=\"tcp\" accept
\trule family=\"ipv4\" source address=\"192.168.7.0/24\" port port=\"47970\" protocol=\"tcp\" reject
";
        let z = parse_firewalld_rules(list_all);
        assert_eq!(z.target, "default");
        assert_eq!(z.services, ["dhcpv6-client", "ssh", "sunshine"]);
        assert_eq!(z.ports, ["47984/tcp", "48010/tcp"]);
        assert!(z.protocols.is_empty());
        assert_eq!(z.rich_rules.len(), 4);
        let info = "\
sunshine
  ports: 47989/tcp
  protocols: 
  source-ports: 
  helpers: 
  destination: 
  includes: 
";
        let services = BTreeMap::from([("sunshine".to_string(), parse_firewalld_rules(info))]);
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let req = required_ports(47970);
        // Ports, a service's ports and a rich rule for a wider subnet count; the rules for
        // another subnet, `source NOT` and `reject` don't
        assert_eq!(
            firewalld_missing(&z, &services, &req, &lan),
            vec![PortRule::tcp(47970)]
        );
        // A service it couldn't read opens nothing
        assert_eq!(
            firewalld_missing(&z, &BTreeMap::new(), &req, &lan),
            vec![PortRule::tcp(47989), PortRule::tcp(47970)]
        );
        // Another LAN: the subnet rich rule is no help
        let other = Subnet::parse("172.16.5.0/24").unwrap();
        assert_eq!(
            firewalld_missing(&z, &services, &req, &other),
            vec![PortRule::tcp(47970), PortRule::udp(47998, 48000)]
        );
        // Fedora Workstation's zone opens 1025-65535; a trusted zone everything
        let ws =
            parse_firewalld_rules("FedoraWorkstation\n  ports: 1025-65535/udp 1025-65535/tcp\n");
        assert!(firewalld_missing(&ws, &BTreeMap::new(), &req, &lan).is_empty());
        let trusted = parse_firewalld_rules("trusted\n  target: ACCEPT\n");
        assert!(firewalld_missing(&trusted, &BTreeMap::new(), &req, &lan).is_empty());
        let tcp = parse_firewalld_rules("x\n  protocols: tcp\n");
        assert_eq!(
            firewalld_missing(&tcp, &BTreeMap::new(), &req, &lan),
            vec![PortRule::udp(47998, 48000)]
        );
        // Partial range coverage is a miss; IPv6-only and destination rules don't count
        let part = parse_firewalld_rules(
            "x\n  ports: 47998-47999/udp\n  rich rules: \n\trule family=\"ipv6\" port port=\"48000\" protocol=\"udp\" accept\n\trule destination address=\"192.168.7.5\" port port=\"48000\" protocol=\"udp\" accept\n",
        );
        assert_eq!(
            firewalld_missing(
                &part,
                &BTreeMap::new(),
                &[PortRule::udp(47998, 48000)],
                &lan
            ),
            vec![PortRule::udp(47998, 48000)]
        );
        // A rich rule with no source and no family opens it to everyone, so to the LAN too
        let open = parse_firewalld_rules(
            "x\n  rich rules: \n\trule port port=\"47998-48000\" protocol=\"udp\" accept limit value=\"10/s\"\n",
        );
        assert!(firewalld_missing(
            &open,
            &BTreeMap::new(),
            &[PortRule::udp(47998, 48000)],
            &lan
        )
        .is_empty());
    }

    #[test]
    fn firewalld_fix() {
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let missing = [PortRule::tcp(47970), PortRule::udp(47998, 48000)];
        let rules = "--add-rich-rule=\"rule family=ipv4 source address=192.168.7.0/24 port port=47970 protocol=tcp accept\" \
             --add-rich-rule=\"rule family=ipv4 source address=192.168.7.0/24 port port=47998-48000 protocol=udp accept\"";
        assert_eq!(
            firewalld_fix_commands(Some("public"), &missing, &lan),
            vec![
                format!("firewall-cmd --zone=public {rules}"),
                format!("firewall-cmd --permanent --zone=public {rules}"),
            ]
        );
        assert_eq!(
            firewalld_fix_commands(None, &missing[..1], &lan)[1],
            "firewall-cmd --permanent --add-rich-rule=\"rule family=ipv4 source address=192.168.7.0/24 port port=47970 protocol=tcp accept\""
        );
        assert!(firewalld_fix_commands(Some("public"), &[], &lan).is_empty());
        // A zone name that isn't plain can't go into the shell command
        assert!(firewalld_fix_commands(Some("a';rm"), &missing, &lan).is_empty());
        assert!(firewalld_fix_commands(Some(""), &missing, &lan).is_empty());
    }

    #[test]
    fn ufw_unread_rules_warn_and_keep_the_fix() {
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let rules = required_ports(47970);
        let r = ufw_report(None, &rules, &lan);
        assert!(r.ok && r.warning && !r.blocks_all, "{r:?}");
        assert_eq!(r.missing, rules, "the fix adds every rule");
        assert_eq!(r.detail, "Can't read the ufw rules without root.");
        let cmd = r.fix_command.unwrap();
        assert!(cmd.starts_with("pkexec sh -c 'ufw allow from "), "{cmd}");
        // Read, and nothing is open
        let r = ufw_report(Some(""), &rules, &lan);
        assert!(!r.ok && !r.warning && r.missing == rules, "{r:?}");
    }

    #[test]
    fn firewalld_unread_rules_warn_and_keep_the_fix() {
        let lan = Subnet::parse("192.168.7.0/24").unwrap();
        let rules = required_ports(47970);
        let r =
            firewalld_unread_report(&rules, firewalld_fix_commands(Some("public"), &rules, &lan));
        assert!(r.ok && r.warning, "{r:?}");
        assert_eq!(r.missing, rules, "the fix adds every rule");
        let cmd = r.fix_command.unwrap();
        assert!(
            cmd.starts_with("pkexec sh -c 'firewall-cmd --zone=public "),
            "{cmd}"
        );
        assert!(
            cmd.contains(" && firewall-cmd --permanent --zone=public "),
            "{cmd}"
        );
        // A zone that can't go into the command: still a warning, no fix to offer
        let r = firewalld_unread_report(&rules, vec![]);
        assert!(r.ok && r.warning && r.fix_command.is_none(), "{r:?}");
    }

    #[test]
    fn polkit_process_from_proc() {
        let stat = "4242 (my (odd) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 3 0 \
                    987654 12345678 900 18446744073709551615";
        let status = "Name:\tx\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\n";
        assert_eq!(
            polkit_process(stat, status).as_deref(),
            Some("4242,987654,1000")
        );
        assert_eq!(polkit_process(stat, "Name:\tx\n"), None);
        assert_eq!(polkit_process("4242 (x) S 1", status), None);
        // This process's own files parse
        let own = polkit_process(
            &std::fs::read_to_string("/proc/self/stat").unwrap(),
            &std::fs::read_to_string("/proc/self/status").unwrap(),
        )
        .unwrap();
        assert!(
            own.starts_with(&format!("{},", std::process::id())),
            "{own}"
        );
    }

    #[test]
    fn package_check_names_the_package_and_its_manager() {
        let deb = SystemPackage {
            manager: PackageManager::Dpkg,
            name: "pyrovision".into(),
            version: "0.2.4-6".into(),
        };
        let c = package_check(None, Some(&deb), true);
        assert_eq!(
            (c.state, c.detail.as_str()),
            (CheckState::Ok, "pyrovision 0.2.4-6 is installed (dpkg)")
        );
        let rpm = SystemPackage {
            manager: PackageManager::Rpm,
            name: "pyrovision-engine".into(),
            version: "0.2.4-6.fc45".into(),
        };
        let c = package_check(None, Some(&rpm), true);
        assert_eq!(
            c.detail,
            "pyrovision-engine 0.2.4-6.fc45 is installed (rpm)"
        );
        let c = package_check(Some(true), None, false);
        assert_eq!(
            (c.state, c.detail.as_str()),
            (CheckState::Ok, "pyrovision is installed")
        );
        // pacman without ours, but a dpkg one (the Host's .deb on Arch): that one
        assert_eq!(
            package_check(Some(false), Some(&deb), true).state,
            CheckState::Ok
        );
        for (pacman, others) in [(Some(false), false), (None, true)] {
            let c = package_check(pacman, None, others);
            assert_eq!(
                (c.state, c.detail.as_str()),
                (
                    CheckState::Unknown,
                    "Not running from the pyrovision package."
                )
            );
        }
        let c = package_check(None, None, false);
        assert_eq!(c.state, CheckState::Unknown);
        assert!(c.detail.starts_with("No pacman, dpkg or rpm here"));
    }

    #[test]
    fn engine_packages_and_units() {
        let q = "pyrovision-engine 2:0.1.0.e8-1\npyrovision-host 2:0.1.0.e8-1\n";
        let v = parse_pacman_q(q);
        assert_eq!(v["pyrovision-engine"], "2:0.1.0.e8-1");
        assert_eq!(v.len(), 2);
        assert!(parse_pacman_q("").is_empty());
        assert!(unit_state_enabled("enabled\n"));
        assert!(unit_state_enabled("alias"));
        assert!(!unit_state_enabled("disabled\n"));
        assert!(!unit_state_enabled("masked"));
        assert!(!unit_state_enabled(""));
        // The process is found by /proc/<pid>/exe; an update leaves " (deleted)"
        assert_eq!(
            exe_link("/usr/bin/pyrovision-engine (deleted)"),
            ("/usr/bin/pyrovision-engine", true)
        );
        assert_eq!(
            exe_link("/usr/bin/pyrovision-engine"),
            ("/usr/bin/pyrovision-engine", false)
        );
    }

    #[test]
    fn the_host_restarts_only_into_a_replaced_packaged_program() {
        let yes = |_: &str| true;
        let no = |_: &str| false;
        // Upgraded: the old file is gone and a new one is in its place
        assert_eq!(
            replaced_exe_from("/usr/bin/pyrovision (deleted)", yes).as_deref(),
            Some("/usr/bin/pyrovision")
        );
        // Not replaced, removed (nothing to start), or not the packaged Host
        assert_eq!(replaced_exe_from("/usr/bin/pyrovision", yes), None);
        assert_eq!(replaced_exe_from("/usr/bin/pyrovision (deleted)", no), None);
        assert_eq!(
            replaced_exe_from("/opt/build/release/pyrovision-host (deleted)", yes),
            None
        );
    }

    #[test]
    fn unit_stopped_needs_a_positive_answer() {
        assert_eq!(
            unit_stopped("LoadState=loaded\nActiveState=inactive\n"),
            Some(true)
        );
        assert_eq!(
            unit_stopped("LoadState=loaded\nActiveState=failed\n"),
            Some(true)
        );
        assert_eq!(
            unit_stopped("LoadState=not-found\nActiveState=inactive\n"),
            Some(true)
        );
        assert_eq!(
            unit_stopped("LoadState=loaded\nActiveState=active\n"),
            Some(false)
        );
        assert_eq!(unit_stopped("ActiveState=deactivating\n"), Some(false));
        assert_eq!(unit_stopped("ActiveState=activating\n"), Some(false));
        assert_eq!(unit_stopped(""), None);
        assert_eq!(unit_stopped("LoadState=loaded\n"), None);
        assert_eq!(
            unit_stopped("LoadState=loaded\nActiveState=strange\n"),
            None
        );
    }

    #[test]
    fn unit_run_states() {
        let st = |s: &str| parse_run_state(s, 100_000_000).unwrap();
        // Running, after two automatic restarts (systemd prints in its own order)
        let r = st("NRestarts=2\nActiveState=active\nSubState=running\n");
        assert_eq!(r.phase, ServicePhase::Active);
        assert_eq!(r.restarts, 2);
        assert_eq!(r.detail, "active/running");
        // The wait before an automatic restart (and systemd 254's queued restart)
        for sub in ["auto-restart", "auto-restart-queued", "start-pre", "start"] {
            let r = st(&format!(
                "ActiveState=activating\nSubState={sub}\nNRestarts=1"
            ));
            assert_eq!(r.phase, ServicePhase::Starting, "{sub}");
        }
        assert_eq!(
            st("ActiveState=deactivating\nSubState=stop-sigterm\nNRestarts=0").phase,
            ServicePhase::Stopping
        );
        assert_eq!(
            st("ActiveState=inactive\nSubState=dead\nNRestarts=0").phase,
            ServicePhase::Stopped
        );
        assert_eq!(
            st("ActiveState=failed\nSubState=failed\nNRestarts=7").phase,
            ServicePhase::Stopped
        );
        // A systemd before 235 has no NRestarts
        let old = st("ActiveState=active\nSubState=running\n");
        assert_eq!(old.restarts, 0);
        assert_eq!(old.active_for_s, None);
        // Became active 12.5 s before "now" (100 s on the monotonic clock)
        let r = st("ActiveState=active\nActiveEnterTimestampMonotonic=87500000\n");
        assert_eq!(r.active_for_s, Some(12));
        // Never active (0), or a clock reading from after "now": unknown
        assert_eq!(
            st("ActiveState=active\nActiveEnterTimestampMonotonic=0").active_for_s,
            None
        );
        assert_eq!(
            st("ActiveState=active\nActiveEnterTimestampMonotonic=200000000").active_for_s,
            None
        );
        assert_eq!(parse_run_state("", 0), None);
        assert_eq!(parse_run_state("ActiveState=bogus\nSubState=x\n", 0), None);
        assert_eq!(parse_run_state("SubState=running\nNRestarts=0\n", 0), None);
    }

    #[test]
    fn stay_awake_marker_follows_xdg_state_home() {
        use crate::store::state_dir_from;
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        // The script's ${XDG_STATE_HOME:-$HOME/.local/state}
        let custom = state_dir_from(os("/srv/state"), os("/home/u")).join(STAY_AWAKE_MARKER);
        assert_eq!(
            custom,
            PathBuf::from("/srv/state/pyrovision/set-stay-awake")
        );
        let default = state_dir_from(None, os("/home/u")).join(STAY_AWAKE_MARKER);
        assert_eq!(
            default,
            PathBuf::from("/home/u/.local/state/pyrovision/set-stay-awake")
        );
        assert_eq!(
            state_dir_from(os(""), os("/home/u")).join(STAY_AWAKE_MARKER),
            default
        );
        // The old location is read too, unless it is the same file
        let home = std::ffi::OsStr::new("/home/u");
        assert_eq!(
            legacy_stay_awake_marker(Some(home), &custom),
            Some(default.clone())
        );
        assert_eq!(legacy_stay_awake_marker(Some(home), &default), None);
        assert_eq!(legacy_stay_awake_marker(None, &custom), None);
    }

    #[test]
    fn stay_awake_marker_ignores_a_relative_xdg_state_home_and_asks_the_manager() {
        use crate::store::state_dir_from;
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        // Relative: as if unset (the script does the same)
        assert_eq!(
            state_dir_from(os("relative/state"), os("/home/u")),
            PathBuf::from("/home/u/.local/state/pyrovision")
        );
        let known = vec![PathBuf::from(
            "/home/u/.local/state/pyrovision/set-stay-awake",
        )];
        let env = "HOME=/home/u\nXDG_STATE_HOME=/srv/mgr-state\nLANG=C\n";
        assert_eq!(
            manager_stay_awake_marker(env, &known),
            Some(PathBuf::from("/srv/mgr-state/pyrovision/set-stay-awake"))
        );
        // The same file, a relative or quoted value, or none: nothing more to look at
        let same = "XDG_STATE_HOME=/home/u/.local/state\n";
        assert_eq!(manager_stay_awake_marker(same, &known), None);
        assert_eq!(
            manager_stay_awake_marker("XDG_STATE_HOME=rel\n", &known),
            None
        );
        assert_eq!(
            manager_stay_awake_marker("XDG_STATE_HOME=$'/a\\tb'\n", &known),
            None
        );
        assert_eq!(manager_stay_awake_marker("HOME=/home/u\n", &known), None);
    }

    #[test]
    fn autostart_exec() {
        let appimage =
            "[Desktop Entry]\nExec=\"/home/u/Pyrovision Host_0.1.0_amd64.AppImage\" --minimized\n";
        assert_eq!(
            autostart_program(appimage).as_deref(),
            Some("/home/u/Pyrovision Host_0.1.0_amd64.AppImage")
        );
        let packaged = "[Desktop Entry]\nExec=/usr/bin/pyrovision-host --minimized\n";
        assert_eq!(
            autostart_program(packaged).as_deref(),
            Some("/usr/bin/pyrovision-host")
        );
        assert_eq!(autostart_program("[Desktop Entry]\n"), None);
    }

    #[test]
    fn an_old_folder_still_in_use_shows_in_health_until_the_note_goes() {
        let d = std::env::temp_dir().join(format!("pv-not-moved-{}", std::process::id()));
        std::fs::create_dir_all(d.join("vibepollo")).unwrap();
        assert_eq!(read_not_moved(&d), None);
        std::fs::write(
            d.join("vibepollo/pyrovision-not-moved"),
            "Invalid cross-device link\n",
        )
        .unwrap();
        let reason = read_not_moved(&d).unwrap();
        let check = not_moved_check(&reason);
        assert_eq!(check.state, CheckState::Warn);
        assert!(check.detail.contains("cross-device") && check.detail.contains("old folder"));
        std::fs::remove_file(d.join("vibepollo/pyrovision-not-moved")).unwrap();
        assert_eq!(read_not_moved(&d), None);
        // A config set aside unused shows while that file is there
        std::fs::create_dir_all(d.join("pyrovision/engine")).unwrap();
        let aside = d.join("pyrovision/engine/engine.conf.older.1");
        std::fs::write(&aside, "x").unwrap();
        std::fs::write(
            d.join("pyrovision/engine/pyrovision-config-set-aside"),
            format!("/c/engine.conf\n{}\n", aside.display()),
        )
        .unwrap();
        let (used, shown) = read_config_set_aside(&d).unwrap();
        assert!(config_set_aside_check(&used, &shown)
            .detail
            .contains("engine.conf.older.1"));
        std::fs::remove_file(&aside).unwrap();
        assert_eq!(read_config_set_aside(&d), None, "gone once the file is");
        // Waiting to start is said the same way, and comes first
        std::fs::create_dir_all(d.join("pyrovision")).unwrap();
        std::fs::write(
            d.join("pyrovision/engine-waiting"),
            "Another engine is using it\n",
        )
        .unwrap();
        let reason = read_waiting(&d).unwrap();
        let check = waiting_check(&reason);
        assert_eq!((check.state, check.blocks_all), (CheckState::Fail, true));
        assert!(check.detail.contains("waiting") && check.detail.contains("Another engine"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_waiting_note_counts_only_while_systemd_tries_to_start_the_engine() {
        let state = |active: &str, sub: &str| {
            parse_run_state(
                &format!("ActiveState={active}\nSubState={sub}\nNRestarts=3\n"),
                1,
            )
        };
        // Between tries (exit 75, Restart=on-failure) and while a try runs
        assert!(waiting_applies(
            state("activating", "auto-restart").as_ref()
        ));
        assert!(waiting_applies(state("activating", "start-pre").as_ref()));
        assert!(waiting_applies(state("active", "running").as_ref()));
        // Stopped by the user while it waited: the note is a leftover
        assert!(!waiting_applies(state("inactive", "dead").as_ref()));
        assert!(!waiting_applies(state("failed", "failed").as_ref()));
        // Can't tell: still shown
        assert!(waiting_applies(None));

        // And Health goes by it: a stopped service shows the old-folder note instead, if any
        let d = std::env::temp_dir().join(format!("pv-waiting-{}", std::process::id()));
        std::fs::create_dir_all(d.join("pyrovision")).unwrap();
        std::fs::create_dir_all(d.join("vibepollo")).unwrap();
        std::fs::write(d.join("pyrovision/engine-waiting"), "Another engine\n").unwrap();
        let details = |run: Option<ServiceRunState>| -> Vec<(String, CheckState)> {
            state_move_checks(&d, run.as_ref())
                .into_iter()
                .map(|c| (c.detail, c.state))
                .collect()
        };
        let waiting = details(state("activating", "auto-restart"));
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].0.contains("waiting") && waiting[0].1 == CheckState::Fail);
        assert!(details(state("inactive", "dead")).is_empty());
        std::fs::write(d.join("vibepollo/pyrovision-not-moved"), "busy\n").unwrap();
        let stopped = details(state("inactive", "dead"));
        assert_eq!(stopped.len(), 1);
        assert!(stopped[0].0.contains("old folder") && stopped[0].1 == CheckState::Warn);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_control_file_follows_the_folder_the_engine_runs_from() {
        let d = std::env::temp_dir().join(format!("pv-control-{}", std::process::id()));
        let new = d.join("pyrovision/engine/pyrovision-control.json");
        let old = d.join("vibepollo/pyrovision-control.json");
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        assert_eq!(
            control_file_in(None, &d),
            new,
            "nothing written yet: the new place"
        );
        std::fs::write(&old, "{}").unwrap();
        assert_eq!(control_file_in(None, &d), old, "only the old one");
        std::fs::write(&new, "{}").unwrap();
        // Set the times, not wait for them: a coarse or busy clock can give both files one time
        let at = |p: &Path, t: std::time::SystemTime| {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(t)
                .unwrap()
        };
        let t0 = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let later = t0 + std::time::Duration::from_secs(10);
        at(&old, t0);
        at(&new, later);
        assert_eq!(control_file_in(None, &d), new, "the newer one");
        at(&old, later + std::time::Duration::from_secs(10));
        assert_eq!(control_file_in(None, &d), old, "the old one, written later");
        at(&old, later);
        assert_eq!(
            control_file_in(None, &d),
            new,
            "the same time: the new place"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The firewall and package checks on this PC: `cargo test -- --ignored
    /// live_firewall_and_package --nocapture`. Reads only, unless `PV_LIVE_FIREWALL_FIX=1`:
    /// then it runs the fix (pkexec) when ports are closed and checks again.
    #[test]
    #[ignore]
    fn live_firewall_and_package() {
        let rules = required_ports(47970);
        let fw = LinuxFirewall;
        println!("firewall {}", fw.inputs());
        let report = fw.check(&rules, None);
        println!("check {report:?}");
        for c in SystemdEngine::default().package_checks() {
            println!("health {} {:?}: {}", c.id, c.state, c.detail);
        }
        let fix = std::env::var("PV_LIVE_FIREWALL_FIX").as_deref() == Ok("1");
        if fix && (!report.ok || report.warning) {
            fw.fix(&report).unwrap();
            let after = fw.check(&rules, None);
            println!("after fix {after:?}");
            // ufw's rules need root to read: the check can't see the fix
            if after.detail.contains("ufw rules without root") {
                return;
            }
            // Where polkit wants a password to read the rules (firewalld's "server" policy),
            // the check can't see the fix either (a warning that keeps the fix): probe the
            // ports from another machine
            assert!(after.ok, "ports still closed after the fix");
            assert!(!after.warning || after.fix_command.is_some(), "{after:?}");
        }
    }

    /// Read-only check of the engine service on this PC: `cargo test -- --ignored
    /// live_engine_service_read_only --nocapture`. Runs `systemctl --user show/is-enabled`,
    /// `pacman -Q` and reads `/proc/<pid>/exe`; never starts, stops or enables anything.
    #[test]
    #[ignore]
    fn live_engine_service_read_only() {
        let e = SystemdEngine::default();
        let s = e.status();
        println!("status {s:?}");
        println!("run state {:?}", e.run_state());
        println!("enabled {:?}", e.enabled());
        println!("packages {:?}", e.package_versions());
        println!("running exe {:?}", e.running_exe());
        assert!(s.installed);
    }
}
