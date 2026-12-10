use napi::{
    bindgen_prelude::Promise, threadsafe_function::ThreadsafeFunction, Error, Result, Status,
};
use napi_derive::napi;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use sesh_sdk::credentials::{
    self as sesh_credentials, AccessSetCredential, ActiveCredential, CredentialIdentity,
    CredentialStore, Credentials, CurrentCredentialSelection, Error as CredentialError,
    LastSetCredential, NamedProfile, ProfileBinding, RoleCredentials, SetCredentialOptions,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub type CallbackArguments = (String, Option<String>);
pub type Callback =
    ThreadsafeFunction<CallbackArguments, Promise<String>, CallbackArguments, Status, false>;

pub fn invoke_callback<T: DeserializeOwned>(
    callback: &Callback,
    operation: &str,
) -> sesh_credentials::Result<T> {
    let response = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(async {
            callback
                .call_async_catch((operation.to_owned(), None))
                .await?
                .await
        })
    })
    .map_err(|error| CredentialError::Invalid(error.to_string()))?;
    let value: Option<T> = serde_json::from_str(&response)
        .map_err(|error| CredentialError::Invalid(error.to_string()))?;
    value.ok_or_else(|| CredentialError::Invalid("SDK callback failed".into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    profile_name: String,
    credentials: RoleCredentials,
    region: Option<String>,
}

impl Profile {
    fn named(&self) -> NamedProfile<'_> {
        NamedProfile {
            profile_name: &self.profile_name,
            credentials: &self.credentials,
            region: self.region.as_deref(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    profile_name: String,
    session_name: String,
    account_id: String,
    role_name: String,
}

#[napi]
pub async fn native_credentials(
    data_dir: Option<String>,
    aws_dir: String,
    operation: String,
    args_json: String,
    callback: Option<Callback>,
) -> Result<String> {
    tokio::task::spawn_blocking(move || dispatch(data_dir, aws_dir, operation, args_json, callback))
        .await
        .map_err(|error| Error::from_reason(error.to_string()))?
}

fn dispatch(
    data_dir: Option<String>,
    aws_dir: String,
    operation: String,
    args_json: String,
    callback: Option<Callback>,
) -> Result<String> {
    let callback = callback.map(Arc::new);
    let validate = || invoke_optional(&callback, "validate");
    let value = if let Some(data_dir) = data_dir {
        let resolver = callback.clone();
        let store =
            CredentialStore::new(Path::new(&data_dir).join("storage"), move || match resolver
                .as_deref()
            {
                Some(callback) => invoke_callback(callback, "directory"),
                None => Ok(PathBuf::from(&aws_dir)),
            });
        tracked(store, &operation, &args_json, validate, &callback)
    } else {
        standalone(Path::new(&aws_dir), &operation, &args_json, validate)
    };
    match value {
        Ok(value) => Ok(json!({ "result": value }).to_string()),
        Err(BindingError::Operation(error)) => {
            Ok(json!({ "error": error_details(error) }).to_string())
        }
        Err(BindingError::Arguments(error)) => Err(error),
    }
}

enum BindingError {
    Arguments(Error),
    Operation(CredentialError),
}

impl From<Error> for BindingError {
    fn from(error: Error) -> Self {
        Self::Arguments(error)
    }
}

fn error_details(error: CredentialError) -> Value {
    match error {
        CredentialError::Rollback {
            operation,
            failures,
        } => json!({
            "message": "Could not commit credential tracking or restore the AWS credentials file",
            "errors": std::iter::once(*operation).chain(failures).map(error_details).collect::<Vec<_>>(),
        }),
        error => json!({ "message": error.to_string() }),
    }
}

fn invoke_optional(
    callback: &Option<Arc<Callback>>,
    operation: &str,
) -> sesh_credentials::Result<()> {
    if let Some(callback) = callback {
        invoke_callback::<bool>(callback, operation)?;
    }
    Ok(())
}

fn standalone(
    directory: &Path,
    operation: &str,
    args: &str,
    commit: impl FnOnce() -> sesh_credentials::Result<()>,
) -> std::result::Result<Value, BindingError> {
    match operation {
        "list" => result(Credentials::list_profiles(directory)),
        "check" => {
            let (targets,): (HashMap<String, bool>,) = arguments(args)?;
            result(Credentials::check_named_profiles(directory, &targets))
        }
        "write" => {
            let (profiles, targets): (Vec<Profile>, Option<HashMap<String, bool>>) =
                arguments(args)?;
            let profiles: Vec<_> = profiles.iter().map(Profile::named).collect();
            result(Credentials::write_profiles(
                directory,
                &profiles,
                targets.as_ref(),
                commit,
            ))
        }
        "remove" => {
            let (names,): (Vec<String>,) = arguments(args)?;
            result(Credentials::remove_profiles(
                directory,
                names.iter().map(String::as_str),
                commit,
            ))
        }
        _ => Err(Error::new(Status::InvalidArg, "Unknown credentials operation").into()),
    }
}

fn tracked(
    store: CredentialStore,
    operation: &str,
    args: &str,
    validate: impl FnOnce() -> sesh_credentials::Result<()>,
    callback: &Option<Arc<Callback>>,
) -> std::result::Result<Value, BindingError> {
    match operation {
        "list" => result(store.list_profiles()),
        "write" => {
            let (profile,): (Profile,) = arguments(args)?;
            result(store.write_profile(profile.named()))
        }
        "remove" => {
            let (name,): (String,) = arguments(args)?;
            result(store.remove_profile(&name))
        }
        "active.list" => result(store.list_active_credentials()),
        "active.forAccount" => {
            let (account,): (String,) = arguments(args)?;
            result(store.active_credentials_for_account(&account))
        }
        "active.save" => {
            let (value,): (ActiveCredential,) = arguments(args)?;
            result(store.save_active_credential(value))
        }
        "active.cleanup" => result(store.cleanup_active_credentials()),
        "active.remove" => {
            let (account, role): (String, String) = arguments(args)?;
            result(store.clear_credential(&account, &role, None))
        }
        "selection" => result(store.current_selection()),
        "single.get" => result(store.current_selection().map(|selection| match selection {
            Some(CurrentCredentialSelection::Single { credential }) => Some(credential),
            _ => None,
        })),
        "single.save" => {
            let (credential,): (LastSetCredential,) = arguments(args)?;
            result(store.select_single(credential))
        }
        "single.clear" => result(store.clear_single_selection()),
        "set" => {
            let (options, remember): (SetCredentialOptions, bool) = arguments(args)?;
            result(store.set_credential(options, remember, validate))
        }
        "clear" => {
            let (account, role, profile): (String, String, Option<String>) = arguments(args)?;
            result(store.clear_credential(&account, &role, profile.as_deref()))
        }
        "clearSession" => {
            let (name, remove): (String, bool) = arguments(args)?;
            result(store.clear_session_credentials(&name, remove))
        }
        "clearAll" => {
            let (remove,) = arguments(args)?;
            result(store.clear_all_credentials(remove))
        }
        "accessSet.check" => {
            let (bindings,): (Vec<ProfileBinding>,) = arguments(args)?;
            result(store.check_access_set_profiles(&bindings))
        }
        "accessSet.write" => {
            let (name, directory, profiles): (String, PathBuf, Vec<AccessSetCredential>) =
                arguments(args)?;
            result(store.write_access_set_credentials(&name, &directory, &profiles, validate))
        }
        "renew" => {
            let (identity,): (Identity,) = arguments(args)?;
            let callback = callback
                .as_deref()
                .ok_or_else(|| Error::new(Status::InvalidArg, "Expected renewal callback"))?;
            let renewal = credentials_result(store.prepare_renewal(CredentialIdentity {
                profile_name: &identity.profile_name,
                session_name: &identity.session_name,
                account_id: &identity.account_id,
                role_name: &identity.role_name,
            }))?;
            let credentials = credentials_result(invoke_callback(callback, "fetch"))?;
            result(store.renew_credential(renewal, &credentials, validate))
        }
        _ => Err(Error::new(Status::InvalidArg, "Unknown tracked credentials operation").into()),
    }
}

fn credentials_result<T>(
    result: sesh_credentials::Result<T>,
) -> std::result::Result<T, BindingError> {
    result.map_err(BindingError::Operation)
}

fn result<T: serde::Serialize>(
    result: sesh_credentials::Result<T>,
) -> std::result::Result<Value, BindingError> {
    Ok(json!(credentials_result(result)?))
}

fn arguments<T: DeserializeOwned>(args: &str) -> Result<T> {
    serde_json::from_str(args).map_err(|error| {
        Error::new(
            Status::InvalidArg,
            format!("Invalid credentials arguments: {error}"),
        )
    })
}
