use chrono::SecondsFormat;
use sesh_credentials::RoleCredentials;
use std::{env, ffi::OsStr, io, path::Path};

/// The metadata and credentials exported by individual-role eval.
pub struct RoleEnvironment<'a> {
    pub profile_name: &'a str,
    pub account_id: &'a str,
    pub account_name: &'a str,
    pub role_name: &'a str,
    pub session_name: &'a str,
    pub region: &'a str,
    pub credentials: &'a RoleCredentials,
}

impl RoleEnvironment<'_> {
    /// Write newline-delimited exports using the syntax of the configured shell.
    pub fn write(&self, mut output: impl io::Write) -> io::Result<()> {
        let fish = env::var_os("SHELL")
            .is_some_and(|shell| Path::new(&shell).file_name() == Some(OsStr::new("fish")));
        let expiration = self
            .credentials
            .expiration
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        for (name, value) in [
            ("AWS_PROFILE", self.profile_name),
            ("AWSESH_ACCOUNT_ID", self.account_id),
            ("AWSESH_ACCOUNT_NAME", self.account_name),
            ("AWSESH_ROLE_NAME", self.role_name),
            ("AWSESH_SESSION_NAME", self.session_name),
            ("AWS_REGION", self.region),
            ("AWS_ACCESS_KEY_ID", &self.credentials.access_key_id),
            ("AWS_SECRET_ACCESS_KEY", &self.credentials.secret_access_key),
            ("AWS_SESSION_TOKEN", &self.credentials.session_token),
            ("AWS_SESSION_EXPIRATION", &expiration),
        ] {
            if fish {
                let quoted = value.replace('\\', "\\\\").replace('\'', "\\'");
                writeln!(output, "set -gx {name} '{quoted}'")?;
            } else {
                let quoted = value.replace('\'', "'\"'\"'");
                writeln!(output, "export {name}='{quoted}'")?;
            }
        }
        Ok(())
    }
}
