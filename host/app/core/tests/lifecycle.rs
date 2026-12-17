//! The Host owns the engine's lifecycle and installs updates through the auto-installer:
//! start at Host start, one "Start at login" switch, stop on quit (opt-in), and local
//! package updates (copy into the inbox, read status.json, restart the engine).
//! Fake platform and a temporary installer directory: nothing on this PC is touched.

mod common;

use common::Harness;
use pyrovision_host_core::health::CheckState;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::time::{Duration, Instant};

// The Linux package update's (its tests are unix-only)
#[cfg(unix)]
const PACKAGE: &str = "pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst";

#[tokio::test]
async fn starts_a_stopped_engine_with_the_host() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_active = false;
    h.host.ensure_engine_running().await;
    assert!(h.fake.state.lock().unwrap().engine_active);
    assert!(h.fake.log().contains(&"engine start".to_string()));

    // A running engine is left alone
    let before = h.fake.log().len();
    h.host.ensure_engine_running().await;
    assert_eq!(h.fake.log().len(), before);
}

/// `pyrovision start-at-login on|off` (the Windows setup's done page) is Settings' switch: the
/// same entries change, nothing else runs, and anything but one `on` or `off` is refused.
#[test]
fn start_at_login_from_the_command_line() {
    use pyrovision_host_core::platform::fake::FakePlatform;
    use pyrovision_host_core::platform::start_at_login_cli;
    let fake = FakePlatform::new();
    let platform = fake.platform();
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for bad in [&[][..], &["yes"][..], &["on", "off"][..], &["ON"][..]] {
        assert_eq!(start_at_login_cli(&platform, &args(bad)), 2, "{bad:?}");
    }
    assert!(fake.log().is_empty(), "a refused call changes nothing");
    assert_eq!(start_at_login_cli(&platform, &args(&["on"])), 0);
    {
        let st = fake.state.lock().unwrap();
        assert!(
            st.autostart && st.engine_enabled,
            "the login entry and the engine's"
        );
    }
    assert_eq!(
        fake.log(),
        vec![
            "autostart true".to_string(),
            "engine enabled true".to_string()
        ]
    );
    // Off that leaves an entry on (VM 0029 #2: a logon task an elevated installer made) is no
    // "off": exit code 1, and the entry still reads as on
    fake.state.lock().unwrap().autostart_off_refused =
        Some("Start at login is still on: this account can't remove its task.".into());
    assert_eq!(start_at_login_cli(&platform, &args(&["off"])), 1);
    assert!(fake.state.lock().unwrap().autostart);
    fake.state.lock().unwrap().autostart_off_refused = None;
    assert_eq!(start_at_login_cli(&platform, &args(&["off"])), 0);
    let st = fake.state.lock().unwrap();
    assert!(!st.autostart && !st.engine_enabled);
    assert!(st.engine_active, "the engine isn't stopped");
}

#[tokio::test]
async fn start_at_login_is_one_switch() {
    let h = Harness::new().await;
    assert!(!h.host.ui_state().await.unwrap().autostart);
    h.host.set_autostart(true).await.unwrap();
    {
        let st = h.fake.state.lock().unwrap();
        assert!(st.autostart, "Host login entry");
        assert!(st.engine_enabled, "engine unit");
    }
    let ui = h.host.ui_state().await.unwrap();
    assert!(ui.autostart && ui.engine.enabled);

    // Only the Host's entry on (an engine unit disabled by hand) is not "on". The window
    // reads the engine unit again when Settings opens, not with every status update.
    h.fake.state.lock().unwrap().engine_enabled = false;
    assert!(h.host.ui_state().await.unwrap().autostart);
    h.host.refresh_engine_info().await;
    assert!(!h.host.ui_state().await.unwrap().autostart);
    let checks = h.host.health().await;
    let c = checks.iter().find(|c| c.id == "autostart").unwrap();
    assert_eq!(c.state, CheckState::Warn);
    assert!(
        c.detail.contains("the engine a little later"),
        "{}",
        c.detail
    );
    h.host.run_fix("autostart").await.unwrap();
    assert!(h.fake.state.lock().unwrap().engine_enabled);

    h.host.set_autostart(false).await.unwrap();
    let st = h.fake.state.lock().unwrap();
    assert!(!st.autostart && !st.engine_enabled);
    // Neither switch starts or stops the engine now
    assert!(st.engine_active);
}

