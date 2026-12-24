//! `pyrovision --admin <verb> …`: the few things that need administrator rights on Windows,
//! done by this same program relaunched elevated, so the UAC prompt names Pyrovision (the
//! program's own name and icon) instead of PowerShell (consolidation plan §5).
//!
//! The elevated copy trusts nothing it is given. Its arguments come from a process anyone
//! signed in could have started, so they are a short list of fixed verbs with numbers, checked here before anything runs ([`parse`]): an unknown verb, a missing or extra
//! argument or a port out of range refuses the whole command,
//! and nothing is done. No script or command line is ever passed through: what each verb runs
//! is built in the elevated copy from its own code (`windows.rs`). Only the installed program
//! (the Apps entry's folder, or the installer's own run as SYSTEM) runs a verb; it uses Windows'
//! programs by full path and a PowerShell that loads modules only from Windows' own folder.
//!
//! The update verbs take no path, URL, hash or file name (release plan R2.58): only the
//! versionCode the user saw, a number. `update-install` sweeps stale update folders, copies this
//! program into a new admin-only folder and runs `update-wait` from there; `update-wait` (run
//! only from such a folder) checks the origins itself, builds the install entry with
//! `msi_to_install` from what it verified, installs only when its own offer is that number, and
//! passes `&SIGNER` (`release_update.rs`, `release_install.rs`). There is still no verb that
//! installs a given file.
//!
//! The driver verbs (`display-driver-on`, `gamepad-driver-off`, …) take no argument either: the
//! driver's files are those in the installed program's own folder, checked first
//! (`win_driver.rs`). Each starts `driver-guard`, which reads from its pipe how far the verb is.
//!
//! Also the installer's way to the same code: the MSI's custom actions run
//! `pyrovision.exe --admin firewall …` and `--admin firewall-remove` (already elevated, as
//! SYSTEM), so install and Health's repair can't drift apart.
//!
//! Compiled on every OS so the parsing and the command line are tested here.

use std::fmt;

/// The flag that starts a verb, as the first argument.
pub const FLAG: &str = "--admin";

/// Exit codes of an elevated run.
pub const EXIT_OK: i32 = 0;
/// The verb ran and failed.
pub const EXIT_FAILED: i32 = 1;
/// The command was refused: nothing ran.
pub const EXIT_REFUSED: i32 = 2;

/// Exit codes of the driver verbs only, beside the three above. [`EXIT_FAILED`] from an "on"
/// verb means what it added was taken off again, as far as Windows let it.
///
/// A stream runs, or the engine runs and didn't say: nothing was changed.
pub const EXIT_STREAMING: i32 = 3;
/// The driver's files in the program folder are missing or aren't plain files: nothing was
/// changed.
pub const EXIT_DRIVER_FILES: i32 = 4;
/// "Off" for a driver Pyrovision didn't put on this PC: nothing was changed.
pub const EXIT_NOT_OURS: i32 = 6;
/// Another driver verb or a Windows installation (Pyrovision's or any other) runs: nothing was
/// changed.
pub const EXIT_BUSY: i32 = 7;
/// The driver is on, and it was on this PC before Pyrovision: "off" and the uninstall leave it.
pub const EXIT_ON_NOT_OURS: i32 = 8;
/// The driver is on, but someone started the streaming service meanwhile and a stream may run:
/// the engine finds the driver at its next start.
pub const EXIT_ON_AT_NEXT_START: i32 = 9;
/// This PC has another driver for the same job, as new or newer: it stays, and nothing was added.
pub const EXIT_DRIVER_KEPT: i32 = 10;
/// "Off" while another streaming program is installed, which may use the driver: nothing was
/// changed.
pub const EXIT_OTHER_HOST: i32 = 12;
/// Windows' question about the driver was answered with no, or not in time. The drivers' scripts
/// end with it too.
pub const EXIT_NOT_CONFIRMED: i32 = 13;
/// Nothing was installed, and Windows has to restart before the next try: only then what the change
/// had added is gone, or the driver that was there runs again.
pub const EXIT_FAILED_RESTART: i32 = 14;
/// The driver is there and its device is disabled: Windows didn't enable it.
pub const EXIT_DRIVER_DISABLED: i32 = 15;
/// Added to the code of how a change ended when the streaming service didn't come back after it.
/// Never to [`EXIT_RESTART_WINDOWS`] or [`EXIT_FAILED_RESTART`]: that restart brings the service
/// back.
pub const ENGINE_DOWN: i32 = 200;
/// Done, and Windows has to restart to finish (Windows' own ERROR_SUCCESS_REBOOT_REQUIRED).
pub const EXIT_RESTART_WINDOWS: i32 = 3010;

/// The link port's default (`store.rs`' `link_port`), what the installer opens.
pub const DEFAULT_LINK_PORT: u16 = 47970;
/// The engine's default base port.
pub const DEFAULT_ENGINE_PORT: u16 = 47989;

