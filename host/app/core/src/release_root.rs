//! `root.json` and the root chain for Host M.
//!
//! A root lists the release keys (Y1, Y2) and the root keys (the cold R3 and the hardware
//! Y1-root, Y2-root). Root v1 is built into the Host and pinned by its SHA-256. Root N+1 is
//! trusted only when the cold key and at least one hardware key of root N **and** of root N+1
//! signed it ([`verify_next`]); its signatures are checked against root N before its bytes are
//! parsed. Unknown fields in a root are refused (unlike `release.json`).
//!
//! Pure: no network, no files.

use crate::release_manifest::{check_bytes, strict_parse, valid_date};
use crate::release_sig::{self, AllowedKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// The largest `root/N.json` read.
pub const MAX_ROOT_BYTES: usize = 64 * 1024;
/// The largest `root/N.json.sig` read.
pub const MAX_ROOT_SIG_BYTES: usize = release_sig::MAX_ROOT_SIG_LEN;
/// A root's `type`.
pub const ROOT_TYPE: &str = "pyrovision-root";
/// The only `root_rule` Host M knows.
pub const ROOT_RULE: &str = "cold+1hardware";

/// SHA-256 (hex) of the root v1 built into this Host.
#[cfg(not(feature = "staging"))]
pub const ROOT_V1_SHA256: &str = "3ae7d623ca3d274ad79c930b420cf826a40a925d75337bcf817eeefa01b143f4";
/// Root v1 (`1.json`, `1.json.sig`) built into this Host.
#[cfg(not(feature = "staging"))]
pub const EMBEDDED_ROOT_V1: Option<(&str, &str)> = Some((
    include_str!("../release-root/1.json"),
    include_str!("../release-root/1.json.sig"),
));
/// The staging root v1's SHA-256, set at build time; unset, no manifest passes.
#[cfg(feature = "staging")]
pub const ROOT_V1_SHA256: &str = release_sig::staging_pin(
    option_env!("PYROVISION_STAGING_ROOT_SHA256"),
    "TODO-staging-root",
);
/// The staging root v1, set at build time (the text of `1.json` and `1.json.sig`).
#[cfg(feature = "staging")]
pub const EMBEDDED_ROOT_V1: Option<(&str, &str)> = match (
    option_env!("PYROVISION_STAGING_ROOT_JSON"),
    option_env!("PYROVISION_STAGING_ROOT_SIG"),
) {
    (Some(json), Some(sig)) => Some((json, sig)),
    _ => None,
};
/// What an unset pin starts with (a staging build without its settings).
pub const PIN_PLACEHOLDER_PREFIX: &str = "TODO-";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoot {
    schema: u64,
    #[serde(rename = "type")]
    ty: String,
    version: u64,
    date: String,
    release_keys: Vec<RawReleaseKey>,
    root_keys: Vec<RawRootKey>,
    release_threshold: u64,
    root_rule: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReleaseKey {
    id: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRootKey {
    id: String,
    role: String,
    key: String,
}

/// A parsed, checked root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub version: u64,
    pub date: String,
    /// Y1, Y2: FIDO keys with the release application.
    pub release_keys: Vec<AllowedKey>,
    /// R3: the one plain key.
    pub cold: AllowedKey,
    /// Y1-root, Y2-root: FIDO keys with the root application.
    pub hardware: Vec<AllowedKey>,
    /// SHA-256 (hex) of the root's exact bytes.
    pub sha256: String,
}

impl Root {
    /// The cold key, then the hardware keys.
    pub fn root_keys(&self) -> Vec<AllowedKey> {
        let mut keys = vec![self.cold.clone()];
        keys.extend(self.hardware.iter().cloned());
        keys
    }

    /// The cold key and at least one hardware key of this root are among `signed` (key
    /// blobs; a key counts once however many blocks it signed).
    fn signed_by(&self, signed: &HashSet<Vec<u8>>) -> bool {
        signed.contains(self.cold.blob()) && self.hardware.iter().any(|k| signed.contains(k.blob()))
    }
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// `<type> <base64>`, nothing else (no comment).
fn key(id: &str, line: &str) -> Result<AllowedKey, String> {
    if line.split(' ').count() != 2 {
        return Err(format!("key {id}: not `<type> <base64>`"));
    }
    AllowedKey::from_openssh(id, line).map_err(|e| format!("key {id}: {e}"))
}

/// Parses root bytes and applies every rule of section 3.1. `version` is the N of the path.
pub fn parse_root(bytes: &[u8], version: u64) -> Result<Root, String> {
    let text = check_bytes(bytes, MAX_ROOT_BYTES)?;
    let raw: RawRoot = strict_parse(text)?;
    if raw.schema != 1 {
        return Err(format!("root schema {}", raw.schema));
    }
    if raw.ty != ROOT_TYPE {
        return Err(format!("type is not {ROOT_TYPE}"));
    }
    if raw.version != version {
        return Err(format!("root version {} at path {version}", raw.version));
    }
    if !valid_date(&raw.date) {
        return Err("bad date".into());
    }
    if raw.release_threshold != 1 {
        return Err("release_threshold is not 1".into());
    }
    if raw.root_rule != ROOT_RULE {
        return Err(format!("root_rule is not {ROOT_RULE}"));
    }
    if !(1..=4).contains(&raw.release_keys.len()) || !(2..=6).contains(&raw.root_keys.len()) {
        return Err("wrong number of keys".into());
    }
    let mut ids = HashSet::new();
    let mut blobs = HashSet::new();
    let mut unique = |k: &AllowedKey| -> Result<(), String> {
        if !valid_id(k.name()) || !ids.insert(k.name().to_string()) {
            return Err(format!("bad or repeated key id {:?}", k.name()));
        }
        if !blobs.insert(k.blob().to_vec()) {
            return Err(format!("key {} listed twice", k.name()));
        }
        Ok(())
    };
    let mut release_keys = Vec::new();
    for r in &raw.release_keys {
        let k = key(&r.id, &r.key)?;
        if k.application() != Some(release_sig::RELEASE_APPLICATION.as_bytes()) {
            return Err(format!("release key {} is not a release FIDO key", r.id));
        }
        unique(&k)?;
        release_keys.push(k);
    }
    let mut cold = Vec::new();
    let mut hardware = Vec::new();
    for r in &raw.root_keys {
        let k = key(&r.id, &r.key)?;
        match r.role.as_str() {
            "cold" if k.is_plain() => cold.push(k.clone()),
            "hardware" if k.application() == Some(release_sig::ROOT_APPLICATION.as_bytes()) => {
                hardware.push(k.clone())
            }
            _ => return Err(format!("root key {}: role and key type do not match", r.id)),
        }
        unique(&k)?;
    }
    if cold.len() != 1 || hardware.is_empty() {
        return Err("a root needs exactly one cold key and at least one hardware key".into());
    }
    Ok(Root {
        version: raw.version,
        date: raw.date,
        release_keys,
        cold: cold.remove(0),
        hardware,
        sha256: crate::release_manifest::hex(&Sha256::digest(bytes)),
    })
}

/// The keys (blobs) that signed: every block must verify against `allowed`.
fn signers(
    bytes: &[u8],
    sig: &str,
    allowed: &[AllowedKey],
    all: bool,
) -> Result<HashSet<Vec<u8>>, String> {
    let blocks = release_sig::verify_root_blocks(bytes, sig, allowed)
        .map_err(|e| format!("root signature: {e}"))?;
    let mut set = HashSet::new();
    for b in blocks {
        match b {
            Some(i) => {
                set.insert(allowed[i].blob().to_vec());
            }
            None if all => return Err("a root signature by a key in neither root".into()),
            None => {}
        }
    }
    Ok(set)
}

fn sig_text(sig: &[u8]) -> Result<&str, String> {
    if sig.len() > MAX_ROOT_SIG_BYTES {
        return Err("root signature too large".into());
    }
    std::str::from_utf8(sig).map_err(|_| "root signature is not text".into())
}

/// Root v1: its own cold key and at least one of its own hardware keys signed it, every block
/// by one of its root keys.
pub fn verify_v1(bytes: &[u8], sig: &[u8]) -> Result<Root, String> {
    let sig = sig_text(sig)?;
    let root = parse_root(bytes, 1)?;
    let signed = signers(bytes, sig, &root.root_keys(), true)?;
    if !root.signed_by(&signed) {
        return Err("root 1 lacks its cold or hardware signature".into());
    }
    Ok(root)
}

/// The N+1 rule (section 3.2): `bytes` is `root/N+1.json`. Signatures first, against root N's
/// keys (cold and at least one hardware); only then the parse; then against both roots' keys
/// (every block by a key of root N or N+1; cold and at least one hardware of root N+1).
pub fn verify_next(current: &Root, bytes: &[u8], sig: &[u8]) -> Result<Root, String> {
    if bytes.len() > MAX_ROOT_BYTES {
        return Err("root too large".into());
    }
    let sig = sig_text(sig)?;
    let by_current = signers(bytes, sig, &current.root_keys(), false)?;
    if !current.signed_by(&by_current) {
        return Err(format!(
            "root {} not signed by the cold key and a hardware key of root {}",
            current.version + 1,
            current.version
        ));
    }
    let next = parse_root(bytes, current.version + 1)?;
    let mut union = current.root_keys();
    for k in next.root_keys() {
        if !union.iter().any(|u| u.blob() == k.blob()) {
            union.push(k);
        }
    }
    let signed = signers(bytes, sig, &union, true)?;
    if !next.signed_by(&signed) {
        return Err(format!(
            "root {} not signed by its own cold key and a hardware key",
            next.version
        ));
    }
    Ok(next)
}

/// Checks root v1's bytes against the pinned SHA-256.
pub fn check_pin(bytes: &[u8], pin: &str) -> Result<(), String> {
    if crate::release_manifest::hex(&Sha256::digest(bytes)) == pin {
        Ok(())
    } else {
        Err("root 1 is not the pinned root".into())
    }
}

/// The trusted roots: v1 (pinned), then each later root, in order.
#[derive(Debug, Clone)]
pub struct Chain {
    roots: Vec<Root>,
}

impl Chain {
    /// Starts at root v1, checked against `pin`.
    pub fn from_v1(json: &[u8], sig: &[u8], pin: &str) -> Result<Chain, String> {
        check_pin(json, pin)?;
        Ok(Chain {
            roots: vec![verify_v1(json, sig)?],
        })
    }

    /// K: the newest trusted root's version.
    pub fn k(&self) -> u64 {
        self.newest().version
    }

    pub fn newest(&self) -> &Root {
        self.roots.last().expect("a chain always has root 1")
    }

    pub fn roots(&self) -> &[Root] {
        &self.roots
    }

    /// Takes root K+1 if it passes the N+1 rule.
    pub fn push_next(&mut self, json: &[u8], sig: &[u8]) -> Result<(), String> {
        let next = verify_next(self.newest(), json, sig)?;
        self.roots.push(next);
        Ok(())
    }
}

/// The chain from the root v1 built into this Host. Fails in a staging build without its root
/// settings.
pub fn embedded_chain() -> Result<Chain, String> {
    match EMBEDDED_ROOT_V1 {
        Some((json, sig)) => Chain::from_v1(json.as_bytes(), sig.as_bytes(), ROOT_V1_SHA256),
        None => Err("no root 1 in this build".into()),
    }
}

// ------------------------------------------------------------------ pv-release-verify

/// Reads a file of a local `v2/` copy, refusing it past `max` bytes.
fn read_local(path: &std::path::Path, max: usize) -> Result<Vec<u8>, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if b.len() > max {
        return Err(format!("{}: over {max} bytes", path.display()));
    }
    Ok(b)
}

/// `pv-release-verify roots`: the chain from a local copy of `v2/` (`root/1.json`, then each
/// later root while its file exists, under the N+1 rule). Root 1 is checked against `pin`, else
/// against its own SHA-256. Returns the chain and root 1's own SHA-256.
pub fn chain_from_dir(dir: &std::path::Path, pin: Option<&str>) -> Result<(Chain, String), String> {
    let root = |n: u64, ext: &str, max| read_local(&dir.join(format!("root/{n}.json{ext}")), max);
    let v1 = root(1, "", MAX_ROOT_BYTES)?;
    let own = crate::release_manifest::hex(&Sha256::digest(&v1));
    let mut chain = Chain::from_v1(
        &v1,
        &root(1, ".sig", MAX_ROOT_SIG_BYTES)?,
        pin.unwrap_or(&own),
    )
    .map_err(|e| format!("root 1 (sha256 {own}): {e}"))?;
    loop {
        let n = chain.k() + 1;
        if !dir.join(format!("root/{n}.json")).exists() {
            break;
        }
        let (json, sig) = (
            root(n, "", MAX_ROOT_BYTES)?,
            root(n, ".sig", MAX_ROOT_SIG_BYTES)?,
        );
        chain
            .push_next(&json, &sig)
            .map_err(|e| format!("root {n}: {e}"))?;
    }
    Ok((chain, own))
}

/// `pv-release-verify release`: root 1 pinned to `pin`, else to `built_in` (this build's
/// [`ROOT_V1_SHA256`]); a placeholder pin is refused. Then `json`/`sig` checked against root K
/// exactly as the Host does.
pub fn verify_release_dir(
    dir: &std::path::Path,
    channel: crate::release_manifest::Channel,
    json: &std::path::Path,
    sig: &std::path::Path,
    pin: Option<&str>,
    built_in: &str,
) -> Result<(Chain, crate::release_manifest::VerifiedManifest), String> {
    let pin = pin.unwrap_or(built_in);
    if pin.starts_with(PIN_PLACEHOLDER_PREFIX) {
        return Err(format!(
            "no root 1 pin built in ({pin}); give the root 1 SHA-256 as the last argument"
        ));
    }
    let (chain, _) = chain_from_dir(dir, Some(pin))?;
    let json = read_local(json, usize::MAX)?;
    let sig = read_local(sig, usize::MAX)?;
    let v = crate::release_manifest::verify_manifest(
        &json,
        &sig,
        channel,
        &chain.newest().release_keys,
        chain.k(),
    )
    .map_err(|e| format!("release.json: {e}"))?;
    Ok((chain, v))
}

/// Test roots made from one-byte seeds (see `release_sig::testkit`).
#[cfg(test)]
pub(crate) mod testroots {
    use crate::release_sig::testkit::{plain_line, sign_plain, sign_sk, sk_line, UP_UV};
    use crate::release_sig::{RELEASE_APPLICATION, ROOT_APPLICATION, ROOT_NAMESPACE};

    /// Seeds: release keys Y1 = 1, Y2 = 2; cold R3 = 30; hardware Y1-root = 31, Y2-root = 32.
    #[derive(Clone)]
    pub(crate) struct TestRoot {
        pub version: u64,
        pub release: Vec<(&'static str, u8)>,
        pub cold: (&'static str, u8),
        pub hardware: Vec<(&'static str, u8)>,
        /// Extra raw JSON fields, inserted before the closing brace.
        pub extra: &'static str,
        pub root_rule: &'static str,
    }

    pub(crate) enum Signer {
        Cold(u8),
        Hw(u8),
        /// A hardware key's signature with these flags.
        HwFlags(u8, u8),
    }

    impl TestRoot {
        pub(crate) fn v(version: u64) -> Self {
            TestRoot {
                version,
                release: vec![("Y1", 1), ("Y2", 2)],
                cold: ("R3", 30),
                hardware: vec![("Y1-root", 31), ("Y2-root", 32)],
                extra: "",
                root_rule: super::ROOT_RULE,
            }
        }

        pub(crate) fn json(&self) -> String {
            let rel: Vec<String> = self
                .release
                .iter()
                .map(|(id, s)| {
                    format!(
                        "    {{\"id\": \"{id}\", \"key\": \"{}\"}}",
                        sk_line(*s, RELEASE_APPLICATION)
                    )
                })
                .collect();
            let mut rk = vec![format!(
                "    {{\"id\": \"{}\", \"role\": \"cold\", \"key\": \"{}\"}}",
                self.cold.0,
                plain_line(self.cold.1)
            )];
            rk.extend(self.hardware.iter().map(|(id, s)| {
                format!(
                    "    {{\"id\": \"{id}\", \"role\": \"hardware\", \"key\": \"{}\"}}",
                    sk_line(*s, ROOT_APPLICATION)
                )
            }));
            format!(
                "{{\n  \"schema\": 1,\n  \"type\": \"pyrovision-root\",\n  \"version\": {},\n  \"date\": \"2026-12-05T18:00:00Z\",\n  \"release_keys\": [\n{}\n  ],\n  \"root_keys\": [\n{}\n  ],\n  \"release_threshold\": 1,\n  \"root_rule\": \"{}\"{}\n}}\n",
                self.version,
                rel.join(",\n"),
                rk.join(",\n"),
                self.root_rule,
                self.extra
            )
        }
    }

    pub(crate) fn sign(json: &str, signers: &[Signer]) -> String {
        signers
            .iter()
            .map(|s| match s {
                Signer::Cold(seed) => sign_plain(*seed, ROOT_NAMESPACE, json.as_bytes()),
                Signer::Hw(seed) => sign_sk(
                    *seed,
                    ROOT_APPLICATION,
                    ROOT_NAMESPACE,
                    UP_UV,
                    json.as_bytes(),
                ),
                Signer::HwFlags(seed, f) => {
                    sign_sk(*seed, ROOT_APPLICATION, ROOT_NAMESPACE, *f, json.as_bytes())
                }
            })
            .collect()
    }

    /// A root with the default keys, signed by R3 and Y1-root.
    pub(crate) fn signed(r: &TestRoot) -> (String, String) {
        let j = r.json();
        let s = sign(&j, &[Signer::Cold(r.cold.1), Signer::Hw(r.hardware[0].1)]);
        (j, s)
    }

    /// The test chain's v1 and its pin.
    pub(crate) fn v1() -> (String, String, String) {
        let (j, s) = signed(&TestRoot::v(1));
        let pin =
            crate::release_manifest::hex(&<sha2::Sha256 as sha2::Digest>::digest(j.as_bytes()));
        (j, s, pin)
    }

    pub(crate) fn chain() -> super::Chain {
        let (j, s, pin) = v1();
        super::Chain::from_v1(j.as_bytes(), s.as_bytes(), &pin).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testroots::{chain, sign, signed, Signer::*, TestRoot};
    use super::*;
    use crate::release_manifest::{tests as mt, verify_manifest, Channel};
    use crate::release_sig::testkit::{sign_release, sign_sk, UP_UV};
    use crate::release_sig::FLAG_USER_PRESENT;

    fn accepts(r: &TestRoot, signers: &[super::testroots::Signer]) -> Result<Chain, String> {
        let j = r.json();
        let s = sign(&j, signers);
        let mut c = chain();
        c.push_next(j.as_bytes(), s.as_bytes())?;
        Ok(c)
    }

    #[test]
    fn v1_and_a_good_v2() {
        let c = chain();
        assert_eq!(c.k(), 1);
        assert_eq!(c.newest().release_keys.len(), 2);
        let c = accepts(&TestRoot::v(2), &[Cold(30), Hw(32)]).unwrap();
        assert_eq!(c.k(), 2);
        // Root 1 against a wrong pin.
        let (j, s, _) = super::testroots::v1();
        assert!(Chain::from_v1(j.as_bytes(), s.as_bytes(), &"0".repeat(64)).is_err());
    }

    #[test]
    fn v14_hardware_only_refused() {
        assert!(accepts(&TestRoot::v(2), &[Hw(31), Hw(32)]).is_err());
    }

    #[test]
    fn v15_cold_only_refused() {
        // Two blocks by R3 count as one signature.
        assert!(accepts(&TestRoot::v(2), &[Cold(30), Cold(30)]).is_err());
    }

    #[test]
    fn v16_new_cold_key_must_sign_too() {
        let r = TestRoot {
            cold: ("R3b", 40),
            ..TestRoot::v(2)
        };
        assert!(accepts(&r, &[Cold(30), Hw(31)]).is_err());
        let c = accepts(&r, &[Cold(30), Cold(40), Hw(31)]).unwrap();
        assert_eq!(c.newest().cold.name(), "R3b");
    }

    #[test]
    fn v16_root_of_only_new_keys_signed_only_by_them_refused() {
        // A full takeover attempt: v2 lists only new cold and hardware keys, signed only by
        // them (every block valid under v2's own keys). Root 1's keys never signed: refused.
        let r = TestRoot {
            cold: ("R3x", 40),
            hardware: vec![("H1x", 41), ("H2x", 42)],
            ..TestRoot::v(2)
        };
        let e = accepts(&r, &[Cold(40), Hw(41)]).unwrap_err();
        assert!(
            e.contains("not signed by the cold key and a hardware key of root 1"),
            "{e}"
        );
        // The same root with root 1's cold and hardware signatures added is accepted.
        assert!(accepts(&r, &[Cold(30), Hw(31), Cold(40), Hw(41)]).is_ok());
    }

    #[test]
    fn v17_no_skipping() {
        // A valid-looking v3 while the Host trusts v1 only.
        let e = accepts(&TestRoot::v(3), &[Cold(30), Hw(31)]).unwrap_err();
        assert!(e.contains("version 3 at path 2"), "{e}");
    }

    #[test]
    fn v18_version_must_equal_the_path() {
        let j = TestRoot::v(3).json();
        let s = sign(&j, &[Cold(30), Hw(31)]);
        let v1 = chain().newest().clone();
        assert!(verify_next(&v1, j.as_bytes(), s.as_bytes()).is_err());
    }

    #[test]
    fn v19_v2_drops_y1_then_y1_refused() {
        let r = TestRoot {
            release: vec![("Y2", 2)],
            ..TestRoot::v(2)
        };
        let c = accepts(&r, &[Cold(30), Hw(31)]).unwrap();
        let msg = b"{}";
        assert!(release_sig::verify_release_sig(
            msg,
            &sign_release(1, msg),
            &c.newest().release_keys
        )
        .is_err());
        assert!(release_sig::verify_release_sig(
            msg,
            &sign_release(2, msg),
            &c.newest().release_keys
        )
        .is_ok());
    }

    #[test]
    fn v20_old_root_version_signed_by_a_key_still_in_root_k() {
        let r = TestRoot {
            release: vec![("Y2", 2)],
            ..TestRoot::v(2)
        };
        let c = accepts(&r, &[Cold(30), Hw(31)]).unwrap();
        let bytes = mt::write(&mt::drop_json()); // root_version 1
        let keys = &c.newest().release_keys;
        let by_y2 = sign_release(2, &bytes);
        assert!(verify_manifest(&bytes, by_y2.as_bytes(), Channel::Testers, keys, c.k()).is_ok());
        let by_y1 = sign_release(1, &bytes);
        assert!(verify_manifest(&bytes, by_y1.as_bytes(), Channel::Testers, keys, c.k()).is_err());
    }

    #[test]
    fn v21_bad_root_shapes_refused() {
        let two_cold = TestRoot {
            hardware: vec![("Y1-root", 31)],
            extra: "",
            ..TestRoot::v(2)
        };
        // Two cold keys: written by hand (TestRoot has one cold slot).
        let j = two_cold
            .json()
            .replacen("\"role\": \"hardware\"", "\"role\": \"cold\"", 1);
        assert!(parse_root(j.as_bytes(), 2).is_err());
        let no_hw = TestRoot {
            hardware: vec![],
            ..TestRoot::v(2)
        };
        assert!(parse_root(no_hw.json().as_bytes(), 2).is_err());
        let rule = TestRoot {
            root_rule: "cold",
            ..TestRoot::v(2)
        };
        assert!(parse_root(rule.json().as_bytes(), 2).is_err());
        let unknown = TestRoot {
            extra: ",\n  \"future\": 1",
            ..TestRoot::v(2)
        };
        assert!(parse_root(unknown.json().as_bytes(), 2)
            .unwrap_err()
            .contains("unknown field"));
        // Unknown fields inside a key entry too.
        let j = TestRoot::v(2)
            .json()
            .replacen("{\"id\": \"Y1\",", "{\"x\": 1, \"id\": \"Y1\",", 1);
        assert!(parse_root(j.as_bytes(), 2).is_err());
        // The same key in both lists; repeated ids; a threshold of 2; a comment on a key.
        let j = TestRoot::v(2).json().replacen(
            "\"release_threshold\": 1",
            "\"release_threshold\": 2",
            1,
        );
        assert!(parse_root(j.as_bytes(), 2).is_err());
        let dup_id = TestRoot {
            release: vec![("Y1", 1), ("Y1", 2)],
            ..TestRoot::v(2)
        };
        assert!(parse_root(dup_id.json().as_bytes(), 2).is_err());
        let j = TestRoot::v(2).json();
        let line = crate::release_sig::testkit::sk_line(1, crate::release_sig::RELEASE_APPLICATION);
        let commented = j.replacen(&line, &format!("{line} me@host"), 1);
        assert!(parse_root(commented.as_bytes(), 2).is_err());
        // Duplicate keys (JSON) refused.
        let j =
            TestRoot::v(2)
                .json()
                .replacen("\"version\": 2,", "\"version\": 2, \"version\": 2,", 1);
        assert!(parse_root(j.as_bytes(), 2).is_err());
        // A release key with the root application is refused.
        let j = TestRoot::v(2).json().replacen(
            &line,
            &crate::release_sig::testkit::sk_line(1, crate::release_sig::ROOT_APPLICATION),
            1,
        );
        assert!(parse_root(j.as_bytes(), 2).is_err());
        assert!(parse_root(TestRoot::v(2).json().as_bytes(), 2).is_ok());
    }

    #[test]
    fn v45_embedded_root_must_match_the_pin() {
        let (j, s, pin) = super::testroots::v1();
        assert!(check_pin(j.as_bytes(), &pin).is_ok());
        let mut other = j.clone().into_bytes();
        other.insert(1, b' ');
        assert!(check_pin(&other, &pin).is_err());
        assert!(Chain::from_v1(&other, s.as_bytes(), &pin).is_err());
        // This build's own root 1: either both unset (a staging build without its settings: no
        // manifest can pass) or the bytes match the pin and verify.
        match EMBEDDED_ROOT_V1 {
            None => {
                assert!(ROOT_V1_SHA256.starts_with(PIN_PLACEHOLDER_PREFIX));
                assert!(embedded_chain().is_err());
            }
            Some(_) => {
                assert!(!ROOT_V1_SHA256.starts_with(PIN_PLACEHOLDER_PREFIX));
                assert_eq!(embedded_chain().unwrap().k(), 1);
            }
        }
    }

    /// The production root 1: a product build embeds and accepts it; a staging build refuses it.
    #[test]
    fn production_root_1() {
        let json = include_str!("../release-root/1.json").as_bytes();
        let sig = include_str!("../release-root/1.json.sig").as_bytes();
        let pin = "3ae7d623ca3d274ad79c930b420cf826a40a925d75337bcf817eeefa01b143f4";
        assert!(check_pin(json, pin).is_ok());
        #[cfg(not(feature = "staging"))]
        {
            assert_eq!(ROOT_V1_SHA256, pin);
            assert_eq!(Chain::from_v1(json, sig, pin).unwrap().k(), 1);
            let chain = embedded_chain().unwrap();
            let root = chain.newest();
            assert_eq!((root.version, root.sha256.as_str()), (1, pin));
            let ids = |keys: &[AllowedKey]| {
                keys.iter()
                    .map(|k| k.name().to_string())
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(&root.release_keys), ["Y1", "Y2"]);
            assert_eq!(ids(&root.root_keys()), ["R3", "Y1-root", "Y2-root"]);
        }
        #[cfg(feature = "staging")]
        {
            assert_ne!(ROOT_V1_SHA256, pin);
            assert!(Chain::from_v1(json, sig, pin).is_err());
        }
    }

    /// `pv-release-verify release` on a local `v2/` copy: the root 1 pin decides.
    #[test]
    fn release_dir_root_1_pin() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/pv-test-release-verify")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root")).unwrap();
        let (j, s, pin) = super::testroots::v1();
        std::fs::write(dir.join("root/1.json"), &j).unwrap();
        std::fs::write(dir.join("root/1.json.sig"), &s).unwrap();
        let bytes = mt::write(&mt::drop_json());
        let (json, sig) = (dir.join("release.json"), dir.join("release.json.sig"));
        std::fs::write(&json, &bytes).unwrap();
        std::fs::write(&sig, sign_release(1, &bytes)).unwrap();
        let verify = |given: Option<&str>, built_in: &str| {
            verify_release_dir(&dir, Channel::Testers, &json, &sig, given, built_in)
        };
        let wrong = "0".repeat(64);
        // A matching pin passes, built in or given.
        let (c, v) = verify(None, &pin).unwrap();
        assert_eq!((c.k(), v.manifest.version_code), (1, 20501));
        assert!(verify(Some(&pin), "TODO-root-ceremony").is_ok());
        assert!(verify(Some(&pin), &wrong).is_ok());
        // A wrong pin refuses, built in or given; root 1's own hash never stands in.
        assert!(verify(None, &wrong)
            .unwrap_err()
            .contains("not the pinned root"));
        assert!(verify(Some(&wrong), &pin).is_err());
        // The placeholder refuses, built in or given.
        assert!(verify(None, "TODO-root-ceremony")
            .unwrap_err()
            .contains("no root 1 pin"));
        assert!(verify(Some("TODO-x"), &pin).is_err());
        // `roots` with no pin checks root 1 against its own hash.
        let (c, own) = chain_from_dir(&dir, None).unwrap();
        assert_eq!((c.k(), own), (1, pin));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn v46_hardware_signature_without_uv_refused() {
        let r = TestRoot::v(1);
        let j = r.json();
        let pin = crate::release_manifest::hex(&Sha256::digest(j.as_bytes()));
        let s = sign(&j, &[Cold(30), HwFlags(31, FLAG_USER_PRESENT)]);
        assert!(Chain::from_v1(j.as_bytes(), s.as_bytes(), &pin).is_err());
        // Also as root N+1.
        assert!(accepts(&TestRoot::v(2), &[Cold(30), HwFlags(31, FLAG_USER_PRESENT)]).is_err());
        let s = sign(&j, &[Cold(30), HwFlags(31, UP_UV)]);
        assert!(Chain::from_v1(j.as_bytes(), s.as_bytes(), &pin).is_ok());
    }

    #[test]
    fn v47_root_size_caps_and_blocks() {
        // A root of 64 KiB + 1 (padded with spaces before the final brace).
        let r = TestRoot::v(2);
        let mut j = r.json();
        let pad = MAX_ROOT_BYTES + 1 - j.len();
        j.insert_str(j.len() - 2, &" ".repeat(pad));
        assert_eq!(j.len(), MAX_ROOT_BYTES + 1);
        let s = sign(&j, &[Cold(30), Hw(31)]);
        assert!(chain().push_next(j.as_bytes(), s.as_bytes()).is_err());
        // A .sig of 128 KiB + 1.
        let j = r.json();
        let mut s = sign(&j, &[Cold(30), Hw(31)]);
        s.push_str(&"\n".repeat(MAX_ROOT_SIG_BYTES + 1 - s.len()));
        assert!(chain().push_next(j.as_bytes(), s.as_bytes()).is_err());
        // 9 blocks.
        let nine: Vec<_> = (0..9)
            .map(|i| if i % 2 == 0 { Cold(30) } else { Hw(31) })
            .collect();
        assert!(accepts(&r, &nine).is_err());
        // 8 blocks are fine.
        let eight: Vec<_> = (0..8)
            .map(|i| if i % 2 == 0 { Cold(30) } else { Hw(31) })
            .collect();
        assert!(accepts(&r, &eight).is_ok());
        // Two blocks by the same hardware key are one hardware signature (no cold: refused).
        assert!(accepts(&r, &[Hw(31), Hw(31)]).is_err());
        // Text between blocks.
        let s = format!("{}junk\n{}", sign(&j, &[Cold(30)]), sign(&j, &[Hw(31)]));
        assert!(chain().push_next(j.as_bytes(), s.as_bytes()).is_err());
        // A block by a key in neither root refuses the root.
        assert!(accepts(&r, &[Cold(30), Hw(31), Hw(77)]).is_err());
        // A release key signing in the root namespace is in neither root's root keys.
        let rel = sign_sk(
            1,
            crate::release_sig::RELEASE_APPLICATION,
            crate::release_sig::ROOT_NAMESPACE,
            UP_UV,
            j.as_bytes(),
        );
        let s = format!("{}{rel}", sign(&j, &[Cold(30), Hw(31)]));
        assert!(chain().push_next(j.as_bytes(), s.as_bytes()).is_err());
        let _ = signed(&r);
    }
}
