//! Test harness: a mock Pyrovision Engine (the JSON shapes of engine/patches) plus
//! the host on the fake platform, with the link server on an ephemeral port.

#![allow(dead_code)]

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pyrovision_host_core::engine::{EngineClient, Rechecks};
use pyrovision_host_core::host::{Host, HostOptions};
use pyrovision_host_core::platform::fake::FakePlatform;
use pyrovision_host_core::platform::Platform;
use pyrovision_host_core::store::{HostConfig, Store};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

/// A listener for a mock engine, on a port the system never hands out for `127.0.0.1:0`.
/// A stopped engine's port must stay free: an ephemeral port can go to another test's server
/// as soon as it is closed, and the host then finds "another streaming program" there (the
/// moonlight_pin flake). So engines take ports below Linux's ephemeral range (32768-60999)
/// and Windows' (49152-65535), one after another from a random base, as
/// scripts/ci/free-port.py does; a port in use is skipped.
async fn engine_listener() -> TcpListener {
    use std::sync::atomic::{AtomicU16, Ordering};
    use std::sync::OnceLock;
    const FIRST: u16 = 20000;
    const SPAN: u16 = 12000;
    static NEXT: OnceLock<AtomicU16> = OnceLock::new();
    let next = NEXT.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        AtomicU16::new(((nanos ^ std::process::id()) % u32::from(SPAN)) as u16)
    });
    for _ in 0..SPAN {
        let port = FIRST + next.fetch_add(1, Ordering::Relaxed) % SPAN;
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
            return listener;
        }
    }
    panic!(
        "no free port for a mock engine in {FIRST}-{}",
        FIRST + SPAN - 1
    );
}

/// The key the engine publishes at its first start.
pub const KEY: &str = "pv-control-key";

#[derive(Debug, Default)]
pub struct EngineState {
    pub streaming: bool,
    pub display: String,
    pub frames_sent: u64,
    /// `frames_sent` stays put while streaming (a still screen under a capture that sends
    /// only on change).
    pub frames_frozen: bool,
    /// Accept switches but keep capturing the old display (to test the 3 s give-up).
    pub ignore_switch: bool,
    pub switches: Vec<String>,
    pub closes: u32,
    /// `POST /api/apps/close` with a `client_uuid` that disconnected only that client
    /// (patch 0070: another one streams).
    pub closes_for_one: Vec<String>,
    /// `POST /api/apps/close` answers but the stream goes on (one that won't end).
    pub close_keeps_streaming: bool,
    /// `POST /api/apps/close` answers with this status (after doing its work).
    pub close_status: Option<u16>,
    /// `POST /api/apps/close` answers 503 (another close runs) this many more times first.
    pub close_busy: u32,
    /// `POST /api/apps/close` answers this long after it ended the streams (the engine then
    /// waits for the app's end): a poll meanwhile sees the streams gone.
    pub close_answer_delay: Option<std::time::Duration>,
    /// `POST /api/pyrovision/clients` answers only after this long (a slow engine).
    pub register_answer_delay: Option<std::time::Duration>,
    /// `GET /api/session` answers only after this long (a slow engine: the Host times out).
    pub session_answer_delay: Option<std::time::Duration>,
    /// A device that connects just before the next `POST /api/apps/close` is decided.
    pub arrives_before_close: Option<MockSession>,
    pub config: Map<String, Value>,
    /// `PATCH /api/config` answers, but nothing is kept.
    pub config_not_kept: bool,
    /// `PATCH /api/config` answers 500, and nothing is kept.
    pub config_write_fails: bool,
    /// The next `PATCH /api/config` is followed at once by a client that waits for its PIN
    /// (true) or an app that starts (false).
    pub busy_after_config_write: Option<bool>,
    pub log: String,
    pub restarts: u32,
    /// Moonlight clients waiting for a PIN (`GET /api/pin`), oldest first.
    pub pairings: Vec<MockPairing>,
    /// `GET /api/pin` reads.
    pub pin_asks: u32,
    /// PINs submitted with `POST /api/pin`: (pairing_id, pin, name).
    pub pins: Vec<(String, String, String)>,
    /// The PIN the waiting Moonlight client generated; `None` accepts any.
    pub expected_pin: Option<String>,
    /// An engine without the pairing API: `/api/pin` answers 404.
    pub no_pin_api: bool,
    /// Pairings cancelled with `DELETE /api/pin`.
    pub cancels: Vec<String>,
    /// The key the API takes (patch 0059); what the control file says is apart from it.
    pub key: String,
    /// Calls that carried the key and got through, with their method and path.
    pub calls: Vec<(String, String)>,
    /// Start streaming once this many more `GET /api/session` reads have answered "not
    /// streaming" (a stream that starts while the Host is busy).
    pub stream_after_reads: Option<u32>,
    /// Clients registered with `POST /api/pyrovision/clients` (patch 0013).
    pub clients: Vec<MockClient>,
    /// An engine without patch 0013: `/api/pyrovision/*` answers 404.
    pub no_pyrovision_api: bool,
    /// `POST /api/pyrovision/clients` answers 503 (the state could not be saved).
    pub register_fails: bool,
    /// `POST /api/display/terminate_virtual` calls.
    pub display_restores: u32,
    /// What it answers, `(status, physical_display_recovered)`; `None` is 404 (Linux's engine).
    pub display_restore_answer: Option<(bool, bool)>,
    /// uuids removed with `POST /api/clients/unpair`.
    pub unpairs: Vec<String>,
    /// Several clients streaming (engine release 9 shape, with client uuids and per-session
    /// latency); `None` is the one-session shape of older engines.
    pub sessions: Option<Vec<MockSession>>,
    /// uuids ended with `POST /api/clients/disconnect`.
    pub disconnects: Vec<String>,
    /// Bodies of `POST /api/clients/update`, in order (a client's whole record).
    pub client_updates: Vec<Value>,
    /// The display fields each client record has now (uuid -> fields).
    pub client_fields: std::collections::HashMap<String, Map<String, Value>>,
    /// `GET /api/metadata` answers this (`None`: 404, an engine without it).
    pub metadata: Option<Value>,
    /// An app still running with no stream (Windows: the engine keeps its display until it
    /// quits); `close_app` ends it.
    pub app_without_stream: Option<String>,
    /// Another streaming host (Apollo, Vibepollo, Sunshine) holds the port: its own API
    /// (`/api/...`) answers our key with 401, our routes (`/api/pyrovision/...`) and any
    /// other path with 404 whatever it gets (upstream's default handler).
    pub foreign: bool,
    /// What reached the foreign host, whatever the method or path: each request's method,
    /// path, and whether it carried the key.
    pub foreign_requests: Vec<(String, String, bool)>,
    /// The foreign host is upstream Sunshine before it has a login: its API redirects
    /// to `/welcome` instead of answering 401.
    pub foreign_welcome: bool,
    /// Routes this (older) engine doesn't have: 404 from its default handler.
    pub missing_routes: Vec<String>,
    /// Questions to `/api/pyrovision/identity` this engine answered.
    pub identity_asks: u32,
    /// Engine patch 0261: `POST /api/pyrovision/link-identity` exists. Off, it answers 404
    /// like an engine before it.
    pub link_identity_route: bool,
    /// The Host link keys' SPKI hashes the engine holds (memory only: a restart clears them).
    pub link_identity: Option<Vec<String>>,
    /// The route stores the list, then answers this status (0: it answers as usual).
    pub link_identity_status: u16,
    /// The route takes the request and answers only after this.
    pub link_identity_delay: std::time::Duration,
}

