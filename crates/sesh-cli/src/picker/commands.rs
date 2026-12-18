use super::{
    Operation, Picker, RoleIntent, Screen, actions, configuration, credentials,
    dialog::{Dialog, Row},
    keybindings::{self, Control},
    matches_query, palette, preferences, sessions,
};
use crate::snapshot::display;
use opentui::{
    input::{KeyCode, KeyEvent, KeyEventKind, Modifiers},
    prelude::*,
};
use serde_json::{Value, json};
use sesh_appearance::ThemeCatalog;
use std::{borrow::Cow, cell::RefCell, rc::Rc};

#[path = "keybind_editor.rs"]
mod keybind_editor;
use keybind_editor::{Action as EditorAction, Editor};

pub(super) struct Overlay {
    focused: bool,
    mode: Mode,
}

enum Mode {
    Commands(Vec<Action>),
    Settings(Value),
    Keybinds(Value),
    KeybindEditor(Editor),
    Themes(ThemeSelection),
    Region,
}

struct ThemeSelection {
    catalog: ThemeCatalog,
    names: Vec<String>,
    current: String,
    mode: String,
    original: palette::Appearance,
}

impl ThemeSelection {
    fn new(picker: &Picker, config: &Value) -> anyhow::Result<Self> {
        let catalog = configuration::theme_catalog()?;
        let mut names: Vec<_> = catalog
            .names()?
            .into_iter()
            .filter(|&name| name != "system")
            .collect();
        let system = names
            .iter()
            .position(|name| name.to_lowercase().as_str() > "system")
            .unwrap_or(names.len());
        names.insert(system, "system");
        let names = names.into_iter().map(str::to_owned).collect();
        Ok(Self {
            catalog,
            names,
            current: config["theme"].as_str().unwrap_or("system").to_owned(),
            mode: configuration::DialogSettings::from_config(config)
                .mode
                .to_owned(),
            original: picker.appearance(),
        })
    }

    fn colors(&self, app: &App, name: &str) -> palette::Appearance {
        if name == self.current {
            return self.original;
        }
        palette::theme_colors(
            &self.catalog,
            name,
            &self.mode,
            app.palette().as_ref(),
            app.theme_mode(),
        )
    }
}

#[derive(Clone)]
enum Action {
    Settings,
    DefaultRegion,
    Editor,
    Help,
    Quit,
    AddSession,
    EditSession,
    DeleteSession,
    SelectSession,
    AccessSets,
    ProjectTargets,
    Credentials,
    KillSession,
    CleanupSession,
    Cleanup,
    Favorite(bool),
    MoveToGroup,
    RenameGroup(String),
    RemoveGroup(String),
    SetGroupCollapsed(String, bool),
    Profile,
    ClearProfile,
    Region,
    Activate,
    Roles,
    Console,
    Refresh,
    SignIn,
    AccountPreferences,
    ToggleGroup,
    BackToSessions,
}

