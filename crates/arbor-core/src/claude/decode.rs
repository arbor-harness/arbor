//! Claude Code's headless protocol, as a pure state machine.
//!
//! [`Decoder::line`] turns one line of `--output-format stream-json` into [`AgentEvent`]s, and
//! [`Decoder::command`] turns an [`AgentCommand`] into the lines Claude Code reads on stdin.
//! Nothing here does I/O, so the whole protocol is testable from captured output.
//!
//! The format gains fields and event types between Claude Code releases, so everything is read
//! leniently from `serde_json::Value` and anything unrecognised is skipped.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::agent::{Addresses, AgentCommand, AgentSpec, PermissionMode, ServerReport};
use crate::event::{
    AgentEvent, Auth, NoticeLevel, PermissionRequest, RateLimit, RateWindow, SessionInfo,
    SubagentOutcome, TextKind, TurnOutcome, TurnSummary,
};
use crate::wire::{
    MAX_SUMMARY_CHARS, clip, display_name, encoded, notice, owned, prefixed, relative, str_of,
    truncate_chars,
};

#[derive(Debug, Default)]
pub(crate) struct Output {
    pub events: Vec<AgentEvent>,
    /// JSON values to write to the CLI's stdin, one per line.
    pub replies: Vec<Value>,
}

#[derive(Debug, Default)]
pub(crate) struct Decoder {
    running: bool,
    /// The CLI said the model did not answer and that it is trying again.
    retrying: bool,
    interrupting: bool,
    announced: Option<SessionInfo>,
    /// Blocks seen streaming whose complete message has not arrived yet, per API message id.
    open_blocks: HashMap<String, Vec<OpenBlock>>,
    last_message_id: Option<String>,
    /// Permission requests awaiting an answer: request id -> the tool input to echo back.
    pending: HashMap<String, Value>,
    /// Sub-agents announced so far, keyed by the tool call that started them.
    subagents: HashMap<String, Subagent>,
    /// Calls asking to be woken later that have not been answered: the call -> in how many
    /// seconds, or `None` to call it off.
    wakeups: HashMap<String, Option<u64>>,
    /// Claude Code's task id for a sub-agent -> the tool call that started it.
    task_owners: HashMap<String, String>,
    /// Changes of model or effort the CLI was asked for and has not answered: request id ->
    /// what was asked, in words.
    switching: HashMap<String, &'static str>,
    /// The tool servers this agent was given, by name.
    servers: Vec<String>,
    /// Those of them whose tools are asked about first, except the ones that only read.
    asking: Vec<String>,
    /// For each of those the CLI has been asked about: the tools it marks as only reading.
    /// Forgotten as each turn begins, so that a server which changes what it says of a tool
    /// is believed for no longer than a turn.
    reading: HashMap<String, HashSet<String>>,
    /// The CLI's other servers, by name, as it last listed them. A tool belongs to the server
    /// with the longest name that fits, and one of these may fit better than one of ours.
    others: Vec<String>,
    /// The question to the CLI of what its servers' tools are, while it is unanswered.
    listing: Option<String>,
    /// The CLI will not say what its servers' tools are: it refused, or never answered. It
    /// is not asked again, and every tool of those servers is put to the person.
    silent: bool,
    /// Requests to use a tool that wait for that answer, each as the CLI sent it.
    held: Vec<Value>,
    /// Servers that have been said not to be reachable, so that it is said once.
    unreachable: HashSet<String>,
    /// Where the servers this agent was given are, to be kept out of what is shown of it.
    addresses: Addresses,
    /// The folder of files the person attached, which the agent reads without being asked.
    attachments: Option<PathBuf>,
    next_id: u64,
}

#[derive(Debug, Default)]
struct Subagent {
    /// Keeps running after the call that started it has returned.
    background: bool,
    /// Claude Code reports this one's lifecycle itself, so the call's result is not the end.
    tracked: bool,
    model_known: bool,
    finished: bool,
}

#[derive(Debug)]
struct OpenBlock {
    index: u64,
    kind: TextKind,
    item: String,
}

impl Decoder {
    /// For an agent started with `spec`.
    pub fn new(spec: &AgentSpec) -> Self {
        Self {
            servers: spec
                .tool_servers
                .iter()
                .map(|server| server.name.clone())
                .collect(),
            asking: spec
                .tool_servers
                .iter()
                .filter(|server| !server.trusted)
                .map(|server| server.name.clone())
                .collect(),
            addresses: Addresses::of(&spec.tool_servers),
            attachments: spec.attachments.clone(),
            ..Self::default()
        }
    }

    /// Where the servers this agent was given are.
    pub fn addresses(&self) -> &Addresses {
        &self.addresses
    }

