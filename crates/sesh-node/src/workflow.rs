use crate::credentials::Callback;
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::{json, Value};
use sesh_dispatch::NativeService;
use sesh_sdk::{
    credentials::RoleCredentials,
    profiles::ProfileGroup,
    sso::{SsoLoginInfo, TokenResult},
    storage::{Account, AccountCache, AccountLayout, Session, TokenCache},
    workflow::{
        verify_scope, AccountUpdate, BackendFailure, DataBackend, LayoutUpdate, SsoBackend,
    },
    SnapshotPaths, Workflow,
};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio_util::sync::CancellationToken;

#[napi]
pub struct NativeWorkflow {
    workflow: Workflow,
}

#[napi]
pub fn create_native_workflow() -> NativeWorkflow {
    NativeWorkflow {
        workflow: Workflow::new(
            SnapshotPaths {
                config_dir: Default::default(),
                data_dir: Default::default(),
            },
            Default::default(),
        ),
    }
}

#[napi]
impl NativeWorkflow {
    #[napi]
    pub async fn run(&self, operation: String, args: String, callback: Callback) -> Result<String> {
        let workflow = with_backend(self.workflow.clone(), callback);
        let handle = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            handle.block_on(async move {
                let args = serde_json::from_str::<Value>(&args).map_err(error)?;
                let result = if operation == "cachedAccounts" {
                    let session: Session = serde_json::from_value(args).map_err(error)?;
                    workflow
                        .cached_accounts(&session)
                        .map(|accounts| json!(accounts))
                } else {
                    NativeService::from_workflow(workflow)
                        .dispatch(&operation, &args)
                        .await
                };
                Ok(envelope(result))
            })
        })
        .await
        .map_err(error)?
    }

    #[napi]
    pub fn role_request(&self) -> NativeWorkflowRoleRequest {
        NativeWorkflowRoleRequest {
            workflow: self.workflow.clone(),
            cancel: CancellationToken::new(),
        }
    }
}

#[napi]
pub struct NativeWorkflowRoleRequest {
    workflow: Workflow,
    cancel: CancellationToken,
}

#[napi]
impl NativeWorkflowRoleRequest {
    #[napi]
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    #[napi]
    pub async fn run(
        &self,
        session: String,
        account: String,
        callback: Callback,
    ) -> Result<String> {
        let session = serde_json::from_str(&session).map_err(error)?;
        let workflow = with_backend(self.workflow.clone(), callback);
        let cancel = self.cancel.clone();
        let handle = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            handle.block_on(async move {
                envelope(
                    workflow
                        .fetch_roles(&session, &account, Some(&cancel))
                        .await
                        .map(|roles| json!(roles)),
                )
            })
        })
        .await
        .map_err(error)
    }
}

fn with_backend(workflow: Workflow, callback: Callback) -> Workflow {
    let backend = Arc::new(JavaScriptBackend(callback));
    workflow
        .with_sso_backend(backend.clone())
        .with_data_backend(backend)
}

#[napi]
pub fn apply_workflow_update(operation: String, args: String) -> Result<String> {
    let result = (|| match operation.as_str() {
        "scope" => {
            let (session, token, scope, operation): (
                Option<Session>,
                Option<TokenCache>,
                String,
                String,
            ) = serde_json::from_str(&args)?;
            verify_scope(session.as_ref(), token.as_ref(), &scope, &operation)?;
            Ok(Value::Null)
        }
        "accounts" => {
            let (cache, scope, update): (Option<AccountCache>, String, AccountUpdate) =
                serde_json::from_str(&args)?;
            Ok(json!(update.apply(cache, scope)?))
        }
        "layout" => {
            let (mut layout, update): (AccountLayout, LayoutUpdate) = serde_json::from_str(&args)?;
            update.apply(&mut layout)?;
            Ok(json!(layout))
        }
        "profileGroup" => {
            let (name, previous, current): (
                String,
                Vec<sesh_sdk::profiles::ProfileBinding>,
                Option<ProfileGroup>,
            ) = serde_json::from_str(&args)?;
            anyhow::ensure!(
                current.is_some_and(|group| group.profiles == previous),
                "Access set {name} changed during activation; try again"
            );
            Ok(Value::Null)
        }
        _ => anyhow::bail!("Unknown workflow update"),
    })();
    Ok(envelope(result))
}

