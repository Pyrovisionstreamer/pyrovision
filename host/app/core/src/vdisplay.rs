//! The default virtual display: the rules for its
//! mode, refresh, scale and position, the state file that makes it crash-safe, and the
//! local socket the engine reaches the Host through.
//!
//! On Linux the engine (patch 0038, `display_prepare_cmd`) runs `pyrovision-host display
//! prepare` synchronously from its launch path, before capture starts; that CLI asks the
//! running Host over `$XDG_RUNTIME_DIR/pyrovision/host.sock` (mode 0600), so one process
//! makes every change to Hyprland (`switch_lock`). The Host does the work in `host.rs`
//! (`display_prepare`, `display_release`).
//!
//! ## Interface (§2.3)
//!
//! `pyrovision-host display prepare` reads, from its environment:
//! - `PYROVISION_DISPLAY_WIDTH`, `PYROVISION_DISPLAY_HEIGHT` (required, pixels);
//! - `PYROVISION_DISPLAY_REFRESH_MHZ` (required, millihertz; `PYROVISION_DISPLAY_REFRESH`
//!   in Hz is taken when it is missing);
//! - `PYROVISION_DISPLAY_HDR`, `PYROVISION_DISPLAY_VRR` (`1`/`true`; anything else is off);
//! - `PYROVISION_DISPLAY_SCALE_FACTOR` (percent, the launch's `scaleFactor`; optional);
//! - `PYROVISION_DISPLAY_CLIENT_UUID`, `PYROVISION_DISPLAY_CLIENT_NAME` (also taken as
//!   `PYROVISION_CLIENT_UUID`, `PYROVISION_CLIENT_NAME`).
//!
//! It prints the output to capture (`PYRO-1`, or a real monitor's name when the device is
//! set to "A PC monitor") on stdout and exits 0; on any refusal it prints the reason on
//! stderr and exits 1, and the engine streams the physical monitor as before. `display
//! release` (the client uuid from the same variables, optional; `PYROVISION_DISPLAY_END_KIND`
//! for the log) puts everything back and
//! exits 0; 1 only when the Host can't be reached. Usage errors exit 2.
//!
//! On the socket, one JSON line each way:
//! `{"op":"prepare","width":2496,"height":1664,"refresh_mhz":120000,"hdr":false,"vrr":true,
//! "scale_factor":null,"client_uuid":"…","client_name":"…"}` → `{"ok":true,"output":"PYRO-1"}`
//! or `{"ok":false,"error":"…"}`; `{"op":"release","client_uuid":"…","end_kind":"dropped"}`
//! → `{"ok":true}` (`end_kind`: `PYROVISION_DISPLAY_END_KIND`, patch 0123; logged only).
//!
//! `pyrovision-host screen desk|tv|toggle` moves
//! the pointer between the desk and the Pyrovision screen over the same socket:
//! `{"op":"screen","to":"toggle"}` → `{"ok":true}`; exit 0, 1 when refused (no screen) or no
//! Host answers, 2 for a usage error.
//!
//! `pyrovision-headless` (host/app/headless) answers five more on its own socket
//! ([`serve_headless`]; the desktop Host refuses them): `{"op":"pair_list"}`,
//! `{"op":"pair_approve","code":"1234"}` or `{"op":"pair_approve","request_id":"…"}`,
//! `{"op":"pair_deny", …}` the same way, `{"op":"link_identity_reset"}` and
//! `{"op":"status"}`. The list, approval and status answers carry `data`.
//! A code that more than one waiting device has is refused with their ids
//! ([`crate::pairing::find_by_code`]). Nothing secret is in an answer: no token, key or
//! certificate.

use crate::model::{Mode, Monitor, Placement};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The state file in the Host's state directory.
pub const STATE_FILE: &str = "vdisplay.json";

/// How far right of the rightmost monitor the screen sits (§2.8 guard 6): the TV's
/// relative mouse can't wander onto the desk monitors, nor the desk mouse onto it.
pub const ISOLATION_GAP: i32 = 10_000;

/// How long the CLI waits for the Host (the engine gives the whole command 6 s).
pub const CLI_TIMEOUT: Duration = Duration::from_millis(5500);

/// How long a prepare may wait for the Host's lock; with the guards' own 3 s + 1 s it stays
/// inside the engine's 6 s.
pub const LOCK_BUDGET: Duration = Duration::from_millis(1500);

/// Past this, the CLI has given up: a prepare that finishes later is rolled back.
pub const PREPARE_BUDGET: Duration = Duration::from_millis(5000);

/// How long a pairing or status op may take: an approval asks the engine twice (5 s each,
/// once more after a new key).
pub const PAIR_BUDGET: Duration = Duration::from_secs(30);

