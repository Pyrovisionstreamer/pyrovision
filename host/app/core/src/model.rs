//! Types shared by the platform layer, the sources service, the link API and the UI.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A physical or virtual monitor as the OS reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Monitor {
    /// Connector / output name: `DP-1` on Linux, `\\.\DISPLAY1` on Windows.
    pub connector: String,
    /// EDID manufacturer. Linux: the full name Hyprland reports ("LG Electronics");
    /// Windows: the 3-letter PNP id ("GSM").
    pub make: String,
    pub model: String,
    pub serial: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub x: i32,
    pub y: i32,
    /// True for the Pyrovision screen (and other virtual/headless outputs).
    #[serde(rename = "virtual")]
    pub is_virtual: bool,
    /// Name the engine uses for this output when it differs from `connector`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_name: Option<String>,
    /// The monitor is asleep (Hyprland `dpmsStatus: false`). A deep-sleeping DP monitor can
    /// drop its link while its mode is still listed, so this counts as dark too (H-3).
    #[serde(default)]
    pub dpms_off: bool,
    /// Has the keyboard focus (Hyprland `focused`).
    #[serde(default)]
    pub focused: bool,
    /// The workspace it shows (Hyprland `activeWorkspace.id`, as text); empty when unknown.
    #[serde(default)]
    pub active_workspace: String,
}

/// A top-level application window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Window {
    /// Stable for the window's lifetime: `win:0x5c87599d35c0`.
    pub id: String,
    pub title: String,
    /// Window class / executable name, used as the `app` field.
    pub app: String,
    /// The application's own name ("Discord", "Claude Code"); empty when the platform
    /// layer couldn't tell, in which case the host tidies `app`.
    #[serde(default)]
    pub app_name: String,
    /// Connector of the monitor the window is on.
    pub monitor: String,
    /// Workspace name (Linux) or empty.
    pub workspace: String,
    pub pid: u32,
    pub fullscreen: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Platform handle used for thumbnails (Hyprland stableId).
    #[serde(default)]
    pub capture_handle: String,
}

/// Where a window was before we moved it onto the Pyrovision screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub monitor: String,
    pub workspace: String,
    pub fullscreen: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Placement {
    pub fn of(w: &Window) -> Self {
        Placement {
            monitor: w.monitor.clone(),
            workspace: w.workspace.clone(),
            fullscreen: w.fullscreen,
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
        }
    }
}

/// A mode for the virtual output.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
    /// Desktop scale (1, 1.5, 2: §2.7).
    #[serde(default = "one")]
    pub scale: f64,
    /// Where in the layout; `None` puts it right of the others ("auto-right").
    #[serde(default)]
    pub position: Option<(i32, i32)>,
}

fn one() -> f64 {
    1.0
}

impl Mode {
    /// At scale 1, right of the other outputs.
    pub fn new(width: u32, height: u32, refresh: u32) -> Self {
        Mode {
            width,
            height,
            refresh,
            scale: 1.0,
            position: None,
        }
    }

    /// Same size and refresh (scale and position aside).
    pub fn same_size(&self, other: &Mode) -> bool {
        (self.width, self.height, self.refresh) == (other.width, other.height, other.refresh)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Display,
    Program,
    /// v1.10: the device's own screen (the virtual desktop); its id is `screen`.
    Screen,
}

/// The id of the one `screen` source (link v1.10).
pub const SCREEN_SOURCE_ID: &str = "screen";

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceRef {
    pub kind: SourceKind,
    pub id: String,
}

// ---------------------------------------------------------------- apps

/// How the Host finds the window of an app it started. Patterns are case-insensitive
/// globs matched against the whole value (`*` is any text, `?` one character): `steam`,
/// `steam_app_*`, `*Big Picture*`. Both blank means "find it by program name, else the
/// first new window".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WindowRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// What to do when the app already has a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IfRunning {
    /// Stream the window that is there (never start a second copy).
    #[default]
    Reuse,
    /// Start it again and stream the new window.
    Launch,
}

/// What to do with the app's window when the stream ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnEnd {
    /// The app keeps running; its window goes back to the desktop.
    #[default]
    Leave,
    /// Ask the window to close (the app decides; nothing is killed).
    CloseWindow,
}

