//! The Host's link identity key (design link-encryption.md §3): kept only while host.json
//! records its SPKI hash, replaced otherwise, and encrypted devices then pair again.

mod common;

use common::*;
use pyrovision_host_core::link_identity::{
    load, load_or_create, spki_hex, spki_sha256, Loaded, KEY_FILE,
};
use pyrovision_host_core::store::{random_uuid, HostConfig, PairedDevice, Store};
use std::path::PathBuf;

fn dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pv-linkid-{}", random_uuid()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn device(id: &str, link_tls: bool) -> PairedDevice {
    PairedDevice {
        device_id: id.into(),
        device_name: id.into(),
        token_sha256: "a".repeat(64),
        paired_at: 1,
        last_seen: 2,
        engine_client_uuid: None,
        client_cert_sha256: None,
        network_test: None,
        screen: None,
        knows_screen: false,
        display: None,
        app: None,
        last_address: None,
        link_tls,
        pair_again: false,
    }
}

/// host.json in `d` with two devices, the first encrypted, and `link_spki`.
fn settings(d: &std::path::Path, link_spki: Option<String>) -> Store {
    let cfg = HostConfig {
        host_id: "11111111-2222-4333-8444-555555555555".into(),
        host_name: "testpc".into(),
        devices: vec![device("tv-tls", true), device("tv-plain", false)],
        link_spki,
        ..Default::default()
    };
    std::fs::write(d.join("host.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
    Store::open(&d.join("host.json")).unwrap().without_fsync()
}

/// This binary's host.log: the first install wins, so every test that reads it shares one.
fn host_log() -> PathBuf {
    static LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| dir().join("host.log")).clone();
    pyrovision_host_core::hostlog::install_file(log.clone());
    log
}

fn pair_again(store: &Store) -> Vec<(String, bool)> {
    store.read(|c| {
        c.devices
            .iter()
            .map(|d| (d.device_id.clone(), d.pair_again))
            .collect()
    })
}

#[test]
fn first_start_creates_0600_key_and_records_spki() {
    let d = dir();
    let (id, loaded) = load_or_create(Some(&d), None).unwrap();
    assert!(matches!(loaded, Loaded::Created));
    let file = d.join(KEY_FILE);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.starts_with("-----BEGIN PRIVATE KEY-----"),
        "PKCS#8 PEM"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(!d.join(format!("{KEY_FILE}.tmp")).exists());
    assert_eq!(spki_hex(&id).len(), 64);
}

#[tokio::test]
async fn first_host_start_records_spki_in_host_json() {
    let d = dir();
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    let id = h.host.link_identity();
    assert!(d.join(KEY_FILE).exists());
    assert_eq!(h.host.store().get().link_spki, Some(spki_hex(&id)));
    let disk = std::fs::read_to_string(d.join("host.json")).unwrap();
    assert!(disk.contains(&spki_hex(&id)), "saved, not only in memory");
}

#[test]
fn second_start_keeps_the_key() {
    let d = dir();
    let (first, _) = load_or_create(Some(&d), None).unwrap();
    let recorded = spki_hex(&first);
    let (second, loaded) = load_or_create(Some(&d), Some(&recorded)).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
    assert_eq!(second.spki_sha256, first.spki_sha256);
    assert_eq!(second.key_pkcs8, first.key_pkcs8);
}

#[test]
fn stale_key_with_fresh_host_json_is_replaced() {
    let d = dir();
    let (old, _) = load_or_create(Some(&d), None).unwrap();
    let (new, loaded) = load_or_create(Some(&d), None).unwrap();
    assert!(matches!(loaded, Loaded::Replaced(_)));
    assert_ne!(new.spki_sha256, old.spki_sha256);
    // The new key is the one on disk now
    let (again, loaded) = load_or_create(Some(&d), Some(&spki_hex(&new))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
    assert_eq!(again.spki_sha256, new.spki_sha256);
}

#[tokio::test]
async fn mismatched_key_marks_encrypted_devices_pair_again() {
    let log = host_log();
    let d = dir();
    // A key from another generation: host.json records a different one
    load_or_create(Some(&d), None).unwrap();
    let store = settings(&d, Some("0".repeat(64)));
    let h = Harness::with_store(store, |_| {}).await;
    let id = h.host.link_identity();
    let cfg = h.host.store().get();
    assert_eq!(cfg.link_spki, Some(spki_hex(&id)));
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), true), ("tv-plain".into(), false)]
    );
    let disk: HostConfig =
        serde_json::from_slice(&std::fs::read(d.join("host.json")).unwrap()).unwrap();
    assert!(disk.devices[0].pair_again && !disk.devices[1].pair_again);
    let text = pyrovision_host_core::hostlog::read_existing(&log).unwrap();
    assert!(
        text.contains(
            "pyrovision: made a new link identity (the key file belongs to other Host \
             settings); 1 encrypted devices must pair again"
        ),
        "{text}"
    );
}

