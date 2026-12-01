//! Explicit installer/portable selection. The packer exe is one binary whose behaviour depends on its
//! file name (`*install.exe` auto-installs, anything else runs portable), so the kind is never inferred
//! from a name: the caller states it, the expected name is computed, and anything ambiguous is rejected.
use crate::contract::Code;
use semver::Version;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Installer,
    Portable,
}

pub fn expected_name(kind: Kind, version: &Version) -> String {
    let suffix = match kind {
        Kind::Installer => "install",
        Kind::Portable => "portable",
    };
    format!("flowdesk-{version}-win-x64-{suffix}.exe")
}

fn auto_installs(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("install.exe")
}

/// Exactly one manifest entry may match; any other entry that would behave as an installer
/// (or any other `*install.exe`) when an installer is requested, or that would install when a portable
/// build is requested, makes the choice ambiguous.
pub fn require_unambiguous(names: &[String], kind: Kind, version: &Version) -> Result<String, Code> {
    let want = expected_name(kind, version);
    if names.iter().filter(|n| **n == want).count() != 1 {
        return Err(Code::MissingArtifact);
    }
    let others_install = names.iter().any(|n| *n != want && auto_installs(n));
    match kind {
        Kind::Installer if others_install => Err(Code::BadManifest),
        Kind::Portable if auto_installs(&want) => Err(Code::BadManifest),
        _ => Ok(want),
    }
}
