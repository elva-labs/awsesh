use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, hash_map::Entry},
    pin::pin,
    process::Stdio,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

pub const STOPPED: &str = "WSL SDK helper stopped unexpectedly.";
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
const STDERR_LIMIT: usize = 2000;

type Reply = oneshot::Receiver<Result<Value>>;
type Requests = HashMap<u64, oneshot::Sender<Result<Value>>>;

struct Pending(Mutex<Option<Requests>>);

impl Pending {
    fn open() -> Self {
        Self(Mutex::new(Some(HashMap::new())))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Requests>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }
}

pub struct Helper {
    input: mpsc::UnboundedSender<Vec<u8>>,
    pending: Arc<Pending>,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

#[derive(Serialize)]
struct Request<'a> {
    operation: &'a str,
    args: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
}

impl Helper {
    pub fn spawn(mut command: Command) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start the WSL SDK helper")?;
        let stdin = child.stdin.take().context("Missing WSL SDK input")?;
        let stdout = child.stdout.take().context("Missing WSL SDK output")?;
        let stderr = child.stderr.take().context("Missing WSL SDK diagnostics")?;
        let (input, requests) = mpsc::unbounded_channel();
        let (shutdown, closing) = oneshot::channel();
        let pending = Arc::new(Pending::open());
        let task = tokio::spawn(supervise(
            child,
            stdin,
            stdout,
            stderr,
            requests,
            closing,
            pending.clone(),
        ));
        Ok(Self {
            input,
            pending,
            shutdown,
            task,
        })
    }

    pub fn running(&self) -> bool {
        self.pending.lock().is_some() && !self.input.is_closed()
    }

    pub fn send(&self, operation: &str, args: &Value, id: Option<u64>) -> Result<Reply> {
        let mut request = serde_json::to_vec(&Request {
            operation,
            args,
            id,
        })?;
        request.push(b'\n');
        let mut pending = self.pending.lock();
        let requests = pending.as_mut().context(STOPPED)?;
        let entry = match requests.entry(id.unwrap_or_default()) {
            Entry::Vacant(entry) => entry,
            Entry::Occupied(_) => bail!("WSL SDK request already in progress"),
        };
        let (reply, response) = oneshot::channel();
        self.input.send(request).ok().context(STOPPED)?;
        // Keep the ID reserved until the helper replies even if the caller cancels.
        entry.insert(reply);
        Ok(response)
    }

    pub async fn close(self) {
        let _ = self.shutdown.send(());
        let _ = self.task.await;
    }
}

async fn supervise(
    mut child: Child,
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: ChildStderr,
    requests: mpsc::UnboundedReceiver<Vec<u8>>,
    closing: oneshot::Receiver<()>,
    pending: Arc<Pending>,
) {
    let mut diagnostics = tokio::spawn(read_diagnostics(stderr));
    let failure = {
        let mut responses = pin!(read_responses(stdout, &pending));
        tokio::select! {
            biased;
            _ = closing => Ok(()),
            result = &mut responses => result,
            result = child.wait() => {
                match result {
                    // Replies already written to the pipe still belong to their callers.
                    Ok(_) => timeout(SHUTDOWN_GRACE, responses).await.unwrap_or(Ok(())),
                    Err(error) => Err(error).context("Cannot wait for the WSL SDK helper"),
                }
            }
            result = write_requests(&mut stdin, requests) => result,
        }
    };
    let waiting = pending.lock().take();
    drop(stdin);
    let detail = match timeout(SHUTDOWN_GRACE, async {
        child.wait().await?;
        Ok::<_, std::io::Error>((&mut diagnostics).await.unwrap_or_default())
    })
    .await
    {
        Ok(Ok(detail)) => detail,
        _ => {
            diagnostics.abort();
            let _ = child.start_kill();
            let _ = timeout(SHUTDOWN_GRACE, child.wait()).await;
            Vec::new()
        }
    };
    let detail = String::from_utf8_lossy(&detail);
    let message = match failure {
        Err(error) => format!("{STOPPED} {error}"),
        Ok(()) if !detail.trim().is_empty() => format!("{STOPPED} {}", detail.trim()),
        Ok(()) => STOPPED.to_owned(),
    };
    if let Some(waiting) = waiting {
        for reply in waiting.into_values() {
            let _ = reply.send(Err(anyhow!("{message}")));
        }
    }
}

async fn write_requests(
    stdin: &mut ChildStdin,
    mut requests: mpsc::UnboundedReceiver<Vec<u8>>,
) -> Result<()> {
    while let Some(request) = requests.recv().await {
        stdin
            .write_all(&request)
            .await
            .context("Cannot write the WSL SDK request")?;
        stdin
            .flush()
            .await
            .context("Cannot flush the WSL SDK request")?;
    }
    Ok(())
}

async fn read_responses(stdout: ChildStdout, pending: &Pending) -> Result<()> {
    let mut lines = BufReader::new(stdout).lines();
    while let Some(line) = lines
        .next_line()
        .await
        .context("Cannot read WSL SDK output")?
    {
        let response: Value = serde_json::from_str(&line).context("Invalid WSL SDK response")?;
        ensure!(response.is_object(), "Invalid WSL SDK response");
        let id = match response.get("id") {
            Some(id) => id.as_u64().context("Invalid WSL SDK response ID")?,
            None => 0,
        };
        let reply = pending
            .lock()
            .as_mut()
            .and_then(|requests| requests.remove(&id));
        if let Some(reply) = reply {
            let result = match response.get("error") {
                Some(Value::String(error)) => Err(anyhow!("{error}")),
                Some(error) => Err(anyhow!("{error}")),
                None => response
                    .get("result")
                    .cloned()
                    .context("Missing WSL SDK result"),
            };
            let _ = reply.send(result);
        }
    }
    Ok(())
}

async fn read_diagnostics(mut stderr: ChildStderr) -> Vec<u8> {
    let mut tail = Vec::new();
    let mut buffer = [0; 4096];
    while let Ok(count) = stderr.read(&mut buffer).await {
        if count == 0 {
            break;
        }
        tail.extend_from_slice(&buffer[..count]);
        tail.drain(..tail.len().saturating_sub(STDERR_LIMIT));
    }
    tail
}
