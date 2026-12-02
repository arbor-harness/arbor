//! Adapter for the Codex CLI.
//!
//! Runs `codex app-server`, the same interface OpenAI's own editor extensions use: JSON-RPC on
//! stdin and stdout. It uses whatever login that CLI already has, which is how a ChatGPT
//! subscription is used here: this crate never touches credentials itself.

mod decode;

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, Provider, ProviderInfo, ProviderStatus,
    Role, SignInCommand, SpawnError, Stage, WorkerModels,
};
use crate::event::{AgentEvent, NoticeLevel};
use crate::process::{Io, pump, remember, terminate, write_line};
use decode::{Decoder, Opening, Output, task_prefix};

/// How long the CLI gets to say who is logged in and which models it has.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct Codex {
    /// The `codex` executable: a name looked up on `PATH`, or a path.
    pub binary: PathBuf,
    /// Refuse to run unless the CLI is logged in with a ChatGPT account. Logged in with an API
    /// key instead, it would bill that account per token without saying so.
    pub subscription_only: bool,
    /// Directory to copy each agent's raw output into, for debugging the protocol.
    pub wire_log_dir: Option<PathBuf>,
    /// Environment variables for the CLI, on top of this process's own. A desktop app started
    /// from the Dock needs this to hand over the `PATH` a terminal would have had.
    pub env: Vec<(String, String)>,
    /// Extra settings for the CLI, each as `key=value` in the form its `-c` option takes. They
    /// outrank the person's `~/.codex/config.toml`.
    pub config: Vec<String>,
    /// What cards call this account of the CLI: "codex" for its usual one.
    pub name: String,
    /// What people call it.
    pub label: String,
    /// Where the CLI keeps its sign-in and everything else it remembers, for an account other
    /// than its usual one. `None` is wherever the CLI keeps them by itself.
    pub home: Option<PathBuf>,
}

impl Default for Codex {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("codex"),
            subscription_only: true,
            wire_log_dir: None,
            env: Vec::new(),
            config: Vec::new(),
            name: "codex".to_owned(),
            label: "Codex".to_owned(),
            home: None,
        }
    }
}

