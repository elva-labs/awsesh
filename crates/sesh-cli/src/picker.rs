mod access_sets;
mod account_view;
mod actions;
mod authentication;
mod chrome;
mod commands;
mod configuration;
mod credentials;
mod dialog;
mod keybindings;
mod palette;
mod pointer;
mod preferences;
mod projects;
mod sessions;
mod startup;
mod toasts;

use crate::snapshot::display;
use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use keybindings::{Control, Keybindings, Settings, TimeFormat};
use opentui::{app::TaskHandle, input::KeyEventKind, prelude::*};
use palette::Appearance;
use sesh_command_service::RoleEnvironment;
use sesh_core::snapshot::Account;
use sesh_workflow::{ShellRoleActivation, Snapshot, Workflow};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};
use toasts::{Toasts, Variant};

pub struct Selection(ShellRoleActivation);

impl Selection {
    pub fn print_summary(&self) {
        let activation = &self.0;
        let label = |text| sesh_command_service::paint("38;2;107;114;128", text);
        let account_id = sesh_command_service::paint("2", &display(&activation.account_id));
        println!();
        println!(
            "{}  {}",
            label("Session"),
            display(&activation.session_name)
        );
        println!(
            "{}  {} {account_id}",
            label("Account"),
            display(&activation.account_name)
        );
        println!("{}     {}", label("Role"), display(&activation.role_name));
        println!("{}   {}", label("Region"), display(&activation.region));
        if activation.profile_name != "default" && !activation.profile_name.is_empty() {
            println!(
                "{}  {}",
                label("Profile"),
                display(&activation.profile_name)
            );
        }
        println!();
    }

    pub fn write_shell_environment(&self, output: impl std::io::Write) -> std::io::Result<()> {
        let activation = &self.0;
        RoleEnvironment {
            profile_name: &activation.profile_name,
            account_id: &activation.account_id,
            account_name: &activation.account_name,
            role_name: &activation.role_name,
            session_name: &activation.session_name,
            region: &activation.region,
            credentials: &activation.credentials,
        }
        .write(output)
    }
}

#[derive(Clone, Copy)]
enum RoleIntent {
    Activate,
    Prefer,
    Console,
}

enum Screen {
    Sessions,
    SessionForm(sessions::Form),
    ConfirmDelete(String),
    Startup(startup::Prompt),
    Accounts,
    Roles {
        account_id: String,
        intent: RoleIntent,
    },
    AccessSets(access_sets::View),
    ProjectTargets(projects::View),
    Credentials(credentials::View),
    Preferences(preferences::View),
    Help(HelpView),
}

struct HelpView {
    previous: Box<Screen>,
    query: String,
    highlight: Option<String>,
}

enum Operation {
    Browse,
    RefreshAccounts,
    SignIn(String),
    Write,
}

struct Picker {
    app: App,
    workflow: Workflow,
    project_config: Option<sesh_command_service::project::ProjectConfig>,
    snapshot: Snapshot,
    account_order: Vec<usize>,
    screen: Screen,
    overlay: Option<commands::Overlay>,
    pending: Option<(Operation, TaskHandle)>,
    authentication: Option<authentication::View>,
    filtering: bool,
    account_query: String,
    account_highlight: Option<String>,
    favorites_collapsed: bool,
    selection: Option<Selection>,
    keybindings: Keybindings,
    default_region: String,
    secondary: Color,
    info: Color,
    time_format: TimeFormat,
    session_expirations: BTreeMap<String, DateTime<Utc>>,
    chrome: chrome::Chrome,
    dialog: dialog::Dialog,
    toasts: Rc<RefCell<Toasts>>,
    title: Text,
    input: Input,
    list: Select,
    status: Text,
    help: Text,
    visible: Vec<String>,
}

impl Picker {
    fn replace_snapshot(&mut self, snapshot: Snapshot) {
        self.account_order = account_view::account_order(&snapshot);
        self.snapshot = snapshot;
    }

    fn account(&self, id: &str) -> Option<&Account> {
        self.snapshot
            .accounts
            .iter()
            .find(|account| account.account_id == id)
    }

    fn highlighted(&self) -> Option<&str> {
        self.visible.get(self.list.selected()).map(String::as_str)
    }

    fn highlighted_group(&self) -> Option<&str> {
        let value = self.highlighted()?;
        if let Some(group) = value.strip_prefix("group:") {
            return Some(group);
        }
        let account = self.account(value)?;
        let group = if account.pinned {
            account_view::FAVORITES_GROUP
        } else {
            account.group.as_deref().unwrap_or_default()
        };
        self.visible
            .iter()
            .any(|row| row.strip_prefix("group:") == Some(group))
            .then_some(group)
    }

