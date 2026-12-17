//! A Windows test driver for the update button (test only, never shipped): the update
//! button's path in the test host's Windows VM. The Host-shaped test MSIs install this exe as
//! `C:\Program Files\Pyrovision\pyrovision.exe`, so the button runs from where the Host runs.
//!
//! - `button <ok|log|cancelbusy> <secs>` calls the Install button's own object
//!   (`release_update::default_button(..).install(N)`, N = [`VERSION_CODE`]): one `runas` of the
//!   installed exe with `--admin update-install --version-code N`, while a thread here clicks the
//!   asked button in Windows Installer's boxes (as R2.29's driver did).
//! - `--admin update-install` runs `release_install::win::update_install` (sweep, admin-only copy
//!   outside the install folder, `update-wait` from it); `--admin update-wait` checks
//!   `waiter_trusted()` and runs `update_wait` with [`TestDeps`] instead of the product's
//!   `Production`: a root chain and a testers manifest signed here at run time with fixed
//!   throwaway test seeds (the same scheme as `release_sig`'s test kit), origins answered from
//!   the fixtures folder, and the run's test certificate as the signer policy. Everything else is
//!   the product's code. The verbs take no path: the test fixtures are at the fixed [`FX`].
//! - `sweep` prints `win::sweep_stale` of `%ProgramFiles%\Pyrovision Updates`
//!   (`win::UpdatesParent`); `sweeptest` makes a stale admin-only folder and a held one
//!   (`WinPlatform::create`) there, sweeps, and checks the first is gone and the second kept.
//! - `stageold <msi> <log>` (W23b): installs `<msi>` the way c9f4c5b2 staged it, from a new
//!   admin-only `%ProgramData%\Pyrovision-update-<hex>\update.msi` removed after, so Windows
//!   Installer records that folder as the last used source.
//! - `- wait-go <file> <secs>`: R2.29's `fslow` fixture's custom action (it runs the installed
//!   `pvwait.exe`, this exe).
//! - `selfcheck <fixtures dir> <msi key>` (any OS): the test client's offer, so the signing is
//!   checked on Linux before a VM run.
//!
//! Built and run by maintainer scripts that are not in this repository.

use pyrovision_host_core::release_client::{
    Answer, BuildInfo, Client, Fetcher, Origin, Origins, Response, SystemClock, UpdateState,
};
use pyrovision_host_core::release_install::SignerPolicy;
use pyrovision_host_core::release_manifest::{Channel, Version};
use pyrovision_host_core::release_root::Chain;
use pyrovision_host_core::release_sig::{
    AllowedKey, FLAG_USER_PRESENT, FLAG_USER_VERIFIED, RELEASE_APPLICATION, RELEASE_NAMESPACE,
    ROOT_APPLICATION, ROOT_NAMESPACE,
};
use pyrovision_host_core::release_update::{offered_msi, UpdateDeps};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

/// The fixtures folder in the VM (the job copies it there; admins only).
pub const FX: &str = r"C:\pv\r258\fx";
/// The test drop's release number (0.2.5-e01, as `drop.json`); the build is 0.2.4.
pub const VERSION_CODE: u64 = 20501;
const MSI_URL: &str =
    "https://pkg.pyrovision.app/releases/0.2.5-e01/Pyrovision-Host-0.2.5-e01-x64.msi";
const DROP: &str = include_str!("../tests/fixtures/release_json/drop.json");

// ----------------------------------------------------------------------------------------------
// test signatures (as release_sig's test kit: `ssh-keygen -Y sign`'s format, seeds of one byte)