/// The answer to a `pair_approve` that outlasted its budget: the approval goes on (cut off
/// after the engine took the TV's certificate, the engine would keep a client the Host doesn't
/// know), so it may still finish.
pub const APPROVE_TOO_LONG: &str = "Approving took too long and may still finish. Check with \
`pyrovision-headless pair list` (waiting) and `status` (paired).";

/// How long `pyrovision-headless pair|status` waits for the answer.
pub const PAIR_CLI_TIMEOUT: Duration = Duration::from_secs(35);

/// The smallest screen side the Host makes for a requested size: a smaller request (a
/// device asking for a few pixels) gets the fixed size instead. Below the smallest stream the
/// Moonlight clients offer (360p).
pub const MIN_SIDE: u32 = 240;

/// The largest screen side the Host makes, whatever a client asks.
pub const MAX_SIDE: u32 = 8192;

/// Twice the stream's frame rate, capped at `cap` but never below the frame rate itself
/// (§2.6; exact rates, never 59.94): 60 → 120, 120 → 240 with the default cap of 240 (120
/// with a cap of 120).
pub fn refresh_for(fps: u32, cap: u32) -> u32 {
    let fps = fps.max(1);
    fps.saturating_mul(2).min(cap.max(fps))
}

/// Millihertz to whole frames per second: 59940 → 60, 119880 → 120.
pub fn fps_from_mhz(mhz: u64) -> u32 {
    (mhz.saturating_add(500) / 1000).min(u64::from(u32::MAX)) as u32
}

/// The desktop scale for a screen of this size (§2.7, like upstream's
/// `dd_virtual_display_scale = -1`): about 1 up to 1920 px on the long side, 1.5 up to 2560,
/// 2 above. A client's own `scaleFactor` (percent, 50 to 400) wins; 100 is what clients send
/// when the user chose nothing, so it doesn't count. Then [`whole_scale`], so the logical
/// size is whole and Hyprland takes the scale as it is.
pub fn scale_for(width: u32, height: u32, scale_factor: Option<u32>) -> f64 {
    let target = match scale_factor.filter(|f| (50..=400).contains(f) && *f != 100) {
        Some(f) => f64::from(f) / 100.0,
        None => match width.max(height) {
            0..=1920 => 1.0,
            1921..=2560 => 1.5,
            _ => 2.0,
        },
    };
    whole_scale(width, height, target)
}

/// The scale nearest `target`, in 1/120 steps (Wayland's fractional scale), that divides
/// both sides into whole logical pixels: 2496x1664 at 1.5 would be 1109.33 px high, so it
/// gets 1.6 (1560x1040); 2560x1440 gets 1.6 too (1600x900). Ties go to the smaller scale
/// (more room). Scale 1 always fits.
pub fn whole_scale(width: u32, height: u32, target: f64) -> f64 {
    let fits =
        |k: u64| k > 0 && (u64::from(width) * 120) % k == 0 && (u64::from(height) * 120) % k == 0;
    let want = (target * 120.0).round().max(1.0) as u64;
    if fits(want) {
        return want as f64 / 120.0;
    }
    for d in 1..=want.max(120) {
        if want > d && fits(want - d) {
            return (want - d) as f64 / 120.0;
        }
        if fits(want + d) {
            return (want + d) as f64 / 120.0;
        }
    }
    1.0
}

/// Far right of every physical monitor, at the top (§2.8 guard 6).
pub fn isolated_position(monitors: &[Monitor]) -> (i32, i32) {
    let right = monitors
        .iter()
        .filter(|m| !m.is_virtual)
        .map(|m| m.x.saturating_add(m.width as i32))
        .max()
        .unwrap_or(0);
    (right.saturating_add(ISOLATION_GAP), 0)
}

/// The workspace moved onto the screen and where it lives otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MovedWorkspace {
    /// The workspace id, as text.
    pub id: String,
    /// The monitor it came from: its connector then, and its display id (EDID key), which
    /// survives a connector rename.
    pub home: String,
    pub home_id: String,
    /// It is on the screen now (false after the user switched the stream to a monitor,
    /// which sends it home and keeps the screen until the stream ends).
    pub on_screen: bool,
    /// The workspace Hyprland put on home when it left (unknown: `None`): while home still
    /// shows it, empty, home has nothing of the user's to show.
    #[serde(default, deserialize_with = "stand_in_or_none")]
    pub stand_in: Option<StandIn>,
}

/// A `stand_in` that isn't a [`StandIn`] (a test build wrote its id as a string, `""` or
/// `"5"`) reads as unknown, so the rest of the state file still loads.
fn stand_in_or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<StandIn>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// The stand-in workspace home showed right after the move, told apart by id and name.
/// Hyprland may remove an empty one and later make another with the same id (and name):
/// that one is empty too, so taking it for the stand-in hides nothing of the user's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StandIn {
    pub id: String,
    pub name: String,
}

