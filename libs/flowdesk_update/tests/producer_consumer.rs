//! Runs the real scripts/flowdesk/package_release.sh and feeds its actual output to the consumer code.
mod common;
use flowdesk_update::{contract::*, download::*, gate::authorize, select::*};
use semver::Version;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}, process::Command};

fn tool() -> &'static str { env!("CARGO_BIN_EXE_flodesk-release") }
fn script() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/flowdesk/package_release.sh") }

struct Produced { dir: tempfile::TempDir, anchors: Anchors, public_pem: String }

fn keygen(dir: &Path, name: &str) -> (String, String) {
    assert!(Command::new(tool()).args(["keygen", "--out-dir", dir.to_str().unwrap(), "--name", name]).output().unwrap().status.success());
    (fs::read_to_string(dir.join(format!("{name}.private.pem"))).unwrap(), fs::read_to_string(dir.join(format!("{name}.public.pem"))).unwrap())
}

fn produce(tag: &str, inputs: &[&str]) -> (Option<Produced>, std::process::Output) {
    let dir = tempfile::tempdir().unwrap();
    for i in inputs { fs::create_dir_all(dir.path().join("in").join(Path::new(i).parent().unwrap())).unwrap(); fs::write(dir.path().join("in").join(i), format!("packer-bytes-for-{tag}")).unwrap(); }
    let beta = tag.contains("-beta.");
    let (private, public) = keygen(dir.path(), "k");
    let mut cmd = Command::new("bash");
    cmd.arg(script()).current_dir(dir.path()).env("FLODESK_RELEASE_BIN", tool()).env("TAG", tag).env("PUBLIC_PEM", &public)
        .env(if beta { "RELEASE_ED25519_PRIVATE_KEY_PEM_FLODESK_BETA" } else { "RELEASE_ED25519_PRIVATE_KEY_PEM_FLODESK_STABLE" }, &private);
    let out = cmd.output().unwrap();
    if !out.status.success() { return (None, out); }
    let mut anchors = Anchors::default();
    anchors.add("flodesk", if beta { Channel::Beta } else { Channel::Stable }, public_from_pem(&public).unwrap());
    (Some(Produced { dir, anchors, public_pem: public }), out)
}

#[test]
fn consumer_accepts_script_output_for_both_kinds_and_site_metadata_matches() {
    let (p, _) = produce("v1.5.3", &["win/rustdesk-1.5.3-x86_64.exe"]);
    let p = p.expect("package_release.sh must succeed");
    let out = p.dir.path().join("out");
    let manifest = fs::read(out.join("manifest.json")).unwrap();
    let sig = fs::read_to_string(out.join("manifest.json.sig")).unwrap();
    let installed = Version::parse("1.5.2").unwrap();
    for kind in [Kind::Installer, Kind::Portable] {
        let policy = Policy { product: "flodesk", channel: Channel::Stable, arch: Some("win-x64"), installed: &installed, host_version: None, manifest_url: "https://poshakerp.top/downloads/manifest.json", artifact_name: "", artifact_base_url: &approved_base(), max_size: 1 << 30, downgrade: None, require_artifact_signature: true };
        let rel = verify_manifest_select(&p.anchors, &policy, &BTreeSet::new(), &manifest, &sig, &|v, n| require_unambiguous(n, kind, v)).unwrap();
        check_artifact_url(&rel.artifact_url).unwrap();
        let file = out.join(&rel.artifact_name);
        let asig = fs::read_to_string(out.join(format!("{}.sig", rel.artifact_name))).unwrap();
        authorize(&p.anchors, &rel, &file, Some(&asig)).unwrap();
        let k = if kind == Kind::Installer { "install" } else { "portable" };
        let meta: serde_json::Value = serde_json::from_slice(&fs::read(out.join(format!("site-metadata-{k}.json"))).unwrap()).unwrap();
        assert_eq!(meta["filename"], rel.artifact_name.as_str());
        assert_eq!(meta["url"], format!("/downloads/{}", rel.artifact_name).as_str(), "website url is the same-origin path");
        assert_eq!(meta["sha256"], rel.sha256.as_str());
        assert_eq!(meta["sizeBytes"], rel.size);
        assert_eq!(meta["keyFingerprint"], rel.key_fingerprint.as_str());
        assert_eq!(meta["authenticode"], "none");
        assert!(meta["approval"].is_null(), "approval is the owner's, never produced here");
        assert!(meta["id"].as_str().unwrap().starts_with("flodesk"));
        assert!(meta["source"]["license"].as_str().unwrap().contains("AGPL"));
    }
    assert!(fs::read_to_string(out.join("SHA256SUMS")).unwrap().contains("install.exe"));
    let _ = &p.public_pem;
}

#[test]
fn beta_output_verifies_only_under_beta_anchor() {
    let (p, _) = produce("v1.5.3-beta.1", &["rustdesk-1.5.3-beta.1-x86_64.exe"]);
    let p = p.expect("script");
    let out = p.dir.path().join("out");
    let (manifest, sig) = (fs::read(out.join("manifest.json")).unwrap(), fs::read_to_string(out.join("manifest.json.sig")).unwrap());
    let installed = Version::parse("1.5.2").unwrap();
    let mk = |ch| Policy { product: "flodesk", channel: ch, arch: Some("win-x64"), installed: &installed, host_version: None, manifest_url: "https://poshakerp.top/downloads/manifest.json", artifact_name: "flowdesk-1.5.3-beta.1-win-x64-install.exe", artifact_base_url: "https://poshakerp.top/downloads/", max_size: 1 << 30, downgrade: None, require_artifact_signature: false };
    assert!(verify_manifest(&p.anchors, &mk(Channel::Beta), &BTreeSet::new(), &manifest, &sig).is_ok());
    let mut stable_only = Anchors::default();
    stable_only.add("flodesk", Channel::Stable, public_from_pem(&p.public_pem).unwrap());
    assert_eq!(verify_manifest(&stable_only, &mk(Channel::Stable), &BTreeSet::new(), &manifest, &sig).unwrap_err(), Code::WrongChannel);
}

#[test]
fn script_refuses_missing_or_ambiguous_inputs() {
    for inputs in [vec![], vec!["a/rustdesk-1.5.3-x86_64.exe", "b/rustdesk-1.5.3-x86_64.exe"]] {
        let (p, out) = produce("v1.5.3", &inputs);
        assert!(p.is_none(), "must fail for inputs {inputs:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("expected exactly one"));
    }
}
