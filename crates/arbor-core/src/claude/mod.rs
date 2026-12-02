//! Adapter for the Claude Code CLI.
//!
//! Runs `claude` in its headless mode, where it speaks newline-delimited JSON on stdin and
//! stdout, and uses whatever login that CLI already has. That is how a Claude subscription is
//! used here: this crate never touches credentials itself.

mod decode;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, Provider, ProviderInfo,
    ProviderStatus, Role, SignInCommand, SpawnError, Stage,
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
    /// What cards call this account of the CLI: "claude" for its usual one.
    pub name: String,
    /// What people call it.
    pub label: String,
    /// Where the CLI keeps its sign-in and everything else it remembers, for an account other
    /// than its usual one. `None` is wherever the CLI keeps them by itself.
    pub home: Option<PathBuf>,
}

impl Default for ClaudeCode {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("claude"),
            subscription_only: true,
            wire_log_dir: None,
            env: Vec::new(),
            name: "claude".to_owned(),
            label: "Claude Code".to_owned(),
            home: None,
        }
    }
}

/// What a second account has in common with the first: how the CLI is set up, as against who
/// is signed in. Each is the usual account's own file or folder, which the new home points to.
const SHARED: [&str; 7] = [
    "settings.json",
    "CLAUDE.md",
    "skills",
    "agents",
    "commands",
    "plugins",
    "keybindings.json",
];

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
        // "default" is how the CLI's own list names leaving the choice to it.
        if let Some(model) = spec.model.as_deref().filter(|model| *model != "default") {
            command.args(["--model", model]);
        }
        if let Some(effort) = &spec.effort {
            command.args(["--effort", effort]);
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
        if let Some(brief) =
            architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
        {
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
                        // Its own instructions, then what to do when a task is beyond it.
                        "prompt": crate::raise::standing(&role.instructions),
                    });
                    if let Some(model) = role.model.as_deref().filter(|m| *m != "default") {
                        agent["model"] = model.into();
                    }
                    if let Some(effort) = &role.effort {
                        agent["effort"] = effort.clone().into();
                    }
                    if spec.lean {
                        agent["disallowedTools"] = LEAN_WORKERS_GO_WITHOUT.as_slice().into();
                    }
                    (role.name.clone(), agent)
                })
                .collect();
            command.args(["--agents", &serde_json::Value::Object(agents).to_string()]);
        }
        self.environment(&mut command);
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

    /// The environment every run of the CLI gets, so that asking it who is signed in gives the
    /// answer an agent would get.
    fn environment(&self, command: &mut Command) {
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        // After `env`, so that nothing set there can bring the key back.
        if self.subscription_only {
            command.env_remove("ANTHROPIC_API_KEY");
        }
        // Another account lives in a home of its own, sign-in and all.
        if let Some(home) = &self.home {
            command.env("CLAUDE_CONFIG_DIR", home);
        }
    }

    /// Where the usual account keeps what it remembers.
    fn usual_home(&self) -> Option<PathBuf> {
        let set = |name: &str| {
            self.env
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into())
                .or_else(|| std::env::var_os(name))
        };
        set("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".claude")))
    }

    /// The CLI run for an answer on its output rather than as an agent.
    fn asking(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        command.args(args);
        self.environment(&mut command);
        command
            // Nowhere in particular: what is asked here has nothing to do with any project.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }
}

/// What the workers of a lean team start without: the tools of every tool server the person
/// has connected, and the list of their skills. A worker pays to read all of them before it
/// does anything, and a worker given one narrow task rarely calls any. Measured on a worker
/// that only had to answer "ok", with three connectors and a plugin installed, leaving them
/// out took its start from about 16,000 tokens to under 8,000.
const LEAN_WORKERS_GO_WITHOUT: [&str; 2] = ["mcp__*", "Skill"];

/// What the agent that leads `workers` is told about doing so and about the `stages` to do it
/// in, followed by any `extra` instructions of the person's own. `None` when there is nothing
/// to add to the CLI's defaults.
pub fn architect_brief(workers: &[Role], stages: &[Stage], extra: Option<&str>) -> Option<String> {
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
        brief.push('\n');
        brief.push_str(&crate::raise::brief(Some(
            "To give a worker more for one task, start it again with the Agent tool's `effort` \
             or `model` parameter set, along with its subagent_type as before. They hold for \
             that one task, and take the values the tool lists.",
        )));
        brief.push('\n');
        brief.push_str(&crate::raise::usual(workers));
    }
    if let Some(plan) = crate::plan::brief(stages, workers, str::to_owned) {
        if !brief.is_empty() {
            brief.push('\n');
        }
        brief.push_str(&plan);
        brief.push('\n');
    }
    if let Some(extra) = extra.map(str::trim).filter(|extra| !extra.is_empty()) {
        if !brief.is_empty() {
            brief.push('\n');
        }
        brief.push_str(extra);
    }
    (!brief.is_empty()).then_some(brief)
}

