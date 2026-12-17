//! `pyrovision stay-awake`: keep a GNOME or KDE session from dimming, locking and suspending
//! while a stream runs (the GNOME and KDE support plan of 2026-11-29, §4.3, task P1.6). The engine's session hook
//! (`pyrovision-stream start`) starts it as the user unit `pyrovision-stay-awake`, bound to the
//! engine's unit, and `stop` stops it. A D-Bus inhibit ends when its caller's bus connection
//! closes, so this process holds the connection until SIGTERM, SIGINT or SIGHUP.
//!
//! What it takes:
//! - GNOME: `org.gnome.SessionManager.Inhibit` with idle (8) and suspend (4). gnome-session
//!   reads only its own inhibitor store, not logind's (`gsm-manager.c:521-536`).
//! - KDE: PowerDevil's `PolicyAgent.AddInhibition` with InterruptSession (1) and
//!   ChangeScreenSettings (4): no suspend, no dim or screen off, and kscreenlocker does not lock
//!   on idle (powerdevil 6.8.3 `powerdevilpolicyagent.h:83-86`).
//! - Both: `org.freedesktop.ScreenSaver.Inhibit` as a second line for idle.
//! - No logind sleep inhibitor: outside a session that asks for an admin password.
//!
//! It also wakes the screen at start: KDE `kscreen-doctor --dpms on`; GNOME Mutter's
//! `DisplayConfig.PowerSaveMode = 0` (monitors on). Never `org.gnome.ScreenSaver.SetActive(false)`:
//! gnome-shell does not check its caller, and on a locked screen it ends the shield.

use super::common::{have, run};
use super::desktop::{self, Desktop};
use zbus::blocking::Connection;
use zbus::zvariant::Value;

const APP: &str = "Pyrovision";
const REASON: &str = "Streaming to a TV";
/// gnome-session's inhibitor flags (`gsm-inhibitor-flag.h`): suspend and idle.
const GSM_SUSPEND_IDLE: u32 = 4 | 8;
/// PowerDevil's RequiredPolicy: InterruptSession | ChangeScreenSettings.
const KDE_POLICIES: u32 = 1 | 4;
/// Session-bus names that tell the desktop when the environment does not.
pub const GNOME_NAME: &str = "org.gnome.SessionManager";
pub const KDE_NAME: &str = "org.kde.Solid.PowerManagement";

/// The desktop to hold for: `--desktop gnome|kde` first, then this environment
/// ([`desktop::detect`]), then who owns a desktop's well-known bus name (`owned`). None: not
/// GNOME or KDE.
pub fn choose(
    arg: Option<&str>,
    var: impl Fn(&str) -> Option<String>,
    owned: impl Fn(&str) -> bool,
) -> Option<Desktop> {
    match arg {
        Some("gnome") => return Some(Desktop::Gnome),
        Some("kde") => return Some(Desktop::Kde),
        _ => {}
    }
    match desktop::detect(var) {
        d @ (Desktop::Gnome | Desktop::Kde) => return Some(d),
        Desktop::Other | Desktop::X11 => {}
        // A desktop this holder is not for
        _ => return None,
    }
    if owned(GNOME_NAME) {
        Some(Desktop::Gnome)
    } else if owned(KDE_NAME) {
        Some(Desktop::Kde)
    } else {
        None
    }
}

/// `--desktop gnome|kde` or nothing; anything else is a usage error.
fn parse_args(args: &[String]) -> Result<Option<&str>, ()> {
    match args {
        [] => Ok(None),
        [flag, d] if flag == "--desktop" && (d == "gnome" || d == "kde") => Ok(Some(d)),
        _ => Err(()),
    }
}

/// Whether `name` has an owner on this user's session bus (`false` without a bus).
pub fn name_owned(name: &str) -> bool {
    Connection::session().is_ok_and(|c| name_has_owner(&c, name))
}

fn name_has_owner(conn: &Connection, name: &str) -> bool {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(name,),
    )
    .and_then(|m| m.body().deserialize::<bool>())
    .unwrap_or(false)
}

/// One inhibit call that returns a cookie.
fn inhibit<B>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<u32>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    conn.call_method(Some(dest), path, Some(iface), method, body)?
        .body()
        .deserialize::<u32>()
}

