use super::{
    Operation, Picker, RoleIntent, Screen, Selection, Variant, account_view, authentication,
    sessions,
};
use crate::{shell::open_browser, snapshot::display};
use anyhow::Result;
use opentui::prelude::*;
use sesh_core::snapshot::Account;
use sesh_workflow::{Snapshot, Workflow};
use std::{cell::RefCell, future::Future, rc::Rc};

pub(super) enum Progress<'a> {
    Status(&'a str),
    ToastErrors(&'a str),
}

impl<'a> From<&'a str> for Progress<'a> {
    fn from(message: &'a str) -> Self {
        Self::Status(message)
    }
}

pub(super) fn run<'a, T: Send + 'static>(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    category: Operation,
    progress: impl Into<Progress<'a>>,
    operation: impl Future<Output = Result<T>> + Send + 'static,
    finish: impl FnOnce(&Rc<RefCell<Picker>>, &mut Cx<'_>, T) + 'static,
) {
    let progress = progress.into();
    let (message, toast_errors) = match progress {
        Progress::Status(message) => (message, false),
        Progress::ToastErrors(message) => (message, true),
    };
    let completion_state = Rc::clone(state);
    let task = app.spawn(operation, move |cx, result| {
        let state = completion_state;
        state.borrow_mut().pending = None;
        match result {
            Ok(value) => finish(&state, cx, value),
            Err(error) => {
                let picker = state.borrow();
                if toast_errors {
                    picker.message("");
                    picker.toast_error(&error);
                } else {
                    picker.error(&format!("{error:#}"));
                }
            }
        }
    });
    let mut picker = state.borrow_mut();
    picker.pending = Some((category, task));
    picker.message(message);
}

fn session(state: &Rc<RefCell<Picker>>) -> Option<(Workflow, String)> {
    let picker = state.borrow();
    Some((picker.workflow.clone(), picker.snapshot.session.clone()?))
}

fn update_accounts(picker: &mut Picker, snapshot: Snapshot, message: &str) {
    if !matches!(picker.screen, Screen::Accounts) || picker.snapshot.session != snapshot.session {
        picker.favorites_collapsed = snapshot
            .session
            .as_deref()
            .and_then(|name| picker.workflow.layout().favorites_collapsed(name).ok())
            .unwrap_or_default();
    }
    if picker.account_highlight.is_none() && picker.account_query.is_empty() {
        picker.account_highlight =
            account_view::initial_account(&snapshot, picker.favorites_collapsed);
    }
    picker.replace_snapshot(snapshot);
    picker.show_accounts();
    let signed_in = picker.snapshot.sessions.iter().any(|session| {
        picker.snapshot.session.as_deref() == Some(&session.name) && session.authenticated
    });
    if !message.is_empty() {
        picker.message(message);
    } else if !signed_in {
        picker.warning("Sign in with L to refresh accounts or use roles.");
    } else if picker.snapshot.accounts.is_empty() {
        picker.warning("No accounts available. Press R to refresh.");
    } else {
        picker.message("");
    }
}

pub(super) fn select_session(state: &Rc<RefCell<Picker>>, app: &App, name: String) {
    let workflow = state.borrow().workflow.clone();
    run(
        state,
        app,
        Operation::Write,
        Progress::ToastErrors("Loading accounts…"),
        async move { workflow.select_cached_session(&name) },
        |state, cx, snapshot| {
            let load_accounts = !snapshot.accounts_cached
                && snapshot.sessions.iter().any(|session| {
                    snapshot.session.as_deref() == Some(&session.name) && session.authenticated
                });
            {
                let mut picker = state.borrow_mut();
                picker.account_query.clear();
                picker.account_highlight = None;
                update_accounts(&mut picker, snapshot, "");
            }
            if load_accounts {
                refresh_accounts(state, cx.app(), false);
            }
        },
    );
}

fn select_session_interactive(state: &Rc<RefCell<Picker>>, app: &App, name: String) {
    let signed_out = state
        .borrow()
        .snapshot
        .sessions
        .iter()
        .any(|session| session.name == name && !session.authenticated);
    if signed_out {
        authenticate(state, app, name, true);
    } else {
        select_session(state, app, name);
    }
}

pub(super) fn refresh(state: &Rc<RefCell<Picker>>, app: &App) {
    refresh_accounts(state, app, true);
}

fn refresh_accounts(state: &Rc<RefCell<Picker>>, app: &App, requested: bool) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    let progress = if requested {
        Progress::ToastErrors("Refreshing accounts…")
    } else {
        Progress::Status("Refreshing accounts…")
    };
    run(
        state,
        app,
        Operation::RefreshAccounts,
        progress,
        async move {
            workflow.refresh_accounts(&name).await?;
            workflow.snapshot(Some(&name), false)
        },
        move |state, _, snapshot| {
            let mut picker = state.borrow_mut();
            remember_account_view(&mut picker);
            update_accounts(&mut picker, snapshot, "");
            if requested {
                picker.success("Accounts refreshed");
            }
        },
    );
}

