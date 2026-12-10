use super::{Operation, Picker, Screen, Variant, actions, keybindings::Control};
use crate::migration::Plan;
use opentui::{input::KeyEventKind, prelude::*};
use std::{cell::RefCell, rc::Rc};

pub(super) enum Prompt {
    Migration(Plan),
    #[cfg(windows)]
    Wsl(std::path::PathBuf),
}

pub(super) fn check(state: &Rc<RefCell<Picker>>, app: &App) {
    {
        let picker = state.borrow();
        if !picker.snapshot.sessions.is_empty() {
            drop(picker);
            check_wsl(state, app);
            return;
        }
    }
    let mut picker = state.borrow_mut();
    match Plan::load() {
        Ok(Some(plan)) if plan.should_prompt() => {
            show(
                &mut picker,
                app,
                Prompt::Migration(plan),
                "Old config detected",
                "Would you like to migrate your sessions to the new format?",
                " Skip ",
                " Migrate ",
            );
            return;
        }
        Err(error) => picker.toast(Variant::Error, &error, 5),
        _ => {}
    }
    drop(picker);
    check_wsl(state, app);
}

fn show(
    picker: &mut Picker,
    app: &App,
    prompt: Prompt,
    title: &str,
    message: &str,
    cancel: &str,
    confirm: &str,
) {
    let theme = app.theme();
    let buttons = View::new(app)
        .row()
        .gap(1)
        .padding_edge(Edge::Bottom, 1)
        .child(
            &picker
                .dialog
                .control_label(app, cancel, "back", theme.muted, Color::TRANSPARENT),
        )
        .child(&picker.dialog.control_label(
            app,
            confirm,
            "select",
            theme.background,
            theme.highlight_bg,
        ));
    let body = View::new(app)
        .padding_x(2)
        .gap(1)
        .child(&picker.dialog.header(
            app,
            title,
            &picker.keybindings.hint("back"),
            theme.foreground,
        ))
        .child(
            &Text::new(app, message)
                .fg(theme.muted)
                .wrap(WrapMode::Word)
                .margin_edge(Edge::Bottom, 1),
        )
        .child(&buttons);
    picker.dialog.show(app, &body);
    picker.screen = Screen::Startup(prompt);
}

#[cfg(not(windows))]
fn check_wsl(_state: &Rc<RefCell<Picker>>, _app: &App) {}

#[cfg(windows)]
fn check_wsl(state: &Rc<RefCell<Picker>>, app: &App) {
    use std::{
        fs,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let Ok(paths) = sesh_core::SnapshotPaths::from_environment() else {
        return;
    };
    let marker = paths.data_dir.join("use-wsl-credentials-prompted");
    let already_prompted = fs::read(paths.data_dir.join("kv.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|kv| kv["use-wsl-credentials-prompted"].as_bool() == Some(true));
    if marker.is_file() || already_prompted {
        return;
    }
    let state = Rc::downgrade(state);
    app.spawn(tokio::task::spawn_blocking(move || {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        Command::new("wsl").args(["--list", "--quiet"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null()).stderr(Stdio::null()).output().is_ok_and(|output| {
                output.status.success() && String::from_utf8_lossy(&output.stdout)
                    .replace(['\0', '\u{feff}'], "").trim().len() > 0
            })
    }), move |cx, result| {
        let available = result.unwrap_or(false);
        if !available {
            let _ = mark_wsl_checked(&marker);
            return;
        }
        let Some(state) = state.upgrade() else { return };
        let mut picker = state.borrow_mut();
        if !matches!(picker.screen, Screen::Sessions) || picker.pending.is_some() || picker.dialog.active() {
            return;
        }
        show(
            &mut picker, cx.app(), Prompt::Wsl(marker), "WSL Detected",
            "Write AWS credentials to WSL instead of Windows when assuming roles? You can change this later in Settings.",
            " Keep Windows ", " Use WSL ",
        );
    });
}

#[cfg(windows)]
fn mark_wsl_checked(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?;
    Ok(())
}

pub(super) fn handle_key(
    state: &Rc<RefCell<Picker>>,
    cx: &mut Cx<'_>,
    control: Control<'_>,
) -> bool {
    let mut picker = state.borrow_mut();
    let skip = picker.keybindings.matches("back", control);
    if !skip && !picker.keybindings.matches("select", control) {
        return false;
    }
    if control.kind() != KeyEventKind::Press {
        return true;
    }
    let Screen::Startup(prompt) = std::mem::replace(&mut picker.screen, Screen::Sessions) else {
        return false;
    };
    picker.dialog.close();
    picker.show_sessions();
    let plan = match prompt {
        Prompt::Migration(plan) => plan,
        #[cfg(windows)]
        Prompt::Wsl(marker) => {
            if let Err(error) = mark_wsl_checked(&marker) {
                picker.toast_error(&error.into());
            } else if !skip {
                match super::configuration::save("useWslCredentials", serde_json::json!(true)) {
                    Ok(()) => picker.success("Credentials will target WSL"),
                    Err(error) => picker.toast_error(&error),
                }
            }
            return true;
        }
    };
    if let Err(error) = plan.mark_checked() {
        picker.toast(Variant::Error, &error.to_string(), 5);
        return true;
    }
    if skip {
        picker.toast(
            Variant::Info,
            "Migration skipped. Run 'awsesh migrate' to migrate later.",
            5,
        );
        drop(picker);
        check_wsl(state, cx.app());
        return true;
    }
    let workflow = picker.workflow.clone();
    drop(picker);
    actions::run(
        state,
        cx.app(),
        Operation::Write,
        actions::Progress::ToastErrors("Migrating sessions…"),
        async move {
            let outcome = plan.apply(true).map_err(anyhow::Error::msg)?;
            Ok((outcome, workflow.snapshot(None, false)?))
        },
        |state, cx, (outcome, snapshot)| {
            let mut picker = state.borrow_mut();
            picker.replace_snapshot(snapshot);
            picker.show_sessions();
            if outcome.errors > 0 {
                picker.toast(
                    Variant::Warning,
                    &format!(
                        "Migrated {} sessions with {} errors",
                        outcome.migrated, outcome.errors
                    ),
                    5,
                );
            } else {
                picker.success(&format!("Migrated {} sessions", outcome.migrated));
            }
            drop(picker);
            check_wsl(state, cx.app());
        },
    );
    true
}
