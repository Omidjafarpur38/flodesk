#![allow(dead_code)]
use ed25519_dalek::SigningKey;
use flowdesk_update::contract::*;
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const BASE: &str = "https://poshakerp.top/downloads/";
pub const MURL: &str = "https://poshakerp.top/downloads/manifest.json";
pub fn key(n: u8) -> SigningKey { SigningKey::from_bytes(&[n; 32]) }
pub fn pk(n: u8) -> [u8; 32] { key(n).verifying_key().to_bytes() }
pub fn ver(s: &str) -> Version { Version::parse(s).unwrap() }
pub fn anchors() -> Anchors { let mut a = Anchors::default(); a.add("flodesk", Channel::Stable, pk(1)); a.add("flodesk", Channel::Beta, pk(3)); a }

#[derive(Clone)]
pub struct Rel { pub manifest: Vec<u8>, pub sig: String, pub payload: Vec<u8>, pub name: String }

pub struct B { pub product: String, pub channel: String, pub arch: String, pub version: String, pub revoked: Vec<String>, pub min_host: Option<String>, pub key_id: Option<String>, pub schema: u32, pub signer: u8 }
impl B {
    pub fn new(version: &str) -> Self { B { product: "flodesk".into(), channel: "stable".into(), arch: "win-x64".into(), version: version.into(), revoked: vec![], min_host: None, key_id: Some(fingerprint(&pk(1))), schema: 1, signer: 1 } }
    pub fn build(&self, payload: &[u8]) -> Rel {
        let name = format!("flowdesk-{}-win-x64.exe", self.version);
        let v = serde_json::json!({"arch": self.arch, "artifacts": [{"name": name, "sha256": hex::encode(Sha256::digest(payload)), "size": payload.len()}],
            "channel": self.channel, "keyId": self.key_id, "minHostVersion": self.min_host, "product": self.product,
            "publishedAt": "2026-11-29", "revokedVersions": self.revoked, "schema": self.schema, "version": self.version});
        let manifest = canonical_bytes(&v);
        Rel { sig: sign_b64(&key(self.signer), &manifest), manifest, payload: payload.to_vec(), name }
    }
}
pub fn stable(v: &str, p: &[u8]) -> Rel { B::new(v).build(p) }

pub fn policy<'a>(installed: &'a Version, name: &'a str) -> Policy<'a> {
    Policy { product: "flodesk", channel: Channel::Stable, arch: Some("win-x64"), installed, host_version: None, manifest_url: MURL, artifact_name: name, artifact_base_url: BASE, max_size: 1 << 30, downgrade: None, require_artifact_signature: false }
}
pub fn verify(installed: &str, r: &Rel) -> Result<VerifiedRelease, Code> {
    let i = ver(installed);
    verify_manifest(&anchors(), &policy(&i, &r.name), &BTreeSet::new(), &r.manifest, &r.sig)
}

/// Manifest listing several artifacts (name, bytes) for one version.
pub fn multi(version: &str, files: &[(&str, &[u8])], revoked: &[&str], signer: u8) -> (Vec<u8>, String) {
    let arts: Vec<_> = files.iter().map(|(n, b)| serde_json::json!({"name": n, "sha256": hex::encode(Sha256::digest(b)), "size": b.len()})).collect();
    let v = serde_json::json!({"arch": "win-x64", "artifacts": arts, "channel": "stable", "keyId": fingerprint(&pk(signer)),
        "minHostVersion": null, "product": "flodesk", "publishedAt": "2026-11-29", "revokedVersions": revoked, "schema": 1, "version": version});
    let m = canonical_bytes(&v);
    let sig = sign_b64(&key(signer), &m);
    (m, sig)
}
