//! The Codex app server's protocol, as a pure state machine.
//!
//! `codex app-server` speaks JSON-RPC over stdin and stdout, one message per line. A session
//! there is a *thread*, work on it happens in *turns*, and everything a turn produces is an
//! *item*. Sub-agents are threads of their own on the same connection, so every message says
//! which thread it is about.
//!
//! [`Decoder::line`] turns one line from the server into [`AgentEvent`]s and into the lines to
//! write back, and [`Decoder::command`] does the same for an [`AgentCommand`]. Nothing here does
//! I/O, so the whole protocol is testable from captured output.
//!
//! The protocol grows between Codex releases, so everything is read leniently from
//! `serde_json::Value` and anything unrecognised is skipped.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::agent::{
    Addresses, AgentCommand, AgentSpec, PermissionMode, Prompt, ToolServer, Transport,
};
use crate::event::{
    AgentEvent, Auth, NoticeLevel, PermissionRequest, RateLimit, RateWindow, SessionInfo,
    SubagentOutcome, TextKind, TurnOutcome, TurnSummary,
};
use crate::wire::{
    MAX_SUMMARY_CHARS, clip, display_name, notice, owned, prefixed, relative, str_of,
    truncate_chars,
};

#[derive(Debug, Default)]
pub(crate) struct Output {
    pub events: Vec<AgentEvent>,
    /// JSON values to write to the server's stdin, one per line.
    pub replies: Vec<Value>,
    /// The session cannot go on: stop the process.
    pub close: bool,
}

/// What a session is opened with. Everything the decoder needs from an [`AgentSpec`].
#[derive(Debug, Clone)]
pub(crate) struct Opening {
    pub cwd: String,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    /// Sent as developer instructions when a new conversation starts.
    pub instructions: Option<String>,
    pub resume: Option<String>,
    pub fork: bool,
    pub ephemeral: bool,
    /// The team's roles, each as (how its name appears in a task name, its name).
    pub roles: Vec<(String, String)>,
    /// The tool servers the agent is given, as the CLI's own settings write them.
    pub servers: ServerSettings,
    /// Those of them whose tools need no one's approval: the application's own, and any the
    /// person said need not be asked about.
    pub trusted_servers: Vec<String>,
    /// Where those servers are, to be kept out of what is shown of the agent's work.
    pub addresses: Addresses,
    /// Refuse to run on anything but a ChatGPT login.
    pub subscription_only: bool,
}

/// Tool servers as Codex's settings write them: what goes under `mcp_servers`, by name. It is
/// said over the CLI's input when a conversation is opened, never on its command line, since
/// it holds what each server is sent: keys and all.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct ServerSettings(pub serde_json::Map<String, Value>);

impl ServerSettings {
    /// `servers` in Codex's words. With `never_asks`, as for an agent that asks nothing of
    /// anyone, their tools are all approved ahead of time: otherwise Codex refuses a tool it
    /// would have had to ask about.
    pub fn of(servers: &[ToolServer], never_asks: bool) -> Self {
        let pairs = |pairs: &[(String, String)]| -> serde_json::Map<String, Value> {
            pairs
                .iter()
                .map(|(name, value)| (name.clone(), value.clone().into()))
                .collect()
        };
        let settings = servers.iter().map(|server| {
            let mut settings = match &server.transport {
                Transport::Http { url, headers } => {
                    json!({ "url": url, "http_headers": pairs(headers) })
                }
                Transport::Command { program, args, env } => {
                    json!({ "command": program, "args": args, "env": pairs(env) })
                }
            };
            settings["tool_timeout_sec"] = (server.call_timeout_secs + 30).into();
            // Codex gives a server ten seconds to start, which one that has to be fetched
            // first does not always manage.
            settings["startup_timeout_sec"] = STARTUP_SECS.into();
            // Otherwise it asks before any tool the server does not mark as only reading.
            settings["default_tools_approval_mode"] = if server.trusted || never_asks {
                "approve"
            } else {
                "writes"
            }
            .into();
            (server.name.clone(), settings)
        });
        Self(settings.collect())
    }
}

/// Never what the servers are sent.
impl std::fmt::Debug for ServerSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}

/// How long a tool server gets to start, in seconds.
const STARTUP_SECS: u64 = 30;

impl Opening {
    pub fn new(spec: &AgentSpec, instructions: Option<String>, subscription_only: bool) -> Self {
        Self {
            cwd: spec.cwd.display().to_string(),
            model: spec.model.clone(),
            permission_mode: spec.permission_mode,
            instructions,
            resume: spec.resume.clone(),
            fork: spec.fork,
            ephemeral: spec.ephemeral,
            roles: spec
                .team
                .iter()
                .map(|role| (task_prefix(&role.name), role.name.clone()))
                .collect(),
            servers: ServerSettings::of(
                &spec.tool_servers,
                spec.permission_mode == PermissionMode::Bypass,
            ),
            trusted_servers: spec
                .tool_servers
                .iter()
                .filter(|server| server.trusted)
                .map(|server| server.name.clone())
                .collect(),
            addresses: Addresses::of(&spec.tool_servers),
            subscription_only,
        }
    }
}

/// How a role's name appears at the start of a task name. Codex allows only lowercase letters,
/// digits and underscores there.
pub(crate) fn task_prefix(role: &str) -> String {
    role.chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9') => c,
            _ => '_',
        })
        .collect()
}

/// How Codex's two settings express one of ours: (approval policy, sandbox).
///
/// The sandbox is what keeps an agent from changing things; the approval policy decides whether
/// it may ask to step outside it.
fn policy(mode: PermissionMode) -> (&'static str, &'static str) {
    match mode {
        // May look at anything; every change, and every command that makes one, is asked for.
        PermissionMode::Default => ("on-request", "read-only"),
        // May change the folder it works in; anything beyond it is asked for.
        PermissionMode::AcceptEdits => ("on-request", "workspace-write"),
        // May change nothing, and has nobody to ask.
        PermissionMode::Plan => ("never", "read-only"),
        PermissionMode::Bypass => ("never", "danger-full-access"),
    }
}

/// The same sandbox as a conversation is opened with, in the words a turn takes it in.
fn sandbox_policy(sandbox: &str) -> Value {
    json!({ "type": match sandbox {
        "workspace-write" => "workspaceWrite",
        "danger-full-access" => "dangerFullAccess",
        _ => "readOnly",
    } })
}

