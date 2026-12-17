//! Store::open without host.json (finding p): a new host id is "fresh" until a device
//! pairs, and settings left in host.json.tmp are taken back instead of a new id.

use pyrovision_host_core::store::{random_uuid, PairedDevice, Store, FRESH_WINDOW_SECS};
use pyrovision_host_core::util::now_unix;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pv-fresh-{}", random_uuid()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

const ID: &str = "11111111-2222-4333-8444-555555555555";

fn settings_with_a_device() -> String {
    format!(
        r#"{{"host_id": "{ID}", "host_name": "deskpc", "devices": [
            {{"device_id": "tv-1", "device_name": "Living room", "token_sha256": "{}",
              "paired_at": 1, "last_seen": 2}}]}}"#,
        "a".repeat(64)
    )
}

#[test]
fn no_settings_makes_a_fresh_id_until_a_device_pairs() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    assert!(store.is_fresh());
    assert_eq!(store.get().host_id.len(), 36);
    assert!(path.exists(), "the new settings are saved");
    // An update without a device keeps it fresh
    store.update(|c| c.host_name = "x".into()).unwrap();
    assert!(store.is_fresh());
    store
        .update(|c| {
            c.devices.push(
                serde_json::from_value::<PairedDevice>(serde_json::json!({
                    "device_id": "tv", "device_name": "TV", "token_sha256": "b".repeat(64),
                    "paired_at": 1, "last_seen": 1
                }))
                .unwrap(),
            )
        })
        .unwrap();
    assert!(!store.is_fresh());
    // Opened again: the pairing cleared the saved mark
    let again = Store::open(&path).unwrap();
    assert!(!again.is_fresh());
    assert!(again.get().fresh_since.is_none());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn settings_on_disk_are_not_fresh() {
    let d = dir();
    let path = d.join("host.json");
    std::fs::write(&path, settings_with_a_device()).unwrap();
    let store = Store::open(&path).unwrap();
    assert!(!store.is_fresh());
    assert_eq!(store.get().host_id, ID);
    std::fs::remove_dir_all(&d).unwrap();
}

/// host.json gone, host.json.tmp (what a save writes before its rename) has the settings:
/// they are taken back with their id and pairings, and saved as host.json.
#[test]
fn a_tmp_beside_a_missing_host_json_is_recovered() {
    let d = dir();
    let path = d.join("host.json");
    std::fs::write(d.join("host.json.tmp"), settings_with_a_device()).unwrap();
    let store = Store::open(&path).unwrap();
    assert!(!store.is_fresh());
    let c = store.get();
    assert_eq!(c.host_id, ID);
    assert_eq!(c.devices.len(), 1);
    assert_eq!(c.devices[0].device_id, "tv-1");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["host_id"], ID);
    assert_eq!(saved["devices"][0]["device_id"], "tv-1");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A tmp that doesn't read, or has no host id, isn't settings to take back: a fresh id.