    fn preferred_role(account: &Account) -> Option<&str> {
        account
            .preferred_role
            .as_deref()
            .filter(|role| account.roles.iter().any(|available| available == role))
    }

    fn render(&mut self, preferred: Option<&str>) {
        if self.overlay.is_some() {
            commands::render(self, &self.app.clone(), preferred);
        } else {
            self.render_screen(preferred);
        }
    }

    fn render_screen(&mut self, preferred: Option<&str>) {
        match self.screen {
            Screen::Sessions => return chrome::render_sessions(self, preferred),
            Screen::Accounts => return account_view::render(self, preferred),
            Screen::Roles { .. } => {
                return account_view::render_roles(self, &self.app.clone(), preferred);
            }
            Screen::AccessSets(_) => {
                return access_sets::render(self, &self.app.clone(), preferred);
            }
            Screen::ProjectTargets(_) => {
                return projects::render(self, &self.app.clone(), preferred);
            }
            Screen::SessionForm(_)
            | Screen::ConfirmDelete(_)
            | Screen::Startup(_)
            | Screen::Preferences(_) => return,
            Screen::Credentials(_) => {
                return credentials::render(self, &self.app.clone(), preferred);
            }
            Screen::Help(_) => {
                chrome::use_plain_layout(self);
                return self.render_help();
            }
        }
    }

    fn render_help(&mut self) {
        let actions = [
            ("nav_up", "Previous row"),
            ("nav_down", "Next row"),
            ("nav_left", "Collapse account group"),
            ("nav_right", "Expand account group"),
            ("nav_page_up", "Previous page"),
            ("nav_page_down", "Next page"),
            ("select", "Select or confirm"),
            ("back", "Back or cancel"),
            ("quit", "Quit"),
            ("filter", "Filter"),
            ("refresh", "Refresh"),
            ("settings", "Settings"),
            ("session_add", "Add SSO session"),
            ("session_edit", "Edit SSO session"),
            ("session_delete", "Delete SSO session"),
            ("role_list", "Select a role"),
            ("profile_set", "Set CLI Profile"),
            ("browser_open", "Open AWS Console"),
            ("credentials", "View credentials"),
            ("access_sets", "View access sets"),
            ("project_targets", "View project targets (awsesh.toml)"),
            ("access_set_add", "Add an access set or profile"),
            ("access_set_edit", "Edit an access-set profile"),
            ("access_set_delete", "Delete an access set or profile"),
            ("access_set_open", "Activate an access set"),
            (
                "session_kill",
                "Remove credentials in the credentials screen",
            ),
            ("credentials_cleanup", "Clear credentials"),
            ("help", "Keyboard shortcuts"),
            ("command_list", "Open the command palette"),
        ];
        let rows = actions.iter().filter_map(|(action, label)| {
            let keys = self.keybindings.all_hints(action);
            (!keys.is_empty()).then(|| format!("{keys}   {label}"))
        });
        self.title.set_text("Sesh / Keyboard shortcuts");
        self.input.visible(false);
        self.list.visible(true).options(rows).select(0);
        self.visible.clear();
        self.help.set_text(self.keybindings.help(&[
            ("nav_up", "Up"),
            ("nav_down", "Down"),
            ("back", "Back"),
            ("help", "Close shortcuts"),
        ]));
    }

    fn toggle_help(&mut self) {
        let screen = std::mem::replace(&mut self.screen, Screen::Sessions);
        if let Screen::Help(help) = screen {
            self.screen = *help.previous;
            self.input.set_value(help.query);
            self.render(help.highlight.as_deref());
        } else {
            self.screen = Screen::Help(HelpView {
                previous: Box::new(screen),
                query: self.input.value(),
                highlight: self.highlighted().map(str::to_owned),
            });
            self.render(None);
        }
    }

    fn message(&self, message: &str) {
        self.notify(message, self.app.theme().muted);
    }

    fn success(&self, message: &str) {
        self.toast(Variant::Success, message, 3);
    }

    fn toast(&self, variant: Variant, message: &str, seconds: u64) {
        Toasts::show(
            &self.toasts,
            &self.app,
            variant,
            message,
            Duration::from_secs(seconds),
        );
    }

    fn toast_error(&self, error: &anyhow::Error) {
        self.toast(Variant::Error, &format!("{error:#}"), 5);
    }

