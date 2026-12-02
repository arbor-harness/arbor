//! Running a vendor CLI as a child process: reading what it prints, writing what it reads, and
//! making sure it is gone when asked. Shared by every adapter.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// How long the CLI gets to exit on its own at each step of shutting down.
const EXIT_GRACE: Duration = Duration::from_millis(1500);

pub(crate) enum Io {
    Stdout(String),
    Stderr(String),
    StdoutClosed,
}

/// Forward a pipe line by line. Reading in its own task keeps the caller's `select!` free of
/// partially-read lines, and lossy decoding means stray bytes cannot end the session.
pub(crate) fn pump<R>(reader: R, tx: mpsc::UnboundedSender<Io>, is_stdout: bool)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    let line = line.trim_end_matches(['\n', '\r']).to_owned();
                    let message = if is_stdout {
                        Io::Stdout(line)
                    } else {
                        Io::Stderr(line)
                    };
                    if tx.send(message).is_err() {
                        return;
                    }
                }
            }
        }
        if is_stdout {
            let _ = tx.send(Io::StdoutClosed);
        }
    });
}

pub(crate) async fn write_line(
    stdin: &mut ChildStdin,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    stdin.write_all(format!("{value}\n").as_bytes()).await?;
    stdin.flush().await
}

/// Wait for the CLI to exit, escalating if it does not: first on its own (the caller has
/// already closed its stdin), then SIGTERM, then SIGKILL. Signals go to the whole process
/// group, so the commands the agent started go with it.
pub(crate) async fn terminate(child: &mut Child) -> Option<i32> {
    if let Ok(Ok(status)) = timeout(EXIT_GRACE, child.wait()).await {
        return status.code();
    }
    signal_group(child, false);
    if let Ok(Ok(status)) = timeout(EXIT_GRACE, child.wait()).await {
        return status.code();
    }
    signal_group(child, true);
    let _ = child.start_kill();
    child.wait().await.ok().and_then(|status| status.code())
}

#[cfg(unix)]
fn signal_group(child: &Child, force: bool) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;

    let signal = if force {
        Signal::SIGKILL
    } else {
        Signal::SIGTERM
    };
    // `id()` is `None` once the child has been reaped, so a recycled pid is never signalled.
    if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}

#[cfg(not(unix))]
fn signal_group(_child: &Child, _force: bool) {}