#[tokio::test]
async fn missing_key_with_recorded_spki_marks_pair_again() {
    let d = dir();
    let store = settings(&d, Some("0".repeat(64)));
    let h = Harness::with_store(store, |_| {}).await;
    assert!(d.join(KEY_FILE).exists());
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), true), ("tv-plain".into(), false)]
    );
}

#[tokio::test]
async fn matching_key_marks_nothing() {
    let d = dir();
    let (id, _) = load_or_create(Some(&d), None).unwrap();
    let store = settings(&d, Some(spki_hex(&id)));
    let h = Harness::with_store(store, |_| {}).await;
    assert_eq!(h.host.link_identity().spki_sha256, id.spki_sha256);
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), false), ("tv-plain".into(), false)]
    );
}

#[tokio::test]
async fn reset_makes_a_new_key_and_marks_encrypted_devices() {
    let d = dir();
    let (id, _) = load_or_create(Some(&d), None).unwrap();
    let store = settings(&d, Some(spki_hex(&id)));
    let h = Harness::with_store(store, |_| {}).await;
    h.host.reset_link_identity().unwrap();
    let new = h.host.link_identity();
    assert_ne!(new.spki_sha256, id.spki_sha256);
    assert_eq!(h.host.store().get().link_spki, Some(spki_hex(&new)));
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), true), ("tv-plain".into(), false)]
    );
    // The next start keeps the reset key
    let (kept, loaded) = load_or_create(Some(&d), Some(&spki_hex(&new))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
    assert_eq!(kept.spki_sha256, new.spki_sha256);
}

/// Memory, host.json as written and the key file hold one key.
fn one_key(h: &Harness, d: &std::path::Path) -> bool {
    let spki = spki_hex(&h.host.link_identity());
    let disk: HostConfig =
        serde_json::from_slice(&std::fs::read(d.join("host.json")).unwrap()).unwrap();
    disk.link_spki.as_ref() == Some(&spki) && load(d, &spki).is_some()
}

#[tokio::test]
async fn resets_at_once_run_one_after_the_other() {
    let d = dir();
    let h = Harness::with_store(settings(&d, None), |_| {}).await;
    for round in 0..30 {
        let start = std::sync::Barrier::new(2);
        let results: Vec<_> = std::thread::scope(|s| {
            let one = || {
                start.wait();
                h.host.reset_link_identity()
            };
            let threads = [s.spawn(one), s.spawn(one)];
            threads.map(|t| t.join().unwrap()).into()
        });
        assert!(results.iter().all(|r| r.is_ok()), "{round}: {results:?}");
        assert!(one_key(&h, &d), "round {round}");
    }
}

/// The reset itself finds settings restored on disk: their devices pinned a key that is gone.
#[tokio::test]
async fn reset_that_takes_restored_settings_marks_their_devices() {
    let old = dir();
    let (key, _) = load_or_create(Some(&old), None).unwrap();
    settings(&old, Some(spki_hex(&key)));
    let d = dir();
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    std::fs::copy(old.join("host.json"), d.join("host.json")).unwrap();
    h.host.reset_link_identity().unwrap();
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), true), ("tv-plain".into(), false)]
    );
    assert_ne!(h.host.link_identity().spki_sha256, key.spki_sha256);
    assert!(one_key(&h, &d));
}

#[tokio::test]
async fn reset_whose_save_fails_says_the_key_changed() {
    let d = dir();
    let h = Harness::with_store(settings(&d, None), |_| {}).await;
    let before = h.host.link_identity().spki_sha256;
    // A folder where the save writes its temporary file
    let blocked = d.join("host.json.tmp");
    std::fs::create_dir(&blocked).unwrap();
    let e = h.host.reset_link_identity().unwrap_err();
    assert!(
        e.message.starts_with("The encryption key was changed"),
        "{e}"
    );
    assert!(e.detail.is_some(), "{e}");
    assert_ne!(h.host.link_identity().spki_sha256, before);
    // Its advice works
    std::fs::remove_dir(&blocked).unwrap();
    h.host.reset_link_identity().unwrap();
    assert!(one_key(&h, &d));
}

