//! The Windows update button (release plan R2.58): what joins the update client
//! ([`crate::release_client`]), the installer path ([`crate::release_install`]) and the admin
//! verbs `update-install` and `update-wait` ([`crate::platform::admin`]). The flow, the waiter
//! copy, the sweep of stale folders and the repair decision are in `release_install.rs`'s module
//! doc; the Win32 side is `release_install/win.rs`.
//!
//! Everything here is platform-independent and tested on Linux with fakes:
//!
//! - [`install_offered`]: the waiter's work. Its own check of the origins, the offer must be the
//!   versionCode the user saw, [`crate::release_install::msi_to_install`], the download from the
//!   entry's own URLs, then [`crate::release_install::install_msi`].
//! - [`exit_code`] and [`Outcome::from_exit`]: the exit code an elevated run ends with, and what
//!   the Host makes of it; [`Outcome::message`]: the sentence Settings › Updates shows.
//! - [`sweep_action`]: the sweep's rules, given what Windows says about one folder.
//! - [`waiter_exe_ok`]: where the waiter may run from.
//! - [`HttpFetcher`], [`build_info`], [`Production`]: the real network, the build's own release
//!   number and the production client. A build without the build overlay's versionCode makes no
//!   client: nothing is fetched and no button shows.

use crate::release_client::{
    parse_http_date, Answer, BuildInfo, Client, Clock, Fetcher, Origins, Response, SystemClock,
    UpdateState,
};
use crate::release_install::{self as ri, InstallError, Installed, Platform, SignerPolicy};
use crate::release_manifest::{verify_downloaded_bytes, Channel, ReleaseFile};
use std::future::Future;
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

/// The largest installer downloaded (the whole file is held in memory before it is staged).
pub const MAX_MSI_BYTES: u64 = 1024 * 1024 * 1024;

/// Exit codes of `update-install` and `update-wait` besides `msiexec`'s own (0, 3010, 1641,
/// 1602, 1618 and its failures, passed through) and the dispatcher's 1 and 2. Bit 29 set:
/// "Bit 29 is reserved for application-defined error codes; no system error code has this bit
/// set" (<https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-setlasterror>,
/// read 2026-12-03), so none of them is a code `msiexec` can give.
pub mod exit {
    /// A check refused the file: size, SHA-256, signature, signer, or this build's pins.
    pub const REFUSED: i32 = 0x2000_0001;
    /// A file or process step failed before `msiexec` ran (the download included).
    pub const IO: i32 = 0x2000_0002;
    /// The waiter's own check does not offer the versionCode the user saw.
    pub const NOT_OFFERED: i32 = 0x2000_0003;
}

/// What Settings › Updates says while the elevated install runs: from the UAC prompt through
/// the download to the end (R2.58 review L5). W14: with its full UI, `msiexec` shows Windows'
/// own "another installation is in progress" box and waits there.
pub const WAITING: &str = "Installing the update. Windows may ask for permission first. If its \
                           installer says another installation is in progress, let that one \
                           end, then choose Retry.";

/// Why the waiter installed nothing, or how the install ended badly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// The waiter's own check does not offer what the user saw.
    NotOffered(String),
    Install(InstallError),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::NotOffered(why) => write!(f, "nothing installed: {why}"),
            UpdateError::Install(e) => e.fmt(f),
        }
    }
}

/// The exit code of a waiter run that ended with `r`.
pub fn exit_code(r: &Result<Installed, UpdateError>) -> i32 {
    use ri::msi_code as m;
    match r {
        Ok(Installed::Done) => m::SUCCESS as i32,
        Ok(Installed::RestartNeeded) => m::SUCCESS_REBOOT_REQUIRED as i32,
        Ok(Installed::Restarting) => m::SUCCESS_REBOOT_INITIATED as i32,
        Err(UpdateError::NotOffered(_)) => exit::NOT_OFFERED,
        Err(UpdateError::Install(e)) => match e {
            InstallError::Refused(_) => exit::REFUSED,
            InstallError::Io(_) => exit::IO,
            InstallError::Cancelled => m::INSTALL_USEREXIT as i32,
            InstallError::AlreadyRunning => m::INSTALL_ALREADY_RUNNING as i32,
            // msiexec's own codes are below bit 29; a code that would read as success or as
            // one of ours is reported as a plain failure
            InstallError::Failed(c) if *c == 0 || *c & 0x2000_0000 != 0 => {
                crate::platform::admin::EXIT_FAILED
            }
            InstallError::Failed(c) => *c as i32,
        },
    }
}

/// How an elevated update run ended, as the unelevated Host reads its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Installed(Installed),
    Cancelled,
    AlreadyRunning,
    /// `msiexec` failed with this code.
    MsiFailed(u32),
    Refused,
    Io,
    NotOffered,
    /// The elevated copy refused its command line or its own location (nothing ran).
    CommandRefused,
    /// Any other failure of the elevated copy.
    Failed,
    /// The elevated copy stopped with a code that is neither msiexec's nor ours: a crash (an
    /// NTSTATUS such as 0xC0000135, a DLL not found) or a Rust panic (101). Whether the install
    /// ran is not known (R2.58 review L4).
    Crashed(u32),
}

/// The exit code of a Rust program whose main thread panicked. ASSUMED from Rust's behaviour
/// (not checked on Windows here; a panicking `--admin` run in the test VM would check it). It
/// is not on msiexec's list
/// (<https://learn.microsoft.com/en-us/windows/win32/msi/error-codes>, read 2026-12-03).
const RUST_PANIC: u32 = 101;

