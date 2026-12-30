//! A local model at the head of a team.
//!
//! A CLI brings its own agent to lead a team; a model the person runs themselves comes with
//! none. So this is one: a conversation with the model that goes on from one message of the
//! person's to the next, in which it plans, hands pieces of the work to its workers, checks
//! what comes back, and reports. It acts with the same four tools a local worker has, under
//! the same rules ([`super::worker`]), and with a few of the application's own tools, reached
//! as any MCP client reaches them: handing a task to a worker, handing a chore to a local
//! model, and noting where the work stands. A small model drowns in more. The tool servers the
//! person set up it is given as any agent is ([`super::served`]).
//!
//! The conversation is kept in a file of its own after every turn, so that it can be picked
//! up again as a CLI's can.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use super::chat::Endpoint;
use super::served::{self, Connection, Servers};
use super::worker::{self, Answers, Hands, Limits};
use super::{PROVIDER, Strength};
use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, PermissionSwitch, Prompt,
    Provider, ProviderInfo, ProviderStatus, ServerReport, SpawnError, ToolServer, Transport,
};
use crate::event::{AgentEvent, Auth, NoticeLevel, SessionInfo, TurnOutcome, TurnSummary};

/// The application's own tools a lead is offered. The rest are for agents that can take more.
pub const LEAD_TOOLS: [&str; 4] = [
    "hand_to_worker",
    "local_task",
    "note_progress",
    "note_shipped",
];

/// How many of the conversation's last messages are never left out to save room: what the
/// model is doing now depends on them.
const KEPT_LAST: usize = 6;

/// What stands in place of the part of the conversation that was left out to save room.
const LEFT_OUT: &str = "[Arbor left out the earlier part of this conversation to save room. \
     If you need something from it, look again with your tools.]";

/// A local model that can lead, as it is set up right now.
#[derive(Debug, Clone)]
pub struct Model {
    /// What the person calls it in Arbor.
    pub name: String,
    /// What its server calls it.
    pub model: String,
    pub at: Endpoint,
    pub strength: Strength,
    pub effort: Option<String>,
    /// It reads pictures: it is shown those the person attaches and its tools give back, and
    /// given the computer when Arbor has it.
    pub sees: bool,
}

impl Model {
    /// How far a lead on it may go in one turn.
    fn limits(&self) -> Limits {
        let usual = Limits::of(self.strength);
        Limits {
            // Twice a worker's: a lead waits on its workers, and that costs it a step a time.
            steps: usual.steps * 2,
            ..usual
        }
    }
}

/// The local models that can lead, as a provider of agents. It is made afresh for each start,
/// from the models as they are set up at that moment.
#[derive(Debug, Clone)]
pub struct Lead {
    models: Vec<Model>,
    http: Client,
    /// The folder its conversations are kept in, one file each.
    sessions: PathBuf,
    /// The person switched every local model off for now: no turn is taken while it is set.
    off: Arc<AtomicBool>,
}

impl Lead {
    pub fn new(models: Vec<Model>, http: Client, sessions: PathBuf, off: Arc<AtomicBool>) -> Self {
        Self {
            models,
            http,
            sessions,
            off,
        }
    }

    /// The model named `named`, by its name in Arbor or what its server calls it. With no
    /// name, the only one there is. Says why not in plain words.
    pub fn chosen(&self, named: Option<&str>) -> Result<&Model, String> {
        let names = || {
            let names: Vec<&str> = self
                .models
                .iter()
                .map(|model| model.name.as_str())
                .collect();
            names.join(", ")
        };
        match named.map(str::trim).filter(|named| !named.is_empty()) {
            Some(named) => self
                .models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(named))
                .or_else(|| {
                    self.models
                        .iter()
                        .find(|model| model.model.eq_ignore_ascii_case(named))
                })
                .ok_or_else(|| {
                    format!(
                        "The local model \"{named}\" that is to lead this work is not set up, or \
                         not ready to be given work."
                    )
                }),
            None => match self.models.as_slice() {
                [only] => Ok(only),
                [] => Err("No local model is set up and ready to lead this work.".to_owned()),
                _ => Err(format!(
                    "This work is to be led by a local model, but not which. Choose one of: {}.",
                    names()
                )),
            },
        }
    }
}

impl Provider for Lead {
    fn name(&self) -> &str {
        PROVIDER
    }

