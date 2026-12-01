mod common;
use common::*;
use flowdesk_update::{contract::*, error::UpdateError as E, updater::*};
use semver::Version;
use std::{cell::Cell, collections::BTreeSet, fs, io::Read, path::Path};

const NOW: u64 = 1_800_000_000;

struct Mem { data: Vec<u8>, cut: Option<usize> }
struct Cut(std::io::Cursor<Vec<u8>>, usize, usize);
impl Read for Cut { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { if self.2 >= self.1 { return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "cut")); } let n = self.0.read(b)?; self.2 += n; Ok(n) } }
impl Fetcher for Mem { fn open(&self, _u: &str, off: u64) -> std::io::Result<Box<dyn Read>> { let rest = self.data[off as usize..].to_vec(); Ok(match self.cut { Some(c) => Box::new(Cut(std::io::Cursor::new(rest), c, 0)), None => Box::new(std::io::Cursor::new(rest)) }) } }
struct Act { fail: bool, calls: Cell<u32> }
impl Activator for Act { fn activate(&self, v: &Version, p: &Path) -> std::io::Result<()> { self.calls.set(self.calls.get() + 1); assert!(p.exists()); if self.fail && v.to_string() != "1.5.3" { Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "file locked")) } else { Ok(()) } } }
struct Hl(Vec<&'static str>);
impl HealthCheck for Hl { fn healthy(&self, v: &Version) -> bool { !self.0.contains(&v.to_string().as_str()) } }
fn ok_act() -> Act { Act { fail: false, calls: Cell::new(0) } }
fn env<'a>(f: &'a Mem, a: &'a Act, h: &'a Hl) -> Env<'a> { Env { fetcher: f, activator: a, health: h } }
fn mem(r: &Rel) -> Mem { Mem { data: r.payload.clone(), cut: None } }

struct Fx { dir: tempfile::TempDir }
impl Fx {
    fn new(base: &str) -> (Self, Updater) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("config")).unwrap();
        fs::write(dir.path().join("config/RustDesk2.toml"), "rendezvous_server = 'test.example:21116'\nkey = 'user-key'\n").unwrap();
        let u = Updater::new(dir.path().join("app"), || NOW);
        let b = stable(base, b"base-build");
        let v = verify("0.0.0", &b).unwrap();
        let p = dir.path().join("seed.exe");
        fs::write(&p, &b.payload).unwrap();
        u.adopt_installed(&v, &p).unwrap();
        (Fx { dir }, u)
    }
    fn settings(&self) -> String { fs::read_to_string(self.dir.path().join("config/RustDesk2.toml")).unwrap() }
}

#[test]
fn upgrade_keeps_settings_and_retains_previous() {
    let (fx, u) = Fx::new("1.5.3");
    let before = fx.settings();
    let r = stable("1.5.4", b"new-build-bytes");
    let out = u.apply(&verify("1.5.3", &r).unwrap(), None, &env(&mem(&r), &ok_act(), &Hl(vec![]))).unwrap();
    assert_eq!(out, Outcome::Upgraded);
    let st = u.load().unwrap();
    assert_eq!((st.current.unwrap().version.as_str(), st.previous.unwrap().version.as_str()), ("1.5.4", "1.5.3"));
    assert_eq!(fx.settings(), before);
}

#[test]
fn altered_or_incomplete_artifact_is_not_installed() {
    let (_fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"new-build-bytes");
    let v = verify("1.5.3", &r).unwrap();
    let act = ok_act();
    let mut altered = r.payload.clone();
    altered[0] ^= 1;
    assert!(matches!(u.apply(&v, None, &env(&Mem { data: altered, cut: None }, &act, &Hl(vec![]))), Err(E::Contract(Code::BadChecksum))));
    assert!(matches!(u.apply(&v, None, &env(&Mem { data: r.payload[..5].to_vec(), cut: None }, &act, &Hl(vec![]))), Err(E::Contract(Code::BadSize))));
    let mut longer = r.payload.clone();
    longer.extend_from_slice(b"extra");
    assert!(matches!(u.apply(&v, None, &env(&Mem { data: longer, cut: None }, &act, &Hl(vec![]))), Err(E::Contract(Code::BadSize))));
    assert_eq!(act.calls.get(), 0, "nothing may be activated");
    assert_eq!(u.load().unwrap().current.unwrap().version, "1.5.3");
}

#[test]
fn detached_signature_is_enforced_when_required() {
    let (_fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"new-build-bytes");
    let mut v = verify("1.5.3", &r).unwrap();
    v.require_artifact_signature = true;
    let a = anchors();
    assert!(matches!(u.apply(&v, None, &env(&mem(&r), &ok_act(), &Hl(vec![]))), Err(E::Contract(Code::BadArtifactSignature))));
    let bad = sign_b64(&key(2), &r.payload);
    assert!(matches!(u.apply(&v, Some((&a, &bad)), &env(&mem(&r), &ok_act(), &Hl(vec![]))), Err(E::Contract(Code::BadArtifactSignature))));
    let good = sign_b64(&key(1), &r.payload);
    assert_eq!(u.apply(&v, Some((&a, &good)), &env(&mem(&r), &ok_act(), &Hl(vec![]))).unwrap(), Outcome::Upgraded);
}

#[test]
fn interrupted_download_resumes() {
    let (_fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"0123456789-new-build");
    let v = verify("1.5.3", &r).unwrap();
    assert!(matches!(u.apply(&v, None, &env(&Mem { data: r.payload.clone(), cut: Some(4) }, &ok_act(), &Hl(vec![]))), Err(E::Io(_))));
    assert_eq!(u.load().unwrap().current.unwrap().version, "1.5.3");
    assert_eq!(u.apply(&v, None, &env(&mem(&r), &ok_act(), &Hl(vec![]))).unwrap(), Outcome::Upgraded);
}

