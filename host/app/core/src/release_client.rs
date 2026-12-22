//! Host M's update client: the root probe, two origins, two channels, `update-state.json`, the
//! 2-day clock and the Health texts.
//!
//! Each check:
//!
//! 1. probes `root/K+1.json` on both origins until both answer 404 (at most 32 steps); a root
//!    that passes the N+1 rule on either origin is taken (K = K+1); two different valid roots
//!    stop everything;
//! 2. only after a complete probe, per channel it reads, fetches `<channel>.json` and its
//!    `.sig` from both origins, checks each pair alone against root K, and takes the highest
//!    `(root_version, seq)` above the stored pair (sticky per channel);
//! 3. counts the time since the last **complete** check (section 3.4) and keeps the revoked
//!    union.
//!
//! The network is behind [`Fetcher`] and time behind [`Clock`], so the tests run on fixtures.
//! No install step here (R2.29): [`Client::installable`] and
//! [`crate::release_manifest::FileCheck`] are what an installer must pass first. Wired
//! (R2.58) only into the Windows update button ([`crate::release_update`]); today's updater
//! ([`crate::update_check`]) is unchanged, and the Health lines here are not shown yet.

use crate::release_manifest::{
    self as rm, verify_manifest, Channel, Manifest, ReleaseFile, VerifiedManifest, Version,
};
use crate::release_root::{self, Chain};
#[cfg(feature = "staging")]
use crate::release_sig::staging_pin;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;

/// R2 behind the custom domain (section 4.1).
#[cfg(not(feature = "staging"))]
pub const R2_BASE: &str = "https://pkg.pyrovision.app/updates/v2/";
/// R2 behind the custom domain (section 4.1).
#[cfg(feature = "staging")]
pub const R2_BASE: &str = staging_pin(
    option_env!("PYROVISION_STAGING_R2_BASE"),
    "https://pkg.pyrovision.app/updates/v2/",
);
/// The releases repo's `updates` branch on GitHub, read raw (section 4.2).
#[cfg(not(feature = "staging"))]
pub const GITHUB_BASE: &str =
    "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-releases/updates/v2/";
/// The releases repo's `updates` branch on GitHub, read raw (section 4.2).
#[cfg(feature = "staging")]
pub const GITHUB_BASE: &str = staging_pin(
    option_env!("PYROVISION_STAGING_GITHUB_BASE"),
    "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-releases/updates/v2/",
);
/// The release list, for the freeze check only (section 4.3, unsigned). It holds the drops too,
/// so a full page: ten drops would push a public release off a short one.
#[cfg(not(feature = "staging"))]
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/Pyrovisionstreamer/pyrovision-releases/releases?per_page=100";
/// The release list, for the freeze check only (section 4.3, unsigned). It holds the drops too,
/// so a full page: ten drops would push a public release off a short one.
#[cfg(feature = "staging")]
pub const GITHUB_RELEASES_API: &str = staging_pin(
    option_env!("PYROVISION_STAGING_GITHUB_API"),
    "https://api.github.com/repos/Pyrovisionstreamer/pyrovision-releases/releases?per_page=100",
);
/// At most this many new roots per check.
pub const MAX_PROBE_STEPS: usize = 32;
/// The warning after this much time without a complete check.
pub const WARN_AFTER_S: u64 = 2 * 86_400;
/// ... and only after this much monotonic time of incomplete checks in this run or wake (G3).
pub const INCOMPLETE_FOR_S: u64 = 3600;
/// More suspended time than this between two readings means the PC slept.
pub const SLEEP_SLACK_S: u64 = 60;
/// The freeze check reads the public release list at most this often (section 4.3).
pub const FREEZE_EVERY_S: u64 = 86_400;
/// The state file, in the Host's state directory.
pub const STATE_FILE: &str = "update-state.json";
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
/// About 2 KB per asset and 15 assets per release make a full page 3 to 4 MB.
const MAX_RELEASE_LIST_BYTES: usize = 8 * 1024 * 1024;

/// The Health texts (section 3.4, 4.3, 7).
pub mod text {
    pub const TWO_ROOTS: &str =
        "Updates are stopped: the update sources serve two different signed roots.";
    pub const TWO_MANIFESTS: &str =
        "Updates are stopped: two different signed manifests with the same number.";
    pub const BEHIND: &str = "One update source is behind.";
    pub const WITHDRAWN: &str = "This version was withdrawn. Wait for the next update.";
    pub const HIDDEN: &str = "An update or a withdrawal may be hidden from this PC.";
}

// ------------------------------------------------------------------ the network

/// The two places every update file is published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    R2,
    GitHub,
}

impl Origin {
    pub const ALL: [Origin; 2] = [Origin::R2, Origin::GitHub];
}

/// The base URLs of the two origins. A production build has only [`Origins::production`], so
/// no setting can point both origins at one server; tests and staging builds may set them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origins {
    r2: String,
    github: String,
}

impl Origins {
    pub fn production() -> Self {
        Origins {
            r2: R2_BASE.into(),
            github: GITHUB_BASE.into(),
        }
    }

    /// Other base URLs (a staging bucket and repo, a test server). Not in production builds.
    #[cfg(any(test, feature = "staging"))]
    pub fn custom(r2: &str, github: &str) -> Self {
        Origins {
            r2: r2.into(),
            github: github.into(),
        }
    }

    pub fn url(&self, o: Origin, path: &str) -> String {
        match o {
            Origin::R2 => format!("{}{path}", self.r2),
            Origin::GitHub => format!("{}{path}", self.github),
        }
    }
}

/// What one GET gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// HTTP 200 and the body (at most the asked size).
    Body(Vec<u8>),
    /// Any other HTTP status (404 included).
    Status(u16),
    /// The body passed the asked size; the fetch stopped.
    TooLarge,
    /// No HTTP answer: timeout, DNS failure, TLS failure, connection reset.
    NoAnswer(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub answer: Answer,
    /// The `Date` header (Unix seconds, [`parse_http_date`]) of a valid TLS response, any status.
    pub date: Option<i64>,
}

/// One HTTPS GET of `url`, reading at most `max` bytes ([`Answer::TooLarge`] past that). The
/// real one follows today's rules (`update_check::fetch`: https only, generic User-Agent,
/// redirects within the host); see the wiring note.
pub trait Fetcher {
    fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send;
}

impl<T: Fetcher + ?Sized> Fetcher for &T {
    fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send {
        (**self).get(url, max)
    }
}

