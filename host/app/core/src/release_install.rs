//! Host M's Windows installer path.
//!
//! It installs one MSI that [`Client::installable`] accepted, from the elevated copy, in this
//! order:
//!
//! 1. a new folder in [`UPDATES_DIR`] (`%ProgramFiles%\Pyrovision Updates`, see below) that
//!    only SYSTEM and Administrators can open (a protected access list set when it is made),
//!    held open without delete sharing so nobody can rename or remove it while the install
//!    runs;
//! 2. the downloaded bytes copied into a new file there, through a handle nobody else may
//!    open, stopping past the listed size;
//! 3. that handle closed and the same file (same file id) opened again for reading, sharing
//!    read only: nobody can write, rename or delete it while this handle is held;
//! 4. size and SHA-256 read back through that handle and compared with the manifest entry;
//! 5. the Authenticode signature of the held file checked (`WinVerifyTrust`, given the handle
//!    and the path; for an MSI Windows may open the path again, which is the same file while
//!    the handle is held), then the
//!    signer certificate: code signing, Artifact Signing public trust, the pinned certificate
//!    profile EKU (the durable identity; Microsoft says to pin it, not a key or thumbprint) and
//!    the subject's organization ([`SIGNER`]);
//! 6. `msiexec` from System32 run on that path while the handle is held, and waited for;
//! 7. the file and the folder removed, whatever happened (retried for up to 10 s: Windows
//!    Installer or an antivirus may still have the file open for a moment).
//!
//! Why `%ProgramFiles%\Pyrovision Updates` and not ProgramData (R2.58 review H1): Windows
//! Installer records the folder an MSI was installed from as the product's last used source,
//! and a repair or a `msiexec /fv` searches it ("The installer begins searching for a source by
//! checking the most recently used source location in the source list",
//! <https://learn.microsoft.com/en-us/windows/win32/msi/source-resiliency>). A standard user can
//! create folders in ProgramData (R2.29 W22), so could make that folder again with a package of
//! its own in it. A standard user cannot create anything in Program Files (R2.58 VM FACT,
//! `work/R2.58/R2.58.md`, W23), and [`UPDATES_DIR`] itself is made by the elevated copy with
//! [`FOLDER_SDDL`]; every run opens it without following a reparse point, holds it without
//! delete sharing and refuses unless it is a plain folder owned by Administrators or SYSTEM
//! with exactly that access list.
//!
//! The steps are behind [`Platform`], so the order and every refusal are tested on Linux with a
//! fake. The Windows side ([`win::WinPlatform`]) is compiled only there; R2.29 ran it in the
//! test host's Windows VM.
//!
//! How the Host runs it (release plan R2.58; the rules are `crate::release_update`'s, the
//! Win32 side `win.rs`):
//!
//! - Settings › Updates shows "Install" when the update client offers exactly one MSI for this
//!   PC. The button runs `pyrovision.exe --admin update-install --version-code N` through one
//!   UAC prompt and waits; N is the release the user saw, a number ([`crate::platform::admin`]
//!   takes no path, hash or URL). While it runs the Host says it waits for Windows Installer:
//!   msiexec runs with its full UI, so Windows' own "another installation is in progress" box
//!   shows and waits for Retry or Cancel (R2.29 W14).
//! - `update-install` (only the installed program runs it) checks [`UPDATES_DIR`] (making it
//!   the first time), sweeps stale `Pyrovision-update-*` folders in it, makes a new one like the
//!   update folder (admin-only, outside the install folder), copies itself in as
//!   `pyrovision.exe` and runs `update-wait` from that copy (its current folder that one, so
//!   nothing is looked for in the caller's), then removes the copy and the folder. A Host MSI
//!   replaces the installed exe, and Restart Manager closes a waiter run from there (W18i); the
//!   copy outside
//!   it waits to the end (W18). `update-install` itself still runs from the install folder:
//!   when Windows Installer closes the running Pyrovision programs (its "should be closed" box,
//!   W18i), it goes with the Host, the install still ends in the waiter, the result is not
//!   reported, and the next sweep removes the copy's folder. Everything that ends before files
//!   are replaced (a refusal, a cancel in Windows' boxes) is reported. The sweep runs at each
//!   Install, never at start-up (the Host is not elevated then); the Host's MSI (R2.36) must run
//!   the same sweep as SYSTEM at install and at uninstall, and remove [`UPDATES_DIR`] at
//!   uninstall.
//! - `update-wait` runs only as that copy (its folder and [`UPDATES_DIR`] checked: plain
//!   folders, owner Administrators or SYSTEM, exactly [`FOLDER_SDDL`]). It reads no file of the
//!   user's: it makes its own [`Client`] from the build's root chain and release number, checks
//!   the origins
//!   itself, refuses unless its offer is N, builds `entry` with [`msi_to_install`] from what it
//!   verified, downloads from the entry's own URLs (size and SHA-256 checked), and calls
//!   [`install_msi`] with `&`[`SIGNER`]. Its exit code is msiexec's (1602 reads "The update was
//!   cancelled."), or one of `release_update::exit` (bit 29 set, never a system code).
//! - The sweep (R2.29 review F4; kept although users cannot create in [`UPDATES_DIR`]) looks
//!   only at names `Pyrovision-update-` + 16 lowercase hex digits, opens each with
//!   FILE_FLAG_OPEN_REPARSE_POINT and DELETE access without delete sharing, and leaves it alone
//!   when that open fails (a running install or waiter holds it, W21), when it is not a plain
//!   folder (a junction or any reparse point is never followed nor removed), or when its owner
//!   and access list are not ours (a user's folder has the user as owner). In one of ours it
//!   removes only `update.msi` and `pyrovision.exe` (no reparse point, not a folder, not open
//!   elsewhere), then the folder through the held handle; never recursively.
//!
//! Repair (R2.29 W1b), decided 2026-12-03: no copy of the MSI is kept. "Repair" is installing
//! the latest update again (the next offer, or the installer from the release page). Keeping an
//! admin-only copy would be a second store to protect and clean up for as long as the program is
//! installed (uninstall too), read by Windows Installer by path as SYSTEM; and W1b showed a
//! repair without the source ends cleanly (1706, then 1603) with nothing changed. Uninstall and
//! upgrades do not need the source (W17, W18). The MSI (R2.36) should set ARPNOREPAIR, "Set the
//! ARPNOREPAIR property to disable the Repair button in the Programs Wizard"
//! (<https://learn.microsoft.com/en-us/windows/win32/msi/arpnorepair>), so Windows offers no
//! repair that cannot work.

