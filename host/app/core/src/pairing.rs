//! Pairing requests from TVs (link API "Pairing"). The TV asks, the desktop shows a
//! 4-digit code, the user approves it, the TV collects its token once. Since v1.4 the
//! request may carry the TV's Moonlight client certificate and the approval the engine's
//! identity (one pairing: approving the TV in the Host registers its Moonlight certificate
//! with the engine).

use crate::engine::EngineIdentity;
use crate::error::{Error, Result};
use crate::util::hex;
use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const PAIR_TTL: Duration = Duration::from_secs(300);
pub const MAX_PENDING: usize = 5;
/// How long a pairing v2 request waits for the TV's nonce. A TV sends it at once; until then
/// the request is hidden, so it is held apart from [`MAX_PENDING`] and dropped soon (T4 review I1).
pub const NONCE_DEADLINE: Duration = Duration::from_secs(30);
/// Most pairing v2 requests waiting for their nonce at once; one more evicts the oldest.
pub const MAX_UNREVEALED: usize = 8;
/// Largest Moonlight client certificate accepted with a request (PEM, about 1 KiB).
pub const MAX_CERT_BYTES: usize = 16 * 1024;
/// How long a finished request (denied, expired) still answers polls.
const LINGER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
enum State {
    Pending,
    Approved {
        token: String,
        engine: Option<EngineIdentity>,
    },
    Denied,
}

/// What a pairing v2 request holds (design link-encryption.md §5). `s` is taken when the
/// request comes; once the Host has another key, [`Pairing::drop_other_keys`] drops the request.
#[derive(Debug, Clone, PartialEq)]
struct V2 {
    s: [u8; 32],
    cert_c: [u8; 32],
    nh: [u8; 32],
    /// The TV's nonce, once revealed: only then is the request listed.
    nt: Option<[u8; 32]>,
}

