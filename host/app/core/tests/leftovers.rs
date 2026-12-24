//! Settings › Remove Pyrovision (Linux): the list matches the package scriptlet, and removal
//! touches exactly the chosen items' paths in a scratch HOME, never what a link points at.
//! Runs in `CARGO_TARGET_TMPDIR` (inside the build folder), never the real HOME or /tmp.
#![cfg(unix)]

mod common;

use common::Harness;
use pyrovision_host_core::host::{DriverSwitch, SwitchEnd};
use pyrovision_host_core::leftovers::{self, Found, Outcome, UserEnv};
use pyrovision_host_core::platform::admin::Driver;
use pyrovision_host_core::platform::{ServicePhase, ServiceRunState};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

/// A fresh scratch folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("leftovers")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Every item present in a scratch HOME (default XDG folders), plus neighbours that must stay.
fn populated(name: &str) -> (PathBuf, UserEnv) {
    let home = scratch(name).join("home");
    let c = home.join(".config");
    std::fs::create_dir_all(c.join("systemd/user/graphical-session.target.wants")).unwrap();
    symlink(
        "/usr/lib/systemd/user/pyrovision-engine.service",
        c.join("systemd/user/graphical-session.target.wants/pyrovision-engine.service"),
    )
    .unwrap();
    write(
        &c.join("systemd/user/graphical-session.target.wants/other.service"),
        "x",
    );
    write(
        &c.join("autostart/pyrovision-host.desktop"),
        "[Desktop Entry]",
    );
    write(&c.join("autostart/other.desktop"), "[Desktop Entry]");
    write(&c.join("pyrovision/host.json"), "{}");
    write(&c.join("pyrovision/engine/engine.conf"), "x");
    write(&c.join("pyrovision-other/keep.txt"), "x");
    write(&home.join(".local/state/pyrovision/sessions.jsonl"), "x");
    write(&home.join(".local/state/other/keep"), "x");
    write(
        &home.join(".local/share/app.pyrovision.host/WebKitCache/x"),
        "x",
    );
    // The release keys of a developer's machine: a neighbour that must never go
    write(
        &home.join(".local/share/pyrovision/keys/pyrovision-update.pub"),
        "key",
    );
    let env = UserEnv::from_vars(Some(home.clone().into()), None, None, None);
    (home, env)
}

#[test]
fn the_list_is_the_scriptlets() {
    let script = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../engine/packaging/arch/pyrovision.install"),
    )
    .unwrap();
    let body = script.split("post_remove()").nth(1).unwrap();
    // Every root command, in order
    let sudo: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("sudo ") && !l.contains("ufw"))
        .collect();
    let ours: Vec<&str> = leftovers::root_items(Path::new("/"))
        .into_iter()
        .flat_map(|r| r.commands)
        .collect();
    assert_eq!(ours, sudo);
    // Every user path, from the rm lines, with HOME and no XDG overrides
    let env = UserEnv::from_vars(Some("/h".into()), None, None, None);
    let ours: Vec<String> = leftovers::user_items(&env)
        .into_iter()
        .map(|i| i.path.unwrap())
        .collect();
    let theirs: Vec<String> = body
        .lines()
        .map(|l| l.trim().trim_start_matches("# "))
        .filter(|l| l.starts_with("rm -"))
        .map(|l| {
            let quoted = l.split('"').nth(1).unwrap();
            quoted
                .replace("${XDG_CONFIG_HOME:-$HOME/.config}", "/h/.config")
                .replace("${XDG_STATE_HOME:-$HOME/.local/state}", "/h/.local/state")
                .replace("${XDG_DATA_HOME:-$HOME/.local/share}", "/h/.local/share")
        })
        .collect();
    assert_eq!(ours, theirs);
}

