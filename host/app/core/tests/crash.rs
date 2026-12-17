//! Crash capture: the panic hook writes a crash file with the panic, a backtrace and the
//! build identity, and keeps the newest ones. Its own test binary, since the hook is
//! process-wide.

use pyrovision_host_core::crash::{self, crash_dir, list_crashes, write_crash, KEEP};
use std::path::PathBuf;

fn temp_state(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-crash-{name}-{}",
        pyrovision_host_core::store::random_uuid()
    ))
}

#[test]
fn a_panic_writes_a_crash_file_and_the_old_hook_still_runs() {
    let state = temp_state("hook");
    crash::install_panic_hook(state.clone());
    let r = std::thread::Builder::new()
        .name("pv-test-worker".into())
        .spawn(|| panic!("the test panics on purpose: {}", 42))
        .unwrap()
        .join();
    assert!(r.is_err());
    let files = list_crashes(&crash_dir(&state));
    assert_eq!(files.len(), 1, "{files:?}");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.starts_with(&format!(
        "Pyrovision Host {} ({}) panicked\n",
        pyrovision_host_core::VERSION,
        pyrovision_host_core::COMMIT
    )));
    assert!(text.contains("thread: pv-test-worker\n"), "{text}");
    assert!(
        text.contains("message: the test panics on purpose: 42\n"),
        "{text}"
    );
    // `tests\crash.rs` on Windows
    assert!(
        text.replace('\\', "/").contains("tests/crash.rs:"),
        "{text}"
    );
    assert!(text.contains("\nbacktrace:\n"));
    assert!(text.contains(&format!("pid: {}\n", std::process::id())));
    // A &str payload too
    let _ = std::thread::spawn(|| panic!("plain")).join();
    let files = list_crashes(&crash_dir(&state));
    assert_eq!(files.len(), 2);
    let all: String = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    assert!(all.contains("message: plain\n"));
    // A cascade: at most PER_RUN files from this run, so the first is never rotated out
    for i in 0..10 {
        let _ = std::thread::spawn(move || panic!("cascade {i}")).join();
    }
    let files = list_crashes(&crash_dir(&state));
    assert_eq!(files.len(), crash::PER_RUN as usize);
    assert!(std::fs::read_to_string(&files[0])
        .unwrap()
        .contains("message: the test panics on purpose: 42\n"));
}

#[test]
fn keeps_the_newest_crash_files() {
    let dir = crash_dir(&temp_state("keep"));
    for t in 0..(KEEP as u64 + 5) {
        write_crash(&dir, 1_700_000_000 + t, &format!("crash {t}\n")).unwrap();
    }
    let files = list_crashes(&dir);
    assert_eq!(files.len(), KEEP);
    // The oldest five went
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "crash 5\n");
    assert_eq!(
        std::fs::read_to_string(files.last().unwrap()).unwrap(),
        format!("crash {}\n", KEEP + 4)
    );
    // Names sort by time even across a digit count change
    assert!(files[0]
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("crash-001700000005-"));
    // This user's only
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in &files {
            let mode = std::fs::metadata(f).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{}", f.display());
        }
    }
}

#[test]
fn the_commit_is_known_in_a_git_build() {
    // core/build.rs: PYROVISION_COMMIT when set at build, else git's short commit; only
    // a build outside git says "unknown"
    let c = pyrovision_host_core::COMMIT;
    if let Some(set) = option_env!("PYROVISION_COMMIT").filter(|v| !v.trim().is_empty()) {
        assert_eq!(c, set);
        return;
    }
    let git = std::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output();
    match git {
        Ok(out) if out.status.success() => {
            let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
            assert_eq!(c, head, "built from {c}, the checkout is at {head}");
            assert!(c.chars().all(|ch| ch.is_ascii_hexdigit()), "{c}");
        }
        // Not a git checkout (a source tarball) or no git at all
        _ => assert_eq!(c, "unknown"),
    }
}
