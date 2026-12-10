//! Asynchronous AWS IAM Identity Center device authorization and portal operations.

mod configuration;
mod protocol;
pub use configuration::{Environment, Service};

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use icu_collator::Collator;
use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;

use protocol::Transport;

const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SSO_BEARER_HEADER: &str = "x-amz-sso_bearer_token";

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SsoLoginInfo {
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub user_code: String,
    pub device_code: String,
    /// Polling interval in seconds, as returned by the service.
    pub interval: i32,
    pub client_id: String,
    pub client_secret: String,
    pub expires_at: DateTime<Utc>,
    pub start_url: String,
}

impl SsoLoginInfo {
    /// Delay to apply before each token poll, including the first one.
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(u64::try_from(self.interval).unwrap_or_default().max(1))
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenResult {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub roles: Vec<String>,
    pub roles_loaded: bool,
    pub region: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RoleCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: DateTime<Utc>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid AWS region: {0}")]
    InvalidRegion(String),
    #[error("Invalid SSO endpoint")]
    InvalidEndpoint,
    #[error("{0}")]
    Configuration(&'static str),
    #[error("SSO HTTP request failed: {0}")]
    Request(#[source] reqwest::Error),
    #[error("Invalid SSO response: {0}")]
    InvalidResponse(#[from] serde_json::Error),
    #[error("SSO service returned HTTP {status} ({code})")]
    Service {
        status: u16,
        code: String,
        details: Box<ServiceDetails>,
    },
    #[error("Device code expired - please try again")]
    DeviceCodeExpired,
    #[error("No credentials returned for {account_id}/{role_name}")]
    NoCredentials {
        account_id: String,
        role_name: String,
    },
    #[error("Invalid SSO credential expiration: {0}")]
    InvalidExpiration(i64),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceDetails {
    pub request_id: Option<String>,
    pub extended_request_id: Option<String>,
    pub cf_id: Option<String>,
    pub attempts: u32,
    pub total_retry_delay: u64,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone)]
pub struct AwsClient {
    region: String,
    oidc_endpoint: Url,
    portal_endpoint: Url,
    transport: Transport,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Endpoints {
    pub oidc: Option<String>,
    pub portal: Option<String>,
}

impl Endpoints {
    pub fn from_environment() -> Self {
        if std::env::var("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS")
            .is_ok_and(|value| value.eq_ignore_ascii_case("true"))
        {
            return Self::default();
        }
        let endpoint = |setting| {
            [setting, "AWS_ENDPOINT_URL"]
                .into_iter()
                .filter_map(|name| std::env::var(name).ok())
                .find(|value| !value.is_empty())
        };
        Self {
            oidc: endpoint("AWS_ENDPOINT_URL_SSO_OIDC"),
            portal: endpoint("AWS_ENDPOINT_URL_SSO"),
        }
    }
}

impl AwsClient {
    /// Creates a client using the regional AWS OIDC and SSO portal endpoints.
    pub fn new(region: impl Into<String>) -> Result<Self, Error> {
        Self::with_endpoint_overrides(region, &Endpoints::from_environment())
    }

    pub fn with_endpoint_overrides(
        region: impl Into<String>,
        endpoints: &Endpoints,
    ) -> Result<Self, Error> {
        let region = region.into();
        if region.is_empty()
            || region.len() > 63
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Error::InvalidRegion(region));
        }

        let suffix = protocol::dns_suffix(&region);
        let oidc = endpoints
            .oidc
            .clone()
            .unwrap_or_else(|| format!("https://oidc.{region}.{suffix}"));
        let portal = endpoints
            .portal
            .clone()
            .unwrap_or_else(|| format!("https://portal.sso.{region}.{suffix}"));
        Self::with_endpoints(region, &oidc, &portal)
    }

    /// Overrides both service base URLs, for example to use a loopback fixture.
    pub fn with_endpoints(
        region: impl Into<String>,
        oidc_endpoint: &str,
        portal_endpoint: &str,
    ) -> Result<Self, Error> {
        Self::with_transport(region, oidc_endpoint, portal_endpoint, Default::default())
    }

    fn with_transport(
        region: impl Into<String>,
        oidc_endpoint: &str,
        portal_endpoint: &str,
        options: protocol::TransportOptions,
    ) -> Result<Self, Error> {
        Ok(Self {
            region: region.into(),
            oidc_endpoint: protocol::parse_endpoint(oidc_endpoint)?,
            portal_endpoint: protocol::parse_endpoint(portal_endpoint)?,
            transport: Transport::new(options)?,
        })
    }

    pub fn get_region(&self) -> &str {
        &self.region
    }

    pub async fn start_sso_login(&self, start_url: &str) -> Result<SsoLoginInfo, Error> {
        let registration: Registration = self
            .transport
            .send(
                self.oidc_request("client/register")
                    .json(&json!({ "clientName": "awsesh", "clientType": "public" })),
            )
            .await?;
        let device: DeviceAuthorization = self
            .transport
            .send(
                self.oidc_request("device_authorization")
                    .json(&DeviceAuthorizationRequest {
                        registration: &registration,
                        start_url,
                    }),
            )
            .await?;

        Ok(SsoLoginInfo {
            verification_uri: device.verification_uri.unwrap_or_default(),
            verification_uri_complete: device.verification_uri_complete.unwrap_or_default(),
            user_code: device.user_code.unwrap_or_default(),
            device_code: device.device_code.unwrap_or_default(),
            interval: device.interval.unwrap_or(5),
            client_id: registration.client_id.unwrap_or_default(),
            client_secret: registration.client_secret.unwrap_or_default(),
            expires_at: expires_after(device.expires_in.unwrap_or(600)),
            start_url: start_url.to_owned(),
        })
    }

    /// Polls once. The caller waits for `info.poll_interval()` between polls.
    ///
    /// Pending authorization, slow-down responses, and empty tokens return `None`.
    pub async fn poll_for_token(&self, info: &SsoLoginInfo) -> Result<Option<TokenResult>, Error> {
        let response = self
            .transport
            .send::<TokenResponse>(self.oidc_request("token").json(&json!({
                "clientId": info.client_id,
                "clientSecret": info.client_secret,
                "grantType": DEVICE_CODE_GRANT,
                "deviceCode": info.device_code,
            })))
            .await;

        match response {
            Ok(response) => Ok(nonempty(response.access_token).map(|token| TokenResult {
                token,
                expires_at: expires_after(response.expires_in.unwrap_or(28_800)),
            })),
            Err(Error::Service { ref code, .. }) if protocol::is_pending(code) => Ok(None),
            Err(Error::Service { ref code, .. }) if protocol::is_expired(code) => {
                Err(Error::DeviceCodeExpired)
            }
            Err(error) => Err(error),
        }
    }

    /// Lists every account page, in default English locale order by display name.
    pub async fn list_accounts(&self, access_token: &str) -> Result<Vec<Account>, Error> {
        let mut accounts = self.list_accounts_in_service_order(access_token).await?;
        let collator = Collator::try_new(Default::default(), Default::default())
            .expect("default collation is available in compiled ICU data");
        accounts.sort_by(|left, right| collator.compare(&left.name, &right.name));
        Ok(accounts)
    }

    /// Leave collation to a calling runtime. Stable sorting in the SDK then
    /// preserves service order for names equivalent under that runtime's locale.
    pub async fn list_accounts_in_service_order(
        &self,
        access_token: &str,
    ) -> Result<Vec<Account>, Error> {
        let mut accounts = Vec::new();
        let mut next_token = None;
        loop {
            let response: AccountPage = self
                .transport
                .send(with_page_token(
                    self.portal_request("assignment/accounts", access_token),
                    next_token,
                ))
                .await?;
            accounts.extend(
                response
                    .account_list
                    .unwrap_or_default()
                    .into_iter()
                    .map(|account| Account {
                        account_id: account.account_id.unwrap_or_default(),
                        name: account.account_name.unwrap_or_default(),
                        roles: Vec::new(),
                        roles_loaded: false,
                        region: None,
                    }),
            );

            next_token = nonempty(response.next_token);
            if next_token.is_none() {
                break;
            }
        }
        Ok(accounts)
    }

    /// Lists every role page. Dropping the future cancels the request and pagination.
    pub async fn list_account_roles(
        &self,
        access_token: &str,
        account_id: &str,
    ) -> Result<Vec<String>, Error> {
        let mut roles = Vec::new();
        let mut next_token = None;
        loop {
            let response: RolePage = self
                .transport
                .send(with_page_token(
                    self.portal_request("assignment/roles", access_token)
                        .query(&[("account_id", account_id)]),
                    next_token,
                ))
                .await?;
            roles.extend(
                response
                    .role_list
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|role| nonempty(role.role_name)),
            );

            next_token = nonempty(response.next_token);
            if next_token.is_none() {
                break;
            }
        }
        roles.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        Ok(roles)
    }

    pub async fn get_role_credentials(
        &self,
        access_token: &str,
        account_id: &str,
        role_name: &str,
    ) -> Result<RoleCredentials, Error> {
        let response: CredentialResponse = self
            .transport
            .send(
                self.portal_request("federation/credentials", access_token)
                    .query(&[("account_id", account_id), ("role_name", role_name)]),
            )
            .await?;
        let credentials = response
            .role_credentials
            .ok_or_else(|| Error::NoCredentials {
                account_id: account_id.to_owned(),
                role_name: role_name.to_owned(),
            })?;
        let expiration = match credentials.expiration {
            Some(timestamp) => DateTime::from_timestamp_millis(timestamp)
                .ok_or(Error::InvalidExpiration(timestamp))?,
            None => expires_after(0),
        };
        Ok(RoleCredentials {
            access_key_id: credentials.access_key_id.unwrap_or_default(),
            secret_access_key: credentials.secret_access_key.unwrap_or_default(),
            session_token: credentials.session_token.unwrap_or_default(),
            expiration,
        })
    }

    pub fn get_dashboard_url(&self, start_url: &str) -> String {
        dashboard_url(start_url)
    }

    pub fn get_account_url(&self, account_id: &str, start_url: &str, role_name: &str) -> String {
        account_url(account_id, start_url, role_name)
    }

    fn oidc_request(&self, path: &str) -> RequestBuilder {
        self.transport.post(&self.oidc_endpoint, path)
    }

    fn portal_request(&self, path: &str, access_token: &str) -> RequestBuilder {
        self.transport
            .get(&self.portal_endpoint, path)
            .header(SSO_BEARER_HEADER, access_token)
    }
}

pub fn dashboard_url(start_url: &str) -> String {
    format!("{}/start/#/?tab=accounts", portal_url(start_url))
}

pub fn account_url(account_id: &str, start_url: &str, role_name: &str) -> String {
    format!(
        "{}/start/#/console?account_id={account_id}&role_name={role_name}",
        portal_url(start_url)
    )
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

fn with_page_token(request: RequestBuilder, next_token: Option<String>) -> RequestBuilder {
    match next_token {
        Some(token) => request.query(&[("next_token", token)]),
        None => request,
    }
}

fn expires_after(seconds: i32) -> DateTime<Utc> {
    let timestamp = Utc::now() + TimeDelta::seconds(i64::from(seconds));
    DateTime::from_timestamp_millis(timestamp.timestamp_millis()).unwrap_or(timestamp)
}

fn portal_url(start_url: &str) -> &str {
    start_url
        .strip_suffix("/start/")
        .or_else(|| start_url.strip_suffix("/start"))
        .unwrap_or(start_url)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    #[serde(skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_secret: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceAuthorizationRequest<'a> {
    #[serde(flatten)]
    registration: &'a Registration,
    start_url: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceAuthorization {
    verification_uri: Option<String>,
    verification_uri_complete: Option<String>,
    user_code: Option<String>,
    device_code: Option<String>,
    interval: Option<i32>,
    expires_in: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenResponse {
    access_token: Option<String>,
    expires_in: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountPage {
    account_list: Option<Vec<AccountResponse>>,
    next_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountResponse {
    account_id: Option<String>,
    account_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RolePage {
    role_list: Option<Vec<RoleResponse>>,
    next_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoleResponse {
    role_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CredentialResponse {
    role_credentials: Option<CredentialFields>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CredentialFields {
    access_key_id: Option<String>,
    secret_access_key: Option<String>,
    session_token: Option<String>,
    expiration: Option<i64>,
}
