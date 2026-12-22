//! Release signature check for Host M (release plan R2.27; `finalPlan.md` section 4, "Update
//! manifest", and section 3, "Keys and secrets").
//!
//! `release.json` and `root.json` carry OpenSSH signatures (`ssh-keygen -Y sign`, format
//! `PROTOCOL.sshsig`). Release signatures come from a FIDO2 key on a YubiKey
//! (`sk-ssh-ed25519@openssh.com`, application `ssh:pyrovision`); a root change also carries
//! one from the cold root key R3 (plain `ssh-ed25519`).
//!
//! This module answers "did one of these keys sign these bytes?", with the policy pinned in
//! constants, not left to the caller: a release signature must be in [`RELEASE_NAMESPACE`] by
//! a FIDO key whose application is [`RELEASE_APPLICATION`]; a root signature must be in
//! [`ROOT_NAMESPACE`], by a FIDO key whose application is [`ROOT_APPLICATION`] or by a plain
//! key (R3). Which keys are in `allowed` (the current root's release keys, or its root keys)
//! is the caller's choice. It is wired into nothing yet: today's updater ([`crate::update_check`],
//! minisign) is unchanged.
//!
//! Parsed by hand, on purpose, to keep it small and auditable (the `ssh-key` crate's verifier
//! also does not check the FIDO flags). Ed25519 is `ring`'s and the hashes are `sha2`'s; both
//! were already in the build. What is checked:
//!
//! - the armor and the blob: magic `SSHSIG`, version 1, no trailing bytes anywhere;
//! - the namespace: exactly the path's own (release or root);
//! - the reserved field: empty (what `ssh-keygen` writes);
//! - the hash: `sha512` only (`ssh-keygen -O hashalg=sha256` is rejected);
//! - the key: byte-equal to one allowed key, which for a FIDO key includes its application
//!   string, of the kind the path wants (FIDO for [`verify_release_sig`] and
//!   [`verify_root_sk`], plain for [`verify_ed25519_plain`]) and, for a FIDO key, with the
//!   path's application string;
//! - the signature, and for a FIDO key both flags: user present (UP, a touch) and user
//!   verified (UV, the PIN). A touch-only signature is rejected.
//!
//! The FIDO signed data (`PROTOCOL.u2f`, as `ssh-ed25519-sk.c` builds it) is
//! `SHA256(application) || flags || counter (u32 BE) || SHA256(sshsig signed data)`, where the
//! sshsig signed data is `"SSHSIG" || string namespace || string reserved || string hash_alg ||
//! string SHA512(message)`.

use base64::Engine as _;
use sha2::{Digest, Sha256, Sha512};
use std::fmt;

/// A staging build's pin: the build-time setting, else `unset`. Only `staging` builds read
/// these settings (`PYROVISION_STAGING_*`, `tools/dev/staging-app/`).
#[cfg(feature = "staging")]
pub(crate) const fn staging_pin(set: Option<&'static str>, unset: &'static str) -> &'static str {
    match set {
        Some(v) => v,
        None => unset,
    }
}

/// The namespace of `release.json` signatures.
#[cfg(not(feature = "staging"))]
pub const RELEASE_NAMESPACE: &str = "pyrovision-release";
/// The namespace of `root.json` signatures.
#[cfg(not(feature = "staging"))]
pub const ROOT_NAMESPACE: &str = "pyrovision-root";
/// The application string of the FIDO release keys (Y1, Y2).
#[cfg(not(feature = "staging"))]
pub const RELEASE_APPLICATION: &str = "ssh:pyrovision";
/// The application string of the FIDO root keys (Y1-root, Y2-root).
#[cfg(not(feature = "staging"))]
pub const ROOT_APPLICATION: &str = "ssh:pyrovision-root";

// The staging set (design `release-json.md` section 2.1): a staging signature never passes a
// production build, and the other way round. Release builds never enable `staging`.
/// The namespace of staging `release.json` signatures.
#[cfg(feature = "staging")]
pub const RELEASE_NAMESPACE: &str = "pyrovision-release-staging";
/// The namespace of staging `root.json` signatures.
#[cfg(feature = "staging")]
pub const ROOT_NAMESPACE: &str = "pyrovision-root-staging";
/// The application string of the staging FIDO release keys.
#[cfg(feature = "staging")]
pub const RELEASE_APPLICATION: &str = "ssh:pyrovision-staging";
/// The application string of the staging FIDO root keys.
#[cfg(feature = "staging")]
pub const ROOT_APPLICATION: &str = "ssh:pyrovision-root-staging";

/// FIDO flag: user present (the key was touched).
pub const FLAG_USER_PRESENT: u8 = 0x01;
/// FIDO flag: user verified (the PIN was given).
pub const FLAG_USER_VERIFIED: u8 = 0x04;

const MAGIC: &[u8; 6] = b"SSHSIG";
const SIG_VERSION: u32 = 1;
const HASH_ALG: &[u8] = b"sha512";
const TYPE_SK_ED25519: &str = "sk-ssh-ed25519@openssh.com";
const TYPE_ED25519: &str = "ssh-ed25519";
const ARMOR_BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const ARMOR_END: &str = "-----END SSH SIGNATURE-----";
/// A real signature's armor is about 300 to 500 bytes; anything far larger is not one.
pub const MAX_ARMOR_LEN: usize = 16 * 1024;
/// A root's `.sig` file: 2 to 8 armored blocks, at most this many bytes in all.
pub const MAX_ROOT_SIG_LEN: usize = 128 * 1024;
/// The fewest and the most blocks in a root's `.sig` file.
pub const ROOT_SIG_BLOCKS: std::ops::RangeInclusive<usize> = 2..=8;

/// Why a signature was refused. Nothing here carries bytes from the signature itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not an `SSH SIGNATURE` armor, or not valid base64 inside it.
    Armor,
    /// The blob is truncated, has trailing bytes, or a field has the wrong size.
    Malformed,
    /// The blob does not start with `SSHSIG`.
    BadMagic,
    /// An sshsig version other than 1.
    UnsupportedVersion,
    /// The signature's namespace is not the path's.
    NamespaceMismatch,
    /// The reserved field is not empty.
    ReservedNotEmpty,
    /// A hash other than `sha512`.
    HashAlgorithm,
    /// The signing key is not one of the allowed keys (of the kind and application this path
    /// accepts).
    KeyNotAllowed,
    /// The signature's type does not match the key's.
    SignatureType,
    /// The Ed25519 signature does not verify.
    BadSignature,
    /// A FIDO signature made without a touch (UP flag clear).
    MissingUserPresence,
    /// A FIDO signature made without the PIN (UV flag clear).
    MissingUserVerification,
    /// An allowed-key line that is not a supported OpenSSH public key.
    BadPublicKey,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Armor => "not an SSH signature",
            Error::Malformed => "malformed SSH signature",
            Error::BadMagic => "not an SSHSIG blob",
            Error::UnsupportedVersion => "unsupported SSHSIG version",
            Error::NamespaceMismatch => "signature namespace does not match",
            Error::ReservedNotEmpty => "signature reserved field not empty",
            Error::HashAlgorithm => "signature hash is not sha512",
            Error::KeyNotAllowed => "signed by a key that is not allowed",
            Error::SignatureType => "signature type does not match the key",
            Error::BadSignature => "signature does not verify",
            Error::MissingUserPresence => "signature made without a touch (UP flag)",
            Error::MissingUserVerification => "signature made without the PIN (UV flag)",
            Error::BadPublicKey => "not a supported OpenSSH public key",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// `sk-ssh-ed25519@openssh.com` with its application string.
    SkEd25519 { application: Vec<u8> },
    /// Plain `ssh-ed25519` (R3, the cold root key).
    Ed25519,
}

