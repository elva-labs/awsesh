use crate::theme;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sesh_core::SnapshotPaths;
use sesh_dispatch::NativeService;
use sesh_workspace::Workspace;
use std::{env, io, path::Path};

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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTarget {
    pub name: String,
    pub account_id: String,
    pub role: Option<String>,
    pub region: Option<String>,
    pub start_url: Option<String>,
    pub sso_region: Option<String>,
    pub status: String,
    pub previous_account_id: Option<String>,
    pub previous_role: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedProject {
    pub scope_key: String,
    pub name: String,
    pub directory: String,
    pub config_file: Option<String>,
    pub display_path: String,
    pub file_exists: bool,
    pub parse_error: Option<String>,
    pub targets: Vec<ProjectTarget>,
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

impl From<sesh_core::snapshot::AccessProfile> for AccessProfile {
    fn from(profile: sesh_core::snapshot::AccessProfile) -> Self {
        Self {
            alias: profile.alias,
            session_name: profile.session_name,
            account_id: profile.account_id,
            role_name: profile.role_name,
            account_name: profile.account_name,
        }
    }
}

impl From<sesh_core::snapshot::AccessSet> for AccessSet {
    fn from(set: sesh_core::snapshot::AccessSet) -> Self {
        Self {
            name: set.name,
            profiles: set.profiles.into_iter().map(AccessProfile::from).collect(),
        }
    }
}

impl From<sesh_core::snapshot::Session> for Session {
    fn from(session: sesh_core::snapshot::Session) -> Self {
        Self {
            name: session.name,
            start_url: session.start_url,
            sso_region: session.sso_region,
            default_region: session.default_region,
            authenticated: session.authenticated,
        }
    }
}

impl From<sesh_core::snapshot::Account> for Account {
    fn from(account: sesh_core::snapshot::Account) -> Self {
        Self {
            account_id: account.account_id,
            name: account.name,
            roles: account.roles,
            roles_loaded: account.roles_loaded,
            preferred_role: account.preferred_role,
            region: Some(account.region),
            profiles: account.profiles.into_iter().collect(),
            last_profile: account.last_profile,
            pinned: account.pinned,
            group: account.group,
        }
    }
}

impl From<sesh_core::snapshot::Credential> for Credential {
    fn from(credential: sesh_core::snapshot::Credential) -> Self {
        Self {
            profile_name: credential.profile_name,
            account_id: credential.account_id,
            account_name: credential.account_name,
            role_name: credential.role_name,
            session_name: credential.session_name,
            expiration: credential.expiration,
            is_default: credential.is_default,
            region: credential.region,
        }
    }
}

impl From<sesh_core::snapshot::AccountView> for AccountView {
    fn from(view: sesh_core::snapshot::AccountView) -> Self {
        Self {
            cached: Some(view.cached),
            accounts: view.accounts.into_iter().map(Account::from).collect(),
            collapsed_groups: view.collapsed_groups,
            last_account: view.last_account,
        }
    }
}

impl From<sesh_core::Snapshot> for Snapshot {
    fn from(snapshot: sesh_core::Snapshot) -> Self {
        Self {
            sessions: snapshot.sessions.into_iter().map(Session::from).collect(),
            session: snapshot.session,
            accounts: snapshot.accounts.into_iter().map(Account::from).collect(),
            accounts_cached: Some(snapshot.accounts_cached),
            collapsed_groups: snapshot.collapsed_groups,
            credentials: snapshot
                .credentials
                .into_iter()
                .map(Credential::from)
                .collect(),
            last_account: snapshot.last_account,
            last_session: snapshot.last_session,
            account_views: snapshot
                .account_views
                .unwrap_or_default()
                .into_iter()
                .map(|(name, view)| (name, AccountView::from(view)))
                .collect(),
            access_sets: snapshot
                .access_sets
                .map(|sets| sets.into_iter().map(AccessSet::from).collect()),
            access_sets_error: snapshot.access_sets_error,
        }
    }
}

pub struct PreloadedStartup {
    pub appearance: Option<Result<theme::Appearance>>,
    pub snapshot: Option<Result<Snapshot>>,
}

pub fn start_preload() -> std::thread::JoinHandle<PreloadedStartup> {
    std::thread::Builder::new()
        .name("sesh-preload".into())
        .spawn(preload_startup)
        .unwrap_or_else(|_| std::thread::spawn(preload_startup))
}

fn preload_startup() -> PreloadedStartup {
    let Ok(paths) = SnapshotPaths::from_environment() else {
        return PreloadedStartup {
            appearance: None,
            snapshot: None,
        };
    };
    let appearance = sesh_appearance::configure(&paths.config_dir, &paths.data_dir, None)
        .and_then(|value| serde_json::from_value::<theme::Appearance>(value).map_err(Into::into));
    let snapshot = if wsl_workspace_selected(&paths.config_dir) {
        None
    } else {
        Some(
            paths
                .desktop_startup()
                .map(Snapshot::from)
                .map_err(anyhow::Error::msg),
        )
    };
    crate::launch_trace::mark("sesh.preload.done");
    PreloadedStartup {
        appearance: Some(appearance),
        snapshot,
    }
}

fn wsl_workspace_selected(config_dir: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let bytes = match std::fs::read(config_dir.join("workspace.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| value.get("useWslWorkspace").and_then(Value::as_bool))
        .unwrap_or(true)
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

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::{fs, path::Path};

    fn service(root: &Path, helper: &Path) -> DesktopService {
        let paths = SnapshotPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
        };
        DesktopService {
            workspace: Workspace::new(paths.config_dir.clone(), helper.to_owned()),
            native: NativeService::new(paths.clone(), root.join(".aws")),
            paths,
        }
    }

    fn session(name: &str) -> Value {
        json!({
            "name": name,
            "startUrl": "https://example.awsapps.com/start",
            "ssoRegion": "eu-north-1",
            "defaultRegion": "eu-north-1",
            "creating": true,
        })
    }

    fn write_cached_account(data_dir: &Path, session: &str) -> Result<()> {
        let directory = data_dir.join("storage/accounts/by-name");
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join(format!("{:x}.json", Sha256::digest(session))),
            r#"{"accounts":[{"accountId":"123456789012","name":"Example","roles":["Admin"],"rolesLoaded":true}],"lastUpdated":0}"#,
        )?;
        Ok(())
    }

    #[tokio::test]
    async fn native_workspace_saves_and_renames_sessions_without_moving_preferences() -> Result<()>
    {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let desktop = service(root, &root.join("missing-helper"));
        let empty = json!({});
        assert_eq!(
            desktop.request("snapshot", empty.clone()).await?["sessions"],
            json!([])
        );
        desktop
            .request("saveSession", session("Lantmännen"))
            .await?;
        desktop
            .request("setAppearance", json!({"mode": "dark"}))
            .await?;
        let native = desktop
            .request("setUseWslWorkspace", json!({"enabled": false}))
            .await?;
        assert_eq!(native["enabled"], false);
        assert_eq!(native["snapshot"]["sessions"][0]["name"], "Lantmännen");
        assert!(
            desktop
                .request("setUseWslWorkspace", json!({"enabled": "true"}))
                .await
                .is_err()
        );

        let mut renamed = session("Renamed / 東京");
        renamed["creating"] = json!(false);
        renamed["originalName"] = json!("Lantmännen");
        desktop.request("saveSession", renamed).await?;
        assert!(
            desktop
                .request("snapshot", json!({"name": "Lantmännen"}))
                .await
                .is_err()
        );
        desktop
            .request("setAppearance", json!({"compactAccounts": true}))
            .await?;
        assert!(
            desktop
                .request("setAppearance", json!({"compactAccounts": "true"}))
                .await
                .is_err()
        );

        let reopened = service(root, &root.join("missing-helper"));
        let appearance = reopened.request("getAppearance", empty.clone()).await?;
        assert_eq!(appearance["mode"], "dark");
        assert_eq!(appearance["compactAccounts"], true);
        assert_eq!(
            reopened.request("snapshot", empty).await?["sessions"][0]["name"],
            "Renamed / 東京"
        );
        assert!(
            !root
                .join("data/storage/preference/desktop-appearance.json")
                .exists()
        );
        Ok(())
    }

    #[tokio::test]
    async fn startup_returns_cached_views_and_selects_an_uncached_session_without_sign_in()
    -> Result<()> {
        let directory = tempfile::tempdir()?;
        let desktop = service(directory.path(), &directory.path().join("missing-helper"));
        desktop.request("saveSession", session("Cached")).await?;
        desktop.request("saveSession", session("Uncached")).await?;
        let start_url = "https://example.awsapps.com/start";
        let token_dir = desktop.paths.data_dir.join("storage/token");
        fs::create_dir_all(&token_dir)?;
        let digest = format!("{:x}", Sha256::digest(start_url));
        fs::write(
            token_dir.join(format!("{}.json", &digest[..16])),
            serde_json::to_vec(&json!({
                "startUrl": start_url, "token": "fixture-token", "expiresAt": "2099-01-01T00:00:00.000Z",
            }))?,
        )?;
        write_cached_account(&desktop.paths.data_dir, "Cached")?;
        desktop
            .request(
                "saveAccessSet",
                json!({"name": "operations", "profiles": []}),
            )
            .await?;

        let startup = desktop.request("desktopStartup", json!({})).await?;
        assert_eq!(
            startup["accountViews"]["Cached"]["accounts"][0]["name"],
            "Example"
        );
        assert!(startup["accountViews"].get("Uncached").is_none());
        assert_eq!(
            startup["accessSets"],
            json!([{"name": "operations", "profiles": []}])
        );
        let chosen = desktop
            .request(
                "selectSession",
                json!({"name": "Uncached", "cachedOnly": true}),
            )
            .await?;
        assert_eq!(chosen["session"], "Uncached");
        assert_eq!(chosen["accounts"], json!([]));
        Ok(())
    }

    #[test]
    fn theme_catalog_and_appearance_settings_share_custom_definitions() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let config = directory.path().join("config");
        let data = directory.path().join("data");
        let previous = data.join("storage/preference");
        fs::create_dir_all(&previous)?;
        fs::write(
            previous.join("desktop-appearance.json"),
            r#"{"appearance":"dark"}"#,
        )?;
        assert_eq!(
            sesh_appearance::configure(&config, &data, None)?["mode"],
            "dark"
        );
        let themes = sesh_appearance::prepare_theme_directory(&config)?;
        let example = themes.join("theme.json.example");
        let content = fs::read_to_string(&example)? + "\n";
        fs::write(&example, &content)?;
        assert_eq!(sesh_appearance::prepare_theme_directory(&config)?, themes);
        assert_eq!(fs::read_to_string(&example)?, content);

        let terminal = r#"{"theme":"nord","theme_mode":"dark"}"#;
        fs::write(config.join("config.json"), terminal)?;
        let catalog = sesh_appearance::ThemeCatalog::load(&config)?;
        let names = catalog.names()?;
        assert!(names.len() >= 36);
        for name in names.into_iter().filter(|name| *name != "system") {
            let palettes = catalog
                .palettes(name)?
                .context("missing bundled palettes")?;
            for mode in ["light", "dark"] {
                assert!(
                    palettes[mode]["background"]
                        .as_str()
                        .is_some_and(|color| color.starts_with('#'))
                );
                assert!(palettes[mode]["backgroundMenu"].is_string());
            }
        }

        let mut custom: Value = serde_json::from_str(&content)?;
        custom["defs"]["exampleAlias"] = json!("#123");
        custom["theme"]["primary"] = json!({"dark": "exampleAlias", "light": "#fff"});
        custom["theme"]["secondary"] = json!("primary");
        custom["theme"]["text"] = json!(255);
        custom["theme"]["background"] = json!("transparent");
        custom["theme"]
            .as_object_mut()
            .context("missing theme")?
            .remove("backgroundMenu");
        fs::write(
            themes.join("organization.json"),
            serde_json::to_vec(&custom)?,
        )?;
        custom["theme"]["primary"] = json!("secondary");
        fs::write(themes.join("invalid.json"), serde_json::to_vec(&custom)?)?;
        let selected = sesh_appearance::configure(
            &config,
            &data,
            Some(&json!({
                "theme": "organization", "mode": "light", "sidebarWidth": 320, "compactAccounts": true,
            })),
        )?;
        let dark = &selected["palettes"]["dark"];
        assert_eq!(dark["primary"], "#112233");
        assert_eq!(dark["secondary"], dark["primary"]);
        assert_eq!(dark["text"], "#eeeeee");
        assert_eq!(dark["background"], "#00000000");
        assert_eq!(dark["backgroundMenu"], dark["backgroundElement"]);
        assert_eq!(selected["palettes"]["light"]["primary"], "#ffffff");
        assert_eq!(
            selected["warnings"]
                .as_array()
                .context("missing warnings")?
                .len(),
            1
        );
        assert!(
            sesh_appearance::configure(&config, &data, Some(&json!({"theme": "invalid"}))).is_err()
        );
        assert!(
            sesh_appearance::configure(&config, &data, Some(&json!({"mode": "invalid"}))).is_err()
        );
        fs::remove_file(themes.join("organization.json"))?;
        let fallback = sesh_appearance::configure(&config, &data, None)?;
        assert_eq!(fallback["theme"], "system");
        assert_eq!(fallback["mode"], "light");
        assert_eq!(fallback["sidebarWidth"], 320);
        assert_eq!(fallback["compactAccounts"], true);
        assert_eq!(fs::read_to_string(config.join("config.json"))?, terminal);
        let stored: Value = serde_json::from_slice(&fs::read(config.join("desktop.json"))?)?;
        assert_eq!(stored["theme"], "organization");
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn unavailable_workspace_does_not_change_selection_or_fall_back() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let helper = root.join("missing-helper");
        let desktop = service(root, &helper);
        fs::create_dir_all(&desktop.paths.config_dir)?;
        fs::write(
            desktop.paths.config_dir.join("config.json"),
            r#"{"useWslCredentials":true}"#,
        )?;
        let selection = desktop.paths.config_dir.join("workspace.json");
        assert!(!desktop.uses_wsl_workspace().await?);
        let switch = desktop.request("setUseWslWorkspace", json!({"enabled": true}));
        assert!(
            switch
                .await
                .unwrap_err()
                .to_string()
                .contains("helper is missing")
        );
        assert!(!selection.exists());
        fs::write(&selection, r#"{"useWslWorkspace":"true"}"#)?;
        assert!(service(root, &helper).uses_wsl_workspace().await.is_err());
        let enabled = r#"{"useWslWorkspace":true}"#;
        fs::write(&selection, enabled)?;
        let desktop = service(root, &helper);
        assert!(desktop.uses_wsl_workspace().await?);
        assert!(
            desktop
                .request("snapshot", json!({}))
                .await
                .unwrap_err()
                .to_string()
                .contains("helper is missing")
        );
        assert_eq!(fs::read_to_string(selection)?, enabled);
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires the packaged Linux helper and an Ubuntu WSL distribution"]
    async fn packaged_wsl_workspace_switches_without_mutating_windows_state() -> Result<()> {
        tokio::time::timeout(
            std::time::Duration::from_secs(90),
            verify_packaged_wsl_workspace_switching(),
        )
        .await
        .context("WSL workspace switching verification timed out")?
    }

    #[cfg(windows)]
    async fn verify_packaged_wsl_workspace_switching() -> Result<()> {
        let packaged = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/Sesh/awsesh-sdk-linux-x64");
        let directory = tempfile::Builder::new()
            .prefix("Sesh's 日本語 workspace-")
            .tempdir()?;
        let root = directory.path();
        let wrapper = root.join("isolated-sdk");
        fs::copy(packaged, root.join("real-sdk"))?;
        fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
root="$(dirname "$0")/linux"
export HOME="$root" XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache"
export AWS_ENDPOINT_URL=http://127.0.0.1:1
exec "$(dirname "$0")/real-sdk"
"#,
        )?;
        let desktop = service(root, &wrapper);
        desktop.request("saveSession", session("native")).await?;
        desktop
            .request("setAppearance", json!({"mode": "dark"}))
            .await?;
        let windows_credentials = root.join(".aws/credentials");
        let linux_credentials = root.join("linux/.aws/credentials");
        for file in [&windows_credentials, &linux_credentials] {
            fs::create_dir_all(file.parent().context("missing AWS directory")?)?;
        }
        fs::write(
            &windows_credentials,
            "[native]\naws_access_key_id = test-only\n",
        )?;
        fs::write(
            &linux_credentials,
            "[shared-admin]\naws_access_key_id = test-only\naws_secret_access_key = test-only\n",
        )?;
        let data = root.join("linux/data/awsesh");
        write_cached_account(&data, "shared")?;
        let storage = data.join("storage");
        fs::create_dir_all(storage.join("preference"))?;
        fs::write(
            storage.join("preference/profile-names.json"),
            r#"{"shared":{"Example":{"Admin":"shared-admin"}}}"#,
        )?;
        let active = root.join("linux/data/awsesh/storage/credentials");
        fs::create_dir_all(&active)?;
        fs::write(
            active.join("active.json"),
            serde_json::to_vec(&json!([{
                "profileName": "shared-admin", "accountId": "123456789012", "accountName": "Example",
                "roleName": "Admin", "sessionName": "shared", "expiration": "2099-01-01T00:00:00.000Z",
                "isDefault": false,
            }]))?,
        )?;

        assert!(desktop.workspace.is_available().await);
        assert!(!desktop.uses_wsl_workspace().await?);
        let enabled = desktop
            .request("setUseWslWorkspace", json!({"enabled": true}))
            .await?;
        assert_eq!(enabled["snapshot"]["sessions"], json!([]));
        assert_eq!(
            enabled["snapshot"]["credentials"][0]["profileName"],
            "shared-admin"
        );
        assert!(desktop.uses_wsl_workspace().await?);
        desktop.request("saveSession", session("shared")).await?;
        desktop
            .request(
                "selectSession",
                json!({"name": "shared", "cachedOnly": true}),
            )
            .await?;
        desktop
            .request(
                "setRegion",
                json!({
                    "name": "shared", "accountId": "123456789012", "region": "us-east-1",
                }),
            )
            .await?;
        let cleared = desktop
            .request(
                "clearCredential",
                json!({
                    "accountId": "123456789012", "role": "Admin", "profile": "shared-admin",
                }),
            )
            .await?;
        assert_eq!(cleared["credentials"], json!([]));
        assert!(!fs::read_to_string(linux_credentials)?.contains("shared-admin"));
        let appearance = desktop.request("getAppearance", json!({})).await?;
        assert_eq!(appearance["mode"], "dark");
        assert!(!root.join("linux/config/awsesh/desktop.json").exists());

        let native = desktop
            .request("setUseWslWorkspace", json!({"enabled": false}))
            .await?;
        assert!(!desktop.uses_wsl_workspace().await?);
        assert_eq!(native["snapshot"]["sessions"][0]["name"], "native");
        let reopened = desktop
            .request("setUseWslWorkspace", json!({"enabled": true}))
            .await?;
        assert_eq!(reopened["snapshot"]["sessions"][0]["name"], "shared");
        assert_eq!(reopened["snapshot"]["lastSession"], "shared");
        desktop.close().await;
        let other_client = service(root, &wrapper);
        assert!(other_client.uses_wsl_workspace().await?);
        let session = other_client
            .request("snapshot", json!({"name": "shared"}))
            .await?;
        let account = &session["accounts"][0];
        assert_eq!(account["region"], "us-east-1");
        assert_eq!(account["roles"], json!([]));
        assert_eq!(account["rolesLoaded"], false);
        assert_eq!(account["profiles"]["Admin"], "shared-admin");
        assert_eq!(
            fs::read_to_string(windows_credentials)?,
            "[native]\naws_access_key_id = test-only\n"
        );
        other_client.close().await;
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires an Ubuntu WSL distribution"]
    async fn packaged_wsl_workspace_recovers_without_replaying_mutations() -> Result<()> {
        tokio::time::timeout(
            std::time::Duration::from_secs(90),
            verify_packaged_wsl_workspace_recovery(),
        )
        .await
        .context("WSL workspace recovery verification timed out")?
    }

    #[cfg(windows)]
    async fn verify_packaged_wsl_workspace_recovery() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let wrapper = root.join("isolated-sdk");
        let attempts = root.join("attempts");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
while IFS= read -r request; do
  case "$request" in
    *'"operation":"assumeRole"'*)
      printf '%s\n' applied >> "$(dirname "$0")/attempts"
      exit 1 ;;
    *'"operation":"revalidateAccounts"'*)
      pending=1 ;;
    *'"operation":"bad"'*)
      printf '%s\n' '{"error":"Rejected"}' ;;
    *)
      printf '{"result":{"sessions":[],"pid":%s}}\n' "$$"
      if [ "${pending:-}" ]; then
        printf '%s\n' '{"id":1,"error":"Refresh failed"}'
        unset pending
      fi ;;
  esac
