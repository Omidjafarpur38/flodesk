use crate::{
    contract::{verify_artifact_signature, Anchors, Channel, Code, VerifiedRelease},
    error::{Result, UpdateError},
};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const LOCK_LEASE_SECS: u64 = 1800;

pub trait Fetcher {
    /// Opens `url` starting at byte `offset` (HTTP Range); must return only the remaining bytes.
    fn open(&self, url: &str, offset: u64) -> std::io::Result<Box<dyn Read>>;
}
pub trait Activator {
    /// Makes `payload` the running installation (runs the installer / swaps the portable exe).
    fn activate(&self, version: &Version, payload: &Path) -> std::io::Result<()>;
}
pub trait HealthCheck {
    fn healthy(&self, version: &Version) -> bool;
}

pub struct Env<'a> {
    pub fetcher: &'a dyn Fetcher,
    pub activator: &'a dyn Activator,
    pub health: &'a dyn HealthCheck,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub version: String,
    pub channel: Channel,
    pub file_name: String,
    pub sha256: String,
    pub size: u64,
    /// True only after a local health check passed for this exact payload.
    pub confirmed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Switching,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum EventKind {
    Adopted,
    Upgraded,
    AutoRecovered,
    RevocationRecovered,
    ApprovedDowngrade { approved_by: String, reason: String },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Event {
    pub at: u64,
    pub kind: EventKind,
    pub version: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct State {
    pub phase: Phase,
    pub current: Option<Entry>,
    pub previous: Option<Entry>,
    pub pending: Option<Entry>,
    /// Union of every `revokedVersions` ever learned from a verified manifest; never shrinks.
    #[serde(default)]
    pub revoked: BTreeSet<String>,
    pub history: Vec<Event>,
}
impl Default for State {
    fn default() -> Self {
        Self { phase: Phase::Idle, current: None, previous: None, pending: None, revoked: BTreeSet::new(), history: vec![] }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    UpToDate,
    Upgraded,
    Downgraded,
    /// The new version failed; the previously confirmed one is running again.
    RolledBack(String),
}

/// Layout under `root`: `state.json`, `update.lock`, `staging/`, `versions/<ver>/<file>`.
/// `root` never contains user settings; those live outside and are never touched here.
pub struct Updater {
    root: PathBuf,
    now: Box<dyn Fn() -> u64>,
}

struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn sha256_file(p: &Path) -> std::io::Result<String> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

impl Updater {
    pub fn new(root: impl Into<PathBuf>, now: impl Fn() -> u64 + 'static) -> Self {
        Self { root: root.into(), now: Box::new(now) }
    }

    fn staging(&self) -> PathBuf { self.root.join("staging") }
    fn payload(&self, e: &Entry) -> PathBuf { self.root.join("versions").join(&e.version).join(&e.file_name) }

    pub fn load(&self) -> Result<State> {
        match fs::read(self.root.join("state.json")) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| UpdateError::State(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, st: &State) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        let tmp = self.root.join("state.json.tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(st).map_err(|e| UpdateError::State(e.to_string()))?)?;
        f.sync_all()?;
        fs::rename(tmp, self.root.join("state.json"))?;
        Ok(())
    }

    fn lock(&self) -> Result<Lock> {
        fs::create_dir_all(&self.root)?;
        let path = self.root.join("update.lock");
        for _ in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    write!(f, "{}", (self.now)())?;
                    return Ok(Lock(path));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let ts: u64 = fs::read_to_string(&path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
                    if (self.now)().saturating_sub(ts) <= LOCK_LEASE_SECS {
                        return Err(UpdateError::Locked);
                    }
                    let _ = fs::remove_file(&path);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(UpdateError::Locked)
    }

    /// Records the already-installed, already-verified build as the trusted baseline.
    pub fn adopt_installed(&self, rel: &VerifiedRelease, payload: &Path) -> Result<()> {
        let _l = self.lock()?;
        let mut st = self.load()?;
        let entry = self.store(rel, payload, true)?;
        st.revoked.extend(rel.revoked_versions.iter().cloned());
        st.current = Some(entry);
        st.history.push(Event { at: (self.now)(), kind: EventKind::Adopted, version: rel.version.to_string() });
        self.save(&st)
    }

    fn store(&self, rel: &VerifiedRelease, src: &Path, confirmed: bool) -> Result<Entry> {
        if fs::metadata(src)?.len() != rel.size {
            return Err(Code::BadSize.into());
        }
        if sha256_file(src)? != rel.sha256 {
            return Err(Code::BadChecksum.into());
        }
        let entry = Entry { version: rel.version.to_string(), channel: rel.channel, file_name: rel.artifact_name.clone(), sha256: rel.sha256.clone(), size: rel.size, confirmed };
        let dest = self.payload(&entry);
        fs::create_dir_all(dest.parent().unwrap_or(&self.root))?;
        let _ = fs::remove_file(&dest);
        if fs::rename(src, &dest).is_err() {
            fs::copy(src, &dest)?;
            let _ = fs::remove_file(src);
        }
        Ok(entry)
    }

    fn download(&self, rel: &VerifiedRelease, f: &dyn Fetcher, art_sig: Option<(&Anchors, &str)>) -> Result<PathBuf> {
        fs::create_dir_all(self.staging())?;
        let part = self.staging().join(format!("{}.part", rel.artifact_name));
        let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have > rel.size {
            fs::remove_file(&part)?;
            have = 0;
        }
        let mut out = OpenOptions::new().create(true).append(true).open(&part)?;
        let mut rd = f.open(&rel.artifact_url, have)?.take(rel.size - have + 1);
        let copied = std::io::copy(&mut rd, &mut out)?; // I/O error leaves .part for resume
        out.sync_all()?;
        let total = have + copied;
        if total != rel.size {
            if total > rel.size {
                let _ = fs::remove_file(&part);
            }
            return Err(Code::BadSize.into());
        }
        if sha256_file(&part)? != rel.sha256 {
            let _ = fs::remove_file(&part);
            return Err(Code::BadChecksum.into());
        }
        if rel.require_artifact_signature {
            let ok = art_sig.map_or(false, |(anchors, sig)| {
                fs::read(&part).map_or(false, |b| verify_artifact_signature(anchors, &rel.product, rel.channel, &b, sig).is_ok())
            });
            if !ok {
                let _ = fs::remove_file(&part);
                return Err(Code::BadArtifactSignature.into());
            }
        }
        Ok(part)
    }

    fn usable(&self, e: &Entry, revoked: &BTreeSet<String>) -> bool {
        e.confirmed
            && !revoked.contains(&e.version)
            && sha256_file(&self.payload(e)).map_or(false, |h| h == e.sha256)
    }

    fn activate_healthy(&self, e: &Entry, env: &Env<'_>) -> bool {
        let Ok(v) = Version::parse(&e.version) else { return false };
        env.activator.activate(&v, &self.payload(e)).is_ok() && env.health.healthy(&v)
    }

    /// Automatic failed-upgrade recovery: only ever returns to the still-trusted `current`.
    fn recover_to_current(&self, st: &mut State, env: &Env<'_>, why: &str) -> Result<Outcome> {
        let target = st.current.clone().filter(|c| self.usable(c, &st.revoked));
        let Some(target) = target.filter(|t| self.activate_healthy(t, env)) else {
            st.phase = Phase::Failed;
            self.save(st)?;
            return Err(UpdateError::NoRollbackTarget(why.to_owned()));
        };
        if let Some(p) = st.pending.take() {
            let _ = fs::remove_dir_all(self.root.join("versions").join(&p.version));
        }
        st.phase = Phase::Idle;
        st.history.push(Event { at: (self.now)(), kind: EventKind::AutoRecovered, version: target.version.clone() });
        self.save(st)?;
        Ok(Outcome::RolledBack(why.to_owned()))
    }

    fn commit_pending(&self, st: &mut State, kind: EventKind) -> Result<()> {
        let Some(mut p) = st.pending.take() else { return Ok(()) };
        p.confirmed = true;
        let old = st.current.replace(p.clone());
        if let Some(old) = old {
            if let Some(prev) = st.previous.take() {
                if prev.version != old.version && prev.version != p.version {
                    let _ = fs::remove_dir_all(self.root.join("versions").join(&prev.version));
                }
            }
            st.previous = Some(old);
        }
        st.phase = Phase::Idle;
        st.history.push(Event { at: (self.now)(), kind, version: p.version });
        self.save(st)
    }

    /// Resolves an interrupted switch and drops stale staging temp files. Call at every startup.
    pub fn recover(&self, env: &Env<'_>) -> Result<()> {
        let _l = self.lock()?;
        let mut st = self.load()?;
        self.recover_locked(&mut st, env)
    }

    fn recover_locked(&self, st: &mut State, env: &Env<'_>) -> Result<()> {
        if st.phase == Phase::Switching {
            let ok = st.pending.clone().map_or(false, |p| {
                !st.revoked.contains(&p.version)
                    && sha256_file(&self.payload(&p)).map_or(false, |h| h == p.sha256)
                    && Version::parse(&p.version).map_or(false, |v| env.health.healthy(&v))
            });
            if ok {
                self.commit_pending(st, EventKind::Upgraded)?;
            } else {
                self.recover_to_current(st, env, "interrupted switch failed health check")?;
            }
        }
        if let Ok(rd) = fs::read_dir(self.staging()) {
            for e in rd.flatten() {
                if e.path().extension().map_or(false, |x| x == "tmp") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        // A revoked running build moves to the retained previous one, if that one is itself usable.
        if let Some(cur) = st.current.clone() {
            if st.revoked.contains(&cur.version) {
                match st.previous.clone().filter(|p| self.usable(p, &st.revoked) && self.activate_healthy(p, env)) {
                    Some(prev) => {
                        st.current = Some(prev.clone());
                        st.previous = None;
                        let _ = fs::remove_dir_all(self.root.join("versions").join(&cur.version));
                        st.history.push(Event { at: (self.now)(), kind: EventKind::RevocationRecovered, version: prev.version });
                    }
                    None => {
                        st.phase = Phase::Failed;
                        self.save(st)?;
                        return Err(UpdateError::NoRollbackTarget("current revoked and no healthy previous".into()));
                    }
                }
            }
        }
        self.save(st)
    }

    pub fn apply(&self, rel: &VerifiedRelease, art_sig: Option<(&Anchors, &str)>, env: &Env<'_>) -> Result<Outcome> {
        let _l = self.lock()?;
        let mut st = self.load()?;
        st.revoked.extend(rel.revoked_versions.iter().cloned());
        self.recover_locked(&mut st, env)?;
        let cur = st.current.clone().ok_or_else(|| UpdateError::NoRollbackTarget("no trusted baseline recorded".into()))?;
        let cur_v = Version::parse(&cur.version).map_err(|e| UpdateError::State(e.to_string()))?;
        if rel.version == cur_v {
            return Ok(Outcome::UpToDate);
        }
        let downgrade = rel.version < cur_v;
        if downgrade && rel.downgrade.is_none() {
            return Err(Code::Downgrade.into());
        }
        if st.revoked.contains(&rel.version.to_string()) {
            return Err(Code::Revoked.into());
        }
        let part = self.download(rel, env.fetcher, art_sig)?;
        let entry = self.store(rel, &part, false)?;
        st.pending = Some(entry.clone());
        st.phase = Phase::Switching;
        self.save(&st)?;
        let healthy = match env.activator.activate(&rel.version, &self.payload(&entry)) {
            Ok(()) => env.health.healthy(&rel.version),
            Err(e) => return self.recover_to_current(&mut st, env, &format!("activation failed: {e}")),
        };
        if !healthy {
            return self.recover_to_current(&mut st, env, "health check failed");
        }
        let kind = match &rel.downgrade {
            Some(d) if downgrade => EventKind::ApprovedDowngrade { approved_by: d.approved_by.clone(), reason: d.reason.clone() },
            _ => EventKind::Upgraded,
        };
        self.commit_pending(&mut st, kind)?;
        Ok(if downgrade { Outcome::Downgraded } else { Outcome::Upgraded })
    }
}