/// A public key a signature may come from, as listed in the root file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedKey {
    name: String,
    kind: Kind,
    public: [u8; 32],
    /// The OpenSSH wire encoding; a signature's key must be byte-equal to it.
    blob: Vec<u8>,
}

impl AllowedKey {
    /// A FIDO key (`sk-ssh-ed25519@openssh.com`) with its application string (`ssh:pyrovision`).
    pub fn sk_ed25519(name: &str, public: [u8; 32], application: &str) -> Self {
        let mut blob = Vec::new();
        put_string(&mut blob, TYPE_SK_ED25519.as_bytes());
        put_string(&mut blob, &public);
        put_string(&mut blob, application.as_bytes());
        let kind = Kind::SkEd25519 {
            application: application.as_bytes().to_vec(),
        };
        AllowedKey {
            name: name.to_string(),
            kind,
            public,
            blob,
        }
    }

    /// A plain `ssh-ed25519` key (R3).
    pub fn ed25519(name: &str, public: [u8; 32]) -> Self {
        let mut blob = Vec::new();
        put_string(&mut blob, TYPE_ED25519.as_bytes());
        put_string(&mut blob, &public);
        AllowedKey {
            name: name.to_string(),
            kind: Kind::Ed25519,
            public,
            blob,
        }
    }

    /// From an OpenSSH public key line (`<type> <base64> [comment]`, as in a `.pub` file).
    /// Only the two key types above; the declared type must match the encoded one.
    pub fn from_openssh(name: &str, line: &str) -> Result<Self, Error> {
        let mut parts = line.split_ascii_whitespace();
        let (Some(declared), Some(b64)) = (parts.next(), parts.next()) else {
            return Err(Error::BadPublicKey);
        };
        let blob = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|_| Error::BadPublicKey)?;
        let mut r = Reader(&blob);
        let ty = r.string().map_err(|_| Error::BadPublicKey)?;
        if ty != declared.as_bytes() {
            return Err(Error::BadPublicKey);
        }
        let public = r.array32().map_err(|_| Error::BadPublicKey)?;
        let key = match declared {
            TYPE_ED25519 => AllowedKey::ed25519(name, public),
            TYPE_SK_ED25519 => {
                let application = r.string().map_err(|_| Error::BadPublicKey)?;
                let application =
                    std::str::from_utf8(application).map_err(|_| Error::BadPublicKey)?;
                AllowedKey::sk_ed25519(name, public, application)
            }
            _ => return Err(Error::BadPublicKey),
        };
        r.finish().map_err(|_| Error::BadPublicKey)?;
        // Re-encoded from the parts: must be the same bytes.
        if key.blob != blob {
            return Err(Error::BadPublicKey);
        }
        Ok(key)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The OpenSSH wire encoding of the key (for a FIDO key, with its application).
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// A plain `ssh-ed25519` key (R3), not a FIDO key.
    pub fn is_plain(&self) -> bool {
        self.kind == Kind::Ed25519
    }

    /// The FIDO application string, or `None` for a plain key.
    pub fn application(&self) -> Option<&[u8]> {
        match &self.kind {
            Kind::SkEd25519 { application } => Some(application),
            Kind::Ed25519 => None,
        }
    }
}

/// Which allowed key a signature came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedBy {
    /// Its index in the `allowed` slice.
    pub index: usize,
    /// Its name ([`AllowedKey::name`]).
    pub name: String,
    /// The FIDO signature counter; `None` for a plain key.
    pub counter: Option<u32>,
}

/// Checks a release signature of `message` (`release.json`): a FIDO
/// (`sk-ssh-ed25519@openssh.com`) signature in [`RELEASE_NAMESPACE`], by one of the FIDO keys
/// in `allowed` whose application is [`RELEASE_APPLICATION`], made with a touch and the PIN
/// (UP and UV). Other keys in `allowed` are ignored.
pub fn verify_release_sig(
    message: &[u8],
    sshsig_armored: &str,
    allowed: &[AllowedKey],
) -> Result<VerifiedBy, Error> {
    verify(
        message,
        sshsig_armored,
        allowed,
        RELEASE_NAMESPACE,
        Want::Sk(RELEASE_APPLICATION),
    )
}

/// Checks a FIDO root signature of `message` (`root.json`): as [`verify_release_sig`], but in
/// [`ROOT_NAMESPACE`] and by a key whose application is [`ROOT_APPLICATION`].
pub fn verify_root_sk(
    message: &[u8],
    sshsig_armored: &str,
    allowed: &[AllowedKey],
) -> Result<VerifiedBy, Error> {
    verify(
        message,
        sshsig_armored,
        allowed,
        ROOT_NAMESPACE,
        Want::Sk(ROOT_APPLICATION),
    )
}

/// Checks a plain `ssh-ed25519` root signature of `message` (R3 on `root.json`): in
/// [`ROOT_NAMESPACE`], by one of the plain keys in `allowed`. FIDO keys in `allowed` are
/// ignored.
pub fn verify_ed25519_plain(
    message: &[u8],
    sshsig_armored: &str,
    allowed: &[AllowedKey],
) -> Result<VerifiedBy, Error> {
    verify(
        message,
        sshsig_armored,
        allowed,
        ROOT_NAMESPACE,
        Want::Plain,
    )
}

/// Splits a root's `.sig` file (`root/N.json.sig`) into its armored blocks (design
/// `release-json.md` section 3.2): a block starts at a line that is exactly
/// `-----BEGIN SSH SIGNATURE-----` and ends at the next line that is exactly
/// `-----END SSH SIGNATURE-----`; outside the blocks only LF is allowed (no CR, no spaces, no
/// text). 2 to 8 blocks, each at most [`MAX_ARMOR_LEN`] bytes, the file at most
/// [`MAX_ROOT_SIG_LEN`]. Inside a block [`dearmor`]'s rules apply when it is checked.
pub fn split_root_sig(file: &str) -> Result<Vec<&str>, Error> {
    if file.len() > MAX_ROOT_SIG_LEN {
        return Err(Error::Armor);
    }
    let mut blocks = Vec::new();
    let mut start: Option<usize> = None;
    let mut at = 0;
    for line in file.split_inclusive('\n') {
        let text = line.strip_suffix('\n').unwrap_or(line);
        match start {
            None if text.is_empty() => {}
            None if text == ARMOR_BEGIN => start = Some(at),
            None => return Err(Error::Armor),
            Some(s) if text == ARMOR_END => {
                let block = &file[s..at + line.len()];
                if block.len() > MAX_ARMOR_LEN {
                    return Err(Error::Armor);
                }
                blocks.push(block);
                start = None;
            }
            Some(_) => {}
        }
        at += line.len();
    }
    if start.is_some() || !ROOT_SIG_BLOCKS.contains(&blocks.len()) {
        return Err(Error::Armor);
    }
    Ok(blocks)
}