#[test]
fn failed_health_or_locked_file_recovers_to_previous() {
    for (fail_act, bad_health) in [(false, vec!["1.5.4"]), (true, vec![])] {
        let (fx, u) = Fx::new("1.5.3");
        let before = fx.settings();
        let r = stable("1.5.4", b"new-build-bytes");
        let act = Act { fail: fail_act, calls: Cell::new(0) };
        let out = u.apply(&verify("1.5.3", &r).unwrap(), None, &env(&mem(&r), &act, &Hl(bad_health))).unwrap();
        assert!(matches!(out, Outcome::RolledBack(_)));
        let st = u.load().unwrap();
        assert_eq!((st.current.unwrap().version.as_str(), st.phase), ("1.5.3", Phase::Idle));
        assert!(st.pending.is_none());
        assert_eq!(fx.settings(), before);
    }
}

#[test]
fn no_recovery_to_corrupted_target() {
    let (fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"new-build-bytes");
    fs::write(fx.dir.path().join("app/versions/1.5.3/flowdesk-1.5.3-win-x64.exe"), b"tampered").unwrap();
    let res = u.apply(&verify("1.5.3", &r).unwrap(), None, &env(&mem(&r), &ok_act(), &Hl(vec!["1.5.4"])));
    assert!(matches!(res, Err(E::NoRollbackTarget(_))));
    assert_eq!(u.load().unwrap().phase, Phase::Failed);
}

#[test]
fn interrupted_switch_is_resolved_on_startup() {
    let (fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"new-build-bytes");
    let v = verify("1.5.3", &r).unwrap();
    let mut st = u.load().unwrap();
    let dir = fx.dir.path().join("app/versions/1.5.4");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(&v.artifact_name), &r.payload).unwrap();
    st.pending = Some(Entry { version: "1.5.4".into(), channel: Channel::Stable, file_name: v.artifact_name.clone(), sha256: v.sha256.clone(), size: v.size, confirmed: false });
    st.phase = Phase::Switching;
    fs::write(fx.dir.path().join("app/state.json"), serde_json::to_vec(&st).unwrap()).unwrap();
    u.recover(&env(&mem(&r), &ok_act(), &Hl(vec!["1.5.4"]))).unwrap();
    assert_eq!(u.load().unwrap().current.unwrap().version, "1.5.3");
    assert!(!dir.exists());
}

#[test]
fn concurrent_updates_are_serialized() {
    let (fx, u) = Fx::new("1.5.3");
    fs::write(fx.dir.path().join("app/update.lock"), NOW.to_string()).unwrap();
    let r = stable("1.5.4", b"new-build-bytes");
    let v = verify("1.5.3", &r).unwrap();
    assert!(matches!(u.apply(&v, None, &env(&mem(&r), &ok_act(), &Hl(vec![]))), Err(E::Locked)));
    let stale = Updater::new(fx.dir.path().join("app"), || NOW + 10_000);
    assert!(stale.apply(&v, None, &env(&mem(&r), &ok_act(), &Hl(vec![]))).is_ok(), "stale lock is taken over");
}

#[test]
fn downgrade_is_explicit_and_recorded() {
    let (_fx, u) = Fx::new("1.5.4");
    let old = stable("1.5.3", b"older-build");
    let i = ver("1.5.4");
    let ap = DowngradeApproval { approved_by: "admin".into(), reason: "regression".into() };
    let mut p = policy(&i, &old.name);
    p.downgrade = Some(&ap);
    let mut v = verify_manifest(&anchors(), &p, &BTreeSet::new(), &old.manifest, &old.sig).unwrap();
    v.downgrade = None; // defence in depth: the updater itself must refuse an unapproved downgrade
    assert!(matches!(u.apply(&v, None, &env(&mem(&old), &ok_act(), &Hl(vec![]))), Err(E::Contract(Code::Downgrade))));
    v.downgrade = Some(ap);
    assert_eq!(u.apply(&v, None, &env(&mem(&old), &ok_act(), &Hl(vec![]))).unwrap(), Outcome::Downgraded);
    assert!(u.load().unwrap().history.iter().any(|e| matches!(&e.kind, EventKind::ApprovedDowngrade { approved_by, .. } if approved_by == "admin")));
}

#[test]
fn revoked_running_version_moves_to_healthy_previous_only() {
    let (_fx, u) = Fx::new("1.5.3");
    let r = stable("1.5.4", b"new-build-bytes");
    let m = mem(&r);
    u.apply(&verify("1.5.3", &r).unwrap(), None, &env(&m, &ok_act(), &Hl(vec![]))).unwrap();
    // a later signed manifest (for 1.5.5) revokes 1.5.4; learning it makes the updater fall back to 1.5.3
    let next = B { revoked: vec!["1.5.4".into()], ..B::new("1.5.5") }.build(b"v155");
    let nv = verify("1.5.4", &next).unwrap();
    u.apply(&nv, None, &env(&Mem { data: vec![], cut: None }, &ok_act(), &Hl(vec![]))).unwrap_err();
    assert_eq!(u.load().unwrap().current.unwrap().version, "1.5.3");
    assert!(u.load().unwrap().revoked.contains("1.5.4"));
    // revoking the only remaining target leaves no healthy fallback
    let worse = B { revoked: vec!["1.5.4".into(), "1.5.3".into()], ..B::new("1.5.6") }.build(b"v156");
    let wv = verify("1.5.3", &worse).unwrap();
    assert!(matches!(u.apply(&wv, None, &env(&Mem { data: vec![], cut: None }, &ok_act(), &Hl(vec![]))), Err(E::NoRollbackTarget(_))));
}
