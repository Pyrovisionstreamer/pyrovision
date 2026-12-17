//! KDE Plasma (GNOME/KDE plan §4.3, §4.7 items 2 and 4, task P1.8). The monitors come from
//! `kscreen-doctor -j` (libkscreen's JSON), for the Sources page: the engine's `kwin` capture
//! names a monitor by the same wl_output name (`DP-1`). Power holds PowerDevil's and the
//! screen saver's inhibits for a stream, as `pyrovision stay-awake` does. Everything else is
//! [`DeskOnly`]'s: no Pyrovision screen, no window moves, no thumbnails.

use super::common::{have, run};
use super::stay_awake;
use super::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::blocking::Connection;

/// The monitors on KDE Plasma, from `kscreen-doctor -j`. A reply, good or not, is kept for
/// [`FRESH`]: the Host asks every second of a stream, and each ask is a Qt program plus a
/// KWin query.
#[derive(Default)]
pub struct KdeOutputs {
    /// The last answer and when it was taken; `failed` when kscreen-doctor didn't answer then
    last: Mutex<Option<Listed>>,
    /// Held while kscreen-doctor runs, so only one runs at a time; `last` isn't held then
    asking: Mutex<()>,
}

struct Listed {
    at: Instant,
    monitors: Result<Vec<Monitor>>,
    failed: bool,
}

/// How long one `kscreen-doctor -j` reply stands for the monitors.
const FRESH: Duration = Duration::from_secs(3);

/// How long `kscreen-doctor -j` may run before `timeout` kills it.
const ASK_LIMIT: Duration = Duration::from_secs(5);

/// `kscreen-doctor -j`'s reply; `None` when it is not installed (Plasma's `kscreen` package).
fn kscreen_json() -> Option<Result<String>> {
    if !have("kscreen-doctor") {
        return None;
    }
    // It asks KScreen's backend over D-Bus, which can hang when the desktop does
    let secs = ASK_LIMIT.as_secs().to_string();
    Some(run("timeout", &[&secs, "kscreen-doctor", "-j"]))
}

impl KdeOutputs {
    /// The last answer if it is under `max_age` old at `now`.
    fn kept(&self, now: Instant, max_age: Duration) -> Option<Result<Vec<Monitor>>> {
        let last = self.last.lock().unwrap();
        last.as_ref()
            .filter(|l| now.saturating_duration_since(l.at) < max_age)
            .map(|l| l.monitors.clone())
    }

    /// [`Outputs::list`] with the reply from `ask`. Not installed, or no answer (an error, or
    /// killed by `timeout`): no monitors, as before P1.8, so the Sources page still opens; the
    /// first failure in a row goes to the log. A reply that isn't libkscreen's JSON is an error.
    /// Every answer is kept for [`FRESH`]. While another caller's kscreen-doctor runs, the last
    /// answer comes back at once if it is under [`FRESH`] plus [`ASK_LIMIT`] old (the run ends
    /// within [`ASK_LIMIT`]); an older one (say from hours ago), or none, waits for the run.
    fn list_with(
        &self,
        now: Instant,
        ask: impl FnOnce() -> Option<Result<String>>,
    ) -> Result<Vec<Monitor>> {
        if let Some(kept) = self.kept(now, FRESH) {
            return kept;
        }
        let _asking = match self.asking.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::WouldBlock) => {
                if let Some(kept) = self.kept(now, FRESH + ASK_LIMIT) {
                    return kept;
                }
                let g = self.asking.lock().unwrap();
                if let Some(kept) = self.kept(now, FRESH) {
                    return kept;
                }
                g
            }
            Err(std::sync::TryLockError::Poisoned(e)) => panic!("{e}"),
        };
        let was_failing = self.last.lock().unwrap().as_ref().is_some_and(|l| l.failed);
        let (monitors, failed) = match ask() {
            None => (Ok(Vec::new()), false),
            Some(Err(e)) => {
                if !was_failing {
                    crate::hlog!("pyrovision: no KDE monitor list: {}", e.full());
                }
                (Ok(Vec::new()), true)
            }
            Some(Ok(s)) => match serde_json::from_str::<Value>(&s) {
                Ok(v) => (Ok(parse_kscreen(&v)), false),
                Err(e) => (
                    Err(Error::internal(
                        "Pyrovision Host can't read KDE's monitor list. Update Pyrovision.",
                    )
                    .with_detail(format_args!("kscreen-doctor -j: {e}"))),
                    false,
                ),
            },
        };
        *self.last.lock().unwrap() = Some(Listed {
            at: now,
            monitors: monitors.clone(),
            failed,
        });
        monitors
    }
}

