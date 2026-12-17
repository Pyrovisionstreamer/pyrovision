//! "Send a report…" (Settings and Health): the tester's way to send the diagnostics bundle
//! (decided 2026-11-01; nothing is collected by us or sent to us).
//!
//! 1. [`Reports::prepare`] collects the `--diagnostics` bundle in memory
//!    (`diagnostics::collect`): the same files, secrets left out the same way.
//! 2. The user sees every file, its size and its whole text as it will be saved, and the
//!    personal details found by kind; every kind is removed unless they untick it
//!    ([`Reports::preview`], [`Reports::file`]).
//! 3. [`Reports::save`] writes one zip under the Host's state folder,
//!    `reports/pyrovision-report-<UTC time>.zip`, which the user can find and attach.
//! 4. [`Reports::open_form`] opens the browser at the new-issue form of the build's
//!    [`ReportTarget`] (a tester build: the private tester repo; a public build: the public
//!    repository's issues, decided 2026-10-25), prefilled with versions, OS, GPU vendor,
//!    what was removed and the file to attach ([`issue_url`]: only that form, query-encoded,
//!    under [`MAX_URL_BYTES`]).
//!    [`Reports::show_file`] opens the reports folder.
//!
//! The Host never uploads anything, and no token or credential ships in it: the tester
//! attaches the file to the issue themselves, signed in to GitHub as themselves.

use crate::diagnostics::{self, BundleFile, Personal, RedactGroup, Redactor};
use crate::error::{Error, Result};
use crate::host::Host;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use url::Url;

/// The private GitHub repository a tester build's reports go to (testers get Read access,
/// which can open issues and attach files).
pub const REPORT_REPO: &str = "Pyrovisionstreamer/pyrovision-tester-reports";
/// The only page a tester build opens for a report.
pub const ISSUE_FORM: &str =
    "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new";
/// The issue form's file in either repository: `.github/ISSUE_TEMPLATE/report.yml` (the same
/// field ids in both).
pub const ISSUE_TEMPLATE: &str = "report.yml";
/// The public repository ("owner/name") whose issues a public build's reports go to: from
/// `PYROVISION_PUBLIC_URL` at build time (core/build.rs). A build that isn't public
/// holds [`PUBLIC_REPO_PLACEHOLDER`] and never uses it.
// TODO(release sitting): give the release builds and the Arch PKGBUILD
// PYROVISION_PUBLIC_BUILD=1 together with PYROVISION_PUBLIC_URL; a public build without the
// URL (or with the placeholder) refuses to build.
pub const PUBLIC_REPORT_REPO: &str = env!("PYROVISION_PUBLIC_REPO");
/// What [`PUBLIC_REPORT_REPO`] holds in a build that isn't public (core/build.rs).
pub const PUBLIC_REPO_PLACEHOLDER: &str = "OWNER/REPOSITORY";
/// This is a public build: built with `PYROVISION_PUBLIC_BUILD=1` (core/build.rs).
pub const PUBLIC_BUILD: bool = cfg!(pyrovision_public);

#[cfg(pyrovision_public)]
const fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}
#[cfg(pyrovision_public)]
const _: () = assert!(
    !same(
        PUBLIC_REPORT_REPO.as_bytes(),
        PUBLIC_REPO_PLACEHOLDER.as_bytes()
    ),
    "a public build needs PYROVISION_PUBLIC_URL, the public repository (core/build.rs)"
);

/// Where "Open form" goes: one GitHub repository's new-issue form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportTarget {
    /// `owner/name` on github.com.
    pub repo: &'static str,
    /// Its issues are public (a public build), not the private tester repo's.
    pub public: bool,
}

impl ReportTarget {
    /// A tester build's: the private tester repo.
    pub const TESTER: ReportTarget = ReportTarget {
        repo: REPORT_REPO,
        public: false,
    };

    /// A public repository's issues.
    pub const fn public(repo: &'static str) -> ReportTarget {
        ReportTarget { repo, public: true }
    }

    /// This build's: [`PUBLIC_REPORT_REPO`] in a public build, else [`Self::TESTER`].
    pub fn current() -> ReportTarget {
        if PUBLIC_BUILD {
            Self::public(PUBLIC_REPORT_REPO)
        } else {
            Self::TESTER
        }
    }

    /// The new-issue form's address, without a query.
    pub fn form(&self) -> String {
        format!("https://github.com/{}/issues/new", self.repo)
    }
}
/// The prefilled form's URL stays under this (browsers and GitHub take more, but a long
/// URL is a sign something went in that shouldn't).
pub const MAX_URL_BYTES: usize = 6 * 1024;
/// The reports' folder under the Host's state folder.
pub const REPORTS_DIR: &str = "reports";
/// A save keeps this many reports in [`REPORTS_DIR`], the newest; older ones go.
pub const REPORTS_KEPT: usize = 10;

/// The query parameters the form URL may carry: the template, the title, the issue form's
/// field ids (`report.yml`) and `body` for a repository without the form.
const QUERY_KEYS: &[&str] = &[
    "template",
    "title",
    "versions",
    "system",
    "removed",
    "report-file",
    "body",
];

