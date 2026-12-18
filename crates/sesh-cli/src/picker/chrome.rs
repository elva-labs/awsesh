mod footer;

use super::{Picker, Screen, access_sets, matches_query};
use crate::snapshot::display;
use chrono::{DateTime, Utc};
use opentui::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

pub(super) enum Tone {
    Normal,
    Description(String),
    Category,
    FavoriteCategory,
}

pub(super) struct Row {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub right: Option<String>,
    pub indicator: Option<Color>,
    pub tone: Tone,
    pub separator: bool,
}

impl Row {
    fn height(&self) -> u32 {
        1 + u32::from(self.subtitle.is_some())
    }

    fn leading_gap(&self, index: usize) -> u32 {
        u32::from(index > 0 && matches!(self.tone, Tone::Category | Tone::FavoriteCategory))
    }
}

pub(super) struct Page {
    pub title: String,
    pub subtitle: String,
    pub right_header: String,
    pub placeholder: &'static str,
    pub empty: String,
    pub rows: Vec<Row>,
    pub hints: Vec<(&'static str, &'static str)>,
}

struct Presentation {
    page: Page,
    row_offsets: Vec<u32>,
    retained_selection: Cell<Option<usize>>,
    sessions: bool,
    version_min_width: u32,
    compact_empty: bool,
    show_credentials: bool,
    credentials: Vec<(&'static str, String)>,
    hints: Vec<(&'static str, String, &'static str)>,
    more: String,
    add: String,
    access_sets: Option<AccessSetsFooter>,
}

struct AccessSetsFooter {
    detail: bool,
    add: String,
    select: String,
    assume: String,
}

impl Presentation {
    fn render_footer(&mut self, footer: &footer::Footer, theme: Theme, width: u32) {
        if let Some(access_sets) = &self.access_sets {
            let has_selection = access_sets.detail || !self.page.rows.is_empty();
            self.hints.retain(|(action, _, _)| *action == "back");
            let mut add_hint = |action, key: &str, label| {
                if !key.is_empty() {
                    self.hints.push((action, key.to_owned(), label));
                }
            };
            if has_selection && width >= 58 {
                let label = if access_sets.detail {
                    "Actions"
                } else {
                    "Details"
                };
                add_hint("select", &access_sets.select, label);
            }
            let label = match (access_sets.detail, width >= 58) {
                (true, true) => "Add profile",
                (true, false) => "Add",
                (false, _) => "Create",
            };
            add_hint("access_set_add", &access_sets.add, label);
            if has_selection && width >= 42 {
                add_hint("access_set_open", &access_sets.assume, "Assume");
            }
        }
        footer.render(self, theme, width);
    }
}

enum Section {
    FilterRule,
    Body,
}

struct Surface {
    section: Section,
    presentation: Rc<RefCell<Option<Presentation>>>,
    theme: Rc<Cell<Theme>>,
    selection: Select,
    scroll_top: Rc<Cell<u32>>,
}

impl Component for Surface {
    fn paint(&self, painter: &mut Painter<'_>) {
        let presentation = self.presentation.borrow();
        let Some(presentation) = presentation.as_ref() else {
            return;
        };
        let theme = self.theme.get();
        match self.section {
            Section::FilterRule => rule(painter, 0, theme),
            Section::Body => self.paint_body(painter, presentation, theme),
        }
    }
}

impl Surface {
    fn paint_body(&self, painter: &mut Painter<'_>, presentation: &Presentation, theme: Theme) {
        let width = painter.width();
        let height = painter.height();
        if presentation.page.rows.is_empty() {
            let x = if presentation.compact_empty { 2 } else { 1 };
            let muted = Style::new().fg(theme.muted);
            let next_line = paint_message(painter, x, 2, &presentation.page.empty, muted);
            if presentation.compact_empty && !presentation.add.is_empty() {
                paint_message(
                    painter,
                    x,
                    next_line + 1,
                    &format!("Press '{}' to add your first SSO session", presentation.add),
                    muted,
                );
            }
            return;
        }
        let selected = self.selection.selected();
        let rows = &presentation.page.rows;
        let offsets = &presentation.row_offsets;
        let selected_end = offsets[selected + 1];
        let selected_start = selected_end - rows[selected].height();
        let max_top = offsets
            .last()
            .copied()
            .unwrap_or_default()
            .saturating_sub(height);
        let previous_top = self.scroll_top.get();
        let top = if presentation.retained_selection.get() == Some(selected) {
            previous_top
        } else {
            presentation.retained_selection.set(None);
            previous_top
                .max(selected_end.saturating_sub(height))
                .min(selected_start)
        }
        .min(max_top);
        self.scroll_top.set(top);
        let first = offsets
            .partition_point(|&offset| offset <= top)
            .saturating_sub(1);
        for (index, row) in rows.iter().enumerate().skip(first) {
            let start = offsets[index] + row.leading_gap(index);
            let title_offset = start + u32::from(row.separator);
            if row.separator
                && let Some(y) = start.checked_sub(top)
                && y < height
            {
                rule(painter, y, theme);
            }
            let y = title_offset.saturating_sub(top);
            if y >= height {
                break;
            }
            let active = index == selected;
            let foreground = if active {
                painter.fill(
                    0,
                    y as i32,
                    width,
                    offsets[index + 1] - title_offset.max(top),
                    theme.highlight_bg,
                );
                theme.highlight_fg
            } else {
                match row.tone {
                    Tone::Normal | Tone::Description(_) => theme.foreground,
                    Tone::Category => theme.accent,
                    Tone::FavoriteCategory => theme.warning,
                }
            };
            let muted = Style::new().fg(if active { foreground } else { theme.muted });
            if title_offset >= top {
                paint_row_title(painter, row, y, foreground, muted);
            }
            if let Some(subtitle) = &row.subtitle {
                clipped(
                    painter,
                    1,
                    title_offset + 1 - top,
                    width.saturating_sub(2),
                    subtitle,
                    muted,
                );
            }
        }
    }
}

fn paint_message(
    painter: &mut Painter<'_>,
    x: u32,
    mut y: u32,
    message: &str,
    style: Style,
) -> u32 {
    let width = painter.width().saturating_sub(x);
    for paragraph in message.lines() {
        let mut line = String::new();
        let mut length = 0;
        for word in paragraph.split_whitespace() {
            let word_length = painter.text_width(word);
            if !line.is_empty() && length + 1 + word_length > width {
                clipped(painter, x, y, width, &line, style);
                y += 1;
                line.clear();
                length = 0;
            }
            if !line.is_empty() {
                line.push(' ');
                length += 1;
            }
            line.push_str(word);
            length += word_length;
        }
        clipped(painter, x, y, width, &line, style);
        y += 1;
    }
    y
}

fn paint_row_title(painter: &mut Painter<'_>, row: &Row, y: u32, foreground: Color, muted: Style) {
    let width = painter.width();
    let mut end = width.saturating_sub(1);
    if let Some(right) = &row.right {
        let right_width = painter.text_width(right).min(end / 2);
        end -= right_width;
        clipped(painter, end, y, right_width, right, muted);
        end = end.saturating_sub(1);
    }
    if let Some(color) = row.indicator
        && end > 1
    {
        end -= 1;
        painter.text(end as i32, y as i32, "●", Style::new().fg(color));
        end = end.saturating_sub(1);
    }
    clipped(
        painter,
        1,
        y,
        end.saturating_sub(1),
        &row.title,
        Style::new().fg(foreground).bold(),
    );
    if let Tone::Description(description) = &row.tone {
        let x = 2 + painter.text_width(&row.title);
        clipped(
            painter,
            x,
            y,
            end.saturating_sub(x),
            description,
            muted.bold(),
        );
    }
}

fn clipped(painter: &mut Painter<'_>, x: u32, y: u32, width: u32, text: &str, style: Style) {
    if width > 0 && y < painter.height() {
        painter.clip(x as i32, y as i32, width, 1, |painter| {
            painter.text(x as i32, y as i32, text, style);
        });
    }
}

fn rule(painter: &mut Painter<'_>, y: u32, theme: Theme) {
    painter.text(
        0,
        y as i32,
        &"─".repeat(painter.width() as usize),
        Style::new().fg(theme.border),
    );
}

struct Header {
    view: View,
    title: Text,
    subtitle: Text,
    right: Text,
    version: Text,
}

impl Header {
    fn new(app: &App) -> Self {
        let view = View::new(app)
            .row()
            .margin_edge(Edge::Top, 1)
            .padding_x(1)
            .shrink(0.0)
            .justify(Justify::SpaceBetween)
            .align_items(Align::Center)
            .border(BorderStyle::Single)
            .border_sides(Sides::BOTTOM);
        let group = || {
            View::new(app)
                .row()
                .gap(2)
                .shrink(1.0)
                .align_items(Align::Center)
        };
        let text = |value| {
            Text::new(app, value)
                .wrap(WrapMode::Word)
                .shrink(1.0)
                .selectable(false)
        };
        let title = text("").bold();
        let subtitle = text("");
        let right = text("");
        let version = text(env!("CARGO_PKG_VERSION"));
        view.add(&group().child(&title).child(&subtitle))
            .add(&group().child(&right).child(&version));
        Self {
            view,
            title,
            subtitle,
            right,
            version,
        }
    }

