use crate::{Request, Sesh, Tx};
use serde::Deserialize;
use serde_json::{Value, json};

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

#[derive(Clone, Deserialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// The package-manager command that updates this installation, when Sesh must not.
    pub command: Option<String>,
}

#[derive(Deserialize)]
struct Check {
    supported: bool,
    available: bool,
    version: Option<String>,
    url: Option<String>,
    #[serde(default)]
    command: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Check { manual: bool },
    Install,
}

pub struct Updates {
    job: Option<(u64, Job)>,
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
            job: None,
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
    pub fn checking(&self) -> bool {
        matches!(self.job, Some((_, Job::Check { .. })))
    }

    pub fn installing(&self) -> bool {
        matches!(self.job, Some((_, Job::Install))) || self.restarting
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
        } else if self.checking() {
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
    /// Sends a request the helper runs concurrently; its reply arrives as a background event.
    fn send_update_request(&mut self, operation: &'static str, args: Value, job: Job) -> bool {
        let id = self.next_id();
        let sent = self.sender.as_ref().is_some_and(|sender| {
            sender
                .send(Request {
                    id,
                    operation,
                    args,
                    form: None,
                })
                .is_ok()
        });
        if sent {
            self.updates.job = Some((id, job));
        }
        sent
    }

    pub fn check_for_updates(&mut self, manual: bool) {
        if self.preview || self.updates.job.is_some() || self.updates.restarting {
            return;
        }
        self.updates.due = self.clock + CHECK_INTERVAL;
        if manual {
            self.error = false;
            self.message.clear();
        }
        if !self.send_update_request(
            "checkUpdate",
            json!({"version": VERSION}),
            Job::Check { manual },
        ) && manual
        {
            self.error = true;
            self.message = "SDK worker stopped. Restart Sesh.".into();
        }
    }

    pub fn install_update(&mut self, tx: &mut Tx) {
        let Some(release) = self.updates.available.clone() else {
            return;
        };
        if self.preview || self.updates.job.is_some() || self.updates.restarting {
            return;
        }
        self.error = false;
        if let Some(command) = release.command {
            self.message =
                format!("Copied \u{201c}{command}\u{201d}. Run it in a terminal to update Sesh.");
            tx.copy(command);
            return;
        }
        self.message.clear();
        let args = json!({"version": release.version, "pid": std::process::id()});
        if !self.send_update_request("installUpdate", args, Job::Install) {
            self.error = true;
            self.message = "SDK worker stopped. Restart Sesh.".into();
        }
    }

    /// Applies a helper reply that belongs to an update job. Returns false for other replies.
    pub fn update_event(&mut self, id: u64, result: &anyhow::Result<Value>) -> bool {
        let Some((_, job)) = self.updates.job.filter(|(pending, _)| *pending == id) else {
            return false;
        };
        self.updates.job = None;
        match (job, result) {
            (Job::Check { manual }, Ok(value)) => {
                match serde_json::from_value::<Check>(value.clone()) {
                    Ok(check) => {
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
                    Err(error) if manual => {
                        self.error = true;
                        self.message = format!("Invalid update information: {error}");
                    }
                    Err(_) => {}
                }
            }
            (Job::Check { manual: true }, Err(error)) => {
                self.error = true;
                self.message = format!("Cannot check for updates: {error}");
            }
            (Job::Check { manual: false }, Err(_)) => {}
            (Job::Install, Ok(_)) => {
                self.updates.restarting = true;
                self.updates.restart_due = self.clock + RESTART_GRACE;
                self.message = self.updates.status();
                self.flush_preferences();
            }
            (Job::Install, Err(error)) => {
                self.error = true;
                self.message = format!("Cannot install the update: {error}");
            }
        }
        true
    }

    pub fn update_disconnected(&mut self) {
        if self
            .updates
            .job
            .take()
            .is_some_and(|(_, job)| job != Job::Check { manual: false })
        {
            self.error = true;
            self.message = "The SDK helper stopped unexpectedly. Restart Sesh.".into();
        }
    }

    /// Runs scheduled checks and quits once a staged update is waiting for Sesh to exit.
    pub fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if self.updates.restarting {
            if !self.appearance_pending.is_empty() {
                self.appearance_due = Some(self.clock);
            }
            let settled =
                !self.busy() && self.appearance_due.is_none() && self.preferences.is_empty();
            if settled || self.clock >= self.updates.restart_due {
                self.quit(tx);
            }
            return false;
        }
        if !self.preview && self.updates.job.is_none() && self.clock >= self.updates.due {
            self.check_for_updates(false);
            return true;
        }
        false
    }
}