    fn credentials_set(&self, account: &str, role: &str, profile: Option<&str>) {
        Toasts::credentials(&self.toasts, &self.app, account, role, profile);
    }

    fn warning(&self, message: &str) {
        self.notify(message, self.app.theme().warning);
    }

    fn error(&self, message: &str) {
        self.notify(message, self.app.theme().error);
    }

    fn notify(&self, message: &str, color: Color) {
        let message = message
            .split('\n')
            .map(display)
            .collect::<Vec<_>>()
            .join("\n");
        if self.dialog.active() {
            self.dialog.colored_status(&message, color);
            return;
        }
        self.status.set_text(&message).fg(color);
        if self.chrome.is_visible() {
            self.status.visible(!message.is_empty());
        }
    }

    fn show_accounts(&mut self) {
        if !matches!(self.screen, Screen::Accounts) || self.input.value() != self.account_query {
            self.input.set_value(&self.account_query);
        }
        self.screen = Screen::Accounts;
        let highlight = self
            .account_highlight
            .as_deref()
            .or(self.snapshot.last_account.as_deref())
            .map(str::to_owned);
        self.render(highlight.as_deref());
    }

    fn show_sessions(&mut self) {
        self.screen = Screen::Sessions;
        self.input.set_value("");
        self.session_expirations = chrome::session_expirations(self);
        let highlight = self
            .snapshot
            .session
            .as_deref()
            .or(self.snapshot.last_session.as_deref())
            .map(str::to_owned);
        self.render(highlight.as_deref());
        self.message("");
    }

    fn finish_filter(&mut self, cx: &mut Cx<'_>) {
        self.filtering = false;
        cx.app().blur();
        let highlight = self.highlighted().map(str::to_owned);
        self.render(highlight.as_deref());
    }

    fn start_filter(&mut self) {
        self.filtering = true;
        let highlight = self.highlighted().map(str::to_owned);
        self.render(highlight.as_deref());
        self.input.focus();
    }

    fn edit_filter(&mut self, cx: &mut Cx<'_>, key: Control<'_>, back: bool, select: bool) -> bool {
        if !back && !select {
            return false;
        }
        if key.kind() == KeyEventKind::Press {
            if back && !self.input.value().is_empty() {
                self.input.set_value("");
                self.render(None);
            } else {
                self.finish_filter(cx);
            }
        }
        true
    }

    fn navigation_action(&self, key: Control<'_>) -> Option<SelectAction> {
        if self.keybindings.matches("nav_up", key) {
            Some(SelectAction::MoveUp)
        } else if self.keybindings.matches("nav_down", key) {
            Some(SelectAction::MoveDown)
        } else if self.keybindings.matches("nav_page_up", key) {
            Some(SelectAction::PageUp)
        } else if self.keybindings.matches("nav_page_down", key) {
            Some(SelectAction::PageDown)
        } else {
            None
        }
    }

    fn refreshing_accounts(&self) -> bool {
        matches!(self.pending, Some((Operation::RefreshAccounts, _)))
    }

    fn navigate(&mut self, action: SelectAction) {
        self.chrome.follow_selection(&self.app);
        let group_selected = self
            .highlighted()
            .is_some_and(|id| id.starts_with("group:"));
        if self.chrome.is_visible()
            && matches!(action, SelectAction::PageUp | SelectAction::PageDown)
        {
            let selected = self.list.selected();
            let step = self.chrome.page_step();
            let next = if action == SelectAction::PageUp {
                selected.saturating_sub(step)
            } else {
                (selected + step).min(self.visible.len().saturating_sub(1))
            };
            self.list.select(next);
        } else {
            self.list.perform(action);
        }
        if matches!(self.screen, Screen::Accounts)
            && group_selected
                != self
                    .highlighted()
                    .is_some_and(|id| id.starts_with("group:"))
        {
            let highlight = self.highlighted().map(str::to_owned);
            account_view::render(self, highlight.as_deref());
        }
    }

