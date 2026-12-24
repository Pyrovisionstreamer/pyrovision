//! `linux-headless`: the platform of `pyrovision-headless serve` (host/app/headless), a Host on
//! a PC with no desktop session next to an engine it doesn't manage (a container,
//! docs/design/engine-container.md). Built only by that program, never by [`Platform::detect`].
//!
//! - Outputs: one display, "Desktop", the screen the engine already captures
//!   ([`Outputs::fixed_capture`]): the Host makes no screen, never switches the engine's, and
//!   moves no windows. Its size comes from [`SCREEN_ENV`] when set (0 otherwise). Windows and
//!   thumbnails are empty.
//! - Starting apps is refused; waking the screens and keeping them awake for a stream are
//!   done at once (a server has none to keep awake); Start at login and the opener do
//!   nothing (the container or the unit starts the program); the firewall isn't checked.
//! - HACK-1 [`ExternalEngine`]: the engine is found through its control file
//!   ([`crate::engine::CONTROL_ENV`]); it counts as running while its API answers; start, stop
//!   and restart are refused, and Health offers no fix for it. Removed by a container engine
//!   service, later.

use super::*;
use crate::error::Error;
use crate::model::{Mode, Monitor, Placement, Window};
use std::path::PathBuf;
use std::time::Duration;

/// The platform's name (Settings, the diagnostics, the logs).
pub const NAME: &str = "linux-headless";

/// What a refused engine action says.
pub const MANAGED_OUTSIDE: &str = "The engine is managed outside Pyrovision.";

const NO_DESKTOP: &str = "This PC has no desktop for Pyrovision Host to use.";

/// The one display's connector, also in its id: never changes, so a TV's remembered tile
/// stays valid.
pub const SCREEN_CONNECTOR: &str = "screen";
/// The one display's model text (the tile's second line: "PC monitor · 1080p"). Also part of
/// the display's id (`names::edid_key`: "edid::PC monitor:@screen"): changing it drops the
/// stored rename and hidden flag, every device's screen choice naming it, and the TVs'
/// remembered tile. Keep it, also in a wording pass or when the screen's EDID is read later.
pub const SCREEN_MODEL: &str = "PC monitor";
/// The one display's name until the user renames it.
pub const DESKTOP_NAME: &str = "Desktop";
/// The screen's size for the TV's tile and frame rate: `1920x1080` or `1920x1080@60`
/// (optional; read by `pyrovision-headless`, see [`parse_screen`]).
pub const SCREEN_ENV: &str = "PYROVISION_SCREEN";

/// The size [`SCREEN_ENV`] gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSize {
    pub width: u32,
    pub height: u32,
    /// 0 when not given.
    pub refresh: f64,
}

/// `WIDTHxHEIGHT` or `WIDTHxHEIGHT@REFRESH` (refresh may have decimals: `@59.94`), each
/// side 1 to 16384, refresh 1 to 1000. Anything else: `None`.
pub fn parse_screen(text: &str) -> Option<ScreenSize> {
    let (size, refresh) = match text.trim().split_once('@') {
        Some((size, r)) => {
            let r: f64 = r.trim().parse().ok()?;
            // Also refuses NaN and infinity
            if !(1.0..=1000.0).contains(&r) {
                return None;
            }
            (size, r)
        }
        None => (text.trim(), 0.0),
    };
    let (w, h) = size.trim().split_once(['x', 'X'])?;
    let side = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=16384).contains(v))
    };
    Some(ScreenSize {
        width: side(w)?,
        height: side(h)?,
        refresh,
    })
}

/// The platform with an engine found through `engine`, its screen's size unknown.
pub fn platform(engine: ExternalEngine) -> Platform {
    platform_with_screen(engine, None)
}

/// [`platform`] with the screen's size when known ([`SCREEN_ENV`]).
pub fn platform_with_screen(engine: ExternalEngine, screen: Option<ScreenSize>) -> Platform {
    let none = Arc::new(NoDesktop { screen });
    Platform {
        name: NAME,
        outputs: none.clone(),
        windows: none.clone(),
        launcher: none.clone(),
        thumbnails: none.clone(),
        power: none.clone(),
        engine: Arc::new(engine),
        firewall: none.clone(),
        autostart: none.clone(),
        opener: none,
    }
}

/// Everything but the engine: one screen to list, nothing to change.
struct NoDesktop {
    screen: Option<ScreenSize>,
}

fn refused() -> Error {
    Error::conflict(NO_DESKTOP)
}

