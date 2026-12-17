//! Automatic update checks (on by default, decided 2026-11-01).
//!
//! On by default, off in Settings › Updates. A check is **a plain read of a public version
//! file**: two HTTPS GETs, `manifest.json` and its detached signature `manifest.json.minisig`
//! (the manifest's URL + ".minisig"), with no cookies, no query, no identifiers and a fixed
//! generic User-Agent ([`USER_AGENT`]); the file's host learns only the PC's IP address and
//! the time. The comparison with what is installed happens here, on the PC; nothing about
//! the PC is sent.
//!
//! The signature (minisign, made with `minisign -S` by the release tooling) covers
//! the manifest's exact bytes. The Host verifies it against the public key built into it
//! ([`PUBLIC_KEY`]) with the `minisign-verify` crate and ignores a manifest that is unsigned
//! or badly signed (a log line and a Health line, nothing in the user's way). While the key
//! is a placeholder (a build without one; the tests), automatic checks only report "update signing key not set" in Health.
//!
//! Binaries stay where the release page is (the testers' private GitHub releases for now):
//! the Host shows "Version X is available" with the notes and opens the page in the browser;
//! the downloaded packages then go through the local install ([`crate::updates`]), which
//! checks each file's sha256 against the manifest when it lists the file.

use crate::pkgver::{product_version, release_is_newer, PackageManager, SystemPackage};
use crate::updates::vercmp;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

/// Where the manifest is published (a public repository).
pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/Pyrovisionstreamer/pyrovision-updates/main/manifest.json";

/// Debug builds only (tests and development against a local server): another manifest URL.
/// Release builds always use [`MANIFEST_URL`].
pub const MANIFEST_URL_ENV: &str = "PYROVISION_UPDATE_MANIFEST_URL";

/// The update signing key's public half (minisign format: the base64 line of the project's
/// `pyrovision-update.pub`, key id 72BEFDDD605748D7, made 2026-11-01). Only manifests this
/// key signed are used.
pub const PUBLIC_KEY: &str = "RWTXSFdg3f2+cgw47dOQ95G41/2gvWZ4yPZWqXUOG4wQ4zxBZ1x8Xh7+";

/// A key that isn't set (a build without one, and the tests' default Host): such a Host
/// never fetches anything and Health says "update signing key not set".
pub const KEY_PLACEHOLDER: &str = "PLACEHOLDER-update-signing-key-not-set";

/// The only identifying header a check sends. Generic on purpose: no version (the Host
/// compares versions itself) and no OS, so every Host looks the same to the file's host.
/// Not empty, because some CDNs refuse requests without one.
pub const USER_AGENT: &str = "Pyrovision-Host";

/// A manifest is a few kilobytes; anything much larger is not one.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// A minisign signature file is about 300 bytes.
pub const MAX_SIGNATURE_BYTES: usize = 4 * 1024;

/// The detached signature's URL: the manifest's + ".minisig".
pub fn signature_url(manifest_url: &str) -> String {
    format!("{manifest_url}.minisig")
}
/// The format this Host reads. A manifest with a higher schema is refused (it would say
/// what changed; such a Host is updated by hand once).
pub const SCHEMA: u32 = 1;
pub const NOTES_MAX: usize = 2000;
/// Automatic checks: at most one a day, plus one at start.
pub const DAY_S: u64 = 86_400;
/// A Host started again within this long of its last check skips the start check (a crash
/// loop or a quick restart doesn't fetch again).
pub const STARTUP_SKIP_S: u64 = 3600;
/// While a stream runs a due check waits; it looks again this often.
pub const STREAMING_RETRY_S: u64 = 60;

/// The key is still the placeholder (or empty): no automatic checks.
pub fn key_is_set(key: &str) -> bool {
    let k = key.trim();
    !k.is_empty() && !k.starts_with("PLACEHOLDER")
}

/// The manifest URL of this build: the env override in debug builds, else the constant.
pub fn manifest_url() -> String {
    if cfg!(debug_assertions) {
        if let Ok(u) = std::env::var(MANIFEST_URL_ENV) {
            if !u.trim().is_empty() {
                return u.trim().to_string();
            }
        }
    }
    MANIFEST_URL.to_string()
}

// ------------------------------------------------------------------ the manifest

/// One file of a release, as published on the release page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseFile {
    pub name: String,
    /// Lowercase hex.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// A direct download, for public builds later ("download automatically"); absent while
    /// binaries are private (the tester downloads from `page_url`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
}

/// The Arch package (one package, one version). The manifest has
/// two fields, both that version, because Hosts from before the one package require them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinuxRelease {
    /// The package version, e.g. `2:0.2.0-1`.
    pub engine: String,
    /// The same.
    pub host: String,
    #[serde(default)]
    pub files: Vec<ReleaseFile>,
}

/// The Windows Host installer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsRelease {
    /// The Host's version (SemVer, as in tauri.conf.json), e.g. `0.1.1` or `0.2.0-rc.1`.
    pub version: String,
    #[serde(default)]
    pub files: Vec<ReleaseFile>,
}

/// The TV app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TvRelease {
    #[serde(rename = "versionCode")]
    pub version_code: u64,
    #[serde(rename = "versionName")]
    pub version_name: String,
    /// The TV's own notes, when they differ from the release's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default)]
    pub files: Vec<ReleaseFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    /// The product version shown to the user ("Version 0.1.0.e16 is available").
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    /// Short release notes, plain text.
    #[serde(default)]
    pub notes: String,
    /// The release page (https), where the tester downloads.
    pub page_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<LinuxRelease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsRelease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tv: Option<TvRelease>,
}

/// Where a release page may be (`page_url`): the testers' GitHub releases.
pub const PAGE_HOSTS: &[&str] = &["github.com"];
/// Where a file may be downloaded from (`download_url`, later public builds): GitHub's
/// release download hosts.
pub const DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// A manifest URL, parsed: https, no user info, no explicit port, a host in `hosts`. Only
/// the parsed, re-serialised form is ever used (`as_str()`).
pub fn checked_url(s: &str, hosts: &[&str]) -> Result<url::Url, String> {
    if s.len() > 2048 || s.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err("bad URL".into());
    }
    let u = url::Url::parse(s).map_err(|e| format!("bad URL ({e})"))?;
    if u.scheme() != "https" {
        return Err("not an https URL".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("a URL with user info".into());
    }
    if u.port().is_some() {
        return Err("a URL with a port".into());
    }
    match u.host() {
        Some(url::Host::Domain(d)) if hosts.contains(&d) => Ok(u),
        _ => Err(format!(
            "a URL outside {} ({})",
            hosts.join(", "),
            u.host_str().unwrap_or("no host")
        )),
    }
}

