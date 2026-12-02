//! What the rest of the app holds for a running agent, whichever CLI is behind it.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::event::AgentEvent;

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
    /// The order the team works in. Empty leaves the order to the agent.
    #[serde(default)]
    pub stages: Vec<Stage>,
    /// Spend as few tokens as the work allows. The adapter starts the team's workers without
    /// what they are unlikely to need, as far as its CLI lets it. What a lean team is told is
    /// already in the instructions: see [`crate::lean`].
    #[serde(default)]
    pub lean: bool,
    /// The models there are to move a worker to when its task needs more, when known. Only
    /// for a CLI whose agent would not otherwise know what it can ask for.
    #[serde(default)]
    pub models: Vec<ModelChoice>,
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
}

impl Stage {
    /// Enough rounds to put right what a review finds, few enough to end.
    pub fn usual_rounds() -> u32 {
        3
    }
}

/// A set of tools served over HTTP on this machine, in the Model Context Protocol. The agent may
/// call them without asking the person, since the application answers for what they do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolServer {
    /// How the tools are grouped and named for the agent. Letters, digits, `-` and `_`.
    pub name: String,
    pub url: String,
    /// Sent as a bearer token with every call. It says which agent is calling.
    pub token: String,
    /// The longest a single call may take, in seconds.
    pub call_timeout_secs: u64,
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
}

impl AgentSpec {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            model: None,
            effort: None,
            permission_mode: PermissionMode::Default,
            instructions: None,
            resume: None,
            fork: false,
            ephemeral: false,
            tool_servers: Vec::new(),
            team: Vec::new(),
            stages: Vec::new(),
            lean: false,
            models: Vec::new(),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCommand {
    /// Send a user message. Sent mid-turn, the provider queues it.
    Prompt(String),
    /// Stop the current turn; the session stays alive.
    Interrupt,
    /// Answer an `AgentEvent::PermissionRequest`.
    Permission { id: String, allow: bool },
    /// Run on another model, at another effort, from here on. `None` is the CLI's own choice.
    /// Only for agents of a provider that says it [`Provider::switches_live`].
    SetModel {
        model: Option<String>,
        effort: Option<String>,
    },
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

    pub fn prompt(&self, text: impl Into<String>) {
        self.send(AgentCommand::Prompt(text.into()));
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

    pub fn set_model(&self, model: Option<String>, effort: Option<String>) {
        self.send(AgentCommand::SetModel { model, effort });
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

    /// Whether a running agent takes [`AgentCommand::SetModel`]: its model and effort can be
    /// changed in the middle of its work. Otherwise a change needs the agent started again.
    fn switches_live(&self) -> bool {
        false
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

    /// Find out what this provider's CLI offers on this machine right now: whether it is
    /// installed and logged in, and which models it has. This runs the CLI, so it takes a
    /// moment. Must be called from within a Tokio runtime.
    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>>;

    /// The CLI's own way of signing in, for running on the person's behalf: it opens their
    /// browser and waits there until they are done. `None` if this CLI has no such thing.
    fn sign_in(&self) -> Option<SignInCommand> {
        None
    }
}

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
}