    fn label(&self) -> &str {
        "Local models"
    }

    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError> {
        if !spec.cwd.is_dir() {
            return Err(SpawnError::BadCwd(spec.cwd.clone()));
        }
        let (commands, inbox) = mpsc::unbounded_channel();
        let (outbox, events) = mpsc::unbounded_channel();
        tokio::spawn(session(self.clone(), spec.clone(), inbox, outbox));
        Ok(AgentHandle {
            commands,
            events,
            pid: None,
        })
    }

    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        let arbor = arbor_server(spec).is_some();
        let offered: Vec<&str> = if arbor {
            LEAD_TOOLS.to_vec()
        } else {
            Vec::new()
        };
        let theirs = theirs(spec);
        let named: Vec<&str> = theirs.iter().map(|server| server.name.as_str()).collect();
        Some(system(spec, &offered, served::told_of(&named).as_deref()))
    }

    fn takes_servers(&self) -> bool {
        true
    }

    fn permission_switch(&self, _from: PermissionMode, _to: PermissionMode) -> PermissionSwitch {
        PermissionSwitch::Live
    }

    fn check_servers(
        &self,
        servers: &[ToolServer],
        cwd: &Path,
    ) -> Option<Pin<Box<dyn Future<Output = Vec<ServerReport>> + Send>>> {
        let (http, servers, cwd) = (self.http.clone(), servers.to_vec(), cwd.to_owned());
        Some(Box::pin(async move {
            served::check(&http, &servers, &cwd).await
        }))
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut info = ProviderInfo::checking(self);
        info.models = self
            .models
            .iter()
            .map(|model| ModelChoice {
                id: model.name.clone(),
                label: format!("{} ({})", model.name, model.model),
                note: Some(
                    match model.strength {
                        Strength::Small => "A small local model",
                        Strength::Capable => "A capable local model",
                    }
                    .to_owned(),
                ),
                default: self.models.len() == 1,
                delegates: true,
                resolved: None,
                efforts: Vec::new(),
                default_effort: model.effort.clone(),
                fast: false,
            })
            .collect();
        if info.models.is_empty() {
            info.status = ProviderStatus::Unavailable;
            info.problem = Some(
                "No local model is set up and ready. Set one up under Local models.".to_owned(),
            );
        } else {
            info.status = ProviderStatus::Ready;
            info.account = Some("On the person's own models, at no cost".to_owned());
        }
        Box::pin(async move { info })
    }
}

/// The application's own tool server among those `spec` was given: the one it answers for,
/// reached over HTTP.
fn arbor_server(spec: &AgentSpec) -> Option<&ToolServer> {
    spec.tool_servers.iter().find(|server| is_arbors(server))
}

/// Whether `server` is the application's own: it goes by its own name, which no server the
/// person sets up can have, and is trusted and reached over HTTP.
fn is_arbors(server: &ToolServer) -> bool {
    server.name == crate::servers::OWN
        && server.trusted
        && matches!(server.transport, Transport::Http { .. })
}

/// The tool servers among those `spec` was given that the person set up: all but the
/// application's own.
fn theirs(spec: &AgentSpec) -> Vec<ToolServer> {
    spec.tool_servers
        .iter()
        .filter(|server| !is_arbors(server))
        .cloned()
        .collect()
}

