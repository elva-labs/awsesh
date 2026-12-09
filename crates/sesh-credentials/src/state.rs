use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CredentialIdentity<'a> {
    pub profile_name: &'a str,
    pub session_name: &'a str,
    pub account_id: &'a str,
    pub role_name: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveCredential {
    pub profile_name: String,
    pub session_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub expiration: String,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

impl ActiveCredential {
    pub fn identity(&self) -> CredentialIdentity<'_> {
        CredentialIdentity {
            profile_name: &self.profile_name,
            session_name: &self.session_name,
            account_id: &self.account_id,
            role_name: &self.role_name,
        }
    }

    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        DateTime::parse_from_rfc3339(&self.expiration)
            .is_ok_and(|expiration| expiration.timestamp_millis() > now.timestamp_millis())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastSetCredential {
    pub profile_name: String,
    pub session_name: String,
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
    pub set_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

impl LastSetCredential {
    fn identity(&self) -> CredentialIdentity<'_> {
        CredentialIdentity {
            profile_name: &self.profile_name,
            session_name: &self.session_name,
            account_id: &self.account_id,
            role_name: &self.role_name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedCredential {
    #[serde(flatten)]
    pub credential: ActiveCredential,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activation_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Selection {
    Single {
        activation_id: String,
        credential: LastSetCredential,
    },
    AccessSet {
        activation_id: String,
        name: String,
        set_at: String,
        profiles: Vec<ActiveCredential>,
    },
    Profiles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialActivation {
    Single(LastSetCredential),
    AccessSet { name: String, set_at: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum CurrentCredentialSelection {
    Single {
        credential: LastSetCredential,
    },
    AccessSet {
        name: String,
        set_at: String,
        profiles: Vec<ActiveCredential>,
        active_profiles: Vec<ActiveCredential>,
    },
    Profiles {
        active_profiles: Vec<ActiveCredential>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialState {
    pub active: Vec<TrackedCredential>,
    pub selection: Option<Selection>,
}

impl CredentialState {
    pub fn list_active_credentials(&self, now: DateTime<Utc>) -> Vec<ActiveCredential> {
        self.active_for(None, now)
    }

    pub fn select_single(&mut self, credential: LastSetCredential, now: DateTime<Utc>) -> bool {
        self.select_single_with_id(credential, now, Uuid::new_v4().to_string())
    }

    pub(crate) fn select_single_with_id(
        &mut self,
        credential: LastSetCredential,
        now: DateTime<Utc>,
        activation_id: String,
    ) -> bool {
        let Some(previous) = self.active.iter_mut().find(|profile| {
            profile.credential.identity() == credential.identity()
                && profile.credential.is_active(now)
        }) else {
            return false;
        };
        previous.activation_id = Some(activation_id.clone());
        self.selection = Some(Selection::Single {
            activation_id,
            credential,
        });
        true
    }

    pub fn activate_credentials(
        &mut self,
        profiles: &[ActiveCredential],
        activation: CredentialActivation,
    ) {
        let activation_id = Uuid::new_v4().to_string();
        let names: HashSet<_> = profiles
            .iter()
            .map(|profile| profile.profile_name.as_str())
            .collect();
        self.active
            .retain(|profile| !names.contains(profile.credential.profile_name.as_str()));
        self.active.extend(
            profiles
                .iter()
                .cloned()
                .map(|credential| TrackedCredential {
                    credential,
                    activation_id: Some(activation_id.clone()),
                }),
        );
        self.selection = Some(match activation {
            CredentialActivation::Single(credential) => Selection::Single {
                activation_id,
                credential,
            },
            CredentialActivation::AccessSet { name, set_at } => Selection::AccessSet {
                activation_id,
                name,
                set_at,
                profiles: profiles.to_vec(),
            },
        });
    }

    pub fn current_selection(&self, now: DateTime<Utc>) -> Option<CurrentCredentialSelection> {
        match self.selection.as_ref()? {
            Selection::Profiles => {
                let active_profiles = self.list_active_credentials(now);
                (!active_profiles.is_empty())
                    .then_some(CurrentCredentialSelection::Profiles { active_profiles })
            }
            Selection::Single {
                activation_id,
                credential,
            } => self
                .active
                .iter()
                .any(|profile| {
                    profile.activation_id.as_ref() == Some(activation_id)
                        && profile.credential.is_active(now)
                })
                .then(|| CurrentCredentialSelection::Single {
                    credential: credential.clone(),
                }),
            Selection::AccessSet {
                activation_id,
                name,
                set_at,
                profiles,
            } => {
                let active_profiles = self.active_for(Some(activation_id), now);
                (!active_profiles.is_empty()).then(|| CurrentCredentialSelection::AccessSet {
                    name: name.clone(),
                    set_at: set_at.clone(),
                    profiles: profiles.clone(),
                    active_profiles,
                })
            }
        }
    }

    pub fn rename_credential_session(&mut self, original_name: &str, session_name: &str) {
        for profile in &mut self.active {
            if profile.credential.session_name == original_name {
                profile.credential.session_name = session_name.to_owned();
            }
        }
        if let Some(Selection::Single { credential, .. }) = &mut self.selection
            && credential.session_name == original_name
        {
            credential.session_name = session_name.to_owned();
        }
    }

    fn active_for(&self, activation_id: Option<&str>, now: DateTime<Utc>) -> Vec<ActiveCredential> {
        self.active
            .iter()
            .filter(|profile| {
                activation_id.is_none_or(|id| profile.activation_id.as_deref() == Some(id))
                    && profile.credential.is_active(now)
            })
            .map(|profile| profile.credential.clone())
            .collect()
    }
}
