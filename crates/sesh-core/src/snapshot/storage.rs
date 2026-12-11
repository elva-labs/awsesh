use super::{CachedAccount, Session, SnapshotPaths, Token};
use chrono::{DateTime, Utc};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct Storage<'a> {
    pub(super) config: &'a Path,
    data: PathBuf,
    sorted_entries: bool,
}

impl<'a> Storage<'a> {
    pub(super) fn new(paths: &'a SnapshotPaths) -> Self {
        Self {
            config: &paths.config_dir,
            data: paths.data_dir.join("storage"),
            sorted_entries: false,
        }
    }

    pub(super) fn with_sorted_entries(paths: &'a SnapshotPaths) -> Self {
        Self {
            sorted_entries: true,
            ..Self::new(paths)
        }
    }

    pub(super) fn data_file(&self, key: &str) -> PathBuf {
        self.data.join(format!("{key}.json"))
    }

    pub(super) fn read<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        read_json(&self.data_file(key)).ok()
    }

    pub(super) fn preference<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        self.read(&format!("preference/{name}"))
    }

    pub(super) fn sessions(&self) -> Vec<Session> {
        let directory = self.config.join("sessions");
        let listed = collect_json_files(&directory, true, self.sorted_entries).and_then(|files| {
            files
                .iter()
                .map(|file| read_json::<Session>(&directory.join(file)))
                .collect::<io::Result<Vec<_>>>()
        });
        let mut positions = HashMap::new();
        let mut sessions = Vec::new();
        for session in listed.unwrap_or_default() {
            let position = *positions
                .entry(session.name.clone())
                .or_insert(sessions.len());
            if position == sessions.len() {
                sessions.push(session);
            } else {
                sessions[position] = session;
            }
        }
        sessions
    }

    pub(super) fn session(&self, name: &str) -> Result<Session, String> {
        let directory = self.config.join("sessions");
        let indexed = directory.join(format!("{}.json", session_key(name)));
        if indexed.exists() {
            return read_json(&indexed).map_err(|error| error.to_string());
        }
        self.legacy_session(name)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("SSO session not found: {name}"))
    }

    fn legacy_session(&self, name: &str) -> io::Result<Option<Session>> {
        if name.contains(['/', '\\', '\0']) || name.len() + ".json".len() > 255 {
            return Ok(None);
        }
        let path = self.config.join("sessions").join(format!("{name}.json"));
        if !path.exists() {
            return Ok(None);
        }
        read_json::<Session>(&path).map(|session| (session.name == name).then_some(session))
    }

    pub(super) fn token(&self, session: &Session, now: DateTime<Utc>) -> Option<Token> {
        let digest = digest(&session.start_url);
        let token: Token = self.read(&format!("token/{}", &digest[..16]))?;
        (!token
            .expiration()
            .is_some_and(|expiration| expiration <= now))
        .then_some(token)
    }

    pub(super) fn account_cache(&self, name: &str) -> Option<Value> {
        self.read(&format!("accounts/{}", session_key(name)))
            .filter(Value::is_object)
            .or_else(|| {
                self.legacy_session(name).ok().flatten()?;
                self.read::<Value>(&format!("accounts/{name}"))
                    .filter(Value::is_object)
            })
    }

    pub(super) fn read_account_cache(
        &self,
        name: &str,
    ) -> Result<Option<ParsedAccountCache>, String> {
        let primary = self.data_file(&format!("accounts/{}", session_key(name)));
        if let Some(parsed) = read_account_cache_file(&primary)? {
            return Ok(Some(parsed));
        }
        if self.legacy_session(name).ok().flatten().is_none() {
            return Ok(None);
        }
        let legacy = self.data_file(&format!("accounts/{name}"));
        read_account_cache_file(&legacy)
    }
}

pub(super) struct ParsedAccountCache {
    pub(super) role_scope: Option<String>,
    pub(super) accounts: Vec<CachedAccount>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TypedAccountCache {
    #[serde(default)]
    role_scope: Option<String>,
    #[serde(default)]
    accounts: Option<Vec<CachedAccount>>,
}

fn read_account_cache_file(path: &Path) -> Result<Option<ParsedAccountCache>, String> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(None);
    };
    if let Ok(typed) = serde_json::from_slice::<TypedAccountCache>(&bytes) {
        return Ok(Some(ParsedAccountCache {
            role_scope: typed.role_scope,
            accounts: typed.accounts.unwrap_or_default(),
        }));
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(None);
    };
    if !value.is_object() {
        return Ok(None);
    }
    let role_scope = value["roleScope"].as_str().map(str::to_owned);
    let accounts = match value.get("accounts") {
        None | Some(Value::Null) => Vec::new(),
        Some(accounts) => {
            serde_json::from_value(accounts.clone()).map_err(|_| "Invalid cached accounts")?
        }
    };
    Ok(Some(ParsedAccountCache {
        role_scope,
        accounts,
    }))
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Invalid JSON in {} at line {} column {}",
                path.display(),
                error.line(),
                error.column()
            ),
        )
    })
}

pub(super) fn json_files(directory: &Path, recursive: bool) -> io::Result<Vec<PathBuf>> {
    collect_json_files(directory, recursive, false)
}

fn collect_json_files(
    directory: &Path,
    recursive: bool,
    sorted_entries: bool,
) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut entries = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    if sorted_entries {
        entries.sort_by_cached_key(|entry| entry.file_name());
    }
    for entry in entries {
        let name = PathBuf::from(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_file() && name.as_os_str().to_string_lossy().ends_with(".json") {
            files.push(name);
        } else if recursive && kind.is_dir() {
            files.extend(
                collect_json_files(&entry.path(), true, sorted_entries)?
                    .into_iter()
                    .map(|file| name.join(file)),
            );
        }
    }
    Ok(files)
}

fn session_key(name: &str) -> String {
    format!("by-name/{}", digest(name))
}

pub(super) fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
