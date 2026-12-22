//! `release.json` for Host M: the strict parse of a manifest whose signature already passed, the
//! `versionCode` rule, the URL pins, and the size and SHA-256 check of a downloaded file.
//!
//! The order is the design's (section 2 step 8): the caller checks the signature over the
//! exact bytes ([`verify_manifest`] does both), then these same bytes are parsed. Nothing
//! re-serialises them, and nothing parses them into `serde_json::Value` first (a `Value` keeps
//! the last of two equal keys): [`refuse_duplicate_keys`] walks the text without building
//! anything, then serde reads it into typed fields.
//!
//! Pure: no network, no clock, no files (except [`verify_file_at`]). Wired into nothing yet.

#[cfg(feature = "staging")]
use crate::release_sig::staging_pin;
use crate::release_sig::{self, AllowedKey};
use crate::update_check::{checked_url, spoofs_text, PAGE_HOSTS};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::path::Path;

/// The manifest schema this Host reads.
pub const SCHEMA: u64 = 2;
/// The manifest's `type` (a root's is `pyrovision-root`).
pub const TYPE: &str = "pyrovision-release";
/// The largest `release.json` read.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// The largest `release.json.sig` read.
pub const MAX_SIG_BYTES: usize = release_sig::MAX_ARMOR_LEN;
/// `notes`: at most this many Unicode scalar values.
pub const NOTES_MAX: usize = 4000;
/// `revoked`: at most this many entries.
pub const REVOKED_MAX: usize = 512;
/// `files`: at most this many entries.
pub const FILES_MAX: usize = 64;
/// `seq` is below 2^53.
pub const SEQ_LIMIT: u64 = 1 << 53;
/// The release file host (Cloudflare R2 behind the custom domain).
#[cfg(not(feature = "staging"))]
pub const PKG_HOST: &str = "pkg.pyrovision.app";
/// The release file host (Cloudflare R2 behind the custom domain).
#[cfg(feature = "staging")]
pub const PKG_HOST: &str = staging_pin(
    option_env!("PYROVISION_STAGING_PKG_HOST"),
    "pkg.pyrovision.app",
);
/// The GitHub owner whose pages and release assets a manifest may name.
#[cfg(not(feature = "staging"))]
pub const GITHUB_OWNER: &str = "Pyrovisionstreamer";
/// The GitHub owner whose pages and release assets a manifest may name.
#[cfg(feature = "staging")]
pub const GITHUB_OWNER: &str = staging_pin(
    option_env!("PYROVISION_STAGING_GITHUB_OWNER"),
    "Pyrovisionstreamer",
);
/// The one repo whose release assets a manifest may name.
#[cfg(not(feature = "staging"))]
pub const GITHUB_PUBLIC_REPO: &str = "pyrovision-releases";
/// The one repo whose release assets a manifest may name.
#[cfg(feature = "staging")]
pub const GITHUB_PUBLIC_REPO: &str = staging_pin(
    option_env!("PYROVISION_STAGING_GITHUB_REPO"),
    "pyrovision-releases",
);

/// The repos `targets.github_repo` may name: drops and public releases share one.
pub const TARGET_REPOS: &[&str] = &[GITHUB_PUBLIC_REPO];

/// The file kinds Host M knows. Others are listed, never installed.
pub const KNOWN_FILE_KINDS: &[&str] = &[
    "msi",
    "msi-store",
    "setup-exe",
    "apk",
    "aab",
    "arch-pkg",
    "deb",
    "rpm",
    "source-bundle",
    "engine-source",
    "tv-source",
    "host-licence",
    "keyring-pkg",
];

/// A release channel: its own manifest, its own `(root_version, seq)` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Channel {
    Testers,
    Public,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Testers, Channel::Public];

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Testers => "testers",
            Channel::Public => "public",
        }
    }

    /// Its manifest's file name (`testers.json`).
    pub fn file(self) -> String {
        format!("{}.json", self.as_str())
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "testers" => Some(Channel::Testers),
            "public" => Some(Channel::Public),
            _ => None,
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ------------------------------------------------------------------ bytes and JSON

/// The byte rules of section 1.1 (also used for `root.json`): at most `max` bytes, UTF-8, no
/// BOM, no NUL. Returns the text.
pub fn check_bytes(bytes: &[u8], max: usize) -> Result<&str, String> {
    if bytes.len() > max {
        return Err(format!("larger than {max} bytes"));
    }
    if bytes.starts_with(b"\xef\xbb\xbf") {
        return Err("starts with a BOM".into());
    }
    if bytes.contains(&0) {
        return Err("contains a NUL byte".into());
    }
    std::str::from_utf8(bytes).map_err(|_| "not UTF-8".into())
}

/// Walks the JSON text and refuses a key that appears twice in one object, at any depth.
/// Builds nothing (no `serde_json::Value`); trailing text is refused too.
pub fn refuse_duplicate_keys(text: &str) -> Result<(), String> {
    let mut de = serde_json::Deserializer::from_str(text);
    NoDuplicates
        .deserialize(&mut de)
        .and_then(|()| de.end())
        .map_err(|e| format!("not strict JSON ({e})"))
}

struct NoDuplicates;

impl<'de> DeserializeSeed<'de> for NoDuplicates {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(NoDuplicates)
    }
}

