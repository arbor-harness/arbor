//! Adapter for the Claude Code CLI.
//!
//! Runs `claude` in its headless mode, where it speaks newline-delimited JSON on stdin and
//! stdout, and uses whatever login that CLI already has. That is how a Claude subscription is
//! used here: this crate never touches credentials itself.

mod decode;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, Provider, ProviderInfo,
    ProviderStatus, Role, SpawnError,
};
use crate::event::{AgentEvent, NoticeLevel};
use crate::process::{Io, pump, terminate, write_line};
use decode::{Decoder, Output};

#[derive(Debug, Clone)]
pub struct ClaudeCode {
    /// The `claude` executable: a name looked up on `PATH`, or a path.
    pub binary: PathBuf,
    /// Hide `ANTHROPIC_API_KEY` from the CLI so it uses its subscription login. With the key
    /// visible, headless Claude Code bills that API account instead, without asking.
    pub subscription_only: bool,
    /// Directory to copy each agent's raw output into, for debugging the protocol.
    pub wire_log_dir: Option<PathBuf>,
    /// Environment variables for the CLI, on top of this process's own. A desktop app started
    /// from the Dock needs this to hand over the `PATH` a terminal would have had.
    pub env: Vec<(String, String)>,
}

impl Default for ClaudeCode {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("claude"),
            subscription_only: true,
            wire_log_dir: None,
            env: Vec::new(),
        }
    }
}

impl ClaudeCode {
    fn command(&self, spec: &AgentSpec) -> Command {
        let mut command = Command::new(&self.binary);
        command.args([
            "--print",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Claude's own sub-agents report what they do, tagged with the call that spawned them.
            "--forward-subagent-text",
            // Permission prompts arrive as control requests on stdout instead of being denied.
            "--permission-prompt-tool",
            "stdio",
        ]);
        if let Some(model) = &spec.model {
            command.args(["--model", model]);
        }
        match spec.permission_mode {
            PermissionMode::Default => {}
            PermissionMode::AcceptEdits => {
                command.args(["--permission-mode", "acceptEdits"]);
            }
            PermissionMode::Plan => {
                command.args(["--permission-mode", "plan"]);
            }
            PermissionMode::Bypass => {
                command.args(["--permission-mode", "bypassPermissions"]);
            }
        }
        if let Some(brief) = architect_brief(&spec.team, spec.instructions.as_deref()) {
            command.args(["--append-system-prompt", &brief]);
        }
        if let Some(session) = &spec.resume {
            command.args(["--resume", session]);
            if spec.fork {
                command.arg("--fork-session");
            }
        }
        if spec.ephemeral {
            command.arg("--no-session-persistence");
        }
        if !spec.tool_servers.is_empty() {
            // The token goes in through the environment and is referred to by name here:
            // command lines are visible to every user of the machine, environments are not.
            let mut servers = serde_json::Map::new();
            for (at, server) in spec.tool_servers.iter().enumerate() {
                let variable = format!("ARBOR_TOOL_TOKEN_{at}");
                servers.insert(
                    server.name.clone(),
                    serde_json::json!({
                        "type": "http",
                        "url": server.url,
                        "headers": { "Authorization": format!("Bearer ${{{variable}}}") },
                    }),
                );
                command.env(variable, &server.token);
                // Every tool of a server the application itself provides is pre-approved.
                command.args(["--allowedTools", &format!("mcp__{}", server.name)]);
            }
            let config = serde_json::json!({ "mcpServers": servers });
            command.args(["--mcp-config", &config.to_string()]);
            // Claude Code gives a tool call 60 seconds unless told otherwise.
            let longest = spec
                .tool_servers
                .iter()
                .map(|server| server.call_timeout_secs)
                .max()
                .unwrap_or(0);
            if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
                command.env("MCP_TOOL_TIMEOUT", ((longest + 30) * 1000).to_string());
            }
        }
        if !spec.team.is_empty() {
            // Claude Code's custom sub-agents: the agent delegates to these by name.
            let agents: serde_json::Map<String, serde_json::Value> = spec
                .team
                .iter()
                .map(|role| {
                    let mut agent = serde_json::json!({
                        "description": role.description,
                        "prompt": role.instructions,
                    });
                    if let Some(model) = &role.model {
                        agent["model"] = model.clone().into();
                    }
                    (role.name.clone(), agent)
                })
                .collect();
            command.args(["--agents", &serde_json::Value::Object(agents).to_string()]);
        }
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        // After `env`, so that nothing set there can bring the key back.
        if self.subscription_only {
            command.env_remove("ANTHROPIC_API_KEY");
        }
        command
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Its own process group, so stopping the agent also stops the commands it started,
        // and a Ctrl-C aimed at the UI does not reach it.
        #[cfg(unix)]
        command.process_group(0);
        command
    }
}

