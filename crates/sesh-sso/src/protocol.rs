use std::time::{Duration, SystemTime};

use reqwest::{Client, Method, RequestBuilder, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Error;

const MAX_ATTEMPTS: u32 = 3;

#[derive(Clone)]
pub(crate) struct Transport {
    client: Client,
}

impl Transport {
    pub(crate) fn new() -> Result<Self, Error> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(request_error)?;
        Ok(Self { client })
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
        for retry in 0.. {
            let attempt = request.try_clone().expect("SSO requests use buffered JSON");
            let (error, retry_after) = match self.client.execute(attempt).await {
                Ok(response) => {
                    let status = response.status();
                    let error_type = response
                        .headers()
                        .get("x-amzn-errortype")
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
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
                        Ok(body) => (
                            Error::Service {
                                status: status.as_u16(),
                                code: error_code(error_type.as_deref(), &body),
                            },
                            retry_after,
                        ),
                        Err(error) => (request_error(error), retry_after),
                    }
                }
                Err(error) => (request_error(error), None),
            };

            if retry + 1 >= MAX_ATTEMPTS {
                return Err(error);
            }
            let Some(base_ms) = retry_base_ms(&error) else {
                return Err(error);
            };
            let jitter = Duration::from_millis(fastrand::u64(0..(base_ms << retry)));
            tokio::time::sleep(jitter.max(retry_after.unwrap_or_default())).await;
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

fn error_code(header: Option<&str>, body: &[u8]) -> String {
    let data: Value = serde_json::from_slice(body).unwrap_or_default();
    let code = data.as_object().and_then(|fields| {
        fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("code"))
            .map(|(_, value)| value)
    });
    let value = header.map(Value::from).or_else(|| {
        code.or_else(|| data.get("__type"))
            .or_else(|| data.get("error"))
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
        Error::Service { status, code } if *status == 429 || is_throttling(code) => Some(500),
        Error::Service { status, code }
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
