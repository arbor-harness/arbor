//! The way agents of a CLI that hands its model every tool at once reach the person's tool
//! servers: with the tools looked up when they are needed.
//!
//! Some CLIs hand a model every tool of every server at once. One of them stops at about a
//! hundred and leaves the rest out, whichever they are, so a server with three hundred tools
//! costs an agent the application's own: the ones it keeps its notes with. Another takes them
//! all, and pays for every one of them in each turn.
//!
//! So an agent of such a CLI is not given the person's servers themselves. It is given an
//! address on this machine for each, and the servers are reached from here. There each is
//! folded: it offers a tool to look its tools up with and one to call them by name, and
//! nothing else, so the model loads what it needs when it needs it. A server with no more
//! tools than that is passed on whole: its tools listed as it lists them, and calls and
//! answers passed on untouched. Whoever takes the servers says how many tools there is room
//! for, and with room for them all none is folded; the application gives its agents none.
//!
//! Like the application's own tools, this listens on the loopback address only, every request
//! must carry the token the application handed to that agent, and requests from web pages are
//! refused outright.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::{OnceCell, watch};
use tokio::task::JoinHandle;

use crate::agent::{ToolServer, Transport};
use crate::local::served::{self, Connection};

/// Protocol revisions this has been checked against, newest first.
const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The tools a folded server offers in place of its own.
const FIND: &str = "find_tools";
const CALL: &str = "call_tool";
const READ: &str = "call_read_only_tool";
/// How many tools a folded server counts for, at most.
const FOLDED: usize = 3;
/// How many tools a look-up shows in full, and how many more it names.
const MOST_SHOWN: usize = 5;
const MOST_ALSO: usize = 30;
/// How many tools are named when nothing answers, and in the description of the look-up.
const MOST_NAMED: usize = 400;
const HINTED: usize = 12;
/// How much of a tool's description a look-up shows, unless the tool was asked for by name.
const DESCRIBED: usize = 700;

pub struct Folds {
    http: Client,
    /// Where it listens: `http://127.0.0.1:port`.
    base: String,
    /// The servers of each agent, by the token that agent was handed.
    sets: Mutex<HashMap<String, Arc<Set>>>,
}

/// The servers of one agent.
struct Set {
    /// Where the ones that are programs are started.
    cwd: PathBuf,
    servers: Vec<ToolServer>,
    /// How many tools the agent's CLI takes from all of them together.
    room: usize,
    /// The servers once reached, which they are when the CLI first asks what one of them has.
    reached: OnceCell<Vec<Reached>>,
    /// Which of them the CLI has asked for its tools.
    asked: watch::Sender<Vec<bool>>,
}

/// One server, reached or not.
struct Reached {
    name: String,
    /// The way to it, used by one call at a time, or why there is none.
    link: Result<tokio::sync::Mutex<Connection>, String>,
    /// Its tools, as it lists them.
    tools: Vec<Value>,
    /// Whether its tools are looked up, and not listed.
    folded: bool,
}

