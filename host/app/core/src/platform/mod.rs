//! OS integration behind traits, so the rest of the host is identical on every OS
//! (requirements §2.1). Implementations: Hyprland/Linux, Windows, an in-memory fake, and the
//! no-desktop [`headless`] one of `pyrovision-headless`.
//!
//! Trait methods are blocking (they run commands or Win32 calls); async callers wrap
//! them in `tokio::task::spawn_blocking`.

use crate::error::Result;
use crate::health::HealthCheck;
use crate::model::{Mode, Monitor, Placement, Window};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

pub mod admin;
pub mod command;
pub mod fake;
pub mod headless;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod win_driver;
pub mod win_engine;
pub mod win_firewall;
#[cfg(windows)]
pub mod windows;

/// Name of the Pyrovision screen (the virtual stream output).
pub const SCREEN_NAME: &str = "PYRO-1";

pub trait Outputs: Send + Sync {
    /// All outputs, including the Pyrovision screen when it exists (`is_virtual`).
    fn list(&self) -> Result<Vec<Monitor>>;
    /// Create the Pyrovision screen with this mode. A no-op when it already exists.
    fn create_virtual(&self, mode: Mode) -> Result<()>;
    /// Change the Pyrovision screen's mode.
    fn set_virtual_mode(&self, mode: Mode) -> Result<()>;
    fn remove_virtual(&self) -> Result<()>;
    /// The engine makes each device's virtual display itself (Windows: Vibepollo's
    /// per-client display with its signed driver), so the Host configures the engine
    /// instead of creating a screen.
    fn engine_makes_virtual(&self) -> bool {
        false
    }
    /// `engine_makes_virtual`: the engine's display is listed, so `create_virtual` works now.
    fn virtual_ready(&self) -> bool {
        true
    }
    /// A device can get a screen of its own here (the Host's or the engine's). False where
    /// the engine only streams a desk monitor as it is (GNOME and KDE for now): `display
    /// prepare` is refused at once and the UI hides the screen choices.
    fn makes_screen(&self) -> bool {
        true
    }
    /// The engine captures one screen that the Host neither makes nor switches (a PC with
    /// no desktop session): the Host lists that screen as its only display, a select of it
    /// changes nothing in the engine, and `kind: screen` is refused. True only on the
    /// headless platform.
    fn fixed_capture(&self) -> bool {
        false
    }
    /// The name a display has before the user renames it, when the platform gives one
    /// (headless: "Desktop"); `None` gives "Monitor N".
    fn default_display_name(&self, _m: &Monitor) -> Option<String> {
        None
    }
}