#[test]
fn removes_exactly_the_chosen_items() {
    let (home, env) = populated("chosen");
    let listed = leftovers::user_items(&env);
    assert!(
        listed.iter().all(|i| i.found == Found::Present),
        "{listed:?}"
    );
    let done = leftovers::remove(
        &leftovers::targets(&env),
        &ids(&["engine-login", "autostart", "state", "web-data"]),
    )
    .unwrap();
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    assert_eq!(done.len(), 4);
    let c = home.join(".config");
    assert!(std::fs::symlink_metadata(
        c.join("systemd/user/graphical-session.target.wants/pyrovision-engine.service")
    )
    .is_err());
    assert!(!c.join("autostart/pyrovision-host.desktop").exists());
    assert!(!home.join(".local/state/pyrovision").exists());
    assert!(!home.join(".local/share/app.pyrovision.host").exists());
    // Not chosen: pairings and settings stay
    assert!(c.join("pyrovision/host.json").exists());
    assert!(c.join("pyrovision/engine/engine.conf").exists());
    // Neighbours stay
    for p in [
        "systemd/user/graphical-session.target.wants/other.service",
        "autostart/other.desktop",
        "pyrovision-other/keep.txt",
    ] {
        assert!(c.join(p).exists(), "{p}");
    }
    assert!(home.join(".local/state/other/keep").exists());
    assert!(home
        .join(".local/share/pyrovision/keys/pyrovision-update.pub")
        .exists());
    // Again: nothing there is fine
    let again = leftovers::remove(&leftovers::targets(&env), &ids(&["state", "web-data"])).unwrap();
    assert!(again.iter().all(|r| r.ok));
    assert!(leftovers::user_items(&env)
        .iter()
        .filter(|i| i.id != "config")
        .all(|i| i.found == Found::Nothing));
    // Then the settings too, when chosen
    leftovers::remove(&leftovers::targets(&env), &ids(&["config"])).unwrap();
    assert!(!c.join("pyrovision").exists());
    assert!(c.join("pyrovision-other/keep.txt").exists());
}

#[test]
fn links_are_removed_themselves_never_followed() {
    let base = scratch("links");
    let home = base.join("home");
    let outside = base.join("outside");
    write(&outside.join("victim-dir/precious"), "x");
    write(&outside.join("victim-file"), "x");
    write(&outside.join("inner-target/precious"), "x");
    // A folder item that is a link to a folder elsewhere
    std::fs::create_dir_all(home.join(".local/state")).unwrap();
    symlink(
        outside.join("victim-dir"),
        home.join(".local/state/pyrovision"),
    )
    .unwrap();
    // A file item that is a link to a file elsewhere
    std::fs::create_dir_all(home.join(".config/autostart")).unwrap();
    symlink(
        outside.join("victim-file"),
        home.join(".config/autostart/pyrovision-host.desktop"),
    )
    .unwrap();
    // A real folder holding a link to a folder elsewhere
    write(&home.join(".config/pyrovision/host.json"), "{}");
    symlink(
        outside.join("inner-target"),
        home.join(".config/pyrovision/linked"),
    )
    .unwrap();
    let env = UserEnv::from_vars(Some(home.clone().into()), None, None, None);
    let done = leftovers::remove(
        &leftovers::targets(&env),
        &ids(&["state", "autostart", "config"]),
    )
    .unwrap();
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    assert!(std::fs::symlink_metadata(home.join(".local/state/pyrovision")).is_err());
    assert!(
        std::fs::symlink_metadata(home.join(".config/autostart/pyrovision-host.desktop")).is_err()
    );
    assert!(!home.join(".config/pyrovision").exists());
    assert!(outside.join("victim-dir/precious").exists());
    assert!(outside.join("victim-file").exists());
    assert!(outside.join("inner-target/precious").exists());
}

#[test]
fn a_folder_where_a_file_belongs_is_left() {
    let home = scratch("folder-file").join("home");
    write(
        &home.join(".config/autostart/pyrovision-host.desktop/inside"),
        "x",
    );
    let env = UserEnv::from_vars(Some(home.clone().into()), None, None, None);
    let item = leftovers::user_items(&env)
        .into_iter()
        .find(|i| i.id == "autostart")
        .unwrap();
    assert_eq!(item.found, Found::Other);
    let done = leftovers::remove(&leftovers::targets(&env), &ids(&["autostart"])).unwrap();
    assert!(!done[0].ok);
    assert!(done[0].reason.is_some());
    assert!(home
        .join(".config/autostart/pyrovision-host.desktop/inside")
        .exists());
}