/// One client's stream in a multi-client mock.
#[derive(Debug, Clone)]
pub struct MockSession {
    pub uuid: String,
    pub name: String,
    pub address: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Its own host latency average, ms.
    pub avg_ms: f64,
}

impl MockSession {
    pub fn new(
        uuid: &str,
        name: &str,
        address: &str,
        codec: &str,
        height: u32,
        avg_ms: f64,
    ) -> Self {
        MockSession {
            uuid: uuid.into(),
            name: name.into(),
            address: address.into(),
            codec: codec.into(),
            width: height * 16 / 9,
            height,
            avg_ms,
        }
    }

    fn session_json(&self) -> Value {
        json!({
            "client_name": self.name, "client_address": self.address, "state": "running",
            "width": self.width, "height": self.height, "fps": 60, "encoder_bitrate_kbps": 20000,
            "codec": self.codec, "hdr": false, "yuv444": false, "client_uuid": self.uuid,
            "frames": 300, "host_latency_ms": self.latency_json()
        })
    }

    fn latency_json(&self) -> Value {
        json!({"min": self.avg_ms - 1.0, "avg": self.avg_ms, "max": self.avg_ms + 2.0})
    }
}

/// A client certificate the engine knows.
#[derive(Debug, Clone)]
pub struct MockClient {
    pub uuid: String,
    pub name: String,
    pub cert: String,
    pub perm: u32,
}

pub const ENGINE_UNIQUEID: &str = "A1B2C3D4-0000-4000-8000-00000000E001";
pub const ENGINE_CERT: &str = "-----BEGIN CERTIFICATE-----\nU0VSVkVS\n-----END CERTIFICATE-----\n";
/// A Moonlight client certificate, as the TV sends it (the mock only checks the PEM frame).
pub const TV_CERT: &str = "-----BEGIN CERTIFICATE-----\nVFYgQ0VSVA==\n-----END CERTIFICATE-----\n";
/// SHA-256 of `TV CERT`, the body of [`TV_CERT`]: what the engine lists for the TV (patch 0260).
pub const TV_CERT_SHA256: &str = "a7ca7df30206a2a1c650ff65ca2a16de99709956be2c2b389d87d6931a88452f";
/// Another Moonlight client's certificate (body `OTHER`).
pub const OTHER_CERT: &str = "-----BEGIN CERTIFICATE-----\nT1RIRVI=\n-----END CERTIFICATE-----\n";
pub const OTHER_CERT_SHA256: &str =
    "1c55d9b826e8dfa994370e306ae8dc2e849f3e003381dc848a0b95f782c0c0e3";
/// `PERM::_default`, what every new client gets however it pairs: list, view, launch, all input.
pub const PERM_DEFAULT: u32 = 0x0700_1F00;

#[derive(Debug, Clone)]
pub struct MockPairing {
    pub id: String,
    pub name: String,
    pub address: String,
    /// Empty: listed without the field, as an engine without patch 0260.
    pub client_cert_sha256: String,
}

