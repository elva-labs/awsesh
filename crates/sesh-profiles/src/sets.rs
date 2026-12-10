use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::future::Future;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::try_join_all;
use regex::Regex;
use serde::Serialize;
use tempfile::Builder;

use crate::bindings::is_javascript_whitespace;
use crate::{AccessError, Error, ProfileBinding, validate_profile_bindings};

static REGION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z]{2}(?:-[a-z]+)+-[0-9]+$").expect("valid region pattern"));
static UNSUPPORTED_COMMAND_CHARACTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["\p{C}$`%!]"#).expect("valid command character pattern"));

const INHERITED_CREDENTIAL_VARIABLES: &[&str] = &[
    "AWS_PROFILE",
    "AWS_DEFAULT_PROFILE",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_ARN",
    "AWS_ROLE_SESSION_NAME",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_CREDENTIAL_FILE",
    "AWS_CONFIG_FILE",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AWS_SDK_LOAD_CONFIG",
    "AWS_EC2_METADATA_DISABLED",
    "BOTO_CONFIG",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SsoSession {
    pub name: String,
    pub start_url: String,
    pub sso_region: String,
    pub default_region: String,
    pub is_china: Option<bool>,
}

pub struct SsoToken {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

pub struct RoleCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: DateTime<Utc>,
}

/// Caller-owned SSO storage and credential retrieval. The library never initiates a login.
pub trait ProfileSessionAccess {
    fn get_session(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<Option<SsoSession>, AccessError>> + Send;

    fn get_token(
        &self,
        start_url: &str,
    ) -> impl Future<Output = Result<Option<SsoToken>, AccessError>> + Send;

    fn get_role_credentials(
        &self,
        session: &SsoSession,
        token: &str,
        account_id: &str,
        role_name: &str,
    ) -> impl Future<Output = Result<RoleCredentials, AccessError>> + Send;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ResolvedProfile {
    #[serde(flatten)]
    pub binding: ProfileBinding,
    pub region: String,
}

/// Serialize to stdout as JSON when serving a `credential_process` invocation.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CredentialProcessOutput {
    version: u8,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: String,
}

pub struct EnvironmentOptions<'a> {
    /// Command prefix as separate words. The opaque binding is appended as the last argument.
    pub credential_command: &'a [&'a str],
    /// Replacement base environment. `None` takes a snapshot of the current process environment.
    pub env: Option<&'a BTreeMap<OsString, OsString>>,
    /// Parent for scoped files. `None` uses the operating system's temporary directory.
    pub temp_parent: Option<&'a Path>,
}

impl<'a> EnvironmentOptions<'a> {
    pub fn new(credential_command: &'a [&'a str]) -> Self {
        Self {
            credential_command,
            env: None,
            temp_parent: None,
        }
    }
}

pub struct ProcessEnvironment {
    variables: BTreeMap<OsString, OsString>,
}

impl ProcessEnvironment {
    pub fn variables(&self) -> &BTreeMap<OsString, OsString> {
        &self.variables
    }

    /// Replace the child's environment so removed credentials cannot be inherited.
    pub fn apply_to(&self, command: &mut Command) {
        command.env_clear().envs(&self.variables);
    }
}

pub struct ProfileSets<A> {
    access: A,
}

impl<A: ProfileSessionAccess> ProfileSets<A> {
    pub fn new(access: A) -> Self {
        Self { access }
    }

    /// Validate bindings and resolve their regions without reading tokens or role credentials.
    pub async fn resolve(
        &self,
        profiles: &[ProfileBinding],
    ) -> Result<Vec<ResolvedProfile>, Error> {
        validate_profile_bindings(profiles, false)?;
        try_join_all(profiles.iter().map(|binding| async {
            let session = self.session_for(binding).await?;
            if !REGION.is_match(&session.default_region) {
                return Err(Error::InvalidRegion(session.name));
            }
            Ok(ResolvedProfile {
                binding: binding.clone(),
                region: session.default_region,
            })
        }))
        .await
    }

    /// Decode a generated binding and retrieve fresh role credentials using the cached SSO token.
    pub async fn credential_process(
        &self,
        binding: &str,
    ) -> Result<CredentialProcessOutput, Error> {
        let decoder = if binding.ends_with('=') {
            &URL_SAFE
        } else {
            &URL_SAFE_NO_PAD
        };
        let decoded = decoder
            .decode(binding)
            .map_err(Error::InvalidBindingEncoding)?;
        self.credential_process_value(serde_json::from_slice(&decoded)?)
            .await
    }

