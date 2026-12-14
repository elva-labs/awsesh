use crate::{Sesh, Tx, updater_install, updater_release};
use anyhow::Result;
use serde_json::json;
use std::sync::mpsc::{self, Sender};

/// The running release, including any `-beta.N` suffix.
pub const VERSION: &str = match option_env!("AWSESH_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
const FIRST_CHECK: f64 = 5.;
const CHECK_INTERVAL: f64 = 6. * 60. * 60.;
/// How long a staged update waits for pending work before Sesh quits anyway. The swap script
/// gives up after two minutes, so this must stay well below that.
const RESTART_GRACE: f64 = 10.;

#[derive(Clone)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// The package-manager command that updates this installation, when Sesh must not.
    pub command: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Check { manual: bool },
    Install,
}

#[derive(Debug, PartialEq)]
pub enum Operation {
    Check,
    Install(String),
}

pub struct Request {
    pub id: u64,
    pub operation: Operation,
}

pub enum Response {
    Checked(Result<updater_release::Check>),
    Installed(Result<()>),
}

pub enum Event {
    Ready,
    Complete(u64, Response),
}

fn runtime_error(error: &std::io::Error) -> anyhow::Error {
    anyhow::anyhow!("Cannot start update worker: {error}")
}

pub fn start_worker(respond: impl Fn(Event) -> bool + Send + 'static) -> Sender<Request> {
    let (sender, requests) = mpsc::channel::<Request>();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        if runtime.is_ok() && !respond(Event::Ready) {
            return;
        }
        while let Ok(request) = requests.recv() {
            let result = match request.operation {
                Operation::Check => Response::Checked(
                    runtime
                        .as_ref()
                        .map_err(runtime_error)
                        .and_then(|runtime| runtime.block_on(updater_release::check(VERSION))),
                ),
                Operation::Install(version) => Response::Installed(
                    runtime
                        .as_ref()
                        .map_err(runtime_error)
                        .and_then(|runtime| runtime.block_on(updater_install::install(&version))),
                ),
            };
            if !respond(Event::Complete(request.id, result)) {
                break;
            }
        }
    });
    sender
}

enum Startup {
    AwaitingWorker,
    AwaitingWindow,
    Confirmed,
}

pub struct Updates {
    pub sender: Option<Sender<Request>>,
    job: Option<(u64, Job)>,
    startup: Startup,
    pub available: Option<Release>,
    pub checked: bool,
    pub supported: bool,
    pub restarting: bool,
    restart_due: f64,
    due: f64,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            sender: None,
            job: None,
            startup: Startup::AwaitingWorker,
            available: None,
            checked: false,
            supported: true,
            restarting: false,
            restart_due: 0.,
            due: FIRST_CHECK,
        }
    }
}

impl Updates {
    pub fn worker_ready(&mut self) {
        if matches!(self.startup, Startup::AwaitingWorker) {
            self.startup = Startup::AwaitingWindow;
        }
    }

    pub fn confirm_startup(&mut self, preview: bool, window_open: bool) -> bool {
        if preview || !window_open || !matches!(self.startup, Startup::AwaitingWindow) {
            return false;
        }
        self.startup = Startup::Confirmed;
        true
    }

    pub fn can_check(&self) -> bool {
        self.supported && self.job.is_none() && !self.restarting
    }

    pub fn can_install(&self) -> bool {
        self.can_check() && self.available.is_some()
    }

    pub fn installing(&self) -> bool {
        matches!(self.job, Some((_, Job::Install))) || self.restarting
    }

    pub fn next_due(&self, window_focused: bool) -> Option<f64> {
        if self.restarting {
            Some(self.restart_due)
        } else if self.can_check() && window_focused {
            Some(self.due)
        } else {
            None
        }
    }

    /// One-line state for Settings.
    pub fn status(&self) -> String {
        if self.restarting {
            "Restarting to finish the update…".into()
        } else if self.installing() {
            match &self.available {
                Some(release) => format!("Downloading Sesh {}…", release.version),
                None => "Downloading update…".into(),
            }
        } else if matches!(self.job, Some((_, Job::Check { .. }))) {
            "Checking for updates…".into()
        } else if !self.supported {
            "Automatic updates are not available on this platform".into()
        } else if let Some(release) = &self.available {
            match &release.command {
                Some(command) => format!(
                    "Sesh {} is available. Update with: {command}",
                    release.version
                ),
                None => format!("Sesh {} is available", release.version),
            }
        } else if self.checked {
            "Sesh is up to date".into()
        } else {
            String::new()
        }
    }
}

