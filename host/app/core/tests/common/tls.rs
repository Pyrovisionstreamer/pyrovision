//! A TLS client for the link tests (link_tls.rs and the later TLS tests). Not in mod.rs: the
//! headless crate's tests include mod.rs and have no rustls.
//! Use as `#[path = "common/tls.rs"] mod tls;` beside `mod common;`.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

/// A TLS client config for the link that trusts exactly the server key whose SPKI SHA-256 is
/// `server_spki` (as a pinned TV does; no name check), offering TLS 1.3 and 1.2. `client` is a
/// PEM certificate and its PEM key, presented when the Host asks.
pub fn tls_client(
    server_spki: [u8; 32],
    client: Option<(&std::path::Path, &std::path::Path)>,
) -> Arc<rustls::ClientConfig> {
    let b = tls_client_builder(server_spki, rustls::ALL_VERSIONS);
    Arc::new(match client {
        None => b.with_no_client_auth(),
        Some((cert, key)) => {
            let (cert, key) = client_identity(cert, key);
            b.with_client_auth_cert(vec![cert], key).unwrap()
        }
    })
}

/// [`tls_client`] up to the client certificate, offering `versions`.
pub fn tls_client_builder(
    server_spki: [u8; 32],
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> rustls::ConfigBuilder<rustls::ClientConfig, rustls::client::WantsClientCert> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let algs = provider.signature_verification_algorithms;
    rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedSpki {
            spki: server_spki,
            algs,
        }))
}

/// A PEM certificate and key from the test fixtures.
pub fn client_identity(
    cert: &std::path::Path,
    key: &std::path::Path,
) -> (
    rustls::pki_types::CertificateDer<'static>,
    rustls::pki_types::PrivateKeyDer<'static>,
) {
    use rustls::pki_types::pem::PemObject;
    (
        rustls::pki_types::CertificateDer::from_pem_file(cert).unwrap(),
        rustls::pki_types::PrivateKeyDer::from_pem_file(key).unwrap(),
    )
}

/// `tests/fixtures/link_tls/<name>`.
pub fn tls_fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/link_tls")
        .join(name)
}

/// A TLS connection to the link at `addr` (an IP literal, so no SNI, as the TV dials).
pub async fn tls_connect(
    addr: std::net::SocketAddr,
    cfg: Arc<rustls::ClientConfig>,
) -> std::io::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let tcp = tokio::net::TcpStream::connect(addr).await?;
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    tokio_rustls::TlsConnector::from(cfg)
        .connect(name, tcp)
        .await
}

/// [`tls_client`] with a DER certificate and key (one made in the test).
pub fn tls_client_der(
    server_spki: [u8; 32],
    cert: rustls::pki_types::CertificateDer<'static>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
) -> Arc<rustls::ClientConfig> {
    Arc::new(
        tls_client_builder(server_spki, rustls::ALL_VERSIONS)
            .with_client_auth_cert(vec![cert], key)
            .unwrap(),
    )
}

/// [`tls_connect`] from the local address `from` (a loopback one such as 127.0.0.2): the Host
/// keeps one pending pairing request per address.
pub async fn tls_connect_from(
    from: std::net::IpAddr,
    addr: std::net::SocketAddr,
    cfg: Arc<rustls::ClientConfig>,
) -> std::io::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let sock = tokio::net::TcpSocket::new_v4()?;
    sock.bind(std::net::SocketAddr::new(from, 0))?;
    let tcp = sock.connect(addr).await?;
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    tokio_rustls::TlsConnector::from(cfg)
        .connect(name, tcp)
        .await
}

/// `GET path` over `io` as HTTP/1.1 with `Connection: close`: the status and the body.
pub async fn http_get_over<S>(io: &mut S, path: &str) -> (u16, String)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    http_over(io, "GET", path, None).await
}

/// `method path` over `io` as HTTP/1.1 with `Connection: close` and an optional JSON body:
/// the status and the body.
pub async fn http_over<S>(io: &mut S, method: &str, path: &str, json: Option<&str>) -> (u16, String)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    http_over_with(io, method, path, None, json).await
}

/// [`http_over`] with `Authorization: Bearer <token>` when `token` is set.
pub async fn http_over_with<S>(
    io: &mut S,
    method: &str,
    path: &str,
    token: Option<&str>,
    json: Option<&str>,
) -> (u16, String)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = json.unwrap_or("");
    let mut head = if json.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        )
    } else {
        String::new()
    };
    if let Some(t) = token {
        head.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    io.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{head}\r\n{body}"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = Vec::new();
    // A TLS peer may close without close_notify after the answer: what came is enough
    let _ = tokio::time::timeout(Duration::from_secs(5), io.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

#[derive(Debug)]
struct PinnedSpki {
    spki: [u8; 32],
    algs: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl rustls::client::danger::ServerCertVerifier for PinnedSpki {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        use sha2::Digest;
        let cert = rustls::server::ParsedCertificate::try_from(end_entity)?;
        let spki: [u8; 32] = sha2::Sha256::digest(cert.subject_public_key_info().as_ref()).into();
        if spki == self.spki {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the pinned key".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algs.supported_schemes()
    }
}