#[test]
fn an_unusable_tmp_is_not_recovered() {
    for body in ["{not json", "{}", r#"{"host_id": ""}"#] {
        let d = dir();
        let path = d.join("host.json");
        std::fs::write(d.join("host.json.tmp"), body).unwrap();
        let store = Store::open(&path).unwrap();
        assert!(store.is_fresh(), "{body}");
        assert_ne!(store.get().host_id, ID);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// host.json is there: a tmp beside it is ignored (the file is the truth).
#[test]
fn a_tmp_beside_host_json_is_ignored() {
    let d = dir();
    let path = d.join("host.json");
    std::fs::write(
        &path,
        r#"{"host_id": "99999999-2222-4333-8444-555555555555"}"#,
    )
    .unwrap();
    std::fs::write(d.join("host.json.tmp"), settings_with_a_device()).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.get().host_id, "99999999-2222-4333-8444-555555555555");
    assert!(store.get().devices.is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

/// The mark is saved: reopened with no device, still fresh; not ready only within the
/// window (a clock set back before the mark ends it too).
#[test]
fn the_fresh_mark_survives_a_reopen() {
    let d = dir();
    let path = d.join("host.json");
    let first = Store::open(&path).unwrap();
    let since = first.get().fresh_since.unwrap();
    let again = Store::open(&path).unwrap();
    assert_eq!(again.get().host_id, first.get().host_id);
    assert_eq!(again.get().fresh_since, Some(since));
    assert!(again.is_fresh());
    // Reopened at once: the wall clock and the back-dated process clock both say open
    assert!(again.not_ready());
    std::fs::remove_dir_all(&d).unwrap();
}

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// The window is open by either clock: the wall-clock age in [0, 1200) s, or less than
/// 1200 s on this process's clock. A wall clock that steps (an RTC in local time, NTP)
/// doesn't end it early. Both clocks are given to the open, so the edges are exact
/// however long its first write (four fsyncs) takes on a busy machine.
#[test]
fn the_window_runs_on_either_clock() {
    let d = dir();
    let (now, at) = (now_unix(), Instant::now());
    let store = Store::open_at(&d.join("host.json"), now, at).unwrap();
    let since = store.get().fresh_since.unwrap();
    assert_eq!(since, now);
    let w = FRESH_WINDOW_SECS;
    let mono_out = at + secs(w);
    // The wall clock alone (the process clock at the window's end)
    assert!(store.not_ready_at(since, mono_out));
    assert!(store.not_ready_at(since + w - 1, mono_out));
    assert!(!store.not_ready_at(since + w, mono_out));
    assert!(!store.not_ready_at(since - 5, mono_out));
    // The process clock alone: the wall clock behind the mark, or stepped far ahead
    assert!(store.not_ready_at(since - 5, at));
    assert!(store.not_ready_at(since + 50_000, at));
    assert!(store.not_ready_at(since + 50_000, at + secs(w - 1)));
    assert!(!store.not_ready_at(since + 50_000, at + secs(w)));
    std::fs::remove_dir_all(&d).unwrap();
}

/// A mark read at a restart is back-dated on the process clock by its wall-clock age: a
/// restart doesn't open a new 20 minutes.
#[test]
fn a_restart_does_not_reopen_the_window() {
    let d = dir();
    let path = d.join("host.json");
    // The process clock an hour on, so the back-dating never needs an earlier Instant
    // than this process has (a machine just booted)
    let (now, at) = (now_unix(), Instant::now() + secs(3600));
    let since = now - 100;
    std::fs::write(
        &path,
        format!(r#"{{"host_id": "{ID}", "host_name": "pc", "fresh_since": {since}}}"#),
    )
    .unwrap();
    let store = Store::open_at(&path, now, at).unwrap();
    let far = since + 50_000; // the wall clock stepped far ahead
    let w = FRESH_WINDOW_SECS;
    assert!(store.not_ready_at(far, at + secs(w - 100 - 1)));
    assert!(!store.not_ready_at(far, at + secs(w - 100)));
    // A mark the wall clock says is past the window: closed on both clocks
    std::fs::write(
        &path,
        format!(
            r#"{{"host_id": "{ID}", "fresh_since": {}}}"#,
            now_unix() - 5000
        ),
    )
    .unwrap();
    let old = Store::open(&path).unwrap();
    assert!(old.is_fresh() && !old.not_ready());
    std::fs::remove_dir_all(&d).unwrap();
}

/// A host.json there but with an empty host id: a new id, marked fresh.
#[test]
fn a_host_json_without_an_id_is_fresh() {
    let d = dir();
    let path = d.join("host.json");
    std::fs::write(&path, r#"{"host_id": "", "host_name": "deskpc"}"#).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.get().host_id.len(), 36);
    assert_eq!(store.get().host_name, "deskpc");
    assert!(store.is_fresh() && store.not_ready());
    std::fs::remove_dir_all(&d).unwrap();
}

#[cfg(unix)]
#[test]
fn the_recovered_host_json_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let path = d.join("host.json");
    let tmp = d.join("host.json.tmp");
    std::fs::write(&tmp, settings_with_a_device()).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.get().host_id, ID);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(!tmp.exists());
    std::fs::remove_dir_all(&d).unwrap();
}

/// A link left at host.json.tmp is replaced, never written through.
#[cfg(unix)]
#[test]
fn a_link_at_the_tmp_is_not_followed() {
    let d = dir();
    let path = d.join("host.json");
    let target = d.join("elsewhere");
    std::fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, d.join("host.json.tmp")).unwrap();
    std::fs::write(&path, settings_with_a_device()).unwrap();
    let store = Store::open(&path).unwrap();
    store.update(|c| c.host_name = "renamed".into()).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    assert_eq!(Store::open(&path).unwrap().get().host_name, "renamed");
    std::fs::remove_dir_all(&d).unwrap();
}

/// While fresh, a host.json restored with another id is taken, never overwritten: by a
/// save, and by an update (the change applies to the restored settings).
#[test]
fn a_restored_host_json_is_taken_not_overwritten() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let new_id = store.get().host_id;
    std::fs::write(&path, settings_with_a_device()).unwrap();
    store.save().unwrap();
    assert_eq!(store.get().host_id, ID);
    assert!(!store.is_fresh());
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["host_id"], ID);
    assert_eq!(saved["devices"][0]["device_id"], "tv-1");

    // An update: same, and the change lands on the restored settings
    let d2 = dir();
    let path = d2.join("host.json");
    let store = Store::open(&path).unwrap();
    std::fs::write(&path, settings_with_a_device()).unwrap();
    store.update(|c| c.update_folder = "/x".into()).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["host_id"], ID);
    assert_eq!(saved["devices"][0]["device_id"], "tv-1");
    assert_eq!(saved["update_folder"], "/x");
    assert!(saved.get("fresh_since").is_none());
    assert_ne!(store.get().host_id, new_id);
    std::fs::remove_dir_all(&d).unwrap();
    std::fs::remove_dir_all(&d2).unwrap();
}

