use crate::credentials::Callback;
use napi::{Error, Result, Status};
use napi_derive::napi;
use serde_json::{json, Value};
use sesh_sdk::{
    profiles::{
        self as sesh_profiles, read_profile_bindings, EnvironmentOptions, ProfileGroups,
        ProfileSets,
    },
    storage::Storage,
    ProfileAccess,
};
use std::{collections::BTreeMap, ffi::OsString, path::Path};

#[napi]
pub async fn native_profiles(
    config_dir: String,
    data_dir: String,
    operation: String,
    args_json: String,
    environment: String,
    callback: Option<Callback>,
) -> Result<String> {
    let args: Vec<Value> = serde_json::from_str(&args_json).map_err(error)?;
    let environment = serde_json::from_str(&environment).map_err(error)?;
    let sets = ProfileSets::new(
        ProfileAccess::new(Storage::new(&config_dir, data_dir).with_tolerant_reads())
            .with_sso_environment(environment),
    );
    let groups = ProfileGroups::new(Path::new(&config_dir).join("profile-groups"));
    let name = || {
        args.first()
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new(Status::InvalidArg, "Expected a string argument"))
    };
    let bindings = |index: usize, allow_empty| {
        read_profile_bindings(args.get(index).cloned().unwrap_or_default(), allow_empty)
            .map_err(error)
    };
    let value = match operation.as_str() {
        "resolve" => json!(sets.resolve(&bindings(0, false)?).await.map_err(error)?),
        "credentialProcess" => {
            let binding = args.first().cloned().unwrap_or_default();
            return Ok(match sets.credential_process_value(binding).await {
                Ok(output) => crate::sso::envelope(Ok(json!(output))),
                Err(sesh_profiles::Error::Access(sesh_profiles::AccessError::Other(source))) => {
                    match source.downcast::<sesh_sdk::sso::Error>() {
                        Ok(source) => crate::sso::envelope(Err((*source).into())),
                        Err(source) => return Err(error(source)),
                    }
                }
                Err(source) => return Err(error(source)),
            });
        }
        "withEnvironment" => {
            let callback = callback
                .ok_or_else(|| Error::new(Status::InvalidArg, "Expected environment callback"))?;
            let profiles = bindings(0, false)?;
            let command: Vec<String> =
                serde_json::from_value(args.get(1).cloned().unwrap_or_default()).map_err(error)?;
            let command: Vec<_> = command.iter().map(String::as_str).collect();
            let environment: BTreeMap<String, String> =
                serde_json::from_value(args.get(2).cloned().unwrap_or_default()).map_err(error)?;
            let environment: BTreeMap<OsString, OsString> = environment
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect();
            sets.with_environment(
                &profiles,
                EnvironmentOptions {
                    credential_command: &command,
                    env: Some(&environment),
                    temp_parent: None,
                },
                |environment| async move {
                    let variables: BTreeMap<_, _> = environment
                        .variables()
                        .iter()
                        .map(|(key, value)| (key.to_string_lossy(), value.to_string_lossy()))
                        .collect();
                    let args = ("environment".to_owned(), Some(json!(variables).to_string()));
                    let response = callback
                        .call_async_catch(args)
                        .await
                        .map_err(callback_error)?
                        .await
                        .map_err(callback_error)?;
                    if response == "true" {
                        Ok(())
                    } else {
                        Err(callback_error("SDK callback failed"))
                    }
                },
            )
            .await
            .map_err(error)?;
            Value::Null
        }
        "groups.get" => json!(groups.get(name()?).map_err(error)?),
        "groups.list" => json!(groups.list().map_err(error)?),
        "groups.save" => {
            groups
                .save(name()?, &bindings(1, true)?, |profiles| {
                    sets.resolve(profiles)
                })
                .await
                .map_err(error)?;
            Value::Null
        }
        "groups.remove" => {
            groups.remove(name()?).await.map_err(error)?;
            Value::Null
        }
        _ => return Err(Error::new(Status::InvalidArg, "Unknown profile operation")),
    };
    Ok(value.to_string())
}

fn error(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}

fn callback_error(error: impl std::fmt::Display) -> sesh_profiles::Error {
    std::io::Error::other(error.to_string()).into()
}
