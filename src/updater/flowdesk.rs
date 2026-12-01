//! FlowDesk update path (feature `flowdesk`): `flow-release/1` manifest verification, approved-origin
//! download, then the existing hardened Windows installer launch. Replaces the upstream RustDesk update
//! check when enabled; with no trust anchor or manifest URL compiled in, it does nothing.
use crate::hbbs_http::create_http_client_with_url_strict;
use flowdesk_update::{
    contract::{Anchors, Channel},
    gate::{check_and_install, AuthorizedInstall, Config, GateError, Installer, Outcome, Transport, MAX_ARTIFACT_BYTES},
    select::Kind,
    Version,
};
use hbb_common::{config, log, ResultType};
use std::{
    io::{Error, ErrorKind, Read},
    path::Path,
    time::Duration,
};

fn io_err(e: impl ToString) -> Error {
    Error::new(ErrorKind::Other, e.to_string())
}

struct Http;

impl Transport for Http {
    fn get_small(&self, url: &str, max: u64) -> std::io::Result<(Vec<u8>, Vec<String>)> {
        let client = create_http_client_with_url_strict(url).map_err(io_err)?;
        let resp = client.get(url).timeout(Duration::from_secs(30)).send().map_err(io_err)?;
        if !resp.status().is_success() {
            return Err(io_err(format!("HTTP {}", resp.status())));
        }
        let chain = vec![url.to_owned(), resp.url().to_string()];
        let mut body = Vec::new();
        resp.take(max.saturating_add(1)).read_to_end(&mut body)?;
        if body.len() as u64 > max {
            return Err(io_err("response too large"));
        }
        Ok((body, chain))
    }

    fn download(&self, url: &str, dest: &Path) -> std::io::Result<Vec<String>> {
        let client = create_http_client_with_url_strict(url).map_err(io_err)?;
        let resp = client.get(url).send().map_err(io_err)?;
        if !resp.status().is_success() {
            return Err(io_err(format!("HTTP {}", resp.status())));
        }
        let chain = vec![url.to_owned(), resp.url().to_string()];
        let mut out = std::fs::File::create(dest)?;
        let copied = std::io::copy(&mut resp.take(MAX_ARTIFACT_BYTES.saturating_add(1)), &mut out)?;
        if copied > MAX_ARTIFACT_BYTES {
            drop(out);
            let _ = std::fs::remove_file(dest);
            return Err(io_err("download too large"));
        }
        Ok(chain)
    }
}

/// Hands an authorized file to the existing installer path (`update_new_version` re-verifies the SHA-256
/// on a locked copy and launches `--update` in the user's session).
struct WindowsInstaller;

impl Installer for WindowsInstaller {
    fn install(&self, authorized: &AuthorizedInstall) -> std::io::Result<()> {
        #[cfg(target_os = "windows")]
        {
            let path = authorized.path().to_path_buf();
            super::update_new_version(false, &authorized.version().to_string(), &path, authorized.sha256());
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = authorized;
            Err(io_err("FlowDesk updates are only supported on Windows"))
        }
    }
}

fn channel() -> Channel {
    if option_env!("FLODESK_UPDATE_CHANNEL") == Some("beta") {
        Channel::Beta
    } else {
        Channel::Stable
    }
}

pub(super) fn check_update(manually: bool) -> ResultType<()> {
    if !(manually || config::Config::get_bool_option(base::config::keys::OPTION_ALLOW_AUTO_UPDATE)) {
        return Ok(());
    }
    let Some(manifest_url) = option_env!("FLODESK_UPDATE_MANIFEST_URL") else {
        log::debug!("FlowDesk updates are off: no manifest URL compiled in.");
        return Ok(());
    };
    let anchors = Anchors::compiled();
    let installed = Version::parse(crate::VERSION)?;
    let staging = std::env::temp_dir().join("flowdesk-update");
    let revoked_store = config::Config::path("flowdesk-revoked.json");
    let cfg = Config {
        anchors: &anchors,
        channel: channel(),
        kind: Kind::Installer,
        installed: &installed,
        host_version: None,
        manifest_url,
        staging: &staging,
        revoked_store: &revoked_store,
        require_artifact_signature: true,
    };
    match check_and_install(&cfg, &Http, &WindowsInstaller) {
        Ok(Outcome::UpToDate) => log::debug!("FlowDesk is up to date."),
        Ok(Outcome::Installed(v)) => log::info!("FlowDesk update {} handed to the installer.", v),
        Err(GateError::Disabled) => log::debug!("FlowDesk updates are off: no trust anchor compiled in."),
        Err(GateError::Rejected(code)) => log::warn!("FlowDesk update rejected: {}", code),
        Err(GateError::Io(e)) => log::warn!("FlowDesk update check failed: {}", e),
    }
    Ok(())
}