/// Checks every block of a root's `.sig` file (as [`split_root_sig`] splits it) against
/// `allowed`: a FIDO block with [`verify_root_sk`] (UP and UV), a plain one with
/// [`verify_ed25519_plain`]. Per block: `Some(index into allowed)`, or `None` when its key is
/// not in `allowed`. Any other failure of any block refuses the whole file. The same key may
/// come back more than once; the caller counts a key once.
pub fn verify_root_blocks(
    message: &[u8],
    file: &str,
    allowed: &[AllowedKey],
) -> Result<Vec<Option<usize>>, Error> {
    split_root_sig(file)?
        .into_iter()
        .map(|block| match verify_root_sk(message, block, allowed) {
            Ok(v) => Ok(Some(v.index)),
            Err(Error::KeyNotAllowed) => match verify_ed25519_plain(message, block, allowed) {
                Ok(v) => Ok(Some(v.index)),
                Err(Error::KeyNotAllowed) => Ok(None),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    /// A FIDO key with this application string.
    Sk(&'static str),
    Plain,
}

fn verify(
    message: &[u8],
    armored: &str,
    allowed: &[AllowedKey],
    namespace: &'static str,
    want: Want,
) -> Result<VerifiedBy, Error> {
    let blob = dearmor(armored)?;
    let mut r = Reader(&blob);
    if r.take(MAGIC.len())? != MAGIC {
        return Err(Error::BadMagic);
    }
    if r.u32()? != SIG_VERSION {
        return Err(Error::UnsupportedVersion);
    }
    let public = r.string()?;
    let sig_namespace = r.string()?;
    let reserved = r.string()?;
    let hash_alg = r.string()?;
    let signature = r.string()?;
    r.finish()?;

    if sig_namespace != namespace.as_bytes() {
        return Err(Error::NamespaceMismatch);
    }
    if !reserved.is_empty() {
        return Err(Error::ReservedNotEmpty);
    }
    if hash_alg != HASH_ALG {
        return Err(Error::HashAlgorithm);
    }
    let (index, key) = allowed
        .iter()
        .enumerate()
        .find(|(_, k)| {
            let kind_ok = match (want, &k.kind) {
                (Want::Sk(app), Kind::SkEd25519 { application }) => application == app.as_bytes(),
                (Want::Plain, Kind::Ed25519) => true,
                _ => false,
            };
            kind_ok && k.blob == public
        })
        .ok_or(Error::KeyNotAllowed)?;

    let signed = sshsig_signed_data(namespace.as_bytes(), Sha512::digest(message).as_slice());
    let mut s = Reader(signature);
    let counter = match &key.kind {
        Kind::Ed25519 => {
            if s.string()? != TYPE_ED25519.as_bytes() {
                return Err(Error::SignatureType);
            }
            let sig = s.string()?;
            s.finish()?;
            ed25519_verify(&key.public, &signed, sig)?;
            None
        }
        Kind::SkEd25519 { application } => {
            if s.string()? != TYPE_SK_ED25519.as_bytes() {
                return Err(Error::SignatureType);
            }
            let sig = s.string()?;
            let flags = s.u8()?;
            let counter = s.u32()?;
            s.finish()?;
            let data = u2f_signed_data(application, flags, counter, &signed);
            ed25519_verify(&key.public, &data, sig)?;
            if flags & FLAG_USER_PRESENT == 0 {
                return Err(Error::MissingUserPresence);
            }
            if flags & FLAG_USER_VERIFIED == 0 {
                return Err(Error::MissingUserVerification);
            }
            Some(counter)
        }
    };
    Ok(VerifiedBy {
        index,
        name: key.name.clone(),
        counter,
    })
}

/// `"SSHSIG" || string namespace || string reserved (empty) || string "sha512" || string hash`.
fn sshsig_signed_data(namespace: &[u8], hash: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(6 + 4 * 4 + namespace.len() + HASH_ALG.len() + hash.len());
    d.extend_from_slice(MAGIC);
    put_string(&mut d, namespace);
    put_string(&mut d, b"");
    put_string(&mut d, HASH_ALG);
    put_string(&mut d, hash);
    d
}

/// `SHA256(application) || flags || counter (u32 BE) || SHA256(signed data)` (PROTOCOL.u2f).
fn u2f_signed_data(application: &[u8], flags: u8, counter: u32, signed: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(32 + 1 + 4 + 32);
    d.extend_from_slice(&Sha256::digest(application));
    d.push(flags);
    d.extend_from_slice(&counter.to_be_bytes());
    d.extend_from_slice(&Sha256::digest(signed));
    d
}

fn ed25519_verify(public: &[u8; 32], data: &[u8], sig: &[u8]) -> Result<(), Error> {
    if sig.len() != 64 {
        return Err(Error::Malformed);
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public)
        .verify(data, sig)
        .map_err(|_| Error::BadSignature)
}

/// The armor's base64 body, decoded. Lines are trimmed; blank lines around it are allowed,
/// nothing else is.
fn dearmor(armored: &str) -> Result<Vec<u8>, Error> {
    if armored.len() > MAX_ARMOR_LEN {
        return Err(Error::Armor);
    }
    let mut lines = armored.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next() != Some(ARMOR_BEGIN) {
        return Err(Error::Armor);
    }
    let mut body = String::new();
    let mut ended = false;
    for line in lines {
        if ended {
            return Err(Error::Armor);
        }
        if line == ARMOR_END {
            ended = true;
        } else {
            body.push_str(line);
        }
    }
    if !ended || body.is_empty() {
        return Err(Error::Armor);
    }
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| Error::Armor)
}

fn put_string(buf: &mut Vec<u8>, bytes: &[u8]) {
    // Every field here is far below 4 GiB.
    buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    buf.extend_from_slice(bytes);
}

/// The SSH wire format's reader (RFC 4251 section 5): every read is bounds-checked.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.0.len() < n {
            return Err(Error::Malformed);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn string(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn array32(&mut self) -> Result<[u8; 32], Error> {
        self.string()?.try_into().map_err(|_| Error::Malformed)
    }

    fn finish(&self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Malformed)
        }
    }
}

#[cfg(test)]
mod tests {
    //! Test signatures are made in software: a `ring` Ed25519 key signs the FIDO signed data
    //! built here with chosen flags, counter and application, wrapped in SSHSIG armor. No
    //! hardware. The fixtures in `tests/fixtures/release_sig/` cross-check against OpenSSH
    //! (see `fixtures_*` below).

    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const APP: &str = RELEASE_APPLICATION;

    // The other build's strings (staging in a production build, production in a staging one).
    #[cfg(not(feature = "staging"))]
    const OTHER_RELEASE_NAMESPACE: &str = "pyrovision-release-staging";
    #[cfg(not(feature = "staging"))]
    const OTHER_ROOT_NAMESPACE: &str = "pyrovision-root-staging";
    #[cfg(not(feature = "staging"))]
    const OTHER_RELEASE_APPLICATION: &str = "ssh:pyrovision-staging";
    #[cfg(not(feature = "staging"))]
    const OTHER_ROOT_APPLICATION: &str = "ssh:pyrovision-root-staging";
    #[cfg(feature = "staging")]
    const OTHER_RELEASE_NAMESPACE: &str = "pyrovision-release";
    #[cfg(feature = "staging")]
    const OTHER_ROOT_NAMESPACE: &str = "pyrovision-root";
    #[cfg(feature = "staging")]
    const OTHER_RELEASE_APPLICATION: &str = "ssh:pyrovision";
    #[cfg(feature = "staging")]
    const OTHER_ROOT_APPLICATION: &str = "ssh:pyrovision-root";
    const MSG: &[u8] = b"{\"channel\":\"testers\",\"seq\":7}\n";
    #[cfg(not(feature = "staging"))]
    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/release_sig");

    fn keypair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    fn public(kp: &Ed25519KeyPair) -> [u8; 32] {
        kp.public_key().as_ref().try_into().unwrap()
    }

    /// The fields of one test signature; [`Sk::new`] is a valid one.
    struct Sk {
        seed: u8,
        /// The application in the signature's key blob.
        key_app: &'static str,
        /// The application hashed into the FIDO signed data.
        signed_app: &'static str,
        namespace: &'static str,
        /// The namespace inside the signed data (normally the same).
        signed_namespace: &'static str,
        reserved: &'static [u8],
        hash_alg: &'static str,
        flags: u8,
        counter: u32,
        version: u32,
    }

    impl Sk {
        fn new() -> Self {
            Sk {
                seed: 1,
                key_app: APP,
                signed_app: APP,
                namespace: RELEASE_NAMESPACE,
                signed_namespace: RELEASE_NAMESPACE,
                reserved: b"",
                hash_alg: "sha512",
                flags: FLAG_USER_PRESENT | FLAG_USER_VERIFIED,
                counter: 42,
                version: 1,
            }
        }

        fn blob(&self, message: &[u8]) -> Vec<u8> {
            let kp = keypair(self.seed);
            let hash = match self.hash_alg {
                "sha256" => Sha256::digest(message).to_vec(),
                _ => Sha512::digest(message).to_vec(),
            };
            let mut signed = MAGIC.to_vec();
            put_string(&mut signed, self.signed_namespace.as_bytes());
            put_string(&mut signed, self.reserved);
            put_string(&mut signed, self.hash_alg.as_bytes());
            put_string(&mut signed, &hash);
            let data = u2f_signed_data(
                self.signed_app.as_bytes(),
                self.flags,
                self.counter,
                &signed,
            );
            let mut sig = Vec::new();
            put_string(&mut sig, TYPE_SK_ED25519.as_bytes());
            put_string(&mut sig, kp.sign(&data).as_ref());
            sig.push(self.flags);
            sig.extend_from_slice(&self.counter.to_be_bytes());
            let key = AllowedKey::sk_ed25519("k", public(&kp), self.key_app);
            outer(
                self.version,
                &key.blob,
                self.namespace,
                self.reserved,
                self.hash_alg,
                &sig,
            )
        }

        fn sign(&self, message: &[u8]) -> String {
            armor(&self.blob(message))
        }
    }

    fn outer(
        version: u32,
        key_blob: &[u8],
        namespace: &str,
        reserved: &[u8],
        hash_alg: &str,
        sig: &[u8],
    ) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&version.to_be_bytes());
        put_string(&mut b, key_blob);
        put_string(&mut b, namespace.as_bytes());
        put_string(&mut b, reserved);
        put_string(&mut b, hash_alg.as_bytes());
        put_string(&mut b, sig);
        b
    }

    fn plain_sign(seed: u8, message: &[u8], namespace: &str) -> String {
        let kp = keypair(seed);
        let signed = sshsig_signed_data(namespace.as_bytes(), &Sha512::digest(message));
        let mut sig = Vec::new();
        put_string(&mut sig, TYPE_ED25519.as_bytes());
        put_string(&mut sig, kp.sign(&signed).as_ref());
        let key = AllowedKey::ed25519("r3", public(&kp));
        armor(&outer(1, &key.blob, namespace, b"", "sha512", &sig))
    }

    /// As `ssh-keygen` writes it: 70 columns, trailing newline.
    fn armor(blob: &[u8]) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(blob);
        let mut s = format!("{ARMOR_BEGIN}\n");
        for chunk in b64.as_bytes().chunks(70) {
            s.push_str(std::str::from_utf8(chunk).unwrap());
            s.push('\n');
        }
        s.push_str(ARMOR_END);
        s.push('\n');
        s
    }

    fn release_keys() -> Vec<AllowedKey> {
        vec![
            AllowedKey::sk_ed25519("Y1", public(&keypair(1)), APP),
            AllowedKey::sk_ed25519("Y2", public(&keypair(2)), APP),
        ]
    }

    fn check(sig: &str) -> Result<VerifiedBy, Error> {
        verify_release_sig(MSG, sig, &release_keys())
    }

    #[test]
    fn up_and_uv_accepted_with_key_and_counter() {
        let got = check(&Sk::new().sign(MSG)).unwrap();
        assert_eq!(
            got,
            VerifiedBy {
                index: 0,
                name: "Y1".into(),
                counter: Some(42)
            }
        );
        let got = check(
            &Sk {
                seed: 2,
                counter: 0xDEAD_BEEF,
                ..Sk::new()
            }
            .sign(MSG),
        )
        .unwrap();
        assert_eq!(
            got,
            VerifiedBy {
                index: 1,
                name: "Y2".into(),
                counter: Some(0xDEAD_BEEF)
            }
        );
        // Other flag bits (attested data, extensions) do not matter.
        let sig = Sk {
            flags: 0xFF,
            ..Sk::new()
        }
        .sign(MSG);
        assert!(check(&sig).is_ok());
    }

    #[test]
    fn touch_only_rejected() {
        let sig = Sk {
            flags: FLAG_USER_PRESENT,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::MissingUserVerification));
    }

    #[test]
    fn pin_only_rejected() {
        let sig = Sk {
            flags: FLAG_USER_VERIFIED,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::MissingUserPresence));
        let sig = Sk {
            flags: 0,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::MissingUserPresence));
    }

    #[test]
    fn flags_are_signed() {
        // A touch-only signature with UV set afterwards in the blob: the signature breaks.
        let mut blob = Sk {
            flags: FLAG_USER_PRESENT,
            ..Sk::new()
        }
        .blob(MSG);
        let at = blob.len() - 5; // flags byte, then the u32 counter
        blob[at] |= FLAG_USER_VERIFIED;
        assert_eq!(check(&armor(&blob)), Err(Error::BadSignature));
        // Same for the counter.
        let mut blob = Sk::new().blob(MSG);
        *blob.last_mut().unwrap() ^= 1;
        assert_eq!(check(&armor(&blob)), Err(Error::BadSignature));
    }

    #[test]
    fn wrong_namespace_rejected() {
        let sig = Sk {
            namespace: ROOT_NAMESPACE,
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::NamespaceMismatch));
        // Only the outer field relabelled: the signature does not cover it.
        let sig = Sk {
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::BadSignature));
        // A prefix or a longer name is not the namespace; nor is the site's (Q6), the other
        // build's (staging or production), or ssh-keygen's `file`.
        for ns in [
            "pyrovision",
            "pyrovision-release2",
            "",
            "pyrovision-site",
            OTHER_RELEASE_NAMESPACE,
            OTHER_ROOT_NAMESPACE,
            "file",
        ] {
            let sig = Sk {
                namespace: ns,
                signed_namespace: ns,
                ..Sk::new()
            }
            .sign(MSG);
            assert_eq!(check(&sig), Err(Error::NamespaceMismatch), "{ns:?}");
        }
        // The root path does not take a release-namespace signature, even from a root key.
        let root_keys = [AllowedKey::sk_ed25519(
            "Y1-root",
            public(&keypair(1)),
            ROOT_APPLICATION,
        )];
        let sig = Sk {
            key_app: ROOT_APPLICATION,
            signed_app: ROOT_APPLICATION,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(
            verify_root_sk(MSG, &sig, &root_keys),
            Err(Error::NamespaceMismatch)
        );
    }

    #[test]
    fn wrong_application_rejected() {
        // A key with another application (the root FIDO key) is another key.
        let sig = Sk {
            key_app: "ssh:pyrovision-root",
            signed_app: "ssh:pyrovision-root",
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::KeyNotAllowed));
        // The blob names the right application but the device signed for another.
        let sig = Sk {
            signed_app: "ssh:",
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::BadSignature));
    }

    #[test]
    fn application_pinned_even_when_the_key_is_allowed() {
        // `ssh:` (ssh-keygen's default) and the root application are refused on the release
        // path even when the caller lists that exact key.
        for app in [
            "ssh:",
            ROOT_APPLICATION,
            "ssh:pyrovision2",
            OTHER_RELEASE_APPLICATION,
            OTHER_ROOT_APPLICATION,
        ] {
            let allowed = [AllowedKey::sk_ed25519("Y1", public(&keypair(1)), app)];
            let sig = Sk {
                key_app: app,
                signed_app: app,
                ..Sk::new()
            }
            .sign(MSG);
            assert_eq!(
                verify_release_sig(MSG, &sig, &allowed),
                Err(Error::KeyNotAllowed),
                "{app}"
            );
        }
        // The root path takes only ROOT_APPLICATION keys, in ROOT_NAMESPACE.
        let root = |app: &'static str| Sk {
            key_app: app,
            signed_app: app,
            namespace: ROOT_NAMESPACE,
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        };
        let allowed = [
            AllowedKey::sk_ed25519("Y1", public(&keypair(1)), RELEASE_APPLICATION),
            AllowedKey::sk_ed25519("Y1-root", public(&keypair(1)), ROOT_APPLICATION),
        ];
        let got = verify_root_sk(MSG, &root(ROOT_APPLICATION).sign(MSG), &allowed).unwrap();
        assert_eq!(got.name, "Y1-root");
        assert_eq!(
            verify_root_sk(MSG, &root(RELEASE_APPLICATION).sign(MSG), &allowed),
            Err(Error::KeyNotAllowed)
        );
        // A root-namespace signature never passes the release path, whatever the key.
        assert_eq!(
            verify_release_sig(MSG, &root(RELEASE_APPLICATION).sign(MSG), &allowed),
            Err(Error::NamespaceMismatch)
        );
        // The root path still needs UV.
        let touch_only = Sk {
            flags: FLAG_USER_PRESENT,
            ..root(ROOT_APPLICATION)
        };
        assert_eq!(
            verify_root_sk(MSG, &touch_only.sign(MSG), &allowed),
            Err(Error::MissingUserVerification)
        );
    }

    #[test]
    fn key_not_allowed_rejected() {
        let sig = Sk {
            seed: 9,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::KeyNotAllowed));
        let sig = Sk::new().sign(MSG);
        assert_eq!(
            verify_release_sig(MSG, &sig, &[]),
            Err(Error::KeyNotAllowed)
        );
    }

    #[test]
    fn tampered_message_rejected() {
        let sig = Sk::new().sign(MSG);
        assert_eq!(
            verify_release_sig(
                b"{\"channel\":\"testers\",\"seq\":8}\n",
                &sig,
                &release_keys(),
            ),
            Err(Error::BadSignature)
        );
        assert_eq!(
            verify_release_sig(&MSG[..MSG.len() - 1], &sig, &release_keys(),),
            Err(Error::BadSignature)
        );
    }

    #[test]
    fn sha256_rejected() {
        // Validly signed over a sha256 hash: still refused.
        let sig = Sk {
            hash_alg: "sha256",
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::HashAlgorithm));
    }

    #[test]
    fn reserved_and_version_checked() {
        let sig = Sk {
            reserved: b"x",
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::ReservedNotEmpty));
        let sig = Sk {
            version: 2,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(check(&sig), Err(Error::UnsupportedVersion));
    }

    #[test]
    fn garbage_rejected() {
        let good = Sk::new().blob(MSG);
        assert_eq!(check(""), Err(Error::Armor));
        assert_eq!(check("hello"), Err(Error::Armor));
        assert_eq!(
            check(&format!("{ARMOR_BEGIN}\n{ARMOR_END}\n")),
            Err(Error::Armor)
        );
        assert_eq!(
            check(&format!("{ARMOR_BEGIN}\n!!!!\n{ARMOR_END}\n")),
            Err(Error::Armor)
        );
        let no_end = armor(&good).replace(ARMOR_END, "");
        assert_eq!(check(&no_end), Err(Error::Armor));
        let after_end = format!("{}junk\n", armor(&good));
        assert_eq!(check(&after_end), Err(Error::Armor));
        let huge = format!(
            "{ARMOR_BEGIN}\n{}\n{ARMOR_END}\n",
            "A".repeat(MAX_ARMOR_LEN)
        );
        assert_eq!(check(&huge), Err(Error::Armor));
        // Truncated at every length: never accepted, never a panic.
        for n in 0..good.len() {
            let r = check(&armor(&good[..n]));
            assert!(r.is_err(), "truncated to {n} accepted");
        }
        let mut trailing = good.clone();
        trailing.push(0);
        assert_eq!(check(&armor(&trailing)), Err(Error::Malformed));
        let mut magic = good.clone();
        magic[0] = b'X';
        assert_eq!(check(&armor(&magic)), Err(Error::BadMagic));
        // A huge length prefix on the first string.
        let mut long = good;
        long[10..14].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(check(&armor(&long)), Err(Error::Malformed));
        // CRLF line ends and surrounding blank lines are fine.
        let crlf = format!("\n{}\n", Sk::new().sign(MSG).replace('\n', "\r\n"));
        assert!(check(&crlf).is_ok());
    }

    #[test]
    fn plain_key_only_on_the_root_path() {
        let r3 = AllowedKey::ed25519("R3", public(&keypair(3)));
        let mut allowed = release_keys();
        allowed.push(r3.clone());
        let sig = plain_sign(3, MSG, ROOT_NAMESPACE);
        let got = verify_ed25519_plain(MSG, &sig, &allowed).unwrap();
        assert_eq!(
            got,
            VerifiedBy {
                index: 2,
                name: "R3".into(),
                counter: None
            }
        );
        // The release path never takes a plain key, even when it is in the list.
        let plain_release = plain_sign(3, MSG, RELEASE_NAMESPACE);
        assert_eq!(
            verify_release_sig(MSG, &plain_release, &allowed),
            Err(Error::KeyNotAllowed)
        );
        // And the plain path never takes a FIDO key.
        let sk = Sk {
            namespace: ROOT_NAMESPACE,
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        }
        .sign(MSG);
        assert_eq!(
            verify_ed25519_plain(MSG, &sk, &allowed),
            Err(Error::KeyNotAllowed)
        );
        // Plain path: namespace and message still checked.
        assert_eq!(
            verify_ed25519_plain(MSG, &plain_release, &allowed),
            Err(Error::NamespaceMismatch)
        );
        assert_eq!(
            verify_ed25519_plain(b"other", &sig, &allowed),
            Err(Error::BadSignature)
        );
    }

    #[test]
    fn signature_type_must_match_key() {
        // A plain signature blob under a FIDO key.
        let kp = keypair(1);
        let signed = sshsig_signed_data(RELEASE_NAMESPACE.as_bytes(), &Sha512::digest(MSG));
        let mut sig = Vec::new();
        put_string(&mut sig, TYPE_ED25519.as_bytes());
        put_string(&mut sig, kp.sign(&signed).as_ref());
        let key = &release_keys()[0];
        let blob = outer(1, &key.blob, RELEASE_NAMESPACE, b"", "sha512", &sig);
        assert_eq!(check(&armor(&blob)), Err(Error::SignatureType));
    }

    #[test]
    fn allowed_key_from_openssh_line() {
        let key = AllowedKey::sk_ed25519("Y1", public(&keypair(1)), APP);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&key.blob);
        let line = format!("{TYPE_SK_ED25519} {b64} owner@yubikey-1");
        assert_eq!(AllowedKey::from_openssh("Y1", &line), Ok(key.clone()));
        assert_eq!(key.application(), Some(APP.as_bytes()));
        // Declared type differs from the encoded one.
        let line = format!("{TYPE_ED25519} {b64}");
        assert_eq!(
            AllowedKey::from_openssh("Y1", &line),
            Err(Error::BadPublicKey)
        );
        assert_eq!(
            AllowedKey::from_openssh("x", "ssh-ed25519"),
            Err(Error::BadPublicKey)
        );
        assert_eq!(
            AllowedKey::from_openssh("x", "ssh-ed25519 !!!"),
            Err(Error::BadPublicKey)
        );
        let mut trailing = key.blob.clone();
        trailing.push(0);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&trailing);
        let line = format!("{TYPE_SK_ED25519} {b64}");
        assert_eq!(
            AllowedKey::from_openssh("Y1", &line),
            Err(Error::BadPublicKey)
        );
    }

    #[cfg(not(feature = "staging"))]
    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap()
    }

    #[cfg(not(feature = "staging"))]
    /// `message.pyrovision-root.sig` and `message.sha256.sig` were made by OpenSSH 10.6
    /// (`ssh-keygen -Y sign -f k -n pyrovision-root [-O hashalg=sha256] < message.txt`) with a
    /// throwaway software key (`plain_ed25519.pub`; its private half was not kept).
    #[test]
    fn fixtures_ssh_keygen_plain_signature() {
        let msg = fixture("message.txt");
        let r3 = AllowedKey::from_openssh("R3", &fixture("plain_ed25519.pub")).unwrap();
        let allowed = [r3];
        let sig = fixture("message.pyrovision-root.sig");
        let got = verify_ed25519_plain(msg.as_bytes(), &sig, &allowed).unwrap();
        assert_eq!(
            got,
            VerifiedBy {
                index: 0,
                name: "R3".into(),
                counter: None
            }
        );
        assert_eq!(
            verify_ed25519_plain(b"tampered", &sig, &allowed),
            Err(Error::BadSignature)
        );
        assert_eq!(
            verify_release_sig(msg.as_bytes(), &sig, &allowed),
            Err(Error::NamespaceMismatch)
        );
        let sha256 = fixture("message.sha256.sig");
        assert_eq!(
            verify_ed25519_plain(msg.as_bytes(), &sha256, &allowed),
            Err(Error::HashAlgorithm)
        );
    }

    #[cfg(not(feature = "staging"))]
    /// `sk_release.sig` is what [`Sk::new`] makes for `message.txt` (Ed25519 is
    /// deterministic), and OpenSSH 10.6 accepts it:
    /// `ssh-keygen -Y verify -f sk_allowed_signers -I Y1 -n pyrovision-release
    /// -s sk_release.sig < message.txt` (checked 2026-11-29). So the FIDO signed data built
    /// here is the one OpenSSH checks.
    #[test]
    fn fixtures_sk_signature_matches_openssh() {
        let msg = fixture("message.txt");
        let sig = Sk::new().sign(msg.as_bytes());
        assert_eq!(sig, fixture("sk_release.sig"));
        let line = fixture("sk_allowed_signers");
        let key_part = &line[line.find(TYPE_SK_ED25519).unwrap()..];
        let y1 = AllowedKey::from_openssh("Y1", key_part).unwrap();
        assert_eq!(y1, release_keys()[0]);
        let got = verify_release_sig(msg.as_bytes(), &sig, &[y1]).unwrap();
        assert_eq!(got.counter, Some(42));
    }

    #[cfg(not(feature = "staging"))]
    /// Writes `sk_release.sig` and `sk_allowed_signers` (run by hand with `--ignored` when the
    /// test signature's format changes, then re-check them with `ssh-keygen`).
    #[test]
    #[ignore]
    fn write_sk_fixtures() {
        let msg = fixture("message.txt");
        std::fs::write(
            format!("{FIXTURES}/sk_release.sig"),
            Sk::new().sign(msg.as_bytes()),
        )
        .unwrap();
        let key = &release_keys()[0];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&key.blob);
        std::fs::write(
            format!("{FIXTURES}/sk_allowed_signers"),
            format!("Y1 namespaces=\"{RELEASE_NAMESPACE}\" {TYPE_SK_ED25519} {b64} test-Y1\n"),
        )
        .unwrap();
    }

    // ---------------------------------------------------------------- root .sig splitter

    fn root_block(seed: u8) -> String {
        Sk {
            seed,
            key_app: ROOT_APPLICATION,
            signed_app: ROOT_APPLICATION,
            namespace: ROOT_NAMESPACE,
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        }
        .sign(MSG)
    }

    fn root_keys() -> Vec<AllowedKey> {
        vec![
            AllowedKey::ed25519("R3", public(&keypair(3))),
            AllowedKey::sk_ed25519("Y1-root", public(&keypair(1)), ROOT_APPLICATION),
            AllowedKey::sk_ed25519("Y2-root", public(&keypair(2)), ROOT_APPLICATION),
        ]
    }

    #[test]
    fn root_sig_split_and_checked_per_block() {
        let file = format!("{}{}", plain_sign(3, MSG, ROOT_NAMESPACE), root_block(1));
        assert_eq!(split_root_sig(&file).unwrap().len(), 2);
        assert_eq!(
            verify_root_blocks(MSG, &file, &root_keys()),
            Ok(vec![Some(0), Some(1)])
        );
        // Blank lines (LF only) between and around blocks are fine.
        let spaced = format!(
            "\n{}\n\n{}\n",
            plain_sign(3, MSG, ROOT_NAMESPACE),
            root_block(2)
        );
        assert_eq!(
            verify_root_blocks(MSG, &spaced, &root_keys()),
            Ok(vec![Some(0), Some(2)])
        );
        // A key outside `allowed` is reported, not refused here (the caller decides).
        let other = format!("{}{}", plain_sign(3, MSG, ROOT_NAMESPACE), root_block(9));
        assert_eq!(
            verify_root_blocks(MSG, &other, &root_keys()),
            Ok(vec![Some(0), None])
        );
        // Every block must verify: one touch-only block refuses the file.
        let touch_only = Sk {
            flags: FLAG_USER_PRESENT,
            key_app: ROOT_APPLICATION,
            signed_app: ROOT_APPLICATION,
            namespace: ROOT_NAMESPACE,
            signed_namespace: ROOT_NAMESPACE,
            ..Sk::new()
        }
        .sign(MSG);
        let file = format!("{}{touch_only}", plain_sign(3, MSG, ROOT_NAMESPACE));
        assert_eq!(
            verify_root_blocks(MSG, &file, &root_keys()),
            Err(Error::MissingUserVerification)
        );
        // A release-namespace block refuses the file.
        let file = format!(
            "{}{}",
            plain_sign(3, MSG, ROOT_NAMESPACE),
            Sk::new().sign(MSG)
        );
        assert_eq!(
            verify_root_blocks(MSG, &file, &root_keys()),
            Err(Error::NamespaceMismatch)
        );
    }

    #[test]
    fn root_sig_split_rules() {
        let a = plain_sign(3, MSG, ROOT_NAMESPACE);
        let b = root_block(1);
        // One block, nine blocks.
        assert_eq!(split_root_sig(&a), Err(Error::Armor));
        assert!(split_root_sig(&b.repeat(8)).is_ok());
        assert_eq!(split_root_sig(&b.repeat(9)), Err(Error::Armor));
        // Text, a space or a CR between blocks.
        for between in ["junk\n", " \n", "\r\n"] {
            assert_eq!(
                split_root_sig(&format!("{a}{between}{b}")),
                Err(Error::Armor),
                "{between:?}"
            );
        }
        // The start and end lines must be exact; a block without its end.
        let indented = a.replace(ARMOR_BEGIN, &format!(" {ARMOR_BEGIN}"));
        assert_eq!(split_root_sig(&format!("{indented}{b}")), Err(Error::Armor));
        let no_end = b.replace(ARMOR_END, "");
        assert_eq!(split_root_sig(&format!("{a}{no_end}")), Err(Error::Armor));
        // A block over 16 KiB; a file over 128 KiB.
        let big = format!(
            "{ARMOR_BEGIN}\n{}\n{ARMOR_END}\n",
            "A".repeat(MAX_ARMOR_LEN)
        );
        assert_eq!(split_root_sig(&format!("{a}{big}")), Err(Error::Armor));
        let huge = format!("{a}{b}{}", "\n".repeat(MAX_ROOT_SIG_LEN));
        assert_eq!(split_root_sig(&huge), Err(Error::Armor));
    }

    // ---------------------------------------------------------------- design vectors 1-13, 44
    // (`release-json.md` section 9; the tests above cover the same ground in more detail)

    #[test]
    fn v01_up_uv_right_namespace_key_in_root_accepted() {
        assert_eq!(check(&Sk::new().sign(MSG)).unwrap().name, "Y1");
    }

    #[test]
    fn v02_touch_only_refused() {
        let sig = Sk {
            flags: FLAG_USER_PRESENT,
            ..Sk::new()
        };
        assert_eq!(check(&sig.sign(MSG)), Err(Error::MissingUserVerification));
    }

    #[test]
    fn v03_uv_without_touch_refused() {
        let sig = Sk {
            flags: FLAG_USER_VERIFIED,
            ..Sk::new()
        };
        assert_eq!(check(&sig.sign(MSG)), Err(Error::MissingUserPresence));
    }

    #[test]
    fn v04_no_flags_refused() {
        let sig = Sk {
            flags: 0,
            ..Sk::new()
        };
        assert!(check(&sig.sign(MSG)).is_err());
    }

    #[test]
    fn v05_wrong_namespace_refused() {
        for ns in [
            ROOT_NAMESPACE,
            "pyrovision-site",
            OTHER_RELEASE_NAMESPACE,
            "file",
            "",
        ] {
            let sig = Sk {
                namespace: ns,
                signed_namespace: ns,
                ..Sk::new()
            };
            assert_eq!(check(&sig.sign(MSG)), Err(Error::NamespaceMismatch), "{ns}");
        }
    }

    #[test]
    fn v06_wrong_application_refused() {
        for app in ["ssh:", ROOT_APPLICATION, OTHER_RELEASE_APPLICATION] {
            // Refused even when the root (wrongly) lists that very key.
            let allowed = [AllowedKey::sk_ed25519("Y1", public(&keypair(1)), app)];
            let sig = Sk {
                key_app: app,
                signed_app: app,
                ..Sk::new()
            };
            assert_eq!(
                verify_release_sig(MSG, &sig.sign(MSG), &allowed),
                Err(Error::KeyNotAllowed),
                "{app}"
            );
        }
    }

    #[test]
    fn v07_key_not_in_root_refused() {
        let sig = Sk {
            seed: 7,
            ..Sk::new()
        };
        assert_eq!(check(&sig.sign(MSG)), Err(Error::KeyNotAllowed));
    }

    #[test]
    fn v08_root_key_signing_a_release_refused() {
        let mut allowed = release_keys();
        allowed.extend(root_keys());
        // Y1-root (FIDO, root application), in the release namespace.
        let sig = Sk {
            key_app: ROOT_APPLICATION,
            signed_app: ROOT_APPLICATION,
            ..Sk::new()
        };
        assert_eq!(
            verify_release_sig(MSG, &sig.sign(MSG), &allowed),
            Err(Error::KeyNotAllowed)
        );
        // R3 (plain), in the release namespace.
        assert_eq!(
            verify_release_sig(MSG, &plain_sign(3, MSG, RELEASE_NAMESPACE), &allowed),
            Err(Error::KeyNotAllowed)
        );
    }

    #[test]
    fn v09_plain_ed25519_release_signature_refused() {
        let mut allowed = release_keys();
        allowed.push(AllowedKey::ed25519("Y1-plain", public(&keypair(1))));
        assert_eq!(
            verify_release_sig(MSG, &plain_sign(1, MSG, RELEASE_NAMESPACE), &allowed),
            Err(Error::KeyNotAllowed)
        );
    }

    #[test]
    fn v10_sha256_refused() {
        let sig = Sk {
            hash_alg: "sha256",
            ..Sk::new()
        };
        assert_eq!(check(&sig.sign(MSG)), Err(Error::HashAlgorithm));
    }

    #[test]
    fn v11_one_byte_changed_refused() {
        let sig = Sk::new().sign(MSG);
        let mut bom = b"\xef\xbb\xbf".to_vec();
        bom.extend_from_slice(MSG);
        let mut space = MSG.to_vec();
        space.push(b' ');
        let mut flipped = MSG.to_vec();
        flipped[3] ^= 1;
        for m in [bom, space, flipped] {
            assert_eq!(
                verify_release_sig(&m, &sig, &release_keys()),
                Err(Error::BadSignature)
            );
        }
    }

    #[test]
    fn v12_two_blocks_truncated_or_oversized_sig_refused() {
        let sig = Sk::new().sign(MSG);
        assert_eq!(check(&format!("{sig}{sig}")), Err(Error::Armor));
        assert!(check(&sig[..sig.len() / 2]).is_err());
        let padded = sig.replace('\n', &format!("\n{}", " ".repeat(MAX_ARMOR_LEN / 2)));
        assert!(padded.len() > MAX_ARMOR_LEN);
        assert_eq!(check(&padded), Err(Error::Armor));
    }

    #[test]
    fn v13_flags_changed_after_signing_refused() {
        let mut blob = Sk {
            flags: FLAG_USER_PRESENT,
            ..Sk::new()
        }
        .blob(MSG);
        let at = blob.len() - 5;
        blob[at] |= FLAG_USER_VERIFIED;
        assert_eq!(check(&armor(&blob)), Err(Error::BadSignature));
    }

    /// A signature made with the other build's strings (staging namespace and application in
    /// a production build, production ones in a staging build) never passes; this build's do.
    #[test]
    fn v44_staging_and_production_never_cross() {
        let other = Sk {
            namespace: OTHER_RELEASE_NAMESPACE,
            signed_namespace: OTHER_RELEASE_NAMESPACE,
            key_app: OTHER_RELEASE_APPLICATION,
            signed_app: OTHER_RELEASE_APPLICATION,
            ..Sk::new()
        };
        let allowed = [AllowedKey::sk_ed25519(
            "Y1",
            public(&keypair(1)),
            OTHER_RELEASE_APPLICATION,
        )];
        assert!(verify_release_sig(MSG, &other.sign(MSG), &allowed).is_err());
        assert!(verify_release_sig(MSG, &other.sign(MSG), &release_keys()).is_err());
        assert!(check(&Sk::new().sign(MSG)).is_ok());
        // The constants of this build are one set, never a mix.
        let staging = [
            RELEASE_NAMESPACE,
            ROOT_NAMESPACE,
            RELEASE_APPLICATION,
            ROOT_APPLICATION,
        ]
        .map(|c| c.ends_with("-staging"));
        assert!(staging.iter().all(|&s| s == cfg!(feature = "staging")));
    }
}