/// What the Host changed on the desktop for the screen, written before each change
/// (§2.9), so a restart or crash can put it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VdState {
    /// Outputs the Host created and removes at the end (`PYRO-1`).
    pub outputs: Vec<String>,
    /// The mode it runs at.
    pub mode: Option<Mode>,
    /// It shows the desktop (made by `display prepare` or a "screen" select), not only
    /// programs.
    pub desktop: bool,
    /// The engine client it was made for, when the engine said.
    pub client_uuid: Option<String>,
    pub client_name: String,
    pub workspace: Option<MovedWorkspace>,
    /// Windows put on it full screen, with where they were.
    pub windows: BTreeMap<String, Placement>,
}

pub fn state_path(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

/// The state file, if there is a readable one.
pub fn load(dir: &Path) -> Option<VdState> {
    let bytes = std::fs::read(state_path(dir)).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(s) => Some(s),
        Err(e) => {
            crate::hlog!("pyrovision: ignoring an unreadable {STATE_FILE}: {e}");
            None
        }
    }
}

/// Write the state file (atomically, readable by this user only).
pub fn save(dir: &Path, state: &VdState) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = state_path(dir);
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(state).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)
}

pub fn clear(dir: &Path) {
    let _ = std::fs::remove_file(state_path(dir));
}

// ---------------------------------------------------------------- engine <-> Host protocol

/// `display prepare`: the launch's mode and client (§2.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PrepareRequest {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u64,
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub vrr: bool,
    /// The launch's `scaleFactor`, percent.
    #[serde(default)]
    pub scale_factor: Option<u32>,
    #[serde(default)]
    pub client_uuid: String,
    #[serde(default)]
    pub client_name: String,
}

fn env_flag(v: Option<String>) -> bool {
    v.is_some_and(|v| {
        let v = v.trim().to_ascii_lowercase();
        v == "1" || v == "true" || v == "yes"
    })
}

