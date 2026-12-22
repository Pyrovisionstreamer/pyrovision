//! TLS on the link port (design link-encryption.md §4): plain HTTP and TLS 1.3 share 47970, the
//! client certificate reaches the handlers, and silent or half-open handshakes are dropped.

mod common;
#[path = "common/tls.rs"]
mod tls;

use axum::routing::get;
use axum::{Extension, Json, Router};
use common::*;
use futures_util::StreamExt;
use pyrovision_host_core::link::{router, serve_app, LinkLimits};
use pyrovision_host_core::link_identity::LinkIdentity;
use pyrovision_host_core::link_tls::{advertise, server_config, LinkConn};
use pyrovision_host_core::mdns::txt_props;
use pyrovision_host_core::store::{self, Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tls::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn link_addr(h: &Harness) -> SocketAddr {
    h.link.trim_start_matches("http://").parse().unwrap()
}

fn spki(h: &Harness) -> [u8; 32] {
    h.host.link_identity().spki_sha256
}

/// A link server for `h`'s Host on its own port, serving `app` with `limits`.
async fn served(h: &Harness, app: Router, limits: LinkLimits) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve_app(app, h.host.clone(), listener, limits));
    addr
}

/// A router whose one route answers what the handler sees of its connection.
fn conn_router() -> Router {
    Router::new().route(
        "/conn",
        get(|Extension(c): Extension<LinkConn>| async move {
            Json(json!({
                "peer": c.peer.to_string(),
                "tls": c.tls.is_some(),
                "cert": c.tls.and_then(|t| t.client).map(|p| pyrovision_host_core::util::hex(&p.cert_sha256)),
            }))
        }),
    )
}

/// A certificate shaped like the TV's Moonlight one (AndroidCryptoProvider): RSA-2048,
/// self-signed, X.509 v3 with no extensions.
fn moonlight() -> (std::path::PathBuf, std::path::PathBuf) {
    (
        tls_fixture("moonlight-rsa2048.pem"),
        tls_fixture("moonlight-rsa2048.key"),
    )
}

fn moonlight_cert_sha256() -> String {
    let (cert, key) = moonlight();
    let (der, _) = client_identity(&cert, &key);
    pyrovision_host_core::util::hex(&Sha256::digest(der.as_ref()))
}

/// The SPKI SHA-256 of the certificate the server presented on `s`.
fn served_spki(s: &tokio_rustls::client::TlsStream<TcpStream>) -> [u8; 32] {
    let certs = s.get_ref().1.peer_certificates().unwrap();
    let cert = rustls::server::ParsedCertificate::try_from(&certs[0]).unwrap();
    Sha256::digest(cert.subject_public_key_info().as_ref()).into()
}

/// Whether the server closed `s` within `within` (end of stream or a reset).
async fn closed_within(s: &mut TcpStream, within: Duration) -> bool {
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(deadline, s.read(&mut buf)).await {
            Err(_) => return false,
            Ok(Ok(0)) | Ok(Err(_)) => return true,
            Ok(Ok(_)) => continue,
        }
    }
}

/// The first byte and the handshake wait `header_read`; the other times are far above it, so
/// these tests see that bound alone.
fn handshake_limits() -> LinkLimits {
    LinkLimits {
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_millis(500),
        body_read: Duration::from_secs(60),
        idle: Duration::from_secs(60),
        ..LinkLimits::default()
    }
}

#[tokio::test]
async fn plain_and_tls_share_the_port() {
    let h = Harness::new().await;
    let plain: Value = h
        .http
        .get(format!("{}/v1/hello", h.link))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // hello says tls as the Host advertises it, over either (hello_and_txt_say_tls_only_when_advertised)
    let tls_said = Value::from(h.host.link_tls_advertised().then_some(1));
    assert_eq!(plain["tls"], tls_said);
    let mut s = tls_connect(link_addr(&h), tls_client(spki(&h), None))
        .await
        .unwrap();
    assert_eq!(
        s.get_ref().1.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    let (status, body) = http_get_over(&mut s, "/v1/hello").await;
    assert_eq!(status, 200, "{body}");
    let tls: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(tls["tls"], tls_said);
    assert_eq!(tls["id"], plain["id"]);
}

#[tokio::test]
async fn events_socket_over_tls() {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    let (cert, key) = moonlight();
    let s = tls_connect(link_addr(&h), tls_client(spki(&h), Some((&cert, &key))))
        .await
        .unwrap();
    let url = format!("wss://{}/v1/events", link_addr(&h));
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        url.as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::client_async(req, s).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let msg = tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("a status frame within 5 s")
            .unwrap()
            .unwrap();
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            let v: Value = serde_json::from_str(t.as_str()).unwrap();
            if v["type"] == "status" {
                break;
            }
        }
    }
}

