//! One task done by a local model.
//!
//! The CLIs bring their own agents: a loop that asks the model what to do next, does it, and
//! shows the model what came of it. A model the person runs themselves comes with none, so this
//! is that loop, cut down to what a small task needs: four tools (run a command, read a file,
//! write one, change one), and a report at the end.
//!
//! A small model is not a careful one. So the loop is bounded on every side: in steps, in what
//! the model may write at a time, in how long a command and the whole task may take, and in
//! how often it may repeat itself. What the worker may do without asking is the feature's own
//! permission setting, decided here rather than by the model. And what it reports is handed on
//! together with a record, kept here, of the commands it actually ran and how each ended.
//!
//! What it does is told as the same events a CLI's sub-agent produces, so it shows in a
//! feature's tree as one more worker, with a terminal of its own.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::{Notify, mpsc, oneshot, watch};

use super::Strength;
use super::chat::{self, Ask, Endpoint, Piece, Reply};
use super::served::{self, Found, Servers};
use crate::agent::{PermissionMode, ToolServer};
use crate::event::{AgentEvent, NoticeLevel, PermissionRequest, SubagentOutcome, TextKind};

/// How much of what a command printed the model is shown: its beginning and its end.
const OUTPUT_SHOWN: usize = 8_000;
/// How much of a file the model is shown at a time, in lines and in characters.
const LINES_SHOWN: usize = 400;
const MOST_LINES: usize = 1_000;
const FILE_SHOWN: usize = 20_000;
/// A file larger than this is not read at all.
const LARGEST_FILE: u64 = 5_000_000;
/// How large the conversation may grow, in characters, before old output is left out of it,
/// unless the model's server is known to have given it less room than that.
const ROOM: usize = 60_000;
/// How many times running the model may make the very same call before it is stopped.
pub(super) const MOST_REPEATS: u32 = 3;
/// About how much of the conversation's room a picture takes, in characters: some 1,500
/// tokens, at the three characters to a token that [`Limits::fitted`] reckons with. What its
/// base64 runs to has nothing to do with it.
const PICTURE_ROOM: usize = 4_500;
/// How many pictures the model is shown at a time: the newest. Older ones are left out.
const PICTURES_KEPT: usize = 2;
/// What stands in place of a picture that was left out.
const PICTURE_LEFT_OUT: &str = "[an earlier picture, left out]";

/// A task for a local model.
#[derive(Debug, Clone)]
pub struct Job {
    /// What its events carry as the sub-agent they belong to. Unique within a session.
    pub id: String,
    pub at: Endpoint,
    /// What the model is called in the tree, when it has a name there.
    pub role: Option<String>,
    /// A few words on what it was asked.
    pub title: String,
    /// The task in full, as the architect wrote it.
    pub task: String,
    /// The folder it works in.
    pub cwd: PathBuf,
    /// What it may do without asking.
    pub permission: PermissionMode,
    /// How hard it should think, in its server's words. `None` leaves that to the model.
    pub effort: Option<String>,
    pub limits: Limits,
    /// Its own standing instructions, when it is a worker somebody designed and not only a
    /// model handed a chore. It is told them before every task.
    pub instructions: Option<String>,
    /// The tool servers the person set up, which it is given as an agent of a CLI would be.
    pub servers: Vec<ToolServer>,
    /// What to say of the ones it goes without, a sentence each.
    pub without: Vec<String>,
    /// The folder of files the person attached, which it reads without asking.
    pub attachments: Option<PathBuf>,
    /// The model reads pictures: it is shown those its tools give back, and given the
    /// computer when Arbor has it.
    pub sees: bool,
}

/// What bounds a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How many times the model may be asked what to do next.
    pub steps: u32,
    /// The most it may write in one answer, in tokens.
    pub reply_tokens: u32,
    /// How long the whole task may take.
    pub time: Duration,
    /// How long one command may take.
    pub command_time: Duration,
    /// How long the model may take over one answer. A small model on a slow computer can
    /// think for a quarter of an hour and say nothing at the end of it.
    pub answer_time: Duration,
    /// How large the conversation may grow, in characters, before old output is left out of
    /// it. A model that has run out of room forgets its task.
    pub room: usize,
}

impl Limits {
    /// What a model of this strength is given: enough for the tasks it is handed, and little
    /// enough that one gone astray is stopped before long.
    pub fn of(strength: Strength) -> Self {
        match strength {
            Strength::Small => Self {
                steps: 30,
                reply_tokens: 4_096,
                time: Duration::from_secs(15 * 60),
                command_time: Duration::from_secs(5 * 60),
                answer_time: Duration::from_secs(5 * 60),
                room: ROOM,
            },
            Strength::Capable => Self {
                steps: 60,
                reply_tokens: 8_192,
                time: Duration::from_secs(30 * 60),
                command_time: Duration::from_secs(10 * 60),
                answer_time: Duration::from_secs(10 * 60),
                room: ROOM,
            },
        }
    }

    /// The longest any task may take, whatever the model.
    pub fn longest() -> Duration {
        Self::of(Strength::Capable).time
    }

    /// These limits for a model whose server has given it room for `tokens` tokens in all:
    /// the conversation is kept within that, and so is what it may write at a time.
    pub fn fitted(mut self, tokens: u64) -> Self {
        // What is always there: the standing words and the tools, and room left to answer in.
        let spare = tokens.saturating_sub(1_700) as usize;
        self.room = self.room.min((spare * 3).max(4_000));
        self.reply_tokens = self.reply_tokens.min((tokens / 2).max(512) as u32);
        self
    }

    /// The most of a command's output the model is shown.
    fn output_shown(&self) -> usize {
        (self.room / 4).clamp(1_500, OUTPUT_SHOWN)
    }

    /// The most of a file the model is shown at a time.
    fn file_shown(&self) -> usize {
        (self.room / 3).clamp(2_000, FILE_SHOWN)
    }
}

/// Permission requests waiting on the person, by id, each with the way to answer it.
pub type Answers = Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>;

/// How a worker reaches whoever started it.
#[derive(Debug, Clone)]
pub struct Outside {
    /// Where what it does is told.
    pub events: mpsc::UnboundedSender<AgentEvent>,
    /// Where it leaves the questions it has for the person.
    pub answers: Answers,
    /// Told when it is to stop where it is.
    pub stop: Arc<Notify>,
}

/// How a task ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub outcome: SubagentOutcome,
    /// What the model said of its work, or why there is nothing from it.
    pub report: String,
    /// What it was seen to do, a line each: the commands it ran with how they ended, and the
    /// files it changed.
    pub did: Vec<String>,
    /// How many of the commands it ran ended in failure.
    pub failed: u32,
    pub steps: u32,
    pub of_steps: u32,
}

impl Done {
    /// The whole of it as the architect that handed the task over is told. `name` is what the
    /// model is called, and `model` what its server calls it.
    pub fn told(&self, name: &str, model: &str) -> String {
        let mut told = match self.outcome {
            SubagentOutcome::Completed => {
                format!(
                    "The local model `{name}` ({model}) reports:\n\n{}\n",
                    self.report.trim()
                )
            }
            SubagentOutcome::Stopped | SubagentOutcome::Failed => format!(
                "The local model `{name}` ({model}) did not finish the task. {}\n",
                self.report.trim()
            ),
        };
        told.push_str("\nArbor's own record of what it did:\n");
        if self.did.is_empty() {
            told.push_str("- nothing: it ran no command and changed no file\n");
        }
        for line in &self.did {
            told.push_str(&format!("- {line}\n"));
        }
        if self.failed > 0 {
            // Said outright: a report that reads as success is easily believed.
            told.push_str(&match self.failed {
                1 => "One of those commands failed. See whether the report accounts for it.\n"
                    .to_owned(),
                failed => format!(
                    "{failed} of those commands failed. See whether the report accounts for them.\n"
                ),
            });
        }
        told.push_str(&format!(
            "It took {} of its {} steps.\n\n",
            self.steps, self.of_steps
        ));
        told.push_str(match self.outcome {
            SubagentOutcome::Completed => {
                "Go by the record, and check what matters before relying on the report: it is a \
                 small model's account of its own work."
            }
            _ => {
                "What the record shows was done, and nothing else. Do the rest yourself or give \
                 it to a worker; do not send the same task again unchanged."
            }
        });
        told
    }

    /// Whether the model itself said the task was beyond it.
    pub fn needs_more(&self) -> bool {
        self.report.trim_start().starts_with("Needs more:")
    }
}

/// What the model is told before its task. Short, and spelled out with an example: a small
/// model follows what it is shown far better than what it is told. `servers` is what it is
/// told of the tools of the person's tool servers, if it has any.
fn standing(cwd: &Path, own: Option<&str>, servers: Option<&str>) -> String {
    let mut standing = format!(
        "You are a worker in a software project, on the person's own computer. An architect \
         gives you one small task. You work in the folder {}.\n\n\
         Do exactly the task and nothing more. Look and act with your tools: never guess what a \
         file holds or what a command printed. Paths are relative to that folder.\n\n\
         Your tools:\n\
         - run: a shell command, for git, tests, builds and searching. One command for each \
         call. A command cannot ask you anything, so everything goes on the command line. A \
         commit, for example, is two calls: run `git add -A`, then run \
         `git commit -m \"Fix the date in the footer\"`, with a message of your own in the \
         quotes that says what this change is.\n\
         - read: a file, or what a folder holds. Read a file before you change it.\n\
         - edit: a small change to a file that exists.\n\
         - write: a new file, or a file written again from its first line to its last.\n\n\
         {}Rules:\n\
         - Never delete files, throw away changes, or rewrite git history unless the task says \
         so in so many words.\n\
         - When a command fails, read the error first. Put right what it says is wrong. Never \
         run the same command again unchanged.\n\
         - The task is done only when a command or a file shows that it is. Check before you \
         report: after a commit, run `git log -1 --oneline`.\n\n\
         When the task is done, or you cannot do it, stop calling tools and reply with a short \
         report of plain facts: what you did or found, and anything that failed. Do not say \
         what you will do next: nobody is there to let you. If the task is more than you can do \
         well, begin the report with \"Needs more:\" and say where you are stuck, rather than \
         hand back work you do not trust.",
        cwd.display(),
        servers
            .map(|told| format!("{told}\n\n"))
            .unwrap_or_default(),
    );
    // What the person, or whoever designed this worker, wants of it every time. Last, where a
    // small model heeds it most.
    if let Some(own) = own.map(str::trim).filter(|own| !own.is_empty()) {
        standing.push_str(&format!(
            "\n\nYour standing instructions, which hold for every task you are given:\n{own}"
        ));
    }
    standing
}

/// The tools the model is offered, as chat-completions tool definitions.
pub(super) fn tool_definitions() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": { "type": "object", "properties": properties, "required": required },
            },
        })
    };
    vec![
        tool(
            "run",
            "Run a shell command in the project folder. Returns what it printed and its exit code.",
            json!({ "command": { "type": "string", "description": "The command, as typed in a terminal." } }),
            &["command"],
        ),
        tool(
            "read",
            "Read a text file, or list a folder. Long files come a part at a time.",
            json!({
                "path": { "type": "string", "description": "The file or folder, relative to the project folder." },
                "from_line": { "type": "integer", "description": "The first line to read, counted from 1. Leave out to start at the top." },
                "lines": { "type": "integer", "description": "How many lines to read. Leave out for the first few hundred." },
            }),
            &["path"],
        ),
        tool(
            "write",
            "Create a file, or replace everything in one, with the content given.",
            json!({
                "path": { "type": "string", "description": "The file, relative to the project folder." },
                "content": { "type": "string", "description": "The whole of what the file is to hold." },
            }),
            &["path", "content"],
        ),
        tool(
            "edit",
            "Change one place in a file: the text `old`, which must be in the file exactly once, becomes `new`.",
            json!({
                "path": { "type": "string", "description": "The file, relative to the project folder." },
                "old": { "type": "string", "description": "The text to replace, copied exactly from the file, with enough around it to be the only match." },
                "new": { "type": "string", "description": "What to put in its place." },
            }),
            &["path", "old", "new"],
        ),
    ]
}

/// Do `job` and say how it ended. Everything on the way is told through `outside`, beginning
/// with the worker being started and ending with it finishing.
pub async fn run(http: &Client, job: Job, outside: Outside) -> Done {
    let stop = outside.stop.clone();
    let time = job.limits.time;
    let mut worker = Worker {
        hands: Hands::new(
            http.clone(),
            &job,
            outside.events.clone(),
            outside.answers.clone(),
        ),
        job,
        messages: Vec::new(),
        steps: 0,
    };
    worker.hands.say(AgentEvent::SubagentStarted {
        id: worker.job.id.clone(),
        parent: None,
        role: worker.job.role.clone(),
        title: worker.job.title.clone(),
        task: Some(worker.job.task.clone()),
        model: Some(format!("{} (local)", worker.job.at.model)),
    });

    enum Ended {
        Itself(Done),
        Stopped,
        OutOfTime,
    }
    let ended = {
        let work = worker.work();
        tokio::pin!(work);
        tokio::select! {
            done = &mut work => Ended::Itself(done),
            () = stop.notified() => Ended::Stopped,
            () = tokio::time::sleep(time) => Ended::OutOfTime,
        }
    };
    let done = match ended {
        Ended::Itself(done) => done,
        Ended::Stopped => worker.cut_off("It was stopped before it had finished."),
        Ended::OutOfTime => worker.cut_off(&format!(
            "It was stopped after {} minutes, the longest a task may take, without having \
             finished.",
            time.as_secs() / 60
        )),
    };
    worker.hands.say(AgentEvent::SubagentFinished {
        id: worker.job.id.clone(),
        outcome: done.outcome,
    });
    done
}

struct Worker {
    hands: Hands,
    job: Job,
    /// The conversation with the model, as chat-completions messages.
    messages: Vec<Value>,
    steps: u32,
}

