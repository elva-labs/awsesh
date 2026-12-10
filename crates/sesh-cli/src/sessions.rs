use crate::{Context, snapshot::display, write_json};
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sesh_command_service::{authenticate, failure, key_value, local_date, paint, select};
use sesh_storage::{Account, Session};
use std::io::{self, IsTerminal};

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

fn select_session(
    context: &Context,
    sessions: &[Session],
    cached: bool,
    quiet: bool,
) -> Result<Option<Session>> {
    if let [session] = sessions {
        return Ok(Some(session.clone()));
    }
    if cached
        && let Some(last) = context.storage.last_session()?
        && let Some(session) = sessions.iter().find(|session| session.name == last)
    {
        return Ok(Some(session.clone()));
    }
    let prompt_on_stderr = quiet || !io::stdout().is_terminal();
    if !prompt_on_stderr {
        println!();
    }
    Ok(select(
        "SSO session",
        sessions,
        |session| (&session.name, Some(&session.start_url)),
        prompt_on_stderr,
    )?
    .cloned())
}

pub async fn accounts(
    context: &Context,
    session: Option<&str>,
    json: bool,
    cached: bool,
    eval: bool,
) -> Result<i32> {
    let quiet = json || eval;
    let hint = |message| {
        if quiet {
            eprintln!("{message}")
        } else {
            println!("{message}")
        }
    };
    let session = if let Some(name) = session.filter(|name| !name.is_empty()) {
        let Some(session) = context.storage.session(name)? else {
            let status = failure(&format!("SSO session '{}' not found.", display(name)));
            hint("Run 'awsesh sessions' to see available sessions.");
            return Ok(status);
        };
        session
    } else {
        let sessions = context.storage.sessions_in_directory_order()?;
        if sessions.is_empty() {
            let status = failure("No SSO sessions configured.");
            hint("Run 'awsesh' to create a new session.");
            return Ok(status);
        }
        let Some(session) = select_session(context, &sessions, cached, quiet)? else {
            return Ok(0);
        };
        session
    };
    let workflow = context.workflow();
    let accounts = if cached {
        workflow
            .cached_accounts(&session)?
            .map_or_else(Vec::new, |cache| cache.accounts)
    } else {
        // Keep authorization instructions on stderr when the account listing is redirected.
        if authenticate(
            &workflow,
            &context.storage,
            &session,
            quiet || !io::stdout().is_terminal(),
        )
        .await?
        .is_none()
        {
            return Ok(0);
        }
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
        println!(
            "\n{}\n",
            paint("36", &format!("Accounts for {}", display(&session.name)))
        );
        for account in accounts {
            println!("  {}", display(&account.name));
            key_value("Account ID", &display(&account.account_id), 4);
            println!();
        }
    }
    Ok(0)
}
