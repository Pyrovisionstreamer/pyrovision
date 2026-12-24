//! The desk/TV pointer shortcut while the Pyrovision screen exists (Linux and Windows):
//! `pyrovision-host screen desk|tv|toggle`, the tray item, and on Windows' Keep-on layout
//! the pointer onto the engine's display at the stream's start and back at its end. A child
//! module of `host`, so it shares that module's private state.

use super::*;
use crate::platform::{PointerSide, ShortcutSpec, ShortcutState};

impl Host {
    /// The shortcut belongs: Linux while the Host's screen exists; Windows while a stream
    /// runs with the engine's display, and under the exclusive layout while an app keeps the
    /// PC's screens off after the stream (the desk's only way back then: a press stops it).
    fn shortcut_wanted(&self, status: &Status) -> bool {
        if self.0.platform.outputs.engine_makes_virtual() {
            (status.streaming && status.screen.as_ref().is_some_and(|s| s.mode.is_some()))
                || (!status.streaming && self.0.rt.lock().unwrap().screens_off_for.is_some())
        } else {
            self.0.rt.lock().unwrap().vd.is_some()
        }
    }

    /// Windows' exclusive layout: the desk monitors are off during a stream.
    pub(super) fn exclusive_layout(&self) -> bool {
        self.0.platform.outputs.engine_makes_virtual()
            && !self.0.store.read(|c| c.stream_screen.keep_monitors_on)
    }

    /// The physical monitor the pointer goes back to: the moved workspace's home, else the
    /// focused one, else the leftmost.
    async fn desk_output(&self) -> String {
        let home = self
            .0
            .rt
            .lock()
            .unwrap()
            .vd
            .as_ref()
            .and_then(|s| s.workspace.as_ref().map(|w| w.home.clone()));
        let p = self.0.platform.clone();
        let mons = blocking(move || p.outputs.list()).await.unwrap_or_default();
        let mut phys = Self::physical(&mons);
        phys.sort_by_key(|m| (m.x, m.y));
        home.filter(|h| phys.iter().any(|m| &m.connector == h))
            .or_else(|| phys.iter().find(|m| m.focused).map(|m| m.connector.clone()))
            .or_else(|| phys.first().map(|m| m.connector.clone()))
            .unwrap_or_default()
    }