impl Action {
    fn label(&self) -> Cow<'static, str> {
        match self {
            Self::Settings => "Settings",
            Self::DefaultRegion => "Default AWS region",
            Self::Editor => "Edit config.json in external editor",
            Self::Help => "Keyboard shortcuts",
            Self::Quit => "Quit",
            Self::AddSession => "Add SSO Session",
            Self::EditSession => "Edit SSO Session",
            Self::DeleteSession => "Delete SSO Session",
            Self::SelectSession => "Open selected SSO session",
            Self::AccessSets => "Access Sets",
            Self::ProjectTargets => "Project Targets",
            Self::Credentials => "View Credentials",
            Self::KillSession => "Kill Session Credentials",
            Self::CleanupSession => "Cleanup Session Credentials",
            Self::Cleanup => "Cleanup All Credentials",
            Self::Favorite(true) => "Remove from Favorites",
            Self::Favorite(false) => "Add to Favorites",
            Self::MoveToGroup => "Move to Group",
            Self::RenameGroup(group) => return format!("Rename group: {}", display(group)).into(),
            Self::RemoveGroup(group) => return format!("Remove group: {}", display(group)).into(),
            Self::SetGroupCollapsed(group, collapsed) => {
                let action = if *collapsed { "Collapse" } else { "Expand" };
                return format!("{action} group: {}", display(group)).into();
            }
            Self::Profile => "Set CLI Profile",
            Self::ClearProfile => "Clear CLI Profile",
            Self::Region => "Set Region",
            Self::Activate => "Activate credentials for selected account",
            Self::Roles => "View Roles",
            Self::Console => "Open in Browser",
            Self::Refresh => "Refresh Accounts",
            Self::SignIn => "Sign in to SSO",
            Self::AccountPreferences => "Account preferences",
            Self::ToggleGroup => "Collapse or expand selected account group",
            Self::BackToSessions => "Back to Sessions",
        }
        .into()
    }

    fn category(&self) -> &'static str {
        match self {
            Self::AccessSets
            | Self::ProjectTargets
            | Self::Credentials
            | Self::Settings
            | Self::Quit
            | Self::BackToSessions => "Application",
            Self::AddSession | Self::EditSession | Self::DeleteSession => "Session",
            Self::KillSession | Self::Cleanup | Self::CleanupSession => "Credentials",
            Self::Roles
            | Self::Console
            | Self::Refresh
            | Self::Favorite(_)
            | Self::MoveToGroup
            | Self::Profile
            | Self::ClearProfile
            | Self::Region => "Account",
            Self::RenameGroup(_) | Self::RemoveGroup(_) | Self::SetGroupCollapsed(..) => "Groups",
            _ => "Other",
        }
    }

    fn binding(&self) -> &'static str {
        match self {
            Self::AccessSets => "access_sets",
            Self::ProjectTargets => "project_targets",
            Self::Credentials => "credentials",
            Self::Settings => "settings",
            Self::Quit => "quit",
            Self::AddSession => "session_add",
            Self::EditSession => "session_edit",
            Self::DeleteSession => "session_delete",
            Self::KillSession => "session_kill",
            Self::Cleanup | Self::CleanupSession => "credentials_cleanup",
            Self::Roles => "role_list",
            Self::Console => "browser_open",
            Self::Refresh => "refresh",
            Self::Favorite(_) => "account_favorite",
            Self::MoveToGroup => "account_group",
            Self::Profile => "profile_set",
            Self::ClearProfile => "profile_clear",
            Self::Region => "region_set",
            Self::SelectSession | Self::Activate => "select",
            Self::BackToSessions => "back",
            Self::Help => "help",
            _ => "",
        }
    }

    fn available(picker: &Picker) -> Vec<Self> {
        let mut actions = Vec::new();
        match picker.screen {
            Screen::Sessions => {
                actions.push(Self::AccessSets);
                if picker.project_config.is_some() {
                    actions.push(Self::ProjectTargets);
                }
                actions.extend([
                    Self::Credentials,
                    Self::Settings,
                    Self::Quit,
                    Self::AddSession,
                ]);
                if picker.highlighted().is_some() {
                    actions.extend([Self::EditSession, Self::DeleteSession, Self::KillSession]);
                }
                actions.push(Self::Cleanup);
                if picker.highlighted().is_some() {
                    actions.push(Self::SelectSession);
                }
            }
            Screen::Accounts => {
                let account = picker.highlighted().and_then(|id| picker.account(id));
                if let Some(account) = account {
                    actions.extend([Self::Favorite(account.pinned), Self::MoveToGroup]);
                }
                actions.push(Self::Refresh);
                if let Some(account) = account {
                    actions.extend([Self::Console, Self::Roles, Self::Profile, Self::Region]);
                    let role = Picker::preferred_role(account)
                        .or_else(|| account.roles.first().map(String::as_str));
                    if role.is_some_and(|role| account.profiles.contains_key(role)) {
                        actions.push(Self::ClearProfile);
                    }
                }
                for group in preferences::groups(&picker.snapshot) {
                    let collapse = !picker
                        .snapshot
                        .collapsed_groups
                        .iter()
                        .any(|name| name == group);
                    actions.extend([
                        Self::RenameGroup(group.to_owned()),
                        Self::RemoveGroup(group.to_owned()),
                        Self::SetGroupCollapsed(group.to_owned(), collapse),
                    ]);
                }
                actions.extend([
                    Self::BackToSessions,
                    Self::Credentials,
                    Self::Settings,
                    Self::Quit,
                    Self::CleanupSession,
                    Self::SignIn,
                    Self::AccountPreferences,
                ]);
                if account.is_some() {
                    actions.push(Self::Activate);
                } else if picker.highlighted_group().is_some() {
                    actions.push(Self::ToggleGroup);
                }
            }
            Screen::AccessSets(_)
            | Screen::ProjectTargets(_)
            | Screen::Credentials(_)
            | Screen::Preferences(_) => {
                actions.extend([Self::BackToSessions, Self::Settings, Self::Quit]);
            }
            _ => actions.extend([Self::Settings, Self::Quit]),
        }
        actions.extend([Self::DefaultRegion, Self::Editor]);
        if !picker.input.is_focused() {
            actions.push(Self::Help);
        }
        actions
    }

    fn run(self, state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
        match self {
            Self::Settings => show_settings(&mut state.borrow_mut(), cx, None),
            Self::DefaultRegion => {
                let mut picker = state.borrow_mut();
                let current = picker.default_region.clone();
                set_mode(&mut picker, cx, Mode::Region, &current, None);
            }
            Self::Editor => edit_config(state, cx),
            _ => {
                {
                    let mut picker = state.borrow_mut();
                    close(&mut picker, cx);
                    if picker.filtering {
                        picker.finish_filter(cx);
                    }
                }
                match self {
                    Self::Help => {
                        cx.app().blur();
                        state.borrow_mut().toggle_help();
                    }
                    Self::Quit => cx.quit(),
                    Self::AddSession => {
                        sessions::begin_form(&mut state.borrow_mut(), cx.app(), false)
                    }
                    Self::EditSession => {
                        sessions::begin_form(&mut state.borrow_mut(), cx.app(), true)
                    }
                    Self::DeleteSession => {
                        sessions::confirm_delete(&mut state.borrow_mut(), cx.app())
                    }
                    Self::SelectSession | Self::Activate | Self::ToggleGroup => {
                        actions::submit(state, cx)
                    }
                    Self::AccessSets => super::access_sets::open(state, cx),
                    Self::ProjectTargets => super::projects::open(state, cx),
                    Self::Credentials => {
                        let mut picker = state.borrow_mut();
                        if matches!(picker.screen, Screen::Accounts) {
                            actions::remember_account_view(&mut picker);
                        }
                        drop(picker);
                        super::credentials::open(state, cx);
                    }
                    Self::KillSession | Self::CleanupSession | Self::Cleanup => {
                        let mut picker = state.borrow_mut();
                        let change = match self {
                            Self::KillSession => picker
                                .highlighted()
                                .map(|name| credentials::Change::KillSession(name.to_owned())),
                            Self::CleanupSession => {
                                actions::remember_account_view(&mut picker);
                                picker
                                    .snapshot
                                    .session
                                    .clone()
                                    .map(credentials::Change::CleanupSession)
                            }
                            _ => Some(credentials::Change::CleanupAll),
                        };
                        if let Some(change) = change {
                            credentials::confirm(&mut picker, cx.app(), change);
                        }
                    }
                    Self::Roles => actions::open_roles(state, cx.app(), RoleIntent::Prefer),
                    Self::Console => actions::open_roles(state, cx.app(), RoleIntent::Console),
                    Self::Refresh => actions::refresh(state, cx.app()),
                    Self::SignIn => actions::sign_in(state, cx.app()),
                    Self::Favorite(_) => actions::toggle_favorite(state, cx.app()),
                    Self::MoveToGroup => {
                        preferences::open_view(state, cx, preferences::View::Assignment)
                    }
                    Self::Profile => preferences::open_view(
                        state,
                        cx,
                        preferences::View::Roles(preferences::RoleAction::Profile),
                    ),
                    Self::ClearProfile => preferences::clear_profile(state, cx.app()),
                    Self::Region => preferences::open_view(state, cx, preferences::View::Region),
                    Self::RenameGroup(group) => {
                        preferences::open_view(state, cx, preferences::View::RenameGroup(group));
                    }
                    Self::RemoveGroup(group) => {
                        preferences::open_view(
                            state,
                            cx,
                            preferences::View::ConfirmGroupRemoval(group),
                        );
                    }
                    Self::SetGroupCollapsed(group, collapsed) => {
                        actions::collapse_group(state, cx.app(), group, Some(collapsed));
                    }
                    Self::AccountPreferences => preferences::open(state, cx),
                    Self::BackToSessions => {
                        cx.app().blur();
                        let mut picker = state.borrow_mut();
                        picker.filtering = false;
                        picker.show_sessions();
                    }
                    Self::Settings | Self::DefaultRegion | Self::Editor => {}
                }
            }
        }
    }
}

