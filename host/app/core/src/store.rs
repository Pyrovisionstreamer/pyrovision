//! Persistent host settings: `$XDG_CONFIG_HOME/pyrovision/host.json` on Linux,
//! `%APPDATA%\Pyrovision\host.json` on Windows.

use crate::model::{AppEntry, NetworkTest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DEFAULT_LINK_PORT: u16 = 47970;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DisplaySettings {
    /// Friendly name; `None` means the default name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairedDevice {
    pub device_id: String,
    pub device_name: String,
    pub token_sha256: String,
    /// Unix seconds.
    pub paired_at: u64,
    /// Unix seconds.
    pub last_seen: u64,
    /// The engine's uuid for this TV's stream certificate, when the Host registered it
    /// (one pairing). Forgetting the TV removes that client from the engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_client_uuid: Option<String>,
    /// SHA-256 of the DER of the Moonlight certificate the TV sent with the pairing the person
    /// approved (`pairing::cert_sha256`). `None`: paired before v1.4 or without a certificate.
    /// Engine patch 0260 lists the same value for a client waiting for its PIN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_cert_sha256: Option<String>,
    /// The device's last "Test my network" result (link v1.8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_test: Option<NetworkTest>,
    /// Its own screen choice; `None` follows the PC setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<DeviceScreen>,
    /// It speaks link v1.10 (posted `/v1/client/display` or selected `{"kind": "screen"}`):
    /// it gets the screen as `{"kind": "screen"}`, an older one as a display.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_screen: bool,
    /// Its last `POST /v1/client/display` (and a stream size it named when selecting), kept
    /// across Host restarts: it sizes a new Pyrovision screen before any stream runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<crate::model::ClientDisplay>,
    /// The device's app version, from `POST /v1/client/app` (link v1.12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<crate::model::ClientApp>,
    /// The address its last authenticated link request came from (or its pairing, until
    /// then): the link keeps connection places for paired devices' addresses
    /// (`link::LinkLimits::paired_reserve`), also across a Host restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_address: Option<std::net::IpAddr>,
    /// It pinned the Host's link key (design link-encryption.md §5-6) and talks TLS.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link_tls: bool,
    /// Encrypted, but the Host's link key changed since it pinned one: it must pair again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pair_again: bool,
}

/// Settings › Updates, the automatic check (owner decision 2026-11-01: on by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateCheckSettings {
    /// "Check for updates automatically".
    pub auto: bool,
    /// The last check (automatic or "Check now"), unix seconds: the daily schedule
    /// survives restarts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_check: Option<u64>,
    /// The highest signature timestamp of a manifest that verified: an older signed one is
    /// refused from then on (no rollback).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest_timestamp: Option<u64>,
    /// The last check got no usable update file (it couldn't fetch one, or refused it): a
    /// later run says so until a check succeeds, never OK with that check's time.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub last_failed: bool,
}

impl Default for UpdateCheckSettings {
    fn default() -> Self {
        UpdateCheckSettings {
            auto: true,
            last_check: None,
            newest_timestamp: None,
            last_failed: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenSettings {
    pub width: u32,
    pub height: u32,
    /// Stream frame rate; the output refreshes at twice this.
    pub fps: u32,
    /// Follow the connected TV's resolution.
    pub match_tv: bool,
}

impl Default for ScreenSettings {
    fn default() -> Self {
        ScreenSettings {
            width: 1920,
            height: 1080,
            fps: 60,
            match_tv: false,
        }
    }
}

impl ScreenSettings {
    pub fn refresh(&self) -> u32 {
        self.fps * 2
    }

    /// Changed from the default (a size or rate the user picked, without "Match TV").
    pub fn is_custom(&self) -> bool {
        !self.match_tv && (self.width, self.height, self.fps) != (1920, 1080, 60)
    }
}

/// What a device's stream shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScreenPolicy {
    /// A screen at the device's own stream size and rate (the default).
    #[default]
    Match,
    /// A screen at a fixed size and rate (the PC-wide one is `HostConfig::screen`).
    Fixed,
    /// A real PC monitor, as it is.
    Monitor,
}

impl ScreenPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            ScreenPolicy::Match => "match",
            ScreenPolicy::Fixed => "fixed",
            ScreenPolicy::Monitor => "monitor",
        }
    }
}

/// The owner's 2026-10-28 decision 4: a 120 fps stream runs the screen at 240 Hz if the
/// supervised live check shows the GPU cost is small, else 120 Hz. One setting
/// (`StreamScreen::refresh_cap`), defaulting to this.
pub const DEFAULT_REFRESH_CAP: u32 = 240;

/// Settings › Streaming: what devices see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamScreen {
    pub policy: ScreenPolicy,
    /// For `Monitor`: the display id (EDID key); `None` is the first monitor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// Linux: which workspace goes to the TV's screen: `focused` (the focused monitor's) or a
    /// display id (that monitor's).
    pub workspace: String,
    /// The screen's refresh is twice the stream's frame rate, capped at this (Hz).
    pub refresh_cap: u32,
    /// Windows: keep the PC's monitors on while streaming (`extended_primary`: the TV's
    /// display is the primary, with the taskbar, and a monitor's HDMI audio keeps working)
    /// instead of turning them off (`exclusive`). On by default (owner decisions 2026-11-03
    /// and -04). Not read on Linux.
    pub keep_monitors_on: bool,
    /// The one-time "Devices now get a screen at their own size" notice is still to show.
    pub notice: bool,
}

impl Default for StreamScreen {
    fn default() -> Self {
        StreamScreen {
            policy: ScreenPolicy::Match,
            monitor: None,
            workspace: "focused".into(),
            refresh_cap: DEFAULT_REFRESH_CAP,
            keep_monitors_on: true,
            notice: false,
        }
    }
}

/// A device's own screen choice on its row (`None` on the device: follow the PC setting).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DeviceScreen {
    pub policy: ScreenPolicy,
    /// For `Monitor`: the display id; `None` is the first monitor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// For `Fixed`.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// The one-time migration to "devices get a screen at their own size" (§4.3, owner
/// decision 7). Returns whether it changed anything. A host.json from before it switches to
/// the new default with the notice; a custom `screen` size becomes the PC-wide "Fixed"
/// choice, so an explicit choice is kept.
pub fn migrate_screen(cfg: &mut HostConfig) -> bool {
    if cfg.screen_migrated {
        return false;
    }
    cfg.stream_screen.policy = if cfg.screen.is_custom() {
        ScreenPolicy::Fixed
    } else {
        ScreenPolicy::Match
    };
    cfg.stream_screen.notice = true;
    cfg.screen_migrated = true;
    true
}