    pub fn line(&mut self, line: &str, out: &mut Output) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            // Not protocol: the CLI printing a plain message, usually an error.
            out.events.push(notice(NoticeLevel::Warn, line));
            return;
        };
        match str_of(&v["type"]) {
            "system" => self.system(&v, out),
            "stream_event" => self.stream_event(&v, out),
            "assistant" => self.assistant(&v, out),
            "user" => self.user(&v, out),
            "result" => self.result(&v, out),
            "control_request" => self.control_request(&v, out),
            "control_response" => self.control_response(&v["response"], out),
            "control_cancel_request" => {
                let Some(id) = v["request_id"].as_str() else {
                    return;
                };
                // One that was never shown is simply dropped.
                self.held.retain(|held| held["request_id"] != id);
                if self.pending.remove(id).is_some() {
                    out.events
                        .push(AgentEvent::PermissionCancelled { id: id.to_owned() });
                }
            }
            "rate_limit_event" => rate_limit(&v["rate_limit_info"], out),
            _ => {}
        }
    }

    pub fn command(&mut self, command: AgentCommand, out: &mut Output) {
        match command {
            AgentCommand::Prompt(prompt) => {
                // Images first, then what is said of them.
                let mut content: Vec<Value> = encoded(&prompt.images, &mut out.events)
                    .into_iter()
                    .map(|(kind, data)| {
                        json!({
                            "type": "image",
                            "source": { "type": "base64", "media_type": kind, "data": data },
                        })
                    })
                    .collect();
                // A block of text with nothing in it is refused.
                if content.is_empty() || !prompt.text.is_empty() {
                    content.push(json!({ "type": "text", "text": prompt.text }));
                }
                out.replies.push(json!({
                    "type": "user",
                    "message": { "role": "user", "content": content },
                }));
                self.mark_running(out);
            }
            AgentCommand::Interrupt => {
                if self.running {
                    self.interrupting = true;
                    self.next_id += 1;
                    out.replies.push(json!({
                        "type": "control_request",
                        "request_id": format!("arbor-{}", self.next_id),
                        "request": { "subtype": "interrupt" },
                    }));
                }
            }
            AgentCommand::Permission { id, allow } => {
                // Absent means the CLI already withdrew the request; answering would be noise.
                let Some(input) = self.pending.remove(&id) else {
                    return;
                };
                let decision = if allow {
                    json!({ "behavior": "allow", "updatedInput": input })
                } else {
                    json!({ "behavior": "deny", "message": "The user denied this action." })
                };
                out.replies.push(control_success(&id, decision));
            }
            AgentCommand::SetModel {
                model,
                effort,
                fast,
            } => {
                // "default" is how the CLI's own list names leaving the choice to it.
                let model = model.filter(|model| model != "default");
                for (what, request) in [
                    ("model", json!({ "subtype": "set_model", "model": model })),
                    (
                        "effort",
                        json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } }),
                    ),
                    // The same setting the agent is started with, which the running CLI
                    // takes too.
                    (
                        "fast mode",
                        json!({ "subtype": "apply_flag_settings", "settings": { "fastMode": fast } }),
                    ),
                ] {
                    self.next_id += 1;
                    let id = format!("arbor-{}", self.next_id);
                    out.replies.push(json!({
                        "type": "control_request",
                        "request_id": id,
                        "request": request,
                    }));
                    self.switching.insert(id, what);
                }
            }
            AgentCommand::SetPermissionMode(mode) => {
                let mode = match mode {
                    PermissionMode::Default => "default",
                    PermissionMode::AcceptEdits => "acceptEdits",
                    PermissionMode::Plan => "plan",
                    PermissionMode::Bypass => "bypassPermissions",
                };
                self.next_id += 1;
                let id = format!("arbor-{}", self.next_id);
                out.replies.push(json!({
                    "type": "control_request",
                    "request_id": id,
                    "request": { "subtype": "set_permission_mode", "mode": mode },
                }));
                self.switching.insert(id, "permission setting");
            }
            AgentCommand::Shutdown => {}
        }
    }

    /// The CLI's answer to something it was asked: what tools its servers have, or a change of
    /// model or effort, where one that took is shown at once and one that did not is said.
    fn control_response(&mut self, response: &Value, out: &mut Output) {
        if self.listing.as_deref() == Some(str_of(&response["request_id"])) {
            self.listing = None;
            return self.listed(response, out);
        }
        let Some(what) = self.switching.remove(str_of(&response["request_id"])) else {
            return;
        };
        // An agent started by an Arbor from before the setting could be changed this way.
        if response["subtype"] == "error" && response["error_code"] == "bypass_not_launched" {
            out.events.push(notice(
                NoticeLevel::Warn,
                "This agent was started in a way that cannot be changed to never asking while \
                 it runs. Stop this feature and continue it, and it asks for nothing.",
            ));
            return;
        }
        if response["subtype"] == "error" {
            out.events.push(notice(
                NoticeLevel::Error,
                &format!(
                    "The {what} was not changed: {}.",
                    str_of(&response["error"]).trim_end_matches('.')
                ),
            ));
            return;
        }
        // The model it now runs on. It says so again at its next turn; this is sooner.
        if let Some(model) = owned(&response["response"]["model"])
            && let Some(info) = &mut self.announced
            && info.model.as_deref() != Some(model.as_str())
        {
            info.model = Some(model);
            out.events.push(AgentEvent::SessionStarted(info.clone()));
        }
    }

    /// The model has answered: it is no longer being waited on.
    fn answered(&mut self, out: &mut Output) {
        if std::mem::take(&mut self.retrying) {
            out.events.push(AgentEvent::Activity(None));
        }
    }

    fn mark_running(&mut self, out: &mut Output) {
        if !self.running {
            self.running = true;
            out.events.push(AgentEvent::TurnStarted);
        }
    }

    fn system(&mut self, v: &Value, out: &mut Output) {
        match str_of(&v["subtype"]) {
            // Repeated at the start of every turn, so only changes are announced.
            "init" => {
                let info = SessionInfo {
                    session_id: str_of(&v["session_id"]).to_owned(),
                    model: owned(&v["model"]),
                    cwd: owned(&v["cwd"]),
                    permission_mode: owned(&v["permissionMode"]),
                    auth: match v["apiKeySource"].as_str() {
                        Some("none" | "oauth") => Auth::Login,
                        Some(source) => Auth::ApiKey(source.to_owned()),
                        None => Auth::Unknown,
                    },
                    provider_version: owned(&v["claude_code_version"]),
                };
                if self.announced.as_ref() != Some(&info) {
                    self.announced = Some(info.clone());
                    out.events.push(AgentEvent::SessionStarted(info));
                }
                self.reading.clear();
                self.servers_reported(&v["mcp_servers"], out);
            }
            "status" => {
                if v["status"].is_string() {
                    self.mark_running(out);
                }
            }
            "task_summary" => out.events.push(AgentEvent::Activity(owned(&v["detail"]))),
            // The model's service did not answer and the CLI is trying again, which can go on
            // for minutes with nothing else to show for it.
            "api_retry" => {
                let why = match (str_of(&v["error"]), v["error_status"].as_u64()) {
                    ("", Some(status)) => format!(" (error {status})"),
                    ("", None) => String::new(),
                    (error, _) => format!(" ({})", error.replace('_', " ")),
                };
                let tries = match (v["attempt"].as_u64(), v["max_retries"].as_u64()) {
                    (Some(attempt), Some(most)) => format!(", try {attempt} of {most}"),
                    _ => String::new(),
                };
                self.retrying = true;
                out.events.push(AgentEvent::Activity(Some(format!(
                    "Waiting for the model to answer{why}{tries}"
                ))));
            }
            // Everything left running behind the turns. Sub-agents are shown as agents.
            "background_tasks_changed" => {
                let tasks = v["tasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|task| str_of(&task["task_type"]) != "local_agent")
                    .map(|task| owned(&task["description"]).unwrap_or_else(|| "a command".into()))
                    .collect();
                out.events.push(AgentEvent::Background(tasks));
            }
            // The lifecycle of a sub-agent, which Claude Code calls a task.
            "task_started" => {
                if str_of(&v["task_type"]) != "local_agent" {
                    return;
                }
                let (Some(id), Some(task)) = (owned(&v["tool_use_id"]), owned(&v["task_id"]))
                else {
                    return;
                };
                self.task_owners.insert(task, id.clone());
                if !self.subagents.contains_key(&id) {
                    // Normally announced by the call that started it; this is the fallback.
                    out.events.push(AgentEvent::SubagentStarted {
                        id: id.clone(),
                        parent: None,
                        role: owned(&v["subagent_type"]),
                        title: owned(&v["description"]).unwrap_or_else(|| "sub-agent".into()),
                        task: owned(&v["prompt"]),
                        model: None,
                    });
                }
                let subagent = self.subagents.entry(id).or_default();
                subagent.tracked = true;
                subagent.background = v["is_backgrounded"].as_bool().unwrap_or(false);
            }
            "task_progress" => {
                let Some(id) = owned(&v["tool_use_id"]) else {
                    return;
                };
                if self.subagents.get(&id).is_some_and(|s| !s.finished) {
                    out.events.push(AgentEvent::SubagentProgress {
                        id,
                        activity: owned(&v["description"]),
                        model: None,
                        tokens: v["usage"]["total_tokens"].as_u64(),
                        tool_uses: v["usage"]["tool_uses"].as_u64(),
                    });
                }
            }
            "task_updated" | "task_notification" => {
                let status = match str_of(&v["subtype"]) {
                    "task_updated" => str_of(&v["patch"]["status"]),
                    _ => str_of(&v["status"]),
                };
                let outcome = match status {
                    "completed" => SubagentOutcome::Completed,
                    "failed" => SubagentOutcome::Failed,
                    "killed" | "stopped" | "cancelled" => SubagentOutcome::Stopped,
                    _ => return,
                };
                let id = owned(&v["tool_use_id"])
                    .or_else(|| self.task_owners.get(str_of(&v["task_id"])).cloned());
                if let Some(id) = id {
                    if let Some(tokens) = v["usage"]["total_tokens"].as_u64()
                        && self.subagents.get(&id).is_some_and(|s| !s.finished)
                    {
                        out.events.push(AgentEvent::SubagentProgress {
                            id: id.clone(),
                            activity: None,
                            model: None,
                            tokens: Some(tokens),
                            tool_uses: v["usage"]["tool_uses"].as_u64(),
                        });
                    }
                    self.finish_subagent(&id, outcome, out);
                }
            }
            "post_turn_summary" => {
                if let Some(text) = owned(&v["status_detail"]) {
                    out.events.push(AgentEvent::Headline {
                        text,
                        needs_action: owned(&v["needs_action"]),
                    });
                }
            }
            "permission_denied" => {
                if let Some(message) = owned(&v["message"]) {
                    out.events.push(notice(NoticeLevel::Warn, &message));
                }
            }
            "compact_boundary" => out
                .events
                .push(notice(NoticeLevel::Info, "Context compacted")),
            _ => {}
        }
    }

    /// Partial output: only text and reasoning are surfaced as they stream. Tool calls are
    /// reported once complete, from the `assistant` message.
    fn stream_event(&mut self, v: &Value, out: &mut Output) {
        if !v["parent_tool_use_id"].is_null() {
            return;
        }
        self.mark_running(out);
        self.answered(out);
        let event = &v["event"];
        if str_of(&event["type"]) == "message_start" {
            self.last_message_id = owned(&event["message"]["id"]);
        }
        let Some(message_id) = owned(&v["api_message_id"]).or_else(|| self.last_message_id.clone())
        else {
            return;
        };
        let index = event["index"].as_u64().unwrap_or(0);
        match str_of(&event["type"]) {
            "content_block_start" => {
                let kind = match str_of(&event["content_block"]["type"]) {
                    "text" => TextKind::Assistant,
                    "thinking" => TextKind::Reasoning,
                    _ => return,
                };
                self.open_block(&message_id, index, kind);
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let (kind, text) = match str_of(&delta["type"]) {
                    "text_delta" => (TextKind::Assistant, str_of(&delta["text"])),
                    "thinking_delta" => (TextKind::Reasoning, str_of(&delta["thinking"])),
                    _ => return,
                };
                if text.is_empty() {
                    return;
                }
                let item = self.open_block(&message_id, index, kind);
                out.events.push(AgentEvent::TextDelta {
                    item,
                    kind,
                    text: text.to_owned(),
                    parent: None,
                });
            }
            _ => {}
        }
    }

    /// The item id for a streaming block, registering it on first sight.
    fn open_block(&mut self, message_id: &str, index: u64, kind: TextKind) -> String {
        let blocks = self.open_blocks.entry(message_id.to_owned()).or_default();
        if let Some(block) = blocks.iter().find(|b| b.index == index) {
            return block.item.clone();
        }
        let item = format!("{message_id}/{index}");
        blocks.push(OpenBlock {
            index,
            kind,
            item: item.clone(),
        });
        item
    }

    /// A complete message, which Claude Code emits once per finished content block.
    fn assistant(&mut self, v: &Value, out: &mut Output) {
        let parent = owned(&v["parent_tool_use_id"]);
        self.mark_running(out);
        if parent.is_none() {
            self.answered(out);
        }
        let message = &v["message"];
        let message_id = str_of(&message["id"]);
        // A sub-agent's own messages are the only place that says which model it really runs.
        if let Some(id) = &parent
            && let Some(model) = owned(&message["model"])
            && let Some(subagent) = self.subagents.get_mut(id)
            && !subagent.model_known
        {
            subagent.model_known = true;
            out.events.push(AgentEvent::SubagentProgress {
                id: id.clone(),
                activity: None,
                model: Some(model),
                tokens: None,
                tool_uses: None,
            });
        }
        for block in message["content"].as_array().into_iter().flatten() {
            match str_of(&block["type"]) {
                "text" => {
                    let text = str_of(&block["text"]);
                    self.text_block(message_id, TextKind::Assistant, text, &parent, out);
                }
                "thinking" => {
                    let text = str_of(&block["thinking"]);
                    self.text_block(message_id, TextKind::Reasoning, text, &parent, out);
                }
                "tool_use" | "server_tool_use" => {
                    let name = str_of(&block["name"]);
                    let id = str_of(&block["id"]);
                    let input = block["input"].clone();
                    let shown = display_name(name);
                    // Delegation: the call is also the birth of a sub-agent.
                    let subagent = matches!(name, "Agent" | "Task").then(|| {
                        let role = owned(&input["subagent_type"]);
                        AgentEvent::SubagentStarted {
                            id: id.to_owned(),
                            parent: parent.clone(),
                            title: owned(&input["description"])
                                .or_else(|| role.clone())
                                .unwrap_or_else(|| "sub-agent".into()),
                            role,
                            task: owned(&input["prompt"]),
                            model: owned(&input["model"]),
                        }
                    });
                    let background = input["run_in_background"].as_bool().unwrap_or(false);
                    if name == "ScheduleWakeup" && parent.is_none() {
                        let stop = input["stop"].as_bool().unwrap_or(false);
                        let secs = input["delaySeconds"].as_u64().filter(|_| !stop);
                        self.wakeups.insert(id.to_owned(), secs);
                    }
                    out.events.push(AgentEvent::ToolCall {
                        id: id.to_owned(),
                        name: shown,
                        summary: summarize(name, &input, self.cwd()),
                        input,
                        parent: parent.clone(),
                    });
                    if let Some(started) = subagent {
                        out.events.push(started);
                        self.subagents.entry(id.to_owned()).or_default().background = background;
                    }
                }
                _ => {}
            }
        }
    }

    fn text_block(
        &mut self,
        message_id: &str,
        kind: TextKind,
        text: &str,
        parent: &Option<String>,
        out: &mut Output,
    ) {
        // The complete block replaces the oldest streamed block of the same kind. Matching by
        // kind rather than position survives blocks that never streamed.
        let streamed = self.open_blocks.get_mut(message_id).and_then(|blocks| {
            let at = blocks.iter().position(|b| b.kind == kind)?;
            Some(blocks.remove(at).item)
        });
        if streamed.is_none() && text.trim().is_empty() {
            return;
        }
        let item = streamed.unwrap_or_else(|| {
            self.next_id += 1;
            format!("{message_id}/final-{}", self.next_id)
        });
        out.events.push(AgentEvent::Text {
            item,
            kind,
            text: text.to_owned(),
            parent: parent.clone(),
        });
    }

    /// Tool results come back as `user` messages.
    fn user(&mut self, v: &Value, out: &mut Output) {
        for block in v["message"]["content"].as_array().into_iter().flatten() {
            if str_of(&block["type"]) != "tool_result" {
                continue;
            }
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let is_error = block["is_error"].as_bool().unwrap_or(false);
            if let Some(asked) = self.wakeups.remove(id)
                && !is_error
            {
                // The CLI says when it will really be, which is not always what was asked.
                let said = flatten_content(&block["content"]);
                let told = said
                    .split_once("(in ")
                    .and_then(|(_, rest)| rest.split_once("s)"))
                    .and_then(|(secs, _)| secs.parse().ok());
                out.events
                    .push(AgentEvent::Wakeup(asked.map(|secs| told.unwrap_or(secs))));
            }
            out.events.push(AgentEvent::ToolResult {
                id: id.to_owned(),
                output: clip(flatten_content(&block["content"])),
                is_error,
            });
            // The result of the call that started a sub-agent. A failed call means it never
            // ran or was cut short. A successful one ends it only if nothing else will say so:
            // a tracked sub-agent reports its own end, and may outlive the call.
            if let Some(subagent) = self.subagents.get(id) {
                if is_error {
                    let outcome = if self.interrupting {
                        SubagentOutcome::Stopped
                    } else {
                        SubagentOutcome::Failed
                    };
                    self.finish_subagent(id, outcome, out);
                } else if !subagent.tracked && !subagent.background {
                    self.finish_subagent(id, SubagentOutcome::Completed, out);
                }
            }
        }
    }

    fn finish_subagent(&mut self, id: &str, outcome: SubagentOutcome, out: &mut Output) {
        if let Some(subagent) = self.subagents.get_mut(id)
            && !subagent.finished
        {
            subagent.finished = true;
            out.events.push(AgentEvent::SubagentFinished {
                id: id.to_owned(),
                outcome,
            });
        }
    }

    fn result(&mut self, v: &Value, out: &mut Output) {
        let is_error = v["is_error"].as_bool().unwrap_or(false);
        let aborted = str_of(&v["terminal_reason"]).starts_with("aborted");
        let outcome = if !is_error {
            TurnOutcome::Completed
        } else if self.interrupting || aborted {
            TurnOutcome::Interrupted
        } else {
            TurnOutcome::Failed(failure_text(v))
        };
        let usage = &v["usage"];
        let tokens = |key: &str| usage[key].as_u64().unwrap_or(0);
        // A sub-agent cannot outlive the turn that is waiting on it. Background ones can.
        let mut cut_short: Vec<String> = self
            .subagents
            .iter()
            .filter(|(_, subagent)| !subagent.finished && !subagent.background)
            .map(|(id, _)| id.clone())
            .collect();
        cut_short.sort();
        for id in cut_short {
            self.finish_subagent(&id, SubagentOutcome::Stopped, out);
        }
        self.subagents.retain(|_, subagent| !subagent.finished);
        let live = &self.subagents;
        self.task_owners.retain(|_, id| live.contains_key(id));

        self.running = false;
        self.interrupting = false;
        self.open_blocks.clear();
        out.events.push(AgentEvent::TurnFinished(TurnSummary {
            outcome,
            duration_ms: v["duration_ms"].as_u64(),
            session_cost_usd: v["total_cost_usd"].as_f64(),
            input_tokens: tokens("input_tokens")
                + tokens("cache_creation_input_tokens")
                + tokens("cache_read_input_tokens"),
            output_tokens: tokens("output_tokens"),
            cache_read_tokens: tokens("cache_read_input_tokens"),
        }));
    }

    /// Requests from the CLI that it blocks on until answered.
    fn control_request(&mut self, v: &Value, out: &mut Output) {
        let Some(request_id) = v["request_id"].as_str() else {
            return;
        };
        let request = &v["request"];
        match str_of(&request["subtype"]) {
            "can_use_tool" => {
                let tool = str_of(&request["tool_name"]);
                let input = request["input"].clone();
                if tool == "AskUserQuestion" {
                    // Answering needs a form this client does not have yet. Declining with a
                    // reason makes the model ask in plain text instead of stalling.
                    let decision = json!({
                        "behavior": "deny",
                        "message": "Interactive question forms are not available in this client. \
                                    Ask the question in plain text and wait for the reply.",
                    });
                    out.replies.push(control_success(request_id, decision));
                    return;
                }
                let attached = |folder: &PathBuf| {
                    input["file_path"]
                        .as_str()
                        .is_some_and(|path| crate::images::is_kept(folder, path))
                };
                if tool == "Read" && self.attachments.as_ref().is_some_and(attached) {
                    // A file the person attached: they handed it over to be read.
                    let decision = json!({ "behavior": "allow", "updatedInput": input });
                    out.replies.push(control_success(request_id, decision));
                    return;
                }
                match self.only_reads(tool) {
                    Some(true) => {
                        // Nothing is changed by it, so nobody need be asked.
                        let decision = json!({ "behavior": "allow", "updatedInput": input });
                        out.replies.push(control_success(request_id, decision));
                    }
                    Some(false) => self.ask(request_id, request, out),
                    None => {
                        // Not known yet which of that server's tools only read: the CLI is
                        // asked, and this waits for its answer.
                        self.held.push(v.clone());
                        if self.listing.is_none() {
                            self.next_id += 1;
                            let id = format!("arbor-{}", self.next_id);
                            out.replies.push(json!({
                                "type": "control_request",
                                "request_id": id,
                                "request": { "subtype": "mcp_status" },
                            }));
                            self.listing = Some(id);
                        }
                    }
                }
            }
            other => out.replies.push(json!({
                "type": "control_response",
                "response": {
                    "subtype": "error",
                    "request_id": request_id,
                    "error": format!("unsupported control request: {other}"),
                },
            })),
        }
    }

    /// Put a request to use a tool to the person.
    fn ask(&mut self, request_id: &str, request: &Value, out: &mut Output) {
        let tool = str_of(&request["tool_name"]);
        let input = request["input"].clone();
        // A tool server's tool by its server as well: the CLI's own name for it leaves that out.
        let shown = match tool.starts_with("mcp__") {
            true => display_name(tool),
            false => owned(&request["display_name"]).unwrap_or_else(|| tool.to_owned()),
        };
        out.events
            .push(AgentEvent::PermissionRequest(PermissionRequest {
                id: request_id.to_owned(),
                tool: shown,
                tool_call_id: owned(&request["tool_use_id"]),
                summary: summarize(tool, &input, self.cwd()),
                detail: describe(tool, &input, self.cwd()),
            }));
        self.pending.insert(request_id.to_owned(), input);
    }

    /// Whether `tool` is one that need not be asked about because it only reads: `Some(true)`
    /// for a tool its server marks so, where that server is one the person set up and left to
    /// be asked about. `Some(false)` for everything that is asked about as usual. `None` when
    /// the CLI has yet to say what that server's tools are.
    fn only_reads(&self, tool: &str) -> Option<bool> {
        let Some((server, name)) = self.asked_about(tool) else {
            return Some(false);
        };
        if self.silent {
            return Some(false);
        }
        self.reading.get(server).map(|reads| reads.contains(name))
    }

    /// If `tool` is a tool of a server the person set up and left to be asked about: that
    /// server, and the tool by its own name.
    fn asked_about<'a>(&'a self, tool: &'a str) -> Option<(&'a str, &'a str)> {
        let of = |server: &str| -> Option<&'a str> {
            tool.strip_prefix("mcp__")?
                .strip_prefix(server)?
                .strip_prefix("__")
        };
        let (server, name) = self
            .asking
            .iter()
            .find_map(|server| Some((server.as_str(), of(server)?)))?;
        // `mcp__linear__x__search` is the tool `search` of a server called `linear__x`, if the
        // CLI has one, and not our `linear`'s.
        let anothers = self
            .others
            .iter()
            .any(|other| other.len() > server.len() && of(other).is_some());
        (!anothers).then_some((server, name))
    }

    /// Whether the CLI has been asked what its servers' tools are and has yet to answer.
    pub fn is_listing(&self) -> bool {
        self.listing.is_some()
    }

    /// The CLI has been too long over saying what its servers' tools are. The requests that
    /// waited on it are put to the person, and it is not waited on for those servers again.
    pub fn give_up_listing(&mut self, out: &mut Output) {
        if self.listing.take().is_some() {
            self.silent = true;
            self.listed(&Value::Null, out);
        }
    }

    /// The CLI has said what tools its servers have, or that it cannot say. Either way the
    /// requests that waited on it are settled now.
    fn listed(&mut self, response: &Value, out: &mut Output) {
        // An older CLI does not know the question, and says so.
        if response["subtype"] == "error" {
            self.silent = true;
        }
        let servers = response["response"]["mcpServers"].as_array();
        if let Some(servers) = servers {
            self.others = servers
                .iter()
                .filter_map(|server| owned(&server["name"]))
                .filter(|name| !self.asking.contains(name))
                .collect();
        }
        for server in servers
            .into_iter()
            .flatten()
            .filter(|server| server["status"] == "connected")
        {
            let name = str_of(&server["name"]);
            if !self.asking.iter().any(|asking| asking == name) {
                continue;
            }
            let reads = server["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|tool| tool["annotations"]["readOnly"].as_bool().unwrap_or(false))
                .filter_map(|tool| owned(&tool["name"]))
                .collect();
            self.reading.insert(name.to_owned(), reads);
        }
        for held in std::mem::take(&mut self.held) {
            let (Some(request_id), request) = (held["request_id"].as_str(), &held["request"])
            else {
                continue;
            };
            let tool = str_of(&request["tool_name"]);
            match self.only_reads(tool) {
                Some(true) => {
                    let decision = json!({ "behavior": "allow", "updatedInput": request["input"] });
                    out.replies.push(control_success(request_id, decision));
                }
                Some(false) => self.ask(request_id, request, out),
                None => {
                    // The CLI said nothing of that server, as an older one that does not know
                    // the question would not. Its tools are all asked about from here on.
                    if let Some(server) =
                        self.asked_about(tool).map(|(server, _)| server.to_owned())
                    {
                        self.reading.insert(server, HashSet::new());
                    }
                    self.ask(request_id, request, out);
                }
            }
        }
    }

    /// What the CLI says, as each turn begins, of the tool servers it has. One of those this
    /// agent was given that cannot be reached is said, once for as long as it stays that way.
    fn servers_reported(&mut self, servers: &Value, out: &mut Output) {
        for server in servers.as_array().into_iter().flatten() {
            let name = str_of(&server["name"]);
            if !self.servers.iter().any(|given| given == name) {
                continue;
            }
            let why = match str_of(&server["status"]) {
                "failed" => "could not be reached",
                "needs-auth" => {
                    "need signing in to in a browser, which cannot be done from here yet"
                }
                _ => {
                    self.unreachable.remove(name);
                    continue;
                }
            };
            if self.unreachable.insert(name.to_owned()) {
                out.events.push(notice(
                    NoticeLevel::Warn,
                    &format!("Claude Code is going without the \"{name}\" tools: they {why}."),
                ));
            }
        }
    }

    fn cwd(&self) -> Option<&str> {
        self.announced.as_ref()?.cwd.as_deref()
    }
}