/// What a lead is told before anything else. Short, and spelled out: a small model follows
/// what it is shown far better than what it is told. `offered` are the application's tools it
/// has, and `theirs` what it is told of the person's tool servers, if it has any.
fn standing(cwd: &Path, offered: &[&str], theirs: Option<&str>) -> String {
    let has = |tool: &str| offered.contains(&tool);
    let mut standing = format!(
        "You lead the work on a feature for the person, on their own computer. You work in the \
         folder {}. Paths are relative to that folder.\n\n\
         How to lead:\n\
         - Plan first. Read what you need to understand what the person asks, then split the \
         work into pieces.\n",
        cwd.display()
    );
    if has("hand_to_worker") {
        standing.push_str(
            "- Hand each piece to one of your workers with hand_to_worker: the worker's name in \
             `worker`, and in `task` a brief that is complete in itself, since the worker sees \
             nothing else. Say what to do, in which files, and what to report back. The call \
             returns the worker's report when the worker is done.\n\
             - Pass on what a worker found. When a worker reports which files and lines matter \
             and how they connect, copy that into the `task` of each worker after it, and \
             tell that worker to work from it and not to look it all up again.\n\
             - Check what comes back with your own tools before you rely on it: read the files, \
             run the tests. A worker sometimes says a thing is done when it is not.\n\
             - Do small things yourself, such as a look at a file or a one-line fix.\n",
        );
    } else {
        standing.push_str("- Do the work yourself, one piece at a time, and check each piece.\n");
    }
    if has("note_progress") {
        standing.push_str(
            "- Keep the note of where the work stands up to date with note_progress: what is \
             done, and what is left.\n",
        );
    }
    standing.push_str(
        "- End each turn with a short report for the person, in plain words: what was done, \
         what is left, and anything they have to decide. Then stop calling tools.\n\n\
         Your own tools:\n\
         - run: a shell command, for git, tests, builds and searching. One command for each \
         call. A command cannot ask you anything, so everything goes on the command line. A \
         commit, for example, is two calls: run `git add -A`, then run \
         `git commit -m \"Fix the date in the footer\"`, with a message of your own in the \
         quotes that says what this change is.\n\
         - read: a file, or what a folder holds. Read a file before you change it.\n\
         - edit: a small change to a file that exists.\n\
         - write: a new file, or a file written again from its first line to its last.\n\n",
    );
    if let Some(told) = theirs {
        standing.push_str(told);
        standing.push_str("\n\n");
    }
    standing.push_str(
        "Rules:\n\
         - Never delete files, throw away changes, or rewrite git history unless the person \
         asks for it in so many words.\n\
         - When a command fails, read the error first. Put right what it says is wrong. Never \
         run the same command again unchanged.\n\
         - Something is done only when a command or a file shows that it is.",
    );
    standing
}

/// The whole of what a lead started with `spec` is told before the person's first message:
/// how to lead, what the application says of this work, and the stages, if there are any.
fn system(spec: &AgentSpec, offered: &[&str], theirs: Option<&str>) -> String {
    let mut told = standing(&spec.cwd, offered, theirs);
    if let Some(own) = spec
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|own| !own.is_empty())
    {
        told.push_str("\n\n");
        told.push_str(own);
    }
    let workers: Vec<_> = spec.team.iter().chain(&spec.outside).cloned().collect();
    if let Some(plan) = crate::plan::brief(&spec.stages, &workers, |name| format!("`{name}`")) {
        told.push_str("\n\n");
        told.push_str(&plan);
    }
    told
}

/// A new conversation's id: unlike any other, before or after the application was last closed.
fn new_id() -> String {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut bytes = [0u8; 4];
    let random = match getrandom::fill(&mut bytes) {
        Ok(()) => bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
        Err(_) => format!("{:08x}", MADE.fetch_add(1, Ordering::Relaxed)),
    };
    format!("local-{now}-{random}")
}

/// Where the conversation `id` is kept. `None` for an id that could lead out of the folder.
fn file_of(sessions: &Path, id: &str) -> Option<PathBuf> {
    let fits = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    fits.then(|| sessions.join(format!("{id}.json")))
}

/// Keep `messages`, all but the standing words, in `file`.
fn save(file: &Path, messages: &[Value]) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let kept = json!({ "messages": messages.get(1..).unwrap_or_default() });
    std::fs::write(file, kept.to_string()).map_err(|error| error.to_string())
}

/// The conversation kept in `file`, without the standing words.
fn load(file: &Path) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(file).map_err(|error| error.to_string())?;
    let kept: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    match kept["messages"].as_array() {
        Some(messages) => Ok(messages.clone()),
        None => Err("it holds no conversation".to_owned()),
    }
}

/// Keep `messages` within `room` characters by leaving out their oldest part, after the
/// standing words, with one note in its place. An answer that called tools is never parted
/// from what came of them, and the last few messages always stay.
fn trim(messages: &mut Vec<Value>, room: usize) {
    let total: usize = messages.iter().map(worker::size).sum();
    if total <= room || messages.len() <= KEPT_LAST + 1 {
        return;
    }
    let last = messages.len() - KEPT_LAST;
    // A place to cut at: anything but the result of a tool, which belongs to the answer before.
    let can_cut = |at: usize| messages[at]["role"] != "tool";
    let head = worker::size(&messages[0]) + LEFT_OUT.len();
    let mut kept: usize = messages[1..].iter().map(worker::size).sum();
    let mut cut = None;
    for at in 2..=last {
        kept -= worker::size(&messages[at - 1]);
        if can_cut(at) {
            cut = Some(at);
            if head + kept <= room {
                break;
            }
        }
    }
    if let Some(cut) = cut {
        messages.splice(1..cut, [json!({ "role": "user", "content": LEFT_OUT })]);
    }
}

