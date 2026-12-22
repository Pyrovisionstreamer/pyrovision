//! Pairing v2 (design link-encryption.md §5, docs/link-api.md "Encrypted link"): over TLS the
//! code comes from both keys and both nonces, the Host reveals its nonce only after the TV's,
//! and the request shows on the PC only after that reveal.

mod common;
#[path = "common/tls.rs"]
mod tls;

use common::*;
use pyrovision_host_core::host::DeviceView;
use pyrovision_host_core::link_identity::{load_or_create, spki_hex, KEY_FILE};
use pyrovision_host_core::pairing::{
    link_proof, pair_code, pair_commit, RevealBudget, REVEALS_MAX, REVEAL_WINDOW,
};
use pyrovision_host_core::store::{random_uuid, HostConfig, Store};
use pyrovision_host_core::util::hex;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tls::*;

fn link_addr(h: &Harness) -> SocketAddr {
    h.link.trim_start_matches("http://").parse().unwrap()
}

fn spki(h: &Harness) -> [u8; 32] {
    h.host.link_identity().spki_sha256
}

fn unhex(s: &str) -> [u8; 32] {
    assert_eq!(s.len(), 64, "{s}");
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

fn lower_hex64(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

/// One TV: a client certificate and the loopback address it calls from.
struct Tv {
    cfg: Arc<rustls::ClientConfig>,
    from: IpAddr,
    cert_sha256: [u8; 32],
    pem: String,
}

impl Tv {
    /// The Moonlight-shaped fixture certificate (as tests/link_tls.rs uses).
    fn moonlight(h: &Harness, from: &str) -> Tv {
        let (cert, key) = (
            tls_fixture("moonlight-rsa2048.pem"),
            tls_fixture("moonlight-rsa2048.key"),
        );
        let (der, _) = client_identity(&cert, &key);
        Tv {
            cfg: tls_client(spki(h), Some((&cert, &key))),
            from: from.parse().unwrap(),
            cert_sha256: Sha256::digest(der.as_ref()).into(),
            pem: std::fs::read_to_string(&cert).unwrap(),
        }
    }

    /// Another certificate, made here.
    fn other(h: &Harness, from: &str) -> Tv {
        let c = rcgen::generate_simple_self_signed(vec!["tv".into()]).unwrap();
        let der = CertificateDer::from(c.cert.der().to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(c.signing_key.serialize_der()));
        Tv {
            cert_sha256: Sha256::digest(der.as_ref()).into(),
            pem: c.cert.pem(),
            cfg: tls_client_der(spki(h), der, key),
            from: from.parse().unwrap(),
        }
    }

    /// A TLS client without a certificate.
    fn anonymous(h: &Harness, from: &str) -> Tv {
        Tv {
            cfg: tls_client(spki(h), None),
            from: from.parse().unwrap(),
            cert_sha256: [0; 32],
            pem: String::new(),
        }
    }

    async fn call(
        &self,
        h: &Harness,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut s = tls_connect_from(self.from, link_addr(h), self.cfg.clone())
            .await
            .unwrap();
        let text = body.map(|b| b.to_string());
        let (status, body) = http_over(&mut s, method, path, text.as_deref()).await;
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    async fn request(&self, h: &Harness, extra: Value) -> (u16, Value) {
        let mut body =
            json!({"device_id": format!("tv-{}", self.from), "device_name": "Living room Fire TV"});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        self.call(h, "POST", "/v1/pair/request", Some(body)).await
    }

    async fn nonce(&self, h: &Harness, id: &str, nt: &[u8; 32]) -> (u16, Value) {
        self.call(
            h,
            "POST",
            &format!("/v1/pair/request/{id}/nonce"),
            Some(json!({"nt": hex(nt)})),
        )
        .await
    }

    async fn poll(&self, h: &Harness, id: &str) -> (u16, Value) {
        self.call(h, "GET", &format!("/v1/pair/request/{id}"), None)
            .await
    }

    /// A request and its reveal: the request id, the commit and the Host's nonce.
    async fn reveal(&self, h: &Harness, nt: &[u8; 32]) -> (String, [u8; 32], [u8; 32]) {
        let (st, t) = self.request(h, json!({})).await;
        assert_eq!(st, 200, "{t}");
        let id = t["request_id"].as_str().unwrap().to_string();
        let (st, n) = self.nonce(h, &id, nt).await;
        assert_eq!(st, 200, "{n}");
        (
            id,
            unhex(t["commit"].as_str().unwrap()),
            unhex(n["nh"].as_str().unwrap()),
        )
    }
}

fn vectors() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../testdata/link-encryption-vectors.json"
    ))
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn v32(case: &Value, key: &str) -> [u8; 32] {
    unhex(case[key].as_str().unwrap())
}

#[test]
fn commit_and_code_match_vectors() {
    let v = vectors();
    let cases = v["pair"].as_array().unwrap();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let (s, c, nt, nh) = (
            v32(case, "s"),
            v32(case, "cert_c"),
            v32(case, "nt"),
            v32(case, "nh"),
        );
        assert_eq!(hex(&pair_commit(&s, &c, &nh)), case["commit"], "{case}");
        assert_eq!(pair_code(&s, &c, &nt, &nh), case["code"], "{case}");
    }
    // Case 3 is case 0 with another client certificate: the code follows the certificate
    assert_eq!(cases[3]["s"], cases[0]["s"]);
    assert_ne!(cases[3]["code"], cases[0]["code"]);
    // A leading zero is kept
    assert!(cases.iter().any(|c| c["code"] == "0022"));
    for case in v["proof"].as_array().unwrap() {
        let k: [u8; 32] = Sha256::digest(case["token"].as_str().unwrap().as_bytes()).into();
        let p = link_proof(
            &k,
            &v32(case, "s"),
            &v32(case, "cert_c"),
            &v32(case, "nonce"),
        );
        assert_eq!(hex(&p), case["proof"], "{case}");
    }
}

