//! The Agent Client Protocol as the Antigravity CLI speaks it, as a pure state machine.
//!
//! `agy acp` speaks JSON-RPC 2.0 over stdin and stdout, one message per line. A conversation
//! there is a *session*; a message to the agent is a `session/prompt` request, which is answered
//! only when the turn it began has ended; and everything the turn produces in between arrives
//! as `session/update` notifications. When the agent wants to do something it needs leave for,
//! it sends a request of its own, `session/request_permission`, and waits for the answer.
//!
//! [`Decoder::line`] turns one line from the CLI into [`AgentEvent`]s and into the lines to
//! write back, and [`Decoder::command`] does the same for an [`AgentCommand`]. Nothing here does
//! I/O, so the whole protocol is testable without the CLI.
//!
//! Everything is read leniently from `serde_json::Value` and anything unrecognised is skipped:
//! the protocol is still growing, and so is what Antigravity adds to it.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::agent::{
    Addresses, AgentCommand, AgentSpec, PermissionMode, Prompt, ToolServer, Transport,
};
use crate::event::{
    AgentEvent, Auth, NoticeLevel, PermissionRequest, SessionInfo, SubagentOutcome, TextKind,
    TurnOutcome, TurnSummary,
};
use crate::wire::{MAX_SUMMARY_CHARS, clip, encoded, notice, owned, str_of, truncate_chars};

/// The version of the protocol spoken here.
const PROTOCOL: u64 = 1;
/// The error an agent answers with when nobody is signed in.
const AUTH_REQUIRED: i64 = -32000;

/// The efforts Antigravity puts at the end of a model's name, least first.
pub(crate) const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub(crate) const NOT_SIGNED_IN: &str = "Gemini is not signed in. Click Gemini in the sidebar to \
     sign in with your Google account, then start this again.";

#[derive(Debug, Default)]
pub(crate) struct Output {
    pub events: Vec<AgentEvent>,
    /// JSON values to write to the CLI's stdin, one per line.
    pub replies: Vec<Value>,
    /// The session cannot go on: stop the process.
    pub close: bool,
}

/// A tool server as the CLI is told of it.
#[derive(Clone)]
pub(crate) struct GivenServer {
    pub name: String,
    /// Whether its tools need no one's approval: the application's own, and any the person
    /// said need not be asked about.
    pub trusted: bool,
    /// What the CLI is sent of it when a session is opened: where it is and what it has to
    /// present there, keys and all.
    told: Value,
}

impl GivenServer {
    /// What the CLI is sent of `server` when a session is opened.
    pub(super) fn told_of(server: &ToolServer) -> Value {
        Self::of(server).told
    }

    fn of(server: &ToolServer) -> Self {
        let pairs = |pairs: &[(String, String)]| -> Vec<Value> {
            pairs
                .iter()
                .map(|(name, value)| json!({ "name": name, "value": value }))
                .collect()
        };
        let told = match &server.transport {
            Transport::Http { url, headers } => json!({
                "type": "http",
                "name": server.name,
                "url": url,
                "headers": pairs(headers),
            }),
            // One the CLI starts itself is the kind the protocol has no word for.
            Transport::Command { program, args, env } => json!({
                "name": server.name,
                "command": program,
                "args": args,
                "env": pairs(env),
            }),
        };
        Self {
            name: server.name.clone(),
            trusted: server.trusted,
            told,
        }
    }

    /// Whether a tool the CLI calls `tool` is one of this server's. Antigravity names a
    /// server's tool `mcp_`, the server, `_`, the tool.
    fn has(&self, tool: &str) -> bool {
        let Some(rest) = tool.strip_prefix("mcp_") else {
            return false;
        };
        // In case it writes a name with only what a tool's name may have in it.
        let plain: String = self
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        [self.name.as_str(), plain.as_str()].iter().any(|name| {
            rest.strip_prefix(name)
                .is_some_and(|tool| tool.len() > 1 && tool.starts_with('_'))
        })
    }
}

/// Never what the server is sent.
impl std::fmt::Debug for GivenServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GivenServer")
            .field("name", &self.name)
            .field("trusted", &self.trusted)
            .finish()
    }
}

/// What a session is opened with. Everything the decoder needs from an [`AgentSpec`].
#[derive(Debug, Clone)]
pub(crate) struct Opening {
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: PermissionMode,
    /// Added to the agent's standing instructions when a new conversation starts.
    pub instructions: Option<String>,
    pub resume: Option<String>,
    pub fork: bool,
    /// The tool servers the agent is given: the application's own, and the ones the person
    /// set up.
    pub servers: Vec<GivenServer>,
    /// Where those servers are, to be kept out of what is shown of the agent's work.
    pub addresses: Addresses,
    /// Whether the CLI was kept from everything but its Google sign-in.
    pub subscription_only: bool,
    /// The team's workers, by name, for telling which of them a sub-agent is.
    pub roles: Vec<String>,
    /// What tells this process's blocks of text from those of the processes before it in the
    /// same conversation. Antigravity does not name its blocks, so they are counted, and every
    /// process counts from one: without this, the first thing an agent says after it is
    /// started again takes the place of the first thing it ever said, far up the terminal,
    /// and the turn seems to end without a word.
    pub run: String,
}

