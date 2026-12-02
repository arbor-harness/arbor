//! Claude Code's headless protocol, as a pure state machine.
//!
//! [`Decoder::line`] turns one line of `--output-format stream-json` into [`AgentEvent`]s, and
//! [`Decoder::command`] turns an [`AgentCommand`] into the lines Claude Code reads on stdin.
//! Nothing here does I/O, so the whole protocol is testable from captured output.
//!
//! The format gains fields and event types between Claude Code releases, so everything is read
//! leniently from `serde_json::Value` and anything unrecognised is skipped.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::agent::AgentCommand;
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
    /// JSON values to write to the CLI's stdin, one per line.
    pub replies: Vec<Value>,
}

#[derive(Debug, Default)]
pub(crate) struct Decoder {
    running: bool,
    interrupting: bool,
    announced: Option<SessionInfo>,
    /// Blocks seen streaming whose complete message has not arrived yet, per API message id.
    open_blocks: HashMap<String, Vec<OpenBlock>>,
    last_message_id: Option<String>,
    /// Permission requests awaiting an answer: request id -> the tool input to echo back.
    pending: HashMap<String, Value>,
    /// Sub-agents announced so far, keyed by the tool call that started them.
    subagents: HashMap<String, Subagent>,
    /// Claude Code's task id for a sub-agent -> the tool call that started it.
    task_owners: HashMap<String, String>,
    /// Changes of model or effort the CLI was asked for and has not answered: request id ->
    /// what was asked, in words.
    switching: HashMap<String, &'static str>,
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
                if let Some(id) = v["request_id"].as_str()
                    && self.pending.remove(id).is_some()
                {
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
            AgentCommand::Prompt(text) => {
                out.replies.push(json!({
                    "type": "user",
                    "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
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
            AgentCommand::SetModel { model, effort } => {
                // "default" is how the CLI's own list names leaving the choice to it.
                let model = model.filter(|model| model != "default");
                for (what, request) in [
                    ("model", json!({ "subtype": "set_model", "model": model })),
                    (
                        "effort",
                        json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } }),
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
            AgentCommand::Shutdown => {}
        }
    }

    /// The CLI's answer to something it was asked. Only a change of model or effort is waited
    /// on: one that took is shown at once, and one that did not is said.
    fn control_response(&mut self, response: &Value, out: &mut Output) {
        let Some(what) = self.switching.remove(str_of(&response["request_id"])) else {
            return;
        };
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
            }
            "status" => {
                if v["status"].is_string() {
                    self.mark_running(out);
                }
            }
            "task_summary" => out.events.push(AgentEvent::Activity(owned(&v["detail"]))),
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
                out.events
                    .push(AgentEvent::PermissionRequest(PermissionRequest {
                        id: request_id.to_owned(),
                        tool: owned(&request["display_name"]).unwrap_or_else(|| tool.to_owned()),
                        tool_call_id: owned(&request["tool_use_id"]),
                        summary: summarize(tool, &input, self.cwd()),
                        detail: describe(tool, &input, self.cwd()),
                    }));
                self.pending.insert(request_id.to_owned(), input);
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

    fn cwd(&self) -> Option<&str> {
        self.announced.as_ref()?.cwd.as_deref()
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
                    },
                    RateWindow {
                        name: "seven_day".into(),
                        utilization: Some(0.5),
                        resets_at: Some(1_900_400_000),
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
    fn a_change_of_model_and_effort_is_asked_of_the_running_cli() {
        let (mut decoder, mut out) = decode(&[json!({
            "type": "system", "subtype": "init", "session_id": "s1", "model": "claude-small-1",
        })]);
        out.events.clear();
        decoder.command(
            AgentCommand::SetModel {
                model: Some("big".into()),
                effort: None,
            },
            &mut out,
        );
        let asked: Vec<&Value> = out.replies.iter().map(|reply| &reply["request"]).collect();
        assert_eq!(
            asked,
            [
                &json!({ "subtype": "set_model", "model": "big" }),
                &json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": null } }),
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
    fn a_model_the_cli_will_not_change_to_is_said() {
        let mut decoder = Decoder::default();
        let mut out = Output::default();
        decoder.command(
            AgentCommand::SetModel {
                // The CLI's own name for leaving the choice to it.
                model: Some("default".into()),
                effort: Some("high".into()),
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
            [notice(NoticeLevel::Error, "The model was not changed: Model 'x' not found.")]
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
        assert_eq!(
            display_name("mcp__github__create_issue"),
            "mcp__github__create_issue"
        );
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
