use super::keybindings::Control;
use super::{
    Keybindings, Operation, Picker, Screen, actions,
    chrome::{self, Page, Row, Tone},
    dialog::{Dialog, Row as DialogRow},
    matches_query,
};
use crate::{shell::open_browser, snapshot::display};
use opentui::{
    input::{KeyEventKind, Modifiers},
    prelude::*,
};
use sesh_core::snapshot::Account;
use sesh_workflow::{AccessProfile, AccessSet, ProfileBinding};
use std::{cell::RefCell, rc::Rc};

const REFRESH: &str = "\0refresh";

#[derive(Clone)]
pub(super) enum Edit {
    Create(String),
    Add(AccessSet),
    Replace(AccessSet, AccessProfile),
}

impl Edit {
    fn original(&self) -> Option<&AccessSet> {
        match self {
            Self::Create(_) => None,
            Self::Add(set) | Self::Replace(set, _) => Some(set),
        }
    }

    fn member(&self) -> Option<&AccessProfile> {
        match self {
            Self::Replace(_, member) => Some(member),
            _ => None,
        }
    }

    fn preferred_account(&self, session: &str) -> Option<&str> {
        self.member()
            .filter(|member| member.session_name == session)
            .map(|member| member.account_id.as_str())
    }

    fn account_available(&self, account_id: &str) -> bool {
        self.original().is_none_or(|set| {
            !set.profiles.iter().any(|profile| {
                profile.account_id == account_id
                    && self
                        .member()
                        .is_none_or(|member| member.alias != profile.alias)
            })
        })
    }
}

pub(super) enum View {
    List(Vec<AccessSet>),
    Detail(AccessSet),
    Name,
    Sessions(Edit),
    Accounts(Edit, String, Vec<Account>),
    Roles(Edit, String, RoleChoices),
    Alias(Edit, ProfileBinding, String),
    ProfileActions(AccessSet, AccessProfile),
    ConfirmRemoval(AccessSet, Option<AccessProfile>),
}

#[derive(Clone)]
pub(super) struct RoleChoices {
    account_id: String,
    account_name: String,
    roles: Vec<String>,
    loaded: bool,
}

impl From<&Account> for RoleChoices {
    fn from(account: &Account) -> Self {
        Self {
            account_id: account.account_id.clone(),
            account_name: account.name.clone(),
            roles: account.roles.clone(),
            loaded: account.roles_loaded,
        }
    }
}

impl View {
    fn filterable(&self) -> bool {
        match self {
            Self::List(sets) => !sets.is_empty(),
            Self::Detail(_) => true,
            _ => self.search_dialog(),
        }
    }

    pub(super) fn search_dialog(&self) -> bool {
        matches!(
            self,
            Self::Sessions(_) | Self::Accounts(..) | Self::Roles(..) | Self::ProfileActions(..)
        )
    }

    fn text_entry(&self) -> bool {
        matches!(self, Self::Name | Self::Alias(..))
    }
}

pub(super) fn open(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    show(&mut state.borrow_mut(), cx, View::List(Vec::new()), None);
    load(state, cx.app(), None, None, "");
}

