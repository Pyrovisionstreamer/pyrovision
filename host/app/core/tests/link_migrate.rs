//! Moving a paired TV to the encrypted link (design link-encryption.md §6-7, docs/link-api.md
//! "Encrypted link"): the token-keyed proof, the token upgrade over TLS, and the refusals of an
//! encrypted device's token on plain HTTP or with another certificate.

mod common;
#[path = "common/tls.rs"]
mod tls;

use common::*;
use futures_util::StreamExt;
use pyrovision_host_core::host::{UPGRADES_PER_WINDOW, UPGRADE_TOKEN_TTL};
use pyrovision_host_core::link_identity::{spki_hex, KEY_FILE};
use pyrovision_host_core::link_tls::{PeerCert, TlsInfo};
use pyrovision_host_core::pairing::link_proof;
use pyrovision_host_core::store::{PairedDevice, Store};
use pyrovision_host_core::util::hex;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tls::*;

fn link_addr(h: &Harness) -> SocketAddr {
    h.link.trim_start_matches("http://").parse().unwrap()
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

/// One TV's TLS side: its client certificate, pinned to the Host's key.
struct Tv {
    cfg: Arc<rustls::ClientConfig>,
    cert_sha256: [u8; 32],
    pem: String,
}

impl Tv {
    /// The Moonlight-shaped fixture certificate.
    fn moonlight(h: &Harness) -> Tv {
        let (cert, key) = (
            tls_fixture("moonlight-rsa2048.pem"),
            tls_fixture("moonlight-rsa2048.key"),
        );
        let (der, _) = client_identity(&cert, &key);
        Tv {
            cfg: tls_client(h.host.link_identity().spki_sha256, Some((&cert, &key))),
            cert_sha256: Sha256::digest(der.as_ref()).into(),
            pem: std::fs::read_to_string(&cert).unwrap(),
        }
    }

    /// Another certificate, made here.
    fn other(h: &Harness) -> Tv {
        let c = rcgen::generate_simple_self_signed(vec!["tv".into()]).unwrap();
        let der = CertificateDer::from(c.cert.der().to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(c.signing_key.serialize_der()));
        Tv {
            cert_sha256: Sha256::digest(der.as_ref()).into(),
            pem: c.cert.pem(),
            cfg: tls_client_der(h.host.link_identity().spki_sha256, der, key),
        }
    }

    /// A TLS client without a certificate.
    fn anonymous(h: &Harness) -> Tv {
        Tv {
            cfg: tls_client(h.host.link_identity().spki_sha256, None),
            cert_sha256: [0; 32],
            pem: String::new(),
        }
    }

    async fn call(
        &self,
        h: &Harness,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut s = tls_connect(link_addr(h), self.cfg.clone()).await.unwrap();
        let text = body.map(|b| b.to_string());
        let (status, body) = http_over_with(&mut s, method, path, token, text.as_deref()).await;
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    async fn upgrade(&self, h: &Harness, token: &str) -> (u16, Value) {
        self.call(h, "POST", "/v1/link/upgrade", Some(token), Some(json!({})))
            .await
    }

    async fn status(&self, h: &Harness, token: &str) -> u16 {
        self.call(h, "GET", "/v1/status", Some(token), None).await.0
    }

    async fn prove(&self, h: &Harness, device_id: &str, nonce: [u8; 32]) -> (u16, Value) {
        let body = json!({"device_id": device_id, "nonce": hex(&nonce)});
        self.call(h, "POST", "/v1/link/prove", None, Some(body))
            .await
    }
}

async fn plain_status(h: &Harness, token: &str) -> (u16, Value) {
    let r = h.get(token, "/v1/status").send().await.unwrap();
    let st = r.status().as_u16();
    (st, r.json().await.unwrap_or(Value::Null))
}

fn device(h: &Harness, id: &str) -> PairedDevice {
    h.host
        .store()
        .read(|c| c.devices.iter().find(|d| d.device_id == id).cloned())
        .unwrap()
}

/// Pair `id` plainly with `tv`'s certificate as `moonlight_cert` (the record then knows it).
async fn pair_plain_with_cert(h: &Harness, id: &str, tv: &Tv) -> String {
    h.pair_with(id, Some(&tv.pem)).await["token"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A TV paired plainly, then moved: upgraded and its new token used once. The new token.
async fn moved(h: &Harness, id: &str, tv: &Tv) -> String {
    let old = pair_plain_with_cert(h, id, tv).await;
    let (st, v) = tv.upgrade(h, &old).await;
    assert_eq!(st, 200, "{v}");
    let new = v["token"].as_str().unwrap().to_string();
    assert_eq!(tv.status(h, &new).await, 200);
    new
}

fn nonce(n: u8) -> [u8; 32] {
    [n; 32]
}

#[test]
fn proof_matches_vectors() {
    let v: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../testdata/link-encryption-vectors.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for case in v["proof"].as_array().unwrap() {
        let k: [u8; 32] = Sha256::digest(case["token"].as_str().unwrap().as_bytes()).into();
        let got = link_proof(
            &k,
            &unhex(case["s"].as_str().unwrap()),
            &unhex(case["cert_c"].as_str().unwrap()),
            &unhex(case["nonce"].as_str().unwrap()),
        );
        assert_eq!(hex(&got), case["proof"].as_str().unwrap());
    }
}

#[tokio::test]
async fn prove_answers_the_proof_of_the_devices_token() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let token = h.pair("tv-1").await;
    let (st, v) = tv.prove(&h, "tv-1", nonce(7)).await;
    assert_eq!(st, 200, "{v}");
    let k: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let want = link_proof(
        &k,
        &h.host.link_identity().spki_sha256,
        &tv.cert_sha256,
        &nonce(7),
    );
    assert_eq!(v["proof"], hex(&want));
    assert_eq!(
        h.host.link_prove("tv-1", tv.cert_sha256, nonce(7)),
        want,
        "the route answers Host::link_prove"
    );
}

#[tokio::test]
async fn unknown_device_gets_well_formed_proof() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let (st, a) = tv.prove(&h, "tv-unknown", nonce(1)).await;
    assert_eq!(st, 200, "{a}");
    let (_, b) = tv.prove(&h, "tv-unknown", nonce(2)).await;
    let (_, a2) = tv.prove(&h, "tv-unknown", nonce(1)).await;
    assert!(lower_hex64(&a["proof"]), "{a}");
    assert!(lower_hex64(&b["proof"]), "{b}");
    assert_ne!(a["proof"], b["proof"], "differs per nonce");
    assert_eq!(
        a["proof"], a2["proof"],
        "stable within a run, like a real one"
    );
}

#[tokio::test]
async fn prove_over_plain_is_400() {
    let h = Harness::new().await;
    h.pair("tv-1").await;
    let r = h
        .http
        .post(format!("{}/v1/link/prove", h.link))
        .json(&json!({"device_id": "tv-1", "nonce": hex(&nonce(1))}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    // And over TLS without a client certificate
    let (st, _) = Tv::anonymous(&h).prove(&h, "tv-1", nonce(1)).await;
    assert_eq!(st, 400);
    // And a nonce that isn't 64 lowercase hex
    let tv = Tv::moonlight(&h);
    let body = json!({"device_id": "tv-1", "nonce": "AB".repeat(32)});
    let (st, _) = tv
        .call(&h, "POST", "/v1/link/prove", None, Some(body))
        .await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn prove_is_rate_limited_per_address() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    for i in 0..6 {
        let (st, v) = tv.prove(&h, "tv-1", nonce(i)).await;
        assert_eq!(st, 200, "{i}: {v}");
    }
    let (st, v) = tv.prove(&h, "tv-1", nonce(9)).await;
    assert_eq!(st, 409, "{v}");
    // Pairing keeps its own budget
    h.pair("tv-2").await;
}

#[tokio::test]
async fn upgrade_rotates_token() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{v}");
    assert!(lower_hex64(&v["token"]), "{v}");
    let new = v["token"].as_str().unwrap();
    assert_ne!(new, old);
    assert_eq!(tv.status(&h, new).await, 200);
    let d = device(&h, "tv-1");
    assert_eq!(d.token_sha256, hex(&Sha256::digest(new.as_bytes())));
    assert!(d.link_tls);
    assert_eq!(d.client_cert_sha256, Some(hex(&tv.cert_sha256)));
    // The old token is gone, on either transport
    assert_eq!(tv.status(&h, &old).await, 401);
    assert_eq!(plain_status(&h, &old).await.0, 401);
}

#[tokio::test]
async fn upgrade_over_plain_is_400() {
    let h = Harness::new().await;
    let old = h.pair("tv-1").await;
    let r = h
        .post(&old, "/v1/link/upgrade", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    assert_eq!(plain_status(&h, &old).await.0, 200);
    // Without a client certificate too
    let (st, _) = Tv::anonymous(&h).upgrade(&h, &old).await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn upgrade_with_an_unknown_token_is_401() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let (st, v) = tv.upgrade(&h, &"0".repeat(64)).await;
    assert_eq!(st, 401, "{v}");
}

/// Carried item 1: nothing changes on the device until the new token's first use.
#[tokio::test]
async fn old_token_works_until_new_one_is_used() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let before = device(&h, "tv-1");
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{v}");
    let new = v["token"].as_str().unwrap().to_string();
    assert_eq!(device(&h, "tv-1").token_sha256, before.token_sha256);
    assert!(
        !device(&h, "tv-1").link_tls,
        "link_tls waits for the first use"
    );
    assert_eq!(plain_status(&h, &old).await.0, 200, "old on plain");
    assert_eq!(tv.status(&h, &old).await, 200, "old over TLS");
    assert_eq!(tv.status(&h, &new).await, 200);
    assert!(device(&h, "tv-1").link_tls);
    assert_eq!(tv.status(&h, &old).await, 401);
    let (st, v) = plain_status(&h, &new).await;
    assert_eq!((st, v["error"].as_str()), (403, Some("tls_required")));
}

#[tokio::test]
async fn new_token_on_plain_is_tls_required_and_not_a_first_use() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, v) = plain_status(&h, &new).await;
    assert_eq!((st, v["error"].as_str()), (403, Some("tls_required")));
    assert!(!device(&h, "tv-1").link_tls);
    assert_eq!(plain_status(&h, &old).await.0, 200);
    // From another certificate it isn't a first use either
    let (st, v) = Tv::other(&h)
        .call(&h, "GET", "/v1/status", Some(&new), None)
        .await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
    assert!(!device(&h, "tv-1").link_tls);
    assert_eq!(tv.status(&h, &new).await, 200);
}

#[tokio::test]
async fn repeat_upgrade_returns_same_token() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let a = tv.upgrade(&h, &old).await.1;
    let b = tv.upgrade(&h, &old).await.1;
    assert!(lower_hex64(&a["token"]), "{a}");
    assert_eq!(a["token"], b["token"]);
}

