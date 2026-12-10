//! The tool servers the person set up, as a local model reaches them.
//!
//! A CLI is handed the person's tool servers and reaches them itself. A local model comes with
//! no CLI, so this is its client of the Model Context Protocol: it starts a server that runs as
//! a program, or reaches one at a web address, asks what tools it has, offers them to the
//! model under names of their own, and calls them when the model asks.
//!
//! A small model has little room, and a server can offer a great many tools. When all of them
//! together take no more than a small part of that room, the model is offered them all. When
//! they would take more, it is offered none of them to begin with, only `find_tools`: it asks
//! for what it needs in a few words, is told of the tools that answer, and is offered those
//! from then on, as many as a part of its room holds.
//!
//! - [`Connection`]: one server, reached.
//! - [`Servers`]: the person's servers as one model is given them.
//! - [`check`]: whether each of some servers can be reached, and what it offers.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use reqwest::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{Value, json};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;

use super::worker::Group;
use crate::agent::{ServerReport, ToolServer, Transport};
use crate::process::{self, Io};

/// The version of the protocol asked for.
const PROTOCOL: &str = "2025-06-18";
/// The longest reaching a server and finding out what it offers may take, unless one of its
/// calls is to take less.
const OPENING: Duration = Duration::from_secs(30);
/// What the names of the tools a model is offered begin with.
pub(crate) const PREFIX: &str = "mcp__";
/// The longest name a tool may be offered under: what the servers of models take.
const LONGEST_NAME: usize = 64;
/// How much of a tool's description the model is shown, and how much when room is short.
const DESCRIPTION: usize = 1_000;
const SHORT_DESCRIPTION: usize = 200;
/// The most pages of tools a server is asked for, in case one never stops.
const MOST_PAGES: usize = 50;
/// The tool a model looks the tools of servers up with, when there are too many to offer.
pub(crate) const FIND: &str = "find_tools";
/// The other names a model may call it by.
const FIND_ALSO: [&str; 7] = [
    "find_tool",
    "search_tools",
    "search_tool",
    "lookup_tools",
    "look_up_tools",
    "list_tools",
    "tools",
];
/// How many tools a look-up shows in full, and offers from then on; how many more it names;
/// and how many of each server's it names when nothing answers.
const MOST_SHOWN: usize = 8;
const MOST_ALSO: usize = 20;
const MOST_NAMED: usize = 30;
/// How much of a tool's description a look-up shows, and how much when it lists a server's.
const SUMMARY: usize = 120;
const BRIEF: usize = 60;
/// Words a model puts in what it looks for that say nothing of which tool it wants.
pub(crate) const NOISE: [&str; 22] = [
    "tool", "tools", "server", "servers", "mcp", "use", "using", "the", "for", "and", "with",
    "from", "that", "this", "into", "about", "need", "want", "some", "any", "please", "can",
];
/// How many of a server's tools the model is told of by name before it starts, and in how
/// many characters at most, when it looks them up.
const HINTED: usize = 5;
const HINT: usize = 90;

/// One tool server, reached.
pub(crate) struct Connection {
    /// What the person called it.
    pub name: String,
    /// Whether its tools may be called without asking the person.
    pub trusted: bool,
    /// The longest one call may take.
    within: Duration,
    link: Link,
    asked: u64,
    /// Why it can no longer be used, once it cannot.
    gone: Option<String>,
}

/// How a server is talked to.
enum Link {
    Http {
        http: Client,
        url: String,
        headers: Vec<(String, String)>,
        /// What the server named this connection, if it did.
        session: Option<String>,
    },
    Command(Running),
}

/// A server that runs as a program of its own, read from and written to a line at a time.
struct Running {
    /// Its process group: dropped, it takes the program down with whatever it started.
    _group: Group,
    child: Child,
    stdin: ChildStdin,
    heard: mpsc::UnboundedReceiver<Io>,
    /// The last few things it said on its error output, to explain it by if it stops.
    errors: VecDeque<String>,
}

/// Why a request had no answer.
enum Trouble {
    /// The server is gone, and every request from now on would fail the same way.
    Gone(String),
    Other(String),
}

impl Connection {
    /// Reach `server`, starting it in `cwd` if it is a program, and find out what tools it
    /// offers: those, as it lists them. `Err` says why it could not be reached, in a few
    /// words that follow a colon.
    pub async fn open(
        http: &Client,
        server: &ToolServer,
        cwd: &Path,
    ) -> Result<(Self, Vec<Value>), String> {
        let within = Duration::from_secs(server.call_timeout_secs.max(1));
        let link = match &server.transport {
            Transport::Http { url, headers } => Link::Http {
                http: http.clone(),
                url: url.clone(),
                headers: headers.clone(),
                session: None,
            },
            Transport::Command { program, args, env } => {
                Link::Command(start(program, args, env, cwd)?)
            }
        };
        let mut connection = Self {
            name: server.name.clone(),
            trusted: server.trusted,
            within,
            link,
            asked: 0,
            gone: None,
        };
        let opening = OPENING.min(within);
        let listed = tokio::time::timeout(opening, async {
            connection
                .rpc(
                    "initialize",
                    json!({
                        "protocolVersion": PROTOCOL,
                        "capabilities": {},
                        "clientInfo": { "name": "arbor", "version": env!("CARGO_PKG_VERSION") },
                    }),
                    opening,
                )
                .await?;
            connection.notify("notifications/initialized").await;
            let mut tools = Vec::new();
            let mut cursor: Option<String> = None;
            for _ in 0..MOST_PAGES {
                let params = match &cursor {
                    Some(cursor) => json!({ "cursor": cursor }),
                    None => json!({}),
                };
                let listed = connection.rpc("tools/list", params, opening).await?;
                tools.extend(listed["tools"].as_array().cloned().unwrap_or_default());
                match listed["nextCursor"].as_str() {
                    Some(next) if !next.is_empty() => cursor = Some(next.to_owned()),
                    _ => break,
                }
            }
            Ok::<_, String>(tools)
        })
        .await;
        match listed {
            Ok(Ok(tools)) => Ok((connection, tools)),
            Ok(Err(why)) => Err(why),
            Err(_) => Err(format!(
                "it did not answer within {} seconds",
                opening.as_secs()
            )),
        }
    }

    /// Call its tool `tool`: what it said, and whether that is a failure.
    pub async fn call(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        let result = self.call_whole(tool, arguments).await;
        (said(&result, None), result["isError"] == true)
    }

    /// Call its tool `tool` and return what it gave back as it gave it, pictures and all, for
    /// a caller that passes it on. A call that could not be made is a failure put in words.
    pub async fn call_whole(&mut self, tool: &str, arguments: Value) -> Value {
        let failed = |text: String| json!({ "content": [{ "type": "text", "text": text }], "isError": true });
        if let Some(why) = &self.gone {
            return failed(format!(
                "The tool server `{}` has stopped, so `{tool}` could not be called: {why}.",
                self.name
            ));
        }
        let params = json!({ "name": tool, "arguments": arguments });
        match self.rpc("tools/call", params, self.within).await {
            Ok(result) => result,
            Err(why) if self.gone.is_some() => failed(format!(
                "The tool server `{}` has stopped, so `{tool}` could not be called: {why}.",
                self.name
            )),
            Err(why) => failed(format!("Calling `{tool}` failed: {why}.")),
        }
    }

    /// Tell the server something that needs no answer.
    async fn notify(&mut self, method: &str) {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        if let Some(request) = self.link.request(&body) {
            let _ = tokio::time::timeout(Duration::from_secs(10), request.send()).await;
        } else if let Link::Command(running) = &mut self.link {
            let _ = process::write_line(&mut running.stdin, &body).await;
        }
    }

    /// Ask the server something and return its answer, or why there is none.
    async fn rpc(
        &mut self,
        method: &str,
        params: Value,
        within: Duration,
    ) -> Result<Value, String> {
        if let Some(why) = &self.gone {
            return Err(why.clone());
        }
        self.asked += 1;
        let id = self.asked;
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let answer = match tokio::time::timeout(within, self.link.ask(&body, id)).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(Trouble::Gone(why))) => {
                self.gone = Some(why.clone());
                return Err(why);
            }
            Ok(Err(Trouble::Other(why))) => return Err(why),
            Err(_) => {
                return Err(format!(
                    "it did not answer within {} seconds",
                    within.as_secs()
                ));
            }
        };
        if let Some(error) = answer.get("error") {
            let message = error["message"].as_str().unwrap_or_default().trim();
            return Err(match message.trim_end_matches('.') {
                "" => "it refused, and said not why".to_owned(),
                message => format!("it refused: {message}"),
            });
        }
        match answer.get("result") {
            Some(result) => Ok(result.clone()),
            None => Err("it answered with something that is not an answer".to_owned()),
        }
    }
}

