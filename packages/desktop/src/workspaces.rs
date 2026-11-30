use crate::{Command, Response, Screen, Sesh, Tx, sdk::Credential};
use rune::{FileDialogOptions, TextEdit};
use rune_kit::ComboboxState;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Workspaces {
    pub path: TextEdit,
    pub roots: BTreeSet<String>,
    opened: BTreeSet<String>,
    pub list_error: Option<String>,
    pub list_loaded: bool,
    choosing_folder: bool,
    pub folder: Option<String>,
    pub description: Option<Description>,
    pub review: Option<Review>,
    pub attachment: Option<Attachment>,
    pub mapping: Option<Mapping>,
    pub error: Option<String>,
    pub folder_error: Option<String>,
    pub message: Option<String>,
    pub set_picker: ComboboxState,
    pub session_picker: ComboboxState,
}

#[derive(Deserialize)]
struct Selection {
    folder: String,
    description: Option<Description>,
    #[serde(rename = "descriptionError")]
    description_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Personal,
    Shared,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Personal => "Personal",
            Self::Shared => "Shared",
        }
    }
}

#[derive(Deserialize)]
pub struct Description {
    pub root: String,
    pub name: String,
    pub kind: Kind,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub organizations: BTreeMap<String, Organization>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Organization {
    pub start_url: String,
    pub sso_region: String,
}

impl Description {
    pub fn organizations(&self) -> BTreeSet<&str> {
        self.profiles
            .iter()
            .map(|profile| profile.org.as_str())
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub alias: String,
    pub account_id: String,
    pub account_name: Option<String>,
    pub role_name: String,
    pub org: String,
    pub region: Option<String>,
}

#[derive(Deserialize)]
pub struct Review {
    pub root: String,
    pub revision: String,
    pub trust: Trust,
    pub targets: Vec<Target>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trust {
    Untrusted,
    Changed,
    Trusted,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub alias: String,
    pub account_id: String,
    pub account_name: Option<String>,
    pub role_name: String,
    pub session_name: String,
    pub start_url: String,
    pub region: String,
    pub sso_region: String,
}

pub struct Attachment {
    pub folder: String,
    pub editing: bool,
    pub kind: Kind,
    pub set_name: Option<String>,
}

pub struct Mapping {
    pub org: String,
    pub session: Option<String>,
}

#[derive(Clone)]
pub enum Action {
    Browse,
    OpenPath,
    SelectFolder(String),
    Review,
    Trust,
    Assume,
    Map(String),
    SelectSession(String),
    SaveMapping,
    Attach { editing: bool },
    SelectKind(Kind),
    SelectSet(String),
    RetrySets,
    CreateSet,
    SaveAttachment,
    Cancel,
}

pub fn is_request(operation: &str) -> bool {
    matches!(
        operation,
        "listWorkspaces"
            | "describeWorkspace"
            | "inspectWorkspace"
            | "trustWorkspace"
            | "mapWorkspaceOrganization"
            | "attachWorkspace"
            | "assumeWorkspace"
    )
}

impl Sesh {
    pub fn workspace_busy(&self) -> bool {
        self.workspaces.choosing_folder
            || self
                .active
                .iter()
                .chain(&self.requests)
                .any(|request| is_request(request.operation))
    }

    pub fn open_workspaces(&mut self, tx: &mut Tx) {
        tx.instant();
        self.reset_search(tx);
        self.account = None;
        self.screen = Screen::Workspaces;
        self.error = false;
        self.message.clear();
        self.request("listWorkspaces", json!({}));
        self.request("listAccessSets", json!({}));
    }

