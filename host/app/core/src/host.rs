//! The host service: sources (displays, programs, the Pyrovision screen), switching
//! with auto stream refresh, status, pairing, profiles, settings and health.
//! The link server and the desktop UI are thin layers over this.

use crate::apps;
use crate::engine::{
    EngineClient, EngineClientCert, EngineDisplay, EngineIdentity, EnginePairing, EngineSession,
    EngineSessionInfo, EngineStats, Rechecks,
};
use crate::error::{Code, Error, Result};
use crate::health::{self, CheckState, HealthCheck};
use crate::leftovers;
use crate::link_identity::{self, LinkIdentity, Loaded};
use crate::model::*;
use crate::names;
use crate::pairing::{cert_sha256, NewRequest, Pairing, PendingRequest, PollStatus};
use crate::platform::command;
use crate::platform::win_firewall::MDNS_PORT;
use crate::platform::{
    required_ports, FirewallReport, Platform, PortRule, Proto, ServicePhase, ServiceRunState,
    SCREEN_NAME,
};
use crate::session_log::{self, Outcome, SessionRecord, SessionTracker};
use crate::store::{
    DeviceScreen, DisplaySettings, HostConfig, PairedDevice, Profile, ScreenSettings, Store,
    StreamScreen,
};
use crate::updates::{self, InstallResult, InstallerStatus, PackageFile, UpdateSet};
use crate::util::{ct_eq, encode_segment, now_unix, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// Which TVs' pairing requests reached host.log in the last minute (`pairing::RequestLog`).
static PAIR_REQUEST_LOG: std::sync::LazyLock<Mutex<crate::pairing::RequestLog>> =
    std::sync::LazyLock::new(Default::default);

// The user's own apps: started on request, their window matched and handed to the program
// streaming below. A child module, so it shares this one's state.
#[path = "host_apps.rs"]
mod app_launch;
pub use app_launch::{
    launch_failed_reason, launch_failed_text, test_failed_text, AppSelect, AppTest,
};

// The device's own screen, likewise.
#[path = "host_vdisplay.rs"]
mod vd_screen;

// The desk/TV pointer shortcut, likewise.
#[path = "host_screen_input.rs"]
mod screen_input;

// The automatic update check (crate::update_check), likewise.
#[path = "host_update_check.rs"]
mod update_watch;
pub use update_watch::{InstallView, UpdateCheckView};
#[path = "host_drivers.rs"]
mod drivers;
use drivers::CHANGE_RUNS;
pub use drivers::{DriverSwitch, DriverView, SwitchEnd};
// What the Host writes, by name (the Windows uninstaller deletes these: hooks.nsh; the
// test in platform/win_engine.rs checks it)
#[cfg(test)]
pub(crate) use app_launch::ICON_DIR;
#[cfg(test)]
pub(crate) use update_watch::{SAVED_MANIFEST, SAVED_SIGNATURE};
#[cfg(test)]
pub(crate) use vd_screen::DESKTOP_SINCE_FILE;

/// The link API minor version `/v1/hello` sends (docs/link-api.md "Versions"); it moves with
/// `x-link-minor` in link-schema/link-api.schema.json (tests/link_contract.rs checks it).
pub const LINK_MINOR: u32 = 19;
pub const SCREEN_PRESETS: [[u32; 2]; 4] = [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]];
pub const FPS_CHOICES: [u32; 3] = [30, 60, 120];
pub const THUMB_MAX_WIDTH: u32 = 480;
/// A thumbnail isn't captured again sooner than this, for the window or a TV alike.
const THUMB_MAX_AGE: Duration = Duration::from_secs(10);
/// Thumbnail captures running at once.
const THUMB_CAPTURES: usize = 2;
/// How long a failed thumbnail capture isn't tried again.
const THUMB_FAIL_BACKOFF: Duration = Duration::from_secs(10);
/// While the engine's API doesn't answer (not during a start or restart the Host asked for),
/// status checks keep their rate for this many in a row, then the wait doubles at each one up
/// to [`ENGINE_DOWN_POLL_MAX`]. A Host whose engine was gone burned 3 h of CPU in 13 h
/// (backlog, 11-09). Only while nothing watches: a stream, the window or a TV's link socket
/// keeps the normal rate ([`next_down_ticks`]), and a watcher that comes or a restart the
/// Host starts polls at once.
const ENGINE_DOWN_FAST_TICKS: u32 = 3;
pub const ENGINE_DOWN_POLL_MAX: Duration = Duration::from_secs(30);

/// The count of status checks in a row the engine didn't answer, after one more check.
/// Only an idle Host backs off: while something watches (a stream, the window, a TV on the
/// link) the count stays at 0, so the normal rate holds and an engine that comes back shows
/// at once (review 2026-11-26).
pub fn next_down_ticks(down_ticks: u32, engine_down: bool, watched: bool) -> u32 {
    if engine_down && !watched {
        down_ticks.saturating_add(1)
    } else {
        0
    }
}

/// The wait before the next status check after `down_ticks` checks in a row the engine
/// didn't answer, from the normal `period`.
pub fn engine_down_period(period: Duration, down_ticks: u32) -> Duration {
    if down_ticks <= ENGINE_DOWN_FAST_TICKS {
        return period;
    }
    let shift = (down_ticks - ENGINE_DOWN_FAST_TICKS).min(16);
    period
        .saturating_mul(1 << shift)
        .min(ENGINE_DOWN_POLL_MAX.max(period))
}

/// How long Restore displays waits for the stream to end before going on without that.
const RESTORE_QUIT_BUDGET: Duration = Duration::from_secs(10);
/// The engine log lines the window shows; the most `GET /api/logs?tail=` takes.
const LOG_VIEW_LINES: usize = 10_000;
const PIN_POLL: Duration = Duration::from_millis(250);
/// What a waiting device is called when it gives no name of its own.
const MOONLIGHT_NAME: &str = "Device";
/// The name Moonlight sends for every device and what engines before patch 0067 named a client
/// with that or no name: they tell people nothing, carry an upstream name nobody may see
/// (consolidation rule), and a stored one is the client's for good.
const MOONLIGHT_STOCK_NAMES: [&str; 3] = ["roth", "Legacy Moonlight Client", "Moonlight Client"];
/// The longest client name the engine takes.
const MOONLIGHT_NAME_MAX: usize = 128;
/// How long `POST /v1/moonlight/pin` waits for a pairing with the TV's certificate that
/// wasn't pending yet when the PIN arrived, before taking an older one.
const PIN_FRESH_GRACE: Duration = Duration::from_millis(2000);
/// A refused relayed PIN is kept as long as the engine keeps the pending pairing.
pub const PIN_REFUSAL_KEPT: Duration = Duration::from_secs(600);
const PIN_REFUSALS_MAX: usize = 8;
/// A device's refusals raise the window at most once in this time: a token holder can't
/// flash it every few seconds.
const PIN_REFUSAL_NOTICE_GAP: Duration = Duration::from_secs(60);
/// A paired device's last address keeps the link's places for paired devices
/// ([`Host::is_paired_address`]) until the device was unseen this long (seconds): by then
/// the router may have given the address to another device.
pub const PAIRED_ADDRESS_KEPT: u64 = 7 * 24 * 3600;
/// What Quit does about the engine ([`Host::end_streams_before_quit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitStop {
    /// Stop it (the setting is on, and no stream would get the approval prompt).
    Stop,
    /// Leave it running (the setting is off, or what streams can't be told).
    Skip,
}

/// How long a new link token from `POST /v1/link/upgrade` waits for its first use; then the
/// old token alone stays valid (design link-encryption.md §6).
pub const UPGRADE_TOKEN_TTL: Duration = Duration::from_secs(600);
/// New link tokens one device may get in an [`UPGRADE_WINDOW`]: the TV's three recoveries
/// back to back and one forced move (`LinkMove`). A repeat that answers the pending token
/// costs nothing.
pub const UPGRADES_PER_WINDOW: usize = 4;
pub const UPGRADE_WINDOW: Duration = Duration::from_secs(300);

/// Which live TLS connections must close ([`Host::link_cuts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkCut {
    /// The link identity changed: every connection made under the old key.
    All,
    /// A device was unpaired: the connections with this client certificate.
    Cert([u8; 32]),
}

/// A new link token waiting for its first use. Memory only: a restart drops it and the old
/// token stays valid.
struct PendingToken {
    /// The `token_sha256` it was issued against: the swap happens only if it is still the
    /// device's (an unpair or a new pairing meanwhile cancels it).
    old_sha256: String,
    token: String,
    sha256: String,
    cert: [u8; 32],
    issued: Instant,
}

/// Link upgrades: pending tokens and the times new ones were issued, by device id.
#[derive(Default)]
struct Moves {
    pending: HashMap<String, PendingToken>,
    issued: HashMap<String, Vec<Instant>>,
}

/// An encrypted device's token on plain HTTP (`403 tls_required`).
const TLS_REQUIRED: &str = "This TV uses the encrypted link. Update Pyrovision on the TV.";
/// A device's token over TLS with another client certificate (`403 wrong_client`).
const WRONG_CLIENT: &str = "This isn't the TV this PC paired with. Pair the TV again.";

/// Whether `d`'s token may be used on this connection (`cert`: `None` on plain HTTP, else the
/// TLS client certificate's hash, if any). An encrypted device needs TLS with its own
/// certificate; a plain device whose certificate the Host knows can't use another over TLS.
fn link_allowed(d: &PairedDevice, cert: Option<&Option<String>>) -> Result<()> {
    match cert {
        None if d.link_tls => Err(Error::new(Code::TlsRequired, TLS_REQUIRED)),
        None => Ok(()),
        Some(c) => {
            let same = match (&d.client_cert_sha256, c) {
                (Some(want), Some(got)) => ct_eq(want.as_bytes(), got.as_bytes()),
                (Some(_), None) => false,
                (None, _) => !d.link_tls,
            };
            if same {
                Ok(())
            } else {
                Err(Error::new(Code::WrongClient, WRONG_CLIENT))
            }
        }
    }
}

/// A plain pairing for a device whose link is encrypted (`403 tls_required`).
const PLAIN_FOR_ENCRYPTED: &str =
    "This TV pairs over the encrypted link. Update Pyrovision on the TV.";
/// Why an action that asks for approval (Windows' UAC) waits while something streams.
const APPROVAL_ON_STREAM: &str =
    "Windows asks for approval on the device that's streaming. End the stream first.";
const STREAM_DIDNT_END: &str = "The stream is still ending. Try again in a moment.";
/// Remove Pyrovision, when an engine start or fix that was already running didn't end.
const START_STILL_RUNNING: &str = "A start or fix is still running. Try again in a moment.";
/// An engine start, restart, fix, update or login switch once Remove Pyrovision began.
const REMOVING: &str =
    "Pyrovision is being removed, so its service stays stopped. Quit Pyrovision Host.";
/// Quit with "stop the engine" on, when the stream didn't end (Windows).
const QUIT_STREAM_ON: &str =
    "The stream didn't end, so Pyrovision Engine keeps running. End the stream, then quit again.";
/// Between the engine's log and the display helper's in Health's log (Windows).
const DISPLAY_HELPER_LOG_HEADING: &str = "\n\n== Display helper ==\n";
/// How long [`Host::end_stream_for_approval`] waits for the engine to say no stream is left.
const APPROVAL_STREAM_END_WAIT: Duration = Duration::from_secs(10);

/// A cached JPEG and when it was taken.
type Thumb = (Instant, Arc<Vec<u8>>);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::internal(e.to_string()))?
}

/// Remove Pyrovision's first step: each desktop setting the Host changed goes back
/// ([`leftovers::Leftovers::session`]), one result each.
fn put_back_session(engine: &dyn crate::platform::EngineService) -> Vec<leftovers::Removed> {
    let removed = |id: &str, r: Result<()>| {
        if let Err(e) = &r {
            e.log_detail("removal: putting a desktop setting back");
        }
        leftovers::Removed {
            id: id.to_string(),
            path: None,
            ok: r.is_ok(),
            reason: r.err().map(|e| e.message),
            changed: false,
            command: None,
        }
    };
    match engine.put_back_session() {
        Ok(done) => done.into_iter().map(|(id, r)| removed(id, r)).collect(),
        Err(e) => vec![removed("session", Err(e))],
    }
}

/// Tunables; tests shorten the timings.
#[derive(Debug, Clone)]
pub struct HostOptions {
    /// How long a switch may take to show up as live (auto stream refresh).
    pub confirm_timeout: Duration,
    pub confirm_poll: Duration,
    /// Status poll while the app runs.
    pub status_interval: Duration,
    /// Source list poll.
    pub sources_interval: Duration,
    /// How long `POST /v1/moonlight/pin` waits for the engine to list a pending pairing.
    pub moonlight_pin_wait: Duration,
    /// How long a TV's `POST /v1/client/stats` report counts as current.
    pub client_stats_ttl: Duration,
    /// The engine's API over plain HTTP (tests: the mock engine has no certificate).
    pub engine_plain_http: bool,
    /// How long the engine client keeps its answers to who holds the port.
    pub engine_rechecks: Rechecks,
    /// How often an app launch looks for the app's window.
    pub launch_poll: Duration,
    /// After the app's window first shows up, how long to keep looking before choosing the
    /// biggest match (an app often opens a small window before its main one).
    pub launch_settle: Duration,
    /// Status and source polls when nothing is watching: no stream, the window hidden, no TV
    /// with the link open and no link request for `idle_after`.
    pub idle_status_interval: Duration,
    pub idle_sources_interval: Duration,
    pub idle_after: Duration,
    /// The root auto-installer's directory (`inbox/`, `status.json`).
    pub installer_dir: PathBuf,
    /// How long an update waits for the installer's answer (pacman may wait for its lock).
    pub update_timeout: Duration,
    pub update_poll: Duration,
    /// How long an update scan reuses the installed package versions (the UI shows the ones
    /// last read: at start, on Settings open and after engine actions).
    pub engine_info_ttl: Duration,
    /// How long the firewall fix runs the report Health showed; an older one is checked
    /// again first.
    pub firewall_report_ttl: Duration,
    /// Where `sessions.jsonl` goes (`store::state_dir`); `None` keeps no session log.
    pub state_dir: Option<PathBuf>,
    /// After the Host starts or restarts the engine itself, `engine.state` says
    /// `restarting` while the API doesn't answer, for at most this long. The engine's web
    /// UI answers about 0.4 s after systemd starts it on the dev PC (journal, 2026-10-24);
    /// 30 s leaves room for a slow stop, a slower PC and login.
    pub engine_restart_grace: Duration,
    /// Answers in this first stretch after such a restart don't end it: the old engine may
    /// still answer for a moment after an API restart (`/api/restart`).
    pub engine_restart_settle: Duration,
    /// A crash loop: once the API hasn't answered for this long, a service systemd keeps
    /// restarting (the wait between tries grows to 5 minutes) is `unreachable`, not
    /// `restarting`.
    pub engine_loop_limit: Duration,
    /// Before the Pyrovision screen is created with a monitor dark or asleep: how long to
    /// wait after waking the displays for every monitor to report DPMS on and a mode, and
    /// how often to look (§2.8 guard 3).
    pub wake_wait: Duration,
    pub wake_poll: Duration,
    /// After a wake, how long the monitors must stay up (every one lit, the same connectors
    /// as before the wake, on every poll) before anything is created: a Deep-Sleep DP
    /// monitor can vanish from the list for a moment while it reconnects.
    pub wake_settle: Duration,
    /// After the screen appears: how long to watch the physical monitors (any losing its
    /// picture removes it again) and how often (§2.8 guard 4).
    pub screen_watch: Duration,
    pub screen_watch_poll: Duration,
    /// A screen without a stream is put back after this (§2.9: a prepare whose stream never
    /// came, the engine gone, no `display release` from the engine). Longer than the
    /// engine's own hold after a dropped session (15 s, patch 0123; owner 2026-11-09), so a
    /// TV reconnecting after a drop finds its screen, workspace and programs as they were.
    /// Keep it above the engine's longest hold plus one status poll. Also the Windows
    /// plain-Desktop quit after a disconnect and the retry after a failed restore.
    pub screen_grace: Duration,
    /// Windows: how long a program picked with no stream waits for the stream of the device
    /// that picked it. A TV starts its stream within seconds of the answer (it waits 8 s for
    /// one at most), but its launch request has no time limit; a program picked on the PC
    /// also waits for its user to start the stream on the TV.
    pub stage_ttl: Duration,
    /// Windows: how long a staged program's stream may run before the engine's display is
    /// listed. The engine gives a driver restart 5 s and a display that isn't active yet
    /// 10 s; later than that the program would interrupt what the user does by then.
    pub stage_display_wait: Duration,
    /// At the final stream end, after programs went home: how long to wait before the screen
    /// is removed (game-screen-resize-crash.md §3 item 5: an X11 game still binding the
    /// output when it goes can take Xwayland down, Hyprland #15635).
    pub screen_remove_delay: Duration,
    /// While the desk/TV shortcut belongs, how often to check it is still registered (a
    /// Hyprland reload drops it).
    pub shortcut_check: Duration,
    /// The update manifest's URL (`update_check::manifest_url`: the constant, or in debug
    /// builds `PYROVISION_UPDATE_MANIFEST_URL`); tests point it at a local server.
    pub update_manifest_url: String,
    /// The update signing public key (`update_check::PUBLIC_KEY`); tests use a test key.
    pub update_public_key: String,
    /// The start check waits a random time in this range (the PC's first minutes are
    /// busy, and Hosts started together don't all ask at once).
    pub update_startup_delay: (Duration, Duration),
    /// Each of the check's two requests gives up after this.
    pub update_fetch_timeout: Duration,
    /// After a first refusal that may be the CDN serving the manifest and its signature out
    /// of step, look again this much later (once).
    pub update_retry_after: Duration,
    /// How long Remove Pyrovision waits for engine starts, restarts and fixes already
    /// running before it gives up (removing nothing).
    pub removal_drain_wait: Duration,
    /// How long a pairing or status op on `pyrovision-headless`'s socket may take before the
    /// CLI is told it took too long ([`crate::vdisplay::PAIR_BUDGET`]; tests set less).
    pub pair_op_budget: Duration,
    /// Pairing v2's reveal budget window ([`crate::pairing::REVEAL_WINDOW`]).
    pub reveal_window: Duration,
    /// How long a pairing v2 request waits for its nonce ([`crate::pairing::NONCE_DEADLINE`]).
    pub nonce_deadline: Duration,
    /// How long a new link token waits for its first use ([`UPGRADE_TOKEN_TTL`]).
    pub upgrade_token_ttl: Duration,
    /// The window [`UPGRADES_PER_WINDOW`] counts in ([`UPGRADE_WINDOW`]).
    pub upgrade_window: Duration,
    /// Tests: the clock (unix seconds) signing times are compared with; `None` is this PC's.
    pub update_clock: Option<u64>,
    /// With a signed release list loaded, still install a picked package it doesn't list (a
    /// developer's own build). Off unless `PYROVISION_ALLOW_UNLISTED_PACKAGES=1` is in the
    /// Host's environment; never set over the link.
    pub allow_unlisted_packages: bool,
    /// Settings › Updates' install button (Windows, release plan R2.58): the update client's
    /// check and the elevated install. `None` on Linux; tests give a fake.
    pub update_button: Option<std::sync::Arc<dyn crate::release_update::UpdateButton>>,
    /// The driver rows' elevated change (Windows). `None` on Linux; tests give a fake.
    pub driver_switch: Option<std::sync::Arc<dyn DriverSwitch>>,
}

/// The environment variable that sets [`HostOptions::allow_unlisted_packages`].
pub const ALLOW_UNLISTED_ENV: &str = "PYROVISION_ALLOW_UNLISTED_PACKAGES";

impl Default for HostOptions {
    fn default() -> Self {
        HostOptions {
            confirm_timeout: Duration::from_secs(3),
            confirm_poll: Duration::from_millis(100),
            status_interval: Duration::from_secs(1),
            sources_interval: Duration::from_secs(2),
            moonlight_pin_wait: Duration::from_secs(5),
            client_stats_ttl: Duration::from_secs(5),
            engine_plain_http: false,
            engine_rechecks: Rechecks::default(),
            launch_poll: Duration::from_millis(250),
            launch_settle: Duration::from_millis(1500),
            idle_status_interval: Duration::from_secs(5),
            idle_sources_interval: Duration::from_secs(10),
            idle_after: Duration::from_secs(30),
            installer_dir: updates::installer_dir(),
            update_timeout: Duration::from_secs(15 * 60),
            update_poll: Duration::from_secs(1),
            engine_info_ttl: Duration::from_secs(10),
            firewall_report_ttl: Duration::from_secs(5 * 60),
            state_dir: Some(crate::store::state_dir()),
            engine_restart_grace: Duration::from_secs(30),
            engine_restart_settle: Duration::from_secs(2),
            engine_loop_limit: Duration::from_secs(120),
            wake_wait: Duration::from_secs(3),
            wake_poll: Duration::from_millis(100),
            wake_settle: Duration::from_secs(1),
            screen_watch: Duration::from_secs(7),
            screen_watch_poll: Duration::from_millis(500),
            screen_grace: Duration::from_secs(20),
            stage_ttl: Duration::from_secs(120),
            stage_display_wait: Duration::from_secs(15),
            screen_remove_delay: Duration::from_secs(1),
            shortcut_check: Duration::from_secs(5),
            update_manifest_url: crate::update_check::manifest_url(),
            update_public_key: crate::update_check::PUBLIC_KEY.to_string(),
            update_startup_delay: (Duration::from_secs(60), Duration::from_secs(600)),
            update_fetch_timeout: Duration::from_secs(20),
            update_retry_after: Duration::from_secs(3600),
            removal_drain_wait: Duration::from_secs(30),
            pair_op_budget: crate::vdisplay::PAIR_BUDGET,
            reveal_window: crate::pairing::REVEAL_WINDOW,
            nonce_deadline: crate::pairing::NONCE_DEADLINE,
            upgrade_token_ttl: UPGRADE_TOKEN_TTL,
            upgrade_window: UPGRADE_WINDOW,
            update_clock: None,
            allow_unlisted_packages: std::env::var_os(ALLOW_UNLISTED_ENV).is_some_and(|v| v == "1"),
            update_button: crate::release_update::default_button(Some(crate::store::state_dir())),
            driver_switch: drivers::default_switch(),
        }
    }
}

/// [`Runtime::foreground_owed`]: what `foreground_launched` needs to try again.
struct ForegroundOwed {
    app_name: String,
    window_id: String,
    pid: u32,
    gen: Option<u64>,
}

/// [`Runtime::stage`].
struct Stage {
    source: SourceRef,
    /// The link device that picked it; `None` when it was picked on the PC.
    device: Option<String>,
    at: Instant,
    /// Since when its stream has run without the engine's display.
    no_display_since: Option<Instant>,
}

/// What asks [`Host::select_locked`] for a source.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    /// The user, at the PC or on a device.
    User,
    /// The user, for an app whose window is open now. `idle`: nothing streamed at the press.
    App { idle: bool },
    /// The stream a program was staged for.
    Staged,
    /// A new stream, for the program the last one showed (Linux: also for the staged one).
    Resumed,
}

/// What [`Host::show_stage`] did.
#[derive(Clone, Copy, PartialEq)]
enum StageShown {
    /// Nothing is staged for this stream.
    NotForIt,
    /// The staged program is on the stream.
    Shown,
    /// Its stream runs, but the engine's display isn't listed yet: the next tick tries again.
    Waits,
    /// It couldn't be shown, or a pick or the stream's end got there first.
    Not,
}

#[derive(Default)]
struct Runtime {
    /// The last monitors-and-windows snapshot and when it was read: the tray builds its menu
    /// from it rather than asking the compositor again on every event ([`Host::tray_state`]).
    last_snapshot: Option<(Instant, Snapshot)>,
    /// Remove Pyrovision began: the engine stays stopped ([`Host::refuse_while_removing`]).
    removing: bool,
    /// Remove Pyrovision's list as last shown: the exact path behind each id.
    listed: Vec<leftovers::Target>,
    /// The items Remove Pyrovision took (their recorded paths, and the ids), for
    /// [`Host::finish_removal`].
    pending_removal: (Vec<leftovers::Target>, Vec<String>),
    /// The engine API's port as Remove Pyrovision first found it.
    removal_port: Option<u16>,
    /// The current source, or the program staged for the next stream.
    selected: Option<SourceRef>,
    /// True when `selected` was chosen while nothing streamed.
    staged: bool,
    /// Windows: the program staged and for whom, until its device streams (`show_stage`),
    /// another pick or `stage_ttl`. While another device streams it stays here alone, and
    /// `selected` and `staged` are that stream's.
    stage: Option<Stage>,
    /// Windows we moved onto the Pyrovision screen, with where they came from.
    moved: HashMap<String, Placement>,
    /// The window the Host put on the screen last and hasn't focused yet: the first stream
    /// that shows it gives it the keyboard and the pointer, a reconnect doesn't. Dropped
    /// when the window leaves `moved`; never saved, so a restarted Host owes nothing.
    focus_owed: Option<String>,
    /// Windows: an app's window that was only staged when its launch (or reuse) finished,
    /// owed the one-shot foreground at the start of the stream that shows it
    /// (`foreground_launched`). Taken once; never saved.
    foreground_owed: Option<ForegroundOwed>,
    /// The desk monitor that had the keyboard focus when the Host first gave it to a program
    /// on the screen: where it goes back when the programs go home and the screen is still
    /// focused (`desk_back`). Never saved.
    desk_focus: Option<String>,
    streaming: bool,
    status: Option<Status>,
    sources_sig: String,
    engine_version: Option<String>,
    health: Vec<HealthCheck>,
    last_seen_saved: Option<Instant>,
    /// The last app launch (shown in `status` for a while after it finished).
    launch: Option<LaunchSlot>,
    /// Windows matched to an app: window id -> app id. Tells which app a program is and
    /// what `on_end` applies to.
    app_windows: HashMap<String, String>,
    /// Bumped by every launch, so an older launch stops when a newer one starts.
    launch_gen: u64,
    /// The engine service and package versions, and when they were read.
    engine_info: Option<(Instant, EngineInfo)>,
    /// The update the Host started last.
    update: UpdateView,
    /// Stream sessions for `sessions.jsonl`.
    sessions: SessionTracker,
    /// A start or restart of the engine the Host asked for itself, until the API answers
    /// again (`engine_restart_grace`).
    engine_restart: Option<RestartNote>,
    /// Since when systemd has been restarting the engine with its API silent (a crash
    /// loop's length).
    api_down_since: Option<Instant>,
    /// The last status check found the API not answering.
    api_unreachable: bool,
    /// The device's own screen: what the Host changed for it (mirrored in `vdisplay.json`).
    vd: Option<crate::vdisplay::VdState>,
    /// The stream shows the screen's desktop (unless a source is `selected`).
    vd_desktop: bool,
    /// Since when the screen has been there without a stream.
    vd_idle_since: Option<Instant>,
    /// The stream ended while the screen waits for the engine's release: idle control and
    /// the apps set to close their window wait for the screen to go too
    /// (`settle_stream_end`), so a quick reconnect after a drop finds them as they were.
    end_owed: bool,
    /// The first status tick has looked at the screen.
    vd_started: bool,
    /// Bumped when the screen is made or removed; an older watchdog stops.
    vd_gen: u64,
    /// Bumped by every `display prepare`, so a teardown decided before one doesn't undo it.
    vd_prepare_gen: u64,
    /// Putting the desktop back failed (why); kept and retried, shown in Health.
    vd_restore_error: Option<String>,
    /// Showing the workspace moved onto the screen failed (why), so the stream may show an
    /// empty desktop; shown in Health until a show works or the workspace goes home.
    vd_show_error: Option<String>,
    /// A leftover screen without state was looked for with the engine up.
    vd_orphan_checked: bool,
    /// The program the last stream showed, still on the screen after it ended: a stream
    /// that starts again within the grace (the TV's automatic step-down) shows it again.
    resume: Option<SourceRef>,
    /// The desk/TV shortcut while it belongs, and when it was last checked.
    shortcut: Option<(crate::platform::ShortcutState, Instant)>,
    /// A shortcut left by an earlier run was looked for (once, at start).
    shortcut_cleaned: bool,
    /// No stream ran at the last shortcut check.
    shortcut_no_stream: bool,
    /// A status tick has finished since the Host started.
    ticked: bool,
    /// What an earlier Host's stream start left on was undone (once, at start).
    power_cleaned: bool,
    /// Windows: when the last stream ended, until the Host looked at what still runs.
    win_stream_ended: Option<Instant>,
    /// Windows' exclusive layout: the app that keeps the PC's screens off after the stream
    /// (derived from the engine each tick: no stream, an app running).
    screens_off_for: Option<String>,
    /// The engine's running app and whether it lists any session, as the last status read
    /// them (Windows' after-stream decisions use these instead of asking again).
    engine_app: Option<String>,
    engine_has_sessions: bool,
    /// Windows: Desktop kept after the grace for programs that may still run on the
    /// engine's display (checked every tick until they exit).
    desktop_kept: Option<KeptFor>,
    /// When a kept Desktop's unreadable windows were last looked at again.
    desktop_recheck_at: Option<Instant>,
    /// Windows: when the stream that runs Desktop started (programs started since may be
    /// on its display); `None` when unknown.
    desktop_since: Option<std::time::SystemTime>,
    /// Windows: an engine screen setting waits for no app to run (never written mid-game),
    /// or for our engine service to answer.
    engine_sync_pending: bool,
    /// Not tried again before this.
    engine_sync_retry_at: Option<Instant>,
    /// Why it waits, as last logged.
    engine_sync_why: Option<String>,
    /// The setting is written; the restart that takes it waits too.
    engine_sync_restart: bool,
    /// The automatic update check's last outcome and its verified manifest.
    update_check: update_watch::CheckRt,
    drivers: drivers::DriversRt,
    /// The firewall check Health showed last: its fix runs the command shown, without
    /// checking again first (Windows: seconds of PowerShell before the UAC prompt, VM report
    /// 2026-11-03-0010), while it is still for the same ports and programs.
    firewall: Option<ShownFirewall>,
    /// The Health fixes running now, by check id ([`FixRunning`]).
    fixes_running: HashSet<String>,
    /// The engine start (a digest of its per-start key) and the link keys it was given, or
    /// found it can't take ([`Host::tell_engine_link_identity`]).
    link_identity_told: Option<(String, Vec<String>)>,
    /// The engine start whose failed post was logged: one line per start.
    link_identity_failure_logged: Option<String>,
}

impl Runtime {
    /// Forget the program staged for a stream (Windows), as `by` (the PC when `None`) picks
    /// something else. One that waits for another device's stream stays; once that stream
    /// runs, every pick is for the same capture and the last one counts. Returns whether it
    /// went.
    fn drop_stage(&mut self, by: Option<&str>) -> bool {
        let Some(stage) = &self.stage else {
            return false;
        };
        if let (Some(by), Some(d)) = (by, &stage.device) {
            if by != d && stage.no_display_since.is_none() {
                return false;
            }
        }
        self.stage = None;
        if std::mem::take(&mut self.staged) {
            self.selected = None;
        }
        self.foreground_owed = None;
        true
    }

    /// After windows left `moved`: a focus owed to one of them is dropped.
    fn drop_focus_owed_gone(&mut self) {
        if self
            .focus_owed
            .as_ref()
            .is_some_and(|id| !self.moved.contains_key(id))
        {
            self.focus_owed = None;
        }
    }
}

/// A Health fix while it runs: its check id stays in `fixes_running` until this drops
/// (the fix done, failed or cancelled), and a second start of the same fix is refused, so
/// a second click can't run a second elevated script (VM report 2026-11-03-0010: two UAC
/// prompts).
struct FixRunning<'a> {
    rt: &'a Mutex<Runtime>,
    id: String,
}

impl<'a> FixRunning<'a> {
    fn start(rt: &'a Mutex<Runtime>, id: &str) -> Result<Self> {
        if !rt.lock().unwrap().fixes_running.insert(id.to_string()) {
            return Err(Error::conflict("This fix is already running."));
        }
        Ok(FixRunning {
            rt,
            id: id.to_string(),
        })
    }
}

impl Drop for FixRunning<'_> {
    fn drop(&mut self) {
        // Not unwrap: a panic while unwinding would abort
        let mut rt = self.rt.lock().unwrap_or_else(|e| e.into_inner());
        rt.fixes_running.remove(&self.id);
    }
}

/// A firewall report as Health showed it, with what it was checked for.
#[derive(Clone)]
struct ShownFirewall {
    link_port: u16,
    /// The base port the engine reported at the check.
    engine_port: Option<u16>,
    /// `Firewall::inputs` at the check (Windows: the engine's and the Host's programs).
    inputs: String,
    at: Instant,
    report: FirewallReport,
}

/// Windows: why Desktop was kept after its stream ended.
#[derive(Debug, Clone)]
struct KeptFor {
    /// What the tray names.
    name: String,
    /// The game-like processes that keep it while any runs.
    progs: Vec<crate::platform::RunningProgram>,
    /// Steam's process, while it reports a running game.
    steam: Option<crate::platform::RunningProgram>,
    /// The windows couldn't be read: look again next tick.
    recheck: bool,
}

/// A start or restart the Host asked for: since when, and whether its command returned.
#[derive(Debug, Clone, Copy)]
struct RestartNote {
    since: Instant,
    returned: bool,
}

/// A command still running after this long counts as over: the engine stops and starts
/// in about a second, so a command still running a minute later is stuck, and systemd's
/// own view takes over.
const RESTART_IN_FLIGHT_MAX: Duration = Duration::from_secs(60);

struct LaunchSlot {
    app_id: String,
    name: String,
    state: LaunchState,
    message: Option<String>,
    /// [`LaunchStatus::window_message`].
    window_message: Option<String>,
    started: Instant,
    finished: Option<Instant>,
}

/// How long `status.launch` shows a finished launch.
const LAUNCH_STATUS_TTL: Duration = Duration::from_secs(30);

