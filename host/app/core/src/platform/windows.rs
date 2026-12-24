//! Windows: DisplayConfig + GDI (outputs, EDID identity), Win32 windows, GDI
//! thumbnails, SetThreadExecutionState (power), the engine service (sc.exe),
//! Defender Firewall (PowerShell's NetSecurity cmdlets, `win_firewall.rs`) and a Task
//! Scheduler logon task for the installed Host.
//!
//! First run on Windows by the Windows test VM (2026-11-02); type-checked from Linux with
//! `scripts/check-windows.sh` (`x86_64-pc-windows-gnu`).
//! The Pyrovision screen is the virtual display the engine makes for each device (Vibepollo's
//! signed IddCx driver, `virtual_display_mode = per_client`; the Host configures it through
//! the engine). It is reported with connector
//! `PYRO-1` and its GDI name (`\\.\DISPLAYn`) as `engine_name`, so the rest of the host is
//! the same as on Linux.

use super::command::{self, CmdArg};
use super::*;
use super::{admin, required_ports, win_driver, ENGINE_TCP_PORTS};
use crate::error::Error;
use ::windows::core::{BOOL, PCWSTR, PWSTR};
use ::windows::Win32::Devices::Display::*;
use ::windows::Win32::Foundation::{
    CloseHandle, ERROR_HOTKEY_ALREADY_REGISTERED, E_ACCESSDENIED, HWND, LPARAM, POINT, RECT, WPARAM,
};
use ::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use ::windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use ::windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_BINARY,
    RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ,
};
use ::windows::Win32::System::Threading::{
    GetCurrentThreadId, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_MOUSE, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOUSEEVENTF_MOVE, MOUSEINPUT, VK_HOME,
};
use ::windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use ::windows::Win32::UI::WindowsAndMessaging::*;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Mutex;

mod stop_card;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Per-monitor DPI awareness (v2) for the whole process, before any window or display
/// call. tao sets it only when the GUI's event loop starts, so the command-line modes
/// (`--diagnostics`, `display`, `screen`) would otherwise read scaled coordinates
/// (windows-new-features.md §6). Failing (already set) is fine.
pub fn set_dpi_awareness() {
    use ::windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    // SAFETY: a constant argument
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn platform() -> Platform {
    let w = Arc::new(Win32::default());
    Platform {
        name: "windows",
        outputs: w.clone(),
        windows: w.clone(),
        launcher: Arc::new(WinLauncher),
        thumbnails: w,
        power: Arc::new(WinPower::default()),
        engine: Arc::new(win_engine::WinEngine { sys: RealWin }),
        firewall: Arc::new(DefenderFirewall::default()),
        autostart: Arc::new(TaskAutostart::default()),
        opener: Arc::new(ShellOpener),
    }
}

/// `ShellExecuteW` "open": the default browser for a page, Explorer for a folder. On a
/// thread of its own with COM initialized (single-threaded apartment), as ShellExecute
/// asks, so the Host's worker threads keep their COM state.
struct ShellOpener;

impl ShellOpener {
    fn open(&self, target: &str) -> Result<()> {
        let file = wide(target);
        let r = std::thread::spawn(move || {
            use ::windows::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            };
            let verb = wide("open");
            // SAFETY: a fresh thread; both strings are NUL-terminated and outlive the call
            unsafe {
                let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                let r = ::windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(file.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
                if com.is_ok() {
                    CoUninitialize();
                }
                r.0 as isize
            }
        })
        .join()
        .map_err(|_| Error::internal("Windows couldn't open it"))?;
        // A value above 32 means it worked
        if r > 32 {
            Ok(())
        } else {
            Err(Error::internal("Windows couldn't open it. Try again.")
                .with_detail(format_args!("ShellExecute returned {r}")))
        }
    }
}

impl Opener for ShellOpener {
    fn open_url(&self, url: &str) -> Result<()> {
        if !url.starts_with("https://") {
            return Err(Error::bad_request("Only a web page opens here"));
        }
        self.open(url)
    }

    fn open_folder(&self, path: &std::path::Path) -> Result<()> {
        if !path.is_absolute() {
            return Err(Error::bad_request("Only a folder opens here"));
        }
        self.open(&path.to_string_lossy())
    }
}

/// Attach to the console of the program that started the Host (a terminal), so a
/// command-line mode of this GUI-subsystem program (`--diagnostics`) can print. Without
/// one (started from Explorer) nothing changes.
pub fn attach_parent_console() {
    use ::windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: a constant argument; failing only means there is no parent console
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn run(cmd: &str, args: &[&str]) -> Result<String> {
    run_args(cmd, &command::plain(args))
}

/// [`run`] for arguments that may hold a secret (`command::CmdArg`): the error shows it as
/// `<redacted>` and keeps its value out of the program's echoed output too.
fn run_args(cmd: &str, args: &[CmdArg]) -> Result<String> {
    let out = system_command(cmd)
        .args(args.iter().map(CmdArg::value))
        .output()
        .map_err(|e| Error::internal(format!("{cmd}: {e}")))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let printed = format!(
            "{}{}",
            text.trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        return Err(Error::internal(command::failure_message(
            cmd, args, &printed,
        )));
    }
    Ok(text)
}

/// Windows' own folder for its programs (`GetSystemDirectoryW`, not `%SystemRoot%`, which
/// the environment could change).
pub(crate) fn system_dir() -> std::path::PathBuf {
    use ::windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: a buffer of its stated length
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return std::path::PathBuf::from(r"C:\Windows\System32");
    }
    std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

/// The programs this file runs, always by full path in System32: never one found in the
/// working folder, the program's own folder or `PATH` (an elevated copy must not run a
/// planted `powershell.exe`).
fn system_program(name: &str) -> std::path::PathBuf {
    let dir = system_dir();
    match name {
        "powershell" => dir.join(r"WindowsPowerShell\v1.0\powershell.exe"),
        other => dir.join(format!("{other}.exe")),
    }
}

/// One of Windows' programs ([`system_program`]), without a window. Started by an elevated run it
/// gets Windows' own environment, never the user's ([`command::system_env`]).
fn system_command(name: &str) -> Command {
    let mut c = Command::new(system_program(name));
    clean(&mut c);
    c
}

/// No window for `c`, and in an elevated run Windows' own environment.
fn clean(c: &mut Command) {
    c.creation_flags(CREATE_NO_WINDOW);
    if elevated() {
        let system = system_dir();
        let windows = system.parent().unwrap_or(&system).display().to_string();
        c.env_clear()
            .envs(command::system_env(&windows, |key, value| {
                reg_sz(HKEY_LOCAL_MACHINE, key, value)
            }));
    }
}

/// Run `c` for `limit` at most, then end it and everything it started. The same happens when this
/// process is ended: the job closes with it.
fn run_within(mut c: Command, limit: std::time::Duration) -> win_driver::ScriptRun {
    use ::windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use ::windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use ::windows::Win32::System::Threading::WaitForSingleObject;
    use std::io::Read;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Stdio;

    let not_run = |why: String| win_driver::ScriptRun {
        code: None,
        output: why,
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: a new job without a name, owned from here on, and its limits with their size
    let job = unsafe {
        let job = match CreateJobObjectW(None, PCWSTR::null()) {
            Ok(j) => OwnedHandle::from_raw_handle(j.0),
            Err(e) => return not_run(e.to_string()),
        };
        if let Err(e) = SetInformationJobObject(
            HANDLE(job.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) {
            return not_run(e.to_string());
        }
        job
    };
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return not_run(e.to_string()),
    };
    let process = HANDLE(child.as_raw_handle());
    // PowerShell needs far longer than this to start a program of its own, which would be outside
    // SAFETY: two handles that are open
    if let Err(e) = unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), process) } {
        let _ = child.kill();
        let _ = child.wait();
        return not_run(e.to_string());
    }
    fn reader(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let (out, err) = (reader(child.stdout.take()), reader(child.stderr.take()));
    // SAFETY: the child's handle, open until `child` is dropped
    let ended = unsafe { WaitForSingleObject(process, limit.as_millis() as u32) } == WAIT_OBJECT_0;
    // Before the pipes are read to their end: a program that is left could hold them open
    drop(job);
    let status = child.wait();
    let text = |t: std::thread::JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&t.join().unwrap_or_default()).into_owned()
    };
    let output = text(out) + &text(err);
    if ended {
        win_driver::ScriptRun {
            code: status.ok().and_then(|s| s.code()),
            output,
        }
    } else {
        not_run(format!("ended after {} s: {output}", limit.as_secs()))
    }
}

/// [`run_within`] for PowerShell.
fn powershell_within(script: &str, limit: std::time::Duration) -> win_driver::ScriptRun {
    let mut c = system_command("powershell");
    c.args(powershell_args(script));
    run_within(c, limit)
}

/// Whether this process has administrator rights (SYSTEM too). Yes when Windows doesn't say.
fn elevated() -> bool {
    use ::windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| {
        let mut token = ::windows::Win32::Foundation::HANDLE::default();
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        // SAFETY: our own process token, closed below, and an out value of its stated size
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return true;
            }
            let read = GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut elevation).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            );
            let _ = CloseHandle(token);
            read.is_err() || elevation.TokenIsElevated != 0
        }
    })
}

/// Whether this process runs as LocalSystem (the MSI's custom actions).
fn is_local_system() -> bool {
    use ::windows::Win32::Security::{
        GetTokenInformation, IsWellKnownSid, TokenUser, WinLocalSystemSid, TOKEN_QUERY, TOKEN_USER,
    };
    use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = ::windows::Win32::Foundation::HANDLE::default();
    // SAFETY: our own process token, closed below; the buffer outlives the reads
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut buf = [0u8; 256];
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            buf.len() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return false;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        IsWellKnownSid(user.User.Sid, WinLocalSystemSid).as_bool()
    }
}

/// The program an elevated run may be: the installed `pyrovision.exe` (the Apps entry's
/// folder under HKLM, which only administrators can write, and whose access list the
/// installer protects). A debug build may elevate itself, for development.
fn elevatable_exe() -> Result<std::path::PathBuf> {
    if let Some(exe) = registered_host() {
        return Ok(exe.into());
    }
    if cfg!(debug_assertions) {
        return std::env::current_exe().map_err(|e| Error::internal(e.to_string()));
    }
    Err(Error::bad_request(
        "Only the installed Pyrovision can make this change. Install it, then try again.",
    ))
}

/// How an elevated run ended.
enum Elevated {
    Exited(u32),
    /// The UAC prompt was declined: nothing ran.
    Declined,
}

/// Run `verb` in this program relaunched elevated (`pyrovision --admin <verb> …`: one UAC
/// prompt that names Pyrovision) and wait for it. A declined prompt, or a run that failed, is
/// an error; a driver change that is made isn't, whatever else its code says.
fn run_elevated(verb: &admin::Verb) -> Result<()> {
    match run_elevated_code(verb, &|| {})? {
        Elevated::Declined => Err(Error::bad_request(
            "Windows asked for permission and it wasn't given. Try again and choose Yes.",
        )),
        Elevated::Exited(c) if admin::done(verb, c as i32) => Ok(()),
        Elevated::Exited(c) => Err(Error::internal(admin::failure(verb, c as i32))),
    }
}

/// The update button (release plan R2.58): `update-install` elevated, waited on; how it ended
/// (a declined UAC prompt is a cancel).
pub fn install_update(version_code: u64) -> Result<crate::release_update::Outcome> {
    use crate::release_update::Outcome;
    Ok(
        match run_elevated_code(&admin::Verb::UpdateInstall { version_code }, &|| {})? {
            Elevated::Declined => Outcome::Cancelled,
            Elevated::Exited(c) => Outcome::from_exit(c),
        },
    )
}

/// A driver row's button: the driver's verb elevated, waited on; `approved` runs when the UAC
/// prompt is answered with Yes.
pub fn switch_driver(
    driver: admin::Driver,
    on: bool,
    approved: &dyn Fn(),
) -> Result<crate::host::SwitchEnd> {
    use crate::host::SwitchEnd;
    Ok(
        match run_elevated_code(&admin::Verb::Driver { driver, on }, approved)? {
            Elevated::Declined => SwitchEnd::Declined,
            Elevated::Exited(c) => SwitchEnd::from_exit(c as i32),
        },
    )
}