/// Give every tool call of the last answer a result, if it has none: the turn ended before it
/// was done. A server refuses a conversation with a call left unanswered.
fn mend(messages: &mut Vec<Value>) {
    let Some(asked) = messages
        .iter()
        .rposition(|message| message["role"] == "assistant" && message.get("tool_calls").is_some())
    else {
        return;
    };
    let ids: Vec<(String, String)> = messages[asked]["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| {
            (
                call["id"].as_str().unwrap_or_default().to_owned(),
                call["function"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    for (id, name) in ids {
        let answered = messages[asked + 1..]
            .iter()
            .any(|message| message["role"] == "tool" && message["tool_call_id"] == id.as_str());
        if !answered {
            messages.push(json!({
                "role": "tool",
                "tool_call_id": id,
                "name": name,
                "content": "This was not done: the turn ended first.",
            }));
        }
    }
}

/// The application's own tools, as a client of its MCP server: the ones a lead is offered.
struct Arbor {
    connection: Connection,
    /// The tools offered to the model, as chat-completions tool definitions.
    tools: Vec<Value>,
}

impl Arbor {
    /// Reach the server and find out which of the lead's tools it has. `Err` says why not, in a
    /// few words.
    async fn connect(http: &Client, server: &ToolServer, cwd: &Path) -> Result<Self, String> {
        if !matches!(server.transport, Transport::Http { .. }) {
            return Err("they are not served over HTTP".to_owned());
        }
        let (connection, listed) = Connection::open(http, server, cwd).await?;
        let tools = listed
            .iter()
            .filter_map(|tool| {
                let name = tool["name"]
                    .as_str()
                    .filter(|name| LEAD_TOOLS.contains(name))?;
                let description = tool["description"].as_str().unwrap_or_default();
                Some(served::definition(name, description, &tool["inputSchema"]))
            })
            .collect();
        Ok(Self { connection, tools })
    }

    /// The names of the tools it offers the lead.
    fn names(&self) -> Vec<&str> {
        self.tools
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect()
    }

    /// Call the tool `name`: what it said, and whether that is a failure.
    async fn call(&mut self, name: &str, arguments: Value) -> (String, bool) {
        self.connection.call(name, arguments).await
    }
}

/// A few words on a call to one of the application's tools, for the person to see.
fn summary_of(name: &str, arguments: &Value) -> String {
    let text = |field: &str| {
        arguments[field]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let first = |field: &str| worker::one_line(text(field).lines().next().unwrap_or_default(), 80);
    match name {
        "hand_to_worker" => format!("{}: {}", text("worker"), first("task")),
        "local_task" => {
            let title = text("title");
            let what = if title.is_empty() {
                first("task")
            } else {
                title
            };
            match text("model").as_str() {
                "" => what,
                model => format!("{model}: {what}"),
            }
        }
        "note_shipped" => text("url"),
        _ => "Noting where the work stands".to_owned(),
    }
}

/// One lead's conversation with its model.
struct Conversation {
    hands: Hands,
    messages: Vec<Value>,
    arbor: Option<Arbor>,
    /// Where it is kept, unless it is not to be.
    file: Option<PathBuf>,
}

impl Conversation {
    /// Every tool the model is offered: its own four, the application's, and those of the
    /// person's servers, or the tool it looks those up with and the ones it found. Asked for
    /// again at every step, since what it found changes.
    fn tools(&self) -> Vec<Value> {
        let mut tools = worker::tool_definitions();
        tools.extend(self.hands.computer());
        if let Some(arbor) = &self.arbor {
            tools.extend(arbor.tools.iter().cloned());
        }
        tools.extend(self.hands.servers.tools().iter().cloned());
        tools
    }

    fn keep(&self) {
        if let Some(file) = &self.file
            && let Err(why) = save(file, &self.messages)
        {
            self.hands.say(AgentEvent::Notice {
                level: NoticeLevel::Warn,
                text: format!("The conversation could not be kept, so it cannot be picked up again later: {why}."),
            });
        }
    }

    /// Work on the person's message `text`, with the `pictures` they attached as data URLs,
    /// until the model has answered it.
    async fn turn(&mut self, text: String, pictures: Vec<String>) -> TurnOutcome {
        // What a turn cut short got back and did not show goes with it.
        self.hands.pictures.clear();
        let content = if pictures.is_empty() {
            json!(text)
        } else {
            let mut parts = vec![json!({ "type": "text", "text": text })];
            parts.extend(
                pictures
                    .into_iter()
                    .map(|url| json!({ "type": "image_url", "image_url": { "url": url } })),
            );
            json!(parts)
        };
        self.messages
            .push(json!({ "role": "user", "content": content }));
        let steps = self.hands.limits.steps;
        let mut taken = 0;
        let mut repeated = (String::new(), 0u32);
        let mut said_nothing = false;
        loop {
            if taken >= steps {
                return self.out_of_steps(steps).await;
            }
            taken += 1;
            let room = self.hands.limits.room;
            trim(&mut self.messages, room);
            let tools = self.tools();
            let reply = match self.hands.ask(&self.messages, &tools).await {
                Ok(reply) => reply,
                Err(why) => return TurnOutcome::Failed(why),
            };
            self.hands.fit(&mut self.messages).await;
            self.messages.push(worker::as_message(&reply));
            if reply.calls.is_empty() {
                if !reply.text.trim().is_empty() {
                    return TurnOutcome::Completed;
                }
                if said_nothing {
                    return TurnOutcome::Failed(
                        "It answered with nothing, twice. It may have run out of room while \
                         thinking."
                            .to_owned(),
                    );
                }
                said_nothing = true;
                self.messages
                    .push(json!({ "role": "user", "content": worker::NOTHING_SAID }));
                continue;
            }
            for call in &reply.calls {
                let this = format!("{} {}", call.name, call.arguments);
                if this == repeated.0 {
                    repeated.1 += 1;
                } else {
                    repeated = (this, 1);
                }
                if repeated.1 > worker::MOST_REPEATS {
                    return TurnOutcome::Failed(format!(
                        "It made the same call {} times running and was stopped: it is going \
                         round in circles.",
                        repeated.1
                    ));
                }
                let mut result = self.call(&call.name, &call.arguments).await;
                if repeated.1 == worker::MOST_REPEATS {
                    result.push_str(worker::REPEATED);
                }
                self.messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "name": call.name,
                    "content": result,
                }));
                self.keep();
            }
            if !self.hands.pictures.is_empty() {
                worker::show(&mut self.messages, std::mem::take(&mut self.hands.pictures));
                self.keep();
            }
            worker::make_room(&mut self.messages, self.hands.limits.room);
        }
    }

    /// Do one call the model made, and return what it is told came of it.
    async fn call(&mut self, name: &str, arguments: &str) -> String {
        let offered = self
            .arbor
            .as_ref()
            .is_some_and(|arbor| arbor.names().contains(&name));
        if !offered {
            return self.hands.call(name, arguments).await.0;
        }
        let id = self.hands.name("t");
        self.hands.tool_uses += 1;
        let input = match serde_json::from_str::<Value>(arguments.trim()) {
            Ok(input @ Value::Object(_)) => input,
            _ if arguments.trim().is_empty() => json!({}),
            _ => {
                let why = format!(
                    "The arguments to `{name}` were not a JSON object, so nothing was done. Call \
                     the tool again."
                );
                self.hands.say(AgentEvent::ToolCall {
                    id: id.clone(),
                    name: name.to_owned(),
                    summary: worker::one_line(arguments, 120),
                    input: Value::Null,
                    parent: None,
                });
                self.hands.say(AgentEvent::ToolResult {
                    id,
                    output: why.clone(),
                    is_error: true,
                });
                return why;
            }
        };
        let summary = summary_of(name, &input);
        self.hands.say(AgentEvent::ToolCall {
            id: id.clone(),
            name: name.to_owned(),
            summary: summary.clone(),
            input: input.clone(),
            parent: None,
        });
        self.hands.say(AgentEvent::Activity(Some(match name {
            "hand_to_worker" | "local_task" => format!("Waiting on {summary}"),
            _ => summary,
        })));
        let (output, failed) = match &mut self.arbor {
            Some(arbor) => arbor.call(name, input).await,
            None => ("Arbor's tools cannot be reached.".to_owned(), true),
        };
        self.hands.say(AgentEvent::ToolResult {
            id,
            output: output.clone(),
            is_error: failed,
        });
        output
    }

    /// The steps of this turn are used up: the model is asked once more, with no tools, for
    /// where it got to, and the person is told.
    async fn out_of_steps(&mut self, steps: u32) -> TurnOutcome {
        self.messages.push(json!({
            "role": "user",
            "content": "You have used all the steps you are given for this turn. Call no more \
                        tools. Reply now with a short report for the person: what is done, what \
                        is not, and what you would do next.",
        }));
        if let Ok(reply) = self.hands.ask(&self.messages, &[]).await {
            self.messages.push(worker::as_message(&reply));
        }
        self.hands.say(AgentEvent::Notice {
            level: NoticeLevel::Warn,
            text: format!(
                "The lead used all {steps} of its steps for this turn and stopped. Tell it to go \
                 on if there is more to do."
            ),
        });
        TurnOutcome::Completed
    }
}

/// How a turn came to an end.
enum Ended {
    Itself(TurnOutcome),
    /// The person stopped it.
    Interrupted,
    /// The agent is to stop altogether.
    Shutdown,
}

/// A lead's whole life: started, one turn for each message, and gone.
async fn session(
    lead: Lead,
    spec: AgentSpec,
    mut commands: mpsc::UnboundedReceiver<AgentCommand>,
    events: mpsc::UnboundedSender<AgentEvent>,
) {
    let say = |event: AgentEvent| {
        let _ = events.send(event);
    };
    let model = match lead.chosen(spec.model.as_deref()) {
        Ok(model) => model.clone(),
        Err(why) => {
            say(AgentEvent::Notice {
                level: NoticeLevel::Error,
                text: why,
            });
            say(AgentEvent::Exited { code: Some(0) });
            return;
        }
    };

    // The application's own tools, if it gave them.
    let mut arbor = None;
    if let Some(server) = arbor_server(&spec) {
        match Arbor::connect(&lead.http, server, &spec.cwd).await {
            Ok(reached) => arbor = Some(reached),
            Err(why) => say(AgentEvent::Notice {
                level: NoticeLevel::Warn,
                text: format!(
                    "The lead could not reach Arbor's own tools ({why}), so it goes on without \
                     them: it cannot hand work to its workers or note where the work stands."
                ),
            }),
        }
    }
    // And the person's, as many as can be reached.
    let (servers, problems) =
        Servers::connect(&lead.http, &theirs(&spec), &spec.cwd, model.limits().room).await;
    for problem in problems {
        say(AgentEvent::Notice {
            level: NoticeLevel::Warn,
            text: problem,
        });
    }
    let offered: Vec<&str> = arbor.as_ref().map(Arbor::names).unwrap_or_default();
    let system = json!({
        "role": "system",
        "content": system(&spec, &offered, servers.told().as_deref()),
    });

    // The conversation it carries on, if it carries one on.
    let mut earlier = Vec::new();
    let mut id = None;
    if let Some(resumed) = &spec.resume {
        match file_of(&lead.sessions, resumed)
            .ok_or_else(|| "its name is not one Arbor gives".to_owned())
            .and_then(|file| load(&file))
        {
            Ok(messages) => {
                earlier = messages;
                if !spec.fork {
                    id = Some(resumed.clone());
                }
            }
            Err(why) => say(AgentEvent::Notice {
                level: NoticeLevel::Warn,
                text: format!(
                    "The earlier conversation could not be read ({why}), so the lead starts a \
                     new one."
                ),
            }),
        }
    }
    let id = id.unwrap_or_else(new_id);
    let mut messages = vec![system];
    messages.extend(earlier);

    let answers = Answers::default();
    let mut hands = Hands::lead(
        lead.http.clone(),
        model.at.clone(),
        spec.cwd.clone(),
        spec.permission_mode,
        spec.effort
            .clone()
            .filter(|effort| !effort.trim().is_empty())
            .or_else(|| model.effort.clone()),
        model.limits(),
        events.clone(),
        answers.clone(),
        format!("{}-{}", id, new_id().rsplit('-').next().unwrap_or_default()),
    );
    hands.servers = servers;
    hands.attachments = spec.attachments.clone();
    hands.sees = model.sees;
    // The person can change what it may do while it works, a turn under way included.
    let (permit, permitted) = watch::channel(spec.permission_mode);
    hands.repermitted = Some(permitted);
    let mut conversation = Conversation {
        hands,
        messages,
        arbor,
        file: (!spec.ephemeral)
            .then(|| file_of(&lead.sessions, &id))
            .flatten(),
    };
    say(AgentEvent::SessionStarted(SessionInfo {
        session_id: id,
        model: Some(format!("{} (local)", model.model)),
        cwd: Some(spec.cwd.display().to_string()),
        permission_mode: None,
        auth: Auth::Unknown,
        provider_version: None,
    }));

    let mut waiting: VecDeque<Prompt> = VecDeque::new();
    'session: loop {
        let prompt = match waiting.pop_front() {
            Some(prompt) => prompt,
            None => match commands.recv().await {
                Some(AgentCommand::Prompt(prompt)) => prompt,
                Some(AgentCommand::Shutdown) | None => break,
                Some(AgentCommand::Permission { id, allow }) => {
                    answer(&answers, &id, allow);
                    continue;
                }
                Some(AgentCommand::SetPermissionMode(mode)) => {
                    permit.send_replace(mode);
                    continue;
                }
                Some(AgentCommand::Interrupt | AgentCommand::SetModel { .. }) => continue,
            },
        };
        // Only images are shown: a file that is not one is in the words already, as where it is
        // kept, and is read from there like any other. A model that does not read pictures is
        // told only where they are kept.
        let pictures: Vec<String> = prompt
            .images
            .iter()
            .filter(|_| model.sees)
            .filter_map(|image| {
                Some(format!(
                    "data:{};base64,{}",
                    image.media_type,
                    image.encoded().ok()?
                ))
            })
            .collect();
        if !prompt.images.is_empty() && !model.sees {
            say(AgentEvent::Notice {
                level: NoticeLevel::Warn,
                text: "A local lead is not shown images, so it was told only where they are kept."
                    .to_owned(),
            });
        }
        say(AgentEvent::TurnStarted);
        let began = Instant::now();
        let (read, written) = (conversation.hands.tokens_in, conversation.hands.tokens_out);
        let ended = {
            // Nothing is asked of the model while the person has local models switched off.
            let off = lead.off.load(Ordering::Relaxed);
            let turn = async {
                match off {
                    true => TurnOutcome::Failed(
                        "Local models are switched off for now, so the message was not given \
                         to the model. Switch them back on and send it again."
                            .to_owned(),
                    ),
                    false => conversation.turn(prompt.text, pictures).await,
                }
            };
            tokio::pin!(turn);
            loop {
                tokio::select! {
                    outcome = &mut turn => break Ended::Itself(outcome),
                    command = commands.recv() => match command {
                        Some(AgentCommand::Prompt(prompt)) => waiting.push_back(prompt),
                        Some(AgentCommand::Permission { id, allow }) => answer(&answers, &id, allow),
                        Some(AgentCommand::SetModel { .. }) => {}
                        Some(AgentCommand::SetPermissionMode(mode)) => {
                            permit.send_replace(mode);
                        }
                        Some(AgentCommand::Interrupt) => break Ended::Interrupted,
                        Some(AgentCommand::Shutdown) | None => break Ended::Shutdown,
                    },
                }
            }
        };
        // Whatever it was in the middle of went with the turn; a question it had is withdrawn.
        conversation.hands.withdraw();
        mend(&mut conversation.messages);
        say(AgentEvent::Activity(None));
        let outcome = match &ended {
            Ended::Itself(outcome) => outcome.clone(),
            Ended::Interrupted | Ended::Shutdown => TurnOutcome::Interrupted,
        };
        conversation.keep();
        say(AgentEvent::TurnFinished(TurnSummary {
            outcome,
            duration_ms: Some(began.elapsed().as_millis() as u64),
            session_cost_usd: None,
            input_tokens: conversation.hands.tokens_in - read,
            output_tokens: conversation.hands.tokens_out - written,
            cache_read_tokens: 0,
        }));
        if matches!(ended, Ended::Shutdown) {
            break 'session;
        }
    }
    say(AgentEvent::Exited { code: Some(0) });
}

