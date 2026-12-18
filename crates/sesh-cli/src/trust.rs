use crate::{Context, snapshot::display, write_json};
use anyhow::{Result, ensure};
use clap::Args;
use serde::Serialize;
use sesh_command_service::project::{
    PROJECT_CONFIG_FILE, ProjectConfig, ResolvedTarget, TrustStatus, TrustStore,
};
use std::{
    env,
    io::{self, IsTerminal, Write},
};

#[derive(Args)]
pub struct TrustArgs {
    /// Specific target name in awsesh.toml to inspect, trust, or revoke.
    pub target: Option<String>,
    /// Show targets and their trust status without changing approvals.
    #[arg(long, conflicts_with_all = ["revoke", "yes"])]
    pub list: bool,
    /// Output trust status as JSON (use with --list).
    #[arg(long, requires = "list")]
    pub json: bool,
    /// Revoke saved trust for this repository (or a single target).
    #[arg(long, conflicts_with = "yes")]
    pub revoke: bool,
    /// Approve without prompting for confirmation.
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetStatusOutput<'a> {
    name: &'a str,
    account_id: &'a str,
    role: Option<&'a str>,
    region: Option<&'a str>,
    start_url: Option<&'a str>,
    sso_region: Option<&'a str>,
    status: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListOutput<'a> {
    config: String,
    targets: Vec<TargetStatusOutput<'a>>,
}

pub fn run(context: &Context, args: TrustArgs, eval: bool) -> Result<i32> {
    ensure!(!eval, "awsesh trust cannot be used with --eval");
    let cwd = env::current_dir()?;
    let Some(config) = ProjectConfig::discover(&cwd)? else {
        let status = sesh_command_service::failure(&format!(
            "No {PROJECT_CONFIG_FILE} found in {} or any parent directory.",
            display(&cwd.to_string_lossy())
        ));
        return Ok(status);
    };

    let selected: Vec<&ResolvedTarget> = if let Some(name) = args.target.as_deref() {
        let Some(target) = config.target(name) else {
            return Ok(report_unknown_target(&config, name));
        };
        vec![target]
    } else {
        config.targets.values().collect()
    };

    let store = TrustStore::new(&context.paths.data_dir);

    if args.revoke {
        let removed = store.revoke(&config.scope, args.target.as_deref())?;
        if removed {
            match args.target.as_deref() {
                Some(name) => println!(
                    "Revoked trust for target '{}' in {}.",
                    display(name),
                    display(&config.scope.display_path)
                ),
                None => println!(
                    "Revoked trust for all targets in {}.",
                    display(&config.scope.display_path)
                ),
            }
        } else {
            println!(
                "No saved trust found for {}.",
                display(&config.scope.display_path)
            );
        }
        return Ok(0);
    }

    let statuses: Vec<(&ResolvedTarget, TrustStatus)> = selected
        .iter()
        .map(|target| Ok((*target, store.status(&config.scope, target)?)))
        .collect::<Result<_>>()?;

    if args.list {
        if args.json {
            let output = ListOutput {
                config: config.path.to_string_lossy().into_owned(),
                targets: statuses
                    .iter()
                    .map(|(target, status)| TargetStatusOutput {
                        name: &target.name,
                        account_id: &target.account_id,
                        role: target.role.as_deref(),
                        region: target.region.as_deref(),
                        start_url: target.start_url.as_deref(),
                        sso_region: target.sso_region.as_deref(),
                        status: status_label(status),
                    })
                    .collect(),
            };
            write_json(&mut io::stdout().lock(), &output)?;
        } else {
            println!("Config: {}\n", display(&config.path.to_string_lossy()));
            for (target, status) in &statuses {
                print_target_summary(&mut io::stdout().lock(), target, status)?;
            }
        }
        return Ok(0);
    }

    let pending: Vec<(&ResolvedTarget, &TrustStatus)> = statuses
        .iter()
        .filter(|(_, status)| *status != TrustStatus::Trusted)
        .map(|(target, status)| (*target, status))
        .collect();

    if pending.is_empty() {
        println!(
            "All requested targets in {} are already trusted.",
            display(&config.scope.display_path)
        );
        return Ok(0);
    }

    if !args.yes {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            let status = sesh_command_service::failure(
                "Cannot prompt for trust confirmation in a non-interactive terminal.",
            );
            eprintln!("Run 'awsesh trust' interactively or pass 'awsesh trust --yes' explicitly.");
            return Ok(status);
        }
        println!("Config: {}\n", display(&config.path.to_string_lossy()));
        for (target, status) in &pending {
            print_target_summary(&mut io::stdout().lock(), target, status)?;
        }
        let prompt = if pending.len() == 1 {
            format!("Trust target '{}'? [y/N] ", display(&pending[0].0.name))
        } else {
            format!("Trust these {} targets? [y/N] ", pending.len())
        };
        if !read_confirmation(&mut io::stdout().lock(), &prompt)? {
            eprintln!("Aborted; no targets were trusted.");
            return Ok(1);
        }
    }

    let to_approve: Vec<&ResolvedTarget> = pending.into_iter().map(|(target, _)| target).collect();
    store.approve(&config.scope, &to_approve)?;
    if to_approve.len() == 1 {
        println!(
            "Trusted target '{}' in {}.",
            display(&to_approve[0].name),
            display(&config.scope.display_path)
        );
    } else {
        println!(
            "Trusted {} targets in {}.",
            to_approve.len(),
            display(&config.scope.display_path)
        );
    }
    Ok(0)
}

