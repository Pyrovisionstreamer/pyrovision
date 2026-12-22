//! Link hardening (2026-11-12 review, wave 1): what the link answers and to whom. Each test
//! also shows that a request shaped as the 0.2.x TV app sends it still goes through.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, Response};
use common::*;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

/// One request through the link's router as if it came from `ip`, with `headers`.
async fn call(
    h: &Harness,
    method: &str,
    uri: &str,
    ip: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Response<Body> {
    let app = pyrovision_host_core::link::router(h.host.clone());
    let addr: SocketAddr = format!("{ip}:40000").parse().unwrap();
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let body = match body {
        Some(v) => {
            b = b.header("content-type", "application/json; charset=utf-8");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let mut req = b.body(body).unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    app.oneshot(req).await.unwrap()
}

async fn json_of(r: Response<Body>) -> Value {
    let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

/// A pairing request as the 0.2.x TV app makes it (with its Moonlight certificate).
async fn ask_to_pair(h: &Harness, ip: &str) -> String {
    let r = call(
        h,
        "POST",
        "/v1/pair/request",
        ip,
        &[],
        Some(
            json!({"device_id": "tv-old", "device_name": "Living room Fire TV",
                    "moonlight_cert": TV_CERT}),
        ),
    )
    .await;
    assert_eq!(r.status(), 200);
    json_of(r).await["request_id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_pairing_poll_answers_only_the_address_that_asked() {
    let h = Harness::new().await;
    let id = ask_to_pair(&h, "192.168.7.50").await;
    let poll = |ip: &'static str| {
        let (h, id) = (&h, id.clone());
        async move { call(h, "GET", &format!("/v1/pair/request/{id}"), ip, &[], None).await }
    };
    // Another address: as an unknown id, before and after the approval
    let r = poll("192.168.7.51").await;
    assert_eq!(r.status(), 404);
    assert_eq!(json_of(r).await["error"], "not_found");
    h.host.approve_pairing(&id).await.unwrap();
    for ip in ["192.168.7.51", "10.0.0.9", "127.0.0.1"] {
        assert_eq!(poll(ip).await.status(), 404, "{ip}");
    }
    // The TV that asked still gets its token (the same address as IPv4-mapped IPv6 too)
    let r = poll("[::ffff:192.168.7.50]").await;
    assert_eq!(r.status(), 200);
    let v = json_of(r).await;
    assert_eq!(v["status"], "approved");
    assert_eq!(v["token"].as_str().unwrap().len(), 64);
    // Handed out once
    assert_eq!(poll("192.168.7.50").await.status(), 404);
}

#[tokio::test]
async fn a_pairing_poll_from_another_address_takes_nothing() {
    let h = Harness::new().await;
    let id = ask_to_pair(&h, "192.168.7.50").await;
    // A denied request isn't shown to another address either
    let other = call(
        &h,
        "GET",
        &format!("/v1/pair/request/{id}"),
        "192.168.7.60",
        &[],
        None,
    )
    .await;
    assert_eq!(other.status(), 404);
    let r = call(
        &h,
        "GET",
        &format!("/v1/pair/request/{id}"),
        "192.168.7.50",
        &[],
        None,
    )
    .await;
    assert_eq!(json_of(r).await, json!({"status": "pending"}));
    h.host.deny_pairing(&id).unwrap();
    let r = call(
        &h,
        "GET",
        &format!("/v1/pair/request/{id}"),
        "192.168.7.60",
        &[],
        None,
    )
    .await;
    assert_eq!(r.status(), 404);
    let r = call(
        &h,
        "GET",
        &format!("/v1/pair/request/{id}"),
        "192.168.7.50",
        &[],
        None,
    )
    .await;
    assert_eq!(json_of(r).await, json!({"status": "denied"}));
}

// ------------------------------------------------------------ apps only (Origin, Host)

/// The headers OkHttp 4 (the TV app 0.2.x) puts on a request to the link at `host`.
fn okhttp(host: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("host", host),
        ("connection", "Keep-Alive"),
        ("accept-encoding", "gzip"),
        ("user-agent", "okhttp/4.12.0"),
        ("accept", "application/json"),
    ]
}

#[tokio::test]
async fn a_request_from_a_web_page_is_refused() {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    let auth = format!("Bearer {token}");
    for origin in ["http://evil.example", "null", "http://127.0.0.1:47970"] {
        let r = call(
            &h,
            "POST",
            "/v1/pair/request",
            "127.0.0.1",
            &[("host", "127.0.0.1:47970"), ("origin", origin)],
            Some(json!({"device_id": "web", "device_name": "Web page"})),
        )
        .await;
        assert_eq!(r.status(), 403, "{origin}");
        assert_eq!(json_of(r).await["error"], "forbidden");
        let r = call(
            &h,
            "GET",
            "/v1/status",
            "127.0.0.1",
            &[("origin", origin), ("authorization", &auth)],
            None,
        )
        .await;
        assert_eq!(r.status(), 403, "{origin}");
    }
    assert!(h.host.pending_pairings().is_empty());
    // A public name pointed at this PC, also one that starts with this PC's name
    for host in [
        "evil.example.com",
        "evil.example.com:47970",
        "testpc-x.example.com",
        "testpc.attacker.example",
        "testpc.attacker.example:47970",
        "testpc.example.net:47970",
    ] {
        for (method, path, body) in [
            ("GET", "/v1/hello", None),
            (
                "POST",
                "/v1/pair/request",
                Some(json!({"device_id": "web", "device_name": "Web page"})),
            ),
            ("GET", "/v1/status", None),
        ] {
            let r = call(&h, method, path, "192.168.7.50", &[("host", host)], body).await;
            assert_eq!(r.status(), 403, "{host} {path}");
        }
        // An unknown token doesn't let it by either
        let unknown = format!("Bearer {}", "0".repeat(64));
        let r = call(
            &h,
            "GET",
            "/v1/status",
            "192.168.7.50",
            &[("host", host), ("authorization", &unknown)],
            None,
        )
        .await;
        assert_eq!(r.status(), 403, "{host} with an unknown token");
    }
    assert!(h.host.pending_pairings().is_empty());
}

/// A paired TV that knows the PC by a name typed by hand (any name, a public one too) is
/// answered on every call with its token; never with an `Origin`.
#[tokio::test]
async fn a_paired_tv_is_answered_under_any_name() {
    let h = Harness::new().await;
    let token = h.pair("tv-alias").await;
    let auth = format!("Bearer {token}");
    for host in [
        "gaming-rig.example.net:47970",
        "testpc.attacker.example",
        "PC.Home.Example",
    ] {
        for path in ["/v1/status", "/v1/sources", "/v1/time", "/v1/hello"] {
            let r = call(
                &h,
                "GET",
                path,
                "192.168.7.50",
                &[("host", host), ("authorization", &auth)],
                None,
            )
            .await;
            assert_eq!(r.status(), 200, "{host} {path}");
        }
        let r = call(
            &h,
            "GET",
            "/v1/status",
            "192.168.7.50",
            &[("host", host), ("authorization", &auth), ("origin", "null")],
            None,
        )
        .await;
        assert_eq!(r.status(), 403, "{host} with an Origin");
    }
}

#[tokio::test]
async fn the_names_a_tv_reaches_the_pc_by_are_answered() {
    let h = Harness::new().await;
    for host in [
        "192.0.2.20:47970",
        "192.0.2.20",
        "[2001:db8::1]:47970",
        "[2001:db8::1]",
        "localhost:47970",
        "testpc",
        "testpc:47970",
        "TestPC.lan:47970",
        "testpc.local.",
        "mypc.home.arpa:47970",
        "TESTPC_.lan",
    ] {
        let r = call(
            &h,
            "GET",
            "/v1/hello",
            "192.168.7.50",
            &[("host", host)],
            None,
        )
        .await;
        assert_eq!(r.status(), 200, "{host}");
    }
    // No Host at all (HTTP/1.0) goes on
    let r = call(&h, "GET", "/v1/hello", "192.168.7.50", &[], None).await;
    assert_eq!(r.status(), 200);
}

#[test]
fn host_headers() {
    use pyrovision_host_core::link::host_header_ok;
    // The Host's name, and a long system name in full (as `Host::own_names` gives them)
    let own = vec![
        "mypc".to_string(),
        "desktop-long-name.corp.example.org".to_string(),
    ];
    let ok = |v: &str| host_header_ok(v.as_bytes(), &own);
    for good in [
        "192.0.2.5",
        "192.0.2.5:1",
        "[::1]:47970",
        "localhost",
        "mypc",
        "my_pc",
        "mypc.corp:47970",
        "a.local",
        "DESKTOP-LONG-NAME.corp.example.org",
        "desktop_long_name.corp.example.org.:47970",
    ] {
        assert!(ok(good), "{good}");
    }
    for bad in [
        "",
        "evil.com",
        "x.mypc.com",
        "MYPC.example.org",
        "mypc.attacker.example",
        "desktop-long-name.corp.example.org.attacker.example",
        "desktop-long-name.example.org",
        ".lan",
        "a..lan",
        "192.0.2.5:99999",
        "192.0.2.5:x",
        "[::1",
        "[nothing]:1",
        "a b.lan",
        "host:1:2",
    ] {
        assert!(!ok(bad), "{bad}");
    }
    assert!(!host_header_ok(b"\xff.lan", &own));
}

/// A 0.2.x TV with OkHttp's headers, through the router as from its LAN address: pair (with
/// its certificate), status, sources, time, client reports, rename, quit with no body.
/// [`an_old_tv_over_the_real_server`] covers the rest through the server with its limits.
#[tokio::test]
async fn an_old_tv_session_with_okhttp_headers_goes_through() {
    let h = Harness::new().await;
    let ip = "192.168.7.50";
    let hdr = okhttp("192.0.2.20:47970");
    let r = call(
        &h,
        "POST",
        "/v1/pair/request",
        ip,
        &hdr,
        Some(
            json!({"device_id": "tv-022", "device_name": "Living room Fire TV",
                    "moonlight_cert": TV_CERT}),
        ),
    )
    .await;
    assert_eq!(r.status(), 200);
    let id = json_of(r).await["request_id"].as_str().unwrap().to_string();
    h.host.approve_pairing(&id).await.unwrap();
    let r = call(&h, "GET", &format!("/v1/pair/request/{id}"), ip, &hdr, None).await;
    let token = json_of(r).await["token"].as_str().unwrap().to_string();
    let auth = format!("Bearer {token}");
    let mut with_auth = hdr.clone();
    with_auth.push(("authorization", &auth));
    for path in ["/v1/status", "/v1/sources", "/v1/time"] {
        let r = call(&h, "GET", path, ip, &with_auth, None).await;
        assert_eq!(r.status(), 200, "{path}");
    }
    for (path, body) in [
        (
            "/v1/client/app",
            json!({"versionCode": 6, "versionName": "0.2.3"}),
        ),
        (
            "/v1/client/display",
            json!({"panel": {"width": 1920, "height": 1080, "refresh": 60.0},
                   "stream": {"width": 1920, "height": 1080, "fps": 60.0},
                   "pc_screen": "match"}),
        ),
    ] {
        let r = call(&h, "POST", path, ip, &with_auth, Some(body)).await;
        assert_eq!(r.status(), 200, "{path}");
    }
    // Renaming a display (the TV's own text)
    let r = call(
        &h,
        "PUT",
        &format!(
            "/v1/displays/{}/name",
            pyrovision_host_core::util::encode_segment(LG_ID)
        ),
        ip,
        &with_auth,
        Some(json!({"name": "Big LG"})),
    )
    .await;
    assert_eq!(r.status(), 200);
    // Quit with no body (a v1.6 TV): no stream, so 409, but read and answered
    let r = call(&h, "POST", "/v1/session/quit", ip, &with_auth, None).await;
    assert_eq!(r.status(), 409);
    assert_eq!(json_of(r).await["error"], "no_session");
}

// ------------------------------------------------------------ device text and sizes

const PAIR_A: &str = "0123456789abcdef0123456789abcdef";
const PAIR_B: &str = "fedcba9876543210fedcba9876543210";

/// A 0.2.x TV through the real link server with its default limits, the bodies as
/// `LinkJson` at 0.2.3 (1ab0b4f2) builds them ([`old_tv_body`]): pairing without a certificate (the PIN
/// relay then pairs the stream, with no `name`), the event socket, a display select,
/// stats, and the home screen's quit.
#[tokio::test]
async fn an_old_tv_over_the_real_server() {
    use futures_util::{SinkExt, StreamExt};
    let h = Harness::new().await;
    let body = old_tv_body;
    let okhttp = |b: reqwest::RequestBuilder| {
        b.header("user-agent", "okhttp/4.12.0")
            .header("accept-encoding", "gzip")
            .header("accept", "application/json")
    };
    let r: Value = okhttp(h.http.post(format!("{}/v1/pair/request", h.link)))
        .json(&body("pair-request.request.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = r["request_id"].as_str().unwrap().to_string();
    h.host.approve_pairing(&id).await.unwrap();
    let p: Value = okhttp(h.http.get(format!("{}/v1/pair/request/{id}", h.link)))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p["status"], "approved");
    assert!(p["engine"].is_null());
    let token = p["token"].as_str().unwrap().to_string();
    // The event socket first, as the app opens it
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("{}/v1/events", h.link.replace("http://", "ws://")).as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    req.headers_mut()
        .insert("user-agent", "okhttp/4.12.0".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let first = ws.next().await.unwrap().unwrap();
    assert!(first.is_text());
    // The PIN relay: the 0.2.x TV paired without a certificate, so the code is typed on
    // the PC (the TV shows Moonlight's dialog)
    h.engine.add_pairing(PAIR_A, "roth", "::ffff:127.0.0.1");
    let r = okhttp(h.post(
        &token,
        "/v1/moonlight/pin",
        body("moonlight-pin.request.json"),
    ))
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "confirm_on_pc");
    assert!(h.engine.state.lock().unwrap().pins.is_empty());
    h.engine.state.lock().unwrap().pairings.clear();
    // Streaming: select a display, report stats, then the home screen's quit
    h.engine.set_streaming(true);
    let r = okhttp(h.post(
        &token,
        "/v1/sources/select",
        body("sources-select.request.display.json"),
    ))
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 200);
    let r = okhttp(h.post(
        &token,
        "/v1/client/stats",
        body("client-stats.request.json"),
    ))
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 200);
    let r = okhttp(h.post(
        &token,
        "/v1/session/quit",
        body("session-quit.request.json"),
    ))
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 200);
    // The socket is still up after all of it
    ws.send(tokio_tungstenite::tungstenite::Message::Ping(
        b"tv".to_vec().into(),
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn a_display_name_with_control_or_bidi_characters_is_refused() {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    let path = format!(
        "/v1/displays/{}/name",
        pyrovision_host_core::util::encode_segment(LG_ID)
    );
    let auth = format!("Bearer {token}");
    for bad in [
        "Big\nLG",
        "Big\u{202E}GL",
        "\u{2066}Big LG\u{2069}",
        "Big\u{2028}LG",
        "Big\u{7}LG",
    ] {
        let r = call(
            &h,
            "PUT",
            &path,
            "192.168.7.50",
            &[("authorization", &auth)],
            Some(json!({ "name": bad })),
        )
        .await;
        assert_eq!(r.status(), 400, "{bad:?}");
        assert_eq!(json_of(r).await["error"], "bad_request");
    }
    // Nothing was kept; a plain name (accents and emoji too) still is
    assert!(h
        .host
        .store()
        .get()
        .displays
        .values()
        .all(|d| d.name.is_none()));
    let r = call(
        &h,
        "PUT",
        &path,
        "192.168.7.50",
        &[("authorization", &auth)],
        Some(json!({"name": "Télé du salon 📺"})),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(json_of(r).await["name"], "Télé du salon 📺");
}

#[tokio::test]
async fn the_name_with_a_pin_loses_control_and_bidi_characters_and_still_pairs() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv-pin").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "::ffff:127.0.0.1", TV_CERT_SHA256);
    let r = h
        .post(
            &token,
            "/v1/moonlight/pin",
            json!({"pin": "1234", "name": "Couch\u{202E} TV\n"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // Only control characters: the device's own name, as with no name (the 0.2.x TV)
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "::ffff:127.0.0.1", TV_CERT_SHA256);
    let r = h
        .post(
            &token,
            "/v1/moonlight/pin",
            json!({"pin": "5678", "name": "\u{202E}\n"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = h.engine.state.lock().unwrap();
    let names: Vec<&str> = s.pins.iter().map(|p| p.2.as_str()).collect();
    let device = h.host.store().get().devices[0].device_name.clone();
    assert_eq!(names, vec!["Couch TV", device.as_str()]);
}

#[tokio::test]
async fn a_screen_is_never_made_a_few_pixels_wide() {
    let h = Harness::new().await;
    let fixed = {
        let c = h.host.store().get();
        (c.screen.width, c.screen.height)
    };
    // The engine asks for 1 x 1 (a client's request): the screen gets the fixed size
    h.host
        .display_prepare(pyrovision_host_core::vdisplay::PrepareRequest {
            width: 1,
            height: 1,
            refresh_mhz: 60_000,
            client_name: "Tiny".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mode = h.fake.state.lock().unwrap().screen_mode.unwrap();
    assert_eq!((mode.width, mode.height), fixed);
    assert!(mode.width >= pyrovision_host_core::vdisplay::MIN_SIDE);
}

#[tokio::test]
async fn a_tiny_display_report_is_kept_but_never_sizes_the_screen() {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    // The report is still read (an old TV's report is never refused for it)
    let r = h
        .post(
            &token,
            "/v1/client/display",
            json!({"panel": {"width": 1, "height": 1, "refresh": 60.0},
                   "stream": {"width": 1, "height": 1, "fps": 60.0}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let fixed = {
        let c = h.host.store().get();
        (c.screen.width, c.screen.height)
    };
    // Selecting the screen with no stream yet sizes it from the device's report: fixed size
    h.engine.set_streaming(true);
    let r = h
        .post(&token, "/v1/sources/select", json!({"kind": "screen"}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let mode = h.fake.state.lock().unwrap().screen_mode;
    {
        let mode = mode.expect("the screen was made");
        assert_eq!((mode.width, mode.height), fixed);
    }
}

// ------------------------------------------------------------ hidden displays

#[tokio::test]
async fn a_hidden_display_is_unreachable_from_the_link() {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    let auth = format!("Bearer {token}");
    let a = [("authorization", auth.as_str())];
    let giga = pyrovision_host_core::util::encode_segment(GIGA_ID);
    let lg = pyrovision_host_core::util::encode_segment(LG_ID);
    h.engine.set_streaming(true);
    h.host.set_display_hidden(GIGA_ID, true).await.unwrap();
    let missing = "That monitor isn't available. Pick another, or try again.";
    // Select, rename and thumbnail of the hidden id: as a display that isn't there
    let r = call(
        &h,
        "POST",
        "/v1/sources/select",
        "192.168.7.50",
        &a,
        Some(json!({"kind": "display", "id": GIGA_ID})),
    )
    .await;
    assert_eq!(r.status(), 404);
    assert_eq!(json_of(r).await["message"], missing);
    let r = call(
        &h,
        "PUT",
        &format!("/v1/displays/{giga}/name"),
        "192.168.7.50",
        &a,
        Some(json!({"name": "Secret"})),
    )
    .await;
    assert_eq!(r.status(), 404);
    assert_eq!(json_of(r).await["message"], missing);
    let r = call(
        &h,
        "GET",
        &format!("/v1/thumbnails/display/{giga}"),
        "192.168.7.50",
        &a,
        None,
    )
    .await;
    assert_eq!(r.status(), 404);
    assert_eq!(json_of(r).await["message"], missing);
    // Nothing switched or renamed
    assert!(h.engine.state.lock().unwrap().switches.is_empty());
    assert!(h
        .host
        .store()
        .get()
        .displays
        .get(GIGA_ID)
        .is_some_and(|d| d.name.is_none()));
    // The window (in-process) still renames and previews it, and can show it again
    h.host.rename_display(GIGA_ID, "Desk").await.unwrap();
    assert!(h
        .host
        .thumbnail(pyrovision_host_core::model::SourceKind::Display, GIGA_ID)
        .await
        .is_ok());
    // A display that isn't hidden still works over the link
    let r = call(
        &h,
        "GET",
        &format!("/v1/thumbnails/display/{lg}"),
        "192.168.7.50",
        &a,
        None,
    )
    .await;
    assert_eq!(r.status(), 200);
    h.host.set_display_hidden(GIGA_ID, false).await.unwrap();
    let r = call(
        &h,
        "GET",
        &format!("/v1/thumbnails/display/{giga}"),
        "192.168.7.50",
        &a,
        None,
    )
    .await;
    assert_eq!(r.status(), 200);
}

/// A TV whose name holds a joiner (an emoji sequence) or a non-joiner (a Persian name) pairs,
/// with those characters taken out; a name with nothing else falls back to the device's
/// earlier name.
#[tokio::test]
async fn a_name_with_joiners_pairs_with_them_taken_out() {
    let h = Harness::new().await;
    for (ip, id, sent, kept) in [
        (
            "192.168.7.61",
            "tv-emoji",
            "Family 👨\u{200d}👩\u{200d}👧 TV",
            "Family 👨👩👧 TV",
        ),
        ("192.168.7.62", "tv-fa", "تلویزیون\u{200c}ها", "تلویزیونها"),
        (
            "192.168.7.63",
            "tv-marks",
            "\u{200f}TV\u{200e}\u{feff}",
            "TV",
        ),
    ] {
        let r = call(
            &h,
            "POST",
            "/v1/pair/request",
            ip,
            &[],
            Some(json!({"device_id": id, "device_name": sent})),
        )
        .await;
        assert_eq!(r.status(), 200, "{sent}");
        let id_ = json_of(r).await["request_id"].as_str().unwrap().to_string();
        h.host.approve_pairing(&id_).await.unwrap();
        let r = call(&h, "GET", &format!("/v1/pair/request/{id_}"), ip, &[], None).await;
        assert_eq!(json_of(r).await["status"], "approved", "{sent}");
        let devices = h.host.store().get().devices;
        let d = devices.iter().find(|d| d.device_id == id).unwrap();
        assert_eq!(d.device_name, kept);
    }
    // Pairing again with only invisible characters: the name it had
    let r = call(
        &h,
        "POST",
        "/v1/pair/request",
        "192.168.7.62",
        &[],
        Some(json!({"device_id": "tv-fa", "device_name": "\u{200c}\u{200d}"})),
    )
    .await;
    assert_eq!(r.status(), 200);
    let pending = h.host.pending_pairings();
    assert_eq!(pending[0].device_name, "تلویزیونها");
    // A new device with only invisible characters: the default name
    let r = call(
        &h,
        "POST",
        "/v1/pair/request",
        "192.168.7.64",
        &[],
        Some(json!({"device_id": "tv-blank", "device_name": "\u{200b}\u{2060}"})),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert!(h
        .host
        .pending_pairings()
        .iter()
        .any(|p| p.device_name == "Pyrovision TV"));
}
