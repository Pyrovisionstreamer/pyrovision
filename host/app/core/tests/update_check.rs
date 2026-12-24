//! The automatic update check end to end, against a local HTTP server only (never the
//! internet): the request's shape, the signature, the schedule, the sha256 check of picked
//! packages and the TV's `status.update` (link v1.12).
//!
//! The fixtures (tests/fixtures/update) were made with the project's release-manifest tool
//! (a maintainer script, not in this repository):
//! `keygen` for the two TEST key pairs, then `build --test-signer` on a folder holding
//! `pyrovision-2:0.1.0.e17-1-x86_64.pkg.tar.zst` ("package r17\n"),
//! `Pyrovision Host_0.1.1_x64-setup.exe` and `pyrovision-tv-0.1.1.apk` (TV versionCode 5),
//! giving `manifest.json` + `manifest.json.minisig` (test-key) and, built again with
//! other-key, `manifest.json.other-key.minisig` over the same bytes.

mod common;

use axum::extract::State;
use axum::http::{HeaderMap, Method, Uri};
use axum::response::IntoResponse;
use axum::Router;
use common::*;
use pyrovision_host_core::health::CheckState;
use pyrovision_host_core::host::HostOptions;
use pyrovision_host_core::model::Event;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TEST_KEY: &str = include_str!("fixtures/update/test-key.pub");
const MANIFEST: &str = include_str!("fixtures/update/manifest.json");
/// Whether the manifest's Linux packages are offered here: a Windows Host offers only its
/// own installer (`update_check::available`).
const LINUX_PACKAGES: bool = cfg!(not(windows));
const SIG: &str = include_str!("fixtures/update/manifest.json.minisig");
const OTHER_SIG: &str = include_str!("fixtures/update/manifest.json.other-key.minisig");
#[cfg(not(windows))]
const PACKAGE_FILE: &str = "pyrovision-2:0.1.0.e17-1-x86_64.pkg.tar.zst";

#[derive(Debug, Clone)]
struct Seen {
    method: Method,
    uri: Uri,
    headers: Vec<(String, String)>,
}

/// What the server answers: the manifest, and its `.minisig` (`None`: 404).
#[derive(Clone)]
struct Files {
    manifest: String,
    sig: Option<String>,
}

type Shared = (Arc<Mutex<Files>>, Arc<Mutex<Vec<Seen>>>);

/// A stand-in for the manifest's host: serves the manifest at any path and its signature at
/// any path ending `.minisig`, and records each request.
#[derive(Clone)]
struct ManifestServer {
    url: String,
    files: Arc<Mutex<Files>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl ManifestServer {
    async fn start(manifest: &str, sig: Option<&str>) -> ManifestServer {
        let files = Arc::new(Mutex::new(Files {
            manifest: manifest.into(),
            sig: sig.map(str::to_string),
        }));
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        async fn serve(
            State((files, seen)): State<Shared>,
            method: Method,
            uri: Uri,
            headers: HeaderMap,
        ) -> axum::response::Response {
            let is_sig = uri.path().ends_with(".minisig");
            // Redirects: within the same host, or to another host name for the same server
            let host = headers
                .get("host")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
                .to_string();
            let redirect = match uri.path() {
                "/redir-same/manifest.json" => Some("/manifest.json".to_string()),
                "/redir-other/manifest.json" => {
                    let port = host.rsplit(':').next().unwrap_or("");
                    Some(format!("http://localhost:{port}/manifest.json"))
                }
                _ => None,
            };
            seen.lock().unwrap().push(Seen {
                method,
                uri,
                headers: headers
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.as_str().to_string(),
                            v.to_str().unwrap_or("?").to_string(),
                        )
                    })
                    .collect(),
            });
            let f = files.lock().unwrap().clone();
            if let Some(to) = redirect {
                return (
                    axum::http::StatusCode::FOUND,
                    [(axum::http::header::LOCATION, to)],
                )
                    .into_response();
            }
            if is_sig {
                match f.sig {
                    Some(s) => ([("content-type", "text/plain")], s).into_response(),
                    None => axum::http::StatusCode::NOT_FOUND.into_response(),
                }
            } else {
                ([("content-type", "application/json")], f.manifest).into_response()
            }
        }
        let app = Router::new()
            .fallback(serve)
            .with_state((files.clone(), seen.clone()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/manifest.json", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        ManifestServer { url, files, seen }
    }

    async fn good() -> ManifestServer {
        Self::start(MANIFEST, Some(SIG)).await
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// Checks made: manifest requests.
    fn checks(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.uri.path() == "/manifest.json")
            .count()
    }

    fn serve(&self, manifest: &str, sig: Option<&str>) {
        *self.files.lock().unwrap() = Files {
            manifest: manifest.into(),
            sig: sig.map(str::to_string),
        };
    }
}

async fn harness(
    server: &ManifestServer,
    key: &str,
    tweak: impl FnOnce(&mut HostOptions),
) -> Harness {
    let (url, key) = (server.url.clone(), key.to_string());
    Harness::with(move |o| {
        o.update_manifest_url = url;
        o.update_public_key = key;
        tweak(o);
    })
    .await
}