/// [`run_elevated`]'s work: the exit code, or a declined prompt. `started` runs when the
/// elevated copy does.
fn run_elevated_code(verb: &admin::Verb, started: &dyn Fn()) -> Result<Elevated> {
    use ::windows::Win32::Foundation::{GetLastError, ERROR_CANCELLED, WAIT_OBJECT_0};
    use ::windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
    use ::windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
        SHELLEXECUTEINFOW,
    };
    // The installed program, not this one: a copy run from elsewhere never elevates itself
    let exe = elevatable_exe()?;
    let file = wide(&exe.display().to_string());
    let params = wide(&admin::parameters(verb));
    let op = wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(op.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: every string is NUL-terminated and outlives the call; the handle is closed below
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        // SAFETY: no argument
        if unsafe { GetLastError() } == ERROR_CANCELLED {
            return Ok(Elevated::Declined);
        }
        return Err(
            Error::internal("Windows couldn't start Pyrovision as administrator.")
                .with_detail(format_args!("ShellExecuteExW runas: {e}")),
        );
    }
    let process = info.hProcess;
    if process.is_invalid() {
        return Err(Error::internal("Windows didn't say how the change went."));
    }
    started();
    let mut code = 0u32;
    // SAFETY: a process handle ShellExecuteExW opened for us, closed once
    let waited = unsafe {
        let w = WaitForSingleObject(process, INFINITE);
        let read = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        w == WAIT_OBJECT_0 && read.is_ok()
    };
    if waited {
        Ok(Elevated::Exited(code))
    } else {
        Err(Error::internal("Windows didn't say how the change went."))
    }
}

/// The elevated side of [`run_elevated`] (`pyrovision --admin …`, also the installer's
/// custom actions): `args` are the whole command line, checked by [`admin::parse`] before
/// anything runs. Returns the exit code.
pub fn admin_main(args: &[String]) -> i32 {
    // The update's waiter has its own rule: only a copy in one of our admin-only update folders
    // runs it, never the installed program (Restart Manager would close it, R2.29 W18i), and no
    // debug or SYSTEM exception
    if let Some(Ok(admin::Verb::UpdateWait { version_code })) = admin::from_args(args) {
        if !crate::release_install::win::waiter_trusted() {
            eprintln!("pyrovision --admin update-wait: refused: not run from an update folder");
            return admin::EXIT_REFUSED;
        }
        return crate::release_install::win::update_wait(
            &crate::release_update::Production,
            version_code,
        );
    }
    // Only the installed program does anything elevated (or the installer's own run as
    // SYSTEM, while its Apps entry may already be gone): a copy elsewhere, beside files
    // someone planted, refuses
    let me = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string());
    let installed = registered_host();
    let trusted = is_local_system()
        || cfg!(debug_assertions)
        || matches!((&me, &installed), (Some(m), Some(i)) if m.eq_ignore_ascii_case(i));
    if !trusted {
        // The path as it is, not Rust's Some("…") (VM 0021 #20)
        eprintln!(
            "pyrovision --admin: refused: not the installed Pyrovision ({})",
            me.as_deref().unwrap_or("its own path is unknown")
        );
        return admin::EXIT_REFUSED;
    }
    let verb = match admin::from_args(args) {
        Some(Ok(v)) => v,
        Some(Err(why)) => {
            eprintln!("pyrovision --admin: refused: {why}");
            return admin::EXIT_REFUSED;
        }
        None => return admin::EXIT_REFUSED,
    };
    match verb {
        // Exits with the waiter's code (msiexec's, or release_update::exit's)
        admin::Verb::UpdateInstall { version_code } => {
            return crate::release_install::win::update_install(version_code)
        }
        admin::Verb::UpdateWait { .. } => return admin::EXIT_REFUSED,
        admin::Verb::DriverGuard => {
            use admin::Driver::{Display, Gamepad};
            let ready = [Display, Gamepad].into_iter().any(win_driver::switch_ready);
            if !ready && !cfg!(debug_assertions) {
                eprintln!("pyrovision --admin: refused: this build can't turn drivers on or off");
                return admin::EXIT_REFUSED;
            }
            let (code, why) = win_driver::watch(&RealDrivers, std::io::stdin());
            if let Some(why) = why {
                driver_log(&format!("driver-guard ended with {code}: {why}"));
            }
            return code;
        }
        admin::Verb::Driver { driver, on } => {
            if !win_driver::switch_ready(driver) && !cfg!(debug_assertions) {
                eprintln!("pyrovision --admin: refused: this build can't turn drivers on or off");
                return admin::EXIT_REFUSED;
            }
            let (code, why) = win_driver::switch(&RealDrivers, driver, on);
            let why = why.map_or(String::new(), |w| format!(": {w}"));
            let name = admin::to_args(&verb).join(" ");
            driver_log(&format!("{name} ended with {code}{why}"));
            return code;
        }
        _ => {}
    }
    match run_admin(&verb) {
        Ok(()) => admin::EXIT_OK,
        Err(e) => {
            eprintln!("pyrovision --admin: {}", e.message);
            admin::EXIT_FAILED
        }
    }
}

/// What each verb does, already elevated. Nothing here comes from the caller but the checked
/// numbers.
fn run_admin(verb: &admin::Verb) -> Result<()> {
    match verb {
        admin::Verb::Service(action) => {
            let e = win_engine::WinEngine { sys: RealWin };
            let service = e
                .service()
                .ok_or_else(|| Error::not_found("The Pyrovision service isn't installed"))?;
            powershell(&command::elevated_script(&win_engine::service_script(
                *action, &service,
            )))
            .map(|_| ())
        }
        admin::Verb::Firewall {
            link_port,
            engine_port,
        } => {
            let fw = DefenderFirewall::default();
            let report = fw.check(&required_ports(*link_port), Some(*engine_port));
            match report.fix_command.as_deref() {
                Some(script) if !script.trim().is_empty() => {
                    powershell(&command::elevated_script(script)).map(|_| ())
                }
                _ => Ok(()),
            }
        }
        admin::Verb::FirewallRemove => {
            let exes: Vec<String> = [host_exe_for_rules(), engine_exe_for_rules()]
                .into_iter()
                .flatten()
                .collect();
            let exes: Vec<&str> = exes.iter().map(String::as_str).collect();
            powershell(&command::elevated_script(&win_firewall::remove_script(
                &exes,
            )))
            .map(|_| ())
        }
        // Run by admin_main itself (their exit codes say more than done or failed)
        admin::Verb::UpdateInstall { .. }
        | admin::Verb::UpdateWait { .. }
        | admin::Verb::DriverGuard
        | admin::Verb::Driver { .. } => Err(Error::internal("not a verb run_admin runs")),
    }
}

// ---------------------------------------------------------------- displays

/// Decode the EDID manufacturer id (three 5-bit letters, big-endian) to "GSM".
pub fn pnp_id(edid_manufacture_id: u16) -> String {
    let v = edid_manufacture_id.swap_bytes();
    [(v >> 10) & 31, (v >> 5) & 31, v & 31]
        .iter()
        .map(|&c| {
            if (1..=26).contains(&c) {
                (b'A' + c as u8 - 1) as char
            } else {
                '?'
            }
        })
        .collect()
}

/// The serial from an EDID block: the 0xFF text descriptor, else the numeric field.
pub fn edid_serial(edid: &[u8]) -> String {
    if edid.len() >= 128 {
        for off in [54usize, 72, 90, 108] {
            let d = &edid[off..off + 18];
            if d[0] == 0 && d[1] == 0 && d[2] == 0 && d[3] == 0xFF {
                let text: String = d[5..]
                    .iter()
                    .take_while(|&&b| b != 0x0A && b != 0)
                    .map(|&b| b as char)
                    .collect();
                let text = text.trim().to_string();
                if !text.is_empty() {
                    return text;
                }
            }
        }
        let n = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
        if n != 0 {
            return n.to_string();
        }
    }
    String::new()
}

/// `\\?\DISPLAY#GSM5BBF#5&2a3b&0&UID4352#{guid}` → the monitor's EDID from the registry.
fn registry_edid(device_path: &str) -> Option<Vec<u8>> {
    let parts: Vec<&str> = device_path.split('#').collect();
    if parts.len() < 3 {
        return None;
    }
    let key = format!(
        "SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{}\\{}\\Device Parameters",
        parts[1], parts[2]
    );
    let key_w = wide(&key);
    let val_w = wide("EDID");
    let mut buf = vec![0u8; 512];
    let mut size = buf.len() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key_w.as_ptr()),
            PCWSTR(val_w.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if err.is_err() {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

#[derive(Debug, Clone)]
struct PathInfo {
    gdi: String,
    device_path: String,
    make: String,
    model: String,
    serial: String,
    refresh: f64,
}

fn display_paths() -> Vec<PathInfo> {
    let mut out = vec![];
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return out;
        }
        for p in &paths[..np as usize] {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                continue;
            }
            let device_path = from_wide(&tgt.monitorDevicePath);
            let serial = registry_edid(&device_path)
                .map(|e| edid_serial(&e))
                .unwrap_or_default();
            let r = p.targetInfo.refreshRate;
            out.push(PathInfo {
                gdi: from_wide(&src.viewGdiDeviceName),
                device_path,
                make: pnp_id(tgt.edidManufactureId),
                model: from_wide(&tgt.monitorFriendlyDeviceName),
                serial,
                refresh: if r.Denominator == 0 {
                    0.0
                } else {
                    (r.Numerator as f64 / r.Denominator as f64 * 1000.0).round() / 1000.0
                },
            });
        }
    }
    out
}

/// GDI name and rectangle of every monitor.
fn monitor_rects() -> Vec<(String, RECT)> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let v = &mut *(data.0 as *mut Vec<(String, RECT)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut info.monitorInfo).as_bool() {
            v.push((from_wide(&info.szDevice), info.monitorInfo.rcMonitor));
        }
        BOOL(1)
    }
    let mut v: Vec<(String, RECT)> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

#[derive(Default)]
pub struct Win32 {
    /// Original window styles of windows we made borderless.
    styles: Mutex<HashMap<isize, isize>>,
    /// Where the pointer was on each side (the toggle, and Keep-on's start and end).
    pointer: Arc<Mutex<PointerMemory>>,
    /// The desk/TV hotkey while it is registered.
    hotkey: Mutex<Option<Hotkey>>,
}

impl Win32 {
    fn monitors(&self) -> Vec<Monitor> {
        let paths = display_paths();
        monitor_rects()
            .into_iter()
            .map(|(gdi, r)| {
                let p = paths.iter().find(|p| p.gdi == gdi).cloned();
                let virt = p
                    .as_ref()
                    .is_some_and(|p| super::is_engine_virtual(&p.device_path));
                let (make, model, serial, refresh) = p
                    .map(|p| (p.make, p.model, p.serial, p.refresh))
                    .unwrap_or_default();
                Monitor {
                    connector: if virt {
                        SCREEN_NAME.to_string()
                    } else {
                        gdi.clone()
                    },
                    engine_name: Some(gdi),
                    make,
                    model,
                    serial,
                    width: (r.right - r.left) as u32,
                    height: (r.bottom - r.top) as u32,
                    refresh,
                    x: r.left,
                    y: r.top,
                    is_virtual: virt,
                    dpms_off: false,
                    focused: false,
                    active_workspace: String::new(),
                }
            })
            .collect()
    }

    fn rect_of(&self, connector: &str) -> Result<RECT> {
        let mons = self.monitors();
        let m = mons
            .iter()
            .find(|m| m.connector == connector)
            .ok_or_else(|| Error::not_found(format!("No output {connector}")))?;
        Ok(RECT {
            left: m.x,
            top: m.y,
            right: m.x + m.width as i32,
            bottom: m.y + m.height as i32,
        })
    }

    fn gdi_to_connector(&self) -> HashMap<String, String> {
        self.monitors()
            .into_iter()
            .map(|m| (m.engine_name.clone().unwrap_or_default(), m.connector))
            .collect()
    }
}

/// Every monitor, the engine's virtual display as `PYRO-1` (for threads without a `Win32`).
fn list_monitors() -> Vec<Monitor> {
    Win32::default().monitors()
}

/// A monitor's rectangle (physical pixels: the process is per-monitor DPI aware).
fn rect_of(connector: &str) -> Result<RECT> {
    Win32::default().rect_of(connector)
}

fn center_of(r: &RECT) -> POINT {
    POINT {
        x: r.left + (r.right - r.left) / 2,
        y: r.top + (r.bottom - r.top) / 2,
    }
}

/// The monitor a window is on, and whether the window covers it (±2 px, like upstream's
/// `fullscreen_detector.cpp`): an exclusive full-screen game or a borderless one.
fn window_fills_monitor(h: HWND) -> (String, bool) {
    unsafe {
        // A maximized framed window is an ordinary one (its frame overhangs the monitor); a
        // borderless game is often a maximized WS_POPUP and still counts
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let framed = style & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0;
        let zoomed = framed && IsZoomed(h).as_bool();
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let hm = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hm, &mut info.monitorInfo).as_bool() {
            return (String::new(), false);
        }
        let m = info.monitorInfo.rcMonitor;
        let fills = !zoomed
            && r.left <= m.left + 2
            && r.top <= m.top + 2
            && r.right >= m.right - 2
            && r.bottom >= m.bottom - 2;
        (from_wide(&info.szDevice), fills)
    }
}

