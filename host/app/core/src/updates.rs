//! Local product updates through the root auto-installer (no download).
//!
//! The product is one package, `pyrovision` (engine/packaging/arch/PKGBUILD), which took over
//! from `pyrovision-engine` and `pyrovision-host`. The user's auto-installer
//! (engine/packaging/installer) watches `/var/lib/pyrovision-installer/inbox`, which the
//! user owns, for a `pyrovision-<version>-x86_64.pkg.tar.zst`; it checks and installs it as
//! root and writes the outcome to `status.json` next to the inbox.
//!
//! The Host copies the package in as a hidden `.NAME.partial` file, then renames it to its
//! real name, so the installer starts once it is complete. Then it waits for `status.json`
//! to report that file.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const PACKAGE: &str = "pyrovision";
/// What it replaced, which the first update finds installed.
pub const OLD_PACKAGES: [&str; 2] = ["pyrovision-engine", "pyrovision-host"];
/// The installer's directory (its inbox and status.json).
pub const INSTALLER_DIR: &str = "/var/lib/pyrovision-installer";
const SUFFIX: &str = "-x86_64.pkg.tar.zst";

/// Where the package brings the installer's setup.
pub const SETUP: &str = "/usr/share/pyrovision/installer/setup-installer.sh";
/// What the path unit of an installer that takes this package watches for.
const CURRENT_GLOB: &str = "inbox/pyrovision-[0-9]*";

/// The installer's path unit: the real one for the real installer, else one in that folder.
fn path_unit(dir: &Path) -> PathBuf {
    if dir == Path::new(INSTALLER_DIR) {
        PathBuf::from("/etc/systemd/system/pyrovision-engine-install.path")
    } else {
        dir.join("pyrovision-engine-install.path")
    }
}

/// Is this installer one from before the one package? Its path unit doesn't even start for this
/// package's file name, so nothing would ever answer. No unit to read says nothing: the inbox's
/// own check tells whether it's set up at all.
pub fn installer_is_old(dir: &Path) -> bool {
    std::fs::read_to_string(path_unit(dir)).is_ok_and(|unit| !unit.contains(CURRENT_GLOB))
}

/// A package file found on disk, by its name: `<package>-<version>-x86_64.pkg.tar.zst`,
/// where version is pacman's `[epoch:]pkgver-pkgrel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageFile {
    pub path: String,
    pub package: String,
    pub version: String,
}

impl PackageFile {
    pub fn file_name(&self) -> String {
        format!("{}-{}{SUFFIX}", self.package, self.version)
    }
}

/// Parses a package file name; `None` for anything that isn't a Pyrovision package (debug
/// packages included: the installer never takes them, nor the two old packages).
pub fn parse_package_name(name: &str) -> Option<(String, String)> {
    if name.contains('/') || name.contains("-debug-") {
        return None;
    }
    let stem = name.strip_suffix(SUFFIX)?;
    let version = stem.strip_prefix(PACKAGE)?.strip_prefix('-')?;
    // version is [epoch:]pkgver-pkgrel
    let (ver, rel) = version.rsplit_once('-')?;
    let ok = version.starts_with(|c: char| c.is_ascii_digit())
        && !ver.is_empty()
        && !rel.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '+' | '-'));
    ok.then(|| (PACKAGE.to_string(), version.to_string()))
}

/// The version to compare a new package with: this package's, or on the first update the
/// highest of the ones it replaces. `None`: not installed as a package (a development build).
pub fn installed_version(packages: &std::collections::BTreeMap<String, String>) -> Option<String> {
    if let Some(v) = packages.get(PACKAGE) {
        return Some(v.clone());
    }
    OLD_PACKAGES
        .iter()
        .filter_map(|p| packages.get(*p))
        .max_by(|a, b| vercmp(a, b))
        .cloned()
}

/// A package of one version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdateSet {
    pub version: String,
    pub package: PackageFile,
    /// Newer than what's installed (or nothing is installed).
    pub newer: bool,
}