#[tokio::test]
async fn request_not_listed_before_nonce() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h, "127.0.0.2");
    let (st, t) = tv.request(&h, json!({})).await;
    assert_eq!(st, 200, "{t}");
    assert!(h.host.pending_pairings().is_empty());
    // Nor can it be approved by its id
    let id = t["request_id"].as_str().unwrap();
    assert!(h.host.approve_pairing(id).await.is_err());
    let (st, _) = tv.nonce(&h, id, &[7; 32]).await;
    assert_eq!(st, 200);
    assert_eq!(h.host.pending_pairings().len(), 1);
}

#[tokio::test]
async fn listed_code_binds_the_session_certificate() {
    let h = Harness::new().await;
    let s = spki(&h);
    let a = Tv::moonlight(&h, "127.0.0.2");
    let b = Tv::other(&h, "127.0.0.3");
    assert_ne!(a.cert_sha256, b.cert_sha256);
    let mut want = Vec::new();
    for (tv, nt) in [(&a, [1u8; 32]), (&b, [2u8; 32])] {
        let (id, commit, nh) = tv.reveal(&h, &nt).await;
        assert_eq!(commit, pair_commit(&s, &tv.cert_sha256, &nh));
        want.push((id, pair_code(&s, &tv.cert_sha256, &nt, &nh)));
    }
    let listed = h.host.pending_pairings();
    assert_eq!(listed.len(), 2);
    for (id, code) in want {
        let r = listed.iter().find(|r| r.request_id == id).unwrap();
        assert_eq!(r.code, code);
    }
}

#[tokio::test]
async fn nonce_from_other_certificate_is_404() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (_, t) = a.request(&h, json!({})).await;
    let id = t["request_id"].as_str().unwrap();
    // The same address with another certificate, and another id
    let b = Tv::other(&h, "127.0.0.2");
    let (st, e) = b.nonce(&h, id, &[1; 32]).await;
    assert_eq!((st, e["error"].as_str()), (404, Some("not_found")), "{e}");
    let (st, _) = a.nonce(&h, "0123abcd", &[1; 32]).await;
    assert_eq!(st, 404);
    // Nothing was spent: its own TV still reveals
    let (st, _) = a.nonce(&h, id, &[1; 32]).await;
    assert_eq!(st, 200);
}

