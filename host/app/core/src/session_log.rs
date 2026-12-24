//! `sessions.jsonl`: one JSON line per stream session the Host saw, in its state
//! directory (`store::state_dir`), written when the session ends and kept under
//! [`CAP_BYTES`]. A local record for testers' reports; nothing is sent anywhere.
//!
//! The Host sees sessions through its status poll (about once a second while streaming),
//! so a bitrate step shorter than that, or a reconnect that keeps the same engine client
//! between two polls, is not seen.

use crate::model::{EngineState, Status, StreamSession};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

pub const FILE: &str = "sessions.jsonl";
/// The file's size limit; past it the oldest lines go, down to about half.
pub const CAP_BYTES: u64 = 512 * 1024;
/// How long the engine may stay unreachable before its open sessions count as ended (one
/// slow answer must not split a session in two).
pub const ENGINE_GRACE_S: u64 = 10;
/// How long an end the Host asked for waits to be seen.
const EXPECT_S: u64 = 15;

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The engine dropped it without the Host asking: the device quit or disconnected,
    /// lost the network, or reconnected (a new codec or size starts a new line).
    Client,
    /// The Host ended the app for everyone: the TV's Quit through the link, the desktop's
    /// End for everyone, the tray's End stream.
    Quit,
    /// The Host ended this device's stream only (the desktop's Disconnect, a TV's Quit
    /// while others stream).
    Disconnect,
    /// The engine stopped answering and its service was stopped, restarting, or neither
    /// (`engine.state`, link v1.9).
    EngineStopped,
    EngineRestarting,
    EngineUnreachable,
    /// The Host quit while it streamed.
    HostExit,
}