impl Link {
    /// A request carrying `body`, for a server at a web address.
    fn request(&self, body: &Value) -> Option<reqwest::RequestBuilder> {
        let Self::Http {
            http,
            url,
            headers,
            session,
        } = self
        else {
            return None;
        };
        let mut request = http
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(body.to_string());
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        if let Some(session) = session {
            request = request.header("Mcp-Session-Id", session.as_str());
        }
        Some(request)
    }

    /// Send `body`, a request numbered `id`, and wait for the answer to it.
    async fn ask(&mut self, body: &Value, id: u64) -> Result<Value, Trouble> {
        if let Some(request) = self.request(body) {
            let other = |error: reqwest::Error| Trouble::Other(error.without_url().to_string());
            let response = request.send().await.map_err(other)?;
            let status = response.status();
            let session = response
                .headers()
                .get("mcp-session-id")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            let streamed = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|kind| kind.to_str().ok())
                .is_some_and(|kind| kind.contains("event-stream"));
            let text = response.text().await.map_err(other)?;
            if let (Some(session), Self::Http { session: kept, .. }) = (session, &mut *self) {
                *kept = Some(session);
            }
            if !status.is_success() {
                return Err(Trouble::Other(format!("it answered {status}")));
            }
            let answer = if streamed {
                text.lines()
                    .filter_map(|line| line.trim().strip_prefix("data:"))
                    .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
                    .find(|answer| answer["id"] == id)
                    .unwrap_or(Value::Null)
            } else {
                serde_json::from_str(&text).unwrap_or(Value::Null)
            };
            return Ok(answer);
        }
        let Self::Command(running) = self else {
            return Err(Trouble::Other("it cannot be reached".to_owned()));
        };
        if process::write_line(&mut running.stdin, body).await.is_err() {
            return Err(Trouble::Gone(running.stopped().await));
        }
        loop {
            match running.heard.recv().await {
                Some(Io::Stdout(line)) => {
                    // A server can write things that are not messages: those are passed over.
                    let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
                        continue;
                    };
                    if message.get("method").is_some() {
                        // Something it asks of this end, which is answered, or tells it, which
                        // needs no answer.
                        if let Some(asked) = message.get("id") {
                            let answer = match message["method"].as_str() {
                                Some("ping") => {
                                    json!({ "jsonrpc": "2.0", "id": asked, "result": {} })
                                }
                                _ => json!({
                                    "jsonrpc": "2.0",
                                    "id": asked,
                                    "error": { "code": -32601, "message": "Arbor does not do that." },
                                }),
                            };
                            let _ = process::write_line(&mut running.stdin, &answer).await;
                        }
                        continue;
                    }
                    if message["id"] == id {
                        return Ok(message);
                    }
                }
                Some(Io::Stderr(line)) => process::remember(&mut running.errors, &line),
                Some(Io::StdoutClosed) | None => {
                    return Err(Trouble::Gone(running.stopped().await));
                }
            }
        }
    }
}

impl Running {
    /// Why it stopped, as far as can be told: how it ended, and the last it said of itself.
    async fn stopped(&mut self) -> String {
        let ended = tokio::time::timeout(Duration::from_millis(500), self.child.wait()).await;
        // What it said last is given a moment to arrive.
        let late = tokio::time::sleep(Duration::from_millis(100));
        tokio::pin!(late);
        loop {
            tokio::select! {
                heard = self.heard.recv() => match heard {
                    Some(Io::Stderr(line)) => process::remember(&mut self.errors, &line),
                    Some(_) => {}
                    None => break,
                },
                () = &mut late => break,
            }
        }
        let mut why = match ended {
            Ok(Ok(status)) => match status.code() {
                Some(code) => format!("it stopped, with exit code {code}"),
                None => "it was stopped by a signal".to_owned(),
            },
            _ => "it stopped answering".to_owned(),
        };
        if !self.errors.is_empty() {
            let said: Vec<&str> = self.errors.iter().map(String::as_str).collect();
            why.push_str(&format!(". It said: {}", said.join(" / ")));
        }
        why
    }
}

/// Start the program a server runs as, in `cwd`.
fn start(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
) -> Result<Running, String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            format!("`{program}` could not be started: there is no such program")
        }
        _ => format!("`{program}` could not be started: {error}"),
    })?;
    let group = Group(child.id());
    let (told, heard) = mpsc::unbounded_channel();
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(format!("`{program}` could not be talked to"));
    };
    process::pump(stdout, told.clone(), true);
    process::pump(stderr, told, false);
    Ok(Running {
        _group: group,
        child,
        stdin,
        heard,
        errors: VecDeque::new(),
    })
}

/// What a tool gave back, as the model is told it. With `shown`, its pictures are put there as
/// data URLs, for a model that reads pictures to be shown after; without, they are left out.
fn said(result: &Value, mut shown: Option<&mut Vec<String>>) -> String {
    let parts: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part["type"].as_str() {
            Some("text") => part["text"].as_str().unwrap_or_default().to_owned(),
            Some("image") => match (&mut shown, part["mimeType"].as_str(), part["data"].as_str()) {
                (Some(shown), Some(kind), Some(data)) => {
                    shown.push(format!("data:{kind};base64,{data}"));
                    "[an image, shown below]".to_owned()
                }
                _ => "[an image, left out]".to_owned(),
            },
            Some("audio") => "[a sound recording, left out]".to_owned(),
            Some("resource") => match part["resource"]["text"].as_str() {
                Some(text) => text.to_owned(),
                None => "[a file, left out]".to_owned(),
            },
            Some("resource_link") => match part["uri"].as_str() {
                Some(uri) => format!("[a link to {uri}]"),
                None => "[a link, left out]".to_owned(),
            },
            _ => "[something that is not text, left out]".to_owned(),
        })
        .collect();
    if parts.is_empty() {
        return match result.get("structuredContent") {
            Some(structured) if !structured.is_null() => structured.to_string(),
            _ => "(It gave nothing back.)".to_owned(),
        };
    }
    parts.join("\n")
}

/// A tool as a chat-completions tool definition: `parameters` from the schema a server gives,
/// when that is an object.
pub(crate) fn definition(name: &str, description: &str, schema: &Value) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": match schema {
                Value::Object(schema) => Value::Object(schema.clone()),
                _ => json!({ "type": "object", "properties": {} }),
            },
        },
    })
}

/// `name` with nothing in it but what a tool's name may hold.
fn plain(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The first `most` characters of `text`.
pub(crate) fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let kept: String = text.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// What a tool from `server` called `tool` is offered as: unlike any name in `taken`.
fn offered_name(server: &str, tool: &str, taken: &HashSet<String>) -> String {
    let whole = format!("{PREFIX}{}__{}", plain(server), plain(tool));
    let first: String = whole.chars().take(LONGEST_NAME).collect();
    if !taken.contains(&first) {
        return first;
    }
    (2u32..)
        .map(|n| {
            let after = format!("_{n}");
            let kept: String = whole.chars().take(LONGEST_NAME - after.len()).collect();
            format!("{kept}{after}")
        })
        .find(|name| !taken.contains(name))
        .unwrap_or(first)
}

/// What the model is told of the tools of `servers`, by their names, if there are any.
pub(crate) fn told_of(servers: &[&str]) -> Option<String> {
    if servers.is_empty() {
        return None;
    }
    let each: Vec<String> = servers
        .iter()
        .map(|server| format!("`{PREFIX}{}__...` from {server}", plain(server)))
        .collect();
    let listed = match each.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => each.join(""),
    };
    Some(format!(
        "Tools whose names begin with `{PREFIX}` come from tool servers the person set up: \
         {listed}. Call them like any other tool."
    ))
}

