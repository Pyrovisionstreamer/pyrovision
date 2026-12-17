//! Hyprland: outputs and windows over its IPC (`hyprctl`), grim thumbnails.
//!
//! Hyprland 0.55+ uses the Lua config, so dispatches look like
//! `hyprctl dispatch 'hl.dsp.window.move({ monitor = "PYRO-1", window = "address:0x…" })'`.
//! Older versions get the classic syntax. `PYROVISION_HYPR_SYNTAX=lua|classic` overrides.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    Lua,
    Classic,
}

/// Hyprland switched to Lua config and dispatch in 0.55.
pub fn syntax_for_version(version: &str) -> Syntax {
    let mut parts = version.trim_start_matches('v').split('.');
    let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    if major > 0 || minor >= 55 {
        Syntax::Lua
    } else {
        Syntax::Classic
    }
}

#[derive(Default)]
pub struct Hyprland {
    syntax: OnceLock<Syntax>,
    /// Stream input devices pinned to the Pyrovision screen (`screen_shortcut`), unpinned
    /// by `remove_screen_shortcut`.
    pinned: std::sync::Mutex<Vec<String>>,
    /// Devices whose pinning failed (logged once each until it works).
    pin_failed: std::sync::Mutex<std::collections::HashSet<String>>,
    /// `wait_for_screen_panels` already ran for the current screen (reset when the Host
    /// makes or removes it), so a panel that never comes there costs one wait, not one each pick.
    panels_waited: std::sync::Mutex<bool>,
    /// Desktop entries, reloaded now and then (apps get installed).
    desktop: std::sync::Mutex<
        Option<(
            std::time::Instant,
            std::sync::Arc<crate::apps::DesktopIndex>,
        )>,
    >,
}

/// Directories holding desktop entries, the user's first.
pub(crate) fn desktop_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")));
    let mut dirs: Vec<PathBuf> = data_home.iter().map(|d| d.join("applications")).collect();
    if let Some(d) = &data_home {
        dirs.push(d.join("flatpak/exports/share/applications"));
    }
    let system =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(
        system
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("applications")),
    );
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs
}

fn load_desktop_index() -> crate::apps::DesktopIndex {
    let mut entries = Vec::new();
    for dir in desktop_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for f in files {
            let stem = f
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Ok(text) = std::fs::read_to_string(&f) {
                entries.push((stem, text));
            }
        }
    }
    crate::apps::DesktopIndex::from_entries_with_exec(entries)
}

/// Every process's parent -> children and name, from /proc (cheap: a few ms).
type ProcTable = (HashMap<u32, Vec<u32>>, HashMap<u32, String>);

fn read_proc_table() -> ProcTable {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut comms = HashMap::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return (children, comms);
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        // "pid (comm) S ppid ...": the name may hold spaces and brackets, so cut at the last ')'
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let comm = stat[open + 1..close].to_string();
        let ppid = stat[close + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse::<u32>().ok());
        if let Some(ppid) = ppid {
            children.entry(ppid).or_default().push(pid);
        }
        comms.insert(pid, comm);
    }
    (children, comms)
}

impl Hyprland {
    pub(super) fn syntax(&self) -> Syntax {
        *self.syntax.get_or_init(|| {
            match std::env::var("PYROVISION_HYPR_SYNTAX").as_deref() {
                Ok("lua") => return Syntax::Lua,
                Ok("classic") => return Syntax::Classic,
                _ => {}
            }
            run("hyprctl", &["-j", "version"])
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["version"].as_str().map(syntax_for_version))
                .unwrap_or(Syntax::Lua)
        })
    }

    fn desktop_index(&self) -> std::sync::Arc<crate::apps::DesktopIndex> {
        let mut slot = self.desktop.lock().unwrap();
        match &*slot {
            Some((at, idx)) if at.elapsed() < std::time::Duration::from_secs(300) => idx.clone(),
            _ => {
                let idx = std::sync::Arc::new(load_desktop_index());
                *slot = Some((std::time::Instant::now(), idx.clone()));
                idx
            }
        }
    }

    /// Fills `app_name`: the application's name, or for a terminal the tool running in it.
    fn name_windows(&self, windows: &mut [Window]) {
        let index = self.desktop_index();
        let mut proc_table: Option<ProcTable> = None;
        for w in windows.iter_mut() {
            let comm = std::fs::read_to_string(format!("/proc/{}/comm", w.pid)).unwrap_or_default();
            let tool = if crate::apps::is_terminal(comm.trim()) {
                let (children, comms) = proc_table.get_or_insert_with(read_proc_table);
                crate::apps::foreground_tool(w.pid, children, &|p| comms.get(&p).cloned())
            } else {
                None
            };
            w.app_name = crate::apps::friendly_name(&w.app, &w.title, &index, tool.as_deref());
        }
    }

    fn json(&self, what: &str) -> Result<Value> {
        let s = run("hyprctl", &["-j", what])?;
        serde_json::from_str(&s).map_err(|e| {
            Error::internal("Pyrovision Host can't read Hyprland's answer. Update Pyrovision.")
                .with_detail(format_args!("hyprctl {what}: {e}"))
        })
    }

    pub(super) fn dispatch(&self, args: &[&str]) -> Result<()> {
        let mut full = vec!["dispatch"];
        full.extend_from_slice(args);
        let out = run("hyprctl", &full)?;
        let out = out.trim();
        if out.is_empty() || out.eq_ignore_ascii_case("ok") {
            Ok(())
        } else {
            Err(Error::internal(format!("hyprctl dispatch: {out}")))
        }
    }

    fn address(window_id: &str) -> Result<&str> {
        window_id
            .strip_prefix("win:")
            .filter(|a| a.starts_with("0x") && a[2..].chars().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(|| Error::not_found(format!("Not a window id: {window_id}")))
    }

    fn monitor_workspace(&self, connector: &str) -> Result<i64> {
        let mons = self.json("monitors")?;
        mons.as_array()
            .into_iter()
            .flatten()
            .find(|m| m["name"].as_str() == Some(connector))
            .and_then(|m| m["activeWorkspace"]["id"].as_i64())
            .ok_or_else(|| Error::not_found(format!("No output {connector}")))
    }

    fn mode_string(mode: Mode) -> String {
        format!("{}x{}@{}", mode.width, mode.height, mode.refresh)
    }

    /// `auto-right`, or `XxY` for an isolated position (§2.8 guard 6).
    fn position_string(mode: Mode) -> String {
        match mode.position {
            Some((x, y)) => format!("{x}x{y}"),
            None => "auto-right".into(),
        }
    }

    /// A workspace selector for dispatchers: its id, or `name:…`.
    fn workspace_sel(ws: &str) -> String {
        if ws.parse::<i64>().is_ok() {
            ws.to_string()
        } else {
            format!("name:{ws}")
        }
    }

    /// A workspace selector: its id, or `name:…`.
    fn workspace_lua(ws: &str) -> String {
        match ws.parse::<i64>() {
            Ok(n) => n.to_string(),
            Err(_) => lua_str(&format!("name:{ws}")),
        }
    }
}

/// How the Host names a workspace (`Monitor::active_workspace`, `ShownWorkspace::id`, the
/// moved one): its id, or for a named workspace (a negative id) its name; empty when
/// neither works.
fn workspace_ref(ws: &Value) -> String {
    match ws["id"].as_i64() {
        Some(id) if id > 0 => id.to_string(),
        _ => ws["name"]
            .as_str()
            .filter(|n| n.parse::<i64>().is_err())
            .unwrap_or("")
            .to_string(),
    }
}

