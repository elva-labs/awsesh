use crate::{
    activation::resolve_region,
    platform,
    resolve::{AccountQuery, ResolveFailure, resolve_account},
};
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use sesh_sso::AwsClient;
use sesh_storage::Storage;
use std::{collections::BTreeMap, ffi::OsString};

const INHERITED_AWS_VARIABLES: &[&str] = &[
    "AWS_PROFILE",
    "AWS_DEFAULT_PROFILE",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_SESSION_EXPIRATION",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_ARN",
    "AWS_ROLE_SESSION_NAME",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_CREDENTIAL_FILE",
    "AWS_CONFIG_FILE",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AWS_SDK_LOAD_CONFIG",
    "AWS_EC2_METADATA_DISABLED",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "AWS_ACCOUNT_ID",
    "AWSESH_ACCOUNT_ID",
    "AWSESH_ACCOUNT_NAME",
    "AWSESH_ROLE_NAME",
    "AWSESH_SESSION_NAME",
    "BOTO_CONFIG",
];

#[derive(Clone, Debug)]
pub struct ScopedCredentialsRequest<'a> {
    pub account_id: &'a str,
    pub role: Option<&'a str>,
    pub region: Option<&'a str>,
    pub start_url: Option<&'a str>,
    pub sso_region: Option<&'a str>,
    pub session_name: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub struct ScopedCredentials {
    pub session_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: DateTime<Utc>,
}

#[derive(Debug)]
pub enum ScopedCredentialsFailure {
    Resolve(ResolveFailure),
    RoleRequired {
        account_id: String,
        account_name: String,
        available_roles: Vec<String>,
    },
    RoleNotFound {
        account_name: String,
        role: String,
        available_roles: Vec<String>,
    },
}

impl ScopedCredentialsFailure {
    pub fn report(&self) -> i32 {
        match self {
            Self::Resolve(failure) => failure.report(true),
            Self::RoleRequired {
                account_id,
                account_name,
                available_roles,
            } => {
                let status = platform::failure(&format!(
                    "No role specified for account '{}' ({}).",
                    platform::display(account_name),
                    platform::display(account_id)
                ));
                if !available_roles.is_empty() {
                    let list = available_roles
                        .iter()
                        .map(|role| platform::display(role))
                        .collect::<Vec<_>>()
                        .join(", ");
                    eprintln!("Available roles: {list}");
                }
                eprintln!("Pass --role <role-name> to select a role.");
                status
            }
            Self::RoleNotFound {
                account_name,
                role,
                available_roles,
            } => {
                let status = platform::failure(&format!(
                    "Role '{}' not found for account '{}'.",
                    platform::display(role),
                    platform::display(account_name)
                ));
                if !available_roles.is_empty() {
                    let list = available_roles
                        .iter()
                        .map(|item| platform::display(item))
                        .collect::<Vec<_>>()
                        .join(", ");
                    eprintln!("Available roles: {list}");
                }
                status
            }
        }
    }
}

/// Resolve and fetch short-lived role credentials without mutating `~/.aws/credentials`
/// or `awsesh whoami` state.
pub async fn fetch_scoped_credentials(
    storage: &Storage,
    request: &ScopedCredentialsRequest<'_>,
) -> Result<std::result::Result<ScopedCredentials, ScopedCredentialsFailure>> {
    let resolved = match resolve_account(
        storage,
        &AccountQuery {
            account_id: request.account_id,
            start_url: request.start_url,
            sso_region: request.sso_region,
            session_name: request.session_name,
        },
    )
    .await?
    {
        Ok(resolved) => resolved,
        Err(failure) => return Ok(Err(ScopedCredentialsFailure::Resolve(failure))),
    };

    let client = AwsClient::new(&resolved.session.sso_region)?;
    let role_name = if let Some(role) = request.role.map(str::trim).filter(|role| !role.is_empty())
    {
        role.to_owned()
    } else if let Some(preferred) = storage
        .preferred_role(&resolved.session.name, &resolved.account.account_id)?
        .map(|role| role.trim().to_owned())
        .filter(|role| !role.is_empty())
    {
        preferred
    } else {
        let mut roles = client
            .list_account_roles(&resolved.token.token, &resolved.account.account_id)
            .await?;
        if roles.len() == 1 {
            roles.remove(0)
        } else {
            return Ok(Err(ScopedCredentialsFailure::RoleRequired {
                account_id: resolved.account.account_id,
                account_name: resolved.account.name,
                available_roles: roles,
            }));
        }
    };

    let response = match client
        .get_role_credentials(
            &resolved.token.token,
            &resolved.account.account_id,
            &role_name,
        )
        .await
    {
        Ok(response) => response,
        Err(sesh_sso::Error::Service {
            status: 403 | 404, ..
        }) => {
            let available_roles = client
                .list_account_roles(&resolved.token.token, &resolved.account.account_id)
                .await
                .unwrap_or_default();
            if !available_roles.is_empty() && !available_roles.contains(&role_name) {
                return Ok(Err(ScopedCredentialsFailure::RoleNotFound {
                    account_name: resolved.account.name,
                    role: role_name,
                    available_roles,
                }));
            }
            return Err(anyhow::anyhow!(
                "Access denied for role '{}' in account '{}' ({}).",
                platform::display(&role_name),
                platform::display(&resolved.account.name),
                platform::display(&resolved.account.account_id)
            ));
        }
        Err(sesh_sso::Error::Service { status: 401, .. }) => {
            return Ok(Err(ScopedCredentialsFailure::Resolve(
                ResolveFailure::NotAuthenticated {
                    session_name: resolved.session.name,
                },
            )));
        }
        Err(error) => return Err(error.into()),
    };

    let region = resolve_region(
        storage,
        &resolved.session,
        &resolved.account.account_id,
        request.region,
    )?;

    Ok(Ok(ScopedCredentials {
        session_name: resolved.session.name,
        account_id: resolved.account.account_id,
        account_name: resolved.account.name,
        role_name,
        region,
        access_key_id: response.access_key_id,
        secret_access_key: response.secret_access_key,
        session_token: response.session_token,
        expiration: response.expiration,
    }))
}

