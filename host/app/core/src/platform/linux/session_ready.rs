//! Session readiness on GNOME and KDE (GNOME/KDE plan §4.4, decision 12, task P1.14): a PC
//! that nobody touched since a restart or for hours still streams when a device connects. Three
//! settings matter, each a Health check on GNOME and KDE only:
//! - Automatic login: the login manager keeps it in root's files, so the Host only reads them
//!   and says where to turn it on. No fix, no write.
//! - Automatic lock: GNOME closes every capture on lock, KDE streams its lock screen. The fix
//!   turns it off in the user's own settings (GNOME `lock-enabled`, which also covers the lock
//!   at resume, gnome-shell `screenShield.js:238-243`; KDE `kscreenlockerrc` `Autolock` and
//!   `LockOnResume`, kscreenlocker 6.8.3 `kscreenlockersettings.kcfg`).
//! - Sleep when idle on AC: GNOME `sleep-inactive-ac-type 'nothing'`; KDE `powerdevilrc`
//!   `[AC][SuspendAndShutdown] AutoSuspendAction=0` (NoAction, powerdevil 6.8.3
//!   `powerdevilenums.h:23`).
//!
//! Each fix asks first (the check's confirm question) and shows its commands. Before it writes,
//! it keeps the old values in `session-undo.json` next to the Host's config; Settings offers
//! Undo for each setting it changed. Undo puts back only a value that is still the one the fix
//! wrote (a later change by the user stays). KDE's daemons are told to read their files again,
//! as their settings pages do (`org.kde.screensaver.configure`, PowerDevil `refreshStatus`).

use super::common::run;
use crate::error::{Error, Result};
use crate::health::{CheckState, HealthCheck};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The desktops this applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desk {
    Gnome,
    Kde,
}

pub const AUTOLOGIN: &str = "session_autologin";
pub const LOCK: &str = "session_lock";
pub const SLEEP: &str = "session_sleep";
/// A setting's Undo is its check id with this after it (`session_lock_undo`).
pub const UNDO_SUFFIX: &str = "_undo";
const UNDO_FILE: &str = "session-undo.json";

/// One stored setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    /// `gsettings get|set|reset <schema> <key>`
    GSettings {
        schema: &'static str,
        key: &'static str,
    },
    /// `kreadconfig6`/`kwriteconfig6 --file <file> --group <g>… --key <key>`; `unset` is the
    /// value the program uses when the file has none.
    KConfig {
        file: &'static str,
        groups: &'static [&'static str],
        key: &'static str,
        unset: Unset,
    },
}

/// What a KDE program uses when its file has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unset {
    Is(&'static str),
    /// PowerDevil's idle sleep: Sleep (1) on a PC that can sleep, NoAction (0) in a VM or on a
    /// PC that can't (powerdevil 6.8.3 `powerdevilsettingsdefaults.cpp:87-100`; VM = systemd's
    /// `Virtualization` not empty, `powerdevilpowermanagement.cpp:200-218`).
    PowerDevilSuspend,
}

impl Unset {
    fn value(self, cmd: &Runner<'_>) -> &'static str {
        match self {
            Unset::Is(v) => v,
            Unset::PowerDevilSuspend => {
                // `s "kvm"`, `s ""`; an answer that can't be read counts as able to sleep, so
                // the check still offers the fix
                let word = |args: &[&str]| {
                    cmd("busctl", args).ok().and_then(|o| {
                        o.trim()
                            .strip_prefix("s ")
                            .map(|w| w.trim_matches('"').to_string())
                    })
                };
                let vm = word(&[
                    "get-property",
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1",
                    "org.freedesktop.systemd1.Manager",
                    "Virtualization",
                ])
                .is_some_and(|v| !v.is_empty());
                let can_sleep = word(&[
                    "call",
                    "org.freedesktop.login1",
                    "/org/freedesktop/login1",
                    "org.freedesktop.login1.Manager",
                    "CanSuspend",
                ])
                .is_none_or(|v| v == "yes" || v == "challenge");
                if !vm && can_sleep {
                    "1"
                } else {
                    "0"
                }
            }
        }
    }
}

impl Key {
    /// Its name in the undo file.
    fn id(&self) -> String {
        match self {
            Key::GSettings { schema, key } => format!("gsettings {schema} {key}"),
            Key::KConfig {
                file, groups, key, ..
            } => format!("kconfig {file} {} {key}", groups.join("/")),
        }
    }

    fn kconfig_args(file: &str, groups: &[&str], key: &str) -> Vec<String> {
        let mut a = vec!["--file".to_string(), file.to_string()];
        for g in groups {
            a.push("--group".into());
            a.push(g.to_string());
        }
        a.push("--key".into());
        a.push(key.into());
        a
    }

    /// The command that reads it.
    fn read_cmd(&self) -> (&'static str, Vec<String>) {
        match *self {
            Key::GSettings { schema, key } => {
                ("gsettings", vec!["get".into(), schema.into(), key.into()])
            }
            Key::KConfig {
                file, groups, key, ..
            } => ("kreadconfig6", Self::kconfig_args(file, groups, key)),
        }
    }

    /// The command that writes `value`, or puts back the program's own value (`None`).
    fn write_cmd(&self, value: Option<&str>) -> (&'static str, Vec<String>) {
        match (*self, value) {
            (Key::GSettings { schema, key }, Some(v)) => (
                "gsettings",
                vec!["set".into(), schema.into(), key.into(), v.into()],
            ),
            (Key::GSettings { schema, key }, None) => {
                ("gsettings", vec!["reset".into(), schema.into(), key.into()])
            }
            (
                Key::KConfig {
                    file, groups, key, ..
                },
                v,
            ) => {
                let mut a = Self::kconfig_args(file, groups, key);
                match v {
                    Some(v) => a.push(v.into()),
                    None => a.push("--delete".into()),
                }
                ("kwriteconfig6", a)
            }
        }
    }

    /// The raw stored value: `None` when KDE's file has none (GSettings always answers).
    fn read(&self, cmd: &Runner<'_>) -> Result<Option<String>> {
        let (prog, args) = self.read_cmd();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = cmd(prog, &args)?;
        let v = out.trim();
        Ok(match self {
            Key::KConfig { .. } if v.is_empty() => None,
            _ => Some(v.to_string()),
        })
    }

    /// What the desktop acts on, for a raw value.
    fn effective(&self, raw: Option<&str>, cmd: &Runner<'_>) -> String {
        let v = match (self, raw) {
            (_, Some(v)) => v,
            (Key::KConfig { unset, .. }, None) => unset.value(cmd),
            (Key::GSettings { .. }, None) => "",
        };
        norm(v)
    }

