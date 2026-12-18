use super::{Picker, Screen, access_sets, commands, preferences, sessions};
use opentui::{
    input::{MouseEvent, MouseEventKind},
    prelude::*,
    widget::WeakWidget,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

const SEARCH_LIST_MINIMUM_ROWS: u16 = 5;

pub(super) struct Dialog {
    backdrop: View,
    panel: ScrollBox,
    content: View,
    status: Text,
    pub(super) input: Input,
    selected: usize,
    offset: usize,
    ids: Vec<String>,
    visible_rows: Vec<(usize, View)>,
    list_extent: usize,
    list_height: usize,
    detached_scroll: bool,
    controls: RefCell<BTreeMap<u32, (WeakWidget, &'static str)>>,
    revision: Cell<u64>,
}

impl Dialog {
    pub(super) fn new(app: &App) -> Self {
        let backdrop = View::new(app)
            .absolute()
            .position(Edge::Left, 0)
            .position(Edge::Top, 0)
            .width(Length::percent(100.0))
            .height(Length::percent(100.0))
            .align_items(Align::Center)
            .justify(Justify::Center)
            .z_index(10)
            .bg(Color::rgba(0, 0, 0, 150))
            .visible(false);
        let content = View::new(app).padding(1).shrink(0.0);
        let panel = ScrollBox::new(app).scrollbars(false).focusable(false);
        panel.add(&content);
        backdrop.add(&panel);
        app.root().add(&backdrop);
        Self {
            backdrop,
            panel,
            content,
            status: Text::new(app, "").wrap(WrapMode::Word).visible(false),
            input: Self::pointer_input(Input::new(app)),
            selected: 0,
            offset: 0,
            ids: Vec::new(),
            visible_rows: Vec::new(),
            list_extent: 0,
            list_height: 0,
            detached_scroll: false,
            controls: RefCell::new(BTreeMap::new()),
            revision: Cell::new(0),
        }
    }

    pub(super) fn bind(state: &Rc<RefCell<Picker>>, app: &App) {
        let dialog = &state.borrow().dialog;
        let input = dialog.input.clone();
        let content = dialog.content.clone();
        let picker = Rc::downgrade(state);
        content.on_resize(move |_, rect| {
            if let Some(state) = picker.upgrade() {
                state.borrow().dialog.panel.height(rect.height.max(1.0));
            }
        });
        let picker = Rc::downgrade(state);
        input.on_change(move |cx, _| {
            if let Some(state) = picker.upgrade() {
                let mut picker = state.borrow_mut();
                if picker.overlay.is_some() {
                    commands::filter(&mut picker, cx.app());
                } else if matches!(picker.screen, Screen::Preferences(_)) {
                    preferences::filter(&mut picker, cx.app());
                } else if matches!(
                    picker.screen,
                    Screen::Roles { .. }
                        | Screen::AccessSets(
                            access_sets::View::Sessions(_)
                                | access_sets::View::Accounts(..)
                                | access_sets::View::Roles(..)
                                | access_sets::View::ProfileActions(..),
                        )
                ) {
                    picker.dialog.reset_list();
                    picker.render(None);
                }
            }
        });
        let picker = Rc::downgrade(state);
        app.on_resize(move |cx, _, _| {
            if let Some(state) = picker.upgrade() {
                let mut picker = state.borrow_mut();
                picker.dialog.resize(cx.app());
                if picker.overlay.is_some() {
                    commands::resize(&mut picker, cx.app());
                } else {
                    match picker.screen {
                        Screen::Preferences(_) => preferences::resize(&mut picker, cx.app()),
                        Screen::SessionForm(_) => sessions::resize(&picker, cx.app()),
                        Screen::Roles { .. }
                        | Screen::AccessSets(_)
                        | Screen::ProjectTargets(_)
                        | Screen::Credentials(_)
                            if picker.dialog.active() =>
                        {
                            let selected = picker.dialog.selected_id().map(str::to_owned);
                            picker.render(selected.as_deref());
                        }
                        _ => {}
                    }
                }
            }
        });
    }

    pub(super) fn active(&self) -> bool {
        self.backdrop.is_visible()
    }

    pub(super) fn editing(&self) -> bool {
        self.input.is_focused()
    }

    pub(super) fn close(&mut self) {
        self.backdrop.visible(false);
        self.revision.set(self.revision.get() + 1);
        self.controls.get_mut().clear();
        self.detached_scroll = false;
        self.list_extent = 0;
        self.panel.scroll_to(0.0, 0.0);
        self.content.clear();
        self.status("");
        self.selected = 0;
        self.offset = 0;
        self.ids.clear();
        self.visible_rows.clear();
    }

    pub(super) fn reset_list(&mut self) {
        self.detached_scroll = false;
        self.panel.scroll_to(0.0, 0.0);
        self.selected = 0;
        self.offset = 0;
    }

    fn resize(&self, app: &App) {
        let (width, height) = app.size();
        self.panel.width(width.saturating_sub(2).clamp(1, 60));
        self.panel.max_height(height.max(1));
    }

    pub(super) fn show(&mut self, app: &App, body: &impl Widget) {
        self.ids.clear();
        self.visible_rows.clear();
        self.list_extent = 0;
        self.mount(app, body);
    }

    fn mount(&self, app: &App, body: &impl Widget) {
        self.revision.set(self.revision.get() + 1);
        self.resize(app);
        self.content.clear().add(body).add(&self.status);
        self.controls
            .borrow_mut()
            .retain(|_, (widget, _)| widget.upgrade().is_some());
        self.content.bg(app.theme().background);
        self.backdrop.visible(true);
    }

    pub(super) fn status(&self, message: &str) {
        self.status.set_text(message).visible(!message.is_empty());
    }

    pub(super) fn colored_status(&self, message: &str, color: Color) {
        self.status(message);
        self.status.fg(color).margin_x(2).margin_edge(Edge::Top, 1);
    }

    pub(super) fn header(&self, app: &App, title: &str, back: &str, color: Color) -> View {
        let back = if back.is_empty() { "esc" } else { back };
        View::new(app)
            .row()
            .gap(1)
            .justify(Justify::SpaceBetween)
            .child(&Text::new(app, title).bold().fg(color).truncate(true))
            .child(
                &self
                    .control_label(app, back, "back", app.theme().muted, Color::TRANSPARENT)
                    .shrink(0.0),
            )
    }

    pub(super) fn edit_colors(input: &Input, theme: Theme, search: bool) {
        let foreground = if search {
            theme.muted
        } else {
            theme.foreground
        };
        input
            .colors(foreground, theme.background)
            .focused_colors(foreground, theme.background)
            .cursor_color(theme.highlight_bg)
            .placeholder_color(Color::rgb(102, 102, 102));
    }

    pub(super) fn focus_field(&self, input: &Input) {
        input.focus();
        input.perform(EditorAction::BufferEnd);
        self.panel.scroll_into_view(input);
    }

    pub(super) fn footer_buttons(&self, app: &App, confirm: &str, color: Color) -> View {
        let theme = app.theme();
        View::new(app)
            .row()
            .gap(1)
            .shrink(0.0)
            .child(&self.control_label(app, " Cancel ", "back", theme.muted, Color::TRANSPARENT))
            .child(&self.control_label(
                app,
                format!(" {confirm} "),
                "select",
                theme.background,
                color,
            ))
    }

    pub(super) fn footer(
        &self,
        app: &App,
        hint: impl Into<Content>,
        confirm: &str,
        color: Color,
    ) -> View {
        View::new(app)
            .row()
            .gap(1)
            .padding_edge(Edge::Bottom, 1)
            .justify(Justify::SpaceBetween)
            .child(&Text::new(app, hint).fg(app.theme().muted).truncate(true))
            .child(&self.footer_buttons(app, confirm, color))
    }

    pub(super) fn control_label(
        &self,
        app: &App,
        label: impl Into<Content>,
        action: &'static str,
        foreground: Color,
        background: Color,
    ) -> View {
        let text = Text::new(app, label)
            .fg(foreground)
            .bg(background)
            .selectable(false);
        let theme = app.theme();
        let button = View::new(app).child(&text).on_hover(move |_, hovered| {
            text.fg(if hovered {
                theme.background
            } else {
                foreground
            })
            .bg(if hovered { theme.accent } else { background });
        });
        self.control(button, action)
    }

    pub(super) fn control<W: Widget>(&self, widget: W, action: &'static str) -> W {
        self.controls
            .borrow_mut()
            .insert(widget.id(), (widget.downgrade(), action));
        widget
    }

    pub(super) fn control_at(&self, app: &App, x: u16, y: u16) -> Option<(u32, &'static str)> {
        let controls = self.controls.borrow();
        let mut current = app.widget_at(x, y);
        while let Some(widget) = current {
            if let Some(&(_, action)) = controls.get(&widget.id()) {
                return Some((widget.id(), action));
            }
            current = widget.parent();
        }
        None
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision.get()
    }

    pub(super) fn pointer_input(input: Input) -> Input {
        input.on_mouse(|cx, event| {
            if matches!(
                event.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            ) {
                cx.prevent_default();
            }
        })
    }

    pub(super) fn on_panel_mouse(&self, handler: impl FnMut(&mut Cx<'_>, &MouseEvent) + 'static) {
        self.panel.on_mouse(handler);
    }

    /// Returns true if the virtual list needs to be drawn at its new offset.
    pub(super) fn scroll(&mut self, delta: i32) -> bool {
        let (_, top) = self.panel.scroll_position();
        let maximum = f64::from((self.content.rect().height - self.panel.rect().height).max(0.0));
        if delta > 0 && top < maximum {
            self.panel.scroll_by(0.0, f64::from(delta));
            return false;
        }
        let offset = self
            .offset
            .saturating_add_signed(delta as isize)
            .min(self.list_extent.saturating_sub(self.list_height));
        if offset != self.offset {
            self.offset = offset;
            self.detached_scroll = true;
            return true;
        }
        if delta < 0 && top > 0.0 {
            self.panel.scroll_by(0.0, f64::from(delta));
        }
        false
    }

    pub(super) fn follow_selection(&mut self) {
        self.detached_scroll = false;
    }

    pub(super) fn select_id(&mut self, id: &str) {
        if let Some(index) = self.ids.iter().position(|candidate| candidate == id) {
            self.select(index);
        }
    }

    pub(super) fn selected_id(&self) -> Option<&str> {
        self.ids.get(self.selected).map(String::as_str)
    }

    pub(super) fn contains(&self, x: u16, y: u16) -> bool {
        self.panel.rect().contains(f64::from(x), f64::from(y))
    }

    pub(super) fn row_at(&self, x: u16, y: u16) -> Option<&str> {
        if !self.contains(x, y) {
            return None;
        }
        let (index, _) = self
            .visible_rows
            .iter()
            .find(|(_, row)| row.is_shown() && row.rect().contains(f64::from(x), f64::from(y)))?;
        self.ids.get(*index).map(String::as_str)
    }

    pub(super) fn selected(&self) -> usize {
        self.selected
    }

    pub(super) fn row_count(&self) -> usize {
        self.ids.len()
    }

    pub(super) fn select(&mut self, index: usize) {
        self.selected = index;
    }

    pub(super) fn selected_starts_scrolled_list(&self) -> bool {
        self.offset > 0 && self.offset == self.selected
    }

    pub(super) fn scroll_to_selection(&mut self) {
        self.offset = self.selected;
    }

    pub(super) fn move_selection(&mut self, count: usize, delta: isize) {
        if count == 0 {
            return;
        }
        self.follow_selection();
        let next = self.selected as isize + delta;
        self.selected = if next < 0 {
            count - 1
        } else if next as usize >= count {
            0
        } else {
            next as usize
        };
        if self.selected == 0 {
            self.offset = 0;
        }
    }

    pub(super) fn list(
        &mut self,
        app: &App,
        title: &str,
        back: &str,
        placeholder: Option<&str>,
        rows: &[Row],
    ) {
        self.show_list(app, title, back, placeholder, rows, None);
    }

    pub(super) fn list_roles(&mut self, app: &App, title: &str, back: &str, rows: &[Row]) {
        self.search_list(app, title, back, "Search", rows);
    }

    pub(super) fn search_list(
        &mut self,
        app: &App,
        title: &str,
        back: &str,
        placeholder: &str,
        rows: &[Row],
    ) {
        self.show_list(
            app,
            title,
            back,
            Some(placeholder),
            rows,
            Some(SEARCH_LIST_MINIMUM_ROWS),
        );
    }

    fn show_list(
        &mut self,
        app: &App,
        title: &str,
        back: &str,
        placeholder: Option<&str>,
        rows: &[Row],
        minimum_rows: Option<u16>,
    ) {
        let theme = app.theme();
        let search = placeholder.is_some();
        let focused = self.input.is_focused();
        let header = View::new(app)
            .margin_edge(Edge::Left, 3)
            .margin_edge(Edge::Right, 2)
            .child(&self.header(app, title, back, theme.foreground));
        if let Some(placeholder) = placeholder {
            Self::edit_colors(&self.input, theme, true);
            self.input.placeholder(placeholder);
            header.add(&self.input.margin_y(1));
        }
        let body = View::new(app).gap(1).child(&header);
        let list = View::new(app).margin_x(2);
        let height = usize::from(app.size().1);
        // Padding, title, search field and its margins precede the first list row.
        let search_capacity = height.saturating_sub(6).max(1);
        if let Some(minimum_rows) = minimum_rows {
            list.min_height(usize::from(minimum_rows).min(search_capacity) as u16);
        }
        body.add(&list);

        let mut lines = Vec::new();
        let mut category = "";
        let mut active_line = 0;
        for (index, row) in rows.iter().enumerate() {
            if row.category != category {
                category = row.category;
                if index > 0 {
                    lines.push(Line::Space);
                }
                lines.push(Line::Category(category));
            }
            if index == self.selected {
                active_line = lines.len();
            }
            lines.push(Line::Option(index, row));
        }
        if rows.is_empty() {
            lines.push(Line::Empty);
        }
        let limit = if search {
            (height * 3 / 5)
                .saturating_sub(6)
                .max(usize::from(SEARCH_LIST_MINIMUM_ROWS))
                .min(search_capacity)
        } else {
            (height / 2).saturating_sub(4).max(1)
        };
        if !self.detached_scroll
            && self.offset == 0
            && active_line >= limit
            && rows
                .get(self.selected)
                .is_some_and(|row| row.current == Some(true))
        {
            self.offset = active_line;
        }
        self.list_extent = lines.len();
        self.list_height = limit;
        self.offset = self.offset.min(lines.len().saturating_sub(limit));
        if !self.detached_scroll {
            self.offset = self
                .offset
                .min(active_line)
                .max((active_line + 1).saturating_sub(limit));
        }
        self.visible_rows.clear();
        for line in lines.into_iter().skip(self.offset).take(limit) {
            let widget = match line {
                Line::Space => View::new(app).height(1),
                Line::Category(name) => View::new(app)
                    .padding_x(1)
                    .child(&Text::new(app, name).fg(theme.accent).bold().truncate(true)),
                Line::Empty => View::new(app)
                    .padding_x(1)
                    .child(&Text::new(app, "No matches").fg(theme.muted)),
                Line::Option(index, row) => {
                    let widget = row.widget(app, theme, index == self.selected, search);
                    self.visible_rows.push((index, widget.clone()));
                    widget
                }
            };
            list.add(&widget);
        }
        self.mount(app, &body);
        self.ids = rows.iter().map(|row| row.id.clone()).collect();
        if focused && search {
            self.input.focus();
        }
    }
}

enum Line<'a> {
    Space,
    Category(&'a str),
    Empty,
    Option(usize, &'a Row),
}

pub(super) struct Row {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) category: &'static str,
    pub(super) description: String,
    pub(super) shortcut: String,
    pub(super) current: Option<bool>,
}

impl Row {
    pub(super) fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: "",
            description: String::new(),
            shortcut: String::new(),
            current: None,
        }
    }

    fn widget(&self, app: &App, theme: Theme, active: bool, search: bool) -> View {
        let primary = theme.highlight_bg;
        let foreground = if !active && self.current == Some(true) {
            primary
        } else if !active {
            theme.foreground
        } else if !search {
            theme.highlight_fg
        } else if 299 * u32::from(primary.r)
            + 587 * u32::from(primary.g)
            + 114 * u32::from(primary.b)
            > 127_500
        {
            Color::rgb(0, 0, 0)
        } else {
            Color::rgb(255, 255, 255)
        };
        let muted = if active { foreground } else { theme.muted };
        let label = Text::new(
            app,
            [
                self.title.as_str().fg(foreground),
                self.description.as_str().fg(muted),
            ],
        )
        .grow(1.0)
        .truncate(true);
        let row = View::new(app).row().gap(1).padding_x(1);
        label.selectable(false);
        if let Some(current) = self.current {
            let marker = if current { "● " } else { "  " };
            row.add(
                &Text::new(app, marker)
                    .fg(foreground)
                    .shrink(0.0)
                    .selectable(false),
            );
        }
        row.add(&label);
        if active {
            label.bold();
            row.bg(primary);
        }
        if !self.shortcut.is_empty() {
            row.add(
                &Text::new(app, &self.shortcut)
                    .fg(muted)
                    .shrink(0.0)
                    .selectable(false),
            );
        }
        row
    }
}