/// What a local model works with, whether it is a worker given one task or the lead of a
/// team: the model it asks, the four tools it acts with, and what may be done without asking.
/// What it does is told as events: under `parent` for a worker, as a sub-agent of the session;
/// with none for a lead, which is the session's own agent.
pub(super) struct Hands {
    pub http: Client,
    pub at: Endpoint,
    pub cwd: PathBuf,
    /// What it may do without asking.
    pub permission: PermissionMode,
    /// Where that is told when the person changes it while this is at work.
    pub repermitted: Option<watch::Receiver<PermissionMode>>,
    /// How hard it should think, in its server's words.
    pub effort: Option<String>,
    pub limits: Limits,
    /// Where what it does is told.
    pub events: mpsc::UnboundedSender<AgentEvent>,
    /// Where it leaves the questions it has for the person.
    pub answers: Answers,
    /// The sub-agent its events belong to: the worker's id. `None` for a lead.
    pub parent: Option<String>,
    /// What the names of its blocks of text and tool calls begin with. Unique in a session.
    pub prefix: String,
    /// What it was seen to do, a line each.
    pub did: Vec<String>,
    /// How many of the commands it ran ended in failure.
    pub failed: u32,
    /// How many tokens the model has read and written, when its server says.
    pub tokens: Option<u64>,
    /// The same, read and written apart.
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub tool_uses: u64,
    /// The tool servers the person set up, as far as they could be reached.
    pub servers: Servers,
    /// The folder of files the person attached, which it reads without asking.
    pub attachments: Option<PathBuf>,
    /// The model reads pictures: see [`Job::sees`].
    pub sees: bool,
    /// The pictures its calls gave back that it has not been shown yet, as data URLs, each
    /// with the tool it came from.
    pub pictures: Vec<(String, String)>,
    /// How many blocks of text and tool calls have been told, for giving each a name.
    blocks: u64,
    /// The question to the person that is waiting for its answer.
    asking: Option<String>,
    /// Its server refuses what is asked on the side, and is asked plainly from now on.
    plain: bool,
    /// Whether its server has been asked how much room it has given the model.
    fitted: bool,
}

impl Hands {
    fn new(
        http: Client,
        job: &Job,
        events: mpsc::UnboundedSender<AgentEvent>,
        answers: Answers,
    ) -> Self {
        let mut hands = Self::lead(
            http,
            job.at.clone(),
            job.cwd.clone(),
            job.permission,
            job.effort.clone(),
            job.limits,
            events,
            answers,
            job.id.clone(),
        );
        hands.parent = Some(job.id.clone());
        hands.attachments = job.attachments.clone();
        hands.sees = job.sees;
        hands
    }

    /// The hands of a lead: its events belong to nobody but itself.
    #[allow(clippy::too_many_arguments)]
    pub fn lead(
        http: Client,
        at: Endpoint,
        cwd: PathBuf,
        permission: PermissionMode,
        effort: Option<String>,
        limits: Limits,
        events: mpsc::UnboundedSender<AgentEvent>,
        answers: Answers,
        prefix: String,
    ) -> Self {
        Self {
            http,
            at,
            cwd,
            permission,
            repermitted: None,
            effort,
            limits,
            events,
            answers,
            parent: None,
            prefix,
            did: Vec::new(),
            failed: 0,
            tokens: None,
            tokens_in: 0,
            tokens_out: 0,
            tool_uses: 0,
            servers: Servers::default(),
            attachments: None,
            sees: false,
            pictures: Vec::new(),
            blocks: 0,
            asking: None,
            plain: false,
            fitted: false,
        }
    }

    pub fn say(&self, event: AgentEvent) {
        let _ = self.events.send(event);
    }

    pub fn name(&mut self, kind: &str) -> String {
        self.blocks += 1;
        format!("{}-{kind}{}", self.prefix, self.blocks)
    }

    /// Say what it is doing now: for a worker, as news of the sub-agent; for a lead, as its
    /// own activity.
    fn doing(&self, activity: String) {
        match &self.parent {
            Some(id) => self.say(AgentEvent::SubagentProgress {
                id: id.clone(),
                activity: Some(activity),
                model: None,
                tokens: None,
                tool_uses: Some(self.tool_uses),
            }),
            None => self.say(AgentEvent::Activity(Some(activity))),
        }
    }

    /// A question to the person that is waiting, withdrawn: the work it was for has stopped.
    pub fn withdraw(&mut self) {
        if let Some(request) = self.asking.take() {
            self.answers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&request);
            self.say(AgentEvent::PermissionCancelled { id: request });
        }
    }

    /// Now that its server has the model loaded: how much room was it given? Asked once. The
    /// tools of the person's servers are fitted into what it was given. If that leaves the
    /// model to look them up where it was offered them all, what `messages` begin with, which
    /// told it of them, is changed to say so.
    pub async fn fit(&mut self, messages: &mut [Value]) {
        if !std::mem::replace(&mut self.fitted, true)
            && let Some(tokens) = super::find::room_of(&self.http, &self.at).await
        {
            self.limits = self.limits.fitted(tokens);
            let before = self.servers.told();
            self.servers.fit(self.limits.room);
            if let (Some(before), Some(after)) = (before, self.servers.told())
                && let Some(first) = messages.first_mut()
                && let Some(told) = first["content"]
                    .as_str()
                    .map(|told| told.replace(&before, &after))
            {
                first["content"] = told.into();
            }
        }
    }

    /// The tools the model is offered: its own four, and those of the person's servers, or the
    /// tool it looks those up with and the ones it found.
    pub fn tools(&self) -> Vec<Value> {
        let mut tools = tool_definitions();
        tools.extend(self.computer());
        tools.extend(self.servers.tools().iter().cloned());
        tools
    }

    /// The computer, as a tool definition, for a model that reads pictures, when this copy of
    /// Arbor can use the computer at all.
    pub fn computer(&self) -> Option<Value> {
        #[cfg(feature = "computer")]
        if self.sees {
            return Some(served::definition(
                arbor_computer::NAME,
                arbor_computer::DESCRIPTION,
                &arbor_computer::schema(),
            ));
        }
        None
    }

    /// Ask the model what comes next, telling what it says as it says it. `Err` says why there
    /// is no answer, for whoever handed the task over.
    pub async fn ask(&mut self, messages: &[Value], tools: &[Value]) -> Result<Reply, String> {
        let (said, thought) = (self.name("m"), self.name("r"));
        let (events, parent) = (self.events.clone(), self.parent.clone());
        let mut heard = {
            let (said, thought) = (said.clone(), thought.clone());
            move |piece: Piece<'_>| {
                let (item, kind, text) = match piece {
                    Piece::Text(text) => (&said, TextKind::Assistant, text),
                    Piece::Reasoning(text) => (&thought, TextKind::Reasoning, text),
                };
                let _ = events.send(AgentEvent::TextDelta {
                    item: item.clone(),
                    kind,
                    text: text.to_owned(),
                    parent: parent.clone(),
                });
            }
        };
        match &self.parent {
            Some(id) => self.say(AgentEvent::SubagentProgress {
                id: id.clone(),
                activity: Some("Thinking".to_owned()),
                model: None,
                tokens: None,
                tool_uses: None,
            }),
            None => self.say(AgentEvent::Activity(Some("Thinking".to_owned()))),
        }
        let ask = Ask {
            messages,
            tools,
            most_tokens: self.limits.reply_tokens,
            effort: self.effort.as_deref(),
            plain: self.plain,
        };
        let within = self.limits.answer_time;
        // No more requests at once than its server is to be sent, whoever else is asking.
        let _place = chat::place(&self.at).await;
        let answered = tokio::time::timeout(
            within,
            chat::complete(&self.http, &self.at, ask, &mut heard),
        )
        .await;
        let reply = match answered {
            Ok(Ok(reply)) => reply,
            Ok(Err(failure)) if failure.no_tools() && !tools.is_empty() => {
                return Err(format!(
                    "Its server says this model cannot be given tools ({}), so it cannot work in \
                     the folder.",
                    failure.message
                ));
            }
            Ok(Err(failure)) => return Err(format!("The model could not be asked. {failure}")),
            Err(_) => {
                return Err(format!(
                    "It took more than {} minutes over one answer and was stopped. On this \
                     computer the model is too slow for this task, or it thinks at great length \
                     before it answers.",
                    within.as_secs() / 60
                ));
            }
        };
        self.plain |= reply.plain;
        // Each block whole, in place of the pieces it arrived in.
        for (item, kind, text) in [
            (thought, TextKind::Reasoning, &reply.reasoning),
            (said, TextKind::Assistant, &reply.text),
        ] {
            if !text.trim().is_empty() {
                self.say(AgentEvent::Text {
                    item,
                    kind,
                    text: text.trim().to_owned(),
                    parent: self.parent.clone(),
                });
            }
        }
        if reply.tokens_in.is_some() || reply.tokens_out.is_some() {
            let used = reply.tokens_in.unwrap_or(0) + reply.tokens_out.unwrap_or(0);
            self.tokens = Some(self.tokens.unwrap_or(0) + used);
            self.tokens_in += reply.tokens_in.unwrap_or(0);
            self.tokens_out += reply.tokens_out.unwrap_or(0);
        }
        match &self.parent {
            Some(id) => self.say(AgentEvent::SubagentProgress {
                id: id.clone(),
                activity: None,
                model: None,
                tokens: self.tokens,
                tool_uses: Some(self.tool_uses),
            }),
            None => self.say(AgentEvent::Activity(None)),
        }
        Ok(reply)
    }

    /// Do one thing the model asked for, and return what it is told came of it, and whether
    /// that is a mistake of its own making: something it could put right.
    pub async fn call(&mut self, tool: &str, arguments: &str) -> (String, bool) {
        #[cfg(feature = "computer")]
        if self.sees && tool.trim() == arbor_computer::NAME {
            return self.use_computer(arguments).await;
        }
        // Looking up the tools of the person's servers. Some other name for it will do too,
        // unless one of their tools goes by that name. A tool of theirs called `find_tools`
        // itself is reached by the name it is offered under, `mcp__server__find_tools`.
        if !self.servers.is_empty()
            && (tool.trim() == served::FIND
                || (served::means_find(tool) && self.servers.find(tool, true).is_none()))
        {
            return self.look_up(arguments);
        }
        // One of the person's servers' tools. A name a little wrong is taken for the one it
        // can only mean, unless it is the name of one of its own.
        if let Some(found) = self.servers.find(tool, !OWN_TOOLS.contains(&tool)) {
            return self.call_server(found, arguments).await;
        }
        let id = self.name("t");
        self.tool_uses += 1;
        let action = match understood(tool, arguments) {
            Ok(action) => action,
            Err(why) => {
                let why = if self.servers.is_empty() || OWN_TOOLS.contains(&tool) {
                    why
                } else {
                    no_such_tool(tool, &self.servers)
                };
                // Shown as what it was, so that the person sees the model fumble.
                self.say(AgentEvent::ToolCall {
                    id: id.clone(),
                    name: tool.to_owned(),
                    summary: one_line(arguments, 120),
                    input: Value::Null,
                    parent: self.parent.clone(),
                });
                self.say(AgentEvent::ToolResult {
                    id,
                    output: why.clone(),
                    is_error: true,
                });
                return (why, true);
            }
        };
        let (name, summary, input) = match &action {
            Action::Run { command } => (
                "Bash",
                one_line(command, 200),
                json!({ "command": command }),
            ),
            Action::Read { path, .. } => ("Read", path.clone(), json!({ "file_path": path })),
            Action::Write { path, content } => (
                "Write",
                path.clone(),
                json!({ "file_path": path, "content": content }),
            ),
            Action::Edit { path, old, new } => (
                "Edit",
                path.clone(),
                json!({ "file_path": path, "old_string": old, "new_string": new }),
            ),
        };
        self.say(AgentEvent::ToolCall {
            id: id.clone(),
            name: name.to_owned(),
            summary: summary.clone(),
            input,
            parent: self.parent.clone(),
        });
        self.doing(match &action {
            Action::Run { .. } => format!("Running {}", one_line(&summary, 60)),
            Action::Read { .. } => format!("Reading {summary}"),
            Action::Write { .. } => format!("Writing {summary}"),
            Action::Edit { .. } => format!("Editing {summary}"),
        });

        // Whether it failed, and whether through a mistake of its own: a file that is not
        // there, text that does not match. Being refused is no mistake, and neither is a
        // command that ends in failure, which is as often as not what it was run to find out.
        let mut mistaken = !matches!(action, Action::Run { .. });
        let (output, failed) = match self.leave_for(&action) {
            Leave::Go => self.act(action).await,
            Leave::Refused(why) => {
                mistaken = false;
                (why.to_owned(), true)
            }
            Leave::Ask => {
                let detail = match &action {
                    Action::Run { command } => command.clone(),
                    Action::Read { path, .. } => {
                        format!("Read {path}, which is outside the feature's folder")
                    }
                    Action::Write { path, content } => {
                        format!("Write {path} ({} lines)", content.lines().count())
                    }
                    Action::Edit { path, old, new } => format!("Edit {path}\n- {old}\n+ {new}"),
                };
                if self.allowed(&id, name, &summary, &detail).await {
                    self.act(action).await
                } else {
                    mistaken = false;
                    (NOT_ALLOWED.to_owned(), true)
                }
            }
        };
        self.say(AgentEvent::ToolResult {
            id,
            output: output.clone(),
            is_error: failed,
        });
        (output, failed && mistaken)
    }

    /// Look up the tools of the person's servers that answer to what the model asks in
    /// `arguments`. It only reads, so the person is never asked about it.
    fn look_up(&mut self, arguments: &str) -> (String, bool) {
        let id = self.name("t");
        self.tool_uses += 1;
        let query = match serde_json::from_str::<Value>(arguments.trim()) {
            Ok(Value::Object(given)) => ["query", "q", "text", "search", "name", "keywords"]
                .iter()
                .find_map(|name| given.get(*name).and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned(),
            Ok(Value::String(query)) => query,
            _ => arguments.to_owned(),
        };
        let query = query.trim().to_owned();
        self.say(AgentEvent::ToolCall {
            id: id.clone(),
            name: served::FIND.to_owned(),
            summary: one_line(&query, 120),
            input: json!({ "query": query }),
            parent: self.parent.clone(),
        });
        self.doing(if query.is_empty() {
            "Looking for tools".to_owned()
        } else {
            format!("Looking for tools: {}", one_line(&query, 60))
        });
        let output = self.servers.look_up(&query);
        self.did.push(format!("looked for tools: `{query}`"));
        self.say(AgentEvent::ToolResult {
            id,
            output: output.clone(),
            is_error: false,
        });
        (output, false)
    }

    /// Call a tool of one of the person's servers, as `found`, with the model's `arguments`.
    /// Returns what the model is told, and whether that is a mistake of its own: arguments it
    /// got wrong. What the server says went wrong is not, nor is being refused.
    async fn call_server(&mut self, found: Found, arguments: &str) -> (String, bool) {
        let id = self.name("t");
        self.tool_uses += 1;
        let input = match serde_json::from_str::<Value>(arguments.trim()) {
            Ok(input @ Value::Object(_)) => input,
            // No arguments at all is how some models call a tool that needs none.
            _ if arguments.trim().is_empty() => json!({}),
            _ => {
                let why = format!(
                    "The arguments to `{}` were not a JSON object, so nothing was done. Call the \
                     tool again.",
                    found.name
                );
                self.say(AgentEvent::ToolCall {
                    id: id.clone(),
                    name: found.name,
                    summary: one_line(arguments, 120),
                    input: Value::Null,
                    parent: self.parent.clone(),
                });
                self.say(AgentEvent::ToolResult {
                    id,
                    output: why.clone(),
                    is_error: true,
                });
                return (why, true);
            }
        };
        let summary = one_line(&input.to_string(), 120);
        self.say(AgentEvent::ToolCall {
            id: id.clone(),
            name: found.name.clone(),
            summary: summary.clone(),
            input: input.clone(),
            parent: self.parent.clone(),
        });
        self.doing(format!("Calling {}: {}", found.server, found.tool));
        let goes = self.permission() == PermissionMode::Bypass || !found.asks_first;
        let detail = serde_json::to_string_pretty(&input).unwrap_or_default();
        let (output, failed) = if goes || self.allowed(&id, &found.name, &summary, &detail).await {
            let mut shown = Vec::new();
            let (output, failed) = self
                .servers
                .call(found.at, input, self.sees.then_some(&mut shown))
                .await;
            self.pictures
                .extend(shown.into_iter().map(|url| (found.name.clone(), url)));
            self.did.push(format!(
                "called `{}` of `{}`{}",
                found.tool,
                found.server,
                if failed { ": it failed" } else { "" }
            ));
            (shortened(&output, self.limits.output_shown()), failed)
        } else {
            (NOT_ALLOWED.to_owned(), true)
        };
        self.say(AgentEvent::ToolResult {
            id,
            output: output.clone(),
            is_error: failed,
        });
        (output, false)
    }

    /// Use the computer as the model asks in `arguments`: one action, then a look at the
    /// screen, which it is shown after the results of all its calls. It goes ahead as a command
    /// that changes things would: only when the feature lets everything through, or the person
    /// says yes.
    #[cfg(feature = "computer")]
    async fn use_computer(&mut self, arguments: &str) -> (String, bool) {
        use arbor_computer::NAME;
        let id = self.name("t");
        self.tool_uses += 1;
        let input = match serde_json::from_str::<Value>(arguments.trim()) {
            Ok(input @ Value::Object(_)) => input,
            _ => {
                let why = format!(
                    "The arguments to `{NAME}` were not a JSON object, so nothing was done. Call \
                     the tool again."
                );
                self.say(AgentEvent::ToolCall {
                    id: id.clone(),
                    name: NAME.to_owned(),
                    summary: one_line(arguments, 120),
                    input: Value::Null,
                    parent: self.parent.clone(),
                });
                self.say(AgentEvent::ToolResult {
                    id,
                    output: why.clone(),
                    is_error: true,
                });
                return (why, true);
            }
        };
        let summary = one_line(&input.to_string(), 120);
        self.say(AgentEvent::ToolCall {
            id: id.clone(),
            name: NAME.to_owned(),
            summary: summary.clone(),
            input: input.clone(),
            parent: self.parent.clone(),
        });
        let action = input["action"].as_str().unwrap_or_default().to_owned();
        self.doing(format!("Using the computer: {}", one_line(&action, 40)));
        let (output, failed) = match self.permission() {
            PermissionMode::Plan => (
                "This is not allowed here: the feature is set to change nothing, and the \
                 computer is not used."
                    .to_owned(),
                true,
            ),
            mode => {
                let detail = serde_json::to_string_pretty(&input).unwrap_or_default();
                if mode == PermissionMode::Bypass
                    || self.allowed(&id, NAME, &summary, &detail).await
                {
                    let done = tokio::task::spawn_blocking(move || arbor_computer::run(&input))
                        .await
                        .unwrap_or_else(|_| Err("The computer could not be used.".to_owned()));
                    self.did.push(format!(
                        "used the computer: {}{}",
                        one_line(&action, 40),
                        if done.is_err() { ": it failed" } else { "" }
                    ));
                    match done {
                        Ok(shot) => {
                            let png = crate::oauth::base64(&shot.png, crate::oauth::STANDARD);
                            self.pictures
                                .push((NAME.to_owned(), format!("data:image/png;base64,{png}")));
                            (shot.told(), false)
                        }
                        Err(why) => (why, true),
                    }
                } else {
                    (NOT_ALLOWED.to_owned(), true)
                }
            }
        };
        self.say(AgentEvent::ToolResult {
            id,
            output: output.clone(),
            is_error: failed,
        });
        (output, false)
    }

    /// What it may do without asking, as that stands now.
    fn permission(&self) -> PermissionMode {
        match &self.repermitted {
            Some(now) => *now.borrow(),
            None => self.permission,
        }
    }

    /// Whether `action` may go ahead under the feature's permission setting.
    fn leave_for(&self, action: &Action) -> Leave {
        let within = |path: &str| place(&self.cwd, path).is_ok_and(|(_, within)| within);
        match (self.permission(), action) {
            (PermissionMode::Bypass, _) => Leave::Go,
            (_, Action::Run { command }) if only_looks(command) => Leave::Go,
            (_, Action::Read { path, .. }) if within(path) => Leave::Go,
            // A file the person attached: they handed it over to be read.
            (_, Action::Read { path, .. })
                if self
                    .attachments
                    .as_deref()
                    .is_some_and(|folder| crate::images::is_kept(folder, path.trim())) =>
            {
                Leave::Go
            }
            (PermissionMode::Plan, Action::Read { .. }) => Leave::Ask,
            (PermissionMode::Plan, _) => Leave::Refused(
                "This is not allowed here: the feature is set to change nothing. Only looking is.",
            ),
            (
                PermissionMode::AcceptEdits,
                Action::Write { path, .. } | Action::Edit { path, .. },
            ) if within(path) => Leave::Go,
            _ => Leave::Ask,
        }
    }

    /// Ask the person, and wait for the answer. No answer is a no.
    async fn allowed(&mut self, tool_call: &str, tool: &str, summary: &str, detail: &str) -> bool {
        let request = format!("{tool_call}-ask");
        let (answer, answered) = oneshot::channel();
        self.answers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(request.clone(), answer);
        self.asking = Some(request.clone());
        self.say(AgentEvent::PermissionRequest(PermissionRequest {
            id: request,
            tool: tool.to_owned(),
            tool_call_id: Some(tool_call.to_owned()),
            summary: summary.to_owned(),
            detail: detail.to_owned(),
        }));
        let allowed = answered.await.unwrap_or(false);
        self.asking = None;
        allowed
    }

    /// Do it. Returns what the model is told, and whether that is a failure.
    async fn act(&mut self, action: Action) -> (String, bool) {
        match action {
            Action::Run { command } => {
                let ran = run_command(&command, &self.cwd, self.limits.command_time).await;
                let how = match &ran.ended {
                    Ended::Exit(code) => format!("exit {code}"),
                    Ended::Signal => "ended by a signal".to_owned(),
                    Ended::TimedOut(seconds) => {
                        format!("stopped after {seconds} s without finishing")
                    }
                    Ended::NotStarted(_) => "could not be started".to_owned(),
                };
                self.did
                    .push(format!("ran `{}`: {how}", one_line(&command, 160)));
                let failed = ran.ended != Ended::Exit(0);
                self.failed += u32::from(failed);
                (ran.told(self.limits.output_shown()), failed)
            }
            Action::Read {
                path,
                from_line,
                lines,
            } => {
                match read_file(&self.cwd, &path, from_line, lines, self.limits.file_shown()).await
                {
                    Ok(text) => (text, false),
                    Err(why) => (why, true),
                }
            }
            Action::Write { path, content } => match write_file(&self.cwd, &path, &content).await {
                Ok(told) => {
                    self.did
                        .push(format!("wrote {path} ({} lines)", content.lines().count()));
                    (told, false)
                }
                Err(why) => (why, true),
            },
            Action::Edit { path, old, new } => {
                match edit_file(&self.cwd, &path, &old, &new).await {
                    Ok(told) => {
                        self.did.push(format!("edited {path}"));
                        (told, false)
                    }
                    Err(why) => (why, true),
                }
            }
        }
    }
}

