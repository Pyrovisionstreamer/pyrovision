//! Several devices on one stream (link API v1.7): each device
//! sees its own session's latency and numbers, Quit ends only the asking device's stream
//! while others watch, and the desktop status lists every device. Against the mock engine.

mod common;

use common::*;
use futures_util::StreamExt;
use pyrovision_host_core::engine::EngineSessionInfo;
use pyrovision_host_core::host::match_tv_session;
use pyrovision_host_core::store::{HostConfig, PairedDevice, Store};
use serde_json::{json, Value};
use std::time::Duration;

const TV_IP: &str = "192.0.2.238";
const PHONE_IP: &str = "192.0.2.50";
const PHONE_CERT: &str = "-----BEGIN CERTIFICATE-----\nUEhPTkU=\n-----END CERTIFICATE-----\n";

/// Pair a device with its Moonlight certificate (one pairing): the Host registers it with
/// the engine and notes the engine's client uuid. Returns (token, engine client uuid).
async fn pair_device(h: &Harness, device_id: &str, name: &str, cert: &str) -> (String, String) {
    let r: Value = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&json!({"device_id": device_id, "device_name": name, "moonlight_cert": cert}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = r["request_id"].as_str().unwrap().to_string();
    h.host.approve_pairing(&id).await.unwrap();
    let p: Value = h
        .http
        .get(format!("{}/v1/pair/request/{id}", h.link))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let uuid = h
        .host
        .store()
        .get()
        .devices
        .iter()
        .find(|d| d.device_id == device_id)
        .and_then(|d| d.engine_client_uuid.clone())
        .unwrap();
    (p["token"].as_str().unwrap().to_string(), uuid)
}

/// A Fire TV (HEVC, 7 ms behind the PyroWave frames) and a phone (PyroWave, 3 ms).
async fn two_devices() -> (Harness, String, String, String, String) {
    let h = Harness::new().await;
    let (tv, tv_uuid) = pair_device(&h, "tv-1", "Fire TV", TV_CERT).await;
    let (phone, phone_uuid) = pair_device(&h, "phone-1", "Phone", PHONE_CERT).await;
    h.engine.set_sessions(vec![
        MockSession::new(&tv_uuid, "Fire TV (engine)", TV_IP, "hevc", 1080, 7.0),
        MockSession::new(
            &phone_uuid,
            "Phone (engine)",
            PHONE_IP,
            "pyrowave",
            1440,
            3.0,
        ),
    ]);
    (h, tv, tv_uuid, phone, phone_uuid)
}

async fn status(h: &Harness, token: &str) -> Value {
    h.get(token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn each_device_sees_its_own_latency() {
    let (h, tv, _, phone, _) = two_devices().await;

    let s = status(&h, &tv).await;
    assert_eq!(s["latency_ms"]["host_avg"], 7.0);
    assert_eq!(s["session"]["client_name"], "Fire TV");
    assert_eq!(s["session"]["codec"], "hevc");
    assert_eq!(s["health"], "fair");
    let sessions = s["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    let mine: Vec<&Value> = sessions.iter().filter(|x| x["you"] == true).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["client_name"], "Fire TV");
    assert_eq!(mine[0]["host_latency_ms"]["host_avg"], 7.0);
    // Engine client uuids stay in the Host
    assert!(sessions.iter().all(|x| x.get("client_uuid").is_none()));

    let s = status(&h, &phone).await;
    assert_eq!(s["latency_ms"]["host_avg"], 3.0);
    assert_eq!(s["session"]["client_name"], "Phone");
    assert_eq!(s["session"]["codec"], "pyrowave");
    assert_eq!(s["session"]["height"], 1440);
    assert_eq!(s["health"], "good");
}

#[tokio::test]
async fn a_device_never_sees_another_devices_report() {
    let (h, tv, _, phone, _) = two_devices().await;
    let r = h
        .post(
            &phone,
            "/v1/client/stats",
            json!({"network_ms": 0.6, "decode_ms": 1.2}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = status(&h, &tv).await;
    assert!(s["client"].is_null());
    assert!(s["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["client"].is_null()));
    let s = status(&h, &phone).await;
    assert_eq!(s["client"]["network_ms"], 0.6);
    assert_eq!(s["client"]["device_name"], "Phone");

    // The desktop status keeps every device's own report next to its session
    let d = h.host.status().await;
    let ph = d
        .sessions
        .iter()
        .find(|x| x.client_name == "Phone")
        .unwrap();
    assert_eq!(ph.client.as_ref().unwrap().network_ms, Some(0.6));
    let tv_s = d
        .sessions
        .iter()
        .find(|x| x.client_name == "Fire TV")
        .unwrap();
    assert!(tv_s.client.is_none());
}

/// The next `status` event on a link WebSocket.
async fn next_status<S>(ws: &mut S) -> Value
where
    S: futures_util::Stream<
            Item = Result<
                tokio_tungstenite::tungstenite::Message,
                tokio_tungstenite::tungstenite::Error,
            >,
        > + Unpin,
{
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .expect("event in time")
            .expect("socket open")
            .unwrap();
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["type"] == "status" {
                return v["status"].clone();
            }
        }
    }
}

async fn open_events(
    h: &Harness,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let url = format!("{}/v1/events", h.link.replace("http://", "ws://"));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

#[tokio::test]
async fn status_events_are_per_device_too() {
    // The TV's overlay reads the status from the events socket, not only GET /v1/status
    let (h, tv, _, phone, _) = two_devices().await;
    let mut tv_ws = open_events(&h, &tv).await;
    let mut phone_ws = open_events(&h, &phone).await;
    // The first frame, then a status event from a poll
    for round in 0..2 {
        if round == 1 {
            // The socket sends at most one status a second
            tokio::time::sleep(Duration::from_millis(1000)).await;
            h.host.poll_status().await;
        }
        let s = next_status(&mut tv_ws).await;
        assert_eq!(s["latency_ms"]["host_avg"], 7.0);
        assert_eq!(s["session"]["client_name"], "Fire TV");
        let mine: Vec<&Value> = s["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["you"] == true)
            .collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0]["client_name"], "Fire TV");
        let s = next_status(&mut phone_ws).await;
        assert_eq!(s["latency_ms"]["host_avg"], 3.0);
        assert_eq!(s["session"]["client_name"], "Phone");
    }
}

#[tokio::test]
async fn an_unknown_device_gets_no_latency_while_several_stream() {
    let (h, _, _, _, _) = two_devices().await;
    // Paired the old way (PIN, no certificate): the Host can't tell which stream is its
    let old = h.pair("old-tv").await;
    let s = status(&h, &old).await;
    assert_eq!(s["streaming"], true);
    assert!(s["latency_ms"].is_null());
    assert_eq!(s["health"], "unknown");
    assert!(s["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["you"] == false));
}

#[tokio::test]
async fn the_address_tells_an_unknown_device_apart() {
    let h = Harness::new().await;
    let (_, tv_uuid) = pair_device(&h, "tv-1", "Fire TV", TV_CERT).await;
    let old = h.pair("old-phone").await;
    // The old phone's stream comes from the address its link requests come from
    h.engine.set_sessions(vec![
        MockSession::new(&tv_uuid, "Fire TV", TV_IP, "hevc", 1080, 7.0),
        MockSession::new("UNKNOWN", "Old phone", "127.0.0.1", "pyrowave", 720, 2.5),
    ]);
    let s = status(&h, &old).await;
    assert_eq!(s["latency_ms"]["host_avg"], 2.5);
    assert_eq!(s["session"]["client_name"], "Old phone");
}

#[tokio::test]
async fn a_device_whose_client_isnt_streaming_claims_no_stream() {
    let h = Harness::new().await;
    let (tv, _) = pair_device(&h, "tv-1", "Fire TV", TV_CERT).await;
    // Someone else streams, even from the TV's address: not the TV's stream
    h.engine.set_sessions(vec![MockSession::new(
        "SOMEONE",
        "Other",
        "127.0.0.1",
        "hevc",
        720,
        9.0,
    )]);
    let s = status(&h, &tv).await;
    assert_eq!(s["streaming"], true);
    assert!(s["latency_ms"].is_null());
    assert_eq!(s["sessions"][0]["you"], false);
}

#[tokio::test]
async fn an_older_engine_with_one_session_works_as_before() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.set_streaming(true);
    let s = status(&h, &token).await;
    // No per-session figures: the total is the only session's own
    assert_eq!(s["latency_ms"]["host_avg"], 2.57);
    assert_eq!(s["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(s["sessions"][0]["you"], true);
}

#[tokio::test]
async fn quit_ends_only_the_asking_devices_stream() {
    let (h, tv, tv_uuid, phone, phone_uuid) = two_devices().await;
    // A v1.6 TV sends an empty object (or nothing)
    let r = h
        .post(&phone, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "device"}));
    {
        let st = h.engine.state.lock().unwrap();
        assert_eq!(st.disconnects, vec![phone_uuid.clone()]);
        assert_eq!(st.closes, 0);
        assert!(st.streaming);
    }
    // The last device's Quit ends the app, as before
    let r = h
        .http
        .post(format!("{}/v1/session/quit", h.link))
        .bearer_auth(&tv)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "all"}));
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 1);
    assert_eq!(st.disconnects, vec![phone_uuid]);
    assert!(!st.disconnects.contains(&tv_uuid));
}

#[tokio::test]
async fn a_device_connecting_during_a_quit_keeps_its_stream() {
    let (h, tv, tv_uuid, _, phone_uuid) = two_devices().await;
    // Pyrovision Host sees the TV alone; the phone connects before the engine decides
    let phone_session = h
        .engine
        .state
        .lock()
        .unwrap()
        .sessions
        .as_mut()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(phone_session.uuid, phone_uuid);
    h.engine.state.lock().unwrap().arrives_before_close = Some(phone_session);
    let r = h
        .post(&tv, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "device"}));
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 0);
    assert_eq!(st.closes_for_one, vec![tv_uuid]);
    assert!(st.streaming);
    let left: Vec<&str> = st
        .sessions
        .as_ref()
        .unwrap()
        .iter()
        .map(|s| s.uuid.as_str())
        .collect();
    assert_eq!(left, [phone_uuid.as_str()]);
}

