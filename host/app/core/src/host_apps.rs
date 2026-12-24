//! Host "Apps": the user's own apps, started on request, their
//! window matched and handed to the program streaming in `host.rs`. A child module of
//! `host`, so it shares that module's private state.
//!
//! Nothing here puts a window on the Pyrovision screen by itself: once the app's window is
//! found, `Host::select` (the same path every program takes) does it.

use super::*;
use crate::launch;
use crate::platform::LaunchSpec;

/// How long past an app's own start time a launch still counts as starting, for a second
/// select of the same app (its task normally ends it at that time).
const LAUNCH_GRACE: Duration = Duration::from_secs(10);

/// The apps' icons' folder, next to `host.json`.
pub(crate) const ICON_DIR: &str = "app-icons";

/// The words for an app that didn't start (the Apps card, the TV's launch message, Test).
/// The launcher's refusals the user can fix (a setting before the command, a program not
/// in PATH) are sentences already and say it; anything else (systemd-run's own failure, an
/// OS error) is the generic sentence, and the raw reason goes to the log.
pub fn launch_failed_text(name: &str, e: &Error) -> String {
    match e.code {
        Code::BadRequest | Code::NotFound => e.message.clone(),
        _ => format!("{name} didn't start. Check its command in Pyrovision Host on the PC."),
    }
}

/// [`launch_failed_text`] for Test and the window's launch messages
/// ([`LaunchStatus::window_message`]), in Pyrovision Host's own window, where "in Pyrovision
/// Host on the PC" would point at the window itself: the same sentences, ending "Check its
/// command." `label` is the program as the launcher names it ([`command::program_label`]
/// of the app's command). The TV keeps the shared words.
///
/// [`command::program_label`]: crate::platform::command::program_label
pub fn test_failed_text(name: &str, label: &str, e: &Error) -> String {
    use crate::platform::command;
    match e.code {
        Code::NotFound if e.message == command::not_found_sentence(label) => {
            command::not_found_sentence_here(label)
        }
        Code::BadRequest | Code::NotFound => e.message.clone(),
        _ => format!("{name} didn't start. Check its command."),
    }
}

/// The raw cause beside [`launch_failed_text`], for Test's muted line: the error's detail,
/// else its own words when the sentence replaced them; `None` when the sentence is the
/// launcher's own (nothing more to say).
pub fn launch_failed_reason(name: &str, e: &Error) -> Option<String> {
    e.detail
        .clone()
        .or_else(|| (launch_failed_text(name, e) != e.message).then(|| e.message.clone()))
}

/// What selecting an app did (`POST /v1/sources/select` with `kind: "app"`).
#[derive(Debug, Clone, PartialEq)]
pub enum AppSelect {
    /// The app already had a window: it is the source now (`200`).
    Selected(SourceRef),
    /// The program is being started; progress is in `status.launch` (`202`).
    Launching(LaunchStatus),
}

/// The result of "Test" in the desktop UI: what the Host would stream.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppTest {
    pub found: bool,
    /// True when the app was already running (nothing was started).
    pub was_running: bool,
    pub class: String,
    pub title: String,
    pub waited_ms: u64,
    pub message: String,
    /// False when the program didn't start at all (the launch was refused).
    pub started: bool,
    /// Why it didn't start, as the OS or systemd-run said it (the raw cause, for its own
    /// muted line under the sentence; never sent to a device).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn app_icon_path(id: &str) -> String {
    format!("/v1/thumbnails/app/{}", encode_segment(id))
}

impl Host {
    // ------------------------------------------------------------ reading

    pub(super) fn app_details(&self, snap: &Snapshot) -> Vec<AppDetail> {
        let apps = self.0.store.read(|c| c.apps.clone());
        apps.into_iter()
            .map(|entry| {
                let (state, program) = self.app_state(&entry, snap);
                AppDetail {
                    view: AppView {
                        id: entry.id.clone(),
                        name: entry.name.clone(),
                        state,
                        program,
                        icon: entry.icon.as_ref().map(|_| app_icon_path(&entry.id)),
                    },
                    entry,
                }
            })
            .collect()
    }