impl Outcome {
    pub fn from_exit(code: u32) -> Outcome {
        use crate::platform::admin::{EXIT_FAILED, EXIT_REFUSED};
        use ri::msi_code as m;
        match code {
            m::SUCCESS => Outcome::Installed(Installed::Done),
            m::SUCCESS_REBOOT_REQUIRED => Outcome::Installed(Installed::RestartNeeded),
            m::SUCCESS_REBOOT_INITIATED => Outcome::Installed(Installed::Restarting),
            m::INSTALL_USEREXIT => Outcome::Cancelled,
            m::INSTALL_ALREADY_RUNNING => Outcome::AlreadyRunning,
            c if c == EXIT_REFUSED as u32 => Outcome::CommandRefused,
            c if c == EXIT_FAILED as u32 => Outcome::Failed,
            c if c == exit::REFUSED as u32 => Outcome::Refused,
            c if c == exit::IO as u32 => Outcome::Io,
            c if c == exit::NOT_OFFERED as u32 => Outcome::NotOffered,
            // msiexec's codes are its list's or "any error in Winerror.h"
            // (<https://learn.microsoft.com/en-us/windows/win32/msi/error-codes>), and those
            // run 0 to 15999
            // (<https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes>, both
            // read 2026-12-03); an NTSTATUS crash code is far above
            c if c < 0x1_0000 && c != RUST_PANIC => Outcome::MsiFailed(c),
            c => Outcome::Crashed(c),
        }
    }

    /// The install ran to the end.
    pub fn installed(&self) -> bool {
        matches!(self, Outcome::Installed(_))
    }

    /// Settings › Updates' sentence.
    pub fn message(&self) -> String {
        match self {
            Outcome::Installed(Installed::Done) => "The update is installed.".into(),
            Outcome::Installed(Installed::RestartNeeded) => {
                "The update is installed. Restart Windows to finish it.".into()
            }
            Outcome::Installed(Installed::Restarting) => {
                "Windows is restarting to finish the update.".into()
            }
            Outcome::Cancelled => InstallError::Cancelled.to_string(),
            Outcome::AlreadyRunning => InstallError::AlreadyRunning.to_string(),
            Outcome::MsiFailed(c) => InstallError::Failed(*c).to_string(),
            Outcome::Refused => {
                "The update was not installed: the file did not pass the checks.".into()
            }
            Outcome::Io => "The update could not be prepared. Try again.".into(),
            Outcome::NotOffered => {
                "This update is no longer offered. Check for updates again.".into()
            }
            Outcome::CommandRefused => "The update was refused. Nothing was installed.".into(),
            Outcome::Failed => "The update didn't work. Nothing was installed.".into(),
            Outcome::Crashed(c) => format!(
                "The updater stopped unexpectedly (code 0x{c:08X}). Check for updates to see \
                 which version is installed."
            ),
        }
    }
}

/// The offer the button installs.
pub fn offered_msi<F: Fetcher, C: Clock>(client: &Client<F, C>) -> Option<(u64, String)> {
    ri::windows_offer(client).map(|o| (o.version_code, o.version))
}

/// The entry to install: the client's offer must be `version_code` (what the user saw), and
/// its MSI one [`crate::release_client::Client::installable`] accepts.
pub fn plan<F: Fetcher, C: Clock>(
    client: &Client<F, C>,
    version_code: u64,
) -> Result<ReleaseFile, UpdateError> {
    let offer = ri::windows_offer(client)
        .ok_or_else(|| UpdateError::NotOffered("no update is offered".into()))?;
    if offer.version_code != version_code {
        return Err(UpdateError::NotOffered(format!(
            "version {} is offered now, not the one chosen",
            offer.version
        )));
    }
    ri::msi_to_install(client).map_err(UpdateError::NotOffered)
}

/// The installer's bytes from the entry's own URLs, in order; the first answer whose size and
/// SHA-256 match is taken. `install_msi` checks them again once they are staged.
pub async fn download<F: Fetcher>(f: &F, entry: &ReleaseFile) -> Result<Vec<u8>, InstallError> {
    if entry.size > MAX_MSI_BYTES {
        return Err(InstallError::Refused(format!(
            "the installer is larger than {MAX_MSI_BYTES} bytes"
        )));
    }
    let mut bad: Option<String> = None;
    let mut last = "the release lists no address for it".to_string();
    for url in &entry.urls {
        match f.get(url, entry.size as usize).await.answer {
            Answer::Body(b) => match verify_downloaded_bytes(entry, &b) {
                Ok(()) => return Ok(b),
                Err(e) => bad = Some(e),
            },
            Answer::Status(c) => last = format!("HTTP {c}"),
            Answer::TooLarge => bad = Some("the file is larger than listed".into()),
            Answer::NoAnswer(why) => last = format!("no answer ({why})"),
        }
    }
    match bad {
        Some(why) => Err(InstallError::Refused(why)),
        None => Err(InstallError::Io(format!(
            "downloading the installer: {last}"
        ))),
    }
}

