use napi::bindgen_prelude::{AsyncTask, Env};
use napi::{Error, Result, Status, Task};
use napi_derive::napi;
use serde::{de::DeserializeOwned, Serialize};
use sesh_sdk::storage::{
    self as sesh_storage, AccountCache, AccountLayout, JsonDirectory, LastSelected, Session,
    Storage,
};

pub struct StorageTask {
    config_dir: String,
    data_dir: Option<String>,
    operation: String,
    args_json: String,
}

impl Task for StorageTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        dispatch_storage(
            &self.config_dir,
            self.data_dir.as_deref(),
            &self.operation,
            &self.args_json,
        )
    }

    fn resolve(&mut self, _: Env, json: String) -> Result<Self::JsValue> {
        Ok(json)
    }
}

/// Dispatch an SDK storage operation. The JSON array contains the SDK's
/// positional arguments. JSON `null` represents an absent or void result.
#[napi]
pub fn native_storage(
    config_dir: String,
    data_dir: String,
    operation: String,
    args_json: String,
) -> AsyncTask<StorageTask> {
    AsyncTask::new(StorageTask {
        config_dir,
        data_dir: Some(data_dir),
        operation,
        args_json,
    })
}

fn dispatch_storage(
    config_dir: &str,
    data_dir: Option<&str>,
    operation: &str,
    args_json: &str,
) -> Result<String> {
    if let Some(operation) = operation.strip_prefix("json.") {
        return dispatch_json_directory(&JsonDirectory::new(config_dir), operation, args_json);
    }

    let storage = match data_dir {
        Some(data_dir) => Storage::new(config_dir, data_dir),
        None => Storage::from_sessions_directory(config_dir),
    };
    dispatch_workspace_storage(&storage, operation, args_json)
}

#[napi]
pub fn native_sessions(
    directory: String,
    operation: String,
    args_json: String,
) -> AsyncTask<StorageTask> {
    AsyncTask::new(StorageTask {
        config_dir: directory,
        data_dir: None,
        operation,
        args_json,
    })
}

fn dispatch_json_directory(
    directory: &JsonDirectory,
    operation: &str,
    args: &str,
) -> Result<String> {
    match operation {
        "readOptional" => {
            let [key] = string_arguments(args)?;
            encode(directory.read_text(&key).unwrap_or_default())
        }
        "read" => {
            let [key] = string_arguments(args)?;
            response(directory.read_text(&key))
        }
        "write" => {
            let (key, text, atomic): (String, String, bool) = arguments(args)?;
            response(directory.write_text(&key, &text, atomic))
        }
        "remove" => {
            let [key] = string_arguments(args)?;
            response(directory.remove(&key))
        }
        "exists" => {
            let [key] = string_arguments(args)?;
            encode(directory.exists(&key))
        }
        "list" => {
            let [prefix] = string_arguments(args)?;
            response(directory.list(&prefix))
        }
        _ => Err(Error::new(
            Status::InvalidArg,
            "Unknown JSON directory operation",
        )),
    }
}