    /// The value Undo puts back for `raw`. GSettings always answers with a value, its
    /// default too: when the user's dconf database has none for the key, `None`, so Undo
    /// resets the key rather than pinning today's default. Without `dconf`, the value itself.
    fn undo_value(&self, cmd: &Runner<'_>, raw: Option<String>) -> Option<String> {
        match self {
            Key::GSettings { schema, key } => {
                // Both schemas live at their id's path (/org/gnome/desktop/screensaver/ …)
                let path = format!("/{}/{key}", schema.replace('.', "/"));
                match cmd("dconf", &["read", &path]) {
                    Ok(out) if out.trim().is_empty() => None,
                    _ => raw,
                }
            }
            Key::KConfig { .. } => raw,
        }
    }

    fn write(&self, cmd: &Runner<'_>, value: Option<&str>) -> Result<()> {
        let (prog, args) = self.write_cmd(value);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        cmd(prog, &args).map(|_| ())
    }
}

/// Values compare without case or GVariant quotes (`'nothing'`, `false`, `False`).
fn norm(v: &str) -> String {
    v.trim().trim_matches('\'').to_ascii_lowercase()
}

/// A setting the fix writes: each key and the value it gets.
struct Setting {
    id: &'static str,
    writes: &'static [(Key, &'static str)],
    /// The D-Bus call that makes the daemon read its file again (KDE), `busctl --user call …`.
    notify: Option<&'static [&'static str]>,
}

const GNOME_LOCK: Setting = Setting {
    id: LOCK,
    writes: &[(
        Key::GSettings {
            schema: "org.gnome.desktop.screensaver",
            key: "lock-enabled",
        },
        "false",
    )],
    notify: None,
};
const GNOME_SLEEP: Setting = Setting {
    id: SLEEP,
    writes: &[(
        Key::GSettings {
            schema: "org.gnome.settings-daemon.plugins.power",
            key: "sleep-inactive-ac-type",
        },
        "'nothing'",
    )],
    notify: None,
};
const KDE_LOCK: Setting = Setting {
    id: LOCK,
    writes: &[
        (
            Key::KConfig {
                file: "kscreenlockerrc",
                groups: &["Daemon"],
                key: "Autolock",
                unset: Unset::Is("true"),
            },
            "false",
        ),
        (
            Key::KConfig {
                file: "kscreenlockerrc",
                groups: &["Daemon"],
                key: "LockOnResume",
                unset: Unset::Is("true"),
            },
            "false",
        ),
    ],
    notify: Some(&[
        "--user",
        "call",
        "org.kde.screensaver",
        "/ScreenSaver",
        "org.kde.screensaver",
        "configure",
    ]),
};
const KDE_SLEEP: Setting = Setting {
    id: SLEEP,
    writes: &[(
        Key::KConfig {
            file: "powerdevilrc",
            groups: &["AC", "SuspendAndShutdown"],
            key: "AutoSuspendAction",
            unset: Unset::PowerDevilSuspend,
        },
        "0",
    )],
    notify: Some(&[
        "--user",
        "call",
        "org.kde.Solid.PowerManagement",
        "/org/kde/Solid/PowerManagement",
        "org.kde.Solid.PowerManagement",
        "refreshStatus",
    ]),
};

fn setting(desk: Desk, id: &str) -> Option<&'static Setting> {
    match (desk, id) {
        (Desk::Gnome, LOCK) => Some(&GNOME_LOCK),
        (Desk::Gnome, SLEEP) => Some(&GNOME_SLEEP),
        (Desk::Kde, LOCK) => Some(&KDE_LOCK),
        (Desk::Kde, SLEEP) => Some(&KDE_SLEEP),
        _ => None,
    }
}

/// Runs a program and returns its output (the real one is [`run`]; tests pass a fake).
pub type Runner<'a> = dyn Fn(&str, &[&str]) -> Result<String> + 'a;

/// One kept value: what it was before the fix (`None`: KDE's file or the user's dconf had
/// none, so Undo deletes or resets the key) and what the fix
/// wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Saved {
    key: String,
    old: Option<String>,
    set: String,
}

type UndoFile = BTreeMap<String, Vec<Saved>>;

/// The kept values for what the window shows: a file that can't be read shows none.
fn load(path: &Path) -> UndoFile {
    load_checked(path).unwrap_or_default()
}

/// The kept values before a fix or an Undo changes them: a file that is there but can't be
/// read or parsed is an error, so its values are never written over.
fn load_checked(path: &Path) -> Result<UndoFile> {
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(UndoFile::new()),
        r => r,
    };
    text.ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| {
            Error::internal(format!(
                "Pyrovision Host can't read the earlier values it kept in {}. Move that file \
                 away, then try again.",
                path.display()
            ))
        })
}