/// Give the person's answer to the question `id`, if it is still waiting.
fn answer(answers: &Answers, id: &str, allow: bool) {
    let waiting = answers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(id);
    if let Some(waiting) = waiting {
        let _ = waiting.send(allow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(role: &str, size: usize) -> Value {
        json!({ "role": role, "content": "x".repeat(size) })
    }

    #[test]
    fn the_oldest_part_of_the_conversation_is_left_out_when_there_is_no_room() {
        let calls = json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "a", "type": "function", "function": { "name": "run", "arguments": "{}" } }] });
        let mut messages = vec![
            said("system", 100),
            said("user", 1000),
            calls.clone(),
            said("tool", 1000),
            said("assistant", 1000),
            said("user", 1000),
            calls,
            said("tool", 1000),
            said("tool", 1000),
            said("assistant", 10),
            said("user", 10),
            said("assistant", 10),
            said("user", 10),
        ];
        let before = messages.clone();
        trim(&mut messages, 100_000);
        assert_eq!(messages, before, "there was room");

        trim(&mut messages, 3_000);
        // The standing words stay, and so do the last few; one note stands for what went.
        assert_eq!(messages[0], before[0]);
        assert_eq!(messages[1]["content"], LEFT_OUT);
        assert_eq!(messages[1]["role"], "user");
        assert_eq!(
            &messages[messages.len() - KEPT_LAST..],
            &before[before.len() - KEPT_LAST..]
        );
        // An answer that called tools went with its results or stayed with them.
        for (at, message) in messages.iter().enumerate().skip(2) {
            if message["role"] == "tool" {
                let before = &messages[at - 1];
                assert!(before["role"] == "tool" || before.get("tool_calls").is_some());
            }
        }
        let total: usize = messages.iter().map(worker::size).sum();
        assert!(total <= 3_000 + LEFT_OUT.len(), "{total}");

        // Even with no room at all, the last few stay, with the answer whose results begin
        // them, and there is only ever one note.
        trim(&mut messages, 0);
        assert_eq!(messages.len(), KEPT_LAST + 3);
        assert!(messages[2].get("tool_calls").is_some());
        assert_eq!(messages[1]["content"], LEFT_OUT);
        assert_eq!(
            messages.iter().filter(|m| m["content"] == LEFT_OUT).count(),
            1
        );
    }

    #[test]
    fn a_call_the_turn_ended_before_is_given_a_result() {
        let mut messages = vec![
            said("system", 1),
            json!({ "role": "assistant", "content": "", "tool_calls": [
                { "id": "a", "type": "function", "function": { "name": "run", "arguments": "{}" } },
                { "id": "b", "type": "function", "function": { "name": "read", "arguments": "{}" } },
            ] }),
            json!({ "role": "tool", "tool_call_id": "a", "name": "run", "content": "done" }),
        ];
        mend(&mut messages);
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[3]["tool_call_id"], "b");
        mend(&mut messages);
        assert_eq!(messages.len(), 4, "once is enough");
    }

    #[test]
    fn a_conversation_is_kept_and_read_back_without_its_standing_words() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("local-sessions");
        let id = new_id();
        assert!(id.starts_with("local-"));
        assert_ne!(id, new_id());
        let file = file_of(&sessions, &id).unwrap();
        let messages = vec![
            said("system", 5),
            json!({ "role": "user", "content": "Add search." }),
            json!({ "role": "assistant", "content": "Done." }),
        ];
        save(&file, &messages).unwrap();
        assert_eq!(load(&file).unwrap(), messages[1..]);
        // Only names Arbor gives are taken: none leads out of the folder.
        assert!(file_of(&sessions, "../board").is_none());
        assert!(file_of(&sessions, "").is_none());
        assert!(load(&sessions.join("missing.json")).is_err());
        std::fs::write(sessions.join("broken.json"), "{").unwrap();
        assert!(load(&sessions.join("broken.json")).is_err());
    }

    #[test]
    fn the_model_to_lead_is_found_by_either_name_or_said_to_be_missing() {
        let model = |name: &str| Model {
            name: name.into(),
            model: format!("{name}:7b"),
            at: Endpoint {
                url: "http://127.0.0.1:1/v1".into(),
                model: format!("{name}:7b"),
                key: None,
                at_once: 1,
            },
            strength: Strength::Small,
            effort: None,
            sees: false,
        };
        let http = super::super::chat::client().unwrap();
        let one = Lead::new(
            vec![model("qwen")],
            http.clone(),
            PathBuf::new(),
            Arc::default(),
        );
        assert_eq!(one.chosen(None).unwrap().name, "qwen");
        assert_eq!(one.chosen(Some("QWEN:7b")).unwrap().name, "qwen");
        assert!(one.chosen(Some("llama")).unwrap_err().contains("\"llama\""));
        let two = Lead::new(
            vec![model("qwen"), model("llama")],
            http.clone(),
            PathBuf::new(),
            Arc::default(),
        );
        assert_eq!(
            two.chosen(None).unwrap_err(),
            "This work is to be led by a local model, but not which. Choose one of: qwen, llama."
        );
        let none = Lead::new(Vec::new(), http, PathBuf::new(), Arc::default());
        assert!(none.chosen(None).is_err());
        assert_eq!(model("qwen").limits().steps, 60);
    }
}