/// A move or resize Windows refused: an elevated window can't be moved by a normal
/// process (UIPI); say so in words the user can act on.
fn move_error(what: &str, e: ::windows::core::Error) -> Error {
    if e.code() == E_ACCESSDENIED {
        Error::conflict(
            "This program runs as administrator, so Pyrovision Host can't move it. Start it \
             normally, or from the TV.",
        )
    } else {
        os_error("Windows didn't move the window. Try again.", what, e)
    }
}

const POINTER_SENTENCE: &str = "Windows didn't move the pointer. Try again.";
const NO_PREVIEW: &str = "No preview right now. Try again.";

/// A Windows call that refused: the sentence for the person, the call and its error for
/// the log.
fn os_error(sentence: &str, api: &str, e: impl std::fmt::Display) -> Error {
    Error::internal(sentence).with_detail(format_args!("{api}: {e}"))
}

/// A window the user would see and switch to (visible, not minimized, not a tool window,
/// not cloaked, with a title).
fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return false;
        }
        GetWindowTextLengthW(h) > 0
    }
}

/// Give a monitor the foreground: its topmost app window, else the desktop.
fn focus_monitor(connector: &str) -> Result<()> {
    unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
        let v = &mut *(data.0 as *mut Vec<HWND>);
        v.push(h);
        BOOL(1)
    }
    let gdi = list_monitors()
        .into_iter()
        .find(|m| m.connector == connector)
        .and_then(|m| m.engine_name)
        .ok_or_else(|| Error::not_found(format!("No output {connector}")))?;
    let mut hwnds: Vec<HWND> = vec![];
    // SAFETY: the callback only pushes into the Vec passed through LPARAM
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize));
    }
    let own = std::process::id();
    // EnumWindows walks the z-order from the top
    let target = hwnds.into_iter().find(|&h| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid != own && is_app_window(h) && window_monitor_gdi(h) == gdi
    });
    let target = target.unwrap_or_else(|| unsafe { GetShellWindow() });
    if target.is_invalid() {
        return Err(Error::not_found("No window to focus"));
    }
    // Allowed right after the user's own input (the hotkey); otherwise Windows may only
    // flash the taskbar button
    if unsafe { SetForegroundWindow(target).as_bool() } {
        Ok(())
    } else {
        Err(Error::conflict(
            "Windows didn't let Pyrovision Host change the foreground window",
        ))
    }
}

/// Where the pointer and the foreground window were on each side, for the toggle.
#[derive(Default)]
struct PointerMemory {
    /// The pointer, and the foreground window with its process (a handle can be reused by
    /// another window once the first one closes).
    desk: Option<(POINT, isize, u32)>,
    tv: Option<(POINT, isize, u32)>,
}

/// A visible top-level window the user would see in Alt+Tab, minimized or not.
fn is_listed_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        cloaked == 0
    }
}

/// When a process started (`GetProcessTimes`), `None` when it can't be read.
fn process_started(pid: u32) -> Option<std::time::SystemTime> {
    use ::windows::Win32::Foundation::FILETIME;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let r = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let _ = CloseHandle(h);
        r.ok()?;
        // 100 ns ticks since 1601-01-01
        let ticks = (u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime);
        let unix = ticks.checked_sub(116_444_736_000_000_000)?;
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix.saturating_mul(100)))
    }
}

/// A name for a program: its exe, else its window's title (anti-cheat-protected games
/// can't be opened), else "A program".
fn program_label(pid: u32, h: HWND) -> String {
    let exe = process_name(pid);
    if !exe.is_empty() {
        return exe;
    }
    let mut title = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut title) };
    let t = String::from_utf16_lossy(&title[..n.max(0) as usize]);
    if t.trim().is_empty() {
        "A program".into()
    } else {
        t
    }
}

fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// The pointer (and the foreground window) to the desk or the engine's display
/// (`PYRO-1`), remembering where it was on the side it leaves (windows-new-features.md §2).
fn move_pointer_to(mem: &Mutex<PointerMemory>, to: PointerSide, desk: &str) -> Result<()> {
    let tv = list_monitors()
        .into_iter()
        .find(|m| m.connector == SCREEN_NAME)
        .ok_or_else(|| Error::not_found("There's no TV display right now"))?;
    let tv_rect = RECT {
        left: tv.x,
        top: tv.y,
        right: tv.x + tv.width as i32,
        bottom: tv.y + tv.height as i32,
    };
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.map_err(|e| os_error(POINTER_SENTENCE, "GetCursorPos", e))?;
    let on_tv =
        p.x >= tv_rect.left && p.x < tv_rect.right && p.y >= tv_rect.top && p.y < tv_rect.bottom;
    let to = match to {
        PointerSide::Toggle if on_tv => PointerSide::Desk,
        PointerSide::Toggle => PointerSide::Tv,
        other => other,
    };
    let fg_h = unsafe { GetForegroundWindow() };
    let fg = (fg_h.0 as isize, window_pid(fg_h));
    let (target, window, connector) = {
        let mut m = mem.lock().unwrap();
        match to {
            PointerSide::Desk if on_tv => {
                m.tv = Some((p, fg.0, fg.1));
                let back = m.desk.take();
                let at = match back {
                    Some((pt, _, _)) => pt,
                    None => center_of(&rect_of(desk)?),
                };
                (at, back.map(|(_, w, pid)| (w, pid)), desk.to_string())
            }
            PointerSide::Tv if !on_tv => {
                m.desk = Some((p, fg.0, fg.1));
                let back = m.tv.take();
                let at = back
                    .map(|(pt, _, _)| pt)
                    .unwrap_or_else(|| center_of(&tv_rect));
                (
                    at,
                    back.map(|(_, w, pid)| (w, pid)),
                    SCREEN_NAME.to_string(),
                )
            }
            // Already there
            _ => return Ok(()),
        }
    };
    unsafe { SetCursorPos(target.x, target.y) }
        .map_err(|e| os_error(POINTER_SENTENCE, "SetCursorPos", e))?;
    let window = window
        .map(|(w, pid)| (HWND(w as *mut core::ffi::c_void), pid))
        .filter(|&(h, pid)| unsafe { IsWindow(Some(h)).as_bool() } && window_pid(h) == pid)
        .map(|(h, _)| h);
    let focused = window.is_some_and(|h| unsafe { SetForegroundWindow(h).as_bool() });
    if !focused {
        if let Err(e) = focus_monitor(&connector) {
            crate::hlog!("pyrovision: {}", e.full());
        }
    }
    Ok(())
}

/// The hotkey's id with `RegisterHotKey` on its own thread.
const HOTKEY_ID: i32 = 0x5059;
/// How the hotkey reads in the UI and Health (windows-new-features.md §2; owner decision:
/// Ctrl+Alt+Shift+Home).
pub const HOTKEY_KEYS: &str = "Ctrl+Alt+Shift+Home";
/// Under the exclusive layout a second press within this confirms "stop".
const STOP_CONFIRM: std::time::Duration = std::time::Duration::from_secs(10);
// The hotkey's card (`stop_card`, Dialog.dc.html)
const STOP_TITLE: &str = "End the stream?";
const STOP_BODY: &str = "The PC monitors turn back on. Programs on the TV may close or move.";
const STOP_KEEP: &str = "Keep streaming";
const STOP_END: &str = "End stream";
const STOP_CLOSES: &str = "Closes in {secs} s";
const STOP_AGAIN: &str = "Or press";
const STOP_AGAIN_AFTER: &str = "again";

/// The registered hotkey: its thread (which owns the registration) and what a press does.
struct Hotkey {
    thread_id: u32,
    join: std::thread::JoinHandle<()>,
    spec: Arc<Mutex<ShortcutSpec>>,
}

/// A press of the hotkey. Keep-on: the pointer and the foreground toggle. Exclusive (the
/// desk monitors are off, so "back to the desk" means stopping): a card in the top-right
/// corner of the TV's display asks "End the stream?" (`stop_card`; End stream ends it), and a
/// second press within 10 s confirms too, for someone at the dark desk who can't see it.
///
/// No dialog (a second press only) when no stream runs (nobody sees the TV) or a full-screen
/// game is in front on the TV's screen (a topmost dialog would knock it out of exclusive
/// full screen). Cancel disarms the second press.
fn on_hotkey(
    spec: &Mutex<ShortcutSpec>,
    mem: &Mutex<PointerMemory>,
    armed: &Arc<Mutex<Option<(std::time::Instant, bool)>>>,
) {
    let spec = spec.lock().unwrap().clone();
    if !spec.exclusive {
        if let Err(e) = move_pointer_to(mem, PointerSide::Toggle, &spec.desk) {
            crate::hlog!(
                "pyrovision: the shortcut couldn't move the pointer: {}",
                e.full()
            );
        }
        return;
    }
    let Some(stop) = spec.on_stop.clone() else {
        return;
    };
    {
        let mut a = armed.lock().unwrap();
        // A second press counts only in the same state (no stream / streaming) as the first
        if a.is_some_and(|(t, no_stream)| t.elapsed() < STOP_CONFIRM && no_stream == spec.no_stream)
        {
            *a = None;
            drop(a);
            close_stop_dialog();
            stop();
            return;
        }
        *a = Some((std::time::Instant::now(), spec.no_stream));
    }
    if spec.no_stream || game_in_front_on_tv() {
        // Heard even at a dark desk
        // MB_OK is the "Default Beep" sound (the question sound is silent in the default
        // scheme); else the plain speaker beep
        unsafe {
            use ::windows::Win32::System::Diagnostics::Debug::MessageBeep;
            if MessageBeep(MB_OK).is_err() {
                let _ = MessageBeep(MESSAGEBOX_STYLE(0xFFFF_FFFF));
            }
        }
        crate::hlog!("pyrovision: press Ctrl+Alt+Shift+Home again within 10 s to stop");
        return;
    }
    // One dialog at a time
    if DIALOG_OPEN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let armed = armed.clone();
    let monitor = stop_card_monitor();
    // Not on the hotkey's thread: it keeps taking the second press meanwhile
    std::thread::spawn(move || {
        let text = stop_card::Text {
            brand: "Pyrovision",
            title: STOP_TITLE,
            body: STOP_BODY,
            keep: STOP_KEEP,
            end: STOP_END,
            closes_in: STOP_CLOSES,
            again_before: STOP_AGAIN,
            again_after: STOP_AGAIN_AFTER,
            keys: &["Ctrl", "Alt", "Shift", "Home"],
        };
        let answer = stop_card::show(text, monitor, STOP_CONFIRM);
        DIALOG_OPEN.store(false, std::sync::atomic::Ordering::SeqCst);
        // Either answer (or the time running out): the next press starts over
        *armed.lock().unwrap() = None;
        if answer == stop_card::Answer::End {
            stop();
        }
    });
}

/// Where the card goes: the engine's display with the foreground window on it, else the first
/// engine display, else the foreground window's monitor, else the primary one.
fn stop_card_monitor() -> RECT {
    let rect = |m: &Monitor| RECT {
        left: m.x,
        top: m.y,
        right: m.x + m.width as i32,
        bottom: m.y + m.height as i32,
    };
    let mons = list_monitors();
    let fg = unsafe { GetForegroundWindow() };
    let fg_gdi = (!fg.is_invalid()).then(|| window_fills_monitor(fg).0);
    let virt = mons.iter().filter(|m| m.is_virtual);
    if let Some(m) = virt
        .clone()
        .find(|m| fg_gdi.is_some() && m.engine_name == fg_gdi)
        .or_else(|| virt.clone().next())
    {
        return rect(m);
    }
    if let Some(m) = mons
        .iter()
        .find(|m| fg_gdi.is_some() && m.engine_name == fg_gdi)
    {
        return rect(m);
    }
    // SAFETY: plain monitor queries
    unsafe {
        let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hm, &mut info).as_bool() {
            return info.rcMonitor;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }
}

/// The "End the stream?" card is up.
static DIALOG_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A full-screen foreground window on the engine's display (exclusive D3D, or one covering
/// it).
fn game_in_front_on_tv() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    let (gdi, fills) = window_fills_monitor(fg);
    let on_tv = list_monitors()
        .iter()
        .any(|m| m.is_virtual && m.engine_name.as_deref() == Some(gdi.as_str()));
    let exclusive =
        unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN);
    on_tv && (fills || exclusive)
}