impl Outputs for KdeOutputs {
    fn list(&self) -> Result<Vec<Monitor>> {
        self.list_with(Instant::now(), kscreen_json)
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
        DeskOnly.makes_screen()
    }
}

/// The lit monitors in a `kscreen-doctor -j` reply: connected and enabled ones. Size and
/// refresh are the current mode's (pixels, Hz); the position is KDE's layout position.
/// libkscreen's JSON has no EDID, so make, model and serial stay empty (the Host then tells
/// monitors apart by connector).
pub fn parse_kscreen(v: &Value) -> Vec<Monitor> {
    v["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["connected"].as_bool() == Some(true) && o["enabled"].as_bool() == Some(true))
        .filter_map(|o| {
            let connector = o["name"].as_str().filter(|n| !n.is_empty())?.to_string();
            let mode = o["modes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|m| !o["currentModeId"].is_null() && m["id"] == o["currentModeId"]);
            let dim = |k: &str| {
                mode.and_then(|m| m["size"][k].as_u64())
                    .or_else(|| o["size"][k].as_u64())
                    .unwrap_or(0) as u32
            };
            let refresh = mode.and_then(|m| m["refreshRate"].as_f64()).unwrap_or(0.0);
            Some(Monitor {
                make: String::new(),
                model: String::new(),
                serial: String::new(),
                width: dim("width"),
                height: dim("height"),
                refresh: (refresh * 1000.0).round() / 1000.0,
                x: o["pos"]["x"].as_i64().unwrap_or(0) as i32,
                y: o["pos"]["y"].as_i64().unwrap_or(0) as i32,
                is_virtual: connector == SCREEN_NAME,
                engine_name: None,
                dpms_off: false,
                focused: false,
                active_workspace: String::new(),
                connector,
            })
        })
        .collect()
}

const NO_STAY_AWAKE: &str = "Pyrovision Host can't keep KDE awake for the stream.";

/// KDE power: the screens on with `kscreen-doctor --dpms on`, and for a stream PowerDevil's
/// "no suspend, no screen change" and the screen saver's inhibits ([`stay_awake::take`]),
/// held on the Host's own bus connection. A Host that quits or crashes closes it, and the
/// desktop drops them. The engine's hook runs its own holder; the two do not share state.
#[derive(Default)]
pub struct KdePower {
    held: Mutex<Option<(Connection, stay_awake::Held)>>,
}

impl Power for KdePower {
    fn wake_displays(&self) -> Result<()> {
        if !have("kscreen-doctor") {
            return Ok(());
        }
        stay_awake::kde_screens_on()
    }

    fn begin_stream(&self) -> Result<()> {
        let mut held = self.held.lock().unwrap();
        if held.is_some() {
            return Ok(());
        }
        let conn = Connection::session().map_err(|e| {
            Error::internal(NO_STAY_AWAKE).with_detail(format_args!("session bus: {e}"))
        })?;
        let h = stay_awake::take(&conn, desktop::Desktop::Kde);
        if h.is_empty() {
            return Err(Error::internal(NO_STAY_AWAKE)
                .with_detail("PowerDevil and the screen saver refused the inhibit"));
        }
        *held = Some((conn, h));
        Ok(())
    }

    fn end_stream(&self) -> Result<()> {
        if let Some((conn, h)) = self.held.lock().unwrap().take() {
            stay_awake::release(&conn, &h);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<Monitor> {
        let path = format!(
            "{}/tests/fixtures/kscreen/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).unwrap();
        parse_kscreen(&serde_json::from_str(&text).unwrap())
    }

    /// (connector, width, height, refresh, x, y)
    fn brief(ms: &[Monitor]) -> Vec<(&str, u32, u32, f64, i32, i32)> {
        ms.iter()
            .map(|m| (m.connector.as_str(), m.width, m.height, m.refresh, m.x, m.y))
            .collect()
    }

    #[test]
    fn plasma_6_3_replies() {
        assert_eq!(
            brief(&fixture("plasma-6.3-one")),
            [("Virtual-1", 1280, 800, 74.994, 0, 0)]
        );
        assert_eq!(
            brief(&fixture("plasma-6.3-two")),
            [
                ("Virtual-1", 1280, 800, 74.994, 0, 0),
                ("Virtual-2", 1280, 800, 74.994, 1280, 0)
            ]
        );
        // The turned-off monitor is left out; scale 1.5 keeps the mode's pixels
        assert_eq!(
            brief(&fixture("plasma-6.3-second-off-scaled")),
            [("Virtual-1", 1280, 800, 74.994, 0, 0)]
        );
    }

    #[test]
    fn plasma_6_8_replies() {
        assert_eq!(
            brief(&fixture("plasma-6.8-one")),
            [("Virtual-1", 1280, 800, 74.994, 0, 0)]
        );
        // KDE's order (the right one first) is kept; the Host sorts by position
        assert_eq!(
            brief(&fixture("plasma-6.8-two")),
            [
                ("Virtual-2", 1280, 800, 74.994, 1280, 0),
                ("Virtual-1", 1280, 800, 74.994, 0, 0)
            ]
        );
        assert_eq!(
            brief(&fixture("plasma-6.8-second-off-scaled")),
            [("Virtual-2", 1280, 800, 74.994, 1280, 0)]
        );
    }

    #[test]
    fn recorded_monitors_are_desk_monitors() {
        for name in [
            "plasma-6.3-one",
            "plasma-6.3-two",
            "plasma-6.8-one",
            "plasma-6.8-two",
        ] {
            for m in fixture(name) {
                // QEMU's "Virtual-N" connectors are the VM's real monitors
                assert!(!m.is_virtual && !m.dpms_off, "{name}: {m:?}");
                assert!(m.make.is_empty() && m.model.is_empty() && m.serial.is_empty());
                assert_eq!(m.engine_name, None);
            }
        }
    }

    #[test]
    fn list_without_an_answer_is_empty() {
        let two = std::fs::read_to_string(format!(
            "{}/tests/fixtures/kscreen/plasma-6.3-two.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let t0 = Instant::now();
        // Not installed: no monitors, and nothing else is asked (no hyprctl on KDE)
        let o = KdeOutputs::default();
        assert!(o.list_with(t0, || None).unwrap().is_empty());
        // Failed or killed by `timeout`: no monitors, not an error
        let o = KdeOutputs::default();
        let hung = || Some(Err(Error::not_found("kscreen-doctor timed out")));
        assert!(o.list_with(t0, hung).unwrap().is_empty());
        // ... and it is asked again once the empty list is old
        let later = t0 + FRESH;
        assert_eq!(
            o.list_with(later, || Some(Ok(two.clone()))).unwrap().len(),
            2
        );
        // A reply that isn't JSON is an error in the house voice, kept as a good one is
        let o = KdeOutputs::default();
        let e = o.list_with(t0, || Some(Ok("Qt: oops".into()))).unwrap_err();
        assert!(
            e.full().contains("can't read KDE's monitor list"),
            "{}",
            e.full()
        );
        let soon = t0 + FRESH - Duration::from_millis(1);
        let again = o
            .list_with(soon, || panic!("asked again within FRESH"))
            .unwrap_err();
        assert_eq!(again, e);
        assert_eq!(
            o.list_with(t0 + FRESH, || Some(Ok(two.clone())))
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn one_kscreen_doctor_at_a_time() {
        let one = std::fs::read_to_string(format!(
            "{}/tests/fixtures/kscreen/plasma-6.8-one.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let t0 = Instant::now();
        let o = KdeOutputs::default();
        assert_eq!(o.list_with(t0, || Some(Ok(one.clone()))).unwrap().len(), 1);
        // Once it is old, a caller that comes while kscreen-doctor runs gets the last list at
        // once, and the list isn't locked while it runs
        let later = t0 + FRESH;
        let m = o
            .list_with(later, || {
                let meanwhile = o
                    .list_with(later, || panic!("a second kscreen-doctor"))
                    .unwrap();
                assert_eq!(meanwhile.len(), 1);
                None
            })
            .unwrap();
        assert!(m.is_empty());
    }

    #[test]
    fn a_stale_list_waits_for_the_run() {
        use std::sync::mpsc;
        let read = |f: &str| {
            std::fs::read_to_string(format!(
                "{}/tests/fixtures/kscreen/{f}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        let (one, two) = (read("plasma-6.8-one.json"), read("plasma-6.3-two.json"));
        let t0 = Instant::now();
        let o = KdeOutputs::default();
        assert_eq!(o.list_with(t0, || Some(Ok(one.clone()))).unwrap().len(), 1);
        // Just under FRESH + ASK_LIMIT old: a caller during a run still gets it at once
        let edge = t0 + FRESH + ASK_LIMIT - Duration::from_millis(1);
        let m = o
            .list_with(edge, || {
                let meanwhile = o.list_with(edge, || panic!("a second kscreen-doctor"));
                assert_eq!(meanwhile.unwrap().len(), 1);
                Some(Ok(two.clone()))
            })
            .unwrap();
        assert_eq!(m.len(), 2);
        // An hour later the kept list (taken at `edge`) is stale: a caller that comes while
        // kscreen-doctor runs waits for its answer instead of getting the old one
        let o = KdeOutputs::default();
        assert_eq!(o.list_with(t0, || Some(Ok(one.clone()))).unwrap().len(), 1);
        let hour = t0 + Duration::from_secs(3600);
        let (running_tx, running) = mpsc::channel();
        let (go_tx, go) = mpsc::channel::<()>();
        let (got_tx, got) = mpsc::channel();
        let o = &o;
        // `move`: on a failed assert the go channel drops, so the run ends and the test fails
        // instead of hanging
        std::thread::scope(move |s| {
            s.spawn(move || {
                o.list_with(hour, || {
                    running_tx.send(()).unwrap();
                    go.recv().unwrap();
                    Some(Ok(two.clone()))
                })
            });
            running.recv().unwrap();
            s.spawn(move || {
                let m = o.list_with(hour, || panic!("a second kscreen-doctor"));
                got_tx.send(m.unwrap().len()).unwrap();
            });
            // It doesn't answer while the run goes on (the old list would come at once)
            assert_eq!(
                got.recv_timeout(Duration::from_millis(300)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            go_tx.send(()).unwrap();
            assert_eq!(got.recv_timeout(Duration::from_secs(10)), Ok(2));
        });
    }

    #[test]
    fn list_is_kept_for_a_few_seconds() {
        let one = std::fs::read_to_string(format!(
            "{}/tests/fixtures/kscreen/plasma-6.8-one.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let t0 = Instant::now();
        let o = KdeOutputs::default();
        assert_eq!(o.list_with(t0, || Some(Ok(one.clone()))).unwrap().len(), 1);
        // Within FRESH: the kept list, kscreen-doctor is not run
        let soon = t0 + FRESH - Duration::from_millis(1);
        let m = o
            .list_with(soon, || panic!("asked again within FRESH"))
            .unwrap();
        assert_eq!(brief(&m), [("Virtual-1", 1280, 800, 74.994, 0, 0)]);
        // After it: asked again
        assert!(o.list_with(t0 + FRESH, || None).unwrap().is_empty());
    }

    #[test]
    fn odd_replies() {
        use serde_json::json;
        assert!(parse_kscreen(&json!({})).is_empty());
        assert!(parse_kscreen(&json!({"outputs": "none"})).is_empty());
        let v = json!({"outputs": [
            // unplugged, though enabled in the saved layout
            {"name": "DP-2", "connected": false, "enabled": true, "currentModeId": "1",
             "modes": [{"id": "1", "size": {"width": 1920, "height": 1080}, "refreshRate": 60}]},
            // no name
            {"name": "", "connected": true, "enabled": true},
            // a current mode that is not in the list: the output's size, no refresh
            {"name": "HDMI-A-1", "connected": true, "enabled": true, "currentModeId": "9",
             "modes": [], "size": {"width": 3840, "height": 2160}, "pos": {"x": -3840, "y": 0}},
            // no current mode at all, and a mode without an id
            {"name": "DP-3", "connected": true, "enabled": true,
             "modes": [{"size": {"width": 640, "height": 480}, "refreshRate": 60}]}
        ]});
        assert_eq!(
            brief(&parse_kscreen(&v)),
            [
                ("HDMI-A-1", 3840, 2160, 0.0, -3840, 0),
                ("DP-3", 0, 0, 0.0, 0, 0)
            ]
        );
    }
}