/// How long the CLI gets to answer each thing it is asked about itself.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(20);

/// What the CLI printed when run with `command`, if it ran and finished in time.
async fn output_of(mut command: Command) -> Option<String> {
    let child = command.spawn().ok()?;
    let output = timeout(DESCRIBE_DEADLINE, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Who the CLI says is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Login {
    signed_in: bool,
    /// Who, and on what plan, in a few words.
    account: Option<String>,
}

/// `subscriptionType` as people say it: "max" is the Max plan.
fn plan(kind: &str) -> Option<String> {
    let kind = kind.trim();
    let mut letters = kind.chars();
    let first = letters.next()?;
    Some(format!(
        "{}{} plan",
        first.to_uppercase(),
        letters.as_str().replace('_', " ")
    ))
}

/// What `claude auth status --json` says. `None` if it is not that command's output, as from
/// a CLI too old to have it.
fn login_from(status: &str) -> Option<Login> {
    let status: Value = serde_json::from_str(status.trim()).ok()?;
    let signed_in = status["loggedIn"].as_bool()?;
    let text = |name: &str| status[name].as_str().filter(|text| !text.trim().is_empty());
    let method = text("authMethod").unwrap_or_default();
    let account = if !signed_in {
        None
    } else if method.contains("api") || method.contains("console") {
        // The key itself is hidden from agents, but one the CLI was given another way is not.
        Some("API account, billed per token".to_owned())
    } else {
        let plan = text("subscriptionType").and_then(plan);
        match (text("email"), plan) {
            (Some(email), Some(plan)) => Some(format!("{email} · {plan}")),
            (Some(email), None) => Some(email.to_owned()),
            (None, Some(plan)) => Some(plan),
            (None, None) => Some("Signed in".to_owned()),
        }
    };
    Some(Login { signed_in, account })
}

/// The models in the CLI's answer to being initialised: what its own model picker offers the
/// account that is signed in, each with the effort levels it can be asked for.
fn models_from(answer: &Value) -> Vec<ModelChoice> {
    let listed = answer["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    listed
        .iter()
        .filter_map(|model| {
            let id = model["value"].as_str().filter(|id| !id.is_empty())?;
            let efforts = if model["supportsEffort"].as_bool().unwrap_or(false) {
                model["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| level.as_str().map(str::to_owned))
                    .collect()
            } else {
                Vec::new()
            };
            Some(ModelChoice {
                id: id.to_owned(),
                label: model["displayName"].as_str().unwrap_or(id).to_owned(),
                note: model["description"].as_str().map(str::to_owned),
                default: id == "default",
                delegates: true,
                resolved: model["resolvedModel"].as_str().map(str::to_owned),
                efforts,
                default_effort: None,
            })
        })
        .collect()
}

/// The models offered when the CLI will not say which it has: the names it resolves to its
/// current models itself, so they do not go stale.
fn usual_models() -> Vec<ModelChoice> {
    [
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
        resolved: None,
        efforts: ["low", "medium", "high"].map(str::to_owned).to_vec(),
        default_effort: None,
    })
    .collect()
}

/// Start the CLI as an agent would be, ask it to describe itself, and let it go without
/// sending it anything to do. `None` if it stopped talking before answering.
async fn ask_about(mut child: Child) -> Option<Value> {
    const ID: &str = "arbor-describe";
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    write_line(
        &mut stdin,
        &serde_json::json!({
            "type": "control_request",
            "request_id": ID,
            "request": { "subtype": "initialize" },
        }),
    )
    .await
    .ok()?;
    let mut answer = None;
    while let Some(line) = lines.next_line().await.ok()? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message["type"] == "control_response" && message["response"]["request_id"] == ID {
            answer = Some(message["response"]["response"].clone());
            break;
        }
    }
    drop(stdin);
    terminate(&mut child).await;
    answer
}

/// Point `home` at each of the settings the account in `usual` has, so that the two behave
/// alike in everything but who is signed in. What is already in `home` is left as it is.
fn share_settings(usual: &Path, home: &Path) {
    for shared in SHARED {
        let (theirs, ours) = (usual.join(shared), home.join(shared));
        if theirs.exists() && ours.symlink_metadata().is_err() {
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&theirs, &ours);
            #[cfg(not(unix))]
            let _ = (&theirs, &ours);
        }
    }
}

impl Provider for ClaudeCode {
    fn name(&self) -> &str {
        &self.name
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn kind(&self) -> &str {
        "claude"
    }

    fn another(&self, name: &str, label: &str, home: &Path) -> Option<Arc<dyn Provider>> {
        std::fs::create_dir_all(home).ok()?;
        if let Some(usual) = self.usual_home().filter(|usual| usual != home) {
            share_settings(&usual, home);
        }
        Some(Arc::new(Self {
            name: name.to_owned(),
            label: label.to_owned(),
            home: Some(home.to_owned()),
            ..self.clone()
        }))
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut version = self.asking(&["--version"]);
        let status = self.asking(&["auth", "status", "--json"]);
        let mut session = self.asking(&[
            "--print",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
        ]);
        session.stdin(Stdio::piped());
        #[cfg(unix)]
        session.process_group(0);
        let binary = self.binary.display().to_string();
        let mut info = ProviderInfo::checking(self);
        Box::pin(async move {
            let answer = match version.spawn() {
                Ok(child) => timeout(DESCRIBE_DEADLINE, child.wait_with_output()).await,
                Err(error) => Ok(Err(error)),
            };
            match answer {
                Ok(Ok(output)) if output.status.success() => {
                    // "2.1.333 (Claude Code)"
                    info.version = String::from_utf8_lossy(&output.stdout)
                        .split_whitespace()
                        .next()
                        .map(str::to_owned);
                }
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!(
                        "The Claude Code CLI (`{binary}`) was not found. Install it, then sign \
                         in here."
                    ));
                    return info;
                }
                _ => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!("`{binary} --version` did not run properly."));
                    return info;
                }
            }

            // Who is signed in, and what the CLI offers them: asked at the same time, since
            // each means starting it.
            let described = async {
                match session.spawn() {
                    Ok(child) => timeout(DESCRIBE_DEADLINE, ask_about(child))
                        .await
                        .ok()
                        .flatten(),
                    Err(_) => None,
                }
            };
            let (status, described) = tokio::join!(output_of(status), described);
            info.models = described.as_ref().map(models_from).unwrap_or_default();
            if info.models.is_empty() {
                info.models = usual_models();
            }
            info.status = ProviderStatus::Ready;
            // A CLI too old to say who is signed in is taken at its word when it is used.
            if let Some(login) = status.as_deref().and_then(login_from) {
                info.account = login.account;
                if !login.signed_in {
                    info.status = ProviderStatus::Unavailable;
                    info.needs_sign_in = true;
                    info.problem = Some(
                        "Claude Code is not signed in, or its sign-in has expired.".to_owned(),
                    );
                }
            }
            info
        })
    }

    fn can_have_another(&self) -> bool {
        true
    }

    fn executable(&self) -> String {
        self.binary
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn sign_out(&self) -> Option<Command> {
        Some(self.asking(&["auth", "logout"]))
    }

    fn sign_in(&self) -> Option<SignInCommand> {
        let mut command = Command::new(&self.binary);
        command.args(["auth", "login"]);
        self.environment(&mut command);
        Some(SignInCommand {
            command,
            // The page it sends people to when their browser cannot come back by itself shows
            // a code, which it reads from its input.
            accepts_code: true,
        })
    }

    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
    }

    fn switches_live(&self) -> bool {
        true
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

        let pid = child.id();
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
            pid,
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
    fn the_model_and_effort_chosen_for_each_agent_reach_the_cli() {
        let spec = AgentSpec {
            model: Some("claude-opus-5-5".into()),
            effort: Some("xhigh".into()),
            team: vec![Role {
                name: "checker".into(),
                description: "Checks.".into(),
                instructions: "You check.".into(),
                model: Some("haiku".into()),
                effort: Some("low".into()),
            }],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(args.windows(2).any(|pair| pair == ["--model", "claude-opus-5-5"]));
        assert!(args.windows(2).any(|pair| pair == ["--effort", "xhigh"]));
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(agents["checker"]["model"], "haiku");
        assert_eq!(agents["checker"]["effort"], "low");

        // "default" is the CLI's name for leaving the choice to it, not a model to ask for.
        let spec = AgentSpec {
            model: Some("default".into()),
            ..AgentSpec::new("/work")
        };
        let args = self::args(&spec);
        assert!(!args.contains(&"--model".to_owned()), "{args:?}");
        assert!(!args.contains(&"--effort".to_owned()), "{args:?}");
    }

    #[test]
    fn the_stages_to_work_in_are_part_of_what_the_architect_is_told() {
        let worker = |name: &str| Role {
            name: name.into(),
            description: "Does its part.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
        };
        let spec = AgentSpec {
            team: vec![worker("builder"), worker("reviewer")],
            stages: vec![
                crate::agent::Stage {
                    name: "Build".into(),
                    workers: vec!["builder".into()],
                    back_to: None,
                    max_rounds: 3,
                },
                crate::agent::Stage {
                    name: "Review".into(),
                    workers: vec!["reviewer".into()],
                    back_to: Some(0),
                    max_rounds: 1,
                },
            ],
            instructions: Some("Prefer small changes.".into()),
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .unwrap();
        let brief = &args[at + 1];
        // Who the workers are, then the order to use them in, then the person's own words.
        let (workers, plan, own) = (
            brief.find("- builder: Does its part.").unwrap(),
            brief.find("1. Build: builder.").unwrap(),
            brief.find("Prefer small changes.").unwrap(),
        );
        assert!(workers < plan && plan < own, "{brief}");
        assert!(brief.contains("go back to stage 1 (Build)"), "{brief}");
        assert!(brief.contains("Go back at most once"), "{brief}");
    }

    #[cfg(unix)]
    #[test]
    fn another_account_is_the_same_cli_with_a_home_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let usual = dir.path().join("usual");
        std::fs::create_dir_all(usual.join("skills")).unwrap();
        std::fs::write(usual.join("settings.json"), "{}").unwrap();
        std::fs::write(usual.join(".credentials.json"), "the first account's").unwrap();
        let claude = ClaudeCode {
            env: vec![("CLAUDE_CONFIG_DIR".into(), usual.display().to_string())],
            ..ClaudeCode::default()
        };
        assert_eq!((claude.name(), claude.kind()), ("claude", "claude"));

        let home = dir.path().join("accounts/claude-2");
        let second = claude.another("claude-2", "Claude Code 2", &home).unwrap();
        assert_eq!(
            (second.name(), second.label(), second.kind()),
            ("claude-2", "Claude Code 2", "claude")
        );
        // How the CLI is set up is shared with the usual account; who is signed in is not.
        let linked = |name: &str| {
            home.join(name)
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink())
        };
        assert!(linked("settings.json") && linked("skills"));
        assert!(!home.join("CLAUDE.md").exists(), "the usual account has none");
        assert!(!home.join(".credentials.json").exists());

        // Everything the second account runs is pointed at its own home, whatever the
        // environment said before.
        let sign_in = second.sign_in().unwrap();
        let at = sign_in
            .command
            .as_std()
            .get_envs()
            .filter(|(name, _)| *name == OsStr::new("CLAUDE_CONFIG_DIR"))
            .last()
            .and_then(|(_, value)| value.map(PathBuf::from));
        assert_eq!(at.as_deref(), Some(home.as_path()));
        // Setting it up again later, as when the application restarts, changes nothing.
        assert!(claude.another("claude-2", "Claude Code 2", &home).is_some());
        assert!(linked("settings.json"));
    }

    #[test]
    fn who_is_signed_in_is_read_from_the_clis_own_answer() {
        // As a CLI whose sign-in ran out answers.
        let out = r#"{ "loggedIn": false, "authMethod": "none", "apiProvider": "firstParty" }"#;
        assert_eq!(
            login_from(out),
            Some(Login {
                signed_in: false,
                account: None
            })
        );
        let subscription = r#"{ "loggedIn": true, "authMethod": "claude.ai",
            "email": "ada@example.com", "subscriptionType": "max" }"#;
        assert_eq!(
            login_from(subscription).unwrap().account.as_deref(),
            Some("ada@example.com · Max plan")
        );
        let nameless = r#"{ "loggedIn": true, "authMethod": "claude.ai" }"#;
        assert_eq!(
            login_from(nameless).unwrap().account.as_deref(),
            Some("Signed in")
        );
        let key = r#"{ "loggedIn": true, "authMethod": "api_key" }"#;
        assert_eq!(
            login_from(key).unwrap().account.as_deref(),
            Some("API account, billed per token")
        );
        // An older CLI, which has no such command and prints its help instead.
        assert_eq!(login_from("Usage: claude [options]"), None);
        assert_eq!(login_from("{}"), None);
    }

    #[test]
    fn the_models_offered_are_the_ones_the_cli_lists() {
        let answer = serde_json::json!({ "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)",
              "description": "Use the default model", "supportsEffort": true,
              "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
            { "value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku",
              "description": "Fastest", "supportsEffort": false, "supportedEffortLevels": ["low"] },
            { "displayName": "Nameless" },
        ] });
        let models = models_from(&answer);
        assert_eq!(models.len(), 2, "one without a name to pass cannot be chosen");
        assert_eq!(models[0].id, "default");
        assert!(models[0].default);
        assert_eq!(models[0].resolved.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(models[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(models[1].label, "Haiku");
        assert!(!models[1].default);
        assert!(models[1].efforts.is_empty(), "it says it takes no effort level");
        assert!(models_from(&serde_json::json!({})).is_empty());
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
                    effort: None,
                },
                Role {
                    name: "builder".into(),
                    description: "Changes code.".into(),
                    instructions: "You implement the brief.".into(),
                    model: None,
                    effort: None,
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
                    // Its own instructions, then what to do when a task is beyond it.
                    "prompt": crate::raise::standing("You only read."),
                    "model": "haiku",
                },
                // No model: the worker inherits the delegating agent's.
                "builder": {
                    "description": "Changes code.",
                    "prompt": crate::raise::standing("You implement the brief."),
                },
            })
        );
    }

    #[test]
    fn the_workers_of_a_lean_team_start_without_tool_servers_and_skills() {
        let mut spec = AgentSpec {
            team: vec![Role {
                name: "builder".into(),
                description: "Changes code.".into(),
                instructions: "You implement the brief.".into(),
                model: None,
                effort: None,
            }],
            ..AgentSpec::new("/work")
        };
        crate::lean::apply(&mut spec);
        let args = args(&spec);
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(
            agents["builder"]["disallowedTools"],
            serde_json::json!(["mcp__*", "Skill"])
        );
        // The worker is told how to report, and the architect how to lead.
        let prompt = agents["builder"]["prompt"].as_str().unwrap();
        assert!(prompt.starts_with("You implement the brief.\n\n"), "{prompt}");
        // Followed only by what every worker is told about a task that is beyond it.
        assert!(
            prompt.ends_with(&crate::raise::standing(crate::lean::WORKER)),
            "{prompt}"
        );
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .unwrap();
        assert!(args[at + 1].ends_with(crate::lean::ARCHITECT), "{}", args[at + 1]);
    }

    #[test]
    fn workers_can_ask_for_more_and_the_architect_can_give_it() {
        let spec = AgentSpec {
            team: vec![
                Role {
                    name: "builder".into(),
                    description: "Changes code.".into(),
                    instructions: "You implement the brief.".into(),
                    model: Some("sonnet".into()),
                    effort: Some("low".into()),
                },
                Role {
                    name: "checker".into(),
                    description: "Checks.".into(),
                    instructions: String::new(),
                    model: None,
                    effort: None,
                },
            ],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        // Each worker is told to stop and ask, whatever else it was told.
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        for worker in ["builder", "checker"] {
            let prompt = agents[worker]["prompt"].as_str().unwrap();
            assert!(prompt.contains("Begin your answer with the line \"Needs more:\""), "{prompt}");
        }
        // The architect is told how to grant it for one task, and what each worker has now.
        let at = args.iter().position(|arg| arg == "--append-system-prompt").unwrap();
        let brief = &args[at + 1];
        assert!(brief.contains("the Agent tool's `effort` or `model` parameter"), "{brief}");
        assert!(brief.contains("\n- builder: sonnet, effort low\n"), "{brief}");
        assert!(brief.contains("\n- checker: the model you run on, effort the usual\n"), "{brief}");

        // With no workers of the person's design, nothing is said of any of it.
        assert_eq!(architect_brief(&[], &[], None), None);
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