/// Close an open "End the stream?" card (as Keep streaming; the second press ends it).
fn close_stop_dialog() {
    stop_card::close();
}

/// Register the hotkey on a thread of its own (the registration belongs to that thread,
/// and its message loop takes the presses).
fn start_hotkey(
    spec: Arc<Mutex<ShortcutSpec>>,
    mem: Arc<Mutex<PointerMemory>>,
) -> std::result::Result<Hotkey, ShortcutState> {
    let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<u32, ShortcutState>>();
    let thread_spec = spec.clone();
    let join = std::thread::spawn(move || unsafe {
        let mut msg = MSG::default();
        // Make this thread's message queue before anyone posts to it
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        let keys = HOTKEY_KEYS.to_string();
        if let Err(e) = RegisterHotKey(
            None,
            HOTKEY_ID,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            u32::from(VK_HOME.0),
        ) {
            let state = if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                ShortcutState::Taken {
                    keys,
                    by: "another program".into(),
                }
            } else {
                ShortcutState::Failed {
                    keys,
                    reason: e.message(),
                }
            };
            let _ = tx.send(Err(state));
            return;
        }
        let _ = tx.send(Ok(GetCurrentThreadId()));
        let armed = Arc::new(Mutex::new(None));
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HOTKEY && msg.wParam.0 == HOTKEY_ID as usize {
                on_hotkey(&thread_spec, &mem, &armed);
            }
        }
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    });
    match rx.recv() {
        Ok(Ok(thread_id)) => Ok(Hotkey {
            thread_id,
            join,
            spec,
        }),
        Ok(Err(state)) => {
            let _ = join.join();
            Err(state)
        }
        Err(_) => Err(ShortcutState::Failed {
            keys: HOTKEY_KEYS.into(),
            reason: "the hotkey thread stopped".into(),
        }),
    }
}

/// A full-screen game in the foreground on a PC monitor (not the engine's display):
/// `SHQueryUserNotificationState` says D3D exclusive full screen or busy (a borderless
/// game under Windows 11's optimizations), and the foreground window covers its monitor.
fn foreground_fullscreen_game() -> Option<crate::model::FullscreenGame> {
    // SAFETY: plain queries
    let state = unsafe { SHQueryUserNotificationState() }.ok()?;
    let exclusive = state == QUNS_RUNNING_D3D_FULL_SCREEN;
    if !exclusive && state != QUNS_BUSY {
        return None;
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || fg == unsafe { GetShellWindow() } {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    if pid == std::process::id() {
        return None;
    }
    let (gdi, fills) = window_fills_monitor(fg);
    if !fills {
        return None;
    }
    let on_engine_display = list_monitors()
        .iter()
        .any(|m| m.is_virtual && m.engine_name.as_deref() == Some(gdi.as_str()));
    if on_engine_display {
        return None;
    }
    Some(crate::model::FullscreenGame {
        app: process_name(pid),
        exclusive,
        screens_turn_off: false,
    })
}

fn hwnd_of(window_id: &str) -> Result<HWND> {
    let hex = window_id
        .strip_prefix("win:0x")
        .ok_or_else(|| Error::not_found("Not a window id"))?;
    let v = usize::from_str_radix(hex, 16).map_err(|_| Error::not_found("Not a window id"))?;
    let h = HWND(v as *mut core::ffi::c_void);
    if unsafe { IsWindow(Some(h)).as_bool() } {
        Ok(h)
    } else {
        Err(Error::not_found("The window is gone"))
    }
}

fn window_monitor_gdi(h: HWND) -> String {
    unsafe {
        let hm = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut info.monitorInfo).as_bool() {
            from_wide(&info.szDevice)
        } else {
            String::new()
        }
    }
}

fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        if ok.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\')
            .next()
            .unwrap_or("")
            .trim_end_matches(".exe")
            .to_string()
    }
}

impl Outputs for Win32 {
    fn list(&self) -> Result<Vec<Monitor>> {
        Ok(self.monitors())
    }

    fn create_virtual(&self, _mode: Mode) -> Result<()> {
        // The engine makes the device's screen when its stream starts, at the device's own
        // mode; the Host only moves programs onto it.
        if self.virtual_ready() {
            return Ok(());
        }
        Err(Error::not_found(
            "The device's display appears when its stream starts. It needs Windows 11 and the \
             engine's display driver (see Health).",
        ))
    }

    /// Never: the engine's display helper owns its mode (and snapshots the layout), a
    /// registry-persisted mode change fights it, and a modeset under a running game can
    /// crash it (windows-new-features.md §4 g). A fixed size goes into the engine's config
    /// (`dd_manual_resolution`) instead.
    fn set_virtual_mode(&self, mode: Mode) -> Result<()> {
        Err(Error::conflict(
            "On Windows the engine sets the device's display mode, not Pyrovision Host.",
        )
        .with_detail(format_args!(
            "{} × {} · {} Hz not applied",
            mode.width, mode.height, mode.refresh
        )))
    }

    fn remove_virtual(&self) -> Result<()> {
        // The engine removes its own per-client display when the stream ends.
        Ok(())
    }

    fn virtual_ready(&self) -> bool {
        self.monitors().iter().any(|m| m.is_virtual)
    }

    fn engine_makes_virtual(&self) -> bool {
        true
    }
}

impl super::Windows for Win32 {
    fn list(&self) -> Result<Vec<Window>> {
        unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
            let v = &mut *(data.0 as *mut Vec<HWND>);
            v.push(h);
            BOOL(1)
        }
        let mut hwnds: Vec<HWND> = vec![];
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize));
        }
        let gdi = self.gdi_to_connector();
        let own = std::process::id();
        let mut out = vec![];
        for h in hwnds {
            unsafe {
                if !IsWindowVisible(h).as_bool() {
                    continue;
                }
                if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                    continue;
                }
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                if ex & WS_EX_TOOLWINDOW.0 != 0 {
                    continue;
                }
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(
                    h,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
                if cloaked != 0 {
                    continue;
                }
                let mut title = [0u16; 512];
                let n = GetWindowTextW(h, &mut title);
                let title = String::from_utf16_lossy(&title[..n.max(0) as usize]);
                if title.trim().is_empty() {
                    continue;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == own {
                    continue;
                }
                let app = process_name(pid);
                if OWN_APP_NAMES.iter().any(|n| app.eq_ignore_ascii_case(n)) {
                    continue;
                }
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let mon_gdi = window_monitor_gdi(h);
                let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
                let monitor = gdi.get(&mon_gdi).cloned().unwrap_or(mon_gdi);
                // The executable's name tidied ("Code.exe" -> "Code"); the file description
                // inside the exe would name it better, but needs the version-info API
                let app_name = crate::apps::prettify_class(&app);
                out.push(Window {
                    id: format!("win:0x{:x}", h.0 as usize),
                    title,
                    app,
                    app_name,
                    monitor,
                    workspace: String::new(),
                    pid,
                    fullscreen: style & WS_CAPTION.0 == 0,
                    x: r.left,
                    y: r.top,
                    width: (r.right - r.left).max(0) as u32,
                    height: (r.bottom - r.top).max(0) as u32,
                    capture_handle: String::new(),
                });
            }
        }
        Ok(out)
    }

    fn move_to_output(&self, window_id: &str, connector: &str) -> Result<()> {
        let h = hwnd_of(window_id)?;
        let r = self.rect_of(connector)?;
        let target_gdi = self
            .monitors()
            .into_iter()
            .find(|m| m.connector == connector)
            .and_then(|m| m.engine_name)
            .unwrap_or_default();
        if unsafe { IsIconic(h).as_bool() } {
            // Minimized: its saved spot may be on the target already, but it must show
            let _ = unsafe { ShowWindow(h, SW_RESTORE) };
        }
        let (gdi, fills) = window_fills_monitor(h);
        if gdi == target_gdi {
            // Already there (a program started from the TV opens on the engine's display
            // under the exclusive layout): nothing to do
            return Ok(());
        }
        if fills {
            // A full-screen game: SW_RESTORE would knock it out of exclusive full screen
            // (a device loss, W3); move it whole, at the target's size
            return unsafe {
                SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .map_err(|e| move_error("SetWindowPos", e));
        }
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
            let mut cur = RECT::default();
            let _ = GetWindowRect(h, &mut cur);
            let w = (cur.right - cur.left).min(r.right - r.left);
            let hgt = (cur.bottom - cur.top).min(r.bottom - r.top);
            SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                w,
                hgt,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(|e| move_error("SetWindowPos", e))
        }
    }

    /// Borderless fullscreen: drop the caption and frame, fill the monitor.
    /// Exclusive-fullscreen games ignore this; the UI falls back to the monitor.
    fn set_fullscreen(&self, window_id: &str, on: bool) -> Result<()> {
        let h = hwnd_of(window_id)?;
        let key = h.0 as isize;
        if on && window_fills_monitor(h).1 {
            // Already covers its monitor (an exclusive or borderless full-screen game):
            // leave its styles alone (W3)
            return Ok(());
        }
        unsafe {
            if on {
                let style = GetWindowLongPtrW(h, GWL_STYLE);
                self.styles.lock().unwrap().entry(key).or_insert(style);
                let borderless = style & !((WS_CAPTION.0 | WS_THICKFRAME.0) as isize);
                SetWindowLongPtrW(h, GWL_STYLE, borderless);
                let gdi = window_monitor_gdi(h);
                let rects = monitor_rects();
                let r = rects
                    .iter()
                    .find(|(g, _)| *g == gdi)
                    .map(|(_, r)| *r)
                    .ok_or_else(|| Error::not_found("No monitor for the window"))?;
                SetWindowPos(
                    h,
                    Some(HWND_TOP),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                )
                .map_err(|e| move_error("SetWindowPos", e))
            } else {
                if let Some(style) = self.styles.lock().unwrap().remove(&key) {
                    SetWindowLongPtrW(h, GWL_STYLE, style);
                }
                SetWindowPos(
                    h,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                )
                .map_err(|e| {
                    os_error(
                        "Windows didn't move the window. Try again.",
                        "SetWindowPos",
                        e,
                    )
                })
            }
        }
    }

    fn restore(&self, window_id: &str, placement: &Placement) -> Result<()> {
        let h = hwnd_of(window_id)?;
        self.set_fullscreen(window_id, false)?;
        unsafe {
            SetWindowPos(
                h,
                None,
                placement.x,
                placement.y,
                placement.width as i32,
                placement.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(|e| {
                os_error(
                    "Windows didn't move the window. Try again.",
                    "SetWindowPos",
                    e,
                )
            })
        }
    }

    fn close(&self, window_id: &str) -> Result<()> {
        let h = hwnd_of(window_id)?;
        // As the close button does: the app decides whether to close
        unsafe {
            PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).map_err(|e| {
                os_error(
                    "Windows didn't close the window. Try again.",
                    "PostMessageW",
                    e,
                )
            })
        }
    }

    fn focus_output(&self, connector: &str) -> Result<()> {
        focus_monitor(connector)
    }

    /// `SetForegroundWindow`. Windows grants it only under its foreground rules (among
    /// them: the Host is the foreground process or received the last input event, or the
    /// foreground lock time-out has expired); otherwise it returns zero and flashes the
    /// window's taskbar button, and that is an error here. The program that kept the
    /// foreground is not named (the log would record what the user was doing).
    /// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow
    fn focus_window(&self, window_id: &str) -> Result<()> {
        let h = hwnd_of(window_id)?;
        if unsafe { SetForegroundWindow(h).as_bool() } {
            Ok(())
        } else {
            Err(
                Error::conflict("Windows didn't let Pyrovision Host change the foreground window")
                    .with_detail("SetForegroundWindow refused"),
            )
        }
    }

    /// `SetCursorPos` to the monitor's centre, in physical pixels (per-monitor DPI aware).
    fn warp_cursor(&self, connector: &str) -> Result<()> {
        let c = center_of(&self.rect_of(connector)?);
        unsafe { SetCursorPos(c.x, c.y) }.map_err(|e| os_error(POINTER_SENTENCE, "SetCursorPos", e))
    }

    /// Ctrl+Alt+Shift+Home (`RegisterHotKey`, `MOD_NOREPEAT`) while a stream has the
    /// engine's display. Fixed keys for now (no picker in Settings yet).
    fn screen_shortcut(&self, spec: &ShortcutSpec) -> Result<ShortcutState> {
        let mut hk = self.hotkey.lock().unwrap();
        if let Some(h) = hk.as_ref() {
            *h.spec.lock().unwrap() = spec.clone();
            return Ok(ShortcutState::Active {
                keys: HOTKEY_KEYS.into(),
            });
        }
        // A new stream: nothing remembered from the last one
        *self.pointer.lock().unwrap() = PointerMemory::default();
        match start_hotkey(Arc::new(Mutex::new(spec.clone())), self.pointer.clone()) {
            Ok(h) => {
                *hk = Some(h);
                Ok(ShortcutState::Active {
                    keys: HOTKEY_KEYS.into(),
                })
            }
            Err(state) => Ok(state),
        }
    }

    fn remove_screen_shortcut(&self) -> Result<()> {
        let Some(h) = self.hotkey.lock().unwrap().take() else {
            return Ok(());
        };
        // SAFETY: a thread id this process started
        let _ = unsafe { PostThreadMessageW(h.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        let _ = h.join.join();
        close_stop_dialog();
        Ok(())
    }

    fn move_pointer(&self, to: PointerSide, desk: &str) -> Result<()> {
        move_pointer_to(&self.pointer, to, desk)
    }

    fn fullscreen_game(&self) -> Option<crate::model::FullscreenGame> {
        foreground_fullscreen_game()
    }

    fn foreground_fullscreen(&self) -> Option<(RunningProgram, bool)> {
        let state = unsafe { SHQueryUserNotificationState() }.ok()?;
        if state != QUNS_RUNNING_D3D_FULL_SCREEN && state != QUNS_BUSY {
            return None;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || fg == unsafe { GetShellWindow() } {
            return None;
        }
        let pid = window_pid(fg);
        let (gdi, fills) = window_fills_monitor(fg);
        if pid == std::process::id() || !fills {
            return None;
        }
        let on_tv = list_monitors()
            .iter()
            .any(|m| m.is_virtual && m.engine_name.as_deref() == Some(gdi.as_str()));
        Some((
            RunningProgram {
                pid,
                name: program_label(pid, fg),
                started: process_started(pid),
            },
            on_tv,
        ))
    }

    /// Every visible, uncloaked, non-tool top-level window (minimized ones too: an
    /// alt-tabbed game) whose process started after `since`; not Explorer, the Host or
    /// system processes.
    fn programs_started_since(&self, since: std::time::SystemTime) -> Result<Vec<RunningProgram>> {
        unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
            let v = &mut *(data.0 as *mut Vec<HWND>);
            v.push(h);
            BOOL(1)
        }
        let mut hwnds: Vec<HWND> = vec![];
        // SAFETY: the callback only pushes into the Vec passed through LPARAM
        unsafe {
            EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize)).map_err(|e| {
                os_error(
                    "Windows didn't list the open programs. Try again.",
                    "EnumWindows",
                    e,
                )
            })?;
        }
        let own = std::process::id();
        let mut out: Vec<RunningProgram> = vec![];
        for h in hwnds {
            if !is_listed_window(h) {
                continue;
            }
            let pid = window_pid(h);
            if pid <= 4 || pid == own || out.iter().any(|p| p.pid == pid) {
                continue;
            }
            let exe = process_name(pid);
            if exe.eq_ignore_ascii_case("explorer")
                || OWN_APP_NAMES.iter().any(|n| exe.eq_ignore_ascii_case(n))
            {
                continue;
            }
            // A start that can't be read (a protected game) counts as "since"; the
            // game-like test decides
            let started = process_started(pid);
            if started.is_none_or(|t| t > since) {
                out.push(RunningProgram {
                    pid,
                    name: program_label(pid, h),
                    started,
                });
            }
        }
        Ok(out)
    }

    /// The same process still runs: `GetExitCodeProcess` is `STILL_ACTIVE` and, when its
    /// start time was recorded, it still matches (a reused id is another process). One that
    /// can't be opened for another reason than "no such process" counts as running.
    fn still_running(&self, progs: &[RunningProgram]) -> Vec<RunningProgram> {
        progs
            .iter()
            .filter(|p| {
                pid_alive(p.pid)
                    && p.started
                        .is_none_or(|t| process_started(p.pid).is_none_or(|now| now == t))
            })
            .cloned()
            .collect()
    }

    /// `RunningAppID` ≠ 0 while Steam itself (`ActiveProcess\pid`) runs: a stale value
    /// after Steam crashed or quit doesn't count.
    fn steam_game(&self) -> Option<RunningProgram> {
        let app = reg_dword("Software\\Valve\\Steam", "RunningAppID")?;
        let pid = reg_dword("Software\\Valve\\Steam\\ActiveProcess", "pid")?;
        // The id must still be Steam's (a stale value can name a reused id)
        let steam = process_name(pid)
            .to_ascii_lowercase()
            .trim_end_matches(".exe")
            == "steam";
        (app != 0 && pid != 0 && steam && pid_alive(pid)).then(|| RunningProgram {
            pid,
            name: "A Steam game".into(),
            started: process_started(pid),
        })
    }

    /// Owner decision (2026-11-01): a window of the program fills the engine's display
    /// (full screen or borderless, a maximized WS_POPUP included), or it is busy on the
    /// GPU's 3D engine (PDH, > 5 % over about 1.5 s; skipped when PDH isn't available).
    /// Browsers, chat apps, players and shells (`NON_GAME_EXES`) never count, on either
    /// test: a browser in full screen fills the monitor like a game.
    fn game_like(&self, candidates: &[RunningProgram]) -> Vec<RunningProgram> {
        let candidates: Vec<RunningProgram> = candidates
            .iter()
            .filter(|c| !super::is_non_game_exe(&process_name(c.pid)))
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        let tv_gdi: Vec<String> = list_monitors()
            .into_iter()
            .filter(|m| m.is_virtual)
            .filter_map(|m| m.engine_name)
            .collect();
        unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
            let v = &mut *(data.0 as *mut Vec<HWND>);
            v.push(h);
            BOOL(1)
        }
        let mut hwnds: Vec<HWND> = vec![];
        // SAFETY: the callback only pushes into the Vec passed through LPARAM
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize));
        }
        let filling: Vec<u32> = hwnds
            .into_iter()
            .filter(|&h| is_listed_window(h) && !unsafe { IsIconic(h).as_bool() })
            .filter_map(|h| {
                let (gdi, fills) = window_fills_monitor(h);
                (fills && tv_gdi.contains(&gdi)).then(|| window_pid(h))
            })
            .collect();
        // The GPU sample takes 1.5 s: only for candidates no window settles
        let gpu = if candidates.iter().all(|c| filling.contains(&c.pid)) {
            None
        } else {
            gpu_3d_by_pid(std::time::Duration::from_millis(1500))
        };
        candidates
            .iter()
            .filter(|c| {
                filling.contains(&c.pid)
                    || gpu
                        .as_ref()
                        .is_some_and(|g| g.get(&c.pid).is_some_and(|u| *u > GPU_BUSY_PERCENT))
            })
            .cloned()
            .collect()
    }
}

