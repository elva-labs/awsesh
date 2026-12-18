use opentui::{
    input::{KeyCode, KeyEvent, KeyEventKind, Modifiers, Shortcut},
    prelude::{App, AppOptions},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

const DEFAULTS: &[(&str, &[&str])] = &[
    ("quit", &["ctrl+c"]),
    ("back", &["escape"]),
    ("help", &["?"]),
    ("filter", &["/", "<leader>+f"]),
    ("refresh", &["R"]),
    ("settings", &[","]),
    ("browser_open", &["o"]),
    ("profile_set", &["p"]),
    ("profile_clear", &["<leader>+C"]),
    ("region_set", &["<leader>+r"]),
    ("role_list", &["r"]),
    ("account_favorite", &["f"]),
    ("account_group", &["g"]),
    ("session_add", &["a"]),
    ("session_edit", &["e"]),
    ("session_delete", &["d"]),
    ("access_sets", &["s"]),
    ("project_targets", &["t"]),
    ("access_set_add", &["a"]),
    ("access_set_edit", &["e"]),
    ("access_set_delete", &["d"]),
    ("access_set_open", &["o"]),
    ("credentials", &["c"]),
    ("session_kill", &["<leader>+k"]),
    ("credentials_cleanup", &["<leader>+K"]),
    ("nav_up", &["up", "k"]),
    ("nav_down", &["down", "j"]),
    ("nav_left", &["left", "h"]),
    ("nav_right", &["right", "l"]),
    ("nav_page_up", &["pageup", "ctrl+u"]),
    ("nav_page_down", &["pagedown", "ctrl+d"]),
    ("select", &["enter"]),
    ("leader", &[" "]),
    ("command_list", &["ctrl+p"]),
];

pub(super) fn defaults(action: &str) -> &'static [&'static str] {
    DEFAULTS
        .iter()
        .find_map(|&(id, defaults)| (id == action).then_some(defaults))
        .unwrap_or_default()
}

pub(super) fn current(config: &Value, action: &str) -> Vec<String> {
    configured_bindings(config, action)
        .map(|bindings| {
            bindings
                .into_iter()
                .map(|(value, _)| value.to_owned())
                .collect()
        })
        .unwrap_or_else(|| {
            defaults(action)
                .iter()
                .map(|value| (*value).to_owned())
                .collect()
        })
}

pub(super) fn capture(key: &KeyEvent, leader: bool) -> Option<String> {
    let name = match key.code {
        KeyCode::Escape => return None,
        KeyCode::Char(' ') => "space".to_owned(),
        KeyCode::Char(character) => character.to_lowercase().collect(),
        KeyCode::Enter => "return".to_owned(),
        KeyCode::BackTab => "tab".to_owned(),
        code => Shortcut::from(code).to_string(),
    };
    if leader {
        return Some(format!("<leader>+{name}"));
    }

    let mut parts = Vec::new();
    if key.modifiers.contains(Modifiers::CTRL) {
        parts.push("ctrl");
    }
    if key.modifiers.contains(Modifiers::SHIFT)
        || matches!(key.code, KeyCode::BackTab)
        || matches!(key.code, KeyCode::Char(character) if character.is_uppercase())
    {
        parts.push("shift");
    }
    if key.modifiers.contains(Modifiers::SUPER) {
        parts.push("cmd");
    }
    if key.modifiers.bits() & (Modifiers::ALT | Modifiers::META).bits() != 0 {
        parts.push("meta");
    }
    if key.modifiers.contains(Modifiers::HYPER) {
        parts.push("hyper");
    }
    parts.push(&name);
    let binding = parts.join("+");
    Binding::parse(&binding).map(|_| binding)
}

pub(super) struct Settings {
    pub(super) default_region: String,
    pub(super) keybindings: Keybindings,
    config: Value,
    config_dir: PathBuf,
}

#[derive(Clone, Copy)]
pub(super) enum TimeFormat {
    TwelveHour,
    TwentyFourHour,
}

impl TimeFormat {
    pub(super) fn format(self, date: chrono::DateTime<chrono::Utc>) -> String {
        date.with_timezone(&chrono::Local)
            .format(match self {
                Self::TwelveHour => "%-I:%M %p",
                Self::TwentyFourHour => "%H:%M",
            })
            .to_string()
    }
}

