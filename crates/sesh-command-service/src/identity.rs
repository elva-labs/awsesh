use crate::{Context, platform};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sesh_credentials::{ActiveCredential, CurrentCredentialSelection};
use sesh_sso::AwsClient;

pub fn list(context: &Context, filter: Option<&str>, json: bool, all: bool) -> Result<i32> {
    let mut credentials: Vec<_> = if all {
        context
            .credentials
            .state()?
            .active
            .into_iter()
            .map(|item| item.credential)
            .collect()
    } else {
        context.credentials.list_active_credentials()?
    };
    if let Some(filter) = filter.filter(|name| !name.is_empty()) {
        let filter = filter.to_lowercase();
        credentials.retain(|credential| credential.session_name.to_lowercase() == filter);
    }
    if json {
        platform::json(&credentials)?;
        return Ok(0);
    }
    if credentials.is_empty() {
        println!("No active credentials.");
        println!("Run 'awsesh set' to set credentials.");
        return Ok(0);
    }

    let mut groups: Vec<(&str, Vec<&ActiveCredential>)> = Vec::new();
    for credential in &credentials {
        if let Some((_, group)) = groups
            .iter_mut()
            .find(|(name, _)| *name == credential.session_name)
        {
            group.push(credential);
        } else {
            groups.push((&credential.session_name, vec![credential]));
        }
    }
    let now = Utc::now();
    for (name, group) in groups {
        println!("\n{}\n", platform::paint("36", &platform::display(name)));
        for credential in group {
            let active = credential.is_active(now);
            let bullet = if !active {
                platform::paint("31", "●")
            } else if credential.is_default {
                platform::paint("32", "●")
            } else {
                platform::paint("90", "○")
            };
            let expiry = if active {
                let expiration = DateTime::parse_from_rfc3339(&credential.expiration)?;
                let minutes =
                    (expiration.signed_duration_since(now).num_milliseconds() + 30_000) / 60_000;
                if minutes < 60 {
                    platform::paint("33", &format!("{minutes}m remaining"))
                } else {
                    platform::paint("90", &format!("{}h remaining", (minutes + 30) / 60))
                }
            } else {
                platform::paint("31", "expired")
            };
            println!(
                "  {bullet} {} / {}",
                platform::display(&credential.account_name),
                platform::display(&credential.role_name)
            );
            platform::key_value("Profile", &platform::display(&credential.profile_name), 4);
            platform::key_value("Account ID", &platform::display(&credential.account_id), 4);
            platform::key_value("Expires", &expiry, 4);
            println!();
        }
    }
    Ok(0)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    session_name: String,
    account_name: String,
    account_id: String,
    role_name: String,
    region: String,
    profile_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expiration: Option<String>,
}

impl Identity {
    fn resolve_region(&mut self, context: &Context, region: Option<String>) -> Result<()> {
        self.region = match region {
            Some(region) => region,
            None => context
                .storage
                .session(&self.session_name)?
                .map_or_else(|| "unknown".to_owned(), |session| session.default_region),
        };
        Ok(())
    }

    fn print(&self) {
        let label = |value| platform::paint("38;2;107;114;128", value);
        println!(
            "{}  {}",
            label("Session"),
            platform::display(&self.session_name)
        );
        println!(
            "{}  {} {}",
            label("Account"),
            platform::display(&self.account_name),
            platform::paint("2", &platform::display(&self.account_id))
        );
        println!(
            "{}     {}",
            label("Role"),
            platform::display(&self.role_name)
        );
        println!("{}   {}", label("Region"), platform::display(&self.region));
        if !self.profile_name.is_empty() && self.profile_name != "default" {
            println!(
                "{}  {}",
                label("Profile"),
                platform::display(&self.profile_name)
            );
        }
        println!();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Profiles {
    #[serde(skip_serializing_if = "Option::is_none")]
    access_set: Option<String>,
    profiles: Vec<Identity>,
}

pub fn whoami(context: &Context, json: bool) -> Result<i32> {
    let (access_set, active_profiles) = match context.credentials.current_selection()? {
        None => {
            if json {
                println!("null");
            } else {
                platform::info("No AWS credentials currently configured.");
                platform::info("Run 'awsesh' to configure your AWS credentials.");
            }
            return Ok(0);
        }
        Some(CurrentCredentialSelection::Single { credential }) => {
            let mut identity = Identity {
                session_name: credential.session_name,
                account_name: credential.account_name,
                account_id: credential.account_id,
                role_name: credential.role_name,
                profile_name: credential.profile_name,
                region: String::new(),
                expiration: None,
            };
            identity.resolve_region(context, credential.region)?;
            if json {
                platform::json(&identity)?;
            } else {
                println!();
                identity.print();
            }
            return Ok(0);
        }
        Some(CurrentCredentialSelection::AccessSet {
            name,
            active_profiles,
            ..
        }) => (Some(name), active_profiles),
        Some(CurrentCredentialSelection::Profiles { active_profiles }) => (None, active_profiles),
    };
    let profiles = active_profiles
        .into_iter()
        .map(|credential| {
            let mut identity = Identity {
                session_name: credential.session_name,
                account_name: credential.account_name,
                account_id: credential.account_id,
                role_name: credential.role_name,
                profile_name: credential.profile_name,
                region: String::new(),
                expiration: Some(credential.expiration),
            };
            identity.resolve_region(context, credential.region)?;
            Ok(identity)
        })
        .collect::<Result<Vec<_>>>()?;

    if json {
        platform::json(&Profiles {
            access_set,
            profiles,
        })?;
    } else {
        let (heading, value) = match access_set {
            Some(name) => ("Access set", platform::display(&name)),
            None => ("Active profiles", profiles.len().to_string()),
        };
        println!(
            "\n{}  {value}\n",
            platform::paint("38;2;107;114;128", heading)
        );
        for profile in profiles {
            profile.print();
        }
    }
    Ok(0)
}

pub fn open_default(context: &Context) -> Result<i32> {
    let active = context.credentials.list_active_credentials()?;
    let Some(credential) = active
        .iter()
        .find(|credential| credential.is_default)
        .or_else(|| {
            active
                .iter()
                .find(|credential| credential.profile_name == "default")
        })
    else {
        let status = platform::failure("No active credentials found for profile 'default'.");
        platform::info("Run 'awsesh set' to configure credentials for the default profile.");
        return Ok(status);
    };
    let Some(session) = context.storage.session(&credential.session_name)? else {
        let status = platform::failure(&format!(
            "SSO session '{}' not found.",
            platform::display(&credential.session_name)
        ));
        platform::info("Run 'awsesh sessions' to see available sessions.");
        return Ok(status);
    };
    let url = AwsClient::new(session.sso_region)?.get_account_url(
        &credential.account_id,
        &session.start_url,
        &credential.role_name,
    );
    open_console(&url, false);
    Ok(0)
}

pub fn open_console(url: &str, quiet: bool) {
    if quiet {
        eprintln!("Opening AWS console in browser...");
    } else {
        platform::info("Opening AWS console in browser...");
    }
    if platform::open_browser(url) {
        if quiet {
            eprintln!("Browser opened successfully!");
        } else {
            platform::success("Browser opened successfully!");
        }
    } else {
        let output = format!("  {}", platform::display(url));
        if quiet {
            eprintln!("Could not open a browser — open this URL manually:\n{output}");
        } else {
            platform::info("Could not open a browser — open this URL manually:");
            println!("{output}");
        }
    }
}