pub fn prompt_inline_trust(
    target: &ResolvedTarget,
    status: &TrustStatus,
    config_display_path: &str,
) -> Result<bool> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Ok(false);
    }
    let mut stderr = io::stderr().lock();
    match status {
        TrustStatus::Untrusted => writeln!(
            stderr,
            "Target '{}' in {} is not yet trusted:\n",
            display(&target.name),
            display(config_display_path)
        )?,
        TrustStatus::Changed { .. } => writeln!(
            stderr,
            "Target '{}' in {} has changed since it was last trusted:\n",
            display(&target.name),
            display(config_display_path)
        )?,
        TrustStatus::Trusted => return Ok(true),
    }
    print_target_summary(&mut stderr, target, status)?;
    let prompt = format!("Trust target '{}'? [y/N] ", display(&target.name));
    read_confirmation(&mut stderr, &prompt)
}

pub fn report_unknown_target(config: &ProjectConfig, name: &str) -> i32 {
    let status = sesh_command_service::failure(&format!(
        "Target '{}' not found in {}.",
        display(name),
        display(&config.path.to_string_lossy())
    ));
    let available = config
        .targets
        .keys()
        .map(|key| display(key))
        .collect::<Vec<_>>()
        .join(", ");
    eprintln!("Available targets: {available}");
    status
}

fn status_label(status: &TrustStatus) -> &'static str {
    match status {
        TrustStatus::Trusted => "trusted",
        TrustStatus::Untrusted => "untrusted",
        TrustStatus::Changed { .. } => "changed",
    }
}

fn print_target_summary(
    output: &mut impl Write,
    target: &ResolvedTarget,
    status: &TrustStatus,
) -> io::Result<()> {
    writeln!(
        output,
        "  {} [{}]",
        display(&target.name),
        status_label(status)
    )?;
    writeln!(output, "    Account:    {}", display(&target.account_id))?;
    if let Some(role) = &target.role {
        writeln!(output, "    Role:       {}", display(role))?;
    }
    if let Some(region) = &target.region {
        writeln!(output, "    Region:     {}", display(region))?;
    }
    if let Some(start_url) = &target.start_url {
        writeln!(output, "    Start URL:  {}", display(start_url))?;
    }
    if let Some(sso_region) = &target.sso_region {
        writeln!(output, "    SSO Region: {}", display(sso_region))?;
    }
    if let TrustStatus::Changed {
        previous_account_id,
        previous_role,
    } = status
    {
        writeln!(
            output,
            "    Previous:   {} ({})",
            display(previous_account_id),
            display(previous_role.as_deref().unwrap_or("unspecified role"))
        )?;
    }
    writeln!(output)
}

fn read_confirmation(output: &mut impl Write, prompt: &str) -> Result<bool> {
    write!(output, "{prompt}")?;
    output.flush()?;
    let mut response = String::new();
    io::stdin().read_line(&mut response)?;
    let answer = response.trim().to_ascii_lowercase();
    Ok(matches!(answer.as_str(), "y" | "yes"))
}
