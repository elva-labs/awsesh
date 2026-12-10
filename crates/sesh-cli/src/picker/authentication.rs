use super::keybindings::Control;
use super::{Operation, Picker, Screen, Variant, dialog::Dialog};
use crate::snapshot::display;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use opentui::{app::TaskHandle, input::KeyEventKind, prelude::*, widget::View as Panel};
use sesh_command_service::{copy_to_clipboard, open_browser};
use sesh_workflow::{LoginPrompt, Snapshot, Workflow};
use std::{cell::RefCell, rc::Rc, time::Duration};

const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub(super) struct View {
    body: Panel,
    details: Panel,
    progress: Text,
    spinner_timer: TimerId,
    countdown_timer: Option<TimerId>,
    prompt: Option<LoginPrompt>,
    clipboard: Text,
    copy_task: Option<TaskHandle>,
}

impl View {
    fn new(picker: &Picker, app: &App) -> Self {
        let theme = app.theme();
        let header = picker.dialog.header(
            app,
            "Authenticate with AWS SSO",
            &picker.keybindings.hint("back"),
            theme.foreground,
        );
        let footer = Panel::new(app)
            .row()
            .gap(1)
            .justify(Justify::SpaceBetween)
            .padding_edge(Edge::Bottom, 1)
            .child(
                &Panel::new(app)
                    .padding_x(1)
                    .child(&picker.dialog.control_label(
                        app,
                        ["c".fg(theme.foreground), " Copy code".fg(theme.muted)],
                        "authentication_copy",
                        theme.foreground,
                        Color::TRANSPARENT,
                    )),
            )
            .child(
                &Panel::new(app)
                    .padding_x(1)
                    .child(&picker.dialog.control_label(
                        app,
                        "Cancel",
                        "back",
                        theme.muted,
                        Color::TRANSPARENT,
                    )),
            );
        let spinner = Text::new(app, SPINNER_FRAMES[0])
            .fg(theme.highlight_bg)
            .shrink(0.0);
        let progress = Text::new(app, "Starting authentication...")
            .fg(theme.foreground)
            .wrap(WrapMode::Word);
        let details = Panel::new(app).align_items(Align::Center).gap(1);
        let body = Panel::new(app)
            .padding_x(2)
            .gap(1)
            .child(&header)
            .child(&details)
            .child(&footer);
        details.add(
            &Panel::new(app)
                .row()
                .gap(1)
                .align_items(Align::Center)
                .child(&spinner)
                .child(&progress),
        );
        let mut frame = 0;
        let spinner_timer = app.set_interval(Duration::from_millis(80), move |_| {
            frame = (frame + 1) % SPINNER_FRAMES.len();
            spinner.set_text(SPINNER_FRAMES[frame]);
        });
        Self {
            body,
            details,
            progress,
            spinner_timer,
            countdown_timer: None,
            prompt: None,
            clipboard: Text::new(app, "").fg(theme.muted).margin_edge(Edge::Top, 1),
            copy_task: None,
        }
    }

    fn show_prompt(
        &mut self,
        app: &App,
        state: &Rc<RefCell<Picker>>,
        dialog: &Dialog,
        authorization: Authorization,
    ) {
        let Authorization {
            prompt,
            verification_uri,
            expires_at,
            copied,
            opened,
        } = authorization;
        let theme = app.theme();
        let primary = theme.highlight_bg;
        let browser_message = if opened {
            "A browser window has been opened."
        } else {
            "Open the verification URL in your browser."
        };
        let countdown = Text::new(app, remaining(expires_at)).fg(theme.muted);
        self.details.insert(
            0,
            &Text::new(app, browser_message)
                .fg(theme.foreground)
                .align(Alignment::Center)
                .wrap(WrapMode::Word),
        );
        self.details.insert(
            1,
            &dialog.control(
                Text::new(app, display(&verification_uri))
                    .fg(primary)
                    .underline()
                    .align(Alignment::Center)
                    .wrap(WrapMode::Char)
                    .selectable(false),
                "select",
            ),
        );
        self.details.insert(
            2,
            &Panel::new(app)
                .align_items(Align::Center)
                .child(&Text::new(app, "Enter this code in the browser:").fg(theme.foreground))
                .child(
                    &Panel::new(app)
                        .border(BorderStyle::Single)
                        .border_color(primary)
                        .padding_x(2)
                        .margin_edge(Edge::Top, 1)
                        .child(&Text::new(app, display(&prompt.code)).fg(primary).bold()),
                )
                .child(&self.clipboard),
        );
        self.details.add(&countdown);
        self.progress.set_text("Waiting for authentication...");
        self.clipboard.set_text(copy_status(copied));
        self.prompt = Some(prompt);

        let state = Rc::downgrade(state);
        self.countdown_timer = Some(app.set_interval(Duration::from_secs(1), move |cx| {
            if Utc::now() >= expires_at
                && let Some(state) = state.upgrade()
            {
                let mut picker = state.borrow_mut();
                picker.cancel_pending();
                close(&mut picker, cx.app());
                if matches!(picker.screen, Screen::Sessions) {
                    picker.toast(Variant::Error, "Authentication timed out", 5);
                } else {
                    picker.error("Authentication timed out");
                }
            } else {
                countdown.set_text(remaining(expires_at));
            }
        }));
    }
}