/// A character that hides or reorders what a name shows (the update screen shows the names):
/// controls, bidi controls (U+202E makes `setup\u{202e}exe.msi` read as an .exe) and the
/// zero-width ones.
pub(crate) fn spoofs_text(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn check_files(files: &[ReleaseFile]) -> Result<(), String> {
    for f in files {
        if f.name.is_empty()
            || f.name.contains(spoofs_text)
            || f.name.len() > 255
            || f.name.contains(['/', '\\'])
            || f.name == "."
            || f.name == ".."
        {
            return Err(format!("bad file name {:?}", f.name));
        }
        if f.sha256.len() != 64
            || !f
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(format!("bad sha256 for {}", f.name));
        }
        if let Some(u) = &f.download_url {
            checked_url(u, DOWNLOAD_HOSTS)
                .map_err(|e| format!("download_url of {}: {e}", f.name))?;
        }
    }
    Ok(())
}

impl Manifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!(
                "manifest schema {} (this Host reads {SCHEMA}); update the Host by hand",
                self.schema
            ));
        }
        let short =
            |s: &str| !s.trim().is_empty() && s.len() <= 64 && !s.contains(char::is_control);
        if !short(&self.version) {
            return Err("bad version".into());
        }
        if self.notes.chars().count() > NOTES_MAX {
            return Err("notes too long".into());
        }
        checked_url(&self.page_url, PAGE_HOSTS).map_err(|e| format!("page_url: {e}"))?;
        if let Some(p) = &self.published {
            // A date or an RFC 3339 time
            if p.is_empty()
                || p.len() > 32
                || !p
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '+' | '.'))
            {
                return Err("bad published date".into());
            }
        }
        if let Some(l) = &self.linux {
            if !short(&l.engine) || !short(&l.host) {
                return Err("bad Linux package version".into());
            }
            check_files(&l.files)?;
        }
        if let Some(w) = &self.windows {
            if semver(&w.version).is_none() {
                return Err(format!("Windows version {:?} isn't SemVer", w.version));
            }
            check_files(&w.files)?;
        }
        if let Some(t) = &self.tv {
            if t.version_code == 0 || !short(&t.version_name) {
                return Err("bad TV version".into());
            }
            if t.notes
                .as_ref()
                .is_some_and(|n| n.chars().count() > NOTES_MAX)
            {
                return Err("TV notes too long".into());
            }
            check_files(&t.files)?;
        }
        Ok(())
    }

    /// After [`Manifest::validate`]: every URL replaced by its parsed, re-serialised form, so
    /// the UI, the opener and the TV (`status.update.tv.page_url`) only ever see that.
    pub fn normalize_urls(&mut self) {
        if let Ok(u) = checked_url(&self.page_url, PAGE_HOSTS) {
            self.page_url = u.as_str().to_string();
        }
        let files = self
            .linux
            .iter_mut()
            .flat_map(|l| l.files.iter_mut())
            .chain(self.windows.iter_mut().flat_map(|w| w.files.iter_mut()))
            .chain(self.tv.iter_mut().flat_map(|t| t.files.iter_mut()));
        for f in files {
            if let Some(d) = &f.download_url {
                if let Ok(u) = checked_url(d, DOWNLOAD_HOSTS) {
                    f.download_url = Some(u.as_str().to_string());
                }
            }
        }
    }

    /// Every file the manifest lists, any component.
    pub fn files(&self) -> impl Iterator<Item = &ReleaseFile> {
        let l = self.linux.iter().flat_map(|l| l.files.iter());
        let w = self.windows.iter().flat_map(|w| w.files.iter());
        let t = self.tv.iter().flat_map(|t| t.files.iter());
        l.chain(w).chain(t)
    }
}

/// Why a check found no usable manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// The public key is the placeholder: nothing was fetched.
    NoKey,
    /// The built-in public key doesn't parse (a build mistake).
    BadKey,
    /// Network, TLS, HTTP status or size.
    Fetch(String),
    /// The manifest doesn't parse or validate.
    Malformed(String),
    /// No signature (`.minisig` missing or empty).
    Unsigned,
    /// The signature doesn't verify with the built-in key (or was made by another key).
    BadSignature(String),
    /// A correctly signed manifest older than one already seen (a rollback or a stale
    /// copy): its signature's timestamp is lower.
    Older { timestamp: u64, newest: u64 },
    /// Signed more than [`FUTURE_SLACK_S`] ahead of this PC's clock: one of the clocks is
    /// wrong. Never stored.
    Future { timestamp: u64, now: u64 },
}

impl CheckError {
    /// The manifest was fetched but refused (a Health warning, logged).
    pub fn is_refusal(&self) -> bool {
        matches!(
            self,
            CheckError::Unsigned
                | CheckError::BadSignature(_)
                | CheckError::Malformed(_)
                | CheckError::Older { .. }
                | CheckError::Future { .. }
        )
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::NoKey => write!(f, "update signing key not set"),
            CheckError::BadKey => write!(f, "the built-in update signing key is damaged"),
            CheckError::Fetch(e) => write!(f, "couldn't fetch the update file: {e}"),
            CheckError::Malformed(e) => write!(f, "the update file isn't valid: {e}"),
            CheckError::Unsigned => write!(f, "the update file isn't signed"),
            CheckError::BadSignature(e) => write!(f, "the update file's signature is bad: {e}"),
            CheckError::Older { timestamp, newest } => write!(
                f,
                "the update file is older than the one already seen (signed {}, newest {})",
                crate::util::utc_rfc3339(*timestamp),
                crate::util::utc_rfc3339(*newest)
            ),
            CheckError::Future { timestamp, now } => write!(
                f,
                "the update file's signing time is in the future ({}, this PC says {}) — check \
                 this PC's clock",
                crate::util::utc_rfc3339(*timestamp),
                crate::util::utc_rfc3339(*now)
            ),
        }
    }
}

/// The built-in key: minisign's `.pub` file, or its base64 key line.
fn public_key(public_key: &str) -> Result<minisign_verify::PublicKey, CheckError> {
    if !key_is_set(public_key) {
        return Err(CheckError::NoKey);
    }
    let key = public_key.trim();
    if key.contains('\n') {
        minisign_verify::PublicKey::decode(key)
    } else {
        minisign_verify::PublicKey::from_base64(key)
    }
    .map_err(|_| CheckError::BadKey)
}

/// A manifest whose signature verified, with the signature's own (signed) timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub manifest: Manifest,
    /// `timestamp:` of the trusted comment, unix seconds.
    pub timestamp: u64,
}

/// The trusted comment's `key:value` fields (tab-separated, as minisign writes them and the
/// release tooling asks for): `timestamp` (required, unix seconds) and `file`,
/// which must be `manifest.json` (a signature of another file isn't this manifest's).
fn trusted_fields(comment: &str) -> Result<u64, CheckError> {
    let field = |k: &str| {
        comment
            .split('\t')
            .find_map(|f| f.strip_prefix(k).and_then(|v| v.strip_prefix(':')))
    };
    if field("file") != Some("manifest.json") {
        return Err(CheckError::BadSignature(
            "the signature isn't for manifest.json".into(),
        ));
    }
    field("timestamp")
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| CheckError::BadSignature("the signature has no timestamp".into()))
}