// ------------------------------------------------------------------ facts

/// What the issue says about this PC: versions, OS and GPU vendor, nothing personal.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Facts {
    /// The product version (`VERSION`; the Host's version equals it).
    pub product_version: String,
    pub host_version: String,
    pub host_commit: String,
    /// `linux-hyprland`, `windows`.
    pub platform: String,
    /// `Arch Linux (kernel 7.2.8)`, `windows`.
    pub os: String,
    /// The engine's own version, `None` when the Host couldn't reach it.
    pub engine_version: Option<String>,
    /// Installed Pyrovision packages (`pyrovision` → `2:0.2.0-1`).
    pub packages: BTreeMap<String, String>,
    /// Each chip's name (`AMD Raphael [Radeon 610M] + AMD Navi 31 […]`), or its vendor when the
    /// bundle has no name (`AMD`); `unknown` when not known.
    pub gpu: String,
}

/// A PCI vendor id (`0x1002`) as a name.
pub fn gpu_vendor(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "0x1002" | "0x1022" => Some("AMD"),
        "0x10de" => Some("NVIDIA"),
        "0x8086" => Some("Intel"),
        "0x5143" => Some("Qualcomm"),
        "0x1af4" | "0x1234" | "0x15ad" | "0x80ee" => Some("virtual"),
        _ => None,
    }
}

impl Facts {
    /// From the bundle's `summary.json` and `system.json`, before redaction (only versions,
    /// names of the OS and GPU chips are taken).
    pub fn from_files(files: &[BundleFile]) -> Facts {
        let json = |name: &str| {
            files
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| serde_json::from_str::<Value>(&f.text).ok())
                .unwrap_or(Value::Null)
        };
        let summary = json("summary.json");
        let system = json("system.json");
        let s = |v: &Value| v.as_str().map(str::to_string);
        let packages = summary["packages"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let os_name = s(&system["os"]).unwrap_or_else(|| {
            s(&summary["host"]["os"]).unwrap_or_else(|| std::env::consts::OS.into())
        });
        let os = match system["kernel"].as_str().filter(|k| !k.is_empty()) {
            Some(k) => format!("{os_name} (kernel {k})"),
            None => os_name,
        };
        // One entry per chip (by PCI address when the bundle has it): a Ryzen iGPU beside a
        // Radeon card is two AMD chips, not one "AMD"
        let mut seen = Vec::new();
        let mut chips: Vec<(String, Option<&str>, bool)> = Vec::new();
        for g in system["gpus"].as_array().into_iter().flatten() {
            if let Some(pci) = g["pci"].as_str() {
                if seen.contains(&pci) {
                    continue;
                }
                seen.push(pci);
            }
            let named = g["name"].as_str().filter(|n| !n.trim().is_empty());
            let label = match named {
                Some(n) => n.trim().to_string(),
                None => match gpu_vendor(g["vendor"].as_str().unwrap_or("")) {
                    Some(v) => v.to_string(),
                    None => continue,
                },
            };
            chips.push((label, g["device"].as_str(), named.is_some()));
        }
        if chips.is_empty() && system["nvidia_driver"].is_string() {
            chips.push(("NVIDIA".into(), None, false));
        }
        // Two unnamed chips of one vendor: their device ids tell them apart
        let labels: Vec<String> = chips
            .iter()
            .map(|(label, device, named)| {
                let twin = chips.iter().filter(|(l, _, _)| l == label).count() > 1;
                match device {
                    Some(d) if twin && !named => format!("{label} ({d})"),
                    _ => label.clone(),
                }
            })
            .collect();
        Facts {
            product_version: crate::VERSION.into(),
            host_version: s(&summary["host"]["version"]).unwrap_or_else(|| crate::VERSION.into()),
            host_commit: s(&summary["host"]["commit"]).unwrap_or_else(|| crate::COMMIT.into()),
            platform: s(&summary["host"]["platform"]).unwrap_or_default(),
            os,
            engine_version: s(&summary["engine"]["version"]),
            packages,
            gpu: if labels.is_empty() {
                "unknown".into()
            } else {
                labels.join(" + ")
            },
        }
    }
}

// ------------------------------------------------------------------ the draft

/// One file of the report as it will be saved.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileSummary {
    pub name: String,
    pub about: String,
    pub bytes: usize,
    pub lines: usize,
}

/// One kind of personal detail in the dialog.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GroupView {
    pub id: RedactGroup,
    pub label: &'static str,
    /// Different values of it found in the report.
    pub found: usize,
    /// It is removed (the default).
    pub removed: bool,
}

/// What the dialog shows: every file and the personal details found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    /// The draft this previews ([`Reports`]); the dialog passes it back with every call.
    pub draft_id: u64,
    pub files: Vec<FileSummary>,
    pub total_bytes: usize,
    pub groups: Vec<GroupView>,
    /// What is never in it, redacted or not.
    pub never: &'static str,
}

/// The files with the chosen details removed, README.txt last.
#[derive(Debug, Clone)]
struct Rendered {
    files: Vec<(String, String, String)>,
    /// The redactor after these files: its numbers are the files' (the issue's path uses
    /// it, so `<user-1>` there is `<user-1>` in the files).
    redactor: Redactor,
}

