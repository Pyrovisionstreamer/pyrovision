//! The Linux package managers a Pyrovision package can come from, and each one's version order
//! (`PackageBackend`).
//!
//! - **pacman** (the Arch package `pyrovision`): today's path. `platform/linux` reads
//!   `pacman -Q` and [`crate::updates`] installs through the root auto-installer, with
//!   [`crate::updates::vercmp`] (libalpm's order).
//! - **dpkg** and **rpm** (the Host's `.deb` and `.rpm` from `tauri build`, later the stage 1
//!   packages): the Host only reads the installed version and compares it with the release's;
//!   the user installs the new `.deb`/`.rpm` from the release page with the package manager
//!   (later the hosted repos), never through the auto-installer, which takes Arch packages
//!   only.
//!
//! The orders differ, so each format has its own: dpkg's from Debian Policy §5.6.12
//! (<https://www.debian.org/doc/debian-policy/ch-controlfields.html#version>) and dpkg's
//! `verrevcmp` (lib/dpkg/version.c); rpm's from `rpmvercmp` (rpmio/rpmvercmp.c, rpm 4.15+:
//! `~` sorts before anything, `^` after the end) and its epoch/version/release order.

use serde::Serialize;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The package manager a Pyrovision package was installed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    Pacman,
    Dpkg,
    Rpm,
}

impl PackageManager {
    /// `a` against `b` in this manager's order (full versions as it prints them).
    pub fn compare(self, a: &str, b: &str) -> Ordering {
        match self {
            PackageManager::Pacman => crate::updates::vercmp(a, b),
            PackageManager::Dpkg => dpkg_cmp(a, b),
            PackageManager::Rpm => rpm_evr_cmp(a, b),
        }
    }
}

/// A Pyrovision package that dpkg or rpm reports installed: its updates come from that
/// package manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SystemPackage {
    pub manager: PackageManager,
    /// The package's name, e.g. `pyrovision-host` (the Tauri `.deb`/`.rpm`).
    pub name: String,
    /// As the manager prints it: dpkg `[epoch:]upstream[-revision]`, rpm
    /// `[epoch:]version-release`.
    pub version: String,
}

/// The one package that stands for the install, out of `installed` (name to version): the
/// first of `names` that is there.
pub fn pick(
    manager: PackageManager,
    names: &[&str],
    installed: &BTreeMap<String, String>,
) -> Option<SystemPackage> {
    names.iter().find_map(|n| {
        installed.get(*n).map(|v| SystemPackage {
            manager,
            name: n.to_string(),
            version: v.clone(),
        })
    })
}

/// The release's product version (VERSION, SemVer spelling) from the Arch package version in
/// the manifest: no epoch (that's the Arch package's own), no pkgrel (Arch packaging only; a
/// `.deb`/`.rpm` has its own revision or release), and the pre-release's `-` put back
/// (release.py writes VERSION `0.2.4-rc.1` as pkgver `0.2.4rc.1`). `2:0.2.3-22` gives
/// `0.2.3`, `2:0.2.4rc.1-1` gives `0.2.4-rc.1`, `2:0.1.0.e17-1` stays `0.1.0.e17`.
pub fn product_version(arch: &str) -> String {
    let digits = arch.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if digits > 0 && arch.as_bytes().get(digits) == Some(&b':') {
        &arch[digits + 1..]
    } else {
        arch
    };
    let v = rest.rsplit_once('-').map_or(rest, |(v, _)| v);
    // A letter right after the X.Y.Z digits starts the pre-release (a dot before it doesn't:
    // `0.1.0.e17` has none)
    let core = core_len(v);
    let b = v.as_bytes();
    if core > 0 && b[core - 1].is_ascii_digit() && b.get(core).is_some_and(u8::is_ascii_alphabetic)
    {
        format!("{}-{}", &v[..core], &v[core..])
    } else {
        v.to_string()
    }
}