mod kit {
    use super::*;
    use base64::Engine;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256, Sha512};

    const UP_UV: u8 = FLAG_USER_PRESENT | FLAG_USER_VERIFIED;
    const SK: &str = "sk-ssh-ed25519@openssh.com";
    const PLAIN: &str = "ssh-ed25519";

    fn keypair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }
    fn public(seed: u8) -> [u8; 32] {
        keypair(seed).public_key().as_ref().try_into().unwrap()
    }
    fn put(b: &mut Vec<u8>, s: &[u8]) {
        b.extend_from_slice(&(s.len() as u32).to_be_bytes());
        b.extend_from_slice(s);
    }
    fn b64(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }
    pub fn sk_line(seed: u8, app: &str) -> String {
        format!(
            "{SK} {}",
            b64(AllowedKey::sk_ed25519("", public(seed), app).blob())
        )
    }
    pub fn plain_line(seed: u8) -> String {
        format!(
            "{PLAIN} {}",
            b64(AllowedKey::ed25519("", public(seed)).blob())
        )
    }
    fn signed_data(namespace: &str, message: &[u8]) -> Vec<u8> {
        let mut d = b"SSHSIG".to_vec();
        put(&mut d, namespace.as_bytes());
        put(&mut d, b"");
        put(&mut d, b"sha512");
        put(&mut d, &Sha512::digest(message));
        d
    }
    fn outer(key_blob: &[u8], namespace: &str, sig: &[u8]) -> String {
        let mut b = b"SSHSIG".to_vec();
        b.extend_from_slice(&1u32.to_be_bytes());
        put(&mut b, key_blob);
        put(&mut b, namespace.as_bytes());
        put(&mut b, b"");
        put(&mut b, b"sha512");
        put(&mut b, sig);
        let mut s = "-----BEGIN SSH SIGNATURE-----\n".to_string();
        for c in b64(&b).as_bytes().chunks(70) {
            s.push_str(std::str::from_utf8(c).unwrap());
            s.push('\n');
        }
        s + "-----END SSH SIGNATURE-----\n"
    }
    pub fn sign_sk(seed: u8, app: &str, namespace: &str, message: &[u8]) -> String {
        let signed = signed_data(namespace, message);
        let mut data = Sha256::digest(app.as_bytes()).to_vec();
        data.push(UP_UV);
        data.extend_from_slice(&1u32.to_be_bytes());
        data.extend_from_slice(&Sha256::digest(&signed));
        let mut sig = vec![];
        put(&mut sig, SK.as_bytes());
        put(&mut sig, keypair(seed).sign(&data).as_ref());
        sig.push(UP_UV);
        sig.extend_from_slice(&1u32.to_be_bytes());
        outer(
            AllowedKey::sk_ed25519("", public(seed), app).blob(),
            namespace,
            &sig,
        )
    }
    pub fn sign_plain(seed: u8, namespace: &str, message: &[u8]) -> String {
        let mut sig = vec![];
        put(&mut sig, PLAIN.as_bytes());
        put(
            &mut sig,
            keypair(seed)
                .sign(&signed_data(namespace, message))
                .as_ref(),
        );
        outer(
            AllowedKey::ed25519("", public(seed)).blob(),
            namespace,
            &sig,
        )
    }
    pub fn sha256_hex(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }
}

/// A test root v1 (release key seed 1; cold 30, hardware 31), signed by cold + hardware.
fn test_chain() -> Result<Chain, String> {
    let json = format!(
        "{{\n  \"schema\": 1,\n  \"type\": \"pyrovision-root\",\n  \"version\": 1,\n  \"date\": \"2026-12-05T18:00:00Z\",\n  \"release_keys\": [\n    {{\"id\": \"Y1\", \"key\": \"{}\"}}\n  ],\n  \"root_keys\": [\n    {{\"id\": \"R3\", \"role\": \"cold\", \"key\": \"{}\"}},\n    {{\"id\": \"Y1-root\", \"role\": \"hardware\", \"key\": \"{}\"}}\n  ],\n  \"release_threshold\": 1,\n  \"root_rule\": \"{}\"\n}}\n",
        kit::sk_line(1, RELEASE_APPLICATION),
        kit::plain_line(30),
        kit::sk_line(31, ROOT_APPLICATION),
        pyrovision_host_core::release_root::ROOT_RULE
    );
    let sig = kit::sign_plain(30, ROOT_NAMESPACE, json.as_bytes())
        + &kit::sign_sk(31, ROOT_APPLICATION, ROOT_NAMESPACE, json.as_bytes());
    let pin = kit::sha256_hex(json.as_bytes());
    Chain::from_v1(json.as_bytes(), sig.as_bytes(), &pin)
}