use crate::release_client::{Client, Clock, Fetcher, Offer};
use crate::release_manifest::{FileCheck, ReleaseFile};
use crate::release_root::PIN_PLACEHOLDER_PREFIX;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom, Write};

/// The only `files[]` kind this path installs (`msi-store` is the Store's, never installed here).
pub const MSI_KIND: &str = "msi";
/// The only platform this path installs.
pub const MSI_PLATFORM: &str = "windows-x64";

/// Certificate EKU OIDs, from Microsoft's Artifact Signing page:
/// <https://learn.microsoft.com/en-us/azure/artifact-signing/concept-certificate-management>
/// ("Certificate profile EKU"; read 2026-11-30).
pub mod oid {
    /// Code signing, present in every Artifact Signing code signing certificate.
    pub const CODE_SIGNING: &str = "1.3.6.1.5.5.7.3.3";
    /// In every Artifact Signing Public Trust certificate.
    pub const ARTIFACT_SIGNING_PUBLIC_TRUST: &str = "1.3.6.1.4.1.311.97.1.0";
    /// The prefix of every Artifact Signing EKU; a profile's own EKU is this plus more values.
    pub const ARTIFACT_SIGNING_PREFIX: &str = "1.3.6.1.4.1.311.97.";
    /// Private Trust code signing and CI policy EKUs: never a Public Trust profile's own EKU.
    pub const PRIVATE_TRUST_PREFIXES: &[&str] =
        &["1.3.6.1.4.1.311.97.1.3.1.", "1.3.6.1.4.1.311.97.1.4.1."];
}

/// Who must have signed the MSI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignerPolicy {
    /// The certificate profile's own EKU (Artifact Signing, "durable identity value").
    pub profile_eku: &'static str,
    /// The signer certificate subject's organization (`O=`), exactly.
    pub organization: &'static str,
    /// Also require code signing and the Artifact Signing Public Trust EKU, and a profile EKU
    /// under the Artifact Signing prefix. Off only for a test certificate.
    pub artifact_signing: bool,
}

