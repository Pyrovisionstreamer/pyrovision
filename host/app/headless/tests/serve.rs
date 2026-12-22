//! `pyrovision-headless serve` against the core's mock engine: a TV pairs through the link,
//! the user approves on the socket, the TV gets the engine's identity (also after the engine's
//! key changed), the sources list one display, the link has no approve route, and nothing
//! writes the engine's config or restarts it.

#![cfg(unix)]

#[path = "../../core/tests/common/mod.rs"]
mod common;

use common::*;
use pyrovision_headless::ServeOptions;
use pyrovision_host_core::host::HostOptions;
use pyrovision_host_core::platform::headless::ExternalEngine;
use pyrovision_host_core::store::{HostConfig, Store};
use pyrovision_host_core::vdisplay::{self, PairTarget, Request, Response};
use pyrovision_host_core::Host;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Serving {
    engine: MockEngine,
    host: Host,
    link: String,
    socket: PathBuf,
    http: reqwest::Client,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), String>>,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A short name: a socket's path has at most 107 bytes.
fn scratch() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "hl-{}",
        &pyrovision_host_core::store::random_uuid()[..8]
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn start() -> Serving {
    start_with(|_| {}).await
}

/// [`start`] with the test's own changes to the Host's options.
async fn start_with(tweak: impl FnOnce(&mut HostOptions)) -> Serving {
    start_serving(tweak, false).await
}