/// What the model is told of `servers`, each with the names of its tools, when it looks them
/// up rather than being offered them: how many each has, and a few by name, for a hint of what
/// it is for.
pub(crate) fn told_to_look_up(servers: &[(&str, Vec<&str>)]) -> Option<String> {
    if servers.is_empty() {
        return None;
    }
    let each: Vec<String> = servers
        .iter()
        .map(|(server, tools)| {
            let mut hinted: Vec<&str> = Vec::new();
            for name in tools.iter().take(HINTED) {
                if hinted.iter().map(|name| name.len() + 2).sum::<usize>() + name.len() > HINT {
                    break;
                }
                hinted.push(name);
            }
            match (tools.len(), hinted.is_empty()) {
                (1, false) => format!("{server} (1 tool: {})", hinted[0]),
                (1, true) => format!("{server} (1 tool)"),
                (of, false) => format!("{server} ({of} tools, such as {})", hinted.join(", ")),
                (of, true) => format!("{server} ({of} tools)"),
            }
        })
        .collect();
    Some(format!(
        "The person set up tool servers: {}. Their tools are not listed here, to save room. \
         When one could help, call `{FIND}` with a few words on what you need. The tools it \
         finds can then be called like any other, by names that begin `{PREFIX}`.",
        each.join("; ")
    ))
}

/// The definition of [`FIND`], as a model is offered it.
fn find_definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": FIND,
            "description": "Find the tools of the person's tool servers that could help, and \
                            how to call them. The tools found can be called from then on.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "A few words on what you need, or a server's name.",
                    },
                },
                "required": ["query"],
            },
        },
    })
}

/// Whether a model that called `name` meant [`FIND`], however it put it.
pub(crate) fn means_find(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case(FIND) || FIND_ALSO.iter().any(|also| name.eq_ignore_ascii_case(also))
}

/// The words of `text`, in small letters, however short.
fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words of `text` that are worth looking for: in small letters, and longer than two.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut last: Option<char> = None;
    for c in text.chars() {
        // A capital after a small letter starts a word of its own, as in `createIssue`.
        let starts = c.is_uppercase() && last.is_some_and(char::is_lowercase);
        if !c.is_alphanumeric() || starts {
            words.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
        last = Some(c);
    }
    words.push(word);
    words.retain(|word| word.chars().count() > 2);
    words
}

/// Whether `asked` and `word` are as good as one word: the same, or one the start of the other,
/// as `issue` and `issues` are.
pub(crate) fn alike(asked: &str, word: &str) -> bool {
    asked == word || word.starts_with(asked) || asked.starts_with(word)
}

/// What a tool given `schema` is called with, in short: `(repo: string, body?: string)`.
fn signature(schema: &Value) -> String {
    let Some(properties) = schema["properties"].as_object() else {
        return "()".to_owned();
    };
    let required: Vec<&str> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| properties.contains_key(*name))
        .collect();
    let kind = |property: &Value| -> String {
        let one = |kind: &Value| match kind.as_str() {
            Some("array") => match property["items"]["type"].as_str() {
                Some(item) => format!("{item}[]"),
                None => "array".to_owned(),
            },
            Some(kind) => kind.to_owned(),
            None => "any".to_owned(),
        };
        match &property["type"] {
            Value::Array(kinds) => {
                let kinds: Vec<String> = kinds
                    .iter()
                    .filter(|kind| kind.as_str() != Some("null"))
                    .map(one)
                    .collect();
                if kinds.is_empty() {
                    "any".to_owned()
                } else {
                    kinds.join(" | ")
                }
            }
            kind => one(kind),
        }
    };
    let mut each: Vec<String> = required
        .iter()
        .map(|name| format!("{name}: {}", kind(&properties[*name])))
        .collect();
    each.extend(
        properties
            .iter()
            .filter(|(name, _)| !required.contains(&name.as_str()))
            .map(|(name, property)| format!("{name}?: {}", kind(property))),
    );
    format!("({})", each.join(", "))
}

/// The first sentence of `description`, cut to a line.
fn summary(description: &str) -> String {
    let description = description.trim();
    let line = description.lines().next().unwrap_or_default();
    let sentence = match line.find(". ") {
        Some(at) => &line[..=at],
        None => line,
    };
    cut(sentence.trim(), SUMMARY)
}

/// `names`, a comma between each, and how many more there are after the first `most`.
pub(crate) fn some_of(names: &[&str], most: usize) -> String {
    let mut listed = names[..names.len().min(most)].join(", ");
    if names.len() > most {
        listed.push_str(&format!(" and {} more", names.len() - most));
    }
    listed
}

/// One tool of the person's servers, as a model is offered it.
struct Tool {
    /// What the model calls it.
    name: String,
    /// Which server it is of, by its place among them, and what that server calls it.
    server: usize,
    tool: String,
    description: String,
    schema: Value,
    /// Its server says it only reads.
    reads_only: bool,
}

impl Tool {
    fn definition(&self, short: bool) -> Value {
        let mut defined = definition(
            &self.name,
            &cut(
                self.description.trim(),
                if short {
                    SHORT_DESCRIPTION
                } else {
                    DESCRIPTION
                },
            ),
            &self.schema,
        );
        if short
            && let Some(properties) = defined["function"]["parameters"]
                .get_mut("properties")
                .and_then(Value::as_object_mut)
        {
            for property in properties.values_mut() {
                if let Some(property) = property.as_object_mut() {
                    property.remove("description");
                }
            }
        }
        defined
    }

    /// Whether a model that called `name` can only have meant this one, the tool of
    /// `server`: by the name its server gives it, or with the server's name before it in
    /// some other way than the one it was offered under.
    fn answers_to(&self, name: &str, server: &str) -> bool {
        let (server, tool) = (plain(server), plain(&self.tool));
        let same = |other: &str| name.eq_ignore_ascii_case(other);
        same(&self.tool)
            || same(&tool)
            || ["__", "_", ".", "/", ":", "-"].iter().any(|between| {
                same(&format!("{server}{between}{tool}"))
                    || same(&format!("mcp{between}{server}{between}{tool}"))
            })
    }
}

/// A tool a model asked for, as it is called and asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    /// Where it is among the tools.
    pub at: usize,
    /// What the model was offered it as.
    pub name: String,
    pub server: String,
    /// What its server calls it.
    pub tool: String,
    /// Whether the person is asked before it is called, unless everything goes ahead anyway:
    /// its server is not trusted, and it does more than read.
    pub asks_first: bool,
}

/// The person's tool servers as one model is given them: those that could be reached, with
/// their tools under the names the model calls them by.
#[derive(Default)]
pub(crate) struct Servers {
    connections: Vec<Connection>,
    tools: Vec<Tool>,
    /// Whether there are too many tools to offer the model all of them, so that it looks up
    /// the ones it needs with [`FIND`].
    looked_up: bool,
    /// The room the tools were last fitted into, in characters.
    room: usize,
    /// The tools it looked up or called, by their places among the tools, the latest last.
    recent: Vec<usize>,
    /// What the model is offered, as tool definitions.
    offered: Vec<Value>,
}