fn installed(h: &Harness, version: &str) {
    let mut st = h.fake.state.lock().unwrap();
    st.packages.insert("pyrovision".into(), version.into());
}

async fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn plain_gets_without_identifiers() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    let view = h.host.check_for_updates().await.unwrap();
    assert_eq!(view.state, "ok");
    assert_eq!(view.latest.as_deref(), Some("0.1.0.e17"));

    let reqs = server.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.uri.path()).collect();
    assert_eq!(
        paths,
        ["/manifest.json", "/manifest.json.minisig"],
        "the manifest and its signature, nothing else"
    );
    for r in &reqs {
        check_request(&h, r);
    }
}

fn check_request(h: &Harness, r: &Seen) {
    assert_eq!(r.method, Method::GET);
    assert_eq!(r.uri.query(), None, "no query parameters");
    let names: Vec<&str> = r.headers.iter().map(|(k, _)| k.as_str()).collect();
    for name in &names {
        assert!(
            ["host", "user-agent", "accept"].contains(name),
            "unexpected header {name}: {:?}",
            r.headers
        );
    }
    let ua = r
        .headers
        .iter()
        .find(|(k, _)| k == "user-agent")
        .map(|(_, v)| v.as_str());
    assert_eq!(ua, Some("Pyrovision-Host"), "generic: no version, no OS");
    // Nothing of the PC's in the request at all: not its id, name, version or the user
    let (id, name) = h
        .host
        .store()
        .read(|c| (c.host_id.clone(), c.host_name.clone()));
    let all = format!("{} {:?}", r.uri, r.headers);
    for secret in [
        id.as_str(),
        name.as_str(),
        pyrovision_host_core::VERSION,
        KEY,
    ] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
}

// Linux packages (file names with `:`, which NTFS can't hold); a Windows Host offers only
// its own installer
#[cfg(not(windows))]
#[tokio::test]
async fn newer_packages_show_and_installs_check_sha256() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    installed(&h, "2:0.1.0.e16-1");
    let before = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(before.state, "never");
    assert!(before.auto, "on by default");
    assert!(before.key_set);

    h.host.check_for_updates().await.unwrap();
    let view = h.host.ui_state().await.unwrap().update_check;
    let a = view.available.clone().unwrap();
    assert_eq!(a.version, "0.1.0.e17");
    assert_eq!(a.notes, "PyroWave on AMD GPUs. Faster pairing.");
    assert_eq!(a.components.len(), 1);
    // The expected sha256 the update screen shows, from the signed manifest
    let files: Vec<_> = a
        .files
        .iter()
        .map(|f| (f.name.as_str(), f.sha256.as_str()))
        .collect();
    assert_eq!(
        files,
        [(
            "pyrovision-2:0.1.0.e17-1-x86_64.pkg.tar.zst",
            "75ae7627d41e23decb9b31c5f5269ce066ae3a6ac7536198222df9d2bbb4c181"
        )]
    );
    assert_eq!(
        view.page_url.as_deref(),
        Some("https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17")
    );
    assert!(view.checked_at.is_some());
    assert_eq!(
        h.host.store().read(|c| c.update_check.last_check),
        view.checked_at
    );
    assert_eq!(
        h.host.update_page_url().unwrap(),
        view.page_url.clone().unwrap()
    );

    // A damaged download is refused before anything reaches the installer
    let dir = h.installer_dir.join("downloads");
    let bad = dir.join("bad");
    let good = dir.join("good");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::create_dir_all(&good).unwrap();
    std::fs::write(bad.join(PACKAGE_FILE), b"package r17 (damaged)\n").unwrap();
    let paths = |d: &std::path::Path| vec![d.join(PACKAGE_FILE).display().to_string()];
    // (hashed while copied into the inbox, compared before anything is renamed)
    let inbox = h.installer_dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let state = |h: &Harness| {
        let h = h.host.clone();
        async move { h.ui_state().await.unwrap().update }
    };
    h.host.start_update(paths(&bad)).await.unwrap();
    let mut u = state(&h).await;
    for _ in 0..200 {
        if u.state == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        u = state(&h).await;
    }
    assert_eq!(u.state, "failed", "{u:?}");
    let msg = u.message.unwrap_or_default();
    assert!(
        msg.contains("sha256") && msg.contains(PACKAGE_FILE),
        "{msg}"
    );
    assert_eq!(
        std::fs::read_dir(&inbox).unwrap().count(),
        0,
        "nothing reached the installer, no partial copy is left"
    );

    // The published bytes go ahead, and say they were checked
    std::fs::write(good.join(PACKAGE_FILE), b"package r17\n").unwrap();
    h.host.start_update(paths(&good)).await.unwrap();
    let mut u = state(&h).await;
    for _ in 0..200 {
        if u.state == "waiting" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        u = state(&h).await;
    }
    assert_eq!(u.state, "waiting", "{u:?}");
    assert!(
        u.message
            .as_deref()
            .unwrap_or("")
            .contains("1 of the files matched the signed release list"),
        "{u:?}"
    );
    assert!(inbox.join(PACKAGE_FILE).exists());

    // Once installed, nothing is newer (the comparison follows what runs now)
    installed(&h, "2:0.1.0.e17-1");
    h.host.refresh_engine_info().await;
    assert!(h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .available
        .is_none());
}