/// Above this share of the GPU's 3D engine a process counts as a game.
const GPU_BUSY_PERCENT: f64 = 5.0;

/// The process is alive (exit code `STILL_ACTIVE`); access denied counts as alive.
fn pid_alive(pid: u32) -> bool {
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut code = 0u32;
                let ok = GetExitCodeProcess(h, &mut code).is_ok();
                let _ = CloseHandle(h);
                !ok || code == STILL_ACTIVE
            }
            Err(e) => e.code() == E_ACCESSDENIED,
        }
    }
}

/// A DWORD under HKEY_CURRENT_USER.
fn reg_dword(key: &str, value: &str) -> Option<u32> {
    let key = wide(key);
    let val = wide(value);
    let mut v = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the buffers outlive the call
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut v as *mut u32).cast()),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

/// A string value (REG_SZ or REG_EXPAND_SZ, not expanded) read through the registry API,
/// so a path with any characters comes through whole (`reg query`'s output is in the
/// console's code page). `None`: no such value.
fn reg_sz(hive: HKEY, key: &str, value: &str) -> Option<String> {
    let key = wide(key);
    let val = wide(value);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size = 0u32;
    // SAFETY: the buffers outlive the calls; the second gets the size the first asked for
    let r = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            flags,
            None,
            None,
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    r.is_ok().then(|| from_wide(&buf))
}

/// [`reg_sz`] as the one line of a `reg query /v` listing the parsers in `win_engine` read.
fn reg_listing(hive: HKEY, key: &str, value: &str) -> Option<String> {
    reg_sz(hive, key, value).map(|v| format!("    {value}    REG_SZ    {v}"))
}

/// Each process's use of the GPU's 3D engine, percent, averaged over `sample`, from PDH's
/// `\\GPU Engine(*engtype_3D)\\Utilization Percentage` (summed over its engines). `None`
/// when PDH or the counter isn't available.
fn gpu_3d_by_pid(sample: std::time::Duration) -> Option<HashMap<u32, f64>> {
    use ::windows::Win32::System::Performance::*;
    unsafe {
        let mut q = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
            return None;
        }
        let path = wide("\\GPU Engine(*engtype_3D)\\Utilization Percentage");
        let mut c = PDH_HCOUNTER::default();
        let mut read = || -> Option<HashMap<u32, f64>> {
            if PdhAddEnglishCounterW(q, PCWSTR(path.as_ptr()), 0, &mut c) != 0 {
                return None;
            }
            PdhCollectQueryData(q);
            std::thread::sleep(sample);
            if PdhCollectQueryData(q) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None)
                != PDH_MORE_DATA
            {
                return None;
            }
            // u64 words: the items need 8-byte alignment
            let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items))
                != 0
            {
                return None;
            }
            let mut out: HashMap<u32, f64> = HashMap::new();
            for i in 0..count as usize {
                let item = &*items.add(i);
                let Ok(name) = item.szName.to_string() else {
                    continue;
                };
                let Some(pid) = super::gpu_instance_pid(&name) else {
                    continue;
                };
                // 0 = PDH_CSTATUS_VALID_DATA, 1 = PDH_CSTATUS_NEW_DATA
                if item.FmtValue.CStatus <= 1 {
                    *out.entry(pid).or_default() += item.FmtValue.Anonymous.doubleValue;
                }
            }
            Some(out)
        };
        let r = read();
        PdhCloseQuery(q);
        r
    }
}

/// Starts the user's apps detached from the Host, with the Host's environment (nothing from
/// an AppImage exists on Windows, so it is passed through cleaned the same way).
struct WinLauncher;

impl Launcher for WinLauncher {
    fn spawn(&self, spec: &LaunchSpec) -> Result<()> {
        use std::process::Stdio;
        /// DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;
        let Some(program) = spec.argv.first() else {
            return Err(Error::bad_request("The command is empty"));
        };
        if command::is_env_assignment(program) {
            return Err(Error::bad_request(command::SETTING_FIRST));
        }
        let label = command::program_label(&spec.argv);
        let env = crate::launch::clean_env(std::env::vars(), &spec.env);
        // As on Linux, a program that isn't there gets its own sentence: the dirs `Command`
        // searches (the child's PATH, then the Host's folder, the system folders and last
        // the Host's own PATH, even when the app's environment sets its own)
        let mut dirs: Vec<std::path::PathBuf> = env
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .flat_map(|(_, v)| std::env::split_paths(v).collect::<Vec<_>>())
            .collect();
        if let Some(d) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Into::into))
        {
            dirs.push(d);
        }
        if let Some(root) = std::env::var_os("SystemRoot").map(std::path::PathBuf::from) {
            dirs.push(root.join("System32"));
            dirs.push(root);
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        if !crate::launch::found_on_windows(program, &dirs, crate::launch::exists_for_launch) {
            return Err(Error::not_found(command::not_found_sentence(&label)));
        }
        let mut cmd = Command::new(program);
        cmd.args(&spec.argv[1..])
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED);
        if let Some(dir) = &spec.working_dir {
            cmd.current_dir(dir);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::internal(format!("{label} didn't start.")).with_detail(e))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

// ---------------------------------------------------------------- thumbnails

/// Scale a region of `src` into a JPEG at most `max_w` wide.
unsafe fn grab(src: HDC, x: i32, y: i32, w: i32, h: i32, max_w: u32) -> Result<Vec<u8>> {
    if w <= 0 || h <= 0 {
        return Err(Error::not_found("Empty region"));
    }
    let scale = (max_w as f64 / w as f64).min(1.0);
    let tw = ((w as f64 * scale) as i32).max(1);
    let th = ((h as f64 * scale) as i32).max(1);
    let mem = CreateCompatibleDC(Some(src));
    let bmp = CreateCompatibleBitmap(src, tw, th);
    let old = SelectObject(mem, bmp.into());
    SetStretchBltMode(mem, HALFTONE);
    let ok = StretchBlt(mem, 0, 0, tw, th, Some(src), x, y, w, h, SRCCOPY).as_bool();
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: tw,
            biHeight: -th,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (tw * th * 4) as usize];
    let lines = GetDIBits(
        mem,
        bmp,
        0,
        th as u32,
        Some(bgra.as_mut_ptr().cast()),
        &mut bi,
        DIB_RGB_COLORS,
    );
    SelectObject(mem, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(mem);
    if !ok || lines == 0 {
        return Err(Error::not_found(NO_PREVIEW).with_detail("the capture returned no lines"));
    }
    let rgb: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75)
        .encode(&rgb, tw as u32, th as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| os_error(NO_PREVIEW, "JPEG", e))?;
    Ok(out)
}

