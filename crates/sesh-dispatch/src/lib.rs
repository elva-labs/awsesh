//! JSON workflow operations shared by the desktop and its Linux helper.

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Map, Value};
use sesh_core::SnapshotPaths;
use sesh_workflow::{ProfileBinding, Session, Workflow};
use std::path::PathBuf;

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