#[tokio::test]
async fn unused_new_token_lapses_old_keeps_working() {
    let h = Harness::with(|o| o.upgrade_token_ttl = Duration::from_millis(300)).await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let a = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(tv.status(&h, &a).await, 401);
    assert_eq!(plain_status(&h, &old).await.0, 200);
    assert!(!device(&h, "tv-1").link_tls);
    // The next upgrade issues another
    let (st, b) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{b}");
    assert_ne!(b["token"].as_str().unwrap(), a);
    assert_eq!(UPGRADE_TOKEN_TTL, Duration::from_secs(600));
}

/// Carried item 1: a Host restart before the first use keeps the old token.
#[tokio::test]
async fn old_token_survives_a_restart_before_first_use() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-migrate-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let open = || Store::open(&dir.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(open(), |_| {}).await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    drop(h);
    let h = Harness::with_store(open(), |_| {}).await;
    let tv = Tv::moonlight(&h);
    assert_eq!(
        tv.status(&h, &new).await,
        401,
        "the pending token was memory only"
    );
    assert_eq!(plain_status(&h, &old).await.0, 200);
    // The TV moves again with the old token over its pinned link
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{v}");
    let again = v["token"].as_str().unwrap().to_string();
    assert_eq!(tv.status(&h, &again).await, 200);
    assert!(device(&h, "tv-1").link_tls);
    assert!(!device(&h, "tv-1").pair_again);
    // And the swap was saved
    drop(h);
    let h = Harness::with_store(open(), |_| {}).await;
    assert!(device(&h, "tv-1").link_tls);
    assert_eq!(Tv::moonlight(&h).status(&h, &again).await, 200);
}