#[derive(Clone)]
pub struct MockEngine {
    pub state: Arc<Mutex<EngineState>>,
    /// Where it listens.
    pub url: String,
    /// Its control file (a new folder under the target dir).
    pub control: std::path::PathBuf,
    app: Router,
    /// How to stop the running server, and its task.
    running: Arc<Mutex<Option<Running>>>,
}

type Running = (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
);

/// The engine's auth (`check_auth`, patch 0059): 401 without the key. No login, no CSRF token.
fn deny(st: &Mutex<EngineState>, h: &HeaderMap) -> Option<Response> {
    let s = st.lock().unwrap();
    let got = h.get("authorization").and_then(|v| v.to_str().ok());
    (got != Some(format!("Bearer {}", s.key).as_str())).then(unauthorized)
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, "Unauthorized").into_response()
}

const DISPLAYS: &[(&str, &str)] = &[
    ("DP-1", "LG Electronics LG ULTRAGEAR 521MXQPR8846 (DP-1)"),
    (
        "DP-2",
        "GIGA-BYTE TECHNOLOGY CO., LTD. G32QC 20380B006315 (DP-2)",
    ),
    ("PYRO-1", "Headless output 1 (PYRO-1)"),
];

type S = State<Arc<Mutex<EngineState>>>;

async fn displays(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let list: Vec<Value> = DISPLAYS
        .iter()
        .map(|(n, d)| json!({"name": n, "description": d}))
        .collect();
    Json(json!({"displays": list, "status": true})).into_response()
}

async fn switch_display(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap();
    let name = v["name"].as_str().unwrap_or("").to_string();
    if !s.streaming {
        return Json(json!({"status": false, "error": "No stream is running"})).into_response();
    }
    if !DISPLAYS.iter().any(|(n, _)| *n == name) {
        return Json(json!({"status": false, "error": "Unknown display"})).into_response();
    }
    s.switches.push(name.clone());
    if !s.ignore_switch {
        s.display = name;
    }
    Json(json!({"status": true})).into_response()
}

async fn session(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let delay = st.lock().unwrap().session_answer_delay;
    if let Some(d) = delay {
        tokio::time::sleep(d).await;
    }
    let mut s = st.lock().unwrap();
    match s.stream_after_reads {
        Some(0) => {
            s.stream_after_reads = None;
            s.streaming = true;
            s.display = "DP-1".into();
        }
        Some(n) => s.stream_after_reads = Some(n - 1),
        None => {}
    }
    if let (true, Some(list)) = (s.streaming, s.sessions.as_ref()) {
        return Json(json!({
            "status": true,
            "app": {"id": 1, "name": "Desktop"},
            "encoder": "nvenc",
            "display": s.display,
            "sessions": list.iter().map(MockSession::session_json).collect::<Vec<_>>()
        }))
        .into_response();
    }
    if s.streaming {
        Json(json!({
            "status": true,
            "app": {"id": 1, "name": "Desktop"},
            "encoder": "nvenc",
            "display": s.display,
            "sessions": [{
                "client_name": "Living room Fire TV", "client_address": "192.0.2.238",
                "state": "running", "width": 1920, "height": 1080, "fps": 60,
                "encoder_bitrate_kbps": 30988, "codec": "hevc", "hdr": false, "yuv444": false
            }]
        }))
        .into_response()
    } else {
        let app = s
            .app_without_stream
            .as_ref()
            .map(|n| json!({"id": 2, "name": n}));
        Json(json!({"status": true, "app": app, "encoder": "nvenc", "display": null, "sessions": []}))
            .into_response()
    }
}

async fn stats(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    if let (true, Some(list)) = (s.streaming, s.sessions.clone()) {
        if !s.frames_frozen {
            s.frames_sent += 6;
        }
        let avg = list.iter().map(|x| x.avg_ms).sum::<f64>() / list.len().max(1) as f64;
        return Json(json!({
            "status": true, "window_ms": 5000, "frames": 300 * list.len(), "frames_sent": s.frames_sent,
            "host_latency_ms": {"min": 1.0, "avg": avg, "max": 12.0}, "encoder": "nvenc",
            "sessions": list.iter().map(|x| json!({"client_uuid": x.uuid, "client_name": x.name,
                "frames": 300, "frames_sent": 600, "host_latency_ms": x.latency_json()})).collect::<Vec<_>>()
        }))
        .into_response();
    }
    if s.streaming {
        if !s.frames_frozen {
            s.frames_sent += 6;
        }
        Json(json!({
            "status": true, "window_ms": 5000, "frames": 300, "frames_sent": s.frames_sent,
            "host_latency_ms": {"min": 1.9, "avg": 2.57, "max": 4.9}, "encoder": "nvenc"
        }))
        .into_response()
    } else {
        Json(json!({
            "status": true, "window_ms": 5000, "frames": 0, "frames_sent": s.frames_sent,
            "host_latency_ms": null, "encoder": "nvenc"
        }))
        .into_response()
    }
}

async fn close_app(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    // The state's lock isn't held across the wait
    let (response, delay) = close_app_now(&st, &body);
    if let Some(d) = delay {
        tokio::time::sleep(d).await;
    }
    response
}

