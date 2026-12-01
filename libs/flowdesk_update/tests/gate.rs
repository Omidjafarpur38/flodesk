mod common;
use common::*;
use flowdesk_update::{contract::*, gate::*, select::*};
use std::{cell::RefCell, collections::{BTreeSet, HashMap}, fs, io, path::Path};

const MURL: &str = "https://poshakerp.top/downloads/manifest.json";
fn url(n: &str) -> String { format!("https://poshakerp.top/downloads/{n}") }

#[derive(Default)]
struct Net { files: HashMap<String, (Vec<u8>, Vec<String>)> }
impl Net {
    fn put(&mut self, u: &str, b: &[u8]) { self.files.insert(u.into(), (b.to_vec(), vec![u.into()])); }
    fn put_via(&mut self, u: &str, b: &[u8], chain: &[&str]) { self.files.insert(u.into(), (b.to_vec(), chain.iter().map(|s| s.to_string()).collect())); }
}
impl Transport for Net {
    fn get_small(&self, u: &str, _max: u64) -> io::Result<(Vec<u8>, Vec<String>)> { self.files.get(u).cloned().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, u.to_owned())) }
    fn download(&self, u: &str, dest: &Path) -> io::Result<Vec<String>> { let (b, c) = self.files.get(u).cloned().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, u.to_owned()))?; fs::write(dest, b)?; Ok(c) }
}
#[derive(Default)]
struct Inst { calls: RefCell<Vec<(String, String)>> }
impl Installer for Inst { fn install(&self, a: &AuthorizedInstall) -> io::Result<()> { assert!(a.path().exists()); self.calls.borrow_mut().push((a.version().to_string(), a.sha256().to_owned())); Ok(()) } }

const INSTALL: &str = "flowdesk-1.5.4-win-x64-install.exe";
const PORTABLE: &str = "flowdesk-1.5.4-win-x64-portable.exe";

fn publish(net: &mut Net, signer: u8, files: &[(&str, &[u8])], revoked: &[&str]) {
    let (m, sig) = multi("1.5.4", files, revoked, signer);
    net.put(MURL, &m);
    net.put(&format!("{MURL}.sig"), sig.as_bytes());
    for (n, b) in files { net.put(&url(n), b); net.put(&url(&format!("{n}.sig")), sign_b64(&key(signer), b).as_bytes()); }
}
fn run(net: &Net, anchors: &Anchors, kind: Kind, installed: &str, known: &BTreeSet<String>, require_sig: bool) -> (Result<Outcome, GateError>, Inst, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let inst = Inst::default();
    let i = ver(installed);
    let staging = tmp.path().join("staging");
    let store = tmp.path().join("revoked.json");
    if !known.is_empty() { fs::write(&store, serde_json::to_vec(known).unwrap()).unwrap(); }
    let r = check_and_install(&Config { anchors, channel: Channel::Stable, kind, installed: &i, host_version: None, manifest_url: MURL, staging: &staging, revoked_store: &store, require_artifact_signature: require_sig }, net, &inst);
    (r, inst, tmp)
}
fn rejected(r: &Result<Outcome, GateError>) -> &'static str { match r { Err(GateError::Rejected(c)) => c.as_str(), Err(GateError::Disabled) => "DISABLED", Err(GateError::Io(_)) => "IO", Ok(_) => "OK" } }

#[test]
fn accepted_release_reaches_installer_exactly_once_with_the_selected_kind() {
    let mut net = Net::default();
    publish(&mut net, 1, &[(INSTALL, b"installer-bytes"), (PORTABLE, b"portable-bytes")], &[]);
    let (r, inst, _t) = run(&net, &anchors(), Kind::Installer, "1.5.3", &BTreeSet::new(), true);
    assert_eq!(r.unwrap(), Outcome::Installed(ver("1.5.4")));
    let calls = inst.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, hex::encode(sha2::Sha256::digest(b"installer-bytes")));
    let (r, inst, _t) = run(&net, &anchors(), Kind::Portable, "1.5.3", &BTreeSet::new(), true);
    assert!(r.is_ok());
    assert_eq!(inst.calls.borrow()[0].1, hex::encode(sha2::Sha256::digest(b"portable-bytes")));
    let (r, inst, _t) = run(&net, &anchors(), Kind::Installer, "1.5.4", &BTreeSet::new(), true);
    assert_eq!(r.unwrap(), Outcome::UpToDate);
    assert!(inst.calls.borrow().is_empty());
}