    /// Resolve a decoded binding supplied by a host with its own JSON decoder.
    pub async fn credential_process_value(
        &self,
        binding: serde_json::Value,
    ) -> Result<CredentialProcessOutput, Error> {
        let profile = ProfileBinding::from_value(binding)?;
        let session = self.session_for(&profile).await?;
        let token = self.access.get_token(&session.start_url).await?;
        let Some(token) =
            token.filter(|token| token.expires_at > DateTime::<Utc>::from(SystemTime::now()))
        else {
            return Err(Error::LoginRequired {
                alias: profile.alias,
                session: session.name,
            });
        };
        let credentials = match self
            .access
            .get_role_credentials(
                &session,
                &token.token,
                &profile.account_id,
                &profile.role_name,
            )
            .await
        {
            Err(AccessError::Unauthorized) => {
                return Err(Error::LoginRejected {
                    alias: profile.alias,
                    session: session.name,
                });
            }
            result => result?,
        };
        if credentials.access_key_id.is_empty()
            || credentials.secret_access_key.is_empty()
            || credentials.session_token.is_empty()
            || credentials.expiration <= DateTime::<Utc>::from(SystemTime::now())
        {
            return Err(Error::InvalidCredentials(profile.alias));
        }
        Ok(CredentialProcessOutput {
            version: 1,
            access_key_id: credentials.access_key_id,
            secret_access_key: credentials.secret_access_key,
            session_token: credentials.session_token,
            expiration: credentials
                .expiration
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        })
    }

    /// Generate AWS config text with one `credential_process` per resolved profile.
    pub async fn render_config(
        &self,
        profiles: &[ProfileBinding],
        credential_command: &[&str],
    ) -> Result<String, Error> {
        if credential_command.is_empty() {
            return Err(Error::CommandRequired);
        }
        let command = credential_command
            .iter()
            .map(|part| quote_command_part(part))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        let resolved = self.resolve(profiles).await?;
        let sections = resolved
            .into_iter()
            .map(|profile| {
                let binding = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&profile.binding)?);
                Ok(format!(
                    "[profile {}]\nregion = {}\ncredential_process = {command} {binding}\n",
                    profile.binding.alias, profile.region,
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(sections.join("\n"))
    }

    /// Run with private config and empty credentials files. Wait for all children in `run`:
    /// the files are removed when the callback completes or the future is dropped.
    pub async fn with_environment<T, F>(
        &self,
        profiles: &[ProfileBinding],
        options: EnvironmentOptions<'_>,
        run: impl FnOnce(ProcessEnvironment) -> F,
    ) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        let config = self
            .render_config(profiles, options.credential_command)
            .await?;
        let mut builder = Builder::new();
        builder.prefix("awsesh-profiles-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = match options.temp_parent {
            Some(parent) => builder.tempdir_in(parent)?,
            None => builder.tempdir()?,
        };
        let result = async {
            let config_file = directory.path().join("config");
            let credentials_file = directory.path().join("credentials");
            write_private_file(&config_file, config.as_bytes())?;
            write_private_file(&credentials_file, b"")?;

            let mut variables = options
                .env
                .cloned()
                .unwrap_or_else(|| env::vars_os().collect());
            variables.retain(|name, _| {
                !name.to_str().is_some_and(|name| {
                    INHERITED_CREDENTIAL_VARIABLES
                        .iter()
                        .any(|variable| variable.eq_ignore_ascii_case(name))
                })
            });
            variables.extend([
                ("AWS_CONFIG_FILE".into(), config_file.into_os_string()),
                (
                    "AWS_SHARED_CREDENTIALS_FILE".into(),
                    credentials_file.clone().into_os_string(),
                ),
                ("AWS_SDK_LOAD_CONFIG".into(), "1".into()),
                ("AWS_EC2_METADATA_DISABLED".into(), "true".into()),
                ("BOTO_CONFIG".into(), credentials_file.into_os_string()),
            ]);
            run(ProcessEnvironment { variables }).await
        }
        .await;
        match directory.close() {
            Ok(()) => result,
            Err(error) if error.kind() == io::ErrorKind::NotFound => result,
            Err(error) => Err(error.into()),
        }
    }

    async fn session_for(&self, profile: &ProfileBinding) -> Result<SsoSession, Error> {
        self.access
            .get_session(&profile.session_name)
            .await?
            .ok_or_else(|| Error::SessionNotFound {
                session: profile.session_name.clone(),
                alias: profile.alias.clone(),
            })
    }
}

fn quote_command_part(part: &str) -> Result<String, Error> {
    let unsupported_backslash = if cfg!(windows) {
        part.ends_with('\\')
    } else {
        part.contains('\\')
    };
    if part.is_empty()
        || UNSUPPORTED_COMMAND_CHARACTER.is_match(part)
        || part
            .chars()
            .zip(part.chars().skip(1))
            .any(|(before, after)| is_javascript_whitespace(before) && matches!(after, ';' | '#'))
        || unsupported_backslash
    {
        return Err(Error::InvalidCommand);
    }
    Ok(format!("\"{part}\""))
}

fn write_private_file(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(content)
}