impl Servers {
    /// Reach every one of `servers` at once, from `cwd`, and fit their tools into a model with
    /// `room` characters of room. Also returns, a sentence each, what the person is to be
    /// told: the servers that could not be reached.
    pub async fn connect(
        http: &Client,
        servers: &[ToolServer],
        cwd: &Path,
        room: usize,
    ) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let mut set = Self::default();
        let mut taken = HashSet::new();
        for (server, opened) in open_all(http, servers, cwd).await {
            let (connection, listed) = match opened {
                Ok(opened) => opened,
                Err(why) => {
                    problems.push(format!(
                        "The tool server `{}` could not be reached, so the local model goes \
                         without it: {why}.",
                        server.name
                    ));
                    continue;
                }
            };
            let at = set.connections.len();
            for tool in &listed {
                let Some(called) = tool["name"].as_str().filter(|name| !name.is_empty()) else {
                    continue;
                };
                let name = offered_name(&server.name, called, &taken);
                taken.insert(name.clone());
                set.tools.push(Tool {
                    name,
                    server: at,
                    tool: called.to_owned(),
                    description: tool["description"].as_str().unwrap_or_default().to_owned(),
                    schema: tool["inputSchema"].clone(),
                    reads_only: tool["annotations"]["readOnlyHint"] == true,
                });
            }
            set.connections.push(connection);
        }
        set.fit(room);
        (set, problems)
    }

    /// Whether there are no tools from any server.
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Whether the model looks the tools up with [`FIND`] rather than being offered them all.
    pub fn looked_up(&self) -> bool {
        self.looked_up
    }

    /// Fit the tools into a model with `room` characters of room. All of them are offered if
    /// together they take no more than a tenth of it. Otherwise none are to begin with, only
    /// [`FIND`], and the ones it finds and calls are offered in a sixth of it.
    pub fn fit(&mut self, room: usize) {
        let all: usize = self
            .tools
            .iter()
            .map(|tool| tool.definition(false).to_string().len())
            .sum();
        self.room = room;
        self.looked_up = all > room / 10;
        self.offer();
    }

    /// Work out again what the model is offered: every tool, or [`FIND`] and the tools it used
    /// last, as many of them as there is room for. The ones used longest ago go first.
    fn offer(&mut self) {
        if !self.looked_up {
            self.offered = self
                .tools
                .iter()
                .map(|tool| tool.definition(false))
                .collect();
            return;
        }
        let share = self.room / 6;
        let defined = |recent: &[usize], short: bool| -> Vec<Value> {
            let mut kept = recent.to_vec();
            kept.sort_unstable();
            kept.iter()
                .map(|at| self.tools[*at].definition(short))
                .collect()
        };
        let size = |defined: &[Value]| -> usize {
            defined.iter().map(|tool| tool.to_string().len()).sum()
        };
        let mut recent = self.recent.clone();
        let mut offered = defined(&recent, false);
        if size(&offered) > share {
            offered = defined(&recent, true);
            // The one used last stays, even if it alone is larger than the share.
            while size(&offered) > share && recent.len() > 1 {
                recent.remove(0);
                offered = defined(&recent, true);
            }
        }
        self.recent = recent;
        self.offered = std::iter::once(find_definition()).chain(offered).collect();
    }

    /// Note the tool at `at` as the one used last.
    fn used(&mut self, at: usize) {
        self.recent.retain(|other| *other != at);
        self.recent.push(at);
    }

    /// The tools the model is offered, as chat-completions tool definitions: [`FIND`] first,
    /// when it looks them up.
    pub fn tools(&self) -> &[Value] {
        &self.offered
    }

    /// The names of the servers that have tools, in order.
    pub fn named(&self) -> Vec<&str> {
        self.connections
            .iter()
            .enumerate()
            .filter(|(at, _)| self.tools.iter().any(|tool| tool.server == *at))
            .map(|(_, connection)| connection.name.as_str())
            .collect()
    }

    /// What the model is told of the servers before it starts, if there are any with tools.
    pub fn told(&self) -> Option<String> {
        if !self.looked_up {
            return told_of(&self.named());
        }
        let each: Vec<(&str, Vec<&str>)> = self
            .connections
            .iter()
            .enumerate()
            .map(|(at, connection)| {
                let of = self
                    .tools
                    .iter()
                    .filter(|tool| tool.server == at)
                    .map(|tool| tool.tool.as_str())
                    .collect();
                (connection.name.as_str(), of)
            })
            .filter(|(_, of): &(&str, Vec<&str>)| !of.is_empty())
            .collect();
        told_to_look_up(&each)
    }

    /// Look up the tools that answer to `query`, a few words or a server's name, and offer the
    /// best of them from now on. Returns what the model is told: how to call the ones it is
    /// now offered, the names of the others, or, when none answer, the names of all of them.
    pub fn look_up(&mut self, query: &str) -> String {
        let query = query.trim();
        // A tool asked for by its name is all that is shown, or the few that have that name.
        let named: Vec<usize> = (0..self.tools.len())
            .filter(|at| {
                let tool = &self.tools[*at];
                tool.name.eq_ignore_ascii_case(query)
                    || tool.answers_to(query, &self.connections[tool.server].name)
            })
            .collect();
        if !named.is_empty() {
            return self.load(&named);
        }
        // The servers it names, if it names any, and what else it asks for.
        let said = tokens(query);
        let servers: Vec<usize> = (0..self.connections.len())
            .filter(|at| {
                let of = tokens(&self.connections[*at].name);
                !of.is_empty() && of.iter().all(|token| said.contains(token))
            })
            .collect();
        let besides: Vec<String> = words(query)
            .into_iter()
            .filter(|word| !NOISE.contains(&word.as_str()))
            .filter(|word| {
                !servers
                    .iter()
                    .any(|at| tokens(&self.connections[*at].name).contains(word))
            })
            .collect();
        // A word of a tool's own name scores 3, and of its description 1. A server named only
        // narrows the tools down to its own.
        let mut scored: Vec<(usize, usize)> = self
            .tools
            .iter()
            .enumerate()
            .filter(|(_, tool)| servers.is_empty() || servers.contains(&tool.server))
            .map(|(at, tool)| {
                let (name, description) = (words(&tool.tool), tool.description.to_lowercase());
                let score = besides
                    .iter()
                    .map(|asked| {
                        if name.iter().any(|word| alike(asked, word)) {
                            3
                        } else if description.contains(asked.as_str()) {
                            1
                        } else {
                            0
                        }
                    })
                    .sum();
                (at, score)
            })
            .filter(|(_, score)| *score > 0)
            .collect();
        // The best first; of those as good, the first a server lists.
        scored.sort_by_key(|(at, score)| (std::cmp::Reverse(*score), *at));
        match (scored.is_empty(), servers.is_empty()) {
            (false, _) => {
                let ranked: Vec<usize> = scored.iter().map(|(at, _)| *at).collect();
                self.load(&ranked)
            }
            (true, false) => self.of_servers(&servers),
            // Asking for nothing in particular, as `tools` does, is no failure to find it.
            (true, true) if besides.is_empty() => self.all_named(""),
            (true, true) => self.all_named(query),
        }
    }

    /// The size of the tools at `at`, shortened, as the model would be offered them.
    fn size_of(&self, at: &[usize]) -> usize {
        at.iter()
            .map(|at| self.tools[*at].definition(true).to_string().len())
            .sum()
    }

    /// Offer the best of `ranked` from now on, as many as there is room for and at least one,
    /// and tell the model how to call those. The rest it is told only the names of.
    fn load(&mut self, ranked: &[usize]) -> String {
        let share = self.room / 6;
        let mut loaded = 1;
        while loaded < ranked.len().min(MOST_SHOWN) && self.size_of(&ranked[..=loaded]) <= share {
            loaded += 1;
        }
        let (shown, also) = ranked.split_at(loaded);
        // The best one ends up as the one used last.
        for at in shown.iter().rev() {
            self.used(*at);
        }
        self.offer();
        let mut told: Vec<String> = shown
            .iter()
            .map(|at| {
                let tool = &self.tools[*at];
                let about = summary(&tool.description);
                let signature = format!("{}{}", tool.name, signature(&tool.schema));
                if about.is_empty() {
                    signature
                } else {
                    format!("{signature} - {about}")
                }
            })
            .collect();
        if also.is_empty() {
            told.push("You can call the tools above from now on.".to_owned());
        } else {
            let also: Vec<&str> = also
                .iter()
                .map(|at| self.tools[*at].name.as_str())
                .collect();
            told.push(format!("Also: {}", some_of(&also, MOST_ALSO)));
            told.push(
                "You can call the tools above from now on. To call one named under Also, look \
                 it up first by its name."
                    .to_owned(),
            );
        }
        told.join("\n")
    }

    /// What the model is told when it names only `servers`: their tools, a line each, and how
    /// to see how to call one. If they all fit in the room, they are offered at once instead.
    fn of_servers(&mut self, servers: &[usize]) -> String {
        let of: Vec<usize> = (0..self.tools.len())
            .filter(|at| servers.contains(&self.tools[*at].server))
            .collect();
        if of.len() <= MOST_SHOWN && self.size_of(&of) <= self.room / 6 {
            return self.load(&of);
        }
        let names: Vec<&str> = servers
            .iter()
            .map(|at| self.connections[*at].name.as_str())
            .collect();
        let mut told = vec![format!("The tools of {}:", names.join(" and "))];
        told.extend(of.iter().take(MOST_NAMED).map(|at| {
            let tool = &self.tools[*at];
            match cut(&summary(&tool.description), BRIEF) {
                about if about.is_empty() => format!("- {}", tool.tool),
                about => format!("- {} - {about}", tool.tool),
            }
        }));
        if of.len() > MOST_NAMED {
            told.push(format!("and {} more", of.len() - MOST_NAMED));
        }
        told.push(format!(
            "Call `{FIND}` with the name of the one you want, to see how to call it."
        ));
        told.join("\n")
    }

    /// What the model is told when nothing answers to `query`: every server, with the names
    /// of its tools.
    fn all_named(&self, query: &str) -> String {
        let mut told = vec![if query.is_empty() {
            "The tools of the person's tool servers, by name:".to_owned()
        } else {
            format!(
                "No tool answers to `{query}`. The tools of the person's tool servers, by name:"
            )
        }];
        for (at, connection) in self.connections.iter().enumerate() {
            let names: Vec<&str> = self
                .tools
                .iter()
                .filter(|tool| tool.server == at)
                .map(|tool| tool.tool.as_str())
                .collect();
            if !names.is_empty() {
                told.push(format!(
                    "- {}: {}",
                    connection.name,
                    some_of(&names, MOST_NAMED)
                ));
            }
        }
        told.push(format!(
            "Call `{FIND}` again with words from a name to see how to call that tool."
        ));
        told.join("\n")
    }

    /// The tool the model means by `name`: the one of all the tools that has that name, or,
    /// when `forgiving`, the only one it could mean if it got the name a little wrong, as a
    /// small model can. It need not have been offered.
    pub fn find(&self, name: &str, forgiving: bool) -> Option<Found> {
        let name = name.trim();
        let at = match self.tools.iter().position(|tool| tool.name == name) {
            Some(at) => at,
            None if forgiving => {
                let meant: Vec<usize> = self
                    .tools
                    .iter()
                    .enumerate()
                    .filter(|(_, tool)| tool.answers_to(name, &self.connections[tool.server].name))
                    .map(|(at, _)| at)
                    .collect();
                match meant.as_slice() {
                    [only] => *only,
                    _ => return None,
                }
            }
            None => return None,
        };
        let tool = &self.tools[at];
        let connection = &self.connections[tool.server];
        Some(Found {
            at,
            name: tool.name.clone(),
            server: connection.name.clone(),
            tool: tool.tool.clone(),
            asks_first: !connection.trusted && !tool.reads_only,
        })
    }

    /// Call the tool at `at`, as [`Servers::find`] found it, with `arguments`: what it said,
    /// and whether that is a failure. Pictures it gave back are put in `shown`, if there is
    /// somewhere to put them: see [`said`]. When the model looks tools up, it is offered this
    /// one from now on.
    pub async fn call(
        &mut self,
        at: usize,
        arguments: Value,
        shown: Option<&mut Vec<String>>,
    ) -> (String, bool) {
        let Some(tool) = self.tools.get(at) else {
            return ("There is no such tool.".to_owned(), true);
        };
        let (server, called) = (tool.server, tool.tool.clone());
        if self.looked_up {
            self.used(at);
            self.offer();
        }
        let result = self.connections[server]
            .call_whole(&called, arguments)
            .await;
        (said(&result, shown), result["isError"] == true)
    }
}

