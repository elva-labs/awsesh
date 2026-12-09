use sesh_profiles::{AccessError, ProfileSessionAccess, RoleCredentials, SsoSession, SsoToken};
use sesh_sso::{AwsClient, Endpoints, Environment, Service};
use sesh_storage::Storage;

/// Resolves scoped profiles from the application's session files, without opening
/// or modifying the user's AWS credentials or configuration.
pub struct ProfileAccess {
    storage: Storage,
    endpoints: Option<Endpoints>,
    environment: Option<Environment>,
}

impl ProfileAccess {
    pub fn new(storage: Storage) -> Self {
        Self {
            storage,
            endpoints: None,
            environment: None,
        }
    }

    pub fn with_sso_environment(mut self, environment: Environment) -> Self {
        self.environment = Some(environment);
        self
    }

    pub fn with_sso_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = Some(endpoints);
        self
    }
}

impl ProfileSessionAccess for ProfileAccess {
    async fn get_session(&self, name: &str) -> Result<Option<SsoSession>, AccessError> {
        Ok(self
            .storage
            .session(name)
            .map_err(other)?
            .map(|session| SsoSession {
                name: session.name,
                start_url: session.start_url,
                sso_region: session.sso_region,
                default_region: session.default_region,
                is_china: session.is_china,
            }))
    }

    async fn get_token(&self, start_url: &str) -> Result<Option<SsoToken>, AccessError> {
        Ok(self
            .storage
            .get_token(start_url)
            .map_err(other)?
            .map(|record| SsoToken {
                token: record.token,
                expires_at: record.expires_at,
            }))
    }

    async fn get_role_credentials(
        &self,
        session: &SsoSession,
        token: &str,
        account_id: &str,
        role_name: &str,
    ) -> Result<RoleCredentials, AccessError> {
        let client = match (&self.environment, &self.endpoints) {
            (Some(environment), _) => environment.client(&session.sso_region, Service::Portal),
            (_, Some(endpoints)) => {
                AwsClient::with_endpoint_overrides(&session.sso_region, endpoints)
            }
            _ => AwsClient::new(&session.sso_region),
        }
        .map_err(other)?;
        let credentials = client
            .get_role_credentials(token, account_id, role_name)
            .await
            .map_err(|error| match &error {
                sesh_sso::Error::Service { code, .. } if code == "UnauthorizedException" => {
                    AccessError::Unauthorized
                }
                _ => other(error),
            })?;
        Ok(RoleCredentials {
            access_key_id: credentials.access_key_id,
            secret_access_key: credentials.secret_access_key,
            session_token: credentials.session_token,
            expiration: credentials.expiration,
        })
    }
}

fn other(error: impl std::error::Error + Send + Sync + 'static) -> AccessError {
    AccessError::Other(Box::new(error))
}
