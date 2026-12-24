//! In-memory platform for tests and UI work (`PYROVISION_FAKE_PLATFORM=1`).
//! Nothing here touches the real desktop.

use super::*;
use crate::engine::CONTROL_ENV;
use crate::error::Error;
use crate::health::CheckState;
use std::sync::Mutex;

#[derive(Debug, Default)]
pub struct FakeState {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<Window>,
    /// What `list_with_own` says of the Host's own window (`None`: it can't tell).
    pub own_window_shown: Option<bool>,
    /// Times the windows were listed (`list` or `list_with_own`).
    pub window_lists: u32,
    /// Times the outputs were listed.
    pub output_lists: u32,
    pub stay_awake: bool,
    /// `Power::clear_leftover` calls (not in `log`).
    pub leftover_clears: u32,
    pub autostart: bool,
    pub firewall_open: bool,
    /// Times the slow Start at login state was read again (`Autostart::refresh`).
    pub autostart_refreshes: u32,
    /// `set_enabled(false)` leaves Start at login on and fails with this message (Windows: a
    /// logon task this account can't remove).
    pub autostart_off_refused: Option<String>,
    /// The closed firewall has nothing its fix may change (Windows: only the user's own
    /// blocking rules): the check has no command.
    pub firewall_no_fix: bool,
    /// The rules can't be read (Linux: firewalld's "server" polkit policy): a warning that
    /// keeps its fix, before and after it.
    pub firewall_unread: bool,
    /// How long the firewall check takes (Windows' PowerShell checks are slow): Health then
    /// takes at least this long.
    pub firewall_check_delay: Option<std::time::Duration>,
    /// Times the firewall was checked.
    pub firewall_checks: u32,
    /// The engine port the last firewall check was given.
    pub firewall_engine_port: Option<u16>,
    /// How long the firewall fix takes (Windows: the UAC prompt and the elevated script).
    pub firewall_fix_delay: Option<std::time::Duration>,
    /// What `Firewall::inputs` answers (Windows: the programs the rules are for).
    pub firewall_inputs: String,
    pub engine_active: bool,
    /// No engine service at all (`status().installed` false).
    pub engine_not_installed: bool,
    /// What `run_state` answers (the service manager's view; `None`: it can't tell).
    pub engine_run_state: Option<ServiceRunState>,
    /// What `read_log` (the engine's journal) and `read_host_log` answer.
    pub engine_log: Option<String>,
    pub host_log: Option<String>,
    /// What `read_display_helper_log` answers (Windows' display helper).
    pub display_helper_log: Option<String>,
    /// The engine restarts through its service without elevation (Linux's user unit), so
    /// the Host restarts it here rather than through its API.
    pub engine_unit_restarts: bool,
    /// The status check asks `run_state` first once the API stopped answering (Windows).
    pub engine_service_first: bool,
    /// Service control and the firewall's repair ask for UAC approval (Windows).
    pub engine_uac: bool,
    /// When set, `start` and `restart` fail with this message.
    pub engine_action_error: Option<String>,
    /// When set, `stop` fails with this message and the engine keeps running.
    pub engine_stop_error: Option<String>,
    /// The service manager gives no usable answer: `stopped_now` is `None`.
    pub engine_status_unknown: bool,
    /// Desktop settings a fix changed (`session_kept`); `put_back_session` puts each back
    /// (recorded), failing for the ids in `session_put_back_error`.
    pub session_kept: Vec<(&'static str, &'static str)>,
    pub session_put_back_error: Vec<&'static str>,
    /// The engine starts at login (its unit is enabled).
    pub engine_enabled: bool,
    /// Installed package versions (`package_versions`).
    pub packages: BTreeMap<String, String>,
    /// What `system_package` answers (a `.deb` or `.rpm` install).
    pub system_package: Option<crate::pkgver::SystemPackage>,
    /// What `driver_state` and `driver_ours` answer; not in it: unknown, not ours.
    pub drivers: std::collections::HashMap<super::admin::Driver, (DriverState, bool)>,
    /// An elevated driver change runs.
    pub driver_change: bool,
    /// What `control_file` answers (tests: the mock engine's). `None`: [`CONTROL_ENV`]'s.
    pub engine_control: Option<std::path::PathBuf>,
    /// Every program the Host asked to start, in order.
    pub spawns: Vec<LaunchSpec>,
    /// When set, `spawn` fails with this message (the command was not found).
    pub spawn_error: Option<String>,
    /// The engine makes the virtual display itself (Windows), see
    /// `Outputs::engine_makes_virtual`.
    pub engine_makes_virtual: bool,
    /// A desktop where the engine only streams a desk monitor (GNOME and KDE for now):
    /// `Outputs::makes_screen` and `Windows::manages_windows` are false.
    pub desk_only: bool,
    /// When set, `create_virtual` fails with this message.
    pub create_error: Option<String>,
    /// When set, `move_workspace` fails with this message.
    pub move_workspace_error: Option<String>,
    /// When set, `show_workspace` fails with this message.
    pub show_workspace_error: Option<String>,
    /// When set, `focus_window` fails with this message.
    pub focus_window_error: Option<String>,
    /// How many times `focus_window` was asked, refused or not.
    pub focus_window_calls: u32,
    /// How long `move_to_output` takes to return after the move (a slow move, for races).
    pub move_delay: Option<std::time::Duration>,
    /// When set, `warp_cursor` fails with this message.
    pub warp_error: Option<String>,
    /// The window with the keyboard focus (`focus_window` sets it), for `shown_windows`.
    pub focused_window: Option<String>,
    /// Workspaces moved to an output that doesn't show them yet: id -> connector.
    pub held: std::collections::HashMap<String, String>,
    /// Workspace names that differ from their id (a renamed or re-created one).
    pub workspace_names: std::collections::HashMap<String, String>,
    /// Windows `list` leaves out (no title), per workspace id: they count in
    /// `shown_workspace`.
    pub untitled_windows: std::collections::HashMap<String, u32>,
    /// The pointer, in layout coordinates. Like Hyprland, showing a workspace and focusing
    /// an output warp it to that output's centre.
    pub cursor: (i64, i64),
    /// `cursor_position` doesn't know where the pointer is.
    pub cursor_unknown: bool,
    /// The last full mode the screen was created or set with (scale and position too).
    pub screen_mode: Option<Mode>,
    /// `wake_displays` lights every physical monitor (DPMS on, and a mode for one at 0x0).
    /// Off: the monitors stay as they are (a wake that doesn't take).
    pub wake_lights: bool,
    /// Connectors a wake drops from the list for a while (a Deep-Sleep DP monitor
    /// reconnecting); `bring_back` returns them.
    pub wake_drops: Vec<String>,
    /// Monitors dropped by a wake, until `bring_back`.
    pub dropped: Vec<Monitor>,
    /// When set, `remove_virtual` fails with this message.
    pub remove_error: Option<String>,
    /// `remove_virtual` then focuses the window that had the focus, wherever it is, as
    /// Omarchy's `monitor.removed` handler does: its monitor shows its workspace.
    pub refocus_on_remove: bool,
    /// Workspaces Hyprland dropped (empty, shown nowhere): `restore` makes one again on the
    /// window's own monitor, as Hyprland does, not on the placement's.
    pub gone_workspaces: Vec<String>,
    /// Every mutating call, in order, for test assertions.
    pub log: Vec<String>,
    /// The desk/TV shortcut as registered (`screen_shortcut`), `None` when it isn't.
    pub shortcut: Option<ShortcutSpec>,
    /// When set, another binding has the shortcut's keys (its name).
    pub shortcut_taken: Option<String>,
    /// The shortcut and pointer calls, in order (kept apart from `log`).
    pub input_log: Vec<String>,
    /// The next window list is taken, then held back until the test releases it.
    pub held_window_list: Option<HeldList>,
    /// When set, listing windows fails with this message.
    pub list_windows_error: Option<String>,
    /// What `foreground_fullscreen` answers (pid 4242, on the engine's display).
    pub foreground_fullscreen: Option<String>,
    /// What `programs_started_since` answers (whatever the time).
    pub started_programs: Vec<RunningProgram>,
    /// Processes that have exited (`still_running` leaves them out).
    pub exited_pids: Vec<u32>,
    /// Steam reports a running game (`steam_game`: Steam's process, pid 999).
    pub steam_running: bool,
    /// Processes that aren't game-like (a browser): `game_like` leaves them out.
    pub not_game_like: Vec<u32>,
    /// What `fullscreen_game` answers.
    pub fullscreen_game: Option<crate::model::FullscreenGame>,
    /// Pages and folders handed to the desktop (`url <url>`, `folder <path>`), in order.
    pub opened: Vec<String>,
}

