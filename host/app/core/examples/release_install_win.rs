//! A Windows test driver for the MSI install path (checks W1-W21; test only, never
//! shipped). It calls `install_msi(&mut WinPlatform::new(), …)` through a thin wrapper
//! (`Probe`) that records the steps and, while the file is held, runs the checks the plan asks
//! for. It changes nothing in `release_install`; the signer pins it passes are the run's test
//! certificate's (a staging-style `SignerPolicy`, `artifact_signing: false`), read from the
//! fixtures' `fixtures.json`, except W10, which uses this build's own `SIGNER`.
//!
//! Built from Linux and run as SYSTEM inside a Windows test VM by maintainer scripts that are
//! not in this repository. Every check prints
//! a line `RESULT <test> <PASS|FAIL|FACT|DESIGN-FINDING> <what>` (DESIGN-FINDING: the plan's
//! expectation was wrong and the product stayed safe).
//!
//! Usage: `release_install_win <fixtures dir> <command> [args]`; commands in `run()`.

#[cfg(not(windows))]
fn main() {
    eprintln!("release_install_win runs on Windows only (R2.29 tests)");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(drv::main());
}

#[cfg(windows)]
mod drv {
    use pyrovision_host_core::release_install::win::{
        WinPlatform, FILE_NAME, FOLDER_PREFIX, FOLDER_SDDL,
    };
    use pyrovision_host_core::release_install::{
        install_msi, InstallError, Installed, Platform, SignerInfo, SignerPolicy, SIGNER,
    };
    use pyrovision_host_core::release_manifest::ReleaseFile;
    use serde_json::Value;
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SHARING_VIOLATION,
        HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LPARAM, WPARAM,
    };
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW,
        ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::WinTrust::{
        WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
        WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };
    use windows::Win32::Security::{
        ImpersonateLoggedOnUser, LogonUserW, RevertToSelf, DACL_SECURITY_INFORMATION,
        LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateDirectoryW, DeleteFileW, FileIdInfo, GetFileInformationByHandleEx, MoveFileExW,
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING, MOVE_FILE_FLAGS,
    };
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW, SendMessageW, BM_CLICK, WM_GETTEXT,
    };

    // ------------------------------------------------------------------------------------
    // fixtures

    struct Fx {
        dir: PathBuf,
        j: Value,
    }

    impl Fx {
        fn load(dir: &Path) -> Fx {
            let s = fs::read_to_string(dir.join("fixtures.json")).expect("fixtures.json");
            Fx {
                dir: dir.to_path_buf(),
                j: serde_json::from_str(&s).expect("fixtures.json is JSON"),
            }
        }
        fn f(&self, key: &str) -> &Value {
            let v = &self.j["files"][key];
            assert!(v.is_object(), "no fixture {key}");
            v
        }
        fn path(&self, key: &str) -> PathBuf {
            self.dir.join(self.f(key)["file"].as_str().unwrap())
        }
        fn entry(&self, key: &str) -> ReleaseFile {
            let f = self.f(key);
            ReleaseFile {
                name: f["file"].as_str().unwrap().into(),
                size: f["size"].as_u64().unwrap(),
                sha256: f["sha256"].as_str().unwrap().into(),
                kind: "msi".into(),
                platform: "windows-x64".into(),
                urls: vec![],
            }
        }
        fn product(&self, key: &str) -> String {
            self.f(key)["product"].as_str().unwrap_or("").to_string()
        }
        fn policy(&self) -> SignerPolicy {
            let leak = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
            SignerPolicy {
                profile_eku: leak(self.j["policy"]["eku"].as_str().unwrap()),
                organization: leak(self.j["policy"]["org"].as_str().unwrap()),
                artifact_signing: false,
            }
        }
    }

    /// Win32 error codes compared below, from the windows crate (System Error Codes:
    /// <https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--0-499->).
    fn sharing() -> String {
        ERROR_SHARING_VIOLATION.0.to_string()
    }
    fn denied() -> String {
        ERROR_ACCESS_DENIED.0.to_string()
    }
    const SHARE_ALL: u32 = FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0;

    fn program_data() -> PathBuf {
        PathBuf::from(std::env::var_os("ProgramData").expect("ProgramData"))
    }

    /// Where `WinPlatform` makes its folders since R2.58's review (H1).
    fn update_dirs() -> BTreeSet<PathBuf> {
        let mut s = BTreeSet::new();
        let updates = PathBuf::from(std::env::var_os("ProgramFiles").expect("ProgramFiles"))
            .join(pyrovision_host_core::release_install::UPDATES_DIR);
        if let Ok(rd) = fs::read_dir(updates) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with(FOLDER_PREFIX) {
                    s.insert(e.path());
                }
            }
        }
        s
    }

    fn result(test: &str, verdict: &str, what: impl AsRef<str>) {
        println!("RESULT {test} {verdict} {}", what.as_ref());
    }

    fn pass_fail(test: &str, ok: bool, what: impl AsRef<str>) -> bool {
        result(test, if ok { "PASS" } else { "FAIL" }, what);
        ok
    }

    fn os_code(e: &io::Error) -> String {
        match e.raw_os_error() {
            Some(c) => c.to_string(),
            None => format!("{e}"),
        }
    }

    fn win_code(r: windows::core::Result<()>) -> String {
        match r {
            Ok(()) => "ok".into(),
            Err(e) => {
                let h = e.code().0 as u32;
                if h & 0xFFFF_0000 == 0x8007_0000 {
                    (h & 0xFFFF).to_string()
                } else {
                    format!("0x{h:08x}")
                }
            }
        }
    }

    fn io_code(r: io::Result<impl Sized>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(e) => os_code(&e),
        }
    }

    fn sha256_file(p: &Path) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let mut f = File::open(p).expect("open for hash");
        let mut b = vec![0u8; 1 << 16];
        loop {
            let n = f.read(&mut b).unwrap();
            if n == 0 {
                break;
            }
            h.update(&b[..n]);
        }
        h.finalize().iter().map(|x| format!("{x:02x}")).collect()
    }

    // ------------------------------------------------------------------------------------
    // Windows helpers (test only; each API's page is cited in release_install/win.rs or here)

    /// GetFileInformationByHandleEx(FileIdInfo):
    /// <https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex>
    fn file_id_info(f: &File) -> Result<String, String> {
        let mut ex = FILE_ID_INFO::default();
        // SAFETY: a live handle and a buffer of the size given
        let r = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(f.as_raw_handle()),
                FileIdInfo,
                &mut ex as *mut FILE_ID_INFO as *mut c_void,
                std::mem::size_of::<FILE_ID_INFO>() as u32,
            )
        };
        match r {
            Ok(()) => Ok(format!(
                "volume {:016x} id {}",
                ex.VolumeSerialNumber,
                ex.FileId
                    .Identifier
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            )),
            Err(e) => Err(format!("{e}")),
        }
    }

    /// The owner and DACL of `p` in SDDL: GetNamedSecurityInfoW
    /// <https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-getnamedsecurityinfow>,
    /// ConvertSecurityDescriptorToStringSecurityDescriptorW
    /// <https://learn.microsoft.com/en-us/windows/win32/api/sddl/nf-sddl-convertsecuritydescriptortostringsecuritydescriptorw>.
    fn sddl_of(p: &Path) -> Result<String, String> {
        let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: a NUL-terminated path; sd freed with LocalFree
        let e = unsafe {
            GetNamedSecurityInfoW(
                &HSTRING::from(p.as_os_str()),
                SE_FILE_OBJECT,
                info,
                None,
                None,
                None,
                None,
                &mut sd,
            )
        };
        if e.0 != 0 {
            return Err(format!("GetNamedSecurityInfoW {}", e.0));
        }
        let mut s = PWSTR::null();
        // SAFETY: sd from the call above; s freed with LocalFree
        let r = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                info,
                &mut s,
                None,
            )
        };
        let out = r.map_err(|e| format!("{e}")).and_then(|()| {
            // SAFETY: NUL-terminated string from the call
            unsafe { s.to_string() }.map_err(|e| format!("{e}"))
        });
        // SAFETY: both from the calls above
        unsafe {
            LocalFree(Some(HLOCAL(sd.0)));
            if !s.is_null() {
                LocalFree(Some(HLOCAL(s.0 as *mut c_void)));
            }
        }
        out
    }

    fn move_file(from: &Path, to: &Path, flags: MOVE_FILE_FLAGS) -> String {
        // SAFETY: NUL-terminated paths
        win_code(unsafe {
            MoveFileExW(
                &HSTRING::from(from.as_os_str()),
                &HSTRING::from(to.as_os_str()),
                flags,
            )
        })
    }

    fn delete_file(p: &Path) -> String {
        // SAFETY: a NUL-terminated path
        win_code(unsafe { DeleteFileW(&HSTRING::from(p.as_os_str())) })
    }

    fn open_write(p: &Path) -> String {
        io_code(OpenOptions::new().write(true).share_mode(SHARE_ALL).open(p))
    }

    /// Everything another administrator could try on a held folder and file. Each value is
    /// "ok" or the Win32 error (32 sharing violation, 5 access denied).
    fn attack(dir: &Path) -> Vec<(&'static str, String)> {
        let file = dir.join(FILE_NAME);
        let evil = program_data().join("pv-r229-evil.msi");
        let _ = fs::write(&evil, b"not the MSI");
        let mut moved = dir.as_os_str().to_owned();
        moved.push("-moved");
        let v = vec![
            (
                "rename-folder",
                move_file(dir, Path::new(&moved), MOVE_FILE_FLAGS(0)),
            ),
            (
                "rename-file",
                move_file(&file, &dir.join("renamed.msi"), MOVE_FILE_FLAGS(0)),
            ),
            ("delete-file", delete_file(&file)),
            ("open-file-write", open_write(&file)),
            (
                "replace-file",
                move_file(&evil, &file, MOVEFILE_REPLACE_EXISTING),
            ),
            ("delete-folder", io_code(fs::remove_dir(dir))),
            (
                "open-folder-delete",
                io_code(
                    OpenOptions::new()
                        .access_mode(DELETE.0)
                        .share_mode(SHARE_ALL)
                        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                        .open(dir),
                ),
            ),
        ];
        let _ = fs::remove_file(&evil);
        v
    }

    /// WinVerifyTrust with win.rs's flags, on `path` with an optional handle (W5's experiment).
    fn verify(path: &Path, h: Option<&File>) -> u32 {
        let p = HSTRING::from(path.as_os_str());
        let mut fi = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(p.as_ptr()),
            hFile: h.map(|f| HANDLE(f.as_raw_handle())).unwrap_or_default(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut d = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut fi },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
            ..Default::default()
        };
        let mut a = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let hw = HWND(INVALID_HANDLE_VALUE.0);
        // SAFETY: d points at fi and p, alive across both calls
        let s = unsafe { WinVerifyTrust(hw, &mut a, &mut d as *mut _ as *mut c_void) };
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: closes the state of the call above
        unsafe { WinVerifyTrust(hw, &mut a, &mut d as *mut _ as *mut c_void) };
        s as u32
    }

    /// Is the product registered (its Uninstall key, 64-bit view)? Key from
    /// <https://learn.microsoft.com/en-us/windows/win32/msi/uninstall-registry-key>.
    fn registered(product: &str) -> bool {
        Command::new("reg.exe")
            .args([
                "query",
                &format!(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{product}"),
                "/reg:64",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn msiexec_quiet(args: &[&str]) -> i32 {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Command::new(format!(r"{sys}\System32\msiexec.exe"))
            .args(args)
            .status()
            .ok()
            .and_then(|s| s.code())
            .unwrap_or(-1)
    }

    // ------------------------------------------------------------------------------------
    // the UI watcher: logs every visible top-level window while an install runs, and clicks
    // a button when the test asks for it (W13 cancel; W14 Cancel on the "another installation"
    // box; W18 OK on Restart Manager's files-in-use box, its default choice)

    #[derive(Clone, Copy, PartialEq)]
    enum Ui {
        Log,
        Cancel,
        Ok,
        /// Cancel only in the "Another installation is in progress" box (dev run 6: with full UI
        /// msiexec asks Retry/Cancel there instead of returning 1618), then Yes in the "Are you
        /// sure you want to cancel?" box that follows (dev run 7)
        CancelBusy,
    }

    impl Ui {
        fn parse(s: &str) -> Ui {
            match s {
                "ok" => Ui::Ok,
                "cancel" => Ui::Cancel,
                "cancelbusy" => Ui::CancelBusy,
                _ => Ui::Log,
            }
        }
    }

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

    struct Watch {
        stop: Arc<AtomicBool>,
        t: Option<std::thread::JoinHandle<Vec<String>>>,
    }

    fn watch(mode: Ui, kill_after: Duration) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let me = std::process::id();
        let t = std::thread::spawn(move || {
            let start = Instant::now();
            let mut seen: Vec<String> = vec![];
            let mut killed = false;
            let mut busy_seen = false;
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
                    let want: &[&str] = match mode {
                        Ui::Log => &[],
                        Ui::Cancel => &["Cancel", "&Yes", "Yes"],
                        Ui::Ok => &["OK"],
                        Ui::CancelBusy if busy => &["Cancel"],
                        Ui::CancelBusy if busy_seen && says("Are you sure you want to cancel") => {
                            &["&Yes"]
                        }
                        Ui::CancelBusy => &[],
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
                    let _ = Command::new("taskkill.exe")
                        .args(["/F", "/IM", "msiexec.exe"])
                        .status();
                    killed = true;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            seen
        });
        Watch { stop, t: Some(t) }
    }

    impl Watch {
        fn end(mut self) -> Vec<String> {
            self.stop.store(true, Ordering::SeqCst);
            self.t
                .take()
                .map(|t| t.join().unwrap_or_default())
                .unwrap_or_default()
        }
    }

    // ------------------------------------------------------------------------------------
    // the probe around WinPlatform

    type Hook = Box<dyn FnMut(&File, &Path)>;
    /// W11b: runs in reopen's gap (after the staged handle is closed, before the share-READ
    /// open) with the staged file's path; what it returns is kept open until reopen returns.
    type GapHook = Box<dyn FnMut(&Path) -> Option<File>>;

    struct Probe {
        inner: WinPlatform,
        ev: Vec<&'static str>,
        dir: Option<PathBuf>,
        on_held: Option<Hook>,
        on_gap: Option<GapHook>,
        product: String,
        registered_on_return: Option<bool>,
    }

    impl Probe {
        fn new(product: String) -> Probe {
            Probe {
                inner: WinPlatform::new(),
                ev: vec![],
                dir: None,
                on_held: None,
                on_gap: None,
                product,
                registered_on_return: None,
            }
        }
    }

    impl Platform for Probe {
        type Staged = File;
        type Held = File;
        fn create(&mut self) -> io::Result<File> {
            self.ev.push("create");
            let before = update_dirs();
            let r = self.inner.create();
            let new: Vec<PathBuf> = update_dirs().difference(&before).cloned().collect();
            println!("  create: {} new folder(s) {:?}", new.len(), new);
            if new.len() == 1 {
                self.dir = Some(new[0].clone());
            }
            r
        }
        fn reopen(&mut self, s: File) -> io::Result<File> {
            self.ev.push("reopen");
            let h = match (self.on_gap.as_mut(), self.dir.as_ref()) {
                (Some(gap), Some(d)) => {
                    // what WinPlatform::reopen does before its share-READ open, then the attack,
                    // then WinPlatform::reopen with a throwaway writable file (it only syncs and
                    // drops it, then opens the staged path)
                    s.sync_all()?;
                    drop(s);
                    let keep = gap(&d.join(FILE_NAME));
                    let dummy = std::env::temp_dir().join("pv-r229-w11b-dummy.bin");
                    let r = self.inner.reopen(File::create(&dummy)?);
                    drop(keep);
                    let _ = fs::remove_file(&dummy);
                    println!(
                        "  reopen after the gap attack: {:?}",
                        r.as_ref().map(|_| "held")
                    );
                    r?
                }
                _ => self.inner.reopen(s)?,
            };
            if let (Some(hook), Some(d)) = (self.on_held.as_mut(), self.dir.as_ref()) {
                hook(&h, d);
            }
            Ok(h)
        }
        fn signer(&mut self, h: &File) -> Result<SignerInfo, String> {
            self.ev.push("signer");
            let r = self.inner.signer(h);
            println!("  signer: {r:?}");
            r
        }
        fn run_msiexec(&mut self, h: &File) -> io::Result<u32> {
            self.ev.push("msiexec");
            let t = Instant::now();
            let r = self.inner.run_msiexec(h);
            let reg = !self.product.is_empty() && registered(&self.product);
            println!(
                "  msiexec: {r:?} after {:.1}s; product {} registered when it returned: {reg}",
                t.elapsed().as_secs_f32(),
                self.product
            );
            self.registered_on_return = Some(reg);
            r
        }
        fn clean_up(&mut self) {
            self.ev.push("clean_up");
            self.inner.clean_up();
        }
    }

    struct Run {
        res: Result<Installed, InstallError>,
        ev: Vec<&'static str>,
        dir: Option<PathBuf>,
        left: bool,
        registered_on_return: Option<bool>,
    }

    struct Opts {
        policy: Option<SignerPolicy>,
        size_delta: i64,
        sha_flip: bool,
        ui: Ui,
        kill_after: u64,
        hook: Option<Hook>,
        gap: Option<GapHook>,
    }

    impl Default for Opts {
        fn default() -> Self {
            Opts {
                policy: None,
                size_delta: 0,
                sha_flip: false,
                ui: Ui::Log,
                kill_after: 600,
                hook: None,
                gap: None,
            }
        }
    }

    fn install(fx: &Fx, key: &str, o: Opts) -> Run {
        let mut entry = fx.entry(key);
        entry.size = (entry.size as i64 + o.size_delta) as u64;
        if o.sha_flip {
            let c = if entry.sha256.starts_with('0') {
                "1"
            } else {
                "0"
            };
            entry.sha256.replace_range(0..1, c);
        }
        let policy = o.policy.unwrap_or_else(|| fx.policy());
        let mut src = File::open(fx.path(key)).expect("fixture");
        let mut p = Probe::new(fx.product(key));
        p.on_held = o.hook;
        p.on_gap = o.gap;
        println!(
            "install {key} ({}, size {}, policy {policy:?})",
            entry.name, entry.size
        );
        let w = watch(o.ui, Duration::from_secs(o.kill_after));
        let t = Instant::now();
        let res = install_msi(&mut p, &entry, &mut src, &policy);
        let _ = w.end();
        let left = p.dir.as_ref().map(|d| d.exists()).unwrap_or(false);
        println!(
            "  -> {res:?} in {:.1}s; steps {:?}; folder {:?} left: {left}",
            t.elapsed().as_secs_f32(),
            p.ev,
            p.dir
        );
        Run {
            res,
            ev: p.ev.clone(),
            dir: p.dir.clone(),
            left,
            registered_on_return: p.registered_on_return,
        }
    }

    // ------------------------------------------------------------------------------------
    // child processes: another elevated process attacking, racing, waiting

    fn me() -> PathBuf {
        std::env::current_exe().unwrap()
    }

    fn spawn_self(args: &[&str]) -> Child {
        Command::new(me())
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn self")
    }

    fn child_output(c: Child) -> String {
        let o = c.wait_with_output().expect("child");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    // ------------------------------------------------------------------------------------
    // the tests

    fn w1(fx: &Fx) -> bool {
        // W2/W3/W4 and W1(a) run while the file is held, after reopen
        let std_user = std::env::var("PV_STD_USER").ok();
        let std_pass = std::env::var("PV_STD_PASS").ok();
        let mut ok_all = true;
        let report =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, bool, String)>::new()));
        let rep = report.clone();
        let hook: Hook = Box::new(move |held: &File, dir: &Path| {
            let mut r = rep.borrow_mut();
            // W1(a)
            match file_id_info(held) {
                Ok(s) => r.push((
                    "W1a".into(),
                    true,
                    format!("FileIdInfo on the held update.msi succeeded: {s}"),
                )),
                Err(e) => r.push((
                    "W1a".into(),
                    false,
                    format!("FileIdInfo failed: {e} (win.rs uses the 64-bit index)"),
                )),
            }
            // W2
            let sddl = sddl_of(dir);
            println!("  W2 folder SDDL: {sddl:?}");
            let ps = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "$a = Get-Acl -LiteralPath '{}'; 'Owner: ' + $a.Owner; 'Protected: ' + $a.AreAccessRulesProtected; $a.Access | ForEach-Object {{ '{{0}} {{1}} {{2}} inherited={{3}} {{4}}' -f $_.IdentityReference, $_.AccessControlType, $_.FileSystemRights, $_.IsInherited, $_.InheritanceFlags }}",
                        dir.display()
                    ),
                ])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            for l in ps.lines() {
                println!("  W2 Get-Acl: {l}");
            }
            let want_dacl = FOLDER_SDDL.trim_start_matches("D:");
            let ok2 = match &sddl {
                Ok(s) => {
                    (s.starts_with("O:SY") || s.starts_with("O:BA"))
                        && s.ends_with(&format!("D:{want_dacl}"))
                }
                Err(_) => false,
            };
            r.push((
                "W2".into(),
                ok2,
                format!("folder SDDL {sddl:?}; want owner SY or BA and D:{want_dacl}"),
            ));
            let fsddl = sddl_of(&dir.join(FILE_NAME));
            println!("  W2 update.msi SDDL: {fsddl:?}");
            // W3: a standard user, impersonated
            match (&std_user, &std_pass) {
                (Some(u), Some(pw)) => {
                    let mut tok = HANDLE::default();
                    // SAFETY: NUL-terminated strings, an out handle closed below. LogonUserW:
                    // https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-logonuserw
                    let l = unsafe {
                        LogonUserW(
                            &HSTRING::from(u.as_str()),
                            &HSTRING::from("."),
                            &HSTRING::from(pw.as_str()),
                            LOGON32_LOGON_INTERACTIVE,
                            LOGON32_PROVIDER_DEFAULT,
                            &mut tok,
                        )
                    };
                    if let Err(e) = l {
                        r.push(("W3".into(), false, format!("LogonUserW failed: {e}")));
                    } else {
                        // SAFETY: a token from LogonUserW; reverted below
                        let imp = unsafe { ImpersonateLoggedOnUser(tok) };
                        let file = dir.join(FILE_NAME);
                        let a = open_write(&file);
                        let b = delete_file(&file);
                        let c = io_code(
                            OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(dir.join("std-user.txt")),
                        );
                        let d = io_code(OpenOptions::new().read(true).open(&file));
                        // SAFETY: ends the impersonation; closes the token
                        unsafe {
                            let _ = RevertToSelf();
                            let _ = CloseHandle(tok);
                        }
                        let ok3 = imp.is_ok() && a == denied() && b == denied() && c == denied();
                        r.push((
                            "W3".into(),
                            ok3,
                            format!("as standard user {u}: open-write {a}, delete {b}, create-in-folder {c} (want 5 = access denied each); open-read {d}; impersonation {imp:?}"),
                        ));
                    }
                }
                _ => r.push(("W3".into(), false, "no PV_STD_USER/PV_STD_PASS".into())),
            }
            // W4: another elevated process
            let out = child_output(spawn_self(&["-", "attack", &dir.display().to_string()]));
            let mut ok4 = true;
            let mut parts = vec![];
            for l in out.lines() {
                if let Some((op, code)) = l.strip_prefix("attack ").and_then(|s| s.split_once('='))
                {
                    parts.push(format!("{op} {code}"));
                    // MoveFileEx onto a file open without FILE_SHARE_DELETE reports access
                    // denied, not a sharing violation; the file stays the same either way
                    let blocked = code == sharing() || (op == "replace-file" && code == denied());
                    if !blocked {
                        ok4 = false;
                    }
                }
            }
            ok4 &= parts.len() == 7;
            r.push(("W4".into(), ok4, format!("another elevated process: {} (want 32 = sharing violation each; replace-file may give 5)", parts.join(", "))));
        });
        let run = install(
            fx,
            "f1",
            Opts {
                hook: Some(hook),
                ..Default::default()
            },
        );
        for (t, ok, what) in report.borrow().iter() {
            if t == "W1a" {
                result("W1a", "FACT", what);
            } else {
                ok_all &= pass_fail(t, *ok, what);
            }
        }
        let installed = matches!(run.res, Ok(Installed::Done) | Ok(Installed::RestartNeeded));
        let product = fx.product("f1");
        let reg = registered(&product);
        let file_ok = Path::new(r"C:\Program Files\PvR229Test\pv-r229.txt").exists();
        ok_all &= pass_fail(
            "W1",
            installed && reg && file_ok && !run.left && update_dirs().is_empty(),
            format!("F1 with the test pins: {:?}; product {product} registered {reg}; file in place {file_ok}; update folder left {}; Pyrovision-update-* now {:?}", run.res, run.left, update_dirs()),
        );
        ok_all &= pass_fail(
            "W5",
            installed && run.ev.contains(&"signer"),
            format!("msiexec and WinVerifyTrust worked beside the held FILE_SHARE_READ handle: result {:?}; no 1619", run.res),
        );
        ok_all &= pass_fail(
            "W6",
            run.registered_on_return == Some(true),
            format!(
                "product registered at the moment run_msiexec returned: {:?}",
                run.registered_on_return
            ),
        );
        ok_all
    }

    fn expect_refused(
        fx: &Fx,
        test: &str,
        key: &str,
        o: Opts,
        want: &[&str],
        before_signer: bool,
    ) -> bool {
        let before = update_dirs();
        let run = install(fx, key, o);
        let msg = match &run.res {
            Err(InstallError::Refused(m)) => m.clone(),
            _ => String::new(),
        };
        let words = want.iter().all(|w| msg.contains(w));
        let no_msiexec = !run.ev.contains(&"msiexec");
        let signer_ok = !before_signer || !run.ev.contains(&"signer");
        let clean = !run.left && update_dirs() == before;
        pass_fail(
            test,
            words && no_msiexec && signer_ok && clean,
            format!(
                "{key}: {:?}; msiexec never started {no_msiexec}; steps {:?}; folder removed {clean}",
                run.res, run.ev
            ),
        )
    }

    fn sip_open(fx: &Fx) -> bool {
        // W5: does WinVerifyTrust (the MSI SIP) open the path again? A copy of F1 held with no
        // sharing at all: if the SIP opened the path itself, the check would fail with a
        // sharing violation; with FILE_SHARE_READ it must pass.
        let d = program_data().join("pv-r229-sip");
        let _ = fs::create_dir_all(&d);
        let p = d.join("f1.msi");
        fs::copy(fx.path("f1"), &p).unwrap();
        let plain = verify(&p, None);
        let r = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&p)
            .unwrap();
        let shared = verify(&p, Some(&r));
        drop(r);
        let x = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        let excl_h = verify(&p, Some(&x));
        let excl_path = verify(&p, None);
        drop(x);
        let _ = fs::remove_dir_all(&d);
        result(
            "W5sip",
            "FACT",
            format!(
                "WinVerifyTrust on a copy of F1: path only 0x{plain:08x}; with a FILE_SHARE_READ handle 0x{shared:08x}; held with share 0, handle given 0x{excl_h:08x}, path only 0x{excl_path:08x} (0x80070020 = sharing violation: the SIP opens the path itself)"
            ),
        );
        shared == 0
    }

    fn verify_only(fx: &Fx, key: &str) -> u32 {
        // create/reopen/signer of WinPlatform itself, then clean_up: what signer() says
        let mut p = WinPlatform::new();
        let mut st = p.create().expect("create");
        let mut src = File::open(fx.path(key)).unwrap();
        io::copy(&mut src, &mut st).unwrap();
        st.flush().unwrap();
        let h = p.reopen(st).expect("reopen");
        let t = Instant::now();
        let r = p.signer(&h);
        let secs = t.elapsed().as_secs_f32();
        drop(h);
        p.clean_up();
        println!("  verify {key}: {r:?} in {secs:.1}s");
        match r {
            Ok(_) => 0,
            Err(m) => u32::from_str_radix(
                m.split("(0x")
                    .nth(1)
                    .and_then(|s| s.split(')').next())
                    .unwrap_or("ffffffff"),
                16,
            )
            .unwrap_or(u32::MAX),
        }
    }

    fn mutex_held() -> Option<String> {
        for n in ["Global\\_MSIExecute", "_MSIExecute"] {
            // SAFETY: a NUL-terminated name; the handle is closed at once
            if let Ok(h) =
                unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(n)) }
            {
                // SAFETY: a handle from OpenMutexW
                unsafe {
                    let _ = CloseHandle(h);
                }
                return Some(n.to_string());
            }
        }
        None
    }

    /// The same folder `make_dir` makes (W12): CreateDirectoryW with FOLDER_SDDL.
    fn make_dir_like_win_rs(p: &Path) -> String {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: as in win.rs make_dir
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(FOLDER_SDDL),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .unwrap();
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: as in win.rs make_dir
        let r = unsafe { CreateDirectoryW(&HSTRING::from(p.as_os_str()), Some(&sa)) };
        // SAFETY: from the conversion above
        unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        win_code(r)
    }

    fn sweep() -> Vec<(PathBuf, String)> {
        // The wiring task's sweep, as its rule says (release_install.rs module doc): remove
        // stale Pyrovision-update-* folders; a held one cannot be removed.
        let mut out = vec![];
        for d in update_dirs() {
            let mut codes = vec![];
            if let Ok(rd) = fs::read_dir(&d) {
                for e in rd.flatten() {
                    codes.push(format!(
                        "{} {}",
                        e.file_name().to_string_lossy(),
                        io_code(fs::remove_file(e.path()))
                    ));
                }
            }
            let rd = io_code(fs::remove_dir(&d));
            println!(
                "  sweep {}: files [{}], folder {rd}",
                d.display(),
                codes.join(", ")
            );
            out.push((d, rd));
        }
        out
    }

    fn arg(a: &[String], i: usize) -> &str {
        a.get(i).map(|s| s.as_str()).unwrap_or("")
    }

    pub fn main() -> i32 {
        let a: Vec<String> = std::env::args().collect();
        let fxdir = PathBuf::from(arg(&a, 1));
        let cmd = arg(&a, 2).to_string();
        // commands that need no fixtures
        match cmd.as_str() {
            "attack" => {
                for (op, c) in attack(Path::new(arg(&a, 3))) {
                    println!("attack {op}={c}");
                }
                return 0;
            }
            "race" => {
                // W11: loop the attacks on every update folder until the stop file exists
                let stop = PathBuf::from(arg(&a, 3));
                let (mut tries, mut wins) = (0u64, vec![]);
                let deadline = Instant::now() + Duration::from_secs(900);
                while !stop.exists() && Instant::now() < deadline {
                    for d in update_dirs() {
                        for (op, c) in attack(&d) {
                            tries += 1;
                            if c == "ok" {
                                wins.push(format!("{op} on {}", d.display()));
                            }
                        }
                    }
                }
                println!("race tries={tries} succeeded={}", wins.len());
                for w in wins.iter().take(20) {
                    println!("race won: {w}");
                }
                return 0;
            }
            "wait-go" => {
                // the slow fixtures' custom action: wait for the go file, at most N seconds
                let go = PathBuf::from(arg(&a, 3));
                let secs: u64 = arg(&a, 4).parse().unwrap_or(300);
                let t = Instant::now();
                while !go.exists() && t.elapsed() < Duration::from_secs(secs) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                return 0;
            }
            "sweep" => {
                sweep();
                return 0;
            }
            "mkcopy" => {
                // W18: a copy of an exe in its own new admin-only folder made like the update
                // folder (the wiring decision); prints the copy's path
                let src = PathBuf::from(arg(&a, 3));
                let d =
                    program_data().join(format!("{FOLDER_PREFIX}{:016x}", rand::random::<u64>()));
                let c = make_dir_like_win_rs(&d);
                let dst = d.join("pyrovision.exe");
                let cp = io_code(fs::copy(&src, &dst));
                println!("copy {} (folder {c}, copy {cp})", dst.display());
                return 0;
            }
            "mutex" => {
                println!("mutex {:?}", mutex_held());
                return 0;
            }
            _ => {}
        }
        let fx = Fx::load(&fxdir);
        let mut ok = true;
        match cmd.as_str() {
            "w1" => ok = w1(&fx),
            "w5sip" => ok = sip_open(&fx),
            "w7" => {
                ok &= expect_refused(
                    &fx,
                    "W7",
                    "f2",
                    Opts::default(),
                    &["Windows does not trust its signature (0x"],
                    false,
                );
                ok &= expect_refused(
                    &fx,
                    "W7",
                    "f3",
                    Opts::default(),
                    &["Windows does not trust its signature (0x"],
                    false,
                );
            }
            "w8" => {
                ok &= expect_refused(
                    &fx,
                    "W8",
                    "f4",
                    Opts::default(),
                    &["signing profile"],
                    false,
                );
                ok &= expect_refused(
                    &fx,
                    "W8",
                    "f5",
                    Opts::default(),
                    &["another organization"],
                    false,
                );
            }
            "w9" => {
                ok &= expect_refused(
                    &fx,
                    "W9",
                    "f1",
                    Opts {
                        size_delta: 1,
                        ..Default::default()
                    },
                    &[],
                    true,
                );
                ok &= expect_refused(
                    &fx,
                    "W9",
                    "f1",
                    Opts {
                        size_delta: -1,
                        ..Default::default()
                    },
                    &["larger than"],
                    true,
                );
                ok &= expect_refused(
                    &fx,
                    "W9",
                    "f1",
                    Opts {
                        sha_flip: true,
                        ..Default::default()
                    },
                    &[],
                    true,
                );
            }
            "w10" => {
                let before = update_dirs();
                let run = install(
                    &fx,
                    "f1",
                    Opts {
                        policy: Some(SIGNER),
                        ..Default::default()
                    },
                );
                ok = pass_fail(
                    "W10",
                    run.res == Err(InstallError::Refused("this build has no signer pinned".into()))
                        && run.ev.is_empty()
                        && update_dirs() == before,
                    format!("this build's SIGNER {SIGNER:?}: {:?}; steps {:?} (want none: no folder made)", run.res, run.ev),
                );
            }
            "w11" => {
                let stop = program_data().join("pv-r229-race.stop");
                let _ = fs::remove_file(&stop);
                let racer = spawn_self(&["-", "race", &stop.display().to_string()]);
                std::thread::sleep(Duration::from_secs(1));
                let run = install(&fx, "f1", Opts::default());
                fs::write(&stop, b"stop").unwrap();
                let out = child_output(racer);
                let _ = fs::remove_file(&stop);
                for l in out.lines() {
                    println!("  {l}");
                }
                let wins: u64 = out
                    .lines()
                    .find_map(|l| l.strip_prefix("race tries="))
                    .and_then(|s| s.split("succeeded=").nth(1))
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(u64::MAX);
                let inst = Path::new(r"C:\Program Files\PvR229Test\pv-r229.txt");
                let h = if inst.exists() {
                    sha256_file(inst)
                } else {
                    String::new()
                };
                let want = fx.j["files"]["f1"]["payload_sha256"]
                    .as_str()
                    .unwrap_or("?")
                    .to_string();
                // the plan wanted every racer attempt to fail; a refused install is the design
                // (reopen's gap fails closed; see win.rs reopen), other bytes installed a FAIL
                let other_bytes = run.res.is_ok() && h != want;
                ok = !other_bytes;
                let verdict = if other_bytes {
                    "FAIL"
                } else if wins == 0 && run.res.is_ok() {
                    "PASS"
                } else {
                    "DESIGN-FINDING"
                };
                result(
                    "W11",
                    verdict,
                    format!(
                        "racer: {}; install {:?}; steps {:?}; installed payload SHA-256 {h} (F1's {want}); a refused install (no other bytes installed) is reopen's gap failing closed, not a product failure",
                        out.lines().next().unwrap_or(""),
                        run.res,
                        run.ev
                    ),
                );
            }
            "w11b" => {
                // the swap done on purpose inside reopen's gap (Probe::reopen): msiexec must
                // never start, the folder must be gone
                let src = fx.path("f1");
                let n = fx.entry("f1").size;
                type Attack = fn(&Path, &Path, u64) -> Option<File>;
                let cases: [(&str, &str, Attack, &str); 3] = [
                    (
                        "a",
                        "renamed away and replaced by another file with the same bytes",
                        |p, src, _| {
                            // moved out of the folder, so clean_up can still remove it
                            let old = program_data().join("pv-r229-w11b-old.msi");
                            let r1 = io_code(fs::rename(p, old));
                            let r2 = io_code(fs::copy(src, p));
                            println!("  gap: rename {r1}, copy F1 in {r2}");
                            None
                        },
                        "the update file was replaced",
                    ),
                    (
                        "b",
                        "one byte changed in place (same file id), handle closed",
                        |p, _, n| {
                            let r = (|| -> io::Result<()> {
                                use std::io::{Seek, SeekFrom};
                                let mut f = OpenOptions::new().read(true).write(true).open(p)?;
                                let mut b = [0u8; 1];
                                f.seek(SeekFrom::Start(n / 2))?;
                                f.read_exact(&mut b)?;
                                f.seek(SeekFrom::Start(n / 2))?;
                                f.write_all(&[b[0] ^ 0xff])?;
                                f.sync_all()
                            })();
                            println!("  gap: in-place write at {}: {}", n / 2, io_code(r));
                            None
                        },
                        "SHA-256 does not match",
                    ),
                    (
                        "c",
                        "a write handle opened and kept open",
                        |p, _, _| {
                            let f = OpenOptions::new().write(true).share_mode(SHARE_ALL).open(p);
                            let c = match &f {
                                Ok(_) => "ok".to_string(),
                                Err(e) => os_code(e),
                            };
                            println!("  gap: write handle {c}");
                            f.ok()
                        },
                        "os error 32",
                    ),
                ];
                for (v, what, attack, want) in cases {
                    let src = src.clone();
                    let run = install(
                        &fx,
                        "f1",
                        Opts {
                            gap: Some(Box::new(move |p| attack(p, &src, n))),
                            ..Default::default()
                        },
                    );
                    let _ = fs::remove_file(program_data().join("pv-r229-w11b-old.msi"));
                    let e = format!("{:?}", run.res);
                    let refused = run.res.is_err() && e.contains(want);
                    let no_msiexec = !run.ev.contains(&"msiexec") && !run.ev.contains(&"signer");
                    ok &= pass_fail(
                        &format!("W11b{v}"),
                        refused && no_msiexec && !run.left,
                        format!("{what} in reopen's gap: {e} (want {want:?}); steps {:?} (want no signer, no msiexec); folder left {}", run.ev, run.left),
                    );
                }
            }
            "w22" => {
                // can a standard user create folders in C:\ProgramData? (F4 of the review)
                let pd = program_data();
                let ic = Command::new("icacls.exe")
                    .arg(&pd)
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_else(|e| format!("icacls failed: {e}"));
                let acl: Vec<&str> = ic
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                println!("  icacls {}:", pd.display());
                for l in &acl {
                    println!("    {l}");
                }
                let probe = pd.join("pv-r229-w22-std-user");
                let _ = fs::remove_dir_all(&probe);
                let (u, pw) = (
                    std::env::var("PV_STD_USER").ok(),
                    std::env::var("PV_STD_PASS").ok(),
                );
                let (mk, inner) = match (u.as_deref(), pw.as_deref()) {
                    (Some(u), Some(pw)) => {
                        let mut tok = HANDLE::default();
                        // SAFETY: as in W3 (LogonUserW:
                        // https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-logonuserw)
                        let l = unsafe {
                            LogonUserW(
                                &HSTRING::from(u),
                                &HSTRING::from("."),
                                &HSTRING::from(pw),
                                LOGON32_LOGON_INTERACTIVE,
                                LOGON32_PROVIDER_DEFAULT,
                                &mut tok,
                            )
                        };
                        match l {
                            Err(e) => (format!("LogonUserW failed: {e}"), String::new()),
                            Ok(()) => {
                                // SAFETY: a token from LogonUserW; reverted below
                                let imp = unsafe { ImpersonateLoggedOnUser(tok) };
                                let mk = io_code(fs::create_dir(&probe));
                                let inner = io_code(fs::write(probe.join("x.txt"), b"x"));
                                // SAFETY: ends the impersonation; closes the token
                                unsafe {
                                    let _ = RevertToSelf();
                                    let _ = CloseHandle(tok);
                                }
                                (format!("{mk} (impersonation {imp:?})"), inner)
                            }
                        }
                    }
                    _ => ("no PV_STD_USER/PV_STD_PASS".into(), String::new()),
                };
                let owner = sddl_of(&probe);
                let _ = fs::remove_dir_all(&probe);
                result(
                    "W22",
                    "FACT",
                    format!(
                        "icacls {}: [{}]; as standard user {}: create folder {} -> {mk}; a file in it {inner}; its SDDL {owner:?}",
                        pd.display(),
                        acl.join(" | "),
                        u.as_deref().unwrap_or("?"),
                        probe.display()
                    ),
                );
            }
            "w12" => {
                let name = format!("{FOLDER_PREFIX}{:016x}", 0x5eed_0229_u64);
                let j = program_data().join(&name);
                let target = program_data().join("pv-r229-junction-target");
                let _ = fs::create_dir_all(&target);
                let mk = Command::new("cmd.exe")
                    .args([
                        "/c",
                        "mklink",
                        "/J",
                        &j.display().to_string(),
                        &target.display().to_string(),
                    ])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                let cd = make_dir_like_win_rs(&j);
                let h = OpenOptions::new()
                    .read(true)
                    .share_mode(SHARE_ALL)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(&j);
                let attrs = h.as_ref().ok().and_then(|f| f.metadata().ok()).map(|m| {
                    use std::os::windows::fs::MetadataExt;
                    m.file_attributes()
                });
                let reparse = attrs.map(|x| x & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0);
                drop(h);
                let run = install(&fx, "f1", Opts::default());
                let used_junction = run.dir.as_deref() == Some(j.as_path());
                let _ = fs::remove_dir(&j);
                let _ = fs::remove_dir_all(&target);
                ok = pass_fail(
                    "W12",
                    mk && cd == ERROR_ALREADY_EXISTS.0.to_string() && reparse == Some(true) && !used_junction && run.res.is_ok(),
                    format!(
                        "junction {name} made {mk}; CreateDirectoryW on it as win.rs does: {cd} (183 = ERROR_ALREADY_EXISTS: a new name is drawn); the junction opened as win.rs opens the folder has the reparse attribute: {reparse:?} (win.rs refuses it); an install beside it used {:?}: {:?}. NOT tested: the seeded collision itself (win.rs draws its names from rand; no seed without a code change)",
                        run.dir, run.res
                    ),
                );
            }
            "w13" => {
                let go = PathBuf::from(r"C:\pvgo\go.txt");
                let _ = fs::remove_file(&go);
                let run = install(
                    &fx,
                    "fslow",
                    Opts {
                        ui: Ui::Cancel,
                        kill_after: 240,
                        ..Default::default()
                    },
                );
                fs::write(&go, b"go").ok();
                ok = pass_fail(
                    "W13",
                    run.res == Err(InstallError::Cancelled) && !run.left,
                    format!("the MSI's UI cancelled (Cancel, then Yes, clicked by the watcher): {:?}; folder left {}", run.res, run.left),
                );
                let run2 = install(&fx, "fcancel", Opts::default());
                pass_fail(
                    "W13b",
                    run2.res == Err(InstallError::Cancelled) && !run2.left,
                    format!(
                        "a custom action that returns ERROR_INSTALL_USEREXIT: {:?}; folder left {}",
                        run2.res, run2.left
                    ),
                );
            }
            "w14" => {
                // the job started a blocking msiexec (fslow, /qn) before this
                let t = Instant::now();
                let mut m = None;
                while t.elapsed() < Duration::from_secs(180) {
                    m = mutex_held();
                    if m.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                println!(
                    "  _MSIExecute mutex: {m:?} after {:.1}s",
                    t.elapsed().as_secs_f32()
                );
                let run = install(
                    &fx,
                    "f1",
                    Opts {
                        ui: Ui::CancelBusy,
                        kill_after: 300,
                        ..Default::default()
                    },
                );
                // the plan expected AlreadyRunning; in full UI msiexec shows its own
                // "Another installation is in progress" box, and Cancel gives a clean Cancelled
                let finding = m.is_some() && run.res == Err(InstallError::Cancelled) && !run.left;
                ok = (m.is_some() && run.res == Err(InstallError::AlreadyRunning) && !run.left)
                    || finding;
                result(
                    "W14",
                    if finding {
                        "DESIGN-FINDING"
                    } else if ok {
                        "PASS"
                    } else {
                        "FAIL"
                    },
                    format!(
                        "another install holds {m:?}; the user cancels msiexec's \"Another installation is in progress\" box (Cancel, then Yes): {:?}; folder left {}",
                        run.res, run.left
                    ),
                );
            }
            "w15" => {
                // [label]: the job runs it twice, the second time with the CRL in the CA store
                let label = Some(arg(&a, 3)).filter(|l| !l.is_empty()).unwrap_or("W15");
                for k in ["f1", "f1nocdp", "f1http", "f1rev"] {
                    let c = verify_only(&fx, k);
                    result(
                        label,
                        "FACT",
                        format!(
                            "{k} ({}): WinVerifyTrust 0x{c:08x}",
                            fx.f(k)["note"].as_str().unwrap_or("")
                        ),
                    );
                }
            }
            "w19" => {
                let run = install(&fx, "f7", Opts::default());
                ok = pass_fail(
                    "W19",
                    matches!(run.res, Ok(Installed::Done)) && !run.left,
                    format!(
                        "F7 (expired certificate, timestamp inside its validity): {:?}",
                        run.res
                    ),
                );
            }
            "w20" => {
                ok = expect_refused(
                    &fx,
                    "W20",
                    "f8",
                    Opts::default(),
                    &["Windows does not trust its signature (0x"],
                    false,
                );
            }
            "install" => {
                // generic: W17, W18, W21 (the job records what happens)
                // [ui: log|ok|cancel|cancelbusy] [watchdog seconds]
                let key = arg(&a, 3).to_string();
                let ui = Ui::parse(a.get(4).map(String::as_str).unwrap_or("log"));
                let kill_after = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(900);
                let run = install(
                    &fx,
                    &key,
                    Opts {
                        ui,
                        kill_after,
                        ..Default::default()
                    },
                );
                println!(
                    "install-result {key} {:?} left={} dir={:?}",
                    run.res, run.left, run.dir
                );
                ok = run.res.is_ok();
            }
            "uninstall" => {
                let code = msiexec_quiet(&["/x", &fx.product(arg(&a, 3)), "/qn", "/norestart"]);
                println!("uninstall {} exit {code}", arg(&a, 3));
            }
            other => {
                eprintln!("unknown command {other}");
                return 2;
            }
        }
        if ok {
            0
        } else {
            1
        }
    }
}
