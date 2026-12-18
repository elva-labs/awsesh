use crate::{
    AccountDrag, AccountSection, Command, ContextMenu, Entry, Screen, Sesh, platform, select,
    shared_group, update,
};
use rune::{Color, Cx, El, Icon, Key, Phase, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Combobox, ComboboxEffect, ComboboxEvent, ComboboxOption, ControlSize,
    Kit, Menu, MenuItem, ShortcutRecorder, TextInput,
};
use serde_json::json;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::rc::Rc;

const HEADER: f32 = 40.;
const TOOLBAR_MARGIN: f32 = 8.;
const STATUS_HEIGHT: f32 = 31.;
const CONTROL_HEIGHT: f32 = 36.;
const LIST_ROW_HEIGHT: f32 = 36.;
const LIST_ROW_GAP: f32 = 2.;
const EXPIRY_WIDTH: f32 = 94.;
const EXPIRY_WIDTH_FRACTION: f32 = 0.21;
const SIDEBAR_ROW_GAP: f32 = 4.;
const ACCESS_SET_LIST_MIN_WIDTH: f32 = 208.;
const ACCESS_SET_LIST_MAX_WIDTH: f32 = 380.;
const INSPECTOR_MIN_WIDTH: f32 = 272.;
const INSPECTOR_DEFAULT_MAX_WIDTH: f32 = 344.;
const INSPECTOR_MAX_WIDTH: f32 = 560.;
const PREFERRED_ACCOUNT_PANE_WIDTH: f32 = 490.;
const BODY: TextStyle = TextStyle::new(14., 400.);
const SMALL: TextStyle = TextStyle::new(12., 400.);
const LABEL: TextStyle = TextStyle::new(14., 600.);
const TITLE: TextStyle = TextStyle::new(20., 600.);

static BUILDING: Icon = Icon {
    name: "organization",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><rect x="7" y="3" width="11" height="18" rx="2"/><path d="M7 10H4v11h17V10h-3M10 7h5m-5 4h5m-5 4h5m-5 4h5"/></g>"#,
};
static SIDEBAR: Icon = Icon {
    name: "sidebar",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/></g>"#,
};
static SEARCH: Icon = Icon {
    name: "search",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="10.5" cy="10.5" r="7.5"/><path d="m16 16 5 5"/></g>"#,
};
static SETTINGS: Icon = Icon {
    name: "settings",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><path d="m10 2-.6 2.6a8 8 0 0 0-1.5.9L5.3 4.7l-2 3.5 2 1.8a8 8 0 0 0 0 2l-2 1.8 2 3.5 2.6-.8a8 8 0 0 0 1.5.9L10 20h4l.6-2.6a8 8 0 0 0 1.5-.9l2.6.8 2-3.5-2-1.8a8 8 0 0 0 0-2l2-1.8-2-3.5-2.6.8a8 8 0 0 0-1.5-.9L14 2z" transform="translate(0 1)"/><circle cx="12" cy="12" r="3"/></g>"#,
};
static GENERATE_PROFILE: Icon = Icon {
    name: "generate-profile",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="m3 18 12-12 3 3L6 21zM12 9l3 3M5 3v4M3 5h4m12 9v6m-3-3h6"/></g>"#,
};
static STAR: Icon = Icon {
    name: "favorite",
    view: 24.,
    body: r#"<path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static STAR_FILLED: Icon = Icon {
    name: "favorite-filled",
    view: 24.,
    body: r#"<path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z" fill="currentColor" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static PREFERRED_ROLE: Icon = Icon {
    name: "preferred-role",
    view: 24.,
    body: r#"<path d="M6 4h12v16l-6-4-6 4z" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static FOLDER: Icon = Icon {
    name: "group",
    view: 24.,
    body: r#"<path d="M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v10H3z" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static STAR_OFF: Icon = Icon {
    name: "star-off",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="m10 6 2-4 3.1 6.3 6.9 1-4.5 4.4m1.1 4.7.5 2.6-7.1-3.7-7.1 3.7 1.4-7.9L2 9.3l3.3-.5M3 3l18 18"/></g>"#,
};
static TERMINAL: Icon = Icon {
    name: "credentials",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 8 3 3-3 3m6 0h4"/></g>"#,
};
static ASSUME_SET: Icon = Icon {
    name: "assume-set",
    view: 24.,
    body: r#"<path d="M7 4.5v15l12-7.5z" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static REFRESH: Icon = Icon {
    name: "refresh",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M4 10a8 8 0 1 1 0 5M4 3v7h7"/></g>"#,
};
static DOWNLOAD: Icon = Icon {
    name: "download",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4"/></g>"#,
};
static PLUS: Icon = Icon {
    name: "add",
    view: 24.,
    body: r#"<path d="M12 4v16M4 12h16" fill="none" stroke="currentColor" stroke-width="1.7"/>"#,
};
static MORE: Icon = Icon {
    name: "more",
    view: 24.,
    body: r#"<g fill="currentColor"><circle cx="4" cy="12" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="20" cy="12" r="1.5"/></g>"#,
};
static EDIT: Icon = Icon {
    name: "edit",
    view: 24.,
    body: r#"<path d="m3 16 13-13 5 5L8 21H3zM13 6l5 5" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>"#,
};
static EXTERNAL: Icon = Icon {
    name: "external",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M13 3h8v8m0-8L11 13M9 5H3v16h16v-6"/></g>"#,
};
static REMOVE: Icon = Icon {
    name: "remove",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7"/></g>"#,
};
static CLEAR_ALL: Icon = Icon {
    name: "clear-all",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M3 5h18M3 10h11M3 15h7m5 0 6 6m0-6-6 6"/></g>"#,
};
static SIGN_IN: Icon = Icon {
    name: "sign-in",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M14 3h7v18h-7M3 12h13m-5-5 5 5-5 5"/></g>"#,
};
static SIGN_OUT: Icon = Icon {
    name: "sign-out",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M10 3H3v18h7m-1-9h12m-5-5 5 5-5 5"/></g>"#,
};
static CLOSE: Icon = Icon {
    name: "clear-selection",
    view: 24.,
    body: r#"<path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" stroke-width="1.7"/>"#,
};

fn copy_value(key: &str, value: &str, style: TextStyle, c: &crate::theme::Colors) -> El {
    let copied = value.to_owned();
    row()
        .key(key)
        .min_w(0.)
        .center_y()
        .radius(4.)
        .hover(c.text.alpha(0.05))
        .role("button")
        .label(format!("Copy {value}"))
        .help(format!("Click to copy: {value}"))
        .focusable(true)
        .focus_ring(2., 1., c.accent)
        .child(text(value).font(style).color(c.text).truncate())
        .on_press(move |s: &mut Sesh, tx: &mut Tx| {
            s.dispatch(Command::CopyText(copied.clone()), tx)
        })
}

fn detail_row(key: &str, title: &str, value: &str, c: &crate::theme::Colors) -> El {
    row()
        .w_full()
        .min_h(28.)
        .gap(12.)
        .center_y()
        .child(label(title, c.muted))
        .child(el().grow(1.))
        .child(copy_value(key, value, BODY, c).shrink())
}

fn toolbar_band(key: &str) -> El {
    row()
        .key(key)
        .h(HEADER)
        .pt(4.)
        .px(TOOLBAR_MARGIN)
        .center_y()
        .window_drag()
}

fn trailing_toolbar_band(key: &str, cx: &Cx<Sesh>) -> El {
    toolbar_band(key).pr(TOOLBAR_MARGIN + cx.chrome_insets().trailing)
}

fn inspector_copy_value(key: &str, value: &str, style: TextStyle, c: &crate::theme::Colors) -> El {
    copy_value(key, value, style, c)
        .h(CONTROL_HEIGHT)
        .radius(5.)
        .px(4.)
}

fn credential_toolbar(s: &Sesh, c: &crate::theme::Colors) -> El {
    row()
        .key("credential-toolbar")
        .grow(1.)
        .min_w(0.)
        .center_y()
        .gap(8.)
        .child(text("Active credentials").font(LABEL).color(c.text))
        .child(el().grow(1.))
        .children(s.initialized.then(|| {
            small(s.data.credentials.len().to_string(), c.muted).help("Active credential profiles")
        }))
}

fn switch(key: &str, title: &str, checked: bool, command: Command, c: &crate::theme::Colors) -> El {
    row()
        .key(key)
        .gap(12.)
        .center_y()
        .role("switch")
        .label(title)
        .checked(checked)
        .focusable(true)
        .focus_ring(2., 2., c.accent)
        .on_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(command.clone(), tx))
        .child(
            el().size(34., 20.)
                .radius(10.)
                .fill(if checked { c.accent } else { c.element })
                .border(1., if checked { c.accent } else { c.border })
                .child(
                    el().key(format!("{key}-knob"))
                        .size(14., 14.)
                        .radius(7.)
                        .fill(if checked { Color::WHITE } else { c.muted })
                        .absolute(if checked { 17. } else { 3. }, 3.)
                        .motion(rune::tok::motion::SNAPPY),
                ),
        )
        .child(label(title, c.text))
}

fn external_link(key: &str, title: &str, url: &str, c: &crate::theme::Colors) -> El {
    let url = url.to_owned();
    row()
        .key(key)
        .h(30.)
        .gap(6.)
        .center_y()
        .focusable(true)
        .role("link")
        .label(title)
        .help(&url)
        .hover(c.text.alpha(0.05))
        .radius(5.)
        .px(6.)
        .child(label(title, c.info))
        .child(icon(&EXTERNAL, 13.).color(c.info))
        .on_press(move |s: &mut Sesh, tx: &mut Tx| s.open_url(&url, tx))
}

fn label(value: impl Into<String>, color: Color) -> El {
    text(value.into()).font(BODY).color(color).truncate()
}
fn small(value: impl Into<String>, color: Color) -> El {
    text(value.into()).font(SMALL).color(color).truncate()
}
fn divider(color: Color) -> El {
    el().w_full().h(1.).fill(color)
}

fn button(
    key: impl Into<String>,
    title: impl Into<String>,
    command: Command,
    c: &crate::theme::Colors,
) -> El {
    button_with_icon(key, title, command, None, c)
}

fn button_with_icon(
    key: impl Into<String>,
    title: impl Into<String>,
    command: Command,
    leading: Option<&'static Icon>,
    c: &crate::theme::Colors,
) -> El {
    button_with_icon_state(key, title, command, leading, false, c)
}

fn button_with_icon_state(
    key: impl Into<String>,
    title: impl Into<String>,
    command: Command,
    leading: Option<&'static Icon>,
    disabled: bool,
    c: &crate::theme::Colors,
) -> El {
    let title = title.into();
    let alpha = if disabled { 0.4 } else { 1. };
    let mut control = row()
        .key(key.into())
        .h(CONTROL_HEIGHT)
        .px(12.)
        .gap(8.)
        .center()
        .radius(6.)
        .fill(c.element.alpha(c.element.a * alpha))
        .role("button")
        .label(&title)
        .children(leading.map(|glyph| icon(glyph, 16.).color(c.muted.alpha(c.muted.a * alpha))))
        .child(label(title, c.text.alpha(c.text.a * alpha)));
    if disabled {
        control = control.disabled(true).inert();
    } else {
        control = control
            .hover(c.control_hover)
            .press(c.control_press)
            .focusable(true)
            .focus_ring(2., 1., c.accent)
            .on_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(command.clone(), tx));
    }
    control
}

fn icon_button(
    key: &str,
    title: &str,
    glyph: &'static Icon,
    command: Command,
    c: &crate::theme::Colors,
) -> El {
    colored_icon_button(key, title, glyph, command, c.muted, c)
}

fn colored_icon_button(
    key: &str,
    title: &str,
    glyph: &'static Icon,
    command: Command,
    color: Color,
    c: &crate::theme::Colors,
) -> El {
    row()
        .key(key)
        .size(24., 26.)
        .center()
        .radius(5.)
        .hover(c.control_hover)
        .press(c.control_press)
        .focusable(true)
        .role("button")
        .label(title)
        .help(title)
        .focus_ring(2., 1., c.accent)
        .child(icon(glyph, 16.).color(color))
        .on_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(command.clone(), tx))
}

fn dropdown_trigger(
    title: &str,
    leading: Option<&'static Icon>,
    show_chevron: bool,
    muted: bool,
    k: &Kit,
    c: &crate::theme::Colors,
) -> El {
    row()
        .h(CONTROL_HEIGHT)
        .px(12.)
        .gap(8.)
        .center_y()
        .radius(6.)
        .fill(c.element)
        .border(1., c.border)
        .children(leading.map(|glyph| icon(glyph, 16.).color(c.muted)))
        .child(
            label(title, if muted { c.muted } else { c.text })
                .grow(1.)
                .min_w(0.),
        )
        .children(show_chevron.then(|| icon(k.glyph.chevron_down, 14.).color(c.muted)))
}

fn favorite_button(key: &str, pinned: bool, command: Command, c: &crate::theme::Colors) -> El {
    colored_icon_button(
        key,
        if pinned {
            "Remove from favorites"
        } else {
            "Add to favorites"
        },
        if pinned { &STAR_FILLED } else { &STAR },
        command,
        if pinned { c.accent } else { c.muted },
        c,
    )
}

fn list_row() -> El {
    row()
        .h(LIST_ROW_HEIGHT)
        .w_full()
        .px(10.)
        .gap(8.)
        .center_y()
        .radius(6.)
}

fn list_cell(value: &str, style: TextStyle, color: Color) -> El {
    text(value)
        .font(style)
        .color(color)
        .truncate()
        .help_when_truncated(value)
        .min_w(0.)
}

fn account_columns(
    row: El,
    name: &str,
    account_id: &str,
    profile: Option<&str>,
    color: Color,
    c: &crate::theme::Colors,
) -> El {
    row.child(list_cell(name, BODY, color).w(152.).grow(3.).shrink())
        .child(
            list_cell(account_id, SMALL.mono(), c.muted)
                .w_frac(0.28)
                .max_w(94.),
        )
        .children(profile.map(|name| {
            list_cell(name, SMALL.mono(), c.muted)
                .w(56.)
                .grow(1.)
                .shrink()
        }))
}