    fn render(&self, presentation: &Presentation, theme: Theme, width: u32) {
        let page = &presentation.page;
        self.view.border_color(theme.border);
        self.title
            .set_text(page.title.as_str())
            .fg(theme.foreground);
        self.subtitle
            .set_text(page.subtitle.as_str())
            .fg(theme.muted)
            .visible(!page.subtitle.is_empty());
        self.right
            .set_text(page.right_header.as_str())
            .fg(theme.muted)
            .visible(!page.right_header.is_empty());
        self.version
            .fg(theme.muted)
            .visible(width >= presentation.version_min_width);
    }
}

pub(super) struct Chrome {
    header: Rc<Header>,
    filter_rule: Custom<Surface>,
    body: Custom<Surface>,
    footer: Rc<footer::Footer>,
    presentation: Rc<RefCell<Option<Presentation>>>,
    theme: Rc<Cell<Theme>>,
    scroll_top: Rc<Cell<u32>>,
}

impl Chrome {
    pub(super) fn new(app: &App, theme: Theme, list: &Select) -> Self {
        let presentation = Rc::new(RefCell::new(None));
        let theme = Rc::new(Cell::new(theme));
        let scroll_top = Rc::new(Cell::new(0));
        let surface = |section| {
            Custom::new(
                app,
                Surface {
                    section,
                    presentation: Rc::clone(&presentation),
                    theme: Rc::clone(&theme),
                    selection: list.clone(),
                    scroll_top: Rc::clone(&scroll_top),
                },
            )
        };
        let footer = Rc::new(footer::Footer::new(app));
        let header = Rc::new(Header::new(app));
        app.on_resize({
            let footer = Rc::downgrade(&footer);
            let header = Rc::downgrade(&header);
            let presentation = Rc::clone(&presentation);
            let theme = Rc::clone(&theme);
            move |_, width, _| {
                if let (Some(header), Some(footer)) = (header.upgrade(), footer.upgrade())
                    && let Some(presentation) = presentation.borrow_mut().as_mut()
                {
                    header.render(presentation, theme.get(), u32::from(width));
                    presentation.render_footer(&footer, theme.get(), u32::from(width));
                }
            }
        });
        Self {
            header,
            filter_rule: surface(Section::FilterRule).height(1).shrink(0.0),
            body: surface(Section::Body).grow(1.0).min_height(0),
            footer,
            presentation,
            theme,
            scroll_top,
        }
    }

