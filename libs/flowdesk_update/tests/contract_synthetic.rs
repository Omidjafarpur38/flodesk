mod common;
use common::*;
use flowdesk_update::contract::*;
use std::collections::BTreeSet;

fn code(r: Result<VerifiedRelease, Code>) -> &'static str { r.map(|_| "OK").unwrap_or_else(|c| c.as_str()) }

#[test]
fn accepts_valid_and_reports_each_failure_reason() {
    let r = stable("1.5.4", b"payload-bytes");
    assert_eq!(code(verify("1.5.3", &r)), "OK");
    let wrong_key = B { signer: 2, ..B::new("1.5.4") }.build(b"x");
    assert_eq!(code(verify("1.5.3", &wrong_key)), "BAD_SIGNATURE");
    let mut forged = stable("1.5.4", b"x");
    forged.manifest = String::from_utf8(forged.manifest).unwrap().replace("1.5.4", "9.9.9").into_bytes();
    assert_eq!(code(verify("1.5.3", &forged)), "BAD_SIGNATURE");
    assert_eq!(code(verify("1.5.3", &B { product: "otherproduct".into(), ..B::new("1.5.4") }.build(b"x"))), "WRONG_PRODUCT");
    assert_eq!(code(verify("1.5.3", &B { channel: "beta".into(), ..B::new("1.5.4") }.build(b"x"))), "WRONG_CHANNEL");
    assert_eq!(code(verify("1.5.3", &B { arch: "android-arm64".into(), ..B::new("1.5.4") }.build(b"x"))), "WRONG_ARCH");
    assert_eq!(code(verify("1.5.3", &B { key_id: Some("00".repeat(32)), ..B::new("1.5.4") }.build(b"x"))), "KEY_ID_MISMATCH");
    assert_eq!(code(verify("1.5.3", &B::new("1.5").build(b"x"))), "BAD_MANIFEST");
    assert_eq!(code(verify("1.5.3", &B::new("1.5.4+build").build(b"x"))), "BAD_MANIFEST");
    assert_eq!(code(verify("1.5.3", &B { schema: 2, ..B::new("1.5.4") }.build(b"x"))), "BAD_MANIFEST");
    assert_eq!(code(verify("1.5.3", &B { revoked: vec!["1.5.4".into()], ..B::new("1.5.4") }.build(b"x"))), "REVOKED");
    assert_eq!(code(verify("1.5.4", &stable("1.5.3", b"x"))), "DOWNGRADE");
    assert_eq!(code(verify("1.5.3", &stable("1.5.4", b"x"))), "OK");
}

#[test]
fn non_canonical_manifest_is_rejected_even_when_signed() {
    let mut r = stable("1.5.4", b"x");
    r.manifest = String::from_utf8(r.manifest).unwrap().replacen("{", "{ ", 1).into_bytes();
    r.sig = sign_b64(&key(1), &r.manifest);
    assert_eq!(code(verify("1.5.3", &r)), "BAD_MANIFEST");
}

#[test]
fn stable_and_beta_anchors_do_not_cross() {
    let beta = B { channel: "beta".into(), signer: 3, key_id: Some(fingerprint(&pk(3))), ..B::new("1.5.4-beta.1") }.build(b"x");
    let i = ver("1.5.3");
    let mut p = policy(&i, &beta.name);
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &beta.manifest, &beta.sig)), "BAD_SIGNATURE", "beta key must not verify under stable policy");
    p.channel = Channel::Beta;
    assert!(verify_manifest(&anchors(), &p, &BTreeSet::new(), &beta.manifest, &beta.sig).is_ok());
    assert_eq!(code(verify_manifest(&Anchors::default(), &p, &BTreeSet::new(), &beta.manifest, &beta.sig)), "BAD_SIGNATURE", "no anchors must fail closed");
}