pub(super) fn render(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::AccessSets(view) = &picker.screen else {
        return;
    };
    let query = picker.input.value().to_lowercase();
    let (title, subtitle, placeholder, empty, rows, action, add) = match view {
        View::List(sets) => {
            let rows = sets
                .iter()
                .map(|set| {
                    let aliases = set
                        .profiles
                        .iter()
                        .map(|profile| display(&profile.alias))
                        .collect::<Vec<_>>()
                        .join("  ·  ");
                    Row {
                        id: set.name.clone(),
                        title: display(&set.name),
                        subtitle: (!aliases.is_empty()).then_some(aliases),
                        right: Some(member_count(set.profiles.len())),
                        tone: Tone::Normal,
                        indicator: None,
                        separator: false,
                    }
                })
                .collect::<Vec<_>>();
            let empty = if sets.is_empty() {
                format!(
                    "No access sets yet\n\nGroup named AWS profiles to assume together.\n\n{}",
                    picker
                        .keybindings
                        .help(&[("access_set_add", "Create your first access set")]),
                )
            } else {
                "No access sets match your search.".into()
            };
            (
                "Access sets".into(),
                format!(
                    "{} {}",
                    sets.len(),
                    if sets.len() == 1 { "set" } else { "sets" }
                ),
                "Find an access set…",
                empty,
                rows,
                "Details",
                "Create",
            )
        }
        View::Detail(set) => {
            let rows = set
                .profiles
                .iter()
                .map(|member| {
                    let mut subtitle = vec![display(&member.alias)];
                    let name = match member
                        .account_name
                        .as_deref()
                        .filter(|name| !name.is_empty())
                    {
                        Some(name) => {
                            subtitle.push(display(&member.account_id));
                            display(name)
                        }
                        None => format!("Account {}", display(&member.account_id)),
                    };
                    subtitle.extend([display(&member.role_name), display(&member.session_name)]);
                    Row {
                        id: member.alias.clone(),
                        title: name,
                        subtitle: Some(subtitle.join(" · ")),
                        right: None,
                        tone: Tone::Normal,
                        indicator: None,
                        separator: false,
                    }
                })
                .collect();
            (
                format!("Access sets - {}", display(&set.name)),
                member_count(set.profiles.len()),
                "Search accounts, profiles or roles…",
                "No profiles match your search.".into(),
                rows,
                "Actions",
                if app.size().0 < 58 {
                    "Add"
                } else {
                    "Add profile"
                },
            )
        }
        _ => {
            render_dialog(picker, app, preferred);
            return;
        }
    };
    let rows = rows
        .into_iter()
        .filter(|row| {
            matches_query(
                &format!(
                    "{} {}",
                    row.title,
                    row.subtitle.as_deref().unwrap_or_default()
                ),
                &query,
            )
        })
        .enumerate()
        .map(|(index, mut row)| {
            row.separator = index > 0 && row.subtitle.is_some();
            row
        })
        .collect::<Vec<_>>();
    let has_selection = !rows.is_empty() || matches!(view, View::Detail(_));
    let width = app.size().0;
    let mut hints = vec![("back", "Back")];
    if has_selection && width >= 58 {
        hints.push(("select", action));
    }
    hints.push(("access_set_add", add));
    if has_selection && width >= 42 {
        hints.push(("access_set_open", "Assume"));
    }
    chrome::render(
        picker,
        preferred,
        Page {
            title,
            subtitle,
            right_header: String::new(),
            placeholder,
            empty,
            rows,
            hints,
        },
    );
}

fn dialog_rows(picker: &Picker) -> (&'static str, &'static str, Vec<DialogRow>) {
    let (title, placeholder, mut rows) = match &picker.screen {
        Screen::AccessSets(View::Sessions(_)) => (
            "Choose SSO session",
            "Search sessions",
            picker
                .snapshot
                .sessions
                .iter()
                .map(|session| {
                    let mut row = DialogRow::new(&session.name, display(&session.name));
                    row.description = format!(" {}", display(&session.start_url));
                    row
                })
                .collect::<Vec<_>>(),
        ),
        Screen::AccessSets(View::Accounts(edit, _, accounts)) => {
            let rows = accounts
                .iter()
                .filter(|account| edit.account_available(&account.account_id))
                .map(|account| {
                    let mut row = DialogRow::new(&account.account_id, display(&account.name));
                    row.shortcut = display(&account.account_id);
                    row
                })
                .collect::<Vec<_>>();
            (
                "Choose AWS account",
                if rows.is_empty() {
                    "No accounts available"
                } else {
                    "Search accounts"
                },
                rows,
            )
        }
        Screen::AccessSets(View::Roles(_, _, account)) => (
            "Choose IAM role",
            if account.roles.is_empty() {
                "No roles available"
            } else {
                "Search roles"
            },
            account
                .roles
                .iter()
                .map(|role| DialogRow::new(role, display(role)))
                .collect(),
        ),
        Screen::AccessSets(View::ProfileActions(..)) => (
            "Profile actions",
            "Search",
            vec![
                DialogRow::new("rename", "Rename alias"),
                DialogRow::new("change", "Change SSO session, account or role"),
                DialogRow::new("remove", "Remove profile"),
            ],
        ),
        _ => return ("", "", Vec::new()),
    };
    let refresh = match picker.screen {
        Screen::AccessSets(View::Accounts(..)) => Some("Refresh accounts"),
        Screen::AccessSets(View::Roles(..)) => Some("Refresh roles"),
        _ => None,
    };
    if let Some(refresh) = refresh {
        let mut row = DialogRow::new(REFRESH, refresh);
        row.category = "Actions";
        rows.push(row);
    }
    let query = picker.dialog.input.value().to_lowercase();
    rows.retain(|row| {
        matches_query(
            &format!("{}{} {}", row.title, row.description, row.shortcut),
            &query,
        )
    });
    (title, placeholder, rows)
}

