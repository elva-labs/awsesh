#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod access_sets;
mod launch_trace;
mod platform;
mod projects;
mod sdk;
mod select;
mod theme;
mod ui;
mod update;
mod updater_install;
mod updater_release;
mod window_state;

use rune::{App, AppSpec, Key, KeyEvent, TextEdit, Tx, Waker, WindowEvent, WindowGeometry};
use rune_kit::{ComboboxState, ShortcutRecorderState};
use sdk::{Account, Credential, Snapshot};
use serde_json::{Value, json};
use std::cell::{Ref, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Screen {
    Accounts,
    Credentials,
    AccessSets,
    Projects,
    Settings,
}

#[derive(Clone)]
enum Command {
    Session(String),
    Inspect,
    SetCredentials,
    Accounts,
    Credentials,
    AccessSets,
    SelectAccessSet(String),
    NewAccessSet,
    EditAccessSet(String),
    DeleteAccessSet(String),
    EditAccessProfile(Option<String>),
    RemoveAccessProfile(String),
    AssumeAccessSet(String),
    Projects,
    SelectProject(String),
    NewProject,
    ChooseProjectFolder,
    EditProjectTarget(Option<String>),
    RemoveProjectTarget(String),
    TrustProject(Option<String>),
    RevokeProject(Option<String>),
    Settings,
    Refresh,
    LoadRoles,
    RefreshRoles,
    SelectRole(String),
    GenerateProfile,
    PreferRole,
    Console,
    Portal,
    NewSession,
    EditSession,
    DeleteSession,
    SignOut,
    RenewCredential,
    RemoveCredential,
    ClearCredential(String),
    ClearAllCredentials,
    RemoveSelectedCredentials,
    Palette,
    Appearance(String),
    Theme(String),
    OpenThemeDirectory,
    CheckForUpdates,
    InstallUpdate,
    Translucency(f32),
    ToggleSidebar,
    SidebarWidth(f32),
    AccessSetListWidth(f32),
    InspectorWidth(f32),
    UseWslWorkspace(bool),
    ClearShortcut(&'static str),
    ResetShortcuts,
    Confirm,
    Cancel,
    Login,
    OpenLogin,
    CopyLoginLink,
    CopyAccount,
    CopyText(String),
    CopyProfile,
    CopyName,
    TogglePin,
    Pin(bool),
    ClearSelection,
    NewGroup,
    SetGroup(Option<String>),
    ToggleGroup(String),
    RenameGroup(String),
    RemoveGroup(String),
    SessionAction(String, Box<Command>),
    ItemAction(usize, Box<Command>),
    AccountAction(String, Box<Command>),
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Heading {
        group: Option<String>,
        count: usize,
        collapsed: bool,
    },
    Account(usize),
}

fn sections(
    accounts: &[Account],
    matches: Vec<usize>,
    collapsed: &[String],
    searching: bool,
) -> Vec<Entry> {
    if !accounts
        .iter()
        .any(|account| account.pinned || account.group.is_some())
    {
        return matches.into_iter().map(Entry::Account).collect();
    }
    let mut groups: Vec<(Option<String>, Vec<usize>)> = vec![];
    for index in matches {
        let account = &accounts[index];
        let key = (!account.pinned).then(|| account.group.clone().unwrap_or_default());
        match groups.iter_mut().find(|(group, _)| *group == key) {
            Some((_, members)) => members.push(index),
            None => groups.push((key, vec![index])),
        }
    }
    groups.sort_by_key(|(group, _)| match group.as_deref() {
        None => (0, String::new(), String::new()),
        Some("") => (2, String::new(), String::new()),
        Some(group) => (1, group.to_lowercase(), group.to_owned()),
    });
    groups
        .into_iter()
        .flat_map(|(group, members)| {
            let collapsed = !searching
                && group
                    .as_ref()
                    .is_some_and(|group| collapsed.contains(group));
            let heading = Entry::Heading {
                count: members.len(),
                group,
                collapsed,
            };
            std::iter::once(heading).chain(
                if collapsed { vec![] } else { members }
                    .into_iter()
                    .map(Entry::Account),
            )
        })
        .collect()
}

fn shared_group(accounts: &[&Account]) -> Option<Option<String>> {
    let (first, rest) = accounts.split_first()?;
    rest.iter()
        .all(|account| account.group == first.group)
        .then(|| first.group.clone())
}

fn sso_start_url(value: &str) -> String {
    let value = value.trim();
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return format!("https://{value}.awsapps.com/start");
    }
    value.to_owned()
}

struct Form {
    id: u64,
    title: String,
    description: String,
    fields: Vec<(String, TextEdit)>,
    operation: &'static str,
    args: Value,
    submission: Option<u64>,
    destructive: bool,
}

impl Form {
    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, edit)| edit.text.as_str())
    }
}

struct Login {
    name: String,
    url: String,
    code: String,
    link_copied: bool,
}

#[derive(Clone)]
struct Request {
    id: u64,
    operation: &'static str,
    args: Value,
    form: Option<u64>,
}

struct Response {
    request: Request,
    result: Result<Value, String>,
}

enum SdkMessage {
    Response(Response),
    AccountRefresh(sdk::RefreshEvent),
    Update(update::Event),
}

struct AccountRefresh {
    name: String,
    manual: bool,
}

struct PendingPreference {
    args: Value,
    due: f64,
}

enum StartupSessionSync {
    Refresh {
        name: String,
        persist_last_session: bool,
    },
    Uncached(String),
}

#[derive(Clone)]
struct ContextMenu {
    point: rune::PointerPress,
    anchor: Option<&'static str>,
    items: Vec<(String, Command)>,
}

struct AccountDrag {
    ids: Vec<String>,
    label: String,
    rect: [f32; 4],
    pointer: [f32; 2],
    target: Option<Option<String>>,
    active: bool,
    marked: BTreeSet<String>,
    selected: Option<String>,
    origin: [f32; 2],
}

#[derive(Default)]
struct DataIndex {
    account_search: Vec<String>,
    credential_search: Vec<String>,
    credential_expirations: Vec<Option<i64>>,
    preferred_credentials: HashMap<String, usize>,
    has_session_credentials: bool,
    default_credential_label: String,
    groups: Vec<String>,
}

pub(crate) struct AccountSection {
    pub(crate) group: Option<String>,
    pub(crate) heading: Option<(usize, bool)>,
    pub(crate) accounts: Rc<Vec<(usize, usize)>>,
}

struct ListProjection {
    valid: bool,
    version: u64,
    screen: Screen,
    query: String,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    sections: Vec<AccountSection>,
    account_positions: HashMap<String, usize>,
}

impl Default for ListProjection {
    fn default() -> Self {
        Self {
            valid: false,
            version: 0,
            screen: Screen::Accounts,
            query: String::new(),
            entries: vec![],
            visible: vec![],
            sections: vec![],
            account_positions: HashMap::new(),
        }
    }
}

struct CommandCatalogEntry {
    label: String,
    label_lower: String,
    command: Command,
}

#[derive(Default)]
struct CommandProjection {
    valid: bool,
    catalog_fingerprint: u64,
    query: String,
    catalog: Vec<CommandCatalogEntry>,
    filtered: Vec<(String, Command)>,
}

struct Sesh {
    data: Snapshot,
    index: DataIndex,
    list: RefCell<ListProjection>,
    command_cache: RefCell<CommandProjection>,
    theme_cache: RefCell<Option<theme::CachedTheme>>,
    initialized: bool,
    screen: Screen,
    access_sets: access_sets::AccessSets,
    projects: projects::Projects,
    appearance: theme::Appearance,
    selected: Option<usize>,
    marked: BTreeSet<String>,
    marked_credentials: BTreeSet<String>,
    account: Option<Account>,
    previous_account_id: Option<String>,
    account_views: BTreeMap<String, sdk::AccountView>,
    session_navigation: Option<u64>,
    access_set_navigation: bool,
    search: TextEdit,
    region: TextEdit,
    profile: TextEdit,
    inactive_edit: TextEdit,
    role: Option<String>,
    roles: ComboboxState,
    themes: ComboboxState,
    groups: ComboboxState,
    palette: bool,
    command_search: TextEdit,
    command_selected: usize,
    form: Option<Form>,
    login: Option<Login>,
    context_menu: Option<ContextMenu>,
    bulk_copy_notice: Option<(String, f64)>,
    dragging: Option<AccountDrag>,
    suppress_account_press: bool,
    section_bounds: BTreeMap<String, [f32; 4]>,
    pending: Option<(String, String, Command)>,
    message: String,
    error: bool,
    active: Option<Request>,
    requests: VecDeque<Request>,
    waker: Option<Waker>,
    sender: Option<Sender<Request>>,
    receiver: Option<Receiver<SdkMessage>>,
    appearance_loaded: bool,
    startup_session_sync: Option<StartupSessionSync>,
    account_refreshes: BTreeMap<u64, AccountRefresh>,
    sequence: u64,
    preferences: BTreeMap<&'static str, PendingPreference>,
    appearance_pending: BTreeMap<String, Value>,
    appearance_due: Option<f64>,
    recorders: BTreeMap<&'static str, ShortcutRecorderState>,
    wsl_available: bool,
    wsl_enabled: bool,
    updates: update::Updates,
    clock: f64,
    refresh_due: f64,
    deferred_refresh_pending: bool,
    window_focused: bool,
    window: Option<rune::WindowHandle>,
    application: Option<rune::AppHandle<Sesh>>,
    geometry_dirty: bool,
    geometry_save_due: Option<f64>,
    initial_width: f32,
    preview: bool,
}

impl Default for Sesh {
    fn default() -> Self {
        Self {
            data: Snapshot::default(),
            index: DataIndex::default(),
            list: RefCell::new(ListProjection::default()),
            command_cache: RefCell::new(CommandProjection::default()),
            theme_cache: RefCell::new(None),
            initialized: false,
            screen: Screen::Accounts,
            access_sets: access_sets::AccessSets::default(),
            projects: projects::Projects::default(),
            appearance: theme::Appearance::default(),
            selected: None,
            marked: BTreeSet::new(),
            marked_credentials: BTreeSet::new(),
            account: None,
            previous_account_id: None,
            account_views: BTreeMap::new(),
            session_navigation: None,
            access_set_navigation: false,
            search: TextEdit::new(""),
            region: TextEdit::new(""),
            profile: TextEdit::new(""),
            inactive_edit: TextEdit::new(""),
            role: None,
            roles: ComboboxState::default(),
            themes: ComboboxState::default(),
            groups: ComboboxState::default(),
            palette: false,
            command_search: TextEdit::new(""),
            command_selected: 0,
            form: None,
            login: None,
            context_menu: None,
            bulk_copy_notice: None,
            dragging: None,
            suppress_account_press: false,
            section_bounds: BTreeMap::new(),
            pending: None,
            message: String::new(),
            error: false,
            active: None,
            requests: VecDeque::new(),
            waker: None,
            sender: None,
            receiver: None,
            appearance_loaded: false,
            startup_session_sync: None,
            account_refreshes: BTreeMap::new(),
            sequence: 0,
            preferences: BTreeMap::new(),
            appearance_pending: BTreeMap::new(),
            appearance_due: None,
            recorders: platform::shortcuts()
                .into_iter()
                .map(|definition| {
                    let shortcut = platform::normalize_shortcut(definition.default);
                    (
                        definition.id,
                        ShortcutRecorderState::new(shortcut.parse().ok()),
                    )
                })
                .collect(),
            wsl_available: false,
            wsl_enabled: false,
            updates: update::Updates::default(),
            clock: 0.,
            refresh_due: 30.,
            deferred_refresh_pending: false,
            window_focused: true,
            window: None,
            application: None,
            geometry_dirty: false,
            geometry_save_due: None,
            initial_width: 1200.,
            preview: false,
        }
    }
}

