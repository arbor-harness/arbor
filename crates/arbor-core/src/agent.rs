//! What the rest of the app holds for a running agent, whichever CLI is behind it.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::event::{AgentEvent, RateLimit};
pub use crate::images::Attached;

/// Everything needed to start an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpec {
    /// Directory the agent works in.
    pub cwd: PathBuf,
    /// Provider-specific model name or alias; `None` uses the CLI's default.
    pub model: Option<String>,
    /// How hard the model should think, in the provider's own words ("low", "high", …); `None`
    /// uses the CLI's default.
    #[serde(default)]
    pub effort: Option<String>,
    /// Run in the CLI's fast mode, where it has one and the model takes it. It costs more, so
    /// it is only ever asked for.
    #[serde(default)]
    pub fast: bool,
    pub permission_mode: PermissionMode,
    /// The person's own standing instructions for this agent, on top of the CLI's. What the
    /// agent needs to be told about leading its `team` is added by the adapter, since how to
    /// delegate differs from one CLI to the next.
    pub instructions: Option<String>,
    /// Provider session id to continue instead of starting fresh.
    pub resume: Option<String>,
    /// With `resume`: work on a copy of that conversation and leave the original untouched.
    pub fork: bool,
    /// Do not keep this conversation once the agent exits. For agents used once and discarded.
    pub ephemeral: bool,
    /// Tools the application itself offers the agent, beyond the provider's own.
    pub tool_servers: Vec<ToolServer>,
    /// Kinds of worker this agent may delegate to, each with its own model and instructions.
    /// The agent can still start workers of its own choosing.
    pub team: Vec<Role>,
    /// Workers of the team that run on another provider than this agent's. Its CLI is told
    /// nothing of them; they are here so that the session knows the whole team.
    #[serde(default)]
    pub outside: Vec<Role>,
    /// The order the team works in. Empty leaves the order to the agent.
    #[serde(default)]
    pub stages: Vec<Stage>,
    /// The models there are to move a worker to when its task needs more, when known. Only
    /// for a CLI whose agent would not otherwise know what it can ask for.
    #[serde(default)]
    pub models: Vec<ModelChoice>,
    /// The folder the files the person attaches are kept in, which the agent is told the
    /// paths into. Reading one of them is never asked about: the person handed it over.
    #[serde(default)]
    pub attachments: Option<PathBuf>,
    /// Let the agent work in the person's own browser, signed in as they are, where its CLI
    /// has a way to. The CLI asks before each thing it does there, as for any other tool.
    #[serde(default)]
    pub browser: bool,
    /// The agent is only asked something: where its CLI can be started with none of its own
    /// tools, it is. For a model that sorts or describes what it is shown and is to act on
    /// nothing, whatever that says.
    #[serde(default)]
    pub no_tools: bool,
}

/// One step in the order a team works in. The workers of a stage work side by side; the stages
/// follow one another; and a stage may send the work back to an earlier one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    /// What the stage is called: "Build", "Final review".
    pub name: String,
    /// The workers that do this stage, by name. With none, the agent leading the team does it.
    #[serde(default)]
    pub workers: Vec<String>,
    /// The earlier stage, counted from 0, that the work goes back to when this stage finds
    /// problems with it. `None` for a stage that only ever hands on.
    #[serde(default)]
    pub back_to: Option<usize>,
    /// How many times this stage may send the work back.
    #[serde(default = "Stage::usual_rounds")]
    pub max_rounds: u32,
    /// A stage that wraps the work up, added after the person's own for the library agents
    /// that do that: see [`crate::library`]. The last of the person's own stages still has to
    /// see the finished work, as it would if this one were not there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closing: bool,
    /// Where the person put the stage in the picture of the team, as (x, y). `None`: wherever
    /// the picture lays it out. It says nothing about the work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[i32; 2]>,
}

impl Stage {
    /// Enough rounds to put right what a review finds, few enough to end.
    pub fn usual_rounds() -> u32 {
        3
    }
}

/// A set of tools an agent is given beyond its CLI's own, in the Model Context Protocol: the
/// application's own, or one the person set up for every agent to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolServer {
    /// How the tools are grouped and named for the agent. Letters, digits, `-` and `_`.
    pub name: String,
    pub transport: Transport,
    /// Whether the agent may call any of its tools without asking the person. The application
    /// answers for its own. For one the person set up it is theirs to say; unless they did, a
    /// tool is asked about first, except one the server marks as only reading.
    pub trusted: bool,
    /// The longest a single call may take, in seconds.
    pub call_timeout_secs: u64,
}