    pub fn workspace_action(&mut self, action: Action, tx: &mut Tx) {
        if self.screen != Screen::Workspaces || self.workspace_busy() {
            return;
        }
        let state = &mut self.workspaces;
        match action {
            Action::Browse => {
                if self.wsl_enabled {
                    return;
                }
                state.choosing_folder = true;
                tx.open_folder(
                    FileDialogOptions {
                        title: "Open workspace folder".into(),
                        directory: state.folder.as_deref().map(Into::into),
                        ..Default::default()
                    },
                    |s: &mut Sesh, result, tx| {
                        if !std::mem::take(&mut s.workspaces.choosing_folder)
                            || s.screen != Screen::Workspaces
                        {
                            return;
                        }
                        match result {
                            Ok(Some(path)) => match path.into_os_string().into_string() {
                                Ok(path) => s.read_workspace(&path, tx),
                                Err(_) => {
                                    s.workspaces.folder_error =
                                        Some("The folder path is not valid Unicode.".into());
                                }
                            },
                            Ok(None) => {}
                            Err(error) => s.workspaces.folder_error = Some(error.to_string()),
                        }
                    },
                );
            }
            Action::OpenPath => {
                let path = state.path.text.clone();
                if !path.trim().is_empty() {
                    self.read_workspace(&path, tx);
                }
            }
            Action::SelectFolder(folder) => self.read_workspace(&folder, tx),
            Action::Review | Action::Trust | Action::Assume => {
                let Some(folder) = &state.folder else { return };
                let (operation, revision) = match action {
                    Action::Review if state.description.is_some() => {
                        state.review = None;
                        ("inspectWorkspace", None)
                    }
                    Action::Trust => {
                        let Some(review) = &state.review else { return };
                        ("trustWorkspace", Some(review.revision.clone()))
                    }
                    Action::Assume
                        if state
                            .review
                            .as_ref()
                            .is_some_and(|review| review.trust == Trust::Trusted) =>
                    {
                        ("assumeWorkspace", None)
                    }
                    _ => return,
                };
                let args = json!({ "folder": folder, "revision": revision });
                state.error = None;
                state.message = None;
                self.request(operation, args);
            }
            Action::Map(org) => {
                if state.description.as_ref().is_some_and(|description| {
                    description.kind == Kind::Shared
                        && description.organizations().contains(org.as_str())
                }) {
                    let session = state
                        .mapping
                        .take()
                        .filter(|mapping| mapping.org == org)
                        .and_then(|mapping| mapping.session);
                    state.mapping = Some(Mapping { org, session });
                    state.attachment = None;
                    state.session_picker.close();
                    state.error = None;
                    tx.focus_when_shown("workspace-session-picker", false);
                }
            }
            Action::SelectSession(session) => {
                if let Some(mapping) = &mut state.mapping {
                    mapping.session = Some(session);
                }
            }
            Action::SaveMapping => {
                let Some(mapping) = &state.mapping else {
                    return;
                };
                let Some(session) = &mapping.session else {
                    return;
                };
                if self.data.sessions.iter().any(|item| item.name == *session) {
                    let args = json!({ "org": mapping.org, "sessionName": session });
                    state.error = None;
                    state.message = None;
                    state.review = None;
                    self.request("mapWorkspaceOrganization", args);
                }
            }
            Action::Attach { editing } => {
                let attachment = if editing {
                    let Some(description) = &state.description else {
                        return;
                    };
                    Attachment {
                        folder: description.root.clone(),
                        editing,
                        kind: description.kind,
                        set_name: Some(description.name.clone()),
                    }
                } else {
                    let Some(folder) = &state.folder else { return };
                    Attachment {
                        folder: folder.clone(),
                        editing,
                        kind: Kind::Personal,
                        set_name: None,
                    }
                };
                state.mapping = None;
                state.attachment = Some(attachment);
                state.set_picker.close();
                state.error = None;
                tx.focus_when_shown("workspace-set-picker", false);
            }
            Action::SelectKind(kind) => {
                if let Some(attachment) = &mut state.attachment {
                    attachment.kind = kind;
                }
            }
            Action::SelectSet(name) => {
                if let Some(attachment) = &mut state.attachment {
                    attachment.set_name = Some(name);
                }
            }
            Action::CreateSet if state.attachment.is_some() => {
                self.dispatch(Command::NewAccessSet, tx);
            }
            Action::RetrySets => self.request("listAccessSets", json!({})),
            Action::SaveAttachment => {
                let Some(attachment) = &state.attachment else {
                    return;
                };
                let Some(name) = &attachment.set_name else {
                    return;
                };
                if self.access_sets.get(name).is_some() {
                    let args = json!({
                        "folder": attachment.folder,
                        "kind": attachment.kind.label().to_ascii_lowercase(),
                        "name": name,
                    });
                    state.error = None;
                    state.message = None;
                    state.review = None;
                    self.request("attachWorkspace", args);
                }
            }
            Action::Cancel => {
                state.attachment = None;
                state.mapping = None;
                state.error = None;
            }
            Action::CreateSet => {}
        }
    }

    pub fn refresh_workspaces(&mut self, tx: &mut Tx) {
        if self.workspace_busy() {
            return;
        }
        self.workspaces.list_error = None;
        self.request("listWorkspaces", json!({}));
        if let Some(folder) = self.workspaces.folder.clone() {
            self.read_workspace(&folder, tx);
        }
        self.request("listAccessSets", json!({}));
        self.request("snapshot", json!({ "name": self.data.session }));
    }

    pub fn focus_workspace(&self, tx: &mut Tx) {
        let key = if self.workspaces.attachment.is_some() {
            "workspace-set-picker"
        } else if self.workspaces.mapping.is_some() {
            "workspace-session-picker"
        } else {
            "workspace-path"
        };
        tx.focus_when_shown(key, false);
    }

    fn read_workspace(&mut self, folder: &str, tx: &mut Tx) {
        let state = &mut self.workspaces;
        state.folder_error = None;
        state.message = None;
        state.review = None;
        state.folder = None;
        state.description = None;
        state.attachment = None;
        state.mapping = None;
        state.error = None;
        self.request("describeWorkspace", json!({ "folder": folder }));
        tx.scroll_to_instant("workspace-details-scroll", 0., 0.);
    }