pub(super) fn toggle(picker: &mut Picker, cx: &mut Cx<'_>) {
    if picker.overlay.is_some() {
        dismiss(picker, cx);
        return;
    }
    if picker.dialog.active() {
        return;
    }
    picker.overlay = Some(Overlay {
        focused: picker.input.is_focused(),
        mode: Mode::Commands(Action::available(picker)),
    });
    cx.app().blur();
    picker.dialog.close();
    picker.dialog.input.set_value("");
    render(picker, cx.app(), None);
}

pub(super) fn credential_command(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, cleanup: bool) {
    let action = if matches!(state.borrow().screen, Screen::Accounts) {
        Action::CleanupSession
    } else if cleanup {
        Action::Cleanup
    } else {
        Action::KillSession
    };
    action.run(state, cx);
}

pub(super) fn dismiss(picker: &mut Picker, cx: &mut Cx<'_>) {
    if let Some(Mode::Themes(themes)) = picker.overlay.as_ref().map(|overlay| &overlay.mode) {
        picker.apply_appearance(cx.app(), themes.original);
    }
    close(picker, cx);
}

fn close(picker: &mut Picker, cx: &mut Cx<'_>) {
    if let Some(overlay) = picker.overlay.take() {
        cx.app().blur();
        picker.dialog.close();
        let highlight = picker.highlighted().map(str::to_owned);
        picker.render(highlight.as_deref());
        if overlay.focused {
            picker.input.focus();
        }
    }
}

