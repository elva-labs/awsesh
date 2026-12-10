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
mod sessions;

use crate::{shell::Script, snapshot::display};
use anyhow::{Result, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use keybindings::{Keybindings, Settings, TimeFormat};
use opentui::{
    app::TaskHandle,
    input::{KeyEvent, KeyEventKind},
    prelude::*,
};
use sesh_core::snapshot::Account;
use sesh_workflow::{ShellRoleActivation, Snapshot, Workflow};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub struct Selection(ShellRoleActivation);

impl Selection {
    pub fn shell_environment(&self) -> Result<String> {
        let activation = &self.0;
        let credentials = &activation.credentials;
        let mut script = Script::new();
        script.unset("AWS_SECURITY_TOKEN");
        script.unset("AWS_DEFAULT_PROFILE");
        script.export("AWS_PROFILE", &activation.profile_name);
        script.export("AWSESH_ACCOUNT_ID", &activation.account_id);
        script.export("AWSESH_ACCOUNT_NAME", &activation.account_name);
        script.export("AWSESH_ROLE_NAME", &activation.role_name);
        script.export("AWSESH_SESSION_NAME", &activation.session_name);
        script.export("AWS_REGION", &activation.region);
        script.export("AWS_DEFAULT_REGION", &activation.region);
        script.export("AWS_ACCESS_KEY_ID", &credentials.access_key_id);
        script.export("AWS_SECRET_ACCESS_KEY", &credentials.secret_access_key);
        script.export("AWS_SESSION_TOKEN", &credentials.session_token);
        script.export(
            "AWS_SESSION_EXPIRATION",
            &credentials
                .expiration
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        );
        Ok(script.finish())
    }
}

struct ActivationTarget {
    session_name: String,
    account_id: String,
    account_name: String,
    role_name: String,
    profile_name: String,
    region: String,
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
    Accounts,
    Roles {
        account_id: String,
        intent: RoleIntent,
    },
    Confirm(ActivationTarget),
    AccessSets(access_sets::View),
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
    snapshot: Snapshot,
    account_order: Vec<usize>,
    screen: Screen,
    overlay: Option<commands::Overlay>,
    eval: bool,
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
    time_format: TimeFormat,
    session_expirations: BTreeMap<String, DateTime<Utc>>,
    chrome: chrome::Chrome,
    dialog: dialog::Dialog,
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
            Screen::SessionForm(_) | Screen::ConfirmDelete(_) | Screen::Preferences(_) => return,
            Screen::Credentials(_) => {
                return credentials::render(self, &self.app.clone(), preferred);
            }
            Screen::Help(_) => {
                chrome::use_plain_layout(self);
                return self.render_help();
            }
            Screen::Confirm(_) => chrome::use_plain_layout(self),
        }
        let Screen::Confirm(selection) = &self.screen else {
            return;
        };
        self.title.set_text(format!(
            "{}?\nAccount: {} ({})\nRole: {}\nSession: {}  ·  Region: {}",
            if self.eval {
                "Activate for current shell"
            } else {
                "Activate credentials"
            },
            display(&selection.account_id),
            display(&selection.account_name),
            display(&selection.role_name),
            display(&selection.session_name),
            display(&selection.region),
        ));
        self.help.set_text(self.keybindings.help(&[
            ("nav_up", "Up"),
            ("nav_down", "Down"),
            ("select", "Confirm selection"),
            ("back", "Cancel"),
            ("command_list", "Commands"),
            ("help", "Shortcuts"),
            ("quit", "Quit"),
        ]));
        self.input.visible(false);
        self.visible = vec!["cancel".into(), "activate".into()];
        let index = preferred.and_then(|value| self.visible.iter().position(|row| row == value));
        self.list
            .visible(true)
            .options(["Cancel", "Activate credentials"])
            .select(index.unwrap_or(0));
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
            ("settings", "Account preferences"),
            ("session_add", "Add SSO session"),
            ("session_edit", "Edit SSO session"),
            ("session_delete", "Delete SSO session"),
            ("role_list", "Select a role"),
            ("browser_open", "Open AWS Console"),
            ("credentials", "View credentials"),
            ("access_sets", "View access sets"),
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
        if self.dialog.active() {
            self.dialog.status(&display(message));
            return;
        }
        self.status.set_text(display(message));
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

    fn edit_filter(&mut self, cx: &mut Cx<'_>, key: &KeyEvent, back: bool, select: bool) -> bool {
        if !back && !select {
            return false;
        }
        if key.kind == KeyEventKind::Press {
            if back && !self.input.value().is_empty() {
                self.input.set_value("");
                self.render(None);
            } else {
                self.finish_filter(cx);
            }
        }
        true
    }

    fn navigation_action(&self, key: &KeyEvent) -> Option<SelectAction> {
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

    fn handle_key(state: &Rc<RefCell<Self>>, cx: &mut Cx<'_>, key: &KeyEvent) -> bool {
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
                if key.kind == KeyEventKind::Press && picker.keybindings.matches("filter", key) {
                    picker.start_filter();
                    return true;
                }
            }
            if matches!(operation, Operation::Write) || key.kind != KeyEventKind::Press {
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
            if key.kind == KeyEventKind::Press {
                commands::toggle(&mut picker, cx);
            }
            return true;
        }
        if picker.overlay.is_some() {
            drop(picker);
            return commands::handle_key(state, cx, key);
        }
        if key.kind == KeyEventKind::Press
            && (matches!(picker.screen, Screen::Help(_)) && back
                || !picker.dialog.active()
                    && !picker.input.is_focused()
                    && picker.keybindings.matches("help", key))
        {
            picker.toggle_help();
            return true;
        }
        let screen_handler: Option<fn(&Rc<RefCell<Self>>, &mut Cx<'_>, &KeyEvent) -> bool> =
            match picker.screen {
                Screen::SessionForm(_) => Some(sessions::form_key),
                Screen::ConfirmDelete(_) => Some(sessions::delete_key),
                Screen::Roles { .. } => Some(account_view::role_key),
                Screen::AccessSets(_) => Some(access_sets::handle_key),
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
        if key.kind != KeyEventKind::Press {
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
                Screen::Confirm(_) | Screen::Roles { .. } => {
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
                | Screen::AccessSets(_)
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
            } else if picker.keybindings.matches("settings", key) {
                commands::open_settings(&mut picker, cx);
            } else if picker.keybindings.matches("access_sets", key) {
                drop(picker);
                access_sets::open(state, cx);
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
            } else if picker.keybindings.matches("credentials", key) {
                actions::remember_account_view(&mut picker);
                drop(picker);
                credentials::open(state, cx);
            } else if picker.keybindings.matches("settings", key) {
                drop(picker);
                preferences::open(state, cx);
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

    fn apply_appearance(&mut self, app: &App, (theme, secondary): (Theme, Color)) {
        app.set_theme(theme);
        self.secondary = secondary;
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

pub fn pick(workflow: Workflow, session: Option<&str>, eval: bool) -> Result<Option<Selection>> {
    let settings = Settings::load();
    let snapshot = workflow.snapshot(None, false)?;
    if let Some(name) = session
        && !snapshot.sessions.iter().any(|session| session.name == name)
    {
        bail!("SSO session {name:?} not found; see 'sesh sessions'");
    }

    let mut options = settings.apply_appearance(AppOptions {
        tab_focus: false,
        focus_on_click: false,
        copy_on_select: false,
        exit_on_ctrl_c: false,
        capture_stderr: true,
        ..AppOptions::default()
    });
    options.host.terminal.mouse = opentui::native::MouseTracking::Motion;
    let app = App::new(options)?;
    let (theme, secondary) = settings.appearance(&app);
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

    let picker = Rc::new(RefCell::new(Picker {
        app: app.clone(),
        workflow,
        account_order: account_view::account_order(&snapshot),
        snapshot,
        screen: Screen::Sessions,
        overlay: None,
        eval,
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
        time_format,
        session_expirations: BTreeMap::new(),
        chrome,
        dialog,
        title,
        input: input.clone(),
        list,
        status,
        help,
        visible: Vec::new(),
    }));
    dialog::Dialog::bind(&picker, &app);
    pointer::bind(&picker, &app);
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
            let handled = prefix || Picker::handle_key(&picker, cx, key);
            let leader = picker.borrow_mut().keybindings.end();
            if handled || leader {
                cx.stop_propagation();
                cx.prevent_default();
            }
        }
    });
    if let Some(name) = session {
        actions::select_session(&picker, &app, name.to_owned());
    }
    let result = app.run();
    let mut picker = picker.borrow_mut();
    picker.cancel_pending();
    result?;
    Ok(picker.selection.take())
}