/// The cookies of the inhibits taken, for the release at the end.
pub(super) struct Held {
    session_manager: Option<u32>,
    policy_agent: Option<u32>,
    screensaver: Option<u32>,
}

impl Held {
    /// Nothing could be taken.
    pub(super) fn is_empty(&self) -> bool {
        self.session_manager.is_none() && self.policy_agent.is_none() && self.screensaver.is_none()
    }
}

/// Take the desktop's inhibits on `conn`. They last until [`release`] or until the
/// connection closes. The Host's KDE power adapter takes them too, for its own stream hold.
pub(super) fn take(conn: &Connection, d: Desktop) -> Held {
    let log = |what: &str, r: &zbus::Result<u32>| match r {
        Ok(_) => eprintln!("pyrovision stay-awake: {what}: held"),
        Err(e) => eprintln!("pyrovision stay-awake: {what}: {e}"),
    };
    let mut held = Held {
        session_manager: None,
        policy_agent: None,
        screensaver: None,
    };
    if d == Desktop::Gnome {
        let r = inhibit(
            conn,
            GNOME_NAME,
            "/org/gnome/SessionManager",
            GNOME_NAME,
            "Inhibit",
            &(APP, 0u32, REASON, GSM_SUSPEND_IDLE),
        );
        log("GNOME session idle and suspend inhibit", &r);
        held.session_manager = r.ok();
    }
    if d == Desktop::Kde {
        let r = inhibit(
            conn,
            "org.kde.Solid.PowerManagement.PolicyAgent",
            "/org/kde/Solid/PowerManagement/PolicyAgent",
            "org.kde.Solid.PowerManagement.PolicyAgent",
            "AddInhibition",
            &(KDE_POLICIES, APP, REASON),
        );
        log("KDE PowerDevil suspend and screen inhibit", &r);
        held.policy_agent = r.ok();
    }
    let r = inhibit(
        conn,
        "org.freedesktop.ScreenSaver",
        "/org/freedesktop/ScreenSaver",
        "org.freedesktop.ScreenSaver",
        "Inhibit",
        &(APP, REASON),
    );
    log("screen saver inhibit", &r);
    held.screensaver = r.ok();
    held
}

pub(super) fn release(conn: &Connection, held: &Held) {
    // The bus drops them anyway when this process exits; released here so the desktop's own
    // list is right at once
    if let Some(c) = held.session_manager {
        let _ = conn.call_method(
            Some(GNOME_NAME),
            "/org/gnome/SessionManager",
            Some(GNOME_NAME),
            "Uninhibit",
            &(c,),
        );
    }
    if let Some(c) = held.policy_agent {
        let _ = conn.call_method(
            Some("org.kde.Solid.PowerManagement.PolicyAgent"),
            "/org/kde/Solid/PowerManagement/PolicyAgent",
            Some("org.kde.Solid.PowerManagement.PolicyAgent"),
            "ReleaseInhibition",
            &(c,),
        );
    }
    if let Some(c) = held.screensaver {
        let _ = conn.call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "UnInhibit",
            &(c,),
        );
    }
}

fn wake(conn: &Connection, d: Desktop) {
    match d {
        Desktop::Kde => {
            if !have("kscreen-doctor") {
                eprintln!("pyrovision stay-awake: no kscreen-doctor, the screen is not woken");
            } else if let Err(e) = kde_screens_on() {
                eprintln!("pyrovision stay-awake: screen wake: {e}");
            }
        }
        Desktop::Gnome => {
            let r = conn.call_method(
                Some("org.gnome.Mutter.DisplayConfig"),
                "/org/gnome/Mutter/DisplayConfig",
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(
                    "org.gnome.Mutter.DisplayConfig",
                    "PowerSaveMode",
                    Value::from(0i32),
                ),
            );
            if let Err(e) = r {
                eprintln!("pyrovision stay-awake: screen wake: {e}");
            }
        }
        _ => {}
    }
}

/// KDE: turn the screens on (`kscreen-doctor --dpms on`, at most 5 s).
pub(super) fn kde_screens_on() -> crate::error::Result<()> {
    run("timeout", &["5", "kscreen-doctor", "--dpms", "on"]).map(|_| ())
}

