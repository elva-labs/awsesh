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

struct BinCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinCursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[inline]
    fn u8(&mut self) -> Result<u8> {
        let b = *self.buf.get(self.pos).context("Unexpected EOF in binary preload")?;
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    #[inline]
    fn u32(&mut self) -> Result<u32> {
        let end = self.pos.checked_add(4).context("Binary preload overflow")?;
        let slice = self.buf.get(self.pos..end).context("Unexpected EOF in binary preload")?;
        self.pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    #[inline]
    fn f64(&mut self) -> Result<f64> {
        let end = self.pos.checked_add(8).context("Binary preload overflow")?;
        let slice = self.buf.get(self.pos..end).context("Unexpected EOF in binary preload")?;
        self.pos = end;
        Ok(f64::from_bits(u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ])))
    }

    #[inline]
    fn string(&mut self) -> Result<String> {
        let len = self.u32()? as usize;
        let end = self.pos.checked_add(len).context("Binary preload overflow")?;
        let slice = self.buf.get(self.pos..end).context("Unexpected EOF in binary preload")?;
        self.pos = end;
        Ok(std::str::from_utf8(slice)?.to_owned())
    }

    #[inline]
    fn opt_string(&mut self) -> Result<Option<String>> {
        if self.bool()? {
            Ok(Some(self.string()?))
        } else {
            Ok(None)
        }
    }

    fn string_vec(&mut self) -> Result<Vec<String>> {
        let n = self.u32()? as usize;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.string()?);
        }
        Ok(v)
    }

    fn string_btree(&mut self) -> Result<std::collections::BTreeMap<String, String>> {
        let n = self.u32()? as usize;
        let mut m = std::collections::BTreeMap::new();
        for _ in 0..n {
            let k = self.string()?;
            let v = self.string()?;
            m.insert(k, v);
        }
        Ok(m)
    }

    fn string_hashmap(&mut self) -> Result<std::collections::HashMap<String, String>> {
        let n = self.u32()? as usize;
        let mut m = std::collections::HashMap::with_capacity(n);
        for _ in 0..n {
            let k = self.string()?;
            let v = self.string()?;
            m.insert(k, v);
        }
        Ok(m)
    }

    fn palette(&mut self) -> Result<theme::Palette> {
        let end = self.pos.checked_add(14 * 4 + 1).context("Binary preload overflow")?;
        let slice = self.buf.get(self.pos..end).context("Unexpected EOF in binary preload")?;
        self.pos = end;
        let mut rgba = [[0u8; 4]; 14];
        for i in 0..14 {
            let off = i * 4;
            rgba[i] = [slice[off], slice[off + 1], slice[off + 2], slice[off + 3]];
        }
        Ok(theme::Palette::from_rgba_bytes(&rgba, slice[56] != 0))
    }
}