fn save(path: &Path, undo: &UndoFile) -> Result<()> {
    if undo.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_vec_pretty(undo).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The undo file, next to the Host's config (Settings › Remove Pyrovision lists that folder).
pub fn undo_file() -> PathBuf {
    crate::store::config_home()
        .join("pyrovision")
        .join(UNDO_FILE)
}

/// The settings that are not yet as the fix leaves them.
fn is_ready(s: &Setting, cmd: &Runner<'_>) -> Result<bool> {
    for (k, want) in s.writes {
        if k.effective(k.read(cmd)?.as_deref(), cmd) != norm(want) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The commands a fix runs, one per line, as Health shows them.
fn shown_commands(s: &Setting) -> String {
    s.writes
        .iter()
        .map(|(k, v)| {
            let (prog, args) = k.write_cmd(Some(v));
            std::iter::once(prog.to_string())
                .chain(args.into_iter().map(|a| {
                    if a.contains('\'') || a.contains(' ') {
                        format!("\"{a}\"")
                    } else {
                        a
                    }
                }))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn notify(s: &Setting, cmd: &Runner<'_>) {
    if let Some(args) = s.notify {
        // The file is written either way; the daemon reads it at the next login at the latest
        if let Err(e) = cmd("busctl", args) {
            crate::hlog!("pyrovision: session setup: could not reload the setting: {e}");
        }
    }
}

/// Run a session fix (`session_lock`, `session_sleep`) or its Undo (`…_undo`). `Ok(false)`:
/// not one of these ids.
pub fn fix(desk: Desk, id: &str, cmd: &Runner<'_>, undo_path: &Path) -> Result<bool> {
    if let Some(base) = id.strip_suffix(UNDO_SUFFIX) {
        return match setting(desk, base) {
            Some(s) => undo(s, cmd, undo_path).map(|_| true),
            None => Ok(false),
        };
    }
    match setting(desk, id) {
        Some(s) => apply(s, cmd, undo_path).map(|_| true),
        None => Ok(false),
    }
}

fn apply(s: &Setting, cmd: &Runner<'_>, undo_path: &Path) -> Result<()> {
    let mut undo = load_checked(undo_path)?;
    let mut kept = undo.get(s.id).cloned().unwrap_or_default();
    let mut changes = vec![];
    for (k, want) in s.writes {
        let raw = k.read(cmd)?;
        if k.effective(raw.as_deref(), cmd) == norm(want) {
            continue;
        }
        // A value kept by an earlier fix stays: it is the user's own
        if !kept.iter().any(|v| v.key == k.id()) {
            kept.push(Saved {
                key: k.id(),
                old: k.undo_value(cmd, raw),
                set: want.to_string(),
            });
        }
        changes.push((k, *want));
    }
    if changes.is_empty() {
        return Ok(());
    }
    // Kept before anything changes, so a write that stops half way can still be undone
    undo.insert(s.id.to_string(), kept);
    save(undo_path, &undo)?;
    for (k, want) in changes {
        k.write(cmd, Some(want))?;
    }
    notify(s, cmd);
    Ok(())
}

fn undo(s: &Setting, cmd: &Runner<'_>, undo_path: &Path) -> Result<()> {
    let mut undo = load_checked(undo_path)?;
    let Some(kept) = undo.get(s.id).cloned() else {
        return Err(Error::not_found(
            "Pyrovision Host has no earlier value to put back.",
        ));
    };
    let mut changed = false;
    for v in &kept {
        let Some((k, _)) = s.writes.iter().find(|(k, _)| k.id() == v.key) else {
            continue;
        };
        // Changed since by the user: theirs stays
        if k.effective(k.read(cmd)?.as_deref(), cmd) != norm(&v.set) {
            continue;
        }
        k.write(cmd, v.old.as_deref())?;
        changed = true;
    }
    undo.remove(s.id);
    save(undo_path, &undo)?;
    if changed {
        notify(s, cmd);
    }
    Ok(())
}

/// The settings with a kept value (id, name), for Settings › Remove Pyrovision's list.
pub fn kept(undo_path: &Path) -> Vec<(&'static str, &'static str)> {
    let undo = load(undo_path);
    [LOCK, SLEEP]
        .into_iter()
        .filter(|id| undo.contains_key(*id))
        .map(|id| (id, title(id)))
        .collect()
}

/// Settings › Remove Pyrovision: every setting the Host changed goes back, as each Undo does
/// (its Settings card goes with the app). The desktop is the one the values were kept on,
/// known by their keys. Each setting's result; `Err` alone when the kept values can't be read.
pub fn undo_all(cmd: &Runner<'_>, undo_path: &Path) -> Result<Vec<(&'static str, Result<()>)>> {
    let undo = load_checked(undo_path)?;
    let all = [&GNOME_LOCK, &GNOME_SLEEP, &KDE_LOCK, &KDE_SLEEP];
    Ok([LOCK, SLEEP]
        .into_iter()
        .filter_map(|id| {
            let kept = undo.get(id)?;
            let s = all.iter().find(|s| {
                s.id == id
                    && kept
                        .iter()
                        .all(|v| s.writes.iter().any(|(k, _)| k.id() == v.key))
            })?;
            Some((id, self::undo(s, cmd, undo_path)))
        })
        .collect())
}

/// [`undo_all`] on this PC.
pub fn undo_all_here() -> Result<Vec<(&'static str, Result<()>)>> {
    undo_all(&run, &undo_file())
}

/// Whether automatic login is on for `user`, from the login manager's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autologin {
    On,
    Off,
    /// A file of the login manager exists but can't be read ([`Known::logins_unreadable`]),
    /// or none was found and the login manager isn't one whose default is known
    /// ([`autologin_on`]).
    Unknown,
}

/// The value of `key` in `[section]` of an INI-style file, the last one winning.
fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut in_section = false;
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_section = name.trim().eq_ignore_ascii_case(section);
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                found = Some(v.trim().to_string());
            }
        }
    }
    found
}

/// GDM: `[daemon]` `AutomaticLoginEnable=true` and `AutomaticLogin=<user>`. SDDM and Plasma's
/// login manager: `[Autologin]` `User=<user>`, files read in order, the last value winning.
/// `files`: the files that could be read, in the order the login manager reads them. None
/// at all is Off ([`autologin_on`] keeps that to these login managers): with no file each uses
/// its defaults, which sign no one in
/// (`gdm.schemas` `daemon/AutomaticLoginEnable` false; `man 5 sddm.conf` and
/// `sddm --example-config`: `[Autologin]` `User=` empty). A stock Debian 13 SDDM install has
/// no file at all. A file that exists but can't be read is [`Known::logins_unreadable`]'s.
pub fn autologin_from(desk: Desk, files: &[String], user: &str) -> Autologin {
    let on = match desk {
        Desk::Gnome => {
            let last = |key| files.iter().rev().find_map(|t| ini_value(t, "daemon", key));
            let enabled = last("AutomaticLoginEnable")
                .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1"));
            enabled && last("AutomaticLogin").as_deref() == Some(user)
        }
        Desk::Kde => {
            files
                .iter()
                .rev()
                .find_map(|t| ini_value(t, "Autologin", "User"))
                .as_deref()
                == Some(user)
        }
    };
    if on {
        Autologin::On
    } else {
        Autologin::Off
    }
}

/// The login manager systemd starts: the name `display-manager.service` links to, such as
/// `sddm.service`. `None` with no link.
fn display_manager() -> Option<String> {
    std::fs::read_link("/etc/systemd/system/display-manager.service")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// [`autologin_from`] on a PC whose login manager is `manager` ([`display_manager`]). No file
/// at all is Off only for the login managers whose default is known (GDM: `gdm.service`, or
/// Debian's `gdm3.service`, ASSUMED name; SDDM; Plasma Login Manager). Any other one (LightDM,
/// greetd, ly) keeps automatic login in files these checks don't read: Unknown.
pub fn autologin_on(desk: Desk, manager: Option<&str>, files: &[String], user: &str) -> Autologin {
    let known = manager.is_some_and(|m| match desk {
        Desk::Gnome => matches!(m, "gdm.service" | "gdm3.service"),
        Desk::Kde => matches!(m, "sddm.service" | "plasmalogin.service"),
    });
    if files.is_empty() && !known {
        return Autologin::Unknown;
    }
    autologin_from(desk, files, user)
}

/// Whether LightDM's file says anything on a PC whose login manager is `manager`: when LightDM
/// is it, or when no link says which one is. A file left over from LightDM on a GDM or SDDM PC
/// must not turn the check On.
pub fn lightdm_counts(manager: Option<&str>) -> bool {
    manager.is_none_or(|m| m == "lightdm.service")
}

/// The `*.conf` files of a folder, by name.
fn conf_dir(dir: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "conf"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The login manager's files on this PC, in the order it reads them. GDM: Debian's
/// `/etc/gdm3/daemon.conf`, Ubuntu's `/etc/gdm3/custom.conf`, Fedora's `/etc/gdm/custom.conf`. KDE: SDDM's or Plasma's login
/// manager's (Fedora 45), each the system folder, then `/etc`'s folder, then the main file.
fn login_files(desk: Desk, manager: Option<&str>) -> Vec<String> {
    let paths: Vec<PathBuf> = match desk {
        Desk::Gnome => vec![
            "/etc/gdm3/daemon.conf".into(),
            "/etc/gdm3/custom.conf".into(),
            "/etc/gdm/custom.conf".into(),
        ],
        Desk::Kde => {
            let sddm = || {
                let mut v = conf_dir("/usr/lib/sddm/sddm.conf.d");
                v.extend(conf_dir("/etc/sddm.conf.d"));
                v.push("/etc/sddm.conf".into());
                v
            };
            let plasma = || {
                let mut v = conf_dir("/usr/lib/plasmalogin/plasmalogin.conf.d");
                v.extend(conf_dir("/etc/plasmalogin.conf.d"));
                v.push("/etc/plasmalogin.conf".into());
                v
            };
            match manager.unwrap_or_default() {
                "sddm.service" => sddm(),
                "plasmalogin.service" => plasma(),
                _ => {
                    let mut v = sddm();
                    v.extend(plasma());
                    v
                }
            }
        }
    };
    paths
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect()
}

fn current_user() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(|| {
            // SAFETY: getuid has no preconditions; getpwuid's result is read at once
            unsafe {
                let pw = libc::getpwuid(libc::getuid());
                (!pw.is_null()).then(|| {
                    std::ffi::CStr::from_ptr((*pw).pw_name)
                        .to_string_lossy()
                        .into_owned()
                })
            }
        })
        .unwrap_or_default()
}

fn autologin_check(desk: Desk, state: Autologin) -> HealthCheck {
    let title = "Automatic login";
    match state {
        Autologin::On => HealthCheck::new(
            AUTOLOGIN,
            title,
            CheckState::Ok,
            "On. After a restart, devices can connect with no one at this PC.",
        ),
        Autologin::Off => HealthCheck::new(
            AUTOLOGIN,
            title,
            CheckState::Warn,
            match desk {
                Desk::Gnome => {
                    "Off, so devices can't connect after a restart until you log in. Turn it on \
                     in Settings › System › Users if only you use this PC."
                }
                Desk::Kde => {
                    "Off, so devices can't connect after a restart until you log in. Turn it on \
                     in System Settings › Login Screen if only you use this PC."
                }
            },
        ),
        Autologin::Unknown => HealthCheck::new(
            AUTOLOGIN,
            title,
            CheckState::Unknown,
            "Pyrovision Host can't read the login screen's settings.",
        ),
    }
}

/// A setting's name, as Health and Remove Pyrovision show it.
fn title(id: &str) -> &'static str {
    match id {
        LOCK => "Automatic lock",
        _ => "Sleep when idle",
    }
}

/// `off_anyway`: known to be off by another setting ([`Known`]), so it isn't read.
fn setting_check(
    desk: Desk,
    s: &Setting,
    cmd: &Runner<'_>,
    undo: &UndoFile,
    off_anyway: bool,
) -> HealthCheck {
    let title = title(s.id);
    let (on, off, fix, confirm, undo_label, undo_confirm) = match s.id {
        LOCK => (
            match desk {
                Desk::Gnome => {
                    "On. Once this PC locks itself, devices can't stream until you unlock it here."
                }
                Desk::Kde => "On. Once this PC locks itself, devices see its lock screen.",
            },
            "Off. Devices can connect after this PC sits idle.",
            "Never lock",
            "This PC won't lock itself any more, so anyone at it can use your account. You can \
             undo this in Settings.",
            "Lock again",
            "This PC locks itself again when it sits idle.",
        ),
        _ => (
            "On. Once this PC sleeps, devices can't connect until someone wakes it.",
            "Off while plugged in. Devices can connect any time.",
            "Never sleep",
            "This PC stays on while plugged in, but its monitors still turn off. You can undo \
             this in Settings.",
            "Sleep again",
            "This PC goes back to sleeping when it sits idle.",
        ),
    };
    let ready = if off_anyway {
        Ok(true)
    } else {
        is_ready(s, cmd)
    };
    let mut c = match ready {
        Ok(true) => HealthCheck::new(s.id, title, CheckState::Ok, off),
        Ok(false) => HealthCheck::new(s.id, title, CheckState::Warn, on)
            .with_fix(fix, Some(shown_commands(s)))
            .with_confirm(confirm),
        Err(e) => HealthCheck::new(
            s.id,
            title,
            CheckState::Unknown,
            "Pyrovision Host can't read this setting.",
        )
        .with_reason(Some(e.message)),
    };
    if undo.contains_key(s.id) {
        c = c.with_undo(undo_label, undo_confirm);
    }
    c
}

/// The three checks for this desktop.
pub fn checks_with(
    desk: Desk,
    cmd: &Runner<'_>,
    undo_path: &Path,
    autologin: Autologin,
) -> Vec<HealthCheck> {
    checks_known(desk, cmd, undo_path, autologin, Known::default())
}

/// What Health's read-only reading ([`super::session`], P1.10) knows that these checks don't
/// read themselves. Each only turns a warning into Ok or Unknown, never the other way.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known {
    /// LightDM signs the user in by itself (these checks read GDM's, SDDM's and Plasma Login
    /// Manager's files only); only where LightDM's file counts ([`lightdm_counts`]).
    pub lightdm_autologin: bool,
    /// A login screen's file exists but can't be read, and none that could be read signs the
    /// user in.
    pub logins_unreadable: bool,
    /// GNOME: no lock by itself although `lock-enabled` is on (`org.gnome.desktop.lockdown
    /// disable-lock-screen`).
    pub lock_off: bool,
    /// GNOME: no sleep on AC power although the action isn't `'nothing'` (`'blank'`, a
    /// timeout of 0, or a virtual machine).
    pub sleep_off: bool,
}

