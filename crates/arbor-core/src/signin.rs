//! Signing in to a vendor's CLI on the person's behalf.
//!
//! Each CLI has its own sign-in, which opens the person's browser and waits until they are
//! done there. This runs it for them, so that nobody has to find a terminal: it passes on the
//! address of the sign-in page in case the browser did not open, hands the CLI a code if the
//! page gives the person one to carry back, and says how it ended. The credentials are the
//! CLI's business from start to finish; nothing here sees them.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::agent::SignInCommand;

/// Nobody takes this long over a sign-in page; a CLI still waiting has been forgotten.
const LONGEST: Duration = Duration::from_secs(15 * 60);
/// How much of what the CLI last said is kept, to explain a failure with.
const KEPT: usize = 4000;

/// What a sign-in under way has to report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Progress {
    /// The page to sign in on.
    Url(String),
    /// It is over: signed in, or why not.
    Finished(Result<(), String>),
}

/// A sign-in under way. Dropping it calls the sign-in off.
#[derive(Debug)]
pub(crate) struct Running {
    codes: mpsc::UnboundedSender<String>,
    task: JoinHandle<()>,
    pub accepts_code: bool,
}

impl Running {
    /// Hand the CLI the code the sign-in page showed.
    pub fn code(&self, code: &str) {
        let _ = self.codes.send(code.trim().to_owned());
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The CLI goes with the task that holds it.
        self.task.abort();
    }
}

/// Start the CLI's sign-in. `report` is told how it goes, from another task. Must be called
/// from within a Tokio runtime.
pub(crate) fn start(
    sign_in: SignInCommand,
    report: impl Fn(Progress) + Send + 'static,
) -> Result<Running, String> {
    let SignInCommand {
        mut command,
        accepts_code,
    } = sign_in;
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Signing in could not be started: {error}."))?;
    let (codes, inbox) = mpsc::unbounded_channel();
    let task = tokio::spawn(run(child, inbox, report));
    Ok(Running {
        codes,
        task,
        accepts_code,
    })
}

async fn run(
    mut child: Child,
    mut codes: mpsc::UnboundedReceiver<String>,
    report: impl Fn(Progress) + Send + 'static,
) {
    let mut stdin = child.stdin.take();
    let (said_tx, mut said_rx) = mpsc::unbounded_channel();
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(forward(stdout, said_tx.clone()));
    }
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(forward(stderr, said_tx.clone()));
    }
    drop(said_tx);

    let mut said = String::new();
    let (mut told, mut talking, mut listening) = (false, true, true);
    let deadline = tokio::time::sleep(LONGEST);
    tokio::pin!(deadline);
    let outcome = loop {
        tokio::select! {
            piece = said_rx.recv(), if talking => match piece {
                Some(piece) => {
                    said.push_str(&piece);
                    if !told && let Some(url) = url_in(&said) {
                        told = true;
                        report(Progress::Url(url));
                    }
                    if said.len() > 2 * KEPT {
                        let from = said.len() - KEPT;
                        let from = (from..said.len())
                            .find(|at| said.is_char_boundary(*at))
                            .unwrap_or(said.len());
                        said.drain(..from);
                    }
                }
                None => talking = false,
            },
            code = codes.recv(), if listening => match (code, &mut stdin) {
                (Some(code), Some(stdin)) => {
                    let _ = stdin.write_all(format!("{code}\n").as_bytes()).await;
                    let _ = stdin.flush().await;
                }
                (Some(_), None) => {}
                (None, _) => listening = false,
            },
            status = child.wait() => {
                // Its last words may not have been read yet: it can be seen to have gone
                // before they are. With it gone they are all there is to come, so they are
                // waited for, though not for long, should something of its own be holding
                // its output open.
                if talking {
                    let rest = async {
                        while let Some(piece) = said_rx.recv().await {
                            said.push_str(&piece);
                        }
                    };
                    let _ = tokio::time::timeout(Duration::from_secs(2), rest).await;
                }
                break match status {
                    Ok(status) if status.success() => Ok(()),
                    Ok(_) => Err(match last_line(&said) {
                        Some(line) => format!("Signing in did not work: {line}"),
                        None => "Signing in did not work.".to_owned(),
                    }),
                    Err(error) => Err(format!("Signing in did not work: {error}.")),
                };
            }
            () = &mut deadline => {
                let _ = child.start_kill();
                break Err("Signing in was given up on after a quarter of an hour. Try again when you are ready.".to_owned());
            }
        }
    };
    report(Progress::Finished(outcome));
}