/// Carried item 2: an encrypted device may upgrade again with its current token, from its
/// certificate, and may still ask for a proof.
#[tokio::test]
async fn an_encrypted_device_can_move_again() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let current = moved(&h, "tv-1", &tv).await;
    let (st, v) = tv.prove(&h, "tv-1", nonce(3)).await;
    assert_eq!(st, 200, "{v}");
    let k: [u8; 32] = Sha256::digest(current.as_bytes()).into();
    let want = link_proof(
        &k,
        &h.host.link_identity().spki_sha256,
        &tv.cert_sha256,
        &nonce(3),
    );
    assert_eq!(v["proof"], hex(&want));
    let (st, v) = tv.upgrade(&h, &current).await;
    assert_eq!(st, 200, "{v}");
    let next = v["token"].as_str().unwrap().to_string();
    assert_eq!(tv.upgrade(&h, &current).await.1["token"], v["token"]);
    assert_eq!(
        tv.status(&h, &current).await,
        200,
        "until the next one is used"
    );
    assert_eq!(tv.status(&h, &next).await, 200);
    assert_eq!(tv.status(&h, &current).await, 401);
    // Another certificate can't
    let (st, v) = Tv::other(&h).upgrade(&h, &next).await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
}

/// Carried item 3: the events socket is a first use.
#[tokio::test]
async fn first_use_on_the_events_socket() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let mut ws = events_over_tls(&h, &tv, &new).await;
    let first = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap();
    assert!(first.is_some_and(|m| m.is_ok()));
    assert!(device(&h, "tv-1").link_tls);
    assert_eq!(plain_status(&h, &old).await.0, 401);
}