/// An HTTP `Date` header in the IMF-fixdate form (`Sun, 06 Nov 1994 08:49:37 GMT`, RFC 9110
/// section 5.6.7) as Unix seconds. Other forms give `None` (the header is then not used).
pub fn parse_http_date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 29 || &b[3..5] != b", " || &b[25..] != b" GMT" {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| s.get(8..11) == Some(m))? as i64
        + 1;
    let (d, y, h, mi, se) = (
        num(5..7)?,
        num(12..16)?,
        num(17..19)?,
        num(20..22)?,
        num(23..25)?,
    );
    let iso = format!("{y:04}-{month:02}-{d:02}T{h:02}:{mi:02}:{se:02}Z");
    if !rm::valid_date(&iso) {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let (y, m) = if month <= 2 {
        (y - 1, month + 9)
    } else {
        (y, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

// ------------------------------------------------------------------ time

/// The clocks the 2-day rule needs (section 3.4).
pub trait Clock {
    /// The PC's wall clock, Unix seconds.
    fn wall(&self) -> i64;
    /// Monotonic seconds that count time asleep (Linux `CLOCK_BOOTTIME`).
    fn boot(&self) -> u64;
    /// Monotonic seconds that do not count time asleep (Linux `CLOCK_MONOTONIC`).
    fn awake(&self) -> u64;
}

impl<T: Clock + ?Sized> Clock for &T {
    fn wall(&self) -> i64 {
        (**self).wall()
    }
    fn boot(&self) -> u64 {
        (**self).boot()
    }
    fn awake(&self) -> u64 {
        (**self).awake()
    }
}

/// The real clocks. Linux: `CLOCK_BOOTTIME` and `CLOCK_MONOTONIC` (Rust's `Instant` is
/// `CLOCK_MONOTONIC` there, which stops in suspend, so it is not used for `boot`). Windows:
/// `boot` is `GetTickCount64` and `awake` is `QueryUnbiasedInterruptTime`. Microsoft's
/// "Interrupt Time" page (learn.microsoft.com/windows/win32/sysinfo/interrupt-time, read
/// 2026-11-29): "To retrieve elapsed time that accounts for sleep or hibernation, use the
/// GetTickCount or GetTickCount64 function"; and the unbiased count "does not include time the
/// system spends in sleep or hibernation" (the QueryUnbiasedInterruptTime page). Both start at
/// zero at system start, so `boot - awake` grows only while the PC sleeps. QPC is not used:
/// its pages do not say whether it counts sleep. Not yet run on Windows (sleep test owed).
pub struct SystemClock;

#[cfg(target_os = "linux")]
fn clock_s(id: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec; both clock ids exist on every Linux the Host
    // runs on (BOOTTIME since 2.6.39).
    let rc = unsafe { libc::clock_gettime(id, &mut ts) };
    if rc == 0 {
        ts.tv_sec.max(0) as u64
    } else {
        0
    }
}

/// Milliseconds since system start, sleep and hibernation included.
#[cfg(windows)]
fn tick_s() -> u64 {
    // SAFETY: no arguments; GetTickCount64 exists since Windows Vista.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

/// 100 ns units since system start, sleep and hibernation left out.
#[cfg(windows)]
fn unbiased_s() -> u64 {
    let mut t = 0u64;
    // SAFETY: `t` is a valid, writable u64; the function exists since Windows 7.
    let ok =
        unsafe { windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime(&mut t) };
    if ok.as_bool() {
        t / 10_000_000
    } else {
        0
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn instant_s() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

impl Clock for SystemClock {
    fn wall(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
    fn boot(&self) -> u64 {
        #[cfg(target_os = "linux")]
        return clock_s(libc::CLOCK_BOOTTIME);
        #[cfg(windows)]
        return tick_s();
        #[cfg(not(any(target_os = "linux", windows)))]
        return instant_s();
    }
    fn awake(&self) -> u64 {
        #[cfg(target_os = "linux")]
        return clock_s(libc::CLOCK_MONOTONIC);
        #[cfg(windows)]
        return unbiased_s();
        #[cfg(not(any(target_os = "linux", windows)))]
        return instant_s();
    }
}

// ------------------------------------------------------------------ state

/// A key that signed something, by id and by the SHA-256 of its blob (ids may be reused by a
/// later root; the blob is the key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRef {
    pub id: String,
    pub sha256: String,
}

/// One entry of the revoked union, with the keys of the manifests that listed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedEntry {
    pub version_code: u64,
    pub version: String,
    pub date: String,
    pub keys: Vec<KeyRef>,
    /// Came from a floor or backup entry without key ids: kept whatever keys a root removes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyless: bool,
}

/// A channel's accepted manifest: its pair (the floor) and, once read, its exact bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelState {
    pub root_version: u64,
    pub seq: u64,
    /// SHA-256 of the accepted bytes.
    pub sha256: String,
    pub key: KeyRef,
    /// The accepted `release.json` and its `.sig`; `None` for a floor from the build.
    pub manifest: Option<String>,
    pub sig: Option<String>,
}

impl ChannelState {
    pub fn pair(&self) -> (u64, u64) {
        (self.root_version, self.seq)
    }
}

/// Why the last incomplete check was incomplete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub origin: String,
    pub status: String,
    pub path: String,
}

/// `update-state.json` (section 4.3, L10): the Host's own file, never `host.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// K, the newest trusted root.
    pub k: u64,
    /// Roots 2..=K (`json`, `sig`), re-checked from root 1 at every start.
    pub roots: Vec<SavedRoot>,
    pub testers: Option<ChannelState>,
    pub public: Option<ChannelState>,
    pub revoked: Vec<RevokedEntry>,
    /// Seconds since the last complete check (section 3.4).
    pub elapsed_since_complete: u64,
    /// The latest wall-clock time seen (PC clock or an origin's `Date`), Unix seconds.
    pub last_seen: Option<i64>,
    /// How long the public release list has named a newer version than the newest accepted
    /// public manifest (the freeze check).
    pub hidden_for: u64,
    pub last_problem: Option<Problem>,
}

/// Why [`UpdateState::load`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file is there but cannot be used: not valid, too large or not a regular file.
    Unusable(String),
    /// The file could not be read (a sharing lock, a permission error): it may be good.
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRoot {
    pub json: String,
    pub sig: String,
}

impl UpdateState {
    fn channel(&self, ch: Channel) -> Option<&ChannelState> {
        match ch {
            Channel::Testers => self.testers.as_ref(),
            Channel::Public => self.public.as_ref(),
        }
    }

    fn channel_mut(&mut self, ch: Channel) -> &mut Option<ChannelState> {
        match ch {
            Channel::Testers => &mut self.testers,
            Channel::Public => &mut self.public,
        }
    }

    /// Takes the higher of each value from `other` (a restored backup, the build's floors):
    /// K, the roots, each channel's pair and the revoked union never go down (L9, vector 62).
    pub fn merge_max(&mut self, other: &UpdateState) {
        if other.roots.len() > self.roots.len() {
            self.roots = other.roots.clone();
        }
        self.k = self.k.max(other.k);
        for ch in Channel::ALL {
            if let Some(o) = other.channel(ch) {
                let take = self.channel(ch).is_none_or(|s| o.pair() > s.pair());
                if take {
                    *self.channel_mut(ch) = Some(o.clone());
                }
            }
        }
        for e in &other.revoked {
            if e.keys.is_empty() || e.keyless {
                // An entry without key ids (a wrong build overlay or backup) is kept, never
                // dropped: losing a withdrawal is worse than keeping one too long.
                match self
                    .revoked
                    .iter_mut()
                    .find(|u| u.version_code == e.version_code)
                {
                    Some(u) => u.keyless = true,
                    None => self.revoked.push(RevokedEntry {
                        keyless: true,
                        ..e.clone()
                    }),
                }
            }
            for k in &e.keys {
                add_revoked(&mut self.revoked, e, k);
            }
        }
        self.elapsed_since_complete = self
            .elapsed_since_complete
            .max(other.elapsed_since_complete);
        self.last_seen = self.last_seen.max(other.last_seen);
    }

    /// Reads `update-state.json` from `dir`: `Ok(None)` when there is none (a fresh install).
    pub fn load(dir: &Path) -> Result<Option<UpdateState>, LoadError> {
        let path = dir.join(STATE_FILE);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(LoadError::Io(e.to_string())),
        };
        if !meta.is_file() || meta.len() > MAX_STATE_BYTES {
            return Err(LoadError::Unusable(format!(
                "{STATE_FILE} is not a small file"
            )));
        }
        let body = std::fs::read(&path).map_err(|e| LoadError::Io(e.to_string()))?;
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|e| LoadError::Unusable(e.to_string()))
    }

    /// [`UpdateState::load`], and when the file cannot be used (not valid, too large, not a
    /// file): renames it to `update-state.json.bad` (replacing an older one) and returns
    /// `Ok(None)` with the reason, so the Host starts as after a lost state file (section 4.3
    /// L9: from the build's floors) and the bad copy stays for a report.
    ///
    /// Any other read error (a sharing lock, a permission error) leaves the file where it is
    /// and is returned: the file may be good, so the caller must not start from the floors and
    /// must not save over it; it tries again at the next check.
    pub fn load_or_set_aside(dir: &Path) -> Result<(Option<UpdateState>, Option<String>), String> {
        match Self::load(dir) {
            Ok(s) => Ok((s, None)),
            Err(LoadError::Io(e)) => Err(format!("{STATE_FILE} could not be read ({e})")),
            Err(LoadError::Unusable(e)) => {
                let bad = dir.join(format!("{STATE_FILE}.bad"));
                let moved = std::fs::rename(dir.join(STATE_FILE), &bad);
                let why = match moved {
                    Ok(()) => format!("{STATE_FILE} unusable ({e}); kept as {STATE_FILE}.bad"),
                    Err(m) => format!("{STATE_FILE} unusable ({e}); not moved aside ({m})"),
                };
                Ok((None, Some(why)))
            }
        }
    }

    /// Writes `update-state.json` in `dir` atomically: a new `.tmp` (0600 on Unix, never through
    /// a link), synced, then renamed over the old file.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let path = dir.join(STATE_FILE);
        let tmp = dir.join(format!("{STATE_FILE}.tmp"));
        let body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        match std::fs::remove_file(&tmp) {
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
        let mut f = open.open(&tmp)?;
        f.write_all(&body)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &path)?;
        #[cfg(unix)]
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

fn add_revoked(union: &mut Vec<RevokedEntry>, e: &RevokedEntry, key: &KeyRef) {
    match union.iter_mut().find(|u| u.version_code == e.version_code) {
        Some(u) => {
            if !u.keys.iter().any(|k| k.sha256 == key.sha256) {
                u.keys.push(key.clone());
            }
        }
        None => union.push(RevokedEntry {
            keys: vec![key.clone()],
            ..e.clone()
        }),
    }
}

/// What the build carries (section 6 M13, section 4.3 L9): its own code, the channel it was
/// released on, and the floors of the newest manifests when it was built. Written by the sign
/// box's build overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildInfo {
    pub version_code: u64,
    pub channel: Channel,
    /// Per-channel floors (no manifest bytes) and the revoked list with key ids.
    pub floors: UpdateState,
}

// ------------------------------------------------------------------ the client

/// The outcome of the last check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub complete: bool,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

/// One Health line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthLine {
    pub warning: bool,
    pub text: String,
}

/// What the Host offers: a release of an accepted manifest of the channels it offers from, above
/// the installed one and not revoked ([`Client::offer_with`] says which).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub channel: Channel,
    pub version: String,
    pub version_code: u64,
    pub date: String,
    pub notes: String,
    pub page_url: String,
    pub files: Vec<ReleaseFile>,
}

#[derive(Debug, Clone, Copy)]
struct Streak {
    start_awake: u64,
    /// `boot - awake` at the start: grows when the PC sleeps.
    slept_mark: u64,
}

enum RootAnswer {
    None,
    Valid(Vec<u8>, Vec<u8>),
    Bad,
    Unknown(String),
}

enum ManifestAnswer {
    Missing,
    Valid(Box<VerifiedManifest>, Vec<u8>, Vec<u8>),
    Bad(String),
    Failed(String),
}

pub struct Client<F, C> {
    fetcher: F,
    clock: C,
    origins: Origins,
    build: BuildInfo,
    tester: bool,
    chain: Chain,
    state: UpdateState,
    accepted: BTreeMap<Channel, VerifiedManifest>,
    /// This run: the boot clock at the previous check.
    prev_boot: Option<u64>,
    streak: Option<Streak>,
    check_date: Option<i64>,
    last: CheckReport,
    /// This run: the boot clock at the last read of the public release list, and the
    /// versionCodes it listed (non-draft public versions).
    freeze_at: Option<u64>,
    freeze_codes: Vec<u64>,
}

