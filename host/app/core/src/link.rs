//! The Pyrovision link: HTTP + WebSocket API for the TV app.

use crate::error::{Code, Error};
use crate::host::{AppSelect, FocusTarget, Host, LinkCut};
use crate::link_tls::LinkConn;
use crate::model::{
    ClientApp, ClientDisplay, ClientStats, Event, NetworkTest, SourceKind, SourceRef,
};
use crate::net::is_lan;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Request, State};
use axum::http::{header, request::Parts, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        // The raw detail stays on this PC (log and report); the device gets the sentence.
        // A few distinct details per sentence a minute at most: any LAN client can post
        // bodies whose parser message differs each time, and they mustn't flood the log
        if let Some(detail) = &self.detail {
            let verdict = {
                let mut seen = DETAIL_LOGGED.lock().unwrap_or_else(|p| p.into_inner());
                let wall = crate::util::now_unix();
                worth_logging(&mut seen, &self.message, detail, Instant::now(), wall)
            };
            for c in verdict.closed {
                crate::hlog!(
                    "pyrovision: link: {} more suppressed in the minute from {}: {}",
                    c.suppressed,
                    crate::util::utc_rfc3339(c.from_unix),
                    c.sentence
                );
            }
            if verdict.log {
                self.log_detail("link");
            }
        }
        let mut response = (
            status,
            Json(json!({"error": self.code.as_str(), "message": self.message})),
        )
            .into_response();
        if self.code == Code::NotReady {
            response.headers_mut().insert(
                header::RETRY_AFTER,
                header::HeaderValue::from(NOT_READY_RETRY_AFTER_SECS),
            );
        }
        response
    }
}

type ApiResult<T> = Result<T, Error>;

/// `Retry-After` (seconds) on a 503 `not_ready` ([`Host::link_not_ready`]); no other
/// answer carries it.
pub const NOT_READY_RETRY_AFTER_SECS: u32 = 30;

/// The window the link's detail logging is limited in.
const DETAIL_LOG_EVERY: Duration = Duration::from_secs(60);
/// Distinct details logged per sentence in one window.
const DETAIL_LOG_MAX: usize = 3;

/// One sentence's window: when it started (and on the clock, for the log), the details
/// logged in it, and how many more weren't.
struct DetailWindow {
    start: Instant,
    start_unix: u64,
    logged: Vec<String>,
    suppressed: usize,
}

type DetailLog = Option<std::collections::HashMap<String, DetailWindow>>;
static DETAIL_LOGGED: std::sync::Mutex<DetailLog> = std::sync::Mutex::new(None);

/// A window that closed with details left out, for one "N more suppressed" line. That line
/// may come long after the minute (at the next link error), so it names the minute's start.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Closed {
    sentence: String,
    suppressed: usize,
    from_unix: u64,
}

/// What [`worth_logging`] decided.
#[derive(Debug, PartialEq)]
struct Verdict {
    /// Log this detail now.
    log: bool,
    /// Windows that closed with details left out.
    closed: Vec<Closed>,
}

/// Whether to log `detail` under `sentence` now: not when it was logged in this window, nor
/// when [`DETAIL_LOG_MAX`] details were. Keyed by the sentence (the Host's own few), so a
/// detail that differs on every request can't make new keys; past 256 it starts over.
/// A window closes at the next call after its minute, whatever that call's sentence, and
/// reports what it left out. `wall`: the clock now (Unix seconds).
fn worth_logging(
    seen: &mut DetailLog,
    sentence: &str,
    detail: &str,
    now: Instant,
    wall: u64,
) -> Verdict {
    let map = seen.get_or_insert_with(Default::default);
    let mut closed = Vec::new();
    let report = |s: &String, w: &DetailWindow| Closed {
        sentence: s.clone(),
        suppressed: w.suppressed,
        from_unix: w.start_unix,
    };
    map.retain(|s, w| {
        let open = now.saturating_duration_since(w.start) < DETAIL_LOG_EVERY;
        if !open && w.suppressed > 0 {
            closed.push(report(s, w));
        }
        open
    });
    if !map.contains_key(sentence) && map.len() >= 256 {
        closed.extend(
            map.drain()
                .filter(|(_, w)| w.suppressed > 0)
                .map(|(s, w)| report(&s, &w)),
        );
    }
    closed.sort();
    let w = map
        .entry(sentence.to_string())
        .or_insert_with(|| DetailWindow {
            start: now,
            start_unix: wall,
            logged: Vec::new(),
            suppressed: 0,
        });
    let log = w.logged.len() < DETAIL_LOG_MAX && !w.logged.iter().any(|d| d == detail);
    if log {
        w.logged.push(detail.to_string());
    } else {
        w.suppressed += 1;
    }
    Verdict { log, closed }
}

/// A request body Pyrovision Host can't read: an older or newer app on the device.
const UNREADABLE: &str =
    "Pyrovision Host couldn't read the request. Update the app on this device.";
/// The switch's own task ended without an answer (it panicked or the runtime is stopping).
const SWITCH_STOPPED: &str = "Pyrovision Host couldn't switch. Try again.";

fn unreadable(e: impl std::fmt::Display) -> Error {
    Error::bad_request(UNREADABLE).with_detail(without_quoted(&e.to_string()))
}

/// A JSON parser's message without the values it quotes from the device's body, which may
/// hold anything: a string (`string "…"`, its `\"` escapes included) and a number or
/// boolean (`integer `…``, `floating point `…``, `boolean `…``), and a field or variant name
/// the body made up (`unknown field `…``, `unknown variant `…``). The names the type
/// expects (in backticks after other words) and the position stay.
fn without_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push_str("\"…\"");
            // Skip to the closing quote; a backslash escapes the next character
            while let Some(q) = chars.next() {
                match q {
                    '\\' => {
                        chars.next();
                    }
                    '"' => break,
                    _ => {}
                }
            }
        } else if c == '`'
            && ["unknown field ", "unknown variant "]
                .iter()
                .any(|w| out.ends_with(w))
        {
            // The name isn't escaped (it may hold backticks, even "`, expected "): it runs to
            // the last of the endings serde puts after it, as the type's names never hold one
            out.push_str("`…`");
            let rest = chars.as_str();
            let end = ["`, expected ", "`, there are no "]
                .iter()
                .filter_map(|e| rest.rfind(e))
                .max()
                .or_else(|| rest.rfind("` at line "))
                .or_else(|| rest.rfind('`'));
            chars = match end {
                Some(i) => rest[i + 1..].chars(),
                None => "".chars(),
            };
        } else if c == '`'
            && ["integer ", "floating point ", "boolean "]
                .iter()
                .any(|w| out.ends_with(w))
        {
            out.push_str("`…`");
            for q in chars.by_ref() {
                if q == '`' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A request from a paired device; holds its device id.
pub struct Device(pub String);

/// Set by [`apps_only`] on a request whose bearer token is a paired device's: its device id
/// (the [`Device`] extractor takes it rather than checking the token again).
#[derive(Clone)]
struct Authenticated(String);

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = v.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

impl FromRequestParts<Host> for Device {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Host) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers)
            .ok_or_else(|| Error::new(Code::MissingToken, "Missing bearer token"))?;
        let unknown = || Error::new(Code::UnknownToken, "Unknown token");
        if token.len() != TOKEN_LEN {
            // Never a token this Host or any other handed out
            return Err(unknown());
        }
        if let Some(Authenticated(id)) = parts.extensions.get::<Authenticated>() {
            return Ok(Device(id.clone()));
        }
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip());
        // Router-only tests have no LinkConn: plain
        let tls = parts.extensions.get::<LinkConn>().and_then(|c| c.tls);
        if let Some(id) = host.authenticate_link(token, peer, tls.as_ref())? {
            return Ok(Device(id));
        }
        if host.link_not_ready() {
            log_not_ready(peer, Instant::now());
            return Err(Error::new(
                Code::NotReady,
                "Pyrovision Host isn't ready yet. Try again in a moment.",
            ));
        }
        // link_not_ready may just have taken settings restored on disk
        host.authenticate_link(token, peer, tls.as_ref())?
            .map(Device)
            .ok_or_else(unknown)
    }
}