/// Test signatures for the other modules' tests (release root chain, manifest, client):
/// deterministic software keys from a one-byte seed, signed as `ssh-keygen -Y sign` would.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// UP and UV: a valid FIDO signature's flags.
    pub(crate) const UP_UV: u8 = FLAG_USER_PRESENT | FLAG_USER_VERIFIED;

    fn keypair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    fn public(seed: u8) -> [u8; 32] {
        keypair(seed).public_key().as_ref().try_into().unwrap()
    }

    fn armor(blob: &[u8]) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(blob);
        let mut s = format!("{ARMOR_BEGIN}\n");
        for chunk in b64.as_bytes().chunks(70) {
            s.push_str(std::str::from_utf8(chunk).unwrap());
            s.push('\n');
        }
        s.push_str(ARMOR_END);
        s.push('\n');
        s
    }

    fn line(blob: &[u8], ty: &str) -> String {
        format!(
            "{ty} {}",
            base64::engine::general_purpose::STANDARD.encode(blob)
        )
    }

    /// `sk-ssh-ed25519@openssh.com AAAA…` for seed `seed` and application `app`.
    pub(crate) fn sk_line(seed: u8, app: &str) -> String {
        line(
            AllowedKey::sk_ed25519("", public(seed), app).blob(),
            TYPE_SK_ED25519,
        )
    }

    /// `ssh-ed25519 AAAA…` for seed `seed`.
    pub(crate) fn plain_line(seed: u8) -> String {
        line(AllowedKey::ed25519("", public(seed)).blob(), TYPE_ED25519)
    }

    fn outer(key_blob: &[u8], namespace: &str, sig: &[u8]) -> String {
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&SIG_VERSION.to_be_bytes());
        put_string(&mut b, key_blob);
        put_string(&mut b, namespace.as_bytes());
        put_string(&mut b, b"");
        put_string(&mut b, HASH_ALG);
        put_string(&mut b, sig);
        armor(&b)
    }

    /// A FIDO signature of `message` by seed `seed`'s key with application `app`.
    pub(crate) fn sign_sk(
        seed: u8,
        app: &str,
        namespace: &str,
        flags: u8,
        message: &[u8],
    ) -> String {
        let signed = sshsig_signed_data(namespace.as_bytes(), &Sha512::digest(message));
        let data = u2f_signed_data(app.as_bytes(), flags, 1, &signed);
        let mut sig = Vec::new();
        put_string(&mut sig, TYPE_SK_ED25519.as_bytes());
        put_string(&mut sig, keypair(seed).sign(&data).as_ref());
        sig.push(flags);
        sig.extend_from_slice(&1u32.to_be_bytes());
        let key = AllowedKey::sk_ed25519("", public(seed), app);
        outer(key.blob(), namespace, &sig)
    }

    /// A release signature (this build's namespace and application, UP and UV).
    pub(crate) fn sign_release(seed: u8, message: &[u8]) -> String {
        sign_sk(seed, RELEASE_APPLICATION, RELEASE_NAMESPACE, UP_UV, message)
    }

    /// A plain `ssh-ed25519` signature of `message` by seed `seed`'s key.
    pub(crate) fn sign_plain(seed: u8, namespace: &str, message: &[u8]) -> String {
        let signed = sshsig_signed_data(namespace.as_bytes(), &Sha512::digest(message));
        let mut sig = Vec::new();
        put_string(&mut sig, TYPE_ED25519.as_bytes());
        put_string(&mut sig, keypair(seed).sign(&signed).as_ref());
        outer(
            AllowedKey::ed25519("", public(seed)).blob(),
            namespace,
            &sig,
        )
    }
}