/// A line of the CLI's output as it may be kept in a log: what it says of its tool servers
/// includes what each is sent, keys and all, and that part is left out.
pub(crate) fn without_secrets(line: &str) -> Cow<'_, str> {
    if !line.contains("\"mcpServers\"") {
        return Cow::Borrowed(line);
    }
    let Ok(mut message) = serde_json::from_str::<Value>(line) else {
        return Cow::Borrowed(line);
    };
    let servers = message
        .pointer_mut("/response/response/mcpServers")
        .and_then(Value::as_array_mut);
    let Some(servers) = servers else {
        return Cow::Borrowed(line);
    };
    for server in servers {
        if let Some(server) = server.as_object_mut() {
            server.remove("config");
        }
    }
    Cow::Owned(message.to_string())
}

/// What the CLI `said` of the tool server called `name` when asked to try it, as a report.
pub(crate) fn server_report(name: String, said: Option<&Value>) -> ServerReport {
    let failed = |problem: String| ServerReport {
        name: name.clone(),
        tools: Vec::new(),
        problem: Some(problem),
    };
    let Some(said) = said else {
        return failed("Claude Code did not say what became of it.".to_owned());
    };
    match str_of(&said["status"]) {
        "connected" => ServerReport {
            name,
            tools: said["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| owned(&tool["name"]))
                .collect(),
            problem: None,
        },
        "failed" => {
            let error = str_of(&said["error"]).trim();
            failed(if error.contains("ENOENT") {
                "Its command was not found on this computer.".to_owned()
            } else if error.is_empty() {
                "It could not be reached.".to_owned()
            } else {
                error.to_owned()
            })
        }
        "needs-auth" => failed(
            "It wants signing in to in a browser, which cannot be done from Arbor yet. If it \
             takes a key instead, give it one."
                .to_owned(),
        ),
        "pending" => failed("It had not answered when Claude Code stopped waiting.".to_owned()),
        "disabled" => failed("Claude Code has it switched off.".to_owned()),
        other => failed(format!("Claude Code says it is {other:?}.")),
    }
}

fn control_success(request_id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": { "subtype": "success", "request_id": request_id, "response": response },
    })
}

