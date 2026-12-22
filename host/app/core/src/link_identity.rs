//! The Host's link identity (design link-encryption.md §3): an ECDSA P-256 key the TV pins by
//! the SHA-256 of its SubjectPublicKeyInfo, and a self-signed certificate issued from it at
//! every start. The key lives in its own file beside host.json (never in the diagnostics
//! bundle): PKCS#8 PEM, mode 0600 on Linux; PKCS#8 DER sealed with DPAPI on Windows.
//!
//! host.json records the key's SPKI hash (`link_spki`) and the file is used only while the two
//! match. A restored or fresh host.json, a lost file, one that isn't our key, or a DPAPI failure
//! gets a new key instead, and the Host asks its encrypted devices to pair again. A file that is
//! there but can't be read is never replaced: it may be the live key.

use rcgen::{CertificateParams, DnType, KeyPair, PublicKeyData, PKCS_ECDSA_P256_SHA256};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

/// The key's file name, in the folder of host.json.
pub const KEY_FILE: &str = "link-identity.key";

pub struct LinkIdentity {
    pub key_pkcs8: Vec<u8>,
    pub cert_der: Vec<u8>,
    pub spki_sha256: [u8; 32],
}

/// What [`load_or_create`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    /// The key file matched host.json.
    Kept,
    /// No key file and none recorded, or no folder (a memory store).
    Created,
    /// A key existed (a file, or one host.json records) but was not used: the reason.
    Replaced(String),
}

/// The SHA-256 of a DER SubjectPublicKeyInfo: what the TV pins (`host_spki`).
pub fn spki_sha256(spki_der: &[u8]) -> [u8; 32] {
    Sha256::digest(spki_der).into()
}

/// The pinned hash as host.json and the link write it: lowercase hex.
pub fn spki_hex(id: &LinkIdentity) -> String {
    crate::util::hex(&id.spki_sha256)
}

/// The key in `dir`'s [`KEY_FILE`] when its SPKI hash is `recorded_spki`, else a new key
/// written there. `dir = None` makes a key in memory only. An error when the file is there but
/// can't be read (it is left as it is), or when a new key can't be written.
pub fn load_or_create(
    dir: Option<&Path>,
    recorded_spki: Option<&str>,
) -> std::io::Result<(LinkIdentity, Loaded)> {
    let Some(dir) = dir else {
        return Ok((identity(new_key()?)?, Loaded::Created));
    };
    let reason = match read_key(&dir.join(KEY_FILE))? {
        OnDisk::Missing => recorded_spki.map(|_| "the key file is missing".to_string()),
        OnDisk::Key(key) => {
            let id = identity(*key)?;
            match recorded_spki {
                Some(r) if r == spki_hex(&id) => return Ok((id, Loaded::Kept)),
                Some(_) => Some("the key file belongs to other Host settings".into()),
                None => Some("the Host settings record no link key".into()),
            }
        }
        OnDisk::NotOurs(e) => Some(format!("the key file is not a link key: {e}")),
    };
    let id = create(dir)?;
    Ok((id, reason.map_or(Loaded::Created, Loaded::Replaced)))
}

/// The key in `dir`'s [`KEY_FILE`] when its SPKI hash is `spki`. Never writes the key (a loose
/// mode is still tightened).
pub fn load(dir: &Path, spki: &str) -> Option<LinkIdentity> {
    let OnDisk::Key(key) = read_key(&dir.join(KEY_FILE)).ok()? else {
        return None;
    };
    let id = identity(*key).ok()?;
    (spki_hex(&id) == spki).then_some(id)
}

/// A new key, written as `dir`'s [`KEY_FILE`] in place of any old one.
pub fn create(dir: &Path) -> std::io::Result<LinkIdentity> {
    let key = new_key()?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(KEY_FILE);
    let tmp = path.with_extension("key.tmp");
    crate::store::write_new(&tmp, &seal(&key)?, true)?;
    std::fs::rename(&tmp, &path)?;
    crate::store::sync_dir(&path);
    identity(key)
}

fn new_key() -> std::io::Result<KeyPair> {
    KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(std::io::Error::other)
}

/// What [`read_key`] found.
enum OnDisk {
    Missing,
    /// Read, but not a P-256 key of ours (bad PEM, another algorithm, a DPAPI failure): why.
    NotOurs(String),
    Key(Box<KeyPair>),
}

/// The key in `path`. Err for any read error but a missing file (permission, sharing
/// violation, EIO): the file may be the live key, so the caller must not replace it.
fn read_key(path: &Path) -> std::io::Result<OnDisk> {
    use std::io::Read;
    let cant_read = |e: std::io::Error| {
        std::io::Error::new(e.kind(), format!("can't read {}: {e}", path.display()))
    };
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(OnDisk::Missing),
        Err(e) => return Err(cant_read(e)),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(cant_read)?;
    let key = match unseal(&bytes) {
        Ok(k) if k.algorithm() == &PKCS_ECDSA_P256_SHA256 => k,
        Ok(_) => return Ok(OnDisk::NotOurs("not an ECDSA P-256 key".into())),
        Err(e) => return Ok(OnDisk::NotOurs(e.to_string())),
    };
    tighten(&file).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("can't set {} to 0600: {e}", path.display()),
        )
    })?;
    Ok(OnDisk::Key(Box::new(key)))
}

/// A key file restored with a looser mode (cp without -p, a sync tool) goes back to 0600. On
/// the open handle, so a file swapped in meanwhile isn't the one changed.
#[cfg(unix)]
fn tighten(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if file.metadata()?.permissions().mode() & 0o077 != 0 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn tighten(_: &std::fs::File) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn seal(key: &KeyPair) -> std::io::Result<Vec<u8>> {
    Ok(key.serialize_pem().into_bytes())
}

#[cfg(windows)]
fn seal(key: &KeyPair) -> std::io::Result<Vec<u8>> {
    crate::platform::windows::dpapi_protect(&key.serialize_der())
}

#[cfg(not(windows))]
fn unseal(bytes: &[u8]) -> std::io::Result<KeyPair> {
    let pem = std::str::from_utf8(bytes).map_err(std::io::Error::other)?;
    KeyPair::from_pem(pem).map_err(std::io::Error::other)
}

#[cfg(windows)]
fn unseal(bytes: &[u8]) -> std::io::Result<KeyPair> {
    let der = crate::platform::windows::dpapi_unprotect(bytes)?;
    KeyPair::try_from(der.as_slice()).map_err(std::io::Error::other)
}

/// `key` with a certificate issued now. The TV ignores names and dates (design §3.1), so
/// these only have to parse: no SAN, valid from a day ago (a clock a little behind) to 2126.
fn identity(key: KeyPair) -> std::io::Result<LinkIdentity> {
    let mut params = CertificateParams::new(Vec::<String>::new()).map_err(std::io::Error::other)?;
    params
        .distinguished_name
        .push(DnType::CommonName, "Pyrovision Host");
    let yesterday = crate::util::now_unix().saturating_sub(86_400);
    params.not_before = rcgen::date_time_ymd(1970, 1, 1) + Duration::from_secs(yesterday);
    params.not_after = rcgen::date_time_ymd(2126, 1, 1);
    let cert = params.self_signed(&key).map_err(std::io::Error::other)?;
    Ok(LinkIdentity {
        key_pkcs8: key.serialize_der(),
        cert_der: cert.der().to_vec(),
        spki_sha256: spki_sha256(&key.subject_public_key_info()),
    })
}
