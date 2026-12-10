use super::keybindings::Control;
use super::{
    Operation, Picker, Screen, Selection, actions,
    dialog::{Dialog, Row},
    matches_query,
};
use crate::snapshot::display;
use anyhow::{Context, Result};
use opentui::{
    input::KeyEventKind,
    prelude::{View as ContainerView, *},
};
use sesh_workflow::{Snapshot, Workflow};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

const AWS_REGIONS: &[(&str, &str)] = &[
    ("us-east-1", "US East (N. Virginia)"),
    ("us-east-2", "US East (Ohio)"),
    ("us-west-1", "US West (N. California)"),
    ("us-west-2", "US West (Oregon)"),
    ("af-south-1", "Africa (Cape Town)"),
    ("ap-east-1", "Asia Pacific (Hong Kong)"),
    ("ap-south-1", "Asia Pacific (Mumbai)"),
    ("ap-south-2", "Asia Pacific (Hyderabad)"),
    ("ap-northeast-1", "Asia Pacific (Tokyo)"),
    ("ap-northeast-2", "Asia Pacific (Seoul)"),
    ("ap-northeast-3", "Asia Pacific (Osaka)"),
    ("ap-southeast-1", "Asia Pacific (Singapore)"),
    ("ap-southeast-2", "Asia Pacific (Sydney)"),
    ("ap-southeast-3", "Asia Pacific (Jakarta)"),
    ("ap-southeast-4", "Asia Pacific (Melbourne)"),
    ("ca-central-1", "Canada (Central)"),
    ("eu-central-1", "Europe (Frankfurt)"),
    ("eu-central-2", "Europe (Zurich)"),
    ("eu-west-1", "Europe (Ireland)"),
    ("eu-west-2", "Europe (London)"),
    ("eu-west-3", "Europe (Paris)"),
    ("eu-south-1", "Europe (Milan)"),
    ("eu-south-2", "Europe (Spain)"),
    ("eu-north-1", "Europe (Stockholm)"),
    ("me-south-1", "Middle East (Bahrain)"),
    ("me-central-1", "Middle East (UAE)"),
    ("sa-east-1", "South America (São Paulo)"),
];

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
}

impl View {
    fn field(&self) -> Option<&'static str> {
        match self {
            Self::Profile(_) => Some("Profile name (alphanumeric, dash, underscore)"),
            Self::CreateGroup | Self::RenameGroup(_) => Some("Group name (1–64 characters)"),
            _ => None,
        }
    }

    fn search_placeholder(&self) -> Option<&'static str> {
        match self {
            Self::Assignment => Some("Search groups…"),
            Self::Roles(_) | Self::Region => Some("Search"),
            _ => None,
        }
    }
}

pub(super) fn open(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    open_view(state, cx, View::Menu);
}

pub(super) fn clear_profile(state: &Rc<RefCell<Picker>>, app: &App) {
    let (workflow, session, account_id, role) = {
        let mut picker = state.borrow_mut();
        actions::remember_account_view(&mut picker);
        let Some((account, session)) = picker
            .account_highlight
            .as_deref()
            .and_then(|id| picker.account(id))
            .zip(picker.snapshot.session.clone())
        else {
            return;
        };
        let Some(role) =
            Picker::preferred_role(account).or_else(|| account.roles.first().map(String::as_str))
        else {
            return;
        };
        if !account.profiles.contains_key(role) {
            return;
        }
        (
            picker.workflow.clone(),
            session,
            account.account_id.clone(),
            role.to_owned(),
        )
    };
    actions::run(
        state,
        app,
        Operation::Write,
        "Clearing CLI profile…",
        async move {
            workflow.set_profile(&session, &account_id, &role, "")?;
            workflow.untrack_role_credentials(&account_id, &role)?;
            workflow.snapshot(Some(&session), false)
        },
        |state, _, snapshot| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            picker.show_accounts();
            picker.message("");
            picker.success("CLI profile cleared");
        },
    );
}