fn render_dialog(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::AccessSets(view) = &picker.screen else {
        return;
    };
    let theme = app.theme();
    let back = picker.keybindings.hint("back");
    let (title, description, placeholder) = match view {
        View::Name => (
            "Create access set",
            "Lowercase letters, digits, hyphens and underscores.",
            Some("e.g. engineering"),
        ),
        View::Alias(edit, _, suggestion) => (
            if edit.member().is_some() {
                "Rename profile alias"
            } else {
                "Name profile alias"
            },
            "Use this alias with AWS CLI --profile.",
            Some(suggestion.as_str()),
        ),
        View::ConfirmRemoval(set, member) => {
            let (title, description, action) = match member {
                Some(member) => (
                    "Remove profile",
                    format!(
                        "Remove \"{}\" from \"{}\"?",
                        display(&member.alias),
                        display(&set.name)
                    ),
                    "Remove",
                ),
                None => (
                    "Delete access set",
                    format!(
                        "Delete \"{}\" and its {}?",
                        display(&set.name),
                        member_count(set.profiles.len())
                    ),
                    "Delete",
                ),
            };
            let body = opentui::prelude::View::new(app)
                .padding_x(2)
                .gap(1)
                .child(&picker.dialog.header(app, title, &back, theme.error))
                .child(
                    &Text::new(app, description)
                        .fg(theme.foreground)
                        .wrap(WrapMode::Word)
                        .margin_edge(Edge::Bottom, 1),
                )
                .child(
                    &picker
                        .dialog
                        .footer(app, "", action, theme.error)
                        .justify(Justify::Start),
                );
            picker.dialog.show(app, &body);
            return;
        }
        _ => {
            let (title, placeholder, rows) = dialog_rows(picker);
            if let Some(index) = preferred.and_then(|id| rows.iter().position(|row| row.id == id)) {
                picker.dialog.select(index);
            }
            picker
                .dialog
                .list(app, title, &back, Some(placeholder), &rows);
            return;
        }
    };
    let mut body = opentui::prelude::View::new(app)
        .padding_x(2)
        .gap(1)
        .child(&picker.dialog.header(app, title, &back, theme.foreground))
        .child(
            &Text::new(app, description)
                .fg(theme.muted)
                .wrap(WrapMode::Word),
        );
    if let Some(placeholder) = placeholder {
        let input = &picker.dialog.input;
        Dialog::edit_colors(input, theme, false);
        body = body.child(&input.clone().margin_y(0).placeholder(placeholder));
    }
    body = body.child(&picker.dialog.footer(app, "", "Submit", theme.highlight_bg));
    picker.dialog.show(app, &body);
}