/// The waiter's work: its own check, the plan, the download, the install. `policy` is
/// [`crate::release_install::SIGNER`] in every product build ([`Production`]); only the
/// Windows test driver passes its test certificate's pins.
pub async fn install_offered<F: Fetcher, C: Clock, P: Platform>(
    client: &mut Client<F, C>,
    platform: &mut P,
    version_code: u64,
    policy: &SignerPolicy,
) -> Result<Installed, UpdateError> {
    client.check().await;
    let entry = plan(client, version_code)?;
    let bytes = download(client.fetcher(), &entry)
        .await
        .map_err(UpdateError::Install)?;
    ri::install_msi(platform, &entry, &mut Cursor::new(bytes), policy).map_err(UpdateError::Install)
}

// ------------------------------------------------------------------ the sweep

/// The only files the sweep removes from a folder: the staged installer and the waiter copy.
pub const SWEEP_FILES: [&str; 2] = [ri::STAGED_FILE, WAITER_EXE];
/// The waiter copy's file name in its folder.
pub const WAITER_EXE: &str = "pyrovision.exe";

/// `Pyrovision-update-` and 16 lowercase hex digits, as `WinPlatform::create` names them.
pub fn is_update_folder_name(name: &str) -> bool {
    name.strip_prefix(ri::FOLDER_PREFIX).is_some_and(|h| {
        h.len() == 16
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// What Windows said about one candidate, read through a handle opened without following
/// reparse points.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderFacts {
    pub directory: bool,
    pub reparse_point: bool,
    /// The owner and DACL as SDDL (`O:BAD:P(…)`), when they could be read.
    pub sddl: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SweepAction {
    /// Remove [`SWEEP_FILES`], then the folder if it is then empty.
    Remove,
    Leave(&'static str),
}

/// A folder this Host made: owner Administrators or SYSTEM and exactly the update folder's
/// access list ([`crate::release_install::FOLDER_SDDL`]). A folder a standard user made (in
/// ProgramData it can, R2.29 W22) has that user as its owner.
pub fn is_our_folder_sddl(sddl: &str) -> bool {
    ["O:BA", "O:SY"]
        .iter()
        .any(|o| sddl.strip_prefix(o) == Some(ri::FOLDER_SDDL))
}

/// The sweep's rule for one folder (R2.29 review F4): never a reparse point (a junction is
/// never followed nor removed), never anything but a plain folder this Host made.
pub fn sweep_action(f: &FolderFacts) -> SweepAction {
    if f.reparse_point {
        return SweepAction::Leave("a reparse point");
    }
    if !f.directory {
        return SweepAction::Leave("not a folder");
    }
    match &f.sddl {
        None => SweepAction::Leave("its owner and access list could not be read"),
        Some(s) if !is_our_folder_sddl(s) => SweepAction::Leave("not made by Pyrovision"),
        Some(_) => SweepAction::Remove,
    }
}

/// The waiter may run only as [`WAITER_EXE`] directly in an update folder of `updates`
/// ([`crate::release_install::UPDATES_DIR`]; the folders' own checks are the Windows side's).
/// Never from the install folder (R2.29 W18i: Restart Manager closes a waiter there).
pub fn waiter_exe_ok(updates: &Path, exe: &Path) -> bool {
    let (Some(dir), Some(file)) = (exe.parent(), exe.file_name()) else {
        return false;
    };
    let same = |a: &Path, b: &Path| {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    };
    file.to_string_lossy().eq_ignore_ascii_case(WAITER_EXE)
        && dir.parent().is_some_and(|p| same(p, updates))
        && dir
            .file_name()
            .is_some_and(|n| is_update_folder_name(&n.to_string_lossy()))
}

// ------------------------------------------------------------------ production

/// The release number and channel the build overlay passes in (design release-json.md section
/// 6, M13), as `PYROVISION_RELEASE_VERSION_CODE` and `PYROVISION_RELEASE_CHANNEL` at build time,
/// and the floors (section 4.3, L9) as `PYROVISION_RELEASE_FLOORS`: JSON in
/// `update-state.json`'s shape of which only `testers`, `public` and `revoked` are read. Every
/// client starts from them, the elevated waiter's too (R2.58 review L2). The sign box's build
/// overlay (R2.42) must set it; a build without it starts from none, one with bad JSON makes no
/// client.
pub fn build_info() -> Option<BuildInfo> {
    build_info_from(
        option_env!("PYROVISION_RELEASE_VERSION_CODE"),
        option_env!("PYROVISION_RELEASE_CHANNEL"),
        option_env!("PYROVISION_RELEASE_FLOORS"),
    )
}

pub fn build_info_from(
    code: Option<&str>,
    channel: Option<&str>,
    floors: Option<&str>,
) -> Option<BuildInfo> {
    let code = code?;
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let version_code: u64 = code.parse().ok().filter(|c| *c > 0)?;
    let channel = match channel? {
        "testers" => Channel::Testers,
        "public" => Channel::Public,
        _ => return None,
    };
    let floors = match floors.map(str::trim) {
        None | Some("") => UpdateState::default(),
        Some(json) => {
            // An object only (serde would also read a struct from a JSON array)
            let v: serde_json::Value = serde_json::from_str(json).ok()?;
            if !v.is_object() {
                return None;
            }
            let s: UpdateState = serde_json::from_value(v).ok()?;
            UpdateState {
                testers: s.testers,
                public: s.public,
                revoked: s.revoked,
                ..UpdateState::default()
            }
        }
    };
    Some(BuildInfo {
        version_code,
        channel,
        floors,
    })
}

/// The real network, with today's update check's rules (`update_check::fetch`): HTTPS only, the
/// generic User-Agent, no cookies, no referer. Manifests follow redirects only within their
/// host; an installer may follow HTTPS redirects to another host (GitHub's release assets do),
/// since its bytes are checked against the signed SHA-256 anyway.
pub struct HttpFetcher {
    manifests: reqwest::Client,
    files: reqwest::Client,
}

/// A manifest or root, or an installer.
fn is_file_url(url: &str) -> bool {
    url.ends_with(".msi")
}

impl HttpFetcher {
    pub fn new() -> Result<Self, String> {
        let base = |redirect| {
            reqwest::Client::builder()
                .user_agent(crate::update_check::USER_AGENT)
                .timeout(Duration::from_secs(600))
                .connect_timeout(Duration::from_secs(15))
                .redirect(redirect)
                .referer(false)
                .https_only(true)
                .build()
                .map_err(|e| e.to_string())
        };
        let same_host = reqwest::redirect::Policy::custom(|a| {
            let first = a.previous().first().and_then(|u| u.host_str());
            if a.previous().len() > 3 {
                a.error("too many redirects")
            } else if first.is_some() && a.url().host_str() == first {
                a.follow()
            } else {
                a.stop()
            }
        });
        Ok(HttpFetcher {
            manifests: base(same_host)?,
            files: base(reqwest::redirect::Policy::limited(5))?,
        })
    }

    async fn fetch(&self, url: &str, max: usize) -> Response {
        let client = if is_file_url(url) {
            &self.files
        } else {
            &self.manifests
        };
        let mut resp = match client.get(url).send().await {
            Ok(r) => r,
            Err(e) => {
                return Response {
                    answer: Answer::NoAnswer(e.without_url().to_string()),
                    date: None,
                }
            }
        };
        let date = resp
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_http_date);
        if resp.status() != reqwest::StatusCode::OK {
            return Response {
                answer: Answer::Status(resp.status().as_u16()),
                date,
            };
        }
        let mut body = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => {
                    if body.len() + c.len() > max {
                        return Response {
                            answer: Answer::TooLarge,
                            date,
                        };
                    }
                    body.extend_from_slice(&c);
                }
                Ok(None) => break,
                Err(e) => {
                    return Response {
                        answer: Answer::NoAnswer(e.without_url().to_string()),
                        date,
                    }
                }
            }
        }
        Response {
            answer: Answer::Body(body),
            date,
        }
    }
}

impl Fetcher for HttpFetcher {
    fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send {
        self.fetch(url, max)
    }
}

/// What the elevated copies use: the production client and pins, or the Windows test driver's.
pub trait UpdateDeps {
    type F: Fetcher;
    type C: Clock;
    /// A client from the build's own root chain and release number. The elevated copies read
    /// no file of the user's: the state starts from the build (`None`).
    fn client(&self) -> Result<Client<Self::F, Self::C>, String>;
    fn policy(&self) -> &SignerPolicy;
}

/// Every product build: root v1 built in, the production origins, [`crate::release_install::SIGNER`].
pub struct Production;

impl Production {
    /// The client of a product build; `state` is the unelevated Host's own `update-state.json`.
    pub fn client_with(
        state: Option<UpdateState>,
    ) -> Result<Client<HttpFetcher, SystemClock>, String> {
        let chain = crate::release_root::embedded_chain()?;
        let build = build_info().ok_or("this build has no release number")?;
        let tester = build.channel == Channel::Testers;
        Ok(Client::new(
            HttpFetcher::new()?,
            SystemClock,
            Origins::production(),
            build,
            chain,
            state,
            tester,
        ))
    }
}

impl UpdateDeps for Production {
    type F = HttpFetcher;
    type C = SystemClock;
    fn client(&self) -> Result<Client<HttpFetcher, SystemClock>, String> {
        Production::client_with(None)
    }
    fn policy(&self) -> &SignerPolicy {
        &ri::SIGNER
    }
}

/// The Host's side of the button: the client's check, and the elevated install. Behind a
/// trait so the Host's tests run without Windows or a network (`HostOptions::update_button`).
pub trait UpdateButton: Send + Sync + std::fmt::Debug {
    /// The client's own check; the installer offered, if exactly one is (`None` too when this
    /// build makes no client).
    fn check(&self) -> std::pin::Pin<Box<dyn Future<Output = Option<MsiOffer>> + Send + '_>>;
    /// The elevated install of `version_code`, waited on.
    fn install(
        &self,
        version_code: u64,
    ) -> std::pin::Pin<Box<dyn Future<Output = Outcome> + Send + '_>>;
}

/// What the button offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsiOffer {
    pub version_code: u64,
    pub version: String,
}

