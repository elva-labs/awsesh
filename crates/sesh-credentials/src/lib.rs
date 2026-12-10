//! AWS credentials file editing and Sesh credential tracking. All paths are
//! supplied by the caller; this crate does no credential retrieval.
//!
//! Writers using this crate coordinate through persistent sidecar locks. File
//! replacements are atomic, with private backups staged for rollback and
//! discarded on success. A transaction spanning several files is not atomic across a
//! process crash or against writers that do not honor these locks.

mod credentials;
mod filesystem;
mod state;
mod store;

pub use credentials::{Credentials, NamedProfile, RoleCredentials};
pub use state::{
    ActiveCredential, CredentialActivation, CredentialIdentity, CredentialState,
    CurrentCredentialSelection, LastSetCredential, Selection, TrackedCredential,
};
pub use store::{
    AccessSetCredential, CredentialStore, ProfileBinding, Renewal, SetCredentialOptions,
    SetCredentialResult,
};

use std::{io, path::PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("Invalid storage JSON at {path} (line {}, column {})", .source.line(), .source.column())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("Expected a regular file or directory at {0}")]
    UnsafePath(PathBuf),
    #[error("could not restore files after a failed commit: {operation}; rollback: {failures:?}")]
    Rollback {
        #[source]
        operation: Box<Error>,
        failures: Vec<Error>,
    },
}

pub type Result<T> = std::result::Result<T, Error>;