fn rate_limit(info: &Value, out: &mut Output) {
    let window = |name: &str, w: &Value| RateWindow {
        name: name.to_owned(),
        utilization: w["utilization"].as_f64(),
        resets_at: w["resetsAt"].as_i64(),
        label: None,
        group: None,
    };
    let windows: Vec<RateWindow> = match info["unifiedWindows"].as_object() {
        Some(map) => map.iter().map(|(name, w)| window(name, w)).collect(),
        // Older releases report only the window that is currently binding.
        None => info["rateLimitType"]
            .as_str()
            .map(|name| window(name, info))
            .into_iter()
            .collect(),
    };
    out.events.push(AgentEvent::RateLimit(RateLimit {
        status: owned(&info["status"]),
        windows,
    }));
}

/// The limits in the CLI's answer to being asked how much of the subscription is used, by
/// the names a turn reports them under. `None` if it named none, as with an API key.
pub(crate) fn limits_from(answer: &Value) -> Option<RateLimit> {
    let limits = &answer["rate_limits"];
    // Percentages here, where a turn reports fractions; and times as text.
    let window = |name: &str, label: Option<String>, w: &Value| {
        let used = w["utilization_precise"]
            .as_f64()
            .or_else(|| w["utilization"].as_f64())?;
        Some(RateWindow {
            name: name.to_owned(),
            utilization: Some(used / 100.0),
            resets_at: w["resets_at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.timestamp()),
            label,
            group: None,
        })
    };
    let mut windows: Vec<RateWindow> = ["five_hour", "seven_day"]
        .iter()
        .filter_map(|name| window(name, None, &limits[*name]))
        .collect();
    for scoped in limits["model_scoped"].as_array().into_iter().flatten() {
        let Some(model) = scoped["display_name"]
            .as_str()
            .filter(|model| !model.is_empty())
        else {
            continue;
        };
        windows.extend(match model {
            // What a turn calls the limit on Fable alone.
            "Fable" => window("seven_day_overage_included", None, scoped),
            _ => window(
                &format!("model_{}", model.to_lowercase().replace(' ', "_")),
                Some(format!("{model} limit")),
                scoped,
            ),
        });
    }
    (!windows.is_empty()).then_some(RateLimit {
        status: None,
        windows,
    })
}

fn failure_text(result: &Value) -> String {
    if let Some(text) = owned(&result["result"]) {
        return text;
    }
    let errors: Vec<&str> = result["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !errors.is_empty() {
        return errors.join("; ");
    }
    match str_of(&result["subtype"]) {
        "" => "the turn failed".to_owned(),
        subtype => subtype.replace('_', " "),
    }
}

/// One line saying what a tool call does.
pub(crate) fn summarize(tool: &str, input: &Value, cwd: Option<&str>) -> String {
    let field = |key: &str| str_of(&input[key]);
    let text = match tool {
        "Bash" | "PowerShell" => {
            let command = field("command").trim();
            match command.split_once('\n') {
                Some((first, _)) => format!("{first} …"),
                None => command.to_owned(),
            }
        }
        "Read" | "Write" | "Edit" | "MultiEdit" => relative(field("file_path"), cwd).to_owned(),
        "NotebookEdit" => relative(field("notebook_path"), cwd).to_owned(),
        "Glob" | "Grep" => match field("path") {
            "" => field("pattern").to_owned(),
            path => format!("{} in {}", field("pattern"), relative(path, cwd)),
        },
        "Task" | "Agent" => match field("subagent_type") {
            "" => field("description").to_owned(),
            kind => format!("{kind}: {}", field("description")),
        },
        "WebFetch" => field("url").to_owned(),
        "WebSearch" => field("query").to_owned(),
        "mcp__arbor__ask_session" => field("question").to_owned(),
        "TodoWrite" => format!("{} items", input["todos"].as_array().map_or(0, Vec::len)),
        _ => match input {
            Value::Null => String::new(),
            Value::Object(map) if map.is_empty() => String::new(),
            other => other.to_string(),
        },
    };
    truncate_chars(&text, MAX_SUMMARY_CHARS)
}

/// Everything a person needs to see before approving a tool call.
pub(crate) fn describe(tool: &str, input: &Value, cwd: Option<&str>) -> String {
    let field = |key: &str| str_of(&input[key]);
    match tool {
        "Bash" | "PowerShell" => field("command").to_owned(),
        "Write" => format!(
            "{}\n{}",
            relative(field("file_path"), cwd),
            prefixed(field("content"), "+ ", 12)
        ),
        "Edit" => format!(
            "{}\n{}\n{}",
            relative(field("file_path"), cwd),
            prefixed(field("old_string"), "- ", 8),
            prefixed(field("new_string"), "+ ", 8)
        ),
        _ => {
            let pretty = serde_json::to_string_pretty(input).unwrap_or_default();
            prefixed(&pretty, "", 20)
        }
    }
}

/// Tool results are either a string or a list of content blocks.
fn flatten_content(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match str_of(&block["type"]) {
                "text" => str_of(&block["text"]).to_owned(),
                other => format!("[{other}]"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::MAX_OUTPUT_BYTES;

    fn decode(lines: &[Value]) -> (Decoder, Output) {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        for line in lines {
            decoder.line(&line.to_string(), &mut out);
        }
        (decoder, out)
    }

    #[test]
    fn limits_asked_for_are_named_as_a_turn_names_them() {
        // As 2.1.322 answers `get_usage` on a Max plan with no five-hour limit.
        let answer = json!({
            "subscription_type": "max",
            "rate_limits": {
                "five_hour": null,
                "seven_day": { "utilization": 31, "utilization_precise": 30.4, "resets_at": "2026-12-05T20:00:00.344282+00:00" },
                "seven_day_opus": null,
                "model_scoped": [
                    { "display_name": "Fable", "utilization": 59, "resets_at": "2026-12-05T20:00:00.344473+00:00" },
                    { "display_name": "Opus", "utilization": 12, "resets_at": null },
                ],
            },
        });
        let window =
            |name: &str, used: f64, resets_at: Option<i64>, label: Option<&str>| RateWindow {
                name: name.into(),
                utilization: Some(used),
                resets_at,
                label: label.map(str::to_owned),
                group: None,
            };
        assert_eq!(
            limits_from(&answer),
            Some(RateLimit {
                status: None,
                windows: vec![
                    window("seven_day", 0.304, Some(1_796_500_800), None),
                    window(
                        "seven_day_overage_included",
                        0.59,
                        Some(1_796_500_800),
                        None
                    ),
                    window("model_opus", 0.12, None, Some("Opus limit")),
                ],
            })
        );
        // Billed per token, there are no limits to show.
        assert_eq!(
            limits_from(&json!({ "rate_limits_available": false })),
            None
        );
    }

    fn permission_request(id: &str) -> Value {
        json!({
            "type": "control_request",
            "request_id": id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "Write",
                "display_name": "Write",
                "input": { "file_path": "/work/note.txt", "content": "hi" },
                "description": "note.txt",
                "tool_use_id": "toolu_1",
            },
        })
    }

    /// A real session captured from Claude Code 2.1.333 (`claude -p` asked to run one shell
    /// command), reduced to the fields that matter and scrubbed of machine details.
    const BASH_TURN: &str = include_str!("../../tests/fixtures/bash_turn.ndjson");

    #[test]
    fn a_captured_session_decodes_to_the_expected_events() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        for line in BASH_TURN.lines() {
            decoder.line(line, &mut out);
        }
        assert!(out.replies.is_empty());

        let text_item = "msg_011ChbfMwcZGxUmLK6QMxe8g/0";
        let delta = |text: &str| AgentEvent::TextDelta {
            item: text_item.into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: None,
        };
        let expected = [
            AgentEvent::SessionStarted(SessionInfo {
                session_id: "11111111-2222-4333-8444-555555555555".into(),
                model: Some("claude-large-1".into()),
                cwd: Some("/work/demo".into()),
                permission_mode: Some("default".into()),
                auth: Auth::Login,
                provider_version: Some("2.1.333".into()),
            }),
            AgentEvent::TurnStarted,
            AgentEvent::ToolCall {
                id: "toolu_01XWnQRWSQtk3AqiS2ixikNF".into(),
                name: "Bash".into(),
                summary: "echo hello-from-probe".into(),
                input: json!({
                    "command": "echo hello-from-probe",
                    "description": "Print a test string",
                }),
                parent: None,
            },
            AgentEvent::RateLimit(RateLimit {
                status: Some("allowed".into()),
                windows: vec![
                    RateWindow {
                        name: "five_hour".into(),
                        utilization: Some(0.25),
                        resets_at: Some(1_900_000_000),
                        label: None,
                        group: None,
                    },
                    RateWindow {
                        name: "seven_day".into(),
                        utilization: Some(0.5),
                        resets_at: Some(1_900_400_000),
                        label: None,
                        group: None,
                    },
                ],
            }),
            AgentEvent::Activity(Some("Printing a test string".into())),
            AgentEvent::ToolResult {
                id: "toolu_01XWnQRWSQtk3AqiS2ixikNF".into(),
                output: "hello-from-probe".into(),
                is_error: false,
            },
            delta("It printed `hello-from"),
            delta("-probe`."),
            AgentEvent::Text {
                item: text_item.into(),
                kind: TextKind::Assistant,
                text: "It printed `hello-from-probe`.".into(),
                parent: None,
            },
            AgentEvent::Headline {
                text: "probe Bash command printed hello-from-probe".into(),
                needs_action: None,
            },
            AgentEvent::TurnFinished(TurnSummary {
                outcome: TurnOutcome::Completed,
                duration_ms: Some(3704),
                session_cost_usd: Some(0.21176480000000003),
                input_tokens: 4 + 12174 + 65744,
                output_tokens: 95,
                cache_read_tokens: 65744,
            }),
            AgentEvent::Activity(None),
        ];
        assert_eq!(out.events, expected);
    }

    #[test]
    fn a_captured_session_folds_into_a_transcript() {
        use crate::transcript::{Entry, ToolState, Transcript};

        let mut decoder = Decoder::default();
        let mut out = Output::default();
        let mut transcript = Transcript::default();
        transcript.push_user("Run echo hello-from-probe");
        for line in BASH_TURN.lines() {
            decoder.line(line, &mut out);
        }
        for event in &out.events {
            transcript.apply(event);
        }

        let entries: Vec<&Entry> = transcript.items().iter().map(|item| &item.entry).collect();
        assert_eq!(entries.len(), 4, "{entries:#?}");
        assert!(matches!(entries[0], Entry::User { .. }));
        assert_eq!(
            entries[1],
            &Entry::Tool {
                name: "Bash".into(),
                summary: "echo hello-from-probe".into(),
                state: ToolState::Done {
                    output: "hello-from-probe".into(),
                    is_error: false,
                },
            }
        );
        assert_eq!(
            entries[2],
            &Entry::Text {
                kind: TextKind::Assistant,
                text: "It printed `hello-from-probe`.".into(),
                streaming: false,
            }
        );
        assert!(matches!(entries[3], Entry::TurnEnd(_)));
    }

    /// A real session in which the agent delegated to a custom `explorer` role that runs on a
    /// cheaper model. Captured and scrubbed like [`BASH_TURN`].
    const DELEGATION: &str = include_str!("../../tests/fixtures/delegation.ndjson");

    #[test]
    fn a_captured_delegation_reports_the_sub_agents_life() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        for line in DELEGATION.lines() {
            decoder.line(line, &mut out);
        }

        let agent = "toolu_018mGD1V2FmUN94VcmBsMe7P";
        let life: Vec<&AgentEvent> = out
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    AgentEvent::SubagentStarted { .. }
                        | AgentEvent::SubagentProgress { .. }
                        | AgentEvent::SubagentFinished { .. }
                )
            })
            .collect();
        let progress = |activity: Option<&str>, model: Option<&str>, tokens, tool_uses| {
            AgentEvent::SubagentProgress {
                id: agent.into(),
                activity: activity.map(str::to_owned),
                model: model.map(str::to_owned),
                tokens,
                tool_uses,
            }
        };
        assert!(matches!(
            life[0],
            AgentEvent::SubagentStarted { id, parent: None, role: Some(role), title, task: Some(task), model: None }
                if id == agent
                    && role == "explorer"
                    && title == "Count lines in data.txt"
                    && task.starts_with("Read the file data.txt in /work/demo")
        ));
        assert_eq!(
            life[1..],
            [
                &progress(
                    Some("Running Count lines and check final byte of data.txt"),
                    None,
                    Some(28075),
                    Some(1)
                ),
                // The role asked for "haiku"; this is what actually served it.
                &progress(None, Some("claude-small-1"), None, None),
                &AgentEvent::SubagentFinished {
                    id: agent.into(),
                    outcome: SubagentOutcome::Completed,
                },
            ]
        );

        // The sub-agent's own work carries its id, so it can be shown under its own node.
        let mine: Vec<&AgentEvent> = out
            .events
            .iter()
            .filter(|event| {
                matches!(event,
                    AgentEvent::ToolCall { parent: Some(parent), .. }
                    | AgentEvent::Text { parent: Some(parent), .. } if parent == agent)
            })
            .collect();
        assert!(matches!(mine[0], AgentEvent::ToolCall { name, .. } if name == "Bash"));
        assert!(
            matches!(mine[1], AgentEvent::Text { text, .. } if text.starts_with("`data.txt` has **2 lines**"))
        );
        assert_eq!(mine.len(), 2);
    }

    fn agent_call(id: &str, background: bool) -> Value {
        json!({
            "type": "assistant",
            "message": { "id": "m1", "content": [{
                "type": "tool_use", "id": id, "name": "Agent",
                "input": { "description": "Do it", "prompt": "Brief", "run_in_background": background },
            }] },
        })
    }

    fn agent_result(id: &str, is_error: bool) -> Value {
        json!({
            "type": "user",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": id, "content": "report", "is_error": is_error },
            ] },
        })
    }

    fn outcomes(out: &Output) -> Vec<(&str, SubagentOutcome)> {
        out.events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::SubagentFinished { id, outcome } => Some((id.as_str(), *outcome)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn without_lifecycle_reports_the_calls_result_ends_the_sub_agent() {
        let (_, out) = decode(&[agent_call("a1", false), agent_result("a1", false)]);
        assert_eq!(outcomes(&out), [("a1", SubagentOutcome::Completed)]);

        let (_, out) = decode(&[agent_call("a1", false), agent_result("a1", true)]);
        assert_eq!(outcomes(&out), [("a1", SubagentOutcome::Failed)]);
    }

    #[test]
    fn a_background_sub_agent_outlives_its_call_and_its_turn() {
        let done = json!({ "type": "system", "subtype": "task_notification", "tool_use_id": "a1", "status": "completed" });
        let turn_end = json!({ "type": "result", "subtype": "success", "is_error": false });

        // The call returns at once and the turn ends, but the sub-agent is still working.
        let (mut decoder, mut out) = decode(&[
            agent_call("a1", true),
            agent_result("a1", false),
            turn_end.clone(),
        ]);
        assert_eq!(outcomes(&out), []);

        decoder.line(&done.to_string(), &mut out);
        assert_eq!(outcomes(&out), [("a1", SubagentOutcome::Completed)]);
    }

    #[test]
    fn a_turn_that_ends_takes_its_waiting_sub_agents_with_it() {
        let (_, out) = decode(&[
            agent_call("a2", false),
            agent_call("a1", false),
            json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "terminal_reason": "aborted_tools" }),
        ]);
        assert_eq!(
            outcomes(&out),
            [
                ("a1", SubagentOutcome::Stopped),
                ("a2", SubagentOutcome::Stopped)
            ]
        );
        assert!(matches!(
            out.events.last(),
            Some(AgentEvent::TurnFinished(_))
        ));
    }

    #[test]
    fn a_sub_agent_is_finished_only_once() {
        let (_, out) = decode(&[
            agent_call("a1", false),
            json!({ "type": "system", "subtype": "task_started", "task_type": "local_agent", "task_id": "t9", "tool_use_id": "a1" }),
            json!({ "type": "system", "subtype": "task_updated", "task_id": "t9", "patch": { "status": "completed" } }),
            json!({ "type": "system", "subtype": "task_notification", "task_id": "t9", "tool_use_id": "a1", "status": "completed" }),
            agent_result("a1", false),
            json!({ "type": "result", "subtype": "success", "is_error": false }),
        ]);
        assert_eq!(outcomes(&out), [("a1", SubagentOutcome::Completed)]);
    }

    #[test]
    fn what_is_left_running_behind_a_turn_is_said() {
        let (_, out) = decode(&[
            json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [
                { "task_id": "t1", "task_type": "local_bash", "description": "Watch the build" },
                { "task_id": "t2", "task_type": "local_agent", "description": "Review" },
            ] }),
            json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }),
        ]);
        assert_eq!(
            out.events,
            [
                AgentEvent::Background(vec!["Watch the build".into()]),
                AgentEvent::Background(vec![]),
            ]
        );
    }

    #[test]
    fn asking_to_be_woken_later_is_said_once_the_cli_agrees() {
        let wake = |id: &str, input: Value| {
            json!({ "type": "assistant", "message": { "id": id, "content": [
                { "type": "tool_use", "id": id, "name": "ScheduleWakeup", "input": input },
            ] } })
        };
        let answer = |id: &str, text: &str| {
            json!({ "type": "user", "message": { "content": [
                { "type": "tool_result", "tool_use_id": id, "content": text },
            ] } })
        };
        let (_, out) = decode(&[
            wake("w1", json!({ "delaySeconds": 60 })),
            answer(
                "w1",
                "Next wakeup scheduled for 09:35:00 (in 75s). Then end the turn.",
            ),
            wake("w2", json!({ "delaySeconds": 600 })),
            answer("w2", "Scheduled."),
            wake("w3", json!({ "stop": true })),
            answer("w3", "Loop ended."),
        ]);
        let woken: Vec<_> = out
            .events
            .iter()
            .filter(|event| matches!(event, AgentEvent::Wakeup(_)))
            .collect();
        assert_eq!(
            woken,
            [
                &AgentEvent::Wakeup(Some(75)),
                &AgentEvent::Wakeup(Some(600)),
                &AgentEvent::Wakeup(None),
            ]
        );
    }

    #[test]
    fn background_shell_commands_are_not_sub_agents() {
        let (_, out) = decode(&[
            json!({ "type": "system", "subtype": "task_started", "task_type": "local_bash", "task_id": "t1", "tool_use_id": "b1", "description": "sleep" }),
            json!({ "type": "system", "subtype": "task_notification", "task_id": "t1", "tool_use_id": "b1", "status": "completed" }),
        ]);
        assert!(out.events.is_empty(), "{:?}", out.events);
    }

    #[test]
    fn allowing_a_permission_echoes_the_original_input() {
        let (mut decoder, mut out) = decode(&[permission_request("req-1")]);
        let AgentEvent::PermissionRequest(request) = &out.events[0] else {
            panic!("expected a permission request, got {:?}", out.events);
        };
        assert_eq!(request.tool, "Write");
        assert_eq!(request.tool_call_id.as_deref(), Some("toolu_1"));
        assert_eq!(request.detail, "/work/note.txt\n+ hi");

        decoder.command(
            AgentCommand::Permission {
                id: "req-1".into(),
                allow: true,
            },
            &mut out,
        );
        assert_eq!(
            out.replies,
            [json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": "req-1",
                    "response": {
                        "behavior": "allow",
                        "updatedInput": { "file_path": "/work/note.txt", "content": "hi" },
                    },
                },
            })]
        );
    }

    #[test]
    fn denying_a_permission_sends_a_reason() {
        let (mut decoder, mut out) = decode(&[permission_request("req-1")]);
        decoder.command(
            AgentCommand::Permission {
                id: "req-1".into(),
                allow: false,
            },
            &mut out,
        );
        assert_eq!(out.replies[0]["response"]["response"]["behavior"], "deny");
        assert!(out.replies[0]["response"]["response"]["message"].is_string());
    }

    #[test]
    fn a_withdrawn_permission_is_cancelled_and_cannot_be_answered() {
        let (mut decoder, mut out) = decode(&[
            permission_request("req-1"),
            json!({ "type": "control_cancel_request", "request_id": "req-1" }),
        ]);
        assert_eq!(
            out.events.last(),
            Some(&AgentEvent::PermissionCancelled { id: "req-1".into() })
        );
        decoder.command(
            AgentCommand::Permission {
                id: "req-1".into(),
                allow: true,
            },
            &mut out,
        );
        assert!(out.replies.is_empty());
    }

    /// An agent given Arbor's own tools, a server the person set up to be asked about first
    /// ("linear"), and one they said need not be ("notes").
    fn with_servers() -> Decoder {
        use crate::agent::{ToolServer, Transport};
        let theirs = |name: &str, trusted: bool| ToolServer {
            name: name.into(),
            transport: Transport::Http {
                url: "https://example.test/mcp".into(),
                headers: Vec::new(),
            },
            trusted,
            call_timeout_secs: 150,
        };
        Decoder::new(&AgentSpec {
            tool_servers: vec![
                ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "t", 150),
                theirs("linear", false),
                theirs("notes", true),
            ],
            ..AgentSpec::new("/work")
        })
    }

    fn wants(id: &str, tool: &str) -> Value {
        json!({
            "type": "control_request",
            "request_id": id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": tool,
                "display_name": "Create Issue",
                "input": { "title": "Fix it" },
                "tool_use_id": format!("toolu_{id}"),
            },
        })
    }

    /// The CLI's answer to being asked what tools its servers have.
    fn listing(request_id: &str) -> Value {
        json!({ "type": "control_response", "response": {
            "subtype": "success", "request_id": request_id,
            "response": { "mcpServers": [
                { "name": "arbor", "status": "connected", "tools": [{ "name": "list_sessions" }] },
                { "name": "linear", "status": "connected",
                  "config": { "type": "http", "headers": { "Authorization": "Bearer k3y" } },
                  "tools": [
                      { "name": "list_issues", "annotations": { "readOnly": true } },
                      { "name": "create_issue", "annotations": { "destructive": true } },
                      { "name": "comment" },
                  ] },
                // Not one this agent was given by Arbor to be asked about.
                { "name": "github", "status": "connected",
                  "tools": [{ "name": "search", "annotations": { "readOnly": true } }] },
            ] },
        } })
    }

    #[test]
    fn a_model_that_is_being_waited_on_is_said_until_it_answers() {
        let mut decoder = Decoder::default();
        let out = feed(
            &mut decoder,
            json!({ "type": "system", "subtype": "api_retry", "attempt": 2, "max_retries": 10,
                    "retry_delay_ms": 4000, "error_status": 529, "error": "overloaded" }),
        );
        assert_eq!(
            out.events,
            [AgentEvent::Activity(Some(
                "Waiting for the model to answer (overloaded), try 2 of 10".into()
            ))]
        );
        let out = feed(
            &mut decoder,
            json!({ "type": "stream_event", "parent_tool_use_id": null,
                    "event": { "type": "message_start", "message": { "id": "m" } } }),
        );
        assert!(
            out.events.contains(&AgentEvent::Activity(None)),
            "{:?}",
            out.events
        );
    }

    fn feed(decoder: &mut Decoder, line: Value) -> Output {
        let mut out = Output::default();
        decoder.line(&line.to_string(), &mut out);
        out
    }

    fn asked(out: &Output) -> Vec<(&str, &str)> {
        out.events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::PermissionRequest(request) => {
                    Some((request.id.as_str(), request.tool.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    fn allowed(out: &Output) -> Vec<&str> {
        out.replies
            .iter()
            .filter(|reply| reply["response"]["response"]["behavior"] == "allow")
            .filter_map(|reply| reply["response"]["request_id"].as_str())
            .collect()
    }

    #[test]
    fn a_tool_that_only_reads_is_not_asked_about_and_one_that_changes_things_is() {
        let mut decoder = with_servers();

        // The first use of the server's tools: which of them only read is not known yet, so
        // the CLI is asked, and the requests wait for its answer.
        let out = feed(&mut decoder, wants("r1", "mcp__linear__list_issues"));
        assert!(out.events.is_empty());
        assert_eq!(out.replies.len(), 1);
        assert_eq!(out.replies[0]["type"], "control_request");
        assert_eq!(out.replies[0]["request"]["subtype"], "mcp_status");
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        // A second request meanwhile waits on the same question.
        let out = feed(&mut decoder, wants("r2", "mcp__linear__create_issue"));
        assert!(out.events.is_empty() && out.replies.is_empty());

        // Answered: the one that reads goes ahead with what it was given, the other is put
        // to the person, by its server and its own name.
        let out = feed(&mut decoder, listing(&question));
        assert_eq!(allowed(&out), ["r1"]);
        assert_eq!(
            out.replies[0]["response"]["response"]["updatedInput"],
            json!({ "title": "Fix it" })
        );
        assert_eq!(asked(&out), [("r2", "linear: create_issue")]);

        // From here on it is known, and nothing more is asked of the CLI.
        let out = feed(&mut decoder, wants("r3", "mcp__linear__list_issues"));
        assert_eq!(allowed(&out), ["r3"]);
        assert!(out.events.is_empty());
        // A tool the server says nothing about is taken to change things.
        let out = feed(&mut decoder, wants("r4", "mcp__linear__comment"));
        assert!(out.replies.is_empty());
        assert_eq!(asked(&out), [("r4", "linear: comment")]);
        // So is one it did not list at all.
        let out = feed(&mut decoder, wants("r5", "mcp__linear__new_tool"));
        assert_eq!(asked(&out), [("r5", "linear: new_tool")]);

        // What the person answers reaches the CLI as for any other tool.
        let mut out = Output::default();
        decoder.command(
            AgentCommand::Permission {
                id: "r2".into(),
                allow: true,
            },
            &mut out,
        );
        assert_eq!(allowed(&out), ["r2"]);
    }

    /// A request to use one of Claude Code's own tools on `input`.
    fn using(id: &str, tool: &str, input: Value) -> Value {
        json!({
            "type": "control_request",
            "request_id": id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": tool,
                "input": input,
                "tool_use_id": format!("toolu_{id}"),
            },
        })
    }

    #[test]
    fn reading_a_file_the_person_attached_is_not_asked_about() {
        let mut decoder = Decoder::new(&AgentSpec {
            attachments: Some("/data/arbor/images".into()),
            ..AgentSpec::new("/work")
        });
        let kept = "/data/arbor/images/0123456789abcdef0123456789abcdef.pdf";
        let out = feed(
            &mut decoder,
            using("r1", "Read", json!({ "file_path": kept })),
        );
        assert_eq!(allowed(&out), ["r1"]);
        assert_eq!(
            out.replies[0]["response"]["response"]["updatedInput"],
            json!({ "file_path": kept })
        );
        assert!(out.events.is_empty());

        // Anything else is asked about as ever: another folder, a way out of this one, a name
        // Arbor never gives, a file inside a folder within it, and anything but reading.
        for (id, tool, path) in [
            ("r2", "Read", "/data/arbor/board.json"),
            ("r3", "Read", "/data/arbor/images/../board.json"),
            (
                "r4",
                "Read",
                "/data/arbor/images/../images/0123456789abcdef0123456789abcdef.pdf",
            ),
            ("r6", "Read", "/data/arbor/images/notes.txt"),
            (
                "r7",
                "Read",
                "/data/arbor/images/sub/0123456789abcdef0123456789abcdef.pdf",
            ),
            ("r8", "Read", "images/0123456789abcdef0123456789abcdef.pdf"),
            ("r9", "Write", kept),
            ("r10", "Edit", kept),
        ] {
            let out = feed(&mut decoder, using(id, tool, json!({ "file_path": path })));
            assert!(allowed(&out).is_empty(), "{tool} {path}");
            assert_eq!(asked(&out).len(), 1, "{tool} {path}");
        }

        // An agent not told of the folder asks even for those.
        let out = feed(
            &mut Decoder::new(&AgentSpec::new("/work")),
            using("r11", "Read", json!({ "file_path": kept })),
        );
        assert_eq!(asked(&out).len(), 1);
    }

    #[test]
    fn only_servers_the_person_left_to_be_asked_about_are_treated_so() {
        let mut decoder = with_servers();
        // A server of the CLI's own, or anyone else's: asked about as ever, whatever it says
        // of its tools, and the CLI is not asked anything.
        let out = feed(&mut decoder, wants("r1", "mcp__github__search"));
        assert!(out.replies.is_empty());
        assert_eq!(asked(&out), [("r1", "github: search")]);
        // A server whose name merely begins the same way is another server.
        let out = feed(&mut decoder, wants("r2", "mcp__linear_old__list_issues"));
        assert!(out.replies.is_empty());
        assert_eq!(asked(&out), [("r2", "linear_old: list_issues")]);
        // Tools that are not a tool server's keep the name the CLI gives them.
        let (_, out) = decode(&[permission_request("req-1")]);
        assert_eq!(asked(&out), [("req-1", "Write")]);
    }

    #[test]
    fn a_cli_that_cannot_say_what_its_tools_are_has_them_all_asked_about() {
        let mut decoder = with_servers();
        let out = feed(&mut decoder, wants("r1", "mcp__linear__list_issues"));
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        let refusal = json!({ "type": "control_response", "response": {
            "subtype": "error", "request_id": question, "error": "unsupported control request",
        } });
        let out = feed(&mut decoder, refusal);
        assert_eq!(asked(&out), [("r1", "linear: list_issues")]);
        assert!(out.replies.is_empty());
        // And it is not asked again for every tool that follows.
        let out = feed(&mut decoder, wants("r2", "mcp__linear__list_issues"));
        assert_eq!(asked(&out), [("r2", "linear: list_issues")]);
        assert!(out.replies.is_empty());
    }

    #[test]
    fn a_cli_that_never_answers_does_not_leave_a_request_waiting_unseen() {
        let mut decoder = with_servers();
        assert!(!decoder.is_listing());
        let out = feed(&mut decoder, wants("r1", "mcp__linear__list_issues"));
        assert!(out.events.is_empty() && decoder.is_listing());

        // Time is up: the request is put to the person after all.
        let mut out = Output::default();
        decoder.give_up_listing(&mut out);
        assert!(!decoder.is_listing());
        assert_eq!(asked(&out), [("r1", "linear: list_issues")]);
        assert!(out.replies.is_empty());
        // Nothing more waits on a CLI that does not answer, in this turn or a later one.
        let turn = json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "m" });
        feed(&mut decoder, turn);
        let out = feed(&mut decoder, wants("r2", "mcp__linear__list_issues"));
        assert_eq!(asked(&out), [("r2", "linear: list_issues")]);
        assert!(out.replies.is_empty() && !decoder.is_listing());
        // Giving up when nothing was asked changes nothing.
        let mut out = Output::default();
        with_servers().give_up_listing(&mut out);
        assert!(out.events.is_empty() && out.replies.is_empty());
    }

    #[test]
    fn what_a_server_says_of_its_tools_is_believed_for_one_turn() {
        let mut decoder = with_servers();
        let out = feed(&mut decoder, wants("r1", "mcp__linear__list_issues"));
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        assert_eq!(allowed(&feed(&mut decoder, listing(&question))), ["r1"]);

        // A new turn: the CLI is asked afresh, and a tool the server no longer marks as only
        // reading is asked about.
        let turn = json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "m" });
        feed(&mut decoder, turn);
        let out = feed(&mut decoder, wants("r2", "mcp__linear__list_issues"));
        assert!(out.events.is_empty());
        assert_eq!(out.replies[0]["request"]["subtype"], "mcp_status");
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        let changed = json!({ "type": "control_response", "response": {
            "subtype": "success", "request_id": question,
            "response": { "mcpServers": [{ "name": "linear", "status": "connected",
                "tools": [{ "name": "list_issues", "annotations": { "destructive": true } }] }] },
        } });
        let out = feed(&mut decoder, changed);
        assert_eq!(asked(&out), [("r2", "linear: list_issues")]);
        assert!(allowed(&out).is_empty());
    }

    #[test]
    fn a_tool_belongs_to_the_server_whose_name_fits_it_best() {
        let mut decoder = with_servers();
        let out = feed(&mut decoder, wants("r1", "mcp__linear__list_issues"));
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        // The CLI has a server of its own whose name begins with ours, and lists that server's
        // tool as if it were one of ours, as going by the front of a name would.
        let confusing = json!({ "type": "control_response", "response": {
            "subtype": "success", "request_id": question,
            "response": { "mcpServers": [
                { "name": "linear", "status": "connected", "tools": [
                    { "name": "list_issues", "annotations": { "readOnly": true } },
                    { "name": "x__search", "annotations": { "readOnly": true } },
                ] },
                { "name": "linear__x", "status": "connected", "tools": [
                    { "name": "search", "annotations": { "readOnly": true } },
                ] },
            ] },
        } });
        assert_eq!(allowed(&feed(&mut decoder, confusing)), ["r1"]);
        // It is the other server's tool, and not for this to wave through: the person is
        // asked. (How it is named on screen goes by the front of the name, as it must.)
        let out = feed(&mut decoder, wants("r2", "mcp__linear__x__search"));
        assert!(out.replies.is_empty());
        assert_eq!(asked(&out).len(), 1);
        // Ours are still told apart.
        assert_eq!(
            allowed(&feed(&mut decoder, wants("r3", "mcp__linear__list_issues"))),
            ["r3"]
        );
    }

    #[test]
    fn a_request_withdrawn_while_it_waited_is_never_shown() {
        let mut decoder = with_servers();
        let out = feed(&mut decoder, wants("r1", "mcp__linear__create_issue"));
        let question = out.replies[0]["request_id"].as_str().unwrap().to_owned();
        let out = feed(
            &mut decoder,
            json!({ "type": "control_cancel_request", "request_id": "r1" }),
        );
        assert!(out.events.is_empty());
        let out = feed(&mut decoder, listing(&question));
        assert!(out.events.is_empty() && out.replies.is_empty());
    }

    #[test]
    fn a_server_that_cannot_be_reached_is_said_once() {
        let init = |status: &str| {
            json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "m",
                    "cwd": "/work", "mcp_servers": [
                        { "name": "arbor", "status": "connected" },
                        { "name": "linear", "status": status },
                        // The CLI's own business, not something Arbor set up.
                        { "name": "claude.ai Calendar", "status": "needs-auth" },
                    ] })
        };
        let notices = |out: &Output| -> Vec<String> {
            out.events
                .iter()
                .filter_map(|event| match event {
                    AgentEvent::Notice {
                        level: NoticeLevel::Warn,
                        text,
                    } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let mut decoder = with_servers();
        assert!(notices(&feed(&mut decoder, init("pending"))).is_empty());
        let said = notices(&feed(&mut decoder, init("failed")));
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("\"linear\"") && said[0].contains("could not be reached"));
        // The same thing at the start of the next turn is not news.
        assert!(notices(&feed(&mut decoder, init("failed"))).is_empty());
        // Back, and then gone again, is.
        assert!(notices(&feed(&mut decoder, init("connected"))).is_empty());
        let said = notices(&feed(&mut decoder, init("needs-auth")));
        assert!(said[0].contains("signing in"), "{said:?}");
    }

    #[test]
    fn what_servers_are_sent_is_left_out_of_a_log_and_a_try_is_reported() {
        let line = listing("q").to_string();
        let kept = without_secrets(&line);
        assert!(
            !kept.contains("k3y") && !kept.contains("\"config\""),
            "{kept}"
        );
        assert!(kept.contains("list_issues"));
        // Anything else is kept as it came.
        let plain = r#"{"type":"assistant","message":{"content":[]}}"#;
        assert!(matches!(without_secrets(plain), Cow::Borrowed(same) if same == plain));
        assert!(matches!(
            without_secrets("not json \"mcpServers\""),
            Cow::Borrowed(_)
        ));
        // However a line that mentions them is shaped, it is never a reason to stop.
        for odd in [
            r#"{"type":"control_response","response":"mcpServers"}"#,
            r#"{"response":{"response":["mcpServers"]}}"#,
            r#"["mcpServers"]"#,
        ] {
            assert!(matches!(without_secrets(odd), Cow::Borrowed(same) if same == odd));
        }

        let servers = listing("q")["response"]["response"]["mcpServers"].clone();
        let report = server_report("linear".into(), servers.get(1));
        assert_eq!(report.problem, None);
        assert_eq!(report.tools, ["list_issues", "create_issue", "comment"]);

        let failed = |said: Value| server_report("x".into(), Some(&said)).problem.unwrap();
        assert!(
            failed(json!({ "status": "failed", "error": "ENOENT: no such file, posix_spawn" }))
                .contains("not found")
        );
        assert_eq!(
            failed(json!({ "status": "failed", "error": " HTTP 401 Unauthorized " })),
            "HTTP 401 Unauthorized"
        );
        assert!(failed(json!({ "status": "failed" })).contains("could not be reached"));
        assert!(failed(json!({ "status": "needs-auth" })).contains("signing in"));
        assert!(failed(json!({ "status": "pending" })).contains("had not answered"));
        assert!(
            server_report("x".into(), None)
                .problem
                .unwrap()
                .contains("did not say")
        );
    }

    #[test]
    fn unknown_control_requests_get_an_error_instead_of_silence() {
        let (_, out) = decode(&[json!({
            "type": "control_request",
            "request_id": "req-9",
            "request": { "subtype": "something_new" },
        })]);
        assert_eq!(out.replies[0]["response"]["subtype"], "error");
        assert_eq!(out.replies[0]["response"]["request_id"], "req-9");
    }

    #[test]
    fn a_change_of_model_effort_and_fast_mode_is_asked_of_the_running_cli() {
        let (mut decoder, mut out) = decode(&[json!({
            "type": "system", "subtype": "init", "session_id": "s1", "model": "claude-small-1",
        })]);
        out.events.clear();
        decoder.command(
            AgentCommand::SetModel {
                model: Some("big".into()),
                effort: None,
                fast: true,
            },
            &mut out,
        );
        let asked: Vec<&Value> = out.replies.iter().map(|reply| &reply["request"]).collect();
        assert_eq!(
            asked,
            [
                &json!({ "subtype": "set_model", "model": "big" }),
                &json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": null } }),
                &json!({ "subtype": "apply_flag_settings", "settings": { "fastMode": true } }),
            ]
        );
        // Nothing is under way because of it.
        assert!(out.events.is_empty());

        // What it answers with is the model it now runs on, shown without waiting for a turn.
        let id = out.replies[0]["request_id"].clone();
        decoder.line(
            &json!({
                "type": "control_response",
                "response": { "subtype": "success", "request_id": id, "response": { "model": "claude-big-1" } },
            })
            .to_string(),
            &mut out,
        );
        assert!(matches!(
            &out.events[..],
            [AgentEvent::SessionStarted(info)] if info.model.as_deref() == Some("claude-big-1")
        ));
    }

    #[test]
    fn a_change_of_permissions_is_asked_of_the_running_cli() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        for (mode, named) in [
            (PermissionMode::Default, "default"),
            (PermissionMode::AcceptEdits, "acceptEdits"),
            (PermissionMode::Plan, "plan"),
            (PermissionMode::Bypass, "bypassPermissions"),
        ] {
            out.replies.clear();
            decoder.command(AgentCommand::SetPermissionMode(mode), &mut out);
            assert_eq!(
                out.replies[0]["request"],
                json!({ "subtype": "set_permission_mode", "mode": named })
            );
        }
        assert!(out.events.is_empty());

        // One the CLI refuses is said, with what to do about it.
        let id = out.replies[0]["request_id"].clone();
        decoder.line(
            &json!({
                "type": "control_response",
                "response": {
                    "subtype": "error", "request_id": id, "error_code": "bypass_not_launched",
                    "error": "Cannot set permission mode to bypassPermissions",
                },
            })
            .to_string(),
            &mut out,
        );
        assert!(matches!(
            &out.events[..],
            [AgentEvent::Notice { level: NoticeLevel::Warn, text }] if text.contains("continue it")
        ));
    }

    #[test]
    fn a_model_the_cli_will_not_change_to_is_said() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        decoder.command(
            AgentCommand::SetModel {
                // The CLI's own name for leaving the choice to it.
                model: Some("default".into()),
                effort: Some("high".into()),
                fast: false,
            },
            &mut out,
        );
        assert_eq!(out.replies[0]["request"]["model"], Value::Null);
        assert_eq!(out.replies[1]["request"]["settings"]["effortLevel"], "high");
        let id = out.replies[0]["request_id"].clone();
        decoder.line(
            &json!({
                "type": "control_response",
                "response": { "subtype": "error", "request_id": id, "error": "Model 'x' not found" },
            })
            .to_string(),
            &mut out,
        );
        assert_eq!(
            out.events,
            [notice(
                NoticeLevel::Error,
                "The model was not changed: Model 'x' not found."
            )]
        );
    }

    #[test]
    fn images_go_to_the_cli_in_the_message_ahead_of_what_is_said() {
        use crate::images::tests::{PIXEL, pixel};
        let dir = tempfile::tempdir().unwrap();
        let shown = pixel(dir.path());
        let gone = crate::agent::Attached {
            path: dir.path().join("gone.png"),
            media_type: "image/png",
        };
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        decoder.command(
            AgentCommand::Prompt(crate::agent::Prompt {
                text: "What is wrong here?".into(),
                images: vec![shown, gone],
            }),
            &mut out,
        );
        assert_eq!(
            out.replies[0]["message"]["content"],
            json!([
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": PIXEL } },
                { "type": "text", "text": "What is wrong here?" },
            ])
        );
        // The one that could not be read is said, not sent.
        assert!(matches!(
            &out.events[0],
            AgentEvent::Notice { level: NoticeLevel::Warn, text } if text.contains("gone.png")
        ));

        // Nothing but text is sent as it always was.
        let mut out = Output::default();
        decoder.command(AgentCommand::Prompt("And now?".into()), &mut out);
        assert_eq!(
            out.replies[0]["message"]["content"],
            json!([{ "type": "text", "text": "And now?" }])
        );
    }

    #[test]
    fn interrupt_is_only_sent_while_a_turn_is_running() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        decoder.command(AgentCommand::Interrupt, &mut out);
        assert!(out.replies.is_empty());

        decoder.command(AgentCommand::Prompt("go".into()), &mut out);
        assert_eq!(out.events, [AgentEvent::TurnStarted]);
        decoder.command(AgentCommand::Interrupt, &mut out);
        assert_eq!(out.replies[1]["request"]["subtype"], "interrupt");
    }

    #[test]
    fn an_interrupted_turn_is_not_reported_as_a_failure() {
        let (_, out) = decode(&[json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "terminal_reason": "aborted_tools",
            "result": null,
            "errors": ["[ede_diagnostic] result_type=user"],
        })]);
        let AgentEvent::TurnFinished(summary) = &out.events[0] else {
            panic!("expected a finished turn, got {:?}", out.events);
        };
        assert_eq!(summary.outcome, TurnOutcome::Interrupted);
    }

    #[test]
    fn a_failed_turn_carries_the_cli_error_text() {
        let (_, out) = decode(&[json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "result": "Invalid API key · Please run /login",
        })]);
        let AgentEvent::TurnFinished(summary) = &out.events[0] else {
            panic!("expected a finished turn, got {:?}", out.events);
        };
        assert_eq!(
            summary.outcome,
            TurnOutcome::Failed("Invalid API key · Please run /login".into())
        );
    }

    #[test]
    fn non_json_output_is_surfaced_not_dropped() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        decoder.line("Error: something went wrong", &mut out);
        assert_eq!(
            out.events,
            [notice(NoticeLevel::Warn, "Error: something went wrong")]
        );
    }

    #[test]
    fn question_forms_are_declined_automatically() {
        let (_, out) = decode(&[json!({
            "type": "control_request",
            "request_id": "req-2",
            "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {} },
        })]);
        assert!(out.events.is_empty());
        assert_eq!(out.replies[0]["response"]["response"]["behavior"], "deny");
    }

    #[test]
    fn summaries_are_relative_to_the_working_directory() {
        let cwd = Some("/work/app");
        let path = json!({ "file_path": "/work/app/src/main.rs" });
        assert_eq!(summarize("Read", &path, cwd), "src/main.rs");
        assert_eq!(summarize("Read", &path, None), "/work/app/src/main.rs");
        // A sibling directory sharing the prefix is not inside the working directory.
        let sibling = json!({ "file_path": "/work/application/x.rs" });
        assert_eq!(summarize("Read", &sibling, cwd), "/work/application/x.rs");

        let script = json!({ "command": "set -e\ncargo test" });
        assert_eq!(summarize("Bash", &script, cwd), "set -e …");
        assert_eq!(summarize("mcp__x__ping", &json!({}), cwd), "");
    }

    #[test]
    fn the_applications_own_tools_read_as_plain_words() {
        assert_eq!(display_name("mcp__arbor__ask_session"), "Ask session");
        assert_eq!(display_name("mcp__arbor__list_sessions"), "List sessions");
        // Another server's tools: the server, then the tool, each by the name it was given.
        assert_eq!(
            display_name("mcp__github__create_issue"),
            "github: create_issue"
        );
        assert_eq!(
            display_name("mcp__claude_ai_Google_Drive__search_files"),
            "claude_ai_Google_Drive: search_files"
        );
        assert_eq!(display_name("mcp__odd"), "mcp__odd");
        assert_eq!(display_name("Bash"), "Bash");
        let question = json!({ "session": "3", "question": "Which endpoint?" });
        assert_eq!(
            summarize("mcp__arbor__ask_session", &question, None),
            "Which endpoint?"
        );
    }

    #[test]
    fn oversized_tool_output_is_cut_on_a_character_boundary() {
        let text = "é".repeat(MAX_OUTPUT_BYTES);
        let clipped = clip(text);
        assert!(clipped.len() < MAX_OUTPUT_BYTES + 64);
        assert!(clipped.ends_with("more bytes)"));
    }
}
