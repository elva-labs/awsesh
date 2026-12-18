use crate::{
    Sesh, Tx,
    access_sets::MemberEditor,
    sdk::{ProjectTarget, Session, TrustedProject},
};
use rune::TextEdit;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Default)]
pub struct Projects {
    pub list: Option<Vec<TrustedProject>>,
    pub draft: Option<TrustedProject>,
    pub selected: Option<String>,
    pub search: TextEdit,
    pub load_error: Option<String>,
}

impl Projects {
    pub fn visible(&self) -> Vec<&TrustedProject> {
        let query = self.search.text.trim().to_ascii_lowercase();
        let parts: Vec<&str> = query.split_whitespace().collect();
        let mut items: Vec<&TrustedProject> = Vec::new();
        if let Some(draft) = &self.draft
            && !self
                .list
                .as_ref()
                .is_some_and(|list| list.iter().any(|item| item.directory == draft.directory))
        {
            items.push(draft);
        }
        if let Some(list) = &self.list {
            items.extend(list.iter());
        }
        if parts.is_empty() {
            return items;
        }
        items
            .into_iter()
            .filter(|project| {
                let haystack =
                    format!("{} {}", project.name, project.directory).to_ascii_lowercase();
                parts.iter().all(|part| haystack.contains(part))
            })
            .collect()
    }

    pub fn selected(&self) -> Option<&TrustedProject> {
        let key = self.selected.as_deref()?;
        if let Some(found) = self
            .list
            .as_ref()
            .and_then(|list| list.iter().find(|item| project_key(item) == key))
        {
            return Some(found);
        }
        self.draft
            .as_ref()
            .filter(|draft| project_key(draft) == key)
    }

    pub fn count(&self) -> usize {
        self.list.as_ref().map_or(0, Vec::len)
    }
}

pub fn project_key(project: &TrustedProject) -> &str {
    if !project.directory.is_empty() {
        &project.directory
    } else {
        &project.scope_key
    }
}

pub fn row_key(key: &str) -> String {
    format!("project-row-{key}")
}

pub fn project_needs_trust(project: &TrustedProject) -> bool {
    project.file_exists
        && project.parse_error.is_none()
        && project
            .targets
            .iter()
            .any(|target| target.status != "trusted")
}