    fn handle_key(state: &Rc<RefCell<Self>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
        let mut picker = state.borrow_mut();
        if picker.authentication.is_some() {
            return authentication::handle_key(&mut picker, cx, key);
        }
        let quit = picker.keybindings.matches("quit", key);
        let back = picker.keybindings.matches("back", key);
        let select = picker.keybindings.matches("select", key);
        if let Some((operation, _)) = &picker.pending {
            if picker.refreshing_accounts() && !quit && (picker.filtering || !back) {
                if picker.filtering {
                    return picker.edit_filter(cx, key, back, select);
                }
                if let Some(action) = picker.navigation_action(key) {
                    picker.navigate(action);
                    return true;
                }
                if key.kind() == KeyEventKind::Press && picker.keybindings.matches("filter", key) {
                    picker.start_filter();
                    return true;
                }
            }
            if matches!(operation, Operation::Write) || key.kind() != KeyEventKind::Press {
                return true;
            }
            if back || quit {
                picker.cancel_pending();
                if quit {
                    cx.quit();
                } else {
                    picker.message("Cancelled.");
                }
            }
            return true;
        }
        if quit {
            cx.quit();
            return true;
        }
        if (picker.overlay.is_some() || !picker.dialog.active())
            && picker.keybindings.matches("command_list", key)
        {
            if key.kind() == KeyEventKind::Press {
                commands::toggle(&mut picker, cx);
            }
            return true;
        }
        if picker.overlay.is_some() {
            drop(picker);
            return commands::handle_key(state, cx, key);
        }
        if key.kind() == KeyEventKind::Press
            && (matches!(picker.screen, Screen::Help(_)) && back
                || !picker.dialog.active()
                    && !picker.input.is_focused()
                    && picker.keybindings.matches("help", key))
        {
            picker.toggle_help();
            return true;
        }
        let screen_handler: Option<fn(&Rc<RefCell<Self>>, &mut Cx<'_>, Control<'_>) -> bool> =
            match picker.screen {
                Screen::SessionForm(_) => Some(sessions::form_key),
                Screen::ConfirmDelete(_) => Some(sessions::delete_key),
                Screen::Startup(_) => Some(startup::handle_key),
                Screen::Roles { .. } => Some(account_view::role_key),
                Screen::AccessSets(_) => Some(access_sets::handle_key),
                Screen::ProjectTargets(_) => Some(projects::handle_key),
                Screen::Credentials(_) => Some(credentials::handle_key),
                Screen::Preferences(_) => Some(preferences::handle_key),
                _ => None,
            };
        if let Some(handle_key) = screen_handler {
            drop(picker);
            return handle_key(state, cx, key);
        }
        if picker.filtering {
            return picker.edit_filter(cx, key, back, select);
        }
        if let Some(action) = picker.navigation_action(key) {
            picker.navigate(action);
            return true;
        }
        if key.kind() != KeyEventKind::Press {
            return false;
        }
        if picker.keybindings.matches("filter", key)
            && matches!(
                picker.screen,
                Screen::Sessions | Screen::Accounts | Screen::Roles { .. }
            )
        {
            picker.start_filter();
        } else if back {
            match picker.screen {
                Screen::Roles { .. } => {
                    picker.show_accounts();
                    picker.message("");
                }
                Screen::ConfirmDelete(_) => picker.show_sessions(),
                _ if !picker.input.value().is_empty() => {
                    picker.input.set_value("");
                    picker.render(None);
                }
                Screen::Accounts => picker.show_sessions(),
                Screen::Sessions => cx.quit(),
                Screen::SessionForm(_)
                | Screen::Startup(_)
                | Screen::AccessSets(_)
                | Screen::ProjectTargets(_)
                | Screen::Credentials(_)
                | Screen::Preferences(_)
                | Screen::Help(_) => return false,
            }
        } else if select {
            drop(picker);
            actions::submit(state, cx);
        } else if matches!(picker.screen, Screen::Sessions) {
            if picker.keybindings.matches("session_add", key) {
                sessions::begin_form(&mut picker, cx.app(), false);
            } else if picker.keybindings.matches("session_edit", key) {
                sessions::begin_form(&mut picker, cx.app(), true);
            } else if picker.keybindings.matches("session_delete", key) {
                sessions::confirm_delete(&mut picker, cx.app());
            } else if picker.keybindings.matches("session_kill", key) {
                drop(picker);
                commands::credential_command(state, cx, false);
            } else if picker.keybindings.matches("credentials_cleanup", key) {
                drop(picker);
                commands::credential_command(state, cx, true);
            } else if picker.keybindings.matches("settings", key) {
                commands::open_settings(&mut picker, cx);
            } else if picker.keybindings.matches("access_sets", key) {
                drop(picker);
                access_sets::open(state, cx);
            } else if picker.keybindings.matches("project_targets", key) {
                drop(picker);
                projects::open(state, cx);
            } else if picker.keybindings.matches("credentials", key) {
                drop(picker);
                credentials::open(state, cx);
            } else {
                return false;
            }
        } else if matches!(picker.screen, Screen::Accounts) {
            let collapse = picker.keybindings.matches("nav_left", key);
            let expand = picker.keybindings.matches("nav_right", key)
                && picker
                    .highlighted()
                    .is_some_and(|row| row.starts_with("group:"));
            if (collapse || expand)
                && let Some(group) = picker.highlighted_group().map(str::to_owned)
            {
                drop(picker);
                actions::collapse_group(state, cx.app(), group, Some(collapse));
            } else if picker.keybindings.matches("refresh", key) {
                drop(picker);
                actions::refresh(state, cx.app());
            } else if picker.keybindings.matches("role_list", key) {
                drop(picker);
                actions::open_roles(state, cx.app(), RoleIntent::Prefer);
            } else if picker.keybindings.matches("profile_set", key) {
                drop(picker);
                preferences::open_view(
                    state,
                    cx,
                    preferences::View::Roles(preferences::RoleAction::Profile),
                );
            } else if picker.keybindings.matches("profile_clear", key) {
                drop(picker);
                preferences::clear_profile(state, cx.app());
            } else if picker.keybindings.matches("region_set", key) {
                if picker
                    .highlighted()
                    .and_then(|id| picker.account(id))
                    .is_some()
                {
                    drop(picker);
                    preferences::open_view(state, cx, preferences::View::Region);
                }
            } else if picker.keybindings.matches("account_favorite", key) {
                drop(picker);
                actions::toggle_favorite(state, cx.app());
            } else if picker.keybindings.matches("account_group", key) {
                if picker
                    .highlighted()
                    .and_then(|id| picker.account(id))
                    .is_some()
                {
                    drop(picker);
                    preferences::open_view(state, cx, preferences::View::Assignment);
                }
            } else if picker.keybindings.matches("browser_open", key) {
                drop(picker);
                actions::open_roles(state, cx.app(), RoleIntent::Console);
            } else if picker.keybindings.matches("credentials_cleanup", key) {
                drop(picker);
                commands::credential_command(state, cx, true);
            } else if picker.keybindings.matches("credentials", key) {
                actions::remember_account_view(&mut picker);
                drop(picker);
                credentials::open(state, cx);
            } else if picker.keybindings.matches("settings", key) {
                commands::open_settings(&mut picker, cx);
            } else if picker.keybindings.direct("L", key) || picker.keybindings.direct("l", key) {
                drop(picker);
                actions::sign_in(state, cx.app());
            } else {
                return false;
            }
        } else {
            return false;
        }
        true
    }