/// A link token's length (32 random bytes, hex).
const TOKEN_LEN: usize = 64;

/// The `not_ready` log: when each peer's last line was written, and the lines in the
/// current minute (all peers).
#[derive(Default)]
struct NotReadyLog {
    peers: std::collections::HashMap<Option<IpAddr>, Instant>,
    window: Option<Instant>,
    lines: usize,
}

static NOT_READY_LOGGED: std::sync::Mutex<Option<NotReadyLog>> = std::sync::Mutex::new(None);

/// Peers remembered at most (any LAN client can send tokens from many addresses).
const NOT_READY_PEERS_MAX: usize = 256;
/// `not_ready` lines a minute at most, all peers together.
const NOT_READY_LINES_MAX: usize = 10;

/// Log a `not_ready` answer: one line per peer address a minute, [`NOT_READY_LINES_MAX`]
/// a minute in all.
fn log_not_ready(peer: Option<IpAddr>, now: Instant) {
    let mut log = NOT_READY_LOGGED.lock().unwrap_or_else(|p| p.into_inner());
    if not_ready_worth_logging(log.get_or_insert_with(Default::default), peer, now) {
        drop(log);
        let who = peer.map_or_else(|| "a device".to_string(), |ip| ip.to_string());
        crate::hlog!(
            "pyrovision: link: {who} sent a token while this Host has new settings and no \
             paired device: answered 503 not_ready (at most one line a minute per address)"
        );
    }
}

fn not_ready_worth_logging(log: &mut NotReadyLog, peer: Option<IpAddr>, now: Instant) -> bool {
    log.peers
        .retain(|_, t| now.duration_since(*t) < DETAIL_LOG_EVERY);
    if log
        .window
        .is_none_or(|w| now.duration_since(w) >= DETAIL_LOG_EVERY)
    {
        log.window = Some(now);
        log.lines = 0;
    }
    if log.peers.contains_key(&peer)
        || log.peers.len() >= NOT_READY_PEERS_MAX
        || log.lines >= NOT_READY_LINES_MAX
    {
        return false;
    }
    log.peers.insert(peer, now);
    log.lines += 1;
    true
}

/// Answer only clients on the LAN (RFC 1918, link-local, loopback).
async fn lan_only(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if !is_lan(addr.ip()) {
        return Error::new(
            Code::Forbidden,
            "The Pyrovision link answers the local network only",
        )
        .into_response();
    }
    next.run(req).await
}

/// What the link answers a request it refuses as not from a Pyrovision app.
const APPS_ONLY: &str = "The Pyrovision link answers Pyrovision apps only";

/// Answer only the apps: a request that carries `Origin` (web browsers send it, the apps
/// never do) is refused. A request with a paired device's bearer token goes on whatever its
/// `Host` (a TV may know the PC by a name typed by hand); any other request (hello, pairing,
/// a missing or unknown token) only when its `Host` names an address or this PC
/// ([`host_header_ok`]). A request without `Host` goes on (HTTP/1.0, in-process tests).
async fn apps_only(State(host): State<Host>, mut req: Request, next: Next) -> Response {
    if req.headers().contains_key(header::ORIGIN) {
        return Error::new(Code::Forbidden, APPS_ONLY).into_response();
    }
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let tls = req.extensions().get::<LinkConn>().and_then(|c| c.tls);
    let device = bearer(req.headers())
        .filter(|t| t.len() == TOKEN_LEN)
        .map(|t| host.authenticate_link(t, peer, tls.as_ref()));
    match device {
        Some(Ok(Some(id))) => {
            req.extensions_mut().insert(Authenticated(id));
        }
        // A paired device's token, refused on this connection: the route's Device says why
        Some(Err(_)) => {}
        Some(Ok(None)) | None => {
            let refused = req
                .headers()
                .get(header::HOST)
                .is_some_and(|v| !host_header_ok(v.as_bytes(), &host.own_names()));
            if refused {
                return Error::new(Code::Forbidden, APPS_ONLY).into_response();
            }
        }
    }
    next.run(req).await
}

/// Name endings only a local network resolves (no public name ends with one).
const LOCAL_SUFFIXES: &[&str] = &[
    ".local",
    ".lan",
    ".home",
    ".home.arpa",
    ".localdomain",
    ".internal",
    ".intranet",
    ".private",
    ".corp",
    ".localhost",
];

/// Whether a `Host` header names this PC as a TV can without a token: an IP address (IPv6 in
/// brackets), with or without a port; a name of one label (`localhost`, `mypc`); a name under
/// a local-only ending ([`LOCAL_SUFFIXES`]: `mypc.lan`, `mypc.home.arpa`); or exactly one of
/// this PC's `own` names ([`Host::own_names`]; compared in lower case with `_` as `-`).
/// Anything else, such as a public name that only starts with this PC's name, is refused.
pub fn host_header_ok(value: &[u8], own: &[String]) -> bool {
    let Ok(v) = std::str::from_utf8(value) else {
        return false;
    };
    let v = v.trim();
    let name = if let Some(rest) = v.strip_prefix('[') {
        // [v6] or [v6]:port
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        let port_ok = after.is_empty()
            || after
                .strip_prefix(':')
                .is_some_and(|p| p.parse::<u16>().is_ok());
        return port_ok && addr.parse::<std::net::Ipv6Addr>().is_ok();
    } else {
        match v.rsplit_once(':') {
            Some((name, port)) if port.parse::<u16>().is_ok() => name,
            Some(_) => return false,
            None => v,
        }
    };
    if name.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty()
        || name.starts_with('.')
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
    {
        return false;
    }
    let full = name.replace('_', "-");
    !name.contains('.')
        || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s))
        || own.iter().any(|o| !o.is_empty() && *o == full)
}

fn parse_body<T: for<'de> Deserialize<'de>>(body: &Bytes) -> ApiResult<T> {
    serde_json::from_slice(body).map_err(unreadable)
}

pub fn router(host: Host) -> Router {
    Router::new()
        .route("/v1/hello", get(hello))
        .route("/v1/pair/request", post(pair_request))
        .route("/v1/pair/request/{request_id}", get(pair_poll))
        .route("/v1/pair/request/{request_id}/nonce", post(pair_nonce))
        .route("/v1/link/prove", post(link_prove))
        .route("/v1/link/upgrade", post(link_upgrade))
        .route("/v1/status", get(status))
        .route("/v1/sources", get(sources))
        .route("/v1/sources/select", post(select))
        .route("/v1/displays/{id}/name", put(rename))
        .route("/v1/session/quit", post(quit))
        .route("/v1/session/focus", post(session_focus))
        .route("/v1/moonlight/pin", post(moonlight_pin))
        .route("/v1/client/stats", post(client_stats))
        .route("/v1/client/network", post(client_network))
        .route("/v1/client/display", post(client_display))
        .route("/v1/client/app", post(client_app))
        .route("/v1/time", get(time))
        .route("/v1/thumbnails/{kind}/{id}", get(thumbnail))
        .route("/v1/events", get(events))
        .fallback(|| async { Error::not_found("No such endpoint") })
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn_with_state(host.clone(), apps_only))
        .layer(middleware::from_fn(lan_only))
        .with_state(host)
}

/// The largest request body the link reads. The largest real one is a pairing request with
/// its certificate (at most [`crate::pairing::MAX_CERT_BYTES`]); a larger body gets `413`.
pub const BODY_LIMIT: usize = 64 * 1024;

