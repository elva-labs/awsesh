use crate::{Context, RoleEnvironment, identity, platform, progress, select::select};
use anyhow::Result;
use chrono::SecondsFormat;
use clap::Args;
use serde::Serialize;
use sesh_credentials::{RoleCredentials, SetCredentialOptions, SetCredentialResult};
use sesh_sso::{Account, AwsClient};
use sesh_storage::{Session, TokenCache};
use std::io;

#[derive(Args, Default)]
pub struct Options {
    /// Open the AWS console in the browser instead of setting credentials.
    #[arg(short, long, overrides_with = "no_browser")]
    browser: bool,
    /// Cancel an earlier --browser flag.
    #[arg(long, overrides_with = "browser")]
    no_browser: bool,
    /// AWS region to use.
    #[arg(short, long)]
    region: Option<String>,
    /// Custom AWS CLI profile name.
    #[arg(short, long)]
    profile: Option<String>,
}

pub async fn direct(
    context: &Context,
    session_name: String,
    account_name: String,
    role: Option<String>,
    options: Options,
    eval: bool,
) -> Result<i32> {
    let info = |message: &str| {
        if eval {
            eprintln!("{message}");
        } else {
            platform::info(message);
        }
    };
    let Some(session) = context.storage.session(&session_name)? else {
        let status = platform::failure(&format!(
            "SSO session '{}' not found.",
            platform::display(&session_name)
        ));
        info("Run 'awsesh auth --list' to see available sessions.");
        return Ok(status);
    };
    let Some(token) = context.storage.get_token(&session.start_url)? else {
        let name = platform::display(&session_name);
        let status = platform::failure(&format!("No valid token found for '{name}'."));
        info(&format!("Run 'awsesh auth {name}' to authenticate first."));
        return Ok(status);
    };
    let client = AwsClient::new(&session.sso_region)?;
    let accounts = client.list_accounts(&token.token).await?;
    let Some(account) = find_account(&accounts, &account_name) else {
        let status = platform::failure(&format!(
            "Account '{}' not found.",
            platform::display(&account_name)
        ));
        info(&format!(
            "Available accounts: {}",
            accounts
                .iter()
                .map(|account| platform::display(&account.name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        return Ok(status);
    };
    let role = match role.filter(|role| !role.is_empty()) {
        Some(role) => Some(role),
        None => {
            let last = context.storage.last_selected()?;
            if last.session.as_deref() == Some(&session_name)
                && last.account.as_deref() == Some(&account_name)
            {
                last.role.filter(|role| !role.is_empty())
            } else {
                None
            }
        }
    };
    let Some(role) = role else {
        let status = platform::failure("No role specified and no previously selected role found.");
        info(&format!(
            "Usage: awsesh {} {} <role-name>",
            platform::display(&session_name),
            platform::display(&account_name)
        ));
        return Ok(status);
    };
    let roles = client
        .list_account_roles(&token.token, &account.account_id)
        .await?;
    if !roles.contains(&role) {
        let status = role_not_found(&account_name, &role, &roles, eval);
        return Ok(status);
    }

    if options.browser {
        let url = client.get_account_url(&account.account_id, &session.start_url, &role);
        identity::open_console(&url, eval);
        return Ok(0);
    }
    let region = resolve_region(
        &context.storage,
        &session,
        &account.account_id,
        options.region.as_deref(),
    )?;
    let activation = Activation {
        session,
        account,
        role,
        region,
        profile: options.profile,
    };
    let (result, credentials) = activation.write(context, &client, &token).await?;
    if eval {
        activation.print_eval(&result, &credentials)?;
    } else {
        platform::success("Credentials configured successfully!");
        platform::info(&format!(
            "Profile: {}",
            platform::display(&result.profile_name)
        ));
        platform::info(&format!(
            "Region: {}",
            platform::display(&activation.region)
        ));
        platform::info(&format!(
            "Account: {} ({})",
            platform::display(&account_name),
            platform::display(&account.account_id)
        ));
        platform::info(&format!("Role: {}", platform::display(&activation.role)));
        println!();
        platform::info("Usage: aws sts get-caller-identity");
    }
    Ok(0)
}

pub struct SetRequest {
    pub session: Option<String>,
    pub account: Option<String>,
    pub role: Option<String>,
    pub options: Options,
    pub eval: bool,
    pub json: bool,
}

pub async fn set(context: &Context, request: SetRequest) -> Result<i32> {
    let quiet = request.eval || request.json;
    let sessions = context.storage.sessions()?;
    if sessions.is_empty() {
        let status = platform::failure("No SSO sessions configured.");
        hint("Run 'awsesh' to create a new session.", quiet);
        return Ok(status);
    }
    let session_name = request.session.filter(|name| !name.is_empty());
    let account_name = request.account.filter(|name| !name.is_empty());
    let (explicit_session, explicit_account) = (session_name.is_some(), account_name.is_some());
    let session = if let Some(name) = session_name {
        let Some(session) = context.storage.session(&name)? else {
            let status = platform::failure(&format!(
                "SSO session '{}' not found.",
                platform::display(&name)
            ));
            hint("Run 'awsesh sessions' to see available sessions.", quiet);
            return Ok(status);
        };
        session
    } else {
        let mut sessions = sessions;
        if sessions.len() == 1 {
            sessions.remove(0)
        } else {
            let last = context.storage.last_session()?;
            sessions.sort_by(|left, right| {
                (Some(&left.name) != last.as_ref())
                    .cmp(&(Some(&right.name) != last.as_ref()))
                    .then_with(|| platform::display_collation().compare(&left.name, &right.name))
            });
            let selected = select(
                "SSO session",
                &sessions,
                |session| (&session.name, Some(&session.start_url)),
                quiet,
            )?;
            let Some(session) = selected else {
                return Ok(0);
            };
            session.clone()
        }
    };
    context.storage.set_last_session(&session.name)?;
    let Some(token) =
        crate::authenticate(&context.workflow, &context.storage, &session, quiet).await?
    else {
        return Ok(0);
    };
    let client = AwsClient::new(&session.sso_region)?;
    let mut accounts = client.list_accounts(&token.token).await?;
    if accounts.is_empty() {
        return Ok(platform::failure("No accounts found for this session."));
    }
    let account = if let Some(name) = account_name {
        let Some(account) = find_account(&accounts, &name) else {
            let status = platform::failure(&format!(
                "Account '{}' not found.",
                platform::display(&name)
            ));
            hint("Run 'awsesh accounts' to see available accounts.", quiet);
            return Ok(status);
        };
        account
    } else {
        let last = context.storage.last_account(&session.name)?;
        accounts.sort_by(|left, right| {
            (Some(&left.account_id) != last.as_ref())
                .cmp(&(Some(&right.account_id) != last.as_ref()))
                .then_with(|| platform::display_collation().compare(&left.name, &right.name))
        });
        let selected = select(
            "account",
            &accounts,
            |account| (&account.name, Some(&account.account_id)),
            quiet,
        )?;
        let Some(account) = selected else {
            return Ok(0);
        };
        account
    };
    context
        .storage
        .set_last_account(&session.name, &account.account_id)?;

    let mut roles = client
        .list_account_roles(&token.token, &account.account_id)
        .await?;
    if roles.is_empty() {
        return Ok(platform::failure(&format!(
            "No roles found for account '{}'.",
            platform::display(&account.name)
        )));
    }
    let role = if let Some(role) = request.role.filter(|role| !role.is_empty()) {
        let lowercase = role.to_lowercase();
        let selected = roles
            .iter()
            .find(|candidate| **candidate == role)
            .or_else(|| {
                roles
                    .iter()
                    .find(|candidate| candidate.to_lowercase() == lowercase)
            });
        let Some(selected) = selected else {
            return Ok(role_not_found(&account.name, &role, &roles, quiet));
        };
        selected.clone()
    } else if roles.len() == 1 {
        roles.remove(0)
    } else {
        let preferred = context
            .storage
            .preferred_role(&session.name, &account.account_id)?
            .filter(|role| roles.contains(role));
        if let Some(role) = preferred
            .as_ref()
            .filter(|_| explicit_session && explicit_account)
        {
            role.clone()
        } else {
            roles.sort_by(|left, right| {
                (Some(left) != preferred.as_ref())
                    .cmp(&(Some(right) != preferred.as_ref()))
                    .then_with(|| platform::display_collation().compare(left, right))
            });
            let Some(role) = select("role", &roles, |role| (role, None), quiet)? else {
                return Ok(0);
            };
            role.clone()
        }
    };
    context
        .storage
        .set_preferred_role(&session.name, &account.account_id, &role)?;

    if request.options.browser {
        let url = client.get_account_url(&account.account_id, &session.start_url, &role);
        if platform::open_browser(&url) {
            platform::guided_message("32", "◆", "Opened AWS console in browser", quiet);
        } else {
            platform::guided_message(
                "34",
                "●",
                "Could not open a browser — open this URL manually:",
                quiet,
            );
            hint(&format!("  {}", platform::display(&url)), quiet);
        }
        return Ok(0);
    }
    let region = resolve_region(
        &context.storage,
        &session,
        &account.account_id,
        request.options.region.as_deref(),
    )?;
    let activation = Activation {
        session,
        account,
        role,
        region,
        profile: request.options.profile,
    };
    let Some((result, credentials)) = progress::run(
        quiet,
        "Getting credentials",
        "Credentials set",
        activation.write(context, &client, &token),
    )
    .await?
    else {
        return Ok(0);
    };
    if request.eval {
        activation.print_eval(&result, &credentials)?;
    } else if request.json {
        platform::json(&SetOutput {
            profile: &result.profile_name,
            region: &activation.region,
            account_id: &account.account_id,
            account_name: &account.name,
            role_name: &activation.role,
            session_name: &activation.session.name,
            expiration: result
                .expiration
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        })?;
    } else {
        platform::key_value("Profile", &platform::display(&result.profile_name), 2);
        platform::key_value("Region", &platform::display(&activation.region), 2);
        platform::key_value(
            "Account",
            &format!(
                "{} ({})",
                platform::display(&account.name),
                platform::display(&account.account_id)
            ),
            2,
        );
        platform::key_value("Role", &platform::display(&activation.role), 2);
        platform::key_value("Expires", &platform::local_date(result.expiration), 2);
    }
    Ok(0)
}

pub(crate) fn resolve_region(
    storage: &sesh_storage::Storage,
    session: &Session,
    account_id: &str,
    explicit: Option<&str>,
) -> Result<String> {
    if let Some(region) = explicit.map(str::trim).filter(|region| !region.is_empty()) {
        return Ok(region.to_owned());
    }
    if let Some(region) = storage
        .preferred_region(&session.name, account_id)?
        .map(|region| region.trim().to_owned())
        .filter(|region| !region.is_empty())
    {
        return Ok(region);
    }
    let default_region = session.default_region.trim();
    if !default_region.is_empty() {
        return Ok(default_region.to_owned());
    }
    Ok(session.sso_region.trim().to_owned())
}

fn find_account<'a>(accounts: &'a [Account], name: &str) -> Option<&'a Account> {
    let name = name.to_lowercase();
    accounts
        .iter()
        .find(|account| account.name.to_lowercase() == name)
}

fn hint(message: &str, quiet: bool) {
    if quiet {
        eprintln!("{message}");
    } else {
        println!("{message}");
    }
}

fn role_not_found(account: &str, role: &str, roles: &[String], quiet: bool) -> i32 {
    let status = platform::failure(&format!(
        "Role '{}' not found for account '{}'.",
        platform::display(role),
        platform::display(account)
    ));
    hint(
        &format!(
            "Available roles: {}",
            roles
                .iter()
                .map(|role| platform::display(role))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        quiet,
    );
    status
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetOutput<'a> {
    profile: &'a str,
    region: &'a str,
    account_id: &'a str,
    account_name: &'a str,
    role_name: &'a str,
    session_name: &'a str,
    expiration: String,
}

struct Activation<'a> {
    session: Session,
    account: &'a Account,
    role: String,
    region: String,
    profile: Option<String>,
}

impl Activation<'_> {
    async fn write(
        &self,
        context: &Context,
        client: &AwsClient,
        token: &TokenCache,
    ) -> Result<(SetCredentialResult, RoleCredentials)> {
        let response = client
            .get_role_credentials(&token.token, &self.account.account_id, &self.role)
            .await?;
        let credentials = RoleCredentials {
            access_key_id: response.access_key_id,
            secret_access_key: response.secret_access_key,
            session_token: response.session_token,
            expiration: response.expiration,
        };
        let scope = token.role_scope(&self.session);
        let result = context.credentials.set_credential(
            SetCredentialOptions {
                credentials: credentials.clone(),
                session_name: self.session.name.clone(),
                account_id: self.account.account_id.clone(),
                account_name: self.account.name.clone(),
                role_name: self.role.clone(),
                region: Some(self.region.clone()),
                profile_name: self.profile.clone(),
            },
            false,
            || {
                let validate = || -> Result<bool, sesh_storage::Error> {
                    if let Some(session) = context.storage.session(&self.session.name)?
                        && let Some(token) = context.storage.get_token(&session.start_url)?
                    {
                        return Ok(token.role_scope(&session) == scope);
                    }
                    Ok(false)
                };
                match validate() {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(sesh_credentials::Error::Conflict(
                        "SSO session changed during credential activation".into(),
                    )),
                    Err(error) => Err(sesh_credentials::Error::Invalid(error.to_string())),
                }
            },
        )?;
        Ok((result, credentials))
    }

    fn print_eval(
        &self,
        result: &SetCredentialResult,
        credentials: &RoleCredentials,
    ) -> Result<()> {
        RoleEnvironment {
            profile_name: &result.profile_name,
            account_id: &self.account.account_id,
            account_name: &self.account.name,
            role_name: &self.role,
            session_name: &self.session.name,
            region: &self.region,
            credentials,
        }
        .write(io::stdout().lock())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_region;
    use sesh_storage::{Session, Storage};
    use tempfile::tempdir;

    fn sample_session(default_region: &str, sso_region: &str) -> Session {
        Session {
            name: "work".into(),
            start_url: "https://example.awsapps.com/start".into(),
            sso_region: sso_region.into(),
            default_region: default_region.into(),
            is_china: None,
        }
    }

    #[test]
    fn resolve_region_uses_explicit_then_preferred_then_default_then_sso() {
        let root = tempdir().expect("temp dir");
        let storage = Storage::new(root.path().join("config"), root.path().join("data"));
        let session = sample_session("eu-north-1", "us-east-1");
        storage.create_session(&session).expect("create session");

        // Falls back to session.default_region when no explicit or preferred region is set.
        assert_eq!(
            resolve_region(&storage, &session, "123456789012", None).unwrap(),
            "eu-north-1"
        );

        // Per-account preferred region overrides session.default_region.
        storage
            .set_preferred_region("work", "123456789012", "eu-west-1")
            .expect("set preferred region");
        assert_eq!(
            resolve_region(&storage, &session, "123456789012", None).unwrap(),
            "eu-west-1"
        );

        // Explicit flag overrides preferred region.
        assert_eq!(
            resolve_region(&storage, &session, "123456789012", Some("ap-southeast-1")).unwrap(),
            "ap-southeast-1"
        );

        // Empty explicit flag falls back through the chain.
        assert_eq!(
            resolve_region(&storage, &session, "123456789012", Some("  ")).unwrap(),
            "eu-west-1"
        );
    }

    #[test]
    fn resolve_region_falls_back_to_sso_region_when_default_region_is_empty() {
        let root = tempdir().expect("temp dir");
        let storage = Storage::new(root.path().join("config"), root.path().join("data"));
        let session = sample_session("", "eu-central-1");
        storage.create_session(&session).expect("create session");

        assert_eq!(
            resolve_region(&storage, &session, "123456789012", None).unwrap(),
            "eu-central-1"
        );
    }
}