done
"#,
        )?;
        let desktop = service(root, &wrapper);
        let enabled = desktop
            .request("setUseWslWorkspace", json!({"enabled": true}))
            .await?;
        let initial = &enabled["snapshot"];
        assert_eq!(
            desktop
                .request("bad", json!({}))
                .await
                .unwrap_err()
                .to_string(),
            "Rejected"
        );
        assert_eq!(&desktop.request("snapshot", json!({})).await?, initial);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let refresh = desktop.revalidate_accounts(1, json!({}), true);
            let snapshot = desktop.request("snapshot", json!({}));
            let (refresh, snapshot) = tokio::join!(biased; refresh, snapshot);
            assert_eq!(&snapshot?, initial);
            assert_eq!(refresh.unwrap_err().to_string(), "Refresh failed");
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(desktop.request("assumeRole", json!({})).await.is_err());
        assert_eq!(fs::read_to_string(&attempts)?, "applied\n");
        let recovered = desktop.request("snapshot", json!({})).await?;
        assert_eq!(recovered["sessions"], json!([]));
        assert_ne!(recovered["pid"], initial["pid"]);
        assert_eq!(fs::read_to_string(attempts)?, "applied\n");
        assert!(service(root, &wrapper).uses_wsl_workspace().await?);
        desktop.close().await;
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires an Ubuntu WSL distribution"]
    async fn packaged_wsl_workspace_rejects_an_unresponsive_helper() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let wrapper = directory.path().join("unresponsive-sdk");
        fs::write(&wrapper, "#!/bin/sh\nwhile IFS= read -r line; do :; done\n")?;
        let desktop = service(directory.path(), &wrapper);
        let switch = desktop.request("setUseWslWorkspace", json!({"enabled": true}));
        let error = tokio::time::timeout(std::time::Duration::from_secs(40), switch)
            .await?
            .unwrap_err();
        assert!(format!("{error:#}").contains("did not respond"));
        assert!(!desktop.uses_wsl_workspace().await?);
        assert!(!desktop.paths.config_dir.join("workspace.json").exists());
        Ok(())
    }
}
