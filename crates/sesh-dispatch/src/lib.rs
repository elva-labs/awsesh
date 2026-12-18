//! JSON workflow operations shared by the desktop and its Linux helper.

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Map, Value};
use sesh_core::SnapshotPaths;
use sesh_projects::{
    PROJECT_CONFIG_FILE, ProjectConfig, ResolvedTarget, TargetDraft, TrustStore,
    write_project_config,
};
use sesh_workflow::{ProfileBinding, Session, Workflow};
use std::path::{Path, PathBuf};

/// Dispatches workflow operations against one workspace.
#[derive(Clone)]
pub struct NativeService {
    workflow: Workflow,
}

impl NativeService {
    pub fn new(paths: SnapshotPaths, aws_dir: PathBuf) -> Self {
        Self {
            workflow: Workflow::new(paths, aws_dir),
        }
    }

    pub fn from_workflow(workflow: Workflow) -> Self {
        Self { workflow }
    }

    pub async fn dispatch(&self, operation: &str, args: &Value) -> Result<Value> {
        let args = args.as_object().context("Invalid SDK arguments")?;
        let name = optional_string(args.get("name"))?;
        let account = optional_string(args.get("accountId"))?;
        let role = optional_string(args.get("role"))?;
        let require_name = || required_string(name);
        let require_account = || required_string(account);
        let require_role = || required_string(role);
        let string = |key| required_string(args.get(key).and_then(Value::as_str));
        let string_or_empty = |key| match args.get(key) {
            None => Ok(""),
            Some(value) => required_string(value.as_str()),
        };
        let flag = |key| args.get(key).and_then(Value::as_bool) == Some(true);
        let workflow = &self.workflow;

        match operation {
            "desktopStartup" => response(workflow.desktop_startup()?),
            "snapshot" => response(workflow.snapshot(name, flag("includeCachedSessions"))?),
            "listAccessSets" => response(workflow.list_access_sets()?),
            "saveAccessSet" => self.save_access_set(require_name()?, args).await,
            "removeAccessSet" => self.remove_access_set(require_name()?, args).await,
            "assumeAccessSet" if flag("returnProfiles") => {
                response(workflow.assume_access_set(require_name()?).await?)
            }
            "assumeAccessSet" => {
                let session = optional_string(args.get("sessionName"))?;
                workflow.assume_access_set(require_name()?).await?;
                response(workflow.snapshot(session, false)?)
            }
            "accessSetAccounts" => {
                let session = require_name()?;
                if flag("refresh") {
                    workflow.refresh_accounts(session).await?;
                }
                response(workflow.snapshot(Some(session), false)?.accounts)
            }
            "accessSetRoles" => response(
                workflow
                    .load_roles(require_name()?, require_account()?, flag("refresh"))
                    .await?
                    .accounts,
            ),
            "selectSession" if flag("cachedOnly") => {
                response(workflow.select_cached_session(require_name()?)?)
            }
            "selectSession" => response(
                workflow
                    .select_session(require_name()?, flag("refresh"))
                    .await?,
            ),
            "revalidateAccounts" => {
                workflow.refresh_accounts(require_name()?).await?;
                Ok(Value::Null)
            }
            "refreshAccounts" => response(workflow.refresh_accounts(require_name()?).await?),
            "saveSession" => {
                ensure!(
                    ["startUrl", "ssoRegion", "defaultRegion"]
                        .iter()
                        .all(|key| args.contains_key(*key)),
                    "Incomplete SSO session"
                );
                let session = Session {
                    name: require_name()?.to_owned(),
                    start_url: string("startUrl")?.to_owned(),
                    sso_region: string("ssoRegion")?.to_owned(),
                    default_region: string("defaultRegion")?.to_owned(),
                    is_china: args.get("isChina").and_then(Value::as_bool),
                };
                let original = optional_string(args.get("originalName"))?;
                response(workflow.save_session(&session, flag("creating"), original)?)
            }
            "removeSession" => response(workflow.remove_session(require_name()?)?),
            "startLogin" => response(workflow.start_login(require_name()?).await?),
            "pollLogin" => response(workflow.poll_login(require_name()?).await?),
            "cancelLogin" => {
                workflow.cancel_login(require_name()?);
                Ok(Value::Null)
            }
            "loadRoles" => response(
                workflow
                    .load_roles(require_name()?, require_account()?, flag("refresh"))
                    .await?,
            ),
            "preferRole" => response(workflow.prefer_role(
                require_name()?,
                require_account()?,
                require_role()?,
            )?),
            "setRegion" => response(workflow.set_region(
                require_name()?,
                require_account()?,
                string_or_empty("region")?,
            )?),
            "setProfile" => response(workflow.set_profile(
                require_name()?,
                require_account()?,
                require_role()?,
                string_or_empty("profile")?,
            )?),
            "pinAccount" => response(workflow.pin_account(
                require_name()?,
                require_account()?,
                flag("pinned"),
            )?),
            "layout.pinAccount" => response(workflow.layout().pin_account(
                require_name()?,
                require_account()?,
                flag("pinned"),
            )?),
            "layout.setAccountGroup" => response(workflow.layout().set_account_group(
                require_name()?,
                require_account()?,
                string_or_empty("group")?,
            )?),
            "layout.renameAccountGroup" => response(workflow.layout().rename_account_group(
                require_name()?,
                string("group")?,
                string("renamed")?,
            )?),
            "layout.removeAccountGroup" => response(
                workflow
                    .layout()
                    .remove_account_group(require_name()?, string("group")?)?,
            ),
            "layout.collapseAccountGroup" => response(workflow.layout().collapse_account_group(
                require_name()?,
                string("group")?,
                flag("collapsed"),
            )?),
            "setAccountGroup" => response(workflow.set_account_group(
                require_name()?,
                require_account()?,
                string_or_empty("group")?,
            )?),
            "renameAccountGroup" => response(workflow.rename_account_group(
                require_name()?,
                string("group")?,
                string("renamed")?,
            )?),
            "removeAccountGroup" => {
                response(workflow.remove_account_group(require_name()?, string("group")?)?)
            }
            "collapseAccountGroup" => response(workflow.collapse_account_group(
                require_name()?,
                string("group")?,
                flag("collapsed"),
            )?),
            "assumeRole" => response(
                workflow
                    .assume_role(require_name()?, require_account()?, require_role()?)
                    .await?,
            ),
            "renewCredential" => response(
                workflow
                    .renew_credential(
                        require_name()?,
                        require_account()?,
                        require_role()?,
                        string("profile")?,
                    )
                    .await?,
            ),
            "consoleUrl" => response(workflow.console_url(require_name()?, account, role)?),
            "clearCredential" => response(workflow.clear_credential(
                require_account()?,
                require_role()?,
                string_or_empty("profile")?,
                name,
            )?),
            "clearAllCredentials" => response(workflow.clear_all_credentials(name)?),
            "signOut" => response(workflow.sign_out(require_name()?)?),
            "listProjects" => {
                let store = TrustStore::new(&workflow.paths().data_dir);
                response(store.list_projects()?)
            }
            "inspectProject" => self.inspect_project(string("path")?),
            "saveProject" => self.save_project(string("directory")?, args),
            "trustProject" => {
                self.trust_project(string("configFile")?, optional_string(args.get("target"))?)
            }
            "revokeProject" => {
                let store = TrustStore::new(&workflow.paths().data_dir);
                store.revoke_by_scope_key(
                    string("scopeKey")?,
                    optional_string(args.get("target"))?,
                )?;
                response(store.list_projects()?)
            }
            _ => bail!("Unknown SDK operation"),
        }
    }