/// What the agent that leads `workers` is told about doing so, followed by any `extra`
/// instructions of the person's own. `None` when there is nothing to add to the CLI's defaults.
pub fn architect_brief(workers: &[Role], extra: Option<&str>) -> Option<String> {
    let mut brief = String::new();
    if !workers.is_empty() {
        brief.push_str(
            "You are the architect of a small team. Do the thinking yourself: understand the \
             request, plan the work, and split it into self-contained tasks. Hand each task that \
             fits a worker to that worker with the Agent tool rather than doing it yourself, and \
             run independent tasks in parallel. A worker sees nothing but the brief you write, so \
             make each brief complete. Check what comes back before relying on it: you are \
             responsible for the result.\n\n\
             Your workers, by the name to pass as subagent_type:\n",
        );
        for role in workers {
            brief.push_str(&format!("- {}: {}\n", role.name, role.description.trim()));
        }
    }
    if let Some(extra) = extra.map(str::trim).filter(|extra| !extra.is_empty()) {
        if !brief.is_empty() {
            brief.push('\n');
        }
        brief.push_str(extra);
    }
    (!brief.is_empty()).then_some(brief)
}

/// How long `claude --version` gets to answer.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(15);

impl Provider for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn label(&self) -> &'static str {
        "Claude Code"
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut command = Command::new(&self.binary);
        command
            .arg("--version")
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let binary = self.binary.display().to_string();
        let mut info = ProviderInfo::checking(self);
        // The names Claude Code itself resolves to its current models, so they do not go stale.
        info.models = [
            ("opus", "Opus", "Most capable. For the architect."),
            ("sonnet", "Sonnet", "Balanced. For well-specified changes."),
            (
                "haiku",
                "Haiku",
                "Fastest and cheapest. For looking things up and checking.",
            ),
        ]
        .into_iter()
        .map(|(id, label, note)| ModelChoice {
            id: id.to_owned(),
            label: label.to_owned(),
            note: Some(note.to_owned()),
            default: false,
            delegates: true,
        })
        .collect();
        Box::pin(async move {
            let answer = match command.spawn() {
                Ok(child) => timeout(DESCRIBE_DEADLINE, child.wait_with_output()).await,
                Err(error) => Ok(Err(error)),
            };
            match answer {
                Ok(Ok(output)) if output.status.success() => {
                    info.status = ProviderStatus::Ready;
                    // "2.1.333 (Claude Code)"
                    info.version = String::from_utf8_lossy(&output.stdout)
                        .split_whitespace()
                        .next()
                        .map(str::to_owned);
                }
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!(
                        "The Claude Code CLI (`{binary}`) was not found. Install it and run \
                         `claude` once to sign in."
                    ));
                }
                _ => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!("`{binary} --version` did not run properly."));
                }
            }
            info
        })
    }

    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError> {
        if !spec.cwd.is_dir() {
            return Err(SpawnError::BadCwd(spec.cwd.clone()));
        }
        let binary = self.binary.display().to_string();
        let mut child = self.command(spec).spawn().map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                SpawnError::NotFound {
                    provider: "Claude Code",
                    binary: binary.clone(),
                }
            } else {
                SpawnError::Io {
                    binary: binary.clone(),
                    source,
                }
            }
        })?;

        let stdin = child.stdin.take().expect("stdin was piped");
        let (io_tx, io_rx) = mpsc::unbounded_channel();
        pump(
            child.stdout.take().expect("stdout was piped"),
            io_tx.clone(),
            true,
        );
        pump(child.stderr.take().expect("stderr was piped"), io_tx, false);

        let wire_log = self
            .wire_log_dir
            .as_ref()
            .zip(child.id())
            .map(|(dir, pid)| dir.join(format!("claude-{pid}.wire.ndjson")));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        tokio::spawn(run(child, stdin, io_rx, command_rx, event_tx, wire_log));
        Ok(AgentHandle {
            commands: command_tx,
            events: event_rx,
        })
    }
}