impl Opening {
    pub fn new(spec: &AgentSpec, instructions: Option<String>, subscription_only: bool) -> Self {
        let chosen = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty() && *text != "default")
                .map(str::to_owned)
        };
        Self {
            cwd: spec.cwd.display().to_string(),
            model: chosen(&spec.model),
            effort: chosen(&spec.effort),
            permission_mode: spec.permission_mode,
            instructions,
            roles: spec.team.iter().map(|role| role.name.clone()).collect(),
            resume: spec.resume.clone(),
            fork: spec.fork,
            servers: spec.tool_servers.iter().map(GivenServer::of).collect(),
            addresses: Addresses::of(&spec.tool_servers),
            subscription_only,
            run: String::new(),
        }
    }
}

/// A request of ours the CLI has yet to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    Initialize,
    Open,
    Prompt,
    /// Something the session was asked to be set to, named for saying so if it is refused.
    Setting(&'static str),
}

/// A task the agent handed to a sub-agent.
#[derive(Debug)]
struct Worker {
    /// The call that started it, which is what it goes by here.
    id: String,
    role: Option<String>,
    title: String,
    /// The brief it was given.
    task: String,
    /// Not yet known to have finished.
    open: bool,
}

/// What a sub-agent was seen to do, by whoever reads the notes the CLI keeps of it. The
/// protocol itself says nothing of a sub-agent once it has been started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Seen {
    /// The conversation that is the sub-agent started by the call `worker`.
    Found {
        worker: String,
        conversation: String,
    },
    /// Something it did, already made out as its own.
    Event(AgentEvent),
    /// It has told the agent what came of its task, and stopped.
    Done { worker: String },
    /// It was done, and is at work again: the agent wrote back to it.
    Resumed { worker: String },
}

/// A permission request the person has yet to answer.
#[derive(Debug)]
struct Asked {
    /// The request's own id, to answer it by.
    id: Value,
    allow: Option<String>,
    deny: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Decoder {
    opening: Opening,
    next_id: u64,
    pending: HashMap<u64, Sent>,
    session: Option<String>,
    /// The modes the session said it can be put in, by their ids.
    modes: Vec<String>,
    version: Option<String>,
    /// Whether the CLI takes standing instructions when a session is opened.
    takes_instructions: bool,
    /// Instructions the CLI could not be given that way, to go in front of the first message.
    preface: Option<String>,
    /// Messages sent before the session was open.
    /// Whether the CLI takes images in a message.
    takes_images: bool,
    queued: Vec<Prompt>,
    /// A turn is under way, as far as the person is concerned.
    running: bool,
    /// How many `session/prompt` requests are unanswered. The turn ends with the last of them.
    prompts: usize,
    /// The person asked for the turn to stop.
    stopped: bool,
    /// Earlier turns are being replayed, which is not news.
    replaying: bool,
    requests: HashMap<String, Asked>,
    /// Tool calls that were announced, and those that have not finished.
    tools: HashSet<String>,
    open_tools: HashSet<String>,
    /// The workers the agent has handed tasks to in this conversation, in that order.
    workers: Vec<Worker>,
    /// The conversations of Antigravity's that are those workers, each with the call that
    /// started it.
    conversations: HashMap<String, String>,
    /// The model the session runs on, which is the one its sub-agents run on too.
    model: Option<String>,
    /// Which block of text a chunk belongs to: one more each time the kind of output changes.
    block: u64,
    streaming: Option<TextKind>,
    /// The block of text arriving piece by piece: its item, its kind, and what has come so far.
    /// Antigravity never says a block is whole, so it is said for it when the block ends.
    open: Option<(String, TextKind, String)>,
    session_cost_usd: Option<f64>,
    dead: bool,
}

impl Decoder {
    /// Where the servers this agent was given are.
    pub fn addresses(&self) -> &Addresses {
        &self.opening.addresses
    }

    pub fn new(opening: Opening) -> Self {
        Self {
            opening,
            next_id: 0,
            pending: HashMap::new(),
            session: None,
            modes: Vec::new(),
            version: None,
            takes_instructions: false,
            preface: None,
            takes_images: false,
            queued: Vec::new(),
            running: false,
            prompts: 0,
            stopped: false,
            replaying: false,
            requests: HashMap::new(),
            tools: HashSet::new(),
            open_tools: HashSet::new(),
            workers: Vec::new(),
            conversations: HashMap::new(),
            model: None,
            block: 0,
            streaming: None,
            open: None,
            session_cost_usd: None,
            dead: false,
        }
    }