    pub(super) fn mount(
        &self,
        app: &App,
        title: &Text,
        input: &Input,
        list: &Select,
        status: &Text,
        help: &Text,
    ) {
        app.root()
            .add(title)
            .add(&self.header.view)
            .add(input)
            .add(&self.filter_rule)
            .add(list)
            .add(&self.body)
            .add(status)
            .add(help)
            .add(self.footer.widget());
    }

    pub(super) fn set_theme(&self, theme: Theme, width: u16) {
        self.theme.set(theme);
        if let Some(presentation) = self.presentation.borrow_mut().as_mut() {
            self.header.render(presentation, theme, u32::from(width));
            presentation.render_footer(&self.footer, theme, u32::from(width));
        }
    }

    pub(super) fn is_visible(&self) -> bool {
        self.header.view.is_visible()
    }

    pub(super) fn row_at(&self, x: u16, y: u16) -> Option<usize> {
        let body = self.body.rect();
        if !self.body.is_shown() || !body.contains(f64::from(x), f64::from(y)) {
            return None;
        }
        let presentation = self.presentation.borrow();
        let presentation = presentation.as_ref()?;
        let offset = self.scroll_top.get() + u32::from(y) - body.screen_y.floor().max(0.0) as u32;
        let index = presentation
            .row_offsets
            .partition_point(|&start| start <= offset)
            .checked_sub(1)?;
        let row = presentation.page.rows.get(index)?;
        let start =
            presentation.row_offsets[index] + row.leading_gap(index) + u32::from(row.separator);
        (offset >= start).then_some(index)
    }