#[tokio::test]
async fn silent_connection_is_dropped() {
    let h = Harness::new().await;
    let limits = handshake_limits();
    let addr = served(&h, router(h.host.clone()), limits).await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    assert!(!closed_within(&mut s, Duration::from_millis(200)).await);
    assert!(closed_within(&mut s, limits.header_read + Duration::from_secs(1)).await);
}

#[tokio::test]
async fn silent_after_client_hello_is_dropped() {
    let h = Harness::new().await;
    let limits = handshake_limits();
    let addr = served(&h, router(h.host.clone()), limits).await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    // A handshake record header that promises 512 bytes, then the first few of a ClientHello
    s.write_all(&[
        0x16, 0x03, 0x01, 0x02, 0x00, 0x01, 0x00, 0x01, 0xfc, 0x03, 0x03,
    ])
    .await
    .unwrap();
    assert!(!closed_within(&mut s, Duration::from_millis(200)).await);
    assert!(closed_within(&mut s, limits.header_read + Duration::from_secs(1)).await);
}

#[tokio::test]
async fn tls12_client_is_refused() {
    let h = Harness::new().await;
    let cfg = tls_client_builder(spki(&h), &[&rustls::version::TLS12]).with_no_client_auth();
    assert!(tls_connect(link_addr(&h), Arc::new(cfg)).await.is_err());
}

#[tokio::test]
async fn no_h2_even_when_offered() {
    let h = Harness::new().await;
    let mut cfg = tls_client_builder(spki(&h), rustls::ALL_VERSIONS).with_no_client_auth();
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let mut s = tls_connect(link_addr(&h), Arc::new(cfg)).await.unwrap();
    assert_eq!(s.get_ref().1.alpn_protocol(), None);
    assert_eq!(http_get_over(&mut s, "/v1/hello").await.0, 200);
}

#[tokio::test]
async fn client_cert_reaches_handlers() {
    let h = Harness::new().await;
    let addr = served(&h, conn_router(), LinkLimits::default()).await;
    let get = |body: String| serde_json::from_str::<Value>(&body).unwrap();

    let mut plain = TcpStream::connect(addr).await.unwrap();
    let (status, body) = http_get_over(&mut plain, "/conn").await;
    assert_eq!(status, 200);
    let v = get(body);
    assert_eq!(
        (v["tls"].clone(), v["cert"].clone()),
        (json!(false), Value::Null)
    );
    assert_eq!(v["peer"], plain.local_addr().unwrap().to_string());

    let mut anon = tls_connect(addr, tls_client(spki(&h), None)).await.unwrap();
    let v = get(http_get_over(&mut anon, "/conn").await.1);
    assert_eq!(
        (v["tls"].clone(), v["cert"].clone()),
        (json!(true), Value::Null)
    );

    let (cert, key) = moonlight();
    let mut tv = tls_connect(addr, tls_client(spki(&h), Some((&cert, &key))))
        .await
        .unwrap();
    let v = get(http_get_over(&mut tv, "/conn").await.1);
    assert_eq!(v["tls"], true);
    assert_eq!(v["cert"], moonlight_cert_sha256());
}

/// A resumed session (no certificate sent again) still names the client's certificate.
#[tokio::test]
async fn resumed_session_keeps_the_client_cert() {
    let h = Harness::new().await;
    let addr = served(&h, conn_router(), LinkLimits::default()).await;
    let (cert, key) = moonlight();
    let cfg = tls_client(spki(&h), Some((&cert, &key)));
    let mut first = tls_connect(addr, cfg.clone()).await.unwrap();
    // Reading the answer takes in the session tickets sent after the handshake
    assert_eq!(http_get_over(&mut first, "/conn").await.0, 200);
    let mut again = tls_connect(addr, cfg).await.unwrap();
    assert_eq!(
        again.get_ref().1.handshake_kind(),
        Some(rustls::HandshakeKind::Resumed)
    );
    let v: Value = serde_json::from_str(&http_get_over(&mut again, "/conn").await.1).unwrap();
    assert_eq!(v["cert"], moonlight_cert_sha256());
}

/// Presents `cert` signed with `key`, whatever the pair.
#[derive(Debug)]
struct AnyPair(Arc<rustls::sign::CertifiedKey>);