pub trait Windows: Send + Sync {
    /// Application windows the user could stream, excluding our own (`is_own_window`).
    fn list(&self) -> Result<Vec<Window>>;
    /// [`Windows::list`], and whether this app's own window is on screen as the window
    /// manager sees it, from the same queries: `Some(false)` when it sits on a workspace no
    /// monitor shows, `None` when the platform can't tell (or the window isn't mapped).
    fn list_with_own(&self) -> Result<(Vec<Window>, Option<bool>)> {
        Ok((self.list()?, None))
    }
    fn move_to_output(&self, window_id: &str, connector: &str) -> Result<()>;
    /// Before a program goes on `connector` full screen: wait (bounded) until the desktop's
    /// own panels (Hyprland: top-layer surfaces such as the bar, on every other output) have
    /// appeared there, so going full screen hides them. Nothing to wait for elsewhere.
    fn wait_for_screen_panels(&self, _connector: &str) -> Result<()> {
        Ok(())
    }
    /// Borderless fullscreen on its current output.
    fn set_fullscreen(&self, window_id: &str, on: bool) -> Result<()>;
    /// Put a window back where it was before we moved it.
    fn restore(&self, window_id: &str, placement: &Placement) -> Result<()>;
    /// Ask a window to close, as its close button would. The app decides; nothing is killed.
    fn close(&self, window_id: &str) -> Result<()>;
    /// Move a workspace (its id) and its windows to an output, where it stays (Hyprland
    /// `moveworkspacetomonitor`). The output it leaves shows another workspace; nothing is
    /// modeset. The target may keep showing the workspace it showed before: `show_workspace`.
    fn move_workspace(&self, _workspace: &str, _connector: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Moving a workspace isn't supported here",
        ))
    }
    /// Make the output that holds a workspace show it, with the keyboard focus (Hyprland
    /// moves the focus, and normally the pointer, to that output). Nothing happens when an
    /// output already shows it, so a "back and forth" setting can't toggle it away.
    fn show_workspace(&self, _workspace: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Showing a workspace isn't supported here",
        ))
    }
    /// Give an output the keyboard focus, so new windows open there.
    fn focus_output(&self, _connector: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Focusing an output isn't supported here",
        ))
    }
    /// Give a window the keyboard focus (and its output with it).
    fn focus_window(&self, _window_id: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Focusing a window isn't supported here",
        ))
    }
    /// The windows on the workspace an output shows, in [`Windows::list`]'s order (and only
    /// those it lists), and the id of the window that has the keyboard focus, wherever it
    /// is. Nothing and `None` where the platform can't tell (the default).
    fn shown_windows(&self, _connector: &str) -> Result<(Vec<Window>, Option<String>)> {
        Ok((Vec::new(), None))
    }
    /// Put the mouse pointer in the middle of an output.
    fn warp_cursor(&self, _connector: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Moving the pointer isn't supported here",
        ))
    }
    /// Where the mouse pointer is, in layout coordinates; `None` where that isn't known
    /// (the default).
    fn cursor_position(&self) -> Result<Option<(i64, i64)>> {
        Ok(None)
    }
    /// Put the mouse pointer at a layout position ([`Windows::cursor_position`]'s).
    fn move_cursor(&self, _x: i64, _y: i64) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Moving the pointer isn't supported here",
        ))
    }
    /// The workspace an output shows, with how many windows it holds (all of them, also
    /// those `list` leaves out); `None` where outputs have no workspaces (the default).
    fn shown_workspace(&self, _connector: &str) -> Result<Option<ShownWorkspace>> {
        Ok(None)
    }
    /// Register the desk/TV pointer shortcut while the Pyrovision screen exists (Linux:
    /// stream-screen-input.md §2.3; Windows: windows-new-features.md §2), or check that it
    /// still is (a compositor reload drops it) and register it again. Never edits the
    /// user's own configuration; another binding on the same keys wins. Also pins the
    /// stream's touch and pen devices to the screen where the compositor can (§3.1).
    /// Idempotent.
    fn screen_shortcut(&self, _spec: &ShortcutSpec) -> Result<ShortcutState> {
        Ok(ShortcutState::Unsupported)
    }
    /// Undo `screen_shortcut` (the binding and the pinned devices). Idempotent.
    fn remove_screen_shortcut(&self) -> Result<()> {
        Ok(())
    }
    /// Move the pointer (and the keyboard focus with it) to the desk (`desk`: the monitor
    /// to go back to) or the Pyrovision screen, remembering where it was on each side.
    fn move_pointer(&self, _to: PointerSide, _desk: &str) -> Result<()> {
        Err(crate::error::Error::not_found(
            "Moving the pointer isn't supported here",
        ))
    }
    /// Whether a program (not the Host's own window) is on an output in a way a resize could
    /// hurt: full screen there, covering it, or (Linux) any XWayland window there. An error
    /// means "can't tell" (the caller then assumes yes).
    fn program_on_output(&self, connector: &str) -> Result<bool> {
        Ok(self
            .list()?
            .iter()
            .any(|w| w.monitor == connector && w.fullscreen))
    }
    /// A full-screen game in the foreground on a PC monitor (Windows:
    /// `SHQueryUserNotificationState` plus the window covering its monitor), so a TV can
    /// warn before a stream turns that monitor off. `screens_turn_off` is the Host's to fill.
    fn fullscreen_game(&self) -> Option<crate::model::FullscreenGame> {
        None
    }
    /// The program of a full-screen foreground window on any display, and whether that is
    /// the engine's display (Windows: a game still running on the TV's screen); `None` when
    /// there is none or the platform can't tell.
    fn foreground_fullscreen(&self) -> Option<(RunningProgram, bool)> {
        None
    }
    /// Programs with a top-level window whose process started after `since`, or whose start
    /// can't be read (a protected process) (Windows: what a Desktop stream may have
    /// started; not the shell, the Host or system processes).
    fn programs_started_since(&self, _since: std::time::SystemTime) -> Result<Vec<RunningProgram>> {
        Ok(Vec::new())
    }
    /// The game-like ones among `candidates` (owner decision 2026-11-01): a window filling
    /// the engine's display (full screen or borderless), or busy on the GPU's 3D engine.
    fn game_like(&self, candidates: &[RunningProgram]) -> Vec<RunningProgram> {
        candidates.to_vec()
    }
    /// Which of these still run: the same process (its start time matches when known), not
    /// another one that reused the id. Unknown counts as running.
    fn still_running(&self, progs: &[RunningProgram]) -> Vec<RunningProgram> {
        progs.to_vec()
    }
    /// Steam's running game: `RunningAppID` set while Steam itself runs (Windows); the
    /// program returned is Steam's process.
    fn steam_game(&self) -> Option<RunningProgram> {
        None
    }
    /// The Host lists programs' windows and moves them to a device's screen here. False
    /// where it can't yet (GNOME and KDE for now): the UI hides Programs.
    fn manages_windows(&self) -> bool {
        true
    }
}

