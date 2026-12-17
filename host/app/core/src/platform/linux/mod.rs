//! Linux: Hyprland (outputs, windows), grim (thumbnails), Omarchy (power),
//! systemd user units (engine), ufw or firewalld (firewall), XDG autostart. Split by desktop:
//! [`hyprland`] has what only Hyprland does, [`common`]
//! what any desktop shares, [`desk`] what GNOME and KDE share (a desk monitor streamed as it
//! is: no Pyrovision screen, window moves or thumbnails), [`gnome`] GNOME's monitors and
//! power, [`kde`] KDE's monitor list and power, [`desktop`] which desktop this is;
//! [`platform`] picks the adapters by it.

use super::command::{self, CmdArg};
use super::*;
use crate::error::Error;
use crate::health::CheckState;
use crate::net::{parse_ip_addr_json, Subnet};
use crate::pkgver::{self, PackageManager, SystemPackage};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

mod common;
mod desk;
pub mod desktop;
mod gnome;
mod hyprland;
mod kde;
pub mod session;
pub mod session_ready;
pub mod stay_awake;
pub use common::*;
pub use desk::*;
pub use gnome::*;
pub use hyprland::*;
pub use kde::*;

pub fn platform() -> Platform {
    platform_for(desktop::current())
}

/// The adapters for a desktop. GNOME and KDE get [`DeskOnly`]'s windows and thumbnails
/// (GNOME/KDE plan P1.7) and their own monitors and power: KDE's from kscreen-doctor and
/// PowerDevil (P1.8), GNOME's from Mutter and the stay-awake holder (P1.9). Every other
/// desktop keeps the Hyprland ones it had before.
pub fn platform_for(d: desktop::Desktop) -> Platform {
    use desktop::Desktop;
    let shared = |name, outputs, windows, thumbnails, power| Platform {
        name,
        outputs,
        windows,
        launcher: Arc::new(SessionLauncher),
        thumbnails,
        power,
        engine: Arc::new(SystemdEngine::default().with_session(match d {
            Desktop::Gnome => Some(session_ready::Desk::Gnome),
            Desktop::Kde => Some(session_ready::Desk::Kde),
            _ => None,
        })),
        firewall: Arc::new(LinuxFirewall),
        autostart: Arc::new(XdgAutostart),
        opener: Arc::new(XdgOpen),
    };
    match d {
        Desktop::Gnome => {
            let desk = Arc::new(DeskOnly);
            shared(
                "linux-gnome",
                Arc::new(GnomeOutputs),
                desk.clone(),
                desk,
                Arc::new(GnomePower),
            )
        }
        Desktop::Kde => {
            let desk = Arc::new(DeskOnly);
            shared(
                "linux-kde",
                Arc::new(KdeOutputs::default()),
                desk.clone(),
                desk,
                Arc::new(KdePower::default()),
            )
        }
        _ => {
            let hypr = Arc::new(Hyprland::default());
            shared(
                "linux-hyprland",
                hypr.clone(),
                hypr.clone(),
                hypr,
                Arc::new(OmarchyPower),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::desktop::Desktop;
    use super::*;

    #[test]
    fn adapters_follow_the_desktop() {
        for (d, name) in [(Desktop::Gnome, "linux-gnome"), (Desktop::Kde, "linux-kde")] {
            let p = platform_for(d);
            assert_eq!(p.name, name);
            assert!(!p.outputs.makes_screen() && !p.outputs.engine_makes_virtual());
            assert!(!p.windows.manages_windows());
            // Nothing that runs hyprctl, grim or omarchy. The monitor lists and power are not
            // run here: GNOME's ask Mutter and systemd (gnome.rs), KDE's ask kscreen-doctor and
            // the session bus (kde.rs).
            assert!(p.windows.list().unwrap().is_empty());
            assert!(!p.windows.program_on_output("DP-1").unwrap());
            assert!(p
                .outputs
                .create_virtual(Mode {
                    width: 1920,
                    height: 1080,
                    refresh: 60,
                    scale: 1.0,
                    position: None,
                })
                .is_err());
            assert!(p.outputs.remove_virtual().is_ok());
            assert!(p.windows.move_to_output("0x1", "DP-1").is_err());
            assert_eq!(
                p.windows.screen_shortcut(&ShortcutSpec::default()).unwrap(),
                ShortcutState::Unsupported
            );
            assert!(p.windows.remove_screen_shortcut().is_ok());
            let mon = Monitor::default();
            assert!(p.thumbnails.output(&mon, 320).is_err());
        }
        for d in [
            Desktop::Hyprland,
            Desktop::Sway,
            Desktop::Gamescope,
            Desktop::X11,
            Desktop::Other,
        ] {
            let p = platform_for(d);
            assert_eq!(p.name, "linux-hyprland", "{d:?}");
            assert!(p.outputs.makes_screen() && p.windows.manages_windows());
        }
    }

    /// The source of every file GNOME's and KDE's adapters run (`desk.rs`, `gnome.rs`,
    /// `kde.rs` and the `stay_awake.rs` KDE's power uses), without comments and test modules:
    /// it names no other way to start a program (`std::process`, `Command`, a libc fork or
    /// exec, the shared launcher, mod.rs's `pkgver` import), no thread, and no Hyprland or
    /// Omarchy code or program; of `common`'s and `hyprland`'s top-level items (reached by
    /// path or by bare name through `use super::*`, as mod.rs re-exports both) it names only
    /// `have`, `run`, `run_args` and `run_bytes`, which the spy above sees, and it names no
    /// `platform_for`; its `crate::` paths reach only `hlog`, `error` and `store`, none of
    /// which starts a program, and it has no `super::super::` path. So begin_stream and
    /// end_stream (left out of the spy) start a program only through `run` too, and no
    /// adapter call starts one on another thread. zbus's own thread (KDE's D-Bus inhibits)
    /// speaks D-Bus only. Not covered: a new file the adapters start to use (add it to the
    /// list), a macro that hides a name, a method reached on a value some other module
    /// hands the adapters, and a program started inside another module the globs bring in by
    /// bare name (`session_ready`, `session`, `admin`, `command`, ...): none starts one today
    /// except through `run` or a name banned here.
    #[test]
    fn gnome_and_kde_start_programs_only_through_run() {
        let files = [
            ("desk.rs", include_str!("desk.rs")),
            ("gnome.rs", include_str!("gnome.rs")),
            ("kde.rs", include_str!("kde.rs")),
            ("stay_awake.rs", include_str!("stay_awake.rs")),
        ];
        let banned_names = [
            "Command",
            "process",
            "thread",
            "spawn",
            "fork",
            "vfork",
            "execv",
            "execve",
            "execvp",
            "execvpe",
            "execl",
            "execlp",
            "execle",
            "fexecve",
            "posix_spawn",
            "posix_spawnp",
            "system",
            "popen",
            "SessionLauncher",
            "run_systemd_run",
            "XdgOpen",
            "Hyprland",
            "OmarchyPower",
            "platform",
            "platform_for",
            "pkgver",
            "PackageManager",
            "SystemPackage",
        ];
        let allowed_common = ["have", "run", "run_args", "run_bytes"];
        let allowed_crate = ["hlog", "error", "store"];
        // Every top-level item of common.rs and hyprland.rs, which `use super::*` reaches by
        // its bare name
        let shared: Vec<String> = [include_str!("common.rs"), include_str!("hyprland.rs")]
            .iter()
            .flat_map(|src| {
                src.split("\n#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap()
                    .lines()
            })
            .filter_map(top_level_item)
            .collect();
        for item in [
            "run",
            "SystemdEngine",
            "OmarchyPower",
            "Hyprland",
            "XdgOpen",
        ] {
            assert!(
                shared.iter().any(|n| n == item),
                "{item} not seen in {shared:?}"
            );
        }
        for (file, src) in files {
            let code = src.split("\n#[cfg(test)]\nmod tests").next().unwrap();
            let (names, strings, bare) = rust_tokens(code);
            assert!(!names.is_empty(), "{file}: nothing read");
            for n in &names {
                let low = n.to_lowercase();
                assert!(
                    !banned_names.contains(&n.as_str())
                        && (!shared.contains(n) || allowed_common.contains(&n.as_str()))
                        && !["hypr", "omarchy", "grim"].iter().any(|b| low.contains(b)),
                    "{file} names `{n}`"
                );
            }
            for s in &strings {
                let low = s.to_lowercase();
                assert!(
                    !["hypr", "omarchy", "grim"].iter().any(|b| low.contains(b)),
                    "{file} has the string {s:?}"
                );
            }
            // `common`'s items and the crate modules, by path (`common::run`) or in a `use` list
            for (path, allowed) in [
                ("common::", &allowed_common[..]),
                ("crate::", &allowed_crate),
            ] {
                for item in path_items(&bare, path) {
                    assert!(allowed.contains(&item), "{file} uses {path}{item}");
                }
            }
            assert!(
                !bare.contains("super::super"),
                "{file} has a super::super:: path"
            );
        }
        // The check can fail
        let (names, strings, bare) = rust_tokens(concat!(
            "// hyprctl in a comment is fine\n",
            "use super::common::{have, run};\n",
            "fn f() { let c = '\"'; std::process::Command::new(\"hyprctl\"); }",
        ));
        assert!(bare.contains("common::{have, run}") && !bare.contains("hyprctl"));
        assert!(names.iter().any(|n| n == "Command") && names.iter().any(|n| n == "process"));
        assert_eq!(strings, ["hyprctl"]);
        assert!(!names.iter().any(|n| n.contains("hypr")));
        assert_eq!(path_items(&bare, "common::"), ["have", "run"]);
        assert_eq!(
            path_items(
                "crate::hlog!(x); crate::pkgver::installed(); use crate::{store, diagnostics};",
                "crate::"
            ),
            ["hlog", "pkgver", "store", "diagnostics"]
        );
        assert_eq!(
            top_level_item("pub(super) fn run(cmd: &str)").as_deref(),
            Some("run")
        );
        assert_eq!(
            top_level_item("pub struct SystemdEngine {").as_deref(),
            Some("SystemdEngine")
        );
        assert_eq!(
            top_level_item("pub const RUN_STATE_TTL: u8 = 1;").as_deref(),
            Some("RUN_STATE_TTL")
        );
        assert_eq!(top_level_item("pub use common::*;"), None);
        assert_eq!(top_level_item("    pub fn enabled(&self)"), None);
    }

    /// The items named right after each `path` in `bare` (`common::run`), or in the `use`
    /// list that follows it (`common::{have, run}`).
    fn path_items<'a>(bare: &'a str, path: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        for after in bare.split(path).skip(1) {
            match after.strip_prefix('{') {
                Some(list) => out.extend(list.split('}').next().unwrap().split(',')),
                None => out.push(
                    after
                        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                        .next()
                        .unwrap(),
                ),
            }
        }
        out.into_iter()
            .map(str::trim)
            .filter(|i| !i.is_empty())
            .collect()
    }

    /// The name a line declares when it starts a top-level `pub` or `pub(..)` item.
    fn top_level_item(line: &str) -> Option<String> {
        let rest = line.strip_prefix("pub")?;
        let rest = match rest.strip_prefix('(') {
            Some(r) => r.split_once(')')?.1,
            None => rest,
        };
        let mut words = rest
            .split_whitespace()
            .skip_while(|w| ["async", "unsafe"].contains(w));
        let kind = words.next()?;
        let kind = if kind == "const" && rest.contains("const fn ") {
            words.next()?
        } else {
            kind
        };
        if !["fn", "struct", "enum", "const", "static", "trait", "type"].contains(&kind) {
            return None;
        }
        let name: String = words
            .next()?
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        (!name.is_empty()).then_some(name)
    }

    /// The identifiers and the string literals' text of Rust source, comments left out, and
    /// the source without its comments and with every string literal emptied (`""`). Enough
    /// for the adapters' files: no raw strings there.
    fn rust_tokens(src: &str) -> (Vec<String>, Vec<String>, String) {
        let c: Vec<char> = src.chars().collect();
        let (mut names, mut strings, mut bare) = (Vec::new(), Vec::new(), String::new());
        let mut i = 0;
        while i < c.len() {
            match c[i] {
                '/' if c.get(i + 1) == Some(&'/') => {
                    while i < c.len() && c[i] != '\n' {
                        i += 1;
                    }
                }
                '/' if c.get(i + 1) == Some(&'*') => {
                    i += 2;
                    while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                        i += 1;
                    }
                    i += 2;
                }
                '"' => {
                    let mut s = String::new();
                    i += 1;
                    while i < c.len() && c[i] != '"' {
                        if c[i] == '\\' {
                            i += 1;
                        }
                        if let Some(&ch) = c.get(i) {
                            s.push(ch);
                        }
                        i += 1;
                    }
                    strings.push(s);
                    bare.push_str("\"\"");
                    i += 1;
                }
                // A char literal ('x', '\n', '"'); otherwise a lifetime's quote
                '\'' if c.get(i + 1) == Some(&'\\') => {
                    i += 2;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                    i += 1;
                    bare.push_str("' '");
                }
                '\'' if c.get(i + 2) == Some(&'\'') => {
                    i += 3;
                    bare.push_str("' '");
                }
                ch if ch.is_alphabetic() || ch == '_' => {
                    let start = i;
                    while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                        i += 1;
                    }
                    let name: String = c[start..i].iter().collect();
                    bare.push_str(&name);
                    names.push(name);
                }
                ch => {
                    bare.push(ch);
                    i += 1;
                }
            }
        }
        (names, strings, bare)
    }

    /// GNOME's and KDE's adapters never run a Hyprland or Omarchy program (hyprctl, grim,
    /// omarchy): every Outputs, Windows and Thumbnails call, and waking the displays, with no
    /// program started. The spy sees only [`common::run`], `run_args` and `run_bytes` on this
    /// test's own thread, and starting and ending a stream are left out of it (KDE's takes
    /// inhibits on the real session bus, GNOME's reads the Host's real state folder). The
    /// rest is [`gnome_and_kde_start_programs_only_through_run`]'s: from the source, the
    /// adapters start no program any other way and no thread of their own, so the spy sees
    /// every program they could start on the calls it runs.
    #[test]
    fn gnome_and_kde_run_no_hyprland_or_omarchy_program() {
        let foreign = |line: &str| {
            line.split_whitespace().any(|w| {
                let w = w.rsplit('/').next().unwrap_or(w);
                w == "hyprctl" || w == "grim" || w.starts_with("omarchy")
            })
        };
        let mode = Mode {
            width: 1920,
            height: 1080,
            refresh: 60,
            scale: 1.0,
            position: None,
        };
        let every_call = |p: &Platform| {
            let mon = Monitor {
                connector: "DP-1".into(),
                ..Monitor::default()
            };
            let win = Window {
                id: "0x1".into(),
                ..Window::default()
            };
            let _ = p.outputs.list();
            let _ = p.outputs.create_virtual(mode);
            let _ = p.outputs.set_virtual_mode(mode);
            let _ = p.outputs.remove_virtual();
            let _ = p.windows.list();
            let _ = p.windows.move_to_output("0x1", "DP-1");
            let _ = p.windows.set_fullscreen("0x1", true);
            let _ = p.windows.close("0x1");
            let _ = p.windows.program_on_output("DP-1");
            let _ = p.windows.screen_shortcut(&ShortcutSpec::default());
            let _ = p.windows.remove_screen_shortcut();
            let _ = p.thumbnails.output(&mon, 320);
            let _ = p.thumbnails.window(&win, 320);
            let _ = p.power.wake_displays();
        };
        for d in [Desktop::Gnome, Desktop::Kde] {
            let p = platform_for(d);
            let ran = spy_commands(|| every_call(&p));
            let bad: Vec<&String> = ran.iter().filter(|l| foreign(l)).collect();
            assert!(bad.is_empty(), "{d:?} ran {bad:?}");
        }
        // The check can fail: Hyprland's monitor list runs hyprctl
        let p = platform_for(Desktop::Hyprland);
        let ran = spy_commands(|| {
            let _ = p.outputs.list();
        });
        assert!(ran.iter().any(|l| foreign(l)), "{ran:?}");
    }
}