pub const DEFAULT_START_TIMEOUT_S: u32 = 30;

fn default_start_timeout() -> u32 {
    DEFAULT_START_TIMEOUT_S
}

/// An app the user added in the Host (stored in `host.json`). The command never leaves
/// the Host: the link only carries `id`, `name`, the state and the icon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppEntry {
    /// `app:` and 8 lowercase hex digits; assigned by the Host.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Split into words like a shell would (quotes, no expansion, no pipes).
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// Added to the user's session environment.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// File name of the icon in the Host's icon directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub window: WindowRule,
    #[serde(default = "default_start_timeout")]
    pub start_timeout_s: u32,
    #[serde(default)]
    pub if_running: IfRunning,
    #[serde(default)]
    pub on_end: OnEnd,
    /// Left out of `GET /v1/sources`.
    #[serde(default)]
    pub hidden: bool,
}

impl AppEntry {
    pub fn new(name: &str, command: &str) -> Self {
        AppEntry {
            id: String::new(),
            name: name.into(),
            command: command.into(),
            working_dir: None,
            env: BTreeMap::new(),
            icon: None,
            window: WindowRule::default(),
            start_timeout_s: DEFAULT_START_TIMEOUT_S,
            if_running: IfRunning::default(),
            on_end: OnEnd::default(),
            hidden: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppState {
    Stopped,
    /// A launch is waiting for the window.
    Starting,
    Running,
}

/// App entry as sent to the TV (`GET /v1/sources`): no command, arguments or paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppView {
    pub id: String,
    pub name: String,
    pub state: AppState,
    /// The program id of the app's window while it runs.
    pub program: Option<String>,
    /// `/v1/thumbnails/app/<id>`, or `null` when the app has no icon.
    pub icon: Option<String>,
}

/// What the desktop UI shows for an app: the entry plus its live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppDetail {
    #[serde(flatten)]
    pub view: AppView,
    pub entry: AppEntry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchState {
    Starting,
    Ready,
    Failed,
}

/// `launch` in `GET /v1/status` and the `launch` event: the last app launch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaunchStatus {
    pub app_id: String,
    pub name: String,
    pub state: LaunchState,
    /// Plain text for the user when `state` is `failed`.
    pub message: Option<String>,
    /// `message` as Pyrovision Host's own window words it, when that differs (the TV's
    /// sentence sends the user to Pyrovision Host). Never sent to devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_message: Option<String>,
    pub elapsed_s: u64,
}

/// Display entry as sent to the TV (`GET /v1/sources`) and the desktop UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayView {
    pub id: String,
    /// What the user sees: their own name, or "Monitor 1".
    pub name: String,
    /// The hardware, "LG UltraGear": the second line under the name.
    pub model: String,
    pub connector: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub active: bool,
    pub thumbnail: String,
}

