//! `sessions.jsonl`: the tracker that turns status polls into session lines, the capped
//! file, and the Host writing it (fake platform, mock engine).

mod common;

use common::*;
use pyrovision_host_core::model::{
    ClientStats, EngineState, Latency, SessionStatus, Status, StreamSession,
};
use pyrovision_host_core::session_log::{
    append, newest_lines, Outcome, SessionRecord, SessionTracker, ENGINE_GRACE_S,
};
use serde_json::{json, Value};

fn sess(uuid: Option<&str>, name: &str, bitrate: u32, avg: f64, max: f64) -> StreamSession {
    StreamSession {
        client_name: name.into(),
        width: 1920,
        height: 1080,
        fps: 60,
        codec: "hevc".into(),
        bitrate_kbps: bitrate,
        host_latency_ms: Some(Latency {
            host_avg: avg,
            host_max: max,
        }),
        client_uuid: uuid.map(String::from),
        address: "198.51.100.7".into(),
        ..Default::default()
    }
}

fn streaming(sessions: Vec<StreamSession>) -> Status {
    let mut s = Status::offline();
    s.engine.running = true;
    s.engine.state = EngineState::Running;
    s.engine.version = Some("engine-test-1".into());
    s.streaming = !sessions.is_empty();
    s.session = s.streaming.then(|| SessionStatus {
        client_name: sessions[0].client_name.clone(),
        app: Some("Desktop".into()),
        width: 1920,
        height: 1080,
        fps: 60,
        codec: "hevc".into(),
        bitrate_kbps: 0,
    });
    s.sessions = sessions;
    s
}

fn engine_down(state: EngineState) -> Status {
    let mut s = Status::offline();
    s.engine.state = state;
    s
}

#[test]
fn one_session_from_start_to_end() {
    let mut t = SessionTracker::default();
    assert!(t.observe(&streaming(vec![]), 100).is_empty());
    let mut a = sess(Some("u1"), "Living room TV", 20000, 2.0, 4.0);
    a.client = Some(ClientStats {
        frames_dropped_pct: Some(0.5),
        ..Default::default()
    });
    a.device_id = Some("tv-1".into());
    assert!(t.observe(&streaming(vec![a.clone()]), 101).is_empty());
    let mut b = sess(Some("u1"), "Living room TV", 18000, 3.0, 6.0);
    b.client = Some(ClientStats {
        frames_dropped_pct: Some(1.5),
        ..Default::default()
    });
    assert!(t.observe(&streaming(vec![b]), 102).is_empty());
    let ended = t.observe(&streaming(vec![]), 105);
    assert_eq!(ended.len(), 1);
    let r = &ended[0];
    assert_eq!((r.start, r.end, r.duration_s), (101, 105, 4));
    assert_eq!(r.start_utc, "1970-01-01T00:01:41Z");
    assert!(r.start_seen);
    assert_eq!(r.client, "Living room TV");
    assert_eq!(r.device_id.as_deref(), Some("tv-1"));
    assert_eq!(
        (r.codec.as_str(), r.width, r.height, r.fps),
        ("hevc", 1920, 1080, 60)
    );
    assert_eq!(
        (
            r.bitrate_kbps.start,
            r.bitrate_kbps.end,
            r.bitrate_kbps.changes
        ),
        (20000, 18000, 1)
    );
    let l = r.host_latency_ms.as_ref().unwrap();
    assert_eq!((l.avg, l.max), (2.5, 6.0));
    assert_eq!(r.frames_dropped_pct_max, Some(1.5));
    assert_eq!(r.outcome, Outcome::Client);
    assert_eq!(r.app.as_deref(), Some("Desktop"));
    assert_eq!(r.engine_version.as_deref(), Some("engine-test-1"));
    assert_eq!(r.host_version, pyrovision_host_core::VERSION);
    // The line's own field names, as the tester's report reads them
    let v = serde_json::to_value(r).unwrap();
    assert_eq!(v["outcome"], "client");
    assert_eq!(
        v["bitrate_kbps"],
        json!({"start": 20000, "end": 18000, "changes": 1})
    );
}

#[test]
fn only_a_poll_the_engine_answered_says_what_already_streamed() {
    // The Host starts while the engine doesn't answer yet: its first answer shows a
    // stream that was already running
    let mut t = SessionTracker::default();
    assert!(t
        .observe(&engine_down(EngineState::Unreachable), 1)
        .is_empty());
    t.observe(&streaming(vec![sess(Some("u1"), "TV", 1, 1.0, 1.0)]), 2);
    let r = t.observe(&streaming(vec![]), 3);
    assert!(!r[0].start_seen);
}