/// A collected bundle, kept in memory while the dialog is open. Secrets are already out of
/// `files` or removed when they are rendered; nothing here is written until
/// [`Draft::save`].
pub struct Draft {
    files: Vec<BundleFile>,
    personal: Personal,
    secrets: Vec<String>,
    facts: Facts,
    made: u64,
    /// Different values found per group, with every group removed.
    found: BTreeMap<RedactGroup, usize>,
    cache: Option<(BTreeSet<RedactGroup>, Rendered)>,
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the secrets
        f.debug_struct("Draft")
            .field("files", &self.files.len())
            .field("made", &self.made)
            .finish()
    }
}

/// What [`Draft::save`] wrote.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Saved {
    /// The zip, its full path on this PC (shown in the dialog only).
    pub path: PathBuf,
    pub folder: PathBuf,
    pub file_name: String,
    /// The path as the issue shows it: the home or app-data folder abbreviated.
    pub shown_path: String,
    pub bytes: u64,
    pub removed: BTreeSet<RedactGroup>,
    pub facts: Facts,
    /// The prefilled issue exactly as "Open form" sends it (title, and every
    /// field's text as one body), shown in the dialog before it opens.
    pub issue_title: String,
    pub issue_text: String,
    /// The form is on a public repository: anyone can read the issue and its file.
    pub public: bool,
}

impl Draft {
    /// A draft from collected files (`Draft::collect` does it for a Host).
    pub fn new(
        files: Vec<BundleFile>,
        personal: Personal,
        secrets: Vec<String>,
        made: u64,
    ) -> Draft {
        let facts = Facts::from_files(&files);
        let mut d = Draft {
            files,
            personal,
            secrets,
            facts,
            made,
            found: BTreeMap::new(),
            cache: None,
        };
        let all = RedactGroup::all();
        let found = {
            let rendered = d.render_with(Redactor::only(&d.personal, &all));
            let found = rendered.redactor.found();
            d.cache = Some((all, rendered));
            found
        };
        d.found = found;
        d
    }

