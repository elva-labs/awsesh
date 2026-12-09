//! Access-set storage and scoped AWS profiles, with caller-provided SSO access.

mod bindings;
mod groups;
mod sets;

pub use bindings::{
    ProfileBinding, read_profile_bindings, validate_profile_bindings,
    validate_unique_profile_accounts,
};
pub use groups::{ProfileGroup, ProfileGroups};
pub use sets::{
    CredentialProcessOutput, EnvironmentOptions, ProcessEnvironment, ProfileSessionAccess,
    ProfileSets, ResolvedProfile, RoleCredentials, SsoSession, SsoToken,
};

use std::io;

use thiserror::Error;

/// Errors from the caller's session, token, and role credential provider.
#[derive(Debug, Error)]
pub enum AccessError {
    /// Map an SSO UnauthorizedException to this variant to provide sign-in guidance.
    #[error("SSO login rejected")]
    Unauthorized,
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("At least one profile is required")]
    ProfilesRequired,
    #[error("A profile requires an alias, SSO session name, account ID and role name")]
    InvalidBinding,
    #[error(
        "Profile aliases may use letters, digits, hyphens and underscores (up to 128 characters)"
    )]
    InvalidAlias,
    #[error("Reserved profile alias: {0}")]
    ReservedAlias(String),
    #[error("Profile {0} requires an SSO session name")]
    SessionNameRequired(String),
    #[error("Profile {0} requires a 12-digit AWS account ID")]
    InvalidAccount(String),
    #[error("Profile {0} requires a valid IAM role name")]
    InvalidRole(String),
    #[error("Duplicate profile alias: {0}")]
    DuplicateAlias(String),
    #[error("Duplicate AWS account ID {account_id} in profiles {aliases}")]
    DuplicateAccount { account_id: String, aliases: String },
    #[error(
        "Access set names may use lowercase letters, digits, hyphens and underscores (up to 128 characters)"
    )]
    InvalidGroupName,
    #[error("Invalid access set file: {0}")]
    InvalidGroupFile(String),
    #[error("Access set {0} changed in another client. Cancel and refresh before trying again.")]
    GroupChanged(String),
    #[error("An access set named {0} already exists")]
    GroupExists(String),
    #[error("Expected the original access set name")]
    OriginalNameMismatch,
    #[error(
        "Could not complete rename. Both {original} and {replacement} may exist; refresh the list."
    )]
    RenameRollback {
        original: String,
        replacement: String,
    },
    #[error("SSO session {session:?} not found for profile {alias}")]
    SessionNotFound { session: String, alias: String },
    #[error("Invalid default region for SSO session {0:?}")]
    InvalidRegion(String),
    #[error(
        "No valid SSO login for profile {alias}. Run awsesh auth for SSO session {session:?} and try again."
    )]
    LoginRequired { alias: String, session: String },
    #[error(
        "SSO login rejected for profile {alias}. Run awsesh auth for SSO session {session:?} and try again."
    )]
    LoginRejected { alias: String, session: String },
    #[error("SSO returned invalid or expired credentials for profile {0}")]
    InvalidCredentials(String),
    #[error("A credential process command is required")]
    CommandRequired,
    #[error("The credential process command contains an unsupported character")]
    InvalidCommand,
    #[error("Invalid base64url credential process binding")]
    InvalidBindingEncoding(#[source] base64::DecodeError),
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}