/// The engine service actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    fn word(self) -> &'static str {
        match self {
            ServiceAction::Start => "start",
            ServiceAction::Stop => "stop",
            ServiceAction::Restart => "restart",
        }
    }
}

/// The drivers the user can turn on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Driver {
    /// The private screen each device gets.
    Display,
    /// The controller games see.
    Gamepad,
}

impl Driver {
    fn word(self) -> &'static str {
        match self {
            Driver::Display => "display",
            Driver::Gamepad => "gamepad",
        }
    }
}

/// What an elevated run does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verb {
    /// Start, stop or restart our engine service (`PyrovisionEngine`), never another.
    Service(ServiceAction),
    /// Health's firewall repair and the installer's rules: check as administrator, then make
    /// what is missing, for the link port and the engine's base port given.
    Firewall { link_port: u16, engine_port: u16 },
    /// The uninstall: our rules (current and older names) and Windows' prompt rules for our
    /// programs, nothing else.
    FirewallRemove,
    /// The update button: sweep, make the waiter's folder and copy, run [`Verb::UpdateWait`]
    /// from it, remove it. `version_code` is the release the user chose.
    UpdateInstall { version_code: u64 },
    /// The waiter copy: install the offered release if it is `version_code`.
    UpdateWait { version_code: u64 },
    /// Install (`on`) or remove one of our drivers.
    Driver { driver: Driver, on: bool },
    /// A driver verb's guard, which that verb starts itself: brings the streaming service back
    /// when the verb is ended halfway (`win_driver::watch`).
    DriverGuard,
}

/// Why a command was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(why.into()))
}

/// A port: decimal digits only (no sign, no spaces, no leading zero), 1-65535.
fn port(v: &str) -> Result<u16, Refused> {
    let ok = !v.is_empty()
        && v.len() <= 5
        && v.bytes().all(|b| b.is_ascii_digit())
        && !v.starts_with('0');
    match v.parse::<u16>() {
        Ok(p) if ok && p > 0 => Ok(p),
        _ => refuse(format!("not a port: {v:?}")),
    }
}

/// A versionCode: decimal digits only (no sign, no spaces, no leading zero), above 0.
fn version_code(v: &str) -> Result<u64, Refused> {
    let ok = !v.is_empty()
        && v.len() <= 20
        && v.bytes().all(|b| b.is_ascii_digit())
        && !v.starts_with('0');
    match v.parse::<u64>() {
        Ok(c) if ok => Ok(c),
        _ => refuse(format!("not a version code: {v:?}")),
    }
}

/// `--version-code N`, exactly.
fn version_code_arg(verb: &str, rest: &[String]) -> Result<u64, Refused> {
    match rest {
        [opt, v] if opt == "--version-code" => version_code(v),
        _ => refuse(format!(
            "{verb} takes --version-code and a number, nothing else"
        )),
    }
}

fn driver_verb(driver: Driver, on: bool) -> Verb {
    Verb::Driver { driver, on }
}

/// The verb in `args`, the arguments after the program and [`FLAG`]. Exact: every argument
/// must be one this verb takes, each at most once.
pub fn parse(args: &[String]) -> Result<Verb, Refused> {
    let Some((verb, rest)) = args.split_first() else {
        return refuse("no verb");
    };
    let none = |v: Verb| {
        if rest.is_empty() {
            Ok(v)
        } else {
            refuse(format!("{verb} takes no arguments"))
        }
    };
    match verb.as_str() {
        "service-start" => none(Verb::Service(ServiceAction::Start)),
        "service-stop" => none(Verb::Service(ServiceAction::Stop)),
        "service-restart" => none(Verb::Service(ServiceAction::Restart)),
        "firewall-remove" => none(Verb::FirewallRemove),
        "display-driver-on" => none(driver_verb(Driver::Display, true)),
        "display-driver-off" => none(driver_verb(Driver::Display, false)),
        "gamepad-driver-on" => none(driver_verb(Driver::Gamepad, true)),
        "gamepad-driver-off" => none(driver_verb(Driver::Gamepad, false)),
        "driver-guard" => none(Verb::DriverGuard),
        "update-install" => Ok(Verb::UpdateInstall {
            version_code: version_code_arg(verb, rest)?,
        }),
        "update-wait" => Ok(Verb::UpdateWait {
            version_code: version_code_arg(verb, rest)?,
        }),
        "firewall" => {
            let (mut link, mut engine) = (None, None);
            let mut it = rest.iter();
            while let Some(opt) = it.next() {
                let slot = match opt.as_str() {
                    "--link-port" => &mut link,
                    "--engine-port" => &mut engine,
                    other => return refuse(format!("firewall doesn't take {other:?}")),
                };
                if slot.is_some() {
                    return refuse(format!("{opt} given twice"));
                }
                let Some(v) = it.next() else {
                    return refuse(format!("{opt} needs a port"));
                };
                *slot = Some(port(v)?);
            }
            Ok(Verb::Firewall {
                link_port: link.unwrap_or(DEFAULT_LINK_PORT),
                engine_port: engine.unwrap_or(DEFAULT_ENGINE_PORT),
            })
        }
        other => refuse(format!("unknown verb {other:?}")),
    }
}