/// What `POST /api/apps/close` does, and how long it then waits before it answers.
fn close_app_now(
    st: &Arc<Mutex<EngineState>>,
    body: &Bytes,
) -> (Response, Option<std::time::Duration>) {
    let mut s = st.lock().unwrap();
    if s.close_busy > 0 {
        s.close_busy -= 1;
        let busy = (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "Another close is still running"})),
        );
        return (busy.into_response(), None);
    }
    if let Some(arrived) = s.arrives_before_close.take() {
        s.sessions.get_or_insert_with(Vec::new).push(arrived);
        s.streaming = true;
    }
    // As the engine (0070): a client's End stream ends everything only while it is alone
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    if let Some(uuid) = v["client_uuid"].as_str() {
        let others = s
            .sessions
            .as_ref()
            .is_some_and(|l| l.iter().any(|x| x.uuid != uuid));
        if others {
            s.closes_for_one.push(uuid.to_string());
            if let Some(list) = s.sessions.as_mut() {
                list.retain(|x| x.uuid != uuid);
            }
            let ended = Json(json!({"status": true, "ended": "device"}));
            return (ended.into_response(), None);
        }
    }
    s.closes += 1;
    if !s.close_keeps_streaming {
        s.streaming = false;
        s.app_without_stream = None;
    }
    if let Some(code) = s.close_status {
        return (StatusCode::from_u16(code).unwrap().into_response(), None);
    }
    (
        Json(json!({"status": true})).into_response(),
        s.close_answer_delay,
    )
}

async fn clients_list(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let s = st.lock().unwrap();
    let certs: Vec<Value> = s
        .clients
        .iter()
        .map(|c| {
            // Vibepollo's record shape (nvhttp `get_all_clients`)
            let mut rec = json!({
                "name": c.name, "uuid": c.uuid, "perm": c.perm, "display_mode": "",
                "output_name_override": "", "virtual_display_mode": "",
                "virtual_display_layout": "", "enable_legacy_ordering": true,
                "allow_client_commands": true, "always_use_virtual_display": false,
                "prefer_10bit_sdr": false, "connected": false, "last_seen": 1
            });
            if let Some(f) = s.client_fields.get(&c.uuid) {
                for (k, v) in f {
                    rec[k] = v.clone();
                }
            }
            rec
        })
        .collect();
    Json(json!({"status": true, "named_certs": certs})).into_response()
}

/// Vibepollo's `/api/clients/update`: replaces the client's whole record.
async fn clients_update(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap();
    let uuid = v["uuid"].as_str().unwrap_or("").to_string();
    let Some(i) = s.clients.iter().position(|c| c.uuid == uuid) else {
        return Json(json!({"status": false})).into_response();
    };
    if let Some(p) = v["perm"].as_u64() {
        s.clients[i].perm = p as u32;
    }
    let fields = v.as_object().cloned().unwrap_or_default();
    s.client_fields.insert(uuid, fields);
    s.client_updates.push(v);
    Json(json!({"status": true})).into_response()
}