/// A window list the test holds back ([`FakeState::held_window_list`]).
#[derive(Debug)]
pub struct HeldList {
    /// Lists to let through first.
    pub skip: u32,
    /// Sent to once the list is taken.
    pub taken: tokio::sync::oneshot::Sender<()>,
    /// The list returns when this is sent to or dropped.
    pub release: std::sync::mpsc::Receiver<()>,
}

/// Called with `start`, `stop` or `restart` as that engine command begins, on the blocking
/// thread that runs it (a test can hold the command there).
pub type EngineHook = Box<dyn Fn(&str) + Send + Sync>;

/// The middle of an output, where Hyprland warps the pointer.
fn centre(st: &FakeState, connector: &str) -> Option<(i64, i64)> {
    st.monitors
        .iter()
        .find(|m| m.connector == connector)
        .map(|m| {
            (
                i64::from(m.x) + i64::from(m.width / 2),
                i64::from(m.y) + i64::from(m.height / 2),
            )
        })
}

#[derive(Clone)]
pub struct FakePlatform {
    pub state: Arc<Mutex<FakeState>>,
    pub on_engine_command: Arc<Mutex<Option<Arc<EngineHook>>>>,
}

/// A small JPEG (32×18 gradient) for fake thumbnails.
pub const FAKE_JPEG: &[u8] = include_bytes!("fake.jpg");

