use super::{
    Picker, RoleIntent, Screen, access_sets, account_view, actions, commands, preferences, sessions,
};
use opentui::{
    input::{Modifiers, MouseButton, MouseEvent, MouseEventKind},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(PartialEq, Eq)]
enum Target {
    Row(String),
    Theme(String),
    ThemeBackdrop,
    Filter,
    Footer(&'static str),
}

#[derive(PartialEq, Eq)]
struct Press {
    x: u16,
    y: u16,
    sessions: bool,
    filtering: bool,
    refreshing_accounts: bool,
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
    app.on_mouse({
        let state = Rc::downgrade(state);
        move |cx, event| {
            let Some(state) = state.upgrade() else {
                return;
            };
            let previous = press.take();
            let mut picker = state.borrow_mut();
            if !available(&picker) || event.modifiers != Modifiers::NONE {
                return;
            }
            match event.kind {
                MouseEventKind::Moved if !cx.app().is_selecting() => {
                    if commands::choosing_theme(&picker) {
                        if let Some(id) = picker.dialog.row_at(event.x, event.y).map(str::to_owned)
                        {
                            commands::highlight_theme(&mut picker, cx.app(), &id);
                        }
                    } else if let Some(index) = picker.chrome.row_at(event.x, event.y) {
                        highlight(&mut picker, index);
                    }
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                    if !picker.dialog.active() =>
                {
                    let delta = if event.kind == MouseEventKind::ScrollUp {
                        -3
                    } else {
                        3
                    };
                    if picker
                        .chrome
                        .scroll(event.x, event.y, delta, picker.list.selected())
                    {
                        cx.app().request_redraw();
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    press.set(hit(&picker, event));
                }
                MouseEventKind::Up(MouseButton::Left) if cx.app().selected_text().is_none() => {
                    let Some(release) = hit(&picker, event) else {
                        return;
                    };
                    if previous.as_ref() == Some(&release) {
                        drop(picker);
                        activate(&state, cx, release.target);
                    }
                }
                _ => {}
            }
        }
    });
}

fn available(picker: &Picker) -> bool {
    (picker.pending.is_none() || picker.refreshing_accounts())
        && picker.authentication.is_none()
        && (commands::choosing_theme(picker)
            || matches!(picker.screen, Screen::Sessions | Screen::Accounts)
                && picker.chrome.is_visible()
                && picker.overlay.is_none()
                && !picker.dialog.active())
}

fn hit(picker: &Picker, event: &MouseEvent) -> Option<Press> {
    let (x, y) = (event.x, event.y);
    let target = if commands::choosing_theme(picker) {
        if let Some(id) = picker.dialog.row_at(x, y) {
            Target::Theme(id.to_owned())
        } else if !picker.dialog.contains(x, y) {
            Target::ThemeBackdrop
        } else {
            return None;
        }
    } else if let Some(index) = picker.chrome.row_at(x, y) {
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
        sessions: matches!(picker.screen, Screen::Sessions),
        filtering: picker.filtering,
        refreshing_accounts: picker.refreshing_accounts(),
        target,
    })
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
    picker.chrome.follow_selection();
    picker.list.select(index);
    if group_changed {
        let highlight = picker.highlighted().map(str::to_owned);
        account_view::render(picker, highlight.as_deref());
    }
}

fn activate(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, target: Target) {
    let mut picker = state.borrow_mut();
    match target {
        Target::Theme(id) => {
            drop(picker);
            commands::accept_theme(state, cx, &id);
        }
        Target::ThemeBackdrop => commands::dismiss(&mut picker, cx),
        Target::Row(id) => {
            let Some(index) = picker.visible.iter().position(|row| row == &id) else {
                return;
            };
            highlight(&mut picker, index);
            if picker.filtering {
                picker.finish_filter(cx);
            }
            if picker.refreshing_accounts() {
                return;
            }
            drop(picker);
            actions::submit(state, cx);
        }
        Target::Filter => {
            if !picker.filtering {
                picker.start_filter();
            }
        }
        Target::Footer(action) => {
            drop(picker);
            dispatch_footer(state, cx, action);
        }
    }
}

fn dispatch_footer(state: &Rc<RefCell<Picker>>, cx: &mut Cx<'_>, action: &str) {
    let mut picker = state.borrow_mut();
    match action {
        "command_list" => commands::toggle(&mut picker, cx),
        "select" => {
            if picker.filtering {
                picker.finish_filter(cx);
            }
            drop(picker);
            actions::submit(state, cx);
        }
        "session_add" => sessions::begin_form(&mut picker, cx.app(), false),
        "session_edit" => sessions::begin_form(&mut picker, cx.app(), true),
        "access_sets" => {
            drop(picker);
            access_sets::open(state, cx);
        }
        "role_list" => {
            drop(picker);
            actions::open_roles(state, cx.app(), RoleIntent::Prefer);
        }
        "account_favorite" => {
            drop(picker);
            actions::toggle_favorite(state, cx.app());
        }
        "account_group"
            if picker
                .highlighted()
                .and_then(|id| picker.account(id))
                .is_some() =>
        {
            drop(picker);
            preferences::open_view(state, cx, preferences::View::Assignment);
        }
        "browser_open" => {
            drop(picker);
            actions::open_roles(state, cx.app(), RoleIntent::Console);
        }
        "quit" => cx.quit(),
        _ => {}
    }
}
