//! host.json on the disk (2026-11-12 review, wave 1): every save is synced and leaves a last
//! good copy; an unreadable file is found before the start and can be put right without
//! losing the pairings or the damaged file.
//! Not on Windows yet: `store` keeps the copy only off Windows (its uninstaller doesn't list it).
#![cfg(not(windows))]

use pyrovision_host_core::store::{self, HostConfig, PairedDevice, Store};
use std::path::{Path, PathBuf};

fn scratch(tag: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("settings-{tag}-{}", store::random_uuid()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn device(id: &str) -> PairedDevice {
    serde_json::from_value(serde_json::json!({
        "device_id": id, "device_name": "Living room Fire TV",
        "token_sha256": "ab".repeat(32), "paired_at": 1, "last_seen": 1
    }))
    .unwrap()
}

/// A Host's settings with two paired devices, saved at `dir/host.json`.
fn saved(dir: &Path) -> (PathBuf, HostConfig) {
    let path = dir.join(store::CONFIG_FILE);
    let s = Store::open(&path).unwrap();
    s.update(|c| {
        c.devices.push(device("tv-1"));
        c.devices.push(device("tv-2"));
    })
    .unwrap();
    (path, s.get())
}

#[test]
fn a_save_leaves_a_last_good_copy() {
    let dir = scratch("copy");
    let (path, cfg) = saved(&dir);
    let bak = store::backup_path(&path);
    assert_eq!(bak, dir.join("host.json.bak"));
    assert_eq!(std::fs::read(&bak).unwrap(), std::fs::read(&path).unwrap());
    let copy: HostConfig = serde_json::from_slice(&std::fs::read(&bak).unwrap()).unwrap();
    assert_eq!(copy.host_id, cfg.host_id);
    assert_eq!(copy.devices.len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&bak).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // Nothing else left behind
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["host.json", "host.json.bak"]);
    assert!(store::check_readable(&path).is_none());
}

#[cfg(unix)]
#[test]
fn the_copy_is_never_written_through_a_link() {
    let dir = scratch("link");
    let (path, _) = saved(&dir);
    let elsewhere = dir.join("elsewhere");
    std::fs::write(&elsewhere, b"untouched").unwrap();
    let tmp = dir.join("host.json.bak.tmp");
    std::os::unix::fs::symlink(&elsewhere, &tmp).unwrap();
    let s = Store::open(&path).unwrap();
    s.update(|c| c.devices.pop()).unwrap();
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"untouched");
    assert!(!tmp.exists());
    let copy: HostConfig =
        serde_json::from_slice(&std::fs::read(store::backup_path(&path)).unwrap()).unwrap();
    assert_eq!(copy.devices.len(), 1);
}

#[test]
fn a_cut_short_file_is_found_and_the_copy_puts_the_pairings_back() {
    for damage in [&b""[..], &b"{\"host_id\": \"5f0c"[..], &b"\0\0\0\0"[..]] {
        let dir = scratch("restore");
        let (path, cfg) = saved(&dir);
        std::fs::write(&path, damage).unwrap();
        // The start would refuse it, as before
        assert!(Store::open(&path).is_err());
        let u = store::check_readable(&path).expect("found unreadable");
        assert_eq!(u.path, path);
        assert_eq!(u.backup_devices, Some(2));
        store::restore_backup(&path).unwrap();
        let s = Store::open(&path).unwrap();
        assert_eq!(s.get().host_id, cfg.host_id);
        assert_eq!(s.get().devices.len(), 2);
        // The damaged file is kept beside it
        let kept: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("host.json.unreadable-")
            })
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(&kept[0]).unwrap(), damage);
    }
}