impl Default for FakePlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePlatform {
    /// Two monitors like the dev PC and a few windows.
    pub fn new() -> Self {
        let monitors = vec![
            Monitor {
                connector: "DP-1".into(),
                make: "LG Electronics".into(),
                model: "LG ULTRAGEAR".into(),
                serial: "521MXQPR8846".into(),
                width: 2560,
                height: 1440,
                refresh: 164.958,
                x: 2560,
                y: 0,
                focused: true,
                active_workspace: "1".into(),
                ..Default::default()
            },
            Monitor {
                connector: "DP-2".into(),
                make: "GIGA-BYTE TECHNOLOGY CO., LTD.".into(),
                model: "G32QC".into(),
                serial: "20380B006315".into(),
                width: 2560,
                height: 1440,
                refresh: 59.94,
                active_workspace: "2".into(),
                ..Default::default()
            },
        ];
        let win = |addr: &str, title: &str, app: &str, mon: &str, ws: &str| Window {
            id: format!("win:{addr}"),
            title: title.into(),
            app: app.into(),
            app_name: String::new(),
            monitor: mon.into(),
            workspace: ws.into(),
            pid: 1000,
            fullscreen: false,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            capture_handle: addr.into(),
        };
        let windows = vec![
            win("0x1001", "Steam Big Picture", "steam", "DP-1", "1"),
            win(
                "0x1002",
                "Star Wars Episode I: Racer",
                "steam_app_808910",
                "DP-1",
                "3",
            ),
            win("0x1003", "Firefox", "firefox", "DP-2", "2"),
            win("0x1004", "Terminal", "Alacritty", "DP-2", "1"),
        ];
        FakePlatform {
            state: Arc::new(Mutex::new(FakeState {
                monitors,
                windows,
                engine_active: true,
                ..Default::default()
            })),
            on_engine_command: Arc::new(Mutex::new(None)),
        }
    }

    /// Run the engine command hook (outside the state lock), then the configured error.
    fn engine_command(&self, what: &str) -> Result<()> {
        let hook = self.on_engine_command.lock().unwrap().clone();
        if let Some(h) = hook {
            h(what);
        }
        match self.state.lock().unwrap().engine_action_error.clone() {
            Some(e) if what != "stop" => Err(Error::internal(e)),
            _ => Ok(()),
        }
    }

    pub fn platform(&self) -> Platform {
        let me = Arc::new(self.clone());
        Platform {
            name: "fake",
            outputs: me.clone(),
            windows: me.clone(),
            launcher: me.clone(),
            thumbnails: me.clone(),
            power: me.clone(),
            engine: me.clone(),
            firewall: me.clone(),
            autostart: me.clone(),
            opener: me,
        }
    }

    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    fn record(&self, s: String) {
        self.state.lock().unwrap().log.push(s);
    }

    pub fn add_window(&self, w: Window) {
        self.state.lock().unwrap().windows.push(w);
    }

    /// Monitors a wake dropped come back (reconnected).
    pub fn bring_back(&self) {
        let mut st = self.state.lock().unwrap();
        let back = std::mem::take(&mut st.dropped);
        st.monitors.extend(back);
    }

    pub fn remove_window(&self, id: &str) {
        self.state.lock().unwrap().windows.retain(|w| w.id != id);
    }
}

impl Outputs for FakePlatform {
    fn list(&self) -> Result<Vec<Monitor>> {
        let mut st = self.state.lock().unwrap();
        st.output_lists += 1;
        Ok(st.monitors.clone())
    }