/// The production signer, as in the certificate of an MSI the project's profile signed.
#[cfg(not(feature = "staging"))]
pub const SIGNER: SignerPolicy = SignerPolicy {
    profile_eku: "1.3.6.1.4.1.311.97.521502538.634812374.330071205.283191661",
    organization: "Pyrovision Inc.",
    artifact_signing: true,
};

/// The staging signer: the certificate profile that signs the rehearsal's installers, set at
/// build time; unset, every MSI is refused.
#[cfg(feature = "staging")]
pub const SIGNER: SignerPolicy = SignerPolicy {
    profile_eku: crate::release_sig::staging_pin(
        option_env!("PYROVISION_STAGING_PROFILE_EKU"),
        "TODO-staging-profile-eku",
    ),
    organization: crate::release_sig::staging_pin(
        option_env!("PYROVISION_STAGING_ORGANIZATION"),
        "TODO-staging-organization",
    ),
    artifact_signing: true,
};

/// What the Windows side read from a signature that `WinVerifyTrust` accepted: the signer
/// (leaf) certificate's EKUs, from its extension only, and its subject's organization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignerInfo {
    pub ekus: Vec<String>,
    pub organization: Option<String>,
}

/// Why nothing was installed, or how the install ended badly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// Refused before `msiexec` ran: the file, its signature or this build's pins.
    Refused(String),
    /// A file or process step failed before `msiexec` ran.
    Io(String),
    /// `msiexec` ran: the user cancelled (1602).
    Cancelled,
    /// `msiexec` ran: another install was running (1618).
    AlreadyRunning,
    /// `msiexec` ran and failed with this exit code.
    Failed(u32),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::Refused(why) => write!(f, "The update was not installed: {why}."),
            InstallError::Io(why) => write!(f, "The update could not be prepared: {why}."),
            InstallError::Cancelled => write!(f, "The update was cancelled."),
            InstallError::AlreadyRunning => {
                write!(
                    f,
                    "Another installation is running. Try again when it ends."
                )
            }
            InstallError::Failed(code) => {
                write!(
                    f,
                    "The update didn't install (Windows Installer code {code})."
                )
            }
        }
    }
}

/// How a finished `msiexec` run succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    Done,
    /// Installed; Windows needs a restart to finish (3010).
    RestartNeeded,
    /// Installed; the installer started a restart (1641).
    Restarting,
}

/// `msiexec` exit codes, from "MsiExec.exe and InstMsi.exe error messages":
/// <https://learn.microsoft.com/en-us/windows/win32/msi/error-codes> (read 2026-11-30).
pub mod msi_code {
    pub const SUCCESS: u32 = 0;
    pub const INSTALL_USEREXIT: u32 = 1602;
    pub const INSTALL_ALREADY_RUNNING: u32 = 1618;
    pub const SUCCESS_REBOOT_INITIATED: u32 = 1641;
    pub const SUCCESS_REBOOT_REQUIRED: u32 = 3010;
}

/// The outcome of an `msiexec` exit code.
pub fn outcome(code: u32) -> Result<Installed, InstallError> {
    match code {
        msi_code::SUCCESS => Ok(Installed::Done),
        msi_code::SUCCESS_REBOOT_REQUIRED => Ok(Installed::RestartNeeded),
        msi_code::SUCCESS_REBOOT_INITIATED => Ok(Installed::Restarting),
        msi_code::INSTALL_USEREXIT => Err(InstallError::Cancelled),
        msi_code::INSTALL_ALREADY_RUNNING => Err(InstallError::AlreadyRunning),
        c => Err(InstallError::Failed(c)),
    }
}

/// `msiexec`'s arguments after the program: a normal install (`/i`) that never restarts the PC
/// by itself (`/norestart`). Options from
/// <https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/msiexec>.
pub fn msiexec_args(package: &str) -> Vec<String> {
    vec!["/i".into(), package.into(), "/norestart".into()]
}

/// A dotted-decimal OID: at least two arcs, digits only, no leading zero.
pub fn is_oid(s: &str) -> bool {
    let arcs: Vec<&str> = s.split('.').collect();
    arcs.len() >= 2
        && arcs.iter().all(|a| {
            !a.is_empty()
                && a.bytes().all(|b| b.is_ascii_digit())
                && (a.len() == 1 || !a.starts_with('0'))
        })
}