/// Carried item 3: a route without the `Device` extractor counts too.
#[tokio::test]
async fn first_use_on_hello() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _) = tv.call(&h, "GET", "/v1/hello", Some(&new), None).await;
    assert_eq!(st, 200);
    assert!(device(&h, "tv-1").link_tls);
    assert_eq!(plain_status(&h, &old).await.0, 401);
}

#[tokio::test]
async fn upgrade_with_other_recorded_cert_is_403_wrong_client() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let (st, v) = Tv::other(&h).upgrade(&h, &old).await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
    // Nothing changed, and the real TV still moves
    assert_eq!(plain_status(&h, &old).await.0, 200);
    assert_eq!(tv.upgrade(&h, &old).await.0, 200);
}

/// A record from before the certificate was noted, whose engine client is `uuid`.
fn engine_only_record(h: &Harness, id: &str, uuid: &str, engine_cert: Option<&str>) {
    h.host.store().update_quiet(|c| {
        let d = c.devices.iter_mut().find(|d| d.device_id == id).unwrap();
        d.client_cert_sha256 = None;
        d.engine_client_uuid = Some(uuid.into());
    });
    let mut s = h.engine.state.lock().unwrap();
    s.clients.push(MockClient {
        uuid: uuid.into(),
        name: "Living room Fire TV".into(),
        cert: "engine-cert".into(),
        perm: PERM_DEFAULT,
    });
    if let Some(c) = engine_cert {
        let mut f = serde_json::Map::new();
        f.insert("cert_sha256".into(), json!(c));
        s.client_fields.insert(uuid.into(), f);
    }
}

const UUID: &str = "5E1F0000-0000-4000-8000-000000000001";

#[tokio::test]
async fn upgrade_with_engine_cert_mismatch_is_403() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = h.pair("tv-1").await;
    engine_only_record(&h, "tv-1", UUID, Some(&hex(&Tv::other(&h).cert_sha256)));
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
    assert_eq!(plain_status(&h, &old).await.0, 200);
}

#[tokio::test]
async fn upgrade_binds_the_engines_cert() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = h.pair("tv-1").await;
    engine_only_record(&h, "tv-1", UUID, Some(&hex(&tv.cert_sha256)));
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(tv.status(&h, v["token"].as_str().unwrap()).await, 200);
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256,
        Some(hex(&tv.cert_sha256))
    );
}