/// Pyrovision packages in `path` (a folder, or one package file), newest first.
pub fn scan(path: &Path, installed: Option<&str>) -> Result<Vec<UpdateSet>> {
    let meta = std::fs::metadata(path)
        .map_err(|e| Error::not_found(format!("{}: {e}", path.display())))?;
    let dir = if meta.is_dir() {
        path.to_path_buf()
    } else {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let (package, version) = parse_package_name(&name).ok_or_else(|| {
            Error::bad_request(format!(
                "{name} is not a Pyrovision package (pyrovision-<version>{SUFFIX})"
            ))
        })?;
        return Ok(vec![UpdateSet {
            newer: installed.is_none_or(|i| vercmp(&version, i) == Ordering::Greater),
            package: PackageFile {
                path: path.display().to_string(),
                package,
                version: version.clone(),
            },
            version,
        }]);
    };
    let mut sets: Vec<UpdateSet> = vec![];
    let rd =
        std::fs::read_dir(&dir).map_err(|e| Error::not_found(format!("{}: {e}", dir.display())))?;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some((package, version)) = parse_package_name(&name) else {
            continue;
        };
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        sets.push(UpdateSet {
            newer: installed.is_none_or(|i| vercmp(&version, i) == Ordering::Greater),
            package: PackageFile {
                path: entry.path().display().to_string(),
                package,
                version: version.clone(),
            },
            version,
        });
    }
    sets.sort_by(|a, b| vercmp(&b.version, &a.version));
    Ok(sets)
}

/// Copies one file to `partial` (new, flushed to disk) and returns its sha256, hashed from
/// the bytes as they are copied (one read of the source).
fn copy_hashing(src: &Path, partial: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut src = std::fs::File::open(src)?;
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(partial)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    out.sync_all()?;
    Ok(crate::util::hex(&h.finalize()))
}

/// A copy into the inbox that the OS refused: the file named, the paths and why for the log.
fn copy_error(f: &PackageFile, inbox: &Path, e: std::io::Error) -> Error {
    Error::internal(format!(
        "Couldn't copy {} for the auto-installer. Check the free space and that the file is readable.",
        f.file_name()
    ))
    .with_detail(format_args!(
        "copying {} into {}: {e}",
        f.path,
        inbox.display()
    ))
}

/// Copies the packages into the inbox: first each as `.NAME.partial`, flushed to disk and
/// hashed while it is copied; a file with an `expected` sha256 (by package file name: the
/// signed release list) that doesn't match stops everything and every partial copy is
/// removed. Then each is renamed to NAME, which starts the installer. Returns how many files
/// were checked against `expected`.
pub fn drop_into_inbox(
    inbox: &Path,
    files: &[PackageFile],
    expected: &std::collections::HashMap<String, String>,
) -> Result<usize> {
    let meta = std::fs::symlink_metadata(inbox).map_err(|e| {
        Error::not_found(format!(
            "The auto-installer's inbox {} isn't there ({e}). Set it up with sudo {SETUP}, or \
             install the package with sudo pacman -U.",
            inbox.display()
        ))
    })?;
    if !meta.is_dir() {
        return Err(Error::internal(format!(
            "{} is not a directory",
            inbox.display()
        )));
    }
    let ordered: Vec<&PackageFile> = files.iter().collect();
    for f in &ordered {
        let name = f.file_name();
        if parse_package_name(&name).is_none() {
            return Err(Error::bad_request(format!(
                "Not a Pyrovision package: {name}"
            )));
        }
    }
    let partial_of = |f: &PackageFile| inbox.join(format!(".{}.partial", f.file_name()));
    let cleanup = |upto: usize| {
        for f in &ordered[..upto] {
            let _ = std::fs::remove_file(partial_of(f));
        }
    };
    let mut checked = 0;
    for (i, f) in ordered.iter().enumerate() {
        let name = f.file_name();
        let partial = partial_of(f);
        let _ = std::fs::remove_file(&partial);
        let actual = match copy_hashing(Path::new(&f.path), &partial) {
            Ok(h) => h,
            Err(e) => {
                cleanup(i + 1);
                return Err(copy_error(f, inbox, e));
            }
        };
        if let Some(want) = expected.get(&name) {
            if &actual != want {
                cleanup(i + 1);
                return Err(Error::bad_request(format!(
                    "{name} isn't the file the release published (its sha256 differs). \
                     Download it again from the release page."
                ))
                .with_detail(format_args!(
                    "sha256 {actual}, the signed release list says {want}"
                )));
            }
            checked += 1;
        }
    }
    for (i, f) in ordered.iter().enumerate() {
        if let Err(e) = std::fs::rename(partial_of(f), inbox.join(f.file_name())) {
            // Nothing is left behind: not the partial copies still to rename, and not the
            // files already renamed (the installer takes every package in the inbox)
            for g in &ordered[i..] {
                let _ = std::fs::remove_file(partial_of(g));
            }
            for g in &ordered[..i] {
                let _ = std::fs::remove_file(inbox.join(g.file_name()));
            }
            return Err(copy_error(f, inbox, e));
        }
    }
    Ok(checked)
}

