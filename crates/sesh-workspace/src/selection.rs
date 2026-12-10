use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const WORKSPACE_FILE: &str = "workspace.json";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Selection {
    use_wsl_workspace: bool,
}

pub async fn read(config_dir: &Path) -> Result<bool> {
    let bytes = match tokio::fs::read(config_dir.join(WORKSPACE_FILE)).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("Cannot read desktop workspace settings"),
    };
    let selection: Value =
        serde_json::from_slice(&bytes).context("Invalid desktop workspace settings")?;
    selection
        .get("useWslWorkspace")
        .and_then(Value::as_bool)
        .context("Invalid desktop workspace settings")
}

pub async fn save(config_dir: &Path, enabled: bool) -> Result<()> {
    let directory = config_dir.to_owned();
    let selection = Selection {
        use_wsl_workspace: enabled,
    };
    let temporary = tokio::task::spawn_blocking(move || -> Result<NamedTempFile> {
        fs::create_dir_all(&directory)?;
        let mut temporary = NamedTempFile::new_in(&directory)?;
        temporary.write_all(&serde_json::to_vec_pretty(&selection)?)?;
        Ok(temporary)
    })
    .await
    .context("Cannot stage desktop workspace settings")?
    .context("Cannot stage desktop workspace settings")?;

    // Commit without yielding so the caller can update the in-memory selection
    // before cancellation can leave it out of sync with the file.
    temporary
        .persist(config_dir.join(WORKSPACE_FILE))
        .context("Cannot save desktop workspace settings")?;
    Ok(())
}