// A Host from a .deb or .rpm (no pacman package): the update shows, in that package
// manager's order, and says the package manager installs it
#[cfg(not(windows))]
#[tokio::test]
async fn deb_installs_see_updates_managed_by_dpkg() {
    use pyrovision_host_core::pkgver::{PackageManager, SystemPackage};
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.fake.state.lock().unwrap().system_package = Some(SystemPackage {
        manager: PackageManager::Dpkg,
        name: "pyrovision-host".into(),
        version: "0.1.0.e16".into(),
    });
    h.host.refresh_engine_info().await;
    h.host.check_for_updates().await.unwrap();
    let a = h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .available
        .unwrap();
    assert_eq!(a.managed_by, Some(PackageManager::Dpkg));
    assert_eq!(a.components[0].installed, "0.1.0.e16");
    assert_eq!(a.components[0].available, "0.1.0.e17");

    // The same release from the package manager: nothing newer
    h.fake
        .state
        .lock()
        .unwrap()
        .system_package
        .as_mut()
        .unwrap()
        .version = "0.1.0.e17-1".into();
    h.host.refresh_engine_info().await;
    assert!(h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .available
        .is_none());
}

#[tokio::test]
async fn files_the_manifest_doesnt_list_are_refused_once_it_is_loaded() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |o| o.allow_unlisted_packages = false).await;
    let dir = h.installer_dir.join("local-build");
    std::fs::create_dir_all(&dir).unwrap();
    // No epoch: a `2:` in a file name is refused on Windows (os error 87), and the epoch is
    // optional for the parser; the file is unlisted either way
    let e = "pyrovision-0.1.0.e18-1-x86_64.pkg.tar.zst";
    std::fs::write(dir.join(e), b"a local build").unwrap();
    let inbox = h.installer_dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    // Before any list is loaded, nothing to check against: it goes as before
    h.host
        .start_update(vec![dir.join(e).display().to_string()])
        .await
        .unwrap();
    wait_for("the copy", || inbox.join(e).exists()).await;
    std::fs::remove_file(inbox.join(e)).unwrap();
    // With the signed list loaded: refused (before anything else is looked at), nothing
    // reaches the inbox
    h.host.check_for_updates().await.unwrap();
    let err = h
        .host
        .start_update(vec![dir.join(e).display().to_string()])
        .await
        .unwrap_err();
    assert_eq!(err.code, pyrovision_host_core::error::Code::BadRequest);
    assert!(
        err.message.contains(e) && err.message.contains("signed release list"),
        "{}",
        err.message
    );
    assert!(!inbox.join(e).exists());
    assert!(std::fs::read_dir(&inbox).unwrap().next().is_none());
}

#[tokio::test]
async fn a_developers_host_still_installs_its_own_builds() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |o| o.allow_unlisted_packages = true).await;
    h.host.check_for_updates().await.unwrap();
    let dir = h.installer_dir.join("local-build");
    std::fs::create_dir_all(&dir).unwrap();
    // No epoch: a `2:` in a file name is refused on Windows (os error 87), and the epoch is
    // optional for the parser; the file is unlisted either way
    let e = "pyrovision-0.1.0.e18-1-x86_64.pkg.tar.zst";
    std::fs::write(dir.join(e), b"a local build").unwrap();
    h.host
        .start_update(vec![dir.join(e).display().to_string()])
        .await
        .unwrap();
    let msg = h.host.ui_state().await.unwrap().update.message.unwrap();
    assert!(
        msg.contains("Not in the signed release list (a local build?)") && msg.contains(e),
        "{msg}"
    );
}