    fn cancel_pending(&mut self) {
        if let Some((operation, task)) = self.pending.take() {
            task.abort();
            if let Operation::SignIn(name) = operation {
                self.workflow.cancel_login(&name);
            }
        }
    }

    fn reload_settings(&mut self, app: &App) {
        let settings = Settings::load();
        let appearance = settings.appearance(app);
        self.time_format = settings.time_format();
        self.keybindings = settings.keybindings;
        self.default_region = settings.default_region;
        self.apply_appearance(app, appearance);
    }

    fn appearance(&self) -> Appearance {
        Appearance {
            theme: self.app.theme(),
            secondary: self.secondary,
            info: self.info,
        }
    }

    fn apply_appearance(
        &mut self,
        app: &App,
        Appearance {
            theme,
            secondary,
            info,
        }: Appearance,
    ) {
        app.set_theme(theme);
        self.secondary = secondary;
        self.info = info;
        self.toasts.borrow_mut().set_info(app, info);
        self.chrome.set_theme(theme, app.size().0);
        self.title.fg(theme.accent);
        self.status.fg(theme.muted);
        self.help.fg(theme.muted);
        self.input
            .colors(theme.foreground, theme.input_bg)
            .focused_colors(theme.foreground, theme.input_focused_bg)
            .placeholder_color(theme.muted)
            .cursor_color(theme.cursor);
        self.list
            .colors(theme.foreground, theme.background)
            .focused_colors(theme.foreground, theme.surface)
            .selected_colors(theme.highlight_fg, theme.highlight_bg);
        if matches!(self.screen, Screen::Sessions | Screen::Accounts)
            || self.overlay.is_some() && self.chrome.is_visible()
        {
            let highlight = self.highlighted().map(str::to_owned);
            self.render_screen(highlight.as_deref());
        }
    }
}

