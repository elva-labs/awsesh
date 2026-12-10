use crate::{Workflow, validation};
use anyhow::Result;
use sesh_core::Snapshot;
use sesh_storage::AccountLayout;
use std::collections::HashSet;

/// Layout operations that return the updated layout without reading a snapshot.
pub struct Layout<'a> {
    pub(crate) workflow: &'a Workflow,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LayoutUpdate {
    Pin { account: String, pinned: bool },
    CollapseFavorites { collapsed: bool },
    SetGroup { account: String, group: String },
    RenameGroup { group: String, renamed: String },
    RemoveGroup { group: String },
    CollapseGroup { group: String, collapsed: bool },
}

impl LayoutUpdate {
    pub fn apply(self, layout: &mut AccountLayout) -> Result<()> {
        match self {
            Self::Pin { account, pinned } => {
                layout.pinned.retain(|id| *id != account);
                if pinned {
                    layout.pinned.push(account);
                }
            }
            Self::CollapseFavorites { collapsed } => layout.favorites_collapsed = Some(collapsed),
            Self::SetGroup { account, group } => {
                if group.is_empty() {
                    layout.groups.remove(&account);
                } else {
                    validation::group(&group)?;
                    layout.groups.insert(account, group);
                }
            }
            Self::RenameGroup { group, renamed } => {
                validation::group(&renamed)?;
                for value in layout.groups.values_mut().chain(&mut layout.collapsed) {
                    if *value == group {
                        value.clone_from(&renamed);
                    }
                }
                let mut seen = HashSet::new();
                layout.collapsed.retain(|value| seen.insert(value.clone()));
            }
            Self::RemoveGroup { group } => {
                layout.groups.retain(|_, value| *value != group);
                layout.collapsed.retain(|value| *value != group);
            }
            Self::CollapseGroup { group, collapsed } => {
                if !group.is_empty() {
                    validation::group(&group)?;
                }
                layout.collapsed.retain(|value| *value != group);
                if collapsed {
                    layout.collapsed.push(group);
                }
            }
        }
        Ok(())
    }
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
        operation: LayoutUpdate,
    ) -> Result<AccountLayout> {
        let _mutation = self.workflow.mutation();
        let session = self.workflow.session(name)?;
        if let Some(account_id) = account_id {
            self.workflow.account(&session, account_id)?;
        }
        if self.workflow.data_backend.is_some() {
            return self.workflow.data(
                "accountLayout.updateAndGet",
                (name, operation),
                || unreachable!(),
            );
        }
        self.workflow
            .storage
            .update_account_layout(name, |layout| operation.apply(layout))
    }

    pub fn pin_account(&self, name: &str, account_id: &str, pinned: bool) -> Result<AccountLayout> {
        self.update(
            name,
            Some(account_id),
            LayoutUpdate::Pin {
                account: account_id.into(),
                pinned,
            },
        )
    }

    pub fn collapse_favorites(&self, name: &str, collapsed: bool) -> Result<AccountLayout> {
        self.update(name, None, LayoutUpdate::CollapseFavorites { collapsed })
    }

    pub fn set_account_group(
        &self,
        name: &str,
        account_id: &str,
        group: &str,
    ) -> Result<AccountLayout> {
        self.update(
            name,
            Some(account_id),
            LayoutUpdate::SetGroup {
                account: account_id.into(),
                group: group.into(),
            },
        )
    }

    pub fn rename_account_group(
        &self,
        name: &str,
        group: &str,
        renamed: &str,
    ) -> Result<AccountLayout> {
        self.update(
            name,
            None,
            LayoutUpdate::RenameGroup {
                group: group.into(),
                renamed: renamed.into(),
            },
        )
    }

    pub fn remove_account_group(&self, name: &str, group: &str) -> Result<AccountLayout> {
        self.update(
            name,
            None,
            LayoutUpdate::RemoveGroup {
                group: group.into(),
            },
        )
    }

    pub fn collapse_account_group(
        &self,
        name: &str,
        group: &str,
        collapsed: bool,
    ) -> Result<AccountLayout> {
        self.update(
            name,
            None,
            LayoutUpdate::CollapseGroup {
                group: group.into(),
                collapsed,
            },
        )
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