async fn run(
    mut child: Child,
    mut stdin: ChildStdin,
    mut io: mpsc::UnboundedReceiver<Io>,
    mut commands: mpsc::UnboundedReceiver<AgentCommand>,
    events: mpsc::UnboundedSender<AgentEvent>,
    wire_log: Option<PathBuf>,
) {
    let mut wire_log = match wire_log {
        Some(path) => tokio::fs::File::create(path).await.ok(),
        None => None,
    };
    let mut decoder = Decoder::default();
    let mut out = Output::default();

    'session: loop {
        tokio::select! {
            message = io.recv() => match message {
                Some(Io::Stdout(line)) => {
                    if let Some(log) = &mut wire_log {
                        let _ = log.write_all(format!("{line}\n").as_bytes()).await;
                    }
                    decoder.line(&line, &mut out);
                }
                Some(Io::Stderr(line)) => stderr_notice(&line, &mut out),
                Some(Io::StdoutClosed) | None => break 'session,
            },
            command = commands.recv() => match command {
                // A dropped handle means nobody is listening: stop the agent too.
                Some(AgentCommand::Shutdown) | None => break 'session,
                Some(command) => decoder.command(command, &mut out),
            },
        }
        for reply in out.replies.drain(..) {
            if write_line(&mut stdin, &reply).await.is_err() {
                break 'session;
            }
        }
        for event in out.events.drain(..) {
            if events.send(event).is_err() {
                break 'session;
            }
        }
    }

    // End of input is how the CLI is asked to finish.
    drop(stdin);
    let code = terminate(&mut child).await;

    // Whatever was printed on the way out often says why it exited.
    while let Ok(Some(message)) = timeout(Duration::from_millis(200), io.recv()).await {
        match message {
            Io::Stdout(line) => decoder.line(&line, &mut out),
            Io::Stderr(line) => stderr_notice(&line, &mut out),
            Io::StdoutClosed => {}
        }
    }
    for event in out.events.drain(..) {
        let _ = events.send(event);
    }
    let _ = events.send(AgentEvent::Exited { code });
}

