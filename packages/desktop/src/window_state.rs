use serde::{Deserialize, Serialize};
use std::{cell::RefCell, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

thread_local! {
    static WRITER: RefCell<PlacementWriter> = RefCell::default();
}

#[derive(Default)]
struct PlacementWriter {
    latest: Option<WindowState>,
    saved: Option<WindowState>,
    writing: Option<std::thread::JoinHandle<Option<WindowState>>>,
}

impl PlacementWriter {
    fn collect(&mut self) {
        if let Some(task) = self.writing.take()
            && let Ok(Some(state)) = task.join()
        {
            self.saved = Some(state);
        }
    }

    fn submit(&mut self) {
        if self
            .writing
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        self.collect();
        if let Some(state) = self.latest
            && self.saved != Some(state)
        {
            self.writing = std::thread::Builder::new()
                .spawn(move || persist(state))
                .ok();
        }
    }
}

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .or_else(|| std::env::var_os("HOME"))
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("awsesh/window.json"))
}

pub fn load() -> Option<WindowState> {
    let state: WindowState = serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()?;
    let state = [state.x, state.y, state.width, state.height]
        .iter()
        .all(|value| value.is_finite())
        .then_some(state)?;
    WRITER.with_borrow_mut(|writer| {
        writer.latest = Some(state);
        writer.saved = Some(state);
    });
    Some(state)
}

pub fn restore_visible(window: &rune::WindowHandle) {
    let Some(placement) = window.placement() else {
        return;
    };
    let Some(((x, y), (width, height))) = placement.display else {
        return;
    };
    let (left, top) = placement.position;
    let intersects = i64::from(left) < i64::from(x) + i64::from(width)
        && i64::from(top) < i64::from(y) + i64::from(height)
        && i64::from(left) + i64::from(placement.content_size.0) > i64::from(x)
        && i64::from(top) + i64::from(placement.content_size.1) > i64::from(y);
    if !intersects {
        window.center();
    }
}

pub fn save(window: &rune::WindowHandle) {
    let Some(placement) = window.placement() else {
        return;
    };
    if placement.full_screen || placement.minimized {
        return;
    }
    let next = if placement.maximized {
        WRITER.with_borrow(|writer| {
            writer.latest.map(|state| WindowState {
                maximized: true,
                ..state
            })
        })
    } else {
        Some(WindowState {
            x: placement.position.0 as f32,
            y: placement.position.1 as f32,
            width: (f64::from(placement.content_size.0) / placement.scale) as f32,
            height: (f64::from(placement.content_size.1) / placement.scale) as f32,
            maximized: false,
        })
    };
    WRITER.with_borrow_mut(|writer| {
        writer.latest = next;
        writer.submit();
    });
}

pub fn finish() {
    WRITER.with_borrow_mut(|writer| {
        writer.collect();
        if let Some(state) = writer.latest
            && writer.saved != Some(state)
        {
            writer.saved = persist(state);
        }
    });
}

fn persist(state: WindowState) -> Option<WindowState> {
    let file = path()?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    let contents = serde_json::to_string_pretty(&state).ok()?;
    let temporary = file.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&temporary, contents)
        .and_then(|_| std::fs::rename(&temporary, file))
        .is_err()
    {
        let _ = std::fs::remove_file(temporary);
        return None;
    }
    Some(state)
}
