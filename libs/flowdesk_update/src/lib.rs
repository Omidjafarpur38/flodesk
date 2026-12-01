//! FlowDesk update trust, staging and rollback logic. Platform-neutral and network-free:
//! HTTP, the installer and the health probe are injected via traits.
pub mod contract;
pub mod download;
pub mod error;
pub mod gate;
pub mod select;
pub mod updater;

pub use semver::Version;
