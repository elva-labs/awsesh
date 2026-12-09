use crate::{Account, AccountCache, Session, Snapshot, TokenCache, Workflow, validation};
use anyhow::{Result, anyhow, bail, ensure};
use chrono::Utc;
use futures::{
    FutureExt,
    future::{BoxFuture, WeakShared},
};
use std::{collections::HashMap, sync::Arc};
use tokio_util::sync::CancellationToken;

type RefreshResult = std::result::Result<AccountCache, Arc<anyhow::Error>>;
type Refresh = BoxFuture<'static, RefreshResult>;
pub(crate) type AccountRefreshes = HashMap<(String, String), WeakShared<Refresh>>;

fn scoped_cache(mut cache: AccountCache, scope: Option<&str>) -> AccountCache {
    if scope.is_none() || cache.role_scope.as_deref() != scope {
        for account in &mut cache.accounts {
            account.roles.clear();
            account.roles_loaded = false;
        }
    }
    cache
}

fn find_account(cache: Option<AccountCache>, id: &str) -> Option<Account> {
    cache?
        .accounts
        .into_iter()
        .find(|item| item.account_id == id)
}

fn account_not_found() -> anyhow::Error {
    anyhow!("Account not found; refresh the account list")
}

pub(crate) struct PreparedRole {
    pub(crate) session: Session,
    pub(crate) token: TokenCache,
    pub(crate) scope: String,
    pub(crate) account_name: String,
    pub(crate) region: String,
}

impl Workflow {
    pub fn cached_accounts(&self, session: &Session) -> Result<Option<AccountCache>> {
        let Some(cache) = self.storage.account_cache(&session.name)? else {
            return Ok(None);
        };
        let scope = self
            .storage
            .get_token(&session.start_url)?
            .map(|token| token.role_scope(session));
        Ok(Some(scoped_cache(cache, scope.as_deref())))
    }

    pub(crate) fn account(&self, session: &Session, account_id: &str) -> Result<Account> {
        find_account(self.cached_accounts(session)?, account_id).ok_or_else(account_not_found)
    }

    pub async fn refresh_accounts(&self, name: &str) -> Result<AccountCache> {
        let session = self.session(name)?;
        let token = self.authorization(&session)?;
        let scope = token.role_scope(&session);
        let key = (name.to_owned(), scope.clone());
        let pending = {
            let mut pending = self
                .account_refreshes
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            pending.retain(|_, refresh| refresh.upgrade().is_some());
            if let Some(refresh) = pending.get(&key).and_then(WeakShared::upgrade) {
                refresh
            } else {
                let workflow = self.clone();
                let refresh = async move {
                    workflow
                        .fetch_accounts(session, token, scope)
                        .await
                        .map_err(Arc::new)
                }
                .boxed()
                .shared();
                if let Some(weak) = refresh.downgrade() {
                    pending.insert(key, weak);
                }
                refresh
            }
        };
        pending.await.map_err(|error| anyhow!(error))
    }

    async fn fetch_accounts(
        &self,
        session: Session,
        token: TokenCache,
        scope: String,
    ) -> Result<AccountCache> {
        let mut accounts: Vec<_> = self
            .client(&session)?
            .list_accounts(&token.token)
            .await?
            .into_iter()
            .map(|account| Account {
                account_id: account.account_id,
                name: account.name,
                roles: account.roles,
                roles_loaded: account.roles_loaded,
                region: account.region,
            })
            .collect();
        let _mutation = self.mutation();
        self.storage
            .update_account_cache_for_sign_in(&session, &scope, |cache| {
                if let Some(cache) =
                    cache.filter(|cache| cache.role_scope.as_deref() == Some(&scope))
                {
                    let mut previous: HashMap<_, _> = cache
                        .accounts
                        .into_iter()
                        .filter(|item| item.roles_loaded)
                        .map(|item| (item.account_id, item.roles))
                        .collect();
                    for account in &mut accounts {
                        if let Some(roles) = previous.remove(&account.account_id) {
                            account.roles = roles;
                            account.roles_loaded = true;
                        }
                    }
                }
                Ok(AccountCache {
                    accounts,
                    last_updated: Utc::now().timestamp_millis(),
                    role_scope: Some(scope.clone()),
                })
            })
    }

