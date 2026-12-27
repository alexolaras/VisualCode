use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::process::{Child, ChildStderr, Command};
use tokio::time::timeout;

use crate::client::{Client, Limits, Settings, StartError};
use crate::workspace::Workspace;

/// How to run a language server.
#[derive(Clone, Debug)]
pub struct ServerSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Environment variables to set in addition to our own.
    pub env: Vec<(&'static str, OsString)>,
    pub settings: Settings,
}

/// A running language server. The process ends when this is dropped.
pub struct Server {
    client: Client,
    child: Child,
}

/// How long to wait for a process to do something it should do at once.
const GRACE: Duration = Duration::from_secs(2);

impl Server {
    pub async fn start(
        spec: &ServerSpec,
        workspace: Workspace,
        limits: Limits,
    ) -> Result<Server, StartError> {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            // Windows does not let anyone delete a folder that is some process's current one.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|source| StartError::Spawn {
            program: spec.program.display().to_string(),
            source,
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            unreachable!("all three streams are piped")
        };
        let errors = tokio::spawn(last_words(stderr));

        match Client::connect(stdout, stdin, workspace, spec.settings.clone(), limits).await {
            Ok(client) => Ok(Server { client, child }),
            Err(StartError::Initialize { failure, .. }) => {
                // The reason is usually on stderr, for example a missing toolchain component.
                let _ = child.start_kill();
                let stderr =
                    timeout(GRACE, errors).await.ok().and_then(Result::ok).unwrap_or_default();
                Err(StartError::Initialize { failure, stderr })
            }
            Err(error) => Err(error),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// `None` once the process has ended.
    pub fn process_id(&self) -> Option<u32> {
        self.child.id()
    }

    /// Asks the server to exit, and ends it if it does not. Its clients know that afterwards.
    pub async fn stop(mut self) {
        let _ = timeout(GRACE, self.client.shut_down()).await;
        if timeout(GRACE, self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
        self.client.disconnect();
    }
}

/// Reads stderr until it closes and returns the end of it. Something has to
/// read it, or the server would block once the pipe is full.
async fn last_words(mut stderr: ChildStderr) -> String {
    const KEEP: usize = 4096;
    let mut tail = Vec::new();
    let mut chunk = [0; 1024];
    while let Ok(count @ 1..) = stderr.read(&mut chunk).await {
        tail.extend_from_slice(&chunk[..count]);
        tail.drain(..tail.len().saturating_sub(KEEP));
    }
    let tail = String::from_utf8_lossy(&tail).trim().to_owned();
    if !tail.is_empty() {
        tracing::debug!(tail, "language server stderr");
    }
    tail
}