impl Thumbnails for Win32 {
    fn output(&self, monitor: &Monitor, max_width: u32) -> Result<Vec<u8>> {
        unsafe {
            let screen = GetDC(None);
            let r = grab(
                screen,
                monitor.x,
                monitor.y,
                monitor.width as i32,
                monitor.height as i32,
                max_width,
            );
            ReleaseDC(None, screen);
            r
        }
    }

    /// Windows Graphics Capture would also see occluded GPU content; PrintWindow
    /// with PW_RENDERFULLCONTENT covers most apps for v1.
    fn window(&self, window: &Window, max_width: u32) -> Result<Vec<u8>> {
        let h = hwnd_of(&window.id)?;
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).map_err(|e| Error::not_found(e.to_string()))?;
            let (w, hh) = (r.right - r.left, r.bottom - r.top);
            if w <= 0 || hh <= 0 {
                return Err(Error::not_found("Window has no size"));
            }
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, hh);
            let old = SelectObject(mem, bmp.into());
            let printed = PrintWindow(h, mem, PRINT_WINDOW_FLAGS(2)).as_bool();
            let result = if printed {
                grab(mem, 0, 0, w, hh, max_width)
            } else {
                Err(Error::not_found(NO_PREVIEW).with_detail("PrintWindow refused"))
            };
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            result
        }
    }
}

// ---------------------------------------------------------------- power

/// The execution state belongs to a thread, so a dedicated thread holds it for
/// the length of the stream.
#[derive(Default)]
pub struct WinPower {
    hold: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl Power for WinPower {
    fn wake_displays(&self) -> Result<()> {
        // A zero-distance mouse move counts as input and wakes sleeping displays.
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_MOVE,
                    ..Default::default()
                },
            },
        };
        unsafe {
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
        Ok(())
    }

    fn begin_stream(&self) -> Result<()> {
        let mut hold = self.hold.lock().unwrap();
        if hold.is_some() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
            let _ = rx.recv();
            SetThreadExecutionState(ES_CONTINUOUS);
        });
        *hold = Some(tx);
        Ok(())
    }

    fn end_stream(&self) -> Result<()> {
        // Dropping the sender ends the thread, which clears the state.
        self.hold.lock().unwrap().take();
        Ok(())
    }
}

// ---------------------------------------------------------------- engine service

/// The real Windows under [`win_engine::WinEngine`], which finds and drives only our own
/// `PyrovisionEngine` service, never another host's (see `win_engine.rs`).
pub struct RealWin;

impl win_engine::WinSystem for RealWin {
    fn env(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn sc_query(&self, name: &str) -> Option<String> {
        run("sc", &["query", name]).ok()
    }

    fn sc_qc(&self, name: &str) -> Option<String> {
        run("sc", &["qc", name]).ok()
    }

    fn sc_query_state(&self, name: &str) -> win_engine::ScQuery {
        const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
        match system_command("sc").args(["query", name]).output() {
            Ok(o) if o.status.success() => {
                win_engine::ScQuery::Listing(String::from_utf8_lossy(&o.stdout).into_owned())
            }
            Ok(o) if o.status.code() == Some(ERROR_SERVICE_DOES_NOT_EXIST) => {
                win_engine::ScQuery::NotFound
            }
            _ => win_engine::ScQuery::Unreadable,
        }
    }

    fn root_device(&self, hardware_id: &str) -> win_engine::RootDevice {
        root_device(hardware_id)
    }

    fn driver_version(&self, hardware_id: &str) -> Option<String> {
        root_driver_version(hardware_id)
    }

    fn driver_recorded(&self, name: &str) -> bool {
        win_driver::DriverSystem::recorded(&RealDrivers, name)
    }

    fn driver_change_running(&self) -> bool {
        admins_mutex(win_driver::LOCKS[0])
    }

    fn install_dir(&self) -> Option<String> {
        win_driver::DriverSystem::install_dir(&RealDrivers)
    }

    fn is_file(&self, path: &str) -> bool {
        std::path::Path::new(path).is_file()
    }

    fn is_dir(&self, path: &str) -> bool {
        std::path::Path::new(path).is_dir()
    }

    fn read_file_tail(&self, path: &str, max: u64) -> Option<String> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_file(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn newest_file(&self, dir: &str, prefix: &str) -> Option<String> {
        let prefix = prefix.to_lowercase();
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .starts_with(&prefix)
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max_by_key(|(at, _)| *at)
            .map(|(_, path)| path.display().to_string())
    }

    fn file_names(&self, dir: &str) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn elevated(&self, verb: &admin::Verb) -> Result<()> {
        run_elevated(verb)
    }
}

/// The present root-enumerated device with `hardware_id`, from cfgmgr32; needs no elevation.
/// `Err`: the list can't be read.
fn root_node(hardware_id: &str) -> std::result::Result<Option<u32>, ()> {
    use ::windows::Win32::Devices::DeviceAndDriverInstallation::*;
    const FLAGS: u32 = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let filter = wide("ROOT");
    let filter = PCWSTR(filter.as_ptr());
    let mut len = 0u32;
    // SAFETY: a NUL-terminated filter and an out value
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter, FLAGS) } != CR_SUCCESS {
        return Err(());
    }
    let mut ids = vec![0u16; len as usize];
    // SAFETY: the same filter and a buffer of its stated length. A device added in between
    // makes the list too long for it: unreadable this once
    if unsafe { CM_Get_Device_ID_ListW(filter, &mut ids, FLAGS) } != CR_SUCCESS {
        return Err(());
    }
    for id in ids.split(|c| *c == 0).filter(|id| !id.is_empty()) {
        let id: Vec<u16> = id.iter().copied().chain([0]).collect();
        let mut node = 0u32;
        let mut hw = [0u16; 512];
        let mut size = std::mem::size_of_val(&hw) as u32;
        // SAFETY: a NUL-terminated id, and a buffer of its stated size in bytes
        let read = unsafe {
            CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
                == CR_SUCCESS
                && CM_Get_DevNode_Registry_PropertyW(
                    node,
                    CM_DRP_HARDWAREID,
                    None,
                    Some(hw.as_mut_ptr().cast()),
                    &mut size,
                    0,
                ) == CR_SUCCESS
        };
        let ours = read
            && hw
                .split(|c| *c == 0)
                .any(|h| String::from_utf16_lossy(h).eq_ignore_ascii_case(hardware_id));
        if ours {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

/// Whether the device of [`root_node`] is there and started.
fn root_device(hardware_id: &str) -> win_engine::RootDevice {
    use win_engine::RootDevice;
    let node = match root_node(hardware_id) {
        Ok(Some(node)) => node,
        Ok(None) => return RootDevice::NotFound,
        Err(()) => return RootDevice::Unreadable,
    };
    match node_status(node) {
        None => RootDevice::Unreadable,
        Some((true, _)) => RootDevice::Started,
        Some((false, _)) => RootDevice::NotStarted,
    }
}

/// Whether a device is started, and whether it is disabled; `None`: Windows didn't say.
fn node_status(node: u32) -> Option<(bool, bool)> {
    use ::windows::Win32::Devices::DeviceAndDriverInstallation::*;
    let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
    // SAFETY: a device node from cfgmgr32 and two out values
    let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) };
    let has_problem = status.0 & DN_HAS_PROBLEM.0 != 0;
    (r == CR_SUCCESS).then_some((
        status.0 & DN_STARTED.0 != 0,
        has_problem && problem == CM_PROB_DISABLED,
    ))
}

/// The version of the driver the device of [`root_node`] has.
fn root_driver_version(hardware_id: &str) -> Option<String> {
    use ::windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use ::windows::Win32::Devices::Properties::{
        DEVPKEY_Device_DriverVersion, DEVPROPTYPE, DEVPROP_TYPE_STRING,
    };
    let node = root_node(hardware_id).ok()??;
    let mut kind = DEVPROPTYPE(0);
    let mut text = [0u16; 64];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: a device node from cfgmgr32, and a buffer of its stated size in bytes
    let r = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_DriverVersion,
            &mut kind,
            Some(text.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    if r != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..len]))
}

// ---------------------------------------------------------------- drivers

/// The driver verbs' Windows, in the elevated copy.
struct RealDrivers;

/// The driver verbs' own log, in the folder only administrators can write or make links in
/// (`release_install`): an elevated copy has no console, and must not write where the user can.
const DRIVER_LOG: &str = "drivers.log";
const DRIVER_LOG_CAP: u64 = 256 * 1024;

/// Best effort: a log that can't be written stops no change.
fn driver_log(text: &str) {
    eprintln!("pyrovision --admin: {text}");
    let now = crate::util::utc_rfc3339(crate::util::now_unix());
    let written = crate::release_install::win::UpdatesParent::open(true).and_then(|dir| {
        let path = dir.path.join(DRIVER_LOG);
        crate::hostlog::append_capped(&path, DRIVER_LOG_CAP, &format!("{now} {text}\n"))
    });
    if let Err(e) = written {
        eprintln!("pyrovision --admin: {DRIVER_LOG}: {e}");
    }
}

/// A verb's own mutex (<https://learn.microsoft.com/en-us/windows/win32/secauthz/ace-strings>,
/// <https://learn.microsoft.com/en-us/windows/win32/secauthz/sid-strings>): the administrators own
/// it, they and SYSTEM may do anything (`GA`), and every signed-in user may see whose it is (`RC`)
/// but not take it.
const MUTEX_SDDL: &str = "O:BAD:P(A;;GA;;;BA)(A;;GA;;;SY)(A;;RC;;;AU)";

/// Whether a mutex called `name` is there that administrators own: a verb's or its guard's, there
/// only while one of them holds it. Any user can make one of the same name, which says nothing, nor
/// does one that can't be read.
fn admins_mutex(name: &str) -> bool {
    use ::windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL};
    use ::windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use ::windows::Win32::Security::{
        IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID,
    };
    use ::windows::Win32::Storage::FileSystem::READ_CONTROL;
    use ::windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
    let name = wide(name);
    let access = SYNCHRONIZATION_ACCESS_RIGHTS(READ_CONTROL.0);
    let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: a NUL-terminated name and out values; `owner` points into `sd`, which is freed after
    // its last use, and the handle is closed here
    unsafe {
        let Ok(mutex) = OpenMutexW(access, false, PCWSTR(name.as_ptr())) else {
            return false;
        };
        let read = GetSecurityInfo(
            mutex,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut sd),
        );
        let _ = CloseHandle(mutex);
        let admins = read == ERROR_SUCCESS
            && (IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
                || IsWellKnownSid(owner, WinLocalSystemSid).as_bool());
        if !sd.0.is_null() {
            LocalFree(Some(HLOCAL(sd.0)));
        }
        admins
    }
}

/// A named mutex this thread holds.
struct HeldMutex(::windows::Win32::Foundation::HANDLE);

