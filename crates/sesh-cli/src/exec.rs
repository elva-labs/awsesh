use crate::{Context, shell, snapshot::display, trust};
use anyhow::{Context as _, Result, ensure};
use clap::Args;
use sesh_command_service::{
    exec::{ScopedCredentialsRequest, build_scoped_environment, fetch_scoped_credentials},
    project::{PROJECT_CONFIG_FILE, ProjectConfig, TrustStatus, TrustStore},
};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal},
};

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

    let (account_id, role, region, start_url, sso_region, label) = if let Some(target_name) =
        target_name
    {
        let cwd = env::current_dir()?;
        let Some(config) = ProjectConfig::discover(&cwd)? else {
            let status = sesh_command_service::failure(&format!(
                "No {PROJECT_CONFIG_FILE} found in {} or any parent directory.",
                display(&cwd.to_string_lossy())
            ));
            eprintln!(
                "Add an {PROJECT_CONFIG_FILE} file or pass --account-id <12-digit-id> directly."
            );
            return Ok(status);
        };
        let Some(target) = config.target(target_name) else {
            return Ok(trust::report_unknown_target(&config, target_name));
        };

        let store = TrustStore::new(&context.paths.data_dir);
        let trust_status = store.status(&config.scope, target)?;
        if trust_status != TrustStatus::Trusted {
            if io::stdin().is_terminal() && io::stderr().is_terminal() {
                if !trust::prompt_inline_trust(target, &trust_status, &config.scope.display_path)? {
                    eprintln!(
                        "Aborted; target '{}' was not trusted.",
                        display(&target.name)
                    );
                    return Ok(1);
                }
                store.approve(&config.scope, &[target])?;
            } else {
                let reason = match trust_status {
                    TrustStatus::Changed { .. } => "has changed since it was last approved",
                    _ => "is not trusted yet",
                };
                let status = sesh_command_service::failure(&format!(
                    "Target '{}' in {} {reason}.",
                    display(&target.name),
                    display(&config.scope.display_path)
                ));
                eprintln!(
                    "Run 'awsesh trust' in a terminal to review and approve targets for this repository."
                );
                return Ok(status);
            }
        }

        (
            target.account_id.clone(),
            args.role.clone().or_else(|| target.role.clone()),
            args.region.clone().or_else(|| target.region.clone()),
            args.start_url.clone().or_else(|| target.start_url.clone()),
            target.sso_region.clone(),
            Some(target.name.clone()),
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