fn set_mode(picker: &mut Picker, cx: &mut Cx<'_>, mode: Mode, text: &str, preferred: Option<&str>) {
    let Some(overlay) = &mut picker.overlay else {
        return;
    };
    let input = !matches!(mode, Mode::Commands(_) | Mode::KeybindEditor(..));
    overlay.mode = mode;
    cx.app().blur();
    picker.dialog.reset_list();
    picker.dialog.input.set_value(text);
    picker.dialog.status("");
    render(picker, cx.app(), preferred);
    if input {
        picker.dialog.focus_field(&picker.dialog.input);
    }
}

fn show_settings(picker: &mut Picker, cx: &mut Cx<'_>, preferred: Option<&str>) {
    let query = if picker
        .overlay
        .as_ref()
        .is_some_and(|overlay| matches!(overlay.mode, Mode::Settings(_)))
    {
        picker.dialog.input.value()
    } else {
        String::new()
    };
    let config = configuration::load();
    let (config, failure) = match config {
        Ok(config) => (config, None),
        Err(error) => (Value::Null, Some(error)),
    };
    set_mode(picker, cx, Mode::Settings(config), &query, preferred);
    if let Some(error) = failure {
        picker.error(&format!("{error:#}"));
    }
}

pub(super) fn open_settings(picker: &mut Picker, cx: &mut Cx<'_>) {
    if picker.overlay.is_none() {
        picker.dialog.input.set_value("");
        picker.overlay = Some(Overlay {
            focused: picker.input.is_focused(),
            mode: Mode::Settings(Value::Null),
        });
    }
    show_settings(picker, cx, None);
}