impl Drop for HeldMutex {
    fn drop(&mut self) {
        // SAFETY: a mutex this thread took (the handle makes this type stay on it), closed once
        unsafe {
            let _ = ::windows::Win32::System::Threading::ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// `pnputil /enable-device` or `/disable-device` for `driver`'s device; whether Windows says it has
/// to restart for that.
fn set_device(driver: admin::Driver, verb: &str) -> bool {
    use ::windows::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_Device_IDW, CR_SUCCESS};
    let Ok(Some(node)) = root_node(win_engine::driver_device(driver)) else {
        return false;
    };
    let mut id = [0u16; 256];
    // SAFETY: a device node from cfgmgr32 and a buffer longer than the longest id
    if unsafe { CM_Get_Device_IDW(node, &mut id, 0) } != CR_SUCCESS {
        return false;
    }
    let id = from_wide(&id);
    let mut c = system_command("pnputil");
    c.args([&format!("/{verb}-device"), &id]);
    let run = run_within(c, win_driver::ENABLE_LIMIT);
    let (code, output) = (run.code, run.output.trim());
    driver_log(&format!("{verb} {id}: {code:?}\n{output}"));
    // ERROR_SUCCESS_REBOOT_REQUIRED, pnputil's too:
    // https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-return-values
    code == Some(admin::EXIT_RESTART_WINDOWS)
}

impl win_driver::DriverSystem for RealDrivers {
    type Lock = HeldMutex;
    type Guard = std::process::ChildStdin;

    /// Outside the driver script's job, so it outlives both. Only this process has the pipe's
    /// other end: Windows closes it when this process ends, however that happens.
    fn guard(&self) -> Option<Self::Guard> {
        use std::process::Stdio;
        let mut c = Command::new(std::env::current_exe().ok()?);
        clean(&mut c);
        c.args(admin::to_args(&admin::Verb::DriverGuard))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c.spawn().ok()?.stdin.take()
    }

    fn tell(&self, guard: &mut Self::Guard, what: u8) {
        use std::io::Write;
        if let Err(e) = guard.write_all(&[what]) {
            driver_log(&format!("the guard is gone: {e}"));
        }
    }

    fn other_host(&self) -> bool {
        win_engine::WinEngine { sys: RealWin }.other_host_works()
    }

    /// One that can't be opened counts as held. A verb that died leaves it abandoned, which is
    /// free: the next verb takes its own snapshot.
    fn lock(&self, name: &str) -> Option<HeldMutex> {
        use ::windows::Win32::Foundation::{LocalFree, HLOCAL, WAIT_ABANDONED, WAIT_OBJECT_0};
        use ::windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use ::windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use ::windows::Win32::System::Threading::{
            CreateMutexExW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
        };
        let ours = name == win_driver::LOCKS[0];
        let (name, sddl) = (wide(name), wide(MUTEX_SDDL));
        // SAFETY: NUL-terminated strings and an out value, freed once; the handle is closed here or
        // by HeldMutex
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            if ours {
                let sddl = PCWSTR(sddl.as_ptr());
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl,
                    SDDL_REVISION_1,
                    &mut sd,
                    None,
                )
                .ok()?;
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let attributes = ours.then_some(&raw const attributes);
            // Only the right to wait: Windows Installer's mutex may grant no more
            let access = SYNCHRONIZATION_SYNCHRONIZE.0;
            let mutex = CreateMutexExW(attributes, PCWSTR(name.as_ptr()), 0, access);
            if ours {
                LocalFree(Some(HLOCAL(sd.0)));
            }
            let mutex = mutex.ok()?;
            let wait = WaitForSingleObject(mutex, 0);
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                return Some(HeldMutex(mutex));
            }
            let _ = CloseHandle(mutex);
            None
        }
    }

    fn install_dir(&self) -> Option<String> {
        let exe = registered_host()?;
        Some(std::path::Path::new(&exe).parent()?.display().to_string())
    }

    fn entry(&self, path: &str) -> win_driver::Entry {
        use ::windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        use std::os::windows::fs::MetadataExt;
        use win_driver::Entry;
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 => Entry::Link,
            Ok(m) if m.is_dir() => Entry::Folder,
            Ok(m) if m.is_file() => Entry::File,
            _ => Entry::Missing,
        }
    }

    /// Asked of the installed engine itself: the environment (the user's own) can't name another
    /// control file here.
    fn stream(&self) -> win_driver::Stream {
        use win_driver::Stream;
        use win_engine::WinSystem as _;
        match RealWin.sc_query_state(win_engine::OWN_SERVICE) {
            win_engine::ScQuery::NotFound => return Stream::None,
            win_engine::ScQuery::Listing(l)
                if win_engine::sc_phase(&l).is_some_and(|(p, _)| p == ServicePhase::Stopped) =>
            {
                return Stream::None
            }
            _ => {}
        }
        match engine_session() {
            Some(s) if s.streaming() => Stream::Running,
            Some(_) => Stream::None,
            None => Stream::Unknown,
        }
    }

    fn script(&self, path: &str, args: &[&str]) -> win_driver::ScriptRun {
        let run = powershell_within(&command::script_file(path, args), win_driver::SCRIPT_LIMIT);
        let code = run.code.map_or("no exit code".into(), |c| c.to_string());
        let (args, output) = (args.join(" "), run.output.trim());
        driver_log(&format!("{path} {args}: {code}\n{output}"));
        run
    }

    fn remove_certificate(&self, thumbprint: &str) -> bool {
        let script = win_driver::remove_certificate_script(thumbprint);
        let script = command::elevated_script(&script);
        powershell_within(&script, win_driver::SERVICE_LIMIT).code == Some(0)
    }

    fn recorded(&self, name: &str) -> bool {
        reg_sz(HKEY_LOCAL_MACHINE, win_driver::RECORDS_KEY, name).as_deref() == Some("1")
    }

    fn record(&self, name: &str) -> bool {
        use ::windows::Win32::System::Registry::{
            RegCloseKey, RegFlushKey, RegOpenKeyExW, RegSetValueExW, KEY_QUERY_VALUE,
            KEY_SET_VALUE, REG_SZ,
        };
        let (key, name) = (wide(win_driver::RECORDS_KEY), wide(name));
        let one: Vec<u8> = wide("1").iter().flat_map(|c| c.to_le_bytes()).collect();
        let mut open = HKEY::default();
        // SAFETY: NUL-terminated names and an out value; the key is closed once
        unsafe {
            let access = KEY_QUERY_VALUE | KEY_SET_VALUE;
            // The snapshot has just made the key
            let opened = RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                None,
                access,
                &mut open,
            );
            if opened.is_err() {
                return false;
            }
            let set = RegSetValueExW(open, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&one));
            let kept = set.is_ok() && RegFlushKey(open).is_ok();
            let _ = RegCloseKey(open);
            kept
        }
    }

    fn forget(&self, name: &str) {
        use ::windows::Win32::System::Registry::RegDeleteKeyValueW;
        let (key, name) = (wide(win_driver::RECORDS_KEY), wide(name));
        // SAFETY: NUL-terminated names
        let _ = unsafe {
            RegDeleteKeyValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
            )
        };
    }

    fn disabled(&self, driver: admin::Driver) -> bool {
        let node = root_node(win_engine::driver_device(driver)).ok().flatten();
        node.and_then(node_status)
            .is_some_and(|(_, disabled)| disabled)
    }

    fn enable(&self, driver: admin::Driver) -> bool {
        set_device(driver, "enable")
    }

    fn disable(&self, driver: admin::Driver) -> bool {
        set_device(driver, "disable")
    }

    fn pause(&self) {
        std::thread::sleep(std::time::Duration::from_secs(3));
    }

    fn present_before(&self) -> Option<Vec<String>> {
        reg_multi_sz(
            HKEY_LOCAL_MACHINE,
            win_driver::RECORDS_KEY,
            win_driver::PRESENT_BEFORE,
        )
    }

    fn service_running(&self) -> bool {
        use win_engine::WinSystem as _;
        RealWin
            .sc_query(win_engine::OWN_SERVICE)
            .and_then(|l| win_engine::sc_phase(&l))
            .is_some_and(|(p, _)| matches!(p, ServicePhase::Active | ServicePhase::Starting))
    }

    fn service(&self, action: admin::ServiceAction) -> bool {
        let script = win_engine::service_script(action, win_engine::OWN_SERVICE);
        let script = command::elevated_script(&script);
        powershell_within(&script, win_driver::SERVICE_LIMIT).code == Some(0)
    }

    fn engine_answers(&self) -> bool {
        // An engine start checks its encoders first, which can take many seconds
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while engine_session().is_none() {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        true
    }
}