/// Extra fields the desktop UI shows for a display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayDetail {
    #[serde(flatten)]
    pub view: DisplayView,
    /// "Monitor 1": what a rename resets to.
    pub default_name: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramView {
    pub id: String,
    /// The application's name: "Discord", "Claude Code".
    pub name: String,
    /// The window title, for telling two windows of one app apart.
    pub title: String,
    pub app: String,
    pub active: bool,
    pub thumbnail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramDetail {
    #[serde(flatten)]
    pub view: ProgramView,
    /// "On Pyrovision screen", "Workspace 3", ...
    pub meta: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenView {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
    pub presets: Vec<[u32; 2]>,
    /// v1.10: the stream shows this screen (the virtual desktop at the device's size); no
    /// display is `active` then.
    #[serde(default)]
    pub active: bool,
    /// v1.10: the mode the screen runs at now; `null` while it doesn't exist.
    #[serde(default)]
    pub mode: Option<ScreenMode>,
    /// v1.10: what the asking device gets: `match` (a screen at its own size), `fixed` or
    /// `monitor` (a real PC monitor).
    #[serde(default)]
    pub policy: String,
}

/// v1.10 `screen.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenMode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}

/// v1.10 `POST /v1/client/display`: the device's panel, the stream it chose and its own
/// "PC screen" setting (all optional). Informational: the screen itself follows the launch's
/// `mode=`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ClientDisplay {
    /// The panel's native size and its best refresh there.
    #[serde(default)]
    pub panel: Option<PanelMode>,
    #[serde(default)]
    pub hdr: Option<bool>,
    #[serde(default)]
    pub vrr: Option<bool>,
    /// The stream the device asked for at launch.
    #[serde(default)]
    pub stream: Option<StreamMode>,
    /// The device's own setting: `match` or `monitor` (it then launches with
    /// `virtualDisplay=0`).
    #[serde(default)]
    pub pc_screen: Option<String>,
    /// `monitors`: the device streams the desktop from real monitors only and never offers its
    /// display as a desktop (the Pyrovision TV app from 2026-11-02); its display is for
    /// programs, so its row shows only the size they open at. Absent: an older device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<String>,
}

/// `POST /v1/client/app` (link v1.12): the TV app's own version, so the Host can tell it
/// about a newer one (`status.update.tv`). Kept with the pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientApp {
    /// Android's `versionCode`: what decides "newer".
    #[serde(rename = "versionCode")]
    pub version_code: u64,
    /// Android's `versionName`, for the device's row.
    #[serde(rename = "versionName", default)]
    pub version_name: Option<String>,
    /// Link v1.19. `None` for an older app and for a value this Host doesn't know: a kind never
    /// costs the version report.
    #[serde(
        default,
        deserialize_with = "known_kind",
        skip_serializing_if = "Option::is_none"
    )]
    pub kind: Option<DeviceKind>,
}

/// What the device is: its row names the native resolution by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Tv,
    Phone,
    Tablet,
}

fn known_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<DeviceKind>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

impl ClientApp {
    /// `versionCode` 1 to 2100000000 (Android's limit); `versionName` at most 64 printable
    /// characters.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=2_100_000_000).contains(&self.version_code) {
            return Err("versionCode must be 1 to 2100000000".into());
        }
        if let Some(n) = &self.version_name {
            if n.chars().count() > 64 || n.chars().any(char::is_control) {
                return Err("versionName is at most 64 printable characters".into());
            }
        }
        Ok(())
    }
}

/// Link v1.12 `status.update`: a newer app for the asking device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusUpdate {
    pub tv: crate::update_check::TvUpdate,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PanelMode {
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StreamMode {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

impl ClientDisplay {
    /// Sizes 1 to 16384, rates finite and 1 to 1000, `pc_screen` `match` or `monitor`;
    /// `desktop` is `monitors` or ignored.
    pub fn validate(&self) -> Result<(), String> {
        let size = |k: &str, v: u32| {
            if (1..=16384).contains(&v) {
                Ok(())
            } else {
                Err(format!("{k} must be 1 to 16384"))
            }
        };
        let rate = |k: &str, v: f64| {
            if v.is_finite() && (1.0..=1000.0).contains(&v) {
                Ok(())
            } else {
                Err(format!("{k} must be 1 to 1000"))
            }
        };
        if let Some(p) = &self.panel {
            size("panel.width", p.width)?;
            size("panel.height", p.height)?;
            rate("panel.refresh", p.refresh)?;
        }
        if let Some(s) = &self.stream {
            size("stream.width", s.width)?;
            size("stream.height", s.height)?;
            rate("stream.fps", s.fps)?;
        }
        if !matches!(
            self.pc_screen.as_deref(),
            None | Some("match") | Some("monitor")
        ) {
            return Err("pc_screen must be \"match\" or \"monitor\"".into());
        }
        // `desktop`: an unknown value (a newer TV) is kept and ignored, never a 400 that would
        // lose the rest of the report
        if let Some(v) = self.desktop.as_deref().filter(|v| *v != "monitors") {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| crate::hlog!("{}", unknown_desktop_line(v)));
        }
        Ok(())
    }
}

/// The log line for an unknown `desktop` in `POST /v1/client/display`: its length only, as
/// the device may send any string there.
fn unknown_desktop_line(v: &str) -> String {
    format!(
        "pyrovision: client/display: an unknown desktop value ({} characters), ignored",
        v.chars().count()
    )
}

/// v1.11 `status.fullscreen_game` (Windows): a full-screen game in the foreground on a PC
/// monitor, so a TV can warn before a stream that turns that monitor off (warn, then
/// continue).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FullscreenGame {
    /// The program's executable name without `.exe` (`eldenring`); never the window title
    /// (browsers and video players are "busy" too, and titles change all the time).
    pub app: String,
    /// Exclusive full screen (`QUNS_RUNNING_D3D_FULL_SCREEN`), the riskier kind; false for a
    /// borderless window covering the monitor (`QUNS_BUSY`).
    pub exclusive: bool,
    /// A stream would turn that monitor off (the default "TV only" layout).
    pub screens_turn_off: bool,
}