pub(super) fn collapse_group(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    group: String,
    collapsed: Option<bool>,
) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    let favorites = group == account_view::FAVORITES_GROUP;
    let collapsed = {
        let mut picker = state.borrow_mut();
        if favorites && !picker.input.value().trim().is_empty() {
            return;
        }
        let current = if favorites {
            picker.favorites_collapsed
        } else {
            picker.snapshot.collapsed_groups.contains(&group)
        };
        let desired = collapsed.unwrap_or(!current);
        if desired == current {
            return;
        }
        remember_account_view(&mut picker);
        if picker.account_query.trim().is_empty() {
            picker.account_highlight = Some(format!("group:{group}"));
        }
        desired
    };
    if favorites {
        run(
            state,
            app,
            Operation::Write,
            Progress::ToastErrors("Updating favorites…"),
            async move { workflow.layout().collapse_favorites(&name, collapsed) },
            |state, _, layout| {
                let mut picker = state.borrow_mut();
                picker.favorites_collapsed = layout.favorites_collapsed.unwrap_or_default();
                picker.show_accounts();
                picker.message("");
            },
        );
        return;
    }
    run(
        state,
        app,
        Operation::Write,
        Progress::ToastErrors("Updating account group…"),
        async move { workflow.collapse_account_group(&name, &group, collapsed) },
        |state, _, snapshot| update_accounts(&mut state.borrow_mut(), snapshot, ""),
    );
}

pub(super) fn sign_in(state: &Rc<RefCell<Picker>>, app: &App) {
    let Some((_, name)) = session(state) else {
        return;
    };
    remember_account_view(&mut state.borrow_mut());
    authenticate(state, app, name, false);
}

fn authenticate(state: &Rc<RefCell<Picker>>, app: &App, name: String, switch_session: bool) {
    authentication::start(state, app, name, move |state, cx, snapshot| {
        {
            let mut picker = state.borrow_mut();
            if switch_session {
                picker.account_query.clear();
                picker.account_highlight = None;
            }
            update_accounts(&mut picker, snapshot, "Signed in.");
        }
        refresh_accounts(state, cx.app(), false);
    });
}

pub(super) fn remember_account_view(picker: &mut Picker) {
    picker.account_query = picker.input.value();
    picker.account_highlight = picker.highlighted().map(str::to_owned);
}

pub(super) fn toggle_favorite(state: &Rc<RefCell<Picker>>, app: &App) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    let (account_id, pinned, viewport_top, previous_index) = {
        let mut picker = state.borrow_mut();
        let Some(account) = picker.highlighted().and_then(|id| picker.account(id)) else {
            return;
        };
        let change = (
            account.account_id.clone(),
            !account.pinned,
            picker.chrome.viewport_top(),
            picker.list.selected(),
        );
        remember_account_view(&mut picker);
        change
    };
    let pinned_account_id = account_id.clone();
    run(
        state,
        app,
        Operation::Write,
        Progress::ToastErrors("Updating favorites…"),
        async move { workflow.pin_account(&name, &account_id, pinned) },
        move |state, _, snapshot| {
            let mut picker = state.borrow_mut();
            update_accounts(&mut picker, snapshot, "");
            let selected = picker.list.selected();
            if pinned
                && selected < previous_index
                && picker.highlighted() == Some(pinned_account_id.as_str())
            {
                picker.chrome.retain_viewport(viewport_top, selected);
            }
        },
    );
}