impl Sesh {
    fn next_id(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn authenticated(&self) -> bool {
        self.data
            .session
            .as_deref()
            .is_some_and(|name| self.session_authenticated(name))
    }

    fn session_authenticated(&self, name: &str) -> bool {
        self.data
            .sessions
            .iter()
            .any(|session| session.name == name && session.authenticated)
    }

    fn busy(&self) -> bool {
        self.active.is_some() || !self.requests.is_empty()
    }

    fn account_list_known(&self) -> bool {
        self.data
            .accounts_cached
            .unwrap_or(!self.data.accounts.is_empty())
    }

    fn roles_loading(&self, account_id: &str) -> bool {
        self.active.iter().chain(&self.requests).any(|request| {
            request.operation == "loadRoles"
                && request.args["name"].as_str() == self.data.session.as_deref()
                && request.args["accountId"].as_str() == Some(account_id)
        })
    }

    fn modal(&self) -> bool {
        self.form.is_some()
            || self.login.is_some()
            || self.palette
            || self
                .recorders
                .values()
                .any(ShortcutRecorderState::is_recording)
    }

    fn request(&mut self, operation: &'static str, args: Value) {
        self.request_for_form(operation, args, None);
    }

    fn refresh_accounts(&mut self, name: String, manual: bool) {
        if self.account_refreshes.iter().any(|(&id, refresh)| {
            refresh.name == name && (!manual || self.session_navigation == Some(id))
        }) {
            return;
        }
        if manual {
            self.error = false;
            self.message.clear();
        }
        let id = self.next_id();
        let Some(sender) = &self.sender else { return };
        let request = Request {
            id,
            operation: "revalidateAccounts",
            args: json!({"name": name}),
            form: None,
        };
        if sender.send(request).is_ok() {
            self.account_refreshes
                .retain(|_, refresh| refresh.name != name);
            self.account_refreshes
                .insert(id, AccountRefresh { name, manual });
        } else if manual {
            self.error = true;
            self.message = "SDK worker stopped. Restart Sesh.".into();
        }
    }

    fn quit(&self, tx: &mut Tx) {
        if !self.preview
            && let Some(window) = &self.window
        {
            window_state::save(window);
        }
        tx.quit();
    }

    fn account_refresh_event(&mut self, event: sdk::RefreshEvent) {
        let sdk::RefreshEvent(id, result) = event;
        let Some(AccountRefresh { name, manual }) = self.account_refreshes.remove(&id) else {
            return;
        };
        if self.session_navigation == Some(id) {
            self.session_navigation = None;
            match result {
                Ok(_) => self.request_session_navigation(name, false),
                Err(error) => {
                    self.error = true;
                    self.message = error.to_string();
                }
            }
            return;
        }
        if self.data.session.as_ref() != Some(&name)
            || self
                .active
                .iter()
                .chain(&self.requests)
                .any(|request| request.operation == "setUseWslWorkspace")
        {
            return;
        }
        match result {
            Ok(_) => self.request("snapshot", json!({"name": name, "accountRefresh": true})),
            Err(error) if manual || self.data.accounts.is_empty() => {
                self.error = true;
                self.message = error.to_string();
            }
            Err(_) => {}
        }
    }

    fn request_for_form(&mut self, operation: &'static str, args: Value, form: Option<u64>) -> u64 {
        if form.is_none()
            && matches!(
                operation,
                "snapshot"
                    | "desktopStartup"
                    | "selectSession"
                    | "loadRoles"
                    | "listAccessSets"
                    | "listProjects"
            )
            && let Some(request) = self
                .requests
                .iter()
                .rev()
                .chain(self.active.iter())
                .find(|request| request.operation == operation && request.args == args)
        {
            return request.id;
        }
        let id = self.next_id();
        self.requests.push_back(Request {
            id,
            operation,
            args,
            form,
        });
        self.start_request();
        id
    }

    fn ensure_workers(&mut self) {
        if self.preview || self.sender.is_some() {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (sender, requests) = mpsc::channel::<Request>();
        let (responses, receiver) = mpsc::channel();
        self.sender = Some(sender);
        self.receiver = Some(receiver);
        let reply = move |message| {
            let sent = responses.send(message).is_ok();
            if sent {
                waker();
            }
            sent
        };
        let update_reply = reply.clone();
        self.updates.sender = Some(update::start_worker(move |event| {
            update_reply(SdkMessage::Update(event))
        }));
        std::thread::Builder::new()
            .name("sesh-sdk-worker".into())
            .spawn(move || {
                let worker = sdk::DesktopService::new().and_then(|service| {
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(1)
                        .enable_all()
                        .build()?;
                    Ok((service, runtime))
                });
                while let Ok(request) = requests.recv() {
                    let refreshing = request.operation == "revalidateAccounts";
                    let result = match &worker {
                        Ok((service, runtime)) if refreshing => {
                            let workspace = runtime.block_on(service.uses_wsl_workspace());
                            let service = service.clone();
                            let reply = reply.clone();
                            runtime.spawn(async move {
                                let result = match workspace {
                                    Ok(use_wsl) => {
                                        service
                                            .revalidate_accounts(request.id, request.args, use_wsl)
                                            .await
                                    }
                                    Err(error) => Err(error),
                                };
                                reply(SdkMessage::AccountRefresh(sdk::RefreshEvent(
                                    request.id, result,
                                )));
                            });
                            continue;
                        }
                        Ok((service, runtime)) => runtime
                            .block_on(service.request(request.operation, request.args.clone())),
                        Err(error) => Err(anyhow::anyhow!("{error}")),
                    };
                    let message = if refreshing {
                        SdkMessage::AccountRefresh(sdk::RefreshEvent(request.id, result))
                    } else {
                        SdkMessage::Response(Response {
                            request,
                            result: result.map_err(|error| error.to_string()),
                        })
                    };
                    if !reply(message) {
                        break;
                    }
                }
                if let Ok((service, runtime)) = worker {
                    runtime.block_on(service.close());
                }
            })
            .ok();
    }

    fn apply_preloaded(&mut self, preloaded: sdk::PreloadedStartup) {
        if let Some(Ok(mut appearance)) = preloaded.appearance {
            match platform::validate_shortcuts(&appearance.shortcuts) {
                Ok(shortcuts) => appearance.shortcuts = shortcuts,
                Err(error) => {
                    self.error = true;
                    self.message = format!("Cannot apply shortcuts: {error}");
                    appearance.shortcuts.clear();
                }
            }
            if !appearance.warnings.is_empty() {
                self.error = true;
                self.message = appearance.warnings.join(" · ");
            }
            let shortcuts_changed = appearance.shortcuts != self.appearance.shortcuts;
            self.appearance = appearance;
            if shortcuts_changed {
                self.sync_recorders();
            }
            self.appearance_loaded = true;
            launch_trace::mark("sesh.appearance.ready");
        }
        if let Some(Ok(mut data)) = preloaded.snapshot {
            self.account_views = std::mem::take(&mut data.account_views);
            self.access_sets.sets = data.access_sets.take();
            self.access_sets.load_error = data.access_sets_error.take();
            self.data = data;
            self.initialized = true;
            if self.screen == Screen::Accounts
                && let Some(name) = self.default_session()
            {
                let persist_last_session = self.data.last_session.as_deref() != Some(name.as_str());
                if let Some(view) = self.account_views.remove(&name) {
                    self.data.session = Some(name.clone());
                    self.data.accounts = view.accounts;
                    self.data.accounts_cached = view.cached;
                    self.data.collapsed_groups = view.collapsed_groups;
                    self.data.last_account = view.last_account;
                    self.rebuild_index();
                    self.inspect_initial_account();
                    self.startup_session_sync = Some(StartupSessionSync::Refresh {
                        name,
                        persist_last_session,
                    });
                } else {
                    self.rebuild_index();
                    self.startup_session_sync = Some(StartupSessionSync::Uncached(name));
                }
            } else {
                self.rebuild_index();
            }
            launch_trace::mark("sesh.startup.ready");
        }
    }

    fn start_deferred_background_work(&mut self, tx: &mut Tx) -> bool {
        if self.preview {
            return false;
        }
        self.ensure_workers();
        let Some(sync) = self.startup_session_sync.take() else {
            return false;
        };
        match sync {
            StartupSessionSync::Refresh {
                name,
                persist_last_session,
            } => {
                if self.data.session.as_deref() == Some(name.as_str()) {
                    if persist_last_session {
                        self.request("selectSession", json!({"name": name, "cachedOnly": true}));
                    } else if self.authenticated() {
                        self.refresh_accounts(name, false);
                    }
                }
                false
            }
            StartupSessionSync::Uncached(name) => {
                if self.screen == Screen::Accounts && self.data.session.is_none() {
                    self.open_session(name, tx);
                    return true;
                }
                false
            }
        }
    }

    fn start_request(&mut self) {
        if self.active.is_some() {
            return;
        }
        if self.sender.is_none() {
            self.ensure_workers();
        }
        let Some(sender) = &self.sender else { return };
        let request = loop {
            let Some(request) = self.requests.pop_front() else {
                return;
            };
            if !access_sets::is_choice_request(request.operation)
                || self.current_access_request(&request)
            {
                break request;
            }
        };
        if sender.send(request.clone()).is_err() {
            if access_sets::is_choice_request(request.operation) {
                self.access_sets.member.fail_load(
                    request.operation,
                    "SDK worker stopped. Restart Sesh.".into(),
                );
                self.start_request();
                return;
            }
            self.error = true;
            self.message = "SDK worker stopped. Restart Sesh.".into();
            return;
        }
        if !access_sets::is_choice_request(request.operation)
            && !matches!(
                request.operation,
                "snapshot"
                    | "desktopStartup"
                    | "selectSession"
                    | "loadRoles"
                    | "getAppearance"
                    | "wslStatus"
                    | "pollLogin"
                    | "listAccessSets"
                    | "listProjects"
            )
        {
            self.error = false;
            self.message = match request.operation {
                "assumeRole" => "Setting credentials…",
                "renewCredential" => "Renewing credentials…",
                "assumeAccessSet" => "Assuming access set…",
                _ => "Saving…",
            }
            .into();
        }
        self.active = Some(request);
    }

    fn receive(&mut self, response: Response, tx: &mut Tx) {
        self.active = None;
        if access_sets::is_choice_request(response.request.operation) {
            self.receive_access_choices(response);
            self.start_request();
            return;
        }
        let request = response.request;
        let submitted = self.form.as_ref().is_some_and(|form| {
            Some(form.id) == request.form && form.submission == Some(request.id)
        });
        let value = match response.result {
            Ok(value) => value,
            Err(error) => {
                if request.args["navigation"] == true && self.session_navigation != Some(request.id)
                {
                    self.start_request();
                    return;
                }
                if self.session_navigation == Some(request.id) {
                    self.session_navigation = None;
                }
                if request.operation == "listAccessSets" {
                    self.access_sets.load_error = Some(error);
                    self.finish_access_set_navigation(tx);
                    self.start_request();
                    return;
                }
                if request.operation == "listProjects" {
                    self.projects.load_error = Some(error);
                    self.start_request();
                    return;
                }
                if let Some(id) = request.form {
                    self.requests.retain(|pending| pending.form != Some(id));
                }
                if let Some(form) = &mut self.form
                    && Some(form.id) == request.form
                {
                    form.submission = None;
                }
                if matches!(request.operation, "startLogin" | "pollLogin")
                    && self.login.as_ref().is_some_and(|login| {
                        Some(login.name.as_str()) == request.args["name"].as_str()
                    })
                {
                    self.login = None;
                }
                self.pending = None;
                self.error = true;
                self.message = error;
                if request.operation == "setAppearance" {
                    self.request("getAppearance", json!({}));
                }
                self.start_request();
                return;
            }
        };
        if !matches!(
            request.operation,
            "snapshot"
                | "desktopStartup"
                | "getAppearance"
                | "wslStatus"
                | "pollLogin"
                | "listAccessSets"
                | "listProjects"
        ) {
            self.error = false;
            self.message.clear();
        }
        if request.operation == "clearCredential"
            && let Some(form) = &mut self.form
            && Some(form.id) == request.form
            && let Some(credentials) = form.args["credentials"].as_array_mut()
        {
            credentials.retain(|credential| *credential != request.args);
        }
        match request.operation {
            "listAccessSets" => {
                match serde_json::from_value::<Vec<sdk::AccessSet>>(value) {
                    Ok(sets) => {
                        self.access_sets.sets = Some(sets);
                        self.access_sets.load_error = None;
                        if self.access_sets.selected().is_none() {
                            self.access_sets.selected = None;
                            self.access_sets.profile_search.clear();
                        }
                    }
                    Err(error) => {
                        self.access_sets.load_error = Some(format!("Invalid access sets: {error}"));
                    }
                }
                self.finish_access_set_navigation(tx);
            }
            "saveAccessSet" => match serde_json::from_value::<sdk::AccessSet>(value) {
                Ok(set) => {
                    let previous = request.args["originalName"].as_str();
                    if previous != Some(set.name.as_str()) {
                        self.access_sets.search.clear();
                    }
                    if previous.is_none() || previous != self.access_sets.selected.as_deref() {
                        self.access_sets.profile_search.clear();
                        tx.scroll_to_instant("access-profile-scroll", 0., 0.);
                    }
                    self.access_sets.selected = Some(set.name.clone());
                    let sets = self.access_sets.sets.get_or_insert_with(Vec::new);
                    sets.retain(|item| {
                        Some(item.name.as_str()) != previous && item.name != set.name
                    });
                    sets.push(set);
                    sets.sort_unstable_by(|first, second| first.name.cmp(&second.name));
                    self.message = "Access set saved".into();
                }
                Err(error) => {
                    self.error = true;
                    self.message = format!("Invalid access set: {error}");
                    self.request("listAccessSets", json!({}));
                }
            },
            "removeAccessSet" => {
                let name = request.args["name"].as_str();
                if let Some(sets) = &mut self.access_sets.sets {
                    sets.retain(|set| Some(set.name.as_str()) != name);
                }
                if self.access_sets.selected.as_deref() == name {
                    self.access_sets.selected = None;
                    self.access_sets.profile_search.clear();
                }
                self.message = "Access set deleted".into();
            }
            "assumeAccessSet" => {
                self.apply_snapshot(value, &request, tx);
                if !self.error {
                    self.message = "Access set credentials set".into();
                    if self.screen == Screen::AccessSets {
                        self.request("listAccessSets", json!({}));
                    }
                }
            }
            "listProjects" => {
                match serde_json::from_value::<Vec<sdk::TrustedProject>>(value) {
                    Ok(projects) => {
                        self.projects.list = Some(projects);
                        self.projects.load_error = None;
                        if let Some(draft) = &self.projects.draft
                            && self.projects.list.as_ref().is_some_and(|list| {
                                list.iter().any(|p| p.directory == draft.directory)
                            })
                        {
                            self.projects.draft = None;
                        }
                        if self.projects.selected().is_none() {
                            self.projects.selected = self
                                .projects
                                .visible()
                                .first()
                                .map(|project| projects::project_key(project).to_owned());
                        }
                    }
                    Err(error) => {
                        self.projects.load_error = Some(format!("Invalid projects: {error}"));
                    }
                }
            }
            "inspectProject" => {
                let raw = request.args["path"].as_str().unwrap_or("");
                self.receive_inspect_project(raw, value);
            }
            "saveProject" => {
                let saved = serde_json::from_value::<sdk::TrustedProject>(value["project"].clone());
                let list =
                    serde_json::from_value::<Vec<sdk::TrustedProject>>(value["projects"].clone());
                match (saved, list) {
                    (Ok(project), Ok(projects)) => {
                        self.projects.selected = Some(projects::project_key(&project).to_owned());
                        self.projects.list = Some(projects);
                        self.projects.draft = None;
                        self.projects.load_error = None;
                        self.message = "Saved awsesh.toml and approved trust".into();
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        self.error = true;
                        self.message = format!("Invalid project save response: {error}");
                        self.request("listProjects", json!({}));
                    }
                }
            }
            "trustProject" | "revokeProject" => {
                match serde_json::from_value::<Vec<sdk::TrustedProject>>(value) {
                    Ok(projects) => {
                        self.projects.list = Some(projects);
                        self.projects.load_error = None;
                        if let Some(draft) = &self.projects.draft
                            && self.projects.list.as_ref().is_some_and(|list| {
                                list.iter().any(|p| p.directory == draft.directory)
                            })
                        {
                            self.projects.draft = None;
                        }
                        if self.projects.selected().is_none() {
                            self.projects.selected = self
                                .projects
                                .visible()
                                .first()
                                .map(|project| projects::project_key(project).to_owned());
                        }
                        self.message = if request.operation == "trustProject" {
                            "Project trust approved".into()
                        } else {
                            "Project trust revoked".into()
                        };
                    }
                    Err(error) => {
                        self.error = true;
                        self.message = format!("Invalid projects response: {error}");
                        self.request("listProjects", json!({}));
                    }
                }
            }
            "getAppearance" | "setAppearance" => {
                match serde_json::from_value::<theme::Appearance>(value) {
                    Ok(mut appearance) => {
                        let mut pending = self.appearance_pending.clone();
                        for request in &self.requests {
                            if request.operation == "setAppearance"
                                && let Some(values) = request.args.as_object()
                            {
                                pending.extend(
                                    values
                                        .iter()
                                        .map(|(key, value)| (key.clone(), value.clone())),
                                );
                            }
                        }
                        if pending.contains_key("sidebarVisible") {
                            appearance.sidebar_visible = self.appearance.sidebar_visible;
                        }
                        if pending.contains_key("sidebarWidth") {
                            appearance.sidebar_width = self.appearance.sidebar_width;
                        }
                        if pending.contains_key("accessSetListWidth") {
                            appearance.access_set_list_width =
                                self.appearance.access_set_list_width;
                        }
                        if pending.contains_key("inspectorWidth") {
                            appearance.inspector_width = self.appearance.inspector_width;
                        }
                        if pending.contains_key("translucency") {
                            appearance.translucency = self.appearance.translucency;
                        }
                        if pending.contains_key("shortcuts") {
                            appearance.shortcuts = self.appearance.shortcuts.clone();
                        }
                        match platform::validate_shortcuts(&appearance.shortcuts) {
                            Ok(shortcuts) => appearance.shortcuts = shortcuts,
                            Err(error) => {
                                self.error = true;
                                self.message = format!("Cannot apply shortcuts: {error}");
                                appearance.shortcuts.clear();
                            }
                        }
                        if !appearance.warnings.is_empty() {
                            self.error = true;
                            self.message = appearance.warnings.join(" · ");
                        }
                        let shortcuts_changed = appearance.shortcuts != self.appearance.shortcuts;
                        self.appearance = appearance;
                        if shortcuts_changed {
                            self.sync_recorders();
                        }
                        launch_trace::mark("sesh.appearance.ready");
                    }
                    Err(error) => {
                        self.error = true;
                        self.message = format!("Invalid appearance: {error}");
                    }
                }
            }
            "consoleUrl" => {
                if let Some(url) = value.as_str() {
                    self.open_url(url, tx);
                }
            }
            "openThemeDirectory" => {
                if let Some(path) = value.as_str()
                    && let Err(error) = platform::reveal_directory(path)
                {
                    self.error = true;
                    self.message = error.to_string();
                }
            }
            "wslStatus" | "setUseWslWorkspace" => {
                if let Some(available) = value["available"].as_bool() {
                    self.wsl_available = available;
                }
                if let Some(enabled) = value["enabled"].as_bool() {
                    self.wsl_enabled = enabled;
                }
                if request.operation == "setUseWslWorkspace" {
                    self.account_refreshes.clear();
                    self.data = Snapshot::default();
                    self.access_sets = access_sets::AccessSets::default();
                    self.projects = projects::Projects::default();
                    self.initialized = false;
                    self.reset_search(tx);
                    self.account = None;
                    self.previous_account_id = None;
                    self.account_views.clear();
                    self.session_navigation = None;
                    self.access_set_navigation = false;
                    self.request("desktopStartup", json!({}));
                }
            }
            "startLogin" => {
                if let Some(login) = &mut self.login
                    && Some(login.name.as_str()) == request.args["name"].as_str()
                {
                    if let (Some(url), Some(code)) = (value["url"].as_str(), value["code"].as_str())
                    {
                        login.url = url.to_owned();
                        login.code = code.to_owned();
                        let (name, url) = (login.name.clone(), login.url.clone());
                        if !url.is_empty() {
                            self.open_url(&url, tx);
                        }
                        self.request("pollLogin", json!({"name": name}));
                    } else {
                        let name = login.name.clone();
                        self.login = None;
                        self.request("cancelLogin", json!({"name": name}));
                    }
                }
            }
            "pollLogin" => {
                if let Some(login) = &self.login
                    && Some(login.name.as_str()) == request.args["name"].as_str()
                {
                    let name = login.name.clone();
                    if value["complete"].as_bool() == Some(true) {
                        self.login = None;
                        self.account_refreshes
                            .retain(|_, refresh| refresh.name != name);
                        self.account_views.remove(&name);
                        self.request_session_navigation(name, true);
                    } else {
                        self.request("pollLogin", json!({"name": name}));
                    }
                }
            }
            _ => {
                if value.get("sessions").is_some() {
                    self.apply_snapshot(value, &request, tx);
                }
            }
        }
        if submitted && request.operation != "startLogin" {
            let created = self.form.as_ref().and_then(|form| {
                form.fields
                    .iter()
                    .find(|(key, _)| key == "name")
                    .map(|(_, edit)| edit.text.to_owned())
            });
            self.form = None;
            self.access_sets.member = Default::default();
            if self.screen == Screen::AccessSets {
                self.focus_access_sets(tx);
            } else {
                tx.focus("account-list", false);
            }
            if request.operation == "saveSession" {
                if let Some(name) = created {
                    self.open_session(name, tx);
                }
            } else if request.operation == "removeSession"
                && request.args["name"].as_str() == self.data.session.as_deref()
            {
                self.account = None;
                self.previous_account_id = None;
                self.data.session = None;
                self.data.accounts.clear();
                self.data.accounts_cached = None;
                self.data.collapsed_groups.clear();
                self.data.last_account = None;
                self.reset_search(tx);
                self.rebuild_index();
                if let Some(name) = self
                    .data
                    .sessions
                    .first()
                    .map(|session| session.name.clone())
                {
                    self.open_session(name, tx);
                }
            }
        }
        if request.operation == "assumeRole" {
            self.message = "Credentials set".into();
        }
        if request.operation == "renewCredential" {
            self.message = "Credentials renewed".into();
        }
        if request.operation == "signOut" {
            self.account_refreshes
                .retain(|_, refresh| Some(refresh.name.as_str()) != request.args["name"].as_str());
        }
        if matches!(
            request.operation,
            "clearCredential" | "clearAllCredentials" | "signOut"
        ) {
            self.message = "Local credentials removed".into();
        }
        self.start_request();
    }

    fn apply_snapshot(&mut self, value: Value, request: &Request, tx: &mut Tx) {
        let selected_credential = self.credential().map(Self::credential_key);
        let mut data = match serde_json::from_value::<Snapshot>(value) {
            Ok(data) => data,
            Err(error) => {
                if self.session_navigation == Some(request.id) {
                    self.session_navigation = None;
                }
                self.error = true;
                self.message = format!("Invalid SDK state: {error}");
                return;
            }
        };
        self.account_views.retain(|name, _| {
            let previous = self
                .data
                .sessions
                .iter()
                .find(|session| &session.name == name);
            previous.is_some()
                && previous == data.sessions.iter().find(|session| &session.name == name)
        });
        self.account_views.append(&mut data.account_views);
        if request.operation == "desktopStartup" {
            self.access_sets.sets = data.access_sets.take();
            self.access_sets.load_error = data.access_sets_error.take();
            self.finish_access_set_navigation(tx);
        }
        if request.args["navigation"] == true && self.session_navigation == Some(request.id) {
            self.session_navigation = None;
            if let Some(name) = data.session.clone() {
                self.activate_session(name, tx);
            }
        } else if let Some(name) = &data.session
            && self.data.session.as_ref() != Some(name)
            && let Some(view) = self.account_views.get_mut(name)
        {
            view.accounts = std::mem::take(&mut data.accounts);
            view.cached = data.accounts_cached;
            view.collapsed_groups = std::mem::take(&mut data.collapsed_groups);
            if view.last_account.is_none() {
                view.last_account = data.last_account.take();
            }
        }
        let current = data.session == self.data.session;
        if !self.initialized || current {
            let collapsed = self
                .requests
                .iter()
                .any(|r| {
                    r.operation == "collapseAccountGroup"
                        && r.args["name"].as_str() == data.session.as_deref()
                })
                .then(|| self.data.collapsed_groups.clone());
            self.data = data;
            if let Some(collapsed) = collapsed {
                self.data.collapsed_groups = collapsed;
            }
        } else {
            self.data.sessions = data.sessions;
            self.data.credentials = data.credentials;
        }
        self.rebuild_index();
        if self.screen == Screen::Credentials {
            let keys: BTreeSet<_> = self
                .data
                .credentials
                .iter()
                .map(Self::credential_key)
                .collect();
            self.marked_credentials.retain(|key| keys.contains(key));
            let visible = self.visible();
            let selected = visible
                .iter()
                .position(|index| {
                    selected_credential.as_ref().is_some_and(|key| {
                        *key == Self::credential_key(&self.data.credentials[*index])
                    })
                })
                .or_else(|| {
                    if self.marked_credentials.is_empty() {
                        return None;
                    }
                    visible.iter().position(|index| {
                        self.marked_credentials
                            .contains(&Self::credential_key(&self.data.credentials[*index]))
                    })
                });
            drop(visible);
            self.selected = selected;
        }
        if !self.initialized {
            self.initialized = true;
            launch_trace::mark("sesh.startup.ready");
            if self.screen == Screen::Accounts
                && let Some(name) = self.default_session()
            {
                self.open_session(name, tx);
            }
            return;
        }
        if current {
            if request.operation == "selectSession"
                && request.args["navigation"] != true
                && self.screen == Screen::Accounts
                && self.authenticated()
                && let Some(name) = self.data.session.clone()
            {
                self.refresh_accounts(name, false);
            }
            if !self.marked.is_empty() {
                let ids: BTreeSet<_> = self.data.accounts.iter().map(|a| &a.account_id).collect();
                self.marked.retain(|id| ids.contains(id));
            }
            if let Some(previous) = &self.account {
                let updated = self
                    .data
                    .accounts
                    .iter()
                    .find(|a| a.account_id == previous.account_id)
                    .cloned();
                if let Some(account) = updated {
                    let load_roles = request.operation == "selectSession"
                        && !account.roles_loaded
                        && self.authenticated();
                    let account_id = account.account_id.clone();
                    self.sync_inspector(account, false);
                    if load_roles {
                        self.load_roles(&account_id);
                    }
                } else {
                    self.account = None;
                    self.selected = None;
                }
            } else if (request.operation == "selectSession"
                || request.args["accountRefresh"] == true)
                && self.screen == Screen::Accounts
                && self.search.text.is_empty()
            {
                self.inspect_initial_account();
            }
            if self.screen == Screen::Accounts
                && let Some(account) = &self.account
            {
                let selected = self
                    .visible()
                    .iter()
                    .position(|index| self.data.accounts[*index].account_id == account.account_id);
                self.selected = selected;
            }
            if self.pending.as_ref().is_some_and(|(name, id, _)| {
                self.data.session.as_ref() == Some(name)
                    && self
                        .account
                        .as_ref()
                        .is_some_and(|a| a.account_id == *id && a.roles_loaded)
            }) && let Some((_, _, command)) = self.pending.take()
            {
                self.dispatch(command, tx);
            }
        }
    }

    fn sync_recorders(&mut self) {
        for definition in platform::shortcuts() {
            if self
                .recorders
                .get(definition.id)
                .is_some_and(ShortcutRecorderState::is_recording)
            {
                continue;
            }
            let shortcut = platform::shortcut_value(&definition, &self.appearance.shortcuts);
            self.recorders.insert(
                definition.id,
                ShortcutRecorderState::new(
                    platform::normalize_shortcut(&shortcut)
                        .parse::<rune::Shortcut>()
                        .ok(),
                ),
            );
        }
        self.update_menus();
    }

    fn update_menus(&mut self) {
        if cfg!(target_os = "macos")
            && let Some(application) = &self.application
            && let Err(error) =
                application.set_menu(platform::menu_items(&self.appearance.shortcuts))
        {
            self.error = true;
            self.message = error.to_string();
        }
    }

    fn open_url(&mut self, url: &str, tx: &mut Tx) {
        if let Err(error) = tx.open_url(url) {
            self.error = true;
            self.message = error.to_string();
        }
    }

    fn cached_theme(&self, system_dark: bool) -> Ref<'_, theme::CachedTheme> {
        let fingerprint = self.appearance.theme_fingerprint(system_dark);
        let stale = self
            .theme_cache
            .borrow()
            .as_ref()
            .is_none_or(|cached| cached.fingerprint != fingerprint);
        if stale {
            *self.theme_cache.borrow_mut() = Some(self.appearance.resolve_cached(system_dark));
        }
        Ref::map(self.theme_cache.borrow(), |cached| {
            cached.as_ref().expect("theme cache initialized")
        })
    }

    fn rebuild_index(&mut self) {
        self.index.account_search = self
            .data
            .accounts
            .iter()
            .map(|account| {
                format!(
                    "{} {} {} {} {} {}",
                    account.name,
                    account.account_id,
                    account.roles.join(" "),
                    account.region.as_deref().unwrap_or(""),
                    account.last_profile.as_deref().unwrap_or(""),
                    account.group.as_deref().unwrap_or("")
                )
                .to_lowercase()
            })
            .collect();
        self.index.credential_search = self
            .data
            .credentials
            .iter()
            .map(|credential| {
                format!(
                    "{} {} {} {}",
                    credential.account_name,
                    credential.account_id,
                    credential.role_name,
                    credential.profile_name
                )
                .to_lowercase()
            })
            .collect();
        self.index.credential_expirations = self
            .data
            .credentials
            .iter()
            .map(|credential| {
                chrono::DateTime::parse_from_rfc3339(&credential.expiration)
                    .ok()
                    .map(|time| time.timestamp())
            })
            .collect();
        let mut preferred = HashMap::new();
        for (index, credential) in self.data.credentials.iter().enumerate() {
            if Some(&credential.session_name) != self.data.session.as_ref() {
                continue;
            }
            match preferred.get(&credential.account_id).copied() {
                None => {
                    preferred.insert(credential.account_id.clone(), index);
                }
                Some(existing)
                    if credential.is_default && !self.data.credentials[existing].is_default =>
                {
                    preferred.insert(credential.account_id.clone(), index);
                }
                _ => {}
            }
        }
        self.index.has_session_credentials = !preferred.is_empty();
        self.index.preferred_credentials = preferred;
        self.index.default_credential_label = self
            .data
            .credentials
            .iter()
            .find(|credential| credential.is_default)
            .map(|credential| {
                format!(
                    "Default: {} · {}",
                    credential.account_name, credential.role_name
                )
            })
            .unwrap_or_else(|| "No default credentials".into());
        let mut groups: Vec<_> = self
            .data
            .accounts
            .iter()
            .filter_map(|account| account.group.as_ref())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect();
        groups.sort_by_cached_key(|group| (group.to_lowercase(), group.clone()));
        self.index.groups = groups;
        self.invalidate_list();
    }

    fn credential_expiration(&self, index: usize) -> Option<i64> {
        self.index
            .credential_expirations
            .get(index)
            .copied()
            .flatten()
    }

    fn preferred_credential_index(&self, account_id: &str) -> Option<usize> {
        self.index.preferred_credentials.get(account_id).copied()
    }

    fn default_credential_label(&self) -> &str {
        if self.index.default_credential_label.is_empty() {
            "No default credentials"
        } else {
            &self.index.default_credential_label
        }
    }

    fn invalidate_list(&self) {
        self.list.borrow_mut().valid = false;
    }

    fn projection(&self) -> Ref<'_, ListProjection> {
        let rebuild = {
            let list = self.list.borrow();
            !list.valid || list.screen != self.screen || list.query != self.search.text
        };
        if rebuild {
            let next_version = self.list.borrow().version.wrapping_add(1);
            let query = self.search.text.to_lowercase();
            let words: Vec<_> = query.split_whitespace().collect();
            let search: &[String] = match self.screen {
                Screen::Accounts => &self.index.account_search,
                Screen::Credentials => &self.index.credential_search,
                Screen::AccessSets | Screen::Projects | Screen::Settings => &[],
            };
            let matches: Vec<_> = if words.is_empty() {
                (0..search.len()).collect()
            } else {
                search
                    .iter()
                    .enumerate()
                    .filter(|(_, value)| words.iter().all(|word| value.contains(word)))
                    .map(|(index, _)| index)
                    .collect()
            };
            let entries = if self.screen == Screen::Accounts {
                sections(
                    &self.data.accounts,
                    matches,
                    &self.data.collapsed_groups,
                    !words.is_empty(),
                )
            } else {
                matches.into_iter().map(Entry::Account).collect()
            };
            let mut visible = Vec::new();
            let mut grouped_sections: Vec<AccountSection> = Vec::new();
            let mut pending_accounts: Vec<Vec<(usize, usize)>> = Vec::new();
            let mut account_positions = HashMap::new();
            let mut position = 0usize;
            for entry in &entries {
                match entry {
                    Entry::Heading {
                        group,
                        count,
                        collapsed,
                    } => {
                        grouped_sections.push(AccountSection {
                            group: group.clone(),
                            heading: Some((*count, *collapsed)),
                            accounts: Rc::new(Vec::new()),
                        });
                        pending_accounts.push(Vec::new());
                    }
                    Entry::Account(index) => {
                        visible.push(*index);
                        if self.screen == Screen::Accounts {
                            if grouped_sections.is_empty() {
                                grouped_sections.push(AccountSection {
                                    group: Some(String::new()),
                                    heading: None,
                                    accounts: Rc::new(Vec::new()),
                                });
                                pending_accounts.push(Vec::new());
                            }
                            if let Some(bucket) = pending_accounts.last_mut() {
                                bucket.push((position, *index));
                            }
                            account_positions
                                .insert(self.data.accounts[*index].account_id.clone(), position);
                        }
                        position += 1;
                    }
                }
            }
            for (section, bucket) in grouped_sections.iter_mut().zip(pending_accounts) {
                section.accounts = Rc::new(bucket);
            }
            *self.list.borrow_mut() = ListProjection {
                valid: true,
                version: next_version,
                screen: self.screen,
                query: self.search.text.clone(),
                entries,
                visible,
                sections: grouped_sections,
                account_positions,
            };
        }
        self.list.borrow()
    }

