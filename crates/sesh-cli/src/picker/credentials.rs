use super::keybindings::Control;
use super::{
    Operation, Picker, Screen, Selection, actions,
    chrome::{self, Page, Row, Tone},
    dialog::Row as DialogRow,
    matches_query,
};
use crate::snapshot::display;
use anyhow::{Context as _, Result};
use chrono::{DateTime, Utc};
use opentui::{input::KeyEventKind, prelude::*};
use sesh_core::snapshot::Credential;
use sesh_workflow::Workflow;
use std::{cell::RefCell, rc::Rc};

pub(super) enum View {
    List,
    Actions(Credential),
    Sessions,
    Confirm(Change),
}

const SIGN_OUT: &str = "sign-out";
pub(super) const CATEGORY: &str = "\0category";

#[derive(Clone)]
pub(super) enum Change {
    Renew(Credential),
    Remove(Credential),
    ClearAll,
    CleanupAll,
    CleanupSession(String),
    KillSession(String),
    SignOut(String),
}

impl Change {
    fn confirmation(&self) -> (String, String, &str, &str) {
        match self {
            Self::Renew(credential) => (
                "Refresh Credential".into(),
                format!("Refresh \"{}\"?", display(&credential.profile_name)),
                "",
                "Refresh",
            ),
            Self::Remove(credential) => (
                "Kill Credential".into(),
                format!(
                    "Remove CLI credential \"{}\" for {} / {}?",
                    display(&credential.profile_name),
                    display(&credential.account_name),
                    display(&credential.role_name),
                ),
                "",
                "Remove",
            ),
            Self::ClearAll => (
                "Cleanup All Credentials?".into(),
                "Are you sure you want to flush all active credentials?".into(),
                "This will remove all CLI credentials.",
                "Confirm",
            ),
            Self::CleanupAll => (
                "Cleanup Credentials".into(),
                "Are you sure you want to flush all active credentials?".into(),
                "",
                "Cleanup",
            ),
            Self::CleanupSession(session) => (
                "Cleanup Session Credentials".into(),
                format!(
                    "Are you sure you want to flush all credentials for \"{}\"?",
                    display(session)
                ),
                "",
                "Cleanup",
            ),
            Self::KillSession(session) => (
                "Kill Session Credentials".into(),
                format!("Remove all CLI credentials for \"{}\"?", display(session)),
                "",
                "Kill",
            ),
            Self::SignOut(session) => (
                format!("Sign out of {}?", display(session)),
                "This will remove all CLI credentials for this SSO session.".into(),
                "",
                "Sign out",
            ),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Renew(_) => "Renew credential",
            Self::Remove(_) => "Remove credential",
            Self::ClearAll | Self::CleanupAll => "Clear all credentials",
            Self::CleanupSession(_) | Self::KillSession(_) => "Clear session credentials",
            Self::SignOut(_) => "Sign out",
        }
    }

    fn progress(&self) -> &'static str {
        match self {
            Self::Renew(_) => "Renewing credential…",
            Self::Remove(_) => "Removing credential…",
            Self::ClearAll | Self::CleanupAll => "Clearing credentials and signing out…",
            Self::CleanupSession(_) | Self::KillSession(_) => "Clearing session credentials…",
            Self::SignOut(_) => "Signing out…",
        }
    }

    fn credential_id(&self) -> Option<String> {
        match self {
            Self::Renew(credential) | Self::Remove(credential) => Some(credential_id(credential)),
            _ => None,
        }
    }

    fn restore_picker(&self, picker: &mut Picker, app: &App, preferred: Option<&str>) {
        match self {
            Self::CleanupAll | Self::KillSession(_) => {
                picker.dialog.close();
                picker.show_sessions();
            }
            Self::CleanupSession(_) => {
                picker.dialog.close();
                picker.show_accounts();
                picker.message("");
            }
            _ => show_list(picker, app, preferred),
        }
    }

    async fn apply(self, workflow: &Workflow) -> Result<(String, Option<Selection>)> {
        let message = match self {
            Self::Renew(credential) => {
                let activation = workflow
                    .renew_credential_for_shell(
                        &credential.session_name,
                        &credential.account_id,
                        &credential.role_name,
                        &credential.profile_name,
                    )
                    .await?;
                return Ok((
                    format!("Refreshed credential \"{}\"", credential.profile_name),
                    Some(Selection(activation)),
                ));
            }
            Self::Remove(credential) => {
                workflow.clear_credential(
                    &credential.account_id,
                    &credential.role_name,
                    &credential.profile_name,
                    None,
                )?;
                format!("Removed credential \"{}\"", credential.profile_name)
            }
            Self::ClearAll | Self::CleanupAll => {
                let sessions = workflow.snapshot(None, false)?.sessions;
                workflow.clear_all_credentials(None)?;
                let failures: Vec<_> = sessions
                    .iter()
                    .filter_map(|session| {
                        workflow
                            .sign_out(&session.name)
                            .with_context(|| format!("Could not sign out of {}", session.name))
                            .err()
                    })
                    .map(|error| format!("{error:#}"))
                    .collect();
                anyhow::ensure!(
                    failures.is_empty(),
                    "All credentials removed; {}",
                    failures.join("; ")
                );
                "All credentials removed".into()
            }
            Self::CleanupSession(session) => {
                workflow.sign_out(&session)?;
                format!("Credentials for \"{session}\" removed")
            }
            Self::KillSession(session) => {
                workflow.sign_out(&session)?;
                format!("Killed credentials for \"{session}\"")
            }
            Self::SignOut(session) => {
                workflow.sign_out(&session)?;
                format!("Signed out of \"{session}\" and removed its CLI credentials.")
            }
        };
        Ok((message, None))
    }
}