    /// Running when a window we matched to the app is still there, or a window matches its
    /// rule or program name; starting while a launch waits for its window.
    fn app_state(&self, app: &AppEntry, snap: &Snapshot) -> (AppState, Option<String>) {
        {
            let rt = self.0.rt.lock().unwrap();
            let matched = rt
                .app_windows
                .iter()
                .find(|(wid, aid)| **aid == app.id && snap.windows.iter().any(|w| &w.id == *wid))
                .map(|(wid, _)| wid.clone());
            if let Some(wid) = matched {
                return (AppState::Running, Some(wid));
            }
            if rt
                .launch
                .as_ref()
                .is_some_and(|l| l.app_id == app.id && l.state == LaunchState::Starting)
            {
                return (AppState::Starting, None);
            }
        }
        match launch::find_window(app, &snap.windows, None) {
            Some(w) => (AppState::Running, Some(w.id.clone())),
            None => (AppState::Stopped, None),
        }
    }

    pub(super) fn apps_signature(&self, snap: &Snapshot) -> String {
        self.app_details(snap)
            .iter()
            .map(|a| {
                format!(
                    "{}|{}|{:?}|{:?}|{};",
                    a.entry.id, a.entry.name, a.view.state, a.view.program, a.entry.hidden
                )
            })
            .collect()
    }

    /// `launch` in the status: the last launch, until 30 s after it finished.
    pub(super) fn current_launch(&self) -> Option<LaunchStatus> {
        let rt = self.0.rt.lock().unwrap();
        let l = rt.launch.as_ref()?;
        if l.finished.is_some_and(|f| f.elapsed() > LAUNCH_STATUS_TTL) {
            return None;
        }
        let end = l.finished.unwrap_or_else(Instant::now);
        Some(LaunchStatus {
            app_id: l.app_id.clone(),
            name: l.name.clone(),
            state: l.state,
            message: l.message.clone(),
            window_message: l.window_message.clone(),
            elapsed_s: end.saturating_duration_since(l.started).as_secs(),
        })
    }

    /// The apps for the TV (hidden ones left out) with their state.
    pub async fn apps(&self) -> Result<Vec<AppView>> {
        let snap = self.snapshot().await?;
        Ok(self
            .app_details(&snap)
            .into_iter()
            .filter(|a| !a.entry.hidden)
            .map(|a| a.view)
            .collect())
    }

    // ------------------------------------------------------------ editing (desktop UI only)

    pub fn add_app(&self, mut entry: AppEntry) -> Result<AppEntry> {
        entry.name = entry.name.trim().to_string();
        entry.icon = None;
        launch::validate(&entry)?;
        let added = self.0.store.update(|c| {
            let mut id = launch::new_id();
            while c.apps.iter().any(|a| a.id == id) {
                id = launch::new_id();
            }
            entry.id = id;
            c.apps.push(entry.clone());
            entry
        })?;
        self.emit(Event::Sources);
        self.emit(Event::Config);
        Ok(added)
    }

    /// Replace an app's settings. Its icon is changed with `set_app_icon`, not here.
    pub fn update_app(&self, mut entry: AppEntry) -> Result<AppEntry> {
        entry.name = entry.name.trim().to_string();
        launch::validate(&entry)?;
        let updated = self.0.store.update(|c| -> Result<AppEntry> {
            let slot = c
                .apps
                .iter_mut()
                .find(|a| a.id == entry.id)
                .ok_or_else(|| Error::not_found("Unknown app"))?;
            entry.icon = slot.icon.clone();
            *slot = entry.clone();
            Ok(entry)
        })??;
        self.emit(Event::Sources);
        self.emit(Event::Config);
        Ok(updated)
    }

    pub fn delete_app(&self, id: &str) -> Result<()> {
        let removed = self.0.store.update(|c| {
            let at = c.apps.iter().position(|a| a.id == id)?;
            Some(c.apps.remove(at))
        })?;
        let Some(app) = removed else {
            return Err(Error::not_found("Unknown app"));
        };
        if let (Some(dir), Some(file)) = (self.icon_dir(), app.icon) {
            if safe_file_name(&file) {
                let _ = std::fs::remove_file(dir.join(file));
            }
        }
        self.0.icons.lock().unwrap().remove(id);
        self.0.rt.lock().unwrap().app_windows.retain(|_, a| a != id);
        self.emit(Event::Sources);
        self.emit(Event::Config);
        Ok(())
    }