#[tokio::test]
async fn poll_from_other_certificate_is_404() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (id, _, _) = a.reveal(&h, &[1; 32]).await;
    h.host.approve_pairing(&id).await.unwrap();
    let b = Tv::other(&h, "127.0.0.2");
    assert_eq!(b.poll(&h, &id).await.0, 404);
    // Plain HTTP from the same address has no certificate
    let plain = h
        .http
        .get(format!("{}/v1/pair/request/{id}", h.link))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 404);
    // The approval is still there for its own TV
    let (st, p) = a.poll(&h, &id).await;
    assert_eq!((st, p["status"].as_str()), (200, Some("approved")), "{p}");
    assert!(lower_hex64(&p["token"]), "{p}");
}

#[tokio::test]
async fn no_client_certificate_is_400() {
    let h = Harness::new().await;
    let anon = Tv::anonymous(&h, "127.0.0.2");
    let (st, e) = anon.request(&h, json!({})).await;
    assert_eq!((st, e["error"].as_str()), (400, Some("bad_request")), "{e}");
    let a = Tv::moonlight(&h, "127.0.0.3");
    let (_, t) = a.request(&h, json!({})).await;
    let id = t["request_id"].as_str().unwrap();
    assert_eq!(anon.nonce(&h, id, &[1; 32]).await.0, 400);
    // The nonce runs over TLS only
    let plain = h
        .http
        .post(format!("{}/v1/pair/request/{id}/nonce", h.link))
        .json(&json!({"nt": hex(&[1; 32])}))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 400);
    assert!(h.host.pending_pairings().is_empty());
}

#[tokio::test]
async fn moonlight_cert_differing_from_tls_is_400() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let other = Tv::other(&h, "127.0.0.9");
    let (st, e) = a.request(&h, json!({"moonlight_cert": other.pem})).await;
    assert_eq!((st, e["error"].as_str()), (400, Some("bad_request")), "{e}");
    let (st, e) = a
        .request(
            &h,
            json!({"moonlight_cert": "-----BEGIN CERTIFICATE-----\nAA==\n"}),
        )
        .await;
    assert_eq!(st, 400, "{e}");
    // The same certificate is fine, as the TV sends it
    let (st, t) = a.request(&h, json!({"moonlight_cert": a.pem})).await;
    assert_eq!(st, 200, "{t}");
}

#[tokio::test]
async fn second_nonce_is_409() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (id, _, nh) = a.reveal(&h, &[1; 32]).await;
    // The same nt again (a lost answer): the same nh, nothing spent
    for _ in 0..REVEALS_MAX + 1 {
        let (st, n) = a.nonce(&h, &id, &[1; 32]).await;
        assert_eq!(st, 200, "{n}");
        assert_eq!(n["nh"], hex(&nh));
    }
    let (st, e) = a.nonce(&h, &id, &[2; 32]).await;
    assert_eq!((st, e["error"].as_str()), (409, Some("conflict")), "{e}");
    // The code shown is still the first one
    let s = spki(&h);
    assert_eq!(
        h.host.pending_pairings()[0].code,
        pair_code(&s, &a.cert_sha256, &[1; 32], &nh)
    );
}

#[tokio::test]
async fn bad_nonce_form_is_400() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (_, t) = a.request(&h, json!({})).await;
    let id = t["request_id"].as_str().unwrap();
    let path = format!("/v1/pair/request/{id}/nonce");
    for nt in [
        json!("AB".repeat(32)),
        json!("ab".repeat(31)),
        json!(1),
        json!(null),
    ] {
        let (st, e) = a.call(&h, "POST", &path, Some(json!({"nt": nt}))).await;
        assert_eq!(st, 400, "{nt}: {e}");
    }
    assert!(h.host.pending_pairings().is_empty());
}

/// Four TVs, from four addresses and with two certificates, each with a request.
async fn four_requests(h: &Harness) -> Vec<(Tv, String)> {
    let mut out = Vec::new();
    for (i, from) in ["127.0.0.2", "127.0.0.3", "127.0.0.4", "127.0.0.5"]
        .iter()
        .enumerate()
    {
        let tv = if i % 2 == 0 {
            Tv::moonlight(h, from)
        } else {
            Tv::other(h, from)
        };
        let (st, t) = tv.request(h, json!({})).await;
        assert_eq!(st, 200, "{t}");
        let id = t["request_id"].as_str().unwrap().to_string();
        out.push((tv, id));
    }
    out
}

