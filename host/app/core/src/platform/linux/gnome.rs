//! GNOME (GNOME/KDE plan §4.3, §4.7 items 2 and 4, task P1.9): the monitors from Mutter's
//! `org.gnome.Mutter.DisplayConfig.GetCurrentState`, and power through Mutter and the
//! `pyrovision stay-awake` holder. Windows, thumbnails and the screen stay [`DeskOnly`]'s.
//!
//! Names: a monitor's `connector` is Mutter's connector (`DP-1`, `Virtual-1`). Mutter gives
//! its Wayland outputs the same name, and the engine's portal capture names each stream by the
//! output at the stream's position and size (`portalgrab.cpp`, `monitor->name`), so the picker
//! and the engine agree. The portal streams only the monitors the user ticked in GNOME's dialog.
//!
//! The reply is read with `busctl --json=short` (systemd's, on every GNOME this targets): the
//! tests parse replies recorded that way from Mutter 48 (Debian 13) and Mutter 51 (Fedora 45),
//! byte for byte the input the adapter reads.

use super::common::{have, run};
use super::*;
use serde_json::Value;

const DISPLAY_CONFIG: [&str; 3] = [
    "org.gnome.Mutter.DisplayConfig",
    "/org/gnome/Mutter/DisplayConfig",
    "org.gnome.Mutter.DisplayConfig",
];
/// Seconds busctl waits for Mutter.
const BUS_TIMEOUT: &str = "--timeout=3";

/// One `busctl --user --json=short` call to Mutter's DisplayConfig.
fn display_config(verb: &str, member: &str) -> Result<Value> {
    let [dest, path, iface] = DISPLAY_CONFIG;
    let out = run(
        "busctl",
        &[
            "--user",
            "--json=short",
            BUS_TIMEOUT,
            verb,
            dest,
            path,
            iface,
            member,
        ],
    )?;
    serde_json::from_str(&out).map_err(|e| {
        crate::hlog!("pyrovision: Mutter's {member} reply isn't JSON: {e}");
        Error::internal(UNREADABLE)
    })
}

const UNREADABLE: &str = "Couldn't read the monitors from GNOME. Try again.";

/// busctl's `{"type": "…", "data": …}` -> the data.
fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(v)
}

/// A boolean from an `a{sv}` (busctl writes each value as `{"type","data"}`).
fn prop_bool(props: &Value, key: &str) -> bool {
    props
        .get(key)
        .map(data)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `(ssss)`: connector, vendor, product, serial.
fn spec(v: &Value) -> Option<[String; 4]> {
    let a = v.as_array()?;
    let s = |i: usize| a.get(i).and_then(Value::as_str).map(str::to_string);
    Some([s(0)?, s(1)?, s(2)?, s(3)?])
}

/// The monitors Mutter shows now, from `GetCurrentState` (busctl JSON) and the
/// `PowerSaveMode` property (0 on, 1 standby, 2 suspend, 3 off, -1 unknown; `None`: not read).
/// A monitor that is connected but in no logical monitor (turned off in Settings) or has no
/// current mode is left out: nothing can stream it.
pub fn parse_current_state(reply: &Value, power_save_mode: Option<i64>) -> Result<Vec<Monitor>> {
    let bad = || {
        crate::hlog!("pyrovision: Mutter's GetCurrentState reply has an unknown shape");
        Error::internal(UNREADABLE)
    };
    let top = data(reply).as_array().ok_or_else(bad)?;
    let monitors = top.get(1).and_then(Value::as_array).ok_or_else(bad)?;
    let logical = top.get(2).and_then(Value::as_array).ok_or_else(bad)?;
    let dark = matches!(power_save_mode, Some(1..=3));
    // connector -> (x, y)
    let mut place: Vec<(String, i32, i32)> = Vec::new();
    for lm in logical {
        let Some(f) = lm.as_array() else { continue };
        let x = f.first().and_then(Value::as_i64).unwrap_or(0) as i32;
        let y = f.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
        for m in f.get(5).and_then(Value::as_array).into_iter().flatten() {
            if let Some([connector, ..]) = spec(m) {
                place.push((connector, x, y));
            }
        }
    }
    let mut out = Vec::new();
    for m in monitors {
        let Some(f) = m.as_array() else { continue };
        let Some([connector, vendor, product, serial]) = f.first().and_then(spec) else {
            continue;
        };
        let Some(&(_, x, y)) = place.iter().find(|(c, _, _)| *c == connector) else {
            continue;
        };
        // a(siiddada{sv}): id, width, height, refresh, preferred scale, scales, properties
        let current = f
            .get(1)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .find(|mode| mode.get(6).is_some_and(|p| prop_bool(p, "is-current")));
        let Some(mode) = current else { continue };
        let dim = |i: usize| mode.get(i).and_then(Value::as_u64).unwrap_or(0) as u32;
        out.push(Monitor {
            connector,
            make: vendor,
            model: product,
            serial,
            width: dim(1),
            height: dim(2),
            refresh: mode.get(3).and_then(Value::as_f64).unwrap_or(0.0),
            x,
            y,
            is_virtual: false,
            engine_name: None,
            dpms_off: dark,
            focused: false,
            active_workspace: String::new(),
        });
    }
    Ok(out)
}

/// Each monitor's connector and the name Mutter gives it for people (its `display-name`
/// property, e.g. `Dell 27"`), from a `GetCurrentState` reply. GNOME's screen-sharing window
/// lists monitors by that name (xdg-desktop-portal-gnome reads the same property), so the
/// setup step can say which one to tick (task P1.11). A monitor without one is left out.
pub fn parse_display_names(reply: &Value) -> Vec<(String, String)> {
    let monitors = data(reply)
        .as_array()
        .and_then(|top| top.get(1))
        .and_then(Value::as_array);
    monitors
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let f = m.as_array()?;
            let [connector, ..] = f.first().and_then(spec)?;
            let name = f.get(2)?.get("display-name").map(data)?.as_str()?.trim();
            (!name.is_empty()).then(|| (connector, name.to_string()))
        })
        .collect()
}

