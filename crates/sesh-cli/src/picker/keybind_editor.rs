use super::{Picker, apply_editor_action, keybindings};
use crate::snapshot::display;
use opentui::{
    input::{KeyCode, KeyEvent},
    prelude::*,
};
use serde_json::Value;
use std::{cell::RefCell, rc::Weak};

pub(super) const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Core",
        &[
            ("leader", "Leader Key"),
            ("quit", "Quit"),
            ("back", "Back / Cancel"),
            ("help", "Help"),
            ("command_list", "Command List"),
        ],
    ),
    (
        "Navigation",
        &[
            ("nav_up", "Navigate Up"),
            ("nav_down", "Navigate Down"),
            ("nav_left", "Navigate Left / Collapse"),
            ("nav_right", "Navigate Right / Expand"),
            ("nav_page_up", "Page Up"),
            ("nav_page_down", "Page Down"),
            ("select", "Select / Toggle Section"),
        ],
    ),
    (
        "Actions",
        &[
            ("filter", "Filter"),
            ("refresh", "Refresh"),
            ("settings", "Settings"),
            ("browser_open", "Open in Browser"),
        ],
    ),
    (
        "AWS",
        &[
            ("profile_set", "Set CLI Profile"),
            ("profile_clear", "Clear CLI Profile"),
            ("region_set", "Set Region"),
            ("role_list", "List Roles"),
            ("account_favorite", "Toggle Favorite Account"),
            ("account_group", "Move Account to Group"),
        ],
    ),
    (
        "Sessions",
        &[
            ("session_add", "Add SSO Session"),
            ("session_edit", "Edit SSO Session"),
            ("session_delete", "Delete SSO Session"),
        ],
    ),
    (
        "Access Sets",
        &[
            ("access_sets", "Access Sets"),
            ("access_set_add", "Create Set or Add Profile"),
            ("access_set_edit", "Profile Actions"),
            ("access_set_delete", "Remove Selected Profile or Access Set"),
            ("access_set_open", "Assume Access Set"),
        ],
    ),
];

#[derive(Clone, Copy)]
pub(super) enum Action {
    Add,
    AddLeader,
    Remove,
    Clear,
    Reset,
    Save,
    Dismiss,
}

pub(super) struct Editor {
    pub(super) action: &'static str,
    title: &'static str,
    pub(super) bindings: Vec<String>,
    capture: Option<Action>,
    message: String,
}

impl Editor {
    pub(super) fn new(action: &str, config: &Value) -> Option<Self> {
        let &(action, title) = GROUPS
            .iter()
            .flat_map(|(_, actions)| *actions)
            .find(|(id, _)| id == &action)?;
        Some(Self {
            action,
            title,
            bindings: keybindings::current(&config["keybinds"], action),
            capture: None,
            message: String::new(),
        })
    }

    pub(super) fn capture_key(&mut self, key: &KeyEvent) -> bool {
        let Some(capture) = self.capture else {
            return false;
        };
        if key.code == KeyCode::Escape {
            self.capture = None;
            self.message.clear();
        } else if let Some(binding) =
            keybindings::capture(key, matches!(capture, Action::AddLeader))
        {
            self.capture = None;
            self.message = format!("Added: {binding}");
            if !self.bindings.contains(&binding) {
                self.bindings.push(binding);
            }
        }
        true
    }

    pub(super) fn apply(&mut self, action: Action) {
        self.message = match action {
            Action::Add => {
                self.capture = Some(action);
                "Press any key combination..."
            }
            Action::AddLeader => {
                self.capture = Some(action);
                "Press key for <leader>+key binding..."
            }
            Action::Remove if self.bindings.pop().is_some() => "Removed last keybind",
            Action::Clear => {
                self.bindings.clear();
                "Cleared all keybinds"
            }
            Action::Reset => {
                self.bindings = keybindings::defaults(self.action)
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect();
                "Reset to defaults"
            }
            _ => return,
        }
        .to_owned();
    }