/// v1.10 `status.screen`: whether the stream shows the device's own screen, its mode and
/// what the asking device gets (the same fields as `screen` in `GET /v1/sources`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ScreenStatus {
    pub active: bool,
    pub mode: Option<ScreenMode>,
    pub policy: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourcesView {
    pub displays: Vec<DisplayView>,
    pub programs: Vec<ProgramView>,
    /// v1.3: the apps the user added (not the hidden ones).
    #[serde(default)]
    pub apps: Vec<AppView>,
    pub screen: ScreenView,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineStatus {
    /// The Host can use the engine's API (kept for clients before v1.9: `state` says why
    /// it is false).
    pub running: bool,
    pub version: Option<String>,
    /// v1.9.
    #[serde(default)]
    pub state: EngineState,
}

/// v1.9 `engine.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EngineState {
    /// Its API answers the Host (`running` is true).
    Running,
    /// Its service is being started again: after a crash (the wait before the automatic
    /// restart included), a restart, or at login; or it runs again after an automatic
    /// restart and its API isn't up yet.
    Restarting,
    /// Its service is stopped or stopping.
    Stopped,
    /// It doesn't answer, or refuses the Host's key, and its service isn't known to be
    /// restarting or stopped.
    #[default]
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionStatus {
    pub client_name: String,
    pub app: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub bitrate_kbps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Latency {
    pub host_avg: f64,
    pub host_max: f64,
}

/// v1.7: one device's stream in `sessions` of `GET /v1/status` (several devices may watch
/// the same picture).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StreamSession {
    /// The paired device's name in the Host when the session is one of its devices, else
    /// the name the engine knows the client by.
    pub client_name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub bitrate_kbps: u32,
    /// This session's own host latency (engine release 9); `None` when unknown.
    pub host_latency_ms: Option<Latency>,
    /// The device's own latest `POST /v1/client/stats` report (last 5 s). On the link only
    /// the requesting device's own entry carries it.
    #[serde(default)]
    pub client: Option<ClientStats>,
    /// On the link: this entry is the requesting device's own stream.
    #[serde(default)]
    pub you: bool,
    /// The engine's client uuid, for "Disconnect" in the desktop window; never sent on the
    /// link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_uuid: Option<String>,
    /// The link device this session belongs to, when known (Host-internal).
    #[serde(skip)]
    pub device_id: Option<String>,
    /// The client's address as the engine sees it (Host-internal).
    #[serde(skip)]
    pub address: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthLevel {
    Good,
    Fair,
    Poor,
    Unknown,
}

impl HealthLevel {
    /// Green < 5 ms, amber < 10 ms, red otherwise (requirements §2.4 item 2).
    pub fn from_host_avg(avg: Option<f64>) -> Self {
        match avg {
            None => HealthLevel::Unknown,
            Some(ms) if ms < 5.0 => HealthLevel::Good,
            Some(ms) if ms < 10.0 => HealthLevel::Fair,
            Some(_) => HealthLevel::Poor,
        }
    }
}

/// A TV's stream numbers (`POST /v1/client/stats`), each `None` when unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ClientStats {
    #[serde(default)]
    pub network_ms: Option<f64>,
    #[serde(default)]
    pub network_var_ms: Option<f64>,
    #[serde(default)]
    pub decode_ms: Option<f64>,
    #[serde(default)]
    pub frames_dropped_pct: Option<f64>,
    #[serde(default)]
    pub bitrate_kbps: Option<f64>,
    // v1.5 (all optional)
    #[serde(default)]
    pub received_fps: Option<f64>,
    #[serde(default)]
    pub rendered_fps: Option<f64>,
    /// The TV's decoder name, at most 128 characters.
    #[serde(default)]
    pub decoder: Option<String>,
    /// Key frames since the stream started.
    #[serde(default)]
    pub idr_count: Option<u64>,
    /// Wi-Fi signal in dBm, -127..=0; `None` when wired or unknown.
    #[serde(default)]
    pub wifi_rssi_dbm: Option<f64>,
    /// Moonlight's frame pacing value (`latency`, `balanced`, ...), at most 32 characters.
    #[serde(default)]
    pub pacing: Option<String>,
    #[serde(default)]
    pub display_hz: Option<f64>,
    /// `live`, `reconnect` or `fixed`, at most 32 characters.
    #[serde(default)]
    pub bitrate_control: Option<String>,
}

impl ClientStats {
    pub const DECODER_MAX: usize = 128;
    pub const LABEL_MAX: usize = 32;

    /// Every number present must be finite and not negative (RSSI: -127..=0); strings are
    /// bounded and free of control characters.
    pub fn validate(&self) -> Result<(), String> {
        for (k, v) in [
            ("network_ms", self.network_ms),
            ("network_var_ms", self.network_var_ms),
            ("decode_ms", self.decode_ms),
            ("frames_dropped_pct", self.frames_dropped_pct),
            ("bitrate_kbps", self.bitrate_kbps),
            ("received_fps", self.received_fps),
            ("rendered_fps", self.rendered_fps),
            ("display_hz", self.display_hz),
        ] {
            if let Some(v) = v {
                if !v.is_finite() || v < 0.0 {
                    return Err(format!("{k} must be a number >= 0"));
                }
            }
        }
        if let Some(v) = self.wifi_rssi_dbm {
            if !v.is_finite() || !(-127.0..=0.0).contains(&v) {
                return Err("wifi_rssi_dbm must be a number from -127 to 0".into());
            }
        }
        for (k, v, max) in [
            ("decoder", &self.decoder, Self::DECODER_MAX),
            ("pacing", &self.pacing, Self::LABEL_MAX),
            ("bitrate_control", &self.bitrate_control, Self::LABEL_MAX),
        ] {
            if let Some(s) = v {
                if s.chars().count() > max || s.chars().any(char::is_control) {
                    return Err(format!("{k} must be text of at most {max} characters"));
                }
            }
        }
        Ok(())
    }
}

/// `client` in `GET /v1/status`: the latest TV report and who sent it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientStatus {
    pub device_name: String,
    #[serde(flatten)]
    pub stats: ClientStats,
}

