//! Process and in-memory transport for ACP stdio.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, mpsc};

use crate::AcpConfig;
use crate::error::AcpError;
use crate::framing::LineReader;

const STDERR_LINE_LIMIT: usize = 4096;
const STDERR_LOG_CHARS: usize = 1024;
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// An event about the transport process exiting.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProcessExit {
    /// Exit code when the process returned one.
    pub code: Option<i32>,
}

/// Control channel for a spawned agent process.
pub(crate) struct TransportControl {
    /// Notifies the watcher to kill the process tree.
    pub(crate) shutdown: Arc<Notify>,
    /// Process exit notification, consumed at connection setup.
    pub(crate) exit_rx: mpsc::Receiver<ProcessExit>,
}

/// Read/write halves of an ACP connection, with optional process control.
pub struct AcpTransport {
    reader: Box<dyn AsyncRead + Unpin + Send>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    control: Option<TransportControl>,
}

impl AcpTransport {
    /// Builds a transport over arbitrary async read/write halves (used by tests and embedding).
    pub fn from_split_io<R, W>(reader: R, writer: W) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            control: None,
        }
    }

    /// Spawns the fixed `opencode acp` command in the configured workspace.
    pub(crate) async fn spawn_opencode(config: &AcpConfig) -> Result<Self, AcpError> {
        let program = resolve_opencode_program(config)?;
        let mut command = Command::new(&program);
        command.arg("acp");
        command.current_dir(&config.workspace);
        command.env_clear();
        for (key, value) in sanitized_env() {
            command.env(key, value);
        }
        command.stdin(std::process::Stdio::piped());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        command.kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AcpError::AgentNotInstalled(program.display().to_string())
            } else {
                AcpError::Spawn(error.to_string())
            }
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpError::Spawn("agent stdin is unavailable".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AcpError::Spawn("agent stdout is unavailable".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AcpError::Spawn("agent stderr is unavailable".to_owned()))?;
        tokio::spawn(log_stderr(stderr));

        let shutdown = Arc::new(Notify::new());
        let (exit_tx, exit_rx) = mpsc::channel(4);
        let watcher_shutdown = Arc::clone(&shutdown);
        tokio::spawn(watch_process(child, watcher_shutdown, exit_tx));

        Ok(Self {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            control: Some(TransportControl { shutdown, exit_rx }),
        })
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        Box<dyn AsyncRead + Unpin + Send>,
        Box<dyn AsyncWrite + Unpin + Send>,
        Option<TransportControl>,
    ) {
        (self.reader, self.writer, self.control)
    }
}

async fn watch_process(
    mut child: Child,
    shutdown: Arc<Notify>,
    exit_tx: mpsc::Sender<ProcessExit>,
) {
    let pid = child.id();
    let mut poll = tokio::time::interval(PROCESS_POLL_INTERVAL);
    loop {
        tokio::select! {
            () = shutdown.notified() => {
                terminate_child(&mut child, pid).await;
                let code = match child.wait().await {
                    Ok(status) => status.code(),
                    Err(_) => None,
                };
                let _ = exit_tx.send(ProcessExit { code }).await;
                break;
            }
            _ = poll.tick() => {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let _ = exit_tx.send(ProcessExit { code: status.code() }).await;
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let _ = exit_tx.send(ProcessExit { code: None }).await;
                        break;
                    }
                }
            }
        }
    }
}

async fn terminate_child(child: &mut Child, pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid
        && let Ok(raw) = i32::try_from(pid)
        && let Some(group) = rustix::process::Pid::from_raw(raw)
        && let Err(error) =
            rustix::process::kill_process_group(group, rustix::process::Signal::KILL)
    {
        tracing::debug!(
            target: "open_pencil_acp.process",
            "process group kill failed: {error}"
        );
    }
    #[cfg(not(unix))]
    let _ = pid;
    if let Err(error) = child.start_kill() {
        tracing::debug!(target: "open_pencil_acp.process", "child kill failed: {error}");
    }
}