impl PrepareRequest {
    /// From the engine's environment (`get` looks a variable up).
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let num = |k: &str| -> Result<Option<u64>, String> {
            match get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
            {
                None => Ok(None),
                Some(v) => v
                    .parse::<u64>()
                    .map(Some)
                    .map_err(|_| format!("{k} is not a whole number: {v}")),
            }
        };
        let size = |k: &str| -> Result<u32, String> {
            match num(k)? {
                Some(v) if (1..=16384).contains(&v) => Ok(v as u32),
                Some(v) => Err(format!("{k} is out of range: {v}")),
                None => Err(format!("{k} is not set")),
            }
        };
        let width = size("PYROVISION_DISPLAY_WIDTH")?;
        let height = size("PYROVISION_DISPLAY_HEIGHT")?;
        let refresh_mhz = match num("PYROVISION_DISPLAY_REFRESH_MHZ")? {
            Some(v) => v,
            None => {
                let hz = get("PYROVISION_DISPLAY_REFRESH")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or("PYROVISION_DISPLAY_REFRESH_MHZ is not set")?;
                (hz * 1000.0).round() as u64
            }
        };
        if !(1_000..=1_000_000).contains(&refresh_mhz) {
            return Err(format!("The refresh is out of range: {refresh_mhz} mHz"));
        }
        let scale_factor = num("PYROVISION_DISPLAY_SCALE_FACTOR")?
            .filter(|v| *v > 0)
            .map(|v| v.min(1000) as u32);
        let either = |a: &str, b: &str| get(a).or_else(|| get(b)).unwrap_or_default();
        Ok(PrepareRequest {
            width,
            height,
            refresh_mhz,
            hdr: env_flag(get("PYROVISION_DISPLAY_HDR")),
            vrr: env_flag(get("PYROVISION_DISPLAY_VRR")),
            scale_factor,
            client_uuid: either("PYROVISION_DISPLAY_CLIENT_UUID", "PYROVISION_CLIENT_UUID")
                .trim()
                .to_string(),
            client_name: either("PYROVISION_DISPLAY_CLIENT_NAME", "PYROVISION_CLIENT_NAME")
                .trim()
                .to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    Prepare(PrepareRequest),
    Release {
        #[serde(default)]
        client_uuid: String,
        /// `PYROVISION_DISPLAY_END_KIND` (patch 0123); empty when the engine doesn't set it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        end_kind: String,
    },
    /// The pointer to the desk or the screen (`pyrovision-host screen`).
    Screen {
        to: crate::platform::PointerSide,
    },
    /// The devices waiting for approval (`pyrovision-headless pair list`).
    #[serde(rename = "pair_list")]
    PairList,
    /// Approve one, by its code or its id.
    #[serde(rename = "pair_approve")]
    PairApprove(PairTarget),
    /// Deny one, by its code or its id.
    #[serde(rename = "pair_deny")]
    PairDeny(PairTarget),
    /// A new link key ([`crate::Host::reset_link_identity`]).
    #[serde(rename = "link_identity_reset")]
    LinkIdentityReset,
    /// What `pyrovision-headless status` shows.
    Status,
}

/// A waiting device, named by the code it shows or by its request id (one of the two).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PairTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl Request {
    /// Ops only `pyrovision-headless` answers. Public: its one caller, `handle`, is unix-only,
    /// and a private fn would be dead code on Windows.
    pub fn headless_only(&self) -> bool {
        matches!(
            self,
            Request::PairList
                | Request::PairApprove(_)
                | Request::PairDeny(_)
                | Request::LinkIdentityReset
                | Request::Status
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The answer to a pairing or status op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Response {
    pub fn output(name: String) -> Self {
        Response {
            ok: true,
            output: Some(name),
            ..Default::default()
        }
    }
    pub fn done() -> Self {
        Response {
            ok: true,
            ..Default::default()
        }
    }
    pub fn error(msg: impl Into<String>) -> Self {
        Response {
            ok: false,
            error: Some(msg.into()),
            ..Default::default()
        }
    }
    pub fn data(data: serde_json::Value) -> Self {
        Response {
            ok: true,
            data: Some(data),
            ..Default::default()
        }
    }
}

/// The socket path came from `PYROVISION_HOST_SOCKET` (its directory isn't ours to chmod).
pub fn socket_overridden() -> bool {
    std::env::var_os("PYROVISION_HOST_SOCKET").is_some_and(|p| !p.is_empty())
}

/// `$XDG_RUNTIME_DIR/pyrovision/host.sock` (`PYROVISION_HOST_SOCKET` overrides it); `None`
/// without an absolute runtime directory.
pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PYROVISION_HOST_SOCKET").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    dir.is_absolute()
        .then(|| dir.join("pyrovision").join("host.sock"))
}

/// Answer the engine's requests on `path` until the task is dropped. A socket left by a
/// Host that crashed is replaced; one that answers is another Host's, and is left alone.
#[cfg(unix)]
pub async fn serve(host: crate::Host, path: PathBuf) -> std::io::Result<()> {
    serve_ops(host, path, None).await
}

/// [`serve`] for `pyrovision-headless`: also the pairing and status ops (module docs).
/// `status` is merged into the status op's answer (the link's address, mDNS).
#[cfg(unix)]
pub async fn serve_headless(
    host: crate::Host,
    path: PathBuf,
    status: serde_json::Value,
    bound: std::sync::Arc<std::sync::OnceLock<SocketId>>,
) -> std::io::Result<()> {
    serve_ops(host, path, Some((std::sync::Arc::new(status), bound))).await
}

/// The socket file a serve made, as the filesystem names it (device, inode): what
/// [`serve_headless`] reports once it has bound, so its caller removes that file and no other
/// at a stop.
pub type SocketId = (u64, u64);

/// The file at `path` today, as a [`SocketId`]; `None` when there is none.
#[cfg(unix)]
pub fn socket_id(path: &std::path::Path) -> Option<SocketId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

#[cfg(unix)]
async fn serve_ops(
    host: crate::Host,
    path: PathBuf,
    headless: Option<(
        std::sync::Arc<serde_json::Value>,
        std::sync::Arc<std::sync::OnceLock<SocketId>>,
    )>,
) -> std::io::Result<()> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        } else if !socket_overridden() && dir.file_name().is_some_and(|n| n == "pyrovision") {
            // Our own directory under the runtime directory
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} exists and isn't a socket", path.display()),
            ));
        }
        match socket_probe(&path).await {
            Probe::InUse => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!("{} is in use", path.display()),
                ));
            }
            Probe::Stale => {
                let _ = std::fs::remove_file(&path);
            }
            Probe::Gone => {}
        }
    }
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let headless = headless.map(|(status, bound)| {
        if let Some(id) = socket_id(&path) {
            let _ = bound.set(id);
        }
        status
    });
    loop {
        let (stream, _) = listener.accept().await?;
        let host = host.clone();
        let headless = headless.clone();
        tokio::spawn(async move { handle(host, stream, headless).await });
    }
}

/// How long [`socket_probe`] waits for the program at a socket path to take a connection.
#[cfg(unix)]
const PROBE_BUDGET: Duration = Duration::from_millis(500);

/// What [`socket_probe`] found at a socket path.
#[cfg(unix)]
enum Probe {
    /// Nobody listens: the socket is left by a program that ended, and may be replaced.
    Stale,
    /// The path vanished meanwhile: nothing to replace.
    Gone,
    /// Another program's socket, or one we can't vouch for: leave it.
    InUse,
}

/// Whether a program listens on the socket at `path`. The connect never blocks. Only a refused
/// connect means nobody does ([`Probe::Stale`]). A connect taken, one that would block (the
/// listener's backlog full: Linux then refuses a non-blocking connect with EAGAIN at once), one
/// not done within [`PROBE_BUDGET`], and any other error (EACCES: another user's socket;
/// EPROTOTYPE: a datagram socket) are [`Probe::InUse`].
#[cfg(unix)]
async fn socket_probe(path: &Path) -> Probe {
    match tokio::time::timeout(PROBE_BUDGET, tokio::net::UnixStream::connect(path)).await {
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Probe::Stale,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Probe::Gone,
        Ok(_) | Err(_) => Probe::InUse,
    }
}