impl Settings {
    pub(super) fn load() -> Self {
        let paths = sesh_core::SnapshotPaths::from_environment().ok();
        let config: Value = paths
            .as_ref()
            .and_then(|paths| fs::read_to_string(paths.config_dir.join("config.json")).ok())
            .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        let default_region = config["defaultRegion"]
            .as_str()
            .filter(|region| !region.trim().is_empty())
            .unwrap_or("us-east-1")
            .to_owned();
        Self {
            default_region,
            keybindings: Keybindings::load(&config["keybinds"]),
            config,
            config_dir: paths.map(|paths| paths.config_dir).unwrap_or_default(),
        }
    }

    pub(super) fn apply_appearance(&self, mut options: AppOptions) -> AppOptions {
        options.palette_size = 16;
        options
    }

    pub(super) fn time_format(&self) -> TimeFormat {
        if self.config["timeFormat"].as_str() == Some("12h") {
            TimeFormat::TwelveHour
        } else {
            TimeFormat::TwentyFourHour
        }
    }

    pub(super) fn appearance(&self, app: &App) -> super::palette::Appearance {
        super::palette::terminal_colors(
            &self.config,
            &self.config_dir,
            app.palette().as_ref(),
            app.theme_mode(),
        )
    }
}

#[derive(Clone, Copy)]
struct Binding {
    shortcut: Shortcut,
    alternate: Option<Shortcut>,
    leader: bool,
}

impl Binding {
    fn parse(value: &str) -> Option<Self> {
        let lower = value.to_ascii_lowercase();
        let (shortcut, leader) = if lower.starts_with("<leader>") {
            (
                value["<leader>".len()..]
                    .strip_prefix('+')
                    .unwrap_or(&value["<leader>".len()..]),
                true,
            )
        } else if lower.starts_with("leader+") {
            (&value["leader+".len()..], true)
        } else {
            (value, false)
        };
        if shortcut.chars().any(char::is_control) {
            return None;
        }
        let alternate = shortcut
            .split_inclusive('+')
            .map(|part| {
                if part.eq_ignore_ascii_case("meta+") || part.eq_ignore_ascii_case("cmd+") {
                    "alt+"
                } else {
                    part
                }
            })
            .collect::<String>();
        let alternate = (alternate != shortcut)
            .then(|| Shortcut::parse(&alternate))
            .flatten();
        let shortcut = Shortcut::parse(shortcut)?;
        Some(Self {
            shortcut,
            alternate,
            leader,
        })
    }
}

fn configured_bindings<'a>(config: &'a Value, action: &str) -> Option<Vec<(&'a str, Binding)>> {
    let values = config[action].as_array()?;
    let bindings: Vec<_> = values
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|value| Binding::parse(value).map(|binding| (value, binding)))
        .filter(|(_, binding)| action != "leader" || !binding.leader)
        .collect();
    (values.is_empty() || !bindings.is_empty()).then_some(bindings)
}

#[derive(Clone, Copy)]
pub(super) enum Control<'a> {
    Key(&'a KeyEvent),
    Action(&'static str),
}

impl Control<'_> {
    pub(super) fn kind(self) -> KeyEventKind {
        match self {
            Self::Key(key) => key.kind,
            Self::Action(_) => KeyEventKind::Press,
        }
    }

    pub(super) fn is_typing(self, command_modifiers: Modifiers) -> bool {
        matches!(self, Self::Key(key) if matches!(key.code, KeyCode::Char(_))
            && key.modifiers.bits() & command_modifiers.bits() == 0)
    }
}

impl<'a> From<&'a KeyEvent> for Control<'a> {
    fn from(key: &'a KeyEvent) -> Self {
        Self::Key(key)
    }
}

pub(super) struct Keybindings {
    actions: BTreeMap<&'static str, Vec<Binding>>,
    leader_until: Option<Instant>,
    dispatching_leader: bool,
}

impl Keybindings {
    fn load(config: &Value) -> Self {
        let actions = DEFAULTS
            .iter()
            .map(|&(action, defaults)| {
                let bindings = configured_bindings(config, action)
                    .map(|bindings| bindings.into_iter().map(|(_, binding)| binding).collect())
                    .unwrap_or_else(|| {
                        defaults
                            .iter()
                            .filter_map(|value| Binding::parse(value))
                            .collect()
                    });
                (action, bindings)
            })
            .collect();
        Self {
            actions,
            leader_until: None,
            dispatching_leader: false,
        }
    }

    fn bindings(&self, action: &str) -> &[Binding] {
        self.actions.get(action).map_or(&[], Vec::as_slice)
    }

