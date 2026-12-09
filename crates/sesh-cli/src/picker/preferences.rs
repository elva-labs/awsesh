use super::{
    Operation, Picker, Screen, actions,
    dialog::{Dialog, Row},
    matches_query,
};
use crate::snapshot::display;
use anyhow::{Context, Result};
use opentui::{
    input::{KeyEvent, KeyEventKind},
    prelude::{View as ContainerView, *},
};
use sesh_workflow::{Snapshot, Workflow};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[derive(Clone, Copy)]
pub(super) enum RoleAction {
    Prefer,
    Profile,
}

#[derive(Clone)]
pub(super) enum View {
    Menu,
    Region,
    Roles(RoleAction),
    Profile(String),
    Assignment,
    CreateGroup,
    Groups,
    Group(String),
    RenameGroup(String),
    ConfirmGroupRemoval(String),
    ConfirmGroupMerge { group: String, renamed: String },
}

impl View {
    fn field(&self) -> Option<&'static str> {
        match self {
            Self::Region => Some("AWS region"),
            Self::Profile(_) => Some("CLI profile name (blank clears it)"),
            Self::CreateGroup | Self::RenameGroup(_) => Some("Group name (1–64 characters)"),
            _ => None,
        }
    }

    fn search_placeholder(&self) -> Option<&'static str> {
        match self {
            Self::Assignment => Some("Search groups…"),
            _ => None,
        }
    }
}

pub(super) fn open(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    open_view(state, cx, View::Menu);
}

pub(super) fn open_view(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, view: View) {
    let mut picker = state.borrow_mut();
    actions::remember_account_view(&mut picker);
    picker.filtering = false;
    if let View::Roles(action) = view {
        show(&mut picker, cx, View::Menu, "", None);
        drop(picker);
        open_roles(state, cx, action);
        return;
    }
    let account = picker
        .account_highlight
        .as_deref()
        .and_then(|id| picker.account(id));
    let text = match &view {
        View::Region => account
            .map(|account| account.region.as_str())
            .unwrap_or_default(),
        View::RenameGroup(group) => group.as_str(),
        _ => "",
    }
    .to_owned();
    let preferred = if matches!(view, View::Assignment) {
        account
            .and_then(|account| account.group.as_ref())
            .map(|group| format!("group:{group}"))
    } else {
        None
    };
    show(&mut picker, cx, view, &text, preferred.as_deref());
}

fn show(picker: &mut Picker, cx: &mut Cx<'_>, view: View, text: &str, preferred: Option<&str>) {
    cx.app().blur();
    let editing = view.field().is_some() || view.search_placeholder().is_some();
    picker.screen = Screen::Preferences(view);
    picker.dialog.reset_list();
    picker.dialog.input.set_value(text);
    render(picker, cx.app(), preferred);
    picker.message("");
    if editing {
        picker.dialog.focus_field(&picker.dialog.input);
    }
}

pub(super) fn groups(snapshot: &Snapshot) -> BTreeSet<&str> {
    snapshot
        .accounts
        .iter()
        .filter_map(|account| account.group.as_deref())
        .collect()
}

pub(super) fn resize(picker: &mut Picker, app: &App) {
    let preferred = picker.dialog.selected_id().map(str::to_owned);
    render(picker, app, preferred.as_deref());
}

pub(super) fn filter(picker: &mut Picker, app: &App) {
    if matches!(picker.screen, Screen::Preferences(View::Assignment)) {
        picker.dialog.reset_list();
        render(picker, app, None);
    }
}