/// The length of `v`'s leading digits and dots (the X.Y.Z core).
fn core_len(v: &str) -> usize {
    v.bytes()
        .take_while(|c| c.is_ascii_digit() || *c == b'.')
        .count()
}

/// `v` with a pre-release written as dpkg and rpm sort it, before the final release: the `-` or
/// `~` right after the X.Y.Z core and before a letter becomes `~` (`0.2.4-rc.1` and
/// `0.2.4~rc.1-1` give `0.2.4~rc.1` and `0.2.4~rc.1-1`). Otherwise dpkg reads `-rc.1` as the
/// revision (after 0.2.4) and rpm can't hold a `-` in a version. A numeric revision or release
/// (`0.2.4-1`) stays.
fn tilde_pre_release(v: &str) -> String {
    let (epoch, rest) = match v.split_once(':') {
        Some((e, r)) if !e.is_empty() && e.bytes().all(|c| c.is_ascii_digit()) => {
            (&v[..e.len() + 1], r)
        }
        _ => ("", v),
    };
    let core = core_len(rest);
    let b = rest.as_bytes();
    let pre = core > 0
        && b[core - 1].is_ascii_digit()
        && matches!(b.get(core), Some(b'-' | b'~'))
        && b.get(core + 1).is_some_and(u8::is_ascii_alphabetic);
    if pre {
        format!("{epoch}{}~{}", &rest[..core], &rest[core + 1..])
    } else {
        v.to_string()
    }
}

/// Is the release (`product`, from [`product_version`]) newer than `installed`, in the order of
/// the manager that installed it?
pub fn release_is_newer(installed: &SystemPackage, product: &str) -> bool {
    // rpm: a version without a release matches any release (rpm's own rule for a dependency
    // without one), so 0.2.3 isn't newer than 0.2.3-1; dpkg: a missing revision is empty, so
    // 0.2.3 is older than 0.2.3-1
    match installed.manager {
        PackageManager::Pacman => {
            installed.manager.compare(product, &installed.version) == Ordering::Greater
        }
        // Both sides' pre-release as `~rc.N`, whichever way the package spelled it
        m => {
            m.compare(
                &tilde_pre_release(product),
                &tilde_pre_release(&installed.version),
            ) == Ordering::Greater
        }
    }
}

// ------------------------------------------------------------------ dpkg

/// `dpkg-query -W -f='${db:Status-Abbrev}\t${Package}\t${Version}\n' <names>` -> the installed
/// ones, name to version. The status's second letter is `i` only for an installed package
/// (`rc`: removed, its configuration files left; `un`: never installed).
pub fn parse_dpkg_query(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            let (status, name, version) = (it.next()?, it.next()?, it.next()?);
            (status.as_bytes().get(1) == Some(&b'i') && !name.is_empty() && !version.is_empty())
                .then(|| (name.to_string(), version.trim().to_string()))
        })
        .collect()
}

/// dpkg's order (Debian Policy §5.6.12): epoch as a number, then the upstream version, then the
/// revision, each with [`verrevcmp`]. A missing epoch is 0, a missing revision is empty.
pub fn dpkg_cmp(a: &str, b: &str) -> Ordering {
    let (e1, u1, r1) = dpkg_parse(a);
    let (e2, u2, r2) = dpkg_parse(b);
    e1.cmp(&e2)
        .then_with(|| verrevcmp(u1, u2))
        .then_with(|| verrevcmp(r1, r2))
}

/// `[epoch:]upstream[-revision]`: the epoch is the digits before the first colon, the revision
/// what follows the last hyphen.
fn dpkg_parse(v: &str) -> (u64, &str, &str) {
    let v = v.trim();
    let (epoch, rest) = match v.split_once(':') {
        Some((e, rest)) if !e.is_empty() && e.bytes().all(|c| c.is_ascii_digit()) => {
            (e.parse().unwrap_or(u64::MAX), rest)
        }
        _ => (0, v),
    };
    match rest.rsplit_once('-') {
        Some((u, r)) => (epoch, u, r),
        None => (epoch, rest, ""),
    }
}

