//! Independent Rust implementation of the `flow-release/1` contract, written from the owner's
//! specification only; no third-party code or fixtures.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fmt};
use url::Url;

pub const CONTRACT: &str = "flow-release/1";
pub const MAX_REDIRECTS: usize = 3;
const SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
const PKCS8_PREFIX: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];

/// Failure codes, in the contract's check order (first failure wins).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    TlsRequired,
    BadSignature,
    BadManifest,
    WrongProduct,
    WrongChannel,
    WrongArch,
    KeyIdMismatch,
    Revoked,
    Incompatible,
    Downgrade,
    MissingArtifact,
    BadSize,
    BadChecksum,
    BadArtifactSignature,
}
impl Code {
    pub fn as_str(&self) -> &'static str {
        use Code::*;
        match self {
            TlsRequired => "TLS_REQUIRED",
            BadSignature => "BAD_SIGNATURE",
            BadManifest => "BAD_MANIFEST",
            WrongProduct => "WRONG_PRODUCT",
            WrongChannel => "WRONG_CHANNEL",
            WrongArch => "WRONG_ARCH",
            KeyIdMismatch => "KEY_ID_MISMATCH",
            Revoked => "REVOKED",
            Incompatible => "INCOMPATIBLE",
            Downgrade => "DOWNGRADE",
            MissingArtifact => "MISSING_ARTIFACT",
            BadSize => "BAD_SIZE",
            BadChecksum => "BAD_CHECKSUM",
            BadArtifactSignature => "BAD_ARTIFACT_SIGNATURE",
        }
    }
}
impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl std::error::Error for Code {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
}
impl Channel {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "stable" => Some(Self::Stable),
            "beta" => Some(Self::Beta),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}

// ---- keys -------------------------------------------------------------------------------------

/// SHA-256 of the DER SubjectPublicKeyInfo (contract §1).
pub fn fingerprint(pk: &[u8; 32]) -> String {
    let mut der = SPKI_PREFIX.to_vec();
    der.extend_from_slice(pk);
    hex::encode(Sha256::digest(der))
}

fn pem_body(pem: &str) -> Option<Vec<u8>> {
    let b: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    STANDARD.decode(b).ok()
}

pub fn public_from_spki_b64(b64: &str) -> Option<[u8; 32]> {
    let der = STANDARD.decode(b64.trim()).ok()?;
    (der.len() == 44 && der[..12] == SPKI_PREFIX).then(|| der[12..].try_into().ok())?
}
pub fn public_from_pem(pem: &str) -> Option<[u8; 32]> {
    let der = pem_body(pem)?;
    (der.len() == 44 && der[..12] == SPKI_PREFIX).then(|| der[12..].try_into().ok())?
}
pub fn private_from_pem(pem: &str) -> Option<SigningKey> {
    let der = pem_body(pem)?;
    (der.len() == 48 && der[..16] == PKCS8_PREFIX).then(|| SigningKey::from_bytes(&der[16..].try_into().ok().unwrap_or([0u8; 32])))
}
pub fn public_pem(pk: &[u8; 32]) -> String {
    let mut der = SPKI_PREFIX.to_vec();
    der.extend_from_slice(pk);
    format!("-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n", STANDARD.encode(der))
}
pub fn private_pem(seed: &[u8; 32]) -> String {
    let mut der = PKCS8_PREFIX.to_vec();
    der.extend_from_slice(seed);
    format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", STANDARD.encode(der))
}

/// Trust anchors, scoped per product and channel (never shared between stable and beta).
#[derive(Clone, Debug, Default)]
pub struct Anchors(Vec<(String, Channel, [u8; 32])>);
impl Anchors {
    pub fn add(&mut self, product: &str, channel: Channel, pk: [u8; 32]) {
        self.0.push((product.to_owned(), channel, pk));
    }
    /// `FLODESK_UPDATE_ANCHORS="flodesk:stable:<spki-b64>,flodesk:beta:<spki-b64>"` at build time.
    /// Unset or malformed ⇒ no anchors ⇒ every verification fails closed.
    pub fn compiled() -> Self {
        Self::parse(option_env!("FLODESK_UPDATE_ANCHORS").unwrap_or("")).unwrap_or_default()
    }
    pub fn parse(spec: &str) -> Option<Self> {
        let mut a = Self::default();
        for item in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let mut p = item.splitn(3, ':');
            let (prod, ch, key) = (p.next()?, Channel::parse(p.next()?)?, p.next()?);
            a.add(prod, ch, public_from_spki_b64(key)?);
        }
        Some(a)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn scope<'a>(&'a self, product: &'a str, channel: Channel) -> impl Iterator<Item = &'a [u8; 32]> {
        self.0.iter().filter(move |(p, c, _)| p == product && *c == channel).map(|(_, _, k)| k)
    }
}