fn render(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::Preferences(view) = &picker.screen else {
        return;
    };
    let account = picker
        .account_highlight
        .as_deref()
        .and_then(|id| picker.account(id));
    let mut rows = Vec::new();
    let mut row = |id: &str, label: &str| rows.push(Row::new(id, label));
    let title = match view {
        View::Menu => {
            if let Some(account) = account {
                row(
                    "region",
                    &format!("AWS region  ·  {}", display(&account.region)),
                );
                let role = Picker::preferred_role(account).unwrap_or("None");
                row("role", &format!("Preferred role  ·  {}", display(role)));
                row("profile", "CLI profile by role");
                row(
                    "favorite",
                    if account.pinned {
                        "Remove from Favorites"
                    } else {
                        "Add to Favorites"
                    },
                );
                let group = account.group.as_deref().unwrap_or("None");
                row(
                    "assignment",
                    &format!("Move to group  ·  {}", display(group)),
                );
            }
            row("groups", "Manage groups");
            account.map_or_else(
                || "Account preferences".to_owned(),
                |account| {
                    format!(
                        "Account preferences / {} ({})",
                        display(&account.name),
                        display(&account.account_id)
                    )
                },
            )
        }
        View::Region => "Set AWS region".to_owned(),
        View::Roles(action) => {
            if let Some(account) = account {
                for role in &account.roles {
                    let label = match action {
                        RoleAction::Prefer if Picker::preferred_role(account) == Some(role) => {
                            format!("{}  ·  Preferred", display(role))
                        }
                        RoleAction::Profile => match account.profiles.get(role) {
                            Some(profile) => format!("{}  ·  {}", display(role), display(profile)),
                            None => format!("{}  ·  Default profile", display(role)),
                        },
                        RoleAction::Prefer => display(role),
                    };
                    row(role, &label);
                }
            }
            match action {
                RoleAction::Prefer => "Select preferred role",
                RoleAction::Profile => "Select role for CLI profile",
            }
            .to_owned()
        }
        View::Profile(role) => format!("Set CLI profile / {}", display(role)),
        View::Assignment => {
            let current = account.and_then(|account| account.group.as_deref());
            for group in groups(&picker.snapshot) {
                let mut option = Row::new(format!("group:{group}"), display(group));
                option.category = "Groups";
                option.current = Some(current == Some(group));
                rows.push(option);
            }
            if current.is_some() {
                let mut option = Row::new("ungrouped", "Remove from group");
                option.category = "Actions";
                option.current = Some(false);
                rows.push(option);
            }
            let mut option = Row::new("create", "New group…");
            option.category = "Actions";
            option.current = Some(false);
            rows.push(option);
            account.map_or_else(
                || "Move account to group".to_owned(),
                |account| format!("Move {} to group", display(&account.name)),
            )
        }
        View::CreateGroup => "Create group and move this account".to_owned(),
        View::Groups => {
            for group in groups(&picker.snapshot) {
                let label = if is_collapsed(&picker.snapshot, group) {
                    format!("{}  ·  Collapsed", display(group))
                } else {
                    display(group)
                };
                row(group, &label);
            }
            if rows.is_empty() {
                "Manage groups / No groups"
            } else {
                "Manage groups"
            }
            .to_owned()
        }
        View::Group(group) => {
            row("rename", "Rename group");
            row("remove", "Remove group");
            row(
                "collapse",
                if is_collapsed(&picker.snapshot, group) {
                    "Expand group"
                } else {
                    "Collapse group"
                },
            );
            format!("Manage group / {}", display(group))
        }
        View::RenameGroup(group) => format!("Rename group / {}", display(group)),
        View::ConfirmGroupRemoval(group) => {
            row("cancel", "Cancel");
            row("confirm", "Remove group");
            format!(
                "Remove group {}?\nAccounts become ungrouped. Favorites and credentials are kept.",
                display(group)
            )
        }
        View::ConfirmGroupMerge { group, renamed } => {
            row("cancel", "Cancel");
            row("confirm", "Merge groups");
            format!(
                "Merge {} into {}?\nAccounts in both groups will use the same group.",
                display(group),
                display(renamed)
            )
        }
    };
    let back = picker.keybindings.hint("back");
    if let Some(field) = view.field() {
        let theme = app.theme();
        Dialog::edit_colors(&picker.dialog.input, theme, false);
        let body = ContainerView::new(app)
            .padding_x(2)
            .gap(1)
            .child(&Dialog::header(app, &title, &back, theme.foreground))
            .child(
                &ContainerView::new(app)
                    .child(&Text::new(app, field).bold().fg(theme.accent))
                    .child(&picker.dialog.input.margin_y(0).placeholder(field)),
            )
            .child(&Dialog::footer(app, "", "Save", theme.highlight_bg));
        let focused = picker.dialog.input.is_focused();
        picker.dialog.show(app, &body);
        if focused {
            picker.dialog.input.focus();
        }
    } else {
        let placeholder = view.search_placeholder();
        if placeholder.is_some() {
            let query = picker.dialog.input.value().to_lowercase();
            rows.retain(|row| matches_query(&format!("{} {}", row.title, row.category), &query));
        }
        let index = preferred
            .and_then(|id| rows.iter().position(|row| row.id == id))
            .unwrap_or(0);
        picker.dialog.select(index);
        picker.dialog.list(app, &title, &back, placeholder, &rows);
    }
}

fn is_collapsed(snapshot: &Snapshot, group: &str) -> bool {
    snapshot.collapsed_groups.iter().any(|value| value == group)
}