/// The one-time move to Windows' new default, monitors on during a stream (owner decision
/// 2026-11-03). A host.json from before always holds `keep_monitors_on`, and its `false` was
/// nearly always the old default, so it can't count as a choice: it moves once. "Turn off"
/// chosen from then on stays. Returns whether it changed anything.
pub fn migrate_keep_on(cfg: &mut HostConfig) -> bool {
    if cfg.keep_on_migrated {
        return false;
    }
    cfg.stream_screen.keep_monitors_on = true;
    cfg.keep_on_migrated = true;
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Engine `max_bitrate` in kbps (0 = client decides).
    pub max_bitrate_kbps: u32,
    /// Engine app to suggest to the TV (by name), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// Extra engine config keys this profile sets.
    #[serde(default)]
    pub engine_config: BTreeMap<String, String>,
}

pub fn default_profiles() -> Vec<Profile> {
    vec![
        Profile {
            id: "couch".into(),
            name: "Games".into(),
            description: "40 Mbps · Big Picture".into(),
            max_bitrate_kbps: 40_000,
            app: Some("Steam Big Picture".into()),
            engine_config: BTreeMap::new(),
        },
        Profile {
            id: "desktop".into(),
            name: "Desktop".into(),
            description: "Sharper text".into(),
            max_bitrate_kbps: 50_000,
            app: Some("Desktop".into()),
            engine_config: BTreeMap::new(),
        },
        Profile {
            id: "movie".into(),
            name: "Movie".into(),
            description: "Higher bitrate".into(),
            max_bitrate_kbps: 60_000,
            app: Some("Desktop".into()),
            engine_config: BTreeMap::new(),
        },
    ]
}

/// (A `host.json` from before engine patch 0059 also has `url` and `username` here: ignored,
/// and gone at the next save.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EngineSettings {
    /// Service unit (Linux) or Windows service name; empty means autodetect.
    pub service: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub host_id: String,
    pub host_name: String,
    pub link_port: u16,
    pub engine: EngineSettings,
    pub displays: BTreeMap<String, DisplaySettings>,
    /// "Monitor N" numbers by display id, assigned the first time a monitor is seen so a
    /// monitor keeps its number (also while unplugged) however the desk is rearranged.
    pub monitor_numbers: BTreeMap<String, u32>,
    /// The PC-wide "Fixed" size and rate (and the Pyrovision screen's size before
    /// `stream_screen`).
    pub screen: ScreenSettings,
    /// What devices see (§4.1).
    pub stream_screen: StreamScreen,
    /// `stream_screen` was set up ([`migrate_screen`]); missing in a host.json from before.
    #[serde(default)]
    pub screen_migrated: bool,
    /// `keep_monitors_on` got its new default ([`migrate_keep_on`]); missing in a host.json
    /// from before.
    #[serde(default)]
    pub keep_on_migrated: bool,
    /// Linux: the engine's `display_prepare_cmd`/`display_release_cmd` were added to its
    /// config once (§4.3); never again, so removing them stays a rollback.
    pub engine_display_hooks: bool,
    pub devices: Vec<PairedDevice>,
    pub profiles: Vec<Profile>,
    pub active_profile: Option<String>,
    /// Apps the user added, in the order they are shown.
    pub apps: Vec<AppEntry>,
    /// Stop the engine when the user quits the Host (off: the engine keeps serving
    /// paired TVs and Moonlight clients without the Host).
    pub stop_engine_on_quit: bool,
    /// Where Settings > Updates last looked for packages.
    pub update_folder: String,
    /// The automatic update check.
    pub update_check: UpdateCheckSettings,
    /// When [`Store::open`] made this host id because it found no settings (unix seconds);
    /// cleared once a device pairs. While set and no device is paired, the link answers an
    /// unknown token "not ready" for [`FRESH_WINDOW`] ([`Store::not_ready_at`]): the TV's
    /// pairing may belong to settings an upgrade or repair hasn't put back yet. Saved, so a
    /// restart within the window keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_since: Option<u64>,
    /// The SPKI hash (lowercase hex) of the link key in use (`link_identity`). The key file
    /// is used only while it matches, so a host.json from another generation can't pair
    /// with a key it never knew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_spki: Option<String>,
}

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            host_id: String::new(),
            host_name: String::new(),
            link_port: DEFAULT_LINK_PORT,
            engine: EngineSettings::default(),
            displays: BTreeMap::new(),
            monitor_numbers: BTreeMap::new(),
            screen: ScreenSettings::default(),
            stream_screen: StreamScreen::default(),
            // A new install starts on the new default, without the notice
            screen_migrated: true,
            keep_on_migrated: true,
            engine_display_hooks: false,
            devices: Vec::new(),
            profiles: default_profiles(),
            active_profile: None,
            apps: Vec::new(),
            stop_engine_on_quit: false,
            update_folder: String::new(),
            update_check: UpdateCheckSettings::default(),
            fresh_since: None,
            link_spki: None,
        }
    }
}

/// The settings file's name ([`default_path`]).
pub const CONFIG_FILE: &str = "host.json";

/// `host.json` default location.
pub fn default_path() -> PathBuf {
    if let Some(p) = std::env::var_os("PYROVISION_CONFIG") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Pyrovision").join(CONFIG_FILE)
    }
    #[cfg(not(windows))]
    {
        config_home().join("pyrovision").join(CONFIG_FILE)
    }
}