impl Worker {
    fn done(&self, outcome: SubagentOutcome, report: impl Into<String>) -> Done {
        Done {
            outcome,
            report: report.into(),
            did: self.hands.did.clone(),
            failed: self.hands.failed,
            steps: self.steps,
            of_steps: self.job.limits.steps,
        }
    }

    /// Stopped from outside in the middle of something: a question it had for the person is
    /// withdrawn, and whatever it was running went when the work was dropped.
    fn cut_off(&mut self, why: &str) -> Done {
        self.hands.withdraw();
        self.done(SubagentOutcome::Stopped, why)
    }

    async fn work(&mut self) -> Done {
        // The person's tool servers, reached before anything else, and what to say of any it
        // goes without.
        let mut problems = self.job.without.clone();
        if !self.job.servers.is_empty() {
            self.hands.doing("Reaching its tool servers".to_owned());
            let (servers, unreached) = Servers::connect(
                &self.hands.http,
                &self.job.servers,
                &self.job.cwd,
                self.hands.limits.room,
            )
            .await;
            self.hands.servers = servers;
            problems.extend(unreached);
        }
        for problem in problems {
            self.hands.say(AgentEvent::Notice {
                level: NoticeLevel::Warn,
                text: problem,
            });
        }
        let servers = self.hands.servers.told();
        self.messages = vec![
            json!({
                "role": "system",
                "content": standing(&self.job.cwd, self.job.instructions.as_deref(), servers.as_deref()),
            }),
            json!({ "role": "user", "content": self.job.task }),
        ];
        // The call the model made last, and how many times running it has made it.
        let mut repeated = (String::new(), 0u32);
        let mut said_nothing = false;
        // Whether the last thing it did was a mistake, and whether it has been told that
        // stopping there will not do.
        let (mut last_failed, mut sent_back) = (false, false);
        loop {
            if self.steps >= self.job.limits.steps {
                return self.out_of_steps().await;
            }
            self.steps += 1;
            let tools = self.hands.tools();
            let reply = match self.hands.ask(&self.messages, &tools).await {
                Ok(reply) => reply,
                Err(why) => return self.done(SubagentOutcome::Failed, why),
            };
            self.hands.fit(&mut self.messages).await;
            self.messages.push(as_message(&reply));
            if reply.calls.is_empty() {
                let said = reply.text.trim();
                // Stopping straight after a mistake of its own, without owning to it, is how
                // a small model leaves a task half done. It is sent back once.
                if !said.is_empty() && last_failed && !sent_back && !said.starts_with("Needs more:")
                {
                    sent_back = true;
                    self.messages.push(json!({
                        "role": "user",
                        "content": "Your last tool call did not work, so the task may not be \
                                    done. If you can put it right, do so now with your tools. \
                                    If the task is done all the same, reply with your report. \
                                    If you cannot do it, reply with a report that begins \
                                    \"Needs more:\" and says what did not work.",
                    }));
                    continue;
                }
                if !said.is_empty() {
                    return self.done(SubagentOutcome::Completed, said);
                }
                // Thinking that ran into the limit, or a model with nothing to say for itself.
                if said_nothing {
                    return self.done(
                        SubagentOutcome::Failed,
                        "It answered with nothing, twice. It may have run out of room while thinking.",
                    );
                }
                said_nothing = true;
                self.messages.push(json!({
                    "role": "user",
                    "content": NOTHING_SAID,
                }));
                continue;
            }
            for call in &reply.calls {
                let this = format!("{} {}", call.name, call.arguments);
                if this == repeated.0 {
                    repeated.1 += 1;
                } else {
                    repeated = (this, 1);
                }
                if repeated.1 > MOST_REPEATS {
                    return self.done(
                        SubagentOutcome::Failed,
                        format!(
                            "It made the same call {} times running and was stopped: it is \
                             going round in circles.",
                            repeated.1
                        ),
                    );
                }
                let (mut result, failed) = self.hands.call(&call.name, &call.arguments).await;
                last_failed = failed;
                if repeated.1 == MOST_REPEATS {
                    result.push_str(REPEATED);
                }
                self.messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "name": call.name,
                    "content": result,
                }));
            }
            show(&mut self.messages, std::mem::take(&mut self.hands.pictures));
            make_room(&mut self.messages, self.hands.limits.room);
        }
    }

    /// The steps are used up: the model is asked once more, with no tools, for where it got to.
    async fn out_of_steps(&mut self) -> Done {
        self.messages.push(json!({
            "role": "user",
            "content": "You have used all the steps you are given. Call no more tools. Reply now \
                        with your report: what is done, what is not, and what you found.",
        }));
        let said = match self.hands.ask(&self.messages, &[]).await {
            Ok(reply) => reply.text.trim().to_owned(),
            Err(_) => String::new(),
        };
        let steps = self.job.limits.steps;
        let report = if said.is_empty() {
            format!(
                "It used all {steps} of its steps without finishing, and said nothing of where it got to."
            )
        } else {
            format!(
                "It used all {steps} of its steps without finishing. Where it says it got to:\n\n{said}"
            )
        };
        self.done(SubagentOutcome::Stopped, report)
    }
}

