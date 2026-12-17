//! The Host's own log lines ([`hlog!`](crate::hlog)). Every line goes to stderr: on Linux
//! that is the journal (`journalctl --user`), which the report's `host.log` reads. Where
//! there is no journal (Windows, where the release build has no console either), the app
//! also calls [`install_file`] once, and each line is appended to a capped file in the
//! Host's state folder (`%LOCALAPPDATA%\Pyrovision\host.log`): at [`CAP`] bytes it moves to
//! `host.log.1` (the one old file kept) and a new one starts. [`read_file`] gives both to
//! the report, which redacts it like every other log.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// A log file grows to about this many bytes before it is rotated.
pub const CAP: u64 = 2 * 1024 * 1024;

/// The log file's name in the state folder.
pub const FILE: &str = "host.log";

static FILE_LOG: OnceLock<Mutex<PathBuf>> = OnceLock::new();

/// One log line: stderr, and the log file when one is installed.
#[macro_export]
macro_rules! hlog {
    ($($arg:tt)*) => {
        $crate::hostlog::line(&format!($($arg)*))
    };
}

/// Write one line (see [`hlog!`](crate::hlog)). Never panics; a file that can't be written
/// is skipped (stderr still has the line).
pub fn line(text: &str) {
    eprintln!("{text}");
    if let Some(m) = FILE_LOG.get() {
        if let Ok(path) = m.lock() {
            let stamped = format!(
                "{} {text}\n",
                crate::util::utc_rfc3339(crate::util::now_unix())
            );
            let _ = append_capped(&path, CAP, &stamped);
        }
    }
}

/// From now on, also append the lines to `path` (once; later calls are ignored).
pub fn install_file(path: PathBuf) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = FILE_LOG.set(Mutex::new(path));
}

/// The log file's text, the old file first. With no file installed in this process (the
/// `--diagnostics` command line, which exits before the app installs it) it reads the
/// running app's file in the state folder, without writing anything. `None` when there is
/// no log file.
pub fn read_file() -> Option<String> {
    read_from(FILE_LOG.get(), &crate::store::state_dir().join(FILE))
}

/// [`read_file`] with its two inputs: the installed file, else `fallback` as it is.
fn read_from(installed: Option<&Mutex<PathBuf>>, fallback: &Path) -> Option<String> {
    match installed {
        // Held while both files are read, so a rotation can't happen between them
        Some(m) => {
            let path = m.lock().ok()?;
            Some(read_rotated(&path))
        }
        None => read_existing(fallback),
    }
}

/// [`read_rotated`] when either file is there, else `None`.
pub fn read_existing(path: &Path) -> Option<String> {
    (path.exists() || rotated(path).exists()).then(|| read_rotated(path))
}

/// `path.1`'s text then `path`'s (each may be missing).
pub fn read_rotated(path: &Path) -> String {
    let old = std::fs::read_to_string(rotated(path)).unwrap_or_default();
    let new = std::fs::read_to_string(path).unwrap_or_default();
    old + &new
}

fn rotated(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".1");
    PathBuf::from(s)
}