/// [`parse_display_names`] for the monitors Mutter shows now.
pub fn display_names() -> Result<Vec<(String, String)>> {
    Ok(parse_display_names(&display_config(
        "call",
        "GetCurrentState",
    )?))
}

/// GNOME's monitors; no Pyrovision screen, as [`DeskOnly`].
#[derive(Default)]
pub struct GnomeOutputs;

impl Outputs for GnomeOutputs {
    fn list(&self) -> Result<Vec<Monitor>> {
        let state = display_config("call", "GetCurrentState")?;
        // Unread: the monitors count as lit, as before this adapter
        let psm = display_config("get-property", "PowerSaveMode")
            .ok()
            .and_then(|v| data(&v).as_i64());
        parse_current_state(&state, psm)
    }
    fn create_virtual(&self, mode: Mode) -> Result<()> {
        DeskOnly.create_virtual(mode)
    }
    fn set_virtual_mode(&self, mode: Mode) -> Result<()> {
        DeskOnly.set_virtual_mode(mode)
    }
    fn remove_virtual(&self) -> Result<()> {
        DeskOnly.remove_virtual()
    }
    fn makes_screen(&self) -> bool {
        false
    }
}

// ---------------------------------------------------------------- Power

/// The holder unit the engine's session hook starts (`pyrovision-stream`).
const HOLDER: &str = "pyrovision-stay-awake.service";
/// The packaged engine unit the holder is bound to, as the hook binds it.
const ENGINE_UNIT: &str = "pyrovision-engine.service";
/// The Host started the holder (not the hook): only then does the Host stop it.
const HOST_HOLDER_MARKER: &str = "host-stay-awake";

/// `pyrovision` on PATH, as the hook finds it.
fn host_program() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("pyrovision"))
        .find(|p| p.is_file())
        .and_then(|p| p.to_str().map(str::to_string))
}