pub(super) fn resize(picker: &mut Picker, app: &App) {
    let preferred = picker.dialog.selected_id().map(str::to_owned);
    render(picker, app, preferred.as_deref());
}

pub(super) fn filter(picker: &mut Picker, app: &App) {
    let preferred = match picker.overlay.as_ref().map(|overlay| &overlay.mode) {
        Some(Mode::Themes(themes)) if picker.dialog.input.value().trim().is_empty() => {
            Some(themes.current.clone())
        }
        Some(Mode::Settings(_) | Mode::Keybinds(_) | Mode::Themes(_)) => None,
        _ => return,
    };
    picker.dialog.reset_list();
    render(picker, app, preferred.as_deref());
}

pub(super) fn render(picker: &mut Picker, app: &App, preferred: Option<&str>) {
    let back = picker.keybindings.hint("back");
    let Some(overlay) = &picker.overlay else {
        return;
    };
    let query = picker.dialog.input.value().to_lowercase();
    let mut rows = Vec::new();
    let (title, placeholder) = match &overlay.mode {
        Mode::Commands(actions) => {
            for action in actions {
                let label = action.label().into_owned();
                let mut row = Row::new(label.clone(), label);
                row.category = action.category();
                row.shortcut = picker.keybindings.hint(action.binding());
                rows.push(row);
            }
            ("Commands", None)
        }
        Mode::Settings(config) => {
            rows = settings_rows(config);
            ("Settings", Some("Search"))
        }
        Mode::Keybinds(_) => {
            rows = keybind_editor::GROUPS
                .iter()
                .flat_map(|&(category, actions)| {
                    actions.iter().map(|&(id, label)| {
                        let mut row = Row::new(id, label);
                        row.category = category;
                        row.shortcut = picker.keybindings.editor_hint(id);
                        row
                    })
                })
                .collect();
            ("Keybinds", Some("Search keybinds..."))
        }
        Mode::KeybindEditor(editor) => {
            let body = editor.body(app, &back, &picker.dialog);
            picker.dialog.show(app, &body);
            return;
        }
        Mode::Themes(themes) => {
            rows.extend(themes.names.iter().map(|name| {
                let mut row = Row::new(name, display(name));
                row.current = Some(name == &themes.current);
                row
            }));
            ("Themes", Some("Search"))
        }
        Mode::Region => {
            let theme = app.theme();
            Dialog::edit_colors(&picker.dialog.input, theme, false);
            let body = View::new(app)
                .padding_x(2)
                .gap(1)
                .child(
                    &picker
                        .dialog
                        .header(app, "Default AWS region", &back, theme.foreground),
                )
                .child(
                    &picker
                        .dialog
                        .input
                        .margin_y(0)
                        .placeholder("e.g. us-east-1"),
                )
                .child(&picker.dialog.footer(app, "", "Save", theme.highlight_bg));
            let focused = picker.dialog.input.is_focused();
            picker.dialog.show(app, &body);
            if focused {
                picker.dialog.input.focus();
            }
            return;
        }
    };
    let settings_search = matches!(overlay.mode, Mode::Settings(_) | Mode::Keybinds(_));
    if settings_search {
        let needle: String = query.split_whitespace().collect();
        let single_character = needle.chars().count() == 1;
        rows.retain(|row| {
            [&row.title, &row.description, row.category, &row.shortcut]
                .iter()
                .any(|text| {
                    let text: String = text.to_lowercase().split_whitespace().collect();
                    if single_character {
                        text.starts_with(&needle)
                    } else {
                        text.contains(&needle)
                    }
                })
        });
    } else if placeholder.is_some() {
        rows.retain(|row| {
            matches_query(
                &format!("{} {} {}", row.title, row.description, row.category),
                &query,
            )
        });
    }
    let selected = preferred
        .and_then(|id| rows.iter().position(|row| row.id == id))
        .unwrap_or(0);
    if let Mode::Themes(themes) = &overlay.mode
        && let Some(row) = rows.get(selected)
    {
        let colors = themes.colors(app, &row.id);
        if colors != picker.appearance() {
            picker.apply_appearance(app, colors);
        }
    }
    picker.dialog.select(selected);
    if let Some(placeholder) = placeholder.filter(|_| settings_search) {
        picker
            .dialog
            .search_list(app, title, &back, placeholder, &rows);
    } else {
        picker.dialog.list(app, title, &back, placeholder, &rows);
    }
}