#[tokio::test]
async fn stop_engine_on_quit_is_opt_in() {
    let h = Harness::new().await;
    assert!(!h.host.ui_state().await.unwrap().stop_engine_on_quit);
    h.host
        .on_quit(h.host.end_streams_before_quit().await.unwrap());
    assert!(h.fake.state.lock().unwrap().engine_active, "off by default");

    h.host.set_stop_engine_on_quit(true).unwrap();
    assert!(h.host.ui_state().await.unwrap().stop_engine_on_quit);
    h.host
        .on_quit(h.host.end_streams_before_quit().await.unwrap());
    assert!(!h.fake.state.lock().unwrap().engine_active);
}

/// Quit saves what a link request changed in memory only since the last minute's save
/// (B02-07: that save now skips settings that didn't change, and a `last_seen` that only
/// moved by seconds).
#[tokio::test]
async fn quit_saves_what_changed_in_memory() {
    use pyrovision_host_core::store::{self, Store};
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("quit-save-{}", store::random_uuid()))
        .join(store::CONFIG_FILE);
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let token = h.pair("tv-1").await;
    let ip: std::net::IpAddr = "192.0.2.40".parse().unwrap();
    assert!(h.host.authenticate_from(&token, Some(ip)).is_some());
    let on_disk = || Store::open_read_only(&path).unwrap().get().devices[0].last_address;
    assert_ne!(on_disk(), Some(ip));
    h.host
        .on_quit(h.host.end_streams_before_quit().await.unwrap());
    assert_eq!(on_disk(), Some(ip));
}

/// The poll loop's minute save (B02-07) leaves host.json alone while nothing changed, and
/// writes a change once. A file the Host didn't write (a trailing mark) shows whether it
/// was written again: the same settings would be the same bytes.
#[tokio::test]
async fn the_minute_save_leaves_unchanged_settings_alone() {
    use pyrovision_host_core::store::{self, Store};
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("minute-save-{}", store::random_uuid()))
        .join(store::CONFIG_FILE);
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let token = h.pair("tv-1").await;
    let mark = || {
        let mut body = std::fs::read(&path).unwrap();
        body.extend_from_slice(b"\n\n");
        std::fs::write(&path, body).unwrap();
    };
    let marked = || std::fs::read(&path).unwrap().ends_with(b"\n\n");
    mark();
    for _ in 0..3 {
        h.host.flush_last_seen_now();
        assert!(marked(), "written with nothing changed");
    }
    let ip: std::net::IpAddr = "192.0.2.40".parse().unwrap();
    assert!(h.host.authenticate_from(&token, Some(ip)).is_some());
    h.host.flush_last_seen_now();
    assert!(!marked(), "the change wasn't written");
    let disk = Store::open_read_only(&path).unwrap().get();
    assert_eq!(disk.devices[0].last_address, Some(ip));
    mark();
    h.host.flush_last_seen_now();
    assert!(marked(), "written twice");
}

#[tokio::test]
async fn start_and_stop_from_the_host() {
    let h = Harness::new().await;
    h.host.stop_engine().await.unwrap();
    assert!(!h.host.ui_state().await.unwrap().engine.active);
    h.host.start_engine().await.unwrap();
    let ui = h.host.ui_state().await.unwrap();
    assert!(ui.engine.active && ui.engine.installed);
    assert_eq!(ui.engine.service, "fake-engine");
}

#[cfg(unix)]
fn write_packages(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(PACKAGE), PACKAGE).unwrap();
}