fn credential_expiry(expiration_ts: Option<i64>, now_ts: i64, c: &crate::theme::Colors) -> El {
    let seconds = expiration_ts.map(|ts| ts - now_ts);
    let (fraction, color, time_color, caption) = match seconds {
        None => (0., c.muted, c.muted, "Unknown".into()),
        Some(seconds) => {
            let (color, time_color) = if seconds <= 0 {
                (c.danger, c.danger_text)
            } else if seconds < 3600 {
                (c.warning, c.warning_text)
            } else {
                (c.accent, c.muted)
            };
            (
                (seconds as f32 / (12. * 3600.)).clamp(0., 1.),
                color,
                time_color,
                remaining(seconds),
            )
        }
    };
    row()
        .w_frac(EXPIRY_WIDTH_FRACTION)
        .max_w(EXPIRY_WIDTH)
        .gap(6.)
        .center_y()
        .child(
            el().w(0.)
                .grow(1.)
                .min_w(0.)
                .max_w(34.)
                .h(3.)
                .radius(1.5)
                .fill(c.muted.alpha(0.18))
                .child(el().w_frac(fraction).h_full().radius(1.5).fill(color)),
        )
        .child(
            list_cell(&caption, SMALL, time_color)
                .w(52.)
                .shrink()
                .align(rune::Align::End),
        )
}

fn disabled_button(
    key: &str,
    title: &str,
    command: Command,
    disabled: bool,
    c: &crate::theme::Colors,
) -> El {
    button_with_icon_state(key, title, command, None, disabled, c).w_full()
}

fn session_actions(name: &str, authenticated: bool) -> Vec<(String, Command)> {
    [
        (
            if authenticated {
                "Sign out…"
            } else {
                "Sign in"
            },
            if authenticated {
                Command::SignOut
            } else {
                Command::Login
            },
        ),
        ("Edit session…", Command::EditSession),
        ("Open SSO portal", Command::Portal),
        ("Delete session…", Command::DeleteSession),
    ]
    .into_iter()
    .map(|(label, command)| {
        (
            label.into(),
            Command::SessionAction(name.into(), Box::new(command)),
        )
    })
    .collect()
}

fn account_actions(s: &Sesh, id: &str) -> Vec<(String, Command)> {
    let mut items = vec![
        ("Set credentials".into(), Command::SetCredentials),
        ("Open AWS Console".into(), Command::Console),
        ("Copy account ID".into(), Command::CopyAccount),
        ("Copy account name".into(), Command::CopyName),
        ("Toggle favorite".into(), Command::TogglePin),
        ("New group…".into(), Command::NewGroup),
    ];
    items.extend(
        s.groups()
            .iter()
            .cloned()
            .map(|group| (format!("Move to {group}"), Command::SetGroup(Some(group)))),
    );
    items.push(("Remove from group".into(), Command::SetGroup(None)));
    let mut items = items
        .into_iter()
        .map(|(label, command)| {
            (
                label,
                Command::AccountAction(id.to_owned(), Box::new(command)),
            )
        })
        .collect::<Vec<_>>();
    let credentials = s
        .data
        .credentials
        .iter()
        .filter(|credential| {
            credential.account_id == id && Some(&credential.session_name) == s.data.session.as_ref()
        })
        .collect::<Vec<_>>();
    items.extend(credentials.iter().map(|credential| {
        (
            if credentials.len() == 1 {
                "Clear credential…".into()
            } else {
                format!("Clear credential: {}…", credential.profile_name)
            },
            Command::ClearCredential(Sesh::credential_key(credential)),
        )
    }));
    items
}

fn toolbar_menu(
    key: &'static str,
    title: &str,
    items: Vec<(String, Command)>,
    c: &crate::theme::Colors,
) -> El {
    row()
        .key(key)
        .size(24., 26.)
        .center()
        .radius(5.)
        .role("button")
        .label(title)
        .focusable(true)
        .focus_ring(2., 1., c.accent)
        .help(title)
        .hover(c.control_hover)
        .child(icon(&MORE, 16.).color(c.muted))
        .on_press(move |s: &mut Sesh| {
            s.context_menu = Some(ContextMenu {
                point: rune::PointerPress { x: 400., y: HEADER },
                anchor: Some(key),
                items: items.clone(),
            });
        })
}

fn toolbar(s: &Sesh, cx: &Cx<Sesh>, pane_width: f32, c: &crate::theme::Colors) -> El {
    let native_inset = if cfg!(target_os = "macos") && cx.titlebar_inset() > 0. {
        82.
    } else {
        0.
    };
    let capsule_width = native_inset + 60.;
    let open = s.appearance.sidebar_visible;
    let clearance = if open {
        (s.appearance.sidebar_width - capsule_width + 4.).max(16.)
    } else {
        16.
    };
    let mut status = row()
        .key("organization-toolbar")
        .center_y()
        .gap(12.)
        .grow(1.)
        .min_w(0.);
    if s.screen == Screen::Accounts {
        status = status.child(label(s.data.session.as_deref().unwrap_or("Sesh"), c.text).min_w(0.));
        if s.data.session.is_some() && s.account_list_known() {
            let count = s.data.accounts.len();
            status = status.child(small(
                format!(
                    "{count} {}",
                    if count == 1 { "account" } else { "accounts" }
                ),
                c.muted,
            ));
        }
        status = status.child(el().grow(1.));
        if s.data.session.is_some() {
            status = status.child(icon_button(
                "toolbar-login",
                if s.authenticated() {
                    "Sign out"
                } else {
                    "Sign in"
                },
                if s.authenticated() {
                    &SIGN_OUT
                } else {
                    &SIGN_IN
                },
                if s.authenticated() {
                    Command::SignOut
                } else {
                    Command::Login
                },
                c,
            ));
        }
        status = status.child(icon_button(
            "toolbar-refresh",
            "Refresh",
            &REFRESH,
            Command::Refresh,
            c,
        ));
        if let Some(session) = &s.data.session {
            status = status.child(toolbar_menu(
                "session-menu",
                "Organization actions",
                session_actions(session, s.authenticated()),
                c,
            ));
        }
    } else if s.screen == Screen::Settings {
        status = status.child(label("Settings", c.text));
    } else if s.screen == Screen::AccessSets {
        status = status
            .child(label("Access sets", c.text))
            .child(el().grow(1.))
            .child(icon_button(
                "create-access-set",
                "Create access set",
                &PLUS,
                Command::NewAccessSet,
                c,
            ));
    } else if s.screen == Screen::Projects {
        status = status
            .child(label("Projects", c.text))
            .child(el().grow(1.))
            .child(icon_button(
                "create-project",
                "Open or create project",
                &PLUS,
                Command::NewProject,
                c,
            ));
    } else {
        status = credential_toolbar(s, c);
    }
    let toolbar = if s.screen == Screen::Settings {
        trailing_toolbar_band("window-toolbar", cx)
    } else {
        toolbar_band("window-toolbar")
    }
    .motion(rune::tok::motion::SNAPPY);
    let toolbar = match s.screen {
        Screen::AccessSets | Screen::Projects => {
            let sidebar_width = if open {
                s.appearance.sidebar_width + 1.
            } else {
                0.
            };
            toolbar
                .pin(Some(0.), Some(0.), None, None)
                .w(sidebar_width + pane_width)
        }
        Screen::Settings => toolbar.pin(Some(0.), Some(0.), Some(0.), None),
        _ => toolbar.pin(Some(0.), Some(0.), Some(pane_width + 1.), None),
    };
    toolbar
        .child(
            row()
                .key("titlebar-island")
                .w(capsule_width)
                .h(32.)
                .center_y()
                .px(6.)
                .gap(2.)
                .child(
                    el().key("island-background")
                        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                        .radius(12.)
                        .fill(c.element)
                        .border(1., c.border.alpha(0.55))
                        .shadow(2., 7., Color::BLACK.alpha(0.24))
                        .opacity(if open { 0. } else { 1. })
                        .motion(rune::tok::motion::SNAPPY)
                        .inert(),
                )
                .child(el().key("native-control-clearance").w(native_inset).h(26.))
                .child(
                    icon_button(
                        "toolbar-sidebar",
                        "Toggle sidebar",
                        &SIDEBAR,
                        Command::ToggleSidebar,
                        c,
                    )
                    .expanded(open),
                )
                .child(
                    icon_button("toolbar-commands", "Commands", &SEARCH, Command::Palette, c).help(
                        format!(
                            "Commands · {}",
                            platform::shortcut_label("commands", &s.appearance.shortcuts)
                        ),
                    ),
                ),
        )
        .child(
            el().key("toolbar-clearance")
                .w(clearance)
                .motion(rune::tok::motion::SNAPPY),
        )
        .child(status)
}

fn sidebar_item(
    key: impl Into<String>,
    title: &str,
    selected: bool,
    c: &crate::theme::Colors,
) -> El {
    list_row()
        .key(key.into())
        .fill(if selected {
            c.element
        } else {
            Color::TRANSPARENT
        })
        .hover(c.text.alpha(0.05))
        .focusable(true)
        .role("button")
        .label(title)
        .focus_selected(selected)
}

fn sidebar(s: &Sesh, cx: &Cx<Sesh>, theme_fingerprint: u64, c: &crate::theme::Colors) -> El {
    let width = s.appearance.sidebar_width;
    const TOP_PADDING: f32 = 12.;
    const HEADING_HEIGHT: f32 = 24.;
    const NAV_PADDING: f32 = 8.;
    let organization_height = TOP_PADDING
        + HEADING_HEIGHT
        + (s.data.sessions.len() + 1) as f32 * (LIST_ROW_HEIGHT + SIDEBAR_ROW_GAP);
    let scrollable = cx
        .layout_with("organizations-scroll", move |rect| {
            organization_height > rect[3]
        })
        .unwrap_or(false);
    let mut stamp = DefaultHasher::new();
    theme_fingerprint.hash(&mut stamp);
    width.to_bits().hash(&mut stamp);
    s.screen.hash(&mut stamp);
    s.initialized.hash(&mut stamp);
    s.data.session.hash(&mut stamp);
    s.data.sessions.len().hash(&mut stamp);
    for session in &s.data.sessions {
        session.name.hash(&mut stamp);
        session.authenticated.hash(&mut stamp);
    }
    s.data.credentials.len().hash(&mut stamp);
    s.access_sets.sets.as_ref().map(Vec::len).hash(&mut stamp);
    s.updates.installing().hash(&mut stamp);
    s.updates.can_install().hash(&mut stamp);
    if let Some(release) = &s.updates.available {
        release.version.hash(&mut stamp);
        release.command.is_some().hash(&mut stamp);
    }
    s.projects.list.as_ref().map(Vec::len).hash(&mut stamp);
    scrollable.hash(&mut stamp);

    rune::memo::memo("sidebar-pane", stamp.finish(), || {
        let mut organizations = col()
            .w_full()
            .gap(SIDEBAR_ROW_GAP)
            .px(10.)
            .pt(TOP_PADDING)
            .child(
                row().h(HEADING_HEIGHT).px(7.).center_y().child(
                    text("Organizations")
                        .font(TextStyle::new(12., 600.))
                        .color(c.muted),
                ),
            );
        for session in &s.data.sessions {
            let name = session.name.clone();
            let menu_name = name.clone();
            let authenticated = session.authenticated;
            let selected = s.data.session.as_ref() == Some(&name) && s.screen == Screen::Accounts;
            organizations = organizations.child(
                sidebar_item(format!("session-{name}"), &name, selected, c)
                    .help(if authenticated {
                        "Signed in"
                    } else {
                        "Signed out"
                    })
                    .child(
                        row().w(17.).center().child(
                            el().size(8., 8.)
                                .radius(4.)
                                .fill(if authenticated {
                                    c.accent
                                } else {
                                    Color::TRANSPARENT
                                })
                                .border(1.5, if authenticated { c.accent } else { c.muted }),
                        ),
                    )
                    .child(
                        label(&name, if authenticated { c.text } else { c.muted })
                            .grow(1.)
                            .min_w(0.),
                    )
                    .on_press(move |s: &mut Sesh, tx: &mut Tx| {
                        s.dispatch(Command::Session(name.clone()), tx)
                    })
                    .on_secondary_press(move |s: &mut Sesh, point, _| {
                        let live_auth = s.session_authenticated(&menu_name);
                        s.context_menu = Some(ContextMenu {
                            point,
                            anchor: None,
                            items: session_actions(&menu_name, live_auth),
                        })
                    }),
            );
        }
        organizations = organizations.child(
            sidebar_item("new-session", "Add SSO session", false, c)
                .child(icon(&PLUS, 17.).color(c.muted))
                .child(label("Add SSO session", c.text))
                .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::NewSession, tx)),
        );
        let update = s.updates.available.as_ref().map(|release| {
            let installing = s.updates.installing();
            let title = if installing {
                "Updating Sesh…".to_owned()
            } else {
                format!("Update to {}", release.version)
            };
            let help = if release.command.is_some() {
                "Copy the command that updates Sesh"
            } else {
                "Download the update and restart Sesh"
            };
            sidebar_item("update-navigation", &title, false, c)
                .help(help)
                .disabled(!s.updates.can_install())
                .focus_ring(2., 1., c.accent)
                .child(icon(&DOWNLOAD, 17.).color(c.accent))
                .child(label(title, c.accent).grow(1.).min_w(0.))
                .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::InstallUpdate, tx))
        });
        let credentials = sidebar_item(
            "credentials-navigation",
            "Credentials",
            s.screen == Screen::Credentials,
            c,
        )
        .child(icon(&TERMINAL, 17.).color(c.muted))
        .child(label("Credentials", c.text).grow(1.).min_w(0.))
        .children(
            s.initialized
                .then(|| small(s.data.credentials.len().to_string(), c.muted)),
        )
        .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::Credentials, tx));
        let access_sets = sidebar_item(
            "access-sets-navigation",
            "Access sets",
            s.screen == Screen::AccessSets,
            c,
        )
        .child(icon(&FOLDER, 17.).color(c.muted))
        .focus_ring(2., 1., c.accent)
        .child(label("Access sets", c.text).grow(1.).min_w(0.))
        .children(
            s.access_sets
                .sets
                .as_ref()
                .map(|sets| small(sets.len().to_string(), c.muted)),
        )
        .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::AccessSets, tx));
        let projects = sidebar_item(
            "projects-navigation",
            "Projects",
            s.screen == Screen::Projects,
            c,
        )
        .child(icon(&FOLDER, 17.).color(c.muted))
        .focus_ring(2., 1., c.accent)
        .child(label("Projects", c.text).grow(1.).min_w(0.))
        .children(
            s.projects
                .list
                .as_ref()
                .map(|list| small(list.len().to_string(), c.muted)),
        )
        .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::Projects, tx));
        let settings = sidebar_item(
            "settings-navigation",
            "Settings",
            s.screen == Screen::Settings,
            c,
        )
        .child(icon(&SETTINGS, 17.).color(c.muted))
        .child(label("Settings", c.text))
        .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::Settings, tx));
        let mut organization_viewport = col().key("organizations-scroll").grow(1.).min_h(0.);
        if scrollable {
            organization_viewport = organization_viewport.scroll(ScrollSpec {
                stick_bottom: false,
            });
        }
        col()
            .key("sidebar")
            .w(width)
            .h_full()
            .pt(HEADER)
            .fill(c.panel.alpha(0.25))
            .child(organization_viewport.child(organizations))
            .child(
                col()
                    .w_full()
                    .gap(SIDEBAR_ROW_GAP)
                    .px(10.)
                    .py(NAV_PADDING)
                    .children(update)
                    .child(credentials)
                    .child(access_sets)
                    .child(projects)
                    .child(settings),
            )
    })
}

