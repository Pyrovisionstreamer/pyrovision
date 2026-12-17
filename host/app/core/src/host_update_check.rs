//! The automatic update check as the Host runs it (`crate::update_check` has the manifest,
//! the signature, the comparisons and the schedule): the background loop, "Check now",
//! Settings › Updates' view, the Health line, the TV's `status.update` (link v1.12), the
//! saved last good manifest, and the sha256s picked packages are checked against. A child
//! module of `host`, so it shares that module's private state.

use super::*;
use crate::release_update::MsiOffer;
use crate::update_check::{self as uc, Available, CheckError, Installed, Manifest, Next};

/// The last good manifest and its signature, kept in the state directory so a restart
/// knows it without asking again (both re-verified when read).
pub(crate) const SAVED_MANIFEST: &str = "update-manifest.json";
pub(crate) const SAVED_SIGNATURE: &str = "update-manifest.json.minisig";

/// The refusals that may only be the CDN serving the two files out of step just after a
/// release (a new manifest with the old signature, the old manifest with the new one, the
/// signature not there yet): the first is shown as "couldn't check" and looked at again
/// after `HostOptions::update_retry_after`; a second in a row is a refusal.
fn maybe_out_of_step(e: &CheckError) -> bool {
    matches!(
        e,
        CheckError::BadSignature(_)
            | CheckError::Older { .. }
            | CheckError::Future { .. }
            | CheckError::Unsigned
    )
}

/// The check's last outcome (runtime; `host.json` keeps the setting, the time and the
/// newest signature timestamp, the state directory the manifest itself).
#[derive(Debug, Clone, Default)]
pub(super) struct CheckRt {
    /// "" (none this run), checking, ok, failed, refused or no_key.
    state: String,
    error: Option<String>,
    /// The last manifest that verified (kept when a later check fails), and when it was
    /// signed.
    manifest: Option<Manifest>,
    signed_at: Option<u64>,
    /// Bad signatures in a row: the first is retried an hour later and shown as "couldn't
    /// check", the second is a refusal.
    bad_signatures: u32,
    retry_at: Option<u64>,
    /// The update button (R2.58): the installer the client offers, and the install's state
    /// ("" none yet, waiting, done, failed) and sentence.
    m_offer: Option<MsiOffer>,
    m_state: String,
    m_message: Option<String>,
}

/// Settings › Updates' install button (Windows, release plan R2.58).
#[derive(Debug, Clone, Serialize)]
pub struct InstallView {
    /// The release offered, when one is ("Install version X").
    pub version: Option<String>,
    pub version_code: Option<u64>,
    /// ready, waiting, done or failed.
    pub state: String,
    pub message: Option<String>,
}

/// Settings › Updates.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckView {
    /// "Check for updates automatically".
    pub auto: bool,
    /// This build has the update signing key (else nothing is ever fetched).
    pub key_set: bool,
    /// never, checking, ok, failed, refused or no_key.
    pub state: String,
    /// The last check, unix seconds (any run of the Host).
    pub checked_at: Option<u64>,
    /// Why the last check found nothing usable.
    pub error: Option<String>,
    /// The newest version the last good manifest names.
    pub latest: Option<String>,
    /// What is newer than this PC runs ("Version X is available").
    pub available: Option<Available>,
    /// The release page ("Download"), from the last good manifest.
    pub page_url: Option<String>,
    /// A Windows Host: the installer is run by hand from the page.
    pub windows: bool,
    /// The install button, when the update client offers an installer or one is running.
    pub install: Option<InstallView>,
}

impl Host {
    async fn installed_versions(&self) -> Installed {
        let info = self.cached_engine_info().await;
        Installed {
            package: updates::installed_version(&info.packages),
            system: info.system_package.clone(),
            windows_host: cfg!(windows).then(|| crate::VERSION.to_string()),
        }
    }