    /// Once per status tick (and right after the screen is made or removed, `force`):
    /// register the shortcut while it belongs, check it every `shortcut_check` (a
    /// Hyprland reload drops run-time binds; the Host doesn't follow Hyprland's events, so
    /// this check puts it back), remove it when it no longer does.
    pub(super) async fn sync_screen_input(&self, want: bool, force: bool) {
        let had = self.0.rt.lock().unwrap().shortcut.clone();
        if !want {
            if had.is_none() {
                // Once after the Host starts: a bind and pins a crashed or restarted Host
                // left (only ours, known by the bind's description)
                let first =
                    !std::mem::replace(&mut self.0.rt.lock().unwrap().shortcut_cleaned, true);
                if first {
                    let p = self.0.platform.clone();
                    let _ = blocking(move || p.windows.remove_screen_shortcut()).await;
                }
                return;
            }
            self.0.rt.lock().unwrap().shortcut = None;
            let keep_on =
                self.0.platform.outputs.engine_makes_virtual() && !self.exclusive_layout();
            let desk = self.desk_output().await;
            let p = self.0.platform.clone();
            let _ = blocking(move || {
                if keep_on {
                    // Windows Keep-on: back to where the pointer was on the desk
                    if let Err(e) = p.windows.move_pointer(PointerSide::Desk, &desk) {
                        crate::hlog!("pyrovision: couldn't bring the pointer back: {}", e.full());
                    }
                }
                if let Err(e) = p.windows.remove_screen_shortcut() {
                    crate::hlog!("pyrovision: couldn't remove the shortcut: {}", e.full());
                }
                Ok(())
            })
            .await;
            self.emit(Event::Config);
            return;
        }
        if !force
            && had
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < self.0.opts.shortcut_check)
        {
            return;
        }
        let exclusive = self.exclusive_layout();
        let on_stop = exclusive.then(|| {
            let host = self.clone();
            let rt = tokio::runtime::Handle::current();
            let f: crate::platform::StopRequest = Arc::new(move || {
                let host = host.clone();
                rt.spawn(async move {
                    crate::hlog!("pyrovision: the shortcut asked to stop the stream");
                    if let Err(e) = host.quit().await {
                        crate::hlog!("pyrovision: couldn't stop the stream: {}", e.full());
                    }
                });
            });
            f
        });
        let spec = ShortcutSpec {
            desk: self.desk_output().await,
            exclusive,
            on_stop,
            no_stream: !self.0.rt.lock().unwrap().streaming,
        };
        let first = had.is_none();
        let keep_on = self.0.platform.outputs.engine_makes_virtual() && !exclusive;
        let p = self.0.platform.clone();
        let state = blocking(move || {
            let state = p.windows.screen_shortcut(&spec);
            if first && keep_on {
                // Windows Keep-on: the stream's input lands on the engine's display, so the
                // pointer starts there (windows-new-features.md §1 item 3)
                if let Err(e) = p.windows.move_pointer(PointerSide::Tv, &spec.desk) {
                    crate::hlog!(
                        "pyrovision: couldn't move the pointer to the TV screen: {}",
                        e.full()
                    );
                }
            }
            state
        })
        .await
        .unwrap_or_else(|e| {
            crate::hlog!("pyrovision: the shortcut check: {}", e.full());
            ShortcutState::Failed {
                keys: String::new(),
                reason: e.cause().to_string(),
            }
        });
        if had.as_ref().map(|(s, _)| s) != Some(&state) {
            match &state {
                ShortcutState::Active { keys } => {
                    crate::hlog!("pyrovision: {keys} moves the pointer between the desk and the TV")
                }
                ShortcutState::Taken { keys, by } => {
                    crate::hlog!("pyrovision: {keys} is taken ({by}); no shortcut")
                }
                ShortcutState::Failed { keys, reason } => {
                    crate::hlog!("pyrovision: couldn't register {keys}: {reason}")
                }
                ShortcutState::Unsupported => {}
            }
            self.0.rt.lock().unwrap().shortcut = Some((state, Instant::now()));
            self.emit(Event::Config);
        } else {
            self.0.rt.lock().unwrap().shortcut = Some((state, Instant::now()));
        }
    }

    /// The status tick's part.
    pub(super) async fn tick_screen_input(&self, status: &Status) {
        let want = self.shortcut_wanted(status);
        // A stream starting or ending changes what a press does (Windows): at once
        let no_stream = !status.streaming;
        let force = std::mem::replace(&mut self.0.rt.lock().unwrap().shortcut_no_stream, no_stream)
            != no_stream;
        self.sync_screen_input(want, force).await;
    }

    /// `pyrovision-host screen desk|tv|toggle` and the tray item: the pointer (and focus) to
    /// the desk or the TV's screen.
    pub async fn pointer(&self, to: PointerSide) -> Result<()> {
        self.tv_display_exists().await?;
        let desk = self.desk_output().await;
        let p = self.0.platform.clone();
        blocking(move || p.windows.move_pointer(to, &desk)).await
    }

    /// `POST /v1/session/focus` from a TV (link v1.13), for a device with a stream of its own
    /// (`quit_for`'s rule): the keyboard to the TV display. `Current`: the pointer and the
    /// focus go there ([`Host::pointer`]), then to the program the Host put there when the
    /// stream shows one (a first-stream focus it was owed is then paid). `Next`: the next
    /// window on the workspace the TV display shows, in the platform's order, after the
    /// focused one (the first when the focus is elsewhere), wrapping around; the pointer goes
    /// to the display first, so a pointer-follows-focus setting can't take the focus back to
    /// whatever is under it. One window: focused when it hasn't the focus yet. A failed focus
    /// is the answer's error; a failed pointer move in `Next` is only logged. A stream that
    /// shows a monitor at the desk is a `conflict` for both, and nothing moves. `not_found`
    /// (so the TV stops offering it) only where there is no window of the TV's to focus, for
    /// every target: on Windows (the engine's display) for now, and where the engine captures
    /// one fixed screen (the headless Host, [`crate::platform::Outputs::fixed_capture`]);
    /// never on a Linux desktop.
    pub async fn focus_for(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        target: FocusTarget,
    ) -> Result<Focused> {
        if self.0.platform.outputs.fixed_capture() {
            return Err(Error::not_found(
                "Switching windows from the TV isn't available on this PC",
            ));
        }
        if self.0.platform.outputs.engine_makes_virtual() {
            return Err(Error::not_found(
                "Switching windows from the TV isn't available on this PC yet",
            ));
        }
        // A TV takes a 404 as "this Host has no such route" and stops offering it: every
        // other refusal here (no TV display, a window that is gone) is a `conflict`
        self.focus_on_tv(device_id, peer, target)
            .await
            .map_err(|mut e| {
                if e.code == Code::NotFound {
                    e.code = Code::Conflict;
                }
                e
            })
    }

    /// [`Host::focus_for`] on Linux.
    async fn focus_on_tv(
        &self,
        device_id: &str,
        peer: Option<std::net::IpAddr>,
        target: FocusTarget,
    ) -> Result<Focused> {
        let engine = self.engine();
        let (session, stats) = tokio::join!(engine.session(), engine.stats());
        let session = session?;
        if !session.streaming() {
            return Err(Error::no_session());
        }
        let probe = Status {
            sessions: self.stream_sessions(&session, stats.ok().as_ref()),
            ..Status::offline()
        };
        probe
            .own_session(device_id, peer, self.has_engine_client(device_id))
            .ok_or_else(|| Error::conflict("Couldn't find a stream from this device."))?;
        let p = self.0.platform.clone();
        // The stream shows a monitor at the desk while the TV display exists (a "Monitor N"
        // pick): the TV display isn't on the TV, so its pointer and focus would go where
        // the device can't see them. No TV display at all keeps its own answer.
        self.tv_display_exists().await?;
        if let Some(disp) = session.display.as_deref() {
            let p = p.clone();
            // Unlisted outputs (as `desk_output`): no answer here, the moves below say more
            let mons = blocking(move || p.outputs.list()).await.unwrap_or_default();
            if Self::physical(&mons).iter().any(|m| {
                m.connector != SCREEN_NAME
                    && (m.connector == disp || m.engine_name.as_deref() == Some(disp))
            }) {
                return Err(Error::conflict(
                    "The stream shows a monitor at the desk, not the TV display",
                ));
            }
        }
        match target {
            FocusTarget::Current => {
                self.pointer(PointerSide::Tv).await?;
                let program = {
                    let rt = self.0.rt.lock().unwrap();
                    rt.selected
                        .as_ref()
                        .filter(|s| s.kind == SourceKind::Program && rt.moved.contains_key(&s.id))
                        .map(|s| s.id.clone())
                };
                if let Some(id) = program {
                    let (p, at) = (p.clone(), id.clone());
                    blocking(move || p.windows.focus_window(&at)).await?;
                    let mut rt = self.0.rt.lock().unwrap();
                    if rt.focus_owed.as_deref() == Some(id.as_str()) {
                        rt.focus_owed = None;
                    }
                }
            }
            FocusTarget::Next => {
                let p = p.clone();
                blocking(move || {
                    let (on, focused) = p.windows.shown_windows(SCREEN_NAME)?;
                    if on.is_empty() {
                        return Ok(());
                    }
                    let now = focused
                        .as_deref()
                        .and_then(|f| on.iter().position(|w| w.id == f));
                    let next = &on[now.map_or(0, |i| (i + 1) % on.len())];
                    if let Err(e) = p.windows.warp_cursor(SCREEN_NAME) {
                        crate::hlog!("pyrovision: couldn't move the pointer: {}", e.full());
                    }
                    if focused.as_deref() != Some(next.id.as_str()) {
                        p.windows.focus_window(&next.id)?;
                    }
                    Ok(())
                })
                .await?;
            }
        }
        let (on, focused) = blocking(move || p.windows.shown_windows(SCREEN_NAME)).await?;
        Ok(Focused {
            focused: focused
                .and_then(|f| on.iter().find(|w| w.id == f))
                .map(|w| w.title.clone())
                .unwrap_or_default(),
            windows: on.len() as u32,
        })
    }

    /// The TV display exists (Linux: the Host's screen; Windows: the engine's display), else
    /// `not_found`.
    async fn tv_display_exists(&self) -> Result<()> {
        let exists = if self.0.platform.outputs.engine_makes_virtual() {
            let p = self.0.platform.clone();
            blocking(move || p.outputs.list())
                .await?
                .iter()
                .any(|m| m.connector == SCREEN_NAME)
        } else {
            self.0.rt.lock().unwrap().vd.is_some()
        };
        if !exists {
            return Err(Error::not_found("There's no TV display right now"));
        }
        Ok(())
    }

    /// The shortcut's last known state (`None` while it doesn't belong).
    pub fn shortcut_state(&self) -> Option<ShortcutState> {
        self.0
            .rt
            .lock()
            .unwrap()
            .shortcut
            .as_ref()
            .map(|(s, _)| s.clone())
    }

    /// Health: a shortcut that couldn't be registered.
    pub(super) fn shortcut_check(&self) -> Option<HealthCheck> {
        match self.shortcut_state()? {
            ShortcutState::Taken { keys, by } => Some(HealthCheck::new(
                "screen_shortcut",
                "Desk/TV shortcut",
                CheckState::Warn,
                format!(
                    "{keys} already does something else here ({by}), so Pyrovision didn't take \
                     it. Use the tray's \"Pointer: PC monitors / TV display\" instead."
                ),
            )),
            // The raw cause on its own line, as the desktop restore's
            ShortcutState::Failed { keys, reason } => Some(
                HealthCheck::new(
                    "screen_shortcut",
                    "Desk/TV shortcut",
                    CheckState::Warn,
                    format!(
                        "{} couldn't be registered. Use the tray's \"Pointer: PC monitors / TV display\" \
                         instead.",
                        if keys.is_empty() {
                            "The shortcut"
                        } else {
                            keys.as_str()
                        }
                    ),
                )
                .with_reason(Some(reason)),
            ),
            _ => None,
        }
    }
}