fn dispatch_workspace_storage(
    storage: &Storage,
    operation: &str,
    args_json: &str,
) -> Result<String> {
    match operation {
        "sessions.list" => {
            no_arguments(args_json)?;
            encode(storage.sessions().unwrap_or_default())
        }
        "sessions.get" => {
            let [name] = string_arguments(args_json)?;
            response(storage.session(&name))
        }
        "sessions.exists" => {
            let [name] = string_arguments(args_json)?;
            response(storage.session_exists(&name))
        }
        "sessions.count" => {
            no_arguments(args_json)?;
            encode(storage.session_count().unwrap_or_default())
        }
        "sessions.save" => {
            let (session, original): (Session, Option<String>) = arguments(args_json)?;
            response(storage.save_session(&session, original.as_deref()))
        }
        "sessions.remove" => {
            let [name] = string_arguments(args_json)?;
            response(storage.remove_session(&name))
        }
        "tokens.get" => {
            let [start_url] = string_arguments(args_json)?;
            response(storage.get_token(&start_url))
        }
        "tokens.getWithExpired" => {
            let [start_url] = string_arguments(args_json)?;
            response(storage.get_token_with_expired(&start_url))
        }
        "tokens.remove" => {
            let [start_url] = string_arguments(args_json)?;
            response(storage.remove_token(&start_url))
        }
        "tokens.save" => {
            let (url, token, expires_at): (String, String, _) = arguments(args_json)?;
            response(storage.save_token(&url, token, expires_at).map(drop))
        }
        "accounts.get" => {
            let [name] = string_arguments(args_json)?;
            response(storage.account_cache(&name))
        }
        "accounts.save" => {
            let (name, cache): (String, AccountCache) = arguments(args_json)?;
            response(storage.save_account_cache(&name, &cache))
        }
        "accounts.replace" => {
            let (name, previous, updated): (String, Option<AccountCache>, AccountCache) =
                arguments(args_json)?;
            response(storage.replace_account_cache(&name, previous.as_ref(), updated))
        }
        "lastSelected.get" => {
            no_arguments(args_json)?;
            response(storage.last_selected())
        }
        "lastSelected.save" => {
            let (selected,): (LastSelected,) = arguments(args_json)?;
            response(storage.set_last_selected(&selected))
        }
        "lastSession.get" => {
            no_arguments(args_json)?;
            response(storage.last_session())
        }
        "lastSession.save" => {
            let [name] = string_arguments(args_json)?;
            response(storage.set_last_session(&name))
        }
        "lastAccountPerSession.get" => {
            let [name] = string_arguments(args_json)?;
            response(storage.last_account(&name))
        }
        "lastAccountPerSession.getAll" => {
            no_arguments(args_json)?;
            response(storage.last_accounts())
        }
        "lastAccountPerSession.save" => {
            let [name, account_id] = string_arguments(args_json)?;
            response(storage.set_last_account(&name, &account_id))
        }
        "lastProfiles.getAll" => {
            let [name] = string_arguments(args_json)?;
            response(storage.last_profiles(&name))
        }
        "profileNames.getAll" => {
            let [name] = string_arguments(args_json)?;
            response(storage.profile_names(&name))
        }
        "profileNames.get" => {
            let [name, account_name, role] = string_arguments(args_json)?;
            response(storage.profile_name(&name, &account_name, &role))
        }
        "profileNames.getForAccount" => {
            let [name, account_name] = string_arguments(args_json)?;
            response(storage.profile_names_for_account(&name, &account_name))
        }
        "profileNames.save" => {
            let [name, account_name, role, profile] = string_arguments(args_json)?;
            response(storage.set_profile_name(&name, &account_name, &role, Some(&profile)))
        }
        "profileNames.remove" => {
            let [name, account_name, role] = string_arguments(args_json)?;
            response(storage.set_profile_name(&name, &account_name, &role, None))
        }
        "preferredRoles.get" => {
            let [name, account_id] = string_arguments(args_json)?;
            response(storage.preferred_role(&name, &account_id))
        }
        "preferredRoles.getAll" => {
            let [name] = string_arguments(args_json)?;
            response(storage.preferred_roles(&name))
        }
        "preferredRoles.save" => {
            let [name, account_id, role] = string_arguments(args_json)?;
            response(storage.set_preferred_role(&name, &account_id, &role))
        }
        "preferredRegions.get" => {
            let [name, account_id] = string_arguments(args_json)?;
            response(storage.preferred_region(&name, &account_id))
        }
        "preferredRegions.getAll" => {
            let [name] = string_arguments(args_json)?;
            response(storage.preferred_regions(&name))
        }
        "preferredRegions.save" => {
            let [name, account_id, region] = string_arguments(args_json)?;
            response(storage.set_preferred_region(&name, &account_id, &region))
        }
        "accountLayout.get" => {
            let [name] = string_arguments(args_json)?;
            response(storage.account_layout(&name))
        }
        "accountLayout.replace" => {
            let (name, previous, updated): (String, AccountLayout, AccountLayout) =
                arguments(args_json)?;
            response(storage.replace_account_layout(&name, &previous, updated))
        }
        _ => Err(Error::new(
            Status::InvalidArg,
            format!("Unsupported native storage operation: {operation}"),
        )),
    }
}

fn arguments<T: DeserializeOwned>(json: &str) -> Result<T> {
    serde_json::from_str(json).map_err(|error| {
        Error::new(
            Status::InvalidArg,
            format!("Invalid native storage arguments: {error}"),
        )
    })
}

fn string_arguments<const N: usize>(json: &str) -> Result<[String; N]>
where
    [String; N]: DeserializeOwned,
{
    arguments(json)
}

fn no_arguments(json: &str) -> Result<()> {
    let []: [(); 0] = arguments(json)?;
    Ok(())
}

fn response(result: sesh_storage::Result<impl Serialize>) -> Result<String> {
    let value = result.map_err(|error| Error::from_reason(error.to_string()))?;
    encode(value)
}

fn encode(value: impl Serialize) -> Result<String> {
    serde_json::to_string(&value).map_err(|error| Error::from_reason(error.to_string()))
}