/// Bounds on the link's connections ([`serve_with`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkLimits {
    /// Connections open at once, all addresses together.
    pub max_connections: usize,
    /// Connections open at once from one address. A TV holds a few (its pool, the event
    /// socket, parallel thumbnails, and some left half-open after sleep), far below this.
    pub max_per_address: usize,
    /// Of `max_connections`, the places only paired devices' addresses take
    /// ([`Host::is_paired_address`]): other addresses together hold at most
    /// `max_connections - paired_reserve`, so they can't take the last places a TV needs.
    pub paired_reserve: usize,
    /// A new connection that sends nothing for this long is closed.
    pub first_byte: Duration,
    /// A request's headers must be in within this time, counted from the end of the previous
    /// answer on the connection (so a connection waiting for its next request is also closed
    /// after it). For the first request it counts from the first byte (plain) or the
    /// handshake's end (TLS), which must themselves come within this time of the open: up to
    /// twice this from the open. However slowly bytes come, a connection can't sit in its
    /// headers longer.
    pub header_read: Duration,
    /// A request's body must be in within this time, counted from the end of its headers;
    /// with `header_read`, this bounds the whole request's read, so a body sent slowly can't
    /// hold a place either. Past it the request is answered `408` and the connection closed.
    pub body_read: Duration,
    /// A connection on which nothing is read or written for this long is closed. Above the
    /// longest answer (a PIN relay waits up to about 45 s), and the TV's event socket pings
    /// every 15 s.
    pub idle: Duration,
}

impl Default for LinkLimits {
    fn default() -> Self {
        LinkLimits {
            max_connections: 256,
            max_per_address: 32,
            paired_reserve: 64,
            first_byte: Duration::from_secs(15),
            header_read: Duration::from_secs(10),
            body_read: Duration::from_secs(10),
            idle: Duration::from_secs(120),
        }
    }
}

/// Serve the link on `listener` until the task is dropped, with the default limits.
pub async fn serve(host: Host, listener: TcpListener) -> std::io::Result<()> {
    serve_with(host, listener, LinkLimits::default()).await
}

/// Serve the link on `listener` with `limits` on its connections ([`serve_app`] with
/// [`router`]).
pub async fn serve_with(
    host: Host,
    listener: TcpListener,
    limits: LinkLimits,
) -> std::io::Result<()> {
    serve_app(router(host.clone()), host, listener, limits).await
}

/// Serve `app` on `listener` with `limits` on its connections: HTTP/1.1 with upgrades (the
/// event socket), plain or inside TLS 1.3 on the same port (design link-encryption.md §4).
/// Each request carries its peer's address as `ConnectInfo` and a [`LinkConn`].
pub async fn serve_app(
    app: Router,
    host: Host,
    listener: TcpListener,
    limits: LinkLimits,
) -> std::io::Result<()> {
    use axum::serve::Listener;
    let paired = {
        let host = host.clone();
        std::sync::Arc::new(move |ip: IpAddr| host.is_paired_address(ip))
    };
    let mut listener = limits::Limited::new(listener, limits, paired);
    let mut tls = Tls::default();
    loop {
        let (io, addr) = listener.accept().await;
        let app = app.clone();
        // Before the config: a reset after this is seen, one before it gives the new key
        let cuts = host.link_cuts();
        let config = tls.config(&host);
        tokio::spawn(async move {
            // The first byte and a TLS handshake get the headers' time: a silent or stalled
            // client can't hold a place longer than a plain one
            let opened = tokio::time::timeout(limits.header_read, open(io, addr, config, cuts));
            let Ok(Some((io, conn))) = opened.await else {
                return;
            };
            serve_connection(io, conn, app, limits).await;
        });
    }
}

/// The TLS config for the Host's current link identity, made again when the identity changes
/// (a reset, or a restore adopted at run time). A new config also drops the old key's
/// sessions, so none resumes under it.
#[derive(Default)]
struct Tls {
    id: Option<std::sync::Arc<crate::link_identity::LinkIdentity>>,
    config: Option<std::sync::Arc<rustls::ServerConfig>>,
}

impl Tls {
    /// With the hash of the key it serves.
    fn config(&mut self, host: &Host) -> Option<(std::sync::Arc<rustls::ServerConfig>, [u8; 32])> {
        let id = host.link_identity();
        if self
            .id
            .as_ref()
            .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &id))
        {
            self.config = match crate::link_tls::server_config(&id) {
                Ok(c) => Some(c),
                Err(e) => {
                    crate::hlog!("pyrovision: link: TLS is off, the link key can't be used: {e}");
                    None
                }
            };
            self.id = Some(id.clone());
        }
        Some((self.config.clone()?, id.spki_sha256))
    }
}

/// A connection, plain or inside TLS.
enum Conn {
    Plain(limits::Stream),
    Tls(Box<tokio_rustls::server::TlsStream<limits::Stream>>),
}

/// The connection behind `io`: TLS when its first byte starts a handshake record (`0x16`),
/// else plain. `None` when it closed first, or the handshake failed or TLS is off.
async fn open(
    mut io: limits::Stream,
    peer: SocketAddr,
    config: Option<(std::sync::Arc<rustls::ServerConfig>, [u8; 32])>,
    cuts: broadcast::Receiver<LinkCut>,
) -> Option<(Conn, LinkConn)> {
    if io.first_byte().await.ok()?? != 0x16 {
        return Some((Conn::Plain(io), LinkConn { peer, tls: None }));
    }
    let (config, link_spki) = config?;
    let mut tls = tokio_rustls::TlsAcceptor::from(config)
        .accept(io)
        .await
        .ok()?;
    let info = crate::link_tls::TlsInfo::of(tls.get_ref().1, link_spki);
    // The events socket too: it keeps this stream after the upgrade
    let cert = info.client.map(|p| p.cert_sha256);
    tls.get_mut().0.cut_on(cut_when(cuts, cert));
    let conn = LinkConn {
        peer,
        tls: Some(info),
    };
    Some((Conn::Tls(Box::new(tls)), conn))
}

/// Resolves when a connection made under the current key with client certificate `cert` must
/// close: the link identity changed, or that certificate's device was unpaired. Missed cuts
/// count as one.
async fn cut_when(mut cuts: broadcast::Receiver<LinkCut>, cert: Option<[u8; 32]>) {
    loop {
        match cuts.recv().await {
            Ok(LinkCut::All) | Err(RecvError::Lagged(_)) => return,
            Ok(LinkCut::Cert(c)) if Some(c) == cert => return,
            Ok(LinkCut::Cert(_)) => {}
            Err(RecvError::Closed) => std::future::pending::<()>().await,
        }
    }
}

async fn serve_connection(io: Conn, conn: LinkConn, app: Router, limits: LinkLimits) {
    match io {
        Conn::Plain(io) => serve_http(io, conn, app, limits).await,
        Conn::Tls(io) => serve_http(*io, conn, app, limits).await,
    }
}

/// HTTP/1.1 with upgrades on `io`, each request with `conn` and its `ConnectInfo`.
async fn serve_http<I>(io: I, conn: LinkConn, app: Router, limits: LinkLimits)
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use hyper_util::rt::{TokioIo, TokioTimer};
    use tower_service::Service;
    let service =
        hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
            req.extensions_mut().insert(ConnectInfo(conn.peer));
            req.extensions_mut().insert(conn);
            let mut app = app.clone();
            let body = limits::TimedBody::new(limits.body_read);
            let late = body.late();
            let req = req.map(|b| axum::body::Body::new(body.wrap(b)));
            async move {
                let answer = app.call(req).await;
                // The handler saw a failed body read: say why, and close the
                // connection (the rest of the body would hold it)
                if late.load(std::sync::atomic::Ordering::Relaxed) {
                    return Ok(body_too_slow());
                }
                answer
            }
        });
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(limits.header_read);
    // A connection's end (closed, timed out, unreadable) is not worth a line
    let _ = http
        .serve_connection(TokioIo::new(io), service)
        .with_upgrades()
        .await;
}

/// The answer to a request whose body wasn't in within [`LinkLimits::body_read`].
fn body_too_slow() -> Response {
    let mut r = (
        StatusCode::REQUEST_TIMEOUT,
        Json(json!({
            "error": "request_timeout",
            "message": "The request's body took too long to arrive",
        })),
    )
        .into_response();
    r.headers_mut().insert(
        axum::http::header::CONNECTION,
        axum::http::HeaderValue::from_static("close"),
    );
    r
}

