use super::{
    AccountView, Settings,
    storage::{Storage, json_files, read_json},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::{collections::HashSet, io, path::Path};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AccessSet {
    pub name: String,
    pub profiles: Vec<AccessProfile>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessProfile {
    pub alias: String,
    pub session_name: String,
    pub account_id: String,
    pub role_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_name: Option<String>,
}

impl Storage<'_> {
    pub(super) fn access_sets(
        &self,
        cached_views: Option<&BTreeMap<String, AccountView>>,
    ) -> Result<Vec<AccessSet>, String> {
        let directory = self.config.join("profile-groups");
        let mut files = match json_files(&directory, false) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        files.sort_unstable();
        let mut sets = Vec::new();
        let mut names = Settings::new();
        for file in files
            .iter()
            .filter(|file| file.to_string_lossy().starts_with("group-"))
        {
            let mut set = read_set(&directory, file)?;
            for profile in &mut set.profiles {
                let accounts = names
                    .entry(profile.session_name.clone())
                    .or_insert_with(|| {
                        if let Some(view) =
                            cached_views.and_then(|views| views.get(&profile.session_name))
                        {
                            view.accounts
                                .iter()
                                .filter(|account| !account.name.is_empty())
                                .map(|account| (account.account_id.clone(), account.name.clone()))
                                .collect()
                        } else {
                            self.account_names(&profile.session_name)
                        }
                    });
                profile.account_name = accounts.get(&profile.account_id).cloned();
            }
            sets.push(set);
        }
        Ok(sets)
    }

    fn account_names(&self, session: &str) -> Settings<String> {
        let cache = self.account_cache(session);
        cache
            .as_ref()
            .and_then(|value| value["accounts"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|account| {
                let id = account["accountId"].as_str()?;
                let name = account["name"].as_str()?;
                (!name.is_empty()).then(|| (id.to_owned(), name.to_owned()))
            })
            .collect()
    }
}

fn read_set(directory: &Path, file: &Path) -> Result<AccessSet, String> {
    let value: Value = read_json(&directory.join(file)).map_err(|error| error.to_string())?;
    let invalid_file = || format!("Invalid access set file: {}", file.display());
    let name = value["name"].as_str().ok_or_else(invalid_file)?;
    if !valid_alias(name) || name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Err("Access set names may use lowercase letters, digits, hyphens and underscores (up to 128 characters)".into());
    }
    if file != Path::new(&format!("group-{name}.json")) || value.get("profiles").is_none() {
        return Err(invalid_file());
    }
    let profiles = value["profiles"]
        .as_array()
        .ok_or("At least one profile is required")?;
    let profiles = profiles
        .iter()
        .map(read_profile)
        .collect::<Result<Vec<_>, _>>()?;
    let mut aliases = HashSet::new();
    for profile in &profiles {
        if !aliases.insert(&profile.alias) {
            return Err(format!("Duplicate profile alias: {}", profile.alias));
        }
    }
    Ok(AccessSet {
        name: name.to_owned(),
        profiles,
    })
}

fn read_profile(value: &Value) -> Result<AccessProfile, String> {
    let invalid = "A profile requires an alias, SSO session name, account ID and role name";
    let alias = value["alias"].as_str().ok_or(invalid)?;
    let session_name = value["sessionName"].as_str().ok_or(invalid)?;
    let account_id = value["accountId"].as_str().ok_or(invalid)?;
    let role_name = value["roleName"].as_str().ok_or(invalid)?;
    if !valid_alias(alias) {
        return Err("Profile aliases may use letters, digits, hyphens and underscores (up to 128 characters)".into());
    }
    if alias.eq_ignore_ascii_case("default") || alias == "__proto__" {
        return Err(format!("Reserved profile alias: {alias}"));
    }
    if session_name
        .trim_matches(|character: char| {
            (character.is_whitespace() && character != '\u{85}') || character == '\u{feff}'
        })
        .is_empty()
    {
        return Err(format!("Profile {alias} requires an SSO session name"));
    }
    if account_id.len() != 12 || !account_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "Profile {alias} requires a 12-digit AWS account ID"
        ));
    }
    if !(1..=64).contains(&role_name.len())
        || !role_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_+=,.@-".contains(&byte))
    {
        return Err(format!("Profile {alias} requires a valid IAM role name"));
    }
    Ok(AccessProfile {
        alias: alias.to_owned(),
        session_name: session_name.to_owned(),
        account_id: account_id.to_owned(),
        role_name: role_name.to_owned(),
        account_name: None,
    })
}

fn valid_alias(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}
