use crate::{
    ActiveCredential, ProfileBinding, RoleCredentials, Session, Snapshot, TokenCache, Workflow,
    validation,
};
use anyhow::{Result, anyhow, ensure};
use chrono::Utc;
use futures::future::try_join_all;
use sesh_credentials::{
    AccessSetCredential, CredentialIdentity, Error as CredentialError, SetCredentialOptions,
};
use sesh_profiles::validate_unique_profile_accounts;

/// The metadata and secrets committed together by one shell role activation.
pub struct ShellRoleActivation {
    pub profile_name: String,
    pub session_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub region: String,
    pub credentials: RoleCredentials,
}

impl Workflow {
    pub async fn assume_role(&self, name: &str, account_id: &str, role: &str) -> Result<Snapshot> {
        self.activate_role(name, account_id, role).await?;
        self.snapshot(Some(name), false)
    }

    /// Activate a role and return the exact credentials for shell export.
    pub async fn assume_role_for_shell(
        &self,
        name: &str,
        account_id: &str,
        role: &str,
    ) -> Result<ShellRoleActivation> {
        self.activate_role(name, account_id, role).await
    }

    async fn activate_role(
        &self,
        name: &str,
        account_id: &str,
        role: &str,
    ) -> Result<ShellRoleActivation> {
        let prepared = self.prepare_role(name, account_id, role, false).await?;
        let credentials = self
            .role_credentials(&prepared.session, &prepared.token, account_id, role)
            .await?;
        let _mutation = self.mutation();
        let committed = self.credentials.set_credential(
            SetCredentialOptions {
                credentials: credentials.clone(),
                session_name: name.to_owned(),
                account_id: account_id.to_owned(),
                account_name: prepared.account_name.clone(),
                role_name: role.to_owned(),
                region: Some(prepared.region.clone()),
                profile_name: None,
            },
            true,
            || {
                self.verify_sign_in(&prepared.session, &prepared.scope, "role assumption")
                    .map_err(activation_conflict)
            },
        )?;
        Ok(ShellRoleActivation {
            profile_name: committed.profile_name,
            session_name: prepared.session.name,
            account_id: account_id.to_owned(),
            account_name: prepared.account_name,
            role_name: role.to_owned(),
            region: prepared.region,
            credentials,
        })
    }

    pub async fn renew_credential(
        &self,
        name: &str,
        account_id: &str,
        role: &str,
        profile: &str,
    ) -> Result<Snapshot> {
        let session = self.session(name)?;
        let token = self.authorization(&session)?;
        let scope = token.role_scope(&session);
        let renewal = self.credentials.prepare_renewal(CredentialIdentity {
            profile_name: profile,
            session_name: name,
            account_id,
            role_name: role,
        })?;
        let credentials = self
            .role_credentials(&session, &token, account_id, role)
            .await?;
        {
            let _mutation = self.mutation();
            self.credentials
                .renew_credential(renewal, &credentials, || {
                    self.verify_sign_in(&session, &scope, "credential renewal")
                        .map_err(activation_conflict)
                })?;
        }
        self.snapshot(Some(name), false)
    }