pub(super) fn open_view(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, view: View) {
    let mut picker = state.borrow_mut();
    actions::remember_account_view(&mut picker);
    picker.filtering = false;
    if let View::Roles(action) = view {
        drop(picker);
        open_roles(state, cx, action);
        return;
    }
    let account = picker
        .account_highlight
        .as_deref()
        .and_then(|id| picker.account(id));
    let text = match &view {
        View::RenameGroup(group) => group.as_str(),
        _ => "",
    }
    .to_owned();
    let preferred = if matches!(view, View::Assignment) {
        account
            .and_then(|account| account.group.as_ref())
            .map(|group| format!("group:{group}"))
    } else if matches!(view, View::Region) {
        account.map(|account| account.region.clone())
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
    picker.message("");
    render(picker, cx.app(), preferred);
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
    if matches!(&picker.screen, Screen::Preferences(view) if view.search_placeholder().is_some()) {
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
        View::Region => {
            let current = account.map(|account| account.region.as_str());
            rows.extend(AWS_REGIONS.iter().map(|&(region, name)| {
                let mut row = Row::new(region, region);
                row.description = format!("  {name}");
                row.current = Some(current == Some(region));
                row
            }));
            "Select Region".to_owned()
        }
        View::Roles(action) => {
            if let Some(account) = account {
                for role in &account.roles {
                    row(role, &display(role));
                }
            }
            match action {
                RoleAction::Prefer => "Select Role",
                RoleAction::Profile => "Select Role for CLI Profile",
            }
            .to_owned()
        }
        View::Profile(_) => "Set CLI Profile".to_owned(),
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
        View::CreateGroup => "New group".to_owned(),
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
        View::RenameGroup(_) => "Rename group".to_owned(),
        View::ConfirmGroupRemoval(group) => format!("Remove {}?", display(group)),
    };
    let back = picker.keybindings.hint("back");
    if matches!(view, View::ConfirmGroupRemoval(_)) {
        let theme = app.theme();
        let body = ContainerView::new(app)
            .padding_x(2)
            .gap(1)
            .child(&picker.dialog.header(app, &title, &back, theme.error))
            .child(&Text::new(app, "Accounts move to Other accounts. Favorites remain favorites. No credentials are removed.")
                .fg(theme.foreground).wrap(WrapMode::Word).margin_edge(Edge::Bottom, 1))
            .child(&picker.dialog.footer(app, "", "Remove group", theme.error).justify(Justify::Start));
        picker.dialog.show(app, &body);
    } else if let Some(field) = view.field() {
        let theme = app.theme();
        Dialog::edit_colors(&picker.dialog.input, theme, false);
        let description = ContainerView::new(app).gap(1);
        let mut placeholder = field.to_owned();
        if let View::Profile(role) = view
            && let Some(account) = account
        {
            placeholder = profile_name(account, role);
            description.add(
                &ContainerView::new(app)
                    .child(&Text::new(
                        app,
                        [
                            "Account: ".fg(theme.muted),
                            display(&account.name).fg(theme.foreground),
                        ],
                    ))
                    .child(&Text::new(
                        app,
                        ["Role: ".fg(theme.muted), display(role).fg(theme.foreground)],
                    )),
            );
        } else if matches!(view, View::RenameGroup(_)) {
            description.add(
                &Text::new(app, "Using an existing group name merges the groups.").fg(theme.muted),
            );
        }
        description.add(
            &picker
                .dialog
                .input
                .margin_y(0)
                .placeholder(placeholder)
                .placeholder_color(theme.muted),
        );
        let body = ContainerView::new(app)
            .padding_x(2)
            .gap(1)
            .child(&picker.dialog.header(app, &title, &back, theme.foreground))
            .child(&description)
            .child(&picker.dialog.footer(app, "", "Submit", theme.highlight_bg));
        let focused = picker.dialog.input.is_focused();
        picker.dialog.show(app, &body);
        if focused {
            picker.dialog.input.focus();
        }
    } else {
        let placeholder = view.search_placeholder();
        if placeholder.is_some() {
            let query = picker.dialog.input.value().to_lowercase();
            rows.retain(|row| {
                matches_query(
                    &format!("{} {} {}", row.title, row.description, row.category),
                    &query,
                )
            });
        }
        let index = preferred
            .and_then(|id| rows.iter().position(|row| row.id == id))
            .unwrap_or(0);
        picker.dialog.select(index);
        if let Some(placeholder) = placeholder {
            picker
                .dialog
                .search_list(app, &title, &back, placeholder, &rows);
        } else {
            picker.dialog.list(app, &title, &back, None, &rows);
        }
    }
}

fn is_collapsed(snapshot: &Snapshot, group: &str) -> bool {
    snapshot.collapsed_groups.iter().any(|value| value == group)
}

pub(super) fn handle_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    let Screen::Preferences(view) = &picker.screen else {
        return false;
    };
    if view.field().is_none() {
        let command_modifiers =
            Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER | Modifiers::META;
        let typing = picker.dialog.editing() && key.is_typing(command_modifiers);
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
            if matches!(key.kind(), KeyEventKind::Press | KeyEventKind::Repeat) {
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
    if key.kind() != KeyEventKind::Press {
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
        View::Menu
        | View::Profile(_)
        | View::Roles(_)
        | View::Assignment
        | View::CreateGroup
        | View::RenameGroup(_)
        | View::ConfirmGroupRemoval(_) => {
            close(picker, cx);
            return;
        }
        View::Region => {
            close(picker, cx);
            return;
        }
        View::Groups => (View::Menu, String::new(), "groups".into()),
        View::Group(group) => (View::Groups, String::new(), group),
    };
    show(picker, cx, parent, &text, Some(&preferred));
}

fn close(picker: &mut Picker, cx: &mut Cx<'_>) {
    cx.app().blur();
    picker.dialog.close();
    picker.show_accounts();
    picker.message("");
}

fn profile_name(account: &sesh_core::snapshot::Account, role: &str) -> String {
    account
        .profiles
        .get(role)
        .filter(|name| !name.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{}-{role}", account.name))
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
        close(picker, cx);
        picker.toast(super::Variant::Error, "No roles found for this account", 3);
        return;
    };
    if matches!(action, RoleAction::Profile) && account.roles.len() == 1 {
        let role = account.roles[0].clone();
        show(picker, cx, View::Profile(role), "", None);
    } else {
        show(picker, cx, View::Roles(action), "", None);
    }
}

fn submit(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, view: View) {
    let mut picker = state.borrow_mut();
    let value = if view.field().is_some() {
        picker.dialog.input.value()
    } else if matches!(view, View::ConfirmGroupRemoval(_)) {
        String::new()
    } else if let Some(id) = picker.dialog.selected_id() {
        id.to_owned()
    } else {
        return;
    };
    let return_to_accounts = !matches!(view, View::Menu | View::Group(_));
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
                    show(&mut picker, cx, View::Region, "", Some(&region));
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
            show(&mut picker, cx, View::Profile(value), "", None);
            return;
        }
        View::Profile(role) => {
            let Some(account) = picker
                .account_highlight
                .as_deref()
                .and_then(|id| picker.account(id))
            else {
                return;
            };
            let name = if value.is_empty() {
                profile_name(account, &role)
            } else {
                value
            };
            let name: String = name
                .chars()
                .filter(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
                .collect();
            if name.is_empty() {
                close(&mut picker, cx);
                picker.toast(super::Variant::Error, "Invalid profile name", 3);
                return;
            }
            let account_id = account.account_id.clone();
            let account_name = account.name.clone();
            let Some(session) = picker.snapshot.session.clone() else {
                return;
            };
            let workflow = picker.workflow.clone();
            let display_role = role.clone();
            let profile = name.clone();
            close(&mut picker, cx);
            drop(picker);
            actions::run(
                state,
                cx.app(),
                Operation::Write,
                actions::Progress::ToastErrors("Setting CLI profile…"),
                async move {
                    let saved = workflow.set_profile(&session, &account_id, &role, &name)?;
                    let activation = workflow
                        .assume_role_for_profile(&session, &account_id, &role, &name)
                        .await;
                    let snapshot = workflow.snapshot(Some(&session), false).unwrap_or(saved);
                    Ok((activation, snapshot))
                },
                move |state, _, (activation, snapshot)| {
                    let mut picker = state.borrow_mut();
                    picker.replace_snapshot(snapshot);
                    picker.show_accounts();
                    picker.message("");
                    match activation {
                        Ok(activation) => {
                            picker.selection = Some(Selection(activation));
                            picker.credentials_set(&account_name, &display_role, Some(&profile));
                        }
                        Err(error) => {
                            picker.error(&format!("Failed to get credentials: {error:#}"));
                            picker.toast_error(&error);
                        }
                    }
                },
            );
            return;
        }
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
                close(&mut picker, cx);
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
            (
                Change::Rename {
                    group,
                    renamed: value.clone(),
                },
                View::Groups,
                value,
            )
        }
        View::ConfirmGroupRemoval(group) => (Change::Remove(group), View::Groups, String::new()),
    };
    let message = match &change {
        Change::Region(region) => Some(format!("Region set to {region}")),
        Change::Role(role) => Some(format!("Default role set to {}", display(role))),
        _ => None,
    };
    let Some(session) = picker.snapshot.session.clone() else {
        picker.error("No SSO session selected.");
        return;
    };
    let workflow = picker.workflow.clone();
    let account_id = picker.account_highlight.clone();
    if return_to_accounts {
        close(&mut picker, cx);
    }
    drop(picker);
    actions::run(
        state,
        cx.app(),
        Operation::Write,
        if message.is_none() {
            actions::Progress::ToastErrors("Saving preferences…")
        } else {
            actions::Progress::Status("Saving preferences…")
        },
        async move { change.save(&workflow, &session, account_id.as_deref()) },
        move |state, cx, snapshot| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            if return_to_accounts {
                picker.show_accounts();
            } else {
                show(&mut picker, cx, destination, "", Some(&highlight));
            }
            if let Some(message) = message {
                picker.message("");
                picker.success(&message);
            } else {
                picker.message("Preferences saved.");
            }
        },
    );
}

enum Change {
    Region(String),
    Role(String),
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