    fn create_virtual(&self, mode: Mode) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if st.monitors.iter().any(|m| m.connector == SCREEN_NAME) {
            return Ok(());
        }
        if let Some(e) = st.create_error.clone() {
            if st.engine_makes_virtual {
                return Err(Error::not_found(e)); // as on Windows
            }
            return Err(Error::internal(e));
        }
        st.log.push(format!(
            "create_virtual {}x{}@{}",
            mode.width, mode.height, mode.refresh
        ));
        st.screen_mode = Some(mode);
        // A new output shows a new empty workspace
        let ws = (100 + st.monitors.len()).to_string();
        st.monitors.push(Monitor {
            active_workspace: ws,
            connector: SCREEN_NAME.into(),
            make: "Pyrovision".into(),
            model: "Pyrovision display".into(),
            width: mode.width,
            height: mode.height,
            refresh: mode.refresh as f64,
            x: 5120,
            is_virtual: true,
            ..Default::default()
        });
        Ok(())
    }

    fn set_virtual_mode(&self, mode: Mode) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!(
            "set_virtual_mode {}x{}@{}",
            mode.width, mode.height, mode.refresh
        ));
        st.screen_mode = Some(mode);
        let m = st
            .monitors
            .iter_mut()
            .find(|m| m.connector == SCREEN_NAME)
            .ok_or_else(|| Error::not_found("No device display"))?;
        m.width = mode.width;
        m.height = mode.height;
        m.refresh = mode.refresh as f64;
        Ok(())
    }

    fn virtual_ready(&self) -> bool {
        let st = self.state.lock().unwrap();
        st.create_error.is_none() || st.monitors.iter().any(|m| m.connector == SCREEN_NAME)
    }
    fn engine_makes_virtual(&self) -> bool {
        self.state.lock().unwrap().engine_makes_virtual
    }

    fn makes_screen(&self) -> bool {
        !self.state.lock().unwrap().desk_only
    }

    fn remove_virtual(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.remove_error.clone() {
            return Err(Error::internal(e));
        }
        st.log.push("remove_virtual".into());
        st.monitors.retain(|m| m.connector != SCREEN_NAME);
        let held = st
            .focused_window
            .as_ref()
            .and_then(|f| st.windows.iter().find(|w| &w.id == f))
            .map(|w| (w.monitor.clone(), w.workspace.clone()));
        if let Some((on, ws)) = held.filter(|_| st.refocus_on_remove) {
            st.log.push(format!("refocused on {on} {ws}"));
            for m in st.monitors.iter_mut() {
                m.focused = m.connector == on;
                if m.connector == on {
                    m.active_workspace = ws.clone();
                }
            }
        }
        Ok(())
    }
}

impl super::Windows for FakePlatform {
    fn manages_windows(&self) -> bool {
        !self.state.lock().unwrap().desk_only
    }

    fn list(&self) -> Result<Vec<Window>> {
        Ok(self.list_with_own()?.0)
    }

    fn list_with_own(&self) -> Result<(Vec<Window>, Option<bool>)> {
        let mut st = self.state.lock().unwrap();
        st.window_lists += 1;
        if let Some(e) = st.list_windows_error.clone() {
            return Err(Error::internal(e));
        }
        let list = (st.windows.clone(), st.own_window_shown);
        match st.held_window_list.take() {
            Some(mut held) if held.skip > 0 => {
                held.skip -= 1;
                st.held_window_list = Some(held);
            }
            Some(held) => {
                drop(st);
                let _ = held.taken.send(());
                let _ = held.release.recv();
            }
            None => {}
        }
        Ok(list)
    }

    fn move_to_output(&self, window_id: &str, connector: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if !st.monitors.iter().any(|m| m.connector == connector) {
            return Err(Error::not_found(format!("No output {connector}")));
        }
        st.log.push(format!("move {window_id} {connector}"));
        let w = st
            .windows
            .iter_mut()
            .find(|w| w.id == window_id)
            .ok_or_else(|| Error::not_found("No such window"))?;
        w.monitor = connector.into();
        w.workspace = format!("{connector}-ws");
        // Logged and moved, then slow to return (as a move that waits on the compositor)
        if let Some(d) = st.move_delay {
            drop(st);
            std::thread::sleep(d);
        }
        Ok(())
    }