/// What the model is told when the person said no.
const NOT_ALLOWED: &str = "The person did not allow this. Do not try it another way: go on \
     without it, or report that it could not be done.";

/// Every name the model's own tools are known by, the ones models reach for included.
const OWN_TOOLS: [&str; 11] = [
    "run",
    "bash",
    "shell",
    "run_command",
    "read",
    "read_file",
    "write",
    "write_file",
    "edit",
    "edit_file",
    "replace",
];

/// What a model that called `tool`, which there is none of, is told when it has the tools of
/// the person's `servers` besides its own.
fn no_such_tool(tool: &str, servers: &Servers) -> String {
    if servers.looked_up() {
        return format!(
            "There is no tool named `{tool}`. Your own tools are `run`, `read`, `write` and \
             `edit`. To find a tool of the person's tool servers, call `{}` with a few words \
             on what you need.",
            served::FIND
        );
    }
    let theirs = servers.tools();
    let names: Vec<String> = theirs
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .take(8)
        .map(|name| format!("`{name}`"))
        .collect();
    let more = if theirs.len() > names.len() {
        ", …"
    } else {
        ""
    };
    format!(
        "There is no tool named `{tool}`. Your own tools are `run`, `read`, `write` and `edit`. \
         The others are from tool servers, and their names begin with `{}`: {}{more}. Use a \
         name exactly as it is given.",
        served::PREFIX,
        names.join(", ")
    )
}

/// What a model that answered with nothing is told.
pub(super) const NOTHING_SAID: &str =
    "You answered with nothing. Call a tool, or reply with your report.";
/// What is added to the result of a call the model has made again and again.
pub(super) const REPEATED: &str = "\n\nYou have made this exact call several times. Calling it \
     again changes nothing. Do something else, or reply with your report.";

/// What the model asked to be done, once its arguments have been understood.
enum Action {
    Run {
        command: String,
    },
    Read {
        path: String,
        from_line: usize,
        lines: usize,
    },
    Write {
        path: String,
        content: String,
    },
    Edit {
        path: String,
        old: String,
        new: String,
    },
}

/// Whether something may go ahead.
#[derive(Debug, PartialEq, Eq)]
enum Leave {
    Go,
    /// The person is asked first.
    Ask,
    /// Not at all, and why.
    Refused(&'static str),
}

/// What the model said, as the message that goes back into the conversation.
pub(super) fn as_message(reply: &Reply) -> Value {
    let mut message = json!({ "role": "assistant", "content": reply.text });
    if !reply.calls.is_empty() {
        let calls: Vec<Value> = reply
            .calls
            .iter()
            .map(|call| {
                // What goes back has to be sound, whatever the model wrote: a server that
                // cannot read the conversation refuses all of it.
                let arguments = match serde_json::from_str::<Value>(&call.arguments) {
                    Ok(Value::Object(_)) => call.arguments.clone(),
                    _ => "{}".to_owned(),
                };
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": { "name": call.name, "arguments": arguments },
                })
            })
            .collect();
        message["tool_calls"] = calls.into();
    }
    message
}

/// Make of a tool call what it asks for, or say what is wrong with it in words the model can
/// act on.
fn understood(tool: &str, arguments: &str) -> Result<Action, String> {
    let given: Value = match serde_json::from_str(arguments.trim()) {
        Ok(given @ Value::Object(_)) => given,
        // No arguments at all is how some models call a tool that needs none.
        _ if arguments.trim().is_empty() => json!({}),
        _ => {
            return Err(format!(
                "The arguments to `{tool}` were not a JSON object, so nothing was done. They may \
                 have been cut off for being too long: for a large file, write it in parts or \
                 change it with `edit`. Call the tool again."
            ));
        }
    };
    // The names the tools give their arguments, and the ones models reach for instead.
    let text = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| given[*name].as_str())
            .map(str::to_owned)
    };
    let number = |names: &[&str]| {
        names.iter().find_map(|name| match &given[*name] {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => text.trim().parse().ok(),
            _ => None,
        })
    };
    let needs =
        |what: &str| format!("`{tool}` needs `{what}`. Nothing was done. Call it again with it.");
    let path =
        || text(&["path", "file_path", "file", "filename"]).filter(|path| !path.trim().is_empty());
    match tool {
        "run" | "bash" | "shell" | "run_command" => {
            let command = text(&["command", "cmd"]).filter(|command| !command.trim().is_empty());
            Ok(Action::Run {
                command: command.ok_or_else(|| needs("command"))?,
            })
        }
        "read" | "read_file" => Ok(Action::Read {
            path: path().ok_or_else(|| needs("path"))?,
            from_line: number(&["from_line", "start_line", "offset"])
                .unwrap_or(1)
                .max(1) as usize,
            lines: number(&["lines", "limit"])
                .map_or(LINES_SHOWN, |lines| (lines as usize).clamp(1, MOST_LINES)),
        }),
        "write" | "write_file" => Ok(Action::Write {
            path: path().ok_or_else(|| needs("path"))?,
            content: text(&["content", "contents", "text"]).ok_or_else(|| needs("content"))?,
        }),
        "edit" | "edit_file" | "replace" => {
            let old = text(&["old", "old_string", "old_text"]).filter(|old| !old.is_empty());
            Ok(Action::Edit {
                path: path().ok_or_else(|| needs("path"))?,
                old: old.ok_or_else(|| needs("old"))?,
                new: text(&["new", "new_string", "new_text"]).ok_or_else(|| needs("new"))?,
            })
        }
        other => Err(format!(
            "There is no tool named `{other}`. The tools are `run`, `read`, `write` and `edit`."
        )),
    }
}

/// `text` on one line, and no longer than `most` characters.
pub(super) fn one_line(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let kept: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// How much of the conversation `message` takes up, in characters.
pub(super) fn size(message: &Value) -> usize {
    let said = match &message["content"] {
        Value::String(said) => said.len(),
        // Words and pictures: a picture takes what the model reads it as.
        Value::Array(parts) => parts
            .iter()
            .map(|part| match part["type"].as_str() {
                Some("image_url") => PICTURE_ROOM,
                _ => part["text"].as_str().map_or(0, str::len),
            })
            .sum(),
        _ => 0,
    };
    said + message
        .get("tool_calls")
        .map_or(0, |calls| calls.to_string().len())
}

/// Show the model the pictures its last calls gave back, `(tool, data URL)` each. They go after
/// the results of all those calls, since a server wants every result straight after the answer
/// that made the calls. Only the newest few pictures of the conversation stay; the older ones
/// are left out, to save room.
pub(super) fn show(messages: &mut Vec<Value>, pictures: Vec<(String, String)>) {
    if pictures.is_empty() {
        return;
    }
    for (tool, url) in pictures {
        messages.push(json!({
            "role": "user",
            "content": [
                { "type": "text", "text": format!("The picture `{tool}` gave back:") },
                { "type": "image_url", "image_url": { "url": url } },
            ],
        }));
    }
    let older = messages
        .iter_mut()
        .rev()
        .filter_map(|message| message["content"].as_array_mut())
        .flat_map(|parts| parts.iter_mut().rev())
        .filter(|part| part["type"] == "image_url")
        .skip(PICTURES_KEPT);
    for part in older {
        *part = json!({ "type": "text", "text": PICTURE_LEFT_OUT });
    }
}

/// Leave old output out of `messages` until they fit in `room` characters. The task itself and
/// the last few exchanges are always kept: what the model is doing now depends on them.
pub(super) fn make_room(messages: &mut [Value], room: usize) {
    const LEFT_OUT: &str = "[Left out to save room. Run it again if you still need it.]";
    let mut total: usize = messages.iter().map(size).sum();
    let recent = messages.len().saturating_sub(6);
    for message in messages.iter_mut().take(recent) {
        if total <= room {
            return;
        }
        let long = message["content"]
            .as_str()
            .is_some_and(|said| said.len() > LEFT_OUT.len() * 2);
        if message["role"] == "tool" && long {
            total -= size(message) - LEFT_OUT.len();
            message["content"] = LEFT_OUT.into();
        }
    }
}

/// Whether a command does nothing but look: such a command is run without asking, in a feature
/// that is otherwise asked about every command.
///
/// Read the strict way round. A command passes only if it is made of nothing but programs
/// known to change nothing, in forms known to change nothing, joined by pipes, and looking
/// nowhere outside the folder. Anything this cannot be sure of it does not pass, and the
/// person is asked: a variable, a redirection, a second command after `;` or `&&`, a path
/// that begins at the root or at home.
pub fn only_looks(command: &str) -> bool {
    let Some(parts) = taken_apart(command) else {
        return false;
    };
    parts.iter().all(|words| {
        let Some((program, arguments)) = words.split_first() else {
            return false;
        };
        // Wherever it looks, it looks within the folder.
        let leaves = |word: &String| {
            word.starts_with('/')
                || word.starts_with('~')
                || word.split('/').any(|part| part == "..")
        };
        if arguments.iter().any(leaves) {
            return false;
        }
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let has = |flags: &[&str]| has_flag(&arguments, flags);
        match program.as_str() {
            "ls" | "cat" | "head" | "tail" | "wc" | "pwd" | "which" | "file" | "stat" | "du"
            | "df" | "basename" | "dirname" | "realpath" | "nl" | "cut" | "diff" | "echo"
            | "true" => true,
            "grep" | "egrep" | "fgrep" => true,
            "rg" => !has(&["--pre", "--pre-glob", "--hostname-bin"]),
            "sort" => {
                !has(&["--output", "--compress-program"])
                    && !arguments.iter().any(|a| a.starts_with("-o"))
            }
            "find" => !has(&[
                "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fls", "-fprint", "-fprint0",
                "-fprintf",
            ]),
            "git" => git_only_looks(&arguments),
            _ => false,
        }
    })
}

/// Whether any of `arguments` is one of `flags`, alone or with `=` and a value after it.
fn has_flag(arguments: &[&str], flags: &[&str]) -> bool {
    arguments.iter().any(|argument| {
        flags.iter().any(|flag| {
            argument == flag
                || argument
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
        })
    })
}

/// A command as the words of each program in it, the programs being joined by pipes. Quotes
/// are followed, so that what is inside them is one word whatever it holds. `None` for
/// anything that is more than that, or that cannot be followed with certainty.
fn taken_apart(command: &str) -> Option<Vec<Vec<String>>> {
    // What a shell would put something else in place of, quoted or not.
    if command.contains(['$', '`', '\\', '\n', '\r']) {
        return None;
    }
    let mut parts = vec![Vec::new()];
    let mut word = String::new();
    // Whether a word is under way, which an empty pair of quotes is too.
    let mut begun = false;
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                begun = true;
            }
            (None, c) if c.is_whitespace() || c == '|' => {
                if std::mem::take(&mut begun) {
                    parts.last_mut()?.push(std::mem::take(&mut word));
                }
                if c == '|' {
                    // Two in a row is "or": a second command.
                    if parts.last()?.is_empty() {
                        return None;
                    }
                    parts.push(Vec::new());
                }
            }
            // What chains commands, sends output somewhere, or starts one inside another.
            (None, ';' | '&' | '>' | '<' | '(' | ')' | '{' | '}' | '!' | '#') => return None,
            (None, c) => {
                word.push(c);
                begun = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if begun {
        parts.last_mut()?.push(word);
    }
    parts.iter().all(|words| !words.is_empty()).then_some(parts)
}

/// Whether `git` with these arguments changes nothing: not the files, not the repository, and
/// not what is on the remote.
fn git_only_looks(arguments: &[&str]) -> bool {
    let mut arguments = arguments.iter().copied().peekable();
    // What may stand before the subcommand. Anything else there could change how git behaves.
    while let Some(option) = arguments
        .peek()
        .copied()
        .filter(|word| word.starts_with('-'))
    {
        arguments.next();
        match option {
            "--no-pager" | "--no-optional-locks" => {}
            "-C" => {
                if arguments.next().is_none() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    let Some(subcommand) = arguments.next() else {
        return false;
    };
    let rest: Vec<&str> = arguments.collect();
    let has = |flags: &[&str]| has_flag(&rest, flags);
    // Every one of these can be told to write its output to a file.
    if has(&[
        "--output",
        "-o",
        "--open-files-in-pager",
        "-O",
        "--ext-diff",
        "--textconv",
    ]) {
        return false;
    }
    let only_flags = |allowed: &[&str]| rest.iter().all(|argument| allowed.contains(argument));
    match subcommand {
        "status" | "log" | "diff" | "show" | "blame" | "shortlog" | "describe" | "rev-parse"
        | "rev-list" | "ls-files" | "ls-tree" | "cat-file" | "merge-base" | "show-ref"
        | "for-each-ref" | "name-rev" | "whatchanged" | "grep" | "count-objects" => true,
        // Listing only: given a name, these make or move something.
        "branch" => only_flags(&[
            "-a",
            "-r",
            "-v",
            "-vv",
            "--all",
            "--remotes",
            "--list",
            "--show-current",
            "--verbose",
        ]),
        "tag" => only_flags(&["-l", "--list", "-n"]),
        "remote" => {
            only_flags(&["-v", "--verbose"])
                || rest.first() == Some(&"get-url")
                || rest.first() == Some(&"show")
        }
        "stash" => matches!(rest.first(), Some(&"list" | &"show")),
        "config" => matches!(
            rest.first(),
            Some(&"--get" | &"--list" | &"-l" | &"--get-all")
        ),
        "reflog" => rest.is_empty() || rest.first() == Some(&"show"),
        _ => false,
    }
}

/// Where `path` is, as the model wrote it: relative to `cwd` unless it says otherwise. Also
/// says whether that is within `cwd`, with links followed, since a link can lead out of it.
fn place(cwd: &Path, path: &str) -> Result<(PathBuf, bool), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Give a path.".to_owned());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let joined = match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => cwd.join(path),
    };
    // Without the `.` and `..` in it, taken as written.
    let mut plain = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            other => plain.push(other),
        }
    }
    // What is there already is followed through any links; the rest does not exist yet, and
    // is under it.
    let real_cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_owned());
    let mut exists = plain.clone();
    let mut beyond = Vec::new();
    let real = loop {
        match std::fs::canonicalize(&exists) {
            Ok(real) => break real,
            Err(_) => match (exists.parent().map(Path::to_owned), exists.file_name()) {
                (Some(parent), Some(name)) => {
                    beyond.push(name.to_owned());
                    exists = parent;
                }
                _ => break exists.clone(),
            },
        }
    };
    let mut real = real;
    for name in beyond.iter().rev() {
        real.push(name);
    }
    let within = real.starts_with(&real_cwd);
    Ok((plain, within))
}

