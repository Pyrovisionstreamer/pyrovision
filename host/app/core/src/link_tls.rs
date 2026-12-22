//! TLS on the link port (design link-encryption.md §4). The server speaks TLS 1.3 only, with the
//! Host's link identity as its certificate. It asks for a client certificate without requiring
//! one, accepts any certificate whose handshake signature checks out, and hands the certificate's
//! SHA-256 to the handlers in [`LinkConn`]. The handlers decide what a missing one means.

use crate::link_identity::LinkIdentity;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::ParsedCertificate;
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::Arc;

/// What a handler knows of its connection: a request extension beside `ConnectInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkConn {
    pub peer: SocketAddr,
    /// `None` on a plain connection.
    pub tls: Option<TlsInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsInfo {
    /// The hash of the Host key this connection was made under, which the client accepted. A
    /// reset or a restore can have changed [`crate::host::Host::link_identity`] since.
    pub link_spki: [u8; 32],
    /// `None` when the client sent no certificate.
    pub client: Option<PeerCert>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCert {
    /// SHA-256 of the client's whole certificate DER (`cert_c`), as A1's `client_cert_sha256`.
    pub cert_sha256: [u8; 32],
}

impl TlsInfo {
    /// What a finished handshake on `conn`, under the Host key `link_spki`, showed of the client.
    pub fn of(conn: &rustls::ServerConnection, link_spki: [u8; 32]) -> TlsInfo {
        TlsInfo {
            link_spki,
            client: conn
                .peer_certificates()
                .and_then(|c| c.first())
                .map(|c| PeerCert {
                    cert_sha256: Sha256::digest(c.as_ref()).into(),
                }),
        }
    }
}

/// Whether hello and the mDNS TXT say `tls`. On since the Host serves pairing v2
/// (`POST /v1/pair/request/{id}/nonce`, link v1.17): a TV that reads `tls` and is not pinned
/// pairs v2 only, and has no v1 fallback. The listener serves TLS either way.
pub const ADVERTISE_LINK_TLS: bool = true;

/// Whether to advertise TLS for `id` when advertising is `on`: only when its server config
/// builds, since the listener drops every TLS connection otherwise.
pub fn advertise(on: bool, id: &LinkIdentity) -> bool {
    on && server_config(id).is_ok()
}

/// The link's TLS server config for `id`. An error only for a key rustls can't use.
pub fn server_config(id: &LinkIdentity) -> Result<Arc<rustls::ServerConfig>, rustls::Error> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(AnyClientCert {
        algs: provider.signature_verification_algorithms,
    });
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(id.key_pkcs8.clone()));
    // No ALPN: OkHttp then stays on HTTP/1.1, which the link's loop serves
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![CertificateDer::from(id.cert_der.clone())], key)?;
    Ok(Arc::new(cfg))
}

/// Asks for a client certificate, takes any parseable one, and checks the handshake signature
/// against it, so a client holding only someone's certificate fails.
#[derive(Debug)]
struct AnyClientCert {
    algs: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for AnyClientCert {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        ParsedCertificate::try_from(end_entity)?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // The config allows TLS 1.3 only
        Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::Tls12NotOffered,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}