    pub fn start(&mut self, out: &mut Output) {
        self.request(
            Sent::Initialize,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                // The agent reads and writes files and runs commands itself.
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                },
                "clientInfo": {
                    "name": "arbor",
                    "title": "Arbor",
                    "version": env!("CARGO_PKG_VERSION"),
                },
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
                    self.stopped = false;
                    out.events.push(AgentEvent::TurnStarted);
                }
                if self.session.is_some() {
                    self.send_message(&prompt, out);
                } else {
                    self.queued.push(prompt);
                }
            }
            AgentCommand::Interrupt => {
                if !self.running {
                    return;
                }
                let Some(session) = self.session.clone() else {
                    // Asked for but not begun: there is nothing to stop but the asking.
                    self.queued.clear();
                    self.finish_turn(TurnOutcome::Interrupted, &Value::Null, out);
                    return;
                };
                self.stopped = true;
                // The protocol has the client withdraw what it was being asked before it
                // cancels the turn.
                self.withdraw_requests(true, out);
                out.replies.push(json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": session },
                }));
            }
            AgentCommand::Permission { id, allow } => {
                // Absent means the request was already withdrawn; answering would be noise.
                let Some(asked) = self.requests.remove(&id) else {
                    return;
                };
                let option = if allow { asked.allow } else { asked.deny };
                let outcome = match option {
                    Some(option) => json!({ "outcome": "selected", "optionId": option }),
                    // Nothing it offered means that: leave it unanswered, which refuses it.
                    None => json!({ "outcome": "cancelled" }),
                };
                out.replies.push(json!({
                    "jsonrpc": "2.0",
                    "id": asked.id,
                    "result": { "outcome": outcome },
                }));
            }
            // Not something this CLI can do to an agent that is running: the agent is
            // started again instead.
            AgentCommand::SetModel { .. } => {}
            AgentCommand::SetPermissionMode(mode) => {
                self.opening.permission_mode = mode;
                // One that is not open yet is put in its mode when it is.
                if let Some(session) = self.session.clone() {
                    self.set_mode(&session, out);
                }
            }
            AgentCommand::Shutdown => {}
        }
    }

    // ------------------------------------------------------------------ sending

    fn request(&mut self, sent: Sent, method: &str, params: Value, out: &mut Output) {
        self.next_id += 1;
        self.pending.insert(self.next_id, sent);
        out.replies.push(
            json!({ "jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params }),
        );
    }

    /// A message for the agent. Sent while a turn is under way, Antigravity takes it into that
    /// turn; otherwise it begins one.
    fn send_message(&mut self, prompt: &Prompt, out: &mut Output) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let text = match self.preface.take() {
            Some(preface) => format!("{preface}\n\n{}", prompt.text),
            None => prompt.text.clone(),
        };
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        // A CLI that takes none is still told where each image is, in the text.
        if self.takes_images {
            blocks.extend(
                encoded(&prompt.images, &mut out.events)
                    .into_iter()
                    .map(|(kind, data)| json!({ "type": "image", "mimeType": kind, "data": data })),
            );
        }
        self.prompts += 1;
        self.request(
            Sent::Prompt,
            "session/prompt",
            json!({ "sessionId": session, "prompt": blocks }),
            out,
        );
    }

    /// The session cannot go on. Say why and ask for the process to be stopped.
    fn fatal(&mut self, text: impl AsRef<str>, out: &mut Output) {
        let text = text.as_ref();
        out.events.push(notice(NoticeLevel::Error, text));
        if self.running {
            // Whoever is waiting on the turn should hear why it will never end by itself.
            self.finish_turn(TurnOutcome::Failed(text.to_owned()), &Value::Null, out);
        }
        out.close = true;
        self.dead = true;
    }

    /// Take back every permission request that is waiting. With `answer`, the CLI is told too.
    fn withdraw_requests(&mut self, answer: bool, out: &mut Output) {
        let mut waiting: Vec<(String, Asked)> = self.requests.drain().collect();
        waiting.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, asked) in waiting {
            if answer {
                out.replies.push(json!({
                    "jsonrpc": "2.0",
                    "id": asked.id,
                    "result": { "outcome": { "outcome": "cancelled" } },
                }));
            }
            out.events.push(AgentEvent::PermissionCancelled { id });
        }
    }

    fn finish_turn(&mut self, outcome: TurnOutcome, result: &Value, out: &mut Output) {
        self.running = false;
        self.stopped = false;
        self.streaming = None;
        self.close(out);
        self.withdraw_requests(false, out);
        // A worker does not outlive the turn it was started in. The agent waits to hear from
        // each before it ends a turn, so one still open when a turn ends as it should has
        // finished without that being seen.
        for worker in self.workers.iter_mut().filter(|worker| worker.open) {
            worker.open = false;
            out.events.push(AgentEvent::SubagentFinished {
                id: worker.id.clone(),
                outcome: if matches!(outcome, TurnOutcome::Completed) {
                    SubagentOutcome::Completed
                } else {
                    SubagentOutcome::Stopped
                },
            });
        }
        // A tool whose end was never reported did not outlive the turn.
        let mut unfinished: Vec<String> = self.open_tools.drain().collect();
        unfinished.sort();
        for id in unfinished {
            out.events.push(AgentEvent::ToolResult {
                id,
                output: String::new(),
                is_error: !matches!(outcome, TurnOutcome::Completed),
            });
        }
        out.events.push(AgentEvent::Activity(None));
        let usage = &result["usage"];
        let tokens = |names: [&str; 2]| {
            names
                .iter()
                .find_map(|name| usage[*name].as_u64())
                .unwrap_or(0)
        };
        out.events.push(AgentEvent::TurnFinished(TurnSummary {
            outcome,
            duration_ms: None,
            session_cost_usd: self.session_cost_usd,
            input_tokens: tokens(["inputTokens", "input_tokens"]),
            output_tokens: tokens(["outputTokens", "output_tokens"]),
            cache_read_tokens: 0,
        }));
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
            let signed_out = error["code"].as_i64() == Some(AUTH_REQUIRED)
                || why.to_lowercase().contains("authentication required");
            match sent {
                Sent::Initialize => self.fatal(format!("Gemini could not start: {why}."), out),
                Sent::Open if signed_out => self.fatal(NOT_SIGNED_IN, out),
                Sent::Open if self.opening.resume.is_some() => self.fatal(
                    format!("Gemini could not reopen the earlier conversation: {why}."),
                    out,
                ),
                Sent::Open => {
                    self.fatal(
                        format!("Gemini could not start a conversation: {why}."),
                        out,
                    );
                }
                Sent::Prompt => {
                    self.prompts = self.prompts.saturating_sub(1);
                    let why = if signed_out { NOT_SIGNED_IN } else { why };
                    out.events.push(notice(
                        NoticeLevel::Error,
                        &format!("Gemini did not take that message: {why}"),
                    ));
                    if self.running && self.prompts == 0 {
                        self.finish_turn(TurnOutcome::Failed(why.to_owned()), &Value::Null, out);
                    }
                }
                Sent::Setting(what) => out.events.push(notice(
                    NoticeLevel::Warn,
                    &format!("Gemini did not take the {what} chosen for this agent: {why}."),
                )),
            }
            return;
        }
        let result = &v["result"];
        match sent {
            Sent::Initialize => self.initialized(result, out),
            Sent::Open => self.opened(result, out),
            Sent::Prompt => {
                self.prompts = self.prompts.saturating_sub(1);
                // A message taken into a turn under way is answered with that turn still going.
                if !self.running || self.prompts > 0 {
                    return;
                }
                let outcome = match str_of(&result["stopReason"]) {
                    "cancelled" => TurnOutcome::Interrupted,
                    _ if self.stopped => TurnOutcome::Interrupted,
                    "refusal" => TurnOutcome::Failed("Gemini declined to go on.".to_owned()),
                    "max_tokens" => TurnOutcome::Failed(
                        "Gemini reached the most it can write in one turn.".to_owned(),
                    ),
                    "max_turn_requests" => TurnOutcome::Failed(
                        "Gemini reached the most steps it takes in one turn.".to_owned(),
                    ),
                    _ => TurnOutcome::Completed,
                };
                self.finish_turn(outcome, result, out);
            }
            Sent::Setting(_) => {}
        }
    }

    fn initialized(&mut self, result: &Value, out: &mut Output) {
        if let Some(theirs) = result["protocolVersion"].as_u64()
            && theirs != PROTOCOL
        {
            return self.fatal(
                format!(
                    "This Antigravity CLI speaks version {theirs} of its protocol, and Arbor \
                     speaks version {PROTOCOL}. Update whichever is older."
                ),
                out,
            );
        }
        self.version = owned(&result["agentInfo"]["version"]);
        let can = &result["agentCapabilities"];
        self.takes_instructions = can["_meta"]["antigravity"]["systemPrompt"]["append"]
            .as_bool()
            .unwrap_or(false);
        self.takes_images = can["promptCapabilities"]["image"]
            .as_bool()
            .unwrap_or(false);

        if self.opening.fork {
            return self.fatal(
                "Gemini cannot work on a copy of a conversation: the Antigravity CLI has no way \
                 to ask for one. Questions to a Gemini session cannot be answered yet.",
                out,
            );
        }

        let takes_servers = [&can["mcpCapabilities"], &can["mcp_capabilities"]]
            .iter()
            .any(|mcp| mcp["http"].as_bool().unwrap_or(false));
        let servers: Vec<Value> = if takes_servers {
            self.opening
                .servers
                .iter()
                .map(|server| server.told.clone())
                .collect()
        } else {
            if !self.opening.servers.is_empty() {
                let names: Vec<&str> = self
                    .opening
                    .servers
                    .iter()
                    .map(|server| server.name.as_str())
                    .collect();
                out.events.push(notice(
                    NoticeLevel::Warn,
                    &format!(
                        "This Antigravity CLI does not take tool servers from the application \
                         running it, so this agent goes without these tools: {}. Updating \
                         Antigravity should put that right.",
                        names.join(", ")
                    ),
                ));
                // None of them is this agent's, then, whatever a tool is called.
                self.opening.servers.clear();
            }
            Vec::new()
        };
        let mut params = json!({ "cwd": self.opening.cwd, "mcpServers": servers });
        let method = match &self.opening.resume {
            Some(session) => {
                params["sessionId"] = session.clone().into();
                // Resuming picks the conversation up where it was. An older CLI can only load
                // it, which has it say everything again first.
                if [&can["sessionCapabilities"], &can["session_capabilities"]]
                    .iter()
                    .any(|session| session["resume"].is_object())
                {
                    "session/resume"
                } else {
                    self.replaying = true;
                    "session/load"
                }
            }
            None => {
                if let Some(instructions) = self.opening.instructions.clone() {
                    if self.takes_instructions {
                        params["_meta"] = json!({
                            "antigravity": { "systemPrompt": { "append": instructions } },
                        });
                    } else {
                        self.preface = Some(instructions);
                    }
                }
                "session/new"
            }
        };
        self.request(Sent::Open, method, params, out);
    }

    /// Put the session in the mode this agent is to work in. Never asking is not a mode of the
    /// session: it is left free to change things, and what it asks is allowed here.
    fn set_mode(&mut self, session: &str, out: &mut Output) {
        let wanted = match self.opening.permission_mode {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptedits",
            PermissionMode::Plan => "plan",
            PermissionMode::Bypass => "default",
        };
        match self.modes.iter().find(|id| plain(id) == wanted).cloned() {
            Some(id) => self.request(
                Sent::Setting("permission setting"),
                "session/set_mode",
                json!({ "sessionId": session, "modeId": id }),
                out,
            ),
            None => out.events.push(notice(
                NoticeLevel::Warn,
                "This Antigravity CLI could not be put in the mode chosen for this agent, so \
                 it asks before each change instead.",
            )),
        }
    }

    fn opened(&mut self, result: &Value, out: &mut Output) {
        self.replaying = false;
        let Some(session) = owned(&result["sessionId"]).or_else(|| self.opening.resume.clone())
        else {
            return self.fatal("Gemini did not say which conversation it opened.", out);
        };
        self.session = Some(session.clone());

        let options = result["configOptions"].as_array();
        let option = |category: &str| {
            options
                .into_iter()
                .flatten()
                .find(|option| option["category"] == category || option["id"] == category)
        };
        let mut model = owned(&result["models"]["currentModelId"]);
        let mut effort = self.opening.effort.clone();
        let usual = model.clone();

        if let Some(wanted) = self.opening.model.clone() {
            // Antigravity names some models with the effort in them ("gemini-4-neon-high") and
            // lists others plainly, with the effort a setting beside them. Either is taken.
            let with_effort = effort.as_ref().map(|effort| format!("{wanted}-{effort}"));
            let candidates: Vec<&str> = with_effort
                .as_deref()
                .into_iter()
                .chain([wanted.as_str()])
                .collect();
            let listed: Vec<&str> = result["models"]["availableModels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|model| model["modelId"].as_str())
                .collect();
            let as_option = option("model");
            let offered = as_option.map(choices).unwrap_or_default();
            let pick = |from: &[&str]| {
                candidates
                    .iter()
                    .find(|candidate| from.contains(candidate))
                    .map(|found| (*found).to_owned())
                    // Asked for by its plain name where only the names with an effort in
                    // them are offered: the middle one, which is the CLI's own usual choice.
                    .or_else(|| {
                        let levels = |id: &&&str| {
                            id.strip_prefix(wanted.as_str())
                                .and_then(|rest| rest.strip_prefix('-'))
                                .is_some_and(|level| EFFORTS.contains(&level))
                        };
                        from.iter()
                            .filter(levels)
                            .find(|id| id.ends_with("-medium"))
                            .or_else(|| from.iter().find(levels))
                            .map(|found| (*found).to_owned())
                    })
            };
            let offered_ids: Vec<&str> = offered.iter().map(|(id, _)| id.as_str()).collect();
            let chosen = if let Some(id) = pick(&listed) {
                self.request(
                    Sent::Setting("model"),
                    "session/set_model",
                    json!({ "sessionId": session, "modelId": id }),
                    out,
                );
                Some(id)
            } else if let (Some(id), Some(setting)) = (pick(&offered_ids), as_option) {
                self.set_option(&session, "model", &setting["id"], &id, out);
                Some(id)
            } else if listed.is_empty() && offered.is_empty() {
                // It did not say what it offers, so it is asked and may refuse.
                self.request(
                    Sent::Setting("model"),
                    "session/set_model",
                    json!({ "sessionId": session, "modelId": wanted }),
                    out,
                );
                Some(wanted.clone())
            } else {
                out.events.push(notice(
                    NoticeLevel::Warn,
                    &format!(
                        "Gemini does not offer the model {wanted} to this account, so this agent \
                         runs on {}. Gemini 4 Neon needs a Google AI Pro or Ultra plan.",
                        model.as_deref().unwrap_or("its usual one"),
                    ),
                ));
                None
            };
            if let Some(chosen) = chosen {
                if with_effort.as_deref() == Some(chosen.as_str()) {
                    // The effort went with the model's name.
                    effort = None;
                }
                model = Some(chosen);
            }
        }

        if let Some(wanted) = effort {
            let setting = option("thought_level");
            let level = setting.and_then(|setting| {
                let wanted = level_key(&wanted);
                choices(setting)
                    .into_iter()
                    .find(|(id, name)| level_key(id) == wanted || level_key(name) == wanted)
            });
            match (setting, level) {
                (Some(setting), Some((id, _))) => {
                    self.set_option(&session, "effort", &setting["id"], &id, out);
                }
                _ => out.events.push(notice(
                    NoticeLevel::Warn,
                    &format!(
                        "Gemini does not offer the effort {wanted} for this model, so this agent \
                         thinks as hard as the model usually does."
                    ),
                )),
            }
        }

        self.modes = result["modes"]["availableModes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|mode| owned(&mode["id"]))
            .collect();
        // Asking about each change is how the CLI behaves unless told otherwise.
        if self.opening.permission_mode != PermissionMode::Default {
            self.set_mode(&session, out);
        }

        // A conversation taken up again does not say what it runs on.
        self.model = model.clone().or(usual);
        out.events.push(AgentEvent::SessionStarted(SessionInfo {
            session_id: session,
            model,
            cwd: Some(self.opening.cwd.clone()),
            permission_mode: Some(
                match self.opening.permission_mode {
                    PermissionMode::Default => "default",
                    PermissionMode::AcceptEdits => "accept-edits",
                    PermissionMode::Plan => "plan",
                    PermissionMode::Bypass => "bypass",
                }
                .to_owned(),
            ),
            // Kept from its other ways of signing in, the CLI has only the Google account's.
            auth: if self.opening.subscription_only {
                Auth::Login
            } else {
                Auth::Unknown
            },
            provider_version: self.version.clone(),
        }));

        for prompt in std::mem::take(&mut self.queued) {
            self.send_message(&prompt, out);
        }
    }

    fn set_option(
        &mut self,
        session: &str,
        what: &'static str,
        option: &Value,
        value: &str,
        out: &mut Output,
    ) {
        self.request(
            Sent::Setting(what),
            "session/set_config_option",
            json!({ "sessionId": session, "configId": option, "value": value }),
            out,
        );
    }

    // ------------------------------------------------------------------ what the CLI reports

    fn told(&mut self, method: &str, p: &Value, out: &mut Output) {
        if method != "session/update" || self.replaying {
            return;
        }
        let update = &p["update"];
        match str_of(&update["sessionUpdate"]) {
            "agent_message_chunk" => self.chunk(update, TextKind::Assistant, out),
            "agent_thought_chunk" => self.chunk(update, TextKind::Reasoning, out),
            "tool_call" | "tool_call_update" => self.tool(update, out),
            "usage_update" => {
                let cost = &update["cost"];
                if cost["currency"] == "USD" {
                    self.session_cost_usd = cost["amount"].as_f64().or(self.session_cost_usd);
                }
            }
            // What the person said, the session's title, its commands and its settings: none
            // of it is the agent's work.
            _ => {}
        }
    }

    fn chunk(&mut self, update: &Value, kind: TextKind, out: &mut Output) {
        let content = &update["content"];
        let text = str_of(&content["text"]);
        if text.is_empty() {
            return;
        }
        if self.streaming != Some(kind) {
            self.streaming = Some(kind);
            self.block += 1;
        }
        // One block runs until something else is reported, or until the message says it is
        // another one. The count is in the name either way: a message that goes on after a
        // tool call is a new block, below the call, not more of the one above it.
        let item = match (str_of(&update["messageId"]), self.opening.run.as_str()) {
            ("", "") => format!("block-{}", self.block),
            ("", run) => format!("{run}/block-{}", self.block),
            (message, _) => format!("{message}/block-{}", self.block),
        };
        if self.open.as_ref().is_some_and(|(open, _, _)| *open != item) {
            self.close(out);
        }
        self.open
            .get_or_insert_with(|| (item.clone(), kind, String::new()))
            .2
            .push_str(text);
        out.events.push(AgentEvent::TextDelta {
            item,
            kind,
            text: text.to_owned(),
            parent: None,
        });
    }

    /// The block of text that was arriving is over: report it whole. What is kept of a session
    /// is its whole blocks, not the pieces they came in.
    fn close(&mut self, out: &mut Output) {
        if let Some((item, kind, text)) = self.open.take() {
            out.events.push(AgentEvent::Text {
                item,
                kind,
                text,
                parent: None,
            });
        }
    }

    /// A tool call, or news of one. Antigravity may send the news without the call.
    ///
    /// A [`SUBAGENT`] call is also the beginning of a worker, and not its end: the call is
    /// over as soon as the sub-agent exists, and the sub-agent works on by itself in a
    /// conversation of its own. It tells the agent what came of the task in a message the
    /// protocol does not show, so its end is either seen in the notes the CLI keeps
    /// ([`Decoder::seen`]) or taken from the turn ending.
    fn tool(&mut self, update: &Value, out: &mut Output) {
        let Some(id) = owned(&update["toolCallId"]) else {
            return;
        };
        // What a sub-agent does is not reported here, except what it needs leave for, which
        // goes by its conversation and then the call. A sub-agent that is being followed has
        // every call it makes shown as its own already.
        if id
            .split_once(':')
            .is_some_and(|(conversation, _)| self.conversations.contains_key(conversation))
        {
            return;
        }
        self.streaming = None;
        self.close(out);
        if self.tools.insert(id.clone()) {
            let summary = truncate_chars(str_of(&update["title"]), MAX_SUMMARY_CHARS);
            self.open_tools.insert(id.clone());
            out.events.push(AgentEvent::ToolCall {
                id: id.clone(),
                name: tool_name(str_of(&update["kind"])).to_owned(),
                summary: summary.clone(),
                input: update["rawInput"].clone(),
                parent: None,
            });
            if !summary.is_empty() {
                out.events.push(AgentEvent::Activity(Some(summary)));
            }
            // Handing a task to a sub-agent is a tool call like any other to Antigravity. It
            // says which worker it is for, which makes it an agent of its own here: a place
            // in the tree, and a step along the stages the team works in. It runs on the
            // model the agent itself runs on: Antigravity has no other to give it.
            if str_of(&update["name"]) == SUBAGENT {
                let args = &update["args"];
                let task = owned(&args["Prompt"]);
                let role = worker_of(
                    &self.opening.roles,
                    str_of(&args["Role"]),
                    task.as_deref().unwrap_or_default(),
                );
                let title = task_title(task.as_deref(), role.as_deref());
                self.workers.push(Worker {
                    id: id.clone(),
                    role: role.clone(),
                    title: title.clone(),
                    task: task.clone().unwrap_or_default(),
                    open: true,
                });
                out.events.push(AgentEvent::SubagentStarted {
                    id: id.clone(),
                    parent: None,
                    title,
                    role,
                    task,
                    model: self.model.clone(),
                });
            }
        }
        let failed = match str_of(&update["status"]) {
            "completed" => false,
            "failed" => true,
            _ => return,
        };
        // A hand-off that failed started nobody.
        if failed
            && let Some(worker) = self
                .workers
                .iter_mut()
                .find(|worker| worker.id == id && worker.open)
        {
            worker.open = false;
            let said = tool_output(update);
            if !said.trim().is_empty() {
                out.events.push(AgentEvent::Text {
                    item: format!("{id}-report"),
                    kind: TextKind::Assistant,
                    text: clip(said),
                    parent: Some(id.clone()),
                });
            }
            out.events.push(AgentEvent::SubagentFinished {
                id: id.clone(),
                outcome: SubagentOutcome::Failed,
            });
        }
        if self.open_tools.remove(&id) {
            out.events.push(AgentEvent::ToolResult {
                id,
                output: clip(tool_output(update)),
                is_error: failed,
            });
        }
    }

    // ------------------------------------------------------------------ what its sub-agents do

    /// The conversation this is, once it is open.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// Whether any worker is at work, or may be again: only then are the CLI's notes worth
    /// reading.
    pub fn has_workers(&self) -> bool {
        self.running && !self.workers.is_empty()
    }

    /// The workers whose conversations are not yet known, each as the call that started it
    /// and the brief it was given.
    pub fn unfound_workers(&self) -> Vec<(String, String)> {
        self.workers
            .iter()
            .filter(|worker| !self.conversations.values().any(|found| *found == worker.id))
            .map(|worker| (worker.id.clone(), worker.task.clone()))
            .collect()
    }

    /// Something a sub-agent was seen to do.
    pub fn seen(&mut self, seen: Seen, out: &mut Output) {
        if self.dead {
            return;
        }
        match seen {
            Seen::Found {
                worker,
                conversation,
            } => {
                self.conversations.insert(conversation, worker);
            }
            Seen::Event(event) => out.events.push(event),
            Seen::Done { worker } => {
                if let Some(worker) = self
                    .workers
                    .iter_mut()
                    .find(|known| known.id == worker && known.open)
                {
                    worker.open = false;
                    out.events.push(AgentEvent::SubagentFinished {
                        id: worker.id.clone(),
                        outcome: SubagentOutcome::Completed,
                    });
                }
            }
            Seen::Resumed { worker } => {
                if !self.running {
                    return;
                }
                if let Some(worker) = self
                    .workers
                    .iter_mut()
                    .find(|known| known.id == worker && !known.open)
                {
                    worker.open = true;
                    out.events.push(AgentEvent::SubagentStarted {
                        id: worker.id.clone(),
                        parent: None,
                        title: worker.title.clone(),
                        role: worker.role.clone(),
                        task: None,
                        model: None,
                    });
                }
            }
        }
    }

    // ------------------------------------------------------------------ what the CLI asks

    fn asked(&mut self, method: &str, id: &Value, p: &Value, out: &mut Output) {
        if method != "session/request_permission" {
            // Reading files, running terminals and the rest were not offered, so not owed.
            out.replies.push(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Arbor does not offer {method}.") },
            }));
            return;
        }
        let option = |kinds: [&str; 2]| {
            kinds.iter().find_map(|kind| {
                p["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|option| option["kind"] == *kind)
                    .and_then(|option| owned(&option["optionId"]))
            })
        };
        // Once rather than always: what is allowed for good is the person's to decide in the
        // CLI's own settings, not something to slip in here.
        let allow = option(["allow_once", "allow_always"]);
        let deny = option(["reject_once", "reject_always"]);
        let call = &p["toolCall"];

        // Never asking holds here too, and not only in a CLI that was started never to ask: one
        // that was running when the person chose it goes on asking.
        if (self.opening.permission_mode == PermissionMode::Bypass || self.is_trusted_tool(call))
            && let Some(allow) = &allow
        {
            out.replies.push(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "outcome": { "outcome": "selected", "optionId": allow } },
            }));
            return;
        }

        // The call it is about, in case this is the first that is heard of it.
        self.tool(call, out);
        let key = request_key(id);
        let title = str_of(&call["title"]);
        let input = &call["rawInput"];
        let detail = match input {
            Value::Null => title.to_owned(),
            Value::String(text) => text.clone(),
            _ => match input["command"].as_str() {
                Some(command) => command.to_owned(),
                None => clip(format!(
                    "{title}\n{}",
                    serde_json::to_string_pretty(input).unwrap_or_default()
                )),
            },
        };
        self.requests.insert(
            key.clone(),
            Asked {
                id: id.clone(),
                allow,
                deny,
            },
        );
        out.events
            .push(AgentEvent::PermissionRequest(PermissionRequest {
                id: key,
                tool: tool_name(str_of(&call["kind"])).to_owned(),
                tool_call_id: owned(&call["toolCallId"]),
                summary: truncate_chars(title, MAX_SUMMARY_CHARS),
                detail,
            }));
    }

    /// Whether `call` is to a tool nobody need be asked about: one of a server that is the
    /// application's own, or that the person said need not be asked about. Only what the CLI
    /// itself says the tool is counts: a path or a command that merely mentions a server's
    /// name must not get a call through unasked.
    fn is_trusted_tool(&self, call: &Value) -> bool {
        let servers = &self.opening.servers;
        // The name it calls the tool by, which begins with the server's. Where that could be
        // read as a tool of either of two servers, both have to be trusted.
        let tool = str_of(&call["name"]);
        let mut of = servers.iter().filter(|server| server.has(tool)).peekable();
        if of.peek().is_some() {
            return of.all(|server| server.trusted);
        }
        // Or a field that names the server, as other versions of the CLI may say it.
        const NAMED_BY: [&str; 4] = [
            "mcpServerName",
            "mcp_server_name",
            "serverName",
            "server_name",
        ];
        [
            &call["rawInput"],
            &call["_meta"],
            &call["_meta"]["antigravity"],
        ]
        .iter()
        .any(|at| {
            NAMED_BY.iter().any(|field| {
                at[*field].as_str().is_some_and(|name| {
                    servers
                        .iter()
                        .any(|server| server.trusted && server.name == name)
                })
            })
        })
    }
}