pub(super) fn handle_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: &KeyEvent) -> bool {
    let mut picker = state.borrow_mut();
    let Screen::Preferences(view) = &picker.screen else {
        return false;
    };
    if view.field().is_none() {
        let command_modifiers =
            Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER | Modifiers::META;
        let typing = picker.dialog.editing()
            && matches!(key.code, KeyCode::Char(_))
            && key.modifiers.bits() & command_modifiers.bits() == 0;
        let delta = if !typing && picker.keybindings.matches("nav_up", key) {
            Some(-1)
        } else if !typing && picker.keybindings.matches("nav_down", key) {
            Some(1)
        } else if !typing && picker.keybindings.matches("nav_page_up", key) {
            Some(-10)
        } else if !typing && picker.keybindings.matches("nav_page_down", key) {
            Some(10)
        } else {
            None
        };
        if let Some(delta) = delta {
            if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                let count = picker.dialog.row_count();
                picker.dialog.move_selection(count, delta);
                resize(&mut picker, cx.app());
            }
            return true;
        }
    }
    let cancel = picker.keybindings.matches("back", key);
    if !cancel && !picker.keybindings.matches("select", key) {
        return false;
    }
    if key.kind != KeyEventKind::Press {
        return true;
    }
    let view = view.clone();
    if cancel {
        back(&mut picker, cx, view);
    } else {
        drop(picker);
        submit(state, cx, view);
    }
    true
}

fn back(picker: &mut Picker, cx: &mut Cx<'_>, view: View) {
    let (parent, text, preferred) = match view {
        View::Menu => {
            cx.app().blur();
            picker.dialog.close();
            picker.show_accounts();
            picker.message("");
            return;
        }
        View::Region => (View::Menu, String::new(), "region".into()),
        View::Roles(action) => (View::Menu, String::new(), role_menu_id(action).into()),
        View::Profile(role) => (View::Roles(RoleAction::Profile), String::new(), role),
        View::Assignment => (View::Menu, String::new(), "assignment".into()),
        View::CreateGroup => (View::Assignment, String::new(), "create".into()),
        View::Groups => (View::Menu, String::new(), "groups".into()),
        View::Group(group) => (View::Groups, String::new(), group),
        View::RenameGroup(group) => (View::Group(group), String::new(), "rename".into()),
        View::ConfirmGroupRemoval(group) => (View::Group(group), String::new(), "remove".into()),
        View::ConfirmGroupMerge { group, renamed } => {
            (View::RenameGroup(group), renamed, String::new())
        }
    };
    show(picker, cx, parent, &text, Some(&preferred));
}

fn role_menu_id(action: RoleAction) -> &'static str {
    match action {
        RoleAction::Prefer => "role",
        RoleAction::Profile => "profile",
    }
}

fn open_roles(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, action: RoleAction) {
    let mut picker = state.borrow_mut();
    let Some((account, session)) = picker
        .account_highlight
        .as_deref()
        .and_then(|id| picker.account(id))
        .zip(picker.snapshot.session.clone())
    else {
        return;
    };
    let id = account.account_id.clone();
    if account.roles_loaded {
        show_roles(&mut picker, cx, &id, action);
        return;
    }
    let workflow = picker.workflow.clone();
    let account_id = id.clone();
    drop(picker);
    actions::run(
        state,
        cx.app(),
        Operation::Browse,
        "Loading roles…",
        async move { workflow.load_roles(&session, &account_id, false).await },
        move |state, cx, snapshot| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            show_roles(&mut picker, cx, &id, action);
        },
    );
}

fn show_roles(picker: &mut Picker, cx: &mut Cx<'_>, id: &str, action: RoleAction) {
    let Some(account) = picker
        .account(id)
        .filter(|account| !account.roles.is_empty())
    else {
        picker.message("No roles are available for this account.");
        return;
    };
    let preferred = Picker::preferred_role(account).map(str::to_owned);
    show(picker, cx, View::Roles(action), "", preferred.as_deref());
}