pub(super) fn handle_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    let Screen::AccessSets(view) = &picker.screen else {
        return false;
    };
    let matches = |action| picker.keybindings.matches(action, key);
    let select = matches("select");
    let go_back = matches("back");
    if picker.filtering {
        if !(select || go_back) {
            return false;
        }
        if key.kind() == KeyEventKind::Press {
            if go_back && !picker.input.value().is_empty() {
                picker.input.set_value("");
                picker.render(None);
            } else {
                picker.finish_filter(cx);
            }
        }
        return true;
    }
    if view.text_entry() && !(select || go_back) {
        return false;
    }
    let command_modifiers = Modifiers::CTRL | Modifiers::ALT | Modifiers::META;
    let typing = key.is_typing(command_modifiers);
    let search_dialog = view.search_dialog();
    if !view.text_entry()
        && !(search_dialog && typing)
        && let Some((action, delta)) = navigation(&picker.keybindings, key)
    {
        if key.kind() != KeyEventKind::Release {
            if search_dialog {
                let count = picker.dialog.row_count();
                picker.dialog.move_selection(count, delta);
                render_dialog(&mut picker, cx.app(), None);
            } else if view.filterable() {
                picker.navigate(action);
            }
        }
        return true;
    }
    if key.kind() != KeyEventKind::Press {
        return select || go_back;
    }
    if go_back {
        if view.filterable() && !view.search_dialog() && !picker.input.value().is_empty() {
            picker.input.set_value("");
            picker.render(None);
        } else {
            drop(picker);
            back(state, cx);
        }
        return true;
    }
    if matches("filter") && view.filterable() && !search_dialog {
        picker.filtering = true;
        let highlight = picker.highlighted().map(str::to_owned);
        picker.render(highlight.as_deref());
        picker.input.focus();
        return true;
    }
    let selected = if search_dialog {
        picker.dialog.selected_id()
    } else {
        picker.highlighted()
    };
    match view {
        View::List(_) if matches("access_set_add") => show(&mut picker, cx, View::Name, None),
        View::List(_) if matches("refresh") => {
            let preferred = selected.map(str::to_owned);
            drop(picker);
            load(state, cx.app(), None, preferred, "");
        }
        View::List(sets)
            if select || matches("access_set_delete") || matches("access_set_open") =>
        {
            let Some(set) = sets
                .iter()
                .find(|set| Some(set.name.as_str()) == selected)
                .cloned()
            else {
                return true;
            };
            if select {
                show(&mut picker, cx, View::Detail(set), None);
            } else if matches("access_set_delete") {
                show(&mut picker, cx, View::ConfirmRemoval(set, None), None);
            } else {
                drop(picker);
                assume(state, cx.app(), set);
            }
        }
        View::Detail(set) if matches("access_set_add") => {
            let edit = Edit::Add(set.clone());
            drop(picker);
            choose_session(state, cx.app(), edit);
        }
        View::Detail(set) if matches("access_set_open") => {
            let set = set.clone();
            drop(picker);
            assume(state, cx.app(), set);
        }
        View::Detail(set) if matches("refresh") => {
            let name = set.name.clone();
            let preferred = selected.map(str::to_owned);
            drop(picker);
            load(state, cx.app(), Some(name), preferred, "");
        }
        View::Detail(set)
            if select || matches("access_set_edit") || matches("access_set_delete") =>
        {
            let Some(member) = set
                .profiles
                .iter()
                .find(|member| Some(member.alias.as_str()) == selected)
            else {
                return true;
            };
            let (set, member) = (set.clone(), member.clone());
            if matches("access_set_delete") {
                confirm_member_removal(&mut picker, cx, set, member);
            } else {
                show(&mut picker, cx, View::ProfileActions(set, member), None);
            }
        }
        View::Name if select => {
            let name = picker.dialog.input.value();
            if !(1..=128).contains(&name.len())
                || !name.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_')
                })
            {
                picker.error("Access set names may use lowercase letters, digits, hyphens and underscores (up to 128 characters).");
            } else {
                drop(picker);
                choose_session(state, cx.app(), Edit::Create(name));
            }
        }
        View::Sessions(edit) if select => {
            let Some(name) = selected.map(str::to_owned) else {
                return true;
            };
            let edit = edit.clone();
            drop(picker);
            load_accounts(state, cx.app(), edit, name, false);
        }
        View::Accounts(edit, name, _)
            if matches("refresh") || select && selected == Some(REFRESH) =>
        {
            let (edit, name) = (edit.clone(), name.clone());
            drop(picker);
            load_accounts(state, cx.app(), edit, name, true);
        }
        View::Accounts(edit, name, accounts) if select => {
            let Some(account) = accounts
                .iter()
                .find(|account| Some(account.account_id.as_str()) == selected)
            else {
                return true;
            };
            let (edit, name, account) = (edit.clone(), name.clone(), RoleChoices::from(account));
            drop(picker);
            load_roles(state, cx, edit, name, account, false);
        }
        View::Roles(edit, name, account)
            if matches("refresh") || select && selected == Some(REFRESH) =>
        {
            let (edit, name, account) = (edit.clone(), name.clone(), account.clone());
            drop(picker);
            load_roles(state, cx, edit, name, account, true);
        }
        View::Roles(edit, name, account) if select => {
            let Some(role) = selected else {
                return true;
            };
            let binding = ProfileBinding {
                alias: edit
                    .member()
                    .map_or_else(String::new, |member| member.alias.clone()),
                session_name: name.clone(),
                account_id: account.account_id.clone(),
                role_name: role.to_owned(),
            };
            let edit = edit.clone();
            if edit.member().is_some() {
                drop(picker);
                save_member(state, cx, edit, binding);
            } else {
                let suggestion = suggested_alias(&account.account_name, &binding.account_id, role);
                show(
                    &mut picker,
                    cx,
                    View::Alias(edit, binding, suggestion),
                    None,
                );
            }
        }
        View::Alias(edit, binding, suggestion) if select => {
            let mut binding = binding.clone();
            let alias = picker.dialog.input.value();
            binding.alias = if alias.is_empty() {
                suggestion.clone()
            } else {
                alias
            };
            if let Err(error) = binding.validate() {
                picker.error(&error.to_string());
            } else {
                let edit = edit.clone();
                drop(picker);
                save_member(state, cx, edit, binding);
            }
        }
        View::ProfileActions(set, member) if select => {
            let (set, member) = (set.clone(), member.clone());
            match selected {
                Some("rename") => {
                    let binding = profile_binding(&member);
                    let suggestion = suggested_alias(
                        member.account_name.as_deref().unwrap_or(&member.account_id),
                        &member.account_id,
                        &member.role_name,
                    );
                    show(
                        &mut picker,
                        cx,
                        View::Alias(Edit::Replace(set, member), binding, suggestion),
                        None,
                    );
                }
                Some("change") => {
                    drop(picker);
                    choose_session(state, cx.app(), Edit::Replace(set, member));
                }
                Some("remove") => confirm_member_removal(&mut picker, cx, set, member),
                _ => {}
            }
        }
        View::ConfirmRemoval(set, member) if select => {
            let (set, member) = (set.clone(), member.clone());
            drop(picker);
            remove(state, cx.app(), set, member);
        }
        _ => return false,
    }
    true
}

