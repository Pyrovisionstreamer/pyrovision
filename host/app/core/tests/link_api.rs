//! The Pyrovision link API: auth, pairing, LAN-only, endpoints.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::*;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
async fn hello_needs_no_auth() {
    let h = Harness::new().await;
    let v: Value = h
        .http
        .get(format!("{}/v1/hello", h.link))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["api"], 1);
    assert_eq!(v["name"], "testpc");
    assert_eq!(v["id"].as_str().unwrap().len(), 36);
    assert!(v["version"].is_string());
}

#[tokio::test]
async fn endpoints_need_a_known_token() {
    let h = Harness::new().await;
    for path in ["/v1/status", "/v1/sources", "/v1/events"] {
        let r = h
            .http
            .get(format!("{}{path}", h.link))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path}");
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["error"], "missing_token");
        assert!(v["message"].is_string());
    }
    let r = h.get(&"ab".repeat(32), "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 401);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"], "unknown_token");
    let r = h.get("short", "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .post(
            "nope",
            "/v1/sources/select",
            json!({"kind": "display", "id": LG_ID}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn pairing_flow() {
    let h = Harness::new().await;
    let r: Value = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&json!({"device_id": "tv-123", "device_name": "Living room Fire TV"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = r["request_id"].as_str().unwrap().to_string();
    let code = r["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 4);
    assert_eq!(r["expires_in"], 300);

    // The desktop sees the request with the same code.
    let pending = h.host.pending_pairings();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].code, code);
    assert_eq!(pending[0].device_name, "Living room Fire TV");

    let poll = |id: String| {
        let h = &h;
        async move {
            h.http
                .get(format!("{}/v1/pair/request/{id}", h.link))
                .send()
                .await
                .unwrap()
        }
    };
    let p: Value = poll(id.clone()).await.json().await.unwrap();
    assert_eq!(p, json!({"status": "pending"}));

    h.host.approve_pairing(&id).await.unwrap();
    let p: Value = poll(id.clone()).await.json().await.unwrap();
    assert_eq!(p["status"], "approved");
    let token = p["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
    // The token is returned once.
    assert_eq!(poll(id.clone()).await.status(), 404);
    assert_eq!(poll("unknown".into()).await.status(), 404);

    // Only a hash is stored.
    let cfg = h.host.store().get();
    assert_eq!(cfg.devices.len(), 1);
    assert_ne!(cfg.devices[0].token_sha256, token);
    assert_eq!(
        cfg.devices[0].token_sha256,
        pyrovision_host_core::util::sha256_hex(token.as_bytes())
    );

    let r = h.get(&token, "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 200);

    // Unpairing revokes the token.
    h.host.unpair("tv-123").await.unwrap();
    let r = h.get(&token, "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn pairing_deny_limits_and_bad_bodies() {
    let h = Harness::new().await;
    let req = |dev: String| {
        let h = &h;
        async move {
            h.http
                .post(format!("{}/v1/pair/request", h.link))
                .json(&json!({"device_id": dev, "device_name": "TV"}))
                .send()
                .await
                .unwrap()
        }
    };
    // One address holds one pending request: each new one replaces the last (the list never
    // fills from one address); six a minute, then 409
    let mut last = Value::Null;
    let mut first = Value::Null;
    for i in 0..6 {
        let r = req(format!("tv-{i}")).await;
        assert_eq!(r.status(), 200, "request {i}");
        last = r.json().await.unwrap();
        if i == 0 {
            first = last.clone();
        }
        assert_eq!(h.host.pending_pairings().len(), 1, "request {i}");
    }
    // The replaced request polls 404, as an unknown one (review 4 L6)
    let replaced = first["request_id"].as_str().unwrap();
    let r = h
        .http
        .get(format!("{}/v1/pair/request/{replaced}", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = req("tv-6".into()).await;
    assert_eq!(r.status(), 409);
    let v = r.json::<Value>().await.unwrap();
    assert_eq!(v["error"], "conflict");
    assert_eq!(
        v["message"],
        "Too many pairing requests. Wait a minute and try again."
    );

    let id = last["request_id"].as_str().unwrap();
    h.host.deny_pairing(id).unwrap();
    let p: Value = h
        .http
        .get(format!("{}/v1/pair/request/{id}", h.link))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p, json!({"status": "denied"}));

    let r = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let v = r.json::<Value>().await.unwrap();
    assert_eq!(v["error"], "bad_request");
    // The sentence only: the parser's message stays in the log
    assert_eq!(
        v["message"],
        "Pyrovision Host couldn't read the request. Update the app on this device."
    );
}

#[tokio::test]
async fn answers_the_lan_only() {
    let h = Harness::new().await;
    let app = pyrovision_host_core::link::router(h.host.clone());
    let call = |ip: &str| {
        let addr: SocketAddr = format!("{ip}:5555").parse().unwrap();
        let mut req = Request::builder()
            .uri("/v1/hello")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        app.clone().oneshot(req)
    };
    for ok in [
        "127.0.0.1",
        "192.168.7.238",
        "10.0.0.5",
        "172.20.1.1",
        "169.254.9.9",
        "[fe80::1]",
        "[::ffff:192.168.7.2]",
    ] {
        assert_eq!(call(ok).await.unwrap().status(), 200, "{ok}");
    }
    for bad in ["8.8.8.8", "100.100.1.1", "[2001:db8::1]"] {
        let r = call(bad).await.unwrap();
        assert_eq!(r.status(), 403, "{bad}");
        let body = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"], "forbidden");
    }
}

#[tokio::test]
async fn status_reflects_the_engine() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s["streaming"], false);
    assert_eq!(s["engine"]["running"], true);
    assert_eq!(s["engine"]["state"], "running");
    assert_eq!(s["engine"]["version"], "2026.914.233613-pyrovision.1");
    assert_eq!(s["session"], Value::Null);
    assert_eq!(s["source"], Value::Null);
    assert_eq!(s["latency_ms"], Value::Null);
    assert_eq!(s["health"], "unknown");

    h.engine.set_streaming(true);
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s["streaming"], true);
    assert_eq!(s["session"]["client_name"], "Living room Fire TV");
    assert_eq!(s["session"]["app"], "Desktop");
    assert_eq!(s["session"]["codec"], "hevc");
    assert_eq!(s["session"]["bitrate_kbps"], 30988);
    assert_eq!(s["session"]["fps"], 60);
    assert_eq!(s["latency_ms"]["host_avg"], 2.57);
    assert_eq!(s["latency_ms"]["host_max"], 4.9);
    assert_eq!(s["health"], "good");
    // The engine streams DP-1, which is the LG.
    assert_eq!(s["source"], json!({"kind": "display", "id": LG_ID}));

    // Engine down: still answers, running false.
    let h2 = Harness::new().await;
    let t2 = h2.pair("tv2").await;
    h2.engine.stop().await;
    let s: Value = h2
        .get(&t2, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s["engine"]["running"], false);
    assert_eq!(s["engine"]["state"], "unreachable");
    assert_eq!(s["streaming"], false);
}

#[tokio::test]
async fn monitors_keep_their_numbers_and_renames_reset_to_them() {
    use pyrovision_host_core::model::{Monitor, Window};
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let names = |s: &Value| -> Vec<(String, String)> {
        s["displays"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                (
                    d["connector"].as_str().unwrap().to_string(),
                    d["name"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let sources = || async {
        h.get(&token, "/v1/sources")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    assert_eq!(
        names(&sources().await),
        [
            ("DP-2".into(), "Monitor 1".into()),
            ("DP-1".into(), "Monitor 2".into())
        ]
    );

    // Unplug the left monitor and plug a new one in on the right: it is Monitor 3, and the
    // LG stays Monitor 2.
    let giga = {
        let mut st = h.fake.state.lock().unwrap();
        let giga = st
            .monitors
            .iter()
            .find(|m| m.connector == "DP-2")
            .cloned()
            .unwrap();
        st.monitors.retain(|m| m.connector != "DP-2");
        st.monitors.push(Monitor {
            connector: "HDMI-A-1".into(),
            make: "Dell Inc.".into(),
            model: "DELL U2720Q".into(),
            serial: "X1".into(),
            width: 2560,
            height: 1440,
            refresh: 60.0,
            x: 5120,
            ..Default::default()
        });
        giga
    };
    assert_eq!(
        names(&sources().await),
        [
            ("DP-1".into(), "Monitor 2".into()),
            ("HDMI-A-1".into(), "Monitor 3".into())
        ]
    );

    // The first one comes back, still Monitor 1.
    h.fake.state.lock().unwrap().monitors.push(giga);
    let s = sources().await;
    assert_eq!(names(&s)[0], ("DP-2".into(), "Monitor 1".into()));

    // A rename wins; an empty name goes back to the number.
    let path = format!(
        "/v1/displays/{}/name",
        pyrovision_host_core::util::encode_segment(LG_ID)
    );
    for (name, expect) in [("Big LG", "Big LG"), ("", "Monitor 2")] {
        let r = h
            .http
            .put(format!("{}{path}", h.link))
            .bearer_auth(&token)
            .json(&json!({ "name": name }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.json::<Value>().await.unwrap()["name"], expect);
    }

    // Programs carry the app's name; the window title stays alongside.
    h.fake.add_window(Window {
        id: "win:0x2001".into(),
        title: "#politics | Pub Light - Discord".into(),
        app: "discord".into(),
        app_name: "Discord".into(),
        monitor: "DP-1".into(),
        workspace: "1".into(),
        pid: 2001,
        ..Default::default()
    });
    let s = sources().await;
    let p = s["programs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "win:0x2001")
        .unwrap();
    assert_eq!(p["name"], "Discord");
    assert_eq!(p["title"], "#politics | Pub Light - Discord");
}

#[tokio::test]
async fn sources_list_names_and_hidden_displays() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let s: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let displays = s["displays"].as_array().unwrap();
    assert_eq!(displays.len(), 2);
    // Sorted left to right: the Gigabyte is at x=0.
    assert_eq!(displays[0]["id"], GIGA_ID);
    // Named by position the first time they are seen; the hardware is the second line.
    assert_eq!(displays[0]["name"], "Monitor 1");
    assert_eq!(displays[0]["model"], "Gigabyte G32QC");
    assert_eq!(displays[1]["name"], "Monitor 2");
    assert_eq!(displays[1]["model"], "LG UltraGear");
    assert_eq!(displays[1]["connector"], "DP-1");
    assert_eq!(displays[1]["width"], 2560);
    assert_eq!(displays[1]["refresh"], 164.958);
    assert_eq!(displays[1]["active"], false);
    assert_eq!(
        displays[1]["thumbnail"],
        "/v1/thumbnails/display/edid%3ALG%20Electronics%3ALG%20ULTRAGEAR%3A521MXQPR8846"
    );
    let programs = s["programs"].as_array().unwrap();
    assert_eq!(programs.len(), 4);
    assert_eq!(programs[1]["id"], "win:0x1002");
    assert_eq!(programs[0]["name"], "Steam");
    assert_eq!(programs[1]["name"], "Star Wars Episode I: Racer"); // a Steam game: the title
    assert_eq!(programs[1]["title"], "Star Wars Episode I: Racer");
    assert_eq!(programs[2]["name"], "Firefox");
    assert_eq!(programs[3]["name"], "Alacritty");
    assert_eq!(programs[3]["title"], "Terminal");
    assert_eq!(programs[1]["app"], "steam_app_808910");
    assert_eq!(
        programs[1]["thumbnail"],
        "/v1/thumbnails/program/win%3A0x1002"
    );
    assert_eq!(
        s["screen"],
        json!({"width": 1920, "height": 1080, "refresh": 120,
               "presets": [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]],
               // v1.10: no stream, so no screen yet; this device gets its own size
               "active": false, "mode": null, "policy": "match"})
    );

    // Rename from the TV; the path id is percent-encoded.
    let path = format!(
        "/v1/displays/{}/name",
        pyrovision_host_core::util::encode_segment(LG_ID)
    );
    let r = h
        .http
        .put(format!("{}{path}", h.link))
        .bearer_auth(&token)
        .json(&json!({"name": "Big LG"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let d: Value = r.json().await.unwrap();
    assert_eq!(d["name"], "Big LG");
    assert_eq!(d["id"], LG_ID);
    let r = h
        .http
        .put(format!("{}{path}", h.link))
        .bearer_auth(&token)
        .json(&json!({"name": "x".repeat(41)}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = h
        .http
        .put(format!("{}/v1/displays/edid%3Anope/name", h.link))
        .bearer_auth(&token)
        .json(&json!({"name": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);

    // Hidden displays are left out for the TV.
    h.host.set_display_hidden(GIGA_ID, true).await.unwrap();
    let s: Value = h
        .get(&token, "/v1/sources")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let displays = s["displays"].as_array().unwrap();
    assert_eq!(displays.len(), 1);
    assert_eq!(displays[0]["name"], "Big LG");

    // An empty name restores the default.
    let r: Value = h
        .http
        .put(format!("{}{path}", h.link))
        .bearer_auth(&token)
        .json(&json!({"name": ""}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["name"], "Monitor 2");
}

#[tokio::test]
async fn thumbnails_are_jpeg_and_uncached() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .get(&token, "/v1/thumbnails/program/win%3A0x1002")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/jpeg");
    assert_eq!(r.headers()["cache-control"], "no-store");
    let b = r.bytes().await.unwrap();
    assert_eq!(&b[..2], &[0xFF, 0xD8]);
    let r = h
        .get(
            &token,
            &format!(
                "/v1/thumbnails/display/{}",
                pyrovision_host_core::util::encode_segment(LG_ID)
            ),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    for bad in [
        "/v1/thumbnails/program/win%3A0xdead",
        "/v1/thumbnails/bogus/x",
    ] {
        assert_eq!(
            h.get(&token, bad).send().await.unwrap().status(),
            404,
            "{bad}"
        );
    }
}

async fn next<S>(ws: &mut S) -> Value
where
    S: futures_util::Stream<
            Item = Result<
                tokio_tungstenite::tungstenite::Message,
                tokio_tungstenite::tungstenite::Error,
            >,
        > + Unpin,
{
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("event in time")
        .expect("socket open")
        .unwrap();
    match msg {
        tokio_tungstenite::tungstenite::Message::Text(t) => {
            serde_json::from_str::<Value>(&t).unwrap()
        }
        other => json!({"other": format!("{other:?}")}),
    }
}

#[tokio::test]
async fn events_socket_and_unpair() {
    let h = Harness::new().await;
    let token = h.pair("tv-ws").await;
    let url = format!("{}/v1/events", h.link.replace("http://", "ws://"));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();

    let first = next(&mut ws).await;
    assert_eq!(first["type"], "status");
    assert_eq!(first["status"]["streaming"], false);

    h.host.rename_display(LG_ID, "Big LG").await.unwrap();
    assert_eq!(next(&mut ws).await, json!({"type": "sources"}));

    h.host.unpair("tv-ws").await.unwrap();
    assert_eq!(next(&mut ws).await, json!({"type": "unpaired"}));
    // Then the socket closes.
    let end = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .unwrap();
    assert!(matches!(
        end,
        None | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_))
    ));
}

#[tokio::test]
async fn quit_needs_a_session() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let r = h
        .post(&token, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "no_session");
    h.engine.set_streaming(true);
    let r = h
        .post(&token, "/v1/session/quit", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ended": "all"}));
    let st = h.engine.state.lock().unwrap();
    assert_eq!(st.closes, 1);
}

/// v1.13 `POST /v1/session/focus`: a paired device with a stream (409 without one, as
/// Quit), a readable body (400), and the token Quit needs (401).
#[tokio::test]
async fn session_focus_needs_a_stream_a_body_and_a_token() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    for window in ["current", "next"] {
        let r = h
            .post(&token, "/v1/session/focus", json!({ "window": window }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409, "{window}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "no_session");
    }
    h.engine.set_streaming(true);
    for body in [
        json!({}),
        json!({"window": "left"}),
        json!({"window": 1}),
        json!(["next"]),
    ] {
        let r = h
            .post(&token, "/v1/session/focus", body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{body}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "bad_request");
    }
    for raw in ["", "window=next"] {
        let r = h
            .http
            .post(format!("{}/v1/session/focus", h.link))
            .bearer_auth(&token)
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{raw:?}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "bad_request");
    }
    let r = h
        .http
        .post(format!("{}/v1/session/focus", h.link))
        .json(&json!({"window": "current"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "missing_token");
    for path in ["/v1/session/focus", "/v1/session/quit"] {
        let r = h
            .post(&"ab".repeat(32), path, json!({"window": "current"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "unknown_token");
    }
}

#[tokio::test]
async fn unknown_paths_are_json_404() {
    let h = Harness::new().await;
    let r = h
        .http
        .get(format!("{}/v2/nothing", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "not_found");
}

// ------------------------------------------------------------ v1.1: single pairing

const PAIR_A: &str = "0123456789abcdef0123456789abcdef";
const PAIR_B: &str = "fedcba9876543210fedcba9876543210";

#[tokio::test]
async fn moonlight_pin_goes_to_the_pairing_from_the_tvs_address() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    // Ours (the link sees the TV as 127.0.0.1) is older than another client's.
    h.engine.add_pairing(PAIR_A, "roth", "::ffff:127.0.0.1");
    h.engine.add_pairing(PAIR_B, "roth", "192.0.2.77");
    let r = h
        .post(
            &token,
            "/v1/moonlight/pin",
            json!({"pin": "1234", "name": "Couch TV"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"paired": true}));
    let s = h.engine.state.lock().unwrap();
    assert_eq!(
        s.pins,
        vec![(PAIR_A.into(), "1234".into(), "Couch TV".into())]
    );
    assert_eq!(s.pairings.len(), 1);
}

#[tokio::test]
async fn moonlight_pin_falls_back_to_the_newest_and_the_device_name() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.76");
    h.engine.add_pairing(PAIR_B, "roth", "192.0.2.77");
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "0042"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = h.engine.state.lock().unwrap();
    assert_eq!(
        s.pins,
        vec![(PAIR_B.into(), "0042".into(), "Living room Fire TV".into())]
    );
}

#[tokio::test]
async fn moonlight_pin_skips_a_stale_pairing_from_the_same_tv() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    // The TV was killed mid-pairing: its old pairing is still pending. The new
    // attempt's pairing reaches the engine just after the PIN.
    h.engine.add_pairing(PAIR_A, "roth", "127.0.0.1");
    let engine = h.engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        engine.add_pairing(PAIR_B, "roth", "127.0.0.1");
    });
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "4321"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = h.engine.state.lock().unwrap();
    assert_eq!(s.pins.len(), 1);
    assert_eq!(s.pins[0].0, PAIR_B);
    assert_eq!(s.cancels, vec![PAIR_A.to_string()]);
    assert!(s.pairings.is_empty());
}

#[tokio::test]
async fn moonlight_pin_takes_the_newest_of_two_pending_from_the_same_tv() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    const PAIR_C: &str = "00112233445566778899aabbccddeeff";
    // Both already pending when the PIN arrives, plus another client's newer one.
    h.engine.add_pairing(PAIR_A, "roth", "127.0.0.1");
    h.engine.add_pairing(PAIR_B, "roth", "::ffff:127.0.0.1");
    h.engine.add_pairing(PAIR_C, "roth", "192.0.2.77");
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "4321"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = h.engine.state.lock().unwrap();
    assert_eq!(
        s.pins,
        vec![(PAIR_B.into(), "4321".into(), "Living room Fire TV".into())]
    );
    // The older one from the TV is cleared; the other client's is left alone.
    assert_eq!(s.cancels, vec![PAIR_A.to_string()]);
    assert_eq!(s.pairings.len(), 1);
    assert_eq!(s.pairings[0].id, PAIR_C);
}

#[test]
fn pick_pairing_prefers_address_then_name_then_newest() {
    use pyrovision_host_core::engine::EnginePairing;
    use pyrovision_host_core::host::pick_pairing;
    let p = |id: &str, name: &str, addr: &str| EnginePairing {
        id: id.into(),
        name: name.into(),
        address: addr.into(),
    };
    let list = vec![
        p("a", "Couch TV", "192.0.2.5"),
        p("b", "roth", "[2001:db8::1]"),
        p("c", "roth", "192.0.2.9"),
    ];
    let ip = |s: &str| Some(s.parse().unwrap());
    assert_eq!(pick_pairing(&list, ip("2001:db8::1"), "x").unwrap().id, "b");
    assert_eq!(
        pick_pairing(&list, ip("::ffff:192.0.2.9"), "x").unwrap().id,
        "c"
    );
    assert_eq!(
        pick_pairing(&list, ip("198.51.100.1"), "Couch TV")
            .unwrap()
            .id,
        "a"
    );
    assert_eq!(pick_pairing(&list, None, "x").unwrap().id, "c");
    assert!(pick_pairing(&[], None, "x").is_none());
}

#[tokio::test]
async fn moonlight_pin_waits_for_the_pairing_to_show_up() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    let engine = h.engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        engine.add_pairing(PAIR_A, "roth", "127.0.0.1");
    });
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "9876"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().pins[0].0, PAIR_A);
}

#[tokio::test]
async fn moonlight_pin_errors() {
    let h = Harness::new().await;
    let token = h.pair("tv-pin").await;
    let call = |body: Value| {
        let h = &h;
        let token = token.clone();
        async move {
            let r = h
                .post(&token, "/v1/moonlight/pin", body)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            let v: Value = r.json().await.unwrap();
            (status, v["error"].as_str().unwrap_or("").to_string())
        }
    };
    for bad in [
        json!({"pin": "12a4"}),
        json!({"pin": "12345"}),
        json!({"pin": ""}),
        json!({"name": "x"}),
        json!({"pin": 1234}),
    ] {
        assert_eq!(
            call(bad.clone()).await,
            (400, "bad_request".into()),
            "{bad}"
        );
    }
    let long = "x".repeat(129);
    assert_eq!(
        call(json!({"pin": "1234", "name": long})).await,
        (400, "bad_request".into())
    );
    // Nothing pending within the wait.
    let started = std::time::Instant::now();
    assert_eq!(
        call(json!({"pin": "1234"})).await,
        (409, "no_pending_pairing".into())
    );
    assert!(started.elapsed() >= Duration::from_millis(500));
    // Wrong PIN: the engine says the pairing didn't complete.
    h.engine.state.lock().unwrap().expected_pin = Some("1111".into());
    h.engine.add_pairing(PAIR_A, "roth", "127.0.0.1");
    assert_eq!(
        call(json!({"pin": "2222"})).await,
        (409, "pairing_failed".into())
    );
    // An engine without the pairing API.
    h.engine.state.lock().unwrap().no_pin_api = true;
    assert_eq!(
        call(json!({"pin": "1234"})).await,
        (502, "engine_unavailable".into())
    );
    // Auth is required.
    let r = h
        .post("nope", "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

// ------------------------------------------------------------ v1.1: client stats

#[tokio::test]
async fn client_stats_show_in_status_while_streaming() {
    let h = Harness::new().await;
    let token = h.pair("tv-stats").await;
    h.engine.set_streaming(true);
    let body = json!({"network_ms": 1.0, "network_var_ms": 0.5, "decode_ms": 2.7,
                      "frames_dropped_pct": 0.0, "bitrate_kbps": 40000, "future_field": "x"});
    let r = h
        .post(&token, "/v1/client/stats", body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({}));

    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        s["client"],
        json!({"device_name": "Living room Fire TV", "network_ms": 1.0, "network_var_ms": 0.5,
               "decode_ms": 2.7, "frames_dropped_pct": 0.0, "bitrate_kbps": 40000.0,
               // v1.5 fields the report left out are null
               "received_fps": null, "rendered_fps": null, "decoder": null, "idr_count": null,
               "wifi_rssi_dbm": null, "pacing": null, "display_hz": null, "bitrate_control": null})
    );

    assert_eq!(s["latency_ms"]["host_avg"], 2.57);

    // Partial reports are fine; the latest one wins.
    let r = h
        .post(
            &token,
            "/v1/client/stats",
            json!({"decode_ms": 3.1, "network_ms": null}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s["client"]["decode_ms"], 3.1);
    assert!(s["client"]["network_ms"].is_null());

    // Reports expire (5 s in the app, 400 ms in tests).
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(s["client"].is_null());
}

#[tokio::test]
async fn client_stats_not_streaming_and_bad_bodies() {
    let h = Harness::new().await;
    let token = h.pair("tv-stats").await;
    let r = h
        .post(&token, "/v1/client/stats", json!({"decode_ms": 2.0}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!s["streaming"].as_bool().unwrap());
    assert!(s["client"].is_null());

    for bad in [
        json!({"decode_ms": -1.0}),
        json!({"network_ms": "fast"}),
        json!([1, 2]),
    ] {
        let r = h
            .post(&token, "/v1/client/stats", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "bad_request");
    }
    let r = h
        .post("nope", "/v1/client/stats", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

// ------------------------------------------------------------ v1.5: more client stats

#[tokio::test]
async fn client_stats_v15_fields_round_trip_and_validate() {
    let h = Harness::new().await;
    let token = h.pair("tv-stats").await;
    h.engine.set_streaming(true);
    let body = json!({"network_ms": 3.0, "bitrate_kbps": 44000,
                      "received_fps": 59.9, "rendered_fps": 59.8,
                      "decoder": "OMX.amlogic.hevc.decoder.awesome2", "idr_count": 7,
                      "wifi_rssi_dbm": -52, "pacing": "latency", "display_hz": 60.0,
                      "bitrate_control": "live"});
    let r = h
        .post(&token, "/v1/client/stats", body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s: Value = h
        .get(&token, "/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let c = &s["client"];
    assert_eq!(c["received_fps"], 59.9);
    assert_eq!(c["rendered_fps"], 59.8);
    assert_eq!(c["decoder"], "OMX.amlogic.hevc.decoder.awesome2");
    assert_eq!(c["idr_count"], 7);
    assert_eq!(c["wifi_rssi_dbm"], -52.0);
    assert_eq!(c["pacing"], "latency");
    assert_eq!(c["display_hz"], 60.0);
    assert_eq!(c["bitrate_control"], "live");

    let long = "x".repeat(129);
    for bad in [
        json!({"wifi_rssi_dbm": 5}),
        json!({"wifi_rssi_dbm": -200}),
        json!({"received_fps": -1.0}),
        json!({"idr_count": -1}),
        json!({"idr_count": 1.5}),
        json!({"decoder": long}),
        json!({"pacing": "a\nb"}),
        json!({"bitrate_control": 3}),
    ] {
        let r = h
            .post(&token, "/v1/client/stats", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
    }
    // a v1.4 report (no v1.5 fields) still works
    let r = h
        .post(&token, "/v1/client/stats", json!({"decode_ms": 2.0}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

// ------------------------------------------------------------ v1.6: clock sync

#[tokio::test]
async fn time_needs_a_known_token() {
    let h = Harness::new().await;
    let r = h
        .http
        .get(format!("{}/v1/time", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = h.get(&"ab".repeat(32), "/v1/time").send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn time_answers_the_monotonic_clock() {
    use pyrovision_host_core::link::{monotonic_ns, MONOTONIC_CLOCK};
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let mut last_tx = 0u64;
    for _ in 0..10 {
        let before = monotonic_ns();
        let v: Value = h
            .get(&token, "/v1/time")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let after = monotonic_ns();
        let rx = v["mono_ns_rx"].as_u64().unwrap();
        let tx = v["mono_ns_tx"].as_u64().unwrap();
        // The same clock as this process's CLOCK_MONOTONIC (the engine's steady_clock): the
        // host's two times sit inside the client's request window, in order.
        assert!(
            before <= rx && rx <= tx && tx <= after,
            "{before} {rx} {tx} {after}"
        );
        assert!(rx >= last_tx);
        last_tx = tx;
        assert_eq!(v["clock"], MONOTONIC_CLOCK);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn monotonic_ns_is_clock_monotonic() {
    // /proc/uptime is CLOCK_BOOTTIME; CLOCK_MONOTONIC is at most that (it stops in suspend)
    let now_s = pyrovision_host_core::link::monotonic_ns() as f64 / 1e9;
    let uptime: f64 = std::fs::read_to_string("/proc/uptime")
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        now_s > 0.0 && now_s <= uptime + 1.0,
        "{now_s} vs uptime {uptime}"
    );
    assert_eq!(
        pyrovision_host_core::link::MONOTONIC_CLOCK,
        "CLOCK_MONOTONIC"
    );
}

// ------------------------------------------------------------ v1.8: network test

/// What the TV sends after a test (`NetTest.toJson`): an Android phone on a slow USB-C
/// Ethernet hub.
fn hub_test() -> Value {
    json!({"transport": "ethernet", "link_mbps": 171, "clean_mbps": 0, "at_least": false,
           "host_limited": false, "verdict": "slow_hub", "tested_at": 1792787529u64,
           "steps": [{"offered_mbps": 200, "outcome": "limited", "received_mbps": 170.6,
                      "loss_pct": 14.6, "growth_ms": 2.1, "received": 27980, "sent": 32765}],
           "future_field": true})
}

#[tokio::test]
async fn network_test_is_kept_with_the_device() {
    let h = Harness::new().await;
    let token = h.pair("tv-net").await;
    assert!(h.host.devices()[0].network_test.is_none());
    let mut events = h.host.subscribe();

    let r = h
        .post(&token, "/v1/client/network", hub_test())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({}));

    let t = h.host.devices()[0].network_test.clone().unwrap();
    assert_eq!(t.transport, "ethernet");
    assert_eq!(t.link_mbps, 171);
    assert_eq!(t.verdict.as_deref(), Some("slow_hub"));
    assert_eq!(t.steps[0].outcome, "limited");
    // The desktop UI refreshes its device list on this event
    let mut saw_pairing = false;
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
        saw_pairing |= e == pyrovision_host_core::model::Event::Pairing;
    }
    assert!(saw_pairing);
    // ... and the UI state carries it on the device's row
    let ui = serde_json::to_value(h.host.ui_state().await.unwrap()).unwrap();
    assert_eq!(ui["devices"][0]["network_test"]["link_mbps"], 171);

    // The same result again (the TV resends it whenever the link comes up): nothing to announce
    let r = h
        .post(&token, "/v1/client/network", hub_test())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let mut saw_pairing = false;
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
        saw_pairing |= e == pyrovision_host_core::model::Event::Pairing;
    }
    assert!(!saw_pairing);

    // A later test replaces it (the hub plugged in first this time)
    let mut fast = hub_test();
    fast["link_mbps"] = json!(302);
    fast["clean_mbps"] = json!(200);
    fast["verdict"] = json!("fine");
    let r = h
        .post(&token, "/v1/client/network", fast)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        h.host.devices()[0].network_test.as_ref().unwrap().link_mbps,
        302
    );

    // Pairing the same device again keeps it
    let token2 = h.pair("tv-net").await;
    assert_ne!(token, token2);
    assert_eq!(
        h.host.devices()[0].network_test.as_ref().unwrap().link_mbps,
        302
    );
}

#[tokio::test]
async fn network_test_bad_bodies_and_auth() {
    let h = Harness::new().await;
    let token = h.pair("tv-net").await;
    let with = |k: &str, v: Value| {
        let mut b = hub_test();
        b[k] = v;
        b
    };
    let step_with = |k: &str, v: Value| {
        let mut b = hub_test();
        b["steps"][0][k] = v;
        b
    };
    let too_many = {
        let mut b = hub_test();
        let step = b["steps"][0].clone();
        b["steps"] = Value::Array(vec![step; 9]);
        b
    };
    for bad in [
        json!([1, 2]),
        with("transport", json!("carrier pigeon")),
        with("link_mbps", json!(0)),
        with("link_mbps", json!(100001)),
        with("link_mbps", json!(-5)),
        with("verdict", json!("meh")),
        with("tested_at", json!(0)),
        step_with("outcome", json!("great")),
        step_with("loss_pct", json!(150.0)),
        step_with("received_mbps", json!(-1.0)),
        step_with("offered_mbps", json!(0)),
        too_many,
    ] {
        let r = h
            .post(&token, "/v1/client/network", bad.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "bad_request");
    }
    assert!(h.host.devices()[0].network_test.is_none());
    let r = h
        .post("nope", "/v1/client/network", hub_test())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // A minimal report: the rest defaults
    let r = h
        .post(
            &token,
            "/v1/client/network",
            json!({"transport": "wifi", "link_mbps": 150, "tested_at": 1792787529u64}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let t = h.host.devices()[0].network_test.clone().unwrap();
    assert!(t.steps.is_empty() && t.verdict.is_none() && !t.at_least);
}

/// Fetch `path` with `token` and return the status, `Retry-After` and the body.
async fn ask(h: &Harness, token: &str, path: &str) -> (u16, Option<String>, Value) {
    let r = h.get(token, path).send().await.unwrap();
    let status = r.status().as_u16();
    let retry = r
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_string());
    (status, retry, r.json().await.unwrap())
}

/// A Host that made a new id this run (no settings found: an upgrade or repair midway)
/// can't tell a TV's token is unknown: 503 not_ready with Retry-After, never the 401 that
/// makes the TV forget its pairing (finding p).
#[tokio::test]
async fn a_fresh_host_answers_a_token_not_ready() {
    let store =
        pyrovision_host_core::store::Store::memory_fresh(pyrovision_host_core::store::HostConfig {
            host_name: "testpc".into(),
            ..Default::default()
        });
    let h = Harness::with_store(store, |_| {}).await;
    assert!(h.host.link_not_ready());
    let old = "ab".repeat(32);
    for path in ["/v1/status", "/v1/sources", "/v1/events"] {
        let (status, retry, v) = ask(&h, &old, path).await;
        assert_eq!(status, 503, "{path}");
        assert_eq!(retry.as_deref(), Some("30"), "{path}");
        assert_eq!(v["error"], "not_ready", "{path}");
        assert!(v["message"].is_string());
    }
    // A token of the wrong length was never handed out by any Host: 401 at once
    let (status, retry, v) = ask(&h, "short", "/v1/status").await;
    assert_eq!(
        (status, retry, v["error"].as_str()),
        (401, None, Some("unknown_token"))
    );
    // No bearer is still 401 missing_token
    let r = h
        .http
        .get(format!("{}/v1/status", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    assert!(r.headers().get("retry-after").is_none());
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"], "missing_token");

    // Once a device pairs, the settings are this PC's: an unknown token is 401 again
    let token = h.pair("tv-new").await;
    assert!(!h.host.link_not_ready());
    assert_eq!(ask(&h, &token, "/v1/status").await.0, 200);
    let (status, retry, v) = ask(&h, &old, "/v1/status").await;
    assert_eq!(
        (status, retry, v["error"].as_str()),
        (401, None, Some("unknown_token"))
    );
    // ...and stays so when that device is removed again
    h.host.unpair("tv-new").await.unwrap();
    let (status, _, v) = ask(&h, &old, "/v1/status").await;
    assert_eq!((status, v["error"].as_str()), (401, Some("unknown_token")));
}

/// Settings loaded from disk (not made this run): an unknown token is 401 unknown_token.
#[tokio::test]
async fn a_loaded_host_answers_an_unknown_token_401() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-loaded-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    let path = dir.join("host.json");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &path,
        r#"{"host_id": "11111111-2222-4333-8444-555555555555", "host_name": "testpc"}"#,
    )
    .unwrap();
    let store = pyrovision_host_core::store::Store::open(&path).unwrap();
    assert!(!store.is_fresh());
    let h = Harness::with_store(store, |_| {}).await;
    assert!(!h.host.link_not_ready());
    let (status, retry, v) = ask(&h, &"ab".repeat(32), "/v1/status").await;
    assert_eq!(
        (status, retry, v["error"].as_str()),
        (401, None, Some("unknown_token"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Host opened on a missing host.json (Store::open makes the id) answers not_ready.
#[tokio::test]
async fn a_host_opened_without_settings_answers_not_ready() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-fresh-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    let path = dir.join("host.json");
    let store = pyrovision_host_core::store::Store::open(&path).unwrap();
    assert!(store.is_fresh());
    assert!(path.exists());
    let h = Harness::with_store(store, |_| {}).await;
    let (status, retry, v) = ask(&h, &"ab".repeat(32), "/v1/status").await;
    assert_eq!(
        (status, retry.as_deref(), v["error"].as_str()),
        (503, Some("30"), Some("not_ready"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-{tag}-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The fresh state is saved: a Host restarted within the window (an upgrade that restarts
/// it twice) still answers not_ready; one whose new id is older than the window answers 401.
#[tokio::test]
async fn the_fresh_state_survives_a_restart_within_the_window() {
    use pyrovision_host_core::store::{Store, FRESH_WINDOW_SECS};
    let dir = scratch_dir("restart");
    let path = dir.join("host.json");
    let id = {
        let first = Store::open(&path).unwrap();
        first.get().host_id
    };
    let again = Store::open(&path).unwrap();
    assert_eq!(again.get().host_id, id);
    let h = Harness::with_store(again, |_| {}).await;
    let (status, retry, v) = ask(&h, &"ab".repeat(32), "/v1/status").await;
    assert_eq!(
        (status, retry.as_deref(), v["error"].as_str()),
        (503, Some("30"), Some("not_ready"))
    );

    // The same settings made new longer ago than the window: 401
    let mut cfg: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let since = cfg["fresh_since"].as_u64().unwrap();
    cfg["fresh_since"] = json!(since - FRESH_WINDOW_SECS - 1);
    std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    let old = Store::open(&path).unwrap();
    assert!(old.is_fresh() && !old.not_ready());
    let h = Harness::with_store(old, |_| {}).await;
    let (status, retry, v) = ask(&h, &"ab".repeat(32), "/v1/status").await;
    assert_eq!(
        (status, retry, v["error"].as_str()),
        (401, None, Some("unknown_token"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// host.json put back (a repair finishing) while a fresh Host answers not_ready: the next
/// answer takes it, and the TV's token works without a restart.
#[tokio::test]
async fn restored_settings_are_taken_while_not_ready() {
    use pyrovision_host_core::store::Store;
    let dir = scratch_dir("restored");
    let path = dir.join("host.json");
    let h = Harness::with_store(Store::open(&path).unwrap(), |_| {}).await;
    let token = "cd".repeat(32);
    let restored_id = "11111111-2222-4333-8444-555555555555";
    std::fs::write(
        &path,
        json!({
            "host_id": restored_id, "host_name": "deskpc",
            "devices": [{"device_id": "tv-1", "device_name": "Living room",
                "token_sha256": pyrovision_host_core::util::sha256_hex(token.as_bytes()),
                "paired_at": 1, "last_seen": 1}]
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(ask(&h, &token, "/v1/status").await.0, 200);
    assert_eq!(h.host.store().get().host_id, restored_id);
    assert!(!h.host.link_not_ready());
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["host_id"], restored_id);
    let (status, _, v) = ask(&h, &"ab".repeat(32), "/v1/status").await;
    assert_eq!((status, v["error"].as_str()), (401, Some("unknown_token")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An adoption by a save (not the link) still tells the window and the mDNS wiring, and
/// the real approve path clears the saved fresh mark.
#[tokio::test]
async fn adoption_by_a_save_emits_events_and_approval_clears_the_mark() {
    use pyrovision_host_core::model::Event;
    use pyrovision_host_core::store::Store;
    let dir = scratch_dir("adopt-events");
    let path = dir.join("host.json");
    let h = Harness::with_store(Store::open(&path).unwrap(), |_| {}).await;
    let mut rx = h.host.subscribe();
    let restored_id = "11111111-2222-4333-8444-555555555555";
    std::fs::write(
        &path,
        json!({"host_id": restored_id, "host_name": "deskpc"}).to_string(),
    )
    .unwrap();
    h.host.store().save().unwrap();
    assert_eq!(h.host.store().get().host_id, restored_id);
    let mut seen = (false, false);
    while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
        match ev {
            Event::Pairing => seen.0 = true,
            Event::Config => seen.1 = true,
            _ => {}
        }
        if seen == (true, true) {
            break;
        }
    }
    assert_eq!(seen, (true, true));

    // A fresh file-backed Host: approving a TV clears fresh_since in memory and on disk
    let dir2 = scratch_dir("approve");
    let path2 = dir2.join("host.json");
    let h2 = Harness::with_store(Store::open(&path2).unwrap(), |_| {}).await;
    assert!(h2.host.store().get().fresh_since.is_some());
    let token = h2.pair("tv-approve").await;
    assert!(h2.host.store().get().fresh_since.is_none());
    let saved: Value = serde_json::from_slice(&std::fs::read(&path2).unwrap()).unwrap();
    assert!(saved.get("fresh_since").is_none());
    assert_eq!(saved["devices"][0]["device_id"], "tv-approve");
    assert_eq!(ask(&h2, &token, "/v1/status").await.0, 200);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// A save that fails while host.json is being restored doesn't approve the pairing: the TV
/// gets no token, the request stays pending, and approving again once the file reads works.
#[tokio::test]
async fn a_pairing_that_cant_be_saved_is_not_approved() {
    use pyrovision_host_core::store::Store;
    let dir = scratch_dir("approve-fail");
    let path = dir.join("host.json");
    let h = Harness::with_store(Store::open(&path).unwrap(), |_| {}).await;
    let r: Value = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&json!({"device_id": "tv-9", "device_name": "Den TV"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = r["request_id"].as_str().unwrap().to_string();
    std::fs::write(&path, "{\"host_id\": \"half").unwrap();
    let e = h.host.approve_pairing(&id).await.unwrap_err();
    assert_eq!(e.message, pyrovision_host_core::store::RESTORING);
    let poll = || async {
        h.http
            .get(format!("{}/v1/pair/request/{id}", h.link))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let p = poll().await;
    assert_eq!(p["status"], "pending");
    assert!(p.get("token").is_none());
    assert!(h.host.store().get().devices.is_empty());
    assert!(h.host.store().is_fresh());
    // The file reads again (here: gone): the same request is approved and saved
    std::fs::remove_file(&path).unwrap();
    h.host.approve_pairing(&id).await.unwrap();
    let p = poll().await;
    assert_eq!(p["status"], "approved");
    let token = p["token"].as_str().unwrap().to_string();
    assert_eq!(ask(&h, &token, "/v1/status").await.0, 200);
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["devices"][0]["device_id"], "tv-9");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window has closed but no device has paired: a host.json restored late is still
/// taken before a 401, and the TV's token works.
#[tokio::test]
async fn a_late_restore_is_taken_after_the_window() {
    use pyrovision_host_core::store::Store;
    let dir = scratch_dir("late-restore");
    let path = dir.join("host.json");
    std::fs::write(
        &path,
        json!({"host_id": "99999999-2222-4333-8444-555555555555", "host_name": "pc",
               "fresh_since": pyrovision_host_core::util::now_unix() - 5000})
        .to_string(),
    )
    .unwrap();
    let store = Store::open(&path).unwrap();
    assert!(store.is_fresh() && !store.not_ready());
    let h = Harness::with_store(store, |_| {}).await;
    let token = "ef".repeat(32);
    std::fs::write(
        &path,
        json!({
            "host_id": "11111111-2222-4333-8444-555555555555", "host_name": "deskpc",
            "devices": [{"device_id": "tv-1", "device_name": "Living room",
                "token_sha256": pyrovision_host_core::util::sha256_hex(token.as_bytes()),
                "paired_at": 1, "last_seen": 1}]
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(ask(&h, &token, "/v1/status").await.0, 200);
    let _ = std::fs::remove_dir_all(&dir);
}
