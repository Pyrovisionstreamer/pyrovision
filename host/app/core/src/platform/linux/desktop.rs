//! Which desktop this session runs, and what Pyrovision Host can do on it (desktop detection
//! and capability flags). The platform
//! picks its adapters by it (`super::platform_for`): GNOME and KDE get the desk-monitor-only
//! one, every other desktop the Hyprland one.

use serde::Serialize;

/// The desktops all-distro §2 names. `Other`: a Wayland or unknown session none of these is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Desktop {
    Hyprland,
    Sway,
    Kde,
    Gnome,
    Gamescope,
    X11,
    Other,
}

/// What a desktop adapter can do (§2.3 "Windows": capability flags), as the §2.4 target
/// matrix has it for that desktop. A flag says the desktop allows it, not that this Host
/// version does it yet: only Hyprland's adapter does these today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    /// Make a display for the device (a headless output), by the Host.
    pub make_display: bool,
    /// Move one program's window to another output.
    pub move_window: bool,
    /// Move a whole workspace to another output.
    pub move_workspace: bool,
    /// Make a window fullscreen on its output.
    pub fullscreen: bool,
    /// A global shortcut the Host sets at run time (the pointer shortcut).
    pub shortcut: bool,
    /// Map a touch or pen device to one output.
    pub pin_touch: bool,
    /// Turn one input device off for the desk (input isolation).
    pub disable_input_device: bool,
}

/// The desktop of a session with this environment (`var`: one variable's value). The
/// compositors' own sockets first (they are set only inside that compositor), then
/// gamescope's, then `XDG_CURRENT_DESKTOP` (`KDE`, `GNOME`, also as `ubuntu:GNOME`), then an X11
/// session.
pub fn detect(var: impl Fn(&str) -> Option<String>) -> Desktop {
    let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    if set("HYPRLAND_INSTANCE_SIGNATURE") {
        return Desktop::Hyprland;
    }
    if set("SWAYSOCK") {
        return Desktop::Sway;
    }
    if set("GAMESCOPE_WAYLAND_DISPLAY") {
        return Desktop::Gamescope;
    }
    let current = var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let names: Vec<String> = current
        .split(':')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let has = |n: &str| names.iter().any(|s| s == n);
    if has("hyprland") {
        return Desktop::Hyprland;
    }
    if has("sway") {
        return Desktop::Sway;
    }
    if has("kde") {
        return Desktop::Kde;
    }
    if has("gnome") {
        return Desktop::Gnome;
    }
    if var("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("x11")) {
        return Desktop::X11;
    }
    Desktop::Other
}

/// This process's desktop. A process without the session's environment (the CLI over ssh,
/// a unit the desktop didn't export it to) asks the session bus instead
/// ([`detect_or_bus`]), once per process.
pub fn current() -> Desktop {
    static BUS: std::sync::OnceLock<Desktop> = std::sync::OnceLock::new();
    let var = |k: &str| std::env::var(k).ok();
    match detect(var) {
        Desktop::Other => *BUS.get_or_init(|| detect_or_bus(var, super::stay_awake::name_owned)),
        d => d,
    }
}

/// [`detect`], and when that finds no desktop and `XDG_CURRENT_DESKTOP` is not set, who owns
/// GNOME's or KDE's well-known session-bus name (`owned`), as the stay-awake holder does
/// (`super::stay_awake::choose`). Diagnostics over ssh on GNOME or KDE so get that desktop's
/// adapters, not Hyprland's (P1.7 review).
pub fn detect_or_bus(
    var: impl Fn(&str) -> Option<String>,
    owned: impl Fn(&str) -> bool,
) -> Desktop {
    use super::stay_awake::{GNOME_NAME, KDE_NAME};
    let d = detect(&var);
    if d != Desktop::Other || var("XDG_CURRENT_DESKTOP").is_some_and(|v| !v.is_empty()) {
        return d;
    }
    if owned(GNOME_NAME) {
        Desktop::Gnome
    } else if owned(KDE_NAME) {
        Desktop::Kde
    } else if var("XDG_RUNTIME_DIR")
        .is_some_and(|d| hyprland_running(&std::path::Path::new(&d).join("hypr")))
    {
        // Hyprland has no bus name: its socket folder (P1.10 review M1, diagnostics over ssh)
        Desktop::Hyprland
    } else {
        Desktop::Other
    }
}

/// Whether Hyprland's socket folder (`$XDG_RUNTIME_DIR/hypr`) holds an instance: one folder
/// per running Hyprland, named by its `HYPRLAND_INSTANCE_SIGNATURE`.
fn hyprland_running(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_type().is_ok_and(|t| t.is_dir()))
}

/// The desktop family Health judges capture and session settings by.
pub fn health_desktop(d: Desktop) -> crate::health::LinuxDesktop {
    use crate::health::LinuxDesktop;
    match d {
        Desktop::Hyprland | Desktop::Sway => LinuxDesktop::Wlroots,
        Desktop::Gnome => LinuxDesktop::Gnome,
        Desktop::Kde => LinuxDesktop::Kde,
        Desktop::X11 => LinuxDesktop::X11,
        Desktop::Gamescope => LinuxDesktop::Gamescope,
        Desktop::Other => LinuxDesktop::Other,
    }
}

