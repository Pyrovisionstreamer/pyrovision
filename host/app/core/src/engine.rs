//! Client for the Pyrovision Engine API, on this PC only.
//!
//! No login: at each start the engine makes a new key and writes it, with the API's port, to a
//! control file only the signed-in user can read (patch 0059, [`EngineService::control_file`]
//! says where). Calls carry `Authorization: Bearer <key>` and a JSON body. The API listens on
//! loopback with a self-signed certificate, which is accepted because nothing here ever
//! connects anywhere else.
//!
//! [`EngineService::control_file`]: crate::platform::EngineService::control_file

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineDisplay {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineApp {
    #[serde(default, deserialize_with = "number_or_string_id")]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineSessionInfo {
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub client_address: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    #[serde(default)]
    pub encoder_bitrate_kbps: u32,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub yuv444: bool,
    /// Engine release 9 (patch 0020): the paired client's uuid, the one `/bitrate`,
    /// `/api/clients/disconnect` and a device's `engine_client_uuid` use. Empty from older
    /// engines.
    #[serde(default)]
    pub client_uuid: String,
    /// Release 9: this session's own host latency over the stats window; `None` from older
    /// engines and while no frame carried a capture time.
    #[serde(default)]
    pub host_latency_ms: Option<LatencyWindow>,
}

/// An app id: a number in `/api/session`, a numeric string in Vibepollo's `/api/apps`
/// (whose ids may also be non-numeric, which read as 0).
fn number_or_string_id<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(i64),
        Text(String),
    }
    Ok(match Option::<Id>::deserialize(d)? {
        Some(Id::Number(n)) => n,
        Some(Id::Text(t)) => t.trim().parse().unwrap_or(0),
        None => 0,
    })
}

/// `GET /api/session`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineSession {
    #[serde(default)]
    pub app: Option<EngineApp>,
    #[serde(default)]
    pub encoder: String,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub sessions: Vec<EngineSessionInfo>,
}

impl EngineSession {
    pub fn streaming(&self) -> bool {
        self.sessions
            .iter()
            .any(|s| s.state != "stopped" && s.state != "stopping")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LatencyWindow {
    pub min: f64,
    pub avg: f64,
    pub max: f64,
}

/// One session in `GET /api/stats` (engine release 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineSessionStats {
    #[serde(default)]
    pub client_uuid: String,
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub frames: u64,
    #[serde(default)]
    pub frames_sent: u64,
    #[serde(default)]
    pub host_latency_ms: Option<LatencyWindow>,
}

/// `GET /api/stats`. The top-level figures cover every session's frames together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineStats {
    #[serde(default)]
    pub window_ms: u32,
    #[serde(default)]
    pub frames: u64,
    #[serde(default)]
    pub frames_sent: u64,
    #[serde(default)]
    pub host_latency_ms: Option<LatencyWindow>,
    #[serde(default)]
    pub encoder: String,
    /// Release 9: each session's own figures; empty from older engines.
    #[serde(default)]
    pub sessions: Vec<EngineSessionStats>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineClientCert {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub uuid: String,
    /// SHA-256 of the client's certificate DER, lowercase hex (engine patch 0261).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_sha256: Option<String>,
}

/// A Moonlight client waiting for its PIN (`GET /api/pin`), oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnginePairing {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
    /// SHA-256 of the client's DER certificate, 64 lower-case hex (patch 0260). Empty from
    /// an engine without it.
    #[serde(default)]
    pub client_cert_sha256: String,
}

/// The engine's GameStream identity (`GET /api/pyrovision/identity`, engine patch 0013):
/// what a TV needs to create its Moonlight PC entry without a PIN pairing. Also the
/// `engine` object of an approved link pairing (link API v1.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineIdentity {
    pub uniqueid: String,
    pub server_cert: String,
    pub http_port: u16,
    pub https_port: u16,
}

/// A client certificate registered with `POST /api/pyrovision/clients` (patch 0013).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RegisteredClient {
    pub uuid: String,
    #[serde(default)]
    pub name: String,
    /// The engine's permission bits (Apollo's `PERM`).
    #[serde(default)]
    pub perm: u32,
    /// False when the certificate was already registered (its record was kept).
    #[serde(default)]
    pub created: bool,
}

/// Apollo's `PERM::launch`: a client without it can't start a stream.
pub const PERM_LAUNCH: u32 = 1 << 26;

impl RegisteredClient {
    pub fn can_launch(&self) -> bool {
        self.perm & PERM_LAUNCH != 0
    }
}

/// How long `POST /api/pin` may take: the engine answers once the Moonlight handshake
/// has finished (up to its `ping_timeout`).
pub const PIN_TIMEOUT: Duration = Duration::from_secs(25);

/// How long `POST /api/display/terminate_virtual` may take: the engine answers once the
/// display driver and the monitors have settled, which can be much longer than a usual call.
pub const RESTORE_DISPLAYS_TIMEOUT: Duration = Duration::from_secs(45);

/// How long `POST /api/apps/close` may take: the engine answers once every stream has stopped
/// and the app has ended, which can take its exit timeout (5 s by default) plus each undo
/// command (up to 15 s) plus putting the monitors back (Windows). The 5 s of a usual call made a
/// close that was still running read as failed.
pub const CLOSE_APP_TIMEOUT: Duration = Duration::from_secs(45);
/// How often a close the engine turned away (another close runs, 503) asks again.
const CLOSE_BUSY_RETRY: Duration = Duration::from_millis(250);
/// The client a close on behalf of no device names (`close_app_if_idle`): no client has it.
const NO_CLIENT: &str = "00000000-0000-0000-0000-000000000000";

