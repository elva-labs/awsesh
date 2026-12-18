use super::keybindings::Control;
use super::{
    Operation, Picker, Screen, Selection, Variant, actions,
    chrome::{self, Page, Row, Tone},
    matches_query,
};
use crate::snapshot::display;
use anyhow::anyhow;
use opentui::{input::KeyEventKind, prelude::*};
use sesh_command_service::{
    project::{PROJECT_CONFIG_FILE, ProjectConfig, ResolvedTarget, TrustStatus, TrustStore},
    resolve::{AccountQuery, ResolveFailure, resolve_account},
};
use sesh_storage::Storage;
use sesh_workflow::Workflow;
use std::{cell::RefCell, env, rc::Rc};

pub(super) enum View {
    List,
    ConfirmTrust(ResolvedTarget, TrustStatus),
    ConfirmTrustAll,
    ConfirmRevoke(ResolvedTarget),
}

pub(super) fn discover_cwd() -> Option<ProjectConfig> {
    let cwd = env::current_dir().ok()?;
    ProjectConfig::discover(&cwd).ok().flatten()
}

pub(super) fn open(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let mut picker = state.borrow_mut();
    picker.project_config = discover_cwd();
    picker.dialog.close();
    picker.finish_filter(cx);
    picker.input.set_value("");
    picker.screen = Screen::ProjectTargets(View::List);
    render(&mut picker, cx.app(), None);
}

pub(super) fn summary_badge(picker: &Picker) -> Option<String> {
    let config = picker.project_config.as_ref()?;
    let store = TrustStore::new(&picker.workflow.paths().data_dir);
    let total = config.targets.len();
    let untrusted = config
        .targets
        .values()
        .filter(|target| {
            store
                .status(&config.scope, target)
                .map(|status| status != TrustStatus::Trusted)
                .unwrap_or(true)
        })
        .count();
    if untrusted > 0 {
        Some(format!(
            "{PROJECT_CONFIG_FILE} · {untrusted}/{total} needs trust"
        ))
    } else {
        Some(format!("{PROJECT_CONFIG_FILE} · {total} targets"))
    }
}

pub(super) fn render(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let Screen::ProjectTargets(view) = &picker.screen else {
        return;
    };
    let show_dialog = !matches!(view, View::List);
    render_list(picker, preferred);
    if show_dialog {
        render_dialog(picker, app);
    } else {
        picker.dialog.close();
    }
}

fn render_list(picker: &mut Picker, preferred: Option<&str>) {
    let query = picker.input.value().to_lowercase();
    let theme = picker.app.theme();
    let store = TrustStore::new(&picker.workflow.paths().data_dir);

    let (subtitle, right_header, rows, empty) = match &picker.project_config {
        Some(config) => {
            let mut rows = Vec::new();
            let mut trusted_count = 0usize;
            for (index, target) in config.targets.values().enumerate() {
                let status = store
                    .status(&config.scope, target)
                    .unwrap_or(TrustStatus::Untrusted);
                if status == TrustStatus::Trusted {
                    trusted_count += 1;
                }
                let role_label = target.role.as_deref().unwrap_or("auto role");
                let region_label = target.region.as_deref().unwrap_or("default region");
                let haystack = format!(
                    "{} {} {} {}",
                    target.name, target.account_id, role_label, region_label
                );
                if !matches_query(&haystack, &query) {
                    continue;
                }
                let (indicator, right) = match status {
                    TrustStatus::Trusted => (theme.success, "Trusted"),
                    TrustStatus::Untrusted => (theme.warning, "Untrusted"),
                    TrustStatus::Changed { .. } => (theme.error, "Changed"),
                };
                rows.push(Row {
                    id: target.name.clone(),
                    title: display(&target.name),
                    subtitle: Some(format!(
                        "{} · {} · {}",
                        display(&target.account_id),
                        display(role_label),
                        display(region_label),
                    )),
                    right: Some(right.into()),
                    indicator: Some(indicator),
                    tone: Tone::Normal,
                    separator: index > 0,
                });
            }
            let total = config.targets.len();
            let subtitle = format!(
                "{} · {trusted_count}/{total} trusted",
                display(&config.scope.display_path)
            );
            let right_header = config
                .targets
                .values()
                .find_map(|target| target.start_url.as_deref())
                .map(display)
                .unwrap_or_default();
            let empty = if config.targets.is_empty() {
                format!("No targets found in {PROJECT_CONFIG_FILE}")
            } else {
                "No matching targets".into()
            };
            (subtitle, right_header, rows, empty)
        }
        None => (
            "No awsesh.toml found in current directory or parent".into(),
            String::new(),
            Vec::new(),
            format!(
                "No {PROJECT_CONFIG_FILE} discovered\n\nAdd an {PROJECT_CONFIG_FILE} to your repository root to share targets."
            ),
        ),
    };

    chrome::render(
        picker,
        preferred,
        Page {
            title: "Project Targets".into(),
            subtitle,
            right_header,
            placeholder: "Filter targets...",
            empty,
            rows,
            hints: vec![
                ("select", "Activate / Trust"),
                ("session_add", "Trust All"),
                ("session_delete", "Revoke"),
                ("refresh", "Refresh"),
                ("back", "Back"),
            ],
        },
    );
}