/// Verify `manifest` (the fetched bytes) against its detached minisign `signature` (the
/// `.minisig` file's text; `None` when there was none) with `public_key`, then parse it.
/// Only a manifest whose exact bytes the key signed comes back, and only when its signed
/// timestamp isn't more than [`FUTURE_SLACK_S`] ahead of `now` (this PC's clock) and isn't
/// lower than `min(newest_seen, now)` (no rollback to an older signed manifest; a fix
/// signed after this PC's last check is always taken).
pub fn parse_signed(
    manifest: &[u8],
    signature: Option<&str>,
    public_key: &str,
    newest_seen: Option<u64>,
    now: u64,
) -> Result<Verified, CheckError> {
    let pk = self::public_key(public_key)?;
    let sig_text = signature
        .filter(|s| !s.trim().is_empty())
        .ok_or(CheckError::Unsigned)?;
    let sig = minisign_verify::Signature::decode(sig_text)
        .map_err(|e| CheckError::BadSignature(e.to_string()))?;
    // Prehashed signatures only (minisign's default since 0.8)
    pk.verify(manifest, &sig, false)
        .map_err(|e| CheckError::BadSignature(e.to_string()))?;
    // Signed along with the bytes (the global signature covers it)
    let timestamp = trusted_fields(sig.trusted_comment())?;
    if timestamp > now.saturating_add(FUTURE_SLACK_S) {
        return Err(CheckError::Future { timestamp, now });
    }
    if let Some(newest) = newest_seen.map(|n| n.min(now)) {
        if timestamp < newest {
            return Err(CheckError::Older { timestamp, newest });
        }
    }
    let mut m: Manifest =
        serde_json::from_slice(manifest).map_err(|e| CheckError::Malformed(e.to_string()))?;
    m.validate().map_err(CheckError::Malformed)?;
    m.normalize_urls();
    Ok(Verified {
        manifest: m,
        timestamp,
    })
}

/// A newest manifest signed longer ago than this gets a Health note (the releases may have
/// stopped reaching this PC: a frozen mirror, or a Host too old for the current format).
pub const STALE_AFTER_S: u64 = 90 * DAY_S;

/// How far ahead of this PC's clock a signing time may be (clocks differ a little; a
/// manifest signed further ahead is refused: one of the clocks is wrong).
pub const FUTURE_SLACK_S: u64 = DAY_S;

/// The newest timestamp to remember after accepting one signed at `timestamp`: never more
/// than this PC's clock, so a fix signed later with a correct clock is always newer.
pub fn newest_to_keep(timestamp: u64, now: u64) -> u64 {
    timestamp.min(now)
}

// ------------------------------------------------------------------ versions

/// A SemVer version: numeric core (any number of parts) and pre-release identifiers;
/// build metadata (`+…`) is ignored, as SemVer says.
fn semver(v: &str) -> Option<(Vec<u64>, Vec<String>)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split_once('+').map_or(v, |(a, _)| a);
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let nums: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    let nums = nums.filter(|n| !n.is_empty() && n.len() <= 4)?;
    let pre: Vec<String> = match pre {
        Some("") => return None,
        Some(p) => p.split('.').map(str::to_string).collect(),
        None => vec![],
    };
    if pre
        .iter()
        .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return None;
    }
    Some((nums, pre))
}

/// SemVer precedence (`0.2.0-rc.1` < `0.2.0` < `0.2.1`); `None` when either isn't SemVer.
pub fn semver_cmp(a: &str, b: &str) -> Option<Ordering> {
    let (an, ap) = semver(a)?;
    let (bn, bp) = semver(b)?;
    let len = an.len().max(bn.len());
    for i in 0..len {
        match an.get(i).unwrap_or(&0).cmp(bn.get(i).unwrap_or(&0)) {
            Ordering::Equal => {}
            o => return Some(o),
        }
    }
    Some(match (ap.is_empty(), bp.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (x, y) in ap.iter().zip(bp.iter()) {
                let o = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if o != Ordering::Equal {
                    return Some(o);
                }
            }
            ap.len().cmp(&bp.len())
        }
    })
}

/// What runs on this PC, for the comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    /// Linux: the installed package's version (`None`: not installed as a package, e.g. a
    /// development build; then nothing is compared).
    pub package: Option<String>,
    /// Linux without `package`: a package dpkg or rpm installed (the Host's `.deb` or `.rpm`),
    /// compared in that manager's order.
    pub system: Option<SystemPackage>,
    /// Windows: this Host's own version.
    pub windows_host: Option<String>,
}

/// One part that is newer in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComponentUpdate {
    /// `engine`, `host` (Linux packages) or `windows` (the Windows Host).
    pub component: String,
    pub installed: String,
    pub available: String,
}

/// A file of the update and the sha256 the signed manifest gives for it, shown on the update
/// screen so the user can compare the file they download (the Windows Host doesn't check it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExpectedFile {
    pub name: String,
    /// Lowercase hex, as validated in the manifest.
    pub sha256: String,
}

/// "Version X is available" for this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Available {
    pub version: String,
    pub notes: String,
    pub page_url: String,
    pub published: Option<String>,
    pub components: Vec<ComponentUpdate>,
    /// dpkg or rpm installed this copy: the user installs the new `.deb`/`.rpm` from the
    /// release page with that package manager (no hosted repo yet), never through the
    /// auto-installer. `None`: the release page's files and the auto-installer.
    pub managed_by: Option<PackageManager>,
    /// The files to download and their expected sha256: Windows, the manifest's Windows files;
    /// a pacman package, its Linux files. Empty for a .deb or .rpm install (the manifest lists
    /// the Arch package, not those).
    pub files: Vec<ExpectedFile>,
}

