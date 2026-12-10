use crate::{
    AccountCache, Error, Result, Session, Storage, digest,
    filesystem::{Change, LockedStorage, lock_credential_state},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

fn indexed_file(directory: &Path, name: &str) -> PathBuf {
    directory
        .join("by-name")
        .join(format!("{}.json", digest(name)))
}

fn legacy_file(directory: &Path, name: &str) -> Option<PathBuf> {
    if name.contains(['/', '\\', '\0']) || name.len() > 250 {
        return None;
    }
    #[cfg(windows)]
    {
        let device_name = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if name.contains([':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(|character| character < ' ')
            || matches!(
                device_name.as_str(),
                "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
            )
            || device_name
                .strip_prefix("COM")
                .or_else(|| device_name.strip_prefix("LPT"))
                .is_some_and(|suffix| {
                    matches!(suffix.as_bytes(), [b'1'..=b'9']) || matches!(suffix, "¹" | "²" | "³")
                })
        {
            return None;
        }
    }
    Some(directory.join(format!("{name}.json")))
}

impl Storage {
    pub fn session(&self, name: &str) -> Result<Option<Session>> {
        if let Some(session) = self.indexed_session(name)? {
            return Ok(Some(session));
        }
        Ok(self.legacy_session(name)?.map(|(_, session)| session))
    }

    pub fn sessions(&self) -> Result<Vec<Session>> {
        let mut sessions = self.read_sessions(self.json_files(&self.sessions)?)?;
        sessions.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(sessions)
    }

    /// List sessions in depth-first directory order, as used by the legacy CLI.
    pub fn sessions_in_directory_order(&self) -> Result<Vec<Session>> {
        let mut paths = Vec::new();
        self.collect_json_files(&self.sessions, &mut paths)?;
        self.read_sessions(paths)
    }

    fn read_sessions(&self, paths: Vec<PathBuf>) -> Result<Vec<Session>> {
        let mut positions = BTreeMap::new();
        let mut sessions: Vec<Session> = Vec::new();
        for path in paths {
            let Some(session) = self.read::<Session>(&path)? else {
                continue;
            };
            if let Some(&position) = positions.get(&session.name) {
                if path == indexed_file(&self.sessions, &session.name) {
                    sessions[position] = session;
                }
            } else {
                positions.insert(session.name.clone(), sessions.len());
                sessions.push(session);
            }
        }
        Ok(sessions)
    }

    pub fn session_exists(&self, name: &str) -> Result<bool> {
        Ok(self.session(name)?.is_some())
    }

    /// Count JSON records, including legacy records awaiting migration.
    pub fn session_count(&self) -> Result<usize> {
        Ok(self.json_files(&self.sessions)?.len())
    }

    /// Create a new session, checking for duplicates under the write lock.
    pub fn create_session(&self, session: &Session) -> Result<()> {
        validate_name(&session.name)?;
        let locked = self.lock_for_mutation()?;
        if self.session(&session.name)?.is_some() {
            return Err(Error::SessionExists(session.name.clone()));
        }
        locked.save_session(session)
    }

    /// Save a session or rename it, migrating its cache and preferences together.
    pub fn save_session(&self, session: &Session, original_name: Option<&str>) -> Result<()> {
        validate_name(&session.name)?;
        match original_name.filter(|original| *original != session.name) {
            Some(original) => {
                // Credential writes take the tracking lock before the shared
                // preference lock.
                let _tracking = lock_credential_state(self)?;
                self.lock_for_mutation()?.rename_session(session, original)
            }
            None => self.lock_for_mutation()?.save_session(session),
        }
    }

    /// Remove the session record. Tokens, preferences, and caches remain available.
    pub fn remove_session(&self, name: &str) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        locked.commit(locked.remove_session_records(name)?)
    }

    pub fn account_cache(&self, name: &str) -> Result<Option<AccountCache>> {
        if let Some(cache) = self.read_optional_record(&self.cache_path(name))? {
            return Ok(Some(cache));
        }
        // A legacy filename can resolve to a different name on case-insensitive
        // or Unicode-normalizing filesystems. Only trust a matching session record.
        if self.legacy_session(name)?.is_some() {
            return self.legacy_account_cache(name);
        }
        Ok(None)
    }

    pub fn save_account_cache(&self, name: &str, cache: &AccountCache) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        locked.write(&self.cache_path(name), cache)
    }

    /// Commit an update calculated by an asynchronous caller from a previous read.
    pub fn replace_account_cache(
        &self,
        name: &str,
        previous: Option<&AccountCache>,
        updated: AccountCache,
    ) -> Result<AccountCache> {
        self.update_account_cache(name, |current| {
            if current.as_ref() != previous {
                return Err(Error::AccountCacheChanged);
            }
            Ok(updated)
        })
    }

    /// Update the cache under the storage lock. The callback must not mutate storage.
    pub fn update_account_cache<E: From<Error>>(
        &self,
        name: &str,
        update: impl FnOnce(Option<AccountCache>) -> std::result::Result<AccountCache, E>,
    ) -> std::result::Result<AccountCache, E> {
        let locked = self.lock_for_mutation()?;
        locked.update_account_cache(name, update)
    }

    /// Reject a refresh from an expired or superseded sign-in before updating the cache.
    /// The callback runs under the storage lock and must not mutate storage.
    pub fn update_account_cache_for_sign_in<E: From<Error>>(
        &self,
        session: &Session,
        scope: &str,
        update: impl FnOnce(Option<AccountCache>) -> std::result::Result<AccountCache, E>,
    ) -> std::result::Result<AccountCache, E> {
        let locked = self.lock_for_mutation()?;
        let current = self.session(&session.name)?.ok_or(Error::SignInChanged)?;
        let token = self
            .read_token(&current.start_url)?
            .ok_or(Error::SignInChanged)?;
        if !token.is_valid_at(SystemTime::now().into()) || token.role_scope(&current) != scope {
            return Err(Error::SignInChanged.into());
        }
        locked.update_account_cache(&session.name, update)
    }

    fn indexed_session(&self, name: &str) -> Result<Option<Session>> {
        let indexed = indexed_file(&self.sessions, name);
        let session: Option<Session> = self.read(&indexed)?;
        if session.as_ref().is_some_and(|session| session.name != name) {
            return Err(Error::SessionNameMismatch(indexed));
        }
        Ok(session)
    }

    fn legacy_session(&self, name: &str) -> Result<Option<(PathBuf, Session)>> {
        let Some(path) = legacy_file(&self.sessions, name) else {
            return Ok(None);
        };
        Ok(self
            .read::<Session>(&path)?
            .filter(|value| value.name == name)
            .map(|session| (path, session)))
    }

    fn cache_path(&self, name: &str) -> PathBuf {
        indexed_file(&self.data_path("accounts"), name)
    }

    fn legacy_account_cache(&self, name: &str) -> Result<Option<AccountCache>> {
        match legacy_file(&self.data_path("accounts"), name) {
            Some(path) => self.read_optional_record(&path),
            None => Ok(None),
        }
    }
}

impl LockedStorage<'_> {
    fn remove_session_records(&self, name: &str) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        if self.storage.indexed_session(name)?.is_some() {
            changes.push(Change::remove(indexed_file(&self.storage.sessions, name)));
        }
        if let Some((path, _)) = self.storage.legacy_session(name)? {
            changes.push(Change::remove(path));
        }
        Ok(changes)
    }

    fn save_session(&self, session: &Session) -> Result<()> {
        let name = &session.name;
        let storage = self.storage;
        storage.indexed_session(name)?;
        let mut changes = vec![Change::write(
            indexed_file(&storage.sessions, name),
            session,
        )?];
        if let Some((path, _)) = storage.legacy_session(name)? {
            let cache_path = storage.cache_path(name);
            if storage.read::<AccountCache>(&cache_path)?.is_none()
                && let Some(cache) = storage.legacy_account_cache(name)?
            {
                changes.push(Change::write(cache_path, &cache)?);
            }
            changes.push(Change::remove(path));
        }
        self.commit(changes)
    }

    fn rename_session(&self, session: &Session, original: &str) -> Result<()> {
        let storage = self.storage;
        if storage.session(original)?.is_none() {
            return Err(Error::SessionNotFound(original.to_owned()));
        }
        if storage.session(&session.name)?.is_some() {
            return Err(Error::SessionExists(session.name.clone()));
        }
        let mut changes = vec![Change::write(
            indexed_file(&storage.sessions, &session.name),
            session,
        )?];
        if let Some(cache) = storage.account_cache(original)? {
            changes.push(Change::write(storage.cache_path(&session.name), &cache)?);
        }
        changes.extend(self.rename_preferences(original, &session.name)?);
        changes.extend(self.rename_credential_tracking(original, &session.name)?);
        changes.extend(self.remove_session_records(original)?);
        changes.push(Change::remove(storage.cache_path(original)));
        self.commit(changes)
    }

    fn update_account_cache<E: From<Error>>(
        &self,
        name: &str,
        update: impl FnOnce(Option<AccountCache>) -> std::result::Result<AccountCache, E>,
    ) -> std::result::Result<AccountCache, E> {
        let updated = update(self.storage.account_cache(name)?)?;
        self.write(&self.storage.cache_path(name), &updated)?;
        Ok(updated)
    }

    fn rename_credential_tracking(&self, from: &str, to: &str) -> Result<Vec<Change>> {
        let directory = self.storage.data_path("credentials");
        let path = directory.join("active.json");
        let mut changes = Vec::new();
        let Some(mut state) = self.storage.read::<Value>(&path)? else {
            return Ok(changes);
        };
        let mut changed = false;
        if state.is_array() {
            changed |= rename_profiles(state.as_array_mut(), from, to);
            let path = directory.join("last-set.json");
            if let Some(mut last_set) = self.storage.read::<Value>(&path)?
                && rename_reference(&mut last_set, from, to)
            {
                changes.push(Change::write(path, &last_set)?);
            }
        } else {
            changed |= rename_profiles(
                state.get_mut("active").and_then(Value::as_array_mut),
                from,
                to,
            );
            if let Some(selection) = state.get_mut("selection")
                && selection["kind"] == "single"
                && let Some(credential) = selection.get_mut("credential")
            {
                changed |= rename_reference(credential, from, to);
            }
        }
        if changed {
            changes.push(Change::write(path, &state)?);
        }
        Ok(changes)
    }
}

fn validate_name(name: &str) -> Result<()> {
    if name
        .trim_matches(|character: char| {
            character == '\u{feff}' || (character.is_whitespace() && character != '\u{0085}')
        })
        .is_empty()
    {
        return Err(Error::EmptySessionName);
    }
    Ok(())
}

fn rename_profiles(profiles: Option<&mut Vec<Value>>, from: &str, to: &str) -> bool {
    let mut changed = false;
    if let Some(profiles) = profiles {
        for credential in profiles {
            changed |= rename_reference(credential, from, to);
        }
    }
    changed
}

fn rename_reference(value: &mut Value, from: &str, to: &str) -> bool {
    if let Some(name) = value.get_mut("sessionName")
        && name.as_str() == Some(from)
    {
        *name = Value::String(to.to_owned());
        return true;
    }
    false
}