#[test]
fn starting_fresh_keeps_the_damaged_file() {
    let dir = scratch("fresh");
    let path = dir.join(store::CONFIG_FILE);
    std::fs::write(&path, b"not json").unwrap();
    let u = store::check_readable(&path).unwrap();
    assert_eq!(u.backup_devices, None);
    // Without a copy there is nothing to restore, and nothing changes
    assert!(store::restore_backup(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"not json");
    let aside = store::set_aside(&path).unwrap();
    assert_eq!(std::fs::read(&aside).unwrap(), b"not json");
    let s = Store::open(&path).unwrap();
    assert!(!s.get().host_id.is_empty());
    assert!(s.get().devices.is_empty());
}

/// The files in `dir` whose names start with `prefix`.
fn named(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .collect()
}

#[test]
fn a_fresh_start_never_replaces_the_copy_of_the_pairings() {
    // Start fresh at the question: the copy with the two pairings is kept aside
    let dir = scratch("fresh-copy");
    let (path, cfg) = saved(&dir);
    std::fs::write(&path, b"").unwrap();
    store::set_aside(&path).unwrap();
    let s = Store::open(&path).unwrap();
    assert_ne!(s.get().host_id, cfg.host_id);
    let kept = named(&dir, "host.json.bak.previous-");
    assert_eq!(kept.len(), 1);
    let old: HostConfig = serde_json::from_slice(&std::fs::read(&kept[0]).unwrap()).unwrap();
    assert_eq!(old.host_id, cfg.host_id);
    assert_eq!(old.devices.len(), 2);
    // The new copy is the new settings'
    let new: HostConfig =
        serde_json::from_slice(&std::fs::read(store::backup_path(&path)).unwrap()).unwrap();
    assert_eq!(new.host_id, s.get().host_id);

    // host.json gone (a reset by hand): a new id, and the old copy is kept aside too
    let dir = scratch("missing");
    let (path, cfg) = saved(&dir);
    std::fs::remove_file(&path).unwrap();
    let s = Store::open(&path).unwrap();
    assert_ne!(s.get().host_id, cfg.host_id);
    let kept = named(&dir, "host.json.bak.previous-");
    assert_eq!(kept.len(), 1);
    let old: HostConfig = serde_json::from_slice(&std::fs::read(&kept[0]).unwrap()).unwrap();
    assert_eq!(old.devices.len(), 2);
}

#[test]
fn a_missing_or_good_file_needs_no_question() {
    let dir = scratch("none");
    let path = dir.join(store::CONFIG_FILE);
    assert!(store::check_readable(&path).is_none());
    Store::open(&path).unwrap();
    assert!(store::check_readable(&path).is_none());
}

// ------------------------------------------------------------ a start no one waits at (A8)

#[test]
fn only_a_start_someone_made_asks() {
    use store::UnreadableChoice::*;
    let u = |backup_devices| store::Unreadable {
        path: "host.json".into(),
        backup_devices,
    };
    assert_eq!(store::unreadable_choice(&u(Some(2)), false), Ask);
    assert_eq!(store::unreadable_choice(&u(None), false), Ask);
    assert_eq!(store::unreadable_choice(&u(Some(2)), true), Restore);
    assert_eq!(store::unreadable_choice(&u(Some(0)), true), Restore);
    assert_eq!(store::unreadable_choice(&u(None), true), Fresh);
}

#[test]
fn an_unattended_start_puts_the_copy_back_and_keeps_the_damaged_file() {
    let dir = scratch("unattended-restore");
    let (path, cfg) = saved(&dir);
    std::fs::write(&path, b"{\"host_id\": \"5f0c").unwrap();
    let u = store::check_readable(&path).unwrap();
    let notice = store::recover_unattended(&u).unwrap();
    assert!(
        notice.contains("last good copy is back (2 paired device(s))"),
        "{notice}"
    );
    let s = Store::open(&path).unwrap();
    assert_eq!(s.get().host_id, cfg.host_id);
    assert_eq!(s.get().devices.len(), 2);
    let kept = named(&dir, "host.json.unreadable-");
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read(&kept[0]).unwrap(), b"{\"host_id\": \"5f0c");
}