    fn wait_for_screen_panels(&self, connector: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!("wait_panels {connector}"));
        Ok(())
    }

    fn set_fullscreen(&self, window_id: &str, on: bool) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!("fullscreen {window_id} {on}"));
        let w = st
            .windows
            .iter_mut()
            .find(|w| w.id == window_id)
            .ok_or_else(|| Error::not_found("No such window"))?;
        w.fullscreen = on;
        Ok(())
    }

    fn restore(&self, window_id: &str, placement: &Placement) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log
            .push(format!("restore {window_id} {}", placement.monitor));
        let gone = st.gone_workspaces.contains(&placement.workspace);
        if let Some(w) = st.windows.iter_mut().find(|w| w.id == window_id) {
            if !gone {
                w.monitor = placement.monitor.clone();
            }
            w.workspace = placement.workspace.clone();
            w.fullscreen = placement.fullscreen;
        }
        Ok(())
    }

    fn close(&self, window_id: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!("close {window_id}"));
        // The fake app agrees to close
        st.windows.retain(|w| w.id != window_id);
        Ok(())
    }

    /// Like Hyprland 0.56: the workspace's windows go with it and the output it leaves
    /// shows another (new) workspace, but the target keeps showing its own until
    /// `show_workspace` (the moved one is held there, hidden).
    fn move_workspace(&self, workspace: &str, connector: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.move_workspace_error.clone() {
            return Err(Error::internal(e));
        }
        if !st.monitors.iter().any(|m| m.connector == connector) {
            return Err(Error::not_found(format!("No output {connector}")));
        }
        st.log
            .push(format!("move_workspace {workspace} {connector}"));
        let from = st
            .monitors
            .iter()
            .find(|m| m.active_workspace == workspace)
            .map(|m| m.connector.clone());
        if from.as_deref() == Some(connector) {
            return Ok(());
        }
        let next = (200 + st.log.len()).to_string();
        for m in st.monitors.iter_mut() {
            if Some(&m.connector) == from.as_ref() {
                m.active_workspace = next.clone();
            }
        }
        for w in st.windows.iter_mut() {
            if w.workspace == workspace {
                w.monitor = connector.to_string();
            }
        }
        st.held.insert(workspace.to_string(), connector.to_string());
        Ok(())
    }

    /// Like the Linux one: nothing (and no log line) when an output already shows it;
    /// else the output holding it switches to it and takes the focus.
    fn show_workspace(&self, workspace: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.show_workspace_error.clone() {
            return Err(Error::internal(e));
        }
        if st.monitors.iter().any(|m| m.active_workspace == workspace) {
            return Ok(());
        }
        st.log.push(format!("show {workspace}"));
        let Some(at) = st.held.get(workspace).cloned() else {
            return Ok(());
        };
        for m in st.monitors.iter_mut() {
            m.focused = m.connector == at;
            if m.connector == at {
                m.active_workspace = workspace.to_string();
            }
        }
        // Hyprland warps the pointer to the output it focuses
        if let Some(c) = centre(&st, &at) {
            st.cursor = c;
        }
        Ok(())
    }

    /// The pointer warps there too, as Hyprland's `focusmonitor` does.
    fn focus_output(&self, connector: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!("focus {connector}"));
        for m in st.monitors.iter_mut() {
            m.focused = m.connector == connector;
        }
        // A focused window elsewhere loses the focus to one the output shows, if any (none
        // focused stays so)
        let shown = st
            .monitors
            .iter()
            .find(|m| m.connector == connector)
            .map(|m| (m.active_workspace.clone(), format!("{connector}-ws")));
        if let Some((ws, moved)) = shown {
            let kept = st.focused_window.as_ref().is_none_or(|f| {
                st.windows.iter().any(|w| {
                    &w.id == f
                        && w.monitor == connector
                        && (w.workspace == ws || w.workspace == moved)
                })
            });
            if !kept {
                st.focused_window = st
                    .windows
                    .iter()
                    .find(|w| w.monitor == connector && (w.workspace == ws || w.workspace == moved))
                    .map(|w| w.id.clone());
            }
        }
        if let Some(c) = centre(&st, connector) {
            st.cursor = c;
        }
        Ok(())
    }

    /// Its output gets the focus too, as Hyprland's focus of a window does.
    fn focus_window(&self, window_id: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.focus_window_calls += 1;
        if let Some(e) = st.focus_window_error.clone() {
            return Err(Error::internal(e));
        }
        st.log.push(format!("focus-window {window_id}"));
        let Some(on) = st
            .windows
            .iter()
            .find(|w| w.id == window_id)
            .map(|w| w.monitor.clone())
        else {
            return Err(Error::not_found("No such window"));
        };
        st.focused_window = Some(window_id.to_string());
        for m in st.monitors.iter_mut() {
            m.focused = m.connector == on;
        }
        Ok(())
    }

    /// A window `move_to_output` put on the output (workspace `<connector>-ws`) counts as on
    /// the workspace it shows.
    fn shown_windows(&self, connector: &str) -> Result<(Vec<Window>, Option<String>)> {
        let st = self.state.lock().unwrap();
        let Some(m) = st.monitors.iter().find(|m| m.connector == connector) else {
            return Ok((Vec::new(), st.focused_window.clone()));
        };
        let moved = format!("{connector}-ws");
        let on = st
            .windows
            .iter()
            .filter(|w| {
                w.monitor == connector
                    && (w.workspace == m.active_workspace || w.workspace == moved)
            })
            .cloned()
            .collect();
        Ok((on, st.focused_window.clone()))
    }

    fn warp_cursor(&self, connector: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.warp_error.clone() {
            return Err(Error::internal(e));
        }
        st.log.push(format!("warp {connector}"));
        if let Some(c) = centre(&st, connector) {
            st.cursor = c;
        }
        Ok(())
    }

    fn cursor_position(&self) -> Result<Option<(i64, i64)>> {
        let st = self.state.lock().unwrap();
        Ok((!st.cursor_unknown).then_some(st.cursor))
    }

    fn move_cursor(&self, x: i64, y: i64) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push(format!("move_cursor {x} {y}"));
        st.cursor = (x, y);
        Ok(())
    }

    fn shown_workspace(&self, connector: &str) -> Result<Option<ShownWorkspace>> {
        let st = self.state.lock().unwrap();
        Ok(st
            .monitors
            .iter()
            .find(|m| m.connector == connector && !m.active_workspace.is_empty())
            .map(|m| {
                let id = m.active_workspace.clone();
                let titled = st.windows.iter().filter(|w| w.workspace == id).count() as u32;
                ShownWorkspace {
                    name: st.workspace_names.get(&id).cloned().unwrap_or(id.clone()),
                    windows: titled + st.untitled_windows.get(&id).copied().unwrap_or(0),
                    id,
                }
            }))
    }

    fn screen_shortcut(&self, spec: &ShortcutSpec) -> Result<ShortcutState> {
        let mut st = self.state.lock().unwrap();
        let keys = "Super+Ctrl+Escape".to_string();
        if let Some(by) = st.shortcut_taken.clone() {
            return Ok(ShortcutState::Taken { keys, by });
        }
        if st.shortcut.is_none() {
            st.input_log.push(format!(
                "shortcut on {}{}",
                spec.desk,
                if spec.exclusive { " exclusive" } else { "" }
            ));
        }
        st.shortcut = Some(spec.clone());
        Ok(ShortcutState::Active { keys })
    }

    fn remove_screen_shortcut(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if st.shortcut.take().is_some() {
            st.input_log.push("shortcut off".into());
        }
        Ok(())
    }

    /// Full screen there, or covering it (a borderless game).
    fn program_on_output(&self, connector: &str) -> Result<bool> {
        let st = self.state.lock().unwrap();
        if let Some(e) = st.list_windows_error.clone() {
            return Err(Error::internal(e));
        }
        let Some(m) = st.monitors.iter().find(|m| m.connector == connector) else {
            return Ok(false);
        };
        Ok(st.windows.iter().any(|w| {
            w.monitor == connector
                && (w.fullscreen || (w.width + 2 >= m.width && w.height + 2 >= m.height))
        }))
    }

    fn foreground_fullscreen(&self) -> Option<(RunningProgram, bool)> {
        let st = self.state.lock().unwrap();
        if st.exited_pids.contains(&4242) {
            return None;
        }
        st.foreground_fullscreen.clone().map(|name| {
            (
                RunningProgram {
                    pid: 4242,
                    name,
                    started: None,
                },
                true,
            )
        })
    }

    fn programs_started_since(&self, _since: std::time::SystemTime) -> Result<Vec<RunningProgram>> {
        Ok(self.state.lock().unwrap().started_programs.clone())
    }

    fn game_like(&self, candidates: &[RunningProgram]) -> Vec<RunningProgram> {
        let st = self.state.lock().unwrap();
        candidates
            .iter()
            .filter(|p| {
                !st.not_game_like.contains(&p.pid)
                    && !st.exited_pids.contains(&p.pid)
                    && !super::is_non_game_exe(&p.name)
            })
            .cloned()
            .collect()
    }

    fn still_running(&self, progs: &[RunningProgram]) -> Vec<RunningProgram> {
        let st = self.state.lock().unwrap();
        progs
            .iter()
            .filter(|p| !st.exited_pids.contains(&p.pid))
            .cloned()
            .collect()
    }

    fn steam_game(&self) -> Option<RunningProgram> {
        let st = self.state.lock().unwrap();
        (st.steam_running && !st.exited_pids.contains(&999)).then(|| RunningProgram {
            pid: 999,
            name: "A Steam game".into(),
            started: None,
        })
    }

    fn fullscreen_game(&self) -> Option<crate::model::FullscreenGame> {
        self.state.lock().unwrap().fullscreen_game.clone()
    }

    fn move_pointer(&self, to: PointerSide, desk: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .input_log
            .push(format!("pointer {} {desk}", to.as_str()));
        Ok(())
    }
}