/// An XDG base folder variable's value, when it counts: an absolute path. An empty or
/// relative value counts as unset (the XDG spec). Every reader of `XDG_CONFIG_HOME` and
/// `XDG_STATE_HOME` goes through this, so Settings › Remove Pyrovision lists the folders the
/// app really uses.
pub fn xdg_dir(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `${XDG_CONFIG_HOME:-$HOME/.config}` (an absolute `XDG_CONFIG_HOME` only).
#[cfg(not(windows))]
pub fn config_home() -> PathBuf {
    config_home_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// [`config_home`] from these values of `XDG_CONFIG_HOME` and `HOME`.
#[cfg(not(windows))]
pub fn config_home_from(
    xdg_config_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> PathBuf {
    xdg_dir(xdg_config_home)
        .or_else(|| {
            home.filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The Host's state directory: files it writes as it runs and that may be lost (the
/// stay-awake marker, `sessions.jsonl`, crash files). Linux:
/// `${XDG_STATE_HOME:-$HOME/.local/state}/pyrovision` (an absolute `XDG_STATE_HOME` only),
/// the directory `pyrovision-stream` uses. Windows: `%LOCALAPPDATA%\Pyrovision` (this machine's, not roaming).
pub fn state_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Pyrovision")
    }
    #[cfg(not(windows))]
    {
        state_dir_from(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    }
}

/// [`state_dir`] from these values of `XDG_STATE_HOME` and `HOME`. An empty or relative
/// `XDG_STATE_HOME` counts as unset (the XDG spec; `pyrovision-stream` does the same).
#[cfg(not(windows))]
pub fn state_dir_from(
    xdg_state_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> PathBuf {
    let base = xdg_dir(xdg_state_home)
        .or_else(|| {
            home.filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("pyrovision")
}

pub fn random_uuid() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = crate::util::hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub(crate) fn hostname() -> String {
    if let Ok(h) = std::env::var("COMPUTERNAME") {
        return h;
    }
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "Pyrovision PC".into())
}

/// The config file plus an in-memory copy. Every mutation is written through.
pub struct Store {
    path: Option<PathBuf>,
    data: Mutex<HostConfig>,
    /// When the disk was last checked for restored settings while answering "not ready"
    /// ([`Store::adopt_restored_limited`]).
    restore_checked: Mutex<Option<Instant>>,
    /// Held across "check for restored settings, take the snapshot, write it" (update,
    /// save, adopt_restored). Within this process it fixes three things: two writes never
    /// share the tmp file, writes reach the disk in the order their changes were made, and
    /// an adoption can't drop a change another thread just made. It does nothing against
    /// another process writing `host.json` (an installer restoring it): that is what the
    /// re-read of the id just before the rename in [`Store::write`] narrows, not closes.
    write_lock: Mutex<()>,
    /// This process's clock for [`HostConfig::fresh_since`] ([`Store::not_ready_at`]): a
    /// step of the wall clock (an RTC in local time, NTP) can't end the window early.
    fresh_mono: Mutex<Option<Instant>>,
    /// Called after settings restored on disk were taken (the Host emits its events).
    on_adopt: Mutex<Option<AdoptHook>>,
    /// Writes reach the disk before they return (fsync of the file and its folder). Off
    /// only in tests ([`Store::without_fsync`]).
    fsync: bool,
    /// The settings as this process last wrote them, `host.json` and its copy both
    /// ([`Store::save_changes`]); `None` before the first write and after a write whose copy
    /// failed, so the next save writes again.
    written: Mutex<Option<HostConfig>>,
}

type AdoptHook = Box<dyn Fn() + Send + Sync>;

/// What [`Store::check_restored`] found on disk while fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restored {
    /// Not fresh, no file, or the file holds this id: write as usual.
    Nothing,
    /// Settings with another id: taken into memory.
    Adopted,
    /// A file that doesn't read (a restore half-copied): leave it, write nothing.
    Unreadable,
}

/// How long a Host that made a new id answers an unknown token "not ready" (503) before
/// it answers 401: an upgrade, rollback or repair puts `host.json` back well within it,
/// and a Host that really was reset lets old TVs forget it after it.
pub const FRESH_WINDOW_SECS: u64 = 20 * 60;

/// At most this often the link's "not ready" answer reads `host.json` for restored
/// settings.
pub const RESTORE_CHECK_EVERY: Duration = Duration::from_secs(10);

/// [`Store::save_changes`]: a paired device's `last_seen` that only moved while the device
/// kept talking is written once it is this far from the time on disk (a stream bumps it
/// every request). Checked by the Host's minute save, a talking device is written about
/// every 11 minutes; a logout or shutdown doesn't run Quit's save, so after one the stored
/// time of a device that was active can be that old. Display only: the device row shows
/// the time in memory, and nothing decides anything by the stored one.
pub const LAST_SEEN_STEP: u64 = 10 * 60;

/// [`Store::save_changes`]: a device whose `last_seen` is this old has gone quiet, and its
/// last time is written at the next save whatever [`LAST_SEEN_STEP`] says. So a device that
/// asks every 1-10 minutes is written at each ask (at most once a minute, as before);
/// the TV asks either continuously or not at all (its event socket authenticates once).
pub const LAST_SEEN_QUIET: u64 = 60;

impl Store {
    /// Load from `path`, creating defaults (and a host id) when it doesn't exist.
    ///
    /// No `host.json` but a `host.json.tmp` beside it (what [`Store::write`] writes before
    /// it renames) that holds settings with a host id: those are taken back and saved as
    /// `host.json`, so the pairings and the id survive. There is no older location the
    /// Host moves `host.json` from (the folder has always been `%APPDATA%\Pyrovision`
    /// and the XDG config folder), so this is the only recovery. A new host id is logged
    /// with the path and marked [`HostConfig::fresh_since`].
    pub fn open(path: &Path) -> std::io::Result<Store> {
        Store::open_at(path, crate::util::now_unix(), Instant::now())
    }

    /// [`Store::open`] at `now` (unix seconds) and `at` (this process's clock), each read
    /// once: a new id's mark is `now`, and the window on this process's clock starts at
    /// `at` (back-dated by the mark's wall-clock age for a mark read from disk). Tests pass
    /// both, so the window's edges are exact whatever the first write costs.
    pub fn open_at(path: &Path, now: u64, at: Instant) -> std::io::Result<Store> {
        let mut cfg = match std::fs::read(path) {
            Ok(bytes) => parse_config(path, &bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                recover_tmp(path)?.unwrap_or_default()
            }
            Err(e) => return Err(e),
        };
        let new_id = cfg.host_id.is_empty();
        let changed = fill_defaults(&mut cfg);
        if new_id {
            cfg.fresh_since = Some(now);
            crate::hlog!(
                "pyrovision: WARNING: no Host settings with a host id at {}: starting with a NEW \
                 host id {} and no paired devices. A TV paired before is answered 503 \
                 not_ready (not 401) for {} minutes or until a device pairs here.",
                path.display(),
                cfg.host_id,
                FRESH_WINDOW_SECS / 60
            );
        } else if let Some(since) = cfg.fresh_since.filter(|_| cfg.devices.is_empty()) {
            crate::hlog!(
                "pyrovision: WARNING: the Host settings at {} were made new at {} (host id {}) \
                 and no device has paired since",
                path.display(),
                crate::util::utc_rfc3339(since),
                cfg.host_id
            );
        }
        let fresh_mono = cfg.fresh_since.and_then(|t| loaded_mono(t, now, at));
        let mut store = Store::with(Some(path.to_path_buf()), cfg);
        store.fresh_mono = Mutex::new(fresh_mono);
        if changed || !path.exists() {
            // A new id's first write is guarded too: settings restored into place between the
            // read above and this write are never overwritten. The store then starts fresh in
            // memory only, and the next check (link, update or save) takes the restored file.
            let snapshot = store.get();
            match store.write(&snapshot, snapshot.fresh_since.is_some()) {
                Err(e) if is_restoring(&e) => crate::hlog!(
                    "pyrovision: Host settings appeared at {} while starting; not overwriting them",
                    path.display()
                ),
                other => other?,
            }
        }
        Ok(store)
    }

    fn with(path: Option<PathBuf>, cfg: HostConfig) -> Store {
        Store {
            path,
            data: Mutex::new(cfg),
            restore_checked: Mutex::new(None),
            write_lock: Mutex::new(()),
            fresh_mono: Mutex::new(None),
            on_adopt: Mutex::new(None),
            fsync: true,
            written: Mutex::new(None),
        }
    }

    /// Tests only: this store's writes skip their fsyncs (the file, its copy and their
    /// folder), which on a busy machine cost tens of milliseconds each; everything else a
    /// write does (the tmp, the restore checks, the renames, the copy) is the same.
    #[doc(hidden)]
    pub fn without_fsync(mut self) -> Store {
        self.fsync = false;
        self
    }

    /// Call `f` (outside the store's locks) each time settings restored on disk are taken.
    pub fn on_adopt(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.on_adopt.lock().unwrap() = Some(Box::new(f));
    }

    fn adopted(&self) {
        if let Some(f) = self.on_adopt.lock().unwrap().as_ref() {
            f();
        }
    }

    /// Whether the host id was made new ([`HostConfig::fresh_since`]) and no device has
    /// paired since, however long ago.
    pub fn is_fresh(&self) -> bool {
        self.read(|c| c.fresh_since.is_some() && c.devices.is_empty())
    }

    /// The link answers an unknown token "not ready" at `now` (unix seconds) and `at`
    /// (this process's clock): the id was made new and no device is paired, and the window
    /// ([`FRESH_WINDOW_SECS`]) is open by either clock: less than that since the mark on
    /// this process's clock, or a wall-clock age in `[0, window)`.
    pub fn not_ready_at(&self, now: u64, at: Instant) -> bool {
        let mono = *self.fresh_mono.lock().unwrap();
        self.read(|c| {
            let Some(since) = c.fresh_since.filter(|_| c.devices.is_empty()) else {
                return false;
            };
            let by_wall = now
                .checked_sub(since)
                .is_some_and(|age| age < FRESH_WINDOW_SECS);
            let by_mono = mono.is_some_and(|m| {
                at.checked_duration_since(m)
                    .is_some_and(|d| d < Duration::from_secs(FRESH_WINDOW_SECS))
            });
            by_wall || by_mono
        })
    }

    /// [`Store::not_ready_at`] now.
    pub fn not_ready(&self) -> bool {
        self.not_ready_at(crate::util::now_unix(), Instant::now())
    }

    /// While fresh: `host.json` on disk holds settings with another host id (restored by
    /// an upgrade, rollback or repair after this Host made its own): take them, and return
    /// true. Never on a store without a path.
    pub fn adopt_restored(&self) -> bool {
        let adopted = {
            let _w = self.write_lock.lock().unwrap();
            self.check_restored() == Restored::Adopted
        };
        if adopted {
            self.adopted();
        }
        adopted
    }

    /// The disk check behind [`Store::adopt_restored`]; the caller holds `write_lock`.
    ///
    /// It runs whenever `fresh_since` is set, also past the window: the window only decides
    /// what the link answers, and a restore that lands later must still not be overwritten
    /// by this Host's new id. Taking the restored settings drops changes made in memory
    /// only since the last write (`update_quiet`: a monitor's new number, the update
    /// check's state, `last_seen`); each is made again the next time it comes up.
    fn check_restored(&self) -> Restored {
        let Some(path) = &self.path else {
            return Restored::Nothing;
        };
        let (fresh, id) = self.read(|c| (c.fresh_since.is_some(), c.host_id.clone()));
        if !fresh {
            return Restored::Nothing;
        }
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Restored::Nothing,
            Err(e) => {
                crate::hlog!(
                    "pyrovision: WARNING: can't read {} ({e}): the change stays in memory, \
                     written next time",
                    path.display()
                );
                return Restored::Unreadable;
            }
        };
        let mut disk = match parse_config(path, &bytes) {
            Ok(c) if !c.host_id.is_empty() && c.host_id != id => c,
            Ok(_) => return Restored::Nothing,
            Err(e) => {
                crate::hlog!(
                    "pyrovision: WARNING: {e}: not overwritten (a restore may be copying it); \
                     the change stays in memory, written next time"
                );
                return Restored::Unreadable;
            }
        };
        fill_defaults(&mut disk);
        let mut d = self.data.lock().unwrap();
        if d.host_id != id || d.fresh_since.is_none() {
            // Changed meanwhile (only possible without write_lock): leave it
            return Restored::Nothing;
        }
        crate::hlog!(
            "pyrovision: WARNING: {} now holds Host settings with host id {} ({} paired \
             device(s)): took them in place of the new id {id}",
            path.display(),
            disk.host_id,
            disk.devices.len()
        );
        *d = disk;
        Restored::Adopted
    }

    /// [`Store::adopt_restored`] at most once per [`RESTORE_CHECK_EVERY`] (the link's "not
    /// ready" answer, which any LAN client can ask for).
    pub fn adopt_restored_limited(&self) -> bool {
        self.adopt_restored_limited_at(Instant::now())
    }

    /// [`Store::adopt_restored_limited`] at `now` on this process's clock.
    pub fn adopt_restored_limited_at(&self, now: Instant) -> bool {
        {
            let mut last = self.restore_checked.lock().unwrap();
            if last.is_some_and(|t| now.duration_since(t) < RESTORE_CHECK_EVERY) {
                return false;
            }
            *last = Some(now);
        }
        self.adopt_restored()
    }

    /// Read `path` without ever writing it (`pyrovision-host --diagnostics`): defaults,
    /// in memory only, when it doesn't exist; changes stay in memory.
    pub fn open_read_only(path: &Path) -> std::io::Result<Store> {
        let cfg = match std::fs::read(path) {
            Ok(bytes) => parse_config(path, &bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HostConfig::default(),
            Err(e) => return Err(e),
        };
        Ok(Store::memory(cfg))
    }

    /// A store that never touches the disk (tests).
    pub fn memory(mut cfg: HostConfig) -> Store {
        fill_defaults(&mut cfg);
        Store::with(None, cfg)
    }

    /// [`Store::memory`] as if [`Store::open`] had just made its host id (tests of the
    /// link's "not ready" answer).
    pub fn memory_fresh(mut cfg: HostConfig) -> Store {
        cfg.fresh_since = Some(crate::util::now_unix());
        let store = Store::memory(cfg);
        *store.fresh_mono.lock().unwrap() = Some(Instant::now());
        store
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn get(&self) -> HostConfig {
        self.data.lock().unwrap().clone()
    }

    pub fn read<R>(&self, f: impl FnOnce(&HostConfig) -> R) -> R {
        f(&self.data.lock().unwrap())
    }

    /// Change the config and save it.
    /// While fresh, a `host.json` restored on disk with another id is taken first
    /// ([`Store::adopt_restored`]) and the change applies to it: the restored file is never
    /// overwritten by the new id.
    /// While fresh, a `host.json` that doesn't read (a restore copying it), or that holds
    /// another id by the time of the write, isn't overwritten: the change is not made and
    /// the error says to try again ([`RESTORING`]). Any failed write leaves memory as it
    /// was (the fresh mark included).
    pub fn update<R>(&self, f: impl FnOnce(&mut HostConfig) -> R) -> std::io::Result<R> {
        let (r, restored) = {
            let _w = self.write_lock.lock().unwrap();
            let restored = self.check_restored();
            if restored == Restored::Unreadable {
                return Err(restoring());
            }
            // The change is made on a copy, written, and only then put in memory: until it
            // is saved nobody sees it (the link keeps answering as before), and a write
            // that fails (a restore landing, a full disk) leaves memory as it was
            let mut next = self.get();
            // Fresh as it was before the change: the first pairing clears the mark in
            // `next`, and its write must still not land on a restore
            let guard = next.fresh_since.is_some();
            let r = f(&mut next);
            if !next.devices.is_empty() {
                // A device paired: the settings are this PC's now, an unknown token is 401
                next.fresh_since = None;
            }
            self.write(&next, guard)?;
            // Changes made in memory only (`update_quiet`) while this was written are
            // replaced: `last_seen`, a monitor number; each is made again when it next
            // comes up
            *self.data.lock().unwrap() = next;
            (r, restored)
        };
        if restored == Restored::Adopted {
            self.adopted();
        }
        Ok(r)
    }

    /// Change the config in memory only (for `last_seen` bumps); `save` or `save_changes`
    /// persists later.
    pub fn update_quiet<R>(&self, f: impl FnOnce(&mut HostConfig) -> R) -> R {
        f(&mut self.data.lock().unwrap())
    }

    /// [`Store::save`], but only when the settings differ from what this process last wrote
    /// (always the first time): the Host's once-a-minute save, which used to rewrite both
    /// files with their fsyncs every minute with nothing changed. A `last_seen` that only
    /// moved while its device kept talking counts once it is [`LAST_SEEN_STEP`] from the
    /// time written, or once the device has gone quiet ([`LAST_SEEN_QUIET`]); anything else
    /// that changed counts at once, `last_address` too (the link's places for paired
    /// devices go by it; it moves only when the device's own address does, as one host
    /// address is all a TV dials). True when it wrote.
    pub fn save_changes(&self) -> std::io::Result<bool> {
        self.save_changes_at(crate::util::now_unix(), false)
    }

    /// [`Store::save_changes`] at `now` (unix seconds). `exact` (Quit): any difference
    /// counts, a `last_seen` moved by a second too.
    pub fn save_changes_at(&self, now: u64, exact: bool) -> std::io::Result<bool> {
        let (wrote, restored) = {
            let _w = self.write_lock.lock().unwrap();
            // As `save`: while fresh, settings restored on disk are taken, not overwritten
            let restored = self.check_restored();
            let mut wrote = false;
            if restored == Restored::Nothing {
                let snapshot = self.get();
                let changed = match &*self.written.lock().unwrap() {
                    None => true,
                    Some(written) => differs(&snapshot, written, now, exact),
                };
                if changed {
                    let guard = snapshot.fresh_since.is_some();
                    self.write(&snapshot, guard)?;
                    wrote = true;
                }
            }
            (wrote, restored)
        };
        if restored == Restored::Adopted {
            self.adopted();
        }
        Ok(wrote)
    }

    /// Write the settings; while fresh, a `host.json` restored on disk with another id is
    /// taken instead ([`Store::adopt_restored`]) and left as it is.
    pub fn save(&self) -> std::io::Result<()> {
        let restored = {
            let _w = self.write_lock.lock().unwrap();
            let restored = self.check_restored();
            if restored == Restored::Nothing {
                let snapshot = self.get();
                let guard = snapshot.fresh_since.is_some();
                self.write(&snapshot, guard)?;
            }
            restored
        };
        if restored == Restored::Adopted {
            self.adopted();
        }
        Ok(())
    }

    /// With `guard_restore` (the store was fresh before the change), `host.json` is read
    /// again just before the rename, with [`Store::check_restored`]'s rule: only no file,
    /// or one that reads with an empty id or this id, is replaced. Anything else (another
    /// id: a restore that landed meanwhile; a file that doesn't read or parse: one being
    /// copied) is left as it is and the error is [`RESTORING`].
    fn write(&self, cfg: &HostConfig, guard_restore: bool) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let body = serde_json::to_vec_pretty(cfg).map_err(std::io::Error::other)?;
        write_new(&tmp, &body, self.fsync)?;
        if guard_restore {
            let replaceable = match std::fs::read(path) {
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                Ok(b) => serde_json::from_slice::<HostConfig>(&b)
                    .is_ok_and(|c| c.host_id.is_empty() || c.host_id == cfg.host_id),
            };
            if !replaceable {
                let _ = std::fs::remove_file(&tmp);
                crate::hlog!(
                    "pyrovision: WARNING: {} was restored or is being copied while saving: \
                     left as it is",
                    path.display()
                );
                return Err(restoring());
            }
        }
        std::fs::rename(&tmp, path)?;
        if self.fsync {
            sync_dir(path);
        }
        // The last good copy, for a start that finds host.json unreadable
        // ([`check_readable`]). Not on Windows yet: its uninstaller names every file the
        // Host writes, and this one isn't in its list.
        #[cfg(not(windows))]
        let kept = match write_backup(path, &body, &cfg.host_id, self.fsync) {
            Ok(()) => true,
            Err(e) => {
                crate::hlog!(
                    "pyrovision: couldn't keep a copy of the Host settings at {}: {e}",
                    backup_path(path).display()
                );
                false
            }
        };
        #[cfg(windows)]
        let kept = true;
        *self.written.lock().unwrap() = kept.then(|| cfg.clone());
        Ok(())
    }
}

/// Whether `cfg` holds something `written` doesn't ([`Store::save_changes`]). Without
/// `exact`, a device's `last_seen` less than [`LAST_SEEN_STEP`] from its written time (either
/// way: the clock can step back) is left out while the device is still talking (seen less
/// than [`LAST_SEEN_QUIET`] before `now`). Compared as the file would store them.
fn differs(cfg: &HostConfig, written: &HostConfig, now: u64, exact: bool) -> bool {
    let mut cfg = cfg.clone();
    if !exact {
        for d in &mut cfg.devices {
            let Some(w) = written.devices.iter().find(|w| w.device_id == d.device_id) else {
                continue;
            };
            let near = d.last_seen.abs_diff(w.last_seen) < LAST_SEEN_STEP;
            let talking = now.saturating_sub(d.last_seen) < LAST_SEEN_QUIET;
            if near && talking {
                d.last_seen = w.last_seen;
            }
        }
    }
    match (serde_json::to_vec(&cfg), serde_json::to_vec(written)) {
        (Ok(a), Ok(b)) => a != b,
        // Not expected; the write then says what is wrong
        _ => true,
    }
}

/// `host.json.bak` beside `path`: the settings of the last save.
pub fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

/// Write `body` to `path`, a new file each time, made 0600 before anything is in it, and
/// (with `fsync`) on the disk before this returns; a leftover there (or a link someone put
/// there) is removed, never followed.
pub(crate) fn write_new(path: &Path, body: &[u8], fsync: bool) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    use std::io::Write;
    let mut file = open.open(path)?;
    file.write_all(body)?;
    if fsync {
        file.sync_all()?;
    }
    Ok(())
}

/// After a rename into `path`'s folder: the folder's entry on the disk too (Unix; best
/// effort, a failure only loses the durability of the rename).
pub(crate) fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Write `body` as [`backup_path`] (through its own `.tmp`, never through a link).
/// A copy of other settings (another host id: the pairings before a fresh start, or before
/// host.json went missing) is never replaced: it is moved aside first as
/// `host.json.bak.previous-<unix seconds>`.
#[cfg_attr(windows, allow(dead_code))]
fn write_backup(path: &Path, body: &[u8], host_id: &str, fsync: bool) -> std::io::Result<()> {
    let bak = backup_path(path);
    let other = std::fs::read(&bak)
        .ok()
        .and_then(|b| serde_json::from_slice::<HostConfig>(&b).ok())
        .is_some_and(|c| !c.host_id.is_empty() && c.host_id != host_id);
    if other {
        let to = bak.with_extension(format!("bak.previous-{}", crate::util::now_unix()));
        std::fs::rename(&bak, &to)?;
        crate::hlog!(
            "pyrovision: the copy of earlier Host settings is kept as {}",
            to.display()
        );
    }
    let tmp = bak.with_extension("bak.tmp");
    write_new(&tmp, body, fsync)?;
    std::fs::rename(&tmp, &bak)?;
    if fsync {
        sync_dir(&bak);
    }
    Ok(())
}

/// A `host.json` that is there but doesn't read as settings (cut short, overwritten),
/// found by [`check_readable`] before the Host opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    pub path: PathBuf,
    /// Paired devices in the last good copy, when there is one that reads.
    pub backup_devices: Option<usize>,
}

/// Whether `path` is there but unreadable as settings (an empty or cut-short file
/// included). `None` when it reads, is missing (the start recovers or begins as before), or
/// can't be opened at all (the start reports that as before).
pub fn check_readable(path: &Path) -> Option<Unreadable> {
    let bytes = std::fs::read(path).ok()?;
    if parse_config(path, &bytes).is_ok() {
        return None;
    }
    let backup_devices = std::fs::read(backup_path(path))
        .ok()
        .and_then(|b| parse_config(path, &b).ok())
        .filter(|c| !c.host_id.is_empty())
        .map(|c| c.devices.len());
    Some(Unreadable {
        path: path.to_path_buf(),
        backup_devices,
    })
}

/// Move an unreadable `path` aside as `host.json.unreadable-<unix seconds>` (kept, never
/// deleted). Returns where it went.
pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let to = path.with_extension(format!("json.unreadable-{}", crate::util::now_unix()));
    std::fs::rename(path, &to)?;
    sync_dir(path);
    crate::hlog!(
        "pyrovision: WARNING: the Host settings at {} didn't read; kept as {}",
        path.display(),
        to.display()
    );
    Ok(to)
}

/// Put the last good copy back as `path`: the unreadable file is set aside first
/// ([`set_aside`]). The copy must read as settings with a host id, else nothing changes.
pub fn restore_backup(path: &Path) -> std::io::Result<()> {
    let body = std::fs::read(backup_path(path))?;
    let cfg = parse_config(&backup_path(path), &body)?;
    if cfg.host_id.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the copy isn't a complete settings file",
        ));
    }
    if path.exists() {
        set_aside(path)?;
    }
    let tmp = path.with_extension("json.tmp");
    write_new(&tmp, &body, true)?;
    std::fs::rename(&tmp, path)?;
    sync_dir(path);
    crate::hlog!(
        "pyrovision: put the last good copy of the Host settings back at {} ({} paired \
         device(s))",
        path.display(),
        cfg.devices.len()
    );
    Ok(())
}