impl Outputs for NoDesktop {
    /// The screen the engine captures. Its id (`names::edid_key`) depends on none of the
    /// size fields, so it stays the same whatever [`SCREEN_ENV`] says.
    fn list(&self) -> Result<Vec<Monitor>> {
        let s = self.screen.unwrap_or(ScreenSize {
            width: 0,
            height: 0,
            refresh: 0.0,
        });
        Ok(vec![Monitor {
            connector: SCREEN_CONNECTOR.into(),
            make: String::new(),
            model: SCREEN_MODEL.into(),
            serial: String::new(),
            width: s.width,
            height: s.height,
            refresh: s.refresh,
            x: 0,
            y: 0,
            is_virtual: false,
            engine_name: None,
            dpms_off: false,
            focused: false,
            active_workspace: String::new(),
        }])
    }
    fn create_virtual(&self, _mode: Mode) -> Result<()> {
        Err(refused())
    }
    fn set_virtual_mode(&self, _mode: Mode) -> Result<()> {
        Err(refused())
    }
    // There is never one to remove
    fn remove_virtual(&self) -> Result<()> {
        Ok(())
    }
    fn makes_screen(&self) -> bool {
        false
    }
    fn fixed_capture(&self) -> bool {
        true
    }
    fn default_display_name(&self, _m: &Monitor) -> Option<String> {
        Some(DESKTOP_NAME.into())
    }
}

impl Windows for NoDesktop {
    fn list(&self) -> Result<Vec<Window>> {
        Ok(vec![])
    }
    fn move_to_output(&self, _window_id: &str, _connector: &str) -> Result<()> {
        Err(refused())
    }
    fn set_fullscreen(&self, _window_id: &str, _on: bool) -> Result<()> {
        Err(refused())
    }
    fn restore(&self, _window_id: &str, _placement: &Placement) -> Result<()> {
        Err(refused())
    }
    fn close(&self, _window_id: &str) -> Result<()> {
        Err(refused())
    }
    fn manages_windows(&self) -> bool {
        false
    }
}

impl Thumbnails for NoDesktop {
    fn output(&self, _monitor: &Monitor, _max_width: u32) -> Result<Vec<u8>> {
        Ok(vec![])
    }
    fn window(&self, _window: &Window, _max_width: u32) -> Result<Vec<u8>> {
        Ok(vec![])
    }
}

impl Launcher for NoDesktop {
    fn spawn(&self, _spec: &LaunchSpec) -> Result<()> {
        Err(refused())
    }
}

/// A server has no screen to wake or keep awake: done, so a stream start logs no error.
impl Power for NoDesktop {
    fn wake_displays(&self) -> Result<()> {
        Ok(())
    }
    fn begin_stream(&self) -> Result<()> {
        Ok(())
    }
    fn end_stream(&self) -> Result<()> {
        Ok(())
    }
}

impl Firewall for NoDesktop {
    fn check(&self, _rules: &[PortRule], _engine_port: Option<u16>) -> FirewallReport {
        FirewallReport {
            ok: true,
            detail: "Not checked on this PC.".into(),
            missing: vec![],
            fix_command: None,
            warning: true,
            blocks_all: false,
        }
    }
    fn fix(&self, _report: &FirewallReport) -> Result<()> {
        Err(refused())
    }
}

/// The container or the unit starts the program: always on, nothing to change.
impl Autostart for NoDesktop {
    fn enabled(&self) -> Result<bool> {
        Ok(true)
    }
    fn set_enabled(&self, _on: bool) -> Result<()> {
        Ok(())
    }
}

impl Opener for NoDesktop {
    fn open_url(&self, _url: &str) -> Result<()> {
        Ok(())
    }
    fn open_folder(&self, _path: &std::path::Path) -> Result<()> {
        Ok(())
    }
}

/// HACK-1: an engine the Host reads but never starts, stops or restarts (see the module docs).
pub struct ExternalEngine {
    control: Option<PathBuf>,
    scheme: &'static str,
}

impl ExternalEngine {
    /// The engine whose control file [`crate::engine::CONTROL_ENV`] names; `None` when it is
    /// unset or empty.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(crate::engine::CONTROL_ENV).filter(|p| !p.is_empty())?;
        Some(Self::at(path))
    }

    /// The engine whose control file is `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        ExternalEngine {
            control: Some(path.into()),
            scheme: "https",
        }
    }

    /// Its API over plain HTTP (tests: the mock engine has no certificate).
    pub fn plain_http(mut self) -> Self {
        self.scheme = "http";
        self
    }

    /// Whether anything answers a GET at the API's port (no key sent: our engine answers 401).
    /// Its own thread and runtime: the trait is blocking and its callers' context unknown.
    fn answers(&self) -> bool {
        let Some(path) = self.control.clone() else {
            return false;
        };
        let Some(port) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("port")?.as_u64())
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
        else {
            return false;
        };
        let url = format!("{}://127.0.0.1:{port}/api/pyrovision/identity", self.scheme);
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return false;
            };
            rt.block_on(async move {
                let Ok(http) = reqwest::Client::builder()
                    .danger_accept_invalid_certs(true)
                    .redirect(reqwest::redirect::Policy::none())
                    .no_proxy()
                    .connect_timeout(crate::engine::connect_timeout())
                    .timeout(Duration::from_secs(3))
                    .build()
                else {
                    return false;
                };
                http.get(url).send().await.is_ok()
            })
        })
        .join()
        .unwrap_or(false)
    }
}