fn submit(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, view: View) {
    let mut picker = state.borrow_mut();
    let value = if view.field().is_some() {
        picker.dialog.input.value()
    } else if let Some(id) = picker.dialog.selected_id() {
        id.to_owned()
    } else {
        return;
    };
    let (change, destination, highlight) = match view {
        View::Menu => {
            let account = picker
                .account_highlight
                .as_deref()
                .and_then(|id| picker.account(id));
            if value == "groups" {
                let group = account.and_then(|account| account.group.clone());
                show(&mut picker, cx, View::Groups, "", group.as_deref());
                return;
            }
            let Some(account) = account else { return };
            match value.as_str() {
                "region" => {
                    let region = account.region.clone();
                    show(&mut picker, cx, View::Region, &region, None);
                    return;
                }
                "role" | "profile" => {
                    let action = if value == "role" {
                        RoleAction::Prefer
                    } else {
                        RoleAction::Profile
                    };
                    drop(picker);
                    open_roles(state, cx, action);
                    return;
                }
                "favorite" => (Change::Favorite(!account.pinned), View::Menu, value),
                "assignment" => {
                    let preferred = account.group.as_ref().map(|group| format!("group:{group}"));
                    show(&mut picker, cx, View::Assignment, "", preferred.as_deref());
                    return;
                }
                _ => return,
            }
        }
        View::Region => (Change::Region(value), View::Menu, "region".into()),
        View::Roles(RoleAction::Prefer) => (Change::Role(value), View::Menu, "role".into()),
        View::Roles(RoleAction::Profile) => {
            let profile = picker
                .account_highlight
                .as_deref()
                .and_then(|id| picker.account(id))
                .and_then(|account| account.profiles.get(&value))
                .cloned()
                .unwrap_or_default();
            show(&mut picker, cx, View::Profile(value), &profile, None);
            return;
        }
        View::Profile(role) => (
            Change::Profile {
                role: role.clone(),
                profile: value,
            },
            View::Roles(RoleAction::Profile),
            role,
        ),
        View::Assignment => {
            if value == "create" {
                show(&mut picker, cx, View::CreateGroup, "", None);
                return;
            }
            let group = value.strip_prefix("group:").unwrap_or_default().to_owned();
            (Change::Assignment(group), View::Menu, "assignment".into())
        }
        View::CreateGroup => {
            if value.is_empty() {
                picker.message("Group name is required.");
                return;
            }
            if groups(&picker.snapshot).contains(value.as_str()) {
                picker.message("That group already exists. Select it from the group list to assign this account.");
                return;
            }
            (Change::Assignment(value), View::Menu, "assignment".into())
        }
        View::Groups => {
            show(&mut picker, cx, View::Group(value), "", None);
            return;
        }
        View::Group(group) => match value.as_str() {
            "rename" => {
                show(
                    &mut picker,
                    cx,
                    View::RenameGroup(group.clone()),
                    &group,
                    None,
                );
                return;
            }
            "remove" => {
                show(&mut picker, cx, View::ConfirmGroupRemoval(group), "", None);
                return;
            }
            "collapse" => (
                Change::Collapse {
                    collapsed: !is_collapsed(&picker.snapshot, &group),
                    group: group.clone(),
                },
                View::Group(group),
                value,
            ),
            _ => return,
        },
        View::RenameGroup(group) => {
            if value == group {
                back(&mut picker, cx, View::RenameGroup(group));
                return;
            }
            if groups(&picker.snapshot).contains(value.as_str()) {
                show(
                    &mut picker,
                    cx,
                    View::ConfirmGroupMerge {
                        group,
                        renamed: value,
                    },
                    "",
                    None,
                );
                return;
            }
            (
                Change::Rename {
                    group,
                    renamed: value.clone(),
                },
                View::Groups,
                value,
            )
        }
        View::ConfirmGroupRemoval(group) if value == "confirm" => {
            (Change::Remove(group), View::Groups, String::new())
        }
        View::ConfirmGroupMerge { group, renamed } if value == "confirm" => (
            Change::Rename {
                group,
                renamed: renamed.clone(),
            },
            View::Groups,
            renamed,
        ),
        View::ConfirmGroupRemoval(_) | View::ConfirmGroupMerge { .. } => {
            back(&mut picker, cx, view);
            return;
        }
    };
    let Some(session) = picker.snapshot.session.clone() else {
        picker.message("No SSO session selected.");
        return;
    };
    let workflow = picker.workflow.clone();
    let account_id = picker.account_highlight.clone();
    drop(picker);
    actions::run(
        state,
        cx.app(),
        Operation::Write,
        "Saving preferences…",
        async move { change.save(&workflow, &session, account_id.as_deref()) },
        move |state, cx, snapshot| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            show(&mut picker, cx, destination, "", Some(&highlight));
            picker.message("Preferences saved.");
        },
    );
}

enum Change {
    Region(String),
    Role(String),
    Profile { role: String, profile: String },
    Favorite(bool),
    Assignment(String),
    Rename { group: String, renamed: String },
    Remove(String),
    Collapse { group: String, collapsed: bool },
}

impl Change {
    fn save(
        self,
        workflow: &Workflow,
        session: &str,
        account_id: Option<&str>,
    ) -> Result<Snapshot> {
        let account_id = || account_id.context("No account selected");
        match self {
            Self::Region(region) => workflow.set_region(session, account_id()?, &region),
            Self::Role(role) => workflow.prefer_role(session, account_id()?, &role),
            Self::Profile { role, profile } => {
                workflow.set_profile(session, account_id()?, &role, &profile)
            }
            Self::Favorite(pinned) => workflow.pin_account(session, account_id()?, pinned),
            Self::Assignment(group) => workflow.set_account_group(session, account_id()?, &group),
            Self::Rename { group, renamed } => {
                workflow.rename_account_group(session, &group, &renamed)
            }
            Self::Remove(group) => workflow.remove_account_group(session, &group),
            Self::Collapse { group, collapsed } => {
                workflow.collapse_account_group(session, &group, collapsed)
            }
        }
    }
}