/// The workspace `connector` shows, from `hyprctl monitors -j` and `hyprctl workspaces -j`
/// (whose `windows` counts every window, also those without a title). Its `id` is in the
/// [`workspace_ref`] form, like the moved workspace's.
pub fn shown_workspace_json(
    monitors: &Value,
    workspaces: &Value,
    connector: &str,
) -> Option<ShownWorkspace> {
    let m = monitors
        .as_array()?
        .iter()
        .find(|m| m["name"].as_str() == Some(connector))?;
    let id = m["activeWorkspace"]["id"].as_i64()?;
    let ws = workspaces
        .as_array()?
        .iter()
        .find(|w| w["id"].as_i64() == Some(id))?;
    Some(ShownWorkspace {
        id: workspace_ref(&m["activeWorkspace"]),
        name: ws["name"].as_str().unwrap_or("").to_string(),
        windows: ws["windows"].as_u64().map_or(u32::MAX, |n| n as u32),
    })
}

/// [`Windows::shown_windows`] from `hyprctl -j clients`, `monitors` and `activewindow`: the
/// listed windows on the workspace `connector` shows, in `clients`' order, and the focused
/// window's id (`activewindow` is `{}` when none has the focus).
pub fn shown_windows_json(
    clients: &Value,
    monitors: &Value,
    active: &Value,
    connector: &str,
    own_pid: u32,
) -> (Vec<Window>, Option<String>) {
    let focused = active["address"]
        .as_str()
        .filter(|a| !a.is_empty())
        .map(|a| format!("win:{a}"));
    let shown = monitors
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"].as_str() == Some(connector))
        .and_then(|m| m["activeWorkspace"]["id"].as_i64());
    let Some(shown) = shown else {
        return (Vec::new(), focused);
    };
    let on: Vec<Value> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["workspace"]["id"].as_i64() == Some(shown))
        .cloned()
        .collect();
    (parse_clients(&Value::Array(on), monitors, own_pid), focused)
}

/// The middle of an output in layout coordinates (logical pixels), from `hyprctl monitors -j`.
pub fn output_center(monitors: &Value, connector: &str) -> Option<(i64, i64)> {
    let m = monitors
        .as_array()?
        .iter()
        .find(|m| m["name"].as_str() == Some(connector))?;
    let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
    let w = m["width"].as_f64()? / scale;
    let h = m["height"].as_f64()? / scale;
    Some((
        m["x"].as_i64()? + (w / 2.0) as i64,
        m["y"].as_i64()? + (h / 2.0) as i64,
    ))
}

pub fn parse_monitors(v: &Value) -> Vec<Monitor> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|m| !m["disabled"].as_bool().unwrap_or(false))
        .map(|m| {
            let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
            let connector = s("name");
            let is_virtual = connector == SCREEN_NAME
                || connector.starts_with("HEADLESS-")
                || s("model").eq_ignore_ascii_case("headless");
            Monitor {
                make: s("make"),
                model: s("model"),
                serial: s("serial"),
                width: m["width"].as_u64().unwrap_or(0) as u32,
                height: m["height"].as_u64().unwrap_or(0) as u32,
                refresh: (m["refreshRate"].as_f64().unwrap_or(0.0) * 1000.0).round() / 1000.0,
                x: m["x"].as_i64().unwrap_or(0) as i32,
                y: m["y"].as_i64().unwrap_or(0) as i32,
                is_virtual,
                engine_name: None,
                dpms_off: m["dpmsStatus"].as_bool() == Some(false),
                focused: m["focused"].as_bool().unwrap_or(false),
                // A named workspace has a negative id: refer to it by name (`name:` then)
                active_workspace: workspace_ref(&m["activeWorkspace"]),
                connector,
            }
        })
        .collect()
}

/// Whether this process's own window is on screen, from `hyprctl -j clients` and `monitors`:
/// on a workspace some enabled monitor shows (its active one, or a special workspace opened
/// over it). `None` when the process has no mapped window (closed to the tray, or not made).
/// A window that exists but sits on a workspace nobody looks at counts as not watched
/// (optimization audit B02-02: the Host polled at the window's rate all day for it).
pub fn own_window_shown(clients: &Value, monitors: &Value, own_pid: u32) -> Option<bool> {
    let shown: Vec<i64> = monitors
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| !m["disabled"].as_bool().unwrap_or(false))
        .flat_map(|m| {
            [
                m["activeWorkspace"]["id"].as_i64(),
                m["specialWorkspace"]["id"].as_i64(),
            ]
        })
        .flatten()
        .filter(|id| *id != 0)
        .collect();
    let mut found = false;
    for c in clients.as_array().into_iter().flatten() {
        if c["pid"].as_u64() != Some(u64::from(own_pid))
            || !c["mapped"].as_bool().unwrap_or(false)
            || c["hidden"].as_bool().unwrap_or(false)
        {
            continue;
        }
        found = true;
        if c["workspace"]["id"]
            .as_i64()
            .is_some_and(|id| shown.contains(&id))
        {
            return Some(true);
        }
    }
    found.then_some(false)
}

pub fn parse_clients(clients: &Value, monitors: &Value, own_pid: u32) -> Vec<Window> {
    let mon_name = |id: i64| -> String {
        monitors
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["id"].as_i64() == Some(id))
            .and_then(|m| m["name"].as_str())
            .unwrap_or("")
            .to_string()
    };
    clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["mapped"].as_bool().unwrap_or(false) && !c["hidden"].as_bool().unwrap_or(false)
        })
        .filter(|c| c["workspace"]["id"].as_i64().unwrap_or(0) > 0)
        .filter(|c| !c["title"].as_str().unwrap_or("").trim().is_empty())
        .map(|c| {
            let at = |i: usize| c["at"][i].as_i64().unwrap_or(0) as i32;
            let size = |i: usize| c["size"][i].as_u64().unwrap_or(0) as u32;
            Window {
                id: format!("win:{}", c["address"].as_str().unwrap_or("")),
                title: c["title"].as_str().unwrap_or("").to_string(),
                app: c["class"].as_str().unwrap_or("").to_string(),
                app_name: String::new(), // filled by Hyprland::name_windows
                monitor: mon_name(c["monitor"].as_i64().unwrap_or(-1)),
                workspace: c["workspace"]["name"].as_str().unwrap_or("").to_string(),
                pid: c["pid"].as_u64().unwrap_or(0) as u32,
                fullscreen: c["fullscreen"].as_i64().unwrap_or(0) > 0,
                x: at(0),
                y: at(1),
                width: size(0),
                height: size(1),
                capture_handle: c["stableId"].as_str().unwrap_or("").to_string(),
            }
        })
        .filter(|w| !is_own_window(w, own_pid))
        .collect()
}

impl Outputs for Hyprland {
    fn list(&self) -> Result<Vec<Monitor>> {
        Ok(parse_monitors(&self.json("monitors")?))
    }

    fn create_virtual(&self, mode: Mode) -> Result<()> {
        if Outputs::list(self)?
            .iter()
            .any(|m| m.connector == SCREEN_NAME)
        {
            return Ok(());
        }
        // The rule goes in first, so the output never exists without a mode: Omarchy's
        // monitor watcher reloads Hyprland when any enabled output reports 0x0, and on
        // 2026-10-21 that reload left both real monitors at 0x0 until a reboot. The Host
        // watches the physical monitors afterwards (host.rs `watch_screen`).
        self.set_virtual_mode(mode)?;
        *self.panels_waited.lock().unwrap() = false;
        run("hyprctl", &["output", "create", "headless", SCREEN_NAME])?;
        Ok(())
    }

    fn set_virtual_mode(&self, mode: Mode) -> Result<()> {
        let m = Self::mode_string(mode);
        let pos = Self::position_string(mode);
        let scale = mode.scale;
        match self.syntax() {
            Syntax::Lua => {
                let code = format!(
                    "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {scale} }})",
                    lua_str(SCREEN_NAME),
                    lua_str(&m),
                    lua_str(&pos)
                );
                run("hyprctl", &["eval", &code]).map(|_| ())
            }
            Syntax::Classic => run(
                "hyprctl",
                &[
                    "keyword",
                    "monitor",
                    &format!("{SCREEN_NAME},{m},{pos},{scale}"),
                ],
            )
            .map(|_| ()),
        }
    }