fn stderr_notice(line: &str, out: &mut Output) {
    if !line.trim().is_empty() {
        out.events.push(AgentEvent::Notice {
            level: NoticeLevel::Warn,
            text: line.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Role;
    use std::ffi::OsStr;

    fn args(spec: &AgentSpec) -> Vec<String> {
        ClaudeCode::default()
            .command(spec)
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_plain_spec_asks_for_the_headless_protocol_and_nothing_else() {
        assert_eq!(
            args(&AgentSpec::new("/work")),
            [
                "--print",
                "--output-format",
                "stream-json",
                "--input-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--forward-subagent-text",
                "--permission-prompt-tool",
                "stdio",
            ]
        );
    }

    #[test]
    fn spec_settings_become_flags() {
        let spec = AgentSpec {
            model: Some("sonnet".into()),
            permission_mode: PermissionMode::AcceptEdits,
            instructions: Some("You are the architect.".into()),
            resume: Some("abc".into()),
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        for expected in [
            ["--model", "sonnet"],
            ["--permission-mode", "acceptEdits"],
            ["--append-system-prompt", "You are the architect."],
            ["--resume", "abc"],
        ] {
            assert!(
                args.windows(2).any(|pair| pair == expected),
                "{expected:?} missing from {args:?}"
            );
        }
    }

    #[test]
    fn a_team_is_passed_as_custom_agents() {
        let spec = AgentSpec {
            team: vec![
                Role {
                    name: "explorer".into(),
                    description: "Finds things.".into(),
                    instructions: "You only read.".into(),
                    model: Some("haiku".into()),
                },
                Role {
                    name: "builder".into(),
                    description: "Changes code.".into(),
                    instructions: "You implement the brief.".into(),
                    model: None,
                },
            ],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(
            agents,
            serde_json::json!({
                "explorer": {
                    "description": "Finds things.",
                    "prompt": "You only read.",
                    "model": "haiku",
                },
                // No model: the worker inherits the delegating agent's.
                "builder": { "description": "Changes code.", "prompt": "You implement the brief." },
            })
        );
    }

    #[test]
    fn a_copy_of_a_conversation_is_asked_for_with_fork_flags() {
        let spec = AgentSpec {
            resume: Some("abc".into()),
            fork: true,
            ephemeral: true,
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(args.windows(2).any(|pair| pair == ["--resume", "abc"]));
        assert!(args.contains(&"--fork-session".to_owned()));
        assert!(args.contains(&"--no-session-persistence".to_owned()));

        // Forking means nothing without a conversation to fork.
        let spec = AgentSpec {
            fork: true,
            ..AgentSpec::new("/work")
        };
        assert!(!self::args(&spec).contains(&"--fork-session".to_owned()));
    }

    #[test]
    fn tool_servers_are_configured_without_putting_their_token_on_the_command_line() {
        use crate::agent::ToolServer;
        let spec = AgentSpec {
            tool_servers: vec![ToolServer {
                name: "arbor".into(),
                url: "http://127.0.0.1:4000/mcp".into(),
                token: "s3cret-token".into(),
                call_timeout_secs: 150,
            }],
            ..AgentSpec::new("/work")
        };
        let command = ClaudeCode::default().command(&spec);
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.iter().all(|arg| !arg.contains("s3cret-token")),
            "{args:?}"
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--allowedTools", "mcp__arbor"])
        );

        let at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
        let config: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(
            config,
            serde_json::json!({ "mcpServers": { "arbor": {
                "type": "http",
                "url": "http://127.0.0.1:4000/mcp",
                "headers": { "Authorization": "Bearer ${ARBOR_TOOL_TOKEN_0}" },
            } } })
        );
        let env = |name: &str| {
            command
                .as_std()
                .get_envs()
                .find(|(key, _)| *key == OsStr::new(name))
                .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
        };
        assert_eq!(env("ARBOR_TOOL_TOKEN_0").as_deref(), Some("s3cret-token"));
        // Long enough for the slowest tool, with room to spare.
        if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
            assert_eq!(env("MCP_TOOL_TIMEOUT").as_deref(), Some("180000"));
        }
    }

    #[test]
    fn the_api_key_is_hidden_unless_opted_out() {
        let removes_key = |claude: &ClaudeCode| {
            claude
                .command(&AgentSpec::new("/work"))
                .as_std()
                .get_envs()
                .any(|(name, value)| name == OsStr::new("ANTHROPIC_API_KEY") && value.is_none())
        };
        assert!(removes_key(&ClaudeCode::default()));
        assert!(!removes_key(&ClaudeCode {
            subscription_only: false,
            ..ClaudeCode::default()
        }));
    }
}