    /// Collect the bundle (read only, as `--diagnostics`), the personal details this PC
    /// and the Host know, and the secrets to scrub.
    pub async fn collect(host: &Host) -> Draft {
        let files = diagnostics::collect(host).await;
        let personal = Personal::discover(host).await;
        let secrets = host.bundle_secrets();
        let made = crate::util::now_unix();
        tokio::task::spawn_blocking(move || Draft::new(files, personal, secrets, made))
            .await
            .unwrap_or_else(|_| Draft::new(Vec::new(), Personal::default(), Vec::new(), 0))
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    fn render_with(&self, mut r: Redactor) -> Rendered {
        let mut files = Vec::with_capacity(self.files.len() + 1);
        let mut listing = Vec::with_capacity(self.files.len());
        let redact = !r.groups().is_empty();
        for f in &self.files {
            let text = diagnostics::finish_file(
                f,
                &self.secrets,
                if redact { Some(&mut r) } else { None },
            );
            listing.push((f.name.clone(), f.about.clone(), text.len()));
            files.push((f.name.clone(), f.about.clone(), text));
        }
        let readme = diagnostics::readme(&listing, if redact { Some(&r) } else { None }, self.made);
        files.push((
            "README.txt".into(),
            "What made these files, what was removed and the list of files".into(),
            readme,
        ));
        Rendered { files, redactor: r }
    }

    fn render(&mut self, removed: &BTreeSet<RedactGroup>) -> &Rendered {
        if self.cache.as_ref().is_none_or(|(g, _)| g != removed) {
            let rendered = self.render_with(Redactor::only(&self.personal, removed));
            self.cache = Some((removed.clone(), rendered));
        }
        &self.cache.as_ref().expect("just rendered").1
    }

    /// Every file as it will be saved with `removed` taken out, and what was found.
    pub fn preview(&mut self, removed: &BTreeSet<RedactGroup>) -> Preview {
        let found = self.found.clone();
        let r = self.render(removed);
        let files: Vec<FileSummary> = r
            .files
            .iter()
            .map(|(name, about, text)| FileSummary {
                name: name.clone(),
                about: about.clone(),
                bytes: text.len(),
                lines: text.lines().count(),
            })
            .collect();
        Preview {
            draft_id: 0,
            total_bytes: files.iter().map(|f| f.bytes).sum(),
            files,
            groups: RedactGroup::ALL
                .iter()
                .map(|g| GroupView {
                    id: *g,
                    label: g.label(),
                    found: found.get(g).copied().unwrap_or(0),
                    removed: removed.contains(g),
                })
                .collect(),
            never: diagnostics::NEVER_INCLUDED,
        }
    }

    /// One file's whole text as it will be saved.
    pub fn file(&mut self, removed: &BTreeSet<RedactGroup>, name: &str) -> Option<String> {
        self.render(removed)
            .files
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, _, t)| t.clone())
    }

    /// Write the report into `folder` (created private when missing) as
    /// `pyrovision-report-<UTC time>.zip`, never over an existing file. `abbreviations`:
    /// folders the issue shows by a short name (`~`, `%LOCALAPPDATA%`), see [`shown_path`].
    pub fn save(
        &mut self,
        removed: &BTreeSet<RedactGroup>,
        folder: &Path,
        now: u64,
        abbreviations: &[(PathBuf, &str)],
    ) -> std::io::Result<Saved> {
        prepare_folder(folder)?;
        let stamp = diagnostics::file_stamp(now);
        let base = format!("pyrovision-report-{stamp}");
        let facts = self.facts.clone();
        let entries: Vec<(String, Vec<u8>)> = self
            .render(removed)
            .files
            .iter()
            .map(|(name, _, text)| (format!("{base}/{name}"), text.clone().into_bytes()))
            .collect();
        // Written under a temporary name, then given its own: a half-written report never
        // has a report's name, and a failed one leaves nothing
        let tmp = (0..100)
            .map(|n| folder.join(format!(".{base}-{n}.zip.part")))
            .find_map(|p| match create_private_file(&p) {
                Ok(f) => Some(Ok((p, f))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            })
            .unwrap_or_else(|| Err(std::io::Error::other("can't create a new report file")));
        let (tmp, f) = tmp?;
        let written = (|| {
            let mut w = std::io::BufWriter::new(f);
            write_zip(&mut w, &entries, now)?;
            w.flush()?;
            w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            claim_name(&tmp, folder, &base)
        })();
        let (path, file_name) = match written {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        remove_old_reports(folder, &file_name, REPORTS_KEPT);
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        // The issue shows the path with the home folder abbreviated and, for whatever is
        // left (a state folder outside it), the same details removed as from the file
        let shown = shown_path(&path, abbreviations);
        let shown = if removed.is_empty() {
            shown
        } else {
            let mut r = self.render(removed).redactor.clone();
            r.redact(&shown)
        };
        let mut saved = Saved {
            shown_path: shown,
            folder: folder.to_path_buf(),
            file_name,
            path,
            bytes,
            removed: removed.clone(),
            facts,
            issue_title: String::new(),
            issue_text: String::new(),
            public: ReportTarget::current().public,
        };
        if let Ok((_, t)) = issue_form(&saved) {
            saved.issue_title = t.title;
            saved.issue_text = t.body;
        }
        Ok(saved)
    }
}

/// The reports folder: created private when missing, made private again when it exists
/// (an older or hand-made one).
fn prepare_folder(folder: &Path) -> std::io::Result<()> {
    prepare_folder_at(folder, std::time::SystemTime::now())
}

/// [`prepare_folder`] at this time: also removes the `.part` files of saves that stopped
/// more than a day before (a crash or a full disk).
fn prepare_folder_at(folder: &Path, now: std::time::SystemTime) -> std::io::Result<()> {
    if !folder.exists() {
        if let Some(parent) = folder.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Another save may have made it meanwhile
        if let Err(e) = diagnostics::make_private_dir(folder) {
            if !folder.is_dir() {
                return Err(e);
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::symlink_metadata(folder)?;
        if !meta.is_dir() {
            return Err(std::io::Error::other("the reports folder isn't a folder"));
        }
        if meta.permissions().mode() & 0o777 != 0o700 {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    remove_stale_parts(folder, now);
    Ok(())
}

/// The `.pyrovision-report-….zip.part` files in `folder` last written over a day before
/// `now` go. Best effort.
pub fn remove_stale_parts(folder: &Path, now: std::time::SystemTime) {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(".pyrovision-report-") && name.ends_with(".zip.part")) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > std::time::Duration::from_secs(86_400));
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The saved reports in `folder` (`pyrovision-report-….zip` files) past the newest `keep` go,
/// never `just_saved`. Newest by the time last written, then by name. Best effort.
pub fn remove_old_reports(folder: &Path, just_saved: &str, keep: usize) {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return;
    };
    let mut reports: Vec<(std::time::SystemTime, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if !(name.starts_with("pyrovision-report-") && name.ends_with(".zip")) {
                return None;
            }
            // A plain file only (`DirEntry::metadata` doesn't follow a link)
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, name))
        })
        .collect();
    reports.sort_by(|a, b| b.cmp(a));
    let mut others = keep.saturating_sub(1);
    for (_, name) in reports {
        if name == just_saved {
            continue;
        }
        if others > 0 {
            others -= 1;
            continue;
        }
        let _ = std::fs::remove_file(folder.join(&name));
    }
}