fn section_key(group: &Option<String>) -> String {
    match group {
        None => "favorites".into(),
        Some(group) if group.is_empty() => "other".into(),
        Some(group) => format!("group:{group}"),
    }
}

fn section_target(key: &str) -> Option<String> {
    if key == "favorites" {
        None
    } else {
        Some(key.strip_prefix("group:").unwrap_or("").to_owned())
    }
}

fn account_row(
    s: &Sesh,
    position: usize,
    index: usize,
    show_expiry: bool,
    now_ts: i64,
    c: &crate::theme::Colors,
) -> El {
    let account = &s.data.accounts[index];
    let selected = s.selected == Some(position) || s.marked.contains(&account.account_id);
    let account_id = account.account_id.clone();
    let title = account.name.clone();
    let key = Sesh::account_row_key(&account.account_id);
    let selection_id = account_id.clone();
    let action_id = account_id.clone();
    let menu_id = account_id.clone();
    let dragging = s
        .dragging
        .as_ref()
        .is_some_and(|drag| drag.active && drag.ids.contains(&account_id));
    let authenticated = s.authenticated();
    let cred_index = s.preferred_credential_index(&account.account_id);
    let credential = cred_index.map(|idx| &s.data.credentials[idx]);
    let row = account_columns(
        list_row().child(favorite_button(
            &format!("favorite-{position}"),
            account.pinned,
            Command::AccountAction(account_id.clone(), Box::new(Command::TogglePin)),
            c,
        )),
        &title,
        &account_id,
        Some(
            credential
                .map(|item| item.profile_name.as_str())
                .or(account.last_profile.as_deref())
                .unwrap_or(""),
        ),
        if selected {
            c.selected_text
        } else if authenticated {
            c.text
        } else {
            c.muted
        },
        c,
    )
    .children(show_expiry.then(|| {
        cred_index.map_or_else(
            || el().w_frac(EXPIRY_WIDTH_FRACTION).max_w(EXPIRY_WIDTH),
            |idx| credential_expiry(s.credential_expiration(idx), now_ts, c),
        )
    }));
    let row = row
        .key(key)
        .fill(if selected {
            c.selection
        } else {
            Color::TRANSPARENT
        })
        .hover(c.text.alpha(0.035))
        .role("row")
        .label(&title)
        .focus_selected(selected)
        .focusable(true)
        .focus_ring(2., -2., c.accent);
    let row = if dragging { row.opacity(0.3) } else { row };
    row.on_press(move |s: &mut Sesh, tx: &mut Tx| {
        if let Some(position) = s.account_position(&selection_id) {
            s.select_account(position, tx);
        }
    })
    .on_double_press(move |s: &mut Sesh, tx: &mut Tx| {
        s.dispatch(
            Command::AccountAction(action_id.clone(), Box::new(Command::SetCredentials)),
            tx,
        )
    })
    .on_secondary_press(move |s: &mut Sesh, point, _| {
        if s.account_position(&menu_id).is_some() {
            s.context_menu = Some(ContextMenu {
                point,
                anchor: None,
                items: account_actions(s, &menu_id),
            });
        }
    })
    .on_drag(move |s: &mut Sesh, drag, tx| match drag.phase {
        Phase::Down => {
            s.suppress_account_press = false;
            if s.account_position(&account_id).is_none() {
                return;
            }
            let point = drag.window_point();
            let rect = [point[0] - drag.x, point[1] - drag.y, drag.w, drag.h];
            let mut sections: Vec<_> = s
                .entries()
                .iter()
                .cloned()
                .filter_map(|entry| match entry {
                    Entry::Heading { group, .. } => Some(section_key(&group)),
                    _ => None,
                })
                .collect();
            if sections.is_empty() {
                sections.push("other".into());
            }
            s.section_bounds.retain(|key, _| sections.contains(key));
            let ids = if s.marked.contains(&account_id) {
                s.targets()
                    .into_iter()
                    .map(|a| a.account_id.clone())
                    .collect()
            } else {
                vec![account_id.clone()]
            };
            s.dragging = Some(AccountDrag {
                ids,
                label: title.clone(),
                rect,
                origin: [rect[0], rect[1]],
                pointer: drag.window_point(),
                target: None,
                active: false,
                marked: if s.marked.contains(&account_id) {
                    s.marked.clone()
                } else {
                    Default::default()
                },
                selected: if s.marked.contains(&account_id) {
                    s.selected.and_then(|position| {
                        s.visible()
                            .get(position)
                            .map(|index| s.data.accounts[*index].account_id.clone())
                    })
                } else {
                    Some(account_id.clone())
                },
            });
        }
        Phase::Move => {
            let point = drag.window_point();
            let target = s
                .section_bounds
                .iter()
                .find(|(_, r)| {
                    point[0] >= r[0]
                        && point[0] <= r[0] + r[2]
                        && point[1] >= r[1]
                        && point[1] <= r[1] + r[3]
                })
                .map(|(key, _)| section_target(key))
                .filter(|target| {
                    s.dragging.as_ref().is_some_and(|drag| {
                        s.data
                            .accounts
                            .iter()
                            .filter(|account| drag.ids.contains(&account.account_id))
                            .any(|account| match target {
                                None => !account.pinned,
                                Some(group) => {
                                    account.pinned
                                        || account.group.as_deref().unwrap_or("") != group
                                }
                            })
                    })
                });
            if let Some(current) = &mut s.dragging {
                current.active |= drag.dx.hypot(drag.dy) > 4.;
                current.rect[0] = current.origin[0] + drag.dx;
                current.rect[1] = current.origin[1] + drag.dy;
                current.pointer = point;
                current.target = target;
            }
        }
        Phase::Up => {
            if let Some(current) = s.dragging.take()
                && current.active
            {
                s.suppress_account_press = true;
                s.marked = current.marked;
                s.selected = current
                    .selected
                    .as_deref()
                    .and_then(|id| s.account_position(id));
                s.inspect();
                if !drag.cancelled()
                    && let Some(target) = current.target
                {
                    apply_drop(s, &current.ids, target);
                }
                tx.focus("account-list", false);
            }
        }
    })
}

fn apply_drop(s: &mut Sesh, ids: &[String], target: Option<String>) {
    let accounts: Vec<_> = s
        .data
        .accounts
        .iter()
        .filter(|a| ids.contains(&a.account_id))
        .cloned()
        .collect();
    for account in accounts {
        let name = s.data.session.clone();
        match &target {
            None => {
                if !account.pinned {
                    s.request(
                        "pinAccount",
                        json!({"name": name, "accountId": account.account_id, "pinned": true}),
                    );
                }
            }
            Some(group) => {
                if account.pinned {
                    s.request(
                        "pinAccount",
                        json!({"name": name, "accountId": account.account_id, "pinned": false}),
                    );
                }
                let group = (!group.is_empty()).then(|| group.clone());
                if account.group != group {
                    s.request("setAccountGroup", json!({"name": name, "accountId": account.account_id, "group": group.unwrap_or_default()}));
                }
            }
        }
    }
}

fn account_list(s: &Sesh, now_ts: i64, c: &crate::theme::Colors) -> El {
    let sections = s.list_sections();
    let list_version = s.list_version();
    let show_expiry = s.index.has_session_credentials;
    let (height, gap) = (LIST_ROW_HEIGHT, LIST_ROW_GAP);
    let mut content = col().key("account-rows").w_full().gap(6.);
    let has_accounts = sections.iter().any(|section| !section.accounts.is_empty());
    for AccountSection {
        group,
        heading,
        accounts,
    } in sections.iter()
    {
        let section = section_key(group);
        let target = s
            .dragging
            .as_ref()
            .is_some_and(|drag| drag.active && drag.target.as_ref() == Some(group));
        let mut block = col()
            .key(format!("section-{section}"))
            .w_full()
            .radius(7.)
            .gap(6.)
            .border(1., if target { c.accent } else { Color::TRANSPARENT });
        if let Some((count, collapsed)) = *heading {
            let title = match group.as_deref() {
                None => "Favorites",
                Some("") => "Other accounts",
                Some(group) => group,
            };
            let mut header = row()
                .key(format!("heading-{section}"))
                .h(32.)
                .px(10.)
                .gap(8.)
                .center_y()
                .child(small(if collapsed { "›" } else { "⌄" }, c.muted))
                .child(text(title).font(TextStyle::new(12., 600.)).color(c.muted))
                .child(small(count.to_string(), c.muted));
            if let Some(group) = group {
                let toggle = group.clone();
                header = header
                    .role("button")
                    .label(title)
                    .expanded(!collapsed)
                    .focusable(true)
                    .on_press(move |s: &mut Sesh, tx: &mut Tx| {
                        s.dispatch(Command::ToggleGroup(toggle.clone()), tx)
                    });
                if !group.is_empty() {
                    let group = group.clone();
                    header = header.on_secondary_press(move |s: &mut Sesh, point, _| {
                        s.context_menu = Some(ContextMenu {
                            point,
                            anchor: None,
                            items: vec![
                                ("Rename group…".into(), Command::RenameGroup(group.clone())),
                                ("Remove group…".into(), Command::RemoveGroup(group.clone())),
                            ],
                        });
                    });
                }
            }
            block = block.child(header);
        }
        let accounts = Rc::clone(accounts);
        let keys = Rc::clone(&accounts);
        let colors = *c;
        let rows = col()
            .key(format!("rows-{section}"))
            .w_full()
            .gap(gap)
            .growth(rune::GrowthSpec {
                spring: rune::Spring::NONE,
                ..Default::default()
            })
            .virtual_rows_version(list_version)
            .virtual_rows_key_with(
                accounts.len(),
                height + gap,
                move |s: &Sesh, index, emit| {
                    let id = &s.data.accounts[keys[index].1].account_id;
                    let mut buf = [0u8; 40];
                    let mut cursor = std::io::Cursor::new(&mut buf[..]);
                    if write!(cursor, "account-{id}").is_ok() {
                        let len = cursor.position() as usize;
                        if let Ok(key) = std::str::from_utf8(&buf[..len]) {
                            emit(key);
                            return;
                        }
                    }
                    let owned = Sesh::account_row_key(id);
                    emit(&owned);
                },
                move |s: &Sesh, index| {
                    let (position, account) = accounts[index];
                    account_row(s, position, account, show_expiry, now_ts, &colors)
                },
            );
        block = block.child(rows);
        block = block.on_drawn_layout_tx(move |s: &mut Sesh, rect, tx| {
            s.section_bounds.insert(section.clone(), rect);
            tx.live_only();
        });
        content = content.child(block);
    }
    if !has_accounts && s.initialized && (s.data.session.is_some() || s.data.sessions.is_empty()) {
        content = content.child(
            col()
                .h(180.)
                .center()
                .gap(10.)
                .child(label(
                    if s.data.session.is_some() && !s.account_list_known() {
                        "Sign in to see accounts"
                    } else if s.search.text.is_empty() {
                        "No accounts"
                    } else {
                        "No matching accounts"
                    },
                    c.muted,
                ))
                .children((s.data.session.is_none()).then(|| {
                    button(
                        "empty-add-session",
                        "Add SSO session",
                        Command::NewSession,
                        c,
                    )
                })),
        );
    }
    col()
        .key("account-scroll")
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
}

fn credential_row(
    s: &Sesh,
    position: usize,
    index: usize,
    now_ts: i64,
    c: &crate::theme::Colors,
) -> El {
    let credential = &s.data.credentials[index];
    let selected = if s.marked_credentials.is_empty() {
        s.selected == Some(position)
    } else {
        s.marked_credentials
            .contains(&Sesh::credential_key(credential))
    };
    let account_name = if credential.account_name.trim().is_empty() {
        &credential.account_id
    } else {
        &credential.account_name
    };
    account_columns(
        list_row(),
        account_name,
        &credential.account_id,
        Some(&credential.profile_name),
        if selected { c.selected_text } else { c.text },
        c,
    )
    .key(format!("account-{position}"))
    .fill(if selected {
        c.selection
    } else {
        Color::TRANSPARENT
    })
    .hover(c.text.alpha(0.035))
    .role("row")
    .label(format!(
        "{account_name}, profile {}",
        credential.profile_name
    ))
    .focus_selected(selected)
    .focusable(true)
    .focus_ring(2., -2., c.accent)
    .child(
        list_cell(&credential.role_name, SMALL, c.muted)
            .w(0.)
            .grow(1.),
    )
    .child(credential_expiry(s.credential_expiration(index), now_ts, c))
    .on_press(move |s: &mut Sesh, tx: &mut Tx| s.select_account(position, tx))
    .on_secondary_press(move |s: &mut Sesh, point, _| {
        let Some(credential) = s.data.credentials.get(index) else {
            return;
        };
        let key = Sesh::credential_key(credential);
        let items = vec![
            (
                "Copy profile".into(),
                Command::CopyText(credential.profile_name.clone()),
            ),
            (
                "Copy account ID".into(),
                Command::CopyText(credential.account_id.clone()),
            ),
            (
                "Copy account name".into(),
                Command::CopyText(credential.account_name.clone()),
            ),
            ("Clear credential…".into(), Command::ClearCredential(key)),
        ];
        s.context_menu = Some(ContextMenu {
            point,
            anchor: None,
            items,
        });
    })
}

