use crate::{Context, shell, snapshot::display};
use anyhow::{Context as _, Result, ensure};
use clap::Args;
use sesh_command_service::{
    exec::{ScopedCredentialsRequest, build_scoped_environment, fetch_scoped_credentials},
    project::resolve_trusted_target,
};
use std::{env, ffi::OsString};

#[derive(Args)]
pub struct ExecArgs {
    /// Target name from awsesh.toml (alternative to --account-id).
    pub target: Option<String>,
    /// 12-digit AWS account ID (alternative to a target from awsesh.toml).
    #[arg(long, visible_alias = "account")]
    pub account_id: Option<String>,
    /// IAM role name. Overrides any role configured in awsesh.toml.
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

    let target_name = args
        .target
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let explicit_account_id = args
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if target_name.is_some() && explicit_account_id.is_some() {
        return Ok(sesh_command_service::failure(
            "Specify either a target from awsesh.toml or --account-id, not both.",
        ));
    }

    let (account_id, role, region, start_url, sso_region, label) =
        if let Some(target_name) = target_name {
            let cwd = env::current_dir()?;
            let (_, target) =
                match resolve_trusted_target(&context.paths.data_dir, &cwd, target_name)? {
                    Ok(found) => found,
                    Err(status) => return Ok(status),
                };
            (
                target.account_id,
                args.role.clone().or(target.role),
                args.region.clone().or(target.region),
                args.start_url.clone().or(target.start_url),
                target.sso_region,
                Some(target.name),
            )
        } else if let Some(account_id) = explicit_account_id {
            (
                account_id.to_owned(),
                args.role.clone(),
                args.region.clone(),
                args.start_url.clone(),
                None,
                None,
            )
        } else {
            let status = sesh_command_service::failure(
                "Specify a target from awsesh.toml or --account-id <12-digit-id>.",
            );
            eprintln!("Usage: awsesh exec <target> -- <command>");
            eprintln!("   or: awsesh exec --account-id <12-digit-id> --role <role> -- <command>");
            return Ok(status);
        };

    let credentials = match fetch_scoped_credentials(
        &context.storage,
        &ScopedCredentialsRequest {
            account_id: &account_id,
            role: role.as_deref(),
            region: region.as_deref(),
            start_url: start_url.as_deref(),
            sso_region: sso_region.as_deref(),
            session_name: args.session.as_deref(),
        },
    )
    .await?
    {
        Ok(credentials) => credentials,
        Err(failure) => return Ok(failure.report()),
    };

    if !args.quiet {
        match label {
            Some(target) => eprintln!(
                "awsesh: {} -> {} ({}, {})",
                display(&target),
                display(&credentials.account_id),
                display(&credentials.role_name),
                display(&credentials.region)
            ),
            None => eprintln!(
                "awsesh: {} ({}, {})",
                display(&credentials.account_id),
                display(&credentials.role_name),
                display(&credentials.region)
            ),
        }
    }

    let environment = build_scoped_environment(env::vars_os(), &credentials);
    shell::execute_with_env(program, program_args, &environment)
        .with_context(|| format!("could not run {program:?}"))
}