/// Append `text` to `path`; when that would take it past `cap`, `path` first replaces
/// `path.1` and a new file starts. So the two files hold at most about `2 × cap`. A rename
/// that fails (the file held open elsewhere) drops nothing at first: the line still goes
/// into `path`, and `path.1` stays as it was (`rename` replaces it on Linux and Windows
/// alike, so it is never removed first). Once `path` would pass `2 × cap` that way, lines
/// are dropped (stderr still has them) rather than let it grow without bound: one
/// [`DROPPING`] line says so, on a line of its own, and from then on (the file ends with
/// it) every line is dropped until a rotation works, so the file holds at most about
/// `2 × cap` plus that line. The file's tail is read for that on every line (Windows only,
/// a few hundred bytes); when it can't be read, nothing is taken as dropping and no marker
/// is written.
pub fn append_capped(path: &Path, cap: u64, text: &str) -> std::io::Result<()> {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let after = len + text.len() as u64;
    let tail = if len > 0 {
        read_tail(path, len)
    } else {
        Ok(Tail::default())
    };
    let dropping = tail.as_ref().is_ok_and(|t| t.marker);
    if len > 0 && (dropping || after > cap) {
        if std::fs::rename(path, rotated(path)).is_ok() {
            // A new file starts with this line
            return append(path, text);
        }
        // A rename that keeps failing must not grow the file without bound: past twice the
        // cap the line is dropped (stderr still has it), and so is every one after it
        if dropping {
            return Ok(());
        }
        if after > 2 * cap {
            if let Ok(t) = tail {
                let stamp = crate::util::utc_rfc3339(crate::util::now_unix());
                let newline = if t.cut_off { "\n" } else { "" };
                append(path, &format!("{newline}{stamp} {DROPPING}\n"))?;
            }
            return Ok(());
        }
    }
    append(path, text)
}

/// The line [`append_capped`] writes once when it starts dropping lines.
pub const DROPPING: &str =
    "pyrovision: the log can't rotate (is host.log.1 open elsewhere?), so newer lines are dropped until it can";

/// What the end of the log file says.
#[derive(Debug, Default, PartialEq)]
struct Tail {
    /// It ends with the [`DROPPING`] line: lines are being dropped.
    marker: bool,
    /// Its last line has no newline (a write that was cut off).
    cut_off: bool,
}

/// The [`Tail`] of the file (`len` bytes long): only its last bytes are read.
fn read_tail(path: &Path, len: u64) -> std::io::Result<Tail> {
    use std::io::{Read, Seek, SeekFrom};
    let want = format!("{DROPPING}\n");
    let n = (want.len() as u64).min(len);
    let mut tail = vec![0; n as usize];
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(len - n))?;
    f.read_exact(&mut tail)?;
    Ok(Tail {
        marker: tail == want.as_bytes(),
        cut_off: tail.last() != Some(&b'\n'),
    })
}

