use crate::{
    Context, RoleEnvironment, identity, platform, progress,
    project::resolve_trusted_target,
    resolve::{AccountQuery, resolve_account},
    select::select,
};
use anyhow::Result;
use chrono::SecondsFormat;
use clap::Args;
use serde::Serialize;
use sesh_credentials::{RoleCredentials, SetCredentialOptions, SetCredentialResult};
use sesh_sso::{Account, AwsClient};
use sesh_storage::{Session, TokenCache};
use std::{env, io};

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

pub struct DirectRequest {
    pub sso_session: Option<String>,
    pub account_name: Option<String>,
    pub role_name: Option<String>,
    pub target: Option<String>,
    pub account_id: Option<String>,
    pub start_url: Option<String>,
    pub role_flag: Option<String>,
    pub options: Options,
    pub eval: bool,
}

pub async fn direct(context: &Context, request: DirectRequest) -> Result<i32> {
    let eval = request.eval;
    let info = |message: &str| {
        if eval {
            eprintln!("{message}");
        } else {
            platform::info(message);
        }
    };

    let target_name = request
        .target
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let account_id_flag = request
        .account_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());

    if target_name.is_some() && account_id_flag.is_some() {
        return Ok(platform::failure(
            "Specify either --target or --account-id, not both.",
        ));
    }

    let (session, token, account, role, target_region) = if let Some(target_name) = target_name {
        if request
            .sso_session
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || request
                .account_name
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            || request
                .role_name
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        {
            let status = platform::failure("Unexpected positional arguments when using --target.");
            info("Usage: awsesh session --target <name> [--role <role-name>] [-r <region>] [-e]");
            return Ok(status);
        }
        let cwd = env::current_dir()?;
        let (_, target) = match resolve_trusted_target(&context.paths.data_dir, &cwd, &target_name)?
        {
            Ok(found) => found,
            Err(status) => return Ok(status),
        };
        let resolved = match resolve_account(
            &context.storage,
            &AccountQuery {
                account_id: &target.account_id,
                start_url: request.start_url.as_deref().or(target.start_url.as_deref()),
                sso_region: target.sso_region.as_deref(),
                session_name: None,
            },
        )
        .await?
        {
            Ok(resolved) => resolved,
            Err(failure) => return Ok(failure.report(eval)),
        };
        let role = request
            .role_flag
            .filter(|value| !value.is_empty())
            .or(target.role);
        (
            resolved.session,
            resolved.token,
            resolved.account,
            role,
            target.region,
        )
    } else if let Some(account_id) = account_id_flag {
        if request
            .account_name
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || request
                .role_name
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        {
            let status =
                platform::failure("Unexpected positional arguments when using --account-id.");
            info(
                "Usage: awsesh session --account-id <12-digit-id> [--start-url <url>] [--role <role-name>]",
            );
            return Ok(status);
        }
        let positional_role = request.sso_session.filter(|value| !value.is_empty());
        let flag_role = request.role_flag.filter(|value| !value.is_empty());
        if positional_role.is_some() && flag_role.is_some() {
            let status =
                platform::failure("Specify the role either positionally or with --role, not both.");
            return Ok(status);
        }
        let resolved = match resolve_account(
            &context.storage,
            &AccountQuery {
                account_id: &account_id,
                start_url: request.start_url.as_deref(),
                sso_region: None,
                session_name: None,
            },
        )
        .await?
        {
            Ok(resolved) => resolved,
            Err(failure) => return Ok(failure.report(eval)),
        };
        (
            resolved.session,
            resolved.token,
            resolved.account,
            flag_role.or(positional_role),
            None,
        )
    } else {
        if request
            .start_url
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            let status = platform::failure("--start-url requires --account-id or --target.");
            info(
                "Usage: awsesh session --account-id <12-digit-id> --start-url <url> [--role <role-name>]",
            );
            return Ok(status);
        }
        let Some(session_name) = request.sso_session.filter(|value| !value.is_empty()) else {
            let status = platform::failure("Missing SSO session, --account-id, or --target.");
            info("Usage: awsesh session <sso-session> <account-name> [role-name]");
            info("   or: awsesh session --account-id <12-digit-id> [--role <role-name>]");
            info("   or: awsesh session --target <name> [--role <role-name>]");
            return Ok(status);
        };
        let Some(account_name) = request.account_name.filter(|value| !value.is_empty()) else {
            let status = platform::failure("Missing account name, --account-id, or --target.");
            info("Usage: awsesh session <sso-session> <account-name> [role-name]");
            info("   or: awsesh session --account-id <12-digit-id> [--role <role-name>]");
            info("   or: awsesh session --target <name> [--role <role-name>]");
            return Ok(status);
        };
        let positional_role = request.role_name.filter(|value| !value.is_empty());
        let flag_role = request.role_flag.filter(|value| !value.is_empty());
        if positional_role.is_some() && flag_role.is_some() {
            let status =
                platform::failure("Specify the role either positionally or with --role, not both.");
            return Ok(status);
        }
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
        let Some(account) = find_account(&accounts, &account_name).cloned() else {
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
        (session, token, account, flag_role.or(positional_role), None)
    };

    let client = AwsClient::new(&session.sso_region)?;
    let role = match role {
        Some(role) => Some(role),
        None => {
            let last = context.storage.last_selected()?;
            if last.session.as_deref() == Some(session.name.as_str())
                && (last.account.as_deref() == Some(account.name.as_str())
                    || last.account.as_deref() == Some(account.account_id.as_str()))
            {
                last.role.filter(|role| !role.is_empty())
            } else {
                context
                    .storage
                    .preferred_role(&session.name, &account.account_id)?
                    .filter(|role| !role.is_empty())
            }
        }
    };
    let Some(role) = role else {
        let status = platform::failure("No role specified and no previously selected role found.");
        info(&format!(
            "Usage: awsesh session --account-id {} --role <role-name>",
            platform::display(&account.account_id)
        ));
        return Ok(status);
    };
    let roles = client
        .list_account_roles(&token.token, &account.account_id)
        .await?;
    if !roles.contains(&role) {
        let status = role_not_found(&account.name, &role, &roles, eval);
        return Ok(status);
    }

    if request.options.browser {
        let url = client.get_account_url(&account.account_id, &session.start_url, &role);
        identity::open_console(&url, eval);
        return Ok(0);
    }
    let region = resolve_region(
        &context.storage,
        &session,
        &account.account_id,
        request
            .options
            .region
            .as_deref()
            .or(target_region.as_deref()),
    )?;
    let activation = Activation {
        session,
        account: &account,
        role,
        region,
        profile: request.options.profile,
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
            platform::display(&activation.account.name),
            platform::display(&activation.account.account_id)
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
    pub target: Option<String>,
    pub account_id: Option<String>,
    pub start_url: Option<String>,
    pub role_flag: Option<String>,
    pub options: Options,
    pub eval: bool,
    pub json: bool,
}