/// Give the written temporary file the first free name `<base>.zip`, `<base>-1.zip`, …,
/// never replacing a file: a hard link fails on an existing name (where links aren't
/// supported, a rename after checking the name is free).
fn claim_name(tmp: &Path, folder: &Path, base: &str) -> std::io::Result<(PathBuf, String)> {
    for n in 0..100 {
        let file_name = if n == 0 {
            format!("{base}.zip")
        } else {
            format!("{base}-{n}.zip")
        };
        let path = folder.join(&file_name);
        match std::fs::hard_link(tmp, &path) {
            Ok(()) => {
                // The report is there: a leftover .part is cleaned up by a later save
                let _ = std::fs::remove_file(tmp);
                return Ok((path, file_name));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) if !path.exists() => {
                std::fs::rename(tmp, &path)?;
                return Ok((path, file_name));
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(
        "can't find a free name for the report",
    ))
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// `path` with the first matching folder of `abbreviations` replaced by its short name
/// (`~/.local/state/pyrovision/reports/…`, `%LOCALAPPDATA%\Pyrovision\reports\…`), so the
/// issue doesn't carry the user's name in a home path. A path under none of them is
/// shown by its file name only.
pub fn shown_path(path: &Path, abbreviations: &[(PathBuf, &str)]) -> String {
    for (dir, short) in abbreviations {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if let Ok(rest) = path.strip_prefix(dir) {
            let sep = std::path::MAIN_SEPARATOR;
            let rest: Vec<String> = rest
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            return format!("{short}{sep}{}", rest.join(&sep.to_string()));
        }
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{name} (in the Host's reports folder)")
}

/// The folders [`shown_path`] abbreviates on this OS.
pub fn default_abbreviations() -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        for (var, short) in [
            ("LOCALAPPDATA", "%LOCALAPPDATA%"),
            ("APPDATA", "%APPDATA%"),
            ("USERPROFILE", "%USERPROFILE%"),
        ] {
            if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                out.push((PathBuf::from(v), short));
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(v) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            out.push((PathBuf::from(v), "~"));
        }
    }
    out
}

// ------------------------------------------------------------------ zip

/// Unix seconds as MS-DOS date and time (UTC, 2-second steps; 1980 at the earliest).
fn dos_time(unix: u64) -> (u16, u16) {
    let t = crate::util::utc_rfc3339(unix.max(315_532_800));
    let n = |a: usize, b: usize| t.get(a..b).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let (year, month, day) = (n(0, 4), n(5, 7), n(8, 10));
    let (h, m, s) = (n(11, 13), n(14, 16), n(17, 19));
    let date = ((year.saturating_sub(1980)) << 9) | (month << 5) | day;
    let time = (h << 11) | (m << 5) | (s / 2);
    (date, time)
}

/// A zip of `entries` (path inside, bytes), deflated, names in UTF-8. Small files only
/// (no zip64): the bundle's logs are cut to 2 MiB each.
pub fn write_zip(
    out: &mut dyn Write,
    entries: &[(String, Vec<u8>)],
    now: u64,
) -> std::io::Result<()> {
    let too_big = || std::io::Error::other("the report is too big for a zip without zip64");
    for (name, _) in entries {
        if !safe_entry_name(name) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("not a safe name inside a zip: {name:?}"),
            ));
        }
    }
    let (date, time) = dos_time(now);
    // Extended timestamp (0x5455): the modification time in UTC, which extractors prefer
    // to the DOS time (local time, no zone)
    let mtime = u32::try_from(now).unwrap_or(u32::MAX).to_le_bytes();
    let mut extra = Vec::with_capacity(9);
    extra.extend_from_slice(&0x5455u16.to_le_bytes());
    extra.extend_from_slice(&5u16.to_le_bytes());
    extra.push(1); // the modification time follows
    extra.extend_from_slice(&mtime);
    let mut central = Vec::new();
    let mut offset: u64 = 0;
    for (name, data) in entries {
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data)?;
        let packed = enc.finish()?;
        let crc = crc32fast::hash(data);
        let name_b = name.as_bytes();
        let size = u32::try_from(data.len()).map_err(|_| too_big())?;
        let csize = u32::try_from(packed.len()).map_err(|_| too_big())?;
        let name_len = u16::try_from(name_b.len()).map_err(|_| too_big())?;
        let off = u32::try_from(offset).map_err(|_| too_big())?;
        let mut local = Vec::with_capacity(30 + name_b.len());
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes()); // version needed
        local.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        local.extend_from_slice(&8u16.to_le_bytes()); // deflate
        local.extend_from_slice(&time.to_le_bytes());
        local.extend_from_slice(&date.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&csize.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&name_len.to_le_bytes());
        local.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        local.extend_from_slice(name_b);
        local.extend_from_slice(&extra);
        out.write_all(&local)?;
        out.write_all(&packed)?;

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes()); // made by Unix, 2.0
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&time.to_le_bytes());
        central.extend_from_slice(&date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&csize.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&((0o100600u32) << 16).to_le_bytes()); // -rw-------
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(name_b);
        central.extend_from_slice(&extra);
        offset += (local.len() + packed.len()) as u64;
    }
    let count = u16::try_from(entries.len()).map_err(|_| too_big())?;
    let cd_size = u32::try_from(central.len()).map_err(|_| too_big())?;
    let cd_off = u32::try_from(offset).map_err(|_| too_big())?;
    out.write_all(&central)?;
    let mut end = Vec::with_capacity(22);
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&cd_size.to_le_bytes());
    end.extend_from_slice(&cd_off.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&end)
}

