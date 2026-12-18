use crate::{
    Account, Form, Request, Response, Sesh, Tx,
    sdk::{AccessProfile, AccessSet},
    suggested_profile_name,
};
use rune::TextEdit;
use rune_kit::ComboboxState;
use serde_json::{Value, json};
use std::cell::{Ref, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Default)]
struct AccessSetSearchEntry {
    name_lower: String,
    profiles_lower: Vec<String>,
}

#[derive(Default)]
struct AccessSetSearchCache {
    fingerprint: u64,
    entries: Vec<AccessSetSearchEntry>,
}

#[derive(Default)]
pub struct AccessSets {
    pub sets: Option<Vec<AccessSet>>,
    pub selected: Option<String>,
    pub search: TextEdit,
    pub profile_search: TextEdit,
    pub member: MemberEditor,
    pub load_error: Option<String>,
    search_cache: RefCell<AccessSetSearchCache>,
}

#[derive(Default)]
pub struct MemberEditor {
    pub session: ComboboxState,
    pub account: ComboboxState,
    pub role: ComboboxState,
    pub accounts: Vec<Account>,
    pub account_name: Option<String>,
    generated_alias: Option<String>,
    pub accounts_load: ChoiceLoad,
    pub roles_load: ChoiceLoad,
}

#[derive(Default)]
pub struct ChoiceLoad {
    request: Option<u64>,
    pub error: Option<String>,
}

impl ChoiceLoad {
    pub fn loading(&self) -> bool {
        self.request.is_some()
    }
}

impl MemberEditor {
    pub fn selected_account(&self, form: &Form) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|account| account.account_id == form.field("accountId"))
    }

    pub fn suggested_alias(&self, form: &Form) -> Option<String> {
        let account_id = form.field("accountId").trim();
        let role = form.field("roleName").trim();
        if account_id.len() != 12
            || !account_id.bytes().all(|byte| byte.is_ascii_digit())
            || role.is_empty()
        {
            return None;
        }
        let account_name = self.account_name.as_deref().unwrap_or_default();
        Some(suggested_profile_name(account_name, account_id, role))
    }

    fn load(&mut self, operation: &str) -> &mut ChoiceLoad {
        if operation == "accessSetRoles" {
            &mut self.roles_load
        } else {
            &mut self.accounts_load
        }
    }

    pub fn fail_load(&mut self, operation: &str, error: String) {
        *self.load(operation) = ChoiceLoad {
            request: None,
            error: Some(error),
        };
    }
}

pub fn is_choice_request(operation: &str) -> bool {
    matches!(operation, "accessSetAccounts" | "accessSetRoles")
}

impl AccessSets {
    pub fn selected(&self) -> Option<&AccessSet> {
        self.get(self.selected.as_deref()?)
    }

    pub fn get(&self, name: &str) -> Option<&AccessSet> {
        self.sets.as_ref()?.iter().find(|set| set.name == name)
    }