/// A request of ours the server has yet to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    Initialize,
    Account,
    Open,
    Turn,
    /// Which commands a stopped thread still has running. `items` are the ones its turn was in
    /// the middle of, which stopping it was meant to stop.
    Terminals {
        thread: String,
        items: Vec<String>,
    },
    /// Nothing to do with the answer.
    Other,
}

#[derive(Debug, Default)]
struct Thread {
    /// `None` for the agent the person talks to; for a sub-agent, what it is called.
    sub: Option<Sub>,
    /// The turn it is working on.
    turn: Option<String>,
    /// Tokens used so far, as last reported.
    input: u64,
    output: u64,
    /// What those were when the current turn began.
    input_before: u64,
    output_before: u64,
    /// How much of what was read came back from the cache, and how much had by the turn's start.
    cached: u64,
    cached_before: u64,
    tool_uses: u64,
    /// The latest call to a tool server, which an approval that follows is about.
    last_tool_server_call: Option<String>,
}

#[derive(Debug)]
struct Sub {
    title: String,
    working: bool,
}

/// A request from the server that someone has yet to answer.
#[derive(Debug)]
struct Asked {
    /// The id to answer with, exactly as it came.
    id: Value,
    kind: AskedKind,
    thread: String,
}

#[derive(Debug)]
enum AskedKind {
    Command,
    FileChange,
    /// A tool server's own prompt, which Codex uses to ask before calling one of its tools.
    Elicitation,
    /// The agent wants more access. Holds what it asked for, which is what granting returns.
    Permissions(Value),
}

