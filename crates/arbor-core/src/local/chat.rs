//! Asking a local model something, and reading its answer as it arrives.
//!
//! Every runtime people use for models of their own (Ollama, LM Studio, llama.cpp, vLLM,
//! SGLang, Jan) serves the same thing: `POST …/chat/completions`, as OpenAI defined it, answered
//! as a stream of small pieces. This speaks that and nothing more particular, so one of them
//! is as good as another here. They differ at the edges, and what differs is taken either way:
//! thinking arrives as `reasoning_content`, as `reasoning`, or inside `<think>` in the text; a
//! tool call arrives in pieces or whole; its arguments as text or already as an object.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use reqwest::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

/// How long a server gets to begin answering. A model that has to be loaded into memory first
/// can take minutes over it.
const FIRST_WORD: Duration = Duration::from_secs(600);
/// How long it may then go without sending anything before it is given up on.
const SILENCE: Duration = Duration::from_secs(180);

/// A model on a server, and what gets a caller in.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Where the server takes chat completions from, up to and including the version.
    pub url: String,
    /// What the server calls the model.
    pub model: String,
    /// The key the server wants, if it wants one.
    pub key: Option<String>,
    /// How many requests its server is sent at once: see [`place`].
    pub at_once: u32,
}

/// Every place a server has, in parts that any number of requests at once from 1 to 16
/// divides evenly.
const PLACES: u32 = 720_720;

/// A place at the server of `at`, waited for while the server already has as many requests
/// as it is to be sent at once. Whoever asks a model holds one for as long as the request
/// lasts, whatever it asks for: a task handed over, a team's lead, a schedule's agent. The
/// longest waiting go first. Dropping it gives the place up.
pub async fn place(at: &Endpoint) -> tokio::sync::OwnedSemaphorePermit {
    static SERVERS: LazyLock<Mutex<HashMap<String, Arc<Semaphore>>>> =
        LazyLock::new(Mutex::default);
    let server = SERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(super::server(&at.url))
        .or_insert_with(|| Arc::new(Semaphore::new(PLACES as usize)))
        .clone();
    let taken = PLACES / at.at_once.clamp(1, super::MOST_AT_ONCE);
    server
        .acquire_many_owned(taken)
        .await
        .expect("the places of a server are never closed")
}

/// Without the key, and with the address cut back to its site.
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("url", &crate::agent::origin(&self.url))
            .field("model", &self.model)
            .field("key", &self.key.is_some())
            .finish()
    }
}

/// The HTTP client for talking to model servers. Nothing here has a deadline of its own for a
/// whole answer: a model on a slow computer takes as long as it takes.
pub fn client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .user_agent(concat!("Arbor/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("{error}"))
}

/// A tool the model wants called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// The arguments as the model wrote them: JSON, if it wrote them properly.
    pub arguments: String,
}

/// Everything a model said in answer to one request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    /// What it thought before answering, when its server says.
    pub reasoning: String,
    pub calls: Vec<Call>,
    /// It ran out of room before it had finished.
    pub cut_short: bool,
    /// How much it read and wrote, in tokens, when its server says.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// Its server refused what was asked on the side (how much was used, how hard to think),
    /// and answered once asked without. Worth asking plainly from the start next time.
    pub plain: bool,
}

/// A piece of an answer, as it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Reasoning(&'a str),
}

/// Why a model did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What the server answered with, if it was reached at all.
    pub status: Option<u16>,
    pub message: String,
}