    fn entries(&self) -> Ref<'_, Vec<Entry>> {
        Ref::map(self.projection(), |list| &list.entries)
    }

    fn list_sections(&self) -> Ref<'_, Vec<AccountSection>> {
        Ref::map(self.projection(), |list| &list.sections)
    }

    fn list_version(&self) -> u64 {
        self.projection().version
    }

    fn visible(&self) -> Ref<'_, Vec<usize>> {
        Ref::map(self.projection(), |list| &list.visible)
    }

    fn account_position(&self, id: &str) -> Option<usize> {
        if self.screen != Screen::Accounts {
            return None;
        }
        self.projection().account_positions.get(id).copied()
    }

    fn account_row_key(id: &str) -> String {
        format!("account-{id}")
    }

    fn groups(&self) -> &[String] {
        &self.index.groups
    }

    fn targets(&self) -> Vec<&Account> {
        if self.screen == Screen::Accounts && !self.marked.is_empty() {
            return self
                .data
                .accounts
                .iter()
                .filter(|a| self.marked.contains(&a.account_id))
                .collect();
        }
        self.account.iter().collect()
    }

    fn credential(&self) -> Option<&Credential> {
        if self.screen != Screen::Credentials {
            return None;
        }
        self.selected.and_then(|selected| {
            self.visible()
                .get(selected)
                .and_then(|index| self.data.credentials.get(*index))
        })
    }

    fn account_args(&self) -> Value {
        json!({"name": self.data.session, "accountId": self.account.as_ref().map(|a| &a.account_id), "role": self.role})
    }

    fn credential_key(credential: &Credential) -> String {
        json!([
            credential.session_name,
            credential.account_id,
            credential.role_name,
            credential.profile_name
        ])
        .to_string()
    }

    fn credential_args(credential: &Credential) -> Value {
        json!({"name": credential.session_name, "accountId": credential.account_id,
            "role": credential.role_name, "profile": credential.profile_name})
    }

    fn selected_credentials(&self) -> Vec<Credential> {
        if self.screen != Screen::Credentials {
            return vec![];
        }
        if !self.marked_credentials.is_empty() {
            return self
                .visible()
                .iter()
                .filter_map(|index| self.data.credentials.get(*index))
                .filter(|credential| {
                    self.marked_credentials
                        .contains(&Self::credential_key(credential))
                })
                .cloned()
                .collect();
        }
        self.credential().cloned().into_iter().collect()
    }

    fn inspect(&mut self) {
        if self.screen != Screen::Accounts {
            return;
        }
        let account = self.selected.and_then(|selected| {
            self.visible()
                .get(selected)
                .and_then(|index| self.data.accounts.get(*index))
                .cloned()
        });
        if let Some(account) = account {
            self.inspect_account(account);
        }
    }

    fn inspect_account(&mut self, account: Account) {
        let load = !account.roles_loaded && self.authenticated();
        let id = account.account_id.clone();
        let reset = self.account.as_ref().is_none_or(|a| a.account_id != id);
        if reset {
            self.pending = None;
        }
        self.sync_inspector(account, reset);
        if load {
            self.load_roles(&id);
        }
    }

    fn load_roles(&mut self, account_id: &str) {
        self.request(
            "loadRoles",
            json!({"name": self.data.session, "accountId": account_id}),
        );
    }

    fn sync_inspector(&mut self, account: Account, reset: bool) {
        let role = if reset {
            account.preferred_role.clone()
        } else {
            self.role
                .clone()
                .filter(|role| account.roles.contains(role))
                .or_else(|| account.preferred_role.clone())
        }
        .or_else(|| account.roles.first().cloned());
        let role_changed = self.role != role;
        if reset || role_changed {
            self.flush_preferences();
        }
        self.role = role.clone();
        if reset {
            self.region = TextEdit::new(account.region.as_deref().unwrap_or(""));
        }
        if reset
            || role_changed
            || self
                .account
                .as_ref()
                .is_none_or(|old| old.roles != account.roles)
        {
            self.profile = TextEdit::new(
                role.as_ref()
                    .and_then(|role| account.profiles.get(role))
                    .map(String::as_str)
                    .unwrap_or(""),
            );
        }
        self.account = Some(account);
    }

    fn select_account(&mut self, position: usize, tx: &mut Tx) {
        if self.suppress_account_press {
            self.suppress_account_press = false;
            return;
        }
        let visible = self.visible().clone();
        let Some(index) = visible.get(position) else {
            return;
        };
        if self.screen == Screen::Credentials {
            let key = Self::credential_key(&self.data.credentials[*index]);
            if tx.mods().shift {
                let start = self.selected.unwrap_or(position);
                for index in visible
                    .iter()
                    .take(start.max(position) + 1)
                    .skip(start.min(position))
                {
                    self.marked_credentials
                        .insert(Self::credential_key(&self.data.credentials[*index]));
                }
            } else if tx.mods().cmd {
                if self.marked_credentials.is_empty()
                    && let Some(credential) = self.credential()
                {
                    self.marked_credentials
                        .insert(Self::credential_key(credential));
                }
                if !self.marked_credentials.insert(key.clone()) {
                    self.marked_credentials.remove(&key);
                }
                self.selected = visible.iter().position(|index| {
                    self.marked_credentials
                        .contains(&Self::credential_key(&self.data.credentials[*index]))
                });
                return;
            } else {
                self.marked_credentials.clear();
            }
        } else if self.screen == Screen::Accounts {
            let id = self.data.accounts[*index].account_id.clone();
            if tx.mods().shift {
                let start = self.selected.unwrap_or(position);
                for index in visible
                    .iter()
                    .take(start.max(position) + 1)
                    .skip(start.min(position))
                {
                    self.marked
                        .insert(self.data.accounts[*index].account_id.clone());
                }
            } else if tx.mods().cmd {
                if self.marked.is_empty()
                    && let Some(account) = &self.account
                {
                    self.marked.insert(account.account_id.clone());
                }
                if !self.marked.insert(id.clone()) {
                    self.marked.remove(&id);
                    self.selected = visible.iter().position(|index| {
                        self.marked.contains(&self.data.accounts[*index].account_id)
                    });
                    if self.selected.is_some() {
                        self.inspect();
                    } else if let Some(account) = self
                        .data
                        .accounts
                        .iter()
                        .find(|account| self.marked.contains(&account.account_id))
                        .cloned()
                    {
                        self.inspect_account(account);
                    } else {
                        self.flush_preferences();
                        self.pending = None;
                        self.account = None;
                    }
                    return;
                }
            } else {
                self.marked.clear();
            }
        }
        self.selected = Some(position);
        self.inspect();
    }

    fn reset_search(&mut self, tx: &mut Tx) {
        self.suppress_account_press = false;
        self.flush_preferences();
        self.pending = None;
        self.search.clear();
        self.selected = None;
        self.marked.clear();
        self.marked_credentials.clear();
        self.roles.close();
        self.groups.close();
        tx.scroll_to_instant("account-scroll", 0., 0.);
    }

    fn show_screen(&mut self, screen: Screen, tx: &mut Tx) {
        if self.screen == screen {
            return;
        }
        self.reset_search(tx);
        if self.screen == Screen::Accounts {
            self.previous_account_id = self.account.take().map(|account| account.account_id);
        }
        self.screen = screen;
        tx.request_cold_trim();
        if screen == Screen::Accounts
            && let Some(id) = self.previous_account_id.take()
            && let Some(account) = self
                .data
                .accounts
                .iter()
                .find(|account| account.account_id == id)
                .cloned()
        {
            self.selected = self.account_position(&id);
            let load_roles = self.authenticated() && !account.roles_loaded;
            self.sync_inspector(account, false);
            if load_roles {
                self.load_roles(&id);
            }
        }
    }

    fn finish_access_set_navigation(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.access_set_navigation) {
            tx.instant();
            self.show_screen(Screen::AccessSets, tx);
            self.focus_search(tx);
        }
    }

    fn default_session(&self) -> Option<String> {
        self.data
            .last_session
            .clone()
            .filter(|name| {
                self.data
                    .sessions
                    .iter()
                    .any(|session| session.name == *name)
            })
            .or_else(|| {
                self.data
                    .sessions
                    .first()
                    .map(|session| session.name.clone())
            })
    }

    fn cancel_navigation(&mut self) {
        self.session_navigation = None;
        self.access_set_navigation = false;
        self.requests
            .retain(|request| request.args["navigation"] != true);
    }

    fn inspect_initial_account(&mut self) {
        self.selected = self
            .data
            .last_account
            .as_deref()
            .and_then(|id| self.account_position(id))
            .or_else(|| (!self.visible().is_empty()).then_some(0));
        self.inspect();
    }

    fn activate_session(&mut self, name: String, tx: &mut Tx) {
        tx.instant();
        if self.data.session.as_ref() == Some(&name) {
            self.show_screen(Screen::Accounts, tx);
            return;
        }
        self.reset_search(tx);
        tx.request_cold_trim();
        let selected = self
            .account
            .take()
            .map(|account| account.account_id)
            .or(self.previous_account_id.take());
        if let Some(previous) = self.data.session.replace(name)
            && self
                .data
                .sessions
                .iter()
                .any(|session| session.name == previous)
        {
            self.account_views.insert(
                previous,
                sdk::AccountView {
                    accounts: std::mem::take(&mut self.data.accounts),
                    cached: self.data.accounts_cached.take(),
                    collapsed_groups: std::mem::take(&mut self.data.collapsed_groups),
                    last_account: selected.or(self.data.last_account.take()),
                },
            );
        }
        self.data.last_account = None;
        self.screen = Screen::Accounts;
    }

    fn request_session_navigation(&mut self, name: String, refresh: bool) {
        if refresh {
            self.refresh_accounts(name.clone(), false);
            self.session_navigation = self
                .account_refreshes
                .iter()
                .find_map(|(&id, refresh)| (refresh.name == name).then_some(id));
            if self.session_navigation.is_none() {
                self.error = true;
                self.message = "Could not request accounts for this organization.".into();
            }
            return;
        }
        let args = json!({"name": name, "navigation": true, "cachedOnly": true});
        self.session_navigation = Some(self.request_for_form("selectSession", args, None));
    }

    fn open_session(&mut self, name: String, tx: &mut Tx) {
        self.cancel_navigation();
        tx.instant();
        if self.data.session.as_ref() == Some(&name) {
            self.show_screen(Screen::Accounts, tx);
            if self.authenticated() {
                self.refresh_accounts(name, false);
            }
            return;
        }
        if let Some(view) = self.account_views.remove(&name) {
            self.activate_session(name.clone(), tx);
            self.data.accounts = view.accounts;
            self.data.accounts_cached = view.cached;
            self.data.collapsed_groups = view.collapsed_groups;
            self.data.last_account = view.last_account;
            self.rebuild_index();
            self.inspect_initial_account();
            self.request("selectSession", json!({"name": name, "cachedOnly": true}));
        } else {
            let refresh = self.session_authenticated(&name);
            self.request_session_navigation(name, refresh);
        }
    }

    fn schedule_preference(&mut self, operation: &'static str, tx: &mut Tx) {
        if self.account.is_none() || (operation == "setProfile" && self.role.is_none()) {
            return;
        }
        let mut args = self.account_args();
        if operation == "setRegion" {
            args["region"] = json!(self.region.text.trim());
        } else {
            args["profile"] = json!(self.profile.text.trim());
        }
        self.preferences.insert(
            operation,
            PendingPreference {
                args,
                due: self.clock + 0.4,
            },
        );
        tx.wake_after(Duration::from_millis(400));
    }

    fn flush_preferences(&mut self) {
        for (operation, pending) in std::mem::take(&mut self.preferences) {
            self.request(operation, pending.args);
        }
    }

    fn preferences_dirty(&self) -> bool {
        let Some(account) = &self.account else {
            return false;
        };
        !self.preferences.is_empty()
            || self.requests.iter().chain(self.active.iter()).any(|r| {
                matches!(r.operation, "setProfile" | "setRegion" | "preferRole")
                    && r.args["name"].as_str() == self.data.session.as_deref()
                    && r.args["accountId"].as_str() == Some(account.account_id.as_str())
            })
            || self.region.text.trim() != account.region.as_deref().unwrap_or("")
            || self.profile.text.trim()
                != self
                    .role
                    .as_ref()
                    .and_then(|role| account.profiles.get(role))
                    .map(String::as_str)
                    .unwrap_or("")
    }

    fn save_appearance(&mut self, key: &str, value: Value, tx: &mut Tx) {
        self.appearance_pending.insert(key.into(), value);
        self.appearance_due = Some(self.clock + 0.15);
        tx.wake_after(Duration::from_millis(150));
    }

    fn show_form(
        &mut self,
        title: &str,
        description: &str,
        fields: Vec<(&str, String)>,
        operation: &'static str,
        args: Value,
        tx: &mut Tx,
    ) {
        let id = self.next_id();
        self.form = Some(Form {
            id,
            title: title.into(),
            description: description.into(),
            fields: fields
                .into_iter()
                .map(|(name, value)| (name.into(), TextEdit::new(&value)))
                .collect(),
            operation,
            args,
            submission: None,
            destructive: matches!(
                operation,
                "removeSession"
                    | "signOut"
                    | "clearCredential"
                    | "clearAllCredentials"
                    | "removeAccountGroup"
                    | "removeAccessSet"
                    | "revokeProject"
            ),
        });
        self.error = false;
        if self
            .form
            .as_ref()
            .is_some_and(|form| form.fields.is_empty())
        {
            tx.focus_when_shown("form-cancel", false);
        } else {
            tx.focus_when_shown(format!("form-{id}-field-0"), false);
        }
    }

    fn focus_search(&self, tx: &mut Tx) {
        tx.focus(
            if self.screen == Screen::AccessSets {
                "access-set-search"
            } else if self.screen == Screen::Projects {
                "project-search"
            } else {
                "account-search"
            },
            true,
        );
    }

    fn dispatch(&mut self, command: Command, tx: &mut Tx) {
        if self
            .active
            .as_ref()
            .is_some_and(|r| r.operation == "setUseWslWorkspace")
        {
            return;
        }
        self.context_menu = None;
        if matches!(command, Command::Cancel) {
            self.cancel_navigation();
            let dismissed = self.modal();
            for recorder in self.recorders.values_mut() {
                recorder.cancel();
            }
            if let Some(login) = self.login.take() {
                self.requests
                    .retain(|r| !matches!(r.operation, "startLogin" | "pollLogin"));
                self.request("cancelLogin", json!({"name": login.name}));
            }
            self.form = None;
            self.access_sets.member = Default::default();
            self.palette = false;
            self.pending = None;
            if !dismissed {
                self.marked.clear();
                self.marked_credentials.clear();
            }
            if self.screen == Screen::AccessSets {
                self.focus_access_sets(tx);
            } else {
                tx.focus("account-list", false);
            }
            return;
        }
        if matches!(command, Command::OpenLogin | Command::CopyLoginLink) {
            if let Some(login) = self.login.as_mut().filter(|login| !login.url.is_empty()) {
                if matches!(command, Command::CopyLoginLink) {
                    tx.copy(login.url.clone());
                    login.link_copied = true;
                } else {
                    let url = login.url.clone();
                    self.open_url(&url, tx);
                }
            }
            return;
        }
        if self.login.is_some() || (self.form.is_some() && !matches!(command, Command::Confirm)) {
            return;
        }
        self.palette = false;
        self.command_search.focused = false;
        if let Command::AccountAction(id, command) = command {
            if let Some(position) = self.account_position(&id) {
                self.dispatch(Command::ItemAction(position, command), tx);
            }
            return;
        }
        if let Command::ItemAction(position, command) = command {
            if self.screen == Screen::Accounts
                && !self.marked.is_empty()
                && self.visible().get(position).is_some_and(|index| {
                    !self.marked.contains(&self.data.accounts[*index].account_id)
                })
            {
                self.marked.clear();
            }
            self.selected = Some(position);
            self.inspect();
            if matches!(*command, Command::SetCredentials | Command::Console)
                && self.authenticated()
                && self.account.as_ref().is_some_and(|a| !a.roles_loaded)
            {
                if let (Some(name), Some(account)) = (&self.data.session, &self.account) {
                    self.pending = Some((name.clone(), account.account_id.clone(), *command));
                }
            } else {
                self.dispatch(*command, tx);
            }
            return;
        }
        let (name, command) = match command {
            Command::SessionAction(name, command) => (Some(name), *command),
            command => (self.data.session.clone(), command),
        };
        let args = self.account_args();
        match command {
            Command::Session(name) => self.open_session(name, tx),
            Command::Inspect => { if self.selected.is_none() { self.selected = Some(0); } self.inspect(); tx.focus("role-trigger", true); }
            Command::Accounts | Command::Credentials | Command::Settings => {
                self.cancel_navigation();
                tx.instant();
                let screen = match command { Command::Credentials => Screen::Credentials, Command::Settings => Screen::Settings, _ => Screen::Accounts };
                if screen == Screen::Accounts && self.data.session.is_none() && let Some(name) = self.default_session() {
                    self.open_session(name, tx);
                    return;
                }
                self.show_screen(screen, tx);
                if screen != Screen::Settings {
                    self.request("snapshot", json!({"name": name}));
                } else if cfg!(windows) && !self.preview {
                    self.request("wslStatus", json!({}));
                }
            }
            Command::AccessSets => {
                self.cancel_navigation();
                self.access_set_navigation = true;
                if self.access_sets.sets.is_some() || self.access_sets.load_error.is_some() || self.preview {
                    self.finish_access_set_navigation(tx);
                }
                self.request("listAccessSets", json!({}));
            }
            Command::SelectAccessSet(name) => {
                tx.instant();
                if self.access_sets.selected.as_ref() != Some(&name) {
                    self.access_sets.profile_search.clear();
                    tx.scroll_to_instant("access-profile-scroll", 0., 0.);
                }
                self.access_sets.selected = Some(name);
                self.error = false;
                self.message.clear();
            }
            Command::NewAccessSet => self.edit_access_profile(true, None, tx),
            Command::EditAccessSet(set) => self.edit_access_set(&set, tx),
            Command::DeleteAccessSet(set) => self.delete_access_set(&set, tx),
            Command::EditAccessProfile(None) if self.data.sessions.is_empty() => {
                self.dispatch(Command::NewSession, tx);
            }
            Command::EditAccessProfile(alias) => self.edit_access_profile(false, alias, tx),
            Command::RemoveAccessProfile(alias) => self.remove_access_profile(&alias, tx),
            Command::AssumeAccessSet(set) => {
                if self.can_assume_access_set(&set) {
                    self.request("assumeAccessSet", json!({"name": set, "sessionName": name}));
                }
            }
            Command::Projects => self.open_projects(tx),
            Command::SelectProject(key) => {
                tx.instant();
                self.projects.selected = Some(key);
                self.error = false;
                self.message.clear();
            }
            Command::NewProject => self.new_project_form(tx),
            Command::ChooseProjectFolder => self.choose_project_folder(),
            Command::EditProjectTarget(None) if self.data.sessions.is_empty() => {
                self.dispatch(Command::NewSession, tx);
            }
            Command::EditProjectTarget(name) => self.edit_project_target(name, tx),
            Command::RemoveProjectTarget(name) => self.remove_project_target(&name, tx),
            Command::TrustProject(target) => self.trust_project(target),
            Command::RevokeProject(target) => self.revoke_project_form(target, tx),
            Command::Refresh => {
                if !self.initialized {
                    self.request("desktopStartup", json!({}));
                } else if self.screen == Screen::AccessSets {
                    self.request("listAccessSets", json!({}));
                    self.request("snapshot", json!({"name": name}));
                } else if self.screen == Screen::Projects {
                    self.request("listProjects", json!({}));
                    self.request("snapshot", json!({"name": name}));
                } else if self.screen == Screen::Accounts && self.authenticated() && let Some(name) = name {
                    self.refresh_accounts(name, true);
                } else {
                    self.request("snapshot", json!({"name": self.data.session}));
                }
            }
            Command::LoadRoles => if self.authenticated() && let Some(id) = self.account.as_ref().map(|account| account.account_id.clone()) { self.load_roles(&id); },
            Command::RefreshRoles => {
                if self.authenticated() && let Some(account) = &self.account {
                    self.request("loadRoles", json!({"name": name, "accountId": account.account_id, "refresh": true}));
                }
            }
            Command::SelectRole(role) => {
                if !self.account.as_ref().is_some_and(|a| a.roles.contains(&role)) { return; }
                self.flush_preferences();
                self.profile = TextEdit::new(self.account.as_ref().and_then(|a| a.profiles.get(&role)).map(String::as_str).unwrap_or(""));
                self.role = Some(role); self.roles.close();
            }
            Command::GenerateProfile => {
                if let (Some(account), Some(role)) = (&self.account, &self.role)
                    && account.roles_loaded {
                    let profile = suggested_profile_name(&account.name, &account.account_id, role);
                    if self.profile.text != profile {
                        self.profile = TextEdit::new(&profile);
                        self.schedule_preference("setProfile", tx);
                    }
                }
            }
            Command::PreferRole => if self.role.is_some() { self.request("preferRole", args); },
            Command::SetCredentials => {
                self.flush_preferences();
                if !self.authenticated() { self.error = true; self.message = "Sign in before setting credentials.".into(); }
                else if self.role.is_none() { self.message = "Choose a role before setting credentials.".into(); tx.focus("role-trigger", true); }
                else if self.preferences_dirty() { self.error = true; self.message = "Wait for region and profile changes to finish saving.".into(); }
                else if self.account.is_some() { self.request("assumeRole", args); }
            }
            Command::Console => if self.role.is_some() && self.account.is_some() { self.request("consoleUrl", args); }
                else { self.message = "Choose a role before opening the AWS Console.".into(); },
            Command::Portal => if name.is_some() { self.request("consoleUrl", json!({"name": name})); },
            Command::Login => if let Some(name) = name {
                self.login = Some(Login { name: name.clone(), url: String::new(), code: String::new(), link_copied: false });
                self.request("startLogin", json!({"name": name}));
            },
            Command::NewSession | Command::EditSession => {
                let editing = matches!(command, Command::EditSession);
                let session = self.data.sessions.iter().find(|s| Some(&s.name) == name.as_ref()).cloned();
                if editing && session.is_none() { return; }
                let session = if editing { session.unwrap_or_default() } else { Default::default() };
                self.show_form(if editing { "Edit SSO session" } else { "Add SSO session" },
                    "Connect an AWS IAM Identity Center organization.",
                    vec![("name", session.name.clone()), ("startUrl", session.start_url),
                        ("ssoRegion", if session.sso_region.is_empty() { "eu-north-1".into() } else { session.sso_region }),
                        ("defaultRegion", if session.default_region.is_empty() { "eu-north-1".into() } else { session.default_region })],
                    "saveSession", json!({"creating": !editing, "originalName": if editing { Some(session.name) } else { None }}), tx);
            }
            Command::DeleteSession => if name.is_some() {
                self.show_form("Delete SSO session?", "Removes its configuration only. Existing credential profiles remain; sign out first to remove them.",
                    vec![], "removeSession", json!({"name": name}), tx);
            },
            Command::SignOut => if name.is_some() {
                self.show_form("Sign out of this organization?", "Removes its local access token and tracked AWS credential profiles. Your browser session is not signed out.",
                    vec![], "signOut", json!({"name": name}), tx);
            },
            Command::RenewCredential => {
                if self.busy() { return; }
                if let Some(credential) = self.credential() {
                    if self.session_authenticated(&credential.session_name) {
                        self.request("renewCredential", Self::credential_args(credential));
                    } else {
                        self.message = format!("Sign in to {} before renewing credentials.", credential.session_name);
                        self.error = true;
                    }
                }
            }
            Command::RemoveCredential | Command::ClearCredential(_) => {
                let credential = match command {
                    Command::ClearCredential(key) => self.data.credentials.iter().find(|c| Self::credential_key(c) == key),
                    _ => self.credential(),
                };
                if let Some(c) = credential {
                    self.show_form("Clear credential profile?", &format!("Removes ‘{}’ from your AWS credentials file. This cannot be undone.", c.profile_name),
                        vec![], "clearCredential", Self::credential_args(c), tx);
                }
            }
            Command::RemoveSelectedCredentials => {
                let credentials = self.selected_credentials();
                if credentials.is_empty() { return; }
                let items: Vec<_> = credentials.iter().map(Self::credential_args).collect();
                self.show_form(&format!("Remove {} credential profiles?", items.len()),
                    "Removes only the selected profiles from your AWS credentials file. Other profiles and SSO sign-ins remain. This cannot be undone.",
                    vec![], "clearCredential", json!({"credentials": items}), tx);
            }
            Command::ClearAllCredentials => self.show_form("Clear all active credentials?",
                "Removes all awsesh-tracked local AWS credential profiles across organizations. Other profiles and SSO sign-ins remain. This cannot be undone.",
                vec![], "clearAllCredentials", json!({"name": name}), tx),
            Command::Confirm => {
                let Some(form) = &self.form else { return };
                if form.submission.is_some() { return; }
                let (id, operation, mut args) = (form.id, form.operation, form.args.clone());
                if operation == "installUpdate" {
                    if let Some(version) = args["version"].as_str() {
                        self.install_confirmed_update(version);
                    }
                    return;
                }
                for (key, edit) in &form.fields {
                    args[key] = json!(if key == "startUrl" { sso_start_url(&edit.text) }
                        else if matches!(key.as_str(), "name" | "sessionName") { edit.text.to_owned() } else { edit.text.trim().to_owned() });
                }
                if operation == "inspectProject" {
                    let directory = args["directory"].as_str().unwrap_or("").trim();
                    if directory.is_empty() {
                        self.error = true;
                        self.message = "Enter or choose a project folder path.".into();
                        return;
                    }
                    args["path"] = json!(directory);
                }
                if operation == "saveProject" {
                    if form.args.get("replaceProjectTarget").is_some() {
                        let target_name = form.field("targetName").trim();
                        let account_id = form.field("accountId").trim();
                        if target_name.is_empty() {
                            self.error = true;
                            self.message = "Enter a target name (e.g. dev or prod).".into();
                            return;
                        }
                        if account_id.is_empty() {
                            self.error = true;
                            self.message = "Choose an AWS account first.".into();
                            return;
                        }
                        args = projects::submission(args, &self.data.sessions);
                    }
                }
                if operation == "saveAccessSet" {
                    let account_id = form.field("accountId").trim();
                    if form.args.get("replaceAlias").is_some()
                        && !(form.creating_access_set() && account_id.is_empty())
                        && form.field("roleName").trim().is_empty()
                    {
                        self.error = true;
                        self.message = if account_id.is_empty() {
                            "Choose an AWS account first.".into()
                        } else {
                            "Choose an IAM role before saving the profile.".into()
                        };
                        return;
                    }
                    if form.access_account_in_use(account_id) {
                        self.error = true;
                        self.message = format!("AWS account {account_id} already has a profile in this access set.");
                        return;
                    }
                    if args["alias"].as_str() == Some("")
                        && let Some(alias) = self.access_sets.member.suggested_alias(form)
                    {
                        args["alias"] = json!(alias);
                    }
                    args = access_sets::submission(args);
                }
                if let Some(Value::Array(credentials)) = args.as_object_mut().and_then(|args| args.remove("credentials")) {
                    let Some((last, rest)) = credentials.split_last() else { return; };
                    for credential in rest { self.request_for_form(operation, credential.clone(), Some(id)); }
                    args = last.clone();
                }
                if let Some(Value::Array(ids)) = args.as_object_mut().and_then(|args| args.remove("accountIds"))
                    && let Some((last, rest)) = ids.split_last() {
                    for account_id in rest {
                        let mut each = args.clone(); each["accountId"] = account_id.clone(); self.request(operation, each);
                    }
                    args["accountId"] = last.clone();
                }
                let request = self.request_for_form(operation, args, Some(id));
                if let Some(form) = &mut self.form { form.submission = Some(request); }
            }
            Command::Palette => {
                self.palette = true; self.command_search.clear(); self.command_selected = 0;
                tx.focus_when_shown("command-search", false);
            }
            Command::Appearance(mode) => self.request("setAppearance", json!({"mode": mode})),
            Command::Theme(theme) => self.request("setAppearance", json!({"theme": theme})),
            Command::OpenThemeDirectory => self.request("openThemeDirectory", json!({})),
            Command::CheckForUpdates => self.check_for_updates(true),
            Command::InstallUpdate => self.offer_update_install(tx),
            Command::Translucency(value) => {
                self.appearance.translucency = value.clamp(0., 100.);
                self.save_appearance("translucency", json!(self.appearance.translucency), tx);
            }
            Command::ToggleSidebar => {
                tx.animated();
                self.appearance.sidebar_visible = !self.appearance.sidebar_visible;
                self.save_appearance("sidebarVisible", json!(self.appearance.sidebar_visible), tx);
            }
            Command::SidebarWidth(width) => {
                self.appearance.sidebar_width = width.clamp(192., 400.);
                self.save_appearance("sidebarWidth", json!(self.appearance.sidebar_width), tx);
            }
            Command::AccessSetListWidth(width) => {
                self.appearance.access_set_list_width = width;
                self.save_appearance("accessSetListWidth", json!(width), tx);
            }
            Command::InspectorWidth(width) => {
                self.appearance.inspector_width = Some(width);
                self.save_appearance("inspectorWidth", json!(width), tx);
            }
            Command::UseWslWorkspace(enabled) => {
                if !self.busy() && self.preferences.is_empty() && !self.modal() {
                    self.request("setUseWslWorkspace", json!({"enabled": enabled}));
                }
            }
            Command::ClearShortcut(id) => {
                let mut shortcuts = self.appearance.shortcuts.clone(); shortcuts.insert(id.into(), String::new());
                self.save_shortcuts(shortcuts, tx);
            }
            Command::ResetShortcuts => self.save_shortcuts(BTreeMap::new(), tx),
            Command::CopyAccount | Command::CopyName | Command::CopyProfile => {
                let mut count = 0;
                let text = if let Some(c) = self.credential() {
                    match command { Command::CopyName => c.account_name.clone(), Command::CopyProfile => c.profile_name.clone(), _ => c.account_id.clone() }
                } else {
                    let targets = self.targets();
                    count = targets.len();
                    targets.iter().map(|a| if matches!(command, Command::CopyName) { a.name.as_str() } else { a.account_id.as_str() }).collect::<Vec<_>>().join("\n")
                };
                if !text.is_empty() {
                    tx.copy(text);
                    if count > 1 && self.screen == Screen::Accounts {
                        let kind = if matches!(command, Command::CopyName) { "names" } else { "IDs" };
                        self.bulk_copy_notice = Some((format!("Copied {count} {kind}"), tx.clock() + 2.));
                        tx.wake_after(Duration::from_secs(2));
                    } else {
                        self.message = "Copied to clipboard".into();
                    }
                }
            }
            Command::TogglePin => {
                let targets = self.targets();
                if !targets.is_empty() { self.dispatch(Command::Pin(!targets.iter().all(|a| a.pinned)), tx); }
            }
            Command::Pin(pinned) => {
                let requests: Vec<_> = self.targets().into_iter().filter(|account| account.pinned != pinned)
                    .map(|account| json!({"name": name, "accountId": account.account_id, "pinned": pinned})).collect();
                for args in requests { self.request("pinAccount", args); }
            },
            Command::ClearSelection => {
                self.bulk_copy_notice = None;
                self.marked.clear();
                self.marked_credentials.clear();
                self.selected = None;
                self.account = None;
            },
            Command::CopyText(value) => {
                if !value.is_empty() {
                    tx.copy(value);
                    self.message = "Copied to clipboard".into();
                }
            },
            Command::NewGroup => {
                let targets = self.targets(); if targets.is_empty() { return; }
                let ids: Vec<_> = targets.iter().map(|a| &a.account_id).collect();
                self.show_form("New group", &format!("Move {} accounts into a new group. Groups are kept per organization.", ids.len()),
                    vec![("group", String::new())], "setAccountGroup", json!({"name": name, "accountIds": ids}), tx);
            }
            Command::SetGroup(group) => {
                let requests: Vec<_> = self.targets().into_iter().filter(|account| account.group != group)
                    .map(|account| json!({"name": name, "accountId": account.account_id, "group": group.clone().unwrap_or_default()})).collect();
                for args in requests { self.request("setAccountGroup", args); }
            },
            Command::ToggleGroup(group) => {
                let collapsed = !self.data.collapsed_groups.contains(&group);
                self.data.collapsed_groups.retain(|value| *value != group);
                if collapsed { self.data.collapsed_groups.push(group.clone()); }
                self.invalidate_list();
                self.selected = self.account.as_ref().and_then(|account| self.account_position(&account.account_id));
                self.request("collapseAccountGroup", json!({"name": name, "group": group, "collapsed": collapsed}));
            }
            Command::RenameGroup(group) => self.show_form("Rename group",
                "Using another group's name merges the two.", vec![("renamed", group.clone())],
                "renameAccountGroup", json!({"name": name, "group": group}), tx),
            Command::RemoveGroup(group) => self.show_form("Remove group?",
                "Its accounts move to Other accounts. Favorites stay in Favorites.", vec![],
                "removeAccountGroup", json!({"name": name, "group": group}), tx),
            Command::Cancel | Command::OpenLogin | Command::CopyLoginLink | Command::ItemAction(..) | Command::AccountAction(..) | Command::SessionAction(..) => {}
        }
    }

    fn save_shortcuts(&mut self, shortcuts: BTreeMap<String, String>, tx: &mut Tx) {
        match platform::validate_shortcuts(&shortcuts) {
            Ok(shortcuts) => {
                self.appearance.shortcuts = shortcuts;
                self.save_appearance("shortcuts", json!(self.appearance.shortcuts), tx);
                self.sync_recorders();
            }
            Err(error) => {
                self.error = true;
                self.message = error.to_string();
            }
        }
    }

    fn command_catalog_fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.screen.hash(&mut hasher);
        self.appearance.sidebar_visible.hash(&mut hasher);
        self.updates.can_check().hash(&mut hasher);
        self.updates.can_install().hash(&mut hasher);
        if let Some(release) = &self.updates.available {
            release.version.hash(&mut hasher);
            release.command.is_some().hash(&mut hasher);
        }
        if self.screen == Screen::AccessSets {
            self.access_sets.selected.hash(&mut hasher);
            if let Some(selected) = self.access_sets.selected.as_deref() {
                self.can_assume_access_set(selected).hash(&mut hasher);
            }
        }
        self.data.sessions.len().hash(&mut hasher);
        for session in &self.data.sessions {
            session.name.hash(&mut hasher);
            session.authenticated.hash(&mut hasher);
        }
        self.appearance.themes.hash(&mut hasher);
        self.data.session.hash(&mut hasher);
        self.authenticated().hash(&mut hasher);
        self.marked.len().hash(&mut hasher);
        self.account
            .as_ref()
            .map(|a| &a.account_id)
            .hash(&mut hasher);
        self.role.hash(&mut hasher);
        self.preferences_dirty().hash(&mut hasher);
        self.groups().hash(&mut hasher);
        self.credential().is_some().hash(&mut hasher);
        self.marked_credentials.len().hash(&mut hasher);
        self.selected.hash(&mut hasher);
        hasher.finish()
    }

    fn build_command_catalog(&self) -> Vec<CommandCatalogEntry> {
        let mut commands = vec![
            ("Add SSO session…".into(), Command::NewSession),
            ("Show accounts".into(), Command::Accounts),
            ("Show active credentials".into(), Command::Credentials),
            ("Show access sets".into(), Command::AccessSets),
            (
                "Clear all active credentials…".into(),
                Command::ClearAllCredentials,
            ),
            ("Settings".into(), Command::Settings),
            ("Refresh".into(), Command::Refresh),
            (
                if self.appearance.sidebar_visible {
                    "Hide sidebar"
                } else {
                    "Show sidebar"
                }
                .into(),
                Command::ToggleSidebar,
            ),
        ];
        if self.updates.can_check() {
            commands.push(("Check for updates".into(), Command::CheckForUpdates));
        }
        if self.updates.can_install()
            && let Some(release) = &self.updates.available
        {
            let label = match release.command {
                Some(_) => format!("Copy the Sesh {} update command", release.version),
                None => format!("Update to Sesh {} and restart", release.version),
            };
            commands.push((label, Command::InstallUpdate));
        }
        if self.screen == Screen::AccessSets {
            commands.push(("Create access set…".into(), Command::NewAccessSet));
            if let Some(set) = self.access_sets.selected() {
                commands.extend([
                    (
                        "Edit access set…".into(),
                        Command::EditAccessSet(set.name.clone()),
                    ),
                    (
                        "Delete access set…".into(),
                        Command::DeleteAccessSet(set.name.clone()),
                    ),
                    (
                        "Add profile to access set…".into(),
                        Command::EditAccessProfile(None),
                    ),
                ]);
                if self.can_assume_access_set(&set.name) {
                    commands.push((
                        "Assume access set".into(),
                        Command::AssumeAccessSet(set.name.clone()),
                    ));
                }
            }
        }
        commands.extend(self.data.sessions.iter().map(|s| {
            (
                format!("Switch to {}", s.name),
                Command::Session(s.name.clone()),
            )
        }));
        commands.extend(
            self.appearance
                .themes
                .iter()
                .map(|theme| (format!("Theme: {theme}"), Command::Theme(theme.clone()))),
        );
        commands.extend(["system", "light", "dark"].map(|mode| {
            (
                format!("Appearance mode: {mode}"),
                Command::Appearance(mode.into()),
            )
        }));
        if self.data.session.is_some() {
            commands.extend([
                ("Edit this session…".into(), Command::EditSession),
                ("Open SSO portal".into(), Command::Portal),
                ("Delete this session…".into(), Command::DeleteSession),
                (
                    if self.authenticated() {
                        "Sign out…"
                    } else {
                        "Sign in"
                    }
                    .into(),
                    if self.authenticated() {
                        Command::SignOut
                    } else {
                        Command::Login
                    },
                ),
            ]);
        }
        let targets = self.targets();
        if !targets.is_empty() {
            commands.extend([
                ("Copy account IDs".into(), Command::CopyAccount),
                ("Copy account names".into(), Command::CopyName),
                ("Toggle favorites".into(), Command::TogglePin),
                ("Move to a new group…".into(), Command::NewGroup),
                ("Remove from group".into(), Command::SetGroup(None)),
            ]);
            commands.extend(
                self.groups()
                    .iter()
                    .cloned()
                    .map(|group| (format!("Move to {group}"), Command::SetGroup(Some(group)))),
            );
            if targets.len() > 1 {
                commands.push(("Clear selection".into(), Command::ClearSelection));
            }
        }
        if self.screen == Screen::Accounts && self.account.is_some() && self.authenticated() {
            commands.push(("Refresh roles".into(), Command::RefreshRoles));
        }
        if self.account.is_some() && self.role.is_some() {
            commands.push(("Open AWS Console".into(), Command::Console));
            if self.authenticated() && !self.preferences_dirty() {
                commands.push(("Set credentials".into(), Command::SetCredentials));
            }
            commands.push(("Use this role by default".into(), Command::PreferRole));
        }
        if self.credential().is_some() {
            commands.extend([
                (
                    "Remove credential profile…".into(),
                    Command::RemoveCredential,
                ),
                ("Copy CLI profile".into(), Command::CopyProfile),
                ("Copy account ID".into(), Command::CopyAccount),
                ("Copy account name".into(), Command::CopyName),
            ]);
        }
        if self.selected_credentials().len() > 1 {
            commands.push((
                "Remove selected credential profiles…".into(),
                Command::RemoveSelectedCredentials,
            ));
        }
        commands
            .into_iter()
            .map(|(label, command)| {
                let label_lower = label.to_lowercase();
                CommandCatalogEntry {
                    label,
                    label_lower,
                    command,
                }
            })
            .collect()
    }

    fn commands(&self) -> Ref<'_, Vec<(String, Command)>> {
        let fingerprint = self.command_catalog_fingerprint();
        let (rebuild_catalog, rebuild_filter) = {
            let cache = self.command_cache.borrow();
            let cat = !cache.valid || cache.catalog_fingerprint != fingerprint;
            let flt = cat || cache.query != self.command_search.text;
            (cat, flt)
        };
        if rebuild_filter {
            let mut cache = self.command_cache.borrow_mut();
            if rebuild_catalog {
                cache.catalog = self.build_command_catalog();
                cache.catalog_fingerprint = fingerprint;
            }
            let query = self.command_search.text.to_lowercase();
            let parts: Vec<&str> = query.split_whitespace().collect();
            cache.filtered = cache
                .catalog
                .iter()
                .filter(|entry| parts.iter().all(|part| entry.label_lower.contains(part)))
                .map(|entry| (entry.label.clone(), entry.command.clone()))
                .collect();
            cache.query = self.command_search.text.clone();
            cache.valid = true;
        }
        Ref::map(self.command_cache.borrow(), |cache| &cache.filtered)
    }
}