impl<F: Fetcher, C: Clock> Client<F, C> {
    /// `chain` starts at the build's root v1 ([`release_root::embedded_chain`]); `state` is
    /// [`UpdateState::load`]'s (`None` on a fresh install or a lost file). The saved roots are
    /// re-checked from v1, the build's floors applied, the saved manifests re-checked.
    pub fn new(
        fetcher: F,
        clock: C,
        origins: Origins,
        build: BuildInfo,
        chain: Chain,
        state: Option<UpdateState>,
        tester: bool,
    ) -> Self {
        let fresh = state.is_none();
        let mut state = state.unwrap_or_default();
        let mut chain = chain;
        let mut kept = Vec::new();
        for r in &state.roots {
            if chain
                .push_next(r.json.as_bytes(), r.sig.as_bytes())
                .is_err()
            {
                break;
            }
            kept.push(r.clone());
        }
        state.roots = kept;
        state.k = chain.k();
        let floors = build.floors.clone();
        state.merge_max(&UpdateState {
            k: 0,
            roots: vec![],
            ..floors
        });
        let mut c = Client {
            fetcher,
            clock,
            origins,
            build,
            tester,
            chain,
            state,
            accepted: BTreeMap::new(),
            prev_boot: None,
            streak: None,
            check_date: None,
            freeze_at: None,
            freeze_codes: Vec::new(),
            last: CheckReport::default(),
        };
        if fresh {
            c.state.last_seen = None;
        }
        c.reverify();
        c
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    pub fn k(&self) -> u64 {
        self.chain.k()
    }

    /// The fetcher this client reads with (the installer downloads the offered file with it).
    pub fn fetcher(&self) -> &F {
        &self.fetcher
    }

    pub fn last_check(&self) -> &CheckReport {
        &self.last
    }

    pub fn accepted(&self, ch: Channel) -> Option<&VerifiedManifest> {
        self.accepted.get(&ch)
    }

    /// Tester → public or back: both pairs are kept either way.
    pub fn set_tester(&mut self, tester: bool) {
        self.tester = tester;
    }

    /// The channels offers come from: a public Host reads `public` only, a tester Host both.
    fn offer_channels(&self) -> Vec<Channel> {
        if self.tester {
            vec![Channel::Testers, Channel::Public]
        } else {
            vec![Channel::Public]
        }
    }

    /// The channels each check reads: the offer channels and always the installed build's own
    /// channel, so a drop build on a Host switched to public still sees its own withdrawal and
    /// counts that channel in the 2-day clock (G2). Nothing is offered from the extra channel.
    fn read_channels(&self) -> Vec<Channel> {
        let mut v = self.offer_channels();
        if !v.contains(&self.build.channel) {
            v.insert(0, self.build.channel);
        }
        v
    }

    /// After a start or a new root: the stored manifests against root K (a manifest whose key
    /// root K removed is no longer used, its pair stays as the floor), and the revoked union
    /// without the keys root K removed.
    fn reverify(&mut self) {
        let keys = self.chain.newest().release_keys.clone();
        let k = self.chain.k();
        self.accepted.clear();
        for ch in Channel::ALL {
            let Some(s) = self.state.channel(ch) else {
                continue;
            };
            if let (Some(m), Some(sig)) = (&s.manifest, &s.sig) {
                if let Ok(v) = verify_manifest(m.as_bytes(), sig.as_bytes(), ch, &keys, k) {
                    if v.sha256 == s.sha256 {
                        self.accepted.insert(ch, v);
                    }
                }
            }
        }
        let live: Vec<String> = keys.iter().map(rm::key_sha256).collect();
        for e in &mut self.state.revoked {
            e.keys.retain(|k| live.contains(&k.sha256));
        }
        self.state
            .revoked
            .retain(|e| e.keyless || !e.keys.is_empty());
    }

    fn revoked(&self, code: u64) -> bool {
        self.state.revoked.iter().any(|e| e.version_code == code)
    }

    async fn get(&mut self, url: &str, max: usize, origin: bool) -> Answer {
        let r = self.fetcher.get(url, max).await;
        if origin {
            if let Some(d) = r.date {
                self.check_date = Some(self.check_date.map_or(d, |c| c.max(d)));
            }
        }
        r.answer
    }

    fn problem(&self, o: Origin, status: String, path: &str) -> Problem {
        let url = self.origins.url(o, path);
        let parsed = url::Url::parse(&url).ok();
        Problem {
            origin: parsed
                .as_ref()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or(url.clone()),
            status,
            path: parsed.map(|u| u.path().to_string()).unwrap_or(url),
        }
    }

    fn status_text(a: &Answer) -> String {
        match a {
            Answer::Body(_) => "a file that does not verify".into(),
            Answer::Status(c) => format!("HTTP {c}"),
            Answer::TooLarge => "a file over the size limit".into(),
            Answer::NoAnswer(why) => format!("no answer ({why})"),
        }
    }

    /// One update check (sections 3.4 and 4.3). Returns whether it was complete.
    pub async fn check(&mut self) -> bool {
        self.check_date = None;
        let mut report = CheckReport::default();
        let mut problem = None;
        let mut complete = self.probe(&mut report, &mut problem).await;
        if complete {
            for ch in self.read_channels() {
                let ok = self.check_channel(ch, &mut report, &mut problem).await;
                complete &= ok;
            }
        }
        let hidden = self.freeze().await;
        self.advance(complete, hidden, problem);
        report.complete = complete;
        self.last = report;
        complete
    }

    async fn fetch_root(&mut self, o: Origin, n: u64) -> RootAnswer {
        let path = format!("root/{n}.json");
        let json = match self
            .get(
                &self.origins.url(o, &path),
                release_root::MAX_ROOT_BYTES,
                true,
            )
            .await
        {
            Answer::Status(404) => return RootAnswer::None,
            Answer::Body(b) => b,
            Answer::TooLarge => return RootAnswer::Bad,
            a => return RootAnswer::Unknown(Self::status_text(&a)),
        };
        let sig_url = self.origins.url(o, &format!("{path}.sig"));
        match self
            .get(&sig_url, release_root::MAX_ROOT_SIG_BYTES, true)
            .await
        {
            Answer::Body(sig) => {
                if release_root::verify_next(self.chain.newest(), &json, &sig).is_ok() {
                    RootAnswer::Valid(json, sig)
                } else {
                    RootAnswer::Bad
                }
            }
            Answer::Status(404) | Answer::TooLarge => RootAnswer::Bad,
            a => RootAnswer::Unknown(Self::status_text(&a)),
        }
    }

    /// Section 3.4 step 2: true when the probe completed (both origins 404 for K+1).
    async fn probe(&mut self, report: &mut CheckReport, problem: &mut Option<Problem>) -> bool {
        for _ in 0..MAX_PROBE_STEPS {
            let n = self.chain.k() + 1;
            let path = format!("root/{n}.json");
            let a = self.fetch_root(Origin::R2, n).await;
            let b = self.fetch_root(Origin::GitHub, n).await;
            match (&a, &b) {
                (RootAnswer::Valid(x, _), RootAnswer::Valid(y, _)) if x != y => {
                    report.warnings.push(text::TWO_ROOTS.into());
                    *problem =
                        Some(self.problem(Origin::GitHub, "a second signed root".into(), &path));
                    return false;
                }
                (RootAnswer::Valid(json, sig), _) | (_, RootAnswer::Valid(json, sig)) => {
                    if self.chain.push_next(json, sig).is_err() {
                        return false;
                    }
                    self.state.roots.push(SavedRoot {
                        json: String::from_utf8_lossy(json).into_owned(),
                        sig: String::from_utf8_lossy(sig).into_owned(),
                    });
                    self.state.k = self.chain.k();
                    self.reverify();
                }
                (RootAnswer::None, RootAnswer::None) => return true,
                _ => {
                    for (o, ans) in [(Origin::R2, &a), (Origin::GitHub, &b)] {
                        let status = match ans {
                            RootAnswer::Bad => "a file that does not verify".to_string(),
                            RootAnswer::Unknown(s) => s.clone(),
                            _ => continue,
                        };
                        let p = self.problem(o, status, &path);
                        report
                            .notes
                            .push(format!("{} answers {} for {}", p.origin, p.status, p.path));
                        *problem = Some(p);
                    }
                    return false;
                }
            }
        }
        let path = format!("root/{}.json", self.chain.k() + 1);
        *problem = Some(self.problem(
            Origin::R2,
            "more new roots than one check takes".into(),
            &path,
        ));
        false
    }

    async fn fetch_manifest(&mut self, o: Origin, ch: Channel) -> ManifestAnswer {
        let path = ch.file();
        let json = match self
            .get(&self.origins.url(o, &path), rm::MAX_MANIFEST_BYTES, true)
            .await
        {
            Answer::Status(404) => return ManifestAnswer::Missing,
            Answer::Body(b) => b,
            a @ Answer::TooLarge => return ManifestAnswer::Bad(Self::status_text(&a)),
            a => return ManifestAnswer::Failed(Self::status_text(&a)),
        };
        let sig_url = self.origins.url(o, &format!("{path}.sig"));
        let sig = match self.get(&sig_url, rm::MAX_SIG_BYTES, true).await {
            Answer::Body(s) => s,
            Answer::Status(404) | Answer::TooLarge => {
                return ManifestAnswer::Bad("a file that does not verify".into())
            }
            a => return ManifestAnswer::Failed(Self::status_text(&a)),
        };
        let keys = &self.chain.newest().release_keys;
        match verify_manifest(&json, &sig, ch, keys, self.chain.k()) {
            Ok(v) => ManifestAnswer::Valid(Box::new(v), json, sig),
            Err(e) => ManifestAnswer::Bad(format!("a file that does not verify ({e})")),
        }
    }

    /// Section 4.3 for one channel: true when this channel's part of the check is complete.
    async fn check_channel(
        &mut self,
        ch: Channel,
        report: &mut CheckReport,
        problem: &mut Option<Problem>,
    ) -> bool {
        let stored = self.state.channel(ch).cloned();
        let answers = [
            (Origin::R2, self.fetch_manifest(Origin::R2, ch).await),
            (
                Origin::GitHub,
                self.fetch_manifest(Origin::GitHub, ch).await,
            ),
        ];
        let valid: Vec<(Origin, &VerifiedManifest, &Vec<u8>, &Vec<u8>)> = answers
            .iter()
            .filter_map(|(o, a)| match a {
                ManifestAnswer::Valid(v, j, s) => Some((*o, &**v, j, s)),
                _ => None,
            })
            .collect();
        // Two different signed manifests with the same pair (on the two origins, or one
        // against the stored one): neither is used.
        let same_pair_conflict = |v: &VerifiedManifest| {
            valid
                .iter()
                .any(|(_, w, _, _)| w.manifest.pair() == v.manifest.pair() && w.sha256 != v.sha256)
                || stored
                    .as_ref()
                    .is_some_and(|s| s.pair() == v.manifest.pair() && s.sha256 != v.sha256)
        };
        let mut ok = [false, false];
        let mut conflict = false;
        let mut order = valid.clone();
        order.sort_by_key(|w| std::cmp::Reverse(w.1.manifest.pair()));
        let mut taken: Option<(VerifiedManifest, Vec<u8>, Vec<u8>)> = None;
        for (o, v, j, s) in &order {
            if same_pair_conflict(v) {
                conflict = true;
                continue;
            }
            let cmp = stored
                .as_ref()
                .map_or(Ordering::Greater, |st| v.manifest.pair().cmp(&st.pair()));
            if cmp == Ordering::Less {
                continue; // a lower pair (rollback): refused
            }
            ok[*o as usize] = true;
            if taken.is_none() {
                taken = Some(((*v).clone(), (*j).clone(), (*s).clone()));
            }
        }
        if conflict {
            report.warnings.push(text::TWO_MANIFESTS.into());
        }
        if valid.len() == 2 && valid[0].1.manifest.pair() != valid[1].1.manifest.pair() {
            report.notes.push(text::BEHIND.into());
        }
        if let Some((v, j, s)) = taken {
            let fills = stored
                .as_ref()
                .is_none_or(|st| v.manifest.pair() > st.pair() || st.manifest.is_none());
            if fills {
                self.accept(ch, v, &j, &s);
            }
        }
        if ok == [true, true] {
            return true;
        }
        // F1: a channel never published (404 on both, nothing stored or built in) is complete,
        // except the channel this build was released on (G2).
        let both_missing = answers
            .iter()
            .all(|(_, a)| matches!(a, ManifestAnswer::Missing));
        if both_missing && stored.is_none() && ch != self.build.channel {
            return true;
        }
        for (o, a) in &answers {
            if ok[*o as usize] {
                continue;
            }
            let status = match a {
                ManifestAnswer::Missing => "HTTP 404".to_string(),
                ManifestAnswer::Bad(e) | ManifestAnswer::Failed(e) => e.clone(),
                ManifestAnswer::Valid(..) => "an older or conflicting manifest".to_string(),
            };
            let p = self.problem(*o, status, &ch.file());
            report
                .notes
                .push(format!("{} answers {} for {}", p.origin, p.status, p.path));
            *problem = Some(p);
        }
        false
    }

    fn accept(&mut self, ch: Channel, v: VerifiedManifest, json: &[u8], sig: &[u8]) {
        let key = KeyRef {
            id: v.key_id.clone(),
            sha256: v.key_sha256.clone(),
        };
        for r in &v.manifest.revoked {
            let e = RevokedEntry {
                version_code: r.version_code,
                version: r.version.clone(),
                date: r.date.clone(),
                keys: vec![],
                keyless: false,
            };
            add_revoked(&mut self.state.revoked, &e, &key);
        }
        *self.state.channel_mut(ch) = Some(ChannelState {
            root_version: v.manifest.root_version,
            seq: v.manifest.seq,
            sha256: v.sha256.clone(),
            key,
            manifest: Some(String::from_utf8_lossy(json).into_owned()),
            sig: Some(String::from_utf8_lossy(sig).into_owned()),
        });
        self.accepted.insert(ch, v);
    }

    /// The freeze check (M6): `Some(true)` when the public release list names a version above
    /// the newest accepted public manifest that is not revoked; `None` when there is nothing to
    /// compare with (no accepted public manifest; `hidden_for` is then reset) or the list cannot
    /// be read. The list is read once a day in a run; the checks between compare with the codes
    /// it gave.
    async fn freeze(&mut self) -> Option<bool> {
        let Some(newest) = self
            .accepted
            .get(&Channel::Public)
            .map(|m| m.manifest.version_code)
        else {
            // Nothing to compare with (a root change dropped the stored public manifest): an
            // old count must not keep the note up.
            self.state.hidden_for = 0;
            return None;
        };
        let boot = self.clock.boot();
        if self
            .freeze_at
            .is_none_or(|t| boot.saturating_sub(t) >= FREEZE_EVERY_S)
        {
            self.freeze_codes = self.read_release_list().await?;
            self.freeze_at = Some(boot);
        }
        Some(
            self.freeze_codes
                .iter()
                .any(|&c| c > newest && !self.revoked(c)),
        )
    }

    /// The non-draft public versionCodes of the GitHub release list. A page over the size limit is
    /// asked for again with the 30 newest, which fit even at 64 files each.
    async fn read_release_list(&mut self) -> Option<Vec<u64>> {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
            #[serde(default)]
            draft: bool,
        }
        let mut answer = self
            .get(GITHUB_RELEASES_API, MAX_RELEASE_LIST_BYTES, false)
            .await;
        if answer == Answer::TooLarge {
            let shorter = GITHUB_RELEASES_API.replace("per_page=100", "per_page=30");
            answer = self.get(&shorter, MAX_RELEASE_LIST_BYTES, false).await;
        }
        let Answer::Body(body) = answer else {
            return None;
        };
        let list: Vec<Release> = serde_json::from_slice(&body).ok()?;
        Some(
            list.iter()
                .filter(|r| !r.draft)
                .filter_map(|r| Version::parse(r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name)))
                .filter(|v| v.drop.is_none())
                .map(|v| v.code())
                .collect(),
        )
    }

    /// The 2-day clock (section 3.4, F2, G3, G4).
    fn advance(&mut self, complete: bool, hidden: Option<bool>, problem: Option<Problem>) {
        let wall = self.clock.wall();
        let now = self.check_date.map_or(wall, |d| d.max(wall));
        let (boot, awake) = (self.clock.boot(), self.clock.awake());
        let delta = match (self.prev_boot, self.state.last_seen) {
            (Some(prev), _) => boot.saturating_sub(prev),
            (None, Some(seen)) => now.saturating_sub(seen).max(0) as u64,
            (None, None) => 0, // a fresh install: the clock starts here (L-c)
        };
        self.prev_boot = Some(boot);
        self.state.elapsed_since_complete = self.state.elapsed_since_complete.saturating_add(delta);
        match hidden {
            Some(true) => self.state.hidden_for = self.state.hidden_for.saturating_add(delta),
            Some(false) => self.state.hidden_for = 0,
            None => {}
        }
        self.state.last_seen = Some(self.state.last_seen.map_or(now, |s| s.max(now)));
        if complete {
            self.state.elapsed_since_complete = 0;
            self.state.last_seen = Some(now);
            self.state.last_problem = None;
            self.streak = None;
        } else {
            let mark = boot.saturating_sub(awake);
            let restart = self
                .streak
                .is_none_or(|s| mark.saturating_sub(s.slept_mark) > SLEEP_SLACK_S);
            if restart {
                self.streak = Some(Streak {
                    start_awake: awake,
                    slept_mark: mark,
                });
            }
            if problem.is_some() {
                self.state.last_problem = problem;
            }
        }
    }

    /// The "Updates are blocked" warning (section 3.4), when due now.
    pub fn blocked_warning(&self) -> Option<String> {
        let (boot, awake) = (self.clock.boot(), self.clock.awake());
        let elapsed = self
            .state
            .elapsed_since_complete
            .saturating_add(self.prev_boot.map_or(0, |p| boot.saturating_sub(p)));
        let s = self.streak?;
        let slept = boot.saturating_sub(awake).saturating_sub(s.slept_mark) > SLEEP_SLACK_S;
        if slept
            || awake.saturating_sub(s.start_awake) < INCOMPLETE_FOR_S
            || elapsed <= WARN_AFTER_S
        {
            return None;
        }
        let p = self.state.last_problem.as_ref()?;
        Some(format!(
            "Updates are blocked: {} answers {} for {}. Withdrawals may be hidden.",
            p.origin, p.status, p.path
        ))
    }

    fn newest_accepted(&self, wanted: impl Fn(&[ReleaseFile]) -> bool) -> Option<&Manifest> {
        self.offer_channels()
            .into_iter()
            .filter_map(|ch| self.accepted.get(&ch))
            .map(|v| &v.manifest)
            .filter(|m| !self.revoked(m.version_code) && wanted(&m.files))
            .max_by_key(|m| m.version_code)
    }

    /// The newest release to offer, whatever its files (sections 4.3 and 6).
    pub fn offer(&self) -> Option<Offer> {
        self.offer_with(|_| true)
    }

    /// The newest release to offer whose files are `wanted`: a newer release on the other
    /// channel without a file for this platform must not hide the one that has it. `wanted`
    /// only narrows the choice: every pair, withdrawal and freeze check counts all manifests.
    pub fn offer_with(&self, wanted: impl Fn(&[ReleaseFile]) -> bool) -> Option<Offer> {
        let m = self.newest_accepted(wanted)?;
        (m.version_code > self.build.version_code).then(|| Offer {
            channel: m.channel,
            version: m.version.clone(),
            version_code: m.version_code,
            date: m.date.clone(),
            notes: m.notes.clone(),
            page_url: m.page_url.clone(),
            files: m.files.clone(),
        })
    }

    /// The `files[]` entry a file must match before anything installs it (M7, vector 49): one
    /// of an accepted manifest of a channel this Host offers from, with this name and SHA-256,
    /// a known `kind`, and a `versionCode` above the installed one and not revoked (no
    /// downgrade). The bytes must then pass [`crate::release_manifest::FileCheck`].
    pub fn installable(&self, name: &str, sha256: &str) -> Option<&ReleaseFile> {
        self.offer_channels()
            .into_iter()
            .filter_map(|ch| self.accepted.get(&ch))
            .filter(|v| {
                v.manifest.version_code > self.build.version_code
                    && !self.revoked(v.manifest.version_code)
            })
            .find_map(|v| {
                v.manifest
                    .files
                    .iter()
                    .find(|f| f.name == name && f.sha256 == sha256 && f.kind_is_known())
            })
    }

    /// The Health lines (warnings first).
    pub fn health(&self) -> Vec<HealthLine> {
        let mut out = Vec::new();
        let warn = |t: &str| HealthLine {
            warning: true,
            text: t.to_string(),
        };
        let note = |t: &str| HealthLine {
            warning: false,
            text: t.to_string(),
        };
        out.extend(self.last.warnings.iter().map(|w| warn(w)));
        if let Some(b) = self.blocked_warning() {
            out.push(warn(&b));
        }
        if self.revoked(self.build.version_code) {
            out.push(warn(text::WITHDRAWN));
        }
        out.extend(self.last.notes.iter().map(|n| note(n)));
        if self.state.hidden_for > WARN_AFTER_S {
            out.push(note(text::HIDDEN));
        }
        if let Some(m) = self.newest_accepted(|_| true) {
            out.push(note(&format!("newest release {}", &m.date[..10])));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    //! The design's client vectors (`release-json.md` section 9) on fixtures: a fake network
    //! ([`Fake`]), fake clocks ([`FakeClock`]) and the test root chain
    //! (`release_root::testroots`: release keys Y1 = seed 1, Y2 = seed 2).

    use super::*;
    use crate::release_manifest::tests as mt;
    use crate::release_root::testroots::{self, sign, Signer::*, TestRoot};
    use crate::release_sig::testkit::sign_release;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    const DAY: u64 = 86_400;
    const HOUR: u64 = 3600;
    /// 2026-12-10T00:00:00Z
    const T0: i64 = 1_796_860_800;

    #[derive(Default)]
    struct Fake {
        map: RefCell<HashMap<String, Answer>>,
        /// Answers by URL prefix, before `map` (a blocked origin or path).
        over: RefCell<Vec<(String, Answer)>>,
        log: RefCell<Vec<String>>,
        /// The `Date` header of every answer.
        date: Cell<Option<i64>>,
    }

    impl Fetcher for Fake {
        fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send {
            self.log.borrow_mut().push(url.to_string());
            let over = self.over.borrow();
            let mut answer = over
                .iter()
                .find(|(p, _)| url.starts_with(p.as_str()))
                .map(|(_, a)| a.clone())
                .or_else(|| self.map.borrow().get(url).cloned())
                .unwrap_or(Answer::Status(404));
            if matches!(&answer, Answer::Body(b) if b.len() > max) {
                answer = Answer::TooLarge;
            }
            std::future::ready(Response {
                answer,
                date: self.date.get(),
            })
        }
    }

    fn url(o: Origin, path: &str) -> String {
        Origins::production().url(o, path)
    }

    impl Fake {
        fn serve(&self, o: Origin, path: &str, body: &[u8]) {
            self.map
                .borrow_mut()
                .insert(url(o, path), Answer::Body(body.to_vec()));
        }
        fn block(&self, prefix: String, a: Answer) {
            self.over.borrow_mut().push((prefix, a));
        }
        fn unblock(&self) {
            self.over.borrow_mut().clear();
        }
        fn asked(&self, needle: &str) -> bool {
            self.log.borrow().iter().any(|u| u.contains(needle))
        }
    }

    struct FakeClock {
        wall: Cell<i64>,
        boot: Cell<u64>,
        awake: Cell<u64>,
    }

    impl Clock for FakeClock {
        fn wall(&self) -> i64 {
            self.wall.get()
        }
        fn boot(&self) -> u64 {
            self.boot.get()
        }
        fn awake(&self) -> u64 {
            self.awake.get()
        }
    }

    impl FakeClock {
        /// Time passes with the PC on.
        fn run(&self, s: u64) {
            self.wall.set(self.wall.get() + s as i64);
            self.boot.set(self.boot.get() + s);
            self.awake.set(self.awake.get() + s);
        }
        /// The PC sleeps.
        fn sleep(&self, s: u64) {
            self.wall.set(self.wall.get() + s as i64);
            self.boot.set(self.boot.get() + s);
        }
        /// The PC is off for `s`, then boots (monotonic clocks start again).
        fn off(&self, s: u64) {
            self.wall.set(self.wall.get() + s as i64);
            self.boot.set(5);
            self.awake.set(5);
        }
    }

    struct Env {
        f: Fake,
        c: FakeClock,
    }

    fn env() -> Env {
        Env {
            f: Fake::default(),
            c: FakeClock {
                wall: Cell::new(T0),
                boot: Cell::new(100),
                awake: Cell::new(100),
            },
        }
    }

    fn build(version: &str, channel: Channel) -> BuildInfo {
        BuildInfo {
            version_code: Version::parse(version).unwrap().code(),
            channel,
            floors: UpdateState::default(),
        }
    }

    type C<'a> = Client<&'a Fake, &'a FakeClock>;

    fn client<'a>(e: &'a Env, b: BuildInfo, state: Option<UpdateState>, tester: bool) -> C<'a> {
        Client::new(
            &e.f,
            &e.c,
            Origins::production(),
            b,
            testroots::chain(),
            state,
            tester,
        )
    }

    /// A tester Host on 0.2.4 (a drop build).
    fn tester(e: &Env) -> C<'_> {
        client(e, build("0.2.4", Channel::Testers), None, true)
    }

    /// A public Host on 0.2.4.
    fn public_host(e: &Env) -> C<'_> {
        client(e, build("0.2.4", Channel::Public), None, false)
    }

    fn run<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    /// A manifest of `ch` for `version`, from the section 1 examples.
    fn manifest(ch: Channel, version: &str, seq: u64, rv: u64, revoked: &[&str]) -> Vec<u8> {
        let (base, base_version) = match ch {
            Channel::Testers => (mt::fixture("drop.json"), "0.2.5-e01"),
            Channel::Public => (mt::fixture("public.json"), "0.2.5"),
        };
        let text = base.replace(base_version, version);
        let mut v: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&text).unwrap();
        v.insert(
            "versionCode".into(),
            Version::parse(version).unwrap().code().into(),
        );
        v.insert("seq".into(), seq.into());
        v.insert("root_version".into(), rv.into());
        let rev: Vec<serde_json::Value> = revoked
            .iter()
            .map(|r| {
                serde_json::json!({"versionCode": Version::parse(r).unwrap().code(),
                    "version": r, "date": "2026-12-11T00:00:00Z"})
            })
            .collect();
        v.insert("revoked".into(), rev.into());
        mt::write(&v)
    }

    fn put(e: &Env, o: Origin, ch: Channel, bytes: &[u8], seed: u8) {
        e.f.serve(o, &ch.file(), bytes);
        e.f.serve(
            o,
            &format!("{}.sig", ch.file()),
            sign_release(seed, bytes).as_bytes(),
        );
    }

    fn put_both(e: &Env, ch: Channel, bytes: &[u8], seed: u8) {
        for o in Origin::ALL {
            put(e, o, ch, bytes, seed);
        }
    }

    fn pair(c: &C<'_>, ch: Channel) -> Option<(u64, u64)> {
        c.state().channel(ch).map(ChannelState::pair)
    }

    fn offered(c: &C<'_>) -> Option<String> {
        c.offer().map(|o| o.version)
    }

    fn warnings(c: &C<'_>) -> Vec<String> {
        c.health()
            .into_iter()
            .filter(|l| l.warning)
            .map(|l| l.text)
            .collect()
    }

    fn notes(c: &C<'_>) -> Vec<String> {
        c.health()
            .into_iter()
            .filter(|l| !l.warning)
            .map(|l| l.text)
            .collect()
    }

    fn blocked(c: &C<'_>) -> Option<String> {
        c.blocked_warning()
    }

    /// Root `n` (same keys as v1 unless `r` says otherwise) on both origins.
    fn put_root(e: &Env, r: &TestRoot, origins: &[Origin]) {
        let j = r.json();
        let s = sign(&j, &[Cold(30), Hw(31)]);
        for o in origins {
            e.f.serve(*o, &format!("root/{}.json", r.version), j.as_bytes());
            e.f.serve(*o, &format!("root/{}.json.sig", r.version), s.as_bytes());
        }
    }

    fn github() -> String {
        GITHUB_BASE.to_string()
    }

    fn r2() -> String {
        R2_BASE.to_string()
    }

    // ---------------------------------------------------------------- basics

    #[test]
    fn a_complete_check_accepts_and_offers() {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        assert!(run(c.check()));
        assert_eq!(pair(&c, Channel::Testers), Some((1, 3)));
        assert_eq!(c.accepted(Channel::Testers).unwrap().key_id, "Y1");
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e01"));
        assert!(warnings(&c).is_empty());
        assert!(notes(&c).contains(&"newest release 2026-12-10".to_string()));
    }

    #[test]
    fn http_date_header() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(parse_http_date("Thu, 10 Dec 2026 00:00:00 GMT"), Some(T0));
        assert_eq!(parse_http_date("Thu, 29 Feb 2029 00:00:00 GMT"), None);
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), None);
    }

    #[test]
    fn state_file_round_trip_and_restart() {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &["0.2.4-e01"]),
            1,
        );
        put_root(&e, &TestRoot::v(2), &Origin::ALL);
        let mut c = tester(&e);
        assert!(run(c.check()));
        assert_eq!(c.k(), 2);
        // In the build's target folder, not the system temp folder.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/pv-test-state")
            .join(std::process::id().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(UpdateState::load(&dir), Ok(None));
        c.state().save(&dir).unwrap();
        c.state().save(&dir).unwrap();
        let loaded = UpdateState::load(&dir).unwrap().unwrap();
        assert_eq!(&loaded, c.state());
        assert!(!dir.join(format!("{STATE_FILE}.tmp")).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(STATE_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A restart re-checks the saved roots and the saved manifest from v1.
        let c2 = client(
            &e,
            build("0.2.4", Channel::Testers),
            Some(loaded.clone()),
            true,
        );
        assert_eq!(c2.k(), 2);
        assert_eq!(offered(&c2).as_deref(), Some("0.2.5-e01"));
        // A tampered saved root is dropped (K then comes back through the probe).
        let mut bad = loaded;
        bad.roots[0].json.push(' ');
        let c3 = client(&e, build("0.2.4", Channel::Testers), Some(bad), true);
        assert_eq!(c3.k(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------------------------------------------------------- vectors 22-34

    #[test]
    fn v22_seq_rollback_refused_per_channel() {
        let e = env();
        let mut c = tester(&e);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 6, 1, &[]),
            1,
        );
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.5", 6, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 6)));
        assert_eq!(pair(&c, Channel::Public), Some((1, 6)));
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e03", 5, 1, &[]),
            1,
        );
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.6", 5, 1, &[]),
            1,
        );
        assert!(!run(c.check()));
        assert_eq!(pair(&c, Channel::Testers), Some((1, 6)));
        assert_eq!(pair(&c, Channel::Public), Some((1, 6)));
        assert_eq!(
            c.accepted(Channel::Testers).unwrap().manifest.version,
            "0.2.5-e02"
        );
        assert_eq!(
            c.accepted(Channel::Public).unwrap().manifest.version,
            "0.2.5"
        );
    }

    #[test]
    fn v23_same_pair_different_bytes_conflict() {
        let e = env();
        let mut c = tester(&e);
        let first = manifest(Channel::Testers, "0.2.5-e02", 6, 1, &[]);
        put_both(&e, Channel::Testers, &first, 1);
        run(c.check());
        let other = manifest(Channel::Testers, "0.2.5-e03", 6, 1, &[]);
        put_both(&e, Channel::Testers, &other, 1);
        assert!(!run(c.check()));
        assert!(warnings(&c).contains(&text::TWO_MANIFESTS.to_string()));
        assert_eq!(
            c.accepted(Channel::Testers).unwrap().manifest.version,
            "0.2.5-e02"
        );
        // Two different manifests with the same new pair on the two origins: neither.
        let e = env();
        let mut c = tester(&e);
        put(&e, Origin::R2, Channel::Testers, &first, 1);
        put(&e, Origin::GitHub, Channel::Testers, &other, 1);
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), None);
        assert!(warnings(&c).contains(&text::TWO_MANIFESTS.to_string()));
    }

    #[test]
    fn v24_lower_root_version_refused() {
        let e = env();
        put_root(&e, &TestRoot::v(2), &Origin::ALL);
        let mut c = tester(&e);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 1, 2, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((2, 1)));
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 99, 1, &[]),
            1,
        );
        assert!(!run(c.check()));
        assert_eq!(pair(&c, Channel::Testers), Some((2, 1)));
    }

    #[test]
    fn v25_channel_swap_refused() {
        let e = env();
        let mut c = tester(&e);
        // A testers manifest at public.json, a public one at testers.json.
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
            1,
        );
        assert!(!run(c.check()));
        assert_eq!(pair(&c, Channel::Testers), None);
        assert_eq!(pair(&c, Channel::Public), None);
        assert!(notes(&c).iter().any(|n| n.contains("does not verify")));
    }

    #[test]
    fn v28_revoked_not_offered_installed_revoked_warns() {
        let e = env();
        let mut c = client(&e, build("0.2.5-e02", Channel::Testers), None, true);
        put_both(
            &e,
            Channel::Testers,
            &manifest(
                Channel::Testers,
                "0.2.5-e03",
                4,
                1,
                &["0.2.5-e02", "0.2.5-e03"],
            ),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 4)));
        assert_eq!(offered(&c), None);
        assert!(warnings(&c).contains(&text::WITHDRAWN.to_string()));
    }

    #[test]
    fn v29_revoked_in_testers_only_blocks_the_public_offer() {
        let e = env();
        let mut c = tester(&e);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &["0.2.6"]),
            1,
        );
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.6", 3, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Public), Some((1, 3)));
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e01"));
    }

    #[test]
    fn v33_origins_disagree() {
        let e = env();
        let mut c = tester(&e);
        put(
            &e,
            Origin::R2,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 7, 1, &[]),
            1,
        );
        put(
            &e,
            Origin::GitHub,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 6, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 7)));
        assert!(notes(&c).contains(&text::BEHIND.to_string()));
        // R2 bad signature, GitHub good: GitHub used, a note.
        let e = env();
        let mut c = tester(&e);
        let m = manifest(Channel::Testers, "0.2.5-e02", 7, 1, &[]);
        put(&e, Origin::GitHub, Channel::Testers, &m, 1);
        put(&e, Origin::R2, Channel::Testers, &m, 9);
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 7)));
        assert!(notes(&c)
            .iter()
            .any(|n| n.starts_with("pkg.pyrovision.app answers a file that does not verify")));
        assert!(warnings(&c).is_empty());
    }

    #[test]
    fn v34_lower_code_than_installed_not_offered() {
        let e = env();
        let mut c = client(&e, build("0.2.5", Channel::Public), None, true);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 30, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 30)));
        assert_eq!(offered(&c), None);
    }

    // ---------------------------------------------------------------- vectors 38-49

    fn v2_without_y1() -> TestRoot {
        TestRoot {
            release: vec![("Y2", 2)],
            ..TestRoot::v(2)
        }
    }

    #[test]
    fn v38_probe_first_then_the_removed_key_is_refused() {
        for origins in [&Origin::ALL[..], &[Origin::R2][..]] {
            let e = env();
            put_root(&e, &v2_without_y1(), origins);
            put_both(
                &e,
                Channel::Testers,
                &manifest(Channel::Testers, "0.2.6-e01", 1_000_000, 1, &[]),
                1,
            );
            let mut c = tester(&e);
            run(c.check());
            assert_eq!(c.k(), 2);
            assert_eq!(pair(&c, Channel::Testers), None);
        }
    }

    #[test]
    fn v39_probe_outcomes() {
        // Origin A 404, origin B timeout; then B a captive portal page: nothing accepted, K
        // and the offer kept.
        for b in [
            Answer::NoAnswer("timeout".into()),
            Answer::Body(b"<html>login</html>".to_vec()),
        ] {
            let e = env();
            put_both(
                &e,
                Channel::Testers,
                &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
                1,
            );
            let mut c = tester(&e);
            assert!(run(c.check()));
            put_both(
                &e,
                Channel::Testers,
                &manifest(Channel::Testers, "0.2.5-e02", 4, 1, &[]),
                1,
            );
            e.f.block(url(Origin::GitHub, "root/"), b);
            assert!(!run(c.check()));
            assert_eq!((c.k(), pair(&c, Channel::Testers)), (1, Some((1, 3))));
            assert_eq!(offered(&c).as_deref(), Some("0.2.5-e01"));
        }
        // Two different valid root 2s: both refused, a warning, K kept.
        let e = env();
        put_root(&e, &TestRoot::v(2), &[Origin::R2]);
        put_root(&e, &v2_without_y1(), &[Origin::GitHub]);
        let mut c = tester(&e);
        assert!(!run(c.check()));
        assert_eq!(c.k(), 1);
        assert!(warnings(&c).contains(&text::TWO_ROOTS.to_string()));
        // root_version K+1 in a manifest after a complete probe: refused.
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 2, &[]),
            1,
        );
        let mut c = tester(&e);
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), None);
        // 40 new roots: 32 this check (no manifest), the rest the next.
        let e = env();
        for n in 2..=41 {
            put_root(&e, &TestRoot::v(n), &Origin::ALL);
        }
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        assert!(!run(c.check()));
        assert_eq!((c.k(), pair(&c, Channel::Testers)), (33, None));
        assert!(!e.f.asked("testers.json"));
        assert!(run(c.check()));
        assert_eq!((c.k(), pair(&c, Channel::Testers)), (41, Some((1, 3))));
        // Origin B 403 for 3 days: the warning names it; 1 day: nothing.
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(github(), Answer::Status(403));
        e.c.run(DAY);
        run(c.check());
        e.c.run(HOUR);
        assert_eq!(blocked(&c), None);
        e.c.run(2 * DAY);
        run(c.check());
        let w = blocked(&c).unwrap();
        assert!(
            w.starts_with("Updates are blocked: raw.githubusercontent.com answers HTTP 403 for "),
            "{w}"
        );
        assert!(
            w.ends_with("root/2.json. Withdrawals may be hidden."),
            "{w}"
        );
        // Fresh install, origin B 403 from the first check: 1 day nothing, 3 days the warning.
        let e = env();
        e.f.block(github(), Answer::Status(403));
        let mut c = tester(&e);
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 0);
        e.c.run(DAY);
        run(c.check());
        assert_eq!(blocked(&c), None);
        e.c.run(2 * DAY);
        run(c.check());
        assert!(blocked(&c)
            .unwrap()
            .contains("raw.githubusercontent.com answers HTTP 403"));
    }

    #[test]
    fn v40_recovery_after_a_stolen_key() {
        let e = env();
        let max = (1u64 << 53) - 1;
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", max, 1, &["0.2.4-e09"]),
            1,
        );
        let mut c = tester(&e);
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, max)));
        assert_eq!(c.state().revoked.len(), 1);
        put_root(&e, &v2_without_y1(), &Origin::ALL);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 4, 2, &[]),
            2,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((2, 4)));
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e02"));
        assert!(c.state().revoked.is_empty(), "the Y1-only entry is dropped");
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e03", max, 1, &[]),
            2,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((2, 4)));
    }

    #[test]
    fn v47_no_manifest_read_while_the_probe_is_incomplete() {
        let e = env();
        e.f.block(
            url(Origin::GitHub, "root/"),
            Answer::NoAnswer("timeout".into()),
        );
        for o in Origin::ALL {
            e.f.serve(o, "testers.json", b"{ not json");
            e.f.serve(o, "testers.json.sig", b"junk");
        }
        let mut c = tester(&e);
        let before = crate::release_manifest::PARSE_CALLS.with(|n| n.get());
        assert!(!run(c.check()));
        assert_eq!(
            crate::release_manifest::PARSE_CALLS.with(|n| n.get()),
            before
        );
        assert!(!e.f.asked("testers.json"));
        assert!(!e.f.asked("public.json"));
    }

    #[test]
    fn v48_freeze_check() {
        let list = br#"[{"tag_name": "v0.2.6", "draft": false}, {"tag_name": "v0.2.5"}]"#;
        for (revoked, expect) in [(&[][..], true), (&["0.2.6"][..], false)] {
            let e = env();
            e.f.map
                .borrow_mut()
                .insert(GITHUB_RELEASES_API.into(), Answer::Body(list.to_vec()));
            put_both(
                &e,
                Channel::Public,
                &manifest(Channel::Public, "0.2.5", 3, 1, revoked),
                1,
            );
            let mut c = public_host(&e);
            run(c.check());
            e.c.run(DAY);
            run(c.check());
            assert!(!notes(&c).contains(&text::HIDDEN.to_string()));
            e.c.run(2 * DAY);
            run(c.check());
            assert_eq!(notes(&c).contains(&text::HIDDEN.to_string()), expect);
            // The list is read once a day: three reads for checks at 0, 1 and 3 days, none
            // for a check one hour later.
            let reads = || {
                e.f.log
                    .borrow()
                    .iter()
                    .filter(|u| u.as_str() == GITHUB_RELEASES_API)
                    .count()
            };
            assert_eq!(reads(), 3);
            e.c.run(HOUR);
            run(c.check());
            assert_eq!(reads(), 3);
            // 0.2.6 published: the list no longer names a newer version, the note clears.
            put_both(
                &e,
                Channel::Public,
                &manifest(Channel::Public, "0.2.6", 4, 1, revoked),
                1,
            );
            run(c.check());
            assert_eq!(c.state().hidden_for, 0);
            assert!(!notes(&c).contains(&text::HIDDEN.to_string()));
        }
        // No accepted public manifest (a tester Host before the first public one): the list
        // is not read and nothing is hidden, whatever it names.
        let e = env_ok();
        e.f.map
            .borrow_mut()
            .insert(GITHUB_RELEASES_API.into(), Answer::Body(list.to_vec()));
        let mut c = tester(&e);
        for _ in 0..4 {
            run(c.check());
            e.c.run(DAY);
        }
        assert!(!e.f.asked("api.github.com"));
        assert_eq!(c.state().hidden_for, 0);
    }

    /// A release list as GitHub writes it: `drops` drops above one public release, each with
    /// `assets` files of about 2 KB of JSON.
    fn release_list(drops: usize, assets: usize) -> Vec<u8> {
        let entry = |tag: String| {
            let files: Vec<_> = (0..assets)
                .map(|i| serde_json::json!({"name": format!("file-{i}"), "uploader": "x".repeat(2000)}))
                .collect();
            serde_json::json!({"tag_name": tag, "draft": false, "assets": files})
        };
        let mut list: Vec<_> = (1..=drops)
            .rev()
            .map(|n| entry(format!("drop-0.2.7-e{n:02}")))
            .collect();
        list.push(entry("v0.2.6".into()));
        serde_json::to_vec(&list).unwrap()
    }

    #[test]
    fn freeze_check_sees_a_public_release_behind_many_drops() {
        assert!(GITHUB_RELEASES_API.ends_with("?per_page=100"));
        let shorter = GITHUB_RELEASES_API.replace("per_page=100", "per_page=30");
        let full = release_list(99, 15);
        assert!(full.len() > 2 * 1024 * 1024 && full.len() < MAX_RELEASE_LIST_BYTES);
        let over = release_list(99, 64);
        assert!(over.len() > MAX_RELEASE_LIST_BYTES);
        let short = release_list(29, 64);
        assert!(short.len() < MAX_RELEASE_LIST_BYTES);
        for (page, shorter_page, asked) in [(full, None, false), (over.clone(), Some(short), true)]
        {
            let e = env();
            let serve = |u: &str, b: Vec<u8>| {
                e.f.map.borrow_mut().insert(u.into(), Answer::Body(b));
            };
            serve(GITHUB_RELEASES_API, page);
            if let Some(b) = shorter_page {
                serve(&shorter, b);
            }
            put_both(
                &e,
                Channel::Public,
                &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
                1,
            );
            let mut c = public_host(&e);
            run(c.check());
            for _ in 0..3 {
                e.c.run(DAY);
                run(c.check());
            }
            assert!(notes(&c).contains(&text::HIDDEN.to_string()));
            assert_eq!(e.f.asked(&shorter), asked);
        }
        // Both pages over the limit: the list counts as unread, no note.
        let e = env();
        for u in [GITHUB_RELEASES_API, &shorter] {
            e.f.map
                .borrow_mut()
                .insert(u.into(), Answer::Body(over.clone()));
        }
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
            1,
        );
        let mut c = public_host(&e);
        for _ in 0..4 {
            run(c.check());
            e.c.run(DAY);
        }
        assert_eq!(c.state().hidden_for, 0);
    }

    #[test]
    fn v49_only_listed_unrevoked_files_install() {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        run(c.check());
        let m = c.accepted(Channel::Testers).unwrap().manifest.clone();
        let arch = m.files.iter().find(|f| f.kind == "arch-pkg").unwrap();
        assert_eq!(c.installable(&arch.name, &arch.sha256), Some(arch));
        assert_eq!(
            c.installable("pyrovision-0.2.5e01-2-x86_64.pkg.tar.zst", &arch.sha256),
            None
        );
        assert_eq!(c.installable(&arch.name, &"0".repeat(64)), None);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 4, 1, &["0.2.5-e01"]),
            1,
        );
        run(c.check());
        assert_eq!(c.installable(&arch.name, &arch.sha256), None);
    }

    #[test]
    fn r2_29_the_offered_msi_is_the_one_to_install() {
        use crate::release_install::msi_to_install;
        let e = env();
        let mut c = tester(&e);
        run(c.check());
        assert!(msi_to_install(&c).is_err(), "nothing offered yet");
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        run(c.check());
        let m = c.accepted(Channel::Testers).unwrap().manifest.clone();
        let msi = m.files.iter().find(|f| f.kind == "msi").unwrap();
        assert_eq!(msi_to_install(&c), Ok(msi.clone()));
        // Withdrawn: nothing to install.
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 4, 1, &["0.2.5-e01"]),
            1,
        );
        run(c.check());
        assert!(msi_to_install(&c).is_err());
    }

    /// A release for Linux and TV only: a Windows Host takes the manifest and its `seq`, warns
    /// about nothing and offers no installer; the next release with an MSI is offered.
    #[test]
    fn a_release_without_windows_files_is_quiet_on_windows() {
        use crate::release_install::msi_to_install;
        use crate::release_update::offered_msi;
        let e = env();
        let mut c = tester(&e);
        let linux_tv = mt::fixture("drop-linux-tv.json");
        put_both(&e, Channel::Testers, linux_tv.as_bytes(), 1);
        for _ in 0..4 {
            run(c.check());
            assert_eq!(pair(&c, Channel::Testers), Some((1, 3)));
            assert_eq!(offered_msi(&c), None);
            assert!(msi_to_install(&c).is_err());
            assert_eq!(warnings(&c), Vec::<String>::new());
            e.c.run(DAY);
        }
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 4, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(
            offered_msi(&c).map(|(_, v)| v).as_deref(),
            Some("0.2.5-e02")
        );
        assert!(msi_to_install(&c).is_ok());
    }

    /// Vector 76: a newer drop without a Windows file does not hide the public release's MSI,
    /// and the drop's `seq` and withdrawals still count.
    #[test]
    fn v76_a_newer_release_without_an_msi_does_not_hide_an_older_msi() {
        use crate::release_install::msi_to_install;
        use crate::release_update::{offered_msi, plan};
        let code = |v: &str| crate::release_manifest::Version::parse(v).unwrap().code();
        let msi = |c: &C<'_>| offered_msi(c).map(|(_, v)| v);
        let linux_tv = |version: &str, seq: u64, revoked: &[&str]| {
            let mut v: serde_json::Value =
                serde_json::from_slice(&manifest(Channel::Testers, version, seq, 1, revoked))
                    .unwrap();
            v["files"]
                .as_array_mut()
                .unwrap()
                .retain(|f| f["platform"] != "windows-x64");
            mt::write(v.as_object().unwrap())
        };
        let public = manifest(Channel::Public, "0.2.5", 7, 1, &[]);
        // (revoked by the drop, installed withdrawn, what Windows is offered)
        for (revoked, withdrawn, want) in [
            (&[][..], false, Some("0.2.5")),
            (&["0.2.4"][..], true, Some("0.2.5")),
            (&["0.2.5"][..], false, None),
        ] {
            let e = env();
            let mut c = tester(&e);
            put_both(&e, Channel::Public, &public, 1);
            run(c.check());
            assert_eq!(msi(&c).as_deref(), Some("0.2.5"));
            put_both(&e, Channel::Testers, &linux_tv("0.2.6-e01", 9, revoked), 1);
            run(c.check());
            assert_eq!(
                offered(&c).as_deref(),
                Some("0.2.6-e01"),
                "the newest of all"
            );
            assert_eq!(msi(&c).as_deref(), want, "{revoked:?}");
            assert_eq!(msi_to_install(&c).is_ok(), want.is_some());
            assert_eq!(plan(&c, code("0.2.5")).is_ok(), want.is_some());
            assert!(plan(&c, code("0.2.6-e01")).is_err());
            assert_eq!(
                warnings(&c).contains(&text::WITHDRAWN.to_string()),
                withdrawn
            );
            // The drop's pair is the floor: an older drop with an MSI is refused.
            assert_eq!(pair(&c, Channel::Testers), Some((1, 9)));
            put_both(
                &e,
                Channel::Testers,
                &manifest(Channel::Testers, "0.2.6-e02", 8, 1, &[]),
                1,
            );
            run(c.check());
            assert_eq!(pair(&c, Channel::Testers), Some((1, 9)));
            assert_eq!(msi(&c).as_deref(), want);
        }
        // Never at or below the installed version.
        for installed in ["0.2.5", "0.2.6-e01"] {
            let e = env();
            let mut c = client(&e, build(installed, Channel::Testers), None, true);
            put_both(&e, Channel::Public, &public, 1);
            put_both(&e, Channel::Testers, &linux_tv("0.2.6-e01", 9, &[]), 1);
            run(c.check());
            assert_eq!(msi(&c), None, "{installed}");
            assert!(msi_to_install(&c).is_err());
        }
    }

    // ---------------------------------------------------------------- vectors 54-64

    #[test]
    fn v54_new_json_with_old_sig_on_one_origin() {
        let e = env();
        let old = manifest(Channel::Testers, "0.2.5-e01", 6, 1, &[]);
        let new = manifest(Channel::Testers, "0.2.5-e02", 7, 1, &[]);
        let mut c = tester(&e);
        put_both(&e, Channel::Testers, &old, 1);
        run(c.check());
        put(&e, Origin::GitHub, Channel::Testers, &new, 1);
        e.f.serve(Origin::R2, "testers.json", &new); // the .sig is still old's
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 7)));
        assert!(notes(&c)
            .iter()
            .any(|n| n.starts_with("pkg.pyrovision.app answers")));
        assert!(warnings(&c).is_empty());
    }

    #[test]
    fn v55_installed_equal_offered_no_offer() {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 3, 1, &[]),
            1,
        );
        let mut c = client(&e, build("0.2.5-e02", Channel::Testers), None, true);
        run(c.check());
        assert_eq!(offered(&c), None);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e03", 4, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e03"));
    }

    #[test]
    fn v58_fetch_urls_are_the_v2_paths() {
        assert_eq!(R2_BASE, "https://pkg.pyrovision.app/updates/v2/");
        assert_eq!(
            GITHUB_BASE,
            "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-releases/updates/v2/"
        );
        let e = env();
        let mut c = tester(&e);
        run(c.check());
        let log = e.f.log.borrow();
        for u in log.iter() {
            assert!(
                u.starts_with(R2_BASE) || u.starts_with(GITHUB_BASE) || u == GITHUB_RELEASES_API,
                "{u}"
            );
        }
        for want in [
            "https://pkg.pyrovision.app/updates/v2/root/2.json",
            "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-releases/updates/v2/root/2.json",
            "https://pkg.pyrovision.app/updates/v2/testers.json",
            "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-releases/updates/v2/public.json",
        ] {
            assert!(log.iter().any(|u| u == want), "{want}");
        }
    }

    #[test]
    fn v62_floors_from_the_build_and_restore_never_lowers() {
        let e = env();
        let m10 = manifest(Channel::Testers, "0.2.5-e01", 10, 1, &[]);
        let sha = rm::hex(&<sha2::Sha256 as sha2::Digest>::digest(&m10));
        let key = KeyRef {
            id: "Y1".into(),
            sha256: rm::key_sha256(&testroots::chain().newest().release_keys[0]),
        };
        let mut b = build("0.2.5-e01", Channel::Testers);
        b.floors.testers = Some(ChannelState {
            root_version: 1,
            seq: 10,
            sha256: sha,
            key: key.clone(),
            manifest: None,
            sig: None,
        });
        b.floors.revoked = vec![RevokedEntry {
            version_code: 20409,
            version: "0.2.4-e09".into(),
            date: "2026-12-01T00:00:00Z".into(),
            keys: vec![key],
            keyless: false,
        }];
        // First run, no state file: an older manifest is refused.
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 9, 1, &[]),
            1,
        );
        let mut c = client(&e, b.clone(), None, true);
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 10)));
        assert!(c.accepted(Channel::Testers).is_none());
        assert_eq!(c.state().revoked.len(), 1);
        // The manifest of the floor itself: taken, nothing offered at the installed code.
        put_both(&e, Channel::Testers, &m10, 1);
        assert!(run(c.check()));
        assert!(c.accepted(Channel::Testers).is_some());
        assert_eq!(offered(&c), None);
        // A newer state, then a restore from an older backup: nothing goes down.
        put_root(&e, &TestRoot::v(2), &Origin::ALL);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 1, 2, &["0.2.4-e08"]),
            1,
        );
        run(c.check());
        let newer = c.state().clone();
        let mut restored = UpdateState::default();
        restored.merge_max(&newer);
        let older = UpdateState {
            k: 1,
            roots: vec![],
            testers: b.floors.testers.clone(),
            ..UpdateState::default()
        };
        restored.merge_max(&older);
        assert_eq!(restored.k, 2);
        assert_eq!(
            restored.testers.as_ref().map(ChannelState::pair),
            Some((2, 1))
        );
        assert_eq!(restored.revoked.len(), 2);
        let c2 = client(&e, b, Some(restored), true);
        assert_eq!(c2.k(), 2);
        assert_eq!(pair(&c2, Channel::Testers), Some((2, 1)));
    }

    #[test]
    fn v63_switching_channels_keeps_both_pairs() {
        let e = env();
        let mut c = tester(&e);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 5, 1, &[]),
            1,
        );
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.4", 20, 1, &[]),
            1,
        );
        run(c.check());
        // Public has the higher seq but the lower code: the drop is offered.
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e01"));
        c.set_tester(false);
        run(c.check());
        assert_eq!(
            offered(&c),
            None,
            "a public Host offers public releases only"
        );
        assert_eq!(pair(&c, Channel::Testers), Some((1, 5)));
        c.set_tester(true);
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 4, 1, &[]),
            1,
        );
        run(c.check());
        assert_eq!(pair(&c, Channel::Testers), Some((1, 5)));
        assert_eq!(offered(&c).as_deref(), Some("0.2.5-e01"));
    }

    #[test]
    fn v64_clock_does_not_change_acceptance() {
        for wall in [0, 4_102_444_800] {
            let e = env();
            e.c.wall.set(wall);
            put_both(
                &e,
                Channel::Testers,
                &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
                1,
            );
            let mut c = tester(&e);
            assert!(run(c.check()));
            assert_eq!(pair(&c, Channel::Testers), Some((1, 3)));
        }
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 40, &[]),
            1,
        );
        let mut c = tester(&e);
        run(c.check());
        assert_eq!((c.k(), pair(&c, Channel::Testers)), (1, None));
    }

    // ---------------------------------------------------------------- vectors 68-75

    fn public_ok(e: &Env) -> C<'_> {
        put_both(
            e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
            1,
        );
        let mut c = public_host(e);
        assert!(run(c.check()));
        c
    }

    #[test]
    fn v68_unreadable_manifest() {
        // Origin B public.json 403: 1 day the note only, 3 days the warning.
        let e = env();
        let mut c = public_ok(&e);
        e.f.block(url(Origin::GitHub, "public.json"), Answer::Status(403));
        e.c.run(DAY);
        assert!(!run(c.check()));
        e.c.run(HOUR);
        assert!(notes(&c)
            .iter()
            .any(|n| n.starts_with("raw.githubusercontent.com answers HTTP 403 for ")));
        assert_eq!(blocked(&c), None);
        e.c.run(2 * DAY);
        run(c.check());
        let w = blocked(&c).unwrap();
        assert!(w.contains("raw.githubusercontent.com answers HTTP 403 for /Pyrovisionstreamer/pyrovision-releases/updates/v2/public.json"), "{w}");
        // Both origins time out for 3 days: the warning.
        let e = env();
        let mut c = public_ok(&e);
        e.f.block(
            url(Origin::GitHub, "public.json"),
            Answer::NoAnswer("timeout".into()),
        );
        e.f.block(
            url(Origin::R2, "public.json"),
            Answer::NoAnswer("timeout".into()),
        );
        e.c.run(DAY);
        run(c.check());
        e.c.run(2 * DAY);
        run(c.check());
        assert!(blocked(&c).is_some());
        assert_eq!(pair(&c, Channel::Public), Some((1, 3)), "stored kept");
        // B serves the stored bytes, A a higher valid pair: complete.
        let e = env();
        let mut c = public_ok(&e);
        put(
            &e,
            Origin::R2,
            Channel::Public,
            &manifest(Channel::Public, "0.2.6", 4, 1, &[]),
            1,
        );
        assert!(run(c.check()));
        assert_eq!(pair(&c, Channel::Public), Some((1, 4)));
        // Tester Host: public fine, testers.json 5xx on A for 3 days: the warning.
        let e = env();
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
            1,
        );
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(url(Origin::R2, "testers.json"), Answer::Status(503));
        e.c.run(3 * DAY);
        run(c.check());
        e.c.run(HOUR);
        assert!(blocked(&c)
            .unwrap()
            .contains("pkg.pyrovision.app answers HTTP 503 for /updates/v2/testers.json"));
        // N-1: B 403, A a higher valid pair: taken, a note, not complete; 3 days: the warning.
        let e = env();
        let mut c = public_ok(&e);
        e.f.block(url(Origin::GitHub, "public.json"), Answer::Status(403));
        put(
            &e,
            Origin::R2,
            Channel::Public,
            &manifest(Channel::Public, "0.2.6", 4, 1, &[]),
            1,
        );
        assert!(!run(c.check()));
        assert_eq!(pair(&c, Channel::Public), Some((1, 4)));
        assert!(notes(&c).iter().any(|n| n.contains("HTTP 403")));
        e.c.run(3 * DAY);
        run(c.check());
        e.c.run(HOUR);
        assert!(blocked(&c).is_some());
    }

    #[test]
    fn v69_a_channel_never_published() {
        // Tester Host, no public pair stored or built in, public 404 on both: complete.
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut c = tester(&e);
        assert!(run(c.check()));
        // The same with a stored public pair: not complete, the warning after 2 days.
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.5", 3, 1, &[]),
            1,
        );
        assert!(run(c.check()));
        e.f.map
            .borrow_mut()
            .retain(|u, _| !u.contains("public.json"));
        e.c.run(DAY);
        assert!(!run(c.check()));
        e.c.run(DAY + 2 * HOUR);
        run(c.check());
        assert!(blocked(&c).unwrap().contains("HTTP 404"));
        // The same with an embedded public pair.
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        let mut b = build("0.2.4", Channel::Testers);
        b.floors.public = Some(ChannelState {
            root_version: 1,
            seq: 1,
            sha256: "0".repeat(64),
            key: KeyRef {
                id: "Y1".into(),
                sha256: "0".repeat(64),
            },
            manifest: None,
            sig: None,
        });
        let mut c = client(&e, b, None, true);
        assert!(!run(c.check()));
    }

    #[test]
    fn v70_the_two_day_count() {
        // Restarted every day, running 2 h each day, origin B 403: the warning on day 3.
        let e = env();
        e.f.block(github(), Answer::Status(403));
        let mut state = None;
        for day in 0..3 {
            let mut c = tester_with(&e, state.take());
            run(c.check());
            e.c.run(HOUR + 60);
            assert_eq!(blocked(&c).is_some(), day == 2, "day {day}");
            e.c.run(HOUR);
            state = Some(c.state().clone());
            e.c.off(22 * HOUR - 60);
        }
        // Fresh install, the first check accepts nothing: elapsed 0 and last_seen stored.
        let e = env();
        e.f.block(github(), Answer::Status(403));
        let mut c = tester(&e);
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 0);
        assert_eq!(c.state().last_seen, Some(T0));
        // Dual boot: the clock 5 h ahead, a complete check, then back 5 h, one incomplete
        // check: no warning, and no time counted backwards.
        let e = env_ok();
        e.c.wall.set(T0 + 5 * 3600);
        let mut c = tester(&e);
        assert!(run(c.check()));
        let s = c.state().clone();
        e.c.off(0);
        e.c.wall.set(T0 + 600);
        e.f.block(github(), Answer::Status(403));
        let mut c = tester_with(&e, Some(s));
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 0);
        assert_eq!(c.state().last_seen, Some(T0 + 5 * 3600));
        e.c.run(2 * HOUR);
        assert_eq!(blocked(&c), None);
        // NTP steps the clock back 10 min during an incomplete check: no warning.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(github(), Answer::Status(403));
        e.c.run(HOUR);
        e.c.wall.set(e.c.wall.get() - 600);
        run(c.check());
        e.c.run(2 * HOUR);
        assert_eq!(blocked(&c), None);
        // The clock set back 1 year while the Host runs: the warning after 2 days of uptime.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(github(), Answer::Status(403));
        e.c.wall.set(e.c.wall.get() - 365 * DAY as i64);
        for _ in 0..4 {
            e.c.run(12 * HOUR);
            run(c.check());
        }
        assert_eq!(blocked(&c), None);
        e.c.run(2 * HOUR);
        assert!(blocked(&c).is_some());
        // Dead CMOS battery: the clock says 2000 and TLS fails; NTP then fixes it: only real
        // time counts.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        let s = c.state().clone();
        e.c.off(HOUR);
        e.c.wall.set(946_684_800);
        e.f.block(r2(), Answer::NoAnswer("TLS".into()));
        e.f.block(github(), Answer::NoAnswer("TLS".into()));
        let mut c = tester_with(&e, Some(s));
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 0);
        e.c.run(600);
        e.c.wall.set(T0 + 2 * 3600);
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 600);
        e.c.run(2 * HOUR);
        assert_eq!(blocked(&c), None);
        // Asleep 3 days with origin B blocked: the warning 1 h after the wake.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(github(), Answer::Status(403));
        e.c.run(10);
        run(c.check());
        e.c.sleep(3 * DAY);
        run(c.check());
        assert_eq!(blocked(&c), None);
        e.c.run(30 * 60);
        assert_eq!(blocked(&c), None);
        e.c.run(30 * 60);
        assert!(blocked(&c).is_some());
        // G3, a wake: 2 h of incomplete checks (the streak is over 1 h), then asleep 3 days.
        // Right after the wake, before and after the first check, no warning: the sleep
        // starts a new streak. The warning 1 h after the wake.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        e.f.block(github(), Answer::Status(403));
        e.c.run(10);
        run(c.check());
        e.c.run(2 * HOUR);
        run(c.check());
        e.c.sleep(3 * DAY);
        assert_eq!(blocked(&c), None, "woken, no check yet");
        run(c.check());
        assert_eq!(blocked(&c), None, "woken, one check");
        e.c.run(30 * 60);
        run(c.check());
        assert_eq!(blocked(&c), None);
        e.c.run(30 * 60);
        assert!(blocked(&c).is_some());
    }

    /// An environment with a testers manifest on both origins (a tester build's checks can
    /// be complete).
    fn env_ok() -> Env {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e01", 3, 1, &[]),
            1,
        );
        e
    }

    fn tester_with(e: &Env, state: Option<UpdateState>) -> C<'_> {
        client(e, build("0.2.4", Channel::Testers), state, true)
    }

    #[test]
    fn v74_own_channel_404_is_never_complete() {
        let e = env();
        let mut c = client(&e, build("0.2.5", Channel::Public), None, false);
        assert!(!run(c.check()));
        e.c.run(2 * DAY);
        run(c.check());
        assert_eq!(blocked(&c), None, "exactly 2 days is not over 2 days");
        let e = env();
        let mut c = client(&e, build("0.2.5", Channel::Public), None, false);
        run(c.check());
        e.c.run(2 * DAY + HOUR);
        let w = blocked(&c).unwrap();
        assert!(
            w.contains("answers HTTP 404 for ")
                && w.ends_with("public.json. Withdrawals may be hidden."),
            "{w}"
        );
    }

    #[test]
    fn v75_offline_first_check_and_a_clock_held_back() {
        // Off 3 days; the first check at start is offline, a complete one 2 minutes later.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        let s = c.state().clone();
        e.c.off(3 * DAY);
        e.f.block(r2(), Answer::NoAnswer("offline".into()));
        e.f.block(github(), Answer::NoAnswer("offline".into()));
        let mut c = tester_with(&e, Some(s));
        assert!(!run(c.check()));
        assert_eq!(blocked(&c), None);
        e.c.run(120);
        e.f.unblock();
        assert!(run(c.check()));
        assert_eq!(blocked(&c), None);
        // The PC clock held 1 year behind, off 3 days, origin B blocked, origin A's Date
        // header current: the 3 days count; the warning after 1 h of incomplete checks.
        let e = env_ok();
        let mut c = tester(&e);
        assert!(run(c.check()));
        let s = c.state().clone();
        e.c.off(3 * DAY);
        let real = e.c.wall.get();
        e.c.wall.set(real - 365 * DAY as i64);
        e.f.date.set(Some(real));
        e.f.block(github(), Answer::Status(403));
        let mut c = tester_with(&e, Some(s));
        run(c.check());
        assert_eq!(c.state().elapsed_since_complete, 3 * DAY);
        assert_eq!(blocked(&c), None);
        e.c.run(HOUR);
        assert!(blocked(&c).is_some());
    }

    // ---------------------------------------------------------------- review fixes

    /// A drop build on a Host set to public still reads `testers` (its own channel): it sees
    /// its own withdrawal, and nothing is offered from `testers`.
    #[test]
    fn drop_build_on_public_setting_sees_its_withdrawal() {
        let e = env();
        put_both(
            &e,
            Channel::Testers,
            &manifest(Channel::Testers, "0.2.5-e02", 4, 1, &["0.2.5-e01"]),
            1,
        );
        put_both(
            &e,
            Channel::Public,
            &manifest(Channel::Public, "0.2.4", 1, 1, &[]),
            1,
        );
        let mut c = client(&e, build("0.2.5-e01", Channel::Testers), None, false);
        assert!(run(c.check()));
        assert!(warnings(&c).contains(&text::WITHDRAWN.to_string()));
        assert_eq!(offered(&c), None);
        // Its own channel blocked on one origin: not complete, so the 2-day clock runs.
        e.f.block(format!("{}testers", github()), Answer::Status(403));
        assert!(!run(c.check()));
    }

    /// `installable` approves only files of a version above the installed one, of a known kind.
    #[test]
    fn installable_refuses_downgrade_and_unknown_kind() {
        let e = env();
        let mut v: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&manifest(Channel::Public, "0.2.5", 1, 1, &[])).unwrap();
        v["files"][0]["kind"] = "not-a-known-kind".into();
        put_both(&e, Channel::Public, &mt::write(&v), 1);
        // Installed 0.2.6-e01: 0.2.5 is a downgrade.
        let mut c = client(&e, build("0.2.6-e01", Channel::Testers), None, true);
        run(c.check());
        let m = c.accepted(Channel::Public).unwrap().manifest.clone();
        for f in &m.files {
            assert_eq!(c.installable(&f.name, &f.sha256), None, "{}", f.name);
        }
        // Installed 0.2.4: the known kinds install, the unknown one does not.
        let mut c = client(&e, build("0.2.4", Channel::Public), None, false);
        run(c.check());
        assert!(!m.files[0].kind_is_known());
        assert_eq!(c.installable(&m.files[0].name, &m.files[0].sha256), None);
        let f = m.files.iter().find(|f| f.kind_is_known()).unwrap();
        assert_eq!(c.installable(&f.name, &f.sha256), Some(f));
    }

    /// A floor or backup entry without key ids is kept, even after a root removes every key.
    #[test]
    fn keyless_floor_withdrawal_is_kept() {
        let mut s = UpdateState::default();
        s.merge_max(&UpdateState {
            revoked: vec![RevokedEntry {
                version_code: 20409,
                version: "0.2.4-e09".into(),
                date: "2026-12-01T00:00:00Z".into(),
                keys: vec![],
                keyless: false,
            }],
            ..UpdateState::default()
        });
        assert!(s.revoked[0].keyless);
        let e = env();
        let mut b = build("0.2.4", Channel::Testers);
        b.floors = s;
        let c = client(&e, b, None, true);
        assert!(c.state().revoked.iter().any(|r| r.version_code == 20409));
        let json = serde_json::to_string(c.state()).unwrap();
        let back: UpdateState = serde_json::from_str(&json).unwrap();
        assert!(back.revoked[0].keyless);
    }

    /// An unusable state file is set aside as `.bad`; the Host starts from the floors.
    #[test]
    fn bad_state_file_set_aside() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/pv-test-state-bad")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(STATE_FILE), b"{ not json").unwrap();
        let (s, why) = UpdateState::load_or_set_aside(&dir).unwrap();
        assert!(s.is_none());
        assert!(why.unwrap().contains(".bad"));
        assert!(!dir.join(STATE_FILE).exists());
        assert!(dir.join(format!("{STATE_FILE}.bad")).exists());
        let (s, why) = UpdateState::load_or_set_aside(&dir).unwrap();
        assert!(s.is_none() && why.is_none());
        // Not a regular file: set aside too.
        std::fs::remove_file(dir.join(format!("{STATE_FILE}.bad"))).unwrap();
        std::fs::create_dir(dir.join(STATE_FILE)).unwrap();
        let (s, why) = UpdateState::load_or_set_aside(&dir).unwrap();
        assert!(s.is_none() && why.unwrap().contains(".bad"));
        assert!(!dir.join(STATE_FILE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A good state file that cannot be read for an I/O reason (here a permission error; on
    /// Windows also a sharing lock) stays where it is and the error goes to the caller.
    #[cfg(unix)]
    #[test]
    fn unreadable_state_file_stays() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/pv-test-state-io")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = UpdateState {
            k: 3,
            ..UpdateState::default()
        };
        good.save(&dir).unwrap();
        let path = dir.join(STATE_FILE);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&path).is_ok() {
            // Run as root: the permission bits do not stop the read.
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert!(matches!(UpdateState::load(&dir), Err(LoadError::Io(_))));
        let err = UpdateState::load_or_set_aside(&dir).unwrap_err();
        assert!(err.contains("could not be read"));
        assert!(path.exists());
        assert!(!dir.join(format!("{STATE_FILE}.bad")).exists());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            UpdateState::load_or_set_aside(&dir).unwrap(),
            (Some(good), None)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An old freeze count with no accepted public manifest (a root change dropped it) is
    /// cleared at the next check: no HIDDEN note stays.
    #[test]
    fn hidden_for_cleared_without_public_manifest() {
        let e = env_ok();
        let s = UpdateState {
            hidden_for: 10 * DAY,
            ..UpdateState::default()
        };
        let mut c = tester_with(&e, Some(s));
        run(c.check());
        assert_eq!(c.state().hidden_for, 0);
        assert!(!notes(&c).contains(&text::HIDDEN.to_string()));
    }

    /// A corrupt elapsed count near the top of u64 does not overflow.
    #[test]
    fn huge_elapsed_does_not_overflow() {
        let e = env();
        e.f.block(github(), Answer::Status(403));
        let s = UpdateState {
            elapsed_since_complete: u64::MAX - 1,
            ..UpdateState::default()
        };
        let mut c = tester_with(&e, Some(s));
        run(c.check());
        e.c.run(2 * HOUR);
        run(c.check());
        e.c.run(2 * HOUR);
        assert!(blocked(&c).is_some());
    }
}