#[test]
fn an_unattended_start_without_a_copy_starts_fresh_and_keeps_the_damaged_file() {
    for copy in [None, Some(&b"also damaged"[..])] {
        let dir = scratch("unattended-fresh");
        let path = dir.join(store::CONFIG_FILE);
        std::fs::write(&path, b"not json").unwrap();
        if let Some(c) = copy {
            std::fs::write(store::backup_path(&path), c).unwrap();
        }
        let u = store::check_readable(&path).unwrap();
        assert_eq!(u.backup_devices, None);
        let notice = store::recover_unattended(&u).unwrap();
        assert!(notice.contains("started fresh"), "{notice}");
        assert!(!path.exists());
        let kept = named(&dir, "host.json.unreadable-");
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(&kept[0]).unwrap(), b"not json");
        let s = Store::open(&path).unwrap();
        assert!(s.get().devices.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn one_start_at_a_time_fixes_the_settings() {
    let dir = scratch("lock");
    let path = dir.join(store::CONFIG_FILE);
    let first = store::try_recovery_lock(&path).unwrap();
    assert!(first.is_some());
    // Another start (its own open file description) doesn't get it, and doesn't wait
    assert!(store::try_recovery_lock(&path).unwrap().is_none());
    drop(first);
    assert!(store::try_recovery_lock(&path).unwrap().is_some());
}

/// The Host's minute save (B02-07): it wrote both files with their fsyncs every minute
/// whatever happened. Now only a change is written: none over many minutes with nothing
/// changed, one after a change, and the first save of a run once (it leaves the copy an
/// upgrade from a Host without one needs).
#[test]
fn the_minute_save_writes_only_a_change() {
    let dir = scratch("changes");
    let (path, _) = saved(&dir);
    let s = Store::open(&path).unwrap().without_fsync();
    let now = 2_000_000_000;
    assert!(
        s.save_changes_at(now, false).unwrap(),
        "first save of a run"
    );
    let files = || {
        (
            std::fs::read(&path).unwrap(),
            std::fs::read(store::backup_path(&path)).unwrap(),
        )
    };
    let before = files();
    for minute in 1..=30 {
        assert!(
            !s.save_changes_at(now + minute * 60, false).unwrap(),
            "minute {minute}"
        );
    }
    assert_eq!(files(), before);

    let ip: std::net::IpAddr = "192.0.2.40".parse().unwrap();
    s.update_quiet(|c| c.devices[0].last_address = Some(ip));
    assert!(s.save_changes_at(now + 31 * 60, false).unwrap());
    for minute in 32..=40 {
        assert!(
            !s.save_changes_at(now + minute * 60, false).unwrap(),
            "minute {minute}"
        );
    }
    let disk = Store::open_read_only(&path).unwrap().get();
    assert_eq!(disk.devices[0].last_address, Some(ip));
    let (file, copy) = files();
    assert_eq!(file, copy);

    // A write by a change saved at once counts as written too
    s.update(|c| c.host_name = "den".into()).unwrap();
    assert!(!s.save_changes_at(now + 41 * 60, false).unwrap());
}

/// A device that keeps talking (a stream bumps `last_seen` with every request) gets its time
/// written every LAST_SEEN_STEP, not every minute; once it goes quiet its last time is
/// written at the next save.
#[test]
fn a_talking_device_s_last_seen_is_written_in_steps() {
    let dir = scratch("last-seen");
    let (path, _) = saved(&dir);
    let s = Store::open(&path).unwrap().without_fsync();
    let start = 2_000_000_000;
    let seen = |at: u64| s.update_quiet(|c| c.devices[0].last_seen = at);
    let disk = || Store::open_read_only(&path).unwrap().get().devices[0].last_seen;
    seen(start);
    assert!(s.save_changes_at(start, false).unwrap());
    assert_eq!(disk(), start);

    let step = store::LAST_SEEN_STEP / 60;
    let mut writes = 0;
    for minute in 1..=step + 1 {
        let now = start + minute * 60;
        seen(now - 1);
        if s.save_changes_at(now, false).unwrap() {
            writes += 1;
            assert_eq!(
                minute,
                step + 1,
                "written {} s after the last",
                now - 1 - start
            );
        }
    }
    assert_eq!(writes, 1);
    let last = start + (step + 1) * 60 - 1;
    assert_eq!(disk(), last);

    // Still talking: not yet; quiet for LAST_SEEN_QUIET: its last time, then nothing
    seen(last + 20);
    assert!(!s.save_changes_at(last + 30, false).unwrap());
    assert_eq!(disk(), last);
    assert!(s
        .save_changes_at(last + 20 + store::LAST_SEEN_QUIET, false)
        .unwrap());
    assert_eq!(disk(), last + 20);
    assert!(!s
        .save_changes_at(last + 20 + 2 * store::LAST_SEEN_QUIET, false)
        .unwrap());
}

/// Quit saves exactly what changed in memory only, a `last_seen` moved by seconds too.
#[test]
fn a_change_just_before_quit_is_saved() {
    let dir = scratch("quit");
    let (path, _) = saved(&dir);
    let s = Store::open(&path).unwrap().without_fsync();
    let now = 2_000_000_000;
    s.update_quiet(|c| c.devices[1].last_seen = now);
    assert!(s.save_changes_at(now, false).unwrap());
    s.update_quiet(|c| c.devices[1].last_seen = now + 5);
    assert!(!s.save_changes_at(now + 5, false).unwrap());
    assert!(s.save_changes_at(now + 5, true).unwrap());
    let disk = Store::open_read_only(&path).unwrap().get();
    assert_eq!(disk.devices[1].last_seen, now + 5);
    assert_eq!(disk.devices[0].last_seen, 1);
    // Nothing left to save
    assert!(!s.save_changes_at(now + 5, true).unwrap());
}