/// Block the stop signals in this thread before any other thread starts (zbus starts one), so
/// every thread inherits the mask and [`wait_for_stop`] gets them.
fn block_stop_signals() -> libc::sigset_t {
    // SAFETY: a zeroed sigset_t is filled by sigemptyset before use; the calls only touch it
    // and this thread's signal mask
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

fn wait_for_stop(set: &libc::sigset_t) -> i32 {
    let mut sig = 0;
    // SAFETY: `set` was filled by block_stop_signals; sigwait writes one int
    unsafe { libc::sigwait(set, &mut sig) };
    sig
}

/// `pyrovision stay-awake [--desktop gnome|kde]`: hold until stopped. Exit 0 after a stop
/// signal, 1 when nothing could be held, 2 on a usage error.
pub fn cli(args: &[String]) -> i32 {
    let Ok(arg) = parse_args(args) else {
        eprintln!("usage: pyrovision stay-awake [--desktop gnome|kde] (the engine's session hook starts it)");
        return 2;
    };
    let signals = block_stop_signals();
    let conn = match Connection::session() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pyrovision stay-awake: no session bus: {e}");
            return 1;
        }
    };
    let Some(d) = choose(arg, |k| std::env::var(k).ok(), |n| name_has_owner(&conn, n)) else {
        eprintln!("pyrovision stay-awake: not a GNOME or KDE session, nothing to hold");
        return 1;
    };
    let held = take(&conn, d);
    if held.is_empty() {
        eprintln!("pyrovision stay-awake: no inhibit could be taken");
        return 1;
    }
    wake(&conn, d);
    let sig = wait_for_stop(&signals);
    release(&conn, &held);
    eprintln!("pyrovision stay-awake: stopped (signal {sig}), inhibits released");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn argument_wins() {
        let e = env(&[("XDG_CURRENT_DESKTOP", "GNOME")]);
        assert_eq!(choose(Some("kde"), &e, |_| false), Some(Desktop::Kde));
        assert_eq!(
            choose(Some("gnome"), env(&[]), |_| false),
            Some(Desktop::Gnome)
        );
    }

    #[test]
    fn environment_next() {
        let none = |_: &str| panic!("the bus is not asked when the environment says");
        assert_eq!(
            choose(None, env(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")]), none),
            Some(Desktop::Gnome)
        );
        assert_eq!(
            choose(None, env(&[("XDG_CURRENT_DESKTOP", "KDE")]), none),
            Some(Desktop::Kde)
        );
    }

    #[test]
    fn bus_names_when_the_environment_is_silent() {
        assert_eq!(
            choose(None, env(&[]), |n| n == GNOME_NAME),
            Some(Desktop::Gnome)
        );
        assert_eq!(
            choose(None, env(&[]), |n| n == KDE_NAME),
            Some(Desktop::Kde)
        );
        assert_eq!(choose(None, env(&[]), |_| false), None);
        // An X11 session (no XDG_CURRENT_DESKTOP) of either desktop
        let x11 = env(&[("XDG_SESSION_TYPE", "x11")]);
        assert_eq!(choose(None, &x11, |n| n == KDE_NAME), Some(Desktop::Kde));
    }

    #[test]
    fn other_desktops_are_left_alone() {
        let owned = |_: &str| true;
        assert_eq!(
            choose(None, env(&[("HYPRLAND_INSTANCE_SIGNATURE", "x")]), owned),
            None
        );
        assert_eq!(
            choose(None, env(&[("XDG_CURRENT_DESKTOP", "Hyprland")]), owned),
            None
        );
        assert_eq!(choose(None, env(&[("SWAYSOCK", "/run/s")]), owned), None);
    }

    #[test]
    fn arguments() {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_args(&s(&[])), Ok(None));
        assert_eq!(parse_args(&s(&["--desktop", "kde"])), Ok(Some("kde")));
        assert_eq!(parse_args(&s(&["--desktop", "gnome"])), Ok(Some("gnome")));
        assert!(parse_args(&s(&["--desktop", "hyprland"])).is_err());
        assert!(parse_args(&s(&["--desktop"])).is_err());
        assert!(parse_args(&s(&["start"])).is_err());
    }
}
