use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::mpsc::{self, Sender},
    thread::JoinHandle,
};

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
    dispatched: Option<WindowState>,
    sender: Option<Sender<WindowState>>,
    worker: Option<JoinHandle<Option<WindowState>>>,
}

impl PlacementWriter {
    fn ensure_worker(&mut self) -> Option<&Sender<WindowState>> {
        if self.sender.is_none() {
            let (sender, receiver) = mpsc::channel::<WindowState>();
            let handle = std::thread::Builder::new()
                .name("sesh-window-state".into())
                .spawn(move || {
                    let mut saved = None;
                    while let Ok(mut pending) = receiver.recv() {
                        while let Ok(newer) = receiver.try_recv() {
                            pending = newer;
                        }
                        if saved != Some(pending)
                            && let Some(written) = persist(pending)
                        {
                            saved = Some(written);
                        }
                    }
                    saved
                })
                .ok()?;
            self.sender = Some(sender);
            self.worker = Some(handle);
        }
        self.sender.as_ref()
    }

    fn submit(&mut self) {
        let Some(state) = self.latest else {
            return;
        };
        if self.dispatched == Some(state) {
            return;
        }
        if let Some(sender) = self.ensure_worker()
            && sender.send(state).is_ok()
        {
            self.dispatched = Some(state);
        }
    }

    fn finish(&mut self) {
        self.sender = None;
        let saved = self
            .worker
            .take()
            .and_then(|handle| handle.join().ok().flatten());
        if let Some(state) = self.latest
            && saved != Some(state)
        {
            let _ = persist(state);
        }
        self.dispatched = self.latest;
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
        writer.dispatched = Some(state);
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
    WRITER.with_borrow_mut(PlacementWriter::finish);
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
