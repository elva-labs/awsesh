use crate::{AwsClient, Error, protocol};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::PathBuf};

/// Environment values used by the SSO endpoint and HTTP transport.
#[derive(Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct Environment(BTreeMap<String, String>);

#[derive(Clone, Copy)]
pub enum Service {
    Oidc,
    Portal,
}

impl Service {
    fn identifier(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Oidc => ("sso_oidc", "AWS_ENDPOINT_URL_SSO_OIDC", "oidc"),
            Self::Portal => ("sso", "AWS_ENDPOINT_URL_SSO", "portal.sso"),
        }
    }
}

impl Environment {
    pub fn from_process() -> Self {
        Self(
            std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                })
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    fn proxy(&self) -> protocol::ProxySettings {
        let value = |upper, lower| {
            self.get(lower)
                .or_else(|| self.get(upper))
                .map(str::to_owned)
        };
        protocol::ProxySettings {
            http: value("HTTP_PROXY", "http_proxy"),
            https: value("HTTPS_PROXY", "https_proxy"),
            all: value("ALL_PROXY", "all_proxy"),
            exclude: value("NO_PROXY", "no_proxy"),
        }
    }

    fn config_path(&self) -> Option<PathBuf> {
        if let Some(path) = self.get("AWS_CONFIG_FILE") {
            return Some(path.into());
        }
        self.get(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| PathBuf::from(home).join(".aws").join("config"))
    }

    /// Resolve service endpoints and client transport from AWS environment and shared config.
    pub fn client(&self, region: &str, service: Service) -> Result<AwsClient, Error> {
        let config = self
            .config_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();
        let sections = sections(&config);
        let profile_name = self.get("AWS_PROFILE").unwrap_or("default");
        let profile = sections
            .get(&format!("profile {profile_name}"))
            .or_else(|| {
                (profile_name == "default")
                    .then(|| sections.get("default"))
                    .flatten()
            });
        let setting = |environment, property| {
            self.get(environment)
                .or_else(|| profile.and_then(|profile| profile.get(property).copied()))
        };
        let (service_key, endpoint_variable, host) = service.identifier();
        let endpoint = if flag(setting(
            "AWS_IGNORE_CONFIGURED_ENDPOINT_URLS",
            "ignore_configured_endpoint_urls",
        ))? {
            None
        } else {
            let services = profile
                .and_then(|section| section.get("services"))
                .and_then(|group| sections.get(&format!("services {group}")));
            self.get(endpoint_variable)
                .or_else(|| self.get("AWS_ENDPOINT_URL"))
                .or_else(|| {
                    services.and_then(|services| {
                        services
                            .get(&format!("{service_key}.endpoint_url"))
                            .copied()
                    })
                })
                .or_else(|| profile.and_then(|profile| profile.get("endpoint_url").copied()))
        };
        let (region, legacy_fips) = region
            .strip_prefix("fips-")
            .or_else(|| region.strip_suffix("-fips"))
            .map_or((region, false), |region| (region, true));
        let fips = legacy_fips || flag(setting("AWS_USE_FIPS_ENDPOINT", "use_fips_endpoint"))?;
        let dual_stack = flag(setting(
            "AWS_USE_DUALSTACK_ENDPOINT",
            "use_dualstack_endpoint",
        ))?;
        let endpoint = match endpoint {
            Some(_) if fips => {
                return Err(Error::Configuration(
                    "Invalid Configuration: FIPS and custom endpoint are not supported",
                ));
            }
            Some(_) if dual_stack => {
                return Err(Error::Configuration(
                    "Invalid Configuration: Dualstack and custom endpoint are not supported",
                ));
            }
            Some(endpoint) => endpoint.to_owned(),
            None => endpoint_url(region, host, fips, dual_stack)?,
        };
        let max_attempts = match setting("AWS_MAX_ATTEMPTS", "max_attempts") {
            Some(value) => value
                .parse::<u32>()
                .ok()
                .filter(|attempts| *attempts > 0)
                .ok_or(Error::Configuration(
                    "AWS_MAX_ATTEMPTS must be a positive integer",
                ))?,
            None => 3,
        };
        let mut transport = protocol::TransportOptions {
            max_attempts,
            proxy: self.proxy(),
            accept_invalid_certs: self.get("NODE_TLS_REJECT_UNAUTHORIZED") == Some("0"),
            ..Default::default()
        };
        let certificates = [
            setting("AWS_CA_BUNDLE", "ca_bundle"),
            self.get("NODE_EXTRA_CA_CERTS"),
            self.get("SSL_CERT_FILE"),
        ];
        for path in certificates.into_iter().flatten() {
            let pem = fs::read(path)
                .map_err(|_| Error::Configuration("Could not read the configured SSO CA bundle"))?;
            transport.ca_certificates.extend(
                reqwest::Certificate::from_pem_bundle(&pem)
                    .map_err(|_| Error::Configuration("Invalid SSO CA bundle"))?,
            );
        }
        AwsClient::with_transport(region, &endpoint, &endpoint, transport)
    }
}

fn flag(value: Option<&str>) -> Result<bool, Error> {
    match value {
        Some("true") => Ok(true),
        None | Some("false") => Ok(false),
        Some(_) => Err(Error::Configuration(
            "Invalid AWS boolean setting: expected true or false",
        )),
    }
}

fn endpoint_url(region: &str, host: &str, fips: bool, dual_stack: bool) -> Result<String, Error> {
    if region.is_empty()
        || region.len() > 63
        || !region
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::InvalidRegion(region.into()));
    }
    let suffix = if dual_stack {
        protocol::dual_stack_dns_suffix(region)
    } else {
        protocol::dns_suffix(region)
    };
    let fips_label = if fips && (dual_stack || !region.starts_with("us-gov-")) {
        "-fips"
    } else {
        ""
    };
    Ok(format!("https://{host}{fips_label}.{region}.{suffix}"))
}

fn sections(input: &str) -> BTreeMap<String, BTreeMap<String, &str>> {
    let mut result = BTreeMap::<_, BTreeMap<_, _>>::new();
    let mut section = None;
    let mut group = None;
    for raw in input.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|name| name.strip_suffix(']'))
        {
            section = Some(name.trim());
            group = None;
        } else if let Some(section) = section
            && let Some((key, value)) = line.split_once('=')
        {
            let key = key.trim();
            let value = value.trim();
            if raw.starts_with(char::is_whitespace)
                && let Some(group) = group
            {
                result
                    .entry(section.to_owned())
                    .or_default()
                    .insert(format!("{group}.{key}"), value);
            } else if value.is_empty() {
                group = Some(key);
            } else {
                group = None;
                result
                    .entry(section.to_owned())
                    .or_default()
                    .insert(key.into(), value);
            }
        }
    }
    result
}