fn activation_role(account: &Account) -> Option<&str> {
    if !account.roles_loaded {
        return None;
    }
    Picker::preferred_role(account)
        .or_else(|| (account.roles.len() == 1).then(|| account.roles[0].as_str()))
}

pub(super) fn open_roles(state: &Rc<RefCell<Picker>>, app: &App, intent: RoleIntent) {
    let account_id = {
        let mut picker = state.borrow_mut();
        remember_account_view(&mut picker);
        let Some(id) = picker.account_highlight.clone() else {
            return;
        };
        id
    };
    open_roles_for_account(state, app, account_id, intent);
}

fn open_roles_for_account(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    account_id: String,
    intent: RoleIntent,
) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    {
        let picker = state.borrow();
        let Some(account) = picker.account(&account_id) else {
            return;
        };
        if account.roles_loaded {
            drop(picker);
            show_roles(state, app, account_id, intent);
            return;
        }
    }
    let id = account_id.clone();
    run(
        state,
        app,
        Operation::Browse,
        "Loading roles…",
        async move { workflow.load_roles(&name, &id, false).await },
        move |state, cx, snapshot| {
            state.borrow_mut().replace_snapshot(snapshot);
            show_roles(state, cx.app(), account_id, intent);
        },
    );
}

fn show_roles(state: &Rc<RefCell<Picker>>, app: &App, account_id: String, intent: RoleIntent) {
    let mut picker = state.borrow_mut();
    let Some(account) = picker.account(&account_id) else {
        picker.show_accounts();
        picker.message("This account is no longer available. Press R to refresh.");
        return;
    };
    if account.roles.is_empty() {
        picker.show_accounts();
        let message = match intent {
            RoleIntent::Activate | RoleIntent::Prefer => "No roles found for this account",
            RoleIntent::Console => "No role available for this account",
        };
        picker.message("");
        picker.toast(Variant::Error, message, 3);
        return;
    }
    let preferred = Picker::preferred_role(account).map(str::to_owned);
    let automatic = match intent {
        RoleIntent::Activate => activation_role(account).map(str::to_owned),
        RoleIntent::Console => preferred.clone().or_else(|| account.roles.first().cloned()),
        RoleIntent::Prefer => None,
    };
    if let Some(role) = automatic {
        picker.show_accounts();
        drop(picker);
        select_role(state, app, &account_id, role, intent);
        return;
    }

    picker.screen = Screen::Roles { account_id, intent };
    picker.message("");
    picker.dialog.reset_list();
    picker.dialog.input.set_value("");
    account_view::render_roles(&mut picker, app, preferred.as_deref());
    picker.dialog.focus_field(&picker.dialog.input);
}

pub(super) fn select_role(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    account_id: &str,
    role: String,
    intent: RoleIntent,
) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    match intent {
        RoleIntent::Activate => {
            let save_preferred = state
                .borrow()
                .account(account_id)
                .is_none_or(|account| account.preferred_role.as_deref() != Some(role.as_str()));
            activate_role(
                state,
                app,
                workflow,
                name,
                account_id.to_owned(),
                role,
                save_preferred,
            );
        }
        RoleIntent::Prefer => {
            let account_id = account_id.to_owned();
            let message = format!("Default role set to {}", display(&role));
            run(
                state,
                app,
                Operation::Write,
                "Saving preferred role…",
                async move { workflow.prefer_role(&name, &account_id, &role) },
                move |state, _, snapshot| {
                    let mut picker = state.borrow_mut();
                    update_accounts(&mut picker, snapshot, "");
                    picker.success(&message);
                },
            );
        }
        RoleIntent::Console => {
            let account_id = account_id.to_owned();
            run(
                state,
                app,
                Operation::Browse,
                Progress::ToastErrors("Opening AWS Console…"),
                async move {
                    let url = workflow.console_url(&name, Some(&account_id), Some(&role))?;
                    tokio::task::spawn_blocking(move || open_browser(&url)).await?
                },
                |state, _cx, ()| {
                    let mut picker = state.borrow_mut();
                    picker.show_accounts();
                    picker.message("");
                    picker.success("Opening AWS Console in browser...");
                },
            );
        }
    }
}