    fn remove_virtual(&self) -> Result<()> {
        *self.panels_waited.lock().unwrap() = false;
        run("hyprctl", &["output", "remove", SCREEN_NAME]).map(|_| ())
    }
}

impl super::Windows for Hyprland {
    fn list(&self) -> Result<Vec<Window>> {
        Ok(self.list_with_own()?.0)
    }

    fn list_with_own(&self) -> Result<(Vec<Window>, Option<bool>)> {
        let clients = self.json("clients")?;
        let monitors = self.json("monitors")?;
        let own = std::process::id();
        let mut windows = parse_clients(&clients, &monitors, own);
        self.name_windows(&mut windows);
        Ok((windows, own_window_shown(&clients, &monitors, own)))
    }

    fn move_to_output(&self, window_id: &str, connector: &str) -> Result<()> {
        let addr = Self::address(window_id)?;
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.window.move({{ monitor = {}, follow = false, window = {} }})",
                lua_str(connector),
                lua_str(&format!("address:{addr}"))
            )]),
            Syntax::Classic => {
                let ws = self.monitor_workspace(connector)?;
                self.dispatch(&["movetoworkspacesilent", &format!("{ws},address:{addr}")])
            }
        }
    }

    // Hyprland hides top-layer panels (the desktop's bar) behind a full-screen window only
    // when the window goes full screen (or its workspace is shown): one that maps later is
    // drawn over it (`LayerSurface.cpp` onMap sets `m_aboveFullscreen`). The desktop shell
    // makes its bar on a new output some tens of ms after it appears, so a program moved
    // and fullscreened at once on a new PYRO-1 had the bar over it (live 2026-11-02). Wait
    // for it, before the move so the program isn't resized once more by the bar's space.
    fn wait_for_screen_panels(&self, connector: &str) -> Result<()> {
        if self.syntax() != Syntax::Lua || *self.panels_waited.lock().unwrap() {
            return Ok(());
        }
        let code = screen_panels_lua(connector);
        let deadline = std::time::Instant::now() + PANEL_WAIT;
        loop {
            // Each call is capped too: hyprctl itself waits up to 5 s for a reply.
            let out = run("timeout", &[PANEL_CALL_TIMEOUT, "hyprctl", "repl", &code])?;
            let pending = match parse_screen_panels(&out)? {
                None => return Ok(()),
                Some(p) => p,
            };
            if pending.is_empty() {
                *self.panels_waited.lock().unwrap() = true;
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                *self.panels_waited.lock().unwrap() = true;
                crate::hlog!(
                    "pyrovision: {} didn't come to the screen; a program there may show it",
                    pending.join(", ")
                );
                return Ok(());
            }
            std::thread::sleep(PANEL_POLL);
        }
    }

    fn set_fullscreen(&self, window_id: &str, on: bool) -> Result<()> {
        let addr = Self::address(window_id)?;
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = {}, window = {} }})",
                lua_str(if on { "set" } else { "unset" }),
                lua_str(&format!("address:{addr}"))
            )]),
            // `fullscreenstate` acts on the focused window, so this focus stays; it is not
            // the stream's focus (`focus_window`, once per placement)
            Syntax::Classic => {
                self.dispatch(&["focuswindow", &format!("address:{addr}")])?;
                self.dispatch(&["fullscreenstate", if on { "2 2" } else { "0 0" }])
            }
        }
    }

    fn restore(&self, window_id: &str, placement: &Placement) -> Result<()> {
        let addr = Self::address(window_id)?;
        if !placement.fullscreen {
            self.set_fullscreen(window_id, false)?;
        }
        let ws = &placement.workspace;
        match self.syntax() {
            Syntax::Lua => {
                let ws_val = match ws.parse::<i64>() {
                    Ok(n) => n.to_string(),
                    Err(_) => lua_str(&format!("name:{ws}")),
                };
                self.dispatch(&[&format!(
                    "hl.dsp.window.move({{ workspace = {ws_val}, follow = false, window = {} }})",
                    lua_str(&format!("address:{addr}"))
                )])
            }
            Syntax::Classic => {
                let sel = if ws.parse::<i64>().is_ok() {
                    ws.clone()
                } else {
                    format!("name:{ws}")
                };
                self.dispatch(&["movetoworkspacesilent", &format!("{sel},address:{addr}")])
            }
        }
    }

    fn close(&self, window_id: &str) -> Result<()> {
        let addr = Self::address(window_id)?;
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.window.close({{ window = {} }})",
                lua_str(&format!("address:{addr}"))
            )]),
            Syntax::Classic => self.dispatch(&["closewindow", &format!("address:{addr}")]),
        }
    }

    // The three below follow Omarchy's own bindings (`hl.dsp.workspace.move({ monitor = … })`,
    // `hl.dsp.focus({ monitor = … })`); the `workspace` key of the move and the cursor call's
    // keys are unverified until the supervised live check (design §6.1 phase 0).

    fn move_workspace(&self, workspace: &str, connector: &str) -> Result<()> {
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.workspace.move({{ monitor = {}, workspace = {} }})",
                lua_str(connector),
                Self::workspace_lua(workspace)
            )]),
            Syntax::Classic => self.dispatch(&[
                "moveworkspacetomonitor",
                &Self::workspace_sel(workspace),
                connector,
            ]),
        }
    }

    // Hyprland's move leaves the target output showing what it showed before (seen live
    // 2026-11-01: PYRO-1 kept its empty workspace 3 with workspace 1 hidden behind it, so a
    // stream would have shown an empty desktop). A workspace focus shows it.
    fn show_workspace(&self, workspace: &str) -> Result<()> {
        let shown = self.json("monitors")?.as_array().is_some_and(|ms| {
            ms.iter().any(|m| {
                let a = &m["activeWorkspace"];
                a["id"].as_i64().map(|i| i.to_string()).as_deref() == Some(workspace)
                    || a["name"].as_str() == Some(workspace)
            })
        });
        if shown {
            return Ok(());
        }
        let sel = Self::workspace_sel(workspace);
        match self.syntax() {
            // The quoted selector ("1") is the form checked live; "name:…" is Hyprland's
            // selector syntax, not yet checked live.
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.focus({{ workspace = {} }})",
                lua_str(&sel)
            )]),
            Syntax::Classic => self.dispatch(&["workspace", &sel]),
        }
    }

    fn focus_output(&self, connector: &str) -> Result<()> {
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!(
                "hl.dsp.focus({{ monitor = {} }})",
                lua_str(connector)
            )]),
            Syntax::Classic => self.dispatch(&["focusmonitor", connector]),
        }
    }

    // The Lua form is the one Omarchy's own scripts use (`hl.dsp.focus({ window =
    // "address:" .. addr })`)
    fn focus_window(&self, window_id: &str) -> Result<()> {
        let addr = Self::address(window_id)?;
        let args = focus_window_args(self.syntax(), addr);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.dispatch(&args)
    }

    fn shown_windows(&self, connector: &str) -> Result<(Vec<Window>, Option<String>)> {
        Ok(shown_windows_json(
            &self.json("clients")?,
            &self.json("monitors")?,
            &self.json("activewindow")?,
            connector,
            std::process::id(),
        ))
    }

    fn warp_cursor(&self, connector: &str) -> Result<()> {
        let (x, y) = output_center(&self.json("monitors")?, connector)
            .ok_or_else(|| Error::not_found(format!("No output {connector}")))?;
        self.move_cursor(x, y)
    }

    // `hyprctl cursorpos` and `movecursor` share the layout's logical coordinates
    fn cursor_position(&self) -> Result<Option<(i64, i64)>> {
        let v = self.json("cursorpos")?;
        Ok(v["x"].as_i64().zip(v["y"].as_i64()))
    }

    fn move_cursor(&self, x: i64, y: i64) -> Result<()> {
        match self.syntax() {
            Syntax::Lua => self.dispatch(&[&format!("hl.dsp.cursor.move({{ x = {x}, y = {y} }})")]),
            Syntax::Classic => self.dispatch(&["movecursor", &x.to_string(), &y.to_string()]),
        }
    }

    fn shown_workspace(&self, connector: &str) -> Result<Option<ShownWorkspace>> {
        Ok(shown_workspace_json(
            &self.json("monitors")?,
            &self.json("workspaces")?,
            connector,
        ))
    }

    /// From `hyprctl clients -j` itself, not `list` (which leaves out windows without a
    /// title or on a special workspace).
    fn program_on_output(&self, connector: &str) -> Result<bool> {
        Ok(program_on_output_json(
            &self.json("clients")?,
            &self.json("monitors")?,
            connector,
            std::process::id(),
        ))
    }

    // The desk/TV shortcut (stream-screen-input.md §2.3): a bind the Host adds at run time
    // with `hyprctl eval`, never in the user's files; a reload drops it and the Host's next
    // check adds it again. Lua config (0.55+) only.

    fn screen_shortcut(&self, spec: &ShortcutSpec) -> Result<ShortcutState> {
        let keys = SHORTCUT_KEYS.to_string();
        if self.syntax() != Syntax::Lua {
            return Ok(ShortcutState::Unsupported);
        }
        match shortcut_owner(&self.json("binds")?) {
            Some(BindOwner::Us) => {}
            Some(BindOwner::Other(by)) => return Ok(ShortcutState::Taken { keys, by }),
            None => {
                let desk = output_center(&self.json("monitors")?, &spec.desk)
                    .ok_or_else(|| Error::not_found(format!("No output {}", spec.desk)))?;
                if let Err(e) = self.eval(&shortcut_install_lua(desk)) {
                    crate::hlog!("pyrovision: the shortcut didn't install: {}", e.full());
                    return Ok(ShortcutState::Failed {
                        keys,
                        reason: e.cause().to_string(),
                    });
                }
                // A reload drops the pins too
                self.pinned.lock().unwrap().clear();
            }
        }
        // Touch and pen from the stream land on the screen, not across the whole desk
        // (§3.1). The engine makes them per client, so new ones are pinned on each check.
        let names = stream_pointer_devices(&self.json("devices").unwrap_or(Value::Null));
        let mut pinned = self.pinned.lock().unwrap();
        let new: Vec<String> = names.into_iter().filter(|n| !pinned.contains(n)).collect();
        let mut failed = self.pin_failed.lock().unwrap();
        for n in &new {
            match self.eval(&pin_device_lua(n, Some(SCREEN_NAME))) {
                Ok(()) => {
                    pinned.push(n.clone());
                    failed.remove(n);
                }
                // Checked every few seconds: say it once per device
                Err(e) => {
                    if failed.insert(n.clone()) {
                        crate::hlog!("pyrovision: couldn't pin {n} to the screen: {}", e.full());
                    }
                }
            }
        }
        Ok(ShortcutState::Active { keys })
    }

    fn remove_screen_shortcut(&self) -> Result<()> {
        if self.syntax() != Syntax::Lua {
            return Ok(());
        }
        let mut pinned = std::mem::take(&mut *self.pinned.lock().unwrap());
        self.pin_failed.lock().unwrap().clear();
        // Only our own bind: one the user made on these keys (in any submap) stays
        let ours = shortcut_owner(&self.json("binds")?) == Some(BindOwner::Us);
        if ours && pinned.is_empty() {
            // Left by a Host that crashed or restarted: its pins too
            pinned = stream_pointer_devices(&self.json("devices").unwrap_or(Value::Null));
        }
        for n in &pinned {
            let _ = self.eval(&pin_device_lua(n, None));
        }
        if ours {
            self.eval(SHORTCUT_REMOVE_LUA)?;
        }
        Ok(())
    }

    fn move_pointer(&self, to: PointerSide, desk: &str) -> Result<()> {
        if self.syntax() != Syntax::Lua {
            return match to {
                PointerSide::Desk => self.warp_cursor(desk),
                PointerSide::Tv => self.warp_cursor(SCREEN_NAME),
                PointerSide::Toggle => Err(Error::not_found(
                    "The pointer toggle needs Hyprland 0.55 or newer",
                )),
            };
        }
        let desk = output_center(&self.json("monitors")?, desk)
            .ok_or_else(|| Error::not_found(format!("No output {desk}")))?;
        self.eval(&pointer_lua(desk, to))
    }
}

