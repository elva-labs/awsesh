use super::{
    ActivationTarget, Operation, Picker, RoleIntent, Screen, Selection, account_view,
    authentication, sessions,
};
use crate::{shell::open_browser, snapshot::display};
use anyhow::Result;
use opentui::prelude::*;
use sesh_workflow::{Snapshot, Workflow};
use std::{cell::RefCell, future::Future, rc::Rc};

pub(super) fn run<T: Send + 'static>(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    category: Operation,
    message: &str,
    operation: impl Future<Output = Result<T>> + Send + 'static,
    finish: impl FnOnce(&Rc<RefCell<Picker>>, &mut Cx<'_>, T) + 'static,
) {
    let completion_state = Rc::clone(state);
    let task = app.spawn(operation, move |cx, result| {
        let state = completion_state;
        state.borrow_mut().pending = None;
        match result {
            Ok(value) => finish(&state, cx, value),
            Err(error) => state.borrow().message(&format!("{error:#}")),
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
    picker.message(if !message.is_empty() {
        message
    } else if !signed_in {
        "Sign in with L to refresh accounts or use roles."
    } else if picker.snapshot.accounts.is_empty() {
        "No accounts available. Press R to refresh."
    } else {
        ""
    });
}

pub(super) fn select_session(state: &Rc<RefCell<Picker>>, app: &App, name: String) {
    let workflow = state.borrow().workflow.clone();
    run(
        state,
        app,
        Operation::Write,
        "Loading accounts…",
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
                refresh(state, cx.app());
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
    let Some((workflow, name)) = session(state) else {
        return;
    };
    run(
        state,
        app,
        Operation::RefreshAccounts,
        "Refreshing accounts…",
        async move {
            workflow.refresh_accounts(&name).await?;
            workflow.snapshot(Some(&name), false)
        },
        |state, _, snapshot| {
            let mut picker = state.borrow_mut();
            remember_account_view(&mut picker);
            update_accounts(&mut picker, snapshot, "Accounts refreshed.");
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
            "Updating favorites…",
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
        "Updating account group…",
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
        refresh(state, cx.app());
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
        "Updating favorites…",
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

pub(super) fn open_roles(state: &Rc<RefCell<Picker>>, app: &App, intent: RoleIntent) {
    let Some((workflow, name)) = session(state) else {
        return;
    };
    let account_id = {
        let mut picker = state.borrow_mut();
        remember_account_view(&mut picker);
        let Some(id) = picker.account_highlight.clone() else {
            return;
        };
        let Some(account) = picker.account(&id) else {
            return;
        };
        if account.roles_loaded {
            drop(picker);
            show_roles(state, app, id, intent);
            return;
        }
        id
    };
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
        picker.message("No roles are available for this account.");
        return;
    }
    let preferred = Picker::preferred_role(account).map(str::to_owned);
    if !matches!(intent, RoleIntent::Prefer)
        && let Some(role) = preferred
            .clone()
            .or_else(|| (account.roles.len() == 1).then(|| account.roles[0].clone()))
    {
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
    let mut picker = state.borrow_mut();
    let Some(account) = picker.account(account_id) else {
        return;
    };
    match intent {
        RoleIntent::Activate => {
            let profile_name = account
                .profiles
                .get(&role)
                .filter(|profile| !profile.is_empty())
                .cloned()
                .unwrap_or_else(|| "default".into());
            let selection = ActivationTarget {
                session_name: name,
                account_id: account_id.to_owned(),
                account_name: account.name.clone(),
                role_name: role,
                profile_name,
                region: account.region.clone(),
            };
            picker.message(&format!(
                "AWS profile: {}",
                display(&selection.profile_name)
            ));
            picker.screen = Screen::Confirm(selection);
            picker.input.set_value("");
            picker.render(None);
        }
        RoleIntent::Prefer => {
            let account_id = account_id.to_owned();
            drop(picker);
            let message = format!("Preferred role set to {}.", display(&role));
            run(
                state,
                app,
                Operation::Write,
                "Saving preferred role…",
                async move { workflow.prefer_role(&name, &account_id, &role) },
                move |state, _, snapshot| {
                    update_accounts(&mut state.borrow_mut(), snapshot, &message)
                },
            );
        }
        RoleIntent::Console => {
            let account_id = account_id.to_owned();
            drop(picker);
            run(
                state,
                app,
                Operation::Browse,
                "Opening AWS Console…",
                async move {
                    let url = workflow.console_url(&name, Some(&account_id), Some(&role))?;
                    tokio::task::spawn_blocking(move || open_browser(&url)).await?
                },
                |state, _cx, ()| {
                    let mut picker = state.borrow_mut();
                    picker.show_accounts();
                    picker.message("Opened AWS Console in browser.");
                },
            );
        }
    }
}

fn activate(state: &Rc<RefCell<Picker>>, app: &App, target: ActivationTarget) {
    let (workflow, eval) = {
        let picker = state.borrow();
        (picker.workflow.clone(), picker.eval)
    };
    let ActivationTarget {
        session_name,
        account_id,
        account_name,
        role_name,
        ..
    } = target;
    if eval {
        run(
            state,
            app,
            Operation::Write,
            "Activating credentials…",
            async move {
                workflow
                    .assume_role_for_shell(&session_name, &account_id, &role_name)
                    .await
            },
            |state, cx, activation| {
                state.borrow_mut().selection = Some(Selection(activation));
                cx.quit();
            },
        );
        return;
    }

    let message = format!(
        "Credentials activated for {} / {}.",
        display(&account_name),
        display(&role_name)
    );
    run(
        state,
        app,
        Operation::Write,
        "Activating credentials…",
        async move {
            workflow
                .assume_role(&session_name, &account_id, &role_name)
                .await
        },
        move |state, _, snapshot| {
            update_accounts(&mut state.borrow_mut(), snapshot, &message);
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
        | Screen::Help(_)
        | Screen::Roles { .. }
        | Screen::AccessSets(_)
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
                open_roles(state, cx.app(), RoleIntent::Activate);
            }
        }
        Screen::Confirm(_) => {
            let Screen::Confirm(selection) =
                std::mem::replace(&mut picker.screen, Screen::Accounts)
            else {
                return;
            };
            picker.show_accounts();
            picker.message("");
            drop(picker);
            if value == "activate" {
                activate(state, cx.app(), selection);
            }
        }
    }
}