impl<'de> Visitor<'de> for NoDuplicates {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(NoDuplicates)?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut keys = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(de::Error::custom("a duplicate key"));
            }
            map.next_value_seed(NoDuplicates)?;
        }
        Ok(())
    }
}

/// A field that must be present and may be `null` (serde would take a missing `Option` as
/// `None`; this refuses it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullableStr(pub Option<String>);

impl<'de> Deserialize<'de> for NullableStr {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NullableStr;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a string or null")
            }
            fn visit_str<E>(self, s: &str) -> Result<NullableStr, E> {
                Ok(NullableStr(Some(s.to_string())))
            }
            fn visit_unit<E>(self) -> Result<NullableStr, E> {
                Ok(NullableStr(None))
            }
        }
        // deserialize_any: a missing field errors here instead of becoming `None`.
        d.deserialize_any(V)
    }
}

/// Duplicate-refusing walk, then the typed parse.
pub fn strict_parse<T: de::DeserializeOwned>(text: &str) -> Result<T, String> {
    refuse_duplicate_keys(text)?;
    serde_json::from_str(text).map_err(|e| format!("bad field ({e})"))
}

/// `YYYY-MM-DDTHH:MM:SSZ`, a real calendar date and time (no leap second, no fraction).
pub fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<u32> {
        b[r].iter().try_fold(0u32, |n, &c| {
            c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0'))
        })
    };
    let seps = b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && b[13] == b':' && b[16] == b':';
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) = (
        digits(0..4),
        digits(5..7),
        digits(8..10),
        digits(11..13),
        digits(14..16),
        digits(17..19),
    ) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    seps && b[19] == b'Z' && (1..=days).contains(&d) && h < 24 && mi < 60 && se < 60
}

pub fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ------------------------------------------------------------------ versions (section 6)

/// `X.Y.Z` (public) or `X.Y.Z-eNN` (a drop, NN 01-98).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub x: u64,
    pub y: u64,
    pub z: u64,
    /// `Some(NN)` for a drop.
    pub drop: Option<u64>,
}

