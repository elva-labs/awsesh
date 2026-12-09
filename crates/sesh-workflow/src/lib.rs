//! Presentation-independent Sesh operations. The caller supplies application
//! directories and the AWS directory policy. Desktop snapshots contain only
//! metadata; shell activation returns the credentials for that operation.

mod access_sets;
mod accounts;
mod credentials;
mod layout;
mod login;
mod validation;

use accounts::AccountRefreshes;
use anyhow::{Result, anyhow};
pub use credentials::ShellRoleActivation;
use login::Logins;
pub use login::{LoginPrompt, LoginStatus};
pub use sesh_core::{
    Snapshot, SnapshotPaths,
    snapshot::{AccessProfile, AccessSet},
};
use sesh_credentials::CredentialStore;
pub use sesh_credentials::{ActiveCredential, RoleCredentials};
pub use sesh_profiles::ProfileBinding;
use sesh_profiles::ProfileGroups;
use sesh_sso::{AwsClient, Endpoints};
pub use sesh_storage::{Account, AccountCache, AccountLayout, Session};
use sesh_storage::{Storage, TokenCache};
use std::{
    collections::{HashMap, hash_map::Entry},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

pub use layout::Layout;

/// Persistent workflow state. Clones share pending sign-ins and account refreshes.
#[derive(Clone)]
pub struct Workflow {
    paths: SnapshotPaths,
    storage: Storage,
    credentials: CredentialStore,
    groups: Arc<ProfileGroups>,
    access_set_changes: Arc<tokio::sync::Mutex<()>>,
    clients: Arc<Mutex<HashMap<String, AwsClient>>>,
    endpoints: Option<Endpoints>,
    logins: Arc<Mutex<Logins>>,
    account_refreshes: Arc<Mutex<AccountRefreshes>>,
}

impl Workflow {
    pub fn new(paths: SnapshotPaths, aws_dir: PathBuf) -> Self {
        Self::with_aws_directory(paths, move || Ok(aws_dir.clone()))
    }

    /// Resolve the AWS directory at operation time so a workspace switch takes
    /// effect without replacing the workflow or its pending sign-ins.
    pub fn with_aws_directory(
        paths: SnapshotPaths,
        resolve: impl Fn() -> sesh_credentials::Result<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        Self {
            storage: Storage::new(paths.config_dir.clone(), paths.data_dir.clone()),
            credentials: CredentialStore::new(paths.data_dir.join("storage"), resolve),
            groups: Arc::new(ProfileGroups::new(paths.config_dir.join("profile-groups"))),
            access_set_changes: Arc::default(),
            clients: Arc::default(),
            endpoints: None,
            paths,
            logins: Arc::default(),
            account_refreshes: Arc::default(),
        }
    }

    /// Use explicit SSO endpoint overrides instead of the process environment.
    pub fn with_sso_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = Some(endpoints);
        self.clients = Arc::default();
        self
    }

    /// Use a call-specific AWS directory policy while sharing login and refresh state.
    pub fn with_credential_directory(
        &self,
        resolve: impl Fn() -> sesh_credentials::Result<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        let mut workflow = self.clone();
        workflow.credentials = CredentialStore::new(self.paths.data_dir.join("storage"), resolve);
        workflow
    }

    pub fn snapshot(&self, name: Option<&str>, include_cached_sessions: bool) -> Result<Snapshot> {
        let mut snapshot = self
            .paths
            .workflow_snapshot(name)
            .map_err(anyhow::Error::msg)?;
        if include_cached_sessions {
            snapshot.account_views = self
                .paths
                .desktop_startup()
                .map_err(anyhow::Error::msg)?
                .account_views;
        }
        Ok(snapshot)
    }

    pub fn desktop_startup(&self) -> Result<Snapshot> {
        self.paths.desktop_startup().map_err(anyhow::Error::msg)
    }

    pub fn select_cached_session(&self, name: &str) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            self.session(name)?;
            self.storage.set_last_session(name)?;
        }
        self.snapshot(Some(name), false)
    }

    pub async fn select_session(&self, name: &str, refresh: bool) -> Result<Snapshot> {
        if refresh || self.storage.account_cache(name)?.is_none() {
            self.refresh_accounts(name).await?;
        }
        self.select_cached_session(name)
    }

    pub fn save_session(
        &self,
        value: &Session,
        creating: bool,
        original_name: Option<&str>,
    ) -> Result<Snapshot> {
        validation::start_url(&value.start_url)?;
        validation::region(&value.sso_region)?;
        validation::region(&value.default_region)?;
        {
            let mut logins = self.mutation();
            if creating {
                self.storage.create_session(value)?;
            } else {
                self.storage.save_session(value, original_name)?;
                if let Some(original) = original_name.filter(|original| *original != value.name) {
                    logins.rename(original, &value.name);
                }
            }
        }
        self.snapshot(None, false)
    }

    pub fn remove_session(&self, name: &str) -> Result<Snapshot> {
        {
            let mut logins = self.mutation();
            self.session(name)?;
            self.storage.remove_session(name)?;
            logins.remove(name);
        }
        self.snapshot(None, false)
    }

    /// Return the expiry used in session lists, including expired sign-ins, without exposing the token.
    pub fn session_expiration(
        &self,
        start_url: &str,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
        Ok(self
            .storage
            .get_token_with_expired(start_url)?
            .map(|record| record.expires_at))
    }

    fn mutation(&self) -> MutexGuard<'_, Logins> {
        self.logins
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn session(&self, name: &str) -> Result<Session> {
        self.storage
            .session(name)?
            .ok_or_else(|| anyhow!("SSO session not found: {name}"))
    }

    fn authorization(&self, session: &Session) -> Result<TokenCache> {
        self.storage
            .get_token(&session.start_url)?
            .ok_or_else(|| anyhow!("Sign in to this SSO session first"))
    }

    fn verify_sign_in(&self, session: &Session, scope: &str, operation: &str) -> Result<()> {
        if let Some(current) = self.storage.session(&session.name)?
            && let Some(token) = self.storage.get_token(&current.start_url)?
            && token.role_scope(&current) == scope
        {
            return Ok(());
        }
        anyhow::bail!("SSO session changed during {operation}")
    }

    fn client(&self, session: &Session) -> Result<AwsClient> {
        let mut clients = self
            .clients
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match clients.entry(session.sso_region.clone()) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => {
                let client = match &self.endpoints {
                    Some(endpoints) => {
                        AwsClient::with_endpoint_overrides(&session.sso_region, endpoints)?
                    }
                    None => AwsClient::new(&session.sso_region)?,
                };
                Ok(entry.insert(client).clone())
            }
        }
    }
}