impl Failure {
    fn plain(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
        }
    }

    /// Whether the server refused because this model cannot be given tools.
    pub fn no_tools(&self) -> bool {
        let said = self.message.to_lowercase();
        matches!(self.status, Some(400 | 404 | 422 | 500 | 501))
            && said.contains("tool")
            && [
                "not support",
                "unsupported",
                "no support",
                "cannot use",
                "not available",
            ]
            .iter()
            .any(|sign| said.contains(sign))
    }

    /// Whether the server is simply not there.
    pub fn unreachable(&self) -> bool {
        self.status.is_none()
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(status) => write!(f, "{} (the server answered {status})", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// What to ask.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    /// The conversation so far, as chat-completions messages.
    pub messages: &'a [Value],
    /// The tools on offer, as chat-completions tool definitions. Empty offers none.
    pub tools: &'a [Value],
    /// The most the model may write in answer, in tokens.
    pub most_tokens: u32,
    /// How hard it should think, in its server's words ("low", "high", …). `None` leaves that
    /// to the model. Servers and models that know no such thing ignore it, or refuse it and
    /// are then asked again without.
    pub effort: Option<&'a str>,
    /// Ask for nothing on the side, of a server already known to refuse it.
    pub plain: bool,
}

/// Put `ask` to the model at `at` and return all it said. `heard` is given each piece of text
/// and of thinking as it arrives. Dropping the future stops listening, which is how an answer
/// under way is called off.
pub async fn complete(
    http: &Client,
    at: &Endpoint,
    ask: Ask<'_>,
    heard: &mut (dyn FnMut(Piece<'_>) + Send),
) -> Result<Reply, Failure> {
    if ask.plain {
        return attempt(http, at, ask, false, heard).await;
    }
    match attempt(http, at, ask, true, heard).await {
        // A server that takes exception to what is asked on the side, how much was used and
        // how hard to think, is asked again without either.
        Err(refused) if matches!(refused.status, Some(400 | 422)) && !refused.no_tools() => {
            match attempt(http, at, ask, false, heard).await {
                Ok(reply) => Ok(Reply {
                    plain: true,
                    ..reply
                }),
                Err(_) => Err(refused),
            }
        }
        outcome => outcome,
    }
}

async fn attempt(
    http: &Client,
    at: &Endpoint,
    ask: Ask<'_>,
    extras: bool,
    heard: &mut (dyn FnMut(Piece<'_>) + Send),
) -> Result<Reply, Failure> {
    let mut body = json!({
        "model": at.model,
        "messages": ask.messages,
        "stream": true,
        "max_tokens": ask.most_tokens,
    });
    if !ask.tools.is_empty() {
        body["tools"] = ask.tools.into();
    }
    if extras {
        body["stream_options"] = json!({ "include_usage": true });
        if let Some(effort) = ask.effort.filter(|effort| !effort.trim().is_empty()) {
            body["reasoning_effort"] = effort.trim().into();
        }
    }
    let mut request = http
        .post(format!("{}/chat/completions", at.url))
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_string());
    if let Some(key) = at.key.as_deref().filter(|key| !key.is_empty()) {
        request = request.header(AUTHORIZATION, format!("Bearer {key}"));
    }
    let mut response = match tokio::time::timeout(FIRST_WORD, request.send()).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => return Err(Failure::plain(plainly(error, &at.url))),
        Err(_) => {
            return Err(Failure::plain(format!(
                "The server did not begin to answer within {} minutes.",
                FIRST_WORD.as_secs() / 60
            )));
        }
    };
    let status = response.status();
    if !status.is_success() {
        let said = response.text().await.unwrap_or_default();
        return Err(Failure {
            status: Some(status.as_u16()),
            message: said_wrong(&said, status.as_u16()),
        });
    }
    let streamed = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.contains("event-stream"));
    let mut reading = Reading::default();
    let mut whole = Vec::new();
    loop {
        let chunk = match tokio::time::timeout(SILENCE, response.chunk()).await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => break,
            Ok(Err(error)) => return Err(Failure::plain(plainly(error, &at.url))),
            Err(_) => {
                return Err(Failure::plain(format!(
                    "The server stopped answering part-way: nothing came for {} minutes.",
                    SILENCE.as_secs() / 60
                )));
            }
        };
        if !streamed {
            // A server that answers all at once, whatever it was asked.
            whole.extend_from_slice(&chunk);
        } else if reading.take(&chunk, heard)? {
            break;
        }
    }
    if !streamed {
        let answer: Value = serde_json::from_slice(&whole).map_err(|_| {
            Failure::plain("The server answered with something that is not a chat completion.")
        })?;
        reading.event(&answer, heard)?;
    }
    Ok(reading.finish(heard))
}

/// Why a request failed, without the address it was sent to beyond its site.
fn plainly(error: reqwest::Error, url: &str) -> String {
    let site = crate::agent::origin(url);
    if error.is_connect() {
        format!("Nothing is answering at {site}. Is the model's server running?")
    } else if error.is_timeout() {
        format!("The server at {site} took too long to answer.")
    } else {
        format!(
            "Talking to the server at {site} failed: {}.",
            error.without_url()
        )
    }
}

/// What a server said when it refused, boiled down to its own explanation.
fn said_wrong(body: &str, status: u16) -> String {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|answer| {
        let error = &answer["error"];
        error["message"]
            .as_str()
            .or(error.as_str())
            .or(answer["message"].as_str())
            .or(answer["detail"].as_str())
            .map(str::to_owned)
    });
    let said = said.unwrap_or_else(|| body.trim().to_owned());
    let said: String = said.chars().take(400).collect();
    match (said.trim(), status) {
        ("", 401 | 403) => "The server wants a key, or does not take this one.".to_owned(),
        ("", 404) => "The server has no chat completions at this address.".to_owned(),
        ("", _) => "The server refused the request.".to_owned(),
        (said, _) => said.to_owned(),
    }
}