/// How a tool server is reached.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Transport {
    /// Over HTTP, at `url`.
    Http {
        url: String,
        /// Sent with every call, as (name, value): what says who is calling, such as
        /// `Authorization` with a token. The values are secrets.
        headers: Vec<(String, String)>,
    },
    /// A program the CLI starts on this machine and talks to over its input and output.
    Command {
        program: String,
        args: Vec<String>,
        /// Environment variables for it, on top of the CLI's own, as (name, value). The values
        /// are secrets.
        env: Vec<(String, String)>,
    },
}

/// Without the secrets: this ends up wherever a spec is printed.
impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = |pairs: &[(String, String)]| -> Vec<String> {
            pairs.iter().map(|(name, _)| name.clone()).collect()
        };
        match self {
            // A web address can carry a key of its own, in its path or after a `?`.
            Self::Http { url, headers } => f
                .debug_struct("Http")
                .field("url", &origin(url))
                .field("headers", &names(headers))
                .finish(),
            Self::Command { program, args, env } => f
                .debug_struct("Command")
                .field("program", program)
                .field("args", &args.len())
                .field("env", &names(env))
                .finish(),
        }
    }
}

/// The part of a web address that says which site it is, and nothing that could be a secret:
/// `https://mcp.example.com` of `https://mcp.example.com/s/3f9a/mcp?key=…`.
pub(crate) fn origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Whatever comes before an `@` is a name and password.
    let host = host.rsplit('@').next().unwrap_or_default();
    match scheme {
        "" => host.to_owned(),
        scheme => format!("{scheme}://{host}"),
    }
}

/// The web addresses of the tool servers an agent was given, for keeping them out of what is
/// shown and kept of the agent's work. An address can have a key in it, and what a CLI says
/// when it cannot reach a server tends to quote the address in full.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Addresses(Vec<String>);

impl Addresses {
    pub fn of(servers: &[ToolServer]) -> Self {
        let addresses = servers.iter().filter_map(|server| match &server.transport {
            Transport::Http { url, .. } => Some(url.clone()),
            Transport::Command { .. } => None,
        });
        Self(addresses.collect())
    }

    /// `text` with each of these addresses cut back to the site it is at.
    pub fn hide(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for address in &self.0 {
            text = without_address(&text, address);
        }
        text
    }

    /// `event` with these addresses cut out of what a CLI or a server said in its own words:
    /// a notice, and what a tool gave back.
    pub fn hide_in(&self, mut event: AgentEvent) -> AgentEvent {
        if self.0.is_empty() {
            return event;
        }
        match &mut event {
            AgentEvent::Notice { text, .. } => *text = self.hide(text),
            AgentEvent::ToolResult { output, .. } => *output = self.hide(output),
            _ => {}
        }
        event
    }
}

/// Never the addresses themselves.
impl std::fmt::Debug for Addresses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Addresses({})", self.0.len())
    }
}

/// `text` with every mention of the web address `url` cut back to the site it is at:
/// `https://mcp.example.com/…` for `https://mcp.example.com/s/3f9a/mcp?key=…`. A mention is
/// recognised by the site, however the rest of it is written.
pub(crate) fn without_address(text: &str, url: &str) -> String {
    let site = origin(url);
    let host = site
        .split_once("://")
        .map_or(site.as_str(), |(_, host)| host);
    if host.is_empty() {
        return text.to_owned();
    }
    // Where a run of text that could be an address ends.
    let ends = |c: char| {
        c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | '`')
    };
    let mut hidden = String::with_capacity(text.len());
    let mut word = String::new();
    let settle = |word: &mut String, hidden: &mut String| {
        let lower = word.to_ascii_lowercase();
        match lower.find(&host.to_ascii_lowercase()) {
            Some(at) => {
                // The address begins at its scheme, if it is written with one. Whatever comes
                // between that and the site is a name and password.
                let begins = match lower[..at].rfind("://") {
                    Some(colon) => lower[..colon]
                        .rfind(|c: char| {
                            !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
                        })
                        .map_or(0, |before| before + 1),
                    None => at,
                };
                let more = word.len() > at + host.len();
                if more || lower[begins..at].contains('@') {
                    hidden.push_str(&word[..begins]);
                    hidden.push_str(&site);
                    if more {
                        hidden.push_str("/…");
                    }
                } else {
                    hidden.push_str(word);
                }
            }
            None => hidden.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if ends(c) {
            settle(&mut word, &mut hidden);
            hidden.push(c);
        } else {
            word.push(c);
        }
    }
    settle(&mut word, &mut hidden);
    hidden
}