fn render_dialog(picker: &mut Picker, app: &App) {
    let theme = picker.app.theme();
    let Screen::ProjectTargets(view) = &picker.screen else {
        return;
    };
    let (title, message, warning, action, color) = match view {
        View::ConfirmTrust(target, status) => {
            let heading = match status {
                TrustStatus::Changed { .. } => {
                    format!("Re-trust changed target '{}'?", display(&target.name))
                }
                _ => format!("Trust target '{}'?", display(&target.name)),
            };
            let mut lines = vec![
                format!("Account: {}", display(&target.account_id)),
                format!(
                    "Role:    {}",
                    display(target.role.as_deref().unwrap_or("auto"))
                ),
            ];
            if let Some(region) = &target.region {
                lines.push(format!("Region:  {}", display(region)));
            }
            if let Some(url) = &target.start_url {
                lines.push(format!("Portal:  {}", display(url)));
            }
            let warning = if let TrustStatus::Changed {
                previous_account_id,
                previous_role,
            } = status
            {
                format!(
                    "Previously approved: {} ({})",
                    display(previous_account_id),
                    display(previous_role.as_deref().unwrap_or("auto"))
                )
            } else {
                "Linked git worktrees of this repository will share this approval.".into()
            };
            (heading, lines.join("\n"), warning, "Trust", theme.accent)
        }
        View::ConfirmTrustAll => {
            let count = picker
                .project_config
                .as_ref()
                .map_or(0, |config| config.targets.len());
            (
                "Trust all project targets?".into(),
                format!(
                    "Approve all {count} target(s) in {PROJECT_CONFIG_FILE} for this repository."
                ),
                "Linked git worktrees will inherit this approval until targets change.".into(),
                "Trust All",
                theme.accent,
            )
        }
        View::ConfirmRevoke(target) => (
            format!("Revoke trust for '{}'?", display(&target.name)),
            format!(
                "Remove local trust approval for target '{}' ({}).",
                display(&target.name),
                display(&target.account_id)
            ),
            String::new(),
            "Revoke",
            theme.error,
        ),
        View::List => return,
    };

    let body = opentui::prelude::View::new(app)
        .width(Length::percent(100.0))
        .padding_edge(Edge::Left, 1)
        .padding_edge(Edge::Right, 1)
        .child(
            &picker
                .dialog
                .header(app, &title, &picker.keybindings.hint("back"), color),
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

    let movement = if picker.keybindings.matches("nav_up", key) {
        Some(SelectAction::MoveUp)
    } else if picker.keybindings.matches("nav_down", key) {
        Some(SelectAction::MoveDown)
    } else if picker.keybindings.matches("nav_page_up", key) {
        Some(SelectAction::PageUp)
    } else if picker.keybindings.matches("nav_page_down", key) {
        Some(SelectAction::PageDown)
    } else {
        None
    };
    if let Some(action) = movement {
        if key.kind() != KeyEventKind::Release
            && matches!(picker.screen, Screen::ProjectTargets(View::List))
        {
            picker.navigate(action);
        }
        return true;
    }

    if key.kind() != KeyEventKind::Press {
        return false;
    }

    let is_list = matches!(picker.screen, Screen::ProjectTargets(View::List));

    if back {
        if is_list {
            if !picker.input.value().is_empty() {
                picker.input.set_value("");
                render(&mut picker, cx.app(), None);
            } else {
                picker.show_sessions();
            }
        } else {
            let highlight = picker.highlighted().map(str::to_owned);
            picker.screen = Screen::ProjectTargets(View::List);
            render(&mut picker, cx.app(), highlight.as_deref());
        }
        return true;
    }

    if !is_list {
        if select {
            let dialog = std::mem::replace(&mut picker.screen, Screen::ProjectTargets(View::List));
            let highlight = picker.highlighted().map(str::to_owned);
            let data_dir = picker.workflow.paths().data_dir.clone();
            let store = TrustStore::new(&data_dir);
            if let Some(config) = picker.project_config.clone() {
                match dialog {
                    Screen::ProjectTargets(View::ConfirmTrust(target, _)) => {
                        match store.approve_config(&config, &[&target]) {
                            Ok(()) => {
                                picker.toast(
                                    Variant::Success,
                                    &format!("Trusted target '{}'", target.name),
                                    3,
                                );
                            }
                            Err(error) => {
                                picker.toast(Variant::Error, &error.to_string(), 5);
                            }
                        }
                    }
                    Screen::ProjectTargets(View::ConfirmTrustAll) => {
                        let all: Vec<&ResolvedTarget> = config.targets.values().collect();
                        match store.approve_config(&config, &all) {
                            Ok(()) => {
                                picker.toast(
                                    Variant::Success,
                                    &format!("Trusted {} target(s)", all.len()),
                                    3,
                                );
                            }
                            Err(error) => {
                                picker.toast(Variant::Error, &error.to_string(), 5);
                            }
                        }
                    }
                    Screen::ProjectTargets(View::ConfirmRevoke(target)) => {
                        match store.revoke(&config.scope, Some(&target.name)) {
                            Ok(true) => {
                                picker.toast(
                                    Variant::Info,
                                    &format!("Revoked trust for '{}'", target.name),
                                    3,
                                );
                            }
                            Ok(false) => {
                                picker.toast(Variant::Info, "Target was not trusted", 3);
                            }
                            Err(error) => {
                                picker.toast(Variant::Error, &error.to_string(), 5);
                            }
                        }
                    }
                    _ => {}
                }
            }
            render(&mut picker, cx.app(), highlight.as_deref());
            return true;
        }
        return false;
    }

    if picker.keybindings.matches("filter", key) {
        picker.start_filter();
        return true;
    }

    if picker.keybindings.matches("refresh", key) {
        let highlight = picker.highlighted().map(str::to_owned);
        picker.project_config = discover_cwd();
        render(&mut picker, cx.app(), highlight.as_deref());
        picker.toast(Variant::Info, "Refreshed project targets", 2);
        return true;
    }

    if picker.keybindings.matches("session_add", key) {
        if picker
            .project_config
            .as_ref()
            .is_some_and(|config| !config.targets.is_empty())
        {
            let highlight = picker.highlighted().map(str::to_owned);
            picker.screen = Screen::ProjectTargets(View::ConfirmTrustAll);
            render(&mut picker, cx.app(), highlight.as_deref());
        }
        return true;
    }

    if picker.keybindings.matches("session_delete", key) {
        let selected = picker.highlighted().map(str::to_owned);
        if let Some(name) = selected.as_deref()
            && let Some(target) = picker
                .project_config
                .as_ref()
                .and_then(|config| config.target(name))
                .cloned()
        {
            picker.screen = Screen::ProjectTargets(View::ConfirmRevoke(target));
            render(&mut picker, cx.app(), selected.as_deref());
        }
        return true;
    }

    if select {
        let selected = picker.highlighted().map(str::to_owned);
        let Some(name) = selected.as_deref() else {
            return true;
        };
        let Some(config) = picker.project_config.clone() else {
            return true;
        };
        let Some(target) = config.target(name).cloned() else {
            return true;
        };
        let store = TrustStore::new(&picker.workflow.paths().data_dir);
        let status = store
            .status(&config.scope, &target)
            .unwrap_or(TrustStatus::Untrusted);
        if status != TrustStatus::Trusted {
            picker.screen = Screen::ProjectTargets(View::ConfirmTrust(target, status));
            render(&mut picker, cx.app(), selected.as_deref());
            return true;
        }
        let workflow = picker.workflow.clone();
        drop(picker);
        activate_target(state, cx.app(), workflow, target);
        return true;
    }

    false
}

fn activate_target(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    workflow: Workflow,
    target: ResolvedTarget,
) {
    let label = target.name.clone();
    actions::run(
        state,
        app,
        Operation::Write,
        "Activating project target…",
        async move {
            let paths = workflow.paths();
            let storage = Storage::new(&paths.config_dir, &paths.data_dir);
            let resolved = resolve_account(
                &storage,
                &AccountQuery {
                    account_id: &target.account_id,
                    start_url: target.start_url.as_deref(),
                    sso_region: target.sso_region.as_deref(),
                    session_name: None,
                },
            )
            .await?
            .map_err(|failure| anyhow!(describe_resolve_failure(&failure)))?;

            let role = target
                .role
                .clone()
                .or_else(|| {
                    storage
                        .preferred_role(&resolved.session.name, &resolved.account.account_id)
                        .ok()
                        .flatten()
                })
                .ok_or_else(|| {
                    anyhow!(
                        "No role specified for target '{}' ({})",
                        target.name,
                        target.account_id
                    )
                })?;

            if let Some(region) = &target.region {
                let _ = storage.set_preferred_region(
                    &resolved.session.name,
                    &resolved.account.account_id,
                    region,
                );
            }

            let activation = workflow
                .assume_role_for_shell(&resolved.session.name, &resolved.account.account_id, &role)
                .await?;
            let snapshot = workflow.snapshot(None, false)?;
            Ok((activation, snapshot))
        },
        move |state, app, (activation, snapshot)| {
            let mut picker = state.borrow_mut();
            let highlight = picker.highlighted().map(str::to_owned);
            picker.replace_snapshot(snapshot);
            let summary = format!(
                "Activated '{}' ({} / {})",
                label, activation.account_name, activation.role_name
            );
            picker.selection = Some(Selection(activation));
            render(&mut picker, app, highlight.as_deref());
            picker.toast(Variant::Success, &summary, 4);
        },
    );
}

fn describe_resolve_failure(failure: &ResolveFailure) -> String {
    match failure {
        ResolveFailure::InvalidAccountId(id) => format!("Invalid account ID '{id}'"),
        ResolveFailure::NoSessions => "No SSO sessions configured".into(),
        ResolveFailure::SessionNotFound(name) => format!("SSO session '{name}' not found"),
        ResolveFailure::OrganizationNotConfigured { start_url, .. } => {
            format!("No local SSO session configured for {start_url}")
        }
        ResolveFailure::NotAuthenticated { session_name } => {
            format!("No valid SSO token for '{session_name}'. Run 'awsesh auth {session_name}'.")
        }
        ResolveFailure::AmbiguousAccount { account_id, .. } => {
            format!("Account '{account_id}' matches multiple local SSO sessions")
        }
        ResolveFailure::AccountNotFound { account_id, .. } => {
            format!("Account '{account_id}' not found in configured SSO sessions")
        }
    }
}
