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
}

impl AgentSpec {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            model: None,
            permission_mode: PermissionMode::Default,
            instructions: None,
            resume: None,
            fork: false,
            ephemeral: false,
            tool_servers: Vec::new(),
            team: Vec::new(),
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
    /// Stop the agent process.
    Shutdown,
}

/// A running agent: commands go in, events come out.
#[derive(Debug)]
pub struct AgentHandle {
    pub(crate) commands: mpsc::UnboundedSender<AgentCommand>,
    pub(crate) events: mpsc::UnboundedReceiver<AgentEvent>,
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
    /// Short lowercase name, e.g. "claude". Cards refer to their provider by it.
    fn name(&self) -> &'static str;

    /// What people call it, e.g. "Claude Code".
    fn label(&self) -> &'static str;

    /// Start an agent. Must be called from within a Tokio runtime.
    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError>;

    /// Find out what this provider's CLI offers on this machine right now: whether it is
    /// installed and logged in, and which models it has. This runs the CLI, so it takes a
    /// moment. Must be called from within a Tokio runtime.
    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>>;
}

/// A provider as the person is shown it when choosing who builds a feature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    pub label: String,
    pub status: ProviderStatus,
    /// Why it cannot be used, or something to know before using it.
    pub problem: Option<String>,
    /// How its CLI is logged in, in a few words, when the CLI says.
    pub account: Option<String>,
    pub version: Option<String>,
    /// Models to offer. Any other name the CLI accepts can still be typed.
    pub models: Vec<ModelChoice>,
}

impl ProviderInfo {
    /// What is known before the CLI has been asked anything.
    pub fn checking(provider: &dyn Provider) -> Self {
        Self {
            id: provider.name().to_owned(),
            label: provider.label().to_owned(),
            status: ProviderStatus::Checking,
            problem: None,
            account: None,
            version: None,
            models: Vec::new(),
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
}