/// The pins themselves: refused while a placeholder, or when the EKU is not a profile EKU.
pub fn check_policy(p: &SignerPolicy) -> Result<(), String> {
    if p.profile_eku.starts_with(PIN_PLACEHOLDER_PREFIX)
        || p.organization.starts_with(PIN_PLACEHOLDER_PREFIX)
    {
        return Err("this build has no signer pinned".into());
    }
    if p.organization.trim().is_empty() || p.organization.trim() != p.organization {
        return Err("the pinned signer organization is not usable".into());
    }
    if !is_oid(p.profile_eku) {
        return Err("the pinned profile EKU is not an OID".into());
    }
    if p.artifact_signing
        && (!p.profile_eku.starts_with(oid::ARTIFACT_SIGNING_PREFIX)
            || p.profile_eku == oid::ARTIFACT_SIGNING_PUBLIC_TRUST
            || oid::PRIVATE_TRUST_PREFIXES
                .iter()
                .any(|pre| p.profile_eku.starts_with(pre)))
    {
        return Err("the pinned profile EKU is not an Artifact Signing profile EKU".into());
    }
    Ok(())
}

/// The signer certificate against the pins (`WinVerifyTrust` has already accepted the chain).
pub fn check_signer(p: &SignerPolicy, s: &SignerInfo) -> Result<(), String> {
    check_policy(p)?;
    let has = |o: &str| s.ekus.iter().any(|e| e == o);
    if p.artifact_signing && !has(oid::CODE_SIGNING) {
        return Err("the signer certificate is not for code signing".into());
    }
    if p.artifact_signing && !has(oid::ARTIFACT_SIGNING_PUBLIC_TRUST) {
        return Err("the signer certificate is not an Artifact Signing Public Trust one".into());
    }
    if !has(p.profile_eku) {
        return Err("the signer certificate is not from Pyrovision's signing profile".into());
    }
    if s.organization.as_deref() != Some(p.organization) {
        return Err("the signer certificate names another organization".into());
    }
    Ok(())
}

/// The one MSI among an offer's files: exactly one `msi` for `windows-x64`.
pub fn pick_msi(files: &[ReleaseFile]) -> Result<&ReleaseFile, String> {
    let mut it = files
        .iter()
        .filter(|f| f.kind == MSI_KIND && f.platform == MSI_PLATFORM);
    match (it.next(), it.next()) {
        (Some(f), None) => Ok(f),
        (None, _) => Err("the release has no Windows installer".into()),
        (Some(_), Some(_)) => Err("the release lists two Windows installers".into()),
    }
}

/// The release this PC is offered: the newest one with exactly one Windows installer.
pub fn windows_offer<F: Fetcher, C: Clock>(client: &Client<F, C>) -> Option<Offer> {
    client.offer_with(|files| pick_msi(files).is_ok())
}

/// The MSI of [`windows_offer`], as [`Client::installable`] accepts it (a listed file of an
/// accepted, newer, not withdrawn manifest).
pub fn msi_to_install<F: Fetcher, C: Clock>(client: &Client<F, C>) -> Result<ReleaseFile, String> {
    let offer = windows_offer(client).ok_or("no update is offered")?;
    let f = pick_msi(&offer.files)?;
    client
        .installable(&f.name, &f.sha256)
        .cloned()
        .ok_or_else(|| "the installer is not installable".to_string())
}

/// The Windows steps, one call each, in the order [`install_msi`] makes them.
pub trait Platform {
    /// The file being written, opened by nobody else.
    type Staged: Write;
    /// The same file, opened for reading; nobody can write, rename or delete it while held.
    type Held: Read + Seek;
    /// A new, empty file in a new folder only administrators can change.
    fn create(&mut self) -> io::Result<Self::Staged>;
    /// Closes the writing handle and opens the same file (checked by its id) for reading.
    fn reopen(&mut self, staged: Self::Staged) -> io::Result<Self::Held>;
    /// The Authenticode check of the held file; `Err` when Windows does not trust it.
    fn signer(&mut self, held: &Self::Held) -> Result<SignerInfo, String>;
    /// Runs `msiexec` on the held file's path and waits for its exit code.
    fn run_msiexec(&mut self, held: &Self::Held) -> io::Result<u32>;
    /// Removes the file and the folder; called once at the end, after the handles are closed.
    fn clean_up(&mut self);
}

fn io_err(step: &str) -> impl Fn(io::Error) -> InstallError + '_ {
    move |e| InstallError::Io(format!("{step}: {e}"))
}

