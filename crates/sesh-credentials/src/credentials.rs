use crate::filesystem::{
    FileChange, canonicalize, create_dir, io_error, lock_file, parent, read_if_present,
    regular_file, rollback,
};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: DateTime<Utc>,
}

#[derive(Clone, Copy)]
pub struct NamedProfile<'a> {
    pub profile_name: &'a str,
    pub credentials: &'a RoleCredentials,
    pub region: Option<&'a str>,
}

pub struct Credentials;

impl Credentials {
    pub fn list_profiles(aws_dir: &Path) -> Result<Vec<String>> {
        let contents = read_aws_file(&aws_dir.join("credentials"))?.unwrap_or_default();
        let mut names = HashSet::new();
        Ok(sections(&contents)
            .filter_map(|(name, _)| names.insert(name.clone()).then_some(name))
            .collect())
    }

    /// `targets` maps each requested alias to whether Sesh already tracks it
    /// for the same binding.
    pub fn check_named_profiles(aws_dir: &Path, targets: &HashMap<String, bool>) -> Result<()> {
        let contents = read_aws_file(&aws_dir.join("credentials"))?;
        check_collisions(aws_dir, contents.as_deref(), targets)
    }

    pub fn write(aws_dir: &Path, profile: NamedProfile<'_>) -> Result<()> {
        Self::write_profiles(aws_dir, &[profile], None, || Ok(()))
    }

    /// Replace sections in one write. If `commit` returns an error, restore
    /// the previous contents. The callback runs under the file lock and
    /// cannot reenter an operation that writes the same file.
    pub fn write_profiles(
        aws_dir: &Path,
        profiles: &[NamedProfile<'_>],
        targets: Option<&HashMap<String, bool>>,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        for profile in profiles {
            validate_profile(*profile)?;
        }
        create_dir(aws_dir)?;
        edit(aws_dir, commit, |original| {
            if let Some(targets) = targets {
                check_collisions(aws_dir, original, targets)?;
            }
            let original = original.unwrap_or_default();
            if profiles.len() == 1 {
                let p = profiles[0];
                let updated = sesh_blood::ini_replace_profile(
                    original,
                    p.profile_name.as_bytes(),
                    p.credentials.access_key_id.as_bytes(),
                    p.credentials.secret_access_key.as_bytes(),
                    p.credentials.session_token.as_bytes(),
                    p.region.unwrap_or("").as_bytes(),
                    false,
                );
                return Ok(Some(updated));
            }
            let newline = if original.windows(2).any(|bytes| bytes == b"\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let replacements = profiles
                .iter()
                .map(|profile| (profile.profile_name, serialize(*profile, newline)))
                .collect();
            Ok(Some(replace_sections(original, replacements, newline)))
        })
    }

    pub fn remove_profile(aws_dir: &Path, profile_name: &str) -> Result<()> {
        Self::remove_profiles(aws_dir, [profile_name], || Ok(()))
    }

    /// Remove all occurrences of the requested profiles and commit under
    /// the same rules as [`Self::write_profiles`].
    pub fn remove_profiles<'a>(
        aws_dir: &Path,
        profile_names: impl IntoIterator<Item = &'a str>,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let replacements: IndexMap<_, _> = profile_names
            .into_iter()
            .map(|name| (name, String::new()))
            .collect();
        if replacements.is_empty() || !credentials_exist(aws_dir)? {
            return commit();
        }
        edit(aws_dir, commit, |original| {
            let Some(original) = original else {
                return Ok(None);
            };
            let updated = if replacements.len() == 1 {
                let name = *replacements.keys().next().unwrap();
                sesh_blood::ini_replace_profile(
                    original,
                    name.as_bytes(),
                    b"",
                    b"",
                    b"",
                    b"",
                    true,
                )
            } else {
                replace_sections(original, replacements, "\n")
            };
            Ok((updated != original).then_some(updated))
        })
    }
}

fn credentials_exist(aws_dir: &Path) -> Result<bool> {
    let path = aws_dir.join("credentials");
    match fs::metadata(&path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(&path, error)),
    }
}

fn resolve_target(path: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(_) => canonicalize(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Ok(canonicalize(parent(path))?.join("credentials"))
        }
        Err(error) => Err(io_error(path, error)),
    }
}

fn read_aws_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::canonicalize(path) {
        Ok(target) => read_if_present(&target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(path, error)),
    }
}

fn edit(
    aws_dir: &Path,
    commit: impl FnOnce() -> Result<()>,
    update: impl FnOnce(Option<&[u8]>) -> Result<Option<Vec<u8>>>,
) -> Result<()> {
    let path = aws_dir.join("credentials");
    let target = resolve_target(&path)?;
    regular_file(&target)?;
    let _lock = lock_file(&target)?;
    if resolve_target(&path)? != target {
        return Err(Error::Conflict(
            "AWS credentials file changed during the operation".into(),
        ));
    }
    let original = read_if_present(&target)?;
    let Some(updated) = update(original.as_deref())? else {
        return commit();
    };
    if resolve_target(&path)? != target {
        return Err(Error::Conflict(
            "AWS credentials file changed during the operation".into(),
        ));
    }
    let change = FileChange::apply(target, original, updated)?;
    commit().map_err(|error| rollback(error, vec![change]))
}