#[test]
fn tls_host_compat_and_revocation_memory() {
    let r = stable("1.5.4", b"x");
    let i = ver("1.5.3");
    let mut p = policy(&i, &r.name);
    p.manifest_url = "http://poshakerp.top/manifest.json";
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &r.manifest, &r.sig)), "TLS_REQUIRED");
    let m = B { min_host: Some("10.0.0".into()), ..B::new("1.5.4") }.build(b"x");
    let mut p = policy(&i, &m.name);
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &m.manifest, &m.sig)), "INCOMPATIBLE", "unknown host fails closed");
    let (old, new) = (ver("9.0.0"), ver("10.0.1"));
    p.host_version = Some(&old);
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &m.manifest, &m.sig)), "INCOMPATIBLE");
    p.host_version = Some(&new);
    assert!(verify_manifest(&anchors(), &p, &BTreeSet::new(), &m.manifest, &m.sig).is_ok());
    // replay of an older manifest must not un-revoke a version learned earlier
    let known: BTreeSet<String> = ["1.5.4".to_string()].into();
    assert_eq!(code(verify_manifest(&anchors(), &policy(&i, &r.name), &known, &r.manifest, &r.sig)), "REVOKED");
}

#[test]
fn downgrade_rules() {
    let old = stable("1.5.3", b"x");
    let i = ver("1.5.4");
    let ap = DowngradeApproval { approved_by: "admin".into(), reason: "regression".into() };
    let mut p = policy(&i, &old.name);
    p.downgrade = Some(&ap);
    assert!(verify_manifest(&anchors(), &p, &BTreeSet::new(), &old.manifest, &old.sig).is_ok());
    let revoked_installed = B { revoked: vec!["1.5.4".into()], ..B::new("1.5.3") }.build(b"x");
    assert!(verify_manifest(&anchors(), &policy(&i, &revoked_installed.name), &BTreeSet::new(), &revoked_installed.manifest, &revoked_installed.sig).is_ok(), "revoked installed version may move to a lower safe one");
}

#[test]
fn artifact_checks_and_detached_signature() {
    let r = stable("1.5.4", b"0123456789");
    let rel = verify("1.5.3", &r).unwrap();
    assert!(verify_artifact_bytes(&rel, &r.payload).is_ok());
    let mut flipped = r.payload.clone();
    flipped[0] ^= 1;
    assert_eq!(verify_artifact_bytes(&rel, &flipped).unwrap_err(), Code::BadChecksum);
    assert_eq!(verify_artifact_bytes(&rel, &r.payload[..5]).unwrap_err(), Code::BadSize);
    let i = ver("1.5.3");
    let mut p = policy(&i, "other.exe");
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &r.manifest, &r.sig)), "MISSING_ARTIFACT");
    p = policy(&i, &r.name);
    p.max_size = 3;
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &r.manifest, &r.sig)), "BAD_SIZE");
    p.max_size = 1 << 20;
    p.artifact_base_url = "http://poshakerp.top/downloads/";
    assert_eq!(code(verify_manifest(&anchors(), &p, &BTreeSet::new(), &r.manifest, &r.sig)), "BAD_MANIFEST");
    let sig = sign_b64(&key(1), &r.payload);
    assert!(verify_artifact_signature(&anchors(), "flodesk", Channel::Stable, &r.payload, &sig).is_ok());
    assert_eq!(verify_artifact_signature(&anchors(), "flodesk", Channel::Stable, &flipped, &sig).unwrap_err(), Code::BadArtifactSignature);
    assert_eq!(verify_artifact_signature(&anchors(), "flodesk", Channel::Beta, &r.payload, &sig).unwrap_err(), Code::BadArtifactSignature);
}

#[test]
fn redirect_chain_policy() {
    let allow = ["poshakerp.top", "objects.githubusercontent.com"];
    assert!(check_redirect_chain(&["https://poshakerp.top/a", "https://objects.githubusercontent.com/b"], &allow).is_ok());
    for bad in [vec!["https://poshakerp.top/a", "http://poshakerp.top/b"], vec!["https://poshakerp.top/a", "https://evil.example/b"], vec!["https://u@poshakerp.top/a"], vec!["https://poshakerp.top/a"; 6]] {
        assert!(check_redirect_chain(&bad, &allow).is_err());
    }
}

#[test]
fn fingerprint_and_pem_roundtrip() {
    let seed = [7u8; 32];
    let pk = key(7).verifying_key().to_bytes();
    assert_eq!(public_from_pem(&public_pem(&pk)), Some(pk));
    assert_eq!(private_from_pem(&private_pem(&seed)).unwrap().verifying_key().to_bytes(), pk);
    assert_eq!(fingerprint(&pk).len(), 64);
}
