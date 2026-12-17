//! The session settings a PC needs to stream with nobody at it, read without changing
//! anything (GNOME/KDE plan §4.4): automatic login, the automatic lock, and sleep when idle
//! on AC power. GNOME and KDE only. Health shows them through [`super::session_ready`]'s
//! checks, which take from here what they don't read themselves (its `Known`).

use crate::health::{LinuxDesktop, SessionSettings};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A bounded `gsettings`/`systemd-detect-virt`: a wedged one must not hang Health.
const COMMAND_LIMIT: Duration = Duration::from_secs(2);

/// The login screens' files that can turn on automatic login, in the order each reads them
/// (later wins). GDM: Debian's `daemon.conf`, Fedora's (and Ubuntu's) `custom.conf`. SDDM and
/// Fedora's Plasma Login Manager, each on its own: its `.conf.d` folders, then its main file
/// (ASSUMED order; sddm `src/common/ConfigReader.cpp`). LightDM: its main file.
const GDM_FILES: [&str; 3] = [
    "/etc/gdm3/daemon.conf",
    "/etc/gdm3/custom.conf",
    "/etc/gdm/custom.conf",
];
const SDDM_FAMILIES: [([&str; 2], &str); 2] = [
    (
        ["/usr/lib/sddm/sddm.conf.d", "/etc/sddm.conf.d"],
        "/etc/sddm.conf",
    ),
    (
        [
            "/usr/lib/plasmalogin/plasmalogin.conf.d",
            "/etc/plasmalogin.conf.d",
        ],
        "/etc/plasmalogin.conf",
    ),
];
const LIGHTDM_FILE: &str = "/etc/lightdm/lightdm.conf";

/// This desktop's settings for the user running the Host (`None` off GNOME and KDE).
pub fn read(desktop: LinuxDesktop) -> Option<SessionSettings> {
    let gnome = match desktop {
        LinuxDesktop::Gnome => true,
        LinuxDesktop::Kde => false,
        _ => return None,
    };
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .filter(|u| !u.is_empty());
    let autologin = user.as_deref().and_then(autologin_for);
    // GNOME's and KDE's power daemons never sleep a virtual machine when idle
    // (gnome-settings-daemon gsd-power-manager.c, PowerDevil powerdevilsettingsdefaults.cpp)
    let vm = crate::diagnostics::output_within("systemd-detect-virt", &[], COMMAND_LIMIT)
        .is_some_and(|o| !o.trim().is_empty() && o.trim() != "none");
    if gnome {
        let get = |schema: &str, key: &str| {
            crate::diagnostics::output_within("gsettings", &["get", schema, key], COMMAND_LIMIT)
        };
        let lock = get("org.gnome.desktop.screensaver", "lock-enabled");
        let lockdown = get("org.gnome.desktop.lockdown", "disable-lock-screen");
        let sleep = get(
            "org.gnome.settings-daemon.plugins.power",
            "sleep-inactive-ac-type",
        );
        let sleep_after = get(
            "org.gnome.settings-daemon.plugins.power",
            "sleep-inactive-ac-timeout",
        );
        Some(SessionSettings {
            autologin,
            auto_lock: gnome_auto_lock(lock.as_deref(), lockdown.as_deref()),
            suspend_on_ac: if vm {
                Some(false)
            } else {
                gnome_suspend(sleep.as_deref(), sleep_after.as_deref())
            },
        })
    } else {
        let user_dir = crate::store::config_home();
        let read_kde = |name: &str| {
            (
                std::fs::read_to_string(user_dir.join(name)).ok(),
                std::fs::read_to_string(Path::new("/etc/xdg").join(name)).ok(),
            )
        };
        let (lock_user, lock_system) = read_kde("kscreenlockerrc");
        let (power_user, power_system) = read_kde("powerdevilrc");
        Some(SessionSettings {
            autologin,
            auto_lock: Some(kde_auto_lock(lock_user.as_deref(), lock_system.as_deref())),
            suspend_on_ac: Some(kde_suspend_on_ac(
                power_user.as_deref(),
                power_system.as_deref(),
                vm,
            )),
        })
    }
}