/// The testers drop (`drop.json`), its MSI entry's size and SHA-256 the offered file's (its
/// name and URL as in `drop.json`: [`MSI_URL`]).
fn test_manifest(size: u64, sha256: &str) -> Vec<u8> {
    let mut v: serde_json::Map<String, serde_json::Value> = serde_json::from_str(DROP).unwrap();
    let files = v["files"].as_array_mut().unwrap();
    let msi = files.iter_mut().find(|f| f["kind"] == "msi").unwrap();
    msi["size"] = size.into();
    msi["sha256"] = sha256.into();
    let mut s = serde_json::to_string_pretty(&v).unwrap();
    s.push('\n');
    s.into_bytes()
}

/// Origins answered from memory: the manifest and its signature at every origin, the MSI at
/// its URL; anything else 404.
pub struct FileNet(HashMap<String, Vec<u8>>);

impl Fetcher for FileNet {
    fn get(&self, url: &str, max: usize) -> impl Future<Output = Response> + Send {
        let answer = match self.0.get(url) {
            Some(b) if b.len() > max => Answer::TooLarge,
            Some(b) => Answer::Body(b.clone()),
            None => Answer::Status(404),
        };
        std::future::ready(Response { answer, date: None })
    }
}

/// The waiter's test dependencies: the fixture `offer` (from `fixtures.json`) offered as the
/// test drop's MSI, the run's test certificate as the policy.
pub struct TestDeps {
    net: HashMap<String, Vec<u8>>,
    policy: SignerPolicy,
}

impl TestDeps {
    pub fn load(fx: &Path, offer: &str) -> Result<TestDeps, String> {
        let j: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fx.join("fixtures.json")).map_err(|e| format!("fixtures.json: {e}"))?,
        )
        .map_err(|e| e.to_string())?;
        let f = &j["files"][offer];
        let file = f["file"].as_str().ok_or(format!("no fixture {offer}"))?;
        let bytes = std::fs::read(fx.join(file)).map_err(|e| format!("{file}: {e}"))?;
        let m = test_manifest(bytes.len() as u64, &kit::sha256_hex(&bytes));
        let sig = kit::sign_sk(1, RELEASE_APPLICATION, RELEASE_NAMESPACE, &m);
        let mut net = HashMap::new();
        for o in Origin::ALL {
            let u = Origins::production().url(o, "testers.json");
            net.insert(format!("{u}.sig"), sig.clone().into_bytes());
            net.insert(u, m.clone());
        }
        net.insert(MSI_URL.to_string(), bytes);
        let leak = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
        Ok(TestDeps {
            net,
            policy: SignerPolicy {
                profile_eku: leak(j["policy"]["eku"].as_str().unwrap_or("")),
                organization: leak(j["policy"]["org"].as_str().unwrap_or("")),
                artifact_signing: false,
            },
        })
    }
}

impl UpdateDeps for TestDeps {
    type F = FileNet;
    type C = SystemClock;
    fn client(&self) -> Result<Client<FileNet, SystemClock>, String> {
        let build = BuildInfo {
            version_code: Version::parse("0.2.4").ok_or("version")?.code(),
            channel: Channel::Testers,
            floors: UpdateState::default(),
        };
        Ok(Client::new(
            FileNet(self.net.clone()),
            SystemClock,
            Origins::production(),
            build,
            test_chain()?,
            None,
            true,
        ))
    }
    fn policy(&self) -> &SignerPolicy {
        &self.policy
    }
}

