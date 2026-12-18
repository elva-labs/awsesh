use crate::{Context, shell, snapshot::display};
use anyhow::{Context as _, Result, ensure};
use clap::Args;
use sesh_command_service::exec::{
    ScopedCredentialsRequest, build_scoped_environment, fetch_scoped_credentials,
};
use std::{env, ffi::OsString};

#[derive(Args)]
pub struct ExecArgs {
    /// 12-digit AWS account ID.
    #[arg(long, visible_alias = "account", required = true)]
    pub account_id: String,
    /// IAM role name. If omitted, uses the preferred or sole role for the account.
    #[arg(long)]
    pub role: Option<String>,
    /// AWS region to inject into AWS_REGION and AWS_DEFAULT_REGION.
    #[arg(short, long)]
    pub region: Option<String>,
    /// SSO start URL to disambiguate when an account appears in multiple SSO organizations.
    #[arg(long)]
    pub start_url: Option<String>,
    /// Explicit local SSO session name to use instead of auto-discovery.
    #[arg(long)]
    pub session: Option<String>,
    /// Suppress the target identity summary printed to stderr.
    #[arg(short, long)]
    pub quiet: bool,
    /// Command and arguments to run after --.
    #[arg(last = true, required = true)]
    pub command: Vec<OsString>,
}

pub async fn run(context: &Context, args: ExecArgs, eval: bool) -> Result<i32> {
    ensure!(!eval, "Use 'awsesh exec' with '-- <command>', not --eval");
    let Some((program, program_args)) = args.command.split_first() else {
        return Ok(sesh_command_service::failure(
            "Missing command to execute after --.",
        ));
    };

    let credentials = match fetch_scoped_credentials(
        &context.storage,
        &ScopedCredentialsRequest {
            account_id: args.account_id.trim(),
            role: args.role.as_deref(),
            region: args.region.as_deref(),
            start_url: args.start_url.as_deref(),
            sso_region: None,
            session_name: args.session.as_deref(),
        },
    )
    .await?
    {
        Ok(credentials) => credentials,
        Err(failure) => return Ok(failure.report()),
    };

    if !args.quiet {
        eprintln!(
            "awsesh: {} ({}, {})",
            display(&credentials.account_id),
            display(&credentials.role_name),
            display(&credentials.region)
        );
    }

    let environment = build_scoped_environment(env::vars_os(), &credentials);
    shell::execute_with_env(program, program_args, &environment)
        .with_context(|| format!("could not run {program:?}"))
}