/// dpkg's character weight outside digits: `~` before the end, the end before letters,
/// letters before everything else.
fn dpkg_order(c: Option<u8>) -> i32 {
    match c {
        None => 0,
        Some(c) if c.is_ascii_digit() => 0,
        Some(c) if c.is_ascii_alphabetic() => c as i32,
        Some(b'~') => -1,
        Some(c) => c as i32 + 256,
    }
}

/// dpkg's `verrevcmp`: alternating non-digit parts (by [`dpkg_order`]) and numbers.
fn verrevcmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    let digit = |s: &[u8], k: usize| s.get(k).is_some_and(u8::is_ascii_digit);
    while i < a.len() || j < b.len() {
        while (i < a.len() && !digit(a, i)) || (j < b.len() && !digit(b, j)) {
            let (ac, bc) = (dpkg_order(a.get(i).copied()), dpkg_order(b.get(j).copied()));
            if ac != bc {
                return ac.cmp(&bc);
            }
            i += 1;
            j += 1;
        }
        while a.get(i) == Some(&b'0') {
            i += 1;
        }
        while b.get(j) == Some(&b'0') {
            j += 1;
        }
        let mut first_diff = Ordering::Equal;
        while digit(a, i) && digit(b, j) {
            if first_diff == Ordering::Equal {
                first_diff = a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
        if digit(a, i) {
            return Ordering::Greater;
        }
        if digit(b, j) {
            return Ordering::Less;
        }
        if first_diff != Ordering::Equal {
            return first_diff;
        }
    }
    Ordering::Equal
}

// ------------------------------------------------------------------ rpm

/// Marks the lines `rpm -q --qf` prints for a package; rpm prints "package X is not installed"
/// for the others, on the same output.
pub const RPM_QF_MARK: &str = "pyrovision-pkg";

/// The query format for [`parse_rpm_q`].
pub fn rpm_query_format() -> String {
    format!("{RPM_QF_MARK}\\t%{{NAME}}\\t%{{EPOCH}}\\t%{{VERSION}}\\t%{{RELEASE}}\\n")
}

/// `rpm -q --qf <rpm_query_format()> <names>` -> name to `[epoch:]version-release` (rpm prints
/// `(none)` for no epoch).
pub fn parse_rpm_q(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            if it.next()? != RPM_QF_MARK {
                return None;
            }
            let (name, epoch, version, release) = (it.next()?, it.next()?, it.next()?, it.next()?);
            if name.is_empty() || version.is_empty() {
                return None;
            }
            let epoch = match epoch {
                "(none)" | "" => String::new(),
                e => format!("{e}:"),
            };
            let release = match release.trim() {
                "(none)" | "" => String::new(),
                r => format!("-{r}"),
            };
            Some((name.to_string(), format!("{epoch}{version}{release}")))
        })
        .collect()
}

/// rpm's order of `[epoch:]version[-release]`: epoch as a number (missing: 0), then the
/// version, then the release with [`rpmvercmp`], the release only when both have one.
pub fn rpm_evr_cmp(a: &str, b: &str) -> Ordering {
    let (e1, v1, r1) = rpm_parse(a);
    let (e2, v2, r2) = rpm_parse(b);
    e1.cmp(&e2)
        .then_with(|| rpmvercmp(v1, v2))
        .then_with(|| match (r1, r2) {
            (Some(r1), Some(r2)) => rpmvercmp(r1, r2),
            _ => Ordering::Equal,
        })
}

fn rpm_parse(v: &str) -> (u64, &str, Option<&str>) {
    let v = v.trim();
    let (epoch, rest) = match v.split_once(':') {
        Some((e, rest)) if !e.is_empty() && e.bytes().all(|c| c.is_ascii_digit()) => {
            (e.parse().unwrap_or(u64::MAX), rest)
        }
        _ => (0, v),
    };
    match rest.rsplit_once('-') {
        Some((ver, rel)) => (epoch, ver, Some(rel)),
        None => (epoch, rest, None),
    }
}