async fn metadata(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    match st.lock().unwrap().metadata.clone() {
        Some(m) => Json(m).into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn clients_disconnect(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let uuid = v["uuid"].as_str().unwrap_or("").to_string();
    s.disconnects.push(uuid.clone());
    let mut removed = false;
    if let Some(list) = s.sessions.as_mut() {
        let before = list.len();
        list.retain(|x| x.uuid != uuid);
        removed = before != list.len();
        if list.is_empty() {
            s.streaming = false;
        }
    }
    Json(json!({"status": removed})).into_response()
}

async fn get_config(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let s = st.lock().unwrap();
    let mut m = s.config.clone();
    m.insert("status".into(), json!(true));
    m.insert("platform".into(), json!("linux"));
    m.insert("version".into(), json!("2026.914.233613-pyrovision.1"));
    Json(Value::Object(m)).into_response()
}

async fn patch_config(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap();
    if s.config_write_fails {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if s.config_not_kept {
        return Json(json!({"status": true})).into_response();
    }
    match s.busy_after_config_write.take() {
        Some(true) => s.pairings.push(MockPairing {
            id: "p1".into(),
            name: "Phone".into(),
            address: "192.0.2.70".into(),
            client_cert_sha256: String::new(),
        }),
        Some(false) => s.app_without_stream = Some("Game".into()),
        None => {}
    }
    // A merge, as the engine's PATCH: null or empty removes a setting
    for (k, val) in v.as_object().cloned().unwrap_or_default() {
        if val.is_null() || val.as_str() == Some("") {
            s.config.remove(&k);
        } else {
            s.config.insert(k, val);
        }
    }
    Json(json!({"status": true})).into_response()
}

async fn logs(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    st.lock().unwrap().log.clone().into_response()
}

/// Patch 0261's checks: at most 8 distinct 64-character lower-case hex digests, else 400.
async fn link_identity(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if !st.lock().unwrap().link_identity_route {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let spki: Option<Vec<String>> = v["spki"].as_array().and_then(|a| {
        a.iter()
            .map(|e| e.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
    });
    let valid = spki.as_ref().is_some_and(|l| {
        let distinct: std::collections::HashSet<_> = l.iter().collect();
        l.len() <= 8
            && distinct.len() == l.len()
            && l.iter().all(|e| {
                e.len() == 64
                    && e.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    });
    if !valid {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": false, "error": "bad spki list"})),
        )
            .into_response();
    }
    let (status, delay) = {
        let mut s = st.lock().unwrap();
        s.link_identity = spki;
        (s.link_identity_status, s.link_identity_delay)
    };
    tokio::time::sleep(delay).await;
    if status != 0 {
        let code = StatusCode::from_u16(status).unwrap();
        return (
            code,
            Json(json!({"status": false, "error": "told to fail"})),
        )
            .into_response();
    }
    Json(json!({"status": true})).into_response()
}

async fn restart(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    st.lock().unwrap().restarts += 1;
    Json(json!({"status": true})).into_response()
}

async fn get_pin(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    s.pin_asks += 1;
    if s.no_pin_api {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    let list: Vec<Value> = s
        .pairings
        .iter()
        .map(|p| {
            let mut e = json!({"id": p.id, "name": p.name, "address": p.address});
            if !p.client_cert_sha256.is_empty() {
                e["client_cert_sha256"] = json!(p.client_cert_sha256);
            }
            e
        })
        .collect();
    Json(json!({"pairings": list})).into_response()
}

async fn post_pin(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    if s.no_pin_api {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    let v: Value = serde_json::from_slice(&body).unwrap();
    let id = v["pairing_id"].as_str().unwrap_or("").to_string();
    let pin = v["pin"].as_str().unwrap_or("").to_string();
    let name = v["name"].as_str().unwrap_or("").to_string();
    if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return (
            StatusCode::BAD_REQUEST,
            "pairing_id must contain exactly 32 hexadecimal characters",
        )
            .into_response();
    }
    if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return (
            StatusCode::BAD_REQUEST,
            "PIN must contain exactly 4 numeric digits",
        )
            .into_response();
    }
    s.pins.push((id.clone(), pin.clone(), name.clone()));
    let Some(pos) = s.pairings.iter().position(|p| p.id == id) else {
        return Json(json!({"status": false})).into_response();
    };
    let ok = s.expected_pin.as_ref().is_none_or(|want| *want == pin);
    // Either way the pairing session is over.
    let paired = s.pairings.remove(pos);
    if ok {
        // A PIN pairing adds the client, as the engine does
        let n = s.clients.len();
        s.clients.push(MockClient {
            uuid: format!("919E47{n:02}-0000-4000-8000-000000000000"),
            name: if name.is_empty() { paired.name } else { name },
            cert: format!("pin-paired-{n}"),
            perm: PERM_DEFAULT,
        });
    }
    Json(json!({"status": ok})).into_response()
}

async fn delete_pin(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap();
    let id = v["pairing_id"].as_str().unwrap_or("").to_string();
    let before = s.pairings.len();
    s.pairings.retain(|p| p.id != id);
    let found = s.pairings.len() < before;
    s.cancels.push(id);
    Json(json!({"status": found})).into_response()
}

async fn pyrovision_identity(State(st): S, h: HeaderMap) -> Response {
    st.lock().unwrap().identity_asks += 1;
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    if st.lock().unwrap().no_pyrovision_api {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    Json(
        json!({"status": true, "uniqueid": ENGINE_UNIQUEID, "server_cert": ENGINE_CERT,
        "http_port": 47989, "https_port": 47984}),
    )
    .into_response()
}

async fn pyrovision_clients(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let delay = st.lock().unwrap().register_answer_delay;
    if let Some(d) = delay {
        tokio::time::sleep(d).await;
    }
    let mut s = st.lock().unwrap();
    if s.no_pyrovision_api {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    if s.register_fails {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "The engine could not store the client"})),
        )
            .into_response();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let name = v["name"].as_str().unwrap_or("").trim().to_string();
    let cert = v["cert"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() || !cert.starts_with("-----BEGIN CERTIFICATE-----") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": false, "error": "cert must be one PEM certificate"})),
        )
            .into_response();
    }
    let (client, created) = match s.clients.iter_mut().find(|c| c.cert == cert) {
        Some(c) => {
            c.name = name;
            (c.clone(), false)
        }
        None => {
            let c = MockClient {
                uuid: format!("C11E47{:02}-0000-4000-8000-000000000000", s.clients.len()),
                name,
                cert,
                perm: PERM_DEFAULT,
            };
            s.clients.push(c.clone());
            (c, true)
        }
    };
    Json(
        json!({"status": true, "uuid": client.uuid, "name": client.name, "perm": client.perm,
        "created": created}),
    )
    .into_response()
}

async fn display_restore(State(st): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    s.display_restores += 1;
    match s.display_restore_answer {
        Some((status, recovered)) => {
            Json(json!({"status": status, "physical_display_recovered": recovered})).into_response()
        }
        None => (StatusCode::BAD_REQUEST, "bad request").into_response(),
    }
}

async fn clients_unpair(State(st): S, h: HeaderMap, body: Bytes) -> Response {
    if let Some(r) = deny(&st, &h) {
        return r;
    }
    let mut s = st.lock().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let uuid = v["uuid"].as_str().unwrap_or("").to_string();
    let before = s.clients.len();
    s.clients.retain(|c| c.uuid != uuid);
    let removed = before != s.clients.len();
    s.unpairs.push(uuid);
    Json(json!({"status": removed})).into_response()
}

/// With `foreign`, another host answers instead of the engine: it records the request and
/// answers 404.
async fn foreign_host(
    State(st): S,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    {
        let mut s = st.lock().unwrap();
        if s.foreign {
            let with_key = req.headers().contains_key("authorization");
            s.foreign_requests.push((
                req.method().to_string(),
                req.uri().path().to_string(),
                with_key,
            ));
            // Its own API refuses our key (or, with no login yet, sends to /welcome); our
            // routes it doesn't have
            let path = req.uri().path();
            if path.starts_with("/api/") && !path.starts_with("/api/pyrovision/") {
                if s.foreign_welcome {
                    return (StatusCode::TEMPORARY_REDIRECT, [("location", "/welcome")])
                        .into_response();
                }
                return unauthorized();
            }
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"status_code": 404, "error": "Not Found"})),
            )
                .into_response();
        }
    }
    let missing = {
        let mut s = st.lock().unwrap();
        let wanted = format!("Bearer {}", s.key);
        let with_key = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            == Some(wanted.as_str());
        if with_key {
            let call = (req.method().to_string(), req.uri().path().to_string());
            s.calls.push(call);
        }
        s.missing_routes.iter().any(|r| r == req.uri().path())
    };
    if missing {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"status_code": 404, "error": "Not Found"})),
        )
            .into_response();
    }
    next.run(req).await
}