/// The `systemd-run` arguments that start the holder, as the hook's `run_holder`.
pub fn holder_args(program: &str) -> Vec<String> {
    [
        "--user",
        "--quiet",
        "--collect",
        &format!("--unit={HOLDER}"),
        "-p",
        &format!("BindsTo={ENGINE_UNIT}"),
        "-p",
        &format!("After={ENGINE_UNIT}"),
        "--",
        program,
        "stay-awake",
        "--desktop",
        "gnome",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn holder_active() -> bool {
    run("systemctl", &["--user", "is-active", "--quiet", HOLDER]).is_ok()
}

/// The running holder's systemd invocation ID (a new one at each start); `Some("")` when it
/// runs but the ID can't be read, `None` when it doesn't run.
fn holder_invocation() -> Option<String> {
    if !holder_active() {
        return None;
    }
    let id = run(
        "systemctl",
        &[
            "--user",
            "show",
            "--property=InvocationID",
            "--value",
            HOLDER,
        ],
    )
    .unwrap_or_default();
    Some(id.trim().to_string())
}

/// The end of a stream the Host kept awake (`marker`: the Host started the holder, and the
/// file holds that holder's invocation ID). Only that holder is stopped: one the hook started
/// since (a stale marker from a Host that quit, review L-a) has another ID and is left to the
/// hook. An ID that wasn't read, then or now, stops the holder as before.
fn end_host_holder(
    marker: &Path,
    running: impl FnOnce() -> Option<String>,
    stop: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let Ok(ours) = std::fs::read_to_string(marker) else {
        // The hook's holder: the hook's stop ends it
        return Ok(());
    };
    let _ = std::fs::remove_file(marker);
    match running() {
        None => Ok(()),
        Some(now) if ours.trim().is_empty() || now.is_empty() || now == ours.trim() => stop(),
        Some(_) => {
            crate::hlog!("pyrovision: the stay-awake holder is the engine hook's, left running");
            Ok(())
        }
    }
}

/// GNOME power: Mutter wakes the monitors; during a stream the `pyrovision stay-awake` holder
/// keeps the session from idling, locking and suspending (§4.3). The engine's hook normally
/// starts it first; the Host starts it only when it is not running (an engine config without
/// the hooks), and then stops it at the end.
#[derive(Default)]
pub struct GnomePower;

impl Power for GnomePower {
    fn wake_displays(&self) -> Result<()> {
        // As the holder's wake: never org.gnome.ScreenSaver.SetActive(false), which ends a lock
        let [dest, path, iface] = DISPLAY_CONFIG;
        run(
            "busctl",
            &[
                "--user",
                BUS_TIMEOUT,
                "set-property",
                dest,
                path,
                iface,
                "PowerSaveMode",
                "i",
                "0",
            ],
        )
        .map(|_| ())
    }

    fn begin_stream(&self) -> Result<()> {
        if !have("systemd-run") || holder_active() {
            return Ok(());
        }
        let Some(program) = host_program() else {
            crate::hlog!(
                "pyrovision: no `pyrovision` on PATH, nothing keeps this GNOME session awake"
            );
            return Ok(());
        };
        let args = holder_args(&program);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = run("systemd-run", &args) {
            // The hook started it at the same moment
            if holder_active() {
                return Ok(());
            }
            return Err(e);
        }
        let marker = crate::store::state_dir().join(HOST_HOLDER_MARKER);
        if let Some(d) = marker.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&marker, holder_invocation().unwrap_or_default())?;
        Ok(())
    }

    fn end_stream(&self) -> Result<()> {
        end_host_holder(
            &crate::store::state_dir().join(HOST_HOLDER_MARKER),
            holder_invocation,
            || run("systemctl", &["--user", "stop", HOLDER]).map(|_| ()),
        )
    }

    /// A Host that started the holder and quit or crashed mid-stream: the holder is bound
    /// to the engine, which kept running, so GNOME would never idle, lock or suspend
    fn clear_leftover(&self) -> Result<()> {
        self.end_stream()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/gnome");

    fn fixture(name: &str) -> Value {
        let path = format!("{FIXTURES}/{name}");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        serde_json::from_str(&text).unwrap()
    }

    /// The name GNOME's screen-sharing window shows for each monitor (task P1.11). The VMs'
    /// QEMU heads share one EDID, so both carry the same name.
    #[test]
    fn display_names_from_mutter_48_and_51() {
        for f in ["mutter48-one-monitor.json", "mutter51-one-monitor.json"] {
            assert_eq!(
                parse_display_names(&fixture(f)),
                [("Virtual-1".to_string(), "Red Hat, Inc. 15\"".to_string())],
                "{f}"
            );
        }
        for f in ["mutter48-two-monitors.json", "mutter51-two-monitors.json"] {
            let names = parse_display_names(&fixture(f));
            let mut connectors: Vec<&str> = names.iter().map(|(c, _)| c.as_str()).collect();
            connectors.sort();
            assert_eq!(connectors, ["Virtual-1", "Virtual-2"], "{f}");
            assert!(names.iter().all(|(_, n)| n == "Red Hat, Inc. 15\""), "{f}");
        }
        assert!(parse_display_names(&serde_json::json!({"data": [1]})).is_empty());
    }

    /// The QEMU monitor of the debian-gnome (Mutter 48.7) and fedora-workstation (Mutter
    /// 51.0) test VMs: one monitor, 1280x800 at 74.994 Hz, logical layout, scale 1.
    #[test]
    fn one_monitor_from_mutter_48_and_51() {
        for f in ["mutter48-one-monitor.json", "mutter51-one-monitor.json"] {
            let mons = parse_current_state(&fixture(f), Some(0)).unwrap();
            assert_eq!(mons.len(), 1, "{f}");
            let m = &mons[0];
            assert_eq!(
                (m.connector.as_str(), m.make.as_str(), m.model.as_str()),
                ("Virtual-1", "RHT", "QEMU Monitor"),
                "{f}"
            );
            assert_eq!(m.serial, "0x00000000");
            assert_eq!((m.width, m.height, m.x, m.y), (1280, 800, 0, 0), "{f}");
            assert!((m.refresh - 74.994).abs() < 0.001, "{f}: {}", m.refresh);
            assert!(!m.is_virtual && !m.dpms_off && m.engine_name.is_none());
        }
    }

    /// debian-gnome and fedora-workstation with QEMU's second head forced on at boot: Mutter
    /// made it primary at 5120x2160 (scale 2.76 on Mutter 48, 1856 logical px wide; 2.67 on
    /// Mutter 51, 1920), left of the first. Same make, model and serial on both: only the
    /// connector tells them apart, as the portal's stream names do.
    #[test]
    fn two_monitors_from_mutter_48_and_51() {
        for (f, x1) in [
            ("mutter48-two-monitors.json", 1856),
            ("mutter51-two-monitors.json", 1920),
        ] {
            let mons = parse_current_state(&fixture(f), Some(0)).unwrap();
            let got: Vec<_> = mons
                .iter()
                .map(|m| (m.connector.as_str(), m.width, m.height, m.x, m.y))
                .collect();
            assert_eq!(
                got,
                [
                    ("Virtual-1", 1280, 800, x1, 0),
                    ("Virtual-2", 5120, 2160, 0, 0)
                ],
                "{f}"
            );
            assert_eq!(mons[1].refresh, 50.0, "{f}");
            assert!(mons.iter().all(|m| m.model == "QEMU Monitor"), "{f}");
        }
    }

    #[test]
    fn power_save_mode_marks_them_dark() {
        let f = fixture("mutter48-one-monitor.json");
        for (psm, dark) in [
            (None, false),
            (Some(-1), false),
            (Some(0), false),
            (Some(1), true),
            (Some(3), true),
        ] {
            let mons = parse_current_state(&f, psm).unwrap();
            assert_eq!(mons[0].dpms_off, dark, "{psm:?}");
        }
    }

    /// A monitor in no logical monitor is off (Settings): nothing streams it.
    #[test]
    fn a_monitor_turned_off_is_left_out() {
        let mut f = fixture("mutter51-one-monitor.json");
        f["data"][2] = serde_json::json!([]);
        assert!(parse_current_state(&f, Some(0)).unwrap().is_empty());
        // and one with no current mode
        let mut f = fixture("mutter51-one-monitor.json");
        for mode in f["data"][1][0][1].as_array_mut().unwrap() {
            mode[6] = serde_json::json!({});
        }
        assert!(parse_current_state(&f, Some(0)).unwrap().is_empty());
    }

    #[test]
    fn holder_matches_the_hook() {
        assert_eq!(
            holder_args("/usr/bin/pyrovision").join(" "),
            "--user --quiet --collect --unit=pyrovision-stay-awake.service \
             -p BindsTo=pyrovision-engine.service -p After=pyrovision-engine.service \
             -- /usr/bin/pyrovision stay-awake --desktop gnome"
        );
    }

    #[test]
    fn unknown_shapes_are_errors() {
        assert!(parse_current_state(&serde_json::json!({"data": 3}), None).is_err());
        assert!(parse_current_state(&serde_json::json!({"data": [1]}), None).is_err());
    }

    /// GnomePower's end of a stream and its clean-up at the Host's start (review2-P1.9 L-a,
    /// L-b): only the holder the Host started is stopped, the marker always goes.
    #[test]
    fn only_the_hosts_own_holder_is_stopped() {
        let dir = std::env::temp_dir().join(format!("pv-gnome-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join(HOST_HOLDER_MARKER);
        // (marker, running holder, stopped)
        let cases: [(Option<&str>, Option<&str>, bool); 7] = [
            // The hook's holder, no marker: left to the hook
            (None, Some("aaa"), false),
            // The Host's holder, after its stream or after a crash
            (Some("aaa"), Some("aaa"), true),
            // A stale marker; the hook started another holder since
            (Some("aaa\n"), Some("bbb"), false),
            // Already gone
            (Some("aaa"), None, false),
            // An ID not read then or now: stopped, as before the ID was kept
            (Some(""), Some("bbb"), true),
            (Some("aaa"), Some(""), true),
            (Some("aaa\n"), Some("aaa"), true),
        ];
        for (kept, running, want) in cases {
            match kept {
                Some(id) => std::fs::write(&marker, id).unwrap(),
                None => {
                    let _ = std::fs::remove_file(&marker);
                }
            }
            let mut stopped = false;
            end_host_holder(
                &marker,
                || running.map(str::to_string),
                || {
                    stopped = true;
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(stopped, want, "{kept:?} {running:?}");
            assert!(!marker.exists(), "{kept:?} {running:?}");
        }
        // A failed stop is the caller's error
        std::fs::write(&marker, "aaa").unwrap();
        let e = end_host_holder(
            &marker,
            || Some("aaa".into()),
            || Err(Error::internal("stop failed")),
        );
        assert!(e.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
