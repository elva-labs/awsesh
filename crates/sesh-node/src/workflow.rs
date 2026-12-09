use crate::credentials::{invoke_callback, Callback};
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::{json, Value};
use sesh_core::SnapshotPaths;
use sesh_dispatch::NativeService;
use sesh_workflow::{Session, Workflow};
use tokio_util::sync::CancellationToken;

#[napi]
pub struct NativeWorkflow {
    workflow: Workflow,
}

#[napi]
pub fn create_native_workflow(
    config_dir: String,
    data_dir: String,
    aws_dir: String,
    endpoints: String,
) -> Result<NativeWorkflow> {
    let endpoints = serde_json::from_str(&endpoints).map_err(error)?;
    Ok(NativeWorkflow {
        workflow: Workflow::new(
            SnapshotPaths {
                config_dir: config_dir.into(),
                data_dir: data_dir.into(),
            },
            aws_dir.into(),
        )
        .with_sso_endpoints(endpoints),
    })
}

#[napi]
impl NativeWorkflow {
    #[napi]
    pub async fn run(
        &self,
        operation: String,
        args: String,
        callback: Option<Callback>,
    ) -> Result<String> {
        let workflow = match callback {
            Some(callback) => self
                .workflow
                .with_credential_directory(move || invoke_callback(&callback, "directory")),
            None => self.workflow.clone(),
        };
        let handle = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            handle.block_on(async move {
                let args = serde_json::from_str::<Value>(&args).map_err(error)?;
                let result = if operation == "cachedAccounts" {
                    let session: Session = serde_json::from_value(args).map_err(error)?;
                    json!(workflow.cached_accounts(&session).map_err(error)?)
                } else {
                    NativeService::from_workflow(workflow)
                        .dispatch(&operation, &args)
                        .await
                        .map_err(error)?
                };
                Ok(result.to_string())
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
    pub async fn run(&self, session: String, account: String) -> Result<String> {
        let session = serde_json::from_str(&session).map_err(error)?;
        let roles = self
            .workflow
            .fetch_roles(&session, &account, Some(&self.cancel))
            .await
            .map_err(error)?;
        Ok(json!(roles).to_string())
    }
}

fn error(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}
