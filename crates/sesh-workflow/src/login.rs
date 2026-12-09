use crate::{Session, Workflow};
use anyhow::{Result, anyhow, bail, ensure};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sesh_sso::{Error, SsoLoginInfo};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use tokio::{sync::Mutex, time::sleep};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LoginPrompt {
    pub url: String,
    pub code: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LoginStatus {
    pub complete: bool,
}

struct PendingLogin {
    session: Session,
    info: OnceLock<SsoLoginInfo>,
    poll: Mutex<()>,
    cancelled: CancellationToken,
}

#[derive(Default)]
pub(crate) struct Logins(HashMap<String, Arc<PendingLogin>>);

impl Logins {
    pub(crate) fn remove(&mut self, name: &str) {
        if let Some(pending) = self.0.remove(name) {
            pending.cancelled.cancel();
        }
    }

    pub(crate) fn rename(&mut self, from: &str, to: &str) {
        if let Some(pending) = self.0.remove(from) {
            self.remove(to);
            self.0.insert(to.to_owned(), pending);
        }
    }

    fn name(&self, login: &Arc<PendingLogin>) -> Option<String> {
        self.0
            .iter()
            .find_map(|(name, pending)| Arc::ptr_eq(pending, login).then(|| name.clone()))
    }
}

impl Workflow {
    pub async fn start_login(&self, name: &str) -> Result<LoginPrompt> {
        let login = {
            let mut logins = self.mutation();
            let session = self.session(name)?;
            let login = Arc::new(PendingLogin {
                session,
                info: OnceLock::new(),
                poll: Mutex::new(()),
                cancelled: CancellationToken::new(),
            });
            logins.remove(name);
            logins.0.insert(name.to_owned(), login.clone());
            login
        };
        let result = tokio::select! {
            biased;
            _ = login.cancelled.cancelled() => bail!("Start a new SSO login"),
            result = async {
                match &self.sso_backend {
                    Some(backend) => backend.start_login(&login.session).await,
                    None => Ok(self.client(&login.session)?.start_sso_login(&login.session.start_url).await?),
                }
            } => result,
        };
        let mut logins = self.mutation();
        let current = logins.name(&login).ok_or_else(start_new_login)?;
        let info = match result {
            Ok(info) => info,
            Err(error) => {
                logins.remove(&current);
                return Err(error);
            }
        };
        self.login_session(&current, &login)?;
        let prompt = LoginPrompt {
            url: if info.verification_uri_complete.is_empty() {
                info.verification_uri.clone()
            } else {
                info.verification_uri_complete.clone()
            },
            code: info.user_code.clone(),
        };
        login.info.get_or_init(|| info);
        Ok(prompt)
    }

    pub async fn poll_login(&self, name: &str) -> Result<LoginStatus> {
        let login = {
            let logins = self.mutation();
            self.session(name)?;
            logins.0.get(name).cloned().ok_or_else(start_new_login)?
        };
        let _poll = login.poll.lock().await;
        let info = login.info.get().ok_or_else(start_new_login)?;
        self.check_login(&login, info)?;
        let result = tokio::select! {
            biased;
            _ = login.cancelled.cancelled() => bail!("Start a new SSO login"),
            result = async {
                sleep(info.poll_interval()).await;
                self.check_login(&login, info)?;
                Ok::<_, anyhow::Error>(match &self.sso_backend {
                    Some(backend) => backend.poll_login(&login.session, info).await,
                    None => self.client(&login.session)?.poll_for_token(info).await.map_err(anyhow::Error::from),
                })
            } => result?,
        };
        let mut logins = self.mutation();
        let current = logins.name(&login).ok_or_else(start_new_login)?;
        let session = self.login_session(&current, &login)?;
        match result {
            Ok(Some(token)) => {
                self.data(
                    "tokens.save",
                    (&session.start_url, &token.token, token.expires_at),
                    || {
                        self.storage.save_token(
                            &session.start_url,
                            &token.token,
                            token.expires_at,
                        )?;
                        Ok(())
                    },
                )?;
                logins.remove(&current);
                Ok(LoginStatus { complete: true })
            }
            Ok(None) => Ok(LoginStatus { complete: false }),
            Err(error)
                if matches!(
                    error.downcast_ref::<Error>(),
                    Some(Error::DeviceCodeExpired)
                ) =>
            {
                logins.remove(&current);
                Err(Error::DeviceCodeExpired.into())
            }
            Err(error) => Err(error),
        }
    }

    pub fn cancel_login(&self, name: &str) {
        self.mutation().remove(name);
    }

    /// Returns the plain verification URL and expiration for an active login prompt.
    pub fn login_prompt_metadata(&self, name: &str) -> Option<(String, chrono::DateTime<Utc>)> {
        let logins = self.mutation();
        let info = logins.0.get(name)?.info.get()?;
        Some((info.verification_uri.clone(), info.expires_at))
    }

    fn check_login(&self, login: &Arc<PendingLogin>, info: &SsoLoginInfo) -> Result<()> {
        let mut logins = self.mutation();
        let current = logins.name(login).ok_or_else(start_new_login)?;
        self.login_session(&current, login)?;
        if info.expires_at <= Utc::now() {
            logins.remove(&current);
            bail!("SSO authorization expired; sign in again");
        }
        Ok(())
    }

    fn login_session(&self, name: &str, login: &PendingLogin) -> Result<Session> {
        let session = self.session(name)?;
        ensure!(
            session.start_url == login.session.start_url
                && session.sso_region == login.session.sso_region,
            "SSO session changed during sign-in"
        );
        Ok(session)
    }
}

fn start_new_login() -> anyhow::Error {
    anyhow!("Start a new SSO login")
}