fn navigation(keybindings: &Keybindings, key: Control<'_>) -> Option<(SelectAction, isize)> {
    if keybindings.matches("nav_up", key) {
        Some((SelectAction::MoveUp, -1))
    } else if keybindings.matches("nav_down", key) {
        Some((SelectAction::MoveDown, 1))
    } else if keybindings.matches("nav_page_up", key) {
        Some((SelectAction::PageUp, -10))
    } else if keybindings.matches("nav_page_down", key) {
        Some((SelectAction::PageDown, 10))
    } else {
        None
    }
}

fn show(picker: &mut Picker, cx: &mut Cx<'_>, view: View, preferred: Option<&str>) {
    show_with_query(picker, cx, view, preferred, "");
}

fn show_with_query(
    picker: &mut Picker,
    cx: &mut Cx<'_>,
    view: View,
    preferred: Option<&str>,
    query: &str,
) {
    cx.app().blur();
    picker.filtering = false;
    let route = matches!(view, View::List(_) | View::Detail(_));
    let focus_input = view.text_entry() || view.search_dialog();
    let text = match &view {
        View::Alias(_, binding, _) => binding.alias.as_str(),
        _ => "",
    };
    picker.dialog.close();
    if route {
        picker.input.set_value(query);
    } else {
        picker.dialog.input.set_value(text);
    }
    picker.screen = Screen::AccessSets(view);
    render(picker, cx.app(), preferred);
    picker.message("");
    if focus_input {
        picker.dialog.focus_field(&picker.dialog.input);
    }
}