fn suggested_profile_name(account_name: &str, account_id: &str, role: &str) -> String {
    let normalize = |value: &str| {
        value
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase()
    };
    let mut account_name = normalize(account_name);
    if account_name.is_empty() {
        account_name = account_id.into();
    }
    let mut role_name = normalize(role);
    if role_name.is_empty() {
        role_name = "role".into();
    }
    role_name.truncate(64);
    account_name.truncate(127 - role_name.len());
    format!(
        "{}-{}",
        account_name.trim_end_matches('-'),
        role_name.trim_end_matches('-')
    )
}

fn setup(state: &mut Sesh, waker: Waker) {
    if state.preview {
        return;
    }
    state.waker = Some(waker);
    if !state.appearance_loaded || !state.initialized {
        state.ensure_workers();
        if !state.appearance_loaded {
            state.request("getAppearance", json!({}));
        }
        if !state.initialized {
            state.request("desktopStartup", json!({}));
        }
    }
}

fn poll(state: &mut Sesh, clock: f64, tx: &mut Tx) -> bool {
    state.clock = clock;
    let mut changed = false;
    if state
        .bulk_copy_notice
        .as_ref()
        .is_some_and(|(_, until)| clock >= *until)
    {
        state.bulk_copy_notice = None;
        changed = true;
    }
    while let Some(message) = state
        .receiver
        .as_ref()
        .and_then(|receiver| receiver.try_recv().ok())
    {
        match message {
            SdkMessage::Response(response) => {
                state.receive(response, tx);
                changed = true;
            }
            SdkMessage::AccountRefresh(event) => {
                state.account_refresh_event(event);
                changed = true;
            }
            SdkMessage::Update(update::Event::Ready) => {
                state.updates.worker_ready();
            }
            SdkMessage::Update(update::Event::Complete(id, result)) => {
                state.update_event(id, result);
                changed = true;
            }
        }
    }
    let due: Vec<_> = state
        .preferences
        .iter()
        .filter(|(operation, pending)| {
            pending.due <= clock
                || (**operation == "setRegion" && !state.region.focused)
                || (**operation == "setProfile" && !state.profile.focused)
        })
        .map(|(operation, _)| *operation)
        .collect();
    for operation in due {
        if let Some(pending) = state.preferences.remove(operation) {
            state.request(operation, pending.args);
            changed = true;
        }
    }
    if state.appearance_due.is_some_and(|due| due <= clock) {
        state.appearance_due = None;
        let values = std::mem::take(&mut state.appearance_pending);
        if !values.is_empty() {
            state.request("setAppearance", json!(values));
            changed = true;
        }
    }
    if !state.preview
        && !state.updates.restarting
        && (clock >= state.refresh_due || (state.deferred_refresh_pending && state.window_focused))
    {
        if state.window_focused {
            state.deferred_refresh_pending = false;
            state.refresh_due = clock + 30.;
            if !state.busy() && !state.modal() {
                if state.initialized {
                    state.request("snapshot", json!({"name": state.data.session}));
                } else {
                    state.request("desktopStartup", json!({}));
                }
                if state.screen == Screen::AccessSets {
                    state.request("listAccessSets", json!({}));
                }
            }
        } else {
            state.deferred_refresh_pending = true;
        }
    }
    if state.geometry_dirty && state.geometry_save_due.is_some_and(|due| clock >= due) {
        state.geometry_dirty = false;
        state.geometry_save_due = None;
        if !state.preview
            && let Some(window) = &state.window
        {
            window_state::save(window);
        }
    }
    changed |= state.poll_updates(tx);
    if let Some(due) = next_poll_due(state) {
        let wait = (due - clock).max(0.01);
        tx.wake_after(Duration::from_secs_f64(wait));
    }
    changed
}