/// The workspace an output shows ([`Windows::shown_workspace`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownWorkspace {
    /// Its id in the form the Host uses everywhere: the number as text, or the name for a
    /// named workspace (whose Hyprland id is negative).
    pub id: String,
    /// Its name (a numbered workspace's is its id unless renamed).
    pub name: String,
    /// Windows on it, all of them.
    pub windows: u32,
}

/// A running program: its process and a name for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningProgram {
    pub pid: u32,
    pub name: String,
    /// When its process started, when known (a reused id is another process).
    pub started: Option<std::time::SystemTime>,
}

/// Programs that are never "game-like", whatever they draw (review 2026-11-01): a browser
/// or player in full screen fills the monitor like a game, and chat apps and shells use the
/// GPU. Executable names without `.exe`, compared without case.
pub const NON_GAME_EXES: &[&str] = &[
    // Browsers
    "chrome",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "opera_gx",
    "vivaldi",
    "iexplore",
    "arc",
    // Chat
    "discord",
    "slack",
    "ms-teams",
    "teams",
    "telegram",
    "whatsapp",
    "signal",
    "zoom",
    // Media players and streaming apps
    "vlc",
    "mpv",
    "mpc-hc",
    "mpc-hc64",
    "mpc-be",
    "mpc-be64",
    "kodi",
    "potplayer",
    "potplayermini64",
    "wmplayer",
    "microsoft.media.player",
    "netflix",
    "disney+",
    "primevideo",
    "spotify",
    // Hosts and tools
    "msedgewebview2",
    "steamwebhelper",
    "explorer",
    "applicationframehost",
    "wwahost",
    "video.ui",
    "obs64",
    "obs32",
];

/// A program on `NON_GAME_EXES` (by its exe name, `.exe` or not).
pub fn is_non_game_exe(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    NON_GAME_EXES.contains(&n)
}

/// Windows: whether a monitor (its device path, `\\?\DISPLAY#SDD5000#…`) is a display the
/// engine made for a stream. Its friendly name is the paired device's, so only the hardware id
/// tells:
/// - the engine's own driver: maker `SDD` and a product code from 0x5000 (libvirtualdisplay's
///   `display_identity.h`, `kSunshineDriverManufacturerId` and
///   `kTemporaryDisplayProductCodeBase`). 0x4000 is its always-present displays, there without
///   a stream: they stay monitors here;
/// - SudoVDA (`dd_use_sunshine_virtual_display_driver` off): `SMKD1CE`, from the EDID in the
///   packaged `SudoVDA.dll` and the engine's `virtual_display_sudovda.cpp`
///   (`get_color_profile_registry_path`).
pub fn is_engine_virtual(device_path: &str) -> bool {
    let id = device_path.split('#').nth(1).unwrap_or_default();
    id.eq_ignore_ascii_case("SMKD1CE")
        || id
            .get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case("SDD5"))
}