#[test]
fn xdg_overrides_decide_where_and_home_stays_untouched() {
    let base = scratch("xdg");
    let home = base.join("home");
    let (conf, state, data) = (base.join("conf"), base.join("state"), base.join("data"));
    // The same names under HOME's defaults must stay: the overrides say where the items are
    for root in [home.join(".config"), conf.clone()] {
        write(&root.join("pyrovision/host.json"), "{}");
        write(&root.join("autostart/pyrovision-host.desktop"), "x");
    }
    for root in [home.join(".local/state"), state.clone()] {
        write(&root.join("pyrovision/x"), "x");
    }
    for root in [home.join(".local/share"), data.clone()] {
        write(&root.join("app.pyrovision.host/x"), "x");
    }
    let env = UserEnv::from_vars(
        Some(home.clone().into()),
        Some(conf.clone().into()),
        Some(state.clone().into()),
        Some(data.clone().into()),
    );
    let all: Vec<String> = leftovers::user_ids().map(String::from).collect();
    let done = leftovers::remove(&leftovers::targets(&env), &all).unwrap();
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    assert!(!conf.join("pyrovision").exists());
    assert!(!conf.join("autostart/pyrovision-host.desktop").exists());
    assert!(!state.join("pyrovision").exists());
    assert!(!data.join("app.pyrovision.host").exists());
    assert!(home.join(".config/pyrovision/host.json").exists());
    assert!(home
        .join(".config/autostart/pyrovision-host.desktop")
        .exists());
    assert!(home.join(".local/state/pyrovision/x").exists());
    assert!(home.join(".local/share/app.pyrovision.host/x").exists());
}

#[test]
fn unknown_ids_touch_nothing() {
    let (home, env) = populated("unknown");
    assert!(leftovers::remove(&leftovers::targets(&env), &ids(&["state", "../keys"])).is_err());
    assert!(leftovers::remove(&leftovers::targets(&env), &ids(&[])).is_err());
    assert!(home.join(".local/state/pyrovision/sessions.jsonl").exists());
}

#[test]
fn root_items_are_checked_under_the_given_root() {
    let root = scratch("root");
    assert!(leftovers::root_items(&root).iter().all(|r| !r.found));
    write(
        &root.join("etc/systemd/system/pyrovision-engine-install.service"),
        "x",
    );
    std::fs::create_dir_all(root.join("var/lib/pyrovision-installer")).unwrap();
    let found: Vec<_> = leftovers::root_items(&root)
        .into_iter()
        .map(|r| (r.id, r.found))
        .collect();
    assert_eq!(
        found,
        [
            ("installer-service", true),
            ("installer-checker", false),
            ("installer-inbox", true)
        ]
    );
}

#[test]
fn a_permission_denied_item_stays_with_the_reason() {
    let (home, env) = populated("denied");
    let folder = home.join(".local/state/pyrovision");
    let mode = |m: u32| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m));
    mode(0o555).unwrap();
    // As root (or with CAP_DAC_OVERRIDE) the folder stays writable: nothing to test then
    if unsafe { libc::geteuid() } == 0 || std::fs::write(folder.join("probe"), "x").is_ok() {
        mode(0o755).unwrap();
        eprintln!("skipped: this user can write a read-only folder (root)");
        return;
    }
    let done = leftovers::remove(&leftovers::targets(&env), &ids(&["state", "autostart"]));
    mode(0o755).unwrap();
    let done = done.unwrap();
    let state = done.iter().find(|r| r.id == "state").unwrap();
    assert!(!state.ok, "{state:?}");
    let reason = state.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("ermission denied"), "{reason}");
    assert!(folder.join("sessions.jsonl").exists());
    // The other item still went
    let autostart = done.iter().find(|r| r.id == "autostart").unwrap();
    assert!(autostart.ok && autostart.reason.is_none(), "{autostart:?}");
    assert!(!home
        .join(".config/autostart/pyrovision-host.desktop")
        .exists());
}

/// Remove Pyrovision as the window does it: list, then remove what was listed.
async fn remove_listed(
    h: &Harness,
    env: &UserEnv,
    ids: Vec<String>,
) -> pyrovision_host_core::Result<Outcome> {
    h.host.scan_leftovers(env, Path::new("/nonexistent-root"));
    h.host.remove_leftovers(ids).await
}

fn not_stopped(o: Outcome) -> String {
    match o {
        Outcome::NotStopped { reason } => reason,
        Outcome::Removed { items } => panic!("removed: {items:?}"),
    }
}