impl Version {
    /// Parses the design's regex
    /// `^(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)(-e(0[1-9]|[1-8][0-9]|9[0-8]))?$`
    /// with X at most 2099.
    pub fn parse(s: &str) -> Option<Version> {
        fn num(p: &str, max_len: usize) -> Option<u64> {
            let ok = !p.is_empty()
                && p.len() <= max_len
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'));
            ok.then(|| p.parse().ok()).flatten()
        }
        let (main, drop) = match s.split_once("-e") {
            Some((m, nn)) => {
                let ok = nn.len() == 2 && nn.bytes().all(|b| b.is_ascii_digit());
                let n: u64 = if ok { nn.parse().ok()? } else { return None };
                if !(1..=98).contains(&n) {
                    return None;
                }
                (m, Some(n))
            }
            None => (s, None),
        };
        let mut parts = main.split('.');
        let (Some(x), Some(y), Some(z), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let v = Version {
            x: num(x, 4)?,
            y: num(y, 2)?,
            z: num(z, 2)?,
            drop,
        };
        (v.x <= 2099).then_some(v)
    }

    /// `X·10⁶ + Y·10⁴ + Z·10² + NN`, NN = 99 for a public release.
    pub fn code(&self) -> u64 {
        self.x * 1_000_000 + self.y * 10_000 + self.z * 100 + self.drop.unwrap_or(99)
    }
}

/// The `versionCode` of an installed Linux package version (section 6 table): Arch
/// `2:X.Y.ZeNN-<rel>` / `2:X.Y.Z-<rel>`, deb and rpm `X.Y.Z~eNN-<rel>` / `X.Y.Z-<rel>`
/// (an epoch is allowed and ignored on deb and rpm).
pub fn code_from_package_version(v: &str) -> Option<u64> {
    let (upstream, _rel) = v.rsplit_once('-')?;
    let upstream = match upstream.split_once(':') {
        Some((epoch, rest)) if epoch.bytes().all(|b| b.is_ascii_digit()) => rest,
        Some(_) => return None,
        None => upstream,
    };
    let form = match upstream.find(['~', 'e']) {
        Some(i) => {
            let (main, tail) = upstream.split_at(i);
            // Arch has no separator before `e`; deb and rpm use `~e`.
            let nn = tail.strip_prefix("~e").or_else(|| tail.strip_prefix('e'))?;
            format!("{main}-e{nn}")
        }
        None => upstream.to_string(),
    };
    Version::parse(&form).map(|v| v.code())
}

// ------------------------------------------------------------------ the manifest

#[derive(Deserialize)]
struct SchemaOnly {
    schema: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    #[serde(rename = "type")]
    ty: String,
    channel: String,
    kind: String,
    version: String,
    version_code: u64,
    seq: u64,
    #[serde(rename = "root_version")]
    root_version: u64,
    date: String,
    source: RawSource,
    notes: String,
    #[serde(rename = "page_url")]
    page_url: String,
    targets: RawTargets,
    revoked: Vec<RawRevoked>,
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawSource {
    gitea_commit: String,
    export_tree: String,
    export_sha256: String,
}

#[derive(Deserialize)]
struct RawTargets {
    github_repo: String,
    play_track: NullableStr,
    store: bool,
    linux_repo: NullableStr,
    export: bool,
    site: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRevoked {
    version_code: u64,
    version: String,
    date: String,
}

#[derive(Deserialize)]
struct RawFile {
    name: String,
    size: u64,
    sha256: String,
    kind: String,
    platform: String,
    urls: Vec<String>,
}

/// One withdrawn release (section 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revoked {
    pub version_code: u64,
    pub version: String,
    pub date: String,
}

/// One payload of a release (`files[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub kind: String,
    pub platform: String,
    pub urls: Vec<String>,
}

impl ReleaseFile {
    /// A kind Host M knows (an unknown kind is listed, never installed).
    pub fn kind_is_known(&self) -> bool {
        KNOWN_FILE_KINDS.contains(&self.kind.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targets {
    pub github_repo: String,
    pub play_track: Option<String>,
    pub store: bool,
    pub linux_repo: Option<String>,
    pub export: bool,
    pub site: bool,
}

/// A parsed, checked `release.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub channel: Channel,
    pub version: String,
    pub version_code: u64,
    pub seq: u64,
    pub root_version: u64,
    pub date: String,
    pub gitea_commit: String,
    pub export_tree: String,
    pub export_sha256: String,
    pub notes: String,
    pub page_url: String,
    pub targets: Targets,
    pub revoked: Vec<Revoked>,
    pub files: Vec<ReleaseFile>,
}

impl Manifest {
    /// The order of manifests: `(root_version, seq)`.
    pub fn pair(&self) -> (u64, u64) {
        (self.root_version, self.seq)
    }

    pub fn file(&self, name: &str) -> Option<&ReleaseFile> {
        self.files.iter().find(|f| f.name == name)
    }
}

#[cfg(test)]
thread_local! {
    /// How many times [`parse_manifest`] ran on this thread (vector 47).
    pub(crate) static PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Parses manifest bytes whose signature already passed, and applies every rule of sections
/// 1.1 and 1.2. `channel` is the channel of the path the bytes came from.
pub fn parse_manifest(bytes: &[u8], channel: Channel) -> Result<Manifest, String> {
    #[cfg(test)]
    PARSE_CALLS.with(|c| c.set(c.get() + 1));
    let text = check_bytes(bytes, MAX_MANIFEST_BYTES)?;
    // The schema first, through the same duplicate-refusing walk.
    let schema: SchemaOnly = strict_parse(text)?;
    if schema.schema != SCHEMA {
        return Err(format!(
            "manifest schema {} (this Host reads {SCHEMA}); update the Host by hand",
            schema.schema
        ));
    }
    let raw: RawManifest = strict_parse(text)?;
    validate(raw, channel)
}

fn validate(raw: RawManifest, path_channel: Channel) -> Result<Manifest, String> {
    if raw.ty != TYPE {
        return Err(format!("type is not {TYPE}"));
    }
    let channel = Channel::from_str(&raw.channel).ok_or("unknown channel")?;
    if channel != path_channel {
        return Err(format!("a {channel} manifest at the {path_channel} path"));
    }
    let want_kind = match channel {
        Channel::Testers => "drop",
        Channel::Public => "public",
    };
    if raw.kind != want_kind {
        return Err(format!("kind {:?} on the {channel} channel", raw.kind));
    }
    let version = Version::parse(&raw.version).ok_or("bad version")?;
    if version.drop.is_some() != (channel == Channel::Testers) {
        return Err("the version's form does not match the kind".into());
    }
    if version.code() != raw.version_code {
        return Err("versionCode does not match version".into());
    }
    if !(1..SEQ_LIMIT).contains(&raw.seq) {
        return Err("seq out of range".into());
    }
    if raw.root_version < 1 {
        return Err("root_version out of range".into());
    }
    if !valid_date(&raw.date) {
        return Err("bad date".into());
    }
    let s = &raw.source;
    let commit_like = |h: &str| is_lower_hex(h, 40) || is_lower_hex(h, 64);
    if !commit_like(&s.gitea_commit)
        || !commit_like(&s.export_tree)
        || !is_lower_hex(&s.export_sha256, 64)
    {
        return Err("bad source".into());
    }
    if raw.notes.chars().count() > NOTES_MAX {
        return Err("notes too long".into());
    }
    if raw.notes.chars().any(|c| c != '\n' && spoofs_text(c)) {
        return Err("notes with a control, bidi or zero-width character".into());
    }
    let page = checked_url(&raw.page_url, PAGE_HOSTS).map_err(|e| format!("page_url: {e}"))?;
    if !page.path().starts_with(&format!("/{GITHUB_OWNER}/")) {
        return Err(format!("page_url outside /{GITHUB_OWNER}/"));
    }
    let t = &raw.targets;
    let one_of = |v: &Option<String>, ok: &[&str]| v.as_deref().is_none_or(|v| ok.contains(&v));
    if !TARGET_REPOS.contains(&t.github_repo.as_str())
        || !one_of(&t.play_track.0, &["internal"])
        || !one_of(&t.linux_repo.0, &["testing", "stable"])
    {
        return Err("bad targets".into());
    }
    if raw.revoked.len() > REVOKED_MAX {
        return Err("too many revoked entries".into());
    }
    let mut revoked = Vec::with_capacity(raw.revoked.len());
    for r in raw.revoked {
        let ok = Version::parse(&r.version).is_some_and(|v| v.code() == r.version_code)
            && valid_date(&r.date);
        if !ok {
            return Err("bad revoked entry".into());
        }
        revoked.push(Revoked {
            version_code: r.version_code,
            version: r.version,
            date: r.date,
        });
    }
    if raw.files.is_empty() || raw.files.len() > FILES_MAX {
        return Err("files: 1 to 64 entries".into());
    }
    let mut names = HashSet::new();
    let mut files = Vec::with_capacity(raw.files.len());
    for f in raw.files {
        check_file(&f, &raw.version, channel)?;
        if !names.insert(f.name.clone()) {
            return Err(format!("file {} listed twice", f.name));
        }
        files.push(ReleaseFile {
            name: f.name,
            size: f.size,
            sha256: f.sha256,
            kind: f.kind,
            platform: f.platform,
            urls: f.urls,
        });
    }
    let mut bundles = files.iter().filter(|f| f.kind == "source-bundle");
    match (bundles.next(), bundles.next()) {
        (Some(b), None) if b.sha256 == s.export_sha256 => {}
        _ => return Err("source.export_sha256 must be the one source-bundle's sha256".into()),
    }
    Ok(Manifest {
        channel,
        version: raw.version,
        version_code: raw.version_code,
        seq: raw.seq,
        root_version: raw.root_version,
        date: raw.date,
        gitea_commit: raw.source.gitea_commit,
        export_tree: raw.source.export_tree,
        export_sha256: raw.source.export_sha256,
        notes: raw.notes,
        page_url: page.as_str().to_string(),
        targets: Targets {
            github_repo: raw.targets.github_repo,
            play_track: raw.targets.play_track.0,
            store: raw.targets.store,
            linux_repo: raw.targets.linux_repo.0,
            export: raw.targets.export,
            site: raw.targets.site,
        },
        revoked,
        files,
    })
}

/// `name`: 1-128 bytes of `[A-Za-z0-9._-]`, not starting with `.` or `-` (so no `:`, no `+`,
/// no path).
pub fn valid_file_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.starts_with(['.', '-'])
}

fn valid_platform(p: &str) -> bool {
    match p {
        "windows-x64" | "linux-x86_64-arch" | "debian-13-amd64" | "android" | "any" => true,
        _ => p
            .strip_prefix("fedora-")
            .and_then(|r| r.strip_suffix("-x86_64"))
            .is_some_and(|nn| nn.len() == 2 && nn.bytes().all(|b| b.is_ascii_digit())),
    }
}

fn check_file(f: &RawFile, version: &str, channel: Channel) -> Result<(), String> {
    if !valid_file_name(&f.name) {
        return Err(format!("bad file name {:?}", f.name));
    }
    if f.size < 1 {
        return Err(format!("size of {} is 0", f.name));
    }
    if !is_lower_hex(&f.sha256, 64) {
        return Err(format!("bad sha256 for {}", f.name));
    }
    if f.kind.is_empty()
        || f.kind.len() > 32
        || !f.kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
    {
        return Err(format!("bad kind for {}", f.name));
    }
    if !valid_platform(&f.platform) {
        return Err(format!("bad platform for {}", f.name));
    }
    if f.urls.is_empty() || f.urls.len() > 3 {
        return Err(format!("{}: 1 to 3 urls", f.name));
    }
    for u in &f.urls {
        pinned_url(u, &f.name, version, channel).map_err(|e| format!("url of {}: {e}", f.name))?;
    }
    Ok(())
}

/// A file URL on the pins (section 1.2 `urls`): `https://pkg.pyrovision.app/releases/<version>/<name>`
/// or `…/source/<name>`, or (public channel only) the releases repo's asset
/// `https://github.com/Pyrovisionstreamer/pyrovision-releases/releases/download/<tag>/<name>`.
/// Already in its normal form (the URL parser changes nothing), no query, no fragment.
pub fn pinned_url(u: &str, name: &str, version: &str, channel: Channel) -> Result<(), String> {
    let hosts: &[&str] = match channel {
        // Drop manifests list only R2 urls (section 1.2, M11).
        Channel::Testers => &[PKG_HOST],
        Channel::Public => &[PKG_HOST, "github.com"],
    };
    let url = checked_url(u, hosts)?;
    if url.as_str() != u || url.query().is_some() || url.fragment().is_some() {
        return Err("not a plain URL".into());
    }
    let segs: Vec<&str> = url.path_segments().map(|s| s.collect()).unwrap_or_default();
    let ok = match url.host_str() {
        Some(PKG_HOST) => segs == ["releases", version, name] || segs == ["source", name],
        Some("github.com") => {
            segs.len() == 6
                && segs[..4] == [GITHUB_OWNER, GITHUB_PUBLIC_REPO, "releases", "download"]
                && valid_file_name(segs[4])
                && segs[5] == name
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err("a path off the pins".into())
    }
}

// ------------------------------------------------------------------ signature + parse

/// A manifest that passed the signature check and every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedManifest {
    pub manifest: Manifest,
    /// The signing key's id in root K (`Y1`).
    pub key_id: String,
    /// SHA-256 (hex) of the signing key's OpenSSH blob: the key itself, whatever its id.
    pub key_sha256: String,
    /// SHA-256 (hex) of the exact bytes.
    pub sha256: String,
}

/// SHA-256 of a key's blob, hex.
pub fn key_sha256(key: &AllowedKey) -> String {
    hex(&Sha256::digest(key.blob()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Section 2 steps 1-8 and 4.3 "valid": the signature over the exact bytes by a release key
/// of root K (`release_keys`, root version `k`), then the parse, then `root_version` at most
/// K and the channel of the path.
pub fn verify_manifest(
    bytes: &[u8],
    sig: &[u8],
    channel: Channel,
    release_keys: &[AllowedKey],
    k: u64,
) -> Result<VerifiedManifest, String> {
    if bytes.len() > MAX_MANIFEST_BYTES || sig.len() > MAX_SIG_BYTES {
        return Err("over the size cap".into());
    }
    let sig = std::str::from_utf8(sig).map_err(|_| "signature is not text")?;
    let by = release_sig::verify_release_sig(bytes, sig, release_keys)
        .map_err(|e| format!("signature: {e}"))?;
    let manifest = parse_manifest(bytes, channel)?;
    if manifest.root_version > k {
        return Err(format!(
            "root_version {} above the newest root {k}",
            manifest.root_version
        ));
    }
    Ok(VerifiedManifest {
        manifest,
        key_id: by.name,
        key_sha256: key_sha256(&release_keys[by.index]),
        sha256: hex(&Sha256::digest(bytes)),
    })
}

// ------------------------------------------------------------------ downloads

/// Checks a download as it arrives against its `files[]` entry: stops as soon as more than
/// `size` bytes came (vector 31), and at the end needs exactly `size` bytes with the listed
/// SHA-256 (vector 30). Nothing may use the bytes before [`FileCheck::finish`] passes.
pub struct FileCheck {
    size: u64,
    sha256: String,
    seen: u64,
    hash: Sha256,
}

impl FileCheck {
    pub fn new(entry: &ReleaseFile) -> Self {
        FileCheck {
            size: entry.size,
            sha256: entry.sha256.clone(),
            seen: 0,
            hash: Sha256::new(),
        }
    }

    /// One more piece; an error means: stop the download.
    pub fn update(&mut self, chunk: &[u8]) -> Result<(), String> {
        self.seen += chunk.len() as u64;
        if self.seen > self.size {
            return Err(format!("larger than the listed {} bytes", self.size));
        }
        self.hash.update(chunk);
        Ok(())
    }

    pub fn finish(self) -> Result<(), String> {
        if self.seen != self.size {
            return Err(format!("{} bytes, {} listed", self.seen, self.size));
        }
        if hex(&self.hash.finalize()) != self.sha256 {
            return Err("SHA-256 does not match the manifest".into());
        }
        Ok(())
    }
}

/// The check of downloaded bytes against a `files[]` entry (size and SHA-256).
pub fn verify_downloaded_bytes(entry: &ReleaseFile, bytes: &[u8]) -> Result<(), String> {
    let mut c = FileCheck::new(entry);
    c.update(bytes)?;
    c.finish()
}

/// Checks a downloaded file on disk; on any mismatch the file is deleted (nothing may install
/// it).
pub fn verify_file_at(entry: &ReleaseFile, path: &Path) -> Result<(), String> {
    use std::io::Read;
    let result = (|| {
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut c = FileCheck::new(entry);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            c.update(&buf[..n])?;
        }
        c.finish()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::release_sig::testkit;

    pub(crate) const FIXTURES: &str =
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/release_json");

    pub(crate) fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap()
    }

    /// The drop example of section 1.3 (real file, made-up hashes).
    pub(crate) fn drop_json() -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str(&fixture("drop.json")).unwrap()
    }

    /// Writes a test manifest as the sign box would (2-space indent, final LF).
    pub(crate) fn write(v: &serde_json::Map<String, serde_json::Value>) -> Vec<u8> {
        let mut s = serde_json::to_string_pretty(v).unwrap();
        s.push('\n');
        s.into_bytes()
    }

    fn parse(v: &serde_json::Map<String, serde_json::Value>) -> Result<Manifest, String> {
        parse_manifest(&write(v), Channel::Testers)
    }

    fn set(
        v: &mut serde_json::Map<String, serde_json::Value>,
        path: &[&str],
        val: serde_json::Value,
    ) {
        let mut cur = v;
        for p in &path[..path.len() - 1] {
            cur = cur.get_mut(*p).unwrap().as_object_mut().unwrap();
        }
        cur.insert(path[path.len() - 1].to_string(), val);
    }

    fn file0(
        v: &mut serde_json::Map<String, serde_json::Value>,
    ) -> &mut serde_json::Map<String, serde_json::Value> {
        v.get_mut("files").unwrap()[0].as_object_mut().unwrap()
    }

    #[test]
    fn v26_kind_channel_mismatch_refused() {
        let mut v = drop_json();
        set(&mut v, &["kind"], "public".into());
        assert!(parse(&v).unwrap_err().contains("kind"));
        // A public-form version on the testers channel.
        let mut v = drop_json();
        set(&mut v, &["version"], "0.2.5".into());
        set(&mut v, &["versionCode"], 20599.into());
        assert!(parse(&v).is_err());
    }

    #[test]
    fn v27_version_code_mismatch_refused() {
        let mut v = drop_json();
        set(&mut v, &["versionCode"], 20502.into());
        assert!(parse(&v).unwrap_err().contains("versionCode"));
    }

    #[test]
    fn v25_channel_inside_must_match_path() {
        let bytes = write(&drop_json());
        assert!(parse_manifest(&bytes, Channel::Public).is_err());
        let public = fixture("public.json");
        assert!(parse_manifest(public.as_bytes(), Channel::Testers).is_err());
        assert!(parse_manifest(public.as_bytes(), Channel::Public).is_ok());
    }

    #[test]
    fn v32_url_off_the_pins_refuses_the_manifest() {
        let name = "Pyrovision-Host-0.2.5-e01-x64.msi";
        let bad = [
            format!("https://evil.example/releases/0.2.5-e01/{name}"),
            format!("https://github.com/someone/pyrovision/releases/download/x/{name}"),
            format!("https://user@pkg.pyrovision.app/releases/0.2.5-e01/{name}"),
            format!("https://pkg.pyrovision.app:443/releases/0.2.5-e01/{name}"),
            format!("https://pkg.pyrovision.app:8443/releases/0.2.5-e01/{name}"),
            format!("http://pkg.pyrovision.app/releases/0.2.5-e01/{name}"),
            "https://pkg.pyrovision.app/releases/0.2.5-e01/other.msi".to_string(),
            format!("https://pkg.pyrovision.app/releases/0.2.4/{name}"),
            format!("https://pkg.pyrovision.app/releases/0.2.5-e01/{name}?x=1"),
            format!("https://pkg.pyrovision.app/releases/x/../0.2.5-e01/{name}"),
            format!("https://PKG.pyrovision.app/releases/0.2.5-e01/{name}"),
        ];
        for u in bad {
            let mut v = drop_json();
            // The bad url as the second url of the first file: the whole manifest goes.
            let good = file0(&mut v)["urls"][0].clone();
            file0(&mut v).insert("urls".into(), serde_json::json!([good, u]));
            assert!(parse(&v).is_err(), "{u}");
        }
        // The releases repo's asset is fine on the public channel, not on a drop.
        let gh = format!(
            "https://github.com/Pyrovisionstreamer/pyrovision-releases/releases/download/v0.2.5/{name}"
        );
        assert!(pinned_url(&gh, name, "0.2.5", Channel::Public).is_ok());
        assert!(pinned_url(&gh, name, "0.2.5-e01", Channel::Testers).is_err());
        // The source repo has no release assets.
        let source = gh.replace("/pyrovision-releases/", "/pyrovision/");
        assert!(pinned_url(&source, name, "0.2.5", Channel::Public).is_err());
        let src = "https://pkg.pyrovision.app/source/x.tar.gz";
        assert!(pinned_url(src, "x.tar.gz", "0.2.5", Channel::Testers).is_ok());
    }

    #[test]
    fn v35_duplicate_keys_refused_at_every_level() {
        let text = String::from_utf8(write(&drop_json())).unwrap();
        let cases = [
            text.replacen("\"seq\":", "\"seq\": 4, \"seq\":", 1),
            text.replacen("\"name\":", "\"name\": \"x.msi\", \"name\":", 1),
            text.replacen(
                "\"gitea_commit\":",
                "\"gitea_commit\": \"x\", \"gitea_commit\":",
                1,
            ),
            text.replacen(
                "\"github_repo\":",
                "\"github_repo\": \"x\", \"github_repo\":",
                1,
            ),
            // An unknown key twice is still a duplicate.
            text.replacen("\"seq\":", "\"x\": 1, \"x\": 2, \"seq\":", 1),
            // The schema pre-check refuses it too.
            text.replacen("\"schema\":", "\"schema\": 2, \"schema\":", 1),
        ];
        for c in cases {
            assert_ne!(c, text);
            let e = parse_manifest(c.as_bytes(), Channel::Testers).unwrap_err();
            assert!(e.contains("duplicate"), "{e}");
        }
        assert!(parse_manifest(text.as_bytes(), Channel::Testers).is_ok());
    }

    #[test]
    fn v36_schema_3_update_by_hand() {
        let mut v = drop_json();
        set(&mut v, &["schema"], 3.into());
        assert!(parse(&v).unwrap_err().contains("update the Host by hand"));
        set(&mut v, &["schema"], 1.into());
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        set(&mut v, &["type"], "pyrovision-root".into());
        assert!(parse(&v).is_err());
    }

    #[test]
    fn v37_notes_with_bidi_or_control_refused() {
        for bad in ["a\u{202e}b", "a\u{7}b", "a\rb", "a\tb", "a\u{200b}b"] {
            let mut v = drop_json();
            set(&mut v, &["notes"], bad.into());
            assert!(parse(&v).is_err(), "{bad:?}");
        }
        let mut v = drop_json();
        set(&mut v, &["notes"], "line one\nline two, é".into());
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn a_release_without_windows_files_parses() {
        let m = parse_manifest(fixture("drop-linux-tv.json").as_bytes(), Channel::Testers).unwrap();
        assert!(m.files.iter().all(ReleaseFile::kind_is_known));
        assert!(m.files.iter().all(|f| f.platform != "windows-x64"));
        for kind in ["arch-pkg", "engine-source", "apk", "tv-source"] {
            assert_eq!(
                m.files.iter().filter(|f| f.kind == kind).count(),
                1,
                "{kind}"
            );
        }
    }

    #[test]
    fn v51_both_examples_parse() {
        let d = parse_manifest(fixture("drop.json").as_bytes(), Channel::Testers).unwrap();
        assert_eq!(
            (d.version.as_str(), d.version_code, d.pair()),
            ("0.2.5-e01", 20501, (1, 3))
        );
        assert!(d.files.iter().any(|f| f.urls[0].contains("/source/")));
        let p = parse_manifest(fixture("public.json").as_bytes(), Channel::Public).unwrap();
        assert_eq!((p.version_code, p.pair()), (20599, (1, 9)));
        assert_eq!(
            p.file("Pyrovision-Host-0.2.5-x64.msi").unwrap().urls.len(),
            2
        );
    }

    #[test]
    fn v52_name_with_colon_or_plus_refused() {
        for bad in [
            "a:b.msi",
            "a+b.msi",
            ".hidden",
            "-x",
            "a/b",
            "",
            &"a".repeat(129),
        ] {
            assert!(!valid_file_name(bad), "{bad}");
            let mut v = drop_json();
            file0(&mut v).insert("name".into(), bad.into());
            assert!(parse(&v).is_err(), "{bad}");
        }
        assert!(valid_file_name("pyrovision-0.2.5e01-1-x86_64.pkg.tar.zst"));
    }

    /// The names `make-release-json.py` of the releases repo writes, for both channels.
    #[test]
    fn github_repo_is_the_releases_repo() {
        assert_eq!(
            (GITHUB_OWNER, TARGET_REPOS),
            ("Pyrovisionstreamer", &["pyrovision-releases"][..])
        );
        for old in ["pyrovision", "pyrovision-testers", "pyrovision-updates"] {
            let mut v = drop_json();
            assert!(parse(&v).is_ok());
            v["targets"]["github_repo"] = old.into();
            assert!(parse(&v).is_err(), "{old}");
        }
    }

    #[test]
    fn v53_private_testers_repo_url_refused() {
        let mut v = drop_json();
        let name = file0(&mut v)["name"].as_str().unwrap().to_string();
        let u = format!("https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/download/drop-0.2.5-e01/{name}");
        file0(&mut v).insert("urls".into(), serde_json::json!([u]));
        assert!(parse(&v).is_err());
        // Not on the public channel either.
        assert!(pinned_url(&u, &name, "0.2.5", Channel::Public).is_err());
    }

    #[test]
    fn v56_integers_and_required_fields() {
        let text = String::from_utf8(write(&drop_json())).unwrap();
        for seq in [
            "0",
            "-1",
            "9007199254740992",
            "7.0",
            "\"7\"",
            "7e0",
            "-0",
            "null",
        ] {
            let t = text.replacen("\"seq\": 3,", &format!("\"seq\": {seq},"), 1);
            assert!(
                parse_manifest(t.as_bytes(), Channel::Testers).is_err(),
                "{seq}"
            );
        }
        let t = text.replacen("\"seq\": 3,", "\"seq\": 9007199254740991,", 1);
        assert!(parse_manifest(t.as_bytes(), Channel::Testers).is_ok());
        let mut v = drop_json();
        v["targets"].as_object_mut().unwrap().remove("site");
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        set(&mut v, &["targets", "store"], serde_json::Value::Null);
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        set(&mut v, &["source", "export_tree"], serde_json::Value::Null);
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        v["targets"].as_object_mut().unwrap().remove("play_track");
        assert!(parse(&v).is_err(), "absent nullable field");
        let mut v = drop_json();
        set(&mut v, &["targets", "play_track"], serde_json::Value::Null);
        set(&mut v, &["targets", "linux_repo"], serde_json::Value::Null);
        assert!(parse(&v).is_ok());
        // Every top-level field is required.
        for k in drop_json().keys() {
            let mut v = drop_json();
            v.remove(k);
            assert!(parse(&v).is_err(), "{k}");
        }
        // Unknown fields are ignored.
        let mut v = drop_json();
        set(&mut v, &["new_display_text"], "x".into());
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn v57_dates_and_notes_length() {
        for d in [
            "2026-12-10T19:42:07+00:00",
            "2026-02-30T00:00:00Z",
            "2026-12-10T19:42:07.5Z",
            "2026-13-01T00:00:00Z",
            "2026-12-10T24:00:00Z",
            "2026-12-10 19:42:07Z",
        ] {
            let mut v = drop_json();
            set(&mut v, &["date"], d.into());
            assert!(parse(&v).is_err(), "{d}");
        }
        assert!(valid_date("2028-02-29T23:59:59Z"));
        assert!(!valid_date("2100-02-29T00:00:00Z"));
        let mut v = drop_json();
        set(&mut v, &["notes"], "\u{1f3ae}".repeat(NOTES_MAX).into());
        assert!(parse(&v).is_ok());
        set(&mut v, &["notes"], "\u{1f3ae}".repeat(NOTES_MAX + 1).into());
        assert!(parse(&v).is_err());
    }

    #[test]
    fn v65_bad_versions_refused() {
        for v in [
            "0.2.5-e00",
            "0.2.5-e99",
            "00.2.5",
            "2100.0.0",
            "0.100.0",
            "0.2.5.e01",
            "0.2",
            "0.2.5-e1",
            "0.2.5-rc1",
            "0.02.5",
            "v0.2.5",
        ] {
            assert_eq!(Version::parse(v), None, "{v}");
        }
        assert_eq!(Version::parse("2099.99.99").unwrap().code(), 2_099_999_999);
        assert_eq!(Version::parse("0.2.5-e01").unwrap().code(), 20501);
        assert_eq!(Version::parse("0.2.5-e98").unwrap().code(), 20598);
        assert_eq!(Version::parse("0.2.5").unwrap().code(), 20599);
    }

    #[test]
    fn package_versions_map_to_codes() {
        assert_eq!(code_from_package_version("2:0.2.5e01-1"), Some(20501));
        assert_eq!(code_from_package_version("2:0.2.5-3"), Some(20599));
        assert_eq!(code_from_package_version("0.2.5~e02-1"), Some(20502));
        assert_eq!(code_from_package_version("0.2.5-1"), Some(20599));
        for bad in ["2:0.2.5.e01-1", "0.2.5", "x:0.2.5-1", "2:0.2.5e00-1"] {
            assert_eq!(code_from_package_version(bad), None, "{bad}");
        }
    }

    #[test]
    fn byte_rules() {
        let good = write(&drop_json());
        let mut bom = b"\xef\xbb\xbf".to_vec();
        bom.extend_from_slice(&good);
        assert!(parse_manifest(&bom, Channel::Testers)
            .unwrap_err()
            .contains("BOM"));
        let mut nul = good.clone();
        nul.insert(good.len() - 2, 0);
        assert!(parse_manifest(&nul, Channel::Testers).is_err());
        let mut latin1 = good.clone();
        latin1.insert(10, 0xe9);
        assert!(parse_manifest(&latin1, Channel::Testers).is_err());
        let mut big = good.clone();
        big.extend(std::iter::repeat_n(b' ', MAX_MANIFEST_BYTES));
        assert!(parse_manifest(&big, Channel::Testers).is_err());
        let mut trailing = good.clone();
        trailing.extend_from_slice(b"{}");
        assert!(parse_manifest(&trailing, Channel::Testers).is_err());
    }

    #[test]
    fn source_bundle_and_files_rules() {
        let mut v = drop_json();
        set(&mut v, &["source", "export_sha256"], "0".repeat(64).into());
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        let first = v["files"][0].clone();
        v.get_mut("files")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(first);
        assert!(parse(&v).unwrap_err().contains("twice"));
        let mut v = drop_json();
        file0(&mut v).insert("size".into(), 0.into());
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        file0(&mut v).insert("platform".into(), "macos".into());
        assert!(parse(&v).is_err());
        let mut v = drop_json();
        file0(&mut v).insert("kind".into(), "future-thing".into());
        let m = parse(&v).unwrap();
        assert!(!m.files[0].kind_is_known());
        let mut v = drop_json();
        set(&mut v, &["files"], serde_json::json!([]));
        assert!(parse(&v).is_err());
    }

    fn entry(bytes: &[u8]) -> ReleaseFile {
        ReleaseFile {
            name: "f.msi".into(),
            size: bytes.len() as u64,
            sha256: hex(&Sha256::digest(bytes)),
            kind: "msi".into(),
            platform: "windows-x64".into(),
            urls: vec![],
        }
    }

    #[test]
    fn v30_hash_mismatch_deletes_the_file() {
        let dir = std::env::temp_dir().join(format!("pv-v30-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.msi");
        let e = entry(b"the real installer");
        std::fs::write(&path, b"the real installer").unwrap();
        assert!(verify_file_at(&e, &path).is_ok());
        assert!(path.exists());
        std::fs::write(&path, b"the evil installer").unwrap();
        assert!(verify_file_at(&e, &path).is_err());
        assert!(!path.exists(), "a mismatching file is deleted");
        assert!(verify_downloaded_bytes(&e, b"the evil installer").is_err());
        assert!(verify_downloaded_bytes(&e, b"the real installer").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v31_download_stops_past_the_size() {
        let e = entry(b"0123456789");
        let mut c = FileCheck::new(&e);
        assert!(c.update(b"01234").is_ok());
        assert!(c.update(b"56789").is_ok());
        assert!(c.update(b"x").is_err(), "one byte past the size stops it");
        let mut c = FileCheck::new(&e);
        c.update(b"01234").unwrap();
        assert!(c.finish().is_err(), "short");
    }

    #[test]
    fn signature_first_then_parse() {
        let keys = [AllowedKey::from_openssh(
            "Y1",
            &testkit::sk_line(1, release_sig::RELEASE_APPLICATION),
        )
        .unwrap()];
        let bytes = write(&drop_json());
        let sig = testkit::sign_release(1, &bytes);
        let v = verify_manifest(&bytes, sig.as_bytes(), Channel::Testers, &keys, 1).unwrap();
        assert_eq!(v.key_id, "Y1");
        assert_eq!(v.sha256, hex(&Sha256::digest(&bytes)));
        // root_version above K.
        assert!(verify_manifest(&bytes, sig.as_bytes(), Channel::Testers, &keys, 0).is_err());
        // A bad signature: never parsed.
        let before = PARSE_CALLS.with(|c| c.get());
        let other = testkit::sign_release(2, &bytes);
        assert!(verify_manifest(&bytes, other.as_bytes(), Channel::Testers, &keys, 1).is_err());
        assert_eq!(PARSE_CALLS.with(|c| c.get()), before);
    }
}