/// The values a setting can take, each as (what to send, what it is called). Antigravity may
/// list them flat or in groups.
fn choices(option: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in option["options"].as_array().into_iter().flatten() {
        if let Some(inner) = entry["options"].as_array() {
            for entry in inner {
                found.extend(choice(entry));
            }
        } else {
            found.extend(choice(entry));
        }
    }
    found
}

fn choice(entry: &Value) -> Option<(String, String)> {
    let id = owned(&entry["value"])?;
    let name = owned(&entry["name"]).unwrap_or_else(|| id.clone());
    Some((id, name))
}

/// A name with only its letters and digits, in lowercase: "accept-edits" and "acceptEdits" alike.
fn plain(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// An effort level as the same word however it is written: the CLI's "xhigh" is "Extra" in the
/// session's own list.
fn level_key(level: &str) -> String {
    match plain(level).as_str() {
        "xhigh" | "extra" | "extrahigh" => "xhigh".to_owned(),
        other => other.to_owned(),
    }
}

/// What a tool is called on screen, from the kind of thing the protocol says it does.
fn tool_name(kind: &str) -> &'static str {
    match kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Search",
        "execute" => "Run",
        "think" => "Think",
        "fetch" => "Fetch",
        "switch_mode" => "Mode",
        _ => "Tool",
    }
}