/// [`checks_with`], with what [`Known`] adds.
pub fn checks_known(
    desk: Desk,
    cmd: &Runner<'_>,
    undo_path: &Path,
    autologin: Autologin,
    known: Known,
) -> Vec<HealthCheck> {
    let undo = load(undo_path);
    let (lock, sleep) = match desk {
        Desk::Gnome => (&GNOME_LOCK, &GNOME_SLEEP),
        Desk::Kde => (&KDE_LOCK, &KDE_SLEEP),
    };
    let autologin = if known.lightdm_autologin {
        Autologin::On
    } else if autologin == Autologin::Off && known.logins_unreadable {
        Autologin::Unknown
    } else {
        autologin
    };
    vec![
        autologin_check(desk, autologin),
        setting_check(desk, lock, cmd, &undo, known.lock_off),
        setting_check(desk, sleep, cmd, &undo, known.sleep_off),
    ]
}

/// The checks on this PC. Health shows only these on GNOME and KDE: they replaced its earlier
/// read-only "Unattended streaming" check, whose extra readings come in through [`Known`].
pub fn checks(desk: Desk) -> Vec<HealthCheck> {
    let user = current_user();
    let manager = display_manager();
    let manager = manager.as_deref();
    let autologin = autologin_on(desk, manager, &login_files(desk, manager), &user);
    let gnome = match desk {
        Desk::Gnome => super::session::read(crate::health::LinuxDesktop::Gnome),
        Desk::Kde => None,
    };
    let known = Known {
        lightdm_autologin: lightdm_counts(manager) && super::session::lightdm_autologin(&user),
        logins_unreadable: super::session::autologin_for(&user).is_none(),
        lock_off: gnome.is_some_and(|s| s.auto_lock == Some(false)),
        sleep_off: gnome.is_some_and(|s| s.suspend_on_ac == Some(false)),
    };
    checks_known(desk, &run, &undo_file(), autologin, known)
}