impl ToolServer {
    /// The application's own tools, served on this machine at `url`. The `token` is sent with
    /// every call and says which agent is calling. The agent need not ask before using them.
    pub fn own(name: &str, url: &str, token: &str, call_timeout_secs: u64) -> Self {
        Self {
            name: name.to_owned(),
            transport: Transport::Http {
                url: url.to_owned(),
                headers: vec![("Authorization".to_owned(), format!("Bearer {token}"))],
            },
            trusted: true,
            call_timeout_secs,
        }
    }
}

/// What a CLI made of one tool server when asked to try it, without any agent being started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerReport {
    /// The server, by the name it was given.
    pub name: String,
    /// The tools it offers, when it could be reached.
    pub tools: Vec<String>,
    /// Why it could not be reached, in the CLI's words. `None` when it was.
    pub problem: Option<String>,
}

/// A kind of worker an agent can delegate to: typically a cheaper model given one narrow job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    /// How the agent refers to it. Letters, digits, `-` and `_`.
    pub name: String,
    /// When to use it. The delegating agent reads this to decide.
    pub description: String,
    /// The worker's own standing instructions.
    pub instructions: String,
    /// Provider-specific model name or alias; `None` inherits the delegating agent's model.
    pub model: Option<String>,
    /// How hard this worker should think, in the provider's own words; `None` leaves it to the
    /// provider.
    #[serde(default)]
    pub effort: Option<String>,
    /// The provider this worker runs on, by name, when it is not the team's own. Such a worker
    /// is not a sub-agent of the architect's CLI: the application runs it as an agent of its
    /// own, on that provider, and the architect hands it tasks through the application.
    #[serde(default)]
    pub runs_on: Option<String>,
}

impl AgentSpec {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            model: None,
            effort: None,
            fast: false,
            permission_mode: PermissionMode::Default,
            instructions: None,
            resume: None,
            fork: false,
            ephemeral: false,
            tool_servers: Vec::new(),
            team: Vec::new(),
            outside: Vec::new(),
            stages: Vec::new(),
            models: Vec::new(),
            attachments: None,
            browser: false,
            no_tools: false,
        }
    }
}

/// How much the agent may do without asking. Each adapter maps this onto its CLI's modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Whatever the user configured in the CLI itself; anything else is asked for.
    #[default]
    Default,
    /// File edits are allowed; other actions are asked for.
    AcceptEdits,
    /// Read-only planning.
    Plan,
    /// Nothing is asked for. Only for sandboxes.
    Bypass,
}

impl PermissionMode {
    /// How far it reaches: a mode lets an agent do without asking whatever one of a lower
    /// number does, and more.
    pub fn reach(self) -> u8 {
        match self {
            Self::Plan => 0,
            Self::Default => 1,
            Self::AcceptEdits => 2,
            Self::Bypass => 3,
        }
    }
}

/// What it takes to change what a running agent may do without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionSwitch {
    /// It holds from the agent's next action.
    Live,
    /// It holds from the next message the agent is sent.
    NextTurn,
    /// The agent has to be started again.
    Restart,
}

/// A message to an agent: what is said, and any images shown along with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prompt {
    pub text: String,
    pub images: Vec<Attached>,
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self {
            text,
            images: Vec::new(),
        }
    }
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCommand {
    /// Send a user message. Sent mid-turn, the provider queues it.
    Prompt(Prompt),
    /// Stop the current turn; the session stays alive.
    Interrupt,
    /// Answer an `AgentEvent::PermissionRequest`.
    Permission { id: String, allow: bool },
    /// Run on another model, at another effort, in fast mode or not, from here on. `None` is
    /// the CLI's own choice. Only for agents of a provider that says it
    /// [`Provider::switches_live`].
    SetModel {
        model: Option<String>,
        effort: Option<String>,
        fast: bool,
    },
    /// Let it do without asking what this mode allows, from here on. An agent whose provider
    /// needs it started again for that ([`Provider::permission_switch`]) is not sent this.
    SetPermissionMode(PermissionMode),
    /// Stop the agent process.
    Shutdown,
}