fn back(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let mut picker = state.borrow_mut();
    let Screen::AccessSets(view) = &picker.screen else {
        return;
    };
    let query = if picker.dialog.active() {
        picker.input.value()
    } else {
        String::new()
    };
    let (detail, preferred) = match view {
        View::List(_) => {
            picker.show_sessions();
            return;
        }
        View::Detail(set) | View::ConfirmRemoval(set, None) => (None, Some(set.name.clone())),
        View::ProfileActions(set, member) | View::ConfirmRemoval(set, Some(member)) => {
            (Some(set.clone()), Some(member.alias.clone()))
        }
        View::Sessions(edit)
        | View::Accounts(edit, ..)
        | View::Roles(edit, ..)
        | View::Alias(edit, ..) => (
            edit.original().cloned(),
            edit.member().map(|member| member.alias.clone()),
        ),
        View::Name => (None, picker.highlighted().map(str::to_owned)),
    };
    if let Some(set) = detail {
        show_with_query(
            &mut picker,
            cx,
            View::Detail(set),
            preferred.as_deref(),
            &query,
        );
    } else {
        show_with_query(&mut picker, cx, View::List(Vec::new()), None, &query);
        drop(picker);
        load(state, cx.app(), None, preferred, "");
    }
}

fn load(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    detail: Option<String>,
    preferred: Option<String>,
    message: &'static str,
) {
    let workflow = state.borrow().workflow.clone();
    actions::run(
        state,
        app,
        Operation::Browse,
        "Loading access sets…",
        async move { workflow.list_access_sets() },
        move |state, cx, sets| {
            let mut picker = state.borrow_mut();
            let view = match detail
                .as_deref()
                .and_then(|name| sets.iter().find(|set| set.name == name))
            {
                Some(set) => View::Detail(set.clone()),
                None => View::List(sets),
            };
            let query = picker.input.value();
            show_with_query(&mut picker, cx, view, preferred.as_deref(), &query);
            if !message.is_empty() {
                picker.success(message);
            }
        },
    );
}

fn choose_session(state: &Rc<RefCell<Picker>>, app: &App, edit: Edit) {
    let workflow = state.borrow().workflow.clone();
    actions::run(
        state,
        app,
        Operation::Browse,
        actions::Progress::ToastErrors("Loading SSO sessions…"),
        async move {
            if let Edit::Create(name) = &edit {
                anyhow::ensure!(
                    !workflow
                        .list_access_sets()?
                        .iter()
                        .any(|set| &set.name == name),
                    "An access set named {name} already exists"
                );
            }
            let sessions = workflow.snapshot(None, false)?.sessions;
            anyhow::ensure!(
                !sessions.is_empty(),
                "Add an SSO session on the Sessions screen first."
            );
            Ok((edit, sessions))
        },
        |state, cx, (edit, sessions)| {
            let mut picker = state.borrow_mut();
            picker.snapshot.sessions = sessions;
            let preferred = edit.member().map(|member| member.session_name.clone());
            show(&mut picker, cx, View::Sessions(edit), preferred.as_deref());
        },
    );
}

fn load_accounts(state: &Rc<RefCell<Picker>>, app: &App, edit: Edit, name: String, refresh: bool) {
    let workflow = state.borrow().workflow.clone();
    actions::run(
        state,
        app,
        Operation::Browse,
        actions::Progress::ToastErrors("Loading AWS accounts…"),
        async move {
            let mut snapshot = workflow.snapshot(Some(&name), false)?;
            let authenticated = snapshot
                .sessions
                .iter()
                .any(|session| session.name == name && session.authenticated);
            if authenticated && (refresh || snapshot.accounts.is_empty()) {
                workflow.refresh_accounts(&name).await?;
                snapshot = workflow.snapshot(Some(&name), false)?;
            }
            Ok((edit, name, authenticated, snapshot.accounts))
        },
        |state, cx, (edit, name, authenticated, accounts)| {
            if !authenticated {
                sign_in(state, cx.app(), edit, name);
                return;
            }
            let preferred = edit.preferred_account(&name).map(str::to_owned);
            show(
                &mut state.borrow_mut(),
                cx,
                View::Accounts(edit, name, accounts),
                preferred.as_deref(),
            );
        },
    );
}