/// One package's outcome in `status.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct InstallResult {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub package: String,
    /// installed, failed or rejected
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    /// The end of pacman's output.
    #[serde(default)]
    pub pacman: Option<String>,
}

/// `status.json`: one run of the installer. The installer before the split packages
/// wrote a single result at the top level; that reads as a run with one result.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct InstallerStatus {
    pub time: String,
    pub result: String,
    pub results: Vec<InstallResult>,
}

pub fn parse_status(text: &str) -> Option<InstallerStatus> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        time: String,
        #[serde(default)]
        result: String,
        #[serde(default)]
        results: Option<Vec<InstallResult>>,
        #[serde(flatten)]
        single: InstallResult,
    }
    let raw: Raw = serde_json::from_str(text).ok()?;
    let results = match raw.results {
        Some(r) => r,
        None => {
            let mut one = raw.single;
            one.result = raw.result.clone();
            if one.package.is_empty() {
                one.package = parse_package_name(&one.file)
                    .map(|(p, _)| p)
                    .unwrap_or_default();
            }
            vec![one]
        }
    };
    Some(InstallerStatus {
        time: raw.time,
        result: raw.result,
        results,
    })
}

impl InstallerStatus {
    /// The result for this file, if this run covered it.
    pub fn for_file(&self, name: &str) -> Option<&InstallResult> {
        self.results.iter().find(|r| r.file == name)
    }
}

pub fn read_status(path: &Path) -> Option<InstallerStatus> {
    parse_status(&std::fs::read_to_string(path).ok()?)
}

/// Starts the installed Host again two seconds from now, outside this process (so the
/// running copy can exit first and free the link port and the single-instance lock).
/// The unit name is new each time: the restarted Host runs inside it, so a fixed name
/// would still be active at the next restart. `minimized` starts it in the tray (the
/// restart on its own of a Host whose window was hidden: no window opening by itself).
pub fn relaunch_argv(exe: &str, unit_suffix: u32, minimized: bool) -> Vec<String> {
    let mut argv: Vec<String> = vec![
        "systemd-run".into(),
        "--user".into(),
        "--collect".into(),
        "--quiet".into(),
        "--on-active=2".into(),
        format!("--unit=pyrovision-host-restart-{unit_suffix:06x}"),
        "--".into(),
        exe.into(),
    ];
    if minimized {
        argv.push("--minimized".into());
    }
    argv
}

pub fn installer_dir() -> PathBuf {
    std::env::var_os("PYROVISION_INSTALLER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(INSTALLER_DIR))
}

/// pacman's version comparison (libalpm `alpm_pkg_vercmp`): `[epoch:]version[-release]`.
pub fn vercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (e1, v1, r1) = parse_evr(a);
    let (e2, v2, r2) = parse_evr(b);
    let mut ret = rpmvercmp(e1, e2);
    if ret == Ordering::Equal {
        ret = rpmvercmp(v1, v2);
        if ret == Ordering::Equal {
            if let (Some(r1), Some(r2)) = (r1, r2) {
                ret = rpmvercmp(r1, r2);
            }
        }
    }
    ret
}