/// What a start does with a `host.json` that doesn't read ([`check_readable`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnreadableChoice {
    /// Someone started the Host and is there: ask (restore, start fresh, quit).
    Ask,
    /// No one to ask: put the last good copy back ([`restore_backup`]).
    Restore,
    /// No one to ask and no good copy: set the file aside and start with new settings.
    Fresh,
}

/// The choice for `u` when the start is `unattended` (started at login with `--minimized`,
/// or with no display to ask on): it never waits for a person. An unattended start restores
/// the last good copy when there is one, else starts fresh; the unreadable file is kept
/// either way ([`set_aside`]). A start someone made asks.
pub fn unreadable_choice(u: &Unreadable, unattended: bool) -> UnreadableChoice {
    if !unattended {
        UnreadableChoice::Ask
    } else if u.backup_devices.is_some() {
        UnreadableChoice::Restore
    } else {
        UnreadableChoice::Fresh
    }
}

/// Carry out an unattended start's choice for `u` ([`unreadable_choice`] with no one to ask):
/// restore the last good copy, or (no copy, or it can't be put back) set the file aside so
/// the start begins fresh. Returns the sentence the window shows once it opens.
pub fn recover_unattended(u: &Unreadable) -> std::io::Result<String> {
    let path = &u.path;
    if unreadable_choice(u, true) == UnreadableChoice::Restore {
        match restore_backup(path) {
            Ok(()) => {
                let n = u.backup_devices.unwrap_or(0);
                return Ok(format!(
                    "The settings didn't read at start, so the last good copy is back ({n} \
                     paired device(s)). The old file is kept."
                ));
            }
            Err(e) => crate::hlog!(
                "pyrovision: WARNING: couldn't put back the last good copy of the Host \
                 settings ({e}): starting with new settings"
            ),
        }
    }
    // restore_backup may have set it aside already
    if path.exists() {
        set_aside(path)?;
    }
    crate::hlog!(
        "pyrovision: WARNING: started with NEW Host settings: {} didn't read and there was no \
         usable copy; paired devices must pair again (the old file is kept)",
        path.display()
    );
    Ok(
        "The settings didn't read at start and had no good copy, so they started fresh. Pair \
         your devices again."
            .to_string(),
    )
}