async fn read_file(
    cwd: &Path,
    path: &str,
    from_line: usize,
    lines: usize,
    most: usize,
) -> Result<String, String> {
    let (at, _) = place(cwd, path)?;
    let about = tokio::fs::metadata(&at)
        .await
        .map_err(|error| format!("{path} could not be read: {}.", plain_io(&error)))?;
    if about.is_dir() {
        let mut names = Vec::new();
        let mut entries = tokio::fs::read_dir(&at)
            .await
            .map_err(|error| format!("{path} could not be listed: {}.", plain_io(&error)))?;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let folder = entry.file_type().await.is_ok_and(|kind| kind.is_dir());
            let name = entry.file_name().to_string_lossy().into_owned();
            names.push(if folder { format!("{name}/") } else { name });
        }
        names.sort();
        let more = names.len().saturating_sub(500);
        names.truncate(500);
        let mut listing = format!("{path} is a folder. It holds:\n{}", names.join("\n"));
        if more > 0 {
            listing.push_str(&format!("\n… and {more} more"));
        }
        return Ok(listing);
    }
    if about.len() > LARGEST_FILE {
        return Err(format!(
            "{path} is too large to read whole ({} MB). Use `run` with grep, head or tail to \
             look at the part you need.",
            about.len() / 1_000_000
        ));
    }
    let bytes = tokio::fs::read(&at)
        .await
        .map_err(|error| format!("{path} could not be read: {}.", plain_io(&error)))?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(format!("{path} is not a text file."));
    };
    let all: Vec<&str> = text.lines().collect();
    if all.is_empty() {
        return Ok(format!("{path} is empty."));
    }
    if from_line > all.len() {
        return Err(format!("{path} has only {} lines.", all.len()));
    }
    let mut shown = String::new();
    let mut last = from_line - 1;
    for (at, line) in all.iter().enumerate().skip(from_line - 1).take(lines) {
        if shown.len() + line.len() > most && !shown.is_empty() {
            break;
        }
        shown.push_str(line);
        shown.push('\n');
        last = at + 1;
    }
    if from_line > 1 || last < all.len() {
        shown.push_str(&format!(
            "[Lines {from_line} to {last} of {}. Read on with from_line {}.]",
            all.len(),
            last + 1
        ));
        if last == all.len() {
            shown.truncate(shown.rfind('[').unwrap_or(shown.len()));
            shown.push_str(&format!(
                "[Lines {from_line} to {last} of {}: the end of the file.]",
                all.len()
            ));
        }
    }
    Ok(shown)
}

async fn write_file(cwd: &Path, path: &str, content: &str) -> Result<String, String> {
    let (at, _) = place(cwd, path)?;
    if at.is_dir() {
        return Err(format!("{path} is a folder, not a file."));
    }
    // A small model that means to look at a file sometimes writes it instead, with nothing,
    // and what was in it is gone. Nothing asked of one needs a file emptied this way.
    if content.trim().is_empty()
        && tokio::fs::metadata(&at)
            .await
            .is_ok_and(|file| file.len() > 0)
    {
        return Err(format!(
            "{path} has something in it, and `write` with nothing in `content` would empty it. \
             Nothing was done. To see what is in it, use `read`."
        ));
    }
    if let Some(folder) = at.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(|error| {
            format!(
                "The folder for {path} could not be made: {}.",
                plain_io(&error)
            )
        })?;
    }
    tokio::fs::write(&at, content)
        .await
        .map_err(|error| format!("{path} could not be written: {}.", plain_io(&error)))?;
    Ok(format!(
        "Wrote {} lines to {path}.",
        content.lines().count()
    ))
}

async fn edit_file(cwd: &Path, path: &str, old: &str, new: &str) -> Result<String, String> {
    let (at, _) = place(cwd, path)?;
    let bytes = tokio::fs::read(&at)
        .await
        .map_err(|error| format!("{path} could not be read: {}.", plain_io(&error)))?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(format!("{path} is not a text file."));
    };
    match text.matches(old).count() {
        0 => Err(format!(
            "`old` is not in {path}, so nothing was changed. Read the file and copy the text \
             exactly, spaces and line breaks included."
        )),
        1 => {
            let changed = text.replacen(old, new, 1);
            tokio::fs::write(&at, changed)
                .await
                .map_err(|error| format!("{path} could not be written: {}.", plain_io(&error)))?;
            Ok(format!("Changed {path}."))
        }
        times => Err(format!(
            "`old` is in {path} {times} times, so nothing was changed. Give more of the text \
             around the place you mean, so that it matches only there."
        )),
    }
}

/// Why something to do with a file failed, without the operating system's numbering.
fn plain_io(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "there is no such file".to_owned(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        _ => error.to_string(),
    }
}

/// How a command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    Exit(i32),
    Signal,
    /// It was stopped for taking this many seconds.
    TimedOut(u64),
    NotStarted(String),
}

#[derive(Debug)]
struct Ran {
    output: String,
    ended: Ended,
}

impl Ran {
    /// What the model is told of it: what it printed, cut to its beginning and end if that is
    /// longer than `most` characters, and how it ended.
    fn told(&self, most: usize) -> String {
        let printed = match self.output.trim_end() {
            "" => "(it printed nothing)".to_owned(),
            printed => shortened(printed, most),
        };
        match &self.ended {
            Ended::Exit(code) => format!("{printed}\n[exit code {code}]"),
            Ended::Signal => format!("{printed}\n[ended by a signal]"),
            Ended::TimedOut(seconds) => format!(
                "{printed}\n[It was stopped after {seconds} seconds without finishing. A command \
                 that waits for input, or runs for ever, cannot be used here.]"
            ),
            Ended::NotStarted(why) => format!("The command could not be started: {why}."),
        }
    }
}

/// The beginning and the end of `text`, if it is longer than `most` characters.
fn shortened(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_owned();
    }
    let (first, last) = (most * 2 / 3, most / 3);
    let beginning: String = text.chars().take(first).collect();
    let end: String = text.chars().skip(count - last).collect();
    format!(
        "{beginning}\n[… {} characters left out …]\n{end}",
        count - first - last
    )
}

/// The process group of a command that is running. Dropped while the command is still going,
/// it takes the command down, with whatever the command started.
pub(super) struct Group(pub(super) Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.and_then(|pid| i32::try_from(pid).ok()) {
            use nix::sys::signal::{Signal, killpg};
            let _ = killpg(nix::unistd::Pid::from_raw(pid), Signal::SIGKILL);
        }
    }
}

