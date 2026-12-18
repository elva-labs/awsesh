use crate::platform;
use anyhow::Result;
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

pub use sesh_projects::{
    PROJECT_CONFIG_FILE, ProjectConfig, ProjectTargetSummary, ResolvedTarget, TargetDraft,
    TrustScope, TrustStatus, TrustStore, TrustedProject, render_project_toml, write_project_config,
};

pub fn print_target_summary(
    output: &mut impl Write,
    target: &ResolvedTarget,
    status: &TrustStatus,
) -> io::Result<()> {
    let label = match status {
        TrustStatus::Trusted => "trusted",
        TrustStatus::Untrusted => "untrusted",
        TrustStatus::Changed { .. } => "changed",
    };
    writeln!(output, "  {} [{}]", platform::display(&target.name), label)?;
    writeln!(
        output,
        "    Account:    {}",
        platform::display(&target.account_id)
    )?;
    if let Some(role) = &target.role {
        writeln!(output, "    Role:       {}", platform::display(role))?;
    }
    if let Some(region) = &target.region {
        writeln!(output, "    Region:     {}", platform::display(region))?;
    }
    if let Some(start_url) = &target.start_url {
        writeln!(output, "    Start URL:  {}", platform::display(start_url))?;
    }
    if let Some(sso_region) = &target.sso_region {
        writeln!(output, "    SSO Region: {}", platform::display(sso_region))?;
    }
    if let TrustStatus::Changed {
        previous_account_id,
        previous_role,
    } = status
    {
        writeln!(
            output,
            "    Previous:   {} ({})",
            platform::display(previous_account_id),
            platform::display(previous_role.as_deref().unwrap_or("unspecified role"))
        )?;
    }
    writeln!(output)
}

/// Discover `awsesh.toml` from `cwd`, look up `target_name`, and verify (or interactively
/// prompt on a TTY for) worktree-aware trust approval.
pub fn resolve_trusted_target(
    data_dir: &Path,
    cwd: &Path,
    target_name: &str,
) -> Result<std::result::Result<(ProjectConfig, ResolvedTarget), i32>> {
    let Some(config) = ProjectConfig::discover(cwd)? else {
        let status = platform::failure(&format!(
            "No {PROJECT_CONFIG_FILE} found in {} or any parent directory.",
            platform::display(&cwd.to_string_lossy())
        ));
        eprintln!("Add an {PROJECT_CONFIG_FILE} file or pass --account-id <12-digit-id> directly.");
        return Ok(Err(status));
    };
    let Some(target) = config.target(target_name).cloned() else {
        let status = platform::failure(&format!(
            "Target '{}' not found in {}.",
            platform::display(target_name),
            platform::display(&config.path.to_string_lossy())
        ));
        let available = config
            .targets
            .keys()
            .map(|key| platform::display(key))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("Available targets: {available}");
        return Ok(Err(status));
    };

    let store = TrustStore::new(data_dir);
    let trust_status = store.status(&config.scope, &target)?;
    if trust_status != TrustStatus::Trusted {
        if io::stdin().is_terminal() && io::stderr().is_terminal() {
            let mut stderr = io::stderr().lock();
            match &trust_status {
                TrustStatus::Untrusted => writeln!(
                    stderr,
                    "Target '{}' in {} is not yet trusted:\n",
                    platform::display(&target.name),
                    platform::display(&config.scope.display_path)
                )?,
                TrustStatus::Changed { .. } => writeln!(
                    stderr,
                    "Target '{}' in {} has changed since it was last trusted:\n",
                    platform::display(&target.name),
                    platform::display(&config.scope.display_path)
                )?,
                TrustStatus::Trusted => {}
            }
            print_target_summary(&mut stderr, &target, &trust_status)?;
            write!(
                stderr,
                "Trust target '{}'? [y/N] ",
                platform::display(&target.name)
            )?;
            stderr.flush()?;
            drop(stderr);
            let mut response = String::new();
            io::stdin().read_line(&mut response)?;
            let answer = response.trim().to_ascii_lowercase();
            if !matches!(answer.as_str(), "y" | "yes") {
                eprintln!(
                    "Aborted; target '{}' was not trusted.",
                    platform::display(&target.name)
                );
                return Ok(Err(1));
            }
            store.approve_config(&config, &[&target])?;
        } else {
            let reason = match trust_status {
                TrustStatus::Changed { .. } => "has changed since it was last approved",
                _ => "is not trusted yet",
            };
            let status = platform::failure(&format!(
                "Target '{}' in {} {reason}.",
                platform::display(&target.name),
                platform::display(&config.scope.display_path)
            ));
            eprintln!(
                "Run 'awsesh trust' in a terminal to review and approve targets for this repository."
            );
            return Ok(Err(status));
        }
    }

    Ok(Ok((config, target)))
}