impl AskedKind {
    /// What Codex is answered with.
    fn answer(self, allow: bool) -> Value {
        match self {
            Self::Command | Self::FileChange => {
                json!({ "decision": if allow { "accept" } else { "decline" } })
            }
            Self::Elicitation if allow => json!({ "action": "accept", "content": {} }),
            Self::Elicitation => json!({ "action": "decline" }),
            Self::Permissions(wanted) => json!({
                "permissions": if allow { wanted } else { json!({}) },
                "scope": "turn",
            }),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Decoder {
    opening: Opening,
    next_id: u64,
    pending: HashMap<u64, Sent>,
    /// The conversation's thread, once it is open.
    root: Option<String>,
    threads: HashMap<String, Thread>,
    /// Messages that arrived before the conversation was open.
    queued: Vec<Prompt>,
    /// A turn has been asked for or is under way, and `TurnStarted` has been said.
    running: bool,
    /// An interrupt arrived before the turn it was meant for was known.
    interrupt_wanted: bool,
    requests: HashMap<String, Asked>,
    /// Tool items that started and have not finished, and the thread each is on.
    open_tools: HashMap<String, String>,
    /// Those of them that are commands.
    running_commands: HashSet<String>,
    /// Threads whose turn the person asked to stop.
    stopping: HashSet<String>,
    /// Said once, if Codex cannot be asked to end the commands a stopped turn was running.
    warned_about_commands: bool,
    /// What each file change would do, for showing to whoever approves it.
    changes: HashMap<String, String>,
    auth: Auth,
    version: Option<String>,
    dead: bool,
    /// What the agent may do was changed since the conversation was opened, so each turn says
    /// it over.
    repermitted: bool,
}

impl Decoder {
    pub fn new(opening: Opening) -> Self {
        Self {
            opening,
            next_id: 0,
            pending: HashMap::new(),
            root: None,
            threads: HashMap::new(),
            queued: Vec::new(),
            running: false,
            interrupt_wanted: false,
            requests: HashMap::new(),
            open_tools: HashMap::new(),
            running_commands: HashSet::new(),
            stopping: HashSet::new(),
            warned_about_commands: false,
            changes: HashMap::new(),
            auth: Auth::Unknown,
            version: None,
            dead: false,
            repermitted: false,
        }
    }

    /// Where the servers this agent was given are.
    pub fn addresses(&self) -> &Addresses {
        &self.opening.addresses
    }

    /// Say hello. The server answers nothing else until this is done.
    pub fn start(&mut self, out: &mut Output) {
        self.request(
            Sent::Initialize,
            "initialize",
            json!({
                "clientInfo": {
                    "name": "arbor",
                    "title": "Arbor",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                // For the one request outside the stable protocol that is needed here: ending
                // the commands of a turn that was stopped.
                "capabilities": { "experimentalApi": true },
            }),
            out,
        );
    }

    pub fn line(&mut self, line: &str, out: &mut Output) {
        let line = line.trim();
        if line.is_empty() || self.dead {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            // Not protocol: the CLI printing a plain message, usually an error.
            out.events.push(notice(NoticeLevel::Warn, line));
            return;
        };
        match (v["method"].as_str(), v["id"].is_null()) {
            (Some(method), false) => self.asked(method, &v["id"], &v["params"], out),
            (Some(method), true) => self.told(method, &v["params"], out),
            (None, false) => self.answered(&v, out),
            (None, true) => {}
        }
    }

    pub fn command(&mut self, command: AgentCommand, out: &mut Output) {
        if self.dead {
            return;
        }
        match command {
            AgentCommand::Prompt(prompt) => {
                if !self.running {
                    self.running = true;
                    out.events.push(AgentEvent::TurnStarted);
                }
                match self.root.clone() {
                    Some(root) => self.send_message(&root, &prompt, out),
                    None => self.queued.push(prompt),
                }
            }
            AgentCommand::Interrupt => {
                // Stopping the agent the person talks to leaves its sub-agents running, so each
                // one that is working is stopped too.
                let mut active: Vec<(String, String)> = self
                    .threads
                    .iter()
                    .filter_map(|(thread, state)| Some((thread.clone(), state.turn.clone()?)))
                    .collect();
                active.sort();
                if active.is_empty() {
                    // Asked for but not begun: stop it as soon as it has an id to stop it by.
                    self.interrupt_wanted = self.running;
                }
                for (thread, turn) in active {
                    self.interrupt(&thread, &turn, out);
                }
            }
            AgentCommand::Permission { id, allow } => {
                // Absent means the server already withdrew the request; answering would be noise.
                let Some(asked) = self.requests.remove(&id) else {
                    return;
                };
                out.replies
                    .push(json!({ "id": asked.id, "result": asked.kind.answer(allow) }));
            }
            // Codex takes its sandbox and whether it asks with a turn, so the change goes with
            // the next message. Until then a turn under way still asks as it did, and is
            // answered here once the setting is to ask for nothing.
            AgentCommand::SetPermissionMode(mode) => {
                self.opening.permission_mode = mode;
                self.repermitted = true;
            }
            // Not something this CLI can do to an agent that is running: the agent is
            // started again instead.
            AgentCommand::SetModel { .. } => {}
            AgentCommand::Shutdown => {}
        }
    }

    // ------------------------------------------------------------------ sending

    fn request(&mut self, sent: Sent, method: &str, params: Value, out: &mut Output) {
        self.next_id += 1;
        self.pending.insert(self.next_id, sent);
        out.replies
            .push(json!({ "id": self.next_id, "method": method, "params": params }));
    }

    /// A message for the agent. While a turn is under way Codex adds it to that turn; otherwise
    /// it begins one.
    fn send_message(&mut self, thread: &str, prompt: &Prompt, out: &mut Output) {
        let mut input = vec![json!({ "type": "text", "text": prompt.text })];
        // Codex reads an image from its file itself.
        input.extend(
            prompt
                .images
                .iter()
                .map(|image| json!({ "type": "localImage", "path": image.path })),
        );
        let mut params = json!({ "threadId": thread, "input": input });
        if self.repermitted {
            let (approval, sandbox) = policy(self.opening.permission_mode);
            params["approvalPolicy"] = approval.into();
            params["sandboxPolicy"] = sandbox_policy(sandbox);
        }
        self.request(Sent::Turn, "turn/start", params, out);
    }

    fn interrupt(&mut self, thread: &str, turn: &str, out: &mut Output) {
        self.stopping.insert(thread.to_owned());
        self.request(
            Sent::Other,
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
            out,
        );
    }

    /// The session cannot go on. Say why and ask for the process to be stopped.
    fn fatal(&mut self, text: impl AsRef<str>, out: &mut Output) {
        out.events.push(notice(NoticeLevel::Error, text.as_ref()));
        out.close = true;
        self.dead = true;
    }

    // ------------------------------------------------------------------ answers to our requests

    fn answered(&mut self, v: &Value, out: &mut Output) {
        let Some(sent) = v["id"].as_u64().and_then(|id| self.pending.remove(&id)) else {
            return;
        };
        if let Some(error) = v.get("error").filter(|error| !error.is_null()) {
            let why = match str_of(&error["message"]) {
                "" => "it gave no reason",
                message => message,
            };
            match sent {
                Sent::Initialize | Sent::Account => {
                    self.fatal(format!("Codex could not start: {why}."), out);
                }
                Sent::Open if self.opening.resume.is_some() => self.fatal(
                    format!("Codex could not reopen the earlier conversation: {why}."),
                    out,
                ),
                Sent::Open => {
                    self.fatal(format!("Codex could not start a conversation: {why}."), out);
                }
                Sent::Turn => {
                    out.events.push(notice(
                        NoticeLevel::Error,
                        &format!("Codex did not take that message: {why}."),
                    ));
                    // Nothing began, so nothing will say it ended.
                    let begun = self
                        .root
                        .as_ref()
                        .and_then(|root| self.threads.get(root))
                        .is_some_and(|thread| thread.turn.is_some());
                    if self.running && !begun {
                        self.running = false;
                        out.events.push(AgentEvent::TurnFinished(TurnSummary {
                            outcome: TurnOutcome::Failed(why.to_owned()),
                            duration_ms: None,
                            session_cost_usd: None,
                            input_tokens: 0,
                            output_tokens: 0,
                            cache_read_tokens: 0,
                        }));
                    }
                }
                Sent::Terminals { .. } => {
                    if !std::mem::replace(&mut self.warned_about_commands, true) {
                        out.events.push(notice(
                            NoticeLevel::Warn,
                            "This version of Codex could not be asked to end the command it was \
                             running when it was stopped, so that command may still be running. \
                             Stopping the agents ends it.",
                        ));
                    }
                }
                // Usually an interrupt for a turn that had just ended.
                Sent::Other => {}
            }
            return;
        }
        let result = &v["result"];
        match sent {
            Sent::Initialize => {
                // "arbor/0.172.0 (Ubuntu 24.4.0; x86_64) …"
                self.version = str_of(&result["userAgent"])
                    .split_once('/')
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .map(str::to_owned);
                out.replies.push(json!({ "method": "initialized" }));
                self.request(
                    Sent::Account,
                    "account/read",
                    json!({ "refreshToken": false }),
                    out,
                );
            }
            Sent::Account => self.account(result, out),
            Sent::Open => self.opened(result, out),
            Sent::Terminals { thread, items } => {
                // Codex leaves a stopped turn's commands running. End the ones it was in the
                // middle of; anything the agent had left running on purpose stays.
                let running: Vec<String> = result["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|terminal| items.iter().any(|item| terminal["itemId"] == **item))
                    .filter_map(|terminal| owned(&terminal["processId"]))
                    .collect();
                for process in running {
                    self.request(
                        Sent::Other,
                        "thread/backgroundTerminals/terminate",
                        json!({ "threadId": thread, "processId": process }),
                        out,
                    );
                }
            }
            Sent::Turn | Sent::Other => {}
        }
    }

    /// Who pays is decided by how the Codex CLI is logged in, so that is settled before any
    /// work is asked for.
    fn account(&mut self, result: &Value, out: &mut Output) {
        let account = &result["account"];
        // How it is logged in, as the interface names where an API key comes from, and as a
        // sentence for when that is not acceptable.
        let (auth, billed) = match account["type"].as_str() {
            Some("chatgpt") => (Auth::Login, None),
            Some("apiKey") => (
                Auth::ApiKey("the Codex CLI's own login".into()),
                Some("Codex is logged in with an OpenAI API key"),
            ),
            Some("amazonBedrock") => (
                Auth::ApiKey("Amazon Bedrock".into()),
                Some("Codex is set up to use Amazon Bedrock"),
            ),
            Some("gcp") => (
                Auth::ApiKey("Google Cloud".into()),
                Some("Codex is set up to use Google Cloud"),
            ),
            Some(other) => (
                Auth::ApiKey(other.to_owned()),
                Some("Codex is not logged in with a ChatGPT account"),
            ),
            None => (Auth::Unknown, None),
        };
        self.auth = auth;
        if account.is_null() && result["requiresOpenaiAuth"].as_bool().unwrap_or(false) {
            return self.fatal(
                "Codex is not signed in. Click Codex in the sidebar to sign in with your ChatGPT \
                 account, then start this again.",
                out,
            );
        }
        if self.opening.subscription_only
            && let Some(how) = billed
        {
            return self.fatal(
                format!(
                    "{how}, which is billed per token instead of using a ChatGPT subscription. \
                     Click Codex in the sidebar to sign in with ChatGPT, or allow API keys when \
                     starting Arbor."
                ),
                out,
            );
        }

        let opening = &self.opening;
        let (approval, sandbox) = policy(opening.permission_mode);
        let mut params = json!({
            "cwd": opening.cwd,
            "approvalPolicy": approval,
            "sandbox": sandbox,
        });
        if let Some(model) = &opening.model {
            params["model"] = model.clone().into();
        }
        // On top of the servers the person's own Codex settings name. Said however the
        // conversation is opened: servers belong to this run of it, not to the conversation.
        if !opening.servers.0.is_empty() {
            params["config"] = json!({ "mcp_servers": opening.servers.0 });
        }
        let method = match (&opening.resume, opening.fork) {
            (Some(thread), true) => {
                params["threadId"] = thread.clone().into();
                params["ephemeral"] = opening.ephemeral.into();
                params["excludeTurns"] = true.into();
                "thread/fork"
            }
            (Some(thread), false) => {
                params["threadId"] = thread.clone().into();
                params["excludeTurns"] = true.into();
                "thread/resume"
            }
            (None, _) => {
                if opening.ephemeral {
                    params["ephemeral"] = true.into();
                }
                // A conversation that is reopened or copied already carries these.
                if let Some(instructions) = &opening.instructions {
                    params["developerInstructions"] = instructions.clone().into();
                }
                "thread/start"
            }
        };
        self.request(Sent::Open, method, params, out);
    }

    fn opened(&mut self, result: &Value, out: &mut Output) {
        let Some(thread) = owned(&result["thread"]["id"]) else {
            return self.fatal("Codex did not say which conversation it opened.", out);
        };
        self.root = Some(thread.clone());
        self.threads.entry(thread.clone()).or_default();
        let (approval, sandbox) = policy(self.opening.permission_mode);
        out.events.push(AgentEvent::SessionStarted(SessionInfo {
            session_id: thread.clone(),
            model: owned(&result["model"]).or_else(|| self.opening.model.clone()),
            cwd: owned(&result["cwd"]).or_else(|| Some(self.opening.cwd.clone())),
            permission_mode: Some(format!("{sandbox}, approvals {approval}")),
            auth: self.auth.clone(),
            provider_version: self.version.clone(),
        }));
        for prompt in std::mem::take(&mut self.queued) {
            self.send_message(&thread, &prompt, out);
        }
    }

    // ------------------------------------------------------------------ what the server reports

    fn told(&mut self, method: &str, p: &Value, out: &mut Output) {
        match method {
            "turn/started" => self.turn_started(p, out),
            "turn/completed" => self.turn_completed(p, out),
            "item/started" => self.item_started(p, out),
            "item/completed" => self.item_completed(p, out),
            "item/agentMessage/delta" | "item/plan/delta" => {
                self.delta(p, TextKind::Assistant, str_of(&p["delta"]), out);
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.delta(p, TextKind::Reasoning, str_of(&p["delta"]), out);
            }
            // A reasoning summary can come in several parts, which read as paragraphs.
            "item/reasoning/summaryPartAdded" if p["summaryIndex"].as_u64().unwrap_or(0) > 0 => {
                self.delta(p, TextKind::Reasoning, "\n\n", out);
            }
            "turn/plan/updated" => {
                let doing = p["plan"].as_array().and_then(|steps| {
                    steps
                        .iter()
                        .find(|step| str_of(&step["status"]) == "inProgress")
                });
                if let Some(step) = doing.and_then(|step| owned(&step["step"])) {
                    self.doing(str_of(&p["threadId"]), step, out);
                }
            }
            "thread/tokenUsage/updated" => {
                let thread = str_of(&p["threadId"]).to_owned();
                let total = &p["tokenUsage"]["total"];
                let state = self.threads.entry(thread.clone()).or_default();
                state.input = total["inputTokens"].as_u64().unwrap_or(state.input);
                state.output = total["outputTokens"].as_u64().unwrap_or(state.output);
                state.cached = total["cachedInputTokens"].as_u64().unwrap_or(state.cached);
                if state.sub.is_some() {
                    out.events.push(AgentEvent::SubagentProgress {
                        id: thread,
                        activity: None,
                        model: None,
                        tokens: total["totalTokens"].as_u64(),
                        tool_uses: None,
                    });
                }
            }
            "account/rateLimits/updated" => rate_limit(&p["rateLimits"], out),
            "serverRequest/resolved" => {
                // Resolved without our answer: the turn ended or was stopped under it.
                let id = request_key(&p["requestId"]);
                if self.requests.remove(&id).is_some() {
                    out.events.push(AgentEvent::PermissionCancelled { id });
                }
            }
            "error" => {
                // A failure that ends the turn is reported with the turn. One that is being
                // retried is only worth saying while it lasts.
                if p["willRetry"].as_bool().unwrap_or(false)
                    && let Some(message) = owned(&p["error"]["message"])
                {
                    self.doing(str_of(&p["threadId"]), message, out);
                }
            }
            "warning" | "guardianWarning" => {
                if let Some(message) = owned(&p["message"]) {
                    out.events.push(notice(NoticeLevel::Warn, &message));
                }
            }
            "configWarning" => {
                if let Some(summary) = owned(&p["summary"]) {
                    let text = match owned(&p["details"]) {
                        Some(details) => format!("Codex configuration: {summary} ({details})"),
                        None => format!("Codex configuration: {summary}"),
                    };
                    out.events.push(notice(NoticeLevel::Warn, &text));
                }
            }
            "model/rerouted" => {
                let text = format!(
                    "Codex answered with {} instead of {}.",
                    str_of(&p["toModel"]),
                    str_of(&p["fromModel"])
                );
                out.events.push(notice(NoticeLevel::Info, &text));
            }
            "mcpServer/startupStatus/updated" if str_of(&p["status"]) == "failed" => {
                let text = format!(
                    "Codex could not reach the \"{}\" tools: {}",
                    str_of(&p["name"]),
                    owned(&p["error"]).unwrap_or_else(|| "no reason given".to_owned())
                );
                out.events.push(notice(NoticeLevel::Warn, &text));
            }
            "thread/compacted" => out.events.push(notice(
                NoticeLevel::Info,
                "Codex summarised the earlier conversation to make room.",
            )),
            _ => {}
        }
    }

    /// What events from `thread` carry as their `parent`: nothing for the agent the person
    /// talks to, and the thread itself for a sub-agent.
    fn parent(&self, thread: &str) -> Option<String> {
        (self.root.as_deref() != Some(thread)).then(|| thread.to_owned())
    }

    /// Note what an agent is doing right now.
    fn doing(&mut self, thread: &str, what: String, out: &mut Output) {
        let what = truncate_chars(&what, MAX_SUMMARY_CHARS);
        match self.parent(thread) {
            None => out.events.push(AgentEvent::Activity(Some(what))),
            Some(id) => out.events.push(AgentEvent::SubagentProgress {
                id,
                activity: Some(what),
                model: None,
                tokens: None,
                tool_uses: None,
            }),
        }
    }

    fn delta(&mut self, p: &Value, kind: TextKind, text: &str, out: &mut Output) {
        let Some(item) = owned(&p["itemId"]) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        out.events.push(AgentEvent::TextDelta {
            item,
            kind,
            text: text.to_owned(),
            parent: self.parent(str_of(&p["threadId"])),
        });
    }

    fn turn_started(&mut self, p: &Value, out: &mut Output) {
        let thread = str_of(&p["threadId"]).to_owned();
        let Some(turn) = owned(&p["turn"]["id"]) else {
            return;
        };
        let is_root = self.root.as_deref() == Some(thread.as_str());
        // A stop that was asked for too late to catch the last turn does not carry over.
        self.stopping.remove(&thread);
        let state = self.threads.entry(thread.clone()).or_default();
        state.turn = Some(turn.clone());
        state.input_before = state.input;
        state.output_before = state.output;
        state.cached_before = state.cached;
        if is_root {
            // Codex also begins turns by itself, as when a sub-agent reports back.
            if !self.running {
                self.running = true;
                out.events.push(AgentEvent::TurnStarted);
            }
            if std::mem::take(&mut self.interrupt_wanted) {
                self.interrupt(&thread, &turn, out);
            }
        } else {
            let title = match &mut state.sub {
                // Already known to be working: this is the turn it was started for.
                Some(sub) if sub.working => return,
                // A sub-agent that had finished was given more to do.
                Some(sub) => {
                    sub.working = true;
                    sub.title.clone()
                }
                // A thread nobody announced. It still deserves a node, and an ending.
                None => {
                    let title = "sub-agent".to_owned();
                    state.sub = Some(Sub {
                        title: title.clone(),
                        working: true,
                    });
                    title
                }
            };
            out.events.push(AgentEvent::SubagentStarted {
                id: thread.clone(),
                parent: None,
                role: None,
                title,
                task: None,
                model: None,
            });
        }
    }

    fn turn_completed(&mut self, p: &Value, out: &mut Output) {
        let thread = str_of(&p["threadId"]).to_owned();
        let turn = &p["turn"];
        let outcome = match str_of(&turn["status"]) {
            "interrupted" => TurnOutcome::Interrupted,
            "failed" => TurnOutcome::Failed(failure(&turn["error"])),
            _ => TurnOutcome::Completed,
        };

        // Whatever this turn was waiting to be allowed is withdrawn with it.
        let mut withdrawn: Vec<String> = self
            .requests
            .iter()
            .filter(|(_, asked)| asked.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        withdrawn.sort();
        for id in withdrawn {
            self.requests.remove(&id);
            out.events.push(AgentEvent::PermissionCancelled { id });
        }
        let mut cut_short: Vec<String> = self
            .open_tools
            .iter()
            .filter(|(item, owner)| **owner == thread && self.running_commands.contains(*item))
            .map(|(item, _)| item.clone())
            .collect();
        cut_short.sort();
        self.open_tools.retain(|_, owner| *owner != thread);
        for item in &cut_short {
            self.running_commands.remove(item);
        }
        if self.stopping.remove(&thread) && !cut_short.is_empty() {
            self.request(
                Sent::Terminals {
                    thread: thread.clone(),
                    items: cut_short,
                },
                "thread/backgroundTerminals/list",
                json!({ "threadId": thread }),
                out,
            );
        }

        let is_root = self.root.as_deref() == Some(thread.as_str());
        let state = self.threads.entry(thread.clone()).or_default();
        state.turn = None;
        if is_root {
            self.running = false;
            self.interrupt_wanted = false;
            out.events.push(AgentEvent::TurnFinished(TurnSummary {
                outcome,
                duration_ms: turn["durationMs"].as_u64(),
                // Codex does not price its work.
                session_cost_usd: None,
                input_tokens: state.input.saturating_sub(state.input_before),
                output_tokens: state.output.saturating_sub(state.output_before),
                cache_read_tokens: state.cached.saturating_sub(state.cached_before),
            }));
            return;
        }
        if let TurnOutcome::Failed(why) = &outcome {
            // A sub-agent has no turn summary of its own to carry the reason.
            out.events.push(AgentEvent::Text {
                item: format!("{}/failure", str_of(&turn["id"])),
                kind: TextKind::Assistant,
                text: format!("Failed: {why}"),
                parent: Some(thread.clone()),
            });
        }
        let finished = match outcome {
            TurnOutcome::Completed => SubagentOutcome::Completed,
            TurnOutcome::Interrupted => SubagentOutcome::Stopped,
            TurnOutcome::Failed(_) => SubagentOutcome::Failed,
        };
        self.finish_sub(&thread, finished, out);
    }

    fn finish_sub(&mut self, thread: &str, outcome: SubagentOutcome, out: &mut Output) {
        if let Some(sub) = self.threads.get_mut(thread).and_then(|t| t.sub.as_mut())
            && std::mem::take(&mut sub.working)
        {
            out.events.push(AgentEvent::SubagentFinished {
                id: thread.to_owned(),
                outcome,
            });
        }
    }

    fn item_started(&mut self, p: &Value, out: &mut Output) {
        let thread = str_of(&p["threadId"]).to_owned();
        let item = &p["item"];
        let Some(id) = owned(&item["id"]) else {
            return;
        };
        let cwd = Some(self.opening.cwd.clone());
        let (name, summary, input) = match str_of(&item["type"]) {
            "commandExecution" => {
                self.running_commands.insert(id.clone());
                (
                    "Shell".to_owned(),
                    first_line(&plain_command(str_of(&item["command"]))),
                    json!({ "command": item["command"], "cwd": item["cwd"] }),
                )
            }
            "fileChange" => {
                let (paths, detail) = describe_changes(&item["changes"], cwd.as_deref());
                self.changes.insert(id.clone(), detail);
                (
                    "Edit".to_owned(),
                    paths,
                    json!({ "changes": item["changes"] }),
                )
            }
            "mcpToolCall" => {
                let tool = format!(
                    "mcp__{}__{}",
                    str_of(&item["server"]),
                    str_of(&item["tool"])
                );
                self.threads
                    .entry(thread.clone())
                    .or_default()
                    .last_tool_server_call = Some(id.clone());
                (
                    display_name(&tool),
                    summarize_arguments(str_of(&item["tool"]), &item["arguments"]),
                    item["arguments"].clone(),
                )
            }
            "dynamicToolCall" => (
                str_of(&item["tool"]).to_owned(),
                summarize_arguments("", &item["arguments"]),
                item["arguments"].clone(),
            ),
            "collabAgentToolCall" => (
                "Agents".to_owned(),
                self.collaboration(item),
                json!({ "tool": item["tool"] }),
            ),
            "subAgentActivity" => return self.sub_activity(&thread, &id, item, out),
            "contextCompaction" => {
                return out.events.push(notice(
                    NoticeLevel::Info,
                    "Codex is summarising the earlier conversation to make room.",
                ));
            }
            // Messages and reasoning arrive as deltas and are complete when the item is.
            _ => return,
        };
        self.tool_call(&thread, id, name, summary, input, out);
    }

    fn tool_call(
        &mut self,
        thread: &str,
        id: String,
        name: String,
        summary: String,
        input: Value,
        out: &mut Output,
    ) {
        let summary = truncate_chars(&summary, MAX_SUMMARY_CHARS);
        let parent = self.parent(thread);
        self.open_tools.insert(id.clone(), thread.to_owned());
        let doing = match summary.as_str() {
            "" => name.clone(),
            summary => format!("{name}: {summary}"),
        };
        out.events.push(AgentEvent::ToolCall {
            id,
            name,
            summary,
            input,
            parent: parent.clone(),
        });
        match parent {
            None => out.events.push(AgentEvent::Activity(Some(doing))),
            Some(sub) => {
                let state = self.threads.entry(thread.to_owned()).or_default();
                state.tool_uses += 1;
                out.events.push(AgentEvent::SubagentProgress {
                    id: sub,
                    activity: Some(doing),
                    model: None,
                    tokens: None,
                    tool_uses: Some(state.tool_uses),
                });
            }
        }
    }

    fn item_completed(&mut self, p: &Value, out: &mut Output) {
        let thread = str_of(&p["threadId"]).to_owned();
        let item = &p["item"];
        let Some(id) = owned(&item["id"]) else {
            return;
        };
        let parent = self.parent(&thread);
        let status = str_of(&item["status"]);
        let (output, is_error) = match str_of(&item["type"]) {
            "agentMessage" | "plan" => {
                if let Some(text) = owned(&item["text"]) {
                    out.events.push(AgentEvent::Text {
                        item: id,
                        kind: TextKind::Assistant,
                        text,
                        parent,
                    });
                }
                return;
            }
            "reasoning" => {
                let parts = |key: &str| -> String {
                    item[key]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n\n")
                        })
                        .unwrap_or_default()
                };
                let text = match parts("summary") {
                    summary if summary.trim().is_empty() => parts("content"),
                    summary => summary,
                };
                if !text.trim().is_empty() {
                    out.events.push(AgentEvent::Text {
                        item: id,
                        kind: TextKind::Reasoning,
                        text,
                        parent,
                    });
                }
                return;
            }
            "commandExecution" => {
                self.running_commands.remove(&id);
                let mut output = str_of(&item["aggregatedOutput"]).to_owned();
                let code = item["exitCode"].as_i64();
                if status == "declined" {
                    output = "Not run: it was not allowed.".to_owned();
                } else if let Some(code) = code.filter(|code| *code != 0) {
                    if !output.is_empty() && !output.ends_with('\n') {
                        output.push('\n');
                    }
                    output.push_str(&format!("(exit code {code})"));
                }
                (
                    output,
                    status != "completed" || code.is_some_and(|c| c != 0),
                )
            }
            "fileChange" => {
                let detail = self
                    .changes
                    .remove(&id)
                    .unwrap_or_else(|| describe_changes(&item["changes"], None).1);
                match status {
                    "declined" => ("Not changed: it was not allowed.".to_owned(), true),
                    "failed" => (format!("The change could not be made.\n{detail}"), true),
                    _ => (detail, false),
                }
            }
            "mcpToolCall" => {
                let failed = owned(&item["error"]["message"]);
                let said = item["result"]["content"]
                    .as_array()
                    .map(|blocks| {
                        blocks
                            .iter()
                            .map(|block| match str_of(&block["type"]) {
                                "text" => str_of(&block["text"]).to_owned(),
                                other => format!("[{other}]"),
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let is_error = status == "failed"
                    || failed.is_some()
                    || item["result"]["isError"].as_bool().unwrap_or(false);
                (failed.unwrap_or(said), is_error)
            }
            "dynamicToolCall" => (
                String::new(),
                status == "failed" || item["success"].as_bool() == Some(false),
            ),
            "collabAgentToolCall" => (self.agent_states(item), status == "failed"),
            "subAgentActivity" => {
                if self.open_tools.remove(&id).is_some() {
                    out.events.push(AgentEvent::ToolResult {
                        id,
                        output: String::new(),
                        is_error: false,
                    });
                }
                return;
            }
            "webSearch" => {
                // The query is only known once the search is done, so it is shown whole then.
                let query = owned(&item["query"])
                    .or_else(|| owned(&item["action"]["url"]))
                    .unwrap_or_default();
                self.tool_call(
                    &thread,
                    id.clone(),
                    "Web search".to_owned(),
                    query,
                    item["action"].clone(),
                    out,
                );
                (String::new(), false)
            }
            _ => return,
        };
        // A result without the call it belongs to would have nowhere to go.
        if self.open_tools.remove(&id).is_none() {
            return;
        }
        out.events.push(AgentEvent::ToolResult {
            id,
            output: clip(output),
            is_error,
        });
    }

    // ------------------------------------------------------------------ sub-agents

    /// A sub-agent was started, given more work, stopped, or has reported back. The item is on
    /// the thread of whoever it answers to.
    fn sub_activity(&mut self, spawner: &str, id: &str, item: &Value, out: &mut Output) {
        let Some(thread) = owned(&item["agentThreadId"]) else {
            return;
        };
        let path = str_of(&item["agentPath"]);
        let task = path.rsplit('/').next().unwrap_or(path);
        let (role, title) = self.role_and_title(task);
        let model = owned(&item["model"]);
        let known = self.threads.get(&thread).and_then(|t| t.sub.as_ref());
        let title = known.map_or(title, |sub| sub.title.clone());

        let said = match str_of(&item["kind"]) {
            "started" => {
                let state = self.threads.entry(thread.clone()).or_default();
                state.sub = Some(Sub {
                    title: title.clone(),
                    working: true,
                });
                out.events.push(AgentEvent::SubagentStarted {
                    id: thread,
                    parent: self.parent(spawner),
                    role,
                    title: title.clone(),
                    task: None,
                    model: model.clone(),
                });
                match model {
                    Some(model) => format!("Started {title} on {model}"),
                    None => format!("Started {title}"),
                }
            }
            "interacted" => format!("Gave {title} more to do"),
            "interrupted" => {
                self.finish_sub(&thread, SubagentOutcome::Stopped, out);
                format!("Stopped {title}")
            }
            "completed" => {
                // How it ended is said by its own turn, which normally ends just after this.
                // Only if that has already gone by is this the last word.
                if self.threads.get(&thread).is_some_and(|t| t.turn.is_none()) {
                    self.finish_sub(&thread, SubagentOutcome::Completed, out);
                }
                format!("{title} reported back")
            }
            _ => return,
        };
        // Shown where the delegating agent's own work is, so its terminal reads in order.
        self.tool_call(
            spawner,
            id.to_owned(),
            "Agent".to_owned(),
            said,
            json!({ "agent": path }),
            out,
        );
    }

    /// Which of the team's roles a task name belongs to, and what to call the task. The
    /// architect is asked to begin each task name with its worker's name.
    fn role_and_title(&self, task: &str) -> (Option<String>, String) {
        let role = self
            .opening
            .roles
            .iter()
            .filter(|(prefix, _)| {
                !prefix.is_empty()
                    && task
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
            })
            .max_by_key(|(prefix, _)| prefix.len());
        let words = |text: &str| text.replace('_', " ").trim().to_owned();
        match role {
            Some((prefix, name)) => {
                let rest = words(&task[prefix.len()..]);
                let title = if rest.is_empty() { name.clone() } else { rest };
                (Some(name.clone()), title)
            }
            None => (None, words(task)),
        }
    }

    /// One line for a call to Codex's tools for working with sub-agents.
    fn collaboration(&self, item: &Value) -> String {
        let whom: Vec<String> = item["receiverThreadIds"]
            .as_array()
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(|thread| self.sub_title(thread))
                    .collect()
            })
            .unwrap_or_default();
        let whom = match whom.len() {
            0 => "its workers".to_owned(),
            _ => whom.join(", "),
        };
        match str_of(&item["tool"]) {
            "wait" => "Waiting for workers to report".to_owned(),
            "sendMessage" | "sendInput" => format!("Message to {whom}"),
            "followupTask" => format!("More work for {whom}"),
            "interruptAgent" => format!("Stopping {whom}"),
            "closeAgent" => format!("Closing {whom}"),
            "resumeAgent" => format!("Resuming {whom}"),
            "listAgents" => "Checking on its workers".to_owned(),
            "spawnAgent" => match owned(&item["model"]) {
                Some(model) => format!("Starting a worker on {model}"),
                None => "Starting a worker".to_owned(),
            },
            other => other.to_owned(),
        }
    }

    fn agent_states(&self, item: &Value) -> String {
        let Some(states) = item["agentsStates"].as_object() else {
            return String::new();
        };
        let mut lines: Vec<String> = states
            .iter()
            .map(|(thread, state)| {
                format!("{}: {}", self.sub_title(thread), str_of(&state["status"]))
            })
            .collect();
        lines.sort();
        lines.join("\n")
    }

    fn sub_title(&self, thread: &str) -> String {
        self.threads
            .get(thread)
            .and_then(|state| state.sub.as_ref())
            .map_or_else(|| "a worker".to_owned(), |sub| sub.title.clone())
    }

    // ------------------------------------------------------------------ what the server asks

    fn asked(&mut self, method: &str, id: &Value, p: &Value, out: &mut Output) {
        let key = request_key(id);
        let thread = str_of(&p["threadId"]).to_owned();
        let cwd = Some(self.opening.cwd.as_str());
        let reason = owned(&p["reason"]);
        let (kind, tool, tool_call_id, summary, mut detail) = match method {
            "item/commandExecution/requestApproval" => {
                let command = plain_command(str_of(&p["command"]));
                let mut detail = command.clone();
                if let Some(dir) = owned(&p["cwd"]).filter(|dir| Some(dir.as_str()) != cwd) {
                    detail.push_str(&format!("\n\nin {dir}"));
                }
                (
                    AskedKind::Command,
                    "Shell".to_owned(),
                    owned(&p["itemId"]),
                    first_line(&command),
                    detail,
                )
            }
            "item/fileChange/requestApproval" => {
                let item = owned(&p["itemId"]);
                let mut detail = item
                    .as_ref()
                    .and_then(|item| self.changes.get(item).cloned())
                    .unwrap_or_else(|| "Change files".to_owned());
                if let Some(root) = owned(&p["grantRoot"]) {
                    detail.push_str(&format!(
                        "\n\nThis also allows further changes under {root}."
                    ));
                }
                let summary = detail.lines().next().unwrap_or_default().to_owned();
                (
                    AskedKind::FileChange,
                    "Edit".to_owned(),
                    item,
                    summary,
                    detail,
                )
            }
            "mcpServer/elicitation/request" => {
                let server = str_of(&p["serverName"]);
                let meta = &p["_meta"];
                if str_of(&meta["codex_approval_kind"]) != "mcp_tool_call" {
                    // The tool server wants something filled in, which nothing here can show.
                    out.replies
                        .push(json!({ "id": id, "result": { "action": "decline" } }));
                    let text = format!(
                        "The \"{server}\" tools asked for input that Arbor cannot show yet, so \
                         the request was declined: {}",
                        str_of(&p["message"])
                    );
                    return out.events.push(notice(NoticeLevel::Warn, &text));
                }
                if self.opening.trusted_servers.iter().any(|own| own == server) {
                    // The application answers for its own tools, and the person said these
                    // others need not be asked about.
                    return out.replies.push(json!({
                        "id": id,
                        "result": { "action": "accept", "content": {}, "_meta": { "persist": "session" } },
                    }));
                }
                let tool = str_of(&meta["tool_name"]);
                let arguments = serde_json::to_string_pretty(&meta["tool_params"])
                    .ok()
                    .filter(|text| text != "null" && text != "{}")
                    .unwrap_or_default();
                let call = self
                    .threads
                    .get(&thread)
                    .and_then(|state| state.last_tool_server_call.clone());
                (
                    AskedKind::Elicitation,
                    format!("{server}: {tool}"),
                    call,
                    owned(&p["message"]).unwrap_or_else(|| format!("Run {tool} from {server}")),
                    prefixed(&arguments, "", 20),
                )
            }
            "item/permissions/requestApproval" => {
                let wanted = p["permissions"].clone();
                let pretty = serde_json::to_string_pretty(&wanted).unwrap_or_default();
                (
                    AskedKind::Permissions(wanted),
                    "More access".to_owned(),
                    owned(&p["itemId"]),
                    reason
                        .clone()
                        .unwrap_or_else(|| "More access for this turn".to_owned()),
                    prefixed(&pretty, "", 30),
                )
            }
            "item/tool/requestUserInput" => {
                // Nothing here can show a form. The questions are shown as text so the person
                // can answer in a message, and the agent is told it got no answer.
                let questions: Vec<String> = p["questions"]
                    .as_array()
                    .map(|questions| {
                        questions
                            .iter()
                            .filter_map(|question| owned(&question["question"]))
                            .collect()
                    })
                    .unwrap_or_default();
                out.replies
                    .push(json!({ "id": id, "result": { "answers": {} } }));
                if !questions.is_empty() {
                    out.events.push(AgentEvent::Text {
                        item: format!("question/{key}"),
                        kind: TextKind::Assistant,
                        text: questions.join("\n\n"),
                        parent: self.parent(&thread),
                    });
                }
                return;
            }
            other => {
                // Silence would leave the server waiting forever.
                return out.replies.push(json!({
                    "id": id,
                    "error": { "code": -32601, "message": format!("Arbor does not handle {other}") },
                }));
            }
        };
        // Asked under the setting the turn began with, which has since become to ask nothing.
        if self.repermitted
            && self.opening.permission_mode == PermissionMode::Bypass
            && !matches!(kind, AskedKind::Elicitation)
        {
            return out
                .replies
                .push(json!({ "id": id, "result": kind.answer(true) }));
        }
        if let Some(reason) = reason.filter(|_| !matches!(kind, AskedKind::Permissions(_))) {
            detail.push_str(&format!("\n\nCodex says: {reason}"));
        }
        self.requests.insert(
            key.clone(),
            Asked {
                id: id.clone(),
                kind,
                thread,
            },
        );
        out.events
            .push(AgentEvent::PermissionRequest(PermissionRequest {
                id: key,
                tool,
                tool_call_id,
                summary: truncate_chars(&summary, MAX_SUMMARY_CHARS),
                detail: detail.trim().to_owned(),
            }));
    }
}

/// A request id as the text events carry. Codex numbers its requests; the protocol also
/// allows names.
fn request_key(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Why a turn failed, in the server's words.
fn failure(error: &Value) -> String {
    let message = match str_of(&error["message"]) {
        "" => "Codex gave no reason",
        message => message,
    };
    match owned(&error["additionalDetails"]) {
        Some(details) if !message.contains(details.as_str()) => format!("{message} ({details})"),
        _ => message.to_owned(),
    }
}

/// Codex reports commands as it runs them, wrapped in a shell: `/bin/bash -lc 'ls -la'`. What
/// the agent asked for is the part inside.
pub(crate) fn plain_command(command: &str) -> String {
    let command = command.trim();
    let wrapped = [" -lc ", " -c "].iter().find_map(|flag| {
        let (shell, script) = command.split_once(flag)?;
        let name = shell.rsplit('/').next()?;
        matches!(name, "bash" | "zsh" | "sh").then_some(script.trim())
    });
    let Some(script) = wrapped else {
        return command.to_owned();
    };
    // Single quotes hold everything literally, with `'\''` standing for a quote inside them.
    match script
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        Some(inner) => inner.replace("'\\''", "'"),
        None => match script
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        {
            Some(inner) => inner.replace("\\\"", "\""),
            None => script.to_owned(),
        },
    }
}

fn first_line(text: &str) -> String {
    match text.trim().split_once('\n') {
        Some((first, _)) => format!("{first} …"),
        None => text.trim().to_owned(),
    }
}

/// A file change as (the paths in one line, everything a person needs to see before allowing
/// it).
fn describe_changes(changes: &Value, cwd: Option<&str>) -> (String, String) {
    let Some(changes) = changes.as_array().filter(|changes| !changes.is_empty()) else {
        return ("files".to_owned(), "Change files".to_owned());
    };
    let mut paths = Vec::new();
    let mut detail = Vec::new();
    for change in changes {
        let path = relative(str_of(&change["path"]), cwd);
        paths.push(path.to_owned());
        let kind = &change["kind"];
        let (what, mark) = match str_of(&kind["type"]) {
            "add" => ("New file", "+ "),
            "delete" => ("Delete", "- "),
            _ => ("Change", ""),
        };
        let mut heading = format!("{what} {path}");
        if let Some(to) = owned(&kind["move_path"]) {
            heading.push_str(&format!(" (moved to {})", relative(&to, cwd)));
        }
        detail.push(format!(
            "{heading}\n{}",
            prefixed(str_of(&change["diff"]), mark, 40)
        ));
    }
    let summary = match paths.as_slice() {
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
        [] => "files".to_owned(),
    };
    (summary, detail.join("\n\n"))
}

/// One line saying what a call to a tool server's tool is for.
fn summarize_arguments(tool: &str, arguments: &Value) -> String {
    if tool == "ask_session"
        && let Some(question) = owned(&arguments["question"])
    {
        return question;
    }
    match arguments {
        Value::Null => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        other => other.to_string(),
    }
}

fn rate_limit(limits: &Value, out: &mut Output) {
    out.events
        .extend(limits_from(limits).map(AgentEvent::RateLimit));
}

/// The limits the app server reports, whether in passing or when asked. `None` without a
/// login: there are no limits to report then, only an empty shell of them.
pub(crate) fn limits_from(limits: &Value) -> Option<RateLimit> {
    let windows: Vec<RateWindow> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = &limits[*key];
            let used = window["usedPercent"].as_f64()?;
            // The interface knows the two windows subscriptions have by these names.
            let name = match window["windowDurationMins"].as_u64() {
                Some(300) => "five_hour".to_owned(),
                Some(10_080) => "seven_day".to_owned(),
                Some(minutes) => format!("{minutes}_minutes"),
                None => (*key).to_owned(),
            };
            Some(RateWindow {
                name,
                utilization: Some(used / 100.0),
                resets_at: window["resetsAt"].as_i64(),
                label: None,
                group: None,
            })
        })
        .collect();
    (!windows.is_empty()).then(|| RateLimit {
        status: owned(&limits["rateLimitReachedType"]),
        windows,
    })
}

#[cfg(test)]
mod tests;