#[tokio::test]
async fn an_engine_that_cant_answer_binds_nothing() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = h.pair("tv-1").await;
    engine_only_record(&h, "tv-1", UUID, Some(&hex(&tv.cert_sha256)));
    h.engine.stop().await;
    let (st, v) = Tv::other(&h).upgrade(&h, &old).await;
    assert_eq!((st, v["error"].as_str()), (503, Some("engine_unavailable")));
    assert_eq!(plain_status(&h, &old).await.0, 200);
}

#[tokio::test]
async fn first_upgrade_binds_when_nothing_known() {
    let h = Harness::new().await;
    let tv = Tv::other(&h);
    let old = h.pair("tv-1").await;
    assert_eq!(device(&h, "tv-1").client_cert_sha256, None);
    let (st, v) = tv.upgrade(&h, &old).await;
    assert_eq!(st, 200, "{v}");
    // While it is pending, another certificate is refused
    let (st, w) = Tv::moonlight(&h).upgrade(&h, &old).await;
    assert_eq!((st, w["error"].as_str()), (403, Some("wrong_client")));
    assert_eq!(tv.status(&h, v["token"].as_str().unwrap()).await, 200);
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256,
        Some(hex(&tv.cert_sha256))
    );
}

#[tokio::test]
async fn encrypted_device_on_plain_gets_403_tls_required() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let token = moved(&h, "tv-1", &tv).await;
    for path in ["/v1/status", "/v1/sources", "/v1/time"] {
        let r = h.get(&token, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 403, "{path}");
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["error"], "tls_required", "{path}");
    }
    let r = h
        .post(&token, "/v1/client/stats", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    // The plain events socket is refused the same way, never with a 401
    let url = format!("{}/v1/events", h.link.replace("http://", "ws://"));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    match tokio_tungstenite::connect_async(req).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => assert_eq!(r.status(), 403),
        other => panic!("{other:?}"),
    }
    assert_eq!(tv.status(&h, &token).await, 200);
}

#[tokio::test]
async fn encrypted_device_wrong_client_cert_is_403() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let token = moved(&h, "tv-1", &tv).await;
    let (st, v) = Tv::other(&h)
        .call(&h, "GET", "/v1/status", Some(&token), None)
        .await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
    let (st, v) = Tv::anonymous(&h)
        .call(&h, "GET", "/v1/status", Some(&token), None)
        .await;
    assert_eq!((st, v["error"].as_str()), (403, Some("wrong_client")));
    assert_eq!(tv.status(&h, &token).await, 200);
}

#[tokio::test]
async fn plain_device_unchanged() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv-1").await;
    assert_eq!(plain_status(&h, &token).await.0, 200);
    let r = h.get(&token, "/v1/sources").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    // Over TLS with its certificate too, without moving
    let tv = Tv::moonlight(&h);
    let token = pair_plain_with_cert(&h, "tv-2", &tv).await;
    assert_eq!(tv.status(&h, &token).await, 200);
    assert_eq!(plain_status(&h, &token).await.0, 200);
    assert!(!device(&h, "tv-2").link_tls);
}

/// Carried item 4: three recoveries back to back plus one forced move in a window; no more.
#[tokio::test]
async fn upgrades_are_limited_per_device() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let mut token = pair_plain_with_cert(&h, "tv-1", &tv).await;
    assert_eq!(UPGRADES_PER_WINDOW, 4);
    for i in 0..UPGRADES_PER_WINDOW {
        let (st, v) = tv.upgrade(&h, &token).await;
        assert_eq!(st, 200, "{i}: {v}");
        // A repeat (a lost answer) costs nothing
        assert_eq!(tv.upgrade(&h, &token).await.1["token"], v["token"]);
        token = v["token"].as_str().unwrap().to_string();
        assert_eq!(tv.status(&h, &token).await, 200);
    }
    let (st, v) = tv.upgrade(&h, &token).await;
    assert_eq!((st, v["error"].as_str()), (409, Some("conflict")));
    assert_eq!(tv.status(&h, &token).await, 200, "the token still works");
    // Another device has its own budget
    let other = Tv::other(&h);
    let t2 = pair_plain_with_cert(&h, "tv-2", &other).await;
    assert_eq!(other.upgrade(&h, &t2).await.0, 200);
}