/// Run `command` in `cwd` as a terminal would, for at most `limit`, and return what it printed,
/// its output and its errors together in the order they came.
async fn run_command(command: &str, cwd: &Path, limit: Duration) -> Ran {
    // The first line sends errors where the output goes, before the command itself is read: a
    // mistake in how it is written is then reported the same way.
    let script = format!("exec 2>&1\n{command}");
    let start = |shell: &str| {
        let mut process = tokio::process::Command::new(shell);
        process
            .arg("-c")
            .arg(&script)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Nothing here can answer a question, so nothing is to ask one.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_PAGER", "cat")
            .env("PAGER", "cat")
            .env("TERM", "dumb")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        #[cfg(unix)]
        process.process_group(0);
        process.spawn()
    };
    let mut child = match start("bash").or_else(|_| start("sh")) {
        Ok(child) => child,
        Err(error) => {
            return Ran {
                output: String::new(),
                ended: Ended::NotStarted(error.to_string()),
            };
        }
    };
    let mut group = Group(child.id());

    // Read as it comes, into what both this and the readers can reach: a command that leaves
    // something running in the background keeps its output open long after it has ended.
    let printed = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut readers = Vec::new();
    let pipes: [Option<Box<dyn tokio::io::AsyncRead + Send + Unpin>>; 2] = [
        child.stdout.take().map(|pipe| Box::new(pipe) as _),
        child.stderr.take().map(|pipe| Box::new(pipe) as _),
    ];
    for mut pipe in pipes.into_iter().flatten() {
        let printed = printed.clone();
        readers.push(tokio::spawn(async move {
            let mut chunk = [0u8; 8192];
            while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
                let mut printed = printed
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                // Enough to show the beginning and the end of; the rest is let go.
                if printed.len() < 4_000_000 {
                    printed.extend_from_slice(&chunk[..read]);
                }
            }
        }));
    }
    let ended = match tokio::time::timeout(limit, child.wait()).await {
        Ok(Ok(status)) => {
            // It has gone by itself: there is no group left that is certainly its own.
            group.0 = None;
            status.code().map_or(Ended::Signal, Ended::Exit)
        }
        Ok(Err(error)) => Ended::NotStarted(error.to_string()),
        Err(_) => {
            drop(group);
            let _ = child.wait().await;
            Ended::TimedOut(limit.as_secs())
        }
    };
    // What it printed last is given a moment to arrive.
    for reader in &mut readers {
        if tokio::time::timeout(Duration::from_millis(300), &mut *reader)
            .await
            .is_err()
        {
            reader.abort();
        }
    }
    let output = String::from_utf8_lossy(
        &printed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
    .into_owned();
    Ran { output, ended }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::stand_in::{self, StandIn, Turn};
    use tempfile::TempDir;

    #[test]
    fn a_command_that_only_looks_is_told_from_one_that_might_not() {
        for looks in [
            "git status",
            "git status --short",
            "git --no-pager log --oneline -5",
            "git -C sub diff HEAD~1",
            "git diff --stat",
            "git log --format=%H -3",
            "git branch",
            "git branch -a",
            "git branch --show-current",
            "git remote -v",
            "git stash list",
            "git tag -l",
            "git log | head -20",
            "git show HEAD:src/main.rs | grep -n fn | wc -l",
            "ls -la src",
            "ls src/*.rs",
            "cat README.md",
            "grep -rn TODO src",
            "grep -rn \"two words\" src",
            "grep 'a;b' file",
            "echo \"a | b > c\"",
            "rg -n needle",
            "find . -name Cargo.toml",
            "find . -name \"*.rs\"",
            "wc -l src/main.rs",
            "pwd",
        ] {
            assert!(only_looks(looks), "{looks}");
        }
        for might_not in [
            "",
            "rm -rf target",
            "git commit -m x",
            "git push",
            "git checkout main",
            "git branch new-one",
            "git branch -D old",
            "git tag v1",
            "git stash",
            "git stash pop",
            "git remote add x y",
            "git config user.name me",
            "git -c core.pager=evil log",
            "git log --output=out.txt",
            "git diff -o out.txt",
            "git reset --hard",
            "git clean -fd",
            "cargo test",
            "npm test",
            "ls; rm x",
            "ls && rm x",
            "ls || rm x",
            "ls | xargs rm",
            "ls > out.txt",
            "cat < in.txt",
            "echo $(rm x)",
            "echo `rm x`",
            "ls\nrm x",
            "FOO=1 ls",
            "find . -delete",
            "find . -name x -exec rm {} +",
            "sort -o out.txt in.txt",
            "sort --output=out.txt in.txt",
            "rg --pre cat needle",
            "cat ~/.ssh/id_rsa",
            "cat /etc/passwd",
            "cat ../other/secret.txt",
            "cat src/../../secret.txt",
            "rg needle /home",
            "git -C /tmp status",
            "ls \"$HOME\"",
            "ls 'unclosed",
            "ls |",
            "| ls",
            "git log \"--output=x\"",
            "git log '--output' x",
            "sed -i s/a/b/ file",
            "awk 1 file",
            "tee out.txt",
            "git",
            "git -C",
        ] {
            assert!(!only_looks(might_not), "{might_not}");
        }
    }

    #[test]
    fn a_path_is_placed_and_one_that_leads_out_of_the_folder_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("project");
        std::fs::create_dir_all(cwd.join("src")).unwrap();
        std::fs::write(dir.path().join("outside.txt"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), cwd.join("way-out")).unwrap();

        let within = |path: &str| place(&cwd, path).unwrap().1;
        assert!(within("src/main.rs"));
        assert!(within("./src/../src/new/deep/file.rs"));
        assert!(within(cwd.join("src/x").to_str().unwrap()));
        assert!(!within("../outside.txt"));
        assert!(!within("src/../../outside.txt"));
        assert!(!within("/etc/passwd"));
        #[cfg(unix)]
        {
            assert!(!within("way-out/outside.txt"), "a link leads out");
            assert!(!within("way-out/new.txt"));
        }
        assert_eq!(place(&cwd, "src/../a.txt").unwrap().0, cwd.join("a.txt"));
        assert!(place(&cwd, "  ").is_err());
    }

    #[test]
    fn what_a_model_asks_for_is_understood_however_it_names_things() {
        let run = understood("run", r#"{"command":"ls"}"#).unwrap();
        assert!(matches!(run, Action::Run { command } if command == "ls"));
        let read = understood(
            "read_file",
            r#"{"file_path":"a.rs","offset":"10","limit":5000}"#,
        )
        .unwrap();
        assert!(
            matches!(read, Action::Read { path, from_line: 10, lines: MOST_LINES } if path == "a.rs")
        );
        let read = understood("read", r#"{"path":"a.rs"}"#).unwrap();
        assert!(matches!(
            read,
            Action::Read {
                from_line: 1,
                lines: LINES_SHOWN,
                ..
            }
        ));
        let edit = understood("edit", r#"{"path":"a","old_string":"x","new_string":""}"#).unwrap();
        assert!(matches!(edit, Action::Edit { new, .. } if new.is_empty()));

        let wrong = |tool: &str, arguments: &str| understood(tool, arguments).err().unwrap();
        assert!(wrong("run", "{}").contains("needs `command`"));
        assert!(wrong("run", r#"{"command":"  "}"#).contains("needs `command`"));
        assert!(wrong("write", r#"{"path":"a"}"#).contains("needs `content`"));
        assert!(wrong("edit", r#"{"path":"a","old":"","new":"x"}"#).contains("needs `old`"));
        assert!(wrong("write", r#"{"path":"a","content":"cut of"#).contains("not a JSON object"));
        assert!(wrong("run", "[1]").contains("not a JSON object"));
        assert!(wrong("delete", "{}").contains("no tool named `delete`"));
        // Every name its own tools go by is one of them.
        for own in OWN_TOOLS {
            assert!(!wrong(own, "{}").contains("no tool named"), "{own}");
        }
    }

    #[test]
    fn old_output_is_left_out_when_the_conversation_outgrows_its_room() {
        let tool = |content: &str| json!({ "role": "tool", "content": content });
        let long = "x".repeat(1000);
        let mut messages = vec![
            json!({ "role": "system", "content": long }),
            json!({ "role": "user", "content": long }),
            tool(&long),
            tool("short"),
            tool(&long),
            json!({ "role": "assistant", "content": long }),
            tool(&long),
            tool(&long),
            tool(&long),
            tool(&long),
            tool(&long),
            tool(&long),
        ];
        let before = messages.clone();
        make_room(&mut messages, 100_000);
        assert_eq!(messages, before, "there was room");

        make_room(&mut messages, 10_200);
        // The oldest output went first; the task, what was said, and the last few stayed.
        assert!(
            messages[2]["content"]
                .as_str()
                .unwrap()
                .starts_with("[Left out")
        );
        assert_eq!(messages[3]["content"], "short");
        assert_eq!(messages[4]["content"], long.as_str(), "one was enough");
        make_room(&mut messages, 0);
        assert!(
            messages[4]["content"]
                .as_str()
                .unwrap()
                .starts_with("[Left out")
        );
        assert_eq!(messages[0]["content"], long.as_str());
        assert_eq!(messages[1]["content"], long.as_str());
        assert_eq!(messages[5]["content"], long.as_str());
        for kept in &messages[6..] {
            assert_eq!(kept["content"], long.as_str());
        }
    }

    #[tokio::test]
    async fn a_command_is_run_as_in_a_terminal_and_what_it_printed_is_returned() {
        let dir = tempfile::tempdir().unwrap();
        let limit = Duration::from_secs(20);
        let ran = run_command("echo out; echo err >&2; exit 3", dir.path(), limit).await;
        assert_eq!(ran.ended, Ended::Exit(3));
        assert_eq!(ran.told(OUTPUT_SHOWN), "out\nerr\n[exit code 3]");

        let ran = run_command("pwd", dir.path(), limit).await;
        let here = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(ran.output.trim(), here.to_str().unwrap());

        // A mistake in how it is written is reported like any other failure.
        let ran = run_command("if then", dir.path(), limit).await;
        assert!(matches!(ran.ended, Ended::Exit(code) if code != 0));
        assert!(
            ran.told(OUTPUT_SHOWN).contains("syntax error"),
            "{}",
            ran.told(OUTPUT_SHOWN)
        );

        assert_eq!(
            run_command("true", dir.path(), limit)
                .await
                .told(OUTPUT_SHOWN),
            "(it printed nothing)\n[exit code 0]"
        );

        // Nothing can be asked of whoever runs it.
        let ran = run_command("read answer; echo \"got [$answer]\"", dir.path(), limit).await;
        assert!(ran.output.contains("got []"), "{}", ran.output);

        // One that leaves something running does not hold everything up.
        let began = std::time::Instant::now();
        let ran = run_command("sleep 30 & echo started", dir.path(), limit).await;
        assert_eq!(ran.ended, Ended::Exit(0));
        assert!(ran.output.contains("started"));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn a_command_that_takes_too_long_is_stopped_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let ran = run_command(
            "echo begun; (sleep 60; echo late > late.txt) & sleep 60",
            dir.path(),
            Duration::from_millis(600),
        )
        .await;
        assert_eq!(ran.ended, Ended::TimedOut(0));
        assert!(
            ran.told(OUTPUT_SHOWN).contains("begun")
                && ran.told(OUTPUT_SHOWN).contains("without finishing")
        );
    }

    #[test]
    fn long_output_is_cut_to_its_beginning_and_end() {
        let long: String = (0..2000).map(|n| format!("line {n}\n")).collect();
        let shown = shortened(&long, 900);
        assert!(shown.starts_with("line 0\n") && shown.trim_end().ends_with("line 1999"));
        assert!(shown.contains("characters left out"));
        assert!(shown.chars().count() < 1000);
        assert_eq!(shortened("short", 900), "short");
        assert_eq!(one_line("a\n  b\tc", 10), "a b c");
        assert_eq!(one_line("abcdefgh", 5), "abcd…");
    }

    #[tokio::test]
    async fn files_are_read_written_and_changed() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();

        assert_eq!(
            write_file(cwd, "src/new/a.txt", "one\ntwo\nthree\n")
                .await
                .unwrap(),
            "Wrote 3 lines to src/new/a.txt."
        );
        assert_eq!(
            read_file(cwd, "src/new/a.txt", 1, 400, FILE_SHOWN)
                .await
                .unwrap(),
            "one\ntwo\nthree\n"
        );
        // Writing nothing over a file that has something in it is refused, and loses nothing.
        assert!(
            write_file(cwd, "src/new/a.txt", "")
                .await
                .unwrap_err()
                .contains("would empty it")
        );
        assert_eq!(
            read_file(cwd, "src/new/a.txt", 1, 400, FILE_SHOWN)
                .await
                .unwrap(),
            "one\ntwo\nthree\n"
        );
        assert_eq!(
            write_file(cwd, "src/new/empty.txt", "").await.unwrap(),
            "Wrote 0 lines to src/new/empty.txt."
        );
        let part = read_file(cwd, "src/new/a.txt", 2, 1, FILE_SHOWN)
            .await
            .unwrap();
        assert_eq!(part, "two\n[Lines 2 to 2 of 3. Read on with from_line 3.]");
        let end = read_file(cwd, "src/new/a.txt", 2, 400, FILE_SHOWN)
            .await
            .unwrap();
        assert_eq!(end, "two\nthree\n[Lines 2 to 3 of 3: the end of the file.]");
        assert!(
            read_file(cwd, "src/new/a.txt", 9, 1, FILE_SHOWN)
                .await
                .unwrap_err()
                .contains("only 3 lines")
        );
        assert!(
            read_file(cwd, "nope.txt", 1, 1, FILE_SHOWN)
                .await
                .unwrap_err()
                .contains("no such file")
        );
        let listing = read_file(cwd, "src", 1, 1, FILE_SHOWN).await.unwrap();
        assert_eq!(listing, "src is a folder. It holds:\nnew/");

        assert_eq!(
            edit_file(cwd, "src/new/a.txt", "two", "2").await.unwrap(),
            "Changed src/new/a.txt."
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join("src/new/a.txt")).unwrap(),
            "one\n2\nthree\n"
        );
        assert!(
            edit_file(cwd, "src/new/a.txt", "four", "4")
                .await
                .unwrap_err()
                .contains("is not in")
        );
        std::fs::write(cwd.join("twice.txt"), "a a").unwrap();
        assert!(
            edit_file(cwd, "twice.txt", "a", "b")
                .await
                .unwrap_err()
                .contains("2 times")
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join("twice.txt")).unwrap(),
            "a a",
            "left as it was"
        );

        std::fs::write(cwd.join("bytes.bin"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(
            read_file(cwd, "bytes.bin", 1, 1, FILE_SHOWN)
                .await
                .unwrap_err()
                .contains("not a text file")
        );
        assert!(
            write_file(cwd, "src", "x")
                .await
                .unwrap_err()
                .contains("is a folder")
        );
    }

    /// A worker on the stand-in, with the events it tells and the answers it waits on.
    struct Bench {
        server: StandIn,
        dir: TempDir,
        events: mpsc::UnboundedReceiver<AgentEvent>,
        outside: Outside,
    }

    fn set_up(turns: Vec<Turn>) -> Bench {
        let (told, events) = mpsc::unbounded_channel();
        Bench {
            server: stand_in::serve(turns),
            dir: tempfile::tempdir().unwrap(),
            events,
            outside: Outside {
                events: told,
                answers: Answers::default(),
                stop: Arc::new(Notify::new()),
            },
        }
    }

    impl Bench {
        fn job(&self, permission: PermissionMode) -> Job {
            Job {
                id: "local-1".into(),
                at: self.server.endpoint(),
                role: Some("tiny".into()),
                title: "A small task".into(),
                task: "Do the small task.".into(),
                cwd: self.dir.path().to_owned(),
                permission,
                effort: None,
                limits: Limits {
                    steps: 6,
                    reply_tokens: 512,
                    time: Duration::from_secs(30),
                    command_time: Duration::from_secs(20),
                    answer_time: Duration::from_secs(20),
                    room: ROOM,
                },
                instructions: None,
                servers: Vec::new(),
                without: Vec::new(),
                attachments: None,
                sees: false,
            }
        }

        async fn run(&mut self, job: Job) -> Done {
            let http = chat::client().unwrap();
            run(&http, job, self.outside.clone()).await
        }

        /// Everything told so far.
        fn told(&mut self) -> Vec<AgentEvent> {
            let mut told = Vec::new();
            while let Ok(event) = self.events.try_recv() {
                told.push(event);
            }
            told
        }

        /// What the model was shown as the result of its `nth` tool call.
        fn shown(&self, nth: usize) -> String {
            let asked = self.server.asked();
            let last = asked.last().unwrap();
            let results: Vec<&Value> = last["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "tool")
                .collect();
            results[nth]["content"].as_str().unwrap().to_owned()
        }
    }

    #[tokio::test]
    async fn a_task_is_worked_through_with_tools_and_ends_in_a_report() {
        let mut bench = set_up(vec![
            Turn::calls_saying(
                "Looking first.",
                &[(
                    "run",
                    json!({ "command": "echo hello > made.txt; cat made.txt" }),
                )],
            ),
            Turn::calls(&[
                (
                    "write",
                    json!({ "path": "notes/a.txt", "content": "alpha\nbeta\n" }),
                ),
                (
                    "edit",
                    json!({ "path": "notes/a.txt", "old": "beta", "new": "gamma" }),
                ),
            ]),
            Turn::calls(&[("read", json!({ "path": "notes/a.txt" }))]),
            Turn::thinks_then_says("All in place.", "Made made.txt and notes/a.txt."),
        ]);
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;

        assert_eq!(done.outcome, SubagentOutcome::Completed);
        assert_eq!(done.report, "Made made.txt and notes/a.txt.");
        assert_eq!(
            done.did,
            [
                "ran `echo hello > made.txt; cat made.txt`: exit 0",
                "wrote notes/a.txt (2 lines)",
                "edited notes/a.txt",
            ]
        );
        assert_eq!((done.steps, done.of_steps), (4, 6));
        assert_eq!(
            std::fs::read_to_string(bench.dir.path().join("notes/a.txt")).unwrap(),
            "alpha\ngamma\n"
        );
        assert_eq!(bench.server.left(), 0);

        // The model was given its standing words, the task, the tools, and each result.
        let asked = bench.server.asked();
        assert_eq!(asked[0]["messages"][0]["role"], "system");
        assert!(
            asked[0]["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("Needs more:")
        );
        assert_eq!(asked[0]["messages"][1]["content"], "Do the small task.");
        let tools: Vec<&str> = asked[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(tools, ["run", "read", "write", "edit"]);
        assert_eq!(asked[0]["max_tokens"], 512);
        assert_eq!(bench.shown(0), "hello\n[exit code 0]");
        assert_eq!(bench.shown(1), "Wrote 2 lines to notes/a.txt.");
        assert_eq!(bench.shown(2), "Changed notes/a.txt.");
        assert_eq!(bench.shown(3), "alpha\ngamma\n");
        // What it said and called for went back as it was.
        assert_eq!(asked[1]["messages"][2]["content"], "Looking first.");
        assert_eq!(
            asked[1]["messages"][2]["tool_calls"][0]["function"]["name"],
            "run"
        );
        assert_eq!(asked[1]["messages"][3]["tool_call_id"], "call_run_0");

        // It was told as a worker of its own: started, each step under it, finished.
        let told = bench.told();
        assert!(
            matches!(&told[0], AgentEvent::SubagentStarted { id, role, title, task, model, parent: None }
            if id == "local-1" && role.as_deref() == Some("tiny") && title == "A small task"
                && task.as_deref() == Some("Do the small task.") && model.as_deref() == Some("stand-in (local)"))
        );
        assert_eq!(
            told.last().unwrap(),
            &AgentEvent::SubagentFinished {
                id: "local-1".into(),
                outcome: SubagentOutcome::Completed
            }
        );
        let tools: Vec<(String, String)> = told
            .iter()
            .filter_map(|event| match event {
                AgentEvent::ToolCall {
                    name,
                    summary,
                    parent,
                    ..
                } => {
                    assert_eq!(parent.as_deref(), Some("local-1"));
                    Some((name.clone(), summary.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tools,
            [
                (
                    "Bash".to_owned(),
                    "echo hello > made.txt; cat made.txt".to_owned()
                ),
                ("Write".to_owned(), "notes/a.txt".to_owned()),
                ("Edit".to_owned(), "notes/a.txt".to_owned()),
                ("Read".to_owned(), "notes/a.txt".to_owned()),
            ]
        );
        let said: Vec<(TextKind, &str)> = told
            .iter()
            .filter_map(|event| match event {
                AgentEvent::Text {
                    kind, text, parent, ..
                } => {
                    assert_eq!(parent.as_deref(), Some("local-1"));
                    Some((*kind, text.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            said,
            [
                (TextKind::Assistant, "Looking first."),
                (TextKind::Reasoning, "All in place."),
                (TextKind::Assistant, "Made made.txt and notes/a.txt."),
            ]
        );
        let used = told.iter().rev().find_map(|event| match event {
            AgentEvent::SubagentProgress {
                tokens: Some(tokens),
                tool_uses: Some(uses),
                ..
            } => Some((*tokens, *uses)),
            _ => None,
        });
        assert_eq!(used, Some((80 + 80 + 80 + 52, 4)));
        assert!(
            told.iter()
                .all(|event| !matches!(event, AgentEvent::PermissionRequest(_)))
        );

        // What the architect is told: the report, and the record beside it.
        let handed = done.told("tiny", "stand-in");
        assert!(handed.starts_with(
            "The local model `tiny` (stand-in) reports:\n\nMade made.txt and notes/a.txt.\n"
        ));
        assert!(handed.contains("- ran `echo hello > made.txt; cat made.txt`: exit 0\n- wrote notes/a.txt (2 lines)\n- edited notes/a.txt\n"));
        assert!(handed.contains("It took 4 of its 6 steps."));
        assert!(!handed.contains("failed"), "{handed}");
        assert!(!done.needs_more());
    }

    #[tokio::test]
    async fn the_person_is_asked_before_anything_that_changes_something() {
        let mut bench = set_up(vec![
            Turn::calls(&[("run", json!({ "command": "git status" }))]),
            Turn::calls(&[("read", json!({ "path": "seen.txt" }))]),
            Turn::calls(&[("write", json!({ "path": "made.txt", "content": "x" }))]),
            Turn::calls(&[("run", json!({ "command": "touch ran.txt" }))]),
            Turn::says("Done what I was allowed."),
        ]);
        std::fs::write(bench.dir.path().join("seen.txt"), "seen").unwrap();
        let job = bench.job(PermissionMode::Default);
        let answers = bench.outside.answers.clone();
        let mut events = std::mem::replace(&mut bench.events, mpsc::unbounded_channel().1);
        // The person, who allows the file to be written and not the command to be run.
        let person = tokio::spawn(async move {
            let mut asked = Vec::new();
            while let Some(event) = events.recv().await {
                if let AgentEvent::PermissionRequest(request) = event {
                    let allow = request.tool == "Write";
                    asked.push((
                        request.tool.clone(),
                        request.summary.clone(),
                        request.detail.clone(),
                        request.tool_call_id.clone(),
                    ));
                    let answer = answers.lock().unwrap().remove(&request.id).unwrap();
                    answer.send(allow).unwrap();
                }
            }
            asked
        });
        let done = bench.run(job).await;
        // The last of what it told has been told: the person has nothing more to wait for.
        bench.outside.events = mpsc::unbounded_channel().0;
        let asked = person.await.unwrap();

        // Looking was not asked about; writing and running were.
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(
            (
                asked[0].0.as_str(),
                asked[0].1.as_str(),
                asked[0].2.as_str()
            ),
            ("Write", "made.txt", "Write made.txt (1 lines)")
        );
        assert_eq!(
            (asked[1].0.as_str(), asked[1].2.as_str()),
            ("Bash", "touch ran.txt")
        );
        assert!(asked[1].3.as_deref().unwrap().starts_with("local-1-t"));
        assert!(bench.dir.path().join("made.txt").exists());
        assert!(
            !bench.dir.path().join("ran.txt").exists(),
            "it was not allowed"
        );
        assert_eq!(done.outcome, SubagentOutcome::Completed);
        assert_eq!(done.did.len(), 2, "{:?}", done.did);
        assert!(done.did[0].starts_with("ran `git status`"));
        assert_eq!(done.did[1], "wrote made.txt (1 lines)");
        assert_eq!(bench.shown(1), "seen\n");
        assert!(bench.shown(3).starts_with("The person did not allow this."));
    }

    #[tokio::test]
    async fn what_may_go_ahead_follows_the_features_setting() {
        let bench = set_up(Vec::new());
        std::fs::write(bench.dir.path().join("in.txt"), "x").unwrap();
        let leave = |permission, action: &Action| {
            let (events, _) = mpsc::unbounded_channel();
            let http = chat::client().unwrap();
            let hands = Hands::new(http, &bench.job(permission), events, Answers::default());
            hands.leave_for(action)
        };
        let looks = Action::Run {
            command: "git log".into(),
        };
        let acts = Action::Run {
            command: "git commit -m x".into(),
        };
        let reads = Action::Read {
            path: "in.txt".into(),
            from_line: 1,
            lines: 1,
        };
        let reads_out = Action::Read {
            path: "/etc/hostname".into(),
            from_line: 1,
            lines: 1,
        };
        let writes = Action::Write {
            path: "in.txt".into(),
            content: String::new(),
        };
        let writes_out = Action::Write {
            path: "../out.txt".into(),
            content: String::new(),
        };
        let edits = Action::Edit {
            path: "in.txt".into(),
            old: "x".into(),
            new: "y".into(),
        };

        use PermissionMode::{AcceptEdits, Bypass, Default, Plan};
        for action in [
            &looks,
            &acts,
            &reads,
            &reads_out,
            &writes,
            &writes_out,
            &edits,
        ] {
            assert_eq!(leave(Bypass, action), Leave::Go);
        }
        for mode in [Default, AcceptEdits, Plan] {
            assert_eq!(leave(mode, &looks), Leave::Go);
            assert_eq!(leave(mode, &reads), Leave::Go);
            assert_eq!(leave(mode, &reads_out), Leave::Ask);
        }
        for action in [&acts, &writes, &writes_out, &edits] {
            assert_eq!(leave(Default, action), Leave::Ask);
            assert!(matches!(leave(Plan, action), Leave::Refused(_)));
        }
        assert_eq!(leave(AcceptEdits, &writes), Leave::Go);
        assert_eq!(leave(AcceptEdits, &edits), Leave::Go);
        assert_eq!(leave(AcceptEdits, &writes_out), Leave::Ask);
        assert_eq!(leave(AcceptEdits, &acts), Leave::Ask);
    }

    #[tokio::test]
    async fn a_file_the_person_attached_is_read_without_asking_and_nothing_more() {
        let bench = set_up(Vec::new());
        let leave = |permission, action: &Action| {
            let (events, _) = mpsc::unbounded_channel();
            let http = chat::client().unwrap();
            let job = Job {
                attachments: Some("/data/arbor/images".into()),
                ..bench.job(permission)
            };
            Hands::new(http, &job, events, Answers::default()).leave_for(action)
        };
        let read = |path: &str| Action::Read {
            path: path.into(),
            from_line: 1,
            lines: 1,
        };
        let kept = "/data/arbor/images/0123456789abcdef0123456789abcdef.pdf";
        for mode in [
            PermissionMode::Default,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
        ] {
            assert_eq!(leave(mode, &read(kept)), Leave::Go);
            for elsewhere in [
                "/data/arbor/board.json",
                "/data/arbor/images/../board.json",
                "/data/arbor/images/notes.txt",
            ] {
                assert_eq!(leave(mode, &read(elsewhere)), Leave::Ask, "{elsewhere}");
            }
        }
        let writes = Action::Write {
            path: kept.into(),
            content: String::new(),
        };
        assert_eq!(leave(PermissionMode::AcceptEdits, &writes), Leave::Ask);
    }

    #[tokio::test]
    async fn a_model_that_fumbles_is_told_how_and_one_that_goes_in_circles_is_stopped() {
        // Arguments cut off, a tool that does not exist, and an answer with nothing in it: each
        // is said back to it, and it goes on. Stopping straight after a failure will not do
        // either: it is sent back once, to put it right or to own to it.
        let mut bench = set_up(vec![
            Turn::calls_badly("write", r#"{"path":"a.txt","content":"cut of"#),
            Turn::calls(&[("delete", json!({ "path": "a.txt" }))]),
            Turn::says("  "),
            Turn::says("I will try again later."),
            Turn::says("Needs more: there is no tool to delete a file with."),
        ]);
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;
        assert_eq!(done.outcome, SubagentOutcome::Completed);
        assert_eq!(
            done.report,
            "Needs more: there is no tool to delete a file with."
        );
        assert!(done.needs_more() && done.did.is_empty());
        assert!(bench.shown(0).contains("not a JSON object"));
        assert!(bench.shown(1).contains("no tool named `delete`"));
        let asked = bench.server.asked();
        // What went back to the server was sound, though what the model wrote was not.
        assert_eq!(
            asked[1]["messages"][2]["tool_calls"][0]["function"]["arguments"],
            "{}"
        );
        let last_said = |nth: usize| {
            asked[nth]["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            last_said(3),
            "You answered with nothing. Call a tool, or reply with your report."
        );
        assert!(last_said(4).starts_with("Your last tool call did not work"));
        assert!(
            done.told("tiny", "stand-in")
                .contains("- nothing: it ran no command and changed no file")
        );

        // Sent back, it can put the thing right. It is sent back only the once.
        let mut bench = set_up(vec![
            Turn::calls(&[(
                "edit",
                json!({ "path": "notes.txt", "old": "a", "new": "b" }),
            )]),
            Turn::says("I will fix this next time."),
            Turn::calls(&[("read", json!({ "path": "still-missing.txt" }))]),
            Turn::says("It is still not there."),
        ]);
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;
        assert_eq!(
            (done.outcome, done.report.as_str()),
            (SubagentOutcome::Completed, "It is still not there.")
        );
        assert_eq!(bench.server.left(), 0);

        // A command that ends in failure is a finding, not a mistake: a check that found
        // something is reported as it stands. The architect is told of it outright.
        let mut bench = set_up(vec![
            Turn::calls(&[(
                "run",
                json!({ "command": "echo 'FAILED test_power'; exit 1" }),
            )]),
            Turn::says("One test fails: test_power."),
            Turn::says("never asked"),
        ]);
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;
        assert_eq!(done.report, "One test fails: test_power.");
        assert_eq!((done.failed, bench.server.left()), (1, 1));
        assert!(
            done.told("tiny", "stand-in")
                .contains("One of those commands failed.")
        );
        let twice = Done { failed: 2, ..done };
        assert!(
            twice
                .told("tiny", "stand-in")
                .contains("2 of those commands failed.")
        );

        // The same call over and over.
        let again = || Turn::calls(&[("run", json!({ "command": "false" }))]);
        let mut bench = set_up(vec![
            again(),
            again(),
            again(),
            again(),
            Turn::says("never asked"),
        ]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.limits.steps = 20;
        let done = bench.run(job).await;
        assert_eq!(done.outcome, SubagentOutcome::Failed);
        assert!(done.report.contains("same call 4 times"), "{}", done.report);
        assert_eq!(done.did.len(), 3, "the fourth was not run");
        assert!(bench.shown(2).contains("several times"));
        assert_eq!(bench.server.left(), 1);
        assert!(
            done.told("tiny", "stand-in")
                .contains("did not finish the task")
        );
    }

    #[tokio::test]
    async fn a_task_is_bounded_in_steps_and_can_be_stopped_from_outside() {
        // Out of steps: asked once more, without tools, for where it got to.
        let step = |n: u32| Turn::calls(&[("run", json!({ "command": format!("echo {n}") }))]);
        let mut bench = set_up(vec![step(1), step(2), Turn::says("Got as far as two.")]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.limits.steps = 2;
        let done = bench.run(job).await;
        assert_eq!(done.outcome, SubagentOutcome::Stopped);
        assert!(
            done.report
                .starts_with("It used all 2 of its steps without finishing.")
        );
        assert!(done.report.ends_with("Got as far as two."));
        let asked = bench.server.asked();
        assert!(
            asked[2].get("tools").is_none(),
            "the last word is asked for without tools"
        );
        assert_eq!(
            bench.told().last().unwrap(),
            &AgentEvent::SubagentFinished {
                id: "local-1".into(),
                outcome: SubagentOutcome::Stopped
            }
        );

        // Stopped while its model is thinking.
        let mut bench = set_up(vec![Turn::Hangs]);
        let stop = bench.outside.stop.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stop.notify_one();
        });
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;
        assert_eq!(done.outcome, SubagentOutcome::Stopped);
        assert_eq!(done.report, "It was stopped before it had finished.");

        // Stopped while it waits on the person: the question is withdrawn.
        let mut bench = set_up(vec![Turn::calls(&[(
            "run",
            json!({ "command": "touch x" }),
        )])]);
        let stop = bench.outside.stop.clone();
        let answers = bench.outside.answers.clone();
        tokio::spawn(async move {
            while answers.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            stop.notify_one();
        });
        let done = bench.run(bench.job(PermissionMode::Default)).await;
        assert_eq!(done.outcome, SubagentOutcome::Stopped);
        assert!(bench.outside.answers.lock().unwrap().is_empty());
        let told = bench.told();
        let request = told.iter().find_map(|event| match event {
            AgentEvent::PermissionRequest(request) => Some(request.id.clone()),
            _ => None,
        });
        assert!(told.contains(&AgentEvent::PermissionCancelled {
            id: request.unwrap()
        }));

        // Its model takes too long over one answer.
        let mut bench = set_up(vec![Turn::Hangs]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.limits.answer_time = Duration::from_millis(300);
        let done = bench.run(job).await;
        assert_eq!(done.outcome, SubagentOutcome::Failed);
        assert!(
            done.report.contains("over one answer and was stopped"),
            "{}",
            done.report
        );

        // Out of time, in the middle of a command, which goes with it.
        let mut bench = set_up(vec![Turn::calls(&[(
            "run",
            json!({ "command": "sleep 30; touch late.txt" }),
        )])]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.limits.time = Duration::from_millis(400);
        let done = bench.run(job).await;
        assert_eq!(done.outcome, SubagentOutcome::Stopped);
        assert!(
            done.report.contains("longest a task may take"),
            "{}",
            done.report
        );
    }

    #[tokio::test]
    async fn a_model_that_cannot_be_reached_or_given_tools_says_so() {
        let mut bench = set_up(vec![Turn::Fails(
            400,
            r#"{"error":{"message":"stand-in does not support tools"}}"#.into(),
        )]);
        let done = bench.run(bench.job(PermissionMode::Bypass)).await;
        assert_eq!(done.outcome, SubagentOutcome::Failed);
        assert!(
            done.report.contains("cannot be given tools"),
            "{}",
            done.report
        );

        // How hard to think is passed on when the person chose.
        let mut bench = set_up(vec![Turn::says("Done.")]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.effort = Some("low".into());
        bench.run(job).await;
        assert_eq!(bench.server.asked()[0]["reasoning_effort"], "low");

        let mut bench = set_up(Vec::new());
        let mut job = bench.job(PermissionMode::Bypass);
        job.at.url = "http://127.0.0.1:1/v1".into();
        let done = bench.run(job).await;
        assert_eq!(done.outcome, SubagentOutcome::Failed);
        assert!(
            done.report.contains("Nothing is answering"),
            "{}",
            done.report
        );
        let told = bench.told();
        assert!(matches!(
            told.first(),
            Some(AgentEvent::SubagentStarted { .. })
        ));
        assert_eq!(
            told.last().unwrap(),
            &AgentEvent::SubagentFinished {
                id: "local-1".into(),
                outcome: SubagentOutcome::Failed
            }
        );
    }

    /// The person, allowing a call to the tools `allow` says yes to and no other, and noting
    /// what was asked: the tool and the detail. Done once the worker's events end, with them.
    #[allow(clippy::type_complexity)]
    fn person(
        bench: &mut Bench,
        allow: fn(&str) -> bool,
    ) -> tokio::task::JoinHandle<(Vec<(String, String)>, Vec<AgentEvent>)> {
        let answers = bench.outside.answers.clone();
        let mut events = std::mem::replace(&mut bench.events, mpsc::unbounded_channel().1);
        tokio::spawn(async move {
            let (mut asked, mut told) = (Vec::new(), Vec::new());
            while let Some(event) = events.recv().await {
                told.push(event.clone());
                if let AgentEvent::PermissionRequest(request) = event {
                    asked.push((request.tool.clone(), request.detail.clone()));
                    let answer = answers.lock().unwrap().remove(&request.id).unwrap();
                    answer.send(allow(&request.tool)).unwrap();
                }
            }
            (asked, told)
        })
    }

    #[tokio::test]
    async fn the_tools_of_the_persons_servers_are_offered_called_and_asked_about() {
        let mut bench = set_up(vec![
            Turn::calls(&[("mcp__notes__search", json!({ "text": "cats" }))]),
            Turn::calls(&[("mcp__notes__add_note", json!({ "text": "milk" }))]),
            Turn::calls_badly("mcp__notes__search", "[1]"),
            Turn::calls(&[("delete_note", json!({}))]),
            // A name a little wrong is taken for the one tool it can mean.
            Turn::calls(&[("notes.fail", json!({}))]),
            Turn::says("Found cats, and was not let add milk."),
        ]);
        let mut job = bench.job(PermissionMode::AcceptEdits);
        job.limits.steps = 10;
        job.servers = vec![
            served::stub::server(bench.dir.path(), "notes", false),
            ToolServer {
                name: "gone".into(),
                transport: crate::agent::Transport::Command {
                    program: "no-such-program-for-arbor".into(),
                    args: Vec::new(),
                    env: Vec::new(),
                },
                trusted: true,
                call_timeout_secs: 20,
            },
        ];
        job.without = vec!["These agents go without the \"linear\" tools. Its key is lost.".into()];
        let person = person(&mut bench, |tool| tool == "mcp__notes__fail");
        let done = bench.run(job).await;
        bench.outside.events = mpsc::unbounded_channel().0;
        let (asked, told) = person.await.unwrap();

        assert_eq!(done.outcome, SubagentOutcome::Completed);
        // It was offered them beside its own, on every ask, and told where they come from.
        let asked_model = bench.server.asked();
        for ask in &asked_model {
            let tools: Vec<&str> = ask["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap())
                .collect();
            assert_eq!(
                tools,
                [
                    "run",
                    "read",
                    "write",
                    "edit",
                    "mcp__notes__search",
                    "mcp__notes__add_note",
                    "mcp__notes__fail",
                    "mcp__notes__picture",
                    "mcp__notes__shape",
                ]
            );
        }
        let standing = asked_model[0]["messages"][0]["content"].as_str().unwrap();
        assert!(
            standing.contains("`mcp__notes__...` from notes. Call them like any other tool.")
                && !standing.contains("gone"),
            "{standing}"
        );

        // Searching only reads, and was not asked about. Adding a note was, and refused.
        assert_eq!(
            asked,
            [
                (
                    "mcp__notes__add_note".to_owned(),
                    "{\n  \"text\": \"milk\"\n}".to_owned()
                ),
                ("mcp__notes__fail".to_owned(), "{}".to_owned()),
            ]
        );
        assert!(!bench.dir.path().join("notes.txt").exists());
        assert!(bench.shown(0).starts_with("found: cats\n"));
        assert!(bench.shown(1).starts_with("The person did not allow this."));
        assert!(bench.shown(2).contains("were not a JSON object"));
        let unknown = bench.shown(3);
        assert!(
            unknown.contains("no tool named `delete_note`")
                && unknown.contains("`mcp__notes__add_note`"),
            "{unknown}"
        );
        assert_eq!(bench.shown(4), "no such note");
        assert_eq!(
            done.did,
            [
                "called `search` of `notes`",
                "called `fail` of `notes`: it failed",
            ]
        );

        // What it did shows as calls of its own, and what it goes without is said.
        let calls: Vec<(&str, &str)> = told
            .iter()
            .filter_map(|event| match event {
                AgentEvent::ToolCall { name, summary, .. } => {
                    Some((name.as_str(), summary.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(calls[0], ("mcp__notes__search", r#"{"text":"cats"}"#));
        assert_eq!(calls[4], ("mcp__notes__fail", "{}"));
        let notices: Vec<&str> = told
            .iter()
            .filter_map(|event| match event {
                AgentEvent::Notice {
                    level: NoticeLevel::Warn,
                    text,
                } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("\"linear\""));
        assert!(notices[1].starts_with("The tool server `gone` could not be reached"));
        // A server's failure is not the model's own mistake: it was not sent back over it.
        assert_eq!(bench.server.left(), 0);
        assert_eq!(asked_model.len(), 6);
    }

    #[tokio::test]
    async fn the_tools_of_a_trusted_server_or_with_everything_allowed_are_not_asked_about() {
        for (trusted, permission) in [
            (true, PermissionMode::Default),
            (false, PermissionMode::Bypass),
        ] {
            let mut bench = set_up(vec![
                Turn::calls(&[("mcp__notes__add_note", json!({ "text": "milk" }))]),
                Turn::says("Added milk."),
            ]);
            let mut job = bench.job(permission);
            job.servers = vec![served::stub::server(bench.dir.path(), "notes", trusted)];
            let person = person(&mut bench, |_| false);
            let done = bench.run(job).await;
            bench.outside.events = mpsc::unbounded_channel().0;
            assert!(person.await.unwrap().0.is_empty());
            assert_eq!(done.report, "Added milk.");
            assert_eq!(bench.shown(0), "added: milk");
            assert_eq!(
                std::fs::read_to_string(bench.dir.path().join("notes.txt")).unwrap(),
                "milk\n"
            );
        }
    }

    #[tokio::test]
    async fn a_model_that_reads_pictures_is_shown_them_after_the_results_of_all_its_calls() {
        let mut bench = set_up(vec![
            Turn::calls(&[
                ("mcp__notes__picture", json!({})),
                ("run", json!({ "command": "echo looked" })),
            ]),
            Turn::says("It is a cat."),
        ]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.servers = vec![served::stub::server(bench.dir.path(), "notes", true)];
        job.sees = true;
        let done = bench.run(job).await;
        assert_eq!(done.report, "It is a cat.");
        let asked = bench.server.asked();
        let messages = asked[1]["messages"].as_array().unwrap();
        let roles: Vec<&str> = messages
            .iter()
            .map(|message| message["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            ["system", "user", "assistant", "tool", "tool", "user"]
        );
        assert_eq!(messages[3]["content"], "[an image, shown below]\na cat");
        let picture = &messages[5]["content"];
        assert_eq!(
            picture[0]["text"],
            "The picture `mcp__notes__picture` gave back:"
        );
        assert_eq!(picture[1]["image_url"]["url"], "data:image/png;base64,AAAA");

        // One that does not is told the picture was left out, and is shown nothing.
        let mut bench = set_up(vec![
            Turn::calls(&[("mcp__notes__picture", json!({}))]),
            Turn::says("Something."),
        ]);
        let mut job = bench.job(PermissionMode::Bypass);
        job.servers = vec![served::stub::server(bench.dir.path(), "notes", true)];
        bench.run(job).await;
        let asked = bench.server.asked();
        let messages = asked[1]["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[3]["content"], "[an image, left out]\na cat");
    }

    #[test]
    fn only_the_newest_pictures_are_kept_and_each_counts_as_what_the_model_reads() {
        let picture = |n: u8| {
            (
                "computer".to_owned(),
                format!(
                    "data:image/png;base64,{}",
                    "A".repeat(100_000 + usize::from(n))
                ),
            )
        };
        let mut messages = vec![json!({ "role": "user", "content": "Look." })];
        show(&mut messages, Vec::new());
        assert_eq!(messages.len(), 1, "nothing to show");
        show(&mut messages, vec![picture(1)]);
        show(&mut messages, vec![picture(2), picture(3)]);
        assert_eq!(messages.len(), 4);
        // The oldest made way; the two newest stay.
        assert_eq!(
            messages[1]["content"][1],
            json!({ "type": "text", "text": "[an earlier picture, left out]" })
        );
        assert_eq!(messages[2]["content"][1]["image_url"]["url"], picture(2).1);
        assert_eq!(messages[3]["content"][1]["image_url"]["url"], picture(3).1);

        // A picture takes the room the model reads it in, not that of its base64.
        let words = "The picture `computer` gave back:".len();
        assert_eq!(size(&messages[3]), words + PICTURE_ROOM);
        assert_eq!(size(&messages[1]), words + PICTURE_LEFT_OUT.len());
        // And leaving out old output to save room passes such messages by.
        let before = messages.clone();
        make_room(&mut messages, 0);
        assert_eq!(messages, before);
    }

    #[tokio::test]
    async fn a_worker_given_many_tools_looks_up_the_one_it_needs_without_asking() {
        let mut bench = set_up(vec![
            Turn::calls(&[("find_tools", json!({ "query": "close an issue" }))]),
            Turn::calls(&[("delete_issue", json!({}))]),
            Turn::calls(&[("mcp__tracker__close_issue", json!({ "title": "Old" }))]),
            Turn::says("Closed it."),
        ]);
        let mut job = bench.job(PermissionMode::Default);
        let mut many: Vec<Value> = (0..40)
            .map(|n| served::stub::tool(&format!("tool_{n}"), &"Does a thing. ".repeat(40)))
            .collect();
        many.push(served::stub::tool("close_issue", "Close an issue."));
        job.servers = vec![served::stub::at_address(many)];
        let person = person(&mut bench, |_| true);
        let done = bench.run(job).await;
        bench.outside.events = mpsc::unbounded_channel().0;
        let (asked, _) = person.await.unwrap();

        assert_eq!(done.outcome, SubagentOutcome::Completed);
        let asked_model = bench.server.asked();
        let offered = |nth: usize| -> Vec<String> {
            asked_model[nth]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
                .collect()
        };
        // At first only its own and the tool to find the others with, and told why.
        assert_eq!(offered(0), ["run", "read", "write", "edit", "find_tools"]);
        let standing = asked_model[0]["messages"][0]["content"].as_str().unwrap();
        assert!(
            standing.contains("tool servers: tracker (41 tools, such as tool_0, tool_1,")
                && standing.contains("call `find_tools`"),
            "{standing}"
        );
        // Then what it found as well, with all it takes.
        assert_eq!(
            offered(1),
            [
                "run",
                "read",
                "write",
                "edit",
                "find_tools",
                "mcp__tracker__close_issue"
            ]
        );
        assert!(
            asked_model[1]["tools"][5]["function"]["parameters"]["properties"]
                .get("title")
                .is_some()
        );
        assert_eq!(
            bench.shown(0),
            "mcp__tracker__close_issue(title?: string) - Close an issue.\n\
             You can call the tools above from now on."
        );
        assert_eq!(bench.shown(2), r#"called close_issue with {"title":"Old"}"#);
        let unknown = bench.shown(1);
        assert!(
            unknown.contains("no tool named `delete_issue`") && unknown.contains("`find_tools`"),
            "{unknown}"
        );
        // Looking only reads, and was not asked about. Closing the issue was.
        assert_eq!(
            asked,
            [(
                "mcp__tracker__close_issue".to_owned(),
                "{\n  \"title\": \"Old\"\n}".to_owned()
            )]
        );
        assert_eq!(
            done.did,
            [
                "looked for tools: `close an issue`",
                "called `close_issue` of `tracker`"
            ]
        );
    }

    #[test]
    fn a_model_that_says_the_task_is_beyond_it_is_heard() {
        let done = Done {
            outcome: SubagentOutcome::Completed,
            report: "\nNeeds more: the cause is not in this file.".into(),
            did: Vec::new(),
            failed: 0,
            steps: 2,
            of_steps: 30,
        };
        assert!(done.needs_more());

        // A model whose server gives it little room is shown less at a time, and kept to it.
        let usual = Limits::of(Strength::Small);
        let tight = usual.fitted(4_096);
        assert_eq!((tight.room, tight.reply_tokens), (7_188, 2_048));
        assert_eq!((tight.output_shown(), tight.file_shown()), (1_797, 2_396));
        assert_eq!((tight.steps, tight.time), (usual.steps, usual.time));
        assert_eq!(
            usual.fitted(200_000),
            usual,
            "with room to spare, nothing changes"
        );
        assert_eq!(usual.fitted(100).room, 4_000);
        assert_eq!(
            (usual.output_shown(), usual.file_shown()),
            (OUTPUT_SHOWN, FILE_SHOWN)
        );
        assert_eq!(Limits::longest(), Limits::of(Strength::Capable).time);
        assert!(Limits::of(Strength::Small).steps < Limits::of(Strength::Capable).steps);
    }
}