/// A running agent: commands go in, events come out.
#[derive(Debug)]
pub struct AgentHandle {
    pub(crate) commands: mpsc::UnboundedSender<AgentCommand>,
    pub(crate) events: mpsc::UnboundedReceiver<AgentEvent>,
    /// The agent's process, when it is one. It leads a process group of its own.
    pub(crate) pid: Option<u32>,
}

impl AgentHandle {
    /// The next event, or `None` once the agent has exited and everything was delivered.
    pub async fn next_event(&mut self) -> Option<AgentEvent> {
        self.events.recv().await
    }

    pub fn controller(&self) -> AgentController {
        AgentController {
            commands: self.commands.clone(),
        }
    }

    /// Separate the two halves so they can live in different tasks.
    pub fn split(self) -> (AgentController, mpsc::UnboundedReceiver<AgentEvent>) {
        (
            AgentController {
                commands: self.commands,
            },
            self.events,
        )
    }
}

/// The command half of an [`AgentHandle`]. Cheap to clone.
///
/// Sending to an agent that has already exited is a no-op: the `Exited` event is how callers
/// learn the agent is gone.
#[derive(Debug, Clone)]
pub struct AgentController {
    commands: mpsc::UnboundedSender<AgentCommand>,
}

impl AgentController {
    pub fn send(&self, command: AgentCommand) {
        let _ = self.commands.send(command);
    }

    pub fn prompt(&self, prompt: impl Into<Prompt>) {
        self.send(AgentCommand::Prompt(prompt.into()));
    }

    pub fn interrupt(&self) {
        self.send(AgentCommand::Interrupt);
    }

    pub fn permission(&self, id: impl Into<String>, allow: bool) {
        self.send(AgentCommand::Permission {
            id: id.into(),
            allow,
        });
    }

    pub fn set_model(&self, model: Option<String>, effort: Option<String>, fast: bool) {
        self.send(AgentCommand::SetModel {
            model,
            effort,
            fast,
        });
    }

    pub fn set_permission_mode(&self, mode: PermissionMode) {
        self.send(AgentCommand::SetPermissionMode(mode));
    }

    pub fn shutdown(&self) {
        self.send(AgentCommand::Shutdown);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    #[error(
        "`{binary}` was not found. Install the {provider} CLI and log in with it once, or pass its path explicitly."
    )]
    NotFound {
        provider: &'static str,
        binary: String,
    },
    #[error("working directory {0} does not exist")]
    BadCwd(PathBuf),
    #[error("could not start `{binary}`: {source}")]
    Io {
        binary: String,
        source: std::io::Error,
    },
}

/// A vendor CLI that can run agents.
/// The effort each model runs at when none is asked for, on its way: see
/// [`Provider::usual_efforts`].
pub type UsualEfforts = Pin<Box<dyn Future<Output = Vec<(String, Option<String>)>> + Send>>;

pub trait Provider: Send + Sync {
    /// Short lowercase name, e.g. "claude". Cards refer to their provider by it. A second
    /// account of the same CLI has a name of its own, e.g. "claude-2".
    fn name(&self) -> &str;

    /// What people call it, e.g. "Claude Code".
    fn label(&self) -> &str;

    /// Which CLI this is, whichever account of it: "claude" for "claude" and "claude-2" alike.
    /// Model names and the like mean the same across one kind.
    fn kind(&self) -> &str {
        self.name()
    }

    /// The same CLI as another account: a provider called `name` and `label` that keeps its
    /// sign-in, and everything else the CLI remembers, in `home` instead of the usual place.
    /// Signing in to it leaves this one signed in as whoever it was. `None` if this CLI
    /// cannot be given a second home.
    fn another(
        &self,
        _name: &str,
        _label: &str,
        _home: &std::path::Path,
    ) -> Option<std::sync::Arc<dyn Provider>> {
        None
    }

    /// The file name of the executable its agents run, for recognising one of them among the
    /// processes of this machine. Empty if its agents are not processes.
    fn executable(&self) -> String {
        String::new()
    }

    /// Whether [`Provider::another`] can work for this CLI at all.
    fn can_have_another(&self) -> bool {
        false
    }