#[derive(Debug, Clone)]
struct Request {
    device_id: String,
    device_name: String,
    /// The TV's Moonlight client certificate (PEM), v1.4.
    moonlight_cert: Option<String>,
    /// Empty for a v2 request until the reveal.
    code: String,
    v2: Option<V2>,
    /// The address the request came from (the link), for the one-per-address pending cap.
    source: Option<std::net::IpAddr>,
    created: Instant,
    state: State,
    /// Its expiry is in the log already (logged once, when the TV first polls after it).
    expiry_logged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum PollStatus {
    Pending,
    /// `engine` (v1.4) is null unless the Host registered the TV's certificate with the
    /// engine; the TV then pairs the stream with the PIN relay.
    Approved {
        token: String,
        engine: Option<EngineIdentity>,
    },
    Denied,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingRequest {
    pub request_id: String,
    pub device_id: String,
    pub device_name: String,
    pub code: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewRequest {
    pub request_id: String,
    pub code: String,
    pub expires_in: u64,
}

/// A pairing v2 answer: a commit to the Host's nonce instead of a code.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewRequestV2 {
    pub request_id: String,
    pub pair: u8,
    pub commit: String,
    pub expires_in: u64,
}

/// A request still waiting for the user, as the approval needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Approving {
    pub device_id: String,
    pub device_name: String,
    pub moonlight_cert: Option<String>,
    /// Pairing v2: the SHA-256 of the TLS client certificate the request came with.
    pub tls_cert_sha256: Option<[u8; 32]>,
}

/// The result of an approval, for the caller to store.
#[derive(Debug, Clone, PartialEq)]
pub struct Approved {
    pub device_id: String,
    pub device_name: String,
    pub token: String,
    /// The address the request came from, when known.
    pub source: Option<std::net::IpAddr>,
    /// Pairing v2: the hash of the Host key the TV pinned.
    pub link_spki: Option<[u8; 32]>,
}

pub struct Pairing {
    requests: HashMap<String, Request>,
    ttl: Duration,
    nonce_deadline: Duration,
}

impl Default for Pairing {
    fn default() -> Self {
        Self::new(PAIR_TTL)
    }
}

pub fn new_token() -> String {
    hex(&rand::random::<[u8; 32]>())
}

/// Pairing v2's reveal budget: at most this many Host nonces in any [`REVEAL_WINDOW`], all
/// addresses and certificates together. Each reveal gives a relay one 1-in-10,000 try.
pub const REVEALS_MAX: usize = 3;
pub const REVEAL_WINDOW: Duration = Duration::from_secs(600);

const COMMIT_LABEL: &[u8] = b"pyrovision pair commit v1";
const CODE_LABEL: &[u8] = b"pyrovision pair code v1";
const PROOF_LABEL: &[u8] = b"pyrovision link proof v1";

/// SHA-256("pyrovision pair commit v1" || S || cert_c || nh).
pub fn pair_commit(s: &[u8; 32], cert_c: &[u8; 32], nh: &[u8; 32]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut d = Sha256::new();
    for part in [COMMIT_LABEL, s, cert_c, nh] {
        d.update(part);
    }
    d.finalize().into()
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    let mut ctx = ring::hmac::Context::with_key(&key);
    for p in parts {
        ctx.update(p);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(ctx.sign().as_ref());
    out
}

/// The 4-digit code: the first 4 bytes of HMAC-SHA256(key nt || nh, "pyrovision pair code v1"
/// || S || cert_c), big-endian, mod 10000, with leading zeros.
pub fn pair_code(s: &[u8; 32], cert_c: &[u8; 32], nt: &[u8; 32], nh: &[u8; 32]) -> String {
    let mut key = [0u8; 64];
    key[..32].copy_from_slice(nt);
    key[32..].copy_from_slice(nh);
    let mac = hmac_sha256(&key, &[CODE_LABEL, s, cert_c]);
    let n = u32::from_be_bytes([mac[0], mac[1], mac[2], mac[3]]);
    format!("{:04}", n % 10_000)
}

/// The move-over proof (design §6): HMAC-SHA256(key `token_sha256` as raw bytes, "pyrovision
/// link proof v1" || S || cert_c || nonce).
pub fn link_proof(
    token_sha256: &[u8; 32],
    s: &[u8; 32],
    cert_c: &[u8; 32],
    nonce: &[u8; 32],
) -> [u8; 32] {
    hmac_sha256(token_sha256, &[PROOF_LABEL, s, cert_c, nonce])
}

/// A 32-byte value as the link writes it: exactly 64 lowercase hex characters.
pub fn parse_hex32(s: &str) -> Option<[u8; 32]> {
    let b = s.as_bytes();
    if b.len() != 64
        || !b
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
    {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The Host reveals at most [`REVEALS_MAX`] nonces in any `window`.
#[derive(Debug)]
pub struct RevealBudget {
    window: Duration,
    seen: std::collections::VecDeque<Instant>,
}

impl RevealBudget {
    pub fn new(window: Duration) -> Self {
        RevealBudget {
            window,
            seen: Default::default(),
        }
    }

    /// Whether a reveal may happen now (and count it if so).
    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .seen
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
        {
            self.seen.pop_front();
        }
        if self.seen.len() >= REVEALS_MAX {
            return false;
        }
        self.seen.push_back(now);
        true
    }
}

impl Default for RevealBudget {
    fn default() -> Self {
        Self::new(REVEAL_WINDOW)
    }
}

/// The SHA-256 of a PEM certificate's DER bytes, as 64 lower-case hex characters: the value
/// the engine lists as `client_cert_sha256` for a waiting Moonlight client (patch 0260).
/// `None` unless `pem` holds exactly one `CERTIFICATE` block with a standard base64 body.
/// Line breaks (LF or CRLF) and blanks are ignored, so the TV's PEM text matches the engine's.
pub fn cert_sha256(pem: &str) -> Option<String> {
    use base64::Engine as _;
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let body = pem.trim().strip_prefix(BEGIN)?.strip_suffix(END)?;
    // A second block leaves its markers in the body; base64 has no '-'
    if body.contains('-') {
        return None;
    }
    let body: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .ok()
        .filter(|d| !d.is_empty())?;
    Some(crate::util::sha256_hex(&der))
}

impl Pairing {
    pub fn new(ttl: Duration) -> Self {
        Pairing {
            requests: HashMap::new(),
            ttl,
            nonce_deadline: NONCE_DEADLINE.min(ttl),
        }
    }

    /// [`NONCE_DEADLINE`] replaced (tests).
    pub fn with_nonce_deadline(mut self, d: Duration) -> Self {
        self.nonce_deadline = d.min(self.ttl);
        self
    }

    fn expired(&self, r: &Request, now: Instant) -> bool {
        now.duration_since(r.created) >= self.ttl
    }

    fn gc(&mut self, now: Instant) {
        let (ttl, deadline) = (self.ttl, self.nonce_deadline);
        self.requests.retain(|_, r| {
            let age = now.duration_since(r.created);
            if unrevealed(r) {
                age < deadline
            } else {
                age < ttl + LINGER
            }
        });
    }

    /// Forget the v2 requests still waiting under another Host key than `s`: their TVs pinned a
    /// key that is gone. Plain requests stay.
    pub fn drop_other_keys(&mut self, s: &[u8; 32]) {
        self.requests
            .retain(|_, r| r.state != State::Pending || r.v2.as_ref().is_none_or(|v| v.s == *s));
    }

    pub fn request(
        &mut self,
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<NewRequest> {
        self.request_from(None, device_id, device_name, moonlight_cert)
    }

    /// A request from `source` (the link's peer address). One address holds at most one
    /// pending request: a new one replaces it, so one address can't fill [`MAX_PENDING`] with
    /// rotating device ids and keep real TVs out (review 3 M-A).
    pub fn request_from(
        &mut self,
        source: Option<std::net::IpAddr>,
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<NewRequest> {
        let (request_id, code) = self.add(source, device_id, device_name, moonlight_cert, None)?;
        Ok(NewRequest {
            request_id,
            code,
            expires_in: self.ttl.as_secs(),
        })
    }

    /// A pairing v2 request over TLS: `s` is the Host's key hash, `cert_c` the hash of the
    /// client certificate of the handshake. The Host commits to its nonce now and reveals it
    /// with [`Self::nonce`]; the request is listed only after that. The same limits as
    /// [`Self::request_from`].
    pub fn request_v2(
        &mut self,
        source: Option<std::net::IpAddr>,
        s: [u8; 32],
        cert_c: [u8; 32],
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
    ) -> Result<NewRequestV2> {
        let nh = rand::random::<[u8; 32]>();
        let v2 = V2 {
            s,
            cert_c,
            nh,
            nt: None,
        };
        let (request_id, _) = self.add(source, device_id, device_name, moonlight_cert, Some(v2))?;
        Ok(NewRequestV2 {
            request_id,
            pair: 2,
            commit: hex(&pair_commit(&s, &cert_c, &nh)),
            expires_in: self.ttl.as_secs(),
        })
    }

    /// The TV's nonce `nt` for v2 request `request_id`, sent with client certificate `cert_c`:
    /// the Host's nonce, and the device name when this was the reveal (the request is now
    /// listed with its code). A repeat with the same `nt` gets the same answer and costs
    /// nothing; another certificate or an unknown id is `404`; another `nt` after the reveal,
    /// a request no longer pending, or a spent `budget` is `409`.
    pub fn nonce(
        &mut self,
        request_id: &str,
        cert_c: [u8; 32],
        nt: [u8; 32],
        budget: &mut RevealBudget,
    ) -> Result<([u8; 32], Option<String>)> {
        let now = Instant::now();
        self.gc(now);
        let ttl = self.ttl;
        let r = self
            .requests
            .get_mut(request_id)
            .filter(|r| r.v2.as_ref().is_some_and(|v| v.cert_c == cert_c))
            .ok_or_else(|| Error::not_found("Unknown pairing request"))?;
        if r.state != State::Pending || now.duration_since(r.created) >= ttl {
            return Err(Error::conflict("Request is no longer pending"));
        }
        let v = r.v2.as_ref().expect("filtered on v2");
        match v.nt {
            Some(seen) if seen == nt => return Ok((v.nh, None)),
            Some(_) => return Err(Error::conflict("This request has its nonce already")),
            None => {}
        }
        // Listed now: it replaces the listed requests of its TV and its address, as a v1
        // request does, and needs room among them. Both before the budget, so a full list
        // spends no reveal
        let (device_id, source) = (r.device_id.clone(), r.source);
        let others = |o: &Request| replaced_by(o, &device_id, source);
        if self.listed_pending(now, others) >= MAX_PENDING {
            return Err(Error::conflict("Too many pending pairing requests"));
        }
        if !budget.allow(now) {
            return Err(Error::conflict(
                "Too many pairing attempts. Wait a few minutes.",
            ));
        }
        self.requests.retain(|id, o| {
            id == request_id || !(o.state == State::Pending && listed(o) && others(o))
        });
        let r = self
            .requests
            .get_mut(request_id)
            .expect("kept by the retain");
        let v = r.v2.as_mut().expect("filtered on v2");
        v.nt = Some(nt);
        r.code = pair_code(&v.s, &v.cert_c, &nt, &v.nh);
        Ok((v.nh, Some(r.device_name.clone())))
    }

    /// Listed pending requests not yet expired, leaving out those `skip` picks.
    fn listed_pending(&self, now: Instant, skip: impl Fn(&Request) -> bool) -> usize {
        self.requests
            .values()
            .filter(|r| r.state == State::Pending && listed(r) && !self.expired(r, now) && !skip(r))
            .count()
    }

    fn add(
        &mut self,
        source: Option<std::net::IpAddr>,
        device_id: &str,
        device_name: &str,
        moonlight_cert: Option<&str>,
        v2: Option<V2>,
    ) -> Result<(String, String)> {
        let device_id = device_id.trim();
        if device_id.is_empty() || device_id.len() > 128 {
            return Err(Error::bad_request("device_id must be 1-128 characters"));
        }
        if device_name.trim().is_empty() {
            return Err(Error::bad_request("device_name must be 1-64 characters"));
        }
        // Both reach host.log and the window: a line break or another control character could
        // forge log lines (review 2 L2), and bidi controls, format characters or line/paragraph
        // separators could reorder or hide what the window and the log show (review 3 L-D).
        // The id (the app's own) is refused; the name (the TV's, which its user may have
        // typed, with an emoji's joiner or a Persian name's non-joiner) loses them instead,
        // and one left empty is the default name: a pairing never fails for it
        if device_id.chars().any(unsafe_char) {
            return Err(Error::bad_request(
                "device_id must not hold control characters",
            ));
        }
        let cleaned = safe_text(device_name);
        let device_name = if cleaned.is_empty() {
            DEFAULT_DEVICE_NAME
        } else {
            cleaned.as_str()
        };
        if device_name.chars().count() > 64 {
            return Err(Error::bad_request("device_name must be 1-64 characters"));
        }
        // The engine checks the certificate itself; this only bounds what is kept.
        let moonlight_cert = moonlight_cert.map(str::trim).filter(|c| !c.is_empty());
        if let Some(cert) = moonlight_cert {
            if cert.len() > MAX_CERT_BYTES || !cert.starts_with("-----BEGIN CERTIFICATE-----") {
                return Err(Error::bad_request(
                    "moonlight_cert must be one PEM certificate of at most 16 KiB",
                ));
            }
        }
        let now = Instant::now();
        self.gc(now);
        if let Some(v) = &v2 {
            // Hidden until its nonce comes, so it displaces nothing listed (T4 review I1): only
            // a request of its own address or its own TV still waiting for the nonce. Its
            // reveal replaces the listed ones as a v1 request does.
            self.requests.retain(|_, r| {
                !(unrevealed(r)
                    && ((source.is_some() && r.source == source)
                        || (r.device_id == device_id
                            && r.v2.as_ref().is_some_and(|w| w.cert_c == v.cert_c))))
            });
            // Its own TV's listed request makes room at the reveal
            if self.listed_pending(now, |r| replaced_by(r, device_id, source)) >= MAX_PENDING {
                return Err(Error::conflict("Too many pending pairing requests"));
            }
            // A full set pushes out its oldest, not the newcomer: a flood from many addresses
            // can't keep a real TV out, whose nonce follows within a second
            let waiting: Vec<(&String, &Request)> = self
                .requests
                .iter()
                .filter(|(_, r)| unrevealed(r))
                .collect();
            if waiting.len() >= MAX_UNREVEALED {
                if let Some(oldest) = waiting
                    .iter()
                    .min_by_key(|(_, r)| r.created)
                    .map(|(id, _)| (*id).clone())
                {
                    self.requests.remove(&oldest);
                }
            }
        } else {
            // A TV that asks again replaces its own pending request, and so does any other
            // request from the same address.
            self.requests
                .retain(|_, r| !(r.state == State::Pending && replaced_by(r, device_id, source)));
            if self.listed_pending(now, |_| false) >= MAX_PENDING {
                return Err(Error::conflict("Too many pending pairing requests"));
            }
        }
        let request_id = hex(&rand::random::<[u8; 16]>());
        // Unique among the pending ones: `pyrovision-headless pair approve <code>` names a
        // request by its code alone
        let taken: Vec<&str> = self
            .requests
            .values()
            .filter(|r| r.state == State::Pending && !self.expired(r, now))
            .map(|r| r.code.as_str())
            .collect();
        // A v2 request's code comes from both nonces, so it can't be kept unique
        let code = if v2.is_some() {
            String::new()
        } else {
            fresh_code(&taken, draw_code)
        };
        self.requests.insert(
            request_id.clone(),
            Request {
                device_id: device_id.into(),
                device_name: device_name.into(),
                moonlight_cert: moonlight_cert.map(String::from),
                code: code.clone(),
                v2,
                source,
                created: now,
                state: State::Pending,
                expiry_logged: false,
            },
        );
        Ok((request_id, code))
    }

    /// What the TV sees when it polls. An approved token is handed out once.
    pub fn poll(&mut self, request_id: &str) -> Result<PollStatus> {
        self.poll_from(None, request_id)
    }

    /// [`Self::poll`] from the link's peer `source`. A request made from an address answers
    /// only that address: any other gets the same `404` as an unknown id, and the request
    /// stays as it is (an approval is still there for its own TV). A request made without an
    /// address (in-process callers) answers any poll.
    pub fn poll_from(
        &mut self,
        source: Option<std::net::IpAddr>,
        request_id: &str,
    ) -> Result<PollStatus> {
        self.poll_with(source, None, request_id)
    }

    /// [`Self::poll_from`] with the TLS client certificate's hash `cert_c`, if any. A v2
    /// request answers only its own certificate, from any address; a v1 request answers
    /// only its address.
    pub fn poll_with(
        &mut self,
        source: Option<std::net::IpAddr>,
        cert_c: Option<[u8; 32]>,
        request_id: &str,
    ) -> Result<PollStatus> {
        let now = Instant::now();
        self.gc(now);
        let r = self
            .requests
            .get(request_id)
            .filter(|r| match &r.v2 {
                Some(v) => cert_c == Some(v.cert_c),
                None => same_source(r.source, source),
            })
            .ok_or_else(|| Error::not_found("Unknown pairing request"))?;
        let status = match &r.state {
            State::Approved { token, engine } => PollStatus::Approved {
                token: token.clone(),
                engine: engine.clone(),
            },
            State::Denied => PollStatus::Denied,
            State::Pending if self.expired(r, now) => PollStatus::Expired,
            State::Pending => PollStatus::Pending,
        };
        if matches!(status, PollStatus::Approved { .. }) {
            self.requests.remove(request_id);
        }
        Ok(status)
    }

    /// The request the user is about to approve, if it can still be approved.
    pub fn approving(&self, request_id: &str) -> Result<Approving> {
        let r = self.approvable(request_id)?;
        Ok(Approving {
            device_id: r.device_id.clone(),
            device_name: r.device_name.clone(),
            moonlight_cert: r.moonlight_cert.clone(),
            tls_cert_sha256: r.v2.as_ref().map(|v| v.cert_c),
        })
    }

    fn approvable(&self, request_id: &str) -> Result<&Request> {
        let r = self
            .requests
            .get(request_id)
            .filter(|r| listed(r))
            .ok_or_else(|| Error::not_found("Unknown pairing request"))?;
        if r.state != State::Pending {
            return Err(Error::conflict("Request is no longer pending"));
        }
        if self.expired(r, Instant::now()) {
            return Err(Error::conflict("Request expired"));
        }
        Ok(r)
    }

    /// Approve a pending request; `engine` is handed to the TV with its token.
    pub fn approve(
        &mut self,
        request_id: &str,
        engine: Option<EngineIdentity>,
    ) -> Result<Approved> {
        self.approvable(request_id)?;
        let r = self
            .requests
            .get_mut(request_id)
            .ok_or_else(|| Error::not_found("Unknown pairing request"))?;
        let token = new_token();
        r.state = State::Approved {
            token: token.clone(),
            engine,
        };
        Ok(Approved {
            device_id: r.device_id.clone(),
            device_name: r.device_name.clone(),
            token,
            source: r.source.map(|ip| ip.to_canonical()),
            link_spki: r.v2.as_ref().map(|v| v.s),
        })
    }

    /// Take an approval back (its device couldn't be saved): pending again, its token
    /// never handed out.
    pub fn unapprove(&mut self, request_id: &str) {
        if let Some(r) = self.requests.get_mut(request_id) {
            if matches!(r.state, State::Approved { .. }) {
                r.state = State::Pending;
            }
        }
    }

    /// The device name of a request, for the log.
    pub fn device_name(&self, request_id: &str) -> Option<String> {
        self.requests.get(request_id).map(|r| r.device_name.clone())
    }

    /// The device name of a pending request the first time it is seen expired (the TV polls
    /// after its 5 minutes): the log says so once.
    pub fn note_expired(&mut self, request_id: &str) -> Option<String> {
        let now = Instant::now();
        let ttl = self.ttl;
        let r = self.requests.get_mut(request_id)?;
        if r.state == State::Pending
            && listed(r)
            && now.duration_since(r.created) >= ttl
            && !r.expiry_logged
        {
            r.expiry_logged = true;
            return Some(r.device_name.clone());
        }
        None
    }

    /// The device names of pending requests now expired that no log line named yet, each
    /// once (with [`Self::note_expired`]): the Host notes an expiry itself, since a TV that
    /// counted the 5 minutes down may never poll again (VM 0021 #9).
    pub fn take_newly_expired(&mut self) -> Vec<String> {
        let now = Instant::now();
        let ttl = self.ttl;
        let mut names: Vec<(Instant, String)> = self
            .requests
            .values_mut()
            .filter(|r| {
                r.state == State::Pending
                    && listed(r)
                    && now.duration_since(r.created) >= ttl
                    && !r.expiry_logged
            })
            .map(|r| {
                r.expiry_logged = true;
                (r.created, r.device_name.clone())
            })
            .collect();
        names.sort();
        names.into_iter().map(|(_, name)| name).collect()
    }

    pub fn deny(&mut self, request_id: &str) -> Result<()> {
        let r = self
            .requests
            .get_mut(request_id)
            .filter(|r| listed(r))
            .ok_or_else(|| Error::not_found("Unknown pairing request"))?;
        if r.state == State::Pending {
            r.state = State::Denied;
        }
        Ok(())
    }

    /// Requests waiting for the user, oldest first.
    pub fn pending(&self) -> Vec<PendingRequest> {
        let now = Instant::now();
        let mut v: Vec<(&String, &Request)> = self
            .requests
            .iter()
            .filter(|(_, r)| r.state == State::Pending && listed(r) && !self.expired(r, now))
            .collect();
        v.sort_by_key(|(_, r)| r.created);
        v.into_iter()
            .map(|(id, r)| PendingRequest {
                request_id: id.clone(),
                device_id: r.device_id.clone(),
                device_name: r.device_name.clone(),
                code: r.code.clone(),
                expires_in: self
                    .ttl
                    .saturating_sub(now.duration_since(r.created))
                    .as_secs(),
            })
            .collect()
    }
}

/// How often a TV's pairing requests reach host.log: the request endpoint is open to the LAN, so
/// at most one line a minute per device_id and [`REQUEST_LINES_MAX`] a minute in all (as link.rs
/// `log_not_ready`). Approvals, denials and expiries are once per request and always logged.
pub const REQUEST_LOG_EVERY: Duration = Duration::from_secs(60);
pub const REQUEST_LINES_MAX: usize = 10;

#[derive(Debug, Default)]
pub struct RequestLog {
    devices: HashMap<String, Instant>,
    window: Vec<Instant>,
}

impl RequestLog {
    /// Whether a request from this device may be logged now (and record it if so).
    pub fn allow(&mut self, device_id: &str, now: Instant) -> bool {
        self.devices
            .retain(|_, t| now.duration_since(*t) < REQUEST_LOG_EVERY);
        self.window
            .retain(|t| now.duration_since(*t) < REQUEST_LOG_EVERY);
        if self.devices.contains_key(device_id) || self.window.len() >= REQUEST_LINES_MAX {
            return false;
        }
        self.devices.insert(device_id.to_string(), now);
        self.window.push(now);
        true
    }
}

/// Whether the user may see a request: a v2 one only once the TV's nonce came, since its code
/// depends on it.
fn listed(r: &Request) -> bool {
    r.v2.as_ref().is_none_or(|v| v.nt.is_some())
}

/// A v2 request still waiting for the TV's nonce.
fn unrevealed(r: &Request) -> bool {
    r.state == State::Pending && !listed(r)
}

/// Whether a new or newly listed request of `device_id` from `source` replaces `r`: one
/// request per TV, and one per address.
fn replaced_by(r: &Request, device_id: &str, source: Option<std::net::IpAddr>) -> bool {
    r.device_id == device_id || (source.is_some() && r.source == source)
}

/// Whether a poll from `poll` may see a request made from `made`: always for a request made
/// without an address, else only from the same address (an IPv4-mapped IPv6 address counts
/// as its IPv4 one).
fn same_source(made: Option<std::net::IpAddr>, poll: Option<std::net::IpAddr>) -> bool {
    match (made, poll) {
        (None, _) => true,
        (Some(m), Some(p)) => m.to_canonical() == p.to_canonical(),
        (Some(_), None) => false,
    }
}

/// Characters refused in a device's id and name: control characters, and every format
/// character (Unicode's Cf: the bidi marks, embeddings, overrides and isolates, the Arabic
/// letter mark U+061C, the zero-width space, joiners and no-break space U+200B-200D, U+2060,
/// U+FEFF, ...), and the line and paragraph separators (U+2028, U+2029). Also refused in, or
/// taken out of, other text a device sends that the window or the log shows (a display's
/// name, the name with a PIN). The joiners and direction marks count too: in a device's
/// plain text they only hide or reorder what the window and the log show.
pub(crate) fn unsafe_char(c: char) -> bool {
    c.is_control() || is_format_char(c) || matches!(c, '\u{200c}'..='\u{200f}')
}

/// `s` without the [`unsafe_char`] characters, trimmed.
pub(crate) fn safe_text(s: &str) -> String {
    s.chars()
        .filter(|c| !unsafe_char(*c))
        .collect::<String>()
        .trim()
        .to_string()
}

/// A device's name when the one it sent has nothing left once cleaned ([`safe_text`]).
pub const DEFAULT_DEVICE_NAME: &str = "Pyrovision TV";

/// Unicode's format characters (Cf) and line separators: invisible, and some reorder the text
/// around them. Rust's `char` only knows the control characters. Not the joiners and direction
/// marks (U+200C-200F), which a Moonlight client's name keeps (Persian, Indic and emoji names
/// need them); [`unsafe_char`] adds them.
pub(crate) fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}'
        | '\u{8e2}' | '\u{180e}' | '\u{200b}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}'
        | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// The least time between two raises of the window, whoever asks (review 2 H1).
pub const RAISE_EVERY: Duration = Duration::from_secs(30);
/// How long a device's request that brought the window up keeps that device from bringing it up
/// again while it stays pending (review 3 M-B: a TV whose user asks again a minute later raises
/// again; the 30 s cap and the one-per-address pending cap bound abuse).
pub const REASK_RAISE_AFTER: Duration = Duration::from_secs(60);

/// Whether a pairing request brings the window up (or, with the window closed, the notification and
/// the tray's cue). The request endpoint is open to the LAN, and a TV that asks again replaces its
/// request with a new id (review 2 H1). A request brings it up once, whatever events follow. A new
/// request from a device whose earlier one did waits [`REASK_RAISE_AFTER`], and whoever asks, at
/// most once per [`RAISE_EVERY`]; [`RaiseGate::retry_at`] says when a held-back request is due.
/// The list and the tray's tooltip still follow every request.
#[derive(Debug, Default)]
pub struct RaiseGate {
    /// Requests that brought the window up: never again, whatever events come (review 4 M1).
    raised_requests: std::collections::HashSet<String>,
    /// Devices whose request brought it up, and when: a NEW request from one of them waits
    /// [`REASK_RAISE_AFTER`] while the device stays pending.
    raised_devices: HashMap<String, Instant>,
    last: Option<Instant>,
    retry: Option<Instant>,
}

impl RaiseGate {
    /// Whether to bring the window up for `pending` now (and record it if so). Called on every
    /// pairing event, which also fires for approvals, expiries, display changes and the like:
    /// only a request that hasn't raised it yet can.
    pub fn update(&mut self, pending: &[PendingRequest], now: Instant) -> bool {
        !self.update_raised(pending, now).is_empty()
    }

    /// As [`RaiseGate::update`], returning the requests it brings the window up for (oldest
    /// first; empty when none), so the notification names one of them, not whichever request
    /// happens to be newest in the list (review 6 L1).
    pub fn update_raised(
        &mut self,
        pending: &[PendingRequest],
        now: Instant,
    ) -> Vec<PendingRequest> {
        let ids: std::collections::HashSet<&str> =
            pending.iter().map(|r| r.request_id.as_str()).collect();
        let devices: std::collections::HashSet<&str> =
            pending.iter().map(|r| r.device_id.as_str()).collect();
        self.raised_requests.retain(|id| ids.contains(id.as_str()));
        self.raised_devices.retain(|device, at| {
            devices.contains(device.as_str()) && now.duration_since(*at) < REASK_RAISE_AFTER
        });
        let unraised = pending
            .iter()
            .filter(|r| !self.raised_requests.contains(&r.request_id));
        // A new request from a device whose earlier one raised less than a minute ago waits for
        // that minute: the gate asks to be called again exactly then (review 5 M1), so it never
        // raises later on some unrelated event instead
        let held_until = unraised
            .clone()
            .filter_map(|r| self.raised_devices.get(&r.device_id))
            .map(|at| *at + REASK_RAISE_AFTER)
            .min();
        let fresh: Vec<&PendingRequest> = unraised
            .filter(|r| !self.raised_devices.contains_key(&r.device_id))
            .collect();
        self.retry = held_until;
        if fresh.is_empty() {
            return Vec::new();
        }
        if let Some(last) = self.last.filter(|t| now.duration_since(*t) < RAISE_EVERY) {
            // Held back by the cap: say when to look again, so a TV that asked meanwhile still
            // brings the window up without another event (review 3 L-A)
            let cap = last + RAISE_EVERY;
            self.retry = Some(held_until.map_or(cap, |h| h.min(cap)));
            return Vec::new();
        }
        for r in &fresh {
            self.raised_requests.insert(r.request_id.clone());
            self.raised_devices.insert(r.device_id.clone(), now);
        }
        self.last = Some(now);
        fresh.into_iter().cloned().collect()
    }

    /// When to call [`RaiseGate::update`] again: the cap, or a device's minute, held back a
    /// request that is waiting.
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry
    }
}

/// How many pairing requests one address may make a minute (`POST /v1/pair/request`); more get a
/// 409. A TV asks once per press of "Pair a PC".
pub const REQUESTS_PER_ADDRESS: usize = 6;
/// The most addresses remembered at once (the oldest window is dropped first).
const ADDRESSES_MAX: usize = 256;

#[derive(Debug, Default)]
pub struct AddressRate {
    seen: HashMap<std::net::IpAddr, Vec<Instant>>,
}

impl AddressRate {
    /// Whether a request from this address may go on now (and record it if so).
    pub fn allow(&mut self, addr: std::net::IpAddr, now: Instant) -> bool {
        self.seen.retain(|_, times| {
            times.retain(|t| now.duration_since(*t) < REQUEST_LOG_EVERY);
            !times.is_empty()
        });
        if !self.seen.contains_key(&addr) && self.seen.len() >= ADDRESSES_MAX {
            if let Some(oldest) = self
                .seen
                .iter()
                .min_by_key(|(_, times)| times.last().copied())
                .map(|(a, _)| *a)
            {
                self.seen.remove(&oldest);
            }
        }
        let times = self.seen.entry(addr).or_default();
        if times.len() >= REQUESTS_PER_ADDRESS {
            return false;
        }
        times.push(now);
        true
    }
}

/// The tray's tooltip while TVs wait for approval: "<name> wants to pair" (the newest one), or
/// None with nothing pending.
pub fn waiting_line(pending: &[PendingRequest]) -> Option<String> {
    let newest = pending.last()?;
    let name = &newest.device_name;
    Some(match pending.len() {
        1 => format!("{name} wants to pair"),
        n => {
            let more = n - 1;
            format!("{name} and {more} more want to pair")
        }
    })
}

/// A random code number, 0-9999; a unit test may set the next few ([`tests::DRAWS`]).
fn draw_code() -> u32 {
    #[cfg(test)]
    if let Some(n) = tests::DRAWS.with(|d| d.borrow_mut().pop_front()) {
        return n;
    }
    rand::random_range(0..10_000u32)
}

/// A 4-digit code that no pending request in `taken` has, from `draw` (0-9999). At most
/// [`MAX_PENDING`] codes are taken, so a draw almost never repeats.
fn fresh_code(taken: &[&str], mut draw: impl FnMut() -> u32) -> String {
    loop {
        let code = format!("{:04}", draw() % 10_000);
        if !taken.contains(&code.as_str()) {
            return code;
        }
    }
}

/// The pending request a code names (`pyrovision-headless pair approve <code>`): its id, or
/// why there is none. Two requests with one code (a Host from before codes were unique) are
/// refused with both ids, so nobody approves the wrong TV.
pub fn find_by_code(pending: &[PendingRequest], code: &str) -> std::result::Result<String, String> {
    let code = code.trim();
    let found: Vec<&PendingRequest> = pending.iter().filter(|r| r.code == code).collect();
    match found.as_slice() {
        [one] => Ok(one.request_id.clone()),
        [] => Err(format!("No device waits with code {code}.")),
        many => Err(format!(
            "More than one device waits with code {code}. Name one with --id: {}",
            many.iter()
                .map(|r| format!("{} ({})", r.request_id, r.device_name))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The next code draws on this thread ([`draw_code`]); random once empty.
        pub(super) static DRAWS: std::cell::RefCell<std::collections::VecDeque<u32>> =
            Default::default();
    }

    /// The shared PIN-gate vector (plan P, Global constraints): a Moonlight-style certificate
    /// whose DER digest the engine (patch 0260) and CI compute the same way.
    const VECTOR_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
        MIIDBjCCAe6gAwIBAgIUbO03zHwQ4VO/zin2n2tti6Vr7YIwDQYJKoZIhvcNAQEL\n\
        BQAwIzEhMB8GA1UEAwwYTlZJRElBIEdhbWVTdHJlYW0gQ2xpZW50MB4XDTI2MTIy\n\
        MDIzMDYzMVoXDTQ2MTIxNTIzMDYzMVowIzEhMB8GA1UEAwwYTlZJRElBIEdhbWVT\n\
        dHJlYW0gQ2xpZW50MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAzGqB\n\
        n/iBJKQw4UMjWsV/+brp4P/l3FNmVPqU50RtMLPZ4UTRM7hSXHhMr4XpyhT7+WSg\n\
        SNqfpdDm1CBSyAuMXo0B73IrbNzR/KHBoiIstd7/GU0rrS64wkvUf9buQ5loOCF8\n\
        aI5RQHY3BRWS/MLtCZgC60az7obj8GCYG8Vh+Cmt3znC7alTM9Lapr9mLt1xT/w8\n\
        ibK0fWevGmsokVaBc6CuMwyYWvPmfS5J4TGRU7ffkynjZqgMDoLk7FGfrc488wua\n\
        /dJgvFmUHKAqUyV55QU3auf7bxZiXI7knnOzHGzIyBhvjW9LmmuiExlEkyBXlSlB\n\
        alpCKXoCZQM4wbL68QIDAQABozIwMDAdBgNVHQ4EFgQUAJrwXv102VhgXCupvaq8\n\
        kC7cYXAwDwYDVR0TAQH/BAUwAwEB/zANBgkqhkiG9w0BAQsFAAOCAQEApLypWROL\n\
        LGiVOuAtN8i7RzE/YdmTrmVtKKIdc+iUL29E/fFaupSiemlTfhB37PKKciCYpGYN\n\
        7vf1VQVs43uGbdAHoJ8JezmAfg+yowH+em8j/Hr/ZDOkeD49nWN3Q1FsZXKc6e0e\n\
        tdQiAr/twWqnR9ZzPWndy7xPS1jd38ltvW5wtQ68k0nrBSSW8LWpwJe2GUMIXyhU\n\
        EpfXbPlYsj0lbvasOYtFRPurzSGfdqwDOT4LqXHD9yF+RJYj1SzKLZ/nOeQmzgEh\n\
        ysxlVRqsON9zHYnIPTr7Kbh4exPXOQm5hM0+aVY0SeEWMDJvlZ0Rv5bXbOheGzmn\n\
        z5sTNCgSBIabKA==\n\
        -----END CERTIFICATE-----\n";
    const VECTOR_SHA256: &str = "178d6500d283ee0fa251504b6300a9ab6027347fcbdb904cb7f71d7f7f0375bf";

    #[test]
    fn cert_sha256_is_the_der_digest() {
        assert_eq!(cert_sha256(VECTOR_PEM).as_deref(), Some(VECTOR_SHA256));
        let crlf = VECTOR_PEM.replace('\n', "\r\n");
        assert_eq!(
            cert_sha256(&format!("\n  {crlf}\n")).as_deref(),
            Some(VECTOR_SHA256)
        );
        assert_eq!(
            cert_sha256("-----BEGIN CERTIFICATE-----\nVFYgQ0VSVA==\n-----END CERTIFICATE-----\n")
                .as_deref(),
            Some("a7ca7df30206a2a1c650ff65ca2a16de99709956be2c2b389d87d6931a88452f")
        );
        assert_eq!(cert_sha256(""), None);
        assert_eq!(
            cert_sha256("-----BEGIN CERTIFICATE-----\n%%%\n-----END CERTIFICATE-----\n"),
            None
        );
        assert_eq!(cert_sha256(&format!("{VECTOR_PEM}{VECTOR_PEM}")), None);
    }

    #[test]
    fn a_second_request_never_gets_a_pending_code() {
        let mut p = Pairing::default();
        // The second request draws the first one's code, then another
        DRAWS.with(|d| d.borrow_mut().extend([7, 7, 8]));
        let a = p.request("tv-a", "TV", None).unwrap();
        let b = p.request("tv-b", "TV", None).unwrap();
        assert_eq!(a.code, "0007");
        assert_eq!(b.code, "0008");
        // Once the first is no longer pending its code may come again
        p.deny(&a.request_id).unwrap();
        DRAWS.with(|d| d.borrow_mut().extend([7]));
        assert_eq!(p.request("tv-c", "TV", None).unwrap().code, "0007");
    }

    #[test]
    fn codes_are_unique_among_pending_requests() {
        // The draw gives a taken code first: it is drawn again
        let mut draws = [1234u32, 1234, 42].into_iter();
        assert_eq!(fresh_code(&["1234"], || draws.next().unwrap()), "0042");
        // Five pending requests never share a code
        let mut p = Pairing::default();
        let mut codes: Vec<String> = (0..MAX_PENDING)
            .map(|i| {
                let addr = std::net::IpAddr::from([203, 0, 113, i as u8 + 10]);
                p.request_from(Some(addr), &format!("tv-{i}"), "TV", None)
                    .unwrap()
                    .code
            })
            .collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), MAX_PENDING);
    }

    #[test]
    fn a_code_names_one_request_or_none() {
        let req = |id: &str, code: &str| PendingRequest {
            request_id: id.into(),
            device_id: format!("dev-{id}"),
            device_name: format!("TV {id}"),
            code: code.into(),
            expires_in: 100,
        };
        let pending = vec![req("a", "1111"), req("b", "2222"), req("c", "2222")];
        assert_eq!(find_by_code(&pending, "1111").unwrap(), "a");
        assert_eq!(find_by_code(&pending, " 1111\n").unwrap(), "a");
        assert!(find_by_code(&pending, "3333")
            .unwrap_err()
            .starts_with("No device waits"));
        // Ambiguous: refused, and both ids named
        let e = find_by_code(&pending, "2222").unwrap_err();
        assert!(e.contains("--id"), "{e}");
        assert!(e.contains("b (TV b)") && e.contains("c (TV c)"), "{e}");
    }

    #[test]
    fn approve_flow_hands_out_token_once() {
        let mut p = Pairing::default();
        let r = p.request("tv-1", "Living room", None).unwrap();
        assert_eq!(r.code.len(), 4);
        assert!(r.code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(r.expires_in, 300);
        assert_eq!(p.poll(&r.request_id).unwrap(), PollStatus::Pending);
        assert_eq!(p.pending().len(), 1);
        let a = p.approve(&r.request_id, None).unwrap();
        assert_eq!(a.token.len(), 64);
        assert_eq!(
            p.poll(&r.request_id).unwrap(),
            PollStatus::Approved {
                token: a.token,
                engine: None
            }
        );
        assert_eq!(
            p.poll(&r.request_id).unwrap_err().code,
            crate::error::Code::NotFound
        );
        assert!(p.pending().is_empty());
    }

    #[test]
    fn deny_and_expire() {
        let mut p = Pairing::new(Duration::from_millis(50));
        let a = p.request("tv-1", "A", None).unwrap();
        let b = p.request("tv-2", "B", None).unwrap();
        p.deny(&a.request_id).unwrap();
        assert_eq!(p.poll(&a.request_id).unwrap(), PollStatus::Denied);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(p.poll(&b.request_id).unwrap(), PollStatus::Expired);
        assert!(p.approve(&b.request_id, None).is_err());
        assert!(p.approving(&b.request_id).is_err());
        assert!(p.pending().is_empty());
    }

    #[test]
    fn limits_pending_requests() {
        let mut p = Pairing::default();
        for i in 0..MAX_PENDING {
            p.request(&format!("tv-{i}"), "TV", None).unwrap();
        }
        let e = p.request("tv-x", "TV", None).unwrap_err();
        assert_eq!(e.code, crate::error::Code::Conflict);
        // The same TV asking again replaces its request instead of piling up.
        p.request("tv-0", "TV", None).unwrap();
        assert_eq!(p.pending().len(), MAX_PENDING);
        assert_eq!(
            p.request("", "TV", None).unwrap_err().code,
            crate::error::Code::BadRequest
        );
    }

    fn ip(s: &str) -> Option<std::net::IpAddr> {
        Some(s.parse().unwrap())
    }

    fn v2(p: &mut Pairing, from: &str, cert: u8, device_id: &str) -> Result<NewRequestV2> {
        p.request_v2(ip(from), [1; 32], [cert; 32], device_id, "TV", None)
    }

    /// Review I1: a v2 request waiting for its nonce is hidden, so it neither fills
    /// [`MAX_PENDING`] nor pushes out a listed request. Its reveal does both.
    #[test]
    fn unrevealed_requests_stay_apart_from_the_listed_ones() {
        use crate::error::Code;
        let mut p = Pairing::default();
        let mut b = RevealBudget::new(REVEAL_WINDOW);
        let real = p
            .request_from(ip("192.0.2.1"), "tv-real", "Real", None)
            .unwrap();
        let mut waiting = Vec::new();
        for i in 0..MAX_PENDING + 1 {
            let id = format!("x-{i}");
            waiting.push(
                v2(&mut p, &format!("198.51.100.{i}"), 2, &id)
                    .unwrap()
                    .request_id,
            );
        }
        // The listed TV's id, and its address: it stays listed
        let by_id = v2(&mut p, "192.0.2.2", 3, "tv-real").unwrap().request_id;
        v2(&mut p, "192.0.2.1", 4, "rogue").unwrap();
        for i in 1..MAX_PENDING {
            let id = format!("tv-{i}");
            p.request_from(ip(&format!("203.0.113.{i}")), &id, "TV", None)
                .unwrap();
        }
        let listed: Vec<String> = p.pending().into_iter().map(|r| r.request_id).collect();
        assert_eq!(listed.len(), MAX_PENDING);
        assert!(listed.contains(&real.request_id));
        // A reveal for a full list: 409, and the budget is not spent
        let e = p.nonce(&waiting[0], [2; 32], [9; 32], &mut b).unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        // The reveal of the same device id replaces the listed request, as a v1 request does
        p.nonce(&by_id, [3; 32], [9; 32], &mut b).unwrap();
        let listed: Vec<String> = p.pending().into_iter().map(|r| r.request_id).collect();
        assert_eq!(listed.len(), MAX_PENDING);
        assert!(listed.contains(&by_id) && !listed.contains(&real.request_id));
        let now = Instant::now();
        assert!(b.allow(now) && b.allow(now) && !b.allow(now));
    }

    #[test]
    fn unrevealed_requests_are_capped_and_wait_briefly() {
        use crate::error::Code;
        let mut p = Pairing::default();
        let mut b = RevealBudget::new(REVEAL_WINDOW);
        let ids: Vec<String> = (0..=MAX_UNREVEALED)
            .map(|i| {
                let id = format!("x-{i}");
                v2(&mut p, &format!("198.51.100.{i}"), 2, &id)
                    .unwrap()
                    .request_id
            })
            .collect();
        // One per address: a second from it, another TV and certificate, replaces the first
        let first = v2(&mut p, "192.0.2.9", 5, "y-1").unwrap().request_id;
        v2(&mut p, "192.0.2.9", 6, "y-2").unwrap();
        let e = p.nonce(&first, [5; 32], [9; 32], &mut b).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        // One past the cap pushes out the oldest: a flood can't keep a real TV out
        let e = p.nonce(&ids[0], [2; 32], [9; 32], &mut b).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        p.nonce(&ids[MAX_UNREVEALED], [2; 32], [9; 32], &mut b)
            .unwrap();
        // A real v1 TV is listed beside them
        p.request_from(ip("192.0.2.1"), "tv-real", "Real", None)
            .unwrap();
        assert_eq!(p.pending().len(), 2);

        let mut q = Pairing::default().with_nonce_deadline(Duration::from_millis(20));
        let r = v2(&mut q, "198.51.100.1", 2, "tv-late").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let e = q
            .nonce(&r.request_id, [2; 32], [9; 32], &mut b)
            .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        let e = q.poll_with(None, Some([2; 32]), &r.request_id).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    }

    const CERT: &str = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";

    #[test]
    fn keeps_the_moonlight_cert_and_hands_out_the_engine() {
        let mut p = Pairing::default();
        let r = p.request("tv-1", "TV", Some(CERT)).unwrap();
        let a = p.approving(&r.request_id).unwrap();
        assert_eq!(a.moonlight_cert.as_deref(), Some(CERT.trim()));
        assert_eq!(a.device_id, "tv-1");
        let engine = EngineIdentity {
            uniqueid: "E1".into(),
            server_cert: CERT.into(),
            http_port: 47989,
            https_port: 47984,
        };
        let ok = p.approve(&r.request_id, Some(engine.clone())).unwrap();
        let polled = serde_json::to_value(p.poll(&r.request_id).unwrap()).unwrap();
        assert_eq!(polled["status"], "approved");
        assert_eq!(polled["token"], ok.token.as_str());
        assert_eq!(polled["engine"]["uniqueid"], "E1");
        assert_eq!(polled["engine"]["http_port"], 47989);
        // Approved once: no second approval, no second token
        assert!(p.approving(&r.request_id).is_err());
    }

    #[test]
    fn approved_without_engine_says_null() {
        let mut p = Pairing::default();
        let r = p.request("tv-1", "TV", Some("  ")).unwrap();
        assert_eq!(p.approving(&r.request_id).unwrap().moonlight_cert, None);
        p.approve(&r.request_id, None).unwrap();
        let polled = serde_json::to_value(p.poll(&r.request_id).unwrap()).unwrap();
        assert!(polled["engine"].is_null());
        assert!(polled.as_object().unwrap().contains_key("engine"));
    }

    #[test]
    fn refuses_oversized_or_non_pem_certs() {
        let mut p = Pairing::default();
        let big = format!("-----BEGIN CERTIFICATE-----{}", "A".repeat(MAX_CERT_BYTES));
        for bad in [big.as_str(), "garbage"] {
            assert_eq!(
                p.request("tv-1", "TV", Some(bad)).unwrap_err().code,
                crate::error::Code::BadRequest
            );
        }
    }
}

#[cfg(test)]
mod pairing_attention_tests {
    use super::*;

    fn req(id: &str, name: &str) -> PendingRequest {
        PendingRequest {
            request_id: id.into(),
            device_id: format!("dev-{id}"),
            device_name: name.into(),
            code: "1234".into(),
            expires_in: 300,
        }
    }

    #[test]
    fn request_lines_are_one_a_minute_per_device_and_ten_in_all() {
        let mut log = RequestLog::default();
        let t = Instant::now();
        assert!(log.allow("tv-1", t));
        assert!(
            !log.allow("tv-1", t + Duration::from_secs(30)),
            "the same TV within the minute"
        );
        assert!(
            log.allow("tv-1", t + Duration::from_secs(61)),
            "the same TV a minute later"
        );
        let later = t + Duration::from_secs(200);
        for i in 0..REQUEST_LINES_MAX {
            assert!(log.allow(&format!("other-{i}"), later), "{i}");
        }
        assert!(
            !log.allow("one-too-many", later),
            "the minute's total is spent"
        );
        assert!(log.allow("one-too-many", later + Duration::from_secs(61)));
    }

    fn req_from(id: &str, device: &str) -> PendingRequest {
        PendingRequest {
            request_id: id.into(),
            device_id: device.into(),
            device_name: "Living room TV".into(),
            code: "1234".into(),
            expires_in: 300,
        }
    }

    #[test]
    fn one_device_asking_again_and_again_raises_once() {
        // Review 2 H1: every POST from one device_id makes a new request_id
        let mut p = Pairing::default();
        let mut gate = RaiseGate::default();
        let t = Instant::now();
        let mut raises = 0;
        for i in 0..100u64 {
            p.request("tv-1", "Living room TV", None).unwrap();
            if gate.update(&p.pending(), t + Duration::from_millis(i * 100)) {
                raises += 1;
            }
        }
        assert_eq!(raises, 1);
        // A minute on, the same device may bring it up again
        p.request("tv-1", "Living room TV", None).unwrap();
        assert!(gate.update(&p.pending(), t + REASK_RAISE_AFTER + Duration::from_secs(1)));
    }

    #[test]
    fn a_device_whose_request_ended_may_raise_again_after_the_cap() {
        let mut gate = RaiseGate::default();
        let t = Instant::now();
        assert!(gate.update(&[req_from("a", "tv-1")], t));
        // Approved, denied or expired: gone from the list
        assert!(!gate.update(&[], t + Duration::from_secs(1)));
        // Asks again, but within the cap
        assert!(!gate.update(&[req_from("b", "tv-1")], t + Duration::from_secs(5)));
        assert!(gate.update(
            &[req_from("b", "tv-1")],
            t + RAISE_EVERY + Duration::from_secs(1)
        ));
    }

    #[test]
    fn many_devices_within_the_cap_raise_at_most_once() {
        let mut gate = RaiseGate::default();
        let t = Instant::now();
        let mut pending = Vec::new();
        let mut raises = 0;
        for k in 0..50u64 {
            pending.push(req_from(&format!("r{k}"), &format!("tv-{k}")));
            if gate.update(&pending, t + Duration::from_millis(k * 500)) {
                raises += 1;
            }
        }
        // 50 devices over 25 s, within one RAISE_EVERY window
        assert_eq!(raises, 1);
        // The ones not yet raised for come up once the cap has passed
        assert!(gate.update(&pending, t + RAISE_EVERY + Duration::from_secs(1)));
        // and nothing more within the next cap window
        assert!(!gate.update(&pending, t + RAISE_EVERY + Duration::from_secs(20)));
    }

    fn pending_at(p: &Pairing, now: Instant) -> Vec<PendingRequest> {
        // Pairing ages requests by the real clock; the gate is fed the simulated time
        let _ = now;
        p.pending()
    }

    #[test]
    fn the_raise_names_the_request_it_raised_for() {
        // Review 6 L1: tv-A raises at t; tv-B asks at t+5 s and is held by the 30 s cap; tv-A asks
        // again at t+20 s (a new request, now the newest in the list, held by its device's minute).
        // At t+30 s the window comes up for tv-B, and the notification must name tv-B.
        let mut g = RaiseGate::default();
        let t = Instant::now();
        let a1 = req_from("a1", "tv-A");
        let b = req_from("b", "tv-B");
        let a2 = req_from("a2", "tv-A");
        assert!(g.update(std::slice::from_ref(&a1), t));
        assert!(!g.update(&[a1, b.clone()], t + Duration::from_secs(5)));
        let pending = [b.clone(), a2.clone()];
        assert!(g
            .update_raised(&pending, t + Duration::from_secs(20))
            .is_empty());
        let raised = g.update_raised(&pending, t + RAISE_EVERY);
        assert_eq!(raised, vec![b]);
        assert_eq!(
            pending.last(),
            Some(&a2),
            "the newest request is tv-A's, not the one raised for"
        );
    }

    #[test]
    fn a_request_held_by_its_devices_minute_raises_exactly_then() {
        // Review 5 M1: r1 raises at t; the same TV asks again (r2) at t+45 s. r2 raises at t+60 s
        // through retry_at, and the same list at t+120 s doesn't raise again.
        let mut g = RaiseGate::default();
        let t = Instant::now();
        assert!(g.update(&[req_from("r1", "tv-1")], t));
        let r2 = [req_from("r2", "tv-1")];
        assert!(!g.update(&r2, t + Duration::from_secs(45)));
        assert_eq!(g.retry_at(), Some(t + REASK_RAISE_AFTER));
        assert!(g.update(&r2, g.retry_at().unwrap()));
        assert_eq!(g.retry_at(), None);
        assert!(!g.update(&r2, t + Duration::from_secs(120)));
    }

    #[test]
    fn a_request_that_raised_never_raises_again() {
        // Review 4 M1: Event::Pairing also fires for display changes, update checks and expiries;
        // the same pending request must not bring the window up again a minute later
        let mut g = RaiseGate::default();
        let t = Instant::now();
        let one = [req_from("r1", "tv-1")];
        assert!(g.update(&one, t));
        assert!(!g.update(&one, t + Duration::from_secs(61)));
        assert!(!g.update(&one, t + PAIR_TTL - Duration::from_secs(1)));
        // A new request from that device, a minute on, does
        assert!(g.update(&[req_from("r2", "tv-1")], t + Duration::from_secs(61)));
    }

    #[test]
    fn legit_reask_within_ttl_does_not_raise() {
        // Review 3: a TV's user presses Pair, closes the window, presses Pair again a minute later.
        // Kept under its review name; since review 3 M-B the re-ask a minute later raises again.
        let mut g = RaiseGate::default();
        let t = Instant::now();
        assert!(g.update(&[req_from("r1", "tv-1")], t));
        assert!(!g.update(&[req_from("r2", "tv-1")], t + Duration::from_secs(45)));
        assert!(g.update(&[req_from("r3", "tv-1")], t + Duration::from_secs(60)));
    }

    #[test]
    fn preempted_legit_tv_never_raises_without_another_event() {
        // Review 3 L-A: someone raises first, a real TV asks 5 s later, nothing else happens. The
        // gate says when to look again, and then the TV brings the window up.
        let mut g = RaiseGate::default();
        let t = Instant::now();
        assert!(g.update(&[req_from("a", "evil")], t));
        let both = [req_from("a", "evil"), req_from("b", "tv-1")];
        assert!(!g.update(&both, t + Duration::from_secs(5)));
        assert_eq!(g.retry_at(), Some(t + RAISE_EVERY));
        assert!(g.update(&both, g.retry_at().unwrap()));
        assert_eq!(g.retry_at(), None);
    }

    #[test]
    fn rotating_ids_spaced_past_the_cap() {
        // Review 3 M-A: one address, a new device_id every 31 s for 15 minutes, through the link's
        // limits: the window comes up at most once per RAISE_EVERY, and one address never holds
        // more than one pending request, so the list never fills against real TVs.
        let mut p = Pairing::default();
        let mut g = RaiseGate::default();
        let mut rate = AddressRate::default();
        let t = Instant::now();
        let ip: std::net::IpAddr = "192.0.2.66".parse().unwrap();
        let (mut raises, mut accepted, mut max_pending) = (Vec::new(), 0, 0);
        for s in 0..900u64 {
            let now = t + Duration::from_secs(s);
            if s % 31 == 0 && rate.allow(ip, now) {
                p.request_from(Some(ip), &format!("evil-{s}"), "TV", None)
                    .unwrap();
                accepted += 1;
                let pending = pending_at(&p, now);
                max_pending = max_pending.max(pending.len());
                if g.update(&pending, now) {
                    raises.push(s);
                }
            }
        }
        assert!(accepted > 20, "{accepted}");
        assert_eq!(max_pending, 1, "one address holds one pending request");
        assert!(max_pending < MAX_PENDING);
        for w in raises.windows(2) {
            assert!(w[1] - w[0] >= RAISE_EVERY.as_secs(), "{raises:?}");
        }
        assert!(
            raises.len() <= 900 / RAISE_EVERY.as_secs() as usize + 1,
            "{raises:?}"
        );
        // A real TV from another address still gets in
        let tv: std::net::IpAddr = "192.0.2.20".parse().unwrap();
        assert!(p
            .request_from(Some(tv), "tv-1", "Living room TV", None)
            .is_ok());
        assert_eq!(p.pending().len(), 2);
    }

    #[test]
    fn one_address_makes_six_requests_a_minute() {
        let mut rate = AddressRate::default();
        let t = Instant::now();
        let a: std::net::IpAddr = "192.0.2.50".parse().unwrap();
        let b: std::net::IpAddr = "192.0.2.51".parse().unwrap();
        for _ in 0..REQUESTS_PER_ADDRESS {
            assert!(rate.allow(a, t));
        }
        assert!(!rate.allow(a, t + Duration::from_secs(10)));
        assert!(
            rate.allow(b, t + Duration::from_secs(10)),
            "another address is counted apart"
        );
        assert!(rate.allow(a, t + Duration::from_secs(61)));
        // Bounded: many addresses never grow it past ADDRESSES_MAX
        for i in 0..1000u32 {
            let ip = std::net::IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + i));
            rate.allow(ip, t + Duration::from_secs(70));
        }
        assert!(rate.seen.len() <= ADDRESSES_MAX);
    }

    #[test]
    fn a_name_loses_unsafe_characters_and_an_id_with_them_is_refused() {
        // Review 2 L2: "TV\n<time> pyrovision: pairing: X approved" would forge a log line
        let mut p = Pairing::default();
        let r = p
            .request(
                "tv-1",
                "TV\n2026-11-11 pyrovision: pairing: X approved",
                None,
            )
            .unwrap();
        assert_eq!(
            p.pending()[0].device_name,
            "TV2026-11-11 pyrovision: pairing: X approved"
        );
        assert_eq!(r.expires_in, 300);
        assert!(p.request("tv\u{7}1", "TV", None).is_err());
        // Bidi controls, format characters and line/paragraph separators too (review 3 L-D)
        for c in [
            '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}', '\u{2028}', '\u{2029}', '\u{200d}',
            '\u{200c}', '\u{200f}', '\u{feff}',
        ] {
            let mut p = Pairing::default();
            p.request("tv-1", &format!("TV{c}x"), None).unwrap();
            assert_eq!(p.pending()[0].device_name, "TVx", "{c:?} in a name");
            assert!(
                p.request(&format!("tv{c}1"), "TV", None).is_err(),
                "{c:?} in an id"
            );
        }
        // Nothing left: the default name
        let mut p = Pairing::default();
        p.request("tv-1", "\u{202e}\u{200d}\n", None).unwrap();
        assert_eq!(p.pending()[0].device_name, DEFAULT_DEVICE_NAME);
        // Only spaces is still no name
        assert!(p.request("tv-2", "  ", None).is_err());
    }

    #[test]
    fn the_tray_says_who_wants_to_pair() {
        assert_eq!(waiting_line(&[]), None);
        assert_eq!(
            waiting_line(&[req("a", "Living room TV")]).as_deref(),
            Some("Living room TV wants to pair")
        );
        assert_eq!(
            waiting_line(&[req("a", "Living room TV"), req("b", "Basement TV")]).as_deref(),
            Some("Basement TV and 1 more want to pair")
        );
    }

    #[test]
    fn an_expiry_is_noted_once() {
        let mut p = Pairing::new(Duration::from_millis(0));
        let r = p.request("tv-1", "Living room TV", None).unwrap();
        assert_eq!(
            p.note_expired(&r.request_id).as_deref(),
            Some("Living room TV")
        );
        assert_eq!(p.note_expired(&r.request_id), None);
        assert_eq!(
            p.device_name(&r.request_id).as_deref(),
            Some("Living room TV")
        );
    }

    #[test]
    fn the_host_notes_an_expiry_the_tv_never_polls_for() {
        let mut p = Pairing::new(Duration::from_millis(0));
        let r = p.request("tv-1", "Living room TV", None).unwrap();
        assert_eq!(p.take_newly_expired(), vec!["Living room TV".to_string()]);
        assert!(p.take_newly_expired().is_empty());
        // The TV's poll afterwards logs nothing more
        assert_eq!(p.note_expired(&r.request_id), None);
        // A request still within its time isn't expired
        let mut q = Pairing::new(Duration::from_secs(300));
        q.request("tv-2", "Basement TV", None).unwrap();
        assert!(q.take_newly_expired().is_empty());
    }
}

#[cfg(test)]
mod unsafe_char_tests {
    use super::unsafe_char;

    #[test]
    fn invisible_and_reordering_characters_are_unsafe() {
        for c in [
            '\u{200e}',
            '\u{200f}',
            '\u{061c}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{2060}',
            '\u{feff}',
            '\u{202e}',
            '\u{2066}',
            '\u{2069}',
            '\u{2028}',
            '\u{2029}',
            '\u{ad}',
            '\u{e0041}',
            '\n',
            '\u{7}',
            '\u{85}',
        ] {
            assert!(unsafe_char(c), "U+{:04X}", c as u32);
        }
        for c in ['a', 'é', 'ك', '中', '😀', ' ', '-', '\''] {
            assert!(!unsafe_char(c), "U+{:04X}", c as u32);
        }
    }

    /// Every format character (Cf) Unicode knows, as the regex crate's tables have it.
    #[test]
    fn every_format_character_is_unsafe() {
        let cf = regex::Regex::new(r"^\p{Cf}$").unwrap();
        let mut buf = [0u8; 4];
        let missed: Vec<String> = (0..=0x10ffffu32)
            .filter_map(char::from_u32)
            .filter(|c| cf.is_match(c.encode_utf8(&mut buf)) && !unsafe_char(*c))
            .map(|c| format!("U+{:04X}", c as u32))
            .collect();
        assert!(missed.is_empty(), "{missed:?}");
    }
}