use sha2::Digest;

#[test]
fn every_rejection_leaves_the_installer_untouched() {
    let known = BTreeSet::new();
    // production-like build: no trust anchors compiled in => updates are off
    let mut net = Net::default();
    publish(&mut net, 1, &[(INSTALL, b"installer-bytes")], &[]);
    let (r, inst, _t) = run(&net, &Anchors::default(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!(rejected(&r), "DISABLED");
    assert!(inst.calls.borrow().is_empty());
    // signed by a key that is not anchored
    let mut bad = Net::default();
    publish(&mut bad, 2, &[(INSTALL, b"installer-bytes")], &[]);
    let (r, inst, _t) = run(&bad, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("BAD_SIGNATURE", 0));
    // artifact bytes altered after signing
    let mut alt = Net::default();
    publish(&mut alt, 1, &[(INSTALL, b"installer-bytes")], &[]);
    alt.put(&url(INSTALL), b"installer-bytez");
    let (r, inst, tmp) = run(&alt, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("BAD_CHECKSUM", 0));
    assert!(!tmp.path().join("staging").join(INSTALL).exists(), "rejected file is deleted from staging");
    // truncated download
    let mut short = Net::default();
    publish(&mut short, 1, &[(INSTALL, b"installer-bytes")], &[]);
    short.put(&url(INSTALL), b"inst");
    let (r, inst, _t) = run(&short, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("BAD_SIZE", 0));
    // detached signature by the wrong key
    let mut dsig = Net::default();
    publish(&mut dsig, 1, &[(INSTALL, b"installer-bytes")], &[]);
    dsig.put(&url(&format!("{INSTALL}.sig")), sign_b64(&key(2), b"installer-bytes").as_bytes());
    let (r, inst, _t) = run(&dsig, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("BAD_ARTIFACT_SIGNATURE", 0));
    // revoked by this manifest, and by an earlier one (replay)
    let mut rev = Net::default();
    publish(&mut rev, 1, &[(INSTALL, b"installer-bytes")], &["1.5.4"]);
    let (r, inst, _t) = run(&rev, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("REVOKED", 0));
    let learned: BTreeSet<String> = ["1.5.4".to_string()].into();
    let (r, inst, _t) = run(&net, &anchors(), Kind::Installer, "1.5.3", &learned, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("REVOKED", 0));
    // downgrade
    let (r, inst, _t) = run(&net, &anchors(), Kind::Installer, "1.6.0", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("DOWNGRADE", 0));
}

#[test]
fn origin_path_and_redirect_policy_is_enforced_before_installation() {
    let known = BTreeSet::new();
    let mut net = Net::default();
    publish(&mut net, 1, &[(INSTALL, b"installer-bytes")], &[]);
    let hostile: [&[&str]; 3] = [&[&url(INSTALL), "https://evil.example/downloads/x.exe"], &[&url(INSTALL), "http://poshakerp.top/downloads/x.exe"], &[&url(INSTALL), "https://poshakerp.top/other/x.exe"]];
    for chain in hostile {
        let mut n = Net::default();
        n.files = net.files.clone();
        n.put_via(&url(INSTALL), b"installer-bytes", chain);
        let (r, inst, _t) = run(&n, &anchors(), Kind::Installer, "1.5.3", &known, true);
        assert_eq!((rejected(&r), inst.calls.borrow().len()), ("TLS_REQUIRED", 0), "{chain:?}");
    }
    let mut hop4 = Net::default();
    hop4.files = net.files.clone();
    let u = url(INSTALL);
    hop4.put_via(&u, b"installer-bytes", &[u.as_str(); 6]);
    assert_eq!(rejected(&run(&hop4, &anchors(), Kind::Installer, "1.5.3", &known, true).0), "TLS_REQUIRED");
    // manifest itself must live on the approved origin
    let i = ver("1.5.3");
    let tmp = tempfile::tempdir().unwrap();
    let inst = Inst::default();
    for bad in ["http://poshakerp.top/downloads/manifest.json", "https://poshakerp.top/elsewhere/manifest.json", "https://evil.example/downloads/manifest.json"] {
        let r = check_and_install(&Config { anchors: &anchors(), channel: Channel::Stable, kind: Kind::Installer, installed: &i, host_version: None, manifest_url: bad, staging: tmp.path(), revoked_store: &tmp.path().join("r.json"), require_artifact_signature: true }, &net, &inst);
        assert_eq!(rejected(&r), "TLS_REQUIRED", "{bad}");
    }
    assert!(inst.calls.borrow().is_empty());
}

#[test]
fn ambiguous_or_missing_selection_is_rejected() {
    let known = BTreeSet::new();
    // a second file that would also auto-install
    let mut amb = Net::default();
    publish(&mut amb, 1, &[(INSTALL, b"a"), ("flowdesk-1.5.4-win-x64-no-install.exe", b"b")], &[]);
    let (r, inst, _t) = run(&amb, &anchors(), Kind::Installer, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("BAD_MANIFEST", 0));
    // requested kind absent (only the installer is published)
    let mut one = Net::default();
    publish(&mut one, 1, &[(INSTALL, b"a")], &[]);
    let (r, inst, _t) = run(&one, &anchors(), Kind::Portable, "1.5.3", &known, true);
    assert_eq!((rejected(&r), inst.calls.borrow().len()), ("MISSING_ARTIFACT", 0));
    // the generic packer name (no kind suffix) is never accepted
    let mut generic = Net::default();
    publish(&mut generic, 1, &[("flowdesk-1.5.4-win-x64.exe", b"a")], &[]);
    assert_eq!(rejected(&run(&generic, &anchors(), Kind::Installer, "1.5.3", &known, true).0), "MISSING_ARTIFACT");
    assert_eq!(rejected(&run(&generic, &anchors(), Kind::Portable, "1.5.3", &known, true).0), "MISSING_ARTIFACT");
    // duplicate names in the manifest
    let mut dup = Net::default();
    publish(&mut dup, 1, &[(INSTALL, b"a"), (INSTALL, b"a")], &[]);
    assert_eq!(rejected(&run(&dup, &anchors(), Kind::Installer, "1.5.3", &known, true).0), "BAD_MANIFEST");
    assert_eq!(expected_name(Kind::Portable, &ver("2.0.0")), "flowdesk-2.0.0-win-x64-portable.exe");
}

#[test]
fn learned_revocations_persist_and_block_a_replayed_old_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let store = tmp.path().join("revoked.json");
    let i = ver("1.5.3");
    let inst = Inst::default();
    let a = anchors();
    macro_rules! cfg { () => { Config { anchors: &a, channel: Channel::Stable, kind: Kind::Installer, installed: &i, host_version: None, manifest_url: MURL, staging: tmp.path(), revoked_store: &store, require_artifact_signature: false } }; }
    // a newer signed manifest (for 1.5.5) revokes 1.5.4 and is accepted
    let mut newer = Net::default();
    let (m, sig) = multi("1.5.5", &[("flowdesk-1.5.5-win-x64-install.exe", b"v155")], &["1.5.4"], 1);
    newer.put(MURL, &m); newer.put(&format!("{MURL}.sig"), sig.as_bytes()); newer.put(&url("flowdesk-1.5.5-win-x64-install.exe"), b"v155");
    assert!(check_and_install(&cfg!(), &newer, &inst).is_ok());
    assert!(load_revoked(&store).contains("1.5.4"));
    // an attacker replays the older, genuine 1.5.4 manifest (empty revoked list)
    let mut old = Net::default();
    publish(&mut old, 1, &[(INSTALL, b"installer-bytes")], &[]);
    let r = check_and_install(&cfg!(), &old, &inst);
    assert_eq!(rejected(&r), "REVOKED");
    assert_eq!(inst.calls.borrow().len(), 1, "only the legitimate 1.5.5 install happened");
}