fn settings_rows(config: &Value) -> Vec<Row> {
    let settings = configuration::DialogSettings::from_config(config);
    let mut rows = Vec::new();
    let mut setting = |id, title, category, current: Option<&str>| {
        let mut row = Row::new(id, title);
        row.category = category;
        if let Some(current) = current {
            row.description = format!(" Current: {}", display(current));
        }
        rows.push(row);
    };
    setting("theme", "Theme", "Appearance", None);
    setting(
        "theme_mode",
        "Toggle appearance",
        "Appearance",
        Some(settings.mode),
    );
    setting(
        "dateFormat",
        "Date format",
        "Preferences",
        Some(settings.date),
    );
    setting(
        "timeFormat",
        "Time format",
        "Preferences",
        Some(settings.time),
    );
    setting(
        "mouseEdgeScroll",
        "Mouse edge scroll",
        "Preferences",
        Some(if settings.mouse_edge_scroll {
            "on"
        } else {
            "off"
        }),
    );
    setting("keybinds", "Keybinds", "Preferences", None);
    if cfg!(windows) {
        setting(
            "useWslCredentials",
            "Use WSL credentials",
            "Integration",
            Some(if settings.wsl { "WSL" } else { "Windows" }),
        );
    }
    rows
}

pub(super) fn handle_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    let Some(overlay) = &picker.overlay else {
        return false;
    };
    let back = picker.keybindings.matches("back", key);
    let select = picker.keybindings.matches("select", key);
    if back || select {
        if key.kind() != KeyEventKind::Press {
            return true;
        }
        if back {
            match overlay.mode {
                Mode::Commands(_) | Mode::Settings(_) | Mode::Keybinds(_) => close(&mut picker, cx),
                Mode::KeybindEditor(..) => return true,
                Mode::Themes(_) => dismiss(&mut picker, cx),
                Mode::Region => show_settings(&mut picker, cx, None),
            }
        } else {
            drop(picker);
            submit(state, cx);
        }
        return true;
    }
    if !matches!(overlay.mode, Mode::Region) {
        let modifiers = Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER | Modifiers::META;
        let typing = key.is_typing(modifiers);
        let configured = !picker.dialog.editing() || !typing;
        let bindings = &picker.keybindings;
        let fixed_arrows = picker.dialog.editing();
        let delta = if (fixed_arrows && bindings.direct("up", key))
            || (configured && bindings.matches("nav_up", key))
        {
            Some(-1)
        } else if (fixed_arrows && bindings.direct("down", key))
            || (configured && bindings.matches("nav_down", key))
        {
            Some(1)
        } else if configured && bindings.matches("nav_page_up", key) {
            Some(-10)
        } else if configured && bindings.matches("nav_page_down", key) {
            Some(10)
        } else {
            None
        };
        if let Some(delta) = delta {
            if matches!(key.kind(), KeyEventKind::Press | KeyEventKind::Repeat) {
                let keep_highlight_at_top = matches!(&overlay.mode, Mode::Themes(themes)
                    if picker.dialog.selected_id() == Some(themes.current.as_str())
                        && picker.dialog.selected_starts_scrolled_list());
                let count = picker.dialog.row_count();
                picker.dialog.move_selection(count, delta);
                if keep_highlight_at_top {
                    picker.dialog.scroll_to_selection();
                }
                resize(&mut picker, cx.app());
            }
            return true;
        }
    }
    false
}