/// The button of a Windows product build: the production client with the Host's own
/// `update-state.json`, and `update-install` through UAC.
#[cfg(windows)]
#[derive(Debug)]
pub struct WinButton {
    pub state_dir: Option<std::path::PathBuf>,
}

#[cfg(windows)]
impl WinButton {
    fn check_now(dir: Option<std::path::PathBuf>) -> Option<MsiOffer> {
        let state = match &dir {
            Some(d) => match UpdateState::load_or_set_aside(d) {
                Ok((s, note)) => {
                    if let Some(n) = note {
                        crate::hlog!("pyrovision: update client: {n}");
                    }
                    s
                }
                Err(e) => {
                    crate::hlog!("pyrovision: update client: {e}");
                    return None;
                }
            },
            None => None,
        };
        let mut client = Production::client_with(state).ok()?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(client.check());
        if let Some(d) = &dir {
            if let Err(e) = client.state().save(d) {
                crate::hlog!("pyrovision: update client: can't keep its state: {e}");
            }
        }
        offered_msi(&client).map(|(version_code, version)| MsiOffer {
            version_code,
            version,
        })
    }
}

#[cfg(windows)]
impl UpdateButton for WinButton {
    fn check(&self) -> std::pin::Pin<Box<dyn Future<Output = Option<MsiOffer>> + Send + '_>> {
        let dir = self.state_dir.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || WinButton::check_now(dir))
                .await
                .ok()
                .flatten()
        })
    }

    fn install(
        &self,
        version_code: u64,
    ) -> std::pin::Pin<Box<dyn Future<Output = Outcome> + Send + '_>> {
        Box::pin(async move {
            let r = tokio::task::spawn_blocking(move || {
                crate::platform::windows::install_update(version_code)
            })
            .await;
            match r {
                Ok(Ok(o)) => o,
                Ok(Err(e)) => {
                    crate::hlog!("pyrovision: update: {}", e.message);
                    Outcome::Failed
                }
                Err(_) => Outcome::Failed,
            }
        })
    }
}