    /// The CLI's own way of signing out, for an account that is being removed.
    fn sign_out(&self) -> Option<tokio::process::Command> {
        None
    }

    /// Start an agent. Must be called from within a Tokio runtime.
    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError>;

    /// Whether a running agent takes [`AgentCommand::SetModel`]: its model, effort and fast
    /// mode can be changed in the middle of its work. Otherwise a change needs the agent
    /// started again.
    fn switches_live(&self) -> bool {
        false
    }

    /// What it takes for a running agent to go from one permission mode to another: whether
    /// it takes [`AgentCommand::SetPermissionMode`], and from when that holds.
    fn permission_switch(&self, _from: PermissionMode, _to: PermissionMode) -> PermissionSwitch {
        PermissionSwitch::Restart
    }

    /// How the model and effort of a worker reach it, which decides what changing them takes
    /// while its team is at work.
    fn worker_models(&self) -> WorkerModels {
        WorkerModels::Fixed
    }

    /// What an agent started with `spec` is told from its start, on top of the CLI's own system
    /// prompt: the words exactly as [`Provider::spawn`] hands them over, for showing the person.
    /// `None` when nothing is added.
    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        spec.instructions
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    }

    /// Whether an agent that picks a conversation up again is told what [`Provider::brief`]
    /// says afresh. Otherwise the conversation carries what it was told when it began, and a
    /// team it was given since has to be said in the conversation itself.
    fn briefs_again(&self) -> bool {
        false
    }

    /// Find out what this provider's CLI offers on this machine right now: whether it is
    /// installed and logged in, and which models it has. This runs the CLI, so it takes a
    /// moment. Must be called from within a Tokio runtime.
    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>>;

    /// Find out the effort each of `models` runs at when none is asked for, for a CLI that
    /// does not say so in [`Provider::describe`] and takes longer to ask than describing
    /// should wait for. Each model with the level the CLI named: none for one it runs with no
    /// level. Models it did not answer for are left out. `None` if this CLI has no way to
    /// say. Must be called from within a Tokio runtime.
    fn usual_efforts(&self, _models: Vec<String>) -> Option<UsualEfforts> {
        None
    }

    /// Find out how much of the subscription's limits is used, without starting any work: no
    /// model is asked anything. The answer is `None` when the CLI did not say, as when nobody
    /// is signed in. `None` if this CLI has no way to say short of a turn. Must be called from
    /// within a Tokio runtime.
    fn limits(&self) -> Option<Pin<Box<dyn Future<Output = Option<RateLimit>> + Send>>> {
        None
    }

    /// Whether this CLI's agents can be given the tool servers the person set up: ones run as
    /// a command as well as ones at a web address, with what each needs kept out of sight.
    fn takes_servers(&self) -> bool {
        false
    }

    /// Whether the tools of the person's tool servers are looked up by an agent of this CLI
    /// when it needs them, instead of all being handed to its model at the start. Not so for
    /// a CLI that sees to that itself, or takes no servers.
    fn looks_tools_up(&self) -> bool {
        false
    }

    /// Have the CLI try `servers` from the folder `cwd`, as an agent of its own would reach
    /// them, without starting any work: no model is asked anything. One report for each
    /// server, in the order given. `None` if this CLI has no way to say. Must be called from
    /// within a Tokio runtime.
    fn check_servers(
        &self,
        _servers: &[ToolServer],
        _cwd: &std::path::Path,
    ) -> Option<Pin<Box<dyn Future<Output = Vec<ServerReport>> + Send>>> {
        None
    }

    /// Open a session of this CLI with `servers`, as an agent's is opened, and send it nothing:
    /// no model is asked anything. For a CLI whose agents reach the person's servers at
    /// addresses of the application's, which sees there whether the CLI's app asks each for
    /// its tools. The session is closed and the CLI stopped once `asked` is done, or after a
    /// short wait for it. The answer is why no session could be opened, if none could. `None`
    /// if this CLI has no way to do so. Must be called from within a Tokio runtime.
    fn open_unprompted(
        &self,
        _servers: &[ToolServer],
        _cwd: &std::path::Path,
        _asked: Pin<Box<dyn Future<Output = ()> + Send>>,
    ) -> Option<crate::agent::Opening> {
        None
    }

    /// The CLI's own way of signing in, for running on the person's behalf: it opens their
    /// browser and waits there until they are done. `None` if this CLI has no such thing.
    fn sign_in(&self) -> Option<SignInCommand> {
        None
    }
}