/// Reach each of `servers` at once, each with what came of it, in the order given.
pub(crate) async fn open_all(
    http: &Client,
    servers: &[ToolServer],
    cwd: &Path,
) -> Vec<(ToolServer, Result<(Connection, Vec<Value>), String>)> {
    let opening: Vec<_> = servers
        .iter()
        .map(|server| {
            let (http, server, cwd) = (http.clone(), server.clone(), cwd.to_owned());
            tokio::spawn(async move { Connection::open(&http, &server, &cwd).await })
        })
        .collect();
    let mut opened = Vec::new();
    for (server, opening) in servers.iter().zip(opening) {
        let outcome = opening
            .await
            .unwrap_or_else(|_| Err("reaching it failed part way".to_owned()));
        opened.push((server.clone(), outcome));
    }
    opened
}

/// Try `servers` from `cwd` as a local model would reach them: one report each, in the order
/// given, with the names its tools have on the server.
pub(crate) async fn check(http: &Client, servers: &[ToolServer], cwd: &Path) -> Vec<ServerReport> {
    open_all(http, servers, cwd)
        .await
        .into_iter()
        .map(|(server, opened)| match opened {
            Ok((_, listed)) => ServerReport {
                name: server.name,
                tools: listed
                    .iter()
                    .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
                    .collect(),
                problem: None,
            },
            Err(why) => ServerReport {
                name: server.name,
                tools: Vec::new(),
                problem: Some(format!("It could not be reached: {why}.")),
            },
        })
        .collect()
}

/// Tool servers for tests: a little program, run with `sh`, that offers a few tools, and one at
/// a web address that offers whatever it is given.
#[cfg(test)]
pub(crate) mod stub {
    use std::net::{Ipv4Addr, SocketAddr};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use serde_json::{Value, json};

    use crate::agent::{ToolServer, Transport};

    /// The program. It numbers requests as they come, as this end does, and answers each:
    /// `search`, which only reads, first asks this end something of its own; `add_note`
    /// changes something; `fail` fails; on its second page are `picture` and `shape`, which
    /// give back no text.
    const SCRIPT: &str = r#"n=0
while IFS= read -r line; do
  case "$line" in
    *'"method":"notifications/'*) continue ;;
  esac
  n=$((n+1))
  text=$(printf '%s' "$line" | sed -n 's/.*"text":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"stub","version":"1"}}}\n' "$n" ;;
    *'"method":"tools/list"'*'"cursor":"more"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"picture","inputSchema":{"type":"object"}},{"name":"shape","inputSchema":"none"}]}}\n' "$n" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"nextCursor":"more","tools":[{"name":"search","description":"Search the notes.","inputSchema":{"type":"object","properties":{"text":{"type":"string","description":"What to look for."}},"required":["text"]},"annotations":{"readOnlyHint":true}},{"name":"add_note","description":"Add a note.","inputSchema":{"type":"object","properties":{"text":{"type":"string"}}}},{"name":"fail","description":"Always fails."}]}}\n' "$n" ;;
    *'"name":"search"'*)
      printf '{"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"looking"}}\n'
      printf 'not a message at all\n'
      printf '{"jsonrpc":"2.0","id":"up-1","method":"ping"}\n'
      IFS= read -r pong
      printf '{"jsonrpc":"2.0","id":"up-2","method":"roots/list"}\n'
      IFS= read -r roots
      case "$pong" in *'"id":"up-1"'*'"result":{}'*|*'"result":{}'*'"id":"up-1"'*) pong=answered ;; *) pong=unanswered ;; esac
      case "$roots" in *'"id":"up-2"'*'"code":-32601'*|*'"code":-32601'*'"id":"up-2"'*) roots=refused ;; *) roots=unrefused ;; esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"found: %s"},{"type":"text","text":"ping %s, roots %s, word %s"}]}}\n' "$n" "$text" "$pong" "$roots" "$STUB_WORD" ;;
    *'"name":"add_note"'*)
      printf '%s\n' "$text" >> notes.txt
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"added: %s"}]}}\n' "$n" "$text" ;;
    *'"name":"fail"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"no such note"}]}}\n' "$n" ;;
    *'"name":"picture"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"image","data":"AAAA","mimeType":"image/png"},{"type":"text","text":"a cat"}]}}\n' "$n" ;;
    *'"name":"shape"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[],"structuredContent":{"sides":3}}}\n' "$n" ;;
    *)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Unknown method."}}\n' "$n" ;;
  esac