impl Sesh {
    fn send_update_request(&mut self, operation: Operation, job: Job) -> bool {
        let id = self.next_id();
        let sent = self
            .updates
            .sender
            .as_ref()
            .is_some_and(|sender| sender.send(Request { id, operation }).is_ok());
        if sent {
            self.updates.job = Some((id, job));
        }
        sent
    }

    pub fn check_for_updates(&mut self, manual: bool) {
        if self.preview
            || !self.updates.can_check()
            || self
                .form
                .as_ref()
                .is_some_and(|form| form.operation == "installUpdate")
        {
            return;
        }
        self.updates.due = self.clock + CHECK_INTERVAL;
        if manual {
            self.error = false;
            self.message.clear();
        }
        if !self.send_update_request(Operation::Check, Job::Check { manual }) && manual {
            self.error = true;
            self.message = "Update worker stopped. Restart Sesh.".into();
        }
    }

    pub fn offer_update_install(&mut self, tx: &mut Tx) {
        if self.preview || !self.updates.can_install() {
            return;
        }
        let Some(release) = self.updates.available.clone() else {
            return;
        };
        self.error = false;
        if let Some(command) = release.command {
            self.message =
                format!("Copied \u{201c}{command}\u{201d}. Run it in a terminal to update Sesh.");
            tx.copy(command);
            return;
        }
        self.message.clear();
        self.show_form(
            &format!("Update to Sesh {}?", release.version),
            "Sesh will download the update and restart when it is ready.",
            vec![],
            "installUpdate",
            json!({"version": release.version}),
            tx,
        );
    }

    pub fn install_confirmed_update(&mut self, version: &str) {
        if self.preview
            || !self.updates.can_install()
            || !self
                .updates
                .available
                .as_ref()
                .is_some_and(|release| release.version == version && release.command.is_none())
        {
            return;
        }
        self.form = None;
        self.error = false;
        self.message.clear();
        if !self.send_update_request(Operation::Install(version.into()), Job::Install) {
            self.error = true;
            self.message = "Update worker stopped. Restart Sesh.".into();
        }
    }

    pub fn update_event(&mut self, id: u64, result: Response) {
        let Some((_, job)) = self.updates.job.filter(|(pending, _)| *pending == id) else {
            return;
        };
        self.updates.job = None;
        match (job, result) {
            (Job::Check { manual }, Response::Checked(Ok(check))) => {
                self.updates.checked = true;
                self.updates.supported = check.supported;
                self.updates.available = match (check.available, check.version, check.url) {
                    (true, Some(version), Some(url)) => Some(Release {
                        version,
                        url,
                        command: check.command,
                    }),
                    _ => None,
                };
                if manual && self.updates.available.is_none() {
                    self.message = self.updates.status();
                }
            }
            (Job::Check { manual: true }, Response::Checked(Err(error))) => {
                self.error = true;
                self.message = format!("Cannot check for updates: {error}");
            }
            (Job::Install, Response::Installed(Ok(()))) => {
                self.updates.restarting = true;
                self.updates.restart_due = self.clock + RESTART_GRACE;
                self.message = self.updates.status();
                self.flush_preferences();
            }
            (Job::Install, Response::Installed(Err(error))) => {
                self.error = true;
                self.message = format!("Cannot install the update: {error}");
            }
            _ => {}
        }
    }

    /// Runs scheduled checks and quits once a staged update is waiting for Sesh to exit.
    pub fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if self
            .updates
            .confirm_startup(self.preview, self.window.is_some())
        {
            updater_install::confirm_launch();
        }
        if self.updates.restarting {
            if !self.appearance_pending.is_empty() {
                self.appearance_due = Some(self.clock);
            }
            let settled = !self.busy()
                && self.account_refreshes.is_empty()
                && self.appearance_due.is_none()
                && self.preferences.is_empty();
            if settled || self.clock >= self.updates.restart_due {
                self.quit(tx);
                return true;
            }
            return false;
        }
        if self.window_focused && self.updates.can_check() && self.clock >= self.updates.due {
            self.check_for_updates(false);
            return self.updates.job.is_some();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn native_worker_reports_readiness_and_routes_install_failures_by_id() {
        let (events, replies) = mpsc::channel();
        let worker = start_worker(move |event| events.send(event).is_ok());
        let receive = || replies.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(receive(), Event::Ready));
        for id in [83, 7] {
            worker
                .send(Request {
                    id,
                    operation: Operation::Install("invalid-release".into()),
                })
                .unwrap();
        }
        for expected in [83, 7] {
            let Event::Complete(id, Response::Installed(Err(error))) = receive() else {
                panic!("expected an installation error from the native worker");
            };
            assert_eq!(id, expected);
            assert!(error.to_string().contains("MAJOR.MINOR.PATCH"));
        }
    }
}