fn removed(o: Outcome) -> Vec<leftovers::Removed> {
    match o {
        Outcome::Removed { items } => items,
        Outcome::NotStopped { reason } => panic!("not stopped: {reason}"),
    }
}

#[tokio::test]
async fn an_engine_that_doesnt_stop_means_nothing_is_removed() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().engine_stop_error = Some("Access denied".into());
    let (home, env) = populated("stop-fails");
    let why = not_stopped(
        remove_listed(&h, &env, ids(&["state", "web-data"]))
            .await
            .unwrap(),
    );
    assert!(
        why.contains("didn't stop") && why.contains("nothing was removed"),
        "{why}"
    );
    assert!(why.contains("systemctl --user stop fake-engine"), "{why}");
    assert!(home.join(".local/state/pyrovision/sessions.jsonl").exists());
    assert!(home
        .join(".local/share/app.pyrovision.host/WebKitCache/x")
        .exists());
    // Nothing pending, and the engine can be started again
    assert!(h.host.finish_removal().await.is_none());
    h.fake.state.lock().unwrap().engine_stop_error = None;
    h.host.start_engine().await.unwrap();
}

#[tokio::test]
async fn a_stop_counts_only_on_positive_answers() {
    let h = Harness::new().await;
    let (home, env) = populated("positive");
    let one = || ids(&["state"]);
    // The service manager still says active after the stop (it came back, or never went)
    h.fake.state.lock().unwrap().engine_run_state = Some(ServiceRunState {
        phase: ServicePhase::Active,
        restarts: 1,
        active_for_s: Some(1),
        detail: "active/running".into(),
    });
    h.engine.stop().await;
    not_stopped(remove_listed(&h, &env, one()).await.unwrap());
    // The service manager gives no answer
    h.fake.state.lock().unwrap().engine_run_state = None;
    h.fake.state.lock().unwrap().engine_status_unknown = true;
    not_stopped(remove_listed(&h, &env, one()).await.unwrap());
    h.fake.state.lock().unwrap().engine_status_unknown = false;
    // Stopped as far as the service manager knows, but the API still answers
    h.engine.restart().await;
    not_stopped(remove_listed(&h, &env, one()).await.unwrap());
    assert!(home.join(".local/state/pyrovision/sessions.jsonl").exists());
    // Both say stopped
    h.engine.stop().await;
    let done = removed(remove_listed(&h, &env, one()).await.unwrap());
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    assert!(!home.join(".local/state/pyrovision").exists());
}