impl Folds {
    /// Start listening on a free loopback port. Must be called within a Tokio runtime.
    pub fn serve(http: Client) -> std::io::Result<(Arc<Self>, JoinHandle<()>)> {
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let base = format!("http://{}", listener.local_addr()?);
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let folds = Arc::new(Self {
            http,
            base,
            sets: Mutex::default(),
        });
        // GET would open a stream for messages nobody asked for, which are never sent.
        let router = Router::new()
            .route("/{server}/mcp", post(handle))
            .with_state(folds.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok((folds, task))
    }

    /// Take `servers` for an agent that presents `token`, whose CLI has room for `room` of
    /// their tools and starts its programs in `cwd`. Returns the servers as that agent's CLI
    /// is to be given them: each under its own name, at an address here. None of them is
    /// reached until the CLI asks what it has.
    pub fn take(
        &self,
        token: &str,
        servers: Vec<ToolServer>,
        cwd: PathBuf,
        room: usize,
    ) -> Vec<ToolServer> {
        let given = servers
            .iter()
            .enumerate()
            .map(|(at, server)| ToolServer {
                name: server.name.clone(),
                transport: Transport::Http {
                    url: format!("{}/{at}/mcp", self.base),
                    headers: vec![("Authorization".to_owned(), format!("Bearer {token}"))],
                },
                trusted: server.trusted,
                call_timeout_secs: server.call_timeout_secs,
            })
            .collect();
        let set = Arc::new(Set {
            cwd,
            asked: watch::Sender::new(vec![false; servers.len()]),
            servers,
            room,
            reached: OnceCell::new(),
        });
        self.sets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(token.to_owned(), set);
        given
    }

    /// Let go of the servers of the agent that presented `token`: the programs among them
    /// stop once the calls under way have their answers.
    pub(crate) fn forget(&self, token: &str) {
        self.sets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(token);
    }

    /// Done once the CLI of the agent that presents `token` has asked each of its servers for
    /// its tools, or those servers are let go of.
    pub(crate) fn all_asked(&self, token: &str) -> impl Future<Output = ()> + Send + 'static {
        let asked = self.set(token).map(|set| set.asked.subscribe());
        async move {
            if let Some(mut asked) = asked {
                let _ = asked
                    .wait_for(|asked| asked.iter().all(|asked| *asked))
                    .await;
            }
        }
    }

    /// What came of each server of the agent that presents `token`, in the order given: the
    /// names of its tools as it lists them, or why it could not be reached. `None` for one
    /// the agent's CLI never asked for its tools.
    pub(crate) async fn found(&self, token: &str) -> Vec<Option<Result<Vec<String>, String>>> {
        let Some(set) = self.set(token) else {
            return Vec::new();
        };
        let asked = set.asked.borrow().clone();
        if !asked.contains(&true) {
            return vec![None; asked.len()];
        }
        let reached = set.reached(&self.http).await;
        asked
            .into_iter()
            .zip(reached)
            .map(|(asked, reached)| {
                asked.then(|| match &reached.link {
                    Ok(_) => Ok(reached
                        .tools
                        .iter()
                        .map(|tool| name_of(tool).to_owned())
                        .collect()),
                    Err(why) => Err(why.clone()),
                })
            })
            .collect()
    }

    fn set(&self, token: &str) -> Option<Arc<Set>> {
        self.sets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(token)
            .cloned()
    }
}

impl Set {
    /// Every server, reached if it could be, and folded if it has to be for all to fit.
    async fn reached(&self, http: &Client) -> &[Reached] {
        self.reached
            .get_or_init(|| async {
                let opened = served::open_all(http, &self.servers, &self.cwd).await;
                let counts: Vec<usize> = opened
                    .iter()
                    .map(|(_, opened)| opened.as_ref().map_or(0, |(_, tools)| tools.len()))
                    .collect();
                let folded = folded(&counts, self.room);
                opened
                    .into_iter()
                    .zip(folded)
                    .map(|((server, opened), folded)| match opened {
                        Ok((connection, tools)) => Reached {
                            name: server.name,
                            link: Ok(tokio::sync::Mutex::new(connection)),
                            tools,
                            folded,
                        },
                        Err(why) => Reached {
                            name: server.name,
                            link: Err(why),
                            tools: Vec::new(),
                            folded: false,
                        },
                    })
                    .collect()
            })
            .await
    }
}

/// Which of the servers, having `counts` tools each, are folded for all of them to fit in
/// `room`: the largest first, and as few as will do. One with no more tools than a folded
/// server offers is never folded, as nothing would come of it.
fn folded(counts: &[usize], room: usize) -> Vec<bool> {
    let mut folded = vec![false; counts.len()];
    let mut total: usize = counts.iter().sum();
    while total > room {
        let largest = (0..counts.len())
            .filter(|at| !folded[*at] && counts[*at] > FOLDED)
            .max_by_key(|at| (counts[*at], std::cmp::Reverse(*at)));
        let Some(at) = largest else {
            break;
        };
        folded[at] = true;
        total -= counts[at] - FOLDED;
    }
    folded
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    axum::Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}

/// What a tool gave back, when that is only words.
fn words_back(text: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": is_error })
}