impl MockEngine {
    pub async fn start() -> MockEngine {
        let mut config = Map::new();
        config.insert("capture".into(), json!("wlr"));
        config.insert("output_name".into(), json!("DP-1"));
        let state = Arc::new(Mutex::new(EngineState {
            display: "DP-1".into(),
            config,
            log: "[x]: Info: config: 'capture' = wlr\n[x]: Info: Found HEVC encoder: hevc_nvenc [nvenc]\n"
                .into(),
            key: KEY.into(),
            ..Default::default()
        }));
        let app = Router::new()
            .route("/api/displays", get(displays))
            .route("/api/display", post(switch_display))
            .route("/api/session", get(session))
            .route("/api/stats", get(stats))
            .route("/api/apps/close", post(close_app))
            .route("/api/config", get(get_config).patch(patch_config))
            .route("/api/logs", get(logs))
            .route("/api/restart", post(restart))
            .route("/api/pin", get(get_pin).post(post_pin).delete(delete_pin))
            .route("/api/pyrovision/identity", get(pyrovision_identity))
            .route("/api/pyrovision/clients", post(pyrovision_clients))
            .route("/api/pyrovision/link-identity", post(link_identity))
            .route("/api/display/terminate_virtual", post(display_restore))
            .route("/api/clients/unpair", post(clients_unpair))
            .route("/api/clients/disconnect", post(clients_disconnect))
            .route("/api/clients/list", get(clients_list))
            .route("/api/clients/update", post(clients_update))
            .route("/api/metadata", get(metadata))
            // Before the layer, so it records every path (upstream's default handler: 404)
            .fallback(|| async { StatusCode::NOT_FOUND })
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                foreign_host,
            ))
            .with_state(state.clone());
        let listener = engine_listener().await;
        let addr = listener.local_addr().unwrap();
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "pv-engine-{}",
            pyrovision_host_core::store::random_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = MockEngine {
            state,
            url: format!("http://{addr}"),
            control: dir.join(pyrovision_host_core::engine::CONTROL_FILE),
            app,
            running: Arc::new(Mutex::new(None)),
        };
        engine.write_control(KEY, addr.port());
        engine.serve(listener);
        engine
    }

    fn serve(&self, listener: TcpListener) {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let app = self.app.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        });
        *self.running.lock().unwrap() = Some((stop, task));
    }

    pub fn port(&self) -> u16 {
        self.url.rsplit(':').next().unwrap().parse().unwrap()
    }

    /// The control file says this, as the engine writes it (the file is complete before it
    /// gets its name).
    pub fn write_control(&self, key: &str, port: u16) {
        let temporary = self.control.with_extension("tmp");
        std::fs::write(&temporary, json!({"key": key, "port": port}).to_string()).unwrap();
        std::fs::rename(&temporary, &self.control).unwrap();
    }

    /// The engine stops: nothing listens at its port. Its control file stays, as a stopped
    /// engine's does.
    pub async fn stop(&self) {
        let running = self.running.lock().unwrap().take();
        if let Some((stop, task)) = running {
            let _ = stop.send(());
            task.await.unwrap();
        }
    }

    /// The engine starts again on its port, with a new key in the control file. Returns the key.
    pub async fn restart(&self) -> String {
        self.stop().await;
        let key = format!("{KEY}-{}", pyrovision_host_core::store::random_uuid());
        {
            let mut s = self.state.lock().unwrap();
            s.key = key.clone();
            s.link_identity = None;
        }
        self.write_control(&key, self.port());
        let listener = TcpListener::bind(("127.0.0.1", self.port())).await.unwrap();
        self.serve(listener);
        key
    }

    /// The API takes only another key than the control file's.
    pub fn refuse_the_key(&self) {
        self.state.lock().unwrap().key = "not-the-published-key".into();
    }

    /// A client of this engine, with the Host's defaults.
    pub fn client(&self) -> EngineClient {
        EngineClient::at(self.control.clone()).unwrap().plain_http()
    }

    /// A Moonlight client starts pairing: it now waits for a PIN. The engine lists Moonlight's
    /// stock name as it does (`nvhttp.cpp`, `getservercert`; "Device" since patch 0067, which
    /// moonlight_pin.rs also checks in its older form). This doesn't apply its limit of
    /// one waiting client; [`Self::request_pairing`] does.
    pub fn add_pairing(&self, id: &str, name: &str, address: &str) {
        self.add_pairing_with_cert(id, name, address, "");
    }

    /// [`Self::add_pairing`] from an engine with patch 0260: it lists the client's
    /// certificate fingerprint.
    pub fn add_pairing_with_cert(&self, id: &str, name: &str, address: &str, sha256: &str) {
        self.state.lock().unwrap().pairings.push(MockPairing {
            id: id.into(),
            name: if name == "roth" {
                "Device".into()
            } else {
                name.into()
            },
            address: address.into(),
            client_cert_sha256: sha256.into(),
        });
    }

    /// [`Self::add_pairing`] as the engine admits it (`max_pending_sessions` is 1): the same
    /// client (here, its address) replaces its request, another gets 429. False when refused.
    pub fn request_pairing(&self, id: &str, name: &str, address: &str) -> bool {
        self.request_pairing_with_cert(id, name, address, "")
    }

    /// [`Self::request_pairing`] from an engine with patch 0260.
    pub fn request_pairing_with_cert(
        &self,
        id: &str,
        name: &str,
        address: &str,
        sha256: &str,
    ) -> bool {
        {
            let mut s = self.state.lock().unwrap();
            s.pairings.retain(|p| p.address != address);
            if !s.pairings.is_empty() {
                return false;
            }
        }
        self.add_pairing_with_cert(id, name, address, sha256);
        true
    }

    /// Several clients stream (engine release 9 shape).
    pub fn set_sessions(&self, list: Vec<MockSession>) {
        let mut s = self.state.lock().unwrap();
        s.streaming = !list.is_empty();
        s.display = "DP-1".into();
        s.sessions = Some(list);
    }

    pub fn set_streaming(&self, on: bool) {
        let mut s = self.state.lock().unwrap();
        s.streaming = on;
        if on {
            s.display = "DP-1".into();
        }
    }
}