fn credentials_list(s: &Sesh, now_ts: i64, c: &crate::theme::Colors) -> El {
    let visible = Rc::new(s.visible().clone());
    let list_version = s.list_version();
    let colors = *c;
    let mut container = col().w_full().gap(LIST_ROW_GAP);
    if !visible.is_empty() {
        container = container.child(
            col()
                .key("credential-rows")
                .w_full()
                .gap(LIST_ROW_GAP)
                .growth(rune::GrowthSpec {
                    spring: rune::Spring::NONE,
                    ..Default::default()
                })
                .virtual_rows_version(list_version)
                .virtual_rows_key_with(
                    visible.len(),
                    LIST_ROW_HEIGHT + LIST_ROW_GAP,
                    |_s: &Sesh, position, emit| {
                        let mut buf = [0u8; 32];
                        let mut cursor = std::io::Cursor::new(&mut buf[..]);
                        if write!(cursor, "account-{position}").is_ok() {
                            let len = cursor.position() as usize;
                            if let Ok(key) = std::str::from_utf8(&buf[..len]) {
                                emit(key);
                                return;
                            }
                        }
                        let owned = format!("account-{position}");
                        emit(&owned);
                    },
                    move |s: &Sesh, position| {
                        credential_row(s, position, visible[position], now_ts, &colors)
                    },
                ),
        );
    }
    if s.data.credentials.is_empty() {
        container = container.child(
            col()
                .h(200.)
                .center()
                .child(label("No active credentials", c.muted)),
        );
    }
    col()
        .key("account-scroll")
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(container)
}

fn workspace(s: &Sesh, now_ts: i64, k: &Kit, c: &crate::theme::Colors) -> El {
    let search = TextInput::new(&s.search)
        .width(None)
        .text_style(BODY)
        .placeholder(if s.screen == Screen::Credentials {
            "Search profiles, accounts or roles"
        } else {
            "Search accounts, IDs or roles"
        })
        .label(if s.screen == Screen::Credentials {
            "Search credential profiles"
        } else {
            "Search accounts"
        })
        .leading_icon(&SEARCH)
        .height(CONTROL_HEIGHT)
        .on_edit(|s: &mut Sesh| &mut s.search)
        .on_change(|s: &mut Sesh, tx| {
            s.flush_preferences();
            s.selected = None;
            s.marked.clear();
            s.marked_credentials.clear();
            s.account = None;
            tx.scroll_to_instant("account-scroll", 0., 0.);
        })
        .on_submit(|s: &mut Sesh, tx| {
            s.selected = Some(0);
            s.inspect();
            tx.focus("account-list", false);
        })
        .on_key(|s: &mut Sesh, event, tx| {
            if event.key == Key::Down {
                s.selected = Some(0);
                s.inspect();
                tx.focus("account-list", false);
                true
            } else {
                false
            }
        })
        .build(k)
        .key("account-search");
    col()
        .key("account-list")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .pt(HEADER + 10.)
        .px(12.)
        .gap(12.)
        .focusable(true)
        .role("list")
        .label(if s.screen == Screen::Credentials {
            "Active credentials"
        } else {
            "Accounts"
        })
        .child(search)
        .child(if s.screen == Screen::Credentials {
            credentials_list(s, now_ts, c)
        } else {
            account_list(s, now_ts, c)
        })
}

fn access_set_actions(name: &str) -> Vec<(String, Command)> {
    vec![
        (
            "Edit access set…".into(),
            Command::EditAccessSet(name.into()),
        ),
        (
            "Delete access set…".into(),
            Command::DeleteAccessSet(name.into()),
        ),
    ]
}

fn assume_set_button(s: &Sesh, key: &str, name: &str, c: &crate::theme::Colors) -> El {
    let enabled = s.can_assume_access_set(name);
    let color = if enabled {
        c.muted
    } else {
        c.muted.alpha(c.muted.a * 0.4)
    };
    let control = colored_icon_button(
        key,
        &format!("Assume access set {name}"),
        &ASSUME_SET,
        Command::AssumeAccessSet(name.into()),
        color,
        c,
    );
    if enabled {
        control
    } else {
        control.disabled(true).focusable(false).inert()
    }
}

fn access_set_workspace(
    s: &Sesh,
    cx: &Cx<Sesh>,
    width: f32,
    width_limits: (f32, f32),
    k: &Kit,
    c: &crate::theme::Colors,
) -> El {
    let sets = &s.access_sets;
    let mut list = col()
        .key("access-set-scroll")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(LIST_ROW_GAP)
        .padding(3.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("list")
        .label("Saved access sets");
    let mut visible = sets.visible().peekable();
    if visible.peek().is_none() && (sets.sets.is_some() || sets.load_error.is_some()) {
        let (title, description) = match &sets.sets {
            None => ("Access sets unavailable", ""),
            Some(sets) if sets.is_empty() => (
                "No access sets yet",
                "Create a set to keep related AWS profiles together.",
            ),
            Some(_) => ("No matching access sets", "Try a different search."),
        };
        list = list.child(
            col()
                .gap(6.)
                .padding(12.)
                .child(label(title, c.text))
                .child(text(description).font(SMALL).color(c.muted).wrap()),
        );
    }
    for set in visible {
        let name = set.name.clone();
        let assume = Command::AssumeAccessSet(name.clone());
        let menu_name = name.clone();
        let selected = sets.selected.as_ref() == Some(&name);
        let count = set.profiles.len();
        list = list.child(
            sidebar_item(
                crate::access_sets::row_key(&name),
                &format!("{name}, {count} profiles"),
                selected,
                c,
            )
            .fill(if selected {
                c.selection
            } else {
                Color::TRANSPARENT
            })
            .focus_ring(2., 1., c.accent)
            .child(icon(&FOLDER, 16.).color(c.muted))
            .child(label(&name, c.text).grow(1.).min_w(0.))
            .child(small(count.to_string(), c.muted))
            .child(assume_set_button(
                s,
                &format!("assume-row-{name}"),
                &name,
                c,
            ))
            .on_press(move |s: &mut Sesh, tx: &mut Tx| {
                s.dispatch(Command::SelectAccessSet(name.clone()), tx)
            })
            .on_double_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(assume.clone(), tx))
            .on_secondary_press(move |s: &mut Sesh, point, _| {
                if s.access_sets.get(&menu_name).is_some() {
                    let mut items = vec![(
                        "Assume set".into(),
                        Command::AssumeAccessSet(menu_name.clone()),
                    )];
                    items.extend(access_set_actions(&menu_name));
                    s.context_menu = Some(ContextMenu {
                        point,
                        anchor: None,
                        items,
                    });
                }
            }),
        );
    }
    let left = col()
        .w(width)
        .min_h(0.)
        .pt(HEADER + 12.)
        .px(12.)
        .gap(12.)
        .child(
            TextInput::new(&sets.search)
                .width(None)
                .text_style(BODY)
                .height(CONTROL_HEIGHT)
                .placeholder("Search access sets")
                .label("Search access sets")
                .leading_icon(&SEARCH)
                .on_edit(|s: &mut Sesh| &mut s.access_sets.search)
                .on_change(|_: &mut Sesh, tx| tx.scroll_to_instant("access-set-scroll", 0., 0.))
                .on_submit(|s: &mut Sesh, tx| {
                    let first = s.access_sets.visible().next().map(|set| set.name.clone());
                    if let Some(name) = first {
                        tx.focus_when_shown(crate::access_sets::row_key(&name), true);
                        s.dispatch(Command::SelectAccessSet(name), tx);
                    }
                })
                .build(k)
                .key("access-set-search"),
        )
        .children(sets.load_error.as_ref().map(|error| {
            col()
                .gap(6.)
                .child(text(error).font(SMALL).color(c.danger).wrap().role("alert"))
                .child(button("retry-access-sets", "Retry", Command::Refresh, c))
        }))
        .child(list);
    row()
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .child(left)
        .child(pane_separator(
            "access-set-list-resize",
            "Access set list width",
            width,
            width_limits,
            1.,
            Command::AccessSetListWidth,
            c,
        ))
        .child(access_set_details(s, cx, k, c))
}

fn project_workspace(
    s: &Sesh,
    cx: &Cx<Sesh>,
    width: f32,
    width_limits: (f32, f32),
    k: &Kit,
    c: &crate::theme::Colors,
) -> El {
    let projects = &s.projects;
    let mut list = col()
        .key("project-scroll")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(LIST_ROW_GAP)
        .padding(3.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("list")
        .label("Trusted projects");
    let visible = projects.visible();
    if visible.is_empty() && (projects.list.is_some() || projects.load_error.is_some()) {
        let (title, description) = if projects.list.is_none() {
            ("Projects unavailable", "")
        } else if projects.count() == 0 && projects.draft.is_none() {
            (
                "No projects yet",
                "Open a repository folder to inspect or generate awsesh.toml and manage trust.",
            )
        } else {
            ("No matching projects", "Try a different search.")
        };
        list = list.child(
            col()
                .gap(8.)
                .padding(12.)
                .child(label(title, c.text))
                .child(text(description).font(SMALL).color(c.muted).wrap())
                .child(button(
                    "empty-new-project",
                    "Open or create project…",
                    Command::NewProject,
                    c,
                )),
        );
    }
    for project in visible {
        let key = crate::projects::project_key(project).to_owned();
        let selected = projects.selected.as_deref() == Some(key.as_str());
        let needs_trust = crate::projects::project_needs_trust(project);
        let dot_color = if !project.file_exists || project.parse_error.is_some() {
            c.danger
        } else if needs_trust {
            c.accent
        } else {
            c.muted
        };
        let count = project.targets.len();
        list = list.child(
            sidebar_item(
                crate::projects::row_key(&key),
                &format!("{}, {} targets", project.name, count),
                selected,
                c,
            )
            .fill(if selected {
                c.selection
            } else {
                Color::TRANSPARENT
            })
            .focus_ring(2., 1., c.accent)
            .child(icon(&FOLDER, 16.).color(dot_color))
            .child(label(&project.name, c.text).grow(1.).min_w(0.))
            .child(small(count.to_string(), c.muted))
            .on_press(move |s: &mut Sesh, tx: &mut Tx| {
                s.dispatch(Command::SelectProject(key.clone()), tx)
            }),
        );
    }
    let left = col()
        .w(width)
        .min_h(0.)
        .pt(HEADER + 12.)
        .px(12.)
        .gap(12.)
        .child(
            TextInput::new(&projects.search)
                .width(None)
                .text_style(BODY)
                .height(CONTROL_HEIGHT)
                .placeholder("Search projects")
                .label("Search projects")
                .leading_icon(&SEARCH)
                .on_edit(|s: &mut Sesh| &mut s.projects.search)
                .on_change(|_: &mut Sesh, tx| tx.scroll_to_instant("project-scroll", 0., 0.))
                .build(k)
                .key("project-search"),
        )
        .children(projects.load_error.as_ref().map(|error| {
            col()
                .gap(6.)
                .child(text(error).font(SMALL).color(c.danger).wrap().role("alert"))
                .child(button("retry-projects", "Retry", Command::Refresh, c))
        }))
        .child(list);
    row()
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .child(left)
        .child(pane_separator(
            "project-list-resize",
            "Project list width",
            width,
            width_limits,
            1.,
            Command::AccessSetListWidth,
            c,
        ))
        .child(project_details(s, cx, c))
}

fn project_details(s: &Sesh, cx: &Cx<Sesh>, c: &crate::theme::Colors) -> El {
    let selected = s.projects.selected();
    let mut pane = col()
        .key("project-details")
        .grow(1.)
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .gap(12.)
        .fill(c.panel.alpha(0.25))
        .role("region")
        .label("Project details")
        .child(
            trailing_toolbar_band("project-heading", cx)
                .w_full()
                .pl(12.)
                .children(selected.map(|project| {
                    let needs_trust = crate::projects::project_needs_trust(project);
                    row()
                        .grow(1.)
                        .min_w(0.)
                        .center_y()
                        .gap(8.)
                        .child(label(&project.name, c.text).grow(1.).min_w(0.))
                        .children(needs_trust.then(|| {
                            button(
                                "trust-all-project",
                                "Trust all",
                                Command::TrustProject(None),
                                c,
                            )
                        }))
                        .child(button(
                            "add-project-target",
                            "Add target…",
                            Command::EditProjectTarget(None),
                            c,
                        ))
                        .children((!project.scope_key.is_empty()).then(|| {
                            button(
                                "revoke-project-trust",
                                "Revoke trust",
                                Command::RevokeProject(None),
                                c,
                            )
                        }))
                })),
        );

    let Some(project) = selected else {
        return pane.child(
            col()
                .grow(1.)
                .center()
                .gap(8.)
                .padding(24.)
                .child(label("Select or open a project", c.muted))
                .child(
                    text("Create awsesh.toml files visually and manage worktree-shared trust for CLI and AI agents.")
                        .font(SMALL)
                        .color(c.muted)
                        .wrap(),
                )
                .child(button(
                    "center-new-project",
                    "Open or create project…",
                    Command::NewProject,
                    c,
                )),
        );
    };

    let mut content = col()
        .key("project-targets-scroll")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(16.)
        .pb(16.)
        .gap(10.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    content = content.child(
        col()
            .gap(4.)
            .child(
                text(if project.display_path != "awsesh.toml" && !project.display_path.is_empty() {
                    format!("{} ({})", project.directory, project.display_path)
                } else {
                    project.directory.clone()
                })
                .font(SMALL)
                .color(c.muted)
                .wrap(),
            )
            .children((!project.file_exists && !project.targets.is_empty()).then(|| {
                text("awsesh.toml was not found at this path. You can revoke its saved trust or add targets to recreate it.")
                    .font(SMALL)
                    .color(c.danger)
                    .wrap()
            }))
            .children(project.parse_error.as_ref().map(|error| {
                text(format!("awsesh.toml error: {error}"))
                    .font(SMALL)
                    .color(c.danger)
                    .wrap()
                    .role("alert")
            })),
    );

    if project.targets.is_empty() {
        content = content.child(
            col()
                .gap(8.)
                .padding(16.)
                .radius(8.)
                .fill(c.element)
                .border(1., c.border)
                .child(label("No targets yet", c.text))
                .child(
                    text("Add a target (such as dev or prod) to generate awsesh.toml and automatically approve trust for this repository and its git worktrees.")
                        .font(SMALL)
                        .color(c.muted)
                        .wrap(),
                )
                .child(button(
                    "empty-add-project-target",
                    "Add first target…",
                    Command::EditProjectTarget(None),
                    c,
                )),
        );
    } else {
        for target in &project.targets {
            let t_name = target.name.clone();
            let status_color = match target.status.as_str() {
                "trusted" => c.accent,
                "changed" => c.danger,
                _ => c.muted,
            };
            let status_label = match target.status.as_str() {
                "trusted" => "Trusted",
                "changed" => "Changed",
                _ => "Untrusted",
            };
            let role_text = target.role.as_deref().unwrap_or("auto role");
            let region_text = target.region.as_deref().unwrap_or("default region");
            let mut card = col()
                .key(format!("project-target-{}", target.name))
                .w_full()
                .padding(12.)
                .gap(6.)
                .radius(8.)
                .fill(c.element)
                .border(1., c.border)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.)
                        .child(label(&target.name, c.text).grow(1.).min_w(0.))
                        .child(text(status_label).font(SMALL).color(status_color))
                        .children(
                            (target.status != "trusted" && project.file_exists).then(|| {
                                button(
                                    format!("trust-target-{}", t_name),
                                    "Trust",
                                    Command::TrustProject(Some(t_name.clone())),
                                    c,
                                )
                            }),
                        )
                        .child(button(
                            format!("edit-target-{}", t_name),
                            "Edit…",
                            Command::EditProjectTarget(Some(t_name.clone())),
                            c,
                        ))
                        .child(button(
                            format!("remove-target-{}", t_name),
                            "Remove",
                            Command::RemoveProjectTarget(t_name.clone()),
                            c,
                        )),
                )
                .child(
                    text(format!(
                        "{} · {} · {}",
                        target.account_id, role_text, region_text
                    ))
                    .font(SMALL)
                    .color(c.muted)
                    .wrap(),
                );
            if let Some(url) = &target.start_url {
                card = card.child(text(url).font(SMALL).color(c.muted).wrap());
            }
            if let Some(prev_acct) = &target.previous_account_id {
                let prev_role = target.previous_role.as_deref().unwrap_or("auto");
                card = card.child(
                    text(format!("Previously approved: {prev_acct} ({prev_role})"))
                        .font(SMALL)
                        .color(c.danger)
                        .wrap(),
                );
            }
            content = content.child(card);
        }
    }

    pane = pane.child(content);
    pane
}

