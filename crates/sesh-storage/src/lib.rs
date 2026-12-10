//! Mutable persistence for Sesh. Pass the application's config and data roots
//! explicitly; this crate does not resolve a home directory or open AWS files.
//!
//! The JSON paths and wire types are shared with `packages/core`. Reads do not
//! take locks or create files. Writers use exclusive locks and atomic file
//! replacement. Multi-file changes roll back on I/O errors while locked, but
//! are not crash-atomic and may be observed in progress by readers. Older
//! writers that do not take these locks must not mutate the same roots concurrently.

mod filesystem;
mod json_directory;
mod preferences;
mod sessions;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

pub use json_directory::JsonDirectory;
pub use preferences::{AccountLayout, AccountPreference, AccountProfileNames, LastSelected};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("Invalid storage JSON at {path} (line {}, column {})", .source.line(), .source.column())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("Expected a regular storage file or directory at {0}")]
    UnsafePath(PathBuf),
    #[error("Session name is required")]
    EmptySessionName,
    #[error("SSO session not found: {0}")]
    SessionNotFound(String),
    #[error("A session with this name already exists: {0}")]
    SessionExists(String),
    #[error("Session name does not match the storage record at {0}")]
    SessionNameMismatch(PathBuf),
    #[error("Token URL does not match the storage record at {0}")]
    TokenUrlMismatch(PathBuf),
    #[error("SSO session changed during refresh")]
    SignInChanged,
    #[error("Account cache no longer exists")]
    AccountCacheMissing,
    #[error("Account cache changed during update")]
    AccountCacheChanged,
    #[error("Account layout changed during update")]
    AccountLayoutChanged,
    #[error("Storage mutation failed ({operation}); rollback also failed: {restoration:?}")]
    Rollback {
        operation: Box<Error>,
        restoration: Vec<Error>,
    },
}

#[derive(Clone, Debug)]
pub struct Storage {
    sessions: PathBuf,
    data: PathBuf,
    tolerant_reads: bool,
}

impl Storage {
    /// Roots correspond to `configDir` and `dataDir` in the TypeScript SDK.
    pub fn new(config_dir: impl AsRef<Path>, data_dir: impl AsRef<Path>) -> Self {
        Self {
            sessions: config_dir.as_ref().join("sessions"),
            data: data_dir.as_ref().join("storage"),
            tolerant_reads: false,
        }
    }

    /// Open a standalone session directory without requiring application roots.
    pub fn from_sessions_directory(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        Self {
            sessions: directory.clone(),
            data: directory,
            tolerant_reads: false,
        }
    }

    /// Treat malformed or unreadable cache and preference records as absent.
    /// Session records and unsafe filesystem paths still return an error.
    pub fn with_tolerant_reads(mut self) -> Self {
        self.tolerant_reads = true;
        self
    }

    fn lock_for_mutation(&self) -> Result<filesystem::LockedStorage<'_>> {
        filesystem::LockedStorage::acquire(self)
    }

    pub fn token(&self, start_url: &str) -> Result<Option<TokenCache>> {
        self.get_token(start_url)
    }

    pub fn get_token(&self, start_url: &str) -> Result<Option<TokenCache>> {
        Ok(self
            .get_token_with_expired(start_url)?
            .filter(|token| token.is_valid_at(SystemTime::now().into())))
    }

    pub fn get_token_with_expired(&self, start_url: &str) -> Result<Option<TokenCache>> {
        self.read_token(start_url)
    }

    /// Each successful sign-in gets a fresh identifier, even if AWS reuses a token.
    pub fn save_token(
        &self,
        start_url: &str,
        token: impl Into<String>,
        expires_at: DateTime<Utc>,
    ) -> Result<TokenCache> {
        let value = TokenCache {
            token: token.into(),
            expires_at: DateTime::from_timestamp_millis(expires_at.timestamp_millis())
                .unwrap_or(expires_at),
            start_url: start_url.to_owned(),
            sign_in_id: Some(Uuid::new_v4().to_string()),
        };
        let locked = self.lock_for_mutation()?;
        locked.write(&self.token_path(start_url), &value)?;
        Ok(value)
    }

    pub fn remove_token(&self, start_url: &str) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        locked.remove(&self.token_path(start_url))
    }

    fn token_path(&self, start_url: &str) -> PathBuf {
        self.data_path("token")
            .join(format!("{}.json", &digest(start_url)[..16]))
    }

    fn read_token(&self, start_url: &str) -> Result<Option<TokenCache>> {
        let path = self.token_path(start_url);
        let token: Option<TokenCache> = self.read_optional_record(&path)?;
        if token
            .as_ref()
            .is_some_and(|value| value.start_url != start_url)
        {
            return Err(Error::TokenUrlMismatch(path));
        }
        Ok(token)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub name: String,
    pub start_url: String,
    pub sso_region: String,
    pub default_region: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_china: Option<bool>,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCache {
    pub token: String,
    #[serde(serialize_with = "serialize_timestamp")]
    pub expires_at: DateTime<Utc>,
    pub start_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_id: Option<String>,
}

impl TokenCache {
    pub fn is_valid_at(&self, time: DateTime<Utc>) -> bool {
        self.expires_at > time
    }

    /// Role results belong to a portal, region, and sign-in. Older token files
    /// without `signInId` use the token and its ISO expiration as the identity.
    pub fn role_scope(&self, session: &Session) -> String {
        let identity = match &self.sign_in_id {
            Some(id) => serde_json::json!(id),
            None => serde_json::json!([self.token, timestamp(self.expires_at)]),
        };
        digest(&serde_json::json!([session.start_url, session.sso_region, identity]).to_string())
    }
}

impl std::fmt::Debug for TokenCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TokenCache")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCache {
    pub accounts: Vec<Account>,
    /// Milliseconds since the Unix epoch, matching `Date.now()`.
    pub last_updated: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role_scope: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: String,
    pub name: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub roles_loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

pub type StringMap = BTreeMap<String, String>;
type BySession<T> = BTreeMap<String, T>;

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn serialize_timestamp<S: Serializer>(
    value: &DateTime<Utc>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&timestamp(*value))
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