/// Held while a start checks and fixes an unreadable `host.json` (Unix: an exclusive lock on
/// `host.json.lock` beside it), so two starts at once never both fix it.
#[cfg(unix)]
pub struct RecoveryLock(#[allow(dead_code)] std::fs::File);

/// Take the [`RecoveryLock`] for `path` without waiting: `None` while another start holds it.
#[cfg(unix)]
pub fn try_recovery_lock(path: &Path) -> std::io::Result<Option<RecoveryLock>> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let lock = path.with_extension("json.lock");
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(lock)?;
    // SAFETY: flock on a descriptor this function owns
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(RecoveryLock(file)));
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(e)
    }
}

/// What a change made while `host.json` is being restored answers (the window, the TV).
pub const RESTORING: &str = "Pyrovision Host's settings are being restored. Try again in a moment.";

#[derive(Debug)]
struct Restoring;

impl std::fmt::Display for Restoring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(RESTORING)
    }
}

impl std::error::Error for Restoring {}

fn restoring() -> std::io::Error {
    std::io::Error::other(Restoring)
}

/// The error is [`RESTORING`] (the change wasn't saved because of a restore).
pub fn is_restoring(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|i| i.is::<Restoring>())
}

fn parse_config(path: &Path, bytes: &[u8]) -> std::io::Result<HostConfig> {
    serde_json::from_slice::<HostConfig>(bytes).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{}: {e}", path.display()),
        )
    })
}