/// Plays the root installer: waits for the package in the inbox (the path unit's trigger), takes
/// it and writes `status` with the result.
#[cfg(unix)]
fn fake_installer(dir: &Path, status: impl Fn() -> String + Send + 'static) {
    let inbox = dir.join("inbox");
    let status_path = dir.join("status.json");
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(30); // returns as soon as done; 5 s flaked on a loaded CI runner
        while !inbox.join(PACKAGE).exists() {
            assert!(Instant::now() < deadline, "no package in the inbox");
            std::thread::sleep(Duration::from_millis(10));
        }
        let leftovers: Vec<_> = std::fs::read_dir(&inbox)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        assert_eq!(
            std::fs::read(inbox.join(PACKAGE)).unwrap(),
            PACKAGE.as_bytes()
        );
        std::fs::remove_file(inbox.join(PACKAGE)).unwrap();
        std::fs::write(&status_path, status()).unwrap();
    });
}

#[cfg(unix)]
async fn wait_update(h: &Harness, done: &[&str]) -> pyrovision_host_core::host::UpdateView {
    let deadline = Instant::now() + Duration::from_secs(30); // returns as soon as done; 5 s flaked on a loaded CI runner
    loop {
        let u = h.host.ui_state().await.unwrap().update;
        if done.contains(&u.state.as_str()) {
            return u;
        }
        assert!(Instant::now() < deadline, "update stuck in {u:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// Linux packages: their file names hold `:`, which NTFS can't
#[cfg(unix)]
#[tokio::test]
async fn update_installs_the_package_and_restarts_the_engine() {
    let h = Harness::new().await;
    let folder = h.installer_dir.join("release");
    write_packages(&folder);
    std::fs::create_dir_all(h.installer_dir.join("inbox")).unwrap();
    // What this PC has before its first update to the one package
    {
        let mut st = h.fake.state.lock().unwrap();
        st.packages
            .insert("pyrovision-engine".into(), "2:0.1.1.e19-1".into());
        st.packages
            .insert("pyrovision-host".into(), "2:0.1.1.e19-1".into());
    }

    let scan = h.host.scan_updates(folder.to_str().unwrap()).await.unwrap();
    assert!(scan.installer_ready);
    assert_eq!(scan.sets.len(), 1);
    let set = &scan.sets[0];
    assert!(set.newer, "2:0.2.0 is newer than 2:0.1.1.e19");
    assert_eq!(
        h.host.ui_state().await.unwrap().update_folder,
        folder.to_str().unwrap()
    );

    fake_installer(&h.installer_dir, || {
        format!(
            r#"{{"time":"t","result":"installed","results":[
            {{"file":"{PACKAGE}","package":"pyrovision","result":"installed","version":"2:0.2.0-1"}}]}}"#
        )
    });
    let restarts = h.engine.state.lock().unwrap().restarts;
    h.host
        .start_update(vec![set.package.path.clone()])
        .await
        .unwrap();
    let u = wait_update(&h, &["installed", "rejected", "failed"]).await;
    assert_eq!(u.state, "installed", "{u:?}");
    assert!(u.host_restart_needed);
    assert_eq!(u.results.len(), 1);
    assert_eq!(u.results[0].package, "pyrovision");
    let msg = u.message.as_deref().unwrap();
    assert!(msg.contains("engine restarted"), "{u:?}");
    assert!(msg.contains("Restart Pyrovision"), "{u:?}");
    assert_eq!(h.engine.state.lock().unwrap().restarts, restarts + 1);
}

// Linux packages: their file names hold `:`, which NTFS can't
#[cfg(unix)]
#[tokio::test]
async fn update_reports_a_rejection() {
    let h = Harness::new().await;
    let folder = h.installer_dir.join("release");
    write_packages(&folder);
    std::fs::create_dir_all(h.installer_dir.join("inbox")).unwrap();
    // One the installed checker really writes: this version is already installed
    const REASON: &str = "2:0.2.0-1 is not newer than the installed pyrovision 2:0.2.0-1";
    fake_installer(&h.installer_dir, || {
        format!(
            r#"{{"time":"t","result":"rejected","results":[{{"file":"{PACKAGE}","package":"pyrovision",
               "result":"rejected","reason":"{REASON}"}}]}}"#
        )
    });
    let restarts = h.engine.state.lock().unwrap().restarts;
    h.host
        .start_update(vec![folder.join(PACKAGE).display().to_string()])
        .await
        .unwrap();
    let u = wait_update(&h, &["installed", "rejected", "failed"]).await;
    assert_eq!(u.state, "rejected", "{u:?}");
    assert!(!u.host_restart_needed);
    assert_eq!(u.results.len(), 1);
    assert_eq!(u.results[0].reason.as_deref(), Some(REASON));
    let msg = u.message.unwrap();
    assert_eq!(msg, format!("Not installed: {PACKAGE} (rejected)"));
    assert_eq!(h.engine.state.lock().unwrap().restarts, restarts);
}