#[tokio::test]
async fn fourth_reveal_in_window_is_409() {
    let h = Harness::new().await;
    let tvs = four_requests(&h).await;
    for (tv, id) in tvs.iter().take(REVEALS_MAX) {
        assert_eq!(tv.nonce(&h, id, &[1; 32]).await.0, 200);
    }
    let (tv, id) = &tvs[3];
    let (st, e) = tv.nonce(&h, id, &[1; 32]).await;
    assert_eq!((st, e["error"].as_str()), (409, Some("conflict")), "{e}");
    assert_eq!(
        e["message"],
        "Too many pairing attempts. Wait a few minutes."
    );
    assert_eq!(h.host.pending_pairings().len(), REVEALS_MAX);
}

/// The budget is a rolling window (`reveal_window` shortened; a slow runner only makes the
/// first reveals leave it sooner).
#[tokio::test]
async fn reveals_come_back_after_the_window() {
    let h = Harness::with(|o| o.reveal_window = Duration::from_millis(300)).await;
    let tvs = four_requests(&h).await;
    for (tv, id) in tvs.iter().take(REVEALS_MAX) {
        assert_eq!(tv.nonce(&h, id, &[1; 32]).await.0, 200);
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (tv, id) = &tvs[3];
    assert_eq!(tv.nonce(&h, id, &[1; 32]).await.0, 200);
    assert_eq!(h.host.pending_pairings().len(), REVEALS_MAX + 1);
}

#[test]
fn reveal_budget_unit() {
    let mut b = RevealBudget::new(REVEAL_WINDOW);
    let now = Instant::now();
    for _ in 0..REVEALS_MAX {
        assert!(b.allow(now));
    }
    assert!(!b.allow(now));
    assert!(!b.allow(now + REVEAL_WINDOW - Duration::from_secs(1)));
    assert!(b.allow(now + REVEAL_WINDOW));
}

#[tokio::test]
async fn approved_v2_device_is_link_tls() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (st, t) = a.request(&h, json!({"moonlight_cert": a.pem})).await;
    assert_eq!(st, 200, "{t}");
    let id = t["request_id"].as_str().unwrap();
    assert_eq!(a.nonce(&h, id, &[3; 32]).await.0, 200);
    h.host.approve_pairing(id).await.unwrap();
    let (st, p) = a.poll(&h, id).await;
    assert_eq!((st, p["status"].as_str()), (200, Some("approved")), "{p}");
    let cfg = h.host.store().get();
    let d = &cfg.devices[0];
    assert!(d.link_tls);
    assert_eq!(
        d.client_cert_sha256.as_deref(),
        Some(hex(&a.cert_sha256).as_str())
    );
    // Without moonlight_cert the handshake's certificate is the one kept
    let b = Tv::other(&h, "127.0.0.3");
    let (id, _, _) = b.reveal(&h, &[4; 32]).await;
    h.host.approve_pairing(&id).await.unwrap();
    let cfg = h.host.store().get();
    let d = cfg
        .devices
        .iter()
        .find(|d| d.device_id == "tv-127.0.0.3")
        .unwrap();
    assert!(d.link_tls);
    assert_eq!(
        d.client_cert_sha256.as_deref(),
        Some(hex(&b.cert_sha256).as_str())
    );
}