/// The verb in a full argument list (`args[0]` is the program): `Some` when the first
/// argument is [`FLAG`], with what [`parse`] made of the rest.
pub fn from_args(args: &[String]) -> Option<Result<Verb, Refused>> {
    (args.get(1).map(String::as_str) == Some(FLAG)).then(|| parse(&args[2..]))
}

/// The arguments that make `verb` again (after the program), [`FLAG`] first.
pub fn to_args(verb: &Verb) -> Vec<String> {
    let mut v = vec![FLAG.to_string()];
    match verb {
        Verb::Service(a) => v.push(format!("service-{}", a.word())),
        Verb::FirewallRemove => v.push("firewall-remove".into()),
        Verb::DriverGuard => v.push("driver-guard".into()),
        Verb::Driver { driver, on } => v.push(format!(
            "{}-driver-{}",
            driver.word(),
            if *on { "on" } else { "off" }
        )),
        Verb::UpdateInstall { version_code } => v.extend([
            "update-install".into(),
            "--version-code".into(),
            version_code.to_string(),
        ]),
        Verb::UpdateWait { version_code } => v.extend([
            "update-wait".into(),
            "--version-code".into(),
            version_code.to_string(),
        ]),
        Verb::Firewall {
            link_port,
            engine_port,
        } => v.extend([
            "firewall".into(),
            "--link-port".into(),
            link_port.to_string(),
            "--engine-port".into(),
            engine_port.to_string(),
        ]),
    }
    v
}