/// Pass on whatever arrives on a pipe, as it arrives: a prompt has no line ending to wait for.
async fn forward(mut pipe: impl AsyncRead + Unpin, to: mpsc::UnboundedSender<String>) {
    let mut buffer = [0u8; 2048];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => {
                if to
                    .send(String::from_utf8_lossy(&buffer[..read]).into_owned())
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

/// The first sign-in page in `text` whose address has been said in full, which is to say that
/// something follows it. Sign-in pages are always `https`; a plain `http` address is the CLI
/// talking about the port it listens on for the browser's return.
fn url_in(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let rest = &text[start..];
    let end = rest.find(char::is_whitespace)?;
    Some(rest[..end].to_owned())
}

/// The last thing the CLI said that is not a web address or a prompt for input.
fn last_line(said: &str) -> Option<String> {
    said.lines()
        // A prompt has no line ending, so what the CLI says next lands on the prompt's line.
        .map(|line| line.rsplit("> ").next().unwrap_or(line).trim())
        .rev()
        .find(|line| !line.is_empty() && !line.contains("://") && !line.ends_with('>'))
        .map(|line| {
            let line: String = line.chars().take(300).collect();
            if line.ends_with(['.', '!', '?']) {
                line
            } else {
                format!("{line}.")
            }
        })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::process::Command;

    /// A sign-in that prints where to go and then waits for `code`.
    fn pretend(script: &str) -> SignInCommand {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        SignInCommand {
            command,
            accepts_code: true,
        }
    }

    fn started(script: &str) -> (Running, mpsc::UnboundedReceiver<Progress>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let running = start(pretend(script), move |progress| {
            let _ = tx.send(progress);
        })
        .unwrap();
        (running, rx)
    }

    async fn next(progress: &mut mpsc::UnboundedReceiver<Progress>) -> Progress {
        tokio::time::timeout(Duration::from_secs(10), progress.recv())
            .await
            .expect("the sign-in went quiet")
            .expect("the sign-in ended without saying how")
    }

    const ASKS: &str = r#"echo "Opening browser to sign in…"
echo "If the browser didn't open, visit: https://example.test/authorize?code=true&state=abc"
printf 'Paste code here if prompted > '
read code
[ "$code" = "right" ] && exit 0
echo "That code was not accepted" >&2
exit 1"#;

    #[tokio::test]
    async fn the_page_is_passed_on_and_a_code_finishes_it() {
        let (running, mut progress) = started(ASKS);
        assert_eq!(
            next(&mut progress).await,
            Progress::Url("https://example.test/authorize?code=true&state=abc".into())
        );
        running.code("  right ");
        assert_eq!(next(&mut progress).await, Progress::Finished(Ok(())));
    }

    #[tokio::test]
    async fn a_sign_in_that_fails_says_what_the_cli_said() {
        let (running, mut progress) = started(ASKS);
        next(&mut progress).await;
        running.code("wrong");
        assert_eq!(
            next(&mut progress).await,
            Progress::Finished(Err(
                "Signing in did not work: That code was not accepted.".into()
            ))
        );
    }

    #[tokio::test]
    async fn one_that_finishes_by_itself_needs_no_code() {
        // As when the browser comes back to the CLI on its own.
        let (_running, mut progress) = started("echo 'Visit https://example.test/x '; sleep 0.2");
        assert_eq!(
            next(&mut progress).await,
            Progress::Url("https://example.test/x".into())
        );
        assert_eq!(next(&mut progress).await, Progress::Finished(Ok(())));
    }

    #[tokio::test]
    async fn calling_it_off_stops_the_cli() {
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let (running, mut progress) = started(&format!(
            "echo $$ > {}; echo 'https://example.test/x '; exec sleep 300",
            pid.display()
        ));
        next(&mut progress).await;
        let pid = std::fs::read_to_string(&pid).unwrap();
        drop(running);
        // Nothing more is reported, and the process is gone.
        assert!(
            tokio::time::timeout(Duration::from_secs(10), progress.recv())
                .await
                .expect("the sign-in was not stopped")
                .is_none()
        );
        for _ in 0..100 {
            let alive = std::process::Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            if !alive {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the CLI was left running");
    }

    #[test]
    fn an_address_counts_only_once_it_is_whole() {
        assert_eq!(url_in("visit: https://example.test/a?b=c"), None);
        assert_eq!(
            url_in("visit: https://example.test/a?b=c\nPaste code > ").as_deref(),
            Some("https://example.test/a?b=c")
        );
        assert_eq!(url_in("nothing here\n"), None);
        // As Codex says it: the port it listens on first, then the page.
        assert_eq!(
            url_in("Starting local login server on http://localhost:1455.\nnavigate to:\n\nhttps://auth.example.test/authorize?x=1\n\n").as_deref(),
            Some("https://auth.example.test/authorize?x=1")
        );
    }
}
