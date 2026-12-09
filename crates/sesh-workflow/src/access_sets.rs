use crate::{AccessProfile, AccessSet, ProfileBinding, Workflow};
use anyhow::Result;
use sesh_profile_access::ProfileAccess;
use sesh_profiles::{ProfileGroup, ProfileSets};
use std::collections::{BTreeMap, btree_map::Entry};

impl Workflow {
    pub fn list_access_sets(&self) -> Result<Vec<AccessSet>> {
        let mut names = BTreeMap::new();
        Ok(self
            .groups
            .list()?
            .into_iter()
            .map(|group| self.access_set_with_account_names(group, &mut names))
            .collect())
    }

    pub async fn save_access_set(
        &self,
        name: &str,
        profiles: &[ProfileBinding],
        original: Option<(&str, &[ProfileBinding])>,
    ) -> Result<AccessSet> {
        let _changes = self.access_set_changes.lock().await;
        let original = original.map(|(name, profiles)| ProfileGroup {
            name: name.to_owned(),
            profiles: profiles.to_vec(),
        });
        let access = ProfileSets::new(ProfileAccess::new(self.storage.clone()));
        self.groups
            .save_checked(name, profiles, original.as_ref(), |profiles| {
                access.resolve(profiles)
            })
            .await?;
        let group = ProfileGroup {
            name: name.to_owned(),
            profiles: profiles.to_vec(),
        };
        Ok(self.access_set_with_account_names(group, &mut BTreeMap::new()))
    }

    pub async fn remove_access_set(&self, name: &str, original: &[ProfileBinding]) -> Result<()> {
        let _changes = self.access_set_changes.lock().await;
        let group = ProfileGroup {
            name: name.to_owned(),
            profiles: original.to_vec(),
        };
        self.groups.remove_checked(name, &group).await?;
        Ok(())
    }

    fn access_set_with_account_names(
        &self,
        group: ProfileGroup,
        names: &mut BTreeMap<String, BTreeMap<String, String>>,
    ) -> AccessSet {
        let mut profiles = Vec::with_capacity(group.profiles.len());
        for binding in group.profiles {
            let accounts = match names.entry(binding.session_name.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(
                    self.storage
                        .account_cache(&binding.session_name)
                        .ok()
                        .flatten()
                        .into_iter()
                        .flat_map(|cache| cache.accounts)
                        .filter(|account| !account.name.is_empty())
                        .map(|account| (account.account_id, account.name))
                        .collect(),
                ),
            };
            profiles.push(AccessProfile {
                alias: binding.alias,
                session_name: binding.session_name,
                account_name: accounts.get(&binding.account_id).cloned(),
                account_id: binding.account_id,
                role_name: binding.role_name,
            });
        }
        AccessSet {
            name: group.name,
            profiles,
        }
    }
}
