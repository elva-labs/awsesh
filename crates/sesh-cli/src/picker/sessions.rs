use super::keybindings::Control;
use super::{Operation, Picker, Screen, actions, configuration, dialog::Dialog};
use crate::snapshot::display;
use opentui::{input::KeyEventKind, prelude::*};
use sesh_workflow::Session;
use std::{cell::RefCell, rc::Rc};

const FIELDS: [(&str, &str); 4] = [
    ("Session Name", "My Organization"),
    ("Organization", "myorg"),
    ("SSO Region", "us-east-1"),
    ("Default Region", "us-east-1"),
];

pub(super) struct Form {
    original_name: Option<String>,
    is_china: Option<bool>,
    inputs: [Input; FIELDS.len()],
    errors: [Text; FIELDS.len()],
    fields: View,
}

impl Form {
    pub(super) fn editing(&self) -> bool {
        self.inputs.iter().any(Input::is_focused)
    }
}

pub(super) fn begin_form(picker: &mut Picker, app: &App, editing: bool) {
    let (original_name, is_china, values) = if editing {
        let Some(name) = picker.highlighted() else {
            return;
        };
        let Some(session) = picker
            .snapshot
            .sessions
            .iter()
            .find(|session| session.name == name)
        else {
            return;
        };
        (
            Some(session.name.clone()),
            session.is_china,
            [
                session.name.clone(),
                organization(&session.start_url).to_owned(),
                session.sso_region.clone(),
                session.default_region.clone(),
            ],
        )
    } else {
        (
            None,
            None,
            [
                String::new(),
                String::new(),
                "us-east-1".into(),
                picker.default_region.clone(),
            ],
        )
    };
    app.blur();
    let theme = app.theme();
    let fields = View::new(app);
    let errors = FIELDS.map(|_| Text::new(app, "").fg(theme.error).visible(false));
    let inputs = std::array::from_fn(|index| {
        let (label, placeholder) = FIELDS[index];
        let input = Dialog::pointer_input(Input::new(app))
            .placeholder(placeholder)
            .set_value(&values[index]);
        Dialog::edit_colors(&input, theme, false);
        let field = View::new(app)
            .child(
                &View::new(app)
                    .row()
                    .gap(1)
                    .child(&Text::new(app, label).fg(theme.accent).bold())
                    .child(&errors[index]),
            )
            .child(&input);
        if index == 1 {
            let hint = Text::new(app, organization_hint(&values[index]))
                .fg(theme.muted)
                .height(1)
                .wrap(WrapMode::None)
                .truncate(true);
            field.add(&hint);
            input.on_change(move |_, value| {
                hint.set_text(organization_hint(value));
            });
        }
        fields.add(&field);
        input
    });
    let title = if editing {
        "Edit SSO Session"
    } else {
        "Add SSO Session"
    };
    let body = View::new(app)
        .padding_x(2)
        .gap(1)
        .child(&picker.dialog.header(
            app,
            title,
            &picker.keybindings.hint("back"),
            theme.foreground,
        ))
        .child(&fields)
        .child(
            &picker
                .dialog
                .footer(app, "tab to navigate fields", "Save", theme.highlight_bg),
        );
    picker.dialog.show(app, &body);
    picker.dialog.focus_field(&inputs[0]);
    let form = Form {
        original_name,
        is_china,
        inputs,
        errors,
        fields,
    };
    picker.screen = Screen::SessionForm(form);
    resize(picker, app);
}

pub(super) fn resize(picker: &Picker, app: &App) {
    if let Screen::SessionForm(form) = &picker.screen {
        let spacing = i32::from(app.size().1 >= 22);
        form.fields.gap(spacing).padding_edge(Edge::Bottom, spacing);
    }
}

fn organization(url: &str) -> &str {
    url.strip_prefix("https://")
        .and_then(|host| {
            host.trim_end_matches('/')
                .strip_suffix(".awsapps.com/start")
        })
        .filter(|name| !name.is_empty() && !name.contains(['.', '/']))
        .unwrap_or(url)
}

fn organization_hint(organization: &str) -> String {
    let organization = display(organization.trim());
    if organization.starts_with("https://") {
        organization
    } else {
        let organization = if organization.is_empty() {
            "myorg"
        } else {
            &organization
        };
        format!("https://{organization}.awsapps.com/start")
    }
}