fn access_set_details(s: &Sesh, cx: &Cx<Sesh>, k: &Kit, c: &crate::theme::Colors) -> El {
    let selected = s.access_sets.selected();
    let pane = col()
        .key("access-set-details")
        .grow(1.)
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .gap(12.)
        .fill(c.panel.alpha(0.25))
        .role("region")
        .label("Access set details")
        .child(
            trailing_toolbar_band("access-set-heading", cx)
                .w_full()
                .pl(12.)
                .children(selected.map(|set| {
                    row()
                        .grow(1.)
                        .min_w(0.)
                        .center_y()
                        .gap(8.)
                        .child(list_cell(&set.name, LABEL, c.text).shrink())
                        .child(
                            small(set.profiles.len().to_string(), c.muted)
                                .help("Profiles in this access set"),
                        )
                        .child(el().grow(1.))
                        .child(
                            assume_set_button(s, "assume-access-set", &set.name, c)
                                .fill(c.selection),
                        )
                        .child(icon_button(
                            "add-access-profile",
                            if s.data.sessions.is_empty() {
                                "Add SSO session"
                            } else {
                                "Add profile"
                            },
                            &PLUS,
                            Command::EditAccessProfile(None),
                            c,
                        ))
                        .child(toolbar_menu(
                            "access-set-menu",
                            "Access set actions",
                            access_set_actions(&set.name),
                            c,
                        ))
                })),
        );
    let content = col().grow(1.).min_h(0.).px(12.).gap(12.);
    let Some(set) = selected else {
        if s.access_sets.sets.is_none() {
            return pane;
        }
        let description = if s.access_sets.sets.as_ref().is_some_and(Vec::is_empty) {
            "Create an access set to keep related AWS profiles together."
        } else {
            "Select an access set to see its profiles and assume them together."
        };
        return pane.child(
            content
                .center()
                .gap(10.)
                .child(icon(&FOLDER, 28.).color(c.muted))
                .child(text("AWS access sets").font(TITLE).color(c.text))
                .child(
                    text(description)
                        .max_w(300.)
                        .align(rune::Align::Center)
                        .font(BODY)
                        .color(c.muted)
                        .wrap(),
                ),
        );
    };
    let search = TextInput::new(&s.access_sets.profile_search)
        .width(None)
        .text_style(BODY)
        .height(CONTROL_HEIGHT)
        .placeholder("Search accounts, aliases, IDs or roles")
        .label("Search access set profiles")
        .leading_icon(&SEARCH)
        .on_edit(|s: &mut Sesh| &mut s.access_sets.profile_search)
        .on_change(|_: &mut Sesh, tx| tx.scroll_to_instant("access-profile-scroll", 0., 0.))
        .build(k)
        .key("access-profile-search");
    let mut visible = s.access_sets.visible_profiles(set).peekable();
    let no_matches = visible.peek().is_none();
    let mut profiles = col()
        .key("access-profile-scroll")
        .grow(1.)
        .min_h(0.)
        .gap(LIST_ROW_GAP)
        .w_full()
        .pb(16.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("list")
        .label("Access set profiles");
    for profile in visible {
        let account_name = profile.account_name();
        let alias = &profile.alias;
        let edit = Command::EditAccessProfile(Some(alias.clone()));
        let remove = Command::RemoveAccessProfile(alias.clone());
        let items = vec![
            ("Edit profile…".into(), edit.clone()),
            ("Remove profile…".into(), remove.clone()),
        ];
        profiles = profiles.child(
            account_columns(
                list_row(),
                account_name,
                &profile.account_id,
                Some(&profile.alias),
                c.text,
                c,
            )
            .key(format!("access-profile-{}", profile.alias))
            .role("listitem")
            .label(format!("{account_name}, profile {}", profile.alias))
            .hover(c.text.alpha(0.035))
            .on_secondary_press(move |s: &mut Sesh, point, _| {
                s.context_menu = Some(ContextMenu {
                    point,
                    anchor: None,
                    items: items.clone(),
                });
            })
            .child(
                list_cell(&profile.role_name, SMALL, c.muted)
                    .w(58.)
                    .grow(1.)
                    .shrink(),
            )
            .child(
                list_cell(&profile.session_name, SMALL, c.muted)
                    .w(58.)
                    .shrink(),
            )
            .child(
                row()
                    .gap(2.)
                    .child(icon_button(
                        &format!("edit-access-profile-{alias}"),
                        &format!("Edit profile {alias}"),
                        &EDIT,
                        edit,
                        c,
                    ))
                    .child(icon_button(
                        &format!("remove-access-profile-{alias}"),
                        &format!("Remove profile {alias}"),
                        &REMOVE,
                        remove,
                        c,
                    )),
            ),
        );
    }
    let profiles = profiles.children(no_matches.then(|| {
        let (title, description) = if set.profiles.is_empty() {
            ("No profiles yet", "Add a profile before assuming this set.")
        } else {
            ("No matching profiles", "Try a different search.")
        };
        col()
            .gap(6.)
            .padding(12.)
            .role("status")
            .child(label(title, c.text))
            .child(text(description).font(SMALL).color(c.muted).wrap())
    }));
    pane.child(content.child(search).child(profiles))
}

fn group_picker(
    s: &Sesh,
    bulk: bool,
    k: &Kit,
    layers: &mut Vec<El>,
    c: &crate::theme::Colors,
) -> El {
    let targets = s.targets();
    let current = shared_group(&targets).flatten();
    let mut options = select::options(s.groups());
    options.push(ComboboxOption::new("__create_group", "New group…"));
    if targets.iter().any(|account| account.group.is_some()) {
        options.push(ComboboxOption::new("__remove_group", "Remove from group"));
    }
    let title = current.as_deref().unwrap_or("Add to group");
    let trigger = if bulk {
        dropdown_trigger(title, Some(&FOLDER), true, false, k, c)
            .w_full()
            .hover(c.control_hover)
    } else {
        row()
            .h(CONTROL_HEIGHT)
            .gap(7.)
            .center_y()
            .radius(5.)
            .px(4.)
            .hover(c.text.alpha(0.05))
            .child(icon(&FOLDER, 15.).color(c.muted))
            .child(label(title, c.muted))
    }
    .role("combobox")
    .label("Account group")
    .a11y_value(title)
    .focusable(true)
    .focus_ring(2., 1., c.accent);
    Combobox::new("group-picker", &s.groups, &options, |s: &mut Sesh| {
        &mut s.groups
    })
    .label("Account group")
    .trigger(trigger)
    .current(current.as_deref())
    .on_choose(|s: &mut Sesh, value, tx| {
        let command = match value {
            "__create_group" => Command::NewGroup,
            "__remove_group" => Command::SetGroup(None),
            group => Command::SetGroup(Some(group.into())),
        };
        s.dispatch(command, tx);
    })
    .build(k, layers)
}

fn bulk_account_actions(
    s: &Sesh,
    targets: &[&crate::sdk::Account],
    k: &Kit,
    layers: &mut Vec<El>,
    c: &crate::theme::Colors,
) -> El {
    let action = |key, title, command, glyph| {
        button_with_icon(key, title, command, Some(glyph), c)
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .justify_start()
    };
    let favorite_button = |key, title, pinned, glyph| {
        let disabled = targets.iter().all(|account| account.pinned == pinned);
        button_with_icon_state(key, title, Command::Pin(pinned), Some(glyph), disabled, c)
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .justify_start()
    };

    col()
        .w_full()
        .gap(16.)
        .child(
            col()
                .gap(7.)
                .child(small("Organize", c.muted))
                .child(group_picker(s, true, k, layers, c))
                .child(
                    row()
                        .gap(8.)
                        .child(favorite_button("bulk-pin", "Favorite", true, &STAR))
                        .child(favorite_button(
                            "bulk-unpin",
                            "Unfavorite",
                            false,
                            &STAR_OFF,
                        )),
                ),
        )
        .child(
            col()
                .gap(7.)
                .child(small("Copy", c.muted))
                .child(
                    row()
                        .gap(8.)
                        .child(action(
                            "bulk-copy-ids",
                            "Copy IDs",
                            Command::CopyAccount,
                            k.glyph.copy,
                        ))
                        .child(action(
                            "bulk-copy-names",
                            "Copy names",
                            Command::CopyName,
                            k.glyph.copy,
                        )),
                )
                .children(s.bulk_copy_notice.as_ref().map(|(message, _)| {
                    small(message, c.muted)
                        .key("bulk-copy-notice")
                        .role("status")
                        .label(message)
                })),
        )
        .child(divider(c.border))
        .child(col().w_full().children(targets.iter().map(|account| {
            let group = if account.pinned {
                "Favorites"
            } else {
                account.group.as_deref().unwrap_or("Other accounts")
            };
            account_columns(
                list_row(),
                &account.name,
                &account.account_id,
                None,
                c.text,
                c,
            )
            .key(format!("selected-account-{}", account.account_id))
            .child(list_cell(group, SMALL, c.muted).w(82.).shrink())
        })))
}

fn inspector(
    s: &Sesh,
    cx: &Cx<Sesh>,
    width: f32,
    width_limits: (f32, f32),
    k: &Kit,
    layers: &mut Vec<El>,
    c: &crate::theme::Colors,
) -> El {
    let mut heading = trailing_toolbar_band("inspector-heading", cx)
        .pl(14.)
        .gap(4.);
    let mut panel = col().key("inspector").w_full().pt(12.).px(18.).gap(12.);
    let credential_count = if s.screen == Screen::Credentials {
        s.selected_credentials().len()
    } else {
        0
    };
    let clear_credential_selection = || {
        icon_button(
            "clear-credential-selection",
            "Clear selection",
            &CLOSE,
            Command::ClearSelection,
            c,
        )
    };
    let credential_clear_button = |key, title, command| {
        disabled_button(key, title, command, s.busy(), c)
            .fill(c.danger.alpha(0.18))
            .border(1., c.danger.alpha(0.45))
            .child(icon(&REMOVE, 15.).color(c.danger))
    };
    if credential_count > 1 {
        heading = heading
            .child(
                list_cell(
                    &format!("{credential_count} profiles selected"),
                    LABEL,
                    c.text,
                )
                .grow(1.),
            )
            .child(clear_credential_selection());
        panel = panel.child(credential_clear_button(
            "clear-selected-credentials",
            "Clear selected credentials",
            Command::RemoveSelectedCredentials,
        ));
    } else if s.screen == Screen::Credentials {
        if let Some(credential) = s.credential() {
            let signed_in = s.session_authenticated(&credential.session_name);
            let expiration = chrono::DateTime::parse_from_rfc3339(&credential.expiration)
                .map(|expiration| {
                    expiration
                        .with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_else(|_| credential.expiration.clone());
            heading = heading
                .child(
                    inspector_copy_value(
                        "copy-credential-profile",
                        &credential.profile_name,
                        TextStyle::new(16., 600.),
                        c,
                    )
                    .shrink(),
                )
                .child(el().grow(1.))
                .child(clear_credential_selection());
            panel = panel
                .child(detail_row(
                    "copy-credential-name",
                    "Account",
                    &credential.account_name,
                    c,
                ))
                .child(detail_row(
                    "copy-credential-account",
                    "Account ID",
                    &credential.account_id,
                    c,
                ))
                .child(detail_row(
                    "copy-credential-role",
                    "Role",
                    &credential.role_name,
                    c,
                ))
                .child(detail_row(
                    "copy-credential-session",
                    "Organization",
                    &credential.session_name,
                    c,
                ))
                .child(detail_row(
                    "copy-credential-region",
                    "Region",
                    credential.region.as_deref().unwrap_or("Default"),
                    c,
                ))
                .child(detail_row(
                    "copy-credential-expiration",
                    "Expires",
                    &expiration,
                    c,
                ))
                .child(
                    disabled_button(
                        "renew-credential",
                        "Renew credentials",
                        Command::RenewCredential,
                        s.busy() || !signed_in,
                        c,
                    )
                    .fill(c.selection)
                    .border(1., c.accent.alpha(0.2)),
                )
                .children((!signed_in).then(|| {
                    text(format!("Sign in to {} to renew.", credential.session_name))
                        .font(SMALL)
                        .color(c.muted)
                        .wrap()
                }))
                .child(
                    credential_clear_button(
                        "remove-credential",
                        "Clear credential",
                        Command::RemoveCredential,
                    )
                    .fill(c.element),
                );
        } else {
            heading = heading.child(label("Select a credential profile", c.muted).shrink());
        }
    } else if let targets = s.targets()
        && targets.len() > 1
    {
        heading = heading
            .child(
                list_cell(
                    &format!("{} accounts selected", targets.len()),
                    LABEL,
                    c.text,
                )
                .grow(1.),
            )
            .child(icon_button(
                "bulk-clear",
                "Clear selection",
                &CLOSE,
                Command::ClearSelection,
                c,
            ));
        panel = panel
            .key("bulk-inspector")
            .child(bulk_account_actions(s, &targets, k, layers, c));
    } else if let Some(account) = &s.account {
        heading = heading
            .child(
                inspector_copy_value(
                    "copy-account-name",
                    &account.name,
                    TextStyle::new(16., 600.),
                    c,
                )
                .shrink(),
            )
            .child(el().grow(1.))
            .child(
                favorite_button("inspector-favorite", account.pinned, Command::TogglePin, c)
                    .size(CONTROL_HEIGHT, CONTROL_HEIGHT)
                    .hover(c.text.alpha(0.05)),
            );
        panel = panel.child(
            row()
                .center_y()
                .gap(8.)
                .child(
                    inspector_copy_value("copy-account-id", &account.account_id, SMALL.mono(), c)
                        .shrink(),
                )
                .child(el().grow(1.))
                .child(group_picker(s, false, k, layers, c)),
        );
        let authenticated = s.authenticated();
        let choose_role = authenticated && account.roles_loaded;
        let loading_roles =
            authenticated && !account.roles_loaded && s.roles_loading(&account.account_id);
        let role_selected = account.roles_loaded && s.role.is_some();
        let role_label = if !authenticated {
            "Sign in to load roles"
        } else if !account.roles_loaded {
            if loading_roles {
                ""
            } else {
                "Retry loading roles"
            }
        } else {
            s.role.as_deref().unwrap_or("Select a role")
        };
        let mut trigger = dropdown_trigger(role_label, None, choose_role, false, k, c).w_full();
        if loading_roles {
            trigger = trigger.disabled(true);
        } else if choose_role {
            trigger = trigger
                .role("combobox")
                .label("Role")
                .a11y_value(role_label)
                .focusable(true)
                .focus_ring(2., 1., c.accent)
                .hover(c.control_hover);
        } else {
            let command = if authenticated {
                Command::LoadRoles
            } else {
                Command::Login
            };
            trigger = trigger
                .role("button")
                .label(role_label)
                .focusable(true)
                .focus_ring(2., 1., c.accent)
                .hover(c.control_hover)
                .on_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(command.clone(), tx));
        }
        let roles = select::options(&account.roles);
        let role = Combobox::new("role", &s.roles, &roles, |s: &mut Sesh| &mut s.roles)
            .label("Role")
            .placeholder("Select a role")
            .current(s.role.as_deref())
            .width(width - 36.)
            .trigger(trigger)
            .disabled(!choose_role)
            .on_choose(|s: &mut Sesh, role, tx| s.dispatch(Command::SelectRole(role.into()), tx))
            .build(k, layers);
        let preferred = account.preferred_role == s.role && s.role.is_some();
        panel = panel.child(
            col().gap(6.).child(label("Role", c.text)).child(
                row()
                    .gap(8.)
                    .center_y()
                    .child(role.grow(1.).min_w(0.))
                    .child(
                        colored_icon_button(
                            "prefer-role",
                            if preferred {
                                "Default role"
                            } else {
                                "Use this role by default"
                            },
                            &PREFERRED_ROLE,
                            Command::PreferRole,
                            if preferred {
                                c.accent
                            } else {
                                c.muted.alpha(c.muted.a * 0.75)
                            },
                            c,
                        )
                        .disabled(!role_selected || preferred || s.busy()),
                    ),
            ),
        );
        let region = TextInput::new(&s.region)
            .width(None)
            .text_style(BODY)
            .placeholder("eu-north-1")
            .label("Region")
            .height(CONTROL_HEIGHT)
            .on_edit(|s: &mut Sesh| &mut s.region)
            .on_change(|s: &mut Sesh, tx| s.schedule_preference("setRegion", tx))
            .on_submit(|s: &mut Sesh, _| s.flush_preferences())
            .build(k)
            .key("region");
        let profile = TextInput::new(&s.profile)
            .width(None)
            .text_style(BODY)
            .placeholder(if loading_roles { "" } else { "default" })
            .label("CLI profile")
            .height(CONTROL_HEIGHT)
            .disabled(!role_selected)
            .on_edit(|s: &mut Sesh| &mut s.profile)
            .on_change(|s: &mut Sesh, tx| s.schedule_preference("setProfile", tx))
            .on_submit(|s: &mut Sesh, _| s.flush_preferences())
            .build(k)
            .key("profile");
        let dark = s.appearance.dark(cx.system_dark());
        // Light surfaces can already be white, so leave room for a visible hover highlight.
        let (console_fill, console_hover) = if dark {
            (c.element, c.control_hover)
        } else {
            (c.element.mix(c.text, 0.15), Color::WHITE.alpha(0.7))
        };
        panel = panel
            .child(col().gap(6.).child(label("Region", c.text)).child(region))
            .child(
                col().gap(6.).child(label("CLI profile", c.text)).child(
                    row()
                        .gap(8.)
                        .center_y()
                        .child(profile.grow(1.).min_w(0.))
                        .child(
                            icon_button(
                                "generate-profile",
                                "Generate profile from account and role",
                                &GENERATE_PROFILE,
                                Command::GenerateProfile,
                                c,
                            )
                            .size(CONTROL_HEIGHT, CONTROL_HEIGHT)
                            .fill(c.element)
                            .disabled(!role_selected),
                        ),
                ),
            )
            .child(
                row()
                    .gap(8.)
                    .child(
                        disabled_button(
                            "set-credentials",
                            "Set credentials",
                            Command::SetCredentials,
                            !authenticated || !role_selected || s.busy() || s.preferences_dirty(),
                            c,
                        )
                        .fill(c.selection)
                        .border(1., c.accent.alpha(0.2))
                        .grow(1.)
                        .min_w(0.),
                    )
                    .child(
                        button("open-console", "Console", Command::Console, c)
                            .fill(console_fill)
                            .hover(console_hover)
                            .disabled(!role_selected || s.busy())
                            .child(icon(&EXTERNAL, 14.).color(c.muted)),
                    ),
            )
            .children((!authenticated).then(|| {
                button(
                    "sign-in-organization",
                    "Sign in to this organization",
                    Command::Login,
                    c,
                )
                .w_full()
            }));
    } else if s.data.session.is_some() {
        heading = heading.child(label("Select an account", c.muted).shrink());
    }
    if s.screen == Screen::Credentials {
        panel = panel.child(divider(c.border)).child(
            disabled_button(
                "clear-all-credentials",
                "Clear all credentials",
                Command::ClearAllCredentials,
                s.data.credentials.is_empty() || s.busy(),
                c,
            )
            .border(1., c.danger.alpha(0.45))
            .child(icon(&CLEAR_ALL, 15.).color(c.danger)),
        );
    }
    row()
        .key("inspector-pane")
        .instant_changes()
        .h_full()
        .child(pane_separator(
            "inspector-resize",
            "Inspector width",
            width,
            width_limits,
            -1.,
            Command::InspectorWidth,
            c,
        ))
        .child(
            col().w(width).h_full().min_h(0.).child(heading).child(
                col()
                    .grow(1.)
                    .min_h(0.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(panel),
            ),
        )
}

fn settings(s: &Sesh, k: &Kit, layers: &mut Vec<El>, c: &crate::theme::Colors) -> El {
    let mut appearance = col()
        .w_full()
        .gap(18.)
        .child(text("Appearance").font(TITLE).color(c.text))
        .child(label("Color mode", c.text));
    let mut modes = row().gap(8.);
    for mode in ["system", "light", "dark"] {
        modes = modes.child(
            button(
                format!("appearance-{mode}"),
                match mode {
                    "system" => "System",
                    "light" => "Light",
                    _ => "Dark",
                },
                Command::Appearance(mode.into()),
                c,
            )
            .fill(if s.appearance.mode == mode {
                c.selection
            } else {
                c.element
            }),
        );
    }
    appearance = appearance
        .child(modes)
        .child(label("Theme", c.text))
        .child(
            row()
                .gap(8.)
                .center_y()
                .child(
                    Combobox::new(
                        "theme-picker",
                        &s.themes,
                        &select::options(&s.appearance.themes),
                        |s: &mut Sesh| &mut s.themes,
                    )
                    .label("Theme")
                    .current(Some(&s.appearance.theme))
                    .trigger(
                        dropdown_trigger(&s.appearance.theme, None, true, false, k, c)
                            .key("theme-dropdown")
                            .w(280.)
                            .min_w(120.)
                            .shrink()
                            .role("combobox")
                            .label("Theme")
                            .a11y_value(&s.appearance.theme)
                            .focusable(true)
                            .focus_ring(2., 1., c.accent)
                            .hover(c.control_hover),
                    )
                    .on_choose(|s: &mut Sesh, theme, tx| {
                        s.dispatch(Command::Theme(theme.into()), tx)
                    })
                    .build(k, layers),
                )
                .child(
                    button(
                        "theme-directory",
                        "Theme directory",
                        Command::OpenThemeDirectory,
                        c,
                    )
                    .child(icon(&EXTERNAL, 14.).color(c.muted)),
                ),
        )
        .child(label(
            format!("Translucency  {:.0}%", s.appearance.translucency),
            c.text,
        ))
        .child(translucency_slider(s, c));
    let mut content = col()
        .w_full()
        .max_w(840.)
        .padding(28.)
        .gap(24.)
        .child(appearance)
        .child(divider(c.border))
        .child(
            row()
                .center_y()
                .gap(12.)
                .child(
                    text("Keyboard shortcuts")
                        .font(TITLE)
                        .color(c.text)
                        .grow(1.),
                )
                .child(button("reset-shortcuts", "Reset", Command::ResetShortcuts, c).h(28.)),
        );
    for definition in platform::shortcuts() {
        let Some(recorder) = s.recorders.get(definition.id) else {
            continue;
        };
        let id = definition.id;
        let control =
            ShortcutRecorder::new(format!("shortcut-{id}"), recorder, move |s: &mut Sesh| {
                s.recorders.entry(id).or_default()
            })
            .label(definition.label)
            .width(220.)
            .on_change(move |s: &mut Sesh, shortcut, tx| {
                let mut shortcuts = s.appearance.shortcuts.clone();
                shortcuts.insert(
                    id.into(),
                    shortcut.map(ToString::to_string).unwrap_or_default(),
                );
                let shortcuts = platform::validate_shortcuts(&shortcuts).map_err(|error| {
                    s.error = true;
                    s.message = error.to_string();
                    rune::ShortcutError::Conflict
                })?;
                s.appearance.shortcuts = shortcuts;
                s.save_appearance("shortcuts", json!(s.appearance.shortcuts), tx);
                s.update_menus();
                Ok(())
            })
            .build(k);
        content = content.child(
            row()
                .w_full()
                .center_y()
                .gap(12.)
                .child(label(definition.label, c.text).grow(1.).min_w(0.))
                .child(control)
                .child(
                    button(
                        format!("clear-shortcut-{id}"),
                        "Clear",
                        Command::ClearShortcut(id),
                        c,
                    )
                    .h(28.),
                ),
        );
    }
    if cfg!(windows) {
        content = content.child(divider(c.border)).child(text("Integration").font(TITLE).color(c.text))
            .child(switch("wsl-switch", "Use WSL workspace", s.wsl_enabled, Command::UseWslWorkspace(!s.wsl_enabled), c)
                .disabled(!s.wsl_available || s.busy()))
            .child(text("Shares sessions, caches, preferences and AWS credentials with the CLI in your default WSL distribution.").font(SMALL).color(c.muted).wrap());
    }
    content = content
        .child(divider(c.border))
        .child(
            col()
                .key("about-wordmark")
                .gap(6.)
                .child(
                    text(include_str!("../assets/wordmark.txt").trim_end())
                        .font(SMALL.mono())
                        .color(c.text)
                        .label("awsesh"),
                )
                .child(small("AWS Session Manager by Elva", c.muted)),
        )
        .child(update_row(s, k, c))
        .child(
            row()
                .gap(16.)
                .child(external_link(
                    "repository-link",
                    "Sesh repository",
                    "https://github.com/elva-labs/awsesh",
                    c,
                ))
                .child(external_link(
                    "elva-link",
                    "Elva",
                    "https://elva-group.com",
                    c,
                )),
        );
    col()
        .key("settings")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .pt(HEADER)
        .child(
            col()
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(content),
        )
}

fn update_row(s: &Sesh, k: &Kit, c: &crate::theme::Colors) -> El {
    let updates = &s.updates;
    let status = updates.status();
    let ready = updates.can_install();
    let mut content = row().key("update-row").w_full().gap(12.).center_y().child(
        col()
            .grow(1.)
            .min_w(0.)
            .gap(2.)
            .child(label(format!("Version {}", update::VERSION), c.muted))
            .children(
                (!status.is_empty())
                    .then(|| small(status, if ready { c.accent } else { c.muted }).role("status")),
            ),
    );
    if let Some(release) = &updates.available {
        content = content
            .child(external_link(
                "release-notes",
                "Release notes",
                &release.url,
                c,
            ))
            .child(
                Button::new(if release.command.is_some() {
                    "Copy command"
                } else {
                    "Update and restart"
                })
                .variant(ButtonVariant::Contrast)
                .disabled(!ready)
                .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::InstallUpdate, tx))
                .build(k)
                .key("install-update"),
            );
    } else {
        content = content.child(
            Button::new("Check for updates")
                .variant(ButtonVariant::Outline)
                .disabled(!updates.can_check())
                .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::CheckForUpdates, tx))
                .build(k)
                .key("check-updates"),
        );
    }
    content
}

