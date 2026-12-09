use super::Presentation;
use opentui::prelude::*;
use std::cell::RefCell;

pub(super) struct Footer {
    app: App,
    view: View,
    rendered: RefCell<Option<RenderedFooter>>,
}

#[derive(PartialEq, Eq)]
struct FooterContent {
    theme: Theme,
    credentials: Option<Vec<(&'static str, String)>>,
    hints: Vec<(&'static str, String, &'static str)>,
    more: String,
}

struct RenderedFooter {
    content: FooterContent,
    actions: Vec<(&'static str, Text)>,
}

impl Footer {
    pub(super) fn new(app: &App) -> Self {
        Self {
            app: app.clone(),
            view: View::new(app).shrink(0.0).overflow(Overflow::Hidden),
            rendered: RefCell::new(None),
        }
    }

    pub(super) fn widget(&self) -> &View {
        &self.view
    }

    pub(super) fn render(&self, presentation: &Presentation, theme: Theme, width: u32) {
        let content = FooterContent {
            theme,
            credentials: presentation
                .show_credentials
                .then(|| presentation.credentials.clone()),
            hints: presentation
                .hints
                .iter()
                .filter(|(action, _, _)| {
                    if presentation.sessions {
                        match *action {
                            "select" => width >= 52,
                            "session_edit" | "quit" => width >= 62,
                            _ => true,
                        }
                    } else {
                        true
                    }
                })
                .cloned()
                .collect(),
            more: presentation.more.clone(),
        };
        let mut rendered = self.rendered.borrow_mut();
        if rendered
            .as_ref()
            .is_some_and(|previous| previous.content == content)
        {
            return;
        }

        self.view.clear();
        if let Some(credentials) = &content.credentials {
            self.view.add(&self.credentials(credentials, theme));
        }
        let hints = self.section().align_items(Align::Center);
        if content.credentials.is_none() {
            hints
                .border(BorderStyle::Single)
                .border_sides(Sides::TOP)
                .border_color(theme.border);
        }
        let left = self.group();
        let mut actions = Vec::new();
        for (action, key, label) in &content.hints {
            let hint = self.hint(key, label, theme);
            left.add(&hint);
            actions.push((*action, hint));
        }
        hints.add(&left);
        if !content.more.is_empty() {
            let more = self.hint(&content.more, "More", theme);
            hints.add(&self.group().child(&more));
            actions.push(("command_list", more));
        }
        self.view.add(&hints);
        *rendered = Some(RenderedFooter { content, actions });
    }

    pub(super) fn action_at(&self, x: f64, y: f64) -> Option<&'static str> {
        if !self.view.is_shown() || !self.view.rect().contains(x, y) {
            return None;
        }
        self.rendered
            .borrow()
            .as_ref()?
            .actions
            .iter()
            .find_map(|(action, hint)| hint.rect().contains(x, y).then_some(*action))
    }

    fn section(&self) -> View {
        View::new(&self.app)
            .row()
            .padding_x(1)
            .justify(Justify::SpaceBetween)
    }

    fn group(&self) -> View {
        View::new(&self.app).row().gap(2).shrink(1.0)
    }

    fn credentials(&self, fields: &[(&str, String)], theme: Theme) -> View {
        let row = self
            .section()
            .border(BorderStyle::Single)
            .border_sides(Sides::TOP | Sides::BOTTOM)
            .border_color(theme.border);
        if fields.is_empty() {
            row.add(
                &View::new(&self.app).shrink(1.0).child(
                    &Text::new(&self.app, "No active credentials")
                        .fg(theme.muted)
                        .wrap(WrapMode::Word),
                ),
            );
            return row;
        }

        let details = self.group();
        row.add(&details);
        for (label, value) in fields {
            let text = self.text(label, theme.muted, value, theme.foreground);
            if *label == "Expires " {
                row.add(&View::new(&self.app).shrink(1.0).child(&text));
            } else {
                details.add(&text);
            }
        }
        row
    }

    fn hint(&self, key: &str, label: &str, theme: Theme) -> Text {
        self.text(key, theme.foreground, &format!(" {label}"), theme.muted)
            .selectable(false)
    }

    fn text(&self, first: &str, first_color: Color, second: &str, second_color: Color) -> Text {
        Text::new(
            &self.app,
            vec![
                Span::styled(first.to_owned(), Style::new().fg(first_color)),
                Span::styled(second.to_owned(), Style::new().fg(second_color)),
            ],
        )
        .wrap(WrapMode::Word)
        .shrink(1.0)
    }
}