fn credential_id(credential: &Credential) -> String {
    format!(
        "{}\0{}\0{}\0{}",
        credential.session_name,
        credential.account_id,
        credential.role_name,
        credential.profile_name
    )
}

pub(super) fn open(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let (workflow, session) = {
        let mut picker = state.borrow_mut();
        picker.input.set_value("");
        show_list(&mut picker, cx.app(), None);
        (picker.workflow.clone(), picker.snapshot.session.clone())
    };
    cx.app().blur();
    actions::run(
        state,
        cx.app(),
        Operation::Browse,
        "Loading credentials…",
        async move { workflow.snapshot(session.as_deref(), false) },
        |state, cx, snapshot| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            show_list(&mut picker, cx.app(), None);
        },
    );
}

fn show_list(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    picker.dialog.close();
    picker.screen = Screen::Credentials(View::List);
    picker.filtering = false;
    render(picker, app, preferred);
    picker.message("");
}

pub(super) fn render(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::Credentials(view) = &picker.screen else {
        return;
    };
    if !matches!(view, View::List) {
        render_dialog(picker, app, preferred);
        return;
    }
    let query = picker.input.value().to_lowercase();
    let now = Utc::now();
    let theme = app.theme();
    let mut credentials: Vec<_> = picker.snapshot.credentials.iter().collect();
    credentials.sort_by_key(|credential| &credential.session_name);
    let mut rows = Vec::new();
    let mut category = None;
    for credential in &credentials {
        let searchable = format!(
            "{} {} {} {} {}",
            credential.account_name,
            credential.account_id,
            credential.role_name,
            credential.profile_name,
            credential.session_name,
        );
        if !matches_query(&searchable, &query) {
            continue;
        }
        if category != Some(credential.session_name.as_str()) {
            category = Some(credential.session_name.as_str());
            rows.push(Row {
                id: CATEGORY.into(),
                title: display(&credential.session_name),
                subtitle: None,
                right: None,
                indicator: None,
                tone: Tone::Category,
                separator: false,
            });
        }
        let expiration = DateTime::parse_from_rfc3339(&credential.expiration)
            .ok()
            .filter(|expiration| *expiration > now);
        let (indicator, status) = match expiration {
            None => (theme.error, "Expired".into()),
            Some(expiration) => (
                if credential.is_default {
                    theme.success
                } else {
                    picker.secondary
                },
                format!(
                    "Expires {}",
                    picker.time_format.format(expiration.with_timezone(&Utc))
                ),
            ),
        };
        rows.push(Row {
            id: credential_id(credential),
            title: display(&credential.account_name),
            subtitle: Some(format!(
                "{} · {} · {}",
                display(&credential.account_id),
                display(&credential.role_name),
                display(&credential.profile_name),
            )),
            right: Some(status),
            indicator: Some(indicator),
            tone: Tone::Normal,
            separator: true,
        });
    }
    let empty = if credentials.is_empty() {
        format!(
            "No active CLI credentials\n\nPress '{}' to go back and set credentials",
            picker.keybindings.hint("back")
        )
    } else {
        "No items found".into()
    };
    let can_sign_out = !picker.snapshot.sessions.is_empty();
    if !credentials.is_empty() && can_sign_out && query.trim().is_empty() {
        rows.push(Row {
            id: SIGN_OUT.into(),
            title: "Sign out of an SSO session…".into(),
            subtitle: None,
            right: None,
            tone: Tone::Normal,
            indicator: None,
            separator: true,
        });
    }
    let preferred = preferred
        .filter(|id| *id != CATEGORY && rows.iter().any(|row| row.id == *id))
        .or_else(|| {
            rows.iter()
                .find(|row| row.id != CATEGORY)
                .map(|row| row.id.as_str())
        })
        .map(str::to_owned);
    chrome::render(
        picker,
        preferred.as_deref(),
        Page {
            title: "CLI Credentials".into(),
            subtitle: format!("{} active", credentials.len()),
            right_header: String::new(),
            placeholder: "Filter credentials...",
            empty,
            rows,
            hints: vec![
                (
                    "select",
                    if credentials.is_empty() && can_sign_out {
                        "Sign out"
                    } else {
                        "Select"
                    },
                ),
                ("session_kill", "Kill"),
                ("credentials_cleanup", "Kill All"),
                ("back", "Back"),
            ],
        },
    );
}