/// A REG_MULTI_SZ value's strings; `None` when it isn't there.
fn reg_multi_sz(hive: HKEY, key: &str, value: &str) -> Option<Vec<String>> {
    let (key, value) = (wide(key), wide(value));
    let mut buf = vec![0u16; 4096];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: NUL-terminated names and a buffer of its stated size in bytes
    let err = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_MULTI_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if err.is_err() {
        return None;
    }
    buf.truncate(size as usize / 2);
    Some(
        buf.split(|c| *c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}

/// The installed engine's session, asked from the elevated copy; `None`: no answer.
fn engine_session() -> Option<crate::engine::EngineSession> {
    let control = win_engine::WinEngine { sys: RealWin }.installed_control_file()?;
    let client = crate::engine::EngineClient::at(control).ok()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    rt.block_on(client.session()).ok()
}

// ---------------------------------------------------------------- firewall

/// Windows Defender Firewall through PowerShell's NetSecurity cmdlets (`win_firewall.rs`):
/// every profile, the engine's ports for `pyrovision-engine.exe`, the link port for this
/// program. Keeps the ports of the last check for the fix, which the elevated copy makes
/// again from its own check (`pyrovision --admin firewall`).
#[derive(Default)]
pub struct DefenderFirewall {
    /// The link port and the engine's base port the last check was for.
    ports: Mutex<Option<(u16, Option<u16>)>>,
}

/// The installed app's executable (this one when the install's Apps entry names its folder,
/// else `pyrovision.exe` in the folder it names, or this one when it runs from an install
/// folder); `None`: not installed (a build).
fn installed_host() -> Option<String> {
    let exe = std::env::current_exe().ok()?.display().to_string();
    let locations = vec![reg_listing(
        HKEY_LOCAL_MACHINE,
        win_engine::HOST_UNINSTALL_KEY,
        "InstallLocation",
    )];
    win_engine::installed_host_exe(&exe, &locations, |p| std::path::Path::new(p).is_file())
}

/// The installed app only as HKLM's Apps entry names it, with no other way in: for the elevated
/// runs (`elevatable_exe`, `admin_main`). [`installed_host`]'s fallback (a folder holding an
/// `uninstall.exe`) is anyone's to make.
fn registered_host() -> Option<String> {
    let listing = reg_listing(
        HKEY_LOCAL_MACHINE,
        win_engine::HOST_UNINSTALL_KEY,
        "InstallLocation",
    )?;
    let dir = win_engine::reg_install_location(&listing)?;
    let exe = format!(r"{dir}\{}", win_engine::HOST_EXE_NAME);
    std::path::Path::new(&exe).is_file().then_some(exe)
}

/// The DLL search for this process: System32 only, before anything loads a DLL by name, so a
/// DLL planted beside a copied `pyrovision.exe` is never loaded (the EXE's own imports are
/// covered at link time by `/DEPENDENTLOADFLAG:0x800`, `src-tauri/build.rs`). In the MSVC build,
/// the only one shipped, WebView2's loader is linked in statically and loads the runtime by full
/// path; the GNU build (type checks only) imports `WebView2Loader.dll` and can't be built for
/// release.
pub fn harden_dll_search() {
    use ::windows::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: a constant argument
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// The program the link port's rule is for: the installed Host when there is one, else
/// this one (a build run from its folder, with nothing installed).
fn host_exe_for_rules() -> Option<String> {
    installed_host().or_else(|| Some(std::env::current_exe().ok()?.display().to_string()))
}

fn engine_exe_for_rules() -> Option<String> {
    let e = win_engine::WinEngine { sys: RealWin };
    e.service().and_then(|s| e.engine_exe(&s))
}

/// PowerShell's arguments for `script`: encoded, so no quoting is in the way.
/// Errors come as text: as XML, PowerShell's default for an encoded script, nothing here could read
/// them.
fn powershell_args(script: &str) -> [String; 8] {
    [
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-OutputFormat".into(),
        "Text".into(),
        "-EncodedCommand".into(),
        command::powershell_encoded(&command::clean_powershell(script)),
    ]
}

/// Run a PowerShell script and return what it printed.
fn powershell(script: &str) -> Result<String> {
    run_args("powershell", &powershell_args(script).map(CmdArg::plain))
}

impl Firewall for DefenderFirewall {
    fn check(&self, rules: &[PortRule], engine_port: Option<u16>) -> FirewallReport {
        let link = rules
            .iter()
            .find(|r| r.proto == Proto::Tcp && !ENGINE_TCP_PORTS.contains(&r.from))
            .map_or(admin::DEFAULT_LINK_PORT, |r| r.from);
        *self.ports.lock().unwrap() = Some((link, engine_port));
        let host = host_exe_for_rules();
        let engine = engine_exe_for_rules();
        let wants = win_firewall::wanted(
            rules,
            engine.as_deref(),
            host.as_deref(),
            engine_port.unwrap_or(win_firewall::DEFAULT_BASE_PORT),
        );
        let exes: Vec<&str> = [host.as_deref(), engine.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let state = powershell(&win_firewall::check_script(&exes)).unwrap_or_default();
        if engine_port.is_some() {
            win_firewall::evaluate(&wants, &state).report
        } else {
            win_firewall::evaluate_port_unknown(&wants, &state).report
        }
    }

    /// The fix the check showed (`fix_command`), made by the elevated copy from its own
    /// check for the same ports: the rules that were missing or wrong, each recreated whole.
    /// Nothing is passed to it but the two port numbers.
    fn fix(&self, report: &FirewallReport) -> Result<()> {
        if report
            .fix_command
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Ok(());
        }
        let (link_port, engine_port) = self
            .ports
            .lock()
            .unwrap()
            .unwrap_or((admin::DEFAULT_LINK_PORT, None));
        run_elevated(&admin::Verb::Firewall {
            link_port,
            engine_port: engine_port.unwrap_or(admin::DEFAULT_ENGINE_PORT),
        })
    }

    /// The programs the rules are for: the engine's (its service) and the Host's.
    fn inputs(&self) -> String {
        format!("{:?} {:?}", engine_exe_for_rules(), host_exe_for_rules())
    }
}

// ---------------------------------------------------------------- autostart

/// Start at login: a logon task for this account, else the Run value. The task is read
/// through PowerShell (slow): only at `refresh` (Health), `set_enabled` and `repair`, kept
/// for `enabled`, which the window and the tray ask on every status change.
#[derive(Default)]
pub struct TaskAutostart {
    /// The logon task as last read; `None`: not read yet.
    task: Mutex<Option<win_engine::LoginTask>>,
}

const TASK: &str = win_engine::LOGIN_TASK;
const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// [`RUN_KEY`] under HKCU, for the registry API.
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The logon task as this account sees it ([`win_engine::login_task`]); a query that fails
/// reads as no task.
fn login_task() -> win_engine::LoginTask {
    powershell(&win_engine::login_task_query_script())
        .map(|out| win_engine::login_task(&out))
        .unwrap_or(win_engine::LoginTask::None)
}

/// (Re)create this account's logon task for `exe` (settings that never stop it).
fn make_login_task(exe: &str) -> Result<()> {
    powershell(&win_engine::login_task_create_script(exe)).map(|_| ())
}

/// Remove the Run value when it is there (`reg delete` fails on one that isn't: already off).
fn delete_run_value() -> Result<()> {
    if reg_sz(HKEY_CURRENT_USER, RUN_SUBKEY, TASK).is_none() {
        return Ok(());
    }
    run("reg", &["delete", RUN_KEY, "/v", TASK, "/f"]).map(|_| ())
}

/// This account's entries as [`win_engine::turn_off_login_entries`] reads and removes them.
struct WinLoginEntries<'a>(&'a TaskAutostart);

impl win_engine::LoginEntries for WinLoginEntries<'_> {
    fn task(&mut self) -> win_engine::LoginTask {
        self.0.read_task()
    }
    fn remove_task(&mut self) -> win_engine::TaskRemoval {
        match powershell(&win_engine::login_task_delete_script()) {
            Ok(out) => win_engine::login_task_removal(&out),
            Err(e) => win_engine::TaskRemoval::Failed(e.to_string()),
        }
    }
    fn run_value(&mut self) -> bool {
        reg_sz(HKEY_CURRENT_USER, RUN_SUBKEY, TASK).is_some()
    }
    fn remove_run_value(&mut self) -> std::result::Result<(), String> {
        delete_run_value().map_err(|e| e.to_string())
    }
}

impl TaskAutostart {
    /// Read the task again and keep it.
    fn read_task(&self) -> win_engine::LoginTask {
        let t = login_task();
        *self.task.lock().unwrap() = Some(t.clone());
        t
    }
}

impl Autostart for TaskAutostart {
    /// This account's logon task (as last read) or Run value (the registry, cheap).
    /// Another account's task isn't this one's.
    fn enabled(&self) -> Result<bool> {
        let task = matches!(
            *self.task.lock().unwrap(),
            Some(win_engine::LoginTask::Mine { .. })
        );
        Ok(task || reg_sz(HKEY_CURRENT_USER, RUN_SUBKEY, TASK).is_some())
    }

    fn refresh(&self) {
        self.read_task();
    }

    fn set_enabled(&self, on: bool) -> Result<()> {
        if !on {
            // Every result checked (VM 0029 #2): a task an elevated installer made can't be
            // removed by this account, and then Start at login is still on, said as such
            let off = win_engine::turn_off_login_entries(&mut WinLoginEntries(self));
            self.read_task();
            return off.map_err(|still| {
                let e = Error::conflict(still.message);
                match still.detail {
                    Some(d) => e.with_detail(d),
                    None => e,
                }
            });
        }
        let current = std::env::current_exe()
            .map_err(|e| Error::internal(e.to_string()))?
            .display()
            .to_string();
        // Only the installed Host starts at login (also when a build turns it on), never a
        // build folder's copy
        let Some(exe) = installed_host() else {
            return Err(Error::bad_request(format!(
                "Start at login needs the installed Pyrovision Host. This copy runs from \
                 {current}."
            )));
        };
        // A logon task (unless another account has the name), and then no Run value: two
        // entries would start two copies, and the second shows the window. Else the Run key.
        if self.read_task() != win_engine::LoginTask::Others
            && make_login_task(&exe).is_ok()
            && self.read_task().starts(&exe)
        {
            // The task starts it now: a Run value left would start a second copy
            return delete_run_value();
        }
        let tr = win_engine::host_run_value(&exe);
        run(
            "reg",
            &["add", RUN_KEY, "/v", TASK, "/t", "REG_SZ", "/d", &tr, "/f"],
        )
        .map(|_| ())
    }

    /// Start at login and an older install, as this user (the installer runs elevated, maybe
    /// as another account, see hooks.nsh): an older per-user install left beside the
    /// installed Host is uninstalled (its data kept); this account's logon task starts the
    /// installed Host with settings that never stop it, and then the Run value goes (one
    /// entry, one copy at login); else the Run value starts the installed Host. Another
    /// account's task is left alone, quietly.
    fn repair(&self) -> Result<bool> {
        let Some(exe) = installed_host() else {
            self.read_task();
            return Ok(false);
        };
        let mut changed = remove_user_install(&exe);
        let mut task = self.read_task();
        if task.needs_remaking(&exe) {
            make_login_task(&exe)?;
            task = self.read_task();
            changed = true;
        }
        if task.starts(&exe) {
            if reg_sz(HKEY_CURRENT_USER, RUN_SUBKEY, TASK).is_some() {
                delete_run_value()?;
                changed = true;
            }
        } else if let Some(listing) = reg_listing(HKEY_CURRENT_USER, RUN_SUBKEY, TASK) {
            if let Some(value) = win_engine::run_value_repair(&listing, &exe) {
                run(
                    "reg",
                    &[
                        "add", RUN_KEY, "/v", TASK, "/t", "REG_SZ", "/d", &value, "/f",
                    ],
                )?;
                changed = true;
            }
        }
        Ok(changed)
    }
}

/// An older per-user install (0.1.1 and before) of this user, left beside the installed
/// Host `installed` ([`win_engine::leftover_user_install`]): its own uninstaller runs
/// silently and in place (`_?=`, so this waits; no "delete the application data", so the
/// data stays), and only when it worked (exit code 0, its program gone) are its
/// uninstall.exe and folder removed. It takes the Run value with it: written again for the
/// installed Host. Logged either way; true when it was removed.
fn remove_user_install(installed: &str) -> bool {
    let value = |name: &str| {
        reg_sz(
            HKEY_CURRENT_USER,
            win_engine::LEGACY_HOST_UNINSTALL_KEY,
            name,
        )
    };
    let Ok(lad) = std::env::var("LOCALAPPDATA") else {
        return false;
    };
    let Some(dir) = win_engine::leftover_user_install(
        value("UninstallString").as_deref(),
        value("InstallLocation").as_deref(),
        &lad,
        installed,
    ) else {
        return false;
    };
    let start_at_login = reg_sz(HKEY_CURRENT_USER, RUN_SUBKEY, TASK).is_some();
    let uninstaller = format!(r"{dir}\uninstall.exe");
    let status = Command::new(&uninstaller)
        .arg("/S")
        // `_?=` must stand bare, last, unquoted even with spaces (NSIS reads the rest)
        .raw_arg(format!("_?={dir}"))
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let program = std::path::Path::new(&dir).join(win_engine::LEGACY_HOST_EXE_NAME);
    match status {
        Ok(s) if s.success() && !program.exists() => {
            let _ = std::fs::remove_file(&uninstaller);
            let _ = std::fs::remove_dir(&dir);
            if start_at_login {
                let tr = win_engine::host_run_value(installed);
                let _ = run(
                    "reg",
                    &["add", RUN_KEY, "/v", TASK, "/t", "REG_SZ", "/d", &tr, "/f"],
                );
            }
            crate::hlog!("pyrovision: removed the older per-user Pyrovision Host in {dir}");
            true
        }
        other => {
            crate::hlog!(
                "pyrovision: the older per-user Pyrovision Host in {dir} stays: its uninstaller \
                 returned {other:?}"
            );
            false
        }
    }
}

/// Mixed into the link identity key's DPAPI seal: another program of the same user that
/// unseals blobs blindly doesn't get this one without naming it.
const DPAPI_ENTROPY: &[u8] = b"pyrovision link identity v1";

/// Seal `plain` for the signed-in user (DPAPI, user scope): the link identity key file.
pub fn dpapi_protect(plain: &[u8]) -> std::io::Result<Vec<u8>> {
    dpapi(plain, true)
}

/// Open what [`dpapi_protect`] sealed; fails for another user, or on a changed blob.
pub fn dpapi_unprotect(sealed: &[u8]) -> std::io::Result<Vec<u8>> {
    dpapi(sealed, false)
}

fn dpapi(data: &[u8], protect: bool) -> std::io::Result<Vec<u8>> {
    use ::windows::Win32::Foundation::{LocalFree, HLOCAL};
    use ::windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let len = |n: usize| u32::try_from(n).map_err(std::io::Error::other);
    let input = CRYPT_INTEGER_BLOB {
        cbData: len(data.len())?,
        pbData: data.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: len(DPAPI_ENTROPY.len())?,
        pbData: DPAPI_ENTROPY.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: both input blobs point at live slices DPAPI only reads; `out` is LocalAlloc'd
    // by the call and freed below after the copy
    unsafe {
        if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
        .map_err(std::io::Error::other)?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_and_what_it_started_end_at_the_limit() {
        use std::time::{Duration, Instant};
        let r = powershell_within("Write-Output here; exit 10", Duration::from_secs(60));
        assert_eq!(r.code, Some(10));
        assert!(r.output.contains("here"), "{}", r.output);
        // The ping holds the script's output open: it has to end for this to return
        let start = Instant::now();
        let r = powershell_within("ping -n 120 127.0.0.1", Duration::from_secs(5));
        assert_eq!(r.code, None);
        assert!(start.elapsed() < Duration::from_secs(60), "{}", r.output);
    }

    #[test]
    fn a_scripts_error_is_text() {
        let limit = std::time::Duration::from_secs(60);
        let r = powershell_within("Write-Error 'failed with exit code 5'; exit 3", limit);
        assert_eq!(r.code, Some(3));
        assert!(
            r.output.contains("failed") && !r.output.contains("CLIXML"),
            "{}",
            r.output
        );
    }

    #[test]
    fn only_an_administrators_mutex_is_a_driver_change() {
        use ::windows::Win32::System::Threading::CreateMutexW;
        use win_driver::DriverSystem as _;
        assert!(!admins_mutex("PyrovisionTestNone"));
        let real = win_driver::LOCKS[0];
        if elevated() {
            let held = RealDrivers.lock(real).unwrap();
            assert!(admins_mutex(real));
            drop(held);
            assert!(!admins_mutex(real));
        } else {
            let name = wide("PyrovisionTestMutex");
            // SAFETY: a NUL-terminated name; the handle is closed below
            let mutex = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.unwrap();
            assert!(!admins_mutex("PyrovisionTestMutex"));
            let _ = unsafe { CloseHandle(mutex) };
        }
    }

    #[test]
    fn decodes_edid_identity() {
        // "GSM" = 00111 10011 01101 stored big-endian as 0x1E6D.
        assert_eq!(pnp_id(0x6D1E), "GSM");
        let mut edid = vec![0u8; 128];
        edid[72..77].copy_from_slice(&[0, 0, 0, 0xFF, 0]);
        edid[77..90].copy_from_slice(b"521MXQPR8846\n");
        assert_eq!(edid_serial(&edid), "521MXQPR8846");
        let mut num = vec![0u8; 128];
        num[12..16].copy_from_slice(&1234u32.to_le_bytes());
        assert_eq!(edid_serial(&num), "1234");
    }
}