impl Codex {
    /// `codex app-server`, set up the way every use of it here needs.
    fn server(&self) -> Command {
        let mut command = Command::new(&self.binary);
        command.arg("app-server");
        for setting in &self.config {
            command.args(["-c", setting]);
        }
        self.environment(&mut command);
        command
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

    /// The environment every run of the CLI gets.
    fn environment(&self, command: &mut Command) {
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        // Another account lives in a home of its own, sign-in and all.
        if let Some(home) = &self.home {
            command.env("CODEX_HOME", home);
        }
    }

    fn command(&self, spec: &AgentSpec) -> Command {
        let mut command = self.server();
        for (at, server) in spec.tool_servers.iter().enumerate() {
            // The token goes in through the environment and is referred to by name here:
            // command lines are visible to every user of the machine, environments are not.
            let variable = format!("ARBOR_TOOL_TOKEN_{at}");
            command.args([
                "-c",
                &format!(
                    // Codex asks before calling a tool server's tools unless told the server
                    // is approved. These are the application's own, which it answers for.
                    "mcp_servers.{}={{ url = {}, bearer_token_env_var = {}, tool_timeout_sec = {}, \
                     default_tools_approval_mode = \"approve\" }}",
                    server.name,
                    toml_string(&server.url),
                    toml_string(&variable),
                    server.call_timeout_secs + 30,
                ),
            ]);
            command.env(variable, &server.token);
        }
        if let Some(effort) = spec.effort.as_deref().filter(|e| !e.trim().is_empty()) {
            // As a setting rather than with each turn, so that it holds however the
            // conversation is opened: new, continued or copied.
            command.args([
                "-c",
                &format!("model_reasoning_effort={}", toml_string(effort.trim())),
            ]);
        }
        command.current_dir(&spec.cwd);
        command
    }

    fn opening(&self, spec: &AgentSpec) -> Opening {
        Opening::new(
            spec,
            brief(
                &spec.team,
                &spec.stages,
                spec.instructions.as_deref(),
                &spec.models,
            ),
            self.subscription_only,
        )
    }
}

/// A string as TOML writes it.
fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What the agent that leads `workers` is told about doing so, followed by any `extra`
/// instructions of the person's own. `None` when there is nothing to add to the CLI's defaults.
///
/// Codex has no way to define kinds of sub-agent ahead of time: a sub-agent is whatever the
/// agent starting it says in its first message. So the architect is told each worker's model
/// and standing instructions and asked to pass them on itself. The task name it is asked to
/// use is how a sub-agent is matched to its role afterwards.
pub fn architect_brief(workers: &[Role], stages: &[Stage], extra: Option<&str>) -> Option<String> {
    brief(workers, stages, extra, &[])
}

/// [`architect_brief`], with the `models` there are to move a worker to when its task needs
/// more than the one it was given.
fn brief(
    workers: &[Role],
    stages: &[Stage],
    extra: Option<&str>,
    models: &[ModelChoice],
) -> Option<String> {
    let mut brief = String::new();
    if !workers.is_empty() {
        brief.push_str(
            "The person you are working for has set up a team for this work and asks you to \
             lead it as its architect. Do the thinking yourself: understand the request, plan \
             the work, and split it into self-contained tasks. Hand each task that fits a worker \
             to that worker rather than doing it yourself, and run independent tasks in \
             parallel. Check what comes back before relying on it: you are responsible for the \
             result.\n\n\
             To hand a task to a worker, call spawn_agent with fork_turns set to \"none\" and:\n\
             - task_name: the worker's name as written below, then an underscore and two or \
             three words for the task, for example `explorer_find_tests`.\n\
             - model: the model given for that worker, when one is given.\n\
             - reasoning_effort: the effort given for that worker, when one is given.\n\
             - message: that worker's standing instructions as written below, word for word, \
             then the task, then the paragraph in quotes further down. A worker sees nothing \
             but this message, so make it complete.\n\
             Then call wait_agent until its answer arrives.\n\n",
        );
        brief.push_str(&format!(
            "The paragraph every such message ends with, word for word: \"{}\"\n\n",
            crate::raise::WORKER.replace('"', "'")
        ));
        brief.push_str(&crate::raise::brief(Some(
            "To give a worker more for one task, start it again with a higher \
             reasoning_effort or a more capable model than the one written for it below.",
        )));
        brief.push_str(&crate::raise::offered(models));
        brief.push_str("\nYour workers:\n");
        for role in workers {
            brief.push_str(&format!(
                "\n- `{}`: {}\n",
                task_prefix(&role.name),
                role.description.trim()
            ));
            if let Some(model) = role.model.as_deref().filter(|m| !m.trim().is_empty()) {
                brief.push_str(&format!("  model: `{}`\n", model.trim()));
            }
            if let Some(effort) = role.effort.as_deref().filter(|e| !e.trim().is_empty()) {
                brief.push_str(&format!("  reasoning_effort: `{}`\n", effort.trim()));
            }
            if !role.instructions.trim().is_empty() {
                brief.push_str(&format!(
                    "  standing instructions: {}\n",
                    role.instructions.trim()
                ));
            }
        }
    }
    // Workers go by the names their tasks are given, which is how the plan refers to them.
    let called = |name: &str| format!("`{}`", task_prefix(name));
    if let Some(plan) = crate::plan::brief(stages, workers, called) {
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

impl Provider for Codex {
    fn name(&self) -> &str {
        &self.name
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn kind(&self) -> &str {
        "codex"
    }

    fn another(&self, name: &str, label: &str, home: &Path) -> Option<Arc<dyn Provider>> {
        std::fs::create_dir_all(home).ok()?;
        Some(Arc::new(Self {
            name: name.to_owned(),
            label: label.to_owned(),
            home: Some(home.to_owned()),
            ..self.clone()
        }))
    }

    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
    }

    fn worker_models(&self) -> WorkerModels {
        WorkerModels::Told
    }

    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError> {
        if !spec.cwd.is_dir() {
            return Err(SpawnError::BadCwd(spec.cwd.clone()));
        }
        let binary = self.binary.display().to_string();
        let mut child = self.command(spec).spawn().map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                SpawnError::NotFound {
                    provider: "Codex",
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
            .map(|(dir, pid)| dir.join(format!("codex-{pid}.wire.ndjson")));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let decoder = Decoder::new(self.opening(spec));
        tokio::spawn(run(
            child, stdin, io_rx, command_rx, event_tx, wire_log, decoder,
        ));
        Ok(AgentHandle {
            commands: command_tx,
            events: event_rx,
            pid,
        })
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut command = self.server();
        let binary = self.binary.display().to_string();
        let subscription_only = self.subscription_only;
        let mut info = ProviderInfo::checking(self);
        Box::pin(async move {
            let unavailable = |info: &mut ProviderInfo, why: String| {
                info.status = ProviderStatus::Unavailable;
                info.problem = Some(why);
            };
            let child = match command.spawn() {
                Ok(child) => child,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    unavailable(
                        &mut info,
                        format!(
                            "The Codex CLI (`{binary}`) was not found. Install it, for example \
                             with `npm install -g @openai/codex`, then sign in here."
                        ),
                    );
                    return info;
                }
                Err(error) => {
                    unavailable(
                        &mut info,
                        format!("`{binary}` could not be started: {error}."),
                    );
                    return info;
                }
            };
            let Ok(Some(found)) = timeout(DESCRIBE_DEADLINE, ask_about(child)).await else {
                unavailable(
                    &mut info,
                    format!(
                        "`{binary} app-server` did not answer. Arbor needs a recent Codex CLI; \
                         this was written against 0.172."
                    ),
                );
                return info;
            };

            info.version = found.version;
            info.models = found.models;
            let account = &found.account["account"];
            let plan = match str_field(&account["planType"]) {
                "" | "unknown" => String::new(),
                plan => format!(" {}{}", plan[..1].to_uppercase(), &plan[1..]),
            };
            let (account, pays_per_token) = match account["type"].as_str() {
                Some("chatgpt") => (Some(format!("ChatGPT{plan} subscription")), false),
                Some("apiKey") => (Some("OpenAI API key, billed per token".to_owned()), true),
                Some("amazonBedrock") => {
                    (Some("Amazon Bedrock, billed per token".to_owned()), true)
                }
                Some("gcp") => (Some("Google Cloud, billed per token".to_owned()), true),
                Some(other) => (Some(other.to_owned()), true),
                None => (None, false),
            };
            let needs_login = found.account["requiresOpenaiAuth"]
                .as_bool()
                .unwrap_or(false);
            info.status = ProviderStatus::Ready;
            if account.is_none() && needs_login {
                unavailable(&mut info, "Codex is not signed in.".to_owned());
                info.needs_sign_in = true;
            } else if pays_per_token && subscription_only {
                unavailable(
                    &mut info,
                    "Codex is not signed in with a ChatGPT account, so its work would be billed \
                     per token. Sign in with ChatGPT to use your subscription."
                        .to_owned(),
                );
                info.needs_sign_in = true;
            }
            info.account = account;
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
        let mut command = Command::new(&self.binary);
        command
            .arg("logout")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        self.environment(&mut command);
        Some(command)
    }

    fn sign_in(&self) -> Option<SignInCommand> {
        // Its sign-in with a ChatGPT account: it opens the browser, which comes back to it by
        // itself, so there is never a code to carry.
        let mut command = Command::new(&self.binary);
        command.arg("login");
        self.environment(&mut command);
        Some(SignInCommand {
            command,
            accepts_code: false,
        })
    }
}

fn str_field(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

struct Found {
    version: Option<String>,
    /// The answer to `account/read`.
    account: Value,
    models: Vec<ModelChoice>,
}

/// Ask a freshly started app server who is logged in and which models it offers, then let it
/// go. `None` if it stopped talking before answering.
async fn ask_about(mut child: Child) -> Option<Found> {
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    let mut answer = async |stdin: &mut ChildStdin, id: u64, method: &str, params: Value| {
        write_line(
            stdin,
            &json!({ "id": id, "method": method, "params": params }),
        )
        .await
        .ok()?;
        while let Some(line) = lines.next_line().await.ok()? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
                return Some(message["result"].clone());
            }
        }
        None
    };

    let hello = answer(
        &mut stdin,
        1,
        "initialize",
        json!({ "clientInfo": { "name": "arbor", "title": "Arbor", "version": env!("CARGO_PKG_VERSION") } }),
    )
    .await?;
    // "arbor/0.172.0 (Ubuntu 24.4.0; x86_64) …"
    let version = str_field(&hello["userAgent"])
        .split_once('/')
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_owned);
    stdin
        .write_all(b"{\"method\":\"initialized\"}\n")
        .await
        .ok()?;

    let account = answer(
        &mut stdin,
        2,
        "account/read",
        json!({ "refreshToken": false }),
    )
    .await?;

    let mut models = Vec::new();
    let mut cursor = Value::Null;
    // A handful of pages is plenty; the loop only guards against a server that never ends.
    for page in 0..10 {
        let listed = answer(
            &mut stdin,
            3 + page,
            "model/list",
            json!({ "cursor": cursor }),
        )
        .await;
        // A CLI too old to list its models can still run agents on its default.
        let Some(listed) = listed.filter(|listed| listed.is_object()) else {
            break;
        };
        for model in listed["data"].as_array().into_iter().flatten() {
            if model["hidden"].as_bool().unwrap_or(false) {
                continue;
            }
            let Some(id) = model["id"].as_str().or(model["model"].as_str()) else {
                continue;
            };
            models.push(ModelChoice {
                id: id.to_owned(),
                label: match str_field(&model["displayName"]) {
                    "" => id.to_owned(),
                    name => name.to_owned(),
                },
                note: model["description"].as_str().map(str::to_owned),
                default: model["isDefault"].as_bool().unwrap_or(false),
                // Codex's older models are offered no tools for starting sub-agents.
                delegates: model["multiAgentVersion"]
                    .as_str()
                    .is_some_and(|version| version != "v1"),
                resolved: None,
                efforts: model["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|effort| effort["reasoningEffort"].as_str().map(str::to_owned))
                    .collect(),
                default_effort: model["defaultReasoningEffort"].as_str().map(str::to_owned),
            });
        }
        cursor = listed["nextCursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    drop(stdin);
    terminate(&mut child).await;
    Some(Found {
        version,
        account,
        models,
    })
}

async fn run(
    mut child: Child,
    mut stdin: ChildStdin,
    mut io: mpsc::UnboundedReceiver<Io>,
    mut commands: mpsc::UnboundedReceiver<AgentCommand>,
    events: mpsc::UnboundedSender<AgentEvent>,
    wire_log: Option<PathBuf>,
    mut decoder: Decoder,
) {
    let mut wire_log = match wire_log {
        Some(path) => tokio::fs::File::create(path).await.ok(),
        None => None,
    };
    let mut out = Output::default();
    // Codex logs to stderr as it goes. Almost all of it repeats what the protocol reports
    // properly, so it is only shown if the process dies and this is all there is to go on.
    let mut last_errors: VecDeque<String> = VecDeque::new();
    // Whether stopping was this side's idea, as opposed to the CLI going away by itself.
    let mut stopping = false;

    decoder.start(&mut out);
    'session: loop {
        for reply in out.replies.drain(..) {
            if write_line(&mut stdin, &reply).await.is_err() {
                break 'session;
            }
        }
        for event in out.events.drain(..) {
            if events.send(event).is_err() {
                stopping = true;
                break 'session;
            }
        }
        if out.close {
            stopping = true;
            break 'session;
        }
        tokio::select! {
            message = io.recv() => match message {
                Some(Io::Stdout(line)) => {
                    if let Some(log) = &mut wire_log {
                        let _ = log.write_all(format!("{line}\n").as_bytes()).await;
                    }
                    decoder.line(&line, &mut out);
                }
                Some(Io::Stderr(line)) => remember(&mut last_errors, &line),
                Some(Io::StdoutClosed) | None => break 'session,
            },
            command = commands.recv() => match command {
                // A dropped handle means nobody is listening: stop the agent too.
                Some(AgentCommand::Shutdown) | None => {
                    stopping = true;
                    break 'session;
                }
                Some(command) => decoder.command(command, &mut out),
            },
        }
    }

    // End of input is how the server is asked to finish.
    drop(stdin);
    let code = terminate(&mut child).await;

    while let Ok(Some(message)) = timeout(Duration::from_millis(200), io.recv()).await {
        if let Io::Stderr(line) = message {
            remember(&mut last_errors, &line);
        }
    }
    for event in out.events.drain(..) {
        let _ = events.send(event);
    }
    if !stopping {
        let mut text = "Codex stopped by itself.".to_owned();
        for line in &last_errors {
            text.push('\n');
            text.push_str(line);
        }
        let _ = events.send(AgentEvent::Notice {
            level: NoticeLevel::Error,
            text,
        });
    }
    let _ = events.send(AgentEvent::Exited { code });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ToolServer;
    use crate::process::STDERR_KEPT;
    use std::ffi::OsStr;

    fn args(command: &Command) -> Vec<String> {
        command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_plain_spec_asks_for_the_app_server_and_nothing_else() {
        let command = Codex::default().command(&AgentSpec::new("/work"));
        assert_eq!(args(&command), ["app-server"]);
        assert_eq!(command.as_std().get_current_dir(), Some("/work".as_ref()));
    }

    #[test]
    fn extra_settings_are_passed_through_as_overrides() {
        let codex = Codex {
            config: vec!["model_provider=\"local\"".into()],
            ..Codex::default()
        };
        assert_eq!(
            args(&codex.command(&AgentSpec::new("/work"))),
            ["app-server", "-c", "model_provider=\"local\""]
        );
    }

    #[test]
    fn tool_servers_are_configured_without_putting_their_token_on_the_command_line() {
        let spec = AgentSpec {
            tool_servers: vec![ToolServer {
                name: "arbor".into(),
                url: "http://127.0.0.1:4000/mcp".into(),
                token: "s3cret-token".into(),
                call_timeout_secs: 150,
            }],
            ..AgentSpec::new("/work")
        };
        let command = Codex::default().command(&spec);
        let args = args(&command);
        assert!(
            args.iter().all(|arg| !arg.contains("s3cret-token")),
            "{args:?}"
        );
        assert_eq!(
            args,
            [
                "app-server",
                "-c",
                "mcp_servers.arbor={ url = \"http://127.0.0.1:4000/mcp\", \
                 bearer_token_env_var = \"ARBOR_TOOL_TOKEN_0\", tool_timeout_sec = 180, \
                 default_tools_approval_mode = \"approve\" }",
            ]
        );
        let token = command
            .as_std()
            .get_envs()
            .find(|(key, _)| *key == OsStr::new("ARBOR_TOOL_TOKEN_0"))
            .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()));
        assert_eq!(token.as_deref(), Some("s3cret-token"));
    }

    #[test]
    fn the_architect_is_told_how_to_start_each_worker() {
        let workers = [
            Role {
                name: "Code-Reviewer".into(),
                description: "Reviews a change.".into(),
                instructions: "You never edit files.".into(),
                model: Some("gpt-small".into()),
                effort: None,
            },
            Role {
                name: "builder".into(),
                description: "Makes the change.".into(),
                instructions: String::new(),
                model: None,
                effort: None,
            },
        ];
        let brief = architect_brief(&workers, &[], Some("  Prefer small changes.  ")).unwrap();
        // Task names may only use lowercase letters, digits and underscores.
        assert!(brief.contains(
            "\n- `code_reviewer`: Reviews a change.\n  model: `gpt-small`\n  standing instructions: You never edit files.\n"
        ));
        // No model and no instructions: nothing is said about either.
        assert!(brief.contains("\n- `builder`: Makes the change.\n\nPrefer small changes."));
        assert!(brief.contains("fork_turns set to \"none\""));
        // Each worker's message ends with what to do when the task is beyond it, and the
        // architect is told how to give one more.
        assert!(brief.contains("word for word: \"If a task turns out to be more"), "{brief}");
        assert!(brief.contains("Begin your answer with the line 'Needs more:'"), "{brief}");
        assert!(brief.contains("a higher reasoning_effort or a more capable model"), "{brief}");
        assert!(!brief.contains("The models there are"), "none are known here");
        let models = [ModelChoice {
            id: "gpt-big".into(),
            label: "GPT Big".into(),
            note: None,
            default: true,
            delegates: true,
            resolved: None,
            efforts: vec!["low".into(), "high".into()],
            default_effort: None,
        }];
        let brief = super::brief(&workers, &[], None, &models).unwrap();
        assert!(
            brief.contains("The models there are:\n- `gpt-big`: GPT Big. Effort levels: low, high.\n\nYour workers:\n"),
            "{brief}"
        );

        assert_eq!(
            architect_brief(&[], &[], Some("Prefer small changes.")).as_deref(),
            Some("Prefer small changes.")
        );
        assert_eq!(architect_brief(&[], &[], Some("  ")), None);
        assert_eq!(architect_brief(&[], &[], None), None);
    }

    #[test]
    fn the_effort_chosen_for_each_agent_reaches_codex() {
        let worker = Role {
            name: "checker".into(),
            description: "Checks.".into(),
            instructions: String::new(),
            model: Some("gpt-small".into()),
            effort: Some("low".into()),
        };
        // A worker's is passed on by the architect when it starts one.
        let brief = architect_brief(std::slice::from_ref(&worker), &[], None).unwrap();
        assert!(brief.contains("- reasoning_effort: the effort given for that worker"));
        assert!(brief.contains(
            "\n- `checker`: Checks.\n  model: `gpt-small`\n  reasoning_effort: `low`\n"
        ));

        // The architect's own is a setting of the CLI it runs in.
        let spec = AgentSpec {
            effort: Some("high".into()),
            ..AgentSpec::new("/work")
        };
        let args = |spec: &AgentSpec| -> Vec<String> {
            Codex::default()
                .command(spec)
                .as_std()
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        assert!(
            args(&spec)
                .windows(2)
                .any(|pair| pair == ["-c", "model_reasoning_effort=\"high\""])
        );
        assert!(
            args(&AgentSpec::new("/work"))
                .iter()
                .all(|arg| !arg.contains("reasoning_effort"))
        );

        // A plan names workers the way their tasks are named, so the two can be matched up.
        let stages = [crate::agent::Stage {
            name: "Check".into(),
            workers: vec!["checker".into()],
            back_to: None,
            max_rounds: 3,
        }];
        let brief = architect_brief(std::slice::from_ref(&worker), &stages, None).unwrap();
        assert!(brief.contains("\n1. Check: `checker`."), "{brief}");

        let sign_in = Codex::default().sign_in().expect("it has one");
        let args: Vec<_> = sign_in.command.as_std().get_args().collect();
        assert_eq!(args, ["login"]);
        assert!(!sign_in.accepts_code);

        // Another account is the same CLI told to keep everything in a home of its own.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("codex-2");
        let second = Codex::default().another("codex-2", "Codex 2", &home).unwrap();
        assert_eq!((second.name(), second.kind()), ("codex-2", "codex"));
        let sign_in = second.sign_in().unwrap();
        let at = sign_in
            .command
            .as_std()
            .get_envs()
            .find(|(name, _)| *name == std::ffi::OsStr::new("CODEX_HOME"))
            .and_then(|(_, value)| value.map(PathBuf::from));
        assert_eq!(at.as_deref(), Some(home.as_path()));
    }

    #[test]
    fn error_output_is_kept_short_and_plain() {
        let mut kept = VecDeque::new();
        remember(
            &mut kept,
            "\u{1b}[2m2026-12-01T23:35:12Z\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m it broke",
        );
        remember(&mut kept, "   ");
        assert_eq!(kept, ["2026-12-01T23:35:12Z ERROR it broke"]);
        for n in 0..20 {
            remember(&mut kept, &format!("line {n}"));
        }
        assert_eq!(kept.len(), STDERR_KEPT);
        assert_eq!(kept.back().unwrap(), "line 19");
    }
}
