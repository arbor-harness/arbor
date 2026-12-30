//! Adapter for the Codex CLI.
//!
//! Runs `codex app-server`, the same interface OpenAI's own editor extensions use: JSON-RPC on
//! stdin and stdout. It uses whatever login that CLI already has, which is how a ChatGPT
//! subscription is used here: this crate never touches credentials itself.

mod decode;

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, PermissionSwitch, Provider,
    ProviderInfo, ProviderStatus, Role, ServerReport, SignInCommand, SpawnError, Stage, ToolServer,
    WorkerModels,
};
use crate::event::{AgentEvent, NoticeLevel, RateLimit};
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

    /// The CLI as an agent for `spec` is started. Its tool servers are not on this command
    /// line, which every user of the machine can read, nor in its environment: they are said
    /// over its input when the conversation is opened.
    fn command(&self, spec: &AgentSpec) -> Command {
        let mut command = self.server();
        if let Some(effort) = spec.effort.as_deref().filter(|e| !e.trim().is_empty()) {
            // As a setting rather than with each turn, so that it holds however the
            // conversation is opened: new, continued or copied.
            command.args([
                "-c",
                &format!("model_reasoning_effort={}", toml_string(effort.trim())),
            ]);
        }
        if spec.fast {
            command.args(["-c", "service_tier=\"fast\""]);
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
            crate::raise::closing().replace('"', "'")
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

    fn permission_switch(&self, _from: PermissionMode, to: PermissionMode) -> PermissionSwitch {
        // A turn under way keeps the sandbox it began in, but what it then asks is allowed
        // without the person once the setting is to ask for nothing.
        match to {
            PermissionMode::Bypass => PermissionSwitch::Live,
            _ => PermissionSwitch::NextTurn,
        }
    }

    fn limits(&self) -> Option<Pin<Box<dyn Future<Output = Option<RateLimit>> + Send>>> {
        let mut command = self.server();
        Some(Box::pin(async move {
            let child = command.spawn().ok()?;
            timeout(DESCRIBE_DEADLINE, ask_limits(child)).await.ok()?
        }))
    }

    fn takes_servers(&self) -> bool {
        true
    }

    // Codex hands the model every tool of every server, however many: 329 of 329 (0.173.0).
    // None is lost, but each is paid for in every turn.
    fn looks_tools_up(&self) -> bool {
        true
    }

    fn check_servers(
        &self,
        servers: &[ToolServer],
        cwd: &Path,
    ) -> Option<Pin<Box<dyn Future<Output = Vec<ServerReport>> + Send>>> {
        let mut command = self.server();
        // What it logs as it goes is not read here, and unread it would fill up and stop it.
        command.current_dir(cwd).stderr(Stdio::null());
        // Nothing of a server is on the command line: it is said over the CLI's input.
        let settings = decode::ServerSettings::of(servers, false);
        let names: Vec<String> = servers.iter().map(|server| server.name.clone()).collect();
        let cwd = cwd.display().to_string();
        Some(Box::pin(async move {
            let found = match command.spawn() {
                Ok(child) => try_servers(child, &names, settings, cwd).await,
                Err(error) => Err(format!("Codex could not be started: {error}")),
            };
            names
                .into_iter()
                .map(|name| match &found {
                    Ok(found) => found.report(name),
                    Err(why) => ServerReport {
                        name,
                        tools: Vec::new(),
                        problem: Some(why.clone()),
                    },
                })
                .collect()
        }))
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

/// How long the CLI gets to reach the servers it is asked to try. A server run through a
/// package runner may have to be fetched first.
const CHECK_DEADLINE: Duration = Duration::from_secs(45);

/// What an app server said of the tool servers it was asked to try.
#[derive(Default)]
struct Tried {
    /// How each one's start ended, by name: `None` for one that started, else why it did not.
    started: Vec<(String, Option<String>)>,
    /// What it lists of every server it has, once they have started.
    listed: Vec<Value>,
}

impl Tried {
    fn report(&self, name: String) -> ServerReport {
        let failed = |problem: String| ServerReport {
            name: name.clone(),
            tools: Vec::new(),
            problem: Some(problem),
        };
        let listed = self
            .listed
            .iter()
            .find(|server| server["name"] == name.as_str());
        let wants_sign_in = listed.is_some_and(|server| {
            server["runtimeStatus"] == "authenticationRequired"
                || server["authStatus"] == "notLoggedIn"
        });
        match self.started.iter().find(|(started, _)| *started == name) {
            _ if wants_sign_in => failed(
                "It wants signing in to in a browser, which cannot be done from Arbor yet. If \
                 it takes a key instead, give it one."
                    .to_owned(),
            ),
            Some((_, Some(why))) => failed(why.clone()),
            None => failed("It had not answered when Codex stopped waiting.".to_owned()),
            Some((_, None)) => {
                // Tools are listed by name; older releases gave a list of them instead.
                let tools = match listed.map(|server| &server["tools"]) {
                    Some(Value::Object(tools)) => tools.keys().cloned().collect(),
                    Some(Value::Array(tools)) => tools
                        .iter()
                        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                };
                ServerReport {
                    name,
                    tools,
                    problem: None,
                }
            }
        }
    }
}

/// Have a freshly started app server open a conversation with the tool servers in `settings`
/// and nothing to do, watch them start, ask once what tools they have, and let it go. Says why
/// not if it would not open one at all.
async fn try_servers(
    mut child: Child,
    names: &[String],
    settings: decode::ServerSettings,
    cwd: String,
) -> Result<Tried, String> {
    let quiet = || "Codex stopped answering.".to_owned();
    let mut stdin = child.stdin.take().ok_or_else(quiet)?;
    let mut lines = BufReader::new(child.stdout.take().ok_or_else(quiet)?).lines();
    let mut tried = Tried::default();
    let mut talk = Talk {
        stdin: &mut stdin,
        lines: &mut lines,
        names,
        next: 0,
    };

    // Opening a conversation is what starts the servers. It is never kept, and nothing is
    // asked in it.
    let deadline = tokio::time::Instant::now() + CHECK_DEADLINE;
    let opened = tokio::time::timeout_at(deadline, async {
        let hello = json!({ "clientInfo": { "name": "arbor", "title": "Arbor", "version": env!("CARGO_PKG_VERSION") } });
        talk.ask("initialize", hello, &mut tried).await?;
        talk.say(json!({ "method": "initialized" })).await?;
        let start = json!({
            "cwd": cwd,
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "ephemeral": true,
            "config": { "mcp_servers": settings.0 },
        });
        let opened = talk.ask("thread/start", start, &mut tried).await?;
        Ok::<Value, String>(opened["thread"]["id"].clone())
    })
    .await
    .unwrap_or_else(|_| Err("Codex did not open a conversation in time.".to_owned()));

    let outcome = match opened {
        Ok(thread) => {
            // Until each has started or failed to, or time is up: whatever has not by then is
            // reported as not answering.
            let _ = tokio::time::timeout_at(deadline, talk.until_started(&mut tried)).await;
            // Asked once, and given a little while of its own: it is what says which tools.
            let list = talk.ask(
                "mcpServerStatus/list",
                json!({ "threadId": thread }),
                &mut tried,
            );
            if let Ok(Ok(listed)) = timeout(LIST_DEADLINE, list).await {
                tried.listed = listed["data"].as_array().cloned().unwrap_or_default();
            }
            Ok(tried)
        }
        Err(why) => Err(why),
    };
    drop(stdin);
    terminate(&mut child).await;
    outcome
}

/// How long the app server gets to list what its servers offer, once they have started.
const LIST_DEADLINE: Duration = Duration::from_secs(15);

/// One side of a conversation with an app server that is trying tool servers.
struct Talk<'a> {
    stdin: &'a mut ChildStdin,
    lines: &'a mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    /// The servers being tried, by name.
    names: &'a [String],
    next: u64,
}

impl Talk<'_> {
    async fn say(&mut self, message: Value) -> Result<(), String> {
        write_line(self.stdin, &message)
            .await
            .map_err(|_| "Codex stopped answering.".to_owned())
    }

    /// The next thing the app server says, with how any server's start ended noted in `tried`.
    async fn hear(&mut self, tried: &mut Tried) -> Result<Value, String> {
        loop {
            let line = match self.lines.next_line().await {
                Ok(Some(line)) => line,
                _ => return Err("Codex stopped answering.".to_owned()),
            };
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                note_start(&message, self.names, tried);
                return Ok(message);
            }
        }
    }

    /// Ask for `method` and return its result, or why it was refused.
    async fn ask(
        &mut self,
        method: &str,
        params: Value,
        tried: &mut Tried,
    ) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.say(json!({ "id": id, "method": method, "params": params }))
            .await?;
        loop {
            let message = self.hear(tried).await?;
            if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
                return match message["error"]["message"].as_str() {
                    Some(why) => Err(why.trim().to_owned()),
                    None => Ok(message["result"].clone()),
                };
            }
        }
    }

    /// Listen until every server being tried has started or failed to.
    async fn until_started(&mut self, tried: &mut Tried) {
        let started = |tried: &Tried| {
            self.names
                .iter()
                .all(|name| tried.started.iter().any(|(started, _)| started == name))
        };
        while !started(tried) {
            if self.hear(tried).await.is_err() {
                return;
            }
        }
    }
}