#[tokio::test]
async fn a_poll_during_a_devices_quit_logs_it_as_that_quit() {
    // The engine drops the stream first, then waits for the app's end: a poll in between
    let (h, tv, tv_uuid, _, _) = two_devices().await;
    h.engine
        .state
        .lock()
        .unwrap()
        .sessions
        .as_mut()
        .unwrap()
        .retain(|s| s.uuid == tv_uuid);
    h.host.poll_status().await;
    h.engine.state.lock().unwrap().close_answer_delay = Some(std::time::Duration::from_millis(600));
    let quit = {
        let r = h.post(&tv, "/v1/session/quit", json!({}));
        tokio::spawn(async move { r.send().await.unwrap() })
    };
    // The close has ended the stream but not answered yet
    for _ in 0..50 {
        if !h.engine.state.lock().unwrap().streaming {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    h.host.poll_status().await;
    let r = quit.await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "all"}));
    let log = std::fs::read_to_string(h.state_dir.join("sessions.jsonl")).unwrap();
    let line: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(line["outcome"], "disconnect", "{log}");
}

#[tokio::test]
async fn quit_all_ends_everyone() {
    let (h, tv, _, _, _) = two_devices().await;
    let r = h
        .post(&tv, "/v1/session/quit", json!({"all": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "all"}));
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 1);
    assert!(st.disconnects.is_empty());
}

