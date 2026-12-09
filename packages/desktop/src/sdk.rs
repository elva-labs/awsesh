use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sesh_core::SnapshotPaths;
use sesh_dispatch::NativeService;
use sesh_workspace::Workspace;
use std::env;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessProfile {
    pub alias: String,
    pub session_name: String,
    pub account_id: String,
    pub role_name: String,
    #[serde(skip_serializing)]
    pub account_name: Option<String>,
}

impl AccessProfile {
    pub fn account_name(&self) -> &str {
        self.account_name.as_deref().unwrap_or(&self.account_id)
    }
}

#[derive(Clone, Deserialize)]
pub struct AccessSet {
    pub name: String,
    pub profiles: Vec<AccessProfile>,
}

#[derive(Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub name: String,
    pub start_url: String,
    pub sso_region: String,
    pub default_region: String,
    pub authenticated: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub roles: Vec<String>,
    pub roles_loaded: bool,
    pub preferred_role: Option<String>,
    pub region: Option<String>,
    pub profiles: std::collections::HashMap<String, String>,
    pub last_profile: Option<String>,
    pub pinned: bool,
    pub group: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credential {
    pub profile_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub session_name: String,
    pub expiration: String,
    pub is_default: bool,
    pub region: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub session: Option<String>,
    pub accounts: Vec<Account>,
    pub accounts_cached: Option<bool>,
    pub collapsed_groups: Vec<String>,
    pub credentials: Vec<Credential>,
    pub last_account: Option<String>,
    pub last_session: Option<String>,
    #[serde(default)]
    pub account_views: std::collections::BTreeMap<String, AccountView>,
    pub access_sets: Option<Vec<AccessSet>>,
    pub access_sets_error: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub cached: Option<bool>,
    pub accounts: Vec<Account>,
    pub collapsed_groups: Vec<String>,
    pub last_account: Option<String>,
}

pub struct RefreshEvent(pub u64, pub Result<Value>);

#[derive(Clone)]
pub struct DesktopService {
    paths: SnapshotPaths,
    native: NativeService,
    workspace: Workspace,
}

impl DesktopService {
    pub fn new() -> Result<Self> {
        let paths = SnapshotPaths::from_environment().map_err(anyhow::Error::msg)?;
        let aws_dir = env::home_dir()
            .context("Cannot resolve the AWS directory without a home directory")?
            .join(".aws");
        let helper = env::current_exe()?
            .parent()
            .context("Missing application directory")?
            .join("awsesh-sdk-linux-x64");
        #[cfg(all(debug_assertions, windows))]
        let helper = if helper.is_file() {
            helper
        } else {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/Sesh/awsesh-sdk-linux-x64")
        };
        Ok(Self {
            workspace: Workspace::new(paths.config_dir.clone(), helper),
            native: NativeService::new(paths.clone(), aws_dir),
            paths,
        })
    }

    pub async fn request(&self, operation: &str, args: Value) -> Result<Value> {
        match operation {
            "getAppearance" | "setAppearance" => sesh_appearance::configure(
                &self.paths.config_dir,
                &self.paths.data_dir,
                (operation == "setAppearance").then_some(&args),
            ),
            "openThemeDirectory" => Ok(serde_json::to_value(
                sesh_appearance::prepare_theme_directory(&self.paths.config_dir)?,
            )?),
            "wslStatus" => Ok(json!({
                "available": self.workspace.is_available().await,
                "enabled": self.workspace.enabled().await?,
            })),
            "setUseWslWorkspace" => {
                let enabled = args["enabled"]
                    .as_bool()
                    .context("Expected a boolean enabled argument")?;
                let snapshot = if enabled {
                    self.workspace.enable().await?
                } else {
                    let snapshot = self.native.dispatch("snapshot", &json!({})).await?;
                    self.workspace.disable().await?;
                    snapshot
                };
                Ok(json!({ "enabled": enabled, "snapshot": snapshot }))
            }
            _ if self.workspace.enabled().await? => {
                self.workspace.request(operation, args, None).await
            }
            _ => self.native.dispatch(operation, &args).await,
        }
    }

    pub async fn uses_wsl_workspace(&self) -> Result<bool> {
        self.workspace.enabled().await
    }

    pub async fn revalidate_accounts(&self, id: u64, args: Value, use_wsl: bool) -> Result<Value> {
        if use_wsl {
            self.workspace
                .request("revalidateAccounts", args, Some(id))
                .await
        } else {
            self.native.dispatch("revalidateAccounts", &args).await
        }
    }

    pub async fn close(&self) {
        self.workspace.close().await;
    }
}