done
"#;

    /// Write the program into `dir`, and return where it is.
    pub fn script(dir: &Path) -> PathBuf {
        let path = dir.join("stub-server.sh");
        std::fs::write(&path, SCRIPT).unwrap();
        path
    }

    /// The program as a tool server called `name`, written into `dir`.
    pub fn server(dir: &Path, name: &str, trusted: bool) -> ToolServer {
        ToolServer {
            name: name.into(),
            transport: Transport::Command {
                program: "sh".into(),
                args: vec![script(dir).display().to_string()],
                env: vec![("STUB_WORD".into(), "hello".into())],
            },
            trusted,
            call_timeout_secs: 20,
        }
    }

    /// A tool server at a web address that offers `tools`, each of which says it was called.
    /// It wants a key, names the connection, and lists its tools as a stream of events.
    pub fn at_address(tools: Vec<Value>) -> ToolServer {
        let listener =
            std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let router = Router::new()
            .route("/mcp", post(answer))
            .with_state(Arc::new(tools));
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        ToolServer {
            name: "tracker".into(),
            transport: Transport::Http {
                url,
                headers: vec![("Authorization".into(), "Bearer k3y".into())],
            },
            trusted: false,
            call_timeout_secs: 20,
        }
    }

    async fn answer(
        State(tools): State<Arc<Vec<Value>>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let header = |name| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        if header(header::AUTHORIZATION.as_str()) != "Bearer k3y" {
            return (StatusCode::UNAUTHORIZED, "Who are you?").into_response();
        }
        let asked: Value = serde_json::from_slice(&body).unwrap();
        let Some(id) = asked.get("id").cloned() else {
            return StatusCode::ACCEPTED.into_response();
        };
        let method = asked["method"].as_str().unwrap_or_default();
        if method != "initialize" && header("mcp-session-id") != "s-1" {
            return (StatusCode::BAD_REQUEST, "No session.").into_response();
        }
        let result = match method {
            "initialize" => {
                let result = json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": super::PROTOCOL, "capabilities": { "tools": {} } } });
                return ([("mcp-session-id", "s-1")], axum::Json(result)).into_response();
            }
            "tools/list" => {
                let listed = json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": *tools } });
                return (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    format!(
                        "event: message\ndata: {}\n\n",
                        json!({ "jsonrpc": "2.0", "method": "notifications/progress" })
                    ) + &format!("event: message\ndata: {listed}\n\n"),
                )
                    .into_response();
            }
            "tools/call" => match asked["params"]["name"].as_str() {
                Some("missing") => {
                    return axum::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "No tool called missing." } })).into_response();
                }
                Some(name) => {
                    json!({ "content": [{ "type": "text", "text": format!("called {name} with {}", asked["params"]["arguments"]) }] })
                }
                None => json!({}),
            },
            _ => json!({}),
        };
        axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
    }

    pub fn tool(name: &str, description: &str) -> Value {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": { "title": { "type": "string", "description": "The title of the issue, in a few words." } } },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::stub::{at_address, tool};
    use super::*;

    fn names(servers: &Servers) -> Vec<String> {
        servers
            .tools()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn http() -> Client {
        super::super::chat::client().unwrap()
    }

    #[tokio::test]
    async fn a_program_is_started_its_tools_listed_and_called() {
        let dir = tempfile::tempdir().unwrap();
        let notes = stub::server(dir.path(), "notes", false);
        let (mut servers, problems) = Servers::connect(&http(), &[notes], dir.path(), 60_000).await;
        assert!(problems.is_empty(), "{problems:?}");
        // Every page of them, each under a name of its own.
        assert_eq!(
            names(&servers),
            [
                "mcp__notes__search",
                "mcp__notes__add_note",
                "mcp__notes__fail",
                "mcp__notes__picture",
                "mcp__notes__shape",
            ]
        );
        let search = &servers.tools()[0]["function"];
        assert_eq!(search["description"], "Search the notes.");
        assert_eq!(search["parameters"]["required"], json!(["text"]));
        // A schema that is not one is taken for none.
        assert_eq!(
            servers.tools()[4]["function"]["parameters"],
            json!({ "type": "object", "properties": {} })
        );
        assert_eq!(servers.named(), ["notes"]);

        // Only one that more than reads, of a server not trusted, is asked about first.
        let search = servers.find("mcp__notes__search", false).unwrap();
        assert_eq!(
            (
                search.server.as_str(),
                search.tool.as_str(),
                search.asks_first
            ),
            ("notes", "search", false)
        );
        assert!(
            servers
                .find("mcp__notes__add_note", false)
                .unwrap()
                .asks_first
        );

        // What the server asks of this end on the way is answered, and what it tells it, or
        // writes that is no message at all, is passed over. Its environment is what it was
        // given, and it runs in the folder.
        let (said, failed) = servers
            .call(search.at, json!({ "text": "cats" }), None)
            .await;
        assert!(!failed);
        assert_eq!(
            said,
            "found: cats\nping answered, roots refused, word hello"
        );
        let add = servers.find("mcp__notes__add_note", false).unwrap();
        assert_eq!(
            servers.call(add.at, json!({ "text": "milk" }), None).await,
            ("added: milk".to_owned(), false)
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(),
            "milk\n"
        );
        let fail = servers.find("mcp__notes__fail", false).unwrap();
        assert_eq!(
            servers.call(fail.at, json!({}), None).await,
            ("no such note".to_owned(), true)
        );
        let picture = servers.find("mcp__notes__picture", false).unwrap();
        assert_eq!(
            servers.call(picture.at, json!({}), None).await.0,
            "[an image, left out]\na cat"
        );
        // A model that reads pictures is shown it instead.
        let mut shown = Vec::new();
        assert_eq!(
            servers
                .call(picture.at, json!({}), Some(&mut shown))
                .await
                .0,
            "[an image, shown below]\na cat"
        );
        assert_eq!(shown, ["data:image/png;base64,AAAA"]);
        let shape = servers.find("mcp__notes__shape", false).unwrap();
        assert_eq!(
            servers.call(shape.at, json!({}), None).await.0,
            r#"{"sides":3}"#
        );
    }

    #[tokio::test]
    async fn a_server_at_a_web_address_is_reached_with_its_key_and_its_session() {
        let tracker = at_address(vec![tool("create_issue", "Create an issue.")]);
        let dir = tempfile::tempdir().unwrap();
        let (mut servers, problems) =
            Servers::connect(&http(), std::slice::from_ref(&tracker), dir.path(), 60_000).await;
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(names(&servers), ["mcp__tracker__create_issue"]);
        let found = servers.find("mcp__tracker__create_issue", false).unwrap();
        assert!(found.asks_first);
        let (said, failed) = servers
            .call(found.at, json!({ "title": "Fix it" }), None)
            .await;
        assert!(!failed);
        assert_eq!(said, r#"called create_issue with {"title":"Fix it"}"#);
        // What the server refuses is said, with its reason.
        let (mut connection, _) = Connection::open(&http(), &tracker, dir.path())
            .await
            .unwrap();
        let (said, failed) = connection.call("missing", json!({})).await;
        assert!(failed);
        assert_eq!(
            said,
            "Calling `missing` failed: it refused: No tool called missing."
        );

        // Without its key it is not reached, and that is said.
        let mut keyless = tracker;
        keyless.transport = match keyless.transport {
            Transport::Http { url, .. } => Transport::Http {
                url,
                headers: Vec::new(),
            },
            other => other,
        };
        let (servers, problems) = Servers::connect(&http(), &[keyless], dir.path(), 60_000).await;
        assert!(servers.is_empty());
        assert_eq!(
            problems,
            [
                "The tool server `tracker` could not be reached, so the local model goes without \
              it: it answered 401 Unauthorized."
            ]
        );
    }

    #[tokio::test]
    async fn a_server_that_cannot_be_reached_is_said_and_the_others_still_work() {
        let dir = tempfile::tempdir().unwrap();
        let command = |name: &str, program: &str, args: &[&str]| ToolServer {
            name: name.into(),
            transport: Transport::Command {
                program: program.into(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                env: Vec::new(),
            },
            trusted: true,
            call_timeout_secs: 20,
        };
        let missing = command("missing", "no-such-program-for-arbor", &[]);
        let dies = command(
            "dies",
            "sh",
            &["-c", "echo 'NOTES_KEY is not set' >&2; exit 3"],
        );
        let silent = ToolServer {
            call_timeout_secs: 1,
            ..command("silent", "sh", &["-c", "sleep 30"])
        };
        let notes = stub::server(dir.path(), "notes", true);
        let (mut servers, problems) =
            Servers::connect(&http(), &[missing, dies, notes, silent], dir.path(), 60_000).await;
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(
            problems[0],
            "The tool server `missing` could not be reached, so the local model goes without \
             it: `no-such-program-for-arbor` could not be started: there is no such program."
        );
        assert!(
            problems[1].starts_with("The tool server `dies` could not be reached")
                && problems[1].contains("exit code 3")
                && problems[1].contains("NOTES_KEY is not set"),
            "{}",
            problems[1]
        );
        assert!(
            problems[2].contains("`silent`")
                && problems[2].contains("did not answer within 1 seconds"),
            "{}",
            problems[2]
        );
        assert_eq!(servers.named(), ["notes"]);
        let search = servers.find("mcp__notes__search", false).unwrap();
        assert!(
            !servers
                .call(search.at, json!({ "text": "x" }), None)
                .await
                .1
        );

        // One that stops while in use says so, then and every time after.
        let (mut connection, _) = Connection::open(
            &http(),
            &stub::server(dir.path(), "notes", true),
            dir.path(),
        )
        .await
        .unwrap();
        let Link::Command(running) = &mut connection.link else {
            panic!("it runs as a program");
        };
        running.child.start_kill().unwrap();
        let (said, failed) = connection.call("search", json!({})).await;
        assert!(
            failed && said.starts_with("The tool server `notes` has stopped"),
            "{said}"
        );
        let (again, _) = connection.call("search", json!({})).await;
        assert_eq!(again, said);
    }

    #[tokio::test]
    async fn tools_are_named_so_that_a_model_can_take_them_and_found_when_it_names_them_loosely() {
        let dir = tempfile::tempdir().unwrap();
        let long = "a_very_long_tool_name_that_goes_on_and_on_and_on_and_on_and_on";
        let tracker = at_address(vec![
            tool("issues.create", "Create one."),
            tool("issues_create", "Create one too."),
            tool(long, "Long."),
            tool(&format!("{long}_too"), "Longer."),
            tool("search", "Search the issues."),
        ]);
        let notes = stub::server(dir.path(), "notes", false);
        let (servers, _) = Servers::connect(&http(), &[tracker, notes], dir.path(), 60_000).await;
        let names = names(&servers);
        assert_eq!(names[0], "mcp__tracker__issues_create");
        assert_eq!(names[1], "mcp__tracker__issues_create_2");
        assert_eq!(names[2].len(), 64);
        assert_eq!(names[3].len(), 64);
        assert!(names[3].ends_with("_2"), "{}", names[3]);
        let unique: HashSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len());

        // A name a little wrong is taken for the one tool it can mean, and no other.
        let meant = |name: &str| servers.find(name, true).map(|found| found.name);
        assert_eq!(meant("add_note").as_deref(), Some("mcp__notes__add_note"));
        assert_eq!(
            meant("notes__add_note").as_deref(),
            Some("mcp__notes__add_note")
        );
        assert_eq!(
            meant("notes.add_note").as_deref(),
            Some("mcp__notes__add_note")
        );
        assert_eq!(
            meant("mcp_notes_add_note").as_deref(),
            Some("mcp__notes__add_note")
        );
        assert_eq!(
            meant("tracker/search").as_deref(),
            Some("mcp__tracker__search")
        );
        assert_eq!(meant("search"), None, "both servers have one");
        assert_eq!(meant("delete"), None);
        assert!(servers.find("add_note", false).is_none());
        assert!(
            servers.find("notes.fail", true).is_some() && servers.find("nothing", true).is_none()
        );
    }

    /// A tracker with a great many tools: a few for issues, with a schema of some size, and
    /// many more that each do a thing.
    fn many() -> Vec<Value> {
        let mut many = vec![
            json!({
                "name": "create_issue",
                "description": "Create an issue in a repository. It is open until closed.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "repo": { "type": "string", "description": "The repository." },
                        "title": { "type": "string" },
                        "body": { "type": "string" },
                        "labels": { "type": "array", "items": { "type": "string" } },
                    },
                    "required": ["repo", "title"],
                },
            }),
            tool("list_issues", "List the issues."),
            tool("close_issue", "Close one."),
            tool("add_comment", "Comment on an issue or a pull request."),
        ];
        many.extend((0..36).map(|n| tool(&format!("tool_{n}"), &"Does a thing. ".repeat(40))));
        many
    }

    fn size(tools: &[Value]) -> usize {
        tools.iter().map(|tool| tool.to_string().len()).sum()
    }

    #[tokio::test]
    async fn a_few_small_tools_are_offered_up_front_and_described_in_full() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = at_address(vec![
            tool("create_issue", "Create an issue."),
            tool("search", &"Search the issues. ".repeat(100)),
        ]);
        let (servers, problems) = Servers::connect(&http(), &[tracker], dir.path(), 60_000).await;
        assert!(problems.is_empty(), "{problems:?}");
        assert!(!servers.looked_up());
        assert_eq!(
            names(&servers),
            ["mcp__tracker__create_issue", "mcp__tracker__search"]
        );
        // Each is described in no more than so much, and so is what it is given.
        let description = servers.tools()[1]["function"]["description"]
            .as_str()
            .unwrap();
        assert!(description.chars().count() <= DESCRIPTION && description.ends_with('…'));
        assert!(description.chars().count() > DESCRIPTION - 5);
        assert!(
            servers.tools()[0]["function"]["parameters"]["properties"]["title"]
                .get("description")
                .is_some()
        );
        assert!(
            servers
                .told()
                .unwrap()
                .contains("`mcp__tracker__...` from tracker")
        );
    }

    #[tokio::test]
    async fn many_tools_are_looked_up_and_nothing_is_said_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = at_address(many());
        let (mut servers, problems) =
            Servers::connect(&http(), &[tracker], dir.path(), 60_000).await;
        assert!(problems.is_empty(), "{problems:?}");
        assert!(servers.looked_up() && !servers.is_empty());
        assert_eq!(names(&servers), [FIND]);
        assert_eq!(servers.named(), ["tracker"]);
        assert!(
            servers
                .told()
                .unwrap()
                .contains("tracker (40 tools, such as create_issue, list_issues, close_issue,")
        );

        // With room to spare, all of them, up front.
        servers.fit(10_000_000);
        assert!(!servers.looked_up());
        assert_eq!(servers.tools().len(), 40);
        // And with little again, none.
        servers.fit(6_000);
        assert_eq!(names(&servers), [FIND]);
    }

    #[tokio::test]
    async fn a_look_up_shows_how_to_call_what_answers_and_offers_it_from_then_on() {
        let dir = tempfile::tempdir().unwrap();
        let (mut servers, _) =
            Servers::connect(&http(), &[at_address(many())], dir.path(), 60_000).await;
        let told = servers.look_up("an issue");
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(
            lines,
            [
                "mcp__tracker__create_issue(repo: string, title: string, body?: string, \
                 labels?: string[]) - Create an issue in a repository.",
                "mcp__tracker__list_issues(title?: string) - List the issues.",
                "mcp__tracker__close_issue(title?: string) - Close one.",
                // Only its description says so.
                "mcp__tracker__add_comment(title?: string) - Comment on an issue or a pull \
                 request.",
                "You can call the tools above from now on.",
            ]
        );
        // They are offered in full, after the tool they were found with.
        assert_eq!(
            names(&servers),
            [
                FIND,
                "mcp__tracker__create_issue",
                "mcp__tracker__list_issues",
                "mcp__tracker__close_issue",
                "mcp__tracker__add_comment",
            ]
        );
        assert_eq!(
            servers.tools()[1]["function"]["parameters"]["required"],
            json!(["repo", "title"])
        );
        assert!(size(&servers.tools()[1..]) <= 60_000 / 6);

        // More than so many that answer: the rest by name only.
        let told = servers.look_up("thing");
        assert_eq!(told.lines().count(), 8 + 2, "{told}");
        assert!(
            told.contains(
                "\nAlso: mcp__tracker__tool_8, mcp__tracker__tool_9, mcp__tracker__tool_10, "
            ) && told.contains(" and 8 more\n"),
            "{told}"
        );
        // One of those asked for by its name is shown alone.
        let told = servers.look_up("mcp__tracker__tool_30");
        assert!(told.starts_with("mcp__tracker__tool_30(title?: string) - Does a thing.\n"));
        assert_eq!(told.lines().count(), 2, "{told}");
    }

    #[tokio::test]
    async fn tools_looked_up_beyond_their_room_go_the_longest_unused_first() {
        let dir = tempfile::tempdir().unwrap();
        let (mut servers, _) =
            Servers::connect(&http(), &[at_address(many())], dir.path(), 6_000).await;
        let loaded = |servers: &Servers| -> Vec<String> { names(servers)[1..].to_vec() };
        for n in 0..6 {
            servers.look_up(&format!("tracker__tool_{n}"));
        }
        // Shortened, and as many of the last as fit in a sixth of the room.
        let kept = loaded(&servers);
        assert!(kept.len() > 1 && kept.len() < 6, "{kept:?}");
        assert!(size(&servers.tools()[1..]) <= 1_000);
        assert!(
            servers.tools()[1]["function"]["parameters"]["properties"]["title"]
                .get("description")
                .is_none()
        );
        assert!(kept.contains(&"mcp__tracker__tool_5".to_owned()));
        assert!(!kept.contains(&"mcp__tracker__tool_0".to_owned()));

        // One called is used last, so another goes in its place.
        let first = kept[0].clone();
        let called = servers.find("mcp__tracker__tool_0", false).unwrap();
        servers.call(called.at, json!({}), None).await;
        let now = loaded(&servers);
        assert!(now.contains(&"mcp__tracker__tool_0".to_owned()));
        assert!(!now.contains(&first), "{now:?}");

        // However little the room, the one used last stays.
        servers.fit(600);
        assert_eq!(loaded(&servers), ["mcp__tracker__tool_0"]);
    }

    #[tokio::test]
    async fn a_servers_name_lists_its_tools_and_nothing_at_all_names_every_one() {
        let dir = tempfile::tempdir().unwrap();
        let notes = stub::server(dir.path(), "notes", false);
        let (mut servers, _) =
            Servers::connect(&http(), &[at_address(many()), notes], dir.path(), 6_000).await;
        assert!(servers.looked_up());
        assert_eq!(servers.named(), ["tracker", "notes"]);
        assert!(
            servers.told().unwrap().starts_with(
                "The person set up tool servers: tracker (40 tools, such as create_issue, \
                 list_issues, close_issue, add_comment, tool_0); notes (5 tools, such as \
                 search, add_note, fail, picture, shape)."
            ),
            "{}",
            servers.told().unwrap()
        );

        // A server whose tools all fit is shown with them offered at once.
        let told = servers.look_up("Notes");
        assert!(
            told.starts_with(
                "mcp__notes__search(text: string) - Search the notes.\n\
                 mcp__notes__add_note(text?: string) - Add a note.\n\
                 mcp__notes__fail() - Always fails.\n\
                 mcp__notes__picture()\n\
                 mcp__notes__shape()\n"
            ),
            "{told}"
        );
        assert_eq!(names(&servers).len(), 1 + 5);

        // One whose tools do not, by name and a little of what each does, and none offered,
        // with or without the words that say nothing.
        let before = names(&servers);
        for query in ["tracker", "the tracker tool server", "tracker zebra"] {
            let told = servers.look_up(query);
            let lines: Vec<&str> = told.lines().collect();
            assert_eq!(lines[0], "The tools of tracker:", "{query}: {told}");
            assert_eq!(
                lines[1],
                "- create_issue - Create an issue in a repository."
            );
            assert_eq!(lines[5], "- tool_0 - Does a thing.");
            assert_eq!(lines.len(), 1 + 30 + 2, "{told}");
            assert_eq!(lines[31], "and 10 more");
            assert_eq!(
                lines[32],
                "Call `find_tools` with the name of the one you want, to see how to call it."
            );
            assert_eq!(names(&servers), before, "nothing more is offered");
        }
        // With more words, the server's name only narrows what they are looked for among.
        let told = servers.look_up("tracker close");
        assert!(told.starts_with("mcp__tracker__close_issue(title?: string) - Close one.\n"));
        // The one whose description says it as well, after it, and nothing else.
        assert!(told.contains("\nmcp__tracker__create_issue("), "{told}");
        assert_eq!(told.lines().count(), 3, "{told}");
        // And a word only in a server's name finds none of its tools.
        let told = servers.look_up("add something to the tracker");
        assert!(!told.contains("mcp__tracker__tool_"), "{told}");

        let all = servers.look_up("");
        assert!(
            all.starts_with(
                "The tools of the person's tool servers, by name:\n\
                 - tracker: create_issue, list_issues, close_issue, add_comment, tool_0,"
            ),
            "{all}"
        );
        assert!(
            all.contains(
                ", tool_25 and 10 more\n- notes: search, add_note, fail, picture, shape\n"
            ),
            "{all}"
        );
        assert!(!all.contains("string"), "no schemas: {all}");
        assert!(
            servers
                .look_up("tools")
                .starts_with("The tools of the person's")
        );
        let before = names(&servers);
        let none = servers.look_up("zebra");
        assert!(none.starts_with("No tool answers to `zebra`."), "{none}");
        assert!(none.ends_with("with words from a name to see how to call that tool."));
        assert_eq!(names(&servers), before, "nothing more is offered");
    }

    #[tokio::test]
    async fn a_look_up_in_little_room_says_only_the_tools_it_offers_can_be_called() {
        let dir = tempfile::tempdir().unwrap();
        let (mut servers, _) =
            Servers::connect(&http(), &[at_address(many())], dir.path(), 7_000).await;
        let told = servers.look_up("thing");
        let with_signatures: Vec<&str> = told
            .lines()
            .filter(|line| line.starts_with("mcp__"))
            .map(|line| &line[..line.find('(').unwrap()])
            .collect();
        assert!(
            with_signatures.len() > 1 && with_signatures.len() < MOST_SHOWN,
            "{told}"
        );
        assert_eq!(names(&servers)[1..], with_signatures);
        assert!(size(&servers.tools()[1..]) <= 7_000 / 6);
        let also = told
            .lines()
            .find(|line| line.starts_with("Also: "))
            .unwrap();
        assert!(also.starts_with(&format!(
            "Also: mcp__tracker__tool_{},",
            with_signatures.len()
        )));
        assert!(told.ends_with("look it up first by its name."));

        // The next look-up makes room for what it shows, and what it shows is offered.
        let told = servers.look_up("an issue");
        for line in told.lines().filter(|line| line.starts_with("mcp__")) {
            let name = &line[..line.find('(').unwrap()];
            assert!(names(&servers).contains(&name.to_owned()), "{name}");
        }
    }

    #[tokio::test]
    async fn a_tool_that_was_not_looked_up_is_still_called_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let (mut servers, _) =
            Servers::connect(&http(), &[at_address(many())], dir.path(), 6_000).await;
        assert_eq!(names(&servers), [FIND]);
        let found = servers.find("tracker.close_issue", true).unwrap();
        assert_eq!(found.name, "mcp__tracker__close_issue");
        let (said, failed) = servers.call(found.at, json!({ "title": "x" }), None).await;
        assert_eq!(
            (said.as_str(), failed),
            (r#"called close_issue with {"title":"x"}"#, false)
        );
        assert_eq!(names(&servers), [FIND, "mcp__tracker__close_issue"]);
    }

    #[tokio::test]
    async fn servers_are_tried_and_reported_by_the_names_of_their_tools() {
        let dir = tempfile::tempdir().unwrap();
        let missing = ToolServer {
            name: "missing".into(),
            transport: Transport::Command {
                program: "no-such-program-for-arbor".into(),
                args: Vec::new(),
                env: Vec::new(),
            },
            trusted: false,
            call_timeout_secs: 20,
        };
        let reports = check(
            &http(),
            &[stub::server(dir.path(), "notes", false), missing],
            dir.path(),
        )
        .await;
        assert_eq!(
            reports,
            [
                ServerReport {
                    name: "notes".into(),
                    tools: ["search", "add_note", "fail", "picture", "shape"]
                        .map(str::to_owned)
                        .to_vec(),
                    problem: None,
                },
                ServerReport {
                    name: "missing".into(),
                    tools: Vec::new(),
                    problem: Some(
                        "It could not be reached: `no-such-program-for-arbor` could not be \
                         started: there is no such program."
                            .into()
                    ),
                },
            ]
        );
    }

    #[test]
    fn a_model_is_told_where_the_tools_of_servers_come_from() {
        assert_eq!(told_of(&[]), None);
        assert_eq!(
            told_of(&["linear"]).unwrap(),
            "Tools whose names begin with `mcp__` come from tool servers the person set up: \
             `mcp__linear__...` from linear. Call them like any other tool."
        );
        assert!(
            told_of(&["linear", "notes", "db"])
                .unwrap()
                .contains("`mcp__linear__...` from linear, `mcp__notes__...` from notes and `mcp__db__...` from db.")
        );

        // When there are too many to offer, how many each server has, a few by name, and how
        // to find them.
        let long = "a_tool_whose_name_is_long_enough_to_fill_the_hint";
        let mut github = vec![
            "create_issue",
            "list_issues",
            "close_issue",
            "get_me",
            "fork",
        ];
        github.extend(["merge", "search_code"]);
        assert_eq!(
            told_to_look_up(&[
                ("github", github),
                ("db", vec!["query"]),
                ("wide", vec!["one", long, long]),
            ])
            .unwrap(),
            "The person set up tool servers: github (7 tools, such as create_issue, \
             list_issues, close_issue, get_me, fork); db (1 tool: query); wide (3 tools, such \
             as one, a_tool_whose_name_is_long_enough_to_fill_the_hint). Their tools are not \
             listed here, to save room. When one could help, call `find_tools` with a few words \
             on what you need. The tools it finds can then be called like any other, by names \
             that begin `mcp__`."
        );
        assert_eq!(told_to_look_up(&[]), None);
    }
}