/// If `message` is the app server saying how the start of one of the servers called `names`
/// ended, keep that.
fn note_start(message: &Value, names: &[String], tried: &mut Tried) {
    if message["method"] != "mcpServer/startupStatus/updated" {
        return;
    }
    let params = &message["params"];
    let Some(name) = params["name"]
        .as_str()
        .filter(|name| names.iter().any(|known| known == name))
    else {
        return;
    };
    let ended = match params["status"].as_str() {
        Some("ready") => None,
        Some("failed") => Some(match params["error"].as_str().map(str::trim) {
            Some(why) if why.contains("No such file or directory") => {
                "Its command was not found on this computer.".to_owned()
            }
            Some(why) if !why.is_empty() => why.to_owned(),
            _ => "It could not be started.".to_owned(),
        }),
        Some("cancelled") => Some("Codex gave up starting it.".to_owned()),
        _ => return,
    };
    tried.started.retain(|(started, _)| started != name);
    tried.started.push((name.to_owned(), ended));
}

/// Ask a freshly started app server how much of the subscription is used, and let it go. No
/// conversation is opened for it.
async fn ask_limits(mut child: Child) -> Option<RateLimit> {
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    let mut talk = Talk {
        stdin: &mut stdin,
        lines: &mut lines,
        names: &[],
        next: 0,
    };
    let mut tried = Tried::default();
    let asked = async {
        let hello = json!({ "clientInfo": { "name": "arbor", "title": "Arbor", "version": env!("CARGO_PKG_VERSION") } });
        talk.ask("initialize", hello, &mut tried).await?;
        talk.say(json!({ "method": "initialized" })).await?;
        talk.ask("account/rateLimits/read", Value::Null, &mut tried).await
    }
    .await;
    drop(stdin);
    terminate(&mut child).await;
    decode::limits_from(&asked.ok()?["rateLimits"])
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

    let mut listed_models = Vec::new();
    let mut cursor = Value::Null;
    // A handful of pages is plenty; the loop only guards against a server that never ends.
    for page in 0..10 {
        // Codex keeps some of an account's models out of its own picker. They run all the
        // same, so they are asked for too: the person chooses from everything they have.
        let listed = answer(
            &mut stdin,
            3 + page,
            "model/list",
            json!({ "cursor": cursor, "includeHidden": true }),
        )
        .await;
        // A CLI too old to list its models can still run agents on its default.
        let Some(listed) = listed.filter(|listed| listed.is_object()) else {
            break;
        };
        listed_models.extend(listed["data"].as_array().into_iter().flatten().cloned());
        cursor = listed["nextCursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    // What the person's own Codex settings start it on, which is what an agent given no model
    // gets. A CLI too old to say leaves the list's own default standing, and one that says
    // nothing at all is not waited on for long: everything else is known by now.
    let settings = timeout(
        SETTINGS_DEADLINE,
        answer(&mut stdin, 20, "config/read", json!({})),
    )
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    let models = models_from(
        &listed_models,
        settings["config"]["model"].as_str(),
        settings["config"]["model_reasoning_effort"].as_str(),
    );
    drop(stdin);
    terminate(&mut child).await;
    Some(Found {
        version,
        account,
        models,
    })
}

/// How long the CLI gets to say what its settings are, once it has said everything else.
const SETTINGS_DEADLINE: Duration = Duration::from_secs(3);

/// The model Codex asks whether a command may run. It is no model to build with.
const APPROVAL_REVIEWER: &str = "codex-auto-review";

/// The models to choose between, from the entries of `model/list`: the ones Codex shows in
/// its own picker first, in its order, then the ones it keeps out of it.
///
/// `set_model` and `set_effort` are what the person's Codex settings name, if they name any.
/// An agent asked for no model starts on those rather than on what the list calls its default,
/// so they are what is marked as the default here: saying one model and running another is
/// worse than saying nothing.
fn models_from(
    listed: &[Value],
    set_model: Option<&str>,
    set_effort: Option<&str>,
) -> Vec<ModelChoice> {
    let id_of = |model: &Value| {
        model["id"]
            .as_str()
            .or(model["model"].as_str())
            .map(str::to_owned)
    };
    // A model the settings name that the account does not have is not what Codex runs: it
    // falls back to the list's default.
    let set_model = set_model.map(str::trim).filter(|set| {
        listed
            .iter()
            .any(|model| id_of(model).as_deref() == Some(*set))
    });
    let set_effort = set_effort.map(str::trim).filter(|set| !set.is_empty());
    let mut shown = Vec::new();
    let mut kept_back = Vec::new();
    for model in listed {
        let Some(id) = model["id"].as_str().or(model["model"].as_str()) else {
            continue;
        };
        if id == APPROVAL_REVIEWER {
            continue;
        }
        let hidden = model["hidden"].as_bool().unwrap_or(false);
        let choice = ModelChoice {
            id: id.to_owned(),
            label: match str_field(&model["displayName"]) {
                "" => id.to_owned(),
                name => name.to_owned(),
            },
            note: model["description"].as_str().map(str::to_owned),
            default: match set_model {
                Some(set) => set == id,
                // Only a model Codex shows can be the one it starts on by itself.
                None => !hidden && model["isDefault"].as_bool().unwrap_or(false),
            },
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
            // Codex lists fast mode as the tier "priority", which its setting calls "fast".
            // The field it listed speeds in before has it by that name.
            fast: model["serviceTiers"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|tier| matches!(tier["id"].as_str(), Some("priority" | "fast")))
                || model["additionalSpeedTiers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|tier| tier == "fast"),
        };
        // The level the settings name is the one used when none is asked for, on any model
        // that takes it.
        let choice = match set_effort {
            Some(set) if choice.efforts.iter().any(|level| level == set) => ModelChoice {
                default_effort: Some(set.to_owned()),
                ..choice
            },
            _ => choice,
        };
        if hidden {
            kept_back.push(choice);
        } else {
            shown.push(choice);
        }
    }
    shown.extend(kept_back);
    shown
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
    // What Codex and its servers say in their own words can quote a server's address, key and
    // all: it is cut back to the site before anything is shown or kept.
    let addresses = decoder.addresses().clone();

    decoder.start(&mut out);
    'session: loop {
        for reply in out.replies.drain(..) {
            if write_line(&mut stdin, &reply).await.is_err() {
                break 'session;
            }
        }
        for event in out.events.drain(..) {
            if events.send(addresses.hide_in(event)).is_err() {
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
        let _ = events.send(addresses.hide_in(event));
    }
    if !stopping {
        let mut text = "Codex stopped by itself.".to_owned();
        for line in &last_errors {
            text.push('\n');
            text.push_str(line);
        }
        let _ = events.send(addresses.hide_in(AgentEvent::Notice {
            level: NoticeLevel::Error,
            text,
        }));
    }
    let _ = events.send(AgentEvent::Exited { code });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ToolServer;
    use crate::process::STDERR_KEPT;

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

    fn servers() -> Vec<ToolServer> {
        use crate::agent::Transport;
        vec![
            ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "s3cret-token", 150),
            // One the person set up at a web address, to be asked about first.
            ToolServer {
                name: "linear".into(),
                transport: Transport::Http {
                    url: "https://mcp.example.com/mcp".into(),
                    headers: vec![("X-Api-Key".into(), "h3ader-key".into())],
                },
                trusted: false,
                call_timeout_secs: 60,
            },
            // And one run as a command, which they said need not be asked about.
            ToolServer {
                name: "notes".into(),
                transport: Transport::Command {
                    program: "notes-server".into(),
                    args: vec!["--root".into(), "/home/me/notes".into()],
                    env: vec![("NOTES_KEY".into(), "env-k3y".into())],
                },
                trusted: true,
                call_timeout_secs: 60,
            },
        ]
    }

    #[test]
    fn tool_servers_are_neither_on_the_command_line_nor_in_the_environment() {
        let spec = AgentSpec {
            tool_servers: servers(),
            ..AgentSpec::new("/work")
        };
        let codex = Codex::default();
        let command = codex.command(&spec);
        // They are said over the CLI's input when the conversation is opened.
        assert_eq!(args(&command), ["app-server"]);
        assert_eq!(command.as_std().get_envs().count(), 0);

        let opening = codex.opening(&spec);
        assert_eq!(
            Value::Object(opening.servers.0.clone()),
            json!({
                "arbor": {
                    "url": "http://127.0.0.1:4000/mcp",
                    "http_headers": { "Authorization": "Bearer s3cret-token" },
                    "tool_timeout_sec": 180,
                    "startup_timeout_sec": 30,
                    "default_tools_approval_mode": "approve",
                },
                "linear": {
                    "url": "https://mcp.example.com/mcp",
                    "http_headers": { "X-Api-Key": "h3ader-key" },
                    "tool_timeout_sec": 90,
                    "startup_timeout_sec": 30,
                    // Codex asks before any tool the server does not mark as only reading.
                    "default_tools_approval_mode": "writes",
                },
                "notes": {
                    "command": "notes-server",
                    "args": ["--root", "/home/me/notes"],
                    "env": { "NOTES_KEY": "env-k3y" },
                    "tool_timeout_sec": 90,
                    "startup_timeout_sec": 30,
                    "default_tools_approval_mode": "approve",
                },
            })
        );
        assert_eq!(opening.trusted_servers, ["arbor", "notes"]);
        // What they are sent is not in anything that gets printed.
        let printed = format!("{opening:?}");
        assert!(
            !printed.contains("k3y") && !printed.contains("s3cret"),
            "{printed}"
        );
        assert!(printed.contains("linear"), "{printed}");

        // An agent that asks nothing of anyone would be refused every tool it had to ask
        // about, so for it they are all approved ahead of time.
        let never_asks = AgentSpec {
            permission_mode: crate::agent::PermissionMode::Bypass,
            ..spec
        };
        let opening = codex.opening(&never_asks);
        assert_eq!(
            opening.servers.0["linear"]["default_tools_approval_mode"],
            "approve"
        );
    }

    #[test]
    fn what_codex_says_of_the_servers_it_tried_becomes_a_report_for_each() {
        let names = [
            "linear".to_owned(),
            "notes".to_owned(),
            "slow".to_owned(),
            "locked".to_owned(),
        ];
        let mut tried = Tried::default();
        let started = |name: &str, status: &str, error: Value| {
            json!({ "method": "mcpServer/startupStatus/updated",
                    "params": { "name": name, "status": status, "error": error } })
        };
        for message in [
            started("linear", "starting", Value::Null),
            started("linear", "ready", Value::Null),
            started(
                "notes",
                "failed",
                json!("MCP startup failed: No such file or directory (os error 2)"),
            ),
            started("locked", "ready", Value::Null),
            // A server of the person's own Codex settings, which nobody asked about.
            started("node_repl", "failed", json!("boom")),
            json!({ "method": "thread/started", "params": {} }),
        ] {
            note_start(&message, &names, &mut tried);
        }
        tried.listed = vec![
            json!({ "name": "linear", "runtimeStatus": "connected", "authStatus": "bearerToken",
                    "tools": { "list_issues": {}, "create_issue": {} } }),
            json!({ "name": "locked", "runtimeStatus": "authenticationRequired",
                    "authStatus": "notLoggedIn", "tools": {} }),
        ];

        let linear = tried.report("linear".into());
        assert_eq!(linear.problem, None);
        assert_eq!(linear.tools, ["create_issue", "list_issues"]);
        let problem = |tried: &Tried, name: &str| tried.report(name.into()).problem.unwrap();
        assert_eq!(
            problem(&tried, "notes"),
            "Its command was not found on this computer."
        );
        assert!(problem(&tried, "slow").contains("had not answered"));
        assert!(problem(&tried, "locked").contains("signing in"));
        assert_eq!(tried.started.len(), 3, "{:?}", tried.started);

        // Failing after having started is what counts, and the reason is Codex's own.
        note_start(
            &started("linear", "failed", json!(" HTTP 401 ")),
            &names,
            &mut tried,
        );
        assert_eq!(problem(&tried, "linear"), "HTTP 401");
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
                runs_on: None,
            },
            Role {
                name: "builder".into(),
                description: "Makes the change.".into(),
                instructions: String::new(),
                model: None,
                effort: None,
                runs_on: None,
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
        assert!(
            brief.contains("word for word: \"If a task turns out to be more"),
            "{brief}"
        );
        assert!(
            brief.contains("Begin your answer with the line 'Needs more:'"),
            "{brief}"
        );
        assert!(
            brief.contains("a higher reasoning_effort or a more capable model"),
            "{brief}"
        );
        assert!(
            !brief.contains("The models there are"),
            "none are known here"
        );
        let models = [ModelChoice {
            id: "gpt-big".into(),
            label: "GPT Big".into(),
            note: None,
            default: true,
            delegates: true,
            resolved: None,
            efforts: vec!["low".into(), "high".into()],
            default_effort: None,
            fast: false,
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
            runs_on: None,
        };
        // A worker's is passed on by the architect when it starts one.
        let brief = architect_brief(std::slice::from_ref(&worker), &[], None).unwrap();
        assert!(brief.contains("- reasoning_effort: the effort given for that worker"));
        assert!(
            brief.contains(
                "\n- `checker`: Checks.\n  model: `gpt-small`\n  reasoning_effort: `low`\n"
            )
        );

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
                .all(|arg| !arg.contains("reasoning_effort") && !arg.contains("service_tier"))
        );
        // So is fast mode, asked for only when chosen.
        let spec = AgentSpec {
            fast: true,
            ..AgentSpec::new("/work")
        };
        assert!(
            args(&spec)
                .windows(2)
                .any(|pair| pair == ["-c", "service_tier=\"fast\""])
        );

        // A plan names workers the way their tasks are named, so the two can be matched up.
        let stages = [crate::agent::Stage {
            name: "Check".into(),
            workers: vec!["checker".into()],
            back_to: None,
            max_rounds: 3,
            closing: false,
            at: None,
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
        let second = Codex::default()
            .another("codex-2", "Codex 2", &home)
            .unwrap();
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

    #[test]
    fn models_codex_keeps_out_of_its_picker_are_offered_after_the_ones_it_shows() {
        let effort = |level: &str| json!({ "reasoningEffort": level });
        let listed = [
            json!({ "id": "gpt-reserve", "displayName": "GPT-Reserve", "hidden": true, "multiAgentVersion": "v1" }),
            json!({
                "id": "gpt-6-luna", "displayName": "GPT-6-Luna", "hidden": false, "isDefault": true,
                "description": "Fast and affordable model for easier tasks.",
                "multiAgentVersion": "v2", "defaultReasoningEffort": "medium",
                "supportedReasoningEfforts": [effort("low"), effort("medium")],
            }),
            json!({
                "id": "gpt-5.6-terra", "hidden": true, "multiAgentVersion": "v2",
                "serviceTiers": [{ "id": "priority", "name": "Fast", "description": "1.5x speed" }],
                "additionalSpeedTiers": ["fast"], "defaultServiceTier": null,
            }),
            json!({ "id": "codex-auto-review", "displayName": "Codex Auto Review", "hidden": true }),
        ];
        let models = models_from(&listed, None, None);
        let seen: Vec<(&str, &str, bool, bool)> = models
            .iter()
            .map(|model| {
                (
                    model.id.as_str(),
                    model.label.as_str(),
                    model.default,
                    model.delegates,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("gpt-6-luna", "GPT-6-Luna", true, true),
                ("gpt-reserve", "GPT-Reserve", false, false),
                ("gpt-5.6-terra", "gpt-5.6-terra", false, true),
            ]
        );
        assert_eq!(models[0].efforts, ["low", "medium"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        let fast: Vec<bool> = models.iter().map(|model| model.fast).collect();
        assert_eq!(fast, [false, false, true]);
        // A Codex that lists fast mode only among its extra speeds is believed too.
        let older = json!({ "id": "gpt-old", "additionalSpeedTiers": ["fast"] });
        assert!(models_from(&[older], None, None)[0].fast);

        // The model and level the person's Codex settings name are what an agent asked for
        // neither runs on, so they are the defaults, whatever the list calls its own.
        let usual = |models: &[ModelChoice]| -> Vec<String> {
            let usual = models.iter().filter(|model| model.default);
            usual.map(|model| model.id.clone()).collect()
        };
        let set = models_from(&listed, Some("gpt-5.6-terra"), Some("low"));
        assert_eq!(usual(&set), ["gpt-5.6-terra"]);
        assert_eq!(set[0].default_effort.as_deref(), Some("low"));
        assert_eq!(set[2].default_effort, None, "it does not take that level");
        // Settings that name a model the account does not have, or a level the model does not
        // take, change nothing: Codex falls back to its own.
        let absent = models_from(&listed, Some("gpt-6-astra"), Some("xhigh"));
        assert_eq!(usual(&absent), ["gpt-6-luna"]);
        assert_eq!(absent[0].default_effort.as_deref(), Some("medium"));
    }
}