/// What in `m` is newer than what this PC runs (`windows`: this is a Windows Host). `None`
/// when nothing is, or nothing can be compared.
pub fn available(m: &Manifest, installed: &Installed, windows: bool) -> Option<Available> {
    let mut components = vec![];
    let mut files: &[ReleaseFile] = &[];
    if windows {
        if let (Some(w), Some(mine)) = (&m.windows, &installed.windows_host) {
            if semver_cmp(&w.version, mine) == Some(Ordering::Greater) {
                components.push(ComponentUpdate {
                    component: "windows".into(),
                    installed: mine.clone(),
                    available: w.version.clone(),
                });
                files = &w.files;
            }
        }
    } else if let Some(l) = &m.linux {
        if let Some(have) = &installed.package {
            if vercmp(&l.engine, have) == Ordering::Greater {
                components.push(ComponentUpdate {
                    component: "pyrovision".into(),
                    installed: have.clone(),
                    available: l.engine.clone(),
                });
                files = &l.files;
            }
        } else if let Some(sp) = &installed.system {
            // The manifest has the Arch package's version: the product version in it is what
            // a .deb or .rpm of the same release says
            let product = product_version(&l.engine);
            if release_is_newer(sp, &product) {
                components.push(ComponentUpdate {
                    component: sp.name.clone(),
                    installed: sp.version.clone(),
                    available: product,
                });
            }
        }
    }
    let managed_by = if windows || installed.package.is_some() {
        None
    } else {
        installed.system.as_ref().map(|sp| sp.manager)
    };
    (!components.is_empty()).then(|| Available {
        version: m.version.clone(),
        notes: m.notes.clone(),
        page_url: m.page_url.clone(),
        published: m.published.clone(),
        components,
        managed_by,
        files: files
            .iter()
            .map(|f| ExpectedFile {
                name: f.name.clone(),
                sha256: f.sha256.clone(),
            })
            .collect(),
    })
}

/// Link v1.12 `status.update.tv`: the TV app the manifest offers, for a TV that reported an
/// older `versionCode` (`POST /v1/client/app`). The keys are the Android names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TvUpdate {
    #[serde(rename = "versionCode")]
    pub version_code: u64,
    #[serde(rename = "versionName")]
    pub version_name: String,
    pub notes: String,
    pub page_url: String,
}

/// The TV update for a TV that runs `version_code` (`None`: it never said; no update).
pub fn tv_update(m: &Manifest, version_code: Option<u64>) -> Option<TvUpdate> {
    let tv = m.tv.as_ref()?;
    (tv.version_code > version_code?).then(|| TvUpdate {
        version_code: tv.version_code,
        version_name: tv.version_name.clone(),
        notes: tv.notes.clone().unwrap_or_else(|| m.notes.clone()),
        page_url: m.page_url.clone(),
    })
}

// ------------------------------------------------------------------ schedule

/// What the automatic check loop knows (unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    /// "Check for updates automatically".
    pub enabled: bool,
    /// The signing key is set ([`key_is_set`]).
    pub key_set: bool,
    pub streaming: bool,
    /// When the start check is due: start time plus a random delay.
    pub startup_at: u64,
    /// The start check ran (or was skipped).
    pub startup_done: bool,
    /// The last check, automatic or "Check now", by any run of the Host.
    pub last_check: Option<u64>,
    /// One extra check due then: the retry after a first bad signature (the two files can be
    /// out of step in the CDN cache for a few minutes after a release).
    pub retry_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// No automatic checks (off, or no key).
    Off,
    CheckNow,
    /// Seconds until the next look.
    Wait(u64),
}

/// The automatic schedule: one check at start (after the random delay; skipped when a check
/// ran within [`STARTUP_SKIP_S`]), then one a day after the last check. A due check waits
/// while a stream runs. A clock that went back (`last_check` in the future) counts as due.
pub fn next(now: u64, s: &Schedule) -> Next {
    if !s.enabled || !s.key_set {
        return Next::Off;
    }
    let daily = |last: u64| if last > now { now } else { last + DAY_S };
    let due_at = match (s.startup_done, s.last_check) {
        (false, Some(last)) if last <= now && now - last < STARTUP_SKIP_S => daily(last),
        (false, _) => s.startup_at,
        (true, Some(last)) => daily(last),
        (true, None) => now,
    };
    let due_at = s.retry_at.map_or(due_at, |r| due_at.min(r));
    if now < due_at {
        Next::Wait(due_at - now)
    } else if s.streaming {
        Next::Wait(STREAMING_RETRY_S)
    } else {
        Next::CheckNow
    }
}

// ------------------------------------------------------------------ the request

fn is_loopback(url: &reqwest::Url) -> bool {
    let Some(h) = url.host_str() else {
        return false;
    };
    h.eq_ignore_ascii_case("localhost")
        || h.trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|a| a.is_loopback())
}

