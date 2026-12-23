use std::time::{Duration, SystemTime};

use reqwest::{Client, Method, RequestBuilder, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{Error, ServiceDetails};

#[derive(Default)]
pub(crate) struct ProxySettings {
    pub(crate) http: Option<String>,
    pub(crate) https: Option<String>,
    pub(crate) all: Option<String>,
    pub(crate) exclude: Option<String>,
}

pub(crate) struct TransportOptions {
    pub(crate) max_attempts: u32,
    pub(crate) ca_certificates: Vec<reqwest::Certificate>,
    pub(crate) proxy: ProxySettings,
    pub(crate) accept_invalid_certs: bool,
}

impl Default for TransportOptions {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            ca_certificates: Vec::new(),
            proxy: ProxySettings::default(),
            accept_invalid_certs: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Transport {
    client: Client,
    max_attempts: u32,
}

impl Transport {
    pub(crate) fn new(options: TransportOptions) -> Result<Self, Error> {
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .danger_accept_invalid_certs(options.accept_invalid_certs);
        for certificate in options.ca_certificates {
            client = client.add_root_certificate(certificate);
        }
        let excluded = options
            .proxy
            .exclude
            .as_deref()
            .and_then(reqwest::NoProxy::from_string);
        for proxy in [
            options.proxy.http.as_deref().map(reqwest::Proxy::http),
            options.proxy.https.as_deref().map(reqwest::Proxy::https),
            options.proxy.all.as_deref().map(reqwest::Proxy::all),
        ]
        .into_iter()
        .flatten()
        {
            client = client.proxy(proxy.map_err(request_error)?.no_proxy(excluded.clone()));
        }
        Ok(Self {
            client: client.build().map_err(request_error)?,
            max_attempts: options.max_attempts,
        })
    }

    pub(crate) fn post(&self, base: &Url, path: &str) -> RequestBuilder {
        self.request(Method::POST, base, path)
    }

    pub(crate) fn get(&self, base: &Url, path: &str) -> RequestBuilder {
        self.request(Method::GET, base, path)
    }

    fn request(&self, method: Method, base: &Url, path: &str) -> RequestBuilder {
        let mut endpoint = base.clone();
        endpoint
            .path_segments_mut()
            .expect("validated HTTP endpoint")
            .pop_if_empty()
            .extend(path.split('/'));
        self.client.request(method, endpoint)
    }

    pub(crate) async fn send<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, Error> {
        let request = request.build().map_err(request_error)?;
        let mut total_retry_delay = 0;
        for retry in 0.. {
            let attempt = request.try_clone().expect("SSO requests use buffered JSON");
            let (error, retry_after) = match self.client.execute(attempt).await {
                Ok(response) => {
                    let status = response.status();
                    let header = |name| {
                        response
                            .headers()
                            .get(name)
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned)
                    };
                    let error_type = header("x-amzn-errortype");
                    let mut details = ServiceDetails {
                        request_id: header("x-amzn-requestid")
                            .or_else(|| header("x-amzn-request-id"))
                            .or_else(|| header("x-amz-request-id")),
                        extended_request_id: header("x-amz-id-2"),
                        cf_id: header("x-amz-cf-id"),
                        attempts: retry + 1,
                        total_retry_delay,
                        fields: Default::default(),
                    };
                    let retry_after = response
                        .headers()
                        .get("retry-after")
                        .and_then(|value| value.to_str().ok())
                        .and_then(retry_after_delay);

                    match response.bytes().await {
                        Ok(body) if status.is_success() => {
                            let json = if body.is_empty() { b"{}" } else { &body[..] };
                            return Ok(serde_json::from_slice(json)?);
                        }
                        Ok(body) => {
                            details.fields = serde_json::from_slice(&body).unwrap_or_default();
                            (
                                Error::Service {
                                    status: status.as_u16(),
                                    code: error_code(error_type.as_deref(), &details.fields),
                                    details: Box::new(details),
                                },
                                retry_after,
                            )
                        }
                        Err(error) => (request_error(error), retry_after),
                    }
                }
                Err(error) => (request_error(error), None),
            };

            if retry + 1 >= self.max_attempts {
                return Err(error);
            }
            let Some(base_ms) = retry_base_ms(&error) else {
                return Err(error);
            };
            let jitter =
                Duration::from_millis(fastrand::u64(0..(base_ms << retry.min(16)).min(20_000)));
            let delay = jitter.max(retry_after.unwrap_or_default());
            total_retry_delay += u64::try_from(delay.as_millis()).unwrap_or_default();
            tokio::time::sleep(delay).await;
        }
        unreachable!("the retry limit returns the last error")
    }
}

pub(crate) fn parse_endpoint(endpoint: &str) -> Result<Url, Error> {
    let url = Url::parse(endpoint).map_err(|_| Error::InvalidEndpoint)?;
    if matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
    {
        return Ok(url);
    }
    Err(Error::InvalidEndpoint)
}

pub(crate) fn dns_suffix(region: &str) -> &'static str {
    match region {
        region if region.starts_with("cn-") => "amazonaws.com.cn",
        region if region.starts_with("eusc-de-") => "amazonaws.eu",
        region if region.starts_with("us-iso-") => "c2s.ic.gov",
        region if region.starts_with("us-isob-") => "sc2s.sgov.gov",
        region if region.starts_with("eu-isoe-") => "cloud.adc-e.uk",
        region if region.starts_with("us-isof-") => "csp.hci.ic.gov",
        _ => "amazonaws.com",
    }
}