    pub async fn fetch_roles(
        &self,
        session: &Session,
        account_id: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<String>> {
        let token = self.authorization(session)?;
        self.fetch_authorized_roles(session, &token, account_id, cancel)
            .await
    }

    async fn fetch_authorized_roles(
        &self,
        session: &Session,
        token: &TokenCache,
        account_id: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<String>> {
        let scope = token.role_scope(session);
        let client = self.client(session)?;
        let request = client.list_account_roles(&token.token, account_id);
        let roles = if let Some(cancel) = cancel {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => bail!("Role refresh cancelled"),
                result = request => result?,
            }
        } else {
            request.await?
        };
        let _mutation = self.mutation();
        self.storage
            .update_account_cache_for_sign_in(session, &scope, |cache| {
                ensure!(
                    !cancel.is_some_and(CancellationToken::is_cancelled),
                    "Role refresh cancelled"
                );
                let cache = cache.ok_or_else(|| anyhow!("Account cache no longer exists"))?;
                let mut cache = scoped_cache(cache, Some(&scope));
                cache.role_scope = Some(scope.clone());
                for item in &mut cache.accounts {
                    if item.account_id == account_id {
                        item.roles.clone_from(&roles);
                        item.roles_loaded = true;
                    }
                }
                Ok(cache)
            })?;
        Ok(roles)
    }

    pub async fn load_roles(
        &self,
        name: &str,
        account_id: &str,
        refresh: bool,
    ) -> Result<Snapshot> {
        let session = self.session(name)?;
        let account = self.account(&session, account_id)?;
        if refresh || !account.roles_loaded {
            self.fetch_roles(&session, account_id, None).await?;
        }
        self.snapshot(Some(name), false)
    }

    pub fn prefer_role(&self, name: &str, account_id: &str, role: &str) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            let account = self.account(&self.session(name)?, account_id)?;
            validate_role(&account, role)?;
            self.storage.set_preferred_role(name, account_id, role)?;
        }
        self.snapshot(Some(name), false)
    }

    pub fn set_region(&self, name: &str, account_id: &str, region: &str) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            self.account(&self.session(name)?, account_id)?;
            validation::region(region)?;
            self.storage
                .set_preferred_region(name, account_id, region)?;
        }
        self.snapshot(Some(name), false)
    }

    pub fn set_profile(
        &self,
        name: &str,
        account_id: &str,
        role: &str,
        profile: &str,
    ) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            let account = self.account(&self.session(name)?, account_id)?;
            validate_role(&account, role)?;
            validation::profile(profile)?;
            self.storage.set_profile_name(
                name,
                &account.name,
                role,
                Some(profile).filter(|profile| !profile.is_empty()),
            )?;
        }
        self.snapshot(Some(name), false)
    }

    pub fn console_url(
        &self,
        name: &str,
        account_id: Option<&str>,
        role: Option<&str>,
    ) -> Result<String> {
        let session = self.session(name)?;
        let client = self.client(&session)?;
        let Some(account_id) = account_id.filter(|id| !id.is_empty()) else {
            return Ok(client.get_dashboard_url(&session.start_url));
        };
        let account = self.account(&session, account_id)?;
        let role = role
            .filter(|role| !role.is_empty() && account.roles.iter().any(|item| item == role))
            .ok_or_else(|| anyhow!("Select an available role first"))?;
        Ok(client.get_account_url(account_id, &session.start_url, role))
    }

    pub(crate) async fn prepare_role(
        &self,
        name: &str,
        account_id: &str,
        role: &str,
        refresh_missing: bool,
    ) -> Result<PreparedRole> {
        let session = self.session(name)?;
        let token = self.authorization(&session)?;
        let scope = token.role_scope(&session);
        let cache = self
            .storage
            .account_cache(name)?
            .map(|cache| scoped_cache(cache, Some(&scope)));
        let mut selected = find_account(cache, account_id);
        if selected.is_none() && refresh_missing {
            let cache = self.refresh_accounts(name).await?;
            self.verify_sign_in(&session, &scope, "role preparation")?;
            selected = find_account(Some(scoped_cache(cache, Some(&scope))), account_id);
        }
        let mut selected = selected.ok_or_else(account_not_found)?;
        if refresh_missing && (!selected.roles_loaded || validate_role(&selected, role).is_err()) {
            selected.roles = self
                .fetch_authorized_roles(&session, &token, account_id, None)
                .await?;
        }
        validate_role(&selected, role)?;
        let region = self
            .storage
            .preferred_region(name, account_id)?
            .unwrap_or_else(|| session.default_region.clone());
        Ok(PreparedRole {
            session,
            token,
            scope,
            account_name: selected.name,
            region,
        })
    }
}

fn validate_role(account: &Account, role: &str) -> Result<()> {
    ensure!(
        account.roles.iter().any(|item| item == role),
        "Role is not available for this account"
    );
    Ok(())
}