impl Outcome {
    fn engine(state: EngineState) -> Outcome {
        match state {
            EngineState::Stopped => Outcome::EngineStopped,
            EngineState::Restarting => Outcome::EngineRestarting,
            EngineState::Running | EngineState::Unreachable => Outcome::EngineUnreachable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BitrateSummary {
    pub start: u32,
    pub end: u32,
    /// Changes seen between polls (the tuner's steps).
    pub changes: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatencySummary {
    /// The mean of the engine's windowed averages over the polls.
    pub avg: f64,
    /// The largest windowed maximum.
    pub max: f64,
}

/// One line of `sessions.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    /// Unix seconds; `start_utc`/`end_utc` are the same times for people.
    pub start: u64,
    pub end: u64,
    pub start_utc: String,
    pub end_utc: String,
    pub duration_s: u64,
    /// False when it already streamed when the Host started: `start` is when the Host
    /// first saw it, not when it began.
    pub start_seen: bool,
    /// The device's name in the Host, else the engine's name for the client.
    pub client: String,
    /// The paired link device, when the Host knows which one it is.
    pub device_id: Option<String>,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: BitrateSummary,
    /// `None` when the engine reported none for it.
    pub host_latency_ms: Option<LatencySummary>,
    /// The largest dropped-frames percentage in the device's own reports (`POST
    /// /v1/client/stats`); `None` when it sent none.
    pub frames_dropped_pct_max: Option<f64>,
    pub outcome: Outcome,
    pub app: Option<String>,
    pub engine_version: Option<String>,
    pub host_version: String,
}

#[derive(Debug, Clone)]
struct Open {
    start: u64,
    start_seen: bool,
    first_seen: Instant,
    last_seen: u64,
    client: String,
    uuid: Option<String>,
    device_id: Option<String>,
    codec: String,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_start: u32,
    bitrate_end: u32,
    bitrate_changes: u32,
    latency_sum: f64,
    latency_n: u32,
    latency_max: f64,
    dropped_max: Option<f64>,
    app: Option<String>,
    engine_version: Option<String>,
}

impl Open {
    fn new(s: &StreamSession, status: &Status, now: u64, start_seen: bool) -> Open {
        let mut o = Open {
            start: now,
            start_seen,
            first_seen: Instant::now(),
            last_seen: now,
            client: s.client_name.clone(),
            uuid: s.client_uuid.clone(),
            device_id: s.device_id.clone(),
            codec: s.codec.clone(),
            width: s.width,
            height: s.height,
            fps: s.fps,
            bitrate_start: s.bitrate_kbps,
            bitrate_end: s.bitrate_kbps,
            bitrate_changes: 0,
            latency_sum: 0.0,
            latency_n: 0,
            latency_max: 0.0,
            dropped_max: None,
            app: status.session.as_ref().and_then(|x| x.app.clone()),
            engine_version: status.engine.version.clone(),
        };
        o.update(s, now);
        o
    }

    fn update(&mut self, s: &StreamSession, now: u64) {
        self.last_seen = now;
        if s.bitrate_kbps != self.bitrate_end {
            self.bitrate_changes += 1;
            self.bitrate_end = s.bitrate_kbps;
        }
        if let Some(l) = &s.host_latency_ms {
            self.latency_sum += l.host_avg;
            self.latency_n += 1;
            self.latency_max = self.latency_max.max(l.host_max);
        }
        if let Some(d) = s.client.as_ref().and_then(|c| c.frames_dropped_pct) {
            self.dropped_max = Some(self.dropped_max.map_or(d, |m: f64| m.max(d)));
        }
        if !s.client_name.is_empty() {
            self.client = s.client_name.clone();
        }
        if s.device_id.is_some() {
            self.device_id = s.device_id.clone();
        }
    }

    /// A new codec or size under the same client is a new stream (Moonlight reconnects).
    fn same_stream(&self, s: &StreamSession) -> bool {
        self.codec == s.codec
            && self.width == s.width
            && self.height == s.height
            && self.fps == s.fps
    }

    fn finish(self, end: u64, outcome: Outcome) -> SessionRecord {
        let end = end.max(self.start);
        SessionRecord {
            start: self.start,
            end,
            start_utc: crate::util::utc_rfc3339(self.start),
            end_utc: crate::util::utc_rfc3339(end),
            duration_s: end - self.start,
            start_seen: self.start_seen,
            client: self.client,
            device_id: self.device_id,
            codec: self.codec,
            width: self.width,
            height: self.height,
            fps: self.fps,
            bitrate_kbps: BitrateSummary {
                start: self.bitrate_start,
                end: self.bitrate_end,
                changes: self.bitrate_changes,
            },
            host_latency_ms: (self.latency_n > 0).then(|| LatencySummary {
                avg: round2(self.latency_sum / f64::from(self.latency_n)),
                max: round2(self.latency_max),
            }),
            frames_dropped_pct_max: self.dropped_max,
            outcome,
            app: self.app,
            engine_version: self.engine_version,
            host_version: crate::VERSION.to_string(),
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// A session's identity across polls: its engine client, else its name and address (an
/// engine before release 9 names no clients).
fn key(s: &StreamSession) -> String {
    match &s.client_uuid {
        Some(u) => format!("uuid:{u}"),
        None => format!("name:{}|{}", s.client_name, s.address),
    }
}

/// Follows the sessions in the Host's status polls and returns each one when it ends.
#[derive(Debug, Default)]
pub struct SessionTracker {
    open: HashMap<String, Open>,
    /// Ends the Host asked for: the engine client (`None`: every session), why, when.
    expected: Vec<(Option<String>, Outcome, u64)>,
    /// Since when the engine hasn't answered, and the last state it was in.
    engine_lost: Option<(u64, EngineState)>,
    /// The first poll has been seen (sessions in it were already streaming).
    primed: bool,
}

impl SessionTracker {
    /// The Host is about to end a stream: the session of engine client `uuid` (`None`:
    /// every session) that ends next counts as ended by `outcome`.
    pub fn expect_end(&mut self, uuid: Option<&str>, outcome: Outcome, now: u64) {
        self.expected.push((uuid.map(String::from), outcome, now));
    }

    /// Whether `s` started less than `limit` ago, as far as the polls tell: one they haven't
    /// seen yet did, one that ran when the Host started didn't.
    pub fn started_within(&self, s: &StreamSession, limit: Duration) -> bool {
        match self.open.get(&key(s)).filter(|o| o.same_stream(s)) {
            Some(o) => o.start_seen && o.first_seen.elapsed() < limit,
            None => self.primed,
        }
    }

    /// One status poll (the Host's whole view, not one device's). Returns the sessions
    /// that ended since the last one.
    pub fn observe(&mut self, status: &Status, now: u64) -> Vec<SessionRecord> {
        self.expected
            .retain(|e| now.saturating_sub(e.2) <= EXPECT_S);
        let mut ended = Vec::new();

        if status.engine.state != EngineState::Running {
            let since = self.engine_lost.map_or(now, |(t, _)| t);
            self.engine_lost = Some((since, status.engine.state));
            if now.saturating_sub(since) < ENGINE_GRACE_S {
                return ended;
            }
            let outcome = Outcome::engine(status.engine.state);
            for (_, o) in self.open.drain() {
                ended.push(o.finish(since, outcome));
            }
            return ended;
        }
        // The engine answers again: sessions it no longer has ended with it
        let lost = self.engine_lost.take();
        // Only a poll the engine answered says what streamed when the Host started
        let start_seen = self.primed;
        self.primed = true;

        let streaming: Vec<&StreamSession> = if status.streaming {
            status.sessions.iter().collect()
        } else {
            Vec::new()
        };
        let mut seen = std::collections::HashSet::new();
        for s in &streaming {
            let k = key(s);
            seen.insert(k.clone());
            match self.open.get_mut(&k) {
                Some(o) if o.same_stream(s) => o.update(s, now),
                Some(_) => {
                    let old = self.open.remove(&k).unwrap();
                    let at = old.last_seen;
                    ended.push(old.finish(at, Outcome::Client));
                    self.open.insert(k, Open::new(s, status, now, true));
                }
                None => {
                    self.open.insert(k, Open::new(s, status, now, start_seen));
                }
            }
        }
        let gone: Vec<String> = self
            .open
            .keys()
            .filter(|k| !seen.contains(*k))
            .cloned()
            .collect();
        let mut matched_all = false;
        for k in gone {
            let o = self.open.remove(&k).unwrap();
            let (end, outcome) = match lost {
                Some((since, state)) => (since, Outcome::engine(state)),
                None => {
                    let pos = self
                        .expected
                        .iter()
                        .position(|e| e.0.is_some() && e.0 == o.uuid)
                        .or_else(|| self.expected.iter().position(|e| e.0.is_none()));
                    match pos {
                        Some(i) if self.expected[i].0.is_some() => (now, self.expected.remove(i).1),
                        Some(i) => {
                            matched_all = true;
                            (now, self.expected[i].1)
                        }
                        None => (now, Outcome::Client),
                    }
                }
            };
            ended.push(o.finish(end, outcome));
        }
        if matched_all {
            self.expected.retain(|e| e.0.is_some());
        }
        ended.sort_by_key(|r| r.start);
        ended
    }

    /// Every open session ends now with `outcome` (the Host is quitting).
    pub fn close_all(&mut self, outcome: Outcome, now: u64) -> Vec<SessionRecord> {
        let mut ended: Vec<SessionRecord> = self
            .open
            .drain()
            .map(|(_, o)| o.finish(now, outcome))
            .collect();
        ended.sort_by_key(|r| r.start);
        ended
    }
}

/// The newest whole lines of `text` that fit in `budget` bytes.
pub fn newest_lines(text: &str, budget: usize) -> &str {
    if text.len() <= budget {
        return text;
    }
    let cut = text.len() - budget;
    let bytes = text.as_bytes();
    // Start at a line start (always a char boundary: just after a newline)
    if bytes[cut - 1] == b'\n' {
        return &text[cut..];
    }
    match bytes[cut..].iter().position(|&b| b == b'\n') {
        Some(i) => &text[cut + i + 1..],
        None => "",
    }
}

/// Append `records` to the session log at `path`, keeping it under `cap` bytes: when they
/// would pass it, the oldest lines go, down to about half of it (rewritten through a
/// temporary file, so a crash never leaves half a file). Appends and rewrites in this
/// process take turns (the status poll and the tray's Quit may write at once), and each
/// rewrite has its own temporary file.
pub fn append(path: &Path, records: &[SessionRecord], cap: u64) -> std::io::Result<()> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static REWRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if records.is_empty() {
        return Ok(());
    }
    // A writer that panicked left nothing half done that matters here
    let _turn = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut lines = String::new();
    for r in records {
        lines.push_str(&serde_json::to_string(r).map_err(std::io::Error::other)?);
        lines.push('\n');
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size + lines.len() as u64 <= cap {
        let mut f = owner_only(std::fs::OpenOptions::new().create(true).append(true)).open(path)?;
        // A file an older Host made with the default mode becomes the owner's only
        tighten(&f);
        return f.write_all(lines.as_bytes());
    }
    // An unreadable (not UTF-8) file starts over
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let budget = (cap / 2).saturating_sub(lines.len() as u64) as usize;
    let mut text = newest_lines(&old, budget).to_string();
    text.push_str(&lines);
    let n = REWRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("jsonl.{}-{n}.tmp", std::process::id()));
    let written = owner_only(std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|_| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// New files readable by this user only (Unix: 0600; the log names devices and addresses).
pub(crate) fn owner_only(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o
}

/// An existing file opened for writing: readable by this user only from now on (Unix).
fn tighten(f: &std::fs::File) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if f.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o077 != 0)
        {
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = f;
}

/// Remove `sessions.jsonl.*.tmp` files in `dir` that a Host stopped mid-rewrite left (at
/// Host start, before anything writes).
pub fn sweep_temp(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("sessions.jsonl.") && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