#[cfg(unix)]
async fn handle(
    host: crate::Host,
    stream: tokio::net::UnixStream,
    headless: Option<std::sync::Arc<serde_json::Value>>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let (r, mut w) = stream.into_split();
    let mut line = String::new();
    let mut reader = BufReader::new(r.take(16 * 1024));
    let read = reader.read_line(&mut line);
    let started = std::time::Instant::now();
    let req = match tokio::time::timeout(Duration::from_secs(2), read).await {
        Ok(Ok(_)) => serde_json::from_str::<Request>(line.trim())
            .map_err(|e| Response::error(format!("Bad request: {e}"))),
        _ => Err(Response::error("No request")),
    };
    let req = match req {
        Ok(r) => r,
        Err(resp) => {
            let _ = write_line(&mut w, &resp).await;
            return;
        }
    };
    let prepare = matches!(req, Request::Prepare(_));
    let approve = matches!(req, Request::PairApprove(_));
    let budget = if req.headless_only() {
        host.pair_op_budget()
    } else {
        PREPARE_BUDGET
    };
    // In its own task: a prepare is never cut off half-way, only rolled back as a whole
    let h2 = host.clone();
    let mut task = tokio::spawn(async move {
        match headless {
            Some(status) if req.headless_only() => answer_headless(&h2, req, &status).await,
            _ => answer(&h2, req).await,
        }
    });
    let resp = match tokio::time::timeout(budget, &mut task).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Response::error(format!("Pyrovision Host stopped: {e}")),
        Err(_) => {
            // The engine has given up by now: whatever it makes is undone once it's done
            if prepare {
                let h3 = host.clone();
                tokio::spawn(async move {
                    if matches!(task.await, Ok(Response { ok: true, .. })) {
                        h3.abandon_prepare().await;
                    }
                });
            }
            // An approval isn't cut off: it may still finish, and the answer says so
            let why = if approve {
                APPROVE_TOO_LONG
            } else {
                "Pyrovision Host took too long"
            };
            let _ = write_line(&mut w, &Response::error(why)).await;
            return;
        }
    };
    let written = write_line(&mut w, &resp).await;
    if prepare && resp.ok && (written.is_err() || started.elapsed() > CLI_TIMEOUT) {
        crate::hlog!("pyrovision: the engine didn't take the prepared screen; putting it back");
        host.abandon_prepare().await;
    }
}

#[cfg(unix)]
async fn write_line(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    resp: &Response,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut out = serde_json::to_vec(resp).unwrap_or_default();
    out.push(b'\n');
    w.write_all(&out).await?;
    w.flush().await
}

/// How the stream's last session ended, as the log shows it: one of patch 0123's names,
/// else `unknown` (the variable comes from the engine's environment; nothing else is logged).
pub fn end_kind_for_log(kind: &str) -> &'static str {
    match kind {
        "deliberate" => "deliberate",
        "client_left" => "client_left",
        "dropped" => "dropped",
        _ => "unknown",
    }
}

/// Run one request on the Host.
pub async fn answer(host: &crate::Host, req: Request) -> Response {
    match req {
        Request::Prepare(p) => match host.display_prepare(p).await {
            Ok(name) => Response::output(name),
            Err(e) => Response::error(e.full()),
        },
        Request::Release {
            client_uuid,
            end_kind,
        } => match host.display_release_ended(&client_uuid, &end_kind).await {
            Ok(()) => Response::done(),
            Err(e) => Response::error(e.full()),
        },
        Request::Screen { to } => match host.pointer(to).await {
            Ok(()) => Response::done(),
            Err(e) => Response::error(e.full()),
        },
        // Only `pyrovision-headless` approves on its socket: the desktop Host's window does
        Request::PairList
        | Request::PairApprove(_)
        | Request::PairDeny(_)
        | Request::LinkIdentityReset
        | Request::Status => Response::error("Pyrovision Host answers this in its window."),
    }
}

/// The request id `target` names among the waiting devices.
fn pick(host: &crate::Host, target: &PairTarget) -> Result<String, String> {
    match (&target.code, &target.request_id) {
        (None, Some(id)) => {
            let id = id.trim();
            if host.pending_pairings().iter().any(|r| r.request_id == id) {
                Ok(id.to_string())
            } else {
                Err(format!("No device waits with id {id}."))
            }
        }
        (Some(code), None) => crate::pairing::find_by_code(&host.pending_pairings(), code),
        _ => Err("Name the device by its code or by --id, not both.".into()),
    }
}