/// The listener behind [`serve_with`]: counts connections per address and in all, refuses
/// those over the caps at once (keeping places for paired devices' addresses), and closes a
/// connection that goes quiet.
mod limits {
    use super::LinkLimits;
    use std::collections::HashMap;
    use std::future::Future;
    use std::io;
    use std::net::{IpAddr, SocketAddr};
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll};
    use std::time::Instant;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio::net::{TcpListener, TcpStream};

    #[derive(Default)]
    struct Counts {
        total: usize,
        /// Of `total`, those from addresses that were no paired device's when they came.
        others: usize,
        per: HashMap<IpAddr, usize>,
        /// When the last "refused" line was logged (at most one a minute).
        logged: Option<Instant>,
        /// Refused since that line.
        refused: usize,
    }

    /// Whether an address is a paired device's (`Host::is_paired_address`).
    pub type PairedAddress = Arc<dyn Fn(IpAddr) -> bool + Send + Sync>;

    pub struct Limited {
        inner: TcpListener,
        limits: LinkLimits,
        paired: PairedAddress,
        counts: Arc<Mutex<Counts>>,
    }

    impl Limited {
        pub fn new(inner: TcpListener, limits: LinkLimits, paired: PairedAddress) -> Self {
            Limited {
                inner,
                limits,
                paired,
                counts: Arc::default(),
            }
        }

        /// Take a place for `ip`, or `None` when a cap is reached. An address that is no
        /// paired device's counts against the smaller cap that leaves
        /// [`LinkLimits::paired_reserve`] places free.
        fn admit(&self, ip: IpAddr) -> Option<Slot> {
            let paired = (self.paired)(ip);
            let mut c = self.counts.lock().unwrap_or_else(|p| p.into_inner());
            let mine = c.per.get(&ip).copied().unwrap_or(0);
            let others_full = !paired
                && c.others
                    >= self
                        .limits
                        .max_connections
                        .saturating_sub(self.limits.paired_reserve);
            if c.total >= self.limits.max_connections
                || mine >= self.limits.max_per_address
                || others_full
            {
                c.refused += 1;
                let now = Instant::now();
                if c.logged
                    .is_none_or(|t| now.duration_since(t).as_secs() >= 60)
                {
                    let (refused, total) = (c.refused, c.total);
                    c.logged = Some(now);
                    c.refused = 0;
                    drop(c);
                    crate::hlog!(
                        "pyrovision: link: refused {refused} connection(s) over the limits \
                         (last from {ip}, {mine} open from it, {total} in all; at most one \
                         line a minute)"
                    );
                }
                return None;
            }
            c.total += 1;
            if !paired {
                c.others += 1;
            }
            *c.per.entry(ip).or_default() += 1;
            Some(Slot {
                ip,
                paired,
                counts: self.counts.clone(),
            })
        }
    }

    impl axum::serve::Listener for Limited {
        type Io = Stream;
        type Addr = SocketAddr;

        async fn accept(&mut self) -> (Stream, SocketAddr) {
            loop {
                let (io, addr) = axum::serve::Listener::accept(&mut self.inner).await;
                // One address, however it is written
                let Some(slot) = self.admit(addr.ip().to_canonical()) else {
                    drop(io);
                    continue;
                };
                let deadline = tokio::time::Instant::now() + self.limits.first_byte;
                return (
                    Stream {
                        io,
                        _slot: slot,
                        idle: self.limits.idle,
                        timer: Box::pin(tokio::time::sleep_until(deadline)),
                        cut: None,
                        was_cut: false,
                    },
                    addr,
                );
            }
        }

        fn local_addr(&self) -> io::Result<SocketAddr> {
            self.inner.local_addr()
        }
    }

    /// A place taken in [`Counts`]; given back when the connection ends.
    struct Slot {
        ip: IpAddr,
        paired: bool,
        counts: Arc<Mutex<Counts>>,
    }

    impl Drop for Slot {
        fn drop(&mut self) {
            let mut c = self.counts.lock().unwrap_or_else(|p| p.into_inner());
            c.total = c.total.saturating_sub(1);
            if !self.paired {
                c.others = c.others.saturating_sub(1);
            }
            if let Some(n) = c.per.get_mut(&self.ip) {
                *n -= 1;
                if *n == 0 {
                    c.per.remove(&self.ip);
                }
            }
        }
    }

    /// A request body that fails with `TimedOut` when it isn't all in by its deadline
    /// ([`LinkLimits::body_read`], counted from the end of the headers), and marks `late`
    /// then. A body nobody reads (a `GET`, the event socket's upgrade) never starts the
    /// timer.
    pub struct TimedBody<B> {
        inner: B,
        deadline: tokio::time::Instant,
        timer: Option<Pin<Box<tokio::time::Sleep>>>,
        late: Arc<AtomicBool>,
    }

    impl TimedBody<()> {
        /// A deadline `within` from now; [`TimedBody::wrap`] puts a body under it.
        pub fn new(within: std::time::Duration) -> Self {
            TimedBody {
                inner: (),
                deadline: tokio::time::Instant::now() + within,
                timer: None,
                late: Arc::default(),
            }
        }

        /// Set once the deadline passed with the body unread.
        pub fn late(&self) -> Arc<AtomicBool> {
            self.late.clone()
        }

        pub fn wrap<B>(self, inner: B) -> TimedBody<B> {
            TimedBody {
                inner,
                deadline: self.deadline,
                timer: None,
                late: self.late,
            }
        }
    }

    impl<B> hyper::body::Body for TimedBody<B>
    where
        B: hyper::body::Body + Unpin,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        type Data = B::Data;
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
            let this = &mut *self;
            match Pin::new(&mut this.inner).poll_frame(cx) {
                Poll::Ready(f) => Poll::Ready(f.map(|r| r.map_err(Into::into))),
                Poll::Pending => {
                    let deadline = this.deadline;
                    let timer = this
                        .timer
                        .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
                    if timer.as_mut().poll(cx).is_ready() {
                        this.late.store(true, Ordering::Relaxed);
                        return Poll::Ready(Some(Err(Box::new(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "link request body too slow",
                        )))));
                    }
                    Poll::Pending
                }
            }
        }

        fn is_end_stream(&self) -> bool {
            self.inner.is_end_stream()
        }

        fn size_hint(&self) -> hyper::body::SizeHint {
            self.inner.size_hint()
        }
    }

    /// A connection that ends with `TimedOut` once nothing moved on it for its time, or with
    /// `ConnectionAborted` once its cut ([`Stream::cut_on`]) resolves.
    pub struct Stream {
        io: TcpStream,
        _slot: Slot,
        idle: std::time::Duration,
        timer: Pin<Box<tokio::time::Sleep>>,
        cut: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
        was_cut: bool,
    }

    impl Stream {
        /// End the connection, reads and writes alike, when `cut` resolves.
        pub fn cut_on(&mut self, cut: impl Future<Output = ()> + Send + 'static) {
            self.cut = Some(Box::pin(cut));
        }

        /// Whether the cut resolved (polling it registers this task's waker).
        fn is_cut(&mut self, cx: &mut Context<'_>) -> bool {
            if !self.was_cut {
                if let Some(c) = self.cut.as_mut() {
                    if c.as_mut().poll(cx).is_ready() {
                        self.was_cut = true;
                        self.cut = None;
                    }
                }
            }
            self.was_cut
        }

        /// The first byte the peer sends, without taking it from the stream; `None` when it
        /// closes first. Under the stream's own timer, which this doesn't restart.
        pub async fn first_byte(&mut self) -> io::Result<Option<u8>> {
            std::future::poll_fn(|cx| {
                let mut byte = [0u8; 1];
                let mut buf = ReadBuf::new(&mut byte);
                match self.io.poll_peek(cx, &mut buf) {
                    Poll::Ready(Ok(0)) => Poll::Ready(Ok(None)),
                    Poll::Ready(Ok(_)) => Poll::Ready(Ok(Some(byte[0]))),
                    Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
                    Poll::Pending if self.quiet_too_long(cx) => Poll::Ready(Err(timed_out())),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await
        }

        fn moved(&mut self) {
            let next = tokio::time::Instant::now() + self.idle;
            self.timer.as_mut().reset(next);
        }

        /// Pending: whether the time is up (the timer then wakes this task).
        fn quiet_too_long(&mut self, cx: &mut Context<'_>) -> bool {
            self.timer.as_mut().poll(cx).is_ready()
        }
    }

    fn cut_off() -> io::Error {
        io::Error::new(io::ErrorKind::ConnectionAborted, "link connection cut")
    }

    fn timed_out() -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "link connection quiet for too long",
        )
    }

    impl AsyncRead for Stream {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.is_cut(cx) {
                return Poll::Ready(Err(cut_off()));
            }
            let before = buf.filled().len();
            match Pin::new(&mut self.io).poll_read(cx, buf) {
                Poll::Ready(Ok(())) => {
                    if buf.filled().len() > before {
                        self.moved();
                    }
                    Poll::Ready(Ok(()))
                }
                Poll::Pending if self.quiet_too_long(cx) => Poll::Ready(Err(timed_out())),
                other => other,
            }
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            if self.is_cut(cx) {
                return Poll::Ready(Err(cut_off()));
            }
            match Pin::new(&mut self.io).poll_write(cx, buf) {
                Poll::Ready(Ok(n)) => {
                    if n > 0 {
                        self.moved();
                    }
                    Poll::Ready(Ok(n))
                }
                // A peer that stops reading holds the answer: the same time applies
                Poll::Pending if self.quiet_too_long(cx) => Poll::Ready(Err(timed_out())),
                other => other,
            }
        }

        fn poll_write_vectored(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bufs: &[io::IoSlice<'_>],
        ) -> Poll<io::Result<usize>> {
            if self.is_cut(cx) {
                return Poll::Ready(Err(cut_off()));
            }
            match Pin::new(&mut self.io).poll_write_vectored(cx, bufs) {
                Poll::Ready(Ok(n)) => {
                    if n > 0 {
                        self.moved();
                    }
                    Poll::Ready(Ok(n))
                }
                Poll::Pending if self.quiet_too_long(cx) => Poll::Ready(Err(timed_out())),
                other => other,
            }
        }

        fn is_write_vectored(&self) -> bool {
            self.io.is_write_vectored()
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.io).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.io).poll_shutdown(cx)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The places kept for paired devices: unknown addresses fill theirs, then only a
        /// paired device's address gets one (the link's tests can't: they all come from
        /// loopback, which is never a paired device's).
        #[tokio::test]
        async fn unknown_addresses_leave_places_for_paired_devices() {
            let tv = IpAddr::from([192, 0, 2, 40]);
            let limits = LinkLimits {
                max_connections: 6,
                max_per_address: 4,
                paired_reserve: 2,
                ..LinkLimits::default()
            };
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let l = Limited::new(listener, limits, Arc::new(move |ip| ip == tv));
            let held: Vec<Slot> = [
                [192, 0, 2, 2],
                [192, 0, 2, 2],
                [192, 0, 2, 3],
                [10, 0, 0, 3],
            ]
            .into_iter()
            .map(|a| {
                l.admit(IpAddr::from(a))
                    .expect("an unknown address's place")
            })
            .collect();
            assert!(l.admit(IpAddr::from([192, 0, 2, 4])).is_none());
            let tv_slots: Vec<Slot> = (0..2).map(|_| l.admit(tv).expect("a kept place")).collect();
            assert!(l.admit(tv).is_none(), "all places taken");
            drop(held);
            assert!(l.admit(IpAddr::from([192, 0, 2, 4])).is_some());
            drop(tv_slots);
        }
    }
}