/// The bodies the TV reads (tv/.../LinkJson.java pairTicketV2, pairNonce), exactly.
#[tokio::test]
async fn v2_answers_have_the_tv_form() {
    let h = Harness::new().await;
    let a = Tv::moonlight(&h, "127.0.0.2");
    let (_, t) = a.request(&h, json!({})).await;
    let mut keys: Vec<&str> = t.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["commit", "expires_in", "pair", "request_id"], "{t}");
    assert!(t["pair"].is_u64() && t["pair"] == 2, "{t}");
    assert!(t["expires_in"].is_u64() && t["expires_in"] == 300, "{t}");
    let id = t["request_id"].as_str().unwrap();
    assert!(
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
        "{id}"
    );
    assert!(lower_hex64(&t["commit"]), "{t}");
    let (_, n) = a.nonce(&h, id, &[5; 32]).await;
    assert_eq!(n.as_object().unwrap().len(), 1, "{n}");
    assert!(lower_hex64(&n["nh"]), "{n}");
    assert_eq!(a.poll(&h, id).await.1, json!({"status": "pending"}));
    h.host.deny_pairing(id).unwrap();
    assert_eq!(a.poll(&h, id).await.1, json!({"status": "denied"}));
}

#[tokio::test]
async fn v1_over_plain_unchanged() {
    let h = Harness::new().await;
    let r: Value = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&json!({"device_id": "old-tv", "device_name": "Old TV"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(r["code"].as_str().is_some_and(|c| c.len() == 4), "{r}");
    assert!(r.get("pair").is_none() && r.get("commit").is_none(), "{r}");
    // Listed at once, with the code it was given
    assert_eq!(
        h.host.pending_pairings()[0].code,
        r["code"].as_str().unwrap()
    );
    let p = h.pair_with("old-tv-2", Some(TV_CERT)).await;
    assert_eq!(p["status"], "approved");
    let cfg = h.host.store().get();
    let d = cfg
        .devices
        .iter()
        .find(|d| d.device_id == "old-tv-2")
        .unwrap();
    assert!(!d.link_tls);
    assert!(d.client_cert_sha256.is_some());
}

/// Review I1: requests that never send their nonce, from more addresses than their cap, keep
/// no real TV out, v1 or v2, and push out no listed request.
#[tokio::test]
async fn unrevealed_requests_keep_no_tv_out() {
    let h = Harness::new().await;
    let real = Tv::moonlight(&h, "127.0.0.2");
    let (listed, _, _) = real.reveal(&h, &[1; 32]).await;
    for i in 1..=12 {
        let rogue = Tv::other(&h, &format!("127.0.1.{i}"));
        let (st, t) = rogue.request(&h, json!({})).await;
        assert_eq!(st, 200, "{t}");
    }
    // The listed TV's id, and its address
    let by_id = Tv::other(&h, "127.0.2.1");
    let (st, t) = by_id
        .request(&h, json!({"device_id": "tv-127.0.0.2"}))
        .await;
    assert_eq!(st, 200, "{t}");
    let (st, t) = Tv::other(&h, "127.0.0.2")
        .request(&h, json!({"device_id": "rogue"}))
        .await;
    assert_eq!(st, 200, "{t}");
    assert_eq!(real.poll(&h, &listed).await.1["status"], "pending");
    // A plain v1 TV and another v2 TV are listed
    let p = h.pair_with("old-tv", None).await;
    assert_eq!(p["status"], "approved", "{p}");
    let (other, _, _) = Tv::moonlight(&h, "127.0.0.3").reveal(&h, &[2; 32]).await;
    let ids: Vec<String> = h
        .host
        .pending_pairings()
        .into_iter()
        .map(|r| r.request_id)
        .collect();
    assert_eq!(ids, [listed, other]);
}

#[tokio::test]
async fn unrevealed_request_is_dropped_after_the_nonce_deadline() {
    let h = Harness::with(|o| o.nonce_deadline = Duration::from_millis(200)).await;
    let tv = Tv::moonlight(&h, "127.0.0.2");
    let (st, t) = tv.request(&h, json!({})).await;
    assert_eq!(st, 200, "{t}");
    let id = t["request_id"].as_str().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (st, e) = tv.nonce(&h, id, &[1; 32]).await;
    assert_eq!((st, e["error"].as_str()), (404, Some("not_found")), "{e}");
    assert_eq!(tv.poll(&h, id).await.0, 404);
    assert!(h.host.pending_pairings().is_empty());
}

async fn plain_request(h: &Harness, body: Value) -> (u16, Value) {
    let r = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&body)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
}

/// Review M1: a plain request for an encrypted device, by its id or its certificate, is
/// refused and leaves the device as it is.
#[tokio::test]
async fn plain_request_for_encrypted_device_is_refused() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h, "127.0.0.2");
    // A plain request with this TV's certificate made before it paired encrypted
    let (st, late) = plain_request(
        &h,
        json!({"device_id": "late", "device_name": "Late", "moonlight_cert": tv.pem}),
    )
    .await;
    assert_eq!(st, 200, "{late}");
    let (id, _, _) = tv.reveal(&h, &[1; 32]).await;
    h.host.approve_pairing(&id).await.unwrap();
    let before = h.host.store().get().devices;
    for body in [
        json!({"device_id": "tv-127.0.0.2", "device_name": "Rogue"}),
        json!({"device_id": "rogue", "device_name": "Rogue", "moonlight_cert": tv.pem}),
    ] {
        let (st, e) = plain_request(&h, body).await;
        assert_eq!(
            (st, e["error"].as_str()),
            (403, Some("tls_required")),
            "{e}"
        );
    }
    let e = h
        .host
        .approve_pairing(late["request_id"].as_str().unwrap())
        .await
        .unwrap_err();
    assert_eq!(e.code.as_str(), "tls_required");
    assert_eq!(h.host.store().get().devices, before);
    // A plain device re-pairs plain as before
    h.pair_with("old-tv", Some(TV_CERT)).await;
    assert_eq!(
        h.pair_with("old-tv", Some(TV_CERT)).await["status"],
        "approved"
    );
}