/// A device's last "Test my network" result (`POST /v1/client/network`, v1.8): how fast the
/// engine's probe packets reached it. Kept with the paired device and shown on its row.
/// Unknown fields are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkTest {
    /// `ethernet`, `wifi` or `other`.
    pub transport: String,
    /// What the link carried, Mbps; a lower bound when `at_least`.
    pub link_mbps: u32,
    /// The highest step that arrived clean (0: not even the first).
    #[serde(default)]
    pub clean_mbps: u32,
    /// Every step arrived clean (or the PC ran out first): the link may carry more.
    #[serde(default)]
    pub at_least: bool,
    /// The PC could not send the last step itself.
    #[serde(default)]
    pub host_limited: bool,
    /// The device's reading: `fine`, `slow_hub` (Ethernet at 120-250 Mbps, e.g. a USB-C hub
    /// on USB 2.0) or `slow_100` (a 100 Mbps adapter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// Unix seconds, by the device's clock.
    pub tested_at: u64,
    #[serde(default)]
    pub steps: Vec<NetworkStep>,
}

/// One rate a network test tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkStep {
    pub offered_mbps: u32,
    /// `clean`, `limited`, `host_limited` or `no_data`.
    pub outcome: String,
    #[serde(default)]
    pub received_mbps: f64,
    #[serde(default)]
    pub loss_pct: f64,
    #[serde(default)]
    pub growth_ms: f64,
    #[serde(default)]
    pub received: u64,
    #[serde(default)]
    pub sent: u64,
}