/// The file's name, next to the engine's config file (patch 0059).
pub const CONTROL_FILE: &str = "pyrovision-control.json";
/// An explicit control file (tests, development): the Host then reads that one.
pub const CONTROL_ENV: &str = "PYROVISION_ENGINE_CONTROL";

/// Our engine's own route (patch 0013). Our engine answers a request without the key with 401
/// (`check_auth`, patch 0059). Another Sunshine-family host (Apollo, Vibepollo, Sunshine) has
/// no such route and answers an unknown GET with 404 whatever the login, or redirects to
/// `/welcome` before it has one. The Host asks it without the key, so a host that isn't ours
/// never sees the key.
const IDENTITY_PATH: &str = "/api/pyrovision/identity";

/// How long each answer to [`IDENTITY_PATH`] holds before the port is asked again.
#[derive(Debug, Clone, Copy)]
pub struct Rechecks {
    /// Ours: asked again at least this often (each question is a "not authorized" line in
    /// the engine's log). A port another host takes over meanwhile gets the key at most
    /// once, and a key that has stopped working: its redirect, 401 or 404 to a call with the
    /// key asks again at once.
    pub ours: Duration,
    /// Another host (our engine may take the port back).
    pub other: Duration,
    /// Nothing answered: calls in the meantime fail at once instead of each waiting out
    /// the connect timeout (Windows: 1 s for a closed loopback port).
    pub down: Duration,
}

impl Default for Rechecks {
    fn default() -> Self {
        Rechecks {
            ours: Duration::from_secs(300),
            other: Duration::from_secs(10),
            down: Duration::from_secs(2),
        }
    }
}

/// What answers at the engine's port, as far as the client knows, and since when.
#[derive(Debug, Clone)]
enum Answering {
    /// Not asked yet, or to be asked again (a 404 on a normal call).
    Unknown,
    Ours(std::time::Instant),
    Other(std::time::Instant),
    /// No control file, or nothing answered; the error the calls get meanwhile.
    Down(std::time::Instant, Error),
}

/// The control file's contents.
#[derive(Clone, PartialEq, Eq)]
struct Control {
    key: String,
    port: u16,
}

/// The control file as the engine writes it: `{"key": "...", "port": 47990}`.
fn parse_control(text: &str) -> Option<Control> {
    #[derive(Deserialize)]
    struct File {
        key: String,
        port: u16,
    }
    let f: File = serde_json::from_str(text).ok()?;
    let usable = !f.key.is_empty() && f.key.bytes().all(|b| b.is_ascii_graphic()) && f.port != 0;
    usable.then_some(Control {
        key: f.key,
        port: f.port,
    })
}

/// The answer in force and the control file it was asked with. One lock, so a port never
/// counts as asked about when it hasn't been.
struct Known {
    answering: Answering,
    control: Option<Arc<Control>>,
}

/// How long a connection to the engine may take: 2 s, and on Windows 1 s. Windows answers a
/// closed loopback port with no refusal: it retries for about 2 s, then the connect times
/// out, so an engine that is down would read as down only after the whole limit. (Linux
/// refuses at once.) Any failure to connect, timeout or refusal, is "not answering":
/// [`is_not_reachable`].
pub fn connect_timeout() -> Duration {
    if cfg!(windows) {
        Duration::from_millis(1000)
    } else {
        Duration::from_secs(2)
    }
}

/// The engine's API. Before a call it makes sure the port is Pyrovision Engine
/// ([`IDENTITY_PATH`], asked again every 5 min, after nothing answered and after a redirect,
/// 401 or 404 to a call with the key): another streaming host on the port (Windows: Apollo,
/// Vibepollo or Sunshine installed beside it) gets no key, no pairing and no app or config
/// change; every call fails with [`is_not_ours`].
pub struct EngineClient {
    control_file: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    scheme: &'static str,
    http: reqwest::Client,
    /// Only ever held for a moment, never across a request.
    known: std::sync::Mutex<Known>,
    /// One question to [`IDENTITY_PATH`] at a time: concurrent calls wait for its answer
    /// (and then read it from `known`) instead of each asking.
    probing: Mutex<()>,
    rechecks: Rechecks,
}

impl EngineClient {
    /// A client that asks `control_file` where the control file is, whenever it reads it.
    pub fn new(control_file: impl Fn() -> Option<PathBuf> + Send + Sync + 'static) -> Result<Self> {
        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(connect_timeout())
            .timeout(Duration::from_secs(5))
            // A connection per call: one kept idle may already be closed by the engine (it
            // restarted, or timed it out after 5 s idle, the Host's idle poll period), and a
            // call written on it fails with the engine up. So every call makes a TCP and TLS
            // connection on loopback: two a second while a stream runs, four while a pairing
            // waits, about 20 for up to 3 s when a stream starts or switches (confirm_live's
            // 100 ms poll). What that costs isn't measured. The connect timeout (1 s on
            // Windows, 2 s elsewhere) now covers a TLS handshake on every call.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::internal(e.to_string()))?;
        Ok(EngineClient {
            control_file: Arc::new(control_file),
            scheme: "https",
            http,
            known: std::sync::Mutex::new(Known {
                answering: Answering::Unknown,
                control: None,
            }),
            probing: Mutex::new(()),
            rechecks: Rechecks::default(),
        })
    }