/// The §2.4 matrix's W (works) per desktop; D (degraded) and N (no) are false.
pub fn capabilities(d: Desktop) -> Capabilities {
    let none = Capabilities {
        make_display: false,
        move_window: false,
        move_workspace: false,
        fullscreen: false,
        shortcut: false,
        pin_touch: false,
        disable_input_device: false,
    };
    match d {
        Desktop::Hyprland | Desktop::Sway => Capabilities {
            make_display: true,
            move_window: true,
            move_workspace: true,
            fullscreen: true,
            shortcut: true,
            pin_touch: true,
            disable_input_device: true,
        },
        // KWin: windows one by one and fullscreen through scripting; the display is the
        // engine's (zkde_screencast), not the Host's
        Desktop::Kde => Capabilities {
            move_window: true,
            fullscreen: true,
            ..none
        },
        // X11: a pointer shortcut (XGrabKey); window moves are degraded (EWMH)
        Desktop::X11 => Capabilities {
            shortcut: true,
            ..none
        },
        Desktop::Gnome | Desktop::Gamescope | Desktop::Other => none,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn detects_the_desktop() {
        use Desktop::*;
        let cases: &[(&[(&str, &str)], Desktop)] = &[
            (
                &[
                    ("HYPRLAND_INSTANCE_SIGNATURE", "abc_123"),
                    ("XDG_CURRENT_DESKTOP", "Hyprland"),
                ],
                Hyprland,
            ),
            (
                &[
                    ("SWAYSOCK", "/run/user/1000/sway-ipc.sock"),
                    ("XDG_CURRENT_DESKTOP", "sway"),
                ],
                Sway,
            ),
            (
                &[
                    ("XDG_CURRENT_DESKTOP", "KDE"),
                    ("XDG_SESSION_TYPE", "wayland"),
                ],
                Kde,
            ),
            (
                &[
                    ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"),
                    ("XDG_SESSION_TYPE", "wayland"),
                ],
                Gnome,
            ),
            (
                &[
                    ("XDG_CURRENT_DESKTOP", "GNOME"),
                    ("XDG_SESSION_TYPE", "x11"),
                ],
                Gnome,
            ),
            (
                &[
                    ("GAMESCOPE_WAYLAND_DISPLAY", "gamescope-0"),
                    ("XDG_CURRENT_DESKTOP", "gamescope"),
                ],
                Gamescope,
            ),
            (
                &[("XDG_CURRENT_DESKTOP", "XFCE"), ("XDG_SESSION_TYPE", "x11")],
                X11,
            ),
            (
                &[
                    ("XDG_CURRENT_DESKTOP", "niri"),
                    ("XDG_SESSION_TYPE", "wayland"),
                ],
                Other,
            ),
            (&[("HYPRLAND_INSTANCE_SIGNATURE", "")], Other),
            (&[], Other),
        ];
        for (vars, want) in cases {
            assert_eq!(detect(env(vars)), *want, "{vars:?}");
        }
    }

    #[test]
    fn the_bus_names_the_desktop_without_an_environment() {
        use super::super::stay_awake::{GNOME_NAME, KDE_NAME};
        let never = |_: &str| panic!("the bus is not asked when the environment says");
        // ssh into a GNOME or KDE session: no session variables at all
        assert_eq!(detect_or_bus(env(&[]), |n| n == GNOME_NAME), Desktop::Gnome);
        assert_eq!(detect_or_bus(env(&[]), |n| n == KDE_NAME), Desktop::Kde);
        assert_eq!(detect_or_bus(env(&[]), |_| false), Desktop::Other);
        let hypr = env(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")]);
        assert_eq!(detect_or_bus(hypr, never), Desktop::Hyprland);
        // A desktop that names itself is taken at its word
        let niri = env(&[("XDG_CURRENT_DESKTOP", "niri")]);
        assert_eq!(detect_or_bus(niri, never), Desktop::Other);
        let x11 = env(&[("XDG_SESSION_TYPE", "x11")]);
        assert_eq!(detect_or_bus(x11, never), Desktop::X11);
    }

    #[test]
    fn hyprland_over_ssh_by_its_socket_folder() {
        // ssh into Hyprland: no session variables and no bus name, only its runtime folder
        let run = std::env::temp_dir().join(format!("pv-desktop-{}", rand::random::<u32>()));
        let dir = run.to_string_lossy().into_owned();
        let vars = [("XDG_RUNTIME_DIR", dir.as_str())];
        assert_eq!(detect_or_bus(env(&vars), |_| false), Desktop::Other);
        std::fs::create_dir_all(run.join("hypr")).unwrap();
        // An empty folder holds no instance
        assert_eq!(detect_or_bus(env(&vars), |_| false), Desktop::Other);
        std::fs::create_dir_all(run.join("hypr/abc_123_456")).unwrap();
        assert_eq!(detect_or_bus(env(&vars), |_| false), Desktop::Hyprland);
        // GNOME's or KDE's bus name still wins
        let gnome = |n: &str| n == super::super::stay_awake::GNOME_NAME;
        assert_eq!(detect_or_bus(env(&vars), gnome), Desktop::Gnome);
        std::fs::remove_dir_all(&run).unwrap();
    }

    #[test]
    fn capabilities_follow_the_matrix() {
        let h = capabilities(Desktop::Hyprland);
        assert!(h.make_display && h.move_workspace && h.disable_input_device && h.pin_touch);
        assert_eq!(capabilities(Desktop::Sway), h);
        let k = capabilities(Desktop::Kde);
        assert!(k.move_window && k.fullscreen);
        assert!(!k.make_display && !k.move_workspace && !k.disable_input_device);
        let g = capabilities(Desktop::Gnome);
        assert!(!g.move_window && !g.shortcut && !g.make_display);
        assert_eq!(capabilities(Desktop::Gamescope), g);
        assert!(capabilities(Desktop::X11).shortcut);
    }
}