fn parse_evr(evr: &str) -> (&str, &str, Option<&str>) {
    let digits = evr.bytes().take_while(u8::is_ascii_digit).count();
    let (epoch, rest) = if evr.as_bytes().get(digits) == Some(&b':') {
        let e = &evr[..digits];
        (if e.is_empty() { "0" } else { e }, &evr[digits + 1..])
    } else {
        ("0", evr)
    };
    match rest.rsplit_once('-') {
        Some((v, r)) => (epoch, v, Some(r)),
        None => (epoch, rest, None),
    }
}

/// rpmvercmp as libalpm has it: alternating numeric and alphabetic segments; a numeric
/// segment beats an alphabetic one; a longer remainder wins unless it is alphabetic.
fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut one, mut two) = (0usize, 0usize);
    let (mut p1, mut p2) = (0usize, 0usize);
    while one < a.len() && two < b.len() {
        while one < a.len() && !a[one].is_ascii_alphanumeric() {
            one += 1;
        }
        while two < b.len() && !b[two].is_ascii_alphanumeric() {
            two += 1;
        }
        if one >= a.len() || two >= b.len() {
            break;
        }
        // Different separator lengths decide
        if one - p1 != two - p2 {
            return if one - p1 < two - p2 {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        p1 = one;
        p2 = two;
        let isnum = a[p1].is_ascii_digit();
        if isnum {
            while p1 < a.len() && a[p1].is_ascii_digit() {
                p1 += 1;
            }
            while p2 < b.len() && b[p2].is_ascii_digit() {
                p2 += 1;
            }
        } else {
            while p1 < a.len() && a[p1].is_ascii_alphabetic() {
                p1 += 1;
            }
            while p2 < b.len() && b[p2].is_ascii_alphabetic() {
                p2 += 1;
            }
        }
        let (s1, s2) = (&a[one..p1], &b[two..p2]);
        if s2.is_empty() {
            // The segments are of different types: a number beats letters
            return if isnum {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        if isnum {
            let t1 = trim_zeros(s1);
            let t2 = trim_zeros(s2);
            match t1.len().cmp(&t2.len()) {
                Ordering::Equal => {}
                o => return o,
            }
            match t1.cmp(t2) {
                Ordering::Equal => {}
                o => return o,
            }
        } else {
            match s1.cmp(s2) {
                Ordering::Equal => {}
                o => return o,
            }
        }
        one = p1;
        two = p2;
    }
    let (end1, end2) = (one >= a.len(), two >= b.len());
    if end1 && end2 {
        return Ordering::Equal;
    }
    // The final showdown: a remaining alphabetic part never beats an empty one
    if (end1 && !b[two].is_ascii_alphabetic()) || (!end1 && a[one].is_ascii_alphabetic()) {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

fn trim_zeros(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| **c == b'0').count();
    &s[n..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vercmp_matches_pacman() {
        // Each pair checked against pacman's own `vercmp` (pacman 7.1)
        let cases = [
            ("1.0", "1.0", 0),
            ("1.0", "1.1", -1),
            ("1.0a", "1.0", -1),
            ("1.0rc", "1.0", -1),
            ("1.0", "1.0.a", -1),
            ("1.0.a", "1.0.1", -1),
            ("1.0", "1.0.1", -1),
            ("1.10", "1.9", 1),
            ("1.001", "1.1", 0),
            ("0.2.0rc.1.e7", "0.2.0.e7", -1),
            ("0.1.0.e9", "0.1.0.e10", -1),
            ("0.1.0.e9", "0.2.0.e1", -1),
            (
                "2:0.1.0.e8-1",
                "1:2.0.2.daily.d20261019.1.6.g7ff7975.pyrovision.6-1",
                1,
            ),
            ("2:0.1.0.e8-1", "2:0.1.0.e8-2", -1),
            ("2:0.1.0.e8-2", "2:0.1.0.e8", 0),
            ("1:1.0", "2.0", 1),
            ("1.0-1", "1.0-1", 0),
            // Tester drops (PKGBUILD's PYROVISION_DROP)
            ("2:0.2.4-33", "2:0.2.5e01-1", -1),
            ("2:0.2.5e01-1", "2:0.2.5e02-1", -1),
            ("2:0.2.5e09-1", "2:0.2.5e10-1", -1),
            ("2:0.2.5e02-1", "2:0.2.5-1", -1),
            ("1.0_1", "1.0.1", 0),
            ("1.0..1", "1.0.1", 1),
            ("a", "1", -1),
        ];
        for (a, b, want) in cases {
            let got = match vercmp(a, b) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            assert_eq!(got, want, "vercmp({a}, {b})");
        }
    }

    #[test]
    fn relaunch() {
        assert_eq!(
            relaunch_argv("/usr/bin/pyrovision-host", 0xabc, false).join(" "),
            "systemd-run --user --collect --quiet --on-active=2 \
             --unit=pyrovision-host-restart-000abc -- /usr/bin/pyrovision-host"
        );
        // The restart on its own of a Host in the tray stays in the tray
        assert_eq!(
            relaunch_argv("/usr/bin/pyrovision-host", 0xabc, true).join(" "),
            "systemd-run --user --collect --quiet --on-active=2 \
             --unit=pyrovision-host-restart-000abc -- /usr/bin/pyrovision-host --minimized"
        );
    }

    #[test]
    fn package_names() {
        assert_eq!(
            parse_package_name("pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst"),
            Some(("pyrovision".into(), "2:0.2.0-1".into()))
        );
        assert_eq!(
            parse_package_name("pyrovision-2:0.2.0rc.1-3-x86_64.pkg.tar.zst"),
            Some(("pyrovision".into(), "2:0.2.0rc.1-3".into()))
        );
        for bad in [
            "pyrovision-debug-2:0.1.0.e8-1-x86_64.pkg.tar.zst",
            "pyrovision-2:0.1.0.e8-1-x86_64.pkg.tar.zst.sig",
            "pyrovision-x86_64.pkg.tar.zst",
            "pyrovisionx-1-1-x86_64.pkg.tar.zst",
            "sunshine-1-1-x86_64.pkg.tar.zst",
            "pyrovision-1 2-1-x86_64.pkg.tar.zst",
            "../pyrovision-1-1-x86_64.pkg.tar.zst",
            // The two it replaced: the installer doesn't take them any more
            "pyrovision-engine-2:0.1.0.e8-1-x86_64.pkg.tar.zst",
            "pyrovision-host-2:0.1.0.e8-1-x86_64.pkg.tar.zst",
        ] {
            assert_eq!(parse_package_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_version_to_compare_is_the_packages_or_the_highest_it_replaced() {
        let v = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        assert_eq!(installed_version(&v(&[])), None);
        assert_eq!(
            installed_version(&v(&[
                ("pyrovision", "2:0.2.0-1"),
                ("pyrovision-host", "2:9-1")
            ])),
            Some("2:0.2.0-1".to_string())
        );
        assert_eq!(
            installed_version(&v(&[
                ("pyrovision-engine", "2:0.1.1.e24-1"),
                ("pyrovision-host", "2:0.1.1.e19-1")
            ])),
            Some("2:0.1.1.e24-1".to_string())
        );
    }

    #[test]
    fn status_both_shapes() {
        let old = r#"{"time":"2026-10-22T16:24:05Z","file":"pyrovision-engine-1:2.0.2.pyrovision.5-1-x86_64.pkg.tar.zst",
            "version":"1:2.0.2.pyrovision.5-1","pacman":"ok","result":"installed"}"#;
        let s = parse_status(old).unwrap();
        assert_eq!(s.result, "installed");
        assert_eq!(s.results.len(), 1);
        assert_eq!(
            s.results[0].package, "",
            "the old package's name means nothing now"
        );
        assert_eq!(s.results[0].result, "installed");
        assert!(s
            .for_file("pyrovision-engine-1:2.0.2.pyrovision.5-1-x86_64.pkg.tar.zst")
            .is_some());
        let new = r#"{"time":"t","result":"rejected","results":[
            {"file":"pyrovision-engine-2:0.1.0.e8-1-x86_64.pkg.tar.zst","package":"pyrovision-engine","result":"installed","version":"2:0.1.0.e8-1"},
            {"file":"pyrovision-host-2:0.1.0.e8-1-x86_64.pkg.tar.zst","package":"pyrovision-host","result":"rejected","reason":"no"}]}"#;
        let s = parse_status(new).unwrap();
        assert_eq!(s.results.len(), 2);
        assert_eq!(
            s.for_file("pyrovision-host-2:0.1.0.e8-1-x86_64.pkg.tar.zst")
                .unwrap()
                .reason
                .as_deref(),
            Some("no")
        );
        assert!(parse_status("not json").is_none());
    }

    // Linux packages: their file names hold `:`, which NTFS can't
    #[cfg(unix)]
    #[test]
    fn scan_and_drop() {
        // Under the target dir, not the system temp dir
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/unit-tmp")
            .join(format!("pv-updates-{}", crate::store::random_uuid()));
        std::fs::create_dir_all(&base).unwrap();
        let d = base.as_path();
        for n in [
            "pyrovision-2:0.1.0.e8-1-x86_64.pkg.tar.zst",
            "pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst",
            "pyrovision-debug-2:0.2.0-1-x86_64.pkg.tar.zst",
            "pyrovision-engine-2:0.3.0-1-x86_64.pkg.tar.zst",
            "pyrovision-1:2.0.2.daily.d20261019.1.6.g7ff7975.pyrovision.5-1-x86_64.pkg.tar.zst",
            "notes.txt",
        ] {
            std::fs::write(d.join(n), n.as_bytes()).unwrap();
        }
        let installed = "1:2.0.2.daily.d20261019.1.6.g7ff7975.pyrovision.6-1";
        let sets = scan(d, Some(installed)).unwrap();
        let versions: Vec<&str> = sets.iter().map(|s| s.version.as_str()).collect();
        assert_eq!(
            versions,
            [
                "2:0.2.0-1",
                "2:0.1.0.e8-1",
                "1:2.0.2.daily.d20261019.1.6.g7ff7975.pyrovision.5-1"
            ]
        );
        assert!(sets[0].newer && sets[1].newer && !sets[2].newer);
        // One file: only that
        let one = scan(&d.join("pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst"), None).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].version, "2:0.2.0-1");
        assert!(scan(&d.join("notes.txt"), None).is_err());
        assert!(scan(
            &d.join("pyrovision-engine-2:0.3.0-1-x86_64.pkg.tar.zst"),
            None
        )
        .is_err());

        let inbox = d.join("inbox");
        let files = [sets[0].package.clone()];
        let none = std::collections::HashMap::new();
        assert!(
            drop_into_inbox(&inbox, &files, &none).is_err(),
            "no inbox yet"
        );
        std::fs::create_dir(&inbox).unwrap();
        let listing = |inbox: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(inbox)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        // A listed file with another sha256: nothing lands, no partial copy is left
        let name = "pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst";
        let mut expected = std::collections::HashMap::new();
        expected.insert(name.to_string(), "0".repeat(64));
        let e = drop_into_inbox(&inbox, &files, &expected).unwrap_err();
        assert!(e.message.contains("sha256"), "{}", e.message);
        assert!(listing(&inbox).is_empty(), "{:?}", listing(&inbox));
        // The right sha256: checked, and it lands
        expected.insert(name.to_string(), crate::util::sha256_hex(name.as_bytes()));
        assert_eq!(drop_into_inbox(&inbox, &files, &expected).unwrap(), 1);
        assert_eq!(listing(&inbox), [name]);
        assert_eq!(std::fs::read(inbox.join(name)).unwrap(), name.as_bytes());
        let _ = std::fs::remove_dir_all(&base);
    }
}