pub fn choose_folder_native() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("osascript")
            .args([
                "-e",
                r#"POSIX path of (choose folder with prompt "Select project folder for awsesh.toml")"#,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            Some("/".into())
        } else {
            Some(trimmed.to_owned())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn submission(mut args: Value, sessions: &[Session]) -> Value {
    if let Some(replace) = args
        .as_object_mut()
        .and_then(|map| map.remove("replaceProjectTarget"))
    {
        let target_name = args["targetName"].as_str().unwrap_or("").trim().to_owned();
        let account_id = args["accountId"].as_str().unwrap_or("").trim().to_owned();
        let role = args["roleName"].as_str().unwrap_or("").trim().to_owned();
        let region = args["projectRegion"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned();
        let session_name = args["sessionName"].as_str().unwrap_or("");
        let session = sessions.iter().find(|s| s.name == session_name);
        let start_url = session
            .map(|s| s.start_url.clone())
            .or_else(|| args["existingStartUrl"].as_str().map(ToOwned::to_owned));
        let sso_region = session
            .map(|s| s.sso_region.clone())
            .or_else(|| args["existingSsoRegion"].as_str().map(ToOwned::to_owned));

        let entry = json!({
            "name": target_name,
            "accountId": account_id,
            "role": (!role.is_empty()).then_some(role),
            "region": (!region.is_empty()).then_some(region),
            "startUrl": start_url,
            "ssoRegion": sso_region,
        });
        if let Some(targets) = args["targets"].as_array_mut() {
            let replace_name = replace.as_str().unwrap_or("");
            if !replace_name.is_empty()
                && let Some(existing) = targets
                    .iter_mut()
                    .find(|item| item["name"].as_str() == Some(replace_name))
            {
                *existing = entry;
            } else if let Some(existing) = targets
                .iter_mut()
                .find(|item| item["name"].as_str() == Some(target_name.as_str()))
            {
                *existing = entry;
            } else {
                targets.push(entry);
            }
        }
    }
    args["approve"] = json!(true);
    args
}

fn targets_to_draft_json(targets: &[ProjectTarget]) -> Value {
    Value::Array(
        targets
            .iter()
            .map(|target| {
                json!({
                    "name": target.name,
                    "accountId": target.account_id,
                    "role": target.role,
                    "region": target.region,
                    "startUrl": target.start_url,
                    "ssoRegion": target.sso_region,
                })
            })
            .collect(),
    )
}

fn find_matching_session<'a>(
    sessions: &'a [Session],
    target: &ProjectTarget,
) -> Option<&'a Session> {
    if let Some(url) = target.start_url.as_deref() {
        let normalized = url.trim().trim_end_matches('/');
        if let Some(session) = sessions
            .iter()
            .find(|s| s.start_url.trim().trim_end_matches('/') == normalized)
        {
            return Some(session);
        }
    }
    sessions.first()
}

impl Sesh {
    pub fn open_projects(&mut self, tx: &mut Tx) {
        self.cancel_navigation();
        self.show_screen(crate::Screen::Projects, tx);
        self.request("listProjects", json!({}));
    }

    pub fn new_project_form(&mut self, tx: &mut Tx) {
        let initial = self
            .projects
            .selected()
            .map(|project| project.directory.clone())
            .unwrap_or_default();
        self.show_form(
            "Open or create project",
            "Choose a repository folder. If awsesh.toml exists it will be loaded; otherwise you can add targets and generate it automatically.",
            vec![("directory", initial)],
            "inspectProject",
            json!({}),
            tx,
        );
    }

    pub fn choose_project_folder(&mut self) {
        let Some(folder) = choose_folder_native() else {
            return;
        };
        if let Some(form) = &mut self.form {
            for (key, edit) in &mut form.fields {
                if key == "directory" {
                    *edit = TextEdit::new(&folder);
                }
            }
        }
    }

    pub fn receive_inspect_project(&mut self, raw_path: &str, value: Value) {
        let trimmed = raw_path.trim();
        if value.is_null() {
            let dir = Path::new(trimmed);
            let name = dir
                .file_name()
                .and_then(|part| part.to_str())
                .filter(|part| !part.is_empty())
                .unwrap_or(trimmed)
                .to_owned();
            let draft = TrustedProject {
                scope_key: String::new(),
                name,
                directory: trimmed.to_owned(),
                config_file: Some(dir.join("awsesh.toml").to_string_lossy().into_owned()),
                display_path: "awsesh.toml".into(),
                file_exists: false,
                parse_error: None,
                targets: Vec::new(),
            };
            self.projects.selected = Some(project_key(&draft).to_owned());
            self.projects.draft = Some(draft);
            self.message = "Ready to add targets and generate awsesh.toml".into();
            return;
        }
        match serde_json::from_value::<TrustedProject>(value) {
            Ok(project) => {
                let key = project_key(&project).to_owned();
                self.projects.selected = Some(key);
                let in_list = self.projects.list.as_ref().is_some_and(|list| {
                    list.iter().any(|item| item.directory == project.directory)
                });
                if !in_list {
                    self.projects.draft = Some(project);
                } else {
                    self.projects.draft = None;
                }
                self.message = "Loaded awsesh.toml".into();
            }
            Err(error) => {
                self.error = true;
                self.message = format!("Invalid project response: {error}");
            }
        }
    }

    pub fn edit_project_target(&mut self, target_name: Option<String>, tx: &mut Tx) {
        let Some(project) = self.projects.selected().cloned() else {
            return;
        };
        let existing = target_name
            .as_deref()
            .and_then(|name| project.targets.iter().find(|item| item.name == name))
            .cloned();
        let matched_session = existing
            .as_ref()
            .and_then(|target| find_matching_session(&self.data.sessions, target))
            .or_else(|| {
                self.data
                    .session
                    .as_deref()
                    .and_then(|name| self.data.sessions.iter().find(|s| s.name == name))
            })
            .or_else(|| self.data.sessions.first());

        let session_name = matched_session
            .map(|session| session.name.clone())
            .unwrap_or_default();
        let default_region = existing
            .as_ref()
            .and_then(|target| target.region.clone())
            .or_else(|| {
                matched_session.map(|s| {
                    if !s.default_region.is_empty() {
                        s.default_region.clone()
                    } else {
                        s.sso_region.clone()
                    }
                })
            })
            .unwrap_or_default();

        let (title, replace_name, name_val, account_id, role_name) = match &existing {
            Some(target) => (
                "Edit project target",
                target.name.clone(),
                target.name.clone(),
                target.account_id.clone(),
                target.role.clone().unwrap_or_default(),
            ),
            None => (
                "Add project target",
                String::new(),
                if project.targets.is_empty() {
                    "dev".into()
                } else {
                    String::new()
                },
                String::new(),
                String::new(),
            ),
        };

        self.access_sets.member = MemberEditor::default();
        self.show_form(
            title,
            "Select an SSO organization, AWS account, role, and target name. Saving writes awsesh.toml and approves trust for this repository and its git worktrees.",
            vec![
                ("targetName", name_val),
                ("sessionName", session_name),
                ("accountId", account_id),
                ("roleName", role_name),
                ("projectRegion", default_region),
            ],
            "saveProject",
            json!({
                "directory": project.directory,
                "targets": targets_to_draft_json(&project.targets),
                "replaceProjectTarget": replace_name,
                "existingStartUrl": existing.as_ref().and_then(|t| t.start_url.clone()),
                "existingSsoRegion": existing.as_ref().and_then(|t| t.sso_region.clone()),
            }),
            tx,
        );
        self.load_access_accounts();
    }

    pub fn remove_project_target(&mut self, target_name: &str, tx: &mut Tx) {
        let Some(project) = self.projects.selected().cloned() else {
            return;
        };
        let remaining: Vec<ProjectTarget> = project
            .targets
            .iter()
            .filter(|target| target.name != target_name)
            .cloned()
            .collect();
        if remaining.is_empty() {
            self.revoke_project_form(None, tx);
            return;
        }
        self.show_form(
            "Remove project target?",
            &format!(
                "Remove target '{}' from {} and rewrite awsesh.toml?",
                target_name, project.name
            ),
            vec![],
            "saveProject",
            json!({
                "directory": project.directory,
                "targets": targets_to_draft_json(&remaining),
                "approve": true,
            }),
            tx,
        );
    }

    pub fn trust_project(&mut self, target: Option<String>) {
        let Some(project) = self.projects.selected().cloned() else {
            return;
        };
        let Some(config_file) = project.config_file else {
            return;
        };
        self.request(
            "trustProject",
            json!({"configFile": config_file, "target": target}),
        );
    }

    pub fn revoke_project_form(&mut self, target: Option<String>, tx: &mut Tx) {
        let Some(project) = self.projects.selected().cloned() else {
            return;
        };
        if project.scope_key.is_empty() {
            self.projects.draft = None;
            self.projects.selected = None;
            return;
        }
        let (title, description) = match &target {
            Some(name) => (
                "Revoke target trust?",
                format!(
                    "Revoke local trust approval for target '{}' in '{}'. Headless agents and CLI runs will require re-approval.",
                    name, project.name
                ),
            ),
            None => (
                "Revoke repository trust?",
                format!(
                    "Revoke all local trust approvals for '{}' (awsesh.toml on disk will not be deleted).",
                    project.name
                ),
            ),
        };
        self.show_form(
            title,
            &description,
            vec![],
            "revokeProject",
            json!({"scopeKey": project.scope_key, "target": target}),
            tx,
        );
    }
}
