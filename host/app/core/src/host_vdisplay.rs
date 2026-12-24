//! The device's own screen: the Pyrovision screen
//! at the receiving device's size, shown by default with the user's workspace on it. A child
//! module of `host`, so it shares that module's private state.
//!
//! Every change to the compositor goes through `switch_lock`, and the state file
//! (`vdisplay.json`) is written before each one (§2.9). Order at the start (§2.8): guards
//! (wake, then wait for DPMS on and a mode), create at an isolated position, then the
//! workspace, focus and pointer. Order at the end: programs home, the workspace home, the
//! screen removed, the file cleared.

use super::*;
use crate::platform::{RunningProgram, ShownWorkspace};
use crate::store::{ScreenPolicy, StreamScreen};
use crate::vdisplay::{self, MovedWorkspace, PrepareRequest, StandIn, VdState};

/// Windows: how often a kept Desktop whose windows couldn't be read is looked at again.
const RECHECK_EVERY: Duration = Duration::from_secs(5);
/// While the engine that answers isn't our service: how often that is asked again.
const ENGINE_SYNC_RETRY: Duration = Duration::from_secs(30);

/// Windows: the Desktop stream's start time, across Host restarts.
pub(crate) const DESKTOP_SINCE_FILE: &str = "desktop-since.json";

/// What one device gets: its row's choice, else the PC setting.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ScreenChoice {
    pub policy: ScreenPolicy,
    /// For `Monitor`: the display id; `None` is the first monitor.
    pub monitor: Option<String>,
    /// For `Fixed`: width, height, fps.
    pub fixed: (u32, u32, u32),
}

impl Host {
    // ------------------------------------------------------------ the choice

    fn choice_of(c: &HostConfig, device: Option<&PairedDevice>) -> ScreenChoice {
        let global = ScreenChoice {
            policy: c.stream_screen.policy,
            monitor: c.stream_screen.monitor.clone(),
            fixed: (c.screen.width, c.screen.height, c.screen.fps),
        };
        match device.and_then(|d| d.screen.as_ref()) {
            None => global,
            Some(ds) => ScreenChoice {
                policy: ds.policy,
                monitor: ds.monitor.clone(),
                fixed: if ds.policy == ScreenPolicy::Fixed && ds.width > 0 && ds.height > 0 {
                    (ds.width, ds.height, if ds.fps > 0 { ds.fps } else { 60 })
                } else {
                    global.fixed
                },
            },
        }
    }

    /// The choice for an engine client (by its uuid), else the PC setting.
    pub(super) fn screen_choice(&self, client_uuid: Option<&str>) -> ScreenChoice {
        self.0.store.read(|c| {
            let dev = client_uuid.filter(|u| !u.is_empty()).and_then(|u| {
                c.devices
                    .iter()
                    .find(|d| d.engine_client_uuid.as_deref() == Some(u))
            });
            Self::choice_of(c, dev)
        })
    }

    /// The choice for a link device.
    pub(super) fn screen_choice_for_device(&self, device_id: Option<&str>) -> ScreenChoice {
        self.0.store.read(|c| {
            let dev = device_id.and_then(|id| c.devices.iter().find(|d| d.device_id == id));
            Self::choice_of(c, dev)
        })
    }

    /// The screen's mode for a stream of `w`x`h` at `fps` (§2.4, §2.6, §2.7): a fixed
    /// choice uses its own size and rate; the refresh is twice the rate, capped.
    pub(super) fn vd_mode(
        &self,
        choice: &ScreenChoice,
        (w, h, fps): (u32, u32, u32),
        scale_factor: Option<u32>,
    ) -> Mode {
        // A size below the floor (none, or a device asking for a few pixels) gets the fixed size
        let (w, h, fps) = if choice.policy == ScreenPolicy::Fixed
            || w < vdisplay::MIN_SIDE
            || h < vdisplay::MIN_SIDE
        {
            choice.fixed
        } else {
            (w, h, fps)
        };
        let cap = self.0.store.read(|c| c.stream_screen.refresh_cap);
        Mode {
            width: w,
            height: h,
            refresh: vdisplay::refresh_for(fps, cap),
            scale: vdisplay::scale_for(w, h, scale_factor),
            position: None,
        }
    }

    // ------------------------------------------------------------ the state file