/// [`start_with`], with mDNS asked for or not (the link is on 127.0.0.1 either way).
async fn start_serving(tweak: impl FnOnce(&mut HostOptions), mdns: bool) -> Serving {
    let engine = MockEngine::start().await;
    let dir = scratch();
    let mut opts = HostOptions {
        status_interval: Duration::from_millis(200),
        sources_interval: Duration::from_millis(200),
        idle_status_interval: Duration::from_millis(300),
        idle_sources_interval: Duration::from_millis(300),
        engine_plain_http: true,
        state_dir: Some(dir.join("state")),
        installer_dir: dir.join("installer"),
        update_manifest_url: "http://127.0.0.1:9/manifest.json".into(),
        ..HostOptions::default()
    };
    tweak(&mut opts);
    let store = Store::memory(HostConfig {
        host_name: "serverpc".into(),
        ..Default::default()
    });
    let platform = pyrovision_host_core::platform::headless::platform(
        ExternalEngine::at(engine.control.clone()).plain_http(),
    );
    let host = Host::new(platform, store, opts).unwrap();
    let socket = dir.join("run").join("host.sock");
    // The port was free when picked, but another program may take it before serve binds it:
    // then once more on a new port
    let mut attempt = 0;
    let (port, stop, task) = loop {
        attempt += 1;
        let port = free_port();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serve_opts = ServeOptions {
            bind: [127, 0, 0, 1].into(),
            link_port: Some(port),
            mdns,
        };
        let task = tokio::spawn(pyrovision_headless::serve(
            host.clone(),
            serve_opts,
            socket.clone(),
            async move {
                let _ = stopped.await;
            },
        ));
        // Up once the socket answers
        let s = socket.clone();
        for _ in 0..100 {
            if task.is_finished() || (s.exists() && ask(&s, Request::PairList).await.ok) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        if !task.is_finished() {
            break (port, stop, task);
        }
        let r = task.await.unwrap();
        match r {
            Err(e) if attempt == 1 && e.starts_with("can't listen") => continue,
            r => panic!("serve ended: {r:?}"),
        }
    };
    Serving {
        engine,
        host,
        link: format!("http://127.0.0.1:{port}"),
        socket,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
        stop: Some(stop),
        task,
    }
}

async fn ask(socket: &Path, req: Request) -> Response {
    let socket = socket.to_path_buf();
    tokio::task::spawn_blocking(move || {
        vdisplay::request(&socket, &req, vdisplay::PAIR_CLI_TIMEOUT).unwrap_or_else(Response::error)
    })
    .await
    .unwrap()
}

impl Serving {
    /// A TV asks to pair (v1.4, with its certificate); returns the request id and code.
    async fn request(&self, device_id: &str) -> (String, String) {
        let r: Value = self
            .http
            .post(format!("{}/v1/pair/request", self.link))
            .json(&json!({"device_id": device_id, "device_name": "Shield", "moonlight_cert": TV_CERT}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        (
            r["request_id"].as_str().unwrap().into(),
            r["code"].as_str().unwrap().into(),
        )
    }

    async fn poll(&self, id: &str) -> Value {
        self.http
            .get(format!("{}/v1/pair/request/{id}", self.link))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn approve_code(&self, code: &str) -> Response {
        ask(
            &self.socket,
            Request::PairApprove(PairTarget {
                code: Some(code.into()),
                request_id: None,
            }),
        )
        .await
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        assert_eq!(self.task.await.unwrap(), Ok(()));
        assert!(!self.socket.exists(), "the socket goes at a stop");
    }
}

#[tokio::test]
async fn a_tv_pairs_through_the_socket_and_gets_the_engine() {
    let s = start().await;
    let (id, code) = s.request("tv-1").await;
    // Listed with its code
    let list = ask(&s.socket, Request::PairList).await;
    assert!(list.ok);
    let pending = list.data.unwrap()["pending"].clone();
    assert_eq!(pending[0]["code"], code.as_str());
    assert_eq!(pending[0]["request_id"], id.as_str());
    assert_eq!(s.poll(&id).await["status"], "pending");

    let r = s.approve_code(&code).await;
    assert!(r.ok, "{r:?}");
    let data = r.data.unwrap();
    assert_eq!(data["stream_paired"], true);
    // Nothing secret in the answer
    let text = data.to_string();
    assert!(
        !text.contains("token") && !text.contains("CERTIFICATE"),
        "{text}"
    );

    let p = s.poll(&id).await;
    assert_eq!(p["status"], "approved");
    assert!(p["engine"].is_object(), "engine is null: {p}");
    assert_eq!(p["engine"]["http_port"], 47989);
    let token = p["token"].as_str().unwrap().to_string();

    // The sources answer: the one display the engine captures, nothing else
    let src = s
        .http
        .get(format!("{}/v1/sources", s.link))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(src.status(), 200);
    let src: Value = src.json().await.unwrap();
    for list in ["programs", "apps"] {
        assert_eq!(src[list], json!([]), "{list}: {src}");
    }
    assert_eq!(src["displays"].as_array().map(Vec::len), Some(1), "{src}");
    assert_eq!(src["displays"][0]["name"], "Desktop", "{src}");

    // The engine restarts with a new key: a TV that pairs afterwards still gets the engine
    // (no call goes out on a connection the old engine closed: core's engine_control.rs, like
    // the call that asks again with the new key after a 401)
    s.engine.restart().await;
    // First the Host sees the new engine: a status whose identity call (no cache: the port
    // comes from it) is answered after the restart. A poll that fell in the restart's gap
    // keeps "nothing answering" for 2 s.
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let st = ask(&s.socket, Request::Status).await;
        let engine = st.data.map(|d| d["engine"].clone()).unwrap_or_default();
        if engine["answering"] == true && engine["http_port"] == 47989 {
            break;
        }
        assert!(
            Instant::now() < until,
            "the engine isn't answering 5 s after its restart: {engine}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (id, code) = s.request("tv-2").await;
    let r = s.approve_code(&code).await;
    assert!(r.ok, "{r:?}");
    let p = s.poll(&id).await;
    assert!(
        p["engine"].is_object(),
        "engine is null after the new key: {p}"
    );

    // Status: the engine answers on its port; no key in it
    let st = ask(&s.socket, Request::Status).await;
    assert!(st.ok, "{st:?}");
    let st = st.data.unwrap();
    assert_eq!(st["platform"], "linux-headless");
    assert_eq!(st["engine"]["answering"], true);
    assert_eq!(st["engine"]["http_port"], 47989);
    assert_eq!(st["devices"], 2);
    assert_eq!(st["mdns"], false);
    assert!(!st.to_string().contains(KEY));

    // Never the engine's config, a restart or a display switch (serve's tripwire)
    let calls = s.engine.state.lock().unwrap().calls.clone();
    for (method, path) in &calls {
        assert!(
            !(path == "/api/config" && method != "GET")
                && path != "/api/restart"
                && path != "/api/display",
            "serve called {method} {path}"
        );
    }
    assert!(calls
        .iter()
        .any(|(m, p)| m == "POST" && p == "/api/pyrovision/clients"));
    s.stop().await;
}

/// A link on loopback is advertised by nobody, even with mDNS asked for.
#[tokio::test]
async fn a_loopback_link_isnt_advertised() {
    let s = start_serving(|_| {}, true).await;
    let st = ask(&s.socket, Request::Status).await;
    assert_eq!(st.data.unwrap()["mdns"], false);
    s.stop().await;
}

/// An approval past its budget isn't cut off (the engine may have the TV's certificate by
/// then): the answer says it may still finish, and it does.
#[tokio::test]
async fn an_approval_past_its_budget_says_it_may_still_finish() {
    let s = start_with(|o| o.pair_op_budget = Duration::from_millis(200)).await;
    s.engine.state.lock().unwrap().register_answer_delay = Some(Duration::from_millis(1500));
    let (id, code) = s.request("tv-1").await;
    let r = s.approve_code(&code).await;
    assert!(!r.ok, "{r:?}");
    assert_eq!(r.error.as_deref(), Some(vdisplay::APPROVE_TOO_LONG));
    let mut status = Value::Null;
    for _ in 0..100 {
        status = s.poll(&id).await["status"].clone();
        if status != "pending" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status, "approved");
    s.stop().await;
}

#[tokio::test]
async fn deny_and_unknown_codes() {
    let s = start().await;
    let (id, code) = s.request("tv-1").await;
    let wrong = if code == "0000" { "0001" } else { "0000" };
    let r = s.approve_code(wrong).await;
    assert!(!r.ok);
    assert!(r.error.unwrap().starts_with("No device waits"));
    // Both a code and an id: refused
    let r = ask(
        &s.socket,
        Request::PairApprove(PairTarget {
            code: Some(code.clone()),
            request_id: Some(id.clone()),
        }),
    )
    .await;
    assert!(!r.ok);
    let r = ask(
        &s.socket,
        Request::PairDeny(PairTarget {
            code: None,
            request_id: Some(id.clone()),
        }),
    )
    .await;
    assert!(r.ok, "{r:?}");
    assert_eq!(s.poll(&id).await["status"], "denied");
    s.stop().await;
}

#[tokio::test]
async fn the_link_has_no_approve_or_deny_route() {
    let s = start().await;
    let (id, _) = s.request("tv-1").await;
    for path in [
        "/v1/pair/approve".to_string(),
        "/v1/pair/deny".to_string(),
        format!("/v1/pair/request/{id}/approve"),
        format!("/v1/pair/request/{id}/deny"),
        format!("/v1/pair/request/{id}"),
    ] {
        let r = s
            .http
            .post(format!("{}{path}", s.link))
            .json(&json!({"request_id": id}))
            .send()
            .await
            .unwrap();
        assert!(
            r.status() == 404 || r.status() == 405,
            "POST {path}: {}",
            r.status()
        );
    }
    assert_eq!(s.poll(&id).await["status"], "pending");
    s.stop().await;
}

/// `link-identity reset` over the socket: a new key.
#[tokio::test]
async fn the_socket_resets_the_link_identity() {
    let s = start().await;
    let before = s.host.link_identity().spki_sha256;
    let r = ask(&s.socket, Request::LinkIdentityReset).await;
    assert!(r.ok && r.data.is_none(), "{r:?}");
    assert_ne!(s.host.link_identity().spki_sha256, before);
    s.stop().await;
}

/// The desktop Host's socket (`vdisplay::serve`) refuses the pairing ops.
#[tokio::test]
async fn the_desktop_socket_refuses_pairing() {
    let h = Harness::new().await;
    let socket = scratch().join("host.sock");
    let (host, p) = (h.host.clone(), socket.clone());
    let server = tokio::spawn(async move { vdisplay::serve(host, p).await });
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for req in [
        Request::PairList,
        Request::Status,
        Request::LinkIdentityReset,
        Request::PairApprove(PairTarget {
            code: Some("1234".into()),
            request_id: None,
        }),
    ] {
        let r = ask(&socket, req).await;
        assert!(!r.ok && r.data.is_none(), "{r:?}");
        assert!(
            r.error.as_deref().unwrap_or("").contains("in its window"),
            "{r:?}"
        );
    }
    server.abort();
}

/// A socket folder others can open: serve refuses to start.
#[tokio::test]
async fn serve_refuses_an_open_socket_folder() {
    use std::os::unix::fs::PermissionsExt;
    let engine = MockEngine::start().await;
    let dir = scratch();
    let open = dir.join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = Host::new(
        pyrovision_host_core::platform::headless::platform(
            ExternalEngine::at(engine.control.clone()).plain_http(),
        ),
        Store::memory(HostConfig::default()),
        HostOptions {
            state_dir: Some(dir.join("state")),
            ..HostOptions::default()
        },
    )
    .unwrap();
    let r = pyrovision_headless::serve(
        host,
        ServeOptions {
            bind: [127, 0, 0, 1].into(),
            // Any free port (the system's pick): the folder check fails either way
            link_port: Some(0),
            mdns: false,
        },
        open.join("host.sock"),
        std::future::pending(),
    )
    .await;
    assert!(r.unwrap_err().contains("mode 0700"));
    assert!(!open.join("host.sock").exists());
}

/// A stop that comes before serve has bound its socket (a TERM during start-up) leaves the
/// file at that path alone: it may be another program's live socket.
#[tokio::test]
async fn a_stop_before_the_bind_leaves_anothers_socket() {
    use std::os::unix::fs::DirBuilderExt;
    let engine = MockEngine::start().await;
    let dir = scratch();
    let run = dir.join("run");
    std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
    let socket = run.join("host.sock");
    let other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let host = Host::new(
        pyrovision_host_core::platform::headless::platform(
            ExternalEngine::at(engine.control.clone()).plain_http(),
        ),
        Store::memory(HostConfig::default()),
        HostOptions {
            state_dir: Some(dir.join("state")),
            ..HostOptions::default()
        },
    )
    .unwrap();
    // Either the stop wins (Ok) or serve's socket task finds the path in use first (Err)
    let _ = pyrovision_headless::serve(
        host,
        ServeOptions {
            bind: [127, 0, 0, 1].into(),
            link_port: Some(0),
            mdns: false,
        },
        socket.clone(),
        std::future::ready(()),
    )
    .await;
    assert!(socket.exists(), "the other program's socket was removed");
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());
    drop(other);
}

/// A socket that took this serve's place at the path (the file was removed and another
/// program bound there) stays at a stop: serve removes only the file it bound itself.
#[tokio::test]
async fn a_stop_leaves_a_socket_that_replaced_its_own() {
    let mut s = start().await;
    std::fs::remove_file(&s.socket).unwrap();
    let other = std::os::unix::net::UnixListener::bind(&s.socket).unwrap();
    let _ = s.stop.take().unwrap().send(());
    assert_eq!((&mut s.task).await.unwrap(), Ok(()));
    assert!(s.socket.exists(), "the other program's socket was removed");
    assert!(std::os::unix::net::UnixStream::connect(&s.socket).is_ok());
    drop(other);
}

/// The program, with its settings and state under `dir`, its socket at `socket` and an engine
/// control file that names nothing (no engine call is needed); stderr piped.
fn serve_program(dir: &Path, socket: &Path) -> Program {
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_pyrovision-headless"))
        .args(["serve", "--bind", "127.0.0.1", "--no-mdns", "--link-port"])
        .arg(free_port().to_string())
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("HOME", dir.join("home"))
        .env("PYROVISION_CONFIG", dir.join("cfg").join("host.json"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("PYROVISION_HOST_SOCKET", socket)
        .env("PYROVISION_ENGINE_CONTROL", dir.join("no-engine.json"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    Program(child)
}

/// A started program: killed when its test ends, also by a failed assertion (a serve left
/// running would outlive the test run).
struct Program(std::process::Child);

impl std::ops::Deref for Program {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Program {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Read the program's stderr until a line contains `text` (or it ends); every line read.
fn read_until(r: &mut impl std::io::BufRead, text: &str) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    while r.read_line(&mut line).unwrap_or(0) > 0 {
        let found = line.contains(text);
        lines.push(std::mem::take(&mut line));
        if found {
            break;
        }
    }
    lines
}

/// A TERM during start-up (right after its first line) is a normal stop: exit 0, no socket
/// left behind.
#[test]
fn a_term_during_start_up_is_a_normal_stop() {
    let dir = scratch();
    let mut child = serve_program(&dir, &dir.join("run").join("host.sock"));
    let mut err = std::io::BufReader::new(child.stderr.take().unwrap());
    let first = read_until(&mut err, "), headless");
    assert!(
        first.last().is_some_and(|l| l.contains("), headless")),
        "{first:?}"
    );
    // SAFETY: a signal to our own child, whose pid we hold
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
    let rest = read_until(&mut err, "\u{0}");
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "{status:?}: {rest:?}");
    assert!(!dir.join("run").join("host.sock").exists(), "{rest:?}");
}

/// Two serves started at once on one socket path, over a stale socket (a killed serve's): the
/// lock lets one through, which replaces the socket and answers; the other exits 1 at the lock,
/// before it touches the socket.
#[test]
fn two_serves_at_once_over_a_stale_socket_leave_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch();
    let run = dir.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = run.join("host.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists(), "a stale socket");
    // Settings and state of their own: only the socket is shared
    let (a, b) = (dir.join("a"), dir.join("b"));
    let mut children = [serve_program(&a, &socket), serve_program(&b, &socket)];
    let until = Instant::now() + Duration::from_secs(20);
    let ended = loop {
        let done: Vec<usize> = (0..2)
            .filter(|&i| children[i].try_wait().unwrap().is_some())
            .collect();
        if !done.is_empty() || Instant::now() > until {
            break done;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(ended.len(), 1, "exactly one ends: {ended:?}");
    let (lost, kept) = (ended[0], 1 - ended[0]);
    let code = children[lost].wait().unwrap().code();
    let mut err = String::new();
    std::io::Read::read_to_string(children[lost].stderr.as_mut().unwrap(), &mut err).unwrap();
    assert_eq!(code, Some(1), "{err}");
    assert!(
        err.contains("another pyrovision-headless serve uses the socket"),
        "{err}"
    );
    // The other answers on the socket
    let mut answer = None;
    while Instant::now() < until {
        match vdisplay::request(&socket, &Request::Status, Duration::from_secs(2)) {
            Ok(r) if r.ok => {
                answer = Some(r);
                break;
            }
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let answer = answer.expect("the serve left answers status");
    assert_eq!(answer.data.unwrap()["platform"], "linux-headless");
    // SAFETY: a signal to our own child, whose pid we hold
    assert_eq!(
        unsafe { libc::kill(children[kept].id() as i32, libc::SIGTERM) },
        0
    );
    assert_eq!(children[kept].wait().unwrap().code(), Some(0));
    assert!(!socket.exists(), "removed at the stop");
}

/// A socket another program listens on but never accepts on, with its backlog full (a connect
/// would block there): serve leaves it alone and ends at once, saying it is in use. With a
/// blocking connect to find out, serve hung there, and so did a stop.
#[test]
fn a_full_socket_that_never_accepts_is_in_use() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch();
    let run = dir.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = run.join("host.sock");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .unwrap();
    let (listener, queued) = rt.block_on(async {
        let listener = tokio::net::UnixSocket::new_stream().unwrap();
        listener.bind(&socket).unwrap();
        let listener = listener.listen(1).unwrap();
        // Connect until the kernel queues no more (non-blocking: it refuses with EAGAIN)
        let mut queued = vec![];
        loop {
            match tokio::net::UnixStream::connect(&socket).await {
                Ok(s) => queued.push(s.into_std().unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("connect: {e}"),
            }
            assert!(queued.len() < 64, "the backlog never filled");
        }
        (listener.into_std().unwrap(), queued)
    });
    drop(rt);
    let id = vdisplay::socket_id(&socket);
    let mut child = serve_program(&dir, &socket);
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > until {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // The guard kills a serve that still runs
    let status = status.expect("serve still runs after 10 s: its look at the socket blocks");
    let mut err = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(err.contains("is in use"), "{err}");
    assert_eq!(vdisplay::socket_id(&socket), id, "the socket was replaced");
    drop((queued, listener));
}

/// A folder `run` under `dir` that only its owner may enter (serve refuses an open one), and
/// the socket path in it.
fn private_run(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let run = dir.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    run.join("host.sock")
}

/// Serve on `socket` until it ends (at most 10 s: the guard kills one that still runs); its
/// exit code and stderr.
fn serve_until_it_ends(dir: &Path, socket: &Path) -> (Option<i32>, String) {
    let mut child = serve_program(dir, socket);
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < until,
            "serve still runs after 10 s: it took the socket path"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut err).unwrap();
    (status.code(), err)
}

/// A datagram socket another program has bound at the path: a stream connect to it fails
/// (EPROTOTYPE), but it is live, so serve leaves it and ends saying it is in use. Only a refused
/// connect means the socket is stale.
#[test]
fn a_live_datagram_socket_is_in_use() {
    let dir = scratch();
    let socket = private_run(&dir);
    let other = std::os::unix::net::UnixDatagram::bind(&socket).unwrap();
    let id = vdisplay::socket_id(&socket);
    let (code, err) = serve_until_it_ends(&dir, &socket);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("is in use"), "{err}");
    assert_eq!(vdisplay::socket_id(&socket), id, "the socket was replaced");
    drop(other);
}

/// A live socket we may not connect to (mode 000: EACCES, as another user's socket in a shared
/// folder would be): serve leaves it and ends saying it is in use.
#[test]
fn a_live_socket_we_may_not_connect_to_is_in_use() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: no arguments, no memory
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root connects whatever the mode");
        return;
    }
    let dir = scratch();
    let socket = private_run(&dir);
    let other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).unwrap();
    let id = vdisplay::socket_id(&socket);
    let (code, err) = serve_until_it_ends(&dir, &socket);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("is in use"), "{err}");
    assert_eq!(vdisplay::socket_id(&socket), id, "the socket was replaced");
    drop(other);
}

/// A regular file or a folder at the socket path isn't a socket: serve ends with an error and
/// leaves it as it was.
#[test]
fn a_file_or_folder_at_the_socket_path_is_left_alone() {
    let dir = scratch();
    let socket = private_run(&dir);
    std::fs::write(&socket, "not a socket").unwrap();
    let (code, err) = serve_until_it_ends(&dir, &socket);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("isn't a socket"), "{err}");
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "not a socket");

    std::fs::remove_file(&socket).unwrap();
    std::fs::create_dir(&socket).unwrap();
    std::fs::write(socket.join("kept"), "").unwrap();
    let (code, err) = serve_until_it_ends(&dir, &socket);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("isn't a socket"), "{err}");
    assert!(socket.join("kept").exists(), "the folder was emptied");
}