/// The pairing and status ops of `pyrovision-headless` (module docs).
pub async fn answer_headless(
    host: &crate::Host,
    req: Request,
    status: &serde_json::Value,
) -> Response {
    match req {
        Request::PairList => {
            Response::data(serde_json::json!({ "pending": host.pending_pairings() }))
        }
        Request::PairApprove(target) => {
            let id = match pick(host, &target) {
                Ok(id) => id,
                Err(e) => return Response::error(e),
            };
            match host.approve_pairing(&id).await {
                Ok(dev) => {
                    // The engine took the TV's certificate: it streams without a PIN
                    let stream_paired = host.store().read(|c| {
                        c.devices
                            .iter()
                            .any(|d| d.device_id == dev.device_id && d.engine_client_uuid.is_some())
                    });
                    Response::data(serde_json::json!({
                        "device_name": dev.device_name,
                        "stream_paired": stream_paired,
                    }))
                }
                Err(e) => Response::error(e.full()),
            }
        }
        Request::PairDeny(target) => {
            let id = match pick(host, &target) {
                Ok(id) => id,
                Err(e) => return Response::error(e),
            };
            match host.deny_pairing(&id) {
                Ok(()) => Response::done(),
                Err(e) => Response::error(e.full()),
            }
        }
        Request::LinkIdentityReset => match host.reset_link_identity() {
            Ok(()) => Response::done(),
            Err(e) => Response::error(e.full()),
        },
        Request::Status => {
            let engine = host.engine();
            let answering = engine.ensure_ours().await.is_ok();
            let (version, http_port) = if answering {
                let version = engine
                    .config()
                    .await
                    .ok()
                    .and_then(|c| c.get("version").and_then(|v| v.as_str()).map(String::from));
                (version, engine.identity().await.ok().map(|i| i.http_port))
            } else {
                (None, None)
            };
            let (name, devices) = host
                .store()
                .read(|c| (c.host_name.clone(), c.devices.len()));
            let mut out = serde_json::json!({
                "version": crate::VERSION,
                "platform": host.platform().name,
                "name": name,
                "engine": {
                    "answering": answering,
                    "version": version,
                    "http_port": http_port,
                },
                "devices": devices,
                "pending": host.pending_pairings().len(),
            });
            if let (Some(out), Some(extra)) = (out.as_object_mut(), status.as_object()) {
                for (k, v) in extra {
                    out.insert(k.clone(), v.clone());
                }
            }
            Response::data(out)
        }
        other => answer(host, other).await,
    }
}

/// Send one request to the Host at `path` and wait for its answer.
#[cfg(unix)]
pub fn request(path: &Path, req: &Request, timeout: Duration) -> Result<Response, String> {
    use std::io::{BufRead, Write};
    let mut s = std::os::unix::net::UnixStream::connect(path)
        .map_err(|e| format!("Pyrovision Host isn't running ({}: {e})", path.display()))?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let mut body = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    body.push(b'\n');
    s.write_all(&body)
        .map_err(|e| format!("Pyrovision Host: {e}"))?;
    let mut line = String::new();
    std::io::BufReader::new(s)
        .read_line(&mut line)
        .map_err(|e| format!("Pyrovision Host didn't answer: {e}"))?;
    serde_json::from_str(line.trim()).map_err(|e| format!("Pyrovision Host answered badly: {e}"))
}