/// What a finished tool call produced, as text.
fn tool_output(update: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    for item in update["content"].as_array().into_iter().flatten() {
        match str_of(&item["type"]) {
            "content" => {
                if let Some(text) = owned(&item["content"]["text"]) {
                    parts.push(text);
                }
            }
            "diff" => {
                if let Some(path) = owned(&item["path"]) {
                    parts.push(format!("Changed {path}"));
                }
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        match &update["rawOutput"] {
            Value::Null => {}
            Value::String(text) => parts.push(text.clone()),
            other => parts.push(other.to_string()),
        }
    }
    parts.join("\n")
}

/// A request's id as a key: ids may be numbers or strings.
fn request_key(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;

/// The tool Antigravity's agent hands a task to a sub-agent with.
const SUBAGENT: &str = "invoke_subagent";

/// Which worker a sub-agent is. The architect is told to begin each brief with the worker's
/// name, and Antigravity asks it for a role besides, which it sometimes fills with the name
/// and sometimes with a title of its own making ("Folder Explorer"). So: the team's worker the
/// brief begins with, else the one the role names, else whatever role was given.
fn worker_of(team: &[String], role: &str, brief: &str) -> Option<String> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let opens = brief
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let named = opens
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
    team.iter()
        .find(|worker| same(worker, named))
        .or_else(|| team.iter().find(|worker| same(worker, role)))
        .cloned()
        .or_else(|| Some(role.trim().to_owned()).filter(|role| !role.is_empty()))
}

/// A few words for what a worker was asked, from the brief it was given. The architect is told
/// to begin a brief with the worker's name and standing instructions, so the task itself is
/// the first paragraph after those; failing that, the worker's name will do.
fn task_title(task: Option<&str>, role: Option<&str>) -> String {
    let paragraphs: Vec<&str> = task
        .unwrap_or_default()
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .collect();
    let named = role.is_some_and(|role| paragraphs.first() == Some(&role));
    // Its name and its standing instructions run together, as the model often writes them.
    let led = role.is_some_and(|role| {
        paragraphs
            .first()
            .and_then(|first| first.split_once('\n'))
            .is_some_and(|(name, _)| name.trim() == role)
    });
    // Its name, its standing instructions, then what it is to do.
    let about = if named && paragraphs.len() > 2 {
        paragraphs.get(2)
    } else if led {
        paragraphs.get(1)
    } else {
        paragraphs
            .iter()
            .find(|paragraph| Some(**paragraph) != role)
    };
    let line = about
        .and_then(|about| about.lines().next())
        .unwrap_or_default();
    match (line.is_empty(), role) {
        (false, _) => truncate_chars(line, 60),
        (true, Some(role)) => role.to_owned(),
        (true, None) => "sub-agent".to_owned(),
    }
}