#[tokio::test]
async fn upgrades_come_back_after_the_window() {
    let h = Harness::with(|o| o.upgrade_window = Duration::from_millis(300)).await;
    let tv = Tv::moonlight(&h);
    let mut token = pair_plain_with_cert(&h, "tv-1", &tv).await;
    for _ in 0..UPGRADES_PER_WINDOW {
        token = tv.upgrade(&h, &token).await.1["token"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(tv.status(&h, &token).await, 200);
    }
    assert_eq!(tv.upgrade(&h, &token).await.0, 409);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(tv.upgrade(&h, &token).await.0, 200);
}

/// Carried item 5: an unpair drops the pending token with the device.
#[tokio::test]
async fn unpair_drops_the_pending_token() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    h.host.unpair("tv-1").await.unwrap();
    assert_eq!(tv.upgrade(&h, &old).await.0, 401);
    assert_eq!(tv.status(&h, &new).await, 401);
    // Paired again under the same id: the old pending token never comes back
    let again = pair_plain_with_cert(&h, "tv-1", &tv).await;
    assert_eq!(tv.status(&h, &new).await, 401);
    assert_eq!(plain_status(&h, &again).await.0, 200);
    assert!(!device(&h, "tv-1").link_tls);
}

/// A plain re-pair (old app, or the Host's own approval) of a device with a pending token
/// drops that token.
#[tokio::test]
async fn a_new_pairing_drops_the_pending_token() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let again = pair_plain_with_cert(&h, "tv-1", &tv).await;
    assert_eq!(tv.status(&h, &new).await, 401);
    assert_eq!(plain_status(&h, &again).await.0, 200);
}

type TlsWs =
    tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>;

async fn events_over_tls(h: &Harness, tv: &Tv, token: &str) -> TlsWs {
    let s = tls_connect(link_addr(h), tv.cfg.clone()).await.unwrap();
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        "ws://127.0.0.1/v1/events",
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio_tungstenite::client_async(req, s).await.unwrap().0
}

/// Whether the socket ends (closed or failed) within 3 s, other frames skipped.
async fn ends<S>(ws: &mut tokio_tungstenite::WebSocketStream<S>) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        match tokio::time::timeout_at(deadline, ws.next()).await {
            Err(_) => return false,
            Ok(None) | Ok(Some(Err(_))) => return true,
            Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_)))) => return true,
            Ok(Some(Ok(_))) => {}
        }
    }
}

/// Whether a TLS connection that sent nothing is closed by the Host within 3 s.
async fn closed(s: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>) -> bool {
    use tokio::io::AsyncReadExt;
    let mut b = [0u8; 64];
    matches!(
        tokio::time::timeout(Duration::from_secs(3), s.read(&mut b)).await,
        Ok(Ok(0)) | Ok(Err(_))
    )
}

/// Carried item 6 (T3 review M3): a reset ends the connections made under the old key.
#[tokio::test]
async fn a_reset_ends_live_tls_connections() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let token = moved(&h, "tv-1", &tv).await;
    let mut ws = events_over_tls(&h, &tv, &token).await;
    let mut idle = tls_connect(link_addr(&h), tv.cfg.clone()).await.unwrap();
    let plain_tv = h.pair("tv-2").await;
    let mut plain_ws = plain_events(&h, &plain_tv).await;
    h.host.reset_link_identity().unwrap();
    assert!(
        ends(&mut ws).await,
        "the events socket under the old key ended"
    );
    assert!(
        closed(&mut idle).await,
        "an idle connection under the old key closed"
    );
    // Plain connections have no key to lose
    let ping = tokio_tungstenite::tungstenite::Message::Ping(vec![1].into());
    futures_util::SinkExt::send(&mut plain_ws, ping)
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(3), plain_ws.next())
        .await
        .unwrap();
    assert!(got.is_some_and(|m| m.is_ok()));
}