impl rustls::client::ResolvesClientCert for AnyPair {
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        _sigschemes: &[rustls::SignatureScheme],
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.0.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

fn presenting(h: &Harness, cert: &str, key: &str) -> Arc<rustls::ClientConfig> {
    let (cert, key) = client_identity(&tls_fixture(cert), &tls_fixture(key));
    let signer = rustls::crypto::ring::sign::any_supported_type(&key).unwrap();
    let pair = rustls::sign::CertifiedKey::new(vec![cert], signer);
    Arc::new(
        tls_client_builder(spki(h), rustls::ALL_VERSIONS)
            .with_client_cert_resolver(Arc::new(AnyPair(Arc::new(pair)))),
    )
}

#[tokio::test]
async fn certificate_without_its_key_fails_the_handshake() {
    let h = Harness::new().await;
    let addr = served(&h, conn_router(), LinkLimits::default()).await;
    // The resolver path itself works with the right key
    let mut ok = tls_connect(
        addr,
        presenting(&h, "moonlight-rsa2048.pem", "moonlight-rsa2048.key"),
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&http_get_over(&mut ok, "/conn").await.1).unwrap();
    assert_eq!(v["cert"], moonlight_cert_sha256());
    // In TLS 1.3 the client may finish before the server checks its signature: either the
    // handshake fails, or the server's alert ends the stream soon (a stall would also give no
    // answer, so the end must come well inside header_read's 10 s)
    let wrong = presenting(&h, "moonlight-rsa2048.pem", "other-rsa2048.key");
    let refused = tokio::time::timeout(Duration::from_secs(3), async {
        let Ok(mut s) = tls_connect(addr, wrong).await else {
            return Vec::new();
        };
        // The alert may close the stream before the request is written
        let _ = s
            .write_all(b"GET /conn HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await;
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf).await;
        buf
    })
    .await
    .expect("the server stalled instead of refusing the certificate");
    assert!(refused.is_empty(), "{}", String::from_utf8_lossy(&refused));
}

#[test]
fn mdns_txt_carries_tls_only_when_asked() {
    let props = txt_props("a", "b", true);
    assert!(props.contains(&("tls", "1")), "{props:?}");
    assert!(props.contains(&("id", "a")) && props.contains(&("name", "b")));
    assert!(props.contains(&("v", "1")));
    let props = txt_props("a", "b", false);
    assert!(props.iter().all(|(k, _)| *k != "tls"), "{props:?}");
    assert_eq!(props.len(), 3);
}

/// TLS is off when the key can't make a server config (the listener then drops every TLS
/// connection), so nothing may advertise it.
#[tokio::test]
async fn tls_is_advertised_only_when_its_config_builds() {
    let h = Harness::new().await;
    let good = h.host.link_identity();
    assert!(advertise(true, &good));
    assert!(!advertise(false, &good));
    let bad = LinkIdentity {
        key_pkcs8: vec![0x30, 0x03, 0x02, 0x01, 0x00],
        cert_der: good.cert_der.clone(),
        spki_sha256: good.spki_sha256,
    };
    assert!(server_config(&bad).is_err());
    assert!(!advertise(true, &bad));
}

fn file_store() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("link-tls-{}", store::random_uuid()))
        .join(store::CONFIG_FILE)
}

#[tokio::test]
async fn host_spki_is_stable_across_restart() {
    let path = file_store();
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let s = tls_connect(link_addr(&h), tls_client(spki(&h), None))
        .await
        .unwrap();
    let first = served_spki(&s);
    assert_eq!(first, spki(&h));
    drop(h);
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let s = tls_connect(link_addr(&h), tls_client(first, None))
        .await
        .unwrap();
    assert_eq!(served_spki(&s), first);
}

/// An encryption key reset takes effect for the next handshake, without a restart.
#[tokio::test]
async fn reset_identity_serves_the_new_key() {
    let path = file_store();
    let h = Harness::with_store(Store::open(&path).unwrap().without_fsync(), |_| {}).await;
    let old = spki(&h);
    assert!(tls_connect(link_addr(&h), tls_client(old, None))
        .await
        .is_ok());
    h.host.reset_link_identity().unwrap();
    let new = spki(&h);
    assert_ne!(new, old);
    assert!(tls_connect(link_addr(&h), tls_client(old, None))
        .await
        .is_err());
    let s = tls_connect(link_addr(&h), tls_client(new, None))
        .await
        .unwrap();
    assert_eq!(served_spki(&s), new);
}
