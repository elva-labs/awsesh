use crate::{
    BySession, Result, Storage, StringMap,
    filesystem::{Change, LockedStorage},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::path::PathBuf;

const SESSION_MAPS: [&str; 6] = [
    "last-accounts",
    "last-profiles",
    "profile-names",
    "preferred-roles",
    "preferred-regions",
    "account-layout",
];

pub type AccountProfileNames = BySession<StringMap>;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountLayout {
    pub pinned: Vec<String>,
    pub groups: StringMap,
    pub collapsed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorites_collapsed: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastSelected {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AccountPreference {
    pub preferred_role: Option<String>,
    pub preferred_region: Option<String>,
    pub last_profile: Option<String>,
    pub profile_names: StringMap,
}

impl Storage {
    pub fn last_session(&self) -> Result<Option<String>> {
        let value: LastSelected = self.preference("last-session")?;
        Ok(value.session)
    }

    pub fn set_last_session(&self, session: &str) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        locked.write(
            &self.preference_path("last-session"),
            &LastSelected {
                session: Some(session.to_owned()),
                ..LastSelected::default()
            },
        )
    }

    pub fn last_selected(&self) -> Result<LastSelected> {
        self.preference("last-selected")
    }

    /// Merge supplied fields into the previous selection.
    pub fn set_last_selected(&self, selected: &LastSelected) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        let mut current = self.last_selected()?;
        current.session = selected.session.clone().or(current.session);
        current.account = selected.account.clone().or(current.account);
        current.role = selected.role.clone().or(current.role);
        locked.write(&self.preference_path("last-selected"), &current)
    }

    /// Merge supplied keys. An explicit `None` clears that selection.
    pub fn patch_last_selected(
        &self,
        patch: &std::collections::BTreeMap<String, Option<String>>,
    ) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        let mut current = self.last_selected()?;
        for (field, destination) in [
            ("session", &mut current.session),
            ("account", &mut current.account),
            ("role", &mut current.role),
        ] {
            if let Some(value) = patch.get(field) {
                destination.clone_from(value);
            }
        }
        locked.write(&self.preference_path("last-selected"), &current)
    }

    pub fn last_account(&self, session: &str) -> Result<Option<String>> {
        Ok(self.last_accounts()?.remove(session))
    }

    pub fn last_accounts(&self) -> Result<StringMap> {
        self.preference("last-accounts")
    }

    pub fn set_last_account(&self, session: &str, account_id: &str) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        let mut values = self.last_accounts()?;
        values.insert(session.to_owned(), account_id.to_owned());
        locked.write(&self.preference_path("last-accounts"), &values)
    }

    pub fn last_profiles(&self, session: &str) -> Result<StringMap> {
        self.session_preference("last-profiles", session)
    }

    pub fn preferred_roles(&self, session: &str) -> Result<StringMap> {
        self.session_preference("preferred-roles", session)
    }

    pub fn preferred_role(&self, session: &str, account_id: &str) -> Result<Option<String>> {
        Ok(self.preferred_roles(session)?.remove(account_id))
    }

    pub fn set_preferred_role(&self, session: &str, account_id: &str, role: &str) -> Result<()> {
        self.set_account_value("preferred-roles", session, account_id, role)
    }

    pub fn preferred_regions(&self, session: &str) -> Result<StringMap> {
        self.session_preference("preferred-regions", session)
    }

    pub fn preferred_region(&self, session: &str, account_id: &str) -> Result<Option<String>> {
        Ok(self.preferred_regions(session)?.remove(account_id))
    }

    pub fn set_preferred_region(
        &self,
        session: &str,
        account_id: &str,
        region: &str,
    ) -> Result<()> {
        self.set_account_value("preferred-regions", session, account_id, region)
    }

    pub fn profile_names(&self, session: &str) -> Result<AccountProfileNames> {
        self.session_preference("profile-names", session)
    }

    pub fn profile_names_for_account(
        &self,
        session: &str,
        account_name: &str,
    ) -> Result<StringMap> {
        Ok(self
            .profile_names(session)?
            .remove(account_name)
            .unwrap_or_default())
    }

    pub fn profile_name(
        &self,
        session: &str,
        account_name: &str,
        role: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .profile_names_for_account(session, account_name)?
            .remove(role))
    }

    /// Set a role's custom profile name, or remove it and prune empty entries.
    pub fn set_profile_name(
        &self,
        session: &str,
        account_name: &str,
        role: &str,
        profile: Option<&str>,
    ) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        let mut values: BySession<AccountProfileNames> = self.preference("profile-names")?;
        if let Some(profile) = profile {
            values
                .entry(session.to_owned())
                .or_default()
                .entry(account_name.to_owned())
                .or_default()
                .insert(role.to_owned(), profile.to_owned());
        } else if let Some(accounts) = values.get_mut(session) {
            if let Some(roles) = accounts.get_mut(account_name) {
                roles.remove(role);
                if roles.is_empty() {
                    accounts.remove(account_name);
                }
            }
            if accounts.is_empty() {
                values.remove(session);
            }
        }
        locked.write(&self.preference_path("profile-names"), &values)
    }

    pub fn account_preference(
        &self,
        session: &str,
        account_id: &str,
        account_name: &str,
    ) -> Result<AccountPreference> {
        Ok(AccountPreference {
            preferred_role: self.preferred_role(session, account_id)?,
            preferred_region: self.preferred_region(session, account_id)?,
            last_profile: self.last_profiles(session)?.remove(account_id),
            profile_names: self.profile_names_for_account(session, account_name)?,
        })
    }

    pub fn account_layout(&self, session: &str) -> Result<AccountLayout> {
        self.session_preference("account-layout", session)
    }

    /// Commit an update calculated by a caller from a previous read.
    pub fn replace_account_layout(
        &self,
        session: &str,
        previous: &AccountLayout,
        updated: AccountLayout,
    ) -> Result<AccountLayout> {
        self.update_account_layout(session, |layout| {
            if layout != previous {
                return Err(crate::Error::AccountLayoutChanged);
            }
            *layout = updated;
            Ok(())
        })
    }

    /// Run a layout update under the storage lock. The callback must not mutate storage.
    pub fn update_account_layout<E: From<crate::Error>>(
        &self,
        session: &str,
        update: impl FnOnce(&mut AccountLayout) -> std::result::Result<(), E>,
    ) -> std::result::Result<AccountLayout, E> {
        let locked = self.lock_for_mutation()?;
        let mut values: BySession<AccountLayout> = self.preference("account-layout")?;
        let layout = values.entry(session.to_owned()).or_default();
        update(layout)?;
        let updated = layout.clone();
        locked.write(&self.preference_path("account-layout"), &values)?;
        Ok(updated)
    }

    fn set_account_value(
        &self,
        key: &str,
        session: &str,
        account_id: &str,
        value: &str,
    ) -> Result<()> {
        let locked = self.lock_for_mutation()?;
        let mut values: BySession<StringMap> = self.preference(key)?;
        values
            .entry(session.to_owned())
            .or_default()
            .insert(account_id.to_owned(), value.to_owned());
        locked.write(&self.preference_path(key), &values)
    }

    fn preference_path(&self, key: &str) -> PathBuf {
        self.data_path("preference").join(format!("{key}.json"))
    }

    fn preference<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        Ok(self
            .read_optional_record(&self.preference_path(key))?
            .unwrap_or_default())
    }

    fn session_preference<T: DeserializeOwned + Default>(
        &self,
        key: &str,
        session: &str,
    ) -> Result<T> {
        Ok(self
            .preference::<BySession<T>>(key)?
            .remove(session)
            .unwrap_or_default())
    }
}

impl LockedStorage<'_> {
    pub(super) fn rename_preferences(&self, from: &str, to: &str) -> Result<Vec<Change>> {
        let storage = self.storage;
        let mut changes = Vec::new();
        for key in SESSION_MAPS {
            let mut values: BySession<Value> = storage.preference(key)?;
            if let Some(value) = values.remove(from) {
                values.insert(to.to_owned(), value);
                changes.push(Change::write(storage.preference_path(key), &values)?);
            }
        }
        for key in ["last-session", "last-selected"] {
            let mut values: BySession<Value> = storage.preference(key)?;
            if values.get("session").and_then(Value::as_str) == Some(from) {
                values.insert("session".to_owned(), Value::String(to.to_owned()));
                changes.push(Change::write(storage.preference_path(key), &values)?);
            }
        }
        Ok(changes)
    }
}