    async fn save_access_set(&self, name: &str, args: &Map<String, Value>) -> Result<Value> {
        let original_name = optional_string(args.get("originalName"))?;
        let original_profiles = original_name
            .map(|_| profiles(args.get("originalProfiles")))
            .transpose()?;
        let profiles = profiles(args.get("profiles"))?;
        response(
            self.workflow
                .save_access_set(
                    name,
                    &profiles,
                    original_name.zip(original_profiles.as_deref()),
                )
                .await?,
        )
    }

    async fn remove_access_set(&self, name: &str, args: &Map<String, Value>) -> Result<Value> {
        let original_name = optional_string(args.get("originalName"))?;
        ensure!(
            original_name == Some(name),
            "Expected the original access set name"
        );
        let original_profiles = profiles(args.get("originalProfiles"))?;
        self.workflow
            .remove_access_set(name, &original_profiles)
            .await?;
        Ok(Value::Null)
    }

    fn inspect_project(&self, raw_path: &str) -> Result<Value> {
        let path = Path::new(raw_path.trim());
        ensure!(
            !raw_path.trim().is_empty(),
            "Project folder path is required"
        );
        let candidate = if path.is_dir() {
            path.join(PROJECT_CONFIG_FILE)
        } else {
            path.to_path_buf()
        };
        if !candidate.exists() {
            return Ok(Value::Null);
        }
        let config = ProjectConfig::load(&candidate)?;
        let store = TrustStore::new(&self.workflow.paths().data_dir);
        response(store.summarize_config(&config)?)
    }