#[test]
fn writers_take_turns() {
    // Many writers at once, with a cap small enough that most of them rewrite the file
    let path = temp("turns");
    let line_len = serde_json::to_string(&record(1)).unwrap().len() as u64 + 1;
    let cap = line_len * 6;
    std::thread::scope(|s| {
        for w in 0..8u64 {
            let path = &path;
            s.spawn(move || {
                for n in 0..40 {
                    append(path, &[record(100 + w * 1000 + n)], cap).unwrap();
                }
            });
        }
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.len() as u64 <= cap);
    for line in text.lines() {
        serde_json::from_str::<Value>(line).unwrap_or_else(|e| panic!("{e}: {line}"));
    }
    // No temporary file left by any writer
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn a_stream_already_running_when_the_host_starts_is_marked() {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![sess(Some("u1"), "TV", 1, 1.0, 1.0)]), 50);
    let r = t.observe(&streaming(vec![]), 60);
    assert!(!r[0].start_seen, "its real start is unknown");
}

#[test]
fn ends_the_host_asked_for() {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![]), 1);
    let both = vec![
        sess(Some("u1"), "TV", 1, 1.0, 1.0),
        sess(Some("u2"), "Phone", 1, 1.0, 1.0),
    ];
    t.observe(&streaming(both.clone()), 2);
    // Disconnect the phone only
    t.expect_end(Some("u2"), Outcome::Disconnect, 3);
    let r = t.observe(&streaming(vec![both[0].clone()]), 4);
    assert_eq!(r.len(), 1);
    assert_eq!(
        (r[0].client.as_str(), r[0].outcome),
        ("Phone", Outcome::Disconnect)
    );
    // Quit for everyone
    t.observe(&streaming(both.clone()), 5);
    t.expect_end(None, Outcome::Quit, 6);
    let r = t.observe(&streaming(vec![]), 7);
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|x| x.outcome == Outcome::Quit));
    // The note was used up: the next end is the client's own
    t.observe(&streaming(vec![both[0].clone()]), 8);
    assert_eq!(t.observe(&streaming(vec![]), 9)[0].outcome, Outcome::Client);
    // A note the engine never acted on lapses
    t.observe(&streaming(vec![both[0].clone()]), 10);
    t.expect_end(None, Outcome::Quit, 11);
    let r = t.observe(&streaming(vec![]), 40);
    assert_eq!(r[0].outcome, Outcome::Client);
}

#[test]
fn an_engine_that_goes_away_ends_its_sessions_after_a_grace() {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![]), 1);
    let a = sess(Some("u1"), "TV", 1, 1.0, 1.0);
    t.observe(&streaming(vec![a.clone()]), 200);
    // One slow answer doesn't split the session
    assert!(t
        .observe(&engine_down(EngineState::Unreachable), 201)
        .is_empty());
    assert!(t.observe(&streaming(vec![a.clone()]), 202).is_empty());
    // It crashed and systemd restarts it
    assert!(t
        .observe(&engine_down(EngineState::Restarting), 210)
        .is_empty());
    assert!(t
        .observe(&engine_down(EngineState::Restarting), 215)
        .is_empty());
    let r = t.observe(&engine_down(EngineState::Restarting), 210 + ENGINE_GRACE_S);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].end, r[0].outcome), (210, Outcome::EngineRestarting));
    // Back within the grace, without the session: it ended when the engine went
    t.observe(&streaming(vec![a.clone()]), 300);
    t.observe(&engine_down(EngineState::Stopped), 301);
    let r = t.observe(&streaming(vec![]), 303);
    assert_eq!((r[0].end, r[0].outcome), (301, Outcome::EngineStopped));
}

#[test]
fn a_new_codec_or_size_is_a_new_session() {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![]), 1);
    let a = sess(Some("u1"), "TV", 1, 1.0, 1.0);
    t.observe(&streaming(vec![a.clone()]), 2);
    let mut b = a.clone();
    b.codec = "pyrowave".into();
    let r = t.observe(&streaming(vec![b.clone()]), 5);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].codec.as_str(), r[0].end), ("hevc", 2));
    let r = t.observe(&streaming(vec![]), 9);
    assert_eq!(
        (r[0].codec.as_str(), r[0].start, r[0].start_seen),
        ("pyrowave", 5, true)
    );
}

#[test]
fn an_engine_without_client_ids_and_the_host_quitting() {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![]), 1);
    // Engines before release 9 name no clients: name and address tell them apart
    let mut a = sess(None, "TV", 1, 1.0, 1.0);
    a.host_latency_ms = None;
    let mut b = sess(None, "TV", 1, 1.0, 1.0);
    b.address = "198.51.100.6".into();
    t.observe(&streaming(vec![a.clone(), b.clone()]), 2);
    let r = t.observe(&streaming(vec![a.clone()]), 3);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].host_latency_ms.as_ref().unwrap().avg, 1.0);
    let r = t.close_all(Outcome::HostExit, 9);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].outcome, Outcome::HostExit);
    assert_eq!(r[0].host_latency_ms, None);
    assert!(t.close_all(Outcome::HostExit, 10).is_empty());
}

fn record(n: u64) -> SessionRecord {
    let mut t = SessionTracker::default();
    t.observe(&streaming(vec![]), 0);
    t.observe(&streaming(vec![sess(Some("u"), "TV é", 1, 1.0, 1.0)]), n);
    t.observe(&streaming(vec![]), n + 1).remove(0)
}

fn temp(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!(
            "pv-sessions-{name}-{}",
            pyrovision_host_core::store::random_uuid()
        ))
        .join("sessions.jsonl")
}