async fn hello(State(host): State<Host>) -> Json<Value> {
    Json(host.hello())
}

#[derive(Deserialize)]
struct PairRequestBody {
    device_id: String,
    device_name: String,
    /// v1.4: the TV's Moonlight client certificate (PEM), for one pairing.
    #[serde(default)]
    moonlight_cert: Option<String>,
}

/// The TLS client certificate's hash: `Ok(None)` on plain HTTP (a router without a
/// [`LinkConn`] counts as plain), `400` over TLS without one.
fn tls_client(conn: &Option<Extension<LinkConn>>) -> ApiResult<Option<[u8; 32]>> {
    match conn.as_ref().and_then(|Extension(c)| c.tls) {
        None => Ok(None),
        Some(t) => t
            .client
            .map(|p| Some(p.cert_sha256))
            .ok_or_else(|| Error::bad_request("Pairing over TLS needs the TV's certificate")),
    }
}

async fn pair_request(
    State(host): State<Host>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    conn: Option<Extension<LinkConn>>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    // A body that can't be read is refused before it counts: it can't make a request
    let b: PairRequestBody = parse_body(&body)?;
    let cert_c = tls_client(&conn)?;
    // Over TLS the handshake's certificate is the TV's; a PEM sent beside it must be the same
    if let (Some(c), Some(pem)) = (cert_c, b.moonlight_cert.as_deref()) {
        let pem = pem.trim();
        if !pem.is_empty()
            && crate::pairing::cert_sha256(pem).as_deref() != Some(crate::util::hex(&c).as_str())
        {
            return Err(Error::bad_request(
                "moonlight_cert is not the certificate of this connection",
            ));
        }
    }
    if !host.allow_pair_request_from(addr.ip()) {
        return Err(Error::conflict(
            "Too many pairing requests. Wait a minute and try again.",
        ));
    }
    if let Some(c) = cert_c {
        let r = host.pair_request_v2(
            Some(addr.ip()),
            c,
            &b.device_id,
            &b.device_name,
            b.moonlight_cert.as_deref(),
        )?;
        return Ok(Json(serde_json::to_value(r).unwrap_or_default()));
    }
    let r = host.pair_request_from(
        Some(addr.ip()),
        &b.device_id,
        &b.device_name,
        b.moonlight_cert.as_deref(),
    )?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

async fn pair_poll(
    State(host): State<Host>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    conn: Option<Extension<LinkConn>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    // Only the address (v1) or the certificate (v2) that made the request is answered (any
    // other: 404, nothing taken)
    let cert_c = conn.and_then(|Extension(c)| c.tls?.client.map(|p| p.cert_sha256));
    let s = host.pair_poll_with(Some(addr.ip()), cert_c, &id)?;
    Ok(Json(serde_json::to_value(s).unwrap_or_default()))
}

#[derive(Deserialize)]
struct PairNonceBody {
    nt: String,
}

/// Pairing v2: the TV's nonce, answered with the Host's (link API "Encrypted link").
async fn pair_nonce(
    State(host): State<Host>,
    conn: Option<Extension<LinkConn>>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let b: PairNonceBody = parse_body(&body)?;
    let cert_c = tls_client(&conn)?
        .ok_or_else(|| Error::bad_request("The nonce goes over TLS with the TV's certificate"))?;
    let nt = crate::pairing::parse_hex32(&b.nt)
        .ok_or_else(|| Error::bad_request("nt must be 64 lowercase hex characters"))?;
    let nh = host.pair_nonce(&id, cert_c, nt)?;
    Ok(Json(json!({"nh": crate::util::hex(&nh)})))
}

/// The hashes of the TLS client certificate and of the Host key the connection was made under:
/// the move-over routes run over TLS with a client certificate only.
fn link_client_cert(conn: &Option<Extension<LinkConn>>) -> ApiResult<([u8; 32], [u8; 32])> {
    conn.as_ref()
        .and_then(|Extension(c)| c.tls)
        .and_then(|t| Some((t.client?.cert_sha256, t.link_spki)))
        .ok_or_else(|| Error::bad_request("This goes over TLS with the TV's certificate"))
}

#[derive(Deserialize)]
struct LinkProveBody {
    device_id: String,
    nonce: String,
}

/// v1.18: the token-keyed proof of the Host's key for a TV moving over (design
/// link-encryption.md §6). No token: the TV doesn't trust this TLS key yet.
async fn link_prove(
    State(host): State<Host>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    conn: Option<Extension<LinkConn>>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let b: LinkProveBody = parse_body(&body)?;
    let (cert_c, _) = link_client_cert(&conn)?;
    let nonce = crate::pairing::parse_hex32(&b.nonce)
        .ok_or_else(|| Error::bad_request("nonce must be 64 lowercase hex characters"))?;
    if !host.allow_prove_from(addr.ip()) {
        return Err(Error::conflict(
            "Too many requests. Wait a minute and try again.",
        ));
    }
    let proof = host.link_prove(&b.device_id, cert_c, nonce);
    Ok(Json(json!({"proof": crate::util::hex(&proof)})))
}

/// v1.18: a new token for the bearer's device, over the TLS link it pinned (design §6). The
/// body is ignored (the TV sends `{}`).
async fn link_upgrade(
    State(host): State<Host>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    conn: Option<Extension<LinkConn>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (cert_c, link_spki) = link_client_cert(&conn)?;
    let token =
        bearer(&headers).ok_or_else(|| Error::new(Code::MissingToken, "Missing bearer token"))?;
    match host
        .link_upgrade(token, cert_c, link_spki, Some(addr.ip()))
        .await
    {
        Ok(t) => Ok(Json(json!({"token": t}))),
        // As Device: a token this Host may not know yet is never a 401
        Err(e) if e.code == Code::UnknownToken && host.link_not_ready() => Err(Error::new(
            Code::NotReady,
            "Pyrovision Host isn't ready yet. Try again in a moment.",
        )),
        Err(e) => Err(e),
    }
}

/// v1.7: the status as this device sees it (its own stream's latency and numbers).
async fn status(
    State(host): State<Host>,
    d: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Json<Value> {
    let status = host.status_for_device(&host.status().await, &d.0, Some(addr.ip()));
    Json(serde_json::to_value(status).unwrap_or_default())
}

/// The clock `GET /v1/time` reports: on Linux `CLOCK_MONOTONIC`, the clock of the engine's
/// `std::chrono::steady_clock` and so of its timing trace. `Instant` can't be used: it hides
/// its epoch. Elsewhere (Windows is only type-checked) it counts from the first call.
#[cfg(unix)]
pub fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec; CLOCK_MONOTONIC always exists on Linux.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if rc != 0 {
        return 0;
    }
    (ts.tv_sec as u64) * 1_000_000_000 + ts.tv_nsec as u64
}

#[cfg(not(unix))]
pub fn monotonic_ns() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Name of the clock in `GET /v1/time` answers.
pub const MONOTONIC_CLOCK: &str = if cfg!(unix) {
    "CLOCK_MONOTONIC"
} else {
    "process"
};

/// `GET /v1/time` (v1.6): one NTP-style exchange for the TV's per-frame latency trace.
/// The TV notes its own send and receive times
/// around the request; with these two it gets the offset to the engine's clock and the
/// round trip. `mono_ns_rx` is taken once the request has been authenticated.
async fn time(_d: Device) -> Json<Value> {
    let rx = monotonic_ns();
    Json(json!({
        "mono_ns_rx": rx,
        "mono_ns_tx": monotonic_ns(),
        "clock": MONOTONIC_CLOCK,
    }))
}

async fn sources(State(host): State<Host>, d: Device) -> ApiResult<Json<Value>> {
    let s = host.sources_for(Some(&d.0)).await?;
    Ok(Json(serde_json::to_value(s).unwrap_or_default()))
}

fn parse_kind(s: &str) -> Option<SourceKind> {
    match s {
        "display" => Some(SourceKind::Display),
        "program" => Some(SourceKind::Program),
        "screen" => Some(SourceKind::Screen),
        _ => None,
    }
}

#[derive(Deserialize)]
struct SelectBody {
    kind: String,
    /// Not needed for `kind: "screen"` (v1.10).
    #[serde(default)]
    id: String,
    /// v1.11: the stream the device is about to start (it sizes a new Pyrovision screen
    /// before the stream exists). Read loosely: a bad one is ignored, not a 400.
    #[serde(default)]
    stream: Option<serde_json::Value>,
}

async fn select(
    State(host): State<Host>,
    d: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> ApiResult<Response> {
    let b: SelectBody = parse_body(&body)?;
    // v1.11: taken for sizing now, kept only once the select is accepted
    let staged = b
        .stream
        .as_ref()
        .filter(|v| !v.is_null())
        .and_then(|v| host.stage_intended_stream(&d.0, v));
    // Before any await, or inside the spawned task (which outlives a dropped handler)
    let settle = |host: &Host, ok: bool| host.settle_intended_stream(&d.0, staged.clone(), ok);
    if b.kind == "app" {
        // v1.3. Also in its own task, for the same reason as below. The command of the app
        // never appears here: the TV only ever names the app.
        let id = b.id;
        let device = d.0.clone();
        let h2 = host.clone();
        let st = staged.clone();
        let outcome = tokio::spawn(async move {
            let r = h2.select_app_for(&id, Some(device.clone())).await;
            h2.settle_intended_stream(&device, st, r.is_ok());
            r
        })
        .await
        .map_err(|e| {
            Error::internal(SWITCH_STOPPED).with_detail(format_args!("select task: {e}"))
        })??;
        return Ok(match outcome {
            AppSelect::Selected(source) => Json(json!({ "source": source })).into_response(),
            AppSelect::Launching(launch) => {
                (StatusCode::ACCEPTED, Json(json!({ "launch": launch }))).into_response()
            }
        });
    }
    let kind = match parse_kind(&b.kind) {
        Some(k) => k,
        None => {
            settle(&host, false);
            return Err(Error::bad_request(
                "kind must be \"display\", \"program\", \"app\" or \"screen\"",
            ));
        }
    };
    if kind != SourceKind::Screen && b.id.is_empty() {
        settle(&host, false);
        return Err(Error::bad_request("id is missing"));
    }
    // A display the user hid is, to the devices, one that isn't there
    if kind == SourceKind::Display && host.display_hidden(&b.id) {
        settle(&host, false);
        return Err(Error::not_found(NO_SUCH_MONITOR));
    }
    if kind == SourceKind::Screen {
        // Only a v1.10 client sends it: from now on it gets the screen as itself
        host.mark_knows_screen(&d.0);
    }
    // "Match TV" sizes the Pyrovision screen to this device's stream (v1.7)
    let prefer = host.own_client_uuid(&d.0, Some(addr.ip()));
    let devices = host.streaming_devices();
    // In its own task: if the TV gives up waiting, axum drops this handler, and a select
    // cut off after moving the window would never record it (so never put it back)
    let device = d.0.clone();
    let h2 = host.clone();
    let st = staged.clone();
    let source = tokio::spawn(async move {
        let r = h2
            .select_for_device(SourceRef { kind, id: b.id }, prefer, Some(device.clone()))
            .await;
        h2.settle_intended_stream(&device, st, r.is_ok());
        r
    })
    .await
    .map_err(|e| Error::internal(SWITCH_STOPPED).with_detail(format_args!("select task: {e}")))??;
    // v1.7: how many devices the switch applies to (every streaming device sees it)
    Ok(Json(json!({ "source": source, "devices": devices })).into_response())
}

/// What the link answers for a display that isn't there, or that the user hid: the same
/// words the Host uses when a monitor is missing.
const NO_SUCH_MONITOR: &str = "That monitor isn't available. Pick another, or try again.";

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn rename(
    State(host): State<Host>,
    _d: Device,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let b: NameBody = parse_body(&body)?;
    if host.display_hidden(&id) {
        return Err(Error::not_found(NO_SUCH_MONITOR));
    }
    let d = host.rename_display(&id, &b.name).await?;
    Ok(Json(serde_json::to_value(d).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
struct QuitBody {
    /// v1.7: end every device's stream and the app, not only this device's.
    #[serde(default)]
    all: bool,
}

/// v1.7: with other devices streaming, ends only this device's stream unless `all`;
/// `409 conflict` when the Host can't find a stream of this device's own.
async fn quit(
    State(host): State<Host>,
    d: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    // A v1.6 TV sends no body
    let b: QuitBody = if body.iter().all(u8::is_ascii_whitespace) {
        QuitBody::default()
    } else {
        parse_body(&body)?
    };
    let ended = host.quit_for(&d.0, Some(addr.ip()), b.all).await?;
    Ok(Json(json!({ "ended": ended })))
}

#[derive(Deserialize)]
struct FocusBody {
    window: FocusTarget,
}

/// v1.13: the keyboard to the TV display (`"current"`: the display and the program the Host
/// put there; `"next"`: the next window there), for a device with a stream of its own.
async fn session_focus(
    State(host): State<Host>,
    d: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let v: Value = parse_body(&body)?;
    if !v.is_object() {
        return Err(unreadable("not a JSON object"));
    }
    let b: FocusBody = serde_json::from_value(v).map_err(unreadable)?;
    let focused = host.focus_for(&d.0, Some(addr.ip()), b.window).await?;
    Ok(Json(serde_json::to_value(focused).unwrap_or_default()))
}

#[derive(Deserialize)]
struct PinBody {
    pin: String,
    #[serde(default)]
    name: Option<String>,
}

/// `POST /v1/moonlight/pin`. Engine failures are `502` here: the link is fine, the
/// engine behind it isn't.
async fn moonlight_pin(
    State(host): State<Host>,
    device: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let b: PinBody = match parse_body(&body) {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    match host
        .moonlight_pin(&device.0, Some(addr.ip()), &b.pin, b.name.as_deref())
        .await
    {
        Ok(()) => Json(json!({"paired": true})).into_response(),
        Err(e) if e.code == Code::EngineUnavailable => {
            let mut r = e.into_response();
            *r.status_mut() = StatusCode::BAD_GATEWAY;
            r
        }
        Err(e) => e.into_response(),
    }
}

async fn client_stats(
    State(host): State<Host>,
    device: Device,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let v: Value = parse_body(&body)?;
    if !v.is_object() {
        return Err(unreadable("not a JSON object"));
    }
    let stats: ClientStats = serde_json::from_value(v).map_err(unreadable)?;
    host.record_client_stats(&device.0, stats)?;
    Ok(Json(json!({})))
}

/// v1.8: the device's last "Test my network" result, kept with its pairing.
async fn client_network(
    State(host): State<Host>,
    device: Device,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let v: Value = parse_body(&body)?;
    if !v.is_object() {
        return Err(unreadable("not a JSON object"));
    }
    let test: NetworkTest = serde_json::from_value(v).map_err(unreadable)?;
    host.record_network_test(&device.0, test)?;
    Ok(Json(json!({})))
}

/// v1.10: the device's panel, the stream it chose and its own "PC screen" setting. The host
/// shows it on the device's row; the screen itself follows the launch's `mode=`.
async fn client_display(
    State(host): State<Host>,
    device: Device,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let v: Value = parse_body(&body)?;
    if !v.is_object() {
        return Err(unreadable("not a JSON object"));
    }
    let d: ClientDisplay = serde_json::from_value(v).map_err(unreadable)?;
    host.record_client_display(&device.0, d)?;
    Ok(Json(json!({})))
}

/// v1.12: the device's app version (`versionCode`, `versionName`) and, since v1.19, its `kind`;
/// kept with its pairing;
/// `status.update.tv` then says when a newer TV app is out.
async fn client_app(
    State(host): State<Host>,
    device: Device,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let v: Value = parse_body(&body)?;
    if !v.is_object() {
        return Err(unreadable("not a JSON object"));
    }
    let app: ClientApp = serde_json::from_value(v).map_err(unreadable)?;
    host.record_client_app(&device.0, app)?;
    Ok(Json(json!({})))
}

async fn thumbnail(
    State(host): State<Host>,
    _d: Device,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult<Response> {
    if kind == "app" {
        // v1.3: the app's icon, as it was stored (PNG or JPEG); it changes rarely
        let (img, mime) = host.app_icon(&id).map_err(|e| Error {
            code: Code::NotFound,
            ..e
        })?;
        return Ok((
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "max-age=3600"),
            ],
            img.as_ref().clone(),
        )
            .into_response());
    }
    let kind = parse_kind(&kind)
        .filter(|k| *k != SourceKind::Screen)
        .ok_or_else(|| Error::not_found("Unknown thumbnail kind"))?;
    if kind == SourceKind::Display && host.display_hidden(&id) {
        return Err(Error::not_found(NO_SUCH_MONITOR));
    }
    let img = host.thumbnail(kind, &id).await.map_err(|e| Error {
        code: Code::NotFound,
        ..e
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        img.as_ref().clone(),
    )
        .into_response())
}

async fn events(
    State(host): State<Host>,
    device: Device,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    conn: Option<Extension<LinkConn>>,
    ws: WebSocketUpgrade,
) -> Response {
    let peer = addr.ip();
    let plain = conn.is_none_or(|c| c.tls.is_none());
    // The device only pings on it: a message of a request body's size is plenty
    ws.max_message_size(BODY_LIMIT)
        .max_frame_size(BODY_LIMIT)
        .on_upgrade(move |socket| event_loop(host, device.0, peer, plain, socket))
}

fn event_json(host: &Host, e: &Event, device_id: &str, peer: IpAddr) -> Option<Value> {
    match e {
        Event::Sources => Some(json!({"type": "sources"})),
        Event::Status(s) => Some(json!({
            "type": "status",
            "status": host.status_for_device(s, device_id, Some(peer))
        })),
        Event::SourceChanged { source, live } => {
            let source = if host.knows_screen(device_id) {
                source.clone()
            } else {
                crate::host::legacy_source(source.clone())
            };
            Some(json!({"type": "source_changed", "source": source, "live": live}))
        }
        Event::Launch(l) => Some(json!({
            "type": "launch", "app_id": l.app_id, "state": l.state, "message": l.message
        })),
        Event::Unpaired { device_id: d } if d == device_id => Some(json!({"type": "unpaired"})),
        _ => None,
    }
}

async fn event_loop(
    host: Host,
    device_id: String,
    peer: IpAddr,
    plain: bool,
    mut socket: WebSocket,
) {
    // A TV with the Pyrovision app open: keep the Host polling at the normal rate
    host.link_socket(true);
    let _closed = SocketGuard(host.clone());
    let mut rx = host.subscribe();
    // A plain socket was opened with a token sent in clear; after the device moved to the
    // encrypted link (first_use emits Pairing) that token is retired, and so is the socket
    let moved = || plain && host.link_is_encrypted(&device_id);
    if moved() {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    // Start the client off with the current status.
    let status = host.status_for_device(&host.status().await, &device_id, Some(peer));
    let mut last_status = Some((Instant::now(), status.streaming));
    let initial = json!({"type": "status", "status": status});
    if socket
        .send(Message::Text(initial.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    loop {
        tokio::select! {
            ev = rx.recv() => {
                let ev = match ev {
                    Ok(ev) => ev,
                    // Missed events: have the client refetch.
                    Err(RecvError::Lagged(_)) => Event::Sources,
                    Err(RecvError::Closed) => break,
                };
                if matches!(ev, Event::Pairing | Event::Sources) && moved() {
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
                if let Event::Status(s) = &ev {
                    // At most one status per second, unless streaming started or stopped.
                    if let Some((at, streaming)) = last_status {
                        if streaming == s.streaming && at.elapsed() < Duration::from_millis(950) {
                            continue;
                        }
                    }
                    last_status = Some((Instant::now(), s.streaming));
                }
                let Some(v) = event_json(&host, &ev, &device_id, peer) else { continue };
                let unpaired = v["type"] == "unpaired";
                if socket.send(Message::Text(v.to_string().into())).await.is_err() {
                    break;
                }
                if unpaired {
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
                if !host.is_paired(&device_id) || moved() {
                    break;
                }
            }
        }
    }
}

/// Counts the socket as closed however the event loop ends.
struct SocketGuard(Host);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        self.0.link_socket(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_peer_a_minute() {
        let mut log = NotReadyLog::default();
        let a = Some(IpAddr::from([192, 0, 2, 7]));
        let b = Some(IpAddr::from([192, 0, 2, 8]));
        let t = Instant::now();
        assert!(not_ready_worth_logging(&mut log, a, t));
        assert!(!not_ready_worth_logging(
            &mut log,
            a,
            t + Duration::from_secs(30)
        ));
        assert!(not_ready_worth_logging(
            &mut log,
            b,
            t + Duration::from_secs(30)
        ));
        assert!(not_ready_worth_logging(
            &mut log,
            a,
            t + Duration::from_secs(61)
        ));
    }

    #[test]
    fn not_ready_lines_are_capped_in_all() {
        let mut log = NotReadyLog::default();
        let t = Instant::now();
        let logged = (0..50u8)
            .filter(|i| not_ready_worth_logging(&mut log, Some(IpAddr::from([10, 0, 0, *i])), t))
            .count();
        assert_eq!(logged, NOT_READY_LINES_MAX);
        // A new minute: new lines
        let later = t + Duration::from_secs(61);
        assert!(not_ready_worth_logging(
            &mut log,
            Some(IpAddr::from([10, 0, 0, 1])),
            later
        ));
        // The peer map never grows past its cap
        let mut log = NotReadyLog::default();
        for i in 0..1000u32 {
            let ip = Some(IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + i)));
            log.lines = 0; // only the map's cap here
            not_ready_worth_logging(&mut log, ip, t);
        }
        assert_eq!(log.peers.len(), NOT_READY_PEERS_MAX);
    }

    #[test]
    fn a_parser_message_loses_the_values_it_quotes() {
        assert_eq!(
            without_quoted(r#"invalid type: string "tok-123", expected f64 at line 1 column 25"#),
            r#"invalid type: string "…", expected f64 at line 1 column 25"#
        );
        assert_eq!(
            without_quoted("missing field `kind` at line 1 column 2"),
            "missing field `kind` at line 1 column 2"
        );
        let e: serde_json::Error =
            serde_json::from_str::<f64>(r#""secret-made-up-9""#).unwrap_err();
        assert!(!unreadable(e).full().contains("secret-made-up-9"));
    }

    #[test]
    fn details_that_differ_every_time_log_three_a_minute() {
        let mut seen = None;
        let t0 = Instant::now();
        let w0 = 1_800_000_000;
        // As serde's position does with different padding
        let logged = (0..100)
            .filter(|i| {
                let d = format!("at line 1 column {i}");
                worth_logging(&mut seen, UNREADABLE, &d, t0, w0).log
            })
            .count();
        assert_eq!(logged, DETAIL_LOG_MAX);
        // The same detail again, and another sentence, in the same minute
        assert!(!worth_logging(&mut seen, UNREADABLE, "at line 1 column 0", t0, w0).log);
        assert!(worth_logging(&mut seen, SWITCH_STOPPED, "x", t0, w0).log);
        // A new minute starts over, and the closed one says what it left out (97 + 1) and
        // which minute that was
        let later = t0 + DETAIL_LOG_EVERY;
        assert_eq!(
            worth_logging(&mut seen, UNREADABLE, "at line 1 column 0", later, w0 + 60),
            Verdict {
                log: true,
                closed: vec![Closed {
                    sentence: UNREADABLE.to_string(),
                    suppressed: 98,
                    from_unix: w0
                }]
            }
        );
    }

    #[test]
    fn a_window_reports_what_it_left_out_once_on_any_later_call() {
        let mut seen = None;
        let t0 = Instant::now();
        let w0 = 1_800_000_000;
        for i in 0..5 {
            worth_logging(&mut seen, UNREADABLE, &i.to_string(), t0, w0);
        }
        // Nothing left out: no line when the window closes
        worth_logging(&mut seen, SWITCH_STOPPED, "x", t0, w0);
        // Another sentence closes it, once, however much later: the line names the minute
        let later = t0 + DETAIL_LOG_EVERY * 30;
        let v = worth_logging(&mut seen, SWITCH_STOPPED, "y", later, w0 + 1800);
        assert_eq!(
            v.closed,
            vec![Closed {
                sentence: UNREADABLE.to_string(),
                suppressed: 2,
                from_unix: w0
            }]
        );
        assert!(v.log);
        assert!(worth_logging(&mut seen, UNREADABLE, "0", later, w0 + 1800)
            .closed
            .is_empty());
    }

    #[test]
    fn a_made_up_name_with_backticks_is_masked_whole() {
        // Made-up values, never a real secret. serde doesn't escape the name
        let cases = [
            "unknown field `a`SECRET-TOKEN-77`, expected `kind` at line 1 column 25",
            "unknown field `x`y`SECRET-TOKEN-77``, expected `kind` at line 1 column 25",
            "unknown field `SECRET-TOKEN-77`, expected `a`, there are no `, expected `kind` at line 1 column 9",
            "unknown variant `SECRET-TOKEN-77`, expected `x`, expected one of `app`, `screen` at line 1 column 9",
            "unknown field `a`SECRET-TOKEN-77`, there are no fields at line 1 column 9",
        ];
        for c in cases {
            let m = without_quoted(c);
            assert!(!m.contains("SECRET-TOKEN-77"), "{m}");
            assert!(m.contains("`…`"), "{m}");
        }
        assert_eq!(
            without_quoted(cases[0]),
            "unknown field `…`, expected `kind` at line 1 column 25"
        );
        assert_eq!(
            without_quoted(cases[3]),
            "unknown variant `…`, expected one of `app`, `screen` at line 1 column 9"
        );
        assert_eq!(
            without_quoted(cases[4]),
            "unknown field `…`, there are no fields at line 1 column 9"
        );
        // From the parser itself
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Body {
            kind: String,
        }
        for body in [
            r#"{"a`SECRET-TOKEN-77": 1}"#,
            r#"{"`, expected `SECRET-TOKEN-77`": 1}"#,
            r#"{"``SECRET-TOKEN-77``, there are no ": 1}"#,
        ] {
            let e = serde_json::from_str::<Body>(body).unwrap_err();
            let full = unreadable(e).full();
            assert!(!full.contains("SECRET-TOKEN-77"), "{full}");
            assert!(
                full.contains("unknown field `…`, expected `kind`"),
                "{full}"
            );
        }
    }

    #[test]
    fn escaped_quotes_and_quoted_numbers_are_masked_too() {
        // Made-up values, never a real secret
        assert_eq!(
            without_quoted(
                r#"invalid type: string "fake\"pw\"-42", expected u32 at line 1 column 9"#
            ),
            r#"invalid type: string "…", expected u32 at line 1 column 9"#
        );
        assert_eq!(
            without_quoted("invalid type: integer `424242`, expected a string"),
            "invalid type: integer `…`, expected a string"
        );
        assert_eq!(
            without_quoted("invalid type: floating point `4.2`, expected a string"),
            "invalid type: floating point `…`, expected a string"
        );
        assert_eq!(
            without_quoted("invalid type: boolean `true`, expected a string"),
            "invalid type: boolean `…`, expected a string"
        );
        // The name the body made up goes, the ones the type expects stay
        assert_eq!(
            without_quoted("unknown field `kind`, expected `id`"),
            "unknown field `…`, expected `id`"
        );
        assert_eq!(
            without_quoted("unknown variant `tok-9`, expected `app` or `screen`"),
            "unknown variant `…`, expected `app` or `screen`"
        );
        // From the parser, for a type with an enum and one that denies unknown fields
        #[derive(Debug, Deserialize)]
        #[serde(rename_all = "lowercase")]
        #[allow(dead_code)]
        enum Kind {
            App,
            Screen,
        }
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Body {
            kind: Kind,
        }
        let e = serde_json::from_str::<Body>(r#"{"kind": "made-up-variant-55"}"#).unwrap_err();
        let full = unreadable(e).full();
        assert!(full.contains("unknown variant `…`"), "{full}");
        assert!(!full.contains("made-up-variant-55"), "{full}");
        let e = serde_json::from_str::<Body>(r#"{"made-up-field-66": 1}"#).unwrap_err();
        let full = unreadable(e).full();
        assert!(full.contains("unknown field `…`"), "{full}");
        assert!(!full.contains("made-up-field-66"), "{full}");
        // The parser itself, on a body with an escaped quote and a number in a string field
        let e = serde_json::from_str::<String>("424242").unwrap_err();
        assert!(!unreadable(e).full().contains("424242"));
        let e = serde_json::from_str::<u32>(r#""fake\"value-77""#).unwrap_err();
        assert!(!unreadable(e).full().contains("value-77"));
    }
}