static PROFILE_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mR)^[\t ]*\[([^\]\r\n]+)\][\t ]*(?:[;#][^\r\n]*)?$")
        .expect("valid profile header expression")
});

pub(crate) fn trim(value: &str) -> &str {
    value.trim_matches(ini_whitespace)
}

fn ini_whitespace(character: char) -> bool {
    character == '\u{feff}' || (character != '\u{0085}' && character.is_whitespace())
}

fn sections(contents: &[u8]) -> impl Iterator<Item = (String, usize)> + '_ {
    PROFILE_HEADER
        .captures_iter(contents)
        .filter_map(|capture| {
            let header = capture.get(0)?;
            let name = capture.get(1)?;
            Some((
                trim(&String::from_utf8_lossy(name.as_bytes())).to_owned(),
                header.start(),
            ))
        })
}

fn check_collisions(
    aws_dir: &Path,
    contents: Option<&[u8]>,
    targets: &HashMap<String, bool>,
) -> Result<()> {
    let config = read_aws_file(&aws_dir.join("config"))?.unwrap_or_default();
    for (name, _) in sections(contents.unwrap_or_default()) {
        if targets.get(&name) == Some(&false) {
            return Err(Error::Conflict(format!(
                "AWS credentials profile {name} already exists and is not tracked for this access set member"
            )));
        }
    }
    for (name, _) in sections(&config) {
        let Some(profile) = name.strip_prefix("profile").filter(|rest| {
            rest.starts_with(ini_whitespace) && !rest.trim_start_matches(ini_whitespace).is_empty()
        }) else {
            continue;
        };
        let profile = profile.trim_start_matches(ini_whitespace);
        let profile = profile
            .strip_prefix('\'')
            .and_then(|inner| inner.strip_suffix('\''))
            .or_else(|| {
                profile
                    .strip_prefix('"')
                    .and_then(|inner| inner.strip_suffix('"'))
            })
            .unwrap_or(profile);
        if targets.contains_key(profile) {
            return Err(Error::Conflict(format!(
                "AWS config profile {profile} already exists"
            )));
        }
    }
    Ok(())
}

fn invalid_ini_value(value: &str) -> bool {
    value.contains(['\0', '\r', '\n', '\u{2028}', '\u{2029}'])
}

pub(crate) fn validate_profile(profile: NamedProfile<'_>) -> Result<()> {
    let name = profile.profile_name;
    if name.is_empty() || trim(name) != name || name.contains(']') || invalid_ini_value(name) {
        return Err(Error::Invalid("Invalid CLI profile name".into()));
    }
    let credentials = profile.credentials;
    if [
        &credentials.access_key_id,
        &credentials.secret_access_key,
        &credentials.session_token,
    ]
    .into_iter()
    .any(|value| trim(value).is_empty() || invalid_ini_value(value))
    {
        return Err(Error::Invalid("SSO returned invalid credentials".into()));
    }
    if profile.region.is_some_and(invalid_ini_value) {
        return Err(Error::Invalid("Invalid AWS region".into()));
    }
    Ok(())
}

fn serialize(profile: NamedProfile<'_>, newline: &str) -> String {
    let credentials = profile.credentials;
    let mut lines = vec![
        format!("[{}]", profile.profile_name),
        format!("aws_access_key_id = {}", credentials.access_key_id),
        format!("aws_secret_access_key = {}", credentials.secret_access_key),
        format!("aws_session_token = {}", credentials.session_token),
    ];
    if let Some(region) = profile.region.filter(|region| !region.is_empty()) {
        lines.push(format!("region = {region}"));
    }
    lines.extend([String::new(), String::new()]);
    lines.join(newline)
}

fn replace_sections(
    original: &[u8],
    mut replacements: IndexMap<&str, String>,
    newline: &str,
) -> Vec<u8> {
    let mut sections = sections(original).peekable();
    let first = sections
        .peek()
        .map_or(original.len(), |(_, offset)| *offset);
    let mut updated = original[..first].to_vec();
    while let Some((name, offset)) = sections.next() {
        if let Some(replacement) = replacements.get_mut(name.as_str()) {
            updated.extend_from_slice(replacement.as_bytes());
            replacement.clear();
        } else {
            let end = sections
                .peek()
                .map_or(original.len(), |(_, offset)| *offset);
            updated.extend_from_slice(&original[offset..end]);
        }
    }
    for (_, replacement) in replacements {
        if !replacement.is_empty() {
            if !updated.is_empty() && !updated.ends_with(b"\n") {
                updated.extend_from_slice(newline.as_bytes());
            }
            updated.extend_from_slice(replacement.as_bytes());
        }
    }
    updated
}
