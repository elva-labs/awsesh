use chrono::{DateTime, SecondsFormat, Utc};
use napi_derive::napi;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sesh_sdk::sso::{
    self as sesh_sso, Account, Environment, Error as SsoError, Service, SsoLoginInfo,
};
use tokio_util::sync::CancellationToken;

#[napi]
pub struct NativeSsoRequest {
    cancellation: CancellationToken,
}

#[napi]
pub fn create_native_sso_request() -> NativeSsoRequest {
    NativeSsoRequest {
        cancellation: CancellationToken::new(),
    }
}

#[napi]
impl NativeSsoRequest {
    #[napi]
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    #[napi]
    pub async fn run(
        &self,
        region: String,
        operation: String,
        args_json: String,
        environment: String,
    ) -> String {
        let result = tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(AdapterError {
                name: "AbortError".into(),
                message: "Request aborted".into(),
                status: None,
                service: None,
            }),
            result = invoke(region, &operation, &args_json, &environment) => result,
        };
        envelope(result)
    }
}

pub(crate) fn envelope(result: Result<Value, AdapterError>) -> String {
    let envelope = match result {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": error }),
    };
    envelope.to_string()
}

#[napi]
pub fn native_sso_url(operation: String, args_json: String) -> String {
    let result = (|| match operation.as_str() {
        "getDashboardURL" => {
            let (start_url,): (String,) = arguments(&args_json)?;
            Ok(json!(sesh_sso::dashboard_url(&start_url)))
        }
        "getAccountURL" => {
            let (account_id, start_url, role_name): (String, String, String) =
                arguments(&args_json)?;
            Ok(json!(sesh_sso::account_url(
                &account_id,
                &start_url,
                &role_name
            )))
        }
        _ => Err(AdapterError::invalid_arguments()),
    })();
    envelope(result)
}