    fn search_fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        if let Some(sets) = &self.sets {
            sets.len().hash(&mut hasher);
            for set in sets {
                set.name.hash(&mut hasher);
                set.profiles.len().hash(&mut hasher);
                for profile in &set.profiles {
                    profile.alias.hash(&mut hasher);
                    profile.account_id.hash(&mut hasher);
                    profile.role_name.hash(&mut hasher);
                    profile.account_name.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    fn search_cache(&self) -> Ref<'_, AccessSetSearchCache> {
        let fingerprint = self.search_fingerprint();
        let stale = {
            let cache = self.search_cache.borrow();
            cache.fingerprint != fingerprint
                || cache.entries.len() != self.sets.as_ref().map_or(0, Vec::len)
        };
        if stale {
            let entries = self
                .sets
                .iter()
                .flatten()
                .map(|set| AccessSetSearchEntry {
                    name_lower: set.name.to_ascii_lowercase(),
                    profiles_lower: set
                        .profiles
                        .iter()
                        .map(|profile| {
                            format!(
                                "{} {} {} {}",
                                profile.account_id,
                                profile.account_name(),
                                profile.alias,
                                profile.role_name,
                            )
                            .to_lowercase()
                        })
                        .collect(),
                })
                .collect();
            *self.search_cache.borrow_mut() = AccessSetSearchCache {
                fingerprint,
                entries,
            };
        }
        self.search_cache.borrow()
    }

    pub fn visible(&self) -> std::vec::IntoIter<&AccessSet> {
        let Some(sets) = &self.sets else {
            return Vec::new().into_iter();
        };
        let query = self.search.text.to_ascii_lowercase();
        let parts: Vec<&str> = query.split_whitespace().collect();
        if parts.is_empty() {
            return sets.iter().collect::<Vec<_>>().into_iter();
        }
        let cache = self.search_cache();
        cache
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| parts.iter().all(|part| entry.name_lower.contains(part)))
            .map(|(index, _)| &sets[index])
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub fn visible_profiles<'a>(
        &'a self,
        set: &'a AccessSet,
    ) -> std::vec::IntoIter<&'a AccessProfile> {
        let query = self.profile_search.text.to_lowercase();
        let parts: Vec<&str> = query.split_whitespace().collect();
        if parts.is_empty() {
            return set.profiles.iter().collect::<Vec<_>>().into_iter();
        }
        let set_index = self
            .sets
            .as_ref()
            .and_then(|sets| sets.iter().position(|candidate| candidate.name == set.name));
        let Some(set_index) = set_index else {
            return Vec::new().into_iter();
        };
        let cache = self.search_cache();
        let Some(entry) = cache.entries.get(set_index) else {
            return Vec::new().into_iter();
        };
        set.profiles
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                entry
                    .profiles_lower
                    .get(*index)
                    .is_some_and(|haystack| parts.iter().all(|part| haystack.contains(part)))
            })
            .map(|(_, profile)| profile)
            .collect::<Vec<_>>()
            .into_iter()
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
    let skip_first_profile = args.get("originalName").is_none() && args["accountId"] == "";
    if let Some(alias) = args
        .as_object_mut()
        .and_then(|args| args.remove("replaceAlias"))
        && !skip_first_profile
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
    pub fn creating_access_set(&self) -> bool {
        self.args.get("originalName").is_none() && self.args.get("replaceAlias").is_some()
    }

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
    pub fn assuming_access_set(&self) -> bool {
        self.active
            .iter()
            .chain(&self.requests)
            .any(|request| request.operation == "assumeAccessSet")
    }

    pub fn can_assume_access_set(&self, name: &str) -> bool {
        !self.assuming_access_set()
            && self
                .access_sets
                .get(name)
                .is_some_and(|set| !set.profiles.is_empty())
    }

    pub fn edit_access_set(&mut self, name: &str, tx: &mut Tx) {
        let Some(set) = self.access_sets.get(name) else {
            return;
        };
        self.show_form(
            "Edit access set",
            "Use lowercase letters, digits, hyphens or underscores.",
            vec![("accessSetName", set.name.clone())],
            "saveAccessSet",
            json!({"profiles": set.profiles, "originalName": set.name, "originalProfiles": set.profiles}),
            tx,
        );
    }

    pub fn delete_access_set(&mut self, name: &str, tx: &mut Tx) {
        let Some(set) = self.access_sets.get(name) else {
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
            (
                "alias",
                current
                    .map(|profile| profile.alias.clone())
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
        let account_name = current.and_then(|profile| profile.account_name.clone());
        let (title, description) = if creating {
            (
                "Create access set",
                "Save the set by name, or add its first AWS profile now.",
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
        self.access_sets.member = MemberEditor {
            account_name,
            ..Default::default()
        };
        self.load_access_accounts();
    }

    pub fn remove_access_profile(&mut self, alias: &str, tx: &mut Tx) {
        let Some(set) = self.access_sets.selected() else {
            return;
        };
        if !set.profiles.iter().any(|profile| profile.alias == alias) {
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

    pub fn load_access_accounts(&mut self) {
        let Some(form) = &self.form else { return };
        if self.data.session.as_deref() == Some(form.field("sessionName")) {
            let editor = &mut self.access_sets.member;
            editor.accounts.clone_from(&self.data.accounts);
            if let Some(account) = editor.selected_account(form) {
                editor.account_name = Some(account.name.clone());
            }
        }
        self.request_access_choices("accessSetAccounts", false);
    }

    fn request_access_choices(&mut self, operation: &'static str, refresh: bool) {
        let Some(form) = &self.form else { return };
        let session = form.field("sessionName");
        let account = form.field("accountId");
        if session.is_empty()
            || form.submission.is_some()
            || (self.preview && self.sender.is_none())
            || (refresh && !self.session_authenticated(session))
            || (operation == "accessSetRoles" && account.is_empty())
        {
            return;
        }
        let args = json!({"name": session, "accountId": account, "refresh": refresh});
        let form = Some(form.id);
        let id = self.next_id();
        *self.access_sets.member.load(operation) = ChoiceLoad {
            request: Some(id),
            error: None,
        };
        self.requests.push_back(Request {
            id,
            operation,
            args,
            form,
        });
        self.start_request();
    }

    pub fn current_access_request(&self, request: &Request) -> bool {
        let editor = &self.access_sets.member;
        let load = if request.operation == "accessSetRoles" {
            &editor.roles_load
        } else {
            &editor.accounts_load
        };
        self.form
            .as_ref()
            .is_some_and(|form| Some(form.id) == request.form)
            && load.request == Some(request.id)
    }

    pub fn receive_access_choices(&mut self, response: Response) {
        let request = response.request;
        if !self.current_access_request(&request) {
            return;
        }
        let Some(form) = &self.form else { return };
        let editor = &mut self.access_sets.member;
        let result = response.result.and_then(|value| {
            serde_json::from_value::<Vec<Account>>(value)
                .map_err(|error| format!("Invalid AWS choices: {error}"))
        });
        let loading_accounts = request.operation == "accessSetAccounts";
        *editor.load(request.operation) = ChoiceLoad {
            request: None,
            error: result.as_ref().err().cloned(),
        };
        if let Ok(accounts) = result {
            if loading_accounts {
                editor.accounts = accounts;
            } else if let Some(account) = editor
                .accounts
                .iter_mut()
                .find(|account| account.account_id == form.field("accountId"))
                && let Some(updated) = accounts
                    .into_iter()
                    .find(|item| item.account_id == account.account_id)
            {
                account.roles = updated.roles;
                account.roles_loaded = updated.roles_loaded;
            }
        }
        let selected = editor.selected_account(form);
        let load_roles = loading_accounts && selected.is_some() && !editor.roles_load.loading();
        if let Some(account) = selected {
            editor.account_name = Some(account.name.clone());
        }
        self.update_access_profile_defaults();
        if loading_accounts {
            if request.args["refresh"] == false {
                self.request_access_choices("accessSetAccounts", true);
            }
            if load_roles {
                self.request_access_choices("accessSetRoles", true);
            }
        }
    }

    pub fn select_access_choice(&mut self, field: &str, value: &str) {
        let Some(form) = &mut self.form else { return };
        if form.submission.is_some() || form.field(field) == value {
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
            self.access_sets.member = MemberEditor {
                generated_alias: self.access_sets.member.generated_alias.take(),
                ..Default::default()
            };
            self.load_access_accounts();
        } else if field == "accountId" {
            let editor = &mut self.access_sets.member;
            editor.account_name = editor
                .selected_account(form)
                .map(|account| account.name.clone());
            editor.role.close();
            editor.roles_load = ChoiceLoad::default();
            if !editor.accounts_load.loading() {
                self.request_access_choices("accessSetRoles", true);
            }
        }
        self.update_access_profile_defaults();
    }

    fn update_access_profile_defaults(&mut self) {
        let Some(form) = &mut self.form else { return };
        let editor = &mut self.access_sets.member;
        if form.field("roleName").is_empty()
            && let Some(role) = editor
                .selected_account(form)
                .and_then(|account| account.roles.first())
            && let Some((_, edit)) = form.fields.iter_mut().find(|(key, _)| key == "roleName")
        {
            *edit = TextEdit::new(role);
        }
        if let Some(account_region) = editor
            .selected_account(form)
            .and_then(|account| account.region.as_deref())
            .filter(|region| !region.is_empty())
            .map(ToOwned::to_owned)
            && let Some((_, edit)) = form
                .fields
                .iter_mut()
                .find(|(key, _)| key == "projectRegion")
            && edit.text.trim().is_empty()
        {
            *edit = TextEdit::new(&account_region);
        }
        let suggested = editor.suggested_alias(form);
        let Some((_, alias)) = form.fields.iter_mut().find(|(key, _)| key == "alias") else {
            return;
        };
        if alias.text.is_empty() || editor.generated_alias.as_deref() == Some(alias.text.as_str()) {
            let value = suggested.as_deref().unwrap_or_default();
            if alias.text != value {
                alias.replace_text(value);
            }
            editor.generated_alias = suggested;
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