/// A name an extractor puts inside its target folder: relative (`/`-separated, no leading
/// `/`, no drive), no `..` or empty part, no `\` and no control characters.
pub fn safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.chars().any(char::is_control)
        && name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The entries of a zip [`write_zip`] wrote (for tests and checks; not a general reader).
pub fn read_zip(bytes: &[u8]) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    use std::io::Read;
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    let u16_at = |i: usize| -> std::io::Result<u16> {
        Ok(u16::from_le_bytes(
            bytes
                .get(i..i + 2)
                .ok_or_else(|| bad("short"))?
                .try_into()
                .unwrap(),
        ))
    };
    let u32_at = |i: usize| -> std::io::Result<u32> {
        Ok(u32::from_le_bytes(
            bytes
                .get(i..i + 4)
                .ok_or_else(|| bad("short"))?
                .try_into()
                .unwrap(),
        ))
    };
    let end = bytes
        .len()
        .checked_sub(22)
        .ok_or_else(|| bad("no end record"))?;
    if u32_at(end)? != 0x0605_4b50 {
        return Err(bad("no end record"));
    }
    let count = u16_at(end + 10)? as usize;
    let mut at = u32_at(end + 16)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("bad central record"));
        }
        let method = u16_at(at + 10)?;
        let crc = u32_at(at + 16)?;
        let csize = u32_at(at + 20)? as usize;
        let size = u32_at(at + 24)? as usize;
        let nlen = u16_at(at + 28)? as usize;
        let xlen = u16_at(at + 30)? as usize;
        let clen = u16_at(at + 32)? as usize;
        let local = u32_at(at + 42)? as usize;
        let name = String::from_utf8(
            bytes
                .get(at + 46..at + 46 + nlen)
                .ok_or_else(|| bad("short"))?
                .to_vec(),
        )
        .map_err(|_| bad("name not UTF-8"))?;
        if u32_at(local)? != 0x0403_4b50 {
            return Err(bad("bad local record"));
        }
        let data_at = local + 30 + u16_at(local + 26)? as usize + u16_at(local + 28)? as usize;
        let packed = bytes
            .get(data_at..data_at + csize)
            .ok_or_else(|| bad("short"))?;
        let data = match method {
            0 => packed.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(size);
                flate2::read::DeflateDecoder::new(packed).read_to_end(&mut v)?;
                v
            }
            _ => return Err(bad("unknown method")),
        };
        if data.len() != size || crc32fast::hash(&data) != crc {
            return Err(bad("bad size or CRC"));
        }
        out.push((name, data));
        at += 46 + nlen + xlen + clen;
    }
    Ok(out)
}

// ------------------------------------------------------------------ the issue form