    pub(super) fn body(&self, app: &App, back: &str, state: &Weak<RefCell<Picker>>) -> View {
        let theme = app.theme();
        let header = View::new(app)
            .row()
            .gap(1)
            .justify(Justify::SpaceBetween)
            .child(
                &Text::new(app, format!("Edit: {}", self.title))
                    .fg(theme.foreground)
                    .bold()
                    .truncate(true),
            );
        if !back.is_empty() {
            let back_button = View::new(app)
                .shrink(0.0)
                .child(&Text::new(app, back).fg(theme.muted));
            header.add(&clickable(back_button, Action::Dismiss, state));
        }
        let current = binding_summary(self.bindings.iter().map(String::as_str));
        let bindings = View::new(app)
            .padding_edge(Edge::Bottom, 1)
            .gap(1)
            .child(&binding_section(
                app,
                "Current Bindings",
                if current.is_empty() {
                    "(none - unbound)"
                } else {
                    &current
                },
                if current.is_empty() {
                    theme.muted
                } else {
                    theme.foreground
                },
            ))
            .child(&binding_section(
                app,
                "Default",
                &binding_summary(keybindings::defaults(self.action).iter().copied()),
                theme.muted,
            ));
        if !self.message.is_empty() {
            bindings.add(
                &Text::new(app, display(&self.message))
                    .fg(theme.highlight_bg)
                    .wrap(WrapMode::Word),
            );
        }
        let footer = View::new(app)
            .padding_edge(Edge::Bottom, 1)
            .child(
                &View::new(app)
                    .row()
                    .gap(1)
                    .child(&button(app, 'a', "Add", Action::Add, state))
                    .child(&button(app, 'l', "Leader+", Action::AddLeader, state))
                    .child(&button(app, 'd', "Remove", Action::Remove, state)),
            )
            .child(
                &View::new(app)
                    .row()
                    .justify(Justify::SpaceBetween)
                    .child(
                        &View::new(app)
                            .row()
                            .gap(1)
                            .child(&button(app, 'c', "Clear", Action::Clear, state))
                            .child(&button(app, 'r', "Reset", Action::Reset, state)),
                    )
                    .child(&button(app, 's', "Save", Action::Save, state)),
            );
        View::new(app)
            .padding_x(2)
            .gap(1)
            .child(&header)
            .child(&bindings)
            .child(&footer)
    }
}

fn binding_summary(bindings: impl Iterator<Item = impl AsRef<str>>) -> String {
    bindings
        .map(|binding| match binding.as_ref() {
            " " | "\" \"" => "space".to_owned(),
            value => display(&value.replacen("+\" \"", "+space", 1)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn binding_section(app: &App, title: &str, bindings: &str, color: Color) -> View {
    View::new(app)
        .child(&Text::new(app, title).fg(app.theme().accent).bold())
        .child(&Text::new(app, bindings).fg(color).wrap(WrapMode::Word))
}

fn button(
    app: &App,
    key: char,
    label: &'static str,
    action: Action,
    state: &Weak<RefCell<Picker>>,
) -> View {
    let theme = app.theme();
    let primary = matches!(action, Action::Save);
    let text = Text::new(app, "").selectable(false);
    let view = View::new(app).child(&text);
    let set_text_colors = move |hovered| {
        let key = format!(" {key}");
        let label = format!(" {label} ");
        let (key_color, label_color) = if primary || hovered {
            (theme.background, theme.background)
        } else {
            (theme.foreground, theme.muted)
        };
        text.set_text([key.as_str().fg(key_color), label.as_str().fg(label_color)]);
        text.bg(if hovered {
            theme.accent
        } else if primary {
            theme.highlight_bg
        } else {
            Color::TRANSPARENT
        });
    };
    set_text_colors(false);
    if primary {
        view.bg(theme.highlight_bg);
    }
    clickable(
        view.on_hover(move |_, hovered| set_text_colors(hovered)),
        action,
        state,
    )
}

fn clickable(view: View, action: Action, state: &Weak<RefCell<Picker>>) -> View {
    let state = state.clone();
    view.on_click(move |cx, _| {
        if cx.app().selected_text().is_none()
            && let Some(state) = state.upgrade()
        {
            apply_editor_action(&state, cx, action);
            cx.stop_propagation();
        }
    })
}