#[test]
fn the_file_stays_under_its_cap_and_keeps_the_newest() {
    let path = temp("cap");
    let line_len = serde_json::to_string(&record(1)).unwrap().len() as u64 + 1;
    let cap = line_len * 10;
    for n in 1..=25 {
        append(&path, &[record(n)], cap).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= cap);
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let starts: Vec<u64> = text
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["start"]
                .as_u64()
                .unwrap()
        })
        .collect();
    assert_eq!(*starts.last().unwrap(), 25);
    assert!(starts.windows(2).all(|w| w[1] == w[0] + 1), "{starts:?}");
    assert!(starts.len() >= 3 && starts.len() <= 10, "{starts:?}");
    // No temporary file is left behind
    let dir = path.parent().unwrap();
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);

    // A file that isn't text starts over
    std::fs::write(&path, [0xff, 0xfe, 0x00, b'\n']).unwrap();
    append(&path, &[record(7)], 3).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 1);
}

#[cfg(unix)]
#[test]
fn the_file_is_this_users_only() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // Made new, appended to, and rewritten past its cap
    let path = temp("mode");
    let line_len = serde_json::to_string(&record(1)).unwrap().len() as u64 + 1;
    append(&path, &[record(1)], line_len * 3).unwrap();
    assert_eq!(mode(&path), 0o600);
    for n in 2..=6 {
        append(&path, &[record(n)], line_len * 3).unwrap();
    }
    assert_eq!(mode(&path), 0o600);
    // One an older Host made readable by all is tightened at the next append
    let old = temp("old-mode");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
    append(&old, &[record(1)], line_len * 3).unwrap();
    assert_eq!(mode(&old), 0o600);
}

#[test]
fn newest_lines_cuts_at_a_line_start() {
    assert_eq!(newest_lines("a\nbb\nccc\n", 100), "a\nbb\nccc\n");
    assert_eq!(newest_lines("a\nbb\nccc\n", 4), "ccc\n");
    assert_eq!(newest_lines("a\nbb\nccc\n", 7), "bb\nccc\n");
    assert_eq!(newest_lines("a\nbb\nccc\n", 6), "ccc\n");
    assert_eq!(newest_lines("a\nbb\nccc\n", 2), "");
    // Never inside a multi-byte character
    assert_eq!(newest_lines("é\néé\n", 4), "");
    assert_eq!(newest_lines("é\néé\n", 5), "éé\n");
}

async fn log_lines(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(h.state_dir.join("sessions.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test]
async fn the_host_writes_a_line_per_session_with_why_it_ended() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.host.poll_status().await;
    h.engine.set_sessions(vec![
        MockSession::new("uuid-tv", "TV", "198.51.100.7", "hevc", 1080, 2.5),
        MockSession::new("uuid-phone", "Phone", "198.51.100.6", "pyrowave", 1440, 3.5),
    ]);
    h.host.poll_status().await;
    assert!(
        log_lines(&h).await.is_empty(),
        "nothing until a session ends"
    );

    // The desktop's Disconnect for the phone
    h.host.disconnect("uuid-phone").await.unwrap();
    h.host.poll_status().await;
    let lines = log_lines(&h).await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["client"], "Phone");
    assert_eq!(lines[0]["outcome"], "disconnect");
    assert_eq!(lines[0]["codec"], "pyrowave");
    assert_eq!(lines[0]["height"], 1440);
    assert_eq!(lines[0]["start_seen"], true);
    assert_eq!(lines[0]["host_latency_ms"]["avg"], 3.5);

    // The TV's Quit through the link ends the app
    let r = h
        .post(&token, "/v1/session/quit", json!({"all": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    h.host.poll_status().await;
    let lines = log_lines(&h).await;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1]["client"], "TV");
    assert_eq!(lines[1]["outcome"], "quit");

    // A stream the client ends itself (an engine before release 9: no client ids), then
    // one still open when the Host quits
    h.engine.state.lock().unwrap().sessions = None;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.engine.set_streaming(false);
    h.host.poll_status().await;
    h.engine.set_streaming(true);
    h.host.poll_status().await;
    h.host.on_quit(pyrovision_host_core::QuitStop::Skip);
    let lines = log_lines(&h).await;
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[2]["outcome"], "client");
    assert_eq!(lines[2]["client"], "Living room Fire TV");
    assert_eq!(lines[2]["bitrate_kbps"]["start"], 30988);
    assert_eq!(lines[3]["outcome"], "host_exit");
}

#[test]
fn temporary_files_a_stopped_host_left_are_swept() {
    let path = temp("sweep");
    let dir = path.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, "{}\n").unwrap();
    std::fs::write(dir.join("sessions.jsonl.123-0.tmp"), "half").unwrap();
    std::fs::write(dir.join("sessions.jsonl.jsonl.9-4.tmp"), "half").unwrap();
    std::fs::write(dir.join("other.tmp"), "not ours").unwrap();
    pyrovision_host_core::session_log::sweep_temp(&dir);
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    left.sort();
    assert_eq!(left, vec!["other.tmp", "sessions.jsonl"]);
}