fn sign_in(state: &Rc<RefCell<Picker>>, app: &App, edit: Edit, name: String) {
    let workflow = state.borrow().workflow.clone();
    let login = workflow.clone();
    let login_name = name.clone();
    actions::run(
        state,
        app,
        Operation::SignIn(name.clone()),
        actions::Progress::ToastErrors("Starting SSO sign-in…"),
        async move { login.start_login(&login_name).await },
        move |state, cx, prompt| {
            let message = format!(
                "Authorize SSO with code {} at {}",
                display(&prompt.code),
                display(&prompt.url)
            );
            let polling_name = name.clone();
            actions::run(
                state,
                cx.app(),
                Operation::SignIn(name.clone()),
                actions::Progress::ToastErrors(&message),
                async move {
                    tokio::task::spawn_blocking(move || {
                        let _ = open_browser(&prompt.url);
                    });
                    loop {
                        match workflow.poll_login(&polling_name).await {
                            Ok(status) if status.complete => return Ok(()),
                            Ok(_) => {}
                            Err(error) => {
                                workflow.cancel_login(&polling_name);
                                return Err(error);
                            }
                        }
                    }
                },
                move |state, cx, ()| load_accounts(state, cx.app(), edit, name, false),
            );
        },
    );
}

fn load_roles(
    state: &Rc<RefCell<Picker>>,
    cx: &mut Cx<'_>,
    edit: Edit,
    name: String,
    account: RoleChoices,
    refresh: bool,
) {
    let preferred = edit.member().and_then(|member| {
        (member.session_name == name && member.account_id == account.account_id)
            .then(|| member.role_name.clone())
    });
    if account.loaded && !refresh {
        show(
            &mut state.borrow_mut(),
            cx,
            View::Roles(edit, name, account),
            preferred.as_deref(),
        );
        return;
    }
    let workflow = state.borrow().workflow.clone();
    let session = name.clone();
    actions::run(
        state,
        cx.app(),
        Operation::Browse,
        actions::Progress::ToastErrors("Loading IAM roles…"),
        async move {
            let snapshot = workflow
                .load_roles(&session, &account.account_id, refresh)
                .await?;
            snapshot
                .accounts
                .iter()
                .find(|item| item.account_id == account.account_id)
                .map(RoleChoices::from)
                .ok_or_else(|| anyhow::anyhow!("Account not found; refresh the account list"))
        },
        move |state, cx, account| {
            show(
                &mut state.borrow_mut(),
                cx,
                View::Roles(edit, name, account),
                preferred.as_deref(),
            );
        },
    );
}

fn confirm_member_removal(
    picker: &mut Picker,
    cx: &mut Cx<'_>,
    set: AccessSet,
    member: AccessProfile,
) {
    if set.profiles.len() == 1 {
        picker.toast(
            super::Variant::Error,
            "An access set needs at least one profile.",
            5,
        );
    } else {
        show(picker, cx, View::ConfirmRemoval(set, Some(member)), None);
    }
}

fn save_member(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, edit: Edit, binding: ProfileBinding) {
    let alias = Some(binding.alias.clone());
    match edit {
        Edit::Create(name) => persist(
            state,
            cx.app(),
            name,
            None,
            vec![binding],
            alias,
            "Access set created".to_owned(),
        ),
        Edit::Add(set) => {
            let mut profiles = set.profiles.iter().map(profile_binding).collect::<Vec<_>>();
            let message = format!("Added {}", binding.alias);
            profiles.push(binding);
            persist(
                state,
                cx.app(),
                set.name.clone(),
                Some(set),
                profiles,
                alias,
                message,
            );
        }
        Edit::Replace(set, member) => {
            if binding == profile_binding(&member) {
                show(
                    &mut state.borrow_mut(),
                    cx,
                    View::Detail(set),
                    alias.as_deref(),
                );
                return;
            }
            let profiles = set
                .profiles
                .iter()
                .map(|profile| {
                    if profile.alias == member.alias {
                        binding.clone()
                    } else {
                        profile_binding(profile)
                    }
                })
                .collect();
            persist(
                state,
                cx.app(),
                set.name.clone(),
                Some(set),
                profiles,
                alias,
                "Profile updated".to_owned(),
            );
        }
    }
}