fn activate(state: &Rc<RefCell<Picker>>, app: &App, account_id: String) {
    let Some((workflow, session_name)) = session(state) else {
        return;
    };
    let resolved = {
        let mut picker = state.borrow_mut();
        remember_account_view(&mut picker);
        let Some(account) = picker.account(&account_id) else {
            return;
        };
        activation_role(account).map(|role| {
            let save_preferred = account.preferred_role.as_deref() != Some(role);
            (role.to_owned(), save_preferred)
        })
    };
    if let Some((role_name, save_preferred)) = resolved {
        activate_role(
            state,
            app,
            workflow,
            session_name,
            account_id,
            role_name,
            save_preferred,
        );
    } else {
        choose_activation_role(state, app, workflow, session_name, account_id);
    }
}

fn activate_role(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    workflow: Workflow,
    session_name: String,
    account_id: String,
    role_name: String,
    save_preferred: bool,
) {
    run(
        state,
        app,
        Operation::Write,
        "Activating credentials…",
        async move {
            let saved = if save_preferred {
                Some(workflow.prefer_role(&session_name, &account_id, &role_name)?)
            } else {
                None
            };
            let activation = workflow
                .assume_role_for_shell(&session_name, &account_id, &role_name)
                .await;
            let snapshot = match workflow.snapshot(Some(&session_name), false) {
                Ok(snapshot) => Ok(snapshot),
                Err(error) => saved.ok_or(error),
            };
            Ok((activation, snapshot))
        },
        |state, _, (activation, snapshot)| {
            let mut picker = state.borrow_mut();
            match activation {
                Ok(activation) => {
                    match snapshot {
                        Ok(snapshot) => update_accounts(&mut picker, snapshot, ""),
                        Err(error) => {
                            picker.error(&format!("Could not refresh credentials: {error:#}"))
                        }
                    }
                    picker.credentials_set(&activation.account_name, &activation.role_name, None);
                    picker.selection = Some(Selection(activation));
                }
                Err(error) => {
                    if let Ok(snapshot) = snapshot {
                        update_accounts(&mut picker, snapshot, "");
                    }
                    picker.error(&format!("Failed to get credentials: {error:#}"));
                    picker.toast_error(&error);
                }
            }
        },
    );
}

fn choose_activation_role(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    workflow: Workflow,
    session: String,
    account_id: String,
) {
    let id = account_id.clone();
    run(
        state,
        app,
        Operation::Write,
        "Remembering account…",
        async move { workflow.remember_account(&session, &id) },
        move |state, cx, ()| {
            open_roles_for_account(state, cx.app(), account_id, RoleIntent::Activate);
        },
    );
}

pub(super) fn submit(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let mut picker = state.borrow_mut();
    let Some(value) = picker.highlighted().map(str::to_owned) else {
        if !picker.input.value().is_empty() {
            picker.message("No matching entries.");
        }
        return;
    };
    match &picker.screen {
        Screen::SessionForm(_)
        | Screen::Startup(_)
        | Screen::Help(_)
        | Screen::Roles { .. }
        | Screen::AccessSets(_)
        | Screen::ProjectTargets(_)
        | Screen::Credentials(_)
        | Screen::Preferences(_) => {}
        Screen::ConfirmDelete(name) => {
            let name = name.clone();
            picker.show_sessions();
            drop(picker);
            if value == "delete" {
                sessions::delete(state, cx.app(), name);
            }
        }
        Screen::Sessions => {
            drop(picker);
            select_session_interactive(state, cx.app(), value);
        }
        Screen::Accounts => {
            let searching = !picker.input.value().trim().is_empty();
            drop(picker);
            if let Some(group) = value.strip_prefix("group:") {
                if !searching {
                    collapse_group(state, cx.app(), group.to_owned(), None);
                }
            } else {
                activate(state, cx.app(), value);
            }
        }
    }
}