/// The process id in a `\GPU Engine(…)` counter instance name
/// (`pid_1234_luid_0x00000000_0x0000D3F1_phys_0_eng_0_engtype_3D`).
pub fn gpu_instance_pid(name: &str) -> Option<u32> {
    name.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

/// Where `move_pointer` sends the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointerSide {
    /// Back to the desk monitors.
    Desk,
    /// Onto the Pyrovision screen.
    Tv,
    /// To the other side from where it is.
    Toggle,
}

impl PointerSide {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "desk" => Some(PointerSide::Desk),
            "tv" | "screen" => Some(PointerSide::Tv),
            "toggle" => Some(PointerSide::Toggle),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PointerSide::Desk => "desk",
            PointerSide::Tv => "tv",
            PointerSide::Toggle => "toggle",
        }
    }
}

/// The desk/TV shortcut, for Health and the tray.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ShortcutState {
    /// Registered; `keys` as the user presses them.
    Active { keys: String },
    /// Another binding has these keys, so nothing was registered.
    Taken { keys: String, by: String },
    /// Registering failed.
    Failed { keys: String, reason: String },
    /// No shortcut on this platform.
    Unsupported,
}

impl ShortcutState {
    pub fn active(&self) -> bool {
        matches!(self, ShortcutState::Active { .. })
    }
}

/// Asked from the shortcut's own thread when the user confirmed "stop streaming".
pub type StopRequest = Arc<dyn Fn() + Send + Sync>;

/// What `screen_shortcut` needs.
#[derive(Clone, Default)]
pub struct ShortcutSpec {
    /// The physical monitor the pointer goes back to (a connector).
    pub desk: String,
    /// Windows' exclusive layout: the desk monitors are off, so the shortcut offers to stop
    /// the stream (and turn them back on) instead of moving the pointer.
    pub exclusive: bool,
    /// Called once the user confirmed stopping (exclusive layout).
    pub on_stop: Option<StopRequest>,
    /// No stream runs (Windows exclusive: an app kept the engine's display). Nobody can see
    /// a dialog then, so a second press confirms.
    pub no_stream: bool,
}

impl std::fmt::Debug for ShortcutSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShortcutSpec")
            .field("desk", &self.desk)
            .field("exclusive", &self.exclusive)
            .field("on_stop", &self.on_stop.is_some())
            .field("no_stream", &self.no_stream)
            .finish()
    }
}

/// A program to start for one of the user's apps.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaunchSpec {
    /// The app's name, for the unit or process description.
    pub name: String,
    /// The command split into words; `argv[0]` is the program.
    pub argv: Vec<String>,
    pub working_dir: Option<String>,
    /// Added to the user's session environment.
    pub env: BTreeMap<String, String>,
}

pub trait Launcher: Send + Sync {
    /// Start the program detached from the Host (it must outlive the Host and must not
    /// inherit the Host's AppImage environment). Returns once it started, not when it
    /// exits; an error says why it could not start.
    fn spawn(&self, spec: &LaunchSpec) -> Result<()>;
}

pub trait Thumbnails: Send + Sync {
    /// JPEG of an output, at most `max_width` px wide.
    fn output(&self, monitor: &Monitor, max_width: u32) -> Result<Vec<u8>>;
    /// JPEG of a window, at most `max_width` px wide.
    fn window(&self, window: &Window, max_width: u32) -> Result<Vec<u8>>;
}

pub trait Power: Send + Sync {
    fn wake_displays(&self) -> Result<()>;
    /// Keep the PC and its displays awake for a stream. Remembers whether it changed
    /// anything, so `end_stream` only restores what it set.
    fn begin_stream(&self) -> Result<()>;
    fn end_stream(&self) -> Result<()>;
    /// Once after the Host starts, with no stream: undo what `begin_stream` of an earlier
    /// Host left on (it quit or crashed mid-stream).
    fn clear_leftover(&self) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceStatus {
    /// Unit or service name, empty if none was found.
    pub name: String,
    pub installed: bool,
    pub active: bool,
}

/// Where the service manager has the engine's service (link v1.9 `engine.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ServicePhase {
    /// Its process runs (systemd `active`).
    Active,
    /// Being started, or waiting to start again after it exited (systemd `activating`,
    /// which includes the `auto-restart` wait; `reloading`).
    Starting,
    /// Being stopped (systemd `deactivating`).
    Stopping,
    /// Not running (systemd `inactive`, `failed`).
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServiceRunState {
    pub phase: ServicePhase,
    /// Automatic restarts since it was last started by hand (systemd `NRestarts`).
    pub restarts: u32,
    /// Seconds since it last became active (systemd `ActiveEnterTimestampMonotonic`);
    /// `None` when unknown or never.
    pub active_for_s: Option<u64>,
    /// The service manager's own words, for diagnostics (systemd `active/running`).
    pub detail: String,
}

/// Whether a driver the user can turn on is there ([`EngineService::driver_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverState {
    Off,
    On,
    /// On, ours, and older than the one this version came with.
    Update,
    /// Installed, but Windows hasn't started it.
    NotStarted,
    /// Ours isn't there, and another driver does the same job.
    Other,
    /// Windows didn't say.
    Unknown,
}

