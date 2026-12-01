//! The only route from a downloaded file to an installer launch.
//!
//! `Installer::install` takes an [`AuthorizedInstall`]; its fields are private and `authorize` is the
//! only constructor, so code that bypasses verification does not compile:
//!
//! ```compile_fail
//! use flowdesk_update::gate::AuthorizedInstall;
//! fn forge(p: std::path::PathBuf) -> AuthorizedInstall {
//!     AuthorizedInstall { path: p, version: semver::Version::new(1, 0, 0), sha256: String::new(), size: 0 }
//! }
//! ```
use crate::{
    contract::{verify_artifact_signature, verify_manifest_select, Anchors, Channel, Code, Policy, VerifiedRelease},
    download::{approved_base, check_artifact_url, check_redirects},
    select::{require_unambiguous, Kind},
};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const MAX_SMALL_BYTES: u64 = 1 << 20;
pub const MAX_ARTIFACT_BYTES: u64 = 2 << 30;

pub trait Transport {
    /// GET a small file (at most `max` bytes). Returns the body and the URL chain followed, origin first.
    fn get_small(&self, url: &str, max: u64) -> std::io::Result<(Vec<u8>, Vec<String>)>;
    /// GET `url` into `dest`; returns the URL chain followed, origin first.
    fn download(&self, url: &str, dest: &Path) -> std::io::Result<Vec<String>>;
}

pub trait Installer {
    fn install(&self, authorized: &AuthorizedInstall) -> std::io::Result<()>;
}

#[derive(Debug)]
pub struct AuthorizedInstall {
    path: PathBuf,
    version: Version,
    sha256: String,
    size: u64,
}
impl AuthorizedInstall {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn version(&self) -> &Version {
        &self.version
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// Re-checks the file on disk against the verified manifest entry (size, SHA-256, detached signature if required).
pub fn authorize(anchors: &Anchors, rel: &VerifiedRelease, file: &Path, artifact_sig: Option<&str>) -> Result<AuthorizedInstall, Code> {
    check_artifact_url(&rel.artifact_url)?;
    let mut f = fs::File::open(file).map_err(|_| Code::MissingArtifact)?;
    let (mut h, mut n, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
    loop {
        let r = f.read(&mut buf).map_err(|_| Code::BadSize)?;
        if r == 0 {
            break;
        }
        h.update(&buf[..r]);
        n += r as u64;
    }
    if n != rel.size {
        return Err(Code::BadSize);
    }
    if hex::encode(h.finalize()) != rel.sha256 {
        return Err(Code::BadChecksum);
    }
    if rel.require_artifact_signature {
        let sig = artifact_sig.ok_or(Code::BadArtifactSignature)?;
        let bytes = fs::read(file).map_err(|_| Code::BadArtifactSignature)?;
        verify_artifact_signature(anchors, &rel.product, rel.channel, &bytes, sig)?;
    }
    Ok(AuthorizedInstall { path: file.to_owned(), version: rel.version.clone(), sha256: rel.sha256.clone(), size: rel.size })
}

pub fn load_revoked(path: &Path) -> BTreeSet<String> {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_revoked(path: &Path, set: &BTreeSet<String>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(set).unwrap_or_default())?;
    fs::rename(tmp, path)
}

pub struct Config<'a> {
    pub anchors: &'a Anchors,
    pub channel: Channel,
    pub kind: Kind,
    pub installed: &'a Version,
    pub host_version: Option<&'a Version>,
    /// Must be on the approved origin under `/downloads/`; the signature lives at `<manifest_url>.sig`.
    pub manifest_url: &'a str,
    pub staging: &'a Path,
    /// JSON array of revoked versions persisted across checks (union of every verified manifest; never shrinks).
    pub revoked_store: &'a Path,
    pub require_artifact_signature: bool,
}

#[derive(Debug)]
pub enum GateError {
    /// No production trust anchor compiled in: updates are off by design.
    Disabled,
    Rejected(Code),
    Io(std::io::Error),
}
impl From<Code> for GateError {
    fn from(c: Code) -> Self {
        GateError::Rejected(c)
    }
}
impl From<std::io::Error> for GateError {
    fn from(e: std::io::Error) -> Self {
        GateError::Io(e)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    Installed(Version),
}

pub fn check_and_install(cfg: &Config<'_>, transport: &dyn Transport, installer: &dyn Installer) -> Result<Outcome, GateError> {
    if cfg.anchors.is_empty() {
        return Err(GateError::Disabled);
    }
    check_artifact_url(cfg.manifest_url)?;
    let mut known = load_revoked(cfg.revoked_store);
    let (manifest, chain) = transport.get_small(cfg.manifest_url, MAX_SMALL_BYTES)?;
    check_redirects(&chain.iter().map(String::as_str).collect::<Vec<_>>())?;
    let sig_url = format!("{}.sig", cfg.manifest_url);
    let (sig, chain) = transport.get_small(&sig_url, MAX_SMALL_BYTES)?;
    check_redirects(&chain.iter().map(String::as_str).collect::<Vec<_>>())?;
    let sig = String::from_utf8(sig).map_err(|_| Code::BadSignature)?;

    let base = approved_base();
    let policy = Policy {
        product: "flodesk",
        channel: cfg.channel,
        arch: Some("win-x64"),
        installed: cfg.installed,
        host_version: cfg.host_version,
        manifest_url: cfg.manifest_url,
        artifact_name: "",
        artifact_base_url: &base,
        max_size: MAX_ARTIFACT_BYTES,
        downgrade: None,
        require_artifact_signature: cfg.require_artifact_signature,
    };
    let kind = cfg.kind;
    let rel = verify_manifest_select(cfg.anchors, &policy, &known, &manifest, &sig, &|v, names| require_unambiguous(names, kind, v))?;
    known.extend(rel.revoked_versions.iter().cloned());
    save_revoked(cfg.revoked_store, &known)?;
    if &rel.version == cfg.installed {
        return Ok(Outcome::UpToDate);
    }

    fs::create_dir_all(cfg.staging)?;
    let dest = cfg.staging.join(&rel.artifact_name);
    let result = (|| -> Result<AuthorizedInstall, GateError> {
        let chain = transport.download(&rel.artifact_url, &dest)?;
        check_redirects(&chain.iter().map(String::as_str).collect::<Vec<_>>())?;
        let art_sig = if rel.require_artifact_signature {
            let (b, chain) = transport.get_small(&format!("{}.sig", rel.artifact_url), MAX_SMALL_BYTES)?;
            check_redirects(&chain.iter().map(String::as_str).collect::<Vec<_>>())?;
            Some(String::from_utf8(b).map_err(|_| Code::BadArtifactSignature)?)
        } else {
            None
        };
        Ok(authorize(cfg.anchors, &rel, &dest, art_sig.as_deref())?)
    })();
    match result {
        Ok(auth) => {
            installer.install(&auth)?;
            Ok(Outcome::Installed(auth.version.clone()))
        }
        Err(e) => {
            let _ = fs::remove_file(&dest);
            Err(e)
        }
    }
}