async fn log_stderr(stderr: tokio::process::ChildStderr) {
    let mut lines = LineReader::new(stderr, STDERR_LINE_LIMIT);
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let bounded: String = line
                    .chars()
                    .take(STDERR_LOG_CHARS)
                    .map(|ch| {
                        if ch.is_control() && ch != '\t' {
                            ' '
                        } else {
                            ch
                        }
                    })
                    .collect();
                tracing::warn!(target: "open_pencil_acp.stderr", "{bounded}");
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

fn resolve_opencode_program(config: &AcpConfig) -> Result<PathBuf, AcpError> {
    if let Some(path) = &config.program {
        if !path.is_absolute() {
            return Err(AcpError::InvalidConfig(
                "agent program path must be absolute".to_owned(),
            ));
        }
        validate_program_name(path)?;
        if !path.is_file() {
            return Err(AcpError::AgentNotInstalled(path.display().to_string()));
        }
        return Ok(path.clone());
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return Err(AcpError::AgentNotInstalled("opencode".to_owned()));
    };
    for dir in std::env::split_paths(&path_var) {
        let dir = if dir.is_absolute() {
            dir
        } else {
            match std::env::current_dir() {
                Ok(cwd) => cwd.join(dir),
                Err(_) => continue,
            }
        };
        for name in candidate_names() {
            let candidate = dir.join(name);
            if candidate.is_file() && validate_program_name(&candidate).is_ok() {
                return Ok(candidate);
            }
        }
    }
    Err(AcpError::AgentNotInstalled("opencode".to_owned()))
}

fn candidate_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["opencode.exe", "opencode"]
    } else {
        &["opencode"]
    }
}

fn validate_program_name(path: &Path) -> Result<(), AcpError> {
    #[cfg(test)]
    {
        let _ = path;
        Ok(())
    }
    #[cfg(not(test))]
    {
        let name = path.file_name().and_then(|name| name.to_str());
        if matches!(name, Some("opencode" | "opencode.exe")) {
            Ok(())
        } else {
            Err(AcpError::InvalidConfig(
                "only the `opencode` executable is allowed".to_owned(),
            ))
        }
    }
}

fn sanitized_env() -> Vec<(OsString, OsString)> {
    const ALLOWED: &[&str] = &[
        "HOME",
        "USER",
        "LOGNAME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "SYSTEMROOT",
        "WINDIR",
        "PATHEXT",
        "COMSPEC",
        "PATH",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TZ",
        "TERM",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ];
    ALLOWED
        .iter()
        .filter_map(|key| std::env::var_os(key).map(|value| (OsString::from(key), value)))
        .collect()
}

/// Writes outgoing JSON lines to the agent.
pub(crate) async fn writer_task(
    mut writer: Box<dyn AsyncWrite + Unpin + Send>,
    mut rx: mpsc::Receiver<String>,
    error_tx: mpsc::Sender<String>,
) {
    while let Some(line) = rx.recv().await {
        let write = async {
            writer.write_all(line.as_bytes()).await?;
            writer.write_all(b"\n").await?;
            writer.flush().await
        };
        if let Err(error) = write.await {
            let _ = error_tx.send(error.to_string()).await;
            return;
        }
    }
    let _ = writer.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn spawns_and_kills_process_group() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-opencode");
        std::fs::write(&script, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let config = AcpConfig::new(dir.path()).with_program(&script);
        let transport = AcpTransport::spawn_opencode(&config).await.unwrap();
        let (_, _, control) = transport.into_parts();
        let mut control = control.expect("process transport has control");
        control.shutdown.notify_one();
        let exit = tokio::time::timeout(Duration::from_secs(3), control.exit_rx.recv())
            .await
            .unwrap();
        assert!(exit.is_some());
    }

    #[test]
    fn environment_allowlist_excludes_provider_keys() {
        const ALLOWED: &[&str] = &["HOME", "PATH", "TMPDIR", "LANG"];
        let env = sanitized_env();
        for (key, _) in env {
            assert!(
                ALLOWED.contains(&key.to_str().unwrap_or_default())
                    || !key.to_string_lossy().contains("API_KEY")
            );
            assert!(!key.to_string_lossy().contains("API_KEY"));
            assert!(!key.to_string_lossy().contains("SECRET"));
        }
    }
}