pub(super) fn handle_key_editor(
    state: &Rc<RefCell<Picker>>,
    cx: &mut Cx<'_>,
    key: &KeyEvent,
) -> bool {
    let mut picker = state.borrow_mut();
    let busy = picker.pending.is_some();
    let Some(Mode::KeybindEditor(editor)) =
        picker.overlay.as_mut().map(|overlay| &mut overlay.mode)
    else {
        return false;
    };
    if busy || key.kind != KeyEventKind::Press {
        return true;
    }
    if editor.capture_key(key) {
        render(&mut picker, cx.app(), None);
        return true;
    }
    if key.code == KeyCode::Escape {
        open_keybinds(&mut picker, cx);
        return true;
    }
    if picker.keybindings.matches("back", key) {
        close(&mut picker, cx);
        return true;
    }
    let action = match key.code {
        KeyCode::Char('a' | 'A') | KeyCode::Enter => EditorAction::Add,
        KeyCode::Char('l' | 'L') => EditorAction::AddLeader,
        KeyCode::Char('d' | 'D') => EditorAction::Remove,
        KeyCode::Char('c' | 'C') => EditorAction::Clear,
        KeyCode::Char('r' | 'R') => EditorAction::Reset,
        KeyCode::Char('s' | 'S') => EditorAction::Save,
        _ => return true,
    };
    drop(picker);
    apply_editor_action(state, cx, action);
    true
}

pub(super) fn handle_editor_control(
    state: &Rc<RefCell<Picker>>,
    cx: &mut Cx<'_>,
    action: &str,
) -> bool {
    let editor_open = matches!(
        state.borrow().overlay.as_ref().map(|overlay| &overlay.mode),
        Some(Mode::KeybindEditor(_))
    );
    if !editor_open {
        return false;
    }
    if action == "back" {
        open_keybinds(&mut state.borrow_mut(), cx);
        return true;
    }
    let action = match action {
        "keybind_add" => EditorAction::Add,
        "keybind_add_leader" => EditorAction::AddLeader,
        "keybind_remove" => EditorAction::Remove,
        "keybind_clear" => EditorAction::Clear,
        "keybind_reset" => EditorAction::Reset,
        "keybind_save" => EditorAction::Save,
        _ => return false,
    };
    apply_editor_action(state, cx, action);
    true
}

fn apply_editor_action(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, action: EditorAction) {
    let mut picker = state.borrow_mut();
    if picker.pending.is_some() {
        return;
    }
    let Some(Mode::KeybindEditor(editor)) =
        picker.overlay.as_mut().map(|overlay| &mut overlay.mode)
    else {
        return;
    };
    match action {
        EditorAction::Save => {
            let action = editor.action;
            let bindings = editor.bindings.clone();
            drop(picker);
            actions::run(
                state,
                cx.app(),
                Operation::Write,
                "Saving settings…",
                async move {
                    configuration::save_keybind(action, &bindings, keybindings::defaults(action))
                },
                |state, cx, ()| {
                    let mut picker = state.borrow_mut();
                    picker.reload_settings(cx.app());
                    open_keybinds(&mut picker, cx);
                },
            );
        }
        _ => {
            editor.apply(action);
            render(&mut picker, cx.app(), None);
        }
    }
}

fn open_keybinds(picker: &mut Picker, cx: &mut Cx<'_>) {
    match configuration::load() {
        Ok(config) => set_mode(picker, cx, Mode::Keybinds(config), "", None),
        Err(error) => picker.error(&format!("{error:#}")),
    }
}