/// `host.json` is missing: the settings in `host.json.tmp` beside it, when they read and
/// have a host id (a save that wrote the file but never renamed it, then lost `host.json`).
/// The tmp is renamed to `host.json` first, so its bytes are never lost: a rename that
/// fails is an error (the Host doesn't start), not a new id.
fn recover_tmp(path: &Path) -> std::io::Result<Option<HostConfig>> {
    let tmp = path.with_extension("json.tmp");
    // Only "no tmp" means none: one that can't be read stops the start (a new id would
    // replace it at the first save)
    let bytes = match std::fs::read(&tmp) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(std::io::Error::new(
                e.kind(),
                format!("can't read {}: {e}", tmp.display()),
            ))
        }
    };
    match parse_config(&tmp, &bytes) {
        Ok(cfg) if !cfg.host_id.is_empty() => {
            std::fs::rename(&tmp, path).map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!(
                        "can't put {} back as {}: {e}",
                        tmp.display(),
                        path.display()
                    ),
                )
            })?;
            crate::hlog!(
                "pyrovision: WARNING: no {}: took the Host settings back from {} (host id {}, \
                 {} paired device(s))",
                path.display(),
                tmp.display(),
                cfg.host_id,
                cfg.devices.len()
            );
            Ok(Some(cfg))
        }
        Ok(_) => Ok(None),
        Err(e) => {
            crate::hlog!(
                "pyrovision: WARNING: {} beside a missing settings file doesn't read: {e}",
                tmp.display()
            );
            Ok(None)
        }
    }
}