async fn invoke(
    region: String,
    operation: &str,
    args: &str,
    environment: &str,
) -> Result<Value, AdapterError> {
    let environment: Environment =
        serde_json::from_str(environment).map_err(|_| AdapterError::invalid_arguments())?;
    let client = || {
        let service = match operation {
            "startSSOLogin" | "pollForToken" => Service::Oidc,
            _ => Service::Portal,
        };
        environment.client(&region, service)
    };
    match operation {
        "startSSOLogin" => {
            let (start_url,): (String,) = arguments(args)?;
            let info = client()?.start_sso_login(&start_url).await?;
            Ok(json!(LoginInfo::from(info)))
        }
        "pollForToken" => {
            let (info,): (PollArguments,) = arguments(args)?;
            let token = client()?.poll_for_token(&info.into()).await?;
            Ok(json!(token.map(|token| json!({
                "token": token.token,
                "expiresAt": timestamp(token.expires_at),
            }))))
        }
        "listAccounts" => {
            let (access_token,): (String,) = arguments(args)?;
            let accounts: Vec<_> = client()?
                .list_accounts_in_service_order(&access_token)
                .await?
                .into_iter()
                .map(AccountResult::from)
                .collect();
            Ok(json!(accounts))
        }
        "listAccountRoles" => {
            let (access_token, account_id): (String, String) = arguments(args)?;
            let roles = client()?
                .list_account_roles(&access_token, &account_id)
                .await?;
            Ok(json!(roles))
        }
        "getRoleCredentials" => {
            let (access_token, account_id, role_name): (String, String, String) = arguments(args)?;
            let credentials = client()?
                .get_role_credentials(&access_token, &account_id, &role_name)
                .await?;
            Ok(json!({
                "accessKeyId": credentials.access_key_id,
                "secretAccessKey": credentials.secret_access_key,
                "sessionToken": credentials.session_token,
                "expiration": timestamp(credentials.expiration),
            }))
        }
        _ => Err(AdapterError {
            name: "TypeError".into(),
            message: "Unknown SSO operation".into(),
            status: None,
            service: None,
        }),
    }
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn arguments<T: DeserializeOwned>(args: &str) -> Result<T, AdapterError> {
    serde_json::from_str(args).map_err(|_| AdapterError::invalid_arguments())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginInfo {
    verification_uri: String,
    verification_uri_complete: String,
    user_code: String,
    device_code: String,
    interval: i32,
    client_id: String,
    client_secret: String,
    expires_at: String,
    start_url: String,
}

impl From<SsoLoginInfo> for LoginInfo {
    fn from(info: SsoLoginInfo) -> Self {
        Self {
            verification_uri: info.verification_uri,
            verification_uri_complete: info.verification_uri_complete,
            user_code: info.user_code,
            device_code: info.device_code,
            interval: info.interval,
            client_id: info.client_id,
            client_secret: info.client_secret,
            expires_at: timestamp(info.expires_at),
            start_url: info.start_url,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PollArguments {
    client_id: String,
    client_secret: String,
    device_code: String,
}

impl From<PollArguments> for SsoLoginInfo {
    fn from(info: PollArguments) -> Self {
        // The low-level one-shot poll only reads these three device credentials.
        Self {
            verification_uri: String::new(),
            verification_uri_complete: String::new(),
            user_code: String::new(),
            device_code: info.device_code,
            interval: 0,
            client_id: info.client_id,
            client_secret: info.client_secret,
            expires_at: DateTime::UNIX_EPOCH,
            start_url: String::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountResult {
    account_id: String,
    name: String,
    roles: Vec<String>,
    roles_loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    region: Option<String>,
}

impl From<Account> for AccountResult {
    fn from(account: Account) -> Self {
        Self {
            account_id: account.account_id,
            name: account.name,
            roles: account.roles,
            roles_loaded: account.roles_loaded,
            region: account.region,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct AdapterError {
    name: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service: Option<Box<sesh_sso::ServiceDetails>>,
}

impl AdapterError {
    fn invalid_arguments() -> Self {
        Self {
            name: "TypeError".into(),
            message: "Invalid SSO operation arguments".into(),
            status: None,
            service: None,
        }
    }
}

impl From<SsoError> for AdapterError {
    fn from(error: SsoError) -> Self {
        let message = match error {
            SsoError::Service {
                status,
                code,
                details,
            } => {
                let message = ["message", "Message"]
                    .into_iter()
                    .find_map(|field| {
                        details
                            .fields
                            .get(field)
                            .and_then(Value::as_str)
                            .filter(|value| !value.is_empty())
                    })
                    .unwrap_or("UnknownError")
                    .to_owned();
                return Self {
                    name: service_error_name(&code).into(),
                    message,
                    status: Some(status),
                    service: Some(details),
                };
            }
            SsoError::InvalidRegion(_) => "Invalid AWS region",
            SsoError::InvalidEndpoint => "Invalid SSO endpoint",
            SsoError::Configuration(message) => message,
            SsoError::Request(_) => "SSO HTTP request failed",
            SsoError::InvalidResponse(_) => "Invalid SSO response",
            SsoError::DeviceCodeExpired => "Device code expired - please try again",
            SsoError::NoCredentials {
                account_id,
                role_name,
            } => {
                return Self {
                    name: "Error".into(),
                    message: format!("No credentials returned for {account_id}/{role_name}"),
                    status: None,
                    service: None,
                }
            }
            SsoError::InvalidExpiration(_) => "Invalid SSO credential expiration",
        };
        Self {
            name: "Error".into(),
            message: message.into(),
            status: None,
            service: None,
        }
    }
}

fn service_error_name(code: &str) -> &str {
    match code {
        "AccessDeniedException" | "access_denied" => "AccessDeniedException",
        "AuthorizationPendingException" | "authorization_pending" => {
            "AuthorizationPendingException"
        }
        "ExpiredTokenException" | "expired_token" => "ExpiredTokenException",
        "InternalServerException" | "server_error" => "InternalServerException",
        "InvalidClientException" | "invalid_client" => "InvalidClientException",
        "InvalidClientMetadataException" | "invalid_client_metadata" => {
            "InvalidClientMetadataException"
        }
        "InvalidGrantException" | "invalid_grant" => "InvalidGrantException",
        "InvalidRedirectUriException" | "invalid_redirect_uri" => "InvalidRedirectUriException",
        "InvalidRequestException" | "invalid_request" => "InvalidRequestException",
        "InvalidRequestRegionException" => "InvalidRequestRegionException",
        "InvalidScopeException" | "invalid_scope" => "InvalidScopeException",
        "InvalidTokenException" | "invalid_token" => "InvalidTokenException",
        "ResourceNotFoundException" => "ResourceNotFoundException",
        "SlowDownException" | "slow_down" => "SlowDownException",
        "ThrottlingException" => "ThrottlingException",
        "TooManyRequestsException" => "TooManyRequestsException",
        "UnauthorizedClientException" | "unauthorized_client" => "UnauthorizedClientException",
        "UnauthorizedException" => "UnauthorizedException",
        "UnsupportedGrantTypeException" | "unsupported_grant_type" => {
            "UnsupportedGrantTypeException"
        }
        "ValidationException" => "ValidationException",
        _ if !code.is_empty()
            && code.len() <= 128
            && code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')) =>
        {
            code
        }
        _ => "Unknown",
    }
}