#[tokio::test]
async fn reset_that_cant_write_the_key_changes_nothing() {
    let d = dir();
    let h = Harness::with_store(settings(&d, None), |_| {}).await;
    let before = h.host.link_identity().spki_sha256;
    std::fs::create_dir(d.join("link-identity.key.tmp")).unwrap();
    let e = h.host.reset_link_identity().unwrap_err();
    assert!(!e.message.contains("was changed"), "{e}");
    assert_eq!(h.host.link_identity().spki_sha256, before);
    assert!(one_key(&h, &d));
}

#[test]
fn unreadable_key_never_panics() {
    let d = dir();
    let junk: [u8; 7] = rand::random();
    std::fs::write(d.join(KEY_FILE), junk).unwrap();
    let (id, loaded) = load_or_create(Some(&d), Some(&"0".repeat(64))).unwrap();
    assert!(matches!(loaded, Loaded::Replaced(_)));
    let (_, loaded) = load_or_create(Some(&d), Some(&spki_hex(&id))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
}

#[tokio::test]
async fn memory_store_writes_no_file() {
    let (id, loaded) = load_or_create(None, Some(&"0".repeat(64))).unwrap();
    assert!(matches!(loaded, Loaded::Created));
    assert_eq!(id.spki_sha256.len(), 32);
    // A pathless store (tests, the read-only diagnostics run) is left as it was
    let store = Store::memory(HostConfig {
        devices: vec![device("tv-tls", true)],
        link_spki: Some("0".repeat(64)),
        ..Default::default()
    });
    let h = Harness::with_store(store, |_| {}).await;
    let cfg = h.host.store().get();
    assert_eq!(cfg.link_spki, Some("0".repeat(64)));
    assert!(!cfg.devices[0].pair_again);
}

#[test]
fn spki_matches_vectors() {
    use base64::Engine as _;
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../testdata/link-encryption-vectors.json"
    ))
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let case = &v["spki"][0];
    let der = base64::engine::general_purpose::STANDARD
        .decode(case["spki_der_b64"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        pyrovision_host_core::util::hex(&spki_sha256(&der)),
        case["host_spki"].as_str().unwrap()
    );
    // A generated key's SPKI has the vector's form (P-256, uncompressed point: 91 bytes,
    // the same 26-byte header) and sits in the certificate the Host serves
    let (id, _) = load_or_create(None, None).unwrap();
    let found = id
        .cert_der
        .windows(der.len())
        .find(|w| spki_sha256(w) == id.spki_sha256)
        .expect("the certificate holds the SPKI that is pinned");
    assert_eq!(found.len(), 91);
    assert_eq!(found[..26], der[..26]);
    assert_eq!(
        spki_hex(&id),
        pyrovision_host_core::util::hex(&id.spki_sha256)
    );
}

#[test]
fn certificate_names_pyrovision_host_until_2126() {
    let (id, _) = load_or_create(None, None).unwrap();
    let has = |needle: &[u8]| id.cert_der.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"Pyrovision Host"));
    assert!(has(b"21260101000000Z"));
    assert!(!has(b"rcgen"));
}

/// A restore taken while fresh (`Store::adopt_restored`): the restored settings keep their
/// devices and `link_spki`, and their key once it is on disk. `key_first`: the restore copies
/// the key file before host.json.
async fn restore_while_fresh(key_first: bool) {
    // The settings and key being restored
    let old = dir();
    let (key, _) = load_or_create(Some(&old), None).unwrap();
    settings(&old, Some(spki_hex(&key)));
    let key_file = std::fs::read(old.join(KEY_FILE)).unwrap();
    // A fresh start in the real folder, with its own key
    let d = dir();
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    assert_ne!(h.host.link_identity().spki_sha256, key.spki_sha256);
    let copy_key = || std::fs::write(d.join(KEY_FILE), &key_file).unwrap();
    if key_first {
        copy_key();
    }
    std::fs::copy(old.join("host.json"), d.join("host.json")).unwrap();
    h.host.store().adopt_restored();
    if !key_first {
        copy_key();
    }
    let cfg = h.host.store().get();
    assert_eq!(cfg.link_spki, Some(spki_hex(&key)));
    assert!(cfg.devices.iter().all(|d| !d.pair_again));
    assert_eq!(
        std::fs::read(d.join(KEY_FILE)).unwrap(),
        key_file,
        "not rewritten"
    );
    if key_first {
        assert_eq!(h.host.link_identity().spki_sha256, key.spki_sha256);
    }
    // The next start keeps the restored key
    let (_, loaded) = load_or_create(Some(&d), cfg.link_spki.as_deref()).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
}

