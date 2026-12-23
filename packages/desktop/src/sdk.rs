use crate::theme;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env, io,
    path::{Path, PathBuf},
};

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

#[derive(Clone, Debug)]
struct CorePaths {
    config_dir: PathBuf,
    data_dir: PathBuf,
    aws_dir: PathBuf,
}

#[derive(Deserialize)]
struct DispatchEnvelope<T> {
    ok: bool,
    result: Option<T>,
    error: Option<String>,
}

impl CorePaths {
    fn from_environment() -> Result<Self> {
        fn xdg(variable: &str, fallback: &str) -> Result<PathBuf> {
            env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| env::home_dir().map(|home| home.join(fallback)))
                .map(|base| base.join("awsesh"))
                .ok_or_else(|| anyhow!("Cannot resolve {variable} without a home directory"))
        }
        let aws_dir = env::home_dir()
            .context("Cannot resolve the AWS directory without a home directory")?
            .join(".aws");
        Ok(Self {
            config_dir: xdg("XDG_CONFIG_HOME", ".config")?,
            data_dir: xdg("XDG_DATA_HOME", ".local/share")?,
            aws_dir,
        })
    }

    fn dispatch_typed<T: serde::de::DeserializeOwned>(
        &self,
        operation: &str,
        args_json: &str,
    ) -> Result<T> {
        let raw = sesh_blood::dispatch_envelope(
            &self.config_dir,
            &self.data_dir,
            &self.aws_dir,
            operation,
            args_json,
        )
        .map_err(anyhow::Error::msg)?;
        let env: DispatchEnvelope<T> = serde_json::from_str(&raw)?;
        if env.ok {
            env.result.context("Missing Blood core result")
        } else {
            Err(anyhow!(
                "{}",
                env.error.as_deref().unwrap_or("Unknown Blood core error")
            ))
        }
    }

    fn dispatch(&self, operation: &str, args: &Value) -> Result<Value> {
        let args_str = serde_json::to_string(args)?;
        self.dispatch_typed(operation, &args_str)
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
    let Ok(paths) = CorePaths::from_environment() else {
        return PreloadedStartup {
            appearance: None,
            snapshot: None,
        };
    };
    let appearance = paths.dispatch_typed::<theme::Appearance>("getAppearance", "{}");
    let snapshot = if wsl_workspace_selected(&paths.config_dir) {
        None
    } else {
        Some(paths.dispatch_typed::<Snapshot>("desktopStartup", "{}"))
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
    paths: CorePaths,
}

impl DesktopService {
    pub fn new() -> Result<Self> {
        Ok(Self {
            paths: CorePaths::from_environment()?,
        })
    }

    pub fn request(&self, operation: &str, args: Value) -> Result<Value> {
        self.paths.dispatch(operation, &args)
    }

    pub fn uses_wsl_workspace(&self) -> Result<bool> {
        let status = self.paths.dispatch("wslStatus", &json!({}))?;
        Ok(status["enabled"].as_bool().unwrap_or(false))
    }

    pub fn revalidate_accounts(&self, _id: u64, args: Value, _use_wsl: bool) -> Result<Value> {
        self.paths.dispatch("revalidateAccounts", &args)
    }

    pub fn close(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn service(root: &Path) -> DesktopService {
        DesktopService {
            paths: CorePaths {
                config_dir: root.join("config"),
                data_dir: root.join("data"),
                aws_dir: root.join(".aws"),
            },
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
        let digest = sesh_blood::sha256_hex(session.as_bytes());
        fs::write(
            directory.join(format!("{digest}.json")),
            r#"{"accounts":[{"accountId":"123456789012","name":"Example","roles":["Admin"],"rolesLoaded":true}],"lastUpdated":0}"#,
        )?;
        Ok(())
    }

    #[test]
    fn native_workspace_saves_and_renames_sessions_without_moving_preferences() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let desktop = service(root);
        let empty = json!({});
        assert_eq!(
            desktop.request("snapshot", empty.clone())?["sessions"],
            json!([])
        );
        desktop.request("saveSession", session("Lantmännen"))?;
        desktop.request("setAppearance", json!({"mode": "dark"}))?;
        let native = desktop.request("setUseWslWorkspace", json!({"enabled": false}))?;
        assert_eq!(native["enabled"], false);
        assert_eq!(native["snapshot"]["sessions"][0]["name"], "Lantmännen");
        assert!(
            desktop
                .request("setUseWslWorkspace", json!({"enabled": "true"}))
                .is_err()
        );

        let mut renamed = session("Renamed / 東京");
        renamed["creating"] = json!(false);
        renamed["originalName"] = json!("Lantmännen");
        desktop.request("saveSession", renamed)?;
        assert!(
            desktop
                .request("snapshot", json!({"name": "Lantmännen"}))
                .is_err()
        );
        desktop.request("setAppearance", json!({"compactAccounts": true}))?;
        assert!(
            desktop
                .request("setAppearance", json!({"compactAccounts": "true"}))
                .is_err()
        );

        let reopened = service(root);
        let appearance = reopened.request("getAppearance", empty.clone())?;
        assert_eq!(appearance["mode"], "dark");
        assert_eq!(appearance["compactAccounts"], true);
        assert_eq!(
            reopened.request("snapshot", empty)?["sessions"][0]["name"],
            "Renamed / 東京"
        );
        assert!(
            !root
                .join("data/storage/preference/desktop-appearance.json")
                .exists()
        );
        Ok(())
    }

    #[test]
    fn startup_returns_cached_views_and_selects_an_uncached_session_without_sign_in() -> Result<()>
    {
        let directory = tempfile::tempdir()?;
        let desktop = service(directory.path());
        desktop.request("saveSession", session("Cached"))?;
        desktop.request("saveSession", session("Uncached"))?;
        let start_url = "https://example.awsapps.com/start";
        let token_dir = desktop.paths.data_dir.join("storage/token");
        fs::create_dir_all(&token_dir)?;
        let digest = sesh_blood::sha256_hex(start_url.as_bytes());
        fs::write(
            token_dir.join(format!("{}.json", &digest[..16])),
            serde_json::to_vec(&json!({
                "startUrl": start_url, "token": "fixture-token", "expiresAt": "2099-01-01T00:00:00.000Z",
            }))?,
        )?;
        write_cached_account(&desktop.paths.data_dir, "Cached")?;
        desktop.request(
            "saveAccessSet",
            json!({"name": "operations", "profiles": []}),
        )?;

        let startup = desktop.request("desktopStartup", json!({}))?;
        assert_eq!(
            startup["accountViews"]["Cached"]["accounts"][0]["name"],
            "Example"
        );
        assert!(startup["accountViews"].get("Uncached").is_none());
        assert_eq!(
            startup["accessSets"],
            json!([{"name": "operations", "profiles": []}])
        );
        let chosen = desktop.request(
            "selectSession",
            json!({"name": "Uncached", "cachedOnly": true}),
        )?;
        assert_eq!(chosen["session"], "Uncached");
        assert_eq!(chosen["accounts"], json!([]));
        Ok(())
    }

    #[test]
    fn theme_catalog_and_appearance_settings_share_custom_definitions() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let desktop = service(root);
        let config = root.join("config");
        let data = root.join("data");
        let previous = data.join("storage/preference");
        fs::create_dir_all(&previous)?;
        fs::write(
            previous.join("desktop-appearance.json"),
            r#"{"appearance":"dark"}"#,
        )?;
        assert_eq!(desktop.request("getAppearance", json!({}))?["mode"], "dark");
        let themes_str = desktop.request("openThemeDirectory", json!({}))?;
        let themes = PathBuf::from(themes_str.as_str().context("expected theme dir path")?);
        let example = themes.join("theme.json.example");
        let content = fs::read_to_string(&example)? + "\n";
        fs::write(&example, &content)?;
        let themes2 = desktop.request("openThemeDirectory", json!({}))?;
        assert_eq!(PathBuf::from(themes2.as_str().unwrap()), themes);
        assert_eq!(fs::read_to_string(&example)?, content);

        let terminal = r#"{"theme":"nord","theme_mode":"dark"}"#;
        fs::write(config.join("config.json"), terminal)?;
        let names_json =
            sesh_blood::theme_catalog_names_json(&config).context("missing theme catalog")?;
        let names: Vec<String> = serde_json::from_str(&names_json)?;
        assert!(names.len() >= 36);
        for name in names.into_iter().filter(|name| name != "system") {
            let pal_json = sesh_blood::theme_catalog_palettes_json(&config, &name)
                .context("missing bundled palettes")?;
            let palettes: Value = serde_json::from_str(&pal_json)?;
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
        let selected = desktop.request(
            "setAppearance",
            json!({
                "theme": "organization", "mode": "light", "sidebarWidth": 320, "compactAccounts": true,
            }),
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
            desktop
                .request("setAppearance", json!({"theme": "invalid"}))
                .is_err()
        );
        assert!(
            desktop
                .request("setAppearance", json!({"mode": "invalid"}))
                .is_err()
        );
        fs::remove_file(themes.join("organization.json"))?;
        let fallback = desktop.request("getAppearance", json!({}))?;
        assert_eq!(fallback["theme"], "system");
        assert_eq!(fallback["mode"], "light");
        assert_eq!(fallback["sidebarWidth"], 320);
        assert_eq!(fallback["compactAccounts"], true);
        assert_eq!(fs::read_to_string(config.join("config.json"))?, terminal);
        let stored: Value = serde_json::from_slice(&fs::read(config.join("desktop.json"))?)?;
        assert_eq!(stored["theme"], "organization");
        Ok(())
    }
}