    /// The clock signing times are compared with: this PC's, or a test's fixed one.
    fn update_clock(&self) -> u64 {
        self.0.opts.update_clock.unwrap_or_else(now_unix)
    }

    fn update_key_set(&self) -> bool {
        uc::key_is_set(&self.0.opts.update_public_key)
    }

    /// At start: the manifest an earlier run kept, verified again (signature, timestamp not
    /// below the newest seen). Anything wrong with it is dropped quietly; the next check
    /// fetches a fresh one. A last check that failed (in an earlier run) still reads as
    /// failed, with the kept manifest's release known but never "OK" with that check's time.
    pub(super) fn load_saved_manifest(&self) {
        let s = self.0.store.read(|c| c.update_check);
        let failed = s.last_failed && s.last_check.is_some() && self.update_key_set();
        if failed {
            let mut rt = self.0.rt.lock().unwrap();
            rt.update_check.state = "failed".into();
            rt.update_check.error = Some(
                "the last check, before Pyrovision Host started again, got no usable update \
                 file (the Host log has why)"
                    .into(),
            );
        }
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        let (Ok(body), Ok(sig)) = (
            std::fs::read(dir.join(SAVED_MANIFEST)),
            std::fs::read_to_string(dir.join(SAVED_SIGNATURE)),
        ) else {
            return;
        };
        let newest = self.0.store.read(|c| c.update_check.newest_timestamp);
        let clock = self.update_clock();
        match uc::parse_signed(
            &body,
            Some(&sig),
            &self.0.opts.update_public_key,
            newest,
            clock,
        ) {
            Ok(v) => {
                // Its timestamp counts as seen (host.json may be older than the files)
                let keep = uc::newest_to_keep(v.timestamp, clock);
                if newest.is_none_or(|n| n < keep) {
                    let _ = self
                        .0
                        .store
                        .update(|c| c.update_check.newest_timestamp = Some(keep));
                }
                let mut rt = self.0.rt.lock().unwrap();
                if !failed {
                    rt.update_check.state = "ok".into();
                }
                rt.update_check.manifest = Some(v.manifest);
                rt.update_check.signed_at = Some(v.timestamp);
            }
            Err(CheckError::NoKey) => {}
            Err(e) => {
                crate::hlog!("pyrovision: update check: the saved update file is dropped: {e}")
            }
        }
    }