fn submit(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let mut picker = state.borrow_mut();
    let Some(overlay) = &picker.overlay else {
        return;
    };
    if matches!(overlay.mode, Mode::Region) {
        let region = picker.dialog.input.value().trim().to_owned();
        if !configuration::valid_region(&region) {
            picker.error("Enter an AWS region such as us-east-1.");
            return;
        }
        drop(picker);
        save(state, cx, "defaultRegion", json!(region));
        return;
    }
    let Some(value) = picker.dialog.selected_id().map(str::to_owned) else {
        return;
    };
    match &overlay.mode {
        Mode::Commands(actions) => {
            let action = actions
                .iter()
                .find(|action| action.label() == value)
                .cloned();
            drop(picker);
            if let Some(action) = action {
                action.run(state, cx);
            }
        }
        Mode::Settings(config) => match value.as_str() {
            "theme" => match ThemeSelection::new(&picker, config) {
                Ok(themes) => {
                    let current = themes.current.clone();
                    set_mode(&mut picker, cx, Mode::Themes(themes), "", Some(&current));
                }
                Err(error) => picker.error(&format!("{error:#}")),
            },
            "theme_mode" => {
                let current = configuration::DialogSettings::from_config(config).mode;
                let next = match current {
                    "system" => "dark",
                    "dark" => "light",
                    _ => "system",
                };
                drop(picker);
                save(state, cx, "theme_mode", json!(next));
            }
            "dateFormat" | "timeFormat" | "mouseEdgeScroll" => {
                let settings = configuration::DialogSettings::from_config(config);
                let (field, next) = match value.as_str() {
                    "dateFormat" => (
                        "dateFormat",
                        json!(if settings.date == "dd/mm/yyyy" {
                            "mm/dd/yyyy"
                        } else {
                            "dd/mm/yyyy"
                        }),
                    ),
                    "timeFormat" => (
                        "timeFormat",
                        json!(if settings.time == "24h" { "12h" } else { "24h" }),
                    ),
                    _ => ("mouseEdgeScroll", json!(!settings.mouse_edge_scroll)),
                };
                drop(picker);
                save(state, cx, field, next);
            }
            "keybinds" => open_keybinds(&mut picker, cx),
            "useWslCredentials" => {
                let enabled = config["useWslCredentials"].as_bool() == Some(true);
                drop(picker);
                save(state, cx, "useWslCredentials", json!(!enabled));
            }
            _ => {}
        },
        Mode::Themes(_) => {
            drop(picker);
            save(state, cx, "theme", json!(value));
        }
        Mode::Keybinds(config) => {
            if let Some(editor) = Editor::new(&value, config) {
                set_mode(&mut picker, cx, Mode::KeybindEditor(editor), "", None);
            }
        }
        Mode::Region | Mode::KeybindEditor(..) => {}
    }
}

fn save(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, field: &'static str, value: Value) {
    actions::run(
        state,
        cx.app(),
        Operation::Write,
        "Saving settings…",
        async move { configuration::save(field, value) },
        move |state, cx, ()| {
            let mut picker = state.borrow_mut();
            picker.reload_settings(cx.app());
            if field == "theme" {
                close(&mut picker, cx);
            } else {
                show_settings(&mut picker, cx, Some(field));
                picker.message("Settings saved.");
            }
        },
    );
}

fn edit_config(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>) {
    let state = Rc::clone(state);
    cx.app().release_terminal(move |cx| {
        let result = configuration::edit().and_then(|()| configuration::load());
        let mut picker = state.borrow_mut();
        match result {
            Ok(_) => {
                picker.reload_settings(cx.app());
                show_settings(&mut picker, cx, Some("editor"));
                picker.message("Configuration reloaded.");
            }
            Err(error) => picker.error(&format!("{error:#}")),
        }
    });
}