struct Authorization {
    prompt: LoginPrompt,
    verification_uri: String,
    expires_at: DateTime<Utc>,
    copied: bool,
    opened: bool,
}

async fn request_authorization(workflow: &Workflow, name: &str) -> Result<Authorization> {
    let prompt = workflow.start_login(name).await?;
    let (verification_uri, expires_at) = workflow
        .login_prompt_metadata(name)
        .context("Start a new SSO login")?;
    let code = prompt.code.clone();
    let url = prompt.url.clone();
    let copied = tokio::task::spawn_blocking(move || copy_to_clipboard(&code)).await?;
    let opened = tokio::task::spawn_blocking(move || open_browser(&url)).await?;
    Ok(Authorization {
        verification_uri: if verification_uri.is_empty() {
            prompt.url.clone()
        } else {
            verification_uri
        },
        prompt,
        expires_at,
        copied,
        opened,
    })
}

pub(super) fn start(
    state: &Rc<RefCell<Picker>>,
    app: &App,
    name: String,
    on_success: impl FnOnce(&Rc<RefCell<Picker>>, &mut Cx<'_>, Snapshot) + 'static,
) {
    let workflow = {
        let mut picker = state.borrow_mut();
        picker.message("");
        app.blur();
        let view = View::new(&picker, app);
        picker.dialog.show(app, &view.body);
        picker.authentication = Some(view);
        picker.workflow.clone()
    };
    let request_workflow = workflow.clone();
    let request_name = name.clone();
    let pending_name = name.clone();
    let completion_state = Rc::clone(state);
    let task = app.spawn(
        async move { request_authorization(&request_workflow, &request_name).await },
        move |cx, result| {
            {
                let mut picker = completion_state.borrow_mut();
                let authorization = match result {
                    Ok(authorization) => authorization,
                    Err(error) => {
                        fail(&mut picker, cx.app(), &name, error);
                        return;
                    }
                };
                let Picker {
                    authentication,
                    dialog,
                    ..
                } = &mut *picker;
                let Some(view) = authentication else {
                    return;
                };
                view.show_prompt(cx.app(), &completion_state, dialog, authorization);
            }
            let poll_name = name.clone();
            let pending_name = name.clone();
            let state = Rc::clone(&completion_state);
            let task = cx.app().spawn(
                async move {
                    while !workflow.poll_login(&poll_name).await?.complete {}
                    workflow.snapshot(Some(&poll_name), false)
                },
                move |cx, result| {
                    let mut picker = state.borrow_mut();
                    match result {
                        Ok(snapshot) => {
                            picker.pending = None;
                            close(&mut picker, cx.app());
                            drop(picker);
                            on_success(&state, cx, snapshot);
                        }
                        Err(error) => fail(&mut picker, cx.app(), &name, error),
                    }
                },
            );
            completion_state.borrow_mut().pending = Some((Operation::SignIn(pending_name), task));
        },
    );
    state.borrow_mut().pending = Some((Operation::SignIn(pending_name), task));
}

fn remaining(expires_at: DateTime<Utc>) -> String {
    let milliseconds = (expires_at - Utc::now()).num_milliseconds().max(0);
    let seconds = (milliseconds + 999) / 1000;
    format!("Time remaining: {}:{:02}", seconds / 60, seconds % 60)
}

fn copy_status(copied: bool) -> &'static str {
    if copied {
        "Code copied to clipboard"
    } else {
        "Could not copy code to clipboard"
    }
}

fn fail(picker: &mut Picker, app: &App, name: &str, error: anyhow::Error) {
    picker.pending = None;
    picker.workflow.cancel_login(name);
    close(picker, app);
    if matches!(picker.screen, Screen::Sessions) {
        picker.toast_error(&error);
    } else {
        picker.error(&format!("{error:#}"));
    }
}

fn close(picker: &mut Picker, app: &App) {
    if let Some(view) = picker.authentication.take() {
        app.cancel_timer(view.spinner_timer);
        if let Some(timer) = view.countdown_timer {
            app.cancel_timer(timer);
        }
        if let Some(task) = view.copy_task {
            task.abort();
        }
    }
    picker.dialog.close();
}

pub(super) fn handle_key(picker: &mut Picker, cx: &mut Cx<'_>, key: Control<'_>) -> bool {
    if key.kind() != KeyEventKind::Press {
        return true;
    }
    let quit = picker.keybindings.matches("quit", key);
    if quit || picker.keybindings.matches("back", key) {
        picker.cancel_pending();
        close(picker, cx.app());
        if quit {
            cx.quit();
        }
    } else if let Some(view) = &mut picker.authentication
        && let Some(prompt) = &view.prompt
    {
        if picker.keybindings.direct("c", key)
            || picker.keybindings.matches("authentication_copy", key)
        {
            if let Some(task) = view.copy_task.take() {
                task.abort();
            }
            let code = prompt.code.clone();
            let clipboard = view.clipboard.clone();
            view.copy_task = Some(cx.app().spawn(
                async move { tokio::task::spawn_blocking(move || copy_to_clipboard(&code)).await },
                move |_, result| {
                    clipboard.set_text(copy_status(result.unwrap_or(false)));
                },
            ));
        } else if picker.keybindings.matches("select", key) {
            let url = prompt.url.clone();
            cx.app().runtime().spawn_blocking(move || {
                let _ = open_browser(&url);
            });
        }
    }
    true
}