fn next_poll_due(state: &Sesh) -> Option<f64> {
    let mut earliest: Option<f64> = None;
    let mut consider = |due: f64| {
        earliest = Some(earliest.map_or(due, |current| current.min(due)));
    };
    if let Some((_, until)) = &state.bulk_copy_notice {
        consider(*until);
    }
    for pending in state.preferences.values() {
        consider(pending.due);
    }
    if let Some(due) = state.appearance_due {
        consider(due);
    }
    if state.geometry_dirty
        && let Some(due) = state.geometry_save_due
    {
        consider(due);
    }
    if !state.preview && !state.updates.restarting && state.window_focused {
        consider(state.refresh_due);
    }
    if !state.preview
        && let Some(due) = state.updates.next_due(state.window_focused)
    {
        consider(due);
    }
    earliest
}

fn schedule_geometry_save(state: &mut Sesh, tx: &mut Tx) {
    if state.preview {
        return;
    }
    state.geometry_dirty = true;
    state.geometry_save_due = Some(state.clock + 0.35);
    tx.wake_after(Duration::from_millis(350));
}

fn on_window_event(state: &mut Sesh, event: &WindowEvent, tx: &mut Tx) -> bool {
    match event {
        WindowEvent::Moved { .. }
        | WindowEvent::Resized { .. }
        | WindowEvent::ScaleFactorChanged { .. } => {
            schedule_geometry_save(state, tx);
        }
        WindowEvent::Focused(focused) => {
            let was_focused = state.window_focused;
            state.window_focused = *focused;
            if !focused {
                if state.geometry_dirty {
                    state.geometry_dirty = false;
                    state.geometry_save_due = None;
                    if !state.preview
                        && let Some(window) = &state.window
                    {
                        window_state::save(window);
                    }
                }
            } else if !was_focused && !state.preview {
                let needs_wake = state.deferred_refresh_pending
                    || state.clock >= state.refresh_due
                    || state
                        .updates
                        .next_due(true)
                        .is_some_and(|due| state.clock >= due);
                if needs_wake {
                    tx.wake_after(Duration::ZERO);
                } else if let Some(due) = next_poll_due(state) {
                    tx.wake_after(Duration::from_secs_f64((due - state.clock).max(0.01)));
                }
            }
        }
        _ => {}
    }
    false
}

fn on_window_geometry(state: &mut Sesh, _geometry: WindowGeometry, tx: &mut Tx) -> bool {
    schedule_geometry_save(state, tx);
    false
}

fn on_key(state: &mut Sesh, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state
        .recorders
        .values()
        .any(ShortcutRecorderState::is_recording)
    {
        return false;
    }
    if event.key == Key::Escape {
        state.dispatch(Command::Cancel, tx);
        return true;
    }
    if rune::Chord::parse("mod+q").is_ok_and(|chord| chord.matches_tx(event, tx)) {
        state.quit(tx);
        return true;
    }
    if let Some(action) = platform::shortcut_action(event, tx, &state.appearance.shortcuts) {
        if action == "search" {
            state.focus_search(tx);
        } else if let Some(command) = platform::command(action) {
            state.dispatch(command, tx);
        }
        return true;
    }
    if state.palette {
        let count = state.commands().len();
        match event.key {
            Key::Down => {
                state.command_selected = (state.command_selected + 1).min(count.saturating_sub(1));
            }
            Key::Up => {
                state.command_selected = state.command_selected.saturating_sub(1);
            }
            Key::Enter => {
                let selected = state
                    .commands()
                    .get(state.command_selected)
                    .map(|(_, command)| command.clone());
                if let Some(command) = selected {
                    state.dispatch(command, tx);
                }
            }
            _ => return false,
        }
        tx.scroll_into_view(format!("command-{}", state.command_selected));
        return true;
    }
    if state.modal() {
        return false;
    }
    if matches!(state.screen, Screen::Accounts | Screen::Credentials)
        && (tx.focused().is_none()
            || tx
                .focused()
                .is_some_and(|key| key == "account-list" || key.starts_with("account-")))
    {
        let count = state.visible().len();
        if count == 0 {
            return false;
        }
        match event.key {
            Key::Down => {
                state.selected = Some(state.selected.map_or(0, |index| (index + 1).min(count - 1)))
            }
            Key::Up => state.selected = Some(state.selected.unwrap_or(0).saturating_sub(1)),
            Key::Enter => {
                state.dispatch(Command::Inspect, tx);
                return true;
            }
            _ => return false,
        }
        state.marked.clear();
        state.marked_credentials.clear();
        state.inspect();
        if let Some(position) = state.selected {
            let key = if state.screen == Screen::Accounts {
                state
                    .visible()
                    .get(position)
                    .map(|index| Sesh::account_row_key(&state.data.accounts[*index].account_id))
            } else {
                Some(format!("account-{position}"))
            };
            if let Some(key) = key {
                tx.scroll_into_view(key);
            }
        }
        return true;
    }
    false
}