// Linux packages: their file names hold `:`, which NTFS can't
#[cfg(unix)]
#[tokio::test]
async fn update_needs_the_installer_and_a_package() {
    let h = Harness::new().await;
    let folder = h.installer_dir.join("release");
    write_packages(&folder);

    // Nothing to install
    assert!(h.host.start_update(vec![]).await.is_err());
    // The packages it replaced aren't taken any more
    let old = folder.join("pyrovision-host-2:0.1.1.e24-1-x86_64.pkg.tar.zst");
    std::fs::write(&old, "x").unwrap();
    assert!(h
        .host
        .start_update(vec![old.display().to_string()])
        .await
        .is_err());
    // Not a package
    assert!(h
        .host
        .start_update(vec![folder.join("x.txt").display().to_string()])
        .await
        .is_err());

    // No inbox: the installer was never set up
    h.host
        .start_update(vec![folder.join(PACKAGE).display().to_string()])
        .await
        .unwrap();
    let u = wait_update(&h, &["failed", "installed", "rejected"]).await;
    assert_eq!(u.state, "failed");
    assert!(
        u.message.as_deref().unwrap().contains("setup-installer.sh"),
        "{u:?}"
    );

    // An inbox nobody empties: times out and takes its files back
    let inbox = h.installer_dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    h.host
        .start_update(vec![folder.join(PACKAGE).display().to_string()])
        .await
        .unwrap();
    let u = wait_update(&h, &["failed", "installed", "rejected"]).await;
    assert_eq!(u.state, "failed");
    let msg = u.message.as_deref().unwrap();
    assert!(
        msg.contains("didn't answer") && !msg.contains("  "),
        "{u:?}"
    );
    assert_eq!(std::fs::read_dir(&inbox).unwrap().count(), 0);
}

// An installer from before the one package never starts for this file name: say so at once
#[cfg(unix)]
#[tokio::test]
async fn an_installer_from_before_the_one_package_is_found_at_once() {
    let h = Harness::new().await;
    let folder = h.installer_dir.join("release");
    write_packages(&folder);
    let inbox = h.installer_dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let unit = h.installer_dir.join("pyrovision-engine-install.path");
    std::fs::write(
        &unit,
        "[Path]\nPathExistsGlob=/var/lib/pyrovision-installer/inbox/pyrovision-engine-*.pkg.tar.zst\n",
    )
    .unwrap();

    let scan = h.host.scan_updates(folder.to_str().unwrap()).await.unwrap();
    assert!(!scan.installer_ready);
    let err = h
        .host
        .start_update(vec![folder.join(PACKAGE).display().to_string()])
        .await
        .unwrap_err();
    assert!(
        err.message.contains("setup-installer.sh"),
        "{}",
        err.message
    );
    assert_eq!(
        std::fs::read_dir(&inbox).unwrap().count(),
        0,
        "nothing waits in the inbox to install later, unwatched"
    );

    // The new units: on it goes
    std::fs::write(
        &unit,
        "[Path]\nPathExistsGlob=/var/lib/pyrovision-installer/inbox/pyrovision-[0-9]*.pkg.tar.zst\n",
    )
    .unwrap();
    let scan = h.host.scan_updates(folder.to_str().unwrap()).await.unwrap();
    assert!(scan.installer_ready);
}

