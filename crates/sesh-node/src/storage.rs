use napi::bindgen_prelude::{AsyncTask, Env};
use napi::{Error, Result, Status, Task};
use napi_derive::napi;
use serde::{de::DeserializeOwned, Serialize};
use sesh_storage::{LastSelected, Storage};
use std::{fs, path::Path};

pub struct StorageTask {
    config_dir: String,
    data_dir: String,
    operation: String,
    args_json: String,
}

impl Task for StorageTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        dispatch_storage(
            &self.config_dir,
            &self.data_dir,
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
        data_dir,
        operation,
        args_json,
    })
}

fn dispatch_storage(
    config_dir: &str,
    data_dir: &str,
    operation: &str,
    args_json: &str,
) -> Result<String> {
    if operation == "storage.readText" {
        let [key] = string_arguments(args_json)?;
        return encode(read_storage_text(Path::new(data_dir), &key)?);
    }

    let storage = Storage::new(config_dir, data_dir);
    match operation {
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
            response(storage.session_count())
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
        _ => Err(Error::new(
            Status::InvalidArg,
            format!("Unsupported native storage operation: {operation}"),
        )),
    }
}

fn read_storage_text(data_dir: &Path, key: &str) -> Result<Option<String>> {
    let known_key = match key {
        "credentials/last-set"
        | "preference/account-layout"
        | "preference/last-accounts"
        | "preference/last-profiles"
        | "preference/last-selected"
        | "preference/last-session"
        | "preference/preferred-regions"
        | "preference/preferred-roles"
        | "preference/profile-names" => true,
        _ => {
            key.strip_prefix("token/")
                .is_some_and(|digest| is_storage_digest(digest, 16))
                || key
                    .strip_prefix("accounts/by-name/")
                    .is_some_and(|digest| is_storage_digest(digest, 64))
        }
    };
    if !known_key {
        return Err(Error::new(
            Status::InvalidArg,
            "The storage key is not supported by the native read",
        ));
    }

    let root = data_dir.join("storage");
    let path = root.join(format!("{key}.json"));
    // Let the SDK handle legacy filesystem layouts, including symbolic links.
    for entry in path.ancestors() {
        if let Ok(metadata) = fs::symlink_metadata(entry) {
            let supported = if entry == path {
                metadata.is_file()
            } else {
                metadata.is_dir()
            };
            if !supported {
                return Err(Error::from_reason("Unsupported native storage path"));
            }
        }
        if entry == root {
            break;
        }
    }

    // Pass the text to the SDK's own JSON parser. Parsing and re-encoding
    // here would change property order, duplicate keys, or number handling.
    Ok(fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

fn is_storage_digest(digest: &str, len: usize) -> bool {
    digest.len() == len
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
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