fn translucency_slider(s: &Sesh, c: &crate::theme::Colors) -> El {
    let value = s.appearance.translucency;
    row()
        .key("translucency")
        .w(320.)
        .h(24.)
        .center_y()
        .role("slider")
        .label("Translucency")
        .focusable(true)
        .a11y_value(format!("{value:.0} percent"))
        .range_value(f64::from(value), 0., 100.)
        .range_step(1.)
        .child(
            el().w_full()
                .h(4.)
                .radius(2.)
                .fill(c.border)
                .child(el().w_frac(value / 100.).h(4.).radius(2.).fill(c.accent)),
        )
        .child(
            el().size(12., 12.)
                .radius(6.)
                .fill(c.text)
                .absolute(value * 3.08, 6.),
        )
        .on_drag(|s: &mut Sesh, drag, tx| {
            if drag.phase == Phase::Down {
                drag.data = s.appearance.translucency;
            }
            let value = if drag.cancelled() {
                drag.data
            } else {
                (drag.x / drag.w * 100.).clamp(0., 100.)
            };
            s.dispatch(Command::Translucency(value), tx);
        })
        .on_step(|s: &mut Sesh, amount, tx| {
            tx.instant();
            s.dispatch(
                Command::Translucency(s.appearance.translucency + amount as f32),
                tx,
            );
        })
        .on_step_limit(|s: &mut Sesh, end, tx| {
            tx.instant();
            s.dispatch(Command::Translucency(if end { 100. } else { 0. }), tx)
        })
}

