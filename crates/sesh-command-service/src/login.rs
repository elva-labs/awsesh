use crate::{platform, progress};
use anyhow::{Result, anyhow};
use sesh_storage::{Session, Storage, TokenCache};
use sesh_workflow::Workflow;
use std::io::{self, IsTerminal};

/// Reuse a cached token or authorize this session through the CLI login flow.
pub async fn authenticate(
    workflow: &Workflow,
    storage: &Storage,
    session: &Session,
    quiet: bool,
) -> Result<Option<TokenCache>> {
    if let Some(token) = storage.get_token(&session.start_url)? {
        return Ok(Some(token));
    }

    let status = |message: &str| platform::guided_message("34", "●", message, quiet);
    if !quiet {
        println!();
    }
    status(&format!(
        "Authenticating with '{}'...",
        platform::display(&session.name)
    ));
    let prompt = workflow.start_login(&session.name).await?;
    let url = platform::display(&prompt.url);
    let code = platform::display(&prompt.code);
    if quiet {
        eprintln!("  URL:  {url}\n  Code: {code}\n");
    } else {
        println!();
        platform::key_value("URL", &format!(" {url}"), 2);
        platform::key_value("Code", &code, 2);
        println!();
    }
    if platform::copy_to_clipboard(&prompt.code) {
        status("Verification code copied to clipboard");
    }
    if !platform::open_browser(&prompt.url) {
        status("Could not open a browser — visit the URL above to authorize.");
    }
    if quiet {
        eprintln!("Waiting for authorization...");
    } else if !io::stdout().is_terminal() {
        platform::info("Waiting for authorization...");
    }
    let result = progress::run(quiet, "Waiting for authorization", "Authenticated", async {
        wait_for_authorization(workflow, &session.name).await?;
        cached_token(storage, session)
    })
    .await;
    if !matches!(result, Ok(Some(_))) {
        workflow.cancel_login(&session.name);
    }
    result
}

pub(super) async fn wait_for_authorization(workflow: &Workflow, name: &str) -> Result<()> {
    while !workflow.poll_login(name).await?.complete {}
    Ok(())
}

pub(super) fn cached_token(storage: &Storage, session: &Session) -> Result<TokenCache> {
    storage.get_token(&session.start_url)?.ok_or_else(|| {
        anyhow!(
            "No valid token found for '{}'.",
            platform::display(&session.name)
        )
    })
}