fn decode_sig(text: &str) -> Option<Signature> {
    let raw = STANDARD.decode(text.trim()).ok()?;
    Some(Signature::from_bytes(&raw.as_slice().try_into().ok()?))
}
fn verify_with(key: &[u8; 32], msg: &[u8], sig: &Signature) -> bool {
    VerifyingKey::from_bytes(key).map_or(false, |vk| vk.verify_strict(msg, sig).is_ok())
}
pub fn sign_b64(key: &SigningKey, msg: &[u8]) -> String {
    STANDARD.encode(key.sign(msg).to_bytes())
}

// ---- manifest ---------------------------------------------------------------------------------

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct ArtifactEntry {
    name: String,
    sha256: String,
    size: u64,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Manifest {
    arch: String,
    artifacts: Vec<ArtifactEntry>,
    channel: String,
    #[serde(rename = "keyId")]
    key_id: Option<String>,
    #[serde(rename = "minHostVersion")]
    min_host_version: Option<String>,
    product: String,
    #[serde(rename = "publishedAt")]
    published_at: String,
    #[serde(rename = "revokedVersions")]
    revoked_versions: Vec<String>,
    schema: u32,
    version: String,
}

#[derive(Clone, Debug)]
pub struct DowngradeApproval {
    pub approved_by: String,
    pub reason: String,
}

pub struct Policy<'a> {
    pub product: &'a str,
    pub channel: Channel,
    pub arch: Option<&'a str>,
    pub installed: &'a Version,
    pub host_version: Option<&'a Version>,
    pub manifest_url: &'a str,
    pub artifact_name: &'a str,
    /// Immutable release directory, e.g. `https://poshakerp.top/downloads/` (must end with `/`).
    pub artifact_base_url: &'a str,
    pub max_size: u64,
    pub downgrade: Option<&'a DowngradeApproval>,
    pub require_artifact_signature: bool,
}

#[derive(Clone, Debug)]
pub struct VerifiedRelease {
    pub product: String,
    pub channel: Channel,
    pub version: Version,
    pub arch: String,
    pub published_at: String,
    pub key_fingerprint: String,
    pub manifest_sha256: String,
    pub artifact_name: String,
    /// Every artifact name in the signed manifest (needed to reject ambiguous selection).
    pub artifact_names: Vec<String>,
    pub artifact_url: String,
    pub size: u64,
    pub sha256: String,
    pub revoked_versions: Vec<String>,
    pub downgrade: Option<DowngradeApproval>,
    pub require_artifact_signature: bool,
}