impl FakePlatform {
    /// The user presses the registered shortcut: under Windows' exclusive layout it asks to
    /// stop (and the user says yes), else the pointer toggles. False when none is registered.
    pub fn press_shortcut(&self) -> bool {
        let spec = self.state.lock().unwrap().shortcut.clone();
        let Some(spec) = spec else {
            return false;
        };
        match (spec.exclusive, spec.on_stop) {
            (true, Some(stop)) => {
                self.state
                    .lock()
                    .unwrap()
                    .input_log
                    .push("shortcut asks to stop: yes".into());
                stop();
            }
            _ => {
                let _ = super::Windows::move_pointer(self, PointerSide::Toggle, &spec.desk);
            }
        }
        true
    }
}

impl Launcher for FakePlatform {
    fn spawn(&self, spec: &LaunchSpec) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.spawn_error.clone() {
            return Err(Error::internal(e));
        }
        st.log.push(format!("spawn {}", spec.argv.join(" ")));
        st.spawns.push(spec.clone());
        Ok(())
    }
}

impl Thumbnails for FakePlatform {
    fn output(&self, monitor: &Monitor, _max_width: u32) -> Result<Vec<u8>> {
        let st = self.state.lock().unwrap();
        if st.monitors.iter().any(|m| m.connector == monitor.connector) {
            Ok(FAKE_JPEG.to_vec())
        } else {
            Err(Error::not_found("No such output"))
        }
    }