/// Two TVs over TLS, one with its code listed and one before its nonce, and a plain request:
/// their ids.
async fn waiting(h: &Harness) -> (String, (Tv, String), String) {
    let (listed, _, _) = Tv::moonlight(h, "127.0.0.2").reveal(h, &[1; 32]).await;
    let hidden = Tv::other(h, "127.0.0.3");
    let (st, t) = hidden.request(h, json!({})).await;
    assert_eq!(st, 200, "{t}");
    let hidden_id = t["request_id"].as_str().unwrap().to_string();
    let (st, p) = plain_request(h, json!({"device_id": "old", "device_name": "Old"})).await;
    assert_eq!(st, 200, "{p}");
    let plain = p["request_id"].as_str().unwrap().to_string();
    assert_eq!(h.host.pending_pairings().len(), 2);
    (listed, (hidden, hidden_id), plain)
}

/// Only the plain request of [`waiting`] is left, and it can be approved.
async fn only_plain_left(h: &Harness, listed: &str, hidden: (Tv, String), plain: &str) {
    let ids: Vec<_> = h
        .host
        .pending_pairings()
        .into_iter()
        .map(|p| p.request_id)
        .collect();
    assert_eq!(ids, [plain]);
    let e = h.host.approve_pairing(listed).await.unwrap_err();
    assert_eq!(e.code.as_str(), "not_found", "{e}");
    let e = h
        .host
        .pair_nonce(&hidden.1, hidden.0.cert_sha256, [2; 32])
        .unwrap_err();
    assert_eq!(e.code.as_str(), "not_found", "{e}");
    h.host.approve_pairing(plain).await.unwrap();
    assert!(h.host.devices().iter().all(|d| !d.encrypted));
}

/// T7 review m1: a TV that saw the old key can't be approved after a reset.
#[tokio::test]
async fn reset_drops_waiting_v2_requests() {
    let h = Harness::new().await;
    let (listed, hidden, plain) = waiting(&h).await;
    h.host.reset_link_identity().unwrap();
    only_plain_left(&h, &listed, hidden, &plain).await;
}

/// Settings to restore, their key file's folder, and a folder for a Host with its own key.
fn to_restore() -> (HostConfig, PathBuf, PathBuf) {
    let folder = || {
        let d =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pv-pairv2-{}", random_uuid()));
        std::fs::create_dir_all(&d).unwrap();
        d
    };
    let (old, d) = (folder(), folder());
    let (key, _) = load_or_create(Some(&old), None).unwrap();
    let cfg = HostConfig {
        host_id: "11111111-2222-4333-8444-555555555555".into(),
        link_spki: Some(spki_hex(&key)),
        ..Default::default()
    };
    (cfg, old, d)
}