impl Hyprland {
    /// Run Lua in Hyprland's config state (`hyprctl eval`).
    fn eval(&self, code: &str) -> Result<()> {
        // "ok" on success; anything else is a failure (a Lua error, or "eval is only
        // supported with the lua config manager", HyprCtl.cpp:1111)
        let out = run("hyprctl", &["eval", code])?;
        let out = out.trim();
        if out.eq_ignore_ascii_case("ok") {
            Ok(())
        } else {
            Err(Error::internal(format!("hyprctl eval: {out}")))
        }
    }
}

/// A program on `connector` that a resize could hurt (game-screen-resize-crash.md §3 item 1),
/// from `hyprctl clients -j`: any mapped window there that isn't the Host's own and is
/// XWayland (Proton/Wine and other X11 games), full screen (`fullscreen` 2 or more; 1 is
/// maximized and doesn't count) or covers the output's logical size (a borderless
/// "fullscreen windowed" game), within 2 px.
pub fn program_on_output_json(
    clients: &Value,
    monitors: &Value,
    connector: &str,
    own_pid: u32,
) -> bool {
    let Some(m) = monitors
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"].as_str() == Some(connector))
    else {
        return false;
    };
    let id = m["id"].as_i64();
    let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
    let w = m["width"].as_f64().unwrap_or(0.0) / scale;
    let h = m["height"].as_f64().unwrap_or(0.0) / scale;
    clients.as_array().into_iter().flatten().any(|c| {
        if c["monitor"].as_i64() != id || !c["mapped"].as_bool().unwrap_or(false) {
            return false;
        }
        let pid = c["pid"].as_u64().unwrap_or(0) as u32;
        let class = c["class"].as_str().unwrap_or("");
        if pid == own_pid || OWN_APP_NAMES.iter().any(|n| class.eq_ignore_ascii_case(n)) {
            return false;
        }
        let size = |i: usize| c["size"][i].as_f64().unwrap_or(0.0);
        c["xwayland"].as_bool().unwrap_or(false)
            || c["fullscreen"].as_i64().unwrap_or(0) >= 2
            || (w > 0.0 && size(0) + 2.0 >= w && size(1) + 2.0 >= h)
    })
}

/// The shortcut as Hyprland's Lua config writes it, and as `hyprctl binds -j` reports it
/// (SUPER = 64, CTRL = 4).
pub const SHORTCUT_KEYS: &str = "SUPER + CTRL + ESCAPE";
const SHORTCUT_MODMASK: u64 = 64 | 4;
const SHORTCUT_KEY: &str = "ESCAPE";
/// Escape's keycode, for a bind made by code.
const SHORTCUT_KEYCODE: u64 = 9;
/// The bind's description: how the Host knows the bind is its own.
pub const SHORTCUT_DESCRIPTION: &str =
    "Pyrovision: move the pointer between the desk and the TV screen";
pub const SHORTCUT_REMOVE_LUA: &str = "hl.unbind(\"SUPER + CTRL + ESCAPE\")";

/// Who has the shortcut's keys in `hyprctl binds -j`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindOwner {
    Us,
    /// Another bind: its description, else its dispatcher.
    Other(String),
}