fn access_profile_picker(
    s: &Sesh,
    form: &crate::Form,
    name: &str,
    k: &Kit,
    layers: &mut Vec<El>,
    c: &crate::theme::Colors,
) -> Option<El> {
    if form.args.get("replaceAlias").is_none() && form.args.get("replaceProjectTarget").is_none() {
        return None;
    }
    let editor = &s.access_sets.member;
    let session = form.field("sessionName");
    let account = form.field("accountId");
    let authenticated = s.session_authenticated(session);
    let (field, state, mut options, access): (
        &'static str,
        _,
        Vec<ComboboxOption>,
        fn(&mut Sesh) -> &mut rune_kit::ComboboxState,
    ) = match name {
        "sessionName" => (
            "sessionName",
            &editor.session,
            s.data
                .sessions
                .iter()
                .map(|session| {
                    let mut option = ComboboxOption::new(&session.name, &session.name);
                    option.detail = if session.authenticated {
                        "Signed in"
                    } else {
                        "Signed out"
                    }
                    .into();
                    option
                })
                .collect(),
            |s| &mut s.access_sets.member.session,
        ),
        "accountId" => (
            "accountId",
            &editor.account,
            editor
                .accounts
                .iter()
                .filter(|account| !form.access_account_in_use(&account.account_id))
                .map(|account| {
                    let mut option = ComboboxOption::new(&account.account_id, &account.name);
                    option.detail.clone_from(&account.account_id);
                    option
                })
                .collect(),
            |s| &mut s.access_sets.member.account,
        ),
        "roleName" => (
            "roleName",
            &editor.role,
            editor
                .selected_account(form)
                .map(|item| select::options(&item.roles))
                .unwrap_or_default(),
            |s| &mut s.access_sets.member.role,
        ),
        _ => return None,
    };
    let selected = form.field(field);
    let accounts_loading = options.is_empty() && editor.accounts_load.loading();
    let roles_loading =
        options.is_empty() && (editor.accounts_load.loading() || editor.roles_load.loading());
    let (title, placeholder, search, empty, disabled) = match field {
        "sessionName" => (
            "SSO session",
            if s.data.sessions.is_empty() {
                "No SSO sessions configured"
            } else {
                "Choose an SSO session"
            },
            "Search SSO sessions",
            "Add an SSO session to continue.",
            false,
        ),
        "accountId" => (
            "AWS account",
            if accounts_loading {
                "Loading AWS accounts…"
            } else {
                "Choose an AWS account"
            },
            "Search accounts by name or ID",
            if accounts_loading {
                "Loading AWS accounts…"
            } else if editor.accounts_load.error.is_some() && options.is_empty() {
                "Could not load AWS accounts."
            } else if !authenticated && editor.accounts.is_empty() {
                "Sign in to load AWS accounts."
            } else {
                "No matching AWS accounts."
            },
            session.is_empty(),
        ),
        _ => (
            "IAM role",
            if account.is_empty() {
                "Choose an AWS account first"
            } else if roles_loading {
                "Loading IAM roles…"
            } else {
                "Choose an IAM role"
            },
            "Search IAM roles",
            if roles_loading {
                "Loading IAM roles…"
            } else if editor.roles_load.error.is_some() && options.is_empty() {
                "Could not load IAM roles."
            } else if !authenticated && options.is_empty() {
                "Sign in to load IAM roles."
            } else {
                "No matching IAM roles."
            },
            account.is_empty(),
        ),
    };
    let optional_account = field == "accountId" && form.creating_access_set();
    if optional_account && !selected.is_empty() {
        options.insert(0, ComboboxOption::new("skip-profile", "Skip first profile"));
    }
    let account_name = editor
        .account_name
        .as_deref()
        .filter(|name| !name.is_empty() && *name != account);
    if !selected.is_empty() && !options.iter().any(|option| option.id == selected) {
        let mut unavailable = ComboboxOption::new(selected, selected);
        if field == "sessionName" {
            unavailable.label = format!("{selected} (unavailable)");
        } else if field == "accountId"
            && let Some(name) = account_name
        {
            unavailable.label = name.into();
            unavailable.detail = account.into();
        }
        unavailable.disabled = true;
        options.push(unavailable);
    }
    let key = if name == "sessionName" {
        let index = form.fields.iter().position(|(key, _)| key == name)?;
        format!("form-{}-field-{index}", form.id)
    } else {
        format!("access-picker-{name}")
    };
    let account_label;
    let value = if selected.is_empty() {
        placeholder
    } else if field == "accountId"
        && let Some(name) = account_name
    {
        account_label = format!("{name} · {account}");
        &account_label
    } else {
        selected
    };
    let trigger = dropdown_trigger(value, None, true, selected.is_empty(), k, c).w_full();
    let disabled = disabled
        || form.submission.is_some()
        || (field == "sessionName" && s.data.sessions.is_empty());
    let trigger_key = key.clone();
    let picker = Combobox::new(key, state, &options, access)
        .label(title)
        .placeholder(placeholder)
        .search_placeholder(search)
        .empty_message(empty)
        .width(412.)
        .current((!selected.is_empty()).then_some(selected))
        .disabled(disabled)
        .trigger(
            trigger
                .role("combobox")
                .label(title)
                .a11y_value(value)
                .focusable(!disabled)
                .disabled(disabled)
                .focus_ring(2., 1., c.accent)
                .hover(c.control_hover)
                .on_key(move |s: &mut Sesh, event, tx| {
                    if event.key != Key::Enter
                        || event.mods.cmd
                        || event.mods.alt
                        || event.mods.ctrl
                    {
                        return false;
                    }
                    if !tx.key_repeat() {
                        let current = s
                            .form
                            .as_ref()
                            .map(|form| form.field(field))
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned);
                        for ComboboxEffect::Reveal(id) in access(s).step(ComboboxEvent::Toggle {
                            current: current.as_deref(),
                        }) {
                            tx.scroll_into_view(format!("{trigger_key}-option-{id}"));
                        }
                    }
                    true
                }),
        )
        .on_choose(move |s: &mut Sesh, value, _| {
            let value = if optional_account && value == "skip-profile" {
                ""
            } else {
                value
            };
            s.select_access_choice(field, value);
        });
    let error = match field {
        "accountId" => Some(("AWS accounts", &editor.accounts_load)),
        "roleName" => Some(("IAM roles", &editor.roles_load)),
        _ => None,
    };
    let picker = picker.build(k, layers);
    Some(
        if let Some((choices, load)) = error
            && let Some(error) = &load.error
        {
            col().gap(4.).child(picker).child(
                text(format!("Could not load {choices}: {error}"))
                    .font(SMALL)
                    .color(c.danger)
                    .wrap()
                    .role("alert"),
            )
        } else {
            picker
        },
    )
}

fn form(s: &Sesh, k: &Kit, layers: &mut Vec<El>, c: &crate::theme::Colors) -> Option<El> {
    let form = s.form.as_ref()?;
    let profile_editor =
        form.args.get("replaceAlias").is_some() || form.args.get("replaceProjectTarget").is_some();
    let creating_set = form.creating_access_set();
    let mut sheet = col()
        .key("form-dialog")
        .w(460.)
        .max_h(580.)
        .padding(24.)
        .gap(if profile_editor { 12. } else { 16. })
        .radius(12.)
        .fill(c.menu)
        .border(1., c.border)
        .shadow(12., 40., Color::BLACK.alpha(0.3))
        .role("dialog")
        .label(&form.title)
        .modal(false, |s: &mut Sesh| {
            s.form = None;
            s.access_sets.member = Default::default();
        })
        .child(text(&form.title).font(TITLE).color(c.text))
        .child(text(&form.description).font(BODY).color(c.muted).wrap());
    for (index, (name, edit)) in form.fields.iter().enumerate() {
        if creating_set && name == "sessionName" {
            sheet = sheet.child(divider(c.border)).child(
                row()
                    .center_y()
                    .gap(8.)
                    .child(label("Add first profile", c.text))
                    .child(small("Optional", c.muted)),
            );
        }
        let form_id = form.id;
        let title = match name.as_str() {
            "name" => "Organization name",
            "startUrl" => "SSO start URL",
            "ssoRegion" => "SSO region",
            "defaultRegion" => "Default AWS region",
            "group" => "Group name",
            "renamed" => "New group name",
            "accessSetName" => "Access set name",
            "alias" => "Profile alias",
            "directory" => "Project folder",
            "targetName" => "Target name",
            "projectRegion" => "AWS region",
            "sessionName" => "SSO session",
            "accountId" => "AWS account",
            "roleName" => "IAM role",
            _ => name,
        };
        let mut field = col().gap(7.).child(label(title, c.text));
        if let Some(picker) = access_profile_picker(s, form, name, k, layers, c) {
            sheet = sheet.child(field.child(picker));
            continue;
        }
        let input = TextInput::new(edit)
            .width(None)
            .text_style(BODY)
            .height(CONTROL_HEIGHT)
            .label(title)
            .placeholder(match name.as_str() {
                "startUrl" => "Organization short name or full URL".into(),
                "accessSetName" => "e.g. production-support".into(),
                "directory" => "/path/to/your/monorepo".into(),
                "targetName" => "e.g. dev or prod".into(),
                "projectRegion" => "e.g. eu-north-1".into(),
                _ => String::new(),
            })
            .disabled(
                form.submission.is_some()
                    || (name == "alias" && form.field("accountId").is_empty()),
            )
            .on_edit(move |s: &mut Sesh| {
                if let Some(form) = &mut s.form
                    && form.id == form_id
                    && let Some((_, edit)) = form.fields.get_mut(index)
                {
                    edit
                } else {
                    &mut s.inactive_edit
                }
            })
            .on_submit(|s: &mut Sesh, tx| s.dispatch(Command::Confirm, tx));
        let input = input
            .build(k)
            .key(format!("form-{}-field-{index}", form.id));
        field = field.child(input);
        if name == "directory" && cfg!(target_os = "macos") {
            field = field.child(button(
                "choose-project-folder",
                "Choose folder…",
                Command::ChooseProjectFolder,
                c,
            ));
        }
        if name == "startUrl" {
            let resolved = crate::sso_start_url(&edit.text);
            if resolved != edit.text.trim() {
                field = field.child(
                    text(format!("Resolves to: {resolved}"))
                        .key("sso-url-preview")
                        .font(SMALL)
                        .color(c.muted)
                        .wrap(),
                );
            }
        }
        sheet = sheet.child(field);
    }
    if s.error {
        sheet = sheet.child(
            text(&s.message)
                .font(SMALL)
                .color(c.danger)
                .wrap()
                .role("alert"),
        );
    }
    let confirm = disabled_button(
        "form-confirm",
        if form.submission.is_some() {
            "Saving…"
        } else if form.operation == "installUpdate" {
            "Update"
        } else if form.operation == "inspectProject" {
            "Open"
        } else if form.operation == "saveProject" && !form.fields.is_empty() {
            "Save & Trust"
        } else if form.destructive {
            "Confirm"
        } else {
            "Save"
        },
        Command::Confirm,
        form.submission.is_some(),
        c,
    )
    .w(100.)
    .fill(if form.destructive {
        c.danger.alpha(0.2)
    } else {
        c.selection
    });
    let confirm = if profile_editor {
        // Enter must reach the searchable pickers while their popovers are open.
        confirm.on_key(|s: &mut Sesh, event, tx| {
            if event.key == Key::Enter && !event.mods.cmd && !event.mods.ctrl && !event.mods.alt {
                s.dispatch(Command::Confirm, tx);
                true
            } else {
                false
            }
        })
    } else {
        confirm.default_button()
    };
    sheet = sheet.child(
        row()
            .gap(10.)
            .child(el().grow(1.))
            .child(button("form-cancel", "Cancel", Command::Cancel, c))
            .child(confirm),
    );
    Some(
        el().key("form-scrim")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(Color::BLACK.alpha(0.3))
            .center()
            .child(sheet),
    )
}

fn login(s: &Sesh, k: &Kit, c: &crate::theme::Colors, dark: bool) -> Option<El> {
    let login = s.login.as_ref()?;
    Some(
        el().key("login-scrim")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(Color::BLACK.alpha(0.3))
            .center()
            .child(
                col()
                    .key("login-dialog")
                    .w(440.)
                    .padding(24.)
                    .gap(18.)
                    .radius(12.)
                    .fill(c.menu)
                    .border(1., c.border)
                    .role("dialog")
                    .label("Sign in")
                    .modal(false, |s: &mut Sesh| {
                        if let Some(login) = s.login.take() {
                            s.request("cancelLogin", json!({"name": login.name}));
                        }
                    })
                    .child(
                        row()
                            .gap(8.)
                            .center_y()
                            .child(
                                text(format!("Sign in to {}", login.name))
                                    .key("login-title")
                                    .font(TITLE)
                                    .color(c.text)
                                    .wrap()
                                    .grow(1.)
                                    .min_w(0.),
                            )
                            .child(icon_button(
                                "cancel-login",
                                "Cancel sign-in",
                                &CLOSE,
                                Command::Cancel,
                                c,
                            )),
                    )
                    .child(
                        text(if login.code.is_empty() {
                            "Requesting a sign-in code…"
                        } else {
                            "Continue in your browser. To use a different browser or profile, copy the link. If prompted, enter this code:"
                        })
                        .font(BODY)
                        .color(c.muted)
                        .wrap(),
                    )
                    .children((!login.code.is_empty()).then(|| {
                        row().w_full().center().child(
                            row().px(16.).py(8.).radius(6.).fill(
                                if dark { c.element } else { c.panel }
                            ).child(
                            text(&login.code)
                                .key("login-code")
                                .font(TextStyle::new(24., 600.).mono())
                                .color(c.text)
                                .selectable(true),
                            ),
                        )
                    }))
                    .child(
                        row()
                            .gap(10.)
                            .child(el().grow(1.))
                            .child(
                                Button::new(if login.link_copied {
                                    "Link copied"
                                } else {
                                    "Copy link"
                                })
                                    .control_size(ControlSize::ExtraLarge)
                                    .variant(ButtonVariant::Outline)
                                    .disabled(login.url.is_empty())
                                    .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::CopyLoginLink, tx))
                                    .build(k)
                                    .key("copy-login-link"),
                            )
                            .child(
                                Button::new("Open browser")
                                    .control_size(ControlSize::ExtraLarge)
                                    .help("Open in the system default browser")
                                    .variant(ButtonVariant::Contrast)
                                    .disabled(login.url.is_empty())
                                    .on_press(|s: &mut Sesh, tx: &mut Tx| s.dispatch(Command::OpenLogin, tx))
                                    .build(k)
                                    .key("open-login"),
                            ),
                    ),
            ),
    )
}