/// rpm's `rpmvercmp` (rpmio/rpmvercmp.c): alphanumeric segments, other characters only
/// separate; a number beats letters; `~` sorts before everything, the end included; `^` sorts
/// after the end but before anything else; whichever has segments left over wins.
pub fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut one, mut two) = (0usize, 0usize);
    let sep = |c: u8| !c.is_ascii_alphanumeric() && c != b'~' && c != b'^';
    while one < a.len() || two < b.len() {
        while one < a.len() && sep(a[one]) {
            one += 1;
        }
        while two < b.len() && sep(b[two]) {
            two += 1;
        }
        let (c1, c2) = (a.get(one).copied(), b.get(two).copied());
        if c1 == Some(b'~') || c2 == Some(b'~') {
            if c1 != Some(b'~') {
                return Ordering::Greater;
            }
            if c2 != Some(b'~') {
                return Ordering::Less;
            }
            one += 1;
            two += 1;
            continue;
        }
        if c1 == Some(b'^') || c2 == Some(b'^') {
            if c1.is_none() {
                return Ordering::Less;
            }
            if c2.is_none() {
                return Ordering::Greater;
            }
            if c1 != Some(b'^') {
                return Ordering::Greater;
            }
            if c2 != Some(b'^') {
                return Ordering::Less;
            }
            one += 1;
            two += 1;
            continue;
        }
        if one >= a.len() || two >= b.len() {
            break;
        }
        let isnum = a[one].is_ascii_digit();
        let take = |s: &[u8], mut k: usize| {
            while k < s.len()
                && (if isnum {
                    s[k].is_ascii_digit()
                } else {
                    s[k].is_ascii_alphabetic()
                })
            {
                k += 1;
            }
            k
        };
        let (end1, end2) = (take(a, one), take(b, two));
        if end2 == two {
            // Segments of different types: a number beats letters
            return if isnum {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let (mut s1, mut s2) = (&a[one..end1], &b[two..end2]);
        if isnum {
            while s1.first() == Some(&b'0') {
                s1 = &s1[1..];
            }
            while s2.first() == Some(&b'0') {
                s2 = &s2[1..];
            }
            match s1.len().cmp(&s2.len()) {
                Ordering::Equal => {}
                o => return o,
            }
        }
        match s1.cmp(s2) {
            Ordering::Equal => {}
            o => return o,
        }
        one = end1;
        two = end2;
    }
    match (one >= a.len(), two >= b.len()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        _ => Ordering::Greater,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sign(o: Ordering) -> i32 {
        match o {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }

    /// dpkg: Debian Policy §5.6.12's examples (`~~ < ~~a < ~ < (end) < a`) and dpkg's own rules
    /// (epoch first, a missing revision is empty, letters before other characters, leading
    /// zeros don't count).
    const DPKG: &[(&str, &str, i32)] = &[
        ("1.0", "1.0", 0),
        ("1.0", "2.0", -1),
        ("2.0.10", "2.0.9", 1),
        ("1.0~~", "1.0~~a", -1),
        ("1.0~~a", "1.0~", -1),
        ("1.0~", "1.0", -1),
        ("1.0", "1.0a", -1),
        ("1.0~rc1", "1.0", -1),
        ("1.0~rc1", "1.0~rc2", -1),
        ("1:1.0", "2.0", 1),
        ("0:1.0", "1.0", 0),
        ("1.0-1", "1.0-2", -1),
        ("1.0-1", "1.0", 1),
        ("1.0-0", "1.0", 0),
        ("1.0.0", "1.0", 1),
        ("1.2.3a", "1.2.3+b", -1),
        ("1.0+dfsg1-1", "1.0-1", 1),
        ("0.2.3", "0.2.3-1", -1),
        ("0.2.4", "0.2.3-1", 1),
        ("1.01", "1.1", 0),
        ("0.1.0.e17", "0.1.0.e9", 1),
        ("2.0.2-pyrovision.5", "2.0.2-pyrovision.10", -1),
        ("0.2.4~rc.1", "0.2.4", -1),
        ("0.2.4~rc.2", "0.2.4~rc.10", -1),
        ("0.2.4~rc.1-1", "0.2.4-1", -1),
    ];

    /// rpm: rpm's own test table (tests/rpmvercmp.at), a selection.
    const RPM: &[(&str, &str, i32)] = &[
        ("1.0", "1.0", 0),
        ("1.0", "2.0", -1),
        ("2.0", "2.0.1", -1),
        ("2.0.1a", "2.0.1", 1),
        ("5.5p1", "5.5p10", -1),
        ("10xyz", "10.1xyz", -1),
        ("xyz10", "xyz10.1", -1),
        ("xyz.4", "8", -1),
        ("6.0.rc1", "6.0", 1),
        ("10b2", "10a1", 1),
        ("1.0a", "1.0aa", -1),
        ("10.0001", "10.1", 0),
        ("10.0001", "10.0039", -1),
        ("4.999.9", "5.0", -1),
        ("2_0", "2.0", 0),
        ("+", "_", 0),
        ("1.0~rc1", "1.0", -1),
        ("1.0~rc1", "1.0~rc2", -1),
        ("1.0~rc1~git123", "1.0~rc1", -1),
        ("1.0^", "1.0", 1),
        ("1.0^git1", "1.0^git2", -1),
        ("1.0^git1", "1.01", -1),
        ("1.0^20160101", "1.0.1", -1),
        ("1.0^20160102", "1.0^20160101^git1", 1),
        ("1.0~rc1^git1", "1.0~rc1", 1),
        ("1.0^git1~pre", "1.0^git1", -1),
        ("0.2.4~rc.1", "0.2.4", -1),
        ("0.2.4~rc.2", "0.2.4~rc.10", -1),
    ];

    #[test]
    fn dpkg_order_matches_policy() {
        for &(a, b, want) in DPKG {
            assert_eq!(sign(dpkg_cmp(a, b)), want, "dpkg {a} vs {b}");
            assert_eq!(sign(dpkg_cmp(b, a)), -want, "dpkg {b} vs {a}");
        }
    }

    #[test]
    fn rpm_order_matches_rpmvercmp() {
        for &(a, b, want) in RPM {
            assert_eq!(sign(rpmvercmp(a, b)), want, "rpmvercmp {a} vs {b}");
            assert_eq!(sign(rpmvercmp(b, a)), -want, "rpmvercmp {b} vs {a}");
        }
        // Epoch first; a release only counts when both have one
        assert_eq!(rpm_evr_cmp("1:0.1", "0.9-1"), Ordering::Greater);
        assert_eq!(rpm_evr_cmp("0.2.3", "0.2.3-1"), Ordering::Equal);
        assert_eq!(rpm_evr_cmp("0.2.3-2", "0.2.3-10"), Ordering::Less);
        assert_eq!(rpm_evr_cmp("0.2.4", "0.2.3-9"), Ordering::Greater);
    }

    /// The same tables against the real tools where this machine has them (the Ubuntu CI
    /// image has dpkg; rpm 4.14+ has `rpm.vercmp` in its Lua).
    #[test]
    fn tables_agree_with_the_real_tools() {
        if Command::new("dpkg").arg("--version").output().is_ok() {
            for &(a, b, want) in DPKG {
                let op = match want {
                    -1 => "lt",
                    0 => "eq",
                    _ => "gt",
                };
                let ok = Command::new("dpkg")
                    .args(["--compare-versions", a, op, b])
                    .status()
                    .unwrap()
                    .success();
                assert!(ok, "dpkg --compare-versions {a} {op} {b}");
            }
        } else {
            eprintln!("no dpkg here: the dpkg table isn't checked against it");
        }
        if Command::new("rpm").arg("--version").output().is_ok() {
            for &(a, b, want) in RPM {
                let out = Command::new("rpm")
                    .arg("--eval")
                    .arg(format!("%{{lua: print(rpm.vercmp('{a}', '{b}'))}}"))
                    .output()
                    .unwrap();
                let got: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
                assert_eq!(got.signum(), want, "rpm.vercmp({a}, {b})");
            }
        } else {
            eprintln!("no rpm here: the rpm table isn't checked against it");
        }
    }

    #[test]
    fn product_version_drops_arch_epoch_and_pkgrel() {
        assert_eq!(product_version("2:0.2.3-22"), "0.2.3");
        assert_eq!(product_version("2:0.1.0.e17-1"), "0.1.0.e17");
        assert_eq!(product_version("0.2.3-1"), "0.2.3");
        assert_eq!(product_version("0.2.3"), "0.2.3");
        // release.py's pkgver for VERSION 0.2.4-rc.1
        assert_eq!(product_version("2:0.2.4rc.1-1"), "0.2.4-rc.1");
        assert_eq!(product_version("0.2.4rc.10"), "0.2.4-rc.10");
        // A tester drop's package
        assert_eq!(product_version("2:0.2.5e01-1"), "0.2.5-e01");
    }

    #[test]
    fn pre_release_written_with_a_tilde() {
        assert_eq!(tilde_pre_release("0.2.4-rc.1"), "0.2.4~rc.1");
        assert_eq!(tilde_pre_release("0.2.4~rc.1"), "0.2.4~rc.1");
        assert_eq!(tilde_pre_release("0.2.4~rc.1-1"), "0.2.4~rc.1-1");
        assert_eq!(tilde_pre_release("1:0.2.4-rc.1"), "1:0.2.4~rc.1");
        assert_eq!(tilde_pre_release("0.2.4-1"), "0.2.4-1");
        assert_eq!(tilde_pre_release("0.2.4"), "0.2.4");
        assert_eq!(tilde_pre_release("0.1.0.e17"), "0.1.0.e17");
    }

    /// Pre-releases against finals, for both managers: (installed, release from the manifest's
    /// Arch version, offered?).
    #[test]
    fn pre_releases_order_before_the_final() {
        let p = |manager, version: &str| SystemPackage {
            manager,
            name: "pyrovision-host".into(),
            version: version.into(),
        };
        use PackageManager::*;
        let table: &[(PackageManager, &str, &str, bool)] = &[
            // The Tauri .deb of VERSION 0.2.4-rc.1 says 0.2.4-rc.1 (dpkg revision `rc.1`)
            (Dpkg, "0.2.4-rc.1", "2:0.2.4-1", true),
            (Dpkg, "0.2.4~rc.1", "2:0.2.4-1", true),
            (Rpm, "0.2.4~rc.1-1", "2:0.2.4-1", true),
            (Rpm, "0.2.4-rc.1", "2:0.2.4-1", true),
            // The same rc: nothing new
            (Dpkg, "0.2.4-rc.1", "2:0.2.4rc.1-1", false),
            (Dpkg, "0.2.4~rc.1", "2:0.2.4rc.1-1", false),
            (Rpm, "0.2.4~rc.1-1", "2:0.2.4rc.1-1", false),
            (Rpm, "0.2.4-rc.1", "2:0.2.4rc.1-1", false),
            // The final installed: its rc isn't an update
            (Dpkg, "0.2.4", "2:0.2.4rc.1-1", false),
            (Dpkg, "0.2.4-1", "2:0.2.4rc.1-1", false),
            (Rpm, "0.2.4", "2:0.2.4rc.1-1", false),
            (Rpm, "0.2.4-1", "2:0.2.4rc.1-1", false),
            // rc to rc, numbers as numbers
            (Dpkg, "0.2.4-rc.1", "2:0.2.4rc.2-1", true),
            (Dpkg, "0.2.4-rc.2", "2:0.2.4rc.10-1", true),
            (Dpkg, "0.2.4-rc.10", "2:0.2.4rc.2-1", false),
            (Rpm, "0.2.4~rc.1-1", "2:0.2.4rc.2-1", true),
            (Rpm, "0.2.4~rc.2-1", "2:0.2.4rc.10-1", true),
            (Rpm, "0.2.4~rc.10-1", "2:0.2.4rc.2-1", false),
            // The next version's rc is newer than this final
            (Dpkg, "0.2.3", "2:0.2.4rc.1-1", true),
            (Rpm, "0.2.3-1", "2:0.2.4rc.1-1", true),
        ];
        for &(manager, have, arch, want) in table {
            let product = product_version(arch);
            assert_eq!(
                release_is_newer(&p(manager, have), &product),
                want,
                "{manager:?} {have} vs {arch} ({product})"
            );
        }
    }

    #[test]
    fn release_newer_per_manager() {
        let p = |manager, version: &str| SystemPackage {
            manager,
            name: "pyrovision-host".into(),
            version: version.into(),
        };
        use PackageManager::*;
        // The Tauri .deb/.rpm say the Host's version as it is
        assert!(release_is_newer(&p(Dpkg, "0.2.2"), "0.2.3"));
        assert!(!release_is_newer(&p(Dpkg, "0.2.3"), "0.2.3"));
        assert!(!release_is_newer(&p(Dpkg, "0.2.3-1"), "0.2.3"));
        assert!(!release_is_newer(&p(Dpkg, "0.2.4"), "0.2.3"));
        assert!(release_is_newer(&p(Dpkg, "0.2.3~rc.1"), "0.2.3"));
        assert!(release_is_newer(&p(Rpm, "0.2.2-1"), "0.2.3"));
        assert!(!release_is_newer(&p(Rpm, "0.2.3-1"), "0.2.3"));
        assert!(!release_is_newer(&p(Rpm, "1:0.1.0-1"), "0.2.3"));
        assert!(release_is_newer(&p(Pacman, "2:0.2.3-1"), "2:0.2.3-2"));
    }

    #[test]
    fn parses_dpkg_query() {
        let out = "ii \tpyrovision-host\t0.2.3\n\
                   rc \tpyrovision-engine\t0.2.1-1\n\
                   un \tpyrovision\t\n\
                   hi \tother\t1:2.0-3\n";
        let m = parse_dpkg_query(out);
        assert_eq!(m.len(), 2, "{m:?}");
        assert_eq!(m["pyrovision-host"], "0.2.3");
        assert_eq!(m["other"], "1:2.0-3");
        assert!(parse_dpkg_query("").is_empty());
    }

    #[test]
    fn parses_rpm_q() {
        let out = format!(
            "{RPM_QF_MARK}\tpyrovision-host\t(none)\t0.2.3\t1\n\
             package pyrovision-engine is not installed\n\
             {RPM_QF_MARK}\tpyrovision\t3\t0.2.4\t2.fc44\n"
        );
        let m = parse_rpm_q(&out);
        assert_eq!(m.len(), 2, "{m:?}");
        assert_eq!(m["pyrovision-host"], "0.2.3-1");
        assert_eq!(m["pyrovision"], "3:0.2.4-2.fc44");
        assert_eq!(
            rpm_query_format(),
            "pyrovision-pkg\\t%{NAME}\\t%{EPOCH}\\t%{VERSION}\\t%{RELEASE}\\n"
        );
    }

    #[test]
    fn picks_the_first_name_there() {
        let m: BTreeMap<String, String> = [("pyrovision-host", "0.2.3"), ("pyrovision", "0.2.4")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect();
        let p = pick(
            PackageManager::Dpkg,
            &["pyrovision", "pyrovision-engine", "pyrovision-host"],
            &m,
        )
        .unwrap();
        assert_eq!(p.name, "pyrovision");
        assert_eq!(p.version, "0.2.4");
        assert!(pick(PackageManager::Rpm, &["x"], &m).is_none());
    }
}