    pub fn receive_workspace(&mut self, response: Response, tx: &mut Tx) {
        let operation = response.request.operation;
        let result = response.result.and_then(|value| {
            self.apply_workspace(operation, value, tx)
                .map_err(|error| format!("Invalid workspace response: {error}"))
        });
        if let Err(error) = result {
            self.workspace_failure(operation, error);
        }
    }

    fn apply_workspace(
        &mut self,
        operation: &str,
        value: serde_json::Value,
        tx: &mut Tx,
    ) -> serde_json::Result<()> {
        match operation {
            "listWorkspaces" => {
                let descriptions: Vec<Description> = serde_json::from_value(value)?;
                let state = &mut self.workspaces;
                state.roots.clone_from(&state.opened);
                state
                    .roots
                    .extend(descriptions.into_iter().map(|description| description.root));
                state.list_loaded = true;
                state.list_error = None;
            }
            "describeWorkspace" => {
                let selection: Selection = serde_json::from_value(value)?;
                let state = &mut self.workspaces;
                let root = selection.description.as_ref().map_or_else(
                    || selection.folder.clone(),
                    |description| description.root.clone(),
                );
                state.opened.insert(root.clone());
                state.roots.insert(root);
                state.path = TextEdit::default();
                state.folder = Some(selection.folder);
                state.description = selection.description;
                state.error = selection.description_error;
            }
            "inspectWorkspace" | "trustWorkspace" => {
                let review: Option<Review> = serde_json::from_value(value)?;
                if review.is_none() {
                    self.workspaces.error = Some(
                        "The workspace binding disappeared. Refresh to check the folder again."
                            .into(),
                    );
                }
                self.workspaces.review = review;
                if operation == "inspectWorkspace" {
                    tx.scroll_into_view("workspace-review");
                }
            }
            "mapWorkspaceOrganization" | "attachWorkspace" => {
                if let Some(folder) = self.workspaces.folder.clone() {
                    self.read_workspace(&folder, tx);
                }
            }
            "assumeWorkspace" => {
                let credentials: Vec<Credential> = serde_json::from_value(value)?;
                self.workspaces.message = Some(format!(
                    "Set {} persistent AWS {}.",
                    credentials.len(),
                    if credentials.len() == 1 {
                        "profile"
                    } else {
                        "profiles"
                    }
                ));
                self.request("snapshot", json!({ "name": self.data.session }));
            }
            _ => {}
        }
        Ok(())
    }

    pub fn workspace_failure(&mut self, operation: &str, error: String) {
        match operation {
            "listWorkspaces" => self.workspaces.list_error = Some(error),
            "describeWorkspace" => self.workspaces.folder_error = Some(error),
            "trustWorkspace" | "assumeWorkspace" => {
                self.workspaces.review = None;
                self.workspaces.error = Some(error);
            }
            _ => self.workspaces.error = Some(error),
        }
    }
}

pub fn preview(s: &mut Sesh, trust: Option<Trust>) {
    crate::ui::preview_authenticated(s);
    s.screen = Screen::Workspaces;
    let root = "/home/demo/projects/catalog";
    let folder = format!("{root}/service");
    let org = "engineering";
    let start_url = "https://example.awsapps.com/start";
    let region = "us-east-1";
    let alias = "catalog-read-only";
    let account_name = "Catalog production";
    let account_id = "123456789012";
    let role_name = "ReadOnlyAccess";
    let session_name = "Engineering";
    s.data.sessions = vec![crate::sdk::Session {
        name: session_name.into(),
        start_url: start_url.into(),
        sso_region: region.into(),
        default_region: region.into(),
        authenticated: true,
    }];
    s.access_sets.sets = Some(vec![crate::sdk::AccessSet {
        name: "catalog".into(),
        profiles: vec![crate::sdk::AccessProfile {
            alias: alias.into(),
            session_name: session_name.into(),
            account_id: account_id.into(),
            role_name: role_name.into(),
            account_name: Some(account_name.into()),
        }],
    }]);
    s.workspaces = Workspaces {
        folder: Some(folder),
        roots: BTreeSet::from([
            root.into(),
            "/home/demo/projects/delivery".into(),
            "/home/demo/projects/reporting".into(),
        ]),
        list_loaded: true,
        description: Some(Description {
            root: root.into(),
            name: "catalog".into(),
            kind: Kind::Shared,
            profiles: vec![Profile {
                alias: alias.into(),
                account_id: account_id.into(),
                account_name: Some(account_name.into()),
                role_name: role_name.into(),
                org: org.into(),
                region: Some(region.into()),
            }],
            organizations: BTreeMap::from([(
                org.into(),
                Organization {
                    start_url: start_url.into(),
                    sso_region: region.into(),
                },
            )]),
        }),
        review: trust.map(|trust| Review {
            root: root.into(),
            revision: "preview".into(),
            trust,
            targets: vec![Target {
                alias: alias.into(),
                account_id: account_id.into(),
                account_name: Some(account_name.into()),
                role_name: role_name.into(),
                session_name: session_name.into(),
                start_url: start_url.into(),
                region: region.into(),
                sso_region: region.into(),
            }],
        }),
        ..Default::default()
    };
}