impl NetworkTest {
    pub const MAX_MBPS: u32 = 100_000;
    pub const MAX_STEPS: usize = 8;
    const TRANSPORTS: [&'static str; 3] = ["ethernet", "wifi", "other"];
    const VERDICTS: [&'static str; 3] = ["fine", "slow_hub", "slow_100"];
    const OUTCOMES: [&'static str; 4] = ["clean", "limited", "host_limited", "no_data"];

    /// Known words only, rates 1..=100000 Mbps, at most 8 steps, numbers finite and not
    /// negative (loss at most 100 %).
    pub fn validate(&self) -> Result<(), String> {
        if !Self::TRANSPORTS.contains(&self.transport.as_str()) {
            return Err("transport must be ethernet, wifi or other".into());
        }
        if self.link_mbps == 0 || self.link_mbps > Self::MAX_MBPS {
            return Err(format!("link_mbps must be 1 to {}", Self::MAX_MBPS));
        }
        if self.clean_mbps > Self::MAX_MBPS {
            return Err(format!("clean_mbps must be at most {}", Self::MAX_MBPS));
        }
        if let Some(v) = &self.verdict {
            if !Self::VERDICTS.contains(&v.as_str()) {
                return Err("verdict must be fine, slow_hub or slow_100".into());
            }
        }
        if self.tested_at == 0 {
            return Err("tested_at must be a time".into());
        }
        if self.steps.len() > Self::MAX_STEPS {
            return Err(format!("at most {} steps", Self::MAX_STEPS));
        }
        for s in &self.steps {
            if s.offered_mbps == 0 || s.offered_mbps > Self::MAX_MBPS {
                return Err(format!("offered_mbps must be 1 to {}", Self::MAX_MBPS));
            }
            if !Self::OUTCOMES.contains(&s.outcome.as_str()) {
                return Err("outcome must be clean, limited, host_limited or no_data".into());
            }
            for (k, v) in [
                ("received_mbps", s.received_mbps),
                ("growth_ms", s.growth_ms),
            ] {
                if !v.is_finite() || v < 0.0 {
                    return Err(format!("{k} must be a number >= 0"));
                }
            }
            if !s.loss_pct.is_finite() || !(0.0..=100.0).contains(&s.loss_pct) {
                return Err("loss_pct must be a number from 0 to 100".into());
            }
        }
        Ok(())
    }
}

/// Body of `GET /v1/status` and of the `status` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub streaming: bool,
    pub engine: EngineStatus,
    pub source: Option<SourceRef>,
    pub session: Option<SessionStatus>,
    pub latency_ms: Option<Latency>,
    /// v1.1: the TV's latest stream numbers (`null` when none in the last 5 s).
    #[serde(default)]
    pub client: Option<ClientStatus>,
    /// v1.3: the last app launch, for 30 s after it finished.
    #[serde(default)]
    pub launch: Option<LaunchStatus>,
    pub health: HealthLevel,
    /// v1.7: every device streaming now (empty when not streaming).
    #[serde(default)]
    pub sessions: Vec<StreamSession>,
    /// v1.10: the device's own screen (the virtual desktop).
    #[serde(default)]
    pub screen: Option<ScreenStatus>,
    /// v1.11 (Windows): a full-screen game on a PC monitor; left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_game: Option<FullscreenGame>,
    /// v1.12: a newer TV app than the asking device runs; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<StatusUpdate>,
    /// v1.12 (2026-11-02): the engine makes the device's display itself (Windows): a stream
    /// launched with `virtualDisplay=0` has none, so a TV reconnects to show a program. Left out
    /// when false (Linux).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engine_makes_screen: bool,
}

impl Status {
    pub fn offline() -> Self {
        Status {
            streaming: false,
            engine: EngineStatus {
                running: false,
                version: None,
                state: EngineState::Unreachable,
            },
            source: None,
            session: None,
            latency_ms: None,
            client: None,
            launch: None,
            health: HealthLevel::Unknown,
            sessions: Vec::new(),
            screen: None,
            fullscreen_game: None,
            update: None,
            engine_makes_screen: false,
        }
    }

    /// Who is watching, for the window and the tray: "Fire TV", "Fire TV and Phone",
    /// "Fire TV, Phone and Tablet"; `None` when no session has a name.
    pub fn streaming_to(&self) -> Option<String> {
        let names: Vec<&str> = if self.sessions.is_empty() {
            self.session
                .iter()
                .map(|s| s.client_name.as_str())
                .collect()
        } else {
            self.sessions
                .iter()
                .map(|s| s.client_name.as_str())
                .collect()
        };
        let names: Vec<&str> = names
            .into_iter()
            .map(|n| if n.is_empty() { "a device" } else { n })
            .collect();
        match names.as_slice() {
            [] => None,
            [one] => Some((*one).to_string()),
            [rest @ .., last] => Some(format!("{} and {}", rest.join(", "), last)),
        }
    }

    /// The index in `sessions` of the stream of the link device `device_id` (whose request
    /// came from `peer`): the session the Host matched to the device's engine client. A
    /// device without a known engine client (`known_client` false: paired before v1.4 and
    /// not through the link's PIN relay, or an engine before release 9 that names no
    /// clients) falls back to the only session from its address that no other device owns,
    /// else to the only session when no device owns it.
    pub fn own_session(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        known_client: bool,
    ) -> Option<usize> {
        if let Some(i) = self
            .sessions
            .iter()
            .position(|s| s.device_id.as_deref() == Some(device_id))
        {
            return Some(i);
        }
        if known_client && self.sessions.iter().any(|s| s.client_uuid.is_some()) {
            // Its engine client isn't streaming: none of these is its stream
            return None;
        }
        if let Some(ip) = peer {
            let ip = ip.to_canonical().to_string();
            let from_peer: Vec<usize> = self
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| s.device_id.is_none() && !s.address.is_empty() && s.address == ip)
                .map(|(i, _)| i)
                .collect();
            if from_peer.len() == 1 {
                return Some(from_peer[0]);
            }
            if from_peer.len() > 1 {
                return None;
            }
        }
        match self.sessions.as_slice() {
            [only] if only.device_id.is_none() => Some(0),
            _ => None,
        }
    }

    /// The status as the link device `device_id` sees it (link v1.7): `session`,
    /// `latency_ms` and `health` describe the device's own stream, so its latency budget
    /// never uses another device's numbers, and `you` marks it in `sessions`. A device whose
    /// stream can't be told apart while several stream gets no `latency_ms` (the TV then
    /// uses the latency in its own frame headers). `client` is the device's own latest
    /// report (`own`), never another device's. Engine client uuids are left out.
    pub fn for_device(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        known_client: bool,
        own: Option<ClientStatus>,
    ) -> Status {
        let mut out = self.clone();
        if let Some(l) = out.launch.as_mut() {
            l.window_message = None;
        }
        let mine = self.own_session(device_id, peer, known_client);
        for (i, s) in out.sessions.iter_mut().enumerate() {
            s.you = Some(i) == mine;
            s.client_uuid = None;
            s.client = if s.you {
                own.as_ref().map(|c| c.stats.clone())
            } else {
                None
            };
        }
        if !out.streaming {
            return out;
        }
        out.client = own;
        match mine {
            Some(i) => {
                let mine = &out.sessions[i];
                if let Some(sess) = out.session.as_mut() {
                    sess.client_name = mine.client_name.clone();
                    sess.width = mine.width;
                    sess.height = mine.height;
                    sess.fps = mine.fps;
                    sess.codec = mine.codec.clone();
                    sess.bitrate_kbps = mine.bitrate_kbps;
                }
                out.latency_ms = mine.host_latency_ms.clone();
            }
            None => {
                if !out.sessions.is_empty() {
                    out.latency_ms = None;
                }
            }
        }
        out.health = HealthLevel::from_host_avg(out.latency_ms.as_ref().map(|l| l.host_avg));
        out
    }
}

/// Events fanned out to the link WebSocket clients and the desktop UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The source list changed.
    Sources,
    Status(Box<Status>),
    SourceChanged {
        source: SourceRef,
        live: bool,
    },
    /// An app launch started, finished or failed (v1.3).
    Launch(LaunchStatus),
    /// A paired device was removed.
    Unpaired {
        device_id: String,
    },
    /// Pending pairing requests or paired devices changed (desktop UI only).
    Pairing,
    /// Settings, profiles or health changed (desktop UI only).
    Config,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_desktop_is_logged_by_its_length_only() {
        // A made-up value, never a real secret
        let line = unknown_desktop_line("SECRET-DESKTOP-55");
        assert!(!line.contains("SECRET"), "{line}");
        assert!(line.contains("(17 characters)"), "{line}");
    }
}