fn envelope(result: anyhow::Result<Value>) -> String {
    match result {
        Ok(value) => json!({ "result": value }),
        Err(error) => {
            let callback = error.downcast_ref::<BackendFailure>().or_else(|| {
                error
                    .downcast_ref::<Arc<anyhow::Error>>()
                    .and_then(|shared| shared.downcast_ref())
            });
            let message = error.to_string();
            json!({ "error": {
                "message": message,
                "name": callback.map(|failure| &failure.name),
                "callbackId": callback.map(|failure| failure.id),
                "wrapped": callback.is_some_and(|failure| failure.message != message),
            }})
        }
    }
    .to_string()
}

type CallbackFuture<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

struct JavaScriptBackend(Callback);

impl JavaScriptBackend {
    fn request<T: serde::de::DeserializeOwned + 'static>(
        &self,
        operation: &str,
        args: Value,
    ) -> CallbackFuture<'_, T> {
        let request = (operation.to_owned(), Some(args.to_string()));
        Box::pin(async move {
            let response = self
                .0
                .call_async_catch(request)
                .await
                .map_err(|error| anyhow::anyhow!(error.to_string()))?
                .await
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            let mut response: Value = serde_json::from_str(&response)?;
            if let Some(error) = response.get("error") {
                return Err(serde_json::from_value::<BackendFailure>(error.clone())?.into());
            }
            Ok(serde_json::from_value(response["result"].take())?)
        })
    }

    fn synchronous<T: serde::de::DeserializeOwned + 'static>(
        &self,
        operation: &str,
        args: Value,
    ) -> anyhow::Result<T> {
        // These callbacks wait on JS promises from a blocking thread. A nested
        // Tokio block_on can consume a wakeup for the outer workflow future.
        futures::executor::block_on(self.request(operation, args))
    }
}

impl DataBackend for JavaScriptBackend {
    fn request(&self, operation: &str, arguments: Value) -> anyhow::Result<Value> {
        self.synchronous(operation, arguments)
    }
}

impl SsoBackend for JavaScriptBackend {
    fn list_accounts<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
    ) -> CallbackFuture<'a, Vec<Account>> {
        self.request("listAccounts", json!([session, token]))
    }
    fn list_roles<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
        account: &'a str,
    ) -> CallbackFuture<'a, Vec<String>> {
        self.request("listRoles", json!([session, token, account]))
    }
    fn role_credentials<'a>(
        &'a self,
        session: &'a Session,
        token: &'a str,
        account: &'a str,
        role: &'a str,
    ) -> CallbackFuture<'a, RoleCredentials> {
        self.request("getCredentials", json!([session, token, account, role]))
    }
    fn start_login<'a>(&'a self, session: &'a Session) -> CallbackFuture<'a, SsoLoginInfo> {
        self.request("startLogin", json!([session]))
    }
    fn poll_login<'a>(
        &'a self,
        session: &'a Session,
        info: &'a SsoLoginInfo,
    ) -> CallbackFuture<'a, Option<TokenResult>> {
        self.request("pollForToken", json!([session, info]))
    }
    fn dashboard_url(&self, session: &Session) -> anyhow::Result<String> {
        self.synchronous("getDashboardUrl", json!([session]))
    }
    fn account_url(&self, session: &Session, account: &str, role: &str) -> anyhow::Result<String> {
        self.synchronous("getAccountUrl", json!([session, account, "", role]))
    }
}

fn error(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}