    fn window(&self, window: &Window, _max_width: u32) -> Result<Vec<u8>> {
        let st = self.state.lock().unwrap();
        if st.windows.iter().any(|w| w.id == window.id) {
            Ok(FAKE_JPEG.to_vec())
        } else {
            Err(Error::not_found("No such window"))
        }
    }
}

impl Power for FakePlatform {
    fn wake_displays(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.log.push("wake".into());
        if st.wake_lights {
            for m in st.monitors.iter_mut().filter(|m| !m.is_virtual) {
                m.dpms_off = false;
                if m.width == 0 || m.height == 0 {
                    (m.width, m.height) = (2560, 1440);
                }
            }
        }
        let drops = std::mem::take(&mut st.wake_drops);
        let (gone, kept): (Vec<Monitor>, Vec<Monitor>) = std::mem::take(&mut st.monitors)
            .into_iter()
            .partition(|m| drops.contains(&m.connector));
        st.monitors = kept;
        st.dropped.extend(gone);
        Ok(())
    }

    fn begin_stream(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.stay_awake = true;
        st.log.push("stay_awake".into());
        Ok(())
    }

    fn end_stream(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.stay_awake = false;
        st.log.push("allow_idle".into());
        Ok(())
    }

    fn clear_leftover(&self) -> Result<()> {
        self.state.lock().unwrap().leftover_clears += 1;
        Ok(())
    }
}

impl EngineService for FakePlatform {
    fn status(&self) -> ServiceStatus {
        let st = self.state.lock().unwrap();
        ServiceStatus {
            name: "fake-engine".into(),
            installed: !st.engine_not_installed,
            active: st.engine_active && !st.engine_not_installed,
        }
    }

    fn run_state(&self) -> Option<ServiceRunState> {
        self.state.lock().unwrap().engine_run_state.clone()
    }

    fn stopped_now(&self) -> Option<bool> {
        let st = self.state.lock().unwrap();
        if st.engine_status_unknown {
            return None;
        }
        if st.engine_not_installed {
            return Some(true);
        }
        Some(match &st.engine_run_state {
            Some(r) => r.phase == ServicePhase::Stopped,
            None => !st.engine_active,
        })
    }

    fn start(&self) -> Result<()> {
        self.engine_command("start")?;
        self.state.lock().unwrap().engine_active = true;
        self.record("engine start".into());
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.engine_command("stop")?;
        if let Some(e) = self.state.lock().unwrap().engine_stop_error.clone() {
            return Err(Error::internal(e));
        }
        self.state.lock().unwrap().engine_active = false;
        self.record("engine stop".into());
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        self.engine_command("restart")?;
        self.record("engine restart".into());
        Ok(())
    }

    fn restart_without_elevation(&self) -> bool {
        self.state.lock().unwrap().engine_unit_restarts
    }

    fn driver_state(&self, driver: super::admin::Driver) -> DriverState {
        let st = self.state.lock().unwrap();
        st.drivers
            .get(&driver)
            .map_or(DriverState::Unknown, |d| d.0)
    }

    fn driver_ours(&self, driver: super::admin::Driver) -> bool {
        let st = self.state.lock().unwrap();
        st.drivers.get(&driver).is_some_and(|d| d.1)
    }

    fn driver_change_running(&self) -> bool {
        self.state.lock().unwrap().driver_change
    }

    fn ask_service_first(&self) -> bool {
        self.state.lock().unwrap().engine_service_first
    }

    fn control_raises_uac(&self) -> bool {
        self.state.lock().unwrap().engine_uac
    }

    fn read_log(&self) -> Option<String> {
        self.state.lock().unwrap().engine_log.clone()
    }

    fn read_host_log(&self) -> Option<String> {
        self.state.lock().unwrap().host_log.clone()
    }

    fn read_display_helper_log(&self) -> Option<String> {
        self.state.lock().unwrap().display_helper_log.clone()
    }

    fn enabled(&self) -> Result<bool> {
        Ok(self.state.lock().unwrap().engine_enabled)
    }