fn is_stripped_aws_variable(name: &std::ffi::OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    INHERITED_AWS_VARIABLES
        .iter()
        .any(|candidate| text.eq_ignore_ascii_case(candidate))
}

/// Build an isolated child process environment from `base`, stripping inherited
/// AWS credential/config selectors and injecting the scoped credentials.
pub fn build_scoped_environment(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    credentials: &ScopedCredentials,
) -> BTreeMap<OsString, OsString> {
    let mut env = BTreeMap::new();
    for (key, value) in base {
        if !is_stripped_aws_variable(&key) {
            env.insert(key, value);
        }
    }

    let expiration = credentials
        .expiration
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    for (name, value) in [
        ("AWS_ACCESS_KEY_ID", credentials.access_key_id.as_str()),
        (
            "AWS_SECRET_ACCESS_KEY",
            credentials.secret_access_key.as_str(),
        ),
        ("AWS_SESSION_TOKEN", credentials.session_token.as_str()),
        ("AWS_SESSION_EXPIRATION", expiration.as_str()),
        ("AWS_REGION", credentials.region.as_str()),
        ("AWS_DEFAULT_REGION", credentials.region.as_str()),
        ("AWS_ACCOUNT_ID", credentials.account_id.as_str()),
        ("AWSESH_ACCOUNT_ID", credentials.account_id.as_str()),
        ("AWSESH_ACCOUNT_NAME", credentials.account_name.as_str()),
        ("AWSESH_ROLE_NAME", credentials.role_name.as_str()),
        ("AWSESH_SESSION_NAME", credentials.session_name.as_str()),
    ] {
        env.insert(OsString::from(name), OsString::from(value));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn build_scoped_environment_strips_inherited_aws_vars_and_injects_scoped_creds() {
        let base = vec![
            (OsString::from("PATH"), OsString::from("/usr/bin")),
            (OsString::from("AWS_PROFILE"), OsString::from("stale-prod")),
            (
                OsString::from("AWS_CONFIG_FILE"),
                OsString::from("/tmp/stale-config"),
            ),
            (
                OsString::from("AWS_SHARED_CREDENTIALS_FILE"),
                OsString::from("/tmp/stale-creds"),
            ),
            (
                OsString::from("AWS_ENDPOINT_URL"),
                OsString::from("http://127.0.0.1:4566"),
            ),
            (OsString::from("BOTO_CONFIG"), OsString::from("/tmp/boto")),
        ];
        let creds = ScopedCredentials {
            session_name: "work".into(),
            account_id: "123456789012".into(),
            account_name: "Dev".into(),
            role_name: "AWSAdministratorAccess".into(),
            region: "eu-north-1".into(),
            access_key_id: "ASIAEXAMPLE".into(),
            secret_access_key: "secret".into(),
            session_token: "token".into(),
            expiration: Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap(),
        };

        let env = build_scoped_environment(base, &creds);

        assert_eq!(
            env.get(&OsString::from("PATH")),
            Some(&OsString::from("/usr/bin"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_ENDPOINT_URL")),
            Some(&OsString::from("http://127.0.0.1:4566"))
        );
        assert!(!env.contains_key(&OsString::from("AWS_PROFILE")));
        assert!(!env.contains_key(&OsString::from("AWS_CONFIG_FILE")));
        assert!(!env.contains_key(&OsString::from("AWS_SHARED_CREDENTIALS_FILE")));
        assert!(!env.contains_key(&OsString::from("BOTO_CONFIG")));

        assert_eq!(
            env.get(&OsString::from("AWS_ACCESS_KEY_ID")),
            Some(&OsString::from("ASIAEXAMPLE"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_SECRET_ACCESS_KEY")),
            Some(&OsString::from("secret"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_SESSION_TOKEN")),
            Some(&OsString::from("token"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_REGION")),
            Some(&OsString::from("eu-north-1"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_DEFAULT_REGION")),
            Some(&OsString::from("eu-north-1"))
        );
        assert_eq!(
            env.get(&OsString::from("AWS_ACCOUNT_ID")),
            Some(&OsString::from("123456789012"))
        );
        assert_eq!(
            env.get(&OsString::from("AWSESH_ROLE_NAME")),
            Some(&OsString::from("AWSAdministratorAccess"))
        );
    }
}
