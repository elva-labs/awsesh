use crate::{Context, shell::open_browser, snapshot::display, write_json};
use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sesh_command_service::{choose, key_value, local_date, paint};
use sesh_storage::{Account, Session};
use sesh_workflow::Workflow;
use std::io;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionStatus {
    name: String,
    start_url: String,
    sso_region: String,
    default_region: String,
    authenticated: bool,
    #[serde(serialize_with = "serialize_expiration")]
    token_expires: Option<DateTime<Utc>>,
}

fn serialize_expiration<S: serde::Serializer>(
    date: &Option<DateTime<Utc>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    date.map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
        .serialize(serializer)
}

pub fn list(context: &Context, json: bool) -> Result<()> {
    let sessions = context.storage.sessions_in_directory_order()?;
    if sessions.is_empty() && !json {
        println!("No SSO sessions configured.");
        println!("Run 'awsesh' to create a new session.");
        return Ok(());
    }
    let statuses = sessions
        .into_iter()
        .map(|session| {
            let token = context.storage.get_token(&session.start_url)?;
            Ok(SessionStatus {
                name: session.name,
                start_url: session.start_url,
                sso_region: session.sso_region,
                default_region: session.default_region,
                authenticated: token.is_some(),
                token_expires: token.map(|token| token.expires_at),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if json {
        write_json(&mut io::stdout().lock(), &statuses)?;
    } else {
        println!();
        for session in statuses {
            let dot = if session.authenticated {
                paint("32", "●")
            } else {
                paint("90", "○")
            };
            println!("{dot} {}", display(&session.name));
            key_value("Start URL", &display(&session.start_url), 2);
            key_value("SSO Region", &display(&session.sso_region), 2);
            key_value("Default Region", &display(&session.default_region), 2);
            if let Some(expiration) = session.token_expires {
                key_value("Token expires", &local_date(expiration), 2);
            }
            println!();
        }
    }
    Ok(())
}

fn find(context: &Context, name: &str) -> Result<Session> {
    context.storage.session(name)?.ok_or_else(|| {
        anyhow!("SSO session '{name}' not found. Run 'awsesh sessions' to see available sessions.")
    })
}

fn select(context: &Context, name: Option<&str>, cached: bool) -> Result<Option<Session>> {
    if let Some(name) = name {
        return Ok(Some(find(context, name)?));
    }
    let mut sessions = context.storage.sessions()?;
    match sessions.len() {
        0 => bail!("No SSO sessions configured."),
        1 => Ok(sessions.pop()),
        _ => {
            if cached
                && let Some(last) = context.storage.last_session()?
                && let Some(session) = sessions.iter().find(|session| session.name == last)
            {
                return Ok(Some(session.clone()));
            }
            Ok(choose(
                "an SSO session",
                &sessions,
                |session| format!("{} ({})", session.name, session.start_url),
                true,
            )?
            .cloned())
        }
    }
}

async fn authenticate_if_needed(
    context: &Context,
    workflow: &Workflow,
    session: &Session,
) -> Result<()> {
    if context.storage.get_token(&session.start_url)?.is_none() {
        authenticate(workflow, session, true).await?;
    }
    Ok(())
}

async fn authenticate(workflow: &Workflow, session: &Session, browser: bool) -> Result<()> {
    eprintln!(
        "Authenticating with session '{}'...",
        display(&session.name)
    );
    let prompt = workflow.start_login(&session.name).await?;
    eprintln!(
        "  URL:  {}\n  Code: {}",
        display(&prompt.url),
        display(&prompt.code)
    );
    if browser {
        let _ = open_browser(&prompt.url);
    }
    eprintln!("Waiting for authorization...");
    while !workflow.poll_login(&session.name).await?.complete {}
    Ok(())
}

pub async fn accounts(
    context: &Context,
    session: Option<&str>,
    json: bool,
    cached: bool,
) -> Result<()> {
    let Some(session) = select(context, session, cached)? else {
        return Ok(());
    };
    let workflow = context.workflow();
    let accounts = if cached {
        workflow
            .cached_accounts(&session)?
            .map_or_else(Vec::new, |cache| cache.accounts)
    } else {
        authenticate_if_needed(context, &workflow, &session).await?;
        workflow
            .refresh_accounts(&session.name)
            .await?
            .accounts
            .into_iter()
            .map(|account| Account {
                roles: Vec::new(),
                roles_loaded: false,
                ..account
            })
            .collect()
    };
    if json {
        write_json(&mut io::stdout().lock(), &accounts)?;
    } else if accounts.is_empty() {
        if cached {
            println!("No cached accounts found.");
        } else {
            println!("No accounts found for this session.");
        }
    } else {
        println!("Accounts for {}", display(&session.name));
        for account in accounts {
            println!(
                "  {}\n    Account ID: {}\n",
                display(&account.name),
                display(&account.account_id)
            );
        }
    }
    Ok(())
}