/// Every submap counts: `hl.unbind` removes every bind on these keys, wherever it is
/// (Hyprland `KeybindManager.cpp:204-216`), so another bind anywhere means "not ours to take
/// or remove". The key by name (ESCAPE) or by keycode (9).
pub fn shortcut_owner(binds: &Value) -> Option<BindOwner> {
    let ours = |b: &&Value| {
        b["modmask"].as_u64() == Some(SHORTCUT_MODMASK)
            && (b["key"]
                .as_str()
                .is_some_and(|k| k.eq_ignore_ascii_case(SHORTCUT_KEY))
                || b["keycode"].as_u64() == Some(SHORTCUT_KEYCODE))
    };
    let matching: Vec<&Value> = binds.as_array()?.iter().filter(ours).collect();
    let other = matching
        .iter()
        .find(|b| b["description"].as_str().unwrap_or("").trim() != SHORTCUT_DESCRIPTION);
    let Some(b) = other else {
        return (!matching.is_empty()).then_some(BindOwner::Us);
    };
    let desc = b["description"].as_str().unwrap_or("").trim();
    let by = if desc.is_empty() {
        format!(
            "{} {}",
            b["dispatcher"].as_str().unwrap_or(""),
            b["arg"].as_str().unwrap_or("")
        )
        .trim()
        .to_string()
    } else {
        desc.to_string()
    };
    Some(BindOwner::Other(by))
}

/// The Lua helpers behind the shortcut and `pyrovision-host screen`: `_G.pyro.go(to)`
/// moves the pointer to `"desk"`, `"tv"` or the other side (`"toggle"`), remembering where
/// it was on each side; it does nothing without the screen. `hl.dsp.cursor.move` always
/// warps (even with `cursor:no_warps`) and focus follows the pointer. `desk`: the desk
/// monitor's centre, where the pointer goes the first time. One line: `hyprctl eval` takes
/// it as one argument.
pub fn pointer_functions_lua(desk: (i64, i64)) -> String {
    let screen = lua_str(SCREEN_NAME);
    [
        "_G.pyro = _G.pyro or {}".to_string(),
        format!("_G.pyro.desk_center = {{ x = {}, y = {} }}", desk.0, desk.1),
        "_G.pyro.scale = function(m) local s = m.scale or 1; if s <= 0 then s = 1 end; \
         return s end"
            .to_string(),
        "_G.pyro.center = function(m) local s = _G.pyro.scale(m); return { x = m.x + \
         math.floor(m.width / s / 2), y = m.y + math.floor(m.height / s / 2) } end"
            .to_string(),
        // Which side the pointer is on comes from its position only (the keyboard focus can
        // be on the other side); a remembered spot counts only while it is on its own side
        format!(
            "_G.pyro.go = function(to) local tv = nil; for _, m in ipairs(hl.get_monitors()) \
             do if m.name == {screen} then tv = m end end; if not tv then return end; \
             local p = hl.get_cursor_pos(); local s = _G.pyro.scale(tv); local inside = \
             function(q) return q ~= nil and q.x >= tv.x and q.x < tv.x + tv.width / s and \
             q.y >= tv.y and q.y < tv.y + tv.height / s end; local on_tv; if p ~= nil then \
             on_tv = inside(p) else local here = hl.get_active_monitor(); on_tv = here ~= nil \
             and here.name == {screen} end; if to == \"toggle\" then if on_tv then to = \
             \"desk\" else to = \"tv\" end end; if to == \"desk\" and on_tv then \
             _G.pyro.tv_pos = p; local d = _G.pyro.desk_pos; if d == nil or inside(d) then \
             d = _G.pyro.desk_center end; hl.dispatch(hl.dsp.cursor.move({{ x = d.x, y = d.y \
             }})) elseif to == \"tv\" and not on_tv then _G.pyro.desk_pos = p; local t = \
             _G.pyro.tv_pos; if not inside(t) then t = _G.pyro.center(tv) end; \
             hl.dispatch(hl.dsp.cursor.move({{ x = t.x, y = t.y }})) end end"
        ),
    ]
    .join("; ")
}

/// Install the shortcut (a fresh screen: no remembered positions).
pub fn shortcut_install_lua(desk: (i64, i64)) -> String {
    format!(
        "{}; _G.pyro.desk_pos = nil; _G.pyro.tv_pos = nil; hl.bind({}, function() \
         _G.pyro.go(\"toggle\") end, {{ description = {} }})",
        pointer_functions_lua(desk),
        lua_str(SHORTCUT_KEYS),
        lua_str(SHORTCUT_DESCRIPTION)
    )
}

/// `pyrovision-host screen desk|tv|toggle`: the helpers (again, in case a reload dropped
/// them), then the move.
pub fn pointer_lua(desk: (i64, i64), to: PointerSide) -> String {
    format!(
        "{}; _G.pyro.go({})",
        pointer_functions_lua(desk),
        lua_str(to.as_str())
    )
}

/// Bind a touch or tablet device to an output (`None`: back to the whole desk), applied at
/// once (stream-screen-input.md §3.1).
pub fn pin_device_lua(name: &str, output: Option<&str>) -> String {
    format!(
        "hl.device({{ name = {}, output = {} }})",
        lua_str(name),
        lua_str(output.unwrap_or(""))
    )
}

/// `hyprctl dispatch`'s arguments that focus the window at `addr` (`0x…`).
pub fn focus_window_args(syntax: Syntax, addr: &str) -> Vec<String> {
    let sel = format!("address:{addr}");
    match syntax {
        Syntax::Lua => vec![format!("hl.dsp.focus({{ window = {} }})", lua_str(&sel))],
        Syntax::Classic => vec!["focuswindow".into(), sel],
    }
}

/// How long a program pick waits for the desktop's panels on a new screen, and how often it
/// looks.
// Well under `LOCK_BUDGET` (1.5 s): the wait runs under the switch lock, and the engine's
// display prepare, started by the TV at the same moment, gives up after that budget.
const PANEL_WAIT: std::time::Duration = std::time::Duration::from_millis(700);
const PANEL_CALL_TIMEOUT: &str = "0.3";
const PANEL_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// For `hyprctl repl`: `none` without the output, else `<id>|<namespaces>`: the top-layer
/// surfaces (bars, docks) mapped on every other output but not yet on this one, comma
/// separated (empty: all there). Read only.
pub fn screen_panels_lua(connector: &str) -> String {
    format!(
        "local tv = hl.get_monitor({}); if not tv then return \"none\" end; \
         local want = nil; for _, m in ipairs(hl.get_monitors()) do if m.name ~= tv.name then \
         local here = {{}}; for _, l in ipairs(hl.get_layers({{ monitor = m.name }})) do \
         if l.layer == 2 and l.mapped then here[l.namespace] = true end end; \
         if want == nil then want = here else for n in pairs(want) do \
         if not here[n] then want[n] = nil end end end end end; want = want or {{}}; \
         for _, l in ipairs(hl.get_layers({{ monitor = tv.name }})) do \
         if l.layer == 2 and l.mapped then want[l.namespace] = nil end end; \
         local left = {{}}; for n in pairs(want) do left[#left + 1] = n end; \
         table.sort(left); return tostring(tv.id) .. \"|\" .. table.concat(left, \",\")",
        lua_str(connector)
    )
}

/// `screen_panels_lua`'s answer: `None` without the screen, else the panels still to come.
pub fn parse_screen_panels(out: &str) -> Result<Option<Vec<String>>> {
    let out = out.trim();
    if out == "none" {
        return Ok(None);
    }
    match out.split_once('|') {
        Some((id, left)) if id.parse::<i64>().is_ok() => Ok(Some(
            left.split(',')
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect(),
        )),
        _ => Err(Error::internal(format!("hyprctl repl: {out}"))),
    }
}