    /// Write the state file from the runtime (the windows on the screen included), or
    /// remove it when nothing is left to put back.
    pub(super) fn save_vd(&self) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        let state = {
            let rt = self.0.rt.lock().unwrap();
            rt.vd.clone().map(|mut s| {
                s.windows = rt.moved.clone().into_iter().collect();
                s
            })
        };
        match state {
            Some(s) => {
                if let Err(e) = vdisplay::save(&dir, &s) {
                    crate::hlog!("pyrovision: can't write {}: {e}", vdisplay::STATE_FILE);
                }
            }
            None => vdisplay::clear(&dir),
        }
    }

    /// The state a previous run left (crash or restart), taken into the runtime so the
    /// reconcile puts it back or adopts it.
    pub(super) fn load_vd(&self) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        if let Some(s) = vdisplay::load(&dir) {
            crate::hlog!("pyrovision: found the screen state of an earlier run");
            let mut rt = self.0.rt.lock().unwrap();
            rt.moved = s.windows.clone().into_iter().collect();
            rt.vd_desktop = s.desktop && s.workspace.as_ref().is_some_and(|w| w.on_screen);
            rt.vd = Some(s);
        }
    }

    // ------------------------------------------------------------ engine requests

    /// `pyrovision-host display prepare` (§2.3): before the engine opens capture, make the
    /// screen at the launch's mode with the user's workspace on it and return the output to
    /// capture. Any error makes the engine stream the physical monitor (today's behaviour).
    pub async fn display_prepare(&self, req: PrepareRequest) -> Result<String> {
        // Bounds of our own, whatever reaches the socket: sizes 1 to 16384 (clamped to
        // 8192 a side), rates 1 to 1000 Hz (the refresh is capped later)
        if req.width == 0 || req.height == 0 || req.width > 16384 || req.height > 16384 {
            return Err(Error::bad_request(format!(
                "The stream size {} × {} is out of range.",
                req.width, req.height
            )));
        }
        if !(1_000..=1_000_000).contains(&req.refresh_mhz) {
            return Err(Error::bad_request(format!(
                "The stream rate {} mHz is out of range.",
                req.refresh_mhz
            )));
        }
        let req = PrepareRequest {
            width: req.width.min(vdisplay::MAX_SIDE),
            height: req.height.min(vdisplay::MAX_SIDE),
            ..req
        };
        let uuid = (!req.client_uuid.is_empty()).then(|| req.client_uuid.clone());
        let choice = self.screen_choice(uuid.as_deref());
        // A rate above the refresh cap gets the cap (the engine samples on its own timer)
        let cap = self.0.store.read(|c| c.stream_screen.refresh_cap);
        let fps = vdisplay::fps_from_mhz(req.refresh_mhz).min(cap.max(1));
        crate::hlog!(
            "pyrovision: display prepare for {} ({}x{}@{fps}): {}",
            if req.client_name.is_empty() {
                "a client"
            } else {
                &req.client_name
            },
            req.width,
            req.height,
            choice.policy.as_str()
        );
        // A fixed capture (the headless Host): the engine is outside the Host's hands, so it
        // never gets a display name from here, whatever a device is set to
        if self.0.platform.outputs.fixed_capture() {
            return Err(Error::conflict(
                "On this desktop the engine streams a PC monitor as it is",
            ));
        }
        // GNOME and KDE (for now): no screen. A device set to one PC monitor gets its name at
        // once (GNOME's names are the portal's, P1.9); anything else is refused at once, before
        // the lock, so the engine streams its `output_name` without waiting
        if !self.0.platform.outputs.makes_screen() {
            if let (ScreenPolicy::Monitor, Some(id)) = (choice.policy, choice.monitor.as_deref()) {
                let snap = self.snapshot().await?;
                if let Some(mon) = Self::find_display(&snap, id) {
                    // No engine call: it is starting this stream, and on GNOME its display
                    // list opens a portal session of its own
                    let name = mon.engine_name.unwrap_or(mon.connector);
                    crate::hlog!("pyrovision: set to a PC monitor: {name}");
                    return Ok(name);
                }
            }
            return Err(Error::conflict(
                "On this desktop the engine streams a PC monitor as it is",
            ));
        }
        // The engine waits 6 s for the whole command: don't start after it gave up
        let _guard = tokio::time::timeout(vdisplay::LOCK_BUDGET, self.0.switch_lock.lock())
            .await
            .map_err(|_| Error::conflict("Pyrovision Host is busy changing the displays"))?;
        self.0.rt.lock().unwrap().vd_prepare_gen += 1;
        if self.0.platform.outputs.engine_makes_virtual() {
            return Err(Error::conflict(
                "On this PC the engine makes the device's display itself",
            ));
        }
        if choice.policy == ScreenPolicy::Monitor {
            let snap = self.snapshot().await?;
            let mon = Self::chosen_monitor(&snap, choice.monitor.as_deref())
                .ok_or_else(|| Error::not_found("The chosen monitor isn't connected"))?;
            let name = self.engine_name_for(&mon).await?;
            crate::hlog!("pyrovision: set to a PC monitor: {name}");
            return Ok(name);
        }
        let streaming = self.0.rt.lock().unwrap().streaming;
        let exists = {
            let p = self.0.platform.clone();
            blocking(move || p.outputs.list())
                .await?
                .iter()
                .any(|m| m.connector == SCREEN_NAME)
        };
        if streaming && exists {
            // Another device joining: it shares the first one's screen (§2.5, decision 2)
            crate::hlog!("pyrovision: a stream runs: the screen stays as it is");
            return Ok(SCREEN_NAME.to_string());
        }
        if exists && self.program_on_screen().await {
            // A program runs on it (a reconnect at another size, the TV's automatic
            // step-down): never modeset under it; the encoder scales the stream
            // (game-screen-resize-crash.md §3 item 1)
            crate::hlog!("pyrovision: a program runs on the screen: it keeps its size");
            self.0.rt.lock().unwrap().vd_idle_since = Some(Instant::now());
            self.emit(Event::Sources);
            return Ok(SCREEN_NAME.to_string());
        }
        let mode = self.vd_mode(&choice, (req.width, req.height, fps), req.scale_factor);
        let staged_program = {
            let rt = self.0.rt.lock().unwrap();
            rt.resume.is_some()
                || rt.staged
                    && rt
                        .selected
                        .as_ref()
                        .is_some_and(|s| s.kind == SourceKind::Program)
        };
        if staged_program {
            // A program picked for this stream: the screen is its, not the desktop's; the
            // stream start puts it there (no workspace move, the stage kept)
            self.ensure_screen(mode, !streaming).await?;
            self.0.rt.lock().unwrap().vd_idle_since = Some(Instant::now());
            self.emit(Event::Sources);
            return Ok(SCREEN_NAME.to_string());
        }
        self.show_desktop_on_screen(mode, !streaming, uuid, req.client_name.clone())
            .await?;
        {
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd_desktop = true;
            if !streaming {
                rt.selected = None;
                rt.staged = false;
                rt.foreground_owed = None;
                rt.vd_idle_since = Some(Instant::now());
            }
        }
        self.emit(Event::Sources);
        Ok(SCREEN_NAME.to_string())
    }

    /// The engine gave up on a prepare that still went through (it timed out, or its reply
    /// couldn't be written): put back what it made, unless a stream uses it by now.
    pub async fn abandon_prepare(&self) {
        let _guard = self.0.switch_lock.lock().await;
        let (streaming, has) = {
            let rt = self.0.rt.lock().unwrap();
            (rt.streaming, rt.vd.is_some())
        };
        if has && !streaming {
            self.restore_screen_locked("the engine stopped waiting for it")
                .await;
        }
    }

    /// `pyrovision-host display release`: the engine's launch aborted or its last session
    /// ended. Puts everything back; nothing to do is fine (idempotent with `on_stream_end`).
    pub async fn display_release(&self, client_uuid: &str) -> Result<()> {
        self.display_release_ended(client_uuid, "").await
    }

    /// [`Self::display_release`] with how the stream's last session ended
    /// (`PYROVISION_DISPLAY_END_KIND`, patch 0123: `deliberate`, `client_left`, `dropped` or
    /// `unknown`; empty from an engine without it), for the log.
    pub async fn display_release_ended(&self, client_uuid: &str, end_kind: &str) -> Result<()> {
        let mut said = Vec::new();
        if !client_uuid.is_empty() {
            said.push(client_uuid.to_string());
        }
        if !end_kind.is_empty() {
            said.push(crate::vdisplay::end_kind_for_log(end_kind).to_string());
        }
        crate::hlog!(
            "pyrovision: display release{}",
            if said.is_empty() {
                String::new()
            } else {
                format!(" ({})", said.join(", "))
            }
        );
        let _guard = self.0.switch_lock.lock().await;
        self.restore_screen_locked("the engine released it").await;
        Ok(())
    }

    /// The monitor a "A PC monitor" choice means: that display, else the first one.
    fn chosen_monitor(snap: &Snapshot, id: Option<&str>) -> Option<Monitor> {
        let phys = Self::physical(&snap.monitors);
        id.and_then(|id| Self::find_display(snap, id)).or_else(|| {
            let mut p = phys.clone();
            p.sort_by_key(|m| (m.x, m.y));
            p.into_iter().next()
        })
    }

    /// The workspace to show (Settings › Advanced): the focused monitor's, or the chosen
    /// monitor's; with its monitor.
    fn workspace_source(snap: &Snapshot, setting: &StreamScreen) -> Option<Monitor> {
        let phys = Self::physical(&snap.monitors);
        if setting.workspace != "focused" {
            if let Some(m) = Self::find_display(snap, &setting.workspace) {
                return Some(m);
            }
        }
        phys.iter()
            .find(|m| m.focused)
            .or_else(|| phys.first())
            .cloned()
    }

    // ------------------------------------------------------------ making and removing it

    /// Create the screen (guards first; state file first) unless it exists. With the lock
    /// held. Returns whether it was created now.
    pub(super) async fn create_screen(&self, mut mode: Mode, desktop: bool) -> Result<bool> {
        let p = self.0.platform.clone();
        let before = blocking(move || p.outputs.list()).await?;
        if before.iter().any(|m| m.connector == SCREEN_NAME) {
            return Ok(false);
        }
        // Guards 2 and 3: no monitor at 0x0 or asleep; wake them and wait first
        self.wake_then_wait().await?;
        let p = self.0.platform.clone();
        let mons = blocking(move || p.outputs.list()).await?;
        screen_guard(&mons)?;
        mode.position = Some(vdisplay::isolated_position(&mons));
        let lit: Vec<String> = mons
            .iter()
            .filter(|m| !m.is_virtual && m.width > 0 && !m.dpms_off)
            .map(|m| m.connector.clone())
            .collect();
        {
            // A new output: nothing of an earlier one's workspace applies to it
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd = Some(VdState {
                outputs: vec![SCREEN_NAME.to_string()],
                mode: Some(mode),
                desktop,
                ..Default::default()
            });
        }
        self.save_vd();
        let p = self.0.platform.clone();
        if let Err(e) = blocking(move || p.outputs.create_virtual(mode)).await {
            crate::hlog!("pyrovision: couldn't create the screen: {}", e.full());
            self.0.rt.lock().unwrap().vd = None;
            self.save_vd();
            return Err(e);
        }
        crate::hlog!(
            "pyrovision: the screen is {}x{}@{} scale {} at {:?}",
            mode.width,
            mode.height,
            mode.refresh,
            mode.scale,
            mode.position
        );
        let gen = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd_gen += 1;
            rt.vd_gen
        };
        self.watch_screen(gen, lit);
        // The desk/TV pointer shortcut while the screen exists
        self.sync_screen_input(true, true).await;
        Ok(true)
    }

    /// Make the screen at `mode` (or resize it, when `resize`), move the workspace onto it,
    /// focus it and put the pointer there. With the lock held. On a failure everything done
    /// here is undone.
    /// The screen at `mode`: made, or resized when `resize` (the guards first; when they
    /// fail the old mode stays). Returns whether it was made now. With the lock held.
    pub(super) async fn ensure_screen(&self, mode: Mode, resize: bool) -> Result<bool> {
        let created = self.create_screen(mode, false).await?;
        if !created && resize {
            let current = self.0.rt.lock().unwrap().vd.as_ref().and_then(|s| s.mode);
            if !current.is_some_and(|c| c.same_size(&mode) && c.scale == mode.scale) {
                // A resize re-tiles like a creation: same guards (§2.8)
                if let Err(e) = self.wake_then_wait().await {
                    crate::hlog!("pyrovision: the screen keeps its mode: {}", e.full());
                    return Ok(false);
                }
                let mut m = mode;
                m.position = current.and_then(|c| c.position);
                if let Some(s) = self.0.rt.lock().unwrap().vd.as_mut() {
                    s.mode = Some(m);
                }
                self.save_vd();
                let p = self.0.platform.clone();
                blocking(move || p.outputs.set_virtual_mode(m)).await?;
            }
        }
        Ok(created)
    }

    pub(super) async fn show_desktop_on_screen(
        &self,
        mode: Mode,
        resize: bool,
        client_uuid: Option<String>,
        client_name: String,
    ) -> Result<()> {
        let created = self.ensure_screen(mode, resize).await?;
        {
            let mut rt = self.0.rt.lock().unwrap();
            let s = rt.vd.get_or_insert_with(|| VdState {
                outputs: vec![SCREEN_NAME.to_string()],
                ..Default::default()
            });
            s.desktop = true;
            if client_uuid.is_some() {
                s.client_uuid = client_uuid;
                s.client_name = client_name;
            }
        }
        if let Err(e) = self.workspace_to_screen().await {
            crate::hlog!("pyrovision: couldn't move the workspace: {}", e.full());
            if created {
                // Not a stream's end: what one owes (`end_owed`) waits for the engine's
                // release or the next stream
                self.restore_screen_unsettled("the workspace couldn't move")
                    .await;
            }
            return Err(e);
        }
        let p = self.0.platform.clone();
        let _ = blocking(move || {
            if let Err(e) = p.windows.focus_output(SCREEN_NAME) {
                crate::hlog!("pyrovision: couldn't focus the screen: {}", e.full());
            }
            if let Err(e) = p.windows.warp_cursor(SCREEN_NAME) {
                crate::hlog!("pyrovision: couldn't move the pointer: {}", e.full());
            }
            Ok(())
        })
        .await;
        Ok(())
    }

    /// The workspace onto the screen (§2.2 B): the one moved before, else the configured
    /// one. Recorded before it moves.
    async fn workspace_to_screen(&self) -> Result<()> {
        let recorded = self
            .0
            .rt
            .lock()
            .unwrap()
            .vd
            .as_ref()
            .and_then(|s| s.workspace.clone());
        let ws = match recorded {
            Some(w) if w.on_screen => {
                // Moved before: show it again only when that failed (a stream starting again
                // after Health said so); else the screen may show what the user picked there
                if self.0.rt.lock().unwrap().vd_show_error.is_some() {
                    self.show_moved_workspace(w.id).await;
                }
                return Ok(());
            }
            Some(w) => w,
            None => {
                let snap = self.snapshot().await?;
                let setting = self.0.store.read(|c| c.stream_screen.clone());
                let Some(mon) = Self::workspace_source(&snap, &setting) else {
                    return Ok(());
                };
                if mon.active_workspace.is_empty() {
                    crate::hlog!("pyrovision: {} shows no workspace to move", mon.connector);
                    return Ok(());
                }
                let phys = Self::physical(&snap.monitors);
                MovedWorkspace {
                    id: mon.active_workspace.clone(),
                    home: mon.connector.clone(),
                    home_id: names::edid_key(&mon, &phys),
                    on_screen: false,
                    stand_in: None,
                }
            }
        };
        let id = ws.id.clone();
        let from = ws.home.clone();
        if let Some(s) = self.0.rt.lock().unwrap().vd.as_mut() {
            s.workspace = Some(MovedWorkspace {
                on_screen: true,
                stand_in: None,
                ..ws
            });
        }
        self.save_vd();
        let p = self.0.platform.clone();
        let moving = id.clone();
        let r = blocking(move || {
            p.windows.move_workspace(&moving, SCREEN_NAME)?;
            // What home shows now: the workspace Hyprland made for it (best effort)
            Ok(p.windows
                .shown_workspace(&from)
                .ok()
                .flatten()
                .filter(|w| w.id != moving)
                .map(|w| StandIn {
                    id: w.id,
                    name: w.name,
                }))
        })
        .await;
        if let Ok(stand_in) = &r {
            if let Some(w) = self
                .0
                .rt
                .lock()
                .unwrap()
                .vd
                .as_mut()
                .and_then(|s| s.workspace.as_mut())
            {
                w.stand_in = stand_in.clone();
            }
            self.save_vd();
            // Best effort: the move happened either way, and state must say so
            self.show_moved_workspace(id).await;
        } else {
            if let Some(w) = self
                .0
                .rt
                .lock()
                .unwrap()
                .vd
                .as_mut()
                .and_then(|s| s.workspace.as_mut())
            {
                w.on_screen = false;
            }
            self.save_vd();
        }
        r.map(|_| ())
    }

    /// Show the workspace just moved onto the screen. Without that the screen keeps the
    /// empty workspace Hyprland gave it, and the stream shows nothing, so a failure is a
    /// Health warning until a show works or the workspace goes home.
    async fn show_moved_workspace(&self, id: String) {
        let p = self.0.platform.clone();
        let shown = blocking(move || {
            p.windows.show_workspace(&id).inspect_err(|e| {
                crate::hlog!("pyrovision: couldn't show workspace {id}: {}", e.full());
            })
        })
        .await;
        let changed = {
            let mut rt = self.0.rt.lock().unwrap();
            let had = rt.vd_show_error.is_some();
            rt.vd_show_error = shown.err().map(|e| e.cause().to_string());
            had != rt.vd_show_error.is_some()
        };
        if changed {
            self.emit(Event::Config);
        }
    }

    /// The workspace isn't on the screen any more: a failed show no longer matters.
    fn clear_show_error(&self) {
        if self.0.rt.lock().unwrap().vd_show_error.take().is_some() {
            self.emit(Event::Config);
        }
    }

    /// What follows the move home, decided from the desktop as it was before it.
    /// `stream_to`: the monitor the stream goes to (`leave_screen_desktop`), else `None`
    /// (the stream ends).
    ///
    /// The focus on the screen (the stream's normal end): show the workspace, and focus and
    /// pointer go to the monitor the stream goes to, else home, or to a lit monitor when
    /// that one is dark, since the screen sits apart from the monitors (§2.8 guard 6).
    /// Anything else (the user at the desk on a grace timeout or a restore at Host start, or
    /// no monitor reported focused): nothing more. Showing it there would move the user's
    /// focus and pointer, so home keeps the empty workspace Hyprland made when it left, and
    /// the workspace is one switch away. Except when the stream goes to home itself and
    /// home still shows that stand-in (`stand_in`, recorded at the move: same id and name)
    /// with no window on it (`home_shows`, read only for that case): the device would
    /// stream an empty desktop, so the workspace is shown, the focus given back to the
    /// monitor that had it and the pointer put back exactly where it was (`cursor`, read
    /// before; showing and focusing both warp it in Hyprland). Without a known pointer
    /// position, nothing more.
    fn after_home(
        monitors: &[Monitor],
        home: &str,
        stream_to: Option<&str>,
        stand_in: Option<&StandIn>,
        home_shows: Option<&ShownWorkspace>,
        cursor: Option<(i64, i64)>,
    ) -> AfterHome {
        let on_screen = monitors
            .iter()
            .any(|m| m.focused && m.connector == SCREEN_NAME);
        if on_screen {
            let lit = |m: &&Monitor| !m.is_virtual && m.width > 0 && !m.dpms_off;
            let to = stream_to
                .and_then(|s| monitors.iter().filter(lit).find(|m| m.connector == s))
                .or_else(|| monitors.iter().filter(lit).find(|m| m.connector == home))
                .or_else(|| monitors.iter().find(lit))
                .map_or_else(|| home.to_string(), |m| m.connector.clone());
            return AfterHome::Bring { to };
        }
        let empty_stand_in = stream_to == Some(home)
            && stand_in
                .zip(home_shows)
                .is_some_and(|(s, h)| s.id == h.id && s.name == h.name && h.windows == 0);
        match cursor {
            Some(cursor) if empty_stand_in => AfterHome::Show {
                refocus: monitors
                    .iter()
                    .find(|m| m.focused)
                    .map(|m| m.connector.clone()),
                cursor,
            },
            _ => AfterHome::Leave,
        }
    }

    /// The desk before the programs on the screen go home (`desk_back`): `None` when no
    /// program is there, or the desktop's workspace is on the screen (`workspace_home`
    /// decides about the focus then), or the monitors can't be read. Windows: `None` (the
    /// engine's display; its monitors report no focus or workspace, nothing to put back).
    async fn desk_before(&self) -> Option<DeskBefore> {
        if self.0.platform.outputs.engine_makes_virtual() {
            return None;
        }
        let returned: Vec<String> = {
            let rt = self.0.rt.lock().unwrap();
            let desktop = rt
                .vd
                .as_ref()
                .and_then(|s| s.workspace.as_ref())
                .is_some_and(|w| w.on_screen);
            if desktop {
                return None;
            }
            rt.moved.keys().cloned().collect()
        };
        if returned.is_empty() {
            return None;
        }
        let p = self.0.platform.clone();
        blocking(move || {
            let monitors = p.outputs.list()?;
            let on_desk = monitors.iter().any(|m| m.focused && Self::on_desk(m));
            // Focusing a monitor warps the pointer: the user's goes back where it was
            let cursor = if on_desk {
                p.windows.cursor_position().ok().flatten()
            } else {
                None
            };
            Ok(DeskBefore {
                monitors,
                cursor,
                returned,
            })
        })
        .await
        .ok()
    }

    fn on_desk(m: &Monitor) -> bool {
        !m.is_virtual && m.connector != SCREEN_NAME
    }

    /// After programs went home (silently: they never take the focus or switch a monitor):
    /// each desk monitor whose shown workspace changed shows the one it showed before, and
    /// the keyboard focus goes back to the desk monitor that had it before (the user's), or
    /// when the screen had it, to the one it had before the Host took it (`desk_focus`),
    /// else a lit one. Only when something changed, or a program that went home still holds
    /// the focus (Hyprland keeps it on a window moved away silently, and Omarchy refocuses
    /// that window when an output goes, which shows its workspace: live 2026-11-16).
    fn desk_back_plan(
        before: &[Monitor],
        now: &[Monitor],
        focused_window: Option<&str>,
        returned: &[String],
        desk_focus: Option<&str>,
    ) -> DeskBack {
        let now_desk = |c: &str| now.iter().find(|m| m.connector == c && Self::on_desk(m));
        let show: Vec<(String, String)> = before
            .iter()
            .filter(|b| Self::on_desk(b) && !b.active_workspace.is_empty())
            .filter(|b| {
                now_desk(&b.connector).is_some_and(|n| n.active_workspace != b.active_workspace)
            })
            .map(|b| (b.connector.clone(), b.active_workspace.clone()))
            .collect();
        let users = before
            .iter()
            .find(|m| m.focused && Self::on_desk(m))
            .map(|m| m.connector.as_str());
        let lit = |m: &&Monitor| Self::on_desk(m) && m.width > 0 && !m.dpms_off;
        let target = users
            .filter(|c| now_desk(c).is_some())
            .or_else(|| desk_focus.filter(|c| now_desk(c).is_some()))
            .or_else(|| now.iter().find(lit).map(|m| m.connector.as_str()))
            .map(String::from);
        let focused_now = now.iter().find(|m| m.focused).map(|m| m.connector.as_str());
        let held = focused_window.is_some_and(|w| returned.iter().any(|r| r == w));
        // No monitor reports the focus (not known there): none is given
        let focus = target
            .filter(|_| focused_now.is_some())
            .filter(|t| !show.is_empty() || held || focused_now != Some(t.as_str()));
        DeskBack {
            restore_cursor: focus.is_some() && focus.as_deref() == users,
            show,
            focus,
        }
    }

    /// [`Host::desk_back_plan`], done. Best effort: failures are logged.
    async fn desk_back(&self, before: &DeskBefore) {
        let desk_focus = self.0.rt.lock().unwrap().desk_focus.clone();
        let p = self.0.platform.clone();
        let before = before.clone();
        let _ = blocking(move || {
            let now = p.outputs.list()?;
            let focused = p
                .windows
                .shown_windows(SCREEN_NAME)
                .ok()
                .and_then(|(_, f)| f);
            let plan = Self::desk_back_plan(
                &before.monitors,
                &now,
                focused.as_deref(),
                &before.returned,
                desk_focus.as_deref(),
            );
            let focus = |to: &str| {
                if let Err(e) = p.windows.focus_output(to) {
                    crate::hlog!("pyrovision: couldn't focus {to}: {}", e.full());
                }
            };
            for (at, ws) in &plan.show {
                // On its monitor: a workspace that went away is made again where the focus is
                focus(at);
                if let Err(e) = p.windows.show_workspace(ws) {
                    crate::hlog!(
                        "pyrovision: couldn't show workspace {ws} again: {}",
                        e.full()
                    );
                }
            }
            if let Some(to) = &plan.focus {
                focus(to);
                if let Some((x, y)) = before.cursor.filter(|_| plan.restore_cursor) {
                    if let Err(e) = p.windows.move_cursor(x, y) {
                        crate::hlog!("pyrovision: couldn't put the pointer back: {}", e.full());
                    }
                }
            }
            Ok(())
        })
        .await;
    }

    /// The moved workspace back to its monitor: the stream ends (`stream_to` is `None`) or
    /// goes to that monitor.
    async fn workspace_home(&self, stream_to: Option<&str>) -> Result<()> {
        let ws = self
            .0
            .rt
            .lock()
            .unwrap()
            .vd
            .as_ref()
            .and_then(|s| s.workspace.clone())
            .filter(|w| w.on_screen);
        let Some(ws) = ws else {
            return Ok(());
        };
        // The monitors only; home's workspace and the pointer only when the stream goes to
        // home (`after_home`)
        let p = self.0.platform.clone();
        let monitors = blocking(move || p.outputs.list()).await.ok();
        let home = match &monitors {
            Some(monitors) => {
                let phys = Self::physical(monitors);
                phys.iter()
                    .find(|m| names::edid_key(m, &phys) == ws.home_id)
                    .or_else(|| phys.iter().find(|m| m.connector == ws.home))
                    .or_else(|| phys.first())
                    .map(|m| m.connector.clone())
            }
            None => Some(ws.home.clone()),
        };
        let Some(home) = home else {
            return Err(Error::not_found(
                "No monitor to bring the workspace home to",
            ));
        };
        let (home_shows, cursor) = if stream_to == Some(home.as_str()) {
            let p = self.0.platform.clone();
            let at = home.clone();
            blocking(move || {
                Ok((
                    p.windows.shown_workspace(&at).ok().flatten(),
                    p.windows.cursor_position().ok().flatten(),
                ))
            })
            .await
            .unwrap_or((None, None))
        } else {
            (None, None)
        };
        // Without the monitors, the stream's normal end: the pointer may be on the screen
        let after = monitors
            .as_deref()
            .map(|m| {
                Self::after_home(
                    m,
                    &home,
                    stream_to,
                    ws.stand_in.as_ref(),
                    home_shows.as_ref(),
                    cursor,
                )
            })
            .unwrap_or_else(|| AfterHome::Bring {
                to: stream_to.unwrap_or(&home).to_string(),
            });
        let id = ws.id.clone();
        let p = self.0.platform.clone();
        let to = home.clone();
        if let Err(e) = blocking(move || p.windows.move_workspace(&id, &to)).await {
            crate::hlog!(
                "pyrovision: couldn't move workspace {} home: {}",
                ws.id,
                e.full()
            );
            return Err(e);
        }
        // Best effort from here: the workspace is home.
        let id = ws.id.clone();
        let p = self.0.platform.clone();
        let _ = blocking(move || {
            let show = || {
                if let Err(e) = p.windows.show_workspace(&id) {
                    crate::hlog!("pyrovision: couldn't show workspace {id}: {}", e.full());
                }
            };
            let focus = |to: &str| {
                if let Err(e) = p.windows.focus_output(to) {
                    crate::hlog!("pyrovision: couldn't focus {to}: {}", e.full());
                }
            };
            match &after {
                AfterHome::Leave => {}
                AfterHome::Bring { to } => {
                    show();
                    focus(to);
                    if let Err(e) = p.windows.warp_cursor(to) {
                        crate::hlog!(
                            "pyrovision: couldn't move the pointer to {to}: {}",
                            e.full()
                        );
                    }
                }
                // The user's focus and pointer go back where they were (showing and the
                // refocus both warp the pointer)
                AfterHome::Show { refocus, cursor } => {
                    show();
                    if let Some(to) = refocus {
                        focus(to);
                    }
                    let (x, y) = *cursor;
                    if let Err(e) = p.windows.move_cursor(x, y) {
                        crate::hlog!("pyrovision: couldn't put the pointer back: {}", e.full());
                    }
                }
            }
            Ok(())
        })
        .await;
        if let Some(w) = self
            .0
            .rt
            .lock()
            .unwrap()
            .vd
            .as_mut()
            .and_then(|s| s.workspace.as_mut())
        {
            w.on_screen = false;
        }
        self.save_vd();
        self.clear_show_error();
        Ok(())
    }

    /// Put everything back, in order (§2.9): programs home (un-fullscreened), the workspace
    /// home, the screen removed, the state file cleared. With the lock held; idempotent.
    ///
    /// When the workspace can't come home or the screen can't be removed, the state stays
    /// (the workspace is never stranded on a removed output), Health says so and the
    /// reconcile tries again after `screen_grace`.
    pub(super) async fn restore_screen_locked(&self, why: &str) {
        // Before the programs go home: an app set to close its window isn't moved back
        self.settle_stream_end().await;
        self.restore_screen_unsettled(why).await;
    }

    /// [`Self::restore_screen_locked`] leaving what a stream's end owes (`end_owed`) as it
    /// is: for a reconnect's prepare that failed, which the engine follows with a stream or
    /// a release.
    async fn restore_screen_unsettled(&self, why: &str) {
        let had = self.0.rt.lock().unwrap().vd.is_some();
        let before = self.desk_before().await;
        // Any window on it (the desktop's workspace too): the output's removal can race an
        // X11 client still binding it; can't tell = assume so
        let p = self.0.platform.clone();
        let had_windows =
            blocking(move || Ok(p.windows.list()?.iter().any(|w| w.monitor == SCREEN_NAME)))
                .await
                .unwrap_or(true);
        let programs_went_home = self.restore_programs().await || had_windows;
        if let Err(e) = self.workspace_home(None).await {
            crate::hlog!("pyrovision: the workspace didn't move back: {}", e.full());
            self.restore_failed(format!("the workspace didn't move back: {}", e.cause()));
            return;
        }
        // Before the output goes: a returned program left with the keyboard focus would be
        // focused again by whatever handles the removal, which shows its workspace
        if let Some(before) = &before {
            self.desk_back(before).await;
        }
        if programs_went_home {
            // Let the programs settle on their monitor before their old output goes: an X11
            // game still binding it can take Xwayland down (Hyprland #15635;
            // game-screen-resize-crash.md §3 item 5). Narrows the race, doesn't close it.
            tokio::time::sleep(self.0.opts.screen_remove_delay).await;
        }
        let p = self.0.platform.clone();
        let removed = blocking(move || {
            if p.outputs.list()?.iter().any(|m| m.connector == SCREEN_NAME) {
                p.outputs.remove_virtual()?;
                return Ok(true);
            }
            Ok(false)
        })
        .await;
        let removed = match removed {
            Ok(r) => r,
            Err(e) => {
                crate::hlog!("pyrovision: the screen couldn't be removed: {}", e.full());
                self.restore_failed(format!("the display couldn't be removed: {}", e.cause()));
                return;
            }
        };
        // The removal itself moves the focus, and the desktop may react to it a moment later
        // (Omarchy refocuses the window it last saw focused, ~1 ms later); put the desk back
        // once more. Short: a desk switch or click by the user in this wait is undone too
        if let Some(before) = before.as_ref().filter(|_| removed) {
            let settle = self
                .0
                .opts
                .screen_remove_delay
                .min(Duration::from_millis(300));
            tokio::time::sleep(settle).await;
            self.desk_back(before).await;
        }
        self.0.rt.lock().unwrap().desk_focus = None;
        let was_failing = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd = None;
            rt.vd_desktop = false;
            rt.vd_idle_since = None;
            rt.vd_gen += 1;
            // Both: no workspace is left on a display that isn't there
            rt.vd_restore_error.take().is_some() | rt.vd_show_error.take().is_some()
        };
        self.save_vd();
        self.sync_screen_input(false, true).await;
        if had || removed {
            crate::hlog!("pyrovision: the screen is gone ({why})");
            self.emit(Event::Sources);
        }
        if was_failing {
            self.emit(Event::Config);
        }
    }

    fn restore_failed(&self, why: String) {
        crate::hlog!("pyrovision: couldn't put the desktop back: {why}; trying again later");
        {
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd_restore_error = Some(why);
            rt.vd_idle_since = Some(Instant::now());
        }
        self.save_vd();
        self.emit(Event::Config);
    }

    /// Guard 4: for a while after the screen appears, if a monitor that had a picture loses
    /// it, switch the stream to a lit monitor first (so it survives), then put everything
    /// back and remove the screen.
    fn watch_screen(&self, gen: u64, lit: Vec<String>) {
        if lit.is_empty() {
            return;
        }
        let host = self.clone();
        tokio::spawn(async move {
            let deadline = Instant::now() + host.0.opts.screen_watch;
            while Instant::now() < deadline {
                tokio::time::sleep(host.0.opts.screen_watch_poll).await;
                if host.0.rt.lock().unwrap().vd_gen != gen {
                    return;
                }
                let p = host.0.platform.clone();
                let Ok(now) = blocking(move || p.outputs.list()).await else {
                    continue;
                };
                let dark: Vec<String> = lit
                    .iter()
                    .filter(|c| {
                        now.iter()
                            .any(|m| &m.connector == *c && (m.width == 0 || m.height == 0))
                    })
                    .cloned()
                    .collect();
                if dark.is_empty() {
                    continue;
                }
                crate::hlog!(
                    "pyrovision: the screen blanked {}; removing it",
                    dark.join(", ")
                );
                let _guard = host.0.switch_lock.lock().await;
                if host.0.rt.lock().unwrap().vd_gen != gen {
                    return;
                }
                host.switch_engine_off_screen(&now, &dark).await;
                host.restore_screen_locked("a monitor went dark").await;
                return;
            }
        });
    }

    /// The stream to a lit physical monitor (the workspace's home first), when it captures
    /// the screen.
    async fn switch_engine_off_screen(&self, monitors: &[Monitor], dark: &[String]) {
        if !self.0.rt.lock().unwrap().streaming {
            return;
        }
        let home = self
            .0
            .rt
            .lock()
            .unwrap()
            .vd
            .as_ref()
            .and_then(|s| s.workspace.as_ref().map(|w| w.home.clone()));
        let lit: Vec<&Monitor> = monitors
            .iter()
            .filter(|m| !m.is_virtual && m.width > 0 && !dark.contains(&m.connector))
            .collect();
        let Some(target) = lit
            .iter()
            .find(|m| Some(&m.connector) == home.as_ref())
            .or_else(|| lit.first())
            .map(|m| (*m).clone())
        else {
            return;
        };
        match self.engine_name_for(&target).await {
            Ok(name) => {
                if let Err(e) = self.engine().switch_display(&name).await {
                    crate::hlog!(
                        "pyrovision: couldn't switch the stream to {name}: {}",
                        e.full()
                    );
                }
            }
            Err(e) => crate::hlog!("pyrovision: {}", e.full()),
        }
        let mut rt = self.0.rt.lock().unwrap();
        rt.selected = None;
        rt.vd_desktop = false;
    }

    // ------------------------------------------------------------ the stream's lifecycle

    /// Once per status tick (§2.9): adopt the screen while a stream runs; without one, put
    /// it back after `screen_grace` (at once when the Host has just started and the engine
    /// answers), and forget it when Hyprland lost it.
    pub(super) async fn reconcile_screen(&self, status: &Status) {
        let engine_running = status.engine.state == EngineState::Running;
        let (first, staged, has_state, orphan_check, gen) = {
            let mut rt = self.0.rt.lock().unwrap();
            let first = !rt.vd_started;
            rt.vd_started = true;
            if status.streaming {
                rt.vd_idle_since = None;
                rt.vd_orphan_checked = true;
                return;
            }
            let orphan_check = !rt.vd_orphan_checked && engine_running;
            if engine_running {
                rt.vd_orphan_checked = true;
            }
            (
                first,
                rt.staged,
                rt.vd.is_some(),
                orphan_check,
                rt.vd_prepare_gen,
            )
        };
        if staged || (!has_state && !orphan_check) {
            return;
        }
        let p = self.0.platform.clone();
        let Ok(mons) = blocking(move || p.outputs.list()).await else {
            return;
        };
        let exists = mons.iter().any(|m| m.connector == SCREEN_NAME);
        if !has_state {
            // A screen without a stream and nothing recorded, seen once the engine answers
            // after the Host starts: no invisible monitor
            if exists {
                let _guard = self.0.switch_lock.lock().await;
                let still = {
                    let rt = self.0.rt.lock().unwrap();
                    !rt.streaming && rt.vd.is_none() && rt.vd_prepare_gen == gen
                };
                if still {
                    self.restore_screen_locked("left without a stream").await;
                }
            }
            return;
        }
        if !exists {
            // Hyprland restarted (or the screen went another way): nothing to put back
            crate::hlog!("pyrovision: the screen vanished; forgetting its state");
            self.settle_stream_end().await;
            let mut rt = self.0.rt.lock().unwrap();
            rt.vd = None;
            rt.vd_desktop = false;
            rt.vd_idle_since = None;
            rt.moved.clear();
            rt.focus_owed = None;
            rt.desk_focus = None;
            rt.resume = None;
            drop(rt);
            self.save_vd();
            self.emit(Event::Sources);
            return;
        }
        let since = *self
            .0
            .rt
            .lock()
            .unwrap()
            .vd_idle_since
            .get_or_insert_with(Instant::now);
        if (first && engine_running) || since.elapsed() >= self.0.opts.screen_grace {
            let _guard = self.0.switch_lock.lock().await;
            {
                // Decided before the lock: a prepare or a stream since then wins
                let rt = self.0.rt.lock().unwrap();
                let idle_long = rt
                    .vd_idle_since
                    .is_none_or(|t| t.elapsed() >= self.0.opts.screen_grace);
                if rt.streaming
                    || rt.vd_prepare_gen != gen
                    || rt.vd.is_none()
                    || (!first && !idle_long)
                {
                    return;
                }
            }
            self.restore_screen_locked(if first {
                "a stream of an earlier run ended"
            } else {
                "no stream came"
            })
            .await;
        }
    }

    // ------------------------------------------------------------ "This TV's screen"

    /// `POST /v1/sources/select {"kind": "screen"}` (v1.10): back to the device's own
    /// screen with the workspace on it; programs go home. With the lock held.
    /// Refused at once where the engine captures one fixed screen (no wait, nothing made).
    pub(super) async fn select_screen_locked(&self, prefer: Option<&str>) -> Result<(String, u64)> {
        if self.0.platform.outputs.fixed_capture() {
            return Err(Error::conflict(
                "This PC has one monitor, so there's no other to switch to.",
            ));
        }
        if self.0.platform.outputs.engine_makes_virtual() {
            return Err(Error::bad_request(
                "On this PC the engine makes the device's display. It shows when the stream starts.",
            ));
        }
        let engine = self.engine();
        let session = engine.session().await?;
        if !session.streaming() {
            return Err(Error::no_session());
        }
        let info = match_tv_session(&session.sessions, prefer);
        let size = info
            .map(|i| (i.width, i.height, i.fps))
            .unwrap_or((0, 0, 0));
        let mut choice = self.screen_choice(prefer);
        if choice.policy == ScreenPolicy::Monitor {
            // Asked for explicitly: the device's own size
            choice.policy = ScreenPolicy::Match;
        }
        let mode = self.vd_mode(&choice, size, None);
        let p = self.0.platform.clone();
        let exists = blocking(move || p.outputs.list())
            .await?
            .iter()
            .any(|m| m.connector == SCREEN_NAME);
        if !exists {
            // Refused before anything moves (the guards again inside, a no-op by then)
            self.wake_then_wait().await?;
        }
        self.restore_programs().await;
        self.show_desktop_on_screen(mode, false, prefer.map(String::from), String::new())
            .await?;
        self.save_vd();
        let p = self.0.platform.clone();
        let screen = blocking(move || p.outputs.list())
            .await?
            .into_iter()
            .find(|m| m.connector == SCREEN_NAME)
            .ok_or_else(|| Error::internal("The device's display vanished"))?;
        let name = self.engine_name_for(&screen).await?;
        let before = engine.stats().await.map(|s| s.frames_sent).unwrap_or(0);
        if session.display.as_deref() != Some(name.as_str()) {
            engine.switch_display(&name).await?;
        }
        {
            let mut rt = self.0.rt.lock().unwrap();
            rt.selected = None;
            rt.staged = false;
            rt.foreground_owed = None;
            rt.vd_desktop = true;
        }
        Ok((name, before))
    }

    /// Before the stream goes to the monitor `to` (its connector): the workspace goes home,
    /// so the user sees their windows there, and focus and pointer follow the stream when
    /// they were on the screen; the screen stays (cheap) until the stream ends.
    pub(super) async fn leave_screen_desktop(&self, to: &str) {
        let _ = self.workspace_home(Some(to)).await;
        self.0.rt.lock().unwrap().vd_desktop = false;
    }

    /// v1.10 `screen` for `GET /v1/sources` and `status.screen`.
    pub(super) fn screen_state(&self, monitors: Option<&[Monitor]>) -> (bool, Option<ScreenMode>) {
        let rt = self.0.rt.lock().unwrap();
        // What the engine captures, as the last status poll read it
        let active = rt.streaming
            && rt
                .status
                .as_ref()
                .and_then(|s| s.source.as_ref())
                .is_some_and(|s| s.kind == SourceKind::Screen);
        let live = monitors
            .and_then(|ms| ms.iter().find(|m| m.connector == SCREEN_NAME))
            .map(|m| ScreenMode {
                width: m.width,
                height: m.height,
                refresh: m.refresh.round() as u32,
            });
        let mode = match monitors {
            Some(_) => live,
            None => rt.vd.as_ref().and_then(|s| s.mode).map(|m| ScreenMode {
                width: m.width,
                height: m.height,
                refresh: m.refresh,
            }),
        };
        (active, mode)
    }

    /// `screen.policy` and `screen.mode` as a device sees them (link `status.screen`, `GET
    /// /v1/sources`). A Host that makes no screen (GNOME and KDE for now) streams a PC monitor
    /// whatever is stored: `monitor` and no mode, so a device offers no screen choice there.
    pub(super) fn link_screen(
        &self,
        choice: &ScreenChoice,
        live: Option<ScreenMode>,
    ) -> (String, Option<ScreenMode>) {
        if !self.0.platform.outputs.makes_screen() {
            return (ScreenPolicy::Monitor.as_str().to_string(), None);
        }
        (
            choice.policy.as_str().to_string(),
            self.screen_mode_for(choice, live),
        )
    }

    /// `screen.mode` for a device: the screen's mode while it exists; under "fixed" the
    /// fixed mode even while it doesn't (the TV's 120 fps check reads it before launching).
    pub(super) fn screen_mode_for(
        &self,
        choice: &ScreenChoice,
        live: Option<ScreenMode>,
    ) -> Option<ScreenMode> {
        live.or_else(|| {
            (choice.policy == ScreenPolicy::Fixed).then(|| {
                let m = self.vd_mode(choice, (0, 0, 0), None);
                ScreenMode {
                    width: m.width,
                    height: m.height,
                    refresh: m.refresh,
                }
            })
        })
    }

    // ------------------------------------------------------------ settings

    /// Settings › Streaming: what devices see.
    pub async fn set_stream_screen(&self, s: StreamScreen) -> Result<()> {
        if s.refresh_cap != 120 && s.refresh_cap != 240 {
            return Err(Error::bad_request("The refresh cap is 120 or 240 Hz"));
        }
        if s.workspace.is_empty() {
            return Err(Error::bad_request("Which workspace: focused or a monitor"));
        }
        self.0.store.update(|c| {
            let notice = c.stream_screen.notice;
            c.stream_screen = StreamScreen { notice, ..s };
            c.screen.match_tv = c.stream_screen.policy == ScreenPolicy::Match;
        })?;
        self.emit(Event::Sources);
        self.emit(Event::Config);
        self.sync_engine_screen().await;
        Ok(())
    }

    /// A device row's own choice (`None`: follow the PC setting).
    pub async fn set_device_screen(
        &self,
        device_id: &str,
        screen: Option<crate::store::DeviceScreen>,
    ) -> Result<()> {
        if let Some(ds) = &screen {
            if ds.policy == ScreenPolicy::Fixed {
                if !SCREEN_PRESETS.contains(&[ds.width, ds.height]) {
                    return Err(Error::bad_request("Pick one of the listed sizes."));
                }
                if !FPS_CHOICES.contains(&ds.fps) {
                    return Err(Error::bad_request("Pick 30, 60 or 120 fps."));
                }
            }
        }
        let found = self.0.store.update(|c| {
            match c.devices.iter_mut().find(|d| d.device_id == device_id) {
                Some(d) => {
                    d.screen = screen;
                    true
                }
                None => false,
            }
        })?;
        if !found {
            return Err(Error::not_found("Unknown device"));
        }
        self.emit(Event::Pairing);
        self.sync_engine_screen().await;
        Ok(())
    }

    /// The one-time "Devices now get a screen at their own size" notice was read.
    pub fn dismiss_screen_notice(&self) -> Result<()> {
        self.0.store.update(|c| c.stream_screen.notice = false)?;
        self.emit(Event::Config);
        Ok(())
    }

    /// v1.10 `POST /v1/client/display`.
    /// Kept with the device too (written only when it changed), so the first program a TV
    /// picks after a Host restart, before it posts again, still gets its size.
    pub fn record_client_display(&self, device_id: &str, d: ClientDisplay) -> Result<()> {
        d.validate().map_err(Error::bad_request)?;
        self.keep_client_display(device_id, d)?;
        self.mark_knows_screen(device_id);
        self.emit(Event::Pairing);
        Ok(())
    }

    fn keep_client_display(&self, device_id: &str, d: ClientDisplay) -> Result<()> {
        self.0
            .client_displays
            .lock()
            .unwrap()
            .insert(device_id.to_string(), d.clone());
        let same = self.0.store.read(|c| {
            c.devices
                .iter()
                .any(|x| x.device_id == device_id && x.display.as_ref() == Some(&d))
        });
        if !same {
            self.0.store.update(|c| {
                if let Some(x) = c.devices.iter_mut().find(|x| x.device_id == device_id) {
                    x.display = Some(d.clone());
                }
            })?;
        }
        Ok(())
    }

    /// v1.11 `stream` in `POST /v1/sources/select`: the stream the device is about to start,
    /// taken as its recorded stream size (its panel and the rest stay).
    ///
    /// Taken for this run only until the select is accepted (`commit_intended_stream`;
    /// `revert_intended_stream` on a refusal). A hint that doesn't parse or validate is
    /// ignored, never a reason to refuse the select; the log gets its shape ([`hint_shape`])
    /// and the Host's own reason, never a value from it. `fps` is optional: the last
    /// one the device reported, else 60. Returns what to commit or revert.
    pub fn stage_intended_stream(
        &self,
        device_id: &str,
        hint: &serde_json::Value,
    ) -> Option<(Option<ClientDisplay>, ClientDisplay)> {
        let prev_live = self
            .0
            .client_displays
            .lock()
            .unwrap()
            .get(device_id)
            .cloned();
        let mut d = self.client_display_of(device_id).unwrap_or(ClientDisplay {
            panel: None,
            hdr: None,
            vrr: None,
            stream: None,
            pc_screen: None,
            desktop: None,
        });
        let num = |k: &str| hint.get(k).and_then(|v| v.as_u64());
        // Only the hint's shape is logged: a paired device can send any JSON, up to the
        // body limit
        let (Some(w), Some(h)) = (num("width"), num("height")) else {
            crate::hlog!(
                "pyrovision: ignoring a select's stream hint without a size: {}",
                hint_shape(hint)
            );
            return None;
        };
        // The rate the device last reported (this run's, else the saved one), else 60
        let last_fps = prev_live
            .as_ref()
            .and_then(|x| x.stream)
            .or_else(|| {
                self.0.store.read(|c| {
                    c.devices
                        .iter()
                        .find(|x| x.device_id == device_id)
                        .and_then(|x| x.display.as_ref().and_then(|x| x.stream))
                })
            })
            .map(|s| s.fps);
        let fps = match hint.get("fps") {
            None | Some(serde_json::Value::Null) => last_fps.unwrap_or(60.0),
            Some(v) => match v.as_f64() {
                Some(f) => f,
                None => {
                    crate::hlog!(
                        "pyrovision: ignoring a select's stream hint: {}",
                        hint_shape(hint)
                    );
                    return None;
                }
            },
        };
        d.stream = Some(crate::model::StreamMode {
            width: u32::try_from(w).unwrap_or(u32::MAX),
            height: u32::try_from(h).unwrap_or(u32::MAX),
            fps,
        });
        if let Err(e) = d.validate() {
            crate::hlog!(
                "pyrovision: ignoring a select's stream hint ({e}): {}",
                hint_shape(hint)
            );
            return None;
        }
        self.0
            .client_displays
            .lock()
            .unwrap()
            .insert(device_id.to_string(), d.clone());
        Some((prev_live, d))
    }

    /// The select went through: keep the hint with the device, unless the device posted
    /// its display meanwhile (that one is already kept).
    pub fn commit_intended_stream(
        &self,
        device_id: &str,
        staged: (Option<ClientDisplay>, ClientDisplay),
    ) {
        if self.0.client_displays.lock().unwrap().get(device_id) != Some(&staged.1) {
            return;
        }
        if let Err(e) = self.keep_client_display(device_id, staged.1) {
            crate::hlog!(
                "pyrovision: couldn't save the device's stream size: {}",
                e.full()
            );
        }
    }

    /// After the select: keep the hint (`ok`) or forget it.
    pub fn settle_intended_stream(
        &self,
        device_id: &str,
        staged: Option<(Option<ClientDisplay>, ClientDisplay)>,
        ok: bool,
    ) {
        if let Some(st) = staged {
            if ok {
                self.commit_intended_stream(device_id, st);
            } else {
                self.revert_intended_stream(device_id, st);
            }
        }
    }

    /// The select was refused: forget the hint, unless the device posted its display
    /// meanwhile (that one stays).
    pub fn revert_intended_stream(
        &self,
        device_id: &str,
        staged: (Option<ClientDisplay>, ClientDisplay),
    ) {
        let mut m = self.0.client_displays.lock().unwrap();
        if m.get(device_id) != Some(&staged.1) {
            return;
        }
        match staged.0 {
            Some(prev) => {
                m.insert(device_id.to_string(), prev);
            }
            None => {
                m.remove(device_id);
            }
        }
    }

    /// The device speaks link v1.10 (it posted `client/display` or selected the screen):
    /// it gets `{"kind": "screen"}` sources; others get the screen as a display.
    pub fn knows_screen(&self, device_id: &str) -> bool {
        self.0.store.read(|c| {
            c.devices
                .iter()
                .any(|d| d.device_id == device_id && d.knows_screen)
        })
    }

    pub fn mark_knows_screen(&self, device_id: &str) {
        if self.knows_screen(device_id) {
            return;
        }
        let _ = self.0.store.update(|c| {
            if let Some(d) = c.devices.iter_mut().find(|d| d.device_id == device_id) {
                d.knows_screen = true;
            }
        });
    }

    /// This run's report, else the one kept with the device.
    pub(super) fn client_display_of(&self, device_id: &str) -> Option<ClientDisplay> {
        let live = self
            .0
            .client_displays
            .lock()
            .unwrap()
            .get(device_id)
            .cloned();
        live.or_else(|| {
            // From an earlier run: the panel is the safer guess than an old stream size
            // (the TV may launch another size this time); a stream size only without one
            self.0.store.read(|c| {
                c.devices
                    .iter()
                    .find(|d| d.device_id == device_id)
                    .and_then(|d| d.display.clone())
                    .map(|mut d| {
                        if d.panel.is_some() {
                            d.stream = None;
                        }
                        d
                    })
            })
        })
    }

    // ------------------------------------------------------------ Linux engine hooks (§4.3)

    /// The engine package ships `display_prepare_cmd`/`display_release_cmd` (patch 0038),
    /// but its config is copied only on a first start, so an existing install gets them
    /// here, once (`HostConfig::engine_display_hooks`): removing them later by hand is the
    /// rollback, so they are never added again. `program` is the installed Host
    /// (`/usr/bin/pyrovision-host`). The engine takes them at its next start; the Host
    /// restarts it now when nothing streams. Returns whether it wrote them.
    pub async fn add_engine_display_hooks(&self, program: &str) -> Result<bool> {
        self.refuse_managed_outside()?;
        if self.0.platform.outputs.engine_makes_virtual()
            || self.0.store.read(|c| c.engine_display_hooks)
        {
            return Ok(false);
        }
        let _sync = self.0.engine_sync.lock().await;
        let engine = self.engine();
        let cfg = engine.config().await?;
        let has = |k: &str| {
            cfg.get(k)
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.trim().is_empty())
        };
        let mut changes = vec![];
        if !has("display_prepare_cmd") {
            changes.push((
                "display_prepare_cmd".to_string(),
                format!("{program} display prepare"),
            ));
        }
        if !has("display_release_cmd") {
            changes.push((
                "display_release_cmd".to_string(),
                format!("{program} display release"),
            ));
        }
        if !changes.is_empty() {
            crate::hlog!("pyrovision: adding the engine's display hooks");
            engine.update_config(&changes).await?;
        }
        self.0.store.update(|c| c.engine_display_hooks = true)?;
        if !changes.is_empty() && self.engine_idle().await {
            if let Err(e) = self.restart_engine().await {
                crate::hlog!(
                    "pyrovision: the engine takes its display hooks at its next start: {}",
                    e.full()
                );
            }
        }
        Ok(!changes.is_empty())
    }

    // ------------------------------------------------------------ Windows (§3.2)

    /// The engine config keys for the PC setting where the engine makes the screen.
    /// `monitor_name`: the engine's name for the chosen monitor.
    ///
    /// Pinned for games (decided 2026-11-01): `dd_config_revert_on_disconnect=false` (no revert under a running game
    /// when a TV drops), and `dd_paused_virtual_display_timeout_secs=0` written explicitly
    /// (the engine's display stays until the app quits; a plain Desktop stream is quit by
    /// the Host so the desk lights up). `adapter_name` is no longer written: unset, the
    /// engine takes the GPU with the most memory, and a changed one recreates the display
    /// on resume (§4, finding 5).
    pub fn engine_screen_config(
        s: &StreamScreen,
        fixed: &ScreenSettings,
        monitor_name: Option<&str>,
    ) -> Vec<(String, String)> {
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        let mut out = vec![
            kv(
                "virtual_display_mode",
                if s.policy == ScreenPolicy::Monitor {
                    "disabled"
                } else {
                    "per_client"
                },
            ),
            kv(
                "virtual_display_layout",
                // The engine's own Windows default (owner decision 2026-11-04): the monitor
                // stays on, the stream shows the desktop with the taskbar and programs open
                // there. The engine applies it to a virtual display under its default
                // preparation, as long as the config doesn't set dd_configuration_option.
                if s.keep_monitors_on {
                    "extended_primary"
                } else {
                    "exclusive"
                },
            ),
            kv("dd_virtual_display_scale", "-1"),
            kv("dd_config_revert_on_disconnect", "false"),
            kv("dd_paused_virtual_display_timeout_secs", "0"),
        ];
        if s.policy == ScreenPolicy::Fixed {
            out.push(kv("dd_resolution_option", "manual"));
            out.push(kv(
                "dd_manual_resolution",
                &format!("{}x{}", fixed.width, fixed.height),
            ));
            out.push(kv("dd_refresh_rate_option", "manual"));
            out.push(kv("dd_manual_refresh_rate", &fixed.fps.to_string()));
        } else {
            out.push(kv("dd_resolution_option", "auto"));
            out.push(kv("dd_refresh_rate_option", "auto"));
        }
        match (s.policy, monitor_name) {
            (ScreenPolicy::Monitor, Some(n)) => out.push(kv("output_name", n)),
            // A monitor the engine can't name now: whatever it streams stays
            (ScreenPolicy::Monitor, None) => {}
            // Out of monitor mode the monitor goes: an empty value takes the line out of the
            // engine's config, which then streams its own display (or, with none, the primary
            // monitor), as before any monitor was chosen
            _ => out.push(kv("output_name", "")),
        }
        out
    }

    /// Where the engine makes the screen (Windows): write the PC setting into its config
    /// and each device's own choice into its client record, only what differs. Restarts
    /// the engine when the config changed and nothing streams. Never while an app runs
    /// (§4 h: a layout or scale change then is a modeset under the game): it waits for the
    /// app to quit (`tick_engine_screen`). Only for our own engine service, running on this
    /// PC: an engine started by hand, with its own config, is left alone (written to and
    /// restarted by nobody but its user). Until that service answers the setting stays owed
    /// (it may be installed or started later). Errors are logged.
    pub async fn sync_engine_screen(&self) {
        if !self.0.platform.outputs.engine_makes_virtual() {
            return;
        }
        if let Some(why) = self.not_our_engine_service().await {
            self.owe_engine_sync(
                format!("the engine's screen setting isn't written: {why}"),
                Some(ENGINE_SYNC_RETRY),
            );
            return;
        }
        if let Err(e) = self.sync_engine_screen_inner().await {
            crate::hlog!(
                "pyrovision: couldn't configure the engine's screen: {}",
                e.full()
            );
        }
    }

    /// `tick_engine_screen` writes the screen setting later: not before `after`, unless the
    /// engine stops answering in between. A reason is logged once, not at every try.
    fn owe_engine_sync(&self, why: String, after: Option<Duration>) {
        let new = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.engine_sync_pending = !self.0.platform.engine.managed_outside();
            rt.engine_sync_retry_at = after.map(|d| Instant::now() + d);
            let new = rt.engine_sync_why.as_ref() != Some(&why);
            rt.engine_sync_why = Some(why.clone());
            new
        };
        if new {
            crate::hlog!("pyrovision: {why}");
        }
    }

    /// Why the engine the Host talks to isn't our engine service on this PC, which alone
    /// the Host configures and restarts; `None` when it is (installed and running: another
    /// engine can't hold its port then).
    async fn not_our_engine_service(&self) -> Option<String> {
        if self.0.platform.engine.managed_outside() {
            return Some("the engine is managed outside Pyrovision".into());
        }
        let p = self.0.platform.clone();
        let Ok(s) = blocking(move || Ok(p.engine.status())).await else {
            return Some("the engine service's state can't be read".into());
        };
        if !s.installed {
            Some("Pyrovision Engine isn't installed as a service (an engine started by hand keeps its own config)".into())
        } else if !s.active {
            Some(format!(
                "the {} service isn't running (an engine started by hand keeps its own config)",
                s.name
            ))
        } else {
            None
        }
    }

    /// Nothing streams, as the engine itself says (not the last poll); unknown is busy.
    async fn engine_idle(&self) -> bool {
        matches!(self.engine().session().await, Ok(s) if !s.streaming())
    }

    /// What a write of the engine's screen setting and its restart wait for now, and when to
    /// look again (`None`: at the next tick).
    async fn engine_sync_waits_for(&self) -> Option<(String, Option<Duration>)> {
        let engine = self.engine();
        let busy = |what: &str| {
            let why = format!("the engine's screen setting waits for {what}");
            Some((why, None))
        };
        let unknown = |e: Error| {
            let why = format!("couldn't configure the engine's screen: {}", e.full());
            Some((why, Some(ENGINE_SYNC_RETRY)))
        };
        match engine.session().await {
            Ok(s) if s.streaming() || s.app.is_some() => return busy("the app to quit"),
            Ok(_) => {}
            Err(e) => return unknown(e),
        }
        // The engine keeps them in memory: a restart loses them. It drops one nobody finishes
        match engine.pending_pairings().await {
            Ok(p) if !p.is_empty() => busy("a pairing to finish"),
            Ok(_) => None,
            Err(e) if crate::engine::is_no_route(&e) => None,
            Err(e) => unknown(e),
        }
    }

    async fn sync_engine_screen_inner(&self) -> Result<()> {
        let _sync = self.0.engine_sync.lock().await;
        let engine = self.engine();
        let busy = match engine.session().await {
            Ok(s) => s.streaming() || s.app.is_some(),
            // An engine that doesn't answer: its config call fails below anyway
            Err(_) => false,
        };
        if busy {
            self.owe_engine_sync(
                "the engine's screen setting waits for the app to quit".into(),
                None,
            );
            return Ok(());
        }
        let (setting, fixed, devices) = self
            .0
            .store
            .read(|c| (c.stream_screen.clone(), c.screen, c.devices.clone()));
        let snap = self.snapshot().await.ok();
        let monitor_name = match (&snap, setting.policy) {
            (Some(snap), ScreenPolicy::Monitor) => {
                match Self::chosen_monitor(snap, setting.monitor.as_deref()) {
                    Some(m) => self.engine_name_for(&m).await.ok(),
                    None => None,
                }
            }
            _ => None,
        };
        let want = Self::engine_screen_config(&setting, &fixed, monitor_name.as_deref());
        let cfg = match engine.config().await {
            Ok(cfg) => cfg,
            Err(e) => {
                self.owe_engine_sync(
                    format!("couldn't configure the engine's screen: {}", e.full()),
                    Some(ENGINE_SYNC_RETRY),
                );
                return Ok(());
            }
        };
        // (An adapter the user chose in the engine's own settings stays: never written.)
        let changes = config_changes(want, &cfg);
        let restart_owed = self.0.rt.lock().unwrap().engine_sync_restart;
        if !changes.is_empty() || restart_owed {
            if let Some((why, after)) = self.engine_sync_waits_for().await {
                self.owe_engine_sync(why, after);
                return Ok(());
            }
        }
        // Owed no more, also when a step after the write fails: trying again then could
        // restart the engine over and over
        self.0.rt.lock().unwrap().engine_sync_pending = false;
        if !changes.is_empty() {
            if let Err(e) = engine.update_config(&changes).await {
                self.owe_engine_sync(
                    format!("couldn't configure the engine's screen: {}", e.full()),
                    Some(ENGINE_SYNC_RETRY),
                );
                return Ok(());
            }
            crate::hlog!(
                "pyrovision: engine screen config: {}",
                changes
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !changes.is_empty() || restart_owed {
            // Asked again: an app or a pairing may have started since
            if let Some((why, after)) = self.engine_sync_waits_for().await {
                self.0.rt.lock().unwrap().engine_sync_restart = true;
                self.owe_engine_sync(why, after);
                return Ok(());
            }
            self.0.rt.lock().unwrap().engine_sync_restart = false;
            crate::hlog!("pyrovision: restarting the engine service for its screen setting");
            if let Err(e) = self.restart_engine().await {
                crate::hlog!(
                    "pyrovision: the engine takes the screen setting at its next start: {}",
                    e.full()
                );
            }
        }
        self.0.rt.lock().unwrap().engine_sync_why = None;
        for d in devices {
            let Some(uuid) = d.engine_client_uuid.clone() else {
                continue;
            };
            let choice = Self::choice_of(&HostConfig::default(), Some(&d));
            let (vd_mode, display_mode, output) = match &d.screen {
                None => (String::new(), String::new(), String::new()),
                Some(ds) => match ds.policy {
                    ScreenPolicy::Match => ("per_client".into(), String::new(), String::new()),
                    ScreenPolicy::Fixed => {
                        let (w, h, fps) = choice.fixed;
                        ("per_client".into(), format!("{w}x{h}x{fps}"), String::new())
                    }
                    ScreenPolicy::Monitor => {
                        let name = match &snap {
                            Some(snap) => match Self::chosen_monitor(snap, ds.monitor.as_deref()) {
                                Some(m) => self.engine_name_for(&m).await.unwrap_or_default(),
                                None => String::new(),
                            },
                            None => String::new(),
                        };
                        ("disabled".into(), String::new(), name)
                    }
                },
            };
            match engine
                .update_client_display(&uuid, &vd_mode, &display_mode, &output)
                .await
            {
                Ok(_) => {}
                // Unpaired in the engine's own UI, say: the others still get theirs
                Err(e) if e.code == crate::error::Code::NotFound => {
                    crate::hlog!("pyrovision: {} ({})", e.full(), d.device_name);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// The settings of `want` that the engine's config `cfg` (`GET /api/config`: only the lines its
/// file has) doesn't hold yet. A setting that isn't there reads as empty, so an empty value is
/// written only to take a line out.
fn config_changes(
    want: Vec<(String, String)>,
    cfg: &serde_json::Map<String, serde_json::Value>,
) -> Vec<(String, String)> {
    want.into_iter()
        .filter(|(k, v)| {
            let have = match cfg.get(k) {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            };
            have != *v
        })
        .collect()
}

/// A select's `stream` hint for the log, as its shape only: the JSON type of each field the
/// Host reads, and how many others there are (their names are the device's, never shown).
/// A paired device can send anything there, so nothing it wrote reaches the log.
fn hint_shape(hint: &serde_json::Value) -> String {
    use serde_json::Value;
    let kind = |v: &Value| match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let Value::Object(map) = hint else {
        return kind(hint).to_string();
    };
    let known = ["width", "height", "fps"];
    let fields: Vec<String> = known
        .iter()
        .map(|k| format!("{k}: {}", map.get(*k).map_or("missing", kind)))
        .collect();
    let others = map.keys().filter(|k| !known.contains(&k.as_str())).count();
    format!("{{{}, {others} other fields}}", fields.join(", "))
}

/// What `workspace_home` does after the move (`after_home`).
#[derive(Debug, Clone, PartialEq)]
enum AfterHome {
    /// Nothing more: the user isn't on the screen.
    Leave,
    /// Show it, focus this monitor and put the pointer there.
    Bring { to: String },
    /// Show it (home showed the empty stand-in and the stream goes there), then give the
    /// focus back to this monitor and put the pointer back at `cursor`, where it was.
    Show {
        refocus: Option<String>,
        cursor: (i64, i64),
    },
}

/// The desk before programs go home from the screen (`Host::desk_before`).
#[derive(Debug, Clone)]
struct DeskBefore {
    monitors: Vec<Monitor>,
    /// The pointer, when a desk monitor had the focus.
    cursor: Option<(i64, i64)>,
    /// The programs going home.
    returned: Vec<String>,
}

/// What puts the desk back after programs went home (`Host::desk_back_plan`).
#[derive(Debug, Clone, PartialEq)]
struct DeskBack {
    /// Monitor, workspace: shown again, in order.
    show: Vec<(String, String)>,
    /// The monitor that gets the keyboard focus, last.
    focus: Option<String>,
    /// The focus goes back to the user's monitor: the pointer goes back where it was too.
    restore_cursor: bool,
}

// ---------------------------------------------------------------- Windows after the stream

impl Host {
    /// Once per status tick where the engine makes the screen (Windows; decided
    /// 2026-11-01), from what the status just read:
    /// - Desktop running with no stream (after a stream, or found at Host start) starts a
    ///   grace; once it ran out with no engine session at all (a TV resuming starts it
    ///   again), Desktop is quit so the engine's display goes and the desk lights up, unless
    ///   a program may still be on that display (`what_keeps_desktop`): removing it under
    ///   a game can crash the game. A kept Desktop is checked every tick and quit once all
    ///   those programs have exited;
    /// - in the exclusive layout, while any app keeps the display with no stream, the tray
    ///   says the PC's screens are off and the hotkey stays, so the desk can stop it;
    /// - once no app runs, the display is gone: programs the Host moved go home, and a
    ///   screen setting saved meanwhile is written.
    pub(super) async fn tick_engine_screen(&self, status: &Status) {
        if !self.0.platform.outputs.engine_makes_virtual() {
            return;
        }
        let (app, has_sessions) = {
            let rt = self.0.rt.lock().unwrap();
            (rt.engine_app.clone(), rt.engine_has_sessions)
        };
        let desktop = app
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("Desktop"));
        if status.streaming {
            let mut rt = self.0.rt.lock().unwrap();
            rt.win_stream_ended = None;
            rt.desktop_kept = None;
        } else if status.engine.running && desktop {
            self.tick_desktop(has_sessions).await;
        }
        // What keeps the PC's screens off now (any app, Desktop's grace included)
        let off = if status.streaming || !status.engine.running || !self.exclusive_layout() {
            None
        } else if desktop {
            Some(
                self.0
                    .rt
                    .lock()
                    .unwrap()
                    .desktop_kept
                    .as_ref()
                    .map_or_else(|| "Desktop".to_string(), |k| k.name.clone()),
            )
        } else {
            app.clone()
        };
        let changed = {
            let mut rt = self.0.rt.lock().unwrap();
            if app.is_none() {
                rt.desktop_kept = None;
                rt.win_stream_ended = None;
            }
            std::mem::replace(&mut rt.screens_off_for, off.clone()) != off
        };
        if app.is_none() && self.0.rt.lock().unwrap().desktop_since.take().is_some() {
            self.save_desktop_since();
        }
        if changed {
            if let Some(name) = &off {
                crate::hlog!("pyrovision: {name} keeps the TV's screen; the PC's screens stay off until it quits");
            }
            self.emit(Event::Config);
            self.emit(Event::Sources);
        }
        if !status.engine.running {
            // What answers next may be our service, just installed or started
            let mut rt = self.0.rt.lock().unwrap();
            rt.engine_sync_retry_at = None;
            // Its next start takes what is written
            rt.engine_sync_restart = false;
        }
        if status.streaming || !status.engine.running || app.is_some() {
            return;
        }
        // No app: the engine's display is gone
        let (has_state, pending) = {
            let rt = self.0.rt.lock().unwrap();
            (
                !rt.moved.is_empty() || rt.vd.is_some(),
                rt.engine_sync_pending
                    && rt.engine_sync_retry_at.is_none_or(|t| Instant::now() >= t),
            )
        };
        if has_state {
            let _guard = self.0.switch_lock.lock().await;
            self.restore_screen_locked("the engine's display went")
                .await;
        }
        if pending {
            self.sync_engine_screen().await;
        }
    }

    /// Desktop running with no stream: its grace, then quit it or keep it for a game.
    async fn tick_desktop(&self, has_sessions: bool) {
        let kept = {
            let mut rt = self.0.rt.lock().unwrap();
            if has_sessions {
                // A TV in the middle of resuming: the grace starts again
                rt.win_stream_ended = Some(Instant::now());
                return;
            }
            if rt.desktop_kept.is_none() && rt.win_stream_ended.is_none() {
                // Found with no stream (the Host started after it, say): a grace too
                rt.win_stream_ended = Some(Instant::now());
            }
            rt.desktop_kept.clone()
        };
        if let Some(k) = kept {
            // Kept: whether those same processes still run (not the full test again)...
            let p = self.0.platform.clone();
            let (progs, steam) = (k.progs.clone(), k.steam.clone());
            let (alive, steam_on) = blocking(move || {
                let alive = p.windows.still_running(&progs);
                let steam_on = steam.is_some() && p.windows.steam_game().is_some();
                Ok((alive, steam_on))
            })
            .await
            .unwrap_or((k.progs.clone(), k.steam.is_some()));
            let all_there = alive.len() == k.progs.len() && steam_on == k.steam.is_some();
            // Windows that couldn't be read: look again, but not more than every few seconds
            let recheck_due = k.recheck && {
                let mut rt = self.0.rt.lock().unwrap();
                let due = rt
                    .desktop_recheck_at
                    .is_none_or(|t| t.elapsed() >= RECHECK_EVERY);
                if due {
                    rt.desktop_recheck_at = Some(Instant::now());
                }
                due
            };
            let still = if k.recheck && !recheck_due && all_there {
                Some(k)
            } else if recheck_due || !all_there {
                // ...and when one ended (a launcher handing off to the game, say) or the
                // windows couldn't be read, the full test once more before quitting
                self.what_keeps_desktop().await
            } else {
                Some(k)
            };
            match still {
                Some(k) => self.0.rt.lock().unwrap().desktop_kept = Some(k),
                None => {
                    crate::hlog!("pyrovision: the games on the TV's screen have ended");
                    self.0.rt.lock().unwrap().desktop_kept = None;
                    self.quit_desktop().await;
                }
            }
            return;
        }
        let due = self
            .0
            .rt
            .lock()
            .unwrap()
            .win_stream_ended
            .is_some_and(|t| t.elapsed() >= self.0.opts.screen_grace);
        if !due {
            return;
        }
        self.0.rt.lock().unwrap().win_stream_ended = None;
        match self.what_keeps_desktop().await {
            Some(k) => {
                crate::hlog!(
                    "pyrovision: {} may still run on the TV's screen; keeping it",
                    k.name
                );
                self.0.rt.lock().unwrap().desktop_kept = Some(k);
            }
            None => self.quit_desktop().await,
        }
    }

    async fn quit_desktop(&self) {
        crate::hlog!("pyrovision: quitting Desktop so the PC's screens come back");
        // Decided from the last poll: the engine ends it only if still no stream runs or starts
        match self.engine().close_app_if_idle().await {
            Ok(true) => {}
            Ok(false) => {
                crate::hlog!("pyrovision: Desktop stays: a stream started meanwhile")
            }
            Err(e) => crate::hlog!("pyrovision: couldn't quit Desktop: {}", e.full()),
        }
    }

    /// Windows: the games that may still run on the engine's display after a Desktop
    /// stream, so Desktop stays. Owner decision (2026-11-01): only game-like programs count
    /// (`Windows::game_like`: a window filling the engine's display, or busy on the GPU's 3D
    /// engine) and Steam's running game; browsers, chat apps and Explorer never keep the
    /// PC's screens off, and an idle windowed game may lose its display. Candidates:
    /// windows the Host moved or launched, the full-screen foreground window (under Keep-on
    /// only one on the engine's display), under Keep-on any window on the engine's display,
    /// and under the exclusive layout every program with a window started since the Desktop
    /// stream did. Windows that can't be read: keep, and look again next tick.
    async fn what_keeps_desktop(&self) -> Option<KeptFor> {
        let (ids, since) = {
            let rt = self.0.rt.lock().unwrap();
            let ids: Vec<String> = rt
                .moved
                .keys()
                .chain(rt.app_windows.keys())
                .cloned()
                .collect();
            // Unknown (the Host started after the stream): every program counts
            (ids, rt.desktop_since.unwrap_or(std::time::UNIX_EPOCH))
        };
        let keep_on = !self.exclusive_layout();
        let p = self.0.platform.clone();
        let found = blocking(move || {
            let mut cands: Vec<RunningProgram> = vec![];
            // One entry per process; a known start time is kept whichever source had it
            let add = |pr: RunningProgram, cands: &mut Vec<RunningProgram>| match cands
                .iter_mut()
                .find(|x| x.pid == pr.pid)
            {
                Some(x) => {
                    if x.started.is_none() {
                        x.started = pr.started;
                    }
                }
                None => cands.push(pr),
            };
            let mut recheck = false;
            match p.windows.list() {
                Ok(ws) => {
                    for w in &ws {
                        let mine = ids.contains(&w.id);
                        let on_tv =
                            keep_on && w.monitor == SCREEN_NAME && w.title != "Program Manager";
                        if mine || on_tv {
                            let name = if w.app_name.is_empty() {
                                w.app.clone()
                            } else {
                                w.app_name.clone()
                            };
                            let pr = RunningProgram {
                                pid: w.pid,
                                name,
                                started: None,
                            };
                            add(pr, &mut cands);
                        }
                    }
                }
                Err(_) => recheck = true,
            }
            if let Some((pr, on_tv)) = p.windows.foreground_fullscreen() {
                if !keep_on || on_tv {
                    add(pr, &mut cands);
                }
            }
            if !keep_on {
                match p.windows.programs_started_since(since) {
                    Ok(list) => {
                        for pr in list {
                            add(pr, &mut cands);
                        }
                    }
                    Err(_) => recheck = true,
                }
            }
            // The owner's game-like rule, under both layouts since Keep-on's display is the
            // primary (2026-11-04): a browser opened from the TV lands on it, and any window
            // keeping Desktop would keep the desk's primary on a display nobody sees
            let progs = p.windows.game_like(&cands);
            Ok((progs, p.windows.steam_game(), recheck))
        })
        .await;
        let (progs, steam, recheck) = match found {
            Ok(f) => f,
            // Can't tell: keep, and look again next tick
            Err(_) => (vec![], None, true),
        };
        if progs.is_empty() && steam.is_none() && !recheck {
            return None;
        }
        let name = progs
            .first()
            .map(|p| p.name.clone())
            .or_else(|| steam.as_ref().map(|s| s.name.clone()))
            .unwrap_or_else(|| "A program".to_string());
        Some(KeptFor {
            name,
            progs,
            steam,
            recheck,
        })
    }

    // ------------------------------------------------------------ Windows: Desktop's start

    /// The Desktop stream's start time, kept in the state directory so a Host restart
    /// mid-stream still knows it (`desktop-since.json`).
    pub(super) fn save_desktop_since(&self) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        let path = dir.join(DESKTOP_SINCE_FILE);
        let since = self.0.rt.lock().unwrap().desktop_since;
        match since.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
            Some(d) => {
                let _ = std::fs::create_dir_all(&dir);
                let body = serde_json::json!({ "since_unix_ms": d.as_millis() as u64 });
                if let Err(e) = std::fs::write(&path, body.to_string()) {
                    crate::hlog!("pyrovision: can't write {DESKTOP_SINCE_FILE}: {e}");
                }
            }
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    pub(super) fn load_desktop_since(&self) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        let Ok(body) = std::fs::read(dir.join(DESKTOP_SINCE_FILE)) else {
            return;
        };
        let ms = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["since_unix_ms"].as_u64());
        if let Some(ms) = ms {
            self.0.rt.lock().unwrap().desktop_since =
                Some(std::time::UNIX_EPOCH + Duration::from_millis(ms));
        }
    }

    /// Windows: a full-screen game in the foreground on a PC monitor (v1.11
    /// `status.fullscreen_game`), with whether a stream would turn that monitor off.
    pub(super) async fn fullscreen_game(&self) -> Option<crate::model::FullscreenGame> {
        let p = self.0.platform.clone();
        let mut g = blocking(move || Ok(p.windows.fullscreen_game()))
            .await
            .ok()
            .flatten()?;
        g.screens_turn_off =
            self.exclusive_layout() && self.screen_choice(None).policy != ScreenPolicy::Monitor;
        Some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stream_hint_is_logged_as_its_shape_only() {
        // Made-up values, never a real secret
        let hint = json!({
            "width": "tok-secret-1",
            "height": 1080,
            "secret-key-2": "x".repeat(4096),
        });
        let s = hint_shape(&hint);
        assert_eq!(
            s,
            "{width: string, height: number, fps: missing, 1 other fields}"
        );
        assert_eq!(hint_shape(&json!("tok-secret-3")), "string");
        assert_eq!(hint_shape(&json!([1, 2])), "array");
    }

    fn output_name(policy: ScreenPolicy, monitor: Option<&str>) -> Option<String> {
        let s = StreamScreen {
            policy,
            ..StreamScreen::default()
        };
        Host::engine_screen_config(&s, &ScreenSettings::default(), monitor)
            .into_iter()
            .find(|(k, _)| k == "output_name")
            .map(|(_, v)| v)
    }

    #[test]
    fn leaving_monitor_mode_clears_the_engines_monitor() {
        assert_eq!(
            output_name(ScreenPolicy::Monitor, Some("DP-2")).as_deref(),
            Some("DP-2")
        );
        // A monitor the engine can't name now: left as it is
        assert_eq!(output_name(ScreenPolicy::Monitor, None), None);
        for policy in [ScreenPolicy::Match, ScreenPolicy::Fixed] {
            assert_eq!(output_name(policy, None).as_deref(), Some(""));
            assert_eq!(output_name(policy, Some("DP-2")).as_deref(), Some(""));
        }
    }

    #[test]
    fn an_empty_setting_is_written_only_to_take_a_line_out() {
        let want = |v: &str| vec![("output_name".to_string(), v.to_string())];
        let cfg = |v: serde_json::Value| v.as_object().unwrap().clone();
        // The engine lists only its file's lines: no line is already empty
        assert!(config_changes(want(""), &cfg(json!({}))).is_empty());
        assert_eq!(
            config_changes(want(""), &cfg(json!({"output_name": "DP-2"}))),
            want("")
        );
        assert_eq!(config_changes(want("DP-2"), &cfg(json!({}))), want("DP-2"));
        assert!(config_changes(want("DP-2"), &cfg(json!({"output_name": "DP-2"}))).is_empty());
        // Numbers and booleans as the engine writes them
        let n = vec![("dd_virtual_display_scale".to_string(), "-1".to_string())];
        assert!(config_changes(n, &cfg(json!({"dd_virtual_display_scale": -1}))).is_empty());
    }

    /// DP-1 shows `ws1`, DP-2 shows `ws2`, the screen (when `screen`) shows 21; `focus` has
    /// the keyboard.
    fn desk(ws1: &str, ws2: &str, screen: bool, focus: &str) -> Vec<Monitor> {
        let m = |c: &str, ws: &str, virt: bool| Monitor {
            connector: c.into(),
            width: 2560,
            height: 1440,
            is_virtual: virt,
            focused: c == focus,
            active_workspace: ws.into(),
            ..Default::default()
        };
        let mut v = vec![m("DP-1", ws1, false), m("DP-2", ws2, false)];
        if screen {
            v.push(m(SCREEN_NAME, "21", true));
        }
        v
    }

    fn plan(
        before: &[Monitor],
        now: &[Monitor],
        focused: Option<&str>,
        desk_focus: Option<&str>,
    ) -> DeskBack {
        Host::desk_back_plan(before, now, focused, &["win:0x9".to_string()], desk_focus)
    }

    #[test]
    fn a_quiet_return_dispatches_nothing() {
        // The user's focus on the desk, nothing changed, another window focused
        let before = desk("1", "11", true, "DP-2");
        let now = desk("1", "11", true, "DP-2");
        let p = plan(&before, &now, Some("win:0x11"), Some("DP-2"));
        assert_eq!(p.show, Vec::<(String, String)>::new());
        assert_eq!(p.focus, None);
        // The program's home workspace was showing: it stays shown
        let before = desk("9", "11", true, "DP-2");
        assert_eq!(plan(&before, &before, None, None).focus, None);
    }

    #[test]
    fn the_screens_focus_goes_back_to_the_desk_monitor_it_was_taken_from() {
        let before = desk("1", "11", true, SCREEN_NAME);
        let p = plan(&before, &before, Some("win:0x9"), Some("DP-2"));
        assert_eq!(p.show, Vec::<(String, String)>::new());
        assert_eq!(p.focus.as_deref(), Some("DP-2"));
        assert!(!p.restore_cursor);
        // Not known (a restarted Host): a lit desk monitor
        let p = plan(&before, &before, Some("win:0x9"), None);
        assert_eq!(p.focus.as_deref(), Some("DP-1"));
        // Already there after the removal: nothing more
        let now = desk("1", "11", false, "DP-2");
        assert_eq!(
            plan(&before, &now, Some("win:0x11"), Some("DP-2")).focus,
            None
        );
    }

    /// Live 2026-11-16: the returned program kept the focus and the output's removal showed
    /// its workspace 9 on DP-1 with the focus there.
    #[test]
    fn a_monitor_switched_by_the_return_shows_its_workspace_again() {
        let before = desk("1", "11", true, "DP-2");
        let now = desk("9", "11", false, "DP-1");
        let p = plan(&before, &now, Some("win:0x9"), Some("DP-1"));
        assert_eq!(p.show, vec![("DP-1".to_string(), "1".to_string())]);
        // The user's own focus wins over the one the Host took
        assert_eq!(p.focus.as_deref(), Some("DP-2"));
        assert!(p.restore_cursor);
    }

    #[test]
    fn a_returned_program_holding_the_focus_loses_it_to_the_desk() {
        // The desk monitor is focused, but the program moved away silently kept the keyboard
        let before = desk("1", "11", true, "DP-2");
        let p = plan(&before, &before, Some("win:0x9"), None);
        assert_eq!(p.focus.as_deref(), Some("DP-2"));
        assert_eq!(p.show, Vec::<(String, String)>::new());
    }

    /// Windows' monitors report no focus and no workspace: nothing is focused
    #[test]
    fn monitors_that_report_no_focus_get_none() {
        let blank = |ms: Vec<Monitor>| -> Vec<Monitor> {
            ms.into_iter()
                .map(|m| Monitor {
                    focused: false,
                    active_workspace: String::new(),
                    ..m
                })
                .collect()
        };
        let before = blank(desk("1", "11", true, "DP-2"));
        let now = blank(desk("1", "11", false, "DP-2"));
        let p = plan(&before, &now, None, None);
        assert_eq!(p.show, Vec::<(String, String)>::new());
        assert_eq!(p.focus, None);
    }

    #[test]
    fn a_monitor_gone_from_the_desk_is_left_out() {
        let before = desk("1", "11", true, "DP-2");
        let now: Vec<Monitor> = desk("1", "12", false, "DP-1")
            .into_iter()
            .filter(|m| m.connector != "DP-2")
            .collect();
        let p = plan(&before, &now, None, None);
        assert_eq!(p.show, Vec::<(String, String)>::new());
        // DP-1 is focused already
        assert_eq!(p.focus, None);
    }
}