#[tokio::test]
async fn quit_from_a_device_that_cant_be_told_apart_ends_nothing() {
    let (h, _, _, _, _) = two_devices().await;
    let old = h.pair("old-tv").await;
    let r = h
        .post(&old, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "conflict");
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 0);
    assert!(st.disconnects.is_empty());
}

/// v1.13 `POST /v1/session/focus`: as Quit, only for a device whose own stream the Host
/// finds.
#[tokio::test]
async fn focus_from_a_device_that_cant_be_told_apart_is_a_conflict() {
    let (h, _, _, _, _) = two_devices().await;
    let old = h.pair("old-tv").await;
    let before = h.fake.log();
    for window in ["current", "next"] {
        let r = h
            .post(&old, "/v1/session/focus", json!({ "window": window }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409, "{window}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "conflict");
    }
    assert_eq!(h.fake.log(), before);
}

#[tokio::test]
async fn quit_from_a_device_that_isnt_streaming_ends_nothing_unless_all() {
    let h = Harness::new().await;
    let (tv, _) = pair_device(&h, "tv-1", "Fire TV", TV_CERT).await;
    let (_, phone_uuid) = pair_device(&h, "phone-1", "Phone", PHONE_CERT).await;
    // Only the phone streams; the TV sits on Home. Its plain quit used to end the phone's
    // stream and the app with one other device, and nothing with two.
    h.engine.set_sessions(vec![MockSession::new(
        &phone_uuid,
        "Phone (engine)",
        PHONE_IP,
        "pyrowave",
        1440,
        3.0,
    )]);
    let r = h
        .post(&tv, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "conflict");
    {
        let st = h.engine.state.lock().unwrap();
        assert_eq!(st.closes, 0);
        assert!(st.disconnects.is_empty());
        assert!(st.streaming);
    }
    // Home's Quit asks for everyone: the phone's stream and the app end
    let r = h
        .post(&tv, "/v1/session/quit", json!({"all": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "all"}));
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 1);
    assert!(st.disconnects.is_empty());
}

#[tokio::test]
async fn quit_rejects_a_bad_body() {
    let (h, tv, _, _, _) = two_devices().await;
    let r = h
        .http
        .post(format!("{}/v1/session/quit", h.link))
        .bearer_auth(&tv)
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
}

#[tokio::test]
async fn the_desktop_lists_every_device_and_disconnects_one() {
    let (h, _, tv_uuid, _, phone_uuid) = two_devices().await;
    let s = h.host.status().await;
    assert!(s.streaming);
    let names: Vec<&str> = s.sessions.iter().map(|x| x.client_name.as_str()).collect();
    assert_eq!(names, ["Fire TV", "Phone"]);
    assert_eq!(s.sessions[0].client_uuid.as_deref(), Some(tv_uuid.as_str()));
    assert_eq!(
        s.sessions[1].host_latency_ms.as_ref().unwrap().host_avg,
        3.0
    );
    assert_eq!(s.streaming_to().as_deref(), Some("Fire TV and Phone"));

    h.host.disconnect(&phone_uuid).await.unwrap();
    {
        let st = h.engine.state.lock().unwrap();
        assert_eq!(st.disconnects, vec![phone_uuid.clone()]);
        assert_eq!(st.closes, 0);
    }
    let s = h.host.status().await;
    assert_eq!(s.streaming_to().as_deref(), Some("Fire TV"));
    // Gone already
    assert!(h.host.disconnect(&phone_uuid).await.is_err());
    // "End for everyone"
    h.host.quit().await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().closes, 1);
}