/// [`Store::fresh_mono`] for a `fresh_since` read from disk at `now` (unix seconds) and
/// `at` (this process's clock): `at` back-dated by the wall-clock age when that is within
/// the window (a restart doesn't open a new window); none when the wall clock says the
/// window passed; `at` when the wall clock is behind the mark (it can't tell, so the
/// window runs on this process's clock).
fn loaded_mono(since: u64, now: u64, at: Instant) -> Option<Instant> {
    match now.checked_sub(since) {
        Some(age) if age >= FRESH_WINDOW_SECS => None,
        Some(age) => at.checked_sub(Duration::from_secs(age)).or(Some(at)),
        None => Some(at),
    }
}

/// Returns true if anything was filled in.
fn fill_defaults(cfg: &mut HostConfig) -> bool {
    let mut changed = false;
    if cfg.host_id.is_empty() {
        cfg.host_id = random_uuid();
        changed = true;
    }
    if cfg.host_name.is_empty() {
        cfg.host_name = hostname();
        changed = true;
    }
    if cfg.link_port == 0 {
        cfg.link_port = DEFAULT_LINK_PORT;
    }
    if cfg.profiles.is_empty() {
        cfg.profiles = default_profiles();
    }
    if cfg.screen.fps == 0 {
        cfg.screen.fps = 60;
    }
    if cfg.stream_screen.refresh_cap == 0 {
        cfg.stream_screen.refresh_cap = DEFAULT_REFRESH_CAP;
    }
    if migrate_screen(cfg) {
        changed = true;
    }
    if migrate_keep_on(cfg) {
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("pv-store-{}", random_uuid()));
        let path = dir.join("host.json");
        let store = Store::open(&path).unwrap();
        let id = store.get().host_id;
        assert_eq!(id.len(), 36);
        store
            .update(|c| {
                c.displays.insert(
                    "edid:LG:X:1".into(),
                    DisplaySettings {
                        name: Some("Big LG".into()),
                        hidden: true,
                    },
                );
                c.devices.push(PairedDevice {
                    device_id: "tv".into(),
                    device_name: "Fire TV".into(),
                    token_sha256: "ab".repeat(32),
                    paired_at: 1,
                    last_seen: 2,
                    engine_client_uuid: None,
                    client_cert_sha256: None,
                    network_test: None,
                    screen: None,
                    knows_screen: false,
                    display: None,
                    app: None,
                    last_address: None,
                    link_tls: false,
                    pair_again: false,
                });
                c.screen.width = 2560;
            })
            .unwrap();
        let again = Store::open(&path).unwrap().get();
        assert_eq!(again.host_id, id);
        assert_eq!(
            again.displays["edid:LG:X:1"].name.as_deref(),
            Some("Big LG")
        );
        assert!(again.displays["edid:LG:X:1"].hidden);
        assert_eq!(again.devices[0].device_name, "Fire TV");
        assert_eq!(again.screen.width, 2560);
        assert_eq!(again.profiles.len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tolerates_partial_files() {
        let dir = std::env::temp_dir().join(format!("pv-store-{}", random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.json");
        std::fs::write(&path, r#"{"link_port": 50000, "unknown_key": 1}"#).unwrap();
        let cfg = Store::open(&path).unwrap().get();
        assert_eq!(cfg.link_port, 50000);
        assert_eq!(cfg.screen, ScreenSettings::default());
        assert_eq!(cfg.engine, EngineSettings::default());
        // The engine's URL and login from before patch 0059 load, and do nothing
        std::fs::write(
            &path,
            r#"{"engine": {"url": "https://localhost:47990", "username": "pyro", "service": "my.service"}}"#,
        )
        .unwrap();
        let cfg = Store::open(&path).unwrap().get();
        assert_eq!(cfg.engine.service, "my.service");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A host.json with a setting this version no longer has still loads.
    #[test]
    fn a_removed_setting_is_ignored() {
        let cfg = parse_config(
            Path::new("host.json"),
            br#"{"host_name": "Den PC", "a_removed_choice": false, "screen": {"another": true}}"#,
        )
        .unwrap();
        assert_eq!(cfg.host_name, "Den PC");
    }

    /// v1.8: a device's network test is saved with it; a host.json from before has none.
    #[test]
    fn network_test_round_trip_and_old_files() {
        use crate::model::{NetworkStep, NetworkTest};
        let dir = std::env::temp_dir().join(format!("pv-store-{}", random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.json");
        std::fs::write(
            &path,
            r#"{"devices": [{"device_id": "tv", "device_name": "Fire TV", "token_sha256": "ab",
                "paired_at": 1, "last_seen": 2}]}"#,
        )
        .unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.get().devices[0].network_test, None);
        let test = NetworkTest {
            transport: "ethernet".into(),
            link_mbps: 171,
            clean_mbps: 0,
            at_least: false,
            host_limited: false,
            verdict: Some("slow_hub".into()),
            tested_at: 1_792_787_529,
            steps: vec![NetworkStep {
                offered_mbps: 200,
                outcome: "limited".into(),
                received_mbps: 170.6,
                loss_pct: 14.6,
                growth_ms: 2.1,
                received: 27_980,
                sent: 32_765,
            }],
        };
        store
            .update(|c| c.devices[0].network_test = Some(test.clone()))
            .unwrap();
        let again = Store::open(&path).unwrap().get();
        assert_eq!(again.devices[0].network_test, Some(test));
        // Devices without a result write no key
        store.update(|c| c.devices[0].network_test = None).unwrap();
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("network_test"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// §4.3: a host.json from before the virtual display default switches to it with the
    /// Windows' monitors-on default reaches a host.json from before once; "Turn off" chosen
    /// after that stays, and a new install starts with it.
    #[test]
    fn keep_on_migration() {
        let dir = std::env::temp_dir().join(format!("pv-store-{}", random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.json");
        std::fs::write(&path, r#"{"stream_screen": {"keep_monitors_on": false}}"#).unwrap();
        let store = Store::open(&path).unwrap();
        assert!(store.read(|c| c.stream_screen.keep_monitors_on && c.keep_on_migrated));
        store
            .update(|c| c.stream_screen.keep_monitors_on = false)
            .unwrap();
        assert!(
            !Store::open(&path)
                .unwrap()
                .get()
                .stream_screen
                .keep_monitors_on
        );

        let fresh = HostConfig::default();
        assert!(fresh.stream_screen.keep_monitors_on && fresh.keep_on_migrated);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// one-time notice, keeping a custom size as the PC-wide "Fixed" choice; a new install
    /// gets the default without the notice.
    #[test]
    fn screen_migration() {
        let dir = std::env::temp_dir().join(format!("pv-store-{}", random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.json");
        let policy = |json: &str| {
            std::fs::write(&path, json).unwrap();
            Store::open(&path).unwrap().get()
        };
        // The default size: the new default, with the notice
        let c =
            policy(r#"{"screen": {"width": 1920, "height": 1080, "fps": 60, "match_tv": false}}"#);
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Match);
        assert!(c.stream_screen.notice && c.screen_migrated);
        assert_eq!(c.stream_screen.refresh_cap, DEFAULT_REFRESH_CAP);
        // Saved: once dismissed it doesn't migrate (or show the notice) again
        let store = Store::open(&path).unwrap();
        store.update(|c| c.stream_screen.notice = false).unwrap();
        assert!(!Store::open(&path).unwrap().get().stream_screen.notice);
        // A custom size: kept as the PC-wide "Fixed" choice
        let c =
            policy(r#"{"screen": {"width": 2560, "height": 1440, "fps": 120, "match_tv": false}}"#);
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Fixed);
        assert_eq!(
            (c.screen.width, c.screen.height, c.screen.fps),
            (2560, 1440, 120)
        );
        assert!(c.stream_screen.notice);
        // Only the rate changed: custom too
        let c = policy(r#"{"screen": {"width": 1920, "height": 1080, "fps": 120}}"#);
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Fixed);
        // "Match TV" was on: that is the new default
        let c =
            policy(r#"{"screen": {"width": 2560, "height": 1440, "fps": 60, "match_tv": true}}"#);
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Match);
        // No screen key at all (never changed)
        let c = policy(r#"{"link_port": 47970}"#);
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Match);
        assert!(c.stream_screen.notice);
        // A new install: no notice
        std::fs::remove_file(&path).unwrap();
        let c = Store::open(&path).unwrap().get();
        assert_eq!(c.stream_screen.policy, ScreenPolicy::Match);
        assert!(!c.stream_screen.notice);
        // A device's own choice round-trips; a device without one writes no key
        let store = Store::open(&path).unwrap();
        store
            .update(|c| {
                c.devices.push(PairedDevice {
                    device_id: "tv".into(),
                    device_name: "Fire TV".into(),
                    token_sha256: "ab".into(),
                    paired_at: 1,
                    last_seen: 2,
                    engine_client_uuid: None,
                    client_cert_sha256: None,
                    network_test: None,
                    screen: Some(DeviceScreen {
                        policy: ScreenPolicy::Fixed,
                        monitor: None,
                        width: 1280,
                        height: 720,
                        fps: 60,
                    }),
                    knows_screen: false,
                    display: None,
                    app: None,
                    last_address: None,
                    link_tls: false,
                    pair_again: false,
                })
            })
            .unwrap();
        let again = Store::open(&path).unwrap().get();
        assert_eq!(again.devices[0].screen.as_ref().unwrap().width, 1280);
        store.update(|c| c.devices[0].screen = None).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v["devices"][0].get("screen").is_none());
        assert_eq!(v["stream_screen"]["policy"], "match");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