impl DriverState {
    pub fn word(self) -> &'static str {
        match self {
            DriverState::Off => "off",
            DriverState::On => "on",
            DriverState::Update => "update",
            DriverState::NotStarted => "not_started",
            DriverState::Other => "other",
            DriverState::Unknown => "unknown",
        }
    }
}

pub trait EngineService: Send + Sync {
    fn status(&self) -> ServiceStatus;
    /// The service's phase and restart count, read without changing anything (Linux:
    /// `systemctl --user show`). `None` when there is no service or the platform can't
    /// tell (Windows for now).
    fn run_state(&self) -> Option<ServiceRunState> {
        None
    }
    /// Whether the engine service is stopped, asked afresh (no cached answer): `Some(true)`
    /// stopped, or no such service at all (a definite "not found"); `Some(false)` running,
    /// starting or stopping; `None` when the service manager gave no usable answer.
    /// Remove Pyrovision acts only on `Some(true)`. Default: `None` (can't tell).
    fn stopped_now(&self) -> Option<bool> {
        None
    }
    fn start(&self) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn restart(&self) -> Result<()>;
    /// The engine log from outside the API (journal, log file), when the API is down.
    fn read_log(&self) -> Option<String>;
    /// The engine's display helper's log (Windows: the program that sets the monitors up for
    /// a stream, in the signed-in user's `%APPDATA%`), for Health's log and the report. `None`
    /// where there is none.
    fn read_display_helper_log(&self) -> Option<String> {
        None
    }
    /// The Host's own log, for the diagnostics bundle. Linux: its journal this boot.
    /// Elsewhere: its capped log file ([`crate::hostlog`]), `None` when none is installed.
    fn read_host_log(&self) -> Option<String> {
        crate::hostlog::read_file()
    }
    /// Whether a driver for the devices' own screens is installed (Windows, where it is
    /// optional). `None`: Windows didn't say, or the platform needs none.
    fn screen_driver_installed(&self) -> Option<bool> {
        None
    }
    /// Whether one of the drivers the user can turn on is there (Windows).
    fn driver_state(&self, _driver: admin::Driver) -> DriverState {
        DriverState::Unknown
    }
    /// Whether Pyrovision put that driver on this PC, so it may take it away.
    fn driver_ours(&self, _driver: admin::Driver) -> bool {
        false
    }
    /// Whether an elevated driver change runs, whoever started it (Windows). It stops the engine
    /// while it works and brings it back.
    fn driver_change_running(&self) -> bool {
        false
    }
    /// OS-specific health checks: package pin (Linux), gamepad driver (Windows).
    fn platform_checks(&self) -> Vec<HealthCheck>;
    /// Run the fix for one of the checks returned by `platform_checks`.
    fn fix(&self, check_id: &str) -> Result<()>;
    /// The desktop settings a fix changed and the Host can put back (GNOME/KDE automatic
    /// lock and sleep), as (id, name), for Settings › Remove Pyrovision. None elsewhere.
    fn session_kept(&self) -> Vec<(&'static str, &'static str)> {
        vec![]
    }
    /// Remove Pyrovision's first step: each of [`Self::session_kept`] goes back, as its Undo
    /// does; one result each. `Err` alone when the kept values can't be read.
    #[allow(clippy::type_complexity)]
    fn put_back_session(&self) -> Result<Vec<(&'static str, Result<()>)>> {
        Ok(vec![])
    }
    /// Where the engine publishes its API's key and port, next to its config file (patch
    /// 0059), or [`crate::engine::CONTROL_ENV`]'s file. `None`: there is no engine to find one
    /// for. May ask the service manager, so not for an async thread.
    fn control_file(&self) -> Option<std::path::PathBuf>;
    /// Whether `restart` works without asking for elevation (the Linux user unit), so the
    /// Host restarts the engine through its service rather than its API.
    fn restart_without_elevation(&self) -> bool {
        false
    }
    /// Whether the status check asks `run_state` before the API once the API stopped
    /// answering, and doesn't connect while the service is stopped: Windows, where a closed
    /// loopback port takes about 2 s to refuse. Linux refuses at once.
    fn ask_service_first(&self) -> bool {
        false
    }
    /// Whether starting, stopping or restarting the service, or repairing the firewall, asks
    /// for an administrator's approval (Windows' UAC). The engine streams that prompt (the
    /// secure desktop) to the device, where nobody at the PC can approve it.
    fn control_raises_uac(&self) -> bool {
        false
    }
    /// Whether the engine starts at login (Linux: its user unit is enabled). Platforms
    /// whose engine service starts with the system say true.
    fn enabled(&self) -> Result<bool> {
        Ok(true)
    }
    /// Start the engine at login, or not. Doesn't start or stop it now.
    fn set_enabled(&self, _on: bool) -> Result<()> {
        Ok(())
    }
    /// Installed Pyrovision package versions by package name (`pyrovision-engine`,
    /// `pyrovision-host`); empty where the product isn't installed as packages.
    fn package_versions(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }
    /// A Pyrovision package that dpkg or rpm installed (the Host's `.deb` or `.rpm`): asked
    /// only when [`Self::package_versions`] found none. Its updates come from that package
    /// manager. `None` elsewhere.
    fn system_package(&self) -> Option<crate::pkgver::SystemPackage> {
        None
    }
    /// The engine runs under something else's control (a container: [`headless::ExternalEngine`],
    /// HACK-1): the Host never starts, stops or fixes it, and Health offers no fix for it.
    fn managed_outside(&self) -> bool {
        false
    }
}

