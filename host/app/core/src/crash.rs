//! Crash capture: a panic hook that writes the panic, a backtrace and the build identity
//! to `<state dir>/crash/`.
//! Nothing is sent anywhere; `pyrovision-host --diagnostics` collects the files.
//!
//! Release builds are stripped (`strip = true` in the workspace), so their backtraces
//! hold addresses rather than function names.
//!
//! A panic raised while a panic hook runs aborts the process at once, before any
//! `catch_unwind` could act, so nothing can guard the hook's body: it is kept free of
//! panics instead (no `unwrap`, no indexing, every write's error ignored, no
//! `thread::current()`, which panics once the thread's locals are gone).

use crate::util::{now_unix, utc_rfc3339};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// How many crash files are kept; older ones are removed when a new one is written.
pub const KEEP: usize = 20;
/// At most this many crash files per run: a cascade of panics can't rotate out the
/// first, most telling one (and the files of earlier runs).
pub const PER_RUN: u32 = 5;

/// The crash files' folder's name, in the state directory.
pub const CRASH_DIR: &str = "crash";

/// The crash files' directory under the state directory.
pub fn crash_dir(state_dir: &Path) -> PathBuf {
    state_dir.join(CRASH_DIR)
}

/// Write each panic to a file in `crash_dir(state_dir)` ([`PER_RUN`] at most), then run
/// the hook that was in place (the default one prints to stderr). Call once, first thing
/// in `main`.
pub fn install_panic_hook(state_dir: PathBuf) {
    /// Crash files this run's hook wrote.
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    #[cfg(windows)]
    win_thread::remember_main();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Nothing in here may panic (see the module notes)
        use std::io::Write;
        let mut err = std::io::stderr();
        if WRITTEN.fetch_add(1, Ordering::Relaxed) >= PER_RUN {
            let _ = writeln!(
                err,
                "pyrovision: {PER_RUN} crash reports already written this run; not another"
            );
            previous(info);
            return;
        }
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(not a string)".into());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let report = crash_report(now_unix(), &thread_name(), &message, &location, &backtrace);
        match write_crash(&crash_dir(&state_dir), now_unix(), &report) {
            Ok(path) => {
                let _ = writeln!(err, "pyrovision: crash report in {}", path.display());
            }
            Err(e) => {
                let _ = writeln!(err, "pyrovision: can't write the crash report: {e}");
            }
        }
        previous(info);
    }));
}

/// The panicking thread's name without `thread::current()` (see the module notes), from
/// what the OS keeps: Linux in `/proc/thread-self/comm` (15 characters), Windows as the
/// thread's description, which std sets for a named thread (the main thread has none: it
/// is known by its id, kept by [`install_panic_hook`]). Elsewhere it isn't recorded.
fn thread_name() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(name) = std::fs::read_to_string("/proc/thread-self/comm") {
        return name.trim().to_string();
    }
    #[cfg(windows)]
    if let Some(name) = win_thread::name() {
        return name;
    }
    "(not recorded)".to_string()
}

#[cfg(windows)]
mod win_thread {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::System::Threading::{
        GetCurrentThread, GetCurrentThreadId, GetThreadDescription,
    };

    /// The id of the thread that installed the hook: `main` (0: not known).
    pub static MAIN: AtomicU32 = AtomicU32::new(0);

    pub fn remember_main() {
        MAIN.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    }

    pub fn name() -> Option<String> {
        // SAFETY: the pseudo handle of this thread; the description is a LocalAlloc'd
        // string this frees.
        unsafe {
            if let Ok(p) = GetThreadDescription(GetCurrentThread()) {
                let name = p.to_string().unwrap_or_default();
                let _ = LocalFree(Some(HLOCAL(p.0.cast())));
                if !name.is_empty() {
                    return Some(name);
                }
            }
            let id = GetCurrentThreadId();
            (id != 0 && id == MAIN.load(Ordering::Relaxed)).then(|| "main".to_string())
        }
    }
}

/// The text of a crash file.
pub fn crash_report(
    unix: u64,
    thread: &str,
    message: &str,
    location: &str,
    backtrace: &str,
) -> String {
    format!(
        "Pyrovision Host {} ({}) panicked\n\
         time: {}\n\
         os: {} {}\n\
         pid: {}\n\
         thread: {thread}\n\
         at: {location}\n\
         message: {message}\n\
         \n\
         backtrace:\n{backtrace}\n",
        crate::VERSION,
        crate::COMMIT,
        utc_rfc3339(unix),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::process::id(),
    )
}

/// Write `report` as `crash-<unix seconds>-<pid>-<n>.txt` in `dir` (created when missing)
/// and keep the newest [`KEEP`] crash files. Returns the new file's path.
pub fn write_crash(dir: &Path, unix: u64, report: &str) -> std::io::Result<PathBuf> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    std::fs::create_dir_all(dir)?;
    // Zero-padded, so the names sort by time; the count keeps two panics of one second apart
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!(
        "crash-{unix:012}-{}-{n:04}.txt",
        std::process::id()
    ));
    // This user's only (the report carries the panic's message and the build)
    {
        use std::io::Write;
        crate::session_log::owner_only(std::fs::OpenOptions::new().write(true).create_new(true))
            .open(&path)?
            .write_all(report.as_bytes())?;
    }
    let mut old = list_crashes(dir);
    if old.len() > KEEP {
        old.truncate(old.len() - KEEP);
        for p in old {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(path)
}

/// The crash files in `dir`, oldest first.
pub fn list_crashes(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        })
        .collect();
    files.sort();
    files
}