#[allow(dead_code)]
pub(crate) fn dual_stack_dns_suffix(region: &str) -> &'static str {
    match dns_suffix(region) {
        "amazonaws.com.cn" => "api.amazonwebservices.com.cn",
        "amazonaws.eu" => "api.amazonwebservices.eu",
        "c2s.ic.gov" => "api.aws.ic.gov",
        "sc2s.sgov.gov" => "api.aws.scloud",
        "cloud.adc-e.uk" => "api.cloud-aws.adc-e.uk",
        "csp.hci.ic.gov" => "api.aws.hci.ic.gov",
        _ => "api.aws",
    }
}

pub(crate) fn is_pending(code: &str) -> bool {
    matches!(
        code,
        "AuthorizationPendingException"
            | "SlowDownException"
            | "authorization_pending"
            | "slow_down"
    )
}

pub(crate) fn is_expired(code: &str) -> bool {
    matches!(code, "ExpiredTokenException" | "expired_token")
}

fn request_error(error: reqwest::Error) -> Error {
    Error::Request(error.without_url())
}

fn error_code(header: Option<&str>, fields: &serde_json::Map<String, Value>) -> String {
    let code = fields
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("code"))
        .map(|(_, value)| value);
    let value = header.map(Value::from).or_else(|| {
        code.or_else(|| fields.get("__type"))
            .or_else(|| fields.get("error"))
            .cloned()
    });
    let code = match value {
        Some(Value::String(code)) => code,
        Some(Value::Number(code)) => code.to_string(),
        _ => return "Unknown".to_owned(),
    };
    let code = code.split([',', ':']).next().unwrap_or(&code);
    code.split('#').nth(1).unwrap_or(code).to_owned()
}

fn retry_base_ms(error: &Error) -> Option<u64> {
    match error {
        Error::Request(error) if error.is_connect() || error.is_timeout() || error.is_body() => {
            Some(100)
        }
        Error::Service { code, .. } if is_pending(code) || is_expired(code) => None,
        Error::Service { status, code, .. } if *status == 429 || is_throttling(code) => Some(500),
        Error::Service { status, code, .. }
            if matches!(status, 500 | 502 | 503 | 504)
                || matches!(
                    code.as_str(),
                    "TimeoutError" | "RequestTimeout" | "RequestTimeoutException"
                ) =>
        {
            Some(100)
        }
        _ => None,
    }
}

fn is_throttling(code: &str) -> bool {
    matches!(
        code,
        "BandwidthLimitExceeded"
            | "EC2ThrottledException"
            | "LimitExceededException"
            | "PriorRequestNotComplete"
            | "ProvisionedThroughputExceededException"
            | "RequestLimitExceeded"
            | "RequestThrottled"
            | "RequestThrottledException"
            | "SlowDown"
            | "ThrottledException"
            | "Throttling"
            | "ThrottlingException"
            | "TooManyRequestsException"
            | "TransactionInProgressException"
    )
}

fn retry_after_delay(value: &str) -> Option<Duration> {
    // The TypeScript SDK treats numeric Retry-After values as Unix timestamps.
    let time = match value.trim().parse::<f64>() {
        Ok(seconds) => {
            SystemTime::UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(seconds).ok()?)?
        }
        Err(_) => httpdate::parse_http_date(value).ok()?,
    };
    time.duration_since(SystemTime::now()).ok()
}