/// The Host's own window class / process name (the Arch package's `/usr/bin/pyrovision`, the
/// desktop entry's `StartupWMClass`; `mainBinaryName` in tauri.conf.json, which the other packages
/// and a link in the Arch one use) and its app id (`identifier`).
pub const OWN_APP_NAMES: [&str; 3] = ["pyrovision-host", "app.pyrovision.host", "pyrovision"];

/// Is this window one of the Host's own? By process id, then by app id / class, so
/// another copy of the Host (a dev build next to the AppImage) is left out too.
/// Never by title: a file manager showing a folder named after us is a real program.
pub fn is_own_window(w: &Window, own_pid: u32) -> bool {
    w.pid == own_pid || OWN_APP_NAMES.iter().any(|n| w.app.eq_ignore_ascii_case(n))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Tcp,
    Udp,
}

/// An inbound port range that must be open to the LAN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PortRule {
    pub proto: Proto,
    pub from: u16,
    pub to: u16,
}

impl PortRule {
    pub const fn tcp(p: u16) -> Self {
        PortRule {
            proto: Proto::Tcp,
            from: p,
            to: p,
        }
    }
    pub const fn udp(from: u16, to: u16) -> Self {
        PortRule {
            proto: Proto::Udp,
            from,
            to,
        }
    }
}

/// The engine's TCP ports; any other TCP port in [`required_ports`] is the link's.
pub const ENGINE_TCP_PORTS: [u16; 3] = [47984, 47989, 48010];