/// A tool call as much of it as has arrived.
#[derive(Debug, Default)]
struct Partial {
    /// Which of the answer's calls the server says this is.
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

/// An answer being read: the bytes not yet made into lines, and all that the lines have said.
#[derive(Debug, Default)]
struct Reading {
    unread: Vec<u8>,
    reply: Reply,
    calls: Vec<Partial>,
    split: Split,
}

impl Reading {
    /// Take more of the stream. `Ok(true)` once the server has said it is done.
    fn take(
        &mut self,
        bytes: &[u8],
        heard: &mut (dyn FnMut(Piece<'_>) + Send),
    ) -> Result<bool, Failure> {
        self.unread.extend_from_slice(bytes);
        while let Some(end) = self.unread.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.unread.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:") else {
                // A comment that keeps the connection open, or a field this has no use for.
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                return Ok(true);
            }
            if let Ok(event) = serde_json::from_str::<Value>(data) {
                self.event(&event, heard)?;
            }
        }
        Ok(false)
    }

    /// Take one event of the stream, or a whole answer that was not streamed.
    fn event(
        &mut self,
        event: &Value,
        heard: &mut (dyn FnMut(Piece<'_>) + Send),
    ) -> Result<(), Failure> {
        if !event["error"].is_null() {
            let error = &event["error"];
            let said = error["message"]
                .as_str()
                .or(error.as_str())
                .unwrap_or("The model failed part-way.");
            return Err(Failure::plain(said));
        }
        if let Some(read) = event["usage"]["prompt_tokens"].as_u64() {
            self.reply.tokens_in = Some(read);
        }
        if let Some(written) = event["usage"]["completion_tokens"].as_u64() {
            self.reply.tokens_out = Some(written);
        }
        let choice = &event["choices"][0];
        if choice["finish_reason"].as_str() == Some("length") {
            self.reply.cut_short = true;
        }
        // Streamed, what is new is under "delta"; all at once, the whole of it under "message".
        let said = match &choice["delta"] {
            Value::Null => &choice["message"],
            delta => delta,
        };
        for field in ["reasoning_content", "reasoning", "thinking"] {
            if let Some(thought) = said[field].as_str().filter(|thought| !thought.is_empty()) {
                self.reply.reasoning.push_str(thought);
                heard(Piece::Reasoning(thought));
                break;
            }
        }
        if let Some(text) = said["content"].as_str().filter(|text| !text.is_empty()) {
            let reply = &mut self.reply;
            self.split.feed(text, &mut |piece| {
                match piece {
                    Piece::Text(text) => reply.text.push_str(text),
                    Piece::Reasoning(thought) => reply.reasoning.push_str(thought),
                }
                heard(piece);
            });
        }
        for (position, call) in said["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let index = call["index"].as_u64().unwrap_or(position as u64);
            let id = call["id"].as_str().unwrap_or_default();
            let function = &call["function"];
            let named = function["name"]
                .as_str()
                .is_some_and(|name| !name.is_empty());
            // More of the call the server last spoke of under this number, unless this is
            // plainly another: it gives another id, or it names a tool when the call before is
            // already whole. Some servers number every call 0, and some give no ids.
            let known = self
                .calls
                .iter()
                .rposition(|partial| partial.index == index)
                .filter(|at| {
                    let partial = &self.calls[*at];
                    let other_id = !id.is_empty() && !partial.id.is_empty() && partial.id != id;
                    let whole = !partial.name.is_empty()
                        && serde_json::from_str::<Value>(&partial.arguments).is_ok();
                    !(other_id || (named && whole))
                });
            let at = known.unwrap_or_else(|| {
                self.calls.push(Partial {
                    index,
                    ..Partial::default()
                });
                self.calls.len() - 1
            });
            let partial = &mut self.calls[at];
            if !id.is_empty() {
                partial.id = id.to_owned();
            }
            if let Some(name) = function["name"].as_str().filter(|name| !name.is_empty()) {
                // A name comes once and whole; repeated, it is the same name again.
                partial.name = name.to_owned();
            }
            match &function["arguments"] {
                Value::String(more) => partial.arguments.push_str(more),
                Value::Null => {}
                // Already taken apart, by a server that goes its own way.
                whole => partial.arguments = whole.to_string(),
            }
        }
        Ok(())
    }

    fn finish(mut self, heard: &mut (dyn FnMut(Piece<'_>) + Send)) -> Reply {
        let reply = &mut self.reply;
        self.split.flush(&mut |piece| {
            match piece {
                Piece::Text(text) => reply.text.push_str(text),
                Piece::Reasoning(thought) => reply.reasoning.push_str(thought),
            }
            heard(piece);
        });
        for (at, partial) in self.calls.into_iter().enumerate() {
            if partial.name.is_empty() {
                continue;
            }
            self.reply.calls.push(Call {
                id: if partial.id.is_empty() {
                    format!("call_{at}")
                } else {
                    partial.id
                },
                name: partial.name,
                arguments: partial.arguments,
            });
        }
        self.reply
    }
}

const THINK: &str = "<think>";
const END_THINK: &str = "</think>";

/// Tells thinking written into the text, between `<think>` and `</think>` at its very start,
/// from the answer that follows it. The tags can arrive split across pieces.
#[derive(Debug, Default)]
struct Split {
    /// What has arrived and cannot be told yet: it may be the beginning of a tag.
    held: String,
    state: SplitState,
    /// The thinking has just ended: the blank lines a model leaves after it are not the
    /// answer's, and are still being skipped.
    after_thinking: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum SplitState {
    /// Nothing but space has arrived: a `<think>` may still open the answer.
    #[default]
    Opening,
    Thinking,
    Answering,
}

impl Split {
    fn feed(&mut self, text: &str, out: &mut dyn FnMut(Piece<'_>)) {
        self.held.push_str(text);
        loop {
            match self.state {
                SplitState::Opening => {
                    let begun = self.held.trim_start();
                    if begun.is_empty() {
                        return;
                    }
                    if let Some(rest) = begun.strip_prefix(THINK) {
                        self.held = rest.to_owned();
                        self.state = SplitState::Thinking;
                    } else if THINK.starts_with(begun) {
                        // Could yet be the tag.
                        return;
                    } else {
                        self.state = SplitState::Answering;
                    }
                }
                SplitState::Thinking => {
                    if let Some(at) = self.held.find(END_THINK) {
                        let thought = self.held[..at].to_owned();
                        if !thought.is_empty() {
                            out(Piece::Reasoning(&thought));
                        }
                        self.held = self.held[at + END_THINK.len()..].to_owned();
                        self.after_thinking = true;
                        self.state = SplitState::Answering;
                    } else {
                        // All of it is thinking, but for an end that may be the tag beginning.
                        let keep = partial_tag(&self.held, END_THINK);
                        let thought: String = self.held.drain(..self.held.len() - keep).collect();
                        if !thought.is_empty() {
                            out(Piece::Reasoning(&thought));
                        }
                        return;
                    }
                }
                SplitState::Answering => {
                    let mut text = std::mem::take(&mut self.held);
                    if self.after_thinking {
                        text = text.trim_start().to_owned();
                        self.after_thinking = text.is_empty();
                    }
                    if !text.is_empty() {
                        out(Piece::Text(&text));
                    }
                    return;
                }
            }
        }
    }

    /// The answer is over: whatever was held back is what it looks like.
    fn flush(&mut self, out: &mut dyn FnMut(Piece<'_>)) {
        let held = std::mem::take(&mut self.held);
        if held.is_empty() {
            return;
        }
        match self.state {
            SplitState::Thinking => out(Piece::Reasoning(&held)),
            SplitState::Opening | SplitState::Answering => out(Piece::Text(&held)),
        }
    }
}

/// How many bytes at the end of `text` could be the beginning of `tag`.
fn partial_tag(text: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|length| text.ends_with(&tag[..*length]))
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::local::stand_in::{self, Turn};

    /// Read `stream` given in pieces of `size` bytes, and return the reply with what was heard.
    fn read(stream: &str, size: usize) -> (Reply, String, String) {
        let (mut text, mut thought) = (String::new(), String::new());
        let mut heard = |piece: Piece<'_>| match piece {
            Piece::Text(more) => text.push_str(more),
            Piece::Reasoning(more) => thought.push_str(more),
        };
        let mut reading = Reading::default();
        for chunk in stream.as_bytes().chunks(size) {
            if reading.take(chunk, &mut heard).unwrap() {
                break;
            }
        }
        let reply = reading.finish(&mut heard);
        (reply, text, thought)
    }

    fn data(event: Value) -> String {
        format!("data: {event}\n\n")
    }

    fn delta(delta: Value) -> String {
        data(json!({ "choices": [{ "index": 0, "delta": delta }] }))
    }

    #[test]
    fn an_answer_is_put_together_from_its_pieces_however_they_are_cut() {
        let stream = [
            ": keep-alive\n\n".to_owned(),
            delta(json!({ "role": "assistant", "content": "" })),
            delta(json!({ "reasoning_content": "Two and " })),
            delta(json!({ "reasoning_content": "three." })),
            delta(json!({ "content": "It is " })),
            delta(json!({ "content": "five — fünf." })),
            data(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] })),
            data(
                json!({ "choices": [], "usage": { "prompt_tokens": 12, "completion_tokens": 7 } }),
            ),
            "data: [DONE]\n\n".to_owned(),
            delta(json!({ "content": "never read" })),
        ]
        .concat();
        // In one piece, and cut anywhere, including through a character of several bytes.
        for size in [stream.len(), 1, 3, 7, 64] {
            let (reply, text, thought) = read(&stream, size);
            assert_eq!(reply.text, "It is five — fünf.", "in pieces of {size}");
            assert_eq!(reply.reasoning, "Two and three.");
            assert_eq!(
                (text.as_str(), thought.as_str()),
                ("It is five — fünf.", "Two and three.")
            );
            assert_eq!((reply.tokens_in, reply.tokens_out), (Some(12), Some(7)));
            assert!(!reply.cut_short && reply.calls.is_empty());
        }
    }

    #[test]
    fn tool_calls_are_read_in_pieces_whole_and_already_taken_apart() {
        // As OpenAI streams them: the name first, then the arguments a few letters at a time.
        let pieces = [
            delta(json!({ "tool_calls": [{ "index": 0, "id": "call_a", "type": "function", "function": { "name": "run", "arguments": "" } }] })),
            delta(json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "{\"comm" } }] })),
            delta(json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "and\":\"ls\"}" } }] })),
            delta(json!({ "tool_calls": [{ "index": 1, "id": "call_b", "function": { "name": "read", "arguments": "{\"path\":\"a\"}" } }] })),
            "data: [DONE]\n".to_owned(),
        ]
        .concat();
        let (reply, ..) = read(&pieces, 5);
        assert_eq!(
            reply.calls,
            [
                Call {
                    id: "call_a".into(),
                    name: "run".into(),
                    arguments: "{\"command\":\"ls\"}".into()
                },
                Call {
                    id: "call_b".into(),
                    name: "read".into(),
                    arguments: "{\"path\":\"a\"}".into()
                },
            ]
        );

        // As some servers send them: each whole, every one numbered 0, arguments as an object,
        // and one with neither a number nor an id.
        let whole = [
            delta(json!({ "tool_calls": [{ "index": 0, "id": "x1", "function": { "name": "run", "arguments": { "command": "ls" } } }] })),
            delta(json!({ "tool_calls": [{ "index": 0, "id": "x2", "function": { "name": "read", "arguments": "{}" } }] })),
            delta(json!({ "tool_calls": [{ "function": { "name": "write", "arguments": "{}" } }] })),
            "data: [DONE]\n".to_owned(),
        ]
        .concat();
        let (reply, ..) = read(&whole, 4096);
        let names: Vec<&str> = reply.calls.iter().map(|call| call.name.as_str()).collect();
        assert_eq!(names, ["run", "read", "write"]);
        assert_eq!(reply.calls[0].arguments, "{\"command\":\"ls\"}");
        assert_eq!(reply.calls[1].id, "x2");
        assert_eq!(reply.calls[2].id, "call_2");

        // A server that repeats the name with every piece is still speaking of one call.
        let repeated = [
            delta(json!({ "tool_calls": [{ "index": 0, "id": "r1", "function": { "name": "run", "arguments": "{\"command\":" } }] })),
            delta(json!({ "tool_calls": [{ "index": 0, "id": "r1", "function": { "name": "run", "arguments": "\"ls\"}" } }] })),
            "data: [DONE]\n".to_owned(),
        ]
        .concat();
        let (reply, ..) = read(&repeated, 4096);
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].arguments, "{\"command\":\"ls\"}");
    }

    #[test]
    fn a_call_with_no_id_is_given_one() {
        let stream = [
            delta(json!({ "tool_calls": [{ "index": 0, "function": { "name": "run", "arguments": "{}" } }] })),
            "data: [DONE]\n".to_owned(),
        ]
        .concat();
        let (reply, ..) = read(&stream, 4096);
        assert_eq!(reply.calls[0].id, "call_0");
    }

    #[test]
    fn thinking_written_into_the_text_is_told_from_the_answer() {
        let told = |pieces: &[&str]| {
            let (mut text, mut thought) = (String::new(), String::new());
            let mut split = Split::default();
            let mut out = |piece: Piece<'_>| match piece {
                Piece::Text(more) => text.push_str(more),
                Piece::Reasoning(more) => thought.push_str(more),
            };
            for piece in pieces {
                split.feed(piece, &mut out);
            }
            split.flush(&mut out);
            (text, thought)
        };
        let both = ("Five.".to_owned(), "Two and three.".to_owned());
        assert_eq!(told(&["<think>Two and three.</think>\n\nFive."]), both);
        // The tags cut anywhere.
        assert_eq!(
            told(&["\n<th", "ink>Two and", " three.</thi", "nk>", "\n\nFive."]),
            both
        );
        assert_eq!(told(&["<", "think>Two and three.<", "/think>Five."]), both);
        // No thinking: the text is the answer, tags later in it and all.
        assert_eq!(
            told(&["Five. <think>not thinking</think>"]).0,
            "Five. <think>not thinking</think>"
        );
        assert_eq!(
            told(&["<", "b>bold"]),
            ("<b>bold".to_owned(), String::new())
        );
        // Cut off in the middle of thinking: it is still thinking.
        assert_eq!(
            told(&["<think>Two and"]),
            (String::new(), "Two and".to_owned())
        );
        assert_eq!(told(&["<thi"]), ("<thi".to_owned(), String::new()));
    }

    #[test]
    fn a_reply_cut_short_and_a_failure_part_way_are_both_said() {
        let short = [
            delta(json!({ "content": "It is" })),
            data(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "length" }] })),
            "data: [DONE]\n".to_owned(),
        ]
        .concat();
        assert!(read(&short, 4096).0.cut_short);

        let mut reading = Reading::default();
        let failed = reading.take(
            data(json!({ "error": { "message": "out of memory" } })).as_bytes(),
            &mut |_| {},
        );
        assert_eq!(failed.unwrap_err().message, "out of memory");
    }

    #[test]
    fn what_a_server_says_when_it_refuses_is_boiled_down() {
        assert_eq!(
            said_wrong(r#"{"error":{"message":"model not found"}}"#, 404),
            "model not found"
        );
        assert_eq!(
            said_wrong(r#"{"error":"no such model"}"#, 404),
            "no such model"
        );
        assert_eq!(said_wrong(r#"{"detail":"bad"}"#, 400), "bad");
        assert_eq!(said_wrong("plain words\n", 500), "plain words");
        assert!(said_wrong("", 401).contains("key"));
        assert!(said_wrong("", 404).contains("no chat completions"));

        let refused = |status, message: &str| Failure {
            status: Some(status),
            message: message.into(),
        };
        assert!(
            refused(
                400,
                "registry.ollama.ai/library/gemma3:4b does not support tools"
            )
            .no_tools()
        );
        assert!(refused(400, "Tool calling is not supported for this model").no_tools());
        assert!(!refused(400, "unknown field stream_options").no_tools());
        assert!(
            !Failure::plain("does not support tools").no_tools(),
            "nobody answered"
        );
        assert!(Failure::plain("x").unreachable());
    }

    /// A server is sent no more requests at once than it is set to take, whoever asks, and
    /// by whichever of its names.
    #[tokio::test]
    async fn a_server_has_only_so_many_places() {
        let at = |url: &str, at_once| Endpoint {
            url: url.into(),
            model: "m".into(),
            key: None,
            at_once,
        };
        let wait = Duration::from_millis(50);
        let first = place(&at("http://localhost:47001/v1", 1)).await;
        let same = at("http://127.0.0.1:47001/v1", 1);
        let second = place(&same);
        tokio::pin!(second);
        assert!(tokio::time::timeout(wait, &mut second).await.is_err());
        // Another server is not held up by it.
        let _other = place(&at("http://127.0.0.1:47002/v1", 1)).await;
        drop(first);
        let second = tokio::time::timeout(wait, second).await.unwrap();
        drop(second);

        let _one = place(&at("http://127.0.0.1:47001/v1", 2)).await;
        let _two = place(&at("http://127.0.0.1:47001/v1", 2)).await;
        let two = at("http://127.0.0.1:47001/v1", 2);
        assert!(tokio::time::timeout(wait, place(&two)).await.is_err());
    }

    #[tokio::test]
    async fn a_server_is_asked_and_its_answer_read() {
        let server = stand_in::serve(vec![
            Turn::thinks_then_says("Hm.", "Hello."),
            Turn::calls(&[("run", json!({ "command": "ls" }))]),
            Turn::Whole(
                json!({ "choices": [{ "message": { "content": "All at once.", "tool_calls": [
                { "id": "w1", "function": { "name": "read", "arguments": "{\"path\":\"x\"}" } }
            ] }, "finish_reason": "tool_calls" }], "usage": { "prompt_tokens": 3, "completion_tokens": 4 } }),
            ),
        ]);
        let http = client().unwrap();
        let at = server.endpoint();
        let messages = [json!({ "role": "user", "content": "Hi" })];
        let tools = [json!({ "type": "function", "function": { "name": "run" } })];
        let ask = Ask {
            messages: &messages,
            tools: &tools,
            most_tokens: 99,
            effort: Some("low"),
            plain: false,
        };

        let mut heard = Vec::new();
        let reply = complete(&http, &at, ask, &mut |piece| {
            heard.push(format!("{piece:?}"))
        })
        .await
        .unwrap();
        assert_eq!(
            (reply.text.as_str(), reply.reasoning.as_str()),
            ("Hello.", "Hm.")
        );
        assert_eq!(heard, ["Reasoning(\"Hm.\")", "Text(\"Hello.\")"]);
        assert!(reply.tokens_out.is_some());

        let reply = complete(&http, &at, ask, &mut |_| {}).await.unwrap();
        assert_eq!(reply.calls[0].name, "run");
        assert_eq!(reply.calls[0].arguments, "{\"command\":\"ls\"}");

        // Not streamed, though it was asked to be.
        let reply = complete(&http, &at, ask, &mut |_| {}).await.unwrap();
        assert_eq!(reply.text, "All at once.");
        assert_eq!(reply.calls[0].id, "w1");
        assert_eq!(reply.tokens_in, Some(3));

        // What it was sent: the model, the tools, the limit, and the key.
        let asked = server.asked();
        assert_eq!(asked[0]["model"], "stand-in");
        assert_eq!(asked[0]["stream"], true);
        assert_eq!(asked[0]["max_tokens"], 99);
        assert_eq!(asked[0]["reasoning_effort"], "low");
        assert_eq!(asked[0]["tools"][0]["function"]["name"], "run");
        assert_eq!(asked[0]["messages"][0]["content"], "Hi");
        assert_eq!(
            server.keys(),
            ["Bearer s3cret", "Bearer s3cret", "Bearer s3cret"]
        );

        // With nothing on offer, no tools are spoken of at all.
        let bare = Ask { tools: &[], ..ask };
        let _ = complete(&http, &at, bare, &mut |_| {}).await;
        assert!(server.asked()[3].get("tools").is_none());
    }

    #[tokio::test]
    async fn a_refusal_says_why_and_one_over_what_was_asked_is_tried_again_without() {
        let http = client().unwrap();
        let messages = [json!({ "role": "user", "content": "Hi" })];
        let ask = Ask {
            messages: &messages,
            tools: &[],
            most_tokens: 9,
            effort: Some("low"),
            plain: false,
        };

        let server = stand_in::serve(vec![
            Turn::Fails(
                400,
                r#"{"error":{"message":"unknown field stream_options"}}"#.into(),
            ),
            Turn::says("Fine without."),
        ]);
        let reply = complete(&http, &server.endpoint(), ask, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(reply.text, "Fine without.");
        assert!(reply.plain, "it is known now to want asking plainly");
        let asked = server.asked();
        assert!(
            asked[0].get("stream_options").is_some() && asked[1].get("stream_options").is_none()
        );
        assert!(
            asked[0].get("reasoning_effort").is_some()
                && asked[1].get("reasoning_effort").is_none()
        );

        // Known to want that, it is asked plainly from the start.
        let server = stand_in::serve(vec![Turn::says("Plainly.")]);
        let plainly = Ask { plain: true, ..ask };
        let reply = complete(&http, &server.endpoint(), plainly, &mut |_| {})
            .await
            .unwrap();
        assert!(!reply.plain);
        let asked = server.asked();
        assert!(
            asked[0].get("stream_options").is_none() && asked[0].get("reasoning_effort").is_none()
        );

        // One that refuses either way gives its first reason, and no tools is not tried twice.
        let server = stand_in::serve(vec![
            Turn::Fails(400, r#"{"error":{"message":"model is broken"}}"#.into()),
            Turn::Fails(400, r#"{"error":{"message":"still broken"}}"#.into()),
            Turn::Fails(
                400,
                r#"{"error":{"message":"m does not support tools"}}"#.into(),
            ),
        ]);
        let failed = complete(&http, &server.endpoint(), ask, &mut |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            failed.to_string(),
            "model is broken (the server answered 400)"
        );
        let failed = complete(&http, &server.endpoint(), ask, &mut |_| {})
            .await
            .unwrap_err();
        assert!(failed.no_tools());
        assert_eq!(server.asked().len(), 3);

        // Nobody there at all.
        let nowhere = Endpoint {
            url: "http://127.0.0.1:1/v1".into(),
            model: "m".into(),
            key: None,
            at_once: 1,
        };
        let failed = complete(&http, &nowhere, ask, &mut |_| {})
            .await
            .unwrap_err();
        assert!(failed.unreachable());
        assert!(
            failed
                .message
                .contains("Nothing is answering at http://127.0.0.1:1"),
            "{failed}"
        );
    }

    #[test]
    fn an_endpoint_is_printed_without_its_key() {
        let at = Endpoint {
            url: "http://me:pa55@box.example/v1".into(),
            model: "m".into(),
            key: Some("s3cret".into()),
            at_once: 1,
        };
        let printed = format!("{at:?}");
        assert!(
            !printed.contains("s3cret") && !printed.contains("pa55"),
            "{printed}"
        );
    }
}