/// The link's check reads the disk at most once per RESTORE_CHECK_EVERY.
#[test]
fn the_link_s_restore_check_is_rate_limited() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let at = Instant::now();
    assert!(!store.adopt_restored_limited_at(at)); // nothing restored; the check ran
    std::fs::write(&path, settings_with_a_device()).unwrap();
    let every = pyrovision_host_core::store::RESTORE_CHECK_EVERY;
    let just_before = at + every - Duration::from_millis(1);
    assert!(!store.adopt_restored_limited_at(just_before)); // within 10 s: not read
    assert!(store.is_fresh());
    assert!(store.adopt_restored_limited_at(at + every)); // 10 s on: read and taken
    assert_eq!(store.get().host_id, ID);
    assert!(!store.is_fresh());
    std::fs::remove_dir_all(&d).unwrap();
}

fn device(id: &str) -> PairedDevice {
    serde_json::from_value(serde_json::json!({
        "device_id": id, "device_name": "TV", "token_sha256": "c".repeat(64),
        "paired_at": 1, "last_seen": 1
    }))
    .unwrap()
}

fn ids(devices: &[PairedDevice]) -> Vec<String> {
    let mut v: Vec<String> = devices.iter().map(|d| d.device_id.clone()).collect();
    v.sort();
    v
}