#[tokio::test]
async fn unsigned_and_badly_signed_manifests_are_refused() {
    let server = ManifestServer::start(MANIFEST, Some(OTHER_SIG)).await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    installed(&h, "2:0.1.0.e16-1");
    // The first bad signature may be the CDN serving the two files out of step: "couldn't
    // check", and once more in an hour
    assert!(h.host.check_for_updates().await.is_err());
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "failed");
    assert!(view.available.is_none() && view.latest.is_none());
    let err = view.error.unwrap();
    assert!(
        err.contains("signature") && err.contains("in an hour"),
        "{err}"
    );
    let health = h.host.health().await;
    let line = health.iter().find(|c| c.id == "update_check").unwrap();
    assert_eq!(line.state, CheckState::Unknown);
    assert!(
        line.detail.contains("Tries again in an hour"),
        "{}",
        line.detail
    );
    // The second in a row is a refusal
    assert!(h.host.check_for_updates().await.is_err());
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "refused");
    let line = h
        .host
        .cached_health()
        .into_iter()
        .find(|c| c.id == "update_check")
        .unwrap();
    assert_eq!(line.state, CheckState::Warn);
    assert!(line.detail.contains("refused"), "{}", line.detail);
    assert!(line.fix.is_none(), "no nag, no button");

    // A good one, then an unsigned one (no .minisig: 404): the good one stays, the
    // refusal shows in Health
    server.serve(MANIFEST, Some(SIG));
    h.host.check_for_updates().await.unwrap();
    server.serve(MANIFEST, None);
    // A missing signature may be the CDN too: "couldn't check" once, then refused
    assert!(h.host.check_for_updates().await.is_err());
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "failed");
    let e = h.host.check_for_updates().await.unwrap_err();
    // The toast's words follow the state (Settings › Updates' line), the reason is apart
    assert_eq!(e.message, "Update file refused and ignored.");
    assert!(e.full().contains("isn't signed"), "{}", e.full());
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "refused");
    assert_eq!(view.latest.as_deref(), Some("0.1.0.e17"));
    // Linux packages; a Windows Host offers only its own installer
    assert_eq!(view.available.is_some(), LINUX_PACKAGES);
    let line = h
        .host
        .cached_health()
        .into_iter()
        .find(|c| c.id == "update_check")
        .unwrap();
    assert_eq!(line.state, CheckState::Warn);
    assert!(
        line.reason
            .as_deref()
            .unwrap_or("")
            .contains("isn't signed"),
        "{:?}",
        line.reason
    );

    // A captive portal's page in place of both files, after a good check: once "couldn't
    // check", then refused (right after the refusal above it would be refused at once)
    server.serve(MANIFEST, Some(SIG));
    h.host.check_for_updates().await.unwrap();
    let portal = "<html>Sign in to the Wi-Fi</html>";
    server.serve(portal, Some(portal));
    assert!(h.host.check_for_updates().await.is_err());
    assert_eq!(
        h.host.ui_state().await.unwrap().update_check.state,
        "failed"
    );
    assert!(h.host.check_for_updates().await.is_err());
    assert_eq!(
        h.host.ui_state().await.unwrap().update_check.state,
        "refused"
    );
}

/// The fixture signature's trusted timestamp.
const SIGNED_AT: u64 = 1_793_574_579;

#[tokio::test]
async fn an_older_signed_manifest_is_refused() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.host.check_for_updates().await.unwrap();
    assert_eq!(
        h.host.store().read(|c| c.update_check.newest_timestamp),
        Some(SIGNED_AT)
    );
    // The same one again is fine
    h.host.check_for_updates().await.unwrap();
    // Having seen a newer one, this (correctly signed) one is a rollback
    h.host
        .store()
        .update(|c| c.update_check.newest_timestamp = Some(SIGNED_AT + 60))
        .unwrap();
    let e = h.host.check_for_updates().await.unwrap_err();
    assert!(
        e.full().contains("older than the one already seen"),
        "{}",
        e.message
    );
    // Once "couldn't check" (a stale CDN copy is possible), then refused
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "failed");
    assert!(h.host.check_for_updates().await.is_err());
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "refused");
    assert_eq!(
        h.host.store().read(|c| c.update_check.newest_timestamp),
        Some(SIGNED_AT + 60),
        "never lowered"
    );
}

#[tokio::test]
async fn the_last_good_manifest_survives_a_restart() {
    // What a check keeps in the state directory
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.host.check_for_updates().await.unwrap();
    let saved = h.state_dir.join("update-manifest.json");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), MANIFEST);
    assert_eq!(
        std::fs::read_to_string(h.state_dir.join("update-manifest.json.minisig")).unwrap(),
        SIG
    );

    // A Host started with those files knows the release without asking (verified again)
    let silent = ManifestServer::good().await;
    let dir = h.state_dir.clone();
    let h2 = harness(&silent, TEST_KEY, move |o| o.state_dir = Some(dir)).await;
    installed(&h2, "2:0.1.0.e16-1");
    let view = h2.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "ok");
    assert_eq!(view.latest.as_deref(), Some("0.1.0.e17"));
    // Linux packages; a Windows Host offers only its own installer
    assert_eq!(view.available.is_some(), LINUX_PACKAGES);
    assert!(silent.requests().is_empty());
    // Its timestamp counts as seen in this host.json too
    assert_eq!(
        h2.host.store().read(|c| c.update_check.newest_timestamp),
        Some(SIGNED_AT)
    );

    // A saved file changed on disk is dropped, not trusted
    std::fs::write(&saved, MANIFEST.replace("0.1.0.e17", "0.1.0.e99")).unwrap();
    let dir = h.state_dir.clone();
    let h3 = harness(&silent, TEST_KEY, move |o| o.state_dir = Some(dir)).await;
    let view = h3.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "never");
    assert!(view.latest.is_none());
}

