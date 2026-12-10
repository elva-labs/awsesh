use super::{
    Picker, Screen, account_view, commands, credentials, keybindings::Control, preferences,
};
use opentui::{
    input::{Modifiers, MouseButton, MouseEvent, MouseEventKind},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    mem::{Discriminant, discriminant},
    rc::Rc,
};

#[derive(PartialEq, Eq)]
enum Target {
    Row(String),
    ModalRow(String),
    ModalControl(u32, &'static str),
    Backdrop,
    Filter,
    Footer(&'static str),
}

#[derive(PartialEq, Eq)]
struct Press {
    x: u16,
    y: u16,
    screen: Discriminant<Screen>,
    filtering: bool,
    refreshing_accounts: bool,
    dialog: Option<u64>,
    target: Target,
}

pub(super) fn bind(state: &Rc<RefCell<Picker>>, app: &App) {
    let press = Rc::new(Cell::new(None));
    app.on_key_capture({
        let press = Rc::clone(&press);
        move |_, _| press.set(None)
    });
    app.on_resize({
        let press = Rc::clone(&press);
        move |_, _, _| press.set(None)
    });
    app.on_terminal_focus({
        let press = Rc::clone(&press);
        move |_, _| press.set(None)
    });
    state.borrow().dialog.on_panel_mouse({
        let state = Rc::downgrade(state);
        let press = Rc::clone(&press);
        move |cx, event| {
            let Some(delta) = wheel(event) else {
                return;
            };
            cx.stop_propagation();
            press.set(None);
            let Some(state) = state.upgrade() else {
                return;
            };
            let mut picker = state.borrow_mut();
            if picker.dialog.active()
                && picker.dialog.contains(event.x, event.y)
                && picker.dialog.scroll(delta)
            {
                render_modal_selection(&mut picker, cx.app());
            }
        }
    });
    app.on_mouse({
        let state = Rc::downgrade(state);
        move |cx, event| {
            let Some(state) = state.upgrade() else {
                return;
            };
            let previous = press.take();
            let mut picker = state.borrow_mut();
            if !available(&picker)
                || event.modifiers != Modifiers::NONE
                || picker.toasts.borrow().contains(event.x, event.y)
            {
                return;
            }
            match event.kind {
                MouseEventKind::Moved if !cx.app().is_selecting() => {
                    hover(&mut picker, cx.app(), event.x, event.y);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    press.set(hit(&picker, cx.app(), event));
                }
                MouseEventKind::Up(MouseButton::Left) if cx.app().selected_text().is_none() => {
                    let Some(release) = hit(&picker, cx.app(), event) else {
                        return;
                    };
                    if previous.as_ref() == Some(&release) {
                        drop(picker);
                        activate(&state, cx, release.target);
                    }
                }
                _ if !picker.dialog.active() => {
                    if let Some(delta) = wheel(event)
                        && picker
                            .chrome
                            .scroll(event.x, event.y, delta, picker.list.selected())
                    {
                        cx.app().request_redraw();
                    }
                }
                _ => {}
            }
        }
    });
}

fn wheel(event: &MouseEvent) -> Option<i32> {
    match (event.kind, event.modifiers) {
        (MouseEventKind::ScrollUp, Modifiers::NONE) => Some(-3),
        (MouseEventKind::ScrollDown, Modifiers::NONE) => Some(3),
        _ => None,
    }
}

fn available(picker: &Picker) -> bool {
    if picker.dialog.active() {
        return picker.pending.is_none() || picker.authentication.is_some();
    }
    (picker.pending.is_none() || picker.refreshing_accounts()) && picker.chrome.is_visible()
}

fn visible_row(picker: &Picker, x: u16, y: u16) -> Option<usize> {
    let index = picker.chrome.row_at(x, y)?;
    let id = picker.visible.get(index)?;
    (id != credentials::CATEGORY).then_some(index)
}

fn hit(picker: &Picker, app: &App, event: &MouseEvent) -> Option<Press> {
    let (x, y) = (event.x, event.y);
    let modal = picker.dialog.active();
    let target = if modal {
        if !picker.dialog.contains(x, y) {
            Target::Backdrop
        } else if let Some((id, action)) = picker.dialog.control_at(app, x, y) {
            Target::ModalControl(id, action)
        } else if let Some(id) = picker.dialog.row_at(x, y) {
            Target::ModalRow(id.to_owned())
        } else {
            return None;
        }
    } else if let Some(index) = visible_row(picker, x, y) {
        Target::Row(picker.visible.get(index)?.clone())
    } else if picker.input.is_shown() && picker.input.rect().contains(f64::from(x), f64::from(y)) {
        Target::Filter
    } else if picker.refreshing_accounts() {
        return None;
    } else {
        Target::Footer(picker.chrome.footer_action_at(x, y)?)
    };
    Some(Press {
        x,
        y,
        screen: discriminant(&picker.screen),
        filtering: picker.filtering,
        refreshing_accounts: picker.refreshing_accounts(),
        dialog: modal.then(|| picker.dialog.revision()),
        target,
    })
}

fn hover(picker: &mut Picker, app: &App, x: u16, y: u16) {
    if picker.dialog.active() {
        if let Some(id) = picker.dialog.row_at(x, y).map(str::to_owned) {
            highlight_modal(picker, app, &id);
        }
    } else if let Some(index) = visible_row(picker, x, y) {
        highlight(picker, index);
    }
}

fn highlight_modal(picker: &mut Picker, app: &App, id: &str) {
    if picker.dialog.selected_id() == Some(id) {
        return;
    }
    picker.dialog.select_id(id);
    render_modal_selection(picker, app);
}

fn render_modal_selection(picker: &mut Picker, app: &App) {
    if matches!(picker.screen, Screen::Preferences(_)) && picker.overlay.is_none() {
        preferences::resize(picker, app);
    } else {
        let selection = picker.dialog.selected_id().map(str::to_owned);
        picker.render(selection.as_deref());
    }
}

fn highlight(picker: &mut Picker, index: usize) {
    if index == picker.list.selected() {
        return;
    }
    let Some(row) = picker.visible.get(index) else {
        return;
    };
    let group_changed = matches!(picker.screen, Screen::Accounts)
        && picker
            .highlighted()
            .is_some_and(|id| id.starts_with("group:"))
            != row.starts_with("group:");
    let top = picker.chrome.viewport_top();
    picker.list.select(index);
    if group_changed {
        let highlight = picker.highlighted().map(str::to_owned);
        account_view::render(picker, highlight.as_deref());
    }
    picker.chrome.retain_viewport(top, index);
}

fn activate(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, target: Target) {
    let mut picker = state.borrow_mut();
    let action = match target {
        Target::ModalRow(id) => {
            highlight_modal(&mut picker, cx.app(), &id);
            "select"
        }
        Target::Backdrop => "back",
        Target::ModalControl(_, action) => action,
        Target::Row(id) => {
            let Some(index) = picker.visible.iter().position(|row| row == &id) else {
                return;
            };
            highlight(&mut picker, index);
            "select"
        }
        Target::Filter => {
            if !picker.filtering {
                picker.start_filter();
            }
            return;
        }
        Target::Footer(action) => action,
    };

    if !picker.dialog.active() && picker.filtering && !matches!(action, "back" | "command_list") {
        picker.finish_filter(cx);
    }
    if picker.refreshing_accounts() {
        return;
    }
    // A pointer command starts independently of an in-progress keyboard shortcut.
    picker.keybindings.cancel_sequence();
    drop(picker);
    if !commands::handle_editor_control(state, cx, action) {
        Picker::handle_key(state, cx, Control::Action(action));
    }
}
