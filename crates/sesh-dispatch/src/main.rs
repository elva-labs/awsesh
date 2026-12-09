use anyhow::{Context, Result};
use serde_json::{Value, json};
use sesh_core::SnapshotPaths;
use sesh_dispatch::NativeService;
use std::{env, sync::Arc};
use tokio::{
    io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader, Stdout},
    sync::Mutex,
    task::JoinSet,
};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let paths = SnapshotPaths::from_environment().map_err(anyhow::Error::msg)?;
    let aws_dir = env::home_dir()
        .context("Cannot resolve the AWS directory without a home directory")?
        .join(".aws");
    let service = NativeService::new(paths, aws_dir);
    let mut lines = BufReader::new(io::stdin()).lines();
    let output = Arc::new(Mutex::new(io::stdout()));
    let mut revalidations = JoinSet::new();

    loop {
        let line = tokio::select! {
            result = revalidations.join_next(), if !revalidations.is_empty() => {
                if let Some(result) = result {
                    result??;
                }
                continue;
            }
            line = lines.next_line() => line?,
        };
        let Some(line) = line else { break };
        let request = match serde_json::from_str::<Value>(&line) {
            Ok(request) => request,
            Err(_) => {
                write_reply(&output, json!({ "error": "Invalid SDK request" })).await?;
                continue;
            }
        };
        let id = request["id"].as_u64().filter(|id| {
            request["operation"].as_str() == Some("revalidateAccounts")
                && (1..=MAX_SAFE_INTEGER).contains(id)
        });
        if let Some(id) = id {
            let service = service.clone();
            let output = output.clone();
            revalidations.spawn(async move { respond(&service, &output, request, Some(id)).await });
        } else {
            respond(&service, &output, request, None).await?;
        }
    }

    while let Some(result) = revalidations.join_next().await {
        result??;
    }
    Ok(())
}

async fn respond(
    service: &NativeService,
    output: &Mutex<Stdout>,
    request: Value,
    id: Option<u64>,
) -> Result<()> {
    let result = match request["operation"].as_str() {
        Some(operation) => {
            let empty = json!({});
            let args = request.get("args").unwrap_or(&empty);
            service.dispatch(operation, args).await
        }
        None => Err(anyhow::anyhow!("Invalid SDK request")),
    };
    let mut reply = match result {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": error.to_string() }),
    };
    if let Some(id) = id {
        reply["id"] = json!(id);
    }
    write_reply(output, reply).await
}

async fn write_reply(output: &Mutex<Stdout>, reply: Value) -> Result<()> {
    let mut line = serde_json::to_vec(&reply)?;
    line.push(b'\n');
    let mut output = output.lock().await;
    output.write_all(&line).await?;
    output.flush().await?;
    Ok(())
}