/// Carried item 6: an unpair ends that device's TLS connections, not another's.
#[tokio::test]
async fn an_unpair_ends_the_devices_tls_connections() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let other = Tv::other(&h);
    let token = moved(&h, "tv-1", &tv).await;
    let t2 = moved(&h, "tv-2", &other).await;
    let mut ws = events_over_tls(&h, &tv, &token).await;
    let mut idle = tls_connect(link_addr(&h), tv.cfg.clone()).await.unwrap();
    let mut kept = tls_connect(link_addr(&h), other.cfg.clone()).await.unwrap();
    h.host.unpair("tv-1").await.unwrap();
    assert!(ends(&mut ws).await);
    assert!(closed(&mut idle).await);
    let (st, _) = http_over_with(&mut kept, "GET", "/v1/status", Some(&t2), None).await;
    assert_eq!(st, 200, "the other TV's connection is still open");
}

type PlainWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn plain_events(h: &Harness, token: &str) -> PlainWs {
    let url = format!("{}/v1/events", h.link.replace("http://", "ws://"));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

/// Whether the socket answers a ping within 3 s.
async fn pongs<S>(ws: &mut tokio_tungstenite::WebSocketStream<S>) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio_tungstenite::tungstenite::Message;
    if futures_util::SinkExt::send(ws, Message::Ping(vec![9].into()))
        .await
        .is_err()
    {
        return false;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        match tokio::time::timeout_at(deadline, ws.next()).await {
            Ok(Some(Ok(Message::Pong(p)))) if p.as_ref() == [9] => return true,
            Ok(Some(Ok(Message::Close(_)))) | Ok(Some(Err(_))) | Ok(None) | Err(_) => return false,
            Ok(Some(Ok(_))) => {}
        }
    }
}

/// T5 review I1: a plain events socket opened with the old token ends at the move, so whoever
/// read that token in clear stops getting the TV's events. Other sockets stay.
#[tokio::test]
async fn a_move_ends_the_devices_plain_event_sockets() {
    let h = Harness::new().await;
    let tv = Tv::moonlight(&h);
    let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
    let t2 = h.pair("tv-2").await;
    let mut sniffed = plain_events(&h, &old).await;
    let mut other = plain_events(&h, &t2).await;
    assert!(pongs(&mut sniffed).await, "open before the move");
    let new = tv.upgrade(&h, &old).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        pongs(&mut sniffed).await,
        "the upgrade alone changes nothing"
    );
    let mut ws = events_over_tls(&h, &tv, &new).await;
    assert!(
        ends(&mut sniffed).await,
        "the old token's plain socket ended"
    );
    assert!(device(&h, "tv-1").link_tls);
    assert!(pongs(&mut ws).await, "the TV's own socket stays");
    assert!(pongs(&mut other).await, "another TV's plain socket stays");
}

/// T5 review m1: an unknown id's proof is keyed by the saved link key, so a restart doesn't
/// tell it apart from a paired one.
#[tokio::test]
async fn unknown_device_proof_survives_a_restart() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-migrate-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let open = || Store::open(&dir.join("host.json")).unwrap().without_fsync();
    let h = Harness::with_store(open(), |_| {}).await;
    let tv = Tv::moonlight(&h);
    let spki = h.host.link_identity().spki_sha256;
    let before = h.host.link_prove("tv-unknown", tv.cert_sha256, nonce(3));
    drop(h);
    let h = Harness::with_store(open(), |_| {}).await;
    assert_eq!(h.host.link_identity().spki_sha256, spki, "same link key");
    assert_eq!(
        h.host.link_prove("tv-unknown", tv.cert_sha256, nonce(3)),
        before
    );
}