/// Copies `source` into `to`, refusing more than `size` bytes.
fn copy_limited(source: &mut dyn Read, to: &mut dyn Write, size: u64) -> Result<(), InstallError> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut seen = 0u64;
    loop {
        let n = source
            .read(&mut buf)
            .map_err(io_err("reading the download"))?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        if seen > size {
            return Err(InstallError::Refused(format!(
                "the file is larger than the listed {size} bytes"
            )));
        }
        to.write_all(&buf[..n]).map_err(io_err("copying"))?;
    }
    to.flush().map_err(io_err("copying"))
}

/// Size and SHA-256 of the held file, read from its start through the held handle.
fn check_held(held: &mut dyn ReadSeek, entry: &ReleaseFile) -> Result<(), InstallError> {
    held.seek(SeekFrom::Start(0))
        .map_err(io_err("reading back"))?;
    let mut c = FileCheck::new(entry);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = held.read(&mut buf).map_err(io_err("reading back"))?;
        if n == 0 {
            break;
        }
        c.update(&buf[..n]).map_err(InstallError::Refused)?;
    }
    c.finish().map_err(InstallError::Refused)
}

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Installs `entry` (an MSI [`Client::installable`] returned; the caller must have built it in
/// this process with [`msi_to_install`], never from arguments) from the downloaded bytes in
/// `source`. Nothing reaches `msiexec` unless the bytes read back through the held handle match
/// the entry and their signature passes `policy`. The platform's folder is always cleaned up.
pub fn install_msi<P: Platform>(
    p: &mut P,
    entry: &ReleaseFile,
    source: &mut dyn Read,
    policy: &SignerPolicy,
) -> Result<Installed, InstallError> {
    if entry.kind != MSI_KIND || entry.platform != MSI_PLATFORM {
        return Err(InstallError::Refused(format!(
            "{} is not a Windows installer",
            entry.name
        )));
    }
    check_policy(policy).map_err(InstallError::Refused)?;
    let r = run(p, entry, source, policy);
    p.clean_up();
    r
}

fn run<P: Platform>(
    p: &mut P,
    entry: &ReleaseFile,
    source: &mut dyn Read,
    policy: &SignerPolicy,
) -> Result<Installed, InstallError> {
    let mut staged = p.create().map_err(io_err("making the update folder"))?;
    copy_limited(source, &mut staged, entry.size)?;
    let mut held = p.reopen(staged).map_err(io_err("locking the file"))?;
    check_held(&mut held, entry)?;
    let info = p.signer(&held).map_err(InstallError::Refused)?;
    check_signer(policy, &info).map_err(InstallError::Refused)?;
    let code = p
        .run_msiexec(&held)
        .map_err(io_err("starting Windows Installer"))?;
    drop(held);
    outcome(code)
}

/// The update folder's access list: SYSTEM and Administrators only, nothing inherited (see
/// `win.rs`).
pub const FOLDER_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
/// The admin-only folder in `%ProgramFiles%` the update folders are made in (R2.58 review H1).
/// The Host's MSI (R2.36) removes it at uninstall and never makes it (its access list must be
/// exactly [`FOLDER_SDDL`]).
pub const UPDATES_DIR: &str = "Pyrovision Updates";
/// The update folder's name in [`UPDATES_DIR`]: this and 16 random lowercase hex digits.
pub const FOLDER_PREFIX: &str = "Pyrovision-update-";
/// The staged file's name in it (never the manifest's name: nothing from outside reaches the
/// path).
pub const STAGED_FILE: &str = "update.msi";

#[cfg(windows)]
pub mod win;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::Cursor;
    use std::rc::Rc;

    const EKU: &str = "1.3.6.1.4.1.311.97.990309390.766961637.194916062.941502583";

    fn policy() -> SignerPolicy {
        SignerPolicy {
            profile_eku: EKU,
            organization: "PYROVISION INC.",
            artifact_signing: true,
        }
    }

    fn good_signer() -> SignerInfo {
        SignerInfo {
            ekus: vec![
                oid::CODE_SIGNING.into(),
                oid::ARTIFACT_SIGNING_PUBLIC_TRUST.into(),
                EKU.into(),
            ],
            organization: Some("PYROVISION INC.".into()),
        }
    }

    const BYTES: &[u8] = b"an msi, in a test";

    fn entry(bytes: &[u8]) -> ReleaseFile {
        ReleaseFile {
            name: "Pyrovision-Host-0.2.5-e01-x64.msi".into(),
            size: bytes.len() as u64,
            sha256: crate::release_manifest::hex(&<sha2::Sha256 as sha2::Digest>::digest(bytes)),
            kind: MSI_KIND.into(),
            platform: MSI_PLATFORM.into(),
            urls: vec![],
        }
    }

    /// A fake Windows: an in-memory file, a log of the steps, and knobs for each failure.
    #[derive(Default)]
    struct Fake {
        log: Rc<RefCell<Vec<String>>>,
        written: Rc<RefCell<Vec<u8>>>,
        /// What the reopened handle reads instead of what was written (a swap).
        swap: Option<Vec<u8>>,
        signer: Option<Result<SignerInfo, String>>,
        exit: Option<io::Result<u32>>,
        fail_create: bool,
        fail_reopen: bool,
    }

    struct Staged(Rc<RefCell<Vec<u8>>>);
    impl Write for Staged {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                signer: Some(Ok(good_signer())),
                exit: Some(Ok(0)),
                ..Fake::default()
            }
        }
        fn steps(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
        fn note(&self, s: &str) {
            self.log.borrow_mut().push(s.into());
        }
    }

    impl Platform for Fake {
        type Staged = Staged;
        type Held = Cursor<Vec<u8>>;
        fn create(&mut self) -> io::Result<Staged> {
            self.note("create");
            if self.fail_create {
                return Err(io::Error::other("no update folder"));
            }
            Ok(Staged(self.written.clone()))
        }
        fn reopen(&mut self, staged: Staged) -> io::Result<Cursor<Vec<u8>>> {
            drop(staged);
            self.note("reopen");
            if self.fail_reopen {
                return Err(io::Error::other("another file"));
            }
            let bytes = self
                .swap
                .clone()
                .unwrap_or_else(|| self.written.borrow().clone());
            let mut c = Cursor::new(bytes);
            // The pipeline must seek back to the start itself.
            c.seek(SeekFrom::End(0)).unwrap();
            Ok(c)
        }
        fn signer(&mut self, _: &Cursor<Vec<u8>>) -> Result<SignerInfo, String> {
            self.note("signer");
            self.signer.take().unwrap()
        }
        fn run_msiexec(&mut self, _: &Cursor<Vec<u8>>) -> io::Result<u32> {
            self.note("msiexec");
            self.exit.take().unwrap()
        }
        fn clean_up(&mut self) {
            self.note("clean_up");
        }
    }

    fn install(f: &mut Fake, e: &ReleaseFile, src: &[u8]) -> Result<Installed, InstallError> {
        install_msi(f, e, &mut Cursor::new(src.to_vec()), &policy())
    }

    const ALL: [&str; 5] = ["create", "reopen", "signer", "msiexec", "clean_up"];

    #[test]
    fn checked_file_reaches_msiexec_in_order() {
        let mut f = Fake::new();
        assert_eq!(install(&mut f, &entry(BYTES), BYTES), Ok(Installed::Done));
        assert_eq!(f.steps(), ALL);
        assert_eq!(*f.written.borrow(), BYTES);
    }

    #[test]
    fn larger_download_stops_before_anything_runs() {
        let mut f = Fake::new();
        let mut long = BYTES.to_vec();
        long.push(b'!');
        let r = install(&mut f, &entry(BYTES), &long);
        assert!(matches!(r, Err(InstallError::Refused(ref w)) if w.contains("larger")));
        assert_eq!(f.steps(), ["create", "clean_up"]);
        assert!(f.written.borrow().len() <= BYTES.len());
    }

    #[test]
    fn shorter_or_other_download_refused() {
        for src in [&BYTES[..BYTES.len() - 1], b"an msi, in a tesT"] {
            let mut f = Fake::new();
            assert!(matches!(
                install(&mut f, &entry(BYTES), src),
                Err(InstallError::Refused(_))
            ));
            assert_eq!(f.steps(), ["create", "reopen", "clean_up"]);
        }
    }

    #[test]
    fn hash_comes_from_the_held_handle_not_the_copy() {
        // The copied bytes are right; the reopened handle reads other bytes of the same size.
        let mut f = Fake::new();
        f.swap = Some(b"an msi, in a tesT".to_vec());
        let r = install(&mut f, &entry(BYTES), BYTES);
        assert!(matches!(r, Err(InstallError::Refused(ref w)) if w.contains("SHA-256")));
        assert_eq!(f.steps(), ["create", "reopen", "clean_up"]);
    }

    #[test]
    fn untrusted_signature_never_runs_msiexec() {
        let mut f = Fake::new();
        f.signer = Some(Err("TRUST_E_NOSIGNATURE".into()));
        let r = install(&mut f, &entry(BYTES), BYTES);
        assert_eq!(r, Err(InstallError::Refused("TRUST_E_NOSIGNATURE".into())));
        assert_eq!(f.steps(), ["create", "reopen", "signer", "clean_up"]);
    }

    #[test]
    fn wrong_signer_never_runs_msiexec() {
        let cases: [fn(&mut SignerInfo); 9] = [
            |s: &mut SignerInfo| s.ekus.retain(|e| e != EKU),
            |s: &mut SignerInfo| s.ekus.retain(|e| e != oid::CODE_SIGNING),
            |s: &mut SignerInfo| s.ekus.retain(|e| e != oid::ARTIFACT_SIGNING_PUBLIC_TRUST),
            |s: &mut SignerInfo| s.ekus = vec![],
            // Another profile of the same service.
            |s: &mut SignerInfo| {
                s.ekus.retain(|e| e != EKU);
                s.ekus
                    .push("1.3.6.1.4.1.311.97.990309390.766961637.194916062.1".into());
            },
            // A prefix of the pinned EKU is not the EKU.
            |s: &mut SignerInfo| {
                s.ekus.retain(|e| e != EKU);
                s.ekus.push("1.3.6.1.4.1.311.97.990309390".into());
            },
            |s: &mut SignerInfo| s.organization = None,
            |s: &mut SignerInfo| s.organization = Some("PYROVISION INC".into()),
            |s: &mut SignerInfo| s.organization = Some("pyrovision inc.".into()),
        ];
        for (i, change) in cases.iter().enumerate() {
            let mut s = good_signer();
            change(&mut s);
            let mut f = Fake::new();
            f.signer = Some(Ok(s));
            let r = install(&mut f, &entry(BYTES), BYTES);
            assert!(
                matches!(r, Err(InstallError::Refused(_))),
                "case {i}: {r:?}"
            );
            assert_eq!(
                f.steps(),
                ["create", "reopen", "signer", "clean_up"],
                "case {i}"
            );
        }
    }

    #[test]
    fn placeholder_or_bad_pins_refuse_before_any_step() {
        let bad = [
            SignerPolicy {
                profile_eku: "TODO-staging-profile-eku",
                ..policy()
            },
            SignerPolicy {
                organization: "TODO-staging-organization",
                ..policy()
            },
            SignerPolicy {
                organization: "",
                ..policy()
            },
            SignerPolicy {
                organization: " PYROVISION INC.",
                ..policy()
            },
            SignerPolicy {
                profile_eku: "1.3.6.1.4.1.311.97.",
                ..policy()
            },
            SignerPolicy {
                profile_eku: oid::ARTIFACT_SIGNING_PUBLIC_TRUST,
                ..policy()
            },
            SignerPolicy {
                profile_eku: "1.3.6.1.4.1.311.97.1.3.1.29433.35007",
                ..policy()
            },
            SignerPolicy {
                profile_eku: oid::CODE_SIGNING,
                ..policy()
            },
        ];
        for p in bad {
            let mut f = Fake::new();
            let r = install_msi(&mut f, &entry(BYTES), &mut Cursor::new(BYTES.to_vec()), &p);
            assert!(matches!(r, Err(InstallError::Refused(_))), "{p:?}");
            assert!(f.steps().is_empty(), "{p:?}");
        }
        // Without the Artifact Signing rules (staging) any OID pins, and only it is needed.
        let staging = SignerPolicy {
            profile_eku: "1.3.6.1.4.1.99999.1",
            organization: "Pyrovision test",
            artifact_signing: false,
        };
        let info = SignerInfo {
            ekus: vec!["1.3.6.1.4.1.99999.1".into()],
            organization: Some("Pyrovision test".into()),
        };
        assert_eq!(check_signer(&staging, &info), Ok(()));
    }

    #[cfg(not(feature = "staging"))]
    #[test]
    fn production_signer() {
        let company = SignerInfo {
            ekus: vec![
                oid::ARTIFACT_SIGNING_PUBLIC_TRUST.into(),
                oid::CODE_SIGNING.into(),
                "1.3.6.1.4.1.311.97.521502538.634812374.330071205.283191661".into(),
            ],
            organization: Some("Pyrovision Inc.".into()),
        };
        assert_eq!(check_signer(&SIGNER, &company), Ok(()));
        let mut other = company.clone();
        other.organization = Some("PYROVISION INC.".into());
        assert!(check_signer(&SIGNER, &other).is_err());
        // Another profile, right organization.
        let mut other = company;
        other.ekus[2] = EKU.into();
        assert!(check_signer(&SIGNER, &other).is_err());
    }

    #[test]
    fn this_build_pins_are_placeholders_or_valid() {
        let ph = |s: &str| s.starts_with(PIN_PLACEHOLDER_PREFIX);
        if ph(SIGNER.profile_eku) || ph(SIGNER.organization) {
            assert!(check_policy(&SIGNER).is_err());
        } else {
            assert_eq!(check_policy(&SIGNER), Ok(()));
        }
        const { assert!(SIGNER.artifact_signing) };
    }

    #[test]
    fn only_a_windows_msi_installs() {
        for (kind, platform) in [
            ("msi-store", MSI_PLATFORM),
            ("setup-exe", MSI_PLATFORM),
            (MSI_KIND, "any"),
        ] {
            let mut e = entry(BYTES);
            e.kind = kind.into();
            e.platform = platform.into();
            let mut f = Fake::new();
            assert!(matches!(
                install(&mut f, &e, BYTES),
                Err(InstallError::Refused(_))
            ));
            assert!(f.steps().is_empty());
        }
    }

    #[test]
    fn failed_steps_still_clean_up() {
        let mut f = Fake::new();
        f.fail_create = true;
        assert!(matches!(
            install(&mut f, &entry(BYTES), BYTES),
            Err(InstallError::Io(_))
        ));
        assert_eq!(f.steps(), ["create", "clean_up"]);

        let mut f = Fake::new();
        f.fail_reopen = true;
        assert!(matches!(
            install(&mut f, &entry(BYTES), BYTES),
            Err(InstallError::Io(_))
        ));
        assert_eq!(f.steps(), ["create", "reopen", "clean_up"]);

        let mut f = Fake::new();
        f.exit = Some(Err(io::Error::other("no msiexec")));
        assert!(matches!(
            install(&mut f, &entry(BYTES), BYTES),
            Err(InstallError::Io(_))
        ));
        assert_eq!(f.steps(), ALL);
    }

    #[test]
    fn msiexec_exit_codes() {
        let cases = [
            (0, Ok(Installed::Done)),
            (3010, Ok(Installed::RestartNeeded)),
            (1641, Ok(Installed::Restarting)),
            (1602, Err(InstallError::Cancelled)),
            (1618, Err(InstallError::AlreadyRunning)),
            (1603, Err(InstallError::Failed(1603))),
            (1, Err(InstallError::Failed(1))),
        ];
        for (code, want) in cases {
            let mut f = Fake::new();
            f.exit = Some(Ok(code));
            assert_eq!(install(&mut f, &entry(BYTES), BYTES), want, "{code}");
            assert_eq!(f.steps(), ALL);
        }
    }

    #[test]
    fn msiexec_command_line() {
        assert_eq!(
            msiexec_args(r"C:\ProgramData\Pyrovision-update-0123456789abcdef\update.msi"),
            [
                "/i",
                r"C:\ProgramData\Pyrovision-update-0123456789abcdef\update.msi",
                "/norestart"
            ]
        );
    }

    #[test]
    fn oids() {
        for ok in [oid::CODE_SIGNING, EKU, "0.1", "2.999"] {
            assert!(is_oid(ok), "{ok}");
        }
        for bad in ["", "1", "1.", ".1", "1..2", "1.02", "1.2a", "1.2 ", "1.-2"] {
            assert!(!is_oid(bad), "{bad}");
        }
    }

    #[test]
    fn pick_one_msi() {
        let msi = entry(BYTES);
        let mut store = entry(BYTES);
        store.kind = "msi-store".into();
        let mut arch = entry(BYTES);
        arch.kind = "arch-pkg".into();
        arch.platform = "linux-x86_64-arch".into();
        assert_eq!(
            pick_msi(&[store.clone(), msi.clone(), arch.clone()]),
            Ok(&msi)
        );
        assert!(pick_msi(&[store.clone(), arch]).is_err());
        assert!(pick_msi(&[msi.clone(), store, msi]).is_err());
    }
}
