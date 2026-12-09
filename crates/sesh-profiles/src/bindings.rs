use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileBinding {
    pub alias: String,
    pub session_name: String,
    pub account_id: String,
    pub role_name: String,
}

impl ProfileBinding {
    pub(crate) fn from_value(value: Value) -> Result<Self, Error> {
        let binding: Self = serde_json::from_value(value).map_err(|_| Error::InvalidBinding)?;
        binding.validate()?;
        Ok(binding)
    }

    pub fn validate(&self) -> Result<(), Error> {
        let alias = &self.alias;
        if !(1..=128).contains(&alias.len())
            || !alias
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(Error::InvalidAlias);
        }
        if alias.eq_ignore_ascii_case("default") || alias == "__proto__" {
            return Err(Error::ReservedAlias(alias.clone()));
        }
        if self
            .session_name
            .trim_matches(is_javascript_whitespace)
            .is_empty()
        {
            return Err(Error::SessionNameRequired(alias.clone()));
        }
        if self.account_id.len() != 12 || !self.account_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(Error::InvalidAccount(alias.clone()));
        }
        if !(1..=64).contains(&self.role_name.len())
            || !self
                .role_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_+=,.@-".contains(&byte))
        {
            return Err(Error::InvalidRole(alias.clone()));
        }
        Ok(())
    }
}

pub(crate) fn is_javascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t'..='\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// Read a JSON profile array, ignoring extra fields as the TypeScript SDK does.
pub fn read_profile_bindings(
    value: Value,
    allow_empty: bool,
) -> Result<Vec<ProfileBinding>, Error> {
    let Value::Array(values) = value else {
        return Err(Error::ProfilesRequired);
    };
    require_profiles(&values, allow_empty)?;
    let profiles = values
        .into_iter()
        .map(ProfileBinding::from_value)
        .collect::<Result<Vec<_>, _>>()?;
    validate_unique_aliases(&profiles)?;
    Ok(profiles)
}

pub fn validate_profile_bindings(
    profiles: &[ProfileBinding],
    allow_empty: bool,
) -> Result<(), Error> {
    require_profiles(profiles, allow_empty)?;
    profiles.iter().try_for_each(ProfileBinding::validate)?;
    validate_unique_aliases(profiles)
}

fn require_profiles<T>(profiles: &[T], allow_empty: bool) -> Result<(), Error> {
    if profiles.is_empty() && !allow_empty {
        return Err(Error::ProfilesRequired);
    }
    Ok(())
}

fn validate_unique_aliases(profiles: &[ProfileBinding]) -> Result<(), Error> {
    let mut aliases = HashSet::new();
    for profile in profiles {
        if !aliases.insert(&profile.alias) {
            return Err(Error::DuplicateAlias(profile.alias.clone()));
        }
    }
    Ok(())
}

/// Allow a replacement to reduce legacy duplicates if every remaining duplicate binding is unchanged.
pub fn validate_unique_profile_accounts(
    profiles: &[ProfileBinding],
    previous: &[ProfileBinding],
) -> Result<(), Error> {
    let mut accounts = HashSet::new();
    let mut duplicates = HashSet::new();
    let mut first_duplicate = None;
    for profile in profiles {
        if !accounts.insert(&profile.account_id) {
            first_duplicate.get_or_insert(&profile.account_id);
            duplicates.insert(&profile.account_id);
        }
    }
    let Some(account_id) = first_duplicate else {
        return Ok(());
    };

    let previous_accounts: HashSet<_> =
        previous.iter().map(|profile| &profile.account_id).collect();
    let duplicate_count = profiles.len() - accounts.len();
    let previous_duplicate_count = previous.len() - previous_accounts.len();
    if duplicate_count < previous_duplicate_count
        && profiles
            .iter()
            .all(|profile| !duplicates.contains(&profile.account_id) || previous.contains(profile))
    {
        return Ok(());
    }

    let aliases = profiles
        .iter()
        .filter(|profile| &profile.account_id == account_id)
        .map(|profile| profile.alias.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(Error::DuplicateAccount {
        account_id: account_id.clone(),
        aliases,
    })
}