/// The offer the job chose for this run (`offer.txt` beside the fixtures: a fixture key).
pub fn job_offer() -> String {
    std::fs::read_to_string(PathBuf::from(FX).with_file_name("offer.txt"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn selfcheck(fx: &Path, key: &str) -> i32 {
    let deps = match TestDeps::load(fx, key) {
        Ok(d) => d,
        Err(e) => {
            println!("selfcheck: {e}");
            return 1;
        }
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut c = match deps.client() {
        Ok(c) => c,
        Err(e) => {
            println!("selfcheck: no client: {e}");
            return 1;
        }
    };
    let ok = rt.block_on(c.check());
    let offer = offered_msi(&c);
    println!("selfcheck: check {ok}, offered_msi {offer:?}");
    println!("selfcheck: last check {:?}", c.last_check());
    i32::from(offer.map(|o| o.0) != Some(VERSION_CODE))
}

fn main() {
    // As the Host's main does first (R2.58 review L1): DLLs from System32 only
    #[cfg(windows)]
    pyrovision_host_core::platform::windows::harden_dll_search();
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("selfcheck") && a.len() == 3 {
        std::process::exit(selfcheck(Path::new(&a[1]), &a[2]));
    }
    #[cfg(windows)]
    std::process::exit(drv::main(&a));
    #[cfg(not(windows))]
    {
        eprintln!("release_update_win: on Linux only `selfcheck <fixtures dir> <msi key>`");
        std::process::exit(2);
    }
}

#[cfg(windows)]
mod drv {
    use super::*;
    use pyrovision_host_core::platform::admin;
    use pyrovision_host_core::release_install::win::{self as w, WinPlatform};
    use pyrovision_host_core::release_install::Platform;
    use pyrovision_host_core::release_update::{default_button, exit};
    use std::fs;
    use std::os::windows::io::AsRawHandle;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL, HWND, LPARAM, WPARAM};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    use windows::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW, SendMessageW, BM_CLICK, WM_GETTEXT,
    };

    fn program_data() -> PathBuf {
        PathBuf::from(std::env::var_os("ProgramData").expect("ProgramData"))
    }

    /// The product's updates folder, made and checked as `update-install` does.
    fn updates() -> Result<w::UpdatesParent, String> {
        w::UpdatesParent::open(true).map_err(|e| e.to_string())
    }

    /// The elevated runs have their own console: their stderr goes to a log in the job's out
    /// folder (C:\pv\r258\out), inherited by the waiter.
    fn log_stderr(verb: &str) {
        let dir = PathBuf::from(FX).with_file_name("out");
        let p = dir.join(format!("admin-{verb}-{}.log", std::process::id()));
        if let Ok(f) = fs::File::create(&p) {
            // SAFETY: a valid file handle, leaked on purpose for the life of the process
            unsafe {
                let _ = SetStdHandle(STD_ERROR_HANDLE, HANDLE(f.as_raw_handle()));
            }
            std::mem::forget(f);
        }
    }

    pub fn main(a: &[String]) -> i32 {
        if a.first().map(String::as_str) == Some("--admin") {
            let verb = match admin::parse(&a[1..]) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("release_update_win: {e:?}");
                    return exit::REFUSED;
                }
            };
            return match verb {
                admin::Verb::UpdateInstall { version_code } => {
                    log_stderr("install");
                    w::update_install(version_code)
                }
                admin::Verb::UpdateWait { version_code } => {
                    log_stderr("wait");
                    if !w::waiter_trusted() {
                        eprintln!("release_update_win: update-wait: not a trusted copy");
                        return exit::REFUSED;
                    }
                    let offer = job_offer();
                    eprintln!("release_update_win: update-wait {version_code}, offer {offer}");
                    match TestDeps::load(Path::new(FX), &offer) {
                        Ok(d) => {
                            let c = w::update_wait(&d, version_code);
                            eprintln!("release_update_win: update-wait exit 0x{c:08x}");
                            c
                        }
                        Err(e) => {
                            eprintln!("release_update_win: test deps: {e}");
                            exit::IO
                        }
                    }
                }
                _ => exit::REFUSED,
            };
        }
        match a.first().map(String::as_str) {
            Some("button") => button(arg(a, 1), arg(a, 2).parse().unwrap_or(600)),
            Some("sweep") => match updates() {
                Ok(u) => {
                    for l in w::sweep_stale(&u.path) {
                        println!("  sweep: {l}");
                    }
                    0
                }
                Err(e) => {
                    println!("  sweep: the updates folder: {e}");
                    1
                }
            },
            Some("stageold") => stageold(Path::new(arg(a, 1)), arg(a, 2)),
            Some("sweeptest") => sweeptest(),
            // R2.29's slow fixture's custom action (`- wait-go <file> <secs>`): wait for the go
            // file, at most <secs>
            Some("-") if arg(a, 1) == "wait-go" => {
                let go = PathBuf::from(arg(a, 2));
                let secs: u64 = arg(a, 3).parse().unwrap_or(300);
                let t = Instant::now();
                while !go.exists() && t.elapsed() < Duration::from_secs(secs) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                0
            }
            _ => {
                eprintln!("usage: release_update_win button <ok|log|cancelbusy> <secs> | sweep | sweeptest | --admin <verb>");
                2
            }
        }
    }

    fn arg(a: &[String], i: usize) -> &str {
        a.get(i).map(String::as_str).unwrap_or("")
    }

    fn button(mode: &str, secs: u64) -> i32 {
        let Some(b) = default_button(Some(PathBuf::from(FX).with_file_name("state"))) else {
            println!("button-result none: no button in this build");
            return 1;
        };
        let watch = watch(mode.to_string(), Duration::from_secs(secs));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let start = Instant::now();
        let o = rt.block_on(b.install(VERSION_CODE));
        watch.store(true, Ordering::SeqCst);
        println!(
            "button-result {o:?} installed={} message=\"{}\" after {} s",
            o.installed(),
            o.message(),
            start.elapsed().as_secs()
        );
        0
    }

    // --- Windows Installer's boxes (as R2.29's driver; msiexec runs with its full UI) ---

    fn wtext(h: HWND) -> String {
        let mut b = [0u16; 512];
        // SAFETY: WM_GETTEXT with a buffer of the size given (marshalled across processes)
        let n = unsafe {
            SendMessageW(
                h,
                WM_GETTEXT,
                Some(WPARAM(b.len())),
                Some(LPARAM(b.as_mut_ptr() as isize)),
            )
        };
        String::from_utf16_lossy(&b[..(n.0 as usize).min(b.len())])
    }

    fn wclass(h: HWND) -> String {
        let mut b = [0u16; 256];
        // SAFETY: a buffer of the size given
        let n = unsafe { GetClassNameW(h, &mut b) };
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }

    unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> windows::core::BOOL {
        // SAFETY: l is the &mut Vec<HWND> given by the caller
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }

    fn top_windows() -> Vec<HWND> {
        let mut v: Vec<HWND> = vec![];
        // SAFETY: the callback writes only into v, alive for the call
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)) };
        v.into_iter()
            // SAFETY: a window handle from the enumeration
            .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
            .collect()
    }

    fn children(h: HWND) -> Vec<HWND> {
        let mut v: Vec<HWND> = vec![];
        // SAFETY: as above
        let _ =
            unsafe { EnumChildWindows(Some(h), Some(collect), LPARAM(&mut v as *mut _ as isize)) };
        v
    }

    /// Prints every new top-level window and clicks: `ok` OK (Restart Manager's files-in-use box,
    /// its default choice); `cancelbusy` Cancel in "Another installation is in progress", then
    /// Yes in "Are you sure you want to cancel?"; `log` nothing. After `kill_after`, taskkill
    /// msiexec once. Stops when the returned flag is set.
    fn watch(mode: String, kill_after: Duration) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let me = std::process::id();
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut seen: Vec<String> = vec![];
            let (mut killed, mut busy_seen) = (false, false);
            while !s.load(Ordering::SeqCst) {
                for w in top_windows() {
                    let mut pid = 0u32;
                    // SAFETY: a window handle and an out pointer
                    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
                    if pid == me {
                        continue;
                    }
                    let kids = children(w);
                    let desc = format!(
                        "pid {pid} [{}] '{}' {{{}}}",
                        wclass(w),
                        wtext(w),
                        kids.iter()
                            .map(|k| format!(
                                "{}:'{}'",
                                wclass(*k),
                                wtext(*k).replace('\r', "").replace('\n', " ")
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    if !seen.contains(&desc) {
                        println!("  window +{:.1}s: {desc}", start.elapsed().as_secs_f32());
                        seen.push(desc);
                    }
                    let says = |t: &str| kids.iter().any(|k| wtext(*k).starts_with(t));
                    let busy = says("Another installation is in progress");
                    busy_seen |= busy;
                    let want: &[&str] = match mode.as_str() {
                        "ok" => &["OK"],
                        "cancelbusy" if busy => &["Cancel"],
                        "cancelbusy" if busy_seen && says("Are you sure you want to cancel") => {
                            &["&Yes"]
                        }
                        _ => &[],
                    };
                    for k in kids {
                        if wclass(k) == "Button" && want.contains(&wtext(k).as_str()) {
                            println!("  click '{}' in pid {pid}", wtext(k));
                            // SAFETY: a button handle; BM_CLICK takes no arguments
                            let _ =
                                unsafe { PostMessageW(Some(k), BM_CLICK, WPARAM(0), LPARAM(0)) };
                        }
                    }
                }
                if !killed && start.elapsed() > kill_after {
                    println!(
                        "  watchdog: still running after {}s: taskkill msiexec",
                        kill_after.as_secs()
                    );
                    let _ = std::process::Command::new("taskkill.exe")
                        .args(["/F", "/IM", "msiexec.exe"])
                        .status();
                    killed = true;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        stop
    }

    // --- the sweep ---

    /// A folder as `release_install::win` makes its update folders: CreateDirectoryW with
    /// FOLDER_SDDL (owner: the elevated admin's default owner, Administrators).
    fn make_admin_dir(p: &Path) -> bool {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: a NUL-terminated string and an out pointer; freed with LocalFree below
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(w::FOLDER_SDDL),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .is_err()
        {
            return false;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: a NUL-terminated path and a valid SECURITY_ATTRIBUTES
        let r = unsafe { CreateDirectoryW(&HSTRING::from(p.as_os_str()), Some(&sa)) };
        // SAFETY: from the conversion above
        unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        r.is_ok()
    }

    fn result(test: &str, ok: bool, what: String) {
        println!("RESULT {test} {} {what}", if ok { "PASS" } else { "FAIL" });
    }

    /// W23b: c9f4c5b2's staging (a ProgramData folder with the update folder's access list),
    /// then the install and the clean-up.
    fn stageold(msi: &Path, log: &str) -> i32 {
        let d = program_data().join(format!(
            "{}{:016x}",
            w::FOLDER_PREFIX,
            0x5258_0000_0000_0b0bu64
        ));
        let made = make_admin_dir(&d);
        let staged = d.join("update.msi");
        let copied = fs::copy(msi, &staged).is_ok();
        let msiexec = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join(r"System32\msiexec.exe"))
            .unwrap_or_default();
        let code = std::process::Command::new(msiexec)
            .arg("/i")
            .arg(&staged)
            .args(["/qn", "/l*v", log])
            .status()
            .ok()
            .and_then(|s| s.code());
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir(&d);
        println!(
            "stageold {} (made {made}, copied {copied}): msiexec {code:?}; folder gone {}",
            d.display(),
            !d.exists()
        );
        i32::from(code != Some(0))
    }

    fn sweeptest() -> i32 {
        let parent = match updates() {
            Ok(u) => u,
            Err(e) => {
                result("S1-stale", false, format!("the updates folder: {e}"));
                return 1;
            }
        };
        let pd = parent.path.clone();
        let stale = pd.join(format!(
            "{}{:016x}",
            w::FOLDER_PREFIX,
            0x5258_0000_0000_0001u64
        ));
        let made = make_admin_dir(&stale)
            && fs::write(stale.join("update.msi"), b"stale msi").is_ok()
            && fs::write(stale.join("pyrovision.exe"), b"stale exe").is_ok();
        let dirs = || -> Vec<PathBuf> {
            fs::read_dir(&pd)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(w::FOLDER_PREFIX))
                })
                .collect()
        };
        let before = dirs();
        let mut held = WinPlatform::new();
        let staged = held.create();
        let held_dir: Vec<PathBuf> = dirs().into_iter().filter(|p| !before.contains(p)).collect();
        let lines = w::sweep_stale(&pd);
        for l in &lines {
            println!("  sweep: {l}");
        }
        result(
            "S1-stale",
            made && !stale.exists(),
            format!(
                "an admin-only stale folder {} (made {made}) with update.msi and pyrovision.exe: gone after the sweep {}",
                stale.display(),
                !stale.exists()
            ),
        );
        let kept = held_dir.len() == 1 && held_dir[0].join("update.msi").exists();
        result(
            "S2-held",
            staged.is_ok() && kept,
            format!(
                "the folder of a running install (WinPlatform::create, held; {:?}): kept with its file {kept}",
                held_dir
            ),
        );
        drop(staged);
        drop(held);
        let gone = held_dir.iter().all(|p| !p.exists());
        println!("  held folder after WinPlatform's drop: removed {gone}");
        0
    }
}