/// The same when restored settings bring their own key, taken before the approval
/// (`adopt_first`) or by it.
async fn restored_key_drops_waiting_v2_requests(adopt_first: bool) {
    let (cfg, old, d) = to_restore();
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    let (listed, hidden, plain) = waiting(&h).await;
    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    std::fs::write(d.join("host.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
    if adopt_first {
        assert!(h.host.store().adopt_restored());
    } else {
        let e = h.host.approve_pairing(&listed).await.unwrap_err();
        assert_eq!(e.code.as_str(), "not_found", "{e}");
    }
    assert_eq!(Some(hex(&spki(&h))), cfg.link_spki);
    only_plain_left(&h, &listed, hidden, &plain).await;
}

#[tokio::test]
async fn adopted_key_drops_waiting_v2_requests() {
    restored_key_drops_waiting_v2_requests(true).await;
}

#[tokio::test]
async fn approval_that_takes_a_restored_key_is_refused() {
    restored_key_drops_waiting_v2_requests(false).await;
}

async fn host_in(d: &Path) -> Harness {
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    Harness::with_store(store, |_| {}).await
}

/// (device, encrypted, pair_again) as the window reads them.
fn marks(h: &Harness) -> Vec<(String, bool, bool)> {
    let row = |d: DeviceView| (d.device_id, d.encrypted, d.pair_again);
    h.host.devices().into_iter().map(row).collect()
}

/// T7 review m9: host.json is restored, a TV pairs, then its key file arrives.
#[tokio::test]
async fn device_paired_before_the_restored_key_arrives_must_pair_again() {
    let (cfg, old, d) = to_restore();
    let h = host_in(&d).await;
    std::fs::write(d.join("host.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
    assert!(h.host.store().adopt_restored());
    assert_ne!(Some(hex(&spki(&h))), cfg.link_spki);
    let (id, _, _) = Tv::moonlight(&h, "127.0.0.2").reveal(&h, &[1; 32]).await;
    assert!(h.host.approve_pairing(&id).await.unwrap().pair_again);
    let (_, p) = plain_request(&h, json!({"device_id": "old", "device_name": "Old"})).await;
    let plain = p["request_id"].as_str().unwrap();
    h.host.approve_pairing(plain).await.unwrap();
    let marked = [
        ("tv-127.0.0.2".to_string(), true, true),
        ("old".to_string(), false, false),
    ];
    assert_eq!(marks(&h), marked);

    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    let h = host_in(&d).await;
    assert_eq!(Some(hex(&spki(&h))), cfg.link_spki);
    assert_eq!(marks(&h), marked);

    // Paired again, under the restored key
    let (id, _, _) = Tv::moonlight(&h, "127.0.0.2").reveal(&h, &[2; 32]).await;
    assert!(!h.host.approve_pairing(&id).await.unwrap().pair_again);
    assert!(marks(&h).contains(&("tv-127.0.0.2".to_string(), true, false)));
}

/// The restore lands between the approval's own check of host.json and its save. The check
/// reads the old settings from a FIFO, which the restored file replaces while it reads.
#[cfg(unix)]
#[tokio::test]
async fn device_whose_save_takes_restored_settings_must_pair_again() {
    use std::io::Write;
    let (cfg, old, d) = to_restore();
    let h = host_in(&d).await;
    let (id, _, _) = Tv::moonlight(&h, "127.0.0.2").reveal(&h, &[1; 32]).await;
    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    std::fs::write(old.join("host.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
    let path = d.join("host.json");
    let fresh = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(made.unwrap().success());
    let restore = std::thread::spawn(move || {
        // Opens once the check has opened it to read
        let mut fifo = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        std::fs::rename(old.join("host.json"), &path).unwrap();
        fifo.write_all(&fresh).unwrap();
    });
    assert!(h.host.approve_pairing(&id).await.unwrap().pair_again);
    restore.join().unwrap();
    assert_eq!(Some(hex(&spki(&h))), cfg.link_spki);
    assert_eq!(marks(&h), [("tv-127.0.0.2".to_string(), true, true)]);
}