    fn save_manifest(&self, body: &[u8], sig: &str) {
        let Some(dir) = self.0.opts.state_dir.clone() else {
            return;
        };
        let write = |name: &str, data: &[u8]| -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let tmp = dir.join(format!(".{name}.tmp"));
            std::fs::write(&tmp, data)?;
            std::fs::rename(&tmp, dir.join(name))
        };
        // The signature last: a manifest without its matching signature fails the check at
        // load and is dropped, never trusted
        if let Err(e) =
            write(SAVED_MANIFEST, body).and_then(|_| write(SAVED_SIGNATURE, sig.as_bytes()))
        {
            crate::hlog!("pyrovision: update check: can't keep the update file: {e}");
        }
    }

    pub async fn update_check_view(&self) -> UpdateCheckView {
        let rt = self.0.rt.lock().unwrap().update_check.clone();
        let s = self.0.store.read(|c| c.update_check);
        // Against what runs now (an install since the check changes it)
        let available = match &rt.manifest {
            Some(m) => uc::available(m, &self.installed_versions().await, cfg!(windows)),
            None => None,
        };
        let key_set = self.update_key_set();
        UpdateCheckView {
            auto: s.auto,
            key_set,
            state: match rt.state.as_str() {
                "" if !key_set => "no_key".into(),
                "" => "never".into(),
                other => other.into(),
            },
            checked_at: s.last_check,
            error: rt.error.clone(),
            latest: rt.manifest.as_ref().map(|m| m.version.clone()),
            available,
            page_url: rt.manifest.as_ref().map(|m| m.page_url.clone()),
            windows: cfg!(windows),
            install: (rt.m_offer.is_some() || !rt.m_state.is_empty()).then(|| InstallView {
                version: rt.m_offer.as_ref().map(|o| o.version.clone()),
                version_code: rt.m_offer.as_ref().map(|o| o.version_code),
                state: match rt.m_state.as_str() {
                    "" => "ready".into(),
                    s => s.into(),
                },
                message: rt.m_message.clone(),
            }),
        }
    }

    /// The update client's own check (the button's offer), beside the check above. Kept while
    /// an install runs.
    async fn update_button_check(&self) {
        let Some(b) = self.0.opts.update_button.clone() else {
            return;
        };
        let offer = b.check().await;
        let mut rt = self.0.rt.lock().unwrap();
        let c = &mut rt.update_check;
        if c.m_state != "waiting" {
            if offer != c.m_offer {
                c.m_state.clear();
                c.m_message = None;
            }
            c.m_offer = offer;
        }
        drop(rt);
        self.emit(Event::Config);
    }

    /// Settings › Updates' "Install": the offered release, if it is still `version_code`, through
    /// one UAC prompt and Windows Installer's own window. Waits until it ends.
    pub async fn install_update(&self, version_code: u64) -> Result<UpdateCheckView> {
        let Some(b) = self.0.opts.update_button.clone() else {
            return Err(Error::conflict("This build can't install updates."));
        };
        {
            let mut rt = self.0.rt.lock().unwrap();
            let c = &mut rt.update_check;
            if c.m_state == "waiting" {
                return Err(Error::conflict("An update is already being installed."));
            }
            if c.m_offer.as_ref().map(|o| o.version_code) != Some(version_code) {
                return Err(Error::conflict(
                    "This update is no longer offered. Check for updates again.",
                ));
            }
            c.m_state = "waiting".into();
            c.m_message = Some(crate::release_update::WAITING.into());
        }
        self.emit(Event::Config);
        let outcome = b.install(version_code).await;
        crate::hlog!("pyrovision: update: install of {version_code} ended: {outcome:?}");
        {
            let mut rt = self.0.rt.lock().unwrap();
            let c = &mut rt.update_check;
            c.m_state = if outcome.installed() {
                "done"
            } else {
                "failed"
            }
            .into();
            c.m_message = Some(outcome.message());
            if outcome.installed() {
                c.m_offer = None;
            }
        }
        self.emit(Event::Config);
        Ok(self.update_check_view().await)
    }

    /// Settings › Updates "Check for updates automatically".
    pub fn set_update_auto(&self, on: bool) -> Result<()> {
        self.0.store.update(|c| c.update_check.auto = on)?;
        self.0.update_wake.notify_one();
        self.refresh_update_health();
        self.emit(Event::Config);
        Ok(())
    }

    /// "Check now": works whether or not automatic checks are on. Without the signing key
    /// it fetches nothing and says so.
    pub async fn check_for_updates(&self) -> Result<UpdateCheckView> {
        match self.update_check_once().await {
            Ok(()) => Ok(self.update_check_view().await),
            Err(CheckError::NoKey) => Err(Error::conflict(
                "This build can't check for updates (no update signing key).",
            )),
            // The same words as Settings › Updates' line; the reason is on the line below it
            Err(e) => {
                let refused = self.0.rt.lock().unwrap().update_check.state == "refused";
                Err(Error::internal(if refused {
                    "Update file refused and ignored."
                } else {
                    "Couldn't check for updates."
                })
                .with_detail(e))
            }
        }
    }

    /// One check: GET the manifest and its signature, verify them, keep them. Records the
    /// time whatever the outcome (at most one automatic check a day, failures included,
    /// plus one retry an hour after a first bad signature).
    async fn update_check_once(&self) -> std::result::Result<(), CheckError> {
        let _one = self.0.update_lock.lock().await;
        self.update_button_check().await;
        let key = self.0.opts.update_public_key.clone();
        if !uc::key_is_set(&key) {
            self.0.rt.lock().unwrap().update_check.state = "no_key".into();
            self.refresh_update_health();
            return Err(CheckError::NoKey);
        }
        self.0.rt.lock().unwrap().update_check.state = "checking".into();
        self.emit(Event::Config);
        let url = self.0.opts.update_manifest_url.clone();
        let newest = self.0.store.read(|c| c.update_check.newest_timestamp);
        let clock = self.update_clock();
        let result = match uc::fetch(&url, self.0.opts.update_fetch_timeout).await {
            Ok((body, sig)) => uc::parse_signed(&body, sig.as_deref(), &key, newest, clock)
                .map(|v| (v, body, sig.unwrap_or_default())),
            Err(e) => Err(e),
        };
        let now = now_unix();
        let stamp = result.as_ref().ok().map(|(v, _, _)| v.timestamp);
        if let Err(e) = self.0.store.update(|c| {
            c.update_check.last_check = Some(now);
            c.update_check.last_failed = result.is_err();
            if let Some(t) = stamp {
                // Never ahead of this clock: a fix signed later with a correct clock is
                // always newer
                let keep = uc::newest_to_keep(t, clock);
                c.update_check.newest_timestamp = Some(
                    c.update_check
                        .newest_timestamp
                        .map_or(keep, |n| n.max(keep)),
                );
            }
        }) {
            crate::hlog!("pyrovision: update check: can't save the time of the check: {e}");
        }
        let out = match result {
            Ok((v, body, sig)) => {
                self.save_manifest(&body, &sig);
                let avail =
                    uc::available(&v.manifest, &self.installed_versions().await, cfg!(windows));
                // What the update file offers, said as such: an older tester release there
                // isn't "the latest" for a PC that runs a newer one (VM 0021 #16)
                crate::hlog!(
                    "pyrovision: update check: the update file offers Pyrovision {} ({})",
                    v.manifest.version,
                    if avail.is_some() {
                        "newer than this PC's"
                    } else {
                        "nothing newer for this PC"
                    }
                );
                let mut rt = self.0.rt.lock().unwrap();
                let c = &mut rt.update_check;
                c.state = "ok".into();
                c.error = None;
                c.manifest = Some(v.manifest);
                c.signed_at = Some(v.timestamp);
                c.bad_signatures = 0;
                c.retry_at = None;
                Ok(())
            }
            Err(e) => {
                crate::hlog!("pyrovision: update check: {e}");
                let auto = self.0.store.read(|c| c.update_check.auto);
                let retry = self.0.opts.update_retry_after.as_secs().max(1);
                let mut rt = self.0.rt.lock().unwrap();
                let c = &mut rt.update_check;
                c.retry_at = None;
                if maybe_out_of_step(&e) {
                    c.bad_signatures += 1;
                } else {
                    c.bad_signatures = 0;
                }
                if c.bad_signatures == 1 {
                    // Maybe the two files are out of step in the CDN's cache: once more later
                    // (automatically only when automatic checks are on)
                    c.state = "failed".into();
                    c.error = Some(if auto {
                        format!("{e} (the release may still be publishing, so it tries again in an hour)")
                    } else {
                        format!("{e} (the release may still be publishing, so check again later)")
                    });
                    c.retry_at = Some(now + retry);
                } else {
                    c.state = if e.is_refusal() { "refused" } else { "failed" }.into();
                    c.error = Some(e.to_string());
                }
                Err(e)
            }
        };
        self.refresh_update_health();
        self.emit(Event::Config);
        out
    }

    /// Background: the automatic checks (`update_check::next`). Spawn once. With the
    /// setting off or no signing key it only waits for the setting to change.
    pub async fn run_update_checks(self) {
        let (lo, hi) = self.0.opts.update_startup_delay;
        let delay = if hi > lo {
            lo + Duration::from_millis(rand::random_range(0..=(hi - lo).as_millis() as u64))
        } else {
            lo
        };
        let startup_at = now_unix() + delay.as_secs();
        let mut startup_done = false;
        loop {
            let now = now_unix();
            let s = self.0.store.read(|c| c.update_check);
            let (streaming, retry_at) = {
                let rt = self.0.rt.lock().unwrap();
                (rt.streaming, rt.update_check.retry_at)
            };
            let sched = uc::Schedule {
                enabled: s.auto,
                key_set: self.update_key_set(),
                streaming,
                startup_at,
                startup_done,
                last_check: s.last_check,
                retry_at,
            };
            let wait = match uc::next(now, &sched) {
                Next::CheckNow => {
                    // Its own task, two small requests, and never while a stream runs
                    let _ = self.update_check_once().await;
                    startup_done = true;
                    continue;
                }
                Next::Wait(secs) => {
                    if !startup_done && now >= startup_at && !streaming {
                        // The start check was skipped: a check ran within the hour
                        startup_done = true;
                    }
                    Duration::from_secs(secs.clamp(1, 3600))
                }
                // Look again when the setting changes (and hourly, cheaply)
                Next::Off => Duration::from_secs(3600),
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = self.0.update_wake.notified() => {}
            }
        }
    }

    /// The release page of the last good manifest, parsed and checked again (https, a
    /// GitHub host, no user info or port).
    pub fn update_page_url(&self) -> Result<String> {
        self.update_page().map(|u| u.as_str().to_string())
    }

    fn update_page(&self) -> Result<url::Url> {
        let page = self
            .0
            .rt
            .lock()
            .unwrap()
            .update_check
            .manifest
            .as_ref()
            .map(|m| m.page_url.clone())
            .ok_or_else(|| Error::not_found("No release page yet. Check for updates first."))?;
        uc::checked_url(&page, uc::PAGE_HOSTS).map_err(|e| {
            Error::internal(
                "The release page isn't on a site Pyrovision trusts. Check again later.",
            )
            .with_detail(e)
        })
    }

    /// "Download": the release page in the browser (the tester signs in there).
    /// Only the signed manifest's checked, re-serialised URL ever opens.
    pub fn open_update_page(&self) -> Result<()> {
        let url = self.update_page()?;
        uc::open_in_browser(&url).map_err(|e| {
            Error::internal("Couldn't open the browser. Try again.")
                .with_detail(format_args!("opening {}: {e}", url.as_str()))
        })
    }

    /// The Health line (no fix, no nag: a refused manifest is a warning).
    pub(super) fn update_check_health(&self) -> HealthCheck {
        const ID: &str = "update_check";
        const TITLE: &str = "Update check";
        let rt = self.0.rt.lock().unwrap().update_check.clone();
        let s = self.0.store.read(|c| c.update_check);
        if !self.update_key_set() {
            return HealthCheck::new(
                ID,
                TITLE,
                CheckState::Unknown,
                "Update signing key not set: this build doesn't check for updates.",
            );
        }
        let when = s
            .last_check
            .map(|t| format!(" (checked {})", crate::util::utc_rfc3339(t)))
            .unwrap_or_default();
        let later = if !s.auto {
            "Check now in Settings › Updates."
        } else if rt.retry_at.is_some() {
            "Tries again in an hour."
        } else {
            "Tries again tomorrow."
        };
        let now = self.update_clock();
        let stale = rt
            .signed_at
            .filter(|t| now.saturating_sub(*t) > uc::STALE_AFTER_S);
        // What was kept is never ahead of the clock at that check: ahead of it now means this
        // PC's clock went back (then older signed manifests could be taken again)
        let clock_back = s.newest_timestamp.filter(|n| *n > now.saturating_add(3600));
        // A refusal's or a failure's raw reason goes on its own line, not into the sentence
        match rt.state.as_str() {
            "ok" if clock_back.is_some() => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "This PC's clock is behind the newest update file (signed {}){when}. Check \
                     the clock.",
                    crate::util::utc_rfc3339(clock_back.unwrap_or_default())
                ),
            ),
            "refused" => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!("Update file refused and ignored{when}. {later}"),
            )
            .with_reason(rt.error),
            "failed" => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Unknown,
                format!("Couldn't check for updates{when}. {later}"),
            )
            .with_reason(rt.error),
            "ok" if stale.is_some() => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "The newest update file is over 90 days old (signed {}){when}. Check the \
                     release page by hand.",
                    crate::util::utc_rfc3339(stale.unwrap_or_default())
                ),
            ),
            "ok" => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Ok,
                format!(
                    "Latest is Pyrovision {}{when}. Settings › Updates shows if it's newer.",
                    rt.manifest.map(|m| m.version).unwrap_or_default()
                ),
            ),
            _ if s.auto => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Ok,
                format!("On: once a day, and shortly after Pyrovision Host starts{when}."),
            ),
            _ => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Ok,
                format!("Automatic checks are off (Settings › Updates){when}."),
            ),
        }
    }

    /// Put the current update line into the cached Health list.
    fn refresh_update_health(&self) {
        let line = self.update_check_health();
        let mut rt = self.0.rt.lock().unwrap();
        // Before Health's first run there's no list: it adds the line itself
        if rt.health.is_empty() {
            return;
        }
        match rt.health.iter_mut().find(|c| c.id == line.id) {
            Some(c) => *c = line,
            None => rt.health.push(line),
        }
    }

    /// Link v1.12: the TV app update for this device, when the last good manifest offers a
    /// higher `versionCode` than the device reported.
    pub(super) fn tv_update_for(&self, device_id: &str) -> Option<StatusUpdate> {
        let code = self.0.store.read(|c| {
            c.devices
                .iter()
                .find(|d| d.device_id == device_id)
                .and_then(|d| d.app.as_ref().map(|a| a.version_code))
        });
        let rt = self.0.rt.lock().unwrap();
        let m = rt.update_check.manifest.as_ref()?;
        uc::tv_update(m, code).map(|tv| StatusUpdate { tv })
    }

    /// `POST /v1/client/app` (link v1.12): the device's app version, kept with its pairing.
    pub fn record_client_app(&self, device_id: &str, app: ClientApp) -> Result<()> {
        app.validate().map_err(Error::bad_request)?;
        let mut changed = false;
        let found = self.0.store.update_quiet(|c| {
            c.devices
                .iter_mut()
                .find(|d| d.device_id == device_id)
                .map(|d| {
                    if d.app.as_ref() != Some(&app) {
                        changed = true;
                    }
                })
                .is_some()
        });
        if !found {
            return Err(Error::not_found("Unknown device"));
        }
        if changed {
            self.0.store.update(|c| {
                if let Some(d) = c.devices.iter_mut().find(|d| d.device_id == device_id) {
                    d.app = Some(app);
                }
            })?;
            self.emit(Event::Pairing);
        }
        Ok(())
    }

    /// For an install: the sha256 the last good manifest gives for each picked file (by
    /// file name; checked while the file is copied into the inbox), and the picked files it
    /// doesn't list ("a local build?"; `None` when there is no manifest or all are listed).
    pub(super) fn update_file_hashes(
        &self,
        files: &[PackageFile],
    ) -> (HashMap<String, String>, Option<String>) {
        let Some(m) = self.0.rt.lock().unwrap().update_check.manifest.clone() else {
            return (HashMap::new(), None);
        };
        let mut expected = HashMap::new();
        let mut unlisted = vec![];
        for f in files {
            let name = f.file_name();
            match uc::expected_sha256(&m, &name) {
                Some(h) => {
                    expected.insert(name, h);
                }
                None => unlisted.push(name),
            }
        }
        let unlisted = (!unlisted.is_empty()).then(|| unlisted.join(", "));
        (expected, unlisted)
    }
}
