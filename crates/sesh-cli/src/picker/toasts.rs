use crate::snapshot::display;
use opentui::prelude::*;
use std::{cell::RefCell, rc::Rc, time::Duration};

pub(super) enum Variant {
    Info,
    Success,
    Warning,
    Error,
}

enum Body {
    Message(String),
    Credentials {
        account: String,
        role: String,
        profile: Option<String>,
    },
}

struct Toast {
    id: u64,
    variant: Variant,
    body: Body,
}

pub(super) struct Toasts {
    stack: View,
    info: Color,
    entries: Vec<Toast>,
    next_id: u64,
}

impl Toasts {
    pub(super) fn contains(&self, x: u16, y: u16) -> bool {
        self.stack.is_shown()
            && self
                .stack
                .children()
                .iter()
                .any(|card| card.rect().contains(f64::from(x), f64::from(y)))
    }

    pub(super) fn mount(app: &App, info: Color) -> Rc<RefCell<Self>> {
        let stack = View::new(app)
            .absolute()
            .position(Edge::Top, 1)
            .position(Edge::Right, 2)
            .gap(1)
            .z_index(11)
            .visible(false);
        app.root().add(&stack);
        let toasts = Rc::new(RefCell::new(Self {
            stack,
            info,
            entries: Vec::new(),
            next_id: 0,
        }));
        let weak = Rc::downgrade(&toasts);
        app.on_resize(move |cx, _, _| {
            if let Some(toasts) = weak.upgrade() {
                toasts.borrow().resize(cx.app());
            }
        });
        toasts
    }

    pub(super) fn show(
        stack: &Rc<RefCell<Self>>,
        app: &App,
        variant: Variant,
        message: &str,
        duration: Duration,
    ) {
        let message = message
            .split('\n')
            .map(display)
            .collect::<Vec<_>>()
            .join("\n");
        Self::push(stack, app, variant, Body::Message(message), duration);
    }

    pub(super) fn credentials(
        stack: &Rc<RefCell<Self>>,
        app: &App,
        account: &str,
        role: &str,
        profile: Option<&str>,
    ) {
        Self::push(
            stack,
            app,
            Variant::Success,
            Body::Credentials {
                account: display(account),
                role: display(role),
                profile: profile.map(display),
            },
            Duration::from_secs(3),
        );
    }

    fn push(
        stack: &Rc<RefCell<Self>>,
        app: &App,
        variant: Variant,
        body: Body,
        duration: Duration,
    ) {
        let id = {
            let mut toasts = stack.borrow_mut();
            let id = toasts.next_id;
            toasts.next_id += 1;
            toasts.entries.push(Toast { id, variant, body });
            toasts.render(app);
            id
        };
        let weak = Rc::downgrade(stack);
        app.set_timeout(duration, move |cx| {
            if let Some(toasts) = weak.upgrade() {
                let mut toasts = toasts.borrow_mut();
                if let Some(index) = toasts.entries.iter().position(|toast| toast.id == id) {
                    toasts.entries.remove(index);
                    toasts.render(cx.app());
                }
            }
        });
    }

    pub(super) fn set_info(&mut self, app: &App, info: Color) {
        self.info = info;
        self.render(app);
    }

    fn resize(&self, app: &App) {
        let width = app.size().0.saturating_sub(4).min(50);
        self.stack
            .max_width(width)
            .visible(width >= 5 && !self.entries.is_empty());
    }

    fn render(&self, app: &App) {
        self.resize(app);
        self.stack.clear();
        let theme = app.theme();
        for toast in &self.entries {
            let color = match toast.variant {
                Variant::Info => self.info,
                Variant::Success => theme.success,
                Variant::Warning => theme.warning,
                Variant::Error => theme.error,
            };
            let card = View::new(app)
                .border(BorderStyle::Single)
                .border_color(color)
                .bg(theme.background)
                .padding_x(1)
                .shrink(0.0);
            let value = |text| {
                Text::new(app, text)
                    .fg(theme.foreground)
                    .wrap(WrapMode::Word)
            };
            match &toast.body {
                Body::Message(message) => {
                    card.add(&value(message));
                }
                Body::Credentials {
                    account,
                    role,
                    profile,
                } => {
                    card.add(
                        &Text::new(app, "Credentials Set")
                            .fg(color)
                            .bold()
                            .wrap(WrapMode::Word),
                    );
                    for (label, value) in [
                        ("Account: ", Some(account)),
                        ("Role: ", Some(role)),
                        ("Profile: ", profile.as_ref()),
                    ] {
                        if let Some(value) = value {
                            card.add(
                                &Text::new(
                                    app,
                                    [label.fg(theme.muted), value.as_str().fg(theme.foreground)],
                                )
                                .wrap(WrapMode::Word),
                            );
                        }
                    }
                }
            }
            self.stack.add(&card);
        }
    }
}