/// T5 review m2: upgrades racing for one device issue one token. The race has no await in
/// it, so it takes threads and many rounds; each round moves the device and races again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_upgrades_issue_one_token() {
    // No rate limit: only the race is under test
    let h = Harness::with(|o| o.upgrade_window = Duration::ZERO).await;
    const RACERS: usize = 8;
    let tv = Tv::moonlight(&h);
    let link_spki = h.host.link_identity().spki_sha256;
    let tls = TlsInfo {
        link_spki,
        client: Some(PeerCert {
            cert_sha256: tv.cert_sha256,
        }),
    };
    let mut token = pair_plain_with_cert(&h, "tv-1", &tv).await;
    for round in 0..40 {
        let gate = Arc::new(tokio::sync::Barrier::new(RACERS));
        let tasks: Vec<_> = (0..RACERS)
            .map(|_| {
                let (host, gate, old, cert) =
                    (h.host.clone(), gate.clone(), token.clone(), tv.cert_sha256);
                tokio::spawn(async move {
                    gate.wait().await;
                    host.link_upgrade(&old, cert, link_spki, None).await
                })
            })
            .collect();
        let mut tokens = Vec::new();
        for t in tasks {
            tokens.push(t.await.unwrap().expect("each racer gets the token"));
        }
        tokens.sort();
        tokens.dedup();
        assert_eq!(tokens.len(), 1, "round {round}: {tokens:?}");
        token = tokens.pop().unwrap();
        let used = h.host.authenticate_link(&token, None, Some(&tls)).unwrap();
        assert_eq!(used.as_deref(), Some("tv-1"), "round {round}");
    }
}

fn folder() -> std::path::PathBuf {
    let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-migrate-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn host_in(d: &std::path::Path) -> Harness {
    let store = Store::open(&d.join("host.json")).unwrap().without_fsync();
    Harness::with_store(store, |_| {}).await
}

/// T7 review m9: host.json is restored with a plain TV, which moves over before the key file
/// arrives.
#[tokio::test]
async fn device_moved_before_the_restored_key_arrives_must_pair_again() {
    let (old, d) = (folder(), folder());
    let h = host_in(&old).await;
    let token = pair_plain_with_cert(&h, "tv-1", &Tv::moonlight(&h)).await;
    let restored = Some(spki_hex(&h.host.link_identity()));
    drop(h);

    let h = host_in(&d).await;
    std::fs::copy(old.join("host.json"), d.join("host.json")).unwrap();
    assert!(h.host.store().adopt_restored());
    assert_eq!(h.host.store().get().link_spki, restored);
    let tv = Tv::moonlight(&h);
    let (st, v) = tv.upgrade(&h, &token).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(tv.status(&h, v["token"].as_str().unwrap()).await, 200);
    let moved = device(&h, "tv-1");
    assert!(moved.link_tls && moved.pair_again);

    std::fs::copy(old.join(KEY_FILE), d.join(KEY_FILE)).unwrap();
    let h = host_in(&d).await;
    assert_eq!(Some(spki_hex(&h.host.link_identity())), restored);
    assert!(device(&h, "tv-1").pair_again);

    // Paired again, under the restored key
    let r = h
        .host
        .pair_request_v2(None, tv.cert_sha256, "tv-1", "TV", None)
        .unwrap();
    h.host
        .pair_nonce(&r.request_id, tv.cert_sha256, nonce(1))
        .unwrap();
    h.host.approve_pairing(&r.request_id).await.unwrap();
    let again = device(&h, "tv-1");
    assert!(again.link_tls && !again.pair_again);
}

/// The key that counts is the connection's, not the one in memory at the save. An upgrade with
/// the new token is a first use too.
#[tokio::test]
async fn move_on_another_keys_connection_must_pair_again() {
    for by_upgrade in [false, true] {
        let h = host_in(&folder()).await;
        let tv = Tv::moonlight(&h);
        let old = pair_plain_with_cert(&h, "tv-1", &tv).await;
        let (_, v) = tv.upgrade(&h, &old).await;
        let new = v["token"].as_str().unwrap();
        let link_spki = [9; 32];
        if by_upgrade {
            h.host
                .link_upgrade(new, tv.cert_sha256, link_spki, None)
                .await
                .unwrap();
        } else {
            let client = Some(PeerCert {
                cert_sha256: tv.cert_sha256,
            });
            let tls = TlsInfo { link_spki, client };
            h.host.authenticate_link(new, None, Some(&tls)).unwrap();
        }
        let moved = device(&h, "tv-1");
        assert!(moved.link_tls && moved.pair_again, "{by_upgrade}");
    }
}