fn persist(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    name: String,
    original: Option<AccessSet>,
    profiles: Vec<ProfileBinding>,
    preferred: Option<String>,
    message: String,
) {
    let workflow = state.borrow().workflow.clone();
    actions::run(
        state,
        app,
        Operation::Write,
        actions::Progress::ToastErrors("Saving access set…"),
        async move {
            let original = original.map(|set| {
                let profiles = set.profiles.iter().map(profile_binding).collect::<Vec<_>>();
                (set.name, profiles)
            });
            let expected = original
                .as_ref()
                .map(|(name, profiles)| (name.as_str(), profiles.as_slice()));
            workflow.save_access_set(&name, &profiles, expected).await
        },
        move |state, cx, set| {
            let mut picker = state.borrow_mut();
            show(&mut picker, cx, View::Detail(set), preferred.as_deref());
            picker.success(&message);
        },
    );
}

fn remove(state: &Rc<RefCell<Picker>>, app: &App, set: AccessSet, member: Option<AccessProfile>) {
    if let Some(member) = member {
        let profiles = set
            .profiles
            .iter()
            .filter(|profile| profile.alias != member.alias)
            .map(profile_binding)
            .collect();
        persist(
            state,
            app,
            set.name.clone(),
            Some(set),
            profiles,
            None,
            "Profile removed".to_owned(),
        );
        return;
    }
    let workflow = state.borrow().workflow.clone();
    actions::run(
        state,
        app,
        Operation::Write,
        actions::Progress::ToastErrors("Deleting access set…"),
        async move {
            let original = set.profiles.iter().map(profile_binding).collect::<Vec<_>>();
            workflow.remove_access_set(&set.name, &original).await
        },
        |state, cx, ()| {
            show(&mut state.borrow_mut(), cx, View::List(Vec::new()), None);
            load(state, cx.app(), None, None, "Access set deleted");
        },
    );
}

fn assume(state: &Rc<RefCell<Picker>>, app: &App, set: AccessSet) {
    let workflow = state.borrow().workflow.clone();
    if set.profiles.is_empty() {
        state
            .borrow()
            .warning("Add a profile before assuming this access set.");
        return;
    }
    let message = format!("Assumed access set \"{}\"", display(&set.name));
    let progress = format!("Assuming {}…", display(&set.name));
    actions::run(
        state,
        app,
        Operation::Write,
        progress.as_str(),
        async move { workflow.assume_access_set(&set.name).await },
        move |state, _, _| {
            let picker = state.borrow();
            picker.message("");
            picker.success(&message);
        },
    );
}

fn profile_binding(profile: &AccessProfile) -> ProfileBinding {
    ProfileBinding {
        alias: profile.alias.clone(),
        session_name: profile.session_name.clone(),
        account_id: profile.account_id.clone(),
        role_name: profile.role_name.clone(),
    }
}

fn member_count(count: usize) -> String {
    let label = if count == 1 { "profile" } else { "profiles" };
    format!("{count} {label}")
}

fn suggested_alias(account: &str, id: &str, role: &str) -> String {
    fn normalize(value: &str) -> String {
        value
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase()
    }
    let role = normalize(role);
    let role = if role.is_empty() { "role" } else { &role };
    let role = &role[..role.len().min(64)];
    let account = normalize(account);
    let account = if account.is_empty() { id } else { &account };
    let account = account.chars().take(127 - role.len()).collect::<String>();
    format!(
        "{}-{}",
        account.trim_end_matches('-'),
        role.trim_end_matches('-')
    )
}