pub async fn set(context: &Context, request: SetRequest) -> Result<i32> {
    let quiet = request.eval || request.json;
    let target_name = request
        .target
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let account_id_flag = request
        .account_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());

    if target_name.is_some() && account_id_flag.is_some() {
        return Ok(platform::failure(
            "Specify either --target or --account-id, not both.",
        ));
    }

    let (
        session,
        token,
        account,
        explicit_session,
        explicit_account,
        requested_role,
        target_region,
    ) = if let Some(target_name) = target_name {
        if request
            .session
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || request
                .account
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            || request
                .role
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        {
            let status = platform::failure("Unexpected positional arguments when using --target.");
            hint(
                "Usage: awsesh set --target <name> [--role <role-name>] [-r <region>] [--json]",
                quiet,
            );
            return Ok(status);
        }
        let cwd = env::current_dir()?;
        let (_, target) = match resolve_trusted_target(&context.paths.data_dir, &cwd, &target_name)?
        {
            Ok(found) => found,
            Err(status) => return Ok(status),
        };
        let resolved = match resolve_account(
            &context.storage,
            &AccountQuery {
                account_id: &target.account_id,
                start_url: request.start_url.as_deref().or(target.start_url.as_deref()),
                sso_region: target.sso_region.as_deref(),
                session_name: None,
            },
        )
        .await?
        {
            Ok(resolved) => resolved,
            Err(failure) => return Ok(failure.report(quiet)),
        };
        context.storage.set_last_session(&resolved.session.name)?;
        let role = request
            .role_flag
            .filter(|value| !value.is_empty())
            .or(target.role);
        (
            resolved.session,
            resolved.token,
            resolved.account,
            true,
            true,
            role,
            target.region,
        )
    } else if let Some(account_id) = account_id_flag {
        if request
            .account
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || request
                .role
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        {
            let status =
                platform::failure("Unexpected positional arguments when using --account-id.");
            hint(
                "Usage: awsesh set --account-id <12-digit-id> [--start-url <url>] [--role <role-name>]",
                quiet,
            );
            return Ok(status);
        }
        let positional_role = request.session.filter(|value| !value.is_empty());
        let flag_role = request.role_flag.filter(|value| !value.is_empty());
        if positional_role.is_some() && flag_role.is_some() {
            return Ok(platform::failure(
                "Specify the role either positionally or with --role, not both.",
            ));
        }
        let resolved = match resolve_account(
            &context.storage,
            &AccountQuery {
                account_id: &account_id,
                start_url: request.start_url.as_deref(),
                sso_region: None,
                session_name: None,
            },
        )
        .await?
        {
            Ok(resolved) => resolved,
            Err(failure) => return Ok(failure.report(quiet)),
        };
        context.storage.set_last_session(&resolved.session.name)?;
        (
            resolved.session,
            resolved.token,
            resolved.account,
            true,
            true,
            flag_role.or(positional_role),
            None,
        )
    } else {
        if request
            .start_url
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            let status = platform::failure("--start-url requires --account-id or --target.");
            hint(
                "Usage: awsesh set --account-id <12-digit-id> --start-url <url> [--role <role-name>]",
                quiet,
            );
            return Ok(status);
        }
        let positional_role = request.role.filter(|value| !value.is_empty());
        let flag_role = request.role_flag.filter(|value| !value.is_empty());
        if positional_role.is_some() && flag_role.is_some() {
            return Ok(platform::failure(
                "Specify the role either positionally or with --role, not both.",
            ));
        }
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
                        .then_with(|| {
                            platform::display_collation().compare(&left.name, &right.name)
                        })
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
            let Some(account) = find_account(&accounts, &name).cloned() else {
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
            account.clone()
        };
        (
            session,
            token,
            account,
            explicit_session,
            explicit_account,
            flag_role.or(positional_role),
            None,
        )
    };
    let client = AwsClient::new(&session.sso_region)?;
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
    let role = if let Some(role) = requested_role {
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
        request
            .options
            .region
            .as_deref()
            .or(target_region.as_deref()),
    )?;
    let activation = Activation {
        session,
        account: &account,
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

fn find_account<'a>(accounts: &'a [Account], query: &str) -> Option<&'a Account> {
    if let Some(account) = accounts.iter().find(|account| account.account_id == query) {
        return Some(account);
    }
    let name = query.to_lowercase();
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