/// A session being opened that nothing is said in: why none was, if none was.
pub type Opening = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// How a CLI's workers come by their model and effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerModels {
    /// The CLI is given them when the architect starts, and holds them from then on.
    Fixed,
    /// The architect is told them, and passes them on each time it starts a worker.
    Told,
    /// Workers run on whatever the architect runs on.
    Architects,
}

/// How to run a CLI's sign-in. Credentials stay the CLI's business: this only starts it.
pub struct SignInCommand {
    pub command: tokio::process::Command,
    /// Whether the CLI reads a code from its input, for when the browser shows the person a
    /// code to carry back instead of returning by itself.
    pub accepts_code: bool,
}

/// A provider as the person is shown it when choosing who builds a feature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    pub label: String,
    /// Which CLI this is an account of. Accounts of one kind share models and settings.
    #[serde(default)]
    pub kind: String,
    /// An account added in the application, which can be removed again, as against the CLI's
    /// own usual one.
    #[serde(default)]
    pub added: bool,
    /// Whether another account of this CLI can be added.
    #[serde(default)]
    pub can_add: bool,
    pub status: ProviderStatus,
    /// Why it cannot be used, or something to know before using it.
    pub problem: Option<String>,
    /// How its CLI is logged in, in a few words, when the CLI says.
    pub account: Option<String>,
    pub version: Option<String>,
    /// Models to offer. Any other name the CLI accepts can still be typed.
    pub models: Vec<ModelChoice>,
    /// What stands in the way is that nobody is signed in, which [`Provider::sign_in`] can fix.
    #[serde(default)]
    pub needs_sign_in: bool,
    /// A sign-in that is under way.
    #[serde(default)]
    pub sign_in: Option<SignIn>,
    /// Whether its agents are given the tool servers the person set up in the application.
    #[serde(default)]
    pub tool_servers: bool,
}

/// A sign-in the person is in the middle of, in their browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// The page to sign in on, once the CLI has said, for when the browser did not open.
    pub url: Option<String>,
    /// Whether a code shown by that page can be handed to the CLI.
    pub accepts_code: bool,
}

