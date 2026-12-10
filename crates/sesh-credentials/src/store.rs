use crate::{
    ActiveCredential, CredentialActivation, CredentialIdentity, CredentialState, Credentials,
    CurrentCredentialSelection, Error, LastSetCredential, NamedProfile, Result, RoleCredentials,
    Selection, TrackedCredential,
    filesystem::{
        FileChange, create_dir, directory, io_error, lock_at, lock_file, parent, read_if_present,
        resolve_directory, rollback,
    },
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
pub use sesh_profiles::ProfileBinding;
use sesh_profiles::{validate_profile_bindings, validate_unique_profile_accounts};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

#[derive(Clone)]
pub struct CredentialStore {
    storage_dir: PathBuf,
    resolve_aws_dir: Arc<dyn Fn() -> Result<PathBuf> + Send + Sync>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetCredentialOptions {
    pub credentials: RoleCredentials,
    pub session_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub profile_name: Option<String>,
    pub region: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetCredentialResult {
    pub profile_name: String,
    pub expiration: DateTime<Utc>,
    pub is_default: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessSetCredential {
    #[serde(flatten)]
    pub binding: ProfileBinding,
    pub credentials: RoleCredentials,
    pub account_name: String,
    pub region: Option<String>,
}

/// A pre-fetch snapshot used to guard an in-flight renewal.
pub struct Renewal {
    directory: PathBuf,
    previous: TrackedCredential,
}

impl Renewal {
    pub fn credential(&self) -> &ActiveCredential {
        &self.previous.credential
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredState {
    Current(CredentialState),
    Legacy(Vec<TrackedCredential>),
}

impl CredentialStore {
    pub fn new(
        storage_dir: impl Into<PathBuf>,
        resolve_aws_dir: impl Fn() -> Result<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        Self {
            storage_dir: storage_dir.into(),
            resolve_aws_dir: Arc::new(resolve_aws_dir),
        }
    }

    pub fn state(&self) -> Result<CredentialState> {
        StateFile::new(&self.storage_dir)?
            .read(current_time())
            .map(|(state, _)| state)
    }

    pub fn list_active_credentials(&self) -> Result<Vec<ActiveCredential>> {
        Ok(self.state()?.list_active_credentials(current_time()))
    }

    pub fn active_credentials_for_account(
        &self,
        account_id: &str,
    ) -> Result<Vec<ActiveCredential>> {
        let mut credentials = self.list_active_credentials()?;
        credentials.retain(|credential| credential.account_id == account_id);
        Ok(credentials)
    }

    pub fn current_selection(&self) -> Result<Option<CurrentCredentialSelection>> {
        Ok(self.state()?.current_selection(current_time()))
    }

    pub fn list_profiles(&self) -> Result<Vec<String>> {
        Credentials::list_profiles(&(self.resolve_aws_dir)()?)
    }

    /// Write untracked credentials, dropping any previous tracking for the profile.
    pub fn write_profile(&self, profile: NamedProfile<'_>) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let (mut state, original) = file.read(current_time())?;
        let before = state.active.len();
        state
            .active
            .retain(|entry| entry.credential.profile_name != profile.profile_name);
        Credentials::write_profiles(&self.aws_directory(&file)?, &[profile], None, || {
            if state.active.len() == before {
                Ok(())
            } else {
                file.write(&state, original)
            }
        })
    }

    pub fn remove_profile(&self, name: &str) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let state = file.read(current_time())?;
        self.clear(
            &file,
            state,
            |entry| entry.profile_name == name,
            &HashSet::from([name.to_owned()]),
            false,
        )
    }

    /// Record a credential without writing the AWS file or changing the selection.
    pub fn save_active_credential(&self, credential: ActiveCredential) -> Result<()> {
        self.update_state(|state, now| {
            state.active.retain_mut(|entry| {
                let current = &mut entry.credential;
                if current.profile_name == credential.profile_name
                    || !current.is_active(now)
                    || (current.account_id == credential.account_id
                        && current.role_name == credential.role_name)
                {
                    return false;
                }
                if credential.is_default {
                    current.is_default = false;
                }
                current.is_default || current.profile_name != "default"
            });
            state.active.push(TrackedCredential {
                credential,
                activation_id: None,
            });
            true
        })
    }

    pub fn cleanup_active_credentials(&self) -> Result<()> {
        self.update_state(|state, now| {
            state.active.retain(|entry| entry.credential.is_active(now));
            true
        })
    }

    pub fn select_single(&self, credential: LastSetCredential) -> Result<()> {
        self.update_state(|state, now| state.select_single(credential, now))
    }

    pub fn clear_single_selection(&self) -> Result<()> {
        self.update_state(|state, _| {
            if matches!(state.selection, Some(Selection::Single { .. })) {
                state.selection = None;
                true
            } else {
                false
            }
        })
    }

    fn update_state(
        &self,
        update: impl FnOnce(&mut CredentialState, DateTime<Utc>) -> bool,
    ) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let now = current_time();
        let (mut state, original) = file.read(now)?;
        if update(&mut state, now) {
            file.write(&state, original)?;
        }
        Ok(())
    }

    /// Validate the caller's sign-in after taking the tracking lock. The
    /// callback must not reenter this store or mutate the AWS credentials file.
    pub fn set_credential(
        &self,
        options: SetCredentialOptions,
        remember_account: bool,
        validate: impl FnOnce() -> Result<()>,
    ) -> Result<SetCredentialResult> {
        let (file, _lock) = self.lock_state()?;
        let configured = if options.profile_name.is_none() {
            file.configured_profile(&options)?
        } else {
            None
        };
        let selected = options
            .profile_name
            .or(configured)
            .filter(|name| !name.is_empty());
        let is_default = selected.is_none();
        let profile_name = selected.unwrap_or_else(|| "default".into());
        let aws_dir = self.aws_directory(&file)?;
        let (mut state, original) = file.read(current_time())?;
        validate()?;
        self.verify_aws_directory(&file, &aws_dir, "activation")?;
        let now = current_time();
        let last = LastSetCredential {
            profile_name: profile_name.clone(),
            session_name: options.session_name,
            account_id: options.account_id,
            account_name: options.account_name,
            role_name: options.role_name,
            set_at: timestamp(now),
            region: options.region,
        };
        let expiration = options.credentials.expiration;
        let record = ActiveCredential {
            profile_name: last.profile_name.clone(),
            session_name: last.session_name.clone(),
            account_id: last.account_id.clone(),
            account_name: last.account_name.clone(),
            role_name: last.role_name.clone(),
            expiration: timestamp(expiration),
            is_default,
            region: last.region.clone(),
        };
        check_expiration(&options.credentials, "activation", now)?;
        let profile = named_profile(&record, &options.credentials);
        state.activate_credentials(
            std::slice::from_ref(&record),
            CredentialActivation::Single(last.clone()),
        );
        // Share the preference lock with sesh-storage. Acquire it only after
        // validation, which may call sesh-storage for the current sign-in.
        let _preferences = lock_at(&file.root.join(".sesh.lock"))?;
        Credentials::write_profiles(&aws_dir, &[profile], None, || {
            file.commit_single(&state, original, &last, remember_account)
        })?;
        Ok(SetCredentialResult {
            profile_name,
            expiration,
            is_default,
        })
    }

    /// Check ownership before fetching credentials. Pass the returned directory
    /// to `write_access_set_credentials` for a second check at commit time.
    pub fn check_access_set_profiles(&self, bindings: &[ProfileBinding]) -> Result<PathBuf> {
        let (file, _lock) = self.lock_state()?;
        let aws_dir = self.aws_directory(&file)?;
        let (state, _) = file.read(current_time())?;
        let targets = named_profile_targets(bindings, &state)?;
        Credentials::check_named_profiles(&aws_dir, &targets)?;
        Ok(aws_dir)
    }

    pub fn write_access_set_credentials(
        &self,
        name: &str,
        expected_directory: &Path,
        profiles: &[AccessSetCredential],
        validate: impl FnOnce() -> Result<()>,
    ) -> Result<Vec<ActiveCredential>> {
        let (file, _lock) = self.lock_state()?;
        let aws_dir = self.aws_directory(&file)?;
        check_directory_change(&aws_dir, expected_directory, "access set activation")?;
        validate()?;
        self.verify_aws_directory(&file, &aws_dir, "access set activation")?;
        let now = current_time();
        let (mut state, original) = file.read(now)?;
        let bindings: Vec<_> = profiles
            .iter()
            .map(|profile| profile.binding.clone())
            .collect();
        let targets = named_profile_targets(&bindings, &state)?;
        let records = profiles
            .iter()
            .map(|profile| {
                check_expiration(&profile.credentials, "activation", now)?;
                let binding = &profile.binding;
                Ok(ActiveCredential {
                    profile_name: binding.alias.clone(),
                    session_name: binding.session_name.clone(),
                    account_id: binding.account_id.clone(),
                    account_name: profile.account_name.clone(),
                    role_name: binding.role_name.clone(),
                    expiration: timestamp(profile.credentials.expiration),
                    is_default: false,
                    region: profile.region.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let named: Vec<_> = records
            .iter()
            .zip(profiles)
            .map(|(record, profile)| named_profile(record, &profile.credentials))
            .collect();
        state.activate_credentials(
            &records,
            CredentialActivation::AccessSet {
                name: name.into(),
                set_at: timestamp(now),
            },
        );
        Credentials::write_profiles(&aws_dir, &named, Some(&targets), || {
            file.write(&state, original)
        })?;
        Ok(records)
    }

    pub fn prepare_renewal(&self, identity: CredentialIdentity<'_>) -> Result<Renewal> {
        let (file, _lock) = self.lock_state()?;
        let directory = self.aws_directory(&file)?;
        let now = current_time();
        let (state, _) = file.read(now)?;
        let previous = state
            .active
            .into_iter()
            .find(|profile| profile.credential.identity() == identity)
            .filter(|profile| profile.credential.is_active(now))
            .ok_or_else(active_credential_missing)?;
        Ok(Renewal {
            directory,
            previous,
        })
    }

    pub fn renew_credential(
        &self,
        renewal: Renewal,
        credentials: &RoleCredentials,
        validate: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let aws_dir = self.aws_directory(&file)?;
        check_directory_change(&aws_dir, &renewal.directory, "renewal")?;
        validate()?;
        self.verify_aws_directory(&file, &aws_dir, "renewal")?;
        let now = current_time();
        let (mut state, original) = file.read(now)?;
        let identity = renewal.previous.credential.identity();
        let current = state
            .active
            .iter_mut()
            .find(|profile| profile.credential.identity() == identity);
        let Some(current) = current.filter(|profile| {
            profile.activation_id == renewal.previous.activation_id
                && profile.credential.expiration == renewal.previous.credential.expiration
                && profile.credential.region == renewal.previous.credential.region
                && profile.credential.is_default == renewal.previous.credential.is_default
        }) else {
            return Err(Error::Conflict(format!(
                "AWS credentials profile {} changed during renewal",
                identity.profile_name
            )));
        };
        check_expiration(credentials, "renewal", now)?;
        current.credential.expiration = timestamp(credentials.expiration);
        let record = current.credential.clone();
        Credentials::write_profiles(
            &aws_dir,
            &[named_profile(&record, credentials)],
            None,
            || file.write(&state, original),
        )
    }

    pub fn clear_credential(
        &self,
        account_id: &str,
        role_name: &str,
        remove_profile: Option<&str>,
    ) -> Result<()> {
        self.clear_account_role(account_id, role_name, remove_profile, false)
    }

    /// Like `clear_credential`, but require a live matching profile under the lock.
    pub fn clear_active_credential(
        &self,
        account_id: &str,
        role_name: &str,
        profile_name: &str,
    ) -> Result<()> {
        self.clear_account_role(account_id, role_name, Some(profile_name), true)
    }

    pub fn clear_session_credentials(
        &self,
        session_name: &str,
        remove_profiles: bool,
    ) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let (state, original) = file.read(current_time())?;
        let matches = |profile: &ActiveCredential| profile.session_name == session_name;
        let names = if remove_profiles {
            let names = matching_names(&state, matches);
            if let Some(other) = state.active.iter().find(|profile| {
                names.contains(&profile.credential.profile_name) && !matches(&profile.credential)
            }) {
                return Err(Error::Conflict(format!(
                    "AWS credentials profile {} is tracked for a different SSO session",
                    other.credential.profile_name
                )));
            }
            names
        } else {
            HashSet::new()
        };
        self.clear(&file, (state, original), matches, &names, false)
    }

    pub fn clear_all_credentials(&self, remove_profiles: bool) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let (state, original) = file.read(current_time())?;
        let names = if remove_profiles {
            matching_names(&state, |_| true)
        } else {
            HashSet::new()
        };
        self.clear(&file, (state, original), |_| true, &names, true)
    }

    pub fn rename_credential_session(&self, original_name: &str, session_name: &str) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let (mut state, original) = file.read(current_time())?;
        state.rename_credential_session(original_name, session_name);
        file.write(&state, original)
    }

    fn lock_state(&self) -> Result<(StateFile, File)> {
        let file = StateFile::new(&self.storage_dir)?;
        create_dir(parent(&file.path))?;
        directory(parent(&file.path))?;
        let lock = lock_file(&file.path)?;
        Ok((file, lock))
    }

    fn aws_directory(&self, file: &StateFile) -> Result<PathBuf> {
        let path = resolve_directory(&(self.resolve_aws_dir)()?)?;
        if path.starts_with(&file.root) {
            return Err(Error::UnsafePath(path));
        }
        let credentials = path.join("credentials");
        match fs::canonicalize(&credentials) {
            Ok(target) if target.starts_with(&file.root) => return Err(Error::UnsafePath(target)),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&credentials, error)),
        }
        Ok(path)
    }

    fn verify_aws_directory(
        &self,
        file: &StateFile,
        expected: &Path,
        operation: &str,
    ) -> Result<()> {
        check_directory_change(&self.aws_directory(file)?, expected, operation)
    }

    fn clear_account_role(
        &self,
        account_id: &str,
        role_name: &str,
        remove_profile: Option<&str>,
        require_active: bool,
    ) -> Result<()> {
        let (file, _lock) = self.lock_state()?;
        let now = current_time();
        let (state, original) = file.read(now)?;
        let remove_profile = remove_profile.filter(|name| !name.is_empty());
        let matches = |profile: &ActiveCredential| {
            profile.account_id == account_id
                && profile.role_name == role_name
                && remove_profile.is_none_or(|name| profile.profile_name == name)
        };
        if require_active
            && (remove_profile.is_none()
                || !state.active.iter().any(|profile| {
                    matches(&profile.credential) && profile.credential.is_active(now)
                }))
        {
            return Err(active_credential_missing());
        }
        if let Some(name) = remove_profile
            && state.active.iter().any(|profile| {
                profile.credential.profile_name == name && !matches(&profile.credential)
            })
        {
            return Err(Error::Conflict(format!(
                "AWS credentials profile {name} is tracked for a different account or role"
            )));
        }
        let names = remove_profile.into_iter().map(str::to_owned).collect();
        self.clear(&file, (state, original), matches, &names, false)
    }

    fn clear(
        &self,
        file: &StateFile,
        (mut state, original): (CredentialState, Option<Vec<u8>>),
        matches: impl Fn(&ActiveCredential) -> bool,
        names: &HashSet<String>,
        clear_selection: bool,
    ) -> Result<()> {
        state.active.retain(|profile| !matches(&profile.credential));
        if clear_selection {
            state.selection = None;
        }
        if names.is_empty() {
            file.write(&state, original)
        } else {
            let aws_dir = self.aws_directory(file)?;
            Credentials::remove_profiles(&aws_dir, names.iter().map(String::as_str), || {
                file.write(&state, original)
            })
        }
    }
}

struct StateFile {
    root: PathBuf,
    path: PathBuf,
}

impl StateFile {
    fn new(storage_dir: &Path) -> Result<Self> {
        directory(storage_dir)?;
        let root = resolve_directory(storage_dir)?;
        let directory_path = root.join("credentials");
        directory(&directory_path)?;
        Ok(Self {
            root,
            path: directory_path.join("active.json"),
        })
    }

    fn read(&self, now: DateTime<Utc>) -> Result<(CredentialState, Option<Vec<u8>>)> {
        directory(parent(&self.path))?;
        let original = read_if_present(&self.path)?;
        let active = match original
            .as_deref()
            .map(serde_json::from_slice::<Option<StoredState>>)
            .transpose()
            .map_err(|error| json_error(&self.path, error))?
            .flatten()
        {
            Some(StoredState::Current(state)) => return Ok((state, original)),
            Some(StoredState::Legacy(active)) => active,
            None => Vec::new(),
        };
        let mut state = CredentialState {
            active,
            selection: Some(Selection::Profiles),
        };
        let path = self.path.with_file_name("last-set.json");
        if let Some(last) = read_optional_json::<LastSetCredential>(&path)? {
            // Until the first write migrates the array, the legacy single
            // must have a stable identity across both phases of renewal.
            let activation_id = format!("legacy:{}", last.set_at);
            state.select_single_with_id(last, now, activation_id);
        }
        Ok((state, original))
    }

    fn write(&self, state: &CredentialState, original: Option<Vec<u8>>) -> Result<()> {
        directory(parent(&self.path))?;
        let updated =
            serde_json::to_vec_pretty(state).map_err(|error| json_error(&self.path, error))?;
        FileChange::apply(self.path.clone(), original, updated)?;
        Ok(())
    }

    fn preference_path(&self, name: &str) -> Result<PathBuf> {
        let path = self.root.join("preference");
        directory(&path)?;
        Ok(path.join(name))
    }

    fn configured_profile(&self, options: &SetCredentialOptions) -> Result<Option<String>> {
        let path = self.preference_path("profile-names.json")?;
        let profiles: Value = read_optional_json(&path)?.unwrap_or_default();
        Ok(profiles
            .get(&options.session_name)
            .and_then(|session| session.get(&options.account_name))
            .and_then(|account| account.get(&options.role_name))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    fn commit_single(
        &self,
        state: &CredentialState,
        original: Option<Vec<u8>>,
        last: &LastSetCredential,
        remember_account: bool,
    ) -> Result<()> {
        let mut changes = Vec::new();
        let commit = || {
            let profiles_path = self.preference_path("last-profiles.json")?;
            let selected_path = self.preference_path("last-selected.json")?;
            create_dir(parent(&profiles_path))?;
            let mut profiles = read_preference(&profiles_path)?;
            let mut session_profiles = profiles
                .remove(&last.session_name)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            session_profiles.insert(last.account_id.clone(), last.profile_name.clone().into());
            profiles.insert(last.session_name.clone(), session_profiles.into());
            write_json(&mut changes, &profiles_path, &profiles)?;

            let mut selected = read_preference(&selected_path)?;
            selected.insert("session".into(), last.session_name.clone().into());
            selected.insert("account".into(), last.account_name.clone().into());
            selected.insert("role".into(), last.role_name.clone().into());
            write_json(&mut changes, &selected_path, &selected)?;
            if remember_account {
                let accounts_path = self.preference_path("last-accounts.json")?;
                let mut accounts = read_preference(&accounts_path)?;
                accounts.insert(last.session_name.clone(), last.account_id.clone().into());
                write_json(&mut changes, &accounts_path, &accounts)?;
            }
            self.write(state, original)
        };
        commit().map_err(|operation| rollback(operation, changes))
    }
}

fn check_directory_change(path: &Path, expected: &Path, operation: &str) -> Result<()> {
    if path != expected {
        return Err(Error::Conflict(format!(
            "AWS credentials directory changed during {operation}"
        )));
    }
    Ok(())
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn current_time() -> DateTime<Utc> {
    SystemTime::now().into()
}

fn active_credential_missing() -> Error {
    Error::Invalid("Active credential not found".into())
}

fn check_expiration(
    credentials: &RoleCredentials,
    operation: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    if credentials.expiration.timestamp_millis() <= now.timestamp_millis() {
        return Err(Error::Invalid(format!(
            "Role credentials expired during {operation}"
        )));
    }
    Ok(())
}

fn named_profile<'a>(
    record: &'a ActiveCredential,
    credentials: &'a RoleCredentials,
) -> NamedProfile<'a> {
    NamedProfile {
        profile_name: &record.profile_name,
        credentials,
        region: record.region.as_deref(),
    }
}

fn named_profile_targets(
    bindings: &[ProfileBinding],
    state: &CredentialState,
) -> Result<HashMap<String, bool>> {
    validate_profile_bindings(bindings, false)
        .and_then(|()| validate_unique_profile_accounts(bindings, &[]))
        .map_err(|error| Error::Invalid(error.to_string()))?;
    let mut targets = HashMap::with_capacity(bindings.len());
    for binding in bindings {
        let mut tracked = false;
        for profile in state.active.iter().map(|profile| &profile.credential) {
            if profile.profile_name != binding.alias {
                continue;
            }
            if profile.is_default
                || profile.session_name != binding.session_name
                || profile.account_id != binding.account_id
                || profile.role_name != binding.role_name
            {
                return Err(Error::Conflict(format!(
                    "AWS credentials profile {} is tracked for a different account, role, or SSO session",
                    binding.alias
                )));
            }
            tracked = true;
        }
        targets.insert(binding.alias.clone(), tracked);
    }
    Ok(targets)
}

fn matching_names(
    state: &CredentialState,
    matches: impl Fn(&ActiveCredential) -> bool,
) -> HashSet<String> {
    state
        .active
        .iter()
        .filter(|profile| matches(&profile.credential))
        .map(|profile| profile.credential.profile_name.clone())
        .collect()
}

fn json_error(path: &Path, source: serde_json::Error) -> Error {
    Error::Json {
        path: path.into(),
        source,
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    read_if_present(path)?
        .map(|contents| serde_json::from_slice(&contents).map_err(|error| json_error(path, error)))
        .transpose()
}

fn read_optional_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match read_json(path) {
        Err(Error::Json { .. }) => Ok(None),
        result => result,
    }
}

fn read_preference(path: &Path) -> Result<Map<String, Value>> {
    Ok(read_optional_json(path)?.unwrap_or_default())
}

fn write_json(changes: &mut Vec<FileChange>, path: &Path, value: &impl Serialize) -> Result<()> {
    directory(parent(path))?;
    let original = read_if_present(path)?;
    let updated = serde_json::to_vec_pretty(value).map_err(|error| json_error(path, error))?;
    changes.push(FileChange::apply(path.into(), original, updated)?);
    Ok(())
}
