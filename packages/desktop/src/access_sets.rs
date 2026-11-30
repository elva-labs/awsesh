use crate::{
    Account, Form, Sesh, Tx,
    sdk::{AccessProfile, AccessSet},
    suggested_profile_name,
};
use rune::TextEdit;
use rune_kit::ComboboxState;
use serde_json::{Value, json};

#[derive(Default)]
pub struct AccessSets {
    pub sets: Option<Vec<AccessSet>>,
    pub selected: Option<String>,
    pub search: TextEdit,
    pub profile_search: TextEdit,
    pub member: MemberEditor,
    pub load_error: Option<String>,
}

#[derive(Default)]
pub struct MemberEditor {
    pub session: ComboboxState,
    pub account: ComboboxState,
    pub role: ComboboxState,
    pub accounts: Vec<Account>,
}

impl AccessSets {
    pub fn selected(&self) -> Option<&AccessSet> {
        let name = self.selected.as_ref()?;
        self.sets.as_ref()?.iter().find(|set| set.name == *name)
    }

    pub fn visible(&self) -> impl Iterator<Item = &AccessSet> {
        let query = self.search.text.to_ascii_lowercase();
        self.sets
            .iter()
            .flatten()
            .filter(move |set| query.split_whitespace().all(|part| set.name.contains(part)))
    }

    pub fn visible_profiles<'a>(
        &'a self,
        set: &'a AccessSet,
    ) -> impl Iterator<Item = &'a AccessProfile> {
        let query = self.profile_search.text.to_lowercase();
        set.profiles.iter().filter(move |profile| {
            if query.trim().is_empty() {
                return true;
            }
            let fields = [
                profile.account_name().to_lowercase(),
                profile.alias.to_lowercase(),
                profile.role_name.to_lowercase(),
            ];
            query.split_whitespace().all(|part| {
                profile.account_id.contains(part) || fields.iter().any(|field| field.contains(part))
            })
        })
    }
}

pub fn row_key(name: &str) -> String {
    format!("access-set-row-{name}")
}

pub fn submission(mut args: Value) -> Value {
    if let Some(name) = args
        .as_object_mut()
        .and_then(|args| args.remove("accessSetName"))
    {
        args["name"] = name;
    }
    if let Some(alias) = args
        .as_object_mut()
        .and_then(|args| args.remove("replaceAlias"))
    {
        let profile = json!({"alias": args["alias"], "sessionName": args["sessionName"], "accountId": args["accountId"], "roleName": args["roleName"]});
        if let Some(profiles) = args["profiles"].as_array_mut() {
            if let Some(existing) = profiles.iter_mut().find(|item| item["alias"] == alias) {
                *existing = profile;
            } else {
                profiles.push(profile);
            }
        }
    }
    args
}

fn original(set: &AccessSet) -> Value {
    json!({"name": set.name, "originalName": set.name, "originalProfiles": set.profiles})
}

impl Form {
    pub fn access_account_in_use(&self, account_id: &str) -> bool {
        let Some(replaced_alias) = self.args.get("replaceAlias") else {
            return false;
        };
        self.args["profiles"].as_array().is_some_and(|profiles| {
            profiles.iter().any(|profile| {
                profile["alias"] != *replaced_alias
                    && profile["accountId"].as_str() == Some(account_id)
            })
        })
    }
}

impl Sesh {
    pub fn suggested_access_alias(&self, form: &Form) -> Option<String> {
        let account_id = form.field("accountId").trim();
        let role = form.field("roleName").trim();
        if account_id.len() != 12
            || !account_id.bytes().all(|byte| byte.is_ascii_digit())
            || role.is_empty()
        {
            return None;
        }
        let snapshot_accounts = if self.data.session.as_deref() == Some(form.field("sessionName")) {
            self.data.accounts.as_slice()
        } else {
            &[]
        };
        let account_name = self
            .access_sets
            .member
            .accounts
            .iter()
            .chain(snapshot_accounts)
            .find(|account| account.account_id == account_id)
            .map(|account| account.name.as_str())
            .unwrap_or_default();
        Some(suggested_profile_name(account_name, account_id, role))
    }

    pub fn assuming_access_set(&self) -> bool {
        self.active
            .iter()
            .chain(&self.requests)
            .any(|request| request.operation == "assumeAccessSet")
    }

    pub fn edit_access_set(&mut self, tx: &mut Tx) {
        let Some(set) = self.access_sets.selected() else {
            return;
        };
        self.show_form(
            "Rename access set",
            "Use lowercase letters, digits, hyphens or underscores.",
            vec![("accessSetName", set.name.clone())],
            "saveAccessSet",
            json!({"profiles": set.profiles, "originalName": set.name, "originalProfiles": set.profiles}),
            tx,
        );
    }