/// The button this build has: on Windows, [`WinButton`] (which shows nothing until the build
/// has root v1 and its release number); elsewhere none.
pub fn default_button(
    state_dir: Option<std::path::PathBuf>,
) -> Option<std::sync::Arc<dyn UpdateButton>> {
    #[cfg(windows)]
    {
        Some(std::sync::Arc::new(WinButton { state_dir }))
    }
    #[cfg(not(windows))]
    {
        let _ = state_dir;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_client::Origin;
    use crate::release_manifest::{tests as mt, Version};
    use crate::release_root::testroots;
    use crate::release_sig::testkit::sign_release;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io;
    use std::rc::Rc;
    use std::sync::Mutex;

    const BYTES: &[u8] = b"an msi for the update button test";
    const NAME: &str = "Pyrovision-Host-0.2.5-e01-x64.msi";
    const URL: &str =
        "https://pkg.pyrovision.app/releases/0.2.5-e01/Pyrovision-Host-0.2.5-e01-x64.msi";

    #[derive(Default)]
    struct Net {
        files: Mutex<HashMap<String, Vec<u8>>>,
        asked: Mutex<Vec<String>>,
    }

    impl Fetcher for Net {
        fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send {
            self.asked.lock().unwrap().push(url.to_string());
            let answer = match self.files.lock().unwrap().get(url) {
                Some(b) if b.len() > max => Answer::TooLarge,
                Some(b) => Answer::Body(b.clone()),
                None => Answer::Status(404),
            };
            std::future::ready(Response { answer, date: None })
        }
    }

    struct Fixed;
    impl Clock for Fixed {
        fn wall(&self) -> i64 {
            1_796_860_800 // as release_client's tests (T0)
        }
        fn boot(&self) -> u64 {
            100
        }
        fn awake(&self) -> u64 {
            100
        }
    }

    fn sha(b: &[u8]) -> String {
        crate::release_manifest::hex(&<sha2::Sha256 as sha2::Digest>::digest(b))
    }

    /// The drop manifest for `version`, its MSI entry the bytes given, and with `extra_msi` a
    /// second MSI.
    fn manifest(version: &str, msi: &[u8], extra_msi: bool) -> Vec<u8> {
        let mut v = mt::drop_json();
        let text = serde_json::to_string(&v)
            .unwrap()
            .replace("0.2.5-e01", version);
        v = serde_json::from_str(&text).unwrap();
        v.insert(
            "versionCode".into(),
            Version::parse(version).unwrap().code().into(),
        );
        let name = NAME.replace("0.2.5-e01", version);
        let mut files = v["files"].as_array().unwrap().clone();
        let i = files.iter().position(|f| f["kind"] == "msi").unwrap();
        files[i] = serde_json::json!({
            "name": name, "size": msi.len(), "sha256": sha(msi), "kind": "msi",
            "platform": "windows-x64", "urls": [URL.replace("0.2.5-e01", version)]});
        if extra_msi {
            let n2 = name.replace("x64", "x64-b");
            files.push(serde_json::json!({
                "name": n2, "size": 3, "sha256": sha(b"abc"), "kind": "msi",
                "platform": "windows-x64",
                "urls": [format!("https://pkg.pyrovision.app/releases/{version}/{n2}")]}));
        }
        v.insert("files".into(), files.into());
        mt::write(&v)
    }

    fn net_with(m: &[u8], msi: &[u8], version: &str) -> Net {
        let n = Net::default();
        let sig = sign_release(1, m);
        for o in Origin::ALL {
            let u = Origins::production().url(o, "testers.json");
            n.files.lock().unwrap().insert(u.clone(), m.to_vec());
            n.files
                .lock()
                .unwrap()
                .insert(format!("{u}.sig"), sig.clone().into_bytes());
        }
        n.files
            .lock()
            .unwrap()
            .insert(URL.replace("0.2.5-e01", version), msi.to_vec());
        n
    }

    fn client(net: &Net) -> Client<&Net, Fixed> {
        let build = BuildInfo {
            version_code: Version::parse("0.2.4").unwrap().code(),
            channel: Channel::Testers,
            floors: UpdateState::default(),
        };
        Client::new(
            net,
            Fixed,
            Origins::production(),
            build,
            testroots::chain(),
            None,
            true,
        )
    }

    fn run<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    fn code(v: &str) -> u64 {
        Version::parse(v).unwrap().code()
    }

    /// A fake Windows: records the steps and the bytes staged.
    #[derive(Default)]
    struct Win {
        log: Rc<RefCell<Vec<String>>>,
        written: Rc<RefCell<Vec<u8>>>,
        exit: u32,
    }
    struct Staged(Rc<RefCell<Vec<u8>>>);
    impl io::Write for Staged {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Platform for Win {
        type Staged = Staged;
        type Held = io::Cursor<Vec<u8>>;
        fn create(&mut self) -> io::Result<Staged> {
            self.log.borrow_mut().push("create".into());
            Ok(Staged(self.written.clone()))
        }
        fn reopen(&mut self, _: Staged) -> io::Result<Self::Held> {
            Ok(io::Cursor::new(self.written.borrow().clone()))
        }
        fn signer(&mut self, _: &Self::Held) -> Result<ri::SignerInfo, String> {
            Ok(ri::SignerInfo {
                ekus: [
                    TEST_EKU,
                    ri::oid::CODE_SIGNING,
                    ri::oid::ARTIFACT_SIGNING_PUBLIC_TRUST,
                ]
                .map(String::from)
                .to_vec(),
                organization: Some("TEST".into()),
            })
        }
        fn run_msiexec(&mut self, _: &Self::Held) -> io::Result<u32> {
            self.log.borrow_mut().push("msiexec".into());
            Ok(self.exit)
        }
        fn clean_up(&mut self) {
            self.log.borrow_mut().push("clean_up".into());
        }
    }
    const TEST_EKU: &str = "2.999.258.1";
    const POLICY: SignerPolicy = SignerPolicy {
        profile_eku: TEST_EKU,
        organization: "TEST",
        artifact_signing: false,
    };

    #[test]
    fn the_offer_the_user_saw_is_installed() {
        let m = manifest("0.2.5-e01", BYTES, false);
        let net = net_with(&m, BYTES, "0.2.5-e01");
        let mut c = client(&net);
        let mut w = Win::default();
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert_eq!(r, Ok(Installed::Done));
        assert_eq!(*w.written.borrow(), BYTES);
        assert_eq!(*w.log.borrow(), ["create", "msiexec", "clean_up"]);
        assert_eq!(exit_code(&r), 0);
        assert!(net.asked.lock().unwrap().iter().any(|u| u == URL));
    }

    #[test]
    fn another_offer_or_none_installs_nothing() {
        // The user saw e01; the origins now offer e02: refused before any download
        let m = manifest("0.2.5-e02", BYTES, false);
        let net = net_with(&m, BYTES, "0.2.5-e02");
        let mut c = client(&net);
        let mut w = Win::default();
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert!(matches!(r, Err(UpdateError::NotOffered(_))), "{r:?}");
        assert_eq!(exit_code(&r), exit::NOT_OFFERED);
        assert!(w.log.borrow().is_empty());
        assert!(!net
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|u| u.ends_with(".msi")));
        // Nothing offered at all (no manifest anywhere)
        let net = Net::default();
        let mut c = client(&net);
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert!(matches!(r, Err(UpdateError::NotOffered(_))));
        // Two installers in the offer: no button, and the waiter refuses
        let m = manifest("0.2.5-e01", BYTES, true);
        let net = net_with(&m, BYTES, "0.2.5-e01");
        let mut c = client(&net);
        run(c.check());
        assert_eq!(offered_msi(&c), None);
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert!(matches!(r, Err(UpdateError::NotOffered(_))));
        assert!(w.log.borrow().is_empty());
    }

    #[test]
    fn the_button_shows_one_installer() {
        let m = manifest("0.2.5-e01", BYTES, false);
        let net = net_with(&m, BYTES, "0.2.5-e01");
        let mut c = client(&net);
        assert_eq!(offered_msi(&c), None);
        run(c.check());
        assert_eq!(
            offered_msi(&c),
            Some((code("0.2.5-e01"), "0.2.5-e01".to_string()))
        );
    }

    #[test]
    fn bad_downloads_are_refused_before_staging() {
        // The origin serves other bytes than the signed SHA-256: refused, nothing staged
        let m = manifest("0.2.5-e01", BYTES, false);
        let other = b"an msi for the update button tesT";
        let net = net_with(&m, other, "0.2.5-e01");
        let mut c = client(&net);
        let mut w = Win::default();
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert!(
            matches!(&r, Err(UpdateError::Install(InstallError::Refused(_)))),
            "{r:?}"
        );
        assert_eq!(exit_code(&r), exit::REFUSED);
        assert!(w.log.borrow().is_empty());
        // Larger than listed
        let net = net_with(&m, &[BYTES, b"x"].concat(), "0.2.5-e01");
        let mut c = client(&net);
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert!(matches!(
            r,
            Err(UpdateError::Install(InstallError::Refused(_)))
        ));
        // Missing: an Io error naming the status
        let net = net_with(&m, BYTES, "0.2.5-e01");
        net.files.lock().unwrap().remove(URL);
        let mut c = client(&net);
        let r = run(install_offered(&mut c, &mut w, code("0.2.5-e01"), &POLICY));
        assert_eq!(
            r,
            Err(UpdateError::Install(InstallError::Io(
                "downloading the installer: HTTP 404".into()
            )))
        );
        assert_eq!(exit_code(&r), exit::IO);
        assert!(w.log.borrow().is_empty());
    }

    #[test]
    fn this_builds_signer_refuses_another_signer() {
        let m = manifest("0.2.5-e01", BYTES, false);
        let net = net_with(&m, BYTES, "0.2.5-e01");
        let mut c = client(&net);
        let mut w = Win::default();
        let r = run(install_offered(
            &mut c,
            &mut w,
            code("0.2.5-e01"),
            Production.policy(),
        ));
        // Only a staging build without its settings has no signer pinned.
        let unset = cfg!(feature = "staging")
            && ri::SIGNER
                .profile_eku
                .starts_with(crate::release_root::PIN_PLACEHOLDER_PREFIX);
        let why = if unset {
            "this build has no signer pinned"
        } else {
            "the signer certificate is not from Pyrovision's signing profile"
        };
        assert_eq!(
            r,
            Err(UpdateError::Install(InstallError::Refused(why.into())))
        );
        assert!(!w.log.borrow().contains(&"msiexec".to_string()));
    }

    #[test]
    fn exit_codes_round_trip_to_the_hosts_words() {
        use InstallError as E;
        let cases: Vec<(Result<Installed, UpdateError>, Outcome)> = vec![
            (Ok(Installed::Done), Outcome::Installed(Installed::Done)),
            (
                Ok(Installed::RestartNeeded),
                Outcome::Installed(Installed::RestartNeeded),
            ),
            (
                Ok(Installed::Restarting),
                Outcome::Installed(Installed::Restarting),
            ),
            (Err(UpdateError::Install(E::Cancelled)), Outcome::Cancelled),
            (
                Err(UpdateError::Install(E::AlreadyRunning)),
                Outcome::AlreadyRunning,
            ),
            (
                Err(UpdateError::Install(E::Failed(1603))),
                Outcome::MsiFailed(1603),
            ),
            (
                Err(UpdateError::Install(E::Refused("x".into()))),
                Outcome::Refused,
            ),
            (Err(UpdateError::Install(E::Io("x".into()))), Outcome::Io),
            (
                Err(UpdateError::NotOffered("x".into())),
                Outcome::NotOffered,
            ),
            // codes that would read as success or as ours are plain failures
            (Err(UpdateError::Install(E::Failed(0))), Outcome::Failed),
            (
                Err(UpdateError::Install(E::Failed(0x2000_0001))),
                Outcome::Failed,
            ),
        ];
        for (r, o) in cases {
            assert_eq!(Outcome::from_exit(exit_code(&r) as u32), o, "{r:?}");
        }
        assert_eq!(Outcome::from_exit(2), Outcome::CommandRefused);
        // L4: crashes and panics are not Windows Installer codes
        assert_eq!(Outcome::from_exit(1603), Outcome::MsiFailed(1603));
        assert_eq!(
            Outcome::from_exit(3010),
            Outcome::Installed(Installed::RestartNeeded)
        );
        assert_eq!(Outcome::from_exit(101), Outcome::Crashed(101));
        assert_eq!(
            Outcome::from_exit(0xC000_0135),
            Outcome::Crashed(0xC000_0135)
        );
        assert_eq!(Outcome::from_exit(0x1_0000), Outcome::Crashed(0x1_0000));
        assert_eq!(
            Outcome::Crashed(0xC000_0135).message(),
            "The updater stopped unexpectedly (code 0xC0000135). Check for updates to see which \
             version is installed."
        );
        assert_eq!(Outcome::Cancelled.message(), "The update was cancelled.");
        assert!(Outcome::Installed(Installed::Done).installed());
        assert!(!Outcome::Cancelled.installed());
        for c in [exit::REFUSED, exit::IO, exit::NOT_OFFERED] {
            assert_ne!(c as u32 & 0x2000_0000, 0);
        }
    }

    #[test]
    fn folder_names() {
        assert!(is_update_folder_name("Pyrovision-update-0123456789abcdef"));
        for bad in [
            "Pyrovision-update-0123456789ABCDEF",
            "Pyrovision-update-0123456789abcde",
            "Pyrovision-update-0123456789abcdef0",
            "pyrovision-update-0123456789abcdef",
            "Pyrovision-update-0123456789abcdeg",
            "Pyrovision-update-",
            "Pyrovision",
        ] {
            assert!(!is_update_folder_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_sweep_never_follows_or_takes_what_it_did_not_make() {
        let ours = format!("O:BA{}", ri::FOLDER_SDDL);
        let f = |directory, reparse_point, sddl: Option<&str>| FolderFacts {
            directory,
            reparse_point,
            sddl: sddl.map(str::to_string),
        };
        assert_eq!(
            sweep_action(&f(true, false, Some(&ours))),
            SweepAction::Remove
        );
        assert_eq!(
            sweep_action(&f(true, false, Some(&format!("O:SY{}", ri::FOLDER_SDDL)))),
            SweepAction::Remove
        );
        // A junction (a directory with the reparse attribute), whatever its access list
        assert!(matches!(
            sweep_action(&f(true, true, Some(&ours))),
            SweepAction::Leave(_)
        ));
        // A file, or a symbolic link to a file
        assert!(matches!(
            sweep_action(&f(false, false, Some(&ours))),
            SweepAction::Leave(_)
        ));
        assert!(matches!(
            sweep_action(&f(false, true, Some(&ours))),
            SweepAction::Leave(_)
        ));
        // A standard user's folder (R2.29 W22: owner the user, inherited ProgramData entries)
        let w22 = "O:S-1-5-21-1-2-3-1002D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)";
        assert!(matches!(
            sweep_action(&f(true, false, Some(w22))),
            SweepAction::Leave(_)
        ));
        // The user owns it but copied our access list: still not ours
        let copied = format!("O:S-1-5-21-1-2-3-1002{}", ri::FOLDER_SDDL);
        assert!(matches!(
            sweep_action(&f(true, false, Some(&copied))),
            SweepAction::Leave(_)
        ));
        // Ours by owner, another access list (one more entry)
        let more = format!("O:BA{}(A;OICI;FA;;;BU)", ri::FOLDER_SDDL);
        assert!(matches!(
            sweep_action(&f(true, false, Some(&more))),
            SweepAction::Leave(_)
        ));
        assert!(matches!(
            sweep_action(&f(true, false, None)),
            SweepAction::Leave(_)
        ));
        assert_eq!(SWEEP_FILES, ["update.msi", "pyrovision.exe"]);
    }

    #[test]
    fn the_waiter_runs_only_from_an_update_folder() {
        let pd = Path::new(r"C:\Program Files\Pyrovision Updates");
        let ok = |p: &str| waiter_exe_ok(pd, Path::new(p));
        if cfg!(windows) {
            assert!(ok(
                r"C:\Program Files\Pyrovision Updates\Pyrovision-update-0123456789abcdef\pyrovision.exe"
            ));
            assert!(ok(
                r"c:\program files\pyrovision updates\Pyrovision-update-0123456789abcdef\PYROVISION.EXE"
            ));
            assert!(!ok(r"C:\Program Files\Pyrovision\pyrovision.exe"));
            assert!(!ok(
                r"C:\ProgramData\Pyrovision-update-0123456789abcdef\pyrovision.exe"
            ));
            assert!(!ok(
                r"C:\Program Files\Pyrovision Updates\Pyrovision-update-0123456789abcdef\x\pyrovision.exe"
            ));
            assert!(!ok(
                r"C:\Program Files\Pyrovision Updates\Pyrovision-update-0123456789abcdef\other.exe"
            ));
            assert!(!ok(
                r"C:\Program Files\Pyrovision Updates\Pyrovision-update-xyz\pyrovision.exe"
            ));
        }
        let pd = Path::new("/pd");
        let ok = |p: &str| waiter_exe_ok(pd, Path::new(p));
        assert!(ok("/pd/Pyrovision-update-0123456789abcdef/pyrovision.exe"));
        assert!(!ok("/pf/Pyrovision/pyrovision.exe"));
        assert!(!ok(
            "/pd/Pyrovision-update-0123456789abcdef/sub/pyrovision.exe"
        ));
        assert!(!ok("/pd/Pyrovision-update-0123456789abcdef/other.exe"));
        assert!(!ok("/pd/Pyrovision-update-12/pyrovision.exe"));
        assert!(!ok("/pyrovision.exe"));
    }

    #[test]
    fn build_info_needs_both_values() {
        assert_eq!(build_info_from(None, Some("testers"), None), None);
        assert_eq!(build_info_from(Some("20501"), None, None), None);
        assert_eq!(build_info_from(Some("20501"), Some("beta"), None), None);
        assert_eq!(build_info_from(Some("+20501"), Some("public"), None), None);
        assert_eq!(build_info_from(Some("0"), Some("public"), None), None);
        let b = build_info_from(Some("20599"), Some("public"), None).unwrap();
        assert_eq!((b.version_code, b.channel), (20599, Channel::Public));
        assert_eq!(b.floors, UpdateState::default());
        assert_eq!(
            build_info_from(Some("20599"), Some("public"), Some("")).map(|b| b.floors),
            Some(UpdateState::default())
        );
        // L9 floors: only the pairs and the revoked list are taken; bad JSON makes no client
        let key = r#"{"id":"k1","sha256":"00"}"#;
        let floors = format!(
            r#"{{"k":9,"roots":[{{"json":"x","sig":"y"}}],"last_seen":5,
               "public":{{"root_version":1,"seq":10,"sha256":"ab","key":{key},
                          "manifest":null,"sig":null}},
               "revoked":[{{"version_code":20409,"version":"0.2.4-e09",
                            "date":"2026-12-01T00:00:00Z","keys":[{key}]}}]}}"#
        );
        let b = build_info_from(Some("20599"), Some("public"), Some(&floors)).unwrap();
        let p = b.floors.public.as_ref().unwrap();
        assert_eq!((p.root_version, p.seq), (1, 10));
        assert_eq!(b.floors.revoked.len(), 1);
        assert_eq!(b.floors.revoked[0].version_code, 20409);
        assert_eq!((b.floors.k, b.floors.roots.len()), (0, 0));
        assert_eq!(
            (b.floors.last_seen, b.floors.testers.is_none()),
            (None, true)
        );
        assert_eq!(
            build_info_from(Some("20599"), Some("public"), Some("{")),
            None
        );
        assert_eq!(
            build_info_from(Some("20599"), Some("public"), Some("[]")),
            None
        );
        // This test build has none: no production client, nothing fetched
        assert!(Production.client().is_err());
    }
}