fn palette(s: &Sesh, k: &Kit, c: &crate::theme::Colors) -> Option<El> {
    if !s.palette {
        return None;
    }
    let commands = s.commands();
    let mut results = col().key("command-rows").w_full().padding(6.).gap(2.);
    for (index, (title, command)) in commands.iter().enumerate() {
        let command = command.clone();
        results = results.child(
            row()
                .key(format!("command-{index}"))
                .w_full()
                .h(40.)
                .px(10.)
                .center_y()
                .radius(5.)
                .fill(if s.command_selected == index {
                    c.selection
                } else {
                    Color::TRANSPARENT
                })
                .hover(c.text.alpha(0.05))
                .role("button")
                .label(title)
                .focusable(true)
                .child(
                    text(title.as_str())
                        .font(TextStyle::new(14., 500.))
                        .color(c.text)
                        .truncate(),
                )
                .on_press(move |s: &mut Sesh, tx: &mut Tx| s.dispatch(command.clone(), tx)),
        );
    }
    let search = TextInput::new(&s.command_search)
        .width(None)
        .text_style(BODY)
        .placeholder("Search commands and organizations…")
        .label("Commands")
        .height(CONTROL_HEIGHT)
        .leading_icon(&SEARCH)
        .on_edit(|s: &mut Sesh| &mut s.command_search)
        .on_change(|s: &mut Sesh, tx| {
            s.command_selected = 0;
            tx.scroll_to_instant("command-scroll", 0., 0.);
        })
        .on_key(|s: &mut Sesh, event, tx| {
            match event.key {
                Key::Down => {
                    let max = s.commands().len().saturating_sub(1);
                    s.command_selected = (s.command_selected + 1).min(max);
                }
                Key::Up => s.command_selected = s.command_selected.saturating_sub(1),
                Key::Enter => {
                    let selected = s
                        .commands()
                        .get(s.command_selected)
                        .map(|(_, command)| command.clone());
                    if let Some(command) = selected {
                        s.dispatch(command, tx);
                    }
                }
                Key::Escape => s.dispatch(Command::Cancel, tx),
                _ => return false,
            }
            tx.scroll_into_view(format!("command-{}", s.command_selected));
            true
        })
        .build(k)
        .key("command-search");
    Some(
        col()
            .key("command-scrim")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(Color::BLACK.alpha(0.25))
            .pt(60.)
            .items_center()
            .child(
                col()
                    .key("command-dialog")
                    .w(560.)
                    .h(380.)
                    .radius(12.)
                    .fill(c.menu)
                    .border(1., c.border)
                    .shadow(12., 40., Color::BLACK.alpha(0.3))
                    .role("dialog")
                    .label("Command bar")
                    .modal(true, |s: &mut Sesh| {
                        s.palette = false;
                        s.command_search.focused = false;
                    })
                    .child(search)
                    .child(
                        col()
                            .key("command-scroll")
                            .grow(1.)
                            .min_h(0.)
                            .scroll(ScrollSpec {
                                stick_bottom: false,
                            })
                            .child(results),
                    ),
            ),
    )
}

fn context_menu(s: &Sesh, cx: &Cx<Sesh>, k: &Kit, layers: &mut Vec<El>) {
    let Some(context) = &s.context_menu else {
        return;
    };
    let point = context
        .anchor
        .and_then(|key| {
            cx.window_layout(key).map(|rect| rune::PointerPress {
                x: rect[0],
                y: rect[1] + rect[3] + 4.,
            })
        })
        .unwrap_or(context.point);
    let mut menu = Menu::new("context-menu")
        .trigger(el().size(0., 0.))
        .at(point.x, point.y)
        .open(true)
        .on_close(|s: &mut Sesh| s.context_menu = None);
    for (title, command) in &context.items {
        let disabled =
            matches!(command, Command::AssumeAccessSet(name) if !s.can_assume_access_set(name));
        let command = command.clone();
        menu = menu.item(
            MenuItem::new(title)
                .disabled(disabled)
                .on_select_tx(move |s: &mut Sesh, tx| s.dispatch(command.clone(), tx)),
        );
    }
    let _ = menu.build(k, layers);
}

fn pane_separator(
    key: &str,
    title: &str,
    width: f32,
    (minimum, maximum): (f32, f32),
    direction: f32,
    command: fn(f32) -> Command,
    c: &crate::theme::Colors,
) -> El {
    el().key(key).w(1.).h_full().fill(c.border).child(
        el().key(format!("{key}-handle"))
            .w(7.)
            .pin(Some(-3.), Some(0.), None, Some(0.))
            .raise()
            .cursor(rune::Cursor::ResizeColumn)
            .hover(c.accent.alpha(0.08))
            .focusable(true)
            .focus_ring(2., -2., c.accent)
            .role("separator")
            .label(title)
            .on_drag(move |s: &mut Sesh, drag, tx| {
                if drag.phase == Phase::Down {
                    drag.data = width;
                    return;
                }
                let requested = if drag.cancelled() {
                    drag.data
                } else {
                    drag.data + direction * drag.dx
                };
                let requested = requested.clamp(minimum, maximum);
                if requested != width {
                    tx.instant();
                    s.dispatch(command(requested), tx);
                }
            })
            .on_key(move |s: &mut Sesh, event, tx| {
                let delta = match event.key {
                    Key::Left => -8.,
                    Key::Right => 8.,
                    _ => return false,
                };
                let requested = (width + direction * delta).clamp(minimum, maximum);
                if requested != width {
                    tx.instant();
                    s.dispatch(command(requested), tx);
                }
                true
            }),
    )
}

pub fn view(s: &Sesh, cx: &mut Cx<Sesh>) -> El {
    let system_dark = cx.system_dark();
    let theme = s.cached_theme(system_dark);
    let dark = theme.dark;
    let c = theme.colors;
    let k = &theme.kit;
    let theme_fingerprint = theme.fingerprint;
    let now_ts = chrono::Utc::now().timestamp();
    if let Some(window) = &s.window {
        platform::apply_window_appearance(
            window,
            &s.appearance.mode,
            dark,
            s.appearance.translucency > 0.,
        );
    }
    cx.help_look(rune::HelpLook::system(dark).on_focus(true));
    cx.caption_color(c.text);
    cx.foreground(c.text);
    let mut layers = vec![];
    let open = s.appearance.sidebar_visible;
    let sidebar_width = if open {
        s.appearance.sidebar_width + 1.
    } else {
        0.
    };
    let workspace_width = cx
        .layout_with("workspace", |rect| rect[2])
        .unwrap_or(s.initial_width);
    let available_width = workspace_width - sidebar_width - 1.;
    let inspector_max = (available_width - 264.).clamp(INSPECTOR_MIN_WIDTH, INSPECTOR_MAX_WIDTH);
    let inspector_width = s
        .appearance
        .inspector_width
        .unwrap_or_else(|| {
            (available_width - PREFERRED_ACCOUNT_PANE_WIDTH)
                .clamp(INSPECTOR_MIN_WIDTH, INSPECTOR_DEFAULT_MAX_WIDTH)
        })
        .clamp(INSPECTOR_MIN_WIDTH, inspector_max);
    let access_set_list_max =
        (available_width - 300.).clamp(ACCESS_SET_LIST_MIN_WIDTH, ACCESS_SET_LIST_MAX_WIDTH);
    let access_set_list_width = s
        .appearance
        .access_set_list_width
        .clamp(ACCESS_SET_LIST_MIN_WIDTH, access_set_list_max);
    let toolbar_pane_width = if matches!(s.screen, Screen::AccessSets | Screen::Projects) {
        access_set_list_width
    } else {
        inspector_width
    };
    let mut background = el()
        .key("window-background")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .inert();
    if s.appearance.translucency > 0. {
        background = background.child(
            el().key("native-backdrop")
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .system_material(rune::SystemMaterial::Popover)
                .fill(c.background),
        );
    }
    background = background.child(
        el().key("background-tint")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(c.background.alpha(1. - s.appearance.translucency / 100.)),
    );
    let mut sidebar_viewport = col()
        .key("sidebar-viewport")
        .w(if open { s.appearance.sidebar_width } else { 0. })
        .h_full()
        .min_w(0.)
        .clip_soft(0.0)
        .motion(rune::tok::motion::SNAPPY)
        .motion_snaps()
        .child(sidebar(s, cx, theme_fingerprint, &c));
    if !open {
        sidebar_viewport = sidebar_viewport.a11y_hidden();
    }
    let mut body = row()
        .key("workspace")
        .motion(rune::tok::motion::SNAPPY)
        .grow(1.)
        .min_h(0.)
        .child(sidebar_viewport)
        .children(open.then(|| {
            pane_separator(
                "sidebar-resize",
                "Sidebar width",
                s.appearance.sidebar_width,
                (192., 400.),
                1.,
                Command::SidebarWidth,
                &c,
            )
        }));
    if s.initialized {
        body = match s.screen {
            Screen::Settings => body.child(settings(s, k, &mut layers, &c)),
            Screen::AccessSets => body.child(access_set_workspace(
                s,
                cx,
                access_set_list_width,
                (ACCESS_SET_LIST_MIN_WIDTH, access_set_list_max),
                k,
                &c,
            )),
            Screen::Projects => body.child(project_workspace(
                s,
                cx,
                access_set_list_width,
                (ACCESS_SET_LIST_MIN_WIDTH, access_set_list_max),
                k,
                &c,
            )),
            _ => body.child(workspace(s, now_ts, k, &c)).child(inspector(
                s,
                cx,
                inspector_width,
                (INSPECTOR_MIN_WIDTH, inspector_max),
                k,
                &mut layers,
                &c,
            )),
        };
    }
    let default_label = s.default_credential_label();
    let status =
        rune::memo::memo(
            "status-bar-pane",
            (
                theme_fingerprint,
                s.initialized,
                default_label,
                s.message.as_str(),
                s.error,
            ),
            || {
                row()
                    .key("status-bar")
                    .w_full()
                    .h(STATUS_HEIGHT)
                    .px(14.)
                    .center_y()
                    .gap(12.)
                    .children(s.initialized.then(|| small(default_label, c.muted)))
                    .child(el().grow(1.))
                    .child(
                        small(&s.message, if s.error { c.danger } else { c.muted })
                            .role(if s.error { "alert" } else { "status" }),
                    )
            },
        );
    let root = col()
        .key("root")
        .w_full()
        .h_full()
        .child(background)
        .child(body)
        .child(divider(c.border))
        .child(status)
        .child(toolbar(s, cx, toolbar_pane_width, &c));
    context_menu(s, cx, k, &mut layers);
    let mut form_layers = vec![];
    layers.extend(form(s, k, &mut form_layers, &c));
    layers.extend(form_layers);
    layers.extend(login(s, k, &c, dark));
    layers.extend(palette(s, k, &c));
    if let Some(drag) = &s.dragging
        && drag.active
    {
        layers.push(
            row()
                .key("account-drag")
                .absolute(drag.rect[0], drag.rect[1])
                .size(drag.rect[2], drag.rect[3])
                .radius(6.)
                .px(12.)
                .gap(12.)
                .center_y()
                .fill(c.selection)
                .border(1., c.accent.alpha(0.4))
                .shadow(5., 20., Color::BLACK.alpha(0.3))
                .inert()
                .child(icon(&BUILDING, 22.).color(c.accent))
                .child(label(
                    if drag.ids.len() > 1 {
                        format!("{} accounts", drag.ids.len())
                    } else {
                        drag.label.clone()
                    },
                    c.text,
                )),
        );
    }
    rune_kit::root(root, layers)
}

pub fn preview(s: &mut Sesh) {
    s.preview = true;
    s.initialized = true;
    s.appearance.mode = "dark".into();
    s.appearance.translucency = 0.;
    s.data = serde_json::from_value(json!({
        "sessions": (["Polaris", "Elva", "Donedev", "Rentr", "Stampen"].map(|name| json!({
            "name": name, "startUrl": "https://security.awsapps.com/start", "ssoRegion": "eu-north-1",
            "defaultRegion": "eu-north-1", "authenticated": false
        }))),
        "session": "Donedev", "accounts": ([
            ("Galleri", "258109618380"), ("Lagom-Eurovision", "471112757205"), ("Lagom-Popcorn", "821157343717"),
            ("Management", "365474014391"), ("Minecraft", "664342887370"), ("Misc", "185226997040"),
            ("Ork", "438186829307"), ("Portfolio", "696616821118")
        ].map(|(name, id)| json!({"name": name, "accountId": id, "lastProfile": format!("security-{}", name.to_lowercase()),
            "roles": [], "rolesLoaded": false, "profiles": {}, "pinned": false}))),
        "credentials": [], "collapsedGroups": []
    })).unwrap_or_default();
    s.selected = Some(3);
    s.account = s.data.accounts.get(3).cloned();
    s.sync_recorders();
    s.rebuild_index();
}

pub fn preview_authenticated(s: &mut Sesh) {
    preview(s);
    for session in &mut s.data.sessions {
        if Some(&session.name) == s.data.session.as_ref() {
            session.authenticated = true;
        }
    }
    if let Some(account) = s.data.accounts.get_mut(3) {
        account.roles = vec![
            "AdministratorAccess".into(),
            "ReadOnlyAccess".into(),
            "SecurityAudit".into(),
        ];
        account.roles_loaded = true;
        account.preferred_role = Some("AdministratorAccess".into());
        account.region = Some("eu-north-1".into());
        account
            .profiles
            .insert("AdministratorAccess".into(), "security-management".into());
    }
    if let Some(account) = s.data.accounts.get(3).cloned() {
        s.sync_inspector(account, true);
    }
    s.data.credentials = vec![crate::sdk::Credential {
        profile_name: "security-management".into(),
        account_id: "365474014391".into(),
        account_name: "Management".into(),
        role_name: "AdministratorAccess".into(),
        session_name: "Donedev".into(),
        expiration: (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
        is_default: false,
        region: Some("eu-north-1".into()),
    }];
    s.rebuild_index();
}

fn remaining(seconds: i64) -> String {
    if seconds <= 0 {
        "Expired".into()
    } else if seconds >= 3600 {
        format!("{}h {}m", seconds / 3600, seconds % 3600 / 60)
    } else if seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        "<1m".into()
    }
}