fn dialog_rows(picker: &Picker) -> Vec<DialogRow> {
    match &picker.screen {
        Screen::Credentials(View::Actions(_)) => {
            let mut refresh = DialogRow::new("renew", "Refresh Credential");
            refresh.shortcut = picker.keybindings.hint("refresh");
            let mut remove = DialogRow::new("remove", "Kill Credential");
            remove.shortcut = picker.keybindings.hint("session_kill");
            vec![
                refresh,
                remove,
                DialogRow::new(SIGN_OUT, "Sign out of this SSO session"),
            ]
        }
        Screen::Credentials(View::Sessions) => {
            let mut sessions: Vec<_> = picker.snapshot.sessions.iter().collect();
            sessions.sort_by_key(|session| &session.name);
            sessions
                .into_iter()
                .map(|session| {
                    let mut row = DialogRow::new(&session.name, display(&session.name));
                    row.shortcut = if session.authenticated {
                        "signed in"
                    } else {
                        "signed out"
                    }
                    .into();
                    row
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn render_dialog(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::Credentials(view) = &picker.screen else {
        return;
    };
    let theme = app.theme();
    let back = picker.keybindings.hint("back");
    let title = match view {
        View::Actions(credential) => display(&credential.account_name),
        View::Sessions => "Sign out of an SSO session".into(),
        View::Confirm(change) => {
            let (title, message, warning, action) = change.confirmation();
            let color = theme.error;
            let body = opentui::prelude::View::new(app)
                .padding_x(2)
                .gap(1)
                .child(
                    &opentui::prelude::View::new(app)
                        .row()
                        .justify(Justify::SpaceBetween)
                        .child(&Text::new(app, &title).bold().fg(color).wrap(WrapMode::Word))
                        .child(
                            &picker
                                .dialog
                                .control_label(
                                    app,
                                    if back.is_empty() { "esc" } else { &back },
                                    "back",
                                    theme.muted,
                                    Color::TRANSPARENT,
                                )
                                .shrink(0.0),
                        ),
                )
                .child(
                    &Text::new(app, message)
                        .fg(theme.foreground)
                        .wrap(WrapMode::Word)
                        .margin_edge(Edge::Bottom, 1),
                );
            let buttons = picker.dialog.footer_buttons(app, action, color);
            let footer = opentui::prelude::View::new(app)
                .gap(1)
                .padding_edge(Edge::Bottom, 1);
            let footer = if app.size().0 >= 48 {
                footer.row()
            } else {
                footer
            };
            if !warning.is_empty() {
                footer.add(
                    &Text::new(app, warning)
                        .fg(theme.warning)
                        .wrap(WrapMode::Word),
                );
            }
            body.add(&footer.child(&buttons));
            picker.dialog.show(app, &body);
            return;
        }
        View::List => return,
    };
    let rows = dialog_rows(picker);
    if let Some(index) = preferred.and_then(|id| rows.iter().position(|row| row.id == id)) {
        picker.dialog.select(index);
    }
    picker.dialog.list(app, &title, &back, None, &rows);
}

pub(super) fn handle_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    let select = picker.keybindings.matches("select", key);
    let back = picker.keybindings.matches("back", key);
    if picker.filtering {
        if select || back {
            if key.kind() == KeyEventKind::Press {
                if back && !picker.input.value().is_empty() {
                    picker.input.set_value("");
                    render(&mut picker, cx.app(), None);
                } else {
                    picker.finish_filter(cx);
                }
            }
            return true;
        }
        return false;
    }
    let movement: Option<(SelectAction, isize)> = if picker.keybindings.matches("nav_up", key) {
        Some((SelectAction::MoveUp, -1))
    } else if picker.keybindings.matches("nav_down", key) {
        Some((SelectAction::MoveDown, 1))
    } else if picker.keybindings.matches("nav_page_up", key) {
        Some((SelectAction::PageUp, -10))
    } else if picker.keybindings.matches("nav_page_down", key) {
        Some((SelectAction::PageDown, 10))
    } else {
        None
    };
    if let Some((action, delta)) = movement {
        if key.kind() != KeyEventKind::Release {
            if matches!(picker.screen, Screen::Credentials(View::List)) {
                let previous = picker.list.selected();
                picker.navigate(action);
                let mut selected = picker.list.selected();
                while picker
                    .visible
                    .get(selected)
                    .is_some_and(|id| id == CATEGORY)
                {
                    let Some(next) = selected.checked_add_signed(delta.signum()) else {
                        selected = previous;
                        break;
                    };
                    selected = next;
                }
                picker.list.select(selected);
            } else {
                let count = picker.dialog.row_count();
                picker.dialog.move_selection(count, delta);
                render_dialog(&mut picker, cx.app(), None);
            }
        }
        return true;
    }
    if key.kind() != KeyEventKind::Press {
        return false;
    }

    let Screen::Credentials(view) = &picker.screen else {
        return false;
    };
    let selected = if matches!(view, View::List) {
        picker.highlighted().map(str::to_owned)
    } else {
        picker.dialog.selected_id().map(str::to_owned)
    };
    if back {
        match view {
            View::List if !picker.input.value().is_empty() => {
                picker.input.set_value("");
                render(&mut picker, cx.app(), None);
            }
            View::List => picker.show_sessions(),
            View::Actions(credential) => {
                let id = credential_id(credential);
                show_list(&mut picker, cx.app(), Some(&id));
            }
            View::Confirm(_) => cancel_confirmation(&mut picker, cx.app()),
            View::Sessions => show_list(&mut picker, cx.app(), Some(SIGN_OUT)),
        }
        return true;
    }
    let renew = picker.keybindings.matches("refresh", key);
    let remove = picker.keybindings.matches("session_kill", key);
    match view {
        View::List => {
            if picker.keybindings.matches("filter", key) && !picker.snapshot.credentials.is_empty()
            {
                picker.filtering = true;
                render(&mut picker, cx.app(), selected.as_deref());
                picker.input.focus();
            } else if picker.keybindings.matches("credentials_cleanup", key) {
                if !picker.snapshot.credentials.is_empty() {
                    confirm(&mut picker, cx.app(), Change::ClearAll);
                }
            } else if select
                && (selected.as_deref() == Some(SIGN_OUT)
                    || picker.snapshot.credentials.is_empty()
                        && !picker.snapshot.sessions.is_empty())
            {
                open_sign_out(&mut picker, cx.app());
            } else if select || renew || remove {
                let credential = selected_credential(&picker, selected.as_deref()).cloned();
                if let Some(credential) = credential {
                    if renew {
                        drop(picker);
                        run_change(state, cx, Change::Renew(credential));
                    } else if remove {
                        confirm(&mut picker, cx.app(), Change::Remove(credential));
                    } else {
                        picker.screen = Screen::Credentials(View::Actions(credential));
                        picker.dialog.reset_list();
                        render_dialog(&mut picker, cx.app(), None);
                        picker.message("");
                    }
                }
            } else {
                return false;
            }
        }
        View::Actions(credential) => {
            let credential = credential.clone();
            if renew || select && selected.as_deref() == Some("renew") {
                drop(picker);
                run_change(state, cx, Change::Renew(credential));
            } else if remove || select && selected.as_deref() == Some("remove") {
                confirm(&mut picker, cx.app(), Change::Remove(credential));
            } else if select && selected.as_deref() == Some(SIGN_OUT) {
                confirm(
                    &mut picker,
                    cx.app(),
                    Change::SignOut(credential.session_name),
                );
            } else if select {
                show_list(&mut picker, cx.app(), Some(&credential_id(&credential)));
            } else {
                return false;
            }
        }
        View::Sessions if select => {
            if let Some(session) = selected {
                confirm(&mut picker, cx.app(), Change::SignOut(session));
            }
        }
        View::Confirm(_) if select => {
            let Screen::Credentials(View::Confirm(change)) =
                std::mem::replace(&mut picker.screen, Screen::Credentials(View::List))
            else {
                return false;
            };
            drop(picker);
            run_change(state, cx, change);
        }
        _ => return false,
    }
    true
}

fn selected_credential<'a>(picker: &'a Picker, selected: Option<&str>) -> Option<&'a Credential> {
    let id = selected?;
    picker
        .snapshot
        .credentials
        .iter()
        .find(|credential| credential_id(credential) == id)
}

fn show_logout_sessions(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    picker.screen = Screen::Credentials(View::Sessions);
    picker.dialog.reset_list();
    render_dialog(picker, app, preferred);
    picker.message("");
}

pub(super) fn open_sign_out(picker: &mut Picker, app: &App) {
    let session = picker.snapshot.session.clone();
    show_logout_sessions(picker, app, session.as_deref());
}

pub(super) fn confirm(picker: &mut Picker, app: &App, change: Change) {
    picker.dialog.reset_list();
    picker.screen = Screen::Credentials(View::Confirm(change));
    render_dialog(picker, app, None);
    picker.message("");
}

fn cancel_confirmation(picker: &mut Picker, app: &App) {
    let Screen::Credentials(View::Confirm(change)) = &picker.screen else {
        return;
    };
    if let Change::SignOut(session) = change {
        let session = session.clone();
        show_logout_sessions(picker, app, Some(&session));
    } else {
        let id = change.credential_id();
        change.clone().restore_picker(picker, app, id.as_deref());
    }
}

fn run_change(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, change: Change) {
    let preferred = change.credential_id();
    let renew = matches!(change, Change::Renew(_));
    let legacy_success = !matches!(change, Change::SignOut(_));
    let progress = change.progress();
    let label = change.label();
    let (workflow, session) = {
        let mut picker = state.borrow_mut();
        change.restore_picker(&mut picker, cx.app(), preferred.as_deref());
        if let Change::Renew(credential) = &change
            && !picker
                .snapshot
                .sessions
                .iter()
                .any(|session| session.name == credential.session_name)
        {
            picker.toast(super::Variant::Error, "Session not found", 3);
            return;
        }
        (picker.workflow.clone(), picker.snapshot.session.clone())
    };
    let completed = change.clone();
    actions::run(
        state,
        cx.app(),
        Operation::Write,
        progress,
        async move {
            let outcome = change.apply(&workflow).await;
            let snapshot = workflow.snapshot(session.as_deref(), false);
            Ok((outcome, snapshot))
        },
        move |state, cx, (outcome, snapshot)| {
            let mut picker = state.borrow_mut();
            let refresh_error = match snapshot {
                Ok(snapshot) => {
                    picker.replace_snapshot(snapshot);
                    None
                }
                Err(error) => Some(format!("Could not refresh credentials: {error:#}")),
            };
            completed.restore_picker(&mut picker, cx.app(), preferred.as_deref());
            match outcome {
                Ok((message, selection)) => {
                    if let Some(selection) = selection {
                        picker.selection = Some(selection);
                    }
                    if legacy_success {
                        picker.success(&message);
                    } else {
                        picker.message(&message);
                    }
                    if let Some(error) = refresh_error {
                        picker.warning(&error);
                    }
                }
                Err(error) if renew => {
                    picker.toast_error(&error);
                    picker.error(&format!("Failed to get credentials: {error:#}"));
                }
                Err(error) => {
                    let mut message = format!("{label} failed: {error:#}");
                    if let Some(refresh) = refresh_error {
                        message.push_str(&format!(". {refresh}"));
                    }
                    picker.error(&message);
                }
            }
        },
    );
}