/// A fix on this PC; `Ok(false)` when `id` is not a session check's.
pub fn fix_here(desk: Desk, id: &str) -> Result<bool> {
    fix(desk, id, &run, &undo_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// A fake gsettings, kreadconfig6, kwriteconfig6 and busctl over a map of values.
    struct Fake {
        values: RefCell<HashMap<String, String>>,
        calls: RefCell<Vec<String>>,
        fail_write: RefCell<bool>,
        /// `dconf read`: `None` = not installed; else the keys the user's database holds
        dconf: RefCell<Option<Vec<String>>>,
        /// systemd's `Virtualization` and logind's `CanSuspend`, as busctl prints them
        virt: RefCell<&'static str>,
        can_suspend: RefCell<&'static str>,
    }

    impl Fake {
        fn new(values: &[(&str, &str)]) -> Self {
            Fake {
                values: RefCell::new(
                    values
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                ),
                calls: RefCell::new(vec![]),
                fail_write: RefCell::new(false),
                dconf: RefCell::new(None),
                virt: RefCell::new(""),
                can_suspend: RefCell::new("yes"),
            }
        }

        fn get(&self, k: &str) -> Option<String> {
            self.values.borrow().get(k).cloned()
        }

        fn run(&self, prog: &str, args: &[&str]) -> Result<String> {
            self.calls
                .borrow_mut()
                .push(format!("{prog} {}", args.join(" ")));
            let kconfig_key = |args: &[&str]| {
                let mut file = "";
                let mut groups = vec![];
                let mut key = "";
                let mut i = 0;
                while i < args.len() {
                    match args[i] {
                        "--file" => file = args[i + 1],
                        "--group" => groups.push(args[i + 1]),
                        "--key" => key = args[i + 1],
                        _ => {
                            i += 1;
                            continue;
                        }
                    }
                    i += 2;
                }
                format!("kconfig {file} {} {key}", groups.join("/"))
            };
            match prog {
                "gsettings" => {
                    let k = format!("gsettings {} {}", args[1], args[2]);
                    match args[0] {
                        "get" => self
                            .get(&k)
                            .map(|v| format!("{v}\n"))
                            .ok_or_else(|| Error::internal("No such schema")),
                        _ if *self.fail_write.borrow() => Err(Error::internal("write failed")),
                        "set" => {
                            if let Some(d) = self.dconf.borrow_mut().as_mut() {
                                if !d.contains(&k) {
                                    d.push(k.clone());
                                }
                            }
                            self.values.borrow_mut().insert(k, args[3].to_string());
                            Ok(String::new())
                        }
                        "reset" => {
                            if let Some(d) = self.dconf.borrow_mut().as_mut() {
                                d.retain(|x| *x != k);
                            }
                            self.values.borrow_mut().insert(k, "DEFAULT".into());
                            Ok(String::new())
                        }
                        _ => unreachable!(),
                    }
                }
                "kreadconfig6" => Ok(self.get(&kconfig_key(args)).unwrap_or_default() + "\n"),
                "kwriteconfig6" => {
                    if *self.fail_write.borrow() {
                        return Err(Error::internal("write failed"));
                    }
                    let k = kconfig_key(args);
                    let last = *args.last().unwrap();
                    if last == "--delete" {
                        self.values.borrow_mut().remove(&k);
                    } else {
                        self.values.borrow_mut().insert(k, last.to_string());
                    }
                    Ok(String::new())
                }
                "busctl" if args[0] == "get-property" && args[4] == "Virtualization" => {
                    Ok(format!("s \"{}\"\n", self.virt.borrow()))
                }
                "busctl" if args[0] == "call" && args[4] == "CanSuspend" => {
                    Ok(format!("s \"{}\"\n", self.can_suspend.borrow()))
                }
                "busctl" => Ok(String::new()),
                "dconf" => match self.dconf.borrow().as_ref() {
                    None => Err(Error::internal("dconf: not found")),
                    Some(d) => {
                        let (dir, key) = args[1].rsplit_once('/').unwrap();
                        let k = format!("gsettings {} {key}", dir[1..].replace('/', "."));
                        Ok(match d.contains(&k) {
                            true => format!("{}\n", self.get(&k).unwrap()),
                            false => String::new(),
                        })
                    }
                },
                _ => Err(Error::internal(format!("{prog}: not found"))),
            }
        }
    }

    fn tmp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pv-session-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(UNDO_FILE)
    }

    const G_LOCK: &str = "gsettings org.gnome.desktop.screensaver lock-enabled";
    const G_SLEEP: &str =
        "gsettings org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type";
    const K_AUTO: &str = "kconfig kscreenlockerrc Daemon Autolock";
    const K_RESUME: &str = "kconfig kscreenlockerrc Daemon LockOnResume";
    const K_SLEEP: &str = "kconfig powerdevilrc AC/SuspendAndShutdown AutoSuspendAction";

    fn state(cs: &[HealthCheck], id: &str) -> CheckState {
        cs.iter().find(|c| c.id == id).unwrap().state
    }

    #[test]
    fn gnome_undo_resets_a_key_the_user_never_set() {
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        // The user set the sleep action once; the lock is at its default
        *f.dconf.borrow_mut() = Some(vec![G_SLEEP.to_string()]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());
        assert!(fix(Desk::Gnome, SLEEP, &run, &path).unwrap());
        let kept = load(&path);
        assert_eq!(kept[LOCK][0].old, None);
        assert_eq!(kept[SLEEP][0].old.as_deref(), Some("'suspend'"));
        assert!(fix(Desk::Gnome, "session_lock_undo", &run, &path).unwrap());
        assert!(fix(Desk::Gnome, "session_sleep_undo", &run, &path).unwrap());
        let calls = f.calls.borrow();
        assert!(calls.contains(&format!("gsettings reset {}", &G_LOCK[10..])));
        assert!(calls.contains(&format!("gsettings set {} 'suspend'", &G_SLEEP[10..])));
        assert_eq!(
            f.dconf.borrow().as_ref().unwrap(),
            &vec![G_SLEEP.to_string()]
        );
    }

    #[test]
    fn gnome_fix_and_undo_put_the_old_values_back() {
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        let cs = checks_with(Desk::Gnome, &run, &path, Autologin::On);
        assert_eq!(state(&cs, LOCK), CheckState::Warn);
        assert_eq!(state(&cs, SLEEP), CheckState::Warn);
        let lock = cs.iter().find(|c| c.id == LOCK).unwrap();
        let fx = lock.fix.as_ref().unwrap();
        assert_eq!(
            fx.command.as_deref(),
            Some("gsettings set org.gnome.desktop.screensaver lock-enabled false")
        );
        assert!(fx.confirm.as_deref().unwrap().contains("anyone"));
        assert!(lock.undo.is_none());

        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());
        assert!(fix(Desk::Gnome, SLEEP, &run, &path).unwrap());
        assert_eq!(f.get(G_LOCK).as_deref(), Some("false"));
        assert_eq!(f.get(G_SLEEP).as_deref(), Some("'nothing'"));
        let cs = checks_with(Desk::Gnome, &run, &path, Autologin::On);
        for id in [LOCK, SLEEP] {
            let c = cs.iter().find(|c| c.id == id).unwrap();
            assert_eq!(c.state, CheckState::Ok, "{id}");
            assert!(c.fix.is_none() && c.undo.is_some(), "{id}");
        }
        // A second fix keeps the first old value, not the one it wrote
        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());

        assert!(fix(Desk::Gnome, "session_lock_undo", &run, &path).unwrap());
        assert_eq!(f.get(G_LOCK).as_deref(), Some("true"));
        assert_eq!(f.get(G_SLEEP).as_deref(), Some("'nothing'"));
        assert!(fix(Desk::Gnome, "session_sleep_undo", &run, &path).unwrap());
        assert_eq!(f.get(G_SLEEP).as_deref(), Some("'suspend'"));
        assert!(!path.exists(), "the undo file goes with its last value");
        let cs = checks_with(Desk::Gnome, &run, &path, Autologin::On);
        assert!(cs.iter().all(|c| c.undo.is_none()));
        // Nothing left to undo
        assert!(fix(Desk::Gnome, "session_lock_undo", &run, &path).is_err());
        // Not ours
        assert!(!fix(Desk::Gnome, "firewall", &run, &path).unwrap());
        assert!(!fix(Desk::Gnome, "firewall_undo", &run, &path).unwrap());
    }

    #[test]
    fn kde_fix_writes_both_lock_keys_and_undo_deletes_what_was_unset() {
        // Nothing in the files: KDE's own defaults (lock on, sleep counted as on)
        let f = Fake::new(&[]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        let cs = checks_with(Desk::Kde, &run, &path, Autologin::Off);
        assert_eq!(state(&cs, LOCK), CheckState::Warn);
        assert_eq!(state(&cs, SLEEP), CheckState::Warn);
        assert_eq!(state(&cs, AUTOLOGIN), CheckState::Warn);
        assert!(cs[0].fix.is_none(), "automatic login: guidance only");
        assert_eq!(
            cs.iter()
                .find(|c| c.id == LOCK)
                .unwrap()
                .fix
                .as_ref()
                .unwrap()
                .command
                .as_deref(),
            Some(
                "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Autolock false\n\
                 kwriteconfig6 --file kscreenlockerrc --group Daemon --key LockOnResume false"
            )
        );
        assert!(fix(Desk::Kde, LOCK, &run, &path).unwrap());
        assert!(fix(Desk::Kde, SLEEP, &run, &path).unwrap());
        assert_eq!(f.get(K_AUTO).as_deref(), Some("false"));
        assert_eq!(f.get(K_RESUME).as_deref(), Some("false"));
        assert_eq!(f.get(K_SLEEP).as_deref(), Some("0"));
        let calls = f.calls.borrow().join("\n");
        assert!(calls.contains(
            "busctl --user call org.kde.screensaver /ScreenSaver org.kde.screensaver configure"
        ));
        assert!(calls.contains("org.kde.Solid.PowerManagement refreshStatus"));
        let cs = checks_with(Desk::Kde, &run, &path, Autologin::On);
        assert!(cs.iter().all(|c| c.state == CheckState::Ok));

        assert!(fix(Desk::Kde, "session_lock_undo", &run, &path).unwrap());
        assert!(fix(Desk::Kde, "session_sleep_undo", &run, &path).unwrap());
        assert_eq!(f.get(K_AUTO), None);
        assert_eq!(f.get(K_RESUME), None);
        assert_eq!(f.get(K_SLEEP), None);
    }

    #[test]
    fn kde_sleep_unset_is_powerdevils_own_default() {
        let path = tmp();
        let sleep = |virt, can| {
            let f = Fake::new(&[]);
            *f.virt.borrow_mut() = virt;
            *f.can_suspend.borrow_mut() = can;
            let run = |p: &str, a: &[&str]| f.run(p, a);
            state(&checks_with(Desk::Kde, &run, &path, Autologin::On), SLEEP)
        };
        // A PC that can sleep sleeps; a VM or a PC that can't doesn't (NoAction)
        assert_eq!(sleep("", "yes"), CheckState::Warn);
        assert_eq!(sleep("kvm", "yes"), CheckState::Ok);
        assert_eq!(sleep("", "no"), CheckState::Ok);
        assert_eq!(sleep("", "na"), CheckState::Ok);
        // No answer: counted as able to sleep, so the fix is offered
        let f = Fake::new(&[]);
        let run = |p: &str, a: &[&str]| match p {
            "busctl" => Err(Error::internal("no bus")),
            _ => f.run(p, a),
        };
        assert_eq!(
            state(&checks_with(Desk::Kde, &run, &path, Autologin::On), SLEEP),
            CheckState::Warn
        );
        // A value in the file wins over the default
        let f = Fake::new(&[(K_SLEEP, "1")]);
        *f.virt.borrow_mut() = "kvm";
        let run = |p: &str, a: &[&str]| f.run(p, a);
        assert_eq!(
            state(&checks_with(Desk::Kde, &run, &path, Autologin::On), SLEEP),
            CheckState::Warn
        );
    }

    #[test]
    fn a_kept_values_file_that_cant_be_read_is_never_written_over() {
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        std::fs::write(&path, "{ not json").unwrap();
        for id in [LOCK, "session_lock_undo"] {
            let e = fix(Desk::Gnome, id, &run, &path).unwrap_err();
            assert!(e.message.contains("Move that file away"), "{}", e.message);
        }
        assert!(undo_all(&run, &path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        assert_eq!(f.get(G_LOCK).as_deref(), Some("true"), "nothing changed");
        // The window still shows the checks, with no Undo
        let cs = checks_with(Desk::Gnome, &run, &path, Autologin::On);
        assert_eq!(state(&cs, LOCK), CheckState::Warn);
        assert!(cs.iter().all(|c| c.undo.is_none()));
        assert!(kept(&path).is_empty());
    }

    #[test]
    fn undo_all_puts_back_every_kept_setting_of_either_desktop() {
        let path = tmp();
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        assert!(undo_all(&run, &path).unwrap().is_empty(), "nothing kept");
        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());
        assert!(fix(Desk::Gnome, SLEEP, &run, &path).unwrap());
        assert_eq!(
            kept(&path),
            [(LOCK, "Automatic lock"), (SLEEP, "Sleep when idle")]
        );
        let done = undo_all(&run, &path).unwrap();
        assert_eq!(done.len(), 2);
        assert!(done.iter().all(|(_, r)| r.is_ok()));
        assert_eq!(f.get(G_LOCK).as_deref(), Some("true"));
        assert_eq!(f.get(G_SLEEP).as_deref(), Some("'suspend'"));
        assert!(!path.exists());

        // KDE's keys, put back whatever desktop runs now
        let k = Fake::new(&[]);
        let run = |p: &str, a: &[&str]| k.run(p, a);
        assert!(fix(Desk::Kde, LOCK, &run, &path).unwrap());
        assert_eq!(k.get(K_AUTO).as_deref(), Some("false"));
        let done = undo_all(&run, &path).unwrap();
        assert_eq!(done.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [LOCK]);
        assert!(done[0].1.is_ok());
        assert_eq!(k.get(K_AUTO), None);
        assert_eq!(k.get(K_RESUME), None);
        assert!(!path.exists());

        // A setting that can't be written back stays kept, the others go back
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());
        *f.fail_write.borrow_mut() = true;
        let done = undo_all(&run, &path).unwrap();
        assert!(done[0].1.is_err());
        assert!(load(&path).contains_key(LOCK));
    }

    #[test]
    fn undo_leaves_a_value_the_user_changed_since() {
        let f = Fake::new(&[(K_AUTO, "true"), (K_RESUME, "false")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        assert!(fix(Desk::Kde, LOCK, &run, &path).unwrap());
        // Only the key that changed is kept
        let kept = load(&path);
        assert_eq!(kept[LOCK].len(), 1);
        assert_eq!(kept[LOCK][0].key, K_AUTO);
        assert_eq!(kept[LOCK][0].old.as_deref(), Some("true"));
        // The user picks a value of their own later
        f.values.borrow_mut().insert(K_AUTO.into(), "True".into());
        assert!(fix(Desk::Kde, "session_lock_undo", &run, &path).unwrap());
        assert_eq!(f.get(K_AUTO).as_deref(), Some("True"));
        assert!(!path.exists());
    }

    #[test]
    fn values_are_kept_before_a_write_fails() {
        let f = Fake::new(&[(G_LOCK, "true")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        *f.fail_write.borrow_mut() = true;
        assert!(fix(Desk::Gnome, LOCK, &run, &path).is_err());
        assert_eq!(load(&path)[LOCK][0].old.as_deref(), Some("true"));
    }

    #[test]
    fn already_off_changes_nothing() {
        let f = Fake::new(&[(G_LOCK, "false"), (G_SLEEP, "'nothing'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        assert!(fix(Desk::Gnome, LOCK, &run, &path).unwrap());
        assert!(!path.exists());
        assert!(!f
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("gsettings set")));
    }

    #[test]
    fn unreadable_setting_is_unknown() {
        let f = Fake::new(&[]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let cs = checks_with(Desk::Gnome, &run, &tmp(), Autologin::Unknown);
        assert!(cs
            .iter()
            .all(|c| c.state == CheckState::Unknown && c.fix.is_none()));
    }

    #[test]
    fn autologin_files() {
        let debian_off = "[daemon]\n# Enabling automatic login\n#  AutomaticLoginEnable = true\n#  AutomaticLogin = user1\n";
        let debian_on = "[daemon]\nAutomaticLoginEnable = true\nAutomaticLogin = pv\n";
        let g = |files: &[&str], user| {
            autologin_from(
                Desk::Gnome,
                &files.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                user,
            )
        };
        assert_eq!(g(&[debian_off], "pv"), Autologin::Off);
        assert_eq!(g(&[debian_on], "pv"), Autologin::On);
        assert_eq!(g(&[debian_on], "someone"), Autologin::Off);
        assert_eq!(g(&["[daemon]\nAutomaticLogin=pv\n"], "pv"), Autologin::Off);
        assert_eq!(
            g(
                &["[security]\nAutomaticLoginEnable=true\nAutomaticLogin=pv\n"],
                "pv"
            ),
            Autologin::Off
        );
        assert_eq!(g(&["[daemon]\n"], "pv"), Autologin::Off);
        // No file: GDM's default is off (Debian 13 gdm3 48.0 `gdm.schemas`)
        assert_eq!(g(&[], "pv"), Autologin::Off);
        let k = |files: &[&str], user| {
            autologin_from(
                Desk::Kde,
                &files.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                user,
            )
        };
        let on = "[Autologin]\nUser=pv\nSession=plasma\n";
        assert_eq!(k(&[on], "pv"), Autologin::On);
        // Fedora 45's first-run wizard logs in its own user, not this one
        assert_eq!(
            k(&["[Autologin]\nUser=plasma-setup\n", "[Autologin]\n"], "pv"),
            Autologin::Off
        );
        assert_eq!(
            k(&["[Autologin]\nUser=plasma-setup\n", on], "pv"),
            Autologin::On
        );
        assert_eq!(k(&[on, "[Autologin]\nUser=\n"], "pv"), Autologin::Off);
        assert_eq!(k(&["[General]\nUser=pv\n"], "pv"), Autologin::Off);
        // A stock Debian 13 SDDM (0.21.0+git20250502.4fe234b-2) has no file at all: off
        assert_eq!(k(&[], "pv"), Autologin::Off);
        // Fedora 45's stock /etc/sddm.conf (sddm 0.21.0-16) and /etc/plasmalogin.conf
        // (plasma-login-manager 6.8.3-1): `User=` commented out, off
        let stock = "[Autologin]\n# Whether sddm should automatically log back into sessions when they exit\n#Relogin=false\n# Name of session file for autologin session\n#Session=\n# Username for autologin session\n#User=\n\n[General]\n";
        assert_eq!(k(&[stock], "pv"), Autologin::Off);
        assert_eq!(k(&[stock, on], "pv"), Autologin::On);
        // ... and Health says Off with how to turn it on, not "can't read"
        let c = autologin_check(Desk::Kde, k(&[], "pv"));
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.contains("System Settings › Login Screen"),
            "{}",
            c.detail
        );
    }

    /// No file at all is Off only for the login managers whose default is known to sign no
    /// one in; with another one (or no link saying which) it is Unknown, as is its Health.
    #[test]
    fn no_login_file_is_off_only_for_known_login_managers() {
        let on = vec!["[Autologin]\nUser=pv\n".to_string()];
        let off = vec!["[daemon]\n".to_string()];
        for (desk, m) in [
            (Desk::Gnome, "gdm.service"),
            (Desk::Gnome, "gdm3.service"),
            (Desk::Kde, "sddm.service"),
            (Desk::Kde, "plasmalogin.service"),
        ] {
            assert_eq!(
                autologin_on(desk, Some(m), &[], "pv"),
                Autologin::Off,
                "{m}"
            );
        }
        for desk in [Desk::Gnome, Desk::Kde] {
            for m in [
                Some("lightdm.service"),
                Some("greetd.service"),
                Some("ly.service"),
                None,
            ] {
                assert_eq!(
                    autologin_on(desk, m, &[], "pv"),
                    Autologin::Unknown,
                    "{desk:?} {m:?}"
                );
                let c = autologin_check(desk, autologin_on(desk, m, &[], "pv"));
                assert_eq!(c.state, CheckState::Unknown);
            }
        }
        // GDM's login manager on KDE's desktop: SDDM's defaults don't apply
        assert_eq!(
            autologin_on(Desk::Kde, Some("gdm.service"), &[], "pv"),
            Autologin::Unknown
        );
        // Files that were read still decide, as before
        assert_eq!(
            autologin_on(Desk::Kde, Some("sddm.service"), &on, "pv"),
            Autologin::On
        );
        assert_eq!(
            autologin_on(Desk::Gnome, Some("gdm3.service"), &off, "pv"),
            Autologin::Off
        );
    }

    /// LightDM's file says On only where LightDM is the login manager (or no link says which
    /// one is): a leftover one on a GDM or SDDM PC doesn't (CLEANUP review L4).
    #[test]
    fn a_leftover_lightdm_file_counts_only_under_lightdm() {
        assert!(lightdm_counts(Some("lightdm.service")));
        assert!(lightdm_counts(None));
        for m in [
            "gdm.service",
            "gdm3.service",
            "sddm.service",
            "plasmalogin.service",
        ] {
            assert!(!lightdm_counts(Some(m)), "{m}");
        }
    }

    /// Health on GNOME and KDE gives each piece of login, lock and sleep advice once: these
    /// three checks are the only ones (the Host's earlier "Unattended streaming" check gave
    /// the same advice again and is gone), one check per setting.
    #[test]
    fn each_setting_is_advised_once() {
        for desk in [Desk::Gnome, Desk::Kde] {
            // A stock install: nothing set, so every check warns
            let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
            let run = |p: &str, a: &[&str]| f.run(p, a);
            let cs = checks_with(desk, &run, &tmp(), Autologin::Off);
            let ids: Vec<&str> = cs.iter().map(|c| c.id.as_str()).collect();
            assert_eq!(ids, [AUTOLOGIN, LOCK, SLEEP], "{desk:?}");
            let mut titles: Vec<&str> = cs.iter().map(|c| c.title.as_str()).collect();
            titles.dedup();
            assert_eq!(titles.len(), 3, "{desk:?}");
            assert!(cs.iter().all(|c| c.state == CheckState::Warn), "{desk:?}");
            for (topic, id) in [("log in", AUTOLOGIN), ("locks", LOCK), ("sleeps", SLEEP)] {
                let with: Vec<&str> = cs
                    .iter()
                    .filter(|c| c.detail.contains(topic))
                    .map(|c| c.id.as_str())
                    .collect();
                assert_eq!(with, [id], "{desk:?}: {topic}");
            }
        }
    }

    /// What Health's read-only reading knows and these checks don't read: it only clears a
    /// warning (or makes an Off login unknown), never adds one.
    #[test]
    fn known_settings_only_clear_warnings() {
        let f = Fake::new(&[(G_LOCK, "true"), (G_SLEEP, "'suspend'")]);
        let run = |p: &str, a: &[&str]| f.run(p, a);
        let path = tmp();
        let known = |lightdm, unreadable, lock_off, sleep_off| Known {
            lightdm_autologin: lightdm,
            logins_unreadable: unreadable,
            lock_off,
            sleep_off,
        };
        let cs = checks_known(
            Desk::Gnome,
            &run,
            &path,
            Autologin::Off,
            known(false, false, false, false),
        );
        assert_eq!(cs, checks_with(Desk::Gnome, &run, &path, Autologin::Off));
        // GNOME's lockdown key, a 'blank' or 0 timeout, a VM: Ok, no fix offered
        f.calls.borrow_mut().clear();
        let cs = checks_known(
            Desk::Gnome,
            &run,
            &path,
            Autologin::Off,
            known(false, false, true, true),
        );
        for id in [LOCK, SLEEP] {
            let c = cs.iter().find(|c| c.id == id).unwrap();
            assert_eq!(c.state, CheckState::Ok, "{id}");
            assert!(c.fix.is_none(), "{id}");
        }
        assert!(f.calls.borrow().is_empty(), "{:?}", f.calls.borrow());
        assert_eq!(state(&cs, AUTOLOGIN), CheckState::Warn);
        // LightDM signs in: On whatever the other files say
        for a in [Autologin::Off, Autologin::Unknown, Autologin::On] {
            let cs = checks_known(Desk::Kde, &run, &path, a, known(true, true, false, false));
            assert_eq!(state(&cs, AUTOLOGIN), CheckState::Ok, "{a:?}");
        }
        // A file that can't be read: Off isn't sure, On stays On
        let unreadable = known(false, true, false, false);
        let cs = checks_known(Desk::Kde, &run, &path, Autologin::Off, unreadable);
        assert_eq!(state(&cs, AUTOLOGIN), CheckState::Unknown);
        let cs = checks_known(Desk::Kde, &run, &path, Autologin::On, unreadable);
        assert_eq!(state(&cs, AUTOLOGIN), CheckState::Ok);
        // Lock and sleep on KDE are still read
        assert_eq!(state(&cs, LOCK), CheckState::Warn);
        assert_eq!(state(&cs, SLEEP), CheckState::Warn);
    }
}
