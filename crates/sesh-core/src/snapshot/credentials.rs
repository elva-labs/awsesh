use super::storage::{Storage, read_json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credential {
    pub profile_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub session_name: String,
    pub expiration: String,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PreviousCredential {
    pub(super) profile_name: String,
    pub(super) session_name: String,
    pub(super) account_id: String,
    role_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrackedCredential {
    #[serde(flatten)]
    credential: Credential,
    activation_id: Option<String>,
}

pub(super) struct LiveCredentials {
    pub(super) active: Vec<Credential>,
    pub(super) previous: Option<PreviousCredential>,
}

impl Storage<'_> {
    pub(super) fn credentials(&self, now: DateTime<Utc>) -> Result<LiveCredentials, String> {
        let path = self.data_file("credentials/active");
        let state = match read_json::<Value>(&path) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(error) => return Err(error.to_string()),
        };
        let (records, legacy) = match &state {
            Value::Null => ([].as_slice(), true),
            Value::Array(records) => (records.as_slice(), true),
            Value::Object(_) => (
                state["active"]
                    .as_array()
                    .ok_or("Invalid active credential tracking state")?
                    .as_slice(),
                false,
            ),
            _ => return Err("Invalid active credential tracking state".into()),
        };
        let active = records
            .iter()
            .filter(|record| {
                record["expiration"]
                    .as_str()
                    .and_then(|expiration| DateTime::parse_from_rfc3339(expiration).ok())
                    .is_some_and(|expiration| expiration > now)
            })
            .map(|record| {
                serde_json::from_value::<TrackedCredential>(record.clone())
                    .map_err(|_| "Invalid active credential record")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let previous = if legacy {
            self.read::<PreviousCredential>("credentials/last-set")
                .filter(|previous| {
                    active.iter().any(|tracked| {
                        let credential = &tracked.credential;
                        credential.profile_name == previous.profile_name
                            && credential.session_name == previous.session_name
                            && credential.account_id == previous.account_id
                            && credential.role_name == previous.role_name
                    })
                })
        } else {
            let selection = &state["selection"];
            let activation_id = selection["activationId"].as_str();
            if selection["kind"].as_str() == Some("single")
                && active
                    .iter()
                    .any(|record| record.activation_id.as_deref() == activation_id)
            {
                serde_json::from_value(selection["credential"].clone()).ok()
            } else {
                None
            }
        };
        Ok(LiveCredentials {
            active: active.into_iter().map(|record| record.credential).collect(),
            previous,
        })
    }
}