async fn handle(
    State(folds): State<Arc<Folds>>,
    Path(server): Path<usize>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // Browsers name the page a request comes from; an agent's CLI never does.
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let set = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(|token| folds.set(token));
    let Some(set) = set else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(named) = set.servers.get(server).map(|server| server.name.clone()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(Value::Null, -32700, "Parse error");
    };
    // No id means a notification: nothing to answer.
    let Some(id) = request.get("id").filter(|id| !id.is_null()).cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = &request["params"];
    let method = request["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => {
            // Speak the client's revision when it is one of ours, else offer our newest.
            let wanted = params["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOL_VERSIONS
                .iter()
                .find(|known| **known == wanted)
                .unwrap_or(&PROTOCOL_VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": named, "version": env!("CARGO_PKG_VERSION") },
            })
        }
        "ping" => json!({}),
        "tools/list" | "tools/call" => {
            if method == "tools/list" {
                set.asked.send_modify(|asked| asked[server] = true);
            }
            let reached = &set.reached(&folds.http).await[server];
            let link = match &reached.link {
                Ok(link) => link,
                // In the CLI's list of servers this is why the server did not start.
                Err(why) => {
                    let why = format!("The tool server `{named}` could not be reached: {why}.");
                    return rpc_error(id, -32000, &why);
                }
            };
            let tool = params["name"].as_str().unwrap_or_default();
            match (method, reached.folded) {
                ("tools/list", false) => json!({ "tools": reached.tools }),
                ("tools/list", true) => json!({ "tools": reached.offered() }),
                (_, false) => {
                    let mut connection = link.lock().await;
                    connection
                        .call_whole(tool, params["arguments"].clone())
                        .await
                }
                (_, true) => reached.answer(link, tool, &params["arguments"]).await,
            }
        }
        _ => return rpc_error(id, -32601, "Method not found"),
    };
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn name_of(tool: &Value) -> &str {
    tool["name"].as_str().unwrap_or_default()
}

fn only_reads(tool: &Value) -> bool {
    tool["annotations"]["readOnlyHint"] == true
}

impl Reached {
    /// Whether any of its tools says it only reads, which is what [`READ`] is offered for.
    fn has_readers(&self) -> bool {
        self.tools.iter().any(only_reads)
    }