    pub(super) fn scroll(&self, x: u16, y: u16, delta: i32, selected: usize) -> bool {
        let body = self.body.rect();
        if !self.body.is_shown() || !body.contains(f64::from(x), f64::from(y)) {
            return false;
        }
        let presentation = self.presentation.borrow();
        let Some(presentation) = presentation.as_ref() else {
            return false;
        };
        let maximum = presentation
            .row_offsets
            .last()
            .copied()
            .unwrap_or_default()
            .saturating_sub(body.height as u32);
        let top = self
            .scroll_top
            .get()
            .saturating_add_signed(delta)
            .min(maximum);
        self.scroll_top.set(top);
        presentation.retained_selection.set(Some(selected));
        true
    }

    pub(super) fn follow_selection(&self, app: &App) {
        if let Some(presentation) = self.presentation.borrow().as_ref()
            && presentation.retained_selection.take().is_some()
        {
            app.request_redraw();
        }
    }

    pub(super) fn footer_action_at(&self, x: u16, y: u16) -> Option<&'static str> {
        self.footer.action_at(f64::from(x), f64::from(y))
    }

    pub(super) fn page_step(&self) -> usize {
        let height = self.body.rect().height.max(1.0) as u32;
        let top = self.scroll_top.get();
        self.presentation
            .borrow()
            .as_ref()
            .map_or(1, |presentation| {
                let offsets = &presentation.row_offsets;
                let first = offsets.partition_point(|&offset| offset < top);
                let last = offsets.partition_point(|&offset| offset <= top + height);
                last.saturating_sub(first + 1).max(1)
            })
    }

    pub(super) fn viewport_top(&self) -> u32 {
        self.scroll_top.get()
    }

    pub(super) fn retain_viewport(&self, top: u32, selected: usize) {
        if let Some(page) = self.presentation.borrow().as_ref() {
            self.scroll_top.set(top);
            page.retained_selection.set(Some(selected));
        }
    }
}

pub(super) fn use_plain_layout(picker: &Picker) {
    if !picker.chrome.is_visible() {
        return;
    }
    let theme = picker.chrome.theme.get();
    picker.chrome.header.view.visible(false);
    picker.chrome.filter_rule.visible(false);
    picker.chrome.body.visible(false);
    picker.chrome.footer.widget().visible(false);
    picker.title.visible(true);
    picker.help.visible(true);
    picker.status.visible(true).margin_x(0);
    picker
        .input
        .margin_x(0)
        .colors(theme.foreground, theme.input_bg)
        .focused_colors(theme.foreground, theme.input_focused_bg)
        .cursor_color(theme.cursor);
}