    pub fn delete_access_set(&mut self, tx: &mut Tx) {
        let Some(set) = self.access_sets.selected() else {
            return;
        };
        self.show_form(
            "Delete access set?",
            &format!("Delete ‘{}’ and all of its profile bindings?", set.name),
            vec![],
            "removeAccessSet",
            original(set),
            tx,
        );
    }

    pub fn edit_access_profile(&mut self, creating: bool, alias: Option<String>, tx: &mut Tx) {
        let set = self.access_sets.selected();
        if !creating && set.is_none() {
            return;
        }
        let current = alias
            .as_ref()
            .and_then(|alias| set?.profiles.iter().find(|profile| profile.alias == *alias));
        if alias.is_some() && current.is_none() {
            return;
        }
        let session = current
            .map(|profile| profile.session_name.clone())
            .or_else(|| self.data.session.clone())
            .or_else(|| {
                self.data
                    .sessions
                    .first()
                    .map(|session| session.name.clone())
            })
            .unwrap_or_default();
        let mut fields = Vec::new();
        if creating {
            fields.push(("accessSetName", String::new()));
        }
        fields.extend([
            (
                "alias",
                current
                    .map(|profile| profile.alias.clone())
                    .unwrap_or_default(),
            ),
            ("sessionName", session),
            (
                "accountId",
                current
                    .map(|profile| profile.account_id.clone())
                    .unwrap_or_default(),
            ),
            (
                "roleName",
                current
                    .map(|profile| profile.role_name.clone())
                    .unwrap_or_default(),
            ),
        ]);
        let mut args = if creating {
            json!({"profiles": []})
        } else if let Some(set) = set {
            let mut args = original(set);
            args["profiles"] = json!(set.profiles);
            args
        } else {
            return;
        };
        args["replaceAlias"] = json!(alias);
        let (title, description) = if creating {
            (
                "Create access set",
                "Name the set and add its first AWS profile.",
            )
        } else if alias.is_some() {
            (
                "Edit profile",
                "Update the alias or the AWS identity it selects.",
            )
        } else {
            (
                "Add profile",
                "Add an SSO account and role to this access set.",
            )
        };
        self.show_form(title, description, fields, "saveAccessSet", args, tx);
        self.access_sets.member = MemberEditor::default();
        self.load_access_choices(false, false);
    }

    pub fn remove_access_profile(&mut self, alias: &str, tx: &mut Tx) {
        let Some(set) = self.access_sets.selected() else {
            return;
        };
        if set.profiles.len() <= 1 || !set.profiles.iter().any(|profile| profile.alias == alias) {
            return;
        }
        let mut args = original(set);
        args["profiles"] = json!(
            set.profiles
                .iter()
                .filter(|profile| profile.alias != alias)
                .collect::<Vec<_>>()
        );
        self.show_form(
            "Remove profile?",
            &format!("Remove ‘{alias}’ from ‘{}’?", set.name),
            vec![],
            "saveAccessSet",
            args,
            tx,
        );
        if let Some(form) = &mut self.form {
            form.destructive = true;
        }
    }

    pub fn load_access_choices(&mut self, roles: bool, refresh: bool) {
        let Some(form) = &self.form else { return };
        let session = form.field("sessionName");
        let account = form.field("accountId");
        if session.is_empty() || (roles && account.is_empty()) {
            return;
        }
        let operation = if roles {
            "accessSetRoles"
        } else {
            "accessSetAccounts"
        };
        let args = json!({"name": session, "accountId": account, "refresh": refresh});
        let id = form.id;
        self.error = false;
        self.request_for_form(operation, args, Some(id));
    }

    pub fn select_access_choice(&mut self, field: &str, value: &str) {
        let Some(form) = &mut self.form else { return };
        if form.field(field) == value {
            return;
        }
        for (key, edit) in &mut form.fields {
            if key == field {
                *edit = TextEdit::new(value);
            } else if (field == "sessionName" && key == "accountId")
                || (field != "roleName" && key == "roleName")
            {
                edit.clear();
            }
        }
        if field == "sessionName" {
            self.access_sets.member.accounts.clear();
            self.access_sets.member.account.close();
            self.access_sets.member.role.close();
            self.load_access_choices(false, false);
        } else if field == "accountId"
            && self
                .access_sets
                .member
                .accounts
                .iter()
                .any(|account| account.account_id == value && !account.roles_loaded)
            && self
                .data
                .sessions
                .iter()
                .any(|session| session.name == form.field("sessionName") && session.authenticated)
        {
            self.load_access_choices(true, false);
        }
    }

    pub fn focus_access_sets(&self, tx: &mut Tx) {
        if let Some(set) = self.access_sets.selected()
            && self
                .access_sets
                .visible()
                .any(|visible| visible.name == set.name)
        {
            tx.focus_when_shown(row_key(&set.name), false);
        } else {
            tx.focus_when_shown("access-set-search", false);
        }
    }
}