    /// Activate all named profiles in the saved set as a single credential update.
    pub async fn assume_access_set(&self, name: &str) -> Result<Vec<ActiveCredential>> {
        let group = self
            .groups
            .get(name)?
            .ok_or_else(|| anyhow!("Access set not found: {name}"))?;
        ensure!(
            !group.profiles.is_empty(),
            "Add a profile before assuming access set {name}"
        );
        validate_unique_profile_accounts(&group.profiles, &[])?;
        let directory = self
            .credentials
            .check_access_set_profiles(&group.profiles)?;

        let prepared = try_join_all(group.profiles.iter().map(|profile| async {
            let prepared = self
                .prepare_role(
                    &profile.session_name,
                    &profile.account_id,
                    &profile.role_name,
                    true,
                )
                .await
                .map_err(|error| member_failure(profile, error))?;
            validation::region(&prepared.region).map_err(|error| member_failure(profile, error))?;
            Ok::<_, anyhow::Error>(prepared)
        }))
        .await?;

        let credentials = try_join_all(group.profiles.iter().zip(&prepared).map(
            |(profile, prepared)| async {
                let credentials = self
                    .role_credentials(
                        &prepared.session,
                        &prepared.token,
                        &profile.account_id,
                        &profile.role_name,
                    )
                    .await
                    .map_err(|error| member_failure(profile, error))?;
                ensure!(
                    credentials.expiration > Utc::now(),
                    "{}: SSO returned invalid or expired credentials",
                    member_context(profile)
                );
                Ok(AccessSetCredential {
                    binding: profile.clone(),
                    credentials,
                    account_name: prepared.account_name.clone(),
                    region: Some(prepared.region.clone()),
                })
            },
        ))
        .await?;

        let _changes = self.access_set_changes.lock().await;
        let _mutation = self.mutation();
        let validate = || -> Result<()> {
            ensure!(
                self.groups
                    .get(name)?
                    .is_some_and(|current| current.profiles == group.profiles),
                "Access set {name} changed during activation; try again"
            );
            for (profile, prepared) in group.profiles.iter().zip(&prepared) {
                self.verify_sign_in(&prepared.session, &prepared.scope, "access set activation")
                    .map_err(|error| member_failure(profile, error))?;
            }
            Ok(())
        };
        Ok(self
            .credentials
            .write_access_set_credentials(name, &directory, &credentials, || {
                validate().map_err(activation_conflict)
            })?)
    }

    pub fn clear_credential(
        &self,
        account_id: &str,
        role: &str,
        profile: &str,
        name: Option<&str>,
    ) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            self.credentials
                .clear_active_credential(account_id, role, profile)?;
        }
        self.snapshot(name, false)
    }

    pub fn clear_all_credentials(&self, name: Option<&str>) -> Result<Snapshot> {
        {
            let _mutation = self.mutation();
            if let Some(name) = name.filter(|name| !name.is_empty()) {
                self.session(name)?;
            }
            self.credentials.clear_all_credentials(true)?;
        }
        self.snapshot(name, false)
    }

    pub fn sign_out(&self, name: &str) -> Result<Snapshot> {
        {
            let mut logins = self.mutation();
            let session = self.session(name)?;
            logins.remove(name);
            self.storage.remove_token(&session.start_url)?;
            self.credentials.clear_session_credentials(name, true)?;
        }
        self.snapshot(Some(name), false)
    }

    async fn role_credentials(
        &self,
        session: &Session,
        token: &TokenCache,
        account_id: &str,
        role: &str,
    ) -> Result<RoleCredentials> {
        let result = self
            .client(session)?
            .get_role_credentials(&token.token, account_id, role)
            .await;
        let credentials = match result {
            Err(sesh_sso::Error::Service { code, .. }) if code == "UnauthorizedException" => {
                return Err(anyhow!(
                    "SSO login rejected; sign in to this SSO session again"
                ));
            }
            result => result?,
        };
        let values = [
            &credentials.access_key_id,
            &credentials.secret_access_key,
            &credentials.session_token,
        ];
        ensure!(
            values
                .iter()
                .all(|value| !value.is_empty() && !value.contains(['\r', '\n'])),
            "SSO returned invalid credentials"
        );
        Ok(RoleCredentials {
            access_key_id: credentials.access_key_id,
            secret_access_key: credentials.secret_access_key,
            session_token: credentials.session_token,
            expiration: credentials.expiration,
        })
    }
}

fn activation_conflict(error: anyhow::Error) -> CredentialError {
    CredentialError::Conflict(format!("{error:#}"))
}

fn member_failure(profile: &ProfileBinding, error: anyhow::Error) -> anyhow::Error {
    anyhow!("{}: {error:#}", member_context(profile))
}

fn member_context(profile: &ProfileBinding) -> String {
    format!(
        "Profile {} (SSO session {}, account {}, role {})",
        profile.alias, profile.session_name, profile.account_id, profile.role_name
    )
}