#[tokio::test]
async fn restore_while_fresh_key_first_takes_its_key() {
    restore_while_fresh(true).await;
}

#[tokio::test]
async fn restore_while_fresh_settings_first_marks_nothing() {
    restore_while_fresh(false).await;
}

#[tokio::test]
async fn restore_before_start_is_checked_against_its_own_key() {
    let old = dir();
    let (key, _) = load_or_create(Some(&old), None).unwrap();
    settings(&old, Some(spki_hex(&key)));
    // Fresh settings written, then the restore lands before the Host starts
    let d = dir();
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    std::fs::copy(old.join("host.json"), d.join("host.json")).unwrap();
    let h = Harness::with_store(store, |_| {}).await;
    assert_eq!(h.host.link_identity().spki_sha256, key.spki_sha256);
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), false), ("tv-plain".into(), false)]
    );
}

/// A key file that exists but can't be read (a restore as root, a sharing violation, EIO) is
/// kept: no new key, and host.json and the devices stay as they are.
#[cfg(unix)]
#[tokio::test]
async fn unreadable_key_file_is_kept_and_marks_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let (id, _) = load_or_create(Some(&d), None).unwrap();
    let path = d.join(KEY_FILE);
    let before = std::fs::read(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        eprintln!("skipped: running as root, mode 000 is still readable");
        return;
    }
    assert!(load_or_create(Some(&d), Some(&spki_hex(&id))).is_err());
    let store = settings(&d, Some(spki_hex(&id)));
    let h = Harness::with_store(store, |_| {}).await;
    assert_eq!(h.host.store().get().link_spki, Some(spki_hex(&id)));
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), false), ("tv-plain".into(), false)]
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let (_, loaded) = load_or_create(Some(&d), Some(&spki_hex(&id))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
}

/// Root-proof: a link loop at the key's name is an I/O error, not a missing or foreign key.
/// The Host starts on a memory key, says so, and leaves the file, host.json and the devices.
#[cfg(unix)]
#[tokio::test]
async fn key_path_that_cannot_be_opened_is_not_replaced() {
    let log = host_log();
    let d = dir();
    let path = d.join(KEY_FILE);
    std::os::unix::fs::symlink(&path, &path).unwrap();
    let recorded = "0".repeat(64);
    assert!(load_or_create(Some(&d), Some(&recorded)).is_err());
    let store = settings(&d, Some(recorded.clone()));
    let h = Harness::with_store(store, |_| {}).await;
    assert_ne!(spki_hex(&h.host.link_identity()), recorded);
    assert_eq!(h.host.store().get().link_spki, Some(recorded));
    assert_eq!(
        pair_again(h.host.store()),
        vec![("tv-tls".into(), false), ("tv-plain".into(), false)]
    );
    assert!(std::fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
    let text = pyrovision_host_core::hostlog::read_existing(&log).unwrap();
    let warning = format!(
        "pyrovision: WARNING: couldn't read or write the link identity key (can't read {}",
        path.display()
    );
    assert!(text.contains(&warning), "{text}");
}

/// A key file restored with a looser mode (cp without -p, a sync tool) is set back to 0600.
#[cfg(unix)]
#[test]
fn loose_key_file_mode_is_tightened() {
    use pyrovision_host_core::link_identity::load;
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let (id, _) = load_or_create(Some(&d), None).unwrap();
    let path = d.join(KEY_FILE);
    let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (_, loaded) = load_or_create(Some(&d), Some(&spki_hex(&id))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
    assert_eq!(mode(), 0o600);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).unwrap();
    assert!(load(&d, &spki_hex(&id)).is_some());
    assert_eq!(mode(), 0o600);
}

#[cfg(windows)]
#[test]
#[ignore]
fn dpapi_round_trip() {
    use pyrovision_host_core::platform::windows::{dpapi_protect, dpapi_unprotect};
    let plain = b"pkcs8 bytes stand-in".to_vec();
    let sealed = dpapi_protect(&plain).unwrap();
    assert_ne!(sealed, plain);
    assert_eq!(dpapi_unprotect(&sealed).unwrap(), plain);
    assert!(dpapi_unprotect(&sealed[..sealed.len() - 1]).is_err());
    // And a key file written on Windows reads back
    let d = dir();
    let (id, _) = load_or_create(Some(&d), None).unwrap();
    let (again, loaded) = load_or_create(Some(&d), Some(&spki_hex(&id))).unwrap();
    assert!(matches!(loaded, Loaded::Kept));
    assert_eq!(again.key_pkcs8, id.key_pkcs8);
}