    fn save_project(&self, directory: &str, args: &Map<String, Value>) -> Result<Value> {
        let dir = Path::new(directory.trim());
        ensure!(
            !directory.trim().is_empty(),
            "Project folder path is required"
        );
        let raw_targets = args
            .get("targets")
            .context("Expected a list of targets")?
            .clone();
        let drafts: Vec<TargetDraft> = serde_json::from_value(raw_targets)?;
        let config = write_project_config(dir, &drafts)?;
        let store = TrustStore::new(&self.workflow.paths().data_dir);
        let approve = args.get("approve").and_then(Value::as_bool).unwrap_or(true);
        if approve {
            let all: Vec<&ResolvedTarget> = config.targets.values().collect();
            store.approve_config(&config, &all)?;
        }
        let project = store.summarize_config(&config)?;
        let projects = store.list_projects()?;
        response(serde_json::json!({
            "project": project,
            "projects": projects,
        }))
    }

    fn trust_project(&self, config_file: &str, target: Option<&str>) -> Result<Value> {
        let config = ProjectConfig::load(Path::new(config_file))?;
        let store = TrustStore::new(&self.workflow.paths().data_dir);
        let selected: Vec<&ResolvedTarget> = match target {
            Some(name) => vec![
                config
                    .target(name)
                    .with_context(|| format!("Target '{name}' not found in {config_file}"))?,
            ],
            None => config.targets.values().collect(),
        };
        store.approve_config(&config, &selected)?;
        response(store.list_projects()?)
    }
}

fn required_string(value: Option<&str>) -> Result<&str> {
    value.context("Expected a string argument")
}

fn optional_string(value: Option<&Value>) -> Result<Option<&str>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => required_string(value.as_str()).map(Some),
    }
}

fn profiles(value: Option<&Value>) -> Result<Vec<ProfileBinding>> {
    value
        .and_then(Value::as_array)
        .context("Expected a list of profiles")?
        .iter()
        .map(|item| {
            let item = item.as_object().context("Expected a profile")?;
            let field =
                |key| required_string(item.get(key).and_then(Value::as_str)).map(str::to_owned);
            Ok(ProfileBinding {
                alias: field("alias")?,
                session_name: field("sessionName")?,
                account_id: field("accountId")?,
                role_name: field("roleName")?,
            })
        })
        .collect()
}

fn response(value: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    #[tokio::test]
    async fn project_dispatch_round_trip_writes_toml_and_manages_trust() {
        let root = tempdir().expect("temp dir");
        let paths = SnapshotPaths {
            config_dir: root.path().join("config"),
            data_dir: root.path().join("data"),
        };
        let service = NativeService::new(paths, root.path().join("aws"));
        let repo = root.path().join("test-monorepo");
        fs::create_dir_all(repo.join(".git")).unwrap();

        // Initially empty.
        let initial = service.dispatch("listProjects", &json!({})).await.unwrap();
        assert_eq!(initial, json!([]));

        // Inspecting an empty repo returns null.
        let inspected = service
            .dispatch("inspectProject", &json!({"path": repo.to_string_lossy()}))
            .await
            .unwrap();
        assert!(inspected.is_null());

        // Saving creates awsesh.toml and approves trust automatically.
        let saved = service
            .dispatch(
                "saveProject",
                &json!({
                    "directory": repo.to_string_lossy(),
                    "approve": true,
                    "targets": [
                        {
                            "name": "dev",
                            "accountId": "123456789012",
                            "role": "AWSAdministratorAccess",
                            "region": "eu-north-1",
                            "startUrl": "https://my-org.awsapps.com/start",
                            "ssoRegion": "eu-north-1"
                        }
                    ]
                }),
            )
            .await
            .unwrap();
        assert!(repo.join("awsesh.toml").is_file());
        assert_eq!(saved["project"]["targets"][0]["status"], "trusted");
        assert_eq!(saved["projects"].as_array().unwrap().len(), 1);

        // Tampering with awsesh.toml shows `changed`, then trustProject re-approves.
        let tampered = fs::read_to_string(repo.join("awsesh.toml"))
            .unwrap()
            .replace("123456789012", "987654321098");
        fs::write(repo.join("awsesh.toml"), tampered).unwrap();
        let after_tamper = service.dispatch("listProjects", &json!({})).await.unwrap();
        assert_eq!(after_tamper[0]["targets"][0]["status"], "changed");

        let retrusted = service
            .dispatch(
                "trustProject",
                &json!({"configFile": repo.join("awsesh.toml").to_string_lossy()}),
            )
            .await
            .unwrap();
        assert_eq!(retrusted[0]["targets"][0]["status"], "trusted");

        // Revoking removes the project from trusted storage without deleting awsesh.toml.
        let scope_key = retrusted[0]["scopeKey"].as_str().unwrap();
        let after_revoke = service
            .dispatch("revokeProject", &json!({"scopeKey": scope_key}))
            .await
            .unwrap();
        assert_eq!(after_revoke, json!([]));
        assert!(repo.join("awsesh.toml").is_file());
    }
}