pub struct Harness {
    pub host: Host,
    pub fake: FakePlatform,
    pub engine: MockEngine,
    /// Link base URL, e.g. http://127.0.0.1:41234
    pub link: String,
    pub http: reqwest::Client,
    /// The auto-installer's directory (a temporary one), under the target dir.
    pub installer_dir: std::path::PathBuf,
    /// The Host's state directory (`sessions.jsonl`, crash files), under the target dir.
    pub state_dir: std::path::PathBuf,
}

impl Harness {
    pub async fn new() -> Harness {
        Self::with(|_| {}).await
    }

    /// [`Self::new`] with the test's own changes to the Host's options.
    pub async fn with(tweak: impl FnOnce(&mut HostOptions)) -> Harness {
        let store = Store::memory(HostConfig {
            host_name: "testpc".into(),
            ..Default::default()
        });
        Self::with_store(store, tweak).await
    }

    /// [`Self::with`] on the test's own settings store.
    pub async fn with_store(store: Store, tweak: impl FnOnce(&mut HostOptions)) -> Harness {
        Self::with_platform(store, tweak, |_, fake| fake.platform()).await
    }

    /// [`Self::with_store`] on a platform the test makes from the mock engine and the fake
    /// (the fake's engine control file already points at the mock).
    pub async fn with_platform(
        store: Store,
        tweak: impl FnOnce(&mut HostOptions),
        platform: impl FnOnce(&MockEngine, &FakePlatform) -> Platform,
    ) -> Harness {
        let engine = MockEngine::start().await;
        let fake = FakePlatform::new();
        fake.state.lock().unwrap().engine_control = Some(engine.control.clone());
        // The auto-installer's directory; tests create its inbox when they need one. Under the
        // target dir like every test folder, never the system temp folder (it was left there)
        let installer_dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "pv-installer-{}",
            pyrovision_host_core::store::random_uuid()
        ));
        std::fs::create_dir_all(&installer_dir).unwrap();
        let state_dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "pv-state-{}",
            pyrovision_host_core::store::random_uuid()
        ));
        let opts = HostOptions {
            confirm_timeout: Duration::from_millis(600),
            confirm_poll: Duration::from_millis(20),
            status_interval: Duration::from_millis(200),
            sources_interval: Duration::from_millis(200),
            moonlight_pin_wait: Duration::from_millis(600),
            client_stats_ttl: Duration::from_millis(400),
            engine_plain_http: true,
            // What answers is asked anew at once: tests change it from one call to the next
            engine_rechecks: Rechecks {
                other: Duration::ZERO,
                down: Duration::ZERO,
                ..Rechecks::default()
            },
            launch_poll: Duration::from_millis(20),
            launch_settle: Duration::from_millis(60),
            idle_status_interval: Duration::from_millis(500),
            idle_sources_interval: Duration::from_millis(1000),
            idle_after: Duration::from_millis(300),
            installer_dir: installer_dir.clone(),
            update_timeout: Duration::from_secs(3),
            update_poll: Duration::from_millis(20),
            engine_info_ttl: Duration::ZERO,
            firewall_report_ttl: Duration::from_secs(300),
            state_dir: Some(state_dir.clone()),
            engine_restart_grace: Duration::from_secs(2),
            engine_restart_settle: Duration::ZERO,
            engine_loop_limit: Duration::from_secs(120),
            wake_wait: Duration::from_millis(300),
            wake_poll: Duration::from_millis(20),
            wake_settle: Duration::from_millis(60),
            screen_watch: Duration::from_millis(400),
            screen_watch_poll: Duration::from_millis(20),
            screen_grace: Duration::from_millis(300),
            stage_ttl: Duration::from_secs(60),
            stage_display_wait: Duration::from_secs(60),
            screen_remove_delay: Duration::from_millis(30),
            shortcut_check: Duration::ZERO,
            // Never the real URL in tests; with the placeholder key nothing is fetched anyway
            // (tests/update_check.rs sets a local server and the test key)
            update_manifest_url: "http://127.0.0.1:9/manifest.json".into(),
            update_public_key: pyrovision_host_core::update_check::KEY_PLACEHOLDER.into(),
            update_startup_delay: (Duration::ZERO, Duration::ZERO),
            update_fetch_timeout: Duration::from_secs(2),
            update_retry_after: Duration::from_secs(3600),
            removal_drain_wait: Duration::from_secs(5),
            pair_op_budget: pyrovision_host_core::vdisplay::PAIR_BUDGET,
            reveal_window: pyrovision_host_core::pairing::REVEAL_WINDOW,
            nonce_deadline: pyrovision_host_core::pairing::NONCE_DEADLINE,
            upgrade_token_ttl: pyrovision_host_core::host::UPGRADE_TOKEN_TTL,
            upgrade_window: pyrovision_host_core::host::UPGRADE_WINDOW,
            update_clock: None,
            allow_unlisted_packages: false,
            // Never the real Windows button (UAC, the network): tests give a fake
            update_button: None,
            driver_switch: None,
        };
        let mut opts = opts;
        tweak(&mut opts);
        let host = Host::new(platform(&engine, &fake), store, opts).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let link = format!("http://{}", listener.local_addr().unwrap());
        let h2 = host.clone();
        tokio::spawn(async move {
            pyrovision_host_core::link::serve(h2, listener)
                .await
                .unwrap();
        });
        Harness {
            host,
            fake,
            engine,
            link,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            installer_dir,
            state_dir,
        }
    }

    /// Pair a TV the way the TV app does and return its token.
    pub async fn pair(&self, device_id: &str) -> String {
        self.pair_with(device_id, None).await["token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Pair a TV with [`TV_CERT`] as a real TV that relays its PIN does: the engine refuses
    /// the registration, so the device has no engine client until the PIN pairing notes one.
    /// Returns the token.
    pub async fn pair_tv(&self, device_id: &str) -> String {
        self.engine.state.lock().unwrap().register_fails = true;
        let p = self.pair_with(device_id, Some(TV_CERT)).await;
        self.engine.state.lock().unwrap().register_fails = false;
        p["token"].as_str().unwrap().to_string()
    }

    /// Pair a TV (v1.4 when `moonlight_cert` is set) and return the approved poll answer.
    pub async fn pair_with(&self, device_id: &str, moonlight_cert: Option<&str>) -> Value {
        let mut body = json!({"device_id": device_id, "device_name": "Living room Fire TV"});
        if let Some(cert) = moonlight_cert {
            body["moonlight_cert"] = json!(cert);
        }
        let r: Value = self
            .http
            .post(format!("{}/v1/pair/request", self.link))
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = r["request_id"].as_str().unwrap().to_string();
        self.host.approve_pairing(&id).await.unwrap();
        let p: Value = self
            .http
            .get(format!("{}/v1/pair/request/{id}", self.link))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(p["status"], "approved");
        p
    }

    pub fn get(&self, token: &str, path: &str) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}{path}", self.link))
            .bearer_auth(token)
    }

    pub fn post(&self, token: &str, path: &str, body: Value) -> reqwest::RequestBuilder {
        self.http
            .post(format!("{}{path}", self.link))
            .bearer_auth(token)
            .json(&body)
    }
}