/// One argument quoted the way `CommandLineToArgvW` and the Rust runtime read it back: in
/// quotes when it has a space, tab or quote (or is empty), backslashes doubled only before a
/// quote.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"', '\n']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The parameter string `ShellExecuteExW` gets for `verb`.
pub fn parameters(verb: &Verb) -> String {
    to_args(verb)
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `code` says that `verb` did what it was asked. A driver verb has more to say about some
/// changes it made (`host_drivers.rs`).
pub fn done(verb: &Verb, code: i32) -> bool {
    match verb {
        Verb::Driver { .. } => crate::host::SwitchEnd::from_exit(code).made(),
        _ => code == EXIT_OK,
    }
}

/// What the unelevated Host says when the elevated run ended with `code` (a declined prompt
/// has its own message, see `windows.rs`).
pub fn failure(verb: &Verb, code: i32) -> String {
    let what = match verb {
        Verb::Service(ServiceAction::Start) => "Starting the Pyrovision service",
        Verb::Service(ServiceAction::Stop) => "Stopping the Pyrovision service",
        Verb::Service(ServiceAction::Restart) => "Restarting the Pyrovision service",
        Verb::Firewall { .. } => "The firewall fix",
        Verb::FirewallRemove => "Removing the firewall rules",
        Verb::UpdateInstall { .. } | Verb::UpdateWait { .. } => "The update",
        Verb::DriverGuard => "Bringing the Pyrovision service back",
        Verb::Driver { on, .. } => {
            return crate::host::SwitchEnd::from_exit(code)
                .message(*on)
                .unwrap_or_else(|| "Restart Windows to finish.".into())
        }
    };
    match code {
        EXIT_REFUSED => format!("{what} was refused (exit code {code})."),
        _ => format!("{what} didn't work (exit code {code})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn verbs_round_trip() {
        let verbs = [
            Verb::Service(ServiceAction::Start),
            Verb::Service(ServiceAction::Stop),
            Verb::Service(ServiceAction::Restart),
            Verb::FirewallRemove,
            driver_verb(Driver::Display, true),
            driver_verb(Driver::Display, false),
            driver_verb(Driver::Gamepad, true),
            driver_verb(Driver::Gamepad, false),
            Verb::DriverGuard,
            Verb::Firewall {
                link_port: 47971,
                engine_port: 48989,
            },
            Verb::UpdateInstall {
                version_code: 20501,
            },
            Verb::UpdateWait {
                version_code: u64::MAX,
            },
        ];
        for v in verbs {
            let mut args = vec!["pyrovision.exe".to_string()];
            args.extend(to_args(&v));
            assert_eq!(from_args(&args), Some(Ok(v.clone())), "{args:?}");
        }
        assert_eq!(from_args(&s(&["p.exe", "--minimized"])), None);
        assert_eq!(from_args(&s(&["p.exe"])), None);
    }

    #[test]
    fn firewall_defaults_are_the_installers() {
        assert_eq!(
            parse(&s(&["firewall"])),
            Ok(Verb::Firewall {
                link_port: DEFAULT_LINK_PORT,
                engine_port: DEFAULT_ENGINE_PORT
            })
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            &[][..],
            &["service-start", "x"][..],
            &["Service-Start"][..],
            &["service"][..],
            &["firewall", "--link-port"][..],
            &["firewall", "--link-port", "0"][..],
            &["firewall", "--link-port", "65536"][..],
            &["firewall", "--link-port", "-1"][..],
            &["firewall", "--link-port", "+80"][..],
            &["firewall", "--link-port", "080"][..],
            &["firewall", "--link-port", " 80"][..],
            &["firewall", "--link-port", "80", "--link-port", "81"][..],
            &["firewall", "--program", "C:\\x.exe"][..],
            &["firewall-remove", "now"][..],
            &["run", "powershell"][..],
            &["display-driver"][..],
            &["display-driver-on", "on"][..],
            &["display-driver-on", r"C:\x.inf"][..],
            &["display-driver-on", "--dir", r"C:\x"][..],
            &["display-driver-on", ""][..],
            &["Display-Driver-On"][..],
            &["display-driver-on "][..],
            &["gamepad-driver-off", "gamepad-driver-on"][..],
            &["sudovda-driver-on"][..],
            &["driver-guard", "1234"][..],
            &["update-install"][..],
            &["update-install", "--version-code"][..],
            &["update-install", "--version-code", "0"][..],
            &["update-install", "--version-code", "020501"][..],
            &["update-install", "--version-code", "-1"][..],
            &["update-install", "--version-code", "18446744073709551616"][..],
            &[
                "update-install",
                "--version-code",
                "20501",
                "--version-code",
                "20502",
            ][..],
            &["update-install", "--version-code", "20501", r"C:\x.msi"][..],
            &["update-install", r"C:\x.msi"][..],
            &["update-wait", "--msi", r"C:\x.msi"][..],
            &["update-wait", "--version-code", "2.5"][..],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?} was accepted");
        }
        // No verb installs a given file: the update verbs take a versionCode only (R2.58)
        assert!(parse(&s(&["install", r"C:\Program Files\x.msi"])).is_err());
        assert_eq!(
            parameters(&Verb::UpdateWait {
                version_code: 20501
            }),
            "--admin update-wait --version-code 20501"
        );
    }

    #[test]
    fn a_driver_verbs_own_codes_have_their_own_words() {
        let on = driver_verb(Driver::Display, true);
        let mut seen = std::collections::HashSet::new();
        for code in [
            EXIT_STREAMING,
            EXIT_DRIVER_FILES,
            ENGINE_DOWN + EXIT_OK,
            EXIT_NOT_OURS,
            EXIT_BUSY,
            EXIT_ON_NOT_OURS,
            EXIT_ON_AT_NEXT_START,
            EXIT_DRIVER_KEPT,
            EXIT_OTHER_HOST,
            EXIT_NOT_CONFIRMED,
            ENGINE_DOWN + EXIT_FAILED,
            EXIT_RESTART_WINDOWS,
        ] {
            let text = failure(&on, code);
            assert!(!text.contains("exit code"), "{code}: {text}");
            assert!(seen.insert(text), "{code}");
            // msiexec's codes and others stay as they were
            let update = failure(&Verb::UpdateInstall { version_code: 1 }, code);
            assert!(update.contains("didn't work"), "{update}");
        }
        assert!(failure(&on, EXIT_FAILED).contains("didn't install"));
        // On, with more to say about it: not an error
        for code in [
            EXIT_OK,
            EXIT_ON_NOT_OURS,
            EXIT_ON_AT_NEXT_START,
            EXIT_RESTART_WINDOWS,
        ] {
            assert!(done(&on, code), "{code}");
            assert_eq!(done(&Verb::FirewallRemove, code), code == EXIT_OK);
        }
        for code in [
            EXIT_FAILED,
            EXIT_DRIVER_KEPT,
            EXIT_OTHER_HOST,
            EXIT_NOT_CONFIRMED,
            ENGINE_DOWN + EXIT_FAILED,
            ENGINE_DOWN + EXIT_OK,
            101,
        ] {
            assert!(!done(&on, code), "{code}");
        }
    }

    #[test]
    fn quoting_reads_back_as_windows_splits_it() {
        assert_eq!(quote_arg("firewall"), "firewall");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg(r"C:\A B\x.msi"), r#""C:\A B\x.msi""#);
        assert_eq!(quote_arg(r"C:\A B\"), r#""C:\A B\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(parameters(&Verb::FirewallRemove), "--admin firewall-remove");
    }
}
