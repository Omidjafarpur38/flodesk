//! Download-side policy that is not in the signed manifest (the manifest carries file names only):
//! the approved HTTPS origin, the `/downloads/` path and the redirect rules.
use crate::contract::{Code, MAX_REDIRECTS};
use url::Url;

pub const APPROVED_ORIGIN: &str = "https://poshakerp.top";
pub const APPROVED_PATH: &str = "/downloads/";

pub fn approved_base() -> String {
    format!("{APPROVED_ORIGIN}{APPROVED_PATH}")
}

/// Same-origin path form the website metadata uses (`/downloads/<file>`).
pub fn site_path(file_name: &str) -> String {
    format!("{APPROVED_PATH}{file_name}")
}

fn in_scope(u: &Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")) == APPROVED_ORIGIN
        && u.port().is_none()
        && u.path().starts_with(APPROVED_PATH)
        && !u.path().split('/').any(|s| s == ".." || s == ".")
}

/// The artifact URL must be on the approved origin under `/downloads/`.
pub fn check_artifact_url(url: &str) -> Result<(), Code> {
    Url::parse(url).ok().filter(in_scope).map(|_| ()).ok_or(Code::TlsRequired)
}

/// Every hop of a redirect chain (origin first) must stay on the approved origin and path.
pub fn check_redirects(chain: &[&str]) -> Result<(), Code> {
    if chain.len() > MAX_REDIRECTS + 1 {
        return Err(Code::TlsRequired);
    }
    chain.iter().try_for_each(|h| check_artifact_url(h))
}
