//! Desktop WSL workspace selection and transport to the Linux SDK helper.

mod helper;
mod selection;

use anyhow::{Context, Result, ensure};
use helper::Helper;
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{process::Command, sync::Mutex, time::timeout};

const AVAILABILITY_TIMEOUT: Duration = Duration::from_secs(10);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

/// Desktop workspace settings and a lazily opened WSL helper. Clones share both.
#[derive(Clone)]
pub struct Workspace {
    config_dir: PathBuf,
    helper_path: PathBuf,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    selection: Option<bool>,
    helper: Option<Helper>,
}

impl Workspace {
    pub fn new(config_dir: PathBuf, helper_path: PathBuf) -> Self {
        Self {
            config_dir,
            helper_path,
            state: Arc::default(),
        }
    }

    /// Read the desktop selection. WSL workspaces are disabled on other platforms.
    pub async fn enabled(&self) -> Result<bool> {
        if !cfg!(windows) {
            return Ok(false);
        }
        let mut state = self.state.lock().await;
        if let Some(enabled) = state.selection {
            return Ok(enabled);
        }
        let enabled = selection::read(&self.config_dir).await?;
        state.selection = Some(enabled);
        Ok(enabled)
    }

    /// Check whether Windows can list at least one installed WSL distribution.
    pub async fn is_available(&self) -> bool {
        if !cfg!(windows) {
            return false;
        }
        let result = timeout(
            AVAILABILITY_TIMEOUT,
            wsl_command()
                .args(["--list", "--quiet"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output(),
        )
        .await;
        matches!(
            result,
            Ok(Ok(output))
                if output.status.success()
                    && !String::from_utf8_lossy(&output.stdout)
                        .replace('\0', "")
                        .trim()
                        .is_empty()
        )
    }

    /// Select WSL after validating a startup snapshot, which is returned to the caller.
    pub async fn enable(&self) -> Result<Value> {
        let mut state = self.state.lock().await;
        let (helper, snapshot) = self.start().await?;
        if let Err(error) = selection::save(&self.config_dir, true).await {
            helper.close().await;
            return Err(error);
        }
        state.selection = Some(true);
        if let Some(previous) = state.helper.replace(helper) {
            previous.close().await;
        }
        Ok(snapshot)
    }

    /// Persist the native workspace selection and stop the WSL helper.
    pub async fn disable(&self) -> Result<()> {
        let mut state = self.state.lock().await;
        selection::save(&self.config_dir, false).await?;
        state.selection = Some(false);
        if let Some(helper) = state.helper.take() {
            helper.close().await;
        }
        Ok(())
    }

    /// Send a single request to WSL. The caller chooses whether to route it here.
    ///
    /// A request with an ID needs an already-running helper. A foreground request
    /// can open a helper, but a failed request is never replayed.
    pub async fn request(&self, operation: &str, args: Value, id: Option<u64>) -> Result<Value> {
        ensure!(args.is_object(), "Invalid SDK arguments");
        let response = {
            let mut state = self.state.lock().await;
            if id.is_none() && !state.helper.as_ref().is_some_and(Helper::running) {
                if let Some(previous) = state.helper.take() {
                    previous.close().await;
                }
                state.helper = Some(self.start().await?.0);
            }
            state
                .helper
                .as_ref()
                .context(helper::STOPPED)?
                .send(operation, &args, id)?
        };
        response.await.context(helper::STOPPED)?
    }

    /// Stop the helper without changing the saved selection.
    pub async fn close(&self) {
        let mut state = self.state.lock().await;
        if let Some(helper) = state.helper.take() {
            helper.close().await;
        }
    }

    async fn start(&self) -> Result<(Helper, Value)> {
        ensure!(
            cfg!(windows),
            "WSL workspaces are only available on Windows"
        );
        ensure!(
            tokio::fs::metadata(&self.helper_path)
                .await
                .is_ok_and(|metadata| metadata.is_file()),
            "The bundled Linux SDK helper is missing. Rebuild or reinstall Sesh."
        );
        let mut command = wsl_command();
        command
            .args([
                "--exec",
                "sh",
                "-lc",
                r#"exec "$(wslpath -u "$1")""#,
                "sesh-sdk",
            ])
            .arg(&self.helper_path);
        let helper = Helper::spawn(command)?;
        let snapshot = async {
            let response = helper.send("snapshot", &json!({}), None)?;
            let result = timeout(STARTUP_TIMEOUT, response)
                .await
                .context("WSL SDK helper did not respond. Check your default WSL distribution.")?
                .context(helper::STOPPED)??;
            ensure!(
                result.get("sessions").is_some_and(Value::is_array),
                "Invalid WSL workspace snapshot"
            );
            Ok(result)
        }
        .await;
        match snapshot {
            Ok(snapshot) => Ok((helper, snapshot)),
            Err(error) => {
                helper.close().await;
                Err(error)
            }
        }
    }
}

fn wsl_command() -> Command {
    let mut command = Command::new("wsl");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command.kill_on_drop(true);
    command
}