    pub(super) fn matches<'a>(&self, action: &str, control: impl Into<Control<'a>>) -> bool {
        let key = match control.into() {
            Control::Action(command) => return command == action,
            Control::Key(key) => key,
        };
        self.bindings(action).iter().any(|binding| {
            binding.leader == self.dispatching_leader
                && (binding.shortcut.matches(key)
                    || binding
                        .alternate
                        .is_some_and(|alternate| alternate.matches(key)))
        })
    }

    pub(super) fn direct<'a>(&self, shortcut: &str, control: impl Into<Control<'a>>) -> bool {
        !self.dispatching_leader
            && matches!(control.into(), Control::Key(key) if key.matches(shortcut))
    }

    pub(super) fn hint(&self, action: &str) -> String {
        self.labels(action).next().unwrap_or_default()
    }

    pub(super) fn editor_hint(&self, action: &str) -> String {
        let Some(binding) = self.bindings(action).first() else {
            return String::new();
        };
        let label = editor_shortcut_label(binding.shortcut);
        if !binding.leader {
            return label;
        }
        match self.bindings("leader").first() {
            Some(leader) => format!("{} {label}", editor_shortcut_label(leader.shortcut)),
            None => format!("<leader>+{label}"),
        }
    }

    fn labels<'a>(&'a self, action: &str) -> impl Iterator<Item = String> + 'a {
        self.bindings(action).iter().flat_map(move |binding| {
            let label = shortcut_label(binding.shortcut);
            let direct = (!binding.leader).then(|| label.clone());
            let sequences = self
                .bindings("leader")
                .iter()
                .filter(move |_| binding.leader)
                .map(move |leader| format!("{} {label}", shortcut_label(leader.shortcut)));
            direct.into_iter().chain(sequences)
        })
    }

    pub(super) fn help(&self, actions: &[(&str, &str)]) -> String {
        actions
            .iter()
            .filter_map(|(action, label)| {
                let key = self.hint(action);
                (!key.is_empty()).then(|| format!("{key} {label}"))
            })
            .collect::<Vec<_>>()
            .join("   ")
    }

    pub(super) fn all_hints(&self, action: &str) -> String {
        self.labels(action).collect::<Vec<_>>().join(", ")
    }

    pub(super) fn begin(&mut self, key: &KeyEvent, editing: bool) -> bool {
        if key.kind != KeyEventKind::Press {
            return key.kind == KeyEventKind::Repeat
                && self
                    .leader_until
                    .is_some_and(|until| Instant::now() < until);
        }
        let now = Instant::now();
        self.dispatching_leader = self.leader_until.take().is_some_and(|until| now < until);
        if self.dispatching_leader {
            return false;
        }
        let command_modifiers =
            Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER | Modifiers::META;
        let typing = matches!(key.code, KeyCode::Char(_))
            && key.modifiers.bits() & command_modifiers.bits() == 0;
        if !(editing && typing) && self.matches("leader", key) {
            self.leader_until = Some(now + Duration::from_secs(2));
            return true;
        }
        false
    }

    pub(super) fn cancel_sequence(&mut self) {
        self.leader_until = None;
    }

    pub(super) fn end(&mut self) -> bool {
        std::mem::take(&mut self.dispatching_leader)
    }
}

fn editor_shortcut_label(shortcut: Shortcut) -> String {
    let modifiers = shortcut.modifiers();
    let key = match shortcut.code() {
        KeyCode::BackTab => "tab".to_owned(),
        code => shortcut_label(Shortcut::from(code)),
    };
    let mut parts = Vec::new();
    if modifiers.contains(Modifiers::CTRL) {
        parts.push("ctrl");
    }
    if modifiers.bits() & (Modifiers::ALT | Modifiers::SUPER | Modifiers::META).bits() != 0 {
        parts.push("meta");
    }
    if modifiers.contains(Modifiers::HYPER) {
        parts.push("hyper");
    }
    if modifiers.contains(Modifiers::SHIFT) {
        parts.push("shift");
    }
    parts.push(&key);
    parts.join("+")
}

fn shortcut_label(shortcut: Shortcut) -> String {
    let label = shortcut.to_string();
    let Some((modifiers, key)) = label.rsplit_once('+') else {
        return label;
    };
    if key.chars().count() != 1 || !modifiers.split('+').any(|part| part == "shift") {
        return label;
    }
    let mut parts: Vec<_> = modifiers
        .split('+')
        .filter(|part| *part != "shift")
        .collect();
    let upper = key.to_uppercase();
    parts.push(&upper);
    parts.join("+")
}