impl EngineService for ExternalEngine {
    fn status(&self) -> ServiceStatus {
        ServiceStatus {
            name: "pyrovision-engine".into(),
            installed: true,
            active: self.answers(),
        }
    }
    fn start(&self) -> Result<()> {
        Err(Error::conflict(MANAGED_OUTSIDE))
    }
    fn stop(&self) -> Result<()> {
        Err(Error::conflict(MANAGED_OUTSIDE))
    }
    fn restart(&self) -> Result<()> {
        Err(Error::conflict(MANAGED_OUTSIDE))
    }
    fn read_log(&self) -> Option<String> {
        None
    }
    fn platform_checks(&self) -> Vec<HealthCheck> {
        vec![]
    }
    fn fix(&self, _check_id: &str) -> Result<()> {
        Err(Error::conflict(MANAGED_OUTSIDE))
    }
    fn control_file(&self) -> Option<PathBuf> {
        self.control.clone()
    }
    fn managed_outside(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_screen_to_list_and_the_engine_is_never_controlled() {
        let dir = std::env::temp_dir().join(format!("pv-headless-{}", crate::store::random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        // A port nothing listens on
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let control = dir.join(crate::engine::CONTROL_FILE);
        std::fs::write(&control, format!(r#"{{"key":"k","port":{port}}}"#)).unwrap();
        let p = platform(ExternalEngine::at(&control));
        assert_eq!(p.name, "linux-headless");
        let mons = p.outputs.list().unwrap();
        assert_eq!(mons.len(), 1, "{mons:?}");
        assert!(!mons[0].is_virtual && mons[0].engine_name.is_none());
        assert_eq!(
            (mons[0].width, mons[0].height, mons[0].refresh),
            (0, 0, 0.0)
        );
        assert!(p.windows.list_with_own().unwrap().0.is_empty());
        assert!(!p.outputs.engine_makes_virtual());
        assert!(p.outputs.fixed_capture() && !p.outputs.makes_screen());
        assert!(!p.windows.manages_windows());
        assert!(p.autostart.enabled().unwrap());
        // Nothing to wake or keep awake: a stream start logs no error
        p.power.wake_displays().unwrap();
        p.power.begin_stream().unwrap();
        p.power.end_stream().unwrap();
        let fw = p.firewall.check(&required_ports(47970), None);
        assert!(fw.ok && fw.fix_command.is_none());
        let s = p.engine.status();
        assert!(s.installed && !s.active);
        assert!(p.engine.managed_outside());
        assert_eq!(p.engine.control_file(), Some(control));
        for e in [p.engine.start(), p.engine.stop(), p.engine.restart()] {
            assert_eq!(e.unwrap_err().message, MANAGED_OUTSIDE);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_screen_size_parses_or_is_ignored() {
        let size = |w, h, r| {
            Some(ScreenSize {
                width: w,
                height: h,
                refresh: r,
            })
        };
        assert_eq!(parse_screen("1920x1080"), size(1920, 1080, 0.0));
        assert_eq!(parse_screen(" 3840x2160@60 "), size(3840, 2160, 60.0));
        assert_eq!(parse_screen("1920X1080@59.94"), size(1920, 1080, 59.94));
        assert_eq!(parse_screen("16384x1@1000"), size(16384, 1, 1000.0));
        for bad in [
            "",
            "1920",
            "1920x",
            "x1080",
            "0x1080",
            "1920x0",
            "16385x1080",
            "-1x1080",
            "1920x1080@",
            "1920x1080@0",
            "1920x1080@1001",
            "1920x1080@nan",
            "1920x1080@inf",
            "1920x1080@60@60",
            "1920*1080",
            "axb",
            "1920x1080x2",
        ] {
            assert_eq!(parse_screen(bad), None, "{bad:?}");
        }
    }

    /// A TV remembers the tile by its id: the same whatever the size, on every Host.
    #[test]
    fn the_screen_id_never_changes() {
        let control = std::env::temp_dir().join("pv-headless-never-read.json");
        let id = |screen| {
            let p = platform_with_screen(ExternalEngine::at(&control), screen);
            let mons = p.outputs.list().unwrap();
            crate::names::edid_key(&mons[0], &mons)
        };
        let fixed = "edid::PC monitor:@screen";
        assert_eq!(id(None), fixed);
        assert_eq!(id(parse_screen("1920x1080@60")), fixed);
        assert_eq!(id(parse_screen("3840x2160@59.94")), fixed);
        let m = &platform(ExternalEngine::at(&control))
            .outputs
            .list()
            .unwrap()[0];
        assert_eq!(crate::names::default_name(m), SCREEN_MODEL);
    }
}
