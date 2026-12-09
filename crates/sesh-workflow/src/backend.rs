use crate::{RoleCredentials, Session};
use anyhow::Result;
use futures::future::BoxFuture;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use sesh_sso::{SsoLoginInfo, TokenResult};
use sesh_storage::Account;

/// SSO operations supplied by an SDK host. Workflow validation and state remain in Rust.
pub trait SsoBackend: Send + Sync {
    fn list_accounts<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Account>>>;
    fn list_roles<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
        account: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>>>;
    fn role_credentials<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
        account: &'a str,
        role: &'a str,
    ) -> BoxFuture<'a, Result<RoleCredentials>>;
    fn start_login<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<SsoLoginInfo>>;
    fn poll_login<'a>(
        &'a self,
        session: &'a Session,
        info: &'a SsoLoginInfo,
    ) -> BoxFuture<'a, Result<Option<TokenResult>>>;
    fn dashboard_url(&self, session: &Session) -> Result<String>;
    fn account_url(&self, session: &Session, account: &str, role: &str) -> Result<String>;
}

/// Data operations supplied by an SDK host. Calls may run while workflow state is locked.
pub trait DataBackend: Send + Sync {
    fn request(&self, operation: &str, arguments: Value) -> Result<Value>;
}

impl crate::Workflow {
    pub(crate) fn data<T: DeserializeOwned>(
        &self,
        operation: &str,
        arguments: impl Serialize,
        native: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        match &self.data_backend {
            Some(backend) => Ok(serde_json::from_value(
                backend.request(operation, serde_json::to_value(arguments)?)?,
            )?),
            None => native(),
        }
    }

    pub(crate) fn session_record(&self, name: &str) -> Result<Option<Session>> {
        self.data("sessions.get", (name,), || {
            Ok(self.storage.session(name)?)
        })
    }

    pub(crate) fn token(&self, url: &str) -> Result<Option<sesh_storage::TokenCache>> {
        self.data("tokens.get", (url,), || Ok(self.storage.get_token(url)?))
    }

    pub(crate) fn account_cache(&self, name: &str) -> Result<Option<sesh_storage::AccountCache>> {
        self.data("accounts.get", (name,), || {
            Ok(self.storage.account_cache(name)?)
        })
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct BackendFailure {
    pub id: u64,
    pub name: String,
    pub message: String,
}

impl std::fmt::Display for BackendFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BackendFailure {}