/// `text` cut to `max` characters (an ellipsis marks the cut), on one line.
fn clip(text: &str, max: usize) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.trim();
    if one.chars().count() <= max {
        one.to_string()
    } else {
        let mut s: String = one.chars().take(max.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

/// What the issue form is prefilled with.
#[derive(Debug, Clone, PartialEq)]
pub struct IssueText {
    pub title: String,
    /// `versions` field: product, Host, engine and TV app versions.
    pub versions: String,
    /// `system` field: OS and GPU vendor.
    pub system: String,
    /// `removed` field: the personal details removed from the file.
    pub removed: String,
    /// `report-file` field: the file to attach.
    pub report_file: String,
    /// The whole text as one issue body, for a repository without the form.
    pub body: String,
}

/// The prefilled text for a saved report; every value from the PC is cut to `max`
/// characters.
pub fn issue_text(saved: &Saved, max: usize) -> IssueText {
    let f = &saved.facts;
    let packages = if f.packages.is_empty() {
        "not installed as packages".to_string()
    } else {
        f.packages
            .iter()
            .take(4)
            .map(|(k, v)| format!("{} {}", clip(k, max), clip(v, max)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let versions = format!(
        "- Pyrovision: {} ({packages})\n\
         - Host: {} ({}), {}\n\
         - Engine: {}\n\
         - TV app: (see the TV app's Settings, and write it here)",
        clip(&f.product_version, max),
        clip(&f.host_version, max),
        clip(&f.host_commit, max),
        clip(&f.platform, max),
        f.engine_version
            .as_deref()
            .map(|v| clip(v, max))
            .unwrap_or_else(|| "not reachable when the report was made".into()),
    );
    let system = format!("- OS: {}\n- GPU: {}", clip(&f.os, max), clip(&f.gpu, max));
    let kept: Vec<&str> = RedactGroup::ALL
        .iter()
        .filter(|g| !saved.removed.contains(g))
        .map(|g| g.label())
        .collect();
    let removed_list: Vec<&str> = RedactGroup::ALL
        .iter()
        .filter(|g| saved.removed.contains(g))
        .map(|g| g.label())
        .collect();
    let removed = match (removed_list.is_empty(), kept.is_empty()) {
        (true, _) => "None: the file still has every personal detail (user names, computer \
                      names, device names, IP and MAC addresses, Wi-Fi names, serials)"
            .to_string(),
        (false, true) => format!("All: {}", removed_list.join(", ")),
        (false, false) => format!("{}. Kept: {}", removed_list.join(", "), kept.join(", ")),
    };
    let report_file = format!(
        "Attach the file: {}\n\n(Drag it into this box. Pyrovision Host uploads nothing, and \
         \"Show the file\" in its Send a report dialog opens the folder.)",
        clip(&saved.shown_path, max.max(120))
    );
    let title = format!(
        "Report: Pyrovision {} on {}",
        clip(&f.product_version, 20),
        clip(&f.platform, 24)
    );
    let body = format!(
        "### Versions\n{versions}\n\n### System\n{system}\n\n\
         ### Personal details removed from the file\n{removed}\n\n\
         ### What happened?\nWhat did you do and expect, and what happened instead? Say \
         roughly when, and quote any message exactly: both help find it in the logs.\n\n\n\
         ### The report file\n{report_file}\n"
    );
    IssueText {
        title,
        versions,
        system,
        removed,
        report_file,
        body,
    }
}

/// Whether `url` is the one page the Host may open for a report: this build's
/// [`ReportTarget`] form, `https://github.com/<repo>/issues/new`, no user, port or fragment,
/// only the known query keys, and under [`MAX_URL_BYTES`].
pub fn check_issue_url(url: &Url) -> std::result::Result<(), String> {
    check_issue_url_for(url, ReportTarget::current())
}

/// [`check_issue_url`] for a given target.
pub fn check_issue_url_for(url: &Url, target: ReportTarget) -> std::result::Result<(), String> {
    let base = Url::parse(&target.form()).map_err(|e| e.to_string())?;
    if url.scheme() != "https"
        || url.host_str() != base.host_str()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != base.path()
        || url.fragment().is_some()
    {
        return Err(format!(
            "not the report form: {}",
            url.origin().ascii_serialization()
        ));
    }
    if let Some((k, _)) = url
        .query_pairs()
        .find(|(k, _)| !QUERY_KEYS.contains(&k.as_ref()))
    {
        return Err(format!("unexpected parameter {k}"));
    }
    if url.as_str().len() > MAX_URL_BYTES {
        return Err(format!("the URL is {} bytes", url.as_str().len()));
    }
    Ok(())
}

/// The new-issue URL for a saved report: the issue form ([`ISSUE_TEMPLATE`]) with its
/// fields prefilled, and the same text as `body` for a repository without the form. When it
/// would be over [`MAX_URL_BYTES`] the values are cut shorter, then `body` goes.
pub fn issue_url(saved: &Saved) -> std::result::Result<Url, String> {
    issue_form(saved).map(|(u, _)| u)
}

/// [`issue_url`] and the text it carries (the values as cut to fit).
pub fn issue_form(saved: &Saved) -> std::result::Result<(Url, IssueText), String> {
    issue_form_for(saved, ReportTarget::current())
}

/// [`issue_form`] for a given target.
pub fn issue_form_for(
    saved: &Saved,
    target: ReportTarget,
) -> std::result::Result<(Url, IssueText), String> {
    for (max, with_body) in [(200, true), (60, true), (60, false), (20, false)] {
        let t = issue_text(saved, max);
        let mut url = Url::parse(&target.form()).map_err(|e| e.to_string())?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("template", ISSUE_TEMPLATE)
                .append_pair("title", &t.title)
                .append_pair("versions", &t.versions)
                .append_pair("system", &t.system)
                .append_pair("removed", &t.removed)
                .append_pair("report-file", &t.report_file);
            if with_body {
                q.append_pair("body", &t.body);
            }
        }
        if url.as_str().len() <= MAX_URL_BYTES {
            check_issue_url_for(&url, target)?;
            return Ok((url, t));
        }
    }
    Err("the report form's address would be too long".into())
}

// ------------------------------------------------------------------ the dialog's session

#[derive(Default)]
struct Session {
    /// The id the last `prepare` took; an older one finishing later is dropped.
    latest: u64,
    draft: Option<(u64, Draft)>,
    saved: Option<Saved>,
}

/// The "Send a report…" dialog's state in the Host: one draft at a time, known by the id
/// [`Reports::prepare`] returned, and the last saved report for "Open form" and
/// "Show the file". A call with another draft's id (a dialog closed while collecting, then
/// opened again) changes nothing.
#[derive(Clone, Default)]
pub struct Reports(Arc<Mutex<Session>>);

fn removed_set(removed: &[RedactGroup]) -> BTreeSet<RedactGroup> {
    removed.iter().copied().collect()
}

fn replaced() -> Error {
    Error::conflict("This report was closed or replaced: choose Send a report… again")
}

impl Reports {
    /// Where reports are saved: `<state dir>/reports`.
    pub fn folder(host: &Host) -> Result<PathBuf> {
        host.state_dir()
            .map(|d| d.join(REPORTS_DIR))
            .ok_or_else(|| Error::not_found("Pyrovision Host keeps no local records on this PC"))
    }

    /// Collect a new draft (the dialog opened) and preview it with every detail removed;
    /// the preview carries the draft's id. When another `prepare` started meanwhile, this
    /// one's draft is dropped and it fails.
    pub async fn prepare(&self, host: &Host) -> Result<Preview> {
        let id = {
            let mut s = self.0.lock().unwrap();
            s.latest += 1;
            s.latest
        };
        let draft = Draft::collect(host).await;
        let me = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut s = me.lock().unwrap();
            if s.latest != id {
                return Err(replaced());
            }
            s.saved = None;
            let (_, d) = s.draft.insert((id, draft));
            let mut p = d.preview(&RedactGroup::all());
            p.draft_id = id;
            Ok(p)
        })
        .await
        .map_err(|e| Error::internal(e.to_string()))?
    }

    fn with_draft<T: Send + 'static>(
        &self,
        id: u64,
        f: impl FnOnce(&mut Draft) -> T + Send + 'static,
    ) -> impl std::future::Future<Output = Result<T>> {
        let me = self.0.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                let mut s = me.lock().unwrap();
                match s.draft.as_mut() {
                    Some((d_id, d)) if *d_id == id => Ok(f(d)),
                    _ => Err(replaced()),
                }
            })
            .await
            .map_err(|e| Error::internal(e.to_string()))?
        }
    }

    /// The preview of draft `id` with these groups removed.
    pub async fn preview(&self, id: u64, removed: &[RedactGroup]) -> Result<Preview> {
        let removed = removed_set(removed);
        let mut p = self.with_draft(id, move |d| d.preview(&removed)).await?;
        p.draft_id = id;
        Ok(p)
    }

    /// One file's whole text as it will be saved.
    pub async fn file(&self, id: u64, removed: &[RedactGroup], name: &str) -> Result<String> {
        let removed = removed_set(removed);
        let name = name.to_string();
        self.with_draft(id, move |d| d.file(&removed, &name))
            .await?
            .ok_or_else(|| Error::not_found("No such file in the report"))
    }

    /// Save draft `id` under the Host's state folder.
    pub async fn save(&self, host: &Host, id: u64, removed: &[RedactGroup]) -> Result<Saved> {
        let folder = Self::folder(host)?;
        let removed = removed_set(removed);
        let now = crate::util::now_unix();
        let saved = self
            .with_draft(id, move |d| {
                d.save(&removed, &folder, now, &default_abbreviations())
            })
            .await?
            .map_err(|e| Error::internal("Couldn't save the report. Try again.").with_detail(e))?;
        let mut s = self.0.lock().unwrap();
        if s.draft.as_ref().is_some_and(|(d_id, _)| *d_id == id) {
            s.saved = Some(saved.clone());
        }
        Ok(saved)
    }

    /// The last saved report.
    pub fn saved(&self) -> Option<Saved> {
        self.0.lock().unwrap().saved.clone()
    }

    /// Open the browser at the prefilled report form. Returns the URL it opened.
    pub async fn open_form(&self, host: &Host) -> Result<String> {
        let saved = self
            .saved()
            .ok_or_else(|| Error::not_found("Save the report first"))?;
        let url = issue_url(&saved).map_err(Error::internal)?;
        let opener = host.platform().opener.clone();
        let s = url.to_string();
        let to_open = s.clone();
        tokio::task::spawn_blocking(move || opener.open_url(&to_open))
            .await
            .map_err(|e| Error::internal(e.to_string()))??;
        Ok(s)
    }

    /// Open the folder that holds the last saved report (or the reports folder).
    pub async fn show_file(&self, host: &Host) -> Result<()> {
        let folder = match self.saved() {
            Some(s) => s.folder,
            None => Self::folder(host)?,
        };
        if !folder.is_dir() {
            return Err(Error::not_found("No report has been saved yet"));
        }
        let opener = host.platform().opener.clone();
        tokio::task::spawn_blocking(move || opener.open_folder(&folder))
            .await
            .map_err(|e| Error::internal(e.to_string()))?
    }

    /// The dialog of draft `id` closed: forget that draft (the saved file stays). Another
    /// draft's id changes nothing.
    pub fn close(&self, id: u64) {
        let mut s = self.0.lock().unwrap();
        if s.draft.as_ref().is_some_and(|(d_id, _)| *d_id == id) {
            s.draft = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dos_times() {
        // 2026-11-01T14:22:33Z
        let (date, time) = dos_time(1_793_542_953);
        assert_eq!(date >> 9, 2026 - 1980);
        assert_eq!((date >> 5) & 0xf, 11);
        assert_eq!(date & 0x1f, 1);
        assert_eq!(time >> 11, 14);
        assert_eq!((time >> 5) & 0x3f, 22);
        assert_eq!(time & 0x1f, 16);
        // Before 1980: 1980-01-01
        assert_eq!(dos_time(0).0, (1 << 5) | 1);
    }

    #[test]
    fn gpu_vendors() {
        assert_eq!(gpu_vendor("0x1002"), Some("AMD"));
        assert_eq!(gpu_vendor("0x10DE"), Some("NVIDIA"));
        assert_eq!(gpu_vendor("0x8086"), Some("Intel"));
        assert_eq!(gpu_vendor("0xffff"), None);
    }

    #[test]
    fn clipping() {
        assert_eq!(clip("a\nb", 10), "a b");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("  abc ", 3), "abc");
    }
}