#[tokio::test]
async fn a_switch_says_how_many_devices_it_applies_to() {
    let (h, tv, _, _, _) = two_devices().await;
    h.host.poll_status().await;
    let r = h
        .post(
            &tv,
            "/v1/sources/select",
            json!({"kind": "display", "id": GIGA_ID}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["devices"], 2);
    assert_eq!(v["source"]["id"], GIGA_ID);
}

#[tokio::test]
async fn a_pin_pairing_notes_the_engine_client() {
    let h = Harness::new().await;
    let token = h.pair_tv("pin-tv").await;
    h.engine.add_pairing_with_cert(
        "0123456789abcdef0123456789abcdef",
        "roth",
        "127.0.0.1",
        TV_CERT_SHA256,
    );
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let uuid = h
        .host
        .store()
        .get()
        .devices
        .iter()
        .find(|d| d.device_id == "pin-tv")
        .and_then(|d| d.engine_client_uuid.clone())
        .expect("the PIN pairing's client is noted");
    // ... so its stream is told apart even from another address
    h.engine.set_sessions(vec![
        MockSession::new("SOMEONE", "Other", PHONE_IP, "hevc", 720, 9.0),
        MockSession::new(&uuid, "Couch", TV_IP, "hevc", 1080, 4.0),
    ]);
    let s = status(&h, &token).await;
    assert_eq!(s["latency_ms"]["host_avg"], 4.0);
}

fn info(uuid: &str, w: u32, h: u32) -> EngineSessionInfo {
    EngineSessionInfo {
        client_uuid: uuid.into(),
        state: "running".into(),
        width: w,
        height: h,
        ..Default::default()
    }
}

#[test]
fn match_tv_follows_the_device_that_asked_else_the_largest() {
    let list = [info("tv", 1920, 1080), info("phone", 2560, 1440)];
    assert_eq!(
        match_tv_session(&list, Some("tv")).unwrap().client_uuid,
        "tv"
    );
    assert_eq!(match_tv_session(&list, None).unwrap().client_uuid, "phone");
    assert_eq!(
        match_tv_session(&list, Some("gone")).unwrap().client_uuid,
        "phone"
    );
    assert!(match_tv_session(&[], None).is_none());
}

/// Settings with one device whose link is encrypted and one on plain HTTP.
fn encrypted_and_plain() -> Store {
    let device = |id: &str, link_tls: bool| PairedDevice {
        device_id: id.into(),
        device_name: id.into(),
        token_sha256: "a".repeat(64),
        paired_at: 1,
        last_seen: 2,
        engine_client_uuid: None,
        client_cert_sha256: None,
        network_test: None,
        screen: None,
        knows_screen: false,
        display: None,
        app: None,
        last_address: None,
        link_tls,
        pair_again: false,
    };
    Store::memory(HostConfig {
        devices: vec![device("tv-1", true), device("tv-old", false)],
        ..Default::default()
    })
}

/// (device, encrypted, pair_again) as the window reads them.
fn link_labels(h: &Harness) -> Vec<(String, bool, bool)> {
    let v = serde_json::to_value(h.host.devices()).unwrap();
    let mut out: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["device_id"].as_str().unwrap().to_string(),
                d["encrypted"].as_bool().unwrap(),
                d["pair_again"].as_bool().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn device_view_shows_encryption() {
    let h = Harness::with_store(encrypted_and_plain(), |_| {}).await;
    assert_eq!(
        link_labels(&h),
        [
            ("tv-1".to_string(), true, false),
            ("tv-old".to_string(), false, false)
        ]
    );
}

#[tokio::test]
async fn reset_marks_encrypted_devices_pair_again() {
    let h = Harness::with_store(encrypted_and_plain(), |_| {}).await;
    let before = h.host.link_identity().spki_sha256;
    h.host.reset_link_identity().unwrap();
    assert_ne!(h.host.link_identity().spki_sha256, before);
    assert_eq!(
        link_labels(&h),
        [
            ("tv-1".to_string(), true, true),
            ("tv-old".to_string(), false, false)
        ]
    );
}