/// The engine's per-client touch and pen devices: the base names (pinned before a device
/// exists, so the first one is caught), plus every listed one whose name starts with them
/// (Hyprland numbers duplicates `touch-passthrough-1`; a seat adds `-(seat1)`).
pub fn stream_pointer_devices(devices: &Value) -> Vec<String> {
    const BASES: [&str; 2] = ["touch-passthrough", "pen-passthrough"];
    let mut out: Vec<String> = BASES.iter().map(|s| s.to_string()).collect();
    for list in ["touch", "tablets"] {
        for d in devices[list].as_array().into_iter().flatten() {
            let Some(name) = d["name"].as_str() else {
                continue;
            };
            let n = name.to_ascii_lowercase();
            if BASES.iter().any(|b| n.starts_with(b)) && !out.iter().any(|o| o == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Seconds a thumbnail capture may take before `timeout` ends it (then SIGKILL a second
/// later): a capture that hangs must never leave a grim process behind.
const GRIM_TIMEOUT: &str = "3";

impl Thumbnails for Hyprland {
    fn output(&self, monitor: &Monitor, max_width: u32) -> Result<Vec<u8>> {
        grim_thumbnail(&["-o", &monitor.connector], max_width)
    }

    fn window(&self, window: &Window, max_width: u32) -> Result<Vec<u8>> {
        if window.capture_handle.is_empty() {
            return Err(Error::not_found("Window has no capture handle"));
        }
        // grim -T captures a foreign toplevel by its identifier (Hyprland's stableId),
        // even when the window is on a hidden workspace.
        grim_thumbnail(&["-T", &window.capture_handle], max_width)
    }
}

/// grim's `-s` is what costs the CPU (see `crate::thumb`), so no `-s`: the Host shrinks it.
fn grim_thumbnail(source: &[&str], max_width: u32) -> Result<Vec<u8>> {
    let mut args = vec!["-k", "1", GRIM_TIMEOUT, "grim"];
    args.extend_from_slice(source);
    args.extend_from_slice(&["-t", "ppm", "-"]);
    crate::thumb::ppm_to_jpeg(&run_bytes("timeout", &args)?, max_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_detection() {
        assert_eq!(syntax_for_version("0.56.2"), Syntax::Lua);
        assert_eq!(syntax_for_version("0.55.0"), Syntax::Lua);
        assert_eq!(syntax_for_version("v0.54.3"), Syntax::Classic);
        assert_eq!(syntax_for_version("1.0.0"), Syntax::Lua);
    }

    #[test]
    fn parses_hyprctl_json() {
        let mons: Value = serde_json::from_str(
            r#"[{"id":0,"name":"DP-1","make":"LG Electronics","model":"LG ULTRAGEAR","serial":"521MXQPR8846",
                "width":2560,"height":1440,"refreshRate":164.95799,"x":2560,"y":0,"disabled":false,
                "dpmsStatus":false,"activeWorkspace":{"id":1,"name":"1"}},
               {"id":1,"name":"PYRO-1","make":"","model":"headless","serial":"","width":1920,"height":1080,
                "refreshRate":120.0,"x":5120,"y":0,"disabled":false,"activeWorkspace":{"id":7,"name":"7"}}]"#,
        )
        .unwrap();
        let m = parse_monitors(&mons);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].connector, "DP-1");
        assert_eq!(m[0].refresh, 164.958);
        assert!(!m[0].is_virtual);
        assert!(m[1].is_virtual);
        // Asleep with its mode still listed (both desk monitors on 2026-10-28); a monitor
        // that doesn't say is awake
        assert!(m[0].dpms_off);
        assert!(!m[1].dpms_off);
        assert_eq!(m[0].active_workspace, "1");
        assert_eq!(m[1].active_workspace, "7");
        let named: Value = serde_json::from_str(
            r#"[{"name":"DP-2","width":1,"height":1,"activeWorkspace":{"id":-1337,"name":"web"}}]"#,
        )
        .unwrap();
        assert_eq!(parse_monitors(&named)[0].active_workspace, "web");
        assert!(!m[0].focused);

        let clients: Value = serde_json::from_str(
            r#"[{"address":"0x5c87599d35c0","mapped":true,"hidden":false,"at":[1287,38],"size":[1235,1390],
                 "workspace":{"id":2,"name":"2"},"monitor":0,"class":"brave-origin","title":"Gitea","pid":6018,
                 "fullscreen":0,"stableId":"18000008"},
                {"address":"0x1","mapped":true,"hidden":false,"at":[0,0],"size":[10,10],
                 "workspace":{"id":-98,"name":"special:scratchpad"},"monitor":0,"class":"x","title":"scratch","pid":2,"fullscreen":0},
                {"address":"0x2","mapped":true,"hidden":false,"at":[0,0],"size":[10,10],
                 "workspace":{"id":1,"name":"1"},"monitor":0,"class":"pyrovision-host","title":"Pyrovision Host","pid":42,"fullscreen":0},
                {"address":"0x3","mapped":false,"hidden":false,"at":[0,0],"size":[10,10],
                 "workspace":{"id":1,"name":"1"},"monitor":0,"class":"x","title":"unmapped","pid":3,"fullscreen":0},
                {"address":"0x4","mapped":true,"hidden":false,"at":[0,0],"size":[10,10],
                 "workspace":{"id":1,"name":"1"},"monitor":0,"class":"pyrovision-host","title":"Pyrovision Host","pid":77,"fullscreen":0},
                {"address":"0x5","mapped":true,"hidden":false,"at":[0,0],"size":[10,10],
                 "workspace":{"id":1,"name":"1"},"monitor":0,"class":"org.gnome.Nautilus","title":"appimage","pid":78,"fullscreen":0}]"#,
        )
        .unwrap();
        let w = parse_clients(&clients, &mons, 42);
        // Our window (pid 42) and another copy of the Host (class) are left out; a file
        // manager showing the bundle/appimage folder is a real program.
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].app, "org.gnome.Nautilus");
        assert_eq!(w[0].id, "win:0x5c87599d35c0");
        assert_eq!(w[0].monitor, "DP-1");
        assert_eq!(w[0].capture_handle, "18000008");
        assert_eq!((w[0].width, w[0].height), (1235, 1390));
    }

    #[test]
    fn the_own_window_is_on_screen_only_on_a_shown_workspace() {
        // As measured 2026-11-13: the Host's window on workspace 2 while the monitors show
        // 11 and 1 (optimization audit B02-02)
        let mons: Value = serde_json::from_str(
            r#"[{"name":"DP-2","activeWorkspace":{"id":11,"name":"11"},"specialWorkspace":{"id":0,"name":""}},
                {"name":"DP-1","activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":0,"name":""}}]"#,
        )
        .unwrap();
        let client = |pid: u32, ws: i64, mapped: bool| {
            serde_json::json!({"pid": pid, "mapped": mapped, "hidden": false,
                               "workspace": {"id": ws, "name": ws.to_string()}})
        };
        let off = Value::Array(vec![client(7, 1, true), client(42, 2, true)]);
        assert_eq!(own_window_shown(&off, &mons, 42), Some(false));
        let on = Value::Array(vec![client(42, 11, true)]);
        assert_eq!(own_window_shown(&on, &mons, 42), Some(true));
        // No mapped window of ours (closed to the tray, or never made): it can't tell
        assert_eq!(own_window_shown(&off, &mons, 9), None);
        let unmapped = Value::Array(vec![client(42, 1, false)]);
        assert_eq!(own_window_shown(&unmapped, &mons, 42), None);
        // A special workspace opened over a monitor is on screen too
        let special: Value = serde_json::from_str(
            r#"[{"name":"DP-1","activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":-98,"name":"special:x"}}]"#,
        )
        .unwrap();
        let in_special = Value::Array(vec![client(42, -98, true)]);
        assert_eq!(own_window_shown(&in_special, &special, 42), Some(true));
        assert_eq!(own_window_shown(&in_special, &mons, 42), Some(false));
        // A disabled monitor shows nothing
        let disabled: Value = serde_json::from_str(
            r#"[{"name":"DP-1","disabled":true,"activeWorkspace":{"id":2,"name":"2"},"specialWorkspace":{"id":0,"name":""}}]"#,
        )
        .unwrap();
        assert_eq!(own_window_shown(&off, &disabled, 42), Some(false));
    }

    #[test]
    fn the_shown_windows_are_the_listed_ones_on_the_shown_workspace_in_order() {
        let mons: Value = serde_json::from_str(
            r#"[{"id":0,"name":"DP-1","activeWorkspace":{"id":1,"name":"1"}},
               {"id":1,"name":"PYRO-1","activeWorkspace":{"id":21,"name":"21"}}]"#,
        )
        .unwrap();
        let client = |addr: &str, pid: u32, ws: i64, mon: i64, title: &str| {
            serde_json::json!({"address": addr, "pid": pid, "mapped": true, "hidden": false,
                               "title": title, "class": "foot", "monitor": mon,
                               "workspace": {"id": ws, "name": ws.to_string()}})
        };
        let clients = Value::Array(vec![
            client("0xb", 7, 21, 1, "B"),
            client("0xd", 7, 1, 0, "Desk"),
            client("0xa", 7, 21, 1, "A"),
            // On PYRO-1 but on a workspace it doesn't show
            client("0xh", 7, 22, 1, "Hidden"),
            // No title, and the Host's own window: not listed, so not counted
            client("0xu", 7, 21, 1, ""),
            client("0xo", 42, 21, 1, "Pyrovision Host"),
        ]);
        let active: Value = serde_json::from_str(r#"{"address":"0xd"}"#).unwrap();
        let (wins, focused) = shown_windows_json(&clients, &mons, &active, "PYRO-1", 42);
        let ids: Vec<&str> = wins.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, vec!["win:0xb", "win:0xa"]);
        assert_eq!(wins[0].monitor, "PYRO-1");
        assert_eq!(focused.as_deref(), Some("win:0xd"));
        // Nothing focused, and an output that isn't there
        let none: Value = serde_json::from_str("{}").unwrap();
        let (wins, focused) = shown_windows_json(&clients, &mons, &none, "HDMI-A-1", 42);
        assert!(wins.is_empty());
        assert_eq!(focused, None);
    }

    #[test]
    fn the_shown_workspace_counts_every_window() {
        let mons: Value = serde_json::from_str(
            r#"[{"name":"DP-1","activeWorkspace":{"id":4,"name":"4"}},
               {"name":"DP-2","activeWorkspace":{"id":2,"name":"web"}},
               {"name":"DP-3","activeWorkspace":{"id":-1337,"name":"notes"}}]"#,
        )
        .unwrap();
        let wss: Value = serde_json::from_str(
            r#"[{"id":4,"name":"4","windows":0},{"id":2,"name":"web","windows":3},
               {"id":-1337,"name":"notes","windows":1}]"#,
        )
        .unwrap();
        // A named workspace: its name, as the monitors (and so the moved workspace) say
        assert_eq!(
            shown_workspace_json(&mons, &wss, "DP-3").unwrap().id,
            parse_monitors(&mons)
                .into_iter()
                .find(|m| m.connector == "DP-3")
                .unwrap()
                .active_workspace
        );
        assert_eq!(
            shown_workspace_json(&mons, &wss, "DP-3").unwrap().id,
            "notes"
        );
        let shown = |c| shown_workspace_json(&mons, &wss, c);
        assert_eq!(
            shown("DP-1"),
            Some(ShownWorkspace {
                id: "4".into(),
                name: "4".into(),
                windows: 0
            })
        );
        assert_eq!(shown("DP-2").unwrap().windows, 3);
        assert_eq!(shown("DP-2").unwrap().name, "web");
        assert_eq!(shown("HDMI-A-1"), None);
    }

    #[test]
    fn output_centers_and_positions() {
        let mons: Value = serde_json::from_str(
            r#"[{"name":"DP-1","width":2560,"height":1440,"x":2560,"y":0,"scale":1.0},
               {"name":"PYRO-1","width":3840,"height":2160,"x":15120,"y":0,"scale":2.0}]"#,
        )
        .unwrap();
        assert_eq!(output_center(&mons, "DP-1"), Some((3840, 720)));
        assert_eq!(output_center(&mons, "PYRO-1"), Some((15120 + 960, 540)));
        assert_eq!(output_center(&mons, "HDMI-A-1"), None);
        let mut mode = Mode::new(1920, 1080, 120);
        assert_eq!(Hyprland::position_string(mode), "auto-right");
        mode.position = Some((15120, 0));
        assert_eq!(Hyprland::position_string(mode), "15120x0");
        assert_eq!(Hyprland::workspace_lua("3"), "3");
        assert_eq!(Hyprland::workspace_lua("web\""), "\"name:web\\\"\"");
    }

    #[test]
    fn programs_on_an_output() {
        let mons = serde_json::json!([
            {"id": 0, "name": "DP-1", "width": 2560, "height": 1440, "scale": 1.0},
            {"id": 3, "name": "PYRO-1", "width": 3840, "height": 2160, "scale": 2.0}
        ]);
        let c = |mon: i64, xw: bool, fs: i64, w: u64, h: u64, pid: u64, class: &str| {
            serde_json::json!({"monitor": mon, "mapped": true, "xwayland": xw,
                "fullscreen": fs, "size": [w, h], "pid": pid, "class": class, "title": ""})
        };
        let on = |cs: Vec<Value>| program_on_output_json(&Value::from(cs), &mons, "PYRO-1", 42);
        assert!(!on(vec![]));
        // A native window, tiled: not a program for this purpose
        assert!(!on(vec![c(3, false, 0, 900, 500, 7, "foot")]));
        // Maximized (1) doesn't count; full screen (2) does
        assert!(!on(vec![c(3, false, 1, 1900, 1050, 7, "foot")]));
        assert!(on(vec![c(3, false, 2, 100, 100, 7, "game")]));
        // Borderless at the logical size (3840x2160 at scale 2), and any XWayland window
        assert!(on(vec![c(3, false, 0, 1920, 1080, 7, "steam_app_1")]));
        assert!(on(vec![c(3, true, 0, 640, 480, 7, "steam_app_2")]));
        // Elsewhere, or the Host's own
        assert!(!on(vec![c(0, true, 2, 2560, 1440, 7, "game")]));
        assert!(!on(vec![c(3, true, 2, 1920, 1080, 42, "x")]));
        assert!(!on(vec![c(3, true, 2, 1920, 1080, 7, "pyrovision-host")]));
        assert!(!program_on_output_json(&Value::Null, &mons, "HDMI-A-1", 42));
    }

    #[test]
    fn screen_panels_query() {
        let q = screen_panels_lua("PYRO-1");
        assert!(!q.contains('\n'), "one argument for hyprctl repl");
        assert!(q.starts_with(
            "local tv = hl.get_monitor(\"PYRO-1\"); if not tv then return \"none\" end"
        ));
        // Top layer (2), mapped, on every other output; read only
        assert!(q.contains("if l.layer == 2 and l.mapped then here[l.namespace] = true end"));
        assert!(q.contains("hl.get_layers({ monitor = tv.name })"));
        assert!(!q.contains("hl.dispatch") && !q.contains("hl.layer_rule"));
        assert_eq!(parse_screen_panels("none\n").unwrap(), None);
        assert_eq!(parse_screen_panels("3|").unwrap(), Some(vec![]));
        assert_eq!(
            parse_screen_panels("3|omarchy-bar,waybar").unwrap(),
            Some(vec!["omarchy-bar".to_string(), "waybar".to_string()])
        );
        assert!(parse_screen_panels("error: [string]:1: attempt to call a nil value").is_err());
        assert!(parse_screen_panels("").is_err());
    }

    #[test]
    fn shortcut_strings() {
        let install = shortcut_install_lua((3840, 720));
        assert!(!install.contains('\n'), "one argument for hyprctl eval");
        assert!(install.contains("_G.pyro.desk_center = { x = 3840, y = 720 }"));
        assert!(install.contains("_G.pyro.desk_pos = nil; _G.pyro.tv_pos = nil"));
        assert!(install.ends_with(
            "hl.bind(\"SUPER + CTRL + ESCAPE\", function() _G.pyro.go(\"toggle\") end, \
             { description = \"Pyrovision: move the pointer between the desk and the TV \
             screen\" })"
        ));
        assert!(install.contains("hl.dsp.cursor.move({ x = d.x, y = d.y })"));
        assert!(install.contains("m.name == \"PYRO-1\""));
        let go = pointer_lua((3840, 720), PointerSide::Desk);
        assert!(go.ends_with("; _G.pyro.go(\"desk\")"));
        // Positions remembered by the shortcut survive a CLI move
        assert!(!go.contains("desk_pos = nil"));
        assert!(pointer_lua((0, 0), PointerSide::Tv).ends_with("_G.pyro.go(\"tv\")"));
        assert_eq!(SHORTCUT_REMOVE_LUA, "hl.unbind(\"SUPER + CTRL + ESCAPE\")");
        assert_eq!(
            pin_device_lua("touch-passthrough", Some("PYRO-1")),
            "hl.device({ name = \"touch-passthrough\", output = \"PYRO-1\" })"
        );
        assert_eq!(
            pin_device_lua("pen-passthrough-1", None),
            "hl.device({ name = \"pen-passthrough-1\", output = \"\" })"
        );
        // A hostile device name stays a Lua string
        assert_eq!(
            pin_device_lua("x\" }) os.execute(\"y", None),
            "hl.device({ name = \"x\\\" }) os.execute(\\\"y\", output = \"\" })"
        );
    }

    #[test]
    fn shortcut_owner_from_binds() {
        let bind = |modmask: u64, key: &str, desc: &str| {
            serde_json::json!({"modmask": modmask, "submap": "", "key": key,
                "description": desc, "dispatcher": "__lua", "arg": "57"})
        };
        // This PC (2026-11-01): only SUPER+ESCAPE "System menu" near it
        let binds = serde_json::json!([
            bind(64, "ESCAPE", "System menu"),
            bind(0, "XF86AudioRaiseVolume", "Volume up")
        ]);
        assert_eq!(shortcut_owner(&binds), None);
        let binds = serde_json::json!([bind(68, "Escape", SHORTCUT_DESCRIPTION)]);
        assert_eq!(shortcut_owner(&binds), Some(BindOwner::Us));
        let binds = serde_json::json!([bind(68, "ESCAPE", "Lock screen")]);
        assert_eq!(
            shortcut_owner(&binds),
            Some(BindOwner::Other("Lock screen".into()))
        );
        let binds = serde_json::json!([bind(68, "ESCAPE", "")]);
        assert_eq!(
            shortcut_owner(&binds),
            Some(BindOwner::Other("__lua 57".into()))
        );
        // In a submap too: hl.unbind would remove it with ours (review L2)
        let mut b = bind(68, "ESCAPE", "Other");
        b["submap"] = "resize".into();
        assert_eq!(
            shortcut_owner(&serde_json::json!([
                bind(68, "ESCAPE", SHORTCUT_DESCRIPTION),
                b
            ])),
            Some(BindOwner::Other("Other".into()))
        );
        // By keycode
        let mut k = bind(68, "", "By code");
        k["keycode"] = 9.into();
        assert_eq!(
            shortcut_owner(&serde_json::json!([k])),
            Some(BindOwner::Other("By code".into()))
        );
    }

    #[test]
    fn stream_pointer_devices_by_name() {
        let devices = serde_json::json!({
            "mice": [{"name": "mouse-passthrough"}],
            "touch": [{"name": "touch-passthrough"}, {"name": "touch-passthrough-1"},
                      {"name": "elan-touchscreen"}],
            "tablets": [{"name": "pen-passthrough-(seat1)"}]
        });
        assert_eq!(
            stream_pointer_devices(&devices),
            vec![
                "touch-passthrough",
                "pen-passthrough",
                "touch-passthrough-1",
                "pen-passthrough-(seat1)"
            ]
        );
        assert_eq!(
            stream_pointer_devices(&Value::Null),
            vec!["touch-passthrough", "pen-passthrough"]
        );
    }

    /// The toggle's Lua run in a plain Lua with a stand-in `hl` (skipped without `lua`):
    /// desk → TV centre, back to where it was on the desk, back to where it was on the TV;
    /// nothing without the screen.
    #[test]
    fn shortcut_lua_runs_in_a_mock_hyprland() {
        if !have("lua") {
            crate::hlog!("no lua: skipped");
            return;
        }
        let mock = r#"
moves = {}
local cursor = { x = 100, y = 200 }
local forced = nil
local tvmon = { name = "PYRO-1", x = 15120, y = 0, width = 3840, height = 2160, scale = 2 }
local mons = {
  { name = "DP-1", x = 2560, y = 0, width = 2560, height = 1440, scale = 1 },
  tvmon,
}
hl = {
  get_monitors = function() return mons end,
  get_cursor_pos = function() return { x = cursor.x, y = cursor.y } end,
  get_active_monitor = function()
    if forced then return forced end
    for _, m in ipairs(mons) do
      if cursor.x >= m.x and cursor.x < m.x + m.width / m.scale then return m end
    end
    return mons[1]
  end,
  dispatch = function(a) cursor = { x = a.x, y = a.y }; moves[#moves + 1] = a.x .. "," .. a.y end,
  dsp = { cursor = { move = function(t) return t end } },
  bind = function(keys, f, opts) _G.bound = f; _G.bound_keys = keys end,
}
"#;
        let script = format!(
            "{mock}\n{}\nbound()\ncursor = {{ x = 15200, y = 50 }}\nbound()\nbound()\n\
             {}\nmons[2] = nil\nbound()\nprint(bound_keys)\nprint(table.concat(moves, ' '))\n\
             mons[2] = tvmon\nmoves = {{}}\ncursor = {{ x = 100, y = 200 }}\nforced = tvmon\n\
             {}\nbound()\nbound()\nbound()\nprint(table.concat(moves, ' '))\n",
            shortcut_install_lua((3840, 720)),
            pointer_lua((3840, 720), PointerSide::Tv),
            shortcut_install_lua((3840, 720)),
        );
        // From stdin: no file anywhere
        use std::io::Write;
        let mut child = Command::new("lua")
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "SUPER + CTRL + ESCAPE");
        // desk (100,200) → TV centre (15120 + 960, 540); the user moves on the TV to
        // (15200,50); → back to the desk spot; → back to the TV spot; "tv" while on the TV:
        // nothing; no screen: nothing
        assert_eq!(lines[1], "16080,540 100,200 15200,50");
        // The keyboard focus on the TV's screen while the pointer is on the desk (review M1):
        // the side comes from the pointer, so the toggle still reaches the TV and back
        assert_eq!(lines[2], "16080,540 100,200 16080,540");
    }

    #[test]
    fn window_address_is_validated() {
        assert_eq!(Hyprland::address("win:0x5c87").unwrap(), "0x5c87");
        assert!(Hyprland::address("win:0x5c87\" }) os.execute(").is_err());
        assert!(Hyprland::address("0x5c87").is_err());
        assert_eq!(lua_str("a\"b\\"), "\"a\\\"b\\\\\"");
    }

    #[test]
    fn focus_window_strings() {
        assert_eq!(
            focus_window_args(Syntax::Lua, "0x5c87"),
            vec!["hl.dsp.focus({ window = \"address:0x5c87\" })"]
        );
        assert_eq!(
            focus_window_args(Syntax::Classic, "0x5c87"),
            vec!["focuswindow", "address:0x5c87"]
        );
    }

    /// Read-only smoke test against the real desktop: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_hyprland_read_only() {
        let h = Hyprland::default();
        let mons = Outputs::list(&h).unwrap();
        assert!(!mons.is_empty());
        let wins = super::super::Windows::list(&h).unwrap();
        println!(
            "{} monitors, {} windows, syntax {:?}",
            mons.len(),
            wins.len(),
            h.syntax()
        );
        let jpg = h.output(&mons[0], 480).unwrap();
        assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
        if let Some(w) = wins.first() {
            let jpg = h.window(w, 480).unwrap();
            assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
        }
    }
}