/// Updates and saves race the adoption of a restored host.json (the restore itself lands
/// while no write is in flight). The changes are not devices, so the store stays fresh and
/// every update and save checks the disk: no change is lost, the restored settings are
/// taken, and the file equals memory with no final save. The writes skip their fsyncs
/// (durability isn't what this checks, and four per write made 200 rounds take about 5
/// minutes); the open's first write still syncs.
#[test]
fn updates_and_saves_racing_an_adoption_lose_nothing() {
    use std::sync::Barrier;
    for round in 0..200 {
        let d = dir();
        let path = d.join("host.json");
        let store = Arc::new(Store::open(&path).unwrap().without_fsync());
        let start = Arc::new(Barrier::new(4));
        let worker = |job: u8| {
            let s = store.clone();
            let b = start.clone();
            std::thread::spawn(move || {
                b.wait();
                for i in 0..20 {
                    match job {
                        0 => s.update(|c| c.host_name = format!("a{i}")).map(|_| ()),
                        1 => s.update(|c| c.update_folder = format!("c{i}")).map(|_| ()),
                        _ => s.save(),
                    }
                    .unwrap();
                }
            })
        };
        let threads = [worker(0), worker(1), worker(2)];
        // The restore lands before any of them writes (renamed in: never half-read)
        let staged = d.join("restore.json");
        std::fs::write(&staged, settings_with_a_device()).unwrap();
        std::fs::rename(&staged, &path).unwrap();
        start.wait();
        for t in threads {
            t.join().unwrap();
        }
        let mem = store.get();
        assert_eq!(mem.host_id, ID, "round {round}");
        assert_eq!(mem.host_name, "a19", "round {round}");
        assert_eq!(mem.update_folder, "c19", "round {round}");
        assert_eq!(ids(&mem.devices), vec!["tv-1".to_string()], "round {round}");
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(disk, serde_json::to_value(&mem).unwrap(), "round {round}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// While fresh, a host.json that doesn't read (a restore half-copied) isn't overwritten
/// and a change isn't made: it fails with "being restored", memory and the fresh mark
/// stay as they were. Once the file is gone or reads, changes are saved again.
#[test]
fn an_unreadable_host_json_is_not_overwritten_while_fresh() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let before = store.get();
    std::fs::write(&path, "{\"host_id\": \"1111").unwrap();
    let e = store.update(|c| c.host_name = "kept".into()).unwrap_err();
    assert!(pyrovision_host_core::store::is_restoring(&e));
    assert_eq!(e.to_string(), pyrovision_host_core::store::RESTORING);
    let e = store
        .update(|c| c.devices.push(device("tv-x")))
        .unwrap_err();
    assert!(pyrovision_host_core::store::is_restoring(&e));
    assert_eq!(store.get(), before);
    assert!(store.is_fresh());
    store.save().unwrap(); // skipped, not written
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"host_id\": \"1111"
    );
    std::fs::remove_file(&path).unwrap();
    store.update(|c| c.host_name = "kept".into()).unwrap();
    assert_eq!(Store::open(&path).unwrap().get().host_name, "kept");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A tmp that is there but can't be read stops the start: no new id that would replace it.
#[cfg(unix)]
#[test]
fn an_unreadable_tmp_stops_the_start() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let path = d.join("host.json");
    let tmp = d.join("host.json.tmp");
    std::fs::write(&tmp, settings_with_a_device()).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&tmp).is_err() {
        // (root reads it anyway: nothing to check)
        assert!(Store::open(&path).is_err());
        assert!(!path.exists());
        assert!(tmp.exists());
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_dir_all(&d).unwrap();
}

/// The tmp is put back by a rename: host.json gets its exact bytes, and when the rename
/// can't be done (a folder that can't be written) the Host doesn't start and the tmp is
/// still there.
#[cfg(unix)]
#[test]
fn recovery_renames_and_never_loses_the_tmp() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let path = d.join("host.json");
    let tmp = d.join("host.json.tmp");
    // Settings as the Host writes them (nothing to fill in): host.json is the tmp's bytes
    std::fs::write(&tmp, settings_with_a_device()).unwrap();
    Store::open(&path).unwrap();
    let body = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&tmp, &body).unwrap();
    Store::open(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    assert!(!tmp.exists());

    let d2 = dir();
    let path = d2.join("host.json");
    let tmp = d2.join("host.json.tmp");
    std::fs::write(&tmp, &body).unwrap();
    std::fs::set_permissions(&d2, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(d2.join("probe"), "").is_ok(); // root ignores the mode
    if !writable {
        assert!(Store::open(&path).is_err());
        assert_eq!(std::fs::read_to_string(&tmp).unwrap(), body);
        assert!(!path.exists());
    }
    std::fs::set_permissions(&d2, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir_all(&d).unwrap();
    std::fs::remove_dir_all(&d2).unwrap();
}

/// A restore lands while an update writes (after its own check): the first pairing on a
/// fresh store must still not rename over it. RESTORING, memory unchanged, the restored
/// file stays.
#[test]
fn a_restore_landing_during_the_first_pairing_is_not_overwritten() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let before = store.get();
    let staged = d.join("restore.json");
    std::fs::write(&staged, settings_with_a_device()).unwrap();
    let e = store
        .update(|c| {
            std::fs::rename(&staged, &path).unwrap();
            c.devices.push(device("tv-new"));
        })
        .unwrap_err();
    assert!(pyrovision_host_core::store::is_restoring(&e), "{e}");
    assert_eq!(store.get(), before);
    let disk: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(disk["host_id"], ID);
    assert_eq!(disk["devices"][0]["device_id"], "tv-1");
    assert!(!d.join("host.json.tmp").exists());
    // The next change takes the restore and applies to it
    store.update(|c| c.devices.push(device("tv-new"))).unwrap();
    assert_eq!(store.get().host_id, ID);
    assert_eq!(
        ids(&store.get().devices),
        vec!["tv-1".to_string(), "tv-new".to_string()]
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// A half-written host.json at the re-check before the rename: not overwritten.
#[test]
fn a_half_written_host_json_at_the_write_is_not_overwritten() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let before = store.get();
    let e = store
        .update(|c| {
            std::fs::write(&path, "{\"host_id\": \"11").unwrap();
            c.host_name = "x".into();
        })
        .unwrap_err();
    assert!(pyrovision_host_core::store::is_restoring(&e));
    assert_eq!(store.get(), before);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"host_id\": \"11"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// Any failed write (here a folder that can't be written) leaves memory as it was: no
/// ghost device, and the fresh mark stays.
#[cfg(unix)]
#[test]
fn a_failed_write_leaves_memory_and_the_mark() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    let before = store.get();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(d.join("probe"), "").is_err() {
        let e = store
            .update(|c| c.devices.push(device("tv-ghost")))
            .unwrap_err();
        assert!(!pyrovision_host_core::store::is_restoring(&e));
        assert_eq!(store.get(), before);
        assert!(store.is_fresh() && store.not_ready());
    }
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir_all(&d).unwrap();
}

/// A change isn't seen until it is saved: while an update is under way (its closure runs
/// after the copy is taken and before the write), the store still answers not ready.
#[test]
fn an_unsaved_pairing_is_not_seen() {
    let d = dir();
    let path = d.join("host.json");
    let store = Store::open(&path).unwrap();
    store
        .update(|c| {
            c.devices.push(device("tv-1"));
            assert!(store.not_ready() && store.is_fresh());
            assert!(store.get().devices.is_empty());
        })
        .unwrap();
    assert!(!store.not_ready() && !store.is_fresh());
    std::fs::remove_dir_all(&d).unwrap();
}