#[tokio::test]
async fn after_a_removal_the_engine_stays_stopped_and_the_second_pass_runs_once() {
    let h = Harness::new().await;
    let (home, env) = populated("pending");
    // Refused ids: nothing stops, nothing pending
    assert!(remove_listed(&h, &env, ids(&["state", "../x"]))
        .await
        .is_err());
    assert!(h.fake.state.lock().unwrap().engine_active);
    assert!(h.host.finish_removal().await.is_none());

    h.engine.stop().await;
    removed(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    assert!(!h.fake.state.lock().unwrap().engine_active);
    // Nothing starts it again from here
    for r in [
        h.host.start_engine().await,
        h.host.restart_engine().await,
        h.host
            .start_update(vec![
                "/nowhere/pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst".into()
            ])
            .await,
        h.host.run_fix("autostart").await,
        h.host.run_fix("firewall").await,
        h.host.run_fix("engine").await,
        h.host.set_autostart(true).await,
    ] {
        let e = r.unwrap_err();
        assert!(e.message.contains("being removed"), "{}", e.message);
    }
    assert!(!h.fake.state.lock().unwrap().engine_active);
    // A stream record written while the app closed: the second pass takes it, once
    write(&home.join(".local/state/pyrovision/sessions.jsonl"), "x");
    let again = h.host.finish_removal().await.unwrap();
    assert!(again.iter().all(|r| r.ok), "{again:?}");
    assert!(!home.join(".local/state/pyrovision").exists());
    assert!(h.host.finish_removal().await.is_none());
}

/// The lock and sleep settings a fix turned off are listed and go back first, before the
/// items (their kept values live in "Pairings and settings"); one that can't go back says so.
#[tokio::test]
async fn the_session_settings_go_back_before_anything_is_removed() {
    let h = Harness::new().await;
    let (_home, env) = populated("session-back");
    {
        let mut st = h.fake.state.lock().unwrap();
        st.session_kept = vec![
            ("session_lock", "Automatic lock"),
            ("session_sleep", "Sleep when idle"),
        ];
        st.session_put_back_error = vec!["session_sleep"];
    }
    let listed = h.host.scan_leftovers(&env, Path::new("/nonexistent-root"));
    assert_eq!(
        listed.session.iter().map(|s| s.label).collect::<Vec<_>>(),
        ["Automatic lock", "Sleep when idle"]
    );
    // Not stopped: nothing put back either
    h.fake.state.lock().unwrap().engine_stop_error = Some("Access denied".into());
    not_stopped(h.host.remove_leftovers(ids(&["config"])).await.unwrap());
    assert!(!h
        .fake
        .state
        .lock()
        .unwrap()
        .log
        .iter()
        .any(|l| l.starts_with("put back")));
    h.fake.state.lock().unwrap().engine_stop_error = None;
    h.engine.stop().await;
    let done = removed(h.host.remove_leftovers(ids(&["config"])).await.unwrap());
    let got: Vec<(&str, bool)> = done.iter().map(|r| (r.id.as_str(), r.ok)).collect();
    assert_eq!(
        got,
        [
            ("session_lock", true),
            ("session_sleep", false),
            ("config", true)
        ]
    );
    let sleep = &done[1];
    assert!(sleep.path.is_none() && sleep.command.is_none() && !sleep.changed);
    assert_eq!(sleep.reason.as_deref(), Some("gsettings failed"));
    // The second pass doesn't put anything back again
    assert!(h
        .host
        .finish_removal()
        .await
        .unwrap()
        .iter()
        .all(|r| r.id == "config"));
}

#[derive(Debug)]
struct ReadySwitch;

impl DriverSwitch for ReadySwitch {
    fn ready(&self, _: Driver) -> bool {
        true
    }
    fn switch(&self, _: Driver, _: bool, _: &dyn Fn()) -> pyrovision_host_core::Result<SwitchEnd> {
        Ok(SwitchEnd::Done)
    }
}

/// A driver change starts the engine again when it ends, so neither runs beside the other.
#[tokio::test]
async fn a_removal_and_a_driver_change_exclude_each_other() {
    let h = Harness::with(|o| o.driver_switch = Some(std::sync::Arc::new(ReadySwitch))).await;
    let (_home, env) = populated("driver-change");
    h.fake.state.lock().unwrap().driver_change = true;
    let why = not_stopped(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    assert!(why.contains("driver change is still running"), "{why}");
    assert!(!h.fake.log().iter().any(|l| l.starts_with("engine ")));
    // Given up: nothing is held back
    h.fake.state.lock().unwrap().driver_change = false;
    h.host.switch_driver(Driver::Display, true).await.unwrap();
    h.host.start_engine().await.unwrap();
    h.engine.stop().await;
    removed(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    let e = h.host.switch_driver(Driver::Display, true).await;
    assert!(e.unwrap_err().message.contains("being removed"));
}

/// After a removal that may have taken the settings folder, a device still talking doesn't
/// bring host.json back: not the minute save, not Quit's (B02-07).
#[tokio::test]
async fn after_a_removal_the_settings_are_not_written_again() {
    use pyrovision_host_core::store::{self, Store};
    let path = scratch("no-save-after").join(store::CONFIG_FILE);
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let token = h.pair("tv-1").await;
    let (_home, env) = populated("no-save-after-home");
    h.engine.stop().await;
    removed(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    // As if the removal took the Host's own settings folder
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    let ip: std::net::IpAddr = "192.0.2.40".parse().unwrap();
    assert!(h.host.authenticate_from(&token, Some(ip)).is_some());
    h.host.flush_last_seen_now();
    h.host.on_quit(pyrovision_host_core::QuitStop::Skip);
    assert!(!path.parent().unwrap().exists());
}

#[tokio::test]
async fn the_second_pass_is_skipped_when_the_engine_runs_again() {
    let h = Harness::new().await;
    let (home, env) = populated("second-skip");
    h.engine.stop().await;
    removed(remove_listed(&h, &env, ids(&["config"])).await.unwrap());
    // Started from outside (a terminal), and it wrote its settings again
    h.engine.restart().await;
    h.fake.state.lock().unwrap().engine_active = true;
    h.fake.state.lock().unwrap().engine_stop_error = Some("Access denied".into());
    write(&home.join(".config/pyrovision/host.json"), "{}");
    assert!(h.host.finish_removal().await.is_none());
    assert!(home.join(".config/pyrovision/host.json").exists());
    // Nothing is pending any more
    assert!(h.host.finish_removal().await.is_none());
}

#[test]
fn the_list_and_the_app_read_xdg_config_home_alike() {
    use pyrovision_host_core::store::config_home_from;
    let home = Some("/home/jo".into());
    for (xdg, want) in [
        (None, "/home/jo/.config"),
        (Some(""), "/home/jo/.config"),
        (Some("relative/conf"), "/home/jo/.config"),
        (Some("/x/conf"), "/x/conf"),
    ] {
        let xdg = xdg.map(std::ffi::OsString::from);
        assert_eq!(config_home_from(xdg.clone(), home.clone()), Path::new(want));
        let listed = UserEnv::from_vars(home.clone(), xdg, None, None);
        let config = leftovers::user_items(&listed)
            .into_iter()
            .find(|i| i.id == "config")
            .unwrap();
        assert_eq!(config.path.unwrap(), format!("{want}/pyrovision"));
    }
}

/// The Host's own login entry, as it writes it.
const OUR_DESKTOP: &str =
    "[Desktop Entry]\nType=Application\nName=Pyrovision\nExec=/usr/bin/pyrovision-host --minimized\n";

/// HOME and a working directory, with `XDG_CONFIG_HOME=rel` resolving under both.
fn old_locations(name: &str) -> (PathBuf, PathBuf, UserEnv) {
    let base = scratch(name);
    let (home, cwd) = (base.join("home"), base.join("cwd"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let env = UserEnv::from_vars(Some(home.clone().into()), Some("rel".into()), None, None)
        .with_old_config(Some("rel".into()), Some(cwd.clone()));
    (home, cwd, env)
}

fn listed_old(env: &UserEnv) -> Vec<(&'static str, String)> {
    leftovers::user_items(env)
        .into_iter()
        .filter(|i| i.id.starts_with("old-"))
        .map(|i| (i.id, i.path.unwrap()))
        .collect()
}

#[test]
fn only_the_hosts_own_files_are_listed_at_the_older_location() {
    let (home, cwd, env) = old_locations("old-ours");
    // A project folder (a git checkout named pyrovision, even with a host.json in it), a
    // folder without host.json, and someone else's login entry: none is listed
    write(&cwd.join("rel/pyrovision/host.json"), "{}");
    write(&cwd.join("rel/pyrovision/.git/HEAD"), "ref");
    write(&home.join("rel/pyrovision/notes.txt"), "x");
    write(
        &cwd.join("rel/autostart/pyrovision-host.desktop"),
        "[Desktop Entry]\nName=Other\nExec=/usr/bin/other\n",
    );
    assert!(listed_old(&env).is_empty(), "{:?}", listed_old(&env));
    // A `.` value from inside a repo: the repo itself is never offered
    let repo = scratch("old-dot").join("Work");
    write(&repo.join("pyrovision/host.json"), "{}");
    write(&repo.join("pyrovision/Cargo.toml"), "x");
    let env = UserEnv::from_vars(Some("/home/nobody".into()), Some(".".into()), None, None)
        .with_old_config(Some(".".into()), Some(repo));
    assert!(listed_old(&env).is_empty());
    // The Host's own: listed
    write(&home.join("rel/pyrovision/host.json"), "{}");
    write(
        &home.join("rel/autostart/pyrovision-host.desktop"),
        OUR_DESKTOP,
    );
    let env = UserEnv::from_vars(Some(home.clone().into()), Some("rel".into()), None, None)
        .with_old_config(Some("rel".into()), Some(cwd));
    assert_eq!(
        listed_old(&env),
        [
            (
                "old-autostart-home",
                home.join("rel/autostart/pyrovision-host.desktop")
                    .display()
                    .to_string()
            ),
            (
                "old-config-home",
                home.join("rel/pyrovision").display().to_string()
            ),
        ]
    );
    // An absolute value has no older location
    let env = UserEnv::from_vars(Some(home.into()), Some("/x".into()), None, None)
        .with_old_config(Some("/x".into()), None);
    assert_eq!(leftovers::user_items(&env).len(), 5);
}

#[tokio::test]
async fn two_older_locations_are_two_items_and_only_the_chosen_one_goes() {
    let h = Harness::new().await;
    let (home, cwd, env) = old_locations("old-two");
    for root in [&cwd, &home] {
        write(&root.join("rel/pyrovision/host.json"), "{}");
    }
    let listed = listed_old(&env);
    assert_eq!(
        listed.iter().map(|l| l.0).collect::<Vec<_>>(),
        ["old-config-cwd", "old-config-home"]
    );
    h.engine.stop().await;
    let done = removed(
        remove_listed(&h, &env, ids(&["old-config-cwd"]))
            .await
            .unwrap(),
    );
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    assert!(!cwd.join("rel/pyrovision").exists());
    assert!(home.join("rel/pyrovision/host.json").exists());
    // The second pass: the same recorded path, never the other candidate
    write(&cwd.join("rel/pyrovision/host.json"), "{}");
    h.host.finish_removal().await.unwrap();
    assert!(!cwd.join("rel/pyrovision").exists());
    assert!(home.join("rel/pyrovision/host.json").exists());
}

#[tokio::test]
async fn a_shown_path_that_vanished_takes_nothing_else() {
    let h = Harness::new().await;
    let (home, cwd, env) = old_locations("old-vanish");
    write(&cwd.join("rel/pyrovision/host.json"), "{}");
    // Only the cwd one was there when the list was shown
    h.host.scan_leftovers(&env, Path::new("/nonexistent-root"));
    std::fs::remove_dir_all(cwd.join("rel/pyrovision")).unwrap();
    write(&home.join("rel/pyrovision/host.json"), "{}");
    h.engine.stop().await;
    let done = removed(
        h.host
            .remove_leftovers(ids(&["old-config-cwd"]))
            .await
            .unwrap(),
    );
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    h.host.finish_removal().await.unwrap();
    assert!(home.join("rel/pyrovision/host.json").exists());
    // An id the shown list didn't have is refused
    h.host.scan_leftovers(&env, Path::new("/nonexistent-root"));
    std::fs::remove_dir_all(home.join("rel/pyrovision")).unwrap();
    h.host.scan_leftovers(&env, Path::new("/nonexistent-root"));
    let e = h
        .host
        .remove_leftovers(ids(&["old-config-home"]))
        .await
        .unwrap_err();
    assert!(e.message.contains("list changed"), "{}", e.message);
}

#[tokio::test]
async fn a_start_in_flight_finishes_before_the_stop() {
    let h = Harness::new().await;
    let (_home, env) = populated("race");
    h.engine.stop().await;
    h.fake.state.lock().unwrap().engine_active = false;
    // A start that takes a while on its own thread
    let (began_tx, began_rx) = std::sync::mpsc::channel::<()>();
    let began_tx = std::sync::Mutex::new(began_tx);
    *h.fake.on_engine_command.lock().unwrap() =
        Some(std::sync::Arc::new(Box::new(move |what: &str| {
            if what == "start" {
                let _ = began_tx.lock().unwrap().send(());
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        })));
    let host = h.host.clone();
    let start = tokio::spawn(async move { host.start_engine().await });
    tokio::task::spawn_blocking(move || began_rx.recv().unwrap())
        .await
        .unwrap();
    let done = removed(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    // The start finished first, then the stop: the engine is down
    start.await.unwrap().unwrap();
    let st = h.fake.state.lock().unwrap();
    assert!(!st.engine_active);
    let log: Vec<_> = st
        .log
        .iter()
        .filter(|l| l.starts_with("engine "))
        .cloned()
        .collect();
    assert_eq!(
        log.last().map(String::as_str),
        Some("engine stop"),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l == "engine start"), "{log:?}");
}

/// Hold the fake's first `what` (start, enable...) until released: (entered, release).
fn gate_first(
    h: &Harness,
    what: &'static str,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(Some((entered_tx, go_rx)));
    let hook: pyrovision_host_core::platform::fake::EngineHook = Box::new(move |w: &str| {
        if w == what {
            let first = gate.lock().unwrap().take();
            if let Some((entered, go)) = first {
                let _ = entered.send(());
                let _ = go.recv();
            }
        }
    });
    *h.fake.on_engine_command.lock().unwrap() = Some(std::sync::Arc::new(hook));
    (entered_rx, go_tx)
}

async fn entered(rx: std::sync::mpsc::Receiver<()>) {
    tokio::task::spawn_blocking(move || rx.recv().unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_start_that_hangs_gives_up_the_removal() {
    let h = Harness::with(|o| o.removal_drain_wait = std::time::Duration::from_millis(300)).await;
    let (home, env) = populated("hung");
    h.engine.stop().await;
    h.fake.state.lock().unwrap().engine_active = false;
    let (entered_rx, release) = gate_first(&h, "start");
    let host = h.host.clone();
    let hung = tokio::spawn(async move { host.start_engine().await });
    entered(entered_rx).await;
    let why = not_stopped(remove_listed(&h, &env, ids(&["state"])).await.unwrap());
    assert_eq!(
        why,
        "A start or fix is still running. Try again in a moment."
    );
    assert!(home.join(".local/state/pyrovision/sessions.jsonl").exists());
    assert!(h.host.finish_removal().await.is_none());
    // The flag is lifted: another start goes ahead
    h.host.start_engine().await.unwrap();
    release.send(()).unwrap();
    hung.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_login_switch_in_flight_finishes_before_the_removal() {
    let h = Harness::new().await;
    let (_home, env) = populated("switch");
    h.engine.stop().await;
    let (entered_rx, release) = gate_first(&h, "enable");
    let host = h.host.clone();
    let switch = tokio::spawn(async move { host.set_autostart(true).await });
    entered(entered_rx).await;
    let host = h.host.clone();
    let env2 = env.clone();
    let removal = tokio::spawn(async move {
        host.scan_leftovers(&env2, Path::new("/nonexistent-root"));
        host.remove_leftovers(ids(&["autostart"])).await
    });
    // The removal waits for the switch
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!removal.is_finished());
    release.send(()).unwrap();
    switch.await.unwrap().unwrap();
    let done = removed(removal.await.unwrap().unwrap());
    assert!(done.iter().all(|r| r.ok), "{done:?}");
    let st = h.fake.state.lock().unwrap();
    let order: Vec<_> = st
        .log
        .iter()
        .filter(|l| l.starts_with("engine enabled") || *l == "engine stop")
        .cloned()
        .collect();
    assert_eq!(order, ["engine enabled true", "engine stop"], "{order:?}");
}

#[tokio::test]
async fn an_older_item_that_changed_since_the_list_stays_in_both_passes() {
    let h = Harness::new().await;
    let (home, _cwd, env) = old_locations("old-changed");
    write(&home.join("rel/pyrovision/host.json"), "{}");
    write(
        &home.join("rel/autostart/pyrovision-host.desktop"),
        OUR_DESKTOP,
    );
    h.host.scan_leftovers(&env, Path::new("/nonexistent-root"));
    // Now a checkout, and someone else's entry
    write(&home.join("rel/pyrovision/.git/HEAD"), "ref");
    write(
        &home.join("rel/autostart/pyrovision-host.desktop"),
        "[Desktop Entry]\nName=Other\nExec=/usr/bin/other\n",
    );
    h.engine.stop().await;
    let done = removed(
        h.host
            .remove_leftovers(ids(&["old-config-home", "old-autostart-home"]))
            .await
            .unwrap(),
    );
    assert!(done.iter().all(|r| !r.ok), "{done:?}");
    assert!(done
        .iter()
        .all(|r| r.reason.as_deref() == Some(leftovers::CHANGED)));
    // Never offered as a command to run
    assert!(
        done.iter().all(|r| r.changed && r.command.is_none()),
        "{done:?}"
    );
    let again = h.host.finish_removal().await.unwrap();
    assert!(
        again
            .iter()
            .all(|r| !r.ok && r.changed && r.command.is_none()),
        "{again:?}"
    );
    assert!(home.join("rel/pyrovision/host.json").exists());
    assert!(home.join("rel/pyrovision/.git/HEAD").exists());
    assert!(home.join("rel/autostart/pyrovision-host.desktop").exists());
}