/// One GET; `Ok(None)` for a 404 (a missing signature is "unsigned", not a network error).
async fn get(
    client: &reqwest::Client,
    url: reqwest::Url,
    max: usize,
) -> Result<Option<Vec<u8>>, CheckError> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| CheckError::Fetch(e.without_url().to_string()))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(CheckError::Fetch(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CheckError::Fetch(e.without_url().to_string()))?
    {
        if body.len() + chunk.len() > max {
            return Err(CheckError::Fetch("the update file is too large".into()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

/// The check's requests: GET `url` (the manifest), then GET `url` + ".minisig" (its
/// detached signature). HTTPS only (plain HTTP only to this PC, for tests), with the
/// generic User-Agent and nothing else of the PC's: no cookies (reqwest keeps none), no
/// referer, no query beyond what the URL has. Returns the manifest's bytes (at most
/// [`MAX_MANIFEST_BYTES`]) and the signature's text (`None` when there is none).
/// Redirects only within the first request's host, at most 3 (the request never goes on to
/// another server).
fn same_host_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let first = attempt.previous().first().and_then(|u| u.host_str());
        if attempt.previous().len() > 3 {
            attempt.error("too many redirects")
        } else if first.is_some() && attempt.url().host_str() == first {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

pub async fn fetch(url: &str, timeout: Duration) -> Result<(Vec<u8>, Option<String>), CheckError> {
    let parse = |u: &str| {
        let parsed =
            reqwest::Url::parse(u).map_err(|e| CheckError::Fetch(format!("bad URL: {e}")))?;
        let local = is_loopback(&parsed);
        if parsed.scheme() != "https" && !(local && parsed.scheme() == "http") {
            return Err(CheckError::Fetch("the update URL must be https".into()));
        }
        Ok((parsed, local))
    };
    let (manifest_url, local) = parse(url)?;
    let (sig_url, _) = parse(&signature_url(url))?;
    let mut b = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(timeout)
        .connect_timeout(timeout.min(Duration::from_secs(10)))
        .redirect(same_host_redirects())
        .referer(false)
        .https_only(!local);
    if local {
        b = b.no_proxy();
    }
    let client = b.build().map_err(|e| CheckError::Fetch(e.to_string()))?;
    let manifest = get(&client, manifest_url, MAX_MANIFEST_BYTES)
        .await?
        .ok_or_else(|| CheckError::Fetch("HTTP 404".into()))?;
    let signature = get(&client, sig_url, MAX_SIGNATURE_BYTES)
        .await?
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    Ok((manifest, signature))
}

// ------------------------------------------------------------------ files

/// The sha256 (lowercase hex) of a file, read in pieces.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(crate::util::hex(&h.finalize()))
}

/// The sha256 the manifest gives for a release file of this name (`None`: not listed, e.g.
/// a local build).
pub fn expected_sha256(m: &Manifest, name: &str) -> Option<String> {
    m.files().find(|f| f.name == name).map(|f| f.sha256.clone())
}

/// Opens the release page in the user's browser. Takes only a URL that passed
/// [`checked_url`] and hands over its re-serialised form. Returns once it started.
pub fn open_in_browser(url: &url::Url) -> std::io::Result<()> {
    if url.scheme() != "https" {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "only https pages open",
        ));
    }
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let file = HSTRING::from(url.as_str());
        // SAFETY: every string argument is a valid NUL-terminated wide string (or null) for
        // the duration of the call; no window handle is passed.
        let r = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &file,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute's success is a value above 32
        if r.0 as usize > 32 {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "ShellExecute returned {}",
                r.0 as usize
            )))
        }
    }
    #[cfg(not(windows))]
    {
        let mut child = std::process::Command::new("xdg-open")
            .arg(url.as_str())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = include_str!("../tests/fixtures/update/test-key.pub");
    const MANIFEST: &str = include_str!("../tests/fixtures/update/manifest.json");
    const SIG: &str = include_str!("../tests/fixtures/update/manifest.json.minisig");
    const OTHER_SIG: &str =
        include_str!("../tests/fixtures/update/manifest.json.other-key.minisig");

    #[test]
    fn good_signature_parses() {
        let v = parse_signed(MANIFEST.as_bytes(), Some(SIG), TEST_KEY, None, NOW).unwrap();
        let m = v.manifest.clone();
        assert_eq!(m.schema, 1);
        assert_eq!(m.version, "0.1.0.e17");
        assert!(m
            .page_url
            .starts_with("https://github.com/Pyrovisionstreamer/pyrovision-testers/"));
        let l = m.linux.as_ref().unwrap();
        assert_eq!(l.engine, "2:0.1.0.e17-1");
        assert_eq!(l.files.len(), 1, "debug packages are left out");
        assert_eq!(m.windows.as_ref().unwrap().version, "0.1.1");
        let tv = m.tv.as_ref().unwrap();
        assert_eq!((tv.version_code, tv.version_name.as_str()), (5, "0.1.1"));
        assert!(m.files().all(|f| f.download_url.is_none()));
        // The key's base64 line alone (what PUBLIC_KEY holds) works as well as the .pub file
        let line = TEST_KEY.lines().nth(1).unwrap();
        assert_eq!(
            parse_signed(MANIFEST.as_bytes(), Some(SIG), line, None, NOW).unwrap(),
            v
        );
        assert_eq!(
            signature_url("https://x/manifest.json"),
            "https://x/manifest.json.minisig"
        );
    }

    #[test]
    fn bad_missing_and_foreign_signatures_are_refused() {
        // One byte of the manifest changed; trailing whitespace added
        let tampered = MANIFEST.replace("0.1.0.e17", "0.1.0.e99");
        assert!(matches!(
            parse_signed(tampered.as_bytes(), Some(SIG), TEST_KEY, None, NOW),
            Err(CheckError::BadSignature(_))
        ));
        let spaced = format!("{MANIFEST} ");
        assert!(matches!(
            parse_signed(spaced.as_bytes(), Some(SIG), TEST_KEY, None, NOW),
            Err(CheckError::BadSignature(_))
        ));
        // No signature, an empty one, garbage
        assert_eq!(
            parse_signed(MANIFEST.as_bytes(), None, TEST_KEY, None, NOW),
            Err(CheckError::Unsigned)
        );
        assert_eq!(
            parse_signed(MANIFEST.as_bytes(), Some("  \n"), TEST_KEY, None, NOW),
            Err(CheckError::Unsigned)
        );
        assert!(matches!(
            parse_signed(
                MANIFEST.as_bytes(),
                Some("<html>404</html>"),
                TEST_KEY,
                None,
                NOW
            ),
            Err(CheckError::BadSignature(_))
        ));
        // Signed by another key
        let e =
            parse_signed(MANIFEST.as_bytes(), Some(OTHER_SIG), TEST_KEY, None, NOW).unwrap_err();
        assert!(matches!(e, CheckError::BadSignature(_)), "{e:?}");
        assert!(e.is_refusal());
        // A captive portal's page with the real signature
        assert!(matches!(
            parse_signed(b"<html>Sign in</html>", Some(SIG), TEST_KEY, None, NOW),
            Err(CheckError::BadSignature(_))
        ));
    }

    #[test]
    fn placeholder_key_never_verifies() {
        assert!(!key_is_set(KEY_PLACEHOLDER));
        assert!(!key_is_set("  "));
        assert!(key_is_set(TEST_KEY));
        assert_eq!(
            parse_signed(MANIFEST.as_bytes(), Some(SIG), KEY_PLACEHOLDER, None, NOW),
            Err(CheckError::NoKey)
        );
        assert_eq!(
            parse_signed(MANIFEST.as_bytes(), Some(SIG), "AAAA", None, NOW),
            Err(CheckError::BadKey)
        );
        assert_eq!(CheckError::NoKey.to_string(), "update signing key not set");
    }

    #[test]
    fn the_built_in_key_is_the_owners() {
        assert!(key_is_set(PUBLIC_KEY));
        public_key(PUBLIC_KEY).expect("a minisign Ed25519 public key");
        // It is not a test key: the test manifest doesn't verify with it
        assert!(matches!(
            parse_signed(MANIFEST.as_bytes(), Some(SIG), PUBLIC_KEY, None, NOW),
            Err(CheckError::BadSignature(_))
        ));
    }

    /// The fixture signature's trusted timestamp.
    const SIGNED_AT: u64 = 1_793_574_579;
    /// "Now" for the unit tests: an hour after the fixture was signed.
    const NOW: u64 = SIGNED_AT + 3600;

    #[test]
    fn trusted_comment_names_the_file_and_the_time() {
        let v = parse_signed(MANIFEST.as_bytes(), Some(SIG), TEST_KEY, None, NOW).unwrap();
        assert_eq!(v.timestamp, SIGNED_AT);
        // A good signature of these bytes, but for another file name, or without a time
        let wrong = include_str!("../tests/fixtures/update/manifest.json.wrong-file.minisig");
        let e = parse_signed(MANIFEST.as_bytes(), Some(wrong), TEST_KEY, None, NOW).unwrap_err();
        assert!(e.to_string().contains("manifest.json"), "{e}");
        let untimed = include_str!("../tests/fixtures/update/manifest.json.no-timestamp.minisig");
        let e = parse_signed(MANIFEST.as_bytes(), Some(untimed), TEST_KEY, None, NOW).unwrap_err();
        assert!(e.to_string().contains("timestamp"), "{e}");
    }

    #[test]
    fn older_than_the_newest_seen_is_refused() {
        // The same manifest again is fine (a daily check of an unchanged release)
        assert!(parse_signed(
            MANIFEST.as_bytes(),
            Some(SIG),
            TEST_KEY,
            Some(SIGNED_AT),
            NOW
        )
        .is_ok());
        assert!(parse_signed(MANIFEST.as_bytes(), Some(SIG), TEST_KEY, Some(1), NOW).is_ok());
        let e = parse_signed(
            MANIFEST.as_bytes(),
            Some(SIG),
            TEST_KEY,
            Some(SIGNED_AT + 1),
            NOW,
        )
        .unwrap_err();
        assert_eq!(
            e,
            CheckError::Older {
                timestamp: SIGNED_AT,
                newest: SIGNED_AT + 1
            }
        );
        assert!(e.is_refusal());
        assert!(e.to_string().contains("older than the one already seen"));
        // The floor is min(newest seen, this clock): a newest beyond this PC's clock (a
        // clock that went back) doesn't block a manifest signed before now
        assert!(parse_signed(
            MANIFEST.as_bytes(),
            Some(SIG),
            TEST_KEY,
            Some(SIGNED_AT + 10 * DAY_S),
            SIGNED_AT
        )
        .is_ok());
    }

    #[test]
    fn more_than_a_day_ahead_of_this_clock_is_refused() {
        // Signed SIGNED_AT: fine up to a day ahead of this clock, refused beyond
        assert!(parse_signed(
            MANIFEST.as_bytes(),
            Some(SIG),
            TEST_KEY,
            None,
            SIGNED_AT - DAY_S
        )
        .is_ok());
        let e = parse_signed(
            MANIFEST.as_bytes(),
            Some(SIG),
            TEST_KEY,
            None,
            SIGNED_AT - DAY_S - 1,
        )
        .unwrap_err();
        assert!(matches!(e, CheckError::Future { .. }), "{e:?}");
        assert!(e.is_refusal());
        assert!(e.to_string().contains("check this PC's clock"), "{e}");
    }

    #[test]
    fn the_kept_timestamp_is_never_ahead_of_this_clock() {
        assert_eq!(newest_to_keep(SIGNED_AT, SIGNED_AT + 5), SIGNED_AT);
        assert_eq!(newest_to_keep(SIGNED_AT + 3600, SIGNED_AT), SIGNED_AT);
    }

    #[test]
    fn no_test_key_is_the_built_in_key() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/update");
        let builtin = public_key(PUBLIC_KEY).unwrap();
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.extension().is_some_and(|e| e == "pub") {
                let text = std::fs::read_to_string(&p).unwrap();
                let k = public_key(&text).unwrap();
                assert_ne!(k, builtin, "{} is the built-in key", p.display());
                assert!(!text.contains(PUBLIC_KEY), "{}", p.display());
                seen += 1;
            }
        }
        assert!(seen >= 4, "found {seen} test public keys");
    }

    #[test]
    fn urls_are_checked_and_reserialised() {
        let ok = checked_url(
            "https://GitHub.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/x",
            PAGE_HOSTS,
        )
        .unwrap();
        assert_eq!(
            ok.as_str(),
            "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/x"
        );
        for bad in [
            "http://github.com/x",
            "https://evil.example/x",
            "https://github.com.evil.example/x",
            "https://user:pw@github.com/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://github.com/x y",
            "https://github.com/x\n",
            "https://github.com\\@evil.example/x",
            "https://github.com/a\\b",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://objects.githubusercontent.com/x",
        ] {
            assert!(checked_url(bad, PAGE_HOSTS).is_err(), "{bad}");
        }
        assert!(checked_url("https://objects.githubusercontent.com/x", DOWNLOAD_HOSTS).is_ok());
        assert!(checked_url("https://evil.example/x", DOWNLOAD_HOSTS).is_err());
    }

    fn manifest() -> Manifest {
        serde_json::from_str(MANIFEST).unwrap()
    }

    #[test]
    fn manifest_validation() {
        let good = manifest();
        assert_eq!(good.validate(), Ok(()));
        let mut m = good.clone();
        m.schema = 2;
        assert!(m.validate().unwrap_err().contains("schema 2"));
        let mut m = good.clone();
        m.page_url = "http://example.com/x".into();
        assert!(m.validate().is_err());
        let mut m = good.clone();
        m.linux.as_mut().unwrap().files[0].sha256 = "ABC".into();
        assert!(m.validate().is_err());
        let mut m = good.clone();
        m.linux.as_mut().unwrap().files[0].name = "../evil".into();
        assert!(m.validate().is_err());
        let mut m = good.clone();
        m.tv.as_mut().unwrap().files[0].download_url = Some("http://x/y.apk".into());
        assert!(m.validate().is_err());
        let mut m = good.clone();
        m.tv.as_mut().unwrap().files[0].download_url =
            Some("https://objects.githubusercontent.com/y.apk".into());
        assert_eq!(
            m.validate(),
            Ok(()),
            "download_url is allowed (later public builds)"
        );
        let mut m = good.clone();
        m.notes = "x".repeat(NOTES_MAX + 1);
        assert!(m.validate().is_err());
        let mut m = good.clone();
        m.windows.as_mut().unwrap().version = "next".into();
        assert!(m.validate().is_err());
        // Unknown fields are fine (later additions); missing components are fine
        let v = serde_json::json!({"schema": 1, "version": "1", "page_url": "https://github.com/r",
            "future": {"a": 1}});
        let m: Manifest = serde_json::from_value(v).unwrap();
        assert_eq!(m.validate(), Ok(()));
        assert!(m.linux.is_none() && m.windows.is_none() && m.tv.is_none());
    }

    #[test]
    fn semver_order() {
        use Ordering::*;
        for (a, b, want) in [
            ("0.1.0", "0.1.0", Equal),
            ("0.1.1", "0.1.0", Greater),
            ("0.2.0", "0.10.0", Less),
            ("0.2.0-rc.1", "0.2.0", Less),
            ("0.2.0-rc.2", "0.2.0-rc.10", Less),
            ("0.2.0-alpha", "0.2.0-alpha.1", Less),
            ("0.2.0-1", "0.2.0-alpha", Less),
            ("1.0.0+build.5", "1.0.0", Equal),
            ("v1.0.1", "1.0.0", Greater),
            ("0.1.0.16", "0.1.0", Greater),
        ] {
            assert_eq!(semver_cmp(a, b), Some(want), "{a} vs {b}");
        }
        assert_eq!(semver_cmp("next", "0.1.0"), None);
        assert_eq!(semver_cmp("0.1.0-", "0.1.0"), None);
    }

    #[test]
    fn linux_comparison_uses_pacman_order() {
        let m = manifest();
        let installed = |e: &str| Installed {
            package: Some(e.into()),
            system: None,
            windows_host: None,
        };
        let a = available(&m, &installed("2:0.1.0.e16-1"), false).unwrap();
        assert_eq!(a.version, "0.1.0.e17");
        assert_eq!(a.components.len(), 1);
        assert_eq!(a.components[0].component, "pyrovision");
        assert_eq!(a.components[0].installed, "2:0.1.0.e16-1");
        // The package's expected sha256 (not the Windows or TV files)
        assert_eq!(
            a.files,
            [ExpectedFile {
                name: "pyrovision-2:0.1.0.e17-1-x86_64.pkg.tar.zst".into(),
                sha256: "75ae7627d41e23decb9b31c5f5269ce066ae3a6ac7536198222df9d2bbb4c181".into()
            }]
        );
        // e9 < e17 (numeric)
        let a = available(&m, &installed("2:0.1.0.e9-3"), false).unwrap();
        assert_eq!(a.components.len(), 1);
        // Same or newer: nothing
        assert!(available(&m, &installed("2:0.1.0.e17-1"), false).is_none());
        assert!(available(&m, &installed("2:0.1.0.e17-2"), false).is_none());
        // The old engine-only package's epoch 1 is older
        assert!(available(
            &m,
            &installed("1:2.0.2.daily.d20261019.1.6.g7ff7975.pyrovision.6-1"),
            false
        )
        .is_some());
        // Not installed as packages (a development build): nothing to compare
        assert!(available(&m, &Installed::default(), false).is_none());
        // The Windows entry doesn't count on Linux
        let win_only = Installed {
            windows_host: Some("0.0.1".into()),
            ..Default::default()
        };
        assert!(available(&m, &win_only, false).is_none());
    }

    #[test]
    fn deb_and_rpm_installs_compare_the_product_version() {
        use crate::pkgver::{PackageManager, SystemPackage};
        // The manifest's Linux version is the Arch package's, 2:0.1.0.e17-1
        let m = manifest();
        let on = |manager, v: &str| Installed {
            system: Some(SystemPackage {
                manager,
                name: "pyrovision-host".into(),
                version: v.into(),
            }),
            ..Default::default()
        };
        for manager in [PackageManager::Dpkg, PackageManager::Rpm] {
            let a = available(&m, &on(manager, "0.1.0.e16"), false).unwrap();
            assert_eq!(
                a.components,
                [ComponentUpdate {
                    component: "pyrovision-host".into(),
                    installed: "0.1.0.e16".into(),
                    available: "0.1.0.e17".into()
                }]
            );
            assert_eq!(a.managed_by, Some(manager), "no auto-installer step");
            // The manifest lists the Arch package, not this .deb or .rpm: no hash to show
            assert!(a.files.is_empty());
            // The Arch epoch and pkgrel don't count: same release, nothing new
            assert!(available(&m, &on(manager, "0.1.0.e17"), false).is_none());
            assert!(available(&m, &on(manager, "0.1.0.e17-1"), false).is_none());
            assert!(available(&m, &on(manager, "0.1.0.e18"), false).is_none());
            // Not on Windows
            assert!(available(&m, &on(manager, "0.0.1"), true).is_none());
        }
        // A pre-release: shown as VERSION spells it, before its final in both orders
        let mut rc = manifest();
        rc.linux.as_mut().unwrap().engine = "2:0.2.4rc.1-1".into();
        for manager in [PackageManager::Dpkg, PackageManager::Rpm] {
            let a = available(&rc, &on(manager, "0.2.3"), false).unwrap();
            assert_eq!(a.components[0].available, "0.2.4-rc.1");
            assert!(available(&rc, &on(manager, "0.2.4-rc.1"), false).is_none());
            assert!(available(&rc, &on(manager, "0.2.4"), false).is_none());
        }
        // A pacman package wins over a system one (never both in practice)
        let both = Installed {
            package: Some("2:0.1.0.e16-1".into()),
            ..on(PackageManager::Dpkg, "0.0.1")
        };
        let a = available(&m, &both, false).unwrap();
        assert_eq!(a.components[0].component, "pyrovision");
        assert_eq!(a.managed_by, None);
    }

    #[test]
    fn windows_comparison_uses_semver() {
        let m = manifest();
        let on = |v: &str| Installed {
            windows_host: Some(v.into()),
            ..Default::default()
        };
        let a = available(&m, &on("0.1.0"), true).unwrap();
        assert_eq!(
            a.components,
            [ComponentUpdate {
                component: "windows".into(),
                installed: "0.1.0".into(),
                available: "0.1.1".into()
            }]
        );
        // The installer's expected sha256, for the update screen (only the Windows files)
        assert_eq!(
            a.files,
            [ExpectedFile {
                name: "Pyrovision Host_0.1.1_x64-setup.exe".into(),
                sha256: "2e0ae494a8eeffca7383754cbcd9a49da0e80e17b36c5fc0111085fcb61ed8a8".into()
            }]
        );
        let mut no_files = manifest();
        no_files.windows.as_mut().unwrap().files.clear();
        assert!(available(&no_files, &on("0.1.0"), true)
            .unwrap()
            .files
            .is_empty());
        assert!(available(&m, &on("0.1.1-rc.3"), true).is_some());
        assert!(available(&m, &on("0.1.1"), true).is_none());
        assert!(available(&m, &on("0.2.0"), true).is_none());
        // A Linux package version doesn't count on Windows
        let linux = Installed {
            package: Some("2:0.0.1-1".into()),
            system: None,
            windows_host: None,
        };
        assert!(available(&m, &linux, true).is_none());
    }

    #[test]
    fn file_names_that_spoof_the_screen_are_refused() {
        for bad in [
            "setup\u{202e}exe.msi",
            "a\u{200b}b.exe",
            "a\u{2066}b.exe",
            "a\u{feff}.exe",
            "a\nb.exe",
            "a\u{7f}.exe",
            "a\u{85}.exe",
        ] {
            let mut m = manifest();
            m.windows.as_mut().unwrap().files[0].name = bad.into();
            assert!(m.validate().is_err(), "{bad:?}");
        }
        // Spaces and other printable names stay
        let mut m = manifest();
        m.windows.as_mut().unwrap().files[0].name = "Pyrovision Host_0.1.1_x64-setup.exe".into();
        assert!(m.validate().is_ok());
        m.windows.as_mut().unwrap().files[0].name = "Pyrovision-Hôst.exe".into();
        assert!(m.validate().is_ok());
    }

    #[test]
    fn tv_comparison_uses_version_code() {
        let m = manifest();
        let u = tv_update(&m, Some(4)).unwrap();
        assert_eq!(u.version_code, 5);
        assert_eq!(u.version_name, "0.1.1");
        assert_eq!(u.notes, m.notes);
        assert_eq!(u.page_url, m.page_url);
        assert!(tv_update(&m, Some(5)).is_none());
        assert!(tv_update(&m, Some(6)).is_none());
        assert!(
            tv_update(&m, None).is_none(),
            "a TV that never said its version"
        );
        let mut own = m.clone();
        own.tv.as_mut().unwrap().notes = Some("TV only".into());
        assert_eq!(tv_update(&own, Some(1)).unwrap().notes, "TV only");
        own.tv = None;
        assert!(tv_update(&own, Some(1)).is_none());
        // The link's key names
        let v = serde_json::to_value(tv_update(&m, Some(1)).unwrap()).unwrap();
        assert_eq!(v["versionCode"], 5);
        assert_eq!(v["versionName"], "0.1.1");
        assert!(v["page_url"].is_string() && v["notes"].is_string());
    }

    const T0: u64 = 1_800_000_000;

    fn sched() -> Schedule {
        Schedule {
            enabled: true,
            key_set: true,
            streaming: false,
            startup_at: T0 + 300,
            startup_done: false,
            last_check: None,
            retry_at: None,
        }
    }

    #[test]
    fn schedule_start_check_after_jitter() {
        let s = sched();
        assert_eq!(next(T0, &s), Next::Wait(300));
        assert_eq!(next(T0 + 299, &s), Next::Wait(1));
        assert_eq!(next(T0 + 300, &s), Next::CheckNow);
        // An old check doesn't hold the start check back
        let s2 = Schedule {
            last_check: Some(T0 - 5 * DAY_S),
            ..s
        };
        assert_eq!(next(T0 + 300, &s2), Next::CheckNow);
        // ... yesterday's afternoon check doesn't either (the start check is extra)
        let s3 = Schedule {
            last_check: Some(T0 - 2 * STARTUP_SKIP_S),
            ..s
        };
        assert_eq!(next(T0 + 300, &s3), Next::CheckNow);
    }

    #[test]
    fn schedule_quick_restart_skips_the_start_check() {
        let s = Schedule {
            last_check: Some(T0 - 600),
            ..sched()
        };
        assert_eq!(next(T0 + 300, &s), Next::Wait(DAY_S - 900));
        assert_eq!(next(T0 - 600 + DAY_S, &s), Next::CheckNow);
    }

    #[test]
    fn schedule_once_a_day() {
        let s = Schedule {
            startup_done: true,
            last_check: Some(T0),
            ..sched()
        };
        assert_eq!(next(T0 + 1, &s), Next::Wait(DAY_S - 1));
        assert_eq!(next(T0 + DAY_S - 1, &s), Next::Wait(1));
        assert_eq!(next(T0 + DAY_S, &s), Next::CheckNow);
        assert_eq!(next(T0 + 3 * DAY_S, &s), Next::CheckNow, "a PC that slept");
        // The clock went back a day: due now, not in two days
        assert_eq!(next(T0 - DAY_S, &s), Next::CheckNow);
        // Started and no record (host.json not writable): check
        let s = Schedule {
            startup_done: true,
            last_check: None,
            retry_at: None,
            ..sched()
        };
        assert_eq!(next(T0, &s), Next::CheckNow);
    }

    #[test]
    fn schedule_waits_for_the_stream_to_end() {
        let s = Schedule {
            streaming: true,
            ..sched()
        };
        assert_eq!(
            next(T0, &s),
            Next::Wait(300),
            "not due yet: the normal wait"
        );
        assert_eq!(next(T0 + 300, &s), Next::Wait(STREAMING_RETRY_S));
        let s = Schedule {
            streaming: false,
            ..s
        };
        assert_eq!(next(T0 + 360, &s), Next::CheckNow);
    }

    #[test]
    fn schedule_off_when_disabled_or_no_key() {
        let off = Schedule {
            enabled: false,
            ..sched()
        };
        assert_eq!(next(T0 + 1000, &off), Next::Off);
        let nokey = Schedule {
            key_set: false,
            ..sched()
        };
        assert_eq!(next(T0 + 1000, &nokey), Next::Off);
    }

    #[test]
    fn schedule_retries_once_after_a_bad_signature() {
        let s = Schedule {
            startup_done: true,
            last_check: Some(T0),
            retry_at: Some(T0 + 3600),
            ..sched()
        };
        assert_eq!(next(T0 + 1, &s), Next::Wait(3599));
        assert_eq!(next(T0 + 3600, &s), Next::CheckNow);
        // Off is off, retry or not
        let off = Schedule {
            enabled: false,
            ..s
        };
        assert_eq!(next(T0 + 3600, &off), Next::Off);
    }

    #[test]
    fn published_is_short_and_plain() {
        let mut m = manifest();
        for ok in [
            "2026-11-01",
            "2026-11-01T12:00:00Z",
            "2026-11-01T12:00:00+00:00",
        ] {
            m.published = Some(ok.into());
            assert_eq!(m.validate(), Ok(()), "{ok}");
        }
        let long = "x".repeat(33);
        for bad in ["", long.as_str(), "2026-11-01 12:00", "<b>today</b>"] {
            m.published = Some(bad.into());
            assert!(m.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn file_hashes_from_the_manifest() {
        let m = manifest();
        let name = "pyrovision-2:0.1.0.e17-1-x86_64.pkg.tar.zst";
        // The bytes the fixture's release folder held
        assert_eq!(
            expected_sha256(&m, name),
            Some(crate::util::sha256_hex(b"package r17\n"))
        );
        assert_eq!(
            expected_sha256(&m, "pyrovision-2:0.1.0.e18-1-x86_64.pkg.tar.zst"),
            None
        );
        // Under the target dir, not the system temp dir
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/unit-tmp")
            .join(format!("pv-upd-{}", crate::store::random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join(name);
        std::fs::write(&f, b"package r17\n").unwrap();
        assert_eq!(sha256_file(&f).unwrap(), expected_sha256(&m, name).unwrap());
        assert!(sha256_file(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn urls_are_kept_in_their_cleaned_form() {
        let mut m = manifest();
        m.page_url = "https://GitHub.com/Pyrovisionstreamer/x/../releases".into();
        m.tv.as_mut().unwrap().files[0].download_url =
            Some("https://OBJECTS.githubusercontent.com:443/a/./b".into());
        assert_eq!(m.validate(), Ok(()));
        m.normalize_urls();
        assert_eq!(m.page_url, "https://github.com/Pyrovisionstreamer/releases");
        assert_eq!(
            m.tv.as_ref().unwrap().files[0].download_url.as_deref(),
            Some("https://objects.githubusercontent.com/a/b")
        );
    }

    #[test]
    fn only_https_opens() {
        assert!(MANIFEST_URL.starts_with("https://"));
        for u in [
            "http://github.com/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(
                open_in_browser(&url::Url::parse(u).unwrap()).is_err(),
                "{u}"
            );
        }
    }
}