fn parse_semver(s: &str) -> Option<Version> {
    if s.contains('+') {
        return None;
    }
    Version::parse(s).ok()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn artifact_url(base: &str, name: &str) -> Option<String> {
    let ok_name = !name.is_empty() && name != "." && name != ".." && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    let u = Url::parse(base).ok()?;
    let clean = u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.query().is_none() && u.fragment().is_none() && base.ends_with('/') && !u.path().split('/').any(|s| s == "..");
    (ok_name && clean).then(|| format!("{base}{name}"))
}

/// Checks 1–11 and artifact presence of check 12, in contract order. First failure wins.
/// The artifact is the one named by `policy.artifact_name`.
pub fn verify_manifest(
    anchors: &Anchors,
    policy: &Policy<'_>,
    known_revoked: &BTreeSet<String>,
    manifest: &[u8],
    signature_text: &str,
) -> Result<VerifiedRelease, Code> {
    verify_manifest_select(anchors, policy, known_revoked, manifest, signature_text, &|_, names| {
        names.iter().find(|n| n.as_str() == policy.artifact_name).cloned().ok_or(Code::MissingArtifact)
    })
}

/// Same checks, but the artifact is chosen by `select(version, names)` only after the signature,
/// canonical form and version were verified (the version is untrusted before that).
pub fn verify_manifest_select(
    anchors: &Anchors,
    policy: &Policy<'_>,
    known_revoked: &BTreeSet<String>,
    manifest: &[u8],
    signature_text: &str,
    select: &dyn Fn(&Version, &[String]) -> Result<String, Code>,
) -> Result<VerifiedRelease, Code> {
    // 1
    if !Url::parse(policy.manifest_url).map_or(false, |u| u.scheme() == "https") {
        return Err(Code::TlsRequired);
    }
    // 2: the raw received bytes must verify under a key anchored for the *expected* product + channel
    let sig = decode_sig(signature_text).ok_or(Code::BadSignature)?;
    let key = anchors.scope(policy.product, policy.channel).find(|k| verify_with(k, manifest, &sig)).ok_or(Code::BadSignature)?;
    // 3: schema and byte-exact canonical form (sorted keys, no whitespace)
    let value: serde_json::Value = serde_json::from_slice(manifest).map_err(|_| Code::BadManifest)?;
    if serde_json::to_vec(&value).map_err(|_| Code::BadManifest)? != manifest {
        return Err(Code::BadManifest);
    }
    let m: Manifest = serde_json::from_value(value).map_err(|_| Code::BadManifest)?;
    if m.schema != 1 {
        return Err(Code::BadManifest);
    }
    // 4, 5, 6
    if m.product != policy.product {
        return Err(Code::WrongProduct);
    }
    if Channel::parse(&m.channel) != Some(policy.channel) {
        return Err(Code::WrongChannel);
    }
    if policy.arch.map_or(false, |a| a != m.arch) {
        return Err(Code::WrongArch);
    }
    // 7
    let fp = fingerprint(key);
    if m.key_id.as_deref().map_or(false, |k| k != fp) {
        return Err(Code::KeyIdMismatch);
    }
    // 8
    let version = parse_semver(&m.version).ok_or(Code::BadManifest)?;
    let bad_date = m.published_at.len() != 10 || !m.published_at.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    let revoked: Vec<String> = m.revoked_versions.clone();
    if bad_date || revoked.iter().any(|r| parse_semver(r).is_none()) {
        return Err(Code::BadManifest);
    }
    // 9
    if revoked.contains(&m.version) || known_revoked.contains(&m.version) {
        return Err(Code::Revoked);
    }
    // 10: an unknown host version fails closed when a minimum is declared
    if let Some(min) = &m.min_host_version {
        let min = parse_semver(min).ok_or(Code::BadManifest)?;
        if policy.host_version.map_or(true, |h| h < &min) {
            return Err(Code::Incompatible);
        }
    }
    // 11: an installed version that is itself revoked may move to a lower safe version
    let installed_revoked = revoked.iter().any(|r| *r == policy.installed.to_string()) || known_revoked.contains(&policy.installed.to_string());
    if &version < policy.installed && policy.downgrade.is_none() && !installed_revoked {
        return Err(Code::Downgrade);
    }
    // 12 (manifest side)
    let names: Vec<String> = m.artifacts.iter().map(|a| a.name.clone()).collect();
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(Code::BadManifest);
    }
    let chosen = select(&version, &names)?;
    let art = m.artifacts.iter().find(|a| a.name == chosen).ok_or(Code::MissingArtifact)?;
    if art.size == 0 || art.size > policy.max_size {
        return Err(Code::BadSize);
    }
    if !is_sha256_hex(&art.sha256) {
        return Err(Code::BadManifest);
    }
    let url = artifact_url(policy.artifact_base_url, &art.name).ok_or(Code::BadManifest)?;
    Ok(VerifiedRelease {
        product: m.product,
        channel: policy.channel,
        version,
        arch: m.arch,
        published_at: m.published_at,
        key_fingerprint: fp,
        manifest_sha256: hex::encode(Sha256::digest(manifest)),
        artifact_name: art.name.clone(),
        artifact_names: names,
        artifact_url: url,
        size: art.size,
        sha256: art.sha256.clone(),
        revoked_versions: revoked,
        downgrade: policy.downgrade.cloned(),
        require_artifact_signature: policy.require_artifact_signature,
    })
}

/// Check 12 (file side): size, then SHA-256.
pub fn verify_artifact_bytes(rel: &VerifiedRelease, bytes: &[u8]) -> Result<(), Code> {
    if bytes.len() as u64 != rel.size {
        return Err(Code::BadSize);
    }
    if hex::encode(Sha256::digest(bytes)) != rel.sha256 {
        return Err(Code::BadChecksum);
    }
    Ok(())
}

/// Check 13: detached Ed25519 signature over the artifact bytes by an anchored key.
pub fn verify_artifact_signature(anchors: &Anchors, product: &str, channel: Channel, bytes: &[u8], signature_text: &str) -> Result<(), Code> {
    let sig = decode_sig(signature_text).ok_or(Code::BadArtifactSignature)?;
    anchors.scope(product, channel).any(|k| verify_with(k, bytes, &sig)).then_some(()).ok_or(Code::BadArtifactSignature)
}

/// Validates the full redirect chain of a download (origin first): HTTPS, no credentials, allow-listed hosts.
pub fn check_redirect_chain(chain: &[&str], allowed_hosts: &[&str]) -> Result<(), Code> {
    if chain.len() > MAX_REDIRECTS + 1 {
        return Err(Code::TlsRequired);
    }
    for hop in chain {
        let ok = Url::parse(hop).map_or(false, |u| u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.host_str().map_or(false, |h| allowed_hosts.contains(&h)));
        if !ok {
            return Err(Code::TlsRequired);
        }
    }
    Ok(())
}

/// Canonical manifest bytes for the release tooling (sorted keys, compact), the exact bytes that get signed.
pub fn canonical_bytes(value: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}