/// A check that can't fetch the file (here nothing answers; on the VM an HTTP 404) never
/// reads OK, in this run or the next one (VM report 2026-11-03-0007, finding 7: the next
/// run said "OK" with the failed check's time).
#[tokio::test]
async fn a_failed_check_never_reads_ok_even_after_a_restart() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |o| {
        o.update_manifest_url = "http://127.0.0.1:9/manifest.json".into();
    })
    .await;
    assert!(h.host.check_for_updates().await.is_err());
    let line = |checks: Vec<pyrovision_host_core::health::HealthCheck>| {
        checks.into_iter().find(|c| c.id == "update_check").unwrap()
    };
    let l = line(h.host.health().await);
    assert_eq!(l.state, CheckState::Unknown, "{l:?}");
    assert!(l.detail.starts_with("Couldn't check for updates"), "{l:?}");
    assert!(h.host.store().read(|c| c.update_check.last_failed));

    // The next run of the Host, with this host.json and nothing checked yet in it
    let restart = |h: &Harness| {
        let cfg = h.host.store().read(|c| c.clone());
        let dir = h.state_dir.clone();
        pyrovision_host_core::host::Host::new(
            h.fake.platform(),
            pyrovision_host_core::store::Store::memory(cfg),
            HostOptions {
                state_dir: Some(dir),
                update_public_key: TEST_KEY.into(),
                // Nothing is fetched (no check runs), and never from the internet
                update_manifest_url: "http://127.0.0.1:9/manifest.json".into(),
                ..HostOptions::default()
            },
        )
        .unwrap()
    };
    let h2 = restart(&h);
    let l = line(h2.health().await);
    assert_eq!(l.state, CheckState::Unknown, "{l:?}");
    assert!(
        l.detail.starts_with("Couldn't check for updates (checked "),
        "{l:?}"
    );
    assert_eq!(h2.ui_state().await.unwrap().update_check.state, "failed");

    // A good check clears it, also for the next run
    let good = harness(&server, TEST_KEY, |_| {}).await;
    good.host.check_for_updates().await.unwrap();
    assert!(!good.host.store().read(|c| c.update_check.last_failed));
    let l = line(restart(&good).health().await);
    assert_eq!(l.state, CheckState::Ok, "{l:?}");
}

#[tokio::test]
async fn placeholder_key_fetches_nothing() {
    let server = ManifestServer::good().await;
    let h = harness(
        &server,
        pyrovision_host_core::update_check::KEY_PLACEHOLDER,
        |_| {},
    )
    .await;
    tokio::spawn(h.host.clone().run_update_checks());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = h.host.check_for_updates().await.unwrap_err();
    assert!(e.message.contains("signing key"), "{}", e.message);
    assert!(server.requests().is_empty(), "no request without the key");
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "no_key");
    assert!(!view.key_set);
    let line = h
        .host
        .health()
        .await
        .into_iter()
        .find(|c| c.id == "update_check")
        .unwrap();
    assert!(
        line.detail.contains("Update signing key not set"),
        "{}",
        line.detail
    );
}

#[tokio::test]
async fn automatic_check_at_start_then_once_a_day() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    tokio::spawn(h.host.clone().run_update_checks());
    let s = server.clone();
    wait_for("the start check", || s.checks() == 1).await;
    // Not again today, also not when the setting is touched
    h.host.set_update_auto(true).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.checks(), 1);
    let last = h.host.store().read(|c| c.update_check.last_check).unwrap();
    assert!(last + 5 >= pyrovision_host_core::util::now_unix());
}

#[tokio::test]
async fn a_restart_within_the_hour_skips_the_start_check() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    let ten_min_ago = pyrovision_host_core::util::now_unix() - 600;
    h.host
        .store()
        .update(|c| c.update_check.last_check = Some(ten_min_ago))
        .unwrap();
    tokio::spawn(h.host.clone().run_update_checks());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn off_means_no_automatic_check_but_check_now_works() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.host.set_update_auto(false).unwrap();
    assert!(!h.host.store().read(|c| c.update_check.auto));
    tokio::spawn(h.host.clone().run_update_checks());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(server.requests().is_empty(), "off: nothing automatic");
    let view = h.host.check_for_updates().await.unwrap();
    assert_eq!(view.state, "ok");
    assert!(!view.auto);
    assert_eq!(server.checks(), 1, "Check now works while off");
    // Turning it on again: the start check already counts (checked a moment ago)
    h.host.set_update_auto(true).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.checks(), 1);
}

#[tokio::test]
async fn no_automatic_check_while_streaming() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    assert!(h.host.current_status().unwrap().streaming);
    tokio::spawn(h.host.clone().run_update_checks());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(server.requests().is_empty(), "waits for the stream to end");
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    let s = server.clone();
    wait_for("the check after the stream", || s.checks() == 1).await;
}