    fn set_enabled(&self, on: bool) -> Result<()> {
        // The hook only (tests hold it to keep the switch in flight), never the action error
        let hook = self.on_engine_command.lock().unwrap().clone();
        if let Some(h) = hook {
            h(if on { "enable" } else { "disable" });
        }
        self.state.lock().unwrap().engine_enabled = on;
        self.record(format!("engine enabled {on}"));
        Ok(())
    }

    fn package_versions(&self) -> BTreeMap<String, String> {
        self.state.lock().unwrap().packages.clone()
    }

    fn system_package(&self) -> Option<crate::pkgver::SystemPackage> {
        self.state.lock().unwrap().system_package.clone()
    }

    fn platform_checks(&self) -> Vec<HealthCheck> {
        vec![HealthCheck::new(
            "package",
            "Engine package (fake)",
            CheckState::Ok,
            "Fake platform",
        )]
    }

    fn fix(&self, check_id: &str) -> Result<()> {
        self.record(format!("fix {check_id}"));
        Ok(())
    }

    fn session_kept(&self) -> Vec<(&'static str, &'static str)> {
        self.state.lock().unwrap().session_kept.clone()
    }

    fn put_back_session(&self) -> Result<Vec<(&'static str, Result<()>)>> {
        let (kept, fail) = {
            let mut st = self.state.lock().unwrap();
            (
                std::mem::take(&mut st.session_kept),
                st.session_put_back_error.clone(),
            )
        };
        Ok(kept
            .into_iter()
            .map(|(id, _)| {
                self.record(format!("put back {id}"));
                let r = match fail.contains(&id) {
                    true => Err(Error::internal("gsettings failed")),
                    false => Ok(()),
                };
                (id, r)
            })
            .collect())
    }

    fn control_file(&self) -> Option<std::path::PathBuf> {
        let set = self.state.lock().unwrap().engine_control.clone();
        set.or_else(|| {
            std::env::var_os(CONTROL_ENV)
                .filter(|p| !p.to_string_lossy().trim().is_empty())
                .map(Into::into)
        })
    }
}

impl Firewall for FakePlatform {
    fn check(&self, rules: &[PortRule], engine_port: Option<u16>) -> FirewallReport {
        let delay = {
            let mut st = self.state.lock().unwrap();
            st.firewall_checks += 1;
            st.firewall_engine_port = engine_port;
            st.firewall_check_delay
        };
        if let Some(d) = delay {
            std::thread::sleep(d);
        }
        let no_fix = self.state.lock().unwrap().firewall_no_fix;
        if self.state.lock().unwrap().firewall_unread {
            FirewallReport {
                ok: true,
                detail: "Fake firewall hides its rules".into(),
                missing: rules.to_vec(),
                fix_command: Some("fake-firewall allow".into()),
                warning: true,
                blocks_all: false,
            }
        } else if self.state.lock().unwrap().firewall_open {
            FirewallReport {
                ok: true,
                detail: "All ports open to the LAN".into(),
                missing: vec![],
                fix_command: None,
                warning: false,
                blocks_all: false,
            }
        } else {
            FirewallReport {
                ok: false,
                detail: "Fake firewall blocks everything".into(),
                missing: rules.to_vec(),
                fix_command: (!no_fix).then(|| "fake-firewall allow".into()),
                warning: false,
                blocks_all: false,
            }
        }
    }

    fn fix(&self, _report: &FirewallReport) -> Result<()> {
        let delay = self.state.lock().unwrap().firewall_fix_delay;
        if let Some(d) = delay {
            std::thread::sleep(d);
        }
        self.state.lock().unwrap().firewall_open = true;
        self.record("firewall fix".into());
        Ok(())
    }

    fn inputs(&self) -> String {
        self.state.lock().unwrap().firewall_inputs.clone()
    }
}

impl Opener for FakePlatform {
    fn open_url(&self, url: &str) -> Result<()> {
        self.state.lock().unwrap().opened.push(format!("url {url}"));
        Ok(())
    }

    fn open_folder(&self, path: &std::path::Path) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .opened
            .push(format!("folder {}", path.display()));
        Ok(())
    }
}

impl Autostart for FakePlatform {
    fn enabled(&self) -> Result<bool> {
        Ok(self.state.lock().unwrap().autostart)
    }

    fn refresh(&self) {
        self.state.lock().unwrap().autostart_refreshes += 1;
    }

    fn set_enabled(&self, on: bool) -> Result<()> {
        if !on {
            if let Some(m) = self.state.lock().unwrap().autostart_off_refused.clone() {
                return Err(Error::conflict(m));
            }
        }
        self.state.lock().unwrap().autostart = on;
        self.record(format!("autostart {on}"));
        Ok(())
    }
}