/// Whether LightDM signs `user` in by itself (`[Seat:*]` `autologin-user`).
pub fn lightdm_autologin(user: &str) -> bool {
    std::fs::read_to_string(LIGHTDM_FILE)
        .ok()
        .and_then(|t| ini_value(&t, "[Seat:*]", "autologin-user"))
        .is_some_and(|u| u == user)
}

/// Whether a login screen signs `user` in by itself. `false` when no file turns it on
/// (stock GDM, SDDM and Plasma Login Manager installs have it off); `None` when a file
/// or `.conf.d` folder that exists can't be read (GDM's may be root-only, ASSUMED).
pub fn autologin_for(user: &str) -> Option<bool> {
    let mut unreadable = false;
    let mut read = |p: &Path| match std::fs::read_to_string(p) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            unreadable = true;
            None
        }
    };
    let gdm = GDM_FILES
        .iter()
        .filter_map(|f| read(Path::new(f)))
        .any(|t| gdm_autologin(&t, user));
    // SDDM's and Plasma Login Manager's, each on its own (a leftover file of the other must
    // not decide): in each, the last `User=` wins; either signing in is enough
    let mut sddm = false;
    let mut dir_unreadable = false;
    for (dirs, main) in SDDM_FAMILIES {
        let mut files: Vec<PathBuf> = vec![];
        for dir in dirs {
            files.extend(conf_files(Path::new(dir), &mut dir_unreadable));
        }
        files.push(PathBuf::from(main));
        let texts: Vec<String> = files.iter().filter_map(|p| read(p)).collect();
        sddm |= sddm_autologin(texts.iter().map(String::as_str), user);
    }
    let lightdm = read(Path::new(LIGHTDM_FILE))
        .and_then(|t| ini_value(&t, "[Seat:*]", "autologin-user"))
        .is_some_and(|u| u == user);
    if gdm || sddm || lightdm {
        Some(true)
    } else if unreadable || dir_unreadable {
        None
    } else {
        Some(false)
    }
}

/// The `*.conf` files of a `.conf.d` folder, by name. A folder that is there but can't be
/// listed sets `unreadable`: one of its files may sign the user in.
fn conf_files(dir: &Path, unreadable: &mut bool) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return vec![],
        Err(_) => {
            *unreadable = true;
            return vec![];
        }
    };
    let mut v: Vec<PathBuf> = vec![];
    for e in entries {
        match e {
            Ok(e) => v.push(e.path()),
            Err(_) => *unreadable = true,
        }
    }
    v.retain(|p| p.extension().is_some_and(|x| x == "conf"));
    v.sort();
    v
}