    /// The tools a folded server offers in place of its own.
    fn offered(&self) -> Vec<Value> {
        let names: Vec<&str> = self.tools.iter().map(name_of).collect();
        let (name, count) = (&self.name, self.tools.len());
        let called = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": format!("The tool's name, as `{FIND}` gave it.") },
                "arguments": { "type": "object", "description": "What the tool is called with, as its own schema says." },
            },
            "required": ["name"],
        });
        let mut offered = vec![
            json!({
                "name": FIND,
                "description": format!(
                    "Look up tools of `{name}`. It has {count} tools, too many to hand you at \
                     once, so none of them is among your tools: you find the ones you need \
                     here, and call them with `{CALL}`. Give a few words for what you want to \
                     do, or a tool's exact name. You get the best matches with what each does \
                     and the arguments it takes. Among its tools: {}.",
                    served::some_of(&names, HINTED)
                ),
                "inputSchema": {
                    "type": "object",
                    "properties": { "query": {
                        "type": "string",
                        "description": "A few words for what you want to do, or a tool's name. Empty lists every tool's name.",
                    } },
                    "required": ["query"],
                },
                "annotations": { "readOnlyHint": true },
            }),
            json!({
                "name": CALL,
                "description": format!(
                    "Call one of the tools of `{name}` by its name, with the arguments its \
                     schema asks for. Look the tool up with `{FIND}` first: that says what it \
                     takes."
                ),
                "inputSchema": called,
            }),
        ];
        if self.has_readers() {
            offered.push(json!({
                "name": READ,
                "description": format!(
                    "Call one of the tools of `{name}` that only reads and changes nothing, \
                     by its name. `{FIND}` says which those are. Any other tool is refused \
                     here: call it with `{CALL}`."
                ),
                "inputSchema": called,
                "annotations": { "readOnlyHint": true },
            }));
        }
        offered
    }

    /// The tool meant by `name`, however the model put it: as it is, in other letters, or
    /// with the server's name before it as a CLI would have had it.
    fn meant(&self, name: &str) -> Option<&Value> {
        let name = name.trim();
        let last = name.rsplit("__").next().unwrap_or(name);
        let after = |prefix: String| name.strip_prefix(&prefix).map(str::to_owned);
        let tried = [
            Some(name.to_owned()),
            Some(last.to_owned()),
            after(format!("mcp_{}_", self.name)),
            after(format!("{}_", self.name)),
            after(format!("{}.", self.name)),
        ];
        let tried: Vec<String> = tried.into_iter().flatten().collect();
        tried
            .iter()
            .find_map(|tried| self.tools.iter().find(|tool| name_of(tool) == tried))
            .or_else(|| {
                tried.iter().find_map(|tried| {
                    self.tools
                        .iter()
                        .find(|tool| name_of(tool).eq_ignore_ascii_case(tried))
                })
            })
    }

    /// The tools that answer to `query`, the best first.
    fn ranked(&self, query: &str) -> Vec<&Value> {
        let asked: Vec<String> = served::words(query)
            .into_iter()
            .filter(|word| !served::NOISE.contains(&word.as_str()))
            .collect();
        // A word of a tool's own name scores 3, and of its description 1.
        let mut scored: Vec<(usize, usize)> = self
            .tools
            .iter()
            .enumerate()
            .map(|(at, tool)| {
                let name = served::words(name_of(tool));
                let description = tool["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                let score = asked
                    .iter()
                    .map(|asked| {
                        if name.iter().any(|word| served::alike(asked, word)) {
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
        // Of those as good, the first the server lists.
        scored.sort_by_key(|(at, score)| (std::cmp::Reverse(*score), *at));
        scored.iter().map(|(at, _)| &self.tools[*at]).collect()
    }

    /// One tool as a look-up shows it: what it does, how it is called, and what it takes.
    fn shown(&self, tool: &Value, whole: bool) -> String {
        let description = tool["description"].as_str().unwrap_or_default().trim();
        let description = match whole {
            true => description.to_owned(),
            false => served::cut(description, DESCRIBED),
        };
        let with = match only_reads(tool) {
            true => format!("It only reads: call it with `{READ}` or `{CALL}`."),
            false => format!("Call it with `{CALL}`."),
        };
        let schema = match &tool["inputSchema"] {
            Value::Null => "{}".to_owned(),
            schema => schema.to_string(),
        };
        format!(
            "## {}\n{description}\n{with}\nIts arguments, as a JSON Schema: {schema}",
            name_of(tool)
        )
    }

    /// What a look-up for `query` says.
    fn found(&self, query: &str) -> String {
        if let Some(tool) = self.meant(query).filter(|_| !query.trim().is_empty()) {
            return self.shown(tool, true);
        }
        let ranked = self.ranked(query);
        if ranked.is_empty() {
            let names: Vec<&str> = self.tools.iter().map(name_of).collect();
            let all = served::some_of(&names, MOST_NAMED);
            return match query.trim() {
                "" => format!("The tools of `{}`: {all}.", self.name),
                query => format!(
                    "Nothing of `{}` answers to \"{query}\". Look again in other words, or for \
                     one of its tools by name: {all}.",
                    self.name
                ),
            };
        }
        let mut said: Vec<String> = ranked
            .iter()
            .take(MOST_SHOWN)
            .map(|tool| self.shown(tool, false))
            .collect();
        if ranked.len() > MOST_SHOWN {
            let also: Vec<&str> = ranked[MOST_SHOWN..]
                .iter()
                .map(|tool| name_of(tool))
                .collect();
            said.push(format!(
                "Others that may answer, which `{FIND}` shows by name: {}.",
                served::some_of(&also, MOST_ALSO)
            ));
        }
        said.join("\n\n")
    }

    /// Answer a call to one of the tools a folded server offers.
    async fn answer(
        &self,
        link: &tokio::sync::Mutex<Connection>,
        tool: &str,
        arguments: &Value,
    ) -> Value {
        if tool == FIND {
            let query = match &arguments["query"] {
                Value::String(query) => query.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            return words_back(self.found(&query), false);
        }
        if tool != CALL && tool != READ {
            // Called as if it were among the agent's tools, which a model that was shown it
            // may well do.
            return match self.meant(tool) {
                Some(meant) => words_back(
                    format!(
                        "`{}` is not called directly. Call `{CALL}` with its name and arguments.",
                        name_of(meant)
                    ),
                    true,
                ),
                None => words_back(format!("There is no tool `{tool}` here."), true),
            };
        }
        let name = arguments["name"].as_str().unwrap_or_default();
        let Some(meant) = self.meant(name).filter(|_| !name.trim().is_empty()) else {
            let near: Vec<&str> = self.ranked(name).into_iter().map(name_of).collect();
            let near = match near.is_empty() {
                true => String::new(),
                false => format!(" Did you mean one of: {}?", served::some_of(&near, 8)),
            };
            return words_back(
                format!(
                    "`{}` has no tool called `{name}`. Look it up with `{FIND}`.{near}",
                    self.name
                ),
                true,
            );
        };
        if tool == READ && !only_reads(meant) {
            return words_back(
                format!(
                    "`{}` does not say it only reads, so it is not called here. Call it with \
                     `{CALL}`.",
                    name_of(meant)
                ),
                true,
            );
        }
        // Some models write the arguments out as text.
        let given = match &arguments["arguments"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!({})),
            Value::Null => json!({}),
            given => given.clone(),
        };
        let mut connection = link.lock().await;
        connection.call_whole(name_of(meant), given).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::served::stub::{at_address, tool};
    use crate::tools::tests::post;

    fn reading(name: &str, description: &str) -> Value {
        let mut tool = tool(name, description);
        tool["annotations"] = json!({ "readOnlyHint": true });
        tool
    }

    /// A server with `count` tools, the first of which only reads.
    fn with(count: usize) -> ToolServer {
        let mut tools = vec![reading("list_issues", "List the issues of a project.")];
        tools.extend(
            (1..count).map(|n| tool(&format!("create_thing_{n}"), "Create a thing, numbered.")),
        );
        at_address(tools)
    }

    /// Take `servers` with `room` and return how each is reached: its address and its token.
    fn taken(folds: &Folds, servers: Vec<ToolServer>, room: usize) -> Vec<(String, String)> {
        folds
            .take("agent-token", servers, std::env::temp_dir(), room)
            .into_iter()
            .map(|server| match server.transport {
                Transport::Http { url, headers } => (url, headers[0].1.clone()),
                Transport::Command { .. } => panic!("a folded server is at an address"),
            })
            .collect()
    }

    async fn ask(door: &(String, String), method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let (status, answer) = post(&door.0, &[("Authorization", &door.1)], &body).await;
        assert_eq!(status, 200);
        answer
    }

    async fn call(door: &(String, String), tool: &str, arguments: Value) -> (String, bool) {
        let params = json!({ "name": tool, "arguments": arguments });
        let result = ask(door, "tools/call", params).await["result"].clone();
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        (text, result["isError"] == true)
    }

    fn names(listed: &Value) -> Vec<&str> {
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(name_of)
            .collect()
    }

    #[test]
    fn the_largest_servers_are_folded_and_only_as_many_as_it_takes() {
        assert_eq!(folded(&[10, 20], 30), [false, false]);
        assert_eq!(folded(&[10, 300, 20], 70), [false, true, false]);
        // Folding the largest is not enough, so the next goes too.
        assert_eq!(folded(&[60, 300, 50], 70), [true, true, false]);
        // Of two as large, the first.
        assert_eq!(folded(&[40, 40], 50), [true, false]);
        // One that folding would not make smaller is left alone, room or no room.
        assert_eq!(folded(&[3, 2], 0), [false, false]);
        assert_eq!(folded(&[], 0), Vec::<bool>::new());
    }

    #[tokio::test]
    async fn what_a_cli_asked_for_and_what_came_of_it_is_kept() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let mut wrong = with(1);
        wrong.transport = Transport::Http {
            url: "http://127.0.0.1:1/mcp".to_owned(),
            headers: Vec::new(),
        };
        let doors = taken(&folds, vec![with(40), wrong, with(2)], 0);
        // Nothing asked: nothing is reached, and nothing known.
        assert_eq!(folds.found("agent-token").await, [None, None, None]);
        let all = tokio::spawn(folds.all_asked("agent-token"));

        ask(&doors[0], "initialize", json!({})).await;
        ask(&doors[0], "tools/list", json!({})).await;
        ask(&doors[1], "tools/list", json!({})).await;
        let found = folds.found("agent-token").await;
        // The tools the server itself lists, though the CLI is shown a folded few.
        assert_eq!(found[0].as_ref().unwrap().as_ref().unwrap().len(), 40);
        assert!(found[1].as_ref().unwrap().is_err(), "{found:?}");
        assert_eq!(found[2], None);
        assert!(!all.is_finished());

        ask(&doors[2], "tools/list", json!({})).await;
        all.await.unwrap();
        folds.forget("agent-token");
        assert!(folds.found("agent-token").await.is_empty());
    }

    #[tokio::test]
    async fn a_server_that_fits_is_passed_on_whole() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let doors = taken(&folds, vec![with(4)], 10);

        let hello = ask(
            &doors[0],
            "initialize",
            json!({ "protocolVersion": "2025-06-18" }),
        )
        .await;
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(hello["result"]["serverInfo"]["name"], "tracker");

        let listed = ask(&doors[0], "tools/list", json!({})).await;
        assert_eq!(
            names(&listed),
            [
                "list_issues",
                "create_thing_1",
                "create_thing_2",
                "create_thing_3"
            ]
        );
        // As the server lists them, with what it says of each.
        assert_eq!(
            listed["result"]["tools"][0]["annotations"]["readOnlyHint"],
            true
        );

        let (said, failed) = call(&doors[0], "create_thing_2", json!({ "title": "a" })).await;
        assert_eq!(said, r#"called create_thing_2 with {"title":"a"}"#);
        assert!(!failed);
        // What the server refuses is said as the failure of the call.
        let (said, failed) = call(&doors[0], "missing", json!({})).await;
        assert!(said.contains("No tool called missing") && failed, "{said}");
    }

    #[tokio::test]
    async fn a_server_with_too_many_tools_has_them_looked_up_and_called_by_name() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let doors = taken(&folds, vec![with(4), with(40)], 20);

        // The small one is whole, and the large one is three tools.
        assert_eq!(
            names(&ask(&doors[0], "tools/list", json!({})).await).len(),
            4
        );
        let listed = ask(&doors[1], "tools/list", json!({})).await;
        assert_eq!(names(&listed), [FIND, CALL, READ]);
        let find = listed["result"]["tools"][0]["description"]
            .as_str()
            .unwrap();
        assert!(
            find.contains("It has 40 tools") && find.contains("list_issues"),
            "{find}"
        );

        let (found, failed) =
            call(&doors[1], FIND, json!({ "query": "issues of a project" })).await;
        assert!(!failed);
        assert!(
            found.starts_with("## list_issues\nList the issues of a project."),
            "{found}"
        );
        assert!(
            found.contains("It only reads") && found.contains(r#""title""#),
            "{found}"
        );

        // More answer than are shown, and the rest are named.
        let (found, _) = call(&doors[1], FIND, json!({ "query": "create a thing" })).await;
        assert_eq!(found.matches("## create_thing_").count(), MOST_SHOWN);
        assert!(
            found.contains("create_thing_6, ") && found.contains("and 4 more"),
            "{found}"
        );

        // By its name, a tool is all that is shown.
        let (found, _) = call(
            &doors[1],
            FIND,
            json!({ "query": "mcp_tracker_create_thing_7" }),
        )
        .await;
        assert!(found.starts_with("## create_thing_7\n") && found.matches("## ").count() == 1);

        let (found, failed) = call(&doors[1], FIND, json!({ "query": "zebra" })).await;
        assert!(
            found.contains("Nothing of `tracker` answers") && !failed,
            "{found}"
        );
        assert!(found.contains("create_thing_39"), "{found}");

        let arguments = json!({ "name": "create_thing_9", "arguments": { "title": "a" } });
        let (said, failed) = call(&doors[1], CALL, arguments).await;
        assert_eq!(said, r#"called create_thing_9 with {"title":"a"}"#);
        assert!(!failed);
        // Arguments written out as text are read as what they say.
        let arguments = json!({ "name": "create_thing_9", "arguments": r#"{"title":"b"}"# });
        let (said, _) = call(&doors[1], CALL, arguments).await;
        assert_eq!(said, r#"called create_thing_9 with {"title":"b"}"#);
    }

    #[tokio::test]
    async fn only_tools_that_only_read_are_called_as_reading() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let doors = taken(&folds, vec![with(40)], 20);

        let (said, failed) = call(&doors[0], READ, json!({ "name": "list_issues" })).await;
        assert_eq!(said, "called list_issues with {}");
        assert!(!failed);
        let (said, failed) = call(&doors[0], READ, json!({ "name": "create_thing_2" })).await;
        assert!(
            said.contains("does not say it only reads") && failed,
            "{said}"
        );

        let (said, failed) = call(&doors[0], CALL, json!({ "name": "create_issue" })).await;
        assert!(
            said.contains("no tool called `create_issue`") && failed,
            "{said}"
        );
        assert!(
            said.contains("Did you mean one of: list_issues, create_thing_1"),
            "{said}"
        );
        let (said, failed) = call(&doors[0], "create_thing_2", json!({})).await;
        assert!(said.contains("is not called directly") && failed, "{said}");
    }

    #[tokio::test]
    async fn a_server_without_tools_that_only_read_offers_no_way_to_call_them() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let tools = (0..30)
            .map(|n| tool(&format!("make_{n}"), "Make one."))
            .collect();
        let doors = taken(&folds, vec![at_address(tools)], 20);
        assert_eq!(
            names(&ask(&doors[0], "tools/list", json!({})).await),
            [FIND, CALL]
        );
    }

    #[tokio::test]
    async fn a_server_that_cannot_be_reached_says_why_and_the_others_go_on() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let lost = ToolServer {
            name: "lost".into(),
            transport: Transport::Command {
                program: "/nowhere/at-all".into(),
                args: Vec::new(),
                env: Vec::new(),
            },
            trusted: true,
            call_timeout_secs: 20,
        };
        let doors = taken(&folds, vec![lost, with(4)], 20);
        let listed = ask(&doors[0], "tools/list", json!({})).await;
        let why = listed["error"]["message"].as_str().unwrap();
        assert!(
            why.starts_with("The tool server `lost` could not be reached: "),
            "{why}"
        );
        assert_eq!(
            names(&ask(&doors[1], "tools/list", json!({})).await).len(),
            4
        );
    }

    #[tokio::test]
    async fn only_the_agent_the_servers_were_taken_for_is_let_through() {
        let (folds, _task) = Folds::serve(Client::new()).unwrap();
        let doors = taken(&folds, vec![with(4)], 20);
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });

        assert_eq!(post(&doors[0].0, &[], &body).await.0, 401);
        assert_eq!(
            post(&doors[0].0, &[("Authorization", "Bearer guessed")], &body)
                .await
                .0,
            401
        );
        let from_a_page = [
            ("Authorization", doors[0].1.as_str()),
            ("Origin", "https://example.com"),
        ];
        assert_eq!(post(&doors[0].0, &from_a_page, &body).await.0, 403);
        // A server it was not given.
        let other = doors[0].0.replace("/0/mcp", "/1/mcp");
        assert_eq!(
            post(&other, &[("Authorization", &doors[0].1)], &body)
                .await
                .0,
            404
        );

        folds.forget("agent-token");
        assert_eq!(
            post(&doors[0].0, &[("Authorization", &doors[0].1)], &body)
                .await
                .0,
            401
        );
    }
}