/// `pyrovision-host screen desk|tv|toggle`: the exit code (see the module docs).
pub fn screen_cli(args: &[String]) -> i32 {
    let Some(to) = args
        .first()
        .and_then(|a| crate::platform::PointerSide::parse(a))
    else {
        eprintln!("usage: pyrovision-host screen desk|tv|toggle");
        return 2;
    };
    #[cfg(unix)]
    {
        let Some(path) = socket_path() else {
            eprintln!("pyrovision-host screen: XDG_RUNTIME_DIR is not set");
            return 1;
        };
        match request(&path, &Request::Screen { to }, CLI_TIMEOUT) {
            Ok(Response { ok: true, .. }) => 0,
            Ok(r) => {
                eprintln!(
                    "pyrovision-host screen: {}",
                    r.error.unwrap_or_else(|| "refused".into())
                );
                1
            }
            Err(e) => {
                eprintln!("pyrovision-host screen: {e}");
                1
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = to;
        eprintln!("pyrovision-host screen: on Windows use Ctrl+Alt+Shift+Home or the tray");
        1
    }
}

/// `pyrovision-host display prepare|release`: the exit code (see the module docs).
pub fn cli(args: &[String]) -> i32 {
    let op = args.first().map(String::as_str);
    let req = match op {
        Some("prepare") => match PrepareRequest::from_env(|k| std::env::var(k).ok()) {
            Ok(p) => Request::Prepare(p),
            Err(e) => {
                eprintln!("pyrovision-host display prepare: {e}");
                return 2;
            }
        },
        Some("release") => Request::Release {
            client_uuid: std::env::var("PYROVISION_DISPLAY_CLIENT_UUID")
                .or_else(|_| std::env::var("PYROVISION_CLIENT_UUID"))
                .unwrap_or_default(),
            end_kind: std::env::var("PYROVISION_DISPLAY_END_KIND").unwrap_or_default(),
        },
        _ => {
            eprintln!("usage: pyrovision-host display prepare|release (the engine runs it)");
            return 2;
        }
    };
    let what = op.unwrap_or_default();
    #[cfg(unix)]
    {
        let Some(path) = socket_path() else {
            eprintln!("pyrovision-host display {what}: XDG_RUNTIME_DIR is not set");
            return 1;
        };
        match request(&path, &req, CLI_TIMEOUT) {
            Ok(Response {
                ok: true, output, ..
            }) => {
                if let Some(o) = output {
                    println!("{o}");
                }
                0
            }
            Ok(r) => {
                eprintln!(
                    "pyrovision-host display {what}: {}",
                    r.error.unwrap_or_else(|| "refused".into())
                );
                1
            }
            Err(e) => {
                eprintln!("pyrovision-host display {what}: {e}");
                1
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = req;
        eprintln!("pyrovision-host display {what}: on Windows the engine makes the screen itself");
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state file whose `stand_in` is a string (written by an earlier test build) or
    /// anything else unexpected still loads, with the stand-in unknown.
    #[test]
    fn an_odd_stand_in_still_loads_the_state() {
        let dir = std::env::temp_dir().join(format!("pv-vdstate-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        for odd in [r#""""#, r#""5""#, "42", "[1]", r#"{"id": 5}"#, "null"] {
            let text = format!(
                r#"{{"outputs": ["PYRO-1"], "desktop": true, "workspace": {{"id": "1",
                   "home": "DP-1", "home_id": "edid:x", "on_screen": true,
                   "stand_in": {odd}}}}}"#
            );
            std::fs::write(state_path(&dir), text).unwrap();
            let st = load(&dir).unwrap_or_else(|| panic!("{odd}"));
            assert_eq!(st.outputs, vec!["PYRO-1"]);
            let ws = st.workspace.unwrap();
            assert!(ws.on_screen);
            assert_eq!(ws.stand_in, None, "{odd}");
        }
        // A real one reads as written
        std::fs::write(
            state_path(&dir),
            r#"{"workspace": {"id": "1", "home": "DP-1", "home_id": "", "on_screen": true,
                "stand_in": {"id": "5", "name": "5"}}}"#,
        )
        .unwrap();
        assert_eq!(
            load(&dir).unwrap().workspace.unwrap().stand_in,
            Some(StandIn {
                id: "5".into(),
                name: "5".into()
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refresh_rule() {
        // 2 x fps, capped at 240 (owner decision 4), exact rates
        assert_eq!(refresh_for(60, 240), 120);
        assert_eq!(refresh_for(120, 240), 240);
        assert_eq!(refresh_for(30, 240), 60);
        // The 120 Hz fallback is one setting
        assert_eq!(refresh_for(120, 120), 120);
        assert_eq!(refresh_for(60, 120), 120);
        // Never below the stream's own rate
        assert_eq!(refresh_for(300, 240), 300);
        assert_eq!(refresh_for(0, 240), 2);
        assert_eq!(fps_from_mhz(59_940), 60);
        assert_eq!(fps_from_mhz(119_880), 120);
        assert_eq!(fps_from_mhz(60_000), 60);
        assert_eq!(fps_from_mhz(120_000), 120);
    }

    #[test]
    fn scale_rule() {
        assert_eq!(scale_for(1920, 1080, None), 1.0);
        assert_eq!(scale_for(1280, 720, None), 1.0);
        // The Windows ARM laptop: 2496x1664 aims at 1.5, whose 1109.33 px height isn't
        // whole: the nearest whole one is 1.6 (1560x1040)
        assert_eq!(scale_for(2496, 1664, None), 1.6);
        assert_eq!(scale_for(2560, 1440, None), 1.6);
        assert_eq!(whole_scale(2560, 1600, 1.5), 1.6);
        assert_eq!(whole_scale(2400, 1080, 1.5), 1.5);
        assert_eq!(scale_for(3840, 2160, None), 2.0);
        // A portrait phone panel: the long side counts
        assert_eq!(scale_for(1080, 2400, None), 1.5);
        // Every rule's result divides the sides
        for (w, h) in [
            (2496u32, 1664u32),
            (2560, 1440),
            (1080, 2400),
            (3840, 2160),
            (2560, 1080),
        ] {
            let s = scale_for(w, h, None);
            assert_eq!((f64::from(w) / s).fract(), 0.0, "{w}x{h} at {s}");
            assert_eq!((f64::from(h) / s).fract(), 0.0, "{w}x{h} at {s}");
        }
        assert_eq!(scale_for(1440, 3168, None), 2.0);
        // The client's own scaleFactor wins; 100 means "none chosen"
        assert_eq!(scale_for(3840, 2160, Some(150)), 1.5);
        assert_eq!(scale_for(3840, 2160, Some(100)), 2.0);
        assert_eq!(scale_for(1920, 1080, Some(1000)), 1.0);
    }

    #[test]
    fn isolated_far_right() {
        let m = |x: i32, w: u32, v: bool| Monitor {
            x,
            width: w,
            is_virtual: v,
            ..Default::default()
        };
        assert_eq!(
            isolated_position(&[m(2560, 2560, false), m(0, 2560, false)]),
            (5120 + ISOLATION_GAP, 0)
        );
        // The screen itself doesn't count
        assert_eq!(
            isolated_position(&[m(0, 1920, false), m(50_000, 3840, true)]),
            (1920 + ISOLATION_GAP, 0)
        );
        assert_eq!(isolated_position(&[]), (ISOLATION_GAP, 0));
    }

    #[test]
    fn prepare_from_the_engine_environment() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let r = PrepareRequest::from_env(env(&[
            ("PYROVISION_DISPLAY_WIDTH", "2496"),
            ("PYROVISION_DISPLAY_HEIGHT", "1664"),
            ("PYROVISION_DISPLAY_REFRESH_MHZ", "120000"),
            ("PYROVISION_DISPLAY_HDR", "0"),
            ("PYROVISION_DISPLAY_VRR", "1"),
            ("PYROVISION_DISPLAY_CLIENT_UUID", "abc"),
            ("PYROVISION_DISPLAY_CLIENT_NAME", "Laptop"),
        ]))
        .unwrap();
        assert_eq!((r.width, r.height, r.refresh_mhz), (2496, 1664, 120_000));
        assert!(!r.hdr && r.vrr);
        assert_eq!(
            (r.client_uuid.as_str(), r.client_name.as_str()),
            ("abc", "Laptop")
        );
        assert_eq!(r.scale_factor, None);
        // The other spellings of the client and the rate in Hz
        let r = PrepareRequest::from_env(env(&[
            ("PYROVISION_DISPLAY_WIDTH", "1920"),
            ("PYROVISION_DISPLAY_HEIGHT", "1080"),
            ("PYROVISION_DISPLAY_REFRESH", "59.94"),
            ("PYROVISION_DISPLAY_SCALE_FACTOR", "150"),
            ("PYROVISION_CLIENT_UUID", "u2"),
            ("PYROVISION_CLIENT_NAME", "Fire TV"),
        ]))
        .unwrap();
        assert_eq!(r.refresh_mhz, 59_940);
        assert_eq!(r.scale_factor, Some(150));
        assert_eq!(r.client_uuid, "u2");
        // Missing or bad values are refused
        assert!(PrepareRequest::from_env(env(&[("PYROVISION_DISPLAY_WIDTH", "1920")])).is_err());
        assert!(PrepareRequest::from_env(env(&[
            ("PYROVISION_DISPLAY_WIDTH", "x"),
            ("PYROVISION_DISPLAY_HEIGHT", "1080"),
            ("PYROVISION_DISPLAY_REFRESH_MHZ", "60000"),
        ]))
        .is_err());
        assert!(PrepareRequest::from_env(env(&[
            ("PYROVISION_DISPLAY_WIDTH", "1920"),
            ("PYROVISION_DISPLAY_HEIGHT", "1080"),
            ("PYROVISION_DISPLAY_REFRESH_MHZ", "5"),
        ]))
        .is_err());
    }

    #[test]
    fn wire_format() {
        let req: Request = serde_json::from_str(
            r#"{"op":"prepare","width":1920,"height":1080,"refresh_mhz":60000,"client_uuid":"u"}"#,
        )
        .unwrap();
        assert!(matches!(
            req,
            Request::Prepare(PrepareRequest { width: 1920, .. })
        ));
        let req: Request = serde_json::from_str(r#"{"op":"release"}"#).unwrap();
        assert_eq!(
            req,
            Request::Release {
                client_uuid: String::new(),
                end_kind: String::new(),
            }
        );
        let req: Request =
            serde_json::from_str(r#"{"op":"release","client_uuid":"u","end_kind":"dropped"}"#)
                .unwrap();
        assert_eq!(
            req,
            Request::Release {
                client_uuid: "u".into(),
                end_kind: "dropped".into(),
            }
        );
        assert_eq!(end_kind_for_log("dropped"), "dropped");
        assert_eq!(end_kind_for_log("client_left"), "client_left");
        assert_eq!(end_kind_for_log("x\nforged"), "unknown");
        assert_eq!(
            serde_json::to_string(&Response::output("PYRO-1".into())).unwrap(),
            r#"{"ok":true,"output":"PYRO-1"}"#
        );
        assert_eq!(
            serde_json::to_string(&Response::error("no")).unwrap(),
            r#"{"ok":false,"error":"no"}"#
        );
    }
}