    /// A client for the control file at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        Self::new(move || Some(path.clone()))
    }

    /// Other intervals for [`Self::ensure_ours`]'s answers (tests).
    pub fn with_rechecks(mut self, rechecks: Rechecks) -> Self {
        self.rechecks = rechecks;
        self
    }

    /// Plain HTTP (tests: the mock engine has no certificate).
    pub fn plain_http(mut self) -> Self {
        self.scheme = "http";
        self
    }

    fn url(&self, port: u16, path: &str) -> String {
        format!("{}://127.0.0.1:{port}{path}", self.scheme)
    }

    async fn not_reachable(&self, port: u16, e: &reqwest::Error) -> Error {
        // A timeout is marked: something may be there, only slow ([`is_timeout`]). One while
        // connecting is marked only when the port takes a plain TCP connection: Windows answers
        // a closed loopback port by retrying for about 2 s, so a down engine timed out there
        // and read as a slow one (VM 0021: Quit didn't stop it). A listening loopback port
        // completes the TCP handshake in the kernel however busy the engine is, so the TLS
        // handshake of a slow engine still reads as slow.
        let timed_out = e.is_timeout();
        let during_connect = timed_out && e.is_connect();
        let listens = during_connect && port_listens(port).await;
        let marker = if slow_not_down(timed_out, during_connect, listens) {
            TIMED_OUT
        } else {
            ""
        };
        not_answering(format_args!(
            "{marker}{}: {}",
            self.url(port, ""),
            root_cause(e)
        ))
    }

    /// The control file as it is now. Not there or unreadable: not answering.
    async fn read_control(&self) -> Result<Control> {
        let control_file = self.control_file.clone();
        let read = tokio::task::spawn_blocking(move || {
            // Windows: finding it asks the service manager
            let path = control_file().ok_or("no engine service to find its control file")?;
            let shown = path.display();
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{shown}: {e}"))?;
            parse_control(&text).ok_or_else(|| format!("{shown}: not a control file"))
        })
        .await
        .map_err(|e| Error::internal(e.to_string()))?;
        read.map_err(|why: String| not_answering(why))
    }

    /// The answer to [`IDENTITY_PATH`] still in force: `Some(Ok)` ours, with the control file
    /// to use; `Some(Err)` another host or nothing answering; `None` when it is time to ask.
    fn fresh(&self) -> Option<Result<Arc<Control>>> {
        let r = self.rechecks;
        let k = self.known.lock().unwrap();
        match &k.answering {
            Answering::Ours(at) if at.elapsed() < r.ours => k.control.clone().map(Ok),
            Answering::Other(at) if at.elapsed() < r.other => Some(Err(not_ours())),
            Answering::Down(at, e) if at.elapsed() < r.down => Some(Err(e.clone())),
            _ => None,
        }
    }

    /// The answer to [`IDENTITY_PATH`] given after `asked` (a call sent then got an answer
    /// only another host gives, so an older answer doesn't count), whatever its age.
    fn fresh_since(&self, asked: std::time::Instant) -> Option<Result<Arc<Control>>> {
        let k = self.known.lock().unwrap();
        match &k.answering {
            Answering::Ours(at) if *at > asked => k.control.clone().map(Ok),
            Answering::Other(at) if *at > asked => Some(Err(not_ours())),
            Answering::Down(at, e) if *at > asked => Some(Err(e.clone())),
            _ => None,
        }
    }

    fn set_answering(&self, a: Answering) {
        self.known.lock().unwrap().answering = a;
    }

    /// Whether Pyrovision Engine answers at the port in the control file: the file is read,
    /// then one GET of [`IDENTITY_PATH`] without the key, its answer kept for [`Rechecks`]
    /// (ours 5 min, another host 10 s, nothing 2 s). Concurrent calls share one question.
    /// Nothing answering, or no control file, is [`is_not_reachable`]; another host is
    /// [`is_not_ours`].
    pub async fn ensure_ours(&self) -> Result<()> {
        self.check(None).await.map(|_| ())
    }

    /// [`Self::ensure_ours`], with the control file to use; with `asked`, only an answer given
    /// after that instant counts (one question per burst of such calls: the first asks, the
    /// others take its answer).
    async fn check(&self, asked: Option<std::time::Instant>) -> Result<Arc<Control>> {
        let fresh = || match asked {
            None => self.fresh(),
            Some(t) => self.fresh_since(t),
        };
        if let Some(r) = fresh() {
            return r;
        }
        let _one = self.probing.lock().await;
        // Another call may have asked while this one waited
        if let Some(r) = fresh() {
            return r;
        }
        let now = std::time::Instant::now;
        let control = match self.read_control().await {
            Ok(c) => Arc::new(c),
            Err(err) => {
                self.set_answering(Answering::Down(now(), err.clone()));
                return Err(err);
            }
        };
        let resp = match self
            .http
            .get(self.url(control.port, IDENTITY_PATH))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let err = self.not_reachable(control.port, &e).await;
                self.set_answering(Answering::Down(now(), err.clone()));
                return Err(err);
            }
        };
        let code = resp.status();
        if code != reqwest::StatusCode::UNAUTHORIZED {
            self.set_answering(Answering::Other(now()));
            return Err(not_ours().with_detail(format_args!(
                "{}: {code} without the key, so not Pyrovision Engine",
                self.url(control.port, IDENTITY_PATH)
            )));
        }
        let mut k = self.known.lock().unwrap();
        k.answering = Answering::Ours(now());
        k.control = Some(control.clone());
        Ok(control)
    }

    /// Ask again before the next call: nothing answered a call (it may be another program
    /// next time, or our engine on another port).
    fn forget_answering(&self) {
        self.set_answering(Answering::Unknown);
    }

    /// A call with the key, sent at `asked`, got an answer our engine gives only to a wrong
    /// key or an unknown route: another host may hold the port now. Ask again, unless a
    /// question after `asked` already did. False when it is another host; nothing answering
    /// or our engine is true (the call's own error says what happened).
    async fn still_ours(&self, asked: std::time::Instant) -> bool {
        !matches!(self.check(Some(asked)).await, Err(e) if is_not_ours(&e))
    }

    /// Whether an answer to a call with the key means another host may hold the port: a
    /// redirect (upstream Sunshine sends /api/* to /welcome before it has a login), a 401
    /// (its wrong login), a 404 (an unknown route).
    fn suspicious(status: u16) -> bool {
        matches!(status, 300..=399 | 401 | 404)
    }

    /// The API's port as last read from the control file; `None` before it was read.
    pub fn known_port(&self) -> Option<u16> {
        Some(self.known.lock().unwrap().control.as_ref()?.port)
    }

    /// Where the API was last found, for diagnostics; `None` before the control file was read.
    pub fn base_url(&self) -> Option<String> {
        let port = self.known.lock().unwrap().control.as_ref()?.port;
        Some(self.url(port, ""))
    }

    /// The key in use, for what the diagnostics bundle must never hold. Never shown or written.
    pub(crate) fn current_key(&self) -> Option<String> {
        let k = self.known.lock().unwrap();
        k.control.as_ref().map(|c| c.key.clone())
    }

    /// Differs from one start of the engine to the next: each has a key of its own, and this
    /// stands for it. `None` before the control file was read.
    pub(crate) fn start_mark(&self) -> Option<u64> {
        use std::hash::{BuildHasher, RandomState};
        static SEED: std::sync::OnceLock<RandomState> = std::sync::OnceLock::new();
        let key = self.current_key()?;
        Some(SEED.get_or_init(RandomState::new).hash_one(key))
    }

    /// After a 401 to a call with `used`: the key rotates when the engine restarts, so read
    /// the file again. True when it says something else, and the call may go again. Another
    /// port hasn't been asked about, so it is asked before the key goes there.
    async fn control_changed(&self, used: &Control) -> bool {
        let Ok(now) = self.read_control().await else {
            return false;
        };
        if now == *used {
            return false;
        }
        let mut k = self.known.lock().unwrap();
        if now.port != used.port {
            k.answering = Answering::Unknown;
        }
        k.control = Some(Arc::new(now));
        true
    }

    /// One call with the key. Refused before it did anything (a 401), it goes once more if the
    /// key has changed meanwhile.
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> Result<reqwest::Response> {
        let mut again = true;
        loop {
            let control = self.check(None).await?;
            let mut rb = self
                .http
                .request(method.clone(), self.url(control.port, path))
                .bearer_auth(&control.key);
            if let Some(b) = body {
                rb = rb.json(b);
            }
            if let Some(t) = timeout {
                rb = rb.timeout(t);
            }
            let asked = std::time::Instant::now();
            let resp = match rb.send().await {
                Ok(r) => r,
                Err(e) => {
                    self.forget_answering();
                    return Err(self.not_reachable(control.port, &e).await);
                }
            };
            let code = resp.status().as_u16();
            if (200..=299).contains(&code) {
                return Ok(resp);
            }
            if code == 401 && again && self.control_changed(&control).await {
                again = false;
                continue;
            }
            // What the answer says, read before asking who answers (a slow question mustn't
            // change it)
            let err = if code == 401 {
                Error::engine(KEY_REFUSED)
            } else {
                // The code stays in the sentence (support; `Host::engine_name_for` reads
                // "(code 404)" there: an engine without /api/displays), the body goes to the log
                let body = resp.text().await.unwrap_or_default();
                Error::engine(status_sentence(code))
                    .with_detail(body.chars().take(200).collect::<String>())
            };
            // Another host (a redirect, its wrong login, an unknown route): ask before anything
            // else goes there, and name it rather than "refused"
            if Self::suspicious(code) && !self.still_ours(asked).await {
                return Err(not_ours());
            }
            return Err(err);
        }
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        let resp = self.send(reqwest::Method::GET, path, None, None).await?;
        resp.json::<T>()
            .await
            .map_err(|e| unreadable_reply(format_args!("{path}: {e}")))
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value> {
        self.post_json_timeout(path, body, None).await
    }

    async fn post_json_timeout(
        &self,
        path: &str,
        body: &Value,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        self.send_json(reqwest::Method::POST, path, body, timeout)
            .await
    }

    async fn send_json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &Value,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let resp = self.send(method, path, Some(body), timeout).await?;
        let text = resp.text().await.unwrap_or_default();
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| unreadable_reply(format_args!("{path}: {e}")))
    }

    /// The engine's `{"status": false, "error": …}`. `what` names the call in the log;
    /// `sentence` is what the person reads. The engine's own text goes to the log.
    fn check_status(v: &Value, what: &str, sentence: &str) -> Result<()> {
        if v.get("status").and_then(Value::as_bool) == Some(false) {
            let msg = v
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("no reason given");
            if msg.contains("No stream") {
                return Err(Error::no_session());
            }
            // The engine's text (not the Host's own), so it stays as the engine words it
            if msg.contains("Unknown display") {
                return Err(Error::not_found(
                    "That source isn't available. Pick another, or try again.",
                )
                .with_detail(format_args!("{what}: {msg}")));
            }
            return Err(Error::engine(sentence).with_detail(format_args!("{what}: {msg}")));
        }
        Ok(())
    }

    pub async fn displays(&self) -> Result<Vec<EngineDisplay>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            displays: Vec<EngineDisplay>,
        }
        Ok(self.get_json::<R>("/api/displays").await?.displays)
    }

    /// Switch the captured display of the running stream (`POST /api/display`).
    pub async fn switch_display(&self, name: &str) -> Result<()> {
        let v = self
            .post_json("/api/display", &serde_json::json!({ "name": name }))
            .await?;
        Self::check_status(
            &v,
            "Switch source",
            "Pyrovision Engine couldn't switch the source. Try again.",
        )
    }

    pub async fn session(&self) -> Result<EngineSession> {
        self.get_json("/api/session").await
    }

    pub async fn stats(&self) -> Result<EngineStats> {
        self.get_json("/api/stats").await
    }

    pub async fn apps(&self) -> Result<Vec<EngineApp>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            apps: Vec<EngineApp>,
        }
        Ok(self.get_json::<R>("/api/apps").await?.apps)
    }

    pub async fn clients(&self) -> Result<Vec<EngineClientCert>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            named_certs: Vec<EngineClientCert>,
        }
        Ok(self.get_json::<R>("/api/clients/list").await?.named_certs)
    }

    /// Moonlight clients waiting for a PIN (`GET /api/pin`), oldest first.
    pub async fn pending_pairings(&self) -> Result<Vec<EnginePairing>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            pairings: Vec<EnginePairing>,
        }
        Ok(self.get_json::<R>("/api/pin").await?.pairings)
    }

    /// Submit a PIN for a pending pairing (`POST /api/pin`). Returns whether the
    /// client finished pairing; the engine answers only after the handshake.
    pub async fn submit_pin(&self, pairing_id: &str, pin: &str, name: &str) -> Result<bool> {
        let v = self
            .post_json_timeout(
                "/api/pin",
                &serde_json::json!({ "pairing_id": pairing_id, "pin": pin, "name": name }),
                Some(PIN_TIMEOUT),
            )
            .await?;
        Ok(v.get("status").and_then(Value::as_bool) == Some(true))
    }

    /// Cancel a pending pairing (`DELETE /api/pin`); the waiting Moonlight client is
    /// told it was cancelled. Returns false when the engine no longer had it.
    pub async fn cancel_pairing(&self, pairing_id: &str) -> Result<bool> {
        let v = self
            .send_json(
                reqwest::Method::DELETE,
                "/api/pin",
                &serde_json::json!({ "pairing_id": pairing_id }),
                None,
            )
            .await?;
        Ok(v.get("status").and_then(Value::as_bool) == Some(true))
    }

    /// The engine's GameStream identity (patch 0013). An engine without the patch
    /// answers 404, which comes back as an engine error.
    pub async fn identity(&self) -> Result<EngineIdentity> {
        let id: EngineIdentity = self.get_json("/api/pyrovision/identity").await?;
        if id.uniqueid.is_empty() || !id.server_cert.contains("-----BEGIN CERTIFICATE-----") {
            return Err(unreadable_reply("identity: incomplete reply"));
        }
        Ok(id)
    }

    /// Register a TV's Moonlight client certificate (patch 0013), so it streams without
    /// a PIN pairing. Idempotent: the same certificate keeps its record and uuid.
    pub async fn register_client(&self, name: &str, cert_pem: &str) -> Result<RegisteredClient> {
        let v = self
            .post_json(
                "/api/pyrovision/clients",
                &serde_json::json!({ "name": name, "cert": cert_pem }),
            )
            .await?;
        Self::check_status(
            &v,
            "Register device",
            "Pyrovision Engine couldn't add the device. Pair it again.",
        )?;
        serde_json::from_value(v)
            .map_err(|e| unreadable_reply(format_args!("register device: {e}")))
    }

    /// Give the engine the SPKI hashes of the Host's link keys (patch 0261: at most 8, no
    /// repeats), for its paired TVs to read over its HTTPS. The engine keeps them in memory
    /// only. It answers a bad list with 400; an engine without the route answers 404
    /// ([`is_no_route`]).
    pub async fn post_link_identity(&self, spki_hex: &[String]) -> Result<()> {
        self.post_json(
            "/api/pyrovision/link-identity",
            &serde_json::json!({ "spki": spki_hex }),
        )
        .await
        .map(|_| ())
    }

    /// Remove a paired client by uuid (`POST /api/clients/unpair`). Returns whether the
    /// engine had it.
    pub async fn unpair_client(&self, uuid: &str) -> Result<bool> {
        let v = self
            .post_json("/api/clients/unpair", &serde_json::json!({ "uuid": uuid }))
            .await?;
        Ok(v.get("status").and_then(Value::as_bool) == Some(true))
    }

    /// End one client's stream (`POST /api/clients/disconnect`); the app and the other
    /// clients' streams keep running. `Ok(false)` when the engine had no session of it.
    pub async fn disconnect_client(&self, uuid: &str) -> Result<bool> {
        let v = self
            .post_json(
                "/api/clients/disconnect",
                &serde_json::json!({ "uuid": uuid }),
            )
            .await?;
        Ok(v.get("status").and_then(Value::as_bool) == Some(true))
    }

    /// End the running app, which ends every client's stream (Moonlight's Quit).
    pub async fn close_app(&self) -> Result<()> {
        self.close(serde_json::json!({})).await.map(|_| ())
    }

    /// One device's End stream (`client_uuid`, its engine client): the engine ends every stream
    /// and the app only while that client is the only one streaming, decided under its own
    /// stream-operation lock (patch 0070); otherwise it disconnects just that client. Returns
    /// true when only that client was disconnected. An engine before 0070 ignores the field
    /// and ends everything (false).
    pub async fn close_app_for(&self, client_uuid: &str) -> Result<bool> {
        let v = self
            .close(serde_json::json!({ "client_uuid": client_uuid }))
            .await?;
        Ok(v.get("ended").and_then(Value::as_str) == Some("device"))
    }

    /// Close the app only while no stream runs or starts, on behalf of no device: Windows'
    /// Desktop quit after its stream ended. Sent as a scoped close (patch 0070) for a client
    /// that never streams, so a stream that started since the Host looked (the same device
    /// resuming included) counts as another's and keeps running. Returns true when it ended
    /// the app. An engine before 0070 ends it whatever streams, as before.
    pub async fn close_app_if_idle(&self) -> Result<bool> {
        let v = self
            .close(serde_json::json!({ "client_uuid": NO_CLIENT }))
            .await?;
        Ok(v.get("ended").and_then(Value::as_str) != Some("device"))
    }

    /// `POST /api/apps/close`. While another close runs the engine answers 503 at once (patch
    /// 0072): this one waits for it and asks again, within `CLOSE_APP_TIMEOUT` in all.
    async fn close(&self, body: Value) -> Result<Value> {
        let until = std::time::Instant::now() + CLOSE_APP_TIMEOUT;
        let v = loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match self
                .post_json_timeout(
                    "/api/apps/close",
                    &body,
                    Some(left.max(Duration::from_secs(1))),
                )
                .await
            {
                Err(e) if is_busy(&e) && std::time::Instant::now() < until => {
                    tokio::time::sleep(CLOSE_BUSY_RETRY).await;
                }
                r => break r?,
            }
        };
        Self::check_status(
            &v,
            "Quit",
            "Pyrovision Engine couldn't end the stream. Try again.",
        )?;
        Ok(v)
    }

    /// `GET /api/config`: the config file's keys plus `platform` and `version`.
    pub async fn config(&self) -> Result<Map<String, Value>> {
        self.get_json("/api/config").await
    }

    /// Merge `changes` into the engine config file (`PATCH /api/config`). Takes effect after an
    /// engine restart.
    pub async fn update_config(&self, changes: &[(String, String)]) -> Result<()> {
        let body: Map<String, Value> = changes
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let v = self
            .send_json(
                reqwest::Method::PATCH,
                "/api/config",
                &Value::Object(body),
                None,
            )
            .await?;
        Self::check_status(
            &v,
            "Save engine config",
            "Pyrovision Engine didn't save its settings. Try again.",
        )
    }

    /// `GET /api/metadata`: the engine's platform facts (on Windows its GPUs and its virtual
    /// display driver's status).
    pub async fn metadata(&self) -> Result<Value> {
        self.get_json("/api/metadata").await
    }

    /// One client's own virtual display choice (Vibepollo's per-client overrides):
    /// `virtual_display_mode` (`""` follows the engine's setting, `per_client`, `disabled`),
    /// `display_mode` (`WxHxR`, `""` for the client's own) and `output_name_override` (a
    /// monitor, with `disabled`). `/api/clients/update` replaces the whole record, so this
    /// reads it first and sends it back with only these changed; nothing is sent when they
    /// already match. Returns whether it changed anything.
    pub async fn update_client_display(
        &self,
        uuid: &str,
        virtual_display_mode: &str,
        display_mode: &str,
        output_name_override: &str,
    ) -> Result<bool> {
        self.update_client_fields(
            uuid,
            &[
                ("virtual_display_mode", virtual_display_mode),
                ("display_mode", display_mode),
                ("output_name_override", output_name_override),
            ],
        )
        .await
    }

    /// Rename a client (`/api/clients/update`, like [`Self::update_client_display`]).
    pub async fn rename_client(&self, uuid: &str, name: &str) -> Result<bool> {
        self.update_client_fields(uuid, &[("name", name)]).await
    }

    /// Read the client's whole record and send it back with only these changed; nothing is
    /// sent when they already match. Returns whether it changed anything.
    async fn update_client_fields(&self, uuid: &str, want: &[(&str, &str)]) -> Result<bool> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            named_certs: Vec<Map<String, Value>>,
        }
        let list = self.get_json::<R>("/api/clients/list").await?.named_certs;
        let Some(mut rec) = list
            .into_iter()
            .find(|c| c.get("uuid").and_then(Value::as_str) == Some(uuid))
        else {
            return Err(Error::not_found(
                "Pyrovision Engine doesn't know this device. Pair it again.",
            )
            .with_detail(format_args!("engine client {uuid}")));
        };
        if want
            .iter()
            .all(|(k, v)| rec.get(*k).and_then(Value::as_str).unwrap_or("") == *v)
        {
            return Ok(false);
        }
        for k in ["last_seen", "connected"] {
            rec.remove(k);
        }
        for (k, v) in want {
            rec.insert((*k).into(), Value::String((*v).into()));
        }
        let v = self
            .post_json("/api/clients/update", &Value::Object(rec))
            .await?;
        Self::check_status(
            &v,
            "Update device",
            "Pyrovision Engine couldn't update the device. Try again.",
        )?;
        Ok(true)
    }

    /// Remove the engine's virtual displays and put the PC's monitors back
    /// (`POST /api/display/terminate_virtual`, Windows only). `Ok(false)`: done, but the engine
    /// didn't see a monitor come back.
    pub async fn restore_displays(&self) -> Result<bool> {
        let v = self
            .post_json_timeout(
                "/api/display/terminate_virtual",
                &serde_json::json!({}),
                Some(RESTORE_DISPLAYS_TIMEOUT),
            )
            .await?;
        Self::check_status(
            &v,
            "Restore displays",
            "Pyrovision Engine couldn't remove its displays. Restart the PC.",
        )?;
        Ok(v.get("physical_display_recovered")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// Restart the engine through its API: [`Self::probe`], then [`Self::request_restart`].
    pub async fn restart(&self) -> Result<()> {
        self.probe().await?;
        self.request_restart().await
    }

    /// Whether the engine answers and takes the key. An error that [`is_not_reachable`] means
    /// nothing answers; any other is an answer the Host can't use (a key it refuses, an error
    /// status).
    pub async fn probe(&self) -> Result<()> {
        self.get_json::<Value>("/api/pyrovision/identity")
            .await
            .map(|_| ())
    }

    /// `POST /api/restart`, after [`Self::probe`]. The engine may drop the
    /// connection while restarting; that's success.
    pub async fn request_restart(&self) -> Result<()> {
        match self.post_json("/api/restart", &serde_json::json!({})).await {
            Ok(_) => Ok(()),
            Err(e) if is_not_reachable(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The newest lines of the log (`GET /api/logs?tail=`; the engine takes at most 10000).
    pub async fn logs_tail(&self, lines: usize) -> Result<String> {
        let path = format!("/api/logs?tail={lines}");
        let resp = self.send(reqwest::Method::GET, &path, None, None).await?;
        resp.text().await.map_err(|e| {
            Error::engine("Pyrovision Host couldn't read the engine's log.").with_detail(e)
        })
    }

    pub async fn logs(&self) -> Result<String> {
        let resp = self
            .send(reqwest::Method::GET, "/api/logs", None, None)
            .await?;
        resp.text().await.map_err(|e| {
            Error::engine("Pyrovision Host couldn't read the engine's log.").with_detail(e)
        })
    }
}

const NOT_REACHABLE: &str = "Pyrovision Engine isn't answering";
const NOT_OURS: &str =
    "Another streaming program holds Pyrovision Engine's port. Stop it, then try again.";
const KEY_REFUSED: &str = "Pyrovision Engine refused Pyrovision Host. Restart the engine.";

/// The start of a not-answering error's detail when the connection or the answer timed out.
const TIMED_OUT: &str = "timed out: ";

/// Whether a [`is_not_reachable`] error was a timeout: an engine that is there but slow (a
/// connection refused, or no control file, is one that isn't). Windows' closed loopback port
/// times out while connecting, and isn't marked: it takes no plain TCP connection either.
pub fn is_timeout(e: &Error) -> bool {
    is_not_reachable(e)
        && e.detail
            .as_deref()
            .is_some_and(|d| d.starts_with(TIMED_OUT))
}

/// Whether a call that failed met an engine that is there, only slow: it timed out, and not
/// while connecting unless the port takes a plain TCP connection ([`port_listens`]).
fn slow_not_down(timed_out: bool, during_connect: bool, port_listens: bool) -> bool {
    timed_out && (!during_connect || port_listens)
}

/// Whether something listens on the engine's loopback port: a plain TCP connection completes
/// within [`connect_timeout`] (closed: refused, or on Windows no answer in that time). A firewall
/// rule that drops loopback traffic to the port reads the same as a closed port, so the engine
/// reads as down (Quit may then stop it): Pyrovision makes no such rule (review of the r39 fixes,
/// L4).
async fn port_listens(port: u16) -> bool {
    matches!(
        tokio::time::timeout(
            connect_timeout(),
            tokio::net::TcpStream::connect(("127.0.0.1", port))
        )
        .await,
        Ok(Ok(_))
    )
}

/// The error for nothing answering ([`is_not_reachable`]).
fn not_answering(detail: impl std::fmt::Display) -> Error {
    Error::engine(format!("{NOT_REACHABLE}. Check Health.")).with_detail(detail)
}

/// The error for another streaming host on the engine's port ([`is_not_ours`]).
pub fn not_ours() -> Error {
    Error::engine(NOT_OURS)
}

/// Whether an error from [`EngineClient`] means that what answers at the engine's port isn't
/// Pyrovision Engine (another streaming host): nothing was sent to it.
pub fn is_not_ours(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message == NOT_OURS
}

/// Whether an error from [`EngineClient`] means the engine refuses the key in its control file
/// (a start that couldn't write the file leaves an old one).
pub fn is_key_refused(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message == KEY_REFUSED
}

/// Whether the engine answered 404 to a call: its version lacks that route.
pub fn is_no_route(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message.contains("(code 404)")
}

/// Whether the engine turned the request down (a 4xx, [`status_sentence`]): the same request
/// gets the same answer until it restarts. A 401 isn't one: the key file may be behind.
pub fn is_refused(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message.contains("(code 4")
}

/// Whether the engine answered 503: busy (another close runs, the pairing state isn't loaded).
pub fn is_busy(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message.contains("(code 503)")
}

/// An HTTP status the engine answered with (not 2xx or 401). A 4xx is a request it turned
/// down; anything else (a 5xx, a 3xx it shouldn't send) is a problem on its side.
fn status_sentence(code: u16) -> String {
    if !(400..500).contains(&code) {
        format!("Pyrovision Engine had a problem (code {code}). Check Health.")
    } else {
        format!("Pyrovision Engine refused the request (code {code}). Check Health.")
    }
}

/// A reply the Host can't read: the engine and the Host are out of step.
fn unreadable_reply(detail: impl std::fmt::Display) -> Error {
    Error::engine("Pyrovision Host can't read the engine's reply. Update Pyrovision.")
        .with_detail(detail)
}
/// Whether an error from [`EngineClient`] means the engine didn't answer at all (no control
/// file, refused connection, timeout), rather than answering in a way the Host can't use (a
/// key it refuses, an error status, an unexpected body).
pub fn is_not_reachable(e: &Error) -> bool {
    e.code == crate::error::Code::EngineUnavailable && e.message.starts_with(NOT_REACHABLE)
}

fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur: &dyn std::error::Error = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    cur.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_that_never_completes_is_an_engine_that_is_down() {
        // Windows: a closed port times out while connecting, and takes no plain connection
        assert!(!slow_not_down(true, true, false));
        // Something listens, but its TLS handshake is slow: slow
        assert!(slow_not_down(true, true, true));
        // Connected, the answer is slow: slow
        assert!(slow_not_down(true, false, false));
        // Refused: down
        assert!(!slow_not_down(false, false, false));
    }

    #[tokio::test]
    async fn a_closed_port_doesnt_listen_and_an_open_one_does() {
        let open = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        assert!(port_listens(open.local_addr().unwrap().port()).await);
        // Bound but not listening: the port stays this test's (nothing else can take it
        // meanwhile), and a connection is refused
        let bound = tokio::net::TcpSocket::new_v4().unwrap();
        bound.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        assert!(!port_listens(bound.local_addr().unwrap().port()).await);
        drop(open);
    }

    #[test]
    fn a_status_says_whose_side_it_is_on() {
        assert_eq!(
            status_sentence(404),
            "Pyrovision Engine refused the request (code 404). Check Health."
        );
        assert_eq!(
            status_sentence(500),
            "Pyrovision Engine had a problem (code 500). Check Health."
        );
        assert_eq!(
            status_sentence(302),
            "Pyrovision Engine had a problem (code 302). Check Health."
        );
    }

    #[test]
    fn the_control_file_gives_a_key_and_a_port() {
        let c = parse_control(r#"{"key":"abc","port":47990}"#).unwrap();
        assert_eq!((c.key.as_str(), c.port), ("abc", 47990));
        for bad in [
            "",
            "{",
            r#"{"key":"abc"}"#,
            r#"{"port":47990}"#,
            r#"{"key":"","port":47990}"#,
            r#"{"key":"abc","port":0}"#,
            r#"{"key":"abc","port":70000}"#,
            // Couldn't go in a header
            r#"{"key":"a b","port":47990}"#,
            "{\"key\":\"a\\nb\",\"port\":47990}",
        ] {
            assert!(parse_control(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn calls_only_ever_go_to_loopback() {
        let e = EngineClient::at("unused").unwrap();
        assert_eq!(e.url(47990, "/api/x"), "https://127.0.0.1:47990/api/x");
    }

    #[test]
    fn app_ids_are_numbers_or_strings() {
        let apps: Vec<EngineApp> = serde_json::from_str(
            r#"[{"id":7,"name":"a"},{"id":"1169260647","name":"b"},{"id":"not-a-number","name":"c"},{"name":"d"}]"#,
        )
        .unwrap();
        let ids: Vec<i64> = apps.iter().map(|a| a.id).collect();
        assert_eq!(ids, [7, 1169260647, 0, 0]);
    }

    #[test]
    fn parses_engine_shapes() {
        let s: EngineSession = serde_json::from_str(
            r#"{"status":true,"app":{"id":1,"name":"Desktop"},"encoder":"nvenc","display":"DP-1",
            "sessions":[{"client_name":"Fire TV","client_address":"192.0.2.238","state":"running",
            "width":1920,"height":1080,"fps":60,"encoder_bitrate_kbps":30988,"codec":"hevc","hdr":false,"yuv444":false}]}"#,
        )
        .unwrap();
        assert!(s.streaming());
        assert_eq!(s.display.as_deref(), Some("DP-1"));
        let idle: EngineSession = serde_json::from_str(
            r#"{"status":true,"app":null,"encoder":"","display":null,"sessions":[]}"#,
        )
        .unwrap();
        assert!(!idle.streaming());
        let st: EngineStats = serde_json::from_str(
            r#"{"status":true,"window_ms":5000,"frames":300,"frames_sent":1200,"host_latency_ms":{"min":1.9,"avg":2.57,"max":4.9},"encoder":"nvenc"}"#,
        )
        .unwrap();
        assert_eq!(st.host_latency_ms.unwrap().avg, 2.57);
        let st0: EngineStats = serde_json::from_str(
            r#"{"status":true,"window_ms":5000,"frames":0,"frames_sent":0,"host_latency_ms":null,"encoder":""}"#,
        )
        .unwrap();
        assert!(st0.host_latency_ms.is_none());
        assert!(st0.sessions.is_empty());
    }

    #[test]
    fn parses_per_session_figures() {
        let s: EngineSession = serde_json::from_str(
            r#"{"status":true,"app":{"id":1,"name":"Desktop"},"encoder":"nvenc","display":"DP-1",
            "sessions":[{"client_name":"Fire TV","state":"running","codec":"hevc","client_uuid":"AAA",
            "frames":300,"host_latency_ms":{"min":4.1,"avg":7.0,"max":11.7}},
            {"client_name":"Phone","state":"running","codec":"pyrowave","client_uuid":"BBB","host_latency_ms":null}]}"#,
        )
        .unwrap();
        assert_eq!(s.sessions[0].client_uuid, "AAA");
        assert_eq!(s.sessions[0].host_latency_ms.unwrap().avg, 7.0);
        assert!(s.sessions[1].host_latency_ms.is_none());
        let st: EngineStats = serde_json::from_str(
            r#"{"status":true,"window_ms":5000,"frames":600,"frames_sent":1200,"host_latency_ms":{"min":1.9,"avg":5.0,"max":11.7},
            "encoder":"nvenc","sessions":[{"client_uuid":"AAA","client_name":"Fire TV","frames":300,"frames_sent":600,
            "host_latency_ms":{"min":4.1,"avg":7.0,"max":11.7}}]}"#,
        )
        .unwrap();
        assert_eq!(st.sessions[0].host_latency_ms.unwrap().avg, 7.0);
    }
}