pub(super) fn render(picker: &mut Picker, preferred: Option<&str>, page: Page) {
    let chrome = &picker.chrome;
    let theme = chrome.theme.get();
    let sessions = matches!(picker.screen, Screen::Sessions);
    let version_min_width = match picker.screen {
        Screen::Sessions => 48,
        Screen::AccessSets(_) => 58,
        _ => 0,
    };
    let show_credentials = !matches!(picker.screen, Screen::AccessSets(_));
    let compact_empty = sessions && picker.snapshot.sessions.is_empty() && !picker.filtering;
    let old_highlight = picker.highlighted();
    if !chrome.body.is_visible() || preferred.is_none() || old_highlight != preferred {
        chrome.scroll_top.set(0);
    }
    let credentials = picker
        .snapshot
        .credentials
        .iter()
        .filter(|_| show_credentials)
        .filter_map(|credential| {
            let expiration = DateTime::parse_from_rfc3339(&credential.expiration).ok()?;
            (expiration > Utc::now())
                .then_some(expiration)
                .map(|expiration| (expiration, credential))
        })
        .max_by_key(|(expiration, _)| *expiration)
        .map(|(expiration, credential)| {
            vec![
                ("SSO ", abbreviated(&credential.session_name, 20)),
                ("Account ", abbreviated(&credential.account_name, 24)),
                ("Profile ", abbreviated(&credential.profile_name, 20)),
                (
                    "Expires ",
                    picker.time_format.format(expiration.with_timezone(&Utc)),
                ),
            ]
        })
        .unwrap_or_default();
    let access_sets = match picker.screen {
        Screen::AccessSets(access_sets::View::List(_) | access_sets::View::Detail(_)) => {
            Some(AccessSetsFooter {
                detail: matches!(
                    picker.screen,
                    Screen::AccessSets(access_sets::View::Detail(_))
                ),
                add: picker.keybindings.hint("access_set_add"),
                select: picker.keybindings.hint("select"),
                assume: picker.keybindings.hint("access_set_open"),
            })
        }
        _ => None,
    };
    let hints = page
        .hints
        .iter()
        .filter_map(|&(action, label)| {
            let key = picker.keybindings.hint(action);
            (!key.is_empty()).then_some((action, key, label))
        })
        .collect();
    picker.visible = page.rows.iter().map(|row| row.id.clone()).collect();
    let index = preferred
        .and_then(|id| picker.visible.iter().position(|row| row == id))
        .unwrap_or(0);
    picker
        .list
        .options(page.rows.iter().map(|row| row.title.clone()))
        .select(index)
        .visible(false);
    picker.title.visible(false);
    picker.help.visible(false);
    picker
        .status
        .visible(!picker.status.text().is_empty())
        .margin_x(1);
    picker
        .input
        .visible(!compact_empty)
        .margin_x(1)
        .placeholder(page.placeholder)
        .colors(theme.foreground, theme.background)
        .focused_colors(theme.foreground, theme.background)
        .cursor_color(theme.highlight_bg);
    chrome.header.view.visible(true);
    chrome.filter_rule.visible(!compact_empty);
    chrome.footer.widget().visible(true);
    let mut row_offsets = Vec::with_capacity(page.rows.len() + 1);
    let mut offset = 0;
    row_offsets.push(offset);
    for (index, row) in page.rows.iter().enumerate() {
        offset += row.leading_gap(index) + u32::from(row.separator) + row.height();
        row_offsets.push(offset);
    }
    let mut presentation = Presentation {
        page,
        row_offsets,
        retained_selection: Cell::new(None),
        sessions,
        version_min_width,
        compact_empty,
        show_credentials,
        credentials,
        hints,
        more: picker.keybindings.hint("command_list"),
        add: picker.keybindings.hint("session_add"),
        access_sets,
    };
    let width = u32::from(picker.app.size().0);
    chrome.header.render(&presentation, theme, width);
    presentation.render_footer(&chrome.footer, theme, width);
    *chrome.presentation.borrow_mut() = Some(presentation);
    chrome.body.visible(true);
}

fn abbreviated(value: &str, limit: usize) -> String {
    let value = display(value);
    if value.chars().count() > limit {
        value.chars().take(limit - 1).chain(['…']).collect()
    } else {
        value
    }
}

pub(super) fn session_expirations(picker: &Picker) -> BTreeMap<String, DateTime<Utc>> {
    picker
        .snapshot
        .sessions
        .iter()
        .filter_map(|session| {
            picker
                .workflow
                .session_expiration(&session.start_url)
                .ok()
                .flatten()
                .map(|expiration| (session.start_url.clone(), expiration))
        })
        .collect()
}

pub(super) fn render_sessions(picker: &mut Picker, preferred: Option<&str>) {
    let query = picker.input.value().to_lowercase();
    let theme = picker.chrome.theme.get();
    let now = Utc::now();
    let rows = picker
        .snapshot
        .sessions
        .iter()
        .filter(|session| matches_query(&session.name, &query))
        .enumerate()
        .map(|(index, session)| {
            let right = picker
                .session_expirations
                .get(&session.start_url)
                .map(|&expiry| {
                    if expiry <= now {
                        "Expired".into()
                    } else {
                        format!("Expires {}", picker.time_format.format(expiry))
                    }
                });
            Row {
                id: session.name.clone(),
                title: abbreviated(&session.name, 62),
                subtitle: Some(display(&session.start_url)),
                right,
                indicator: Some(if session.authenticated {
                    picker.secondary
                } else {
                    theme.error
                }),
                tone: Tone::Normal,
                separator: index > 0,
            }
        })
        .collect();
    let empty = if picker.snapshot.sessions.is_empty() {
        "No SSO sessions configured"
    } else {
        "No items found"
    };
    let project_badge = super::projects::summary_badge(picker);
    let mut hints = vec![
        ("select", "Select"),
        ("session_add", "Add"),
        ("access_sets", "Access sets"),
    ];
    if project_badge.is_some() {
        hints.push(("project_targets", "Project"));
    }
    hints.extend([("session_edit", "Edit"), ("quit", "Quit")]);
    render(
        picker,
        preferred,
        Page {
            title: "AWS SSO Sessions".into(),
            subtitle: format!("{} sessions", picker.snapshot.sessions.len()),
            right_header: project_badge.unwrap_or_default(),
            placeholder: "Search...",
            empty: empty.into(),
            rows,
            hints,
        },
    );
}