struct Inner {
    platform: Platform,
    store: Store,
    engine: Arc<EngineClient>,
    events: broadcast::Sender<Event>,
    rt: Mutex<Runtime>,
    /// Held (shared) by every engine start and restart while it runs; Remove Pyrovision
    /// takes it alone to wait for them ([`Host::engine_op`]).
    engine_ops: Arc<tokio::sync::RwLock<()>>,
    pairing: Mutex<crate::pairing::Pairing>,
    /// Pairing requests per source address in the last minute (review 2 H1)
    pair_rate: Mutex<crate::pairing::AddressRate>,
    /// Pairing v2 nonce reveals, all addresses and certificates together.
    reveals: Mutex<crate::pairing::RevealBudget>,
    /// `POST /v1/link/prove` per source address, apart from pairing's budget.
    prove_rate: Mutex<crate::pairing::AddressRate>,
    moves: Mutex<Moves>,
    link_cuts: broadcast::Sender<LinkCut>,
    thumbs: Mutex<HashMap<String, Thumb>>,
    /// One capture per thumbnail at a time (requests for the same one wait and share it),
    /// at most `THUMB_CAPTURES` captures at once, and a failed capture isn't retried for
    /// `THUMB_FAIL_BACKOFF`: without these a slow compositor piled up hundreds of grim processes (2026-11-01).
    thumb_keys: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    thumb_gate: Arc<tokio::sync::Semaphore>,
    thumb_failed: Mutex<HashMap<String, Instant>>,
    /// App icons read from disk (or set in memory), by app id.
    icons: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    /// Latest `POST /v1/client/stats` per device id.
    clients: Mutex<HashMap<String, (Instant, ClientStats)>>,
    /// Latest `POST /v1/client/display` per device id (v1.10).
    client_displays: Mutex<HashMap<String, ClientDisplay>>,
    /// One engine screen-config sync at a time (Windows; the Linux hooks).
    engine_sync: tokio::sync::Mutex<()>,
    switch_lock: tokio::sync::Mutex<()>,
    status_lock: tokio::sync::Mutex<()>,
    /// One link key post at a time ([`Host::tell_engine_link_identity`]).
    link_identity_post: tokio::sync::Mutex<()>,
    /// What decides between the normal and the idle poll rate (`run`).
    activity: Mutex<Activity>,
    /// Cuts an idle wait short when something starts watching.
    wake: tokio::sync::Notify,
    /// Whether the desktop window is watched now ([`Host::ui_watched`]), for the window's
    /// event feed.
    ui_watch: tokio::sync::watch::Sender<bool>,
    /// Cuts the update check loop's wait short (its setting changed).
    update_wake: tokio::sync::Notify,
    /// One update check at a time (automatic or "Check now").
    update_lock: tokio::sync::Mutex<()>,
    /// Relayed PINs refused lately, oldest first ([`Host::pin_refusals`]).
    pin_refusals: Mutex<Vec<PinRefusal>>,
    /// One reset at a time: the key file, host.json and memory change together
    /// ([`Host::reset_link_identity`]).
    link_identity_reset: Mutex<()>,
    /// The link's key and certificate ([`Host::link_identity`]).
    link_identity: Mutex<Arc<LinkIdentity>>,
    opts: HostOptions,
}

#[derive(Default)]
struct Activity {
    /// The window is shown (not closed to the tray, not minimized), as the toolkit says.
    ui_visible: bool,
    /// The window has the keyboard focus.
    ui_focused: bool,
    /// Whether the window manager shows the window's workspace on some monitor, from the
    /// last snapshot (`Windows::list_with_own`); `None` when it can't tell.
    ui_on_screen: Option<bool>,
    /// Open link WebSockets (a TV with the Pyrovision app open).
    link_sockets: usize,
    last_link_request: Option<Instant>,
}

impl Activity {
    /// Someone can see the window: it is shown, and it has the focus or the window manager
    /// doesn't say it sits on a workspace no monitor shows (optimization audit B02-02: a
    /// window left on another workspace held the Host at the window's poll rate all day).
    /// Where the window manager can't tell, a shown window counts, as before.
    fn ui_watched(&self) -> bool {
        self.ui_visible && (self.ui_focused || self.ui_on_screen != Some(false))
    }
}

#[derive(Clone)]
pub struct Host(Arc<Inner>);

/// Monitors and windows read together.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<Window>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceView {
    pub device_id: String,
    pub device_name: String,
    pub paired_at: u64,
    pub last_seen: u64,
    /// The device's last "Test my network" result (link v1.8), `null` before its first.
    pub network_test: Option<NetworkTest>,
    /// Its own screen choice; `null` follows the PC setting.
    pub screen: Option<DeviceScreen>,
    /// Its last `POST /v1/client/display` (v1.10, this run).
    pub display: Option<ClientDisplay>,
    /// Its app version (link v1.12 `POST /v1/client/app`), `null` before it said.
    pub app: Option<crate::model::ClientApp>,
    /// Its link is encrypted: it uses TLS with the pinned link key.
    pub encrypted: bool,
    /// Encrypted under a link key this Host no longer has: it can't connect until it pairs
    /// again.
    pub pair_again: bool,
}

impl From<&PairedDevice> for DeviceView {
    fn from(d: &PairedDevice) -> Self {
        DeviceView {
            device_id: d.device_id.clone(),
            device_name: d.device_name.clone(),
            paired_at: d.paired_at,
            last_seen: d.last_seen,
            network_test: d.network_test.clone(),
            screen: d.screen.clone(),
            display: None,
            app: d.app.clone(),
            encrypted: d.link_tls,
            pair_again: d.pair_again,
        }
    }
}

/// The engine as a service of this PC, and the installed packages.
#[derive(Debug, Clone, Default, Serialize)]
pub struct EngineInfo {
    /// Unit or service name, empty when none was found.
    pub service: String,
    pub installed: bool,
    pub active: bool,
    /// Starts at login.
    pub enabled: bool,
    /// Installed Pyrovision packages: name to version (empty when not installed as packages).
    pub packages: BTreeMap<String, String>,
    /// No package of ours in `packages`, but dpkg or rpm has one (the Host's `.deb` or
    /// `.rpm`): its package manager installs the new one, not the auto-installer.
    pub system_package: Option<crate::pkgver::SystemPackage>,
    /// This Host's own version.
    pub host_version: String,
}

/// Settings > Updates: the update the Host started last.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateView {
    /// idle, copying, waiting, installed, rejected or failed
    pub state: String,
    pub version: Option<String>,
    pub message: Option<String>,
    pub results: Vec<InstallResult>,
    /// The Host package was replaced: this Host is the old version until it restarts.
    pub host_restart_needed: bool,
}

/// What a folder (or a package file) holds, for Settings > Updates.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateScan {
    pub path: String,
    pub sets: Vec<UpdateSet>,
    /// The installer's last run (status.json), whoever started it.
    pub last: Option<InstallerStatus>,
    /// The auto-installer's inbox exists (the user ran its setup).
    pub installer_ready: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub link_port: u16,
    pub host_name: String,
    pub host_id: String,
    pub platform: String,
    pub config_path: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsInput {
    pub link_port: u16,
    pub host_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScreenDetail {
    #[serde(flatten)]
    pub view: ScreenView,
    pub fps: u32,
    pub match_tv: bool,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UiSources {
    pub displays: Vec<DisplayDetail>,
    pub programs: Vec<ProgramDetail>,
    /// All the user's apps, hidden ones too.
    pub apps: Vec<AppDetail>,
    pub screen: ScreenDetail,
}

/// Everything the desktop UI renders.
#[derive(Debug, Clone, Serialize)]
pub struct UiState {
    pub status: Status,
    pub sources: UiSources,
    pub current_label: Option<String>,
    pub pending: Vec<PendingRequest>,
    pub devices: Vec<DeviceView>,
    pub profiles: Vec<Profile>,
    pub active_profile: Option<String>,
    pub settings: SettingsView,
    pub health: Vec<HealthCheck>,
    /// "Start at login": the Host's autostart entry and the engine's unit both on.
    pub autostart: bool,
    pub engine: EngineInfo,
    pub stop_engine_on_quit: bool,
    pub update: UpdateView,
    pub update_folder: String,
    /// Settings › Updates: the automatic check and what it found.
    pub update_check: UpdateCheckView,
    /// The Windows drivers the user can turn on and off; empty where this build can't.
    pub drivers: Vec<DriverView>,
    /// Settings › Streaming: what devices see (and whether the one-time notice shows).
    pub stream_screen: StreamScreen,
    /// The engine makes each device's screen itself (Windows).
    pub engine_makes_screen: bool,
    /// A device can get a screen of its own (false on GNOME and KDE for now: the engine
    /// streams a desk monitor as it is, and the window hides the screen choices).
    pub makes_screen: bool,
    /// The Host lists programs and moves them to a device's screen (false on GNOME and KDE
    /// for now: the window hides Programs).
    pub manages_windows: bool,
    /// The desktop shows tray icons (false on stock GNOME: the window is opened from the app
    /// launcher, and Settings has Quit).
    pub tray_shown: bool,
    /// The desk/TV pointer shortcut while the TV's screen exists (`null` otherwise).
    pub screen_shortcut: Option<crate::platform::ShortcutState>,
    /// Windows' exclusive layout: the app that keeps the PC's screens off after the stream
    /// ended ("Stop" gives them back).
    pub screens_off_for: Option<String>,
}

/// Map a monitor to the display name the engine uses for it.
pub fn resolve_engine_name(mon: &Monitor, displays: &[EngineDisplay]) -> Option<String> {
    if displays.is_empty() {
        return Some(
            mon.engine_name
                .clone()
                .unwrap_or_else(|| mon.connector.clone()),
        );
    }
    if let Some(n) = &mon.engine_name {
        if displays.iter().any(|d| &d.name == n) {
            return Some(n.clone());
        }
    }
    if displays.iter().any(|d| d.name == mon.connector) {
        return Some(mon.connector.clone());
    }
    // Wayland descriptions read "<make> <model> <serial> (<connector>)".
    displays
        .iter()
        .find(|d| {
            !mon.model.is_empty()
                && d.description.contains(&mon.model)
                && (mon.serial.is_empty() || d.description.contains(&mon.serial))
        })
        .map(|d| d.name.clone())
}

/// A Moonlight waiting for its PIN, as the window lists it. `name` is the engine's name for
/// it (the client's own claim: anyone on the network can ask to pair, under any name) or
/// [`MOONLIGHT_NAME`]; the window shows it as a claim, next to `address`. `asked_by` is the
/// stored name of a paired device whose relayed PIN was refused for this request, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MoonlightRequest {
    pub id: String,
    pub name: String,
    pub address: String,
    pub asked_by: Option<String>,
    pub asked_by_why: Option<PinRefusalWhy>,
}

/// A name as a DNS label: its first label, lower case, anything but letters and digits as
/// `-`, no `-` at the ends (as the mDNS record writes it).
fn own_name_label(s: &str) -> String {
    s.split('.')
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_ascii_lowercase()
}

/// A full host name as [`crate::link::host_header_ok`] compares it: lower case, `_` as `-`,
/// no final dot.
pub(crate) fn own_name_full(s: &str) -> String {
    s.trim()
        .trim_end_matches('.')
        .to_ascii_lowercase()
        .replace('_', "-")
}

/// A device paired with a code: one of the engine's clients that no paired device owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeDevice {
    pub uuid: String,
    pub name: String,
}

/// The window's Devices page: who waits for a PIN, or why the engine can't say. `problem` is
/// the sentence to show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MoonlightRequests {
    pub waiting: Vec<MoonlightRequest>,
    pub problem: Option<String>,
}

/// Characters that show nothing by themselves but stay in a name that has others: spaces, the
/// joiners and marks above, Hangul and Braille blanks, the grapheme joiner, variation selectors.
fn is_blank_char(c: char) -> bool {
    c.is_whitespace()
        || matches!(c,
            '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200c}'..='\u{200f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{ffa0}' | '\u{e0100}'..='\u{e01ef}')
}

/// A client name without control and format characters or surrounding spaces; empty when
/// nothing in it can be seen.
fn clean_moonlight_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !crate::pairing::is_format_char(*c))
        .collect();
    if clean.chars().all(is_blank_char) {
        return String::new();
    }
    clean.trim().to_string()
}

/// The engine clients that belong to a paired device: its noted one, or, for a device with none
/// noted, those with its name.
fn owned_clients(devices: &[PairedDevice], clients: &[EngineClientCert]) -> HashSet<String> {
    clients
        .iter()
        .filter(|m| {
            let name = clean_moonlight_name(&m.name);
            devices.iter().any(|d| match &d.engine_client_uuid {
                Some(u) => *u == m.uuid,
                None => !name.is_empty() && clean_moonlight_name(&d.device_name) == name,
            })
        })
        .map(|m| m.uuid.clone())
        .collect()
}

/// The engine's name for a waiting Moonlight, for a person to read and as the default name
/// of the paired client (so at most what the engine takes).
fn moonlight_name(engine_name: &str) -> String {
    let name = clean_moonlight_name(engine_name);
    let seen: String = name.chars().filter(|c| !is_blank_char(*c)).collect();
    let stock = MOONLIGHT_STOCK_NAMES
        .iter()
        .any(|s| s.replace(' ', "") == seen);
    if name.is_empty() || stock {
        return MOONLIGHT_NAME.to_string();
    }
    let mut end = name.len().min(MOONLIGHT_NAME_MAX);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].trim_end().to_string()
}

/// An engine client's name in a stream's row: [`moonlight_name`]'s, but none stays none (the
/// window says "a device").
fn shown_client_name(engine_name: &str) -> String {
    if engine_name.trim().is_empty() {
        return String::new();
    }
    moonlight_name(engine_name)
}

/// An address as a person reads it: an IPv4 client mapped to IPv6 is its IPv4 address.
fn moonlight_address(address: &str) -> String {
    let bare = address.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_canonical().to_string(),
        Err(_) => address.to_string(),
    }
}

fn is_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

/// The pending Moonlight pairing meant for this TV: the newest with the TV's certificate
/// fingerprint that wasn't pending when the PIN arrived (not in `before`), else, once
/// `fresh_grace_over`, the newest older one. An older one with the same certificate is a
/// leftover of an attempt the TV gave up on (the app was killed mid-pairing): the engine keeps
/// it for 10 minutes and the PIN the TV sends now belongs to its latest attempt. An empty
/// fingerprint (an engine without patch 0260, a device paired without a certificate) never
/// matches.
pub fn pick_pin_pairing(
    pending: &[EnginePairing],
    cert_sha256: &str,
    before: &HashSet<String>,
    fresh_grace_over: bool,
) -> Option<EnginePairing> {
    if cert_sha256.is_empty() {
        return None;
    }
    let mut ours = pending
        .iter()
        .rev()
        .filter(|p| p.client_cert_sha256 == cert_sha256);
    let newest = ours.clone().next();
    ours.find(|p| !before.contains(&p.id))
        .or(newest.filter(|_| fresh_grace_over))
        .cloned()
}

/// Why a relayed PIN went to no pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PinRefusalWhy {
    /// The device was paired without a Moonlight certificate (before link v1.4, or its TV
    /// sent none): nothing to match until it pairs again.
    NoStoredCert,
    /// Pairings were pending, none with the device's certificate.
    Mismatch,
    /// The newest pending pairing has no fingerprint: an engine without patch 0260, or a
    /// certificate the engine couldn't parse. Its owner is unknown, which is not the same as
    /// another device's: the PC must neither vouch for it nor call it someone else's.
    EngineNoFingerprint,
}

/// A relayed PIN the Host didn't hand to the engine, for the PC prompt.
#[derive(Clone, Debug)]
pub struct PinRefusal {
    /// The newest pending pairing when it was refused.
    pub pairing_id: String,
    pub device_id: String,
    /// The stored name, never the one the request sent (the token holder chooses that).
    pub device_name: String,
    pub why: PinRefusalWhy,
    pub at: Instant,
    /// The window was raised for it, or it came within a minute of the device's last
    /// refusal and raises nothing.
    pub announced: bool,
}

/// At most `n` characters, for a log line (the value may be short or empty).
fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The firewall check's text: the closed ports by name, the link port first because
/// without it the TV can't find or control this PC at all.
pub fn firewall_detail(detail: &str, missing: &[PortRule], link_port: u16) -> String {
    if missing.is_empty() {
        return detail.to_string();
    }
    let name = |r: &PortRule| {
        let proto = match r.proto {
            Proto::Tcp => "TCP",
            Proto::Udp => "UDP",
        };
        if r.from == r.to {
            format!("{proto} {}", r.from)
        } else {
            format!("{proto} {}-{}", r.from, r.to)
        }
    };
    let link = PortRule::tcp(link_port);
    let search = PortRule::udp(MDNS_PORT, MDNS_PORT);
    let others: Vec<String> = missing
        .iter()
        .filter(|r| **r != link && **r != search)
        .map(name)
        .collect();
    let mut out = String::new();
    if missing.contains(&link) {
        out.push_str(&format!(
            "TCP {link_port} (Pyrovision link) isn't allowed: the TV can't find or control this PC. "
        ));
    }
    if missing.contains(&search) {
        out.push_str(&format!(
            "UDP {MDNS_PORT} (device search) isn't allowed: devices can't find this PC by themselves. "
        ));
    }
    if !others.is_empty() {
        out.push_str(&format!(
            "Stream ports not allowed: {}. ",
            others.join(", ")
        ));
    }
    out.push_str(detail);
    out
}

/// Whether these closed ports keep every device out. Without the link port devices paired with
/// a code still stream, and without device search devices still connect by address.
pub fn firewall_blocks_all(missing: &[PortRule], link_port: u16) -> bool {
    missing
        .iter()
        .any(|r| *r != PortRule::tcp(link_port) && *r != PortRule::udp(MDNS_PORT, MDNS_PORT))
}

/// Whether the firewall keeps every device out.
fn firewall_stops_all(fw: &FirewallReport, link_port: u16) -> bool {
    !fw.ok && (fw.blocks_all || firewall_blocks_all(&fw.missing, link_port))
}

fn display_thumb_path(id: &str) -> String {
    format!("/v1/thumbnails/display/{}", encode_segment(id))
}

fn program_thumb_path(id: &str) -> String {
    format!("/v1/thumbnails/program/{}", encode_segment(id))
}

/// The link key for `store` ([`link_identity::load_or_create`]). A new one is recorded in
/// host.json. A pathless store (memory, the read-only diagnostics run) gets a key in memory
/// and is left as it is. A key file that can't be read, or a new key that can't be written,
/// gives a key in memory, unrecorded: the Host still starts, the file is left as it is, and the
/// next start tries again.
fn start_link_identity(store: &Store) -> Result<Arc<LinkIdentity>> {
    let memory = || Ok(Arc::new(link_identity::load_or_create(None, None)?.0));
    let Some(dir) = store.path().and_then(Path::parent) else {
        return memory();
    };
    // Settings a restore already put back are taken first: the key is checked against their
    // `link_spki`, not the fresh one's
    store.adopt_restored();
    let (host_id, recorded) = store.read(|c| (c.host_id.clone(), c.link_spki.clone()));
    let (id, reason) = match link_identity::load_or_create(Some(dir), recorded.as_deref()) {
        Ok((id, Loaded::Kept)) => return Ok(Arc::new(id)),
        Ok((id, Loaded::Created)) => (Arc::new(id), None),
        Ok((id, Loaded::Replaced(r))) => (Arc::new(id), Some(r)),
        Err(e) => {
            crate::hlog!(
                "pyrovision: WARNING: couldn't read or write the link identity key ({e}): \
                 using one in memory until the Host restarts"
            );
            return memory();
        }
    };
    match record_link_identity(store, &id, reason.as_deref(), Some(&host_id)) {
        Ok(true) => {}
        // A restore was taken by the save: its own key, if it is on disk
        Ok(false) => return Ok(adopted_link_identity(store, id)),
        Err(e) => {
            crate::hlog!("pyrovision: couldn't save the link identity in the Host settings: {e}")
        }
    }
    Ok(id)
}

/// Record `id` as host.json's `link_spki`. With `reason` (a key existed and was not used),
/// or when host.json recorded another key, every encrypted device must pair again: it pinned
/// the old key. One log line says so. False, and nothing changed, when the settings are no
/// longer `host_id`'s (a restore was taken meanwhile); `None` records in whichever settings
/// there are. A failed save keeps the change in memory, written by the next save.
fn record_link_identity(
    store: &Store,
    id: &LinkIdentity,
    reason: Option<&str>,
    host_id: Option<&str>,
) -> std::io::Result<bool> {
    let spki = link_identity::spki_hex(id);
    let apply = |c: &mut HostConfig| {
        if host_id.is_some_and(|h| c.host_id != h) {
            return None;
        }
        let stale = reason.is_some() || c.link_spki.as_ref().is_some_and(|r| *r != spki);
        let mut n = 0;
        for d in c.devices.iter_mut().filter(|d| d.link_tls) {
            d.pair_again |= stale;
            n += usize::from(d.pair_again);
        }
        c.link_spki = Some(spki.clone());
        Some((stale, n))
    };
    let (saved, applied) = match store.update(apply) {
        Ok(r) => (Ok(r.is_some()), r),
        Err(e) => (Err(e), store.update_quiet(apply)),
    };
    if let Some((true, n)) = applied {
        let reason = reason.unwrap_or("the Host settings recorded another key");
        crate::hlog!(
            "pyrovision: made a new link identity ({reason}); {n} encrypted devices must pair \
             again"
        );
    }
    saved
}

/// Whether `c` records another link key than `pinned`, so a TV that pinned `pinned` must pair
/// again. Restored settings can name a key the Host doesn't serve yet. Ask in the save itself,
/// which can take them.
fn names_other_key(c: &HostConfig, pinned: &[u8; 32]) -> bool {
    c.link_spki
        .as_ref()
        .is_some_and(|r| *r != crate::util::hex(pinned))
}

/// The link key after `store` took restored settings: their key when the file beside them
/// holds it, else `current` (the next start decides; the restore may still be copying the
/// key). Reads only: the key file and the restored devices are left as they are.
fn adopted_link_identity(store: &Store, current: Arc<LinkIdentity>) -> Arc<LinkIdentity> {
    let Some(dir) = store.path().and_then(Path::parent) else {
        return current;
    };
    let Some(spki) = store.read(|c| c.link_spki.clone()) else {
        // Settings from before the link key: this key is theirs now
        let hex = link_identity::spki_hex(&current);
        store.update_quiet(|c| c.link_spki = Some(hex));
        return current;
    };
    if spki == link_identity::spki_hex(&current) {
        return current;
    }
    match link_identity::load(dir, &spki) {
        Some(id) => Arc::new(id),
        None => {
            crate::hlog!(
                "pyrovision: the restored Host settings name a link key that isn't on disk \
                 yet; the next start checks again"
            );
            current
        }
    }
}