/// Ports the engine and the Pyrovision link need (requirements §2.2 Firewall).
pub fn required_ports(link_port: u16) -> Vec<PortRule> {
    vec![
        PortRule::tcp(ENGINE_TCP_PORTS[0]),
        PortRule::tcp(ENGINE_TCP_PORTS[1]),
        PortRule::tcp(ENGINE_TCP_PORTS[2]),
        PortRule::tcp(link_port),
        PortRule::udp(47998, 48000),
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FirewallReport {
    /// True when nothing blocks the required ports (rules present or firewall off).
    pub ok: bool,
    pub detail: String,
    pub missing: Vec<PortRule>,
    /// The exact command the fix runs (shown to the user before they click).
    pub fix_command: Option<String>,
    /// With `ok`: nothing for the fix to do, but something to tell (Windows: a rule that may
    /// block, or a setting on only one of this PC's networks). Health shows a warning.
    pub warning: bool,
    /// Something besides `missing` keeps every device out.
    pub blocks_all: bool,
}

pub trait Firewall: Send + Sync {
    /// `engine_port`: the base port the running engine reports (`None`: it isn't answering).
    /// Windows' engine rules follow it; ufw's rules are from the required ports as given.
    fn check(&self, rules: &[PortRule], engine_port: Option<u16>) -> FirewallReport;
    /// Add the missing rules, elevated (pkexec / UAC). Only on a user click.
    fn fix(&self, report: &FirewallReport) -> Result<()>;
    /// What a check's rules are for besides the ports, cheap to read (Windows: the engine's
    /// and the Host's programs): a report checked for other inputs isn't fixed from.
    fn inputs(&self) -> String {
        String::new()
    }
}

pub trait Autostart: Send + Sync {
    /// Cheap (the window and the tray ask on every status change): what is slow to read
    /// (Windows: the logon task, through PowerShell) comes from the last [`Self::refresh`],
    /// `set_enabled` or `repair`.
    fn enabled(&self) -> Result<bool>;
    /// Read again what [`Self::enabled`] keeps (Health runs it; never a status tick).
    fn refresh(&self) {}
    fn set_enabled(&self, on: bool) -> Result<()>;
    /// When the login entry is on but starts another copy of the Host than the installed
    /// one (an AppImage before the package), point it at this one. Returns whether it
    /// changed anything.
    fn repair(&self) -> Result<bool> {
        Ok(false)
    }
}

/// Hands a page or a folder to the desktop, only on a user's click ("Send a report…":
/// `report.rs`). Callers pass only the allowlisted report form (`report::check_issue_url`)
/// and the Host's own reports folder.
pub trait Opener: Send + Sync {
    /// Open a web page in the user's browser (Linux: `xdg-open`; Windows: `ShellExecuteW`
    /// "open").
    fn open_url(&self, url: &str) -> Result<()>;
    /// Show a folder in the file manager.
    fn open_folder(&self, path: &std::path::Path) -> Result<()>;
}

/// The platform implementation in use.
#[derive(Clone)]
pub struct Platform {
    pub name: &'static str,
    pub outputs: Arc<dyn Outputs>,
    pub windows: Arc<dyn Windows>,
    pub launcher: Arc<dyn Launcher>,
    pub thumbnails: Arc<dyn Thumbnails>,
    pub power: Arc<dyn Power>,
    pub engine: Arc<dyn EngineService>,
    pub firewall: Arc<dyn Firewall>,
    pub autostart: Arc<dyn Autostart>,
    pub opener: Arc<dyn Opener>,
}

impl Platform {
    /// The fake platform when `PYROVISION_FAKE_PLATFORM=1`, else the native one.
    pub fn detect() -> Platform {
        if std::env::var("PYROVISION_FAKE_PLATFORM").is_ok_and(|v| v == "1") {
            return fake::FakePlatform::new().platform();
        }
        Self::native()
    }

    #[cfg(target_os = "linux")]
    pub fn native() -> Platform {
        linux::platform()
    }

    #[cfg(windows)]
    pub fn native() -> Platform {
        windows::platform()
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn native() -> Platform {
        fake::FakePlatform::new().platform()
    }

    /// Start at login on or off, as Settings' switch does (`Host::set_autostart`): this account's
    /// entry, then the engine's own start at login where the platform has one (Linux: its user
    /// unit; nothing on Windows, whose engine is a service). Starts and stops nothing now.
    pub fn set_start_at_login(&self, on: bool) -> Result<()> {
        self.autostart.set_enabled(on)?;
        if self.engine.status().installed {
            self.engine.set_enabled(on)?;
        }
        Ok(())
    }
}

/// `start-at-login on|off`: Start at login set from the command line, through the same code as
/// Settings' switch ([`Platform::set_start_at_login`]), for the Windows setup's done page ("Start
/// Pyrovision when I sign in"). It is this account's setting: run it as the user it is for. Starts
/// nothing, writes no `host.json`; prints what it did. Exit code 0, 1 (refused, or not all of
/// it done: "Start at login is still on: …") or 2 (usage).
pub fn start_at_login_cli(platform: &Platform, args: &[String]) -> i32 {
    let on = match args {
        [a] if a == "on" => true,
        [a] if a == "off" => false,
        _ => {
            eprintln!("usage: pyrovision start-at-login on|off");
            return 2;
        }
    };
    match platform.set_start_at_login(on) {
        Ok(()) => {
            println!("Start at login is {}.", if on { "on" } else { "off" });
            0
        }
        // Never "off" while an entry still starts it (VM 0029 #2: a logon task an elevated
        // installer made, which this account can't remove): the sentence, exit code 1
        Err(e) => {
            if e.message.starts_with("Start at login") {
                eprintln!("{}", e.full());
            } else {
                eprintln!("Start at login wasn't changed: {}", e.full());
            }
            1
        }
    }
}

/// An installer file as the engine ships it (`engine/packaging/windows-installer/files`).
#[cfg(test)]
pub(crate) fn engine_installer_file(rel: &str) -> String {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../engine/packaging/windows-installer/files/"
    );
    std::fs::read_to_string(format!("{dir}{rel}"))
        .unwrap_or_else(|e| panic!("no installer file {rel}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_game_programs() {
        assert!(is_non_game_exe("chrome"));
        assert!(is_non_game_exe("MSEdge.exe"));
        assert!(is_non_game_exe("Discord"));
        assert!(is_non_game_exe("vlc"));
        assert!(!is_non_game_exe("eldenring"));
        assert!(!is_non_game_exe("steam"));
    }

    /// The path's form: `get_color_profile_registry_path` in the engine's
    /// `virtual_display_sunshine.cpp`.
    #[test]
    fn engine_virtual_display_paths() {
        let path = |id: &str| {
            format!(
                r"\\?\DISPLAY#{id}#1&28a6823a&2&UID265#{{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}}"
            )
        };
        assert!(is_engine_virtual(&path("SDD5000")));
        assert!(is_engine_virtual(&path("SDD5C99")));
        assert!(is_engine_virtual(&path("sdd5c99").to_lowercase()));
        // The driver's always-present displays, which no stream makes
        assert!(!is_engine_virtual(&path("SDD4000")));
        // The same maker's id on another product
        assert!(!is_engine_virtual(&path("SDD1000")));
        assert!(is_engine_virtual(&path("SMKD1CE")));
        assert!(!is_engine_virtual(&path("SMK0001")));
        assert!(!is_engine_virtual(&path("GSM5BBF")));
        // Only the hardware id counts
        assert!(!is_engine_virtual(r"\\?\DISPLAY#GSM5BBF#SDD5000#{guid}"));
        assert!(!is_engine_virtual("Sunshine Virtual Display"));
        assert!(!is_engine_virtual("SDD5000"));
        assert!(!is_engine_virtual(""));
    }

    #[test]
    fn gpu_counter_instances() {
        assert_eq!(
            gpu_instance_pid("pid_1234_luid_0x00000000_0x0000D3F1_phys_0_eng_0_engtype_3D"),
            Some(1234)
        );
        assert_eq!(gpu_instance_pid("luid_0x0_phys_0"), None);
        assert_eq!(gpu_instance_pid("pid_x_luid"), None);
    }

    #[test]
    fn own_app_names_match_the_tauri_config() {
        let conf: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../src-tauri/tauri.conf.json"
        )))
        .unwrap();
        assert_eq!(conf["mainBinaryName"], OWN_APP_NAMES[0]);
        assert_eq!(conf["identifier"], OWN_APP_NAMES[1]);
        let w = |pid: u32, app: &str| Window {
            pid,
            app: app.into(),
            ..Default::default()
        };
        assert!(is_own_window(&w(42, "anything"), 42));
        assert!(is_own_window(&w(7, "Pyrovision-Host"), 42));
        assert!(is_own_window(&w(7, "pyrovision"), 42));
        assert!(!is_own_window(&w(7, "org.gnome.Nautilus"), 42));
    }
}