fn matches_query(text: &str, query: &str) -> bool {
    let mut normalized = String::new();
    let mut needle = String::new();
    account_view::normalize_search(text, &mut normalized);
    query.split_whitespace().all(|term| {
        account_view::normalize_search(term, &mut needle);
        normalized.contains(&needle)
    })
}

pub fn pick(workflow: Workflow, session: Option<&str>) -> Result<Option<Selection>> {
    let settings = Settings::load();
    let snapshot = workflow.snapshot(None, false)?;
    if let Some(name) = session
        && !snapshot.sessions.iter().any(|session| session.name == name)
    {
        bail!("SSO session {name:?} not found; see 'sesh sessions'");
    }

    let mut options = settings.apply_appearance(AppOptions {
        tab_focus: false,
        focus_on_click: true,
        copy_on_select: false,
        exit_on_ctrl_c: false,
        capture_stderr: true,
        ..AppOptions::default()
    });
    options.host.terminal.mouse = opentui::native::MouseTracking::Motion;
    let app = App::new(options)?;
    let Appearance {
        theme,
        secondary,
        info,
    } = settings.appearance(&app);
    app.set_theme(theme);
    let time_format = settings.time_format();
    let title = Text::new(&app, "").bold().fg(theme.accent);
    let input = Input::new(&app);
    let list = Select::new(&app)
        .show_description(false)
        .show_scroll_indicator(true)
        .grow(1.0);
    let status = Text::new(&app, "").fg(theme.muted);
    let help = Text::new(&app, "")
        .fg(theme.muted)
        .wrap(opentui::native::WrapMode::Word);
    let chrome = chrome::Chrome::new(&app, theme, &list);
    chrome.mount(&app, &title, &input, &list, &status, &help);
    let dialog = dialog::Dialog::new(&app);
    let toasts = Toasts::mount(&app, info);

    let picker = Rc::new(RefCell::new(Picker {
        app: app.clone(),
        workflow,
        project_config: projects::discover_cwd(),
        account_order: account_view::account_order(&snapshot),
        snapshot,
        screen: Screen::Sessions,
        overlay: None,
        pending: None,
        authentication: None,
        filtering: false,
        account_query: String::new(),
        account_highlight: None,
        favorites_collapsed: false,
        selection: None,
        keybindings: settings.keybindings,
        default_region: settings.default_region,
        secondary,
        info,
        time_format,
        session_expirations: BTreeMap::new(),
        chrome,
        dialog,
        toasts,
        title,
        input: input.clone(),
        list,
        status,
        help,
        visible: Vec::new(),
    }));
    dialog::Dialog::bind(&picker, &app);
    pointer::bind(&picker, &app);
    app.on_selection({
        let picker = Rc::downgrade(&picker);
        move |cx, text| {
            if let Some(picker) = picker.upgrade()
                && cx.app().copy_to_clipboard(text)
            {
                picker
                    .borrow()
                    .toast(Variant::Info, "Copied to clipboard", 3);
                cx.app().clear_selection();
            }
        }
    });
    picker.borrow_mut().show_sessions();
    input.on_change({
        let picker = Rc::downgrade(&picker);
        move |_cx, _query| {
            let Some(picker) = picker.upgrade() else {
                return;
            };
            let mut picker = picker.borrow_mut();
            if picker.overlay.is_none() && matches!(picker.screen, Screen::SessionForm(_)) {
                return;
            }
            let highlight = picker.highlighted().map(str::to_owned);
            picker.render(highlight.as_deref());
        }
    });
    app.on_key_capture({
        let picker = Rc::downgrade(&picker);
        move |cx, key| {
            let Some(picker) = picker.upgrade() else {
                return;
            };
            if commands::handle_key_editor(&picker, cx, key) {
                cx.stop_propagation();
                cx.prevent_default();
                return;
            }
            let prefix = {
                let mut picker = picker.borrow_mut();
                let editing = picker.input.is_focused()
                    || picker.dialog.editing()
                    || matches!(&picker.screen, Screen::SessionForm(form) if form.editing());
                picker.keybindings.begin(key, editing)
            };
            let handled = prefix || Picker::handle_key(&picker, cx, key.into());
            let leader = picker.borrow_mut().keybindings.end();
            if handled || leader {
                cx.stop_propagation();
                cx.prevent_default();
            }
        }
    });
    if let Some(name) = session {
        actions::select_session(&picker, &app, name.to_owned());
    } else {
        startup::check(&picker, &app);
    }
    let result = app.run();
    let mut picker = picker.borrow_mut();
    picker.cancel_pending();
    result?;
    Ok(picker.selection.take())
}
