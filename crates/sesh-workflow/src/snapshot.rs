use crate::{ActiveCredential, Session, Snapshot, Workflow};
use anyhow::Result;
use sesh_core::snapshot::{
    AccountView, AccountViewInput, CachedAccount, Credential, Session as SnapshotSession,
};
use sesh_credentials::{CurrentCredentialSelection, LastSetCredential};
use sesh_storage::{AccountLayout, StringMap};

impl Workflow {
    pub(super) fn backend_snapshot(
        &self,
        name: Option<&str>,
        include_cached_sessions: bool,
    ) -> Result<Snapshot> {
        let sessions: Vec<Session> = self.data("sessions.list", (), || unreachable!())?;
        let sessions = sessions
            .into_iter()
            .map(|session| {
                let authenticated = self.token(&session.start_url)?.is_some();
                Ok((session, authenticated))
            })
            .collect::<Result<Vec<_>>>()?;
        let selected = name
            .filter(|name| !name.is_empty())
            .map(|name| self.session(name))
            .transpose()?;
        let credentials: Vec<ActiveCredential> =
            self.data("activeCredentials.list", (), || unreachable!())?;
        let selection = self.data("currentSelection.get", (), || unreachable!())?;
        let previous = match &selection {
            Some(CurrentCredentialSelection::Single { credential }) => Some(credential),
            _ => None,
        };
        let active = selected
            .as_ref()
            .map(|session| self.backend_account_view(session, &credentials, previous))
            .transpose()?
            .unwrap_or_default();
        let account_views = include_cached_sessions.then(|| {
            sessions
                .iter()
                .filter_map(|(session, authenticated)| {
                    let view = self
                        .backend_account_view(session, &credentials, previous)
                        .ok()?;
                    (view.cached || !authenticated).then(|| (session.name.clone(), view))
                })
                .collect()
        });
        Ok(Snapshot {
            sessions: sessions
                .into_iter()
                .map(|(session, authenticated)| SnapshotSession {
                    name: session.name,
                    start_url: session.start_url,
                    sso_region: session.sso_region,
                    default_region: session.default_region,
                    is_china: session.is_china,
                    authenticated,
                })
                .collect(),
            session: selected.map(|session| session.name),
            accounts: active.accounts,
            accounts_cached: active.cached,
            collapsed_groups: active.collapsed_groups,
            credentials: credentials
                .into_iter()
                .map(|credential| Credential {
                    profile_name: credential.profile_name,
                    account_id: credential.account_id,
                    account_name: credential.account_name,
                    role_name: credential.role_name,
                    session_name: credential.session_name,
                    expiration: credential.expiration,
                    is_default: credential.is_default,
                    region: credential.region,
                })
                .collect(),
            last_selected: self.data("lastSelected.get", (), || unreachable!())?,
            last_session: self.data("lastSession.get", (), || unreachable!())?,
            last_account: active.last_account,
            account_views,
            access_sets: None,
            access_sets_error: None,
        })
    }

    fn backend_account_view(
        &self,
        session: &Session,
        credentials: &[ActiveCredential],
        previous: Option<&LastSetCredential>,
    ) -> Result<AccountView> {
        let name = &session.name;
        let layout: AccountLayout = self.data("accountLayout.get", (name,), || unreachable!())?;
        let accounts = self.cached_accounts(session)?.map(|cache| {
            cache
                .accounts
                .into_iter()
                .map(|account| CachedAccount {
                    account_id: account.account_id,
                    name: account.name,
                    roles: account.roles,
                    roles_loaded: account.roles_loaded,
                })
                .collect()
        });
        Ok(AccountViewInput {
            default_region: session.default_region.clone(),
            accounts,
            preferred_roles: self.data("preferredRoles.getAll", (name,), || unreachable!())?,
            regions: self.data("preferredRegions.getAll", (name,), || unreachable!())?,
            last_profiles: self.data("lastProfiles.getAll", (name,), || unreachable!())?,
            profile_names: self.data("profileNames.getAll", (name,), || unreachable!())?,
            pinned: layout.pinned,
            groups: layout.groups,
            collapsed_groups: layout.collapsed,
            last_account: self.data("lastAccountPerSession.get", (name,), || unreachable!())?,
            previous_profile: previous
                .filter(|previous| previous.session_name == *name)
                .map(|previous| (previous.account_id.clone(), previous.profile_name.clone())),
            active_profiles: credentials
                .iter()
                .filter(|credential| credential.session_name == *name)
                .map(|credential| {
                    (
                        credential.account_id.clone(),
                        credential.profile_name.clone(),
                    )
                })
                .collect::<StringMap>(),
        }
        .project())
    }
}
