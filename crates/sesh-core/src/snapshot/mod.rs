mod access_sets;
mod credentials;
mod storage;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, env, path::PathBuf, time::SystemTime};

pub use access_sets::{AccessProfile, AccessSet};
pub use credentials::Credential;
use storage::Storage;

type Settings<T> = BTreeMap<String, T>;

/// Read the same data as the desktop startup operation, using the current environment.
pub fn snapshot() -> Result<Value, String> {
    serde_json::to_value(SnapshotPaths::from_environment()?.desktop_startup()?)
        .map_err(|error| error.to_string())
}

/// Application directories, including the `awsesh` component.
#[derive(Clone, Debug)]
pub struct SnapshotPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl SnapshotPaths {
    /// Resolve the desktop bridge's XDG paths and home directory defaults.
    pub fn from_environment() -> Result<Self, String> {
        fn path(variable: &str, fallback: &str) -> Result<PathBuf, String> {
            env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| env::home_dir().map(|home| home.join(fallback)))
                .map(|base| base.join("awsesh"))
                .ok_or_else(|| format!("Cannot resolve {variable} without a home directory"))
        }

        Ok(Self {
            config_dir: path("XDG_CONFIG_HOME", ".config")?,
            data_dir: path("XDG_DATA_HOME", ".local/share")?,
        })
    }

    /// Read the desktop startup snapshot, including cached views and access sets.
    pub fn desktop_startup(&self) -> Result<Snapshot, String> {
        Storage::new(self).snapshot(None, true)
    }

    /// Match the Node SDK's per-directory enumeration order before duplicate
    /// session names are folded. Bun and the desktop use filesystem order.
    pub fn desktop_startup_sorted_entries(&self) -> Result<Snapshot, String> {
        Storage::with_sorted_entries(self).snapshot(None, true)
    }

    /// Read the workflow snapshot without changing the last selected session.
    pub fn workflow_snapshot(&self, session: Option<&str>) -> Result<Snapshot, String> {
        Storage::new(self).snapshot(session.filter(|name| !name.is_empty()), false)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub accounts: Vec<Account>,
    pub accounts_cached: bool,
    pub collapsed_groups: Vec<String>,
    pub credentials: Vec<Credential>,
    pub last_selected: LastSelected,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_views: Option<BTreeMap<String, AccountView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_sets: Option<Vec<AccessSet>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_sets_error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub name: String,
    pub start_url: String,
    pub sso_region: String,
    pub default_region: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_china: Option<bool>,
    #[serde(default)]
    pub authenticated: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub roles: Vec<String>,
    pub roles_loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_role: Option<String>,
    pub region: String,
    pub profiles: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_profile: Option<String>,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub cached: bool,
    pub accounts: Vec<Account>,
    pub collapsed_groups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_account: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LastSelected {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    token: Option<String>,
    expires_at: Option<String>,
    sign_in_id: Option<String>,
}

impl Token {
    fn expiration(&self) -> Option<DateTime<Utc>> {
        Some(
            DateTime::parse_from_rfc3339(self.expires_at.as_deref()?)
                .ok()?
                .to_utc(),
        )
    }

    fn role_scope(&self, session: &Session) -> Result<String, String> {
        let sign_in = match &self.sign_in_id {
            Some(id) => Value::String(id.clone()),
            None => {
                let expiration = self.expiration().ok_or("Invalid time value")?;
                serde_json::json!([
                    self.token,
                    expiration.to_rfc3339_opts(SecondsFormat::Millis, true)
                ])
            }
        };
        let scope = serde_json::json!([session.start_url, session.sso_region, sign_in]);
        Ok(storage::digest(&scope.to_string()))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedAccount {
    account_id: String,
    name: String,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    roles_loaded: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Layout {
    pinned: Vec<String>,
    groups: Settings<String>,
    collapsed: Vec<String>,
}

struct AccountPreferences {
    preferred_roles: Map<String, Value>,
    regions: Map<String, Value>,
    last_profiles: Map<String, Value>,
    profile_names: Map<String, Value>,
    layouts: Map<String, Value>,
    last_accounts: Settings<String>,
}

fn take_session_preference<T: DeserializeOwned + Default>(
    values: &mut Map<String, Value>,
    session: &str,
) -> T {
    values
        .remove(session)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

impl Storage<'_> {
    fn account_preferences(&self) -> AccountPreferences {
        AccountPreferences {
            preferred_roles: self.preference("preferred-roles").unwrap_or_default(),
            regions: self.preference("preferred-regions").unwrap_or_default(),
            last_profiles: self.preference("last-profiles").unwrap_or_default(),
            profile_names: self.preference("profile-names").unwrap_or_default(),
            layouts: self.preference("account-layout").unwrap_or_default(),
            last_accounts: self.preference("last-accounts").unwrap_or_default(),
        }
    }

    fn snapshot(&self, name: Option<&str>, startup: bool) -> Result<Snapshot, String> {
        let now = DateTime::from(SystemTime::now());
        let mut sessions = self.sessions();
        let tokens: BTreeMap<_, _> = sessions
            .iter_mut()
            .map(|session| {
                let token = self.token(session, now);
                session.authenticated = token.is_some();
                (session.name.clone(), token)
            })
            .collect();
        let tracked = self.credentials(now)?;
        let selected = name.map(|name| self.session(name)).transpose()?;
        let active = match &selected {
            Some(session) => self.account_view(
                session,
                self.token(session, now).as_ref(),
                &tracked,
                &mut self.account_preferences(),
            )?,
            None => AccountView::default(),
        };
        let last_selected: LastSelected = self.preference("last-selected").unwrap_or_default();
        let mut result = Snapshot {
            sessions,
            session: selected.map(|session| session.name),
            accounts: active.accounts,
            accounts_cached: active.cached,
            collapsed_groups: active.collapsed_groups,
            credentials: Vec::new(),
            last_session: self
                .preference::<LastSelected>("last-session")
                .and_then(|value| value.session),
            last_selected,
            last_account: active.last_account,
            account_views: None,
            access_sets: None,
            access_sets_error: None,
        };
        if startup {
            let mut preferences = None;
            result.account_views = Some(
                result
                    .sessions
                    .iter()
                    .filter_map(|session| {
                        let token = tokens.get(&session.name).and_then(Option::as_ref);
                        let preferences =
                            preferences.get_or_insert_with(|| self.account_preferences());
                        let view = self
                            .account_view(session, token, &tracked, preferences)
                            .ok()?;
                        (view.cached || !session.authenticated)
                            .then(|| (session.name.clone(), view))
                    })
                    .collect(),
            );
            match self.access_sets() {
                Ok(sets) => result.access_sets = Some(sets),
                Err(error) => result.access_sets_error = Some(error),
            }
        }
        result.credentials = tracked.active;
        Ok(result)
    }

    fn account_view(
        &self,
        session: &Session,
        token: Option<&Token>,
        credentials: &credentials::LiveCredentials,
        preferences: &mut AccountPreferences,
    ) -> Result<AccountView, String> {
        let name = &session.name;
        let cache = self.account_cache(name);
        let preferred_roles: Settings<String> =
            take_session_preference(&mut preferences.preferred_roles, name);
        let regions: Settings<String> = take_session_preference(&mut preferences.regions, name);
        let last_profiles: Settings<String> =
            take_session_preference(&mut preferences.last_profiles, name);
        let profile_names: Settings<Settings<String>> =
            take_session_preference(&mut preferences.profile_names, name);
        let layout: Layout = take_session_preference(&mut preferences.layouts, name);
        let last_account = preferences.last_accounts.remove(name);
        let active_profiles: BTreeMap<_, _> = credentials
            .active
            .iter()
            .filter(|credential| credential.session_name == *name)
            .map(|credential| (&credential.account_id, &credential.profile_name))
            .collect();

        let mut view = AccountView {
            cached: cache.is_some(),
            collapsed_groups: layout.collapsed,
            last_account,
            ..AccountView::default()
        };
        if let Some(cache) = cache {
            let scope = token.map(|token| token.role_scope(session)).transpose()?;
            let roles_current = scope
                .as_deref()
                .is_some_and(|scope| cache["roleScope"].as_str() == Some(scope));
            let accounts: Vec<CachedAccount> = match cache.get("accounts") {
                None | Some(Value::Null) => Vec::new(),
                Some(accounts) => serde_json::from_value(accounts.clone())
                    .map_err(|_| "Invalid cached accounts")?,
            };
            for mut account in accounts {
                if !roles_current {
                    account.roles.clear();
                    account.roles_loaded = false;
                }
                let id = &account.account_id;
                let previous = credentials.previous.as_ref().filter(|previous| {
                    previous.session_name == *name && previous.account_id == *id
                });
                view.accounts.push(Account {
                    preferred_role: preferred_roles
                        .get(id)
                        .filter(|role| account.roles.contains(role))
                        .cloned(),
                    region: regions.get(id).unwrap_or(&session.default_region).clone(),
                    profiles: profile_names
                        .get(&account.name)
                        .cloned()
                        .unwrap_or_default(),
                    last_profile: last_profiles
                        .get(id)
                        .or_else(|| previous.map(|previous| &previous.profile_name))
                        .or_else(|| active_profiles.get(id).copied())
                        .cloned(),
                    pinned: layout.pinned.contains(id),
                    group: layout.groups.get(id).cloned(),
                    account_id: account.account_id,
                    name: account.name,
                    roles: account.roles,
                    roles_loaded: account.roles_loaded,
                });
            }
        }
        Ok(view)
    }
}
