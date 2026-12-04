//! The tool servers the person set up, as a local model reaches them.
//!
//! A CLI is handed the person's tool servers and reaches them itself. A local model comes with
//! no CLI, so this is its client of the Model Context Protocol: it starts a server that runs as
//! a program, or reaches one at a web address, asks what tools it has, offers them to the
//! model under names of their own, and calls them when the model asks.
//!
//! A small model has little room, and a server can offer a great many tools. What they are
//! offered as is kept to a part of that room: their descriptions are shortened first, and if
//! that is not enough some tools are left out, and the person is told which server's.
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
        if let Some(why) = &self.gone {
            return (
                format!(
                    "The tool server `{}` has stopped, so `{tool}` could not be called: {why}.",
                    self.name
                ),
                true,
            );
        }
        let params = json!({ "name": tool, "arguments": arguments });
        match self.rpc("tools/call", params, self.within).await {
            Ok(result) => (said(&result), result["isError"] == true),
            Err(why) if self.gone.is_some() => (
                format!(
                    "The tool server `{}` has stopped, so `{tool}` could not be called: {why}.",
                    self.name
                ),
                true,
            ),
            Err(why) => (format!("Calling `{tool}` failed: {why}."), true),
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

/// What a tool gave back, as the model is told it.
fn said(result: &Value) -> String {
    let parts: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part["type"].as_str() {
            Some("text") => part["text"].as_str().unwrap_or_default().to_owned(),
            Some("image") => "[an image, left out]".to_owned(),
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
fn cut(text: &str, most: usize) -> String {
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
    /// What the model is offered: the first so many of `tools`, as tool definitions.
    offered: Vec<Value>,
    /// How many tools of each server were left out for room when it was last fitted.
    left_out: Vec<usize>,
}

impl Servers {
    /// Reach every one of `servers` at once, from `cwd`, and fit their tools into a model with
    /// `room` characters of room. Also returns, a sentence each, what the person is to be
    /// told: the servers that could not be reached, and any whose tools were left out.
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
            set.left_out.push(0);
        }
        problems.extend(set.fit(room));
        (set, problems)
    }

    /// Whether there are no tools from any server.
    pub fn is_empty(&self) -> bool {
        self.offered.is_empty()
    }

    /// Offer the model as many of the tools as fit in a third of its `room`, in characters:
    /// all of them if they can be, with shorter descriptions if that is what it takes, and
    /// otherwise the first so many. Returns a sentence for each server more of whose tools are
    /// left out than were before.
    pub fn fit(&mut self, room: usize) -> Vec<String> {
        let share = room / 3;
        let size = |offered: &[Value]| -> usize {
            offered.iter().map(|tool| tool.to_string().len()).sum()
        };
        let mut offered: Vec<Value> = self
            .tools
            .iter()
            .map(|tool| tool.definition(false))
            .collect();
        if size(&offered) > share {
            offered = self
                .tools
                .iter()
                .map(|tool| tool.definition(true))
                .collect();
            let mut total = size(&offered);
            while total > share {
                let Some(last) = offered.pop() else {
                    break;
                };
                total -= last.to_string().len();
            }
        }
        let mut problems = Vec::new();
        for (at, connection) in self.connections.iter().enumerate() {
            let of = self.tools.iter().filter(|tool| tool.server == at).count();
            let kept = self.tools[..offered.len()]
                .iter()
                .filter(|tool| tool.server == at)
                .count();
            let out = of - kept;
            if out > self.left_out[at] {
                problems.push(if kept == 0 {
                    format!(
                        "`{}` offers more tools than the local model has room for: all {of} of \
                         them were left out.",
                        connection.name
                    )
                } else {
                    format!(
                        "`{}` offers more tools than the local model has room for: {out} of its \
                         {of} were left out.",
                        connection.name
                    )
                });
            }
            self.left_out[at] = out;
        }
        self.offered = offered;
        problems
    }

    /// The tools the model is offered, as chat-completions tool definitions.
    pub fn tools(&self) -> &[Value] {
        &self.offered
    }

    /// The names of the servers whose tools the model is offered, in order.
    pub fn named(&self) -> Vec<&str> {
        self.connections
            .iter()
            .enumerate()
            .filter(|(at, _)| {
                self.tools[..self.offered.len()]
                    .iter()
                    .any(|tool| tool.server == *at)
            })
            .map(|(_, connection)| connection.name.as_str())
            .collect()
    }

    /// The tool the model means by `name`: the one offered under it, or, when `forgiving`, the
    /// only one it could mean if it got the name a little wrong, as a small model can.
    pub fn find(&self, name: &str, forgiving: bool) -> Option<Found> {
        let offered = &self.tools[..self.offered.len()];
        let name = name.trim();
        let at = match offered.iter().position(|tool| tool.name == name) {
            Some(at) => at,
            None if forgiving => {
                let meant: Vec<usize> = offered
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
        let tool = &offered[at];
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
    /// and whether that is a failure.
    pub async fn call(&mut self, at: usize, arguments: Value) -> (String, bool) {
        let Some(tool) = self.tools.get(at) else {
            return ("There is no such tool.".to_owned(), true);
        };
        let called = tool.tool.clone();
        self.connections[tool.server].call(&called, arguments).await
    }
}

/// Reach each of `servers` at once, each with what came of it, in the order given.
async fn open_all(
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

/// A tool server for tests: a little program, run with `sh`, that offers a few tools.
#[cfg(test)]
pub(crate) mod stub {
    use std::path::{Path, PathBuf};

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
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;

    use super::*;

    /// A tool server at a web address that offers `tools`, each of which says it was called.
    /// It wants a key, names the connection, and lists its tools as a stream of events.
    fn at_address(tools: Vec<Value>) -> ToolServer {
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
                let result = json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": PROTOCOL, "capabilities": { "tools": {} } } });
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

    fn tool(name: &str, description: &str) -> Value {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": { "title": { "type": "string", "description": "The title of the issue, in a few words." } } },
        })
    }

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
        let (said, failed) = servers.call(search.at, json!({ "text": "cats" })).await;
        assert!(!failed);
        assert_eq!(
            said,
            "found: cats\nping answered, roots refused, word hello"
        );
        let add = servers.find("mcp__notes__add_note", false).unwrap();
        assert_eq!(
            servers.call(add.at, json!({ "text": "milk" })).await,
            ("added: milk".to_owned(), false)
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(),
            "milk\n"
        );
        let fail = servers.find("mcp__notes__fail", false).unwrap();
        assert_eq!(
            servers.call(fail.at, json!({})).await,
            ("no such note".to_owned(), true)
        );
        let picture = servers.find("mcp__notes__picture", false).unwrap();
        assert_eq!(
            servers.call(picture.at, json!({})).await.0,
            "[an image, left out]\na cat"
        );
        let shape = servers.find("mcp__notes__shape", false).unwrap();
        assert_eq!(servers.call(shape.at, json!({})).await.0, r#"{"sides":3}"#);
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
        let (said, failed) = servers.call(found.at, json!({ "title": "Fix it" })).await;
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
        assert!(!servers.call(search.at, json!({ "text": "x" })).await.1);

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

    #[tokio::test]
    async fn tools_that_do_not_fit_a_small_model_are_shortened_then_left_out_and_said() {
        let dir = tempfile::tempdir().unwrap();
        let many: Vec<Value> = (0..40)
            .map(|n| tool(&format!("tool_{n}"), &"Does a thing. ".repeat(100)))
            .collect();
        let tracker = at_address(many);

        // With room to spare, all of them, each described in no more than so much.
        let (servers, problems) = Servers::connect(
            &http(),
            std::slice::from_ref(&tracker),
            dir.path(),
            1_000_000,
        )
        .await;
        assert!(problems.is_empty());
        assert_eq!(servers.tools().len(), 40);
        let description = servers.tools()[0]["function"]["description"]
            .as_str()
            .unwrap();
        assert!(description.chars().count() <= DESCRIPTION && description.ends_with('…'));
        assert!(description.chars().count() > DESCRIPTION - 5);
        assert!(
            servers.tools()[0]["function"]["parameters"]["properties"]["title"]
                .get("description")
                .is_some()
        );

        // With less, shorter descriptions and none for what the tools are given.
        let (servers, problems) = Servers::connect(
            &http(),
            std::slice::from_ref(&tracker),
            dir.path(),
            3 * 20_000,
        )
        .await;
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(servers.tools().len(), 40);
        let first = &servers.tools()[0]["function"];
        let shortened = first["description"].as_str().unwrap().chars().count();
        assert!(shortened <= SHORT_DESCRIPTION && shortened > SHORT_DESCRIPTION - 5);
        assert!(
            first["parameters"]["properties"]["title"]
                .get("description")
                .is_none()
        );

        // With less still, the last of them are left out, and that is said.
        let (mut servers, problems) =
            Servers::connect(&http(), &[tracker], dir.path(), 3 * 5_000).await;
        let kept = servers.tools().len();
        assert!(kept > 0 && kept < 40, "{kept}");
        let size: usize = servers
            .tools()
            .iter()
            .map(|tool| tool.to_string().len())
            .sum();
        assert!(size <= 5_000, "{size}");
        assert_eq!(
            problems,
            [format!(
                "`tracker` offers more tools than the local model has room for: {} of its 40 \
                 were left out.",
                40 - kept
            )]
        );
        assert!(servers.find("mcp__tracker__tool_39", true).is_none());

        // Fitted again with the same room, nothing more is said; with none, all go.
        assert!(servers.fit(3 * 5_000).is_empty());
        assert_eq!(
            servers.fit(0),
            [
                "`tracker` offers more tools than the local model has room for: all 40 of them \
              were left out."
            ]
        );
        assert!(servers.is_empty() && servers.named().is_empty());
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
    }
}