fn append(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_rotates_at_the_cap_and_keeps_one_old_file() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        // 10-byte lines, a 25-byte cap: two lines fit, the third starts a new file
        for i in 0..7 {
            append_capped(&path, 25, &format!("line {i:03}\n")).unwrap();
        }
        let new = std::fs::read_to_string(&path).unwrap();
        let old = std::fs::read_to_string(rotated(&path)).unwrap();
        assert_eq!(new, "line 006\n");
        assert_eq!(old, "line 004\nline 005\n");
        assert!(!dir.join("host.log.2").exists(), "only one old file");
        // Both, oldest first
        assert_eq!(read_rotated(&path), "line 004\nline 005\nline 006\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_line_longer_than_the_cap_still_goes_in() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        append_capped(&path, 4, "a long line\n").unwrap();
        append_capped(&path, 4, "next\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "next\n");
        assert_eq!(
            std::fs::read_to_string(rotated(&path)).unwrap(),
            "a long line\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rotation_that_fails_keeps_lines_up_to_twice_the_cap() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        let path = dir.join(FILE);
        // host.log.1 is a folder with a file in it: the rename can't replace it
        std::fs::create_dir_all(rotated(&path).join("x")).unwrap();
        // 4-byte lines, a 10-byte cap: past 10 the rename fails and lines still go in, up
        // to 20; then they are dropped instead of growing the file, after one line that
        // says so
        for i in 0..8 {
            append_capped(&path, 10, &format!("ln{i}\n")).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let (kept, marker) = text.split_at("ln0\nln1\nln2\nln3\nln4\n".len());
        assert_eq!(kept, "ln0\nln1\nln2\nln3\nln4\n");
        assert!(marker.ends_with(&format!(" {DROPPING}\n")), "{marker}");
        assert_eq!(
            marker.lines().count(),
            1,
            "one marker for three dropped lines"
        );
        assert!(
            rotated(&path).join("x").exists(),
            "the old one is left alone"
        );
        // Once dropping, a line that would still fit under twice the cap is dropped too
        // (the file is at 20 + the marker; a cap that big says nothing), and no second marker
        append_capped(&path, 1000, "short\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // A rotation that works ends it: the next line starts a new file
        std::fs::remove_dir_all(rotated(&path)).unwrap();
        append_capped(&path, 10, "back\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "back\n");
        assert_eq!(std::fs::read_to_string(rotated(&path)).unwrap(), text);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_marker_starts_on_a_line_of_its_own() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        let path = dir.join(FILE);
        std::fs::create_dir_all(rotated(&path).join("x")).unwrap();
        // A write that was cut off: no newline at the end
        std::fs::write(&path, "ln0\nln1 cut").unwrap();
        append_capped(&path, 5, "a line too many\n").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("ln0"));
        assert_eq!(lines.next(), Some("ln1 cut"));
        assert!(lines.next().unwrap().ends_with(DROPPING));
        assert_eq!(lines.next(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Unix: the log path is a folder: its size reads (not 0), its tail doesn't, nothing
    /// can rotate it.
    #[cfg(unix)]
    #[test]
    fn a_tail_that_cant_be_read_writes_no_marker() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        let path = dir.join(FILE);
        std::fs::create_dir_all(path.join("y")).unwrap();
        std::fs::create_dir_all(rotated(&path).join("x")).unwrap();
        assert!(read_tail(&path, 4096).is_err());
        for _ in 0..3 {
            append_capped(&path, 1, "dropped\n").unwrap();
        }
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, vec!["host.log", "host.log.1"]);
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows: a folder's size reads as 0 on NTFS (VM report 2026-11-03-0010), so the log
    /// is a file held open elsewhere that lets others write but not read (its tail can't
    /// be read) or rename it, and `host.log.1` a folder.
    #[cfg(windows)]
    #[test]
    fn a_tail_that_cant_be_read_writes_no_marker() {
        use std::os::windows::fs::OpenOptionsExt;
        /// `FILE_SHARE_WRITE`: others may write, not read or delete.
        const SHARE_WRITE: u32 = 2;
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        let path = dir.join(FILE);
        std::fs::create_dir_all(rotated(&path).join("x")).unwrap();
        std::fs::write(&path, "kept\n").unwrap();
        let held = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(SHARE_WRITE)
            .open(&path)
            .unwrap();
        assert!(read_tail(&path, 5).is_err());
        for _ in 0..3 {
            append_capped(&path, 1, "dropped\n").unwrap();
        }
        drop(held);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept\n");
        assert!(rotated(&path).is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_command_line_reads_the_file_without_making_one() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        assert_eq!(read_existing(&path), None);
        assert!(!path.exists());
        std::fs::write(rotated(&path), "old\n").unwrap();
        assert_eq!(read_existing(&path).as_deref(), Some("old\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_file_uses_the_installed_log_else_the_state_folders() {
        let dir = std::env::temp_dir().join(format!("pv-hostlog-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let installed = dir.join("installed.log");
        let fallback = dir.join(FILE);
        // Nothing installed and nothing there: no log
        assert_eq!(read_from(None, &fallback), None);
        // Nothing installed (the --diagnostics run): the state folder's file, both parts
        std::fs::write(rotated(&fallback), "a\n").unwrap();
        std::fs::write(&fallback, "b\n").unwrap();
        assert_eq!(read_from(None, &fallback).as_deref(), Some("a\nb\n"));
        // Installed: that file, even when it is empty, never the fallback
        let m = Mutex::new(installed.clone());
        assert_eq!(read_from(Some(&m), &fallback).as_deref(), Some(""));
        std::fs::write(&installed, "c\n").unwrap();
        assert_eq!(read_from(Some(&m), &fallback).as_deref(), Some("c\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