fn decode_preload_binary(bytes: &[u8]) -> PreloadedStartup {
    let mut cur = BinCursor::new(bytes);
    let appearance = match cur.u8() {
        Ok(1) => (|| -> Result<theme::Appearance> {
            let theme = cur.string()?;
            let mode = cur.string()?;
            let translucency = cur.f64()? as f32;
            let sidebar_visible = cur.bool()?;
            let sidebar_width = cur.f64()? as f32;
            let access_set_list_width = cur.f64()? as f32;
            let inspector_width = if cur.bool()? {
                Some(cur.f64()? as f32)
            } else {
                None
            };
            let shortcuts = cur.string_btree()?;
            let themes = cur.string_vec()?;
            let palettes = if cur.bool()? {
                let light = cur.palette()?;
                let dark = cur.palette()?;
                Some(theme::Palettes::new(light, dark))
            } else {
                None
            };
            let warnings = cur.string_vec()?;
            Ok(theme::Appearance {
                theme,
                mode,
                translucency,
                sidebar_visible,
                sidebar_width,
                access_set_list_width,
                inspector_width,
                shortcuts,
                themes,
                palettes,
                warnings,
            })
        })(),
        Ok(0) => Err(anyhow!("{}", cur.string().unwrap_or_else(|_| "Appearance preload failed".into()))),
        _ => Err(anyhow!("Invalid binary appearance preload")),
    };

    let snapshot = match cur.u8() {
        Ok(0) => None,
        Ok(1) => Some((|| -> Result<Snapshot> {
            let s_len = cur.u32()? as usize;
            let mut sessions = Vec::with_capacity(s_len);
            for _ in 0..s_len {
                sessions.push(Session {
                    name: cur.string()?,
                    start_url: cur.string()?,
                    sso_region: cur.string()?,
                    default_region: cur.string()?,
                    authenticated: cur.bool()?,
                });
            }
            let c_len = cur.u32()? as usize;
            let mut credentials = Vec::with_capacity(c_len);
            for _ in 0..c_len {
                credentials.push(Credential {
                    profile_name: cur.string()?,
                    account_id: cur.string()?,
                    account_name: cur.string()?,
                    role_name: cur.string()?,
                    session_name: cur.string()?,
                    expiration: cur.string()?,
                    is_default: cur.bool()?,
                    region: cur.opt_string()?,
                });
            }
            let last_session = cur.opt_string()?;
            let v_len = cur.u32()? as usize;
            let mut account_views = std::collections::BTreeMap::new();
            for _ in 0..v_len {
                let name = cur.string()?;
                let cached = Some(cur.bool()?);
                let a_len = cur.u32()? as usize;
                let mut accounts = Vec::with_capacity(a_len);
                for _ in 0..a_len {
                    accounts.push(Account {
                        account_id: cur.string()?,
                        name: cur.string()?,
                        roles: cur.string_vec()?,
                        roles_loaded: cur.bool()?,
                        preferred_role: cur.opt_string()?,
                        region: cur.opt_string()?,
                        profiles: cur.string_hashmap()?,
                        last_profile: cur.opt_string()?,
                        pinned: cur.bool()?,
                        group: cur.opt_string()?,
                    });
                }
                let collapsed_groups = cur.string_vec()?;
                let last_account = cur.opt_string()?;
                account_views.insert(
                    name,
                    AccountView {
                        cached,
                        accounts,
                        collapsed_groups,
                        last_account,
                    },
                );
            }
            let (access_sets, access_sets_error) = match cur.u8()? {
                1 => {
                    let g_len = cur.u32()? as usize;
                    let mut sets = Vec::with_capacity(g_len);
                    for _ in 0..g_len {
                        let name = cur.string()?;
                        let p_len = cur.u32()? as usize;
                        let mut profiles = Vec::with_capacity(p_len);
                        for _ in 0..p_len {
                            profiles.push(AccessProfile {
                                alias: cur.string()?,
                                session_name: cur.string()?,
                                account_id: cur.string()?,
                                role_name: cur.string()?,
                                account_name: cur.opt_string()?,
                            });
                        }
                        sets.push(AccessSet { name, profiles });
                    }
                    (Some(sets), None)
                }
                2 => (None, Some(cur.string()?)),
                _ => (None, None),
            };
            Ok(Snapshot {
                sessions,
                session: None,
                accounts: Vec::new(),
                accounts_cached: Some(false),
                collapsed_groups: Vec::new(),
                credentials,
                last_account: None,
                last_session,
                account_views,
                access_sets,
                access_sets_error,
            })
        })()),
        Ok(2) => Some(Err(anyhow!(
            "{}",
            cur.string().unwrap_or_else(|_| "Snapshot preload failed".into())
        ))),
        _ => Some(Err(anyhow!("Invalid binary snapshot preload"))),
    };

    PreloadedStartup {
        appearance: Some(appearance),
        snapshot,
    }
}

fn preload_startup() -> PreloadedStartup {
    let Ok(paths) = CorePaths::from_environment() else {
        return PreloadedStartup {
            appearance: None,
            snapshot: None,
        };
    };
    let include_snapshot = !wsl_workspace_selected(&paths.config_dir);
    let result = match sesh_blood::preload_binary_bytes(
        &paths.config_dir,
        &paths.data_dir,
        &paths.aws_dir,
        include_snapshot,
    ) {
        Ok(bytes) => decode_preload_binary(&bytes),
        Err(err) => PreloadedStartup {
            appearance: Some(Err(anyhow!("{err}"))),
            snapshot: include_snapshot.then(|| Err(anyhow!("{err}"))),
        },
    };
    crate::launch_trace::mark("sesh.preload.done");
    result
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
