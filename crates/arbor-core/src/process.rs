//! Running a vendor CLI as a child process: reading what it prints, writing what it reads, and
//! making sure it is gone when asked. Shared by every adapter.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// How long the CLI gets to exit on its own at each step of shutting down.
const EXIT_GRACE: Duration = Duration::from_millis(1500);

/// How many of a CLI's last error lines are kept, to show if it dies.
pub(crate) const STDERR_KEPT: usize = 6;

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

/// Stop an agent left running by an earlier run of the application that died before it could
/// stop it: `pid`, which was started from the executable called `binary` at the head of a
/// process group of its own. Checked against what is running now, so that a number since
/// given to some other process is left alone. Returns whether anything was stopped.
#[cfg(unix)]
pub(crate) fn stop_leftover(pid: u32, binary: &str) -> bool {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;

    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let looks_like_it = || {
        let seen = std::process::Command::new("ps")
            .args(["-o", "pgid=,command=", "-p", &pid.to_string()])
            .output();
        let Ok(seen) = seen else {
            return false;
        };
        let line = String::from_utf8_lossy(&seen.stdout);
        let mut words = line.split_whitespace();
        // Still the head of its own group, and still running that executable.
        words.next() == Some(pid.to_string().as_str())
            && words.next().is_some_and(|command| {
                std::path::Path::new(command)
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy() == binary)
            })
    };
    if binary.is_empty() || !looks_like_it() {
        return false;
    }
    let group = Pid::from_raw(raw);
    let _ = killpg(group, Signal::SIGTERM);
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(100));
        if !looks_like_it() {
            return true;
        }
    }
    let _ = killpg(group, Signal::SIGKILL);
    true
}

#[cfg(not(unix))]
pub(crate) fn stop_leftover(_pid: u32, _binary: &str) -> bool {
    false
}

/// Keep `line` among the last few things the CLI said on stderr, without its colour codes.
pub(crate) fn remember(kept: &mut VecDeque<String>, line: &str) {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence runs to its first letter.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    let plain = plain.trim();
    if plain.is_empty() {
        return;
    }
    if kept.len() == STDERR_KEPT {
        kept.pop_front();
    }
    kept.push_back(plain.to_owned());
}