#[tokio::test]
async fn tv_hears_about_a_newer_tv_app() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    let token = h.pair("tv-upd").await;
    let status = |h: &Harness, token: String| {
        let req = h.get(&token, "/v1/status");
        async move { req.send().await.unwrap().json::<Value>().await.unwrap() }
    };
    assert!(status(&h, token.clone()).await.get("update").is_none());

    let r = h
        .post(
            &token,
            "/v1/client/app",
            json!({"versionCode": 4, "versionName": "0.1.0"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({}));
    let ui = serde_json::to_value(h.host.ui_state().await.unwrap()).unwrap();
    assert_eq!(
        ui["devices"][0]["app"],
        json!({"versionCode": 4, "versionName": "0.1.0"})
    );
    // No manifest yet: nothing to say
    assert!(status(&h, token.clone()).await.get("update").is_none());

    h.host.check_for_updates().await.unwrap();
    let s = status(&h, token.clone()).await;
    assert_eq!(
        s["update"],
        json!({"tv": {
            "versionCode": 5, "versionName": "0.1.1",
            "notes": "PyroWave on AMD GPUs. Faster pairing.",
            "page_url": "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e17"
        }})
    );

    // A re-pair of the same TV keeps what it said
    let token = h.pair("tv-upd").await;
    assert_eq!(
        status(&h, token.clone()).await["update"]["tv"]["versionCode"],
        5
    );

    // Up to date: left out
    let r = h
        .post(
            &token,
            "/v1/client/app",
            json!({"versionCode": 5, "versionName": "0.1.1"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(status(&h, token.clone()).await.get("update").is_none());

    // Another TV that never said its version hears nothing
    let other = h.pair("tv-quiet").await;
    assert!(status(&h, other).await.get("update").is_none());
}

#[tokio::test]
async fn client_app_bad_bodies_and_auth() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    let token = h.pair("tv-upd").await;
    for bad in [
        json!({}),
        json!({"versionCode": 0}),
        json!({"versionCode": -3}),
        json!({"versionCode": 1.5}),
        json!({"versionCode": "5"}),
        json!({"versionCode": 2_200_000_000u64}),
        json!({"versionCode": 5, "versionName": "x".repeat(65)}),
        json!({"versionCode": 5, "versionName": "a\nb"}),
        json!([1]),
    ] {
        let r = h
            .post(&token, "/v1/client/app", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "bad_request");
    }
    // versionName is optional; unknown fields are ignored
    let r = h
        .post(
            &token,
            "/v1/client/app",
            json!({"versionCode": 7, "flavor": "fire"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = h
        .post("nope", "/v1/client/app", json!({"versionCode": 7}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

/// v1.19: the kind is kept and shown, an unknown one counts as absent without costing the version,
/// and a report without one clears it.
#[tokio::test]
async fn client_app_kind() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    let token = h.pair("tv-kind").await;
    let mut events = h.host.subscribe();
    let mut told = move || {
        let mut n = 0;
        while let Ok(e) = events.try_recv() {
            n += usize::from(matches!(e, Event::Pairing));
        }
        n
    };
    let v = json!({"versionCode": 7, "versionName": "0.3.0"});
    let with = |kind: Value| {
        let mut b = v.clone();
        b["kind"] = kind;
        b
    };
    told();
    for (body, kept, news) in [
        (v.clone(), v.clone(), 1),
        // The same version, now with a kind: written
        (with(json!("tv")), with(json!("tv")), 1),
        (with(json!("tv")), with(json!("tv")), 0),
        (with(json!("phone")), with(json!("phone")), 1),
        (with(json!("tablet")), with(json!("tablet")), 1),
        (with(json!("watch")), v.clone(), 1),
        (with(json!("TV")), v.clone(), 0),
        (with(json!(null)), v.clone(), 0),
        (with(json!(3)), v.clone(), 0),
        (with(json!({"a": [1]})), v.clone(), 0),
        (with(json!("tv")), with(json!("tv")), 1),
        // An older app again
        (v.clone(), v.clone(), 1),
        (with(json!("phone")), with(json!("phone")), 1),
    ] {
        let r = h
            .post(&token, "/v1/client/app", body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{body}");
        let ui = serde_json::to_value(h.host.ui_state().await.unwrap()).unwrap();
        assert_eq!(ui["devices"][0]["app"], kept, "{body}");
        assert_eq!(told(), news, "{body}");
    }
    // As host.json has it, and read back at the next start
    let saved = h
        .host
        .store()
        .read(|c| serde_json::to_value(&c.devices[0]).unwrap());
    assert_eq!(saved["app"], with(json!("phone")));
    let again: pyrovision_host_core::store::PairedDevice = serde_json::from_value(saved).unwrap();
    assert_eq!(
        serde_json::to_value(again.app).unwrap(),
        with(json!("phone"))
    );
}

#[tokio::test]
async fn redirects_stay_on_the_same_host() {
    use pyrovision_host_core::update_check::{fetch, CheckError};
    let server = ManifestServer::good().await;
    let base = server.url.trim_end_matches("/manifest.json").to_string();
    // Same host: followed (the manifest from /manifest.json, the signature as asked)
    let (body, sig) = fetch(
        &format!("{base}/redir-same/manifest.json"),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(body, MANIFEST.as_bytes());
    assert_eq!(sig.as_deref(), Some(SIG));
    // Another host name: not followed (the 302 itself is the answer, an error)
    let before = server.checks();
    let e = fetch(
        &format!("{base}/redir-other/manifest.json"),
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert_eq!(e, CheckError::Fetch("HTTP 302".into()));
    assert_eq!(server.checks(), before, "localhost was never asked");
}

#[tokio::test]
async fn a_bad_signature_is_retried_once_then_refused() {
    let server = ManifestServer::start(MANIFEST, Some(OTHER_SIG)).await;
    let h = harness(&server, TEST_KEY, |o| {
        o.update_retry_after = Duration::from_secs(1)
    })
    .await;
    tokio::spawn(h.host.clone().run_update_checks());
    let s = server.clone();
    wait_for("the start check", || s.checks() == 1).await;
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "failed");
    assert!(view.error.unwrap().contains("tries again in an hour"));
    // The retry comes by itself (here after a second), and is the last one today
    for _ in 0..40 {
        if server.checks() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(server.checks(), 2);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        h.host.ui_state().await.unwrap().update_check.state,
        "refused"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(server.checks(), 2, "no third look today");
}

#[tokio::test]
async fn check_now_while_off_doesnt_promise_a_retry() {
    let server = ManifestServer::start(MANIFEST, Some(OTHER_SIG)).await;
    let h = harness(&server, TEST_KEY, |_| {}).await;
    h.host.set_update_auto(false).unwrap();
    assert!(h.host.check_for_updates().await.is_err());
    let err = h.host.ui_state().await.unwrap().update_check.error.unwrap();
    assert!(err.contains("check again later"), "{err}");
    assert!(!err.contains("in an hour"), "{err}");
}

#[tokio::test]
async fn signing_times_follow_this_clock() {
    // This PC's clock for the test: an hour after the fixture manifest was signed
    let clock = SIGNED_AT + 3600;
    let ahead = (
        include_str!("fixtures/update/manifest.ahead12h.json"),
        include_str!("fixtures/update/manifest.ahead12h.json.minisig"),
    ); // signed SIGNED_AT + 12 h: a signer clock running ahead (within a day)
    let later = (
        include_str!("fixtures/update/manifest.later.json"),
        include_str!("fixtures/update/manifest.later.json.minisig"),
    ); // signed SIGNED_AT + 2 h: a fix signed after this Host's check
    let future = include_str!("fixtures/update/manifest.json.future.minisig"); // year 2100
    let server = ManifestServer::start(ahead.0, Some(ahead.1)).await;
    let h = harness(&server, TEST_KEY, move |o| o.update_clock = Some(clock)).await;
    let newest = |h: &Harness| h.host.store().read(|c| c.update_check.newest_timestamp);

    // Ahead by 12 h: taken, but what is kept is this clock, never the future time
    h.host.check_for_updates().await.unwrap();
    assert_eq!(newest(&h), Some(clock));

    // An older one (signed before this clock's kept time): refused, after the one retry
    server.serve(MANIFEST, Some(SIG));
    let e = h.host.check_for_updates().await.unwrap_err();
    assert!(e.full().contains("older"), "{}", e.full());
    // The first bad one in a row is "couldn't check" (a stale CDN copy is possible)
    assert_eq!(e.message, "Couldn't check for updates.");

    // Recovery is just signing again with a correct clock: a manifest signed after the
    // kept time is taken (no hand reset)
    server.serve(later.0, Some(later.1));
    h.host.check_for_updates().await.unwrap();
    assert_eq!(newest(&h), Some(clock), "still never ahead of this clock");

    // More than a day ahead: "couldn't check" with one retry, then refused; never stored
    server.serve(MANIFEST, Some(future));
    let e = h.host.check_for_updates().await.unwrap_err();
    assert!(e.full().contains("check this PC's clock"), "{}", e.full());
    // The toast says the sentence; the reason shows on the line under it
    assert_eq!(e.message, "Couldn't check for updates.");
    let view = h.host.ui_state().await.unwrap().update_check;
    assert_eq!(view.state, "failed");
    let line = h
        .host
        .health()
        .await
        .into_iter()
        .find(|c| c.id == "update_check")
        .unwrap();
    assert_eq!(line.state, CheckState::Unknown);
    assert!(
        line.reason
            .as_deref()
            .unwrap_or("")
            .contains("in the future"),
        "{:?}",
        line.reason
    );
    assert!(h.host.check_for_updates().await.is_err());
    assert_eq!(
        h.host.ui_state().await.unwrap().update_check.state,
        "refused"
    );
    assert_eq!(newest(&h), Some(clock));
    // The good one it had stays
    assert_eq!(
        h.host
            .ui_state()
            .await
            .unwrap()
            .update_check
            .latest
            .as_deref(),
        Some("0.1.0.e17")
    );
}

#[tokio::test]
async fn a_clock_that_went_back_shows_in_health() {
    // An earlier run, with the clock 3 h later, kept SIGNED_AT + 3 h; now it says + 1 h
    let server = ManifestServer::start(
        include_str!("fixtures/update/manifest.later.json"),
        Some(include_str!("fixtures/update/manifest.later.json.minisig")),
    )
    .await; // signed SIGNED_AT + 2 h
    let h = harness(&server, TEST_KEY, |o| {
        o.update_clock = Some(SIGNED_AT + 3600)
    })
    .await;
    h.host
        .store()
        .update(|c| c.update_check.newest_timestamp = Some(SIGNED_AT + 3 * 3600))
        .unwrap();
    // min(kept, this clock) is the floor: one signed after this clock's time is taken
    h.host.check_for_updates().await.unwrap();
    let line = h
        .host
        .health()
        .await
        .into_iter()
        .find(|c| c.id == "update_check")
        .unwrap();
    assert_eq!(line.state, CheckState::Warn);
    assert!(line.detail.contains("clock is behind"), "{}", line.detail);
}

/// The update button's fake (release plan R2.58): an offer, and an install that waits for the
/// test to say how Windows ended it.
#[derive(Debug, Default)]
struct FakeButton {
    offer: Mutex<Option<pyrovision_host_core::release_update::MsiOffer>>,
    installs: Mutex<Vec<u64>>,
    exit: Mutex<Option<tokio::sync::oneshot::Receiver<u32>>>,
}

impl pyrovision_host_core::release_update::UpdateButton for FakeButton {
    fn check(
        &self,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Option<pyrovision_host_core::release_update::MsiOffer>>
                + Send
                + '_,
        >,
    > {
        let o = self.offer.lock().unwrap().clone();
        Box::pin(async move { o })
    }

    fn install(
        &self,
        version_code: u64,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = pyrovision_host_core::release_update::Outcome>
                + Send
                + '_,
        >,
    > {
        self.installs.lock().unwrap().push(version_code);
        let rx = self.exit.lock().unwrap().take();
        Box::pin(async move {
            let code = match rx {
                Some(rx) => rx.await.unwrap_or(1),
                None => 0,
            };
            pyrovision_host_core::release_update::Outcome::from_exit(code)
        })
    }
}

#[tokio::test]
async fn the_install_button_waits_then_says_how_it_ended() {
    use pyrovision_host_core::release_update::{MsiOffer, WAITING};
    let server = ManifestServer::good().await;
    let button = Arc::new(FakeButton::default());
    *button.offer.lock().unwrap() = Some(MsiOffer {
        version_code: 20501,
        version: "0.2.5-e01".into(),
    });
    let b = button.clone();
    let h = harness(&server, TEST_KEY, move |o| o.update_button = Some(b)).await;
    // No offer known before a check: no button
    let v = h.host.ui_state().await.unwrap().update_check;
    assert!(v.install.is_none());
    // A check (the old one fails or not: the client's own check runs first)
    let _ = h.host.check_for_updates().await;
    let i = h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .install
        .unwrap();
    assert_eq!(
        (i.version.as_deref(), i.version_code, i.state.as_str()),
        (Some("0.2.5-e01"), Some(20501), "ready")
    );
    // Another release than the one offered: refused, nothing run
    let e = h.host.install_update(20502).await.unwrap_err();
    assert!(e.message.contains("no longer offered"), "{}", e.message);
    assert!(button.installs.lock().unwrap().is_empty());
    // The install: waiting while Windows' box is up, then cancelled there (1602)
    let (tx, rx) = tokio::sync::oneshot::channel();
    *button.exit.lock().unwrap() = Some(rx);
    let host = h.host.clone();
    let run = tokio::spawn(async move { host.install_update(20501).await });
    wait_for("the waiting state", || {
        !button.installs.lock().unwrap().is_empty()
    })
    .await;
    let i = h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .install
        .unwrap();
    assert_eq!(i.state, "waiting");
    assert_eq!(i.message.as_deref(), Some(WAITING));
    // A second click while it waits is refused
    let e = h.host.install_update(20501).await.unwrap_err();
    assert!(e.message.contains("already"), "{}", e.message);
    tx.send(1602).unwrap();
    let v = run.await.unwrap().unwrap();
    let i = v.install.unwrap();
    assert_eq!(i.state, "failed");
    assert_eq!(i.message.as_deref(), Some("The update was cancelled."));
    assert_eq!(i.version_code, Some(20501), "the button stays to try again");
    // Again, and Windows Installer ends it well: done, no button
    let v = h.host.install_update(20501).await.unwrap();
    let i = v.install.unwrap();
    assert_eq!(
        (i.state.as_str(), i.version_code, i.message.as_deref()),
        ("done", None, Some("The update is installed."))
    );
    assert_eq!(*button.installs.lock().unwrap(), [20501, 20501]);
}

#[tokio::test]
async fn no_button_without_an_update_client() {
    let server = ManifestServer::good().await;
    let h = harness(&server, TEST_KEY, |o| o.update_button = None).await;
    let _ = h.host.check_for_updates().await;
    assert!(h
        .host
        .ui_state()
        .await
        .unwrap()
        .update_check
        .install
        .is_none());
    let e = h.host.install_update(20501).await.unwrap_err();
    assert!(e.message.contains("can't install updates"), "{}", e.message);
}