impl ProviderInfo {
    /// What is known before the CLI has been asked anything.
    pub fn checking(provider: &dyn Provider) -> Self {
        Self {
            id: provider.name().to_owned(),
            label: provider.label().to_owned(),
            kind: provider.kind().to_owned(),
            added: provider.name() != provider.kind(),
            can_add: false,
            status: ProviderStatus::Checking,
            problem: None,
            account: None,
            version: None,
            models: Vec::new(),
            needs_sign_in: false,
            sign_in: None,
            tool_servers: provider.takes_servers(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    /// Still finding out.
    Checking,
    Ready,
    /// Not installed, not logged in, or otherwise unable to run agents. `problem` says which.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    /// What to pass as the model.
    pub id: String,
    pub label: String,
    /// What it is good for, in the provider's words.
    pub note: Option<String>,
    /// The one the CLI uses when none is chosen.
    pub default: bool,
    /// Whether an agent on this model can hand work to sub-agents. An architect on one that
    /// cannot does everything itself, whatever team it was given.
    pub delegates: bool,
    /// The exact version an alias such as "opus" stands for right now, when the CLI says.
    #[serde(default)]
    pub resolved: Option<String>,
    /// The effort levels this model can be asked for, least first. Empty if it has none, or
    /// the CLI does not say.
    #[serde(default)]
    pub efforts: Vec<String>,
    /// The effort it uses when none is asked for, when the CLI says.
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Whether it can run in the CLI's fast mode.
    #[serde(default)]
    pub fast: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_printed_without_what_it_is_given() {
        let at = ToolServer {
            name: "linear".into(),
            transport: Transport::Http {
                url: "https://user:pa55@mcp.example.com/s/k3y-in-path/mcp?key=k3y-in-query".into(),
                headers: vec![("Authorization".into(), "Bearer t0ken".into())],
            },
            trusted: false,
            call_timeout_secs: 150,
        };
        let printed = format!("{at:?}");
        for hidden in ["pa55", "k3y-in-path", "k3y-in-query", "t0ken"] {
            assert!(!printed.contains(hidden), "{printed}");
        }
        // What it is and where is still said.
        assert!(printed.contains("linear") && printed.contains("https://mcp.example.com"));
        assert!(printed.contains("Authorization"), "{printed}");

        let run = ToolServer {
            name: "notes".into(),
            transport: Transport::Command {
                program: "notes-server".into(),
                args: vec!["--token".into(), "arg-s3cret".into()],
                env: vec![("NOTES_KEY".into(), "env-s3cret".into())],
            },
            trusted: true,
            call_timeout_secs: 150,
        };
        let printed = format!("{run:?}");
        assert!(!printed.contains("s3cret"), "{printed}");
        assert!(printed.contains("notes-server") && printed.contains("NOTES_KEY"));

        assert_eq!(origin("http://127.0.0.1:4000/mcp"), "http://127.0.0.1:4000");
        assert_eq!(origin("mcp.example.com/path"), "mcp.example.com");
    }

    #[test]
    fn an_address_is_cut_back_to_its_site_wherever_a_cli_quotes_it() {
        let url = "https://mcp.example.com/s/k3y-in-path/mcp?key=k3y-in-query";
        let hide = |text: &str| without_address(text, url);
        assert_eq!(
            hide(
                "error sending request for url (https://mcp.example.com/s/k3y-in-path/mcp?key=k3y-in-query): 401"
            ),
            "error sending request for url (https://mcp.example.com/…): 401"
        );
        // However it is written: with a name and password, another case, no scheme at all,
        // or something stuck on in front.
        assert_eq!(
            hide("GET https://me:pa55@mcp.example.com/s/k3y-in-path failed"),
            "GET https://mcp.example.com/… failed"
        );
        assert_eq!(
            hide("HTTPS://MCP.EXAMPLE.COM/S/K3Y"),
            "https://mcp.example.com/…"
        );
        assert_eq!(
            hide("url=https://mcp.example.com/s/k3y,"),
            "url=https://mcp.example.com/…"
        );
        assert_eq!(
            hide("at mcp.example.com/s/k3y-in-path now"),
            "at https://mcp.example.com/… now"
        );
        assert_eq!(
            hide("https://me:pa55@mcp.example.com"),
            "https://mcp.example.com"
        );
        // The site by itself gives nothing away, and other sites are not this one's business.
        assert_eq!(
            hide("could not resolve mcp.example.com"),
            "could not resolve mcp.example.com"
        );
        assert_eq!(
            hide("see https://mcp.example.com."),
            "see https://mcp.example.com/…"
        );
        assert_eq!(
            hide("https://other.example.org/a/b?c=d"),
            "https://other.example.org/a/b?c=d"
        );
        assert_eq!(hide(""), "");

        let given = Addresses::of(&[
            ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "t0ken", 150),
            ToolServer {
                name: "linear".into(),
                transport: Transport::Http {
                    url: url.into(),
                    headers: Vec::new(),
                },
                trusted: false,
                call_timeout_secs: 150,
            },
        ]);
        assert_eq!(format!("{given:?}"), "Addresses(2)");
        let said = given.hide_in(AgentEvent::Notice {
            level: crate::event::NoticeLevel::Warn,
            text: format!("Codex could not reach the \"linear\" tools: 401 for url ({url})"),
        });
        assert_eq!(
            said,
            AgentEvent::Notice {
                level: crate::event::NoticeLevel::Warn,
                text: "Codex could not reach the \"linear\" tools: 401 for url (https://mcp.example.com/…)".into(),
            }
        );
        let gave = given.hide_in(AgentEvent::ToolResult {
            id: "t1".into(),
            output: format!("fetch failed: {url}"),
            is_error: true,
        });
        assert!(
            matches!(gave, AgentEvent::ToolResult { output, .. } if output == "fetch failed: https://mcp.example.com/…")
        );
        // Anything else an agent reports is its own, and is left as it is.
        let started = AgentEvent::TurnStarted;
        assert_eq!(given.hide_in(started.clone()), started);

        // The application's own: one header that says who is calling, and no asking.
        let own = ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "t0ken", 150);
        assert!(own.trusted);
        assert_eq!(
            own.transport,
            Transport::Http {
                url: "http://127.0.0.1:4000/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer t0ken".into())],
            }
        );
    }
}