impl Host {
    pub fn new(platform: Platform, store: Store, opts: HostOptions) -> Result<Host> {
        let engine = Arc::new(Self::make_engine(&platform, &opts)?);
        if let Some(dir) = &opts.state_dir {
            session_log::sweep_temp(dir);
        }
        let (events, _) = broadcast::channel(256);
        let link_identity = Mutex::new(start_link_identity(&store)?);
        let host = Host(Arc::new(Inner {
            platform,
            store,
            engine,
            events,
            rt: Mutex::new(Runtime::default()),
            engine_ops: Arc::new(tokio::sync::RwLock::new(())),
            pairing: Mutex::new(
                crate::pairing::Pairing::default().with_nonce_deadline(opts.nonce_deadline),
            ),
            pair_rate: Mutex::new(Default::default()),
            reveals: Mutex::new(crate::pairing::RevealBudget::new(opts.reveal_window)),
            prove_rate: Mutex::new(Default::default()),
            moves: Mutex::new(Moves::default()),
            link_cuts: broadcast::channel(64).0,
            thumbs: Mutex::new(HashMap::new()),
            thumb_keys: Mutex::new(HashMap::new()),
            thumb_gate: Arc::new(tokio::sync::Semaphore::new(THUMB_CAPTURES)),
            thumb_failed: Mutex::new(HashMap::new()),
            icons: Mutex::new(HashMap::new()),
            clients: Mutex::new(HashMap::new()),
            client_displays: Mutex::new(HashMap::new()),
            engine_sync: tokio::sync::Mutex::new(()),
            switch_lock: tokio::sync::Mutex::new(()),
            status_lock: tokio::sync::Mutex::new(()),
            link_identity_post: tokio::sync::Mutex::new(()),
            link_identity_reset: Mutex::new(()),
            activity: Mutex::new(Activity::default()),
            wake: tokio::sync::Notify::new(),
            ui_watch: tokio::sync::watch::Sender::new(false),
            update_wake: tokio::sync::Notify::new(),
            update_lock: tokio::sync::Mutex::new(()),
            pin_refusals: Mutex::new(Vec::new()),
            link_identity,
            opts,
        }));
        // Settings restored on disk taken in place of a new id (Store::adopt_restored): the
        // window shows the restored devices and name, the mDNS advertisement follows, and
        // the link key is checked against the restored `link_spki`
        let weak = Arc::downgrade(&host.0);
        host.0.store.on_adopt(move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let host = Host(inner);
            // Locked from the read to the write, so a reset at the same time isn't undone. Not
            // the reset's lock: a reset's own save can run this hook
            let changed = {
                let mut current = host.0.link_identity.lock().unwrap();
                let id = adopted_link_identity(&host.0.store, current.clone());
                let changed = !Arc::ptr_eq(&current, &id);
                *current = id;
                changed
            };
            // Other settings: no pending token was issued against them
            *host.0.moves.lock().unwrap() = Moves::default();
            if changed {
                host.cut(LinkCut::All);
                // The engine gets the restored key now, not at the next idle tick
                host.0.wake.notify_one();
            }
            host.emit(Event::Pairing);
            host.emit(Event::Config);
        });
        Ok(host.loaded())
    }

    /// The link's TLS key and certificate (design link-encryption.md §3).
    pub fn link_identity(&self) -> Arc<LinkIdentity> {
        self.0.link_identity.lock().unwrap().clone()
    }

    /// Whether hello and the mDNS TXT say `tls` ([`crate::link_tls::ADVERTISE_LINK_TLS`]).
    pub fn link_tls_advertised(&self) -> bool {
        crate::link_tls::advertise(crate::link_tls::ADVERTISE_LINK_TLS, &self.link_identity())
    }

    /// The pairing requests, without the v2 requests that wait under a key the Host no longer
    /// has: their TVs pinned that key. Checked at each use: [`Store::on_adopt`]'s hook can run while an
    /// approval holds this lock, so it can't drop them itself.
    fn pairing(&self) -> MutexGuard<'_, Pairing> {
        let mut pairing = self.0.pairing.lock().unwrap();
        pairing.drop_other_keys(&self.link_identity().spki_sha256);
        pairing
    }

    /// Settings › Advanced › "Encryption key": a new key, and every encrypted device must pair
    /// again. When host.json can't be saved, the error says that the key was changed: it is in
    /// use, and the next start finds the mismatch and marks the devices again.
    pub fn reset_link_identity(&self) -> Result<()> {
        let _one = self.0.link_identity_reset.lock().unwrap();
        let store = &self.0.store;
        let id = match store.path().and_then(Path::parent) {
            Some(dir) => link_identity::create(dir)?,
            None => link_identity::load_or_create(None, None)?.0,
        };
        let id = Arc::new(id);
        *self.0.link_identity.lock().unwrap() = id.clone();
        // Waits for an approval that is saving its device, so the marks below include it
        drop(self.pairing());
        // Also in settings restored meanwhile: their key file was just replaced
        let saved = record_link_identity(store, &id, Some("reset in Settings"), None);
        // A reset may answer a leaked key: nothing goes on under the old one (T3 review M3)
        self.cut(LinkCut::All);
        // The engine stops giving TVs the old key now, not at the next idle tick
        self.0.wake.notify_one();
        self.emit(Event::Pairing);
        saved.map(|_| ()).map_err(|e| {
            Error::internal(
                "The encryption key was changed, but the settings couldn't be saved. \
                 Check the disk, then reset again.",
            )
            .with_detail(e)
        })
    }

    /// With what an earlier run left on the desktop (the screen's state file).
    fn loaded(self) -> Self {
        self.load_vd();
        self.load_saved_manifest();
        self.load_desktop_since();
        self
    }

    fn make_engine(platform: &Platform, opts: &HostOptions) -> Result<EngineClient> {
        let p = platform.clone();
        let engine =
            EngineClient::new(move || p.engine.control_file())?.with_rechecks(opts.engine_rechecks);
        Ok(if opts.engine_plain_http {
            engine.plain_http()
        } else {
            engine
        })
    }

    pub fn engine(&self) -> Arc<EngineClient> {
        self.0.engine.clone()
    }

    pub fn platform(&self) -> &Platform {
        &self.0.platform
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }

    /// Where the Host keeps `sessions.jsonl` and its crash files (`None`: no local records).
    pub fn state_dir(&self) -> Option<&std::path::Path> {
        self.0.opts.state_dir.as_deref()
    }

    /// The values the diagnostics bundle must never hold that the Host knows are secret: the
    /// engine's key, the paired devices' token hashes, and the apps' environment values whose
    /// name is secret-looking (`API_KEY`). An app's arguments aren't guessed at: the bundle
    /// never shows them. Never shown or written.
    pub(crate) fn bundle_secrets(&self) -> Vec<String> {
        let mut values = self.0.store.read(|c| {
            let mut values: Vec<String> =
                c.devices.iter().map(|d| d.token_sha256.clone()).collect();
            for app in &c.apps {
                values.extend(
                    app.env
                        .iter()
                        .filter(|(k, _)| command::is_secret_name(k))
                        .map(|(_, v)| v.clone()),
                );
            }
            values
        });
        values.extend(self.engine().current_key());
        values.retain(|v| !v.is_empty());
        values.sort();
        values.dedup();
        values
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }

    fn emit(&self, e: Event) {
        let _ = self.0.events.send(e);
    }

    pub fn hello(&self) -> serde_json::Value {
        let (id, name) = self
            .0
            .store
            .read(|c| (c.host_id.clone(), c.host_name.clone()));
        let mut hello = serde_json::json!({
            "api": 1,
            "id": id,
            "name": name,
            "version": env!("CARGO_PKG_VERSION"),
            "minor": LINK_MINOR,
        });
        if self.link_tls_advertised() {
            hello["tls"] = 1.into();
        }
        hello
    }

    /// This PC's own names, in the form [`crate::link::host_header_ok`] compares: the Host's
    /// name as a DNS label (as the mDNS record writes it), and the system's host name both
    /// as its first label and in full (a Windows name with `_`, or a long DNS name, is
    /// matched with `_` as `-`). The link takes a `Host` header that is exactly one of them.
    pub fn own_names(&self) -> Vec<String> {
        static SYSTEM: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        let system = SYSTEM.get_or_init(|| {
            let h = crate::store::hostname();
            let mut v = vec![own_name_label(&h), own_name_full(&h)];
            v.dedup();
            v
        });
        let mut names = vec![self.0.store.read(|c| own_name_label(&c.host_name))];
        names.extend(system.iter().cloned());
        names.retain(|n| !n.is_empty());
        names
    }

    // ------------------------------------------------------------ sources

    pub async fn snapshot(&self) -> Result<Snapshot> {
        let p = self.0.platform.clone();
        let (snap, on_screen) = blocking(move || {
            let monitors = p.outputs.list()?;
            let (windows, on_screen) = p.windows.list_with_own()?;
            Ok((Snapshot { monitors, windows }, on_screen))
        })
        .await?;
        self.0.rt.lock().unwrap().last_snapshot = Some((Instant::now(), snap.clone()));
        self.update_activity(|a| a.ui_on_screen = on_screen);
        Ok(snap)
    }

    /// The last snapshot while it is younger than `max_age`, else a new one.
    async fn recent_snapshot(&self, max_age: Duration) -> Result<Snapshot> {
        let cached = self.0.rt.lock().unwrap().last_snapshot.clone();
        match cached {
            Some((at, snap)) if at.elapsed() <= max_age => Ok(snap),
            _ => self.snapshot().await,
        }
    }

    fn physical(monitors: &[Monitor]) -> Vec<Monitor> {
        monitors.iter().filter(|m| !m.is_virtual).cloned().collect()
    }

    /// "Monitor N" numbers: a monitor is numbered when first seen (new ones left to right)
    /// and keeps its number from then on, also while unplugged. The ones in `named` (a name
    /// the platform gives) aren't numbered.
    fn monitor_numbers(
        &self,
        phys: &[Monitor],
        named: &HashMap<String, String>,
    ) -> HashMap<String, u32> {
        let known = self.0.store.read(|c| c.monitor_numbers.clone());
        let mut fresh: Vec<((i32, i32), String)> = phys
            .iter()
            .map(|m| ((m.x, m.y), names::edid_key(m, phys)))
            .filter(|(_, id)| !known.contains_key(id) && !named.contains_key(id))
            .collect();
        if fresh.is_empty() {
            return known.into_iter().collect();
        }
        fresh.sort();
        let numbers = self.0.store.update_quiet(|c| {
            for (_, id) in fresh {
                let next = c.monitor_numbers.values().max().copied().unwrap_or(0) + 1;
                c.monitor_numbers.entry(id).or_insert(next);
            }
            c.monitor_numbers.clone()
        });
        let _ = self.0.store.save();
        numbers.into_iter().collect()
    }

    fn display_details(&self, snap: &Snapshot) -> Vec<DisplayDetail> {
        let phys = Self::physical(&snap.monitors);
        let hardware = names::default_names(&phys);
        // A display the platform names ("Desktop" on headless) gets no "Monitor N" number
        let outputs = &self.0.platform.outputs;
        let named: HashMap<String, String> = phys
            .iter()
            .filter_map(|m| Some((names::edid_key(m, &phys), outputs.default_display_name(m)?)))
            .collect();
        let numbers = self.monitor_numbers(&phys, &named);
        let settings = self.0.store.read(|c| c.displays.clone());
        let (selected, streaming) = {
            let rt = self.0.rt.lock().unwrap();
            (rt.selected.clone(), rt.streaming)
        };
        // A fixed capture's one display is what a stream shows, selected or not: as status
        // names it. (A select may also come before the Host has seen the stream start, and
        // that start then forgets the selection.)
        let fixed_live = outputs.fixed_capture() && streaming;
        let mut out: Vec<DisplayDetail> = phys
            .iter()
            .map(|m| {
                let id = names::edid_key(m, &phys);
                let default_name = named.get(&id).cloned().unwrap_or_else(|| {
                    format!("Monitor {}", numbers.get(&id).copied().unwrap_or(0))
                });
                let s = settings.get(&id).cloned().unwrap_or_default();
                DisplayDetail {
                    view: DisplayView {
                        name: s.name.clone().unwrap_or_else(|| default_name.clone()),
                        model: hardware.get(&id).cloned().unwrap_or_default(),
                        connector: m.connector.clone(),
                        width: m.width,
                        height: m.height,
                        refresh: m.refresh,
                        active: fixed_live
                            || selected
                                .as_ref()
                                .is_some_and(|s| s.kind == SourceKind::Display && s.id == id),
                        thumbnail: display_thumb_path(&id),
                        id,
                    },
                    default_name,
                    hidden: s.hidden,
                }
            })
            .collect();
        // Left to right, as on the desk.
        let pos: HashMap<String, (i32, i32)> = phys
            .iter()
            .map(|m| (m.connector.clone(), (m.x, m.y)))
            .collect();
        out.sort_by_key(|d| pos.get(&d.view.connector).copied().unwrap_or_default());
        out
    }

    fn program_details(&self, snap: &Snapshot, displays: &[DisplayDetail]) -> Vec<ProgramDetail> {
        let selected = self.0.rt.lock().unwrap().selected.clone();
        snap.windows
            .iter()
            .map(|w| {
                let meta = if w.monitor == SCREEN_NAME {
                    "On the device's display".to_string()
                } else {
                    let on = displays
                        .iter()
                        .find(|d| d.view.connector == w.monitor)
                        .map(|d| format!(" · {}", d.view.name))
                        .unwrap_or_default();
                    if w.workspace.is_empty() {
                        on.trim_start_matches(" · ").to_string()
                    } else {
                        format!("Workspace {}{on}", w.workspace)
                    }
                };
                ProgramDetail {
                    view: ProgramView {
                        id: w.id.clone(),
                        name: if w.app_name.is_empty() {
                            apps::friendly_name(
                                &w.app,
                                &w.title,
                                &apps::DesktopIndex::default(),
                                None,
                            )
                        } else {
                            w.app_name.clone()
                        },
                        title: apps::clean_title(&w.title),
                        app: w.app.clone(),
                        active: selected
                            .as_ref()
                            .is_some_and(|s| s.kind == SourceKind::Program && s.id == w.id),
                        thumbnail: program_thumb_path(&w.id),
                    },
                    meta,
                }
            })
            .collect()
    }

    fn screen_settings(&self) -> ScreenSettings {
        self.0.store.read(|c| c.screen)
    }

    /// `screen` for `device_id` (v1.10: `active`, `mode` and its `policy`).
    fn screen_view(&self, snap: &Snapshot, device_id: Option<&str>) -> ScreenView {
        let s = self.screen_settings();
        let (active, live) = self.screen_state(Some(&snap.monitors));
        let choice = self.screen_choice_for_device(device_id);
        let (policy, mode) = self.link_screen(&choice, live);
        ScreenView {
            width: s.width,
            height: s.height,
            refresh: s.refresh(),
            presets: SCREEN_PRESETS.to_vec(),
            active,
            mode,
            policy,
        }
    }

    /// `GET /v1/sources`: hidden displays left out.
    pub async fn sources(&self) -> Result<SourcesView> {
        self.sources_for(None).await
    }

    /// `GET /v1/sources` as link device `device_id` sees it (its own screen choice).
    pub async fn sources_for(&self, device_id: Option<&str>) -> Result<SourcesView> {
        let snap = self.snapshot().await?;
        let (screen_active, _) = self.screen_state(Some(&snap.monitors));
        let displays = self.display_details(&snap);
        let programs = self.program_details(&snap, &displays);
        Ok(SourcesView {
            displays: displays
                .into_iter()
                .filter(|d| !d.hidden)
                .map(|mut d| {
                    d.view.active &= !screen_active;
                    d.view
                })
                .collect(),
            programs: programs.into_iter().map(|p| p.view).collect(),
            apps: self
                .app_details(&snap)
                .into_iter()
                .filter(|a| !a.entry.hidden)
                .map(|a| a.view)
                .collect(),
            screen: self.screen_view(&snap, device_id),
        })
    }

    pub async fn ui_sources(&self) -> Result<UiSources> {
        let snap = self.snapshot().await?;
        Ok(self.ui_sources_from(&snap))
    }

    fn ui_sources_from(&self, snap: &Snapshot) -> UiSources {
        let displays = self.display_details(snap);
        let programs = self.program_details(snap, &displays);
        let apps = self.app_details(snap);
        let s = self.screen_settings();
        UiSources {
            displays,
            programs,
            apps,
            screen: ScreenDetail {
                view: self.screen_view(snap, None),
                fps: s.fps,
                match_tv: s.match_tv,
                exists: snap.monitors.iter().any(|m| m.connector == SCREEN_NAME),
            },
        }
    }

    fn sources_signature(snap: &Snapshot) -> String {
        let mut s = String::new();
        for m in &snap.monitors {
            s.push_str(&format!(
                "{}|{}|{}|{}x{};",
                m.connector, m.model, m.serial, m.width, m.height
            ));
        }
        for w in &snap.windows {
            s.push_str(&format!(
                "{}|{}|{}|{}|{};",
                w.id, w.title, w.app_name, w.monitor, w.workspace
            ));
        }
        s
    }

    /// Re-read the outputs and windows and announce a change.
    pub async fn refresh_sources(&self) {
        let Ok(snap) = self.snapshot().await else {
            return;
        };
        let sig = format!(
            "{}{}",
            Self::sources_signature(&snap),
            self.apps_signature(&snap)
        );
        let changed = {
            let mut rt = self.0.rt.lock().unwrap();
            let live: Vec<&str> = snap.windows.iter().map(|w| w.id.as_str()).collect();
            rt.moved.retain(|id, _| live.contains(&id.as_str()));
            rt.drop_focus_owed_gone();
            rt.app_windows.retain(|id, _| live.contains(&id.as_str()));
            if let Some(sel) = &rt.selected {
                if sel.kind == SourceKind::Program && !live.contains(&sel.id.as_str()) {
                    rt.selected = None;
                }
            }
            let changed = rt.sources_sig != sig;
            rt.sources_sig = sig;
            changed
        };
        if changed {
            self.emit(Event::Sources);
        }
    }

    fn find_display(snap: &Snapshot, id: &str) -> Option<Monitor> {
        let phys = Self::physical(&snap.monitors);
        phys.iter()
            .find(|m| names::edid_key(m, &phys) == id)
            .cloned()
    }

    async fn engine_name_for(&self, mon: &Monitor) -> Result<String> {
        // GNOME and KDE (for now): the adapter's name is the engine's (GNOME's are the
        // portal's, P1.9). No engine call: with capture = portal its display list opens a
        // portal session of its own, beside the stream's (a dialog, or a new restore token)
        if !self.0.platform.outputs.makes_screen() {
            return Ok(mon
                .engine_name
                .clone()
                .unwrap_or_else(|| mon.connector.clone()));
        }
        let displays = match self.engine().displays().await {
            Ok(d) => d,
            // An engine without the displays endpoint: use the connector.
            Err(e) if e.code == Code::EngineUnavailable && e.message.contains("(code 404)") => {
                vec![]
            }
            Err(e) => return Err(e),
        };
        resolve_engine_name(mon, &displays).ok_or_else(|| {
            Error::not_found(format!(
                "The engine doesn't list {} ({})",
                mon.connector, mon.model
            ))
        })
    }

    /// The Pyrovision screen's mode. "Match TV" follows the stream of the device that asked
    /// (`prefer`: its engine client uuid), else the largest stream when several watch.
    /// Its rate follows the stream's too (§2.4), and a device's own choice counts; "A PC
    /// monitor" still puts programs on a screen at the device's size. With no stream yet,
    /// the asking device's recorded display (link v1.10 `client/display`, `device`: its
    /// link id) sizes it, so a program staged before the launch gets the screen at its
    /// final size and nothing is resized under it later (game-screen-resize-crash.md §3
    /// item 3). A stopped session's size never counts.
    fn screen_mode(
        &self,
        session: Option<&EngineSession>,
        prefer: Option<&str>,
        device: Option<&str>,
    ) -> Mode {
        let device = device.map(String::from).or_else(|| {
            let uuid = prefer.filter(|u| !u.is_empty())?;
            self.0.store.read(|c| {
                c.devices
                    .iter()
                    .find(|d| d.engine_client_uuid.as_deref() == Some(uuid))
                    .map(|d| d.device_id.clone())
            })
        });
        let choice = match (&device, prefer) {
            (Some(d), None) => self.screen_choice_for_device(Some(d)),
            _ => self.screen_choice(prefer),
        };
        let size = session
            .filter(|s| s.streaming())
            .and_then(|s| match_tv_session(&s.sessions, prefer))
            .filter(|i| i.width > 0 && i.height > 0)
            .map(|i| {
                (
                    i.width,
                    i.height,
                    if i.fps > 0 { i.fps } else { choice.fixed.2 },
                )
            })
            .or_else(|| {
                let d = self.client_display_of(device.as_deref()?)?;
                Self::recorded_size(&d, choice.fixed.2)
            })
            .unwrap_or((0, 0, 0));
        self.vd_mode(&choice, size, None)
    }

    /// The stream a device last asked for (else its panel at `fps`), from its
    /// `client/display` report.
    fn recorded_size(d: &ClientDisplay, fps: u32) -> Option<(u32, u32, u32)> {
        if let Some(s) = d.stream.filter(|s| s.width > 0 && s.height > 0) {
            let f = s.fps.round();
            let f = if f.is_finite() && f >= 1.0 {
                f as u32
            } else {
                fps
            };
            return Some((
                s.width.min(crate::vdisplay::MAX_SIDE),
                s.height.min(crate::vdisplay::MAX_SIDE),
                f,
            ));
        }
        d.panel.filter(|p| p.width > 0 && p.height > 0).map(|p| {
            (
                p.width.min(crate::vdisplay::MAX_SIDE),
                p.height.min(crate::vdisplay::MAX_SIDE),
                fps,
            )
        })
    }

    /// A program is on the Pyrovision screen: one the Host put there that still exists, or
    /// what the platform counts (Linux: a full-screen window there, one covering it as a
    /// borderless game does, or any XWayland window there; a maximized one doesn't count).
    /// Its size is then kept and the encoder scales (game-screen-resize-crash.md §3 item 1).
    /// When the windows can't be read the answer is yes: a needless "keep" costs scaling, a
    /// wrong "resize" can crash a game.
    async fn program_on_screen(&self) -> bool {
        let moved: Vec<String> = self.0.rt.lock().unwrap().moved.keys().cloned().collect();
        let p = self.0.platform.clone();
        blocking(move || {
            // A moved window that closed since no longer counts
            let ws = p.windows.list()?;
            if moved.iter().any(|id| ws.iter().any(|w| &w.id == id)) {
                return Ok(true);
            }
            p.windows.program_on_output(SCREEN_NAME)
        })
        .await
        .unwrap_or(true)
    }

    /// Switch the stream to a source (§1.1). Returns once the engine was asked;
    /// `source_changed` follows when the switch is confirmed live. Every device streaming
    /// sees the new source (one capture is shared).
    pub async fn select(&self, source: SourceRef) -> Result<SourceRef> {
        self.select_for(source, None).await
    }

    /// [`Host::select`] asked by a device: "Match TV" sizes the Pyrovision screen to the
    /// stream of `prefer` (its engine client uuid) when it streams.
    pub async fn select_for(&self, source: SourceRef, prefer: Option<String>) -> Result<SourceRef> {
        self.select_for_device(source, prefer, None).await
    }

    /// [`Host::select_for`] from a link device (`device`: its id): with no stream yet, the
    /// device's recorded display sizes a new Pyrovision screen.
    pub async fn select_for_device(
        &self,
        source: SourceRef,
        prefer: Option<String>,
        device: Option<String>,
    ) -> Result<SourceRef> {
        let _guard = self.0.switch_lock.lock().await;
        self.select_locked(source, prefer, device, Pick::User).await
    }

    /// [`Host::select_for_device`] for an app's window (`idle`: [`Pick::App`]). Its device
    /// doesn't ask again in its stream, so the window is staged where a program pick isn't.
    pub(super) async fn select_app_window(
        &self,
        source: SourceRef,
        device: Option<String>,
        idle: bool,
    ) -> Result<SourceRef> {
        let _guard = self.0.switch_lock.lock().await;
        self.select_locked(source, None, device, Pick::App { idle })
            .await
    }

    /// [`Host::select_for_device`] with the switch lock held.
    async fn select_locked(
        &self,
        source: SourceRef,
        prefer: Option<String>,
        device: Option<String>,
        pick: Pick,
    ) -> Result<SourceRef> {
        if source.kind == SourceKind::Screen {
            // Also when this pick is refused below: the program is no longer wanted
            if self.drop_stage(device.as_deref()) {
                self.emit(Event::Sources);
            }
            let source = SourceRef {
                kind: SourceKind::Screen,
                id: SCREEN_SOURCE_ID.to_string(),
            };
            let (name, before) = self.select_screen_locked(prefer.as_deref()).await?;
            self.emit(Event::Sources);
            self.spawn_confirm(source.clone(), name, before);
            return Ok(source);
        }
        let mut snap = self.snapshot().await?;
        match source.kind {
            SourceKind::Screen => unreachable!("handled above"),
            SourceKind::Display => {
                let mon = Self::find_display(&snap, &source.id).ok_or_else(|| {
                    Error::not_found("That monitor isn't available. Pick another, or try again.")
                })?;
                // Also when this pick is refused below: the program is no longer wanted
                if self.drop_stage(device.as_deref()) {
                    self.emit(Event::Sources);
                }
                let engine = self.engine();
                let session = engine.session().await?;
                if !session.streaming() {
                    return Err(Error::no_session());
                }
                if self.0.platform.outputs.fixed_capture() {
                    // The engine already shows the one screen: nothing to switch, nothing
                    // to move (a switch would rebuild its capture on every stream start)
                    {
                        let mut rt = self.0.rt.lock().unwrap();
                        rt.selected = Some(source.clone());
                        rt.staged = false;
                        rt.foreground_owed = None;
                    }
                    self.emit(Event::Sources);
                    let name = session.display.clone().unwrap_or_default();
                    // No frame count to compare: it is live once the session streams
                    self.spawn_confirm(source.clone(), name, 0);
                    return Ok(source);
                }
                let name = self.engine_name_for(&mon).await?;
                let before = engine.stats().await.map(|s| s.frames_sent).unwrap_or(0);
                // "Monitor N": that real monitor as it is, with the user's windows home on it
                self.leave_screen_desktop(&mon.connector).await;
                engine.switch_display(&name).await?;
                {
                    let mut rt = self.0.rt.lock().unwrap();
                    rt.selected = Some(source.clone());
                    rt.staged = false;
                    if rt.stage.is_none() {
                        rt.foreground_owed = None;
                    }
                }
                self.emit(Event::Sources);
                self.spawn_confirm(source.clone(), name, before);
            }
            SourceKind::Program => {
                let win = snap
                    .windows
                    .iter()
                    .find(|w| w.id == source.id)
                    .cloned()
                    .ok_or_else(|| Error::not_found("Unknown program"))?;
                let engine = self.engine();
                let mut session = engine.session().await.ok();
                let makes_virtual = self.0.platform.outputs.engine_makes_virtual();
                let stage = || {
                    makes_virtual.then(|| Stage {
                        source: source.clone(),
                        device: device.clone(),
                        at: Instant::now(),
                        no_display_since: None,
                    })
                };
                let streaming =
                    |s: &Option<EngineSession>| s.as_ref().is_some_and(|s| s.streaming());
                let own = |s: &Option<EngineSession>| {
                    s.as_ref()
                        .is_some_and(|s| self.streams_to(s, device.as_deref()))
                };
                // Picked with no stream: for the picking device's stream only. Picked while
                // another device streams, it switches that stream (link v1.7)
                let waits = match pick {
                    Pick::User => !streaming(&session),
                    Pick::App { idle } => idle || !streaming(&session),
                    Pick::Staged => true,
                    Pick::Resumed => false,
                };
                let is_app = matches!(pick, Pick::App { .. });
                if makes_virtual
                    && waits
                    && (!own(&session) || is_app && !self.virtual_ready().await)
                {
                    if pick == Pick::User
                        && device
                            .as_deref()
                            .is_some_and(|d| !self.has_engine_client(d))
                    {
                        // Its stream couldn't be told from another device's. On this answer
                        // the TV app starts its stream and picks again
                        return Err(Error::no_session());
                    }
                    // The engine makes the display when the stream starts: `show_stage`
                    // puts the program there. Not before, even on a display an app keeps:
                    // another device's stream would show it, or nobody would see it
                    let before = {
                        let mut rt = self.0.rt.lock().unwrap();
                        let before = (
                            rt.selected.replace(source.clone()),
                            rt.staged,
                            std::mem::replace(&mut rt.stage, stage()),
                        );
                        rt.staged = true;
                        before
                    };
                    // Asked again: a stream that started before `staged` was set found
                    // nothing to show
                    session = engine.session().await.ok();
                    let own = own(&session);
                    if !own || !self.virtual_ready().await {
                        if streaming(&session) && !own {
                            // Another device's: `selected` is that stream's
                            let mut rt = self.0.rt.lock().unwrap();
                            rt.staged = false;
                            rt.selected = before.0.filter(|_| !before.1);
                        }
                        crate::hlog!(
                            "pyrovision: program {} staged for the next stream",
                            source.id
                        );
                        self.emit(Event::Sources);
                        return Ok(source);
                    }
                    {
                        let mut rt = self.0.rt.lock().unwrap();
                        (rt.selected, rt.staged, rt.stage) = before;
                    }
                    snap = self.snapshot().await?;
                }
                // Also when this pick can't be shown: the one before it is no longer wanted
                if matches!(pick, Pick::User | Pick::App { .. })
                    && self.drop_stage(device.as_deref())
                {
                    self.emit(Event::Sources);
                }
                if makes_virtual && pick == Pick::User {
                    if let (Some(s), Some(d)) = (&session, &device) {
                        if self.display_may_come(s, d) && !self.virtual_ready().await {
                            // The TV app picks again on this answer
                            return Err(Error::no_session());
                        }
                    }
                }
                self.put_on_screen(
                    &snap,
                    &win,
                    session.as_ref(),
                    prefer.as_deref(),
                    device.as_deref(),
                )
                .await?;
                // Asked again: the TV selects a program and starts the stream at the same
                // time, and setting up the screen takes seconds, so the stream may have
                // started (and on_stream_start found nothing staged) in the meantime.
                let session = engine.session().await.ok().or(session);
                let streaming = session.as_ref().is_some_and(|s| s.streaming());
                crate::hlog!(
                    "pyrovision: program {} on the screen ({})",
                    source.id,
                    if streaming {
                        "streaming: switching"
                    } else {
                        "staged for the next stream"
                    }
                );
                {
                    let mut rt = self.0.rt.lock().unwrap();
                    if pick != Pick::Resumed && !streaming {
                        rt.stage = stage();
                    }
                    rt.selected = Some(source.clone());
                    rt.staged = !streaming;
                }
                self.emit(Event::Sources);
                if streaming {
                    let snap = self.snapshot().await?;
                    let screen = snap
                        .monitors
                        .iter()
                        .find(|m| m.connector == SCREEN_NAME)
                        .cloned()
                        .ok_or_else(|| Error::internal("The device's display vanished"))?;
                    let name = self.engine_name_for(&screen).await?;
                    let before = engine.stats().await.map(|s| s.frames_sent).unwrap_or(0);
                    let on_screen = session
                        .as_ref()
                        .and_then(|s| s.display.as_deref())
                        .is_some_and(|d| d == name);
                    if !on_screen {
                        crate::hlog!("pyrovision: engine -> {name}");
                        engine.switch_display(&name).await?;
                    }
                    self.focus_if_owed(&source.id).await;
                    self.spawn_confirm(source.clone(), name, before);
                }
            }
        }
        Ok(source)
    }

    /// Before the Pyrovision screen is created (§2.8 guard 3): when a physical monitor is
    /// dark (0x0) or asleep (DPMS off), wake the displays and wait up to `wake_wait` for
    /// every one to report DPMS on and a mode. Refuses (`conflict`, saying which monitor)
    /// when they don't come up; nothing is created then.
    async fn wake_then_wait(&self) -> Result<()> {
        let p = self.0.platform.clone();
        let first = blocking(move || p.outputs.list()).await?;
        if screen_guard(&first).is_ok() {
            return Ok(());
        }
        let before: HashSet<String> = first
            .iter()
            .filter(|m| !m.is_virtual && m.connector != SCREEN_NAME)
            .map(|m| m.connector.clone())
            .collect();
        let p = self.0.platform.clone();
        let _ = blocking(move || p.power.wake_displays()).await;
        let deadline = Instant::now() + self.0.opts.wake_wait + self.0.opts.wake_settle;
        // Up since when: every monitor lit, and every one listed before the wake listed
        let mut up_since: Option<Instant> = None;
        loop {
            let p = self.0.platform.clone();
            let now = blocking(move || p.outputs.list()).await?;
            let verdict = screen_guard(&now).and_then(|()| {
                let missing: Vec<&String> = before
                    .iter()
                    .filter(|c| !now.iter().any(|m| &m.connector == *c))
                    .collect();
                match missing.first() {
                    None => Ok(()),
                    Some(c) => Err(Error::conflict(format!(
                        "{c} is reconnecting after waking, so the device's display is not \
                         created now. Try again in a moment."
                    ))),
                }
            });
            match &verdict {
                Ok(()) => {
                    let since = *up_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= self.0.opts.wake_settle {
                        return Ok(());
                    }
                }
                Err(_) => up_since = None,
            }
            if Instant::now() >= deadline {
                let e = verdict
                    .err()
                    .unwrap_or_else(|| Error::conflict("The monitors didn't settle after waking"));
                crate::hlog!("pyrovision: the monitors didn't wake: {}", e.full());
                return Err(e);
            }
            tokio::time::sleep(self.0.opts.wake_poll).await;
        }
    }

    /// Create the Pyrovision screen if needed, send the previous program home and
    /// put this window on the screen, borderless fullscreen.
    async fn put_on_screen(
        &self,
        snap: &Snapshot,
        win: &Window,
        session: Option<&EngineSession>,
        prefer: Option<&str>,
        device: Option<&str>,
    ) -> Result<()> {
        let p = self.0.platform.clone();
        let mode = self.screen_mode(session, prefer, device);
        let exists = snap.monitors.iter().any(|m| m.connector == SCREEN_NAME);
        if !exists {
            // Guards first, the state file before it is made, then the watchdog
            self.create_screen(mode, false).await?;
        }
        let others: Vec<(String, Placement)> = {
            let rt = self.0.rt.lock().unwrap();
            rt.moved
                .iter()
                .filter(|(id, _)| *id != &win.id)
                .map(|(id, pl)| (id.clone(), pl.clone()))
                .collect()
        };
        let already = self.0.rt.lock().unwrap().moved.contains_key(&win.id);
        // Already there, full screen (a stream starting again after a quick reconnect):
        // nothing moves or resizes under it
        let in_place = already && win.monitor == SCREEN_NAME && win.fullscreen;
        let placement = Placement::of(win);
        let win_id = win.id.clone();
        let other_ids: Vec<String> = others.iter().map(|(id, _)| id.clone()).collect();
        blocking(move || {
            for (id, pl) in &others {
                // The window may be gone; that's fine.
                let _ = p.windows.restore(id, pl);
            }
            if in_place {
                return Ok(());
            }
            // The desktop's bar on a screen made a moment ago would map over the program
            // (virtual-display-default.md "The bar over a program")
            if let Err(e) = p.windows.wait_for_screen_panels(SCREEN_NAME) {
                crate::hlog!(
                    "pyrovision: couldn't check the screen's panels: {}",
                    e.full()
                );
            }
            p.windows.move_to_output(&win_id, SCREEN_NAME)?;
            p.windows.set_fullscreen(&win_id, true)
        })
        .await?;
        {
            let mut rt = self.0.rt.lock().unwrap();
            for id in &other_ids {
                rt.moved.remove(id);
            }
            if !already {
                rt.moved.insert(win.id.clone(), placement);
                // Newly on the screen: its first stream gives it the keyboard
                rt.focus_owed = Some(win.id.clone());
            }
            rt.drop_focus_owed_gone();
        }
        self.save_vd();
        Ok(())
    }

    /// The first stream that shows a program the Host just put on the screen: the program
    /// gets the keyboard focus and the pointer goes to the screen, so what the TV types
    /// reaches it (virtual-display-default.md §2.2). Both: under `follow_mouse = 0` a warp
    /// alone doesn't focus. Once per placement, taken under the lock, so a pick and the
    /// stream start's re-select can't both do it; a reconnect finds nothing owed. A failure
    /// is only logged. Windows: not done (the engine's display; nothing changes there).
    async fn focus_if_owed(&self, window_id: &str) {
        if self.0.platform.outputs.engine_makes_virtual() {
            return;
        }
        let owed = {
            let mut rt = self.0.rt.lock().unwrap();
            if rt.focus_owed.as_deref() == Some(window_id) {
                rt.focus_owed.take()
            } else {
                None
            }
        };
        let Some(id) = owed else {
            return;
        };
        let p = self.0.platform.clone();
        let host = self.clone();
        let _ = blocking(move || {
            // Where the desk's focus was, for when the program goes home (the first take only)
            if host.0.rt.lock().unwrap().desk_focus.is_none() {
                let desk = p.outputs.list().ok().and_then(|ms| {
                    ms.into_iter()
                        .find(|m| m.focused && !m.is_virtual && m.connector != SCREEN_NAME)
                        .map(|m| m.connector)
                });
                let mut rt = host.0.rt.lock().unwrap();
                if rt.desk_focus.is_none() {
                    rt.desk_focus = desk;
                }
            }
            if let Err(e) = p.windows.focus_window(&id) {
                crate::hlog!("pyrovision: couldn't focus {id}: {}", e.full());
            }
            if let Err(e) = p.windows.warp_cursor(SCREEN_NAME) {
                crate::hlog!("pyrovision: couldn't move the pointer: {}", e.full());
            }
            Ok(())
        })
        .await;
    }

    /// Send every program we moved back where it came from. Returns whether there was any.
    async fn restore_programs(&self) -> bool {
        let (moved, desktop_ws) = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.resume = None;
            rt.focus_owed = None;
            let desktop_ws = rt
                .vd
                .as_ref()
                .and_then(|s| s.workspace.as_ref())
                .filter(|w| w.on_screen)
                .map(|w| w.id.clone());
            let moved: Vec<(String, Placement)> = rt.moved.drain().collect();
            (moved, desktop_ws)
        };
        if moved.is_empty() {
            return false;
        }
        self.save_vd();
        let p = self.0.platform.clone();
        let _ = blocking(move || {
            for (id, pl) in &moved {
                let _ = p.windows.restore(id, pl);
            }
            // A home workspace that had gone (Hyprland drops an empty one no monitor shows)
            // is made again on the window's monitor, the screen, and would land on whichever
            // desk monitor Hyprland picks when the screen goes: it goes to its own, hidden
            let gone: Vec<&Placement> = match p.windows.list() {
                Ok(now) => moved
                    .iter()
                    .filter(|(id, pl)| {
                        pl.monitor != SCREEN_NAME
                            && desktop_ws.as_deref() != Some(pl.workspace.as_str())
                            && now.iter().any(|w| {
                                &w.id == id
                                    && w.monitor == SCREEN_NAME
                                    && w.workspace == pl.workspace
                            })
                    })
                    .map(|(_, pl)| pl)
                    .collect(),
                Err(_) => Vec::new(),
            };
            for pl in gone {
                if let Err(e) = p.windows.move_workspace(&pl.workspace, &pl.monitor) {
                    crate::hlog!(
                        "pyrovision: workspace {} didn't go back to {}: {}",
                        pl.workspace,
                        pl.monitor,
                        e.full()
                    );
                }
            }
            Ok(())
        })
        .await;
        self.emit(Event::Sources);
        true
    }

    fn spawn_confirm(&self, source: SourceRef, engine_name: String, frames_before: u64) {
        let host = self.clone();
        tokio::spawn(async move {
            let live = host.confirm_live(&engine_name, frames_before).await;
            host.emit(Event::SourceChanged { source, live });
            host.poll_status().await;
        });
    }

    /// Auto stream refresh: the engine captures the expected display and frames flow. With a
    /// fixed capture nothing was switched and whatever the engine captures is the one display:
    /// live once its session reads as streaming, whatever it calls its display and whether or
    /// not new frames were sent (a still screen under a capture that sends only on change
    /// would otherwise read as a failed switch on every start).
    async fn confirm_live(&self, engine_name: &str, frames_before: u64) -> bool {
        let deadline = Instant::now() + self.0.opts.confirm_timeout;
        let engine = self.engine();
        let fixed = self.0.platform.outputs.fixed_capture();
        loop {
            if fixed {
                if engine.session().await.is_ok_and(|s| s.streaming()) {
                    return true;
                }
            } else {
                let (session, stats) = tokio::join!(engine.session(), engine.stats());
                if let (Ok(session), Ok(stats)) = (session, stats) {
                    let on_display = session.display.as_deref() == Some(engine_name);
                    if on_display && session.streaming() && stats.frames_sent > frames_before {
                        return true;
                    }
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(self.0.opts.confirm_poll).await;
        }
    }

    pub async fn rename_display(&self, id: &str, name: &str) -> Result<DisplayView> {
        let name = name.trim();
        if name.chars().count() > 40 {
            return Err(Error::bad_request("Use up to 40 characters."));
        }
        // The name reaches the window, the TVs and the log: the same characters as a
        // device's name are refused (line breaks, bidi controls)
        if name.chars().any(crate::pairing::unsafe_char) {
            return Err(Error::bad_request("Use plain text without line breaks."));
        }
        let snap = self.snapshot().await?;
        if Self::find_display(&snap, id).is_none() {
            return Err(Error::not_found(
                "That monitor isn't available. Pick another, or try again.",
            ));
        }
        self.0.store.update(|c| {
            let e = c.displays.entry(id.to_string()).or_default();
            e.name = (!name.is_empty()).then(|| name.to_string());
        })?;
        self.emit(Event::Sources);
        self.display_details(&snap)
            .into_iter()
            .find(|d| d.view.id == id)
            .map(|d| d.view)
            .ok_or_else(|| {
                Error::not_found("That monitor isn't available. Pick another, or try again.")
            })
    }

    /// Whether the user hid display `id` from the devices. The link then answers it as a
    /// display that isn't there (select, rename, thumbnail); the window still reaches it.
    pub fn display_hidden(&self, id: &str) -> bool {
        self.0
            .store
            .read(|c| c.displays.get(id).is_some_and(|d| d.hidden))
    }

    pub async fn set_display_hidden(&self, id: &str, hidden: bool) -> Result<()> {
        let snap = self.snapshot().await?;
        if Self::find_display(&snap, id).is_none() {
            return Err(Error::not_found(
                "That monitor isn't available. Pick another, or try again.",
            ));
        }
        self.0.store.update(|c| {
            let e: &mut DisplaySettings = c.displays.entry(id.to_string()).or_default();
            e.hidden = hidden;
        })?;
        self.emit(Event::Sources);
        Ok(())
    }

    /// Change the Pyrovision screen. Mid-stream this resizes the output and refreshes
    /// the stream (§1.1). Returns true when the change was saved but waits for the next time
    /// the screen is made (a program runs on it), so the UI can say so.
    pub async fn set_screen(&self, screen: ScreenSettings) -> Result<bool> {
        if !FPS_CHOICES.contains(&screen.fps) {
            return Err(Error::bad_request("Pick 30, 60 or 120 fps."));
        }
        if !screen.match_tv && !SCREEN_PRESETS.contains(&[screen.width, screen.height]) {
            return Err(Error::bad_request("Pick one of the listed sizes."));
        }
        let _guard = self.0.switch_lock.lock().await;
        let old = self.screen_settings();
        let changes_mode = old.fps != screen.fps
            || old.match_tv != screen.match_tv
            || (!screen.match_tv && (old.width, old.height) != (screen.width, screen.height));
        let makes_virtual = self.0.platform.outputs.engine_makes_virtual();
        // Never resize the screen under a program (game-screen-resize-crash.md §3 item 1):
        // the setting is saved and the screen takes it the next time it is made
        let mut defer = false;
        if changes_mode && !makes_virtual {
            let p = self.0.platform.clone();
            let exists = blocking(move || p.outputs.list())
                .await?
                .iter()
                .any(|m| m.connector == SCREEN_NAME);
            defer = exists && self.program_on_screen().await;
        }
        self.0.store.update(|c| {
            c.screen.fps = screen.fps;
            c.screen.match_tv = screen.match_tv;
            if !screen.match_tv {
                c.screen.width = screen.width;
                c.screen.height = screen.height;
            }
            // "Match TV" is the screen at the device's size; a size is the "Fixed" choice.
            // A PC monitor choice stays (programs still get a screen).
            if c.stream_screen.policy != crate::store::ScreenPolicy::Monitor {
                c.stream_screen.policy = if screen.match_tv {
                    crate::store::ScreenPolicy::Match
                } else {
                    crate::store::ScreenPolicy::Fixed
                };
            }
        })?;
        self.emit(Event::Sources);
        if makes_virtual {
            // The engine makes and sizes the device's screen (Windows): the fixed size goes
            // into its config (`dd_manual_resolution`); the Host never modesets its display
            // (windows-new-features.md §4 g)
            drop(_guard);
            self.sync_engine_screen().await;
            return Ok(false);
        }
        if defer {
            crate::hlog!(
                "pyrovision: a program runs on the TV screen; its new size applies the next time \
                 the screen is made"
            );
            return Ok(true);
        }
        let snap = self.snapshot().await?;
        let Some(cur) = snap.monitors.iter().find(|m| m.connector == SCREEN_NAME) else {
            return Ok(false);
        };
        let engine = self.engine();
        let session = engine.session().await.ok();
        let mode = self.screen_mode(session.as_ref(), None, None);
        if cur.width == mode.width
            && cur.height == mode.height
            && old.refresh() == mode.refresh
            && (cur.refresh - mode.refresh as f64).abs() < 1.0
        {
            return Ok(false);
        }
        let p = self.0.platform.clone();
        blocking(move || p.outputs.set_virtual_mode(mode)).await?;
        let selected = self.0.rt.lock().unwrap().selected.clone();
        let streaming = session.as_ref().is_some_and(|s| s.streaming());
        if let (true, Some(sel)) = (streaming, selected) {
            if sel.kind == SourceKind::Program {
                // Re-select the screen so the engine re-initialises capture at the new size.
                let name = self.engine_name_for(cur).await?;
                let before = engine.stats().await.map(|s| s.frames_sent).unwrap_or(0);
                engine.switch_display(&name).await?;
                self.spawn_confirm(sel, name, before);
            }
        }
        Ok(false)
    }

    // ------------------------------------------------------------ status

    async fn engine_version(&self, engine: &EngineClient) -> Option<String> {
        if let Some(v) = self.0.rt.lock().unwrap().engine_version.clone() {
            return Some(v);
        }
        let v = engine
            .config()
            .await
            .ok()
            .and_then(|c| c.get("version").and_then(|v| v.as_str()).map(String::from));
        self.0.rt.lock().unwrap().engine_version = v.clone();
        v
    }

    fn build_status(
        &self,
        session: &EngineSession,
        stats: Option<&EngineStats>,
        monitors: Option<&[Monitor]>,
        version: Option<String>,
    ) -> Status {
        let streaming = session.streaming();
        let (selected, desktop) = {
            let rt = self.0.rt.lock().unwrap();
            (rt.selected.clone(), rt.vd_desktop)
        };
        let on_screen = monitors
            .and_then(|monitors| monitors.iter().find(|m| m.connector == SCREEN_NAME))
            .is_some_and(|m| {
                session.display.as_deref() == Some(m.connector.as_str())
                    || m.engine_name.is_some() && session.display == m.engine_name
            });
        let fixed = monitors
            .filter(|_| self.0.platform.outputs.fixed_capture())
            .and_then(|monitors| {
                let phys = Self::physical(monitors);
                phys.first().map(|m| SourceRef {
                    kind: SourceKind::Display,
                    id: names::edid_key(m, &phys),
                })
            })
            // Hidden from the TVs (host.json): not named, as `/v1/sources` doesn't list it
            .filter(|s| !self.display_hidden(&s.id));
        let source = if !streaming {
            None
        } else if self.0.platform.outputs.fixed_capture() {
            // The one screen the engine captures, whatever name it gives it (none when hidden)
            fixed
        } else if selected.is_some() {
            selected
        } else if desktop && on_screen {
            Some(SourceRef {
                kind: SourceKind::Screen,
                id: SCREEN_SOURCE_ID.to_string(),
            })
        } else {
            // Derive it from the engine's display.
            monitors.and_then(|monitors| {
                let phys = Self::physical(monitors);
                let disp = session.display.as_deref()?;
                phys.iter()
                    .find(|m| m.connector == disp || m.engine_name.as_deref() == Some(disp))
                    .map(|m| SourceRef {
                        kind: SourceKind::Display,
                        id: names::edid_key(m, &phys),
                    })
            })
        };
        let info = session
            .sessions
            .iter()
            .find(|s| s.state == "running")
            .or_else(|| session.sessions.first());
        let session_status = if streaming {
            info.map(|i| SessionStatus {
                client_name: shown_client_name(&i.client_name),
                app: session.app.as_ref().map(|a| a.name.clone()),
                width: i.width,
                height: i.height,
                fps: i.fps,
                codec: i.codec.clone(),
                bitrate_kbps: i.encoder_bitrate_kbps,
            })
        } else {
            None
        };
        let latency = if streaming {
            stats.and_then(|s| s.host_latency_ms).map(|l| Latency {
                host_avg: l.avg,
                host_max: l.max,
            })
        } else {
            None
        };
        let client = if streaming {
            self.latest_client_stats()
        } else {
            None
        };
        let sessions = if streaming {
            self.stream_sessions(session, stats)
        } else {
            Vec::new()
        };
        Status {
            streaming,
            engine: EngineStatus {
                running: true,
                version,
                state: EngineState::Running,
            },
            source,
            session: session_status,
            client,
            launch: None,
            health: if streaming {
                HealthLevel::from_host_avg(latency.as_ref().map(|l| l.host_avg))
            } else {
                HealthLevel::Unknown
            },
            latency_ms: latency,
            sessions,
            screen: Some(ScreenStatus {
                active: streaming
                    && desktop
                    && on_screen
                    && self.0.rt.lock().unwrap().selected.is_none(),
                mode: monitors
                    .and_then(|monitors| monitors.iter().find(|m| m.connector == SCREEN_NAME))
                    .map(|m| ScreenMode {
                        width: m.width,
                        height: m.height,
                        refresh: m.refresh.round() as u32,
                    }),
                // No screen on this desktop: a PC monitor, whatever is stored (as `link_screen`)
                policy: if self.0.platform.outputs.makes_screen() {
                    self.screen_choice(None).policy
                } else {
                    crate::store::ScreenPolicy::Monitor
                }
                .as_str()
                .to_string(),
            }),
            fullscreen_game: None,
            update: None,
            engine_makes_screen: false,
        }
    }

    /// Every running session with its device (link v1.7): the paired device whose engine
    /// client it is, that device's name and latest report, and the session's own host
    /// latency (engine release 9; with an older engine the total, when it is the only one).
    fn stream_sessions(
        &self,
        session: &EngineSession,
        stats: Option<&EngineStats>,
    ) -> Vec<StreamSession> {
        let devices: Vec<(String, String, String)> = self.0.store.read(|c| {
            c.devices
                .iter()
                .filter_map(|d| {
                    let uuid = d.engine_client_uuid.clone()?;
                    Some((d.device_id.clone(), d.device_name.clone(), uuid))
                })
                .collect()
        });
        let running: Vec<&EngineSessionInfo> = session
            .sessions
            .iter()
            .filter(|s| s.state != "stopped" && s.state != "stopping")
            .collect();
        let latency = |w: &crate::engine::LatencyWindow| Latency {
            host_avg: w.avg,
            host_max: w.max,
        };
        running
            .iter()
            .map(|i| {
                let uuid = (!i.client_uuid.is_empty()).then(|| i.client_uuid.clone());
                let device = uuid
                    .as_deref()
                    .and_then(|u| devices.iter().find(|d| d.2 == u));
                let own = i.host_latency_ms.as_ref().or_else(|| {
                    let uuid = uuid.as_deref()?;
                    stats?
                        .sessions
                        .iter()
                        .find(|s| s.client_uuid == uuid)?
                        .host_latency_ms
                        .as_ref()
                });
                let host_latency_ms = match own {
                    Some(w) => Some(latency(w)),
                    // An engine before release 9: the total is this session's own only
                    // when it is the only one
                    None if running.len() == 1 && stats.is_some_and(|s| s.sessions.is_empty()) => {
                        stats.and_then(|s| s.host_latency_ms.as_ref()).map(latency)
                    }
                    None => None,
                };
                let client = device.and_then(|d| self.client_stats_of(&d.0));
                StreamSession {
                    client_name: device
                        .map(|d| d.1.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| shown_client_name(&i.client_name)),
                    width: i.width,
                    height: i.height,
                    fps: i.fps,
                    codec: i.codec.clone(),
                    bitrate_kbps: i.encoder_bitrate_kbps,
                    host_latency_ms,
                    client,
                    you: false,
                    client_uuid: uuid,
                    device_id: device.map(|d| d.0.clone()),
                    address: i
                        .client_address
                        .parse::<std::net::IpAddr>()
                        .map(|ip| ip.to_canonical().to_string())
                        .unwrap_or_else(|_| i.client_address.clone()),
                }
            })
            .collect()
    }

    /// `GET /v1/status`.
    pub async fn status(&self) -> Status {
        let mut status = self.status_of_engine().await;
        status.launch = self.current_launch();
        status
    }

    async fn status_of_engine(&self) -> Status {
        let engine = self.engine();
        // The answer (or its absence) is as of when it was asked: a connection that took
        // its whole timeout (Windows' closed loopback port) doesn't age the restart note
        let asked = Instant::now();
        // Windows: a stopped engine's closed loopback port takes about 2 s to refuse, so after
        // the API stopped answering the service manager is asked first (one `sc query`), and
        // nothing connects while it says the service is stopped. Linux refuses at once: there
        // the API is asked first, as before.
        let p = self.0.platform.clone();
        if p.engine.ask_service_first() && self.0.rt.lock().unwrap().api_unreachable {
            let service = blocking(move || Ok(p.engine.run_state()))
                .await
                .ok()
                .flatten();
            if service.as_ref().map(|s| s.phase) == Some(ServicePhase::Stopped) {
                return self.offline_status(false, asked, Some(service)).await;
            }
        }
        let (session, stats) = tokio::join!(engine.session(), engine.stats());
        match session {
            Err(e) => {
                let answered = !crate::engine::is_not_reachable(&e);
                self.offline_status(answered, asked, None).await
            }
            Ok(session) => {
                {
                    let mut rt = self.0.rt.lock().unwrap();
                    rt.api_down_since = None;
                    rt.api_unreachable = false;
                    rt.drivers.engine_is_back(engine.start_mark());
                }
                self.host_restart(true, asked);
                let version = self.engine_version(&engine).await;
                // Only the monitors: the status never reads the windows, and listing them
                // costs two more Hyprland queries and a /proc walk every second of a stream
                // (optimization audit H01-host-rs-02)
                let monitors = if session.streaming() {
                    let p = self.0.platform.clone();
                    blocking(move || p.outputs.list()).await.ok()
                } else {
                    None
                };
                {
                    let mut rt = self.0.rt.lock().unwrap();
                    rt.engine_app = session.app.as_ref().map(|a| a.name.clone());
                    rt.engine_has_sessions = !session.sessions.is_empty();
                }
                let mut status =
                    self.build_status(&session, stats.ok().as_ref(), monitors.as_deref(), version);
                if !status.streaming && self.0.platform.outputs.engine_makes_virtual() {
                    status.fullscreen_game = self.fullscreen_game().await;
                }
                status
            }
        }
    }

    /// The status when the API gave no session: `answered` is any HTTP answer. `service`: the
    /// service manager's view when it was already asked (`Some`), else it is asked here when
    /// that can add anything.
    async fn offline_status(
        &self,
        answered: bool,
        asked: Instant,
        service: Option<Option<ServiceRunState>>,
    ) -> Status {
        {
            let mut rt = self.0.rt.lock().unwrap();
            rt.engine_version = None;
            rt.api_unreachable = !answered;
            if answered {
                rt.api_down_since = None;
            }
        }
        let host = self.host_restart(answered, asked);
        let mut status = Status::offline();
        status.engine.state = if answered || host == HostRestart::InFlight {
            engine_state(answered, None, host, false)
        } else {
            // Only now ask the service manager (one `systemctl` a second at most): when the
            // engine answers, or the Host's command still runs, it adds nothing
            let service = match service {
                Some(s) => s,
                None => {
                    let p = self.0.platform.clone();
                    blocking(move || Ok(p.engine.run_state()))
                        .await
                        .ok()
                        .flatten()
                }
            };
            let looping = self.restart_loop(service.as_ref());
            engine_state(false, service.as_ref(), host, looping)
        };
        status
    }

    /// Whether systemd has been restarting the engine, with its API silent, for
    /// `engine_loop_limit`: the clock runs only while systemd's own view is `restarting`
    /// (a crash loop goes between activating and briefly active), and any other view, or
    /// an answer, stops it. So an engine first stopped for a while and then started is
    /// `restarting` from its start.
    fn restart_loop(&self, service: Option<&ServiceRunState>) -> bool {
        let restarting =
            engine_state(false, service, HostRestart::None, false) == EngineState::Restarting;
        let mut rt = self.0.rt.lock().unwrap();
        if !restarting {
            rt.api_down_since = None;
            return false;
        }
        let since = *rt.api_down_since.get_or_insert_with(Instant::now);
        since.elapsed() >= self.0.opts.engine_loop_limit
    }

    /// The Host is about to start or restart the engine itself: while its command runs,
    /// a down API reads `restarting`, also through the unit's stop phase.
    fn begin_engine_restart(&self) {
        self.0.rt.lock().unwrap().engine_restart = Some(RestartNote {
            since: Instant::now(),
            returned: false,
        });
        // The status loop leaves a slowed-down wait ([`engine_down_period`])
        self.0.wake.notify_one();
        self.poll_soon();
    }

    /// The command returned: after a success a down API still reads `restarting` (unless
    /// systemd says the unit is inactive or failed) until it answers again, for
    /// `engine_restart_grace` at most; a failure ends it at once.
    fn end_engine_restart(&self, ok: bool) {
        let mut rt = self.0.rt.lock().unwrap();
        rt.engine_restart = ok.then(|| RestartNote {
            since: Instant::now(),
            returned: true,
        });
        if ok {
            // A fresh start: a crash loop after it is timed from now
            rt.api_down_since = None;
        }
        drop(rt);
        self.poll_soon();
    }

    /// A returned start or restart noted since `began` counts from now (the work after the
    /// command, such as Health, doesn't use up its grace). An older note is left as it is.
    fn restamp_engine_restart(&self, began: Instant) {
        let mut rt = self.0.rt.lock().unwrap();
        if let Some(note) = rt.engine_restart.as_mut() {
            if note.returned && note.since >= began {
                note.since = Instant::now();
            }
        }
    }

    /// The engine is being stopped, or the Host quits: no restart is under way.
    fn clear_engine_restart(&self) {
        self.0.rt.lock().unwrap().engine_restart = None;
    }

    /// Where a start or restart the Host asked for is, after an API call that `answered`
    /// (any HTTP answer) or not. Once its command returned, an answer after
    /// `engine_restart_settle` ends it, and so does the grace running out with no fix running.
    /// Its age is taken at `asked`, when that API call was sent (a call sent before the note
    /// began counts as at its start).
    fn host_restart(&self, answered: bool, asked: Instant) -> HostRestart {
        let mut rt = self.0.rt.lock().unwrap();
        let Some(note) = rt.engine_restart else {
            return HostRestart::None;
        };
        let age = asked.saturating_duration_since(note.since);
        if !note.returned {
            if age >= RESTART_IN_FLIGHT_MAX {
                rt.engine_restart = None;
                return HostRestart::None;
            }
            return HostRestart::InFlight;
        }
        // A running fix's Health can outlast the grace, and the restart counts from after it
        // (`restamp_engine_restart`): a status check meanwhile doesn't end it
        if (age >= self.0.opts.engine_restart_grace && rt.fixes_running.is_empty())
            || (answered && age >= self.0.opts.engine_restart_settle)
        {
            rt.engine_restart = None;
            return HostRestart::None;
        }
        HostRestart::Returned
    }

    /// Whether an answer to a call sent at `asked` may still come from the engine a restart the
    /// Host asked for is about to end (its own restart returns before it goes down).
    fn restart_settling(&self, asked: Instant) -> bool {
        self.0.rt.lock().unwrap().engine_restart.is_some_and(|n| {
            !n.returned
                || asked.saturating_duration_since(n.since) < self.0.opts.engine_restart_settle
        })
    }

    /// One status tick, then the link key to an engine that doesn't hold it yet.
    pub async fn poll_status(&self) {
        if self.tick_status().await {
            self.tell_engine_link_identity().await;
        }
    }

    /// Detect stream start/stop, run the power watchdog and send `status` events (every tick
    /// while streaming, on change otherwise). Returns whether the engine runs.
    async fn tick_status(&self) -> bool {
        let _guard = self.0.status_lock.lock().await;
        let status = self.status().await;
        let (was, changed) = {
            let rt = self.0.rt.lock().unwrap();
            (rt.streaming, rt.status.as_ref() != Some(&status))
        };
        let expired = self.expire_stage() && !status.streaming && !was;
        let mut guard = None;
        if self.0.platform.outputs.engine_makes_virtual() && (expired || !status.streaming && was) {
            // A pick under way finishes first, so what is decided here knows of it
            guard = Some(self.0.switch_lock.lock().await);
            if self.engine().session().await.is_ok_and(|s| s.streaming()) {
                // A stream started meanwhile, and the pick may be on it: left to the next
                // tick, as an end between two ticks
                return status.engine.running;
            }
        }
        if expired {
            // The last stream's end left the window of an app picked again open for it
            self.apply_on_end().await;
        }
        // A pick the last start didn't have: its stream ended and started again between two
        // ticks, or its device joined another's stream
        let mut late = false;
        if status.streaming && !was {
            self.on_stream_start().await;
        } else if !status.streaming && was {
            self.on_stream_end().await;
        } else if status.streaming {
            let shown = self.show_stage().await;
            late = matches!(shown, StageShown::Shown | StageShown::Not);
            if late {
                self.foreground_at_stream_start(shown == StageShown::Shown)
                    .await;
            }
        }
        drop(guard);
        // Once the engine answers with no stream: what a Host that quit or crashed mid-stream
        // left on (GNOME: its stay-awake holder, bound to the engine, which kept running)
        if !status.streaming
            && status.engine.running
            && !std::mem::replace(&mut self.0.rt.lock().unwrap().power_cleaned, true)
        {
            let p = self.0.platform.clone();
            if let Err(e) = blocking(move || p.power.clear_leftover()).await {
                crate::hlog!("pyrovision: couldn't undo an earlier stay-awake: {e}");
            }
        }
        // The stream start may have changed the source.
        let status = if status.streaming && (!was || late) {
            self.status().await
        } else {
            status
        };
        let ended = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.streaming = status.streaming;
            rt.status = Some(status.clone());
            rt.sessions.observe(&status, now_unix())
        };
        self.log_sessions(ended).await;
        self.reconcile_screen(&status).await;
        // The engine's screen first: what keeps it decides whether the hotkey stays
        self.tick_engine_screen(&status).await;
        self.tick_screen_input(&status).await;
        self.0.rt.lock().unwrap().ticked = true;
        let running = status.engine.running;
        if status.streaming || changed {
            self.emit(Event::Status(Box::new(status)));
        }
        running
    }

    /// Give the engine the link key's SPKI hash (patch 0261), which it keeps in memory only:
    /// once per engine start, and again when the key changes. The per-start API key tells the
    /// starts apart, as a restart between two polls never reads as down. The Host keeps no
    /// previous link key, so the list has one entry.
    async fn tell_engine_link_identity(&self) {
        let posted = {
            let Ok(_one) = self.0.link_identity_post.try_lock() else {
                return;
            };
            let id = self.link_identity();
            self.post_link_identity(&id).await;
            id
        };
        // Changed during the post, when the tick that wanted to send the new key found it busy
        if posted.spki_sha256 != self.link_identity().spki_sha256 {
            self.0.wake.notify_one();
        }
    }

    async fn post_link_identity(&self, id: &LinkIdentity) {
        let engine = self.engine();
        let start = || {
            engine
                .current_key()
                .map(|k| crate::util::sha256_hex(k.as_bytes()))
        };
        let spki = vec![link_identity::spki_hex(id)];
        let told = |start: &str| {
            self.0
                .rt
                .lock()
                .unwrap()
                .link_identity_told
                .as_ref()
                .is_some_and(|(s, l)| s == start && *l == spki)
        };
        if start().is_some_and(|s| told(&s)) {
            return;
        }
        // A post that fails may still have landed: nothing is known until one succeeds
        self.0.rt.lock().unwrap().link_identity_told = None;
        let r = engine.post_link_identity(&spki).await;
        // Read after the call: a 401 to it rereads the control file
        let Some(now) = start() else {
            return;
        };
        let done = match &r {
            Ok(()) => {
                crate::hlog!("pyrovision: the engine holds the link key");
                true
            }
            Err(e) if crate::engine::is_no_route(e) => {
                crate::hlog!(
                    "pyrovision: the engine at {} has no link-identity route; TVs prove the link key instead",
                    engine.base_url().unwrap_or_default()
                );
                true
            }
            // Anything but a refusal may pass: the next tick asks again
            Err(e) => crate::engine::is_refused(e),
        };
        let mut rt = self.0.rt.lock().unwrap();
        if let Err(e) = &r {
            if !crate::engine::is_no_route(e)
                && rt.link_identity_failure_logged.as_deref() != Some(now.as_str())
            {
                crate::hlog!(
                    "pyrovision: couldn't give the engine the link key: {}",
                    e.full()
                );
                rt.link_identity_failure_logged = Some(now.clone());
            }
        }
        if done {
            rt.link_identity_told = Some((now, spki));
        }
    }

    /// Append ended sessions to `sessions.jsonl` (when the Host keeps one).
    async fn log_sessions(&self, ended: Vec<SessionRecord>) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        if ended.is_empty() {
            return;
        }
        let r = blocking(move || {
            session_log::append(&dir.join(session_log::FILE), &ended, session_log::CAP_BYTES)
                .map_err(Error::from)
        })
        .await;
        if let Err(e) = r {
            crate::hlog!("pyrovision: can't write the session log: {e}");
        }
    }

    /// The Host is about to end a stream (`uuid`: one engine client; `None`: all), so the
    /// session log says the Host ended it. If the engine refuses, the note lapses after a
    /// few seconds.
    fn expect_session_end(&self, uuid: Option<&str>, outcome: Outcome) {
        self.0
            .rt
            .lock()
            .unwrap()
            .sessions
            .expect_end(uuid, outcome, now_unix());
    }

    /// [`Runtime::drop_stage`].
    fn drop_stage(&self, by: Option<&str>) -> bool {
        self.0.rt.lock().unwrap().drop_stage(by)
    }

    /// A staged program whose stream didn't come within `stage_ttl` is forgotten. Returns
    /// whether there was one.
    fn expire_stage(&self) -> bool {
        let old = self.0.rt.lock().unwrap().stage.as_ref().is_some_and(|s| {
            s.no_display_since.is_none() && s.at.elapsed() >= self.0.opts.stage_ttl
        });
        let expired = old && self.drop_stage(None);
        if expired {
            crate::hlog!("pyrovision: the staged program's stream didn't come; forgetting it");
            self.emit(Event::Sources);
        }
        expired
    }

    /// Whether `session` has a stream that a program picked by `device` with no stream may
    /// go to: any for a pick at the PC (`None`), else only the device's own. Stricter than
    /// [`Status::own_session`]: a known engine client is the only proof, and without one
    /// (an app launch) a stream counts only as the one from the device's address that no
    /// other device owns.
    fn streams_to(&self, session: &EngineSession, device: Option<&str>) -> bool {
        match device {
            Some(d) => self.own_stream(session, d).is_some(),
            None => session.streaming(),
        }
    }

    /// The stream of `device` ([`Self::streams_to`]).
    fn own_stream(&self, session: &EngineSession, device: &str) -> Option<StreamSession> {
        let sessions = self.stream_sessions(session, None);
        if self.has_engine_client(device) {
            return sessions
                .into_iter()
                .find(|s| s.device_id.as_deref() == Some(device));
        }
        let ip = self.0.store.read(|c| {
            let d = c.devices.iter().find(|d| d.device_id == device)?;
            Some(d.last_address?.to_canonical().to_string())
        });
        let mut at_its_address = sessions
            .into_iter()
            .filter(|s| s.device_id.is_none() && ip.as_deref() == Some(s.address.as_str()));
        let one = at_its_address.next();
        one.filter(|_| at_its_address.next().is_none())
    }

    /// Whether `device`'s own stream is so new that the engine's display may still come.
    fn display_may_come(&self, session: &EngineSession, device: &str) -> bool {
        self.own_stream(session, device).is_some_and(|s| {
            let rt = self.0.rt.lock().unwrap();
            rt.sessions
                .started_within(&s, self.0.opts.stage_display_wait)
        })
    }

    /// Whether the engine's display can take a program (Windows).
    async fn virtual_ready(&self) -> bool {
        let p = self.0.platform.clone();
        blocking(move || Ok(p.outputs.virtual_ready()))
            .await
            .unwrap_or(false)
    }

    /// Windows, while a stream runs: show the program staged for it, once the engine's
    /// display is listed (`stage_display_wait`). Another device's stream leaves it waiting
    /// for its own.
    async fn show_stage(&self) -> StageShown {
        if self.0.rt.lock().unwrap().stage.is_none() {
            return StageShown::NotForIt;
        }
        // A pick under way stages for a moment, then decides itself
        let _guard = self.0.switch_lock.lock().await;
        let device = match &self.0.rt.lock().unwrap().stage {
            Some(s) => s.device.clone(),
            None => return StageShown::Not,
        };
        // Asked again: the tick may have read the stream that ended just before the pick
        let Ok(session) = self.engine().session().await else {
            return StageShown::Not;
        };
        if !session.streaming() {
            return StageShown::Not;
        }
        let own = self.streams_to(&session, device.as_deref());
        let ready = !own || self.virtual_ready().await;
        let source = {
            let mut rt = self.0.rt.lock().unwrap();
            let since = rt.stage.as_ref().and_then(|s| s.no_display_since);
            if !own {
                if since.is_some() {
                    // Its stream ended while another one goes on
                    rt.drop_stage(None);
                }
                if std::mem::take(&mut rt.staged) {
                    rt.selected = None;
                }
                return StageShown::NotForIt;
            }
            if !ready && since.is_none_or(|t| t.elapsed() < self.0.opts.stage_display_wait) {
                if let (None, Some(s)) = (since, rt.stage.as_mut()) {
                    s.no_display_since = Some(Instant::now());
                    crate::hlog!(
                        "pyrovision: program {} waits for the engine's display",
                        s.source.id
                    );
                }
                // Not on the stream yet
                if std::mem::take(&mut rt.staged) {
                    rt.selected = None;
                }
                return StageShown::Waits;
            }
            match rt.stage.take() {
                Some(s) => s.source,
                None => return StageShown::Not,
            }
        };
        match self.select_locked(source, None, device, Pick::Staged).await {
            Ok(_) => StageShown::Shown,
            Err(e) => {
                crate::hlog!("pyrovision: couldn't apply the staged source: {e}");
                let mut rt = self.0.rt.lock().unwrap();
                rt.selected = None;
                rt.staged = false;
                StageShown::Not
            }
        }
    }

    async fn on_stream_start(&self) {
        crate::hlog!("pyrovision: stream started");
        if self.0.platform.outputs.engine_makes_virtual() {
            // Programs started from now on may end up on the engine's display. Not on the
            // Host's first tick: that stream may be older than the Host (then the saved
            // time, else unknown: every program counts)
            let set = {
                let mut rt = self.0.rt.lock().unwrap();
                let set = rt.ticked && rt.desktop_since.is_none();
                if set {
                    rt.desktop_since = Some(std::time::SystemTime::now());
                }
                set
            };
            if set {
                self.save_desktop_since();
            }
        }
        // A reconnect within the screen's hold: the apps stay, idle stays off. Before the
        // wait below, so a release settling meanwhile finds nothing owed
        self.0.rt.lock().unwrap().end_owed = false;
        let p = self.0.platform.clone();
        if let Err(e) = blocking(move || {
            let _ = p.power.wake_displays();
            p.power.begin_stream()
        })
        .await
        {
            crate::hlog!("pyrovision: stay-awake for the stream: {}", e.full());
        }
        self.0.rt.lock().unwrap().streaming = true;
        let shown = self.show_stage().await;
        if shown != StageShown::NotForIt {
            self.0.rt.lock().unwrap().resume = None;
            self.foreground_at_stream_start(shown == StageShown::Shown)
                .await;
            return;
        }
        let (selected, staged) = {
            let mut rt = self.0.rt.lock().unwrap();
            // A program still on the screen from the stream that just ended: shown again
            match (rt.staged, rt.resume.take()) {
                (false, Some(r)) => (Some(r), true),
                _ => (rt.selected.clone(), rt.staged),
            }
        };
        {
            let mut rt = self.0.rt.lock().unwrap();
            if !staged {
                rt.selected = None;
            }
        }
        // A program staged before the stream: point the engine at the screen.
        let mut applied = false;
        if let (true, Some(sel)) = (staged, selected) {
            let shown = {
                let _guard = self.0.switch_lock.lock().await;
                self.select_locked(sel, None, None, Pick::Resumed).await
            };
            if let Err(e) = shown {
                crate::hlog!("pyrovision: couldn't apply the staged source: {e}");
                self.0.rt.lock().unwrap().selected = None;
            } else {
                applied = true;
            }
        }
        self.foreground_at_stream_start(applied).await;
    }

    /// Disconnect watchdog: give idle control back, then put the desktop back in order
    /// (§2.9): programs home, the workspace home, the screen removed. A screen the Host made
    /// (desktop or programs) waits for the engine's `display release`, else `screen_grace`
    /// (`reconcile_screen`), so a device coming back at once finds it as it was; idle
    /// control and the apps set to close their window wait with it (`settle_stream_end`).
    /// Windows: with the switch lock held.
    async fn on_stream_end(&self) {
        crate::hlog!("pyrovision: stream ended");
        let keep = {
            let mut rt = self.0.rt.lock().unwrap();
            if rt
                .stage
                .as_ref()
                .is_some_and(|s| s.no_display_since.is_some())
            {
                rt.drop_stage(None);
            }
            let selected = rt.selected.take();
            // Windows: a program picked since the stream ended, before this tick saw the end
            let picked_since = rt.stage.is_some() && rt.staged;
            // The program the stream showed, still on the screen: a quick reconnect (the
            // TV's automatic step-down) shows it again without moving or resizing it
            rt.resume = selected.filter(|s| {
                !picked_since && s.kind == SourceKind::Program && rt.moved.contains_key(&s.id)
            });
            // What waits for its device's stream is the next one's again
            rt.selected = rt.stage.as_ref().map(|s| s.source.clone());
            rt.staged = rt.stage.is_some();
            rt.streaming = false;
            if rt.stage.is_none() {
                rt.foreground_owed = None;
            }
            rt.vd.is_some()
        };
        // An update check that waited for the stream to end may go now
        self.0.update_wake.notify_one();
        let makes_virtual = self.0.platform.outputs.engine_makes_virtual();
        if makes_virtual {
            // The engine keeps its display while an app runs: decided after the grace
            // (`tick_engine_screen`), so a quick reconnect resumes
            self.0.rt.lock().unwrap().win_stream_ended = Some(Instant::now());
        }
        if keep && !makes_virtual {
            // The engine's `display release` puts it back (3 s after the last session, 15 s
            // after a dropped one; a new launch cancels it and prepares again), else
            // `screen_grace` does: a fast reconnect then finds its screen, workspace and
            // programs where they were.
            // Programs get the same grace as the desktop (game-screen-resize-crash.md §3
            // item 2): tearing the screen down under a game between two streams is what
            // crashes games. Idle control and the apps set to close wait for it too
            // (`restore_screen_locked` settles them).
            crate::hlog!("pyrovision: keeping the screen for the engine's release");
            {
                let mut rt = self.0.rt.lock().unwrap();
                rt.end_owed = true;
                rt.vd_idle_since = Some(Instant::now());
            }
            self.emit(Event::Sources);
            return;
        }
        let p = self.0.platform.clone();
        let _ = blocking(move || p.power.end_stream()).await;
        // Apps set to close with the stream go first (their window need not come back)
        self.apply_on_end().await;
        if makes_virtual {
            // Windows: programs the Host moved stay on the engine's display (a monitor to
            // move them back to may be off, and a move is a mode change under a game); they
            // go home when the display does (`tick_engine_screen`)
            self.emit(Event::Sources);
            return;
        }
        {
            let mut rt = self.0.rt.lock().unwrap();
            if rt
                .resume
                .as_ref()
                .is_some_and(|r| !rt.moved.contains_key(&r.id))
            {
                rt.resume = None;
            }
        }
        // No invisible monitor left on the desk for the cursor and new windows to wander
        // onto; the next stream or program selection creates it again.
        let _guard = self.0.switch_lock.lock().await;
        self.restore_screen_locked("the stream ended").await;
        self.emit(Event::Sources);
    }

    /// What a stream's end left for the screen's release (`end_owed`): idle control back,
    /// the apps set to close their window closed. Once; nothing while a stream runs.
    pub(super) async fn settle_stream_end(&self) {
        {
            let mut rt = self.0.rt.lock().unwrap();
            if !rt.end_owed || rt.streaming {
                return;
            }
            rt.end_owed = false;
        }
        let p = self.0.platform.clone();
        let _ = blocking(move || p.power.end_stream()).await;
        self.apply_on_end().await;
        let mut rt = self.0.rt.lock().unwrap();
        if rt
            .resume
            .as_ref()
            .is_some_and(|r| !rt.moved.contains_key(&r.id))
        {
            rt.resume = None;
        }
    }

    /// End the stream for every device and the running app (Moonlight's Quit): the desktop
    /// window's "End for everyone", the tray's "End stream" / "End for everyone".
    /// Also with no stream left but an app still running (Windows: the game that keeps the
    /// PC's screens off; the tray's "Stop" gives them back).
    pub async fn quit(&self) -> Result<()> {
        let engine = self.engine();
        let session = engine.session().await?;
        // Windows: also an app left running with no stream (it keeps the PC's screens off)
        let app_only = self.0.platform.outputs.engine_makes_virtual() && session.app.is_some();
        if !session.streaming() && !app_only {
            return Err(Error::no_session());
        }
        self.expect_session_end(None, Outcome::Quit);
        engine.close_app().await?;
        self.poll_soon();
        Ok(())
    }

    /// End one device's stream (`client_uuid`: its engine client); the app and the other
    /// devices' streams keep running. The desktop window's "Disconnect".
    pub async fn disconnect(&self, client_uuid: &str) -> Result<()> {
        if client_uuid.is_empty() {
            return Err(Error::bad_request("No device given"));
        }
        self.expect_session_end(Some(client_uuid), Outcome::Disconnect);
        if !self.engine().disconnect_client(client_uuid).await? {
            return Err(Error::no_session());
        }
        self.poll_soon();
        Ok(())
    }

    /// `POST /v1/session/quit` from a TV (link v1.7). With `all`, the app ends for
    /// everyone (`Ended::All`). Without it only the asking device's own stream ends: the
    /// app too when that is the only stream (`Ended::All`), else just that stream
    /// (`Ended::Device`). A device with no stream the Host can find as its own (it isn't
    /// streaming, or its stream can't be told apart from the others) ends nothing and gets
    /// a `conflict`; its Moonlight Quit, if one follows, then leaves on its own (engine
    /// release 9).
    pub async fn quit_for(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        all: bool,
    ) -> Result<Ended> {
        let engine = self.engine();
        let (session, stats) = tokio::join!(engine.session(), engine.stats());
        let session = session?;
        if !session.streaming() {
            return Err(Error::no_session());
        }
        if all {
            self.expect_session_end(None, Outcome::Quit);
            engine.close_app().await?;
            self.poll_soon();
            return Ok(Ended::All);
        }
        let probe = Status {
            sessions: self.stream_sessions(&session, stats.ok().as_ref()),
            ..Status::offline()
        };
        let not_own = || Error::conflict("Couldn't find a stream from this device to end.");
        let i = probe
            .own_session(device_id, peer, self.has_engine_client(device_id))
            .ok_or_else(not_own)?;
        if probe.sessions.len() == 1 {
            // The only stream as of the list above. A device connecting since keeps its stream:
            // with this client named, the engine decides again under its stream-operation lock
            // and then disconnects only this client (patch 0070)
            let Some(uuid) = probe.sessions[i].client_uuid.clone() else {
                self.expect_session_end(None, Outcome::Quit);
                engine.close_app().await?;
                self.poll_soon();
                return Ok(Ended::All);
            };
            // This device's own stream ends either way, and the engine drops it before it ends
            // the app: noted before the call, so a poll meanwhile logs it as this End stream
            // (a uuid match wins over the "everyone" note). The others only on an "all" answer.
            self.expect_session_end(Some(&uuid), Outcome::Disconnect);
            let only_this = engine.close_app_for(&uuid).await?;
            if !only_this {
                self.expect_session_end(None, Outcome::Quit);
            }
            self.poll_soon();
            return Ok(if only_this { Ended::Device } else { Ended::All });
        }
        let uuid = probe.sessions[i].client_uuid.clone().ok_or_else(not_own)?;
        self.expect_session_end(Some(&uuid), Outcome::Disconnect);
        engine.disconnect_client(&uuid).await?;
        self.poll_soon();
        Ok(Ended::Device)
    }

    /// The engine client uuid of the stream of link device `device_id`, if it streams.
    pub fn own_client_uuid(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
    ) -> Option<String> {
        let status = self.current_status()?;
        let i = status.own_session(device_id, peer, self.has_engine_client(device_id))?;
        status.sessions[i].client_uuid.clone()
    }

    /// `status` as the link device `device_id` (request from `peer`) sees it, with its own
    /// latest report as `client` (link v1.7, [`Status::for_device`]).
    pub fn status_for_device(
        &self,
        status: &Status,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
    ) -> Status {
        let own = self.client_stats_of(device_id).map(|stats| ClientStatus {
            device_name: self.device_name(device_id).unwrap_or_default(),
            stats,
        });
        let mut out = status.for_device(device_id, peer, self.has_engine_client(device_id), own);
        if !self.knows_screen(device_id) {
            out.source = out.source.map(legacy_source);
        }
        if let Some(g) = out.fullscreen_game.as_mut() {
            // A device set to a PC monitor never turns it off
            g.screens_turn_off = self.exclusive_layout()
                && self.screen_choice_for_device(Some(device_id)).policy
                    != crate::store::ScreenPolicy::Monitor;
        }
        if let Some(s) = out.screen.as_mut() {
            // The device's own choice (its row, else the PC setting)
            let choice = self.screen_choice_for_device(Some(device_id));
            (s.policy, s.mode) = self.link_screen(&choice, s.mode);
        }
        // v1.12: a newer TV app than this device said it runs
        out.update = self.tv_update_for(device_id);
        out.engine_makes_screen = self.0.platform.outputs.engine_makes_virtual();
        out
    }

    /// The Host knows the engine client of this device (one pairing, or a PIN pairing
    /// through the link).
    fn has_engine_client(&self, device_id: &str) -> bool {
        self.0.store.read(|c| {
            c.devices
                .iter()
                .any(|d| d.device_id == device_id && d.engine_client_uuid.is_some())
        })
    }

    /// How many devices stream now (from the last status poll).
    pub fn streaming_devices(&self) -> usize {
        self.current_status()
            .filter(|s| s.streaming)
            .map_or(0, |s| s.sessions.len().max(1))
    }

    /// Poll the engine shortly, so a quit shows at once.
    fn poll_soon(&self) {
        let host = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            host.poll_status().await;
        });
    }

    /// Background work: status and source polling. Spawn this once.
    pub async fn run(self) {
        let mut next_status = Instant::now();
        let mut next_sources = Instant::now();
        // Said once per change, so a measurement can tell what held the normal rate
        let mut last_reason: Option<Option<&'static str>> = None;
        // Status checks in a row the engine didn't answer ([`engine_down_period`])
        let mut down_ticks: u32 = 0;
        loop {
            let reason = self.poll_reason();
            if last_reason != Some(reason) {
                match reason {
                    Some(why) => crate::hlog!("pyrovision: polling at the normal rate: {why}"),
                    None => crate::hlog!("pyrovision: polling at the idle rate"),
                }
                last_reason = Some(reason);
            }
            if Instant::now() >= next_status {
                if self.tick_status().await {
                    // On its own: an engine slow to take it doesn't hold the next tick
                    let host = self.clone();
                    tokio::spawn(async move { host.tell_engine_link_identity().await });
                }
                let was = down_ticks;
                let down = self.engine_down();
                down_ticks = next_down_ticks(down_ticks, down, self.polling_is_active());
                if down_ticks == ENGINE_DOWN_FAST_TICKS + 1 {
                    crate::hlog!(
                        "pyrovision: the engine doesn't answer: status checks slow down, to every {} s at most",
                        ENGINE_DOWN_POLL_MAX.as_secs()
                    );
                } else if down_ticks == 0 && was > ENGINE_DOWN_FAST_TICKS {
                    if down {
                        crate::hlog!(
                            "pyrovision: the engine doesn't answer, but something is watching: status checks at the usual rate"
                        );
                    } else {
                        crate::hlog!(
                            "pyrovision: the engine answers again: status checks at the usual rate"
                        );
                    }
                }
                next_status =
                    Instant::now() + engine_down_period(self.poll_periods().0, down_ticks);
            }
            if Instant::now() >= next_sources {
                self.refresh_sources().await;
                self.flush_last_seen();
                next_sources = Instant::now() + self.poll_periods().1;
            }
            let wake_at = next_status.min(next_sources);
            tokio::select! {
                _ = tokio::time::sleep_until(wake_at.into()) => {}
                _ = self.0.wake.notified() => {
                    // Someone started watching, or an engine restart began: poll now, then
                    // at the normal rate
                    next_status = Instant::now();
                    down_ticks = 0;
                    next_sources = next_sources.min(Instant::now() + self.0.opts.sources_interval);
                }
            }
        }
    }

    /// The last status check got no answer from the engine's API, and no start or restart
    /// the Host asked for is under way.
    fn engine_down(&self) -> bool {
        let rt = self.0.rt.lock().unwrap();
        rt.api_unreachable && rt.engine_restart.is_none()
    }

    /// Normal polling while something is watching (a stream, the window, a TV on the link),
    /// the idle rate otherwise. Returns (status, sources) periods.
    fn poll_periods(&self) -> (Duration, Duration) {
        if self.polling_is_active() {
            (self.0.opts.status_interval, self.0.opts.sources_interval)
        } else if self.window_maybe_hidden() {
            // A shown window the window manager last placed off screen: it can come into
            // view without the focus (another window there takes it), which only a snapshot
            // sees, so the sources tick (the snapshot) runs at the idle status rate
            (
                self.0.opts.idle_status_interval,
                self.0
                    .opts
                    .idle_status_interval
                    .min(self.0.opts.idle_sources_interval),
            )
        } else {
            (
                self.0.opts.idle_status_interval,
                self.0.opts.idle_sources_interval,
            )
        }
    }

    /// Shown, but off screen at the last snapshot (not watched for now).
    fn window_maybe_hidden(&self) -> bool {
        let a = self.0.activity.lock().unwrap();
        a.ui_visible && a.ui_on_screen == Some(false)
    }

    pub fn polling_is_active(&self) -> bool {
        self.poll_reason().is_some()
    }

    /// What holds the Host at the normal poll rate, `None` at the idle rate.
    fn poll_reason(&self) -> Option<&'static str> {
        if self.0.rt.lock().unwrap().streaming {
            return Some("a stream");
        }
        let a = self.0.activity.lock().unwrap();
        if a.ui_watched() {
            Some("the window")
        } else if a.link_sockets > 0 {
            Some("a device's link socket")
        } else if a
            .last_link_request
            .is_some_and(|t| t.elapsed() < self.0.opts.idle_after)
        {
            Some("a link request")
        } else {
            None
        }
    }

    /// Changes what decides whether the window is watched; a window that became watched
    /// wakes the poller (only then: focus, move and resize events repeat while nothing
    /// changes, review 6 L2) and the window's event feed.
    fn update_activity(&self, change: impl FnOnce(&mut Activity)) {
        let (was, now) = {
            let mut a = self.0.activity.lock().unwrap();
            let was = a.ui_watched();
            change(&mut a);
            (was, a.ui_watched())
        };
        if was != now {
            self.0.ui_watch.send_replace(now);
            if now {
                self.0.wake.notify_one();
            }
        }
    }

    /// The desktop window was shown or hidden (closed to the tray, minimized).
    pub fn set_ui_visible(&self, visible: bool) {
        self.update_activity(|a| {
            // Just shown (the tray, a restore): on screen until a snapshot says otherwise
            if visible && !a.ui_visible {
                a.ui_on_screen = None;
            }
            a.ui_visible = visible;
        });
    }

    /// The desktop window got or lost the keyboard focus.
    pub fn set_ui_focused(&self, focused: bool) {
        self.update_activity(|a| a.ui_focused = focused);
    }

    /// Whether the Host may restart on its own now (an update replaced its program): nothing
    /// holds the normal poll rate (no stream, nobody watching the window, no TV on the link
    /// socket or asking the link lately: a restart drops the socket and the advertisement),
    /// and no update, Health fix or removal under way.
    pub fn idle_for_restart(&self) -> bool {
        {
            let rt = self.0.rt.lock().unwrap();
            if rt.streaming || rt.removing || !rt.fixes_running.is_empty() {
                return false;
            }
        }
        !self.polling_is_active() && self.0.update_lock.try_lock().is_ok()
    }

    /// The desktop window is shown (watched or not): a restart on its own keeps it so.
    pub fn ui_visible(&self) -> bool {
        self.0.activity.lock().unwrap().ui_visible
    }

    /// Someone can see the desktop window: shown, and focused or on a workspace a monitor
    /// shows (where the window manager can tell; see `Windows::list_with_own`).
    pub fn ui_watched(&self) -> bool {
        self.0.activity.lock().unwrap().ui_watched()
    }

    /// Follows [`Host::ui_watched`]: the window's event feed pauses while nobody watches.
    pub fn ui_watch(&self) -> tokio::sync::watch::Receiver<bool> {
        self.0.ui_watch.subscribe()
    }

    /// A link WebSocket opened (`+1`) or closed (`-1`).
    pub fn link_socket(&self, opened: bool) {
        let mut a = self.0.activity.lock().unwrap();
        if opened {
            a.link_sockets += 1;
        } else {
            a.link_sockets = a.link_sockets.saturating_sub(1);
        }
        drop(a);
        if opened {
            self.0.wake.notify_one();
        }
    }

    pub fn current_status(&self) -> Option<Status> {
        self.0.rt.lock().unwrap().status.clone()
    }

    // ------------------------------------------------------------ client stats

    /// `POST /v1/client/stats`: keep the device's latest numbers for 5 s.
    pub fn record_client_stats(&self, device_id: &str, stats: ClientStats) -> Result<()> {
        stats.validate().map_err(Error::bad_request)?;
        let mut clients = self.0.clients.lock().unwrap();
        let ttl = self.0.opts.client_stats_ttl;
        clients.retain(|_, (at, _)| at.elapsed() < ttl);
        clients.insert(device_id.to_string(), (Instant::now(), stats));
        Ok(())
    }

    /// The freshest report from the last 5 s, with the device's name.
    pub fn latest_client_stats(&self) -> Option<ClientStatus> {
        let (device_id, stats) = {
            let clients = self.0.clients.lock().unwrap();
            let (id, (_, st)) = clients
                .iter()
                .filter(|(_, (at, _))| at.elapsed() < self.0.opts.client_stats_ttl)
                .max_by_key(|(_, (at, _))| *at)?;
            (id.clone(), st.clone())
        };
        let device_name = self.device_name(&device_id).unwrap_or_default();
        Some(ClientStatus { device_name, stats })
    }

    /// Note the engine client a PIN pairing made for a device (it had none, or another). With
    /// `keep_listed`, a noted client the engine still lists stays: Forget removes that one, and
    /// a wrong guess must not take another device's pairing with it.
    fn remember_engine_client(
        &self,
        device_id: &str,
        uuid: &str,
        keep_listed: Option<&HashSet<String>>,
    ) {
        let mut kept = None;
        let r = self.0.store.update(|c| {
            if let Some(d) = c.devices.iter_mut().find(|d| d.device_id == device_id) {
                match (&d.engine_client_uuid, keep_listed) {
                    (Some(old), Some(listed)) if listed.contains(old) => kept = Some(old.clone()),
                    _ => d.engine_client_uuid = Some(uuid.to_string()),
                }
            }
        });
        if let Err(e) = r {
            crate::hlog!("pyrovision: couldn't note the engine client of {device_id}: {e}");
        }
        if let Some(old) = kept {
            crate::hlog!(
                "pyrovision: {device_id} paired on the PC as {uuid}, kept its client {old}"
            );
        }
    }

    /// Whether another device without a certificate holds a live refusal, for any request.
    /// Then neither can be named: the card would offer one device's name for the other's code.
    fn another_cert_less_asker(&self, device_id: &str) -> bool {
        let refusals = self.pin_refusals();
        self.0.store.read(|c| {
            refusals.iter().any(|r| {
                r.device_id != device_id
                    && c.devices.iter().any(|d| {
                        d.device_id == r.device_id
                            && d.client_cert_sha256.as_deref().is_none_or(str::is_empty)
                    })
            })
        })
    }

    /// The device's own report from the last 5 s.
    fn client_stats_of(&self, device_id: &str) -> Option<ClientStats> {
        let clients = self.0.clients.lock().unwrap();
        clients
            .get(device_id)
            .filter(|(at, _)| at.elapsed() < self.0.opts.client_stats_ttl)
            .map(|(_, st)| st.clone())
    }

    fn device_name(&self, device_id: &str) -> Option<String> {
        self.0.store.read(|c| {
            c.devices
                .iter()
                .find(|d| d.device_id == device_id)
                .map(|d| d.device_name.clone())
        })
    }

    // ------------------------------------------------------------ Moonlight pairing

    /// `POST /v1/moonlight/pin`: hand the PIN Moonlight generated on the TV to the
    /// engine, so the user doesn't type it on the PC. Waits up to
    /// `moonlight_pin_wait` for the engine to list the pending pairing.
    ///
    /// The PIN goes only to a pairing whose client certificate is the one the person
    /// approved at link pairing (engine patch 0260 lists its fingerprint). A token holder
    /// can't name another certificate: the request carries none. Anything else is
    /// `confirm_on_pc` and noted in [`Host::pin_refusals`]; `peer` only goes in the log.
    pub async fn moonlight_pin(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        pin: &str,
        name: Option<&str>,
    ) -> Result<()> {
        if !is_pin(pin) {
            return Err(Error::bad_request("pin must be 4 digits"));
        }
        // The name becomes the engine client's, shown in the window and the log: control,
        // bidi and line-separator characters are taken out (never a refusal, which would
        // stop the TV pairing), and a name left empty falls back as a missing one does
        let clean = crate::pairing::safe_text;
        let (stored_name, want) = self.0.store.read(|c| {
            c.devices
                .iter()
                .find(|d| d.device_id == device_id)
                .map(|d| {
                    let name = Some(clean(&d.device_name)).filter(|n| !n.is_empty());
                    (name, d.client_cert_sha256.clone())
                })
                .unwrap_or_default()
        });
        let want = want.filter(|w| !w.is_empty());
        let stored_name = stored_name.unwrap_or_else(|| "Pyrovision TV".to_string());
        let name = match name.map(clean).filter(|n| !n.is_empty()) {
            Some(n) => n,
            None => stored_name.clone(),
        };
        if name.len() > 128 {
            return Err(Error::bad_request("name must be 1-128 bytes"));
        }
        let engine = self.engine();
        let started = Instant::now();
        let deadline = started + self.0.opts.moonlight_pin_wait;
        // The TV sends the PIN just before Moonlight asks the engine to pair
        // (PcView.doPair starts the relay, then pairs), so a pairing with the TV's
        // certificate that was already pending when the PIN arrived is most likely a
        // leftover of an attempt killed mid-pairing: see pick_pin_pairing. Pairings
        // pending but none of the TV's: keep waiting to the deadline, the TV's own may
        // still show up (the engine holds one at a time).
        let mut before: Option<HashSet<String>> = None;
        let (pairing, pending) = loop {
            let pending = engine.pending_pairings().await?;
            let before =
                before.get_or_insert_with(|| pending.iter().map(|p| p.id.clone()).collect());
            let out_of_time = Instant::now() >= deadline;
            let fresh_grace_over = started.elapsed() >= PIN_FRESH_GRACE || out_of_time;
            let refuse = match &want {
                None => pending.last().map(|p| {
                    let why = if p.client_cert_sha256.is_empty() {
                        PinRefusalWhy::EngineNoFingerprint
                    } else {
                        PinRefusalWhy::NoStoredCert
                    };
                    (p, why)
                }),
                Some(want) => {
                    if let Some(p) = pick_pin_pairing(&pending, want, before, fresh_grace_over) {
                        break (p, pending);
                    }
                    pending.last().filter(|_| out_of_time).map(|p| {
                        let why = if p.client_cert_sha256.is_empty() {
                            PinRefusalWhy::EngineNoFingerprint
                        } else {
                            PinRefusalWhy::Mismatch
                        };
                        (p, why)
                    })
                }
            };
            if let Some((seen, why)) = refuse {
                crate::hlog!(
                    "pyrovision: relayed PIN from {stored_name} ({}) refused for pairing {}: \
                     wanted {:?}, seen {:?}",
                    peer.map_or_else(|| "-".to_string(), |ip| ip.to_string()),
                    head(&seen.id, 8),
                    head(want.as_deref().unwrap_or(""), 12),
                    head(&seen.client_cert_sha256, 12),
                );
                self.note_pin_refusal(&seen.id, device_id, &stored_name, why);
                return Err(Error::new(
                    Code::ConfirmOnPc,
                    "Type the code on the PC, in Pyrovision Host under Devices.",
                ));
            }
            if out_of_time {
                return Err(Error::new(
                    Code::NoPendingPairing,
                    "No device is waiting for a code.",
                ));
            }
            tokio::time::sleep(PIN_POLL).await;
        };
        // Clear the TV's own leftovers (all older than the chosen one, same certificate, any
        // address): a stale pairing holds the engine's slot for Moonlight's fixed client id,
        // so the next attempt would be refused while it lasts. Another certificate's pairing
        // may be someone pairing by code on the PC: never cancelled here.
        for stale in pending
            .iter()
            .take_while(|p| p.id != pairing.id)
            .filter(|p| p.client_cert_sha256 == pairing.client_cert_sha256)
        {
            if let Err(e) = engine.cancel_pairing(&stale.id).await {
                crate::hlog!("pyrovision: couldn't cancel a stale Moonlight pairing: {e}");
            }
        }
        // The engine clients before the pairing: the one it adds is this TV's, which tells
        // its stream apart from other devices' (per-device latency and Quit, link v1.7)
        let known: Option<HashSet<String>> = engine
            .clients()
            .await
            .ok()
            .map(|c| c.into_iter().map(|c| c.uuid).collect());
        if engine.submit_pin(&pairing.id, pin, &name).await? {
            if let (Some(known), Ok(now)) = (known, engine.clients().await) {
                let added: Vec<String> = now
                    .into_iter()
                    .map(|c| c.uuid)
                    .filter(|u| !u.is_empty() && !known.contains(u))
                    .collect();
                if let [uuid] = added.as_slice() {
                    self.remember_engine_client(device_id, uuid, None);
                }
            }
            // An earlier refusal would keep the PC asking for a device that is paired now
            self.settle_pin_refusals(|r| r.device_id == device_id);
            Ok(())
        } else {
            Err(Error::new(
                Code::PairingFailed,
                "Pairing didn't finish. Pair again on the device.",
            ))
        }
    }

    /// The relayed PINs refused in the last 10 minutes, oldest first.
    pub fn pin_refusals(&self) -> Vec<PinRefusal> {
        let mut list = self.0.pin_refusals.lock().unwrap();
        list.retain(|r| r.at.elapsed() < PIN_REFUSAL_KEPT);
        list.clone()
    }

    /// Drops the refusals nobody has to answer any more. The event lets the tray take their
    /// notification away.
    fn settle_pin_refusals(&self, settled: impl Fn(&PinRefusal) -> bool) {
        let dropped = {
            let mut list = self.0.pin_refusals.lock().unwrap();
            let before = list.len();
            list.retain(|r| !settled(r));
            list.len() < before
        };
        if dropped {
            self.emit(Event::Pairing);
        }
    }

    /// The newest refusal the card shows for this pending pairing. A device without a
    /// certificate is named only while no other such device asks
    /// ([`Self::another_cert_less_asker`]).
    fn pin_refusal_for(&self, pairing_id: &str) -> Option<PinRefusal> {
        let r = self
            .pin_refusals()
            .into_iter()
            .rev()
            .find(|r| r.pairing_id == pairing_id)?;
        let cert_less = self.0.store.read(|c| {
            c.devices.iter().any(|d| {
                d.device_id == r.device_id
                    && d.client_cert_sha256.as_deref().is_none_or(str::is_empty)
            })
        });
        (!cert_less || !self.another_cert_less_asker(&r.device_id)).then_some(r)
    }

    /// The device name for the window's prompt, once: the newest refusal not yet announced.
    /// All of them count as announced now, so an older one can't raise the window later on
    /// an unrelated pairing event.
    pub fn take_pin_refusal_notice(&self) -> Option<String> {
        let mut list = self.0.pin_refusals.lock().unwrap();
        list.retain(|r| r.at.elapsed() < PIN_REFUSAL_KEPT);
        let name = list
            .iter()
            .rfind(|r| !r.announced)
            .map(|r| r.device_name.clone());
        for r in list.iter_mut() {
            r.announced = true;
        }
        name
    }

    fn note_pin_refusal(
        &self,
        pairing_id: &str,
        device_id: &str,
        device_name: &str,
        why: PinRefusalWhy,
    ) {
        let announce = {
            let mut list = self.0.pin_refusals.lock().unwrap();
            list.retain(|r| r.at.elapsed() < PIN_REFUSAL_KEPT);
            let announce = !list
                .iter()
                .any(|r| r.device_id == device_id && r.at.elapsed() < PIN_REFUSAL_NOTICE_GAP);
            // A retry for a pairing not yet shown on the PC keeps it unshown. Per device: a
            // second device without a certificate asking for it must stay visible
            let replaced = list
                .iter()
                .position(|r| r.pairing_id == pairing_id && r.device_id == device_id)
                .map(|i| list.remove(i));
            let announced = !announce && replaced.is_none_or(|r| r.announced);
            list.push(PinRefusal {
                pairing_id: pairing_id.to_string(),
                device_id: device_id.to_string(),
                device_name: device_name.to_string(),
                why,
                at: Instant::now(),
                announced,
            });
            let over = list.len().saturating_sub(PIN_REFUSALS_MAX);
            list.drain(..over);
            announce
        };
        if announce {
            self.emit(Event::Pairing);
        }
    }

    /// The Moonlight clients waiting for a PIN, for the window's Devices page. Only the window
    /// asks (no status tick does); a hidden window gets an empty answer without a call to the
    /// engine. A failure is in the answer, not logged: this repeats every 2 s.
    pub async fn moonlight_requests(&self) -> MoonlightRequests {
        // Shown is enough here (not `ui_watched`): an empty answer reads as "everyone left"
        // and would clear a PIN being typed while the window manager's view is a tick old
        if !self.0.activity.lock().unwrap().ui_visible {
            return MoonlightRequests::default();
        }
        match self.engine().pending_pairings().await {
            Ok(pending) => MoonlightRequests {
                waiting: pending
                    .iter()
                    .map(|p| {
                        let refusal = self.pin_refusal_for(&p.id);
                        MoonlightRequest {
                            name: moonlight_name(&p.name),
                            address: moonlight_address(&p.address),
                            id: p.id.clone(),
                            asked_by: refusal.as_ref().map(|r| r.device_name.clone()),
                            asked_by_why: refusal.map(|r| r.why),
                        }
                    })
                    .collect(),
                ..Default::default()
            },
            Err(e) => MoonlightRequests {
                waiting: vec![],
                problem: Some(e.message),
            },
        }
    }

    /// The engine's clients minus the paired devices' own, for the window's Devices page. A
    /// device whose client wasn't noted at pairing (`clients()` failed, or two paired at once)
    /// is recognized by name, and noted now when that's unambiguous.
    pub async fn code_devices(&self) -> Result<Vec<CodeDevice>> {
        let clients = self.engine().clients().await?;
        self.adopt_engine_clients(&clients);
        let owned = self.0.store.read(|c| owned_clients(&c.devices, &clients));
        Ok(clients
            .into_iter()
            .filter(|m| !m.uuid.is_empty() && !owned.contains(&m.uuid))
            .map(|m| CodeDevice {
                name: moonlight_name(&m.name),
                uuid: m.uuid,
            })
            .collect())
    }

    /// Note a device's engine client when exactly one device without one and exactly one free
    /// client have that name.
    fn adopt_engine_clients(&self, clients: &[EngineClientCert]) {
        let adopt = self.0.store.read(|c| {
            let taken: HashSet<&str> = c
                .devices
                .iter()
                .filter_map(|d| d.engine_client_uuid.as_deref())
                .collect();
            let unlinked = |name: &str| {
                c.devices
                    .iter()
                    .filter(|d| {
                        d.engine_client_uuid.is_none()
                            && clean_moonlight_name(&d.device_name) == name
                    })
                    .map(|d| d.device_id.clone())
                    .collect::<Vec<_>>()
            };
            let free: Vec<&EngineClientCert> = clients
                .iter()
                .filter(|m| !m.uuid.is_empty() && !taken.contains(m.uuid.as_str()))
                .collect();
            free.iter()
                .filter_map(|m| {
                    let name = clean_moonlight_name(&m.name);
                    let same = free
                        .iter()
                        .filter(|o| clean_moonlight_name(&o.name) == name)
                        .count();
                    match unlinked(&name).as_slice() {
                        [device] if same == 1 && !name.is_empty() => {
                            Some((device.clone(), m.uuid.clone()))
                        }
                        _ => None,
                    }
                })
                .collect::<Vec<_>>()
        });
        for (device_id, uuid) in adopt {
            self.remember_engine_client(&device_id, &uuid, None);
        }
    }

    /// A paired device's client goes through its own row, which also ends its link.
    async fn refuse_paired_device(&self, uuid: &str) -> Result<()> {
        let clients = self.engine().clients().await?;
        let owned = self
            .0
            .store
            .read(|c| owned_clients(&c.devices, &clients))
            .contains(uuid)
            || self.0.store.read(|c| {
                c.devices
                    .iter()
                    .any(|d| d.engine_client_uuid.as_deref() == Some(uuid))
            });
        if owned {
            return Err(Error::bad_request(
                "That device is under Paired. Change it there.",
            ));
        }
        Ok(())
    }

    /// Unpair a device paired with a code. One the engine no longer lists is what the person
    /// asked for.
    pub async fn unpair_code_device(&self, uuid: &str) -> Result<()> {
        self.refuse_paired_device(uuid).await?;
        let engine = self.engine();
        if engine.unpair_client(uuid).await?
            || !engine.clients().await?.iter().any(|c| c.uuid == uuid)
        {
            return Ok(());
        }
        Err(Error::engine(
            "Pyrovision Engine couldn't unpair the device. Try again.",
        ))
    }

    /// Rename a device paired with a code. Returns the name it got.
    pub async fn rename_code_device(&self, uuid: &str, name: &str) -> Result<String> {
        self.refuse_paired_device(uuid).await?;
        let name = clean_moonlight_name(name);
        if name.is_empty() {
            return Err(Error::bad_request("Enter a name."));
        }
        if name.len() > MOONLIGHT_NAME_MAX {
            return Err(Error::bad_request(
                "That name is too long. Use a shorter one.",
            ));
        }
        // That name would make it pass for a paired device without a noted client
        if self.name_of_unlinked_device(&name, None) {
            return Err(Error::bad_request(
                "A paired device has that name. Use another.",
            ));
        }
        self.engine().rename_client(uuid, &name).await?;
        Ok(name)
    }

    /// Whether a paired device with no engine client noted has this name (`owned_clients` knows
    /// such a device's client by its name), leaving out `except`.
    fn name_of_unlinked_device(&self, name: &str, except: Option<&str>) -> bool {
        self.0.store.read(|c| {
            c.devices.iter().any(|d| {
                d.engine_client_uuid.is_none()
                    && Some(d.device_id.as_str()) != except
                    && clean_moonlight_name(&d.device_name) == name
            })
        })
    }

    /// Health's "Restore displays" (Windows): end any stream and its app, as End for everyone
    /// does, then have the engine remove its displays and bring the monitors back. A stream
    /// that won't end doesn't stop this: getting the monitors back is the point.
    pub async fn restore_displays(&self) -> Result<()> {
        // Bounded apart from the engine's own 45 s: a stuck stream costs a short wait at most
        match tokio::time::timeout(RESTORE_QUIT_BUDGET, self.quit()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) if e.code == Code::NoSession => {}
            Ok(Err(e)) => {
                crate::hlog!("pyrovision: restore displays: couldn't end the stream: {e}")
            }
            Err(_) => crate::hlog!("pyrovision: restore displays: ending the stream took too long"),
        }
        let recovered = self.engine().restore_displays().await?;
        self.poll_soon();
        self.emit(Event::Sources);
        if recovered {
            return Ok(());
        }
        Err(Error::engine(
            "No monitor came back yet. Check Windows display settings, or restart the PC.",
        ))
    }

    /// The engine's recent log for the window, with secrets scrubbed as in a report. From the
    /// API, else from outside it: a stopped engine is when this is wanted most.
    pub async fn engine_log_view(&self) -> Result<String> {
        let p = self.0.platform.clone();
        let log = match self.engine().logs_tail(LOG_VIEW_LINES).await {
            Ok(l) => l,
            Err(e) => {
                let p = p.clone();
                blocking(move || Ok(p.engine.read_log())).await?.ok_or(e)?
            }
        };
        let secrets = self.bundle_secrets();
        blocking(move || {
            let mut shown = crate::diagnostics::recent_log(&log, &secrets);
            // Windows: what set the monitors up, scrubbed the same way, after the engine's
            if let Some(helper) = p.engine.read_display_helper_log() {
                shown.push_str(DISPLAY_HELPER_LOG_HEADING);
                shown.push_str(&crate::diagnostics::recent_log(&helper, &secrets));
            }
            Ok(shown)
        })
        .await
    }

    /// The person typed the PIN Moonlight shows on the window's Devices page: hand it to that
    /// request and wait for the handshake (the engine answers within its `ping_timeout`). The
    /// new client's rights are the engine's to give: launch and all input (patches 0053, 0055),
    /// the Host doesn't touch them. `name` empty keeps the client's own. Returns the name it got.
    ///
    /// The engine answers false alike for a wrong PIN and a Moonlight that stopped waiting
    /// (it lists a request for up to 10 minutes and can't tell), so only a request it no longer
    /// lists can be called expired.
    pub async fn pair_moonlight(&self, id: &str, pin: &str, name: &str) -> Result<String> {
        if !is_pin(pin) {
            return Err(Error::bad_request(
                "The code has 4 digits. Check it on the device.",
            ));
        }
        let engine = self.engine();
        let pending = engine.pending_pairings().await?;
        let Some(request) = pending.iter().find(|p| p.id == id) else {
            return Err(Error::new(
                Code::NoPendingPairing,
                "That request expired. Pair again on the device.",
            ));
        };
        // A device without a stored certificate relayed its PIN for this request and the card
        // names it: a person typing the code here under its own name is pairing that device,
        // so its engine client is noted (Forget removes it). Never its certificate: only
        // approve_pairing stores one. Not for the other reasons: the request is known to be
        // another device's, or nobody can say whose.
        let asker = self
            .pin_refusal_for(id)
            .filter(|r| r.why == PinRefusalWhy::NoStoredCert)
            .and_then(|r| {
                let name = self.device_name(&r.device_id)?;
                Some((r.device_id, clean_moonlight_name(&name)))
            })
            .filter(|(_, n)| !n.is_empty());
        let name = match clean_moonlight_name(name) {
            n if n.is_empty() => match &asker {
                Some((_, own)) => own.clone(),
                None => moonlight_name(&request.name),
            },
            n => n,
        };
        // Only under its own name: another name says the person isn't pairing that device
        let asker = asker.filter(|(_, own)| *own == name).map(|(d, _)| d);
        if name.len() > MOONLIGHT_NAME_MAX {
            return Err(Error::bad_request(
                "That name is too long. Use a shorter one.",
            ));
        }
        // As rename_code_device: that name would make it pass for a paired device without a
        // noted client, and unpairing that device would then take this one's pairing too
        if self.name_of_unlinked_device(&name, asker.as_deref()) {
            return Err(Error::bad_request(
                "A paired device has that name. Use another.",
            ));
        }
        let known: Option<HashSet<String>> = match asker {
            Some(_) => engine
                .clients()
                .await
                .ok()
                .map(|c| c.into_iter().map(|c| c.uuid).collect()),
            None => None,
        };
        if engine.submit_pin(id, pin, &name).await? {
            if let (Some(device_id), Some(known), Ok(now)) =
                (asker.as_deref(), known, engine.clients().await)
            {
                let added: Vec<String> = now
                    .into_iter()
                    .map(|c| c.uuid)
                    .filter(|u| !u.is_empty() && !known.contains(u))
                    .collect();
                if let [uuid] = added.as_slice() {
                    self.remember_engine_client(device_id, uuid, Some(&known));
                }
            }
            // The request is gone, and the device's older refusals are for requests it gave up
            self.settle_pin_refusals(|r| {
                r.pairing_id == id || Some(r.device_id.as_str()) == asker.as_deref()
            });
            Ok(name)
        } else {
            Err(Error::new(
                Code::PairingFailed,
                "Wrong code, or the device stopped waiting. Pair again on the device.",
            ))
        }
    }

    /// Cancel on the window's Devices page; the waiting Moonlight is told. A request already
    /// gone is what the person asked for.
    pub async fn cancel_moonlight(&self, id: &str) -> Result<()> {
        self.engine().cancel_pairing(id).await?;
        self.settle_pin_refusals(|r| r.pairing_id == id);
        Ok(())
    }

    // ------------------------------------------------------------ thumbnails

    pub async fn thumbnail(&self, kind: SourceKind, id: &str) -> Result<Arc<Vec<u8>>> {
        let key = format!("{kind:?}:{id}");
        let fresh = |inner: &Inner| {
            inner
                .thumbs
                .lock()
                .unwrap()
                .get(&key)
                .filter(|(at, _)| at.elapsed() < THUMB_MAX_AGE)
                .map(|(_, img)| img.clone())
        };
        if let Some(img) = fresh(&self.0) {
            return Ok(img);
        }
        // Requests for the same thumbnail wait for the capture in flight and share it
        let lock = {
            let mut keys = self.0.thumb_keys.lock().unwrap();
            // Only entries some request still holds stay (a held one keeps its count > 1)
            keys.retain(|_, m| Arc::strong_count(m) > 1);
            keys.entry(key.clone()).or_default().clone()
        };
        let one = lock.lock_owned().await;
        if let Some(img) = fresh(&self.0) {
            return Ok(img);
        }
        if let Some(at) = self.0.thumb_failed.lock().unwrap().get(&key) {
            if at.elapsed() < THUMB_FAIL_BACKOFF {
                return Err(Error::not_found("No thumbnail right now"));
            }
        }
        let gate = self
            .0
            .thumb_gate
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Error::internal("thumbnails are shutting down"))?;
        // The capture holds its slot and its key until it really ends, even when the asker
        // (a TV whose request was dropped) stops waiting
        let me = self.clone();
        let id_owned = id.to_string();
        let r = tokio::spawn(async move {
            let _hold = (gate, one);
            me.capture_thumbnail(kind, &id_owned).await
        })
        .await
        .map_err(|e| {
            Error::internal("No preview right now. Try again.")
                .with_detail(format_args!("thumbnail capture: {e}"))
        })?;
        match &r {
            Ok(_) => {
                self.0.thumb_failed.lock().unwrap().remove(&key);
            }
            Err(_) => {
                let mut failed = self.0.thumb_failed.lock().unwrap();
                failed.retain(|_, at| at.elapsed() < THUMB_FAIL_BACKOFF);
                failed.insert(key.clone(), Instant::now());
            }
        }
        let img = r?;
        let mut thumbs = self.0.thumbs.lock().unwrap();
        thumbs.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(30));
        thumbs.insert(key, (Instant::now(), img.clone()));
        Ok(img)
    }

    async fn capture_thumbnail(&self, kind: SourceKind, id: &str) -> Result<Arc<Vec<u8>>> {
        let snap = self.snapshot().await?;
        let p = self.0.platform.clone();
        let img = match kind {
            SourceKind::Display => {
                let mon = Self::find_display(&snap, id).ok_or_else(|| {
                    Error::not_found("That monitor isn't available. Pick another, or try again.")
                })?;
                blocking(move || p.thumbnails.output(&mon, THUMB_MAX_WIDTH)).await?
            }
            SourceKind::Program => {
                let win = snap
                    .windows
                    .into_iter()
                    .find(|w| w.id == id)
                    .ok_or_else(|| Error::not_found("Unknown program"))?;
                blocking(move || p.thumbnails.window(&win, THUMB_MAX_WIDTH)).await?
            }
            SourceKind::Screen => {
                let screen = snap
                    .monitors
                    .into_iter()
                    .find(|m| m.connector == SCREEN_NAME)
                    .ok_or_else(|| Error::not_found("The device's display isn't there"))?;
                blocking(move || p.thumbnails.output(&screen, THUMB_MAX_WIDTH)).await?
            }
        };
        Ok(Arc::new(img))
    }

    /// Thumbnail of whatever the engine streams now (desktop "Live preview").
    pub async fn current_thumbnail(&self) -> Result<Arc<Vec<u8>>> {
        let sel = self.0.rt.lock().unwrap().selected.clone();
        match sel {
            Some(s) => self.thumbnail(s.kind, &s.id).await,
            None => Err(Error::not_found("Nothing selected")),
        }
    }

    // ------------------------------------------------------------ pairing

    /// `moonlight_cert` (link v1.4): the TV's Moonlight client certificate, registered
    /// with the engine when the user approves.
    pub fn pair_request(
        &self,
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<NewRequest> {
        self.pair_request_from(None, device_id, device_name, moonlight_cert)
    }

    /// The name a pairing request goes on with. One with nothing left once cleaned: this
    /// device's name when it paired before (as the name with a PIN), else the default. No
    /// name at all stays as sent, and the request refuses it.
    fn pairing_name(&self, device_id: &str, sent: &str) -> String {
        let cleaned = crate::pairing::safe_text(sent);
        if sent.trim().is_empty() {
            return sent.to_string();
        }
        if !cleaned.is_empty() {
            return cleaned;
        }
        self.device_name(device_id.trim())
            .map(|n| crate::pairing::safe_text(&n))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| crate::pairing::DEFAULT_DEVICE_NAME.to_string())
    }

    /// A pairing request from the link's peer `source`: one pending request per address
    /// (`pairing::Pairing::request_from`).
    pub fn pair_request_from(
        &self,
        source: Option<std::net::IpAddr>,
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<NewRequest> {
        self.refuse_plain_for_encrypted(device_id, moonlight_cert)?;
        let device_name = self.pairing_name(device_id, device_name);
        let r = self
            .pairing()
            .request_from(source, device_id, &device_name, moonlight_cert)?;
        // Never the code or the token; a TV asking again within the minute isn't repeated
        if PAIR_REQUEST_LOG
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .allow(device_id.trim(), std::time::Instant::now())
        {
            crate::hlog!(
                "pyrovision: pairing: {} asks to pair (the code expires in {} s)",
                device_name,
                r.expires_in
            );
        }
        self.emit(Event::Pairing);
        Ok(r)
    }

    /// A plain (v1) pairing for a device whose link is encrypted, by its id or its
    /// certificate: `403 tls_required` (T4 review M1). Its TV never pairs plain again, so only
    /// an old app or another machine asks, and approving would take its pinned token away.
    fn refuse_plain_for_encrypted(
        &self,
        device_id: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<()> {
        let device_id = device_id.trim();
        let cert = moonlight_cert.and_then(cert_sha256);
        let encrypted = self.0.store.read(|c| {
            c.devices.iter().any(|d| {
                d.link_tls
                    && (d.device_id == device_id
                        || (cert.is_some() && d.client_cert_sha256 == cert))
            })
        });
        if encrypted {
            return Err(Error::new(Code::TlsRequired, PLAIN_FOR_ENCRYPTED));
        }
        Ok(())
    }

    /// A pairing v2 request over TLS, whose handshake showed client certificate `cert_c`
    /// (`pairing::Pairing::request_v2`). Nothing is logged or shown until the TV's nonce comes
    /// ([`Self::pair_nonce`]).
    pub fn pair_request_v2(
        &self,
        source: Option<std::net::IpAddr>,
        cert_c: [u8; 32],
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<crate::pairing::NewRequestV2> {
        let device_name = self.pairing_name(device_id, device_name);
        let mut pairing = self.pairing();
        // Read under the lock: a key replaced before it isn't used, one replaced after it is
        // found by the next `pairing()`
        let s = self.link_identity().spki_sha256;
        let r = pairing.request_v2(source, s, cert_c, device_id, &device_name, moonlight_cert)?;
        // Not listed, and it replaced nothing listed: the reveal says so
        Ok(r)
    }

    /// The TV's nonce for a v2 request: the Host's nonce. The first time the request is
    /// listed, with its code (`pairing::Pairing::nonce`).
    pub fn pair_nonce(&self, request_id: &str, cert_c: [u8; 32], nt: [u8; 32]) -> Result<[u8; 32]> {
        let (nh, revealed) = {
            let mut pairing = self.pairing();
            let mut budget = self.0.reveals.lock().unwrap_or_else(|p| p.into_inner());
            pairing.nonce(request_id, cert_c, nt, &mut budget)?
        };
        if let Some(name) = revealed {
            crate::hlog!(
                "pyrovision: pairing: {} asks to pair over the encrypted link",
                name
            );
            self.emit(Event::Pairing);
        }
        Ok(nh)
    }

    /// Whether a pairing request from this address may go on (`pairing::AddressRate`): the link
    /// refuses more than a few a minute from one address.
    pub fn allow_pair_request_from(&self, addr: std::net::IpAddr) -> bool {
        self.0
            .pair_rate
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .allow(addr, std::time::Instant::now())
    }

    pub fn pair_poll(&self, request_id: &str) -> Result<PollStatus> {
        self.pair_poll_from(None, request_id)
    }

    /// A poll from the link's peer `source`: a request answers only the address it came
    /// from (`pairing::Pairing::poll_from`).
    pub fn pair_poll_from(
        &self,
        source: Option<std::net::IpAddr>,
        request_id: &str,
    ) -> Result<PollStatus> {
        self.pair_poll_with(source, None, request_id)
    }

    /// [`Self::pair_poll_from`] with the TLS client certificate's hash, if any: a v2 request
    /// answers only its own certificate (`pairing::Pairing::poll_with`).
    pub fn pair_poll_with(
        &self,
        source: Option<std::net::IpAddr>,
        cert_c: Option<[u8; 32]>,
        request_id: &str,
    ) -> Result<PollStatus> {
        let mut pairing = self.pairing();
        let status = pairing.poll_with(source, cert_c, request_id)?;
        if status == PollStatus::Expired {
            if let Some(name) = pairing.note_expired(request_id) {
                drop(pairing);
                crate::hlog!("pyrovision: pairing: {name}'s code expired before it was approved");
                self.emit(Event::Pairing);
            }
        }
        Ok(status)
    }

    /// The requests waiting for the user. An expiry seen here is logged once (the window's
    /// refresh and the app's expiry timer ask at the end of the 5 minutes): the TV may count
    /// down by itself and never poll again (VM 0021 #9).
    pub fn pending_pairings(&self) -> Vec<PendingRequest> {
        let (pending, expired) = {
            let mut pairing = self.pairing();
            (pairing.pending(), pairing.take_newly_expired())
        };
        for name in expired {
            crate::hlog!("pyrovision: pairing: {name}'s code expired before it was approved");
        }
        pending
    }

    /// The user approved the request on the desktop. With the TV's Moonlight certificate
    /// (link v1.4) the Host first registers it with the engine, so the approval also pairs
    /// the stream (one pairing); the TV gets the engine's identity with its token. Any
    /// engine failure (an engine without the API, down, refused) only leaves that out: the
    /// TV then pairs the stream with the PIN relay.
    pub async fn approve_pairing(&self, request_id: &str) -> Result<DeviceView> {
        let approving = self.pairing().approving(request_id)?;
        // A plain request made before its device paired encrypted
        if approving.tls_cert_sha256.is_none() {
            self.refuse_plain_for_encrypted(
                &approving.device_id,
                approving.moonlight_cert.as_deref(),
            )?;
        }
        // Kept whatever the engine answers: a TV whose registration failed relays its PIN,
        // and the relay matches on this
        // Pairing v2: the handshake's certificate, which the link checked a sent PEM against
        let client_cert_sha256 = match approving.tls_cert_sha256 {
            Some(c) => Some(crate::util::hex(&c)),
            None => approving.moonlight_cert.as_deref().and_then(cert_sha256),
        };
        let link_tls = approving.tls_cert_sha256.is_some();
        let registered = match &approving.moonlight_cert {
            Some(cert) => match self
                .register_stream_client(&approving.device_name, cert)
                .await
            {
                Ok(r) => Some(r),
                Err(e) => {
                    crate::hlog!(
                        "pyrovision: couldn't register {}'s stream certificate with the engine \
                         (the TV falls back to the PIN): {}",
                        approving.device_name,
                        e.full()
                    );
                    None
                }
            },
            None => None,
        };
        // Denied, expired or replaced while the engine answered: nothing is approved. An
        // engine record made meanwhile is harmless (no link token goes with it) and the
        // next approval of this TV reuses it.
        let (engine, engine_client_uuid) = match registered {
            Some((identity, uuid)) => (Some(identity), Some(uuid)),
            None => (None, None),
        };
        // The pairing stays locked until the device is saved: a TV polling meanwhile
        // never gets a token that isn't saved, and a failed save takes the approval back
        // Settings restored meanwhile are taken now: their key may refuse this request
        self.0.store.adopt_restored();
        let mut pairing = self.pairing();
        let a = pairing.approve(request_id, engine)?;
        let now = now_unix();
        let mut dev = PairedDevice {
            device_id: a.device_id.clone(),
            device_name: a.device_name.clone(),
            token_sha256: sha256_hex(a.token.as_bytes()),
            paired_at: now,
            last_seen: now,
            engine_client_uuid,
            client_cert_sha256,
            network_test: None,
            screen: None,
            knows_screen: false,
            display: None,
            app: None,
            last_address: a.source,
            link_tls,
            pair_again: false,
        };
        let saved = self.0.store.update(|c| {
            dev.pair_again = a.link_spki.is_some_and(|s| names_other_key(c, &s));
            let old = c.devices.iter().find(|d| d.device_id == a.device_id);
            // A re-pair that fell back to the PIN keeps the engine client it had
            if dev.engine_client_uuid.is_none() {
                dev.engine_client_uuid = old.and_then(|d| d.engine_client_uuid.clone());
            }
            // And an old TV app that re-pairs without a certificate keeps its fingerprint
            if dev.client_cert_sha256.is_none() {
                dev.client_cert_sha256 = old.and_then(|d| d.client_cert_sha256.clone());
            }
            // The same device on the same network: its last network test still holds
            dev.network_test = old.and_then(|d| d.network_test.clone());
            // And its own screen choice, and what it speaks
            dev.screen = old.and_then(|d| d.screen.clone());
            dev.knows_screen = old.is_some_and(|d| d.knows_screen);
            dev.display = old.and_then(|d| d.display.clone());
            dev.app = old.and_then(|d| d.app.clone());
            c.devices.retain(|d| d.device_id != a.device_id);
            c.devices.push(dev.clone());
        });
        if let Err(e) = saved {
            pairing.unapprove(request_id);
            drop(pairing);
            return Err(if crate::store::is_restoring(&e) {
                Error::conflict(crate::store::RESTORING)
            } else {
                Error::from(e)
            });
        }
        drop(pairing);
        self.0.moves.lock().unwrap().pending.remove(&dev.device_id);
        crate::hlog!("pyrovision: pairing: {} approved", dev.device_name);
        self.emit(Event::Pairing);
        Ok(DeviceView::from(&dev))
    }

    /// Register a TV's Moonlight certificate with the engine (patch 0013) and read the
    /// engine's identity for the TV. The identity comes first: an engine without the API
    /// answers 404 there and nothing is registered.
    async fn register_stream_client(
        &self,
        device_name: &str,
        cert: &str,
    ) -> Result<(EngineIdentity, String)> {
        let engine = self.engine();
        let identity = engine.identity().await?;
        let client = engine.register_client(device_name, cert).await?;
        if !client.can_launch() {
            crate::hlog!(
                "pyrovision: the engine gave {device_name} no permission to start streams \
                 (it isn't the engine's first client)"
            );
        }
        Ok((identity, client.uuid))
    }

    pub fn deny_pairing(&self, request_id: &str) -> Result<()> {
        let name = {
            let mut pairing = self.pairing();
            pairing.deny(request_id)?;
            pairing.device_name(request_id)
        };
        if let Some(name) = name {
            crate::hlog!("pyrovision: pairing: {name} denied");
        }
        self.emit(Event::Pairing);
        Ok(())
    }

    pub fn devices(&self) -> Vec<DeviceView> {
        let mut out: Vec<DeviceView> = self
            .0
            .store
            .read(|c| c.devices.iter().map(DeviceView::from).collect());
        for d in out.iter_mut() {
            d.display = self.client_display_of(&d.device_id);
        }
        out
    }

    /// `POST /v1/client/network` (v1.8): keep the device's last network test with its
    /// pairing (it survives a restart) and show it on the device's row.
    pub fn record_network_test(&self, device_id: &str, test: NetworkTest) -> Result<()> {
        test.validate().map_err(Error::bad_request)?;
        // The TV sends its last result each time the link comes up: an unchanged one is not
        // written again (nor announced)
        let unchanged = self.0.store.read(|c| {
            c.devices
                .iter()
                .find(|d| d.device_id == device_id)
                .map(|d| d.network_test.as_ref() == Some(&test))
        });
        match unchanged {
            None => return Err(Error::not_found("Unknown device")),
            Some(true) => return Ok(()),
            Some(false) => {}
        }
        let found = self.0.store.update(|c| {
            c.devices
                .iter_mut()
                .find(|d| d.device_id == device_id)
                .map(|d| d.network_test = Some(test))
                .is_some()
        })?;
        if !found {
            return Err(Error::not_found("Unknown device"));
        }
        self.emit(Event::Pairing);
        Ok(())
    }

    pub fn rename_device(&self, device_id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(Error::bad_request("Use 1 to 64 characters."));
        }
        let found = self.0.store.update(|c| {
            c.devices
                .iter_mut()
                .find(|d| d.device_id == device_id)
                .map(|d| d.device_name = name.to_string())
                .is_some()
        })?;
        if !found {
            return Err(Error::not_found("Unknown device"));
        }
        self.emit(Event::Pairing);
        Ok(())
    }

    /// Forget a TV: its link token and name at once, then (best effort) its stream certificate
    /// in the engine, unless another paired device uses the same engine client. A device with
    /// no engine client noted (`owned_clients`: it is known by its name) loses the clients of
    /// that name no other device owns, so neither it nor the name the Host gave it stays behind.
    /// An engine failure is logged; the TV is unpaired from the Host either way.
    pub async fn unpair(&self, device_id: &str) -> Result<()> {
        let removed = self.0.store.update(|c| {
            let gone = c
                .devices
                .iter()
                .position(|d| d.device_id == device_id)
                .map(|i| c.devices.remove(i))?;
            let engine_uuid = gone.engine_client_uuid.clone().filter(|u| {
                !c.devices
                    .iter()
                    .any(|d| d.engine_client_uuid.as_ref() == Some(u))
            });
            Some((gone, engine_uuid))
        })?;
        let Some((gone, engine_uuid)) = removed else {
            return Err(Error::not_found("Unknown device"));
        };
        let pending = self.0.moves.lock().unwrap().pending.remove(device_id);
        let certs = gone
            .client_cert_sha256
            .as_deref()
            .and_then(crate::pairing::parse_hex32)
            .into_iter()
            .chain(pending.map(|p| p.cert));
        for c in certs {
            self.cut(LinkCut::Cert(c));
        }
        self.emit(Event::Unpaired {
            device_id: device_id.to_string(),
        });
        self.emit(Event::Pairing);
        let mut engine_uuids: Vec<String> = engine_uuid.into_iter().collect();
        if gone.engine_client_uuid.is_none() {
            match self.engine().clients().await {
                Ok(clients) => {
                    // Only when exactly one engine client has its name, as adopt_engine_clients
                    // requires: with two, one may be a device paired with a code under the same
                    // name, and the name can't tell which is this one's
                    let lone = [gone.clone()];
                    let its = owned_clients(&lone, &clients);
                    let others = self.0.store.read(|c| owned_clients(&c.devices, &clients));
                    if its.len() == 1 {
                        engine_uuids.extend(its.into_iter().filter(|u| !others.contains(u)));
                    } else if its.len() > 1 {
                        crate::hlog!(
                            "pyrovision: {} engine clients have {device_id}'s name: none is removed",
                            its.len()
                        );
                    }
                }
                Err(e) => crate::hlog!(
                    "pyrovision: couldn't look for {device_id}'s stream certificate in the engine: {}",
                    e.full()
                ),
            }
        }
        for uuid in engine_uuids {
            match self.engine().unpair_client(&uuid).await {
                Ok(true) => {}
                Ok(false) => crate::hlog!("pyrovision: the engine had no client {uuid} to remove"),
                Err(e) => crate::hlog!(
                    "pyrovision: couldn't remove {device_id}'s stream certificate from the engine: {}",
                    e.full()
                ),
            }
        }
        Ok(())
    }

    /// The paired device for a bearer token, if any. Bumps `last_seen`.
    pub fn authenticate(&self, token: &str) -> Option<String> {
        self.authenticate_from(token, None)
    }

    /// [`Host::authenticate`] for a request from `peer`: also remembers that address as the
    /// device's ([`Host::is_paired_address`]). Plain HTTP ([`Host::authenticate_link`]): an
    /// encrypted device's token is `None` here.
    pub fn authenticate_from(&self, token: &str, peer: Option<std::net::IpAddr>) -> Option<String> {
        self.authenticate_link(token, peer, None).ok().flatten()
    }

    /// The paired device for a bearer token on a link connection whose TLS side is `tls`
    /// (`None`: plain HTTP). `Ok(None)` for a token no device has (the link answers `401`).
    /// An encrypted device, or a new token from `POST /v1/link/upgrade`, on plain HTTP gets
    /// `403 tls_required`; over TLS without the device's certificate, `403 wrong_client`
    /// (design link-encryption.md §7). A new token's first use moves the device over.
    pub fn authenticate_link(
        &self,
        token: &str,
        peer: Option<std::net::IpAddr>,
        tls: Option<&crate::link_tls::TlsInfo>,
    ) -> Result<Option<String>> {
        if token.len() != 64 {
            return Ok(None);
        }
        let hash = sha256_hex(token.as_bytes());
        // Over TLS: the client certificate's hash, if one was sent
        let cert = tls.map(|t| t.client.map(|p| crate::util::hex(&p.cert_sha256)));
        let moved = self.first_use(&hash, cert.as_ref(), tls.map(|t| t.link_spki))?;
        let now = now_unix();
        let device = self.0.store.update_quiet(|c| {
            let d = c
                .devices
                .iter_mut()
                .find(|d| ct_eq(d.token_sha256.as_bytes(), hash.as_bytes()))?;
            if let Err(e) = link_allowed(d, cert.as_ref()) {
                return Some(Err(e));
            }
            d.last_seen = now;
            if let Some(ip) = peer {
                d.last_address = Some(ip.to_canonical());
            }
            Some(Ok(d.device_id.clone()))
        });
        let device = device.transpose()?;
        if moved.is_some() && device.is_none() {
            // Unpaired between the swap and here
            return Ok(None);
        }
        if device.is_some() {
            let was_idle = !self.polling_is_active();
            self.0.activity.lock().unwrap().last_link_request = Some(Instant::now());
            if was_idle {
                self.0.wake.notify_one();
            }
        }
        Ok(device)
    }

    /// When `hash` is a pending new token: its first use, over TLS with the certificate it
    /// was issued to. Swaps the device's token, binds the certificate and sets `link_tls`, in
    /// one save, and only if the device still has the token it was issued against. Some(id)
    /// once swapped. A failed save swaps nothing and keeps the token pending, so a restart
    /// can't bring back an old token the TV has dropped. `link_spki`: the Host key the TV
    /// accepted on this connection.
    fn first_use(
        &self,
        hash: &str,
        cert: Option<&Option<String>>,
        link_spki: Option<[u8; 32]>,
    ) -> Result<Option<String>> {
        let mut moves = self.0.moves.lock().unwrap();
        let ttl = self.0.opts.upgrade_token_ttl;
        moves.pending.retain(|_, p| p.issued.elapsed() < ttl);
        let Some((id, p)) = moves
            .pending
            .iter()
            .find(|(_, p)| ct_eq(p.sha256.as_bytes(), hash.as_bytes()))
        else {
            return Ok(None);
        };
        let bound = crate::util::hex(&p.cert);
        match cert {
            None => return Err(Error::new(Code::TlsRequired, TLS_REQUIRED)),
            Some(c) if c.as_deref() != Some(bound.as_str()) => {
                return Err(Error::new(Code::WrongClient, WRONG_CLIENT))
            }
            Some(_) => {}
        }
        let id = id.clone();
        let old = p.old_sha256.clone();
        let new = p.sha256.clone();
        // Not held over the save: taking restored settings there runs on_adopt, which locks it
        drop(moves);
        let saved = self.0.store.update(|c| {
            let pair_again = link_spki.is_some_and(|s| names_other_key(c, &s));
            let d = c
                .devices
                .iter_mut()
                .find(|d| d.device_id == id && d.token_sha256 == old)?;
            d.token_sha256 = new.clone();
            d.client_cert_sha256 = Some(bound);
            d.link_tls = true;
            d.pair_again = pair_again;
            Some(d.device_name.clone())
        });
        let name = match saved {
            Ok(name) => name,
            Err(e) => {
                crate::hlog!(
                    "pyrovision: link: couldn't save {id}'s move to the encrypted link: {e}"
                );
                return Err(Error::internal(
                    "Pyrovision Host couldn't save its settings. Try again in a moment.",
                ));
            }
        };
        {
            let mut moves = self.0.moves.lock().unwrap();
            if moves.pending.get(&id).is_some_and(|p| p.sha256 == new) {
                moves.pending.remove(&id);
            }
        }
        let Some(name) = name else {
            return Ok(None);
        };
        crate::hlog!("pyrovision: link: {name} moved to the encrypted link");
        self.emit(Event::Pairing);
        Ok(Some(id))
    }

    /// `POST /v1/link/prove`: HMAC under the device's stored token hash over the Host's key,
    /// the TV's certificate `cert_c` and its `nonce` (`pairing::link_proof`). An unknown
    /// `device_id` gets one under a key derived from the saved link key: it looks the same and,
    /// like a real one, stays the same across restarts.
    pub fn link_prove(&self, device_id: &str, cert_c: [u8; 32], nonce: [u8; 32]) -> [u8; 32] {
        use sha2::Digest;
        let identity = self.link_identity();
        let s = identity.spki_sha256;
        let k = self
            .0
            .store
            .read(|c| {
                c.devices
                    .iter()
                    .find(|d| d.device_id == device_id)
                    .and_then(|d| crate::pairing::parse_hex32(&d.token_sha256))
            })
            .unwrap_or_else(|| {
                let mut h = sha2::Sha256::new();
                h.update(b"pyrovision unknown device proof v1\0");
                h.update(&identity.key_pkcs8);
                h.update(device_id.as_bytes());
                h.finalize().into()
            });
        crate::pairing::link_proof(&k, &s, &cert_c, &nonce)
    }

    /// Whether a `POST /v1/link/prove` from this address may go on (`pairing::AddressRate`).
    pub fn allow_prove_from(&self, addr: std::net::IpAddr) -> bool {
        self.0
            .prove_rate
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .allow(addr, Instant::now())
    }

    /// `POST /v1/link/upgrade` over TLS with client certificate `cert_c`, on a connection made
    /// under the Host key `link_spki`: a new token for the device whose token is `old_token`.
    /// The device's record is unchanged until the new token's first use
    /// ([`Host::authenticate_link`]); until then a repeat answers the same token, and after
    /// [`HostOptions::upgrade_token_ttl`] or a restart the next call issues another. The
    /// certificate must be the one the Host knows for the device: its record's, else its engine
    /// client's, else whichever comes first (design §6); another gets `403 wrong_client`.
    pub async fn link_upgrade(
        &self,
        old_token: &str,
        cert_c: [u8; 32],
        link_spki: [u8; 32],
        peer: Option<std::net::IpAddr>,
    ) -> Result<String> {
        let tls = crate::link_tls::TlsInfo {
            link_spki,
            client: Some(crate::link_tls::PeerCert {
                cert_sha256: cert_c,
            }),
        };
        let id = match self.authenticate_link(old_token, peer, Some(&tls)) {
            Err(e) if e.code == Code::WrongClient => {
                crate::hlog!(
                    "pyrovision: link: refused a move to the encrypted link: another client \
                     certificate than the device's recorded one"
                );
                return Err(e);
            }
            r => r?.ok_or_else(|| Error::new(Code::UnknownToken, "Unknown token"))?,
        };
        let hash = sha256_hex(old_token.as_bytes());
        let cert = crate::util::hex(&cert_c);
        if let Some(t) = self.pending_for(&id, &hash, cert_c)? {
            return Ok(t);
        }
        let (name, recorded, engine_uuid) = self
            .0
            .store
            .read(|c| {
                c.devices.iter().find(|d| d.device_id == id).map(|d| {
                    (
                        d.device_name.clone(),
                        d.client_cert_sha256.clone(),
                        d.engine_client_uuid.clone(),
                    )
                })
            })
            .ok_or_else(|| Error::new(Code::UnknownToken, "Unknown token"))?;
        let known = match (recorded, engine_uuid) {
            (Some(c), _) => Some(c),
            (None, Some(uuid)) => self.engine_client_cert(&uuid).await?,
            (None, None) => None,
        };
        if known.is_some_and(|k| !k.eq_ignore_ascii_case(&cert)) {
            crate::hlog!(
                "pyrovision: link: refused {name}'s move to the encrypted link: another client \
                 certificate than the one the Host knows for it"
            );
            return Err(Error::new(Code::WrongClient, WRONG_CLIENT));
        }
        // Again, under the lock that inserts: another upgrade may have issued one meanwhile
        let mut moves = self.0.moves.lock().unwrap();
        if let Some(t) = self.pending_in(&mut moves, &id, &hash, cert_c)? {
            return Ok(t);
        }
        let window = self.0.opts.upgrade_window;
        let now = Instant::now();
        let issued = moves.issued.entry(id.clone()).or_default();
        issued.retain(|t| now.duration_since(*t) < window);
        if issued.len() >= UPGRADES_PER_WINDOW {
            return Err(Error::conflict(
                "Too many link upgrades. Wait a few minutes.",
            ));
        }
        issued.push(now);
        moves.issued.retain(|_, v| !v.is_empty());
        let token = crate::pairing::new_token();
        moves.pending.insert(
            id,
            PendingToken {
                old_sha256: hash,
                sha256: sha256_hex(token.as_bytes()),
                token: token.clone(),
                cert: cert_c,
                issued: now,
            },
        );
        Ok(token)
    }

    /// The pending token issued against `hash`, while it lasts: for `cert_c` the same token
    /// again (a lost answer), for another certificate `403 wrong_client`.
    fn pending_for(&self, id: &str, hash: &str, cert_c: [u8; 32]) -> Result<Option<String>> {
        let mut moves = self.0.moves.lock().unwrap();
        self.pending_in(&mut moves, id, hash, cert_c)
    }

    fn pending_in(
        &self,
        moves: &mut Moves,
        id: &str,
        hash: &str,
        cert_c: [u8; 32],
    ) -> Result<Option<String>> {
        let ttl = self.0.opts.upgrade_token_ttl;
        moves.pending.retain(|_, p| p.issued.elapsed() < ttl);
        match moves.pending.get(id) {
            Some(p) if p.old_sha256 == hash && p.cert == cert_c => Ok(Some(p.token.clone())),
            Some(p) if p.old_sha256 == hash => {
                crate::hlog!(
                    "pyrovision: link: refused a move to the encrypted link for {id}: another \
                     client certificate than the one its pending token was issued to"
                );
                Err(Error::new(Code::WrongClient, WRONG_CLIENT))
            }
            _ => Ok(None),
        }
    }

    /// The certificate hash the engine lists for client `uuid` (engine patch 0261), `None`
    /// when it lists none or no such client. An engine that can't answer binds nothing:
    /// `503`, and the TV tries again later.
    async fn engine_client_cert(&self, uuid: &str) -> Result<Option<String>> {
        let clients = self.engine().clients().await.map_err(|e| {
            crate::hlog!(
                "pyrovision: link: couldn't ask the engine for a TV's certificate: {}",
                e.full()
            );
            Error::new(
                Code::EngineUnavailable,
                "The streaming engine isn't answering. Try again in a moment.",
            )
        })?;
        Ok(clients
            .into_iter()
            .find(|c| c.uuid.eq_ignore_ascii_case(uuid))
            .and_then(|c| c.cert_sha256))
    }

    /// Ends of live TLS connections: each takes [`LinkCut`]s from here (`link::serve_app`).
    pub fn link_cuts(&self) -> broadcast::Receiver<LinkCut> {
        self.0.link_cuts.subscribe()
    }

    fn cut(&self, c: LinkCut) {
        let _ = self.0.link_cuts.send(c);
    }

    /// Whether `ip` is a paired device's last address (`PairedDevice::last_address`) and
    /// that device was seen in the last [`PAIRED_ADDRESS_KEPT`]. A loopback address never
    /// is: every program on this PC shares it.
    pub fn is_paired_address(&self, ip: std::net::IpAddr) -> bool {
        self.is_paired_address_at(ip, now_unix())
    }

    /// [`Host::is_paired_address`] at `now` (unix seconds).
    pub fn is_paired_address_at(&self, ip: std::net::IpAddr, now: u64) -> bool {
        let ip = ip.to_canonical();
        if ip.is_loopback() {
            return false;
        }
        self.0.store.read(|c| {
            c.devices.iter().any(|d| {
                d.last_address == Some(ip) && now.saturating_sub(d.last_seen) < PAIRED_ADDRESS_KEPT
            })
        })
    }

    /// The link can't yet tell an unknown token from one it should know: this Host made
    /// its id because it found no settings, less than [`store::FRESH_WINDOW_SECS`] ago, and
    /// no device is paired. A TV's token may belong to settings an upgrade or repair hasn't
    /// put back yet, so it is answered "not ready" rather than 401, which makes the TV
    /// forget its pairing. Each answer may first take settings restored on disk
    /// ([`Store::adopt_restored_limited`]): then it is false, and the token is worth
    /// checking again.
    ///
    /// [`store::FRESH_WINDOW_SECS`]: crate::store::FRESH_WINDOW_SECS
    /// [`Store::adopt_restored_limited`]: crate::store::Store::adopt_restored_limited
    pub fn link_not_ready(&self) -> bool {
        let store = &self.0.store;
        // An adoption emits Pairing and Config (the hook set in Host::new)
        if store.not_ready() {
            return !store.adopt_restored_limited();
        }
        // The window has closed but no device paired yet: a restore that lands late is
        // still taken before the 401 (the caller checks the token again)
        if store.is_fresh() {
            store.adopt_restored_limited();
        }
        false
    }

    /// Whether this device's link is encrypted: its plain WebSockets, opened with a token it
    /// has since left behind, must close.
    pub fn link_is_encrypted(&self, device_id: &str) -> bool {
        self.0.store.read(|c| {
            c.devices
                .iter()
                .any(|d| d.device_id == device_id && d.link_tls)
        })
    }

    /// Is this device still paired (for open WebSockets)?
    pub fn is_paired(&self, device_id: &str) -> bool {
        self.0
            .store
            .read(|c| c.devices.iter().any(|d| d.device_id == device_id))
    }

    /// Persist `last_seen` bumps and other changes made in memory only, checked at most
    /// once a minute; nothing is written when nothing changed ([`Store::save_changes`]).
    /// Never after Remove Pyrovision, which may have taken the settings folder.
    ///
    /// [`Store::save_changes`]: crate::store::Store::save_changes
    fn flush_last_seen(&self) {
        let due = {
            let mut rt = self.0.rt.lock().unwrap();
            let due = !rt.removing
                && rt
                    .last_seen_saved
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(60));
            if due {
                rt.last_seen_saved = Some(Instant::now());
            }
            due
        };
        if due {
            let _ = self.0.store.save_changes();
        }
    }

    /// Tests only: the poll loop's minute save at once, as if the minute had passed.
    #[doc(hidden)]
    pub fn flush_last_seen_now(&self) {
        self.0.rt.lock().unwrap().last_seen_saved = None;
        self.flush_last_seen();
    }

    // ------------------------------------------------------------ profiles

    pub fn profiles(&self) -> (Vec<Profile>, Option<String>) {
        self.0
            .store
            .read(|c| (c.profiles.clone(), c.active_profile.clone()))
    }

    /// Write the profile's engine settings. They apply from the next engine restart.
    pub async fn apply_profile(&self, id: &str) -> Result<()> {
        self.refuse_managed_outside()?;
        let profile = self
            .0
            .store
            .read(|c| c.profiles.iter().find(|p| p.id == id).cloned())
            .ok_or_else(|| Error::not_found("Unknown profile"))?;
        let mut changes: Vec<(String, String)> =
            vec![("max_bitrate".into(), profile.max_bitrate_kbps.to_string())];
        changes.extend(profile.engine_config.clone());
        self.engine().update_config(&changes).await?;
        self.0
            .store
            .update(|c| c.active_profile = Some(id.to_string()))?;
        self.emit(Event::Config);
        Ok(())
    }

    /// Restart the engine. Through its service when there is one that needs no
    /// elevation (the Linux user unit: it also picks up a binary or unit an update
    /// replaced, which the engine's own re-exec can't), else through its API first.
    pub async fn restart_engine(&self) -> Result<()> {
        self.refuse_managed_outside()?;
        self.refuse_while_removing()?;
        self.refuse_during_driver_change()?;
        let p = self.0.platform.clone();
        let svc = {
            let p = p.clone();
            blocking(move || Ok(p.engine.status())).await?
        };
        let result = if svc.installed && p.engine.restart_without_elevation() {
            self.engine_command(|p| p.engine.restart()).await
        } else {
            let engine = self.engine();
            match engine.probe().await {
                // It answers: noted from now on, while it restarts itself
                Ok(()) => {
                    let _held = self.engine_op().await?;
                    self.begin_engine_restart();
                    let r = engine.request_restart().await;
                    self.end_engine_restart(r.is_ok());
                    r
                }
                // Nothing answers, or it refuses the key in its control file (a restart writes
                // a new one): its service (elevated where that needs it)
                Err(e)
                    if crate::engine::is_not_reachable(&e) || crate::engine::is_key_refused(&e) =>
                {
                    self.refuse_approval_on_stream().await?;
                    self.engine_command(|p| p.engine.restart()).await
                }
                // Another program holds the port, or it fails: restarting its service
                // wouldn't change that
                Err(e) => Err(e),
            }
        };
        self.refresh_engine_info().await;
        result
    }

    // ------------------------------------------------------------ engine lifecycle

    /// At Host start: the engine runs whenever the Host does. Starts the engine service
    /// when it is installed and not running, and points a login entry that starts another
    /// copy of the Host (the AppImage before the package, a per-user Windows install before the
    /// per-machine one) at the installed one.
    pub async fn ensure_engine_running(&self) {
        if self.0.platform.engine.managed_outside() {
            crate::hlog!("pyrovision: the engine is managed outside Pyrovision: not started here");
            self.refresh_engine_info().await;
            return;
        }
        let stopped = self
            .guarded(move |p| {
                match p.autostart.repair() {
                    Ok(true) => {
                        crate::hlog!("pyrovision: the login entry now starts the installed Host")
                    }
                    Ok(false) => {}
                    Err(e) => crate::hlog!("pyrovision: login entry: {e}"),
                }
                let s = p.engine.status();
                Ok((s.installed && !s.active).then_some(s.name))
            })
            .await;
        if let Ok(Some(name)) = stopped {
            crate::hlog!("pyrovision: starting {name}");
            if let Err(e) = self.start_engine_quietly().await {
                crate::hlog!("pyrovision: can't start the engine: {e}");
            }
        }
        self.refresh_engine_info().await;
    }

    /// At Host start, after [`Self::ensure_engine_running`]: wait up to `limit` for the
    /// engine to answer, so what comes next (its display hooks) doesn't meet an engine that
    /// is still starting (it writes its control file a moment after its service starts).
    /// Health that ran meanwhile and found it silent runs again. Whether it answered.
    pub async fn wait_for_engine_start(&self, limit: Duration) -> bool {
        let began = Instant::now();
        let answered = loop {
            if self.engine().config().await.is_ok() {
                break true;
            }
            if began.elapsed() >= limit {
                break false;
            }
            tokio::time::sleep(ENGINE_START_POLL).await;
        };
        let stale = self
            .cached_health()
            .iter()
            .any(|c| c.id == "engine" && c.state != CheckState::Ok);
        if answered && stale {
            self.health().await;
        }
        answered
    }

    /// [`HostOptions::pair_op_budget`]. Read by the socket's pairing operations only, and the
    /// socket is unix-only: without the cfg a Windows build has no caller (dead code).
    #[cfg(unix)]
    pub(crate) fn pair_op_budget(&self) -> Duration {
        self.0.opts.pair_op_budget
    }

    /// HACK-1: an engine something else manages (a container's) is never started, stopped,
    /// restarted or configured by the Host, whatever the platform's other answers.
    pub(crate) fn refuse_managed_outside(&self) -> Result<()> {
        if self.0.platform.engine.managed_outside() {
            return Err(Error::conflict(crate::platform::headless::MANAGED_OUTSIDE));
        }
        Ok(())
    }

    /// Start the engine's service, noted as a start the Host asked for.
    async fn start_engine_quietly(&self) -> Result<()> {
        self.refuse_managed_outside()?;
        self.engine_command(|p| p.engine.start()).await
    }

    /// A start, restart or fix of the engine's service the Host asks for. Where it needs
    /// no elevation (the Linux user unit) it is noted while it runs, so its stop phase
    /// reads `restarting`; elsewhere (an elevated command, a UAC prompt that may wait) only
    /// once it returned successfully.
    async fn engine_command(
        &self,
        f: impl FnOnce(&Platform) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let guard = self.engine_op().await?;
        self.refuse_during_driver_change()?;
        let p = self.0.platform.clone();
        let in_flight = p.engine.restart_without_elevation();
        if in_flight {
            self.begin_engine_restart();
        }
        let h = self.clone();
        let r = blocking(move || {
            let _held = guard;
            h.refuse_while_removing()?;
            f(&p)
        })
        .await;
        if in_flight || r.is_ok() {
            self.end_engine_restart(r.is_ok());
        }
        r
    }

    pub async fn start_engine(&self) -> Result<()> {
        let r = self.start_engine_quietly().await;
        self.refresh_engine_info().await;
        r
    }

    /// Refuses an action that asks for an administrator's approval (Windows' UAC: the service's
    /// stop, the firewall's repair) while anything streams. The engine streams the secure
    /// desktop, so the prompt would show on the device, where nobody at the PC can approve
    /// it. The window offers to end the stream first ([`Self::end_stream_for_approval`]).
    async fn refuse_approval_on_stream(&self) -> Result<()> {
        if !self.0.platform.engine.control_raises_uac() {
            return Ok(());
        }
        match self.engine().session().await {
            Ok(s) if s.streaming() => Err(Error::new(Code::ApprovalOnStream, APPROVAL_ON_STREAM)),
            // Nothing streams, or the engine doesn't answer (then nothing streams either)
            _ => Ok(()),
        }
    }

    /// End every stream before an action that asks for approval, and wait (up to
    /// `APPROVAL_STREAM_END_WAIT`) until the engine says none is left, so the prompt shows at
    /// the PC. The window's "End stream" in the dialog that explains why.
    pub async fn end_stream_for_approval(&self) -> Result<()> {
        match self.quit().await {
            Ok(()) => {}
            Err(e) if e.code == Code::NoSession => return Ok(()),
            Err(e) => return Err(e),
        }
        let until = Instant::now() + APPROVAL_STREAM_END_WAIT;
        loop {
            match self.engine().session().await {
                Ok(s) if s.streaming() => {}
                _ => return Ok(()),
            }
            if Instant::now() >= until {
                return Err(Error::new(Code::ApprovalOnStream, STREAM_DIDNT_END));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub async fn stop_engine(&self) -> Result<()> {
        self.refuse_managed_outside()?;
        self.refuse_during_driver_change()?;
        self.refuse_approval_on_stream().await?;
        self.clear_engine_restart();
        let p = self.0.platform.clone();
        let r = blocking(move || p.engine.stop()).await;
        self.refresh_engine_info().await;
        r
    }

    /// Before Quit stops the engine (`stop_engine_on_quit`) where the stop asks for approval
    /// (Windows' UAC, which the engine would stream to the device): what Quit does about the
    /// engine. Only the engine's own session list decides:
    /// - nothing is there when asked first (connection refused, no control file): nothing
    ///   streams, the stop goes ahead (a timeout isn't that: quit without stopping);
    /// - it reports no stream: the stop goes ahead;
    /// - it reports a stream: the streams end through `/api/apps/close` (no approval), then the
    ///   list is read again until none is left (`APPROVAL_STREAM_END_WAIT`), whatever the close
    ///   answered (a timeout isn't "nothing streams"). Still a stream then: `Err`, Quit stops
    ///   nothing and stays, saying why;
    /// - anything else (a refused key, an error, another program at the port, an answer that
    ///   can't be read later): Quit goes on without stopping the engine, and the log says why.
    ///
    /// Elsewhere, or with the setting off, the stop goes ahead as chosen.
    pub async fn end_streams_before_quit(&self) -> Result<QuitStop> {
        if !self.0.store.read(|c| c.stop_engine_on_quit) {
            return Ok(QuitStop::Skip);
        }
        if !self.0.platform.engine.control_raises_uac() {
            return Ok(QuitStop::Stop);
        }
        let engine = self.engine();
        let skip = |why: String| {
            crate::hlog!("pyrovision: Quit leaves the engine running: {why}");
            Ok(QuitStop::Skip)
        };
        match engine.session().await {
            // Refused, or no control file: nothing is there, nothing streams. A timeout is an
            // engine that may be there and streaming, only slow: below, quit without stopping
            Err(e) if crate::engine::is_not_reachable(&e) && !crate::engine::is_timeout(&e) => {
                return Ok(QuitStop::Stop)
            }
            Err(e) => return skip(format!("its streams can't be read ({})", e.full())),
            Ok(s) if !s.streaming() => return Ok(QuitStop::Stop),
            Ok(_) => {}
        }
        self.expect_session_end(None, Outcome::Quit);
        if let Err(e) = engine.close_app().await {
            crate::hlog!(
                "pyrovision: Quit's end of the streams: {} (the engine's list decides)",
                e.full()
            );
        }
        let until = Instant::now() + APPROVAL_STREAM_END_WAIT;
        loop {
            match engine.session().await {
                Ok(s) if !s.streaming() => return Ok(QuitStop::Stop),
                Ok(_) if Instant::now() >= until => {
                    crate::hlog!(
                        "pyrovision: Quit leaves the engine running: the stream didn't end"
                    );
                    return Err(Error::new(Code::ApprovalOnStream, QUIT_STREAM_ON));
                }
                Ok(_) => {}
                Err(e) if Instant::now() >= until => {
                    return skip(format!(
                        "whether the stream ended can't be read ({})",
                        e.full()
                    ))
                }
                Err(_) => {}
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// When the user quits the Host: stops the engine when `stop` says so (what
    /// [`Self::end_streams_before_quit`] decided from the setting), after saving what changed
    /// in memory only (`last_seen`). Blocking; runs before the app exits.
    pub fn on_quit(&self, stop: QuitStop) {
        self.clear_engine_restart();
        // Streams still open end with the Host, as far as its log knows
        let ended = self
            .0
            .rt
            .lock()
            .unwrap()
            .sessions
            .close_all(Outcome::HostExit, now_unix());
        if let (Some(dir), false) = (&self.0.opts.state_dir, ended.is_empty()) {
            let path = dir.join(session_log::FILE);
            if let Err(e) = session_log::append(&path, &ended, session_log::CAP_BYTES) {
                crate::hlog!("pyrovision: can't write the session log: {e}");
            }
        }
        // What changed in memory only since the last minute's save (`last_seen` to the
        // second), before the stop that may wait; never after Remove Pyrovision, which may
        // have taken the settings
        let removing = self.0.rt.lock().unwrap().removing;
        if !removing {
            let _ = self.0.store.save_changes_at(now_unix(), true);
        }
        // A stream's end still waiting for the screen's release (`end_owed`): settled now,
        // or idle stays off and the apps set to close stay open after the Host is gone
        if std::mem::take(&mut self.0.rt.lock().unwrap().end_owed) {
            if let Err(e) = self.0.platform.power.end_stream() {
                crate::hlog!("pyrovision: couldn't give idle control back: {e}");
            }
            for id in self.take_windows_to_close() {
                let _ = self.0.platform.windows.close(&id);
            }
        }
        // Windows: the streams ended first (end_streams_before_quit), so the stop's approval
        // prompt shows at the PC
        if stop == QuitStop::Stop {
            // A driver change has it stopped, and brings it back
            let stopped = self
                .refuse_during_driver_change()
                .and_then(|()| self.0.platform.engine.stop());
            if let Err(e) = stopped {
                crate::hlog!("pyrovision: can't stop the engine: {e}");
            }
        }
    }

    /// Settings › Remove Pyrovision's list, recorded: the removal goes by exactly the paths
    /// shown here ([`leftovers::Target`]), never works them out again.
    pub fn scan_leftovers(
        &self,
        env: &leftovers::UserEnv,
        root: &std::path::Path,
    ) -> leftovers::Leftovers {
        let mut found = leftovers::scan(env, root);
        found.session = self
            .0
            .platform
            .engine
            .session_kept()
            .into_iter()
            .map(|(id, label)| leftovers::SessionSetting { id, label })
            .collect();
        self.0.rt.lock().unwrap().listed = found.targets.clone();
        found
    }

    /// Settings › Remove Pyrovision: stop the engine, confirm it stopped, remove the chosen
    /// items at the paths [`Self::scan_leftovers`] listed, and record them for
    /// [`Self::finish_removal`]. From the first step on, nothing starts or restarts the engine
    /// ([`Self::refuse_while_removing`]; starts already running finish first); a removal that
    /// doesn't get past the stop lifts that again. When the engine isn't confirmed stopped,
    /// nothing is removed and nothing is recorded ([`leftovers::Outcome::NotStopped`]).
    /// `Err`: refused or unlisted ids, or a removal that may have stopped part way.
    pub async fn remove_leftovers(&self, ids: Vec<String>) -> Result<leftovers::Outcome> {
        let listed = self.0.rt.lock().unwrap().listed.clone();
        leftovers::check_listed(&listed, &ids)?;
        self.0.rt.lock().unwrap().removing = true;
        // It would start the engine again after the removal's stop; none begins from here on
        let h = self.clone();
        if let Err(e) = blocking(move || h.refuse_during_driver_change()).await {
            self.0.rt.lock().unwrap().removing = false;
            return Ok(leftovers::Outcome::NotStopped { reason: e.message });
        }
        // Every engine start, restart or fix already past its check finishes first; one that
        // hangs (the unit has no start timeout) gives up the removal, removing nothing
        let drained =
            tokio::time::timeout(self.0.opts.removal_drain_wait, self.0.engine_ops.write()).await;
        match drained {
            Ok(guard) => drop(guard),
            Err(_) => {
                self.0.rt.lock().unwrap().removing = false;
                crate::hlog!("pyrovision: removal gave up: an engine start is still running");
                return Ok(leftovers::Outcome::NotStopped {
                    reason: START_STILL_RUNNING.into(),
                });
            }
        }
        if let Err(e) = self.stop_engine_confirmed().await {
            self.0.rt.lock().unwrap().removing = false;
            e.log_detail("removal");
            return Ok(leftovers::Outcome::NotStopped { reason: e.message });
        }
        let chosen: Vec<leftovers::Target> = listed
            .into_iter()
            .filter(|t| ids.iter().any(|i| i == t.id))
            .collect();
        // The lock and sleep settings the Host turned off go back first: their Undo, and the
        // values it needs in "Pairings and settings", go with the app
        let engine = self.0.platform.engine.clone();
        let mut items = blocking(move || Ok(put_back_session(&*engine))).await?;
        let (targets, which) = (chosen.clone(), ids.clone());
        items.extend(blocking(move || leftovers::remove(&targets, &which)).await?);
        self.0.rt.lock().unwrap().pending_removal = (chosen, ids);
        Ok(leftovers::Outcome::Removed { items })
    }

    /// After the app's window and event loop are gone: the items [`Self::remove_leftovers`]
    /// took go once more, at the same recorded paths (what the window or a stream record wrote
    /// while the app shut down), only after the engine is stopped and confirmed again. `None`:
    /// nothing was pending, or the engine couldn't be confirmed stopped (then nothing is
    /// touched; the log says why).
    pub async fn finish_removal(&self) -> Option<Vec<leftovers::Removed>> {
        let (targets, ids) = std::mem::take(&mut self.0.rt.lock().unwrap().pending_removal);
        if ids.is_empty() {
            return None;
        }
        if let Err(e) = self.stop_engine_confirmed().await {
            crate::hlog!("pyrovision: removal's second pass skipped: {}", e.full());
            return None;
        }
        let done = match blocking(move || leftovers::remove(&targets, &ids)).await {
            Ok(d) => d,
            Err(e) => {
                crate::hlog!("pyrovision: removal's second pass: {}", e.full());
                return None;
            }
        };
        for r in done.iter().filter(|r| !r.ok) {
            crate::hlog!(
                "pyrovision: {} stayed: {}",
                r.path.as_deref().unwrap_or(&r.id),
                r.reason.as_deref().unwrap_or("")
            );
        }
        Some(done)
    }

    /// A blocking step that writes something Remove Pyrovision lists (the login entry, the
    /// engine's login link, a fix): held as an [`Self::engine_op`] and refused on its own
    /// thread too once the removal began.
    async fn guarded<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Platform) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let guard = self.engine_op().await?;
        let (h, p) = (self.clone(), self.0.platform.clone());
        blocking(move || {
            let _held = guard;
            h.refuse_while_removing()?;
            f(&p)
        })
        .await
    }

    /// An engine start or restart: refused once Remove Pyrovision began, else held (shared)
    /// until it is done, so the removal waits for it before it stops the engine.
    async fn engine_op(&self) -> Result<tokio::sync::OwnedRwLockReadGuard<()>> {
        self.refuse_while_removing()?;
        let guard = self.0.engine_ops.clone().read_owned().await;
        // The removal may have begun while this waited
        self.refuse_while_removing()?;
        Ok(guard)
    }

    /// Refuses an engine start, restart or fix, and an update, once Remove Pyrovision began.
    fn refuse_while_removing(&self) -> Result<()> {
        if self.0.rt.lock().unwrap().removing {
            return Err(Error::conflict(REMOVING));
        }
        Ok(())
    }

    /// Refuses the engine's start, stop and restart while a driver change has it stopped: the
    /// change brings it back.
    fn refuse_during_driver_change(&self) -> Result<()> {
        if self.driver_changes() || self.0.platform.engine.driver_change_running() {
            return Err(Error::conflict(CHANGE_RUNS));
        }
        Ok(())
    }

    /// Streams close as at Quit and the engine stops; then it counts as stopped only on
    /// positive answers: the service manager, asked afresh, says the service is stopped (or
    /// that there is none), and nothing answers at the engine's API. Anything unknown is
    /// `Err`, saying what to do.
    async fn stop_engine_confirmed(&self) -> Result<()> {
        // The API's port, kept from the first pass: once the settings folder (and the control
        // file in it) is gone, the probe can't find the port, so a plain connect asks it
        if self.engine().known_port().is_none() {
            let _ = self.engine().probe().await;
        }
        let port = {
            let mut rt = self.0.rt.lock().unwrap();
            if let Some(p) = self.engine().known_port() {
                rt.removal_port = Some(p);
            }
            rt.removal_port
        };
        let h = self.clone();
        let (stop, service, name) = blocking(move || {
            h.on_quit(QuitStop::Skip);
            let engine = &h.0.platform.engine;
            let stop = engine.stop();
            Ok((stop, engine.stopped_now(), engine.status().name))
        })
        .await?;
        let api = self.engine().probe().await;
        let probe_down = matches!(&api, Err(e)
            if crate::engine::is_not_reachable(e) && !crate::engine::is_timeout(e));
        let port_down = match port {
            Some(port) => matches!(
                tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::net::TcpStream::connect(("127.0.0.1", port)),
                )
                .await,
                Ok(Err(_))
            ),
            None => true,
        };
        let api_down = probe_down && port_down;
        if service == Some(true) && api_down {
            if let Err(e) = &stop {
                crate::hlog!(
                    "pyrovision: removal's engine stop: {} (it is stopped)",
                    e.full()
                );
            }
            return Ok(());
        }
        let unit = if name.is_empty() {
            "pyrovision-engine"
        } else {
            &name
        };
        let service = match service {
            Some(true) => "stopped",
            Some(false) => "still running",
            None => "unknown",
        };
        let api = match &api {
            Ok(()) => "answers".to_string(),
            Err(e) => e.full(),
        };
        let api = format!("{api}, port {port:?} closed: {port_down}");
        Err(Error::conflict(format!(
            "The Pyrovision service didn't stop, so nothing was removed. Stop it in a terminal \
             with systemctl --user stop {unit}, then try again."
        ))
        .with_detail(format_args!(
            "service {service}, API: {api}, stop: {}",
            stop.err()
                .map_or_else(|| "answered ok".to_string(), |e| e.full())
        )))
    }

    pub fn set_stop_engine_on_quit(&self, on: bool) -> Result<()> {
        self.0.store.update(|c| c.stop_engine_on_quit = on)?;
        self.emit(Event::Config);
        Ok(())
    }

    /// Read the engine service and package versions again (a few commands).
    pub async fn refresh_engine_info(&self) -> EngineInfo {
        let p = self.0.platform.clone();
        let info = blocking(move || Ok(read_engine_info(&p)))
            .await
            .unwrap_or_default();
        self.0.rt.lock().unwrap().engine_info = Some((Instant::now(), info.clone()));
        self.emit(Event::Config);
        info
    }

    /// The engine info last read: at Host start, when Settings opens, and after each engine
    /// action (all through [`Self::refresh_engine_info`]). Read now only when nothing has
    /// been read yet. [`Self::ui_state`] runs for every status event (each second while
    /// streaming, for the tray), so it must not run `systemctl` and `pacman` itself.
    async fn cached_engine_info(&self) -> EngineInfo {
        let cached = self.0.rt.lock().unwrap().engine_info.clone();
        match cached {
            Some((_, info)) => info,
            None => self.engine_info().await,
        }
    }

    /// The engine info, read again when older than `engine_info_ttl`.
    async fn engine_info(&self) -> EngineInfo {
        let cached = self.0.rt.lock().unwrap().engine_info.clone();
        match cached {
            Some((at, info)) if at.elapsed() < self.0.opts.engine_info_ttl => info,
            _ => {
                let p = self.0.platform.clone();
                let info = blocking(move || Ok(read_engine_info(&p)))
                    .await
                    .unwrap_or_default();
                self.0.rt.lock().unwrap().engine_info = Some((Instant::now(), info.clone()));
                info
            }
        }
    }

    // ------------------------------------------------------------ updates

    /// The Pyrovision packages in a folder, or the package set of one package file.
    pub async fn scan_updates(&self, path: &str) -> Result<UpdateScan> {
        let path = path.trim().to_string();
        if path.is_empty() {
            return Err(Error::bad_request("Choose a folder or a package file"));
        }
        let expanded = expand_home(&path);
        let installed = updates::installed_version(&self.engine_info().await.packages);
        let dir = self.0.opts.installer_dir.clone();
        let p2 = expanded.clone();
        let (sets, last, ready) = blocking(move || {
            let sets = updates::scan(&p2, installed.as_deref())?;
            Ok((
                sets,
                updates::read_status(&dir.join("status.json")),
                dir.join("inbox").is_dir() && !updates::installer_is_old(&dir),
            ))
        })
        .await?;
        self.0.store.update(|c| c.update_folder = path.clone())?;
        Ok(UpdateScan {
            path,
            sets,
            last,
            installer_ready: ready,
        })
    }

    /// Install a package through the auto-installer: copies the file into its
    /// inbox and returns; the outcome shows in `UiState::update` (events: Config).
    pub async fn start_update(&self, paths: Vec<String>) -> Result<()> {
        self.refuse_while_removing()?;
        let mut files: Vec<PackageFile> = vec![];
        for path in paths {
            // Absolute: the path is shown in commands the user runs from anywhere (sudo pacman -U)
            let pb = expand_home(&path);
            let pb = std::fs::canonicalize(&pb)
                .or_else(|_| std::path::absolute(&pb))
                .unwrap_or(pb);
            let name = pb
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let (package, version) = updates::parse_package_name(&name)
                .ok_or_else(|| Error::bad_request(format!("{name} is not a Pyrovision package")))?;
            if files.iter().any(|f| f.package == package) {
                return Err(Error::bad_request(format!("{package} is there twice")));
            }
            files.push(PackageFile {
                path: pb.display().to_string(),
                package,
                version,
            });
        }
        let Some(version) = files.first().map(|f| f.version.clone()) else {
            return Err(Error::bad_request("Choose a Pyrovision package"));
        };
        if updates::installer_is_old(&self.0.opts.installer_dir) {
            return Err(Error::conflict(format!(
                "The auto-installer is from before the one package. Run sudo {}, then install again.",
                updates::SETUP
            )));
        }
        // Downloaded from the release page: each file the signed manifest lists must have
        // its sha256, checked while it is copied (a file it doesn't list goes as before)
        let (expected, unlisted) = self.update_file_hashes(&files);
        // With the list loaded, a package it doesn't name is refused: only a developer's
        // Host (ALLOW_UNLISTED_ENV) installs its own builds that way
        if let Some(names) = unlisted.as_deref() {
            if !self.0.opts.allow_unlisted_packages {
                crate::hlog!(
                    "pyrovision: update: refused {names}: not in the signed release list \
                     (a developer's Host sets {ALLOW_UNLISTED_ENV}=1 for its own builds)"
                );
                return Err(Error::bad_request(format!(
                    "{names} isn't in the signed release list. Download the packages from \
                     the release page."
                )));
            }
        }
        let note = unlisted
            .map(|names| format!(". Not in the signed release list (a local build?): {names}"))
            .unwrap_or_default();
        {
            let mut rt = self.0.rt.lock().unwrap();
            if matches!(rt.update.state.as_str(), "copying" | "waiting") {
                return Err(Error::conflict("An update is already running"));
            }
            let mut message = "Copying the packages to the installer".to_string();
            if !expected.is_empty() {
                message.push_str(" and checking them against the signed release list");
            }
            message.push_str(&note);
            rt.update = UpdateView {
                state: "copying".into(),
                version: Some(version.clone()),
                message: Some(message),
                ..Default::default()
            };
        }
        self.emit(Event::Config);
        let host = self.clone();
        tokio::spawn(async move { host.run_update(files, expected, note).await });
        Ok(())
    }

    fn set_update(&self, f: impl FnOnce(&mut UpdateView)) {
        f(&mut self.0.rt.lock().unwrap().update);
        self.emit(Event::Config);
    }

    /// `note`: said with every step's message (files the signed release list doesn't name).
    async fn run_update(
        &self,
        files: Vec<PackageFile>,
        expected: HashMap<String, String>,
        note: String,
    ) {
        let dir = self.0.opts.installer_dir.clone();
        let inbox = dir.join("inbox");
        let status_path = dir.join("status.json");
        let names: Vec<String> = files.iter().map(PackageFile::file_name).collect();
        let before = std::fs::read_to_string(&status_path).unwrap_or_default();

        let (inbox2, files2) = (inbox.clone(), files.clone());
        let checked =
            match blocking(move || updates::drop_into_inbox(&inbox2, &files2, &expected)).await {
                Ok(n) => n,
                Err(e) => {
                    e.log_detail("update");
                    self.set_update(|u| {
                        u.state = "failed".into();
                        u.message = Some(format!("{}{note}", e.message));
                    });
                    return;
                }
            };
        self.set_update(|u| {
            u.state = "waiting".into();
            let mut m =
                "Waiting for the auto-installer (it checks and installs as root)".to_string();
            if checked > 0 {
                m.push_str(&format!(
                    "; {checked} of the files matched the signed release list"
                ));
            }
            m.push_str(&note);
            u.message = Some(m);
        });

        let deadline = Instant::now() + self.0.opts.update_timeout;
        let status = loop {
            tokio::time::sleep(self.0.opts.update_poll).await;
            let text = std::fs::read_to_string(&status_path).unwrap_or_default();
            if text != before {
                if let Some(s) = updates::parse_status(&text) {
                    if names.iter().any(|n| s.for_file(n).is_some()) {
                        break Some(s);
                    }
                }
            }
            if Instant::now() >= deadline {
                break None;
            }
        };
        // What the installer didn't take (an older installer leaves a name it doesn't know)
        for n in &names {
            let _ = std::fs::remove_file(inbox.join(n));
        }
        let Some(status) = status else {
            self.set_update(|u| {
                u.state = "failed".into();
                u.message = Some(format!(
                    "The auto-installer didn't answer in {} minutes. Check it's running: systemctl \
                     status pyrovision-engine-install.path.",
                    self.0.opts.update_timeout.as_secs() / 60
                ));
            });
            return;
        };

        let results: Vec<InstallResult> = names
            .iter()
            .map(|n| {
                status
                    .for_file(n)
                    .cloned()
                    .unwrap_or_else(|| InstallResult {
                        file: n.clone(),
                        package: updates::parse_package_name(n)
                            .map(|(p, _)| p)
                            .unwrap_or_default(),
                        result: "rejected".into(),
                        reason: Some(
                            "No result: the installed auto-installer doesn't know this package. \
                         Re-run /usr/share/pyrovision/installer/setup-installer.sh with sudo."
                                .into(),
                        ),
                        ..Default::default()
                    })
            })
            .collect();
        let (mut message, state, installed) = update_summary(&results, &files);
        if installed {
            match self.restart_engine().await {
                Ok(()) => message.push_str(". The engine restarted with the new version"),
                Err(e) => {
                    // The reason goes to the log, not into the line
                    crate::hlog!(
                        "pyrovision: the engine didn't restart after the update: {}",
                        e.full()
                    );
                    message.push_str(". The engine didn't restart. Restart it in Settings");
                }
            }
        }
        if installed {
            message.push_str(". Restart Pyrovision to run its new version");
        }
        self.set_update(|u| {
            u.state = state.into();
            u.message = Some(message);
            u.results = results;
            u.host_restart_needed = installed;
        });
        self.refresh_engine_info().await;
    }

    // ------------------------------------------------------------ settings

    pub fn settings(&self) -> SettingsView {
        let c = self.0.store.get();
        SettingsView {
            link_port: c.link_port,
            host_name: c.host_name,
            host_id: c.host_id,
            platform: self.0.platform.name.to_string(),
            config_path: self
                .0
                .store
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        }
    }

    pub fn save_settings(&self, input: SettingsInput) -> Result<()> {
        if input.link_port < 1024 {
            return Err(Error::bad_request("Link port must be 1024-65535"));
        }
        self.0.store.update(|c| {
            c.link_port = input.link_port;
            if !input.host_name.trim().is_empty() {
                c.host_name = input.host_name.trim().to_string();
            }
        })?;
        self.emit(Event::Config);
        Ok(())
    }

    // ------------------------------------------------------------ health

    pub async fn health(&self) -> Vec<HealthCheck> {
        let engine = self.engine();
        let p = self.0.platform.clone();
        let link_port = self.0.store.read(|c| c.link_port);
        let desktop = health_desktop(&p);
        // HACK-1: an engine under something else's control gets no fix here (its start, a
        // capture setting): the Host never starts it or writes its config
        let managed_outside = p.engine.managed_outside();

        let asked = Instant::now();
        let config = engine.config().await;
        let mut checks = vec![];
        let svc = {
            let p = p.clone();
            blocking(move || Ok(p.engine.status())).await.ok()
        };
        // Silent because it is still starting (the Host started it a moment ago, or its
        // service did): not a failure yet
        let starting = match &config {
            Err(e) if crate::engine::is_not_reachable(e) => {
                let p = p.clone();
                let run = blocking(move || Ok(p.engine.run_state()))
                    .await
                    .ok()
                    .flatten();
                let looping = self.restart_loop(run.as_ref());
                engine_starting(run.as_ref(), self.host_restart(false, asked), looping)
            }
            _ => false,
        };
        checks.push(match (&config, &svc) {
            (Err(_), _) if starting => HealthCheck::new(
                "engine",
                "Engine running",
                CheckState::Unknown,
                "Pyrovision Engine is starting. Check again in a moment.",
            )
            .with_pending(),
            (Ok(cfg), _) => {
                let c = HealthCheck::new(
                    "engine",
                    "Engine running",
                    CheckState::Ok,
                    format!(
                        "Version {}",
                        cfg.get("version").and_then(|v| v.as_str()).unwrap_or("?")
                    ),
                );
                if self.restart_settling(asked) {
                    c.with_pending()
                } else {
                    c
                }
            }
            // The fix button says what to do, so the sentence only says what happened
            (Err(e), Some(s)) if s.installed && !s.active && !managed_outside => HealthCheck::new(
                "engine",
                "Engine running",
                CheckState::Fail,
                if crate::engine::is_not_reachable(e) {
                    "Pyrovision Engine is stopped."
                } else {
                    e.message.as_str()
                },
            )
            .with_blocks_all()
            .with_reason(e.detail.clone())
            .with_fix(&format!("Start {}", s.name), None),
            (Err(e), _) => HealthCheck::new(
                "engine",
                "Engine running",
                CheckState::Fail,
                e.message.clone(),
            )
            .with_blocks_all()
            .with_reason(e.detail.clone()),
        });

        let log = match engine.logs().await {
            Ok(l) => Some(l),
            Err(_) => {
                let p = p.clone();
                blocking(move || Ok(p.engine.read_log()))
                    .await
                    .ok()
                    .flatten()
            }
        };
        // Two checks are about the Linux engine only: its CUDA build (NVENC on Windows needs
        // no CUDA) and RTKit for its threads' priority (the Windows service raises it
        // itself). The fake platform keeps them, for the tests on every OS.
        let windows = p.name == "windows";
        if !windows {
            // The encoder the engine chose (empty before its first probe or from an older
            // engine)
            let encoder = engine.session().await.ok().map(|s| s.encoder);
            checks.push(health::engine_build_check(
                log.as_deref(),
                encoder.as_deref(),
            ));
        }
        checks.push(health::encoders_check(log.as_deref()));
        if !windows {
            // The chip the engine encodes on, against the one the desktop draws on (the
            // Windows engine logs no render device; its display check names the adapter)
            let (gpus, desktop) = if desktop.is_some() {
                blocking(|| Ok(crate::gpu::system()))
                    .await
                    .unwrap_or_default()
            } else {
                (Vec::new(), None)
            };
            checks.push(health::gpu_check(log.as_deref(), &gpus, desktop));
        }
        if !windows {
            checks.push(health::priority_check(log.as_deref()));
        }
        checks.push(health::outputs_check(log.as_deref()));

        checks.push(match &config {
            Ok(cfg) => {
                let mut c = health::capture_check(
                    cfg.get("capture").and_then(|v| v.as_str()),
                    desktop,
                    log.as_deref(),
                );
                if managed_outside {
                    c.fix = None;
                }
                c
            }
            Err(_) => HealthCheck::new(
                "capture",
                "Capture backend",
                CheckState::Unknown,
                "Needs the engine running",
            ),
        });

        // The engine's own word on its port, so a rule is never made for one it doesn't use
        let engine_port = self.engine().identity().await.ok().map(|i| i.http_port);
        let fw = {
            let p = p.clone();
            blocking(move || {
                let inputs = p.firewall.inputs();
                Ok((
                    inputs,
                    p.firewall.check(&required_ports(link_port), engine_port),
                ))
            })
            .await
        };
        self.0.rt.lock().unwrap().firewall = fw.as_ref().ok().map(|(inputs, fw)| ShownFirewall {
            link_port,
            engine_port,
            inputs: inputs.clone(),
            at: Instant::now(),
            report: fw.clone(),
        });
        if let Ok((_, fw)) = fw {
            let mut c = HealthCheck::new(
                "firewall",
                "Firewall",
                if fw.ok && fw.warning {
                    CheckState::Warn
                } else if fw.ok {
                    CheckState::Ok
                } else {
                    CheckState::Fail
                },
                // A warning's rules are unknown, not missing (Linux: firewalld's rules hidden
                // without a password); it keeps its fix
                firewall_detail(&fw.detail, if fw.ok { &[] } else { &fw.missing }, link_port),
            );
            // No command: nothing the fix may change (Windows: only the user's own blocking
            // rules, which the detail names)
            if (!fw.ok || fw.warning) && fw.fix_command.is_some() {
                c = c.with_fix("Open the ports to the LAN", fw.fix_command.clone());
            }
            if firewall_stops_all(&fw, link_port) {
                c = c.with_blocks_all();
            }
            checks.push(c);
        }

        let (auto, engine_auto) = {
            let p = p.clone();
            blocking(move || {
                let s = p.engine.status();
                // Health reads Start at login anew; the status path only reads it back
                p.autostart.refresh();
                Ok((
                    p.autostart.enabled().unwrap_or(false),
                    !s.installed || p.engine.enabled().unwrap_or(false),
                ))
            })
            .await
            .unwrap_or((false, false))
        };
        checks.push(match (auto, engine_auto) {
            (true, true) => HealthCheck::new("autostart", "Start at login", CheckState::Ok, "On"),
            (false, _) => HealthCheck::new(
                "autostart",
                "Start at login",
                CheckState::Warn,
                "Off. Devices can't connect until you open Pyrovision Host.",
            )
            .with_fix("Start Pyrovision at login", None),
            (true, false) => HealthCheck::new(
                "autostart",
                "Start at login",
                CheckState::Warn,
                "Pyrovision Host starts at login, the engine a little later (its service is off).",
            )
            .with_fix("Start Pyrovision at login", None),
        });

        // GNOME and KDE: the settings a PC needs to stream with nobody at it (plan §4.4) are
        // the engine's platform checks (`platform::linux::session_ready`), one per setting
        // GNOME: whether devices may see the screen, and which monitor to tick (P1.11)
        if desktop == Some(health::LinuxDesktop::Gnome) {
            let share = self.screen_share_inputs().await;
            let capture = config
                .as_ref()
                .ok()
                .and_then(|c| c.get("capture"))
                .and_then(|v| v.as_str());
            if let Some(c) = health::screen_share_check(desktop, capture, log.as_deref(), &share) {
                checks.push(c);
            }
        }

        let makes_screen = p.outputs.engine_makes_virtual();
        let extra = blocking(move || Ok(p.engine.platform_checks()))
            .await
            .unwrap_or_default();
        checks.extend(extra);
        if let Some(e) = self.0.rt.lock().unwrap().vd_restore_error.clone() {
            checks.push(
                HealthCheck::new(
                    "screen_restore",
                    "Device display",
                    CheckState::Fail,
                    "Your desktop didn't come back after the stream. Pyrovision Host keeps \
                     trying, and a workspace may stay on the device's hidden display until then.",
                )
                .with_reason(Some(e)),
            );
        }
        if let Some(e) = self.0.rt.lock().unwrap().vd_show_error.clone() {
            checks.push(
                HealthCheck::new(
                    "screen_show",
                    "Workspace on the device's display",
                    CheckState::Warn,
                    "Your workspace may not show on the device's display. End the stream and \
                     start it again.",
                )
                .with_reason(Some(e)),
            );
        }
        checks.extend(self.shortcut_check());
        if makes_screen {
            let p = self.0.platform.clone();
            let installed = blocking(move || Ok(p.engine.screen_driver_installed()))
                .await
                .unwrap_or_default();
            checks.push(health::virtual_display_check(
                engine.metadata().await.ok().as_ref(),
                installed,
            ));
        }
        checks.push(self.update_check_health());
        self.refresh_drivers().await;

        self.0.rt.lock().unwrap().health = checks.clone();
        self.emit(Event::Config);
        checks
    }

    pub fn cached_health(&self) -> Vec<HealthCheck> {
        self.0.rt.lock().unwrap().health.clone()
    }

    /// What GNOME's screen-sharing check reads (P1.11): the saved permission, and the
    /// monitor to tick in GNOME's window: the one chosen in Settings › Streaming, else the
    /// only one connected.
    async fn screen_share_inputs(&self) -> health::ScreenShare {
        let p = self.0.platform.clone();
        let token_saved = blocking(move || Ok(portal_token_saved(&p)))
            .await
            .unwrap_or(false);
        let Ok(snap) = self.snapshot().await else {
            return health::ScreenShare {
                token_saved,
                ..Default::default()
            };
        };
        let phys = Self::physical(&snap.monitors);
        let ss = self.0.store.read(|c| c.stream_screen.clone());
        let picked = match (ss.policy, ss.monitor.as_deref()) {
            (crate::store::ScreenPolicy::Monitor, Some(id)) => Self::find_display(&snap, id),
            _ => None,
        };
        let chosen = picked
            .clone()
            .or_else(|| (phys.len() == 1).then(|| phys[0].clone()));
        let monitor = match &chosen {
            // No name from Mutter: the general wording (GNOME's window never shows the
            // connector)
            Some(m) => {
                let connector = m.connector.clone();
                let names = blocking(move || Ok(gnome_monitor_names(&phys)))
                    .await
                    .unwrap_or_default();
                health::monitor_to_tick(&connector, &names)
            }
            None => None,
        };
        health::ScreenShare {
            token_saved,
            monitor,
            several: Self::physical(&snap.monitors).len() > 1,
            chosen: picked.map(|m| m.connector),
        }
    }

    /// Whether `check_id`'s fix makes GNOME open its screen-sharing window (P1.11's Allow
    /// screen sharing and Ask again): the window may want the Host's out of the way (B8).
    pub fn fix_opens_gnome_share(&self, check_id: &str) -> bool {
        check_id == "screen_share"
            && health_desktop(&self.0.platform) == Some(health::LinuxDesktop::Gnome)
    }

    /// Run a check's one-click fix. Only ever called from a user click. A fix already
    /// running is refused (a second click).
    pub async fn run_fix(&self, check_id: &str) -> Result<()> {
        self.refuse_while_removing()?;
        let _running = FixRunning::start(&self.0.rt, check_id)?;
        let began = Instant::now();
        // HACK-1: Health offers no fix for such an engine, and every fix below starts,
        // restarts or writes something (the engine, its config, the firewall, the login
        // entry): all refused here too
        self.refuse_managed_outside()?;
        match check_id {
            "engine" => self.start_engine_quietly().await?,
            "capture" => {
                // wlr on Hyprland and Sway; elsewhere no line, so the engine picks (0230)
                let value = health::capture_fix_value(health_desktop(&self.0.platform));
                self.engine()
                    .update_config(&[("capture".into(), value.into())])
                    .await?;
                self.restart_engine().await?;
            }
            "firewall" => {
                self.refuse_approval_on_stream().await?;
                // The report Health showed (its command is the one on screen), while it is
                // for this link port and the same programs and at most `firewall_report_ttl`
                // old; else checked again first. Health checks after the fix.
                let port = self.0.store.read(|c| c.link_port);
                let ttl = self.0.opts.firewall_report_ttl;
                let shown = self.0.rt.lock().unwrap().firewall.clone();
                let engine_port = self.engine().identity().await.ok().map(|i| i.http_port);
                self.guarded(move |p| {
                    let inputs = p.firewall.inputs();
                    let report = match shown {
                        Some(s)
                            if s.link_port == port
                                && s.engine_port == engine_port
                                && s.inputs == inputs
                                && s.at.elapsed() <= ttl =>
                        {
                            s.report
                        }
                        _ => p.firewall.check(&required_ports(port), engine_port),
                    };
                    p.firewall.fix(&report)
                })
                .await?
            }
            "autostart" => {
                self.set_autostart(true).await?;
            }
            // GNOME: with no saved permission a start asks for it (patch 0231), while the
            // user is here. The old one goes first, so GNOME asks even when it still knows
            // it (another monitor chosen); a refusal can be asked again the same way
            "screen_share" => {
                let p = self.0.platform.clone();
                blocking(move || forget_portal_token(&p)).await?;
                self.restart_engine().await?
            }
            other => {
                let id = other.to_string();
                // The platform's fix for a replaced binary restarts the engine
                if other == "engine_binary" {
                    self.engine_command(move |p| p.engine.fix(&id)).await?
                } else {
                    self.guarded(move |p| p.engine.fix(&id)).await?
                }
            }
        }
        // A fix can start, restart or re-pin the engine (the window shows the cached info)
        self.refresh_engine_info().await;
        self.health().await;
        // A start or restart this fix made counts from now, not from before Health ran:
        // Health's checks can outlast the grace (Windows: each engine call to a closed
        // loopback port waits out its connect timeout)
        self.restamp_engine_restart(began);
        Ok(())
    }

    /// "Start at login", one switch: the Host's login entry and the engine's service.
    pub async fn set_autostart(&self, on: bool) -> Result<()> {
        let r = self.guarded(move |p| p.set_start_at_login(on)).await;
        self.refresh_engine_info().await;
        r
    }

    // ------------------------------------------------------------ desktop UI

    pub async fn ui_state(&self) -> Result<UiState> {
        let snap = self.snapshot().await?;
        self.ui_state_from(&snap).await
    }

    /// [`Host::ui_state`] for the tray: from the last snapshot while it is younger than the
    /// idle sources period (the sources tick reads one at least that often and says when
    /// anything in it changed), so a status event doesn't query the compositor again
    /// (optimization audit H01-host-rs-01).
    pub async fn tray_state(&self) -> Result<UiState> {
        let max_age = self.0.opts.idle_sources_interval + self.0.opts.sources_interval;
        let snap = self.recent_snapshot(max_age).await?;
        self.ui_state_from(&snap).await
    }

    /// What of a status event the tray shows (see `tray::signature`), with the state a
    /// status tick can change without an event of its own: the tray refreshes only when
    /// this changes (or on a sources, source, pairing or settings event). The latency, which
    /// changes every second of a stream, is left out: the tray's 30 s refresh is enough for it.
    pub fn tray_status_key(&self, status: &Status) -> String {
        use std::fmt::Write;
        let screens_off_for = self.0.rt.lock().unwrap().screens_off_for.clone();
        let mut k = format!(
            "{}|{}|{:?}|{:?}|{:?}|{:?}|",
            status.streaming,
            status.engine.running,
            status.source,
            status.session.as_ref().map(|s| &s.client_name),
            self.shortcut_state(),
            screens_off_for,
        );
        for s in &status.sessions {
            let _ = write!(
                k,
                "{}|{};",
                s.client_name,
                s.client_uuid.as_deref().unwrap_or("")
            );
        }
        k
    }

    async fn ui_state_from(&self, snap: &Snapshot) -> Result<UiState> {
        let sources = self.ui_sources_from(snap);
        // busctl can take up to 2 s: off the async runtime's thread
        let p = self.0.platform.clone();
        let tray_shown = blocking(move || Ok(tray_shown(&p))).await.unwrap_or(true);
        let status = match self.current_status() {
            Some(s) => s,
            None => self.status().await,
        };
        let current_label = self
            .0
            .rt
            .lock()
            .unwrap()
            .selected
            .as_ref()
            .and_then(|s| match s.kind {
                SourceKind::Display => sources
                    .displays
                    .iter()
                    .find(|d| d.view.id == s.id)
                    .map(|d| format!("Monitor · {}", d.view.name)),
                SourceKind::Program => sources
                    .programs
                    .iter()
                    .find(|p| p.view.id == s.id)
                    .map(|p| format!("Program · {}", p.view.title)),
                SourceKind::Screen => Some("The device's display".to_string()),
            })
            .or_else(|| (sources.screen.view.active).then(|| "The device's display".to_string()));
        let (profiles, active_profile) = self.profiles();
        let p = self.0.platform.clone();
        let engine = self.cached_engine_info().await;
        let autostart = blocking(move || p.autostart.enabled())
            .await
            .unwrap_or(false)
            && (!engine.installed || engine.enabled);
        let (stop_engine_on_quit, update_folder) = self
            .0
            .store
            .read(|c| (c.stop_engine_on_quit, c.update_folder.clone()));
        let update = self.0.rt.lock().unwrap().update.clone();
        Ok(UiState {
            status,
            sources,
            current_label,
            pending: self.pending_pairings(),
            devices: self.devices(),
            profiles,
            active_profile,
            settings: self.settings(),
            health: self.cached_health(),
            autostart,
            engine,
            stop_engine_on_quit,
            update,
            update_folder,
            update_check: self.update_check_view().await,
            drivers: self.drivers_view().await,
            stream_screen: self.0.store.read(|c| c.stream_screen.clone()),
            engine_makes_screen: self.0.platform.outputs.engine_makes_virtual(),
            makes_screen: self.0.platform.outputs.makes_screen(),
            manages_windows: self.0.platform.windows.manages_windows(),
            tray_shown,
            screen_shortcut: self.shortcut_state(),
            screens_off_for: self.0.rt.lock().unwrap().screens_off_for.clone(),
        })
    }
}

/// A start or restart of the engine the Host asked for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRestart {
    None,
    /// Its command still runs (a `systemctl restart` waits for the stop and the start).
    InFlight,
    /// Its command returned, and the API hasn't answered since.
    Returned,
}

/// How long after the unit last became active a running engine whose API doesn't answer
/// counts as still coming up after an automatic restart (it answers within a second on
/// the dev PC); after that it is unreachable.
pub const RECENT_START_S: u64 = 30;
/// How often [`Host::wait_for_engine_start`] asks.
const ENGINE_START_POLL: Duration = Duration::from_millis(250);

/// What an update's per-file results add up to: the line to show, the state ("installed" only
/// when every file was) and whether anything was installed (the engine restarts, the Host asks
/// for its own restart). A file that brings a new auto-installer is named by the path the user
/// chose: its inbox copy is gone.
pub fn update_summary(
    results: &[InstallResult],
    files: &[PackageFile],
) -> (String, &'static str, bool) {
    let installed_count = results.iter().filter(|r| r.result == "installed").count();
    let all_installed = !results.is_empty() && installed_count == results.len();
    let installed = installed_count > 0;
    let mut message = if all_installed {
        "Installed".to_string()
    } else {
        let not: Vec<String> = results
            .iter()
            .filter(|r| r.result != "installed")
            .map(|r| format!("{} ({})", r.file, r.result))
            .collect();
        if installed {
            format!(
                "Installed {installed_count} of {}; not installed: {}",
                results.len(),
                not.join(", ")
            )
        } else {
            format!("Not installed: {}", not.join(", "))
        }
    };
    // The package carries another checker, which the running one never installs itself
    let new_installer: Vec<String> = results
        .iter()
        .filter(|r| {
            r.reason
                .as_deref()
                .is_some_and(|m| m.contains("brings a new auto-installer"))
        })
        .filter_map(|r| files.iter().find(|f| f.file_name() == r.file))
        .map(|f| crate::picker::quote_word(&f.path))
        .collect();
    if !new_installer.is_empty() {
        message.push_str(&format!(
            ". This version brings a new auto-installer, which only you can approve: run sudo \
             pacman -U {}, then sudo {}",
            new_installer.join(" "),
            updates::SETUP
        ));
    }
    let state = if all_installed {
        "installed"
    } else if results.iter().any(|r| r.result == "failed") {
        "failed"
    } else {
        "rejected"
    };
    (message, state, installed)
}

/// Whether an engine that doesn't answer is still starting: [`engine_state`] reads
/// `restarting` (a start or restart the Host asked for, or systemd's), or its service became
/// active less than [`RECENT_START_S`] ago with no automatic restart (started at login just
/// before the Host). A crash loop (`looping`) is a failure.
pub fn engine_starting(
    service: Option<&ServiceRunState>,
    host: HostRestart,
    looping: bool,
) -> bool {
    engine_state(false, service, host, looping) == EngineState::Restarting
        || service.is_some_and(|s| {
            s.phase == ServicePhase::Active
                && s.restarts == 0
                && s.active_for_s.is_some_and(|t| t < RECENT_START_S)
        })
}

/// `engine.state` (link v1.9) when the engine's API failed: `answered` when it answered
/// in a way the Host can't use (a key it refuses, an error): unreachable. Else it didn't
/// answer at all, and:
/// - while a start or restart the Host asked for runs: restarting;
/// - once that command returned: stopped if systemd says the unit is inactive or failed,
///   else restarting;
/// - otherwise the service manager's view (`service`, `None` when unknown): starting
///   (including the wait before an automatic restart) is restarting, and so is a unit
///   active again after an automatic restart within [`RECENT_START_S`], unless the API
///   hasn't answered for `engine_loop_limit` (`looping`: a crash loop, which systemd keeps
///   at it for ever); stopping or stopped is stopped; anything else unreachable.
pub fn engine_state(
    answered: bool,
    service: Option<&ServiceRunState>,
    host: HostRestart,
    looping: bool,
) -> EngineState {
    if answered {
        return EngineState::Unreachable;
    }
    match host {
        HostRestart::InFlight => return EngineState::Restarting,
        HostRestart::Returned => {
            return match service.map(|s| s.phase) {
                Some(ServicePhase::Stopped) => EngineState::Stopped,
                _ => EngineState::Restarting,
            }
        }
        HostRestart::None => {}
    }
    match service {
        None => EngineState::Unreachable,
        Some(s) => match s.phase {
            _ if looping && matches!(s.phase, ServicePhase::Starting | ServicePhase::Active) => {
                EngineState::Unreachable
            }
            ServicePhase::Starting => EngineState::Restarting,
            ServicePhase::Active
                if s.restarts > 0 && s.active_for_s.is_some_and(|t| t < RECENT_START_S) =>
            {
                EngineState::Restarting
            }
            ServicePhase::Active => EngineState::Unreachable,
            ServicePhase::Stopping | ServicePhase::Stopped => EngineState::Stopped,
        },
    }
}

/// The engine service and the installed packages (runs a few commands).
/// The Linux desktop Health judges capture and session settings by (`None` off Linux and on
/// the fake platform).
fn health_desktop(p: &Platform) -> Option<health::LinuxDesktop> {
    #[cfg(target_os = "linux")]
    if p.name != "fake" {
        use crate::platform::linux::desktop;
        return Some(desktop::health_desktop(desktop::current()));
    }
    let _ = p;
    None
}

/// The engine's saved GNOME permission (`portal_token` beside its control file, as the
/// engine's `platf::appdata()`). `false` when the Host can't tell where it is.
fn portal_token_saved(p: &Platform) -> bool {
    portal_token_file(p).is_some_and(|t| std::fs::metadata(t).is_ok_and(|m| m.len() > 0))
}

/// Whether the desktop shows the Host's tray icon (stock GNOME doesn't, P1.11).
fn tray_shown(p: &Platform) -> bool {
    #[cfg(target_os = "linux")]
    if p.name != "fake" {
        return crate::platform::linux::tray_shown();
    }
    let _ = p;
    true
}

/// The engine's `portal_token` file, when the Host knows where it is.
fn portal_token_file(p: &Platform) -> Option<PathBuf> {
    p.engine
        .control_file()
        .and_then(|f| f.parent().map(|d| d.join("portal_token")))
}

/// Remove the engine's saved GNOME permission, so its next start asks again. Nothing there
/// is fine.
fn forget_portal_token(p: &Platform) -> Result<()> {
    let Some(t) = portal_token_file(p) else {
        return Ok(());
    };
    match std::fs::remove_file(&t) {
        Ok(()) => {
            crate::hlog!("pyrovision: removed the engine's saved screen-sharing permission");
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => {
            crate::hlog!("pyrovision: couldn't remove {}: {e}", t.display());
            Err(Error::internal(
                "Pyrovision Host couldn't make GNOME ask again. Try again.",
            ))
        }
    }
}

/// GNOME's monitors as its screen-sharing window names them: connector, display name, top-left
/// corner. Empty off Linux or when Mutter doesn't answer.
fn gnome_monitor_names(monitors: &[Monitor]) -> Vec<(String, String, i32, i32)> {
    #[cfg(target_os = "linux")]
    {
        let names = crate::platform::linux::display_names().unwrap_or_default();
        monitors
            .iter()
            .filter_map(|m| {
                let (_, n) = names.iter().find(|(c, _)| *c == m.connector)?;
                Some((m.connector.clone(), n.clone(), m.x, m.y))
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = monitors;
        Vec::new()
    }
}

fn read_engine_info(p: &Platform) -> EngineInfo {
    let s = p.engine.status();
    let packages = p.engine.package_versions();
    EngineInfo {
        enabled: s.installed && p.engine.enabled().unwrap_or(false),
        service: s.name,
        installed: s.installed,
        active: s.active,
        system_package: if packages.is_empty() {
            p.engine.system_package()
        } else {
            None
        },
        packages,
        host_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// `~/x` to `$HOME/x`.
fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// What `POST /v1/session/quit` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ended {
    /// Only the asking device's stream; the app and the others keep running.
    Device,
    /// Every stream and the app.
    All,
}

/// Which window `POST /v1/session/focus` gives the keyboard (link v1.13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FocusTarget {
    /// The TV display, and the program the Host put there.
    Current,
    /// The next window on the TV display's workspace.
    Next,
}

/// `POST /v1/session/focus`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Focused {
    /// The title of the window on the TV display that has the focus, or empty.
    pub focused: String,
    /// The windows on the workspace the TV display shows.
    pub windows: u32,
}

/// The screen as a v1.9 client can take it: a display-kind source (id `screen`, no display
/// of its list), so its codec planning treats it as the whole desktop it is. Other sources
/// are unchanged.
pub fn legacy_source(s: SourceRef) -> SourceRef {
    match s.kind {
        SourceKind::Screen => SourceRef {
            kind: SourceKind::Display,
            id: SCREEN_SOURCE_ID.to_string(),
        },
        _ => s,
    }
}

/// The session "Match TV" follows: the one of `prefer` (an engine client uuid) when it
/// runs, else the largest running one, else the first.
pub fn match_tv_session<'a>(
    sessions: &'a [EngineSessionInfo],
    prefer: Option<&str>,
) -> Option<&'a EngineSessionInfo> {
    let running = || {
        sessions
            .iter()
            .filter(|s| s.state != "stopped" && s.state != "stopping")
    };
    if let Some(uuid) = prefer.filter(|u| !u.is_empty()) {
        if let Some(s) = running().find(|s| s.client_uuid == uuid) {
            return Some(s);
        }
    }
    running()
        .max_by_key(|s| u64::from(s.width) * u64::from(s.height))
        .or_else(|| sessions.first())
}

/// Plan item H-3: never add the Pyrovision screen while a physical monitor reports no mode
/// (0x0) or is asleep (DPMS off). Adding an output in either state once blacked out every
/// monitor on this Hyprland (docs: hyprland-blackout): a deep-sleeping DP monitor can drop
/// its link while its mode is still listed, which is the state the 0x0 check alone missed
/// (both desk monitors read `dpmsStatus: false` at 2560x1440 on 2026-10-28). The 7 s
/// watchdog removes the screen afterwards, but it is better not to create it at all.
pub fn screen_guard(monitors: &[Monitor]) -> Result<()> {
    let physical = monitors
        .iter()
        .filter(|m| !m.is_virtual && m.connector != SCREEN_NAME);
    for m in physical {
        if m.width == 0 || m.height == 0 {
            return Err(Error::conflict(format!(
                "{} shows no picture (0x0), so the device's display waits. Move the mouse on \
                 the PC to wake it, then try again.",
                m.connector
            )));
        }
        if m.dpms_off {
            return Err(Error::conflict(format!(
                "{} is asleep (DPMS off), so the device's display waits. Move the mouse on the \
                 PC to wake it, then try again.",
                m.connector
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_firewall_stops_every_device_only_at_a_stream_port() {
        let link = 47970;
        let search = PortRule::udp(MDNS_PORT, MDNS_PORT);
        assert!(!firewall_blocks_all(&[], link));
        assert!(!firewall_blocks_all(&[PortRule::tcp(link)], link));
        assert!(!firewall_blocks_all(&[search], link));
        assert!(!firewall_blocks_all(&[PortRule::tcp(link), search], link));
        for port in [PortRule::tcp(47984), PortRule::udp(47998, 48000)] {
            assert!(firewall_blocks_all(&[PortRule::tcp(link), port], link));
        }

        let fw = |ok, missing: &[PortRule], blocks_all| FirewallReport {
            ok,
            detail: String::new(),
            missing: missing.to_vec(),
            fix_command: None,
            warning: false,
            blocks_all,
        };
        assert!(firewall_stops_all(&fw(false, &[], true), link));
        assert!(!firewall_stops_all(&fw(false, &[], false), link));
        assert!(firewall_stops_all(
            &fw(false, &[PortRule::tcp(47984)], false),
            link
        ));
        // Rules nobody could read are listed with `ok`: not known to be closed
        assert!(!firewall_stops_all(
            &fw(true, &[PortRule::tcp(47984)], true),
            link
        ));
    }

    #[test]
    fn status_checks_back_off_while_the_engine_is_gone() {
        let s = Duration::from_secs;
        // The first misses keep the rate (a restart outside the Host answers within seconds)
        for n in 0..=ENGINE_DOWN_FAST_TICKS {
            assert_eq!(engine_down_period(s(1), n), s(1));
        }
        assert_eq!(engine_down_period(s(1), ENGINE_DOWN_FAST_TICKS + 1), s(2));
        assert_eq!(engine_down_period(s(1), ENGINE_DOWN_FAST_TICKS + 2), s(4));
        assert_eq!(engine_down_period(s(5), ENGINE_DOWN_FAST_TICKS + 2), s(20));
        // Never past the cap, also after days of it
        assert_eq!(engine_down_period(s(1), 1000), ENGINE_DOWN_POLL_MAX);
        assert_eq!(engine_down_period(s(5), u32::MAX), ENGINE_DOWN_POLL_MAX);
        // A normal period above the cap is kept, not shortened
        assert_eq!(engine_down_period(s(60), 10), s(60));
    }

    #[test]
    fn only_an_idle_host_backs_off() {
        // Nothing watching: the misses add up, an answer resets them
        let mut n = 0;
        for _ in 0..10 {
            n = next_down_ticks(n, true, false);
        }
        assert_eq!(n, 10);
        assert!(engine_down_period(Duration::from_secs(1), n) > Duration::from_secs(1));
        assert_eq!(next_down_ticks(n, false, false), 0);
        // Watched (window, TV link, stream): the usual rate at every miss, however many
        let mut n = 0;
        for _ in 0..10 {
            n = next_down_ticks(n, true, true);
            assert_eq!(
                engine_down_period(Duration::from_secs(1), n),
                Duration::from_secs(1)
            );
        }
        // A watcher arriving after a long miss streak ends the back-off at the next check
        assert_eq!(next_down_ticks(10, true, true), 0);
    }

    #[test]
    fn engine_name_resolution() {
        let lg = Monitor {
            connector: "DP-1".into(),
            make: "LG Electronics".into(),
            model: "LG ULTRAGEAR".into(),
            serial: "521MXQPR8846".into(),
            ..Default::default()
        };
        let d = |n: &str, desc: &str| EngineDisplay {
            name: n.into(),
            description: desc.into(),
        };
        assert_eq!(
            resolve_engine_name(&lg, &[d("DP-2", ""), d("DP-1", "")]).as_deref(),
            Some("DP-1")
        );
        // Names differ, description matches (e.g. after a reconnect renames outputs).
        assert_eq!(
            resolve_engine_name(
                &lg,
                &[
                    d("HDMI-A-1", "GIGA-BYTE G32QC 1"),
                    d("DP-3", "LG Electronics LG ULTRAGEAR 521MXQPR8846 (DP-3)")
                ]
            )
            .as_deref(),
            Some("DP-3")
        );
        assert_eq!(resolve_engine_name(&lg, &[d("DP-2", "other")]), None);
        assert_eq!(resolve_engine_name(&lg, &[]).as_deref(), Some("DP-1"));
        let win = Monitor {
            engine_name: Some("\\\\.\\DISPLAY2".into()),
            ..lg.clone()
        };
        assert_eq!(
            resolve_engine_name(&win, &[d("\\\\.\\DISPLAY2", "")]).as_deref(),
            Some("\\\\.\\DISPLAY2")
        );
    }

    #[test]
    fn engine_state_from_the_api_and_the_service() {
        let svc = |phase, restarts, active_for_s| ServiceRunState {
            phase,
            restarts,
            active_for_s,
            detail: String::new(),
        };
        use EngineState as E;
        use HostRestart as H;
        use ServicePhase as P;
        let st = |answered, service: Option<ServiceRunState>, host| {
            engine_state(answered, service.as_ref(), host, false)
        };
        // It answered but the Host can't use it (it refuses the key): never "restarting"
        assert_eq!(st(true, None, H::None), E::Unreachable);
        assert_eq!(st(true, None, H::InFlight), E::Unreachable);
        assert_eq!(
            st(true, Some(svc(P::Starting, 3, None)), H::None),
            E::Unreachable
        );
        // The Host's own restart: restarting while its command runs, whatever systemd says
        // (the stop phase too), and after it returned unless systemd says it stopped
        assert_eq!(st(false, None, H::InFlight), E::Restarting);
        assert_eq!(
            st(false, Some(svc(P::Stopping, 0, None)), H::InFlight),
            E::Restarting
        );
        assert_eq!(
            st(false, Some(svc(P::Stopped, 0, None)), H::InFlight),
            E::Restarting
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 0, Some(1))), H::Returned),
            E::Restarting
        );
        assert_eq!(st(false, None, H::Returned), E::Restarting);
        assert_eq!(
            st(false, Some(svc(P::Stopped, 0, None)), H::Returned),
            E::Stopped
        );
        // Otherwise the service manager tells why
        assert_eq!(st(false, None, H::None), E::Unreachable);
        assert_eq!(
            st(false, Some(svc(P::Starting, 0, None)), H::None),
            E::Restarting
        );
        assert_eq!(
            st(false, Some(svc(P::Starting, 4, None)), H::None),
            E::Restarting
        );
        // Active again after an automatic restart: restarting only shortly after it
        assert_eq!(
            st(false, Some(svc(P::Active, 1, Some(5))), H::None),
            E::Restarting
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 1, Some(29))), H::None),
            E::Restarting
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 1, Some(30))), H::None),
            E::Unreachable
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 1, Some(3600))), H::None),
            E::Unreachable
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 1, None)), H::None),
            E::Unreachable
        );
        assert_eq!(
            st(false, Some(svc(P::Active, 0, Some(1))), H::None),
            E::Unreachable
        );
        assert_eq!(
            st(false, Some(svc(P::Stopping, 0, None)), H::None),
            E::Stopped
        );
        assert_eq!(
            st(false, Some(svc(P::Stopped, 7, None)), H::None),
            E::Stopped
        );
        // A crash loop the API never answered in: unreachable, not restarting for ever
        let looping = |service: ServiceRunState| engine_state(false, Some(&service), H::None, true);
        assert_eq!(looping(svc(P::Starting, 9, None)), E::Unreachable);
        assert_eq!(looping(svc(P::Active, 9, Some(2))), E::Unreachable);
        assert_eq!(looping(svc(P::Stopped, 9, None)), E::Stopped);
        // The Host's own restart has its own bounds
        assert_eq!(engine_state(false, None, H::InFlight, true), E::Restarting);
    }
}