pub(super) fn form_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    let advance = picker.keybindings.matches("select", key);
    let next = picker.keybindings.direct("tab", key);
    let previous = picker.keybindings.direct("shift+tab", key);
    let cancel = picker.keybindings.matches("back", key);
    if !(advance || next || previous || cancel) {
        return false;
    }
    if key.kind() != KeyEventKind::Press {
        return true;
    }
    if cancel {
        cx.app().blur();
        picker.dialog.close();
        picker.screen = Screen::Sessions;
        return true;
    }
    let Picker { screen, dialog, .. } = &mut *picker;
    let Screen::SessionForm(form) = screen else {
        return false;
    };
    if previous || next {
        let count = form.inputs.len();
        let direction = if previous { count - 1 } else { 1 };
        let field = form
            .inputs
            .iter()
            .position(Input::is_focused)
            .unwrap_or_default();
        dialog.focus_field(&form.inputs[(field + direction) % count]);
        return true;
    }
    let values = form.inputs.each_ref().map(Input::value);
    let mut valid = true;
    for (index, (error, value)) in form.errors.iter().zip(&values).enumerate() {
        let value = value.trim();
        let message = if value.is_empty() {
            "Required"
        } else if index >= 2 && !configuration::valid_region(value) {
            "Invalid region format"
        } else {
            ""
        };
        error.set_text(message).visible(!message.is_empty());
        valid &= message.is_empty();
    }
    if !valid {
        return true;
    }

    let [name, portal, sso_region, default_region] = values.each_ref().map(|value| value.trim());
    let start_url = if portal
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        format!("https://{portal}.awsapps.com/start")
    } else {
        portal.to_owned()
    };
    let session = Session {
        name: name.to_owned(),
        start_url,
        sso_region: sso_region.to_owned(),
        default_region: default_region.to_owned(),
        is_china: form.is_china,
    };
    let original_name = form.original_name.clone();
    drop(picker);
    save(state, cx.app(), session, original_name);
    true
}

fn save(state: &Rc<RefCell<Picker>>, app: &App, session: Session, original_name: Option<String>) {
    let workflow = state.borrow().workflow.clone();
    let name = session.name.clone();
    let creating = original_name.is_none();
    actions::run(
        state,
        app,
        Operation::Write,
        actions::Progress::ToastErrors("Saving SSO session…"),
        async move { workflow.save_session(&session, creating, original_name.as_deref()) },
        move |state, cx, snapshot| {
            cx.app().blur();
            {
                let mut picker = state.borrow_mut();
                picker.dialog.close();
                picker.replace_snapshot(snapshot);
                picker.show_sessions();
                picker.render(Some(&name));
                picker.success(if creating {
                    "SSO Session created"
                } else {
                    "SSO Session updated"
                });
            }
            if creating {
                actions::select_session(state, cx.app(), name);
            }
        },
    );
}

pub(super) fn confirm_delete(picker: &mut Picker, app: &App) {
    let Some(name) = picker.highlighted().map(str::to_owned) else {
        return;
    };
    let theme = app.theme();
    let body = View::new(app)
        .padding_x(2)
        .gap(1)
        .child(&picker.dialog.header(
            app,
            "Delete SSO Session?",
            &picker.keybindings.hint("back"),
            theme.error,
        ))
        .child(
            &Text::new(
                app,
                format!("Are you sure you want to delete \"{}\"?", display(&name)),
            )
            .fg(theme.foreground)
            .wrap(WrapMode::Word)
            .margin_edge(Edge::Bottom, 1),
        )
        .child(&picker.dialog.footer(
            app,
            "This action cannot be undone.".fg(theme.warning),
            "Delete",
            theme.error,
        ));
    app.blur();
    picker.dialog.show(app, &body);
    picker.screen = Screen::ConfirmDelete(name);
}

pub(super) fn delete_key(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    let mut picker = state.borrow_mut();
    if key.kind() == KeyEventKind::Press {
        if picker.keybindings.matches("back", key) {
            picker.dialog.close();
            picker.screen = Screen::Sessions;
        } else if picker.keybindings.matches("select", key)
            && let Screen::ConfirmDelete(name) = &picker.screen
        {
            let name = name.clone();
            drop(picker);
            delete(state, cx.app(), name);
        }
    }
    true
}

pub(super) fn delete(state: &Rc<RefCell<Picker>>, app: &App, name: String) {
    let workflow = state.borrow().workflow.clone();
    let message = format!("SSO Session \"{}\" deleted", display(&name));
    actions::run(
        state,
        app,
        Operation::Write,
        actions::Progress::ToastErrors("Deleting SSO session…"),
        async move { workflow.remove_session(&name) },
        move |state, _cx, snapshot| {
            let mut picker = state.borrow_mut();
            picker.dialog.close();
            picker.replace_snapshot(snapshot);
            picker.show_sessions();
            picker.success(&message);
        },
    );
}