// A package carrying another checker: the running one refuses it, and the Host says how to approve it
#[cfg(unix)]
#[tokio::test]
async fn a_new_auto_installer_is_approved_by_hand() {
    let h = Harness::new().await;
    let folder = h.installer_dir.join("release");
    write_packages(&folder);
    std::fs::create_dir_all(h.installer_dir.join("inbox")).unwrap();
    fake_installer(&h.installer_dir, || {
        format!(
            r#"{{"time":"t","result":"rejected","results":[{{"file":"{PACKAGE}","package":"pyrovision","result":"rejected",
               "reason":"usr/share/pyrovision/installer/pyrovision-engine-install: this package brings a new auto-installer, which only you can approve: install this package with sudo pacman -U <file>, then run sudo /usr/share/pyrovision/installer/setup-installer.sh"}}]}}"#
        )
    });
    // Chosen by a relative path: the command names the file wherever it is run from
    let cwd = std::env::current_dir().unwrap();
    let up = "../".repeat(cwd.components().count() - 1);
    let relative = format!(
        "{up}{}",
        folder
            .join(PACKAGE)
            .display()
            .to_string()
            .trim_start_matches('/')
    );
    assert!(Path::new(&relative).is_relative() && Path::new(&relative).exists());
    h.host.start_update(vec![relative]).await.unwrap();
    let u = wait_update(&h, &["installed", "rejected", "failed"]).await;
    assert_eq!(u.state, "rejected", "{u:?}");
    let msg = u.message.unwrap();
    // The file where the user has it: the inbox copy is gone
    let original = std::fs::canonicalize(folder.join(PACKAGE))
        .unwrap()
        .display()
        .to_string();
    assert!(
        msg.contains(&format!("sudo pacman -U {original}, then sudo "))
            && msg.contains("setup-installer.sh")
            && !msg.contains("  "),
        "{msg}"
    );
    assert!(!h.installer_dir.join("inbox").join(PACKAGE).exists());
}

// Several results: "Installed" only when every file was, and the others are named
#[cfg(unix)]
#[test]
fn an_update_is_installed_only_when_every_file_is() {
    use pyrovision_host_core::host::update_summary;
    use pyrovision_host_core::updates::{InstallResult, PackageFile};
    let result = |file: &str, result: &str, reason: Option<&str>| InstallResult {
        file: file.into(),
        package: "pyrovision".into(),
        result: result.into(),
        reason: reason.map(Into::into),
        ..Default::default()
    };
    let (a, b) = (
        "pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst",
        "pyrovision-2:0.2.1-1-x86_64.pkg.tar.zst",
    );
    let files = vec![
        PackageFile {
            path: format!("/home/u/My Downloads/{a}"),
            package: "pyrovision".into(),
            version: "2:0.2.0-1".into(),
        },
        PackageFile {
            path: format!("/home/u/rel/{b}"),
            package: "pyrovision".into(),
            version: "2:0.2.1-1".into(),
        },
    ];

    let (msg, state, any) = update_summary(
        &[result(a, "installed", None), result(b, "installed", None)],
        &files,
    );
    assert_eq!((msg.as_str(), state, any), ("Installed", "installed", true));

    let (msg, state, any) = update_summary(
        &[
            result(a, "installed", None),
            result(b, "failed", Some("pacman")),
        ],
        &files,
    );
    assert_eq!(state, "failed");
    assert!(any, "something was installed: the engine restarts");
    assert_eq!(
        msg,
        format!("Installed 1 of 2; not installed: {b} (failed)")
    );

    let new = "x: this package brings a new auto-installer, which only you can approve";
    let (msg, state, any) = update_summary(
        &[
            result(a, "rejected", Some(new)),
            result(b, "rejected", Some("old")),
        ],
        &files,
    );
    assert_eq!((state, any), ("rejected", false));
    assert!(
        msg.starts_with(&format!("Not installed: {a} (rejected), {b} (rejected). ")),
        "{msg}"
    );
    // The path the user chose, quoted for the shell, and only the file that needs it
    assert!(
        msg.contains(&format!(
            "sudo pacman -U '/home/u/My Downloads/{a}', then sudo "
        )),
        "{msg}"
    );
    assert!(!msg.contains("/home/u/rel/"), "{msg}");
}