fn main() {
    updater_install::maybe_run_apply_update_from_args();
    launch_trace::init();
    rune::prewarm_gpu();
    rune::fast_exit(window_state::finish);
    let preview = std::env::args().any(|argument| argument == "--preview");
    let preload = (!preview).then(sdk::start_preload);
    let saved = window_state::load();
    launch_trace::mark("sesh.window_state.loaded");
    let size = saved
        .map(|state| (state.width.max(960.), state.height.max(620.)))
        .unwrap_or((1200., 780.));
    let mut app = App::new(AppSpec {
        min_size: Some((960., 620.)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("expanded", ui::preview),
            ("authenticated", ui::preview_authenticated),
            ("large", |s| {
                ui::preview_authenticated(s);
                s.data.accounts = (0..1000)
                    .map(|index| Account {
                        account_id: format!("{index:012}"),
                        name: format!("Account {index:04}"),
                        roles: vec!["AdministratorAccess".into(), "ReadOnlyAccess".into()],
                        roles_loaded: true,
                        group: Some(format!("Group {:02}", index / 100)),
                        ..Default::default()
                    })
                    .collect();
                s.selected = Some(0);
                s.account = s.data.accounts.first().cloned();
                s.rebuild_index();
            }),
            ("session-form", |s| {
                ui::preview(s);
                s.dispatch(Command::NewSession, &mut Tx::default());
            }),
            ("commands", |s| {
                ui::preview_authenticated(s);
                s.palette = true;
            }),
            ("translucent", |s| {
                ui::preview_authenticated(s);
                s.appearance.translucency = 10.;
            }),
            ("light", |s| {
                ui::preview_authenticated(s);
                s.appearance.mode = "light".into();
            }),
            ("credentials-selected", |s| {
                ui::preview_authenticated(s);
                let mut credential = s.data.credentials[0].clone();
                credential.profile_name = "security-read-only".into();
                credential.role_name = "ReadOnlyAccess".into();
                s.data.credentials.push(credential);
                s.rebuild_index();
                s.screen = Screen::Credentials;
                s.selected = Some(0);
                s.account = None;
                s.marked_credentials = s
                    .data
                    .credentials
                    .iter()
                    .map(Sesh::credential_key)
                    .collect();
            }),
            ("folded", |s| {
                ui::preview(s);
                s.appearance.sidebar_visible = false;
            }),
            ("settings", |s| {
                ui::preview(s);
                s.screen = Screen::Settings;
            }),
            ("update", |s| {
                ui::preview_authenticated(s);
                s.screen = Screen::Settings;
                s.updates.checked = true;
                s.updates.available = Some(update::Release {
                    version: "9.9.9".into(),
                    url: "https://github.com/elva-labs/awsesh/releases".into(),
                    command: None,
                });
            }),
            ("credentials", |s| {
                ui::preview_authenticated(s);
                s.screen = Screen::Credentials;
                s.account = None;
                s.selected = Some(0);
            }),
        ],
        families: ("system-ui, Inter", "ui-monospace"),
        ..AppSpec::new("Sesh", size, Sesh::default, ui::view)
    })
    .init(move || {
        let mut state = Sesh {
            initial_width: size.0,
            ..Default::default()
        };
        if preview {
            ui::preview(&mut state);
        } else if let Some(handle) = preload
            && let Ok(preloaded) = handle.join()
        {
            state.apply_preloaded(preloaded);
        }
        state
    })
    .chrome(rune::Chrome {
        full_size_content: true,
        traffic_lights: Some((18., 14.)),
        drag_regions: true,
    })
    .titlebar(rune::Titlebar::new(40.))
    .transparent(true)
    .on_window_event(on_window_event)
    .on_window_geometry(on_window_geometry)
    .maximized(saved.is_some_and(|state| state.maximized))
    .standard_menus()
    .on_close(|state, _| {
        if !state.preview
            && let Some(window) = &state.window
        {
            window_state::save(window);
        }
    });
    app = platform::menus(app);
    let handle = app.handle();
    if let Some(saved) = saved {
        handle.set_position((saved.x.round() as i32, saved.y.round() as i32));
    }
    let ready_handle = handle.clone();
    let drawn_handle = handle.clone();
    app = app
        .on_window(move |window| {
            launch_trace::mark("sesh.on_window");
            platform::configure_window(window);
            window_state::restore_visible(window);
            let native = window.clone();
            let application = handle.clone();
            handle.update_if(move |state, _| {
                state.window = Some(native);
                state.application = Some(application);
                if !state.appearance.shortcuts.is_empty() {
                    state.update_menus();
                }
                false
            });
        })
        .on_ready(move |_| {
            if launch_trace::on_ready() {
                ready_handle.quit();
                return;
            }
            ready_handle.update_if(move |state, tx| state.start_deferred_background_work(tx));
        });
    if launch_trace::enabled() {
        app = app
            .on_frame_encoded(launch_trace::on_frame_encoded)
            .on_frame_drawn(move |runtime| {
                if launch_trace::on_frame_drawn(runtime) {
                    drawn_handle.quit();
                }
            });
    }
    launch_trace::mark("sesh.app.configured");
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sso_short_names_without_rewriting_urls() {
        for (input, expected) in [
            ("  my-org  ", "https://my-org.awsapps.com/start"),
            ("my_org", "https://my_org.awsapps.com/start"),
            (
                "https://example.awsapps.com/start",
                "https://example.awsapps.com/start",
            ),
            (
                "https://start.cn-north-1.home.awsapps.cn/directory/example#/",
                "https://start.cn-north-1.home.awsapps.cn/directory/example#/",
            ),
            ("http://example.com", "http://example.com"),
            ("invalid name", "invalid name"),
            ("", ""),
        ] {
            assert_eq!(sso_start_url(input), expected);
        }
    }

    #[test]
    fn arranges_pinned_grouped_and_remaining_accounts() {
        let account = |pinned, group: Option<&str>| Account {
            pinned,
            group: group.map(Into::into),
            ..Default::default()
        };
        let accounts = [
            account(true, Some("prod")),
            account(false, None),
            account(false, Some("dev")),
            account(false, Some("prod")),
        ];
        assert_eq!(
            sections(&accounts, vec![0, 1, 2, 3], &[], false),
            vec![
                Entry::Heading {
                    group: None,
                    count: 1,
                    collapsed: false
                },
                Entry::Account(0),
                Entry::Heading {
                    group: Some("dev".into()),
                    count: 1,
                    collapsed: false
                },
                Entry::Account(2),
                Entry::Heading {
                    group: Some("prod".into()),
                    count: 1,
                    collapsed: false
                },
                Entry::Account(3),
                Entry::Heading {
                    group: Some("".into()),
                    count: 1,
                    collapsed: false
                },
                Entry::Account(1),
            ]
        );
        assert!(!sections(&accounts, vec![2], &["dev".into()], false).contains(&Entry::Account(2)));
        assert!(sections(&accounts, vec![2], &["dev".into()], true).contains(&Entry::Account(2)));
    }

    #[test]
    fn validates_shortcut_overrides_and_replaces_bindings() -> anyhow::Result<()> {
        for (id, key) in [
            ("unknown", "alt-f"),
            ("search", "a"),
            ("search", "cmd"),
            ("search", "cmd-invalid"),
            ("search", "cmd-\0"),
            ("search", "cmd-f cmd-k"),
            ("search", "mod+q"),
            ("search", "mod+r"),
        ] {
            assert!(
                platform::validate_shortcuts(&BTreeMap::from([(id.into(), key.into())])).is_err(),
                "{key}"
            );
        }
        assert!(
            platform::validate_shortcuts(&BTreeMap::from([("search".into(), "mod+f".into())]))?
                .is_empty()
        );
        assert!(
            platform::validate_shortcuts(&BTreeMap::from([("search".into(), "f8".into())])).is_ok()
        );
        assert_eq!(
            platform::shortcut_label("search", &BTreeMap::from([("search".into(), "".into())])),
            "Unassigned"
        );
        Ok(())
    }

    #[test]
    fn completed_save_does_not_close_a_replacement_form() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        runtime.update(|state, tx| {
            state.dispatch(Command::NewSession, tx);
            if let Some(form) = &mut state.form {
                form.fields[0].1 = TextEdit::new("First session");
            }
            state.dispatch(Command::Confirm, tx);
        });
        let request = runtime
            .state
            .requests
            .back()
            .cloned()
            .expect("Submitted form");
        runtime.update(|state, tx| {
            state.dispatch(Command::Cancel, tx);
            state.dispatch(Command::NewSession, tx);
            if let Some(form) = &mut state.form { form.fields[0].1 = TextEdit::new("Replacement draft"); }
            state.receive(Response { request, result: Ok(json!({
                "sessions": [{"name": "First session", "startUrl": "https://example.awsapps.com/start",
                    "ssoRegion": "eu-north-1", "defaultRegion": "eu-north-1", "authenticated": false}],
                "accounts": [], "credentials": [], "collapsedGroups": []
            })) }, tx);
        });
        assert_eq!(
            runtime
                .state
                .form
                .as_ref()
                .expect("Replacement form remains open")
                .fields[0]
                .1
                .text,
            "Replacement draft"
        );
        assert!(
            runtime
                .state
                .form
                .as_ref()
                .expect("Replacement form")
                .submission
                .is_none()
        );
    }

    #[test]
    fn selected_accounts_are_moved_together() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        state.data.accounts[0].pinned = true;
        state.data.accounts[1].group = Some("Prod".into());
        state.rebuild_index();
        state.marked = BTreeSet::from([
            state.data.accounts[2].account_id.clone(),
            state.data.accounts[3].account_id.clone(),
        ]);
        let ids: Vec<_> = state.marked.iter().cloned().collect();
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        assert!(runtime.find("bulk-inspector").is_some());
        runtime.update(|state, tx| state.dispatch(Command::SetGroup(Some("Prod".into())), tx));
        let requests: Vec<_> = runtime
            .state
            .requests
            .iter()
            .filter(|request| request.operation == "setAccountGroup")
            .collect();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| {
            ids.contains(&request.args["accountId"].as_str().unwrap_or("").to_owned())
        }));
        assert!(
            requests
                .iter()
                .all(|request| request.args["group"] == "Prod")
        );
        runtime.update(|state, tx| {
            state.requests.clear();
            state.dispatch(Command::NewGroup, tx);
            if let Some(form) = &mut state.form {
                form.fields[0].1 = TextEdit::new("Dev");
            }
            state.dispatch(Command::Confirm, tx);
        });
        assert_eq!(runtime.state.requests.len(), 2);
        assert!(
            runtime
                .state
                .requests
                .iter()
                .all(|request| request.args["group"] == "Dev")
        );
        let last = runtime.state.requests.back().expect("Last account saves");
        assert_eq!(
            runtime.state.form.as_ref().expect("Bulk form").submission,
            Some(last.id)
        );
        runtime.update(|state, tx| state.dispatch(Command::Cancel, tx));
        assert_eq!(
            runtime.state.marked.len(),
            2,
            "Escape closes the form first"
        );
        runtime.update(|state, tx| state.dispatch(Command::Cancel, tx));
        assert!(
            runtime.state.marked.is_empty(),
            "Escape then clears the selection"
        );
    }

    #[test]
    fn dragging_accounts_moves_them_between_sections() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        state.data.accounts[0].pinned = true;
        state.data.accounts[1].group = Some("Prod".into());
        let id = state.data.accounts[2].account_id.clone();
        state.rebuild_index();
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        let (x, y) = runtime
            .find(&Sesh::account_row_key(&id))
            .expect("Ungrouped row");
        let (target_x, target_y) = runtime.find("heading-group:Prod").expect("Prod heading");
        runtime.pointer_down(x, y);
        runtime.frame(1. / 60.);
        runtime.pointer_move(x, y + 8.);
        runtime.frame(1. / 60.);
        runtime.pointer_move(target_x, target_y);
        runtime.frame(1. / 60.);
        assert!(
            runtime
                .state
                .dragging
                .as_ref()
                .is_some_and(|drag| drag.active)
        );
        assert!(runtime.find("account-drag").is_some());
        runtime.pointer_up(target_x, target_y);
        runtime.frame(1. / 60.);
        let request = runtime
            .state
            .requests
            .iter()
            .find(|request| request.operation == "setAccountGroup")
            .expect("Group move requested");
        assert_eq!(request.args["accountId"], id);
        assert_eq!(request.args["group"], "Prod");
        assert!(runtime.state.dragging.is_none());
    }

    #[test]
    fn sidebar_folds_under_stationary_native_control_clearance_and_reverses() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.set_titlebar_inset(78.);
        runtime.frame(0.);
        let before = runtime
            .presented("native-control-clearance")
            .expect("Native clearance")
            .0;
        let initial = runtime.presented("sidebar-viewport").expect("Sidebar").0[2];
        let (x, y) = runtime.find("toolbar-sidebar").expect("Sidebar toggle");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        for _ in 0..5 {
            runtime.frame(1. / 60.);
        }
        let middle = runtime.presented("sidebar-viewport").expect("Sidebar").0[2];
        let account_left = runtime.presented("account-list").expect("Account pane").0[0];
        assert!(
            (account_left - middle).abs() <= 1.1,
            "Account pane tracks the sidebar edge: {account_left} / {middle}"
        );
        assert!(
            middle > 0. && middle < initial,
            "Sidebar transitions rather than disappearing"
        );
        assert_eq!(
            runtime
                .presented("native-control-clearance")
                .expect("Native clearance")
                .0,
            before
        );
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        for _ in 0..60 {
            runtime.frame(1. / 60.);
        }
        assert!(
            (runtime.presented("sidebar-viewport").expect("Sidebar").0[2] - initial).abs() < 0.1
        );
        assert_eq!(
            runtime
                .presented("native-control-clearance")
                .expect("Native clearance")
                .0,
            before
        );
    }

    #[test]
    fn search_and_command_palette_route_keyboard_input() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.on_key = Some(on_key);
        runtime.frame(0.);
        let modifiers = rune::Mods {
            cmd: true,
            logo: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        };
        runtime.key(KeyEvent {
            key: Key::Command('f'),
            mods: modifiers,
        });
        runtime.frame(1. / 60.);
        runtime.key(Key::Text("missing account".into()).into());
        runtime.frame(1. / 60.);
        assert_eq!(runtime.state.search.text, "missing account");
        assert!(runtime.state.visible().is_empty());
        runtime.key(KeyEvent {
            key: Key::Command('k'),
            mods: modifiers,
        });
        runtime.frame(1. / 60.);
        assert!(runtime.state.palette);
        runtime.key(Key::Text("settings".into()).into());
        runtime.frame(1. / 60.);
        assert_eq!(runtime.state.command_search.text, "settings");
        runtime.key(Key::Enter.into());
        runtime.frame(1. / 60.);
        assert!(runtime.state.screen == Screen::Settings);
        assert!(!runtime.state.palette);
        assert_eq!(
            runtime.presented("settings").expect("Settings screen").1,
            1.
        );
        assert!(runtime.presented("account-list").is_none());
    }

    #[test]
    fn no_op_drag_preserves_account_selection() {
        for outside in [false, true] {
            let mut state = Sesh::default();
            ui::preview(&mut state);
            state.marked = state
                .data
                .accounts
                .iter()
                .take(2)
                .map(|account| account.account_id.clone())
                .collect();
            state.selected = Some(0);
            state.account = state.data.accounts.first().cloned();
            let expected = state.marked.clone();
            let mut runtime = rune::Runtime::new(
                state,
                ui::view,
                (1200., 780.),
                rune::Env {
                    system_dark: true,
                    scale: 1.,
                },
            );
            runtime.frame(0.);
            let key = Sesh::account_row_key(&runtime.state.data.accounts[0].account_id);
            let (x, y) = runtime.find(&key).expect("Account row");
            runtime.pointer_down(x, y);
            runtime.frame(1. / 60.);
            runtime.pointer_move(x + 8., y + 8.);
            runtime.frame(1. / 60.);
            let target = if outside { (20., 400.) } else { (x, y) };
            runtime.pointer_move(target.0, target.1);
            runtime.frame(1. / 60.);
            runtime.pointer_up(target.0, target.1);
            runtime.frame(1. / 60.);
            assert_eq!(runtime.state.marked, expected);
            assert_eq!(runtime.state.selected, Some(0));
            assert!(runtime.state.requests.is_empty());
        }
    }

    #[test]
    fn bulk_credential_removal_uses_complete_identity_and_stops_on_failure() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.screen = Screen::Credentials;
        let mut second = state.data.credentials[0].clone();
        second.profile_name = "read-only".into();
        second.session_name = "Elva".into();
        second.role_name = "ReadOnlyAccess".into();
        state.data.credentials.push(second);
        state.rebuild_index();
        state.marked_credentials = state
            .data
            .credentials
            .iter()
            .map(Sesh::credential_key)
            .collect();
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        assert_eq!(runtime.presented("account-1").unwrap().0[3], 36.);

        let (x, y) = runtime.find("account-1").expect("Credential row");
        runtime.secondary_down(x, y);
        runtime.secondary_up(x, y);
        runtime.frame(1. / 60.);
        runtime.update(|state, tx| {
            let (_, clear) = state
                .context_menu
                .as_ref()
                .unwrap()
                .items
                .iter()
                .find(|(label, _)| label == "Clear credential…")
                .unwrap()
                .clone();
            state.dispatch(clear, tx);
            assert_eq!(state.form.as_ref().unwrap().args["profile"], "read-only");
            assert!(state.requests.is_empty(), "Confirmation is required");
            state.dispatch(Command::Cancel, tx);
        });
        runtime.frame(1. / 60.);
        assert!(runtime.elements().iter().any(|element| {
            element.key.as_deref() == Some("clear-selected-credentials")
                && element.path.contains("inspector-pane")
        }));
        let (x, y) = runtime.find("clear-selected-credentials").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        runtime.update(|state, tx| {
            assert!(state.requests.is_empty(), "Confirmation is required");
            state.dispatch(Command::Confirm, tx);
        });
        assert_eq!(runtime.state.requests.len(), 2);
        let first = runtime.state.requests.pop_front().expect("First profile");
        assert_eq!(first.args["profile"], "security-management");
        let second = runtime.state.requests.back().expect("Second profile");
        assert_eq!(second.args["name"], "Elva");
        assert_eq!(second.args["profile"], "read-only");
        assert_eq!(second.args["role"], "ReadOnlyAccess");
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request: first,
                    result: Err("Credential file unavailable".into()),
                },
                tx,
            )
        });
        assert!(runtime.state.requests.is_empty());
        assert!(
            runtime
                .state
                .form
                .as_ref()
                .is_some_and(|form| form.submission.is_none())
        );
        assert!(runtime.state.error);
    }

    #[test]
    fn renew_credential_precedes_clear_and_targets_the_selected_profile() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.screen = Screen::Credentials;
        state.selected = Some(0);
        state.data.session = Some("Elva".into());
        state.data.credentials[0].profile_name = "team-admin".into();
        state.rebuild_index();
        let mut runtime =
            rune::Runtime::new(state, ui::view, (1200., 780.), rune::Env::new(false, 1.));
        runtime.frame(0.);
        let renew = runtime.presented("renew-credential").unwrap().0;
        let clear = runtime.presented("remove-credential").unwrap().0;
        assert!(renew[1] + renew[3] <= clear[1]);
        let (x, y) = runtime.find("renew-credential").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        let request = runtime.state.requests.back().unwrap();
        assert_eq!(request.operation, "renewCredential");
        assert_eq!(
            request.args,
            json!({
                "name": "Donedev",
                "accountId": "365474014391",
                "role": "AdministratorAccess",
                "profile": "team-admin",
            })
        );
    }

    #[test]
    fn inspector_values_copy_without_changing_credentials() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.screen = Screen::Credentials;
        state.selected = Some(0);
        let clipboard = rune::clipboard::memory();
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.use_clipboard(&clipboard);
        runtime.set_titlebar_inset(78.);
        runtime.frame(0.);
        let heading = runtime
            .presented("inspector-heading")
            .expect("Inspector heading")
            .0;
        assert!(heading[1] < 1. && heading[3] <= 40.);
        for (key, expected) in [
            ("copy-credential-profile", "security-management"),
            ("copy-credential-name", "Management"),
            ("copy-credential-account", "365474014391"),
            ("copy-credential-role", "AdministratorAccess"),
            ("copy-credential-session", "Donedev"),
            ("copy-credential-region", "eu-north-1"),
        ] {
            let (x, y) = runtime.find(key).expect("Copyable value");
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(1. / 60.);
            assert_eq!(
                clipboard.text().map(|text| text.to_string()).as_deref(),
                Some(expected)
            );
        }
        assert!(runtime.state.requests.is_empty());
        let (x, y) = runtime
            .find("clear-credential-selection")
            .expect("Clear selection");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert!(runtime.state.selected_credentials().is_empty());
        assert_eq!(runtime.state.data.credentials.len(), 1);
        assert!(runtime.state.requests.is_empty());
        assert!(runtime.elements().iter().any(|element| {
            element.key.as_deref() == Some("clear-all-credentials")
                && element.path.contains("inspector-pane")
        }));
        let (x, y) = runtime.find("clear-all-credentials").expect("Clear all");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert_eq!(
            runtime.state.form.as_ref().map(|form| form.operation),
            Some("clearAllCredentials")
        );
        assert!(
            runtime.state.requests.is_empty(),
            "Confirmation is required"
        );
        runtime.update(|state, tx| state.dispatch(Command::Cancel, tx));
        runtime.update(|state, _| {
            state.screen = Screen::Accounts;
            state.selected = Some(3);
            state.account = state.data.accounts.get(3).cloned();
        });
        runtime.frame(1. / 60.);
        for (key, expected) in [
            ("copy-account-name", "Management"),
            ("copy-account-id", "365474014391"),
        ] {
            let (x, y) = runtime.find(key).expect("Copyable account metadata");
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(1. / 60.);
            assert_eq!(
                clipboard.text().map(|text| text.to_string()).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn selected_account_inspector_keeps_its_layout_while_roles_load() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        let fields = ["role-trigger", "region", "profile", "set-credentials"];
        let ready = fields.map(|key| runtime.presented(key).expect(key).0);
        let account_id = "258109618380";
        let (x, y) = runtime
            .find(&Sesh::account_row_key(account_id))
            .expect("Galleri account row");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert!(runtime.elements().iter().any(|element| {
            element.key.as_deref() == Some("copy-account-name")
                && element.label.as_deref() == Some("Copy Galleri")
        }));
        assert!(!runtime.elements().iter().any(|element| {
            element
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Loading roles"))
        }));
        assert_eq!(
            fields.map(|key| runtime.presented(key).expect(key).0),
            ready
        );
        let request = requests.try_recv().expect("Role request");
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request,
                    result: Err("Could not load roles".into()),
                },
                tx,
            );
        });
        runtime.frame(1. / 60.);
        assert!(runtime.elements().iter().any(|element| {
            element.role == "button" && element.label.as_deref() == Some("Retry loading roles")
        }));
        assert_eq!(
            fields.map(|key| runtime.presented(key).expect(key).0),
            ready
        );
        let (x, y) = runtime.find("role-trigger").expect("Retry role loading");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        let retry = requests.try_recv().expect("Retry role request");
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request: retry,
                    result: Ok(json!({
                        "sessions": [{
                            "name": "Donedev", "startUrl": "", "ssoRegion": "",
                            "defaultRegion": "", "authenticated": true
                        }],
                        "session": "Donedev",
                        "accounts": [{
                            "accountId": account_id, "name": "Galleri",
                            "roles": ["ReadOnlyAccess"], "rolesLoaded": true,
                            "profiles": {}, "pinned": false
                        }],
                        "collapsedGroups": [], "credentials": []
                    })),
                },
                tx,
            );
        });
        runtime.frame(1. / 60.);
        assert!(runtime.elements().iter().any(|element| {
            element.text.as_deref() == Some("ReadOnlyAccess")
                && element.path.contains("inspector-pane")
        }));
        assert_eq!(
            fields.map(|key| runtime.presented(key).expect(key).0),
            ready
        );
        let (x, y) = runtime.find("generate-profile").expect("Generate profile");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert_eq!(runtime.state.profile.text, "galleri-readonlyaccess");
        runtime.update(|state, _| state.flush_preferences());
        let saved = requests.try_recv().expect("Profile preference request");
        assert_eq!(saved.operation, "setProfile");
        assert_eq!(saved.args["profile"], "galleri-readonlyaccess");
    }

    #[test]
    fn update_launch_confirmation_does_not_depend_on_workspace_startup() {
        for result in [
            Err("WSL workspace unavailable".into()),
            Ok(json!({"sessions": "invalid"})),
        ] {
            let mut state = Sesh::default();
            let mut tx = Tx::default();
            let (workflow, requests) = mpsc::channel();
            let (responses, receiver) = mpsc::channel();
            state.sender = Some(workflow);
            assert!(!state.updates.confirm_startup(false, true));

            state.request("desktopStartup", json!({}));
            let request = requests.try_recv().unwrap();
            responses
                .send(SdkMessage::Response(Response { request, result }))
                .unwrap();
            responses
                .send(SdkMessage::Update(update::Event::Ready))
                .unwrap();
            state.receiver = Some(receiver);
            poll(&mut state, 1., &mut tx);

            assert!(state.error);
            assert!(!state.initialized);
            assert!(!state.updates.confirm_startup(true, true));
            assert!(!state.updates.confirm_startup(false, false));
            assert!(state.updates.confirm_startup(false, true));
            assert!(!state.updates.confirm_startup(false, true));
        }
    }

    #[test]
    fn update_checks_offer_and_install_releases_from_background_replies() {
        let mut state = Sesh::default();
        let mut tx = Tx::default();
        let (workflow, workflow_requests) = mpsc::channel();
        let (updates, requests) = mpsc::channel();
        state.sender = Some(workflow);
        state.updates.sender = Some(updates);
        state.request("snapshot", json!({}));
        assert_eq!(workflow_requests.try_recv().unwrap().operation, "snapshot");

        state.clock = 1.;
        state.poll_updates(&mut tx);
        assert!(requests.try_recv().is_err());
        state.clock = 6.;
        state.poll_updates(&mut tx);
        let check = requests.try_recv().unwrap();
        assert_eq!(check.operation, update::Operation::Check);
        assert_eq!(state.updates.status(), "Checking for updates…");
        assert!(state.busy());
        state.poll_updates(&mut tx);
        assert!(requests.try_recv().is_err());

        state.update_event(
            check.id,
            update::Response::Checked(Err(anyhow::anyhow!("offline"))),
        );
        assert!(!state.error);
        assert!(state.message.is_empty());
        assert!(state.updates.can_check());

        state.dispatch(Command::CheckForUpdates, &mut tx);
        let check = requests.try_recv().unwrap();
        state.update_event(
            check.id,
            update::Response::Checked(Ok(updater_release::Check {
                supported: true,
                available: false,
                version: Some(update::VERSION.into()),
                url: Some("https://github.com/elva-labs/awsesh/releases/tag/v1.0.0".into()),
                command: None,
            })),
        );
        assert_eq!(state.message, "Sesh is up to date");
        assert!(state.updates.available.is_none());

        state.dispatch(Command::CheckForUpdates, &mut tx);
        let check = requests.try_recv().unwrap();
        state.update_event(
            check.id,
            update::Response::Checked(Ok(updater_release::Check {
                supported: true,
                available: true,
                version: Some("9.9.9".into()),
                url: Some("https://github.com/elva-labs/awsesh/releases/tag/v9.9.9".into()),
                command: None,
            })),
        );
        assert_eq!(state.updates.status(), "Sesh 9.9.9 is available");
        assert!(state.commands().iter().any(|(label, command)| {
            label == "Update to Sesh 9.9.9 and restart" && matches!(command, Command::InstallUpdate)
        }));

        state.dispatch(Command::InstallUpdate, &mut tx);
        assert!(requests.try_recv().is_err());
        state.dispatch(Command::Cancel, &mut tx);
        assert!(requests.try_recv().is_err());
        state.dispatch(Command::InstallUpdate, &mut tx);
        state.dispatch(Command::Confirm, &mut tx);
        let install = requests.try_recv().unwrap();
        assert_eq!(
            install.operation,
            update::Operation::Install("9.9.9".into())
        );
        assert!(state.busy());
        assert!(state.updates.installing());
        state.dispatch(Command::InstallUpdate, &mut tx);
        state.dispatch(Command::CheckForUpdates, &mut tx);
        assert!(requests.try_recv().is_err());

        state.update_event(install.id, update::Response::Installed(Ok(())));
        assert!(state.updates.restarting);
        state.clock = 15.;
        assert!(!state.poll_updates(&mut tx));
        state.clock = 16.;
        assert!(state.poll_updates(&mut tx));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn package_managed_updates_copy_the_command_instead_of_installing() {
        let mut state = Sesh::default();
        let mut tx = Tx::default();
        let (sender, requests) = mpsc::channel();
        state.updates.sender = Some(sender);

        state.dispatch(Command::CheckForUpdates, &mut tx);
        let check = requests.try_recv().unwrap();
        state.update_event(
            check.id,
            update::Response::Checked(Ok(updater_release::Check {
                supported: true,
                available: true,
                version: Some("9.9.9".into()),
                url: Some("https://github.com/elva-labs/awsesh/releases/tag/v9.9.9".into()),
                command: Some("scoop update awsesh-desktop".into()),
            })),
        );
        assert_eq!(
            state.updates.status(),
            "Sesh 9.9.9 is available. Update with: scoop update awsesh-desktop"
        );
        assert!(state.commands().iter().any(|(label, command)| {
            label == "Copy the Sesh 9.9.9 update command"
                && matches!(command, Command::InstallUpdate)
        }));

        state.dispatch(Command::InstallUpdate, &mut tx);
        assert!(requests.try_recv().is_err());
        assert!(!state.updates.installing());
        assert!(state.message.contains("scoop update awsesh-desktop"));
    }

    #[test]
    fn failed_update_installs_report_the_error_and_can_be_retried() {
        let mut state = Sesh::default();
        let mut tx = Tx::default();
        let (sender, requests) = mpsc::channel();
        state.updates.sender = Some(sender);
        state.updates.available = Some(update::Release {
            version: "9.9.9".into(),
            url: "https://github.com/elva-labs/awsesh/releases/tag/v9.9.9".into(),
            command: None,
        });

        state.dispatch(Command::InstallUpdate, &mut tx);
        state.dispatch(Command::Confirm, &mut tx);
        let install = requests.try_recv().unwrap();
        state.update_event(
            install.id,
            update::Response::Installed(Err(anyhow::anyhow!("checksum mismatch"))),
        );
        assert!(state.error);
        assert_eq!(
            state.message,
            "Cannot install the update: checksum mismatch"
        );
        assert!(!state.updates.installing());

        state.dispatch(Command::InstallUpdate, &mut tx);
        drop(requests);
        state.dispatch(Command::Confirm, &mut tx);
        assert!(state.error);
        assert_eq!(state.message, "Update worker stopped. Restart Sesh.");
        assert!(!state.updates.installing());
        assert!(!state.updates.restarting);
    }

    #[test]
    fn cached_accounts_remain_visible_until_revalidation_succeeds() {
        let mut state = Sesh::default();
        let mut tx = Tx::default();
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        state.initialized = true;
        state.data.session = Some("Example".into());
        state.screen = Screen::Accounts;
        let snapshot = |name| {
            json!({
                "session": "Example", "sessions": [{
                    "name": "Example", "startUrl": "https://example.awsapps.com/start",
                    "ssoRegion": "eu-north-1", "defaultRegion": "eu-north-1", "authenticated": true
                }],
                "accounts": [{
                    "accountId": "123456789012", "name": name, "roles": [],
                    "rolesLoaded": true, "profiles": {}, "pinned": false
                }],
                "collapsedGroups": [], "credentials": []
            })
        };
        let mut respond = |state: &mut Sesh, operation, result| {
            let request = requests.try_recv().unwrap();
            assert_eq!(request.operation, operation);
            state.receive(Response { request, result }, &mut tx);
        };
        state.request("selectSession", json!({"name": "Example"}));
        respond(&mut state, "selectSession", Ok(snapshot("Cached")));
        assert_eq!(state.data.accounts[0].name, "Cached");
        assert!(!state.busy());

        let failed = requests.try_recv().unwrap();
        assert_eq!(failed.operation, "revalidateAccounts");
        state.account_refresh_event(sdk::RefreshEvent(
            failed.id,
            Err(anyhow::anyhow!("Service unavailable")),
        ));
        assert_eq!(state.data.accounts[0].name, "Cached");
        assert!(!state.error);

        state.refresh_accounts("Example".into(), false);
        let previous = requests.try_recv().unwrap();
        state.refresh_accounts("Example".into(), true);
        let refresh = requests.try_recv().unwrap();
        state.account_refresh_event(sdk::RefreshEvent(
            previous.id,
            Err(anyhow::anyhow!("Obsolete account refresh")),
        ));
        assert!(!state.error);
        assert!(requests.try_recv().is_err());

        state.request("snapshot", json!({"name": "Example"}));
        respond(&mut state, "snapshot", Ok(snapshot("Cached")));
        assert_eq!(state.data.accounts[0].name, "Cached");
        state.account_refresh_event(sdk::RefreshEvent(refresh.id, Ok(Value::Null)));
        respond(&mut state, "snapshot", Ok(snapshot("Updated")));
        assert_eq!(state.data.accounts[0].name, "Updated");
    }

    #[test]
    fn returning_to_accounts_restores_the_inspector_before_the_sdk_responds() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let mut runtime =
            rune::Runtime::new(state, ui::view, (1200., 780.), rune::Env::new(true, 1.));
        runtime.frame(0.);
        let id = runtime.state.data.accounts[3].account_id.clone();
        runtime.update(|state, tx| {
            state.select_account(state.account_position(&id).unwrap(), tx);
            state.dispatch(Command::SelectRole("ReadOnlyAccess".into()), tx);
        });
        for (destination, return_command) in [
            (Command::Settings, Command::Session("Donedev".into())),
            (Command::Credentials, Command::Accounts),
            (Command::AccessSets, Command::Session("Donedev".into())),
        ] {
            runtime.update(|state, tx| state.dispatch(destination, tx));
            runtime.frame(1. / 60.);
            assert!(runtime.presented("copy-account-name").is_none());
            runtime.update(|state, tx| state.dispatch(return_command, tx));
            runtime.frame(1. / 60.);
            assert_eq!(runtime.state.account.as_ref().unwrap().account_id, id);
            assert_eq!(runtime.state.selected, runtime.state.account_position(&id));
            assert_eq!(runtime.state.role.as_deref(), Some("ReadOnlyAccess"));
            assert!(runtime.presented("copy-account-name").is_some());
        }
        let requests: Vec<_> = requests
            .try_iter()
            .map(|request| request.operation)
            .collect();
        assert_eq!(requests, ["revalidateAccounts", "snapshot"]);
    }

    #[test]
    fn organization_switches_show_complete_cached_data_or_keep_the_current_page() {
        let mut state = Sesh::default();
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let mut runtime =
            rune::Runtime::new(state, ui::view, (1200., 780.), rune::Env::new(true, 1.));
        let sessions = json!(["First", "Second", "Uncached"].map(|name| json!({
            "name": name, "authenticated": true, "startUrl": "", "ssoRegion": "", "defaultRegion": ""
        })));
        let account = |id, name| {
            json!({
                "accountId": id, "name": name, "roles": ["Admin"], "rolesLoaded": true,
                "profiles": {}, "pinned": false,
            })
        };
        runtime.update(|state, _| state.request("desktopStartup", json!({})));
        let startup = requests.try_recv().unwrap();
        runtime.update(|state, tx| state.receive(Response {
            request: startup,
            result: Ok(json!({
                "sessions": sessions, "accounts": [], "collapsedGroups": [], "credentials": [],
                "lastSession": "First", "accessSets": [],
                "accountViews": {
                    "First": {"accounts": [account("000000000001", "First account")], "collapsedGroups": []},
                    "Second": {"accounts": [
                        account("000000000002", "Second account"),
                        account("000000000003", "Another account")
                    ], "collapsedGroups": []}
                }
            })),
        }, tx));
        runtime.frame(0.);
        let initial_request = requests.try_recv().unwrap();
        let expect_toolbar = |runtime: &rune::Runtime<Sesh>, title, count| {
            let elements = runtime.elements();
            for value in [title, count] {
                assert!(
                    elements.iter().any(|element| {
                        element.path.contains("organization-toolbar")
                            && element.text.as_deref() == Some(value)
                    }),
                    "Missing toolbar text: {value}"
                );
            }
        };
        expect_toolbar(&runtime, "First", "1 account");

        runtime.update(|state, tx| state.dispatch(Command::Session("Second".into()), tx));
        runtime.frame(1. / 60.);
        expect_toolbar(&runtime, "Second", "2 accounts");
        assert_eq!(
            runtime.state.account.as_ref().unwrap().name,
            "Second account"
        );

        runtime.update(|state, tx| state.dispatch(Command::Session("Uncached".into()), tx));
        runtime.frame(1. / 60.);
        expect_toolbar(&runtime, "Second", "2 accounts");
        let refresh = requests.try_recv().unwrap();
        assert_eq!(refresh.operation, "revalidateAccounts");
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request: initial_request,
                    result: Ok(json!({
                        "sessions": sessions, "session": "First",
                        "accounts": [account("000000000001", "First account")],
                        "collapsedGroups": [], "credentials": [],
                    })),
                },
                tx,
            );
            state.account_refresh_event(sdk::RefreshEvent(refresh.id, Ok(Value::Null)));
        });
        let second_request = requests.try_recv().unwrap();
        runtime.update(|state, tx| state.receive(Response {
            request: second_request,
            result: Ok(json!({
                "sessions": sessions, "session": "Second",
                "accounts": [account("000000000002", "Second account"), account("000000000003", "Another account")],
                "collapsedGroups": [], "credentials": [],
            })),
        }, tx));
        assert_eq!(requests.try_recv().unwrap().operation, "revalidateAccounts");
        let switch = requests.try_recv().unwrap();
        runtime.frame(1. / 60.);
        expect_toolbar(&runtime, "Second", "2 accounts");
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request: switch,
                    result: Ok(json!({
                        "sessions": sessions, "session": "Uncached",
                        "accounts": [account("000000000004", "Fresh account")],
                        "collapsedGroups": [], "credentials": [],
                    })),
                },
                tx,
            )
        });
        runtime.frame(1. / 60.);
        expect_toolbar(&runtime, "Uncached", "1 account");
        assert_eq!(
            runtime.state.account.as_ref().unwrap().name,
            "Fresh account"
        );
    }

    #[test]
    fn opening_access_sets_waits_for_real_rows_when_there_is_no_cache() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.preview = false;
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let tx = &mut Tx::default();
        state.dispatch(Command::AccessSets, tx);
        assert!(state.screen == Screen::Accounts);
        let request = requests.try_recv().unwrap();
        assert_eq!(request.operation, "listAccessSets");
        state.receive(
            Response {
                request,
                result: Ok(json!([{"name":"operations", "profiles":[]}])),
            },
            tx,
        );
        assert!(state.screen == Screen::AccessSets);
        assert_eq!(
            state.access_sets.visible().next().unwrap().name,
            "operations"
        );
    }

    #[test]
    fn access_set_toolbar_keeps_its_title_count_and_actions_visible() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.screen = Screen::AccessSets;
        state.access_sets.selected = Some("operations".into());
        state.appearance.sidebar_visible = false;
        state.access_sets.sets = Some(
            serde_json::from_value(json!([{
                "name": "operations",
                "profiles": [{
                    "alias": "test-profile",
                    "sessionName": "Donedev",
                    "accountId": "123456789012",
                    "roleName": "ReadOnlyAccess",
                }],
            }, {
                "name": "support",
                "profiles": [{
                    "alias": "test-profile",
                    "sessionName": "Donedev",
                    "accountId": "123456789012",
                    "roleName": "ReadOnlyAccess",
                }],
            }]))
            .unwrap(),
        );
        let mut runtime =
            rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(true, 1.));
        let mut chrome = rune::ChromeInsets::default();
        chrome.trailing = 140.;
        chrome.height = 40.;
        runtime.set_chrome_insets(chrome);
        runtime.frame(0.);
        let heading = runtime.presented("access-set-heading").unwrap().0;
        let assume = runtime.presented("assume-access-set").unwrap().0;
        let add = runtime.presented("add-access-profile").unwrap().0;
        let menu = runtime.presented("access-set-menu").unwrap().0;
        assert!(assume[0] > heading[0] + 85.);
        assert!(assume[0] + assume[2] <= add[0]);
        assert!(add[0] + add[2] <= menu[0]);
        assert_eq!(assume[2], 24.);
        assert!(menu[0] + menu[2] <= heading[0] + heading[2] - 148.);
        let (x, y) = runtime.find("assume-row-support").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        let request = runtime.state.requests.back().unwrap();
        assert_eq!(request.operation, "assumeAccessSet");
        assert_eq!(request.args["name"], "support");
        assert_eq!(
            runtime.state.access_sets.selected.as_deref(),
            Some("operations")
        );
    }

    #[test]
    fn account_and_credential_actions_align_with_the_toolbar_and_clear_caption_buttons() {
        for (screen, detail_action) in [
            (Screen::Accounts, "inspector-favorite"),
            (Screen::Credentials, "clear-credential-selection"),
        ] {
            let mut state = Sesh::default();
            ui::preview_authenticated(&mut state);
            state.screen = screen;
            if screen == Screen::Credentials {
                state.selected = Some(0);
            }
            let mut runtime =
                rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(true, 1.));
            let mut chrome = rune::ChromeInsets::default();
            chrome.trailing = 140.;
            chrome.height = 40.;
            runtime.set_chrome_insets(chrome);
            runtime.frame(0.);
            let toolbar = runtime.presented("toolbar-commands").unwrap().0;
            let action = runtime.presented(detail_action).unwrap().0;
            assert!((action[1] + action[3] / 2. - toolbar[1] - toolbar[3] / 2.).abs() < 1.);
            assert!(action[0] + action[2] <= 960. - 148.);
        }
    }

    #[test]
    fn access_set_can_be_saved_by_name_before_configuring_a_profile() {
        let mut state = Sesh::default();
        let tx = &mut Tx::default();
        state.dispatch(Command::NewAccessSet, tx);
        state.form.as_mut().unwrap().fields[0]
            .1
            .replace_text("operations");
        state.dispatch(Command::Confirm, tx);
        let request = state.requests.pop_front().unwrap();
        assert_eq!(request.operation, "saveAccessSet");
        assert_eq!(request.args["name"], "operations");
        assert_eq!(request.args["profiles"], json!([]));
    }

    #[test]
    fn access_profile_defaults_follow_loaded_roles_without_overwriting_a_custom_alias() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.preview = false;
        let tx = &mut Tx::default();
        state.dispatch(Command::NewAccessSet, tx);
        let account = &state.data.accounts[0];
        let (account_id, name) = (account.account_id.clone(), account.name.clone());
        let account_response = |roles: &[&str]| {
            json!([{
                "accountId": account_id,
                "name": name,
                "roles": roles,
                "rolesLoaded": !roles.is_empty(),
                "profiles": {},
                "pinned": false,
            }])
        };
        let request = state.requests.pop_front().unwrap();
        state.receive_access_choices(Response {
            request,
            result: Ok(account_response(&[])),
        });
        let refreshed = state.requests.pop_front().unwrap();
        state.select_access_choice("accountId", &account_id);
        assert_eq!(state.form.as_ref().unwrap().field("roleName"), "");
        state.receive_access_choices(Response {
            request: refreshed,
            result: Ok(account_response(&[])),
        });
        let request = state.requests.pop_front().unwrap();
        state.receive_access_choices(Response {
            request,
            result: Ok(account_response(&["ReadOnlyAccess", "AdministratorAccess"])),
        });
        let form = state.form.as_mut().unwrap();
        assert_eq!(form.field("roleName"), "ReadOnlyAccess");
        assert_eq!(
            form.field("alias"),
            suggested_profile_name(&name, &account_id, "ReadOnlyAccess")
        );
        form.fields.last_mut().unwrap().1.replace_text("custom");
        state.select_access_choice("roleName", "AdministratorAccess");
        assert_eq!(state.form.as_ref().unwrap().field("alias"), "custom");
    }

    #[test]
    fn workspace_splitters_move_the_pane_and_keep_the_toolbar_aligned() {
        for (screen, handle, delta, toolbar_delta) in [
            (Screen::Settings, "sidebar-resize-handle", 32., 0.),
            (
                Screen::AccessSets,
                "access-set-list-resize-handle",
                32.,
                32.,
            ),
            (Screen::Accounts, "inspector-resize-handle", -32., -32.),
            (Screen::Credentials, "inspector-resize-handle", -32., -32.),
        ] {
            let mut state = Sesh::default();
            ui::preview_authenticated(&mut state);
            state.screen = screen;
            let mut runtime =
                rune::Runtime::new(state, ui::view, (1200., 780.), rune::Env::new(true, 1.));
            runtime.frame(0.);
            let (x, _) = runtime.find(handle).unwrap();
            let toolbar = runtime.presented("window-toolbar").unwrap().0;
            let y = toolbar[1] + toolbar[3] / 2.;
            runtime.pointer_move(x, y);
            runtime.frame(0.25);
            assert_eq!(runtime.cursor(), rune::Cursor::ResizeColumn, "{handle}");
            let elements = runtime.elements();
            let separator = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(handle))
                .unwrap();
            assert!(separator.hover > 0. && separator.visible[1] <= toolbar[1]);
            runtime.pointer_down(x, y);
            runtime.pointer_move(x + delta, y);
            runtime.frame(1. / 60.);
            runtime.pointer_up(x + delta, y);
            runtime.frame(1. / 60.);
            let (moved, _) = runtime.find(handle).unwrap();
            assert!((moved - x - delta).abs() < 1., "{handle}: {x} → {moved}");
            let resized = runtime.presented("window-toolbar").unwrap().0;
            assert!((resized[2] - toolbar[2] - toolbar_delta).abs() < 1.);
        }
    }

    #[test]
    fn session_dialog_uses_full_window_shading_and_standard_inputs() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        runtime.update(|state, tx| state.dispatch(Command::NewSession, tx));
        runtime.frame(1. / 60.);
        let scrim = runtime.presented("form-scrim").expect("Dialog shading").0;
        assert_eq!(scrim, [0., 0., 1200., 780.]);
        let id = runtime.state.form.as_ref().expect("Session form").id;
        for index in 0..4 {
            let bounds = runtime
                .presented(&format!("form-{id}-field-{index}"))
                .expect("Session field")
                .0;
            let button_height = runtime.presented("form-confirm").unwrap().0[3];
            assert!((bounds[3] - button_height).abs() < 0.1);
        }
    }

    #[test]
    fn session_dialog_previews_the_resolved_url_without_replacing_the_input() {
        let mut state = Sesh::default();
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let mut runtime =
            rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(false, 1.));
        runtime.frame(0.);
        runtime.update(|state, tx| {
            state.dispatch(Command::NewSession, tx);
            let form = state.form.as_mut().unwrap();
            form.fields[0].1 = TextEdit::new("Example");
            form.fields[1].1 = TextEdit::new("example-org");
            poll(state, 1., tx);
        });
        runtime.frame(1. / 60.);
        let form = runtime.state.form.as_ref().unwrap();
        assert_eq!(form.fields[1].1.text, "example-org");
        let input = runtime
            .presented(&format!("form-{}-field-1", form.id))
            .unwrap()
            .0;
        let preview = runtime.presented("sso-url-preview").unwrap().0;
        assert!(preview[1] >= input[1] + input[3]);
        assert!(runtime.elements().iter().any(|element| {
            element.text.as_deref() == Some("Resolves to: https://example-org.awsapps.com/start")
        }));
        runtime.update(|state, tx| state.dispatch(Command::Confirm, tx));
        let request = requests.try_recv().unwrap();
        assert_eq!(request.operation, "saveSession");
        assert_eq!(
            request.args["startUrl"],
            "https://example-org.awsapps.com/start"
        );
        assert_eq!(
            runtime.state.form.as_ref().unwrap().fields[1].1.text,
            "example-org"
        );
    }

    #[test]
    fn sign_in_centers_the_code_and_copies_the_complete_url_from_the_action_row() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let (sender, requests) = mpsc::channel();
        state.sender = Some(sender);
        let clipboard = rune::clipboard::memory();
        let mut runtime =
            rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(false, 1.));
        runtime.use_clipboard(&clipboard);
        runtime.frame(0.);
        runtime.update(|state, tx| state.dispatch(Command::Login, tx));
        let request = requests.try_recv().unwrap();
        assert_eq!(request.operation, "startLogin");
        let url = "https://example.awsapps.com/verify?user_code=ABCD-EFGH";
        runtime.update(|state, tx| {
            state.receive(
                Response {
                    request,
                    result: Ok(json!({"url": url, "code": "ABCD-EFGH"})),
                },
                tx,
            );
        });
        assert_eq!(requests.try_recv().unwrap().operation, "pollLogin");
        runtime.frame(1. / 60.);
        assert_eq!(runtime.take_url_requests(), [url]);
        let bounds = |key: &str| runtime.presented(key).unwrap().0;
        let dialog = bounds("login-dialog");
        let code = bounds("login-code");
        assert!((code[0] + code[2] / 2. - dialog[0] - dialog[2] / 2.).abs() < 1.);
        let cancel = bounds("cancel-login");
        let copy = bounds("copy-login-link");
        let open = bounds("open-login");
        assert!(cancel[1] + cancel[3] <= code[1]);
        assert!(cancel[0] > dialog[0] + dialog[2] / 2.);
        assert_eq!(copy[1], open[1]);
        assert_eq!([copy[3], open[3]], [36.; 2]);
        assert!(copy[0] + copy[2] <= open[0]);
        assert!(open[0] + open[2] <= dialog[0] + dialog[2]);
        let (x, y) = runtime.find("copy-login-link").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(url));
        assert!(runtime.state.login.as_ref().unwrap().link_copied);
        let (x, y) = runtime.find("open-login").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert_eq!(runtime.take_url_requests(), [url]);
        let (x, y) = runtime.find("cancel-login").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert!(runtime.state.login.is_none());
    }

    #[test]
    fn inputs_and_closed_dropdowns_match_standard_button_height() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        let mut runtime =
            rune::Runtime::new(state, ui::view, (1200., 780.), rune::Env::new(false, 1.));
        runtime.frame(0.);
        let role = runtime.presented("role-trigger").unwrap().0;
        for key in ["region", "profile", "set-credentials"] {
            assert_eq!(role[3], runtime.presented(key).unwrap().0[3], "{key}");
        }
        runtime.update(|state, tx| state.dispatch(Command::Settings, tx));
        runtime.frame(1. / 60.);
        let theme = runtime.presented("theme-dropdown").unwrap().0;
        let directory = runtime.presented("theme-directory").unwrap().0;
        assert_eq!(theme[3], directory[3]);
        assert_eq!(theme[1], directory[1]);
        assert!(directory[0] >= theme[0] + theme[2]);
        assert!(runtime.find("sidebar-switch").is_none());
        assert!(runtime.find("compact-accounts-switch").is_none());
        let (x, y) = runtime.find("theme-dropdown").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert!(runtime.state.themes.is_open());
    }

    #[test]
    fn sidebar_highlights_only_the_current_destination() {
        let mut state = Sesh::default();
        ui::preview(&mut state);
        let mut runtime =
            rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(false, 1.));
        let keys = [
            "session-Donedev",
            "credentials-navigation",
            "settings-navigation",
        ];
        runtime.frame(0.);
        runtime.frame(1. / 60.);
        let original = runtime.presented("session-Polaris").unwrap().0;
        runtime.update(|_, tx| tx.scroll_to_instant("organizations-scroll", 0., 80.));
        runtime.frame(1. / 60.);
        assert_eq!(runtime.presented("session-Polaris").unwrap().0, original);
        runtime.update(|state, _| {
            state
                .data
                .sessions
                .extend((0..20).map(|index| sdk::Session {
                    name: format!("Organization {index}"),
                    ..sdk::Session::default()
                }));
        });
        runtime.frame(1. / 60.);
        runtime.update(|_, tx| tx.scroll_to_instant("organizations-scroll", 0., 60.));
        runtime.frame(1. / 60.);
        assert!(runtime.presented("session-Polaris").unwrap().0[1] < original[1]);
        for (index, command) in [Command::Accounts, Command::Credentials, Command::Settings]
            .into_iter()
            .enumerate()
        {
            runtime.update(|state, tx| state.dispatch(command, tx));
            runtime.frame(1. / 60.);
            let elements = runtime.elements();
            for (position, key) in keys.into_iter().enumerate() {
                let item = elements
                    .iter()
                    .find(|element| element.key.as_deref() == Some(key))
                    .unwrap();
                assert_eq!(item.item_selected, position == index, "{key}");
            }
        }
    }

    #[test]
    fn bulk_inspector_groups_actions_and_reports_clipboard_count() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        for account in &mut state.data.accounts[..3] {
            account.group = Some("Production".into());
        }
        state.rebuild_index();
        let selected = &state.data.accounts[..3];
        let ids = selected
            .iter()
            .map(|account| account.account_id.clone())
            .collect::<Vec<_>>();
        state.marked = ids.iter().cloned().collect();
        state.selected = state.account_position(&ids[0]);
        state.sync_inspector(selected[0].clone(), true);
        let clipboard = rune::clipboard::memory();
        let mut runtime =
            rune::Runtime::new(state, ui::view, (960., 620.), rune::Env::new(false, 1.));
        runtime.use_clipboard(&clipboard);
        runtime.frame(0.);
        let ids_bounds = runtime.presented("bulk-copy-ids").unwrap().0;
        let names_bounds = runtime.presented("bulk-copy-names").unwrap().0;
        assert_eq!(ids_bounds[1], names_bounds[1]);
        assert!(ids_bounds[0] + ids_bounds[2] <= names_bounds[0]);
        let click = |runtime: &mut rune::Runtime<Sesh>, key| {
            let (x, y) = runtime.find(key).unwrap();
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(1. / 60.);
        };
        let add = runtime.presented("bulk-pin").unwrap().0;
        let remove = runtime.presented("bulk-unpin").unwrap().0;
        assert_eq!(add[1], remove[1]);
        assert_eq!((add[0], add[2]), (ids_bounds[0], ids_bounds[2]));
        assert_eq!((remove[0], remove[2]), (names_bounds[0], names_bounds[2]));
        assert!(add[2] > 100.);
        click(&mut runtime, "bulk-unpin");
        assert!(runtime.state.requests.is_empty());
        click(&mut runtime, "bulk-pin");
        assert_eq!(
            runtime
                .state
                .requests
                .iter()
                .filter(|request| {
                    request.operation == "pinAccount" && request.args["pinned"] == json!(true)
                })
                .count(),
            3
        );
        runtime.update(|state, tx| state.dispatch(Command::ToggleGroup("Production".into()), tx));
        runtime.frame(1. / 60.);
        assert!(runtime.state.selected.is_none());
        for id in &ids {
            assert!(runtime.state.account_position(id).is_none());
            assert!(runtime.find(&format!("selected-account-{id}")).is_some());
        }
        click(&mut runtime, "bulk-copy-ids");
        let text = clipboard.text().unwrap();
        assert_eq!(
            text.lines().collect::<BTreeSet<_>>(),
            ids.iter().map(String::as_str).collect()
        );
        assert!(runtime.elements().iter().any(|element| {
            element.key.as_deref() == Some("bulk-copy-notice")
                && element.label.as_deref() == Some("Copied 3 IDs")
        }));
        runtime.update(|s, tx| {
            let until = s.bulk_copy_notice.as_ref().unwrap().1;
            assert!(poll(s, until, tx));
        });
        runtime.frame(1. / 60.);
        assert!(runtime.find("bulk-copy-notice").is_none());
        click(&mut runtime, "bulk-clear");
        assert!(runtime.state.marked.is_empty());
        assert!(runtime.find("bulk-inspector").is_none());
    }

    #[test]
    fn cached_search_tracks_query_collapse_and_snapshot_changes() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.data.accounts[0].group = Some("Production".into());
        state.rebuild_index();
        state.search = TextEdit::new("MANAGEMENT administratoraccess");
        assert_eq!(*state.visible(), vec![3]);
        state.search.clear();
        assert_eq!(state.visible().len(), 8);
        let mut tx = Tx::default();
        state.dispatch(Command::ToggleGroup("Production".into()), &mut tx);
        assert!(!state.visible().contains(&0));
        state.search = TextEdit::new("GALLERI");
        assert_eq!(
            *state.visible(),
            vec![0],
            "Search includes collapsed groups"
        );
        state.search = TextEdit::new("renamed");
        assert!(state.visible().is_empty());
        state.apply_snapshot(
            json!({
                "session": "Donedev", "sessions": [], "credentials": [], "collapsedGroups": [],
                "accounts": [{"accountId": "258109618380", "name": "Renamed", "roles": [],
                    "rolesLoaded": true, "profiles": {}, "pinned": false, "group": "Operations"}]
            }),
            &Request {
                id: 0,
                operation: "snapshot",
                args: json!({}),
                form: None,
            },
            &mut tx,
        );
        assert_eq!(*state.visible(), vec![0]);
        assert_eq!(state.groups(), &["Operations".to_owned()]);
    }

    #[test]
    fn lazy_account_rows_keep_identity_after_reordering_and_scroll_to_unmounted_items() {
        let mut state = Sesh::default();
        ui::preview_authenticated(&mut state);
        state.data.accounts = (0..1000)
            .map(|index| Account {
                account_id: format!("{index:012}"),
                name: format!("Account {index:04}"),
                roles: vec!["ReadOnlyAccess".into()],
                roles_loaded: true,
                ..Default::default()
            })
            .collect();
        state.selected = Some(0);
        state.account = state.data.accounts.first().cloned();
        state.rebuild_index();
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            (1200., 780.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        let first = Sesh::account_row_key("000000000000");
        let last = Sesh::account_row_key("000000000999");
        assert!(runtime.find(&first).is_some());
        assert!(runtime.find(&last).is_none());
        runtime.update(|state, tx| {
            state.data.accounts.swap(0, 1);
            state.rebuild_index();
            tx.instant();
        });
        runtime.frame(1. / 60.);
        let (x, y) = runtime.find(&first).expect("Retained account row");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(1. / 60.);
        assert_eq!(runtime.state.selected, Some(1));
        assert_eq!(
            runtime
                .state
                .account
                .as_ref()
                .map(|account| account.account_id.as_str()),
            Some("000000000000")
        );
        assert_eq!(runtime.presented(&first).unwrap().0[3], 36.);
        runtime.update(|_, tx| tx.scroll_into_view(last.clone()));
        for _ in 0..90 {
            runtime.frame(1. / 60.);
        }
        assert!(
            runtime.find(&last).is_some(),
            "Keyboard navigation reaches an unmounted row"
        );
        assert!(
            runtime
                .elements()
                .iter()
                .filter(|element| element.role == "row")
                .count()
                < 100
        );
    }

    #[test]
    fn idle_poll_schedules_only_real_deadlines_and_defers_refresh_while_unfocused() {
        let mut state = Sesh {
            initialized: true,
            refresh_due: 30.,
            ..Default::default()
        };
        state.updates.supported = false;
        assert_eq!(next_poll_due(&state), Some(30.));

        let mut tx = Tx::default();
        assert!(!on_window_event(
            &mut state,
            &WindowEvent::Focused(false),
            &mut tx
        ));
        assert!(!state.window_focused);
        assert_eq!(next_poll_due(&state), None);

        assert!(!poll(&mut state, 35., &mut tx));
        assert!(state.deferred_refresh_pending);
        assert!(state.requests.is_empty());

        assert!(!on_window_event(
            &mut state,
            &WindowEvent::Focused(true),
            &mut tx
        ));
        assert!(state.window_focused);
        assert!(!poll(&mut state, 35., &mut tx));
        assert!(!state.deferred_refresh_pending);
        assert_eq!(state.refresh_due, 65.);
        assert_eq!(next_poll_due(&state), Some(65.));
    }
}
