use crate::{Workflow, validation};
use anyhow::Result;
use sesh_core::Snapshot;
use sesh_storage::AccountLayout;
use std::collections::HashSet;

/// Layout operations that return the updated layout without reading a snapshot.
pub struct Layout<'a> {
    pub(crate) workflow: &'a Workflow,
}

impl Layout<'_> {
    pub fn favorites_collapsed(&self, name: &str) -> Result<bool> {
        Ok(self
            .workflow
            .storage
            .account_layout(name)?
            .favorites_collapsed
            .unwrap_or_default())
    }

    fn update(
        &self,
        name: &str,
        account_id: Option<&str>,
        operation: impl FnOnce(&mut AccountLayout) -> Result<()>,
    ) -> Result<AccountLayout> {
        let _mutation = self.workflow.mutation();
        let session = self.workflow.session(name)?;
        if let Some(account_id) = account_id {
            self.workflow.account(&session, account_id)?;
        }
        self.workflow.storage.update_account_layout(name, operation)
    }

    pub fn pin_account(&self, name: &str, account_id: &str, pinned: bool) -> Result<AccountLayout> {
        self.update(name, Some(account_id), |layout| {
            layout.pinned.retain(|id| id != account_id);
            if pinned {
                layout.pinned.push(account_id.to_owned());
            }
            Ok(())
        })
    }

    pub fn collapse_favorites(&self, name: &str, collapsed: bool) -> Result<AccountLayout> {
        self.update(name, None, |layout| {
            layout.favorites_collapsed = Some(collapsed);
            Ok(())
        })
    }

    pub fn set_account_group(
        &self,
        name: &str,
        account_id: &str,
        group: &str,
    ) -> Result<AccountLayout> {
        self.update(name, Some(account_id), |layout| {
            if group.is_empty() {
                layout.groups.remove(account_id);
            } else {
                validation::group(group)?;
                layout
                    .groups
                    .insert(account_id.to_owned(), group.to_owned());
            }
            Ok(())
        })
    }

    pub fn rename_account_group(
        &self,
        name: &str,
        group: &str,
        renamed: &str,
    ) -> Result<AccountLayout> {
        self.update(name, None, |layout| {
            validation::group(renamed)?;
            for value in layout.groups.values_mut().chain(&mut layout.collapsed) {
                if value == group {
                    *value = renamed.to_owned();
                }
            }
            let mut seen = HashSet::new();
            layout.collapsed.retain(|value| seen.insert(value.clone()));
            Ok(())
        })
    }

    pub fn remove_account_group(&self, name: &str, group: &str) -> Result<AccountLayout> {
        self.update(name, None, |layout| {
            layout.groups.retain(|_, value| value != group);
            layout.collapsed.retain(|value| value != group);
            Ok(())
        })
    }

    pub fn collapse_account_group(
        &self,
        name: &str,
        group: &str,
        collapsed: bool,
    ) -> Result<AccountLayout> {
        self.update(name, None, |layout| {
            if !group.is_empty() {
                validation::group(group)?;
            }
            layout.collapsed.retain(|value| value != group);
            if collapsed {
                layout.collapsed.push(group.to_owned());
            }
            Ok(())
        })
    }
}

impl Workflow {
    pub fn layout(&self) -> Layout<'_> {
        Layout { workflow: self }
    }

    pub fn pin_account(&self, name: &str, account_id: &str, pinned: bool) -> Result<Snapshot> {
        self.layout().pin_account(name, account_id, pinned)?;
        self.snapshot(Some(name), false)
    }

    pub fn set_account_group(&self, name: &str, account_id: &str, group: &str) -> Result<Snapshot> {
        self.layout().set_account_group(name, account_id, group)?;
        self.snapshot(Some(name), false)
    }

    pub fn rename_account_group(&self, name: &str, group: &str, renamed: &str) -> Result<Snapshot> {
        self.layout().rename_account_group(name, group, renamed)?;
        self.snapshot(Some(name), false)
    }

    pub fn remove_account_group(&self, name: &str, group: &str) -> Result<Snapshot> {
        self.layout().remove_account_group(name, group)?;
        self.snapshot(Some(name), false)
    }

    pub fn collapse_account_group(
        &self,
        name: &str,
        group: &str,
        collapsed: bool,
    ) -> Result<Snapshot> {
        self.layout()
            .collapse_account_group(name, group, collapsed)?;
        self.snapshot(Some(name), false)
    }
}
