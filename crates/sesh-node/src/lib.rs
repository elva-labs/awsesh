mod credentials;
mod profiles;
mod sso;
mod storage;
mod workflow;

use napi::bindgen_prelude::{AsyncTask, Env};
use napi::{Error, Result, Task};
use napi_derive::napi;
use sesh_core::SnapshotPaths;

pub struct SnapshotTask {
    paths: SnapshotPaths,
    sort_session_entries: bool,
}

impl Task for SnapshotTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let snapshot = if self.sort_session_entries {
            self.paths.desktop_startup_sorted_entries()
        } else {
            self.paths.desktop_startup()
        }
        .map_err(Error::from_reason)?;
        serde_json::to_string(&snapshot).map_err(|error| Error::from_reason(error.to_string()))
    }

    fn resolve(&mut self, _: Env, snapshot: Self::Output) -> Result<Self::JsValue> {
        Ok(snapshot)
    }
}

#[napi]
pub fn snapshot_json(
    config_dir: String,
    data_dir: String,
    sort_session_entries: bool,
) -> AsyncTask<SnapshotTask> {
    AsyncTask::new(SnapshotTask {
        paths: SnapshotPaths {
            config_dir: config_dir.into(),
            data_dir: data_dir.into(),
        },
        sort_session_entries,
    })
}