    /// Show the apps in this order (ids not listed keep their order, after the listed ones).
    pub fn reorder_apps(&self, ids: &[String]) -> Result<()> {
        self.0.store.update(|c| {
            let rank = |id: &str| ids.iter().position(|i| i == id).unwrap_or(usize::MAX);
            c.apps.sort_by_key(|a| rank(&a.id));
        })?;
        self.emit(Event::Sources);
        self.emit(Event::Config);
        Ok(())
    }

    fn icon_dir(&self) -> Option<std::path::PathBuf> {
        self.0
            .store
            .path()
            .and_then(|p| p.parent())
            .map(|d| d.join(ICON_DIR))
    }

    /// Store a PNG or JPEG (at most 1 MB) as the app's icon, in the Host's own directory.
    pub fn set_app_icon(&self, id: &str, bytes: Vec<u8>) -> Result<()> {
        if !launch::valid_id(id) || !self.0.store.read(|c| c.apps.iter().any(|a| a.id == id)) {
            return Err(Error::not_found("Unknown app"));
        }
        if bytes.len() > launch::MAX_ICON_BYTES {
            return Err(Error::bad_request("The icon is larger than 1 MB"));
        }
        let ext = match launch::image_type(&bytes) {
            Some("image/png") => "png",
            Some(_) => "jpg",
            None => return Err(Error::bad_request("The icon must be a PNG or a JPEG")),
        };
        let file = format!("{}.{ext}", id.replace(':', "-"));
        if let Some(dir) = self.icon_dir() {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(&file), &bytes)?;
        }
        let old = self.0.store.update(|c| {
            c.apps
                .iter_mut()
                .find(|a| a.id == id)
                .map(|a| a.icon.replace(file.clone()))
        })?;
        let Some(old) = old else {
            return Err(Error::not_found("Unknown app"));
        };
        if let (Some(dir), Some(old)) = (self.icon_dir(), old) {
            if old != file && safe_file_name(&old) {
                let _ = std::fs::remove_file(dir.join(old));
            }
        }
        self.0
            .icons
            .lock()
            .unwrap()
            .insert(id.to_string(), Arc::new(bytes));
        self.emit(Event::Sources);
        Ok(())
    }

    /// The app's icon and its content type, for `GET /v1/thumbnails/app/{id}`.
    pub fn app_icon(&self, id: &str) -> Result<(Arc<Vec<u8>>, &'static str)> {
        let file = self
            .0
            .store
            .read(|c| c.apps.iter().find(|a| a.id == id).map(|a| a.icon.clone()))
            .ok_or_else(|| Error::not_found("Unknown app"))?
            .ok_or_else(|| Error::not_found("This app has no icon"))?;
        let cached = self.0.icons.lock().unwrap().get(id).cloned();
        let bytes = match cached {
            Some(b) => b,
            None => {
                let dir = self
                    .icon_dir()
                    .filter(|_| safe_file_name(&file))
                    .ok_or_else(|| Error::not_found("This app has no icon"))?;
                let b = Arc::new(
                    std::fs::read(dir.join(&file))
                        .map_err(|_| Error::not_found("This app has no icon"))?,
                );
                self.0
                    .icons
                    .lock()
                    .unwrap()
                    .insert(id.to_string(), b.clone());
                b
            }
        };
        let mime = launch::image_type(&bytes).unwrap_or("application/octet-stream");
        Ok((bytes, mime))
    }

    // ------------------------------------------------------------ launching

    fn find_app(&self, id: &str) -> Result<AppEntry> {
        self.0
            .store
            .read(|c| c.apps.iter().find(|a| a.id == id).cloned())
            .ok_or_else(|| Error::not_found("Unknown app"))
    }

    /// `POST /v1/sources/select` with `kind: "app"`. Streams the app's window when it
    /// already has one (unless the app is set to start another copy), else starts the
    /// program and returns at once: the matched window is staged exactly like a program
    /// (the stream need not be running yet), progress is in `status.launch`.
    pub async fn select_app(&self, id: &str) -> Result<AppSelect> {
        self.select_app_for(id, None).await
    }

    /// [`Host::select_app`] asked by a link device (`device`: its id), whose recorded display
    /// sizes the Pyrovision screen when no stream runs yet.
    pub async fn select_app_for(&self, id: &str, device: Option<String>) -> Result<AppSelect> {
        let app = self.find_app(id)?;
        if app.hidden {
            // Hidden from the TV: as good as unknown to it
            return Err(Error::not_found("Unknown app"));
        }
        let mut snap = self.snapshot().await?;
        let mut guard = None;
        if self.0.platform.outputs.engine_makes_virtual()
            && app.if_running == IfRunning::Reuse
            && launch::find_window(&app, &snap.windows, None).is_some()
        {
            // Looked up again under the lock its select keeps, so a stream's end can't close the
            // window after this pick. One that is still closing is found all the same (backlog)
            guard = Some(self.0.switch_lock.lock().await);
            snap = self.snapshot().await?;
        }
        if app.if_running == IfRunning::Reuse {
            if let Some(w) = launch::find_window(&app, &snap.windows, None) {
                let wid = w.id.clone();
                let pid = w.pid;
                self.0
                    .rt
                    .lock()
                    .unwrap()
                    .app_windows
                    .insert(wid.clone(), app.id.clone());
                let guard = match guard {
                    Some(g) => g,
                    None => self.0.switch_lock.lock().await,
                };
                let source = self
                    .select_locked(
                        SourceRef {
                            kind: SourceKind::Program,
                            id: wid.clone(),
                        },
                        None,
                        device,
                        Pick::App { idle: false },
                    )
                    .await?;
                drop(guard);
                self.foreground_launched(&app.name, &wid, pid, None).await;
                return Ok(AppSelect::Selected(source));
            }
        }
        drop(guard);
        let known: HashSet<String> = snap.windows.iter().map(|w| w.id.clone()).collect();
        // Windows: a stream that starts before the window opens may be another device's
        let idle = self.0.platform.outputs.engine_makes_virtual()
            && !self.engine().session().await.is_ok_and(|s| s.streaming());
        // The same app still starting (a second press, or a second device): that launch is
        // the answer, not another copy. Checked and recorded under one lock, so two selects
        // at once start it once. A launch past its own time is not waited on.
        let still_starting = |l: &LaunchSlot| {
            l.app_id == app.id
                && l.state == LaunchState::Starting
                && l.finished.is_none()
                && l.started.elapsed()
                    < Duration::from_secs(u64::from(app.start_timeout_s)) + LAUNCH_GRACE
        };
        let gen = {
            let mut rt = self.0.rt.lock().unwrap();
            if let Some(l) = rt.launch.as_ref().filter(|l| still_starting(l)) {
                return Ok(AppSelect::Launching(LaunchStatus {
                    app_id: l.app_id.clone(),
                    name: l.name.clone(),
                    state: l.state,
                    message: l.message.clone(),
                    window_message: l.window_message.clone(),
                    elapsed_s: l.started.elapsed().as_secs(),
                }));
            }
            rt.launch_gen += 1;
            rt.launch = Some(LaunchSlot {
                app_id: app.id.clone(),
                name: app.name.clone(),
                state: LaunchState::Starting,
                message: None,
                window_message: None,
                started: Instant::now(),
                finished: None,
            });
            rt.launch_gen
        };
        let status = self.current_launch().expect("a launch was just recorded");
        self.emit(Event::Launch(status.clone()));
        self.emit(Event::Sources);
        let host = self.clone();
        tokio::spawn(async move { host.run_launch(app, known, gen, device, idle).await });
        Ok(AppSelect::Launching(status))
    }

    fn launch_current(&self, gen: u64) -> bool {
        self.0.rt.lock().unwrap().launch_gen == gen
    }

    fn finish_launch(&self, gen: u64, state: LaunchState, message: Option<String>) {
        self.finish_launch_worded(gen, state, message, None);
    }

    /// [`Self::finish_launch`] with the window's own words (`window_message`), when they differ.
    fn finish_launch_worded(
        &self,
        gen: u64,
        state: LaunchState,
        message: Option<String>,
        window_message: Option<String>,
    ) {
        {
            let mut rt = self.0.rt.lock().unwrap();
            if rt.launch_gen != gen {
                return;
            }
            let Some(l) = rt.launch.as_mut() else { return };
            l.state = state;
            l.window_message = window_message.filter(|w| message.as_ref() != Some(w));
            l.message = message;
            l.finished = Some(Instant::now());
        }
        if let Some(status) = self.current_launch() {
            self.emit(Event::Launch(status));
        }
        self.emit(Event::Sources);
    }

    /// Start the program, wait for its window, then stream it.
    async fn run_launch(
        &self,
        app: AppEntry,
        known: HashSet<String>,
        gen: u64,
        device: Option<String>,
        idle: bool,
    ) {
        let argv = match launch::split_command(&app.command) {
            Ok(v) if !v.is_empty() => v,
            _ => {
                return self.finish_launch(
                    gen,
                    LaunchState::Failed,
                    Some(format!("The command for {} is not valid", app.name)),
                )
            }
        };
        let spec = LaunchSpec {
            name: app.name.clone(),
            argv,
            working_dir: app.working_dir.clone(),
            env: app.env.clone(),
        };
        let p = self.0.platform.clone();
        let label = crate::platform::command::program_label(&spec.argv);
        if let Err(e) = blocking(move || p.launcher.spawn(&spec)).await {
            crate::hlog!("pyrovision: couldn't start {}: {}", app.name, e.full());
            return self.finish_launch_worded(
                gen,
                LaunchState::Failed,
                Some(launch_failed_text(&app.name, &e)),
                Some(test_failed_text(&app.name, &label, &e)),
            );
        }
        crate::hlog!("pyrovision: started {}, waiting for its window", app.name);
        let deadline = Instant::now() + Duration::from_secs(u64::from(app.start_timeout_s));
        let mut first_match: Option<Instant> = None;
        loop {
            if !self.launch_current(gen) {
                return; // a newer launch took over
            }
            if let Ok(snap) = self.snapshot().await {
                if launch::find_window(&app, &snap.windows, Some(&known)).is_some() {
                    let since = *first_match.get_or_insert_with(Instant::now);
                    // Settled: take the biggest match now (an app opens a small window first)
                    if since.elapsed() >= self.0.opts.launch_settle {
                        let Some(w) = launch::find_window(&app, &snap.windows, Some(&known)) else {
                            first_match = None;
                            continue;
                        };
                        return self
                            .stream_launched(&app, w.id.clone(), w.pid, gen, device, idle)
                            .await;
                    }
                } else {
                    first_match = None;
                }
            }
            if Instant::now() >= deadline {
                let why = if launch::rule_is_empty(&app.window) {
                    "did not open a window".to_string()
                } else {
                    "did not open a window that matches its window pattern".to_string()
                };
                return self.finish_launch(
                    gen,
                    LaunchState::Failed,
                    Some(format!(
                        "{} {why} within {} s",
                        app.name, app.start_timeout_s
                    )),
                );
            }
            tokio::time::sleep(self.0.opts.launch_poll).await;
        }
    }

    async fn stream_launched(
        &self,
        app: &AppEntry,
        window_id: String,
        pid: u32,
        gen: u64,
        device: Option<String>,
        idle: bool,
    ) {
        self.0
            .rt
            .lock()
            .unwrap()
            .app_windows
            .insert(window_id.clone(), app.id.clone());
        let source = SourceRef {
            kind: SourceKind::Program,
            id: window_id.clone(),
        };
        match self.select_app_window(source, device, idle).await {
            Ok(_) => {
                self.foreground_launched(&app.name, &window_id, pid, Some(gen))
                    .await;
                self.finish_launch(gen, LaunchState::Ready, None)
            }
            Err(e) => {
                self.0.rt.lock().unwrap().app_windows.remove(&window_id);
                crate::hlog!(
                    "pyrovision: {} opened but didn't stream: {}",
                    app.name,
                    e.full()
                );
                self.finish_launch(
                    gen,
                    LaunchState::Failed,
                    Some(format!(
                        "{} opened, but Pyrovision Host couldn't stream it. Try again.",
                        app.name
                    )),
                );
            }
        }
    }

    /// Windows (the engine's display): the window of a program the Host just started, or of
    /// one already running that an app reuses (`gen` None), gets the foreground once, after
    /// it streams, so what the TV types and the pad reach it (backlog: "The game does not
    /// get focus over the stream on Windows"). Linux does this at the stream that first
    /// shows it (`focus_if_owed`). Only while a stream runs: a window only staged for the
    /// next stream is owed it (`foreground_owed`), and the start of that stream tries once
    /// (`foreground_at_stream_start`). Only while this launch is still the current one and its
    /// window still the selected program (the select ran without the lock held here: the
    /// user may have picked something else since), and only while that window still
    /// belongs to the program (`pid`; a closed window's id can be reused). Windows may
    /// refuse under its foreground rules: that is only logged, and the launch is still
    /// ready.
    async fn foreground_launched(
        &self,
        app_name: &str,
        window_id: &str,
        pid: u32,
        gen: Option<u64>,
    ) {
        if !self.0.platform.outputs.engine_makes_virtual() {
            return;
        }
        let p = self.0.platform.clone();
        let host = self.clone();
        let id = window_id.to_string();
        let name = app_name.to_string();
        enum Front {
            Brought,
            Staged,
            NotOurs,
        }
        let r = blocking(move || {
            {
                let mut rt = host.0.rt.lock().unwrap();
                // It may wait for its device's stream while another device's shows its own
                let waits = rt.stage.as_ref().is_some_and(|s| s.source.id == id);
                let still_ours = gen.is_none_or(|g| rt.launch_gen == g)
                    && (waits
                        || rt
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.kind == SourceKind::Program && s.id == id));
                if !still_ours {
                    return Ok(Front::NotOurs);
                }
                if rt.staged || waits {
                    // Checked under the same lock the stream start's select sets `staged`
                    // under, so the owed try can't be missed
                    rt.foreground_owed = Some(ForegroundOwed {
                        app_name: name,
                        window_id: id,
                        pid,
                        gen,
                    });
                    return Ok(Front::Staged);
                }
            }
            let same_program = p.windows.list()?.iter().any(|w| w.id == id && w.pid == pid);
            if !same_program {
                return Ok(Front::NotOurs);
            }
            p.windows.focus_window(&id).map(|()| Front::Brought)
        })
        .await;
        match r {
            Ok(Front::Brought) => crate::hlog!("pyrovision: brought {app_name} to the front"),
            Ok(Front::Staged) => crate::hlog!(
                "pyrovision: {app_name} goes to the front when the stream starts"
            ),
            Ok(Front::NotOurs) => crate::hlog!(
                "pyrovision: left the foreground alone for {app_name}: no longer its window on the screen"
            ),
            Err(e) => crate::hlog!(
                "pyrovision: couldn't bring {app_name} to the front: {}",
                e.full()
            ),
        }
    }

    /// A stream has started: the foreground owed to a staged app's window is taken in any
    /// case (called after the staged select, never before it), and tried once, under the
    /// same guards (`foreground_launched`), only when that select succeeded (`applied`).
    /// Windows: a window that still waits for its own device's stream stays owed it.
    pub(super) async fn foreground_at_stream_start(&self, applied: bool) {
        let owed = {
            let mut rt = self.0.rt.lock().unwrap();
            if rt.stage.is_some() {
                return;
            }
            rt.foreground_owed.take()
        };
        if let (true, Some(o)) = (applied, owed) {
            self.foreground_launched(&o.app_name, &o.window_id, o.pid, o.gen)
                .await;
        }
    }

    /// "Test" in the desktop UI: start the app (or find it running) and report the window
    /// the Host would stream. Moves nothing and never touches the Pyrovision screen.
    pub async fn test_app(&self, id: &str) -> Result<AppTest> {
        let app = self.find_app(id)?;
        let started = Instant::now();
        let snap = self.snapshot().await?;
        let done = |w: &Window, was_running: bool| AppTest {
            found: true,
            was_running,
            class: w.app.clone(),
            title: w.title.clone(),
            waited_ms: started.elapsed().as_millis() as u64,
            message: if was_running {
                format!("{} is already running", app.name)
            } else {
                format!("{} opened a window", app.name)
            },
            started: true,
            reason: None,
        };
        if let Some(w) = launch::find_window(&app, &snap.windows, None) {
            return Ok(done(w, true));
        }
        let known: HashSet<String> = snap.windows.iter().map(|w| w.id.clone()).collect();
        let argv = launch::split_command(&app.command)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                Error::bad_request("Pyrovision Host can't read this command. Check its quotes.")
            })?;
        let label = crate::platform::command::program_label(&argv);
        let spec = LaunchSpec {
            name: app.name.clone(),
            argv,
            working_dir: app.working_dir.clone(),
            env: app.env.clone(),
        };
        let p = self.0.platform.clone();
        if let Err(e) = blocking(move || p.launcher.spawn(&spec)).await {
            // Test is where the user looks for why: the raw cause goes on its own line, and
            // the sentence is the window's own (it is Pyrovision Host)
            crate::hlog!(
                "pyrovision: test: couldn't start {}: {}",
                app.name,
                e.full()
            );
            return Ok(AppTest {
                found: false,
                was_running: false,
                class: String::new(),
                title: String::new(),
                waited_ms: started.elapsed().as_millis() as u64,
                message: test_failed_text(&app.name, &label, &e),
                started: false,
                reason: launch_failed_reason(&app.name, &e),
            });
        }
        let deadline = started + Duration::from_secs(u64::from(app.start_timeout_s));
        loop {
            if let Ok(snap) = self.snapshot().await {
                if launch::find_window(&app, &snap.windows, Some(&known)).is_some() {
                    // Let a small first window grow into the main one
                    tokio::time::sleep(self.0.opts.launch_settle).await;
                    let snap = self.snapshot().await.unwrap_or(snap);
                    if let Some(w) = launch::find_window(&app, &snap.windows, Some(&known)) {
                        return Ok(done(w, false));
                    }
                }
            }
            if Instant::now() >= deadline {
                return Ok(AppTest {
                    found: false,
                    was_running: false,
                    class: String::new(),
                    title: String::new(),
                    waited_ms: started.elapsed().as_millis() as u64,
                    message: format!(
                        "No window appeared within {} s. Check the command and the window pattern.",
                        app.start_timeout_s
                    ),
                    started: true,
                    reason: None,
                });
            }
            tokio::time::sleep(self.0.opts.launch_poll).await;
        }
    }

    // ------------------------------------------------------------ when the stream ends

    /// Close the windows of apps set to `close_window` that we streamed. The apps decide
    /// whether to quit; nothing is killed. Their windows then need no restoring.
    pub(super) async fn apply_on_end(&self) {
        let to_close = self.take_windows_to_close();
        if to_close.is_empty() {
            return;
        }
        let p = self.0.platform.clone();
        let _ = blocking(move || {
            for id in &to_close {
                let _ = p.windows.close(id);
            }
            Ok(())
        })
        .await;
    }

    /// The streamed windows of apps set to `close_window`, forgotten as moved: the caller
    /// closes them. Not one picked again for the next stream.
    pub(super) fn take_windows_to_close(&self) -> Vec<String> {
        let apps = self.0.store.read(|c| c.apps.clone());
        let to_close: Vec<String> = {
            let rt = self.0.rt.lock().unwrap();
            rt.moved
                .keys()
                .filter(|wid| rt.stage.as_ref().is_none_or(|s| &s.source.id != *wid))
                .filter(|wid| {
                    rt.app_windows
                        .get(*wid)
                        .and_then(|aid| apps.iter().find(|a| &a.id == aid))
                        .is_some_and(|a| a.on_end == OnEnd::CloseWindow)
                })
                .cloned()
                .collect()
        };
        if !to_close.is_empty() {
            let mut rt = self.0.rt.lock().unwrap();
            for id in &to_close {
                rt.moved.remove(id);
                rt.app_windows.remove(id);
            }
            rt.drop_focus_owed_gone();
        }
        to_close
    }
}

/// A file name from `host.json` is only ever used inside the icon directory.
fn safe_file_name(f: &str) -> bool {
    !f.is_empty() && !f.contains(['/', '\\']) && !f.contains("..")
}