/// The last `key=value` of `section` (a header line as written, such as `[daemon]` or
/// KConfig's `[AC][SuspendAndShutdown]`), trimmed. Comments (`#`, `;`) are skipped.
fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with(';') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            current = line;
            continue;
        }
        if !current.eq_ignore_ascii_case(section) {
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

fn is_true(v: &str) -> bool {
    matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

/// GDM's `[daemon]` `AutomaticLoginEnable` and `AutomaticLogin` (gdm `common/gdm-settings-keys.h`).
fn gdm_autologin(text: &str, user: &str) -> bool {
    ini_value(text, "[daemon]", "AutomaticLoginEnable").is_some_and(|v| is_true(&v))
        && ini_value(text, "[daemon]", "AutomaticLogin").is_some_and(|u| u == user)
}

/// SDDM's (and Plasma Login Manager's) `[Autologin]` `User`, the last file that sets it wins.
fn sddm_autologin<'a>(texts: impl Iterator<Item = &'a str>, user: &str) -> bool {
    texts
        .filter_map(|t| ini_value(t, "[Autologin]", "User"))
        .last()
        .is_some_and(|u| u == user)
}

/// GNOME locks by itself unless `lock-enabled` is false or the lock screen is disabled
/// (`gsettings get` replies: `true`, `false`).
fn gnome_auto_lock(lock_enabled: Option<&str>, lock_disabled: Option<&str>) -> Option<bool> {
    if lock_disabled.is_some_and(|v| v.trim() == "true") {
        return Some(false);
    }
    match lock_enabled.map(str::trim) {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}

/// GNOME sleeps when idle on AC power unless the action is `'nothing'` or `'blank'`, or the
/// timeout is 0 (`gsettings get` replies: `'suspend'`, `uint32 900` or `900`).
fn gnome_suspend(action: Option<&str>, timeout: Option<&str>) -> Option<bool> {
    let action = action?.trim().trim_matches('\'');
    if action == "nothing" || action == "blank" {
        return Some(false);
    }
    let never = timeout
        .and_then(|t| t.split_whitespace().last())
        .is_some_and(|t| t == "0");
    Some(!never)
}

/// KDE's screen locker locks by itself when idle (`Autolock`) or at resume (`LockOnResume`),
/// both on unless set false (kscreenlocker `settings/kscreenlockersettings.kcfg`). The
/// user's `kscreenlockerrc` before `/etc/xdg`'s.
fn kde_auto_lock(user: Option<&str>, system: Option<&str>) -> bool {
    let value = |key: &str| {
        user.and_then(|t| ini_value(t, "[Daemon]", key))
            .or_else(|| system.and_then(|t| ini_value(t, "[Daemon]", key)))
            .is_none_or(|v| is_true(&v))
    };
    value("Autolock") || value("LockOnResume")
}

/// PowerDevil sleeps when idle on AC power unless `[AC][SuspendAndShutdown]`
/// `AutoSuspendAction` is 0 (no action). Unset, it sleeps on a PC that can, and not on a
/// virtual machine (`vm`): there the VM rule is only the default, a value the user set still
/// counts (powerdevil `daemon/powerdevilsettingsdefaults.cpp`, ASSUMED).
fn kde_suspend_on_ac(user: Option<&str>, system: Option<&str>, vm: bool) -> bool {
    const GROUP: &str = "[AC][SuspendAndShutdown]";
    match user
        .and_then(|t| ini_value(t, GROUP, "AutoSuspendAction"))
        .or_else(|| system.and_then(|t| ini_value(t, GROUP, "AutoSuspendAction")))
    {
        Some(v) => v.trim() != "0",
        None => !vm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdm_files() {
        // Debian 13 as installed: the lines are comments
        let debian = "[daemon]\n# Enabling automatic login\n#  AutomaticLoginEnable = true\n\
                      #  AutomaticLogin = user1\n\n[security]\n";
        assert!(!gdm_autologin(debian, "pv"));
        let on = "[daemon]\nAutomaticLoginEnable = true\nAutomaticLogin = pv\n";
        assert!(gdm_autologin(on, "pv"));
        assert!(!gdm_autologin(on, "someone"));
        let off = "[daemon]\nAutomaticLoginEnable=False\nAutomaticLogin=pv\n";
        assert!(!gdm_autologin(off, "pv"));
        // Another section's keys don't count
        assert!(!gdm_autologin(
            "[security]\nAutomaticLoginEnable=true\nAutomaticLogin=pv\n",
            "pv"
        ));
    }

    #[test]
    fn sddm_files() {
        // Fedora KDE: Plasma Setup's own user, then none set
        let setup = "[Autologin]\nUser=plasma-setup\nSession=plasma\n";
        assert!(!sddm_autologin([setup].into_iter(), "pv"));
        let pv = "[Autologin]\nUser=pv\nSession=plasma\n";
        assert!(sddm_autologin([setup, pv].into_iter(), "pv"));
        // The last file that sets it wins
        assert!(!sddm_autologin([pv, setup].into_iter(), "pv"));
        assert!(!sddm_autologin(["[Autologin]\n"].into_iter(), "pv"));
        assert!(!sddm_autologin([].into_iter(), "pv"));
    }

    /// A `.conf.d` folder that is there but can't be listed makes automatic login unknown,
    /// not off (FIX-HOST review low 3); a missing one is no file.
    #[test]
    fn a_conf_folder_that_cant_be_listed_is_unreadable() {
        let dir = std::env::temp_dir().join(format!("pv-confd-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.conf"), "").unwrap();
        std::fs::write(dir.join("a.conf"), "").unwrap();
        std::fs::write(dir.join("c.txt"), "").unwrap();
        let mut unreadable = false;
        let files = conf_files(&dir, &mut unreadable);
        assert_eq!(files, vec![dir.join("a.conf"), dir.join("b.conf")]);
        assert!(!unreadable);
        assert!(conf_files(&dir.join("missing"), &mut unreadable).is_empty());
        assert!(!unreadable);
        // A file where the folder should be: read_dir fails as it does without permission
        // (a permission test would pass as root)
        assert!(conf_files(&dir.join("a.conf"), &mut unreadable).is_empty());
        assert!(unreadable);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gnome_values() {
        assert_eq!(gnome_auto_lock(Some("true\n"), Some("false\n")), Some(true));
        assert_eq!(
            gnome_auto_lock(Some("false\n"), Some("false\n")),
            Some(false)
        );
        assert_eq!(gnome_auto_lock(Some("true"), Some("true")), Some(false));
        assert_eq!(gnome_auto_lock(None, None), None);
        assert_eq!(
            gnome_suspend(Some("'suspend'\n"), Some("uint32 900\n")),
            Some(true)
        );
        assert_eq!(gnome_suspend(Some("'nothing'\n"), Some("900")), Some(false));
        assert_eq!(gnome_suspend(Some("'blank'"), None), Some(false));
        assert_eq!(gnome_suspend(Some("'suspend'"), Some("0")), Some(false));
        assert_eq!(gnome_suspend(None, Some("900")), None);
    }

    #[test]
    fn kde_values() {
        // No file: the compiled-in defaults lock and sleep
        assert!(kde_auto_lock(None, None));
        assert!(kde_suspend_on_ac(None, None, false));
        // A VM's default is no sleep, but a value the user set still counts
        assert!(!kde_suspend_on_ac(None, None, true));
        let sleeps = "[AC][SuspendAndShutdown]\nAutoSuspendAction=1\n";
        assert!(kde_suspend_on_ac(Some(sleeps), None, true));
        assert!(kde_suspend_on_ac(None, Some(sleeps), true));
        let no_lock = "[Daemon]\nAutolock=false\nLockOnResume=false\n";
        assert!(!kde_auto_lock(Some(no_lock), None));
        // Still locks at resume
        assert!(kde_auto_lock(Some("[Daemon]\nAutolock=false\n"), None));
        // The user's file before the system's
        assert!(kde_auto_lock(
            Some("[Daemon]\nAutolock=true\n"),
            Some(no_lock)
        ));
        assert!(!kde_auto_lock(None, Some(no_lock)));
        let no_sleep = "[AC][SuspendAndShutdown]\nAutoSuspendAction=0\n\n\
                        [Battery][SuspendAndShutdown]\nAutoSuspendAction=1\n";
        assert!(!kde_suspend_on_ac(Some(no_sleep), None, false));
        assert!(!kde_suspend_on_ac(Some(no_sleep), None, true));
        assert!(kde_suspend_on_ac(
            Some("[Battery][SuspendAndShutdown]\nAutoSuspendAction=0\n"),
            None,
            false
        ));
        assert!(kde_suspend_on_ac(
            Some("[AC][SuspendAndShutdown]\nAutoSuspendAction=1\n"),
            None,
            false
        ));
    }
}