pub const LG_ID: &str = "edid:LG Electronics:LG ULTRAGEAR:521MXQPR8846";
pub const GIGA_ID: &str = "edid:GIGA-BYTE TECHNOLOGY CO., LTD.:G32QC:20380B006315";

/// A request body as a 0.2.3 TV (`LinkJson` at 1ab0b4f2) sends it, by the name of the v1.12
/// golden that holds the same body (link_contract.rs checks the two match).
pub fn old_tv_body(file: &str) -> Value {
    match file {
        "pair-request.request.json" => {
            json!({"device_id": "tv-022", "device_name": "Living room Fire TV"})
        }
        "moonlight-pin.request.json" => json!({"pin": "1234"}),
        "sources-select.request.display.json" => json!({"kind": "display", "id": LG_ID}),
        "client-stats.request.json" => json!({
            "network_ms": 1.0, "network_var_ms": 0.5, "decode_ms": 2.7,
            "frames_dropped_pct": 0.0, "bitrate_kbps": 40000, "received_fps": 59.9,
            "rendered_fps": 59.8, "decoder": "OMX.amlogic.hevc.decoder.awesome2",
            "idr_count": 3, "wifi_rssi_dbm": -52, "pacing": "latency",
            "display_hz": 60.0, "bitrate_control": null
        }),
        "session-quit.request.json" => json!({"all": true}),
        other => panic!("no 0.2.3 body for {other}"),
    }
}

/// The files [`old_tv_body`] knows.
pub const OLD_TV_BODIES: [&str; 5] = [
    "pair-request.request.json",
    "moonlight-pin.request.json",
    "sources-select.request.display.json",
    "client-stats.request.json",
    "session-quit.request.json",
];
